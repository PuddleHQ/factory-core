//! F5-J91: a host that registers again and again, and never gets as far as a
//! heartbeat, raises one alert that names it and the likely cause.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

const UNREADABLE: &str = "its daemon registered 10 times within 10 min, and no session lasted \
     until a heartbeat. The likely cause is a message that one end cannot read: it ends each \
     session, and nothing behind it arrives. The log of the core or of the daemon says which";
const RESTARTS: &str = "its daemon registered 10 times within 10 min, each time under another \
     boot id, and no session lasted until a heartbeat. The likely cause is a daemon that ends \
     soon after its start, or two daemons with the token of this host";

fn alert(detail: &str) -> Alert {
    Alert {
        kind: AlertKind::HostReconnects,
        subject: Subject::Host {
            host_id: "h1".into(),
        },
        detail: detail.into(),
    }
}

/// A `Register` of the daemon boot `boot_id`.
fn register_as(boot_id: &str) -> EventBody {
    EventBody::HostRegistered(HostRegistered {
        boot_id: boot_id.into(),
        ..registration("h1", 16, &[])
    })
}

/// `times` registrations of the same daemon, one every `every`.
fn reconnect(sim: &mut Sim, times: u32, every: Span) {
    for _ in 0..times {
        sim.advance(every);
        sim.input(register("h1", 16, &[]));
    }
}

/// `Sim::ready` with a first session that has shown that it works.
fn linked() -> Sim {
    let mut sim = Sim::ready();
    sim.input(heartbeat("h1"));
    sim
}

/// Issue 59: 41 registrations in 45 s.
#[test]
fn a_host_that_registers_without_end_raises_one_alert_until_a_heartbeat() {
    let mut sim = linked();

    reconnect(&mut sim, 9, Span(1_100));
    let after_nine = sim.state.alerts.clone();
    sim.advance(Span(1_100));
    let on_the_tenth = sim.input(register("h1", 16, &[]));
    reconnect(&mut sim, 31, Span(1_100));
    let after_all = sim.state.alerts.clone();
    let on_a_heartbeat = sim.input(heartbeat("h1"));

    assert_eq!(after_nine, []);
    assert!(on_the_tenth.contains(&EventBody::AlertRaised(alert(UNREADABLE))));
    assert_eq!(after_all, [alert(UNREADABLE)]);
    assert_eq!(on_a_heartbeat, [EventBody::AlertCleared(alert(UNREADABLE))]);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// The first registrations of a loop leave the span, and the loop goes on.
#[test]
fn a_loop_that_outlasts_the_span_keeps_its_alert() {
    let mut sim = linked();

    reconnect(&mut sim, 60 * 25, Span::secs(1));

    assert!(sim.state.alerts.contains(&alert(UNREADABLE)));
    assert_eq!(sim.state.hosts[&"h1".into()].unproven.len(), 10);
}

/// A daemon that ends soon after its start has a new boot id each time. One
/// that restarts once while it loops does not change the likely cause.
#[test]
fn the_alert_names_another_cause_when_each_registration_is_a_new_boot() {
    let mut sim = linked();
    for n in 0..10 {
        sim.advance(Span::secs(5));
        sim.input(register_as(&format!("boot-{n}")));
    }
    let of_restarts = sim.state.alerts.clone();
    sim.advance(Span::secs(5));
    sim.input(register_as("boot-9"));
    let of_a_session = sim.state.alerts.clone();
    sim.advance(Span::secs(5));
    sim.input(register_as("boot-10"));

    assert_eq!(of_restarts, [alert(RESTARTS)]);
    assert_eq!(of_a_session, [alert(UNREADABLE)]);
    assert_eq!(sim.state.alerts, of_a_session);
    sim.assert_replays();
}

/// The host fell silent, or its sessions last now: the alert goes by itself.
#[test]
fn the_alert_ends_when_the_registrations_are_no_longer_close_together() {
    let mut sim = linked();
    let first = sim.clock + Span::secs(1);
    reconnect(&mut sim, 10, Span::secs(1));

    sim.clock = first + Span(knobs::RECONNECTS_SPAN.0 - 1);
    sim.tick();
    let before = sim.state.alerts.clone();
    sim.advance(Span(1));
    let after = sim.tick();

    assert_eq!(before, [alert(UNREADABLE)]);
    assert!(after.contains(&EventBody::AlertCleared(alert(UNREADABLE))));
    sim.assert_replays();
}

/// A daemon that restarts for an update, a laptop that sleeps and wakes for
/// less than a heartbeat each time, and a network that drops all the time but
/// lets a heartbeat through.
#[test]
fn a_host_that_works_raises_no_alert_however_often_it_registers() {
    let mut updated = linked();
    for boot in ["boot-2", "boot-3"] {
        updated.advance(Span::secs(3));
        updated.input(register_as(boot));
    }
    updated.wait(Span::mins(20));

    let mut asleep = linked();
    reconnect(&mut asleep, 40, Span::mins(5));

    let mut flapping = linked();
    for _ in 0..40 {
        reconnect(&mut flapping, 9, Span::secs(1));
        flapping.input(heartbeat("h1"));
    }

    for sim in [updated, asleep, flapping] {
        let raised = sim.log.iter().filter(
            |e| matches!(&e.body, EventBody::AlertRaised(a) if a.kind == AlertKind::HostReconnects),
        );
        assert_eq!(raised.count(), 0);
        sim.assert_replays();
    }
}

/// Each start of the core ends every session. That is no fault of the host.
#[test]
fn a_core_that_starts_again_and_again_blames_no_host() {
    let mut sim = linked();
    for _ in 0..4 {
        reconnect(&mut sim, 9, Span::secs(1));
        sim.boot(config(None));
    }
    reconnect(&mut sim, 9, Span::secs(1));

    assert_eq!(sim.state.alerts, []);
}
