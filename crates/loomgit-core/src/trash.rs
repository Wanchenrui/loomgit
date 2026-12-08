use crate::{
    patch::work_path,
    repository::{Repository, Result},
};
use gix::objs::{
    tree::{Entry, EntryKind},
    Tree,
};
use serde_json::{json, Value};
use std::{fs, io::Write};
use uuid::Uuid;

const PREFIX: &str = "refs/loomgit/trash/";
const WEEK: i64 = 7 * 24 * 60 * 60;

mod raw;
pub(crate) use raw::replace;

impl Repository {
    fn trash_worktree(&self) -> String {
        self.git_dir
            .strip_prefix(&self.common_dir)
            .unwrap_or(&self.git_dir)
            .to_string_lossy()
            .into()
    }

    pub(crate) fn trash_save(
        &self,
        path: &str,
        bytes: &[u8],
        mode: Option<&str>,
        encoding: &str,
    ) -> Result<()> {
        self.trash_entries()?;
        let now = chrono::Utc::now().timestamp();
        let id = Uuid::new_v4().to_string();
        let record = json!({"id":id,"trashId":id,"path":path,"encoding":encoding,"mode":mode,
            "worktree":self.trash_worktree(),"createdAt":chrono::Utc::now().to_rfc3339(),"expiresAt":now + WEEK});
        let native = self.native(false)?;
        let data = native
            .write_blob(bytes)
            .map_err(|e| e.to_string())?
            .detach();
        let meta = native
            .write_blob(serde_json::to_vec(&record).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
            .detach();
        let tree = Tree {
            entries: vec![
                Entry {
                    mode: EntryKind::Blob.into(),
                    filename: "data".into(),
                    oid: data,
                },
                Entry {
                    mode: EntryKind::Blob.into(),
                    filename: "meta".into(),
                    oid: meta,
                },
            ],
        };
        let oid = native
            .write_object(&tree)
            .map_err(|e| e.to_string())?
            .to_string();
        self.git(&["update-ref", &format!("{PREFIX}{id}"), &oid, ""])?;
        Ok(())
    }

    pub(crate) fn trash_entries(&self) -> Result<Vec<(Value, gix::ObjectId)>> {
        let refs = self.git(&["for-each-ref", "--format=%(refname) %(objectname)", PREFIX])?;
        let native = self.native(false)?;
        let now = chrono::Utc::now().timestamp();
        let mut records = Vec::new();
        for line in refs.lines() {
            let (name, id) = line.split_once(' ').ok_or("回收站引用无效。")?;
            let Some(trash_id) = name
                .strip_prefix(PREFIX)
                .filter(|s| Uuid::parse_str(s).is_ok())
            else {
                continue;
            };
            let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(|e| e.to_string())?;
            let tree = native.find_tree(oid).map_err(|e| e.to_string())?;
            let entry = tree
                .lookup_entry_by_path("meta")
                .map_err(|e| e.to_string())?
                .ok_or("缺少回收站元数据。")?;
            let record: Value = serde_json::from_slice(
                &native
                    .find_blob(entry.object_id())
                    .map_err(|e| e.to_string())?
                    .data,
            )
            .map_err(|e| e.to_string())?;
            if record["id"] != trash_id {
                return Err("回收站记录标识无效。".into());
            }
            if record["expiresAt"].as_i64().ok_or("回收站过期时间无效。")? <= now {
                self.git(&["update-ref", "-d", name, id])?;
            } else if record["worktree"] == self.trash_worktree() {
                let data = tree
                    .lookup_entry_by_path("data")
                    .map_err(|e| e.to_string())?
                    .ok_or("缺少回收站文件内容。")?;
                records.push((record, data.object_id()));
            }
        }
        records.sort_by(|a, b| b.0["createdAt"].as_str().cmp(&a.0["createdAt"].as_str()));
        Ok(records)
    }

    pub fn trash_list(&self) -> Result<Value> {
        self.with_write(|| {
            let mut records = self.stash_trash()?;
            records.extend(self.trash_entries()?.into_iter().map(|(meta, _)| meta));
            records.sort_by(|a, b| b["createdAt"].as_str().cmp(&a["createdAt"].as_str()));
            Ok(Value::Array(records))
        })
    }

    pub fn trash_restore(&self, req: &Value) -> Result<Value> {
        let id = req["trashId"].as_str().ok_or("请选择回收站记录。")?;
        self.with_write(|| {
            if id.starts_with("stash/") {
                return self.restore_stash(id);
            }
            let (rec, oid) = self
                .trash_entries()?
                .into_iter()
                .find(|(r, _)| r["id"] == id)
                .ok_or("记录已过期或不属于当前工作树。")?;
            let path = rec["path"].as_str().ok_or("回收站文件路径无效。")?;
            let native = self.native(false)?;
            let blob = native.find_blob(oid).map_err(|e| e.to_string())?;
            let mode = rec["mode"].as_str();
            let current = crate::patch::working(self, path, mode)?;
            let before = current
                .mode
                .as_deref()
                .map(|m| (m, current.bytes.as_slice()));
            let after = mode.map(|m| (m, blob.data.as_slice()));
            if before.is_some() && before != after {
                let label = loomgit_patch::encoding(&current.bytes, None)
                    .map(|e| e.name())
                    .unwrap_or("binary");
                self.trash_save(path, &current.bytes, current.mode.as_deref(), label)?;
            }
            replace(self, path, before, after)?;
            self.snapshot()
        })
    }
}
