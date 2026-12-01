use crate::repository::{Repository, Result};
use std::{fs, path::Path};

pub(crate) fn oid(repo: &Repository, bytes: &[u8]) -> Result<String> {
    gix::objs::compute_hash(
        repo.native(false)?.object_hash(),
        gix::objs::Kind::Blob,
        bytes,
    )
    .map(|oid| oid.to_string())
    .map_err(|e| e.to_string())
}

pub(crate) fn raw_gitdir(repo: &Repository) -> Result<tempfile::TempDir> {
    let private = tempfile::tempdir().map_err(|e| e.to_string())?;
    let format = format!("--object-format={}", repo.native(false)?.object_hash());
    let init = Repository::command(
        private.path(),
        &["init", "--bare", "--template=", &format, "."],
    )
    .output()
    .map_err(|e| e.to_string())?;
    if !init.status.success() {
        return Err(String::from_utf8_lossy(&init.stderr).trim().to_owned());
    }
    let info = private.path().join("info");
    fs::create_dir_all(&info).map_err(|e| e.to_string())?;
    // info/attributes has priority over the source repository, system and user rules.
    fs::write(
        info.join("attributes"),
        b"* -diff -text -eol -filter -ident -working-tree-encoding\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(private)
}

pub(super) fn read(repo: &Repository, name: &str, path: &Path) -> Result<Vec<u8>> {
    let direct = fs::read(path);
    #[cfg(windows)]
    {
        trusted(repo, name, path, direct)
    }
    #[cfg(not(windows))]
    {
        let _ = (repo, name);
        direct.map_err(|e| e.to_string())
    }
}

// With transparent encryption, the daemon and Git can see different bytes.
// The raw Git OID decides which bytes can enter the index or the trash ref.
#[cfg(any(windows, test))]
fn trusted(
    repo: &Repository,
    name: &str,
    path: &Path,
    direct: std::io::Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let expected = repo.git(&["hash-object", "--no-filters", "--", name])?;
    if let Ok(bytes) = direct {
        if oid(repo, &bytes)? == expected.trim() {
            return Ok(bytes);
        }
    }
    let private = raw_gitdir(repo)?;
    let parent = path.parent().ok_or("工作树文件路径无效。")?;
    let file = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("工作树文件路径无效。")?;
    let out = Repository::command(
        parent,
        &[
            "-c",
            "core.autocrlf=false",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--text",
            "--",
            "/dev/null",
            file,
        ],
    )
    .env("GIT_DIR", private.path())
    .env("GIT_WORK_TREE", parent)
    .output()
    .map_err(|e| e.to_string())?;
    if !matches!(out.status.code(), Some(0 | 1)) {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    // /dev/null has no lines. Every hunk record is an addition, including
    // additions that themselves start with '+' or the literal no-newline text.
    let mut bytes = Vec::new();
    let mut lines = out.stdout.split_inclusive(|b| *b == b'\n');
    if lines.any(|l| l.starts_with(b"@@ ")) {
        for line in lines {
            if let Some(added) = line.strip_prefix(b"+") {
                bytes.extend_from_slice(added);
            } else if line.starts_with(b"\\ No newline at end of file")
                && bytes.last() == Some(&b'\n')
            {
                bytes.pop();
            } else {
                return Err("无法核验 Git 的原始文件视图。".into());
            }
        }
    }
    let binary = bytes
        .iter()
        .any(|b| *b < 0x20 && !b"\t\r\n\x0c".contains(b))
        || loomgit_patch::encoding(&bytes, None).is_err();
    if binary || oid(repo, &bytes)? != expected.trim() {
        return Err(
            "工作区与 Git 读取的原始字节不一致，无法核验文本。请使用受信任应用检查文件。".into(),
        );
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divergent_views_use_verified_git_text_and_reject_opaque_content() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Repository::command(dir.path(), &["init", "-q"])
            .status()
            .unwrap()
            .success());
        let repo = Repository::open(dir.path()).unwrap();
        let path = dir.path().join("view");
        let text = b"+++ original\r\n\\ No newline at end of file\nlast";
        fs::write(&path, text).unwrap();
        assert_eq!(
            trusted(&repo, "view", &path, Ok(b"\0opaque view".to_vec())).unwrap(),
            text
        );
        fs::write(
            dir.path().join(".gitattributes"),
            b"view text working-tree-encoding=GBK eol=crlf\n",
        )
        .unwrap();
        let legacy = loomgit_patch::GBK.encode("中文\r\n末行").0;
        fs::write(&path, &legacy).unwrap();
        assert_eq!(
            trusted(&repo, "view", &path, Ok(b"\0other".to_vec())).unwrap(),
            legacy.as_ref()
        );
        fs::write(&path, b"\0opaque Git view").unwrap();
        assert!(trusted(&repo, "view", &path, Ok(text.to_vec()))
            .unwrap_err()
            .contains("无法核验文本"));
        assert!(repo.trash_list().unwrap().as_array().unwrap().is_empty());
    }
}
