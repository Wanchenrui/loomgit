mod credentials;
mod endpoint;
mod github;
mod gitlab;
mod local;
mod transport;

pub use endpoint::PluginEndpoint;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub use transport::redact;
use transport::{encode, Remote, Response, Tls};
pub type Result<T> = std::result::Result<T, String>;

pub trait ForgeProvider {
    fn call(&self, method: &str, params: &Value) -> Result<Value>;
}

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    git_env(cwd, args, None)
}

fn git_env(cwd: &Path, args: &[&str], auth: Option<(&str, Option<&str>)>) -> Result<String> {
    let mut cmd = Command::new("git");
    if let Some((value, proxy)) = auth {
        cmd.env("LOOMGIT_FORGE_HTTP", value)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            );
        if let Some(proxy) = proxy {
            cmd.env("LOOMGIT_FORGE_PROXY", proxy);
        }
        for key in [
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_SSL_CAINFO",
            "GIT_SSL_NO_VERIFY",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
        ] {
            cmd.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .current_dir(cwd)
        .arg("--no-optional-locks")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(redact(
            String::from_utf8_lossy(&out.stderr).trim(),
            auth.map_or("", |(header, _)| header),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\r', '\n'])
        .into())
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing {key}"))
}
fn ident(v: &Value, key: &str) -> Result<u64> {
    v[key]
        .as_u64()
        .or_else(|| v[key].as_str()?.parse().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| format!("Invalid {key}"))
}
fn sha(v: &Value) -> Result<&str> {
    let value = field(v, "sha")?;
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid reviewed commit SHA".into());
    }
    Ok(value)
}
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

struct Client<'a> {
    cwd: &'a Path,
    max_pages: u64,
    remote: String,
    host: String,
    project: String,
    provider: String,
    origin: String,
    api: String,
    repo_api: String,
    mapping: PathBuf,
    credential: PathBuf,
    scope: String,
    tls: Tls,
    token: String,
}
impl<'a> Client<'a> {
    fn new(cwd: &'a Path, state: &Path, p: &Value) -> Result<Self> {
        let remote = p["remote"].as_str().unwrap_or("origin");
        if remote.is_empty() || remote.starts_with('-') || remote.chars().any(char::is_control) {
            return Err("Invalid remote".into());
        }
        let remote_url = git(cwd, &["remote", "get-url", "--", remote])?;
        let Remote { host, project } = Remote::parse(&remote_url)?;
        let origin = format!("https://{host}");
        let mapping = state
            .join("forge/hosts")
            .join(loomgit_patch::sha256(origin.as_bytes()));
        let provider = match host.as_str() {
            "github.com" => "github".into(),
            "gitlab.com" => "gitlab".into(),
            _ => match fs::read_to_string(&mapping) {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e.to_string()),
            },
        };
        let scope = format!("{provider} {origin}");
        let credential = state
            .join("forge/credentials")
            .join(loomgit_patch::sha256(scope.as_bytes()));
        let tls = Tls::load(cwd, &format!("{origin}/{project}.git"))?;
        let token = credentials::read(&credential, &scope, &tls.trust)?;
        let api = if provider == "github" && host == "github.com" {
            "https://api.github.com".to_string()
        } else {
            format!(
                "{origin}/api/{}",
                if provider == "github" { "v3" } else { "v4" }
            )
        };
        let repo_api = if provider == "github" {
            format!(
                "{api}/repos/{}",
                project.split('/').map(encode).collect::<Vec<_>>().join("/")
            )
        } else {
            format!("{api}/projects/{}", encode(&project))
        };
        Ok(Self {
            cwd,
            max_pages: p["maxPages"].as_u64().unwrap_or(1).clamp(1, 10),
            remote: remote.into(),
            host,
            project,
            provider,
            origin,
            api,
            repo_api,
            mapping,
            credential,
            scope,
            tls,
            token,
        })
    }
    fn gh(&self) -> bool {
        self.provider == "github"
    }
    fn raw(&self, url: &str, method: &str, body: Option<&Value>) -> Result<Response> {
        transport::request(self.cwd, &self.tls, url, method, body, &self.token)
    }
    fn rest(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        self.raw(&format!("{}{path}", self.repo_api), method, body)?
            .checked(&self.token)?
            .json()
    }
    fn get(&self, path: &str) -> Result<Value> {
        self.rest("GET", path, None)
    }
    fn pages(&self, path: &str, key: Option<&str>) -> Result<Vec<Value>> {
        self.read_pages(path, key, self.max_pages, false)
    }

    // A partial list is suitable for display, but must never authorize a merge.
    fn check_pages(&self, path: &str, key: Option<&str>) -> Result<Vec<Value>> {
        self.read_pages(path, key, 10, true)
    }

    fn read_pages(
        &self,
        path: &str,
        key: Option<&str>,
        limit: u64,
        complete: bool,
    ) -> Result<Vec<Value>> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut all = Vec::new();
        for page in 1..=limit {
            let value = self.get(&format!("{path}{separator}per_page=100&page={page}"))?;
            let items = key
                .map_or(&value, |k| &value[k])
                .as_array()
                .ok_or("Invalid forge list response")?;
            all.extend(items.iter().cloned());
            if items.len() < 100 {
                if complete
                    && value["total_count"]
                        .as_u64()
                        .is_some_and(|n| n > all.len() as u64)
                {
                    return Err("Incomplete forge protection data".into());
                }
                return Ok(all);
            }
        }
        if complete {
            return Err("Forge protection data exceeds the verification page limit".into());
        }
        Ok(all)
    }
    fn maybe(&self, path: &str) -> Result<Value> {
        let r = self.raw(&format!("{}{path}", self.repo_api), "GET", None)?;
        if r.status == 404 {
            return Ok(Value::Null);
        }
        r.checked(&self.token)?.json()
    }
    fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let url = if self.host == "github.com" {
            format!("{}/graphql", self.api)
        } else {
            format!("{}/api/graphql", self.origin)
        };
        let val = self
            .raw(
                &url,
                "POST",
                Some(&json!({"query":query,"variables":variables})),
            )?
            .checked(&self.token)?
            .json()?;
        if let Some(error) = list(&val["errors"]).next() {
            return Err(redact(&error.to_string(), &self.token));
        }
        Ok(val["data"].clone())
    }
    fn req_path(&self, id: u64) -> String {
        format!(
            "/{}/{id}",
            if self.gh() { "pulls" } else { "merge_requests" }
        )
    }
    fn summary(&self, v: &Value) -> Value {
        if self.gh() {
            json!({"id":v["number"],"title":v["title"],"body":v["body"],"head":v["head"]["ref"],"base":v["base"]["ref"],"sha":v["head"]["sha"],"state":v["state"],"url":v["html_url"],"draft":v["draft"],"ci":v["mergeable_state"]})
        } else {
            json!({"id":v["iid"],"title":v["title"],"body":v["description"],"head":v["source_branch"],"base":v["target_branch"],"sha":v["sha"],"state":v["state"],"url":v["web_url"],"draft":v["draft"],"ci":v["head_pipeline"]["status"]})
        }
    }
    fn list_requests(&self, p: &Value) -> Result<Value> {
        let mut url = if self.gh() {
            "/pulls"
        } else {
            "/merge_requests?scope=all"
        }
        .to_owned();
        let default = if self.gh() { "open" } else { "opened" };
        let state = match p["state"].as_str() {
            Some("open" | "opened") | None => default,
            Some(s) => s,
        };
        if !(state == "all" && !self.gh()) {
            let separator = if self.gh() { '?' } else { '&' };
            url += &format!("{separator}state={}", encode(state));
        }
        if let Some(h) = p["head"].as_str() {
            let owner = self.project.split('/').next().unwrap_or("");
            url += &if self.gh() {
                format!("&head={}", encode(&format!("{owner}:{h}")))
            } else {
                format!("&source_branch={}", encode(h))
            };
        }
        let page = p["page"].as_u64().unwrap_or(1).max(1);
        let per_page = p["perPage"].as_u64().unwrap_or(100).clamp(1, 100);
        let rows = self.get(&format!("{url}&per_page={per_page}&page={page}"))?;
        Ok(
            json!({"requests":list(&rows).map(|v|self.summary(v)).collect::<Vec<_>>(),"page":page,"perPage":per_page,"hasMore":list(&rows).count() as u64 >= per_page}),
        )
    }
    fn create(&self, p: &Value) -> Result<Value> {
        let (head, base, title) = (field(p, "head")?, field(p, "base")?, field(p, "title")?);
        let fallback = local::template(self)?;
        let body = p["body"].as_str().unwrap_or(&fallback);
        let request = if self.gh() {
            json!({"head":head,"base":base,"title":title,"body":body,"draft":p["draft"]==true})
        } else {
            json!({"source_branch":head,"target_branch":base,"title":if p["draft"]==true && !title.starts_with("Draft: "){format!("Draft: {title}")}else{title.to_owned()},"description":body,"squash":p["squash"]==true,"remove_source_branch":p["removeSourceBranch"]==true})
        };
        let response = self.rest(
            "POST",
            if self.gh() {
                "/pulls"
            } else {
                "/merge_requests"
            },
            Some(&request),
        )?;
        Ok(self.summary(&response))
    }
}
impl ForgeProvider for Client<'_> {
    fn call(&self, method: &str, p: &Value) -> Result<Value> {
        match method {
            "forge.status" => return local::status(self),
            "forge.configureHost" => {
                let provider = field(p, "provider")?;
                if !matches!(provider, "github" | "gitlab")
                    || (self.host == "github.com" && provider != "github")
                    || (self.host == "gitlab.com" && provider != "gitlab")
                {
                    return Err("Invalid forge provider".into());
                }
                credentials::write(&self.mapping, provider.as_bytes())?;
                return Ok(json!({"provider":provider,"host":self.host}));
            }
            _ => (),
        }
        if !matches!(self.provider.as_str(), "github" | "gitlab") {
            return Err("Choose GitHub or GitLab for this remote host".into());
        }
        match method {
            "forge.authSave" => {
                credentials::store(
                    &self.credential,
                    &self.scope,
                    &self.tls.trust,
                    field(p, "token")?,
                )?;
                Ok(json!({"authenticated":true}))
            }
            "forge.authLogout" => {
                match fs::remove_file(&self.credential) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                    _ => (),
                }
                Ok(json!({"authenticated":false}))
            }
            "forge.listRequests" => self.list_requests(p),
            "forge.createRequest" => self.create(p),
            "forge.syncStack" => local::sync_stack(self, p),
            "forge.checkoutRequest" => local::checkout(self, p),
            "forge.applySuggestion" => {
                let end = ident(p, "line")? as usize;
                let start = p["startLine"].as_u64().unwrap_or(end as u64) as usize;
                let repo = loomgit_core::Repository::open(self.cwd)?;
                repo.apply_review_suggestion(
                    field(p, "path")?,
                    sha(p)?,
                    start,
                    end,
                    p["suggestion"].as_str().ok_or("Missing suggestion")?,
                )
            }
            _ if self.gh() => github::call(self, method, p),
            _ => gitlab::call(self, method, p),
        }
    }
}

pub fn dispatch(cwd: &Path, state_dir: &Path, method: &str, params: &Value) -> Result<Value> {
    let c = Client::new(cwd, state_dir, params).map_err(|e| redact(&e, ""))?;
    let mut result = c.call(method, params).map_err(|e| redact(&e, &c.token))?;
    transport::scrub(&mut result, &c.token);
    Ok(result)
}

pub fn plugin_http(cwd: &Path, state_dir: &Path, domains: &[String], req: &Value) -> Result<Value> {
    let c = Client::new(cwd, state_dir, &Value::Null)?;
    if !domains
        .iter()
        .any(|s| s == &c.origin || s.eq_ignore_ascii_case(&c.host))
    {
        return Err("Plugin cannot access this remote".into());
    }
    let path = field(req, "path")?;
    transport::same_origin_path(path)?;
    let mut result = c
        .raw(
            &format!("{}{path}", c.origin),
            field(req, "method")?,
            req.get("body"),
        )?
        .checked(&c.token)?
        .json()?;
    transport::scrub(&mut result, &c.token);
    Ok(result)
}
