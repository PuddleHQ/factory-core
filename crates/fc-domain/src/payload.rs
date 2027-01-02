//! The payload of each event type. Field names follow the catalogues of
//! flow 5 §9 and flow 6 §11.
//!
//! Every event a daemon message causes carries `host_id`, so the fold never
//! reads the event envelope: any such event is a sign of life (F5-J6).

use crate::binding::{Binding, BindingKind, IdleReason, Waiter};
use crate::decision::{
    BoundedEntry, CarriedBy, ClosedAs, DecisionSource, DecisionSubject, DraftSubject, HoldCause,
    Person, Rating, ReleaseOutcome, WordList, Words,
};
use crate::goal::{Criterion, ExitCheck, GoalSource, MilestoneState, Proceed, SpecItem};
use crate::ids::{
    AttemptRef, DecisionId, FindingId, GoalId, HostId, ItemId, JobId, JudgmentId, MilestoneId,
    OptionId, PoolId, PrRef, RepoName, RuntimeName, Size, SurgeryId, Tags, TaskId, Timestamp,
};
use crate::model::{
    Applied, AttemptReason, AttestedBy, BranchAttestation, BranchHead, BriefOp, Cause, Check,
    CleanupOf, CloseReason, Conclusion, CoreConfig, DepCause, DirectRepair, DirectiveKind,
    DisarmReason, Disposition, Edge, Effect, EvidenceFrom, Exit, FinishedAttempt, FixOf, Footprint,
    HostLoad, HostProperties, JobOutcome, KeptPath, KillReason, LastRemoval, LimitSource, Limits,
    MergeState, Mergeable, PrState, PrecheckRule, Priority, ProbeDownReason, Protocol, QueueEntry,
    RejectReason, ReleaseCause, Resources, ResultRefusal, ReviewSubject, ReviewVerdict,
    RevokeOutcome, RulingRef, RunningAttempt, RuntimeInfo, SampleSource, SpoolCursor, StatusState,
    StopScope, SurgeryMode, SurgeryOutcome, TaskClass, TaskKind, TaskSource, TaskState, Tier,
    Totals, TransitionCause, UnlinkReason, UsageWindow, Work,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

// ---------- core ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreBooted {
    pub core_version: String,
    pub boot_id: String,
    /// The core's clock at boot. `core.booted` is the first event of a boot,
    /// so no `tick.clock` precedes it; host silence is counted from here.
    pub at: Timestamp,
    pub config: CoreConfig,
    /// The [`RULES_VERSION`](crate::RULES_VERSION) that decides from this
    /// boot to the next.
    pub rules_version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TickTrigger {
    /// A pass that precedes a recorded input.
    Input,
    /// The periodic tick or a due-time timer (J87).
    Periodic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickClock {
    pub tick_no: u64,
    pub now: Timestamp,
    pub trigger: TickTrigger,
}

// ---------- operator commands ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoEnrolled {
    pub repo: RepoName,
    pub integration_branch: String,
    /// Absent in the `dev` credential mode (J105).
    pub installation_id: Option<u64>,
    pub spec_paths: Vec<String>,
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEnrolled {
    pub host_id: HostId,
    pub name: String,
    pub tags: Tags,
    pub token_hash: String,
    pub usage_probe_pool: Option<PoolId>,
    pub load_ceiling_pct: Option<u32>,
    pub max_jobs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneCreated {
    pub milestone_id: MilestoneId,
    pub name: String,
    /// The milestone that it comes directly behind. `None` is the end of the
    /// sequence.
    pub after: Option<MilestoneId>,
    pub proceed: Proceed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneStateChanged {
    pub milestone_id: MilestoneId,
    pub from: MilestoneState,
    pub to: MilestoneState,
}

/// The goal is `open` from here on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalCreated {
    pub goal_id: GoalId,
    pub name: String,
    /// Where all of its tasks work.
    pub repo: RepoName,
    pub milestone: MilestoneId,
    pub spec_ids: Vec<SpecItem>,
    pub acceptance: Vec<Criterion>,
    pub exit_check: ExitCheck,
    pub source: GoalSource,
}

/// What an edit of a goal leaves (flow 11 §6.1). A field that is `None` stays as it was. A list
/// is whole, so the log says what the goal is after each event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalChanged {
    pub goal_id: GoalId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_ids: Option<Vec<SpecItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<Vec<Criterion>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_check: Option<ExitCheck>,
    pub source: GoalSource,
}

/// Somebody gives the goal up (F11-J15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalWithdrawn {
    pub goal_id: GoalId,
    pub reason: String,
    pub source: GoalSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCreated {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub title: String,
    pub text: String,
    pub kind: TaskKind,
    /// `None` is the maintenance lane.
    pub goal: Option<GoalId>,
    pub priority: Priority,
    pub footprint: Footprint,
    pub required_tags: Tags,
    pub deps: Vec<Edge>,
    pub needs: Vec<DecisionId>,
    pub source: TaskSource,
    /// On a fix row only: what it repairs.
    pub fix_of: Option<FixOf>,
    /// The rulings that the row exists for (F2-J16).
    pub rulings: Vec<RulingRef>,
    /// The items of `goal` that the row builds (flow 11 §6.2).
    pub covers: Vec<ItemId>,
    /// The goal whose exit check found the fault that the row repairs. It is no link to that
    /// goal, which closed with the fault (F11-J19).
    pub fault_of: Option<GoalId>,
}

/// The edge to `dep` moves to each task of `to`, since `dep` ended without
/// doing the work. An empty `to` removes it (flow 4 §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDepChanged {
    pub task_id: TaskId,
    pub dep: TaskId,
    pub to: Vec<TaskId>,
    pub cause: DepCause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskUnstuck {
    pub task_id: TaskId,
    pub reason: String,
    /// The surgery that it belongs to (F8-J10). `None` on what a core recorded
    /// before it asked for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surgery_id: Option<SurgeryId>,
}

/// A recorded `unstick` that was not placed before its task left the
/// condition it clears. `reason` names the condition that no longer holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskUnstickCancelled {
    pub task_id: TaskId,
    pub reason: String,
}

/// `core task set-priority`. The row sorts by `to` from the next pass on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPriorityChanged {
    pub task_id: TaskId,
    pub from: Priority,
    pub to: Priority,
}

/// `core task drop`. The core answers with the end of the row and its jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDropRequested {
    pub task_id: TaskId,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSet {
    pub scope: StopScope,
    /// A STOP with no end is invalid at write time (§1.6).
    pub until: Timestamp,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopCleared {
    pub scope: StopScope,
}

// ---------- crash loops and surgeries (flow 8 §5, §7) ----------

/// The supervisor gave the core up, because it ended again and again. The marker that
/// `factory-core crash-marker` wrote then, as the next boot records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreCrashLooped {
    /// When the marker was written. It names the crash loop.
    pub failed_at: Timestamp,
    pub core_version: String,
    /// As the supervisor gave it: a number, or the name of a signal.
    pub exit_status: String,
    /// The end of the journal without the lines that can hold a secret. It says in
    /// brackets what is not in it.
    pub journal_tail: String,
}

/// `core surgery open`. The core gives both ids, as it gives a task its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurgeryOpened {
    pub surgery_id: SurgeryId,
    pub reason: String,
    /// The ordinary actions that did not help.
    pub tried: String,
    /// The bug of an earlier surgery for the same fault, when a person named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<TaskId>,
    /// `same_as`, or else the task that the core creates for this surgery.
    pub bug_task: TaskId,
    /// The repository of factory-core, where a new bug goes.
    pub repo: RepoName,
    /// The `failed_at` of the crash loop that it repaired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_loop: Option<Timestamp>,
    /// Those of the others that the same repair ended. A version from before this field
    /// reads the first one alone (J45).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_crash_loops: Vec<Timestamp>,
    #[serde(default, skip_serializing_if = "SurgeryMode::is_commands")]
    pub mode: SurgeryMode,
    /// In the mode `direct`, and in no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<DirectRepair>,
}

impl SurgeryOpened {
    pub fn crash_loops(&self) -> impl Iterator<Item = Timestamp> {
        self.crash_loop
            .into_iter()
            .chain(self.other_crash_loops.iter().copied())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurgeryClosed {
    pub surgery_id: SurgeryId,
    pub outcome: SurgeryOutcome,
    /// Empty when the person said no more.
    pub detail: String,
}

/// `core attempt kill`: a person ends a run that no rule ends (F8-J10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptKillRequested {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub surgery_id: SurgeryId,
    pub reason: String,
}

/// `core host revoke`: the host's token opens nothing from here on, and nothing
/// undoes that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostRevoked {
    pub host_id: HostId,
    /// The user can take a host out without a fault (F8-J23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surgery_id: Option<SurgeryId>,
    pub reason: String,
}

/// Something else showed the fault of an open task, so it gets no task of its
/// own (flow 11 §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEvidenceAdded {
    pub task_id: TaskId,
    pub from: EvidenceFrom,
    pub evidence: Vec<String>,
}

// ---------- the launch queue ----------

/// What holds a waiting row, job or `unstick` changed (flow 4 §6). A launch, a
/// terminal state or `task.unstick_cancelled` ends the wait in the fold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueHeld {
    pub subject: Waiter,
    pub binding: Binding,
}

/// Why the pass stopped launching is another reason than the one on record
/// (flow 4 §6). The numbers are those of this pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillStopped {
    pub idle_reason: IdleReason,
    /// The gate that holds most of the candidates, as it binds the first of
    /// them. `None` for a `shortage`.
    pub binding: Option<Binding>,
    /// How many candidates each gate holds.
    pub held: BTreeMap<BindingKind, u32>,
    /// How many rows and jobs each filter holds.
    pub waiting: BTreeMap<BindingKind, u32>,
    pub live_attempts: u32,
}

// ---------- hosts ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostRegistered {
    pub host_id: HostId,
    pub boot_id: String,
    pub daemon_version: String,
    pub protocol: Protocol,
    pub tags: Tags,
    pub resources: Resources,
    pub properties: HostProperties,
    pub runtimes: Vec<RuntimeInfo>,
    pub running: Vec<RunningAttempt>,
    pub finished: Vec<FinishedAttempt>,
    pub spool: Vec<SpoolCursor>,
    pub last_cmd_seq_applied: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSessionOpened {
    pub host_id: HostId,
    pub session_epoch: u64,
    pub dispositions: Vec<Disposition>,
}

/// J106: the writer has committed the host's spool of `boot_id` through
/// `seq`. Recorded only when it settles a finished attempt that is still
/// waited for ([`crate::State::spool_acked`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSpoolAcked {
    pub host_id: HostId,
    pub boot_id: String,
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostHeartbeat {
    pub host_id: HostId,
    pub load: HostLoad,
    pub runtimes: Vec<RuntimeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCmdAcked {
    pub host_id: HostId,
    pub cmd_seq: u64,
    /// Set when the command was the `Kill` of a stray (refusal 2): the
    /// attempt it named. Commands are not events, so only the session that
    /// sent the command knows this.
    pub kill_of: Option<AttemptRef>,
}

/// `host.suspect`, `host.lost` and `host.recovered`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSilence {
    pub host_id: HostId,
    pub silence_s: i64,
}

// ---------- usage ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSampled {
    pub host_id: HostId,
    pub pool: PoolId,
    #[serde(flatten)]
    pub source: SampleSource,
    pub five_h: UsageWindow,
    pub seven_d: UsageWindow,
    pub sampled_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageProbeDown {
    pub host_id: HostId,
    pub pool: PoolId,
    pub reason: ProbeDownReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageProbeRestarted {
    pub host_id: HostId,
    pub pool: PoolId,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimitHit {
    pub pool: PoolId,
    pub reset_at: Timestamp,
    pub source: LimitSource,
    #[serde(flatten)]
    pub at: AttemptRef,
}

// ---------- dispatch ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobCreated {
    pub job_id: JobId,
    /// `kind` and `task_id`, or `kind`, `subject` and `priority`.
    #[serde(flatten)]
    pub work: Work,
    pub tier: Tier,
    pub limits: Limits,
    pub schema: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptCreated {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub host_id: HostId,
    pub runtime: RuntimeName,
    pub model: String,
    pub reason: AttemptReason,
    /// Whether slow mode counts the start: it was no P0 work, and it finished
    /// nothing that a P0 row waited for (F4-J64).
    pub paced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReservationCharged {
    #[serde(flatten)]
    pub at: AttemptRef,
    /// The task the job links, so the task view sums it (§1.3).
    pub task_id: Option<TaskId>,
    pub host_id: HostId,
    pub class: TaskClass,
    pub size: Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobAssignPending {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub host_id: HostId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReservationReleased {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub cause: ReleaseCause,
    pub peaks: Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobFinished {
    pub job_id: JobId,
    pub outcome: JobOutcome,
}

// ---------- tokens (J100) ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenMintOrdered {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub repo: RepoName,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenMinted {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub repo: RepoName,
    pub permissions: Vec<String>,
    /// Absent in the `dev` credential mode (J105).
    pub expires_at: Option<Timestamp>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRevokeOrdered {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRevoked {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub fingerprint: String,
    pub outcome: RevokeOutcome,
}

/// The daemon's `TokenRequest`: before each push, and under 10 min of expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRequested {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
}

// ---------- the attempt's stream ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptAccepted {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub boot_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptRejected {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub reason: RejectReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptStarted {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub pgid: i32,
    pub pid: i32,
    pub worktree_path: String,
    pub branch: String,
    pub base_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSessionInit {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub session_ref: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeTurn {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub job_seq: u64,
    pub turn_no: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub context_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeToolUse {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub tool: String,
    pub tool_use_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeToolResult {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub tool_use_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeApiError {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub error_type: String,
    pub status: u32,
}

/// A typed limit signal: `system/api_retry` `usage_limit`, or a
/// `rate_limit_event` window that is not `allowed` (J102, J103).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeLimitError {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub window: String,
    /// `None` when the runtime named no reset time: the run is killed, and
    /// the usage feed decides about the pool (J126).
    pub reset_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSampled {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub usage: Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefUpdated {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    /// The task id whose brief the call names (F5-J22).
    pub brief_key: String,
    pub request_id: String,
    pub ops: Vec<BriefOp>,
    pub ts_host: Timestamp,
}

/// An input the core did not apply (J124): a daemon message it could not
/// read, or an input whose pass did not settle. It is recorded in the
/// input's place and under its idempotency key, so a second delivery of the
/// input is a duplicate and not a second try.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRefused {
    /// The event type of the input, or the name of the daemon message.
    pub input: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefUpdateRefused {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub brief_key: String,
    pub request_id: String,
    pub errors: Vec<String>,
}

/// The run is past a budget and is told to hand over (§8.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectiveIssued {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub kind: DirectiveKind,
    pub at_turn: u32,
    pub at_context_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectiveDelivered {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub channel: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptResultResumed {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub errors: Vec<String>,
    pub context_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentStored {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub id: String,
    pub kind: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultReceived {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    /// The typed result as the runtime gave it. The core's own validation is
    /// authoritative, so it is recorded before it is parsed.
    pub payload: Value,
    pub exit: Exit,
    pub totals: Totals,
    pub branch_attestation: Option<BranchAttestation>,
    /// The daemon read the remote, and the branch is not there. With neither
    /// this nor an attestation, nobody knows what the run left (F5-J83).
    pub branch_absent: bool,
    pub result_resumed: bool,
    pub raw_tail_ref: Option<String>,
}

/// The core asks GitHub what is on the task's branch before it applies a
/// `finish` that names none (F5-J83).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchReadOrdered {
    pub task_id: TaskId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub repo: RepoName,
    pub branch: String,
}

/// The answer to a [`BranchReadOrdered`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRead {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub repo: RepoName,
    pub branch: String,
    /// `None`: the repo has no such branch.
    pub head: Option<BranchHead>,
    /// The integration branch lacks what a pull request of the task brought to
    /// another branch (F6-J186). The core does not ask, and it is `false`, while the
    /// branch of the task has unmerged commits: they decide by themselves.
    pub lacks_merged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultApplied {
    #[serde(flatten)]
    pub at: AttemptRef,
    #[serde(flatten)]
    pub outcome: Applied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultRefused {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub refusal: ResultRefusal,
    pub reason: String,
}

/// A judgment of the factory (flow 2 §1.4), recorded in the transaction of
/// the `result.applied` it comes from. Nothing changes or clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgmentRecorded {
    pub judgment_id: JudgmentId,
    pub job_id: JobId,
    #[serde(flatten)]
    pub judged: Judged,
}

/// What was judged and how, per kind of judgment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Judged {
    Review {
        /// The subject of the job, never a word of its result (F6-J24).
        subject: ReviewSubject,
        verdict: ReviewVerdict,
        /// The findings in the order of the result. The id of one is its
        /// place in this list (F2-J23), so the order never changes.
        evidence: Vec<Evidence>,
        /// What the result says of the last verdict, in the order of that
        /// verdict's findings.
        previous: Vec<Answer>,
        reason: String,
    },
    /// What the drafter made of its own recommendation.
    DecisionDraft {
        subject: DraftSubject,
        verdict: Rating,
        reason: Words,
    },
    /// The judging pass of a draft (flow 2 §5).
    DecisionDefault {
        subject: DraftSubject,
        verdict: Agreement,
        /// Of the recommended option. `None` when the pass failed.
        rated: Option<Rating>,
        /// The options of the draft that no later work can undo, by this pass. The
        /// recommended one can be rated so and not stand here (F2-J97).
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        irreversible_options: BTreeSet<OptionId>,
        evidence: WordList,
        reason: Words,
    },
    /// What an investigator found (flow 5 §5.3).
    Investigation {
        subject: Investigated,
        verdict: InvestigationVerdict,
        /// Who carries the plan out. Only a `plan` has it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handoff: Option<Handoff>,
        /// Of deaths: what shows the class of each one. Of a `plan`: its steps. Of
        /// `needs-redesign`: the question that somebody has to decide.
        evidence: WordList,
        reason: Words,
    },
}

/// The verdict of a judging pass. `failed`: its job reached the relaunch cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Agreement {
    Agree,
    Disagree,
    Unsure,
    Failed,
}

/// What an investigator looked into, by its mode (flow 5 §5.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Investigated {
    /// The deaths of a job that reached the relaunch cap.
    Deaths { task_id: TaskId, job_id: JobId },
    /// A pull request of a row that its fix rounds left red.
    Red {
        task_id: TaskId,
        repo: RepoName,
        pr: u64,
        head_sha: String,
    },
}

/// `plan` and `needs-redesign` are of a red pull request, the others of deaths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InvestigationVerdict {
    Plan,
    NeedsRedesign,
    Task,
    Infrastructure,
}

/// Who carries out the plan for a red pull request (flow 5 §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Handoff {
    /// The next fix round.
    Fixer,
    /// The investigator did, and pushed it.
    #[serde(rename = "self")]
    Itself,
}

/// What the rules read of a [`Judged::Review`].
#[derive(Debug, Clone, Copy)]
pub struct JudgedReview<'a> {
    pub subject: &'a ReviewSubject,
    pub verdict: ReviewVerdict,
    pub evidence: &'a [Evidence],
}

impl Judged {
    /// `None` for a judgment of another kind.
    #[must_use]
    pub fn review(&self) -> Option<JudgedReview<'_>> {
        match self {
            Self::Review {
                subject,
                verdict,
                evidence,
                ..
            } => Some(JudgedReview {
                subject,
                verdict: *verdict,
                evidence,
            }),
            Self::DecisionDraft { .. }
            | Self::DecisionDefault { .. }
            | Self::Investigation { .. } => None,
        }
    }
}

impl Judged {
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::Review { reason, .. } => reason,
            Self::DecisionDraft { reason, .. }
            | Self::DecisionDefault { reason, .. }
            | Self::Investigation { reason, .. } => reason,
        }
    }
}

impl JudgmentRecorded {
    /// The findings with their ids. Only a review has any.
    pub fn findings(&self) -> impl Iterator<Item = (FindingId, &Evidence)> {
        let review = self.judged.review();
        let evidence = review.map_or(&[][..], |review| review.evidence);
        evidence.iter().zip(1..).map(|(finding, place)| {
            let judgment_id = self.judgment_id;
            (FindingId { judgment_id, place }, finding)
        })
    }
}

/// A finding of a review as the record keeps it (flow 2 §1.4): the finding of
/// the result, with what the core made of its `repeats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub file: String,
    pub line: Option<u32>,
    pub what: String,
    pub why: String,
    pub way_out: String,
    pub blocking: bool,
    #[serde(flatten)]
    pub repeats: Option<Repeats>,
}

/// What a review says of one finding of the last verdict (flow 2 §1.4). Of
/// several answers to one finding, this is the first that says "not fixed", or
/// else the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// The core's own id of the finding.
    pub finding: String,
    pub fixed: bool,
    pub why: String,
}

/// The old finding that a finding says it brings back (flow 5 §5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeats {
    /// The id of a finding of the last verdict.
    #[serde(rename = "repeats")]
    Known(String),
    /// What the result names, and the last verdict does not have: escaped and
    /// cut (F5-J46).
    #[serde(rename = "repeats_unknown")]
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeathReported {
    pub host_id: HostId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub cause: Cause,
    pub exit: Exit,
    pub limit_reset_at: Option<Timestamp>,
    pub schema_errors: Vec<String>,
    pub wip_push: Option<BranchAttestation>,
    pub raw_tail_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptKillOrdered {
    #[serde(flatten)]
    pub at: AttemptRef,
    /// The host the `Kill` goes to. For `superseded` it is the host that
    /// answered for an attempt it does not hold (refusal 2).
    pub host_id: HostId,
    pub reason: KillReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeathClassified {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub cause: Cause,
    pub attested_by: AttestedBy,
    pub counted: bool,
    /// The backoff end of a job that waits in the launch queue itself. A
    /// task's row keeps its own in `queued.not_before`.
    pub next_attempt_at: Option<Timestamp>,
}

/// Deaths of a task's job that an investigator put down to the infrastructure
/// (flow 5 §5.3). They count no longer, and the job goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeathsExcused {
    pub task_id: TaskId,
    pub job_id: JobId,
    pub judgment_id: JudgmentId,
    pub excused: Vec<ExcusedDeath>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcusedDeath {
    pub attempt: u32,
    /// What the investigator says it was. The cause that the core classified
    /// stays with the attempt.
    pub cause: Cause,
}

/// `core judgment flag`. It changes no state but the record (flow 2 §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgmentFlagged {
    pub judgment_id: JudgmentId,
    pub reason: Words,
    pub by: Person,
}

// ---------- decisions (flow 2 §10) ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRaised {
    pub decision_id: DecisionId,
    pub source: DecisionSource,
    pub subject: Option<DecisionSubject>,
    /// The repo of the row that raised it, or of the goal, which its drafter and its judge
    /// read (F2-J27).
    pub repo: RepoName,
    pub question: Words,
    pub context: Words,
    pub options_seen: WordList,
    pub raised_by: Option<AttemptRef>,
    /// The task that the first draft is to be held on.
    pub held_until: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRedraft {
    pub decision_id: DecisionId,
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionPosted {
    pub decision_id: DecisionId,
    pub draft_no: u32,
    pub job_id: JobId,
    pub entry: BoundedEntry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionDefaulted {
    pub decision_id: DecisionId,
    pub draft_no: u32,
    pub option_id: OptionId,
    /// The judging pass that agreed. `None` for an `easy` option.
    pub judgment_id: Option<JudgmentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionAnswered {
    pub decision_id: DecisionId,
    pub draft_no: u32,
    pub option_id: OptionId,
    pub note: Option<Words>,
    /// The fold does not read the actor of the event, and a rule needs it
    /// (F2-J27).
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionCarried {
    pub decision_id: DecisionId,
    pub ruling_no: u32,
    pub option_id: OptionId,
    pub carried_by: CarriedBy,
    /// The tasks that undo the ruling that this one replaced.
    pub revert_tasks: Vec<TaskId>,
    pub copies: Vec<CopiedTask>,
}

/// A task that ran with a replaced ruling, and that the option of the ruling did not make.
/// The copy does its work once more under the new option (flow 2 §7.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopiedTask {
    pub task_id: TaskId,
    pub copy_of: TaskId,
    /// Where the original stood: paused, or else queued.
    pub state: TaskState,
}

/// `core decision steer`: "could we do X instead?" (flow 2 §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionSteered {
    pub decision_id: DecisionId,
    pub proposal: Words,
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionDeferred {
    pub decision_id: DecisionId,
    pub until: TaskId,
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionHeld {
    pub decision_id: DecisionId,
    pub until: TaskId,
    pub cause: HoldCause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionReleased {
    pub decision_id: DecisionId,
    /// The task that it was held on.
    pub trigger: TaskId,
    pub outcome: ReleaseOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionMarked {
    pub decision_id: DecisionId,
    pub reason: Words,
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionWithdrawn {
    pub decision_id: DecisionId,
    pub reason: Words,
    pub by: Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionClosed {
    pub decision_id: DecisionId,
    #[serde(flatten)]
    pub closed_as: ClosedAs,
}

// ---------- tasks ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStateChanged {
    pub task_id: TaskId,
    pub from: TaskState,
    pub to: TaskState,
    pub cause: TransitionCause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPrLinked {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPrUnlinked {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub number: u64,
    pub reason: UnlinkReason,
}

// ---------- landing (flow 6) ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSettingsApplied {
    pub repo: RepoName,
    pub ruleset: String,
    pub required_checks: Vec<String>,
    pub auto_delete_branches: bool,
    /// Whether the merge queue could be enabled (flow 6 §3).
    pub merge_queue: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrOpenRequested {
    pub task_id: TaskId,
    #[serde(flatten)]
    pub at: AttemptRef,
    pub repo: RepoName,
    pub branch: String,
    pub head_sha: String,
}

/// `pr.opened` and `pr.updated`: the read-back of a PR intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrReadBack {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub number: u64,
    pub head_sha: String,
}

/// The head that a run of a fix row left on the pull request of another row,
/// as its daemon read it on the remote (flow 6 §2, J93).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrHeadAttested {
    #[serde(flatten)]
    pub pr: PrRef,
    pub head_sha: String,
    #[serde(flatten)]
    pub at: AttemptRef,
}

/// The GitHub observation of flow 6 §1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrObserved {
    pub repo: RepoName,
    pub pr: u64,
    pub head_sha: String,
    pub base: String,
    pub state: PrState,
    pub draft: bool,
    pub mergeable: Mergeable,
    /// `Unknown` in an observation stored before v4.
    pub merge_state: MergeState,
    pub checks: Vec<Check>,
    /// Whether auto-merge is enabled. GitHub names no head for it: once
    /// enabled, it merges whichever head turns green (J125).
    pub auto_merge: bool,
    pub queue_entry: Option<QueueEntry>,
    /// `Unknown` in an observation stored before v5.
    pub last_removal: LastRemoval,
    pub merge_commit_sha: Option<String>,
    /// Every path that the PR touches, sorted, the old path of a renamed file
    /// included, or `None` when the list is not known to be complete (F6-J22).
    /// `None` means that the PR may change any file of its repo, and never
    /// that it changes none.
    pub changed_files: Option<Vec<String>>,
    /// When the core asked GitHub, not when the answer came: whatever the
    /// core did before that time, the answer shows (F6-J62).
    pub observed_at: Timestamp,
}

impl PrObserved {
    /// Whether GitHub could merge the head now, or `None` when it does not say
    /// (F6-J90). `UNSTABLE` with a check that still runs is a no: GitHub says
    /// it too of a head whose code scanning rule waits for the scan.
    #[must_use]
    pub fn could_merge(&self) -> Option<bool> {
        match self.merge_state {
            MergeState::Clean | MergeState::HasHooks => Some(true),
            MergeState::Unstable => Some(self.checks.iter().all(|c| c.conclusion.is_some())),
            MergeState::Blocked | MergeState::Behind | MergeState::Dirty | MergeState::Draft => {
                Some(false)
            }
            MergeState::Unknown => None,
        }
    }

    /// Whether the answer says nothing that `last` did not say. What it leaves
    /// out is no news (F6-J121).
    #[must_use]
    pub fn repeats(&self, last: &Self) -> bool {
        let mut seen = self.clone();
        seen.observed_at = last.observed_at;
        if seen.merge_state == MergeState::Unknown {
            seen.merge_state = last.merge_state;
        }
        seen.last_removal.fill_from(&last.last_removal);
        seen == *last
    }

    #[must_use]
    pub fn pr_ref(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.pr,
        }
    }
}

/// A tracked PR that one poll could not read, while the rest of the poll
/// read (F6-J17). `reason` is GitHub's message, or the core's own words when
/// the answer held no such PR or one of a shape the core does not read
/// (F6-J19).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrUnreadable {
    pub repo: RepoName,
    pub pr: u64,
    pub reason: String,
}

/// The checks that the rules in force on the integration branch require, as
/// one poll read them whole (F6-J64).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesObserved {
    pub repo: RepoName,
    pub required_checks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRunObserved {
    pub repo: RepoName,
    pub branch: String,
    pub head_sha: String,
    pub workflow: String,
    pub conclusion: Conclusion,
    pub run_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhPoll {
    pub repo: RepoName,
    pub polled_at: Timestamp,
    pub rate_remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhRateLimited {
    pub repo: RepoName,
    pub status: u32,
    pub retry_after_s: Option<u32>,
    pub until: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanderPrecheckRefused {
    pub pr: PrRef,
    pub head_sha: String,
    pub rule: PrecheckRule,
    pub binding_fact: String,
}

/// `lander.arm_requested` and its read-back `lander.armed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanderArm {
    pub pr: PrRef,
    pub head_sha: String,
}

/// `lander.disarm_requested`: the core turns auto-merge off and takes the head out
/// of the merge queue.
/// `head_sha` is the PR's head when the core asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanderDisarm {
    pub pr: PrRef,
    pub head_sha: String,
    pub reason: DisarmReason,
}

/// `lander.disarmed`: the read-back, with what became of an entry in the merge
/// queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanderDisarmed {
    #[serde(flatten)]
    pub disarm: LanderDisarm,
    pub entry: EntryAtDisarm,
}

/// Whether a removal that GitHub names after a disarm can be the core's own
/// (F6-J185).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryAtDisarm {
    /// The core took an entry out.
    TakenOut,
    /// There was none, and the core took none out.
    NotThere,
    /// There was none, but an earlier try can have taken one out before it failed
    /// or the core stopped.
    NotKnown,
}

/// `pr.close_requested`: the row of the PR ended without merging it (F6-J14).
/// `head_sha` is the PR's head when the core asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrClose {
    pub task_id: TaskId,
    pub repo: RepoName,
    pub number: u64,
    pub head_sha: String,
    pub reason: CloseReason,
}

impl PrClose {
    #[must_use]
    pub fn pr_ref(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.number,
        }
    }
}

/// `pr.closed`: its read-back, with the head that GitHub closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrClosed {
    #[serde(flatten)]
    pub close: PrClose,
    /// The merge, when GitHub merged the PR first: the core closed nothing
    /// then (F6-J41).
    pub merge_commit_sha: Option<String>,
}

/// `review.status_requested` and its read-back `review.status_posted`: the
/// core's verdict as the commit status `review` (F6-J28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewStatus {
    pub repo: RepoName,
    pub pr: u64,
    /// The commit that gets the status: the head, or the merge queue's own.
    pub sha: String,
    /// The head that was judged.
    pub head_sha: String,
    pub state: StatusState,
    pub judgment_id: JudgmentId,
}

impl ReviewStatus {
    #[must_use]
    pub fn pr_ref(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.pr,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRequested {
    #[serde(flatten)]
    pub of: CleanupOf,
    pub host_id: HostId,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupDone {
    #[serde(flatten)]
    pub of: CleanupOf,
    pub host_id: HostId,
    pub removed: Vec<String>,
    pub kept: Vec<KeptPath>,
}

/// `effect.failed`: one try of an effect failed (F6-J36). The effect runner
/// measures both numbers, since the core's clock has no finer grain than a
/// tick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectFailed {
    pub effect: Effect,
    /// How many of its last tries in a row GitHub refused; 0 when this one
    /// failed another way.
    pub refusals: u32,
    /// Since its first failure with no success after it.
    pub failing_s: u32,
    pub reason: String,
}

/// `effect.given_up`: the outbox owes the effect no more, until the core
/// starts again or an operator asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectGivenUp {
    pub effect: Effect,
}

/// `effect.retried`: an operator has every given-up effect tried again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectRetried {
    pub reason: String,
}
