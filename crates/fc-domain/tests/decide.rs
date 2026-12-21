//! `decide`: the decisions for a state as it stands, without folding them.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::TickTrigger;
use fc_domain::*;

fn recorded(seq: u64, body: EventBody) -> Event {
    Event {
        seq,
        recorded_at: T0,
        actor: Actor::User,
        idem_key: None,
        body,
    }
}

#[test]
fn decide_returns_the_pass_for_a_folded_input_and_leaves_the_state_alone() {
    let mut state = Sim::ready().state;
    let seq = state.last_seq;
    state.apply(&recorded(
        seq + 1,
        tick(state.tick_no + 1, T0, TickTrigger::Input),
    ));
    state.apply(&recorded(seq + 2, add_task(1, Priority::P2)));
    let before = state.clone();

    let decisions = decide(&state).unwrap();

    assert_eq!(
        decisions,
        vec![
            job_created(13, 1),
            attempt_created(at(13, 1), "h1", AttemptReason::First),
            charged(at(13, 1), 1, "h1"),
            changed(
                1,
                queued(None),
                TaskState::Running,
                TransitionCause::Dispatch
            ),
            assign_pending(at(13, 1), "h1"),
            mint_ordered(at(13, 1)),
        ]
    );
    assert_eq!(state, before);
    assert_eq!(state.tasks[&TaskId(1)].state, queued(None));
}
