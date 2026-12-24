//! Mirrors, per-attempt worktrees (flow 5 §3.10), the branch attestation
//! (§3.7) and the cleanup keep rules (flow 6 §8). Every remote call goes
//! through the job's credential helper (§3.9).

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, bail};
use fc_proto::hostlink::v1::Worktree;
use fc_proto::judged;
use nix::errno::Errno;
use nix::fcntl::{OFlag, open};
use nix::sys::signal::{Signal, killpg};
use nix::sys::stat::Mode;
use nix::unistd::Pid;
use tokio::process::Command;
use tokio::time::Instant;

use crate::attempt::{MARKER_VAR, marker};
use crate::config::Config;
use crate::kill;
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
    let out = command(dir, args).output().await.context("running git")?;
    answer(dir, args, &out)
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// What git printed, or an error that names the command and holds what git
/// said about it.
fn answer(dir: &Path, args: &[&str], out: &Output) -> anyhow::Result<String> {
    if !out.status.success() {
        bail!(
            "git {} in {}: {}",
            args.join(" "),
            dir.display(),
            failure(out)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// How many bytes an error holds of each end of a command's complaint.
const COMPLAINT_END: usize = 2048;

/// Why a command failed: what it wrote to its standard error, or its exit
/// status when it wrote nothing. Of a long text it holds the first lines and
/// the last, where git names the cause.
///
/// The text goes to the core. `rm` writes a line for each file that it cannot
/// remove, and a message over gRPC's 4 MiB ends every session that sends it,
/// so nothing behind it in the spool would arrive.
fn failure(out: &Output) -> String {
    let text = String::from_utf8_lossy(&out.stderr);
    let text = text.trim();
    if text.is_empty() {
        return out.status.to_string();
    }
    if text.len() <= 2 * COMPLAINT_END {
        return text.to_owned();
    }
    let first = &text[..text.floor_char_boundary(COMPLAINT_END)];
    let first = first.rfind('\n').map_or(first, |end| &first[..end]);
    let last = &text[text.ceil_char_boundary(text.len() - COMPLAINT_END)..];
    let last = last.split_once('\n').map_or(last, |(_, whole)| whole);
    let left_out = text.len() - first.len() - last.len();
    format!("{first}\n... {left_out} bytes left out ...\n{last}")
}

/// Gives git our credential helper and no other: the empty value drops every
/// helper configured elsewhere.
fn authed(helper: &str) -> [String; 4] {
    [
        "-c".to_owned(),
        "credential.helper=".to_owned(),
        "-c".to_owned(),
        format!("credential.helper={helper}"),
    ]
}

/// `git -c credential.helper= -c credential.helper=<ours> <args>`.
async fn git_authed(dir: &Path, helper: &str, args: &[&str]) -> anyhow::Result<String> {
    let authed = authed(helper);
    let mut all: Vec<&str> = authed.iter().map(String::as_str).collect();
    all.extend_from_slice(args);
    git(dir, &all).await
}

/// The empty tree, which every repository has. Named as the source of
/// attributes, it makes git read no `.gitattributes` of the commit it checks
/// out or compares.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The placement of a judged head: when it has to be over, and the attempt
/// it is for.
struct Placement {
    length: Duration,
    until: Instant,
    /// The attempt's `FC_ATTEMPT`. Its git processes carry it, so the sweep
    /// of the next daemon finds those that outlive this one (F5-J51).
    marker: String,
}

/// Kills the process group when dropped, so no git process outlives the call
/// that started it: not at the limit, and not when the placement is dropped
/// half-way. A fetch has children (the transport, the credential helper,
/// `index-pack`), so a kill of git alone would leave them.
struct KillGroup(Pid);

impl Drop for KillGroup {
    fn drop(&mut self) {
        // The group is gone already when git ended by itself.
        killpg(self.0, Signal::SIGKILL).ok();
    }
}

/// How long the daemon waits for git processes it has killed. Longer than
/// that takes only one that is stuck in the kernel.
const KILLED_LIMIT: Duration = Duration::from_secs(10);

/// Git in the repository of a judged head (`place_judged`), on a commit
/// somebody else wrote. The only config it reads is that repository's own,
/// which names no remote, filter, driver, hook or monitor: not the user's
/// config and not the system's. It reads no attributes of the commit and no
/// attributes file of the user, so no attribute changes a checked-out file or
/// hides a file's diff. It has no home directory, or a login in `~/.netrc`
/// would go to the remote before the helper's. A git older than 2.41 has no
/// `--attr-source` and fails here, and so places nothing.
async fn git_judged(repo: &Path, placement: &Placement, args: &[&str]) -> anyhow::Result<String> {
    git_judged_to(repo, placement, args, Stdio::piped()).await
}

/// `git_judged` with another standard output. With a file there, git puts
/// what it prints into the file as it is, and returns nothing here.
async fn git_judged_to(
    repo: &Path,
    placement: &Placement,
    args: &[&str],
    stdout: Stdio,
) -> anyhow::Result<String> {
    let no_attributes = format!("--attr-source={EMPTY_TREE}");
    let mut all = vec![
        no_attributes.as_str(),
        "-c",
        "core.attributesFile=/dev/null",
    ];
    all.extend_from_slice(args);
    let mut git = command(repo, &all);
    git.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("HOME", "/dev/null")
        .stdout(stdout);
    let Some(out) = output_until(git, &placement.marker, placement.until).await? else {
        bail!(
            "git {} in {}: stopped, the placement has a limit of {} s",
            all.join(" "),
            repo.display(),
            placement.length.as_secs()
        );
    };
    answer(repo, &all, &out)
}

/// Runs `git` in a process group of its own that carries `marker`. At `until`
/// the group is killed, and there is no output.
async fn output_until(
    mut git: Command,
    marker: &str,
    until: Instant,
) -> anyhow::Result<Option<Output>> {
    let git = git
        .env(MARKER_VAR, marker)
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("running git")?;
    let pid = git.id().context("git has a pid")?;
    let group = KillGroup(Pid::from_raw(pid.try_into()?));
    let mut output = std::pin::pin!(git.wait_with_output());
    let Ok(out) = tokio::time::timeout_at(until, &mut output).await else {
        drop(group);
        // The output ends when the last process of the group has closed it,
        // and from then on none of them writes to the repository.
        tokio::time::timeout(KILLED_LIMIT, output).await.ok();
        return Ok(None);
    };
    Ok(Some(out.context("running git")?))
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
/// placed by `place_judged` instead, without the mirror and its lock.
/// Idempotent: a leftover directory of the same attempt is replaced, since
/// nothing was spawned in it.
pub async fn prepare(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    wt: &Worktree,
) -> anyhow::Result<Placed> {
    let path = worktree_path(cfg, &wt.task_id, key.attempt);
    if wt.judged_head {
        return place_judged(cfg, helper, key, &path, wt).await;
    }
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

/// The directory of a placement that is not over. Dropped before `placed`
/// is set, it removes the directory: the core learns a path from `Started`
/// only, so nothing else would ever remove it.
struct Unfinished {
    dir: JudgedDir,
    placed: bool,
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if !self.placed {
            self.dir.delete().ok();
        }
    }
}

/// The directory of one attempt that judges a head, whether it is there or
/// not. The job's directory above it is held open, and was opened without
/// following a link. Every deletion goes through that handle, so a link in
/// the place of the job's directory leads nowhere, also one put there later.
struct JudgedDir {
    of_job: OwnedFd,
    attempt: u32,
}

impl JudgedDir {
    /// `None` when the job has no directory. `job_id` is one path segment
    /// (`wire::check`).
    fn open(cfg: &Config, job_id: &str, attempt: u32) -> anyhow::Result<Option<Self>> {
        let path = cfg.work_root.join(job_id);
        let flags = OFlag::from_iter([OFlag::O_DIRECTORY, OFlag::O_NOFOLLOW, OFlag::O_CLOEXEC]);
        match open(&path, flags, Mode::empty()) {
            Ok(of_job) => Ok(Some(Self { of_job, attempt })),
            Err(Errno::ENOENT) => Ok(None),
            Err(e) => bail!("opening {}: {e}", path.display()),
        }
    }

    /// The job's directory by its handle. Named by this process's id, because
    /// `rm` is another process.
    fn of_job(&self) -> PathBuf {
        let (daemon, fd) = (std::process::id(), self.of_job.as_raw_fd());
        PathBuf::from(format!("/proc/{daemon}/fd/{fd}"))
    }

    fn path(&self) -> PathBuf {
        self.of_job().join(format!("a{}", self.attempt))
    }

    /// `/proc` names the working directory of a process without links, so
    /// this looks for the directory's own name.
    fn has_process(&self) -> std::io::Result<bool> {
        let of_job = std::fs::read_link(self.of_job())?;
        Ok(has_process_under(
            &of_job.join(format!("a{}", self.attempt)),
        ))
    }

    /// Deletes the directory, if it is there. It removes a link and never
    /// what the link names.
    ///
    /// `rm` and not `remove_dir_all`, which holds a descriptor for each level
    /// of the tree. Git checks out a head with 1,990 directories one in the
    /// other, and under the usual limit of 1,024 that tree could never be
    /// deleted.
    fn delete(&self) -> anyhow::Result<()> {
        let mut rm = std::process::Command::new("rm");
        rm.env("LC_ALL", "C").args(["-rf", "--"]).arg(self.path());
        let out = rm.output().context("running rm")?;
        if !out.status.success() {
            bail!("{}", failure(&out));
        }
        Ok(())
    }
}

/// The integration branch's tip in the repository of a judged head.
const JUDGED_BASE: &str = "refs/judged/base";

/// Places the commit a run judges (`Worktree.judged_head`) in `dir`: the
/// commit itself, detached and on no branch, in `head`, its diff against
/// the merge base with the integration branch in `base.diff`, and each text
/// of the core that is not empty in its file: `last_failure`,
/// `previous_verdict` and `task_text`. The run starts in `dir`, which is no
/// repository, so the runtime reads the checkout as files and takes no
/// settings from it. The daemon writes the diff, because the run has no shell
/// to ask git for it.
///
/// `head` is a repository of its own, and the commit and the integration
/// branch come into it straight from the remote. A run with a shell shares
/// the mirror and can write its refs, its config and its objects, so nothing
/// here comes from the mirror. The fetch names the URL and the helper on its
/// command line: the repository keeps no remote and no credential helper.
async fn place_judged(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    dir: &Path,
    wt: &Worktree,
) -> anyhow::Result<Placed> {
    let length = Duration::from_secs(cfg.judged_placement_s);
    let placement = Placement {
        length,
        until: Instant::now() + length,
        marker: marker(cfg, key),
    };
    let head = wt.start_from_sha.as_str();
    let checkout = dir.join(judged::CHECKOUT);
    let of_job = cfg.work_root.join(&wt.task_id);
    std::fs::create_dir_all(&of_job).with_context(|| format!("creating {}", of_job.display()))?;
    let judged_dir = JudgedDir::open(cfg, &wt.task_id, key.attempt)?;
    let judged_dir = judged_dir.context("the directory of the job is gone")?;
    judged_dir.delete()?;
    std::fs::create_dir(judged_dir.path())?;
    let mut unfinished = Unfinished {
        dir: judged_dir,
        placed: false,
    };
    // No template: a template directory can hold hooks and `info/attributes`.
    let init = ["init", "--quiet", "--template=", judged::CHECKOUT];
    git_judged(dir, &placement, &init).await?;
    let authed = authed(helper);
    let url = cfg.repo_url(&wt.repo);
    let base = format!("+refs/heads/{}:{JUDGED_BASE}", wt.base_branch);
    let mut fetch: Vec<&str> = authed.iter().map(String::as_str).collect();
    fetch.extend([
        "fetch",
        "--quiet",
        "--no-tags",
        // FETCH_HEAD would hold the URL.
        "--no-write-fetch-head",
        // Maintenance can detach, and then no kill of the group reaches it.
        "--no-auto-maintenance",
        &url,
        head,
        &base,
    ]);
    git_judged(&checkout, &placement, &fetch).await?;
    kill::at(kill::REVIEW, "placement-after-fetch");
    git_judged(
        &checkout,
        &placement,
        &["checkout", "--quiet", "--detach", head],
    )
    .await?;
    // A checkout that could not write all of a file still exits 0, so its
    // files are compared with the index. The refresh reads a file again whose
    // times changed. With `-q` it leaves a file with other content to
    // `diff-files`, and fails only when it cannot do its work.
    git_judged(&checkout, &placement, &["update-index", "-q", "--refresh"]).await?;
    let changed = ["diff-files", "--quiet", "--ignore-submodules"];
    git_judged(&checkout, &placement, &changed)
        .await
        .context("the checkout does not hold the files of the head")?;
    let main = &wt.base_branch;
    let bases = git_judged(
        &checkout,
        &placement,
        &["merge-base", "--all", JUDGED_BASE, head],
    )
    .await
    .with_context(|| format!("the head has no base on the integration branch {main:?}"))?;
    // The diff from one base of several shows only a part of what the merge
    // of the head changes. The author of the head can choose which part.
    if bases.contains('\n') {
        bail!(
            "the head has {} merge bases with {main}, and a diff from one of them can hide a \
             change; merge {main} into the head, which makes the base unique",
            bases.lines().count()
        );
    }
    let diff = dir.join(judged::DIFF);
    // Git checks every write to its standard output, up to the last flush, and
    // exits 128 when one fails. With `--output=<file>` it exits 0 all the same.
    let file = std::fs::File::create(&diff)?;
    // `.gitmodules` of the head can say that a submodule's change is ignored.
    let args = ["diff", "--ignore-submodules=none", &bases, head];
    git_judged_to(&checkout, &placement, &args, file.into()).await?;
    if std::fs::metadata(&diff)?.len() == 0 {
        bail!("the head changes nothing against {main}");
    }
    for (name, text) in [
        (judged::LAST_FAILURE, &wt.last_failure),
        (judged::PREVIOUS_VERDICT, &wt.previous_verdict),
        (judged::TASK, &wt.task_text),
    ] {
        if !text.is_empty() {
            std::fs::write(dir.join(name), text).with_context(|| format!("writing {name}"))?;
        }
    }
    unfinished.placed = true;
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

/// How often the head is asked for before the result goes without it.
const REMOTE_HEAD_TRIES: u32 = 3;
const REMOTE_HEAD_PAUSE: Duration = Duration::from_secs(2);

/// The remote head of the attempt's branch, read with `git ls-remote` (§3.7);
/// empty when the branch does not exist on the remote. A try that fails or
/// takes `remote_head_try_s` is followed by another, and the last one's error
/// is returned (F5-J80).
pub async fn remote_head(
    cfg: &Config,
    key: &AttemptKey,
    placed: &Placed,
) -> anyhow::Result<String> {
    for _ in 1..REMOTE_HEAD_TRIES {
        match ls_remote(cfg, key, placed).await {
            Ok(head) => return Ok(head),
            Err(e) => crate::log(&format!("the head of {key:?} is asked for again: {e:#}")),
        }
        tokio::time::sleep(REMOTE_HEAD_PAUSE).await;
    }
    ls_remote(cfg, key, placed).await
}

async fn ls_remote(cfg: &Config, key: &AttemptKey, placed: &Placed) -> anyhow::Result<String> {
    let limit = Duration::from_secs(cfg.remote_head_try_s);
    let branch = format!("refs/heads/{}", placed.branch);
    let args = ["ls-remote", "origin", &branch];
    let mut git = command(&placed.worktree, &args);
    git.stdout(Stdio::piped());
    let Some(out) = output_until(git, &marker(cfg, key), Instant::now() + limit).await? else {
        bail!("git {}: no answer in {limit:?}", args.join(" "));
    };
    let heads = answer(&placed.worktree, &args, &out)?;
    Ok(heads.split_whitespace().next().unwrap_or("").to_owned())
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

/// Removes the directory of one attempt that judged a head (F6-J31), or says
/// what keeps it: only a process in it does. It is no worktree, and there is
/// nothing in it to save. One that is not there counts as removed.
///
/// The path is made here, from the daemon's own work root, a job id that
/// `wire::check` held to one path segment, and a number.
pub fn remove_judged(cfg: &Config, key: &AttemptKey) -> anyhow::Result<Option<&'static str>> {
    let Some(dir) = JudgedDir::open(cfg, &key.job_id, key.attempt)? else {
        return Ok(None);
    };
    if dir.has_process()? {
        return Ok(Some("live process"));
    }
    dir.delete()?;
    kill::at(kill::REVIEW, "cleanup-half-done");
    // Fails while another attempt of the job has its directory there.
    std::fs::remove_dir(cfg.work_root.join(&key.job_id)).ok();
    Ok(None)
}

/// Whether a process has its working directory in `path`.
#[must_use]
pub fn has_process_under(path: &Path) -> bool {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .any(|p| std::fs::read_link(p.path().join("cwd")).is_ok_and(|cwd| cwd.starts_with(path)))
}
