//! Mirrors, per-attempt worktrees (flow 5 §3.10), the branch attestation
//! (§3.7) and the cleanup keep rules (flow 6 §8). Every remote call goes
//! through the job's credential helper (§3.9).

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow, bail};
use fc_proto::hostlink::v1::Worktree;
use fc_proto::judged;
use fc_proto::remote::without_logins;
use nix::errno::Errno;
use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;
use tokio::process::Command;
use tokio::time::Instant;

use crate::attempt::{MARKER_VAR, marker};
use crate::beside;
use crate::command::{output_until, output_while_it_moves, output_within, say_if_slow};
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
    let out = output(dir, args, &mut command(dir, args)).await?;
    answer(dir, args, &out)
}

/// A git command as a person reads it, in the log and in an error.
fn shown(dir: &Path, args: &[&str]) -> String {
    format!("git {} in {}", args.join(" "), dir.display())
}

/// The output of a git without a limit on its time: a big repository keeps any of
/// them busy for long.
async fn output(dir: &Path, args: &[&str], git: &mut Command) -> anyhow::Result<Output> {
    let what = shown(dir, args);
    let _over = say_if_slow(what.clone());
    let out = output_while_it_moves(git, STANDS_STILL).await;
    out.map_err(|e| anyhow!("{what}: {e:#}"))
}

/// A git that does nothing for this long is ended. Less than the core's 10 min for
/// the start of an attempt, so that the daemon can say why it did not start.
const STANDS_STILL: Duration = Duration::from_mins(4);

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Else git starts the one of the desktop, and its window waits for ever.
        .env("GIT_ASKPASS", "");
    command
}

/// What git printed, or an error that names the command and holds what git
/// said about it.
fn answer(dir: &Path, args: &[&str], out: &Output) -> anyhow::Result<String> {
    if !out.status.success() {
        bail!("{}: {}", shown(dir, args), failure(out));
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
/// so nothing behind it in the spool would arrive. The core records it for good, and git
/// can name a URL that a person's `url.<base>.insteadOf` gave a login.
fn failure(out: &Output) -> String {
    let text = without_logins(&String::from_utf8_lossy(&out.stderr));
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

/// Git in the repository of a run that only reads (`place_read_only`), on a commit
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
    git.env(MARKER_VAR, &placement.marker);
    let out = output_until(&mut git, placement.until).await;
    let Some(out) = out.context("running git")? else {
        bail!(
            "{}: stopped, the placement has a limit of {} s",
            shown(repo, &all),
            placement.length.as_secs()
        );
    };
    answer(repo, &all, &out)
}

/// One lock for each path.
pub(crate) type Locks = LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>>;

/// Held by a placement from its clone to its end, and by a removal until git has no record
/// of the worktree and no branch of it. So a removal waits for a fetch: at its end git
/// reads every worktree and branch of the mirror, and dies when one goes meanwhile
/// (F5-J163).
static MIRROR_LOCKS: Locks = LazyLock::new(Default::default);

pub(crate) async fn locked(locks: &Locks, path: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    let lock = locks
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(path.to_owned())
        .or_default()
        .clone();
    let path = path.display();
    let _over = say_if_slow(format!(
        "the wait for {path}, which another placement or cleanup has"
    ));
    lock.lock_owned().await
}

/// How often a command is tried when a run writes to the mirror beside it.
const COLLISION_TRIES: u32 = 5;
const COLLISION_PAUSE: Duration = Duration::from_millis(500);

/// A git command that writes to the config of the mirror or to its refs of
/// origin. A `git push -u` of a run writes both, and no lock of the daemon
/// holds it back. So a command that met such a write is tried again
/// (F5-J158). Any other error is returned at once.
async fn git_beside_runs(mirror: &Path, args: &[&str]) -> anyhow::Result<String> {
    let mut tries_left = COLLISION_TRIES;
    loop {
        // `collided` reads what git says, and git translates that.
        let mut git = command(mirror, args);
        let out = output(mirror, args, git.env("LC_ALL", "C")).await?;
        tries_left -= 1;
        if out.status.success() || tries_left == 0 || !collided(&out) {
            return answer(mirror, args, &out);
        }
        crate::log(&format!(
            "another git wrote to {} at the same time, so this is tried again: {}",
            mirror.display(),
            failure(&out)
        ));
        tokio::time::sleep(COLLISION_PAUSE).await;
    }
}

/// Whether git failed because another one held the config, or moved or made a
/// ref after this one had read it.
fn collided(out: &Output) -> bool {
    let said = String::from_utf8_lossy(&out.stderr);
    said.lines().any(|line| {
        let config = line.contains("could not lock config file") && line.ends_with(": File exists");
        let moved = line.contains("': is at ");
        let made = line.ends_with("': reference already exists");
        config || (line.contains("cannot lock ref '") && (moved || made))
    })
}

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
/// remote head of `base_branch` as this fetch found it. What a run only reads
/// is placed by `place_read_only` instead, without the mirror and its lock.
/// Idempotent: a leftover directory of the same attempt is replaced, since
/// nothing was spawned in it.
///
/// Another worktree that holds the branch lets go of it (`Linked::let_go`),
/// whichever task it is of. `in_use` gives the directory of every other
/// attempt that still runs on this host. When one of them is in the way, this
/// is an error and every worktree is as it was (F5-J110). Commits that origin
/// does not have get a ref first (`keep_commits`).
///
/// The files of `wt` are written beside the worktree. Without them there is no
/// worktree either.
pub async fn prepare(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    wt: &Worktree,
    in_use: impl Fn() -> std::io::Result<Vec<(AttemptKey, PathBuf)>>,
) -> anyhow::Result<Placed> {
    let path = worktree_path(cfg, &wt.task_id, key.attempt);
    if wt.only_reads() {
        return place_read_only(cfg, helper, key, &path, wt).await;
    }
    let mirror = mirror_path(cfg, &wt.repo);
    let _placing = locked(&MIRROR_LOCKS, &mirror).await;

    if is_whole(&mirror).await? {
        keep_to_its_remote(&mirror, &cfg.repo_url(&wt.repo)).await?;
    } else {
        clone(cfg, helper, key, &wt.repo, &mirror).await?;
    }
    configure(&mirror).await?;
    let authed = authed(helper);
    let mut fetch: Vec<&str> = authed.iter().map(String::as_str).collect();
    fetch.extend(["fetch", "--prune", "origin"]);
    git_beside_runs(&mirror, &fetch).await?;
    let start = start_of(&mirror, wt).await?;

    let linked = linked(&mirror)?;
    let mut in_the_way = vec![&path];
    for worktree in &linked {
        if !worktree.holds(&wt.branch)?.is_empty() {
            in_the_way.push(&worktree.path);
        }
    }
    refuse_in_use(&in_the_way, &in_use()?)?;
    let branch = format!("refs/heads/{}", wt.branch);
    keep_commits(&mirror, &wt.branch, &mirror, &branch).await?;
    for worktree in linked.iter().filter(|w| real(&w.path) == real(&path)) {
        keep_commits(&mirror, &wt.branch, &worktree.entry, "HEAD").await?;
    }
    if let Err(e) = drop_old_commits(&mirror).await {
        crate::log(&format!("old commits stay in {LEFT}: {e:#}"));
    }
    clear(&mirror, &path).await?;
    // Without its branch, a worktree has no commit of its own to stay at.
    let tip = commit_of(&mirror, &branch).await;
    let tip = tip.as_ref().unwrap_or(&start);
    for worktree in self::linked(&mirror)? {
        worktree.let_go(&wt.branch, tip).await?;
    }
    let made = check_out(&mirror, helper, wt, &path, &start).await;
    if let Err(e) = made.and_then(|()| beside::write(&path, &wt.files)) {
        // The core learns a path from `Started` only, so nothing else would ever remove
        // a half checkout, or a whole one whose hook was ended. No run was in it, so no
        // keep rule holds it.
        beside::remove(&path);
        if let Err(e) = clear(&mirror, &path).await {
            crate::log(&format!("{} stays: {e:#}", path.display()));
        }
        return Err(e);
    }
    Ok(Placed {
        worktree: path,
        branch: wt.branch.clone(),
        base_sha: start,
    })
}

/// Makes the worktree `path` on its branch at `start`, with a config of its own.
async fn check_out(
    mirror: &Path,
    helper: &str,
    wt: &Worktree,
    path: &Path,
    start: &str,
) -> anyhow::Result<()> {
    let task_dir = path.parent().context("worktree path has a parent")?;
    std::fs::create_dir_all(task_dir)?;
    git(
        mirror,
        &[
            "worktree",
            "add",
            "-B",
            &wt.branch,
            &path.to_string_lossy(),
            start,
        ],
    )
    .await?;
    let branch = format!("refs/heads/{}", wt.branch);
    let of_branch = |key: &str| format!("branch.{}.{key}", wt.branch);
    git_beside_runs(mirror, &["config", &of_branch("remote"), "origin"]).await?;
    git_beside_runs(mirror, &["config", &of_branch("merge"), &branch]).await?;
    git(
        path,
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
        path,
        &["config", "--worktree", "--add", "credential.helper", helper],
    )
    .await?;
    git(path, &["config", "--worktree", "push.default", "current"]).await?;
    // A commit starts `git maintenance run --auto` detached, with its cwd in
    // the worktree, and cleanup keeps a worktree that has a live process
    // (flow 6 §8). The mirror's own config leaves it on: the fetch of every
    // `prepare` maintains the object store the worktrees share.
    git(path, &["config", "--worktree", "maintenance.auto", "false"]).await?;
    Ok(())
}

/// Whether the mirror has all of its repository. The daemon writes the refspec after the
/// clone, so a mirror without one is of a clone that was cut off.
async fn is_whole(mirror: &Path) -> anyhow::Result<bool> {
    if !mirror.join("HEAD").exists() {
        return Ok(false);
    }
    Ok(config_of(mirror, REFSPEC_KEY).await?.is_some())
}

/// Every value that the config of the mirror has for `key`, one on a line.
async fn config_of(mirror: &Path, key: &str) -> anyhow::Result<Option<String>> {
    // By its file: git does not take every half repository for one.
    let read = ["config", "--file", "config", "--get-all", key];
    let out = output(mirror, &read, &mut command(mirror, &read)).await?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    answer(mirror, &read, &out).map(Some)
}

/// An error when the mirror is not of the remote `url`. `mirror_path` gives `a_b/c` and
/// `a/b_c` one folder, and the run of one would get the code of the other and push to it
/// (F5-J162).
///
/// A run can change the URL of origin, such as with `git remote set-url`. When `REMOTE_KEY`
/// says that the mirror is of `url`, that is what happened, and the URL is set back
/// (F5-J164). Without that proof a run of another repo could go on in the mirror, and would
/// push to this one.
async fn keep_to_its_remote(mirror: &Path, url: &str) -> anyhow::Result<()> {
    let origin = config_of(mirror, ORIGIN_KEY).await?.unwrap_or_default();
    let is_known = config_of(mirror, REMOTE_KEY).await?.as_deref() == Some(url);
    if origin == url {
        if !is_known {
            git_beside_runs(mirror, &["config", "--replace-all", REMOTE_KEY, url]).await?;
        }
        return Ok(());
    }
    let shown = mirror.display();
    let origin = shown_origin(&origin);
    if is_known {
        git_beside_runs(mirror, &["config", "--replace-all", ORIGIN_KEY, url]).await?;
        crate::log(&format!(
            "a run made the origin of {shown} {origin}, and it is {url:?} again"
        ));
        return Ok(());
    }
    let [dir, right] = [&shown.to_string(), url].map(quoted);
    bail!(
        "the mirror {shown} is of {origin} and not of {url:?}. If the repo moved, or \
         a run wrote that URL, set the right one with `git -C {dir} config --replace-all \
         {ORIGIN_KEY} {right}`. If they are two repos, their names give one folder: write the URL \
         of one in another way in [remotes] of the core, such as with https:// or file:// in front"
    )
}

/// How many bytes of the URL of origin an error and the log show. A run can write any text
/// there, and the core records the error for good.
const ORIGIN_SHOWN: usize = 200;

/// The URL of origin for an error and the log. A run can have given it a token.
fn shown_origin(origin: &str) -> String {
    let safe = without_logins(origin);
    let start = &safe[..safe.floor_char_boundary(ORIGIN_SHOWN)];
    let more = if start == safe { "" } else { "..." };
    let cut = if safe == origin {
        ""
    } else {
        " (with a login, a query or a fragment, left out here)"
    };
    format!("{start:?}{more}{cut}")
}

/// `text` as one word of a command that a person copies into a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The remote that the daemon made the mirror for, or found it to be of.
const REMOTE_KEY: &str = "factory.remote";
const ORIGIN_KEY: &str = "remote.origin.url";
const REFSPEC_KEY: &str = "remote.origin.fetch";
const REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

/// Makes the mirror, in the place of what a clone that was cut off left there.
async fn clone(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    repo: &str,
    mirror: &Path,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(&cfg.mirror_root)?;
    refuse_what_no_clone_makes(mirror)?;
    remove_all(mirror).await?;
    // In a folder of its own until it is whole. A clone that is killed leaves a
    // repository that has a `HEAD` and lacks the rest.
    let half = mirror.with_extension("half");
    remove_all(&half).await?;
    let url = cfg.repo_url(repo);
    let authed = authed(helper);
    let mut clone: Vec<&str> = authed.iter().map(String::as_str).collect();
    let to = half.to_string_lossy();
    clone.extend(["clone", "--bare", &url, &to]);
    // `Linked` reads and writes the files of this format. A git that
    // knows no other passes over the variable, and would refuse the
    // option `--ref-format`.
    let mut git_clone = command(&cfg.mirror_root, &clone);
    git_clone
        .env("GIT_DEFAULT_REF_FORMAT", "files")
        // The sweep of the next daemon ends a clone that outlives this one.
        .env(MARKER_VAR, marker(cfg, key));
    let out = output(&cfg.mirror_root, &clone, &mut git_clone).await?;
    answer(&cfg.mirror_root, &clone, &out)?;
    git(&half, &["config", REMOTE_KEY, &url]).await?;
    git(&half, &["config", REFSPEC_KEY, REFSPEC]).await?;
    std::fs::rename(&half, mirror).with_context(|| format!("renaming {to}"))
}

/// What a clone puts into a bare repository, and what `configure` and a fetch add to one
/// that is not whole. A mirror that was in use has more: `worktrees`, and `logs` for the
/// commits that only it has.
const OF_A_CLONE: [&str; 11] = [
    "HEAD",
    "FETCH_HEAD",
    "branches",
    "config",
    "config.worktree",
    "description",
    "hooks",
    "info",
    "objects",
    "packed-refs",
    "refs",
];

/// An error when the folder of a mirror that is not whole holds something else than the
/// rest of a clone. It could be the only copy of somebody's work.
fn refuse_what_no_clone_makes(mirror: &Path) -> anyhow::Result<()> {
    if !mirror.exists() {
        return Ok(());
    }
    let shown = mirror.display();
    let help = if mirror.join("HEAD").exists() {
        let dir = quoted(&shown.to_string());
        format!("put its refspec back with `git -C {dir} config {REFSPEC_KEY} '{REFSPEC}'`")
    } else {
        "save what you need of it and remove the folder".to_owned()
    };
    for entry in std::fs::read_dir(mirror)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if !OF_A_CLONE.contains(&name.strip_suffix(".lock").unwrap_or(&name)) {
            bail!("the mirror {shown} is not whole, and no clone makes the {name:?} in it: {help}");
        }
    }
    Ok(())
}

/// Removes a directory with all that is in it, for as long as that takes. One that is
/// not there counts as removed.
async fn remove_all(dir: &Path) -> anyhow::Result<()> {
    let _over = say_if_slow(format!("the removal of {}", dir.display()));
    match tokio::fs::remove_dir_all(dir).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// The name that a worktree gets before its files are deleted. That can take long, and a
/// daemon that stops in the middle of it then leaves no half worktree under the old name,
/// which nobody could tell from one with work in it.
fn gone_of(path: &Path) -> PathBuf {
    let mut gone = path.as_os_str().to_owned();
    gone.push(".gone");
    gone.into()
}

/// Whether the removal of the worktree `path` was cut off.
#[must_use]
pub fn is_half_removed(path: &Path) -> bool {
    gone_of(path).exists()
}

/// Leaves nothing of the worktree `path`, whatever state it is in.
async fn clear(mirror: &Path, path: &Path) -> anyhow::Result<()> {
    let gone = gone_of(path);
    remove_all(&gone).await?;
    // Mostly nobody locked it. Git keeps its record of one that somebody did.
    let unlock = ["worktree", "unlock", &path.to_string_lossy()];
    git(mirror, &unlock).await.ok();
    if path.exists() {
        std::fs::rename(path, &gone).with_context(|| format!("renaming {}", path.display()))?;
    }
    git(mirror, &["worktree", "prune"]).await?;
    remove_all(&gone).await
}

/// Writes the config that every worktree of the mirror needs.
async fn configure(mirror: &Path) -> anyhow::Result<()> {
    // With per-worktree config on, a shared `core.bare = true` would make
    // every linked worktree bare too; it moves to the mirror's own
    // `config.worktree` (git-worktree(1), "CONFIGURATION FILE").
    git_beside_runs(mirror, &["config", "extensions.worktreeConfig", "true"]).await?;
    if git(mirror, &["config", "--local", "--get", "core.bare"])
        .await
        .is_ok()
    {
        git_beside_runs(mirror, &["config", "--local", "--unset", "core.bare"]).await?;
        git(mirror, &["config", "--worktree", "core.bare", "true"]).await?;
    }
    // `drop_old_commits` reads the date of a ref from its reflog.
    for key in ["reflogExpire", "reflogExpireUnreachable"] {
        let key = format!("gc.{LEFT}/*.{key}");
        git_beside_runs(mirror, &["config", &key, "never"]).await?;
    }
    Ok(())
}

/// The commit that a worktree starts from, by the refs of the last fetch.
async fn start_of(mirror: &Path, wt: &Worktree) -> anyhow::Result<String> {
    let remote = |branch: &str| format!("refs/remotes/origin/{branch}");
    if let Ok(head) = commit_of(mirror, &remote(&wt.branch)).await {
        return Ok(head);
    }
    if !wt.start_from_sha.is_empty() {
        return Ok(wt.start_from_sha.clone());
    }
    let base = commit_of(mirror, &remote(&wt.base_branch)).await;
    base.with_context(|| format!("the remote has no integration branch {:?}", wt.base_branch))
}

/// The commit that `name` has in the git directory `git_dir`.
async fn commit_of(git_dir: &Path, name: &str) -> anyhow::Result<String> {
    let commit = format!("{name}^{{commit}}");
    let read = ["--git-dir=.", "rev-parse", "--verify", "--quiet", &commit];
    git(git_dir, &read).await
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
        let _over = say_if_slow(format!("{rm:?}"));
        let out = rm.output().context("running rm")?;
        if !out.status.success() {
            bail!("{}", failure(&out));
        }
        Ok(())
    }
}

/// The integration branch's tip in the repository of a judged head.
const JUDGED_BASE: &str = "refs/judged/base";
/// The tip of the branch in the repository of a run that reads it.
const READ_HEAD: &str = "refs/read/head";

/// Places what a run only reads in `dir`: a commit, detached and on no branch,
/// in `head`, and the core's texts in files beside it. For a run that judges
/// (`Worktree.judged_head`) that is the commit the core names, with its diff
/// against the merge base with the integration branch in `base.diff`. For any
/// other it is the head of `Worktree.read_branch` at this fetch, without its
/// history, and `Placed.base_sha` says which commit that was. The run starts
/// in `dir`, which is no repository, so the runtime reads the checkout as
/// files and takes no settings from it. The daemon writes the diff, because
/// the run has no shell to ask git for it.
///
/// `head` is a repository of its own, and the commit and the integration
/// branch come into it straight from the remote. A run with a shell shares
/// the mirror and can write its refs, its config and its objects, so nothing
/// here comes from the mirror. The fetch names the URL and the helper on its
/// command line: the repository keeps no remote and no credential helper.
async fn place_read_only(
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
    let url = cfg.repo_url(&wt.repo);
    let head = if wt.judged_head {
        let base = format!("+refs/heads/{}:{JUDGED_BASE}", wt.base_branch);
        let what = [url.as_str(), &wt.start_from_sha, &base];
        fetch(&checkout, &placement, helper, &what).await?;
        kill::at(kill::REVIEW, "placement-after-fetch");
        wt.start_from_sha.clone()
    } else {
        let branch = format!("+refs/heads/{}:{READ_HEAD}", wt.read_branch);
        let what = ["--depth=1", &url, &branch];
        fetch(&checkout, &placement, helper, &what).await?;
        git_judged(&checkout, &placement, &["rev-parse", "--verify", READ_HEAD]).await?
    };
    git_judged(
        &checkout,
        &placement,
        &["checkout", "--quiet", "--detach", &head],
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
    if wt.judged_head {
        write_diff(dir, &checkout, &placement, wt).await?;
    }
    for (name, text) in [
        (judged::LAST_FAILURE, &wt.last_failure),
        (judged::PREVIOUS_VERDICT, &wt.previous_verdict),
        (judged::TASK, &wt.task_text),
    ] {
        if !text.is_empty() {
            write_text(dir, name, text)?;
        }
    }
    for file in &wt.files {
        write_text(dir, &file.name, &file.text)?;
    }
    unfinished.placed = true;
    Ok(Placed {
        worktree: dir.to_owned(),
        branch: String::new(),
        base_sha: head,
    })
}

fn write_text(dir: &Path, name: &str, text: &str) -> anyhow::Result<()> {
    std::fs::write(dir.join(name), text).with_context(|| format!("writing {name}"))
}

/// Fetches `what`, the URL and the refspecs, into the repository of a run
/// that only reads.
async fn fetch(
    checkout: &Path,
    placement: &Placement,
    helper: &str,
    what: &[&str],
) -> anyhow::Result<()> {
    let authed = authed(helper);
    let mut fetch: Vec<&str> = authed.iter().map(String::as_str).collect();
    fetch.extend([
        "fetch",
        "--quiet",
        "--no-tags",
        // FETCH_HEAD would hold the URL.
        "--no-write-fetch-head",
        // Maintenance can detach, and then no kill of the group reaches it.
        "--no-auto-maintenance",
    ]);
    fetch.extend(what);
    git_judged(checkout, placement, &fetch).await?;
    Ok(())
}

/// Writes the diff of a judged head against its one merge base with the
/// integration branch.
async fn write_diff(
    dir: &Path,
    checkout: &Path,
    placement: &Placement,
    wt: &Worktree,
) -> anyhow::Result<()> {
    let (head, main) = (wt.start_from_sha.as_str(), &wt.base_branch);
    let bases = git_judged(
        checkout,
        placement,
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
    git_judged_to(checkout, placement, &args, file.into()).await?;
    if std::fs::metadata(&diff)?.len() == 0 {
        bail!("the head changes nothing against {main}");
    }
    Ok(())
}

/// A worktree of the mirror. `entry` is its git directory in the mirror, and
/// the daemon reads and changes the worktree there only. The `.git` in the
/// worktree itself is the run's to write, and can name another repository.
struct Linked {
    path: PathBuf,
    entry: PathBuf,
}

/// What keeps a branch in a worktree. Git moves no branch that one of these
/// names, and a worktree can have more than one of them.
enum Hold {
    Head,
    /// The file that names the branch being rebased.
    Rebase(&'static str),
    /// The branches that `git rebase --update-refs` moves at its end.
    UpdateRefs,
    Bisect,
}

const UPDATE_REFS: &str = "rebase-merge/update-refs";
/// The steps that a rebase still has to do. After `git rebase --edit-todo`,
/// git writes `UPDATE_REFS` anew from it.
const REBASE_STEPS: &str = "rebase-merge/git-rebase-todo";
/// Where `git bisect reset` goes back to: a branch without `refs/heads/`, or
/// a commit.
const BISECT_START: &str = "BISECT_START";

/// The text of a file, or `None` when it is not there.
fn text_of(file: &Path) -> anyhow::Result<Option<String>> {
    match std::fs::read(file) {
        Ok(text) => Ok(Some(String::from_utf8_lossy(&text).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => bail!("reading {}: {e}", file.display()),
    }
}

/// The worktrees that the mirror has an entry for, also those whose directory
/// is gone.
fn linked(mirror: &Path) -> anyhow::Result<Vec<Linked>> {
    let mut linked = Vec::new();
    let entries = mirror.join("worktrees");
    if !entries.try_exists()? {
        return Ok(linked);
    }
    for entry in std::fs::read_dir(entries)? {
        let entry = entry?.path();
        // Git can write the path relative to the entry.
        let git_file = text_of(&entry.join("gitdir"))?.map(|file| entry.join(file.trim_end()));
        if let Some(path) = git_file.as_deref().and_then(Path::parent) {
            let path = path.to_owned();
            linked.push(Linked { path, entry });
        }
    }
    Ok(linked)
}

impl Linked {
    fn holds(&self, branch: &str) -> anyhow::Result<Vec<Hold>> {
        let full = format!("refs/heads/{branch}");
        let has_line = |file: &str, line: &str| {
            let text = text_of(&self.entry.join(file))?;
            anyhow::Ok(text.is_some_and(|text| text.lines().any(|l| l == line)))
        };
        let mut holds = Vec::new();
        if has_line("HEAD", &format!("ref: {full}"))? {
            holds.push(Hold::Head);
        }
        for file in ["rebase-merge/head-name", "rebase-apply/head-name"] {
            if has_line(file, &full)? {
                holds.push(Hold::Rebase(file));
            }
        }
        if has_line(UPDATE_REFS, &full)? {
            holds.push(Hold::UpdateRefs);
        }
        if has_line(BISECT_START, branch)? {
            holds.push(Hold::Bisect);
        }
        Ok(holds)
    }

    /// Lets go of the branch, whose last commit is `tip`, and changes no file
    /// and no index entry of the worktree. A merge, a rebase or a bisect there goes on as one that was
    /// started from a commit and not from a branch. The commands that end one
    /// (`git rebase --quit`, `git bisect reset`) would lose where it was, and
    /// `git checkout --detach` refuses a worktree with an unfinished merge.
    async fn let_go(&self, branch: &str, tip: &str) -> anyhow::Result<()> {
        let full = format!("refs/heads/{branch}");
        for hold in self.holds(branch)? {
            match hold {
                Hold::Head => {
                    let detach = ["--git-dir=.", "update-ref", "--no-deref", "HEAD", tip];
                    git(&self.entry, &detach).await?;
                }
                // What git itself writes for a rebase without a branch.
                Hold::Rebase(file) => std::fs::write(self.entry.join(file), "detached HEAD\n")?,
                Hold::UpdateRefs => {
                    // Before the other file, which says that there is work.
                    let steps = self.entry.join(REBASE_STEPS);
                    let text = text_of(&steps)?.unwrap_or_default();
                    let moves = |step: &str| {
                        let words: Vec<&str> = step.split_whitespace().collect();
                        words == ["update-ref", &full] || words == ["u", &full]
                    };
                    let others = text.split_inclusive('\n').filter(|step| !moves(step));
                    std::fs::write(steps, others.collect::<String>())?;
                    let file = self.entry.join(UPDATE_REFS);
                    let text = text_of(&file)?.unwrap_or_default();
                    // Three lines for each branch: its name, the commit
                    // before the rebase and the commit after it.
                    let lines: Vec<&str> = text.split_inclusive('\n').collect();
                    let others = lines
                        .chunks(3)
                        .filter(|of| of.first().is_none_or(|name| name.trim_end() != full));
                    std::fs::write(file, others.flatten().copied().collect::<String>())?;
                }
                Hold::Bisect => {
                    std::fs::write(self.entry.join(BISECT_START), format!("{tip}\n"))?;
                }
            }
        }
        Ok(())
    }
}

/// The refs that keep commits a placement would leave without a name:
/// `refs/left/<task>/<commit>`.
const LEFT: &str = "refs/left";
/// How many days such a ref stays.
const LEFT_DAYS: u64 = 30;

/// Gives the commit that `name` has in `git_dir` a ref in the mirror, when
/// origin does not have it. The branch is about to move and the worktree to
/// go, and git deletes a commit that nothing names (F5-J113).
async fn keep_commits(
    mirror: &Path,
    branch: &str,
    git_dir: &Path,
    name: &str,
) -> anyhow::Result<()> {
    let Ok(tip) = commit_of(git_dir, name).await else {
        return Ok(());
    };
    let unpushed = ["rev-list", "-n1", &tip, "--not", "--remotes=origin"];
    if git(mirror, &unpushed).await?.is_empty() {
        return Ok(());
    }
    let task = branch.strip_prefix("task/").unwrap_or(branch);
    let left = format!("{LEFT}/{task}/{tip}");
    // Its reflog says since when it is there, and git adds no line for a ref
    // that stays the same. `name` still has the commit meanwhile.
    git(mirror, &["update-ref", "-d", &left]).await?;
    let why = "left by a placement";
    let keep = ["update-ref", "--create-reflog", "-m", why, &left, &tip];
    git(mirror, &keep).await?;
    crate::log(&format!(
        "commits of {branch} that origin does not have stay for {LEFT_DAYS} days: git -C {} log {left}",
        quoted(&mirror.display().to_string())
    ));
    Ok(())
}

/// Deletes the refs of `keep_commits` that are older than `LEFT_DAYS`. One
/// without a reflog counts as older. The config of the mirror (`prepare`) keeps
/// git's maintenance from emptying a reflog.
async fn drop_old_commits(mirror: &Path) -> anyhow::Result<()> {
    let refs = git(mirror, &["for-each-ref", "--format=%(refname)", LEFT]).await?;
    let glob = format!("--glob={LEFT}/*");
    let dates = ["log", "-g", &glob, "--date=unix", "--format=%gD"];
    let dates = git(mirror, &dates).await?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let is_new = |left: &str| {
        dates.lines().any(|line| {
            let since = line.strip_prefix(left).and_then(|at| at.strip_prefix("@{"));
            let since = since.and_then(|at| at.strip_suffix('}')?.parse().ok());
            since.is_some_and(|since| now.saturating_sub(since) / (24 * 60 * 60) < LEFT_DAYS)
        })
    };
    for left in refs.lines().filter(|left| !is_new(left)) {
        git(mirror, &["update-ref", "-d", left]).await?;
    }
    Ok(())
}

/// The path without links, as git names a worktree.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// An error when one of `worktrees` is the directory of an attempt of
/// `in_use`, or is in it.
fn refuse_in_use(worktrees: &[&PathBuf], in_use: &[(AttemptKey, PathBuf)]) -> anyhow::Result<()> {
    for worktree in worktrees {
        let of = |(_, dir): &&(AttemptKey, PathBuf)| real(worktree).starts_with(real(dir));
        if let Some((key, _)) = in_use.iter().find(of) {
            bail!(
                "the worktree {} is in use: attempt {} of {} still runs there",
                worktree.display(),
                key.attempt,
                key.job_id
            );
        }
    }
    Ok(())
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
    let out = output_within(git.env(MARKER_VAR, marker(cfg, key)), limit).await;
    let out = out.with_context(|| format!("git {}", args.join(" ")))?;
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

/// Removes a worktree that passed the keep rules, git's record of it, and its local branch
/// when no other worktree holds it. Finishes a removal that was cut off. A placement in the
/// mirror is over first, with its fetch. That can take long, so the keep rules are asked
/// again after it, and the worktree of an attempt of `in_use` stays: one can have been placed
/// there meanwhile.
pub async fn remove(
    cfg: &Config,
    repo: &str,
    path: &Path,
    branch: &str,
    in_use: impl Fn() -> std::io::Result<Vec<(AttemptKey, PathBuf)>>,
) -> anyhow::Result<()> {
    let mirror = mirror_path(cfg, repo);
    let gone = gone_of(path);
    let removing = locked(&MIRROR_LOCKS, &mirror).await;
    if path.exists() {
        refuse_in_use(&[&path.to_owned()], &in_use()?)?;
        if let Some(reason) = keep_reason(path).await {
            bail!(reason);
        }
        remove_all(&gone).await?;
        // Git refuses one that somebody locked, or that has submodules.
        let (from, to) = (path.to_string_lossy(), gone.to_string_lossy());
        git(&mirror, &["worktree", "move", &from, &to]).await?;
    }
    beside::remove(path);
    // Without it git takes the worktree for gone and drops its record.
    std::fs::remove_file(gone.join(".git")).ok();
    git(&mirror, &["worktree", "prune"]).await?;
    // Fails while another worktree holds the branch, which then stays.
    git(&mirror, &["branch", "-D", branch]).await.ok();
    drop(removing);
    remove_all(&gone).await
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
