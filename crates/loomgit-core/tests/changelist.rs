use loomgit_core::{transaction, Repository};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{Arc, Mutex},
};

fn fixture() -> (tempfile::TempDir, Repository) {
    let dir = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(dir.path())
        .status()
        .unwrap()
        .success());
    let repo = Repository::open(dir.path()).unwrap();
    for (k, v) in [
        ("user.name", "Test"),
        ("user.email", "test@example.invalid"),
        ("core.autocrlf", "false"),
        ("commit.gpgSign", "false"),
    ] {
        repo.git(&["config", k, v]).unwrap();
    }
    fs::write(dir.path().join("hardware.h"), "#define WATCHDOG_ENABLE 1\n").unwrap();
    fs::write(dir.path().join("feature"), "old\n").unwrap();
    repo.git(&["add", "."]).unwrap();
    repo.git(&["commit", "-qm", "base"]).unwrap();
    (dir, repo)
}
fn commit(repo: &Repository, p: Value) -> Value {
    transaction::execute_plan(
        repo,
        "test",
        &json!([{"operation":"commit","params":p}]),
        &json!({"rewrite":true}),
        None,
    )
    .unwrap()
}
#[test]
fn locked_staged_and_worktree_content_survive_both_commit_modes() {
    for staged in [false, true] {
        let (dir, repo) = fixture();
        let path = dir.path().join("hardware.h");
        fs::write(&path, "#define WATCHDOG_ENABLE 0\n").unwrap();
        repo.git(&["add", "hardware.h"]).unwrap();
        let working = b"#define WATCHDOG_ENABLE 0\r\n//\x81\x40";
        fs::write(&path, working).unwrap();
        fs::write(dir.path().join("feature"), "new\n").unwrap();
        if staged {
            repo.git(&["add", "feature"]).unwrap();
        }
        repo.changelist(
            "assign",
            &json!({"path":"hardware.h","basketId":"local-debug"}),
        )
        .unwrap();
        let result = commit(
            &repo,
            json!({"message":"fix: feature\n\n正文","stagedOnly":staged,"signoff":true,"changeId":true}),
        );
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(
            repo.git(&["show", "HEAD:hardware.h"]).unwrap(),
            "#define WATCHDOG_ENABLE 1\n"
        );
        assert_eq!(
            repo.git(&["show", ":hardware.h"]).unwrap(),
            "#define WATCHDOG_ENABLE 0\n"
        );
        assert_eq!(repo.git(&["show", "HEAD:feature"]).unwrap(), "new\n");
        assert_eq!(fs::read(path).unwrap(), working);
        let message = repo.git(&["log", "-1", "--format=%B"]).unwrap();
        assert!(
            message.contains("正文")
                && message.contains("Signed-off-by: Test")
                && message.contains("Change-Id: I")
        );
    }
}
#[test]
fn amend_keeps_a_backup_and_hooks_emit_progress() {
    let (dir, repo) = fixture();
    let hooks = dir.path().join(".git/hooks");
    fs::write(
        hooks.join("pre-commit"),
        "#!/bin/sh\necho 'checking hook' >&2\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(hooks.join("pre-commit"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let old = repo.git(&["rev-parse", "HEAD"]).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let receiver = events.clone();
    let result =
        transaction::with_progress(Arc::new(move |v| receiver.lock().unwrap().push(v)), || {
            commit(
                &repo,
                json!({"message":"amended","amend":true,"stagedOnly":true}),
            )
        });
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        repo.git(&[
            "rev-parse",
            result["recovery"]["backupRef"].as_str().unwrap()
        ])
        .unwrap(),
        old
    );
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e["stream"] == "stderr" && e["line"] == "checking hook" && e["stepIndex"] == 0));
}
#[test]
fn basket_stage_and_stash_leave_other_files_in_place() {
    let (dir, repo) = fixture();
    fs::write(dir.path().join("feature"), "new\n").unwrap();
    fs::write(dir.path().join("hardware.h"), "test\n").unwrap();
    let p = json!({"basketId":"local-debug"});
    repo.changelist(
        "assign",
        &json!({"path":"hardware.h","basketId":"local-debug"}),
    )
    .unwrap();
    repo.changelist("stage", &p).unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]).unwrap(),
        "hardware.h\n"
    );
    repo.changelist("stash", &p).unwrap();
    assert_eq!(
        repo.git(&["show", "stash@{0}:hardware.h"]).unwrap(),
        "test\n"
    );
    assert_eq!(repo.git(&["show", "stash@{0}:feature"]).unwrap(), "old\n");
    assert_eq!(fs::read(dir.path().join("feature")).unwrap(), b"new\n");
    assert_eq!(
        fs::read(dir.path().join("hardware.h")).unwrap(),
        b"#define WATCHDOG_ENABLE 1\n"
    );
}

#[test]
fn separate_hunks_of_one_file_can_be_committed_to_different_baskets() {
    let (dir, repo) = fixture();
    let original = (0..30).map(|n| format!("line {n}\n")).collect::<String>();
    let path = dir.path().join("feature");
    fs::write(&path, &original).unwrap();
    repo.git(&["commit", "-qam", "multiline base"]).unwrap();
    let locked = original.replace("line 22\n", "debug macro\n");
    let final_work = locked.replace("line 2\n", "public fix\n");
    fs::write(&path, &final_work).unwrap();
    let preview = repo
        .inspect_diff(&json!({"kind":"worktree","interactive":true,"path":"feature"}))
        .unwrap();
    repo.changelist("assign",&json!({"path":"feature","kind":"worktree","basketId":"local-debug","selection":{"hunkIndex":1},"expectedFileSha":preview["fileSha"]})).unwrap();
    let result = commit(
        &repo,
        json!({"message":"public","basketId":"default","stagedOnly":false}),
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        repo.git(&["show", "HEAD:feature"]).unwrap(),
        original.replace("line 2\n", "public fix\n")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), final_work);
    assert!(repo
        .git(&["diff", "--cached", "--name-only"])
        .unwrap()
        .is_empty());
}
