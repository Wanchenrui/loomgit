use crate::{assets::text, repository::Result, require_checkout, Repository};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn local_file(name: &str, ext: &str, export: bool) -> Result<String> {
    let path = Path::new(name);
    if !path.is_absolute()
        || name.starts_with("//")
        || name.starts_with(r"\\")
        || path.extension().and_then(|s| s.to_str()) != Some(ext)
        || path
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err(format!("请选择本地 .{ext} 文件的绝对路径。"));
    }
    if export {
        if fs::symlink_metadata(path).is_ok() {
            return Err("目标文件已存在。".into());
        }
    } else if !path.is_file() {
        return Err("找不到离线文件。".into());
    }
    Ok(name.into())
}

impl Repository {
    fn inspect_bundle(&self, file: &str) -> Result<Value> {
        self.git(&["bundle", "verify", file])?;
        let raw = self.git(&["bundle", "list-heads", file])?;
        let heads: Vec<_> = raw
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(oid, name)| json!({"hash":oid,"name":name}))
            .collect();
        Ok(json!({"heads":heads,"verified":true}))
    }

    pub fn shuttle(&self, method: &str, p: &Value) -> Result<Value> {
        if method == "shuttle.applyPatchSeries" {
            let mut files = Vec::new();
            for file in p["paths"]
                .as_array()
                .filter(|a| !a.is_empty())
                .ok_or("请按顺序选择补丁。")?
            {
                files.push(local_file(
                    file.as_str().ok_or("补丁路径无效。")?,
                    "patch",
                    false,
                )?);
            }
            return self.with_write(|| {
                let state = self.state()?;
                require_checkout(&state, p.get("expected"))?;
                if !state["operationInProgress"].is_null() || crate::recovery::dirty(&state) {
                    return Err("请先完成当前操作并清理工作树。".into());
                }
                let mut args = vec!["am", "--3way", "--keep-cr", "--"];
                args.extend(files.iter().map(String::as_str));
                let (code, output) = self.git_status(&args)?;
                let state = self.state()?;
                if code != 0 && state["operationInProgress"] != "am" {
                    return Err(output);
                }
                Ok(json!({"conflict":code!=0,"state":state,"output":output}))
            });
        }
        let export = method.starts_with("shuttle.export");
        let patch = method == "shuttle.exportPatch";
        let file = local_file(
            text(p, "path")?,
            if patch { "patch" } else { "bundle" },
            export,
        )?;
        if export {
            let head = self.commit_id("HEAD")?;
            let base = p["base"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| self.commit_id(s))
                .transpose()?;
            if let Some(base) = &base {
                self.git(&["merge-base", "--is-ancestor", base, &head])?;
                if base == &head {
                    return Err("区间内没有需要导出的提交。".into());
                }
            }
            let parent = Path::new(&file).parent().ok_or("输出目录无效。")?;
            let temp = tempfile::NamedTempFile::new_in(parent)
                .map_err(|e| e.to_string())?
                .into_temp_path();
            let output = temp.to_str().ok_or("输出路径无效。")?;
            if patch {
                let range = base.map(|b| format!("{b}..{head}")).unwrap_or(head);
                self.git(&[
                    "format-patch",
                    "--binary",
                    "--full-index",
                    "--root",
                    "--no-ext-diff",
                    "--no-textconv",
                    &format!("--output={output}"),
                    &range,
                    "--",
                ])?;
            } else {
                // Never include private recovery refs, credentials or untracked working files.
                let mut args = vec!["bundle", "create", output, "HEAD"];
                let exclude = base.map(|b| format!("^{b}"));
                if let Some(rev) = exclude.as_deref() {
                    args.push(rev);
                } else {
                    args.extend(["--branches", "--tags"]);
                }
                self.git(&args)?;
            }
            if fs::metadata(&temp).map_err(|e| e.to_string())?.len() == 0 {
                return Err("没有可导出的提交。".into());
            }
            temp.persist_noclobber(&file).map_err(|e| e.to_string())?;
            return Ok(json!({"path":file}));
        }
        if method == "shuttle.inspectBundle" {
            return self.inspect_bundle(&file);
        }
        self.with_write(|| {
            let branch = text(p, "branch")?;
            self.git(&["check-ref-format", "--branch", branch])?;
            let inspected = self.inspect_bundle(&file)?;
            let source = p["source"].as_str().unwrap_or("HEAD");
            let entry = inspected["heads"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h["name"] == source)
                .ok_or("离线包中找不到指定引用。")?;
            let hash = text(entry, "hash")?;
            if p.get("hash").is_some_and(|h| h != hash) {
                return Err("离线包已变化，请重新核验。".into());
            }
            self.git(&["bundle", "unbundle", &file])?;
            let commit = self.commit_id(hash)?;
            let reference = format!("refs/heads/{branch}");
            self.git(&["update-ref", &reference, &commit, ""])?;
            Ok(json!({"branch":branch,"head":commit}))
        })
    }
}
