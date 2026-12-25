//! A GitHub in one JSON file, for tests. Every call takes an exclusive lock
//! on `<file>.lock`, reads the world, changes it and replaces the file by a
//! rename, so a test and a core that is killed with `kill -9` and restarted
//! share one consistent world.
//!
//! The world moves only when it is read: each [`GitHub::observe`] of a repo
//! and each [`GitHub::arm_state`] of its PRs is one step of its CI and its merge queue. A new head's checks report
//! after `CiScript::polls` observations; a PR with auto-merge on whose
//! required checks pass enters the queue on the next step, with a commit of
//! the queue's own. It merges on the first step after that on which each
//! required name passes on that commit too: CI reports there at once, and a
//! status counts only on the commit it was posted on. If a required name fails
//! there, the PR leaves the queue. Auto-merge follows the PR, not a head: it
//! stays on across a push, as on GitHub, unless
//! `FakeRepo::drop_auto_merge_on_push` is set. It also stays on after a direct
//! merge, and goes off with a merge of the queue.
//!
//! `FakeRepo::code_scanning` adds a rule for code scanning, which no required
//! name shows. GitHub looks at auto-merge when the required checks pass, and
//! the PR gets no entry when the scan still runs then, also not once it
//! passes. Turning auto-merge on again gives it one. That is the worst case of
//! what was seen (F6-J90): GitHub often makes the entry by itself.

use crate::http::conclusion;
use crate::{
    AppliedSettings, ArmState, BranchRunObserved, ClosedPr, Digest, GitHub, GitHubError,
    MintedToken, NewPr, PrHandle, PrObserved, PrRef, PrUnreadable, REVIEW, RULESET, RepoName,
    RepoSnapshot, Result, RevokeOutcome, Secret, SeenStatus, Sha256, StatusState, Timestamp,
    check_commit, check_status, fmt, is_factory_branch, is_review,
};
use fc_domain::model::{
    BranchHead, Check, Conclusion, LastRemoval, MergeState, Mergeable, PrState, QueueEntry,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct World {
    pub repos: BTreeMap<RepoName, FakeRepo>,
    /// Minted tokens by fingerprint.
    pub tokens: BTreeMap<String, String>,
    pub revoked: Vec<String>,
    pub next_token: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakeRepo {
    pub branches: BTreeMap<String, String>,
    pub prs: Vec<FakePr>,
    pub ruleset: Option<FakeRuleset>,
    pub delete_branch_on_merge: bool,
    pub ci: CiScript,
    /// Completed runs on the integration branch, oldest first.
    pub branch_runs: Vec<BranchRunObserved>,
    pub next_run: u64,
    /// Every merge, by PR number: a test asserts there is one per task.
    pub merged: Vec<u64>,
    /// A git repo whose branches are this repo's pushes: a real daemon
    /// pushes there, and each call first takes in what moved.
    #[serde(default)]
    pub git_remote: Option<PathBuf>,
    /// The branch heads last taken in from `git_remote`.
    #[serde(default)]
    pub git_seen: BTreeMap<String, String>,
    /// GitHub turns auto-merge off when someone without write access pushes
    /// to the PR. Every push of the factory has write access, so the default
    /// is GitHub's for those: auto-merge stays on across a push.
    #[serde(default)]
    pub drop_auto_merge_on_push: bool,
    #[serde(default)]
    pub queue: FakeQueue,
    /// The ruleset asks for a code scanning result, which comes after that
    /// many observations of a head.
    #[serde(default)]
    pub code_scanning: Option<u32>,
    /// The statuses on each commit, oldest first. The fake does not keep
    /// GitHub's limit of 1,000 for a commit and context.
    #[serde(default)]
    pub statuses: BTreeMap<String, Vec<FakeStatus>>,
    /// Every commit that a branch, a PR or the merge queue ever named.
    #[serde(default)]
    pub commits: BTreeSet<String>,
    /// How many commits the merge queue made: no two of them are the same.
    #[serde(default)]
    pub queue_builds: u64,
}

/// What the merge queue does with its entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FakeQueue {
    #[default]
    Runs,
    /// It keeps each entry: it merges none and takes none out.
    Holds,
    /// It names no commit for a new entry, as GitHub does before it has built
    /// one. Such an entry waits.
    NamesNoCommit,
    /// It fails each entry in the step that makes it, so no read shows one. The
    /// first required check fails on the commit of the queue.
    FailsAtOnce,
}

/// A commit status as GitHub's REST API names its parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakeStatus {
    pub context: String,
    /// `success`, `failure`, `pending` or `error`.
    pub state: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakeRuleset {
    pub required_checks: Vec<String>,
    pub merge_queue: bool,
}

/// What CI reports for every head: each named check, pending for the first
/// `polls` observations of the head and concluded after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiScript {
    pub checks: Vec<(String, Conclusion)>,
    pub polls: u32,
}

impl Default for CiScript {
    fn default() -> Self {
        Self {
            checks: vec![("ci".into(), Conclusion::Success)],
            polls: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakePr {
    pub number: u64,
    pub head: String,
    pub head_sha: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub state: PrState,
    pub draft: bool,
    /// Whether auto-merge is on. As on GitHub, it names no head.
    pub auto_merge: bool,
    pub queued: bool,
    pub merge_commit: Option<String>,
    /// Observations since the head last changed.
    pub polls_on_head: u32,
    pub run_ids: Vec<u64>,
    /// While set, `observe` cannot read the PR and reports this reason for
    /// it when it is tracked, as GitHub does for a PR it cannot resolve.
    #[serde(default)]
    pub unreadable: Option<String>,
    /// The paths the PR changes, in GitHub's order, or `None` while GitHub
    /// gives no complete list of them.
    #[serde(default)]
    pub changed_files: Option<Vec<String>>,
    /// The commit that the PR's queue entry names while it is queued. The
    /// queue makes one for an entry that has none.
    #[serde(default)]
    pub queue_commit: Option<String>,
    #[serde(default)]
    pub kept_out: KeptOut,
    /// Why the merge queue let go of the PR, each time, in GitHub's words.
    #[serde(default)]
    pub removals: Vec<String>,
    /// The checks that did not pass on the commit of the queue at the last of
    /// `removals`.
    #[serde(default)]
    pub failed_in_queue: Vec<Check>,
    /// When somebody last opened the PR again, as GitHub writes a time.
    #[serde(default)]
    pub reopened_at: Option<String>,
}

/// What keeps a PR with green required checks out of the queue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeptOut {
    #[default]
    No,
    /// GitHub looked at auto-merge while the scan ran, and does not look again
    /// until auto-merge is turned on anew.
    PassedOver,
    /// A rule holds the head, and no check shows it: a scan that lacks one of
    /// the languages of the base branch does that. Only a push ends it.
    Held,
}

pub struct FileFake {
    path: PathBuf,
    lock_path: PathBuf,
}

fn fake_err(e: impl fmt::Display) -> GitHubError {
    GitHubError::Fake(e.to_string())
}

fn not_found(what: String) -> GitHubError {
    GitHubError::Api {
        status: 404,
        message: what,
    }
}

impl FileFake {
    /// A fake over `path`. The world is empty until something is written.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut lock_path = path.clone().into_os_string();
        lock_path.push(".lock");
        Self {
            path,
            lock_path: lock_path.into(),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs `f` on the world under the file lock and writes the result back.
    pub fn with_world<R>(&self, f: impl FnOnce(&mut World) -> R) -> std::io::Result<R> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock_path)?;
        lock.lock()?;
        let mut world: World = match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => World::default(),
            Err(e) => return Err(e),
        };
        let before = world.clone();
        for repo in world.repos.values_mut() {
            // A branch that moves in git now had another head until here.
            repo.take_in_commits();
            repo.take_in_git()?;
            repo.take_in_commits();
        }
        let out = f(&mut world);
        if world != before {
            let mut tmp = self.path.clone().into_os_string();
            tmp.push(".tmp");
            let mut file = File::create(&tmp)?;
            file.write_all(&serde_json::to_vec_pretty(&world).map_err(std::io::Error::other)?)?;
            file.sync_all()?;
            std::fs::rename(&tmp, &self.path)?;
        }
        drop(lock);
        Ok(out)
    }

    pub fn world(&self) -> std::io::Result<World> {
        self.with_world(|world| world.clone())
    }

    /// A push to `branch`: an open PR with that head moves to the new head,
    /// its checks start again and auto-merge drops, as on GitHub.
    pub fn push(&self, repo: &RepoName, branch: &str, sha: &str) -> std::io::Result<()> {
        self.with_world(|world| {
            world
                .repos
                .entry(repo.clone())
                .or_default()
                .push(branch, sha);
        })
    }

    /// Makes `repo` follow the branches of the git repo at `remote`.
    pub fn follow_git(&self, repo: &RepoName, remote: &Path) -> std::io::Result<()> {
        self.with_world(|world| {
            world.repos.entry(repo.clone()).or_default().git_remote = Some(remote.to_owned());
        })
    }

    fn call<R>(&self, f: impl FnOnce(&mut World) -> Result<R>) -> Result<R> {
        self.with_world(f).map_err(fake_err)?
    }
}

fn repo_mut<'w>(world: &'w mut World, repo: &RepoName) -> Result<&'w mut FakeRepo> {
    world
        .repos
        .get_mut(repo)
        .ok_or_else(|| not_found(format!("repo {repo}")))
}

fn pr_mut(repo: &mut FakeRepo, number: u64) -> Result<&mut FakePr> {
    repo.prs
        .iter_mut()
        .find(|pr| pr.number == number)
        .ok_or_else(|| not_found(format!("PR #{number}")))
}

/// A sha that is the same for the same input, so runs are reproducible.
fn derived_sha(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    crate::hex(digest.iter().take(20))
}

impl FakePr {
    fn leave_queue(&mut self, reason: &str) {
        if self.queued {
            self.removals.push(reason.to_owned());
            self.failed_in_queue.clear();
        }
        self.queued = false;
        self.queue_commit = None;
    }

    /// Half a year after the last removal.
    fn enqueued_at(&self) -> String {
        format!("{}-07-01T00:00:00Z", 2000 + self.removals.len())
    }

    /// The fake has no clock, so each removal is a year after the one before.
    fn last_removal(&self) -> LastRemoval {
        self.removals
            .last()
            .map_or(LastRemoval::Never, |reason| LastRemoval::Removed {
                at: format!("{}-01-01T00:00:00Z", 2000 + self.removals.len()),
                reason: reason.clone(),
                failed: self.failed_in_queue.clone(),
            })
    }
}

impl FakeRepo {
    fn push(&mut self, branch: &str, sha: &str) {
        self.branches.insert(branch.to_owned(), sha.to_owned());
        let keep_auto_merge = !self.drop_auto_merge_on_push;
        for pr in self
            .prs
            .iter_mut()
            .filter(|pr| pr.head == branch && pr.state == PrState::Open && pr.head_sha != sha)
        {
            sha.clone_into(&mut pr.head_sha);
            pr.polls_on_head = 0;
            pr.kept_out = KeptOut::No;
            pr.auto_merge &= keep_auto_merge;
            // Nobody saw yet what GitHub calls this removal.
            pr.queued = false;
            pr.queue_commit = None;
        }
    }

    /// Applies every branch of `git_remote` that moved since it was last read.
    fn take_in_git(&mut self) -> std::io::Result<()> {
        let Some(remote) = &self.git_remote else {
            return Ok(());
        };
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(remote)
            .args([
                "for-each-ref",
                "--format=%(refname:short) %(objectname)",
                "refs/heads",
            ])
            .output()?;
        if !out.status.success() {
            return Err(std::io::Error::other(
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ));
        }
        let refs = String::from_utf8_lossy(&out.stdout);
        for (branch, sha) in refs.lines().filter_map(|line| line.split_once(' ')) {
            if self.git_seen.get(branch).map(String::as_str) != Some(sha) {
                self.git_seen.insert(branch.to_owned(), sha.to_owned());
                self.push(branch, sha);
            }
        }
        Ok(())
    }

    /// Keeps the commits that the repo names now. Each call does this first,
    /// so a commit is known after the call that brought it.
    fn take_in_commits(&mut self) {
        let of_prs = self.prs.iter().flat_map(|pr| {
            [&pr.queue_commit, &pr.merge_commit]
                .into_iter()
                .flatten()
                .chain([&pr.head_sha])
        });
        self.commits
            .extend(self.branches.values().chain(of_prs).cloned());
    }

    fn required(&self) -> Vec<String> {
        self.ruleset
            .as_ref()
            .map(|r| r.required_checks.clone())
            .unwrap_or_default()
    }

    /// What reported on the PR's head: CI, and the newest status of each
    /// context.
    fn checks(&self, pr: &FakePr) -> Vec<Check> {
        let mut checks = self.checks_on(&pr.head_sha, pr, pr.polls_on_head > self.ci.polls);
        checks.extend(self.code_scanning.map(|_| Check {
            name: "CodeQL".into(),
            required: false,
            conclusion: self.is_scanned(pr).then_some(Conclusion::Success),
            run_id: None,
        }));
        checks
    }

    fn is_scanned(&self, pr: &FakePr) -> bool {
        self.code_scanning
            .is_none_or(|polls| pr.polls_on_head > polls)
    }

    /// What GitHub says of a merge of the head. Seen on 2026-12-23: `UNSTABLE`
    /// while only the scan runs, and `BLOCKED` on a head that a rule holds.
    fn merge_state(&self, pr: &FakePr) -> MergeState {
        if pr.kept_out == KeptOut::Held || !self.required_pass(&self.checks(pr)) {
            MergeState::Blocked
        } else if self.is_scanned(pr) {
            MergeState::Clean
        } else {
            MergeState::Unstable
        }
    }

    /// The checks on commit `sha` of the PR, where CI has concluded if `done`.
    fn checks_on(&self, sha: &str, pr: &FakePr, done: bool) -> Vec<Check> {
        let required = self.required();
        let mut newest: BTreeMap<String, &FakeStatus> = BTreeMap::new();
        for status in self.statuses.get(sha).into_iter().flatten() {
            newest.insert(status.context.to_ascii_lowercase(), status);
        }
        let statuses = newest.into_values().map(|status| Check {
            name: status.context.clone(),
            required: required.contains(&status.context),
            conclusion: conclusion(&status.state.to_ascii_uppercase()),
            run_id: None,
        });
        self.ci
            .checks
            .iter()
            .zip(&pr.run_ids)
            .map(|((name, conclusion), run_id)| Check {
                name: name.clone(),
                required: required.contains(name),
                conclusion: done.then_some(*conclusion),
                run_id: Some(*run_id),
            })
            .chain(statuses)
            .collect()
    }

    /// Whether each required name is in `checks` and passes. When a check and
    /// a status have the same name, GitHub asks for both.
    fn required_pass(&self, checks: &[Check]) -> bool {
        self.required().iter().all(|name| {
            let mut named = checks.iter().filter(|c| c.name == *name).peekable();
            named.peek().is_some() && named.all(|c| c.conclusion.is_some_and(Conclusion::passes))
        })
    }

    /// The commit of the queue entry of the PR at `index`, made if it has none
    /// and the queue names commits.
    fn queue_commit(&mut self, index: usize) -> Option<String> {
        let pr = self.prs.get_mut(index)?;
        if pr.queue_commit.is_none() && self.queue != FakeQueue::NamesNoCommit {
            self.queue_builds += 1;
            pr.queue_commit = Some(derived_sha(&format!(
                "queue {} {} {}",
                self.queue_builds, pr.number, pr.head_sha
            )));
        }
        pr.queue_commit.clone()
    }

    /// One step of CI and the queue for every open PR.
    fn step(&mut self) {
        for index in 0..self.prs.len() {
            self.step_pr(index);
        }
    }

    /// One step of CI and the queue for the PR at `index`, or nothing when it
    /// is not open.
    fn step_pr(&mut self, index: usize) -> Option<()> {
        let merge_queue = self.ruleset.as_ref().is_some_and(|r| r.merge_queue);
        let check_count = self.ci.checks.len();
        let pr = self
            .prs
            .get_mut(index)
            .filter(|pr| pr.state == PrState::Open)?;
        if pr.run_ids.len() < check_count {
            let start = self.next_run + 1;
            self.next_run += check_count as u64;
            pr.run_ids = (start..=self.next_run).collect();
        }
        if pr.queued {
            let commit = self.queue_commit(index)?;
            let checks = self.checks_on(&commit, self.prs.get(index)?, true);
            let failed = |c: &Check| c.required && c.conclusion.is_some_and(|c| !c.passes());
            if self.queue == FakeQueue::Holds {
                return Some(());
            }
            if self.required_pass(&checks) {
                self.merge_now(index);
            } else if checks.iter().any(failed) {
                // GitHub's documentation does not say that auto-merge goes
                // off with the entry. If it stayed on here, the PR would be
                // queued again at once.
                let fails = |c: &Check| c.conclusion.is_some_and(|c| !c.passes());
                let pr = self.prs.get_mut(index)?;
                pr.leave_queue("failed_checks");
                pr.failed_in_queue = checks.into_iter().filter(fails).collect();
                pr.auto_merge = false;
            }
            return Some(());
        }
        let pr = self.prs.get(index)?;
        let looks = pr.auto_merge && merge_queue && self.required_pass(&self.checks(pr));
        let is_scanned = self.is_scanned(pr);
        let first = self.required().into_iter().next();
        let pr = self.prs.get_mut(index)?;
        pr.polls_on_head += 1;
        if looks && !is_scanned && pr.kept_out == KeptOut::No {
            pr.kept_out = KeptOut::PassedOver;
        }
        if looks && pr.kept_out == KeptOut::No {
            pr.queued = true;
            if self.queue == FakeQueue::FailsAtOnce {
                pr.leave_queue("failed_checks");
                let failed = first.map(|name| Check {
                    name,
                    required: true,
                    conclusion: Some(Conclusion::Failure),
                    run_id: None,
                });
                pr.failed_in_queue.extend(failed);
                pr.auto_merge = false;
                return Some(());
            }
            self.queue_commit(index);
        }
        Some(())
    }

    /// Merges the PR at `index`, or nothing when there is none.
    fn merge_now(&mut self, index: usize) -> Option<String> {
        let pr = self.prs.get_mut(index)?;
        let merge = derived_sha(&format!("merge {} {}", pr.number, pr.head_sha));
        pr.state = PrState::Merged;
        // GitHub can show auto-merge on for good after a merge past the queue
        // (seen on rust-lang/cargo #17925).
        if pr.queued {
            pr.auto_merge = false;
        }
        pr.leave_queue("merged");
        pr.merge_commit = Some(merge.clone());
        let (base, head, number) = (pr.base.clone(), pr.head.clone(), pr.number);
        self.branches.insert(base.clone(), merge.clone());
        if self.delete_branch_on_merge {
            self.branches.remove(&head);
        }
        self.merged.push(number);
        for (name, conclusion) in self.ci.checks.clone() {
            self.next_run += 1;
            self.branch_runs.push(BranchRunObserved {
                // Stored under the repo's key; `observe` fills it in.
                repo: RepoName(String::new()),
                branch: base.clone(),
                head_sha: merge.clone(),
                workflow: name,
                conclusion,
                run_id: self.next_run,
            });
        }
        Some(merge)
    }

    /// The PR, or why GitHub cannot read it.
    fn read(&self, number: u64) -> std::result::Result<&FakePr, String> {
        let pr = self
            .prs
            .iter()
            .find(|pr| pr.number == number)
            .ok_or_else(|| {
                format!("Could not resolve to a PullRequest with the number of {number}.")
            })?;
        pr.unreadable.clone().map_or(Ok(pr), Err)
    }

    fn observed(&self, repo: &RepoName, pr: &FakePr) -> PrObserved {
        let checks = self.checks(pr);
        let mut changed_files = pr.changed_files.clone();
        if let Some(paths) = &mut changed_files {
            paths.sort();
        }
        PrObserved {
            repo: repo.clone(),
            pr: pr.number,
            head_sha: pr.head_sha.clone(),
            base: pr.base.clone(),
            state: pr.state,
            draft: pr.draft,
            mergeable: Mergeable::Mergeable,
            merge_state: self.merge_state(pr),
            checks,
            auto_merge: pr.auto_merge,
            queue_entry: pr.queued.then(|| QueueEntry {
                state: "QUEUED".into(),
                enqueued_at: Some(pr.enqueued_at()),
                commit_sha: pr.queue_commit.clone(),
            }),
            last_removal: pr.last_removal(),
            merge_commit_sha: pr.merge_commit.clone(),
            changed_files,
            observed_at: Timestamp(0),
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the fake answers from memory; async keeps each call lazy until awaited, as the real client's are"
)]
impl GitHub for FileFake {
    async fn find_open_pr(
        &self,
        repo: &RepoName,
        head: &str,
        base: &str,
        linked: &[u64],
    ) -> Result<Option<PrHandle>> {
        self.call(|world| {
            Ok(repo_mut(world, repo)?
                .prs
                .iter()
                .filter(|pr| pr.head == head && pr.state == PrState::Open)
                .find(|pr| pr.base == base || linked.contains(&pr.number))
                .map(|pr| PrHandle {
                    number: pr.number,
                    head_sha: pr.head_sha.clone(),
                }))
        })
    }

    /// The fake knows no ancestry: a head that is not the base's counts as
    /// commits that the base lacks.
    async fn branch_head(
        &self,
        repo: &RepoName,
        branch: &str,
        base: &str,
    ) -> Result<Option<BranchHead>> {
        self.call(|world| {
            let repo = repo_mut(world, repo)?;
            let merged = |sha: &String| {
                let mut prs = repo.prs.iter();
                prs.any(|pr| pr.state == PrState::Merged && pr.head_sha == *sha && pr.base == base)
            };
            Ok(repo.branches.get(branch).map(|sha| BranchHead {
                sha: sha.clone(),
                unmerged: repo.branches.get(base) != Some(sha) && !merged(sha),
            }))
        })
    }

    /// The fake knows no ancestry: a branch has its head, and the merge commit
    /// of each pull request that merged into it.
    async fn has_commit(&self, repo: &RepoName, base: &str, sha: &str) -> Result<bool> {
        self.call(|world| {
            let repo = repo_mut(world, repo)?;
            let merged = repo.prs.iter().filter(|pr| pr.base == base);
            let mut commits = merged.filter_map(|pr| pr.merge_commit.as_deref());
            let is_head = repo.branches.get(base).is_some_and(|head| head == sha);
            Ok(is_head || commits.any(|commit| commit == sha))
        })
    }

    async fn create_pr(&self, new: &NewPr) -> Result<PrHandle> {
        self.call(|world| {
            let repo = repo_mut(world, &new.repo)?;
            let head_sha = repo
                .branches
                .get(&new.head)
                .cloned()
                .ok_or_else(|| not_found(format!("branch {}", new.head)))?;
            if repo
                .prs
                .iter()
                .any(|pr| pr.head == new.head && pr.base == new.base && pr.state == PrState::Open)
            {
                return Err(GitHubError::Api {
                    status: 422,
                    message: format!("a pull request already exists for {}", new.head),
                });
            }
            let number = repo.prs.len() as u64 + 1;
            repo.prs.push(FakePr {
                number,
                head: new.head.clone(),
                head_sha: head_sha.clone(),
                base: new.base.clone(),
                title: new.title.clone(),
                body: new.body.clone(),
                state: PrState::Open,
                draft: false,
                auto_merge: false,
                queued: false,
                merge_commit: None,
                polls_on_head: 0,
                run_ids: Vec::new(),
                unreadable: None,
                changed_files: Some(Vec::new()),
                queue_commit: None,
                kept_out: KeptOut::No,
                removals: Vec::new(),
                failed_in_queue: Vec::new(),
                reopened_at: None,
            });
            Ok(PrHandle { number, head_sha })
        })
    }

    async fn update_pr(
        &self,
        repo: &RepoName,
        number: u64,
        title: &str,
        body: &str,
    ) -> Result<PrHandle> {
        self.call(|world| {
            let pr = pr_mut(repo_mut(world, repo)?, number)?;
            title.clone_into(&mut pr.title);
            body.clone_into(&mut pr.body);
            Ok(PrHandle {
                number,
                head_sha: pr.head_sha.clone(),
            })
        })
    }

    async fn observe(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> Result<RepoSnapshot> {
        self.call(|world| {
            let fake = repo_mut(world, repo)?;
            fake.step();
            let seen = |pr: &&FakePr| {
                (pr.state == PrState::Open && is_factory_branch(&pr.head))
                    || tracked.contains(&pr.number)
            };
            let prs: Vec<PrObserved> = fake
                .prs
                .iter()
                .filter(seen)
                .filter(|pr| pr.unreadable.is_none())
                .map(|pr| fake.observed(repo, pr))
                .collect();
            // A tracked PR is read or reported, a number with no PR too.
            let unreadable = tracked
                .iter()
                .filter_map(|number| {
                    Some(PrUnreadable {
                        repo: repo.clone(),
                        pr: *number,
                        reason: fake.read(*number).err()?,
                    })
                })
                .collect();
            let head = fake.branches.get(integration_branch);
            let mut newest: BTreeMap<&str, &BranchRunObserved> = BTreeMap::new();
            for run in fake
                .branch_runs
                .iter()
                .filter(|r| r.branch == integration_branch && Some(&r.head_sha) == head)
            {
                newest.insert(&run.workflow, run);
            }
            let branch_runs = newest
                .into_values()
                .map(|run| BranchRunObserved {
                    repo: repo.clone(),
                    ..run.clone()
                })
                .collect();
            let unlisted = prs
                .iter()
                .filter(|seen| seen.changed_files.is_none())
                .map(|seen| (seen.pr, "the fake has no list".to_owned()))
                .collect();
            Ok(RepoSnapshot {
                prs,
                unreadable,
                unlisted,
                branch_runs,
                required_checks: fake.required(),
                rate_remaining: 5_000,
            })
        })
    }

    async fn arm_state(&self, pr: &PrRef) -> Result<ArmState> {
        self.call(|world| {
            let fake = repo_mut(world, &pr.repo)?;
            fake.step();
            let read = fake
                .read(pr.number)
                .map_err(|reason| GitHubError::PrUnreadable {
                    pr: pr.number,
                    reason,
                })?;
            Ok(ArmState {
                head_sha: read.head_sha.clone(),
                auto_merge: read.auto_merge,
                queued: read.queued,
                merge_commit: read.merge_commit.clone(),
                closed: read.state == PrState::Closed,
                reopened_at: read.reopened_at.clone(),
            })
        })
    }

    async fn enable_auto_merge(&self, pr: &PrRef, expected_head: &str) -> Result<()> {
        self.call(|world| {
            let fake = pr_mut(repo_mut(world, &pr.repo)?, pr.number)?;
            if fake.state != PrState::Open || fake.head_sha != expected_head {
                return Err(GitHubError::Api {
                    status: 422,
                    message: format!("head is {}, expected {expected_head}", fake.head_sha),
                });
            }
            fake.auto_merge = true;
            if fake.kept_out == KeptOut::PassedOver {
                fake.kept_out = KeptOut::No;
            }
            Ok(())
        })
    }

    /// A merged PR is refused. What GitHub does there is not tested, and this
    /// is the harder case for the caller.
    async fn disable_auto_merge(&self, pr: &PrRef) -> Result<()> {
        self.call(|world| {
            let fake = pr_mut(repo_mut(world, &pr.repo)?, pr.number)?;
            if fake.state == PrState::Merged {
                return Err(GitHubError::Api {
                    status: 422,
                    message: format!("PR #{} is merged", pr.number),
                });
            }
            if !fake.auto_merge {
                return Err(GitHubError::Api {
                    status: 422,
                    message: "auto-merge is not enabled".into(),
                });
            }
            fake.auto_merge = false;
            Ok(())
        })
    }

    /// A PR that is not in the queue is refused. GitHub's documentation does
    /// not say what it does, and this is the harder case for the caller.
    async fn dequeue(&self, pr: &PrRef) -> Result<()> {
        self.call(|world| {
            let fake = pr_mut(repo_mut(world, &pr.repo)?, pr.number)?;
            if !fake.queued {
                return Err(GitHubError::Api {
                    status: 422,
                    message: format!("PR #{} is not in the merge queue", pr.number),
                });
            }
            // A person's removal is `manual`. Nobody saw the word for an App's.
            fake.leave_queue("manual");
            Ok(())
        })
    }

    async fn merge(&self, pr: &PrRef, sha: &str) -> Result<String> {
        self.call(|world| {
            let fake = repo_mut(world, &pr.repo)?;
            let missing = || not_found(format!("PR #{}", pr.number));
            let (index, found) = fake
                .prs
                .iter()
                .enumerate()
                .find(|(_, p)| p.number == pr.number)
                .ok_or_else(missing)?;
            if found.head_sha != sha || found.state != PrState::Open {
                return Err(GitHubError::Api {
                    status: 409,
                    message: "head moved or PR not open".into(),
                });
            }
            fake.merge_now(index).ok_or_else(missing)
        })
    }

    async fn review_status(&self, repo: &RepoName, sha: &str) -> Result<Option<SeenStatus>> {
        check_commit(sha)?;
        self.call(|world| {
            let statuses = repo_mut(world, repo)?.statuses.get(sha);
            Ok(statuses
                .into_iter()
                .flatten()
                .rfind(|status| is_review(&status.context))
                .map(|status| {
                    SeenStatus::new(
                        &status.context,
                        &status.state,
                        status.description.as_deref(),
                    )
                }))
        })
    }

    /// A commit that the repo does not know is refused. That GitHub does so,
    /// and with this status, is expected and not verified.
    async fn post_status(
        &self,
        repo: &RepoName,
        sha: &str,
        state: StatusState,
        description: &str,
    ) -> Result<()> {
        check_status(sha, description)?;
        self.call(|world| {
            let fake = repo_mut(world, repo)?;
            if !fake.commits.contains(sha) {
                return Err(GitHubError::Api {
                    status: 422,
                    message: format!("no commit {sha}"),
                });
            }
            fake.statuses
                .entry(sha.to_owned())
                .or_default()
                .push(FakeStatus {
                    context: REVIEW.into(),
                    state: match state {
                        StatusState::Success => "success".into(),
                        StatusState::Failure => "failure".into(),
                    },
                    description: Some(description.to_owned()),
                });
            Ok(())
        })
    }

    /// Only the state changes. Auto-merge and a queue entry stay as they
    /// are, so a caller that left them on shows in a test: GitHub's
    /// documentation does not say what it does with them.
    async fn close_pr(&self, pr: &PrRef) -> Result<ClosedPr> {
        self.call(|world| {
            let fake = pr_mut(repo_mut(world, &pr.repo)?, pr.number)?;
            if fake.state == PrState::Open {
                fake.state = PrState::Closed;
            }
            Ok(ClosedPr {
                head_sha: fake.head_sha.clone(),
                merge_commit: fake.merge_commit.clone(),
            })
        })
    }

    async fn apply_settings(
        &self,
        repo: &RepoName,
        _integration_branch: &str,
        required_checks: &[String],
    ) -> Result<AppliedSettings> {
        self.call(|world| {
            let fake = world.repos.entry(repo.clone()).or_default();
            let ruleset = fake.ruleset.get_or_insert_with(|| FakeRuleset {
                required_checks: Vec::new(),
                merge_queue: true,
            });
            ruleset.merge_queue = true;
            for check in required_checks {
                if !ruleset.required_checks.iter().any(|c| c == check) {
                    ruleset.required_checks.push(check.to_owned());
                }
            }
            let required_checks = ruleset.required_checks.clone();
            fake.delete_branch_on_merge = true;
            Ok(AppliedSettings {
                ruleset: RULESET.into(),
                required_checks,
                auto_delete_branches: true,
                merge_queue: true,
            })
        })
    }

    async fn mint_token(&self, _repo: &RepoName, permissions: &[String]) -> Result<MintedToken> {
        self.call(|world| {
            world.next_token += 1;
            let token = Secret::new(format!("fake-token-{}", world.next_token));
            world
                .tokens
                .insert(token.fingerprint(), token.expose().to_owned());
            Ok(MintedToken {
                token,
                permissions: permissions.to_vec(),
                expires_at: None,
            })
        })
    }

    async fn revoke_token(&self, fingerprint: &str) -> Result<RevokeOutcome> {
        self.call(|world| {
            if !world.tokens.contains_key(fingerprint) {
                return Ok(RevokeOutcome::Failed);
            }
            if !world.revoked.iter().any(|f| f == fingerprint) {
                world.revoked.push(fingerprint.to_owned());
            }
            Ok(RevokeOutcome::Revoked)
        })
    }

    fn token(&self, fingerprint: &str) -> Option<Secret> {
        self.with_world(|world| world.tokens.get(fingerprint).cloned())
            .ok()
            .flatten()
            .map(Secret::new)
    }
}
