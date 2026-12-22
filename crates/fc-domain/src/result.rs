//! The typed results of flow 5 §5: one per job kind on the shared envelope.
//! The runtime's JSON is parsed here into a shape that cannot hold the
//! schema's illegal combinations: a hold without its reason, a
//! needs-decision without its id, a `block` with nothing that blocks.
//!
//! Each parser takes the payload of one kind and refuses any other, and the
//! rule that applies a result parses it where it matches the job's kind. So
//! a result of one kind never reaches a job of another.

use crate::brief::BriefFinal;
use crate::ids::{DecisionId, Tags, TaskId};
use crate::knobs::MAX_FOLLOW_UPS;
use crate::model::{Footprint, HoldCheck, JobKind, ReviewVerdict, WorkerOutcome};
use serde::de::DeserializeOwned;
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

/// One finding of a review (§5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub file: String,
    pub line: Option<u32>,
    pub what: String,
    pub why: String,
    pub way_out: String,
    pub blocking: bool,
}

/// What became of a blocking finding of the previous verdict (§5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviousFinding {
    pub finding: String,
    pub fixed: bool,
    pub why: String,
}

/// The typed result of a `review` job. A `block` has a blocking finding,
/// and a `pass` or `notes` has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewResult {
    pub verdict: ReviewVerdict,
    pub findings: Vec<Finding>,
    pub previous: Vec<PreviousFinding>,
    pub summary: String,
    pub brief_final: BriefFinal,
}

#[derive(Deserialize)]
struct RawEnvelope<P> {
    schema: String,
    kind: JobKind,
    payload: P,
    brief_final: BriefFinal,
}

/// The envelope of §5.1 around the payload of `kind`. A result of another
/// kind is refused as such, before its payload is read.
fn envelope<P: DeserializeOwned>(kind: JobKind, payload: &Value) -> Result<RawEnvelope<P>, String> {
    let of_another_kind = payload
        .get("kind")
        .filter(|got| JobKind::deserialize(*got).is_ok_and(|got| got != kind));
    if let Some(got) = of_another_kind {
        return Err(format!("kind {got}, expected {}", serde_json::json!(kind)));
    }
    let raw: RawEnvelope<P> = serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
    debug_assert_eq!(raw.kind, kind, "another kind was refused above");
    let expected = kind.schema();
    if raw.schema != expected {
        return Err(format!("schema {:?}, expected {expected:?}", raw.schema));
    }
    Ok(raw)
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
    let raw: RawEnvelope<RawPayload> = envelope(JobKind::Worker, payload)?;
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

#[derive(Deserialize)]
struct RawReview {
    verdict: ReviewVerdict,
    #[serde(default)]
    findings: Vec<Finding>,
    #[serde(default)]
    previous: Vec<PreviousFinding>,
    summary: String,
}

/// The core's own validation of a review result (flow 5 §5.6).
pub fn parse_review_result(payload: &Value) -> Result<ReviewResult, String> {
    let raw: RawEnvelope<RawReview> = envelope(JobKind::Review, payload)?;
    let blocking = raw.payload.findings.iter().any(|f| f.blocking);
    match raw.payload.verdict {
        ReviewVerdict::Block if !blocking => {
            return Err("verdict block requires a blocking finding".into());
        }
        ReviewVerdict::Pass | ReviewVerdict::Notes if blocking => {
            return Err("a blocking finding requires the verdict block".into());
        }
        ReviewVerdict::Pass | ReviewVerdict::Notes | ReviewVerdict::Block => {}
    }
    Ok(ReviewResult {
        verdict: raw.payload.verdict,
        findings: raw.payload.findings,
        previous: raw.payload.previous,
        summary: raw.payload.summary,
        brief_final: raw.brief_final,
    })
}
