//! J124: an input the core refused is recorded and alerts once.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::replay;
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
    assert_eq!(replay(&sim.log).unwrap().state, sim.state);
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
