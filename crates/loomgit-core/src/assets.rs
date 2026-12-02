use crate::{repository::Result, require_checkout, Repository};
use serde_json::{json, Value};

pub(crate) fn text<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p[key]
        .as_str()
        .filter(|v| !v.is_empty() && !v.contains('\0'))
        .ok_or_else(|| format!("请填写 {key}。"))
}

impl Repository {
    pub(crate) fn commit_id(&self, revision: &str) -> Result<String> {
        Ok(self
            .git(&[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{revision}^{{commit}}"),
            ])?
            .trim()
            .to_owned())
    }

    pub fn asset(&self, method: &str, p: &Value) -> Result<Value> {
        let (group, action) = method.split_once('.').ok_or("未知的资产操作。")?;
        let run = || match group {
            "worktree" => self.worktree(action, p),
            "submodule" => self.submodule(action, p),
            "stash" => self.stash(action, p),
            "tag" => self.tag(action, p),
            "lfs" => self.lfs(action, p),
            "bisect" => self.bisect(action, p),
            _ => Err("未知的资产操作。".into()),
        };
        if matches!(action, "list" | "status" | "locks" | "preview") {
            return run();
        }
        self.with_write(|| {
            if let Some(expected) = p.get("expected").filter(|v| !v.is_null()) {
                let native = self.native(false)?;
                let head = native.head().map_err(|e| e.to_string())?;
                let name = head.referent_name().map(|r| r.shorten().to_string());
                let state = json!({"head":head.id().map(|id| id.to_string()).unwrap_or_default(),
                    "detached":name.is_none(),"currentBranch":name.as_deref().unwrap_or("HEAD")});
                require_checkout(&state, Some(expected))?;
            }
            run()
        })
    }

    pub(crate) fn output_json(&self, args: &[&str]) -> Result<Value> {
        self.git(args)
            .map(|output| json!({"output": output.trim()}))
    }
}
