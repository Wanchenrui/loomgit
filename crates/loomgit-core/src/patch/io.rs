use super::*;
use gix::{bstr::ByteSlice, index::entry::Stage, objs::tree::EntryKind};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct Entry {
    pub mode: Option<String>,
    pub bytes: Vec<u8>,
}

pub(crate) fn work_path(repo: &Repository, name: &str) -> Result<PathBuf> {
    checked_path(repo, name, false)
}

// Only raw preimage verification may inspect a symlink at the final component.
pub(crate) fn checked_path(repo: &Repository, name: &str, link_leaf: bool) -> Result<PathBuf> {
    if name.is_empty()
        || name.contains(['\\', ':', '\0'])
        || name.split('/').any(|s| {
            s.is_empty()
                || s == "."
                || s == ".."
                || s.trim_end_matches([' ', '.']).eq_ignore_ascii_case(".git")
                || s.eq_ignore_ascii_case("git~1")
        })
    {
        return Err("工作树文件路径无效。".into());
    }
    let mut location = repo.cwd.clone();
    for component in Path::new(name).components() {
        let Component::Normal(segment) = component else {
            return Err("需要仓库内的相对路径。".into());
        };
        location.push(segment);
        match fs::symlink_metadata(&location) {
            Ok(m) => {
                #[cfg(windows)]
                let link = std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0;
                #[cfg(not(windows))]
                let link = m.file_type().is_symlink();
                if link && !(link_leaf && location == repo.cwd.join(name)) {
                    return Err("行级操作仅支持普通文件。".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(repo.cwd.join(name))
}

fn blob(repo: &gix::Repository, id: gix::ObjectId, mode: EntryKind) -> Result<Entry> {
    if !matches!(mode, EntryKind::Blob | EntryKind::BlobExecutable) {
        return Err("行级操作仅支持普通文件。".into());
    }
    let data = repo.find_blob(id).map_err(|e| e.to_string())?.take_data();
    Ok(Entry {
        mode: Some(format!("{:o}", mode as u16)),
        bytes: data,
    })
}

pub(crate) fn index(repo: &gix::Repository, name: &str) -> Result<Entry> {
    let index = repo.index_or_empty().map_err(|e| e.to_string())?;
    match index.entry_by_path_and_stage(name.as_bytes().as_bstr(), Stage::Unconflicted) {
        Some(entry) => {
            let mode = entry
                .mode
                .to_tree_entry_mode()
                .ok_or("行级操作仅支持普通文件。")?;
            blob(repo, entry.id, mode.kind())
        }
        None => Ok(Entry::default()),
    }
}

pub(crate) fn head(repo: &gix::Repository, name: &str) -> Result<Entry> {
    let tree = repo
        .head_tree_id_or_empty()
        .map_err(|e| e.to_string())?
        .object()
        .map_err(|e| e.to_string())?
        .into_tree();
    tree_entry(repo, &tree, name)
}

pub(crate) fn tree_entry(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
    name: &str,
) -> Result<Entry> {
    match tree.lookup_entry_by_path(name).map_err(|e| e.to_string())? {
        Some(entry) => blob(repo, entry.object_id(), entry.mode().kind()),
        None => Ok(Entry::default()),
    }
}

pub(crate) fn working(repo: &Repository, name: &str, index_mode: Option<&str>) -> Result<Entry> {
    let path = work_path(repo, name)?;
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Entry::default()),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() {
        return Err("行级操作仅支持普通文件。".into());
    }
    #[cfg(unix)]
    let mode = {
        let _ = index_mode;
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o100 != 0 {
            "100755"
        } else {
            "100644"
        }
    };
    #[cfg(windows)]
    let mode = index_mode.unwrap_or("100644");
    Ok(Entry {
        bytes: super::bytes::read(repo, name, &path)?,
        mode: Some(mode.into()),
    })
}

pub(crate) struct Format {
    pub codec: &'static Encoding,
    pub declared: bool,
    pub normalize: bool,
    pub checkout_crlf: bool,
    pub binary: bool,
    pub custom: bool,
}

impl Format {
    pub fn read(cfg: &gix::Repository, path: &str, work: &Entry, index: &Entry) -> Result<Self> {
        use gix::{attrs::StateRef, worktree::stack::state::attributes::Source};
        let git_index = cfg.index_or_empty().map_err(|e| e.to_string())?;
        let mut attrs = cfg
            .attributes_only(&git_index, Source::WorktreeThenIdMapping)
            .map_err(|e| e.to_string())?;
        let mut matched = attrs.selected_attribute_matches([
            "working-tree-encoding",
            "diff",
            "text",
            "eol",
            "filter",
            "ident",
        ]);
        attrs
            .at_entry(path, None)
            .map_err(|e| e.to_string())?
            .matching_attributes(&mut matched);
        let values: Vec<_> = matched
            .iter_selected()
            .map(|m| match m.assignment.state {
                StateRef::Set => "set",
                StateRef::Unset => "unset",
                StateRef::Unspecified => "unspecified",
                StateRef::Value(value) => std::str::from_utf8(value.as_bstr()).unwrap_or("invalid"),
            })
            .collect();
        let [label, diff, text, eol, filter, ident] = values[..] else {
            return Err("无法读取路径属性。".into());
        };
        let declared = !matches!(label, "unspecified" | "unset");
        let data = if work.mode.is_some() {
            &work.bytes
        } else {
            &index.bytes
        };
        let decoded = loomgit_patch::encoding(data, declared.then_some(label));
        // Unknown declared encodings must not silently use another encoder.
        let codec = if declared {
            decoded.clone()?
        } else {
            decoded.clone().unwrap_or(UTF_8)
        };
        let auto = cfg
            .config_snapshot()
            .string("core.autocrlf")
            .map(|s| s.to_string().to_ascii_lowercase())
            .unwrap_or_default();
        let core_eol = cfg
            .config_snapshot()
            .string("core.eol")
            .map(|s| s.to_string())
            .unwrap_or_default();
        let normalize = text != "unset"
            && (text == "set"
                || matches!(eol, "lf" | "crlf")
                || ((text == "auto" || matches!(auto.as_str(), "true" | "input"))
                    && !index.bytes.windows(2).any(|p| p == b"\r\n")));
        let checkout_crlf = eol == "crlf"
            || (eol != "lf"
                && (auto == "true"
                    || (auto != "input"
                        && (core_eol == "crlf"
                            || (cfg!(windows) && matches!(core_eol.as_str(), "" | "native"))))));
        Ok(Self {
            codec,
            declared,
            normalize,
            checkout_crlf,
            binary: diff == "unset"
                || data.contains(&0)
                || index.bytes.contains(&0)
                || decoded.is_err(),
            custom: !matches!(filter, "unset" | "unspecified")
                || ident == "set"
                || !matches!(diff, "set" | "unset" | "unspecified"),
        })
    }

    // Only cross Git's declared encoding boundary on the lines taken from the other side.
    pub fn to_index(&self, line: &[u8]) -> Result<Vec<u8>> {
        let line = if self.normalize && line.ends_with(b"\r\n") {
            [&line[..line.len() - 2], b"\n"].concat()
        } else {
            line.to_vec()
        };
        if !self.declared || self.codec == UTF_8 {
            return Ok(line);
        }
        self.codec
            .decode_without_bom_handling_and_without_replacement(&line)
            .map(|s| s.into_owned().into_bytes())
            .ok_or_else(|| "变更行不符合声明的工作树编码。".into())
    }

    pub fn to_work(&self, line: &[u8]) -> Result<Vec<u8>> {
        let mut out = if self.declared && self.codec != UTF_8 {
            let s = std::str::from_utf8(line).map_err(|_| "索引中的规范编码应为 UTF-8。")?;
            let (bytes, _, errors) = self.codec.encode(s);
            if errors {
                return Err("所选索引行无法以工作树编码表示。".into());
            }
            bytes.into_owned()
        } else {
            line.to_vec()
        };
        if self.normalize && self.checkout_crlf && out.ends_with(b"\n") && !out.ends_with(b"\r\n") {
            out.pop();
            out.extend_from_slice(b"\r\n");
        }
        Ok(out)
    }
}
