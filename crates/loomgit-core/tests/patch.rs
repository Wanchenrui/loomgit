use loomgit_core::Repository;
use loomgit_patch::{sha256, Encoding, BOM, GB18030, GBK, SHIFT_JIS, UTF_8};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn git(cwd: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn init(cwd: &Path) {
    git(cwd, &["init", "-b", "main"]);
    git(cwd, &["config", "core.autocrlf", "false"]);
    git(cwd, &["config", "user.name", "Patch Test"]);
    git(cwd, &["config", "user.email", "patch@example.invalid"]);
    git(cwd, &["config", "commit.gpgsign", "false"]);
}

fn row_indices(preview: &Value, hunk: usize, contains: &str) -> Vec<u64> {
    let rows = preview["hunks"][hunk]["lines"].as_array().unwrap();
    rows.iter()
        .filter(|r| r["kind"] != "context" && r["text"].as_str().unwrap().contains(contains))
        .map(|r| r["lineIndex"].as_u64().unwrap())
        .collect()
}

#[test]
fn raw_line_stage_unstage_discard_and_trash_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    let cases = [
        ("[中文].c", GBK, false, "// 中文注释，硬件看门狗控制。"),
        (
            "[日文].h",
            SHIFT_JIS,
            false,
            "// 日本語のコメント、初期化処理。",
        ),
        ("[四字节].h", GB18030, false, "// 中文扩展字符𠀀控制。"),
        ("[带签名].h", UTF_8, true, "// 中文注释，硬件控制。"),
        ("[无签名].h", UTF_8, false, "// 中文注释，硬件控制。"),
    ];
    let bytes = |codec: &'static Encoding, bom: bool, data: &str| {
        let (bytes, _, err) = codec.encode(data);
        assert!(!err);
        [if bom { BOM } else { &[] }, bytes.as_ref()].concat()
    };
    let base = |comment: &str| format!("{comment}\r\nkeep-a\nkeep-b\r\nend");
    let staged = |comment: &str| format!("{comment}\r\n+first\r\nkeep-a\nkeep-b\r\nend");
    let working = |comment: &str| format!("{comment}\r\n+first\r\nkeep-a\n+second\nkeep-b\r\nend");
    for (name, codec, bom, comment) in cases {
        fs::write(cwd.join(name), bytes(codec, bom, &base(comment))).unwrap();
    }
    git(cwd, &["add", "-A"]);
    git(cwd, &["commit", "-m", "mixed source"]);
    let repository = Repository::open(cwd).unwrap();
    for (name, codec, bom, comment) in cases {
        let path = cwd.join(name);
        let original = bytes(codec, bom, &base(comment));
        let changed = bytes(codec, bom, &working(comment));
        let wanted = bytes(codec, bom, &staged(comment));
        fs::write(&path, &changed).unwrap();
        let preview = |kind| {
            repository
                .inspect_diff(&json!({"kind":kind,"path":name,"interactive":true}))
                .unwrap()
        };
        let work = preview("worktree");
        assert!(
            work["text"].as_str().unwrap().contains(comment),
            "{name} {work}"
        );
        assert_eq!(work["hasBom"], bom);
        assert_eq!(work["eol"], "mixed");
        let apply = |scope, p: &Value, indices| {
            repository
                .apply_patch(&json!({
            "path":name, "scope":scope, "expectedFileSha":p["fileSha"],
            "selection":{"hunkIndex":0,"lineIndices":indices}}))
                .unwrap()
        };
        let stage_rows = row_indices(&work, 0, "+first");
        assert_eq!(stage_rows.len(), 1);
        apply("stage", &work, stage_rows);
        let index_blob = || git(cwd, &["show", &format!(":{name}")]);
        assert_eq!(sha256(&index_blob()), sha256(&wanted), "{name}");
        assert_eq!(sha256(&fs::read(&path).unwrap()), sha256(&changed));
        let index = preview("staged");
        apply("unstage", &index, row_indices(&index, 0, "+first"));
        assert_eq!(sha256(&index_blob()), sha256(&original));
        let work = preview("worktree");
        apply("discard", &work, row_indices(&work, 0, "+second"));
        assert_eq!(sha256(&fs::read(&path).unwrap()), sha256(&wanted));
        assert_eq!(sha256(&index_blob()), sha256(&original));
        let records = repository.trash_list().unwrap();
        let record = records
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["path"] == name)
            .unwrap();
        repository
            .trash_restore(&json!({"trashId":record["id"]}))
            .unwrap();
        assert_eq!(sha256(&fs::read(&path).unwrap()), sha256(&changed));
        let work = preview("worktree");
        repository.apply_patch(&json!({"path":name,"scope":"discard","expectedFileSha":work["fileSha"],"selection":{"hunkIndex":0}})).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn declared_encoding_respects_git_index_and_raw_worktree_context() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    fs::write(
        cwd.join(".gitattributes"),
        b"*.c working-tree-encoding=GBK text eol=crlf\n",
    )
    .unwrap();
    let path = cwd.join("driver.c");
    let write = |s: &str| {
        fs::write(&path, GBK.encode(s).0).unwrap();
    };
    write("// 中文\r\nalpha\r\nend");
    git(cwd, &["add", "-A"]);
    git(cwd, &["commit", "-m", "encoded worktree"]);
    write("// 中文\r\nalpha\n新增\r\nlast\nend");
    let repo = Repository::open(cwd).unwrap();
    let req = json!({"kind":"worktree","path":"driver.c","interactive":true});
    let preview = repo.inspect_diff(&req).unwrap();
    assert_eq!(preview["encoding"], "GBK");
    assert!(preview["text"].as_str().unwrap().contains("新增"));
    let select = |scope, p: &Value, text| json!({"scope":scope,"path":"driver.c","expectedFileSha":p["fileSha"],"selection":{"hunkIndex":0,"lineIndices":row_indices(p,0,text)}});
    let stale = select("discard", &preview, "last");
    repo.apply_patch(&select("stage", &preview, "新增"))
        .unwrap();
    assert_eq!(
        git(cwd, &["show", ":driver.c"]),
        "// 中文\nalpha\n新增\nend".as_bytes()
    );
    assert!(repo.apply_patch(&stale).unwrap_err().contains("已变化"));
    let preview = repo.inspect_diff(&req).unwrap();
    repo.apply_patch(&select("discard", &preview, "last"))
        .unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        GBK.encode("// 中文\r\nalpha\n新增\r\nend").0.as_ref()
    );
}

#[test]
fn vendor_discard_restore_and_reselect_verified_by_git() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    let file = "sample.txt";
    let committed = b"base\nselected-add\n";
    let original = b"base\nselected-add\nremaining-add\n";
    // Exact synthetic preimage recovered from the first NovoStudio failure.
    assert_eq!(
        sha256(original),
        "1faf0045c2fd1ce964215985f80c8e095fdc95e07c1fef6331444a071d740e97"
    );
    fs::write(cwd.join(file), committed).unwrap();
    git(cwd, &["add", "--", file]);
    git(cwd, &["commit", "-qm", "baseline"]);
    fs::write(cwd.join(file), original).unwrap();
    let repo = Repository::open(cwd).unwrap();
    let select = |scope| {
        let view = repo
            .inspect_diff(&json!({"kind":"worktree","path":file,"interactive":true}))
            .unwrap();
        let rows = row_indices(&view, 0, "remaining-add");
        assert_eq!(rows.len(), 1);
        json!({"scope":scope,"path":file,"expectedFileSha":view["fileSha"],"selection":{"hunkIndex":0,"lineIndices":rows}})
    };
    let original_oid = git(cwd, &["hash-object", "--no-filters", "--", file]);
    repo.apply_patch(&select("discard")).unwrap();
    assert_eq!(
        git(cwd, &["hash-object", "--no-filters", "--", file]),
        git(cwd, &["rev-parse", "HEAD:sample.txt"])
    );
    let id = repo.trash_list().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        git(
            cwd,
            &["rev-parse", &format!("refs/loomgit/trash/{id}:data")]
        ),
        original_oid
    );
    repo.trash_restore(&json!({"trashId":id})).unwrap();
    assert_eq!(
        git(cwd, &["hash-object", "--no-filters", "--", file]),
        original_oid
    );
    repo.apply_patch(&select("stage")).unwrap();
    assert_eq!(git(cwd, &["rev-parse", ":sample.txt"]), original_oid);
}

#[test]
fn unified_patch_and_expired_ref_gc() {
    use gix::objs::tree::EntryKind;
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    let name = "module";
    fs::write(cwd.join(name), b"one\nthree\n").unwrap();
    git(cwd, &["add", "--", name]);
    fs::write(cwd.join(name), b"one\ntwo\nthree\n").unwrap();
    let repo = Repository::open(cwd).unwrap();
    let view = repo
        .inspect_diff(&json!({"kind":"worktree","interactive":true,"path":name}))
        .unwrap();
    repo.apply_patch(&json!({"scope":"discard","patch":view["text"],"expectedFileSha":view["fileSha"],"path":name})).unwrap();
    assert_eq!(fs::read(cwd.join(name)).unwrap(), b"one\nthree\n");
    let entry = &repo.trash_list().unwrap()[0];
    let reference = format!("refs/loomgit/trash/{}", entry["id"].as_str().unwrap());
    let native = gix::open(cwd).unwrap();
    let oid = native.rev_parse_single(reference.as_str()).unwrap();
    let original = native.find_tree(oid).unwrap();
    let data = original
        .lookup_entry_by_path("data")
        .unwrap()
        .unwrap()
        .detach();
    let mut expired = entry.clone();
    expired["expiresAt"] = json!(chrono::Utc::now().timestamp() - 1);
    let meta = native
        .write_blob(serde_json::to_vec(&expired).unwrap())
        .unwrap();
    let tree = gix::objs::Tree {
        entries: vec![
            data,
            gix::objs::tree::Entry {
                mode: EntryKind::Blob.into(),
                filename: "meta".into(),
                oid: meta.detach(),
            },
        ],
    };
    let oid = native.write_object(&tree).unwrap();
    git(cwd, &["update-ref", &reference, &oid.to_string()]);
    assert_eq!(repo.trash_list().unwrap(), json!([]));
    assert!(git(cwd, &["for-each-ref", &reference]).is_empty());
}

#[test]
fn history_decodes_legacy_source_files_independently() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    fs::write(
        cwd.join("旧工程.c"),
        GBK.encode("// 中文注释，硬件看门狗控制。\n").0,
    )
    .unwrap();
    fs::write(
        cwd.join("driver.h"),
        SHIFT_JIS.encode("// 日本語のコメント、初期化処理。\n").0,
    )
    .unwrap();
    git(cwd, &["add", "-A"]);
    git(cwd, &["commit", "-m", "encoded sources"]);
    let repo = Repository::open(cwd).unwrap();
    let hash = repo.git(&["rev-parse", "HEAD"]).unwrap();
    let preview = repo
        .inspect_diff(&json!({"kind":"commit","hash":hash.trim()}))
        .unwrap();
    let text = preview["text"].as_str().unwrap();
    assert!(text.contains("中文注释，硬件看门狗控制。"), "{text}");
    assert!(text.contains("日本語のコメント、初期化処理。"), "{text}");
    assert!(text.contains("旧工程.c"), "{text}");
}

#[test]
fn untracked_binary_clean_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    init(cwd);
    let repo = Repository::open(cwd).unwrap();
    let target = cwd.join("[x].bin");
    let data = b"\0\0raw\xef";
    fs::write(&target, data).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.apply_patch(&json!({"scope":"discard","path":"[x].bin"}))
        .unwrap();
    assert!(!target.exists());
    let list = repo.trash_list().unwrap();
    // An incompatible external change leaves the immutable recovery ref available.
    fs::create_dir(&target).unwrap();
    assert!(repo
        .trash_restore(&json!({"trashId":list[0]["id"]}))
        .is_err());
    assert!(target.is_dir());
    assert_eq!(repo.trash_list().unwrap(), list);
    fs::remove_dir(&target).unwrap();
    repo.trash_restore(&json!({"trashId":list[0]["id"]}))
        .unwrap();
    assert_eq!(sha256(&fs::read(&target).unwrap()), sha256(data));
    assert_eq!(
        git(cwd, &["hash-object", "--no-filters", "--", "[x].bin"]),
        git(
            cwd,
            &[
                "rev-parse",
                &format!(
                    "refs/loomgit/trash/{}:data",
                    list[0]["id"].as_str().unwrap()
                )
            ]
        )
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(target.metadata().unwrap().permissions().mode() & 0o100, 0);
    }
}
