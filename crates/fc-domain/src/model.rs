//! The closed sets and value objects of flows 1, 5 and 6. Events carry them
//! and the state keeps them, so each is defined once here.
//!
//! Enums hold the full closed set the flows name, also where the skeleton has
//! no rule that produces a variant: the daemon may report it, and the MWE adds
//! the rules.

use crate::ids::{
    AttemptRef, Bp, HostId, PoolId, PrRef, RepoName, RuntimeName, Size, Tags, TaskId, Timestamp,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------- tasks (flow 1) ----------

/// §1.1: one state per row, with its structured fields beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum TaskState {
    /// `not_before` is the backoff end (`next_attempt_at`): the row is not
    /// eligible before it.
    Queued {
        not_before: Option<Timestamp>,
    },
    Running,
    /// A user hold. No skeleton rule enters it.
    Paused {
        reason: String,
    },
    Blocked {
        reason: BlockedReason,
    },
    Done {
        finished_by: Option<TaskId>,
    },
    Dropped {
        reason: DropReason,
    },
}

impl TaskState {
    pub const QUEUED: Self = Self::Queued { not_before: None };

    #[must_use]
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Dropped { .. })
    }
}

/// §1.1: every `blocked` carries a reason with a defined exit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BlockedReason {
    RelaunchCap,
    NotReproducible { check: HoldCheck },
    Duplicate { of: TaskId },
    Redesign,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DropReason {
    DuplicateOf { task_id: TaskId },
    User,
}

/// The check or test a `not-reproducible` hold records (flow 5 §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldCheck {
    pub kind: HoldCheckKind,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldCheckKind {
    CiJob,
    Test,
}

/// Why a task changed state: the row of flow 1 §2 that fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransitionCause {
    Dispatch,
    Relaunch,
    Rejected,
    PrClosed,
    RelaunchCap,
    Hold,
    Duplicate,
    Unstick,
    Finish,
    FinishedBy,
    PrsMerged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Priority {
    P0,
    P1,
    P2,
    P3,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    pub files: Vec<String>,
    pub area: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TaskSource {
    /// `core task add`: an input.
    Cli,
    /// An entry of a result's `follow_ups`: a decision of the core.
    FollowUp { parent: TaskId },
    /// The follow-up of a `finish-needs-decision` result (Q1).
    NeedsDecision { parent: TaskId },
}

// ---------- jobs and attempts (flow 5) ----------

/// The job kinds the skeleton runs. The MWE adds `fixer`, `investigator` and
/// `exit-check`, each with its tier, size and wall cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobKind {
    Worker,
}

/// §1.10: capability tiers. The tier → (runtime, model) map is user config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    Mechanical,
    Standard,
    Complex,
    Frontier,
}

impl JobKind {
    /// The fixed kind → tier map (J5).
    #[must_use]
    pub fn tier(self) -> Tier {
        match self {
            Self::Worker => Tier::Standard,
        }
    }
}

/// One (runtime, model) choice of a tier, and the usage pool its runs draw on.
/// `pool: None` is a runtime with no usage window, such as a test runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeChoice {
    pub runtime: RuntimeName,
    pub model: String,
    pub pool: Option<PoolId>,
}

/// The user's runtime config in force for a core boot. Recorded in
/// `core.booted`, so a replay places with the config the core had.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreConfig {
    /// Per tier, the choices in the user's order (flow 5 §2.1 step 4).
    pub tiers: BTreeMap<Tier, Vec<RuntimeChoice>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub turn_budget: u32,
    pub turn_ceiling: u32,
    pub token_budget: u64,
    pub token_ceiling: u64,
    pub result_resume_max_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    Active,
    Succeeded,
    Failed,
    Cancelled,
}

/// Why an attempt was created (flow 5 §9, `attempt.created`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttemptReason {
    First,
    Relaunch,
    Checkpoint,
    CoreRestart,
    Infra,
    Rejected,
    Unstick,
}

/// §1.3: (job kind, area, sorted required tags). Peaks are sampled per class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskClass {
    pub kind: JobKind,
    pub area: String,
    pub tags: Tags,
}

/// The closed set of death causes (flow 5 §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    Usage,
    HostLost,
    RuntimeDropped,
    Network,
    CoreRestart,
    Cancelled,
    Checkpoint,
    InvalidResult,
    BudgetExceeded,
    Unknown,
}

impl Cause {
    /// §7.3: only these count toward `RELAUNCH_MAX`.
    #[must_use]
    pub fn counts(self) -> bool {
        matches!(
            self,
            Self::InvalidResult | Self::BudgetExceeded | Self::Unknown
        )
    }

    /// J78: the attested infrastructure causes.
    #[must_use]
    pub fn is_infrastructure(self) -> bool {
        matches!(
            self,
            Self::Usage | Self::HostLost | Self::RuntimeDropped | Self::Network | Self::CoreRestart
        )
    }
}

/// Which structured signal attests a death's cause (Q2: never a log scan).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttestedBy {
    Core,
    Daemon,
    /// A typed `LimitError` in the attempt's stream.
    Runtime,
    /// The typed result's `outcome: checkpoint`.
    Result,
    /// The usage-feed check of §7.2.
    FeedCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KillReason {
    CoreRestart,
    Cancelled,
    BudgetExceeded,
    HungIdle,
    HungWall,
    Superseded,
    UsageLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RejectReason {
    RuntimeUnavailable,
    DiskFull,
    Capacity,
    WorktreeFailed,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseCause {
    Ended,
    Dead,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerOutcome {
    Finish,
    Checkpoint,
    Hold,
    FinishNeedsDecision,
}

/// Why the core refused a result it received (refusals 7 and flow 6 refusal 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResultRefusal {
    Schema,
    UnattestedHead,
    UnknownTask,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub runtime_subtype: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub turns: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// The runtime's own estimate, in millionths of a US dollar. No rule reads it.
    pub cost_usd_micros: u64,
}

/// The daemon's `git ls-remote` read of a branch after the run (F5-J13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchAttestation {
    pub repo: RepoName,
    pub branch: String,
    pub remote_head_sha: String,
    pub read_at: Timestamp,
}

// ---------- hosts ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostState {
    /// Known from `core host add`; no daemon has registered yet.
    Enrolled,
    Online,
    Suspect,
    Lost,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub major: u32,
    pub minor: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources {
    pub cores: u32,
    pub ram_mb: u64,
    pub disk_gb_free: u64,
    pub disk_gb_total: u64,
}

impl Resources {
    /// What reservations are admitted against: all cores and RAM, and the
    /// disk that was free when the daemon registered.
    #[must_use]
    pub fn capacity(self) -> Size {
        Size {
            cores_milli: self.cores.saturating_mul(1_000),
            ram_mb: self.ram_mb,
            disk_mb: self.disk_gb_free.saturating_mul(1_024),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProperties {
    pub load_ceiling_pct: Option<u32>,
    pub max_jobs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub runtime: RuntimeName,
    pub version: String,
    pub available: bool,
    pub slots: u32,
    pub probe_detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAttempt {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub pgid: i32,
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpoolCursor {
    pub boot_id: String,
    pub last_seq: u64,
}

/// An attempt whose process has ended and whose `Result` or `Death` is in
/// the daemon's spool at `(boot_id, seq)`, not yet acked (J106).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishedAttempt {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub boot_id: String,
    pub seq: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLoad {
    pub cores_used_milli: u32,
    pub ram_used_mb: u64,
    pub disk_gb_free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DispositionAction {
    Kill,
    Adopt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disposition {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub action: DispositionAction,
}

// ---------- usage ----------

/// One window of a usage sample: 5 h or 7 d (§1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageWindow {
    pub used: Bp,
    pub resets_at: Option<Timestamp>,
}

/// Where a usage sample came from (J102).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case")]
pub enum SampleSource {
    Probe,
    JobStream {
        #[serde(flatten)]
        at: AttemptRef,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeDownReason {
    Gone,
    NoRefresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitSource {
    Runtime,
    FeedCheck,
}

/// §1.14, evaluated in this order: `stop`, `stale`, `judge`, `ok`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PoolState {
    Stop,
    Stale,
    Judge,
    Ok,
}

impl PoolState {
    /// Whether the pool admits a new standard-tier job. `stale` is a hard
    /// fail for every priority, P0 included.
    #[must_use]
    pub fn admits(self) -> bool {
        matches!(self, Self::Ok | Self::Judge)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RevokeOutcome {
    Revoked,
    Failed,
    /// The `dev` credential mode: revoking would log the user out (J105).
    Skipped,
}

// ---------- STOP ----------

/// The scopes of a STOP the skeleton reads (§1.6). Flow 3 adds the scopes by
/// host tag, area and task class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StopScope {
    /// Blocks launches from the launch queue.
    Hard,
    /// Holds arming (flow 6 §4, P5).
    Landing,
}

// ---------- landing (flow 6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LandingState {
    Open,
    Green,
    Refused,
    Armed,
    Queued,
    Merged,
    Red,
    QueueFailed,
    Conflict,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    Unknown,
}

/// The conclusion of a completed check run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conclusion {
    Success,
    Skipped,
    Neutral,
    Failure,
    Cancelled,
    TimedOut,
    ActionRequired,
    Stale,
    StartupFailure,
}

impl Conclusion {
    /// Success, skipped and neutral pass, following GitHub's rule for
    /// required checks (F6-J4).
    #[must_use]
    pub fn passes(self) -> bool {
        matches!(self, Self::Success | Self::Skipped | Self::Neutral)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub required: bool,
    /// `None` while the newest run of the check has not completed.
    pub conclusion: Option<Conclusion>,
    pub run_id: Option<u64>,
}

/// Why the core turns auto-merge off on a PR (flow 6 §5, J125).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisarmReason {
    /// The head is no longer the one the core armed.
    HeadMoved,
    /// A live attempt holds the PR and may push a head nobody attested.
    LiveAttempt,
    /// Auto-merge is on with no arm of the core behind it.
    NotArmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub state: String,
}

/// The pre-check rules of flow 6 §4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrecheckRule {
    P1,
    P2,
    P3,
    P4,
    P5,
    P6,
    P7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnlinkReason {
    ClosedUnmerged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptPath {
    pub path: String,
    pub reason: String,
}

// ---------- alerts ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertKind {
    InfraRequeues,
    Unfittable,
    HostRejected,
    UsageStale,
    RelaunchCap,
    PrRed,
    PrConflict,
    PrQueueFailed,
    PrUnreadable,
    IntegrationRed,
    CleanupKept,
    GithubStale,
    StartDeadline,
    InputRefused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Subject {
    Task { task_id: TaskId },
    Host { host_id: HostId },
    Pool { pool: PoolId },
    Pr { pr: PrRef },
    Repo { repo: RepoName },
    Core,
}

impl AlertKind {
    /// Whether the alert stands for a condition that holds over time and is
    /// cleared when it ends (`rules/alerts.rs`). The others report one
    /// occurrence and stay.
    #[must_use]
    pub fn clears(self) -> bool {
        match self {
            Self::Unfittable
            | Self::UsageStale
            | Self::PrRed
            | Self::PrConflict
            | Self::PrQueueFailed
            | Self::PrUnreadable
            | Self::IntegrationRed
            | Self::CleanupKept
            | Self::GithubStale => true,
            Self::InfraRequeues
            | Self::HostRejected
            | Self::RelaunchCap
            | Self::StartDeadline
            | Self::InputRefused => false,
        }
    }
}

/// A UI alert. `detail` names the instance of the condition, such as a head
/// sha, so one condition raises one alert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub kind: AlertKind,
    pub subject: Subject,
    pub detail: String,
}

// ---------- briefs (§1.15, flow 5 §6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BriefOpKind {
    Set,
    Append,
    Replace,
}

/// One op of a `brief_update` call, as the daemon sent it. The core checks
/// the field and the value's shape when it folds the call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefOp {
    pub op: BriefOpKind,
    pub field: String,
    pub value: serde_json::Value,
}
