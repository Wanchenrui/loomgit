use crate::{
    assets::text,
    changelist::IndexEdit,
    patch::work_path,
    repository::{redact, Result},
    Repository,
};
use serde_json::{json, Value};
use std::fs;

impl Repository {
    pub(crate) fn child(&self, path: &str) -> Result<Repository> {
        let target = work_path(self, path)?;
        let repo = Repository::open(&target)?;
        if repo.cwd != dunce::canonicalize(&target).map_err(|e| e.to_string())?
            || repo.common_dir == self.common_dir
        {
            return Err("请先初始化子模块。".into());
        }
        Ok(repo)
    }

    fn modules(&self) -> Result<Vec<Value>> {
        if !self.cwd.join(".gitmodules").is_file() {
            return Ok(Vec::new());
        }
        let (code, config) = self.git_status(&[
            "config",
            "-z",
            "--file",
            ".gitmodules",
            "--get-regexp",
            r"^submodule\..*\.path$",
        ])?;
        if code == 1 {
            return Ok(Vec::new());
        }
        if code != 0 {
            return Err(config);
        }
        let mut values = Vec::new();
        for entry in config.split_terminator('\0') {
            let (key, path) = entry.split_once('\n').ok_or("子模块配置无效。")?;
            let key = key.strip_suffix(".path").ok_or("子模块路径无效。")?;
            let target = work_path(self, path)?;
            let url = self
                .git_status(&[
                    "config",
                    "--file",
                    ".gitmodules",
                    "--get",
                    &format!("{key}.url"),
                ])?
                .1;
            let staged = self.git(&[
                "--literal-pathspecs",
                "ls-files",
                "--stage",
                "-z",
                "--",
                path,
            ])?;
            let index = staged
                .split_terminator('\0')
                .filter_map(|e| e.split_once('\t'))
                .find_map(|(meta, _)| {
                    meta.strip_prefix("160000 ")
                        .and_then(|s| s.strip_suffix(" 0"))
                })
                .unwrap_or("");
            let mut item = json!({"path":path,"url":redact(url.trim()),"index":index,"head":null,"dirty":false,"drift":false});
            if target.join(".git").exists() {
                let child = self.child(path)?;
                let head = child.commit_id("HEAD")?;
                let dirty = !child.git(&["status", "--porcelain", "-z"])?.is_empty();
                item["head"] = json!(head);
                item["dirty"] = json!(dirty);
                item["drift"] = json!(index != head);
            }
            values.push(item);
        }
        Ok(values)
    }

    pub(crate) fn guard_pointer(&self, file: &Value, stage_worktree: bool) -> Result<()> {
        if file["submodule"] != true {
            return Ok(());
        }
        let path = text(file, "path")?;
        if stage_worktree && file["pointerChanged"] == true {
            return Err(format!(
                "子模块 {path} 的检出与父仓索引不一致。请在搁置与工作树中核对指针。"
            ));
        }
        let old = file["headPointer"].as_str().unwrap_or("");
        let new = file["indexPointer"].as_str().unwrap_or("");
        if old != new
            && !old.is_empty()
            && !new.is_empty()
            && !old.bytes().all(|c| c == b'0')
            && !new.bytes().all(|c| c == b'0')
        {
            let child = self.child(path)?;
            if child
                .git_status(&["merge-base", "--is-ancestor", old, new])?
                .0
                != 0
            {
                return Err(format!(
                    "子模块 {path} 的已暂存指针回退或分叉，请核对子模块历史。"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn submodule(&self, action: &str, p: &Value) -> Result<Value> {
        let modules = self.modules()?;
        if action == "list" {
            return Ok(json!(modules));
        }
        let path = text(p, "path")?;
        let module = modules
            .iter()
            .find(|m| m["path"] == path)
            .ok_or("子模块已变化，请刷新。")?;
        match action {
            "init" | "sync" => {
                self.output_json(&["--literal-pathspecs", "submodule", action, "--", path])
            }
            "update" => self.output_json(&[
                "--literal-pathspecs",
                "submodule",
                "update",
                "--init",
                "--checkout",
                "--",
                path,
            ]),
            "commitLink" => {
                if module["head"] != p["head"] || module["index"] != p["index"] {
                    return Err("子模块指针已变化，请重新核对。".into());
                }
                let child = self.child(path)?;
                child.with_write(|| {
                    let old = child.commit_id("HEAD")?;
                    if old != text(p, "head")? {
                        return Err("子模块 HEAD 已变化。".into());
                    }
                    let mut parent_index = IndexEdit::new(self)?;
                    let index = text(p, "index")?;
                    let cur = self.git_index(
                        &["rev-parse", "--verify", &format!(":{path}")],
                        parent_index.path(),
                    )?;
                    if cur.trim() != index {
                        return Err("父仓索引已变化。".into());
                    }
                    if index != old
                        && child
                            .git_status(&["merge-base", "--is-ancestor", index, &old])?
                            .0
                            != 0
                    {
                        return Err("检出的子模块会回退或分叉父仓指针，请先同步子模块。".into());
                    }
                    let state = child.state()?;
                    if state["hasConflicts"] == true || !state["operationInProgress"].is_null() {
                        return Err("请先完成子模块内的序列操作。".into());
                    }
                    let dirty = crate::recovery::dirty(&state);
                    let mut child_index = IndexEdit::new(&child)?;
                    let initial_index = fs::read(child_index.path()).map_err(|e| e.to_string())?;
                    let finish_ledger = if dirty {
                        Some(crate::changelist::commit_linked_child(
                            &child,
                            &state,
                            &child_index,
                            text(p, "message")?,
                        )?)
                    } else {
                        None
                    };
                    let new = child.commit_id("HEAD")?;
                    let mut installed = false;
                    let publish = (|| {
                        self.git_index(
                            &["update-index", "--cacheinfo", "160000", &new, path],
                            parent_index.path(),
                        )?;
                        if dirty {
                            child_index.install()?;
                            installed = true;
                        }
                        parent_index.install()
                    })();
                    if let Err(error) = publish {
                        if new != old {
                            child.git(&["update-ref", "HEAD", &old, &new])?;
                            if installed {
                                let mut undo = IndexEdit::new(&child)?;
                                fs::write(undo.path(), initial_index).map_err(|e| e.to_string())?;
                                undo.install()?;
                            }
                        }
                        return Err(error);
                    }
                    if let Some(finish) = finish_ledger {
                        finish()?;
                    }
                    Ok(json!({"path":path,"previous":old,"head":new}))
                })
            }
            _ => Err("未知的子模块操作。".into()),
        }
    }
}
