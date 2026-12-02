use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader},
    net::TcpStream,
    process::{Command, Stdio},
    time::Duration,
};
use tungstenite::{
    client::{client, IntoClientRequest},
    http::HeaderValue,
    Message,
};

#[test]
fn encrypted_session_checks_origin_bearer_and_allows_one_upgrade() {
    let origin = "http://127.0.0.1:8181";
    let mut child = Command::new(
        std::env::var_os("LOOMGIT_DAEMON")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_loomgit-daemon").into()),
    )
    .args(["--websocket", "127.0.0.1:0", "--origin", origin])
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let hello: Value = serde_json::from_str(&line).unwrap();
    let address = format!("127.0.0.1:{}", hello["port"].as_u64().unwrap());
    let token = hello["token"].as_str().unwrap();
    let hex = hello["key"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    assert_ne!(token, hex);
    let connect = |token: &str, origin: &str| {
        let mut request = format!("ws://{address}/rpc").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("origin", HeaderValue::from_str(origin).unwrap());
        request.headers_mut().insert(
            "sec-websocket-protocol",
            HeaderValue::from_str(&format!("loomgit.{token}")).unwrap(),
        );
        let stream = TcpStream::connect(&address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        client(request, stream)
    };
    assert!(connect(token, "null").is_err());
    assert!(connect("incorrect", origin).is_err());
    let (mut ws, response) = connect(token, origin).unwrap();
    assert_eq!(
        response.headers()["sec-websocket-protocol"],
        format!("loomgit.{token}")
    );
    let key: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
    let mut iv = [0; 12];
    getrandom::fill(&mut iv).unwrap();
    let request = json!({"jsonrpc":"2.0","id":7,"method":"initialize"}).to_string();
    let mut frame = iv.to_vec();
    frame.extend(
        cipher
            .encrypt(Nonce::from_slice(&iv), request.as_bytes())
            .unwrap(),
    );
    ws.send(Message::Binary(frame.into())).unwrap();
    let data = ws.read().unwrap().into_data();
    let reply: Value = serde_json::from_slice(
        &cipher
            .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
            .unwrap(),
    )
    .unwrap();
    assert_eq!(reply["id"], 7);
    assert_eq!(reply["result"]["name"], "loomgit-daemon");
    assert!(TcpStream::connect(&address).is_err());
    ws.close(None).unwrap();
    assert!(child.wait().unwrap().success());
}
