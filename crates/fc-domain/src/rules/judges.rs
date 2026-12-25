//! The judge of a draft (flow 2 §5): one job for each draft that recommends a
//! `moderate` option, and how that job ends.

use super::attempts::{refuse, refuse_unwanted};
use super::dispatch::job_created;
use super::{Batch, at, cancel_first, finished, release};
use crate::decision::{Decision, DraftSubject, Person, Whose, WordList, Words};
use crate::event::EventBody;
use crate::ids::{DecisionId, OptionId};
use crate::model::{
    Alert, AlertKind, Applied, Cause, JobOutcome, KillReason, ReleaseCause, ResultRefusal, Subject,
    Taskless, TasklessWork, Work,
};
use crate::payload::{Agreement, Judged, JudgmentRecorded, ResultApplied};
use crate::result::parse_judge_result;
use crate::state::{Attempt, AttemptState, Job, Owner, State};
use serde_json::Value;
use std::collections::BTreeSet;

/// The draft that the job judges. `None` for a job of another kind.
fn draft_of(job: &Job) -> Option<&DraftSubject> {
    match &job.owner {
        Owner::Own { job: taskless, .. } => taskless.work.judged_draft(),
        Owner::Task { .. } => None,
    }
}

/// Creates the job of the first draft that needs a judge and has none. Any job
/// of the draft counts, however it ended, so no draft is judged twice. The user
/// needs no judge for a decision that is the user's already.
pub(crate) fn create(state: &State) -> Batch {
    let has_job =
        |draft: &DraftSubject| state.jobs.values().any(|job| draft_of(job) == Some(draft));
    let decisions = state.decisions.values();
    let mut undecided =
        decisions.filter(|decision| !decision.is_closed() && decision.whose() != Whose::User);
    let created = undecided.find_map(|decision| {
        let mut unjudged = decision.unjudged_drafts().map(|draft_no| DraftSubject {
            decision_id: decision.asked.decision_id.clone(),
            draft_no,
        });
        let subject = unjudged.find(|draft| !has_job(draft))?;
        let priority = Some(state.priority_of_decision(&subject.decision_id));
        let repo = decision.asked.repo.clone();
        let work = TasklessWork::Judge { subject, repo };
        Some(job_created(state, Work::Taskless(Taskless { work, priority })).1)
    });
    created.into_iter().collect()
}

/// Whether the job is a judge whose decision is closed. Nothing else ends a pass
/// early: after a newer draft or a mark its rating still counts (F2-J19).
pub(super) fn is_over(state: &State, job: &Job) -> bool {
    draft_of(job).is_some_and(|draft| {
        let decision = state.decisions.get(&draft.decision_id);
        decision.is_none_or(Decision::is_closed)
    })
}

/// Cancels each judge whose decision is closed (F2-J92).
pub(crate) fn cancel(state: &State) -> Batch {
    cancel_first(state, KillReason::Superseded, is_over)
}

/// Ends the job of a judge and records its verdict in the same batch. One on a
/// decision that closed meanwhile is not recorded (flow 2 §5).
pub(super) fn result(state: &State, job: &Job, attempt: &Attempt, payload: &Value) -> Batch {
    let said = match parse_judge_result(payload, &options_of(state, job)) {
        Ok(said) => said,
        Err(reason) if is_over(state, job) => return refuse_unwanted(state, job, attempt, reason),
        Err(reason) => return refuse(state, job, attempt, ResultRefusal::Schema, reason),
    };
    let verdict = said.verdict;
    let mut out = vec![EventBody::ResultApplied(ResultApplied {
        at: at(job, attempt),
        outcome: Applied::Judge { verdict },
    })];
    out.extend(recorded(state, job, |subject| Judged::DecisionDefault {
        subject,
        verdict,
        rated: Some(said.rated),
        irreversible_options: said.irreversible_options,
        evidence: said.evidence,
        reason: said.reason,
    }));
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    out
}

/// The options of the draft that the job judges, by their id.
fn options_of<'s>(state: &'s State, job: &Job) -> BTreeSet<&'s OptionId> {
    let entry = draft_of(job).and_then(|draft| {
        let decision = state.decisions.get(&draft.decision_id)?;
        Some(&decision.drafts.get(&draft.draft_no)?.entry)
    });
    let options = entry.into_iter().flat_map(|entry| &entry.options);
    options.map(|option| &option.id).collect()
}

/// The end of a judge that reached its cap: the verdict `failed`, in place of the
/// alert `subject-job-failed`. `None` for a job of another kind.
///
/// `alerts` raises the alert, because it holds only while the draft waits for a
/// person.
pub(super) fn failure(state: &State, job: &Job, why: &str) -> Option<Batch> {
    draft_of(job)?;
    let reason = Words::new(format!("{} failed after {why}", job.job_id)).ok()?;
    let evidence = WordList::new(Vec::new()).ok()?;
    let failed = recorded(state, job, |subject| Judged::DecisionDefault {
        subject,
        verdict: Agreement::Failed,
        rated: None,
        irreversible_options: BTreeSet::new(),
        evidence,
        reason,
    });
    Some(failed.into_iter().collect())
}

/// The record of the first verdict on the job's draft.
fn recorded(
    state: &State,
    job: &Job,
    judged: impl FnOnce(DraftSubject) -> Judged,
) -> Option<EventBody> {
    let subject = draft_of(job)?;
    let decision = state.decisions.get(&subject.decision_id)?;
    let draft = decision.drafts.get(&subject.draft_no)?;
    let is_wanted = !decision.is_closed() && draft.verdict.is_none();
    is_wanted.then(|| {
        EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id: state.next_judgment_id(),
            job_id: job.job_id,
            judged: judged(subject.clone()),
        })
    })
}

/// One alert for each decision whose newest draft has the verdict `failed`:
/// nothing but a person goes on with it. The text is that of now, so a mark
/// that makes the decision the user's gives another one.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.decisions.values().filter_map(|decision| {
        let failed = failed(state, decision)?;
        let decision_id: &DecisionId = &decision.asked.decision_id;
        let draft_no = decision.drafts_ordered;
        Some(Alert {
            kind: AlertKind::DecisionJudgeFailed,
            subject: Subject::Decision {
                decision_id: decision_id.clone(),
            },
            detail: format!(
                "draft {draft_no} of {decision_id} has no verdict, and no other judge comes for it, \
                 so the option that it recommends does not apply by itself. {}. To answer it, {}. \
                 {}{}",
                state.whose_in_words(decision),
                decision.to_answer(Person::Driver, None),
                failed.judged.reason(),
                last_fault(state, failed)
            ),
        })
    })
}

/// The verdict `failed` on the draft that an answer has to name, while the
/// decision waits for one.
fn failed<'s>(state: &'s State, decision: &Decision) -> Option<&'s JudgmentRecorded> {
    let newest = decision.drafts.get(&decision.drafts_ordered)?;
    let judgment = state.judgments.get(&newest.verdict?)?;
    let has_failed = matches!(
        judgment.judged,
        Judged::DecisionDefault {
            verdict: Agreement::Failed,
            ..
        }
    );
    (has_failed && !decision.is_closed()).then_some(judgment)
}

/// What was wrong with the last result of the judge, if that ended it.
fn last_fault(state: &State, failed: &JudgmentRecorded) -> String {
    if let Some(job) = state.jobs.get(&failed.job_id)
        && let Some(last) = job.attempts.last()
        && let AttemptState::Dead {
            cause: Cause::InvalidResult,
            ..
        } = last.state
        && let Owner::Own { wait, .. } = &job.owner
        && let Some(failure) = &wait.last_failure
        && let Some(fault) = failure.schema_errors.first()
    {
        format!(", the last one: {fault}")
    } else {
        String::new()
    }
}
