mod bytes;
pub(crate) mod io;
use crate::repository::{require_checkout, selected, Repository, Result};
pub(crate) use bytes::{oid as raw_oid, raw_gitdir};
pub(crate) use io::{work_path, working, Entry, Format};
use loomgit_patch::{eol, lines, sha256, Encoding, Patch, Row, BOM, UTF_8};
use serde_json::{json, Value};
use std::collections::BTreeSet;

struct FilePatch {
    old: Entry,
    new: Entry,
    work: Entry,
    format: Format,
    diff: Patch,
    file_sha: String,
    staged: bool,
}

impl FilePatch {
    fn load(
        repo: &Repository,
        path: &str,
        source: &str,
        context: usize,
        ignore: bool,
    ) -> Result<Self> {
        let native = repo.native(false)?;
        let index = io::index(&native, path)?;
        let work = io::working(repo, path, index.mode.as_deref())?;
        let format = Format::read(&native, path, &work, &index)?;
        let staged = source == "index";
        let old = if source == "unstaged" {
            None
        } else {
            Some(io::head(&native, path)?)
        };
        let mut clean = Vec::new();
        if !staged && !format.binary && !format.custom {
            if work.bytes.starts_with(BOM) {
                clean.extend_from_slice(BOM);
            }
            for line in lines(&work.bytes) {
                clean.extend_from_slice(&format.to_index(line)?);
            }
        }
        let (old, new) = match (source, old) {
            ("index", Some(head)) => (head, index),
            ("worktree", Some(head)) => (
                head,
                Entry {
                    bytes: clean,
                    mode: work.mode.clone(),
                },
            ),
            ("unstaged", None) => (
                index,
                Entry {
                    bytes: clean,
                    mode: work.mode.clone(),
                },
            ),
            _ => return Err("差异范围无效。".into()),
        };
        let diff = if format.binary || format.custom {
            Patch::new(&[], &[], 0, false)
        } else {
            Patch::new(&old.bytes, &new.bytes, context, ignore)
        };
        // Bind the preview to both sides, their modes and the displayed context.
        let signature = format!(
            "{source}/{context}/{ignore}/{:?}/{:?}/{}/{}/{}/{}",
            old.mode,
            new.mode,
            sha256(&old.bytes),
            sha256(&new.bytes),
            sha256(&work.bytes),
            format.codec.name()
        );
        Ok(Self {
            old,
            new,
            work,
            format,
            diff,
            file_sha: sha256(signature.as_bytes()),
            staged,
        })
    }

    fn label(&self) -> &str {
        if self.format.binary {
            "binary"
        } else if self.format.codec == UTF_8 && self.work.bytes.starts_with(BOM) {
            "UTF-8-BOM"
        } else {
            self.format.codec.name()
        }
    }

    fn preview(&self, path: &str, expanded: bool) -> Value {
        let mut hunks = Vec::new();
        let mut text = String::new();
        let mut truncated = false;
        let old = lines(&self.old.bytes);
        let new = lines(&self.new.bytes);
        let codec = if self.format.declared {
            UTF_8
        } else {
            self.format.codec
        };
        if self.format.binary {
            text = format!("Binary files a/{path} and b/{path} differ\n");
        }
        if self.format.custom {
            text = "此文件使用自定义 Git 转换，请按整文件操作。".into();
        }
        if !self.diff.hunks.is_empty() {
            text = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
        }
        let limit = if expanded { 1_000_000 } else { 100_000 };
        let (mut old_count, mut new_count, mut pos) = (0, 0, 0);
        for range in &self.diff.hunks {
            while pos < range.start {
                count(self.diff.rows[pos], &mut old_count, &mut new_count);
                pos += 1;
            }
            let (old_base, new_base) = (old_count, new_count);
            let mut body = String::new();
            let mut identity = Vec::new();
            let mut rows = Vec::new();
            for (index, &row) in self.diff.rows[range.clone()].iter().enumerate() {
                count(row, &mut old_count, &mut new_count);
                let (kind, prefix, bytes, a, b) = match row {
                    Row::Both(a, b) => ("context", ' ', new[b], Some(a + 1), Some(b + 1)),
                    Row::Old(a) => ("delete", '-', old[a], Some(a + 1), None),
                    Row::New(b) => ("add", '+', new[b], None, Some(b + 1)),
                    Row::Bom(added) => (
                        if added { "add" } else { "delete" },
                        if added { '+' } else { '-' },
                        &b"[UTF-8 BOM]"[..],
                        None,
                        None,
                    ),
                };
                identity.push(prefix as u8);
                identity.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
                identity.extend_from_slice(bytes);
                let bytes = bytes
                    .strip_suffix(b"\r\n")
                    .or_else(|| bytes.strip_suffix(b"\n"))
                    .unwrap_or(bytes);
                let display = codec.decode_without_bom_handling(bytes).0;
                body.push(prefix);
                body.push_str(&display);
                body.push('\n');
                rows.push(
                    json!({"kind":kind,"lineIndex":index,"text":display,"oldLine":a,"newLine":b}),
                );
                if body.len() + text.len() > limit {
                    truncated = true;
                    break;
                }
            }
            if truncated {
                break;
            }
            pos = range.end;
            let old_len = old_count - old_base;
            let new_len = new_count - new_base;
            let header = format!(
                "@@ -{},{old_len} +{},{new_len} @@",
                old_base + usize::from(old_len > 0),
                new_base + usize::from(new_len > 0)
            );
            text.push_str(&header);
            text.push('\n');
            text.push_str(&body);
            hunks.push(json!({"header":header,"id":sha256(&identity),"lines":rows}));
        }
        let data = if self.work.mode.is_some() {
            &self.work.bytes
        } else {
            &self.old.bytes
        };
        json!({"text":text,"truncated":truncated,"encoding":self.label(),"hasBom":data.starts_with(BOM),
            "eol":eol(data),"hasFinalNewline":data.ends_with(b"\n"),"binary":self.format.binary,"fileSha":self.file_sha,"hunks":hunks})
    }

    fn match_patch(&self, path: &str, patch: &str) -> Result<BTreeSet<usize>> {
        // Interpret unified text as a selection of already observed bytes. The RPC never
        // manufactures file bytes from a displayed (possibly legacy-encoded) string.
        let view = self.preview(path, true);
        let hunks = view["hunks"].as_array().ok_or("差异无法映射。")?;
        let mut selected = BTreeSet::new();
        let mut current = None;
        let mut position = 0;
        for line in patch.split_terminator('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.starts_with("@@ ") {
                let header = line
                    .split_once(" @@")
                    .map(|(h, _)| format!("{h} @@"))
                    .ok_or("补丁块头无效。")?;
                current = Some(
                    hunks
                        .iter()
                        .position(|h| h["header"] == header)
                        .ok_or("补丁与当前差异块不符，请刷新。")?,
                );
                position = 0;
                continue;
            }
            if line.starts_with("\\ No newline at end of file") {
                continue;
            }
            let Some(h) = current else {
                if let Some(name) = line
                    .strip_prefix("--- ")
                    .or_else(|| line.strip_prefix("+++ "))
                {
                    if name != "/dev/null"
                        && name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")) != Some(path)
                    {
                        return Err("补丁包含其他文件路径。".into());
                    }
                } else if !line.starts_with("diff --git ")
                    && !line.starts_with("index ")
                    && !line.is_empty()
                {
                    return Err("补丁头无效。".into());
                }
                continue;
            };
            let (kind, body) = match line.as_bytes().first() {
                Some(b' ') => ("context", &line[1..]),
                Some(b'+') => ("add", &line[1..]),
                Some(b'-') => ("delete", &line[1..]),
                _ => return Err("补丁行无效。".into()),
            };
            let rows = hunks[h]["lines"].as_array().ok_or("补丁预览无效。")?;
            let offset = rows[position..]
                .iter()
                .position(|r| r["kind"] == kind && r["text"] == body)
                .ok_or("所选补丁行与当前文件不符。")?
                + position;
            if kind != "context" {
                selected.insert(self.diff.hunks[h].start + offset);
            }
            position = offset + 1;
        }
        if selected.is_empty() {
            return Err("补丁未包含可应用的变更行。".into());
        }
        Ok(selected)
    }

    fn result(&self, selected: &BTreeSet<usize>, reverse: bool, to_work: bool) -> Result<Entry> {
        if self.format.binary || self.format.custom {
            return Err("此文件仅支持整文件操作。".into());
        }
        let mut old_lines = lines(&self.old.bytes);
        let encoded;
        if to_work {
            // Convert only selected removed lines. Unselected worktree and context rows are borrowed verbatim.
            encoded = self
                .diff
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| match r {
                    Row::Old(a) if selected.contains(&i) => {
                        Some(self.format.to_work(old_lines[*a]).map(|v| (*a, v)))
                    }
                    _ => None,
                })
                .collect::<Result<Vec<_>>>()?;
            for (i, bytes) in &encoded {
                old_lines[*i] = bytes;
            }
        }
        let new = lines(if to_work {
            &self.work.bytes
        } else {
            &self.new.bytes
        });
        let bytes = self.diff.compose(&old_lines, &new, selected, reverse);
        let (base, other) = if reverse {
            (&self.new, &self.old)
        } else {
            (&self.old, &self.new)
        };
        let all = self
            .diff
            .rows
            .iter()
            .enumerate()
            .all(|(i, row)| matches!(row, Row::Both(..)) || selected.contains(&i));
        let mode = if all {
            other.mode.clone()
        } else {
            base.mode.clone().or_else(|| other.mode.clone())
        };
        Ok(Entry { mode, bytes })
    }
}

fn count(row: Row, old: &mut usize, new: &mut usize) {
    if matches!(row, Row::Both(..) | Row::Old(_)) {
        *old += 1;
    }
    if matches!(row, Row::Both(..) | Row::New(_)) {
        *new += 1;
    }
}

fn options(req: &Value) -> Result<(usize, bool)> {
    let context = req["contextLines"].as_u64().unwrap_or(3);
    if context > 100_000 {
        return Err("差异上下文过大。".into());
    }
    Ok((
        context as usize,
        req["ignoreWhitespace"].as_bool().unwrap_or(false),
    ))
}

impl Repository {
    pub fn structured_diff_bytes(
        &self,
        request: &Value,
        kind: &str,
        path: &str,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let native = self.native(false)?;
        if kind == "commit" {
            let hash = request["hash"].as_str().ok_or("提交哈希无效。")?;
            let id = gix::ObjectId::from_hex(hash.as_bytes()).map_err(|e| e.to_string())?;
            let commit = native.find_commit(id).map_err(|e| e.to_string())?;
            let tree = commit.tree().map_err(|e| e.to_string())?;
            let after = io::tree_entry(&native, &tree, path)?;
            let before = match commit.parent_ids().next() {
                Some(parent) => {
                    let parent = native
                        .find_commit(parent.detach())
                        .map_err(|e| e.to_string())?;
                    let tree = parent.tree().map_err(|e| e.to_string())?;
                    let name = request["originalPath"].as_str().unwrap_or(path);
                    io::tree_entry(&native, &tree, name)?.bytes
                }
                None => Vec::new(),
            };
            return Ok((before, after.bytes));
        }
        let index = io::index(&native, path)?;
        match kind {
            "staged" => Ok((io::head(&native, path)?.bytes, index.bytes)),
            "combined" | "worktree" => {
                let work = io::working(self, path, index.mode.as_deref())?;
                let before = if kind == "combined" {
                    io::head(&native, path)?
                } else {
                    index
                };
                Ok((before.bytes, work.bytes))
            }
            _ => Err("不支持此语义差异范围。".into()),
        }
    }

    pub(crate) fn interactive_diff(&self, req: &Value) -> Result<Value> {
        let (context, ignore) = options(req)?;
        let path = req["path"].as_str().ok_or("请选择文件。")?;
        let source = match req["kind"].as_str() {
            Some("staged") => "index",
            Some("combined") => "worktree",
            _ => "unstaged",
        };
        let diff = FilePatch::load(self, path, source, context, ignore)?;
        Ok(diff.preview(path, req["expanded"] == true))
    }

    fn store_entry(&self, entry: Entry) -> Result<Option<(String, String)>> {
        match entry.mode {
            None => Ok(None),
            Some(mode) => {
                let native = self.native(false)?;
                let id = native
                    .write_blob(&entry.bytes)
                    .map_err(|e| e.to_string())?
                    .to_string();
                Ok(Some((mode, id)))
            }
        }
    }

    /// Build a candidate index entry for an isolated changelist transaction without editing the real index.
    pub fn selected_entry_from(
        &self,
        path: &str,
        head_to: &str,
        hunks: &[usize],
        exclude: bool,
        expected_file_sha: &str,
    ) -> Result<Option<(String, String)>> {
        let file = FilePatch::load(self, path, head_to, 3, false)?;
        if file.file_sha != expected_file_sha {
            return Err("分篮子期间文件或索引已变化，请刷新后再试。".into());
        }
        let mut selected = BTreeSet::new();
        for &index in hunks {
            selected.extend(file.diff.select(index, None)?);
        }
        if exclude {
            selected = (0..file.diff.rows.len())
                .filter(|i| !selected.contains(i))
                .collect();
        }
        self.store_entry(file.result(&selected, false, false)?)
    }

    /// Apply an inline review to the exact reviewed worktree image. Git owns the
    /// final byte replacement so protected files use the same path as discard.
    pub fn apply_review_suggestion(
        &self,
        path: &str,
        sha: &str,
        start: usize,
        end: usize,
        suggestion: &str,
    ) -> Result<Value> {
        if self.git(&["rev-parse", "--verify", "HEAD"])?.trim() != sha {
            return Err("检出的提交与评审位置不一致。".into());
        }
        let file = FilePatch::load(self, path, "worktree", 0, false)?;
        if file.format.binary
            || file.format.custom
            || file.old.mode.is_none()
            || file.old.bytes != file.new.bytes
        {
            return Err("评审文件在本地已变化或使用自定义转换。".into());
        }
        let mode = file.work.mode.as_deref().ok_or("评审文件不存在。")?;
        let rows = lines(&file.work.bytes);
        if start == 0 || end < start || end > rows.len() || suggestion.contains('\0') {
            return Err("建议代码范围无效。".into());
        }
        let line_end = |row: &[u8]| {
            if row.ends_with(b"\r\n") {
                "\r\n"
            } else if row.ends_with(b"\n") {
                "\n"
            } else {
                ""
            }
        };
        let separator = rows[start - 1..end]
            .iter()
            .map(|row| line_end(row))
            .find(|s| !s.is_empty())
            .or_else(|| {
                rows.iter()
                    .rev()
                    .map(|row| line_end(row))
                    .find(|s| !s.is_empty())
            })
            .unwrap_or("\n");
        let mut output = Vec::with_capacity(file.work.bytes.len());
        if file.work.bytes.starts_with(BOM) {
            output.extend_from_slice(BOM);
        }
        for row in &rows[..start - 1] {
            output.extend_from_slice(row);
        }
        if !suggestion.is_empty() {
            let replacement = suggestion.replace("\r\n", "\n").replace('\n', separator);
            let (bytes, _, invalid) = file.format.codec.encode(&replacement);
            if invalid {
                return Err("建议包含当前文件编码不能表示的字符。".into());
            }
            output.extend_from_slice(&bytes);
            output.extend_from_slice(line_end(rows[end - 1]).as_bytes());
        }
        for row in &rows[end..] {
            output.extend_from_slice(row);
        }
        self.trash_save(path, &file.work.bytes, Some(mode), file.label())?;
        crate::trash::replace(
            self,
            path,
            Some((mode, &file.work.bytes)),
            Some((mode, &output)),
        )?;
        Ok(json!({"path":path,"encoding":file.label(),"sha256":sha256(&output)}))
    }

    pub fn apply_patch(&self, req: &Value) -> Result<Value> {
        let path = req["path"].as_str().ok_or("请选择文件。")?;
        let scope = req["scope"].as_str().ok_or("请选择补丁操作。")?;
        if !matches!(scope, "stage" | "unstage" | "discard") {
            return Err("未知补丁操作。".into());
        }
        self.with_write(|| {
            let state = self.state()?;
            require_checkout(&state, req.get("expected"))?;
            if state["hasConflicts"] == true || !state["operationInProgress"].is_null() {
                return Err("请先完成仓库正在进行的合并或序列操作。".into());
            }
            selected(&state, path)?;
            let (context, ignore) = options(req)?;
            let file = FilePatch::load(
                self,
                path,
                if scope == "unstage" {
                    "index"
                } else {
                    "unstaged"
                },
                context,
                ignore,
            )?;
            if req["expectedFileSha"]
                .as_str()
                .is_some_and(|s| s != file.file_sha)
            {
                return Err("文件或索引已变化，请刷新差异后重选。".into());
            }
            let whole = req["selection"].is_null() && req["patch"].is_null();
            let selected = if !req["patch"].is_null() {
                let text = req["patch"]
                    .as_str()
                    .or_else(|| req["patch"]["text"].as_str())
                    .ok_or("patch 需要统一差异文本。")?;
                file.match_patch(path, text)?
            } else if whole {
                (0..file.diff.rows.len()).collect()
            } else {
                let h = req["selection"]["hunkIndex"]
                    .as_u64()
                    .ok_or("请选择差异块。")? as usize;
                let offsets = req["selection"]
                    .get("lineIndices")
                    .map(|v| {
                        v.as_array()
                            .ok_or("lineIndices 需要数组。")?
                            .iter()
                            .map(|i| i.as_u64().map(|i| i as usize).ok_or("行号无效。".into()))
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()?;
                file.diff.select(h, offsets.as_deref())?
            };
            if scope == "discard" {
                let entry = if whole && (file.format.binary || file.format.custom) {
                    if file.old.mode.is_some() {
                        self.trash_save(
                            path,
                            &file.work.bytes,
                            file.work.mode.as_deref(),
                            file.label(),
                        )?;
                        self.git(&["--literal-pathspecs", "restore", "--worktree", "--", path])?;
                        return self.snapshot();
                    }
                    Entry {
                        bytes: file.old.bytes.clone(),
                        mode: file.old.mode.clone(),
                    }
                } else {
                    file.result(&selected, true, true)?
                };
                self.trash_save(
                    path,
                    &file.work.bytes,
                    file.work.mode.as_deref(),
                    file.label(),
                )?;
                crate::trash::replace(
                    self,
                    path,
                    file.work
                        .mode
                        .as_deref()
                        .map(|m| (m, file.work.bytes.as_slice())),
                    entry.mode.as_deref().map(|m| (m, entry.bytes.as_slice())),
                )?;
            } else {
                let entry = self.store_entry(file.result(&selected, file.staged, false)?)?;
                match entry {
                    Some((mode, oid)) => {
                        self.git(&["update-index", "--add", "--cacheinfo", &mode, &oid, path])?
                    }
                    None => self.git(&[
                        "--literal-pathspecs",
                        "update-index",
                        "--force-remove",
                        "--",
                        path,
                    ])?,
                };
            }
            self.snapshot()
        })
    }
}
