//! `next_due` and `silence` for hosts that never spoke and attempts with
//! clocks running.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::*;

fn enrolled_before_boot() -> State {
    let mut state = State::default();
    state.apply(&Event {
        seq: 1,
        recorded_at: T0,
        actor: Actor::User,
        idem_key: None,
        body: enrol_host("h1"),
    });
    state
}

#[test]
fn a_host_that_never_spoke_before_any_boot_has_no_silence_and_no_due_time() {
    let state = enrolled_before_boot();

    assert_eq!(state.silence(&state.hosts[&HostId::from("h1")]), Span(0));
    assert_eq!(state.next_due(), None);
}

#[test]
fn an_enrolled_host_that_never_registered_leaves_only_the_alert_that_nothing_runs() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_host("h1"));
    sim.advance(Span::secs(45));

    assert_eq!(sim.state.next_due(), Some(T0 + Span::hours(2)));
    assert_eq!(
        sim.state.silence(&sim.state.hosts[&HostId::from("h1")]),
        Span::secs(0)
    );
    sim.tick();
    assert_eq!(
        sim.state.silence(&sim.state.hosts[&HostId::from("h1")]),
        Span::secs(45)
    );
}

#[test]
fn an_unclassified_death_waits_under_the_hosts_lease() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    sim.advance(Span::secs(5));

    sim.input(death(at, Cause::Unknown));

    assert!(
        sim.state
            .attempt(at)
            .is_some_and(|a| a.death_report.is_some())
    );
    assert_eq!(sim.state.next_due(), Some(T0 + Span::secs(35)));
}

#[test]
fn an_attempt_not_yet_started_is_due_at_its_start_deadline_under_the_lease() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);

    assert_eq!(sim.attempt_state(at), state::AttemptState::Assigned);
    assert_eq!(sim.state.next_due(), Some(T0 + Span::secs(30)));
}

#[test]
fn a_due_time_that_is_now_is_not_due_again() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    sim.input(add_task(1, Priority::P2));
    let backoff = |not_before| {
        let mut state = sim.state.clone();
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: T0,
            actor: Actor::Core,
            idem_key: None,
            body: changed(
                1,
                queued(None),
                queued(Some(not_before)),
                TransitionCause::Relaunch,
            ),
        });
        state.next_due()
    };

    // Nothing runs, so `idle` is due 2 h after the boot.
    assert_eq!(backoff(T0), Some(T0 + Span::hours(2)));
    assert_eq!(backoff(T0 + Span(1)), Some(T0 + Span(1)));
}
