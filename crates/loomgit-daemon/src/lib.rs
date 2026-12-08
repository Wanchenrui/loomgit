pub use loomgit_core::rebase::editor_entry;
pub mod askpass;
mod recent;
pub(crate) mod secure;
pub mod transport;
mod watcher;
pub mod websocket;

use loomgit_core::{remote, transaction, Repository};
use loomgit_protocol::{respond, Error};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

pub type NotifyClient = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Default)]
pub struct Service {
    repositories: RwLock<HashMap<String, Arc<Repository>>>,
    watchers: Mutex<HashMap<PathBuf, watcher::Session>>,
    worktree_lifecycle: RwLock<()>,
    client: Option<NotifyClient>,
    prompts: Arc<askpass::Prompts>,
}

const METHODS: &[&str] = &[
    "initialize",
    "remote.validateUrl",
    "repository.open",
    "repository.clone",
    "recent.list",
    "recent.remove",
    "auth.reply",
    "repository.snapshot",
    "repository.diff",
    "repository.blame",
    "repository.codeLens",
    "repository.file",
    "oplog.list",
    "oplog.file",
    "oplog.undo",
    "recipe.list",
    "recipe.preview",
    "shuttle.exportPatch",
    "shuttle.applyPatchSeries",
    "shuttle.exportBundle",
    "shuttle.inspectBundle",
    "shuttle.importBundle",
    "plugin.install",
    "plugin.uninstall",
    "plugin.configureEndpoint",
    "plugin.assist",
    "plugin.list",
    "plugin.toggle",
    "plugin.inspectDiff",
    "plugin.recipe",
    "forge.status",
    "forge.configureHost",
    "forge.authStart",
    "forge.authPoll",
    "forge.authSave",
    "forge.authLogout",
    "forge.listRequests",
    "forge.inspectRequest",
    "forge.createRequest",
    "forge.syncStack",
    "forge.comment",
    "forge.review",
    "forge.resolveThread",
    "forge.applySuggestion",
    "forge.checkoutRequest",
    "forge.mergeRequest",
    "forge.preflight",
    "forge.pipelines",
    "forge.runJob",
    "forge.retryJob",
    "forge.jobLog",
    "forge.pluginRequest",
    "repository.changeIndex",
    "repository.applyPatch",
    "changelist.list",
    "changelist.save",
    "changelist.assign",
    "changelist.stage",
    "changelist.stash",
    "trash.list",
    "trash.restore",
    "merge.inspect",
    "merge.magicWand",
    "merge.resolve",
    "sequencer.continue",
    "sequencer.skip",
    "sequencer.abort",
    "history.query",
    "rebase.preview",
    "rebase.execute",
    "rebase.absorb",
    "commit.extractPatch",
    "worktree.list",
    "worktree.add",
    "worktree.remove",
    "worktree.lock",
    "worktree.unlock",
    "worktree.prune",
    "submodule.list",
    "submodule.init",
    "submodule.update",
    "submodule.sync",
    "submodule.commitLink",
    "stash.list",
    "stash.preview",
    "stash.apply",
    "stash.pop",
    "stash.drop",
    "stash.branch",
    "stash.checkoutPaths",
    "tag.list",
    "tag.create",
    "tag.delete",
    "lfs.status",
    "lfs.locks",
    "lfs.pull",
    "lfs.lock",
    "lfs.unlock",
    "bisect.status",
    "bisect.start",
    "bisect.mark",
    "bisect.run",
    "bisect.reset",
    "host.openWorktree",
    "repository.reflog",
    "plan.execute",
    "recovery.list",
    "recovery.rollback",
];

pub fn mutates(frame: &Value) -> bool {
    fn write_request(entry: &Value) -> bool {
        if entry["method"] == "commit.extractPatch" {
            return entry["params"]["preview"] != true;
        }
        matches!(
            entry["method"].as_str(),
            Some(
                "repository.clone"
                    | "repository.changeIndex"
                    | "repository.applyPatch"
                    | "oplog.undo"
                    | "shuttle.applyPatchSeries"
                    | "shuttle.importBundle"
                    | "plugin.install"
                    | "plugin.uninstall"
                    | "plugin.configureEndpoint"
                    | "plugin.toggle"
                    | "forge.authSave"
                    | "forge.authPoll"
                    | "forge.authLogout"
                    | "forge.configureHost"
                    | "forge.createRequest"
                    | "forge.syncStack"
                    | "forge.comment"
                    | "forge.review"
                    | "forge.resolveThread"
                    | "forge.applySuggestion"
                    | "forge.checkoutRequest"
                    | "forge.mergeRequest"
                    | "forge.runJob"
                    | "forge.retryJob"
                    | "forge.pluginRequest"
                    | "changelist.save"
                    | "changelist.assign"
                    | "changelist.stage"
                    | "changelist.stash"
                    | "trash.restore"
                    | "merge.resolve"
                    | "sequencer.continue"
                    | "sequencer.skip"
                    | "sequencer.abort"
                    | "rebase.execute"
                    | "rebase.absorb"
                    | "worktree.add"
                    | "worktree.remove"
                    | "worktree.lock"
                    | "worktree.unlock"
                    | "worktree.prune"
                    | "submodule.init"
                    | "submodule.update"
                    | "submodule.sync"
                    | "submodule.commitLink"
                    | "stash.apply"
                    | "stash.pop"
                    | "stash.drop"
                    | "stash.branch"
                    | "stash.checkoutPaths"
                    | "tag.create"
                    | "tag.delete"
                    | "lfs.pull"
                    | "lfs.lock"
                    | "lfs.unlock"
                    | "bisect.start"
                    | "bisect.mark"
                    | "bisect.run"
                    | "bisect.reset"
                    | "plan.execute"
                    | "recovery.rollback"
            )
        )
    }
    match frame.as_array() {
        Some(batch) => batch.iter().any(write_request),
        None => write_request(frame),
    }
}

impl Service {
    pub fn with_notifications(client: NotifyClient) -> Self {
        Self {
            client: Some(client),
            ..Self::default()
        }
    }

    pub fn write_key(&self, frame: &Value) -> String {
        let frame = frame
            .as_array()
            .and_then(|events| events.iter().find(|e| mutates(e)))
            .unwrap_or(frame);
        let path = frame["params"]["repoPath"].as_str().unwrap_or("");
        self.repositories
            .read()
            .unwrap()
            .get(path)
            .map(|r| r.common_dir.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn open(&self, path: &str) -> Result<Value, Error> {
        let repo = Arc::new(Repository::open(path)?);
        let canonical = repo.cwd.to_string_lossy().into_owned();
        if let Some(client) = &self.client {
            let mut watchers = self.watchers.lock().unwrap();
            if !watchers.contains_key(&repo.cwd) {
                watchers.insert(repo.cwd.clone(), watcher::watch(&repo, client.clone())?);
            }
        }
        let snapshot = repo.snapshot()?;
        recent::update(Some(&canonical), true)?;
        let mut sessions = self.repositories.write().unwrap();
        sessions.insert(canonical, repo.clone());
        sessions.insert(path.to_owned(), repo);
        Ok(snapshot)
    }

    fn structured_diff(&self, repo: &Repository, request: &Value) -> Result<Option<Value>, String> {
        let (Some(kind @ ("worktree" | "staged" | "combined" | "commit")), Some(path)) =
            (request["kind"].as_str(), request["path"].as_str())
        else {
            return Ok(None);
        };
        let state = recent::directory()?;
        if !loomgit_plugin_host::matches_path(&state, &repo.cwd, path)? {
            return Ok(None);
        }
        let (before, after) = repo.structured_diff_bytes(request, kind, path)?;
        loomgit_plugin_host::inspect_diff(&state, &repo.cwd, path, &before, &after)
    }

    fn evict_worktree(&self, path: &Path) -> Vec<String> {
        if let Some(watcher) = self.watchers.lock().unwrap().remove(path) {
            watcher.close();
        }
        let mut aliases = Vec::new();
        self.repositories.write().unwrap().retain(|key, session| {
            if session.cwd == path {
                aliases.push(key.clone());
                false
            } else {
                true
            }
        });
        aliases
    }

    pub fn dispatch(&self, frame: &Value) -> Option<Value> {
        respond(frame, &|method, params| {
            loomgit_core::with_operation(method, params, || {
                // Finish in-flight reads before evicting a worktree. Opens cannot
                // recreate its watcher until Git has finished removing it.
                if matches!(method, "worktree.remove" | "worktree.prune") {
                    let _exclusive = self.worktree_lifecycle.write().unwrap();
                    self.call(method, params)
                } else if method == "auth.reply" {
                    self.call(method, params)
                } else {
                    let _shared = self.worktree_lifecycle.read().unwrap();
                    self.call(method, params)
                }
            })
        })
    }

    fn call(&self, method: &str, params: &Value) -> Result<Value, Error> {
        if !METHODS.contains(&method) {
            return Err(Error::new(-32601, "未知的 RPC 方法。"));
        }
        if method == "initialize" {
            return Ok(
                json!({"name":"loomgit-daemon","version":env!("CARGO_PKG_VERSION"),"protocolVersion":1,"methods":METHODS}),
            );
        }
        let field = |name: &str| {
            params
                .get(name)
                .ok_or_else(|| Error::params(format!("缺少参数 {name}。")))
        };
        let string = |name: &str| {
            field(name)?
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Error::params(format!("{name} 必须是非空字符串。")))
        };
        if method == "remote.validateUrl" {
            return Ok(json!(
                remote::validate_url(string("url")?).map_err(Error::params)?
            ));
        }
        match method {
            "recent.list" => return Ok(json!(recent::update(None, false)?)),
            "recent.remove" => return Ok(json!(recent::update(Some(string("repoPath")?), false)?)),
            "auth.reply" => {
                return Ok(self.prompts.answer(string("requestId")?, field("value")?)?)
            }
            "repository.clone" => {
                let url = string("url")?;
                if !Path::new(url).is_absolute() || !Path::new(url).is_dir() {
                    remote::validate_url(url).map_err(Error::params)?;
                }
                let destination = string("destination")?;
                let run = || Repository::clone_to(url, Path::new(destination));
                if let Some(client) = &self.client {
                    askpass::with_bridge(
                        self.prompts.clone(),
                        client.clone(),
                        params.get("credential"),
                        run,
                    )??;
                } else {
                    run()?;
                }
                return self.open(destination);
            }
            _ => {}
        }
        let repo_path = string("repoPath")?;
        if method == "repository.open" {
            return self.open(repo_path);
        }
        let repo = self
            .repositories
            .read()
            .map_err(|_| Error::new(-32603, "仓库会话不可用。"))?
            .get(repo_path)
            .cloned()
            .ok_or_else(|| Error::new(-32001, "请先打开这个仓库。"))?;
        let expected = match params.get("expected") {
            Some(Value::Null) | None => None,
            Some(value) if value.is_object() => Some(value),
            Some(_) => return Err(Error::params("expected 需要包含已审阅的检出状态。")),
        };
        let result = match method {
            "repository.snapshot" => repo.snapshot(),
            "repository.blame" => repo.blame(params),
            "repository.codeLens" => repo.code_lens(params),
            "repository.file" => repo.revision_file(params),
            "oplog.list" | "oplog.file" | "oplog.undo" => repo.oplog(method, params),
            "recipe.list" | "recipe.preview" => repo.recipe(method, params),
            method if method.starts_with("shuttle.") => repo.shuttle(method, params),
            "plugin.install"
            | "plugin.uninstall"
            | "plugin.configureEndpoint"
            | "plugin.assist" => {
                loomgit_plugin_host::assistant(&recent::directory()?, &repo, method, params)
            }
            "repository.diff" => {
                let request = field("request")?;
                let mut diff = repo.inspect_diff(request)?;
                match self.structured_diff(&repo, request) {
                    Ok(Some(value)) => diff["structured"] = value,
                    Ok(None) => {}
                    Err(error) => diff["structuredError"] = json!(error),
                }
                Ok(diff)
            }
            "plugin.inspectDiff" => self
                .structured_diff(&repo, field("request")?)
                .map(|value| value.unwrap_or(Value::Null)),
            "plugin.list" => loomgit_plugin_host::list(&recent::directory()?, &repo.cwd),
            "plugin.toggle" => {
                let boolean = |key: &str| {
                    params
                        .get(key)
                        .map(|v| {
                            v.as_bool()
                                .ok_or_else(|| Error::params(format!("{key} 必须是布尔值。")))
                        })
                        .transpose()
                };
                loomgit_plugin_host::toggle(
                    &recent::directory()?,
                    &repo.cwd,
                    string("id")?,
                    boolean("enabled")?,
                    boolean("trusted")?,
                )
            }
            "plugin.recipe" => loomgit_plugin_host::recipe(
                &recent::directory()?,
                &repo.cwd,
                string("id")?,
                &params["input"],
            ),
            "forge.pluginRequest" => {
                let state = recent::directory()?;
                let (domains, request) = loomgit_plugin_host::forge_request(
                    &state,
                    &repo.cwd,
                    string("id")?,
                    &params["input"],
                )?;
                loomgit_forge::plugin_http(&repo.cwd, &state, &domains, &request)
            }
            method if method.starts_with("forge.") => {
                let state = recent::directory()?;
                let run = || loomgit_forge::dispatch(&repo.cwd, &state, method, params);
                if matches!(
                    method,
                    "forge.applySuggestion" | "forge.checkoutRequest" | "forge.syncStack"
                ) {
                    repo.with_write(run)
                } else {
                    run()
                }
            }
            "repository.changeIndex" => {
                repo.change_index(string("file")?, string("action")?, expected)
            }
            "repository.applyPatch" => repo.apply_patch(params),
            "trash.list" => repo.trash_list(),
            "trash.restore" => repo.trash_restore(params),
            method if method.starts_with("changelist.") => {
                repo.changelist(&method["changelist.".len()..], params)
            }
            "history.query" => repo.history_query(params),
            "merge.inspect" => repo.merge_inspect(params),
            "merge.magicWand" => repo.merge_magic_wand(params),
            "merge.resolve" => repo.merge_resolve(params),
            method if method.starts_with("sequencer.") => {
                repo.sequencer(&method["sequencer.".len()..], params)
            }
            method if method.starts_with("rebase.") || method == "commit.extractPatch" => {
                repo.rebase(method, params)
            }
            "worktree.remove" => {
                let target = repo.linked_worktree(string("path")?)?;
                let owner = if target == repo.cwd && repo.git_dir != repo.common_dir {
                    let trees = repo.asset("worktree.list", params)?;
                    Arc::new(Repository::open(
                        trees[0]["path"]
                            .as_str()
                            .ok_or_else(|| Error::params("主工作树不可用。"))?,
                    )?)
                } else {
                    repo.clone()
                };
                drop(repo);
                let aliases = self.evict_worktree(&target);
                let result = owner.asset(method, params);
                if result.is_err() && !aliases.is_empty() && target.is_dir() {
                    // Git can refuse a dirty or locked tree. Keep its existing
                    // clients usable, including clients that opened a subfolder.
                    let reopened = Arc::new(Repository::open(&target)?);
                    if let Some(client) = &self.client {
                        let watcher = watcher::watch(&reopened, client.clone())?;
                        self.watchers.lock().unwrap().insert(target, watcher);
                    }
                    let mut sessions = self.repositories.write().unwrap();
                    for alias in aliases {
                        sessions.insert(alias, reopened.clone());
                    }
                }
                result
            }
            "worktree.prune" => {
                let trees = repo.asset("worktree.list", params)?;
                for tree in trees.as_array().into_iter().flatten() {
                    if tree["prunable"] == true && tree["locked"] != true {
                        if let Some(path) = tree["path"].as_str() {
                            self.evict_worktree(Path::new(path));
                        }
                    }
                }
                repo.asset(method, params)
            }
            "host.openWorktree" => Ok(json!({"path":repo.linked_worktree(string("path")?)?})),
            method
                if matches!(
                    method.split('.').next(),
                    Some("worktree" | "submodule" | "stash" | "tag" | "lfs" | "bisect")
                ) =>
            {
                repo.asset(method, params)
            }
            "repository.reflog" => repo.read_reflog(),
            "plan.execute" => {
                let steps = field("steps")?;
                let run = || {
                    transaction::execute_plan(
                        &repo,
                        params
                            .get("title")
                            .and_then(Value::as_str)
                            .filter(|v| !v.is_empty())
                            .unwrap_or("操作组合"),
                        steps,
                        params.get("confirmations").unwrap_or(&Value::Null),
                        expected,
                    )
                };
                if let Some(client) = self.client.clone() {
                    let progress_client = client.clone();
                    let run = || {
                        transaction::with_progress(
                            Arc::new(move |params| {
                                progress_client(
                                    json!({"jsonrpc":"2.0","method":"plan.progress","params":params}),
                                );
                            }),
                            run,
                        )
                    };
                    if steps.as_array().is_some_and(|steps| {
                        steps.iter().any(|step| {
                            matches!(step["operation"].as_str(), Some("fetch" | "pull" | "push"))
                        })
                    }) {
                        askpass::with_bridge(self.prompts.clone(), client, None, run)?
                    } else {
                        run()
                    }
                } else {
                    run()
                }
            }
            "recovery.list" => transaction::list_records(&repo),
            "recovery.rollback" => transaction::rollback(&repo, string("recordId")?, expected),
            _ => unreachable!(),
        };
        result.map_err(Error::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_remote_addresses_without_a_repository() {
        let service = Service::default();
        let call = |url: &str| {
            service.dispatch(&json!({"jsonrpc":"2.0", "id":1, "method":"remote.validateUrl", "params":{"url":url}})).unwrap()
        };
        let address = "ssh://git@example.invalid/team/repo.git";
        assert_eq!(call(address)["result"], address);
        let rejected = call("https://alice:secret@example.invalid/team/repo.git");
        assert_eq!(rejected["error"]["code"], -32602);
        assert!(!rejected.to_string().contains("secret"));
    }
}
