use super::Result;
use gix::{config::Source, ThreadSafeRepository};
use std::{fs, io, path::PathBuf};

pub(super) struct ReadSession {
    repo: ThreadSafeRepository,
    paths: Vec<PathBuf>,
    contents: Option<Vec<Option<Vec<u8>>>>,
}

impl ReadSession {
    pub(super) fn new(repo: ThreadSafeRepository) -> Self {
        let paths = config_paths(&repo.to_thread_local()).unwrap_or_default();
        Self {
            repo,
            paths,
            contents: None,
        }
    }

    pub(super) fn native(&mut self, refresh: bool) -> Result<gix::Repository> {
        let before = config_contents(&self.paths);
        if !refresh && before.is_some() && before == self.contents {
            return Ok(self.repo.to_thread_local());
        }

        let mut native = self.repo.to_thread_local();
        native.reload().map_err(|e| e.to_string())?;
        let paths = config_paths(&native);
        // Only retain a configuration observed unchanged across the reload.
        self.contents = match paths {
            Some(paths) if paths == self.paths => {
                before.filter(|v| config_contents(&paths).as_ref() == Some(v))
            }
            paths => {
                self.paths = paths.unwrap_or_default();
                None
            }
        };
        self.repo = native.into_sync();
        Ok(self.repo.to_thread_local())
    }
}

fn config_contents(paths: &[PathBuf]) -> Option<Vec<Option<Vec<u8>>>> {
    fn read(paths: &[PathBuf]) -> Option<Vec<Option<Vec<u8>>>> {
        paths
            .iter()
            .map(|path| match fs::read(path) {
                Ok(data) => Some(Some(data)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
                Err(_) => None,
            })
            .collect()
    }

    if !cfg!(windows) || paths.len() < 3 {
        return read(paths);
    }
    std::thread::scope(|scope| {
        let mut chunks = paths.chunks(paths.len().div_ceil(4));
        let first = chunks.next()?;
        let workers: io::Result<Vec<_>> = chunks
            .map(|chunk| std::thread::Builder::new().spawn_scoped(scope, move || read(chunk)))
            .collect();
        let Ok(workers) = workers else {
            return read(paths);
        };
        let mut contents = read(first)?;
        for worker in workers {
            contents.extend(worker.join().ok()??);
        }
        Some(contents)
    })
}

fn config_paths(repo: &gix::Repository) -> Option<Vec<PathBuf>> {
    let mut paths = vec![
        repo.common_dir().join("config"),
        repo.git_dir().join("config.worktree"),
    ];
    for source in [Source::System, Source::Git, Source::User] {
        paths.extend(
            source
                .storage_location(&mut gix::path::env::var)
                .map(|p| p.into_owned()),
        );
    }
    let config = repo.config_snapshot();
    let home = gix::path::env::home_dir();
    for section in config.plumbing().sections() {
        let origin = section.meta().path.as_ref();
        paths.extend(origin.cloned());
        let name = section.header().name();
        let conditional = name.eq_ignore_ascii_case(b"includeif");
        if conditional {
            paths.push(repo.git_dir().join("HEAD"));
        }
        if conditional || name.eq_ignore_ascii_case(b"include") {
            for value in section.values("path") {
                let target = gix::config::Path::from(value)
                    .interpolate(gix::config::path::interpolate::Context {
                        home_dir: home.as_deref(),
                        ..Default::default()
                    })
                    .ok()?;
                paths.push(if target.is_absolute() {
                    target.into_owned()
                } else {
                    origin?.parent()?.join(target)
                });
            }
        }
    }
    paths.sort_unstable();
    paths.dedup();
    Some(paths)
}
