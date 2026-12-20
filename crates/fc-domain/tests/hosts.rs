//! Flow 5 §1.4 and §3.3–3.6: suspect, lost, core-up counting and re-register.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;

fn silence(variant: fn(HostSilence) -> EventBody, silence_s: i64) -> EventBody {
    variant(HostSilence {
        host_id: "h1".into(),
        silence_s,
    })
}

#[test]
fn a_host_silent_for_the_lease_is_suspect_and_nothing_new_is_placed_on_it() {
    let mut sim = Sim::ready();

    let early = sim.advance(Span::secs(29)).tick();
    let at_the_lease = sim.advance(Span::secs(1)).tick();
    let placed = sim.input(add_task(1, Priority::P0));

    assert_eq!(early, vec![]);
    assert_eq!(at_the_lease, vec![silence(EventBody::HostSuspect, 30)]);
    assert_eq!(placed, vec![]);
}

#[test]
fn a_suspect_host_that_speaks_again_recovers_and_takes_work() {
    let mut sim = Sim::ready();
    sim.advance(Span::secs(30)).tick();
    sim.input(add_task(1, Priority::P0));

    let decisions = sim.input(heartbeat("h1"));

    assert_eq!(decisions[0], silence(EventBody::HostRecovered, 0));
    assert_eq!(decisions[1], job_created(sim.current(1).job_id.0, 1));
}

#[test]
fn a_suspect_host_keeps_its_reservations_until_it_is_lost() {
    let (mut sim, at) = Sim::running();

    sim.advance(Span::secs(30)).tick();
    let while_suspect = sim.state.reserved_on(&"h1".into());
    let early = sim.advance(Span::secs(569)).tick();
    let lost = sim.advance(Span::secs(1)).tick();

    assert_eq!(while_suspect, WORKER_SIZE);
    assert_eq!(early, vec![]);
    // One transaction: the host, then its attempt dies `host-lost`, not
    // counted, and the task requeues with no timer.
    assert_eq!(
        lost,
        vec![
            silence(EventBody::HostLost, 600),
            classified(at, Cause::HostLost, AttestedBy::Core, false),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                queued(None),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
        ]
    );
    assert_eq!(sim.state.reserved_on(&"h1".into()), Size::default());
}

#[test]
fn a_task_of_a_lost_host_relaunches_on_another_host_with_the_tags() {
    let (mut sim, at) = Sim::running();
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(570)).tick();
    sim.input(enrol_host("h2"));

    let decisions = sim.input(register("h2", 16, &[]));

    let second = AttemptRef {
        job_id: at.job_id,
        attempt: 2,
    };
    assert_eq!(
        decisions[1],
        attempt_created(second, "h2", AttemptReason::Infra)
    );
}

#[test]
fn host_silence_counts_only_the_cores_uptime_since_its_current_boot() {
    let (mut sim, at) = Sim::running();

    // The core is down for an hour, then boots: no host is lost for that.
    sim.advance(Span::hours(1));
    let on_boot = sim.boot(config(None));
    let at_the_lease = sim.advance(Span::secs(30)).tick();
    let early = sim.advance(Span::secs(569)).tick();
    let lost = sim.advance(Span::secs(1)).tick();

    assert_eq!(on_boot, vec![]);
    assert_eq!(at_the_lease, vec![silence(EventBody::HostSuspect, 30)]);
    assert_eq!(early, vec![]);
    assert_eq!(
        lost[..2],
        [
            silence(EventBody::HostLost, 600),
            classified(at, Cause::HostLost, AttestedBy::Core, false),
        ]
    );
}

#[test]
fn a_core_boot_alone_does_not_recover_a_suspect_host() {
    let mut sim = Sim::ready();
    sim.advance(Span::secs(30)).tick();

    sim.advance(Span::mins(5));
    sim.boot(config(None));
    let after_boot = sim.advance(Span::secs(1)).tick();

    assert_eq!(after_boot, vec![]);
    assert_eq!(
        sim.state.hosts[&HostId::from("h1")].state,
        HostState::Suspect
    );
}

#[test]
fn a_running_attempt_reported_at_register_is_killed_and_relaunched_uncounted() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(register("h1", 16, &[at]));

    let mut expected = vec![
        EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at,
                action: DispositionAction::Kill,
            }],
        }),
        classified(at, Cause::CoreRestart, AttestedBy::Core, false),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(
        common::at(13, 2),
        1,
        queued(None),
        AttemptReason::CoreRestart,
    ));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_zombie_attempt_reported_at_register_is_answered_with_kill_only() {
    let mut sim = Sim::ready();
    let zombie = common::at(99, 1);

    let decisions = sim.input(register("h1", 16, &[zombie]));

    assert_eq!(
        decisions,
        vec![EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at: zombie,
                action: DispositionAction::Kill
            }],
        })]
    );
}

#[test]
fn an_attempt_the_daemon_does_not_report_at_register_is_left_alone() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(register("h1", 16, &[]));

    assert_eq!(
        decisions,
        vec![EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![],
        })]
    );
    assert_eq!(sim.attempt_state(at), AttemptState::Running);
}
