use crate::repository::{redact, Repository, Result};
use gix::{remote::Direction, traverse::commit::topo};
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
        Ok(state)
    }

    pub fn snapshot(&self) -> Result<Value> {
        // Refresh refs and replacement objects for every workbench snapshot.
        let native = self.native(true)?;
        let (state, stashes, trees) = thread::scope(|scope| {
            // The preview and transaction preflight must agree with stash and the host's clean filters.
            let status = scope.spawn(|| self.state());
            let stashes = scope.spawn(|| self.stashes());
            let trees = self.worktrees(&native);
            (status.join().unwrap(), stashes.join().unwrap(), trees)
        });
        let mut state = state?;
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
            let id = entry.peel_to_id().map_err(|e| e.to_string())?.detach();
            // Tags may lawfully reference trees and blobs, which have no commit ancestry.
            if kind == "tags" && native.find_commit(id).is_err() {
                continue;
            }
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
        let mut commits = Vec::new();
        if !tips.is_empty() {
            let graph = native
                .commit_graph_if_enabled()
                .map_err(|e| e.to_string())?;
            let walk = topo::Builder::new(&native.objects)
                .with_tips(tips)
                .with_commit_graph(graph)
                .sorting(topo::Sorting::TopoOrder)
                .build()
                .map_err(|e| e.to_string())?;
            for item in walk.take(60) {
                let commit = native
                    .find_commit(item.map_err(|e| e.to_string())?.id)
                    .map_err(|e| e.to_string())?;
                let hash = commit.id.to_string();
                let author = commit.author().map_err(|e| e.to_string())?;
                let when = author.time().map_err(|e| e.to_string())?;
                let date = chrono::DateTime::from_timestamp(when.seconds, 0)
                    .and_then(|date| {
                        chrono::FixedOffset::east_opt(when.offset)
                            .map(|offset| date.with_timezone(&offset))
                    })
                    .map(|date| date.to_rfc3339())
                    .unwrap_or_default();
                let message = commit
                    .message()
                    .map_err(|e| e.to_string())?
                    .summary()
                    .to_string();
                let parents: Vec<_> = commit.parent_ids().map(|id| id.to_string()).collect();
                commits.push(json!({"hash":hash, "shortHash":commit.short_id().map_err(|e| e.to_string())?.to_string(),
                    "author":author.name.to_string(), "date":date, "message":message, "parents":parents,
                    "refs":labels.get(&hash).cloned().unwrap_or_default()}));
            }
        }
        layout(&mut commits);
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
        Ok(state)
    }

    pub(crate) fn stashes(&self) -> Result<Value> {
        if self
            .native(false)?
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

    fn worktrees(&self, native: &gix::Repository) -> Result<Value> {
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

fn layout(commits: &mut [Value]) {
    const COLORS: [&str; 6] = [
        "#AAF7B3", "#C6A1CE", "#8AB2D1", "#FFC09A", "#8AC1A0", "#EFEDBD",
    ];
    let mut lanes: Vec<String> = Vec::new();
    let visible: std::collections::HashSet<String> = commits
        .iter()
        .map(|c| c["hash"].as_str().unwrap().into())
        .collect();
    for commit in commits {
        let hash = commit["hash"].as_str().unwrap();
        let lane = lanes
            .iter()
            .position(|p| p == hash)
            .or_else(|| lanes.iter().position(String::is_empty))
            .unwrap_or(lanes.len());
        if lane == lanes.len() {
            lanes.push(String::new());
        } else {
            lanes[lane].clear();
        }
        commit["lane"] = json!(lane);
        commit["color"] = json!(COLORS[lane % COLORS.len()]);
        for parent in commit["parents"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
        {
            if visible.contains(parent) && !lanes.iter().any(|p| p == parent) {
                if lanes[lane].is_empty() {
                    lanes[lane] = parent.into();
                } else if let Some(slot) = lanes.iter_mut().find(|s| s.is_empty()) {
                    *slot = parent.into();
                } else {
                    lanes.push(parent.into());
                }
            }
        }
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
