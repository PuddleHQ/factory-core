//! Mirrors, per-attempt worktrees (flow 5 §3.10), the branch attestation
//! (§3.7) and the cleanup keep rules (flow 6 §8). Every remote call goes
//! through the job's credential helper (§3.9).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anyhow::{Context, bail};
use fc_proto::hostlink::v1::Worktree;
use fc_proto::judged;
use tokio::process::Command;

use crate::config::Config;
use crate::ledger::{AttemptKey, Placed};

/// The `credential.helper` value for one attempt: the daemon binary in its
/// helper mode, asking the daemon's socket for that attempt's token.
#[must_use]
pub fn helper_command(exe: &Path, socket: &Path, key: &AttemptKey) -> String {
    format!(
        "!'{}' git-credential --socket '{}' --job '{}' --attempt {}",
        exe.display(),
        socket.display(),
        key.job_id,
        key.attempt
    )
}

pub async fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .await
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {} in {}: {}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// `git -c credential.helper= -c credential.helper=<ours> <args>`: the empty
/// value drops every helper configured elsewhere.
async fn git_authed(dir: &Path, helper: &str, args: &[&str]) -> anyhow::Result<String> {
    let first = "credential.helper=".to_owned();
    let ours = format!("credential.helper={helper}");
    let mut all = vec!["-c", &first, "-c", &ours];
    all.extend_from_slice(args);
    git(dir, &all).await
}

/// The empty tree, which every repository has. Named as the source of
/// attributes, it makes git read no `.gitattributes` of the commit it checks
/// out or compares.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Git on a commit somebody else wrote. The commit's attributes select no
/// filter, diff driver or text conversion, and no hook, file monitor or
/// submodule the config names runs for it. An older git that has no
/// `--attr-source` fails here, and so places nothing.
async fn git_inert(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let no_attributes = format!("--attr-source={EMPTY_TREE}");
    let mut all = vec![
        no_attributes.as_str(),
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "submodule.recurse=false",
    ];
    all.extend_from_slice(args);
    git(dir, &all).await
}

static MIRROR_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

#[must_use]
pub fn mirror_path(cfg: &Config, repo: &str) -> PathBuf {
    let slug: String = repo
        .trim_end_matches(".git")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cfg.mirror_root
        .join(format!("{}.git", slug.trim_start_matches('_')))
}

#[must_use]
pub fn worktree_path(cfg: &Config, task_id: &str, attempt: u32) -> PathBuf {
    cfg.work_root.join(task_id).join(format!("a{attempt}"))
}

/// Creates the attempt's worktree on `task/<task_id>` (`wt.branch`), from the
/// branch's remote head when it exists, else `start_from_sha`, else the
/// remote head of `base_branch` as this fetch found it. A judged head is
/// placed by `place_judged` instead. Idempotent: a leftover directory of
/// the same attempt is replaced, since nothing was spawned in it.
pub async fn prepare(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    wt: &Worktree,
) -> anyhow::Result<Placed> {
    let mirror = mirror_path(cfg, &wt.repo);
    let lock = MIRROR_LOCKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(mirror.clone())
        .or_default()
        .clone();
    let _guard = lock.lock().await;

    if !mirror.join("HEAD").exists() {
        std::fs::create_dir_all(&cfg.mirror_root)?;
        // A half-made mirror from a failed clone, if any; clone reports any real problem.
        std::fs::remove_dir_all(&mirror).ok();
        let url = cfg.repo_url(&wt.repo);
        git_authed(
            &cfg.mirror_root,
            helper,
            &["clone", "--bare", &url, &mirror.to_string_lossy()],
        )
        .await?;
        git(
            &mirror,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        )
        .await?;
    }
    // With per-worktree config on, a shared `core.bare = true` would make
    // every linked worktree bare too; it moves to the mirror's own
    // `config.worktree` (git-worktree(1), "CONFIGURATION FILE").
    git(&mirror, &["config", "extensions.worktreeConfig", "true"]).await?;
    if git(&mirror, &["config", "--local", "--get", "core.bare"])
        .await
        .is_ok()
    {
        git(&mirror, &["config", "--local", "--unset", "core.bare"]).await?;
        git(&mirror, &["config", "--worktree", "core.bare", "true"]).await?;
    }
    git_authed(&mirror, helper, &["fetch", "--prune", "origin"]).await?;

    let path = worktree_path(cfg, &wt.task_id, key.attempt);
    if path.exists() {
        // Best effort: whatever is left, prune and `worktree add -B` settle it.
        git(
            &mirror,
            &["worktree", "remove", "--force", &path.to_string_lossy()],
        )
        .await
        .ok();
        std::fs::remove_dir_all(&path).ok();
    }
    git(&mirror, &["worktree", "prune"]).await?;
    if wt.judged_head {
        return place_judged(&mirror, &path, wt).await;
    }
    let task_dir = path.parent().context("worktree path has a parent")?;
    detach_siblings(task_dir).await;

    let remote_head = |branch: &str| {
        let commit = format!("refs/remotes/origin/{branch}^{{commit}}");
        let mirror = mirror.clone();
        async move { git(&mirror, &["rev-parse", "--verify", "--quiet", &commit]).await }
    };
    let start = match remote_head(&wt.branch).await {
        Ok(sha) => sha,
        Err(_) if !wt.start_from_sha.is_empty() => wt.start_from_sha.clone(),
        Err(_) => remote_head(&wt.base_branch).await.with_context(|| {
            format!("the remote has no integration branch {:?}", wt.base_branch)
        })?,
    };
    std::fs::create_dir_all(task_dir)?;
    git(
        &mirror,
        &[
            "worktree",
            "add",
            "-B",
            &wt.branch,
            &path.to_string_lossy(),
            &start,
        ],
    )
    .await?;
    git(
        &mirror,
        &["config", &format!("branch.{}.remote", wt.branch), "origin"],
    )
    .await?;
    git(
        &mirror,
        &[
            "config",
            &format!("branch.{}.merge", wt.branch),
            &format!("refs/heads/{}", wt.branch),
        ],
    )
    .await?;
    git(
        &path,
        &[
            "config",
            "--worktree",
            "--replace-all",
            "credential.helper",
            "",
        ],
    )
    .await?;
    git(
        &path,
        &["config", "--worktree", "--add", "credential.helper", helper],
    )
    .await?;
    git(&path, &["config", "--worktree", "push.default", "current"]).await?;
    // A commit starts `git maintenance run --auto` detached, with its cwd in
    // the worktree, and cleanup keeps a worktree that has a live process
    // (flow 6 §8). The mirror's own config leaves it on: the fetch of every
    // `prepare` maintains the object store the worktrees share.
    git(
        &path,
        &["config", "--worktree", "maintenance.auto", "false"],
    )
    .await?;
    Ok(Placed {
        worktree: path,
        branch: wt.branch.clone(),
        base_sha: start,
    })
}

/// Places the commit a run judges (`Worktree.judged_head`) in `dir`: the
/// commit itself, detached and on no branch, in `head`, and its diff against
/// the merge base with the integration branch in `base.diff`. The run starts
/// in `dir`, which is no repository, so the runtime reads the checkout as
/// files and takes no settings from it. The daemon writes the diff, because
/// the run has no shell to ask git for it. No branch of the remote is
/// preferred over the commit, and no credential is configured.
async fn place_judged(mirror: &Path, dir: &Path, wt: &Worktree) -> anyhow::Result<Placed> {
    let head = wt.start_from_sha.as_str();
    let checkout = dir.join(judged::CHECKOUT);
    std::fs::create_dir_all(dir)?;
    git_inert(
        mirror,
        &[
            "worktree",
            "add",
            "--detach",
            &checkout.to_string_lossy(),
            head,
        ],
    )
    .await?;
    // The empty value drops every helper configured elsewhere.
    git(
        &checkout,
        &[
            "config",
            "--worktree",
            "--replace-all",
            "credential.helper",
            "",
        ],
    )
    .await?;
    let integration = format!("refs/remotes/origin/{}", wt.base_branch);
    let base = git(mirror, &["merge-base", &integration, head])
        .await
        .with_context(|| {
            format!(
                "the head has no base on the integration branch {:?}",
                wt.base_branch
            )
        })?;
    let output = format!("--output={}", dir.join(judged::DIFF).display());
    git_inert(
        mirror,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            &output,
            &base,
            head,
        ],
    )
    .await?;
    Ok(Placed {
        worktree: dir.to_owned(),
        branch: String::new(),
        base_sha: head.to_owned(),
    })
}

/// An earlier attempt's worktree of the same task still has the branch
/// checked out; detaching it lets the new attempt take the branch. Its
/// commits stay reachable from its HEAD until cleanup. `prepare` has
/// removed the new attempt's own directory before.
async fn detach_siblings(task_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(task_dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.join(".git").exists() {
            // Best effort: a sibling that keeps the branch fails `worktree add -B` loudly.
            git(&p, &["checkout", "--quiet", "--detach"]).await.ok();
        }
    }
}

/// The remote head of the attempt's branch, read with `git ls-remote` (§3.7);
/// empty when the branch does not exist on the remote.
pub async fn remote_head(worktree: &Path, branch: &str) -> anyhow::Result<String> {
    let out = git(
        worktree,
        &["ls-remote", "origin", &format!("refs/heads/{branch}")],
    )
    .await?;
    Ok(out.split_whitespace().next().unwrap_or("").to_owned())
}

/// Flow 6 §8 keep rules for one worktree, in the order the experiment's
/// `task-cleanup-merged.sh` checked them. `None`: safe to remove.
pub async fn keep_reason(path: &Path) -> Option<String> {
    if has_process_under(path) {
        return Some("live process".to_owned());
    }
    match git(path, &["status", "--porcelain"]).await {
        Ok(s) if !s.is_empty() => return Some("dirty tree".to_owned()),
        Ok(_) => {}
        Err(e) => return Some(format!("unreadable: {e}")),
    }
    match git(
        path,
        &["rev-list", "--count", "HEAD", "--not", "--remotes=origin"],
    )
    .await
    {
        Ok(n) if n != "0" => Some("unpushed commits".to_owned()),
        Ok(_) => None,
        Err(e) => Some(format!("unreadable: {e}")),
    }
}

/// Removes a worktree that passed the keep rules, its local branch when no
/// other worktree holds it, and prunes the list.
pub async fn remove(cfg: &Config, repo: &str, path: &Path, branch: &str) -> anyhow::Result<()> {
    let mirror = mirror_path(cfg, repo);
    git(&mirror, &["worktree", "remove", &path.to_string_lossy()]).await?;
    // Fails while another worktree holds the branch, which then stays.
    git(&mirror, &["branch", "-D", branch]).await.ok();
    git(&mirror, &["worktree", "prune"]).await?;
    Ok(())
}

fn has_process_under(path: &Path) -> bool {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .any(|p| std::fs::read_link(p.path().join("cwd")).is_ok_and(|cwd| cwd.starts_with(path)))
}
