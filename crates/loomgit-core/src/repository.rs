mod process;
mod read_session;

use fs2::FileExt;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Condvar, LazyLock, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};

thread_local! {
    static REMOTE_ENV: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

pub fn with_remote_env<T>(env: Vec<(String, String)>, run: impl FnOnce() -> T) -> T {
    struct Restore(Vec<(String, String)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REMOTE_ENV.with(|env| {
                env.replace(std::mem::take(&mut self.0));
            });
        }
    }
    let _restore = Restore(REMOTE_ENV.with(|current| current.replace(env)));
    run()
}

pub(crate) type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
pub struct Repository {
    pub cwd: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    writes: Arc<WriteQueue>,
    reads: Arc<Mutex<read_session::ReadSession>>,
    pub(crate) history: Arc<crate::history::Sessions>,
    pub(crate) last_blob: Arc<Mutex<Option<(gix::hash::ObjectId, Arc<[u8]>)>>>,
}

impl Repository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let start = dunce::canonicalize(path).map_err(|e| e.to_string())?;
        let objects = gix::ThreadSafeRepository::discover(&start).map_err(|e| e.to_string())?;
        let cwd = objects.work_dir().ok_or("请选择包含工作树的 Git 仓库。")?;
        let cwd = dunce::canonicalize(cwd).map_err(|e| e.to_string())?;
        let git_dir = dunce::canonicalize(objects.git_dir()).map_err(|e| e.to_string())?;
        let common_dir = dunce::canonicalize(objects.common_dir.as_deref().unwrap_or(&git_dir))
            .map_err(|e| e.to_string())?;
        let history = crate::history::Sessions::shared(&git_dir);
        Ok(Self {
            cwd,
            git_dir,
            writes: WriteQueue::shared(&common_dir),
            common_dir,
            reads: Arc::new(Mutex::new(read_session::ReadSession::new(objects))),
            history,
            last_blob: Default::default(),
        })
    }

    pub(crate) fn native(&self, refresh: bool) -> Result<gix::Repository> {
        self.reads
            .lock()
            .map_err(|_| "仓库读取会话不可用。")?
            .native(refresh)
    }

    pub(crate) fn indexed(
        &self,
        name: &str,
    ) -> Result<(gix::Repository, Arc<gix::index::File>, bool)> {
        self.reads
            .lock()
            .map_err(|_| "仓库读取会话不可用。")?
            .indexed(name)
    }

    pub fn with_write<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let _turn = self.writes.enter()?;
        // One OS-held lease also covers other LoomGit processes and linked worktrees.
        let dir = self.common_dir.join("loomgit");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("transaction.lock"))
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let mut backoff = Duration::from_millis(8);
        loop {
            match lock.try_lock_exclusive() {
                Ok(()) => break,
                Err(e) if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                    if start.elapsed() >= Duration::from_millis(500) {
                        return Err("该仓库正在执行另一项操作，请等待完成。".into());
                    }
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_millis(120));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        let _lease = WriteLease(lock);
        let index = self.git_dir.join("index.lock");
        let start = Instant::now();
        let mut interval = Duration::from_millis(8);
        while index.try_exists().map_err(|e| e.to_string())? {
            if start.elapsed() >= Duration::from_secs(10) {
                return Err(format!(
                    "索引锁仍被占用，请检查其他 Git 操作后重试。{}",
                    index.display()
                ));
            }
            thread::sleep(interval);
            interval = (interval * 2).min(Duration::from_millis(250));
        }
        self.record_operation(action)
    }

    pub fn git(&self, args: &[&str]) -> Result<String> {
        let (code, output) = self.git_status(args)?;
        if code == 0 {
            Ok(output)
        } else {
            Err(output)
        }
    }

    pub fn git_status(&self, args: &[&str]) -> Result<(i32, String)> {
        self.command_result(args, None)
    }

    pub fn git_index(&self, args: &[&str], index: &Path) -> Result<String> {
        let (code, text) = self.command_result(args, Some(index))?;
        if code == 0 {
            Ok(text)
        } else {
            Err(text)
        }
    }

    pub(crate) fn run_editor(&self, args: &[&str], editor: &str, state: &Path) -> Result<()> {
        let mut command = Self::command(&self.cwd, args);
        command
            .env("GIT_EDITOR", format!("{editor} --commit-editor"))
            .env("GIT_SEQUENCE_EDITOR", format!("{editor} --sequence-editor"))
            .env("LOOMGIT_REBASE_STATE", state);
        let output = process::output(&mut command, 65536, Duration::from_secs(300))
            .map_err(|e| e.to_string())?;
        if output.code != 0 {
            return Err(redact(&String::from_utf8_lossy(&output.stderr)));
        }
        Ok(())
    }

    fn command_result(&self, args: &[&str], index: Option<&Path>) -> Result<(i32, String)> {
        let (code, text, overflow) = self.run(args, index, 16 * 1024 * 1024)?;
        if overflow {
            return Err("Git 输出超过 16 MiB，请缩小查询范围。".into());
        }
        Ok((code, text))
    }

    pub(crate) fn run(
        &self,
        args: &[&str],
        index: Option<&Path>,
        limit: usize,
    ) -> Result<(i32, String, bool)> {
        let mut cmd = Self::command(&self.cwd, args);
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        let seconds = if matches!(args.first(), Some(&"fetch" | &"push")) {
            300
        } else {
            120
        };
        let process::GitOutput {
            code,
            stdout: out,
            stderr: err,
            overflow,
        } = process::output(&mut cmd, limit, Duration::from_secs(seconds))
            .map_err(|e| format!("Git 执行失败：{e}"))?;
        if code != 0
            && !(code == 1 && args.contains(&"--no-index") && !out.is_empty())
            && !err.is_empty()
        {
            return Ok((code, redact(&String::from_utf8_lossy(&err)), false));
        }
        let text = if args.contains(&"-z") {
            String::from_utf8(out).map_err(|_| "Git 返回了无法显示的非 UTF-8 路径。".to_owned())?
        } else if args.contains(&"--src-prefix=a/") {
            crate::diff::decode_patch(&out)
        } else {
            String::from_utf8_lossy(&out).into_owned()
        };
        Ok((code, text, overflow))
    }

    pub(crate) fn command(cwd: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        for key in [
            "GIT_DIR",
            "GIT_COMMON_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_PREFIX",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
            "GIT_LITERAL_PATHSPECS",
            "GIT_GLOB_PATHSPECS",
            "GIT_NOGLOB_PATHSPECS",
            "GIT_ICASE_PATHSPECS",
        ] {
            cmd.env_remove(key);
        }
        if matches!(
            args.first(),
            Some(&"fetch" | &"push" | &"pull" | &"clone" | &"ls-remote")
        ) {
            REMOTE_ENV.with(|env| {
                cmd.envs(env.borrow().iter().map(|(k, v)| (k, v)));
            });
        }
        cmd.current_dir(cwd)
            .args([
                "--no-optional-locks",
                "-c",
                "submodule.recurse=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "Never")
            .env("GIT_EDITOR", "true");
        cmd
    }

    pub fn clone_to(url: &str, destination: &Path) -> Result<()> {
        if !destination.is_absolute() {
            return Err("克隆目标需使用绝对路径。".into());
        }
        let dest = destination.to_str().ok_or("克隆目标路径无效。")?;
        let mut cmd = Self::command(
            &std::env::current_dir().map_err(|e| e.to_string())?,
            &["clone", "--", url, dest],
        );
        let output = process::output(&mut cmd, 64 * 1024, Duration::from_secs(300))
            .map_err(|e| e.to_string())?;
        if output.code != 0 {
            return Err(redact(&String::from_utf8_lossy(&output.stderr)));
        }
        Ok(())
    }

    pub fn change_index(
        &self,
        path: &str,
        action: &str,
        expected: Option<&Value>,
    ) -> Result<Value> {
        self.with_write(|| {
            let state = self.state()?;
            require_checkout(&state, expected)?;
            if !state["operationInProgress"].is_null() || state["hasConflicts"] == true {
                return Err("仓库有进行中的操作或未合并文件，请先处理。".into());
            }
            let file = selected(&state, path)?;
            match action {
                "stage" => {
                    self.guard_pointer(file, true)?;
                    self.git(&["--literal-pathspecs", "add", "-A", "--", path])?
                }
                "unstage" => {
                    let mut args = if state["head"] == "" {
                        vec!["--literal-pathspecs", "rm", "--cached", "--force", "--"]
                    } else {
                        vec!["--literal-pathspecs", "restore", "--staged", "--"]
                    };
                    args.push(path);
                    if let Some(original) = file["originalPath"].as_str() {
                        args.push(original);
                    }
                    self.git(&args)?
                }
                _ => return Err("未知暂存操作。".into()),
            };
            self.snapshot()
        })
    }
}

#[derive(Default)]
struct Tickets {
    next: u64,
    serving: u64,
    owner: Option<thread::ThreadId>,
}

#[derive(Default)]
struct WriteQueue {
    tickets: Mutex<Tickets>,
    ready: Condvar,
}

impl WriteQueue {
    fn shared(common: &Path) -> Arc<Self> {
        static QUEUES: LazyLock<Mutex<HashMap<PathBuf, Weak<WriteQueue>>>> =
            LazyLock::new(Mutex::default);
        let mut queues = QUEUES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = queues.get(common).and_then(Weak::upgrade) {
            return queue;
        }
        queues.retain(|_, queue| queue.strong_count() != 0);
        let queue = Arc::new(Self::default());
        queues.insert(common.to_owned(), Arc::downgrade(&queue));
        queue
    }

    fn enter(&self) -> Result<Turn<'_>> {
        let mut tickets = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        let current = thread::current().id();
        if tickets.owner == Some(current) {
            return Err("该仓库正在执行另一项操作，不能嵌套写事务。".into());
        }
        let mine = tickets.next;
        tickets.next = tickets.next.wrapping_add(1);
        while tickets.serving != mine {
            tickets = self.ready.wait(tickets).unwrap_or_else(|e| e.into_inner());
        }
        tickets.owner = Some(current);
        Ok(Turn(self))
    }
}

struct Turn<'a>(&'a WriteQueue);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut tickets = self.0.tickets.lock().unwrap_or_else(|e| e.into_inner());
        tickets.owner = None;
        tickets.serving = tickets.serving.wrapping_add(1);
        self.0.ready.notify_all();
    }
}

struct WriteLease(fs::File);

impl Drop for WriteLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

pub(crate) fn redact(s: &str) -> String {
    crate::diagnostics::sanitize(s)
}

pub(crate) fn selected<'a>(state: &'a Value, path: &str) -> Result<&'a Value> {
    state["files"]
        .as_array()
        .and_then(|files| files.iter().find(|f| f["path"] == path))
        .ok_or_else(|| "这个文件已不在变更列表中，请刷新快照。".into())
}

pub fn require_checkout(state: &Value, expected: Option<&Value>) -> Result<()> {
    if let Some(expected) = expected {
        if ["head", "currentBranch"]
            .iter()
            .any(|&key| state[key] != expected[key])
            || state["detached"].as_bool().unwrap_or(false)
                != expected["detached"].as_bool().unwrap_or(false)
        {
            return Err("仓库分支或 HEAD 已变化。请刷新快照并重新核对操作。".into());
        }
    }
    Ok(())
}
