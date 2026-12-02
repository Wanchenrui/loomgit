use crate::repository::{Repository, Result};
use gix::{commitgraph, hash::ObjectId, traverse::commit::topo};
use std::{
    collections::{BinaryHeap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    process::{Child, ChildStdout, Stdio},
};

pub(super) type Walk = Box<dyn Iterator<Item = Result<ObjectId>> + Send>;

pub(super) fn ancestors(
    repo: &gix::Repository,
    tips: Vec<ObjectId>,
    graph: Option<std::sync::Arc<commitgraph::Graph>>,
) -> Result<Walk> {
    if tips.is_empty() {
        return Ok(Box::new(std::iter::empty()));
    }
    // Generation strictly decreases across each edge. This frontier visits only the visible
    // prefix, even when some remote tips are many thousands of generations behind HEAD.
    if graph.as_ref().is_some_and(|index| {
        tips.iter().all(|id| {
            index
                .commit_by_id(id)
                .is_some_and(|c| (1..commitgraph::GENERATION_NUMBER_MAX).contains(&c.generation()))
        })
    }) {
        let graph = graph.expect("indexed tips");
        let mut queue = BinaryHeap::new();
        let mut discovered = HashSet::new();
        for id in tips {
            if discovered.insert(id) {
                let c = graph.commit_by_id(id).expect("checked tip");
                queue.push((c.generation(), c.committer_timestamp(), id));
            }
        }
        let walk = IndexedWalk {
            graph,
            queue,
            discovered,
        };
        return Ok(Box::new(walk));
    }
    let walk = topo::Builder::new(repo.objects.clone())
        .with_tips(tips)
        .with_commit_graph(if graph.is_some() {
            repo.commit_graph_if_enabled().map_err(|e| e.to_string())?
        } else {
            None
        })
        .sorting(topo::Sorting::TopoOrder)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Box::new(
        walk.map(|item| item.map(|c| c.id).map_err(|e| e.to_string())),
    ))
}

struct IndexedWalk {
    graph: std::sync::Arc<commitgraph::Graph>,
    queue: BinaryHeap<(u32, u64, ObjectId)>,
    discovered: HashSet<ObjectId>,
}

impl Iterator for IndexedWalk {
    type Item = Result<ObjectId>;

    fn next(&mut self) -> Option<Self::Item> {
        let (_, _, id) = self.queue.pop()?;
        self.discovered.remove(&id);
        let commit = self.graph.commit_by_id(id)?;
        for pos in commit.iter_parents() {
            let pos = match pos {
                Ok(pos) => pos,
                Err(e) => return Some(Err(e.to_string())),
            };
            let parent = self.graph.commit_at(pos);
            let id = parent.id().to_owned();
            if self.discovered.insert(id) {
                self.queue
                    .push((parent.generation(), parent.committer_timestamp(), id));
            }
        }
        Some(Ok(id))
    }
}

pub(super) fn archaeological(
    repo: &Repository,
    tips: &[ObjectId],
    query: &super::Query,
) -> Result<Walk> {
    if tips.is_empty() {
        return Ok(Box::new(std::iter::empty()));
    }
    let mut args: Vec<String> = [
        "--literal-pathspecs",
        "log",
        "--no-patch",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-notes",
        "--no-show-signature",
        "--topo-order",
        "--format=%H",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    if let Some(pickaxe) = &query.pickaxe {
        args.push(format!("-{}{}", pickaxe.mode, pickaxe.text));
    }
    if !query.line_range.is_empty() {
        args.push("-L".into());
        args.push(if query.path.is_empty() {
            query.line_range.clone()
        } else {
            format!("{}:{}", query.line_range, query.path)
        });
    }
    args.extend(tips.iter().map(ToString::to_string));
    if query.line_range.is_empty() {
        args.push("--".into());
        if !query.path.is_empty() {
            args.push(query.path.clone());
        }
    }
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let mut cmd = Repository::command(&repo.cwd, &args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let stderr = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| e.to_string())?;
    let lines = BufReader::new(child.stdout.take().expect("piped git log")).lines();
    Ok(Box::new(GitWalk {
        lines,
        child,
        stderr,
        done: false,
    }))
}

struct GitWalk {
    lines: std::io::Lines<BufReader<ChildStdout>>,
    child: Child,
    stderr: File,
    done: bool,
}

impl Iterator for GitWalk {
    type Item = Result<ObjectId>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(line) = self.lines.next() {
            return Some(
                line.map_err(|e| e.to_string()).and_then(|s| {
                    ObjectId::from_hex(s.trim().as_bytes()).map_err(|e| e.to_string())
                }),
            );
        }
        if self.done {
            return None;
        }
        self.done = true;
        match self.child.wait() {
            Ok(status) if status.success() => None,
            Ok(status) => {
                let mut message = String::new();
                let _ = self.stderr.seek(SeekFrom::Start(0));
                let _ = (&self.stderr).take(8192).read_to_string(&mut message);
                Some(Err(format!("git log ({status}): {}", message.trim())))
            }
            Err(error) => Some(Err(error.to_string())),
        }
    }
}

impl Drop for GitWalk {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
