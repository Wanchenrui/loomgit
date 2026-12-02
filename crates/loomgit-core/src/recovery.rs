mod legacy;

use crate::{
    plan::{field, oid},
    require_checkout, Repository,
};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, io::Write, path::Path};
use uuid::Uuid;

type R<T> = Result<T, String>;

pub(crate) fn read_ref(repo: &Repository, name: &str) -> R<String> {
    let (status, text) = repo.git_status(&["rev-parse", "--verify", "-q", name])?;
    match status {
        0 => Ok(text.trim().into()),
        1 => Ok(String::new()),
        _ => Err(text),
    }
}

fn record_dir(repo: &Repository) -> std::path::PathBuf {
    repo.git_dir.join("loomgit").join("records")
}

pub(crate) fn save(repo: &Repository, record: &Value) -> R<()> {
    let id = Uuid::parse_str(field(record, "id")).map_err(|_| "恢复记录编号无效。")?;
    let dir = record_dir(repo);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(temp.as_file_mut(), record).map_err(|e| e.to_string())?;
    temp.flush().map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(dir.join(format!("{id}.json")))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn load(repo: &Repository, id: &str) -> R<Value> {
    let id = Uuid::parse_str(id).map_err(|_| "恢复记录编号无效。")?;
    match fs::File::open(record_dir(repo).join(format!("{id}.json"))) {
        Ok(f) => serde_json::from_reader(f).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => legacy::records(repo)?
            .into_iter()
            .find(|r| field(r, "id") == id.to_string())
            .ok_or_else(|| "找不到恢复记录。".into()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn list_records(repo: &Repository) -> R<Value> {
    let mut records = std::collections::HashMap::new();
    for r in legacy::records(repo)? {
        records.insert(field(&r, "id").to_owned(), r);
    }
    let entries = match fs::read_dir(record_dir(repo)) {
        Ok(v) => Some(v),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    for entry in entries.into_iter().flatten() {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().and_then(|s| s.to_str()) == Some("json") {
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or("恢复记录编号无效。")?;
            records.insert(id.to_owned(), load(repo, id)?);
        }
    }
    let mut records: Vec<_> = records.into_values().collect();
    records.sort_by(|a, b| {
        field(b, "createdAt")
            .cmp(field(a, "createdAt"))
            .then_with(|| field(a, "id").cmp(field(b, "id")))
    });
    Ok(Value::Array(records))
}

pub(crate) fn new_record(repo: &Repository, state: &Value, title: &str) -> Value {
    json!({"version":2,"id":Uuid::new_v4().to_string(),"repoPath":repo.cwd,
        "title":title,"createdAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),
        "preHead":state["head"],"branch":state["currentBranch"],"preDetached":state["detached"],
        "status":"running","commands":[],"protectedChanges":[],"rollbackRefs":[],
        "summary":"正在执行，恢复资料将随操作写入。"})
}

pub(crate) fn dirty(state: &Value) -> bool {
    state["files"].as_array().is_some_and(|v| !v.is_empty())
}
pub(crate) fn conflicts(state: &Value) -> bool {
    state["files"].as_array().into_iter().flatten().any(|f| {
        matches!(
            format!("{}{}", field(f, "index"), field(f, "workingDir")).as_str(),
            "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU"
        )
    })
}
pub(crate) fn dirty_module(state: &Value) -> bool {
    state["files"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|f| f["dirtySubmodule"] == true)
}
pub(crate) fn push(v: &mut Value, key: &str, item: Value) {
    v[key].as_array_mut().expect("record list").push(item);
}

// A commit only reads the worktree. Capture the three standard stash trees without
// checking files out, so Git's CRLF and encoding filters never rewrite a locked file.
pub(crate) fn protect_commit(repo: &Repository, reference: &str) -> R<String> {
    let temp = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
    let index_tree = repo.git(&["write-tree"])?;
    let index_parent = repo.git(&[
        "commit-tree",
        index_tree.trim(),
        "-p",
        "HEAD",
        "-m",
        "LoomGit index",
    ])?;
    let work = temp.path().join("work");
    repo.git_index(&["read-tree", index_tree.trim()], &work)?;
    repo.git_index(&["add", "-u", "--", "."], &work)?;
    let tree = repo.git_index(&["write-tree"], &work)?;
    let others = repo.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    let files: Vec<_> = others.split_terminator('\0').collect();
    let mut args = vec![
        "commit-tree",
        tree.trim(),
        "-p",
        "HEAD",
        "-p",
        index_parent.trim(),
        "-m",
        reference,
    ];
    let untracked;
    if !files.is_empty() {
        let index = temp.path().join("untracked");
        repo.git_index(&["read-tree", "--empty"], &index)?;
        for path in files {
            repo.git_index(&["--literal-pathspecs", "add", "--", path], &index)?;
        }
        let tree = repo.git_index(&["write-tree"], &index)?;
        untracked = repo.git(&["commit-tree", tree.trim(), "-m", "LoomGit untracked"])?;
        args.extend(["-p", untracked.trim()]);
    }
    let hash = repo.git(&args)?.trim().to_owned();
    repo.git(&["update-ref", reference, &hash])?;
    Ok(hash)
}

pub(crate) fn protect(
    repo: &Repository,
    state: &Value,
    reference: &str,
    on_saved: impl FnOnce(&str) -> R<()>,
) -> R<()> {
    if !dirty(state) {
        return Ok(());
    }
    if dirty_module(state) || conflicts(state) || field(state, "head").is_empty() {
        return Err(
            "子模块有未提交改动、工作区有未合并文件，或仓库尚无首个提交，无法完整保护现场。".into(),
        );
    }
    let old = read_ref(repo, "refs/stash")?;
    let label = format!("LoomGit {reference}");
    repo.git(&["stash", "push", "--include-untracked", "-m", &label])?;
    let hash = read_ref(repo, "refs/stash")?;
    if hash.is_empty()
        || old == hash
        || !repo
            .git(&["log", "-1", "--format=%s", &hash, "--"])?
            .trim_end()
            .ends_with(&label)
    {
        return Err("暂存列表同时发生了变化，请核对 Git stash 记录。".into());
    }
    repo.git(&["update-ref", reference, &hash])?;
    on_saved(&hash)?;
    if read_ref(repo, "refs/stash")? == hash {
        repo.git(&["stash", "drop", "stash@{0}"])?;
    }
    Ok(())
}

pub(crate) fn restore(repo: &Repository, reference: &str) -> R<()> {
    repo.git(&["stash", "apply", "--index", reference])
        .map(|_| ())
}

pub(crate) fn guard_ignored(repo: &Repository, target: &str) -> R<()> {
    fn key(s: &str) -> String {
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.into()
        }
    }
    let raw = repo.git(&[
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
    ])?;
    if raw.is_empty() {
        return Ok(());
    }
    let ignored: HashSet<_> = raw
        .split_terminator('\0')
        .map(|s| key(s.trim_end_matches('/')))
        .collect();
    let mut dirs = HashSet::new();
    for s in &ignored {
        for (i, _) in s.match_indices('/') {
            dirs.insert(&s[..i]);
        }
    }
    for file in repo
        .git(&["ls-tree", "-r", "-z", "--name-only", target])?
        .split_terminator('\0')
    {
        let name = key(file);
        if ignored.contains(&name)
            || dirs.contains(name.as_str())
            || name
                .match_indices('/')
                .any(|(i, _)| ignored.contains(&name[..i]))
        {
            return Err(format!(
                "目标版本会覆盖被 Git 忽略的路径：{file}。请先移走该文件或目录。"
            ));
        }
    }
    Ok(())
}

fn branch_location(repo: &Repository, reference: &str) -> R<String> {
    Ok(repo
        .git(&["for-each-ref", "--format=%(worktreepath)", reference])?
        .trim_end()
        .into())
}

pub(crate) fn initial_branches(repo: &Repository, state: &Value, steps: &[Value]) -> R<Value> {
    let current = field(state, "currentBranch");
    let mut names = HashSet::new();
    if state["detached"] != true {
        names.insert(current);
    }
    for step in steps {
        if matches!(field(step, "operation"), "switch" | "branch") {
            names.insert(field(&step["params"], "branch"));
        }
    }
    let mut heads = json!({});
    for name in names {
        let reference = format!("refs/heads/{name}");
        let hash = read_ref(repo, &reference)?;
        let eligible =
            !hash.is_empty() && name != current && branch_location(repo, &reference)?.is_empty();
        heads[reference] = json!({"before":hash,"after":hash,"eligible":eligible});
    }
    Ok(heads)
}

pub(crate) fn outcome(repo: &Repository, record: &mut Value, state: &Value) -> R<()> {
    record["after"] = json!({"head":state["head"],"currentBranch":state["currentBranch"],"detached":state["detached"]});
    record["afterOperation"] = state["operationInProgress"].clone();
    record["sequencerId"] = state["operationInProgress"]
        .as_str()
        .map_or(Value::Null, |op| json!(crate::merge::sequence_id(repo, op)));
    record["afterHasConflicts"] = json!(conflicts(state));
    if record["preDetached"] != true {
        record["afterOriginalHead"] = json!(read_ref(
            repo,
            &format!("refs/heads/{}", field(record, "branch"))
        )?);
    }
    if let Some(branches) = record["branchHeads"].as_object_mut() {
        for (name, heads) in branches {
            heads["after"] = json!(read_ref(repo, name)?);
        }
    }
    Ok(())
}

fn check_location(repo: &Repository, reference: &str) -> R<()> {
    let loc = branch_location(repo, reference)?;
    if !loc.is_empty()
        && fs::canonicalize(Path::new(&loc)).map_err(|e| e.to_string())?
            != fs::canonicalize(&repo.cwd).map_err(|e| e.to_string())?
    {
        return Err("受影响的分支已在其他工作树检出。".into());
    }
    Ok(())
}

fn save_conflict_files(repo: &Repository, head: &str, reference: &str) -> R<()> {
    let dir = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
    let index = dir.path().join("index");
    let temp_git = |cmd: &[&str]| {
        let mut args = vec!["-c", "core.splitIndex=false"];
        args.extend_from_slice(cmd);
        repo.git_index(&args, &index)
    };
    temp_git(&["read-tree", head])?;
    temp_git(&["add", "-A"])?;
    let tree = temp_git(&["write-tree"])?;
    let hash = repo.git(&[
        "-c",
        "user.name=LoomGit",
        "-c",
        "user.email=loomgit@localhost",
        "-c",
        "commit.gpgSign=false",
        "commit-tree",
        tree.trim(),
        "-p",
        head,
        "-m",
        "LoomGit: working files before conflict rollback",
    ])?;
    repo.git(&["update-ref", reference, hash.trim()])?;
    Ok(())
}

pub(crate) fn rollback_record(
    repo: &Repository,
    mut rec: Value,
    expected: Option<&Value>,
) -> R<Value> {
    let mut state = repo.state()?;
    require_checkout(&state, expected)?;
    if rec["repoPath"] != json!(repo.cwd) || !matches!(field(&rec, "status"), "ready" | "failed") {
        return Err("这条记录当前无法回滚。".into());
    }
    let before = field(&rec, "preHead").to_owned();
    let version_two = rec["version"] == 2;
    if !oid(&before) || (version_two && read_ref(repo, field(&rec, "backupRef"))? != before) {
        return Err("找不到对应的备份引用。".into());
    }
    let branch = field(&rec, "branch").to_owned();
    let detached = if version_two {
        rec["preDetached"] == true
    } else {
        branch == "HEAD"
    };
    let original = format!("refs/heads/{branch}");
    if version_two {
        require_checkout(&state, Some(&rec["after"]))?;
    } else if state["currentBranch"] != branch {
        return Err(format!("恢复点属于 {branch}。请先切回对应分支。"));
    }
    for key in ["commands", "protectedChanges", "rollbackRefs"] {
        if rec[key].is_null() {
            rec[key] = json!([]);
        }
        if !rec[key].is_array() {
            return Err("恢复记录格式无效。".into());
        }
    }
    let orig_head = if detached {
        String::new()
    } else {
        read_ref(repo, &original)?
    };
    if !detached && (orig_head.is_empty() || (version_two && rec["afterOriginalHead"] != orig_head))
    {
        return Err("原分支已变化，请从备份引用创建恢复分支。".into());
    }
    let mut affected = Vec::new();
    for (reference, h) in rec["branchHeads"].as_object().into_iter().flatten() {
        if h["eligible"] != true || h["before"] == h["after"] {
            continue;
        }
        if read_ref(repo, reference)? != field(h, "after") {
            return Err(format!("{reference} 已有后续提交。"));
        }
        check_location(repo, reference)?;
        affected.push((
            reference.clone(),
            field(h, "before").to_owned(),
            field(h, "after").to_owned(),
        ));
    }
    let initial = rec["stashRef"]
        .as_str()
        .or(rec["stashHash"].as_str())
        .unwrap_or("")
        .to_owned();
    if !initial.is_empty() && read_ref(repo, &format!("{initial}^{{commit}}"))?.is_empty() {
        return Err("找不到执行前的工作区快照。".into());
    }
    let op = field(&state, "operationInProgress").to_owned();
    if (!op.is_empty() && rec["afterOperation"] != op)
        || (op.is_empty() && conflicts(&state) && rec["afterHasConflicts"] != true)
        || dirty_module(&state)
    {
        return Err("工作区有其他进行中的操作、冲突或子模块改动。".into());
    }
    guard_ignored(repo, &before)?;
    if !op.is_empty() || conflicts(&state) {
        guard_ignored(repo, field(&state, "head"))?;
    }
    if !detached && (state["detached"] == true || state["currentBranch"] != branch) {
        check_location(repo, &original)?;
        if orig_head != before {
            guard_ignored(repo, &orig_head)?;
        }
    }
    let rescue = format!("refs/loomgit/rollback/{}", Uuid::new_v4());
    rec["status"] = json!("rollback-failed");
    save(repo, &rec)?;
    let result = (|| -> R<()> {
        let head = field(&state, "head");
        if !head.is_empty() {
            let reference = format!("{rescue}/head");
            repo.git(&["update-ref", &reference, head])?;
            rec["rollbackRef"] = json!(reference);
            save(repo, &rec)?;
        }
        for (i, (reference, _, after)) in affected.iter().enumerate() {
            let backup = format!("{rescue}/branch-{}", i + 1);
            repo.git(&["update-ref", &backup, after])?;
            push(
                &mut rec,
                "rollbackRefs",
                json!({"ref":reference,"backup":backup}),
            );
            save(repo, &rec)?;
        }
        if !op.is_empty() || conflicts(&state) {
            let reference = format!("{rescue}/conflict-files");
            save_conflict_files(repo, head, &reference)?;
            rec["conflictRef"] = json!(reference);
            save(repo, &rec)?;
            if op.is_empty() {
                repo.git(&["reset", "--hard", "HEAD", "--"])?;
            } else {
                repo.git(&[&op, "--abort"])?;
            }
            state = repo.state()?;
        }
        let reference = format!("{rescue}/worktree");
        protect(repo, &state, &reference, |_| {
            push(&mut rec, "protectedChanges", json!(reference));
            save(repo, &rec)
        })?;
        if detached {
            repo.git(&["switch", "--no-overwrite-ignore", "--detach", &before])?;
        } else if state["detached"] == true || state["currentBranch"] != branch {
            repo.git(&["switch", "--no-overwrite-ignore", &branch])?;
        }
        repo.git(&["reset", "--hard", &before, "--"])?;
        push(
            &mut rec,
            "commands",
            json!(format!("git reset --hard {before} --")),
        );
        for (reference, prior, after) in affected {
            repo.git(&["update-ref", &reference, &prior, &after])?;
            push(
                &mut rec,
                "commands",
                json!(format!("git update-ref {reference} {prior} {after}")),
            );
        }
        if !initial.is_empty() {
            restore(repo, &initial)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        rec["summary"] = json!(format!("回滚中断：{e}"));
        save(repo, &rec)?;
        return Err(e);
    }
    rec["status"] = json!("completed");
    rec["summary"] = json!("已恢复起始提交与当时保存的改动。");
    save(repo, &rec)?;
    Ok(rec)
}
