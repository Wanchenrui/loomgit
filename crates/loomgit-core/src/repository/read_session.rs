use super::Result;
use gix::{config::Source, ThreadSafeRepository};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(windows)]
mod watched_files;

type Contents = Vec<Option<Vec<u8>>>;

pub(super) struct ReadSession {
    repo: ThreadSafeRepository,
    paths: Vec<PathBuf>,
    contents: Option<Contents>,
    index: Option<(Vec<u8>, Arc<gix::index::File>)>,
    #[cfg(windows)]
    diff_files: watched_files::Cache,
}

impl ReadSession {
    pub(super) fn new(repo: ThreadSafeRepository) -> Self {
        let paths = config_paths(&repo.to_thread_local()).unwrap_or_default();
        Self {
            repo,
            paths,
            contents: None,
            index: None,
            #[cfg(windows)]
            diff_files: Default::default(),
        }
    }

    pub(super) fn native(&mut self, refresh: bool) -> Result<gix::Repository> {
        let before = read_contents(&self.paths);
        self.refresh(refresh, before)
    }

    pub(super) fn indexed(
        &mut self,
        name: &str,
    ) -> Result<(gix::Repository, Arc<gix::index::File>, bool)> {
        let native = self.repo.to_thread_local();
        let path = native.index_path();
        let mut attrs = AttributeFiles::new(&native, name)?;
        let mut paths = self.paths.clone();
        paths.push(path.clone());
        let attr_start = paths.len();
        paths.extend_from_slice(&attrs.paths);
        let probe_from = attr_start + attrs.globals;
        #[cfg(windows)]
        let wave = self.diff_files.read(&paths, probe_from);
        #[cfg(not(windows))]
        let wave: Option<Contents> = None;
        let mut contents = wave
            .or_else(|| read_wave(&paths, probe_from))
            .ok_or("无法读取仓库配置或索引。")?;
        let mut attr_contents = contents.split_off(attr_start);
        let bytes = contents.pop().flatten().ok_or("仓库没有索引。")?;
        let changed = self.contents.as_ref() != Some(&contents);
        let native = self.refresh(false, Some(contents))?;
        if changed {
            let refreshed = AttributeFiles::new(&native, name)?;
            if refreshed.paths != attrs.paths || refreshed.globals != attrs.globals {
                attr_contents =
                    read_wave(&refreshed.paths, refreshed.globals).ok_or("无法读取仓库属性。")?;
            }
            attrs = refreshed;
        }
        let index = self.parse_index(&native, path, bytes)?;
        let check_attrs = attrs.may_match(&native, &index, name, &attr_contents);
        Ok((native, index, check_attrs))
    }

    fn parse_index(
        &mut self,
        native: &gix::Repository,
        path: PathBuf,
        bytes: Vec<u8>,
    ) -> Result<Arc<gix::index::File>> {
        if let Some((cached, index)) = &self.index {
            if *cached == bytes {
                return Ok(index.clone());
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
            return Ok(Arc::new(index));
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
        Ok(index)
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

// Global attributes need their contents. Per-directory and info attributes only
// need a presence probe, since gix handles their symlinks, precedence and index fallback.
struct AttributeFiles {
    paths: Vec<PathBuf>,
    globals: usize,
}

impl AttributeFiles {
    fn new(repo: &gix::Repository, name: &str) -> Result<Self> {
        use gix::attrs::Source;
        let permissions = &repo.open_options().permissions.attributes;
        let mut paths = Vec::new();
        for (enabled, source) in [
            (permissions.git_binary, Source::GitInstallation),
            (permissions.system, Source::System),
        ] {
            if enabled {
                paths.extend(
                    source
                        .storage_location(&mut gix::path::env::var)
                        .map(|p| p.into_owned()),
                );
            }
        }
        let config = repo.config_snapshot();
        match config.trusted_path("core.attributesFile") {
            Some(path) => paths.push(path.map_err(|e| e.to_string())?.into_owned()),
            None if permissions.git => paths.extend(
                Source::Git
                    .storage_location(&mut gix::path::env::var)
                    .map(|p| p.into_owned()),
            ),
            None => {}
        }
        let globals = paths.len();
        paths.push(repo.common_dir().join("info/attributes"));
        let root = repo.workdir().ok_or("工作树目录不存在。")?;
        paths.extend(
            Path::new(name)
                .ancestors()
                .skip(1)
                .map(|p| root.join(p).join(".gitattributes")),
        );
        Ok(Self { paths, globals })
    }

    fn may_match(
        &self,
        repo: &gix::Repository,
        index: &gix::index::File,
        name: &str,
        files: &Contents,
    ) -> bool {
        use gix::{
            attrs::{
                search::{MetadataCollection, Outcome},
                Search,
            },
            bstr::ByteSlice,
            glob::pattern::Case,
        };
        if files[self.globals..].iter().any(Option::is_some) {
            return true;
        }
        let root = repo.workdir().unwrap();
        for path in &self.paths[self.globals + 1..] {
            let relative = path.strip_prefix(root).unwrap();
            let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(relative));
            if index.entry_by_path(key.as_bstr()).is_some() {
                return true;
            }
        }
        if files[..self.globals].iter().all(Option::is_none) {
            return false;
        }
        // A system-wide Git installation may define drivers only for selected suffixes.
        // Match the exact bytes from this wave before asking gix to load the full stack.
        let mut collection = MetadataCollection::default();
        let mut search = Search::default();
        for (path, bytes) in self.paths.iter().zip(&files[..self.globals]) {
            if let Some(bytes) = bytes {
                search.add_patterns_buffer(bytes, path.clone(), None, &mut collection, true);
            }
        }
        let mut outcome = Outcome::default();
        outcome.initialize(&collection);
        let case = if repo.config_snapshot().boolean("core.ignorecase") == Some(true) {
            Case::Fold
        } else {
            Case::Sensitive
        };
        search.pattern_matching_relative_path(
            name.as_bytes().as_bstr(),
            case,
            Some(false),
            &mut outcome,
        )
    }
}

fn read_contents(paths: &[PathBuf]) -> Option<Contents> {
    read_wave(paths, paths.len())
}

fn read_files(paths: &[PathBuf], probe_from: usize) -> Option<Contents> {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            if i >= probe_from {
                return path.try_exists().ok().map(|present| present.then(Vec::new));
            }
            match fs::read(path) {
                Ok(data) => Some(Some(data)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
                Err(_) => None,
            }
        })
        .collect()
}

#[cfg(not(windows))]
use self::read_files as read_wave;

#[cfg(windows)]
fn read_wave(paths: &[PathBuf], probe_from: usize) -> Option<Contents> {
    read_with_probes(paths, probe_from, || Some(())).map(|(contents, ())| contents)
}

#[cfg(windows)]
fn read_with_probes<T>(
    paths: &[PathBuf],
    probe_from: usize,
    probe: impl FnOnce() -> Option<T>,
) -> Option<(Contents, T)> {
    use std::sync::{mpsc, LazyLock};
    type Job = (Vec<PathBuf>, usize, mpsc::Sender<Option<Contents>>);
    static WORKERS: LazyLock<Vec<mpsc::Sender<Job>>> = LazyLock::new(|| {
        (0..7)
            .filter_map(|_| {
                let (send, recv) = mpsc::channel::<Job>();
                std::thread::Builder::new()
                    .name("loomgit-read".into())
                    .spawn(move || {
                        for (paths, probe_from, reply) in recv {
                            let _ = reply.send(read_files(&paths, probe_from));
                        }
                    })
                    .ok()?;
                Some(send)
            })
            .collect()
    });
    if paths.is_empty() || WORKERS.is_empty() {
        return Some((read_files(paths, probe_from)?, probe()?));
    }
    let lanes = WORKERS.len().min(paths.len());
    let boundary = |i: usize| paths.len() * i / lanes;
    let mut replies = Vec::new();
    for (i, worker) in WORKERS.iter().take(lanes).enumerate() {
        let start = boundary(i);
        let (send, recv) = mpsc::channel();
        worker
            .send((
                paths[start..boundary(i + 1)].to_vec(),
                probe_from.saturating_sub(start),
                send,
            ))
            .ok()?;
        replies.push(recv);
    }
    let probed = probe()?;
    let mut contents = Vec::with_capacity(paths.len());
    for reply in replies {
        contents.extend(reply.recv().ok()??);
    }
    Some((contents, probed))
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
