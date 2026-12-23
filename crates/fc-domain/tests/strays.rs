//! Refusal 2 and F5-J47: the `Kill` of an attempt a host may not run is owed
//! in the outbox until the daemon answers it.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{fold, replay};
use fc_domain::*;
use serde_json::json;

/// An attempt no job of the core has.
const STRAY: AttemptRef = AttemptRef {
    job_id: JobId(99),
    attempt: 1,
};

fn ordered(host: &str) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at: STRAY,
        host_id: host.into(),
        reason: KillReason::Superseded,
    })
}

fn kill_of(host: &str, at: AttemptRef) -> Intent {
    Intent::Kill {
        at,
        host_id: host.into(),
        reason: KillReason::Superseded,
    }
}

fn cmd_acked(host: &str, kill_of: Option<AttemptRef>) -> EventBody {
    EventBody::HostCmdAcked(HostCmdAcked {
        host_id: host.into(),
        cmd_seq: 4,
        kill_of,
    })
}

/// The stray on `h1`, with a second enrolled and registered host `h2`.
fn stray_on_h1() -> Sim {
    let mut sim = Sim::ready();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    assert_eq!(sim.input(accept("h1", STRAY)), vec![ordered("h1")]);
    sim
}

#[test]
fn the_kill_of_a_stray_is_owed_until_the_daemon_acks_that_kill() {
    let mut sim = stray_on_h1();
    let owed = sim.state.outbox();

    // The ack of another command, and one of another attempt's `Kill`.
    sim.input(cmd_acked("h1", None));
    sim.input(cmd_acked("h1", Some(at(99, 2))));
    sim.input(cmd_acked("h2", Some(STRAY)));
    let after_other_acks = sim.state.outbox();
    sim.input(cmd_acked("h1", Some(STRAY)));

    assert_eq!(owed, vec![kill_of("h1", STRAY)]);
    assert_eq!(after_other_acks, owed);
    assert_eq!(sim.state.outbox(), vec![]);
}

/// The core stops between the decision and the send. Nothing but the log
/// survives, and the state of the log still owes the `Kill`.
#[test]
fn a_core_restart_does_not_forget_the_kill() {
    let mut sim = stray_on_h1();

    let on_boot = sim.boot(config(None));
    sim.input(register("h1", 16, &[]));

    assert_eq!(on_boot, vec![]);
    assert_eq!(fold(&sim.log).outbox(), vec![kill_of("h1", STRAY)]);
    assert_eq!(replay(&sim.log), Ok(sim.state.clone()));
}

#[test]
fn a_stray_that_ends_needs_no_kill() {
    let rejected = EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: STRAY,
        reason: RejectReason::WorktreeFailed,
        detail: String::new(),
    });
    for end in [
        death(STRAY, Cause::Cancelled),
        result(STRAY, json!({}), None),
        rejected,
    ] {
        let mut sim = stray_on_h1();

        sim.input(end.clone());

        assert_eq!(sim.state.outbox(), vec![], "{end:?}");
    }
}

/// The daemon reports `Accept` and then `Started`. A log from before F5-J47
/// has an order for each, and it must replay.
#[test]
fn each_report_of_a_stray_is_ordered_and_one_kill_is_owed() {
    let mut sim = stray_on_h1();

    let on_started = sim.input(started("h1", STRAY));
    let on_h2 = sim.input(accept("h2", STRAY));

    assert_eq!(on_started, vec![ordered("h1")]);
    assert_eq!(on_h2, vec![ordered("h2")]);
    assert_eq!(
        sim.state.outbox(),
        vec![kill_of("h1", STRAY), kill_of("h2", STRAY)]
    );
}

#[test]
fn a_stray_reported_again_after_the_ack_is_owed_another_kill() {
    let mut sim = stray_on_h1();
    sim.input(cmd_acked("h1", Some(STRAY)));

    let again = sim.input(started("h1", STRAY));

    assert_eq!(again, vec![ordered("h1")]);
    assert_eq!(sim.state.outbox(), vec![kill_of("h1", STRAY)]);
}

/// A suspect host may still answer. A lost one cannot, and if it returns its
/// `Register` is answered with KILL for each attempt it runs.
#[test]
fn a_host_that_is_lost_is_owed_no_kill() {
    let mut sim = stray_on_h1();

    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(569)).tick();
    let suspect = (
        sim.state.hosts[&HostId::from("h1")].state,
        sim.state.outbox(),
    );
    sim.advance(Span::secs(1)).tick();
    sim.tick();

    assert_eq!(suspect, (HostState::Suspect, vec![kill_of("h1", STRAY)]));
    assert_eq!(sim.state.hosts[&HostId::from("h1")].state, HostState::Lost);
    assert_eq!(sim.state.outbox(), vec![]);
}

/// A lost host can speak on a stream that outlived its silence. It is owed
/// the `Kill` for as long as it speaks.
#[test]
fn a_lost_host_that_speaks_is_owed_the_kill_until_it_is_silent_again() {
    let mut sim = Sim::ready();
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::mins(10)).tick();
    let lost = sim.state.hosts[&HostId::from("h1")].state;

    let on_accept = sim.input(accept("h1", STRAY));
    sim.advance(Span::secs(599)).tick();
    let speaking = sim.state.outbox();
    sim.advance(Span::secs(1)).tick();

    assert_eq!(lost, HostState::Lost);
    assert_eq!(on_accept, vec![ordered("h1")]);
    assert_eq!(speaking, vec![kill_of("h1", STRAY)]);
    assert_eq!(sim.state.outbox(), vec![]);
}

#[test]
fn a_v1_ack_names_no_kill() {
    let stored = Envelope {
        event_type: "host.cmd_acked".into(),
        version: 1,
        payload: json!({"host_id": "h1", "cmd_seq": 4}),
    };

    assert_eq!(
        EventBody::from_envelope(stored).ok(),
        Some(cmd_acked("h1", None))
    );
}
