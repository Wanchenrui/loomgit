use crate::{
    secure,
    transport::{Router, MAX_FRAME},
};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    net::{SocketAddr, TcpListener},
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};
use tungstenite::{
    accept_hdr_with_config,
    handshake::server::{Request, Response},
    http::{HeaderValue, StatusCode},
    protocol::WebSocketConfig,
    Error, Message,
};

fn loopback_origin(value: &str) -> bool {
    value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
        .and_then(|host| host.parse::<SocketAddr>().ok())
        .is_some_and(|addr| addr.ip().is_loopback() && addr.port() != 0)
}

fn would_block(error: &Error) -> bool {
    matches!(error, Error::Io(e) if e.kind() == io::ErrorKind::WouldBlock)
}

pub fn serve(address: &str, expected_origin: Option<&str>) -> io::Result<()> {
    let address = address.parse::<SocketAddr>().map_err(io::Error::other)?;
    if !address.ip().is_loopback() {
        return Err(io::Error::other("仅允许回环地址"));
    }
    let listener = TcpListener::bind(address)?;
    let bound = listener.local_addr()?;
    let default_origin = format!("http://{bound}");
    let origin = expected_origin.unwrap_or(&default_origin);
    if !loopback_origin(origin) {
        return Err(io::Error::other("宿主需要提供精确的回环 Origin"));
    }
    let token = secure::hex(&secure::random::<32>()?);
    let key = secure::random::<32>()?;
    let protocol = format!("loomgit.{token}");
    let authorization = format!("Bearer {token}");
    let host = bound.to_string();
    {
        let mut stdout = io::stdout().lock();
        writeln!(
            stdout,
            "{}",
            json!({"port":bound.port(),"token":token,"key":secure::hex(&key),"origin":origin,"cipher":"AES-256-GCM"})
        )?;
        stdout.flush()?;
    }
    let mut socket = loop {
        let (stream, peer) = listener.accept()?;
        if !peer.ip().is_loopback() {
            continue;
        }
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let handshake = |req: &Request, mut response: Response| {
            let header = |name: &str| req.headers().get(name).and_then(|h| h.to_str().ok());
            let subprotocol = header("sec-websocket-protocol") == Some(&protocol);
            if req.uri().path_and_query().map(|p| p.as_str()) != Some("/rpc")
                || header("host") != Some(&host)
                || header("origin") != Some(origin)
                || !(subprotocol || header("authorization") == Some(&authorization))
            {
                return Err(tungstenite::http::Response::builder()
                    .status(StatusCode::FORBIDDEN)
                    .body(Some("forbidden".into()))
                    .unwrap());
            }
            if subprotocol {
                response.headers_mut().insert(
                    "sec-websocket-protocol",
                    HeaderValue::from_str(&protocol).unwrap(),
                );
            }
            Ok(response)
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME + 28))
            .max_frame_size(Some(MAX_FRAME + 28));
        if let Ok(socket) = accept_hdr_with_config(stream, handshake, Some(config)) {
            break socket;
        }
    };
    drop(listener);
    socket.get_ref().set_nonblocking(true)?;
    socket.get_ref().set_nodelay(true)?;
    let (output, input) = mpsc::channel::<Value>();
    let (finished, reports) = mpsc::channel();
    let mut router = Router::new(
        Arc::new(move |value| {
            output
                .send(value)
                .map_err(|_| io::Error::other("websocket closed"))
        }),
        finished,
    );
    let session = (|| -> io::Result<()> {
        loop {
            if let Ok(result) = reports.try_recv() {
                result?;
            }
            let mut active = false;
            match socket.read() {
                Ok(Message::Binary(frame)) => {
                    router.frame(&secure::open(&key, &frame)?)?;
                    active = true;
                }
                Ok(Message::Close(_)) | Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                    break
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                Ok(_) => return Err(io::Error::other("需要加密的二进制帧")),
                Err(e) if would_block(&e) => {}
                Err(e) => return Err(io::Error::other(e)),
            }
            if let Ok(value) = input.try_recv() {
                let data = secure::seal(&key, &serde_json::to_vec(&value)?)?;
                // tungstenite retains the buffered frame if the OS send buffer is full.
                if let Err(e) = socket.write(Message::Binary(data.into())) {
                    if !would_block(&e) {
                        return Err(io::Error::other(e));
                    }
                }
                active = true;
            }
            if let Err(e) = socket.flush() {
                if !would_block(&e) {
                    return Err(io::Error::other(e));
                }
            }
            if !active {
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    })();
    let _ = socket.flush();
    drop(router);
    drop(input);
    for _ in reports {}
    session
}
