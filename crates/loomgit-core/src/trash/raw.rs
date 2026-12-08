use super::*;
use std::process::{Command, Output, Stdio};

fn checked(output: std::io::Result<Output>) -> Result<Vec<u8>> {
    let output = output.map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(output.stdout)
}

fn image(native: &gix::Repository, name: &str, data: Option<(&str, &[u8])>) -> Result<String> {
    let mut entries = Vec::new();
    if let Some((mode, bytes)) = data {
        let oid = native
            .write_blob(bytes)
            .map_err(|e| e.to_string())?
            .detach();
        entries.push(Entry {
            mode: match mode {
                "100755" => EntryKind::BlobExecutable,
                "120000" => EntryKind::Link,
                _ => EntryKind::Blob,
            }
            .into(),
            filename: name.into(),
            oid,
        });
    }
    native
        .write_object(&Tree { entries })
        .map(|id| id.to_string())
        .map_err(|e| e.to_string())
}

fn verify(repo: &Repository, path: &str, data: Option<(&str, &[u8])>) -> Result<()> {
    #[cfg(unix)]
    if let Some(("120000", bytes)) = data {
        use std::os::unix::ffi::OsStrExt;
        let target = crate::patch::io::checked_path(repo, path, true)?;
        let link = fs::read_link(target).map_err(|e| e.to_string())?;
        if link.as_os_str().as_bytes() != bytes {
            return Err("符号链接已变化，请刷新后重试。".into());
        }
        return Ok(());
    }
    let target = work_path(repo, path)?;
    let Some((_, bytes)) = data else {
        return match fs::symlink_metadata(target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err("工作区文件存在，请刷新后重试。".into()),
        };
    };
    let expected = crate::patch::raw_oid(repo, bytes)?;
    let observed = repo.git(&["hash-object", "--no-filters", "--", path])?;
    if expected != observed.trim() {
        return Err("Git 读取的工作区原始字节与预期不同，请保留回收站记录并刷新。".into());
    }
    Ok(())
}

fn apply(mut git: Command, patch: &[u8], args: &[&str]) -> Result<()> {
    let mut child = git
        .arg("apply")
        .arg("--binary")
        .arg("--whitespace=nowarn")
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let write = child
        .stdin
        .take()
        .ok_or("Git 输入流无效。")?
        .write_all(patch);
    checked(child.wait_with_output())?;
    write.map_err(|e| e.to_string())
}

// Trusted Git owns the file creation and replacement, including any enterprise
// transparent-encryption policy. Raw images already include their original
// encoding and EOL. Apply them as binary under private attributes and index.
pub(crate) fn replace(
    repo: &Repository,
    path: &str,
    before: Option<(&str, &[u8])>,
    after: Option<(&str, &[u8])>,
) -> Result<()> {
    verify(repo, path, before)?;
    if before == after {
        return Ok(());
    }
    let target = crate::patch::io::checked_path(repo, path, matches!(before, Some(("120000", _))))?;
    let parent = target.parent().ok_or("工作树路径无效。")?;
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("工作树路径无效。")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let native = repo.native(false)?;
    let old = image(&native, name, before)?;
    let new = image(&native, name, after)?;
    let private = crate::patch::raw_gitdir(repo)?;
    let git = || {
        let mut cmd = Repository::command(
            parent,
            &["-c", "core.autocrlf=false", "-c", "core.fileMode=true"],
        );
        cmd.env("GIT_DIR", private.path())
            .env("GIT_WORK_TREE", parent)
            .env("GIT_OBJECT_DIRECTORY", repo.common_dir.join("objects"));
        cmd
    };
    let patch = checked(
        git()
            .args([
                "diff-tree",
                "-p",
                "--binary",
                "--full-index",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                &old,
                &new,
            ])
            .output(),
    )?;
    apply(git(), &patch, &["--check"])?;
    apply(git(), &patch, &[])?;
    // --reverse --check reads the written bytes through the same Git process
    // policy and verifies the full binary postimage OID without writing again.
    apply(git(), &patch, &["--reverse", "--check"])?;
    verify(repo, path, after)
}
