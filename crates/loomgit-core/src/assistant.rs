use crate::{plan::field, repository::Result, Repository};
use serde_json::{json, Value};
use std::fmt::Write;

const CONTEXT_LIMIT: usize = 32 * 1024;

fn unlocked(ledger: &Value, owner: &str) -> bool {
    let owner = if owner.is_empty() { "default" } else { owner };
    owner != "local-debug"
        && ledger["baskets"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| b["id"] == owner && b["locked"] == false)
}

fn protected(ledger: &Value, path: &str) -> bool {
    let assignment = &ledger["assignments"][path];
    !unlocked(ledger, field(assignment, "basket"))
        || assignment["hunks"].as_object().is_some_and(|hunks| {
            hunks
                .values()
                .any(|v| !v.as_str().is_some_and(|id| unlocked(ledger, id)))
        })
}

impl Repository {
    /// Capture under the same lease as changelist.assign. Never use caller-supplied
    /// diff text or include unchanged context lines from neighbouring hunks.
    pub fn assistant_context(&self, params: &Value) -> Result<String> {
        let task = field(params, "task");
        if task == "plan" {
            return Ok(String::new());
        }
        if !matches!(task, "commit" | "baskets" | "conflict") {
            return Err("不支持的辅助任务。".into());
        }
        self.with_write(|| {
            let ledger = self.changelist("list", &Value::Null)?;
            let target = field(params, "basketId");
            if !target.is_empty() && !unlocked(&ledger, target) {
                return Err("该篮子不可用于辅助请求。".into());
            }
            let state = self.state()?;
            let mut context = String::new();
            let staged = task == "commit" && target.is_empty();
            for file in state["files"].as_array().into_iter().flatten() {
                let path = field(file, "path");
                let original = field(file, "originalPath");
                if file["submodule"] == true
                    || (!original.is_empty() && protected(&ledger, original))
                {
                    continue;
                }
                if task == "conflict" {
                    if path != field(params, "path") || protected(&ledger, path) {
                        continue;
                    }
                    let view = self.merge_inspect(&json!({"path":path}))?;
                    for side in ["base", "ours", "theirs"] {
                        writeln!(context, "{side}:\n{}", field(&view[side], "text")).unwrap();
                    }
                    break;
                }
                let assignment = &ledger["assignments"][path];
                let owner = assignment["basket"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("default");
                if !unlocked(&ledger, owner)
                    || (staged && matches!(field(file, "index"), " " | "?"))
                {
                    continue;
                }
                let kind = if staged { "staged" } else { "combined" };
                let diff =
                    self.inspect_diff(&json!({"kind":kind,"path":path,"interactive":true}))?;
                let hunks = diff["hunks"].as_array().ok_or("无法读取差异块。")?;
                let overrides = assignment["hunks"].as_object();
                // A partial stage or an edit can invalidate hunk IDs. In that
                // case the owner's diff cannot safely be reconstructed.
                if overrides.is_some_and(|map| {
                    map.keys()
                        .any(|id| hunks.iter().filter(|h| h["id"] == id.as_str()).count() != 1)
                }) {
                    continue;
                }
                for hunk in hunks {
                    let id = field(hunk, "id");
                    let basket = assignment["hunks"][id].as_str().unwrap_or(owner);
                    if !unlocked(&ledger, basket) || (!target.is_empty() && basket != target) {
                        continue;
                    }
                    writeln!(context, "{path} {}", field(hunk, "header")).unwrap();
                    for row in hunk["lines"].as_array().into_iter().flatten() {
                        let prefix = match field(row, "kind") {
                            "add" => '+',
                            "delete" => '-',
                            _ => continue,
                        };
                        writeln!(context, "{prefix}{}", field(row, "text")).unwrap();
                    }
                    if context.len() >= CONTEXT_LIMIT {
                        break;
                    }
                }
                if context.len() >= CONTEXT_LIMIT {
                    break;
                }
            }
            if context.is_empty() {
                return Err("没有可用于辅助请求的未锁定改动。".into());
            }
            context.truncate(context.floor_char_boundary(CONTEXT_LIMIT));
            Ok(context)
        })
    }
}
