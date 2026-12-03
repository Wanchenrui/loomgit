use super::*;
use std::collections::BTreeSet;

fn tracked(c: &Client, path: &str) -> Option<String> {
    git(c.cwd, &["show", &format!("HEAD:{path}")]).ok()
}
pub(super) fn template(c: &Client) -> Result<String> {
    let paths = if c.gh() {
        vec![
            ".github/pull_request_template.md".into(),
            ".github/PULL_REQUEST_TEMPLATE.md".into(),
            "pull_request_template.md".into(),
            "docs/pull_request_template.md".into(),
        ]
    } else {
        let listing = git(
            c.cwd,
            &[
                "ls-tree",
                "-r",
                "--name-only",
                "HEAD",
                "--",
                ".gitlab/merge_request_templates",
            ],
        )
        .unwrap_or_default();
        let mut paths: Vec<_> = listing
            .lines()
            .filter(|s| s.to_ascii_lowercase().ends_with(".md"))
            .map(str::to_owned)
            .collect();
        paths.sort_by_key(|p| (!p.to_ascii_lowercase().ends_with("/default.md"), p.clone()));
        paths
    };
    Ok(paths.iter().find_map(|s| tracked(c, s)).unwrap_or_default())
}

fn reviewers(c: &Client, base: &str) -> Vec<String> {
    let Some(owners) = [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"]
        .iter()
        .find_map(|s| tracked(c, s))
    else {
        return Vec::new();
    };
    let diff = git(
        c.cwd,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "-z",
            &format!("{base}...HEAD"),
            "--",
        ],
    )
    .unwrap_or_default();
    let mut rules = Vec::new();
    for line in owners.lines() {
        let mut words = line.split_whitespace();
        let Some(pattern) = words.next() else {
            continue;
        };
        if pattern.starts_with(['#', '!']) {
            continue;
        }
        let anchored = pattern.trim_end_matches('/').contains('/');
        let mut rx = if anchored { "^" } else { "(?:^|/)" }.to_owned();
        let mut chars = pattern.trim_start_matches('/').chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '*' if chars.peek() == Some(&'*') => {
                    chars.next();
                    if chars.peek() == Some(&'/') {
                        chars.next();
                        rx.push_str("(?:.*/)?")
                    } else {
                        rx.push_str(".*")
                    }
                }
                '*' => rx.push_str("[^/]*"),
                '?' => rx.push_str("[^/]"),
                _ => rx += &regex::escape(&ch.to_string()),
            }
        }
        rx += if pattern.ends_with('/') {
            ".*$"
        } else {
            "(?:/.*)?$"
        };
        if let Ok(rx) = regex::Regex::new(&rx) {
            rules.push((
                rx,
                words
                    .take_while(|w| !w.starts_with('#'))
                    .collect::<Vec<_>>(),
            ));
        }
    }
    let mut result = BTreeSet::new();
    for file in diff.split('\0').filter(|s| !s.is_empty()) {
        if let Some((_, reviewers)) = rules
            .iter()
            .rev()
            .find(|(pattern, _)| pattern.is_match(file))
        {
            result.extend(reviewers.iter().map(|s| (*s).to_owned()));
        }
    }
    result.into_iter().collect()
}

fn branch_name(c: &Client, name: &str) -> Result<()> {
    if name.is_empty()
        || name.starts_with('-')
        || name.starts_with("refs/")
        || name.starts_with('@')
    {
        return Err("Invalid branch name".into());
    }
    git(c.cwd, &["check-ref-format", "--branch", name]).map(|_| ())
}
fn base(c: &Client) -> String {
    if let Ok(name) = git(
        c.cwd,
        &[
            "symbolic-ref",
            "--short",
            &format!("refs/remotes/{}/HEAD", c.remote),
        ],
    ) {
        if let Some(branch) = name.strip_prefix(&format!("{}/", c.remote)) {
            return branch.into();
        }
    }
    for branch in ["main", "master"] {
        if git(
            c.cwd,
            &["show-ref", "--verify", &format!("refs/heads/{branch}")],
        )
        .is_ok()
        {
            return branch.into();
        }
    }
    git(c.cwd, &["config", "--get", "init.defaultBranch"]).unwrap_or_else(|_| "main".into())
}
fn stack(c: &Client, head: &str, base: &str) -> Result<Vec<String>> {
    branch_name(c, head)?;
    branch_name(c, base)?;
    let refs = git(
        c.cwd,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "--merged",
            &format!("refs/heads/{head}"),
            "refs/heads",
        ],
    )?;
    let mut chain = Vec::new();
    for name in refs.lines().filter(|b| *b != base && *b != head) {
        let oid = git(c.cwd, &["rev-parse", &format!("refs/heads/{name}")])?;
        if git(
            c.cwd,
            &[
                "merge-base",
                "--is-ancestor",
                &oid,
                &format!("refs/heads/{base}"),
            ],
        )
        .is_ok()
        {
            continue;
        }
        if git(
            c.cwd,
            &[
                "merge-base",
                "--is-ancestor",
                &format!("refs/heads/{base}"),
                &oid,
            ],
        )
        .is_err()
        {
            continue;
        }
        let count = git(
            c.cwd,
            &["rev-list", "--count", &format!("{oid}..refs/heads/{head}")],
        )?
        .parse::<u64>()
        .map_err(|_| "Invalid stack distance")?;
        if count > 0 {
            chain.push((std::cmp::Reverse(count), name.to_owned()));
        }
    }
    chain.sort();
    let mut result = vec![];
    let mut parent = base.to_owned();
    for (_, branch) in chain {
        if git(
            c.cwd,
            &[
                "merge-base",
                "--is-ancestor",
                &format!("refs/heads/{parent}"),
                &format!("refs/heads/{branch}"),
            ],
        )
        .is_ok()
        {
            parent = branch.clone();
            result.push(branch);
        }
    }
    if head != base {
        result.push(head.into());
    }
    Ok(result)
}
pub(super) fn status(c: &Client) -> Result<Value> {
    let branch = git(c.cwd, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_default();
    let root = base(c);
    let chain = stack(c, &branch, &root).unwrap_or_default();
    let parent = chain.iter().rev().nth(1).unwrap_or(&root);
    Ok(
        json!({"provider":c.provider,"host":c.host,"origin":c.origin,"project":c.project,"authenticated":!c.token.is_empty(),"tlsVerifyDisabled":c.tls.insecure,"caInfo":c.tls.ca,"branch":branch,"base":parent,"stackBase":root,"stack":chain,"template":template(c)?,"reviewers":reviewers(c,parent)}),
    )
}
pub(super) fn sync_stack(c: &Client, p: &Value) -> Result<Value> {
    let root = p["base"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| base(c));
    branch_name(c, &root)?;
    let branches = if p["branches"].is_array() {
        list(&p["branches"])
            .map(|b| {
                b.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Invalid branch".into())
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        stack(c, &git(c.cwd, &["symbolic-ref", "--short", "HEAD"])?, &root)?
    };
    let mut seen = BTreeSet::from([root.clone()]);
    let mut parent = root.as_str();
    for head in &branches {
        branch_name(c, head)?;
        if !seen.insert(head.clone()) {
            return Err("Duplicate branch in stack".into());
        }
        git(
            c.cwd,
            &[
                "merge-base",
                "--is-ancestor",
                &format!("refs/heads/{parent}"),
                &format!("refs/heads/{head}"),
            ],
        )
        .map_err(|_| format!("Branch {head} does not descend from {parent}"))?;
        parent = head;
    }
    let mut parent = root.as_str();
    let mut responses = vec![];
    for head in &branches {
        let matches = c.list_requests(&json!({"head":head}))?;
        let mut same = list(&matches["requests"]).filter(|v| v["head"] == *head);
        let first = same.next();
        if same.next().is_some() {
            return Err(format!("Multiple open requests for {head}"));
        }
        let result = if let Some(existing) = first {
            if existing["base"] == parent {
                existing.clone()
            } else {
                let body = if c.gh() {
                    json!({"base":parent})
                } else {
                    json!({"target_branch":parent})
                };
                let updated = c.rest(
                    if c.gh() { "PATCH" } else { "PUT" },
                    &c.req_path(ident(existing, "id")?),
                    Some(&body),
                )?;
                c.summary(&updated)
            }
        } else {
            let title = git(
                c.cwd,
                &["log", "-1", "--format=%s", &format!("refs/heads/{head}")],
            )?;
            c.create(&json!({"title":title,"head":head,"base":parent}))?
        };
        responses.push(result);
        parent = head;
    }
    Ok(json!({"requests":responses}))
}
pub(super) fn checkout(c: &Client, p: &Value) -> Result<Value> {
    let id = ident(p, "id")?;
    let req = c.summary(&c.get(&c.req_path(id))?);
    let reviewed = sha(&req)?;
    if let Some(expected) = p["sha"].as_str() {
        if expected != reviewed {
            return Err("Review head changed. Refresh request.".into());
        }
    }
    let commit = format!("{reviewed}^{{commit}}");
    if git(c.cwd, &["cat-file", "-e", &commit]).is_err() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let source = if c.gh() {
            format!("refs/pull/{id}/head")
        } else {
            format!("refs/merge-requests/{id}/head")
        };
        let target = format!(
            "refs/loomgit/reviews/{}/{id}",
            loomgit_patch::sha256(format!("{}/{}", c.origin, c.project).as_bytes())
        );
        let refspec = format!("+{source}:{target}");
        let url = git(c.cwd, &["remote", "get-url", "--", &c.remote])?;
        let incoming = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut fetch_from = c.remote.as_str();
        let mut import_ref = refspec.clone();
        if !c.token.is_empty() && url.starts_with("https://") {
            // A credentialed Git child must not inherit the checkout's hooks,
            // helpers or transport config. Import its verified commit locally.
            let format = git(c.cwd, &["rev-parse", "--show-object-format"])?;
            git(
                incoming.path(),
                &[
                    "init",
                    "--bare",
                    "--template=",
                    &format!("--object-format={format}"),
                    ".",
                ],
            )?;
            let href = format!(
                "{}/{}.git",
                c.origin,
                c.project
                    .split('/')
                    .map(encode)
                    .collect::<Vec<_>>()
                    .join("/")
            );
            let scope = format!(
                "--config-env=http.{}/.extraHeader=LOOMGIT_FORGE_HTTP",
                c.origin
            );
            let account = if c.gh() { "x-access-token" } else { "oauth2" };
            let header = format!(
                "Authorization: Basic {}",
                STANDARD.encode(format!("{account}:{}", c.token))
            );
            let verify = format!("http.sslVerify={}", !c.tls.insecure);
            let ca = c
                .tls
                .bundle
                .as_ref()
                .map(|file| format!("http.sslCAInfo={}", file.path().display()));
            let mut args = vec![
                "-c",
                "gc.auto=0",
                "-c",
                "http.followRedirects=false",
                "-c",
                &verify,
                &scope,
            ];
            if c.tls.proxy.is_some() {
                args.push("--config-env=http.proxy=LOOMGIT_FORGE_PROXY");
            }
            if let Some(ca) = &ca {
                args.extend(["-c", ca]);
            }
            args.extend([
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                "--",
                &href,
                &refspec,
            ]);
            git_env(
                incoming.path(),
                &args,
                Some((&header, c.tls.proxy.as_deref())),
            )?;
            if git(incoming.path(), &["rev-parse", "--verify", &target])? != reviewed {
                return Err("Review head changed. Refresh request.".into());
            }
            fetch_from = incoming.path().to_str().ok_or("Invalid temporary path")?;
            import_ref = format!("+{target}:{target}");
        }
        git(
            c.cwd,
            &[
                "-c",
                "gc.auto=0",
                "-c",
                "http.followRedirects=false",
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                "--",
                fetch_from,
                &import_ref,
            ],
        )?;
        if git(c.cwd, &["rev-parse", "--verify", &target])? != reviewed {
            return Err("Review head changed. Refresh request.".into());
        }
    }
    Ok(json!({"ref":reviewed,"sha":reviewed}))
}

pub(super) fn suggestion(body: &str) -> Option<String> {
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with("```suggestion") {
            let mut result = vec![];
            for raw in lines.by_ref() {
                if raw.trim() == "```" {
                    return Some(result.join("\n"));
                }
                result.push(raw);
            }
        }
    }
    None
}

pub(super) fn clean_log(text: &str) -> String {
    static ESC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\x1B(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))").unwrap()
    });
    ESC.replace_all(text, "")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect()
}

pub(super) fn checks(values: Vec<Value>, c: &Client) -> Value {
    json!({"allowed":values.iter().all(|v|v["ok"]==true),"checks":values,"tlsVerifyDisabled":c.tls.insecure})
}
