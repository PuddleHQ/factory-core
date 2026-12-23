//! A log replay refuses: a log that does not start at 1 or skips a number,
//! and a log that opens with a decision.

mod common;
use common::*;
use fc_domain::replay::{ReplayError, diff};
use fc_domain::*;

#[test]
fn a_log_with_a_gap_is_refused_at_the_gap() {
    let sim = Sim::ready();
    let mut log = sim.log;
    log.remove(2);

    let error = replay_error(&log).unwrap();

    assert_eq!(
        error,
        ReplayError::Gap {
            expected_seq: 3,
            found_seq: 4
        }
    );
    assert_eq!(error.to_string(), "expected event 3, found 4");
}

#[test]
fn a_log_that_opens_with_a_decision_is_refused() {
    let log = [Event {
        seq: 1,
        recorded_at: T0,
        actor: Actor::Core,
        idem_key: None,
        body: job_created(1, 1),
    }];

    // No boot of these rules opens this log, so only the diff recomputes it.
    let error = diff(&log).unwrap_err();

    assert_eq!(error, ReplayError::DecisionBeforeInput { seq: 1 });
    assert_eq!(
        error.to_string(),
        "event 1 is a decision with no input before it"
    );
}
