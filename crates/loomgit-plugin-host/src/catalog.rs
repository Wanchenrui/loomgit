mod install;
use crate::{Result, Sandbox};
use fs2::FileExt;
pub(super) use install::{install, uninstall};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const BUILTIN: &str = include_str!("../../../packages/plugin-embedded-diff/plugin.toml");
const MODULE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/embedded-diff.deflate"));
const MAX_MANIFEST: usize = 128 * 1024;
const MAX_MODULE: usize = 2 * 1024 * 1024;

#[derive(Clone, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Rules {
    pub separator: Option<String>,
    pub groups: Vec<Group>,
    pub ignore: Vec<String>,
}
#[derive(Clone, Deserialize)]
pub(crate) struct Group {
    pub name: String,
    pub pattern: String,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Manifest {
    pub id: String,
    pub name: String,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub patterns: Vec<String>,
    pub wasm: Option<String>,
    #[serde(default)]
    pub rules: Rules,
    pub recipe: Option<Value>,
    #[serde(default)]
    pub domains: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Source {
    Builtin,
    Global,
    Repository,
}

pub(crate) struct Plugin {
    pub manifest: Manifest,
    pub source: Source,
    pub enabled: bool,
    pub trusted: bool,
    key: String,
    digest: String,
    wasm: Option<Vec<u8>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Preference {
    enabled: Option<bool>,
    trust: Option<String>,
    #[serde(default)]
    installed: bool,
}
type Settings = BTreeMap<String, Preference>;

fn bounded(path: &Path, max: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > max {
        return Err("插件文件超出大小限制。".into());
    }
    Ok(data)
}

fn confined(dir: &Path, path: &Path) -> Result<PathBuf> {
    let target = dir.join(path).canonicalize().map_err(|e| e.to_string())?;
    if !target.starts_with(dir) {
        return Err("插件路径越出了清单目录。".into());
    }
    Ok(target)
}

impl Plugin {
    pub fn permitted(&self, capability: &str) -> bool {
        self.enabled && self.trusted && self.manifest.capabilities.iter().any(|s| s == capability)
    }

    pub fn matches(&self, name: &str) -> bool {
        let Some(file) = Path::new(name).file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        let file = file.to_ascii_lowercase();
        self.permitted("diff.structured")
            && self.manifest.patterns.iter().any(|pattern| {
                let pattern = pattern.to_ascii_lowercase();
                match pattern.strip_prefix('*') {
                    Some(suffix) => file.ends_with(suffix),
                    None => file == pattern,
                }
            })
    }

    pub fn value(&self) -> Value {
        let source = match self.source {
            Source::Builtin => "builtin",
            Source::Global => "global",
            Source::Repository => "repository",
        };
        json!({"id": self.manifest.id, "name": self.manifest.name, "source": source,
            "capabilities": self.manifest.capabilities, "enabled": self.enabled, "trusted": self.trusted,
            "executable": self.manifest.wasm.is_some(), "patterns": self.manifest.patterns, "domains": self.manifest.domains})
    }

    pub fn invoke(&self, export: &str, input: &Value) -> Result<Value> {
        if !self.trusted || !self.enabled {
            return Err("插件未启用或未经信任。".into());
        }
        static SANDBOX: OnceLock<Result<Sandbox>> = OnceLock::new();
        if self.source == Source::Builtin {
            SANDBOX
                .get_or_init(|| {
                    let record = std::hint::black_box(MODULE)
                        .strip_prefix(b"LoomGit embedded-diff\x00")
                        .ok_or("内置插件记录无效")?;
                    let (header, data) = record.split_at_checked(8).ok_or("缺少内置插件长度")?;
                    let raw = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
                    let packed = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
                    if packed != data.len() || raw > MAX_MODULE {
                        return Err("内置插件长度无效".into());
                    }
                    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, raw)
                        .map_err(|_| "内置插件压缩数据无效".to_string())?;
                    if bytes.len() != raw {
                        return Err("内置插件解压长度不符".into());
                    }
                    Sandbox::compile(&bytes)
                })
                .as_ref()
                .map_err(String::clone)?
                .invoke(export, input, 100_000_000)
        } else {
            let fuel = if export == "assist" && self.permitted("ai.assistant") {
                20_000_000
            } else {
                24_000
            };
            Sandbox::compile(self.wasm.as_deref().ok_or("未声明 wasm 模块")?)?
                .invoke(export, input, fuel)
        }
    }
}

fn settings(state: &Path) -> Result<Settings> {
    match fs::read(state.join("plugins.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn make_plugin(
    manifest: Manifest,
    raw: &[u8],
    source: Source,
    dir: &Path,
    settings: &Settings,
) -> Result<Plugin> {
    if manifest.id.is_empty()
        || manifest.id.len() > 128
        || !manifest
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Err("插件标识无效。".into());
    }
    if manifest.capabilities.iter().any(|c| {
        !matches!(
            c.as_str(),
            "diff.structured" | "recipe.provider" | "forge.provider" | "ai.assistant"
        )
    }) {
        return Err("插件声明了未知能力。".into());
    }
    let wasm = match (source, &manifest.wasm) {
        (Source::Builtin, _) | (_, None) => None,
        (_, Some(name)) => Some(bounded(&confined(dir, Path::new(name))?, MAX_MODULE)?),
    };
    let key = match source {
        Source::Builtin => format!("builtin/{}", manifest.id),
        Source::Global => format!("global/{}", manifest.id),
        Source::Repository => format!("repo/{}/{}", dir.display(), manifest.id),
    };
    let assistant = manifest.capabilities.iter().any(|v| v == "ai.assistant");
    let digest = if (source == Source::Repository || assistant) && wasm.is_some() {
        format!(
            "{}:{}",
            loomgit_patch::sha256(raw),
            loomgit_patch::sha256(wasm.as_deref().unwrap_or_default())
        )
    } else {
        String::new()
    };
    let pref = settings.get(&key);
    let enabled = pref.and_then(|s| s.enabled).unwrap_or(true);
    let authorized = pref
        .and_then(|s| s.trust.as_ref())
        .is_some_and(|hash| hash == &digest);
    let trusted = if assistant {
        source == Source::Global && authorized && pref.is_some_and(|s| s.installed)
    } else {
        source != Source::Repository || wasm.is_none() || authorized
    };
    Ok(Plugin {
        manifest,
        source,
        enabled,
        trusted,
        key,
        digest,
        wasm,
    })
}

fn read_manifest(
    path: &Path,
    source: Source,
    settings: &Settings,
    plugins: &mut Vec<Plugin>,
) -> Result<()> {
    let bytes = bounded(path, MAX_MANIFEST)?;
    let s = std::str::from_utf8(&bytes)
        .map_err(|e| e.to_string())?
        .trim_start_matches('\u{feff}');
    let parsed: Value = if path.extension().and_then(|s| s.to_str()) == Some("json") {
        serde_json::from_str(s).map_err(|e| e.to_string())?
    } else {
        basic_toml::from_str(s).map_err(|e| e.to_string())?
    };
    let entries = parsed
        .get("plugins")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&parsed));
    let dir = path
        .parent()
        .ok_or("插件目录无效")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    for entry in entries {
        let manifest: Manifest =
            serde_json::from_value(entry.clone()).map_err(|e| e.to_string())?;
        if plugins.iter().any(|p| p.manifest.id == manifest.id) {
            continue;
        }
        let raw = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
        plugins.push(make_plugin(manifest, &raw, source, &dir, settings)?);
    }
    Ok(())
}

pub(crate) fn discover(state: &Path, repo: &Path) -> Result<Vec<Plugin>> {
    let settings = settings(state)?;
    let parsed: Value = basic_toml::from_str(BUILTIN).map_err(|e| e.to_string())?;
    let builtin = serde_json::from_value(parsed).map_err(|e| e.to_string())?;
    let mut plugins = vec![make_plugin(
        builtin,
        &[],
        Source::Builtin,
        state,
        &settings,
    )?];
    let global = state.join("plugins");
    if global.is_dir() {
        let mut dirs = fs::read_dir(global)
            .map_err(|e| e.to_string())?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        dirs.sort_by_key(|d| d.file_name());
        for dir in dirs {
            for name in ["plugin.toml", "plugin.json"] {
                let path = dir.path().join(name);
                if path.is_file() {
                    read_manifest(&path, Source::Global, &settings, &mut plugins)?;
                    break;
                }
            }
        }
    }
    for name in [".loomgit/plugins.toml", ".loomgit/plugins.json"] {
        let path = repo.join(name);
        if path.is_file() {
            let root = repo.canonicalize().map_err(|e| e.to_string())?;
            let path = confined(&root, Path::new(name))?;
            read_manifest(&path, Source::Repository, &settings, &mut plugins)?;
        }
    }
    Ok(plugins)
}

pub fn list(state: &Path, repo: &Path) -> Result<Value> {
    Ok(Value::Array(
        discover(state, repo)?.iter().map(Plugin::value).collect(),
    ))
}

pub(super) fn lock(state: &Path) -> Result<File> {
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(state.join("plugins.lock"))
        .map_err(|e| e.to_string())?;
    FileExt::lock_exclusive(&lock).map_err(|e| e.to_string())?;
    Ok(lock)
}

fn save(state: &Path, settings: &Settings) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(state).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(&settings).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    file.persist(state.join("plugins.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn toggle(
    state: &Path,
    repo: &Path,
    id: &str,
    enabled: Option<bool>,
    trusted: Option<bool>,
) -> Result<Value> {
    let _lock = lock(state)?;
    let plugin = discover(state, repo)?
        .into_iter()
        .find(|p| p.manifest.id == id)
        .ok_or("未找到插件")?;
    let mut settings = settings(state)?;
    let pref = settings.entry(plugin.key).or_default();
    if let Some(value) = enabled {
        pref.enabled = Some(value);
    }
    if let Some(value) = trusted {
        if plugin.source != Source::Repository || plugin.wasm.is_none() {
            return Err("只有仓库可执行插件需要授权。".into());
        }
        pref.trust = value.then_some(plugin.digest);
    }
    save(state, &settings)?;
    list(state, repo)
}
