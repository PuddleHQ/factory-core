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

pub const FAILED: Option<Conclusion> = Some(Conclusion::Failure);

/// The head that the `n`th push brought. `sha(1)` is [`HEAD`].
pub fn sha(n: usize) -> String {
    n.to_string().repeat(40)
}

pub fn show(sim: &mut Sim, sha: &str, change: impl FnOnce(&mut PrObserved)) -> Vec<EventBody> {
    let mut shown = seen(7, sha);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

pub fn show_red(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.checks[0].conclusion = FAILED)
}

/// The run of the round pushes `sha`, and `ci` fails there too.
pub fn next_red_head(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    repair(sim, sha);
    show_red(sim, sha)
}

/// `ci` failed on the first head and on those of two rounds. The third round, T-4,
/// has pushed the fourth head, which no answer of GitHub shows yet.
pub fn pushed_three_times() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    show_red(&mut sim, HEAD);
    for n in [2, 3] {
        next_red_head(&mut sim, &sha(n));
    }
    repair(&mut sim, &sha(4));
    sim
}

/// The investigator T-5 has a run for the fourth head.
pub fn looks_into() -> Sim {
    let mut sim = pushed_three_times();
    show_red(&mut sim, &sha(4));
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));
    sim
}

pub fn alerts(sim: &Sim) -> Vec<(AlertKind, &str)> {
    let alerts = sim.state.alerts.iter();
    alerts
        .map(|alert| (alert.kind, alert.detail.as_str()))
        .collect()
}

/// What a person can do, at the end of each alert on the pull request.
pub fn way_out(why: &str) -> String {
    format!("{why}. `core task unstick T-1 --surgery <S-n> --reason <text>` starts a run of T-1")
}

pub fn stop(scope: StopScope) -> EventBody {
    EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    })
}

/// Each run after the investigator pushes a red head, for as long as the core
/// starts one: the numbers of the rows. Every investigator plans for a fixer.
pub fn to_the_end(sim: &mut Sim) {
    for n in 5.. {
        assert!(n < 20, "an endless repair");
        let next = format!("{n:040}");
        if red_investigator(sim).is_some() {
            let record = sim.state.landing(&pr(7)).expect("a pull request");
            let head = record.head_sha.clone();
            investigated(sim, &plan("fixer"), &head);
        }
        if fix_round(sim).is_none() {
            return;
        }
        next_red_head(sim, &next);
    }
}
