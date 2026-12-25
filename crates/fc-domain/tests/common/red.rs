//! The investigator of pull request 7 of T-1, which its fix rounds left red, in a
//! `Sim` (flow 1 §4, flow 5 §5.3).

use super::*;
use fc_domain::model::TaskKind;

/// The row of the investigator that runs, and its run.
pub fn red_investigator(sim: &Sim) -> Option<(u64, AttemptRef)> {
    let at = fix_round(sim)?;
    let row = sim.state.task_of(&sim.state.jobs[&at.job_id])?;
    (row.kind == TaskKind::Investigator).then_some((row.task_id.0, at))
}

/// A result of the mode `red` that leaves the branch of T-1 at `sha`. `payload` has
/// the verdict and what belongs to it.
pub fn red_finding(payload: &Value, sha: &str) -> Value {
    let mut whole = json!({
        "mode": "red",
        "root_cause": "the parser reads the length before it is written",
        "branch": {"name": "task/T-1", "head_sha": sha},
    });
    for (name, value) in payload.as_object().into_iter().flatten() {
        whole[name] = value.clone();
    }
    json!({"schema": "investigator/1", "kind": "investigator", "payload": whole,
        "brief_final": brief_final()})
}

/// What the plan of [`plan`] asks for.
pub const STEP: &str = "write the length first in src/parser.rs, until `cargo test` passes";

pub fn plan(handoff: &str) -> Value {
    json!({"verdict": "plan", "plan": {"steps": [STEP], "handoff": handoff}})
}

/// The question of [`redesign`].
pub const QUESTION: &str = "Which of the two formats stays?";

pub fn redesign() -> Value {
    json!({"verdict": "needs-redesign", "redesign_question": QUESTION})
}

/// The investigator that runs ends with `payload` and leaves the branch at `sha`,
/// where the daemon reads it.
pub fn investigated(sim: &mut Sim, payload: &Value, sha: &str) -> Vec<EventBody> {
    let (_, at) = red_investigator(sim).expect("an investigator with a run");
    sim.start(at);
    // The end is later than the last answer of GitHub, as it always is.
    sim.input(turn(at, 1));
    sim.advance(Span::secs(1));
    let read = Some(attestation("task/T-1", sha));
    sim.input(result(at, red_finding(payload, sha), read))
}
