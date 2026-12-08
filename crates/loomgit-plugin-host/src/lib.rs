mod assistant;
mod catalog;
pub use assistant::assistant;
mod sandbox;

use catalog::{discover, Plugin};
pub use catalog::{list, toggle};
use regex::Regex;
use sandbox::Sandbox;
use serde_json::{json, Value};
use std::{cmp::Ordering, collections::BTreeMap, path::Path, sync::OnceLock};

type Result<T> = std::result::Result<T, String>;
type Key = (String, String);
type Rows = BTreeMap<Key, Vec<String>>;

pub fn matches_path(state: &Path, repo: &Path, path: &str) -> Result<bool> {
    // With only the bundled plugin, unrelated diffs never parse a manifest or load Wasm.
    let bundled = [".ioc", ".scfg", ".cproject", ".project", ".uvprojx"];
    let name = path.to_ascii_lowercase();
    if !bundled.iter().any(|s| name.ends_with(s))
        && !repo.join(".loomgit").is_dir()
        && !state.join("plugins").is_dir()
    {
        return Ok(false);
    }
    Ok(discover(state, repo)?.iter().any(|p| p.matches(path)))
}

fn decode(bytes: &[u8]) -> Result<String> {
    if bytes.len() > sandbox::MEMORY / 4 {
        return Err("插件输入超出上限。".into());
    }
    static ENCODING: OnceLock<Regex> = OnceLock::new();
    let declaration = ENCODING.get_or_init(|| {
        Regex::new(r#"(?i)^\s*<\?xml[^?>]*\bencoding\s*=\s*["']([a-z0-9_.-]+)["']"#).unwrap()
    });
    let header = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]);
    let declared = declaration
        .captures(&header)
        .and_then(|c| c.get(1))
        .map(|s| s.as_str());
    let encoding = loomgit_patch::encoding(bytes, declared)?;
    encoding
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(|s| s.into_owned())
        .ok_or_else(|| "配置文件编码与原始字节不匹配。".into())
}

fn declarative(plugin: &Plugin, text: &str) -> Result<Vec<(String, String, String)>> {
    let rules = &plugin.manifest.rules;
    let ignores = rules
        .ignore
        .iter()
        .map(|s| Regex::new(s))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let groups = rules
        .groups
        .iter()
        .map(|g| Regex::new(&g.pattern).map(|r| (&g.name, r)))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let separator = rules.separator.as_deref().unwrap_or("=");
    if separator.is_empty() {
        return Err("插件键值分隔符不能为空。".into());
    }
    let mut rows = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', '!']) {
            continue;
        }
        let (key, value) = line.split_once(separator).ok_or("配置项缺少分隔符")?;
        let key = key.trim();
        if ignores.iter().any(|r| r.is_match(key)) {
            continue;
        }
        let group = groups
            .iter()
            .find(|(_, r)| r.is_match(key))
            .map(|(g, _)| g.as_str())
            .unwrap_or("工程配置");
        rows.push((group.into(), key.into(), value.trim().into()));
    }
    Ok(rows)
}

fn normalize(plugin: &Plugin, path: &str, text: &str) -> Result<Rows> {
    let rows = if plugin.manifest.wasm.is_some() {
        let result = plugin.invoke("normalize_diff", &json!({"path":path,"text":text}))?;
        serde_json::from_value(result).map_err(|e| e.to_string())?
    } else {
        declarative(plugin, text)?
    };
    let mut map = Rows::new();
    for (group, key, value) in rows {
        map.entry((group, key)).or_default().push(value);
    }
    for values in map.values_mut() {
        values.sort();
    }
    Ok(map)
}

fn natural(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let digit = a.as_bytes()[0].is_ascii_digit();
        if digit != b.as_bytes()[0].is_ascii_digit() {
            return a.as_bytes()[0].cmp(&b.as_bytes()[0]);
        }
        let len = |s: &str| {
            s.bytes()
                .take_while(|c| c.is_ascii_digit() == digit)
                .count()
        };
        let (x, rest_a) = a.split_at(len(a));
        let (y, rest_b) = b.split_at(len(b));
        let order = if digit {
            let (m, n) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            m.len()
                .cmp(&n.len())
                .then_with(|| m.cmp(n))
                .then_with(|| x.len().cmp(&y.len()))
        } else {
            x.cmp(y)
        };
        if order != Ordering::Equal {
            return order;
        }
        a = rest_a;
        b = rest_b;
    }
    a.len().cmp(&b.len())
}

pub fn inspect_diff(
    state: &Path,
    repo: &Path,
    path: &str,
    before: &[u8],
    after: &[u8],
) -> Result<Option<Value>> {
    let Some(plugin) = discover(state, repo)?.into_iter().find(|p| p.matches(path)) else {
        return Ok(None);
    };
    let (raw_before, raw_after) = (decode(before)?, decode(after)?);
    let old = normalize(&plugin, path, &raw_before)?;
    let new = normalize(&plugin, path, &raw_after)?;
    let mut keys = old.keys().chain(new.keys()).collect::<Vec<_>>();
    keys.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| natural(&a.1, &b.1)));
    keys.dedup();
    let (mut norm_before, mut norm_after) = (String::new(), String::new());
    let mut groups = Vec::<(&str, Vec<Value>)>::new();
    for key in keys {
        let (a, b) = (old.get(key), new.get(key));
        for (values, text) in [(a, &mut norm_before), (b, &mut norm_after)] {
            if let Some(values) = values {
                for value in values {
                    text.push_str(&format!("[{}] {}={}\n", key.0, key.1, value));
                }
            }
        }
        if a != b {
            let kind = match (a, b) {
                (None, _) => "added",
                (_, None) => "removed",
                _ => "modified",
            };
            if groups.last().map(|g| g.0) != Some(key.0.as_str()) {
                groups.push((&key.0, Vec::new()));
            }
            groups
                .last_mut()
                .unwrap()
                .1
                .push(json!({"key":key.1,"kind":kind,
                "old":a.map(|v|v.join("\n")), "new":b.map(|v|v.join("\n"))}));
        }
    }
    let groups: Vec<_> = groups
        .into_iter()
        .map(|(name, changes)| json!({"name":name,"changes":changes}))
        .collect();
    Ok(Some(
        json!({"pluginId":plugin.manifest.id,"groups":groups,"normalizedBefore":norm_before,
        "normalizedAfter":norm_after,"rawBefore":raw_before,"rawAfter":raw_after}),
    ))
}

fn provider(state: &Path, repo: &Path, id: &str, capability: &str) -> Result<Plugin> {
    discover(state, repo)?
        .into_iter()
        .find(|p| p.manifest.id == id && p.permitted(capability))
        .ok_or_else(|| format!("没有已授权的 {capability} 插件 {id}"))
}

/// Returns candidate plan steps. The caller submits these through the normal plan preview and execution path.
pub fn recipe(state: &Path, repo: &Path, id: &str, input: &Value) -> Result<Value> {
    let plugin = provider(state, repo, id, "recipe.provider")?;
    if plugin.manifest.wasm.is_some() {
        plugin.invoke("recipe", input)
    } else {
        plugin
            .manifest
            .recipe
            .ok_or_else(|| "插件缺少计划模板".into())
    }
}

/// Returns a proposed HTTP request for the Forge transport's same-origin and credentials checks.
pub fn forge_request(
    state: &Path,
    repo: &Path,
    id: &str,
    input: &Value,
) -> Result<(Vec<String>, Value)> {
    let plugin = provider(state, repo, id, "forge.provider")?;
    let request = plugin.invoke("forge_request", input)?;
    Ok((plugin.manifest.domains, request))
}
