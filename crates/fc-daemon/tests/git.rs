//! Mirrors and per-attempt worktrees (flow 5 §3.10) and the cleanup keep
//! rules (flow 6 §8), against a local bare repo as the remote.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{LOG_IN, git, web_remote};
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
            judged_head: false,
            last_failure: String::new(),
            previous_verdict: String::new(),
            task_text: String::new(),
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
    rig.cfg.judged_placement_s = 540;
    let wt = Worktree {
        repo: url.clone(),
        ..judged(&rig, "J-1", &rig.base_sha)
    };
    let pass_the_limit = async {
        while requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(540)).await;
        tokio::time::resume();
    };

    let (error, ()) = tokio::join!(refused(&rig, "J-1", &wt), pass_the_limit);

    assert_eq!(processes_that_name(&url), Vec::<String>::new());
    assert!(
        error.ends_with("stopped, the placement has a limit of 540 s"),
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

/// The error of a git command that runs `script`, after the words that name
/// the command.
async fn complaint(script: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let alias = format!("alias.x=!{script}");
    let error = fc_daemon::git::git(dir.path(), &["-c", &alias, "x"])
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
