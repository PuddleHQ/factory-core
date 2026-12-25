//! A drafter, a judge and what they answer, in a `Sim` (flow 2 §4 and §5).

use super::Sim;
use super::decisions::{drafter_answer, judge_answer, row_of};
use fc_domain::decision::DraftSubject;
use fc_domain::model::{JobState, TaskState, TasklessWork};
use fc_domain::*;
use serde_json::Value;

pub fn drafter_result(at: AttemptRef, payload: &Value) -> EventBody {
    super::result(at, drafter_answer(payload), None)
}

/// The newest attempt of the drafter of a draft, once it runs.
pub fn start_drafter(sim: &mut Sim, id: &str, draft_no: u32) -> AttemptRef {
    start(sim, id, draft_no, TasklessWork::draft)
}

/// The same of its judge.
pub fn start_judge(sim: &mut Sim, id: &str, draft_no: u32) -> AttemptRef {
    start(sim, id, draft_no, TasklessWork::judged_draft)
}

fn start(
    sim: &mut Sim,
    id: &str,
    draft_no: u32,
    subject: impl Fn(&TasklessWork) -> Option<&DraftSubject>,
) -> AttemptRef {
    let mut jobs = sim.state.jobs.values();
    let job = jobs.find(|job| {
        let state::Owner::Own { job: taskless, .. } = &job.owner else {
            return false;
        };
        let draft = subject(&taskless.work);
        job.state == JobState::Active
            && draft.is_some_and(|d| d.decision_id.0 == id && d.draft_no == draft_no)
    });
    let job = job.expect("a job of the draft");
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

pub fn judge_result(at: AttemptRef, payload: &Value) -> EventBody {
    super::result(at, judge_answer(payload), None)
}

/// The result of the judge of a draft.
pub fn judge_draft(sim: &mut Sim, id: &str, draft_no: u32, payload: &Value) -> Vec<EventBody> {
    let at = start_judge(sim, id, draft_no);
    sim.input(judge_result(at, payload))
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

/// The most rows of an option with the most deps, on a board where each dep is the
/// first of a chain of `chain` tasks that handed their work on.
pub fn rows_on_chains(sim: &mut Sim, chain: u64) -> Vec<Value> {
    let first = |n: u64| 1 + n * (chain + 1);
    for n in 1..first(10) {
        sim.state.apply(&Event {
            seq: sim.state.last_seq + 1,
            recorded_at: sim.state.now,
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::TaskCreated(super::without_area(n)),
        });
        let is_last = n % (chain + 1) == 0;
        let finished_by = (!is_last).then_some(TaskId(n + 1));
        let task = sim.state.tasks.entry(TaskId(n));
        task.and_modify(|task| task.state = TaskState::Done { finished_by });
    }
    let deps: Vec<String> = (0..10).map(|n| format!("T-{}", first(n))).collect();
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    (0..20).map(|n| row_of(&format!("r{n}"), &deps)).collect()
}
