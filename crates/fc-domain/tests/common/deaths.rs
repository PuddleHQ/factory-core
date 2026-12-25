//! The deaths of a task's runs, and the investigator that looks into them, in a
//! `Sim` (flow 5 §5.3).

use super::Sim;
use fc_domain::model::{Cause, DeathsSubject, JobState};
use fc_domain::*;
use serde_json::{Value, json};

/// Each investigator in the state: its job, what it looks into and how it stands.
pub fn investigators(sim: &Sim) -> Vec<(u64, DeathsSubject, JobState)> {
    let jobs = sim.state.jobs.values();
    jobs.filter_map(|job| {
        let state::Owner::Own { job: taskless, .. } = &job.owner else {
            return None;
        };
        let deaths = taskless.work.deaths()?;
        Some((job.job_id.0, *deaths, job.state))
    })
    .collect()
}

/// The deaths of T-`task` in J-`job`, whose attempt `attempt` reached the cap.
pub fn cap(task: u64, job: u64, attempt: u32) -> DeathsSubject {
    DeathsSubject {
        task_id: TaskId(task),
        job_id: JobId(job),
        attempt,
    }
}

/// Lets the runs of T-`n` end without a result until it is at its cap. Each
/// death counts, and the next run starts in the same pass. A task that ends before that
/// has no next run.
pub fn reach_the_cap(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    loop {
        let run = sim.current(n);
        sim.start(run);
        let decisions = sim.input(super::death(run, Cause::InvalidResult));
        let state = sim.task_state(n);
        if state.is_terminal() || matches!(state, model::TaskState::Blocked { .. }) {
            return decisions;
        }
    }
}

/// The newest attempt of the investigator at work, once it runs.
pub fn start_investigator(sim: &mut Sim) -> AttemptRef {
    let at = investigation(sim).expect("an investigator with a run");
    sim.start(at);
    at
}

/// The run of the investigator at work, if it has one.
fn investigation(sim: &Sim) -> Option<AttemptRef> {
    let mut active = investigators(sim).into_iter();
    let (job, _, _) = active.find(|(_, _, state)| *state == JobState::Active)?;
    let attempts = &sim.state.jobs.get(&JobId(job))?.attempts;
    let last = attempts.last().filter(|run| run.state.is_live())?;
    Some(super::at(job, last.no))
}

/// Lets each run of the investigator at work end without a result, so that the
/// task stays at its cap.
pub fn fail_investigator(sim: &mut Sim) {
    while let Some(at) = investigation(sim) {
        sim.start(at);
        sim.input(super::death(at, Cause::InvalidResult));
    }
}

/// What an investigator says of one death: `infrastructure` with a cause, or
/// `task`.
pub fn entry(attempt: u32, infra_cause: Option<&str>) -> Value {
    let evidence = format!("what the record says of attempt {attempt}");
    match infra_cause {
        Some(cause) => json!({"attempt": attempt, "class": "infrastructure",
            "infra_cause": cause, "evidence": evidence}),
        None => json!({"attempt": attempt, "class": "task", "evidence": evidence}),
    }
}

pub fn finding(classification: &[Value], root_cause: &str) -> Value {
    json!({
        "schema": "investigator/1", "kind": "investigator",
        "payload": {
            "mode": "deaths",
            "classification": classification,
            "root_cause": root_cause,
        },
        "brief_final": super::brief_final(),
    })
}

/// The answer that puts the first `infrastructure` of the counted deaths of the
/// job down to a lost host, and the others to the task.
pub fn death_verdict(sim: &Sim, job: u64, infrastructure: usize) -> Value {
    let counted = sim.state.jobs[&JobId(job)].counted();
    let entries = counted
        .enumerate()
        .map(|(n, attempt)| entry(attempt.no, (n < infrastructure).then_some("host-lost")));
    let entries: Vec<Value> = entries.collect();
    finding(&entries, "the host went away")
}
