use super::{field, Repository, R};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

fn locations() -> Vec<PathBuf> {
    if let Some(path) = env::var_os("LOOMGIT_LEGACY_HISTORY") {
        return vec![PathBuf::from(path)];
    }
    let base = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
    };
    base.into_iter()
        .flat_map(|root| {
            ["loomgit", "LoomGit 织仓"].map(|s| root.join(s).join("recovery-history-v1.json"))
        })
        .collect()
}

pub(super) fn records(repo: &Repository) -> R<Vec<Value>> {
    let mut records = HashMap::new();
    let mut paths = HashMap::new();
    for path in locations() {
        let f = match fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        };
        let data: Value =
            serde_json::from_reader(f).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
        for group in data
            .as_object()
            .ok_or("恢复记录格式无效。")?
            .values()
            .filter_map(Value::as_array)
        {
            for record in group {
                let original = Path::new(field(record, "repoPath"));
                if !original.is_absolute() || !record["id"].is_string() {
                    continue;
                }
                let matches = paths.entry(original.to_path_buf()).or_insert_with(|| {
                    if original == repo.cwd {
                        return true;
                    }
                    // A legacy selection can name a subdirectory or filesystem alias.
                    original
                        .ancestors()
                        .find(|p| p.is_dir())
                        .and_then(|dir| Repository::open(dir).ok())
                        .is_some_and(|old| old.git_dir == repo.git_dir)
                });
                if *matches {
                    let mut record = record.clone();
                    record["repoPath"] = json!(repo.cwd);
                    records.insert(field(&record, "id").to_owned(), record);
                }
            }
        }
    }
    Ok(records.into_values().collect())
}
