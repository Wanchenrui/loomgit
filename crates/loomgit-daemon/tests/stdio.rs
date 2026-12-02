use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn stdio_correlates_responses_and_drains_on_eof() {
    let mut daemon = Command::new(
        std::env::var_os("LOOMGIT_DAEMON")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_loomgit-daemon").into()),
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let mut input = daemon.stdin.take().unwrap();
    writeln!(input, "invalid").unwrap();
    writeln!(input, "{}", "x".repeat(1024 * 1024)).unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","method":"initialize"}}"#).unwrap();
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","id":"read","method":"initialize"}}"#
    )
    .unwrap();
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","id":"unknown","method":"unknown"}}"#
    )
    .unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":3,"method":"repository.snapshot","params":{{"repoPath":"unopened"}}}}"#).unwrap();
    drop(input);
    let output = daemon.wait_with_output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let frames: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(frames.len(), 5);
    assert!(frames.iter().any(|r| r["error"]["code"] == -32700));
    assert!(frames.iter().any(|r| r["error"]["code"] == -32600));
    assert!(frames
        .iter()
        .any(|r| r["id"] == "read" && r["result"]["name"] == "loomgit-daemon"));
    assert!(frames
        .iter()
        .any(|r| r["id"] == "unknown" && r["error"]["code"] == -32601));
    assert!(frames
        .iter()
        .any(|r| r["id"] == 3 && r["error"]["code"] == -32001));
}

#[test]
fn broken_stdout_fails_with_stdin_still_open() {
    let mut daemon = Command::new(
        std::env::var_os("LOOMGIT_DAEMON")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_loomgit-daemon").into()),
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    let mut input = daemon.stdin.take().unwrap();
    drop(daemon.stdout.take());
    writeln!(input, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize"}}"#).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(status) = daemon.try_wait().unwrap() {
            assert!(!status.success());
            return;
        }
        if std::time::Instant::now() >= deadline {
            daemon.kill().unwrap();
            daemon.wait().unwrap();
            panic!("daemon did not exit after its output pipe closed");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
