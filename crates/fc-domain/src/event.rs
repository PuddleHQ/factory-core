//! The event envelope and the catalogue of event types.
//!
//! An event serialises as `{type, version, payload}`. A changed type gets a
//! new version and an upcaster per step, so stored payloads are never
//! rewritten (D-f1, J85).

use crate::ids::{Actor, Timestamp};
use crate::model::{Alert, DepCause, TaskSource};
use crate::payload::{
    AttachmentStored, AttemptAccepted, AttemptCreated, AttemptKillOrdered, AttemptKillRequested,
    AttemptRejected, AttemptResultResumed, AttemptStarted, BranchRead, BranchReadOrdered,
    BranchRunObserved, BriefUpdateRefused, BriefUpdated, CleanupDone, CleanupRequested, CoreBooted,
    CoreCrashLooped, DeathClassified, DeathReported, DeathsExcused, DecisionAnswered,
    DecisionCarried, DecisionClosed, DecisionDefaulted, DecisionDeferred, DecisionHeld,
    DecisionMarked, DecisionPosted, DecisionRaised, DecisionRedraft, DecisionReleased,
    DecisionSteered, DecisionWithdrawn, DirectiveDelivered, DirectiveIssued, EffectFailed,
    EffectGivenUp, EffectRetried, FillStopped, GhPoll, GhRateLimited, GoalChanged, GoalCreated,
    GoalWithdrawn, HostCmdAcked, HostEnrolled, HostHeartbeat, HostRegistered, HostRevoked,
    HostSessionOpened, HostSilence, HostSpoolAcked, InputRefused, JobAssignPending, JobCreated,
    JobFinished, JudgmentFlagged, JudgmentRecorded, LanderArm, LanderDisarm, LanderDisarmed,
    LanderPrecheckRefused, MilestoneCreated, MilestoneStateChanged, PrClose, PrClosed,
    PrHeadAttested, PrObserved, PrOpenRequested, PrReadBack, PrUnreadable, QueueHeld, RepoEnrolled,
    RepoSettingsApplied, ReservationCharged, ReservationReleased, ResourceSampled, ResultApplied,
    ResultReceived, ResultRefused, ReviewStatus, RulesObserved, RuntimeApiError, RuntimeLimitError,
    RuntimeSessionInit, RuntimeToolResult, RuntimeToolUse, RuntimeTurn, StopCleared, StopSet,
    SurgeryClosed, SurgeryOpened, TaskCreated, TaskDepChanged, TaskDropRequested,
    TaskEvidenceAdded, TaskPrLinked, TaskPrUnlinked, TaskPriorityChanged, TaskStateChanged,
    TaskUnstickCancelled, TaskUnstuck, TickClock, TokenMintOrdered, TokenMinted, TokenRequested,
    TokenRevokeOrdered, TokenRevoked, UsageLimitHit, UsageProbeDown, UsageProbeRestarted,
    UsageSampled,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;

/// One row of the event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Global and gap-free: the replay order.
    pub seq: u64,
    /// The core's clock at the append. Rules never read it; they read the
    /// latest `tick.clock`.
    pub recorded_at: Timestamp,
    pub actor: Actor,
    pub idem_key: Option<String>,
    pub body: EventBody,
}

/// Whether an event records something from outside the core or something the
/// core decided. A replay refolds the inputs and recomputes the decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Input,
    Decision,
}

/// The stored shape of an event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    #[serde(rename = "type")]
    pub event_type: String,
    pub version: u32,
    pub payload: Value,
}

#[derive(Debug)]
pub enum DecodeError {
    UnknownType(String),
    /// The stored version is newer than this code knows.
    FutureVersion {
        event_type: String,
        version: u32,
        current: u32,
    },
    /// No upcaster leads from the stored version to the next.
    NoUpcaster {
        event_type: String,
        from_version: u32,
    },
    Payload {
        event_type: String,
        source: serde_json::Error,
    },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType(t) => write!(f, "unknown event type {t:?}"),
            Self::FutureVersion {
                event_type,
                version,
                current,
            } => {
                write!(
                    f,
                    "{event_type} v{version} is newer than this code's v{current}"
                )
            }
            Self::NoUpcaster {
                event_type,
                from_version,
            } => {
                write!(f, "no upcaster for {event_type} from v{from_version}")
            }
            Self::Payload { event_type, source } => {
                write!(f, "{event_type} payload does not decode: {source}")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// One version step of one event type: the older payload in, the next
/// version's payload out.
pub struct Upcaster {
    pub event_type: &'static str,
    pub from_version: u32,
    pub apply: fn(Value) -> Value,
}

/// The upcasters in force.
const UPCASTERS: &[Upcaster] = &[
    // J106: a v1 `Register` could not name a finished attempt.
    Upcaster {
        event_type: "host.registered",
        from_version: 1,
        apply: |old| with_field(old, "finished", Value::Array(Vec::new())),
    },
    // J126: v1 always had a `reset_at`; in v2 it may be null. Every v1
    // payload is a v2 payload.
    Upcaster {
        event_type: "runtime.limit_error",
        from_version: 1,
        apply: |old| old,
    },
    // J125: v1 named a head auto-merge was "pinned" to. GitHub pins none,
    // so v2 records only whether auto-merge is on.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 1,
        apply: |mut old| {
            if let Some(auto_merge) = old.get_mut("auto_merge") {
                *auto_merge = Value::Bool(!auto_merge.is_null());
            }
            old
        },
    },
    // F6-J22: v2 recorded neither the paths that the PR changes nor the
    // commit of its queue entry. In v3 both may be unknown. Every v2 payload
    // is a v3 payload.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 2,
        apply: |old| old,
    },
    // F6-J90: v3 did not record whether GitHub could merge the head.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 3,
        apply: |old| with_field(old, "merge_state", Value::String("unknown".into())),
    },
    // F6-J120: v4 did not record the last removal from the merge queue.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 4,
        apply: |old| with_field(old, "last_removal", Value::String("unknown".into())),
    },
    // F6-J183: v5 did not record which checks failed in the queue.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 5,
        apply: |mut old| {
            if let Some(Value::Object(removed)) = old.pointer_mut("/last_removal/removed") {
                removed.insert("failed".into(), Value::Array(Vec::new()));
            }
            old
        },
    },
    // F6-J193: v6 did not record when the queue entry came. In v7 that may be
    // unknown. Every v6 payload is a v7 payload.
    Upcaster {
        event_type: "gh.pr_observed",
        from_version: 6,
        apply: |old| old,
    },
    // F6-J185: v1 did not say whether the disarm took an entry out. The core
    // took each removal after it for its own.
    Upcaster {
        event_type: "lander.disarmed",
        from_version: 1,
        apply: |old| with_field(old, "entry", Value::String("taken-out".into())),
    },
    // A v1 job always linked a task and was a worker; in v2 a job has a
    // task or a subject. Every v1 payload is a v2 payload.
    Upcaster {
        event_type: "job.created",
        from_version: 1,
        apply: |old| old,
    },
    // F4-J64: v1 was from before the pace. Slow mode counts it, also when it was
    // P0 work, which is over after 30 min.
    Upcaster {
        event_type: "attempt.created",
        from_version: 1,
        apply: |old| with_field(old, "paced", Value::Bool(true)),
    },
    // The `task_id` of a v1 reservation is always set; in v2 it is null for
    // a job without a task. Every v1 payload is a v2 payload.
    Upcaster {
        event_type: "reservation.charged",
        from_version: 1,
        apply: |old| old,
    },
    // A v1 result was a worker's; v2 names the kind beside its outcome.
    Upcaster {
        event_type: "result.applied",
        from_version: 1,
        apply: |old| with_field(old, "kind", Value::String("worker".into())),
    },
    // v1 kept no backoff end: a task's row has it. v2 has one for a job
    // that waits in the launch queue itself.
    Upcaster {
        event_type: "death.classified",
        from_version: 1,
        apply: |old| with_field(old, "next_attempt_at", Value::Null),
    },
    // v1 did not say which command it acked.
    Upcaster {
        event_type: "host.cmd_acked",
        from_version: 1,
        apply: |old| with_field(old, "kill_of", Value::Null),
    },
    // F5-J38: the rules of a v1 boot had no version yet. They count as 1.
    Upcaster {
        event_type: "core.booted",
        from_version: 1,
        apply: |old| with_field(old, "rules_version", Value::from(1)),
    },
    // F5-J83: v1 did not tell a branch that is not there from a failed read.
    Upcaster {
        event_type: "result.received",
        from_version: 1,
        apply: |old| with_field(old, "branch_absent", Value::Bool(false)),
    },
    // F6-J186: v1 did not look for work that was merged into another branch.
    Upcaster {
        event_type: "branch.read",
        from_version: 1,
        apply: |old| with_field(old, "lacks_merged", Value::Bool(false)),
    },
    // F6-J31: a v1 cleanup was always a task's; in v2 it is a task's or a
    // job's. Every v1 payload is a v2 payload.
    Upcaster {
        event_type: "cleanup.requested",
        from_version: 1,
        apply: |old| old,
    },
    Upcaster {
        event_type: "cleanup.done",
        from_version: 1,
        apply: |old| old,
    },
    // F5-J46: a finding of v2 can name the old finding that it repeats, and
    // the record keeps the answers to the last verdict. A v1 core read no
    // answer.
    Upcaster {
        event_type: "judgment.recorded",
        from_version: 1,
        apply: |mut old| {
            if let Some(fields) = old.as_object_mut() {
                fields.insert("previous".into(), Value::Array(Vec::new()));
            }
            old
        },
    },
    // F4-J19: a v1 dep was a task id, and waited until the task was `done`.
    Upcaster {
        event_type: "task.created",
        from_version: 1,
        apply: |mut old| {
            for dep in old
                .get_mut("deps")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                *dep = serde_json::json!({"task_id": dep.take(), "until": "done"});
            }
            old
        },
    },
    // J79, F2-J16: no v2 row repaired the pull request of another one, and none
    // came from a ruling.
    Upcaster {
        event_type: "task.created",
        from_version: 2,
        apply: |old| {
            let old = with_field(old, "fix_of", Value::Null);
            with_field(old, "rulings", Value::Array(Vec::new()))
        },
    },
    // Flow 11: no v3 row was planned for a goal or came from an exit check.
    Upcaster {
        event_type: "task.created",
        from_version: 3,
        apply: |old| {
            let old = with_field(old, "covers", Value::Array(Vec::new()));
            with_field(old, "fault_of", Value::Null)
        },
    },
    // F4-J8: v1 had the scopes `hard` and `landing`, which v2 stores in the
    // same way. v3 added `repairs` (F4-J84). The version tells older code that
    // it cannot read the others.
    Upcaster {
        event_type: "stop.set",
        from_version: 1,
        apply: |old| old,
    },
    Upcaster {
        event_type: "stop.set",
        from_version: 2,
        apply: |old| old,
    },
    Upcaster {
        event_type: "stop.cleared",
        from_version: 1,
        apply: |old| old,
    },
    Upcaster {
        event_type: "stop.cleared",
        from_version: 2,
        apply: |old| old,
    },
    // Flow 2 §7: no v1 ruling replaced another one.
    Upcaster {
        event_type: "decision.carried",
        from_version: 1,
        apply: |old| {
            let old = with_field(old, "revert_tasks", Value::Array(Vec::new()));
            with_field(old, "copies", Value::Array(Vec::new()))
        },
    },
];

fn with_field(mut payload: Value, name: &str, value: Value) -> Value {
    if let Value::Object(fields) = &mut payload {
        fields.insert(name.to_owned(), value);
    }
    payload
}

macro_rules! catalogue {
    ($( $kind:ident $name:literal v $version:literal => $variant:ident($payload:ty), )*) => {
        /// Every event type of the skeleton.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum EventBody {
            $( $variant($payload), )*
        }

        impl EventBody {
            /// `(type, current version, kind)` of every event type.
            pub const CATALOGUE: &'static [(&'static str, u32, Kind)] =
                &[ $( ($name, $version, Kind::$kind), )* ];

            pub fn type_name(&self) -> &'static str {
                match self { $( EventBody::$variant(_) => $name, )* }
            }

            pub fn version(&self) -> u32 {
                match self { $( EventBody::$variant(_) => $version, )* }
            }

            fn catalogue_kind(&self) -> Kind {
                match self { $( EventBody::$variant(_) => Kind::$kind, )* }
            }

            fn payload(&self) -> Result<Value, serde_json::Error> {
                match self { $( EventBody::$variant(p) => serde_json::to_value(p), )* }
            }

            fn decode_current(event_type: &str, payload: Value) -> Result<EventBody, DecodeError> {
                let decoded = match event_type {
                    $( $name => serde_json::from_value(payload).map(EventBody::$variant), )*
                    other => return Err(DecodeError::UnknownType(other.to_owned())),
                };
                decoded.map_err(|source| DecodeError::Payload {
                    event_type: event_type.to_owned(),
                    source,
                })
            }
        }
    };
}

// A new `TaskKind`, `TaskSource` or `FixReason` needs no raise of
// `task.created`: every stored row still reads as it did.
catalogue! {
    Input    "core.booted"             v 2 => CoreBooted(CoreBooted),
    Input    "tick.clock"              v 1 => TickClock(TickClock),
    Input    "input.refused"           v 1 => InputRefused(InputRefused),

    Input    "repo.enrolled"           v 1 => RepoEnrolled(RepoEnrolled),
    Input    "host.enrolled"           v 1 => HostEnrolled(HostEnrolled),
    Input    "host.revoked"            v 1 => HostRevoked(HostRevoked),
    Input    "milestone.created"       v 1 => MilestoneCreated(MilestoneCreated),
    Decision "milestone.state_changed" v 1 => MilestoneStateChanged(MilestoneStateChanged),
    Input    "goal.created"            v 1 => GoalCreated(GoalCreated),
    Input    "goal.changed"            v 1 => GoalChanged(GoalChanged),
    Input    "goal.withdrawn"          v 1 => GoalWithdrawn(GoalWithdrawn),
    Input    "task.created"            v 4 => TaskCreated(TaskCreated),
    Decision "task.dep_changed"        v 1 => TaskDepChanged(TaskDepChanged),
    Input    "task.drop_requested"     v 1 => TaskDropRequested(TaskDropRequested),
    Input    "task.priority_changed"   v 1 => TaskPriorityChanged(TaskPriorityChanged),
    Input    "task.unstuck"            v 1 => TaskUnstuck(TaskUnstuck),
    Decision "task.unstick_cancelled"  v 1 => TaskUnstickCancelled(TaskUnstickCancelled),
    Input    "stop.set"                v 3 => StopSet(StopSet),
    Input    "stop.cleared"            v 3 => StopCleared(StopCleared),

    Input    "host.registered"         v 2 => HostRegistered(HostRegistered),
    Decision "host.session_opened"     v 1 => HostSessionOpened(HostSessionOpened),
    Input    "host.spool_acked"        v 1 => HostSpoolAcked(HostSpoolAcked),
    Input    "host.heartbeat"          v 1 => HostHeartbeat(HostHeartbeat),
    Input    "host.cmd_acked"          v 2 => HostCmdAcked(HostCmdAcked),
    Decision "host.suspect"            v 1 => HostSuspect(HostSilence),
    Decision "host.lost"               v 1 => HostLost(HostSilence),
    Decision "host.recovered"          v 1 => HostRecovered(HostSilence),

    Input    "usage.sampled"           v 1 => UsageSampled(UsageSampled),
    Input    "usage.probe_down"        v 1 => UsageProbeDown(UsageProbeDown),
    Input    "usage.probe_restarted"   v 1 => UsageProbeRestarted(UsageProbeRestarted),
    Decision "usage.limit_hit"         v 1 => UsageLimitHit(UsageLimitHit),

    Decision "queue.held"              v 1 => QueueHeld(QueueHeld),
    Decision "fill.stopped"            v 1 => FillStopped(FillStopped),

    Decision "job.created"             v 2 => JobCreated(JobCreated),
    Decision "attempt.created"         v 2 => AttemptCreated(AttemptCreated),
    Decision "reservation.charged"     v 2 => ReservationCharged(ReservationCharged),
    Decision "job.assign_pending"      v 1 => JobAssignPending(JobAssignPending),
    Decision "reservation.released"    v 1 => ReservationReleased(ReservationReleased),
    Decision "job.finished"            v 1 => JobFinished(JobFinished),

    Decision "token.mint_ordered"      v 1 => TokenMintOrdered(TokenMintOrdered),
    Input    "token.minted"            v 1 => TokenMinted(TokenMinted),
    Decision "token.revoke_ordered"    v 1 => TokenRevokeOrdered(TokenRevokeOrdered),
    Input    "token.revoked"           v 1 => TokenRevoked(TokenRevoked),
    Input    "token.requested"         v 1 => TokenRequested(TokenRequested),

    Input    "attempt.accepted"        v 1 => AttemptAccepted(AttemptAccepted),
    Input    "attempt.rejected"        v 1 => AttemptRejected(AttemptRejected),
    Input    "attempt.started"         v 1 => AttemptStarted(AttemptStarted),
    Input    "runtime.session_init"    v 1 => RuntimeSessionInit(RuntimeSessionInit),
    Input    "runtime.turn"            v 1 => RuntimeTurn(RuntimeTurn),
    Input    "runtime.tool_use"        v 1 => RuntimeToolUse(RuntimeToolUse),
    Input    "runtime.tool_result"     v 1 => RuntimeToolResult(RuntimeToolResult),
    Input    "runtime.api_error"       v 1 => RuntimeApiError(RuntimeApiError),
    Input    "runtime.limit_error"     v 2 => RuntimeLimitError(RuntimeLimitError),
    Input    "resource.sampled"        v 1 => ResourceSampled(ResourceSampled),
    Input    "brief.updated"           v 1 => BriefUpdated(BriefUpdated),
    Decision "brief.update_refused"    v 1 => BriefUpdateRefused(BriefUpdateRefused),
    Decision "directive.issued"        v 1 => DirectiveIssued(DirectiveIssued),
    Input    "directive.delivered"     v 1 => DirectiveDelivered(DirectiveDelivered),
    Input    "attempt.result_resumed"  v 1 => AttemptResultResumed(AttemptResultResumed),
    Input    "attachment.stored"       v 1 => AttachmentStored(AttachmentStored),
    Input    "result.received"         v 2 => ResultReceived(ResultReceived),
    Decision "branch.read_ordered"     v 1 => BranchReadOrdered(BranchReadOrdered),
    Input    "branch.read"             v 2 => BranchRead(BranchRead),
    Decision "result.applied"          v 2 => ResultApplied(ResultApplied),
    Decision "result.refused"          v 1 => ResultRefused(ResultRefused),
    Decision "judgment.recorded"       v 2 => JudgmentRecorded(JudgmentRecorded),
    Input    "judgment.flagged"        v 1 => JudgmentFlagged(JudgmentFlagged),
    Input    "death.reported"          v 1 => DeathReported(DeathReported),
    Input    "attempt.kill_requested"  v 1 => AttemptKillRequested(AttemptKillRequested),
    Decision "attempt.kill_ordered"    v 1 => AttemptKillOrdered(AttemptKillOrdered),
    Decision "death.classified"        v 2 => DeathClassified(DeathClassified),
    Decision "deaths.excused"          v 1 => DeathsExcused(DeathsExcused),

    Decision "decision.raised"         v 1 => DecisionRaised(DecisionRaised),
    Input    "decision.redraft_requested" v 1 => DecisionRedraftRequested(DecisionRedraft),
    Decision "decision.posted"         v 1 => DecisionPosted(DecisionPosted),
    Decision "decision.defaulted"      v 1 => DecisionDefaulted(DecisionDefaulted),
    Input    "decision.answered"       v 1 => DecisionAnswered(DecisionAnswered),
    Decision "decision.carried"        v 2 => DecisionCarried(DecisionCarried),
    Input    "decision.steered"        v 1 => DecisionSteered(DecisionSteered),
    Input    "decision.deferred"       v 1 => DecisionDeferred(DecisionDeferred),
    Decision "decision.held"           v 1 => DecisionHeld(DecisionHeld),
    Decision "decision.released"       v 1 => DecisionReleased(DecisionReleased),
    Input    "decision.marked_fundamental" v 1 => DecisionMarkedFundamental(DecisionMarked),
    Input    "decision.marked_irreversible" v 1 => DecisionMarkedIrreversible(DecisionMarked),
    Input    "decision.withdrawn"      v 1 => DecisionWithdrawn(DecisionWithdrawn),
    Decision "decision.closed"         v 1 => DecisionClosed(DecisionClosed),

    Decision "task.state_changed"      v 1 => TaskStateChanged(TaskStateChanged),
    Decision "task.pr_linked"          v 1 => TaskPrLinked(TaskPrLinked),
    Decision "task.pr_unlinked"        v 1 => TaskPrUnlinked(TaskPrUnlinked),

    Input    "repo.settings_applied"   v 1 => RepoSettingsApplied(RepoSettingsApplied),
    Decision "pr.open_requested"       v 1 => PrOpenRequested(PrOpenRequested),
    Input    "pr.opened"               v 1 => PrOpened(PrReadBack),
    Input    "pr.updated"              v 1 => PrUpdated(PrReadBack),
    Decision "pr.head_attested"        v 1 => PrHeadAttested(PrHeadAttested),
    Input    "gh.pr_observed"          v 7 => GhPrObserved(PrObserved),
    Input    "gh.pr_unreadable"        v 1 => GhPrUnreadable(PrUnreadable),
    Input    "gh.branch_run_observed"  v 1 => GhBranchRunObserved(BranchRunObserved),
    Input    "gh.rules_observed"       v 1 => GhRulesObserved(RulesObserved),
    Input    "gh.poll"                 v 1 => GhPoll(GhPoll),
    Input    "gh.rate_limited"         v 1 => GhRateLimited(GhRateLimited),
    Decision "lander.precheck_refused" v 1 => LanderPrecheckRefused(LanderPrecheckRefused),
    Decision "lander.arm_requested"    v 1 => LanderArmRequested(LanderArm),
    Input    "lander.armed"            v 1 => LanderArmed(LanderArm),
    Decision "lander.disarm_requested" v 1 => LanderDisarmRequested(LanderDisarm),
    Input    "lander.disarmed"         v 2 => LanderDisarmed(LanderDisarmed),
    Decision "pr.close_requested"      v 1 => PrCloseRequested(PrClose),
    Input    "pr.closed"               v 1 => PrClosed(PrClosed),
    Decision "review.status_requested" v 1 => ReviewStatusRequested(ReviewStatus),
    Input    "review.status_posted"    v 1 => ReviewStatusPosted(ReviewStatus),
    Decision "cleanup.requested"       v 2 => CleanupRequested(CleanupRequested),
    Input    "cleanup.done"            v 2 => CleanupDone(CleanupDone),

    Input    "effect.failed"           v 1 => EffectFailed(EffectFailed),
    Decision "effect.given_up"         v 1 => EffectGivenUp(EffectGivenUp),
    Input    "effect.retried"          v 1 => EffectRetried(EffectRetried),

    Input    "core.crash_looped"       v 1 => CoreCrashLooped(CoreCrashLooped),
    Input    "surgery.opened"          v 1 => SurgeryOpened(SurgeryOpened),
    Input    "surgery.closed"          v 1 => SurgeryClosed(SurgeryClosed),
    Decision "task.evidence_added"     v 1 => TaskEvidenceAdded(TaskEvidenceAdded),

    Decision "alert.raised"            v 1 => AlertRaised(Alert),
    Decision "alert.cleared"           v 1 => AlertCleared(Alert),
}

impl EventBody {
    /// Input or decision. Two types are both. `task.created` is an input from
    /// the CLI, and a decision when the core creates a follow-up.
    /// `task.dep_changed` is an input when an operator removes the edge.
    #[must_use]
    pub fn kind(&self) -> Kind {
        if let Self::TaskCreated(task) = self
            && task.source != TaskSource::Cli
        {
            return Kind::Decision;
        }
        if let Self::TaskDepChanged(change) = self
            && change.cause == DepCause::Removed
        {
            return Kind::Input;
        }
        self.catalogue_kind()
    }

    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "payloads are plain derived data with string map keys, which always serialise"
    )]
    pub fn to_envelope(&self) -> Envelope {
        Envelope {
            event_type: self.type_name().to_owned(),
            version: self.version(),
            payload: self.payload().expect("an event payload serialises to JSON"),
        }
    }

    /// Decodes a stored event, upcasting an older version to the current one.
    pub fn from_envelope(envelope: Envelope) -> Result<Self, DecodeError> {
        decode_with(UPCASTERS, envelope)
    }
}

fn decode_with(upcasters: &[Upcaster], envelope: Envelope) -> Result<EventBody, DecodeError> {
    let Envelope {
        event_type,
        mut version,
        mut payload,
    } = envelope;
    let current = EventBody::CATALOGUE
        .iter()
        .find(|(name, _, _)| *name == event_type)
        .map(|(_, current, _)| *current)
        .ok_or_else(|| DecodeError::UnknownType(event_type.clone()))?;
    if version > current {
        return Err(DecodeError::FutureVersion {
            event_type,
            version,
            current,
        });
    }
    while version < current {
        let step = upcasters
            .iter()
            .find(|u| u.event_type == event_type && u.from_version == version)
            .ok_or_else(|| DecodeError::NoUpcaster {
                event_type: event_type.clone(),
                from_version: version,
            })?;
        payload = (step.apply)(payload);
        version += 1;
    }
    EventBody::decode_current(&event_type, payload)
}

impl Serialize for EventBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_envelope().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EventBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let envelope = Envelope::deserialize(deserializer)?;
        Self::from_envelope(envelope).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TaskId;
    use crate::model::{LastRemoval, MergeState, Mergeable, PrState, QueueEntry};
    use serde_json::json;

    /// `task.unstuck` v1 has no older version, so the hook is driven with a
    /// table of its own: a v0 that named the fields `task` and `why`.
    const TEST_UPCASTERS: &[Upcaster] = &[Upcaster {
        event_type: "task.unstuck",
        from_version: 0,
        apply: |old| json!({"task_id": old["task"], "reason": old["why"]}),
    }];

    fn observed_v1(auto_merge: &Value) -> Envelope {
        let payload = json!({
            "repo": "acme/widgets", "pr": 7, "head_sha": "h2", "base": "main",
            "state": "open", "draft": false, "mergeable": "mergeable", "checks": [],
            "auto_merge": auto_merge,
            "queue_entry": null, "merge_commit_sha": null, "observed_at": 0
        });
        Envelope {
            event_type: "gh.pr_observed".into(),
            version: 1,
            payload,
        }
    }

    /// The current envelope of a stored v1 observation, as JSON.
    fn upcast(stored: Envelope) -> Value {
        let body = EventBody::from_envelope(stored).unwrap();
        serde_json::to_value(body.to_envelope()).unwrap()
    }

    /// J125: v1 named the head auto-merge was "pinned" to, which GitHub
    /// never told; v2 keeps only that auto-merge was on.
    #[test]
    fn a_v1_observation_keeps_whether_auto_merge_was_on() {
        let pinned = json!({"expected_head": "h1"});

        let was_on = upcast(observed_v1(&pinned));
        let was_off = upcast(observed_v1(&Value::Null));

        assert_eq!(
            (&was_on["type"], &was_on["version"]),
            (&json!("gh.pr_observed"), &json!(7))
        );
        assert_eq!(was_on["payload"]["auto_merge"], json!(true));
        assert_eq!(was_off["payload"]["auto_merge"], json!(false));
    }

    /// F6-J183: v5 did not say which checks failed in the merge queue.
    #[test]
    fn a_v5_observation_keeps_its_last_removal_and_names_no_failed_check() {
        let shown = |last_removal: Value| {
            let mut stored = observed_v1(&json!(true));
            stored.version = 5;
            stored.payload["merge_state"] = json!("clean");
            stored.payload["last_removal"] = last_removal;
            upcast(stored)["payload"]["last_removal"].clone()
        };

        assert_eq!(
            shown(json!({"removed": {"at": "t1", "reason": "failed_checks"}})),
            json!({"removed": {"at": "t1", "reason": "failed_checks", "failed": []}})
        );
        for silent in ["never", "unknown"] {
            assert_eq!(shown(json!(silent)), json!(silent));
        }
    }

    #[test]
    fn a_v1_ruling_replaced_no_other_one() {
        let stored = Envelope {
            event_type: "decision.carried".into(),
            version: 1,
            payload: json!({"decision_id": "D-1", "ruling_no": 1, "option_id": "A",
                "carried_by": {"kind": "work-only"}}),
        };

        let now = upcast(stored);

        assert_eq!(now["version"], json!(2));
        assert_eq!(
            now["payload"],
            json!({"decision_id": "D-1", "ruling_no": 1, "option_id": "A",
                "carried_by": {"kind": "work-only"}, "revert_tasks": [], "copies": []})
        );
    }

    /// The core took each removal after a disarm for its own then.
    #[test]
    fn a_v1_read_back_of_a_disarm_took_an_entry_out() {
        let stored = Envelope {
            event_type: "lander.disarmed".into(),
            version: 1,
            payload: json!({"pr": {"repo": "acme/widgets", "number": 7}, "head_sha": "h2",
                "reason": "landing-stop"}),
        };

        let now = upcast(stored);

        assert_eq!(now["version"], json!(2));
        assert_eq!(now["payload"]["entry"], json!("taken-out"));
        assert_eq!(now["payload"]["reason"], json!("landing-stop"));
    }

    #[test]
    fn a_v2_observation_decodes_with_unknown_files_and_no_queue_commit() {
        let mut stored = observed_v1(&json!(true));
        stored.version = 2;
        stored.payload["queue_entry"] = json!({"state": "QUEUED"});

        let body = EventBody::from_envelope(stored).unwrap();

        assert_eq!(
            body,
            EventBody::GhPrObserved(PrObserved {
                repo: "acme/widgets".into(),
                pr: 7,
                head_sha: "h2".into(),
                base: "main".into(),
                state: PrState::Open,
                draft: false,
                mergeable: Mergeable::Mergeable,
                merge_state: MergeState::Unknown,
                checks: vec![],
                auto_merge: true,
                queue_entry: Some(QueueEntry {
                    state: "QUEUED".into(),
                    enqueued_at: None,
                    commit_sha: None,
                }),
                last_removal: LastRemoval::Unknown,
                merge_commit_sha: None,
                changed_files: None,
                observed_at: Timestamp(0),
            })
        );
    }

    #[test]
    fn a_v1_attempt_counts_as_a_start_for_slow_mode() {
        let old = json!({
            "job_id": "J-5", "attempt": 1, "host_id": "h1", "runtime": "claude-cli",
            "model": "sonnet", "reason": "first"
        });

        let now = upcast(Envelope {
            event_type: "attempt.created".into(),
            version: 1,
            payload: old.clone(),
        });

        let mut expected = old;
        expected["paced"] = json!(true);
        assert_eq!(
            now,
            json!({"type": "attempt.created", "version": 2, "payload": expected})
        );
    }

    #[test]
    fn a_v1_limit_error_is_read_with_its_reset_time() {
        let stored = Envelope {
            event_type: "runtime.limit_error".into(),
            version: 1,
            payload: json!({
                "host_id": "h1", "job_id": "J-5", "attempt": 1, "window": "5h", "reset_at": 7
            }),
        };

        let body = EventBody::from_envelope(stored).unwrap();

        assert_eq!(
            body,
            EventBody::RuntimeLimitError(RuntimeLimitError {
                host_id: "h1".into(),
                at: crate::ids::AttemptRef {
                    job_id: crate::ids::JobId(5),
                    attempt: 1
                },
                window: "5h".into(),
                reset_at: Some(Timestamp(7)),
            })
        );
    }

    #[test]
    fn a_v1_observation_with_no_auto_merge_field_does_not_decode() {
        let mut stored = observed_v1(&Value::Null);
        stored.payload.as_object_mut().unwrap().remove("auto_merge");

        let error = EventBody::from_envelope(stored).unwrap_err();

        assert!(
            matches!(&error, DecodeError::Payload { event_type, .. } if event_type == "gh.pr_observed"),
            "{error:?}"
        );
    }

    #[test]
    fn an_older_version_is_upcast_to_the_current_shape() {
        let stored = Envelope {
            event_type: "task.unstuck".into(),
            version: 0,
            payload: json!({"task": "T-7", "why": "red PR"}),
        };

        let body = decode_with(TEST_UPCASTERS, stored).unwrap();

        assert_eq!(
            body,
            EventBody::TaskUnstuck(TaskUnstuck {
                task_id: TaskId(7),
                reason: "red PR".into(),
                surgery_id: None,
            })
        );
    }

    #[test]
    fn the_upcaster_is_the_one_for_the_type_and_the_version() {
        let wrong_payload = |_| json!({"task_id": "T-1", "reason": "wrong upcaster"});
        let upcasters = [
            Upcaster {
                event_type: "task.created",
                from_version: 0,
                apply: wrong_payload,
            },
            Upcaster {
                event_type: "task.unstuck",
                from_version: 1,
                apply: wrong_payload,
            },
            Upcaster {
                event_type: "task.unstuck",
                from_version: 0,
                apply: TEST_UPCASTERS[0].apply,
            },
        ];
        let stored = Envelope {
            event_type: "task.unstuck".into(),
            version: 0,
            payload: json!({"task": "T-7", "why": "red PR"}),
        };

        let body = decode_with(&upcasters, stored).unwrap();

        assert_eq!(
            body,
            EventBody::TaskUnstuck(TaskUnstuck {
                task_id: TaskId(7),
                reason: "red PR".into(),
                surgery_id: None,
            })
        );
    }

    #[test]
    fn an_unknown_type_is_refused() {
        let stored = Envelope {
            event_type: "task.vanished".into(),
            version: 1,
            payload: json!({}),
        };

        let error = EventBody::from_envelope(stored).unwrap_err();

        assert_eq!(error.to_string(), "unknown event type \"task.vanished\"");
        assert_eq!(
            EventBody::decode_current("task.vanished", json!({}))
                .unwrap_err()
                .to_string(),
            "unknown event type \"task.vanished\""
        );
    }

    #[test]
    fn a_payload_that_does_not_fit_its_type_is_refused() {
        let stored = Envelope {
            event_type: "task.unstuck".into(),
            version: 1,
            payload: json!({"task_id": "T-7"}),
        };

        let error = EventBody::from_envelope(stored).unwrap_err();

        assert_eq!(
            error.to_string(),
            "task.unstuck payload does not decode: missing field `reason`"
        );
    }

    #[test]
    fn a_version_with_no_upcaster_is_refused() {
        let stored = Envelope {
            event_type: "task.unstuck".into(),
            version: 0,
            payload: json!({"task": "T-7", "why": "red PR"}),
        };

        let error = EventBody::from_envelope(stored).unwrap_err();

        assert_eq!(error.to_string(), "no upcaster for task.unstuck from v0");
    }

    #[test]
    fn a_version_from_newer_code_is_refused() {
        let stored = Envelope {
            event_type: "task.unstuck".into(),
            version: 2,
            payload: json!({"task_id": "T-7", "reason": "red PR"}),
        };

        let error = EventBody::from_envelope(stored).unwrap_err();

        assert_eq!(
            error.to_string(),
            "task.unstuck v2 is newer than this code's v1"
        );
    }
}
