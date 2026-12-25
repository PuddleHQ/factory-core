//! The brief: the job's only durable state (§1.15, flow 5 §6). It is the fold
//! of the accepted `brief.updated` calls and of each applied result's
//! `brief_final`; the core stamps the system fields.

use crate::ids::{PrRef, Timestamp};
use crate::knobs;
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
    /// What a `research` row found out, which the rows that wait for it read. Only
    /// its applied result sets it. A brief without it is stored as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub findings: Option<String>,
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
    /// job-written field with the op and value type of flow 5 §6, and the
    /// brief stays within `max` bytes.
    pub fn update(
        &mut self,
        ops: &[BriefOp],
        ts_host: Timestamp,
        max: usize,
    ) -> Result<(), Vec<String>> {
        let (edits, errors): (Vec<_>, Vec<_>) = ops.iter().map(parse_op).partition(Result::is_ok);
        if !errors.is_empty() {
            return Err(errors.into_iter().filter_map(Result::err).collect());
        }
        let mut next = self.clone();
        for edit in edits.into_iter().filter_map(Result::ok) {
            match edit {
                Edit::TargetDirs(dirs) => next.target_dirs = dirs,
                Edit::Done(item) => next.done.push(item),
                Edit::Decision(decision) => next.decisions.push(decision),
                Edit::DeadEnd(dead_end) => next.dead_ends.push(dead_end),
                Edit::Notes(notes) => next.state.notes = notes,
                Edit::Verified(claim) => next.verified.push(claim),
                Edit::Assumed(claim) => next.assumed.push(claim),
                Edit::OpenQuestions(questions) => next.open_questions = questions,
                Edit::NextStep(step) => next.next_step = step,
            }
        }
        if let Some(why) = next.outgrows(self, max) {
            return Err(vec![format!(
                "{why}: append less, or first replace `state.notes`, `next_step`, \
                 `open_questions` or `target_dirs` with something shorter"
            )]);
        }
        next.updated_at = Some(ts_host);
        *self = next;
        Ok(())
    }

    /// Why this brief does not follow `before`: it is longer than `max` bytes.
    /// One that was too long already may stay as long, or get shorter.
    fn outgrows(&self, before: &Self, max: usize) -> Option<String> {
        let bytes = self.written();
        (bytes > max && bytes > before.written()).then(|| {
            format!("the brief would be {bytes} bytes long, and one of at most {max} is kept")
        })
    }

    /// The bytes of the brief as a prompt shows it. The fields that the core
    /// stamps count as empty: a job cannot make them shorter.
    fn written(&self) -> usize {
        let written = Self {
            started_at: None,
            updated_at: None,
            worktree: None,
            branch: None,
            state: BriefProgress {
                notes: self.state.notes.clone(),
                ..BriefProgress::default()
            },
            last_failure: None,
            ..self.clone()
        };
        serde_json::to_string_pretty(&written).map_or(usize::MAX, |json| json.len())
    }

    /// Merges a result's `brief_final` as the last update of the attempt. The
    /// run is paid for, so its result stands also when that makes the brief
    /// longer than `max` bytes. Then the lists that it adds to are left out,
    /// and what the next run goes on from is kept (F5-J92).
    pub fn merge_final(&mut self, last: &BriefFinal, max: usize) {
        let mut next = self.clone();
        next.finished = Some(last.finished.clone());
        next.open_questions.clone_from(&last.open_questions);
        next.next_step.clone_from(&last.next_step);
        let mut whole = next.clone();
        whole.done.extend(last.done.iter().cloned());
        whole.verified.extend(last.verified.iter().cloned());
        whole.assumed.extend(last.assumed.iter().cloned());
        whole.decisions.extend(last.decisions.iter().cloned());
        whole.dead_ends.extend(last.dead_ends.iter().cloned());
        let Some(why) = whole.outgrows(self, max) else {
            *self = whole;
            return;
        };
        let mut room = knobs::BRIEF_FINAL_TEXT_MAX;
        next.open_questions.retain(|question| {
            // An empty one takes a line of the prompt too.
            let line = question.len() + 8;
            let fits = line <= room;
            room = room.saturating_sub(line);
            fits
        });
        let asked = last.open_questions.len();
        let questions = match asked - next.open_questions.len() {
            0 => String::new(),
            left_out => {
                format!(" Open questions left out for their length: {left_out} of {asked}.")
            }
        };
        next.next_step = shortened(&last.next_step);
        next.finished = Some(format!(
            "{}\n\nThe lists of this `brief_final` are left out: {why}.{questions}",
            shortened(&last.finished)
        ));
        *self = next;
    }
}

/// `text`, cut to `BRIEF_FINAL_TEXT_MAX` bytes.
fn shortened(text: &str) -> String {
    let max = knobs::BRIEF_FINAL_TEXT_MAX;
    match text.get(..text.floor_char_boundary(max)) {
        Some(kept) if kept.len() < text.len() => {
            format!(
                "{kept} [{} of {} bytes cut]",
                text.len() - kept.len(),
                text.len()
            )
        }
        _ => text.to_owned(),
    }
}
