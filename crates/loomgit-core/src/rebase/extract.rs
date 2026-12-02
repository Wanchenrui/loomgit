use super::absorb::{blob, write_entry, Blob};
use super::*;
use loomgit_patch::{lines, Patch, Row};

#[derive(Serialize, Deserialize)]
pub(super) struct Extraction {
    original: String,
    reduced: String,
    path: String,
    destination: String,
}

impl Extraction {
    pub(super) fn finish(&self, repo: &Repository) -> Result<()> {
        if self.destination == "commit" {
            return Ok(());
        }
        if self.reduced.is_empty() {
            return Err("提交尚未完成拆分，请核对恢复记录。".into());
        }
        let tree = repo.git(&[
            "merge-tree",
            "--write-tree",
            &format!("--merge-base={}", self.reduced),
            "HEAD",
            &self.original,
        ])?;
        let result = tree
            .lines()
            .next()
            .filter(|s| oid(s))
            .ok_or("恢复工作区补丁的树无效。")?;
        if !repo
            .git(&[
                "--literal-pathspecs",
                "status",
                "--porcelain",
                "--",
                &self.path,
            ])?
            .is_empty()
        {
            return Err("目标文件已有改动，已保留原提交与拆分后的提交。".into());
        }
        if repo
            .git_status(&[
                "--literal-pathspecs",
                "diff",
                "--quiet",
                result,
                "HEAD",
                "--",
                &self.path,
            ])?
            .0
            != 0
        {
            recovery::guard_ignored(repo, result)?;
            repo.git(&[
                "--literal-pathspecs",
                "restore",
                "--source",
                result,
                "--worktree",
                "--",
                &self.path,
            ])?;
        }
        Ok(())
    }
}

struct File {
    hash: String,
    parent: String,
    path: String,
    old: Blob,
    new: Blob,
    diff: Patch,
}
fn load(repo: &Repository, p: &Value) -> Result<File> {
    let hash = field(p, "hash");
    if !oid(hash) {
        return Err("请指定完整历史提交编号。".into());
    }
    let parent = repo
        .git(&["show", "-s", "--format=%P", hash, "--"])?
        .trim()
        .to_owned();
    if parent.contains(' ') {
        return Err("合并节点需要先选定主线，不能直接拆行。".into());
    }
    let path = field(p, "path");
    crate::patch::work_path(repo, path)?;
    let blank = || Blob {
        mode: String::new(),
        bytes: Vec::new(),
    };
    let old = if parent.is_empty() {
        blank()
    } else {
        blob(repo, &parent, path)?.unwrap_or_else(blank)
    };
    let new = blob(repo, hash, path)?.unwrap_or_else(blank);
    let diff = Patch::new(&old.bytes, &new.bytes, 3, false);
    if diff.hunks.is_empty() {
        return Err("该文件没有可拆出的变更行。".into());
    }
    Ok(File {
        hash: hash.into(),
        parent,
        path: path.into(),
        old,
        new,
        diff,
    })
}

pub(super) fn inspect(repo: &Repository, p: &Value) -> Result<Value> {
    let file = load(repo, p)?;
    let old = lines(&file.old.bytes);
    let new = lines(&file.new.bytes);
    let codec = loomgit_patch::encoding(
        if file.new.bytes.is_empty() {
            &file.old.bytes
        } else {
            &file.new.bytes
        },
        None,
    )?;
    let mut hunks = Vec::new();
    for (index, range) in file.diff.hunks.iter().enumerate() {
        let rows=file.diff.rows[range.clone()].iter().enumerate().map(|(i,r)|{
            let (kind,b)=match r{Row::Old(a)=>("delete",old[*a]),Row::New(b)=>("add",new[*b]),Row::Both(_,b)=>("context",new[*b]),Row::Bom(add)=>(if *add{"add"}else{"delete"},&b"[UTF-8 BOM]"[..])};
            json!({"lineIndex":i,"kind":kind,"text":codec.decode_without_bom_handling(b).0.trim_end_matches(['\r','\n'])})
        }).collect::<Vec<_>>();
        hunks.push(json!({"hunkIndex":index,"lines":rows}));
    }
    Ok(json!({"hash":file.hash,"path":file.path,"hunks":hunks}))
}

fn reduce(repo: &Repository, file: &File, selection: &Value) -> Result<String> {
    let index = selection["hunkIndex"]
        .as_u64()
        .ok_or("请选择一个差异块。")? as usize;
    let indices = selection
        .get("lineIndices")
        .map(|v| {
            v.as_array()
                .ok_or("行选区格式无效。")?
                .iter()
                .map(|i| {
                    i.as_u64()
                        .map(|i| i as usize)
                        .ok_or_else(|| "行号无效。".into())
                })
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let selected = file.diff.select(index, indices.as_deref())?;
    let data = file.diff.compose(
        &lines(&file.old.bytes),
        &lines(&file.new.bytes),
        &selected,
        true,
    );
    let all = file
        .diff
        .rows
        .iter()
        .enumerate()
        .all(|(i, r)| matches!(r, Row::Both(..)) || selected.contains(&i));
    let mode = if all || file.new.mode.is_empty() {
        &file.old.mode
    } else {
        &file.new.mode
    };
    let tmp = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
    let index = tmp.path().join("index");
    repo.git_index(&["read-tree", &file.hash], &index)?;
    write_entry(repo, &index, &file.path, mode, &data)?;
    Ok(repo.git_index(&["write-tree"], &index)?.trim().into())
}

pub(super) fn execute(repo: &Repository, state: &Value, p: &Value) -> Result<Value> {
    let file = load(repo, p)?;
    let dest = field(p, "destination");
    if !matches!(dest, "worktree" | "commit") {
        return Err("请选择拆回工作区或独立提交。".into());
    }
    if dest == "commit" {
        message(field(p, "message"))?;
    }
    if dest == "worktree"
        && !repo
            .git(&[
                "--literal-pathspecs",
                "status",
                "--porcelain",
                "--",
                &file.path,
            ])?
            .is_empty()
    {
        return Err("请先处理目标路径现有改动，再拆回工作区。".into());
    }
    if repo
        .git_status(&["merge-base", "--is-ancestor", &file.hash, "HEAD"])?
        .0
        != 0
    {
        return Err("只能拆出当前分支祖先提交的改动。".into());
    }
    let tree = reduce(repo, &file, &p["selection"])?;
    let plan = preview(repo, state, &json!({"base":file.parent}), true)?;
    let mut steps = plan.steps.clone();
    steps
        .iter_mut()
        .find(|s| s.hash == file.hash)
        .ok_or("未找到拆分提交。")?
        .action = "edit".into();
    let (mut s, mut r) = start(repo, state, &plan, "拆分历史补丁", steps)?;
    s.extract = Some(Extraction {
        original: file.hash.clone(),
        reduced: String::new(),
        path: file.path,
        destination: dest.into(),
    });
    save_session(repo, &s)?;
    let run = (|| {
        save_residual(repo, &mut s)?;
        launch(repo, &plan, false)?;
        let stopped = fs::read_to_string(repo.git_dir.join("rebase-merge/stopped-sha"))
            .map_err(|e| e.to_string())?;
        if stopped.trim() != file.hash {
            return Err("Git 停在其他提交，已保留原现场。".into());
        }
        repo.git(&["read-tree", "-u", "-m", "HEAD", &tree])?;
        repo.git(&["commit", "--amend", "--no-edit", "--allow-empty"])?;
        s.extract.as_mut().unwrap().reduced = commit_id(repo, "HEAD")?;
        save_session(repo, &s)?;
        if dest == "commit" {
            repo.git(&["read-tree", "-u", "-m", "HEAD", &file.hash])?;
            repo.git(&["commit", "-m", field(p, "message")])?;
        }
        git_editor(repo, &["rebase", "--continue"])
    })();
    finish(repo, &s, &mut r, run, Value::Null)
}
