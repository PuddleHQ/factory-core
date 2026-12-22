//! Mirrors and per-attempt worktrees (flow 5 §3.10) and the cleanup keep
//! rules (flow 6 §8), against a local bare repo as the remote.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::path::{Path, PathBuf};

use common::git;
use fc_daemon::config::Config;
use fc_daemon::git::{keep_reason, mirror_path, prepare, remove, worktree_path};
use fc_daemon::ledger::{AttemptKey, Placed};
use fc_proto::hostlink::v1::Worktree;

const HELPER: &str = "!true";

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

    // The remote has the branch now: the next attempt starts from its head,
    // and the earlier attempt lets go of the branch.
    let pushed = rig.push("task/T-1", "one");
    let stray = rig.dir.path().join("work/T-1/notes");
    std::fs::create_dir(&stray).unwrap();
    let second = rig.place("T-1", 2, "").await;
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
    let again = rig.place("T-1", 1, "").await;
    assert_eq!(again, first);
    assert!(!again.worktree.join("scratch").exists());
    assert_eq!(git(&again.worktree, &["status", "--porcelain"]), "");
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
            mirror = mirror.display(),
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
    fc_daemon::git::git(&wt, &daemons).await.unwrap();
    fc_daemon::git::git(&wt, &["push", "-q"]).await.unwrap();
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

    let e = remove(&rig.cfg, &repo, &one.worktree, "task/T-1")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").starts_with(&format!(
            "git worktree remove {} in {}: fatal: ",
            one.worktree.display(),
            rig.mirror().display()
        )),
        "{e:#}"
    );
}
