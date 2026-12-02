mod absorb;
mod editor;
mod extract;

use crate::{
    plan::{field, oid},
    recovery,
    repository::Result,
    require_checkout, Repository,
};
pub use editor::editor_entry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
struct Step {
    hash: String,
    action: String,
    #[serde(default)]
    message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    base: String,
    tip: String,
    tip_branch: String,
    steps: Vec<Step>,
    refs: BTreeMap<String, String>,
    update_refs: bool,
}

#[derive(Serialize, Deserialize)]
struct Session {
    id: String,
    git_dir: PathBuf,
    steps: Vec<Step>,
    #[serde(default)]
    autosquash: bool,
    #[serde(default)]
    residual: String,
    #[serde(default)]
    extract: Option<extract::Extraction>,
}

fn session_path(repo: &Repository) -> PathBuf {
    repo.git_dir.join("loomgit/rebase-state.json")
}

fn save_session(repo: &Repository, s: &Session) -> Result<()> {
    let path = session_path(repo);
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, s).map_err(|e| e.to_string())?;
    tmp.flush().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

fn commit_id(repo: &Repository, revision: &str) -> Result<String> {
    if revision.is_empty() || revision.starts_with('-') || revision.chars().any(char::is_control) {
        return Err("请输入有效的基准分支或提交。".into());
    }
    Ok(repo
        .git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])?
        .trim()
        .into())
}

fn supports_update_refs(repo: &Repository) -> Result<bool> {
    let (_, help) = repo.git_status(&["rebase", "-h"])?;
    Ok(update_refs_option(&help))
}

fn update_refs_option(help: &str) -> bool {
    help.split_whitespace()
        .any(|word| matches!(word, "--update-refs" | "--[no-]update-refs"))
}

fn preview(repo: &Repository, state: &Value, p: &Value, descendants: bool) -> Result<Plan> {
    let current = field(state, "currentBranch");
    if state["detached"] == true || !oid(field(state, "head")) {
        return Err("历史改写需要检出含提交的本地分支。".into());
    }
    let mut tip_branch = current.to_owned();
    if let Some(requested) = p["tipBranch"].as_str().filter(|s| !s.is_empty()) {
        repo.git(&["check-ref-format", &format!("refs/heads/{requested}")])?;
        let tip = commit_id(repo, &format!("refs/heads/{requested}"))?;
        if repo
            .git_status(&["merge-base", "--is-ancestor", "HEAD", &tip])?
            .0
            != 0
        {
            return Err("栈顶必须包含当前检出的提交。".into());
        }
        tip_branch = requested.into();
    } else if descendants {
        let listing = repo.git(&[
            "for-each-ref",
            "--contains=HEAD",
            "--format=%(objectname) %(refname:lstrip=2)",
            "refs/heads",
        ])?;
        let candidates: Vec<_> = listing.lines().filter_map(|l| l.split_once(' ')).collect();
        if candidates.len() > 1 {
            let mut args = vec!["merge-base", "--independent"];
            args.extend(candidates.iter().map(|(h, _)| *h));
            let tips = repo.git(&args)?;
            if tips.lines().count() == 1 && tips.trim() != field(state, "head") {
                tip_branch = candidates
                    .iter()
                    .find(|(h, _)| *h == tips.trim())
                    .unwrap()
                    .1
                    .to_owned();
            }
        }
    }
    if current.starts_with('-') || tip_branch.starts_with('-') {
        return Err("分支名不能以选项前缀开头。".into());
    }
    let tip = commit_id(repo, &format!("refs/heads/{tip_branch}"))?;
    let base = if let Some(base) = p["base"].as_str() {
        if base.is_empty() {
            String::new()
        } else {
            commit_id(repo, base)?
        }
    } else {
        let mut base = String::new();
        for r in [
            "@{upstream}",
            "refs/heads/main",
            "refs/heads/master",
            "HEAD^",
        ] {
            if let Ok(id) = commit_id(repo, r) {
                if id == field(state, "head") {
                    continue;
                }
                if let Ok(common) = repo.git(&["merge-base", "HEAD", &id]) {
                    base = common.trim().into();
                    break;
                }
            }
        }
        base
    };
    if !base.is_empty()
        && repo
            .git_status(&["merge-base", "--is-ancestor", &base, &tip])?
            .0
            != 0
    {
        return Err("基准提交必须是所选提交栈的祖先。".into());
    }
    let range = if base.is_empty() {
        tip.clone()
    } else {
        format!("{base}..{tip}")
    };
    let raw = repo.git(&[
        "log",
        "--topo-order",
        "--reverse",
        "-z",
        "--format=%H%x00%P%x00%B",
        &range,
        "--",
    ])?;
    let mut it = raw.split_terminator('\0');
    let mut steps = Vec::new();
    while let Some(hash) = it.next() {
        let parents = it.next().ok_or("提交元数据不完整。")?;
        if parents.split_whitespace().count() > 1 {
            return Err("所选区间含合并节点，请选择线性提交栈。".into());
        }
        let message = it.next().ok_or("缺少提交说明。")?;
        steps.push(Step {
            hash: hash.into(),
            action: "pick".into(),
            message: message.trim_end_matches('\n').into(),
        });
    }
    let stack: BTreeSet<_> = steps.iter().map(|s| s.hash.as_str()).collect();
    let mut refs = BTreeMap::new();
    for line in repo
        .git(&[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(worktreepath)",
            "refs/heads",
        ])?
        .lines()
    {
        let v: Vec<_> = line.splitn(3, '\t').collect();
        if v.len() != 3 || !stack.contains(v[1]) {
            continue;
        }
        if !v[2].is_empty() && v[0] != format!("refs/heads/{current}") {
            return Err(format!("分支 {} 已在另一工作树检出。", v[0]));
        }
        refs.insert(v[0].into(), v[1].into());
    }
    let update_refs = supports_update_refs(repo)?;
    if !update_refs && refs.len() > 1 {
        return Err("同步堆叠分支需要支持 --update-refs 的 Git 2.38 或更高版本。".into());
    }
    Ok(Plan {
        base,
        tip,
        tip_branch,
        steps,
        refs,
        update_refs,
    })
}

fn plan_key(plan: &Plan) -> Result<String> {
    Ok(loomgit_patch::sha256(
        &serde_json::to_vec(plan).map_err(|e| e.to_string())?,
    ))
}

fn validated_steps(plan: &Plan, p: &Value) -> Result<Vec<Step>> {
    if p["previewKey"] != plan_key(plan)? {
        return Err("提交栈已变化，请重新预览。".into());
    }
    let steps: Vec<Step> =
        serde_json::from_value(p["steps"].clone()).map_err(|_| "变基序列格式无效。")?;
    let expected: BTreeSet<_> = plan.steps.iter().map(|s| &s.hash).collect();
    if steps.len() != expected.len()
        || steps.iter().map(|s| &s.hash).collect::<BTreeSet<_>>() != expected
    {
        return Err("变基序列与预览的提交不一致。".into());
    }
    let mut picked = false;
    for s in &steps {
        match s.action.as_str() {
            "pick" | "edit" => picked = true,
            "reword" => {
                message(&s.message)?;
                picked = true;
            }
            "fixup" | "squash" if picked => {}
            "drop" => {}
            _ => return Err("动作无效，合并提交前必须保留一个前置提交。".into()),
        }
    }
    if steps.is_empty() || (!picked && plan.base.is_empty()) {
        return Err("变基后必须保留一个基准或根提交。".into());
    }
    Ok(steps)
}

fn message(s: &str) -> Result<()> {
    if s.trim().is_empty() || s.contains('\0') || s.chars().count() > 16000 {
        return Err("请填写 1 至 16000 字的提交说明。".into());
    }
    Ok(())
}

fn start(
    repo: &Repository,
    state: &Value,
    plan: &Plan,
    title: &str,
    steps: Vec<Step>,
) -> Result<(Session, Value)> {
    if state["operationInProgress"].is_string()
        || recovery::conflicts(state)
        || recovery::dirty_module(state)
    {
        return Err("请先完成当前序列或处理子模块改动。".into());
    }
    if session_path(repo).exists() {
        let prior: Session =
            serde_json::from_slice(&fs::read(session_path(repo)).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if recovery::load(repo, &prior.id)?["status"] != "completed" {
            return Err("上次历史改写仍待处理，请先回滚其恢复记录。".into());
        }
        fs::remove_file(session_path(repo)).map_err(|e| e.to_string())?;
    }
    for target in [&plan.base, &plan.tip] {
        if !target.is_empty() {
            recovery::guard_ignored(repo, target)?;
        }
    }
    let mut record = recovery::new_record(repo, state, title);
    let id = field(&record, "id").to_owned();
    let root = format!("refs/loomgit/backup/{id}");
    let reference = format!("{root}/head");
    repo.git(&["update-ref", &reference, field(state, "head")])?;
    record["backupRef"] = json!(reference);
    record["branchHeads"] = json!({});
    for (name, hash) in &plan.refs {
        let backup = format!("{root}/{}", name.trim_start_matches("refs/"));
        repo.git(&["update-ref", &backup, hash])?;
        record["branchHeads"][name] = json!({"before":hash,"after":hash,"backup":backup,"eligible": *name!=format!("refs/heads/{}",field(state,"currentBranch"))});
    }
    if recovery::dirty(state) {
        let reference = format!("{root}/worktree");
        recovery::protect_commit(repo, &reference)?;
        record["stashRef"] = json!(reference);
    }
    recovery::save(repo, &record)?;
    let session = Session {
        id,
        git_dir: repo.git_dir.clone(),
        steps,
        autosquash: false,
        residual: String::new(),
        extract: None,
    };
    save_session(repo, &session)?;
    Ok((session, record))
}

fn save_residual(repo: &Repository, s: &mut Session) -> Result<()> {
    let state = repo.state()?;
    let reference = format!("refs/loomgit/backup/{}/reapply", s.id);
    recovery::protect(repo, &state, &reference, |_| {
        s.residual = reference.clone();
        save_session(repo, s)
    })
}

fn git_editor(repo: &Repository, args: &[&str]) -> Result<()> {
    let exe = dunce::canonicalize(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut exe = exe.to_str().ok_or("可执行文件路径编码无效。")?.to_owned();
    if cfg!(windows) {
        exe = exe.replace('\\', "/");
    }
    let quoted = format!("'{}'", exe.replace('\'', "'\\''"));
    repo.run_editor(args, &quoted, &session_path(repo))
}

fn launch(repo: &Repository, plan: &Plan, autosquash: bool) -> Result<()> {
    // Git excludes every checked-out branch while it builds the update-ref todo.
    // Select the actual stack tip first so the originally checked-out lower branch moves too.
    if repo.git(&["symbolic-ref", "--short", "HEAD"])?.trim() != plan.tip_branch {
        repo.git(&["switch", "--no-overwrite-ignore", "--", &plan.tip_branch])?;
    }
    let mut args = vec![
        "-c",
        "rebase.abbreviateCommands=false",
        "-c",
        "rebase.instructionFormat=%s",
        "-c",
        "core.commentChar=#",
        "rebase",
        "--interactive",
        "--no-autostash",
        "--no-rebase-merges",
        "--no-fork-point",
        "--empty=keep",
        "--reapply-cherry-picks",
    ];
    if plan.update_refs {
        args.push("--update-refs");
    }
    args.push(if autosquash {
        "--autosquash"
    } else {
        "--no-autosquash"
    });
    args.push(if plan.base.is_empty() {
        "--root"
    } else {
        &plan.base
    });
    args.push(&plan.tip_branch);
    git_editor(repo, &args)
}

fn finish(
    repo: &Repository,
    s: &Session,
    r: &mut Value,
    run: Result<()>,
    details: Value,
) -> Result<Value> {
    let mut state = repo.state()?;
    let paused = state["operationInProgress"] == "rebase";
    let result = if paused {
        Ok(())
    } else {
        run.clone().and_then(|_| {
            if field(&state, "currentBranch") != field(r, "branch") {
                repo.git(&["switch", "--no-overwrite-ignore", field(r, "branch")])?;
            }
            if !s.residual.is_empty() {
                recovery::restore(repo, &s.residual)?;
            }
            if let Some(e) = &s.extract {
                e.finish(repo)?;
            }
            Ok(())
        })
    };
    state = repo.state()?;
    recovery::outcome(repo, r, &state)?;
    r["status"] = json!(if result.is_err() { "failed" } else { "ready" });
    let summary = if paused {
        run.err()
            .unwrap_or_else(|| "已停在指定提交，可在工作区编辑后继续。".into())
    } else if let Err(e) = &result {
        format!("历史改写中断，可通过恢复记录还原：{e}")
    } else {
        "历史改写完成，可在恢复记录中撤销。".into()
    };
    r["summary"] = json!(summary);
    recovery::save(repo, r)?;
    if !paused {
        fs::remove_file(session_path(repo)).map_err(|e| e.to_string())?;
    }
    result?;
    Ok(
        json!({"ok":true,"paused":paused,"message":summary,"recovery":r,"details":details,"snapshot":repo.snapshot()?}),
    )
}

#[cfg(test)]
mod tests {
    use super::update_refs_option;

    #[test]
    fn recognizes_update_refs_in_both_git_help_formats() {
        assert!(update_refs_option("    --update-refs    update branches"));
        assert!(update_refs_option(
            "    --[no-]update-refs    update branches"
        ));
        assert!(!update_refs_option("    --no-fork-point    rebase commits"));
    }
}

/// Called under the repository write lease so edits, branch restoration and recovery stay ordered.
pub fn sequencer(repo: &Repository, action: &str) -> Option<Result<Value>> {
    if !session_path(repo).is_file() {
        return None;
    }
    Some((|| {
        let s: Session =
            serde_json::from_slice(&fs::read(session_path(repo)).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let mut r = recovery::load(repo, &s.id)?;
        if r["sequencerId"]
            .as_str()
            .is_some_and(|id| id != crate::merge::sequence_id(repo, "rebase"))
        {
            return Err("Git 当前序列与此恢复点不一致，请先处理当前变基。".into());
        }
        if action == "abort" {
            recovery::outcome(repo, &mut r, &repo.state()?)?;
            r["status"] = json!("ready");
            let result = recovery::rollback_record(repo, r, None)?;
            fs::remove_file(session_path(repo)).map_err(|e| e.to_string())?;
            return Ok(
                json!({"ok":true,"message":result["summary"],"snapshot":repo.snapshot()?,"recovery":result}),
            );
        }
        let flag = match action {
            "continue" => "--continue",
            "skip" => "--skip",
            _ => return Err("未知序列操作。".into()),
        };
        let run = git_editor(repo, &["rebase", flag]);
        finish(repo, &s, &mut r, run, Value::Null)
    })())
}

impl Repository {
    pub fn rebase(&self, method: &str, p: &Value) -> Result<Value> {
        if method == "rebase.preview" {
            let plan = preview(self, &self.state()?, p, true)?;
            let key = plan_key(&plan)?;
            let mut result = json!(plan);
            result["previewKey"] = json!(key);
            return Ok(result);
        }
        if method == "commit.extractPatch" && p["preview"] == true {
            return extract::inspect(self, p);
        }
        self.with_write(|| {
            let state = self.state()?;
            require_checkout(&state, p.get("expected"))?;
            match method {
                "rebase.execute" => {
                    let plan = preview(self, &state, p, true)?;
                    let steps = validated_steps(&plan, p)?;
                    let (mut s, mut r) = start(self, &state, &plan, "交互式变基", steps)?;
                    let run = save_residual(self, &mut s).and_then(|_| launch(self, &plan, false));
                    finish(self, &s, &mut r, run, Value::Null)
                }
                "rebase.absorb" => absorb::execute(self, &state, p),
                "commit.extractPatch" => extract::execute(self, &state, p),
                _ => Err("未知的历史改写方法。".into()),
            }
        })
    }
}
