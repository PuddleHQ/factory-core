//! The result of a fixer: the run of a fix row, which repairs the pull request
//! of another row on that row's branch (flow 5 §5.2).

use super::attempts::{attested, fifth_handover, follow_up_rows, refuse, unknown_dep};
use super::raise::Asked;
use super::{Batch, at, death, finished, release};
use crate::event::EventBody;
use crate::model::{
    Applied, AttestedBy, Cause, FixerOutcome, JobOutcome, ReleaseCause, ResultRefusal,
};
use crate::payload::{PrHeadAttested, ResultApplied};
use crate::result::{FixerEnd, parse_fixer_result};
use crate::state::{Attempt, Job, ReceivedResult, State, Task};

/// Applies the result of a fix row, or refuses it, which counts.
///
/// A `finish` leaves the row `running`: a fix counts only once it is merged
/// and the integration branch is green after it (flow 1 §4). The head that it
/// pushed is recorded for the pull request, whose own row stays as it is.
pub(super) fn result(
    state: &State,
    row: &Task,
    job: &Job,
    attempt: &Attempt,
    received: &ReceivedResult,
) -> Batch {
    let refuse = |refusal, reason| refuse(state, job, attempt, refusal, reason);
    let Some(fix) = &row.fix_of else {
        let reason = format!("{} repairs no pull request", row.task_id);
        return refuse(ResultRefusal::Schema, reason);
    };
    let result = match parse_fixer_result(&received.payload) {
        Ok(result) => result,
        Err(reason) => return refuse(ResultRefusal::Schema, reason),
    };
    if let Some(reason) = unknown_dep(state, &result.follow_ups) {
        return refuse(ResultRefusal::UnknownTask, reason);
    }
    let at = at(job, attempt);
    // A run that repairs asks nothing: what it cannot settle goes back to a person
    // with its pull request (flow 1 §4).
    let asked = Asked {
        questions: &[],
        needs_decision: None,
        follow_ups: &result.follow_ups,
    };
    let needs = match asked.raise(state, row, attempt, at) {
        Ok(raised) => raised.needs,
        Err(why) => return refuse(why.refusal, why.reason),
    };
    let applied = |outcome| {
        EventBody::ResultApplied(ResultApplied {
            at,
            outcome: Applied::Fixer { outcome },
        })
    };
    // A follow-up is work of the owner's, not a repair that goes before all
    // other work (F5-J124).
    let owner = state.tasks.get(&fix.task_id).unwrap_or(row);
    let follow_ups = follow_up_rows(state, row, owner, &result.follow_ups, &needs);
    let FixerEnd::Finish { branch: claim } = result.end else {
        let mut out = vec![applied(FixerOutcome::Checkpoint)];
        out.extend(follow_ups);
        let (cause, by) = (Cause::Checkpoint, AttestedBy::Result);
        out.extend(death(state, job, attempt, cause, by, None));
        out.extend(fifth_handover(row, job, received));
        return out;
    };
    if let Err(reason) = attested(row, received, &claim) {
        return refuse(ResultRefusal::UnattestedHead, reason);
    }
    // Not the head that this attempt started from: an attempt before it can
    // have pushed the repair and died (F5-J121).
    if claim.head_sha == fix.head_sha {
        let reason = format!("the head of {} did not move", row.branch());
        return refuse(ResultRefusal::UnmovedHead, reason);
    }
    let mut out = vec![applied(FixerOutcome::Finish)];
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    out.extend(follow_ups);
    out.push(EventBody::PrHeadAttested(PrHeadAttested {
        pr: fix.pr_ref(),
        head_sha: claim.head_sha,
        at,
    }));
    out
}
