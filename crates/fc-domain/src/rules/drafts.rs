//! The drafter of a decision (flow 2 §4): one job for each draft that was
//! ordered, and how that job ends.

use super::attempts::{refuse, refuse_unwanted};
use super::dispatch::job_created;
use super::{Batch, at, cancel_first, finished, holds, redesign, release};
use crate::decision::{ClosedAs, Decision, DecisionState, DraftSubject, HoldCause};
use crate::entry::{self, Draft};
use crate::event::EventBody;
use crate::ids::DecisionId;
use crate::model::{
    Alert, AlertKind, Applied, JobOutcome, JobState, KillReason, Priority, ReleaseCause,
    ResultRefusal, Subject, Taskless, TasklessWork, Work,
};
use crate::payload::{DecisionClosed, DecisionPosted, Judged, JudgmentRecorded, ResultApplied};
use crate::result::parse_drafter_result;
use crate::state::{Attempt, Job, State, Task};
use serde_json::Value;

/// The draft that the job writes. `None` for a job of another kind.
fn draft_of(job: &Job) -> Option<&DraftSubject> {
    job.own()?.0.work.draft()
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
    Some(not_written(
        state,
        decision,
        *draft_no,
        &format!("{}{FAILED_AFTER}{why}", job.job_id),
    ))
}

const FAILED_AFTER: &str = " failed after ";

/// `failed` says which job failed and why. Once nobody needs the answer to a redesign, a
/// draft helps nobody. The question stays, because no draft rated it, and an unrated one
/// can be the user's.
fn not_written(state: &State, decision: &Decision, draft_no: u32, failed: &str) -> Alert {
    let id = &decision.asked.decision_id;
    let outlived = state.outlived(decision);
    let way_on = outlived.filter(|(_, rows)| rows.is_empty()).map_or_else(
        || {
            let new_draft = decision.to_get_a_draft();
            format!("so {id} has no new draft. {new_draft}")
        },
        |(task_id, _)| {
            let nobody = redesign::needed_by_nobody(id);
            format!("and {task_id}, which {id} asks about, has ended. {nobody}")
        },
    );
    Alert {
        kind: AlertKind::DecisionDraftFailed,
        subject: Subject::Decision {
            decision_id: id.clone(),
        },
        detail: format!("draft {draft_no} was not written, {way_on}. {failed}"),
    }
}

/// The alert as it reads now, when that is not as it was raised: the way to a new
/// draft is another one while the decision is held (F2-J148). The report says why the
/// drafter failed, and nothing else has these words.
pub(super) fn retold(state: &State, alert: &Alert) -> Option<Alert> {
    let Subject::Decision { decision_id } = &alert.subject else {
        return None;
    };
    let is_it = alert.kind == AlertKind::DecisionDraftFailed && has_failed(state, decision_id);
    let decision = state.decisions.get(decision_id).filter(|_| is_it)?;
    let (before, _) = alert.detail.split_once(FAILED_AFTER)?;
    let (before, _) = before.rsplit_once(' ')?;
    let failed = alert.detail.get(before.len() + 1..)?;
    let now = not_written(state, decision, decision.awaited_draft()?, failed);
    (now != *alert).then_some(now)
}

/// Ends the job of a drafter whose draft passes every check of flow 2 §4, and
/// posts that draft in the same batch. A bad one is refused, which counts.
pub(super) fn result(state: &State, job: &Job, attempt: &Attempt, payload: &Value) -> Batch {
    let drafted = match drafted(state, job, payload) {
        Ok(drafted) => drafted,
        Err(reason) if is_over(state, job) => return refuse_unwanted(state, job, attempt, reason),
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
            Draft::Entry { entry, rating, why } => {
                let mut out = vec![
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
                ];
                let is_the_first = decision.state == DecisionState::Raised;
                let until = decision.asked.held_until.filter(|_| is_the_first);
                out.extend(until.map(|until| holds::held(decision, until, HoldCause::Posted)));
                out
            }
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
