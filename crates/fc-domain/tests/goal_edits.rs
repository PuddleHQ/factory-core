//! Flow 11 §6.1: what a person can change of a goal, and what the core refuses. No command
//! does it yet, so the tests give the events as the writer would record them.
#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::goals::*;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::goal::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

/// M-1 to M-3, of which M-1 is active. GL-1 with a1 and a2 and GL-4 are in M-1, GL-2 in M-2
/// and GL-3 in M-3.
fn board() -> Sim {
    let mut sim = Sim::ready();
    for n in 1..=3 {
        sim.input(EventBody::MilestoneCreated(milestone(n, None)));
    }
    let first = goal(1, 1, &["it works", "it is fast"]);
    sim.input(EventBody::GoalCreated(first));
    for (n, milestone) in [(2, 2), (3, 3), (4, 1)] {
        sim.input(EventBody::GoalCreated(goal(n, milestone, &["it works"])));
    }
    sim
}

fn verdict(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

fn changed_as(change: impl FnOnce(&mut GoalChanged)) -> EventBody {
    let mut changed = goal_changed(1);
    change(&mut changed);
    EventBody::GoalChanged(changed)
}

fn moved(goal: u64, to: u64) -> EventBody {
    let milestone = Some(MilestoneId(to));
    EventBody::GoalChanged(GoalChanged {
        milestone,
        ..goal_changed(goal)
    })
}

/// The event of an edit of GL-1, which is recorded when the core takes it.
fn edit(sim: &mut Sim, edit: &GoalEdit) -> Result<GoalChanged, String> {
    let changed = sim.state.edited(GoalId(1), edit).map_err(|no| no.0)?;
    let body = EventBody::GoalChanged(changed.clone());
    sim.state.admit(&body).map_err(|no| no.0)?;
    sim.input(body);
    Ok(changed)
}

fn adds(text: &str) -> GoalEdit {
    GoalEdit {
        add: vec![text.into()],
        ..GoalEdit::default()
    }
}

fn removes(ids: &[u64]) -> GoalEdit {
    GoalEdit {
        remove: ids.iter().copied().map(CriterionId).collect(),
        ..GoalEdit::default()
    }
}

fn criterion(id: u64, text: &str) -> Criterion {
    Criterion {
        id: CriterionId(id),
        text: text.into(),
        from: ItemFrom::Driver,
    }
}

fn criteria(sim: &Sim) -> Vec<(u64, &str)> {
    let criteria = sim.state.goals[&GoalId(1)].acceptance.iter();
    criteria.map(|it| (it.id.0, it.text.as_str())).collect()
}

fn row(n: u64, goal: Option<u64>, deps: &[u64]) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        goal: goal.map(GoalId),
        deps: deps.iter().map(|n| Edge::done(TaskId(*n))).collect(),
        ..without_area(n)
    })
}

fn slots(sim: &mut Sim, slots: u32) {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host));
}

fn is_running(sim: &Sim, n: u64) -> bool {
    sim.task_state(n) == TaskState::Running
}

// ---------- the events ----------

#[test]
fn an_edit_leaves_what_it_does_not_name() {
    let mut sim = board();
    let before = sim.state.goals[&GoalId(1)].clone();

    let recorded = edit(
        &mut sim,
        &GoalEdit {
            name: Some("faster pages".into()),
            milestone: Some(MilestoneId(3)),
            add: vec!["it is small".into()],
            remove: vec![CriterionId(1)],
        },
    );

    let acceptance = vec![criterion(2, "it is fast"), criterion(3, "it is small")];
    assert_eq!(
        recorded.unwrap(),
        GoalChanged {
            name: Some("faster pages".into()),
            milestone: Some(MilestoneId(3)),
            acceptance: Some(acceptance.clone()),
            ..goal_changed(1)
        }
    );
    let after = Goal {
        name: "faster pages".into(),
        milestone: MilestoneId(3),
        acceptance,
        last_criterion: CriterionId(3),
        ..before
    };
    assert_eq!(sim.state.goals[&GoalId(1)], after);

    let only_the_name = GoalEdit {
        name: Some("fast pages".into()),
        ..GoalEdit::default()
    };
    let recorded = edit(&mut sim, &only_the_name).unwrap();
    assert_eq!(recorded.acceptance, None);
    let name = "fast pages".into();
    assert_eq!(sim.state.goals[&GoalId(1)], Goal { name, ..after });
    sim.assert_replays();
}

/// No command makes these two fields yet.
#[test]
fn an_event_can_set_the_spec_ids_and_the_exit_check() {
    let mut sim = board();
    let spec_ids = vec![SpecItem {
        id: "PX-12".into(),
        from: ItemFrom::Driver,
    }];

    sim.input(changed_as(|e| {
        e.spec_ids = Some(spec_ids.clone());
        e.exit_check = Some(ExitCheck::Agent);
    }));

    let goal = &sim.state.goals[&GoalId(1)];
    assert_eq!(goal.spec_ids, spec_ids);
    assert_eq!(goal.exit_check, ExitCheck::Agent);
}

/// Flow 11 §11. A log keeps these shapes for ever.
#[test]
fn an_edit_and_a_withdrawal_are_stored_as_the_flow_names_them() {
    let whole = changed_as(|e| {
        e.name = Some("faster pages".into());
        e.milestone = Some(MilestoneId(2));
        e.spec_ids = Some(vec![]);
        e.acceptance = Some(vec![criterion(2, "it is fast")]);
        e.exit_check = Some(ExitCheck::Agent);
    });
    for (body, stored) in [
        (
            whole,
            json!({"type": "goal.changed", "version": 1,
                   "payload": {"goal_id": "GL-1", "name": "faster pages", "milestone": "M-2",
                               "spec_ids": [],
                               "acceptance": [
                                   {"id": "a2", "text": "it is fast", "from": {"kind": "driver"}}],
                               "exit_check": {"kind": "agent"},
                               "source": {"kind": "driver"}}}),
        ),
        (
            moved(1, 2),
            json!({"type": "goal.changed", "version": 1,
                   "payload": {"goal_id": "GL-1", "milestone": "M-2",
                               "source": {"kind": "driver"}}}),
        ),
        (
            goal_withdrawn(1),
            json!({"type": "goal.withdrawn", "version": 1,
                   "payload": {"goal_id": "GL-1", "reason": "nobody needs it",
                               "source": {"kind": "driver"}}}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&body).unwrap(), stored);
        assert_eq!(serde_json::from_value::<EventBody>(stored).unwrap(), body);
        assert_eq!(body.kind(), Kind::Input);
    }
    let states = [
        GoalState::Open,
        GoalState::Closing,
        GoalState::Closed,
        GoalState::Withdrawn,
    ];
    assert_eq!(
        json!(states),
        json!(["open", "closing", "closed", "withdrawn"])
    );
}

#[test]
fn an_edit_or_a_withdrawal_of_a_goal_that_nobody_made_changes_nothing() {
    let mut sim = board();
    let goals = sim.state.goals.clone();

    sim.input(moved(9, 2));
    sim.input(goal_withdrawn(9));

    assert_eq!(sim.state.goals, goals);
}

// ---------- the criteria ----------

/// Two people edit the goal, and each saw it as it was before both.
#[test]
fn two_edits_at_once_both_count() {
    let mut sim = board();

    edit(&mut sim, &adds("the first")).unwrap();
    edit(&mut sim, &adds("the second")).unwrap();
    edit(&mut sim, &removes(&[1])).unwrap();

    let expected = [(2, "it is fast"), (3, "the first"), (4, "the second")];
    assert_eq!(criteria(&sim), expected);
}

/// Somebody made the whole list of the goal as it was before a3.
#[test]
fn a_list_that_was_made_of_an_older_goal_takes_no_id_twice() {
    let mut sim = board();
    let kept = [criterion(1, "it works"), criterion(2, "it is fast")];
    let late = changed_as(|e| {
        let new = criterion(3, "the second");
        e.acceptance = Some([&kept[..], &[new]].concat());
    });
    assert_eq!(verdict(&sim, &late), "admitted");

    edit(&mut sim, &adds("the first")).unwrap();
    assert_eq!(
        verdict(&sim, &late),
        "criterion a3 is not as it was: a criterion that changes gets a new id"
    );
    edit(&mut sim, &removes(&[3])).unwrap();
    assert_eq!(
        verdict(&sim, &late),
        "a3 is not the next criterion id, a4 is"
    );
}

/// A task that covered a3 must not count for what comes later.
#[test]
fn the_id_of_a_criterion_that_is_gone_never_comes_back() {
    let mut sim = board();
    edit(&mut sim, &adds("it is small")).unwrap();
    edit(&mut sim, &removes(&[2, 3])).unwrap();
    assert_eq!(criteria(&sim), [(1, "it works")]);

    edit(&mut sim, &adds("it is cheap")).unwrap();

    assert_eq!(criteria(&sim), [(1, "it works"), (4, "it is cheap")]);
    let json = serde_json::to_value(&sim.state).unwrap();
    assert_eq!(serde_json::from_value::<State>(json).unwrap(), sim.state);
    sim.assert_replays();
}

#[test]
fn a_list_of_criteria_keeps_the_old_ones_and_counts_the_new_ones_on() {
    let sim = board();
    let with = |list: &[(u64, &str)]| {
        let list = list.iter().map(|(id, text)| criterion(*id, text));
        let acceptance = Some(list.collect());
        verdict(&sim, &changed_as(|e| e.acceptance = acceptance))
    };
    let (a1, a2) = ((1, "it works"), (2, "it is fast"));
    let misplaced = |id| format!("criterion {id} is twice there, or not in its place");
    let long = "\u{e9}".repeat(2_001);

    assert_eq!(with(&[a1, a2, (3, "x"), (4, "y")]), "admitted");
    assert_eq!(with(&[a2]), "admitted");
    assert_eq!(with(&[(3, "x")]), "admitted");
    assert_eq!(with(&[a1, a2]), "the edit changes nothing of GL-1");
    assert_eq!(with(&[a2, a1]), misplaced("a1"));
    assert_eq!(with(&[a1, a1]), misplaced("a1"));
    assert_eq!(with(&[(3, "x"), a2]), misplaced("a2"));
    assert_eq!(
        with(&[a1, (4, "x")]),
        "a4 is not the next criterion id, a3 is"
    );
    assert_eq!(
        with(&[a1, (3, "x"), (3, "x")]),
        "a3 is not the next criterion id, a4 is"
    );
    assert_eq!(
        with(&[(1, "it works well")]),
        "criterion a1 is not as it was: a criterion that changes gets a new id"
    );
    assert_eq!(with(&[a1, (3, " ")]), "criterion a3 is empty");
    assert_eq!(
        with(&[a1, (3, &long)]),
        "criterion a3 has 2001 characters, at most 2000"
    );
    let many: Vec<(u64, &str)> = (3..=52).map(|id| (id, "x")).collect();
    assert_eq!(with(&many), "admitted");
    assert_eq!(
        with(&[&[a1], &many[..]].concat()),
        "the goal has 51 criteria, at most 50"
    );
}

#[test]
fn the_last_criterion_stays_and_the_refusal_names_the_withdrawal() {
    let mut sim = board();

    assert_eq!(
        edit(&mut sim, &removes(&[1, 2])).unwrap_err(),
        "a goal needs at least one criterion: `core goal withdraw GL-1 --reason <text>` gives \
         GL-1 up"
    );
    assert_eq!(
        edit(&mut sim, &removes(&[1, 7])).unwrap_err(),
        "a7 is not a criterion of GL-1"
    );
    assert_eq!(criteria(&sim).len(), 2);

    // Another text for each is another matter.
    let mut replaces = adds("it is right");
    replaces.remove = vec![CriterionId(1), CriterionId(2)];
    edit(&mut sim, &replaces).unwrap();
    assert_eq!(criteria(&sim), [(3, "it is right")]);
}

/// T-1 runs for a2. Nothing reads what a row covers yet, and the exit check will not ask for
/// it.
#[test]
fn a_row_goes_on_when_a_criterion_is_removed() {
    let mut sim = board();
    sim.input(row(1, Some(1), &[]));

    edit(&mut sim, &removes(&[2])).unwrap();

    assert!(is_running(&sim, 1));
    assert_eq!(sim.state.tasks[&TaskId(1)].goal, Some(GoalId(1)));
}

// ---------- the refusals ----------

#[test]
fn an_edit_has_to_change_something_that_a_goal_can_have() {
    let mut sim = board();
    sim.input(milestone_done(1));
    let with = |change: fn(&mut GoalChanged)| verdict(&sim, &changed_as(change));

    assert_eq!(with(|_| {}), "the edit changes nothing of GL-1");
    let same_name = with(|e| e.name = Some("goal 1".into()));
    assert_eq!(same_name, "the edit changes nothing of GL-1");
    assert_eq!(with(|e| e.name = Some("fast pages".into())), "admitted");
    assert_eq!(
        with(|e| e.name = Some("two\nlines".into())),
        "a name is one line that a person can see"
    );
    assert_eq!(with(|e| e.milestone = Some(MilestoneId(2))), "admitted");
    assert_eq!(
        with(|e| e.milestone = Some(MilestoneId(9))),
        "M-9 is not a milestone"
    );
    assert_eq!(
        verdict(&sim, &moved(2, 1)),
        "M-1 is done, so it takes no goal"
    );
    assert_eq!(
        with(|e| e.spec_ids = Some(vec![SpecItem {
            id: "PX-12".into(),
            from: ItemFrom::Driver
        }])),
        "the core reads no spec yet, so a goal has criteria only"
    );
}

/// Only the withdrawal has an event yet, so the test sets the other two states.
#[test]
fn a_goal_that_is_not_open_takes_no_edit_no_withdrawal_and_no_task() {
    let mut sim = board();
    sim.input(goal_withdrawn(2));
    let mut put = |n, state| sim.state.goals.get_mut(&GoalId(n)).unwrap().state = state;
    put(3, GoalState::Closing);
    put(4, GoalState::Closed);

    for (goal, why) in [
        (2, "GL-2 is withdrawn already"),
        (3, "GL-3 is closing: wait for the end of its exit check"),
        (4, "GL-4 is closed already"),
        (9, "GL-9 is not a goal"),
    ] {
        assert_eq!(verdict(&sim, &moved(goal, 1)), why);
        assert_eq!(verdict(&sim, &goal_withdrawn(goal)), why);
        let made = sim.state.edited(GoalId(goal), &adds("more"));
        assert_eq!(made, Err(Refused(why.into())));
        assert_eq!(
            verdict(&sim, &row(1, Some(goal), &[])),
            format!("GL-{goal} is not an open goal")
        );
    }
    assert_eq!(verdict(&sim, &row(1, Some(1), &[])), "admitted");
}

#[test]
fn a_withdrawal_needs_a_reason() {
    let sim = board();
    let because = |reason: String| {
        let withdrawn = GoalWithdrawn {
            goal_id: GoalId(1),
            reason,
            source: GoalSource::Driver,
        };
        verdict(&sim, &EventBody::GoalWithdrawn(withdrawn))
    };

    assert_eq!(because(" \n".into()), "say why GL-1 is given up");
    assert_eq!(because("it was wrong\nfrom the start".into()), "admitted");
    assert_eq!(because("\u{e9}".repeat(1_000)), "admitted");
    assert_eq!(
        because("\u{e9}".repeat(1_001)),
        "the reason has 1001 characters, at most 1000"
    );
}

// ---------- the move ----------

/// T-2 runs and T-1 waits. A move changes only what launches next.
#[test]
fn a_goal_that_moves_to_a_later_milestone_takes_its_waiting_rows_along() {
    let mut sim = board();
    slots(&mut sim, 1);
    sim.input(row(2, Some(1), &[]));
    let at = sim.current(2);
    sim.start(at);
    sim.input(row(1, Some(1), &[]));

    sim.input(moved(1, 2));
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(sim.task_state(2), TaskState::Done { finished_by: None });
    let held = sim.state.tasks[&TaskId(1)].held.as_ref().unwrap();
    assert_eq!(
        held.binding,
        Binding::Milestone {
            goal_id: GoalId(1),
            milestone_id: MilestoneId(2)
        }
    );
    sim.input(moved(1, 1));
    assert!(is_running(&sim, 1));
    sim.assert_replays();
}

/// GL-1 moves away from under T-2 of GL-4 and T-3 of no goal, which both wait for T-1.
#[test]
fn a_move_that_strands_a_row_of_an_earlier_milestone_is_refused() {
    let mut sim = board();
    slots(&mut sim, 0);
    sim.input(row(1, Some(1), &[]));
    sim.input(row(3, None, &[1]));
    assert_eq!(verdict(&sim, &moved(1, 2)), "admitted");
    sim.input(row(2, Some(4), &[3]));

    assert_eq!(
        verdict(&sim, &moved(1, 2)),
        "GL-1 cannot move to M-2, because T-2 would never start: it waits for T-3, and through \
         T-3 for T-1. T-1 is of M-2, which cannot start before M-1 is done, and M-1 cannot be \
         done before T-2 is. Move GL-4 to M-2 first"
    );
    let rename = changed_as(|e| e.name = Some("fast pages".into()));
    assert_eq!(verdict(&sim, &rename), "admitted");

    // Both together would be right, and one after the other is: first the one that waits.
    assert_eq!(verdict(&sim, &moved(4, 2)), "admitted");
    sim.input(moved(4, 2));
    assert_eq!(verdict(&sim, &moved(1, 2)), "admitted");
    assert_eq!(
        verdict(&sim, &moved(1, 3)),
        "GL-1 cannot move to M-3, because T-2 would never start: it waits for T-3, and through \
         T-3 for T-1. T-1 is of M-3, which cannot start before M-2 is done, and M-2 cannot be \
         done before T-2 is. Move GL-4 to M-3 first"
    );
}

/// GL-2 leaves GL-3 behind, whose T-1 its own T-2 waits for.
#[test]
fn a_goal_that_moves_ahead_of_what_it_waits_for_is_refused() {
    let mut sim = board();
    sim.input(moved(3, 2));
    sim.input(row(1, Some(3), &[]));
    sim.input(row(2, Some(2), &[1]));

    assert_eq!(
        verdict(&sim, &moved(2, 1)),
        "GL-2 cannot move to M-1, because T-2 would never start: it waits for T-1. T-1 is of M-2, \
         which cannot start before M-1 is done, and M-1 cannot be done before T-2 is. Move GL-3 \
         to M-1 first"
    );
    sim.input(moved(3, 1));
    assert_eq!(verdict(&sim, &moved(2, 1)), "admitted");
}

/// T-2 of GL-1 waits for T-1 of GL-4, and T-4 of GL-4 for T-3 of GL-1. So neither goal can go
/// first, and no order of the moves helps.
#[test]
fn moves_that_go_round_name_the_command_that_ends_a_wait() {
    let both_wait = || {
        let mut sim = board();
        slots(&mut sim, 0);
        sim.input(row(1, Some(4), &[]));
        sim.input(row(2, Some(1), &[1]));
        sim.input(row(3, Some(1), &[]));
        sim.input(row(4, Some(4), &[3]));
        sim
    };
    let mut sim = both_wait();

    let of_goal_1 = "GL-1 cannot move to M-2, because T-4 would never start: it waits for T-3. T-3 \
                     is of M-2, which cannot start before M-1 is done, and M-1 cannot be done \
                     before T-4 is. GL-4 cannot move first either. What lets GL-1 move: `core task \
                     remove-dep T-4 T-3` or a `core task drop` of one of the tasks";
    let of_goal_4 = "GL-4 cannot move to M-2, because T-2 would never start: it waits for T-1. T-1 \
                     is of M-2, which cannot start before M-1 is done, and M-1 cannot be done \
                     before T-2 is. GL-1 cannot move first either. What lets GL-4 move: `core task \
                     remove-dep T-2 T-1` or a `core task drop` of one of the tasks";
    assert_eq!(verdict(&sim, &moved(1, 2)), of_goal_1);
    assert_eq!(verdict(&sim, &moved(4, 2)), of_goal_4);

    // Either way out works.
    let mut dropped = both_wait();
    dropped.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(3),
        reason: "not needed".into(),
    }));
    assert_eq!(verdict(&dropped, &moved(1, 2)), "admitted");
    let removes = EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(4),
        dep: TaskId(3),
        to: vec![],
        cause: DepCause::Removed,
    });
    assert_eq!(verdict(&sim, &removes), "admitted");
    sim.input(removes);
    for goal in [1, 4] {
        assert_eq!(verdict(&sim, &moved(goal, 2)), "admitted");
        sim.input(moved(goal, 2));
    }
}

/// T-3 of GL-5 waits for T-2 of GL-4, and that for T-1 of GL-1. The first move is that of GL-5,
/// and each refusal names the next step to it.
#[test]
fn moves_that_have_an_order_are_named_step_by_step() {
    let mut sim = board();
    slots(&mut sim, 0);
    sim.input(EventBody::GoalCreated(goal(5, 1, &["it works"])));
    sim.input(row(1, Some(1), &[]));
    sim.input(row(2, Some(4), &[1]));
    sim.input(row(3, Some(5), &[2]));

    let ends_with = |sim: &Sim, goal: u64, way_out: &str| {
        let why = verdict(sim, &moved(goal, 2));
        assert!(why.ends_with(way_out), "{why}");
    };
    ends_with(&sim, 1, ". Move GL-4 to M-2 first");
    ends_with(&sim, 4, ". Move GL-5 to M-2 first");
    for goal in [5, 4, 1] {
        assert_eq!(verdict(&sim, &moved(goal, 2)), "admitted", "GL-{goal}");
        sim.input(moved(goal, 2));
    }
}

/// T-1 can finish, so nobody waits for its milestone. If it dies, the alert tells of T-2.
#[test]
fn a_goal_can_move_away_from_a_row_that_waits_for_a_running_one() {
    let mut sim = board();
    sim.input(row(1, Some(1), &[]));
    sim.input(row(2, Some(4), &[1]));
    assert!(is_running(&sim, 1));

    assert_eq!(verdict(&sim, &moved(1, 2)), "admitted");
    sim.input(moved(1, 2));
    assert_eq!(sim.state.alerts, []);

    sim.input(death(sim.current(1), Cause::InvalidResult));

    let [alert] = &sim.state.alerts[..] else {
        panic!("{:?}", sim.state.alerts);
    };
    let waits = Subject::Task { task_id: TaskId(2) };
    assert_eq!(
        (alert.kind, &alert.subject),
        (AlertKind::DepLaterMilestone, &waits)
    );
}

/// T-2 came to wait for T-1 of M-2 by a moved edge, which no command makes. The move of another
/// goal has nothing to do with it, and that of its own goal ends it.
#[test]
fn a_row_that_never_starts_as_it_is_refuses_no_move() {
    let mut sim = board();
    sim.input(row(1, Some(2), &[]));
    sim.input(row(2, Some(4), &[1]));
    assert_eq!(sim.state.alerts.len(), 1);

    assert_eq!(verdict(&sim, &moved(1, 3)), "admitted");
    assert_eq!(verdict(&sim, &moved(4, 2)), "admitted");
    sim.input(moved(4, 2));
    assert_eq!(sim.state.alerts, []);
}

/// M-1 ends and GL-3 comes to M-2 before the core has decided on either.
#[test]
fn a_goal_that_moves_into_the_milestone_that_starts_launches_in_that_pass() {
    let mut sim = board();
    sim.input(row(1, Some(3), &[]));
    let mut state = sim.state.clone();
    for body in [milestone_done(1), moved(3, 2)] {
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: state.now,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
    }

    let decisions = decide(&state).unwrap();

    assert_eq!(
        names(&decisions)[..3],
        ["milestone.state_changed", "job.created", "attempt.created"]
    );

    // The writer decides on each input by itself, and the row launches with the second.
    sim.input(milestone_done(1));
    assert!(!is_running(&sim, 1));
    sim.input(moved(3, 2));
    assert!(is_running(&sim, 1));
}
