//! Flow 4 §2: a row that needs a decision launches while that decision is in
//! force (F2-J1), and what says so while it is not.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::binding::{Binding, Waiter};
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

fn row(n: u64, needs: &[&str]) -> TaskCreated {
    TaskCreated {
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        ..task(n, Priority::P2)
    }
}

fn waits_for(decisions: &[&str]) -> Binding {
    Binding::Needs {
        decisions: decisions.iter().map(|id| DecisionId::from(*id)).collect(),
    }
}

/// What `core queue` says of the task now. `None` for one that does not wait.
fn binding(sim: &Sim, n: u64) -> Option<Binding> {
    let waiter = Waiter::Task { task_id: TaskId(n) };
    let queue = sim.state.queue_view().queue;
    let mut lines = queue
        .into_iter()
        .filter(|line| line.held.waiter() == waiter);
    lines.next().map(|line| line.held.binding)
}

fn has_run(sim: &Sim, n: u64) -> bool {
    !sim.state.tasks[&TaskId(n)].jobs.is_empty()
}

/// A draft that recommends the option A of the grade.
fn draft(id: &str, grade: &str) -> EventBody {
    drafted(id, 1, &[option("A", grade), option("B", "easy")])
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "it sets the store", Person::Driver))
}

/// `Sim::ready` after `events`, and then T-1, which needs D-1.
fn with_a_row(events: Vec<EventBody>) -> Sim {
    let mut sim = Sim::ready();
    for body in events {
        sim.input(body);
    }
    sim.input(EventBody::TaskCreated(row(1, &["D-1"])));
    sim
}

/// D-1 with a draft that waits for the driver.
fn open() -> Vec<EventBody> {
    std::iter::once(raised("D-1"))
        .chain(left_open(1, "D-1"))
        .collect()
}

/// No event of today holds a decision, so the test sets the state.
fn hold(sim: &mut Sim) {
    let decision = sim.state.decisions.get_mut(&"D-1".into()).unwrap();
    decision.state = DecisionState::Held { until: TaskId(9) };
}

#[test]
fn a_row_launches_only_while_its_decision_is_in_force() {
    let default = || vec![raised("D-1"), draft("D-1", "easy")];
    let and = |mut events: Vec<EventBody>, more: EventBody| {
        events.push(more);
        events
    };
    let cases = [
        ("no decision", vec![], false),
        ("raised", vec![raised("D-1")], false),
        ("open", open(), false),
        ("defaulted", default(), true),
        (
            "answered",
            and(open(), answered("D-1", 1, "B", Person::User)),
            true,
        ),
        ("suspended", and(default(), fundamental("D-1")), false),
        (
            "suspended and answered",
            and(
                and(default(), fundamental("D-1")),
                answered("D-1", 1, "A", Person::User),
            ),
            true,
        ),
    ];
    for (name, events, launches) in cases {
        let sim = with_a_row(events);

        assert_eq!(has_run(&sim, 1), launches, "{name}");
        let expected = if launches {
            None
        } else {
            Some(waits_for(&["D-1"]))
        };
        assert_eq!(binding(&sim, 1), expected, "{name}");
    }
}

/// F2-Q3 A: a steer leaves the default in force. A deferred decision has none.
#[test]
fn a_held_decision_lets_a_row_go_by_its_ruling_and_not_by_its_state() {
    let launches = |events: Vec<EventBody>| {
        let mut sim = Sim::ready();
        for body in events {
            sim.input(body);
        }
        hold(&mut sim);
        sim.input(EventBody::TaskCreated(row(1, &["D-1"])));
        has_run(&sim, 1)
    };
    assert!(!launches(open()));
    assert!(launches(vec![raised("D-1"), draft("D-1", "easy")]));
}

#[test]
fn a_row_launches_in_the_pass_that_brings_its_last_decision_into_force() {
    let mut sim = Sim::ready();
    for body in [
        vec![raised("D-1"), raised("D-2")],
        left_open(1, "D-2").into(),
    ]
    .concat()
    {
        sim.input(body);
    }
    let created = sim.input(EventBody::TaskCreated(row(1, &["D-1", "D-2"])));

    let first = sim.input(draft("D-1", "easy"));
    let second = sim.input(answered("D-2", 1, "A", Person::Driver));

    assert_eq!(created, [row_held(1, waits_for(&["D-1", "D-2"]))]);
    let work_only = |id| carried(id, 1, "A", CarriedBy::WorkOnly);
    // The draft did not come from the drafter, which has nothing to do any more.
    let drafter = job_finished(13, JobOutcome::Cancelled);
    let default = defaulted("D-1", 1, "A");
    let held = row_held(1, waits_for(&["D-2"]));
    let no_drafter = EventBody::AlertCleared(Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Job { job_id: JobId(13) },
        detail: "`tiers.complex` names no runtime".into(),
    });
    assert_eq!(
        first,
        [drafter, default, work_only("D-1"), held, no_drafter]
    );
    // The judge of D-2 has nothing to do any more.
    let after = second
        .iter()
        .position(|decision| *decision == work_only("D-2"));
    let after = after.map(|carried| names(&second)[carried + 1]);
    assert_eq!(after, Some("job.created"));
}

/// F2-J15: a mark holds what has not started, and a live attempt goes on.
#[test]
fn a_default_that_is_suspended_holds_its_queued_rows_again() {
    let mut sim = with_a_row(vec![raised("D-1"), draft("D-1", "easy")]);
    let at = sim.current(1);
    sim.start(at);
    let mut behind = row(2, &["D-1"]);
    behind.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(behind));

    let marked = sim.input(fundamental("D-1"));
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(at, finish, None));
    let held = binding(&sim, 2);
    sim.input(answered("D-1", 1, "A", Person::User));

    assert_eq!(marked, []);
    assert_eq!(held, Some(waits_for(&["D-1"])));
    assert!(has_run(&sim, 2));
}

/// F4-J90: the next run would build further on an option that the user may refuse.
#[test]
fn a_handover_after_the_mark_waits_for_the_answer() {
    let mut sim = with_a_row(vec![raised("D-1"), draft("D-1", "easy")]);
    let first = sim.current(1);
    sim.start(first);

    let marked = sim.input(fundamental("D-1"));
    let checkpoint = worker_payload(&json!({"outcome": "checkpoint"}));
    sim.input(result(first, checkpoint, None));
    let handed_over = (sim.current(1), binding(&sim, 1));
    sim.input(answered("D-1", 1, "A", Person::User));

    assert_eq!(marked, []);
    assert_eq!(handed_over, (first, Some(waits_for(&["D-1"]))));
    assert_eq!(sim.current(1), at(first.job_id.0, 2));
}

/// Adds T-`n`, which needs `id`, and lets it die until it is blocked.
fn blocked(sim: &mut Sim, n: u64, id: &str) {
    sim.input(EventBody::TaskCreated(row(n, &[id])));
    for _ in 0..3 {
        let at = sim.current(n);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    deaths::fail_investigator(sim);
    let reason = BlockedReason::RelaunchCap;
    assert_eq!(sim.task_state(n), TaskState::Blocked { reason });
}

/// F4-J33: no filter holds an `unstick`.
#[test]
fn an_unstick_passes_a_decision_that_is_not_in_force() {
    let mut sim = Sim::ready();
    for body in [raised("D-1"), draft("D-1", "easy")] {
        sim.input(body);
    }
    blocked(&mut sim, 1, "D-1");
    sim.input(fundamental("D-1"));
    let before = sim.current(1);

    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "the option is safe".into(),
        surgery_id: None,
    }));

    assert_ne!(sim.current(1).job_id, before.job_id);
}

/// F2-J10, through the rules: the close leaves no need, so the row launches.
#[test]
fn a_decision_that_closes_with_no_option_lets_its_rows_launch() {
    for close in [withdrawn("D-1"), closed("D-1", ClosedAs::OriginalDropped)] {
        let mut sim = with_a_row(vec![raised("D-1")]);
        assert_eq!(binding(&sim, 1), Some(waits_for(&["D-1"])));

        sim.input(close);

        assert!(has_run(&sim, 1));
    }
}

/// The second row comes after the close, so no event moved its need.
#[test]
fn a_need_on_a_duplicate_waits_for_the_decision_that_replaced_it() {
    let mut sim = with_a_row(vec![raised("D-1"), raised("D-2")]);
    sim.input(superseded("D-1", "D-2"));
    sim.input(EventBody::TaskCreated(row(2, &["D-1"])));
    let held = [binding(&sim, 1), binding(&sim, 2)];

    sim.input(draft("D-2", "easy"));

    assert_eq!(held, [Some(waits_for(&["D-2"])), Some(waits_for(&["D-2"]))]);
    assert_eq!([has_run(&sim, 1), has_run(&sim, 2)], [true, true]);
}

/// Flow 4 §1: the binding is the first that fails, a dep, then the decision,
/// then the STOP.
#[test]
fn a_row_with_a_dep_a_need_and_a_stop_names_each_when_the_one_before_it_ends() {
    let mut sim = Sim::ready();
    sim.input(raised("D-1"));
    let first = sim.start_task(1);
    let mut waits = row(2, &["D-1"]);
    waits.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(waits));
    let until = sim.clock + Span::hours(1);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    }));

    let before = binding(&sim, 2);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(first, finish, None));
    let undecided = binding(&sim, 2);
    sim.input(draft("D-1", "easy"));
    let stopped = binding(&sim, 2);

    let deps = Binding::Deps {
        tasks: [TaskId(1)].into(),
    };
    let stop = Binding::Stop {
        scope: StopScope::Hard,
        until,
    };
    assert_eq!(
        [before, undecided, stopped],
        [Some(deps), Some(waits_for(&["D-1"])), Some(stop)]
    );
}

fn alerts(sim: &Sim) -> Vec<(AlertKind, String)> {
    let alerts = sim.state.alerts.iter();
    alerts.map(|a| (a.kind, a.detail.clone())).collect()
}

/// The decision `id` with the draft that its drafter wrote.
fn raised_and_drafted(sim: &mut Sim, id: &str, grade: &str) {
    sim.input(raised(id));
    let options = [full_option("A", grade, &[]), full_option("B", "easy", &[])];
    drafts::draft(sim, id, 1, &json!({"entry": entry_of(&options)}));
}

/// As `raised_and_drafted`, and its judge disagreed. No job of it is left.
fn raised_and_left_open(sim: &mut Sim, id: &str) {
    raised_and_drafted(sim, id, "moderate");
    drafts::judge_draft(sim, id, 1, &verdict("disagree", "moderate"));
}

/// `idle` alone, since `T0`.
fn idle(reason: &str) -> Vec<(AlertKind, String)> {
    let detail = format!("nothing runs since 1797000000000: {reason}");
    vec![(AlertKind::Idle, detail)]
}

/// A row that waits for a person is no fault of the core, so `idle` is the only
/// alert for the rows. T-2 waits for a decision that no log has, and T-3 is behind
/// T-1. The config has no runtime for the drafters, which is the `limit` and has an
/// alert for each of them.
#[test]
fn idle_names_each_decision_that_tasks_wait_for_and_whose_turn_it_is() {
    let mut sim = with_a_row(vec![raised("D-1"), draft("D-1", "fundamental")]);
    sim.input(EventBody::TaskCreated(row(2, &["D-7"])));
    let mut behind = row(3, &["D-2"]);
    behind.deps = vec![Edge::done(TaskId(1))];
    sim.input(raised("D-2"));
    sim.input(raised("D-3"));
    sim.input(EventBody::TaskCreated(behind));
    sim.wait(Span::hours(2) + Span(-1));
    let early = alerts(&sim);

    sim.wait(Span(1));
    let first = alerts(&sim);
    for body in left_open(1, "D-2") {
        sim.input(body);
    }

    let no_model = "`tiers.complex` names no runtime";
    let no_drafter = (AlertKind::Unfittable, no_model.to_owned());
    assert_eq!(early, [no_drafter.clone(), no_drafter]);
    assert_eq!(first[..2], early);
    assert_eq!(
        first[2..],
        idle("limit; tasks wait for decision D-1 (the user's), D-2 (draft 1 is not written yet)")
    );
    assert_eq!(
        idle_alerts(&sim),
        idle("limit; tasks wait for decision D-1 (the user's), D-2 (the driver's)")
    );
}

fn idle_alerts(sim: &Sim) -> Vec<(AlertKind, String)> {
    let mut alerts = alerts(sim);
    alerts.retain(|(kind, _)| *kind == AlertKind::Idle);
    alerts
}

/// T-1 is at its red pull request and needs D-5. T-2 is blocked and needs D-4.
/// Both defaults are suspended after the runs.
#[test]
fn idle_names_the_decision_of_a_blocked_row_and_not_that_of_a_running_one() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    for id in ["D-4", "D-5"] {
        raised_and_drafted(&mut sim, id, "easy");
    }
    sim.input(EventBody::TaskCreated(row(1, &["D-5"])));
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Cancelled))));
    blocked(&mut sim, 2, "D-4");
    sim.input(fundamental("D-4"));
    sim.input(fundamental("D-5"));

    sim.wait(Span::hours(2));

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(
        idle_alerts(&sim),
        idle("shortage; tasks wait for decision D-4 (the user's)")
    );
}

/// The ids sort as text, and D-10 is not older than D-2.
#[test]
fn idle_names_the_10_oldest_decisions_and_counts_the_others() {
    let after_2_h = |decisions: u64| {
        let mut sim = Sim::ready_with(config_with_complex(None));
        let ids: Vec<String> = (1..=decisions).map(|n| format!("D-{n}")).collect();
        for id in &ids {
            raised_and_left_open(&mut sim, id);
        }
        let needs: Vec<&str> = ids.iter().map(String::as_str).collect();
        sim.input(EventBody::TaskCreated(row(1, &needs)));
        sim.wait(Span::hours(2));
        idle_alerts(&sim)
    };
    let ten = "shortage; tasks wait for decision D-1 (the driver's), D-2 (the driver's), \
               D-3 (the driver's), D-4 (the driver's), D-5 (the driver's), D-6 (the driver's), \
               D-7 (the driver's), D-8 (the driver's), D-9 (the driver's), D-10 (the driver's)";

    assert_eq!(after_2_h(10), idle(ten));
    assert_eq!(after_2_h(12), idle(&format!("{ten} and 2 more")));
}

/// T-1 waits for the end of a STOP on its area. T-2 waits for a decision and,
/// before it, for T-1, whose wait has an end.
#[test]
fn a_decision_behind_a_wait_that_ends_by_itself_still_brings_idle() {
    let after_2_h = |ruled: bool| {
        let mut sim = Sim::ready_with(config_with_complex(None));
        sim.input(EventBody::StopSet(StopSet {
            scope: StopScope::Area("ui".into()),
            until: sim.clock + Span::hours(9),
            reason: "maintenance".into(),
        }));
        if ruled {
            raised_and_drafted(&mut sim, "D-1", "easy");
        } else {
            raised_and_left_open(&mut sim, "D-1");
        }
        let mut stopped = row(1, &[]);
        stopped.footprint.area = "ui".into();
        sim.input(EventBody::TaskCreated(stopped));
        let mut behind = row(2, &["D-1"]);
        behind.deps = vec![Edge::done(TaskId(1))];
        sim.input(EventBody::TaskCreated(behind));
        sim.wait(Span::hours(2));
        alerts(&sim)
    };

    assert_eq!(after_2_h(true), []);
    assert_eq!(
        after_2_h(false),
        idle("stop; tasks wait for decision D-1 (the driver's)")
    );
}

/// The words of a binding, for each way in which a decision can wait.
#[test]
fn a_binding_says_whose_turn_the_decision_is() {
    let mut sim = Sim::ready();
    let moderate = |id| draft(id, "moderate");
    for id in ["D-1", "D-2", "D-3", "D-4", "D-5", "D-6", "D-7"] {
        sim.input(raised(id));
    }
    sim.input(fundamental("D-2"));
    sim.input(moderate("D-3"));
    for body in left_open(1, "D-4") {
        sim.input(body);
    }
    sim.input(draft("D-5", "fundamental"));
    sim.input(moderate("D-6"));
    sim.input(redraft("D-6"));
    sim.input(withdrawn("D-7"));
    let says = |sim: &Sim, id: &str| {
        let binding = waits_for(&[id]);
        binding.words(&sim.state, |time| time.0.to_string())
    };

    let expected = [
        ("D-1", "waits for decision D-1 (draft 1 is not written yet)"),
        (
            "D-2",
            "waits for decision D-2 (the user's, once draft 1 is written)",
        ),
        ("D-3", "waits for decision D-3 (draft 1 is not judged yet)"),
        ("D-4", "waits for decision D-4 (the driver's)"),
        ("D-5", "waits for decision D-5 (the user's)"),
        ("D-6", "waits for decision D-6 (draft 2 is not written yet)"),
        ("D-7", "waits for decision D-7 (closed with no option)"),
        ("D-9", "waits for decision D-9 (no decision has this id)"),
    ];
    for (id, words) in expected {
        assert_eq!(says(&sim, id), words);
    }
    sim.input(draft("D-1", "fundamental"));
    hold(&mut sim);
    assert_eq!(
        says(&sim, "D-1"),
        "waits for decision D-1 (the user's, held until T-9 ends)"
    );
}
