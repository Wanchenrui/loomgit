use crate::NotifyClient;
use loomgit_core::{ignore::IgnoreMatcher, Repository};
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
    fn scope(
        &self,
        path: &Path,
        repo: &Repository,
        ignores: &mut Option<IgnoreMatcher>,
    ) -> Option<&'static str> {
        if (path.starts_with(&self.git) || path.starts_with(&self.common))
            && path
                .file_name()
                .is_some_and(|p| p.to_string_lossy().ends_with(".lock"))
        {
            return None;
        }
        for dir in [&self.git, &self.common] {
            if path.starts_with(dir.join("refs/loomgit")) {
                return None;
            }
            if path == dir.join("config") || path == dir.join("config.worktree") {
                *ignores = IgnoreMatcher::new(repo, true).ok();
                return Some("status");
            }
            if path == dir.join("index") || path == dir.join("info/exclude") {
                *ignores = None;
                return Some("status");
            }
            if path == dir.join("HEAD") {
                return Some("head");
            }
            let refs = dir.join("refs");
            if path == refs && path.is_dir() {
                // Windows also reports the container when Git creates refs/loomgit.
                // Its child events identify which reference actually changed.
                return None;
            }
            if path == dir.join("packed-refs") || path.starts_with(refs) {
                return Some("refs");
            }
        }
        if path.starts_with(&self.git)
            || path.starts_with(&self.common)
            || path.starts_with(self.cwd.join(".git"))
        {
            return None;
        }
        let relative = path.strip_prefix(&self.cwd).ok()?;
        if path.file_name().is_some_and(|name| name == ".gitignore") {
            *ignores = None;
        } else {
            if ignores.is_none() {
                *ignores = IgnoreMatcher::new(repo, false).ok();
            }
            if ignores
                .as_mut()
                .is_some_and(|rules| rules.ignored(relative, path.is_dir()))
            {
                return None;
            }
        }
        Some("status")
    }

    fn scopes(
        &self,
        repo: &Repository,
        ignores: &mut Option<IgnoreMatcher>,
        event: notify::Result<Event>,
        scopes: &mut BTreeSet<&'static str>,
    ) {
        match event {
            Ok(event) if event.need_rescan() => scopes.extend(["head", "refs", "status"]),
            Ok(event) if !matches!(event.kind, EventKind::Access(_)) => {
                scopes.extend(
                    event
                        .paths
                        .iter()
                        .filter_map(|p| self.scope(p, repo, ignores)),
                );
            }
            Err(_) => scopes.extend(["head", "refs", "status"]),
            _ => {}
        }
    }
}

pub(crate) struct Session {
    watcher: RecommendedWatcher,
    worker: thread::JoinHandle<()>,
}

impl Session {
    pub fn close(self) {
        // On Windows notify queues cancellation. Its last callback sender is
        // dropped after the outstanding directory reads have completed.
        drop(self.watcher);
        let _ = self.worker.join();
    }
}

pub(crate) fn watch(repo: &Repository, client: NotifyClient) -> Result<Session, String> {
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
    let repo = repo.clone();
    let worker = thread::spawn(move || {
        let mut ignores = None;
        while let Ok(first) = input.recv() {
            let mut scopes = BTreeSet::new();
            roots.scopes(&repo, &mut ignores, first, &mut scopes);
            if scopes.is_empty() {
                continue;
            }
            let deadline = Instant::now() + Duration::from_millis(120);
            while Instant::now() < deadline {
                match input.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(event) => roots.scopes(&repo, &mut ignores, event, &mut scopes),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            repo.invalidate_history_view(scopes.contains("status"));
            client(
                json!({"jsonrpc":"2.0","method":"repository.changed","params":{"repoPath":roots.cwd,"scopes":scopes}}),
            );
        }
    });
    Ok(Session { watcher, worker })
}
