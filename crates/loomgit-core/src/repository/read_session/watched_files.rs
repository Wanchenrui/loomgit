use super::Contents;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek},
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::{Component, PathBuf, Prefix},
    sync::{mpsc, LazyLock},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{
        FileStandardInfo, FindCloseChangeNotification, FindFirstChangeNotificationW, GetDriveTypeW,
        GetFileAttributesW, GetFileInformationByHandleEx, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_STANDARD_INFO, INVALID_FILE_ATTRIBUTES,
    },
    System::Threading::WaitForSingleObject,
};

const DRIVE_FIXED: u32 = 3;

struct DirectoryChange(isize);

impl Drop for DirectoryChange {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0 as HANDLE) };
    }
}

enum Input {
    Missing(Vec<u16>),
    Probe(Vec<u16>),
    Bytes(File),
}

struct Files {
    paths: Vec<PathBuf>,
    probe_from: usize,
    changes: Vec<DirectoryChange>,
    inputs: Vec<Input>,
}

impl Files {
    fn open(paths: Vec<PathBuf>, probe_from: usize) -> Option<Self> {
        let mut seen = HashSet::new();
        let mut changes = Vec::new();
        for path in &paths {
            if !path.is_absolute() {
                return None;
            }
            let mut ancestors: Vec<_> = path.parent()?.ancestors().collect();
            // Subscribe from the volume down so replacing a parent invalidates its descendants.
            ancestors.reverse();
            for dir in ancestors {
                if !seen.insert(dir) {
                    continue;
                }
                let wide: Vec<_> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
                if dir.parent().is_none() {
                    if !matches!(dir.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                        || unsafe { GetDriveTypeW(wide.as_ptr()) } != DRIVE_FIXED
                    {
                        return None;
                    }
                }
                match fs::symlink_metadata(dir) {
                    Ok(meta)
                        if meta.is_dir()
                            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    _ => return None,
                }
                let handle = unsafe {
                    FindFirstChangeNotificationW(
                        wide.as_ptr(),
                        0,
                        FILE_NOTIFY_CHANGE_FILE_NAME
                            | FILE_NOTIFY_CHANGE_DIR_NAME
                            | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                    )
                };
                if handle == INVALID_HANDLE_VALUE {
                    return None;
                }
                changes.push(DirectoryChange(handle as isize));
            }
        }
        let mut inputs = Vec::with_capacity(paths.len());
        for (i, path) in paths.iter().enumerate() {
            let wide = || path.as_os_str().encode_wide().chain(Some(0)).collect();
            if i >= probe_from {
                inputs.push(Input::Probe(wide()));
                continue;
            }
            inputs.push(match fs::symlink_metadata(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Input::Missing(wide()),
                Ok(meta)
                    if meta.is_file()
                        && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 =>
                {
                    Input::Bytes(File::open(path).ok()?)
                }
                _ => return None,
            });
        }
        Some(Self {
            paths,
            probe_from,
            changes,
            inputs,
        })
    }

    fn unchanged(&self) -> bool {
        self.changes
            .iter()
            .all(|change| unsafe { WaitForSingleObject(change.0 as HANDLE, 0) == WAIT_TIMEOUT })
    }

    fn read(&mut self, paths: &[PathBuf], probe_from: usize) -> Option<Contents> {
        if self.probe_from != probe_from || self.paths != paths || !self.unchanged() {
            return None;
        }
        // Name notifications validate handle identity. Contents, including same-size
        // in-place rewrites with a restored mtime, are always read from the files.
        let contents = self
            .inputs
            .iter_mut()
            .map(|input| match input {
                // Name notifications can be delivered after the writer returns.
                // Always query the live name for new attributes and optional configuration.
                Input::Missing(path) => (!exists(path)?).then_some(None),
                Input::Probe(path) => Some(exists(path)?.then(Vec::new)),
                Input::Bytes(file) => {
                    let mut info: FILE_STANDARD_INFO = unsafe { std::mem::zeroed() };
                    if unsafe {
                        GetFileInformationByHandleEx(
                            file.as_raw_handle(),
                            FileStandardInfo,
                            (&mut info as *mut FILE_STANDARD_INFO).cast(),
                            std::mem::size_of_val(&info) as u32,
                        )
                    } == 0
                        || info.DeletePending
                        || info.NumberOfLinks == 0
                    {
                        return None;
                    }
                    file.rewind().ok()?;
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes).ok()?;
                    Some(Some(bytes))
                }
            })
            .collect::<Option<Contents>>()?;
        self.unchanged().then_some(contents)
    }
}

fn exists(path: &[u16]) -> Option<bool> {
    if unsafe { GetFileAttributesW(path.as_ptr()) } != INVALID_FILE_ATTRIBUTES {
        return Some(true);
    }
    match io::Error::last_os_error().raw_os_error()? as u32 {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Some(false),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Cache {
    files: Option<Files>,
    pending: Option<mpsc::Receiver<Option<Files>>>,
    retry_after: Option<std::time::Instant>,
}

impl Cache {
    pub(super) fn read(&mut self, paths: &[PathBuf], probe_from: usize) -> Option<Contents> {
        if let Some(reply) = &self.pending {
            match reply.try_recv() {
                Ok(Some(files)) => self.files = Some(files),
                Ok(None) => {
                    self.retry_after =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(5))
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            self.pending = None;
        }
        if let Some(bytes) = self.files.as_mut().and_then(|f| f.read(paths, probe_from)) {
            return Some(bytes);
        }
        self.files = None;
        if self
            .retry_after
            .is_some_and(|until| until > std::time::Instant::now())
        {
            return None;
        }
        // The foreground uses the ordinary read pool while subscriptions are established.
        type Job = (Vec<PathBuf>, usize, mpsc::Sender<Option<Files>>);
        static WORKER: LazyLock<Option<mpsc::Sender<Job>>> = LazyLock::new(|| {
            let (send, recv) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("loomgit-read-handles".into())
                .spawn(move || {
                    for (paths, probe_from, reply) in recv {
                        let _ = reply.send(Files::open(paths, probe_from));
                    }
                })
                .ok()?;
            Some(send)
        });
        let (send, recv) = mpsc::channel();
        WORKER
            .as_ref()?
            .send((paths.to_vec(), probe_from, send))
            .ok()?;
        self.pending = Some(recv);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rewritten_bytes_and_rejects_renamed_inputs() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("index");
        let attr = root.path().join("attributes");
        let paths = vec![file.clone(), attr.clone()];
        fs::write(&file, b"old").unwrap();
        let stamp = file.metadata().unwrap().modified().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut cached = loop {
            let mut files = Files::open(paths.clone(), 1).unwrap();
            if let Some(bytes) = files.read(&paths, 1) {
                assert_eq!(bytes, vec![Some(b"old".to_vec()), None]);
                break files;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "directory notifications stayed busy"
            );
        };
        fs::write(&file, b"new").unwrap();
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        if let Some(content) = cached.read(&paths, 1) {
            assert_eq!(content[0].as_deref(), Some(&b"new"[..]));
        }
        fs::write(&attr, b"* -diff").unwrap();
        if let Some(contents) = cached.read(&paths, 1) {
            assert!(contents[1].is_some());
        }
        let next = root.path().join("index.lock");
        fs::write(&next, b"abc").unwrap();
        let mut cached = Files::open(paths.clone(), 1).unwrap();
        fs::rename(next, &file).unwrap();
        assert!(cached.read(&paths, 1).is_none());
    }
}
