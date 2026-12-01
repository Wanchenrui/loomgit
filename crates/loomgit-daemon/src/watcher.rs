use crate::NotifyClient;
use loomgit_core::Repository;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::json;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Roots {
    cwd: PathBuf,
    git: PathBuf,
    common: PathBuf,
}

impl Roots {
    fn scope(&self, path: &Path) -> Option<&'static str> {
        if path
            .file_name()
            .is_some_and(|p| p.to_string_lossy().ends_with(".lock"))
        {
            return None;
        }
        for dir in [&self.git, &self.common] {
            if path == dir.join("HEAD") {
                return Some("head");
            }
            if path == dir.join("index") {
                return Some("status");
            }
            if path == dir.join("packed-refs") || path.starts_with(dir.join("refs")) {
                return Some("refs");
            }
        }
        if path.starts_with(&self.git)
            || path.starts_with(&self.common)
            || path.starts_with(self.cwd.join(".git"))
        {
            return None;
        }
        path.starts_with(&self.cwd).then_some("status")
    }

    fn scopes(&self, event: notify::Result<Event>, scopes: &mut BTreeSet<&'static str>) {
        match event {
            Ok(event) if event.need_rescan() => scopes.extend(["head", "refs", "status"]),
            Ok(event) if !matches!(event.kind, EventKind::Access(_)) => {
                scopes.extend(event.paths.iter().filter_map(|p| self.scope(p)));
            }
            Err(_) => scopes.extend(["head", "refs", "status"]),
            _ => {}
        }
    }
}

pub(crate) fn watch(repo: &Repository, client: NotifyClient) -> Result<RecommendedWatcher, String> {
    let roots = Roots {
        cwd: repo.cwd.clone(),
        git: repo.git_dir.clone(),
        common: repo.common_dir.clone(),
    };
    let (events, input) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = events.send(event);
    })
    .map_err(|e| e.to_string())?;
    watcher
        .watch(&roots.cwd, RecursiveMode::Recursive)
        .map_err(|e| e.to_string())?;
    if !roots.common.starts_with(&roots.cwd) {
        watcher
            .watch(&roots.common, RecursiveMode::Recursive)
            .map_err(|e| e.to_string())?;
    }
    if !roots.git.starts_with(&roots.cwd) && !roots.git.starts_with(&roots.common) {
        watcher
            .watch(&roots.git, RecursiveMode::Recursive)
            .map_err(|e| e.to_string())?;
    }
    thread::spawn(move || {
        while let Ok(first) = input.recv() {
            let mut scopes = BTreeSet::new();
            roots.scopes(first, &mut scopes);
            if scopes.is_empty() {
                continue;
            }
            let deadline = Instant::now() + Duration::from_millis(120);
            while Instant::now() < deadline {
                match input.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(event) => roots.scopes(event, &mut scopes),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            client(
                json!({"jsonrpc":"2.0","method":"repository.changed","params":{"repoPath":roots.cwd,"scopes":scopes}}),
            );
        }
    });
    Ok(watcher)
}
