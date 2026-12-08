use super::*;
use std::io::Cursor;
use zip::ZipArchive;

fn unpack(path: &Path, dir: &Path) -> Result<Plugin> {
    let archive = bounded(path, MAX_MODULE + 3 * MAX_MANIFEST)?;
    let mut zip = ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    if !(2..=3).contains(&zip.len()) {
        return Err("插件包需要清单和单个 Wasm 模块。".into());
    }
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name();
        let limit = match name {
            "plugin.toml" | "README.md" => MAX_MANIFEST,
            _ if name.ends_with(".wasm")
                && name.len() < 128
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) =>
            {
                MAX_MODULE
            }
            _ => return Err("插件包包含非法文件。".into()),
        };
        let output = dir.join(name);
        let mut file = File::create_new(output).map_err(|e| e.to_string())?;
        let size = std::io::copy(&mut entry.take(limit as u64 + 1), &mut file)
            .map_err(|e| e.to_string())?;
        if size > limit as u64 {
            return Err("插件文件超出大小限制。".into());
        }
    }
    let path = dir.join("plugin.toml");
    let raw = bounded(&path, MAX_MANIFEST)?;
    let value: Value = basic_toml::from_str(std::str::from_utf8(&raw).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let name = value["wasm"].as_str().ok_or("缺少 Wasm 文件名。")?;
    if !name.ends_with(".wasm") || name.contains(['/', '\\', ':']) || value.get("plugins").is_some()
    {
        return Err("插件清单无效。".into());
    }
    let mut plugins = Vec::new();
    read_manifest(&path, Source::Global, &Settings::new(), &mut plugins)?;
    let plugin = plugins.pop().ok_or("插件清单无效。")?;
    let id = &plugin.manifest.id;
    if id.starts_with('.') || id.ends_with('.') || id == "loomgit.embedded-diff" {
        return Err("插件标识无效。".into());
    }
    let bytes = plugin.wasm.as_deref().ok_or("缺少 Wasm 模块。")?;
    let sandbox = Sandbox::compile(bytes)?;
    if id == "loomgit.ai"
        || plugin
            .manifest
            .capabilities
            .iter()
            .any(|c| c == "ai.assistant")
    {
        if id != "loomgit.ai" || plugin.manifest.capabilities != ["ai.assistant"] {
            return Err("辅助插件能力无效。".into());
        }
        sandbox.invoke(
            "assist",
            &json!({"task":"commit","context":"","provider":"vscode","model":"check"}),
            1_000_000,
        )?;
    }
    Ok(plugin)
}

pub(crate) fn install(state: &Path, repo: &Path, path: &Path) -> Result<Value> {
    let temp = tempfile::tempdir_in(state).map_err(|e| e.to_string())?;
    let plugin = unpack(path, temp.path())?;
    let root = state.join("plugins");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dest = root.join(&plugin.manifest.id);
    if dest.exists()
        || discover(state, repo)?
            .iter()
            .any(|p| p.source != Source::Repository && p.manifest.id == plugin.manifest.id)
    {
        return Err("插件已安装，请先卸载。".into());
    }
    let mut prefs = settings(state)?;
    prefs.insert(
        plugin.key,
        Preference {
            enabled: Some(true),
            trust: Some(plugin.digest),
            installed: true,
        },
    );
    fs::rename(temp.path(), &dest).map_err(|e| e.to_string())?;
    if let Err(error) = save(state, &prefs) {
        fs::rename(&dest, temp.path()).map_err(|e| e.to_string())?;
        return Err(error);
    }
    list(state, repo)
}

pub(crate) fn uninstall(state: &Path, repo: &Path, id: &str) -> Result<Value> {
    let mut prefs = settings(state)?;
    let entry = prefs.remove(&format!("global/{id}"));
    if !entry.is_some_and(|p| p.installed)
        || id.contains(['/', '\\', ':'])
        || id.starts_with('.')
        || id.is_empty()
    {
        return Err("只能卸载本机导入的插件。".into());
    }
    let dest = state.join("plugins").join(id);
    let temp = tempfile::tempdir_in(state).map_err(|e| e.to_string())?;
    let removed = temp.path().join("removed");
    fs::rename(&dest, &removed).map_err(|e| e.to_string())?;
    if let Err(error) = save(state, &prefs) {
        fs::rename(&removed, &dest).map_err(|e| e.to_string())?;
        return Err(error);
    }
    temp.close().map_err(|e| e.to_string())?;
    list(state, repo)
}
