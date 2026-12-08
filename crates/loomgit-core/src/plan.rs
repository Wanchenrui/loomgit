use serde_json::Value;

pub(crate) fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or("")
}

pub(crate) fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn valid_ref(s: &str) -> bool {
    !s.is_empty()
        && s.encode_utf16().count() <= 240
        && s != "@"
        && !s.starts_with('-')
        && !s.contains("..")
        && !s.contains("@{")
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c.is_ascii_control() || "~^:?*\\[]".contains(c))
        && s.split('/').all(|p| {
            !p.is_empty() && !p.starts_with('.') && !p.ends_with('.') && !p.ends_with(".lock")
        })
}

fn valid_target(s: &str) -> bool {
    let offset = s
        .strip_prefix("HEAD~")
        .or_else(|| s.strip_prefix("HEAD@{")?.strip_suffix('}'));
    valid_ref(s)
        || offset
            .is_some_and(|n| (1..=8).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
}

pub fn validate_plan(steps: &Value) -> Result<&[Value], String> {
    validate(steps, false)
}

pub(crate) fn validate(steps: &Value, strict: bool) -> Result<&[Value], String> {
    let steps = steps
        .as_array()
        .filter(|s| (1..=12).contains(&s.len()))
        .ok_or("操作组合需要包含 1–12 个步骤。")?;
    for (i, step) in steps.iter().enumerate() {
        let op = field(step, "operation");
        let params = &step["params"];
        let fields: &[&str] = match op {
            "fetch" => &["remote"],
            "pull" => &["skipWithoutUpstream"],
            "push" => &["remote", "forceWithLease"],
            "commit" => &[
                "message",
                "stagedOnly",
                "basketId",
                "amend",
                "signoff",
                "changeId",
                "gpgSign",
            ],
            "branch" | "switch" => &["branch"],
            "merge" | "rebase" | "reset-soft" | "reset-hard" => &["target"],
            "cherry-pick" | "revert" => &["target", "mainline"],
            "stash" => &["message"],
            "stash-pop" | "reflog" => &[],
            "recovery" => &["branch", "target"],
            _ => return Err(format!("第 {} 步使用了未知操作。", i + 1)),
        };
        if strict
            && (step.as_object().is_none_or(|s| {
                s.keys()
                    .any(|k| !matches!(k.as_str(), "operation" | "params"))
            }) || params
                .as_object()
                .is_none_or(|p| p.keys().any(|k| !fields.contains(&k.as_str()))))
        {
            return Err(format!("第 {} 步含未授权字段。", i + 1));
        }
        for &name in fields {
            let v = params.get(name);
            let s = field(params, name);
            let valid = match name {
                "remote" => {
                    v.is_none()
                        || v.is_some_and(|v| {
                            v.as_str().is_some_and(|s| s.is_empty() || valid_ref(s))
                        })
                }
                "basketId" => {
                    v.is_none_or(|v| v.as_str().is_some_and(|s| s.is_empty() || valid_ref(s)))
                }
                "skipWithoutUpstream"
                | "forceWithLease"
                | "stagedOnly"
                | "amend"
                | "signoff"
                | "changeId"
                | "gpgSign" => v.is_none_or(Value::is_boolean),
                "mainline" => v.is_none_or(|v| {
                    v.as_str() == Some("") || v.as_u64().is_some_and(|n| (1..=32).contains(&n))
                }),
                "message" => {
                    !s.trim().is_empty()
                        && s.chars().count() <= if op == "commit" { 16_000 } else { 180 }
                        && !s
                            .chars()
                            .any(|c| c.is_ascii_control() && !(op == "commit" && c == '\n'))
                }
                "target" => valid_target(s),
                _ => valid_ref(s) && (op == "switch" || s != "HEAD"),
            };
            if !valid {
                return Err(format!("请检查第 {} 步的参数 {}。", i + 1, name));
            }
        }
    }
    Ok(steps)
}

pub(crate) fn changes_worktree(op: &str) -> bool {
    !matches!(op, "fetch" | "push" | "recovery" | "reflog")
}
pub(crate) fn needs_clean(op: &str) -> bool {
    matches!(
        op,
        "pull" | "merge" | "rebase" | "reset-hard" | "revert" | "cherry-pick"
    )
}

pub(crate) fn commands(step: &Value, context: &Value) -> Vec<Vec<String>> {
    let op = field(step, "operation");
    let p = &step["params"];
    let remote = field(context, "remote");
    let target = field(p, "target");
    let branch = field(p, "branch");
    let msg = field(p, "message").trim();
    let lease = format!(
        "--force-with-lease={}:{}",
        field(context, "pushRef"),
        field(context, "lease")
    );
    let dest = format!("HEAD:{}", field(context, "pushRef"));
    let parent = p["mainline"].to_string();
    let cmds = match op {
        "fetch" => vec![vec!["fetch", "--prune", remote]],
        "pull" => vec![
            vec!["fetch", "--no-tags", remote, field(context, "pullRef")],
            vec![
                "merge",
                "--ff-only",
                "--no-edit",
                "--no-autostash",
                "--no-overwrite-ignore",
                "FETCH_HEAD",
            ],
        ],
        "push" => {
            let mut args = vec!["push"];
            if p["forceWithLease"] == true {
                args.push(&lease);
            } else if context["setUpstream"] == true {
                args.push("--set-upstream");
            }
            args.extend([remote, &dest]);
            vec![args]
        }
        "commit" => {
            let mut cmds = Vec::new();
            if p["stagedOnly"] != true {
                cmds.push(vec!["add", "-A"]);
            }
            let mut args = vec!["commit"];
            for (field, flag) in [
                ("amend", "--amend"),
                ("signoff", "--signoff"),
                ("gpgSign", "-S"),
            ] {
                if p[field] == true {
                    args.push(flag);
                }
            }
            args.extend(["-m", msg]);
            cmds.push(args);
            cmds
        }
        "branch" => vec![vec!["switch", "--no-overwrite-ignore", "-c", branch]],
        "switch" => vec![vec!["switch", "--no-overwrite-ignore", branch]],
        "merge" => vec![vec![
            "merge",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
            target,
        ]],
        "rebase" => vec![vec!["rebase", "--no-autostash", target]],
        "cherry-pick" | "revert" => {
            let mut args = vec![op];
            if op == "revert" {
                args.push("--no-edit");
            }
            if p["mainline"].is_number() {
                args.extend(["-m", &parent]);
            }
            args.push(target);
            vec![args]
        }
        "stash" => vec![vec!["stash", "push", "--include-untracked", "-m", msg]],
        "stash-pop" => vec![vec!["stash", "pop", "--index"]],
        "reset-soft" => vec![vec!["reset", "--soft", target, "--"]],
        "reset-hard" => vec![vec!["reset", "--hard", target, "--"]],
        "recovery" => vec![vec!["branch", branch, target]],
        "reflog" => vec![vec!["reflog", "show", "-n", "30", "--date=relative"]],
        _ => unreachable!("operation already validated"),
    };
    cmds.into_iter()
        .map(|args| args.into_iter().map(str::to_owned).collect())
        .collect()
}

pub(crate) fn command_line(args: &[String]) -> String {
    let quoted = args
        .iter()
        .map(|s| {
            if !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_./@:+={}<>~/-".contains(c))
            {
                s.clone()
            } else {
                serde_json::to_string(s).expect("string")
            }
        })
        .collect::<Vec<_>>();
    format!("git {}", quoted.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::failure;
    use serde_json::json;

    #[test]
    fn preserves_reviewed_argv_and_redacts_credentials() {
        let step = json!({"operation":"push","params":{"forceWithLease":true}});
        let context = json!({"remote":"team","pushRef":"refs/heads/release","lease":"abcd"});
        assert_eq!(
            command_line(&commands(&step, &context)[0]),
            "git push --force-with-lease=refs/heads/release:abcd team HEAD:refs/heads/release"
        );
        let report = failure("fatal: Authentication failed for https://alice:secret@example.invalid/team/repo.git?token=abc");
        assert_eq!(report["diagnosis"]["code"], "AUTH_FAILED");
        for secret in ["alice", "secret", "abc"] {
            assert!(!field(&report["diagnosis"], "evidence").contains(secret));
        }
    }

    #[test]
    fn validates_refs_and_limits_before_git_is_called() {
        let target = |s| json!([{"operation":"reset-soft","params":{"target":s}}]);
        for valid in ["HEAD~1", "HEAD@{0}", "分支/发布"] {
            assert!(validate_plan(&target(valid)).is_ok());
        }
        for invalid in ["-q", "foo..bar", "HEAD~123456789", "foo.lock", "foo/.bar"] {
            assert!(validate_plan(&target(invalid)).is_err());
        }
        assert!(validate_plan(&json!(vec![json!({"operation":"fetch"}); 13])).is_err());
        assert!(validate_plan(
            &json!([{"operation":"commit","params":{"message":"嵌".repeat(16_001)}}])
        )
        .is_err());
    }
}
