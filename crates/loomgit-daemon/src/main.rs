use loomgit_daemon::{
    askpass,
    transport::{monitor, Router, MAX_FRAME},
    websocket,
};
use loomgit_protocol::Error;
use serde_json::Value;
use std::{
    io::{self, BufRead, Read, Write},
    sync::{mpsc, Arc},
};

fn send(value: Value) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &value)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn read_frames(mut router: Router) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut data = Vec::new();
    loop {
        data.clear();
        let size = input
            .by_ref()
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut data)?;
        if size == 0 {
            return Ok(());
        }
        if size > MAX_FRAME {
            if data.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            send(Error::new(-32600, "每帧上限为 1 MiB。").response(None))?;
        } else {
            router.frame(&data)?;
        }
    }
}

fn main() -> io::Result<()> {
    if let Some(result) = loomgit_core::rebase::editor_entry() {
        return result;
    }
    if let Some(result) = askpass::entry() {
        return result;
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [mode] if mode == "--stdio" => {}
        [mode, addr] if mode == "--websocket" => return websocket::serve(addr, None),
        [mode, addr, flag, origin] if mode == "--websocket" && flag == "--origin" => {
            return websocket::serve(addr, Some(origin))
        }
        [mode] if mode == "--version" => {
            println!("loomgit-daemon {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        [mode] if mode == "--licenses" => {
            print!(
                "{}",
                include_str!("../../loomgit-patch/Tree-sitter-LICENSE.txt")
            );
            return Ok(());
        }
        [mode] if mode == "--help" || mode == "-h" => {
            println!("loomgit-daemon [--stdio | --websocket 127.0.0.1:0 [--origin http://127.0.0.1:PORT] | --askpass PROMPT | --version | --licenses]");
            return Ok(());
        }
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "未知启动选项")),
    }
    let (finished, reports) = mpsc::channel();
    let router = Router::new(Arc::new(send), finished.clone());
    monitor(&finished, move || read_frames(router));
    drop(finished);
    for result in reports {
        result?;
    }
    Ok(())
}
