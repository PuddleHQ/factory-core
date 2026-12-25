//! The drafter of a decision (flow 2 §4): one job for each draft that was
//! ordered, and how that job ends.

use super::attempts::refuse;
use super::dispatch::job_created;
use super::{Batch, at, cancel_first, death, finished, release};
use crate::decision::{ClosedAs, Decision, DraftSubject};
use crate::entry::{self, Draft};
use crate::event::EventBody;
use crate::ids::DecisionId;
use crate::model::{
    Alert, AlertKind, Applied, AttestedBy, Cause, JobOutcome, JobState, KillReason, Priority,
    ReleaseCause, ResultRefusal, Subject, Taskless, TasklessWork, Work,
};
use crate::payload::{
    DecisionClosed, DecisionPosted, Judged, JudgmentRecorded, ResultApplied, ResultRefused,
};
use crate::result::parse_drafter_result;
use crate::state::{Attempt, Job, Owner, State, Task};
use serde_json::Value;

/// The draft that the job writes. `None` for a job of another kind.
fn draft_of(job: &Job) -> Option<&DraftSubject> {
    match &job.owner {
        Owner::Own { job: taskless, .. } => taskless.work.draft(),
        Owner::Task { .. } => None,
    }
}

fn awaited(decision: &Decision) -> Option<DraftSubject> {
    Some(DraftSubject {
        decision_id: decision.asked.decision_id.clone(),
        draft_no: decision.awaited_draft()?,
    })
}

/// Creates the job of the first draft that a decision waits for and that has
/// none. Any job of the draft counts, however it ended: a draft gets one job,
/// and after its failure a person orders the next draft (F2-J40).
pub(crate) fn create(state: &State) -> Batch {
    let has_job =
        |draft: &DraftSubject| state.jobs.values().any(|job| draft_of(job) == Some(draft));
    let mut decisions = state.decisions.values();
    let created = decisions.find_map(|decision| {
        let subject = awaited(decision).filter(|draft| !has_job(draft))?;
        let priority = Some(state.priority_of_decision(&subject.decision_id));
        let repo = decision.asked.repo.clone();
        let work = TasklessWork::DecisionDrafter { subject, repo };
        Some(job_created(state, Work::Taskless(Taskless { work, priority })).1)
    });
    created.into_iter().collect()
}

/// Whether the job is a drafter of a draft that its decision does not wait for:
/// it is in, a newer one was ordered, or the decision is closed.
pub(super) fn is_over(state: &State, job: &Job) -> bool {
    draft_of(job).is_some_and(|draft| {
        let decision = state.decisions.get(&draft.decision_id);
        decision.and_then(awaited).as_ref() != Some(draft)
    })
}

/// Whether the drafter of the draft that the decision waits for has failed. Then
/// nothing goes on until somebody orders a new draft.
pub(crate) fn has_failed(state: &State, decision_id: &DecisionId) -> bool {
    let draft = state.decisions.get(decision_id).and_then(awaited);
    let mut failed = state
        .jobs
        .values()
        .filter(|job| job.state == JobState::Failed);
    draft.is_some_and(|draft| failed.any(|job| draft_of(job) == Some(&draft)))
}

/// Cancels each drafter that is over, after a redraft or the end of its
/// decision (F2-J83).
pub(crate) fn cancel(state: &State) -> Batch {
    cancel_first(state, KillReason::Superseded, is_over)
}

/// What a drafter that failed raises in place of `subject-job-failed`: `None`
/// for a job of another kind. One that is over is cancelled and never fails.
pub(super) fn failure(state: &State, job: &Job, why: &str) -> Option<Alert> {
    let DraftSubject {
        decision_id,
        draft_no,
    } = draft_of(job)?;
    let decision = state.decisions.get(decision_id)?;
    Some(Alert {
        kind: AlertKind::DecisionDraftFailed,
        subject: Subject::Decision {
            decision_id: decision_id.clone(),
        },
        detail: format!(
            "draft {draft_no} was not written, so {decision_id} has no new draft. {}. {} failed \
             after {why}",
            decision.to_get_a_draft(),
            job.job_id
        ),
    })
}

/// Ends the job of a drafter whose draft passes every check of flow 2 §4, and
/// posts that draft in the same batch. A bad one is refused, which counts.
pub(super) fn result(state: &State, job: &Job, attempt: &Attempt, payload: &Value) -> Batch {
    let drafted = match drafted(state, job, payload) {
        Ok(drafted) => drafted,
        // Nobody waits for this draft, so no run writes it again (F2-J75).
        Err(reason) if is_over(state, job) => {
            let mut out = vec![EventBody::ResultRefused(ResultRefused {
                at: at(job, attempt),
                refusal: ResultRefusal::Schema,
                reason,
            })];
            let (cause, by) = (Cause::Cancelled, AttestedBy::Core);
            out.extend(death(state, job, attempt, cause, by, None));
            return out;
        }
        Err(reason) => return refuse(state, job, attempt, ResultRefusal::Schema, reason),
    };
    let mut out = vec![EventBody::ResultApplied(ResultApplied {
        at: at(job, attempt),
        outcome: Applied::DecisionDrafter,
    })];
    out.extend(drafted);
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    out
}

/// What the result makes of the decision. Nothing when that is closed, or has
/// this draft already (F2-J75).
fn drafted(state: &State, job: &Job, payload: &Value) -> Result<Batch, String> {
    let payload = parse_drafter_result(payload)?;
    let target = draft_of(job).and_then(|draft| {
        let decision = state.decisions.get(&draft.decision_id)?;
        let is_wanted = !decision.is_closed() && !decision.drafts.contains_key(&draft.draft_no);
        is_wanted.then_some((draft, decision))
    });
    let Some((subject, decision)) = target else {
        return Ok(Batch::new());
    };
    let decision_id = subject.decision_id.clone();
    Ok(
        match entry::read(state, decision, subject.draft_no, &payload)? {
            Draft::Entry { entry, rating, why } => vec![
                EventBody::DecisionPosted(DecisionPosted {
                    decision_id,
                    draft_no: subject.draft_no,
                    job_id: job.job_id,
                    entry: *entry,
                }),
                EventBody::JudgmentRecorded(JudgmentRecorded {
                    judgment_id: state.next_judgment_id(),
                    job_id: job.job_id,
                    judged: Judged::DecisionDraft {
                        subject: subject.clone(),
                        verdict: rating,
                        reason: why,
                    },
                }),
            ],
            Draft::DuplicateOf(by) => vec![EventBody::DecisionClosed(DecisionClosed {
                decision_id,
                closed_as: ClosedAs::Superseded { by },
            })],
        },
    )
}

impl State {
    /// The rows that have not ended and wait for the decision, also by a need on
    /// one that it replaced.
    pub fn rows_that_need<'a>(
        &'a self,
        decision_id: &'a DecisionId,
    ) -> impl Iterator<Item = &'a Task> {
        let is_it = |need: &DecisionId| {
            let needed = self.needed_decision(need);
            needed.is_some_and(|needed| needed.asked.decision_id == *decision_id)
        };
        let rows = self.tasks.values().filter(|row| !row.state.is_terminal());
        rows.filter(move |row| row.needs.iter().any(is_it))
    }

    /// The priority of a job that works on the decision (F2-J3): P1 while a row
    /// that has not ended needs it, else P2.
    pub(super) fn priority_of_decision(&self, decision_id: &DecisionId) -> Priority {
        if self.rows_that_need(decision_id).next().is_some() {
            Priority::P1
        } else {
            Priority::P2
        }
    }
}
