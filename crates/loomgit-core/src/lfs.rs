use crate::{assets::text, patch::work_path, repository::Result, Repository};
use serde_json::{json, Value};

impl Repository {
    pub(crate) fn lfs(&self, action: &str, p: &Value) -> Result<Value> {
        let (code, version) = self.git_status(&["lfs", "version"])?;
        if code != 0 {
            if matches!(action, "status" | "locks") {
                return Ok(json!({"available":false}));
            }
            return Err("当前 Git 未安装 Git LFS。".into());
        }
        match action {
            "status" => {
                let files = self.git(&["lfs", "ls-files", "--name-only"])?;
                Ok(
                    json!({"available":true,"version":version.trim(),"files":files.lines().collect::<Vec<_>>()}),
                )
            }
            "locks" => {
                let raw = self.git(&["lfs", "locks", "--json"])?;
                let locks: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                Ok(json!({"available":true,"locks":locks}))
            }
            "pull" => self.output_json(&["lfs", "pull"]),
            "lock" | "unlock" => {
                let path = text(p, "path")?;
                work_path(self, path)?;
                self.output_json(&["lfs", action, "--", path])
            }
            _ => Err("未知的 LFS 操作。".into()),
        }
    }
}
