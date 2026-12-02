mod catalog;
mod walk;
pub(crate) use catalog::{RefStamp, Sources};

use crate::repository::{Repository, Result};
use gix::hash::ObjectId;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicU8, Ordering},
        Arc, LazyLock, Mutex, Weak,
    },
    time::{Duration, Instant},
};

const PAGE: usize = 250;
type Labels = HashMap<ObjectId, Vec<String>>;

#[derive(Default)]
pub(crate) struct Sessions {
    entries: Mutex<HashMap<String, (Instant, Arc<Mutex<Saved>>)>>,
    dirty: AtomicU8,
    epoch: AtomicU64,
    catalog: Mutex<Option<catalog::SnapshotSources>>,
}

impl Sessions {
    pub(crate) fn shared(dir: &Path) -> Arc<Self> {
        static REGISTRY: LazyLock<Mutex<HashMap<PathBuf, Weak<Sessions>>>> =
            LazyLock::new(Default::default);
        let mut entries = REGISTRY.lock().unwrap();
        entries.retain(|_, weak| weak.strong_count() != 0);
        if let Some(sessions) = entries.get(dir).and_then(Weak::upgrade) {
            return sessions;
        }
        let sessions = Arc::new(Self::default());
        entries.insert(dir.to_owned(), Arc::downgrade(&sessions));
        sessions
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(crate) fn remember(
        &self,
        repo: &Repository,
        stamp: Option<RefStamp>,
        sources: Sources,
        native: &gix::Repository,
        epoch: u64,
        dirty: bool,
    ) -> Option<String> {
        let stamp = stamp?;
        if RefStamp::read(repo).as_ref() != Some(&stamp) || self.epoch() != epoch {
            return None;
        }
        let version = uuid::Uuid::new_v4().to_string();
        let cached = catalog::SnapshotSources {
            stamp,
            sources,
            native: native.clone().into_sync(),
            version: version.clone(),
            epoch,
            dirty,
        };
        *self.catalog.lock().ok()? = Some(cached);
        Some(version)
    }

    fn pinned(&self, version: &str) -> Option<(gix::Repository, Sources, bool)> {
        let catalog = self.catalog.lock().ok()?;
        let seed = catalog.as_ref()?;
        (seed.version == version && seed.epoch == self.epoch()).then(|| {
            (
                seed.native.to_thread_local(),
                seed.sources.clone(),
                seed.dirty,
            )
        })
    }

    fn sources(
        &self,
        repo: &Repository,
        native: &gix::Repository,
        stamp: Option<RefStamp>,
    ) -> Result<Sources> {
        {
            let mut cache = self.catalog.lock().map_err(|_| "历史引用缓存不可用。")?;
            if let Some(seed) = cache.as_ref() {
                if stamp.as_ref() == Some(&seed.stamp) {
                    return Ok(seed.sources.clone());
                }
                // An independent query observed new refs before delivery of the watcher event.
                *cache = None;
            }
        }
        let head = native
            .head()
            .map_err(|e| e.to_string())?
            .id()
            .map(|id| id.detach());
        let mut sources = Sources::new(head);
        let refs = native.references().map_err(|e| e.to_string())?;
        for entry in refs.all().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let full = entry.name().as_bstr().to_string();
            let Some((kind, name)) = full.strip_prefix("refs/").and_then(|s| s.split_once('/'))
            else {
                continue;
            };
            if !matches!(kind, "heads" | "remotes" | "tags") {
                continue;
            }
            if let Some(target) = entry.target().try_name() {
                if kind == "remotes" && name.ends_with("/HEAD") {
                    sources
                        .defaults
                        .push((!name.starts_with("origin/"), target.as_bstr().to_string()));
                }
                continue;
            }
            let id = if kind == "tags" {
                let id = entry.peel_to_id().map_err(|e| e.to_string())?.detach();
                if native.find_commit(id).is_err() {
                    continue;
                }
                id
            } else {
                entry.id().detach()
            };
            sources.add(kind, name, id);
            if kind == "heads" {
                if let Some(Ok(name)) =
                    entry.remote_tracking_ref_name(gix::remote::Direction::Fetch)
                {
                    sources.tracked.insert(name.shorten().to_string());
                }
            }
        }
        sources.graph = native
            .commit_graph_if_enabled()
            .map_err(|e| e.to_string())?
            .map(Arc::new);
        sources.set_stashes(&repo.stashes_with_native(native)?);
        Ok(sources)
    }

    pub(crate) fn observe_files(&self, dirty: bool) {
        self.dirty
            .store(if dirty { 2 } else { 1 }, Ordering::Relaxed);
    }
}

struct Saved {
    cursor: Cursor,
    offset: usize,
    last: Option<(usize, usize, Value)>,
}

#[derive(Clone, Debug, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
struct Query {
    smartlog: bool,
    search: String,
    author: String,
    since: String,
    until: String,
    #[serde(alias = "ref")]
    reference: String,
    branch: String,
    tag: String,
    path: String,
    pickaxe: Option<Pickaxe>,
    line_range: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Pickaxe {
    mode: String,
    text: String,
}

impl Query {
    fn filtered(&self) -> bool {
        !self.search.is_empty()
            || !self.author.is_empty()
            || !self.since.is_empty()
            || !self.until.is_empty()
            || self.archaeology()
    }

    fn archaeology(&self) -> bool {
        !self.path.is_empty() || !self.line_range.is_empty() || self.pickaxe.is_some()
    }

    fn revision(&self) -> Result<Option<String>> {
        let mut names = Vec::new();
        if !self.reference.is_empty() {
            names.push(self.reference.clone());
        }
        if !self.branch.is_empty() {
            names.push(self.branch.clone());
        }
        if !self.tag.is_empty() {
            names.push(format!("refs/tags/{}", self.tag));
        }
        if names.len() > 1 {
            return Err("请选择一个分支、标签或起点。".into());
        }
        Ok(names.pop())
    }
}

impl Repository {
    pub fn invalidate_history_view(&self, status: bool) {
        if status {
            self.history.dirty.store(0, Ordering::Relaxed);
        }
        self.history.epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub fn history_query(&self, params: &Value) -> Result<Value> {
        let token = params["cursor"].as_str();
        let limit = match params.get("limit") {
            None => PAGE,
            Some(value) => value
                .as_u64()
                .filter(|n| (1..=1000).contains(n))
                .ok_or("limit 须在 1 至 1000 之间。")? as usize,
        };
        let query: Query = serde_json::from_value(params.clone()).map_err(|e| e.to_string())?;
        let (key, offset) = if let Some(token) = token {
            let (id, offset) = token.split_once(':').ok_or("历史游标格式有误。")?;
            (
                id.to_owned(),
                offset.parse::<usize>().map_err(|_| "历史游标格式有误。")?,
            )
        } else {
            (uuid::Uuid::new_v4().to_string(), 0)
        };
        if params["close"] == true {
            self.history
                .entries
                .lock()
                .map_err(|_| "历史会话不可用。")?
                .remove(&key);
            return Ok(Value::Null);
        }
        let session = if token.is_some() {
            let mut entries = self
                .history
                .entries
                .lock()
                .map_err(|_| "历史会话不可用。")?;
            let (touched, session) = entries
                .get_mut(&key)
                .ok_or("历史游标已过期，请重新查询。")?;
            *touched = Instant::now();
            session.clone()
        } else {
            let cursor = Cursor::start(self, query.clone(), params["snapshotVersion"].as_str())?;
            Arc::new(Mutex::new(Saved {
                cursor,
                offset: 0,
                last: None,
            }))
        };
        let mut saved = session.lock().map_err(|_| "历史分页失败。")?;
        if query != Query::default() && query != saved.cursor.query {
            return Err("历史游标与筛选条件不符。".into());
        }
        if let Some((previous, size, response)) = &saved.last {
            if *previous == offset && *size == limit {
                return Ok(response.clone());
            }
        }
        if offset != saved.offset {
            return Err("历史游标页序不符，请重新查询。".into());
        }
        let (commits, more) = saved.cursor.page(limit)?;
        saved.offset += commits.len();
        let next = more.then(|| format!("{key}:{}", saved.offset));
        let result =
            json!({"commits": commits, "cursor": next, "workingTree": saved.cursor.working_tree});
        if token.is_some() {
            saved.last = Some((offset, limit, result.clone()));
        }
        drop(saved);
        if token.is_none() && more {
            let mut entries = self
                .history
                .entries
                .lock()
                .map_err(|_| "历史会话不可用。")?;
            entries.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(600));
            if entries.len() >= 16 {
                if let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, (time, _))| *time)
                    .map(|(key, _)| key.clone())
                {
                    entries.remove(&oldest);
                }
            }
            entries.insert(key, (Instant::now(), session));
        }
        Ok(result)
    }
}

struct Cursor {
    native: gix::Repository,
    walk: std::iter::Peekable<walk::Walk>,
    labels: Labels,
    local_names: HashSet<String>,
    remote_names: HashSet<String>,
    mainline: HashSet<ObjectId>,
    main: Option<ObjectId>,
    foldable: HashSet<ObjectId>,
    visible: HashSet<ObjectId>,
    focus: bool,
    lanes: Vec<Option<ObjectId>>,
    query: Query,
    search: String,
    author: String,
    since: Option<i64>,
    until: Option<i64>,
    working_tree: bool,
}

fn date_bound(s: &str, end: bool) -> Result<Option<i64>> {
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let time = if end { (23, 59, 59) } else { (0, 0, 0) };
        return Ok(date
            .and_hms_opt(time.0, time.1, time.2)
            .map(|date| date.and_utc().timestamp()));
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|date| Some(date.timestamp()))
        .map_err(|_| "日期使用 YYYY-MM-DD 或 RFC 3339 格式。".into())
}

// Resolve the name against the pinned snapshot and let gix apply Git's ancestry suffix.
fn anchored_revision(
    spec: &str,
    names: &HashMap<String, ObjectId>,
    head: Option<ObjectId>,
) -> Result<String> {
    let (name, suffix) = spec.split_at(spec.find(['~', '^']).unwrap_or(spec.len()));
    let id = if name == "HEAD" || name == "@" || name.is_empty() {
        head
    } else {
        names.get(name).copied().or_else(|| {
            ["refs/tags/", "refs/heads/", "refs/remotes/"]
                .iter()
                .find_map(|prefix| names.get(&format!("{prefix}{name}")).copied())
        })
    };
    if let Some(id) = id {
        return Ok(format!("{id}{suffix}"));
    }
    if name.len() >= 4 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(spec.to_owned());
    }
    Err(format!("当前快照中没有引用 {name}。"))
}

impl Cursor {
    fn start(repo: &Repository, query: Query, version: Option<&str>) -> Result<Self> {
        let (mut native, sources, pinned_dirty) = if let Some((native, sources, dirty)) =
            version.and_then(|key| repo.history.pinned(key))
        {
            (native, sources, Some(dirty))
        } else {
            // Standalone requests verify the live references and configuration independently.
            let (native, stamp) = std::thread::scope(|scope| -> Result<_> {
                let refs = scope.spawn(|| RefStamp::read(repo));
                let native = repo.native(false)?;
                let stamp = refs.join().map_err(|_| "历史引用读取中断")?;
                Ok((native, stamp))
            })?;
            let sources = repo.history.sources(repo, &native, stamp)?;
            (native, sources, None)
        };
        native.object_cache_size_if_unset(4 * 1024 * 1024);
        let Sources {
            graph,
            head,
            mut labels,
            names,
            tips,
            branch_tips,
            tracked: mut local_names,
            remotes: remote_names,
            mut defaults,
            stashes,
        } = sources;
        let mut tips = if query.smartlog { branch_tips } else { tips };
        defaults.sort();
        let default_ref = defaults.first().map(|(_, name)| name.as_str()).or_else(|| {
            [
                "refs/heads/main",
                "refs/heads/master",
                "refs/heads/trunk",
                "refs/remotes/origin/main",
                "refs/remotes/origin/master",
            ]
            .into_iter()
            .find(|r| names.contains_key(*r))
        });
        let main = default_ref
            .and_then(|name| names.get(name))
            .copied()
            .or(head);
        if let Some(name) = default_ref.and_then(|n| n.strip_prefix("refs/remotes/")) {
            local_names.insert(name.into());
        }
        if query.smartlog {
            for (id, name) in stashes {
                labels.entry(id).or_default().push(name);
                tips.insert(id);
            }
        }
        let revision = query.revision()?;
        let scoped = revision.is_some();
        if let Some(revision) = revision {
            let revision = if pinned_dirty.is_some() {
                anchored_revision(&revision, &names, head)?
            } else {
                revision
            };
            let spec = format!("{revision}^{{commit}}");
            let id = native
                .rev_parse_single(spec.as_str())
                .map_err(|e| e.to_string())?
                .detach();
            tips = [id].into();
        } else if !query.line_range.is_empty() {
            tips = head.into_iter().collect();
        }
        if let Some(p) = &query.pickaxe {
            if !matches!(p.mode.as_str(), "S" | "G") || p.text.is_empty() {
                return Err("Pickaxe 须指定 S/G 和搜索内容。".into());
            }
            if !query.line_range.is_empty() {
                return Err("行演进和 Pickaxe 需要分别查询。".into());
            }
        }
        let mut tips: Vec<_> = tips.into_iter().collect();
        tips.sort();
        let since = date_bound(&query.since, false)?;
        let until = date_bound(&query.until, true)?;
        let walk = if query.archaeology() {
            walk::archaeological(repo, &tips, &query)?
        } else {
            walk::ancestors(&native, tips, graph)?
        };
        let email = native
            .config_snapshot()
            .string("user.email")
            .map(|s| s.to_string().to_ascii_lowercase())
            .unwrap_or_default();
        let cutoff = chrono::Utc::now().timestamp() - 14 * 86400;
        let mut foldable = HashSet::new();
        if query.smartlog {
            for (id, refs) in &labels {
                if refs
                    .iter()
                    .any(|r| remote_names.contains(r) && !local_names.contains(r))
                {
                    let tip = native.find_commit(*id).map_err(|e| e.to_string())?;
                    let author = tip.author().map_err(|e| e.to_string())?;
                    if tip.time().map_err(|e| e.to_string())?.seconds < cutoff
                        && (email.is_empty()
                            || !author.email.eq_ignore_ascii_case(email.as_bytes()))
                    {
                        foldable.insert(*id);
                    }
                }
            }
        }
        let focus = query.smartlog && !query.filtered() && !scoped;
        let working_tree = if !focus {
            false
        } else if let Some(dirty) = pinned_dirty {
            dirty
        } else {
            match repo.history.dirty.load(Ordering::Relaxed) {
                0 => !repo.state()?["files"].as_array().is_none_or(Vec::is_empty),
                dirty => dirty == 2,
            }
        };
        Ok(Self {
            native,
            walk: walk.peekable(),
            labels,
            local_names,
            remote_names,
            mainline: main.into_iter().collect(),
            main,
            foldable,
            visible: main.into_iter().collect(),
            focus,
            lanes: if working_tree {
                head.map(Some).into_iter().collect()
            } else {
                Vec::new()
            },
            search: query.search.to_lowercase(),
            author: query.author.to_lowercase(),
            since,
            until,
            query,
            working_tree,
        })
    }

    fn page(&mut self, limit: usize) -> Result<(Vec<Value>, bool)> {
        let mut rows = Vec::with_capacity(limit);
        while rows.len() < limit {
            let Some(id) = self.walk.next().transpose()? else {
                break;
            };
            let commit = self.native.find_commit(id).map_err(|e| e.to_string())?;
            let parents: Vec<_> = commit.parent_ids().map(|id| id.detach()).collect();
            let on_main = self.mainline.remove(&id);
            if on_main && self.query.smartlog {
                self.mainline.extend(&parents);
            }
            let author = commit.author().map_err(|e| e.to_string())?;
            let time = commit.time().map_err(|e| e.to_string())?.seconds;
            if self.since.is_some_and(|t| time < t) || self.until.is_some_and(|t| time > t) {
                continue;
            }
            if !self.author.is_empty()
                && !author
                    .name
                    .to_string()
                    .to_lowercase()
                    .contains(&self.author)
                && !author
                    .email
                    .to_string()
                    .to_lowercase()
                    .contains(&self.author)
            {
                continue;
            }
            if !self.search.is_empty()
                && !id.to_string().contains(&self.search)
                && !commit
                    .message_raw_sloppy()
                    .to_string()
                    .to_lowercase()
                    .contains(&self.search)
            {
                continue;
            }
            let mut refs = self.labels.remove(&id).unwrap_or_default();
            if self.foldable.contains(&id) {
                let merged = on_main
                    || ((self.query.archaeology() || self.query.revision()?.is_some())
                        && self.main.is_some_and(|main| {
                            self.native
                                .merge_base(main, id)
                                .is_ok_and(|base| base.detach() == id)
                        }));
                if merged {
                    refs.retain(|name| {
                        !self.remote_names.contains(name) || self.local_names.contains(name)
                    });
                }
            }
            let mut edges = parents.as_slice();
            let mut shown = Vec::new();
            if self.focus {
                let connected = self.visible.remove(&id);
                if !connected && refs.is_empty() {
                    continue;
                }
                if on_main && parents.len() > 1 {
                    // A stale remote which is the merged side of this commit is already in
                    // main's history. Keep the merge and first parent; separate active tips
                    // can still reach and display this side through their own paths.
                    shown.push(parents[0]);
                    shown.extend(
                        parents
                            .iter()
                            .skip(1)
                            .filter(|p| !self.foldable.contains(*p)),
                    );
                    edges = &shown;
                }
                self.visible.extend(edges);
            }
            if self.query.filtered() {
                edges = &[];
            }
            rows.push(commit_row(&commit, &parents, refs, &mut self.lanes, edges)?);
        }
        Ok((rows, self.walk.peek().is_some()))
    }
}

pub(crate) fn preview(
    native: &gix::Repository,
    tips: Vec<ObjectId>,
    labels: HashMap<String, Vec<String>>,
    graph: Option<Arc<gix::commitgraph::Graph>>,
) -> Result<Vec<Value>> {
    let mut lanes = Vec::new();
    // The shelf is a compact preview. The full canvas opens its own pageable traversal.
    walk::ancestors(native, tips, graph)?
        .take(64)
        .map(|item| {
            let id = item?;
            let commit = native.find_commit(id).map_err(|e| e.to_string())?;
            let parents: Vec<_> = commit.parent_ids().map(|id| id.detach()).collect();
            commit_row(
                &commit,
                &parents,
                labels.get(&id.to_string()).cloned().unwrap_or_default(),
                &mut lanes,
                &parents,
            )
        })
        .collect()
}

fn commit_row(
    commit: &gix::Commit<'_>,
    parents: &[ObjectId],
    refs: Vec<String>,
    lanes: &mut Vec<Option<ObjectId>>,
    edges: &[ObjectId],
) -> Result<Value> {
    const COLORS: [&str; 6] = [
        "#AAF7B3", "#C6A1CE", "#8AB2D1", "#FFC09A", "#8AC1A0", "#EFEDBD",
    ];
    let hash = commit.id.to_string();
    let author = commit.author().map_err(|e| e.to_string())?;
    let when = author.time().map_err(|e| e.to_string())?;
    let date = chrono::DateTime::from_timestamp(when.seconds, 0)
        .and_then(|date| {
            chrono::FixedOffset::east_opt(when.offset).map(|offset| date.with_timezone(&offset))
        })
        .map(|date| date.to_rfc3339())
        .unwrap_or_default();
    let (lane, incoming, through, outgoing) = layout(lanes, commit.id, edges);
    let message = commit
        .message()
        .map_err(|e| e.to_string())?
        .summary()
        .to_string();
    Ok(
        json!({"hash":hash,"shortHash":&hash[..8],"author":author.name.to_string(),"date":date,"message":message,
        "parents":parents.iter().map(ToString::to_string).collect::<Vec<_>>(),"refs":refs,
        "foldedParents":if edges.is_empty() { 0 } else { parents.len()-edges.len() }, "color":COLORS[lane % COLORS.len()],
        "lane":lane,"incoming":incoming,"through":through,"outgoing":outgoing}),
    )
}

fn layout(
    lanes: &mut Vec<Option<ObjectId>>,
    id: ObjectId,
    parents: &[ObjectId],
) -> (usize, bool, Vec<usize>, Vec<usize>) {
    let incoming = lanes.iter().position(|slot| *slot == Some(id));
    let lane = incoming
        .or_else(|| lanes.iter().position(Option::is_none))
        .unwrap_or(lanes.len());
    if lane == lanes.len() {
        lanes.push(None);
    } else {
        lanes[lane] = None;
    }
    let through = lanes
        .iter()
        .enumerate()
        .filter_map(|(i, slot)| slot.map(|_| i))
        .collect();
    let mut outgoing = Vec::new();
    for parent in parents {
        let target = lanes
            .iter()
            .position(|slot| *slot == Some(*parent))
            .unwrap_or_else(|| {
                let empty = if lanes[lane].is_none() {
                    lane
                } else {
                    lanes
                        .iter()
                        .position(Option::is_none)
                        .unwrap_or(lanes.len())
                };
                if empty == lanes.len() {
                    lanes.push(Some(*parent));
                } else {
                    lanes[empty] = Some(*parent);
                }
                empty
            });
        outgoing.push(target);
    }
    while lanes.last() == Some(&None) {
        lanes.pop();
    }
    (lane, incoming.is_some(), through, outgoing)
}

#[cfg(test)]
mod benchmark {
    use super::*;

    // Run against the repository generated by tests/history-m3.cjs --create.
    #[test]
    #[ignore = "requires LOOMGIT_HISTORY_FIXTURE with 100,000+ commits"]
    fn first_page_phases() {
        let path = std::env::var("LOOMGIT_HISTORY_FIXTURE").expect("LOOMGIT_HISTORY_FIXTURE");
        let start = Instant::now();
        let repo = Repository::open(path).unwrap();
        let open = start.elapsed();
        let snapshot = repo.snapshot().unwrap();
        let snap = start.elapsed();
        let native = repo.native(false).unwrap();
        let read = start.elapsed();
        let sources = repo
            .history
            .sources(&repo, &native, RefStamp::read(&repo))
            .unwrap();
        let sources_time = start.elapsed();
        let mut walk =
            walk::ancestors(&native, sources.tips.into_iter().collect(), sources.graph).unwrap();
        assert!(walk.next().unwrap().is_ok());
        let walk_time = start.elapsed();
        let mut cursor = Cursor::start(&repo, Query::default(), None).unwrap();
        let cursor_time = start.elapsed();
        let (page, more) = cursor.page(PAGE).unwrap();
        assert!(more && page.len() == PAGE);
        let rows_time = start.elapsed();
        let mut pinned =
            Cursor::start(&repo, Query::default(), snapshot["historyVersion"].as_str()).unwrap();
        let (pinned_page, _) = pinned.page(PAGE).unwrap();
        let pinned_time = start.elapsed();
        assert_eq!(pinned_page, page);
        eprintln!("open={open:?} snapshot={:?} native={:?} catalog={:?} graph={:?} new_query={:?} rows={:?} pinned_setup_and_rows={:?} preview={}",
            snap-open,read-snap,sources_time-read,walk_time-sources_time,cursor_time-walk_time,rows_time-cursor_time,pinned_time-rows_time,
            snapshot["commits"].as_array().unwrap().len());
    }
}
