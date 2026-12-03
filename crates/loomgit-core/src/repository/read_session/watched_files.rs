use super::Contents;
use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{mpsc, LazyLock},
};
use windows_sys::{
    Wdk::Storage::FileSystem::{FileNamesInformation, NtQueryDirectoryFile},
    Win32::{
        Foundation::{
            HANDLE, INVALID_HANDLE_VALUE, STATUS_NO_MORE_FILES, STATUS_NO_SUCH_FILE,
            UNICODE_STRING, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW, GetDriveTypeW,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME,
        },
        System::Threading::WaitForSingleObject,
    },
};

const DRIVE_FIXED: u32 = 3;

struct DirectoryChange(isize);

impl Drop for DirectoryChange {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0 as HANDLE) };
    }
}

// One synchronous directory handle per search name. Windows remembers the first
// name on a handle; restarting the scan then looks up that exact entry, including
// a replacement that has not yet triggered its directory change notification.
struct Entry {
    parent: File,
    name: Vec<u16>,
    direct: bool,
}

impl Entry {
    fn open(path: &Path) -> Option<Self> {
        let mut child = path;
        loop {
            let parent = child.parent()?;
            match File::options()
                .access_mode(FILE_LIST_DIRECTORY)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(parent)
            {
                Ok(parent) => {
                    return Some(Self {
                        parent,
                        name: child.file_name()?.encode_wide().collect(),
                        direct: child == path,
                    })
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => child = parent,
                _ => return None,
            }
        }
    }

    fn exists(&mut self) -> Option<bool> {
        let bytes = u16::try_from(self.name.len() * 2).ok()?;
        let name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: self.name.as_mut_ptr(),
        };
        let mut result = [0u64; 128];
        let mut io = Default::default();
        let status = unsafe {
            NtQueryDirectoryFile(
                self.parent.as_raw_handle(),
                std::ptr::null_mut(),
                None,
                std::ptr::null(),
                &mut io,
                result.as_mut_ptr().cast(),
                std::mem::size_of_val(&result) as u32,
                FileNamesInformation,
                true,
                &name,
                true,
            )
        };
        match status {
            STATUS_NO_SUCH_FILE | STATUS_NO_MORE_FILES => Some(false),
            0 if self.direct && io.Information != 0 => Some(true),
            _ => None,
        }
    }
}

struct Files {
    paths: Vec<PathBuf>,
    probe_from: usize,
    changes: Vec<DirectoryChange>,
    data: Vec<PathBuf>,
    slots: Vec<usize>,
    probes: Vec<(usize, Entry)>,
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
        let mut data = Vec::new();
        let mut slots = Vec::new();
        let mut probes = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            if i < probe_from && path.try_exists().ok()? {
                slots.push(i);
                data.push(path.clone());
            } else {
                probes.push((i, Entry::open(path)?));
            }
        }
        Some(Self {
            paths,
            probe_from,
            changes,
            data,
            slots,
            probes,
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
        // Read the current index and configuration in parallel with live name probes.
        // Releasing every data handle here lets Git immediately rename its lockfiles.
        let (bytes, mut contents) = super::read_with_probes(&self.data, self.data.len(), || {
            let mut contents = vec![None; paths.len()];
            for (i, entry) in &mut self.probes {
                if entry.exists()? {
                    if *i < probe_from {
                        return None;
                    } // A previously absent configuration now exists.
                    contents[*i] = Some(Vec::new());
                }
            }
            Some(contents)
        })?;
        for (slot, bytes) in self.slots.iter().zip(bytes) {
            contents[*slot] = bytes;
        }
        self.unchanged().then_some(contents)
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
    fn reads_rewritten_and_replaced_inputs_without_holding_lock_targets() {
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
        if let Some(contents) = cached.read(&paths, 1) {
            assert_eq!(contents[0].as_deref(), Some(&b"abc"[..]));
        }
    }
}
