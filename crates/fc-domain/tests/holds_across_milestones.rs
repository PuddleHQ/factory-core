//! Flow 2 §2: no decision waits for a task that starts only after a milestone which waits for
//! the decision (F11-J33). The core refuses the command, and ends a hold that comes to this.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::draft;
use common::goals::*;
use common::replaced::{DONE, add, needing, why_not};
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::{Line, Reader};
use fc_domain::goal::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

/// M-1, which is active, M-2 and M-3, with GL-1 to GL-3 in the milestone of their number. No
/// host can take a row, and no default applies.
fn board() -> Sim {
    board_with(Sim::ready())
}

fn board_with(mut sim: Sim) -> Sim {
    sim.defaults_apply = false;
    for n in 1..=3 {
        sim.input(EventBody::MilestoneCreated(milestone(n, None)));
    }
    for n in 1..=3 {
        sim.input(EventBody::GoalCreated(goal(n, n, &["it works"])));
    }
    sim
}

/// Row `n` of GL-`goal`, or of the maintenance lane, which no host can take.
fn row(n: u64, goal: Option<u64>, deps: &[u64], needs: &[&str]) -> TaskCreated {
    TaskCreated {
        required_tags: ["mars".to_owned()].into(),
        goal: goal.map(GoalId),
        deps: deps.iter().map(|n| Edge::done(TaskId(*n))).collect(),
        ..needing(n, needs)
    }
}

/// `id` came up in T-`about`, or in no task. It is open.
fn ask(sim: &mut Sim, id: &str, about: Option<u64>) {
    let subject = about.map(|n| DecisionSubject::Task { task_id: TaskId(n) });
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject,
        raised_by: None,
        ..question(id)
    }));
    sim.input(drafted(id, 1, &[option("A", "easy"), option("B", "easy")]));
}

fn defer(id: &str, until: u64) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: id.into(),
        until: TaskId(until),
        by: Person::Driver,
    })
}

fn steer(id: &str) -> EventBody {
    EventBody::DecisionSteered(DecisionSteered {
        decision_id: id.into(),
        proposal: words("why not a database?"),
        by: Person::Driver,
    })
}

fn hold(sim: &mut Sim, id: &str, until: u64) {
    let command = defer(id, until);
    assert_eq!(sim.state.admit(&command), Ok(()));
    sim.input(command);
    let held = DecisionState::Held {
        until: TaskId(until),
    };
    assert_eq!(state_of(sim, id), held);
}

fn state_of(sim: &Sim, id: &str) -> DecisionState {
    sim.state.decisions[&id.into()].state.clone()
}

fn put(sim: &mut Sim, n: u64, to: TaskState) -> Vec<EventBody> {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold))
}

fn released(id: &str, trigger: u64) -> EventBody {
    EventBody::DecisionReleased(DecisionReleased {
        decision_id: id.into(),
        trigger: TaskId(trigger),
        outcome: ReleaseOutcome::Cycle,
    })
}

/// The start of the refusal: T-`n` waits for M-`later`, and `id` holds M-`first`.
fn never(n: u64, later: u64, first: u64, id: &str) -> String {
    format!(
        "T-{n} waits for M-{later}, by its own goal or through other tasks. M-{later} starts after \
         M-{first}, and that cannot be done before {id} has an answer, so neither would ever go \
         on. Name another task. "
    )
}

fn is_refused(sim: &Sim, until: u64, why: &str) {
    let told = why_not(sim, &defer("D-1", until));
    assert!(told.starts_with(why), "{told}");
}

/// Flow 2 §7.4, test 11. T-1 is done, and its question still keeps GL-1 open.
#[test]
fn a_decision_about_a_goal_waits_for_no_task_of_a_later_milestone() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[], &[]));
    ask(&mut sim, "D-1", Some(1));
    put(&mut sim, 1, DONE);
    add(&mut sim, row(2, Some(2), &[], &[]));
    add(&mut sim, row(3, None, &[2], &[]));
    add(&mut sim, row(4, Some(1), &[], &[]));
    add(&mut sim, row(5, None, &[], &[]));

    assert_eq!(
        why_not(&sim, &defer("D-1", 2)),
        "T-2 waits for M-2, by its own goal or through other tasks. M-2 starts after M-1, and that \
         cannot be done before D-1 has an answer, so neither would ever go on. Name another task. \
         D-1 is the driver's decision. It is open. To answer it, run `core decision answer D-1 \
         --draft 1 --option <option>`"
    );
    is_refused(&sim, 3, &never(3, 2, 1, "D-1"));
    for until in [4, 5] {
        assert_eq!(sim.state.admit(&defer("D-1", until)), Ok(()), "T-{until}");
    }
    let paused = TaskState::Paused {
        reason: "look first".into(),
    };
    let reason = BlockedReason::RelaunchCap;
    for state in [paused, TaskState::Blocked { reason }] {
        put(&mut sim, 2, state);
        is_refused(&sim, 2, &never(2, 2, 1, "D-1"));
    }
}

/// Nothing of M-1 waits for D-1 until T-3 does.
#[test]
fn a_decision_that_a_task_of_the_goal_needs_holds_the_milestone() {
    let mut sim = board();
    ask(&mut sim, "D-1", None);
    add(&mut sim, row(1, Some(1), &[], &[]));
    add(&mut sim, row(2, Some(2), &[], &[]));
    assert_eq!(sim.state.admit(&defer("D-1", 2)), Ok(()));

    add(&mut sim, row(3, None, &[], &["D-1"]));
    assert_eq!(sim.state.admit(&defer("D-1", 2)), Ok(()));
    // T-4 waits for T-3, which is maintenance and needs D-1.
    add(&mut sim, row(4, Some(1), &[3], &[]));

    is_refused(&sim, 2, &never(2, 2, 1, "D-1"));
    put(&mut sim, 4, DONE);
    assert_eq!(sim.state.admit(&defer("D-1", 2)), Ok(()));
}

/// D-2 is about GL-1 and waits for T-2, which needs D-1.
#[test]
fn a_goal_waits_for_the_decision_behind_the_hold_of_its_own_one() {
    let mut sim = board();
    ask(&mut sim, "D-1", None);
    add(&mut sim, row(1, Some(1), &[], &[]));
    ask(&mut sim, "D-2", Some(1));
    put(&mut sim, 1, DONE);
    add(&mut sim, row(2, None, &[], &["D-1"]));
    add(&mut sim, row(3, Some(2), &[], &[]));
    assert_eq!(sim.state.admit(&defer("D-1", 3)), Ok(()));

    hold(&mut sim, "D-2", 2);

    is_refused(&sim, 3, &never(3, 2, 1, "D-1"));
}

/// D-1 is about GL-2, so M-3 waits for it, and with M-3 T-3. T-1 of GL-1 waits for T-3. So
/// D-1 holds M-1 too, and with that T-4 of its own goal.
#[test]
fn a_milestone_that_the_decision_holds_can_lead_to_an_earlier_one() {
    let mut sim = board();
    add(&mut sim, row(2, Some(2), &[], &[]));
    ask(&mut sim, "D-1", Some(2));
    put(&mut sim, 2, DONE);
    add(&mut sim, row(3, Some(3), &[], &[]));
    add(&mut sim, row(4, Some(2), &[], &[]));
    is_refused(&sim, 3, &never(3, 3, 2, "D-1"));
    assert_eq!(sim.state.admit(&defer("D-1", 4)), Ok(()));

    add(&mut sim, row(5, Some(1), &[3], &[]));

    is_refused(&sim, 4, &never(4, 2, 1, "D-1"));
    is_refused(&sim, 3, &never(3, 3, 1, "D-1"));
}

#[test]
fn a_goal_that_has_ended_or_a_milestone_that_is_done_holds_nothing() {
    let start = || {
        let mut sim = board();
        add(&mut sim, row(1, Some(1), &[], &[]));
        ask(&mut sim, "D-1", Some(1));
        put(&mut sim, 1, DONE);
        add(&mut sim, row(2, Some(2), &[], &[]));
        sim
    };
    let with = |state| {
        let mut sim = start();
        // No event closes a goal yet.
        sim.state.goals.get_mut(&GoalId(1)).unwrap().state = state;
        sim.state.admit(&defer("D-1", 2))
    };
    for state in [GoalState::Open, GoalState::Closing] {
        assert!(with(state).is_err(), "{state:?}");
    }
    for state in [GoalState::Closed, GoalState::Withdrawn] {
        assert_eq!(with(state), Ok(()), "{state:?}");
    }

    let mut sim = start();
    add(&mut sim, row(3, Some(3), &[], &[]));
    sim.input(milestone_done(1));
    for until in [2, 3] {
        assert_eq!(sim.state.admit(&defer("D-1", until)), Ok(()), "T-{until}");
    }
}

/// T-2 runs although its goal has moved to M-2. When it has to start again it waits for M-2.
#[test]
fn a_task_that_runs_can_be_waited_for_until_it_has_to_start_again() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[], &[]));
    ask(&mut sim, "D-1", Some(1));
    add(&mut sim, row(2, Some(2), &[], &[]));
    put(&mut sim, 2, TaskState::Running);
    hold(&mut sim, "D-1", 2);

    let decisions = put(&mut sim, 2, queued(None));

    assert!(decisions.contains(&released("D-1", 2)), "{decisions:?}");
    assert_eq!(state_of(&sim, "D-1"), DecisionState::Open);
}

// ---------- a steer ----------

/// D-1 came up in T-2 of GL-2, and T-1 of GL-1 needs it. The task for the proposal would be
/// of GL-2.
#[test]
fn a_steer_is_refused_when_the_task_for_it_could_never_start() {
    let mut sim = board();
    add(&mut sim, row(2, Some(2), &[], &[]));
    ask(&mut sim, "D-1", Some(2));
    assert_eq!(sim.state.admit(&steer("D-1")), Ok(()));
    let steers = "To have another idea looked into first, run `core decision steer D-1";
    let defers = "To let a task end first, run `core decision defer D-1 --until <task>`.";
    let told = page(&sim);
    assert!(told.contains(steers) && told.contains(defers), "{told}");

    add(&mut sim, row(3, Some(1), &[], &["D-1"]));

    let told = page(&sim);
    assert!(!told.contains(steers) && told.contains(defers), "{told}");

    assert_eq!(
        why_not(&sim, &steer("D-1")),
        "a task that looks into the proposal would be of GL-2, as T-2 is, and wait for M-2. M-2 \
         starts after M-1, and that cannot be done before D-1 has an answer, so neither would ever \
         go on. D-1 is the driver's decision. It is open. Not started before the answer: T-3. To \
         answer it, run `core decision answer D-1 --draft 1 --option <option>`"
    );
    // The task for it is maintenance then.
    sim.input(goal_withdrawn(2));
    assert_eq!(sim.state.admit(&steer("D-1")), Ok(()));
    sim.input(steer("D-1"));
    assert_eq!(
        state_of(&sim, "D-1"),
        DecisionState::Held { until: TaskId(4) }
    );
    assert_eq!(sim.state.tasks[&TaskId(4)].goal, None);
}

#[test]
fn a_steer_of_an_unknown_decision_is_refused_as_before() {
    let why = "unknown decision D-9: the core has no decision with this id";
    assert_eq!(
        board().state.admit(&steer("D-9")),
        Err(Refused(why.to_owned()))
    );
}

// ---------- a hold that comes to this later ----------

fn page(sim: &Sim) -> String {
    let reader = Reader {
        person: Person::Driver,
        time: |at| at.0.to_string(),
        defaults_apply: false,
    };
    let lines = decision_shown(&sim.state, "D-1", reader);
    let lines = lines.into_iter().map(|line| match line {
        Line::Core(text) | Line::Command(text) | Line::Terminal(text) | Line::Quote(text) => {
            format!("{text}\n")
        }
    });
    lines.collect()
}

/// D-1 waits for T-2. Each of these then puts T-2 behind M-1, which waits for D-1.
#[test]
fn a_hold_ends_when_its_task_comes_to_wait_for_a_milestone_behind_the_decision() {
    let to_m2 = EventBody::GoalChanged(GoalChanged {
        milestone: Some(MilestoneId(2)),
        ..goal_changed(4)
    });
    let needs_it = EventBody::TaskCreated(row(4, Some(1), &[], &["D-1"]));
    // T-2 leaves its work to T-3 of GL-2.
    let duplicate = TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(3) },
    };
    let duplicate = changed(2, queued(None), duplicate, TransitionCause::Hold);
    let finished = TaskState::Done {
        finished_by: Some(TaskId(3)),
    };
    let finished = changed(2, queued(None), finished, TransitionCause::Hold);
    let itself = "T-2 came to wait";
    let next = "T-3, which goes on with its work, waits";
    for (about, of_goal, then, who) in [
        (Some(1), Some(4), to_m2, itself),
        (None, Some(2), needs_it, itself),
        (Some(1), Some(4), duplicate, next),
        (Some(1), Some(4), finished, next),
    ] {
        let why = format!(
            "D-1 waited for T-2 first, and {who} for D-1 itself: it waits for M-2. M-2 starts \
             after M-1, and that cannot be done before D-1 has an answer. So D-1 is open again, \
             with no new draft.\n"
        );
        let mut sim = board();
        sim.input(EventBody::GoalCreated(goal(4, 1, &["it works"])));
        add(&mut sim, row(1, Some(1), &[], &[]));
        ask(&mut sim, "D-1", about);
        put(&mut sim, 1, DONE);
        add(&mut sim, row(2, of_goal, &[], &[]));
        add(&mut sim, row(3, Some(2), &[], &[]));
        hold(&mut sim, "D-1", 2);

        let decisions = sim.input(then);

        assert!(decisions.contains(&released("D-1", 2)), "{decisions:?}");
        assert_eq!(state_of(&sim, "D-1"), DecisionState::Open);
        assert_eq!(sim.state.decisions[&"D-1".into()].drafts_ordered, 1);
        let page = page(&sim);
        assert!(page.contains(&why), "{page}");
        assert_eq!(fold(&sim.log), sim.state);
    }
}

/// T-2 left its work to T-3 of GL-2. Once the wait is over, the page names nobody who waits.
#[test]
fn the_page_names_no_task_that_waits_when_the_one_with_the_work_has_ended() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[], &["D-1"]));
    ask(&mut sim, "D-1", None);
    add(&mut sim, row(2, None, &[], &[]));
    add(&mut sim, row(3, Some(2), &[], &[]));
    hold(&mut sim, "D-1", 2);
    let finished_by = Some(TaskId(3));
    put(&mut sim, 2, TaskState::Done { finished_by });
    put(&mut sim, 3, DONE);

    let page = page(&sim);

    let why = "D-1 waited for T-2 first, and its work came to wait for D-1 itself. So D-1 is open \
               again, with no new draft.\n";
    assert!(page.contains(why), "{page}");
}

/// The run that asked cannot know the milestones, so its result is taken (F11-J45). The wait
/// ends as it begins.
#[test]
fn a_question_that_names_a_task_of_a_later_milestone_is_open_with_its_first_draft() {
    let mut sim = board_with(Sim::ready_with(config_with_complex(None)));
    add(&mut sim, row(1, Some(1), &[], &[]));
    add(&mut sim, row(2, Some(2), &[], &[]));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        held_until: Some(TaskId(2)),
        ..question("D-1")
    }));

    let options = [full_option("A", "easy", &[]), full_option("B", "easy", &[])];
    let decisions = draft(&mut sim, "D-1", 1, &json!({"entry": entry_of(&options)}));

    let of_it: Vec<&str> = names(&decisions)
        .into_iter()
        .filter(|name| name.starts_with("decision."))
        .collect();
    assert_eq!(
        of_it,
        ["decision.posted", "decision.held", "decision.released"]
    );
    assert!(decisions.contains(&released("D-1", 2)), "{decisions:?}");
    assert_eq!(state_of(&sim, "D-1"), DecisionState::Open);
}

// ---------- the redesign of a task of the goal ----------

/// T-1 of GL-1 has an open pull request and waits for its redesign D-1. GL-2 is in M-2.
fn redesigned() -> Sim {
    let mut sim = landing_on(&["gates"]);
    sim.defaults_apply = false;
    for n in 1..=2 {
        sim.input(EventBody::MilestoneCreated(milestone(n, None)));
        sim.input(EventBody::GoalCreated(goal(n, n, &["it works"])));
    }
    sim.state.tasks.get_mut(&TaskId(1)).unwrap().goal = Some(GoalId(1));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        raised_by: None,
        ..question("D-1")
    }));
    let reason = BlockedReason::Redesign;
    put(&mut sim, 1, TaskState::Blocked { reason });
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    sim
}

/// Issue 32. T-1 itself waits for the answer, and with it M-1.
#[test]
fn the_redesign_of_a_task_of_the_goal_waits_for_no_task_of_a_later_milestone() {
    let mut sim = redesigned();
    let next = sim.state.next_task_id().0;
    add(&mut sim, row(next, Some(2), &[], &[]));

    is_refused(&sim, next, &never(next, 2, 1, "D-1"));
}

/// It repairs a pull request that is there already, so it waits for no milestone (F4-J105).
#[test]
fn a_decision_can_wait_for_a_repair_of_a_later_milestone() {
    let mut sim = redesigned();
    let next = sim.state.next_task_id().0;
    add(&mut sim, row(next, Some(2), &[], &[]));
    sim.state.tasks.get_mut(&TaskId(next)).unwrap().fix_of = fix_row(next).fix_of;

    assert_eq!(sim.state.admit(&defer("D-1", next)), Ok(()));
}
