use crate::{
    assets::text,
    patch::{self, io, Format},
    repository::Result,
    Repository,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use gix::bstr::ByteSlice;
use loomgit_patch::{lines, Patch, Row};
use serde_json::{json, Value};

pub(crate) fn contents(bytes: &[u8]) -> Result<Value> {
    let codec = loomgit_patch::encoding(bytes, None)?;
    Ok(json!({"text":codec.decode(bytes).0,"bytes":STANDARD.encode(bytes)}))
}

impl Repository {
    pub fn revision_file(&self, p: &Value) -> Result<Value> {
        let path = text(p, "path")?;
        patch::work_path(self, path)?;
        let native = self.native(true)?;
        let bytes = match text(p, "revision")? {
            "HEAD" => io::head(&native, path)?.bytes,
            "INDEX" => io::index(&native, path)?.bytes,
            rev if rev.starts_with("trash:") => {
                let (_, oid) = self
                    .trash_entries()?
                    .into_iter()
                    .find(|(r, _)| r["path"] == path && r["id"] == rev[6..])
                    .ok_or("找不到回收站原件。")?;
                native
                    .find_blob(oid)
                    .map_err(|e| e.to_string())?
                    .take_data()
            }
            rev if crate::plan::oid(rev) => {
                let oid = gix::ObjectId::from_hex(rev.as_bytes()).map_err(|e| e.to_string())?;
                let tree = native
                    .find_commit(oid)
                    .map_err(|e| e.to_string())?
                    .tree()
                    .map_err(|e| e.to_string())?;
                io::tree_entry(&native, &tree, path)?.bytes
            }
            _ => return Err("请选择有效的文件版本。".into()),
        };
        contents(&bytes)
    }

    pub fn blame(&self, p: &Value) -> Result<Value> {
        let path = text(p, "path")?;
        let native = self.native(true)?;
        let head = io::head(&native, path)?;
        let work = patch::working(self, path, head.mode.as_deref())?;
        let format = Format::read(&native, path, &work, &head)?;
        if format.binary {
            return Err("二进制文件没有行归属。".into());
        }
        let mut normalized = Vec::new();
        for line in lines(&work.bytes) {
            normalized.extend(format.to_index(line)?);
        }
        let count = lines(&normalized).len() as u64;
        let start = p["startLine"].as_u64().unwrap_or(1);
        let end = p["endLine"].as_u64().unwrap_or(count).min(count);
        if start == 0 || (end < start && count > 0) {
            return Err("行区间无效。".into());
        }
        let mut result:Vec<_> = (start..=end).map(|line|json!({"line":line,"origLine":line,
            "author":"","authorEmail":"","authorTime":0,"summary":"未提交","commit":"","shortHash":"","uncommitted":true})).collect();
        if !head.bytes.is_empty() && !result.is_empty() {
            let mut mapping = vec![None; lines(&head.bytes).len()];
            for row in Patch::new(&head.bytes, &normalized, 0, false).rows {
                if let Row::Both(old, new) = row {
                    let line = new as u64 + 1;
                    if (start..=end).contains(&line) {
                        mapping[old] = Some(line);
                    }
                }
            }
            let tip = native.head_id().map_err(|e| e.to_string())?.detach();
            let blame = native
                .blame_file(path.as_bytes().as_bstr(), tip, Default::default())
                .map_err(|e| e.to_string())?;
            for entry in blame.entries {
                let mut metadata = None;
                for offset in 0..entry.len.get() {
                    let Some(&Some(line)) =
                        mapping.get((entry.start_in_blamed_file + offset) as usize)
                    else {
                        continue;
                    };
                    if metadata.is_none() {
                        let commit = native
                            .find_commit(entry.commit_id)
                            .map_err(|e| e.to_string())?;
                        let author = commit.author().map_err(|e| e.to_string())?;
                        let hash = commit.id.to_string();
                        metadata = Some(
                            json!({"commit":hash,"shortHash":&hash[..8],"author":author.name.to_string(),
                            "authorEmail":author.email.to_string(),"authorTime":author.time().map_err(|e|e.to_string())?.seconds,
                            "summary":commit.message().map_err(|e|e.to_string())?.summary().to_string(),"uncommitted":false}),
                        );
                    }
                    let item = &mut result[(line - start) as usize];
                    *item = metadata.clone().unwrap();
                    item["line"] = json!(line);
                    item["origLine"] = json!(entry.start_in_source_file + offset + 1);
                }
            }
        }
        Ok(json!({"lines":result}))
    }

    pub fn code_lens(&self, p: &Value) -> Result<Value> {
        let path = text(p, "path")?;
        let native = self.native(true)?;
        let head = io::head(&native, path)?;
        let work = patch::working(self, path, head.mode.as_deref())?;
        let format = Format::read(&native, path, &work, &head)?;
        let source = format.codec.decode(&work.bytes).0;
        let declarations = loomgit_patch::merge::declarations(path, &source);
        let mut lenses = Vec::new();
        let mut previous = None;
        let mut offsets = vec![None; lines(&work.bytes).len()];
        let mut normalized = Vec::new();
        for line in lines(&work.bytes) {
            normalized.extend(format.to_index(line)?);
        }
        for row in Patch::new(&head.bytes, &normalized, 0, false).rows {
            if let Row::Both(a, b) = row {
                offsets[b] = Some(a + 1);
            }
        }
        for (name, start, end) in declarations {
            let mut mapped = offsets
                .get(start - 1..end.min(offsets.len()))
                .unwrap_or_default()
                .iter()
                .flatten();
            let range = if let Some(&first) = mapped.next() {
                Some((first, mapped.last().copied().unwrap_or(first)))
            } else {
                // Fully edited one-line declarations have no equal rows. Resolve
                // by a unique declaration name, never by a reused line number.
                let old = previous.get_or_insert_with(|| {
                    let text = format.codec.decode(&head.bytes).0;
                    loomgit_patch::merge::declarations(path, &text)
                });
                let mut matches = old.iter().filter(|entry| entry.0 == name);
                match (matches.next(), matches.next()) {
                    (Some((_, first, last)), None) => Some((*first, *last)),
                    _ => None,
                }
            };
            let history = if let Some((first, last)) = range {
                self.git(&[
                    "log",
                    "--no-patch",
                    "--no-notes",
                    "--no-show-signature",
                    "--format=%H%x09%an",
                    "-L",
                    &format!("{first},{last}:{path}"),
                    "HEAD",
                ])?
            } else {
                String::new()
            };
            let (commit, author) = history
                .lines()
                .next()
                .and_then(|s| s.split_once('\t'))
                .unwrap_or_default();
            lenses.push(
                json!({"name":name,"startLine":start,"endLine":end,"count":history.lines().count(),
                "commit":commit,"author":author,"historyStart":range.map(|r| r.0),"historyEnd":range.map(|r| r.1)}),
            );
        }
        Ok(json!({"lenses":lenses}))
    }
}
