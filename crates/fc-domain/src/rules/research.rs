//! The result of a `research` row: it finds something out and changes no code
//! (flow 5 §5.7).

use super::attempts::refuse;
use super::{Batch, at, finished, release};
use crate::event::EventBody;
use crate::model::{Applied, JobOutcome, ReleaseCause, ResultRefusal, TaskState, TransitionCause};
use crate::payload::{ResultApplied, TaskStateChanged};
use crate::result::parse_research_result;
use crate::state::{Attempt, Job, ReceivedResult, State, Task};

/// Ends the row with what its run found, which the fold puts into its brief. A
/// result that comes with a pushed head is refused, which counts: the run has no
/// tool that pushes, so what it says of itself is not so (F5-J151).
pub(super) fn result(
    state: &State,
    row: &Task,
    job: &Job,
    attempt: &Attempt,
    received: &ReceivedResult,
) -> Batch {
    let refuse = |refusal, reason| refuse(state, job, attempt, refusal, reason);
    let result = match parse_research_result(&received.payload) {
        Ok(result) => result,
        Err(reason) => return refuse(ResultRefusal::Schema, reason),
    };
    if result.names_a_branch || received.attestation.is_some() {
        let reason = "research changes no code, and the result comes with a branch";
        return refuse(ResultRefusal::PushedHead, reason.to_owned());
    }
    let mut out = vec![EventBody::ResultApplied(ResultApplied {
        at: at(job, attempt),
        outcome: Applied::Research,
    })];
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    out.push(EventBody::TaskStateChanged(TaskStateChanged {
        task_id: row.task_id,
        from: row.state.clone(),
        to: TaskState::Done { finished_by: None },
        cause: TransitionCause::Finish,
    }));
    out
}
