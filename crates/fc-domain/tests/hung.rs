//! Flow 5 §7.5: hung runs (J89, revised 2026-12-20).

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

fn kill(at: AttemptRef, reason: KillReason) -> Vec<EventBody> {
    vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason,
    })]
}

#[test]
fn a_run_with_no_runtime_event_for_run_idle_min_is_killed() {
    let (mut sim, at) = Sim::running();

    let early = sim.wait(Span::secs(1_180));
    let at_the_limit = sim.wait(Span::secs(20));
    // Up to the kill deadline, which is another rule's (F5-J55).
    let later = sim.wait(Span::secs(280));

    assert_eq!(early, vec![]);
    assert_eq!(at_the_limit, kill(at, KillReason::HungIdle));
    assert_eq!(later, vec![]);
}

#[test]
fn a_hung_run_dies_unknown_which_counts() {
    let (mut sim, at) = Sim::running();
    sim.wait(Span::mins(20));

    let decisions = sim.input(death(at, Cause::Unknown));

    assert_eq!(
        decisions[0],
        classified(at, Cause::Unknown, AttestedBy::Daemon, true)
    );
}

#[test]
fn a_runtime_event_restarts_the_idle_clock() {
    let (mut sim, at) = Sim::running();
    sim.wait(Span::mins(10));
    sim.input(turn(at, 1));

    let early = sim.wait(Span::secs(1_180));
    let at_the_limit = sim.wait(Span::secs(20));

    assert_eq!(early, vec![]);
    assert_eq!(at_the_limit, kill(at, KillReason::HungIdle));
}

#[test]
fn heartbeats_and_resource_samples_are_not_activity() {
    let (mut sim, at) = Sim::running();
    sim.wait(Span::mins(19));
    sim.input(EventBody::ResourceSampled(ResourceSampled {
        host_id: "h1".into(),
        at,
        usage: Size {
            cores_milli: 3_500,
            ram_mb: 6_000,
            disk_mb: 900,
        },
    }));

    let decisions = sim.wait(Span::mins(1));

    assert_eq!(decisions, kill(at, KillReason::HungIdle));
}

#[test]
fn the_idle_clock_is_paused_while_a_tool_call_is_open() {
    let (mut sim, at) = Sim::running();
    sim.input(tool_use(at, "toolu_1"));

    let during_the_call = sim.wait(Span::hours(1));
    sim.input(tool_result(at, "toolu_1"));
    let early = sim.wait(Span::secs(1_180));
    let at_the_limit = sim.wait(Span::secs(20));

    // The clock starts again from the tool result.
    assert_eq!(during_the_call, vec![]);
    assert_eq!(early, vec![]);
    assert_eq!(at_the_limit, kill(at, KillReason::HungIdle));
}

#[test]
fn a_result_for_another_tool_call_does_not_close_the_open_one() {
    let (mut sim, at) = Sim::running();
    sim.input(tool_use(at, "toolu_1"));
    sim.input(tool_use(at, "toolu_2"));
    sim.input(tool_result(at, "toolu_2"));

    let decisions = sim.wait(Span::mins(30));

    assert_eq!(decisions, vec![]);
}

#[test]
fn the_wall_cap_runs_during_a_tool_call() {
    let (mut sim, at) = Sim::running();
    sim.input(tool_use(at, "toolu_1"));

    let early = sim.wait(Span::secs(3 * 3_600 - 20));
    let at_the_cap = sim.wait(Span::secs(20));

    assert_eq!(early, vec![]);
    assert_eq!(at_the_cap, kill(at, KillReason::HungWall));
}
