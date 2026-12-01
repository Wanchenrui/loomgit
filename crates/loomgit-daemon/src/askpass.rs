use crate::{secure, NotifyClient};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

const ADDR: &str = "LOOMGIT_ASKPASS_ADDRESS";
const KEY: &str = "LOOMGIT_ASKPASS_KEY";

fn transmit(stream: &mut TcpStream, key: &[u8; 32], data: &Value) -> io::Result<()> {
    let bytes = secure::seal(key, &serde_json::to_vec(data)?)?;
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(&bytes)
}

fn receive(stream: &mut TcpStream, key: &[u8; 32]) -> io::Result<Value> {
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size > 64 * 1024 {
        return Err(io::Error::other("credential frame too large"));
    }
    let mut data = vec![0; size];
    stream.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&secure::open(key, &data)?)?)
}

pub fn entry() -> Option<io::Result<()>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let prompt = match args.as_slice() {
        [mode, prompt] if mode == "--askpass" => prompt,
        [prompt] if env::var_os(ADDR).is_some() && !prompt.starts_with("--") => prompt,
        _ => return None,
    };
    Some((|| {
        let addr: SocketAddr = env::var(ADDR)
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v: &SocketAddr| v.ip().is_loopback())
            .ok_or_else(|| io::Error::other("missing prompt endpoint"))?;
        let key = secure::key_from_hex(&env::var(KEY).unwrap_or_default())?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        stream.set_read_timeout(Some(Duration::from_secs(125)))?;
        transmit(&mut stream, &key, &json!(prompt))?;
        let reply = receive(&mut stream, &key)?;
        let value = reply
            .as_str()
            .ok_or_else(|| io::Error::other("credential prompt cancelled"))?;
        writeln!(io::stdout().lock(), "{value}")
    })())
}

#[derive(Default)]
struct Pending {
    closed: bool,
    requests: HashMap<String, mpsc::Sender<Value>>,
}

#[derive(Default)]
pub(crate) struct Prompts(Mutex<Pending>);

impl Prompts {
    pub(crate) fn close(&self) {
        let mut pending = self.0.lock().unwrap();
        pending.closed = true;
        pending.requests.clear();
    }

    pub(crate) fn answer(&self, id: &str, value: &Value) -> Result<Value, String> {
        if !value.is_null() && !value.is_string() {
            return Err("凭据响应必须是文本或 null。".into());
        }
        let pending = self
            .0
            .lock()
            .unwrap()
            .requests
            .remove(id)
            .ok_or("凭据请求已失效。")?;
        pending
            .send(value.clone())
            .map_err(|_| "凭据请求已关闭。")?;
        Ok(Value::Null)
    }

    fn request(&self, client: &NotifyClient, prompt: &str) -> io::Result<Value> {
        let id = secure::hex(&secure::random::<16>()?);
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = self.0.lock().unwrap();
            if pending.closed {
                return Ok(Value::Null);
            }
            pending.requests.insert(id.clone(), tx);
        }
        client(
            json!({"jsonrpc":"2.0","method":"auth.prompt","params":{"requestId":id,"prompt":loomgit_core::diagnostics::sanitize(prompt)}}),
        );
        let value = rx
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or(Value::Null);
        self.0.lock().unwrap().requests.remove(&id);
        Ok(value)
    }
}

pub(crate) fn with_bridge<T>(
    prompts: Arc<Prompts>,
    client: NotifyClient,
    credential: Option<&Value>,
    run: impl FnOnce() -> T,
) -> Result<T, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let key = secure::random::<32>().map_err(|e| e.to_string())?;
    let exe = env::current_exe()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .into_owned();
    let env = vec![
        ("GIT_ASKPASS".into(), exe.clone()),
        ("SSH_ASKPASS".into(), exe),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        ("DISPLAY".into(), "loomgit".into()),
        (ADDR.into(), address.to_string()),
        (KEY.into(), secure::hex(&key)),
    ];
    let credential = credential.cloned();
    let (stopped, stop) = mpsc::channel();
    thread::spawn(move || {
        for connection in listener.incoming() {
            if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                break;
            }
            let Ok(mut socket) = connection else { break };
            let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
            let Ok(prompt) = receive(&mut socket, &key) else {
                continue;
            };
            let Some(prompt) = prompt.as_str() else {
                continue;
            };
            let field = if prompt.to_ascii_lowercase().contains("username") {
                "username"
            } else {
                "password"
            };
            let preset = credential
                .as_ref()
                .and_then(|c| c.get(field))
                .filter(|v| v.is_string());
            let value = preset
                .cloned()
                .unwrap_or_else(|| prompts.request(&client, prompt).unwrap_or(Value::Null));
            let _ = transmit(&mut socket, &key, &value);
        }
    });
    struct Close(mpsc::Sender<()>, SocketAddr);
    impl Drop for Close {
        fn drop(&mut self) {
            let _ = self.0.send(());
            let _ = TcpStream::connect(self.1);
        }
    }
    let _close = Close(stopped, address);
    Ok(loomgit_core::with_remote_env(env, run))
}
