use crate::repository::{redact, Repository, Result};
use gix::remote::Direction;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    thread,
};

impl Repository {
    pub fn state(&self) -> Result<Value> {
        let raw = self.git(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])?;
        let mut state = parse_status(&raw)?;
        state["operationInProgress"] = json!(operation(&self.git_dir));
        state["bisectActive"] = json!(self.git_dir.join("BISECT_START").is_file());
        self.history.observe_files(
            state["files"]
                .as_array()
                .is_some_and(|files| !files.is_empty()),
        );
        Ok(state)
    }

    pub fn snapshot(&self) -> Result<Value> {
        let history_epoch = self.history.epoch();
        let (native, state, stashes, trees) = thread::scope(|scope| -> Result<_> {
            // Start Git's filter-aware status while gix refreshes refs and replacement objects.
            let status = scope.spawn(|| self.state());
            let native = self.native(true)?;
            let stash_reader = native.clone();
            let stashes = scope.spawn(move || self.stashes_with_native(&stash_reader));
            let trees = self.worktrees(&native);
            Ok((
                native,
                status.join().unwrap(),
                stashes.join().unwrap(),
                trees,
            ))
        })?;
        let mut state = state?;
        let stamp = crate::history::RefStamp::read(self);
        let mut sources = crate::history::Sources::new(
            state["head"]
                .as_str()
                .and_then(|id| gix::hash::ObjectId::from_hex(id.as_bytes()).ok()),
        );
        let refs = native.references().map_err(|e| e.to_string())?;
        let head = state["head"].as_str().unwrap_or_default();
        let mut tips = Vec::new();
        let mut labels: HashMap<String, Vec<String>> = HashMap::new();
        if !head.is_empty() {
            tips.push(gix::hash::ObjectId::from_hex(head.as_bytes()).map_err(|e| e.to_string())?);
            labels
                .entry(head.to_owned())
                .or_default()
                .push("HEAD".into());
        }
        let mut branches = Vec::new();
        let mut default_refs = BTreeMap::new();
        let mut upstream = None;
        for entry in refs.all().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let full = entry.name().as_bstr().to_string();
            let Some((kind, name)) = full.strip_prefix("refs/").and_then(|s| s.split_once('/'))
            else {
                continue;
            };
            if !matches!(kind, "heads" | "remotes" | "tags") {
                continue;
            }
            if let Some(target) = entry.target().try_name() {
                if kind == "remotes" && name.ends_with("/HEAD") {
                    default_refs.insert(name.to_owned(), target.as_bstr().to_string());
                }
                continue;
            }
            let id = if kind == "tags" {
                entry.peel_to_id().map_err(|e| e.to_string())?.detach()
            } else {
                entry.id().detach()
            };
            // Tags may lawfully reference trees and blobs, which have no commit ancestry.
            if kind == "tags" && native.find_commit(id).is_err() {
                continue;
            }
            sources.add(kind, name, id);
            let hash = id.to_string();
            labels
                .entry(hash.clone())
                .or_insert_with(|| {
                    tips.push(id);
                    Vec::new()
                })
                .push(name.into());
            if kind == "tags" {
                continue;
            }
            let current =
                kind == "heads" && state["detached"] == false && state["currentBranch"] == name;
            let mut branch =
                json!({"name":name, "hash":hash, "remote":kind=="remotes", "current":current});
            if kind == "heads" {
                if let (Some(remote), Some(Ok(remote_ref)), Some(Ok(tracking))) = (
                    entry.remote_name(Direction::Fetch),
                    entry.remote_ref_name(Direction::Fetch),
                    entry.remote_tracking_ref_name(Direction::Fetch),
                ) {
                    sources.tracked.insert(tracking.shorten().to_string());
                    let target = native
                        .try_find_reference(tracking.as_ref())
                        .map_err(|e| e.to_string())?
                        .and_then(|r| r.try_id().map(|id| id.to_string()))
                        .unwrap_or_default();
                    branch["upstream"] = json!({"remote": remote.as_bstr().to_string(),
                        "ref":remote_ref.as_bstr().to_string(), "head":target});
                    if current {
                        upstream = Some(branch["upstream"].clone());
                    }
                }
            }
            branches.push(branch);
        }
        if head.is_empty() {
            branches.insert(
                0,
                json!({"name":state["currentBranch"],"hash":"","current":true,"remote":false}),
            );
        }
        sources.graph = native
            .commit_graph_if_enabled()
            .map_err(|e| e.to_string())?
            .map(std::sync::Arc::new);
        let commits = crate::history::preview(&native, tips, labels, sources.graph.clone())?;
        let mut remotes = Vec::new();
        for name in native.remote_names() {
            let remote = native
                .find_remote(name.as_ref())
                .map_err(|e| e.to_string())?;
            let url = remote
                .url(Direction::Fetch)
                .map(|url| redact(&url.to_bstring().to_string()))
                .unwrap_or_default();
            remotes.push(json!({"name":name.to_string(), "url":url}));
        }
        let default_remote = upstream
            .as_ref()
            .and_then(|v| v["remote"].as_str())
            .filter(|s| *s != ".")
            .map(str::to_owned)
            .or_else(|| {
                native
                    .remote_default_name(Direction::Fetch)
                    .map(|n| n.to_string())
            })
            .unwrap_or_default();
        let default_branch = default_refs
            .get(&format!("{default_remote}/HEAD"))
            .and_then(|full| full.strip_prefix(&format!("refs/remotes/{default_remote}/")))
            .map(str::to_owned)
            .or_else(|| {
                ["main", "master", "trunk"]
                    .into_iter()
                    .find(|name| {
                        branches.iter().any(|b| {
                            b["name"] == *name || b["name"] == format!("{default_remote}/{name}")
                        })
                    })
                    .map(str::to_owned)
            })
            .or_else(|| {
                if state["detached"] == true {
                    branches
                        .iter()
                        .find(|b| b["remote"] == false)
                        .and_then(|b| b["name"].as_str())
                        .map(str::to_owned)
                } else {
                    state["currentBranch"].as_str().map(str::to_owned)
                }
            })
            .unwrap_or_default();
        state["name"] = json!(self.cwd.file_name().map(|n| n.to_string_lossy()));
        state["path"] = json!(self.cwd);
        state["commits"] = json!(commits);
        state["branches"] = json!(branches);
        state["remotes"] = json!(remotes);
        state["defaultRemote"] = json!(default_remote);
        state["defaultBranch"] = json!(default_branch);
        if let Some(upstream) = upstream {
            state["upstream"] = upstream;
        }
        state["stashes"] = stashes?;
        state["worktrees"] = trees?;
        state["isDemo"] = json!(false);
        sources.set_defaults(&default_refs);
        sources.set_stashes(&state["stashes"]);
        state["historyVersion"] = json!(self.history.remember(
            self,
            stamp,
            sources,
            &native,
            history_epoch,
            state["files"]
                .as_array()
                .is_some_and(|files| !files.is_empty())
        ));
        Ok(state)
    }

    pub(crate) fn stashes(&self) -> Result<Value> {
        self.stashes_with_native(&self.native(false)?)
    }

    pub(crate) fn stashes_with_native(&self, native: &gix::Repository) -> Result<Value> {
        if native
            .try_find_reference("refs/stash")
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Ok(json!([]));
        }
        let raw = self.git(&["stash", "list", "-z", "--format=%H%x00%gd%x00%gs"])?;
        let fields: Vec<_> = raw.split_terminator('\0').collect();
        Ok(json!(fields
            .chunks_exact(3)
            .map(|s| json!({"hash":s[0], "selector":s[1],"message":redact(s[2])}))
            .collect::<Vec<_>>()))
    }

    pub(crate) fn worktrees(&self, native: &gix::Repository) -> Result<Value> {
        if self.git_dir == self.common_dir
            && !self
                .common_dir
                .join("worktrees")
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            let head = native.head().map_err(|e| e.to_string())?;
            let id = head
                .id()
                .map(|h| h.to_string())
                .unwrap_or_else(|| native.object_hash().null().to_string());
            let branch = head
                .referent_name()
                .map(|n| n.shorten().to_string())
                .unwrap_or_default();
            return Ok(json!([{"path":self.cwd,"head":id,"branch":branch}]));
        }
        let raw = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        let trees: Vec<_> = raw
            .split("\0\0")
            .filter(|r| !r.is_empty())
            .map(|record| {
                let mut tree = json!({"path":"","head":"","branch":""});
                for field in record.split('\0') {
                    if let Some(v) = field.strip_prefix("worktree ") {
                        tree["path"] = json!(v);
                    }
                    if let Some(v) = field.strip_prefix("HEAD ") {
                        tree["head"] = json!(v);
                    }
                    if field == "locked" || field.starts_with("locked ") {
                        tree["locked"] = json!(true);
                    }
                    if field == "prunable" || field.starts_with("prunable ") {
                        tree["prunable"] = json!(true);
                    }
                    if let Some(v) = field.strip_prefix("branch refs/heads/") {
                        tree["branch"] = json!(v);
                    }
                }
                tree
            })
            .collect();
        Ok(json!(trees))
    }

    pub fn read_reflog(&self) -> Result<Value> {
        if self
            .native(false)?
            .head()
            .map_err(|e| e.to_string())?
            .is_unborn()
        {
            return Ok(json!([]));
        }
        let raw = self.git(&[
            "reflog",
            "show",
            "-z",
            "-n",
            "30",
            "--format=%H%x00%h%x00%gs%x00%gD",
        ])?;
        let fields: Vec<_> = raw.split_terminator('\0').collect();
        Ok(json!(fields
            .chunks_exact(4)
            .map(|s| json!({"hash":s[0],"shortHash":s[1],"summary":redact(s[2]),"selector":s[3]}))
            .collect::<Vec<_>>()))
    }
}

fn parse_status(raw: &str) -> Result<Value> {
    let mut state = json!({"head":"", "currentBranch":"", "detached":false, "tracking":"", "ahead":0, "behind":0, "hasConflicts":false});
    let mut files = Vec::new();
    let mut entries = raw.split_terminator('\0');
    while let Some(entry) = entries.next() {
        if let Some(header) = entry.strip_prefix("# branch.") {
            if let Some((key, value)) = header.split_once(' ') {
                match key {
                    "oid" if value != "(initial)" => state["head"] = json!(value),
                    "head" => {
                        state["detached"] = json!(value == "(detached)");
                        state["currentBranch"] =
                            json!(if value == "(detached)" { "HEAD" } else { value });
                    }
                    "upstream" => state["tracking"] = json!(value),
                    "ab" => {
                        if let Some((a, b)) = value.split_once(' ') {
                            state["ahead"] = json!(a.parse::<i64>().unwrap_or_default().abs());
                            state["behind"] = json!(b.parse::<i64>().unwrap_or_default().abs());
                        }
                    }
                    _ => {}
                }
            }
        } else if let Some(path) = entry.strip_prefix("? ") {
            files.push(json!({"path":path, "index":"?", "workingDir":"?"}));
        } else if let Some(kind @ (b'1' | b'2' | b'u')) = entry.as_bytes().first().copied() {
            let count = match kind {
                b'1' => 9,
                b'2' => 10,
                _ => 11,
            };
            let fields: Vec<_> = entry.splitn(count, ' ').collect();
            if fields.len() != count || fields[1].len() != 2 {
                return Err("无法解析 Git 工作区状态。".into());
            }
            let xy = fields[1].replace('.', " ");
            let mut file = json!({"path":fields[count-1], "index":&xy[..1], "workingDir":&xy[1..]});
            if kind == b'2' {
                file["originalPath"] = json!(entries.next().ok_or("重命名缺少原路径。")?);
            }
            let sub = fields[2].as_bytes();
            if sub.len() == 4 && sub[0] == b'S' && kind != b'u' {
                file["submodule"] = json!(true);
                file["headPointer"] = json!(fields[6]);
                file["indexPointer"] = json!(fields[7]);
                file["pointerChanged"] = json!(sub[1] == b'C');
            }
            if sub.len() == 4 && sub[0] == b'S' && (sub[2] == b'M' || sub[3] == b'U') {
                file["dirtySubmodule"] = json!(true);
            }
            if kind == b'u' {
                state["hasConflicts"] = json!(true);
            }
            files.push(file);
        }
    }
    state["files"] = json!(files);
    Ok(state)
}

fn operation(dir: &Path) -> Option<&'static str> {
    if dir.join("rebase-merge").exists() {
        return Some("rebase");
    }
    if dir.join("rebase-apply").exists() {
        return Some(if dir.join("rebase-apply/applying").exists() {
            "am"
        } else {
            "rebase"
        });
    }
    for (file, op) in [
        ("MERGE_HEAD", "merge"),
        ("REVERT_HEAD", "revert"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
    ] {
        if dir.join(file).exists() {
            return Some(op);
        }
    }
    let todo = fs::read_to_string(dir.join("sequencer/todo")).ok()?;
    todo.lines().find_map(|line| {
        if line.starts_with("revert ") {
            Some("revert")
        } else if line.starts_with("pick ") {
            Some("cherry-pick")
        } else {
            None
        }
    })
}
