//! The typed result of a worker job (flow 5 §5.1, §5.2). The runtime's JSON
//! is parsed here into a shape that cannot hold the schema's illegal
//! combinations: a hold without its reason, a needs-decision without its id.

use crate::brief::BriefFinal;
use crate::ids::{DecisionId, Tags, TaskId};
use crate::knobs::{MAX_FOLLOW_UPS, WORKER_SCHEMA};
use crate::model::{Footprint, HoldCheck, JobKind, WorkerOutcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchClaim {
    pub name: String,
    pub head_sha: String,
}

/// Display text only; no rule reads it (Q2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrText {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body_md: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUp {
    pub name: String,
    pub text: String,
    pub footprint: Footprint,
    pub required_tags: Tags,
    #[serde(default)]
    pub deps: Vec<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum Hold {
    NotReproducible { check: HoldCheck },
    Duplicate { of_task: TaskId },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Finish { branch: Option<BranchClaim> },
    Checkpoint,
    Hold(Hold),
    FinishNeedsDecision { decision: DecisionId },
}

impl Outcome {
    #[must_use]
    pub fn kind(&self) -> WorkerOutcome {
        match self {
            Self::Finish { .. } => WorkerOutcome::Finish,
            Self::Checkpoint => WorkerOutcome::Checkpoint,
            Self::Hold(_) => WorkerOutcome::Hold,
            Self::FinishNeedsDecision { .. } => WorkerOutcome::FinishNeedsDecision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerResult {
    pub outcome: Outcome,
    pub pr: Option<PrText>,
    pub follow_ups: Vec<FollowUp>,
    pub brief_final: BriefFinal,
}

#[derive(Deserialize)]
struct RawEnvelope {
    schema: String,
    kind: JobKind,
    payload: RawPayload,
    brief_final: BriefFinal,
}

#[derive(Deserialize)]
struct RawPayload {
    outcome: WorkerOutcome,
    branch: Option<BranchClaim>,
    pr: Option<PrText>,
    #[serde(default)]
    follow_ups: Vec<FollowUp>,
    hold: Option<Hold>,
    needs_decision: Option<DecisionId>,
}

/// The core's own validation of a worker result; its verdict is authoritative
/// (flow 5 §3.11). The error names what failed.
pub fn parse_worker_result(payload: &Value) -> Result<WorkerResult, String> {
    let raw: RawEnvelope = serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
    if raw.schema != WORKER_SCHEMA {
        return Err(format!(
            "schema {:?}, expected {WORKER_SCHEMA:?}",
            raw.schema
        ));
    }
    let JobKind::Worker = raw.kind;
    let follow_ups = raw.payload.follow_ups.len();
    if follow_ups > MAX_FOLLOW_UPS {
        return Err(format!(
            "follow_ups has {follow_ups} entries, at most {MAX_FOLLOW_UPS}"
        ));
    }
    let outcome = match raw.payload.outcome {
        WorkerOutcome::Finish => Outcome::Finish {
            branch: raw.payload.branch,
        },
        WorkerOutcome::Checkpoint => Outcome::Checkpoint,
        WorkerOutcome::Hold => {
            Outcome::Hold(raw.payload.hold.ok_or("outcome hold requires `hold`")?)
        }
        WorkerOutcome::FinishNeedsDecision => Outcome::FinishNeedsDecision {
            decision: raw
                .payload
                .needs_decision
                .ok_or("outcome finish-needs-decision requires `needs_decision`")?,
        },
    };
    Ok(WorkerResult {
        outcome,
        pr: raw.payload.pr,
        follow_ups: raw.payload.follow_ups,
        brief_final: raw.brief_final,
    })
}
