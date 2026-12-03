use crate::{assets::text, repository::Result, Repository};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

impl Repository {
    pub fn linked_worktree(&self, path: &str) -> Result<PathBuf> {
        let path = dunce::canonicalize(path).map_err(|e| e.to_string())?;
        if path == self.cwd {
            return Ok(path);
        }
        let native = self.native(false)?;
        for tree in native.worktrees().map_err(|e| e.to_string())? {
            if tree
                .base()
                .ok()
                .and_then(|p| dunce::canonicalize(p).ok())
                .as_ref()
                == Some(&path)
            {
                return Ok(path);
            }
        }
        if native
            .main_repo()
            .ok()
            .and_then(|r| r.workdir().and_then(|p| dunce::canonicalize(p).ok()))
            .as_ref()
            == Some(&path)
        {
            return Ok(path);
        }
        Err("工作树已被移除，请刷新列表。".into())
    }

    pub(crate) fn worktree(&self, action: &str, p: &Value) -> Result<Value> {
        if action == "list" {
            return self.worktrees(&self.native(false)?);
        }
        if action == "prune" {
            return self.output_json(&["worktree", "prune", "--verbose", "--expire", "now"]);
        }
        let path = text(p, "path")?;
        if action == "add" {
            if !Path::new(path).is_absolute() {
                return Err("请填写新工作树的绝对路径。".into());
            }
            let revision = p["revision"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("HEAD");
            let mut args = vec!["-c", "gc.auto=0", "worktree", "add"];
            let branch = p["branch"].as_str().filter(|s| !s.is_empty());
            let local = revision.strip_prefix("refs/heads/").unwrap_or(revision);
            let checkout = if let Some(branch) = branch {
                args.extend(["-b", branch]);
                revision
            } else if revision != "HEAD"
                && self
                    .native(false)?
                    .try_find_reference(format!("refs/heads/{local}").as_str())
                    .ok()
                    .flatten()
                    .is_some()
            {
                local
            } else {
                args.push("--detach");
                revision
            };
            args.extend(["--", path, checkout]);
            self.git(&args)?;
            return Ok(json!({"path": dunce::canonicalize(path).map_err(|e| e.to_string())?}));
        }
        self.linked_worktree(path)?;
        match action {
            "remove" => self.output_json(&["worktree", "remove", "--", path]),
            "lock" => self.output_json(&["worktree", "lock", "--", path]),
            "unlock" => self.output_json(&["worktree", "unlock", "--", path]),
            _ => Err("未知的工作树操作。".into()),
        }
    }
}
