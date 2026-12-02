use super::*;
use loomgit_patch::{lines, Patch, Row};

pub(super) struct Blob {
    pub mode: String,
    pub bytes: Vec<u8>,
}

pub(super) fn blob(repo: &Repository, rev: &str, path: &str) -> Result<Option<Blob>> {
    let raw = if rev == ":" {
        repo.git(&[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ])?
    } else {
        repo.git(&["--literal-pathspecs", "ls-tree", "-z", rev, "--", path])?
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let (meta, actual) = raw
        .trim_end_matches('\0')
        .split_once('\t')
        .ok_or("文件条目无效。")?;
    if actual != path {
        return Err("路径包含未合并条目。".into());
    }
    let m: Vec<_> = meta.split_whitespace().collect();
    if m.len() != 3 || !matches!(m[0], "100644" | "100755") {
        return Err("仅支持普通文本文件。".into());
    }
    let id = if rev == ":" { m[1] } else { m[2] };
    let id = gix::ObjectId::from_hex(id.as_bytes()).map_err(|e| e.to_string())?;
    let native = repo.native(false)?;
    let data = native.find_blob(id).map_err(|e| e.to_string())?.take_data();
    if data.contains(&0) {
        return Err("二进制文件需按整文件处理。".into());
    }
    Ok(Some(Blob {
        mode: m[0].into(),
        bytes: data,
    }))
}

pub(super) fn write_entry(
    repo: &Repository,
    index: &Path,
    path: &str,
    mode: &str,
    data: &[u8],
) -> Result<()> {
    if mode.is_empty() {
        repo.git_index(
            &[
                "--literal-pathspecs",
                "update-index",
                "--force-remove",
                "--",
                path,
            ],
            index,
        )?;
    } else {
        let id = repo
            .native(false)?
            .write_blob(data)
            .map_err(|e| e.to_string())?
            .to_string();
        repo.git_index(
            &["update-index", "--add", "--cacheinfo", mode, &id, path],
            index,
        )?;
    }
    Ok(())
}

struct File {
    path: String,
    old: Blob,
    new: Blob,
    patch: Patch,
    by_owner: BTreeMap<String, BTreeSet<usize>>,
    cumulative: BTreeSet<usize>,
}

fn owners(repo: &Repository, path: &str, len: usize) -> Result<Vec<String>> {
    let output = repo.git(&["blame", "--incremental", "HEAD", "--", path])?;
    let mut ids = vec![String::new(); len];
    for line in output.lines() {
        let mut words = line.split_ascii_whitespace();
        let Some(id) = words.next().filter(|w| oid(w)) else {
            continue;
        };
        let _ = words.next();
        let start = words
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .ok_or("blame 行号无效。")?;
        let n = words
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or("blame 行数无效。")?;
        ids.get_mut(start..start.saturating_add(n))
            .ok_or("blame 区间与 HEAD 不符。")?
            .fill(id.into());
    }
    Ok(ids)
}

// Each run maps unchanged child lines to a contiguous parent interval. Crossing
// a deletion gap is ambiguous even when blame attributes both edges to one commit.
struct Revision {
    hash: String,
    unchanged: Vec<(usize, usize, usize)>,
}

fn ancestry(
    repo: &Repository,
    path: &str,
    eligible: &BTreeSet<&str>,
    base: &str,
) -> Result<Vec<Revision>> {
    let range = if base.is_empty() {
        "HEAD".to_owned()
    } else {
        format!("{base}..HEAD")
    };
    let history = repo.git(&[
        "--literal-pathspecs",
        "log",
        "--first-parent",
        "--no-renames",
        "--format=%H%x09%P",
        &range,
        "--",
        path,
    ])?;
    let mut revisions = Vec::new();
    for line in history.lines() {
        let (hash, parent) = line.split_once('\t').ok_or("提交历史格式无效。")?;
        if !eligible.contains(hash) {
            break;
        }
        let old = if parent.is_empty() {
            None
        } else {
            blob(repo, parent, path)?
        };
        let new = blob(repo, hash, path)?;
        let diff = Patch::new(
            old.as_ref().map(|b| b.bytes.as_slice()).unwrap_or_default(),
            new.as_ref().map(|b| b.bytes.as_slice()).unwrap_or_default(),
            0,
            false,
        );
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for row in diff.rows {
            if let Row::Both(a, b) = row {
                if let Some((_, _, len)) = runs
                    .last_mut()
                    .filter(|(s, p, n)| *s + *n == b && *p + *n == a)
                {
                    *len += 1;
                } else {
                    runs.push((b, a, 1));
                }
            }
        }
        revisions.push(Revision {
            hash: hash.into(),
            unchanged: runs,
        });
    }
    Ok(revisions)
}

fn commutes(revisions: &[Revision], who: &str, mut range: std::ops::Range<usize>) -> bool {
    for rev in revisions {
        if rev.hash == who {
            return true;
        }
        let Some(&(child, parent, _)) = rev
            .unchanged
            .iter()
            .find(|(start, _, count)| *start <= range.start && range.end <= *start + count)
        else {
            return false;
        };
        range = parent + (range.start - child)..parent + (range.end - child);
    }
    false
}

fn classify(
    repo: &Repository,
    path: &str,
    eligible: &BTreeSet<&str>,
    ledger: &Value,
    base: &str,
    left: &mut Vec<Value>,
) -> Result<Option<File>> {
    let assignment = &ledger["assignments"][path];
    let locked: BTreeSet<_> = ledger["baskets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["locked"] == true)
        .map(|b| field(b, "id"))
        .collect();
    let default = field(assignment, "basket");
    let old = blob(repo, "HEAD", path)?.ok_or("新文件没有可归属的祖先行。")?;
    let new = blob(repo, ":", path)?.unwrap_or_else(|| Blob {
        mode: String::new(),
        bytes: Vec::new(),
    });
    let patch = Patch::new(&old.bytes, &new.bytes, 0, false);
    if patch.hunks.is_empty() {
        return Err("文件只有属性或模式变动。".into());
    }
    let ids = owners(repo, path, lines(&old.bytes).len())?;
    let revisions = ancestry(repo, path, eligible, base)?;
    // Basket assignments are keyed by the 3-line-context M2 diff identity.
    let mut lock_rows = BTreeSet::new();
    if let Some(hunks) = assignment["hunks"].as_object().filter(|m| !m.is_empty()) {
        let view = repo.interactive_diff(&json!({"kind":"staged","path":path,"expanded":true}))?;
        let rows = Patch::new(&old.bytes, &new.bytes, 3, false);
        let displayed = view["hunks"].as_array().ok_or("无法核对分篮子归属。")?;
        if view["truncated"] == true
            || hunks
                .keys()
                .any(|h| !displayed.iter().any(|d| d["id"] == *h))
        {
            return Err("篮子选区已变化，请先重新分配。".into());
        }
        for (r, h) in rows.hunks.iter().zip(displayed) {
            let id = hunks
                .get(field(h, "id"))
                .and_then(Value::as_str)
                .unwrap_or(default);
            if locked.contains(id) {
                lock_rows.extend(r.clone());
            }
        }
    } else if locked.contains(default) {
        return Err("此文件属于锁定篮子。".into());
    }
    let mut by_owner: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut cursor = 0;
    let mut old_line: usize = 0;
    for (i, h) in patch.hunks.iter().enumerate() {
        for row in &patch.rows[cursor..h.start] {
            if matches!(row, Row::Both(..) | Row::Old(_)) {
                old_line += 1;
            }
        }
        let n = patch.rows[h.clone()]
            .iter()
            .filter(|r| matches!(r, Row::Old(_)))
            .count();
        let range = if n == 0 {
            old_line.saturating_sub(1)..(old_line + 1).min(ids.len())
        } else {
            old_line..old_line + n
        };
        let owners: BTreeSet<_> = ids[range.clone()].iter().map(String::as_str).collect();
        let who = owners.iter().next().copied();
        let reason = if h.clone().any(|i| lock_rows.contains(&i)) {
            "选区属于锁定篮子。"
        } else if owners.len() != 1 {
            "行区间跨越多个提交，或缺少唯一相邻行。"
        } else if !eligible.contains(who.unwrap()) {
            "相邻行属于已推送提交或基准之外。"
        } else if !commutes(&revisions, who.unwrap(), range) {
            "改动区间与后续提交重叠，不能交换顺序。"
        } else if patch.rows[h.clone()]
            .iter()
            .any(|r| matches!(r, Row::Bom(_)))
        {
            "文件头变更需要人工确认。"
        } else {
            ""
        };
        if reason.is_empty() {
            by_owner
                .entry(who.unwrap().into())
                .or_default()
                .extend(h.clone());
        } else {
            left.push(json!({"path":path,"hunkIndex":i,"line":old_line+1,"reason":reason}));
        }
        old_line += n;
        cursor = h.end;
    }
    Ok((!by_owner.is_empty()).then(|| File {
        path: path.into(),
        old,
        new,
        patch,
        by_owner,
        cumulative: BTreeSet::new(),
    }))
}

pub(super) fn execute(repo: &Repository, state: &Value, p: &Value) -> Result<Value> {
    let plan = preview(
        repo,
        state,
        &json!({"base":p["base"],"tipBranch":state["currentBranch"]}),
        false,
    )?;
    let mut args = vec!["rev-list", &plan.tip];
    let boundary = format!("^{}", plan.base);
    if !plan.base.is_empty() {
        args.push(&boundary);
    }
    args.extend(["--not", "--remotes", "--"]);
    let unpushed = repo.git(&args)?;
    let eligible: BTreeSet<_> = unpushed.lines().collect();
    let ledger = repo.changelist("list", &Value::Null)?;
    let mut left = Vec::new();
    let mut files = Vec::new();
    for path in repo
        .git(&[
            "diff",
            "--cached",
            "--no-renames",
            "--name-only",
            "-z",
            "--",
        ])?
        .split_terminator('\0')
    {
        match classify(repo, path, &eligible, &ledger, &plan.base, &mut left) {
            Ok(Some(f)) => files.push(f),
            Ok(None) => {}
            Err(e) => left.push(json!({"path":path,"reason":e})),
        }
    }
    let reasons = left
        .iter()
        .map(|h| {
            format!(
                "{} {}{}",
                field(h, "path"),
                h["line"]
                    .as_u64()
                    .map(|n| format!("L{n} "))
                    .unwrap_or_default(),
                field(h, "reason")
            )
        })
        .collect::<Vec<_>>()
        .join(" / ");
    if files.is_empty() {
        return Ok(
            json!({"ok":true,"message":format!("没有可安全吸收的暂存块。{reasons}"),"details":{"remaining":left,"absorbed":[]},"snapshot":repo.snapshot()?}),
        );
    }
    let tmp = tempfile::tempdir_in(&repo.git_dir).map_err(|e| e.to_string())?;
    let index = tmp.path().join("fixup-index");
    repo.git_index(&["read-tree", &plan.tip], &index)?;
    let mut parent = plan.tip.clone();
    let mut absorbed = Vec::new();
    for step in &plan.steps {
        let mut changed = false;
        for f in &mut files {
            let Some(rows) = f.by_owner.get(&step.hash) else {
                continue;
            };
            f.cumulative.extend(rows);
            let data = f.patch.compose(
                &lines(&f.old.bytes),
                &lines(&f.new.bytes),
                &f.cumulative,
                false,
            );
            let all = f
                .patch
                .hunks
                .iter()
                .all(|r| r.clone().all(|i| f.cumulative.contains(&i)));
            let mode = if all { &f.new.mode } else { &f.old.mode };
            write_entry(repo, &index, &f.path, mode, &data)?;
            changed = true;
            absorbed.push(json!({"path":f.path,"commit":step.hash,"hunks":f.patch.hunks.iter().enumerate().filter(|(_,r)|rows.contains(&r.start)).map(|(i,_)|i).collect::<Vec<_>>()}));
        }
        if changed {
            let tree = repo.git_index(&["write-tree"], &index)?;
            parent = repo
                .git(&[
                    "commit-tree",
                    tree.trim(),
                    "-p",
                    &parent,
                    "-m",
                    &format!("fixup! {}", step.hash),
                ])?
                .trim()
                .into();
        }
    }
    let (mut s, mut record) = start(repo, state, &plan, "Smart Absorb", Vec::new())?;
    s.autosquash = true;
    save_session(repo, &s)?;
    let run = (|| {
        repo.git(&[
            "update-ref",
            "-m",
            "LoomGit Smart Absorb",
            "HEAD",
            &parent,
            &plan.tip,
        ])?;
        save_residual(repo, &mut s)?;
        launch(repo, &plan, true)
    })();
    let details = json!({"absorbed":absorbed,"remaining":left});
    let mut result = finish(repo, &s, &mut record, run, details)?;
    if result["paused"] != true {
        result["message"] = json!(format!(
            "已吸收 {} 组改动，保留 {} 项。{reasons}",
            absorbed.len(),
            left.len()
        ));
    }
    Ok(result)
}
