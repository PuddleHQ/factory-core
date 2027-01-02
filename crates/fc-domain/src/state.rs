//! The folded state: what every event so far adds up to. It is plain data.
//! `apply` (in `apply.rs`) is the only writer, and the rules read it.

use crate::binding::{Binding, BindingKind, UsageHold, Waiter};
use crate::brief::{Brief, LastFailure};
use crate::decision::{Decision, Flag};
use crate::goal::{Goal, Milestone};
use crate::ids::{
    AttemptRef, DecisionId, GoalId, HostId, ItemId, JobId, JudgmentId, PoolId, PrRef, RepoName,
    RuntimeName, Size, Span, SurgeryId, Tags, TaskId, Timestamp,
};
use crate::knobs;
use crate::landing::REVIEW;
use crate::model::{
    Alert, AttemptReason, BlockedReason, BranchAttestation, Cause, Check, Checkout, CleanupOf,
    Conclusion, CoreConfig, Effect, EvidenceFrom, Exit, FinishedAttempt, FixOf, Footprint,
    HostLoad, HostProperties, HostState, JobKind, JobState, KeptPath, KillReason, LandingState,
    LastRemoval, LimitSource, Limits, MergeState, PoolState, PrecheckRule, Priority,
    ProbeDownReason, Protocol, QueueEntry, RejectReason, ReleaseCause, Resources, ReviewSubject,
    RevokeOutcome, RulingRef, RunningAttempt, RuntimeInfo, SampleSource, StatusState, StopScope,
    TaskClass, TaskKind, TaskSource, TaskState, Taskless, Tier, Totals, Until, UsageWindow,
};
use crate::pace::PacedStart;
use crate::payload::{
    InputRefused, JudgmentRecorded, LanderDisarm, PrClose, PrHeadAttested, PrObserved, ReviewStatus,
};
use crate::rules::reviews;
use crate::surgery::{CrashLoop, Surgery};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The version of the folded state's shape. A stored projection of another
/// version is rebuilt from the events (J88 step 1). Bump it with any change
/// to `State` or to what `apply` does. A change that shows only after an event
/// that no log holds yet needs none, since no stored state has it.
pub const STATE_VERSION: u32 = 69;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The sequence number of the last event applied.
    pub last_seq: u64,
    /// The latest `tick.clock`: the only clock the rules read.
    pub now: Timestamp,
    pub tick_no: u64,
    pub boot: Option<Boot>,
    /// The boots of the last `BOOTS_SHOWN`, oldest first, at most `BOOTS_KEPT`.
    pub boots: Vec<Boot>,
    /// How many times the core booted; a host session belongs to one boot.
    pub boot_count: u64,
    pub config: CoreConfig,
    pub next_task_no: u64,
    pub repos: BTreeMap<RepoName, Repo>,
    pub hosts: BTreeMap<HostId, Host>,
    pub pools: BTreeMap<PoolId, Pool>,
    /// In the order in which they are worked on, for ever: those that are
    /// `done`, the current one, those that wait (flow 11 §8.1).
    pub milestones: Vec<Milestone>,
    /// Every goal, for ever.
    pub goals: BTreeMap<GoalId, Goal>,
    pub tasks: BTreeMap<TaskId, Task>,
    pub jobs: BTreeMap<JobId, Job>,
    /// Every judgment of the factory, for ever (flow 2 §1.4).
    pub judgments: BTreeMap<JudgmentId, JudgmentRecorded>,
    /// The first flag of each judgment that a person called wrong (F2-J33).
    pub judgment_flags: BTreeMap<JudgmentId, Flag>,
    /// Every decision, for ever. The ids are in string order: `D-10` comes
    /// before `D-2`.
    pub decisions: BTreeMap<DecisionId, Decision>,
    /// Whether the core ever made a task that undoes an option. Until then a row waits for
    /// its deps alone, and no pass looks further (flow 2 §7.2).
    pub has_undos: bool,
    pub landings: Vec<LandingRecord>,
    pub stops: Vec<Stop>,
    /// Every surgery of the factory, for ever (flow 8 §7.1).
    pub surgeries: BTreeMap<SurgeryId, Surgery>,
    /// Every crash loop of the core, for ever, by its `failed_at` (flow 8 §5).
    pub crash_loops: BTreeMap<Timestamp, CrashLoop>,
    pub alerts: Vec<Alert>,
    /// Attempts a host reported that it may not run (refusal 2), each until
    /// the daemon answers its `Kill` (F5-J47).
    pub strays: Vec<Stray>,
    /// The last `input.refused`. Its alert is raised once (J124).
    pub refused_input: Option<InputRefused>,
    /// Refused `brief_update` calls waiting for `brief.update_refused`.
    pub brief_refusals: Vec<BriefRefusal>,
    /// Each owed effect on GitHub whose last try failed (F6-J36).
    pub failing_effects: Vec<FailingEffect>,
    /// What the runs of each task class measured.
    pub class_stats: Vec<ClassStats>,
    /// Why the last pass stopped launching.
    pub fill: Fill,
    /// When the last attempt that was live ended. The first boot counts as
    /// one. `None` before it.
    pub last_run_end: Option<Timestamp>,
    /// Until when the factory last went on by itself while nothing ran
    /// (F4-J57).
    pub went_on_until: Timestamp,
}

/// What the last `queue.held` of a wait recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub binding: Binding,
    /// When this reason began to hold it. Another number of the same reason
    /// does not move it (F4-J34).
    pub since: Timestamp,
    /// When the wait first lacked room on a host. It goes on while no host has
    /// a free slot (F4-J38) and while a file or the area is taken (F4-J51),
    /// and ends when another gate or a filter binds.
    pub no_room_since: Option<Timestamp>,
}

impl Hold {
    /// Whether room on a host is what lacks now.
    pub(crate) fn lacks_room(&self) -> bool {
        self.binding.kind() == BindingKind::Reservation
    }
}

/// What the last `fill.stopped` recorded. A core that never recorded one had
/// nothing to launch, which is the default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fill {
    /// The gate that holds most of the candidates. `None` when nothing is a
    /// candidate: a shortage of work.
    pub binding: Option<Binding>,
}

/// What the last runs of one task class measured, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassStats {
    pub class: TaskClass,
    /// What admission sizes the class by (§1.3), at most `CLASS_PEAKS_KEPT`. A
    /// reservation released with no resource sample adds none.
    pub peaks: Vec<Size>,
    /// How long the job of each applied result ran, with the runs that ended
    /// in a checkpoint (F4-J25), at most `CLASS_RUNS_KEPT`. It says whether the
    /// class is small work (flow 4 §3).
    pub runs: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Boot {
    pub core_version: String,
    pub boot_id: String,
    pub at: Timestamp,
    pub rules_version: u32,
    /// How long the core had recorded nothing. `None` for the first boot of the log.
    pub down_for: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    pub repo: RepoName,
    pub integration_branch: String,
    pub installation_id: Option<u64>,
    pub spec_paths: Vec<String>,
    pub own: bool,
    /// `None` until the repo settings were applied and read back.
    pub settings: Option<RepoSettings>,
    /// The newest completed run per required workflow on the integration branch.
    pub branch_runs: BTreeMap<String, BranchRun>,
    pub last_poll: Option<Poll>,
    pub rate_limited_until: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSettings {
    pub ruleset: String,
    /// The checks that the core holds for required: those of the last read of
    /// the rules in force, and the `lapsed` ones.
    pub required_checks: Vec<String>,
    /// The checks of `required_checks` that the last read did not name. The
    /// core does not believe a poll that they are gone (F6-J65).
    pub lapsed: Vec<String>,
    pub auto_delete_branches: bool,
    pub merge_queue: bool,
}

impl RepoSettings {
    /// The required checks that the last read of the rules in force named.
    pub fn in_force(&self) -> impl Iterator<Item = &String> {
        let lapsed = |check: &&String| self.lapsed.contains(check);
        self.required_checks
            .iter()
            .filter(move |check| !lapsed(check))
    }

    /// Whether `seen`, a read of the rules in force, is the first to ask for
    /// `review`. Only then does a change of the rules take an arm back.
    #[must_use]
    pub fn gains_review(&self, seen: &[String]) -> bool {
        let asks = |checks: &[String]| checks.iter().any(|check| check == REVIEW);
        asks(seen) && !asks(&self.required_checks)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRun {
    pub head_sha: String,
    pub conclusion: Conclusion,
    pub run_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub polled_at: Timestamp,
    pub rate_remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub host_id: HostId,
    pub name: String,
    pub enrolled_tags: Tags,
    pub token_hash: String,
    pub usage_probe_pool: Option<PoolId>,
    /// The operator's values from `core host add`; they outrank the daemon's.
    pub enrolled: HostProperties,
    pub state: HostState,
    pub session_epoch: u64,
    /// The core boot in which the session was opened; 0 before the first.
    pub session_boot: u64,
    pub registration: Option<Registration>,
    /// The running attempts of a `Register` the core has not answered yet.
    pub pending_register: Option<Vec<RunningAttempt>>,
    /// The attempts the latest `Register` reported ended, each with the
    /// place of its terminal message in the daemon's spool (J106).
    pub finished: Vec<FinishedAttempt>,
    /// Per daemon boot, the highest spool seq a `host.spool_acked` named.
    pub spool_acked: BTreeMap<String, u64>,
    pub last_seen: Option<Timestamp>,
    /// When the current session opened; an `Assign` travels on it.
    pub session_opened_at: Option<Timestamp>,
    /// Since when the host is `online` without a break. A new session of a
    /// host that stayed online does not move it.
    pub online_since: Option<Timestamp>,
    pub last_cmd_acked: u64,
    pub load: Option<HostLoad>,
    /// Its last registrations in this core boot, oldest first, of which none
    /// had a heartbeat after it: at most `RECONNECTS_ALERT` (F5-J91).
    pub unproven: Vec<Registered>,
}

/// One `host.registered`: when it came, and from which daemon boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registered {
    pub at: Timestamp,
    pub boot_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub boot_id: String,
    pub daemon_version: String,
    pub protocol: Protocol,
    pub tags: Tags,
    pub resources: Resources,
    pub properties: HostProperties,
    pub runtimes: Vec<RuntimeInfo>,
}

impl Registration {
    /// Whether the daemon can place what a run works on.
    #[must_use]
    pub fn places(&self, checkout: Checkout) -> bool {
        self.protocol.minor >= checkout.daemon_minor()
    }
}

/// Where the core stands on an attempt its host reported finished (J106).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishedClaim {
    /// The spool is not acked up to the terminal message: it is still to come.
    Awaited,
    /// The spool is acked past the seq the daemon named.
    Overdue,
}

impl Host {
    /// Whether a person took the host out. Nothing brings it back.
    #[must_use]
    pub fn is_revoked(&self) -> bool {
        self.state == HostState::Revoked
    }

    /// `None` when the latest `Register` did not report `at` finished.
    #[must_use]
    pub fn finished_claim(&self, at: AttemptRef) -> Option<FinishedClaim> {
        let claim = self.finished.iter().find(|claim| claim.at == at)?;
        let acked = self.spool_acked.get(&claim.boot_id).copied().unwrap_or(0);
        Some(if claim.seq > acked {
            FinishedClaim::Awaited
        } else {
            FinishedClaim::Overdue
        })
    }

    #[must_use]
    pub fn load_ceiling_pct(&self) -> u32 {
        let registered = self
            .registration
            .as_ref()
            .and_then(|r| r.properties.load_ceiling_pct);
        self.enrolled.load_ceiling_pct.or(registered).unwrap_or(100)
    }

    #[must_use]
    pub fn max_jobs(&self) -> Option<u32> {
        let registered = self
            .registration
            .as_ref()
            .and_then(|r| r.properties.max_jobs);
        self.enrolled.max_jobs.or(registered)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    pub last_sample: Option<Sample>,
    /// A limit in force: the pool is in `stop` until `reset_at`.
    pub limit: Option<LimitHit>,
    pub probe: ProbeHealth,
    /// The starts of work that is not P0, oldest first, which slow mode counts
    /// (F4-J10). One that the daemon rejected is out (F4-J31), and the next
    /// start drops those that are older than `PACE_SLOW_SPAN`.
    pub paced_starts: Vec<PacedStart>,
}

/// The newest sample of a pool, by `sampled_at`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub five_h: UsageWindow,
    pub seven_d: UsageWindow,
    /// The daemon's time for the sample, or the `tick.clock` it was recorded
    /// at when the daemon's time is later. Freshness counts from it.
    pub sampled_at: Timestamp,
    pub source: SampleSource,
    /// The sequence number of its `usage.sampled`, to order it against a death.
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitHit {
    pub reset_at: Timestamp,
    pub source: LimitSource,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProbeHealth {
    #[default]
    Unreported,
    Down {
        reason: ProbeDownReason,
        detail: String,
    },
    Restarted {
        detail: String,
    },
}

impl Pool {
    /// §1.14, in its order: `stop`, then `stale`, then `judge`, then `ok`.
    #[must_use]
    pub fn state(&self, now: Timestamp) -> PoolState {
        if self.stops(now).next().is_some() {
            return PoolState::Stop;
        }
        match &self.last_sample {
            Some(sample) if now - sample.sampled_at >= knobs::USAGE_FRESH => PoolState::Stale,
            Some(sample)
                if sample.five_h.used >= knobs::USAGE_JUDGE && !sample.five_h.has_reset(now) =>
            {
                PoolState::Judge
            }
            Some(_) => PoolState::Ok,
            None => PoolState::Stale,
        }
    }

    /// The reset time of everything that stops the pool now: a limit hit, and
    /// each window at `USAGE_STOP`. An item is `None` when no reset is known.
    fn stops(&self, now: Timestamp) -> impl Iterator<Item = Option<Timestamp>> {
        let limit = self.limit.iter().map(|limit| Some(limit.reset_at));
        let windows = self
            .last_sample
            .iter()
            .flat_map(|sample| [sample.five_h, sample.seven_d])
            .filter(|window| window.used >= knobs::USAGE_STOP)
            .map(|window| window.resets_at);
        let resets = limit.chain(windows);
        resets.filter(move |reset| reset.is_none_or(|at| now < at))
    }

    /// Why the pool admits no job of any priority, P0 included. It is stopped
    /// until the last of its resets.
    #[must_use]
    pub fn hold(&self, now: Timestamp) -> Option<UsageHold> {
        match self.state(now) {
            PoolState::Stop => {
                let resets: Option<Vec<Timestamp>> = self.stops(now).collect();
                Some(UsageHold::Stop {
                    reset_at: resets.and_then(|resets| resets.into_iter().max()),
                })
            }
            PoolState::Stale => Some(UsageHold::Stale),
            PoolState::Judge | PoolState::Ok => None,
        }
    }

    /// Why the pool admits no job of the tier `frontier`, while it admits others:
    /// until its 5 h window resets (F4-J29).
    #[must_use]
    pub fn judge_hold(&self, now: Timestamp) -> Option<UsageHold> {
        let sample = self.last_sample.as_ref()?;
        (self.state(now) == PoolState::Judge).then_some(UsageHold::Judge {
            reset_at: sample.five_h.resets_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub title: String,
    pub text: String,
    pub kind: TaskKind,
    pub goal: Option<GoalId>,
    pub priority: Priority,
    pub footprint: Footprint,
    pub required_tags: Tags,
    /// The tasks that the row waits for, with one edge to each (F4-J23).
    pub deps: BTreeMap<TaskId, Until>,
    pub needs: Vec<DecisionId>,
    pub source: TaskSource,
    /// What showed the fault of the row again after it was created.
    pub evidence: Vec<EvidenceFrom>,
    /// On a fix row only: what it repairs.
    pub fix_of: Option<FixOf>,
    /// The row that ran with a replaced ruling and whose work this one does once more
    /// (flow 2 §7.1).
    pub copy_of: Option<TaskId>,
    /// The rulings that the row exists for (F2-J16).
    pub rulings: Vec<RulingRef>,
    /// The items of `goal` that it builds.
    pub covers: Vec<ItemId>,
    /// The goal that closed with the fault which it repairs (F11-J19).
    pub fault_of: Option<GoalId>,
    /// The rulings that a launch of the row followed: the one in force of each
    /// decision that it needed then (F2-J17).
    pub ran_with: Vec<RulingRef>,
    pub state: TaskState,
    /// J101: the task's newest job. "The task's current attempt" is this
    /// job's newest attempt.
    pub current_job: Option<JobId>,
    pub jobs: Vec<JobId>,
    /// The structured PR column (Q2). Only `task.pr_linked` adds to it.
    pub prs: Vec<PrRef>,
    /// A `pr.open_requested` with no `task.pr_linked` or `pr.updated` yet. A
    /// row that ended keeps it when the core only found a PR (F6-J140).
    pub pr_intent: Option<PrIntent>,
    /// An `unstick` whose job is not placed yet (J98).
    pub unstick: Option<Unstick>,
    /// The reason of the `unstick` that started the task's current job. Each
    /// prompt of the job has it.
    pub unstuck_for: Option<String>,
    /// The reason of the `core task drop` that ends the row. A person wrote
    /// it, and no prompt has it.
    pub drop: Option<String>,
    /// How many deaths in a row took a timed backoff; indexes the schedule.
    pub backoff_step: u32,
    /// Infrastructure requeues in a row (G12).
    pub infra_streak: u32,
    pub brief: Brief,
    pub cleanups: Vec<Cleanup>,
    /// The sequence number of the row's `task.created`: its age in the
    /// launch queue (flow 4 §3).
    pub created_seq: u64,
    /// What the last `queue.held` recorded for the wait that still lasts: of
    /// the row in the launch queue, or of its `unstick`. Never of both, since
    /// a `queued` row has its `unstick` cancelled.
    pub held: Option<Hold>,
}

/// What a person asked with `core task unstick`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unstick {
    pub reason: String,
    /// `None` on a request from before surgeries.
    pub surgery_id: Option<SurgeryId>,
}

impl Task {
    pub(crate) fn is_p0(&self) -> bool {
        self.priority == Priority::P0
    }

    /// F5-J16: one branch per task, whichever job writes it. A fix row writes
    /// the branch of the task whose pull request it repairs.
    #[must_use]
    pub fn branch(&self) -> String {
        let owner = self.fix_of.as_ref().map_or(self.task_id, |fix| fix.task_id);
        format!("task/{owner}")
    }

    /// Why a command cannot take the row `owner` while this one, its writer,
    /// has a live attempt.
    pub(crate) fn is_at_work_on(&self, owner: TaskId) -> String {
        let writer = self.task_id;
        if writer == owner {
            format!("{owner} has a live attempt")
        } else {
            format!("{writer} repairs the pull request of {owner} and has a live attempt")
        }
    }

    /// The intent of the PR that the core has yet to open. A row that ended
    /// gets none: only the call that was under way can still make one
    /// (F6-J140).
    pub(crate) fn pr_to_open(&self) -> Option<&PrIntent> {
        let intent = self.pr_intent.as_ref()?;
        (intent.number.is_none() && !self.state.is_terminal()).then_some(intent)
    }

    #[must_use]
    pub fn class(&self) -> TaskClass {
        TaskClass {
            kind: self.kind.into(),
            area: self.footprint.area.clone(),
            tags: self.required_tags.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrIntent {
    pub at: AttemptRef,
    pub repo: RepoName,
    pub branch: String,
    pub head_sha: String,
    /// The PR number once GitHub's answer is read back.
    pub number: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cleanup {
    pub host_id: HostId,
    pub paths: Vec<String>,
    /// Whether the newest request still waits for the daemon's `CleanupDone`.
    pub owed: bool,
    /// What the daemon's last answer kept.
    pub kept: Vec<KeptPath>,
    /// The boot of the daemon that gave the last answer.
    pub answered_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub job_id: JobId,
    pub owner: Owner,
    pub tier: Tier,
    pub limits: Limits,
    pub schema: String,
    pub state: JobState,
    pub counted_deaths: u32,
    /// Attempt `n` is at index `n - 1`; the last is the current attempt.
    pub attempts: Vec<Attempt>,
    /// When its `job.finished` came. `None` while it is active.
    pub finished_at: Option<Timestamp>,
}

/// Who a job works for, and so who waits in the launch queue for its
/// attempts (flow 4 §1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Owner {
    /// A task. Its row is the queue's candidate and carries the backoff.
    Task {
        kind: TaskKind,
        task_id: TaskId,
        /// Those of the job's own directories, when its kind writes no branch.
        /// The others are with the task. Not stored while there are none, as in
        /// every state from before such a kind.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cleanups: Vec<Cleanup>,
    },
    /// No task. The job is the candidate, and carries its own backoff and
    /// the cleanups of its own directories.
    Own {
        job: Taskless,
        wait: Box<Wait>,
        cleanups: Vec<Cleanup>,
    },
}

/// The backoff of a job that waits in the launch queue itself. A task's row
/// keeps the same in `queued.not_before`, `backoff_step` and `infra_streak`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    /// The job is not a candidate before this time (`next_attempt_at`).
    pub not_before: Option<Timestamp>,
    /// How many deaths took a timed backoff; indexes the schedule.
    pub backoff_step: u32,
    /// Infrastructure requeues in a row (G12).
    pub infra_streak: u32,
    /// Counted rejects since the last accept (F5-J42).
    pub rejects: u32,
    /// Why the last attempt left no valid result, for the next attempt's
    /// prompt (flow 5 §7.1, J58). A task's brief keeps the same.
    pub last_failure: Option<LastFailure>,
    /// As `Task::held`.
    pub held: Option<Hold>,
}

impl Job {
    /// The task the job links, if it links one.
    #[must_use]
    pub fn task_id(&self) -> Option<TaskId> {
        match &self.owner {
            Owner::Task { task_id, .. } => Some(*task_id),
            Owner::Own { .. } => None,
        }
    }

    /// The work and the wait of a job without a task.
    #[must_use]
    pub fn own(&self) -> Option<(&Taskless, &Wait)> {
        match &self.owner {
            Owner::Own { job, wait, .. } => Some((job, wait)),
            Owner::Task { .. } => None,
        }
    }

    #[must_use]
    pub fn kind(&self) -> JobKind {
        match &self.owner {
            Owner::Task { kind, .. } => (*kind).into(),
            Owner::Own { job, .. } => job.work.kind(),
        }
    }

    /// The attempts whose death counts toward the relaunch cap (§7.3).
    pub fn counted(&self) -> impl Iterator<Item = &Attempt> {
        let counts =
            |attempt: &&Attempt| matches!(attempt.state, AttemptState::Dead { counted: true, .. });
        self.attempts.iter().filter(counts)
    }

    /// The cleanups of the job's own directories. `None` when its runs write in the
    /// worktree of its task, which goes with the task.
    #[must_use]
    pub fn cleanups(&self) -> Option<&[Cleanup]> {
        match &self.owner {
            Owner::Own { cleanups, .. } => Some(cleanups),
            Owner::Task { cleanups, .. } => (!self.kind().writes_a_branch()).then_some(cleanups),
        }
    }

    /// How many starts its hosts missed since an attempt of the job last
    /// started (F5-J62).
    #[must_use]
    pub fn missed_starts(&self) -> u32 {
        let since_a_run = self.attempts.iter().rev().take_while(|a| a.run.is_none());
        since_a_run.map(|a| u32::from(a.missed_start())).sum()
    }

    /// Whether an attempt reached its start deadline without a token, and none
    /// after it was sent to a host (F5-J63).
    #[must_use]
    pub fn lacks_token(&self) -> bool {
        let missed = |attempt: &Attempt| {
            matches!(
                attempt.state,
                AttemptState::Dead {
                    cause: Cause::RuntimeDropped,
                    ..
                }
            )
        };
        let newest = self.attempts.iter().rev();
        newest.take_while(|a| !a.was_sent()).any(missed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum AttemptState {
    Assigned,
    Accepted,
    Running,
    /// Not a death: no cause, no count (J81).
    Rejected {
        reason: RejectReason,
    },
    Ended,
    Dead {
        cause: Cause,
        counted: bool,
    },
}

impl AttemptState {
    /// §1.3 capacity detection: `assigned`, `accepted` or `running`.
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Assigned | Self::Accepted | Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub no: u32,
    pub host_id: HostId,
    pub runtime: RuntimeName,
    pub model: String,
    /// The usage pool of the runtime, from the config in force at dispatch.
    pub pool: Option<PoolId>,
    pub reason: AttemptReason,
    pub state: AttemptState,
    pub created_at: Timestamp,
    pub reservation: Option<Reservation>,
    pub accepted_boot_id: Option<String>,
    pub accepted_at: Option<Timestamp>,
    pub run: Option<Run>,
    pub session_ref: Option<String>,
    /// The time of the last runtime event; the idle clock runs from it.
    pub last_activity: Option<Timestamp>,
    /// `tool_use_id`s with no `tool_result` yet: the idle clock is paused
    /// while any is open (J89).
    pub open_tool_calls: BTreeSet<String>,
    pub turns: u32,
    pub context_tokens: u64,
    pub total_tokens: u64,
    pub peaks: Size,
    /// The first typed limit signal of the attempt (J103).
    pub limit: Option<LimitSignal>,
    /// Whether a person asked for its kill (F8-J10).
    pub kill_asked: bool,
    pub kill_ordered: Option<KillOrder>,
    pub handover: Handover,
    /// A `Result` the core has not applied or refused yet.
    pub result: Option<ReceivedResult>,
    /// A `Death` the core has not classified yet.
    pub death_report: Option<DeathReport>,
    /// How the runtime ended, as the daemon reported it with either of the two.
    pub exit: Option<Exit>,
    /// Why the core refused the result. It can quote the run.
    pub refused: Option<String>,
    pub api_errors: Option<ApiErrors>,
    /// The remote head the daemon attested at the end of the run. The lander
    /// lands only this sha (§3.7).
    pub reported_head_sha: Option<String>,
    pub tokens: Vec<Token>,
    pub mint_pending: bool,
    pub token_requested: bool,
}

/// The errors of the model's API that a runtime met.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrors {
    pub count: u32,
    pub last_type: String,
    pub last_status: u32,
    pub last_at: Timestamp,
}

/// Where the checkpoint directive of a run stands (flow 5 §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Handover {
    NotAsked,
    /// `directive.issued` is recorded, and no daemon said yet that the run
    /// has it.
    Owed,
    /// The run has the directive, or it ended and its daemon asks it for the
    /// result alone (§7.4). It gets no other one.
    Closed,
}

impl Attempt {
    /// Whether the daemon's `Result` or `Death` for the attempt is recorded.
    #[must_use]
    pub fn end_received(&self) -> bool {
        self.result.is_some() || self.death_report.is_some()
    }

    /// Whether the run is over or told to stop: its end is recorded, or the
    /// core ordered its kill.
    #[must_use]
    pub fn is_ending(&self) -> bool {
        self.kill_ordered.is_some() || self.end_received()
    }

    /// Whether the host was asked to start the attempt and never did: it ended
    /// at its start deadline (J111).
    #[must_use]
    pub fn missed_start(&self) -> bool {
        matches!(self.state, AttemptState::Dead { cause, .. } if self.is_missed_by(cause))
    }

    /// Whether a death of `cause` is a missed start. No `Assign` goes out
    /// before the first token, so without one the host missed nothing. A death
    /// that the daemon reported is the answer that a missed start lacks.
    pub(crate) fn is_missed_by(&self, cause: Cause) -> bool {
        cause == Cause::RuntimeDropped
            && self.run.is_none()
            && self.death_report.is_none()
            && self.was_sent()
    }

    /// Whether the attempt had a token while it lived, so that its `Assign`
    /// went out. The fold leaves the mint of an ended attempt pending only when
    /// it was for the first token, also when that token comes later.
    fn was_sent(&self) -> bool {
        !self.tokens.is_empty() && (self.state.is_live() || !self.mint_pending)
    }

    /// Whether the end of the attempt raised an alert on its host: the host
    /// rejected it or missed its start.
    #[must_use]
    pub fn blames_host(&self) -> bool {
        self.missed_start() || matches!(self.state, AttemptState::Rejected { .. })
    }

    /// Whether the core ordered the kill for `reason`.
    #[must_use]
    pub fn kill_ordered_for(&self, reason: KillReason) -> bool {
        self.kill_ordered
            .as_ref()
            .is_some_and(|order| order.reason == reason)
    }

    /// The kill order of an attempt that died at the kill deadline, while
    /// its host has not said that the run is over. The reservation is still
    /// charged, because the run may still live there (F5-J55). No other
    /// death leaves a reservation charged.
    #[must_use]
    pub fn unanswered_kill(&self) -> Option<&KillOrder> {
        let charged = self
            .reservation
            .as_ref()
            .is_some_and(|r| r.released.is_none());
        let dead = matches!(self.state, AttemptState::Dead { .. });
        self.kill_ordered.as_ref().filter(|_| charged && dead)
    }

    /// Whether the core ended the run without a word of its host. Such a run may
    /// live on, and push (F6-J167).
    pub(crate) fn is_lost(&self) -> bool {
        let AttemptState::Dead { cause, .. } = self.state else {
            return false;
        };
        let is_cut_off = matches!(cause, Cause::HostLost | Cause::CoreRestart) && self.was_sent();
        is_cut_off || self.missed_start() || self.unanswered_kill().is_some()
    }

    /// The head that a `finish` naming no branch speaks for: the one the
    /// attempt started from, when the daemon read the same head from the
    /// remote after the run (F5-J60).
    #[must_use]
    pub fn unmoved_head(&self) -> Option<&str> {
        let read = &self.result.as_ref()?.attestation.as_ref()?.remote_head_sha;
        let run = self.run.as_ref().filter(|run| run.base_sha == *read)?;
        Some(&run.base_sha)
    }
}

/// The `attempt.kill_ordered` of an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillOrder {
    pub reason: KillReason,
    pub at: Timestamp,
    /// The sequence number of the order. The usage sample that explains a
    /// death at the kill deadline is one recorded after it (§7.2).
    pub seq: u64,
    /// The host reported the end of the run after the kill deadline.
    pub ended_late: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub started_at: Timestamp,
    pub pgid: i32,
    pub pid: i32,
    pub worktree_path: String,
    pub branch: String,
    pub base_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub host_id: HostId,
    pub class: TaskClass,
    pub size: Size,
    pub charged_at: Timestamp,
    pub released: Option<Release>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub at: Timestamp,
    pub cause: ReleaseCause,
    pub peaks: Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitSignal {
    /// `None` when the runtime named no reset time (J126).
    pub reset_at: Option<Timestamp>,
    /// Whether `usage.limit_hit` recorded it on the pool.
    pub hit_recorded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedResult {
    /// The envelope as the runtime gave it. The rule that applies it parses
    /// it as the result of its job's kind.
    pub payload: Value,
    /// The head of the branch after the run: the daemon's read, or the core's
    /// own once it has one.
    pub attestation: Option<BranchAttestation>,
    pub left: Leftover,
    pub totals: Totals,
}

/// What a run left on the branch of its task (F5-J83).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Leftover {
    /// Nobody has looked.
    Unread,
    /// The core has yet to read it at GitHub.
    Ordered,
    /// The branch is not there, or the integration branch has all of it.
    Nothing,
    /// Commits that no merged pull request brought to the integration branch.
    Commits,
    /// Nothing, but the integration branch lacks what a pull request of the
    /// task brought to another branch (F6-J186).
    MergedElsewhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeathReport {
    pub cause: Cause,
    pub limit_reset_at: Option<Timestamp>,
    pub schema_errors: Vec<String>,
    pub at: Timestamp,
    /// The sequence number of the `death.reported`, to find the first usage
    /// sample recorded after it (§7.2).
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub fingerprint: String,
    pub permissions: Vec<String>,
    pub expires_at: Option<Timestamp>,
    pub revoke: Option<Revoke>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Revoke {
    Ordered,
    ReadBack { outcome: RevokeOutcome },
}

/// Auto-merge on a PR at GitHub, as far as the core knows. GitHub pins
/// auto-merge to no head: once on, it merges whichever head turns green.
/// So the core keeps the head it armed, and a PR is `armed` only while that
/// is the PR's head (J125).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum AutoMerge {
    #[default]
    Off,
    /// On, by GitHub's word, with no `lander.armed` of a standing request
    /// behind it.
    Unarmed,
    /// On, and `lander.armed` read it back for `head`.
    Armed { head: String },
}

/// What the core knows of the PR's removals from the merge queue (F6-J120).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removals {
    pub latest: LastRemoval,
    /// Whose the next later removal is.
    pub next: NextRemoval,
    /// `latest` is what ended the entry of the head: GitHub named it after the
    /// queue held that entry. The word can come some answers after the end.
    pub is_named: bool,
    /// When the last entry came that GitHub showed, by GitHub's clock. No removal
    /// from before it says how it ended (F6-J193). `None` while no answer had it.
    pub entered_at: Option<String>,
    /// `entered_at` when the core last took an entry out. The first removal after that
    /// is the core's, also when GitHub names it beside a later entry.
    pub taken_out_from: Option<String>,
    /// The time of the first answer that showed no entry any more, while GitHub has not
    /// named the removal. The next answer can show that the queue merged the head.
    pub gone_at: Option<Timestamp>,
    /// The core cannot tell whether its own last disarm took the entry out
    /// (F6-J185).
    pub is_in_doubt: bool,
    /// GitHub's words for the removals after which the core armed the head again,
    /// oldest first (F6-J180). At most [`knobs::QUEUE_REARMS_MAX`].
    pub rearmed: Vec<String>,
}

/// Whose removal it is when GitHub names a later one than `Removals::latest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum NextRemoval {
    /// It can be from before the head came: no answer about the head named the
    /// last removal yet.
    FromBefore,
    /// The head's.
    OfTheHead,
    /// The core took an entry out itself, and GitHub did not name that yet.
    TheCores {
        /// When the core's next arm was read back.
        armed_at: Option<Timestamp>,
    },
    /// A disarm runs, and its read-back says whose it is.
    Asked {
        /// GitHub named a later one since the core asked for the disarm.
        came: bool,
        /// GitHub did not name the removal by an earlier disarm yet.
        owed: bool,
    },
}

impl Removals {
    /// Nothing of an earlier head, or of a pull request that closed, counts.
    pub(crate) fn start_again(&mut self) {
        self.next = match self.next {
            NextRemoval::OfTheHead => NextRemoval::FromBefore,
            NextRemoval::Asked { owed, .. } => NextRemoval::Asked { came: false, owed },
            other @ (NextRemoval::FromBefore | NextRemoval::TheCores { .. }) => other,
        };
        self.is_in_doubt = false;
        self.is_named = false;
        self.rearmed.clear();
    }

    /// Whether the queue holds the entry that an answer shows. It can still show one
    /// that `latest` ended. Without the time of the entry nobody can tell.
    pub(crate) fn holds(&self, entry: Option<&QueueEntry>) -> bool {
        entry.is_some_and(|entry| {
            let entered_at = entry.enqueued_at.as_deref();
            entered_at.is_none() || self.latest.at() <= entered_at
        })
    }

    /// GitHub's word for the end of the head's last entry, and the checks that
    /// failed there. `None` while it did not name them.
    pub(crate) fn named(&self) -> Option<(&str, &[Check])> {
        match &self.latest {
            LastRemoval::Removed { reason, failed, .. } if self.is_named => Some((reason, failed)),
            LastRemoval::Removed { .. } | LastRemoval::Unknown | LastRemoval::Never => None,
        }
    }

    /// Whether a person took the head out, or emptied the queue.
    pub(crate) fn is_by_a_person(&self) -> bool {
        self.is_named && self.latest.is_by_a_person()
    }

    /// Whether the core arms the head once more after its last removal: the
    /// first time for each word, if no person did it.
    pub(crate) fn allows_an_arm(&self) -> bool {
        self.named().is_some_and(|(reason, _)| {
            !self.is_by_a_person()
                && self.rearmed.len() < knobs::QUEUE_REARMS_MAX
                && !self.rearmed.iter().any(|before| before == reason)
        })
    }
}

/// The core's view of where a linked PR is (flow 6 §1). `head_sha` is the
/// newest observed head. `arm_requested`, `was_queued`, `was_armed`,
/// `unqueued`, `unqueued_arms`, `refusal` and all of `removals` but its `latest`,
/// `entered_at` and `taken_out_from` hold for that head only and reset when it
/// changes; `auto_merge`, `disarm_requested`, `arm_ended`, those three of `removals`
/// and `attested` are about the PR and outlive a head. GitHub can name a removal of
/// the old head, also the core's own, only after the new one came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandingRecord {
    pub pr: PrRef,
    pub task_id: TaskId,
    pub head_sha: String,
    /// The event that first showed the head, of the observations in a row
    /// that show it. `None` before the first observation.
    pub head_seq: Option<u64>,
    pub state: LandingState,
    pub observation: Option<PrObserved>,
    /// Why the last poll could not read the PR, until one reads it again.
    /// `observation` is then the last one that did read.
    pub unreadable: Option<String>,
    /// Since when no poll has shown which files the PR changes. `None` while
    /// the last observation shows them.
    pub files_unknown_since: Option<Timestamp>,
    /// `lander.arm_requested` named this head, and the lander would still ask
    /// for it (F6-J70).
    pub arm_requested: bool,
    pub auto_merge: AutoMerge,
    /// The `lander.disarm_requested` that waits for its `lander.disarmed`.
    pub disarm_requested: Option<LanderDisarm>,
    pub close: Option<Close>,
    /// The time of the last `pr.closed`: a poll that asked before it is older.
    pub closed_at: Option<Timestamp>,
    /// When the last arm of the PR ended: its `lander.disarmed`, or the end of
    /// a request that GitHub can have carried out already. An entry in the
    /// merge queue can still be the one of that arm. `None` once an answer to
    /// a question from `QUEUE_WAIT` after it shows no entry (F6-J102).
    pub arm_ended: Option<Timestamp>,
    pub was_queued: bool,
    pub removals: Removals,
    /// `lander.armed` named this head, and since then no disarm ended, the
    /// queue did not take it out and the PR did not close. The queue turns
    /// auto-merge off, so `auto_merge` does not say it.
    pub was_armed: bool,
    /// The wait of the armed head for an entry in the merge queue, once
    /// nothing that the core knows of holds it back.
    pub unqueued: Option<Unqueued>,
    /// How many arms of the head the core took back because GitHub could merge
    /// it and did not queue it. It starts again when GitHub queues the head.
    pub unqueued_arms: u32,
    /// The merged head, if the observation that showed the merge found no
    /// passing verdict of the core on it, on a repo that required `review`
    /// then. It is judged once and stays (F6-J32).
    pub merged_unreviewed: Option<String>,
    /// The decisions for whose replaced option it merged when the undo of that option had
    /// started already, or none was left. It is judged once and stays (flow 2 §7.2).
    pub too_late_for: BTreeSet<DecisionId>,
    /// The commit of the newest completed run of each workflow on the
    /// integration branch when the core saw the merge, without a run of the
    /// merge commit itself. A run that tells whether the merge broke something
    /// is on another commit than these (F6-J10).
    pub runs_at_merge: BTreeMap<String, String>,
    /// The last head that a fix row pushed. The row that the PR belongs to
    /// attests its own heads with its results.
    pub attested: Option<PrHeadAttested>,
    pub refusal: Option<Refusal>,
    /// The `review.status_requested` of the PR that no opposite status of
    /// another PR covered. They outlive a head: a commit gets one status per
    /// verdict, also when it comes back.
    pub review_posts: Vec<ReviewPost>,
}

/// What became of the core's own close of a PR whose row ended (F6-J14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Close {
    /// The `pr.close_requested` that waits for its `pr.closed`, and its time.
    Requested { asked: PrClose, at: Timestamp },
    /// GitHub merged the PR before the core could close it.
    MergedFirst,
}

/// An armed head that is in no queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unqueued {
    pub since: Timestamp,
    /// When the core asked for the last answer that said whether GitHub could
    /// merge the head.
    pub said_at: Timestamp,
    /// What GitHub said last while it could not merge the head. `None` while
    /// it could. A change between the two starts the wait again.
    pub held: Option<MergeState>,
}

/// Why an armed head whose required checks pass does not get into the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stall {
    /// GitHub could merge it, and queued it after none of several arms.
    PassedOver,
    /// GitHub says that it could not merge it.
    Held(MergeState),
}

/// One `review` status that the core asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPost {
    pub sha: String,
    pub state: StatusState,
    pub judgment_id: JudgmentId,
    /// `None` until `review.status_posted`.
    pub posted_at: Option<Timestamp>,
}

impl LandingRecord {
    /// Whether auto-merge is on for the PR's head by the core's own arm.
    #[must_use]
    pub fn is_armed(&self) -> bool {
        matches!(&self.auto_merge, AutoMerge::Armed { head } if *head == self.head_sha)
    }

    /// Whether GitHub neither merged nor closed the PR, as last observed.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !matches!(
            self.state,
            LandingState::Merged | LandingState::MergedElsewhere | LandingState::Closed
        )
    }

    /// The `pr.close_requested` that waits for its `pr.closed`. Until then the
    /// PR needs nothing else of the core or of a person.
    #[must_use]
    pub fn close_requested(&self) -> Option<&PrClose> {
        match &self.close {
            Some(Close::Requested { asked, .. }) => Some(asked),
            Some(Close::MergedFirst) | None => None,
        }
    }

    /// The end of the wait for the merge queue. The core then acts on the
    /// first answer that still shows no entry (F6-J91).
    fn queue_deadline(&self) -> Option<Timestamp> {
        let unqueued = self.unqueued?;
        let wait = if unqueued.held.is_some() {
            knobs::BLOCKED_WAIT
        } else if self.unqueued_arms < knobs::UNQUEUED_ARMS_ALERT {
            knobs::QUEUE_WAIT
        } else {
            knobs::QUEUE_WAIT_SLOW
        };
        Some(unqueued.since + wait)
    }

    /// Whether GitHub said after the wait what it said before. A poll that
    /// failed, one without news and `Unknown` leave an older answer.
    fn waited(&self) -> bool {
        self.queue_deadline()
            .zip(self.unqueued)
            .is_some_and(|(deadline, unqueued)| unqueued.said_at >= deadline)
    }

    /// Whether GitHub says that it could merge the armed head, and left it out
    /// of its queue for the whole wait.
    pub(crate) fn is_passed_over(&self) -> bool {
        self.waited()
            && self
                .unqueued
                .is_some_and(|unqueued| unqueued.held.is_none())
    }

    /// Why the head does not get into the queue, once that needs a person:
    /// `unstick` then takes the row (F6-J92, F6-J94, F6-J95). A head that is
    /// neither armed nor green waits for something else.
    pub(crate) fn stall(&self) -> Option<Stall> {
        let held = self.unqueued.and_then(|unqueued| unqueued.held);
        if let Some(says) = held.filter(|_| self.waited()) {
            return Some(Stall::Held(says));
        }
        let waits = matches!(self.state, LandingState::Green | LandingState::Armed);
        (waits && self.unqueued_arms >= knobs::UNQUEUED_ARMS_ALERT).then_some(Stall::PassedOver)
    }

    /// Whether what GitHub answers to a question of `asked_at` is news even
    /// if it is the last recorded answer again. It is then the first from
    /// after the wait for the merge queue (F6-J91), it says whether an entry
    /// outlived the arm that ended (F6-J102), or it is the second one without an entry
    /// (F6-J193).
    #[must_use]
    pub fn awaits_answer(&self, asked_at: Timestamp) -> bool {
        self.observation.as_ref().is_some_and(|last| {
            let entry_from_before = self.arm_ended.filter(|_| last.queue_entry.is_some());
            let after_the_end = entry_from_before.map(|at| at + Span(1));
            let settled = self.arm_ended.map(|at| at + knobs::QUEUE_WAIT);
            let second = self.removals.gone_at.map(|at| at + Span(1));
            [self.queue_deadline(), after_the_end, settled, second]
                .into_iter()
                .flatten()
                .any(|since| last.observed_at < since && since <= asked_at)
        })
    }

    /// Whether the head's entry in the merge queue is gone, and GitHub has not
    /// named the removal. It can have been a person (F6-J181).
    pub(crate) fn left_without_a_word(&self) -> bool {
        let last = self.observation.as_ref();
        self.was_queued
            && !self.removals.is_named
            && last.is_some_and(|last| last.queue_entry.is_none())
    }

    /// Whether only one answer showed that the entry is gone. The queue can have merged
    /// the head, and then GitHub shows that some seconds later (F6-J193).
    pub(crate) fn just_left(&self) -> bool {
        let last = self.observation.as_ref();
        self.left_without_a_word()
            && last.is_some_and(|last| self.removals.gone_at == Some(last.observed_at))
    }

    /// Whether GitHub shows an entry in the merge queue that the arm which
    /// ended can have made, in an answer from after that end.
    pub(crate) fn has_left_over_entry(&self) -> bool {
        self.arm_ended
            .zip(self.observation.as_ref())
            .is_some_and(|(at, last)| last.queue_entry.is_some() && at < last.observed_at)
    }

    /// Takes the request back. GitHub can have carried it out by now, with no
    /// read-back yet.
    pub(crate) fn withdraw_arm(&mut self, now: Timestamp) {
        if self.arm_requested {
            self.arm_requested = false;
            self.arm_ended = Some(now);
        }
    }

    /// The request for `status` that still stands.
    #[must_use]
    pub fn review_post(&self, status: &ReviewStatus) -> Option<&ReviewPost> {
        self.review_posts
            .iter()
            .find(|post| post.sha == status.sha && post.judgment_id == status.judgment_id)
    }
}

/// Why the pre-check refused the record's head. It stands while the pre-check
/// would give it again (F6-J71).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub rule: PrecheckRule,
    pub binding_fact: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    pub scope: StopScope,
    /// Since when the scope is stopped without a break: a STOP that replaces
    /// one that is on keeps its start.
    pub since: Timestamp,
    pub until: Timestamp,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stray {
    pub at: AttemptRef,
    pub host_id: HostId,
    /// Whether the newest report of the stray has its `attempt.kill_ordered`.
    pub ordered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefRefusal {
    pub at: AttemptRef,
    pub brief_key: String,
    pub request_id: String,
    pub errors: Vec<String>,
}

/// An effect that failed and is still owed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailingEffect {
    pub effect: Effect,
    pub refusals: u32,
    /// The time from its first failure to its last, without the time from a
    /// core's last try to the first of the next core.
    pub failing_s: u32,
    pub reason: String,
    pub given_up: Option<GivenUp>,
}

/// Outlives the retry, so that the alert stands unchanged until the effect
/// succeeds or is given up again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenUp {
    pub at: Timestamp,
    /// The core tries it again.
    pub retried: bool,
}

impl FailingEffect {
    /// Whether the outbox leaves it out.
    #[must_use]
    pub fn is_given_up(&self) -> bool {
        self.given_up.is_some_and(|given_up| !given_up.retried)
    }

    /// Whether it failed for long enough to need someone.
    #[must_use]
    pub fn is_lasting(&self) -> bool {
        let limit = if self.effect.is_disarm() {
            knobs::DISARM_ALERT
        } else {
            knobs::EFFECT_ALERT
        };
        Span::secs(self.failing_s.into()) >= limit
    }
}

/// Why an operator command is refused before it is recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

impl State {
    #[must_use]
    pub fn next_task_id(&self) -> TaskId {
        TaskId(self.next_task_no.max(1))
    }

    #[must_use]
    pub(crate) fn next_judgment_id(&self) -> JudgmentId {
        let highest = self.judgments.keys().next_back();
        JudgmentId(highest.map_or(1, |id| id.0 + 1))
    }

    /// The decision that a need on `id` waits for: `id` itself, or the one that
    /// replaced it, as far as that goes (F2-J10). `None` for an id that no
    /// decision has. The caller must still refuse a decision that closed with no
    /// option.
    #[must_use]
    pub fn needed_decision(&self, id: &DecisionId) -> Option<&Decision> {
        let mut decision = self.decisions.get(id)?;
        // No event makes a ring, and the bound ends the walk on one.
        for _ in &self.decisions {
            let Some(by) = decision.superseded_by() else {
                return Some(decision);
            };
            decision = self.decisions.get(by)?;
        }
        None
    }

    /// The core's verdict on exactly this head of this PR, if it has one. A
    /// verdict belongs to the repo, the PR and the head for ever (F6-J24):
    /// the same commit in another PR is another subject.
    #[must_use]
    pub fn verdict_on(&self, head: &ReviewSubject) -> Option<&JudgmentRecorded> {
        self.judgments.values().find(|judgment| {
            let review = judgment.judged.review();
            review.is_some_and(|review| review.subject == head)
        })
    }

    /// The verdict that a review of `head` answers: the newest one of the
    /// same PR, on another head (flow 6 §3.1). A review that failed or was
    /// cancelled left none.
    #[must_use]
    pub fn last_verdict(&self, head: &ReviewSubject) -> Option<&JudgmentRecorded> {
        self.judgments.values().rev().find(|judgment| {
            judgment.judged.review().is_some_and(|review| {
                let subject = review.subject;
                subject.pr_ref() == head.pr_ref() && subject.head_sha != head.head_sha
            })
        })
    }

    /// The row that the PR belongs to now, while it holds the PR and has not
    /// ended.
    #[must_use]
    pub fn row_of(&self, pr: &PrRef) -> Option<&Task> {
        self.landing(pr)
            .and_then(|record| reviews::row(self, record))
    }

    #[must_use]
    pub fn attempt(&self, at: AttemptRef) -> Option<&Attempt> {
        let index = (at.attempt as usize).checked_sub(1)?;
        self.jobs.get(&at.job_id)?.attempts.get(index)
    }

    pub(crate) fn attempt_mut(&mut self, at: AttemptRef) -> Option<&mut Attempt> {
        let index = (at.attempt as usize).checked_sub(1)?;
        self.jobs.get_mut(&at.job_id)?.attempts.get_mut(index)
    }

    /// J101: an attempt is current when it is the newest attempt of its
    /// job and, for a task's job, that job is the task's current one.
    /// Anything else is recorded, never applied.
    #[must_use]
    pub fn is_current(&self, at: AttemptRef) -> bool {
        self.jobs.get(&at.job_id).is_some_and(|job| {
            job.attempts.len() == at.attempt as usize
                && match &job.owner {
                    Owner::Task { task_id, .. } => self
                        .tasks
                        .get(task_id)
                        .is_some_and(|t| t.current_job == Some(at.job_id)),
                    Owner::Own { .. } => true,
                }
        })
    }

    /// Whether a person took the host out with `core host revoke`.
    #[must_use]
    pub fn is_revoked(&self, host_id: &HostId) -> bool {
        self.hosts.get(host_id).is_some_and(Host::is_revoked)
    }

    /// Every cleanup asked for: the tasks' in task order, then those of the
    /// jobs with directories of their own in job order. None of a revoked host,
    /// whose directories are left to a person.
    pub fn cleanups(&self) -> impl Iterator<Item = (CleanupOf, &Cleanup)> {
        let of_tasks = self.tasks.values().flat_map(|task| {
            task.cleanups
                .iter()
                .map(|c| (CleanupOf::Task(task.task_id), c))
        });
        let of_jobs = self.jobs.values().flat_map(|job| {
            let cleanups = job.cleanups().unwrap_or_default();
            cleanups.iter().map(|c| (CleanupOf::Job(job.job_id), c))
        });
        of_tasks
            .chain(of_jobs)
            .filter(|(_, cleanup)| !self.is_revoked(&cleanup.host_id))
    }

    /// The boot of the daemon that registered last from `host_id`.
    #[must_use]
    pub fn daemon_boot(&self, host_id: &HostId) -> Option<&str> {
        let registration = self.hosts.get(host_id)?.registration.as_ref()?;
        Some(&registration.boot_id)
    }

    #[must_use]
    pub fn failing(&self, effect: &Effect) -> Option<&FailingEffect> {
        self.failing_effects.iter().find(|f| f.effect == *effect)
    }

    /// The task a job links, if it links one.
    #[must_use]
    pub fn task_of(&self, job: &Job) -> Option<&Task> {
        self.tasks.get(&job.task_id()?)
    }

    /// The task's current attempt, with its job.
    #[must_use]
    pub fn current_attempt(&self, task: &Task) -> Option<(&Job, &Attempt)> {
        let job = self.jobs.get(&task.current_job?)?;
        Some((job, job.attempts.last()?))
    }

    /// The current attempt of every task and of every job without a task:
    /// the tasks' in task order, then the others' in job order.
    pub(crate) fn current_attempts(&self) -> impl Iterator<Item = (&Job, &Attempt)> {
        let of_tasks = self
            .tasks
            .values()
            .filter_map(|task| self.current_attempt(task));
        let of_jobs = self
            .jobs
            .values()
            .filter(|job| matches!(job.owner, Owner::Own { .. }))
            .filter_map(|job| Some((job, job.attempts.last()?)));
        of_tasks.chain(of_jobs)
    }

    /// Every live attempt. Only a current attempt can be live: a new attempt
    /// or job is created only after the previous one ended (G17).
    pub fn live_attempts(&self) -> impl Iterator<Item = (&Job, &Attempt)> {
        self.current_attempts()
            .filter(|(_, attempt)| attempt.state.is_live())
    }

    #[must_use]
    pub fn has_live_attempt(&self, task: &Task) -> bool {
        self.current_attempt(task)
            .is_some_and(|(_, attempt)| attempt.state.is_live())
    }

    /// Each pull request of the row, also one that it lost by a close. Whether the core saw
    /// that somebody closed it and opened it again depends on when it looked, so nothing else
    /// may depend on that.
    pub(crate) fn prs_of<'a>(&'a self, row: &'a Task) -> impl Iterator<Item = &'a LandingRecord> {
        let records = self.landings.iter();
        records.filter(|record| record.task_id == row.task_id)
    }

    /// The pull requests of the row that somebody merged into a branch that is
    /// not the integration branch, with no later one that brings the work there
    /// (F6-J186). Also those that the row lost since, because it ran again.
    pub fn merged_elsewhere<'a>(
        &'a self,
        task: &'a Task,
    ) -> impl Iterator<Item = &'a LandingRecord> {
        self.landings.iter().filter(|record| {
            record.task_id == task.task_id
                && record.state == LandingState::MergedElsewhere
                && !task.prs.iter().any(|pr| pr.number > record.pr.number)
        })
    }

    /// Whether the row waits for a person because of such a merge.
    pub(crate) fn waits_after_merge_elsewhere(&self, task: &Task) -> bool {
        let mut merged = self.merged_elsewhere(task);
        merged.any(|record| task.prs.contains(&record.pr))
    }

    /// The row whose live attempt can push to the branch of `owner`: `owner`
    /// itself, or a fix row of its pull request (F6-J160). While there is one,
    /// nothing on that branch is armed, reviewed or called stuck.
    #[must_use]
    pub fn writer_of<'a>(&'a self, owner: &'a Task) -> Option<&'a Task> {
        Some(owner)
            .filter(|owner| self.has_live_attempt(owner))
            .or_else(|| self.live_fix_of(owner))
    }

    /// The fix row with a live attempt on a pull request of `owner`.
    pub(crate) fn live_fix_of(&self, owner: &Task) -> Option<&Task> {
        self.fixes_of(owner.task_id)
            .find(|row| self.has_live_attempt(row))
    }

    /// The fix rows of the pull requests of `owner` that have not ended.
    pub(crate) fn fixes_of(&self, owner: TaskId) -> impl DoubleEndedIterator<Item = &Task> {
        self.all_fixes_of(owner)
            .filter(|row| !row.state.is_terminal())
    }

    /// The fix rows of the pull requests of `owner`, also those that ended.
    fn all_fixes_of(&self, owner: TaskId) -> impl DoubleEndedIterator<Item = &Task> {
        self.tasks
            .values()
            .filter(move |row| row.fix_of.as_ref().is_some_and(|fix| fix.task_id == owner))
    }

    /// Every run of a fix row on the branch of `owner`, with its row.
    pub(crate) fn fix_runs_of(
        &self,
        owner: TaskId,
    ) -> impl Iterator<Item = (&Task, &Job, &Attempt)> {
        self.all_fixes_of(owner).flat_map(|row| {
            let jobs = row.jobs.iter().filter_map(|id| self.jobs.get(id));
            jobs.flat_map(move |job| job.attempts.iter().map(move |run| (row, job, run)))
        })
    }

    /// The measured peaks of `class`, oldest first.
    #[must_use]
    pub fn peaks_of(&self, class: &TaskClass) -> &[Size] {
        self.stats_of(class).map_or(&[], |c| c.peaks.as_slice())
    }

    /// How long the applied runs of `class` took, oldest first.
    #[must_use]
    pub fn runs_of(&self, class: &TaskClass) -> &[Span] {
        self.stats_of(class).map_or(&[], |c| c.runs.as_slice())
    }

    fn stats_of(&self, class: &TaskClass) -> Option<&ClassStats> {
        self.class_stats.iter().find(|c| c.class == *class)
    }

    /// Every attempt whose kill no host answered, with that kill's order
    /// (`Attempt::unanswered_kill`), in job order. Such an attempt need not
    /// be current: its job goes on.
    pub fn unanswered(&self) -> impl Iterator<Item = (&Job, &Attempt, &KillOrder)> {
        self.jobs.values().flat_map(|job| {
            job.attempts
                .iter()
                .filter_map(move |attempt| Some((job, attempt, attempt.unanswered_kill()?)))
        })
    }

    /// The ledger of each host that has one: the sum of its unreleased
    /// reservations. An attempt whose kill no host answered is not current
    /// any more, and its reservation still counts (F5-J55).
    #[must_use]
    pub fn ledgers(&self) -> BTreeMap<&HostId, Size> {
        let mut ledgers: BTreeMap<&HostId, Size> = BTreeMap::new();
        for attempt in self.jobs.values().flat_map(|job| &job.attempts) {
            if let Some(r) = attempt
                .reservation
                .as_ref()
                .filter(|r| r.released.is_none())
            {
                let sum = ledgers.entry(&r.host_id).or_default();
                *sum = sum.plus(r.size);
            }
        }
        ledgers
    }

    /// The ledger of one host.
    #[must_use]
    pub fn reserved_on(&self, host_id: &HostId) -> Size {
        self.ledgers().remove(host_id).unwrap_or_default()
    }

    #[must_use]
    pub fn landing(&self, pr: &PrRef) -> Option<&LandingRecord> {
        self.landings.iter().find(|landing| landing.pr == *pr)
    }

    #[must_use]
    pub fn stop(&self, scope: &StopScope) -> Option<&Stop> {
        self.stops_on().find(|stop| stop.scope == *scope)
    }

    /// Every STOP that is on.
    pub fn stops_on(&self) -> impl Iterator<Item = &Stop> {
        self.stops.iter().filter(|stop| self.now < stop.until)
    }

    #[must_use]
    pub fn stop_is_on(&self, scope: &StopScope) -> bool {
        self.stop(scope).is_some()
    }

    /// Silence counts only the core's uptime since its current boot: it runs
    /// from the later of the latest `core.booted` and the host's last
    /// message (F5-J6, J88).
    #[must_use]
    pub fn silence(&self, host: &Host) -> Span {
        let booted = self.boot.as_ref().map(|boot| boot.at);
        match booted.max(host.last_seen) {
            Some(since) => self.now - since,
            None => Span(0),
        }
    }

    /// Where a running attempt's idle clock runs from: its last runtime
    /// event, or the core's current boot when that is later. `None` when the
    /// attempt is not running.
    #[must_use]
    pub fn idle_since(&self, attempt: &Attempt) -> Option<Timestamp> {
        let run = attempt
            .run
            .as_ref()
            .filter(|_| attempt.state == AttemptState::Running)?;
        let last = attempt.last_activity.unwrap_or(run.started_at);
        Some(self.boot.as_ref().map_or(last, |boot| boot.at.max(last)))
    }

    /// When the start deadline of an `assigned` or `accepted` attempt falls
    /// (J111): `START_DEADLINE` after its `Accept`, or after its dispatch
    /// before that, counted from no earlier than the opening of its host's
    /// session of this core boot. `None` while that host has no such session
    /// or is not `online`.
    ///
    /// A host whose sessions keep ending opens a new one about every second.
    /// So a session counts as opened no later than `HOST_LOST` after the
    /// `Accept`, the dispatch or the boot, as in `kill_deadline` (F5-J91).
    #[must_use]
    pub fn start_deadline(&self, attempt: &Attempt) -> Option<Timestamp> {
        if !matches!(
            attempt.state,
            AttemptState::Assigned | AttemptState::Accepted
        ) {
            return None;
        }
        let host = self.hosts.get(&attempt.host_id).filter(|host| {
            host.state == HostState::Online && host.session_boot == self.boot_count
        })?;
        let since = attempt.accepted_at.unwrap_or(attempt.created_at);
        let since = self.boot.as_ref().map_or(since, |boot| boot.at.max(since));
        let opened = host.session_opened_at?;
        Some(opened.clamp(since, since + knobs::HOST_LOST) + knobs::START_DEADLINE)
    }

    /// Whether `at` is no earlier than the start of this core.
    #[must_use]
    pub fn is_since_start(&self, at: Option<Timestamp>) -> bool {
        at >= self.boot.as_ref().map(|boot| boot.at)
    }

    /// When the core stops waiting for the death of a `running` attempt that
    /// it told the host to kill (F5-J55): `KILL_DEADLINE` after the order,
    /// counted from no earlier than the core's boot and the time since when
    /// the host is online. `None` while the host is not `online` in a session
    /// of this core boot: a silent host is left to host loss (§3.6).
    ///
    /// A host that falls silent and speaks again, over and over, is never
    /// lost. So its return counts as no later than `HOST_LOST` after the
    /// order or the boot, which is when it would have been lost had it stayed
    /// silent (F5-J57).
    #[must_use]
    pub fn kill_deadline(&self, attempt: &Attempt) -> Option<Timestamp> {
        let order = attempt
            .kill_ordered
            .as_ref()
            .filter(|_| attempt.state == AttemptState::Running)?;
        let host = self.hosts.get(&attempt.host_id).filter(|host| {
            host.state == HostState::Online && host.session_boot == self.boot_count
        })?;
        let ordered = self
            .boot
            .as_ref()
            .map_or(order.at, |boot| boot.at.max(order.at));
        let since = host.online_since.map_or(ordered, |online| {
            online.clamp(ordered, ordered + knobs::HOST_LOST)
        });
        Some(since + knobs::KILL_DEADLINE)
    }

    /// The rows with an `unstick` that waits (J98). They wait outside the
    /// launch queue.
    pub(crate) fn unsticks(&self) -> impl Iterator<Item = &Task> {
        self.tasks.values().filter(|task| task.unstick.is_some())
    }

    /// Everything that waits for an attempt, read from the facts and not from
    /// the board: each `queued` row, each `unstick`, and each active job
    /// without a task and without a live attempt. With what is on record for
    /// its wait.
    pub(crate) fn waits(&self) -> impl Iterator<Item = (Waiter, Option<&Hold>)> {
        let rows = self
            .tasks
            .values()
            .filter(|task| matches!(task.state, TaskState::Queued { .. }) || task.unstick.is_some())
            .map(|task| {
                let task_id = task.task_id;
                (Waiter::Task { task_id }, task.held.as_ref())
            });
        let jobs = self.jobs.values().filter_map(|job| {
            let Owner::Own { wait, .. } = &job.owner else {
                return None;
            };
            let live = job.attempts.last().is_some_and(|a| a.state.is_live());
            let job_id = job.job_id;
            (job.state == JobState::Active && !live)
                .then_some((Waiter::Job { job_id }, wait.held.as_ref()))
        });
        rows.chain(jobs)
    }

    /// Since when no attempt has been live and the factory has waited for
    /// somebody (F4-J57). `None` while an attempt is live, and before the first
    /// boot.
    pub(crate) fn idle_from(&self) -> Option<Timestamp> {
        let since = self.last_run_end?.max(self.went_on_until);
        self.live_attempts().next().is_none().then_some(since)
    }

    /// The checks of an `unstick` command (J86): a known task with no
    /// unstick already waiting, in the condition an unstick clears.
    pub fn can_unstick(&self, task_id: TaskId) -> Result<(), Refused> {
        let Some(task) = self.tasks.get(&task_id) else {
            return Err(Refused(format!("{task_id} is not a task")));
        };
        if let Some(waiting) = &task.unstick {
            let of = waiting.surgery_id.map_or_else(String::new, |id| {
                format!(
                    " of {id}, and `core queue` says for what. It starts by itself. `core surgery \
                     close {id} --outcome <resolved|failed|escalated>` takes it back"
                )
            });
            return Err(Refused(format!(
                "{task_id} already has an unstick waiting{of}"
            )));
        }
        self.unstick_applies(task)
    }

    /// J98: `unstick` clears a `blocked: relaunch-cap` row, or a `running`
    /// row whose PR is red, conflicting, queue-failed or refused (F6-J71). It
    /// clears a `blocked: not-reproducible` row with such a PR too (F6-J103), and
    /// a `running` one whose armed PR does not get into the merge queue (F6-J95),
    /// whose PR GitHub does not let the core open (F6-J36), whose head does not
    /// get its `review` status (F6-J44), whose head's last review failed
    /// (F6-J34), or whose PR somebody merged into another branch (F6-J186). It
    /// needs a task with no live attempt, since the new job writes the task's
    /// branch (G11), and one that no replaced ruling is behind (F2-J164).
    ///
    /// The condition holds when the command is recorded and again when its
    /// job is placed: a waiting unstick does not outlive it.
    pub fn unstick_applies(&self, task: &Task) -> Result<(), Refused> {
        let task_id = task.task_id;
        if let Some(writer) = self.writer_of(task) {
            return Err(Refused(writer.is_at_work_on(task_id)));
        }
        let stuck_pr = || {
            task.prs
                .iter()
                .filter_map(|pr| self.landing(pr))
                .any(|landing| {
                    matches!(
                        landing.state,
                        LandingState::Red
                            | LandingState::Conflict
                            | LandingState::QueueFailed
                            | LandingState::Refused
                            | LandingState::MergedElsewhere
                    ) || landing.stall().is_some()
                })
        };
        // A new head is the way out: it is pushed, reviewed and posted afresh.
        let no_pr_or_status = || {
            self.failing_effects
                .iter()
                .filter(|failing| failing.is_lasting())
                .any(|failing| match &failing.effect {
                    Effect::OpenPr { task_id: of, .. } => *of == task_id,
                    Effect::PostStatus { pr, sha, .. } => {
                        let head = self.landing(pr).map(|landing| &landing.head_sha);
                        task.prs.contains(pr) && head == Some(sha)
                    }
                    Effect::RepoSettings { .. }
                    | Effect::MintToken { .. }
                    | Effect::RevokeToken { .. }
                    | Effect::ReadBranch { .. }
                    | Effect::Arm { .. }
                    | Effect::Disarm { .. }
                    | Effect::ClosePr { .. } => false,
                })
        };
        let unreviewed_pr = || {
            let mut landings = task.prs.iter().filter_map(|pr| self.landing(pr));
            landings.any(|landing| reviews::has_failed(self, landing))
        };
        let clears = match &task.state {
            TaskState::Blocked {
                reason: BlockedReason::RelaunchCap,
            } => Ok(()),
            TaskState::Running if stuck_pr() || no_pr_or_status() || unreviewed_pr() => Ok(()),
            TaskState::Blocked {
                reason: BlockedReason::NotReproducible { .. },
            } if stuck_pr() => Ok(()),
            TaskState::Blocked {
                reason: BlockedReason::Redesign,
            } => Err(Refused(format!(
                "{task_id} waits for {}, which asks how its work goes on: the tasks of the option \
                 that is chosen take its place, so no run of {task_id} starts. `core task drop \
                 {task_id} --reason <text>` ends it",
                self.decisions_in_words(&self.unmet_needs(task))
            ))),
            other @ (TaskState::Queued { .. }
            | TaskState::Running
            | TaskState::Paused { .. }
            | TaskState::Blocked { .. }
            | TaskState::Done { .. }
            | TaskState::Dropped { .. }) => Err(Refused(format!(
                "{task_id} is {other:?}: unstick needs blocked relaunch-cap, or running or \
                 blocked with a red, conflicting, queue-failed, refused or unqueued PR, or \
                 one that was merged into another branch"
            ))),
        };
        clears.and_then(|()| match self.starts_no_new_run(task) {
            Some(why) => Err(Refused(why)),
            None => Ok(()),
        })
    }
}
