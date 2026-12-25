//! Flow 2 §8: what a mark does to the tasks that need the decision, and the
//! alert on those that run on. Nothing raises a decision yet, so each test
//! records one itself.

mod common;
use common::decisions::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

type Of = fn(DecisionMarked) -> EventBody;
const FUNDAMENTAL: Of = EventBody::DecisionMarkedFundamental;
const IRREVERSIBLE: Of = EventBody::DecisionMarkedIrreversible;

fn mark(of: Of, by: Person) -> EventBody {
    of(marked("D-1", "it is not easy", by))
}

fn needing(n: u64) -> TaskCreated {
    TaskCreated {
        needs: vec!["D-1".into()],
        ..without_area(n)
    }
}

/// D-1 defaults to A. T-1 and T-100 run with it, and T-200 waits for a slot.
fn defaulted_with_rows() -> (Sim, [AttemptRef; 2]) {
    let mut sim = Sim::ready_with(config(None));
    let options = [option("A", "easy"), option("B", "easy")];
    for body in [
        raised("D-1"),
        drafted("D-1", 1, &options),
        defaulted("D-1", 1, "A"),
    ] {
        sim.input(body);
    }
    let first = sim.start_row(needing(1));
    let second = sim.start_row(needing(100));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
    sim.input(EventBody::TaskCreated(needing(200)));
    (sim, [first, second])
}

fn clear_the_stop(sim: &mut Sim) {
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));
}

/// The tasks that an alert `irreversible-in-force` names.
fn named(sim: &Sim) -> Vec<&str> {
    let alerts = sim.state.alerts.iter();
    let decision_id = || "D-1".into();
    alerts
        .filter(|alert| alert.kind == AlertKind::IrreversibleInForce)
        .inspect(|alert| {
            let decision_id = decision_id();
            assert_eq!(alert.subject, Subject::Decision { decision_id });
        })
        .filter_map(|alert| alert.detail.split(' ').next())
        .collect()
}

/// F2-J8. The person of the mark makes no difference.
#[test]
fn a_mark_suspends_the_default_and_holds_only_what_has_not_started() {
    for of in [FUNDAMENTAL, IRREVERSIBLE] {
        for by in [Person::User, Person::Driver] {
            let (mut sim, running) = defaulted_with_rows();
            let mark = mark(of, by);
            assert_eq!(sim.state.admit(&mark), Ok(()));

            let decisions = sim.input(mark);
            clear_the_stop(&mut sim);

            assert!(!names(&decisions).contains(&"attempt.kill_ordered"));
            let decision = &sim.state.decisions[&"D-1".into()];
            assert_eq!(decision.state, DecisionState::Open);
            assert_eq!(decision.whose(), Whose::User);
            assert_eq!(decision.in_force(), None);
            for at in running {
                assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
            }
            assert_eq!(sim.task_state(200), queued(None));

            sim.input(answered("D-1", 1, "A", Person::User));
            assert_eq!(sim.task_state(200), TaskState::Running);
        }
    }
}

/// F2-J82: each task has its own alert, which ends with the run or the answer.
#[test]
fn each_task_that_runs_with_an_irreversible_default_has_an_alert_until_it_ends() {
    let (mut sim, [first, _]) = defaulted_with_rows();
    assert_eq!(named(&sim), Vec::<&str>::new());

    let decisions = sim.input(mark(IRREVERSIBLE, Person::Driver));

    let subject = Subject::Decision {
        decision_id: "D-1".into(),
    };
    let detail = "T-1 runs with the default of D-1, which waits for the user, because it can lead \
                  to something that cannot be undone. The core does not stop the task. To keep its \
                  pull request from landing meanwhile, ask the user to run `core stop set --scope \
                  landing --until 2h --reason <why>`, which holds every pull request";
    let kind = AlertKind::IrreversibleInForce;
    assert!(decisions.contains(&alert(kind, subject, detail)));
    assert_eq!(named(&sim), ["T-1", "T-100"]);
    sim.boot(config(None));
    assert_eq!(named(&sim), ["T-1", "T-100"]);

    let ended = sim.input(death(first, Cause::Unknown));
    sim.wait(Span::mins(5));

    let raised = [&ended, &sim.tick()].map(|pass| names(pass).contains(&"alert.raised"));
    assert_eq!(raised, [false, false]);
    assert_eq!(named(&sim), ["T-100"]);

    sim.input(answered("D-1", 1, "A", Person::User));
    assert_eq!(named(&sim), Vec::<&str>::new());
}

#[test]
fn a_fundamental_default_raises_no_alert_until_it_is_irreversible_too() {
    let (mut sim, _) = defaulted_with_rows();

    sim.input(mark(FUNDAMENTAL, Person::Driver));
    assert_eq!(named(&sim), Vec::<&str>::new());

    let second = mark(IRREVERSIBLE, Person::Driver);
    assert_eq!(sim.state.admit(&second), Ok(()));
    sim.input(second);
    assert_eq!(named(&sim), ["T-1", "T-100"]);
}

/// A task that ran under no ruling of the decision is not named.
#[test]
fn the_alert_names_no_task_that_did_not_run_with_the_default() {
    let (mut sim, _) = defaulted_with_rows();
    clear_the_stop(&mut sim);
    let other = sim.start_row(without_area(300));

    sim.input(mark(IRREVERSIBLE, Person::User));

    assert_eq!(sim.attempt_state(other), state::AttemptState::Running);
    assert!(!named(&sim).contains(&"T-300"));
}
