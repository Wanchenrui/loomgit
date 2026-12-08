use crate::{credentials, field, transport, Remote, Result, Tls};
use serde_json::{json, Value};
use std::{fs, path::Path};

/// Credentials are scoped to the origin and the exact CA / proxy configuration.
pub struct PluginEndpoint {
    pub provider: String,
    pub model: String,
    origin: String,
    local_port: Option<u16>,
    tls: Option<Tls>,
    secret: String,
}

impl PluginEndpoint {
    fn parse(repo: &Path, data: &Value) -> Result<Self> {
        let provider = field(data, "provider")?;
        let model = field(data, "model")?;
        if model.len() > 256 || model.chars().any(char::is_control) {
            return Err("模型名称无效。".into());
        }
        let mut endpoint = Self {
            provider: provider.into(),
            model: model.into(),
            origin: String::new(),
            local_port: None,
            tls: None,
            secret: String::new(),
        };
        if provider == "vscode" {
            return Ok(endpoint);
        }
        let origin = field(data, "url")?.trim_end_matches('/');
        match provider {
            "ollama" => {
                let port = origin
                    .strip_prefix("http://127.0.0.1:")
                    .or_else(|| origin.strip_prefix("http://localhost:"))
                    .and_then(|p| p.parse::<u16>().ok())
                    .filter(|p| *p != 0)
                    .ok_or("本地服务仅支持回环地址和明确端口。")?;
                endpoint.origin = format!("http://127.0.0.1:{port}");
                endpoint.local_port = Some(port);
            }
            "openai" => {
                let host = origin
                    .strip_prefix("https://")
                    .filter(|s| !s.contains(['/', '@']))
                    .ok_or("请输入 HTTPS 源地址。")?;
                let remote = Remote::parse(&format!("https://{host}/plugin/service"))?;
                endpoint.origin = format!("https://{}", remote.host);
                let tls = Tls::load(repo, &endpoint.origin)?;
                if tls.insecure {
                    return Err("插件端点必须启用 TLS 证书校验。".into());
                }
                endpoint.tls = Some(tls);
            }
            _ => return Err("未知模型通道。".into()),
        }
        Ok(endpoint)
    }

    pub fn configure(repo: &Path, dir: &Path, data: &Value) -> Result<Value> {
        let endpoint = Self::parse(repo, data)?;
        let mut config =
            json!({"provider":endpoint.provider,"model":endpoint.model,"url":endpoint.origin});
        let public = config.clone();
        let token = data["token"].as_str().unwrap_or("");
        if let Some(tls) = &endpoint.tls {
            config["trust"] = json!(tls.trust);
            if !token.is_empty() {
                let name = loomgit_patch::sha256(endpoint.origin.as_bytes());
                credentials::store(&dir.join(name), &endpoint.origin, &tls.trust, token)?;
                config["authenticated"] = json!(true);
            }
        }
        credentials::write(&dir.join("endpoint.json"), config.to_string().as_bytes())?;
        Ok(public)
    }

    pub fn load(repo: &Path, dir: &Path) -> Result<Self> {
        let bytes = fs::read(dir.join("endpoint.json")).map_err(|_| "请先配置模型端点。")?;
        let config: Value = serde_json::from_slice(&bytes).map_err(|_| "端点配置无效。")?;
        let mut endpoint = Self::parse(repo, &config)?;
        if let Some(tls) = &endpoint.tls {
            if config["trust"] != tls.trust {
                return Err("CA 或代理配置已变化，请重新确认模型端点。".into());
            }
            if config["authenticated"] == true {
                let name = loomgit_patch::sha256(endpoint.origin.as_bytes());
                endpoint.secret = credentials::read(&dir.join(name), &endpoint.origin, &tls.trust)?;
                if endpoint.secret.is_empty() {
                    return Err("请重新保存端点凭据。".into());
                }
            }
        }
        Ok(endpoint)
    }

    pub fn redact(&self, text: &str) -> String {
        transport::redact(text, &self.secret)
    }

    pub fn post(&self, repo: &Path, request: &Value) -> Result<Value> {
        let path = field(request, "path")?;
        transport::same_origin_path(path)?;
        let body = &request["body"];
        if !body.is_object() {
            return Err("插件请求格式无效。".into());
        }
        let response = if let Some(port) = self.local_port {
            transport::post_local(repo, port, path, body)?
        } else {
            let tls = self.tls.as_ref().ok_or("宿主模型不能调用 HTTP 接口。")?;
            transport::request(
                repo,
                tls,
                &format!("{}{path}", self.origin),
                "POST",
                Some(body),
                &self.secret,
            )?
        };
        if !(200..300).contains(&response.status) {
            return Err(format!("插件端点 HTTP {}", response.status));
        }
        let mut value = response.json()?;
        transport::scrub(&mut value, &self.secret);
        Ok(value)
    }
}
