use crate::repository::Repository;
use gix::hash::ObjectId;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::PathBuf,
    time::SystemTime,
};

// Git updates loose refs and packed-refs by rename. Windows directory entries already
// carry length and write time, so checking loose names doesn't reopen each branch file.
#[derive(Default, PartialEq)]
pub(crate) struct RefStamp(Vec<(PathBuf, u64, Option<SystemTime>)>);

impl RefStamp {
    pub(crate) fn read(repo: &Repository) -> Option<Self> {
        let mut fields = Vec::new();
        for file in [
            repo.git_dir.join("HEAD"),
            repo.common_dir.join("packed-refs"),
            repo.common_dir.join("refs/stash"),
            repo.common_dir.join("logs/refs/stash"),
            repo.common_dir.join("config"),
            repo.git_dir.join("config.worktree"),
        ] {
            match fs::metadata(&file) {
                Ok(m) => fields.push((file, m.len(), Some(m.modified().ok()?))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return None,
            }
        }
        let mut dirs: Vec<_> = ["heads", "tags", "remotes"]
            .iter()
            .map(|p| repo.common_dir.join("refs").join(p))
            .collect();
        while let Some(dir) = dirs.pop() {
            let iter = match fs::read_dir(dir) {
                Ok(iter) => iter,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            for entry in iter {
                let entry = entry.ok()?;
                if entry.file_type().ok()?.is_symlink() {
                    return None;
                }
                let m = entry.metadata().ok()?;
                if m.is_dir() {
                    dirs.push(entry.path());
                } else if m.is_file() {
                    fields.push((entry.path(), m.len(), Some(m.modified().ok()?)));
                } else {
                    return None;
                }
            }
        }
        fields.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Some(Self(fields))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Sources {
    pub graph: Option<std::sync::Arc<gix::commitgraph::Graph>>,
    pub head: Option<ObjectId>,
    pub labels: super::Labels,
    pub names: HashMap<String, ObjectId>,
    pub tips: HashSet<ObjectId>,
    pub branch_tips: HashSet<ObjectId>,
    pub tracked: HashSet<String>,
    pub remotes: HashSet<String>,
    pub defaults: Vec<(bool, String)>,
    pub stashes: Vec<(ObjectId, String)>,
}

impl Sources {
    pub fn new(head: Option<ObjectId>) -> Self {
        let mut sources = Sources {
            head,
            ..Default::default()
        };
        if let Some(id) = head {
            sources.tips.insert(id);
            sources.branch_tips.insert(id);
            sources.labels.insert(id, vec!["HEAD".into()]);
        }
        sources
    }

    pub fn add(&mut self, kind: &str, name: &str, id: ObjectId) {
        self.names.insert(format!("refs/{kind}/{name}"), id);
        self.labels.entry(id).or_default().push(name.into());
        self.tips.insert(id);
        if kind != "tags" {
            self.branch_tips.insert(id);
        }
        if kind == "heads" {
            self.tracked.insert(name.into());
        }
        if kind == "remotes" {
            self.remotes.insert(name.into());
        }
    }

    pub fn set_stashes(&mut self, stashes: &Value) {
        for stash in stashes.as_array().into_iter().flatten() {
            if let (Some(hash), Some(name)) = (stash["hash"].as_str(), stash["selector"].as_str()) {
                if let Ok(id) = ObjectId::from_hex(hash.as_bytes()) {
                    self.stashes.push((id, name.into()));
                }
            }
        }
    }

    pub fn set_defaults(&mut self, names: &BTreeMap<String, String>) {
        self.defaults = names
            .iter()
            .map(|(name, target)| (!name.starts_with("origin/"), target.clone()))
            .collect();
    }
}

pub(super) struct SnapshotSources {
    pub version: String,
    pub epoch: u64,
    pub native: gix::ThreadSafeRepository,
    pub dirty: bool,
    pub stamp: RefStamp,
    pub sources: Sources,
}
