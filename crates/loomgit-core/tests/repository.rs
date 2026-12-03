use loomgit_core::Repository;
use serde_json::json;
use std::{fs, path::Path, process::Command, sync::mpsc, thread, time::Duration};

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn unborn_chinese_literal_path_and_staged_content() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("工作 repo");
    fs::create_dir_all(cwd.join("sub")).unwrap();
    git(&cwd, &["init", "-b", "main"]);
    fs::write(cwd.join("[中文].txt"), "chosen\n").unwrap();
    fs::write(cwd.join("中.txt"), "untouched\n").unwrap();
    let repo = Repository::open(cwd.join("sub")).unwrap();
    let before = repo.snapshot().unwrap();
    assert_eq!(
        before["path"],
        dunce::canonicalize(&cwd).unwrap().to_str().unwrap()
    );
    assert_eq!(before["head"], "");
    assert_eq!(before["commits"], json!([]));
    let req = json!({"kind":"worktree","path":"[中文].txt"});
    assert!(repo.inspect_diff(&req).unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("+chosen"));
    repo.change_index("[中文].txt", "stage", Some(&before))
        .unwrap();
    assert_eq!(
        git(
            &cwd,
            &[
                "-c",
                "core.quotepath=false",
                "diff",
                "--cached",
                "--name-only"
            ]
        )
        .trim(),
        "[中文].txt"
    );
    repo.change_index("[中文].txt", "unstage", Some(&before))
        .unwrap();
    assert!(git(&cwd, &["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn common_dir_serializes_writes_but_allows_reads_and_yields_to_git_locks() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    git(dir, &["init", "-b", "main"]);
    let repo = Repository::open(dir).unwrap();
    fs::create_dir(dir.join("nested")).unwrap();
    let alias = Repository::open(dir.join("nested")).unwrap();
    let (entered, wait) = mpsc::channel();
    let (release, held) = mpsc::channel();
    thread::scope(|scope| {
        let repo = &repo;
        scope.spawn(move || {
            repo.with_write(|| {
                entered.send(()).unwrap();
                held.recv().unwrap();
                Ok(())
            })
            .unwrap()
        });
        wait.recv().unwrap();
        assert_eq!(alias.state().unwrap()["currentBranch"], "main");
        let (done, queued) = mpsc::channel();
        scope.spawn(move || done.send(alias.with_write(|| Ok(()))).unwrap());
        let waiting = queued.recv_timeout(Duration::from_millis(600));
        release.send(()).unwrap();
        assert!(matches!(waiting, Err(mpsc::RecvTimeoutError::Timeout)));
        queued
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
    });
    let lock = repo.git_dir.join("index.lock");
    fs::write(&lock, b"other client").unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(30));
            assert_eq!(fs::read(&lock).unwrap(), b"other client");
            fs::remove_file(&lock).unwrap();
        });
        repo.with_write(|| {
            assert!(!lock.exists());
            Ok(())
        })
        .unwrap();
    });
}

#[test]
fn snapshot_respects_worktree_and_sha256_history() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    git(cwd, &["init", "-b", "main", "--object-format=sha256"]);
    git(
        cwd,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "root",
        ],
    );
    git(cwd, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(cwd, &["tag", "v1"]);
    git(cwd, &["switch", "--detach", "HEAD"]);
    let repo = Repository::open(cwd).unwrap();
    let snap = repo.snapshot().unwrap();
    assert_eq!(snap["head"].as_str().unwrap().len(), 64);
    assert_eq!(snap["detached"], true);
    assert_eq!(snap["commits"][0]["message"], "root");
    assert_eq!(snap["commits"].as_array().unwrap().len(), 1);
    let refs = snap["commits"][0]["refs"].as_array().unwrap();
    for name in ["HEAD", "main", "origin/main", "v1"] {
        assert!(refs.contains(&json!(name)), "missing ref {name}");
    }
    assert_eq!(snap["worktrees"][0]["head"], snap["head"]);
    assert_eq!(repo.read_reflog().unwrap()[0]["hash"], snap["head"]);
}

#[test]
fn tracked_diff_uses_index_even_while_fetch_holds_writer() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    git(dir, &["init", "-b", "main"]);
    let filename = "普通.txt";
    fs::write(dir.join(filename), "base\n").unwrap();
    git(dir, &["add", "--", filename]);
    git(
        dir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "base",
        ],
    );
    fs::write(dir.join(filename), "staged\n").unwrap();
    git(dir, &["add", "--", filename]);
    fs::write(dir.join(filename), "working\n").unwrap();
    let repo = Repository::open(dir).unwrap();
    let req = json!({"kind":"worktree","path":filename});
    let diff = repo.inspect_diff(&req).unwrap();
    let patch = diff["text"].as_str().unwrap();
    assert!(patch.contains("-staged\n+working\n"), "{patch}");
    let ready = repo.git_dir.join("loomgit-fetch-ready");
    let ready_path = ready
        .to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "'\\''");
    let upload = format!("--upload-pack=echo ready > '{ready_path}' && sleep 5 && git-upload-pack");
    thread::scope(|scope| {
        let writer = &repo;
        let task = scope.spawn(move || {
            writer.with_write(|| writer.git(&["fetch", "--no-tags", &upload, ".", "main"]))
        });
        let started = std::time::Instant::now();
        while !ready.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "fetch did not reach upload-pack"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let mut samples = Vec::new();
        for _ in 0..25 {
            let start = std::time::Instant::now();
            assert_eq!(repo.inspect_diff(&req).unwrap(), diff);
            samples.push(start.elapsed().as_micros());
        }
        assert!(!task.is_finished(), "本地 Diff 被 fetch 阻塞");
        samples.sort();
        eprintln!(
            "tracked file diff during fetch, n=25 (microseconds): p50={} p95={} max={}",
            samples[12], samples[23], samples[24]
        );
        task.join().unwrap().unwrap();
    });
}

#[test]
fn linked_worktree_has_its_own_index_and_shares_the_transaction_lease() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("main");
    let linked = root.path().join("feature");
    fs::create_dir(&parent).unwrap();
    git(&parent, &["init", "-b", "main"]);
    git(
        &parent,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
    );
    git(
        &parent,
        &["worktree", "add", "-b", "feature", linked.to_str().unwrap()],
    );
    let main = Repository::open(&parent).unwrap();
    let feature = Repository::open(&linked).unwrap();
    assert_eq!(main.common_dir, feature.common_dir);
    assert_ne!(main.git_dir, feature.git_dir);
    let snap = feature.snapshot().unwrap();
    assert_eq!(snap["currentBranch"], "feature");
    assert_eq!(snap["worktrees"].as_array().unwrap().len(), 2);
    main.with_write(|| {
        assert!(feature
            .with_write(|| Ok(()))
            .unwrap_err()
            .contains("正在执行另一项操作"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn repeated_preview_observes_editor_index_and_attribute_changes() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    git(cwd, &["init", "-b", "main"]);
    let file = cwd.join("code.txt");
    fs::write(&file, b"old\n").unwrap();
    git(cwd, &["add", "--", "code.txt"]);
    let repo = Repository::open(cwd).unwrap();
    let request = json!({"kind":"worktree", "path":"code.txt"});
    let patch = || {
        repo.inspect_diff(&request).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    fs::write(&file, b"one\n").unwrap();
    assert!(patch().contains("-old\n+one\n"));
    fs::write(&file, b"two\n").unwrap();
    assert!(patch().contains("-old\n+two\n"));
    let index = repo.git_dir.join("index");
    let meta = fs::metadata(&index).unwrap();
    git(cwd, &["add", "--", "code.txt"]);
    assert_eq!(fs::metadata(&index).unwrap().len(), meta.len());
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(meta.modified().unwrap())
        .unwrap();
    fs::write(&file, b"end\n").unwrap();
    assert!(patch().contains("-two\n+end\n"));
    fs::write(cwd.join(".gitattributes"), b"*.txt -diff\n").unwrap();
    assert!(patch().contains("Binary files"));
    fs::remove_file(cwd.join(".gitattributes")).unwrap();
    assert!(patch().contains("-two\n+end\n"));
    let attrs = repo.git_dir.join("bench-attributes");
    fs::write(&attrs, b"*.txt -diff\n").unwrap();
    git(
        cwd,
        &["config", "core.attributesFile", attrs.to_str().unwrap()],
    );
    assert!(patch().contains("Binary files"));
}

#[test]
fn windows_line_endings_and_eol_attributes_match_git() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    git(cwd, &["init", "-b", "main"]);
    let repo = Repository::open(cwd).unwrap();
    let file = cwd.join("code.txt");
    let base = "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n";
    for (autocrlf, attrs) in [
        ("false", "*.txt -text\n"),
        ("true", ""),
        ("false", "*.txt text eol=crlf\n"),
    ] {
        git(cwd, &["config", "core.autocrlf", autocrlf]);
        fs::write(cwd.join(".gitattributes"), attrs).unwrap();
        fs::write(&file, base).unwrap();
        git(cwd, &["add", "--", "code.txt"]);
        git(cwd, &["add", "--renormalize", "--", "code.txt"]);
        fs::write(&file, base.replace("two", "TWO")).unwrap();
        let patch = repo
            .inspect_diff(&json!({"kind":"worktree","path":"code.txt"}))
            .unwrap();
        assert_eq!(
            patch["text"],
            git(cwd, &["diff", "--full-index", "--", "code.txt"])
        );
    }
}

#[test]
fn automatic_crlf_preserves_existing_index_crlf_and_nested_attributes() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    git(cwd, &["init", "-b", "main"]);
    git(cwd, &["config", "core.autocrlf", "false"]);
    let dir = cwd.join("src");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("code.txt");
    fs::write(&file, b"old\r\n").unwrap();
    git(cwd, &["add", "src/code.txt"]);
    git(cwd, &["config", "core.autocrlf", "input"]);
    let repo = Repository::open(cwd).unwrap();
    let patch = || {
        repo.inspect_diff(&json!({"kind":"worktree","path":"src/code.txt"}))
            .unwrap()
    };
    fs::write(&file, b"new\r\n").unwrap();
    assert_eq!(
        patch()["text"],
        git(cwd, &["diff", "--full-index", "--", "src/code.txt"])
    );
    let attr = dir.join(".gitattributes");
    fs::write(&attr, "*.txt -diff\n").unwrap();
    git(cwd, &["add", "src/.gitattributes"]);
    fs::remove_file(attr).unwrap();
    assert!(patch()["text"].as_str().unwrap().contains("Binary files"));
}

#[test]
fn config_includes_refresh_on_creation_rewrite_and_branch_switch() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    git(cwd, &["init", "-b", "main"]);
    git(cwd, &["config", "core.autocrlf", "false"]);
    git(
        cwd,
        &["config", "includeIf.onbranch:topic.path", "preview.inc"],
    );
    fs::write(cwd.join("code.txt"), "old\n").unwrap();
    git(cwd, &["add", "--", "code.txt"]);
    fs::write(cwd.join("code.txt"), "new\n").unwrap();
    let repo = Repository::open(cwd).unwrap();
    let req = json!({"kind":"worktree","path":"code.txt"});
    let is_binary = || {
        repo.inspect_diff(&req).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Binary files")
    };
    let include = repo.git_dir.join("preview.inc");
    let attrs = repo.git_dir.join("attrs-A");
    fs::write(&attrs, "*.txt -diff\n").unwrap();
    fs::write(repo.git_dir.join("attrs-B"), "*.txt diff\n").unwrap();
    assert!(!is_binary());
    git(cwd, &["symbolic-ref", "HEAD", "refs/heads/topic"]);
    assert!(!is_binary());
    let contents = format!(
        "[core]\nattributesFile = \"{}\"\n",
        attrs.to_string_lossy().replace('\\', "/")
    );
    fs::write(&include, &contents).unwrap();
    assert!(is_binary());
    let stamp = fs::metadata(&include).unwrap().modified().unwrap();
    fs::write(&include, contents.replace("attrs-A", "attrs-B")).unwrap();
    fs::File::options()
        .write(true)
        .open(&include)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(!is_binary());
    fs::write(&include, contents).unwrap();
    assert!(is_binary());
    git(cwd, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    assert!(!is_binary());
}

#[test]
fn readers_and_preflight_agree_on_clean_filtered_files() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    git(cwd, &["init", "-b", "main"]);
    git(cwd, &["config", "core.autocrlf", "false"]);
    fs::write(cwd.join(".gitattributes"), b"tracked text eol=crlf ident\n").unwrap();
    fs::write(cwd.join("tracked"), b"same\r\n$Id: version-one $\r\n").unwrap();
    git(cwd, &["add", "--", ".gitattributes", "tracked"]);
    git(
        cwd,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "base",
        ],
    );
    let repo = Repository::open(cwd).unwrap();
    fs::write(cwd.join("tracked"), b"same\r\n$Id: version-two $\r\n").unwrap();
    assert!(git(cwd, &["--no-optional-locks", "status", "--porcelain=v2"]).is_empty());
    let expected = repo.state().unwrap();
    assert_eq!(expected["files"], json!([]));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let snapshot = repo.snapshot().unwrap();
                assert_eq!(snapshot["files"], expected["files"]);
                assert_eq!(snapshot["head"], expected["head"]);
            });
        }
    });
    fs::write(cwd.join("tracked"), b"real edit\r\n$Id: version-two $\r\n").unwrap();
    let snapshot = repo.snapshot().unwrap();
    assert_eq!(snapshot["files"], repo.state().unwrap()["files"]);
    assert_eq!(snapshot["files"][0]["workingDir"], "M");
}
