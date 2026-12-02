use loomgit_core::Repository;
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

#[test]
fn cursor_pins_tips_and_new_queries_see_external_refs() {
    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    git(dir, &["init", "-b", "main"]);
    fs::write(dir.join("note.txt"), "alpha\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "first"]);
    let first = git(dir, &["rev-parse", "HEAD"]);
    git(dir, &["commit", "--allow-empty", "-m", "second"]);
    let second = git(dir, &["rev-parse", "HEAD"]);
    let repo = Repository::open(dir).unwrap();
    let snapshot = repo.snapshot().unwrap();
    let version = snapshot["historyVersion"].as_str().unwrap();
    let page = repo
        .history_query(&json!({"snapshotVersion":version,"limit":1}))
        .unwrap();
    assert_eq!(page["commits"][0]["hash"], second);
    assert_eq!(page["commits"][0]["outgoing"], json!([0]));
    let token = &page["cursor"];

    git(dir, &["branch", "new-ref"]);
    git(dir, &["commit", "--allow-empty", "-m", "third"]);
    // A view keeps the branch and HEAD it displays until invalidation.
    let pinned = repo
        .history_query(&json!({"snapshotVersion":version, "reference":"HEAD", "limit":1}))
        .unwrap();
    assert_eq!(pinned["commits"][0]["hash"], second);
    let pinned_parent = repo
        .history_query(&json!({"snapshotVersion":version,"reference":"HEAD~1","limit":1}))
        .unwrap();
    assert_eq!(pinned_parent["commits"][0]["hash"], first);
    let fresh = repo.history_query(&json!({})).unwrap();
    assert_eq!(fresh["commits"][0]["message"], "third");
    assert!(fresh["commits"][1]["refs"]
        .as_array()
        .unwrap()
        .contains(&json!("new-ref")));
    let stale = repo
        .history_query(&json!({"snapshotVersion":version,"limit":1}))
        .unwrap();
    assert_eq!(stale["commits"][0]["message"], "third");
    let refreshed = repo.snapshot().unwrap();
    git(dir, &["commit", "--allow-empty", "-m", "fourth"]);
    Repository::open(dir)
        .unwrap()
        .invalidate_history_view(false);
    let invalidated = repo
        .history_query(&json!({"snapshotVersion":refreshed["historyVersion"],"limit":1}))
        .unwrap();
    assert_eq!(invalidated["commits"][0]["message"], "fourth");
    let next = repo
        .history_query(&json!({"cursor":token,"limit":1}))
        .unwrap();
    assert_eq!(next["commits"][0]["hash"], first);
    assert_eq!(next["commits"][0]["incoming"], true);
    assert!(next["cursor"].is_null());
    assert_eq!(
        next,
        repo.history_query(&json!({"cursor":token,"limit":1}))
            .unwrap()
    );
    assert!(repo
        .history_query(&json!({"cursor":token,"author":"different"}))
        .is_err());
    repo.history_query(&json!({"cursor":token,"close":true}))
        .unwrap();
    assert!(repo.history_query(&json!({"cursor":token})).is_err());
    assert_eq!(
        repo.history_query(&json!({"path":"note.txt"})).unwrap()["commits"][0]["hash"],
        first
    );
}
