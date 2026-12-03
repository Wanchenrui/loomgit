use crate::repository::{selected, Repository, Result};
use serde_json::{json, Value};

const FLAGS: &[&str] = &[
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--output-indicator-new=+",
    "--output-indicator-old=-",
    "--output-indicator-context= ",
];

impl Repository {
    pub fn inspect_diff(&self, request: &Value) -> Result<Value> {
        let kind = request["kind"].as_str().ok_or("请选择要查看的差异范围。")?;
        let path = request["path"].as_str();
        let expanded = request["expanded"].as_bool().unwrap_or(false);
        if kind == "combined"
            || (matches!(kind, "worktree" | "staged")
                && (request["interactive"] == true
                    || request["ignoreWhitespace"] == true
                    || request.get("contextLines").is_some()))
        {
            return self.interactive_diff(request);
        }
        match kind {
            "commit" | "commit-files" => {
                let hash = object_id(request)?;
                let mut args = vec![
                    "show",
                    "--format=",
                    "--root",
                    "--diff-merges=first-parent",
                    "--find-renames",
                ];
                args.extend_from_slice(FLAGS);
                if kind == "commit-files" {
                    args.extend(["--raw", "--numstat", "-z", hash, "--"]);
                    return commit_files(&self.git(&args)?);
                }
                args.extend(["--patch", hash, "--"]);
                let mut paths = Vec::new();
                for name in [request["originalPath"].as_str(), path]
                    .into_iter()
                    .flatten()
                {
                    // A path in one tree can be a directory in the other.
                    paths.push(format!(":(top,literal){name}"));
                    let mut pattern = String::from(":(exclude,top,glob)");
                    for c in name.chars() {
                        if matches!(c, '[' | ']' | '*' | '?' | '\\') {
                            pattern.push('\\');
                        }
                        pattern.push(c);
                    }
                    pattern.push_str("/**");
                    paths.push(pattern);
                }
                args.extend(paths.iter().map(String::as_str));
                self.patch(&args, expanded, false)
            }
            "stash" => {
                let hash = object_id(request)?;
                if !self
                    .stashes()?
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["hash"] == hash)
                {
                    return Err("搁置记录已变化，请刷新后再查看。".into());
                }
                let mut args = vec!["stash", "show", "--patch", "--include-untracked"];
                args.extend_from_slice(FLAGS);
                args.push(hash);
                self.patch(&args, expanded, false)
            }
            "worktree" | "staged" => {
                let path = path.ok_or("请选择变更文件。")?;
                if kind == "worktree" {
                    if let Some(preview) = tracked_patch(self, path, expanded) {
                        return Ok(preview);
                    }
                }
                let state = self.state()?;
                let file = selected(&state, path)?;
                let metadata = self.interactive_diff(request).ok();
                let with_metadata = |mut value: Value| {
                    if let Some(info) = &metadata {
                        if value["text"]
                            .as_str()
                            .is_some_and(|s| s.contains('\u{fffd}'))
                            && info["binary"] == false
                        {
                            value["text"] = info["text"].clone();
                            value["truncated"] = info["truncated"].clone();
                        }
                        for key in ["encoding", "hasBom", "eol", "binary", "fileSha"] {
                            value[key] = info[key].clone();
                        }
                    }
                    value
                };
                if file["index"] == "?" {
                    if kind == "staged" {
                        return Ok(with_metadata(json!({"text":"", "truncated":false})));
                    }
                    let name = format!("./{path}");
                    let mut args = vec!["diff", "--no-index"];
                    args.extend_from_slice(FLAGS);
                    args.extend(["--", "/dev/null", &name]);
                    return self.patch(&args, expanded, true).map(with_metadata);
                }
                let mut args = vec!["--literal-pathspecs", "diff"];
                args.extend_from_slice(FLAGS);
                if kind == "staged" {
                    args.push("--cached");
                }
                args.extend(["--", path]);
                if let Some(original) = file["originalPath"].as_str() {
                    args.push(original);
                }
                self.patch(&args, expanded, false).map(with_metadata)
            }
            _ => Err("请选择要查看的差异范围。".into()),
        }
    }

    fn patch(&self, args: &[&str], expanded: bool, no_index: bool) -> Result<Value> {
        let limit = if expanded { 1_000_000 } else { 100_000 };
        // Four UTF-8 bytes cover any Unicode scalar; the public preview cap follows JS UTF-16 length.
        let (code, text, overflow) = self.run(args, None, limit * 4)?;
        if code != 0 && !(no_index && code == 1) {
            return Err(text);
        }
        Ok(preview(&text, expanded, overflow))
    }
}

// Git keeps file data in its original bytes. Diff headers and repository paths are
// UTF-8; a single commit or stash can contain source files in different encodings.
pub(crate) fn decode_patch(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    let mut text = String::with_capacity(bytes.len());
    let mut start = 0;
    let mut position = 0;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if position > start && line.starts_with(b"diff --git ") {
            decode_file(&bytes[start..position], &mut text);
            start = position;
        }
        position += line.len();
    }
    decode_file(&bytes[start..], &mut text);
    text
}

fn decode_file(bytes: &[u8], text: &mut String) {
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        text.push_str(utf8);
        return;
    }
    let mut body = false;
    let mut offset = 0;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"@@") {
            body = true;
            break;
        }
        text.push_str(&String::from_utf8_lossy(line));
        offset += line.len();
    }
    if body {
        let data = &bytes[offset..];
        let codec = loomgit_patch::encoding(data, None).unwrap_or(loomgit_patch::UTF_8);
        text.push_str(&codec.decode_without_bom_handling(data).0);
    }
}

fn preview(text: &str, expanded: bool, overflow: bool) -> Value {
    let limit = if expanded { 1_000_000 } else { 100_000 };
    let mut units = 0;
    let end = text.char_indices().find_map(|(pos, c)| {
        units += c.len_utf16();
        (units > limit).then_some(pos)
    });
    json!({"text": &text[..end.unwrap_or(text.len())], "truncated": overflow || end.is_some()})
}

fn object_id(request: &Value) -> Result<&str> {
    request["hash"]
        .as_str()
        .filter(|h| matches!(h.len(), 40 | 64) && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| "提交哈希无效。".into())
}

fn commit_files(raw: &str) -> Result<Value> {
    let mut records = raw.split_terminator('\0').peekable();
    let mut files = Vec::new();
    let mut indices = std::collections::HashMap::new();
    while records.peek().is_some_and(|s| s.starts_with(':')) {
        let header = records.next().unwrap();
        let status = header
            .rsplit(' ')
            .next()
            .and_then(|s| s.chars().next())
            .ok_or("无法解析提交状态。")?;
        let first = records.next().ok_or("提交文件列表不完整。")?;
        let mut file = json!({"status":status});
        let path = if matches!(status, 'R' | 'C') {
            file["originalPath"] = json!(first);
            records.next().ok_or("提交重命名路径不完整。")?
        } else {
            first
        };
        file["path"] = json!(path);
        indices.insert(path, files.len());
        files.push(file);
    }
    while let Some(record) = records.next() {
        if record.is_empty() {
            break;
        }
        let mut fields = record.splitn(3, '\t');
        let mut count = || -> Result<Value> {
            let v = fields.next().ok_or("无法解析提交行数。")?;
            if v == "-" {
                Ok(Value::Null)
            } else {
                Ok(json!(v.parse::<u64>().map_err(|e| e.to_string())?))
            }
        };
        let added = count()?;
        let removed = count()?;
        let mut path = fields.next().ok_or("无法解析提交文件路径。")?;
        if path.is_empty() {
            records.next().ok_or("缺少原路径。")?;
            path = records.next().ok_or("缺少目标路径。")?;
        }
        if let Some(i) = indices.get(path) {
            files[*i]["added"] = added;
            files[*i]["removed"] = removed;
        }
    }
    Ok(json!({"files":files}))
}

// Keep the stage-0 object by its immutable id. The index, attributes and worktree
// contents are checked anew for each preview, including the second read of one file.
fn tracked_patch(repo: &Repository, name: &str, expanded: bool) -> Option<Value> {
    use gix::{
        bstr::ByteSlice,
        diff::blob::{self, unified_diff::ConsumeBinaryHunk},
        index::entry::{Flags, Mode, Stage},
        worktree::stack::state::attributes::Source,
    };
    use std::{io::Read, sync::Arc};
    const MAX: u64 = 1024 * 1024;
    if name
        .bytes()
        .any(|c| c.is_ascii_control() || matches!(c, b'"' | b'\\'))
    {
        return None;
    }
    let mut previous = std::env::var_os("LOOMGIT_TRACE_DIFF").map(|_| std::time::Instant::now());
    let mut mark = |stage: &str| {
        if let Some(start) = previous.as_mut() {
            let now = std::time::Instant::now();
            eprintln!("loomgit.diff {stage} {} us", (now - *start).as_micros());
            *start = now;
        }
    };
    let (native, index) = repo.indexed().ok()?;
    mark("repository");
    let path = name.as_bytes().as_bstr();
    let entry = index.entry_by_path_and_stage(path, Stage::Unconflicted)?;
    if !matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE)
        || entry
            .flags
            .intersects(Flags::ASSUME_VALID | Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD)
    {
        return None;
    }
    mark("index");
    let location = repo.cwd.join(name);
    let file = std::fs::File::open(&location).ok()?;
    if !matches_location(&file, &location) {
        return None;
    }
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    #[cfg(unix)]
    if native.filesystem_options().ok()?.executable_bit {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o100 != 0) != (entry.mode == Mode::FILE_EXECUTABLE) {
            return None;
        }
    }
    mark("open-file");
    let mut eol_attrs = None;
    if has_attribute_files(&native, &index, name) {
        let mut attrs = native
            .attributes_only(&index, Source::WorktreeThenIdMapping)
            .ok()?;
        let mut matched = attrs.selected_attribute_matches([
            "diff",
            "filter",
            "working-tree-encoding",
            "ident",
            "text",
            "eol",
            "crlf",
        ]);
        attrs
            .at_entry(name, Some(entry.mode))
            .ok()?
            .matching_attributes(&mut matched);
        let mut selected = matched.iter_selected();
        if selected
            .by_ref()
            .take(4)
            .any(|m| !m.assignment.state.is_unspecified())
        {
            // Git handles custom diff drivers, filters, encodings and ident expansion.
            return None;
        }
        if selected.any(|m| !m.assignment.state.is_unspecified()) {
            eol_attrs = Some(attrs.detach());
        }
    }
    mark("attributes");
    let mut new = Vec::with_capacity(meta.len() as usize);
    file.take(MAX + 1).read_to_end(&mut new).ok()?;
    if new.len() > MAX as usize || new.contains(&0) {
        return None;
    }
    let eol = loomgit_patch::eol(&new);
    let bom = new.starts_with(loomgit_patch::BOM);
    mark("worktree-read");
    let cached = repo.last_blob.lock().ok()?.clone();
    let old = match cached {
        Some((id, bytes)) if id == entry.id => bytes,
        _ => {
            if native.find_header(entry.id).ok()?.size() > MAX {
                return None;
            }
            let mut blob = native.find_blob(entry.id).ok()?;
            let bytes: Arc<[u8]> = std::mem::take(&mut blob.data).into();
            *repo.last_blob.lock().ok()? = Some((entry.id, bytes.clone()));
            bytes
        }
    };
    if let Some(attrs) = eol_attrs {
        let mut pipeline = gix::filter::Pipeline::new(&native, attrs).ok()?;
        let mut clean = Vec::new();
        pipeline
            .convert_to_git(new.as_slice(), std::path::Path::new(name), &index)
            .ok()?
            .read_to_end(&mut clean)
            .ok()?;
        new = clean;
    } else if new.contains(&b'\r') && !old.contains_str(b"\r\n") {
        let config = native.config_snapshot();
        let auto = config.boolean("core.autocrlf") == Some(true)
            || config
                .string("core.autocrlf")
                .is_some_and(|v| v.eq_ignore_ascii_case(b"input"));
        if auto {
            let stats = gix::filter::plumbing::eol::Stats::from_bytes(&new);
            if stats.crlf > 0 && !stats.is_binary() {
                // A non-binary buffer has no lone CR, so each CR belongs to a CRLF pair.
                new.retain(|b| *b != b'\r');
            }
        }
    }
    if old.as_ref() == new || !old.ends_with(b"\n") || !new.ends_with(b"\n") || old.contains(&0) {
        return None;
    }
    mark("base-blob");
    let (old_text, new_text) = (
        std::str::from_utf8(&old).ok()?,
        std::str::from_utf8(&new).ok()?,
    );
    let input = blob::InternedInput::new(old_text, new_text);
    let diff = blob::diff_with_slider_heuristics(native.diff_algorithm().ok()?, &input);
    let consumer = ConsumeBinaryHunk::new(Vec::new(), "\n");
    let hunks = blob::UnifiedDiff::new(&diff, &input, consumer, Default::default())
        .consume()
        .ok()?;
    let id = gix::objs::compute_hash(native.object_hash(), gix::objs::Kind::Blob, &new).ok()?;
    let mode = if entry.mode == Mode::FILE {
        "100644"
    } else {
        "100755"
    };
    let mut text = format!(
        "diff --git a/{name} b/{name}\nindex {}..{id} {mode}\n--- a/{name}\n+++ b/{name}\n",
        entry.id
    );
    text.push_str(std::str::from_utf8(&hunks).ok()?);
    mark("compare");
    let mut value = preview(&text, expanded, false);
    value["encoding"] = json!(if bom { "UTF-8-BOM" } else { "UTF-8" });
    value["hasBom"] = json!(bom);
    value["eol"] = json!(eol);
    value["binary"] = json!(false);
    Some(value)
}

fn has_attribute_files(native: &gix::Repository, index: &gix::index::File, name: &str) -> bool {
    use gix::{attrs::Source, bstr::ByteSlice};
    use std::path::Path;
    let present = |path: &Path| path.try_exists().unwrap_or(true);
    let permissions = &native.open_options().permissions.attributes;
    for (enabled, source) in [
        (permissions.git_binary, Source::GitInstallation),
        (permissions.system, Source::System),
    ] {
        if enabled
            && source
                .storage_location(&mut gix::path::env::var)
                .is_some_and(|p| present(&p))
        {
            return true;
        }
    }
    let config = native.config_snapshot();
    let global = match config.trusted_path("core.attributesFile") {
        Some(Ok(p)) => Some(p),
        Some(Err(_)) => return true,
        None if permissions.git => Source::Git.storage_location(&mut gix::path::env::var),
        None => None,
    };
    if global.is_some_and(|p| present(&p)) || present(&native.common_dir().join("info/attributes"))
    {
        return true;
    }
    let root = native.workdir().unwrap_or(native.git_dir());
    Path::new(name).ancestors().skip(1).any(|dir| {
        let attr = dir.join(".gitattributes");
        let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(&attr));
        present(&root.join(&attr)) || index.entry_by_path(key.as_bstr()).is_some()
    })
}

#[cfg(windows)]
fn matches_location(file: &std::fs::File, expected: &std::path::Path) -> bool {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
        path::Path,
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut buf = vec![0; 260];
    loop {
        // The file owns this handle until the path check and subsequent read finish.
        let len = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if len == 0 {
            return false;
        }
        if len < buf.len() {
            let path = OsString::from_wide(&buf[..len]);
            return dunce::simplified(Path::new(&path)) == expected;
        }
        buf.resize(len + 1, 0);
    }
}

#[cfg(target_os = "linux")]
fn matches_location(file: &std::fs::File, expected: &std::path::Path) -> bool {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).is_ok_and(|p| p == expected)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn matches_location(_: &std::fs::File, expected: &std::path::Path) -> bool {
    dunce::canonicalize(expected).is_ok_and(|p| p == expected)
}
