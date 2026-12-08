use crate::{catalog, provider, Result};
use loomgit_core::{transaction, Repository};
use loomgit_forge::PluginEndpoint;
use regex::Regex;
use serde_json::{json, Value};
use std::{path::Path, sync::LazyLock};

fn redact(endpoint: &PluginEndpoint, text: &str) -> String {
    static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?i)(?:\b(?:api[_-]?key|(?:access[_-]?|private[_-]?)?token|password|passwd|secret|client[_-]?secret|authorization)\b["']?\s*(?:=|:|\s)\s*["']?)[^\r\n,;]+|\bsk-[a-z0-9_-]{8,}|(?s:-----BEGIN [^-]*PRIVATE KEY-----.*?(?:-----END [^-]*PRIVATE KEY-----|\z))"#
    ).unwrap()
    });
    SECRETS
        .replace_all(&endpoint.redact(text), "[redacted]")
        .into_owned()
}

fn preview(repo: &Repository, result: &Value) -> Result<Value> {
    let steps = &result["steps"];
    // Never delegate authority to the guest, including a replaced or faulty one.
    for step in steps.as_array().ok_or("缺少计划步骤。")? {
        match step["operation"].as_str() {
            Some(
                "branch" | "switch" | "merge" | "rebase" | "reset-soft" | "cherry-pick" | "revert"
                | "stash" | "stash-pop",
            ) => {}
            Some("commit")
                if step["params"]["stagedOnly"] == true
                    && step["params"]
                        .as_object()
                        .is_some_and(|params| params.len() == 2) => {}
            _ => return Err("辅助插件只允许生成本地操作草案。".into()),
        }
    }
    transaction::preview_plan(repo, steps)
}

pub fn assistant(state: &Path, repo: &Repository, method: &str, params: &Value) -> Result<Value> {
    let _lock = catalog::lock(state)?;
    match method {
        "plugin.install" => {
            let path = params["path"].as_str().ok_or("请选择插件包。")?;
            return catalog::install(state, &repo.cwd, Path::new(path));
        }
        "plugin.uninstall" => {
            let id = params["id"].as_str().ok_or("缺少插件标识。")?;
            return catalog::uninstall(state, &repo.cwd, id);
        }
        "plugin.configureEndpoint" | "plugin.assist" => {}
        _ => return Err("未知插件操作。".into()),
    }
    let plugin = provider(state, &repo.cwd, "loomgit.ai", "ai.assistant")?;
    let dir = state.join("plugins").join(&plugin.manifest.id);
    if method == "plugin.configureEndpoint" {
        return PluginEndpoint::configure(&repo.cwd, &dir, params);
    }
    let endpoint = PluginEndpoint::load(&repo.cwd, &dir)?;
    let task = params["task"].as_str().ok_or("缺少辅助任务。")?;
    let mut input = json!({"task":task,"model":endpoint.model,"provider":endpoint.provider});
    let response = if let Some(completion) = params.get("completion") {
        if endpoint.provider != "vscode" {
            return Err("只允许宿主通道返回补全结果。".into());
        }
        json!(redact(
            &endpoint,
            completion.as_str().ok_or("宿主返回格式错误。")?
        ))
    } else {
        let prompt = params["prompt"].as_str().unwrap_or("");
        if prompt.len() > 8192 || task == "plan" && prompt.trim().is_empty() {
            return Err("请输入有效的辅助请求。".into());
        }
        let context = repo.assistant_context(params)?;
        let mut request = input.clone();
        request["context"] = json!(redact(&endpoint, &context));
        request["prompt"] = json!(redact(&endpoint, prompt));
        let result = plugin.invoke("assist", &request)?;
        if endpoint.provider == "vscode" {
            if !result["hostRequest"]["messages"].is_array() {
                return Err("宿主请求格式错误。".into());
            }
            return Ok(json!({"hostRequest":result["hostRequest"]}));
        }
        endpoint.post(&repo.cwd, &result)?
    };
    if response.to_string().len() > 65536 {
        return Err("辅助响应过长。".into());
    }
    input["response"] = response;
    let result = plugin.invoke("assist", &input)?;
    if task == "plan" {
        preview(repo, &result)
    } else {
        Ok(json!({"text":redact(&endpoint, result["text"].as_str().ok_or("模型响应格式错误。")?)}))
    }
}
