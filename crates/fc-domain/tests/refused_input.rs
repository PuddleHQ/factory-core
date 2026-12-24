//! J124: an input the core refused is recorded and alerts once.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

fn refused(input: &str, reason: &str) -> EventBody {
    EventBody::InputRefused(InputRefused {
        input: input.into(),
        reason: reason.into(),
    })
}

fn alert(detail: &str) -> EventBody {
    EventBody::AlertRaised(Alert {
        kind: AlertKind::InputRefused,
        subject: Subject::Core,
        detail: detail.into(),
    })
}

#[test]
fn a_refused_input_raises_one_alert_that_names_it_and_stays() {
    let mut sim = Sim::ready();

    let first = sim.input(refused("LimitError", "no attempt"));
    let again = sim.input(refused("LimitError", "no attempt"));
    let other = sim.input(refused("tick.clock", "the pass did not settle"));

    assert_eq!(first, vec![alert("LimitError: no attempt")]);
    assert_eq!(again, vec![]);
    assert_eq!(other, vec![alert("tick.clock: the pass did not settle")]);
    assert_eq!(sim.state.alerts.len(), 2);
    assert!(!AlertKind::InputRefused.clears());
    sim.assert_replays();
}

#[test]
fn a_refusal_is_an_input_named_input_refused() {
    let body = refused("result.received", "why");

    assert_eq!(body.kind(), Kind::Input);
    assert_eq!(
        serde_json::to_value(body.to_envelope()).unwrap(),
        serde_json::json!({
            "type": "input.refused",
            "version": 1,
            "payload": {"input": "result.received", "reason": "why"}
        })
    );
    assert_eq!(
        serde_json::to_value(Subject::Core).unwrap(),
        serde_json::json!({"kind": "core"})
    );
    assert_eq!(Sim::ready().state.admit(&body), Ok(()));
}

/// A reason that is alerted already is not the tenth.
#[test]
fn a_refusal_that_comes_again_takes_no_place_among_the_ten() {
    let mut sim = Sim::ready();
    for n in 0..9 {
        sim.input(refused("DaemonMsg of h1", &format!("bad id {n}")));
    }

    assert_eq!(sim.input(refused("DaemonMsg of h1", "bad id 3")), []);
    assert_eq!(sim.input(refused("DaemonMsg of h1", "bad id 9")).len(), 1);
    assert_eq!(sim.input(refused("DaemonMsg of h1", "bad id 9")), []);
}

/// A reason can quote what a daemon sent, so a new one can come each time.
#[test]
fn one_input_has_at_most_ten_refusals_among_the_alerts() {
    let mut sim = Sim::ready();
    for n in 0..30 {
        sim.input(refused("DaemonMsg of h1", &format!("bad id {n}")));
    }

    let of_another = sim.input(refused("DaemonMsg of h2", "bad id 0"));

    assert_eq!(sim.state.alerts.len(), 11);
    let details = sim.state.alerts.iter().map(|alert| alert.detail.as_str());
    assert_eq!(
        details.skip(8).take(2).collect::<Vec<_>>(),
        [
            "DaemonMsg of h1: bad id 8",
            "DaemonMsg of h1: bad id 9 (the last of 10 such alerts: what is refused after it is \
             in the log only)",
        ]
    );
    assert_eq!(of_another, [alert("DaemonMsg of h2: bad id 0")]);
}
