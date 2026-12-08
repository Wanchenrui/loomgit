use crate::{
    diagnostics::{failure, sanitize},
    plan::{changes_worktree, command_line, commands, field, needs_clean, oid, validate_plan},
    recovery::*,
    require_checkout, Repository,
};
use serde_json::{json, Value};

pub use crate::recovery::list_records;
type R<T> = Result<T, String>;
type Progress = std::sync::Arc<dyn Fn(Value) + Send + Sync>;
thread_local! {
    static PROGRESS: std::cell::RefCell<Option<Progress>> = Default::default();
    static STEP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

pub fn with_progress<T>(notify: Progress, run: impl FnOnce() -> T) -> T {
    let old = PROGRESS.with(|p| p.replace(Some(notify)));
    let result = run();
    PROGRESS.with(|p| p.replace(old));
    result
}

pub(crate) fn hook_output(path: &std::path::Path) -> Option<impl Fn(&str) + Send> {
    let notify = PROGRESS.with(|p| p.borrow().clone())?;
    let index = STEP.with(|s| s.get())?;
    let path = path.to_owned();
    Some(move |line: &str| {
        notify(json!({"repoPath":path,"stepIndex":index,"stream":"stderr","line":sanitize(line)}))
    })
}

fn prepare(
    repo: &Repository,
    step: &Value,
    state: &Value,
    reviewed: &Value,
) -> R<Vec<Vec<String>>> {
    let op = field(step, "operation");
    let params = &step["params"];
    let mut ctx = json!({});
    if matches!(op, "fetch" | "push" | "pull") {
        let snapshot = if state.get("remotes").is_some() {
            state.clone()
        } else {
            repo.snapshot()?
        };
        let up = &snapshot["upstream"];
        let mut remote = field(params, "remote");
        if remote.is_empty() {
            remote = field(&snapshot, "defaultRemote");
        }
        if op == "pull" {
            if !up.is_object() {
                if params["skipWithoutUpstream"] == true {
                    return Ok(Vec::new());
                }
                return Err("当前分支尚未设置上游。首次发布分支时请先推送。".into());
            }
            remote = field(up, "remote");
            ctx["pullRef"] = up["ref"].clone();
        }
        if !(op == "pull" && remote == ".")
            && (remote.starts_with('-')
                || !snapshot["remotes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| r["name"] == remote))
        {
            return Err("请选择仓库中已配置的远程。".into());
        }
        ctx["remote"] = json!(remote);
        if op == "push" {
            if state["detached"] == true {
                return Err("推送需要当前检出分支。".into());
            }
            if field(state, "head").is_empty() {
                return Err("请先创建首个提交，再推送分支。".into());
            }
            ctx["setUpstream"] = json!(!up.is_object());
            let reference = if up["remote"] == remote {
                field(up, "ref").to_owned()
            } else {
                format!("refs/heads/{}", field(state, "currentBranch"))
            };
            if !reference.starts_with("refs/heads/") {
                return Err("推送目标需要是远程分支。".into());
            }
            if params["forceWithLease"] == true {
                if up["remote"] != remote
                    || reviewed["remote"] != remote
                    || reviewed["ref"] != reference
                    || !oid(field(reviewed, "head"))
                {
                    return Err("带租约推送需要已核对的上游分支和远程提交。".into());
                }
                ctx["lease"] = reviewed["head"].clone();
            }
            ctx["pushRef"] = json!(reference);
        }
    }
    if op == "reflog" && field(state, "head").is_empty() {
        return Ok(Vec::new());
    }
    if op == "stash-pop" && read_ref(repo, "refs/stash")?.is_empty() {
        return Err("没有可恢复的暂存。".into());
    }
    if matches!(
        op,
        "merge" | "rebase" | "cherry-pick" | "reset-soft" | "reset-hard" | "revert" | "recovery"
    ) {
        let name = field(params, "target");
        let target = read_ref(repo, &format!("{name}^{{commit}}"))?;
        if target.is_empty() {
            return Err(format!("找不到目标提交或引用：{name}"));
        }
        if matches!(op, "reset-hard" | "rebase") {
            guard_ignored(repo, &target)?;
        }
        if matches!(op, "cherry-pick" | "revert") {
            let n = repo
                .git(&["show", "-s", "--format=%P", &target, "--"])?
                .split_whitespace()
                .count() as u64;
            let mainline = params["mainline"].as_u64();
            if n > 1 && mainline.is_none() {
                return Err("目标是合并提交，请指定主线父提交序号。".into());
            }
            if mainline.is_some_and(|p| p > n) {
                return Err(format!("目标提交只有 {n} 个父提交，请检查主线序号。"));
            }
        }
    }
    Ok(commands(step, &ctx))
}

pub fn preview_plan(repo: &Repository, steps: &Value) -> R<Value> {
    let checked = crate::plan::validate(steps, true)?;
    let state = repo.snapshot()?;
    if !state["operationInProgress"].is_null() || conflicts(&state) {
        return Err("请先处理当前操作和冲突。".into());
    }
    let mut commands = Vec::new();
    for step in checked {
        for args in prepare(repo, step, &state, &state["upstream"])? {
            commands.push(command_line(&args));
        }
    }
    Ok(json!({"steps": steps, "commands":commands}))
}

fn execute(
    repo: &Repository,
    title: &str,
    steps: &Value,
    confirms: &Value,
    expected: Option<&Value>,
) -> R<Value> {
    let steps = validate_plan(steps)?;
    for step in steps {
        let op = field(step, "operation");
        if confirms["rewrite"] != true
            && (matches!(op, "rebase" | "reset-soft")
                || op == "push" && step["params"]["forceWithLease"] == true
                || op == "commit" && step["params"]["amend"] == true)
        {
            return Err("改写历史需要重新核对并确认。".into());
        }
        if op == "reset-hard" && confirms["destructive"] != true {
            return Err("硬重置需要重新核对并确认。".into());
        }
    }
    let mut state = repo.snapshot()?;
    require_checkout(&state, expected)?;
    let has_local_steps = steps
        .iter()
        .any(|s| changes_worktree(field(s, "operation")));
    if has_local_steps && (!state["operationInProgress"].is_null() || conflicts(&state)) {
        return Err("仓库有进行中的操作或未合并文件，请先处理。".into());
    }
    if dirty_module(&state)
        && steps.iter().any(|s| {
            let op = field(s, "operation");
            changes_worktree(op) && op != "commit" && op != "branch"
        })
    {
        return Err("子模块有未提交改动，请先在子模块中处理。".into());
    }
    if field(&state, "head").is_empty()
        && steps
            .iter()
            .take_while(|s| s["operation"] != "commit")
            .any(|s| !matches!(field(s, "operation"), "branch" | "fetch" | "reflog"))
    {
        return Err("仓库尚无首个提交，请先提交后再运行这项操作。".into());
    }
    let reviewed = expected.unwrap_or(&state)["upstream"].clone();
    let mut first = Some(prepare(repo, &steps[0], &state, &reviewed)?);
    let mut rec = new_record(
        repo,
        &state,
        &sanitize(title).chars().take(120).collect::<String>(),
    );
    let id = field(&rec, "id").to_owned();
    let mut logs = Vec::new();
    let mut entries = None;
    let mut pending: Option<(String, Value)> = None;
    let mut started_mutation = false;
    let run = (|| -> R<()> {
        if has_local_steps {
            if !field(&state, "head").is_empty() {
                rec["branchHeads"] = initial_branches(repo, &state, steps)?;
            }
            outcome(repo, &mut rec, &state)?;
            save(repo, &rec)?;
        }
        for (i, step) in steps.iter().enumerate() {
            let op = field(step, "operation");
            let cmds = match first.take() {
                Some(cmds) => cmds,
                None => prepare(repo, step, &state, &reviewed)?,
            };
            if cmds.is_empty() {
                if op == "reflog" {
                    entries = Some(json!([]));
                    logs.push("仓库还没有 HEAD 引用日志。".into());
                } else {
                    logs.push("当前分支尚未设置上游，跳过快进同步。".into());
                }
                continue;
            }
            // A pull may be skipped on an unpublished branch. Capture the first actual write.
            let first_write = changes_worktree(op) && !started_mutation;
            if first_write {
                started_mutation = true;
                let original = json!({"head":rec["preHead"],"currentBranch":rec["branch"],"detached":rec["preDetached"]});
                require_checkout(&state, Some(&original))?;
                let head = field(&state, "head");
                if !head.is_empty() {
                    let backup = format!("refs/loomgit/backup/{id}");
                    repo.git(&["update-ref", &backup, head])?;
                    rec["backupRef"] = json!(backup);
                    save(repo, &rec)?;
                }
            }
            let initial = first_write && rec["backupRef"].is_string();
            if op == "commit" && initial && dirty(&state) {
                let reference = format!("refs/loomgit/worktree/{id}");
                rec["stashHash"] = json!(protect_commit(repo, &reference)?);
                rec["stashRef"] = json!(reference);
                rec["stashRestored"] = json!(true);
                save(repo, &rec)?;
            } else if dirty(&state) && (initial || needs_clean(op)) {
                let reference = if initial {
                    format!("refs/loomgit/worktree/{id}")
                } else {
                    format!("refs/loomgit/step/{id}-{}", i + 1)
                };
                protect(repo, &state, &reference, |hash| {
                    pending = Some((reference.clone(), state.clone()));
                    if initial {
                        rec["stashRef"] = json!(reference);
                        rec["stashHash"] = json!(hash);
                    } else {
                        push(&mut rec, "protectedChanges", json!(reference));
                    }
                    save(repo, &rec)
                })?;
                if !needs_clean(op) {
                    restore(repo, &reference)?;
                    pending = None;
                    rec["stashRestored"] = json!(true);
                }
            }
            if op == "commit" && step["params"]["amend"] == true {
                repo.git(&[
                    "update-ref",
                    &format!("refs/loomgit/backup/{id}-amend-{i}"),
                    "HEAD",
                ])?;
            }
            if op == "stash-pop" {
                let reference = format!("refs/loomgit/stash/{id}-{}", i + 1);
                repo.git(&["update-ref", &reference, "refs/stash"])?;
                push(&mut rec, "protectedChanges", json!(reference));
                save(repo, &rec)?;
            }
            if op == "commit" {
                let previous = STEP.with(|s| s.replace(Some(i)));
                let result = crate::changelist::commit(repo, &state, &step["params"], &cmds);
                STEP.with(|s| s.set(previous));
                result?;
                logs.extend(cmds.iter().map(|args| sanitize(&command_line(args))));
            } else {
                for args in cmds {
                    let line = sanitize(&command_line(&args));
                    let borrowed: Vec<_> = args.iter().map(String::as_str).collect();
                    if let Err(e) = repo.git(&borrowed) {
                        logs.push(format!("失败 · {line}"));
                        return Err(e);
                    }
                    logs.push(line);
                }
            }
            if op == "reflog" {
                entries = Some(repo.read_reflog()?);
            }
            if changes_worktree(op) {
                let next = repo.state()?;
                if op == "commit"
                    && step["params"]["amend"] != true
                    && next["head"] == state["head"]
                {
                    return Err("nothing to commit, working tree clean".into());
                }
                state = next;
                if conflicts(&state) || !state["operationInProgress"].is_null() {
                    return Err("CONFLICT: Git 操作留下未合并文件。".into());
                }
            } else if op == "fetch" || op == "push" {
                state = repo.state()?;
            }
            if let Some((reference, _)) = pending.take() {
                if op != "reset-hard" {
                    rec["stashApplyAttempted"] = json!(true);
                    restore(repo, &reference)?;
                    if rec["stashRef"] == reference {
                        rec["stashRestored"] = json!(true);
                    }
                    logs.push(format!("git stash apply --index {reference}"));
                    state = repo.state()?;
                }
            }
            if has_local_steps {
                rec["commands"] = json!(logs);
                outcome(repo, &mut rec, &state)?;
                save(repo, &rec)?;
            }
        }
        Ok(())
    })();
    let mut error = run.err().map(|s| sanitize(&s));
    if let (Some(e), Some((reference, previous))) = (&mut error, pending) {
        if let Ok(now) = repo.state() {
            if now["operationInProgress"].is_null()
                && !dirty(&now)
                && require_checkout(&now, Some(&previous)).is_ok()
            {
                match restore(repo, &reference) {
                    Ok(()) => {
                        if rec["stashRef"] == reference {
                            rec["stashRestored"] = json!(true);
                        }
                        logs.push(format!("git stash apply --index {reference}"));
                    }
                    Err(why) => e.push_str(&format!("\n恢复未提交改动时中断：{}", sanitize(&why))),
                }
            }
        }
    }
    rec["commands"] = json!(logs);
    rec["status"] = json!(if error.is_some() {
        "failed"
    } else if rec["backupRef"].is_string() {
        "ready"
    } else if started_mutation || steps.iter().any(|s| s["operation"] == "recovery") {
        "recorded"
    } else {
        "remote"
    });
    rec["summary"] = json!(match &error {
        Some(e) => format!("执行中断：{e}"),
        None if rec["backupRef"].is_string() => "已保存执行前提交。".into(),
        None => "操作已完成。".into(),
    });
    let mut result = match &error {
        Some(e) => failure(e),
        None => json!({"ok":true,"message":rec["summary"]}),
    };
    result["logs"] = json!(logs);
    if let Some(v) = entries {
        result["entries"] = v;
    }
    let mut warnings = Vec::new();
    match repo.snapshot() {
        Ok(v) => result["snapshot"] = v,
        Err(e) => warnings.push(format!("读取最新快照失败：{}", sanitize(&e))),
    }
    if has_local_steps || !logs.is_empty() {
        let save_result = (|| {
            if has_local_steps {
                let current = match result.get("snapshot") {
                    Some(v) => v.clone(),
                    None => repo.state()?,
                };
                outcome(repo, &mut rec, &current)?;
            }
            save(repo, &rec)
        })();
        if let Err(e) = save_result {
            warnings.push(format!("恢复记录写入失败：{}", sanitize(&e)));
        }
        result["recovery"] = rec;
    }
    result["warning"] = json!(warnings.join(" "));
    Ok(result)
}

pub fn execute_plan(
    repo: &Repository,
    title: &str,
    steps: &Value,
    confirmations: &Value,
    expected: Option<&Value>,
) -> R<Value> {
    Ok(repo
        .with_write(|| execute(repo, title, steps, confirmations, expected))
        .unwrap_or_else(|e| failure(&e)))
}

pub fn rollback(repo: &Repository, id: &str, expected: Option<&Value>) -> R<Value> {
    let result = repo.with_write(|| {
        let record = rollback_record(repo,load(repo,id)?,expected)?;
        Ok(json!({"ok":true,"message":record["summary"],"logs":record["commands"],"recovery":record}))
    });
    let mut result = result.unwrap_or_else(|e| failure(&e));
    match repo.snapshot() {
        Ok(v) => result["snapshot"] = v,
        Err(e) => result["warning"] = json!(sanitize(&e)),
    }
    Ok(result)
}
