use crate::{
    patch::{working, Entry, Format},
    recovery,
    repository::Result,
    require_checkout, trash, Repository,
};
use gix::{bstr::ByteSlice, index::entry::Stage};
use loomgit_patch::{eol, merge::magic_wand, sha256, Encoding, BOM};
use serde_json::{json, Value};
use std::fs;

struct Conflict {
    stages: [Entry; 3],
    work: Entry,
    format: Format,
    signature: String,
}

fn text(bytes: &[u8], codec: &'static Encoding) -> Option<String> {
    codec
        .decode_without_bom_handling_and_without_replacement(
            bytes.strip_prefix(BOM).unwrap_or(bytes),
        )
        .map(|s| s.into_owned())
}

fn value(entry: &Entry, format: &Format) -> Value {
    json!({"present":entry.mode.is_some(),"mode":entry.mode,
        "text":(!format.binary).then(||text(&entry.bytes,format.codec)).flatten(),"eol":eol(&entry.bytes)})
}

impl Conflict {
    fn load(repo: &Repository, path: &str) -> Result<Self> {
        let native = repo.native(true)?;
        let index = native.index().map_err(|e| e.to_string())?;
        let mut stages: [Entry; 3] = Default::default();
        for (slot, stage) in stages
            .iter_mut()
            .zip([Stage::Base, Stage::Ours, Stage::Theirs])
        {
            if let Some(entry) = index.entry_by_path_and_stage(path.as_bytes().as_bstr(), stage) {
                let mode = format!("{:o}", entry.mode.bits());
                if !matches!(mode.as_str(), "100644" | "100755") {
                    return Err(
                        "当前冲突项为符号链接或子模块，请用相应的 Git 类型操作解决。".into(),
                    );
                }
                slot.mode = Some(mode);
                slot.bytes = native
                    .find_blob(entry.id)
                    .map_err(|e| e.to_string())?
                    .take_data();
            }
        }
        let reference = stages
            .iter()
            .find(|s| s.mode.is_some())
            .ok_or("该路径当前没有未合并索引项。")?;
        let work = working(
            repo,
            path,
            stages[1].mode.as_deref().or(reference.mode.as_deref()),
        )?;
        let format = Format::read(&native, path, &work, reference)?;
        for entry in &mut stages {
            if entry.mode.is_none() || format.binary || format.custom {
                continue;
            }
            let mut rendered = Vec::new();
            for line in entry.bytes.split_inclusive(|b| *b == b'\n') {
                rendered.extend(format.to_work(line)?);
            }
            entry.bytes = rendered;
        }
        let mut signature = format!(
            "{path}\0{}\0{}\0{}",
            format.codec.name(),
            format.binary,
            format.custom
        );
        for entry in stages.iter().chain([&work]) {
            signature.push_str(&format!("\0{:?}\0{}", entry.mode, sha256(&entry.bytes)));
        }
        Ok(Self {
            stages,
            work,
            format,
            signature: sha256(signature.as_bytes()),
        })
    }

    fn candidate(&self, path: &str) -> Option<Vec<u8>> {
        if self.format.binary
            || self.format.custom
            || self.stages[1].mode.is_none()
            || self.stages[2].mode.is_none()
            || self.stages[1].mode != self.stages[2].mode
        {
            return None;
        }
        magic_wand(
            path,
            &self.stages[0].bytes,
            &self.stages[1].bytes,
            &self.stages[2].bytes,
            self.format.codec,
        )
    }

    fn partial_preview(&self, path: &str) -> Option<String> {
        if self.format.binary
            || self.format.custom
            || self.stages[1].mode.is_none()
            || self.stages[1].mode != self.stages[2].mode
        {
            return None;
        }
        let original = text(&self.work.bytes, self.format.codec)?;
        let chunks = blocks(&original);
        if chunks.len() < 2 {
            return None;
        }
        let alternative = |favor| {
            let bytes = loomgit_patch::merge::provisional(
                path,
                &self.stages[0].bytes,
                &self.stages[1].bytes,
                &self.stages[2].bytes,
                self.format.codec,
                Some(favor),
            )?;
            text(&bytes, self.format.codec)
        };
        let ours = alternative(true)?;
        let theirs = alternative(false)?;
        let (mut left, mut right) = (ours.as_str(), theirs.as_str());
        let rows: Vec<_> = original.split_inclusive('\n').collect();
        let mut out = String::new();
        let mut retained = 0;
        for chunk in &chunks {
            let (a, b) = (chunk["ours"].as_str()?, chunk["theirs"].as_str()?);
            if a.is_empty() || b.is_empty() || a == b {
                continue;
            }
            let (Some(i), Some(j)) = (left.find(a), right.find(b)) else {
                continue;
            };
            if left.rfind(a) != Some(i) || right.rfind(b) != Some(j) || left[..i] != right[..j] {
                continue;
            }
            out.push_str(&left[..i]);
            for line in
                &rows[chunk["startLine"].as_u64()? as usize..chunk["endLine"].as_u64()? as usize]
            {
                out.push_str(line);
            }
            left = &left[i + a.len()..];
            right = &right[j + b.len()..];
            retained += 1;
        }
        // Each disagreement must be entirely covered by an unmodified working marker block.
        if left != right || retained == 0 || retained == chunks.len() {
            return None;
        }
        out.push_str(left);
        Some(out)
    }

    fn current(&self, req: &Value) -> Result<()> {
        if req["fileSha"] != self.signature {
            return Err("冲突文件或索引阶段已变化，请重新核对。".into());
        }
        Ok(())
    }
}

// Git accepts a per-path conflict-marker-size and uses a fourth marker for diff3/zdiff3.
fn marker(line: &str, c: u8, size: usize) -> bool {
    let line = line.trim_end_matches(['\n', '\r']).as_bytes();
    line.len() >= size
        && line[..size].iter().all(|b| *b == c)
        && (line.len() == size || line.get(size) == Some(&b' '))
}

fn blocks(source: &str) -> Vec<Value> {
    let rows: Vec<_> = source.split_inclusive('\n').collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let start = i;
        let size = rows[i].bytes().take_while(|b| *b == b'<').count();
        i += 1;
        if size < 1 || !marker(rows[start], b'<', size) {
            continue;
        }
        let mut base = None;
        let mut split = None;
        let mut end = None;
        for (k, row) in rows.iter().enumerate().skip(i) {
            if marker(row, b'<', size) {
                break;
            }
            if marker(row, b'|', size) && split.is_none() {
                base = Some(k);
            }
            if marker(row, b'=', size) && split.is_none() {
                split = Some(k);
            }
            if marker(row, b'>', size) {
                end = Some(k);
                break;
            }
        }
        if let (Some(s), Some(e)) = (split, end) {
            spans.push(json!({"id":spans.len(),"startLine":start,"endLine":e+1,
                "ours":rows[i..base.unwrap_or(s)].concat(),"base":base.map(|k|rows[k+1..s].concat()),
                "theirs":rows[s+1..e].concat()}));
            i = e + 1;
        }
    }
    spans
}

pub(crate) fn sequence_id(repo: &Repository, op: &str) -> String {
    let names: &[&str] = match op {
        "rebase" => &[
            "rebase-merge/orig-head",
            "rebase-merge/onto",
            "rebase-merge/head-name",
            "rebase-apply/orig-head",
            "rebase-apply/onto",
        ],
        "cherry-pick" | "revert" => &[
            "sequencer/head",
            "sequencer/abort-safety",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
        ],
        "am" => &["rebase-apply/orig-head", "rebase-apply/last"],
        _ => &["ORIG_HEAD", "MERGE_HEAD"],
    };
    let mut bytes = op.as_bytes().to_vec();
    for name in names {
        let path = repo.git_dir.join(name);
        if let Ok(data) = fs::read(&path) {
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(&data);
            if let Ok(created) = fs::metadata(path).and_then(|m| m.created()) {
                bytes.extend_from_slice(format!("{created:?}").as_bytes());
            }
        }
    }
    sha256(&bytes)
}

fn sequence(repo: &Repository, op: Option<&str>) -> Value {
    let Some(op) = op else {
        return Value::Null;
    };
    let number = |name: &str| {
        fs::read_to_string(repo.git_dir.join(name))
            .ok()?
            .trim()
            .parse::<usize>()
            .ok()
    };
    let mut step = number("rebase-merge/msgnum")
        .or_else(|| number("rebase-apply/next"))
        .unwrap_or(1);
    let mut total = number("rebase-merge/end")
        .or_else(|| number("rebase-apply/last"))
        .unwrap_or(1);
    if let Ok(todo) = fs::read_to_string(repo.git_dir.join("sequencer/todo")) {
        let remaining = todo
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .count();
        // Native cherry-pick/revert does not retain completed todo entries. The HEAD reflog
        // since sequencer/head supplies the number completed in this exact run.
        if let Ok(original) = fs::read_to_string(repo.git_dir.join("sequencer/head")) {
            if let Ok(count) = repo.git(&[
                "rev-list",
                "--first-parent",
                "--count",
                &format!("{}..HEAD", original.trim()),
            ]) {
                let done = count.trim().parse::<usize>().unwrap_or(0);
                step = done + 1;
                total = done + remaining.max(1);
            }
        }
    }
    json!({"operation":op,"step":step,"total":total,"id":sequence_id(repo,op),"canSkip":op!="merge"})
}

fn edited(source: &[u8], result: &str, codec: &'static Encoding) -> Result<Vec<u8>> {
    let original = text(source, codec).ok_or("无法无损解码当前文件。")?;
    let mut bytes = Vec::new();
    if source.starts_with(BOM) {
        bytes.extend_from_slice(BOM);
    }
    // Textarea normalizes CRLF. Diff the displayed lines and preserve the original raw
    // slice and line ending for every untouched line, including mixed-EOL legacy files.
    let normalized = original.replace("\r\n", "\n");
    let result = result.replace("\r\n", "\n");
    let old = loomgit_patch::lines(source);
    let new = loomgit_patch::lines(result.as_bytes());
    let patch = loomgit_patch::Patch::new(normalized.as_bytes(), result.as_bytes(), 0, false);
    let crlf = eol(source) == "CRLF";
    for row in patch.rows {
        match row {
            loomgit_patch::Row::Both(i, _) => bytes.extend_from_slice(old[i]),
            loomgit_patch::Row::New(i) => {
                let row = std::str::from_utf8(new[i]).map_err(|e| e.to_string())?;
                let (encoded, _, error) = codec.encode(row.trim_end_matches('\n'));
                if error {
                    return Err(format!("结果包含 {} 无法表示的字符。", codec.name()));
                }
                bytes.extend_from_slice(&encoded);
                if row.ends_with('\n') {
                    bytes.extend_from_slice(if crlf { b"\r\n" } else { b"\n" });
                }
            }
            _ => {}
        }
    }
    Ok(bytes)
}

impl Repository {
    pub fn merge_inspect(&self, req: &Value) -> Result<Value> {
        let state = self.state()?;
        let seq = sequence(self, state["operationInProgress"].as_str());
        let rerere = self
            .native(false)?
            .config_snapshot()
            .boolean("rerere.enabled")
            .unwrap_or_else(|| self.common_dir.join("rr-cache").exists());
        let Some(path) = req["path"].as_str() else {
            return Ok(json!({"sequencer":seq,"rerere":rerere}));
        };
        let file = Conflict::load(self, path)?;
        let view = value(&file.work, &file.format);
        let chunks = view["text"].as_str().map(blocks).unwrap_or_default();
        Ok(
            json!({"path":path,"base":value(&file.stages[0],&file.format),"ours":value(&file.stages[1],&file.format),
            "theirs":value(&file.stages[2],&file.format),"work":view,"blocks":chunks,"fileSha":file.signature,
            "encoding":file.format.codec.name(),"editable":!file.format.binary&&!file.format.custom,"sequencer":seq,"rerere":rerere}),
        )
    }

    pub fn merge_magic_wand(&self, req: &Value) -> Result<Value> {
        let path = req["path"].as_str().ok_or("请选择冲突文件。")?;
        let file = Conflict::load(self, path)?;
        if req["fileSha"].is_string() {
            file.current(req)?;
        }
        let candidate = file.candidate(path);
        let result = candidate
            .as_ref()
            .and_then(|bytes| text(bytes, file.format.codec));
        let partial = if result.is_none() {
            file.partial_preview(path)
        } else {
            None
        };
        Ok(
            json!({"resolved":result.is_some(),"partial":partial.is_some(),"text":result.as_ref().or(partial.as_ref()),"fileSha":file.signature,
            "message":if candidate.is_some() {"结果已通过语法解析。"} else if partial.is_some() {"已合并独立修改，请确认保留的冲突块。"} else {"包含重叠修改，或无法验证语法。请逐块确认。"}}),
        )
    }

    pub fn merge_resolve(&self, req: &Value) -> Result<Value> {
        self.with_write(|| {
            let state = self.state()?;
            require_checkout(&state, req.get("expected"))?;
            let path = req["path"].as_str().ok_or("请选择冲突文件。")?;
            let file = Conflict::load(self, path)?;
            file.current(req)?;
            let choice = req["choice"].as_str().unwrap_or("edited");
            let rerere = req["rerere"].as_bool().unwrap_or(false) || choice == "reuse";
            if choice == "working"
                && text(&file.work.bytes, file.format.codec).is_some_and(|s| !blocks(&s).is_empty())
            {
                return Err("工作区仍含冲突标记，请逐块确认。".into());
            }
            let mode = file
                .work
                .mode
                .as_deref()
                .or(file.stages[1].mode.as_deref())
                .or(file.stages[2].mode.as_deref())
                .unwrap_or("100644");
            let candidate;
            let selection = match choice {
                "base" | "ours" | "theirs" => {
                    let entry = &file.stages[match choice {
                        "base" => 0,
                        "ours" => 1,
                        _ => 2,
                    }];
                    if file.format.custom {
                        return Err("该文件使用自定义过滤器，请用 Git 工作树版本完成合并。".into());
                    }
                    entry.mode.as_deref().map(|m| (m, entry.bytes.as_slice()))
                }
                "delete" => None,
                "working" | "reuse" => file
                    .work
                    .mode
                    .as_deref()
                    .map(|m| (m, file.work.bytes.as_slice())),
                "magic" => {
                    candidate = file.candidate(path).ok_or("无法自动合并当前版本。")?;
                    Some((mode, candidate.as_slice()))
                }
                "edited" if !file.format.binary && !file.format.custom => {
                    let input = req["text"].as_str().ok_or("缺少编辑结果。")?;
                    if !blocks(input).is_empty() {
                        return Err("结果仍含未解决的冲突块。".into());
                    }
                    candidate = edited(&file.work.bytes, input, file.format.codec)?;
                    Some((mode, candidate.as_slice()))
                }
                _ => return Err("当前文件不支持所选解决方式。".into()),
            };
            self.trash_save(
                path,
                &file.work.bytes,
                file.work.mode.as_deref(),
                file.format.codec.name(),
            )?;
            // Rerere records the unmodified conflict preimage before the edited postimage.
            // Autoupdate is disabled so only the reviewed path is staged.
            if rerere {
                // Native rerere considers every unmerged file in the worktree.
                // Preserve the preimages of those sibling paths before invoking it.
                for f in state["files"].as_array().into_iter().flatten() {
                    let xy = format!(
                        "{}{}",
                        f["index"].as_str().unwrap_or(""),
                        f["workingDir"].as_str().unwrap_or("")
                    );
                    if matches!(xy.as_str(), "UU" | "AA" | "AU" | "UA" | "UD" | "DU" | "DD") {
                        let other = f["path"].as_str().ok_or("冲突路径无效。")?;
                        if other != path {
                            let peer = Conflict::load(self, other)?;
                            self.trash_save(
                                other,
                                &peer.work.bytes,
                                peer.work.mode.as_deref(),
                                peer.format.codec.name(),
                            )?;
                        }
                    }
                }
                self.git(&[
                    "-c",
                    "rerere.enabled=true",
                    "-c",
                    "rerere.autoupdate=false",
                    "rerere",
                ])?;
                if choice == "reuse" {
                    return self.snapshot();
                }
            }
            let before = working(self, path, file.work.mode.as_deref())?;
            if !rerere && (before.mode != file.work.mode || before.bytes != file.work.bytes) {
                return Err("冲突文件已变化。".into());
            }
            let previous = before.mode.as_deref().map(|m| (m, before.bytes.as_slice()));
            trash::replace(self, path, previous, selection)?;
            if rerere {
                self.git(&[
                    "-c",
                    "rerere.enabled=true",
                    "-c",
                    "rerere.autoupdate=false",
                    "rerere",
                ])?;
            }
            if let Err(err) = self.git(&["--literal-pathspecs", "add", "-A", "--", path]) {
                trash::replace(self, path, selection, previous)?;
                return Err(err);
            }
            self.snapshot()
        })
    }

    pub fn sequencer(&self, action: &str, req: &Value) -> Result<Value> {
        self.with_write(|| {
            let state=self.state()?;
            require_checkout(&state,req.get("expected"))?;
            let op=state["operationInProgress"].as_str().ok_or("没有进行中的序列操作。")?;
            let id=sequence_id(self,op);
            if req.get("sequenceId").is_some_and(|reviewed|reviewed!=&id) { return Err("序列器已变化，请刷新。".into()); }
            if !matches!(action,"continue"|"skip"|"abort") || (op=="merge" && action=="skip") {
                return Err("该操作不支持此序列命令。".into());
            }
            if op=="rebase" {
                if let Some(result)=crate::rebase::sequencer(self,action) { return result; }
            }
            let records=recovery::list_records(self)?;
            let mut record=records.as_array().into_iter().flatten().find(|r|r["sequencerId"]==id && r["status"]=="failed" && r["backupRef"].is_string()).cloned();
            if action=="abort" {
                if let Some(rec)=record {
                    let recovered=recovery::rollback_record(self,rec,req.get("expected"))?;
                    return Ok(json!({"ok":true,"message":recovered["summary"],"snapshot":self.snapshot()?,"recovery":recovered}));
                }
            }
            let flag=format!("--{action}");
            let config=if req["rerere"].as_bool().unwrap_or(false) { "rerere.enabled=true" } else { "rerere.enabled=false" };
            let result=self.git(&["-c",config,op,&flag]);
            if let Some(rec)=record.as_mut() {
                let after=self.state()?;
                if result.is_ok() && after["operationInProgress"].is_null() {
                    if let Some(r)=rec["stashRef"].as_str().filter(|_| rec["stashRestored"]!=true) {
                        recovery::restore(self,r)?;
                        rec["stashRestored"]=json!(true);
                    }
                    rec["status"]=json!("ready");
                }
                recovery::outcome(self,rec,&after)?;
                recovery::save(self,rec)?;
            }
            result?;
            Ok(json!({"ok":true,"message":"序列操作已执行。","snapshot":self.snapshot()?}))
        })
    }
}
