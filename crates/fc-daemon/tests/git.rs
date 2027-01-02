//! Mirrors and per-attempt worktrees (flow 5 §3.10) and the cleanup keep
//! rules (flow 6 §8), against a local bare repo as the remote.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{LOG_IN, git, web_remote};
use fc_daemon::attempt::marker;
use fc_daemon::config::Config;
use fc_daemon::git::{self, is_half_removed, keep_reason, mirror_path, worktree_path};
use fc_daemon::ledger::{AttemptKey, Placed};
use fc_proto::hostlink::v1::{TextFile, Worktree};
use nix::fcntl::OFlag;

const HELPER: &str = "!true";

/// `git::prepare` on a host where no other attempt runs.
async fn prepare(
    cfg: &Config,
    helper: &str,
    key: &AttemptKey,
    wt: &Worktree,
) -> anyhow::Result<Placed> {
    git::prepare(cfg, helper, key, wt, || Ok(Vec::new())).await
}

/// `git::remove` on such a host.
async fn remove(cfg: &Config, repo: &str, path: &Path, branch: &str) -> anyhow::Result<()> {
    git::remove(cfg, repo, path, branch, || Ok(Vec::new())).await
}

struct Rig {
    dir: tempfile::TempDir,
    cfg: Config,
    remote: PathBuf,
    seed: PathBuf,
    base_sha: String,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let remote = d.join("remote.git");
        git(
            d,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        let seed = d.join("seed");
        git(
            d,
            &[
                "clone",
                "-q",
                &remote.to_string_lossy(),
                &seed.to_string_lossy(),
            ],
        );
        std::fs::write(seed.join("README"), "seed\n").unwrap();
        git(&seed, &["add", "README"]);
        git(&seed, &["commit", "-q", "-m", "seed"]);
        git(&seed, &["push", "-q", "origin", "HEAD:main"]);
        let base_sha = git(&seed, &["rev-parse", "HEAD"]);
        let config = d.join("daemon.toml");
        std::fs::write(
            &config,
            format!(
                "core_url = \"https://localhost:1\"\nca_cert = \"/ca\"\nhost_id = \"h\"\n\
                 host_token_file = \"/t\"\nstate_dir = \"{d}/state\"\nwork_root = \"{d}/work\"\n\
                 mirror_root = \"{d}/mirrors\"\n",
                d = d.display()
            ),
        )
        .unwrap();
        Self {
            cfg: Config::load(&config).unwrap(),
            dir,
            remote,
            seed,
            base_sha,
        }
    }

    fn wt(&self, task: &str, start_from_sha: &str) -> Worktree {
        Worktree {
            repo: self.remote.display().to_string(),
            base_branch: "main".into(),
            branch: format!("task/{task}"),
            start_from_sha: start_from_sha.into(),
            task_id: task.into(),
            judged_head: false,
            last_failure: String::new(),
            previous_verdict: String::new(),
            task_text: String::new(),
            ..Worktree::default()
        }
    }

    async fn place(&self, task: &str, attempt: u32, start_from_sha: &str) -> Placed {
        let key = AttemptKey {
            job_id: format!("J-{task}"),
            attempt,
        };
        prepare(&self.cfg, HELPER, &key, &self.wt(task, start_from_sha))
            .await
            .unwrap()
    }

    /// Pushes one commit to `branch` of the remote from the seed clone.
    fn push(&self, branch: &str, file: &str) -> String {
        git(
            &self.seed,
            &["checkout", "-q", "-B", branch, &self.base_sha],
        );
        std::fs::write(self.seed.join(file), "x\n").unwrap();
        git(&self.seed, &["add", file]);
        git(&self.seed, &["commit", "-q", "-m", file]);
        git(
            &self.seed,
            &["push", "-q", "-f", "origin", &format!("HEAD:{branch}")],
        );
        git(&self.seed, &["rev-parse", "HEAD"])
    }

    fn mirror(&self) -> PathBuf {
        mirror_path(&self.cfg, &self.remote.display().to_string())
    }
}

fn placed(rig: &Rig, task: &str, attempt: u32, base_sha: &str) -> Placed {
    Placed {
        worktree: rig.dir.path().join(format!("work/{task}/a{attempt}")),
        branch: format!("task/{task}"),
        base_sha: base_sha.into(),
    }
}

/// `git -C dir <args>` exits 0.
fn git_ok(dir: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_mirror_is_named_after_its_repo_and_a_worktree_after_its_task_and_attempt() {
    let rig = Rig::new();
    let m = rig.dir.path().join("mirrors");
    assert_eq!(
        [
            mirror_path(&rig.cfg, "acme/api-v2.js"),
            mirror_path(&rig.cfg, "https://github.com/acme/api.git"),
            mirror_path(&rig.cfg, "/srv/git/api.git"),
        ],
        [
            m.join("acme_api-v2.js.git"),
            m.join("https___github.com_acme_api.git"),
            m.join("srv_git_api.git"),
        ]
    );
    assert_eq!(
        worktree_path(&rig.cfg, "T-7", 3),
        rig.dir.path().join("work/T-7/a3")
    );
}

#[tokio::test]
async fn a_worktree_starts_from_the_remote_branch_else_the_start_sha_else_the_base() {
    let rig = Rig::new();
    let first = rig.place("T-1", 1, "").await;
    assert_eq!(first, placed(&rig, "T-1", 1, &rig.base_sha));
    let wt = &first.worktree;
    assert_eq!(
        [
            git(wt, &["rev-parse", "--is-bare-repository"]),
            git(
                wt,
                &[
                    "config",
                    "--worktree",
                    "-z",
                    "--get-all",
                    "credential.helper"
                ]
            ),
            git(wt, &["config", "--worktree", "push.default"]),
            git(wt, &["config", "branch.task/T-1.remote"]),
            git(wt, &["config", "branch.task/T-1.merge"]),
            git(&rig.mirror(), &["rev-parse", "--is-bare-repository"]),
        ],
        [
            "false",
            "\0!true\0",
            "current",
            "origin",
            "refs/heads/task/T-1",
            "true"
        ]
    );

    // Somebody pushed to the branch from another clone: the next attempt
    // starts from its head and not from the older commit that the core names,
    // and the earlier attempt lets go of the branch.
    let pushed = rig.push("task/T-1", "one");
    let stray = rig.dir.path().join("work/T-1/notes");
    std::fs::create_dir(&stray).unwrap();
    let second = rig.place("T-1", 2, &rig.base_sha).await;
    assert_eq!(second, placed(&rig, "T-1", 2, &pushed));
    assert_eq!(git(wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
    assert_eq!(std::fs::read_dir(&stray).unwrap().count(), 0);
    assert_eq!(
        git(&second.worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "task/T-1"
    );

    // No remote branch: the start sha, else the base.
    let from_start = rig.place("T-2", 1, &pushed).await;
    assert_eq!(from_start, placed(&rig, "T-2", 1, &pushed));
    let from_base = rig.place("T-3", 1, "").await;
    assert_eq!(from_base, placed(&rig, "T-3", 1, &rig.base_sha));
}

/// J127: the daemon resolves the base itself, from the fetch it has just
/// made, so the Assign needs no sha the core read somewhere.
#[tokio::test]
async fn the_base_is_the_integration_branchs_remote_head_at_this_fetch() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    std::fs::write(rig.seed.join("NEWS"), "moved on\n").unwrap();
    git(&rig.seed, &["add", "NEWS"]);
    git(&rig.seed, &["commit", "-q", "-m", "main moves on"]);
    git(&rig.seed, &["push", "-q", "origin", "HEAD:main"]);
    let moved = git(&rig.seed, &["rev-parse", "HEAD"]);

    let later = rig.place("T-2", 1, "").await;

    assert_ne!(moved, rig.base_sha);
    assert_eq!(later, placed(&rig, "T-2", 1, &moved));
}

/// A branch name the wire check passes goes to git as it is.
#[tokio::test]
async fn an_integration_branch_with_a_plus_and_an_at_is_placed_from() {
    let rig = Rig::new();
    let base = "release+1/@stable";
    let head = rig.push(base, "RELEASE");
    let key = AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    };
    let wt = Worktree {
        base_branch: base.into(),
        ..rig.wt("T-1", "")
    };

    assert_eq!(fc_daemon::wire::check(&assigned(wt.clone())), Ok(()));
    let from = prepare(&rig.cfg, HELPER, &key, &wt).await.unwrap();

    assert_eq!(from, placed(&rig, "T-1", 1, &head));
}

fn assigned(wt: Worktree) -> fc_proto::hostlink::v1::core_msg::Body {
    fc_proto::hostlink::v1::core_msg::Body::Assign(fc_proto::hostlink::v1::Assign {
        job_id: "J-1".into(),
        attempt: 1,
        worktree: Some(wt),
        ..Default::default()
    })
}

#[tokio::test]
async fn an_integration_branch_the_remote_does_not_have_fails_the_placement() {
    let rig = Rig::new();
    let key = AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    };
    let wt = Worktree {
        base_branch: "develop".into(),
        ..rig.wt("T-1", "")
    };

    let error = prepare(&rig.cfg, HELPER, &key, &wt).await.unwrap_err();

    assert_eq!(
        error.to_string(),
        r#"the remote has no integration branch "develop""#
    );
}

#[tokio::test]
async fn a_leftover_worktree_of_the_same_attempt_is_replaced() {
    let rig = Rig::new();
    let first = rig.place("T-1", 1, "").await;
    std::fs::write(first.worktree.join("scratch"), "left over").unwrap();
    git(&first.worktree, &["worktree", "lock", "."]);
    let again = rig.place("T-1", 1, "").await;
    assert_eq!(again, first);
    assert!(!again.worktree.join("scratch").exists());
    assert_eq!(git(&again.worktree, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn a_leftover_that_cannot_be_removed_is_named_in_the_error() {
    let rig = Rig::new();
    let path = worktree_path(&rig.cfg, "T-1", 1);
    let locked = path.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("file"), "left over").unwrap();
    let mode = |dir: &Path, mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        std::fs::set_permissions(dir, mode).unwrap();
    };
    mode(&locked, 0o500);

    let error = prepare(&rig.cfg, HELPER, &job_key("T-1"), &rig.wt("T-1", "")).await;

    assert_eq!(
        format!("{:#}", error.unwrap_err()),
        format!(
            "removing {}.gone: Permission denied (os error 13)",
            path.display()
        )
    );
    mode(&path.with_file_name("a1.gone/locked"), 0o700);
    let placed = rig.place("T-1", 1, "").await;
    assert!(!placed.worktree.join("locked").exists());
}

#[tokio::test]
async fn a_repo_that_cannot_be_cloned_is_an_error_naming_the_clone() {
    let rig = Rig::new();
    let mut wt = rig.wt("T-1", "");
    wt.repo = rig.dir.path().join("gone.git").display().to_string();
    let key = AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    };
    let e = prepare(&rig.cfg, HELPER, &key, &wt).await.unwrap_err();
    let mirror = mirror_path(&rig.cfg, &wt.repo);
    assert_eq!(
        format!("{e:#}"),
        format!(
            "git -c credential.helper= -c credential.helper=!true clone --bare {repo} {mirror} in {root}: \
             fatal: repository '{repo}' does not exist",
            repo = wt.repo,
            mirror = mirror.with_extension("half").display(),
            root = rig.dir.path().join("mirrors").display()
        )
    );
}

#[tokio::test]
async fn a_worktree_is_kept_while_live_dirty_unpushed_or_unreadable() {
    let rig = Rig::new();
    let wt = rig.place("T-1", 1, "").await.worktree;
    assert_eq!(keep_reason(&wt).await, None);

    let mut sleeper = std::process::Command::new("sleep")
        .arg("60")
        .current_dir(wt.join(".."))
        .spawn()
        .unwrap();
    let outside = keep_reason(&wt).await;
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    let mut sleeper = std::process::Command::new("sleep")
        .arg("60")
        .current_dir(&wt)
        .spawn()
        .unwrap();
    let inside = keep_reason(&wt).await;
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    assert_eq!((outside, inside), (None, Some("live process".to_owned())));

    std::fs::write(wt.join("scratch"), "x").unwrap();
    assert_eq!(keep_reason(&wt).await, Some("dirty tree".to_owned()));
    git(&wt, &["add", "scratch"]);
    git(&wt, &["commit", "-q", "-m", "local"]);
    assert_eq!(keep_reason(&wt).await, Some("unpushed commits".to_owned()));

    let plain = rig.dir.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    // What git adds after this depends on the mounts above the directory.
    let plain_reason = keep_reason(&plain).await.unwrap();
    assert!(
        plain_reason.starts_with(&format!(
            "unreadable: git status --porcelain in {}: fatal: not a git repository",
            plain.display()
        )),
        "{plain_reason}"
    );
    let empty = rig.dir.path().join("empty");
    git(rig.dir.path(), &["init", "-q", &empty.to_string_lossy()]);
    let unborn = keep_reason(&empty).await.unwrap();
    assert!(
        unborn.starts_with(&format!(
            "unreadable: git rev-list --count HEAD --not --remotes=origin in {}: \
             fatal: ambiguous argument 'HEAD'",
            empty.display()
        )),
        "{unborn}"
    );
}

/// Runs plain `git <args>` with its cwd in `dir`, as a runtime does, and
/// returns the git commands that `GIT_TRACE` saw start, children included.
fn traced(dir: &Path, args: &[&str]) -> Vec<String> {
    let trace = tempfile::NamedTempFile::new().unwrap();
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .env("GIT_TRACE", trace.path())
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
    std::fs::read_to_string(trace.path())
        .unwrap()
        .lines()
        .filter_map(|l| l.split_once("trace: built-in: git ")?.1.split(' ').next())
        .map(str::to_owned)
        .collect()
}

/// git starts `git maintenance run --auto` detached after a commit, with
/// its cwd where the commit ran: a live process under the worktree, which
/// cleanup keeps (flow 6 §8).
#[tokio::test]
async fn a_commit_in_a_worktree_starts_no_maintenance_and_the_mirrors_fetch_still_does() {
    const ME: [&str; 4] = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    let wt = rig.place("T-1", 1, "").await.worktree;

    std::fs::write(wt.join("one"), "x\n").unwrap();
    git(&wt, &["add", "one"]);
    let runtimes = traced(&wt, &[&ME[..], &["commit", "-q", "-m", "one"]].concat());
    std::fs::write(wt.join("two"), "x\n").unwrap();
    git(&wt, &["add", "two"]);
    let daemons = [&ME[..], &["commit", "-q", "-m", "two"]].concat();
    git::git(&wt, &daemons).await.unwrap();
    git::git(&wt, &["push", "-q"]).await.unwrap();
    let kept = keep_reason(&wt).await;
    remove(&rig.cfg, &repo, &wt, "task/T-1").await.unwrap();

    assert_eq!((runtimes, kept), (vec!["commit".to_owned()], None));
    assert!(!wt.exists());
    // The worktrees' objects are the mirror's, and the mirror's fetch, which
    // every placement runs, still maintains them.
    let fetch = traced(&rig.mirror(), &["fetch", "-q", "--prune", "origin"]);
    assert!(fetch.contains(&"maintenance".to_owned()), "{fetch:?}");
}

#[tokio::test]
async fn removing_a_worktree_drops_its_branch_unless_another_worktree_holds_it() {
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    let one = rig.place("T-1", 1, "").await;
    let two = rig.place("T-2", 1, "").await;
    // T-2's branch is also checked out in a worktree of the mirror's own.
    let holder = rig.dir.path().join("holder");
    git(
        &rig.mirror(),
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &holder.to_string_lossy(),
        ],
    );
    git(
        &holder,
        &["checkout", "-q", "--ignore-other-worktrees", "task/T-2"],
    );

    remove(&rig.cfg, &repo, &one.worktree, "task/T-1")
        .await
        .unwrap();
    remove(&rig.cfg, &repo, &two.worktree, "task/T-2")
        .await
        .unwrap();
    assert!(!one.worktree.exists() && !two.worktree.exists());
    assert!(!git_ok(
        &rig.mirror(),
        &["rev-parse", "--verify", "-q", "refs/heads/task/T-1"]
    ));
    assert!(git_ok(
        &rig.mirror(),
        &["rev-parse", "--verify", "-q", "refs/heads/task/T-2"]
    ));

    // Somebody said that this one stays.
    let three = rig.place("T-3", 1, "").await.worktree;
    git(&three, &["worktree", "lock", "."]);
    let e = remove(&rig.cfg, &repo, &three, "task/T-3")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").starts_with(&format!(
            "git worktree move {three} {three}.gone in {}: fatal: ",
            rig.mirror().display(),
            three = three.display()
        )),
        "{e:#}"
    );
    assert!(three.join("README").exists());
}

/// A daemon can stop at any point of a removal, and the core asks the next one again.
#[tokio::test]
async fn a_removal_that_was_cut_off_is_finished() {
    let rig = Rig::new();
    let mirror = rig.mirror();
    let repo = rig.remote.display().to_string();
    let branches = || git(&mirror, &["for-each-ref", "refs/heads/task"]);
    for has_its_git in [true, false] {
        let worktree = rig.place("T-1", 1, "").await.worktree;
        let gone = worktree.with_file_name("a1.gone");
        assert!(!is_half_removed(&worktree));
        let [from, to] = [&worktree, &gone].map(|path| path.to_string_lossy());
        git(&mirror, &["worktree", "move", &from, &to]);
        if !has_its_git {
            std::fs::remove_file(gone.join(".git")).unwrap();
        }
        assert!(is_half_removed(&worktree) && !branches().is_empty());

        remove(&rig.cfg, &repo, &worktree, "task/T-1")
            .await
            .unwrap();

        assert!(!gone.exists());
        assert_eq!(branches(), "");
        let listed = git(&mirror, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
    }
}

/// A removal that was cut off, and a placement after it.
#[tokio::test]
async fn what_a_removal_left_is_in_the_way_of_no_removal_and_no_placement() {
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    let first = rig.place("T-1", 1, "").await;
    let worktree = first.worktree.clone();
    let gone = worktree.with_file_name("a1.gone");
    let leave = || {
        std::fs::create_dir_all(gone.join("deep")).unwrap();
        std::fs::write(gone.join("deep/file"), "left over").unwrap();
    };

    leave();
    assert_eq!(rig.place("T-1", 1, "").await, first);
    assert!(worktree.join("README").exists() && !gone.exists());

    leave();
    remove(&rig.cfg, &repo, &worktree, "task/T-1")
        .await
        .unwrap();
    assert!(!worktree.exists() && !gone.exists());
    let listed = git(&rig.mirror(), &["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
}

/// Has the checkout of the next worktree wait for the file `go`, with the lock of the
/// mirror. Gives that file, and one that is there once the checkout waits.
fn hold_the_next_checkout(rig: &Rig) -> [PathBuf; 2] {
    let files = ["go", "waits"].map(|name| rig.dir.path().join(name));
    let [go, waits] = files.each_ref().map(|file| file.display());
    // A process in the worktree would keep it by itself.
    let script = format!("cd /; touch {waits}; while [ ! -e {go} ]; do sleep 0.05; done");
    executable(&rig.mirror().join("hooks/post-checkout"), &script);
    files
}

async fn is_there(file: &Path) {
    while !file.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// `git worktree move` takes a changed tree with it, and the files would go.
#[tokio::test]
async fn a_file_that_is_written_while_a_removal_waits_is_kept() {
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    let worktree = rig.place("T-1", 1, "").await.worktree;
    let [go, waits] = hold_the_next_checkout(&rig);

    let removal = async {
        is_there(&waits).await;
        assert_eq!(keep_reason(&worktree).await, None);
        let mut removal = std::pin::pin!(remove(&rig.cfg, &repo, &worktree, "task/T-1"));
        let half_a_second = Duration::from_millis(500);
        let early = tokio::time::timeout(half_a_second, &mut removal).await;
        assert!(early.is_err(), "{early:?}");
        std::fs::write(worktree.join("work"), "of a person").unwrap();
        std::fs::write(&go, "").unwrap();
        removal.await
    };
    let (removed, _) = tokio::join!(removal, rig.place("T-2", 1, ""));

    assert_eq!(removed.unwrap_err().to_string(), "dirty tree");
    let work = std::fs::read_to_string(worktree.join("work"));
    assert_eq!(work.unwrap(), "of a person");
    remove(&rig.cfg, &repo, &worktree, "task/T-1")
        .await
        .unwrap_err();
    std::fs::remove_file(worktree.join("work")).unwrap();
    remove(&rig.cfg, &repo, &worktree, "task/T-1")
        .await
        .unwrap();
}

/// The first attempts of two jobs of one row have the same directory. The new one has no
/// file and no process there yet that would keep it.
#[tokio::test]
async fn a_worktree_that_is_placed_while_the_removal_of_the_old_one_waits_is_kept() {
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    let worktree = rig.place("T-1", 1, "").await.worktree;
    let gone = worktree.with_file_name("a1.gone");
    let [from, to] = [&worktree, &gone].map(|path| path.to_string_lossy());
    git(&rig.mirror(), &["worktree", "move", &from, &to]);
    let [go, waits] = hold_the_next_checkout(&rig);
    let of_the_new = || Ok(vec![(job_key("J-2"), worktree.clone())]);

    let removal = async {
        is_there(&waits).await;
        let removal = git::remove(&rig.cfg, &repo, &worktree, "task/T-1", of_the_new);
        let mut removal = std::pin::pin!(removal);
        let half_a_second = Duration::from_millis(500);
        let early = tokio::time::timeout(half_a_second, &mut removal).await;
        assert!(early.is_err(), "{early:?}");
        std::fs::write(&go, "").unwrap();
        removal.await
    };
    let (removed, placed) = tokio::join!(removal, rig.place("T-1", 1, ""));

    let why = format!(
        "the worktree {} is in use: attempt 1 of J-2 still runs there",
        worktree.display()
    );
    assert_eq!(removed.unwrap_err().to_string(), why);
    assert_eq!(placed.worktree, worktree);
    assert_eq!(git(&worktree, &["status", "--porcelain"]), "");
    let branch = git(&worktree, &["branch", "--show-current"]);
    assert_eq!(branch, "task/T-1");
}

/// Places `task` on `branch`, while the attempts of `in_use` run.
async fn place_on(
    rig: &Rig,
    task: &str,
    branch: &str,
    in_use: &[(&str, &Path)],
) -> Result<Placed, String> {
    let wt = Worktree {
        branch: branch.into(),
        ..rig.wt(task, "")
    };
    let in_use = || {
        let used = |(job, path): &(&str, &Path)| (job_key(job), path.to_path_buf());
        Ok(in_use.iter().map(used).collect())
    };
    git::prepare(
        &rig.cfg,
        HELPER,
        &job_key(&format!("J-{task}")),
        &wt,
        in_use,
    )
    .await
    .map_err(|e| format!("{e:#}"))
}

/// The branch a worktree has checked out, `HEAD` for none, and its commit.
fn at(worktree: &Path) -> [String; 2] {
    [
        git(worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        git(worktree, &["rev-parse", "HEAD"]),
    ]
}

fn on(branch: &str, commit: &str) -> [String; 2] {
    [branch.to_owned(), commit.to_owned()]
}

/// A fix row works on the branch of another row (J79), whose last worktree
/// can be on the same host. It keeps what nobody committed or pushed.
#[tokio::test]
async fn a_branch_moves_from_the_worktree_of_another_task_which_keeps_its_work() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    std::fs::write(owner.join("unpushed"), "x\n").unwrap();
    git(&owner, &["add", "unpushed"]);
    git(&owner, &["commit", "-q", "-m", "unpushed"]);
    let unpushed = git(&owner, &["rev-parse", "HEAD"]);
    std::fs::write(owner.join("README"), "edited\n").unwrap();
    std::fs::write(owner.join("staged"), "x\n").unwrap();
    git(&owner, &["add", "staged"]);
    std::fs::write(owner.join("new"), "x\n").unwrap();
    let pushed = rig.push("task/T-1", "pushed");

    let fixer = place_on(&rig, "T-2", "task/T-1", &[]).await.unwrap();
    git(&rig.mirror(), &["gc", "-q", "--prune=now"]);

    assert_eq!(fixer.base_sha, pushed);
    assert_eq!(at(&fixer.worktree), on("task/T-1", &pushed));
    assert_eq!(at(&owner), on("HEAD", &unpushed));
    assert_eq!(
        git(&owner, &["status", "--porcelain"]),
        "M README\nA  staged\n?? new"
    );
    assert_eq!(git(&owner, &["show", "HEAD:unpushed"]), "x");
    assert_eq!(
        std::fs::read_to_string(owner.join("README")).unwrap(),
        "edited\n"
    );
}

/// A run can make worktrees of its own, so one branch can have two holders.
/// The one that is not in use stays as it is too.
#[tokio::test]
async fn a_branch_in_use_by_a_running_attempt_is_refused_and_no_worktree_is_detached() {
    let mut rig = Rig::new();
    // Git names a worktree without links, and the daemon by its work root.
    let real = rig.dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    rig.cfg.work_root = rig.dir.path().join("link");
    symlink(&real, &rig.cfg.work_root).unwrap();
    let ended = rig.place("T-1", 1, "").await.worktree;
    let running = rig.place("T-3", 1, "").await.worktree;
    let nested = running.join("nested");
    let add = ["worktree", "add", "-q", "--detach"];
    git(&running, &[&add[..], &[&nested.to_string_lossy()]].concat());
    let checkout = ["checkout", "-q", "--ignore-other-worktrees", "task/T-1"];
    git(&nested, &checkout);

    let refused = place_on(&rig, "T-2", "task/T-1", &[("J-T-3", &running)]).await;
    let held = [&ended, &nested].map(|worktree| at(worktree));
    let once_ended = place_on(&rig, "T-2", "task/T-1", &[]).await.unwrap();

    assert_eq!(
        refused,
        Err(format!(
            "the worktree {} is in use: attempt 1 of J-T-3 still runs there",
            real.join("T-3/a1/nested").display()
        ))
    );
    let on_the_branch = on("task/T-1", &rig.base_sha);
    assert_eq!(held, [on_the_branch.clone(), on_the_branch.clone()]);
    assert_eq!(at(&once_ended.worktree), on_the_branch);
    let detached = on("HEAD", &rig.base_sha);
    assert_eq!(
        [&ended, &nested].map(|worktree| at(worktree)),
        [detached.clone(), detached]
    );
}

/// Attempts are counted per job, so the first attempts of two jobs of a task
/// have one directory.
#[tokio::test]
async fn the_directory_of_a_running_attempt_of_another_job_is_not_replaced() {
    let rig = Rig::new();
    let running = rig.place("T-1", 1, "").await.worktree;
    git(&running, &["checkout", "-q", "--detach"]);
    std::fs::write(running.join("new"), "x\n").unwrap();

    let refused = place_on(&rig, "T-1", "task/T-1", &[("J-0", &running)]).await;

    assert_eq!(
        refused,
        Err(format!(
            "the worktree {} is in use: attempt 1 of J-0 still runs there",
            running.display()
        ))
    );
    assert!(running.join("new").exists());
}

/// The refs that keep commits origin does not have.
fn left(rig: &Rig) -> Vec<String> {
    let refs = ["for-each-ref", "--format=%(refname)", "refs/left"];
    let refs = git(&rig.mirror(), &refs);
    refs.lines().map(str::to_owned).collect()
}

/// Writes `text` to `file` of a worktree and commits it.
fn commit(worktree: &Path, file: &str, text: &str) -> String {
    std::fs::write(worktree.join(file), text).unwrap();
    git(worktree, &["add", file]);
    git(worktree, &["commit", "-qm", text.trim()]);
    git(worktree, &["rev-parse", "HEAD"])
}

const AS_SOMEBODY: [&str; 6] = [
    "-c",
    "user.name=t",
    "-c",
    "user.email=t@example.invalid",
    "-c",
    "core.editor=true",
];

/// A run that dies in a merge or a rebase with conflicts leaves its worktree
/// so. Git moves no branch out of either by a checkout.
#[tokio::test]
async fn a_worktree_in_the_middle_of_a_merge_or_a_rebase_lets_go_and_can_still_finish_it() {
    let commands: [(&[&str], &[&str]); 3] = [
        (&["merge"], &["commit", "-q"]),
        (&["rebase"], &["rebase", "--continue"]),
        (&["rebase", "--apply"], &["rebase", "--continue"]),
    ];
    for (command, finish) in commands {
        let rig = Rig::new();
        let theirs = commit(&rig.seed, "README", "theirs\n");
        git(&rig.seed, &["push", "-q", "origin", "HEAD:main"]);
        let owner = rig.place("T-1", 1, "").await.worktree;
        git(&owner, &["reset", "-q", "--hard", &rig.base_sha]);
        let ours = commit(&owner, "README", "ours\n");
        let start = [&AS_SOMEBODY[..], command, &[theirs.as_str()]].concat();
        assert!(!git_ok(&owner, &start));
        let conflict = std::fs::read_to_string(owner.join("README")).unwrap();
        assert!(conflict.contains("ours\n") && conflict.contains("theirs\n"));
        let head = git(&owner, &["rev-parse", "HEAD"]);

        let fixer = place_on(&rig, "T-2", "task/T-1", &[]).await;

        let fixer = fixer.unwrap().worktree;
        assert_eq!(at(&fixer), on("task/T-1", &theirs), "{command:?}");
        assert_eq!(at(&owner), on("HEAD", &head), "{command:?}");
        assert_eq!(git(&owner, &["status", "--porcelain"]), "UU README");
        assert_eq!(
            std::fs::read_to_string(owner.join("README")).unwrap(),
            conflict
        );
        assert_eq!(left(&rig), [format!("refs/left/T-1/{ours}")]);

        std::fs::write(owner.join("README"), "both\n").unwrap();
        git(&owner, &["add", "README"]);
        assert!(git_ok(&owner, &[&AS_SOMEBODY[..], finish].concat()));
        assert_eq!(git(&owner, &["show", "HEAD:README"]), "both");
        assert_eq!(git(&owner, &["branch", "--show-current"]), "");
        assert_eq!(at(&fixer), on("task/T-1", &theirs), "{command:?}");
    }
}

#[tokio::test]
async fn a_worktree_in_the_middle_of_a_bisect_lets_go_and_goes_back_to_its_last_commit() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    for text in ["1", "2", "3"] {
        commit(&owner, "count", text);
    }
    let last = commit(&owner, "count", "4");
    git(&owner, &["bisect", "start", "HEAD", &rig.base_sha]);
    let middle = git(&owner, &["rev-parse", "HEAD"]);
    std::fs::write(owner.join("scratch"), "x").unwrap();
    git(&owner, &["add", "scratch"]);

    let fixer = place_on(&rig, "T-2", "task/T-1", &[]).await;

    let fixer = fixer.unwrap().worktree;
    assert_eq!(at(&fixer), on("task/T-1", &rig.base_sha));
    assert_eq!(at(&owner), on("HEAD", &middle));
    assert_ne!(middle, last);
    assert_eq!(git(&owner, &["status", "--porcelain"]), "A  scratch");
    assert_eq!(left(&rig), [format!("refs/left/T-1/{last}")]);
    git(&owner, &["bisect", "reset"]);
    assert_eq!(at(&owner), on("HEAD", &last));
}

/// `git rebase --update-refs` moves every branch between the base and the head
/// at its end, and holds them until then.
#[tokio::test]
async fn a_rebase_of_another_branch_that_would_move_this_one_at_its_end_no_longer_does() {
    for edit in [false, true] {
        let rig = Rig::new();
        let theirs = commit(&rig.seed, "README", "theirs\n");
        git(&rig.seed, &["push", "-q", "origin", "HEAD:main"]);
        let mirror = rig.mirror();
        let owner = rig.place("T-2", 1, "").await.worktree;
        git(&owner, &["reset", "-q", "--hard", &rig.base_sha]);
        let below = commit(&owner, "README", "ours\n");
        for branch in ["task/T-0", "task/T-1"] {
            git(&mirror, &["branch", branch, &below]);
        }
        commit(&owner, "top", "top\n");
        let start = [&AS_SOMEBODY[..], &["rebase", "--update-refs", &theirs]].concat();
        assert!(!git_ok(&owner, &start));

        let fixer = place_on(&rig, "T-3", "task/T-1", &[]).await;

        let fixer = fixer.unwrap().worktree;
        assert_eq!(at(&fixer), on("task/T-1", &theirs));
        assert_eq!(left(&rig), [format!("refs/left/T-1/{below}")]);
        std::fs::write(owner.join("README"), "both\n").unwrap();
        git(&owner, &["add", "README"]);
        if edit {
            // Git reads the branches to move from the list of steps again.
            let edit = [&AS_SOMEBODY[..], &["rebase", "--edit-todo"]].concat();
            assert!(git_ok(&owner, &edit));
        }
        let finish = [&AS_SOMEBODY[..], &["rebase", "--continue"]].concat();
        assert!(git_ok(&owner, &finish));
        let top = git(&owner, &["rev-parse", "HEAD"]);
        assert_eq!(at(&owner), on("task/T-2", &top));
        // The other branch that the rebase names moves with it.
        let moved = git(&owner, &["rev-parse", "HEAD~1"]);
        assert_eq!(git(&mirror, &["rev-parse", "task/T-0"]), moved);
        assert_eq!(at(&fixer), on("task/T-1", &theirs));
    }
}

/// Nothing names a commit for the worktree then, and its files stay.
#[tokio::test]
async fn a_worktree_whose_branch_was_deleted_lets_go_of_the_name() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    std::fs::write(owner.join("README"), "of the run\n").unwrap();
    git(&owner, &["update-ref", "-d", "HEAD"]);

    let fixer = place_on(&rig, "T-2", "task/T-1", &[]).await;

    assert_eq!(
        fixer.map(|placed| at(&placed.worktree)),
        Ok(on("task/T-1", &rig.base_sha))
    );
    assert_eq!(at(&owner), on("HEAD", &rig.base_sha));
    assert_eq!(git(&owner, &["status", "--porcelain"]), "M README");
}

/// A run can write the `.git` of its worktree.
#[tokio::test]
async fn a_repository_that_a_run_put_in_the_place_of_its_worktree_is_not_touched() {
    for linked in [true, false] {
        let rig = Rig::new();
        let owner = rig.place("T-1", 1, "").await.worktree;
        let elsewhere = rig.dir.path().join("elsewhere");
        let own = if linked { &elsewhere } else { &owner };
        std::fs::remove_file(owner.join(".git")).unwrap();
        let init = ["init", "-q", "-b", "task/T-1"];
        git(
            rig.dir.path(),
            &[&init[..], &[&own.to_string_lossy()]].concat(),
        );
        let commit = commit(own, "README", "of the run\n");
        if linked {
            let git_dir = format!("gitdir: {}\n", elsewhere.join(".git").display());
            std::fs::write(owner.join(".git"), git_dir).unwrap();
        }

        let fixer = place_on(&rig, "T-2", "task/T-1", &[]).await;

        assert_eq!(at(own), on("task/T-1", &commit), "linked: {linked}");
        assert_eq!(
            fixer.map(|placed| at(&placed.worktree)),
            Ok(on("task/T-1", &rig.base_sha)),
            "linked: {linked}"
        );
    }
}

#[tokio::test]
async fn a_worktree_that_cannot_be_looked_at_fails_the_placement() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    let start = rig.mirror().join("worktrees/a1/BISECT_START");
    std::fs::create_dir(&start).unwrap();

    let placed = place_on(&rig, "T-2", "task/T-1", &[]).await;

    let why = format!("reading {}: Is a directory (os error 21)", start.display());
    assert_eq!(placed, Err(why));
    assert_eq!(at(&owner), on("task/T-1", &rig.base_sha));
}

/// `git worktree lock` keeps the entry of a directory that is gone.
#[tokio::test]
async fn a_worktree_whose_directory_is_gone_holds_no_branch() {
    for (lock, next) in [(false, "T-2"), (true, "T-2"), (true, "T-1")] {
        let rig = Rig::new();
        let owner = rig.place("T-1", 1, "").await.worktree;
        if lock {
            git(&owner, &["worktree", "lock", "."]);
        }
        std::fs::remove_dir_all(&owner).unwrap();

        let placed = place_on(&rig, next, "task/T-1", &[]).await;

        assert_eq!(
            placed.map(|placed| at(&placed.worktree)),
            Ok(on("task/T-1", &rig.base_sha)),
            "locked: {lock}, next: {next}"
        );
    }
}

/// Two jobs of one row have the same directory for their first attempts.
#[tokio::test]
async fn commits_that_were_never_pushed_outlast_the_worktree_that_is_replaced() {
    for detached in [false, true] {
        let rig = Rig::new();
        let first = rig.place("T-1", 1, "").await.worktree;
        assert_eq!(left(&rig), Vec::<String>::new());
        if detached {
            git(&first, &["checkout", "-q", "--detach"]);
        }
        let unpushed = commit(&first, "work", "x\n");

        let second = rig.place("T-1", 1, "").await.worktree;

        assert_eq!(at(&second), on("task/T-1", &rig.base_sha));
        let kept = format!("refs/left/T-1/{unpushed}");
        assert_eq!(left(&rig), [kept.as_str()], "detached: {detached}");
        let work = git(&rig.mirror(), &["show", &format!("{kept}:work")]);
        assert_eq!(work, "x");
    }
}

#[tokio::test]
async fn commits_that_a_branch_left_go_30_days_after_the_last_time() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    let tip = commit(&owner, "work", "x\n");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (hour, day) = (60 * 60, 24 * 60 * 60);
    let refs = [
        ("T-7", None),
        ("T-8", Some(now - 30 * day - 60)),
        // A placement takes less than an hour.
        ("T-9", Some(now - 30 * day + hour)),
        ("T-1", Some(now - 40 * day)),
    ];
    for (task, at) in refs {
        let mut git = std::process::Command::new("git");
        git.arg("-C").arg(rig.mirror()).arg("update-ref");
        if let Some(at) = at {
            git.env("GIT_COMMITTER_DATE", format!("{at} +0000"));
            git.arg("--create-reflog");
        }
        let made = git
            .args([&format!("refs/left/{task}/{tip}"), &tip])
            .status();
        assert!(made.unwrap().success());
    }

    rig.place("T-1", 1, "").await;

    assert_eq!(
        left(&rig),
        ["T-1", "T-9"].map(|task| format!("refs/left/{task}/{tip}"))
    );
}

/// Git's maintenance drops old lines of a reflog, and the user can have it do
/// that sooner. The mirror here was made by an older daemon.
#[tokio::test]
async fn commits_that_a_branch_left_stay_when_git_keeps_no_other_reflog_for_so_long() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    let tip = commit(&owner, "work", "x\n");
    let mirror = rig.mirror();
    for key in ["reflogExpire", "reflogExpireUnreachable"] {
        let of_the_refs = format!("gc.refs/left/*.{key}");
        git_ok(&mirror, &["config", "--unset", &of_the_refs]);
        git(&mirror, &["config", &format!("gc.{key}"), "now"]);
    }

    rig.place("T-1", 1, "").await;
    git(&mirror, &["gc", "-q"]);
    rig.place("T-1", 1, "").await;

    assert_eq!(left(&rig), [format!("refs/left/T-1/{tip}")]);
}

/// A git that was killed leaves the lock of the ref that it wrote.
#[tokio::test]
async fn an_old_ref_that_cannot_be_deleted_stops_no_placement() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let old = "refs/left/T-9/old";
    git(&rig.mirror(), &["update-ref", old, &rig.base_sha]);
    std::fs::write(rig.mirror().join(format!("{old}.lock")), "").unwrap();

    let next = rig.place("T-2", 1, "").await.worktree;

    assert_eq!(at(&next), on("task/T-2", &rig.base_sha));
    assert_eq!(left(&rig), [old]);
}

#[tokio::test]
async fn a_branch_of_the_same_name_in_another_repo_stays_where_it_is() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    let other = rig.dir.path().join("other.git");
    let clone = ["clone", "-q", "--bare"];
    let (from, to) = (rig.remote.to_string_lossy(), other.to_string_lossy());
    git(rig.dir.path(), &[&clone[..], &[&from, &to]].concat());
    let wt = Worktree {
        repo: other.display().to_string(),
        branch: "task/T-1".into(),
        ..rig.wt("T-2", "")
    };
    let in_use = || Ok(vec![(job_key("J-T-1"), owner.clone())]);

    let elsewhere = git::prepare(&rig.cfg, HELPER, &job_key("J-T-2"), &wt, in_use)
        .await
        .unwrap();

    let on_the_branch = on("task/T-1", &rig.base_sha);
    assert_eq!(at(&elsewhere.worktree), on_the_branch);
    assert_eq!(at(&owner), on_the_branch);
}

/// A bare copy of the remote at `path`, with one commit more on `main`. Gives that commit.
fn another_remote(rig: &Rig, path: &Path) -> String {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let (from, to) = (rig.remote.to_string_lossy(), path.to_string_lossy());
    git(rig.dir.path(), &["clone", "-q", "--bare", &from, &to]);
    let head = rig.push(
        &format!("of-{}", path.file_name().unwrap().display()),
        "NEWS",
    );
    git(&rig.seed, &["push", "-q", &to, "HEAD:main"]);
    head
}

/// The one command in backquotes of an error, run as a person does.
fn run_the_command_of(error: &str) {
    let command = error.split('`').nth(1).unwrap();
    let status = std::process::Command::new("sh")
        .args(["-c", command])
        .status();
    assert!(status.unwrap().success(), "{command}");
}

/// F5-J162. The folder of a mirror has a `_` for each `/` and `_` of the repo.
#[tokio::test]
async fn a_repo_does_not_get_the_mirror_of_another_one_whose_name_gives_the_same_folder() {
    let rig = Rig::new();
    let [one, two] = ["a/b_c.git", "a_b/c.git"].map(|path| rig.dir.path().join(path));
    let head_of_one = another_remote(&rig, &one);
    let main_of_two = another_remote(&rig, &two);
    let of = |url: String, task: &str| Worktree {
        repo: url,
        ..rig.wt(task, "")
    };
    let [one, two] = [one, two].map(|path| path.display().to_string());
    let mirror = mirror_path(&rig.cfg, &one);
    assert_eq!(mirror, mirror_path(&rig.cfg, &two));
    let first = prepare(&rig.cfg, HELPER, &job_key("T-1"), &of(one.clone(), "T-1")).await;
    let first = first.unwrap();
    assert_eq!(first.base_sha, head_of_one);

    let error = refused(&rig, "T-2", &of(two.clone(), "T-2")).await;

    let m = mirror.display();
    let why = format!(
        "the mirror {m} is of \"{one}\" and not of \"{two}\". If the repo moved, or a run \
         wrote that URL, set the right one with `git -C '{m}' config --replace-all remote.origin.url \
         '{two}'`. If they are two repos, their names give one folder: write the URL of one in \
         another way in [remotes] of the core, such as with https:// or file:// in front"
    );
    assert_eq!(error, why);

    // The run of the first one goes on, and its worktree can be removed.
    let pushed = commit(&first.worktree, "WORK", "work");
    git(&first.worktree, &["push", "-q"]);
    let on_one = git(Path::new(&one), &["rev-parse", "task/T-1"]);
    assert_eq!(on_one, pushed);
    remove(&rig.cfg, &one, &first.worktree, &first.branch)
        .await
        .unwrap();
    assert!(!first.worktree.exists());

    let other_way = of(format!("file://{two}"), "T-2");
    let second = prepare(&rig.cfg, HELPER, &job_key("T-2"), &other_way).await;
    assert_eq!(second.unwrap().base_sha, main_of_two);
}

/// Such as after a change of `repo_url_template`. The URL of before can have a login: a
/// version before F5-J161 took one.
#[tokio::test]
async fn a_repo_that_moved_is_placed_again_after_the_command_that_the_error_names() {
    let mut rig = Rig::new();
    let wt = Worktree {
        repo: "acme/api".into(),
        ..rig.wt("T-1", "")
    };
    rig.cfg.repo_url_template = rig.remote.display().to_string();
    let old = prepare(&rig.cfg, HELPER, &job_key("T-1"), &wt).await;
    let old = old.unwrap().worktree;
    let mirror = mirror_path(&rig.cfg, "acme/api");
    let login = "https://robot:hunter2@git.example/acme/api.git";
    git(&mirror, &["config", "remote.origin.url", login]);
    let moved = rig.dir.path().join("moved.git");
    let head = another_remote(&rig, &moved);
    rig.cfg.repo_url_template = moved.display().to_string();
    let wt = Worktree {
        repo: "acme/api".into(),
        ..rig.wt("T-2", "")
    };

    let error = refused(&rig, "T-2", &wt).await;

    let start = format!(
        "the mirror {} is of \"https://git.example/acme/api.git\" (with a login, a query or \
         a fragment, left out here) and not of \"{}\". ",
        mirror.display(),
        moved.display()
    );
    assert!(error.starts_with(&start), "{error}");
    run_the_command_of(&error);
    let placed = prepare(&rig.cfg, HELPER, &job_key("T-2"), &wt).await;
    assert_eq!(placed.unwrap().base_sha, head);
    remove(&rig.cfg, "acme/api", &old, "task/T-1")
        .await
        .unwrap();
    assert!(!old.exists());
}

/// A URL with a login. The token is made up.
const LOGGED_IN: &str = "https://robot:hunter2@git.example/acme/api.git";

/// F5-J164. An ordinary command of a run would else keep every later run of the repo off the
/// host.
#[tokio::test]
async fn an_origin_that_a_run_changed_is_set_back() {
    let rig = Rig::new();
    let url = rig.remote.display().to_string();
    let elsewhere = rig.dir.path().join("elsewhere.git");
    another_remote(&rig, &elsewhere);
    let elsewhere = elsewhere.to_string_lossy();
    let run = rig.place("T-1", 1, "").await.worktree;
    let mut attempt = 1;
    for change in [
        &["remote", "set-url", "origin", &elsewhere][..],
        &["remote", "set-url", "--add", "origin", &elsewhere],
        &["remote", "set-url", "origin", LOGGED_IN],
        &["config", "--unset", "remote.origin.url"],
    ] {
        git(&run, change);
        attempt += 1;

        let next = rig.place("T-2", attempt, "").await;

        assert_eq!(next.base_sha, rig.base_sha, "{change:?}");
        let origin = git(&run, &["config", "--get-all", "remote.origin.url"]);
        assert_eq!(origin, url, "{change:?}");
    }
}

/// Runs the test above by itself and reads its stderr, which is the log.
#[test]
fn each_origin_that_is_set_back_is_in_the_log_without_its_login() {
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "an_origin_that_a_run_changed_is_set_back"])
        .arg("--nocapture")
        .output()
        .unwrap();

    let log = String::from_utf8(ran.stderr).unwrap();
    let told: Vec<&str> = log
        .lines()
        .filter_map(|line| line.split_once("] a run made the origin of "))
        .map(|(_, told)| told)
        .collect();
    assert_eq!(told.len(), 4, "{log}");
    let without = ".git \"https://git.example/acme/api.git\" (with a login, a query or a \
                   fragment, left out here), and it is \"/";
    assert!(told[2].contains(without), "{log}");
    assert!(told[2].ends_with("/remote.git\" again"), "{log}");
    assert!(!log.contains("hunter2"), "{log}");
}

/// Such as the mirror of a version before F5-J164, which wrote no record of its remote. It
/// can be of another repo, and a run of that one can go on there.
#[tokio::test]
async fn an_origin_that_nobody_knows_is_refused_until_a_person_sets_it() {
    let mut rig = Rig::new();
    // Both need the quotes of the command.
    rig.cfg.mirror_root = rig.dir.path().join("the mirrors");
    let here = rig.dir.path().join("it's here.git");
    std::fs::rename(&rig.remote, &here).unwrap();
    let url = here.display().to_string();
    rig.remote = here;
    let run = rig.place("T-1", 1, "").await.worktree;
    let long = format!("https://git.example/{}#hunter2", "a".repeat(300));
    let cut = format!(
        "\"https://git.example/{}\"... (with a login, a query or a fragment, left out here)",
        "a".repeat(180)
    );
    let changes = [
        (
            &["remote", "set-url", "--add", "origin", "/b.git"][..],
            format!("\"{url}\\n/b.git\""),
        ),
        (
            &["remote", "set-url", "origin", LOGGED_IN],
            "\"https://git.example/acme/api.git\" (with a login, a query or a fragment, left out \
             here)"
                .to_owned(),
        ),
        (
            &["config", "--unset", "remote.origin.url"],
            "\"\"".to_owned(),
        ),
        (&["remote", "set-url", "origin", &long], cut),
    ];
    for (n, (change, shown)) in changes.into_iter().enumerate() {
        let task = format!("T-{}", n + 2);
        git(&run, &["config", "--unset", "factory.remote"]);
        git(&run, change);

        let error = refused(&rig, &task, &rig.wt(&task, "")).await;

        let start = format!(
            "the mirror {} is of {shown} and not of \"{url}\". ",
            rig.mirror().display()
        );
        assert!(error.starts_with(&start), "{error}");
        run_the_command_of(&error);
        rig.place(&task, 1, "").await;
        let known = git(&run, &["config", "--get-all", "factory.remote"]);
        assert_eq!(known, url);
    }
}

/// A push of a run gives the mirror another value for the ref of origin, or
/// its first one. Here that is when the fetch has read the ref and waits for
/// the commits, and git then writes neither value.
#[tokio::test]
async fn a_fetch_goes_on_when_a_run_moves_or_makes_its_ref_of_origin() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    rig.push("task/T-1", "first");
    rig.place("T-1", 1, "").await;
    let hook = rig.dir.path().join("hook");
    // Git reads this setting from no config of the remote.
    let serve = format!(
        "git -c uploadpack.packObjectsHook={} upload-pack",
        hook.display()
    );
    git(
        &rig.mirror(),
        &["config", "remote.origin.uploadpack", &serve],
    );

    let mut starts = Vec::new();
    for task in ["T-1", "T-2"] {
        let pushed = rig.push(&format!("task/{task}"), &format!("next-of-{task}"));
        let writes = format!(
            "#!/bin/sh\ngit --git-dir={} update-ref refs/remotes/origin/task/{task} {}\n\
             echo {task} >> {}\nexec \"$@\"\n",
            rig.mirror().display(),
            rig.base_sha,
            rig.dir.path().join("collisions").display()
        );
        std::fs::write(&hook, writes).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        starts.push((rig.place(task, 2, "").await.base_sha, pushed));
    }

    for (start, pushed) in starts {
        assert_eq!(start, pushed);
    }
    let collisions = std::fs::read_to_string(rig.dir.path().join("collisions")).unwrap();
    assert_eq!(collisions, "T-1\nT-2\n");
}

/// F5-J163. At the end of a fetch git reads the record of every worktree and every branch,
/// and dies when one goes in between. Here a record that it reads is a pipe, so the fetch
/// stands still there.
#[tokio::test]
async fn a_removal_takes_no_worktree_and_no_branch_while_a_fetch_reads_them() {
    let rig = Rig::new();
    let repo = rig.remote.display().to_string();
    rig.place("T-1", 1, "").await;
    let done = rig.place("T-2", 1, "").await.worktree;
    let head = rig.push("main", "NEWS");
    let common = rig.mirror().join("worktrees/a1/commondir");
    let [aside, pipe] = ["aside", "pipe"].map(|name| rig.dir.path().join(name));
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    std::fs::rename(&common, &aside).unwrap();
    std::fs::rename(&pipe, &common).unwrap();
    let there = || {
        let branch = ["rev-parse", "--verify", "-q", "refs/heads/task/T-2"];
        [
            git_ok(&rig.mirror(), &branch),
            rig.mirror().join("worktrees/a11").exists(),
        ]
    };

    let removal = async {
        // Opens once git reads the pipe. A plain open would wait there for ever when the
        // fetch ends before it.
        let mut open = std::fs::File::options();
        open.write(true).custom_flags(OFlag::O_NONBLOCK.bits());
        let mut to_git = None;
        let opened = common::eventually(|| {
            to_git = open.open(&common).ok();
            to_git.is_some()
        });
        assert!(opened.await, "the fetch never reads the pipe");
        let mut to_git = to_git.unwrap();
        // Only that fetch has the pipe, and every other git reads the file.
        std::fs::rename(&aside, &common).unwrap();
        let mut removal = std::pin::pin!(remove(&rig.cfg, &repo, &done, "task/T-2"));
        // As long as a removal that does not wait takes, and more.
        let early = tokio::time::timeout(Duration::from_secs(2), &mut removal).await;
        let there = there();
        std::io::Write::write_all(&mut to_git, b"../..\n").unwrap();
        drop(to_git);
        let removed = match early {
            Ok(removed) => removed,
            Err(_) => removal.await,
        };
        (there, removed)
    };
    let ((there_meanwhile, removed), placed) = tokio::join!(removal, rig.place("T-3", 1, ""));

    assert_eq!(there_meanwhile, [true, true]);
    removed.unwrap();
    assert_eq!(there(), [false, false]);
    assert!(!done.exists());
    assert_eq!(placed.base_sha, head);
}

/// A cleanup deletes the config of its branch, and git does not wait for the
/// file. The cleanup hangs here where it deletes the branch.
#[tokio::test]
async fn a_placement_writes_no_config_while_a_cleanup_runs() {
    let rig = Rig::new();
    let done = rig.place("T-1", 1, "").await.worktree;
    let [deleting, go] = hold_the_next_change_of_the_branch(&rig);
    let config = ["config", "gc.refs/left/*.reflogExpire"];
    git(&rig.mirror(), &["config", "--unset", config[1]]);
    let repo = rig.remote.display().to_string();
    let placement = async {
        let deadline = std::time::Instant::now() + common::WAIT;
        while !deleting.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the branch is never deleted"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut placing = std::pin::pin!(rig.place("T-2", 1, ""));
        // As long as a placement that does not wait takes, and more.
        let early = tokio::time::timeout(Duration::from_secs(1), &mut placing).await;
        let written = git_ok(&rig.mirror(), &config);
        std::fs::write(&go, "").unwrap();
        let placed = match early {
            Ok(placed) => placed,
            Err(_) => placing.await,
        };
        (placed, written)
    };

    let (cleaned, (second, written)) =
        tokio::join!(remove(&rig.cfg, &repo, &done, "task/T-1"), placement);

    cleaned.unwrap();
    assert!(!written);
    assert_eq!(second, placed(&rig, "T-2", 1, &rig.base_sha));
    assert_eq!(git(&rig.mirror(), &config), "never");
}

/// A big tree takes long to delete. Here the deletion stands still, because the one thread
/// that its runtime has for such work is taken.
#[tokio::test]
async fn a_placement_does_not_wait_until_the_files_of_a_removal_are_deleted() {
    let rig = Rig::new();
    let done = rig.place("T-1", 1, "").await.worktree;
    let gone = done.with_file_name("a1.gone");
    let [deleting, go] = hold_the_next_change_of_the_branch(&rig);
    let (delete, may_delete) = std::sync::mpsc::channel::<()>();
    let removal = {
        let (cfg, go, done) = (rig.cfg.clone(), go.clone(), done.clone());
        let repo = rig.remote.display().to_string();
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().max_blocking_threads(1).build();
        let take_the_thread = async move {
            let begun = common::eventually(|| deleting.exists()).await;
            tokio::task::spawn_blocking(move || may_delete.recv());
            std::fs::write(go, "").unwrap();
            assert!(begun, "the branch is never deleted");
        };
        std::thread::spawn(move || {
            let removal = remove(&cfg, &repo, &done, "task/T-1");
            let both = async { tokio::join!(removal, take_the_thread).0 };
            runtime.unwrap().block_on(both)
        })
    };
    assert!(common::eventually(|| go.exists()).await);

    let second = tokio::time::timeout(common::WAIT, rig.place("T-2", 1, "")).await;
    let was_there = gone.join("README").exists();
    delete.send(()).unwrap();
    removal.join().unwrap().unwrap();

    assert_eq!(second.unwrap(), placed(&rig, "T-2", 1, &rig.base_sha));
    assert!(was_there);
    assert!(!gone.exists());
}

/// Git runs `script` in the mirror's `reference-transaction` hook for each
/// change of the local branch `task/T-1`, with the state of the change as `$1`.
fn on_a_change_of_the_branch(rig: &Rig, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let hook = rig.mirror().join("hooks/reference-transaction");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let text = format!("#!/bin/sh\ngrep -q ' refs/heads/task/T-1$' || exit 0\n{script}\n");
    std::fs::write(&hook, text).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    hook
}

/// Has the next change of that branch wait for the file `go`. Gives one that is there once
/// it waits, and `go`.
fn hold_the_next_change_of_the_branch(rig: &Rig) -> [PathBuf; 2] {
    let files = ["changing", "go"].map(|name| rig.dir.path().join(name));
    let [changing, go] = files.each_ref().map(|file| file.display());
    let script = format!(
        "[ $1 = committed ] && mkdir {changing} || exit 0\n\
         while [ ! -e {go} ]; do sleep 0.02; done"
    );
    on_a_change_of_the_branch(rig, &script);
    files
}

/// The daemon can die there too: the next placement does the same again.
#[tokio::test]
async fn a_placement_that_ends_after_the_detach_is_done_again() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    std::fs::write(owner.join("new"), "x\n").unwrap();
    let pushed = rig.push("task/T-1", "pushed");
    let hook = on_a_change_of_the_branch(&rig, "exit 1");

    let cut_off = place_on(&rig, "T-2", "task/T-1", &[]).await;
    let between = at(&owner);
    std::fs::remove_file(hook).unwrap();
    let again = place_on(&rig, "T-2", "task/T-1", &[]).await.unwrap();

    assert!(cut_off.is_err(), "{cut_off:?}");
    let detached = on("HEAD", &rig.base_sha);
    assert_eq!([between, at(&owner)], [detached.clone(), detached]);
    assert!(owner.join("new").exists());
    assert_eq!(at(&again.worktree), on("task/T-1", &pushed));
}

/// The cleanup of the owner's worktree deletes its branch when no worktree
/// holds it, and between the detach and the add none does.
#[tokio::test]
async fn a_cleanup_waits_for_a_placement_that_moves_the_branch() {
    let rig = Rig::new();
    let owner = rig.place("T-1", 1, "").await.worktree;
    let pushed = rig.push("task/T-1", "pushed");
    let [moving, go] = hold_the_next_change_of_the_branch(&rig);
    let repo = rig.remote.display().to_string();
    let cleanup = async {
        let deadline = std::time::Instant::now() + common::WAIT;
        while !moving.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the branch never moves"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut removal = std::pin::pin!(remove(&rig.cfg, &repo, &owner, "task/T-1"));
        // As long as a removal that does not wait takes, and more.
        let early = tokio::time::timeout(Duration::from_secs(1), &mut removal).await;
        std::fs::write(&go, "").unwrap();
        match early {
            Ok(done) => done,
            Err(_) => removal.await,
        }
    };

    let (fixer, cleaned) = tokio::join!(place_on(&rig, "T-2", "task/T-1", &[]), cleanup);

    assert_eq!(
        fixer.map(|placed| at(&placed.worktree)),
        Ok(on("task/T-1", &pushed))
    );
    cleaned.unwrap();
    assert!(!owner.exists());
}

/// The `Worktree` of a run that judges `head`: no branch.
fn judged(rig: &Rig, job: &str, head: &str) -> Worktree {
    Worktree {
        branch: String::new(),
        judged_head: true,
        ..rig.wt(job, head)
    }
}

fn job_key(job: &str) -> AttemptKey {
    AttemptKey {
        job_id: job.into(),
        attempt: 1,
    }
}

#[tokio::test]
async fn a_judged_head_is_checked_out_at_its_commit_on_no_branch_beside_its_diff() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    // A branch of the job's name on the remote is not what the job judges.
    rig.push("review/J-1", "OTHER");
    git(&rig.seed, &["tag", "v1", &rig.base_sha]);
    git(&rig.seed, &["push", "-q", "origin", "v1"]);
    let wt = judged(&rig, "J-1", &head);

    assert_eq!(fc_daemon::wire::check(&assigned(wt.clone())), Ok(()));
    let placed = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();

    let dir = worktree_path(&rig.cfg, "J-1", 1);
    let checkout = dir.join("head");
    assert_eq!(
        placed,
        Placed {
            worktree: dir.clone(),
            branch: String::new(),
            base_sha: head.clone(),
        }
    );
    assert_eq!(git(&checkout, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&checkout, &["branch", "--show-current"]), "");
    assert_eq!(
        std::fs::read_to_string(dir.join("base.diff")).unwrap(),
        "diff --git a/NEWS b/NEWS\nnew file mode 100644\nindex 0000000..587be6b\n\
         --- /dev/null\n+++ b/NEWS\n@@ -0,0 +1 @@\n+x\n"
    );
    // The directory the runtime starts in is no repository. The checkout is
    // one of its own, and its config holds what `git init` writes: no
    // remote and no credential helper.
    assert!(!dir.join(".git").exists());
    assert!(!dir.join("last-failure.txt").exists());
    assert_eq!(
        git(&checkout, &["config", "--local", "--list"]),
        "core.repositoryformatversion=0\ncore.filemode=true\ncore.bare=false\n\
         core.logallrefupdates=true"
    );
    // Nothing in the repository says where it came from or how to log in.
    // Git writes a URL without its `.git`.
    let of_the_fetch = [
        rig.remote.with_extension("").display().to_string(),
        HELPER.to_owned(),
    ];
    assert_eq!(
        files_that_hold(&checkout.join(".git"), &of_the_fetch),
        Vec::<PathBuf>::new()
    );
    assert_eq!(
        git(&checkout, &["for-each-ref", "--format=%(refname)"]),
        "refs/judged/base"
    );
    assert!(!rig.mirror().exists());
}

/// The files under `dir` that hold one of `needles`.
fn files_that_hold(dir: &Path, needles: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_that_hold(&path, needles));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            if needles
                .iter()
                .any(|n| bytes.windows(n.len()).any(|w| w == n.as_bytes()))
            {
                found.push(path);
            }
        }
    }
    found
}

/// The placement's error, once nothing of it is left on the disk.
async fn refused(rig: &Rig, job: &str, wt: &Worktree) -> String {
    let error = prepare(&rig.cfg, HELPER, &job_key(job), wt)
        .await
        .unwrap_err();
    assert!(!worktree_path(&rig.cfg, job, 1).exists());
    format!("{error:#}")
}

/// Issue 36: a run with a shell points the mirror's fetch elsewhere and sets
/// the mirror's integration branch to the head, so the head's diff against
/// that branch is empty. The diff a judged head gets is the honest one.
#[tokio::test]
async fn a_forged_integration_branch_in_the_mirror_does_not_empty_the_diff() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    rig.place("T-0", 1, "").await;
    let diff = |job: &'static str| {
        let (rig, wt) = (&rig, judged(&rig, job, &head));
        async move {
            let placed = prepare(&rig.cfg, HELPER, &job_key(job), &wt).await.unwrap();
            std::fs::read_to_string(placed.worktree.join("base.diff")).unwrap()
        }
    };

    let honest = diff("J-1").await;
    git(
        &rig.mirror(),
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/nothing/*:refs/remotes/nothing/*",
        ],
    );
    git(
        &rig.mirror(),
        &["update-ref", "refs/remotes/origin/main", &head],
    );
    let forged = diff("J-2").await;

    assert_eq!(
        git(&rig.mirror(), &["rev-parse", "refs/remotes/origin/main"]),
        head
    );
    assert_eq!(forged, honest);
    assert!(honest.ends_with("+x\n"), "{honest}");
}

#[tokio::test]
async fn a_judged_head_whose_branch_is_gone_from_the_remote_is_placed() {
    let rig = Rig::new();
    // The mirror is from before the head, whose branch no fetch of it saw.
    rig.place("T-0", 1, "").await;
    let head = rig.push("change", "NEWS");
    git(&rig.seed, &["push", "-q", "origin", ":change"]);
    assert_eq!(
        git(&rig.remote, &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/main"
    );

    let placed = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap();

    assert_eq!(
        git(&placed.worktree.join("head"), &["rev-parse", "HEAD"]),
        head
    );
}

#[tokio::test]
async fn a_judged_head_the_remote_does_not_have_is_refused_by_its_commit_id() {
    let rig = Rig::new();
    let gone = "deadbeef".repeat(5);

    let error = refused(&rig, "J-1", &judged(&rig, "J-1", &gone)).await;

    assert!(
        error.ends_with(&format!("upload-pack: not our ref {gone}")),
        "{error}"
    );
}

#[tokio::test]
async fn a_judged_head_that_changes_nothing_is_refused() {
    let rig = Rig::new();
    assert_eq!(
        refused(&rig, "J-1", &judged(&rig, "J-1", &rig.base_sha)).await,
        "the head changes nothing against main"
    );
}

/// `.gitmodules` can tell git to leave the change of a submodule out of a
/// diff. The reviewer gets the change all the same.
#[tokio::test]
async fn a_judged_head_cannot_hide_the_change_of_a_submodule() {
    let rig = Rig::new();
    let commit = |id: &str, message: &str| {
        let link = format!("160000,{id},sub");
        git(&rig.seed, &["update-index", "--add", "--cacheinfo", &link]);
        git(&rig.seed, &["commit", "-q", "-m", message]);
    };
    std::fs::write(
        rig.seed.join(".gitmodules"),
        "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n\tignore = all\n",
    )
    .unwrap();
    git(&rig.seed, &["add", ".gitmodules"]);
    commit(&"1".repeat(40), "a submodule");
    git(&rig.seed, &["push", "-q", "origin", "HEAD:main"]);
    commit(&"2".repeat(40), "another commit of the submodule");
    git(&rig.seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&rig.seed, &["rev-parse", "HEAD"]);

    let placed = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap();

    assert_eq!(
        std::fs::read_to_string(placed.worktree.join("base.diff")).unwrap(),
        format!(
            "diff --git a/sub b/sub\nindex 1111111..2222222 160000\n--- a/sub\n+++ b/sub\n\
             @@ -1 +1 @@\n-Subproject commit {}\n+Subproject commit {}\n",
            "1".repeat(40),
            "2".repeat(40)
        )
    );
}

#[tokio::test]
async fn a_judged_head_with_no_commit_of_the_integration_branch_is_refused() {
    let rig = Rig::new();
    git(&rig.seed, &["checkout", "-q", "--orphan", "alone"]);
    git(&rig.seed, &["commit", "-q", "-m", "alone"]);
    git(&rig.seed, &["push", "-q", "origin", "HEAD:alone"]);
    let head = git(&rig.seed, &["rev-parse", "HEAD"]);

    let error = refused(&rig, "J-1", &judged(&rig, "J-1", &head)).await;

    assert!(
        error.starts_with(r#"the head has no base on the integration branch "main": git "#),
        "{error}"
    );
}

/// The integration branch holds a merge of `feature` and of `guard`. The head
/// is its author's own merge of the same two commits, without the guard. A
/// diff from `feature`, the base that git names first, does not show that
/// landing the head removes the guard.
#[tokio::test]
async fn a_judged_head_with_two_bases_is_refused_until_the_integration_branch_is_merged_into_it() {
    let rig = Rig::new();
    let seed = &rig.seed;
    let at = |date: &str, args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(seed)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .env("GIT_COMMITTER_DATE", date)
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
        git(seed, &["rev-parse", "HEAD"])
    };
    let commit = |file: &str, date: &str| {
        git(seed, &["checkout", "-q", "-B", file, &rig.base_sha]);
        std::fs::write(seed.join(file), "x\n").unwrap();
        git(seed, &["add", file]);
        at(date, &["commit", "-q", "-m", file])
    };
    let guard = commit("guard", "2026-02-01T00:00:00Z");
    let feature = commit("feature", "2026-03-01T00:00:00Z");
    git(seed, &["checkout", "-q", "-B", "main", &guard]);
    git(seed, &["merge", "-q", "--no-ff", "-m", "main", &feature]);
    git(seed, &["push", "-q", "origin", "HEAD:main"]);
    git(seed, &["checkout", "-q", "-B", "change", &feature]);
    git(seed, &["merge", "-q", "--no-ff", "--no-commit", &guard]);
    git(seed, &["rm", "-q", "-f", "guard"]);
    std::fs::write(seed.join("NEWS"), "news of the change\n").unwrap();
    git(seed, &["add", "NEWS"]);
    git(seed, &["commit", "-q", "-m", "change"]);
    git(seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(seed, &["rev-parse", "HEAD"]);
    assert_eq!(git(seed, &["merge-base", "main", &head]), feature);
    assert_eq!(git(seed, &["diff", "--name-only", &feature, &head]), "NEWS");

    let error = refused(&rig, "J-1", &judged(&rig, "J-1", &head)).await;
    git(seed, &["merge", "-q", "-m", "main into change", "main"]);
    git(seed, &["rm", "-q", "-f", "--ignore-unmatch", "guard"]);
    git(
        seed,
        &["commit", "-q", "--allow-empty", "-m", "change again"],
    );
    git(seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(seed, &["rev-parse", "HEAD"]);
    let placed = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-2"),
        &judged(&rig, "J-2", &head),
    )
    .await
    .unwrap();

    assert_eq!(
        error,
        "the head has 2 merge bases with main, and a diff from one of them can hide a change; \
         merge main into the head, which makes the base unique"
    );
    let diff = std::fs::read_to_string(placed.worktree.join("base.diff")).unwrap();
    assert_eq!(
        diff.lines()
            .filter(|line| line.starts_with("--- ") || line.starts_with("+++ "))
            .collect::<Vec<_>>(),
        [
            "--- /dev/null",
            "+++ b/NEWS",
            "--- a/guard",
            "+++ /dev/null"
        ]
    );
}

/// A worker's placement hangs in its fetch and holds the lock of the mirror.
/// The placement of a judged head in the same repo ends all the same.
#[tokio::test]
async fn a_judged_head_does_not_wait_for_the_mirror_of_a_worker() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    rig.place("T-0", 1, "").await;
    let (started, release) = (rig.dir.path().join("started"), rig.dir.path().join("go"));
    let hang = format!(
        "touch {}; while [ ! -e {} ]; do sleep 0.02; done; false",
        started.display(),
        release.display()
    );
    git(
        &rig.mirror(),
        &["config", "remote.origin.uploadpack", &format!("{hang};:")],
    );
    let (cfg, wt) = (rig.cfg.clone(), rig.wt("T-1", ""));
    let worker =
        tokio::spawn(async move { prepare(&cfg, HELPER, &job_key("J-T-1"), &wt).await.is_ok() });
    while !started.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let judged = tokio::time::timeout(
        Duration::from_secs(30),
        prepare(
            &rig.cfg,
            HELPER,
            &job_key("J-1"),
            &judged(&rig, "J-1", &head),
        ),
    )
    .await;
    let the_worker_still_waits = !worker.is_finished();
    std::fs::write(&release, "").unwrap();
    let the_worker_was_placed = worker.await.unwrap();

    assert_eq!(judged.unwrap().unwrap().base_sha, head);
    assert!(the_worker_still_waits);
    assert!(!the_worker_was_placed);
}

/// The processes with `text` in their command line, but for the zombies.
fn processes_that_name(text: &str) -> Vec<String> {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|p| std::fs::read(p.path().join("cmdline")).ok())
        .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
        .filter(|line| line.contains(text))
        .collect()
}

/// The clock jumps past the limit once the remote has the request, so the
/// load of the machine does not matter.
#[tokio::test]
async fn a_judged_placement_ends_at_its_limit_and_leaves_no_process_and_no_directory() {
    let mut rig = Rig::new();
    let (url, requests) = web_remote(None);
    rig.cfg.judged_placement_s = 500;
    let wt = Worktree {
        repo: url.clone(),
        ..judged(&rig, "J-1", &rig.base_sha)
    };
    let pass_the_limit = async {
        while requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(500)).await;
        tokio::time::resume();
    };

    let (error, ()) = tokio::join!(refused(&rig, "J-1", &wt), pass_the_limit);

    assert_eq!(processes_that_name(&url), Vec::<String>::new());
    assert!(
        error.ends_with("stopped, the placement has a limit of 500 s"),
        "{error}"
    );
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_judged_placement_dropped_half_way_leaves_no_process_and_no_directory() {
    let rig = Rig::new();
    let (url, requests) = web_remote(None);
    let wt = Worktree {
        repo: url.clone(),
        ..judged(&rig, "J-1", &rig.base_sha)
    };
    let dir = worktree_path(&rig.cfg, "J-1", 1);

    let key = job_key("J-1");
    let half_way = async {
        while requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        (dir.exists(), processes_that_name(&url).is_empty())
    };
    let (was_there, was_idle) = tokio::select! {
        placed = prepare(&rig.cfg, HELPER, &key, &wt) => panic!("{placed:?}"),
        seen = half_way => seen,
    };

    assert_eq!((was_there, was_idle), (true, false));
    assert!(!dir.exists());
    // The kill was sent at the drop. The kernel ends the processes after it.
    while !processes_that_name(&url).is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The token goes from the helper to the remote and nowhere else.
#[tokio::test]
async fn a_judged_placement_logs_in_with_the_helper_and_no_error_holds_the_token() {
    let rig = Rig::new();
    let (url, requests) = web_remote(Some(LOG_IN));
    let answer = rig.dir.path().join("answer");
    std::fs::write(&answer, "username=x-access-token\npassword=ghs-secret\n").unwrap();
    let helper = format!("!cat {} #", answer.display());
    let wt = Worktree {
        repo: url,
        ..judged(&rig, "J-1", &rig.base_sha)
    };

    let error = prepare(&rig.cfg, &helper, &job_key("J-1"), &wt)
        .await
        .unwrap_err();

    let logins: Vec<bool> = requests
        .lock()
        .unwrap()
        .iter()
        // x-access-token:ghs-secret
        .map(|r| r.contains("Authorization: Basic eC1hY2Nlc3MtdG9rZW46Z2hzLXNlY3JldA=="))
        .collect();
    assert_eq!(logins, [false, true]);
    let error = format!("{error:#}");
    assert!(error.contains("Authentication failed"), "{error}");
    assert!(!error.contains("ghs-secret"), "{error}");
    assert!(!worktree_path(&rig.cfg, "J-1", 1).exists());
}

/// Flow 5 §7.1: the core's words on the last attempt reach the run as a
/// file, whatever they hold.
#[tokio::test]
async fn a_relaunched_judged_head_is_placed_beside_why_its_last_attempt_failed() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let wt = Worktree {
        last_failure: "invalid-result\nunknown variant `@/etc/passwd`\n".into(),
        ..judged(&rig, "J-1", &head)
    };

    let placed = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(placed.worktree.join("last-failure.txt")).unwrap(),
        "invalid-result\nunknown variant `@/etc/passwd`\n"
    );
}

/// Flow 5 §3.10: the last verdict and the task reach the run as files beside
/// the head. Without them there is no file, and one of the head's own with such
/// a name stays in `head`.
#[tokio::test]
async fn a_judged_head_is_placed_beside_the_last_verdict_and_the_task() {
    let rig = Rig::new();
    let head = rig.push("change", "task.txt");
    let first = judged(&rig, "J-1", &head);
    let second = Worktree {
        previous_verdict: "V-1.1, blocking\n| @/etc/passwd\n".into(),
        task_text: "T-1\n| add @/etc/passwd\n".into(),
        ..judged(&rig, "J-2", &head)
    };
    let names = |dir: &Path| {
        let entries = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };

    let first = prepare(&rig.cfg, HELPER, &job_key("J-1"), &first)
        .await
        .unwrap()
        .worktree;
    let second = prepare(&rig.cfg, HELPER, &job_key("J-2"), &second)
        .await
        .unwrap()
        .worktree;

    assert_eq!(names(&first), ["base.diff", "head"]);
    assert!(first.join("head/task.txt").exists());
    assert_eq!(
        names(&second),
        ["base.diff", "head", "previous-verdict.txt", "task.txt"]
    );
    assert_eq!(
        ["previous-verdict.txt", "task.txt"]
            .map(|name| std::fs::read_to_string(second.join(name)).unwrap()),
        [
            "V-1.1, blocking\n| @/etc/passwd\n",
            "T-1\n| add @/etc/passwd\n"
        ]
    );
}

/// A run with a shell shares the mirror and can leave a replace ref in it,
/// which makes every worktree of the mirror hold another commit's files
/// under the replaced commit's id. The judged head is the commit itself.
#[tokio::test]
async fn a_replace_ref_in_the_mirror_does_not_change_a_judged_head() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let other = rig.push("other", "OTHER");
    rig.place("T-0", 1, "").await;
    git(&rig.mirror(), &["replace", &head, &other]);
    let files = |dir: &Path| {
        ["NEWS", "OTHER"]
            .map(|file| dir.join(file).exists())
            .to_vec()
    };

    let judged = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap();
    let worker = rig.place("T-1", 1, &head).await;

    assert_eq!(files(&judged.worktree.join("head")), [true, false]);
    assert_eq!(
        std::fs::read_to_string(judged.worktree.join("base.diff")).unwrap(),
        "diff --git a/NEWS b/NEWS\nnew file mode 100644\nindex 0000000..587be6b\n\
         --- /dev/null\n+++ b/NEWS\n@@ -0,0 +1 @@\n+x\n"
    );
    assert_eq!(files(&worker.worktree), [false, true]);
}

#[tokio::test]
async fn a_leftover_judged_head_of_the_same_attempt_is_replaced() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let wt = judged(&rig, "J-1", &head);
    let first = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();
    std::fs::write(first.worktree.join("head/scratch"), "left over").unwrap();

    let again = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();

    assert_eq!(again, first);
    assert!(!again.worktree.join("head/scratch").exists());
}

#[tokio::test]
async fn a_judged_head_in_a_repo_without_the_integration_branch_is_refused() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let on = |base_branch: &str| Worktree {
        base_branch: base_branch.into(),
        ..judged(&rig, "J-1", &head)
    };

    let missing = refused(&rig, "J-1", &on("develop")).await;
    let unnamed = refused(&rig, "J-1", &on("")).await;

    assert!(
        missing.ends_with("fatal: couldn't find remote ref refs/heads/develop"),
        "{missing}"
    );
    assert!(
        unnamed.ends_with("fatal: invalid refspec '+refs/heads/:refs/judged/base'"),
        "{unnamed}"
    );
}

/// The `Worktree` of a run that reads `branch`, with `files` beside it.
fn read_only(rig: &Rig, job: &str, branch: &str, files: &[(&str, &str)]) -> Worktree {
    let files = files.iter().map(|(name, text)| TextFile {
        name: (*name).into(),
        text: (*text).into(),
    });
    Worktree {
        branch: String::new(),
        read_branch: branch.into(),
        files: files.collect(),
        ..rig.wt(job, "")
    }
}

#[tokio::test]
async fn a_branch_to_read_is_placed_at_its_remote_head_beside_the_files() {
    let rig = Rig::new();
    // The mirror and a worktree on this host are behind the remote.
    rig.place("T-1", 1, "").await;
    rig.push("task/T-1", "OLD");
    let pushed = rig.push("task/T-1", "NEWS");
    let files = [
        ("question.txt", "| which? @/etc/passwd\n"),
        ("decisions.txt", ""),
        ("brief-T-1.txt", "| ünï\u{2028}code\r\n"),
    ];
    let wt = Worktree {
        last_failure: "invalid-result\n".into(),
        ..read_only(&rig, "J-1", "task/T-1", &files)
    };

    let placed = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();
    let main = read_only(&rig, "J-2", "main", &[]);
    let of_main = prepare(&rig.cfg, HELPER, &job_key("J-2"), &main)
        .await
        .unwrap();

    let dir = worktree_path(&rig.cfg, "J-1", 1);
    assert_eq!(
        placed,
        Placed {
            worktree: dir.clone(),
            branch: String::new(),
            base_sha: pushed.clone(),
        }
    );
    let ls_remote = git(&rig.seed, &["ls-remote", "origin", "refs/heads/task/T-1"]);
    assert_eq!(ls_remote, format!("{pushed}\trefs/heads/task/T-1"));
    let checkout = dir.join("head");
    assert_eq!(at(&checkout), on("HEAD", &pushed));
    assert!(checkout.join("NEWS").exists() && !checkout.join("OLD").exists());
    assert_eq!(
        fired(&dir),
        [
            "brief-T-1.txt",
            "decisions.txt",
            "head",
            "last-failure.txt",
            "question.txt"
        ]
    );
    for (name, text) in files {
        assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), text);
    }
    assert_eq!(of_main.base_sha, rig.base_sha);
    assert_eq!(fired(&of_main.worktree), ["head"]);
}

/// A run that got round its tools has nowhere to push to and no login.
#[tokio::test]
async fn a_checkout_to_read_has_no_remote_and_no_helper() {
    let rig = Rig::new();
    let wt = read_only(&rig, "J-1", "main", &[]);

    let placed = prepare(&rig.cfg, HELPER, &job_key("J-1"), &wt)
        .await
        .unwrap();

    let checkout = placed.worktree.join("head");
    assert_eq!(
        git(&checkout, &["config", "--local", "--list"]),
        "core.repositoryformatversion=0\ncore.filemode=true\ncore.bare=false\n\
         core.logallrefupdates=true"
    );
    let of_the_fetch = [
        rig.remote.with_extension("").display().to_string(),
        HELPER.to_owned(),
    ];
    assert_eq!(
        files_that_hold(&checkout.join(".git"), &of_the_fetch),
        Vec::<PathBuf>::new()
    );
    assert!(!git_ok(&checkout, &["push", "origin", "HEAD:main"]));
    assert!(!rig.mirror().exists());
}

#[tokio::test]
async fn a_branch_to_read_that_the_remote_does_not_have_is_refused_by_its_name() {
    let rig = Rig::new();
    // A tag of that name is no branch.
    git(&rig.seed, &["tag", "task/T-9", &rig.base_sha]);
    git(&rig.seed, &["push", "-q", "origin", "task/T-9"]);

    let error = refused(&rig, "J-1", &read_only(&rig, "J-1", "task/T-9", &[])).await;

    assert!(
        error.ends_with("fatal: couldn't find remote ref refs/heads/task/T-9"),
        "{error}"
    );
}

/// The names of the commands that ran, each of which leaves a file.
fn fired(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The mirror's config names a filter, a diff driver, an external diff, a
/// file monitor and a hook, as the `git config` of a run with a shell can,
/// and the mirror's `info/attributes` selects the filter. The head selects
/// them with its own attributes too, which also mark every file as binary
/// and ask for CRLF line ends. A worker's worktree of that head runs them.
/// The placement of the same head for a run that judges it runs none, and
/// its files and its diff are the commit's.
#[tokio::test]
async fn nothing_the_mirror_names_or_the_head_selects_reaches_a_judged_head() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    rig.place("T-0", 1, "").await;
    let d = rig.dir.path();
    let ran = d.join("ran");
    let hooks = d.join("hooks");
    std::fs::create_dir_all(&ran).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();
    let touch = |name: &str| format!("touch {}/{name}", ran.display());
    let script = |path: PathBuf, name: &str| {
        std::fs::write(&path, format!("#!/bin/sh\n{}\n", touch(name))).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    };
    script(hooks.join("post-checkout"), "hook");
    for (key, value) in [
        ("filter.evil.smudge", format!("{}; cat", touch("smudge"))),
        ("filter.evil.clean", format!("{}; cat", touch("clean"))),
        ("diff.evil.textconv", format!("{}; cat", touch("textconv"))),
        ("diff.evil.command", touch("driver")),
        ("diff.external", script(d.join("external"), "external")),
        ("core.fsmonitor", script(d.join("monitor"), "monitor")),
        ("core.hooksPath", hooks.display().to_string()),
    ] {
        git(&rig.mirror(), &["config", key, &value]);
    }
    std::fs::create_dir_all(rig.mirror().join("info")).unwrap();
    std::fs::write(rig.mirror().join("info/attributes"), "* filter=evil\n").unwrap();
    git(
        &rig.seed,
        &["checkout", "-q", "-B", "change", &rig.base_sha],
    );
    std::fs::write(
        rig.seed.join(".gitattributes"),
        "* filter=evil -diff text eol=crlf\n",
    )
    .unwrap();
    std::fs::write(rig.seed.join("NEWS"), "x\n").unwrap();
    git(&rig.seed, &["add", ".gitattributes", "NEWS"]);
    git(&rig.seed, &["commit", "-q", "-m", "attributes"]);
    git(&rig.seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&rig.seed, &["rev-parse", "HEAD"]);

    let judged = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap();
    let for_the_judged_head = fired(&ran);
    let diff = std::fs::read_to_string(judged.worktree.join("base.diff")).unwrap();
    rig.place("T-1", 1, &head).await;

    assert_eq!(for_the_judged_head, Vec::<String>::new());
    assert_eq!(
        diff.lines()
            .filter(|line| line.starts_with('+'))
            .collect::<Vec<_>>(),
        [
            "+++ b/.gitattributes",
            "+* filter=evil -diff text eol=crlf",
            "+++ b/NEWS",
            "+x"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(judged.worktree.join("head/NEWS")).unwrap(),
        "x\n"
    );
    assert_eq!(fired(&ran), ["hook", "monitor", "smudge"]);
}

/// A directory `name` beside the work root, with a file at `a1/file`: what a
/// deletion of attempt 1 would take there.
fn canary(rig: &Rig, name: &str) -> (PathBuf, PathBuf) {
    let elsewhere = rig.dir.path().join(name);
    let file = elsewhere.join("a1/file");
    std::fs::create_dir_all(elsewhere.join("a1")).unwrap();
    std::fs::write(&file, "x").unwrap();
    (elsewhere, file)
}

#[tokio::test]
async fn a_judged_placement_deletes_nothing_through_a_link() {
    let rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let (elsewhere, file) = canary(&rig, "elsewhere");
    let of_job = rig.cfg.work_root.join("J-1");
    std::fs::create_dir_all(&rig.cfg.work_root).unwrap();
    symlink(&elsewhere, &of_job).unwrap();
    let of_another = worktree_path(&rig.cfg, "J-2", 1);
    std::fs::create_dir_all(of_another.parent().unwrap()).unwrap();
    symlink(elsewhere.join("a1"), &of_another).unwrap();

    let error = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap_err();
    let beside = prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-2"),
        &judged(&rig, "J-2", &head),
    )
    .await
    .unwrap();

    assert_eq!(
        error.to_string(),
        format!("opening {}: ENOTDIR: Not a directory", of_job.display())
    );
    assert_eq!(beside.worktree, of_another);
    assert!(!of_another.is_symlink() && of_another.join("head/NEWS").exists());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "x");
    assert_eq!(std::fs::read_dir(elsewhere.join("a1")).unwrap().count(), 1);
}

/// The placement is dropped after its job's directory became a link.
#[tokio::test]
async fn a_judged_placement_that_is_dropped_deletes_its_own_directory_and_no_other() {
    let rig = Rig::new();
    let (url, requests) = web_remote(None);
    let wt = Worktree {
        repo: url,
        ..judged(&rig, "J-1", &rig.base_sha)
    };
    let (elsewhere, file) = canary(&rig, "elsewhere");
    let of_job = rig.cfg.work_root.join("J-1");
    let moved = rig.dir.path().join("moved");
    let key = job_key("J-1");
    let swapped = async {
        while requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        std::fs::rename(&of_job, &moved).unwrap();
        symlink(&elsewhere, &of_job).unwrap();
        moved.join("a1/head").exists()
    };

    let was_there = tokio::select! {
        placed = prepare(&rig.cfg, HELPER, &key, &wt) => panic!("{placed:?}"),
        was_there = swapped => was_there,
    };

    assert!(was_there && !moved.join("a1").exists());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "x");
}

#[tokio::test]
async fn a_judged_head_is_placed_under_a_work_root_that_is_a_link() {
    let mut rig = Rig::new();
    let head = rig.push("change", "NEWS");
    let real = rig.dir.path().join("real");
    std::fs::create_dir_all(real.join("J-1/a1")).unwrap();
    std::fs::write(real.join("J-1/a1/left"), "x").unwrap();
    rig.cfg.work_root = rig.dir.path().join("link");
    symlink(&real, &rig.cfg.work_root).unwrap();

    prepare(
        &rig.cfg,
        HELPER,
        &job_key("J-1"),
        &judged(&rig, "J-1", &head),
    )
    .await
    .unwrap();

    assert!(real.join("J-1/a1/head/NEWS").exists());
    assert!(!real.join("J-1/a1/left").exists());
}

/// F5-J159. The clock is paused once the remote has the request, and goes on when
/// nothing else can.
#[tokio::test]
async fn a_clone_from_a_remote_that_says_nothing_is_ended_and_the_next_one_begins_anew() {
    let mut rig = Rig::new();
    let (url, requests) = web_remote(None);
    rig.cfg.repo_url_template.clone_from(&url);
    let wt = Worktree {
        repo: "acme/api".into(),
        ..rig.wt("T-1", "")
    };
    let marker = marker(&rig.cfg, &job_key("T-1"));
    let begun = || {
        let begun = !requests.lock().unwrap().is_empty();
        // The next daemon finds a clone that outlives this one by it.
        assert!(!begun || environments_of(&url).iter().all(|e| e.contains(&marker)));
        begun
    };
    let (error, waited) = standing_still(refused(&rig, "T-1", &wt), begun).await;

    assert!((230..=280).contains(&waited), "{waited}");
    assert!(error.starts_with("git -c credential.helper="), "{error}");
    let end = ": ended, because it stood still for 240s";
    assert!(error.ends_with(end), "{error}");
    assert_eq!(processes_that_name(&url), Vec::<String>::new());

    rig.cfg.repo_url_template = rig.remote.display().to_string();
    let placed = prepare(&rig.cfg, HELPER, &job_key("T-1"), &wt).await;
    assert_eq!(placed.unwrap().base_sha, rig.base_sha);
}

/// What `call` gives, and the seconds from the moment that `begun` holds. The clock is
/// paused then, and goes on when nothing else can.
async fn standing_still<T>(call: impl Future<Output = T>, begun: impl Fn() -> bool) -> (T, u64) {
    let pause = async {
        while !begun() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::pause();
        tokio::time::Instant::now()
    };
    let (out, from) = tokio::join!(call, pause);
    let waited = from.elapsed().as_secs();
    tokio::time::resume();
    (out, waited)
}

/// The environment of each process with `text` in its command line. There is one at
/// least.
fn environments_of(text: &str) -> Vec<String> {
    let text_of = |file: PathBuf| {
        let text = std::fs::read(file).unwrap_or_default();
        String::from_utf8_lossy(&text).replace('\0', " ")
    };
    let of: Vec<String> = std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter(|p| text_of(p.path().join("cmdline")).contains(text))
        .map(|p| text_of(p.path().join("environ")))
        .filter(|environment| !environment.is_empty())
        .collect();
    assert_ne!(of, Vec::<String>::new());
    of
}

fn executable(file: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(file, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The files that a git made and that keep every later one out.
fn lock_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            found.extend(lock_files(&entry.path()));
        } else if entry.path().extension().is_some_and(|e| e == "lock") {
            found.push(entry.path());
        }
    }
    found
}

/// A fetch that has its refs locked, and a hook that never ends.
#[tokio::test]
async fn a_git_that_is_ended_leaves_no_lock_in_the_mirror() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let head = rig.push("main", "NEWS");
    let hook = rig.mirror().join("hooks/reference-transaction");
    executable(&hook, "[ \"$1\" != prepared ] || exec sleep 1000");
    let locked = || !lock_files(&rig.mirror().join("refs")).is_empty();

    let wt = rig.wt("T-2", "");
    let (error, _) = standing_still(refused(&rig, "T-2", &wt), locked).await;

    assert!(error.ends_with("it stood still for 240s"), "{error}");
    assert!(error.contains(" fetch --prune origin in "), "{error}");
    assert_eq!(lock_files(&rig.mirror()), Vec::<PathBuf>::new());
    std::fs::remove_file(hook).unwrap();
    assert_eq!(rig.place("T-2", 1, "").await.base_sha, head);
}

/// The core never hears of its path, so no cleanup would come for it.
#[tokio::test]
async fn a_worktree_whose_checkout_is_ended_is_gone() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let mirror = rig.mirror();
    let begun = rig.dir.path().join("begun");
    let hangs = format!("touch {}; exec sleep 1000", begun.display());
    let hook = mirror.join("hooks/post-checkout");
    let of_t2 = mirror.join("worktrees/a11");

    // Once with all of its files, and once with a part of them.
    executable(&hook, &hangs);
    let wt = rig.wt("T-2", "");
    let (error, _) = standing_still(refused(&rig, "T-2", &wt), || begun.exists()).await;
    assert!(error.contains("git worktree add -B task/T-2 "), "{error}");
    assert!(error.ends_with("it stood still for 240s"), "{error}");
    assert!(!of_t2.exists());

    std::fs::remove_file(hook).unwrap();
    std::fs::remove_file(&begun).unwrap();
    std::fs::write(mirror.join("info/attributes"), "* filter=slow\n").unwrap();
    git(&mirror, &["config", "filter.slow.smudge", &hangs]);
    let (error, _) = standing_still(refused(&rig, "T-2", &wt), || begun.exists()).await;
    assert!(error.contains("git worktree add -B task/T-2 "), "{error}");
    assert!(!of_t2.exists());

    git(&mirror, &["config", "--unset", "filter.slow.smudge"]);
    assert_eq!(
        rig.place("T-2", 1, "").await,
        placed(&rig, "T-2", 1, &rig.base_sha)
    );
}

/// The placement says why it failed, and not why the rest of it is still there.
#[tokio::test]
async fn a_failed_checkout_that_cannot_be_removed_is_replaced_by_the_next_one() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let hook = rig.mirror().join("hooks/post-checkout");
    executable(&hook, "chmod 500 ..; echo no >&2; exit 1");
    let wt = rig.wt("T-2", "");

    let error = prepare(&rig.cfg, HELPER, &job_key("T-2"), &wt).await;

    let error = format!("{:#}", error.unwrap_err());
    assert!(error.contains("git worktree add -B task/T-2 "), "{error}");
    let left = worktree_path(&rig.cfg, "T-2", 1);
    assert!(left.exists());
    let task_dir = left.parent().unwrap();
    let writable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(task_dir, writable).unwrap();
    std::fs::remove_file(hook).unwrap();
    assert_eq!(
        rig.place("T-2", 1, "").await,
        placed(&rig, "T-2", 1, &rig.base_sha)
    );
}

/// What a clone leaves that was killed, by this version and by the one before it, which
/// cloned into the mirror itself.
#[tokio::test]
async fn the_rest_of_a_clone_that_was_cut_off_is_replaced() {
    let rig = Rig::new();
    let mirror = rig.mirror();
    std::fs::create_dir_all(mirror.join("objects/pack")).unwrap();
    std::fs::write(mirror.join("config.lock"), "").unwrap();
    let half = mirror.with_extension("half");
    std::fs::create_dir_all(half.join("objects")).unwrap();
    assert_eq!(rig.place("T-1", 1, "").await.base_sha, rig.base_sha);
    assert!(!half.exists());

    let rig = Rig::new();
    let mirror = rig.mirror();
    git(
        rig.dir.path(),
        &["init", "-q", "--bare", &mirror.to_string_lossy()],
    );
    git(
        &mirror,
        &["config", "remote.origin.url", &rig.remote.to_string_lossy()],
    );
    assert_eq!(rig.place("T-1", 1, "").await.base_sha, rig.base_sha);
}

#[tokio::test]
async fn a_broken_mirror_with_more_than_a_clone_in_it_is_left_alone() {
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let mirror = rig.mirror();
    std::fs::remove_file(mirror.join("HEAD")).unwrap();

    let error = refused(&rig, "T-2", &rig.wt("T-2", "")).await;

    let why = format!(
        "the mirror {} is not whole, and no clone makes the \"worktrees\" in it: save what you \
         need of it and remove the folder",
        mirror.display()
    );
    assert_eq!(error, why);
    assert!(mirror.join("worktrees/a1").exists());

    // Here nothing is broken but one line of its config.
    let rig = Rig::new();
    rig.place("T-1", 1, "").await;
    let mirror = rig.mirror();
    git(&mirror, &["config", "--unset", "remote.origin.fetch"]);

    let error = refused(&rig, "T-2", &rig.wt("T-2", "")).await;

    let m = mirror.display();
    let line =
        format!("git -C '{m}' config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'");
    let why = format!(
        "the mirror {m} is not whole, and no clone makes the \"worktrees\" in it: put its refspec \
         back with `{line}`"
    );
    assert_eq!(error, why);
    let status = std::process::Command::new("sh")
        .args(["-c", &line])
        .status();
    assert!(status.unwrap().success());
    rig.place("T-2", 1, "").await;
}

/// A person's own git config can give a URL a login, and git says it when it finds the URL
/// wrong. The core records the error for good.
#[tokio::test]
async fn no_error_shows_a_login_that_the_config_of_git_puts_into_a_url() {
    let rig = Rig::new();
    let url = "http://127.0.0.1:1/acme/api.git";
    let mirror = mirror_path(&rig.cfg, url);
    std::fs::create_dir_all(&rig.cfg.mirror_root).unwrap();
    let (from, to) = (rig.remote.to_string_lossy(), mirror.to_string_lossy());
    git(rig.dir.path(), &["clone", "-q", "--bare", &from, &to]);
    let refspec = "+refs/heads/*:refs/remotes/origin/*";
    for (key, value) in [
        ("remote.origin.fetch", refspec),
        ("remote.origin.url", url),
        (
            "url.http://robot:hu/nt'er2@127.0.0.1:1/.insteadOf",
            "http://127.0.0.1:1/",
        ),
    ] {
        git(&mirror, &["config", key, value]);
    }
    let said = std::process::Command::new("git")
        .arg("-C")
        .arg(&mirror)
        .args(["fetch", "origin"])
        .output()
        .unwrap();
    let said = String::from_utf8(said.stderr).unwrap();
    assert!(said.contains("'http://robot:hu/nt'er2@127."), "{said}");
    let wt = Worktree {
        repo: url.into(),
        ..rig.wt("T-1", "")
    };

    let error = refused(&rig, "T-1", &wt).await;

    let shown = format!(": fatal: unable to access '{url}/': ");
    assert!(error.contains(&shown), "{error}");
    let secret = ["robot", "nt'er2"].iter().any(|part| error.contains(part));
    assert!(!secret, "{error}");
}

/// Such as the window of a desktop, which waits for a person. A run can also write
/// one into the config of the mirror.
#[tokio::test]
async fn git_asks_nobody_for_a_password() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let (url, _) = web_remote(Some(LOG_IN));
    let mirror = mirror_path(&rig.cfg, &url);
    std::fs::create_dir_all(&rig.cfg.mirror_root).unwrap();
    let (from, to) = (rig.remote.to_string_lossy(), mirror.to_string_lossy());
    git(rig.dir.path(), &["clone", "-q", "--bare", &from, &to]);
    git(&mirror, &["remote", "set-url", "origin", &url]);
    let refspec = "+refs/heads/*:refs/remotes/origin/*";
    git(&mirror, &["config", "remote.origin.fetch", refspec]);
    let window = rig.dir.path().join("window");
    let asked = rig.dir.path().join("asked");
    let script = format!("#!/bin/sh\ntouch {}\n", asked.display());
    std::fs::write(&window, script).unwrap();
    std::fs::set_permissions(&window, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &mirror,
        &["config", "core.askPass", &window.to_string_lossy()],
    );
    let wt = Worktree {
        repo: url,
        ..rig.wt("T-1", "")
    };

    let error = refused(&rig, "T-1", &wt).await;

    assert!(!asked.exists(), "{error}");
    assert!(error.contains("terminal prompts disabled"), "{error}");
}

/// The error of a git command that runs `script`, after the words that name
/// the command.
async fn complaint(script: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let alias = format!("alias.x=!{script}");
    let error = git::git(dir.path(), &["-c", &alias, "x"])
        .await
        .unwrap_err()
        .to_string();
    let named = format!("git -c {alias} x in {}: ", dir.path().display());
    error.strip_prefix(&named).unwrap().to_owned()
}

/// The error goes to the core, and a message over 4 MiB would end every
/// session that sends it.
#[tokio::test]
async fn an_error_holds_both_ends_of_a_long_complaint() {
    let numbers = |from: u32, to: u32| {
        let lines: Vec<String> = (from..=to).map(|n| n.to_string()).collect();
        lines.join("\n")
    };

    assert_eq!(
        complaint("seq 1 1000000 >&2; exit 3; :").await,
        format!(
            "{}\n... 6884804 bytes left out ...\n{}",
            numbers(1, 539),
            numbers(999_709, 1_000_000)
        )
    );
    assert_eq!(
        complaint("printf %04096d 0 >&2; exit 3; :").await,
        "0".repeat(4096)
    );
    // One line, and both cuts would fall inside a character of two bytes.
    assert_eq!(
        complaint("printf a >&2; printf '\\303\\251%.0s' $(seq 3000) >&2; printf b >&2; exit 3; :")
            .await,
        format!(
            "a{e}\n... 1908 bytes left out ...\n{e}b",
            e = "\u{e9}".repeat(1023)
        )
    );
}

#[tokio::test]
async fn an_error_of_a_silent_command_names_its_exit_status() {
    assert_eq!(complaint("exit 3; :").await, "exit status: 3");
    assert_eq!(complaint("kill -9 $PPID; :").await, "signal: 9 (SIGKILL)");
}

#[tokio::test]
async fn a_judged_placement_names_the_directory_that_it_cannot_make() {
    let rig = Rig::new();
    let of_job = rig.cfg.work_root.join("J-1");
    std::fs::create_dir_all(&rig.cfg.work_root).unwrap();
    std::fs::write(&of_job, "a file").unwrap();

    let error = refused(&rig, "J-1", &judged(&rig, "J-1", &rig.base_sha)).await;

    assert_eq!(
        error,
        format!("creating {}: File exists (os error 17)", of_job.display())
    );
}
