use crate::{repository::Result, Repository};
use gix::bstr::ByteSlice;
use std::path::Path;

pub struct IgnoreMatcher {
    repo: gix::Repository,
    index: gix::worktree::Index,
    stack: gix::worktree::Stack,
}

impl IgnoreMatcher {
    pub fn new(repo: &Repository, refresh_config: bool) -> Result<Self> {
        let repo = repo.native(refresh_config)?;
        let index = repo.index_or_empty().map_err(|e| e.to_string())?;
        let source = gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped;
        let stack = repo
            .excludes(&index, None, source)
            .map_err(|e| e.to_string())?
            .detach();
        Ok(Self { repo, index, stack })
    }

    pub fn ignored(&mut self, relative: &Path, is_dir: bool) -> bool {
        let path = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(relative));
        if self.index.entry_by_path(path.as_bstr()).is_some() {
            return false;
        }
        if relative.extension().is_some_and(|ext| ext == "lock") {
            return true;
        }
        let mode = is_dir.then_some(gix::index::entry::Mode::DIR);
        self.stack
            .at_path(relative, mode, &self.repo.objects)
            .is_ok_and(|entry| entry.is_excluded())
    }
}
