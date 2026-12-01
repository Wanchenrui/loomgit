use command_group::{CommandGroup, GroupChild};
use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub(super) struct GitOutput {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub overflow: bool,
}

pub(super) fn output(
    command: &mut Command,
    limit: usize,
    timeout: Duration,
) -> io::Result<GitOutput> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut group = command.group();
    #[cfg(windows)]
    group.creation_flags(0x08000000); // CREATE_NO_WINDOW, including Git spawned by the desktop.
    let mut child = group.spawn()?;
    let mut stdout = child.inner().stdout.take().expect("piped stdout");
    let mut stderr = child.inner().stderr.take().expect("piped stderr");
    let (finished, drained) = mpsc::channel();

    thread::scope(|scope| {
        // Hooks and credential helpers can keep either pipe open after Git itself exits.
        let waiter = scope.spawn(move || wait_for_git(child, drained, timeout));
        let notify = command
            .get_current_dir()
            .and_then(crate::transaction::hook_output);
        let errors = scope.spawn(move || match notify {
            Some(notify) => read_hook_output(&mut stderr, notify),
            None => bounded_read(&mut stderr, 64 * 1024),
        });
        let out = bounded_read(&mut stdout, limit);
        let err = errors.join().expect("stderr reader stopped");
        let _ = finished.send(());
        let status = waiter.join().expect("Git waiter stopped")?;
        let (stdout, overflow) = out?;
        Ok(GitOutput {
            code: status.code().unwrap_or(-1),
            stdout,
            stderr: err?.0,
            overflow,
        })
    })
}

fn wait_for_git(
    mut child: GroupChild,
    drained: Receiver<()>,
    timeout: Duration,
) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    if drained.recv_timeout(timeout).is_ok() {
        loop {
            if let Some(status) = child.inner().try_wait()? {
                return Ok(status);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            thread::sleep(remaining.min(Duration::from_millis(3)));
        }
    }
    // Always target the group: the leader may have exited while a descendant owns a pipe.
    if let Err(error) = child.kill() {
        if child.inner().try_wait()?.is_none() {
            return Err(error);
        }
    }
    child.inner().wait()?;
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("Git 命令执行超时（{} ms）。", timeout.as_millis()),
    ))
}

fn read_hook_output(reader: &mut impl Read, notify: impl Fn(&str)) -> io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::new();
    let mut line = Vec::new();
    let mut buffer = [0; 4096];
    let mut total = 0usize;
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        output.extend_from_slice(&buffer[..n.min((64usize * 1024).saturating_sub(total))]);
        total = total.saturating_add(n);
        for &byte in &buffer[..n] {
            if byte == b'\n' {
                notify(String::from_utf8_lossy(&line).trim_end_matches('\r'));
                line.clear();
            } else if line.len() < 8192 {
                line.push(byte);
            }
        }
    }
    if !line.is_empty() {
        notify(&String::from_utf8_lossy(&line));
    }
    Ok((output, total > 65536))
}

fn bounded_read(reader: &mut impl Read, max: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    reader.take(max as u64 + 1).read_to_end(&mut bytes)?;
    let overflow = bytes.len() > max;
    if overflow {
        bytes.truncate(max);
        io::copy(reader, &mut io::sink())?;
    }
    Ok((bytes, overflow))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(role: &str) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "repository::process::tests::process_helper",
            "--nocapture",
        ])
        .env("LOOMGIT_TEST_PROCESS_ROLE", role);
        cmd
    }

    #[test]
    fn process_helper() {
        match std::env::var("LOOMGIT_TEST_PROCESS_ROLE").as_deref() {
            Ok("parent") => {
                helper("holder").spawn().unwrap();
                std::fs::write(
                    std::env::var_os("LOOMGIT_TEST_PARENT_READY").unwrap(),
                    b"ready",
                )
                .unwrap();
            }
            Ok("holder") => thread::sleep(Duration::from_secs(12)),
            _ => {}
        }
    }

    #[test]
    fn timeout_reclaims_pipes_inherited_by_a_descendant() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("parent-ready");
        let mut cmd = helper("parent");
        cmd.env("LOOMGIT_TEST_PARENT_READY", &ready);
        let start = Instant::now();
        let result = output(&mut cmd, 1024, Duration::from_secs(2));
        assert!(ready.exists(), "helper did not launch its descendant");
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::TimedOut));
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "a descendant kept the pipes open"
        );
    }
}
