use fs2::FileExt;
use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

pub(crate) fn directory() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("LOOMGIT_STATE_DIR") {
        return Ok(dir.into());
    }
    let root = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))
        .ok_or("找不到最近仓库的用户目录。")?;
    Ok(root.join("LoomGit"))
}

pub(crate) fn update(path: Option<&str>, remember: bool) -> Result<Vec<String>, String> {
    let dir = directory()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("recent.lock"))
        .map_err(|e| e.to_string())?;
    FileExt::lock_exclusive(&lock).map_err(|e| e.to_string())?;
    let file = dir.join("recent.json");
    let mut paths: Vec<String> = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.to_string()),
    };
    if let Some(path) = path {
        if remember && paths.first().is_some_and(|first| first == path) {
            return Ok(paths);
        }
        paths.retain(|item| item != path);
        if remember {
            paths.insert(0, path.to_owned());
            paths.truncate(32);
        }
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut temp, &paths).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        temp.persist(file).map_err(|e| e.to_string())?;
    }
    Ok(paths)
}
