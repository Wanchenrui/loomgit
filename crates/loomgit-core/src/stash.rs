use crate::{
    assets::text,
    patch::{work_path, working},
    repository::Result,
    Repository,
};
use serde_json::{json, Value};
use uuid::Uuid;

const TRASH: &str = "refs/loomgit/trash/stash/";

impl Repository {
    pub(crate) fn stash_trash(&self) -> Result<Vec<Value>> {
        let records = self.git(&[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(subject)",
            TRASH,
        ])?;
        let now = chrono::Utc::now().timestamp();
        let mut result = Vec::new();
        for line in records.lines() {
            let mut fields = line.splitn(3, '\t');
            let Some(reference) = fields.next() else {
                continue;
            };
            let Some(hash) = fields.next() else { continue };
            let Some(id) = reference.strip_prefix(TRASH) else {
                continue;
            };
            let Some((timestamp, uuid)) = id.split_once('-') else {
                continue;
            };
            let Ok(time) = timestamp.parse::<i64>() else {
                continue;
            };
            if Uuid::parse_str(uuid).is_err() {
                continue;
            }
            if time + 604800 <= now {
                self.git(&["update-ref", "-d", reference, hash])?;
            } else {
                result.push(json!({"id":format!("stash/{id}"),"kind":"stash","encoding":"Stash",
                    "hash":hash,"path":fields.next().unwrap_or("Stash"),"createdAt":chrono::DateTime::from_timestamp(time,0).map(|d| d.to_rfc3339())}));
            }
        }
        Ok(result)
    }

    pub(crate) fn restore_stash(&self, id: &str) -> Result<Value> {
        let record = self
            .stash_trash()?
            .into_iter()
            .find(|r| r["id"] == id)
            .ok_or("搁置记录已过期。")?;
        let hash = text(&record, "hash")?;
        self.git(&["stash", "store", "-m", text(&record, "path")?, hash])?;
        self.git(&[
            "update-ref",
            "-d",
            &format!("refs/loomgit/trash/{id}"),
            hash,
        ])?;
        self.snapshot()
    }

    pub(crate) fn stash(&self, action: &str, p: &Value) -> Result<Value> {
        let entries = self.stashes()?;
        if action == "list" {
            return Ok(entries);
        }
        let selector = text(p, "selector")?;
        let hash = text(p, "hash")?;
        if !entries
            .as_array()
            .into_iter()
            .flatten()
            .any(|item| item["selector"] == selector && item["hash"] == hash)
        {
            return Err("搁置栈已变化，请刷新后重新选择。".into());
        }
        match action {
            "preview" => self.inspect_diff(&json!({"kind":"stash","hash":hash})),
            "apply" | "pop" => self.output_json(&["stash", action, selector]),
            "drop" => {
                self.stash_trash()?;
                let name = format!(
                    "{TRASH}{}-{}",
                    chrono::Utc::now().timestamp(),
                    Uuid::new_v4()
                );
                self.git(&["update-ref", &name, hash, ""])?;
                self.output_json(&["stash", "drop", selector])
            }
            "branch" => {
                let branch = text(p, "branch")?;
                self.git(&["check-ref-format", "--branch", branch])?;
                self.output_json(&["stash", "branch", branch, selector])
            }
            "checkoutPaths" => {
                let paths = p["paths"]
                    .as_array()
                    .filter(|v| !v.is_empty())
                    .ok_or("请选择搁置中的文件。")?;
                let untracked = format!("{hash}^3");
                let mut files = Vec::new();
                for value in paths {
                    let path = value.as_str().ok_or("文件路径无效。")?;
                    work_path(self, path)?;
                    let mut source = hash;
                    if self
                        .git_status(&["cat-file", "-e", &format!("{hash}:{path}")])?
                        .0
                        != 0
                    {
                        source = &untracked;
                    }
                    let kind = self.git(&["cat-file", "-t", &format!("{source}:{path}")])?;
                    if kind.trim() != "blob" {
                        return Err("请选择单个文件。".into());
                    }
                    let old = working(self, path, None)?;
                    self.trash_save(path, &old.bytes, old.mode.as_deref(), "Stash checkout")?;
                    files.push((source, path));
                }
                for (source, path) in files {
                    self.git(&[
                        "--literal-pathspecs",
                        "restore",
                        "--worktree",
                        "--source",
                        source,
                        "--",
                        path,
                    ])?;
                }
                Ok(json!({"restored":paths.len()}))
            }
            _ => Err("未知的搁置操作。".into()),
        }
    }
}
