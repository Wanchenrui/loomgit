use crate::{git, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
};

pub(crate) struct Remote {
    pub host: String,
    pub project: String,
}

impl Remote {
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        if raw.contains(['?', '#', '\\']) || raw.chars().any(char::is_control) {
            return Err("Invalid forge remote URL".into());
        }
        let (host, path) = if let Some((scheme, address)) = raw.split_once("://") {
            if !matches!(scheme, "https" | "ssh") {
                return Err("Expected HTTPS or SSH origin".into());
            }
            let (authority, path) = address.split_once('/').ok_or("Missing remote project")?;
            (authority.rsplit('@').next().unwrap_or(""), path)
        } else {
            let address = raw.rsplit('@').next().unwrap_or("");
            address
                .split_once(':')
                .ok_or("Local remote has no forge provider")?
        };
        let host = host.to_ascii_lowercase();
        let dns = if host.starts_with('[') {
            let end = host.find(']').ok_or("Invalid IPv6 address")?;
            host[1..end]
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| "Invalid IPv6 address")?;
            let suffix = &host[end + 1..];
            if !suffix.is_empty() {
                port(suffix.strip_prefix(':').ok_or("Invalid host")?)?;
            }
            "ipv6"
        } else if let Some((name, number)) = host.split_once(':') {
            port(number)?;
            name
        } else {
            &host
        };
        if dns.is_empty()
            || !dns
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err("Invalid forge hostname".into());
        }
        let project = path
            .trim_end_matches('/')
            .strip_suffix(".git")
            .unwrap_or(path.trim_end_matches('/'));
        if project.split('/').count() < 2
            || project
                .split('/')
                .any(|p| p.is_empty() || matches!(p, "." | "..") || p.contains('%'))
        {
            return Err("Invalid remote project".into());
        }
        Ok(Self {
            host,
            project: project.into(),
        })
    }
}

fn port(p: &str) -> Result<()> {
    if p.parse::<u16>().unwrap_or(0) == 0 {
        return Err("Invalid HTTPS port".into());
    }
    Ok(())
}

pub(crate) fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

pub(crate) struct Tls {
    pub ca: Option<String>,
    pub insecure: bool,
    pub proxy: Option<String>,
    pub bundle: Option<tempfile::TempPath>,
    pub trust: String,
}

impl Tls {
    pub fn load(repo: &Path, url: &str) -> Result<Self> {
        let matched = |key: &str| git(repo, &["config", "--get-urlmatch", key, url]).ok();
        let ca = env::var("GIT_SSL_CAINFO")
            .ok()
            .or_else(|| {
                git(
                    repo,
                    &["config", "--path", "--get-urlmatch", "http.sslCAInfo", url],
                )
                .ok()
            })
            .filter(|v| !v.is_empty());
        let insecure = match matched("http.sslVerify")
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("false" | "no" | "off" | "0") => true,
            Some("true" | "yes" | "on" | "1" | "") | None => false,
            _ => return Err("Invalid http.sslVerify value".into()),
        };
        let proxy = matched("https.proxy").or_else(|| matched("http.proxy"));
        let mut bundle = None;
        let mut ca_hash = None;
        if let Some(source) = &ca {
            // Capture only public PEM certificates. Curl and Git must use the bytes
            // approved with the credential even if the source file is replaced.
            let mut bytes = Vec::new();
            std::fs::File::open(repo.join(source))
                .and_then(|file| file.take(8_388_609).read_to_end(&mut bytes))
                .map_err(|e| format!("Cannot read http.sslCAInfo: {e}"))?;
            if bytes.len() > 8_388_608 {
                return Err("CA bundle exceeds 8 MiB".into());
            }
            let input = std::str::from_utf8(&bytes).map_err(|_| "Expected a PEM CA bundle")?;
            let mut pem = String::new();
            const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
            const END: &str = "-----END CERTIFICATE-----";
            for block in input.split(BEGIN).skip(1) {
                let (body, _) = block.split_once(END).ok_or("Incomplete PEM certificate")?;
                if !body.bytes().all(|b| {
                    b.is_ascii_whitespace()
                        || b.is_ascii_alphanumeric()
                        || matches!(b, b'+' | b'/' | b'=')
                }) {
                    return Err("Invalid PEM certificate".into());
                }
                pem.push_str(BEGIN);
                pem.push('\n');
                pem.push_str(body.trim());
                pem.push('\n');
                pem.push_str(END);
                pem.push('\n');
            }
            if pem.is_empty() {
                return Err("Expected a PEM CA bundle".into());
            }
            ca_hash = Some(loomgit_patch::sha256(&bytes));
            let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
            file.write_all(pem.as_bytes()).map_err(|e| e.to_string())?;
            bundle = Some(file.into_temp_path());
        }
        let trust =
            loomgit_patch::sha256(json!([ca, ca_hash, insecure, proxy]).to_string().as_bytes());
        Ok(Self {
            ca,
            insecure,
            proxy,
            bundle,
            trust,
        })
    }
}

// Quotes curl config values. The config, including credentials, only exists on stdin.
fn option(config: &mut String, name: &str, value: &str) -> Result<()> {
    if value.chars().any(char::is_control) {
        return Err("Invalid control character in request".into());
    }
    config.push_str(name);
    config.push_str(" = \"");
    config.push_str(&value.replace('\\', "\\\\").replace('"', "\\\""));
    config.push_str("\"\n");
    Ok(())
}

pub(crate) fn same_origin_path(path: &str) -> Result<()> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == '#')
    {
        return Err("Expected same-origin absolute API path".into());
    }
    Ok(())
}

pub(crate) struct Response {
    pub status: u16,
    pub body: String,
    pub redirect: String,
}
impl Response {
    pub fn checked(self, secret: &str) -> Result<Self> {
        if !(200..300).contains(&self.status) {
            let message = if let Ok(mut value) = serde_json::from_str::<Value>(&self.body) {
                scrub(&mut value, secret);
                value.to_string()
            } else {
                redact(&self.body, secret)
            };
            return Err(format!(
                "Forge HTTP {}: {}",
                self.status,
                message.chars().take(2000).collect::<String>()
            ));
        }
        Ok(self)
    }
    pub fn json(self) -> Result<Value> {
        if self.body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&self.body).map_err(|_| "Invalid JSON in forge response".into())
    }
}

pub(crate) fn request(
    cwd: &Path,
    tls: &Tls,
    url: &str,
    method: &str,
    body: Option<&Value>,
    token: &str,
) -> Result<Response> {
    if !url.starts_with("https://")
        || !matches!(method, "GET" | "POST" | "PATCH" | "PUT" | "DELETE")
    {
        return Err("Invalid HTTPS request".into());
    }
    send(cwd, tls, url, method, body, token)
}

pub(super) fn post_local(cwd: &Path, port: u16, path: &str, body: &Value) -> Result<Response> {
    same_origin_path(path)?;
    let local = Tls {
        ca: None,
        insecure: false,
        proxy: Some(String::new()),
        bundle: None,
        trust: String::new(),
    };
    send(
        cwd,
        &local,
        &format!("http://127.0.0.1:{port}{path}"),
        "POST",
        Some(body),
        "",
    )
}

fn send(
    cwd: &Path,
    tls: &Tls,
    url: &str,
    method: &str,
    body: Option<&Value>,
    token: &str,
) -> Result<Response> {
    let mut config = String::new();
    option(&mut config, "url", url)?;
    option(&mut config, "request", method)?;
    option(&mut config, "header", "Accept: application/json")?;
    option(
        &mut config,
        "user-agent",
        concat!("LoomGit/", env!("CARGO_PKG_VERSION")),
    )?;
    if !token.is_empty() {
        option(
            &mut config,
            "header",
            &format!("Authorization: Bearer {token}"),
        )?;
    }
    if let Some(file) = &tls.bundle {
        option(&mut config, "cacert", &file.to_string_lossy())?;
        // Private CAs may publish no CRL. Schannel still verifies the chain,
        // hostname, dates and every available revocation result.
        #[cfg(windows)]
        config.push_str("ssl-revoke-best-effort\n");
    }
    if let Some(proxy) = &tls.proxy {
        option(&mut config, "proxy", proxy)?;
    }
    if tls.insecure {
        config.push_str("insecure\n");
    }
    if let Some(value) = body {
        option(&mut config, "header", "Content-Type: application/json")?;
        option(&mut config, "data-binary", &value.to_string())?;
    }
    #[cfg(windows)]
    let program = PathBuf::from(env::var_os("SystemRoot").ok_or("Missing SystemRoot")?)
        .join("System32/curl.exe");
    #[cfg(not(windows))]
    let program = PathBuf::from("curl");
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(cwd)
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--globoff",
            "--proto",
            if url.starts_with("https://") {
                "=https"
            } else {
                "=http"
            },
            "--connect-timeout",
            "10",
            "--max-time",
            "35",
            "--max-filesize",
            "8388608",
            "--write-out",
            "\n%{http_code}\n%{redirect_url}",
            "--config",
            "-",
        ])
        .env_remove("SSLKEYLOGFILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("System HTTPS transport (curl): {e}"))?;
    let write = child.stdin.take().unwrap().write_all(config.as_bytes());
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(redact(&String::from_utf8_lossy(&out.stderr), token));
    }
    write.map_err(|e| e.to_string())?;
    let output = String::from_utf8_lossy(&out.stdout);
    let (remaining, redirect) = output
        .rsplit_once('\n')
        .ok_or("Invalid HTTPS transport response")?;
    let (body, status) = remaining.rsplit_once('\n').ok_or("Missing HTTPS status")?;
    Ok(Response {
        status: status.parse().map_err(|_| "Invalid HTTP status")?,
        body: body.into(),
        redirect: redirect.into(),
    })
}

pub fn redact(text: &str, secret: &str) -> String {
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:github_pat_|gh[pousr]_|glpat-)[a-z0-9_.-]+|(?:bearer|basic)\s+[a-z0-9._~+/=-]+|(?:https?|ssh)://[^\s/@]+@|(?:access_token|private_token|client_secret|token|signature|sig)=[^&\s"']+"#).unwrap()
    });
    let text = if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "[redacted]")
    };
    TOKENS.replace_all(&text, "[redacted]").into_owned()
}

pub(crate) fn scrub(value: &mut Value, secret: &str) {
    match value {
        Value::String(s) => *s = redact(s, secret),
        Value::Array(list) => {
            for item in list {
                scrub(item, secret)
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if matches!(
                    key.to_ascii_lowercase().as_str(),
                    "token"
                        | "private_token"
                        | "access_token"
                        | "authorization"
                        | "client_secret"
                        | "refresh_token"
                        | "password"
                ) {
                    *item = json!("[redacted]");
                } else {
                    scrub(item, secret)
                }
            }
        }
        _ => (),
    }
}
