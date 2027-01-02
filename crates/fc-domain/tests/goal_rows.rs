//! Flow 11 §6.3: every way in which a row of a goal is made gives it the goal and the items that
//! the table says, and a goal knows which decisions are about it. No command makes a goal yet, so
//! the tests give the events.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::goals::*;
use common::replaced::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::{Line, Reader};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::{Value, json};

/// GL-1 with the criteria a1 to a3 and GL-2 with a1, both in M-1. No default applies.
fn goals() -> Sim {
    let mut sim = Sim::ready();
    sim.defaults_apply = false;
    sim.input(EventBody::MilestoneCreated(milestone(1, None)));
    sim.input(EventBody::GoalCreated(goal(1, 1, &["x", "y", "z"])));
    sim.input(EventBody::GoalCreated(goal(2, 1, &["x"])));
    sim
}

fn items(ids: &[&str]) -> Vec<ItemId> {
    ids.iter().map(|id| (*id).into()).collect()
}

/// Row `n` of GL-1 that builds a1 and a2.
fn covering(n: u64, needs: &[&str]) -> TaskCreated {
    TaskCreated {
        goal: Some(GoalId(1)),
        covers: items(&["a1", "a2"]),
        ..needing(n, needs)
    }
}

fn raise(sim: &mut Sim, asked: DecisionRaised) {
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        raised_by: None,
        ..asked
    }));
}

fn redesign(id: &str) -> DecisionRaised {
    DecisionRaised {
        source: DecisionSource::Redesign,
        ..question(id)
    }
}

fn naming(goal: &str) -> Value {
    with(entry_row("r1", &[]), "/goal", json!(goal))
}

/// `id` gets an answer with these rows.
fn answer_with(sim: &mut Sim, id: &str, rows: &[Value]) -> Vec<TaskCreated> {
    let options = [option_with_rows("A", rows), option("B", "easy")];
    sim.input(drafted(id, 1, &options));
    created(&sim.input(answered(id, 1, "A", Person::User)))
}

/// The goal and the items of a row.
type Linked = (Option<GoalId>, Vec<ItemId>);

fn linked(rows: &[TaskCreated]) -> Vec<Linked> {
    let linked = rows.iter().map(|row| (row.goal, row.covers.clone()));
    linked.collect()
}

fn ids<'s>(decisions: impl Iterator<Item = &'s Decision>) -> Vec<&'s str> {
    decisions
        .map(|it| it.asked.decision_id.0.as_str())
        .collect()
}

fn about(sim: &Sim, goal: u64) -> Vec<&str> {
    ids(sim.state.decisions_about(GoalId(goal)))
}

fn waits_for(sim: &Sim, goal: u64) -> Vec<&str> {
    ids(sim.state.goal_waits_for(GoalId(goal)))
}

fn planned_with(sim: &Sim, goal: u64) -> Vec<DecisionId> {
    sim.state.needs_of_a_planned_row(GoalId(goal))
}

/// T-`n` hands its work or a part of it on, with this result.
fn reports(sim: &mut Sim, n: u64, payload: &Value) -> Vec<TaskCreated> {
    let at = sim.current(n);
    sim.start(at);
    created(&sim.input(result(at, worker_payload(payload), None)))
}

// ---------- the rows of a ruling ----------

/// The question came up in T-1, which builds a1 and a2 of GL-1.
#[test]
fn a_row_of_an_answer_is_of_the_goal_that_its_entry_names() {
    let maintenance = (None, vec![]);
    for (named, expected) in [
        ("GL-1", (Some(GoalId(1)), items(&["a1", "a2"]))),
        ("GL-2", (Some(GoalId(2)), vec![])),
        ("GL-9", maintenance.clone()),
        ("the pricing goal", maintenance.clone()),
        ("maintenance", maintenance),
    ] {
        let mut sim = goals();
        add(&mut sim, covering(1, &[]));
        raise(&mut sim, question("D-1"));

        let made = answer_with(&mut sim, "D-1", &[naming(named)]);

        assert_eq!(linked(&made), [expected], "{named}");
        assert_eq!(made.first().unwrap().needs, ["D-1".into()], "{named}");
    }
}

#[test]
fn a_row_of_an_answer_is_maintenance_when_its_goal_takes_no_tasks() {
    let mut withdrawn = goals();
    add(&mut withdrawn, covering(1, &[]));
    raise(&mut withdrawn, question("D-1"));
    withdrawn.input(goal_withdrawn(1));
    // GL-3 is of another repo than the decision.
    let mut elsewhere = goals();
    add(&mut elsewhere, covering(1, &[]));
    raise(&mut elsewhere, question("D-1"));
    let other = EventBody::RepoEnrolled(RepoEnrolled {
        repo: "acme/other".into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: false,
    });
    elsewhere.input(other);
    elsewhere.input(EventBody::GoalCreated(GoalCreated {
        repo: "acme/other".into(),
        ..goal(3, 1, &["x"])
    }));

    for (mut sim, named) in [(withdrawn, "GL-1"), (elsewhere, "GL-3")] {
        let made = answer_with(&mut sim, "D-1", &[naming(named)]);
        assert_eq!(linked(&made), [(None, vec![])], "{named}");
    }
}

/// Nobody plans a1 and a2 a second time, also when T-1 went before the answer.
#[test]
fn the_rows_of_a_redesign_cover_what_the_original_covers() {
    for goes_first in [false, true] {
        let mut sim = goals();
        add(&mut sim, covering(1, &[]));
        raise(&mut sim, redesign("D-1"));
        // That of the driver would close with T-1.
        let mark = marked("D-1", "it sets the store", Person::User);
        sim.input(EventBody::DecisionMarkedFundamental(mark));
        if goes_first {
            let gone = replaced("D-7");
            let from = sim.task_state(1);
            sim.input(changed(1, from, gone, TransitionCause::RulingReplaced));
            assert_eq!(sim.state.uncovered(GoalId(1)), items(&["a1", "a2", "a3"]));
        }

        let made = answer_with(&mut sim, "D-1", &[naming("GL-2"), entry_row("r2", &[])]);

        let of_the_original = (Some(GoalId(1)), items(&["a1", "a2"]));
        assert_eq!(linked(&made), [of_the_original.clone(), of_the_original]);
        assert_eq!(sim.state.uncovered(GoalId(1)), items(&["a3"]));
    }
}

/// Research delivers no code. T-1 went with a replaced option, so nobody builds its items.
#[test]
fn a_research_row_of_an_answer_covers_nothing() {
    let mut sim = goals();
    add(&mut sim, covering(1, &[]));
    raise(&mut sim, question("D-1"));
    let gone = replaced("D-7");
    let from = sim.task_state(1);
    sim.input(changed(1, from, gone, TransitionCause::RulingReplaced));
    let mut looks = naming("GL-1");
    looks["kind"] = json!("research");

    let made = answer_with(&mut sim, "D-1", &[looks]);

    assert_eq!(linked(&made), [(Some(GoalId(1)), vec![])]);
    let all = items(&["a1", "a2", "a3"]);
    assert_eq!(sim.state.uncovered(GoalId(1)), all);
}

/// The goals of the rows of the options, and of the undo, on the page of draft 1.
fn goals_on_the_page(sim: &Sim) -> Vec<String> {
    let reader = Reader {
        person: Person::User,
        time: |at| at.0.to_string(),
        defaults_apply: false,
    };
    let page = sim.state.draft_page(&"D-1".into(), 1, reader).unwrap();
    let goals = page.windows(2).filter_map(|pair| match pair {
        [Line::Core(text), Line::Quote(goal)] if text == "    Its goal:" => Some(goal.clone()),
        _ => None,
    });
    goals.collect()
}

/// Before the answer it is what the row would get, and after it what its task got. Option B
/// has the same rows, and nobody chooses it.
#[test]
fn the_page_of_a_draft_has_the_goal_that_a_row_gets() {
    let named = ["GL-1", "GL-2", "GL-9", "the pricing goal", "maintenance"];
    let rows = named.map(naming);
    for (asked, expected) in [
        (
            question("D-1"),
            ["GL-1", "GL-2", "maintenance", "maintenance", "maintenance"],
        ),
        (redesign("D-1"), ["GL-1"; 5]),
    ] {
        let start = || {
            let mut sim = goals();
            add(&mut sim, covering(1, &[]));
            raise(&mut sim, asked.clone());
            let options = [option_with_rows("A", &rows), option_with_rows("B", &rows)];
            sim.input(drafted("D-1", 1, &options));
            sim
        };
        let (mut sim, mut unanswered) = (start(), start());
        assert_eq!(goals_on_the_page(&sim), [expected, expected].concat());

        sim.input(answered("D-1", 1, "A", Person::User));
        for sim in [&mut sim, &mut unanswered] {
            sim.input(goal_withdrawn(1));
        }

        let later = expected.map(|goal| if goal == "GL-1" { "maintenance" } else { goal });
        assert_eq!(goals_on_the_page(&sim), [expected, later].concat());
        assert_eq!(goals_on_the_page(&unanswered), [later, later].concat());
    }
}

/// Draft 2 has another row in option A, and that one is applied.
#[test]
fn a_draft_from_before_the_ruling_has_the_goals_of_its_own_rows() {
    let mut sim = goals();
    raise(&mut sim, question("D-1"));
    for (draft_no, named) in [(1, "GL-1"), (2, "GL-2")] {
        if draft_no == 2 {
            sim.input(EventBody::DecisionRedraftRequested(DecisionRedraft {
                decision_id: "D-1".into(),
                by: Person::User,
            }));
        }
        let options = [option_with_rows("A", &[naming(named)]), option("B", "easy")];
        sim.input(drafted("D-1", draft_no, &options));
    }

    let made = created(&sim.input(answered("D-1", 2, "A", Person::User)));

    assert_eq!(linked(&made), [(Some(GoalId(2)), vec![])]);
    assert_eq!(goals_on_the_page(&sim), ["GL-1"]);
}

/// T-1 of option A is in GL-1, which goes after option B replaced it.
#[test]
fn the_page_keeps_the_goal_that_a_row_of_a_replaced_option_got() {
    let mut sim = goals();
    sim.defaults_apply = true;
    default_a(&mut sim, "D-1", &[naming("GL-1")], &json!({}), &[row("b1")]);
    answer_b(&mut sim, "D-1");
    sim.input(goal_withdrawn(1));

    assert_eq!(goals_on_the_page(&sim), ["GL-1", "maintenance"]);
}

/// Flow 11 §7.1. The rows go on with the repair of the fault.
#[test]
fn work_that_goes_on_still_names_the_goal_of_its_fault() {
    let fault = |n| TaskCreated {
        fault_of: Some(GoalId(2)),
        ..without_area(n)
    };
    let names = |made: &[TaskCreated]| -> Vec<Option<GoalId>> {
        made.iter().map(|row| row.fault_of).collect()
    };
    let start = || {
        let mut sim = goals();
        add(&mut sim, fault(1));
        sim
    };

    let mut redesigned = start();
    raise(&mut redesigned, redesign("D-1"));
    let made = answer_with(&mut redesigned, "D-1", &[row("r1")]);
    assert_eq!(names(&made), [Some(GoalId(2))]);

    let mut asked = start();
    raise(&mut asked, question("D-1"));
    let made = answer_with(&mut asked, "D-1", &[row("r1")]);
    assert_eq!(names(&made), [None]);

    let hands_on = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let made = reports(&mut start(), 1, &hands_on);
    assert_eq!(names(&made), [Some(GoalId(2))]);

    let follow_up = json!({"outcome": "finish", "follow_ups": [follow_up()]});
    let made = reports(&mut start(), 1, &follow_up);
    assert_eq!(names(&made), [Some(GoalId(2))]);
}

/// T-1 repairs the fault, and T-2 did it with option A of the redesign. T-3 takes that back, and
/// T-4 repairs the fault with option B.
#[test]
fn an_undo_repairs_no_fault() {
    let mut sim = goals();
    sim.defaults_apply = true;
    add(
        &mut sim,
        TaskCreated {
            fault_of: Some(GoalId(2)),
            ..without_area(1)
        },
    );
    sim.start(sim.current(1));
    asks_for_a_redesign(&mut sim, "D-1", 1, 7);
    redesigned(&mut sim, "D-1", (1, 7), &[row("r1")], &[row("b1")]);
    finish(&mut sim, 2);

    let made = created(&answer_b(&mut sim, "D-1"));

    let faults: Vec<_> = made
        .iter()
        .map(|row| (row.task_id.0, row.fault_of))
        .collect();
    assert_eq!(faults, [(3, None), (4, Some(GoalId(2)))]);
}

// ---------- the other ways ----------

fn follow_up() -> Value {
    json!({"name": "a bug in the parser", "text": "Fix it.", "deps": [], "required_tags": [],
        "footprint": {"files": [], "area": ""}})
}

/// The row that it comes from still covers the items.
#[test]
fn a_row_that_a_run_leaves_behind_is_of_the_goal_and_covers_nothing() {
    for payload in [
        json!({"outcome": "finish-needs-decision", "needs_decision": "q1"}),
        json!({"outcome": "finish", "follow_ups": [follow_up()]}),
    ] {
        let mut sim = goals();
        add(&mut sim, covering(1, &[]));

        let made = reports(&mut sim, 1, &payload);

        assert_eq!(linked(&made), [(Some(GoalId(1)), vec![])], "{payload}");
        assert_eq!(sim.state.uncovered(GoalId(1)), items(&["a3"]), "{payload}");
    }
}

/// D-1 came up in T-1, and the driver proposes something else.
fn steered(sim: &mut Sim) -> Vec<TaskCreated> {
    raise(sim, question("D-1"));
    sim.input(drafted(
        "D-1",
        1,
        &[option("A", "easy"), option("B", "easy")],
    ));
    created(&sim.input(EventBody::DecisionSteered(DecisionSteered {
        decision_id: "D-1".into(),
        proposal: words("why not a database?"),
        by: Person::Driver,
    })))
}

#[test]
fn the_research_row_of_a_steer_is_of_the_goal_and_covers_nothing() {
    let mut sim = goals();
    add(&mut sim, covering(1, &[]));

    let made = steered(&mut sim);

    assert_eq!(linked(&made), [(Some(GoalId(1)), vec![])]);
}

/// It only reads, so it repairs no fault.
#[test]
fn the_research_row_of_a_steer_repairs_no_fault() {
    let mut sim = goals();
    add(
        &mut sim,
        TaskCreated {
            fault_of: Some(GoalId(2)),
            ..without_area(1)
        },
    );

    let made = steered(&mut sim);

    let faults: Vec<_> = made.iter().map(|row| row.fault_of).collect();
    assert_eq!(faults, [None]);
}

/// T-1 did its work with option A, and T-2 is a row of that option. The undo T-3 builds nothing
/// of the goal (F2-J179), T-4 is the row of option B, and T-5 the copy of T-1.
#[test]
fn a_copy_covers_what_its_original_did_and_an_undo_covers_nothing() {
    let start = || {
        let mut sim = goals();
        sim.defaults_apply = true;
        default_a(&mut sim, "D-1", &[naming("GL-1")], &json!({}), &[row("b1")]);
        add(
            &mut sim,
            TaskCreated {
                fault_of: Some(GoalId(2)),
                ..covering(2, &["D-1"])
            },
        );
        finish(&mut sim, 2);
        sim
    };
    let mut kept = start();
    let mut withdrawn = start();
    withdrawn.input(goal_withdrawn(1));

    let made = created(&answer_b(&mut kept, "D-1"));
    let of_nobody = created(&answer_b(&mut withdrawn, "D-1"));

    let maintenance = || (None, vec![]);
    let copy = (Some(GoalId(1)), items(&["a1", "a2"]));
    assert_eq!(linked(&made), [maintenance(), maintenance(), copy]);
    assert_eq!(
        linked(&of_nobody),
        [maintenance(), maintenance(), maintenance()]
    );
    let faults: Vec<_> = made.iter().map(|row| row.fault_of).collect();
    assert_eq!(faults, [None, None, Some(GoalId(2))]);
}

// ---------- the decisions about a goal ----------

/// Flow 11 §6.3 and F11-J30: the subject, or a need, of a row in any state.
#[test]
fn a_decision_stays_about_a_goal_after_its_row_ended() {
    for state in [
        DONE,
        TaskState::Dropped {
            reason: DropReason::User,
        },
    ] {
        let mut sim = goals();
        add(&mut sim, covering(1, &[]));
        for id in ["D-1", "D-2", "D-3"] {
            let subject = (id == "D-1").then_some(DecisionSubject::Task { task_id: TaskId(1) });
            raise(
                &mut sim,
                DecisionRaised {
                    subject,
                    ..question(id)
                },
            );
        }
        add(&mut sim, covering(2, &["D-2"]));
        add(&mut sim, needing(3, &["D-3"]));
        assert_eq!(about(&sim, 1), ["D-1", "D-2"]);

        for n in [1, 2] {
            let from = sim.task_state(n);
            sim.input(changed(n, from, state.clone(), TransitionCause::Hold));
        }

        assert_eq!(about(&sim, 1), ["D-1", "D-2"], "{state:?}");
        assert_eq!(waits_for(&sim, 1), ["D-1", "D-2"], "{state:?}");
        assert_eq!(about(&sim, 2), [""; 0]);
    }
}

/// While a default is in force the goal goes on, and what is planned needs it still, because a
/// mark can suspend it.
#[test]
fn a_goal_waits_until_each_decision_about_it_has_a_ruling_in_force() {
    let mut sim = goals();
    add(&mut sim, covering(1, &["D-1"]));
    sim.input(from_nobody("D-1"));
    assert_eq!(waits_for(&sim, 1), ["D-1"]);
    assert_eq!(planned_with(&sim, 1), ["D-1".into()]);

    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    sim.input(defaulted("D-1", 1, "A"));
    assert_eq!(waits_for(&sim, 1), [""; 0]);
    assert_eq!(planned_with(&sim, 1), ["D-1".into()]);

    let mark = marked("D-1", "it sets the store", Person::User);
    sim.input(EventBody::DecisionMarkedFundamental(mark));
    assert_eq!(waits_for(&sim, 1), ["D-1"]);

    sim.input(answered("D-1", 1, "A", Person::User));
    assert_eq!(about(&sim, 1), ["D-1"]);
    assert_eq!(waits_for(&sim, 1), [""; 0]);
    assert_eq!(planned_with(&sim, 1), []);
}

/// Plan §3, line 15. The row launches in that pass.
#[test]
fn a_decision_that_closes_with_no_option_keeps_no_goal_waiting() {
    let mut sim = goals();
    add(&mut sim, covering(1, &["D-1"]));
    sim.input(from_nobody("D-1"));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    assert_eq!(sim.task_state(1), queued(None));

    sim.input(withdrawn("D-1"));

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(waits_for(&sim, 1), [""; 0]);
    assert_eq!(planned_with(&sim, 1), []);
}

/// Flow 2 §7.4, test 9. T-1 of GL-1 raised D-1, T-2 needs it, and D-1 is a duplicate of the
/// user's D-7, which is about no goal.
#[test]
fn a_goal_waits_for_the_decision_that_replaced_a_duplicate() {
    for asks in [true, false] {
        let mut sim = goals();
        add(&mut sim, covering(1, &[]));
        let subject = asks.then_some(DecisionSubject::Task { task_id: TaskId(1) });
        raise(
            &mut sim,
            DecisionRaised {
                subject,
                ..question("D-1")
            },
        );
        add(&mut sim, covering(2, if asks { &[] } else { &["D-1"] }));
        sim.input(from_nobody("D-7"));
        sim.input(superseded("D-1", "D-7"));
        for n in [1, 2] {
            let from = sim.task_state(n);
            sim.input(changed(n, from, DONE, TransitionCause::Hold));
        }

        assert_eq!(about(&sim, 1), ["D-7"]);
        assert_eq!(waits_for(&sim, 1), ["D-7"]);
        assert_eq!(planned_with(&sim, 1), ["D-7".into()]);

        let options = [option("A", "easy"), option("B", "easy")];
        sim.input(drafted("D-7", 1, &options));
        sim.input(answered("D-7", 1, "A", Person::User));
        assert_eq!(waits_for(&sim, 1), [""; 0]);
    }
}

// ---------- a task that somebody adds ----------

#[test]
fn a_task_covers_items_of_its_own_goal_only() {
    let sim = goals();
    let told = |row: TaskCreated| match sim.state.admit(&EventBody::TaskCreated(row)) {
        Ok(()) => "taken".to_owned(),
        Err(Refused(why)) => why,
    };
    let with = |goal: Option<u64>, covers: &[&str], fault_of: Option<u64>| TaskCreated {
        goal: goal.map(GoalId),
        covers: items(covers),
        fault_of: fault_of.map(GoalId),
        ..without_area(1)
    };

    assert_eq!(told(with(Some(1), &["a1", "a3"], None)), "taken");
    assert_eq!(told(with(Some(1), &[], None)), "taken");
    assert_eq!(told(with(None, &[], Some(2))), "taken");
    let not_an_item = "a2 is not an item of the goal of the task";
    assert_eq!(told(with(Some(2), &["a1", "a2"], None)), not_an_item);
    assert_eq!(told(with(None, &["a2"], None)), not_an_item);
    assert_eq!(told(with(None, &[], Some(9))), "GL-9 is not a goal");
    assert_eq!(
        told(with(Some(1), &[], Some(2))),
        "a fault of GL-2 links no goal, because it holds none open: leave out GL-1"
    );
}
