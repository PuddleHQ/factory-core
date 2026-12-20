//! J111: an attempt its online host holds but never starts ends uncounted
//! START_DEADLINE (10 min) after its `Accept`, or after its dispatch.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
const J2: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 2,
};

fn not_started(after: &str) -> Vec<EventBody> {
    let mut out = vec![
        classified(J, Cause::RuntimeDropped, AttestedBy::Core, false),
        released(J, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        alert(
            AlertKind::StartDeadline,
            Subject::Host {
                host_id: "h1".into(),
            },
            &format!("J-13/1: not started 600 s after its {after}"),
        ),
        revoke_ordered(J),
    ];
    out.extend(redispatch(J2, 1, queued(None), AttemptReason::Infra));
    out
}

#[test]
fn an_accepted_attempt_never_started_ends_uncounted_ten_minutes_after_its_accept() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.advance(Span::mins(3));
    sim.input(accept("h1", J));

    let before = sim.wait(Span::secs(580));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, not_started("accept"));
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn an_assigned_attempt_never_accepted_ends_ten_minutes_after_its_dispatch() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));

    let before = sim.wait(Span::secs(580));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, not_started("assign"));
}

#[test]
fn a_new_session_restarts_the_clock_of_an_assigned_attempt() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.wait(Span::mins(8));
    // The daemon re-registers: the `Assign` goes out again on the new session.
    sim.input(register("h1", 16, &[]));

    let at_the_old_deadline = sim.wait(Span::mins(9));
    let at_the_new_one = sim.wait(Span::mins(1));

    assert_eq!(at_the_old_deadline, vec![]);
    assert_eq!(at_the_new_one, not_started("assign"));
}

#[test]
fn a_silent_host_is_left_to_host_loss() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.input(accept("h1", J));

    sim.advance(Span::mins(11));
    let decisions = sim.tick();

    assert!(
        decisions.iter().all(|d| !matches!(
            d,
            EventBody::DeathClassified(DeathClassified {
                cause: Cause::RuntimeDropped,
                ..
            })
        )),
        "{decisions:?}"
    );
    assert_eq!(sim.state.hosts[&HostId::from("h1")].state, HostState::Lost);
    assert_eq!(
        sim.attempt_state(J),
        fc_domain::state::AttemptState::Dead {
            cause: Cause::HostLost,
            counted: false
        }
    );
}

#[test]
fn a_started_that_comes_after_the_deadline_is_killed_as_a_stray() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.input(accept("h1", J));
    sim.wait(Span::mins(10));

    let decisions = sim.input(started("h1", J));

    assert_eq!(
        decisions,
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: J,
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        })]
    );
}

#[test]
fn the_deadline_is_a_due_time_of_the_pass_timer() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.advance(Span::mins(2));
    sim.input(accept("h1", J));

    let accept_at = sim.clock;
    assert_eq!(
        sim.state.start_deadline(sim.state.attempt(J).unwrap()),
        Some(accept_at + Span::mins(10))
    );
}
