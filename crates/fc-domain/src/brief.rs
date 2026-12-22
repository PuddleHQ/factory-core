//! The brief: the job's only durable state (§1.15, flow 5 §6). It is the fold
//! of the accepted `brief.updated` calls and of each applied result's
//! `brief_final`; the core stamps the system fields.

use crate::ids::{PrRef, Timestamp};
use crate::model::{BriefOp, BriefOpKind};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefDecision {
    pub chose: String,
    pub rejected: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeadEnd {
    pub tried: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub claim: String,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefProgress {
    /// Stamped by the core from attestations, never by the job.
    pub head_sha: Option<String>,
    pub pr: Option<PrRef>,
    pub notes: String,
}

/// The hint a relaunch carries after an `invalid-result` death (J58).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastFailure {
    pub kind: String,
    pub schema_errors: Vec<String>,
}

/// The `brief_final` of a typed result (flow 5 §5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefFinal {
    pub finished: String,
    pub done: Vec<String>,
    pub verified: Vec<Claim>,
    #[serde(default)]
    pub assumed: Vec<Claim>,
    pub decisions: Vec<BriefDecision>,
    pub dead_ends: Vec<DeadEnd>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    pub next_step: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub started_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub target_dirs: Vec<String>,
    pub done: Vec<String>,
    pub decisions: Vec<BriefDecision>,
    pub dead_ends: Vec<DeadEnd>,
    pub state: BriefProgress,
    pub verified: Vec<Claim>,
    pub assumed: Vec<Claim>,
    pub open_questions: Vec<String>,
    pub next_step: String,
    pub finished: Option<String>,
    pub last_failure: Option<LastFailure>,
}

/// One op with its field resolved and its value typed.
enum Edit {
    TargetDirs(Vec<String>),
    Done(String),
    Decision(BriefDecision),
    DeadEnd(DeadEnd),
    Notes(String),
    Verified(Claim),
    Assumed(Claim),
    OpenQuestions(Vec<String>),
    NextStep(String),
}

fn typed<T: DeserializeOwned>(op: &BriefOp, wrap: fn(T) -> Edit) -> Result<Edit, String> {
    serde_json::from_value(op.value.clone())
        .map(wrap)
        .map_err(|e| format!("{}: {e}", op.field))
}

fn parse_op(op: &BriefOp) -> Result<Edit, String> {
    use BriefOpKind::{Append, Replace, Set};
    match (op.field.as_str(), op.op) {
        ("target_dirs", Replace) => typed(op, Edit::TargetDirs),
        ("done", Append) => typed(op, Edit::Done),
        ("decisions", Append) => typed(op, Edit::Decision),
        ("dead_ends", Append) => typed(op, Edit::DeadEnd),
        ("state.notes", Set) => typed(op, Edit::Notes),
        ("verified", Append) => typed(op, Edit::Verified),
        ("assumed", Append) => typed(op, Edit::Assumed),
        ("open_questions", Replace) => typed(op, Edit::OpenQuestions),
        ("next_step", Set) => typed(op, Edit::NextStep),
        (field, kind) => Err(format!("{field}: no {kind:?} op on this field")),
    }
}

impl Brief {
    /// Applies one `brief_update` call, or none of it: every op must name a
    /// job-written field with the op and value type of flow 5 §6.
    pub fn update(&mut self, ops: &[BriefOp], ts_host: Timestamp) -> Result<(), Vec<String>> {
        let (edits, errors): (Vec<_>, Vec<_>) = ops.iter().map(parse_op).partition(Result::is_ok);
        if !errors.is_empty() {
            return Err(errors.into_iter().filter_map(Result::err).collect());
        }
        for edit in edits.into_iter().filter_map(Result::ok) {
            match edit {
                Edit::TargetDirs(dirs) => self.target_dirs = dirs,
                Edit::Done(item) => self.done.push(item),
                Edit::Decision(decision) => self.decisions.push(decision),
                Edit::DeadEnd(dead_end) => self.dead_ends.push(dead_end),
                Edit::Notes(notes) => self.state.notes = notes,
                Edit::Verified(claim) => self.verified.push(claim),
                Edit::Assumed(claim) => self.assumed.push(claim),
                Edit::OpenQuestions(questions) => self.open_questions = questions,
                Edit::NextStep(step) => self.next_step = step,
            }
        }
        self.updated_at = Some(ts_host);
        Ok(())
    }

    /// Merges a result's `brief_final` as the last update of the attempt.
    pub fn merge_final(&mut self, last: &BriefFinal) {
        self.finished = Some(last.finished.clone());
        self.done.extend(last.done.iter().cloned());
        self.verified.extend(last.verified.iter().cloned());
        self.assumed.extend(last.assumed.iter().cloned());
        self.decisions.extend(last.decisions.iter().cloned());
        self.dead_ends.extend(last.dead_ends.iter().cloned());
        self.open_questions.clone_from(&last.open_questions);
        self.next_step.clone_from(&last.next_step);
    }
}
