//! Records the logs that later code must still replay: `skeleton-v1-scenes.jsonl`
//! and the two `v1-refused-kind-*.jsonl` beside this file. It is no test of
//! this tree. It ran against the code of 044e0be:
//!
//! ```text
//! git archive 044e0be | tar -x -C <dir>
//! cp record_044e0be.rs <dir>/crates/fc-domain/tests/record.rs
//! cd <dir> && FIXTURES_OUT=<out> cargo test -p fc-domain --test record
//! ```
//!
//! A log recorded by later code proves nothing about the old code's texts.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::replay;
use fc_domain::*;
use serde_json::json;

fn write(name: &str, sim: &Sim) {
    let out = std::env::var("FIXTURES_OUT").expect("FIXTURES_OUT names a directory");
    replay(&sim.log).expect("the recording code replays its own log");
    let mut text = String::new();
    for event in &sim.log {
        text.push_str(&serde_json::to_string(event).unwrap());
        text.push('\n');
    }
    std::fs::write(format!("{out}/{name}"), text).unwrap();
}

fn live(sim: &Sim) -> Option<AttemptRef> {
    sim.state.live_attempts().next().map(|(job, attempt)| AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    })
}

fn run(sim: &mut Sim) -> AttemptRef {
    let at = live(sim).expect("an attempt is live");
    sim.start(at);
    at
}

fn one_slot(boot: &str) -> EventBody {
    let mut registration = registration("h1", 16, &[]);
    registration.boot_id = boot.into();
    registration.runtimes = vec![runtime(true, 1)];
    EventBody::HostRegistered(registration)
}

#[test]
fn record_refused_kinds() {
    for kind in ["fixer", "review"] {
        let (mut sim, at) = Sim::running();
        let mut payload = worker_payload(&json!({"outcome": "finish"}));
        payload["kind"] = json!(kind);
        sim.input(result(at, payload, None));
        write(&format!("v1-refused-kind-{kind}.jsonl"), &sim);
    }
}

fn next(sim: &mut Sim) -> AttemptRef {
    if live(sim).is_none() {
        sim.wait(Span::secs(900));
    }
    let at = run(sim);
    sim.wait(Span::secs(60));
    at
}

#[test]
fn record_scenes() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    sim.input(settings_applied());
    sim.input(enrol_host("h1"));
    sim.input(one_slot("h1-boot"));
    let finish = worker_payload(&json!({"outcome": "finish"}));
    let headless =
        worker_payload(&json!({"outcome": "finish", "branch": {"name": "task/T-1"}}));

    // Two rows wait for the one slot that T-1 holds.
    sim.input(add_task(1, Priority::P2));
    sim.input(add_task(2, Priority::P2));
    sim.input(add_task(3, Priority::P0));

    // A refused result: the branch has no head.
    let at = next(&mut sim);
    sim.input(result(at, headless.clone(), None));

    // A checkpoint.
    let at = next(&mut sim);
    sim.input(result(at, worker_payload(&json!({"outcome": "checkpoint"})), None));

    // A follow-up.
    let at = next(&mut sim);
    sim.input(result(
        at,
        worker_payload(&json!({
            "outcome": "finish",
            "follow_ups": [{
                "name": "tidy the docs",
                "text": "the README is stale",
                "footprint": {"files": ["README.md"], "area": "docs"},
                "required_tags": ["linux"],
                "deps": []
            }]
        })),
        None,
    ));

    // A network death, with its backoff.
    let at = next(&mut sim);
    sim.input(death(at, Cause::Network));

    // Refused results up to the relaunch cap, then an unstick.
    let at = next(&mut sim);
    let capped = sim.state.jobs[&at.job_id].task_id;
    sim.input(result(at, headless.clone(), None));
    for _ in 0..20 {
        if matches!(sim.state.tasks[&capped].state, TaskState::Blocked { .. }) {
            break;
        }
        let at = next(&mut sim);
        let payload = if sim.state.jobs[&at.job_id].task_id == capped {
            headless.clone()
        } else {
            finish.clone()
        };
        sim.input(result(at, payload, None));
    }
    assert!(matches!(sim.state.tasks[&capped].state, TaskState::Blocked { .. }));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: capped,
        reason: "the branch is repaired".into(),
    }));
    for _ in 0..20 {
        if live(&sim).is_none() {
            sim.wait(Span::secs(900));
        }
        if live(&sim).is_none() {
            break;
        }
        let at = next(&mut sim);
        sim.input(result(at, finish.clone(), None));
    }
    assert_eq!(live(&sim), None);

    // The host is lost with an attempt on it, and returns.
    sim.input(add_task(9, Priority::P1));
    run(&mut sim);
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(570)).tick();
    sim.input(one_slot("h1-boot-2"));

    write("skeleton-v1-scenes.jsonl", &sim);
}
