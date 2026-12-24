//! The files that the core puts beside a worktree (flow 5 §3.10, F5-J122):
//! the words of others that the prompt of the run names and does not hold.
//! They are not in the worktree, so no run commits them, and no cleanup takes
//! them for uncommitted work.

use std::path::{Path, PathBuf};

use anyhow::Context;
use fc_proto::beside;
use fc_proto::hostlink::v1::TextFile;

fn dir_of(worktree: &Path) -> PathBuf {
    let mut dir = worktree.as_os_str().to_owned();
    dir.push(beside::SUFFIX);
    dir.into()
}

/// Writes `files` beside `worktree`, in place of what a placement of the same
/// attempt before this one left there. `wire::check` held each name to one
/// path segment.
pub fn write(worktree: &Path, files: &[TextFile]) -> anyhow::Result<()> {
    remove(worktree);
    if files.is_empty() {
        return Ok(());
    }
    let dir = dir_of(worktree);
    std::fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for file in files {
        let path = dir.join(&file.name);
        std::fs::write(&path, &file.text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Most worktrees have no files beside them.
pub fn remove(worktree: &Path) {
    std::fs::remove_dir_all(dir_of(worktree)).ok();
}
