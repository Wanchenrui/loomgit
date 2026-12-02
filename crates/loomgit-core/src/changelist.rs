use crate::{plan::field, repository::selected, require_checkout, Repository};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

type R<T> = Result<T, String>;
#[derive(Clone, Serialize, Deserialize)]
struct Basket {
    id: String,
    name: String,
    locked: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Assignment {
    #[serde(default)]
    basket: String,
    #[serde(default)]
    hunks: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct Ledger {
    baskets: Vec<Basket>,
    assignments: BTreeMap<String, Assignment>,
}
impl Default for Ledger {
    fn default() -> Self {
        Self {
            baskets: vec![
                Basket {
                    id: "default".into(),
                    name: "默认".into(),
                    locked: false,
                },
                Basket {
                    id: "local-debug".into(),
                    name: "本地调试 - 勿提交".into(),
                    locked: true,
                },
            ],
            assignments: BTreeMap::new(),
        }
    }
}
impl Ledger {
    fn path(repo: &Repository) -> PathBuf {
        repo.git_dir.join("loomgit/changelists.json")
    }
    fn read(repo: &Repository) -> R<Self> {
        match fs::read(Self::path(repo)) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| format!("读取变更篮子失败：{e}"))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn persist(&self, repo: &Repository) -> R<()> {
        let path = Self::path(repo);
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut out = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut out, self).map_err(|e| e.to_string())?;
        out.flush()
            .and_then(|_| out.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        out.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
    fn basket(&self, id: &str) -> R<&Basket> {
        self.baskets
            .iter()
            .find(|b| b.id == id)
            .ok_or_else(|| "篮子已删除，请刷新。".into())
    }
    fn save(&mut self, p: &Value) -> R<()> {
        let id = field(p, "id");
        if p["delete"] == true {
            if matches!(id, "default" | "local-debug") {
                return Err("保留篮子不能删除。".into());
            }
            self.basket(id)?;
            self.baskets.retain(|b| b.id != id);
            for assignment in self.assignments.values_mut() {
                if assignment.basket == id {
                    assignment.basket = "default".into()
                }
                assignment.hunks.retain(|_, owner| owner != id);
            }
            return Ok(());
        }
        let name = field(p, "name").trim();
        if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
            return Err("请输入 1–100 字的篮子名称。".into());
        }
        let locked = p.get("locked").and_then(Value::as_bool);
        if id.is_empty() {
            self.baskets.push(Basket {
                id: Uuid::new_v4().to_string(),
                name: name.into(),
                locked: locked.unwrap_or(false),
            });
        } else {
            let basket = self
                .baskets
                .iter_mut()
                .find(|b| b.id == id)
                .ok_or("篮子已删除，请刷新。")?;
            basket.name = name.into();
            if let Some(locked) = locked {
                basket.locked = locked
            }
        }
        Ok(())
    }
    fn assign(&mut self, repo: &Repository, state: &Value, p: &Value) -> R<()> {
        let path = field(p, "path");
        let original = field(selected(state, path)?, "originalPath");
        let owner = field(p, "basketId");
        self.basket(owner)?;
        let assignment = self.assignments.entry(path.into()).or_default();
        if let Some(index) = p["selection"]["hunkIndex"].as_u64() {
            let kind = match field(p, "kind") {
                "staged" => "staged",
                "combined" => "combined",
                _ => "worktree",
            };
            let diff=repo.inspect_diff(&json!({"kind":kind,"interactive":true,"path":path,"contextLines":p["contextLines"],"ignoreWhitespace":p["ignoreWhitespace"]}))?;
            if diff["fileSha"] != p["expectedFileSha"] {
                return Err("文件已变化，请重新选择差异块。".into());
            }
            let id = diff["hunks"][index as usize]["id"]
                .as_str()
                .ok_or("差异块已变化。")?;
            let canonical =
                repo.inspect_diff(&json!({"kind":"combined","interactive":true,"path":path}))?;
            if !canonical["hunks"]
                .as_array()
                .is_some_and(|hs| hs.iter().filter(|h| h["id"] == id).count() == 1)
            {
                return Err("该差异块与其他暂存改动交叠，请切回标准上下文或按文件分篮。".into());
            }
            assignment.hunks.insert(id.into(), owner.into());
        } else {
            assignment.basket = owner.into();
            assignment.hunks.clear();
            if !original.is_empty() {
                self.assignments.remove(original);
            }
        }
        Ok(())
    }
    fn retire(&mut self, repo: &Repository, consumed: Vec<(String, String)>) -> R<()> {
        if consumed.is_empty() {
            return Ok(());
        }
        for (path, id) in consumed {
            if let Some(a) = self.assignments.get_mut(&path) {
                a.hunks.remove(&id);
            }
        }
        self.persist(repo)
    }

    fn includes(&self, id: &str, target: &str, allow_locked: bool) -> R<bool> {
        let id = if id.is_empty() { "default" } else { id };
        let b = self.basket(id)?;
        Ok((allow_locked || !b.locked) && (target.is_empty() || target == id))
    }
}

impl Repository {
    pub fn changelist(&self, method: &str, p: &Value) -> R<Value> {
        if method == "list" {
            return Ok(json!(Ledger::read(self)?));
        }
        self.with_write(|| {
            let mut ledger = Ledger::read(self)?;
            let state = self.state()?;
            require_checkout(&state, p.get("expected"))?;
            match method {
                "save" => ledger.save(p)?,
                "assign" => ledger.assign(self, &state, p)?,
                "stage" | "stash" => {
                    if state["hasConflicts"] == true || !state["operationInProgress"].is_null() {
                        return Err("请先完成仓库中正在执行的操作。".into());
                    }
                    let target = field(p, "basketId");
                    let name = &ledger.basket(target)?.name;
                    let mut index = IndexEdit::new(self)?;
                    let tmp = tempfile::tempdir_in(&self.git_dir).map_err(|e| e.to_string())?;
                    let selected = tmp.path().join("selected");
                    let consumed = build_indices(
                        self,
                        &ledger,
                        &state,
                        target,
                        false,
                        true,
                        &selected,
                        index.path(),
                    )?;
                    if method == "stash" {
                        if field(&state, "head").is_empty() {
                            return Err("创建搁置前请先完成首个提交。".into());
                        }
                        // After removal, merge the remaining selected-path work into the index.
                        for f in state["files"].as_array().into_iter().flatten() {
                            let path = field(f, "path");
                            let a = ledger.assignments.get(path);
                            let owner = a.map(|v| v.basket.as_str()).unwrap_or("");
                            if ledger.includes(owner, target, true)?
                                && a.is_none_or(|a| a.hunks.is_empty())
                            {
                                copy_from_head(self, path, index.path(), &state)?;
                            } else if a.is_some_and(|a| !a.hunks.is_empty()) {
                                // Preserve staged changes belonging to other baskets.
                                let (entry, _) = entry_for(
                                    self,
                                    &ledger,
                                    a.unwrap(),
                                    path,
                                    target,
                                    "index",
                                    true,
                                    true,
                                )?;
                                put(self, index.path(), path, entry)?;
                            }
                        }
                        self.git_index(&["stash", "push", "--staged", "-m", name], &selected)?;
                    }
                    index.install()?;
                    if method == "stash" {
                        ledger.retire(self, consumed)?;
                    }
                    return self.snapshot();
                }
                _ => return Err("未知篮子操作。".into()),
            }
            ledger.persist(self)?;
            Ok(json!(ledger))
        })
    }
}

// Hold Git's real index lease while building an alternate index. Publishing that lease is one rename.
pub(crate) struct IndexEdit {
    pending: PathBuf,
    dest: PathBuf,
    owned: bool,
}
impl IndexEdit {
    pub(crate) fn new(repo: &Repository) -> R<Self> {
        let dest = repo.git_dir.join("index");
        let pending = repo.git_dir.join("index.lock");
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&pending)
            .map_err(|e| e.to_string())?;
        let this = Self {
            pending,
            dest,
            owned: true,
        };
        if this.dest.exists() {
            let mut original = fs::File::open(&this.dest).map_err(|e| e.to_string())?;
            let modified = original
                .metadata()
                .and_then(|m| m.modified())
                .map_err(|e| e.to_string())?;
            std::io::copy(&mut original, &mut file).map_err(|e| e.to_string())?;
            // Preserve Git's racy-clean boundary when cloning a live index.
            file.set_modified(modified).map_err(|e| e.to_string())?;
        } else {
            drop(file);
            repo.git_index(&["read-tree", "--empty"], this.path())?;
        }
        Ok(this)
    }
    pub(crate) fn path(&self) -> &Path {
        &self.pending
    }
    pub(crate) fn install(&mut self) -> R<()> {
        fs::rename(&self.pending, &self.dest).map_err(|e| e.to_string())?;
        self.owned = false;
        Ok(())
    }
}
impl Drop for IndexEdit {
    fn drop(&mut self) {
        if self.owned {
            let _ = fs::remove_file(&self.pending);
        }
    }
}

type Entry = Option<(String, String)>;
fn index_entry(repo: &Repository, index: &Path, path: &str) -> R<Entry> {
    let raw = repo.git_index(
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ],
        index,
    )?;
    Ok(raw.split('\0').find_map(|row| {
        let (info, name) = row.split_once('\t')?;
        let mut fields = info.split_whitespace();
        let (mode, oid, stage) = (fields.next()?, fields.next()?, fields.next()?);
        (name == path && stage == "0").then(|| (mode.to_owned(), oid.to_owned()))
    }))
}

fn put(repo: &Repository, index: &Path, path: &str, entry: Entry) -> R<()> {
    if let Some((mode, oid)) = entry {
        repo.git_index(
            &["update-index", "--add", "--cacheinfo", &mode, &oid, path],
            index,
        )?;
    } else {
        repo.git_index(&["update-index", "--force-remove", "--", path], index)?;
    }
    Ok(())
}
fn copy_from_head(repo: &Repository, path: &str, index: &Path, state: &Value) -> R<()> {
    if field(state, "head").is_empty() {
        return put(repo, index, path, None);
    }
    repo.git_index(
        &[
            "--literal-pathspecs",
            "reset",
            "-q",
            field(state, "head"),
            "--",
            path,
        ],
        index,
    )?;
    Ok(())
}
fn entry_for(
    repo: &Repository,
    ledger: &Ledger,
    a: &Assignment,
    path: &str,
    target: &str,
    source: &str,
    allow_locked: bool,
    invert: bool,
) -> R<(Entry, Vec<String>)> {
    let kind = match source {
        "index" => "staged",
        "worktree" => "combined",
        _ => "worktree",
    };
    let diff = repo.inspect_diff(&json!({"path":path,"kind":kind,"interactive":true}))?;
    if diff["truncated"] == true {
        return Err(format!("文件 {path} 的分块预览超出范围，请按文件分配。"));
    }
    let hs = diff["hunks"].as_array().ok_or("该文件无法按块分篮。")?;
    let current = repo.inspect_diff(&json!({"path":path,"kind":"combined","interactive":true}))?;
    let all = current["hunks"]
        .as_array()
        .ok_or("无法核对篮子中的差异块。")?;
    if a.hunks
        .keys()
        .any(|id| all.iter().filter(|h| h["id"] == *id).count() != 1)
    {
        return Err(format!("文件 {path} 的篮子差异块已变化，请重新分配。"));
    }
    let mut indices = Vec::new();
    let mut consumed = Vec::new();
    for (i, h) in hs.iter().enumerate() {
        let id = field(h, "id");
        if !all.iter().any(|candidate| candidate["id"] == id) {
            return Err(format!(
                "文件 {path} 的已暂存和工作区改动交叠，请重新分配。"
            ));
        }
        let owner = a.hunks.get(id).unwrap_or(&a.basket);
        if ledger.includes(owner, target, allow_locked)? != invert {
            indices.push(i);
            if a.hunks.contains_key(id) {
                consumed.push(id.to_owned());
            }
        }
    }
    let entry = repo.selected_entry_from(path, source, &indices, false, field(&diff, "fileSha"))?;
    Ok((entry, consumed))
}

fn build_indices(
    repo: &Repository,
    ledger: &Ledger,
    state: &Value,
    target: &str,
    staged: bool,
    allow_locked: bool,
    selected: &Path,
    after: &Path,
) -> R<Vec<(String, String)>> {
    let mut consumed = Vec::new();
    if field(state, "head").is_empty() {
        repo.git_index(&["read-tree", "--empty"], selected)?;
    } else {
        repo.git_index(&["read-tree", field(state, "head")], selected)?;
    }
    for f in state["files"].as_array().into_iter().flatten() {
        let path = field(f, "path");
        let original = field(f, "originalPath");
        let prior = ledger.assignments.get(original);
        if !original.is_empty() && ledger.assignments.contains_key(path) && prior.is_some() {
            return Err(format!(
                "重命名前后的路径均有篮子归属，请先重新分配 {path}。"
            ));
        }
        let a = ledger.assignments.get(path).or(prior);
        let base = a.map(|v| v.basket.as_str()).unwrap_or("");
        if a.is_some_and(|a| !a.hunks.is_empty()) {
            let a = a.unwrap();
            let (entry, ids) = entry_for(
                repo,
                ledger,
                a,
                path,
                target,
                if staged { "index" } else { "worktree" },
                allow_locked,
                false,
            )?;
            consumed.extend(ids.into_iter().map(|id| (path.to_owned(), id)));
            put(repo, selected, path, entry)?;
            if !staged {
                put(
                    repo,
                    after,
                    path,
                    entry_for(
                        repo,
                        ledger,
                        a,
                        path,
                        target,
                        "unstaged",
                        allow_locked,
                        false,
                    )?
                    .0,
                )?;
            }
        } else if ledger.includes(base, target, allow_locked)? {
            repo.guard_pointer(f, !staged)?;
            let paths = if original.is_empty() {
                vec![path]
            } else {
                vec![original, path]
            };
            for path in paths {
                if staged {
                    let entry = index_entry(repo, &repo.git_dir.join("index"), path)?;
                    put(repo, selected, path, entry)?;
                } else {
                    if fs::symlink_metadata(repo.cwd.join(path)).is_ok() {
                        repo.git_index(
                            &["--literal-pathspecs", "add", "-A", "--", path],
                            selected,
                        )?;
                    } else {
                        put(repo, selected, path, None)?;
                    }
                    // Preserve the selected object if the file changes before installation.
                    put(repo, after, path, index_entry(repo, selected, path)?)?;
                }
            }
        }
    }
    Ok(consumed)
}

pub(crate) fn commit(
    repo: &Repository,
    state: &Value,
    p: &Value,
    commands: &[Vec<String>],
) -> R<()> {
    let mut ledger = Ledger::read(repo)?;
    let target = field(p, "basketId");
    if !target.is_empty() && ledger.basket(target)?.locked {
        return Err("该篮子已锁定，请先解锁再提交。".into());
    }
    let mut args = commands.last().ok_or("缺少提交命令。")?.clone();
    if p["changeId"] == true
        && !field(p, "message")
            .lines()
            .any(|l| l.starts_with("Change-Id: I"))
    {
        let trailer = format!(
            "Change-Id: I{}{}",
            Uuid::new_v4().simple(),
            &Uuid::new_v4().simple().to_string()[..8]
        );
        args.extend(["--trailer".to_owned(), trailer]);
    }
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if target.is_empty() && ledger.assignments.is_empty() && !ledger.basket("default")?.locked {
        for file in state["files"].as_array().into_iter().flatten() {
            repo.guard_pointer(file, p["stagedOnly"] != true)?;
        }
        if p["stagedOnly"] != true {
            repo.git(&["add", "-A"])?;
        }
        repo.git(&args)?;
        return Ok(());
    }
    let mut after = IndexEdit::new(repo)?;
    let tmp = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
    let selected = tmp.path().join("commit-index");
    let consumed = build_indices(
        repo,
        &ledger,
        state,
        target,
        p["stagedOnly"] == true,
        false,
        &selected,
        after.path(),
    )?;
    repo.git_index(&args, &selected)?;
    after.install()?;
    ledger.retire(repo, consumed)
}

pub(crate) fn commit_linked_child<'a>(
    repo: &'a Repository,
    state: &Value,
    after: &IndexEdit,
    message: &str,
) -> R<impl FnOnce() -> R<()> + 'a> {
    let mut ledger = Ledger::read(repo)?;
    let mut consumed = Vec::new();
    let args = ["commit", "-m", message];
    if ledger.assignments.is_empty() && !ledger.basket("default")?.locked {
        for file in state["files"].as_array().into_iter().flatten() {
            repo.guard_pointer(file, true)?;
        }
        repo.git_index(&["add", "-A", "--", "."], after.path())?;
        repo.git_index(&args, after.path())?;
    } else {
        let temp = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
        let selected = temp.path().join("commit-index");
        consumed = build_indices(
            repo,
            &ledger,
            state,
            "",
            false,
            false,
            &selected,
            after.path(),
        )?;
        repo.git_index(&args, &selected)?;
    }
    Ok(move || ledger.retire(repo, consumed))
}
