use super::*;
use std::io;

fn todo(s: &Session, original: &str) -> Result<String> {
    let mut anchors: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut current = "";
    let mut seen = BTreeSet::new();
    for line in original
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("pick") => {
                let prefix = fields.next().ok_or("缺少 Git 提交编号。")?;
                let step = s
                    .steps
                    .iter()
                    .find(|s| s.hash.starts_with(prefix))
                    .ok_or("交互序列与已预览的提交不符。")?;
                current = &step.hash;
                seen.insert(current);
            }
            Some("update-ref") => {
                let name = fields
                    .next()
                    .filter(|r| r.starts_with("refs/heads/"))
                    .ok_or("无效分支引用。")?;
                if current.is_empty() {
                    return Err("分支引用缺少锚点。".into());
                }
                anchors.entry(current).or_default().push(name);
            }
            Some("noop") => {}
            _ => return Err("Git 序列包含未预览的动作。".into()),
        }
    }
    if seen.len() != s.steps.len() {
        return Err("Git 提交序列已变化。".into());
    }
    let mut out = String::new();
    let mut pending = Vec::new();
    for step in &s.steps {
        if !matches!(step.action.as_str(), "squash" | "fixup" | "drop") {
            for name in pending.drain(..) {
                out.push_str(&format!("update-ref {name}\n"));
            }
        }
        out.push_str(&format!("{} {}\n", step.action, step.hash));
        if let Some(names) = anchors.get(step.hash.as_str()) {
            pending.extend(names.iter().copied());
        }
    }
    for name in pending {
        out.push_str(&format!("update-ref {name}\n"));
    }
    Ok(out)
}

fn run(mode: &str, path: &Path) -> Result<()> {
    let sp = std::env::var_os("LOOMGIT_REBASE_STATE").ok_or("缺少已审阅的变基状态。")?;
    let s: Session = serde_json::from_slice(&fs::read(&sp).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let target = dunce::canonicalize(path).map_err(|e| e.to_string())?;
    let seq = s.git_dir.join("rebase-merge");
    let expected = if mode == "--sequence-editor" {
        seq.join("git-rebase-todo")
    } else {
        s.git_dir.join("COMMIT_EDITMSG")
    };
    if target != dunce::canonicalize(expected).map_err(|e| e.to_string())? {
        return Err("Git 编辑器路径与当前变基现场不符。".into());
    }
    if mode == "--sequence-editor" {
        if !s.autosquash {
            let original = fs::read_to_string(&target).map_err(|e| e.to_string())?;
            fs::write(&target, todo(&s, &original)?).map_err(|e| e.to_string())?;
        }
    } else {
        let done = fs::read_to_string(seq.join("done")).map_err(|e| e.to_string())?;
        if let Some(line) = done.lines().rev().find(|line| !line.trim().is_empty()) {
            let mut fields = line.split_whitespace();
            if fields.next() == Some("reword") {
                let hash = fields.next().ok_or("缺少改写目标。")?;
                let step = s
                    .steps
                    .iter()
                    .find(|s| s.hash.starts_with(hash))
                    .ok_or("未知的提交说明目标。")?;
                fs::write(target, format!("{}\n", step.message)).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

pub fn editor_entry() -> Option<io::Result<()>> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    let mode = mode.to_str()?;
    if !matches!(mode, "--sequence-editor" | "--commit-editor") {
        return None;
    }
    let path = args.next();
    Some(match (path, args.next()) {
        (Some(path), None) => run(mode, Path::new(&path)).map_err(io::Error::other),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Git 编辑器需要一个文件路径。",
        )),
    })
}
