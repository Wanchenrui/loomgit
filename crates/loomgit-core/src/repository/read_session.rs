use super::Result;
use gix::{config::Source, ThreadSafeRepository};
use std::{fs, io, path::PathBuf, sync::Arc};

type Contents = Vec<Option<Vec<u8>>>;

pub(super) struct ReadSession {
    repo: ThreadSafeRepository,
    paths: Vec<PathBuf>,
    contents: Option<Contents>,
    index: Option<(Vec<u8>, Arc<gix::index::File>)>,
}

impl ReadSession {
    pub(super) fn new(repo: ThreadSafeRepository) -> Self {
        let paths = config_paths(&repo.to_thread_local()).unwrap_or_default();
        Self {
            repo,
            paths,
            contents: None,
            index: None,
        }
    }

    pub(super) fn native(&mut self, refresh: bool) -> Result<gix::Repository> {
        let before = read_contents(&self.paths);
        self.refresh(refresh, before)
    }

    pub(super) fn indexed(&mut self) -> Result<(gix::Repository, Arc<gix::index::File>)> {
        let path = self.repo.to_thread_local().index_path();
        let mut paths = self.paths.clone();
        paths.push(path.clone());
        let mut contents = read_contents(&paths).ok_or("无法读取仓库配置或索引。")?;
        let bytes = contents.pop().flatten().ok_or("仓库没有索引。")?;
        let native = self.refresh(false, Some(contents))?;
        if let Some((cached, index)) = &self.index {
            if *cached == bytes {
                return Ok((native, index.clone()));
            }
        }
        let hash = native.object_hash();
        let (state, checksum) = gix::index::State::from_bytes(
            &bytes,
            std::time::UNIX_EPOCH.into(),
            hash,
            Default::default(),
        )
        .map_err(|e| e.to_string())?;
        if state.link().is_some() {
            // A split index also depends on its separate shared index file.
            let index = native.open_index().map_err(|e| e.to_string())?;
            return Ok((native, Arc::new(index)));
        }
        if let Some(expected) = checksum.filter(|id| !id.is_null()) {
            let mut hasher = gix::hash::hasher(hash);
            hasher.update(&bytes[..bytes.len() - hash.len_in_bytes()]);
            if hasher.try_finalize().map_err(|e| e.to_string())? != expected {
                return Err("仓库索引校验和不匹配。".into());
            }
        }
        let index = Arc::new(gix::index::File::from_state(state, path));
        self.index = Some((bytes, index.clone()));
        Ok((native, index))
    }

    fn refresh(&mut self, refresh: bool, before: Option<Contents>) -> Result<gix::Repository> {
        if !refresh && before.is_some() && before == self.contents {
            return Ok(self.repo.to_thread_local());
        }

        let mut native = self.repo.to_thread_local();
        native.reload().map_err(|e| e.to_string())?;
        let paths = config_paths(&native);
        // Only retain a configuration observed unchanged across the reload.
        self.contents = match paths {
            Some(paths) if paths == self.paths => {
                before.filter(|v| read_contents(&paths).as_ref() == Some(v))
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

fn read_files(paths: &[PathBuf]) -> Option<Contents> {
    paths
        .iter()
        .map(|path| match fs::read(path) {
            Ok(data) => Some(Some(data)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
            Err(_) => None,
        })
        .collect()
}

#[cfg(not(windows))]
use self::read_files as read_contents;

#[cfg(windows)]
fn read_contents(paths: &[PathBuf]) -> Option<Contents> {
    use std::sync::{mpsc, LazyLock};
    type Job = (Vec<PathBuf>, mpsc::Sender<Option<Contents>>);
    static WORKERS: LazyLock<Vec<mpsc::Sender<Job>>> = LazyLock::new(|| {
        (0..3)
            .filter_map(|_| {
                let (send, recv) = mpsc::channel::<Job>();
                std::thread::Builder::new()
                    .name("loomgit-read".into())
                    .spawn(move || {
                        for (paths, reply) in recv {
                            let _ = reply.send(read_files(&paths));
                        }
                    })
                    .ok()?;
                Some(send)
            })
            .collect()
    });
    if paths.len() < 3 || WORKERS.is_empty() {
        return read_files(paths);
    }
    let mut chunks = paths.chunks(paths.len().div_ceil(WORKERS.len() + 1));
    let first = chunks.next()?;
    let mut replies = Vec::new();
    for (chunk, worker) in chunks.zip(WORKERS.iter()) {
        let (send, recv) = mpsc::channel();
        worker.send((chunk.to_vec(), send)).ok()?;
        replies.push(recv);
    }
    let mut contents = read_files(first)?;
    for reply in replies {
        contents.extend(reply.recv().ok()??);
    }
    Some(contents)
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
