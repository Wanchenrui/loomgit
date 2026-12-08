//! A write lease spans capture, the Git operation and journal publication.
//! Raw file images bypass clean filters. Only the files changed by the recorded
//! operation are restored, with a second preimage check in trash::replace.
use crate::{assets::text, patch, plan::oid, repository::Result, Repository};
use gix::objs::{
    tree::{Entry, EntryKind},
    Tree,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};
use uuid::Uuid;

type Map = BTreeMap<String, String>;
#[derive(Clone)]
struct Operation {
    method: String,
    module: Option<String>,
}
thread_local! {
    static OPERATION:RefCell<Option<Operation>>=const {RefCell::new(None)};
}
pub fn with_operation<T>(method: &str, p: &Value, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<Operation>);
    impl Drop for Reset {
        fn drop(&mut self) {
            OPERATION.with(|op| op.replace(self.0.take()));
        }
    }
    let track = !matches!(
        method,
        "oplog.undo"
            | "trash.list"
            | "plugin.toggle"
            | "plugin.install"
            | "plugin.uninstall"
            | "plugin.configureEndpoint"
            | "plugin.assist"
            | "lfs.lock"
            | "lfs.unlock"
    ) && !(method == "plan.execute"
        && p["steps"].as_array().is_some_and(|steps| {
            steps
                .iter()
                .all(|s| matches!(s["operation"].as_str(), Some("push" | "fetch" | "reflog")))
        }));
    let _guard = Reset(OPERATION.with(|op| {
        op.replace(track.then(|| Operation {
            method: method.to_owned(),
            module: if method.starts_with("submodule.") {
                p["path"].as_str().map(str::to_owned)
            } else {
                None
            },
        }))
    }));
    run()
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn object(s: &str) -> Result<gix::ObjectId> {
    gix::ObjectId::from_hex(s.as_bytes()).map_err(error)
}
fn blob(native: &gix::Repository, id: &str) -> Result<Vec<u8>> {
    Ok(native.find_blob(object(id)?).map_err(error)?.take_data())
}
fn changed<'a>(a: &'a Map, b: &'a Map) -> BTreeSet<&'a str> {
    a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .map(String::as_str)
        .collect()
}
fn atomic(file: &Path, bytes: &[u8]) -> Result<()> {
    let dir = file.parent().ok_or("恢复路径无效。")?;
    fs::create_dir_all(dir).map_err(error)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    tmp.write_all(bytes).map_err(error)?;
    tmp.as_file().sync_all().map_err(error)?;
    tmp.persist(file).map_err(error)?;
    Ok(())
}

const STATE: &[&str] = &[
    "HEAD",
    "index",
    "loomgit/changelists.json",
    "MERGE_HEAD",
    "MERGE_MODE",
    "MERGE_MSG",
    "MERGE_RR",
    "REBASE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "AUTO_MERGE",
    "BISECT_LOG",
    "BISECT_NAMES",
    "BISECT_START",
    "BISECT_TERMS",
    "BISECT_EXPECTED_REV",
    "BISECT_ANCESTORS_OK",
    "rebase-apply",
    "rebase-merge",
    "sequencer",
];
fn state_files(path: &Path, key: &str, native: &gix::Repository, out: &mut Map) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(error(e)),
    };
    if meta.is_dir() {
        for child in fs::read_dir(path).map_err(error)? {
            let child = child.map_err(error)?;
            state_files(
                &child.path(),
                &format!("{key}/{}", child.file_name().to_string_lossy()),
                native,
                out,
            )?;
        }
    } else if meta.is_file() {
        out.insert(
            key.to_owned(),
            native
                .write_blob(fs::read(path).map_err(error)?)
                .map_err(error)?
                .to_string(),
        );
    } else {
        return Err("无法为链接的 Git 状态文件创建恢复点。".into());
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Image {
    refs: Map,
    files: Map,
    state: Map,
    staged: Map,
    #[serde(default)]
    linked: BTreeMap<String, Value>,
}
impl Image {
    fn capture(repo: &Repository) -> Result<Self> {
        let native = repo.native(true)?;
        let mut refs = Map::new();
        for line in repo
            .git(&[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads",
                "refs/tags",
                "refs/stash",
                "refs/bisect",
            ])?
            .lines()
        {
            let (name, id) = line.split_once(' ').ok_or("引用记录无效。")?;
            refs.insert(name.into(), id.into());
        }
        let mut state = Map::new();
        for name in STATE {
            state_files(&repo.git_dir.join(name), name, &native, &mut state)?;
        }
        state_files(
            &repo.common_dir.join("logs/refs/stash"),
            "logs/refs/stash",
            &native,
            &mut state,
        )?;
        let mut staged = Map::new();
        let mut names = BTreeSet::new();
        let tracked = repo.git(&["ls-files", "--stage", "-z"])?;
        for line in tracked.split_terminator('\0') {
            let (info, name) = line.split_once('\t').ok_or("索引记录无效。")?;
            staged
                .entry(name.into())
                .or_default()
                .push_str(&format!("{info}\n"));
            if !info.starts_with("160000 ") {
                names.insert(name);
            }
        }
        let others = repo.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        names.extend(others.split_terminator('\0'));
        let mut files = Map::new();
        let mut batch = Vec::new();
        let mut size = 0;
        let mut flush = |paths: &mut Vec<&str>| -> Result<()> {
            if paths.is_empty() {
                return Ok(());
            }
            let mut args = vec!["hash-object", "-w", "--no-filters", "--"];
            args.extend(paths.iter().copied());
            let raw = repo.git(&args)?;
            if raw.lines().count() != paths.len() {
                return Err("工作树已变化，请重试。".into());
            }
            for (name, id) in paths.drain(..).zip(raw.lines()) {
                let mut mode = "100644";
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if fs::metadata(repo.cwd.join(name))
                        .map_err(error)?
                        .permissions()
                        .mode()
                        & 0o100
                        != 0
                    {
                        mode = "100755";
                    }
                }
                #[cfg(windows)]
                if staged.get(name).is_some_and(|s| s.starts_with("100755")) {
                    mode = "100755";
                }
                files.insert(name.into(), format!("{mode} {id}"));
            }
            Ok(())
        };
        #[cfg(unix)]
        let mut links = Map::new();
        for name in names {
            let path = repo.cwd.join(name);
            #[cfg(unix)]
            if path.is_symlink() {
                use std::os::unix::ffi::OsStrExt;
                patch::io::checked_path(repo, name, true)?;
                let link = fs::read_link(&path).map_err(error)?;
                let id = native
                    .write_blob(link.as_os_str().as_bytes())
                    .map_err(error)?;
                links.insert(name.to_owned(), format!("120000 {id}"));
                continue;
            }
            if !path.is_file() || path.is_symlink() {
                continue;
            }
            if size + name.len() > 16000 {
                flush(&mut batch)?;
                size = 0;
            }
            batch.push(name);
            size += name.len() + 3;
        }
        flush(&mut batch)?;
        #[cfg(unix)]
        files.extend(links);
        Ok(Self {
            refs,
            files,
            state,
            staged,
            linked: linked(repo, &native)?,
        })
    }

    fn equivalent(&self, other: &Self) -> bool {
        self.linked == other.linked
            && self.staged == other.staged
            && self.files == other.files
            && self.refs == other.refs
            && changed(&self.state, &other.state)
                .iter()
                .all(|&key| key == "index")
    }

    fn save(&self, repo: &Repository, id: &str) -> Result<String> {
        let native = repo.native(false)?;
        let data = native
            .write_blob(serde_json::to_vec(self).map_err(error)?)
            .map_err(error)?
            .detach();
        let mut entries = vec![Entry {
            mode: EntryKind::Blob.into(),
            filename: "image".into(),
            oid: data,
        }];
        let mut blobs = BTreeSet::new();
        blobs.extend(self.state.values().map(String::as_str));
        blobs.extend(
            self.files
                .values()
                .filter_map(|s| s.split_once(' ').map(|v| v.1)),
        );
        for info in self.staged.values().flat_map(|v| v.lines()) {
            if !info.starts_with("160000 ") {
                if let Some(hash) = info.split_whitespace().nth(1) {
                    blobs.insert(hash);
                }
            }
        }
        for hash in blobs {
            entries.push(Entry {
                mode: EntryKind::Blob.into(),
                filename: hash.into(),
                oid: object(hash)?,
            });
        }
        // Write the logical index from a private index, leaving even its stat cache untouched.
        if let Some(index) = self.state.get("index") {
            let temp = tempfile::tempdir_in(&repo.git_dir).map_err(error)?;
            let file = temp.path().join("index");
            fs::write(&file, blob(&native, index)?).map_err(error)?;
            if !self
                .staged
                .values()
                .any(|v| v.lines().any(|line| !line.ends_with(" 0")))
            {
                let tree = repo.git_index(&["write-tree"], &file)?;
                entries.push(Entry {
                    mode: EntryKind::Tree.into(),
                    filename: "staged".into(),
                    oid: object(tree.trim())?,
                });
            }
        }
        entries.sort_by(|a, b| a.filename.cmp(&b.filename));
        let tree = native
            .write_object(&Tree { entries })
            .map_err(error)?
            .to_string();
        repo.git(&[
            "update-ref",
            &format!("refs/loomgit/oplog/{id}/image"),
            &tree,
            "",
        ])?;
        if let Ok(head) = native.head_id() {
            repo.git(&[
                "update-ref",
                &format!("refs/loomgit/oplog/{id}/head"),
                &head.to_string(),
                "",
            ])?;
        }
        Ok(data.to_string())
    }

    fn compensate(&self, repo: &Repository, target: &Self) -> Result<()> {
        // Reverse only writes which reached their intended postimage. An unrelated
        // edit made during undo belongs to the user, including a concurrent edit
        // that caused the raw file preimage check to fail.
        let mut actual = Self::capture(repo)?;
        fn restrict(observed: &mut Map, original: &Map, intended: &Map) {
            let unrelated: Vec<_> = changed(observed, intended)
                .into_iter()
                .map(str::to_owned)
                .collect();
            for key in unrelated {
                if let Some(value) = original.get(&key) {
                    observed.insert(key, value.clone());
                } else {
                    observed.remove(&key);
                }
            }
        }
        restrict(&mut actual.files, &self.files, &target.files);
        restrict(&mut actual.refs, &self.refs, &target.refs);
        restrict(&mut actual.state, &self.state, &target.state);
        if actual.linked != target.linked {
            actual.linked.clone_from(&self.linked);
        }
        self.restore(repo, &actual)
    }

    fn restore(&self, repo: &Repository, current: &Self) -> Result<()> {
        let native = repo.native(true)?;
        let paths = changed(&self.files, &current.files);
        let mut edits = Vec::new();
        let image = |value: Option<&String>| -> Result<Option<(String, Vec<u8>)>> {
            let Some(value) = value else { return Ok(None) };
            let (mode, id) = value.split_once(' ').ok_or("恢复点损坏。")?;
            Ok(Some((mode.into(), blob(&native, id)?)))
        };
        for name in paths {
            let link = current
                .files
                .get(name)
                .is_some_and(|v| v.starts_with("120000 "));
            patch::io::checked_path(repo, name, link)?;
            edits.push((
                name,
                image(current.files.get(name))?,
                image(self.files.get(name))?,
            ));
        }
        let mut commands = String::new();
        for name in changed(&self.refs, &current.refs) {
            if !["refs/tags/", "refs/heads/", "refs/bisect/"]
                .iter()
                .any(|s| name.starts_with(s))
                && name != "refs/stash"
                || name.chars().any(char::is_whitespace)
            {
                return Err("恢复引用无效。".into());
            }
            match (self.refs.get(name), current.refs.get(name)) {
                (Some(old), Some(new)) if oid(old) && oid(new) => {
                    commands += &format!("update {name} {old} {new}\n")
                }
                (Some(old), None) if oid(old) => commands += &format!("create {name} {old}\n"),
                (None, Some(new)) if oid(new) => commands += &format!("delete {name} {new}\n"),
                _ => return Err("恢复点引用损坏。".into()),
            }
        }
        let mut states = Vec::new();
        for key in changed(&self.state, &current.state) {
            let file = if key == "logs/refs/stash" {
                repo.common_dir.join(key)
            } else if (STATE.contains(&key)
                || ["rebase-apply/", "rebase-merge/", "sequencer/"]
                    .iter()
                    .any(|s| key.starts_with(s)))
                && !key.contains("..")
                && !key.contains(['\\', ':'])
            {
                repo.git_dir.join(key)
            } else {
                return Err("恢复点状态无效。".into());
            };
            states.push((
                file,
                self.state.get(key).map(|s| blob(&native, s)).transpose()?,
            ));
        }
        if self.linked != current.linked {
            reconcile_links(repo, &self.linked, &current.linked)?;
        }
        for (name, from, to) in edits {
            crate::trash::replace(
                repo,
                name,
                from.as_ref().map(|(m, b)| (m.as_str(), b.as_slice())),
                to.as_ref().map(|(m, b)| (m.as_str(), b.as_slice())),
            )?;
        }
        if !commands.is_empty() {
            update_refs(repo, &commands)?;
        }
        for (file, bytes) in states {
            if let Some(bytes) = bytes {
                atomic(&file, &bytes)?;
            } else if file.try_exists().map_err(error)? {
                fs::remove_file(&file).map_err(error)?;
            }
        }
        for dir in ["rebase-apply", "rebase-merge", "sequencer"] {
            if !self.state.keys().any(|s| s.starts_with(dir)) {
                let _ = fs::remove_dir(repo.git_dir.join(dir));
            }
        }
        repo.invalidate_history_view(true);
        Ok(())
    }
}

fn update_refs(repo: &Repository, commands: &str) -> Result<()> {
    let mut cmd = Repository::command(&repo.cwd, &["update-ref", "--stdin"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(error)?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(commands.as_bytes())
        .map_err(error)?;
    let output = child.wait_with_output().map_err(error)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    Ok(())
}

// The local config can contain credentials. Keep it out of Git objects,
// bundle exports and the public journal. The sidecar shares the event lifetime.
#[derive(Serialize, Deserialize)]
struct Module {
    config: Vec<u8>,
    child_config: Option<Vec<u8>>,
    child: Option<Image>,
}

fn sidecar(repo: &Repository, id: &str) -> Result<PathBuf> {
    Uuid::parse_str(id).map_err(error)?;
    Ok(repo
        .git_dir
        .join("loomgit")
        .join(format!("module-{id}.json")))
}

impl Module {
    fn capture(repo: &Repository, path: &str) -> Result<Self> {
        let config = fs::read(repo.common_dir.join("config")).map_err(error)?;
        let target = patch::work_path(repo, path)?;
        if !target.join(".git").exists() {
            return Ok(Self {
                config,
                child_config: None,
                child: None,
            });
        }
        let child = repo.child(path)?;
        Ok(Self {
            config,
            child_config: Some(fs::read(child.common_dir.join("config")).map_err(error)?),
            child: Some(Image::capture(&child)?),
        })
    }

    fn signature(&self) -> Result<String> {
        self.signature_with_config(&self.config)
    }

    fn signature_with_config(&self, config: &[u8]) -> Result<String> {
        let child = self.child.as_ref().map(Image::signature).transpose()?;
        Ok(loomgit_patch::sha256(
            &serde_json::to_vec(&(config, &self.child_config, child)).map_err(error)?,
        ))
    }

    fn restore(&self, repo: &Repository, path: &str, current: &Self) -> Result<()> {
        match (&self.child, &current.child) {
            (Some(target), Some(from)) => {
                let child = repo.child(path)?;
                child.with_write(|| {
                    if Image::capture(&child)?.signature()? != from.signature()? {
                        return Err("子模块内容已变化，已停止撤销。".into());
                    }
                    target.restore(&child, from)?;
                    if let Some(config) = &self.child_config {
                        if self.child_config != current.child_config {
                            atomic(&child.common_dir.join("config"), config)?;
                        }
                    }
                    Ok(())
                })?;
            }
            (None, Some(_)) => {
                let child = repo.child(path)?;
                if !child
                    .git(&["status", "--porcelain", "--ignored", "-z"])?
                    .is_empty()
                {
                    return Err("子模块包含未保存的文件，已停止撤销。".into());
                }
                repo.git(&["--literal-pathspecs", "submodule", "deinit", "--", path])?;
            }
            (Some(_), None) => return Err("子模块工作树已移除。".into()),
            (None, None) => {}
        }
        if self.config != current.config || self.child.is_none() && current.child.is_some() {
            atomic(&repo.common_dir.join("config"), &self.config)?;
        }
        Ok(())
    }
}

fn journal(repo: &Repository) -> PathBuf {
    repo.git_dir.join("loomgit/oplog.jsonl")
}
fn records(repo: &Repository) -> Result<Vec<Value>> {
    match fs::read_to_string(journal(repo)) {
        Ok(s) => s
            .lines()
            .map(|s| serde_json::from_str(s).map_err(error))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(error(e)),
    }
}
fn publish(repo: &Repository, entries: &[Value]) -> Result<()> {
    let mut data = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut data, entry).map_err(error)?;
        data.push(b'\n');
    }
    atomic(&journal(repo), &data)
}
fn release(repo: &Repository, id: &str, module: Option<&str>) -> Result<()> {
    if let Some(path) = module {
        let file = sidecar(repo, id)?;
        if file.is_file() {
            fs::remove_file(file).map_err(error)?;
        }
        if let Ok(child) = repo.child(path) {
            release(&child, id, None)?;
        }
    }
    Uuid::parse_str(id).map_err(error)?;
    let commands = repo.git(&[
        "for-each-ref",
        "--format=delete %(refname) %(objectname)",
        &format!("refs/loomgit/oplog/{id}/"),
    ])?;
    if !commands.is_empty() {
        update_refs(repo, &commands)?;
    }
    Ok(())
}

impl Repository {
    pub(crate) fn record_operation<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let Some(Operation { method, module }) = OPERATION.with(|op| op.borrow().clone()) else {
            return action();
        };
        let mut entries = records(self)?;
        let before = Image::capture(self)?;
        let id = Uuid::new_v4().to_string();
        let saved = before.save(self, &id)?;
        let module = module.as_deref();
        let child_before = if let Some(path) = module {
            let snapshot = Module::capture(self, path)?;
            if let Some(child) = &snapshot.child {
                child.save(&self.child(path)?, &id)?;
            }
            atomic(
                &sidecar(self, &id)?,
                &serde_json::to_vec(&snapshot).map_err(error)?,
            )?;
            Some(snapshot.signature()?)
        } else {
            None
        };
        // The parent owns the event, including a nested child commit.
        let context = OPERATION.with(|op| op.take());
        let result = action();
        OPERATION.with(|op| op.replace(context));
        let after = Image::capture(self)?;
        let child_after = module
            .map(|path| Module::capture(self, path)?.signature())
            .transpose()?;
        if before.equivalent(&after) && child_before == child_after {
            release(self, &id, module)?;
            return result;
        }
        let mut paths: BTreeSet<String> = changed(&before.files, &after.files)
            .into_iter()
            .chain(changed(&before.staged, &after.staged))
            .map(str::to_owned)
            .collect();
        if let Some(path) = module {
            paths.insert(path.to_owned());
        }
        let ledger = |image: &Image| -> Result<Value> {
            let Some(hash) = image.state.get("loomgit/changelists.json") else {
                return Ok(Value::Null);
            };
            serde_json::from_slice(&blob(&self.native(false)?, hash)?).map_err(error)
        };
        if before.state.get("loomgit/changelists.json")
            != after.state.get("loomgit/changelists.json")
        {
            let old = ledger(&before)?;
            let new = ledger(&after)?;
            for file in [&old, &new]
                .into_iter()
                .filter_map(|v| v["assignments"].as_object())
                .flat_map(|a| a.keys())
            {
                if old["assignments"][file] != new["assignments"][file] {
                    paths.insert(file.to_owned());
                }
            }
        }
        let native = self.native(true)?;
        let previous = self.git_status(&[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/loomgit/oplog/{id}/head"),
        ])?;
        if let (0, Ok(tip)) = (previous.0, native.head_id()) {
            let last = previous.1.trim();
            if last != tip.to_string() {
                let names = self.git(&[
                    "diff-tree",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--name-only",
                    "-r",
                    "-z",
                    last,
                    &tip.to_string(),
                    "--",
                ])?;
                paths.extend(names.split_terminator('\0').map(str::to_owned));
            }
        }
        let mut protect = String::new();
        for name in changed(&before.refs, &after.refs) {
            if let Some(hash) = before.refs.get(name) {
                protect += &format!("create refs/loomgit/oplog/{id}/{name} {hash}\n");
            }
        }
        if !protect.is_empty() {
            update_refs(self, &protect)?;
        }
        let signature = after.signature()?;
        entries.push(
            json!({"id":id,"method":method,"timestamp":chrono::Utc::now().timestamp_millis(),
            "paths":paths,"image":saved,"after":signature,"module":module,"moduleAfter":child_after}),
        );
        let expired = if entries.len() > 100 {
            Some(entries.remove(0))
        } else {
            None
        };
        publish(self, &entries)?;
        if let Some(old) = expired {
            release(self, text(&old, "id")?, old["module"].as_str())?;
        }
        result
    }

    pub fn oplog(&self, method: &str, p: &Value) -> Result<Value> {
        if method == "oplog.list" {
            let entries: Vec<_> = records(self)?
                .into_iter()
                .rev()
                .filter(|entry| {
                    p["path"].as_str().is_none_or(|path| {
                        entry["paths"]
                            .as_array()
                            .is_some_and(|paths| paths.iter().any(|s| s == path))
                    })
                })
                .collect();
            return Ok(json!({"entries":entries}));
        }
        let load = |entry: &Value| -> Result<Image> {
            let data = blob(&self.native(true)?, text(entry, "image")?)?;
            serde_json::from_slice(&data).map_err(error)
        };
        if method == "oplog.file" {
            let id = text(p, "id")?;
            let path = text(p, "path")?;
            let entry = records(self)?
                .into_iter()
                .find(|e| e["id"] == id)
                .ok_or("找不到恢复点。")?;
            let image = load(&entry)?;
            let bytes = match image.files.get(path).and_then(|s| s.split_once(' ')) {
                Some((_, hash)) => blob(&self.native(false)?, hash)?,
                None => Vec::new(),
            };
            return crate::blame::contents(&bytes);
        }
        self.with_write(|| {
            let mut entries = records(self)?;
            let last = entries.last().ok_or("没有可撤销的本地操作。")?;
            let index = if let Some(id) = p.get("id") {
                entries
                    .iter()
                    .position(|v| v["id"] == *id)
                    .ok_or("找不到指定恢复点。")?
            } else {
                entries.len() - 1
            };
            let current = Image::capture(self)?;
            if last["after"] != current.signature()? {
                return Err("仓库在操作后发生变化，已停止撤销。".into());
            }
            let mut target = load(last)?;
            for next in entries[index..entries.len() - 1].iter().rev() {
                if next["after"] != target.signature()? {
                    return Err("恢复点之间有外部修改，已停止撤销。".into());
                }
                target = load(next)?;
            }
            let mut modules = BTreeMap::<String, (Module, Module)>::new();
            let mut config = None;
            for entry in entries[index..].iter().rev() {
                let Some(path) = entry["module"].as_str() else {
                    continue;
                };
                let original = Module::capture(self, path)?;
                let expected = modules.get(path).map(|pair| &pair.0).unwrap_or(&original);
                let expected_config = config.as_ref().unwrap_or(&expected.config);
                if entry["moduleAfter"] != expected.signature_with_config(expected_config)? {
                    return Err("子模块在操作后发生变化，已停止撤销。".into());
                }
                let previous: Module = serde_json::from_slice(
                    &fs::read(sidecar(self, text(entry, "id")?)?).map_err(error)?,
                )
                .map_err(error)?;
                config = Some(previous.config.clone());
                modules.insert(path.to_owned(), (previous, original));
            }
            let restore = (|| {
                target.restore(self, &current)?;
                for (path, (before, after)) in &modules {
                    before.restore(self, path, after)?;
                }
                if let Some(bytes) = &config {
                    if fs::read(self.common_dir.join("config")).map_err(error)? != *bytes {
                        atomic(&self.common_dir.join("config"), bytes)?;
                    }
                }
                publish(self, &entries[..index])
            })();
            if let Err(e) = restore {
                for (path, (_, original)) in &modules {
                    let actual = Module::capture(self, path)?;
                    if actual.signature()? != original.signature()? {
                        original.restore(self, path, &actual)?;
                    }
                }
                current.compensate(self, &target)?;
                return Err(e);
            }
            for entry in entries.drain(index..) {
                release(self, text(&entry, "id")?, entry["module"].as_str())?;
            }
            self.snapshot()
        })
    }
}
impl Image {
    fn signature(&self) -> Result<String> {
        // Git may refresh index stat data on a read. Compare all stage entries instead.
        let mut stable = self.state.clone();
        stable.remove("index");
        Ok(loomgit_patch::sha256(
            &serde_json::to_vec(&(&self.refs, &self.files, stable, &self.staged, &self.linked))
                .map_err(error)?,
        ))
    }
}

// Only Git-owned linked worktrees participate. A checkout outside the project
// must still be clean, including ignored build output, before undo can remove it.
fn linked(repo: &Repository, native: &gix::Repository) -> Result<BTreeMap<String, Value>> {
    let mut linked = BTreeMap::new();
    if !repo.common_dir.join("worktrees").is_dir() {
        return Ok(linked);
    }
    let trees = repo.worktrees(native)?;
    for tree in trees.as_array().into_iter().flatten().skip(1) {
        let path = text(tree, "path")?;
        if tree["prunable"] == true || dunce::canonicalize(path).ok().as_ref() == Some(&repo.cwd) {
            continue;
        }
        linked.insert(path.to_owned(), tree.clone());
    }
    Ok(linked)
}

fn reconcile_links(
    repo: &Repository,
    target: &BTreeMap<String, Value>,
    current: &BTreeMap<String, Value>,
) -> Result<()> {
    for (path, tree) in current {
        if !target.contains_key(path) {
            let worktree = repo.linked_worktree(path)?;
            let child = Repository::open(&worktree)?;
            if child.cwd != worktree
                || child.git_dir == repo.common_dir
                || tree["locked"] == true
                || !child
                    .git(&["status", "--porcelain", "--ignored", "-z"])?
                    .is_empty()
            {
                return Err("分身目录包含未保存的文件或受锁定保护，已停止撤销。".into());
            }
        }
    }
    for (path, tree) in target {
        if let Some(previous) = current.get(path) {
            if previous["locked"] != tree["locked"] {
                let action = if tree["locked"] == true {
                    "lock"
                } else {
                    "unlock"
                };
                repo.git(&["worktree", action, "--", path])?;
            }
        } else {
            if Path::new(path).try_exists().map_err(error)? {
                return Err("原分身路径已被占用。".into());
            }
            let branch = tree["branch"].as_str().unwrap_or_default();
            let head = text(tree, "head")?;
            if branch.is_empty() {
                repo.git(&["worktree", "add", "--detach", "--", path, head])?;
            } else {
                if repo.commit_id(&format!("refs/heads/{branch}"))? != head {
                    return Err("分身分支已变化。".into());
                }
                repo.git(&["worktree", "add", "--", path, branch])?;
            }
            if tree["locked"] == true {
                repo.git(&["worktree", "lock", "--", path])?;
            }
        }
    }
    for path in current.keys().filter(|p| !target.contains_key(*p)) {
        repo.git(&["worktree", "remove", "--", path])?;
    }
    Ok(())
}
