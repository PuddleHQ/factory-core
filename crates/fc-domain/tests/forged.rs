//! Logs the core never writes: a replayed or hand-edited log can still hold
//! them, and the rules must skip what they cannot act on rather than panic
//! or act on the wrong row.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::*;

fn fold(state: &mut State, body: EventBody) {
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
}

fn paused() -> TaskState {
    TaskState::Paused {
        reason: "operator".into(),
    }
}

#[test]
fn a_running_task_with_no_attempt_decides_nothing() {
    let mut state = Sim::ready().state;
    fold(&mut state, add_task(1, Priority::P2));
    fold(
        &mut state,
        changed(
            1,
            queued(None),
            TaskState::Running,
            TransitionCause::Dispatch,
        ),
    );

    assert_eq!(decide(&state), Ok(vec![]));
}

#[test]
fn an_active_job_with_no_attempt_gets_its_first_attempt() {
    let mut state = Sim::ready().state;
    fold(&mut state, add_task(1, Priority::P2));
    fold(&mut state, job_created(50, 1));

    assert_eq!(
        decide(&state),
        Ok(redispatch(at(50, 1), 1, queued(None), AttemptReason::First))
    );
}

#[test]
fn an_attempt_on_a_host_the_state_does_not_hold_is_left_alone() {
    let mut state = Sim::ready().state;
    fold(&mut state, add_task(1, Priority::P2));
    fold(&mut state, job_created(50, 1));
    fold(
        &mut state,
        attempt_created(at(50, 1), "ghost", AttemptReason::First),
    );
    fold(
        &mut state,
        changed(
            1,
            queued(None),
            TaskState::Running,
            TransitionCause::Dispatch,
        ),
    );
    fold(&mut state, minted(at(50, 1)));

    assert_eq!(decide(&state), Ok(vec![]));
}

#[test]
fn a_job_whose_task_is_gone_owes_no_intent() {
    let mut state = Sim::ready().state;
    fold(&mut state, job_created(50, 9));
    fold(
        &mut state,
        attempt_created(at(50, 1), "h1", AttemptReason::First),
    );

    fold(&mut state, mint_ordered(at(50, 1)));

    assert_eq!(state.outbox(), vec![]);
}

#[test]
fn a_death_of_a_task_that_is_no_longer_running_only_ends_the_attempt() {
    let (sim, at) = Sim::running();
    let mut state = sim.state;
    fold(
        &mut state,
        changed(1, TaskState::Running, paused(), TransitionCause::Dispatch),
    );
    fold(&mut state, death(at, Cause::Network));

    assert_eq!(
        decide(&state),
        Ok(vec![
            classified(at, Cause::Network, AttestedBy::Daemon, false),
            released(at, ReleaseCause::Dead),
            revoke_ordered(at),
        ])
    );
}

#[test]
fn a_green_landing_of_a_repo_that_is_not_enrolled_is_not_armed() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let mut state = sim.state;
    let record = state.landings.iter_mut().find(|l| l.pr == pr(7)).unwrap();
    record.pr.repo = "acme/elsewhere".into();
    record.state = LandingState::Green;

    assert_eq!(decide(&state), Ok(vec![]));
}
