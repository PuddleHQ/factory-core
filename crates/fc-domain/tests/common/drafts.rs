//! A drafter and what it answers, in a `Sim` (flow 2 §4).

use super::Sim;
use super::decisions::drafter_answer;
use fc_domain::model::JobState;
use fc_domain::*;
use serde_json::Value;

pub fn drafter_result(at: AttemptRef, payload: &Value) -> EventBody {
    super::result(at, drafter_answer(payload), None)
}

/// The newest attempt of the drafter of a draft, once it runs.
pub fn start_drafter(sim: &mut Sim, id: &str, draft_no: u32) -> AttemptRef {
    let mut jobs = sim.state.jobs.values();
    let job = jobs.find(|job| {
        let state::Owner::Own { job: taskless, .. } = &job.owner else {
            return false;
        };
        let draft = taskless.work.draft();
        job.state == JobState::Active
            && draft.is_some_and(|d| d.decision_id.0 == id && d.draft_no == draft_no)
    });
    let job = job.expect("a drafter");
    let attempt = job.attempts.last().expect("an attempt").no;
    let at = super::at(job.job_id.0, attempt);
    sim.start(at);
    at
}

/// The result of the drafter of a draft.
pub fn draft(sim: &mut Sim, id: &str, draft_no: u32, payload: &Value) -> Vec<EventBody> {
    let at = start_drafter(sim, id, draft_no);
    sim.input(drafter_result(at, payload))
}

/// Why the core refused a result, if it did.
pub fn refused(decisions: &[EventBody]) -> Option<&str> {
    decisions.iter().find_map(|decision| {
        let EventBody::ResultRefused(refused) = decision else {
            return None;
        };
        Some(refused.reason.as_str())
    })
}
