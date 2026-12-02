pub mod merge;

use chardetng::EncodingDetector;
pub use encoding_rs::{Encoding, GB18030, GBK, SHIFT_JIS, UTF_8};
use gix_imara_diff::{Algorithm, Diff, InternedInput};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, ops::Range};

pub const BOM: &[u8] = b"\xef\xbb\xbf";

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn encoding(data: &[u8], declared: Option<&str>) -> Result<&'static Encoding, String> {
    if let Some(label) = declared {
        return Encoding::for_label(label.as_bytes())
            .filter(|e| [UTF_8, GBK, GB18030, SHIFT_JIS].contains(e))
            .ok_or_else(|| format!("不支持工作树编码 {label} 的行级操作。"));
    }
    if std::str::from_utf8(data).is_ok() {
        return Ok(UTF_8);
    }
    let mut detector = EncodingDetector::new();
    detector.feed(data, true);
    let guess = detector.guess(None, false);
    if guess == SHIFT_JIS {
        return Ok(SHIFT_JIS);
    }
    if GB18030
        .decode_without_bom_handling_and_without_replacement(data)
        .is_some()
    {
        return Ok(GB18030);
    }
    if SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(data)
        .is_some()
    {
        return Ok(SHIFT_JIS);
    }
    Err("无法将文件识别为可无损显示的文本。".into())
}

pub fn eol(data: &[u8]) -> &'static str {
    let mut crlf = 0;
    let mut lf = 0;
    for line in data.split_inclusive(|b| *b == b'\n') {
        if line.ends_with(b"\r\n") {
            crlf += 1;
        } else if line.ends_with(b"\n") {
            lf += 1;
        }
    }
    match (crlf, lf) {
        (0, 0) => "none",
        (0, _) => "LF",
        (_, 0) => "CRLF",
        _ => "mixed",
    }
}

pub fn lines(data: &[u8]) -> Vec<&[u8]> {
    data.strip_prefix(BOM)
        .unwrap_or(data)
        .split_inclusive(|b| *b == b'\n')
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub enum Row {
    Both(usize, usize),
    Old(usize),
    New(usize),
    Bom(bool),
}

pub struct Patch {
    pub rows: Vec<Row>,
    pub hunks: Vec<Range<usize>>,
    same_bom: bool,
}

impl Patch {
    pub fn new(old: &[u8], new: &[u8], context: usize, ignore_space: bool) -> Self {
        let old_lines = lines(old);
        let new_lines = lines(new);
        let mut input = InternedInput::default();
        let key = |line: &&[u8]| -> Vec<u8> {
            if ignore_space {
                line.iter()
                    .copied()
                    .filter(|b| !b.is_ascii_whitespace())
                    .collect()
            } else {
                line.to_vec()
            }
        };
        input.update_before(old_lines.iter().map(key));
        input.update_after(new_lines.iter().map(key));
        let diff = Diff::compute(Algorithm::Histogram, &input);
        let mut rows = Vec::with_capacity(old_lines.len().max(new_lines.len()));
        let old_bom = old.starts_with(BOM);
        let new_bom = new.starts_with(BOM);
        if old_bom != new_bom {
            rows.push(Row::Bom(new_bom));
        }
        let (mut a, mut b) = (0, 0);
        for h in diff.hunks() {
            while a < h.before.start as usize {
                rows.push(Row::Both(a, b));
                a += 1;
                b += 1;
            }
            while a < h.before.end as usize {
                rows.push(Row::Old(a));
                a += 1;
            }
            while b < h.after.end as usize {
                rows.push(Row::New(b));
                b += 1;
            }
        }
        while a < old_lines.len() {
            rows.push(Row::Both(a, b));
            a += 1;
            b += 1;
        }
        let mut hunks: Vec<Range<usize>> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if matches!(row, Row::Both(..)) {
                continue;
            }
            let window = i.saturating_sub(context)..rows.len().min(i.saturating_add(context + 1));
            if let Some(last) = hunks.last_mut().filter(|h| window.start <= h.end) {
                last.end = window.end;
            } else {
                hunks.push(window);
            }
        }
        Self {
            rows,
            hunks,
            same_bom: old_bom && new_bom,
        }
    }

    pub fn select(
        &self,
        hunk: usize,
        offsets: Option<&[usize]>,
    ) -> Result<BTreeSet<usize>, String> {
        let range = self.hunks.get(hunk).ok_or("差异块已变化，请刷新。")?;
        let mut selected = BTreeSet::new();
        match offsets {
            None => selected.extend(
                range
                    .clone()
                    .filter(|i| !matches!(self.rows[*i], Row::Both(..))),
            ),
            Some(indices) => {
                for &offset in indices {
                    if offset >= range.len() {
                        return Err("行号已超出当前差异块。".into());
                    }
                    let index = range.start + offset;
                    if matches!(self.rows[index], Row::Both(..)) {
                        return Err("请选择有变更的行。".into());
                    }
                    selected.insert(index);
                }
            }
        }
        if selected.is_empty() {
            return Err("请选择要操作的变更行。".into());
        }
        Ok(selected)
    }

    // The caller supplies the old and new lines in the destination's representation.
    // Context always comes from the destination, even when whitespace was hidden.
    pub fn compose(
        &self,
        old: &[&[u8]],
        new: &[&[u8]],
        selected: &BTreeSet<usize>,
        reverse: bool,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        if self.same_bom {
            bytes.extend_from_slice(BOM);
        }
        for (index, row) in self.rows.iter().enumerate() {
            let take_new = selected.contains(&index) != reverse;
            match *row {
                Row::Both(a, b) => bytes.extend_from_slice(if reverse { new[b] } else { old[a] }),
                Row::Old(a) if !take_new => bytes.extend_from_slice(old[a]),
                Row::New(b) if take_new => bytes.extend_from_slice(new[b]),
                Row::Bom(added) if added == take_new => bytes.extend_from_slice(BOM),
                _ => {}
            }
        }
        bytes
    }
}
