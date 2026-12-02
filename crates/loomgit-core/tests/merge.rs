use loomgit_core::Repository;
use loomgit_patch::{GBK, UTF_8};
use serde_json::json;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn run(dir: &Path, args: &[&str], input: Option<&[u8]>, success: bool) -> Vec<u8> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(bytes) = input {
        child.stdin.take().unwrap().write_all(bytes).unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    run(dir, args, None, true)
}
fn commit(dir: &Path, path: &str, bytes: &[u8], msg: &str) {
    let oid = String::from_utf8(run(
        dir,
        &["hash-object", "-w", "--stdin"],
        Some(bytes),
        true,
    ))
    .unwrap();
    git(
        dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{},{path}", oid.trim()),
        ],
    );
    git(dir, &["checkout-index", "-f", "--", path]);
    git(dir, &["commit", "-qm", msg]);
}
fn conflicted(path: &str, b: &[u8], o: &[u8], t: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    git(cwd, &["init", "-q", "-b", "main"]);
    for (key, val) in [
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
        ("user.name", "Merge Test"),
        ("user.email", "merge@example.invalid"),
    ] {
        git(cwd, &["config", key, val]);
    }
    commit(cwd, path, b, "base");
    git(cwd, &["branch", "topic"]);
    commit(cwd, path, o, "ours");
    git(cwd, &["switch", "topic"]);
    commit(cwd, path, t, "theirs");
    git(cwd, &["switch", "main"]);
    run(cwd, &["merge", "topic"], None, false);
    dir
}

#[test]
fn syntax_preview_resolve_trash_and_continue() {
    for (path,codec,b,o,t,want) in [
        ("driver.c",GBK,"/* 电流采样 */\r\nint a(void) {return 1;}\r\nint b(void) {return 2;}\r\n",
        "#include <a.h>\r\n/* 电流采样 */\r\nint a(void) {return 3;}\r\nint b(void) {return 2;}\r\n",
        "#include <b.h>\r\n/* 电流采样 */\r\nint a(void) {return 1;}\r\nint b(void) {return 4;}\r\n",
        "#include <a.h>\r\n#include <b.h>\r\n/* 电流采样 */\r\nint a(void) {return 3;}\r\nint b(void) {return 4;}\r\n"),
        ("Example.java",UTF_8,"class A {\n int a(){return 1;}\n int b(){return 2;}\n}\n",
        "import java.io.File;\nclass A {\n int a(){return 3;}\n int b(){return 2;}\n}\n",
        "import java.time.Clock;\nclass A {\n int a(){return 1;}\n int b(){return 4;}\n}\n",
        "import java.io.File;\nimport java.time.Clock;\nclass A {\n int a(){return 3;}\n int b(){return 4;}\n}\n"),
        ("ui.ts",UTF_8,"export function a(){ return 1 }\nexport function b(){ return 2 }\n",
        "export function a(){ return 3 }\nexport function b(){ return 2 }\n",
        "export function a(){ return 1 }\nexport function b(){ return 4 }\n",
        "export function a(){ return 3 }\nexport function b(){ return 4 }\n"),
    ] {
        let dir=conflicted(path,&codec.encode(b).0,&codec.encode(o).0,&codec.encode(t).0);
        let cwd=dir.path();
        let repo=Repository::open(cwd).unwrap();
        let bytes=git(cwd,&["hash-object","--no-filters",path]);
        let inspect=repo.merge_inspect(&json!({"path":path})).unwrap();
        assert_eq!(inspect["base"]["text"],b); assert_eq!(inspect["ours"]["text"],o); assert_eq!(inspect["theirs"]["text"],t);
        assert!(!inspect["blocks"].as_array().unwrap().is_empty());
        let wand=repo.merge_magic_wand(&json!({"path":path,"fileSha":inspect["fileSha"]})).unwrap();
        assert_eq!(wand["text"],want,"{path}: {wand}");
        let req=json!({"path":path,"fileSha":inspect["fileSha"],"choice":"magic","rerere":true});
        repo.merge_resolve(&req).unwrap();
        assert_eq!(git(cwd,&["show",&format!(":{path}")]),codec.encode(want).0.as_ref());
        let trash=repo.trash_list().unwrap();
        let id=trash[0]["id"].as_str().unwrap();
        assert_eq!(git(cwd,&["rev-parse",&format!("refs/loomgit/trash/{id}:data")]),bytes);
        assert!(repo.merge_resolve(&req).is_err());
        let seq=&inspect["sequencer"];
        repo.sequencer("continue",&json!({"sequenceId":seq["id"],"rerere":true})).unwrap();
        assert_eq!(git(cwd,&["show",&format!("HEAD:{path}")]),codec.encode(want).0.as_ref());
    }
}

#[test]
fn true_conflict_remains_and_abort_restores_original_head() {
    let dir = conflicted(
        "ui.ts",
        b"export const n = 1\n",
        b"export const n = 2\n",
        b"export const n = 3\n",
    );
    let cwd = dir.path();
    let repo = Repository::open(cwd).unwrap();
    let head = git(cwd, &["rev-parse", "HEAD"]);
    let inspect = repo.merge_inspect(&json!({"path":"ui.ts"})).unwrap();
    let before = git(cwd, &["ls-files", "-u"]);
    assert_eq!(
        repo.merge_magic_wand(&json!({"path":"ui.ts"})).unwrap()["resolved"],
        false
    );
    assert!(repo
        .merge_resolve(&json!({"path":"ui.ts","fileSha":inspect["fileSha"],"choice":"magic"}))
        .is_err());
    assert_eq!(git(cwd, &["ls-files", "-u"]), before);
    repo.sequencer("abort", &json!({"sequenceId":inspect["sequencer"]["id"]}))
        .unwrap();
    assert_eq!(git(cwd, &["rev-parse", "HEAD"]), head);
    assert!(git(cwd, &["status", "--porcelain"]).is_empty());
}

#[test]
fn all_seven_unmerged_stage_combinations_are_inspectable_and_resolvable() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    git(cwd, &["init", "-q", "-b", "main"]);
    git(cwd, &["config", "core.autocrlf", "false"]);
    git(cwd, &["config", "user.name", "Merge Test"]);
    git(cwd, &["config", "user.email", "merge@example.invalid"]);
    git(cwd, &["config", "commit.gpgsign", "false"]);
    commit(cwd, "base.txt", b"seed\n", "seed");
    let oid = String::from_utf8(run(
        cwd,
        &["hash-object", "-w", "--stdin"],
        Some(b"conflict\n"),
        true,
    ))
    .unwrap();
    let repo = Repository::open(cwd).unwrap();
    for (mask, status) in [
        (1, "DD"),
        (2, "AU"),
        (3, "UD"),
        (4, "UA"),
        (5, "DU"),
        (6, "AA"),
        (7, "UU"),
    ] {
        let name = format!("{status}.txt");
        let mut additions = String::new();
        for stage in 1..=3 {
            if mask & (1 << (stage - 1)) != 0 {
                additions.push_str(&format!("100644 {} {stage}\t{name}\n", oid.trim()));
            }
        }
        run(
            cwd,
            &["update-index", "--index-info"],
            Some(additions.as_bytes()),
            true,
        );
        let preview = repo.merge_inspect(&json!({"path":name})).unwrap();
        for (stage, key) in ["base", "ours", "theirs"].into_iter().enumerate() {
            assert_eq!(preview[key]["present"], mask & (1 << stage) != 0);
        }
        repo.merge_resolve(&json!({"path":name,"fileSha":preview["fileSha"],"choice":"ours"}))
            .unwrap();
        assert!(git(cwd, &["ls-files", "-u", "--", &name]).is_empty());
        assert_eq!(cwd.join(&name).exists(), mask & 2 != 0);
    }
}

#[test]
fn partial_preview_keeps_only_the_real_worktree_marker() {
    let pad = (0..10)
        .map(|n| format!("export const marker{n} = {n};\n"))
        .collect::<String>();
    let base=format!("export function shared() {{return 1;}}\n{pad}export function b() {{return 10;}}\nexport function c() {{return 20;}}\n");
    let ours = base
        .replace("return 1;", "return 2;")
        .replace("return 10;", "return 11;");
    let theirs = base
        .replace("return 1;", "return 3;")
        .replace("return 20;", "return 21;");
    let dir = conflicted(
        "app.ts",
        base.as_bytes(),
        ours.as_bytes(),
        theirs.as_bytes(),
    );
    let repo = Repository::open(dir.path()).unwrap();
    let info = repo.merge_inspect(&json!({"path":"app.ts"})).unwrap();
    assert_eq!(info["blocks"].as_array().unwrap().len(), 2);
    let candidate = repo
        .merge_magic_wand(&json!({"path":"app.ts","fileSha":info["fileSha"]}))
        .unwrap();
    assert_eq!(candidate["resolved"], false);
    assert_eq!(candidate["partial"], true);
    let result = candidate["text"].as_str().unwrap();
    assert_eq!(result.matches("<<<<<<< ").count(), 1);
    assert!(result.contains("return 11;") && result.contains("return 21;"));
    assert!(repo
        .merge_resolve(&json!({"path":"app.ts","choice":"magic","fileSha":info["fileSha"]}))
        .is_err());
}
