//! Flow 2 §7: another option replaces a default. What undoes the old one, the copies of
//! the tasks that ran with it, and what waits for the undo.

mod common;
use common::decisions::*;
use common::goals::*;
use common::replaced::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::Reader;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};

// ---------- the undo ----------

/// The end of the text of each task that undoes an option.
const LEAVE_NOTHING: &str = "\n\nIf this brings back work for an option that was replaced \
                             before, take that back too, until nothing of a replaced option is \
                             left.";

/// T-1 is done, T-2 runs and T-3 waits, all for option A. T-4 and T-5 undo it, and T-6 is
/// for option B.
#[test]
fn the_rows_of_the_undo_plan_come_first_and_wait_for_what_still_runs() {
    let a = [row("r1"), row("r2"), entry_row("r3", &["r2"])];
    let mut u1 = row("u1");
    u1["kind"] = json!("research");
    u1["required_tags"] = json!(["linux"]);
    let plan = json!({"files": ["src/z.rs"], "rows": [u1, entry_row("u2", &["u1", "T-1", "x"])]});
    let mut sim = ready_for_research();
    default_a(&mut sim, "D-1", &a, &plan, &[row("b1")]);
    finish(&mut sim, 1);
    sim.start(sim.current(2));

    let decisions = answer_b(&mut sim, "D-1");

    let undo = |n, key: &str, deps| TaskCreated {
        task_id: TaskId(n),
        repo: REPO.into(),
        title: format!("build {key}"),
        text: format!("Build {key}.{LEAVE_NOTHING}"),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint {
            files: vec![format!("src/{key}.rs")],
            area: String::new(),
        },
        required_tags: Tags::new(),
        deps,
        needs: vec![],
        source: TaskSource::Revert {
            decision_id: "D-1".into(),
            ruling_no: 1,
        },
        fix_of: None,
        rulings: vec![],
    };
    let made = created(&decisions);
    assert_eq!(
        made[..2],
        [
            TaskCreated {
                kind: TaskKind::Research,
                required_tags: ["linux".to_owned()].into(),
                ..undo(4, "u1", vec![])
            },
            undo(5, "u2", vec![done(4)]),
        ]
    );
    assert_eq!(
        made[2..]
            .iter()
            .map(|row| row.task_id.0)
            .collect::<Vec<_>>(),
        [6]
    );
    let carried = carried_out(&decisions);
    assert_eq!(carried.revert_tasks, [TaskId(4), TaskId(5)]);
    assert_eq!(carried.copies, []);
    for (n, waited_for) in [(4, &[2][..]), (5, &[2, 4]), (6, &[4, 5])] {
        assert!(
            decisions.contains(&waits_for(n, waited_for)),
            "T-{n}: {decisions:?}"
        );
    }

    let states = |sim: &Sim| [4, 5, 6].map(|n| sim.task_state(n));
    let (waits, runs) = (queued(None), TaskState::Running);
    assert_eq!(states(&sim), [&waits, &waits, &waits].map(Clone::clone));
    sim.input(result(
        sim.current(2),
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));
    assert_eq!(states(&sim), [&runs, &waits, &waits].map(Clone::clone));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(5),
        reason: "nobody needs it".into(),
    }));
    assert_eq!(sim.task_state(6), waits);
}

/// A plan without rows says in lists what there is to undo, and one task gets them.
#[test]
fn a_plan_without_rows_gives_one_that_has_its_lists() {
    let undo = |plan: &Value| {
        let mut sim = Sim::ready();
        default_a(&mut sim, "D-1", &[row("r1")], plan, &[]);
        sim.start(sim.current(1));
        let mut made = created(&answer_b(&mut sim, "D-1"));
        assert_eq!(made.len(), 1);
        let one = made.remove(0);
        (one.title, one.text, one.footprint.files)
    };
    let title = "undo \"A\" of D-1".to_owned();
    let text = "Another option replaced \"A\" of D-1. Take back what was done for \"A\".";

    let plan = json!({"files": ["src/a.rs", "src/b.rs"], "config": ["store"],
        "knobs": ["STORE_MAX"], "prs": ["#7", "#8"]});
    let lists = "\nFiles: src/a.rs, src/b.rs\nConfiguration: store\nKnobs: STORE_MAX\n\
                 Pull requests: #7, #8";
    let files = vec!["src/a.rs".to_owned(), "src/b.rs".to_owned()];
    assert_eq!(
        undo(&plan),
        (
            title.clone(),
            format!("{text}{lists}{LEAVE_NOTHING}"),
            files
        )
    );
    for nothing in [json!({}), Value::Null] {
        let text = format!("{text}{LEAVE_NOTHING}");
        assert_eq!(undo(&nothing), (title.clone(), text, vec![]));
    }
}

/// T-1 never started, so option A changed nothing.
#[test]
fn an_option_that_nothing_ran_with_is_not_undone() {
    let mut sim = Sim::ready();
    add(&mut sim, without_area(9));
    default_a(
        &mut sim,
        "D-1",
        &[entry_row("r1", &["T-9"])],
        &json!({}),
        &[row("b1")],
    );

    let decisions = answer_b(&mut sim, "D-1");

    let made: Vec<u64> = created(&decisions)
        .iter()
        .map(|row| row.task_id.0)
        .collect();
    assert_eq!(made, [11]);
    assert_eq!(carried_out(&decisions).revert_tasks, []);
    assert_eq!(sim.task_state(11), TaskState::Running);
}

/// T-8 is P0 and waits for D-1, so the undo holds it up.
#[test]
fn the_undo_is_as_urgent_as_what_waits_for_the_decision() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    let urgent = TaskCreated {
        priority: Priority::P0,
        deps: vec![done(1)],
        ..needing(8, &["D-1"])
    };
    add(&mut sim, urgent);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(created(&decisions)[0].priority, Priority::P0);
}

/// D-1 redesigns T-1, which has a goal, and T-2 does that with option A.
fn a_task_of_a_goal_was_redesigned() -> Sim {
    let mut sim = Sim::ready();
    add_goal(&mut sim, 1);
    add(
        &mut sim,
        TaskCreated {
            goal: Some(GoalId(1)),
            priority: Priority::P3,
            ..without_area(1)
        },
    );
    asks_for_a_redesign(&mut sim, "D-1", 1, 7);
    redesigned(&mut sim, "D-1", (1, 7), &[row("r1")], &[row("b1")]);
    sim.start(sim.current(2));
    sim
}

/// T-3 undoes option A, and T-4 is for option B. That one has the work of T-1, which gets no
/// copy.
#[test]
fn the_new_option_of_a_redesign_has_the_goal_of_its_task_and_the_undo_has_none() {
    let mut sim = a_task_of_a_goal_was_redesigned();

    let decisions = answer_b(&mut sim, "D-1");

    let rows = created(&decisions);
    let rows = rows
        .iter()
        .map(|row| (row.task_id.0, row.goal, row.priority));
    assert_eq!(
        rows.collect::<Vec<_>>(),
        [(3, None, Priority::P3), (4, Some(GoalId(1)), Priority::P3)]
    );
}

/// The work of T-2 comes to the integration branch after the withdrawal, and T-3 still takes
/// it back.
#[test]
fn an_option_is_undone_although_the_goal_of_its_work_was_withdrawn() {
    let mut sim = a_task_of_a_goal_was_redesigned();
    answer_b(&mut sim, "D-1");

    sim.input(goal_withdrawn(1));

    let reason = DropReason::GoalWithdrawn { goal_id: GoalId(1) };
    let states = [3, 4].map(|n| sim.task_state(n));
    assert_eq!(states, [queued(None), TaskState::Dropped { reason }]);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

/// T-1 is paused and is dropped at once. Its pull request can merge until GitHub shows it
/// closed.
#[test]
fn the_undo_waits_until_a_pull_request_of_the_old_option_is_closed() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    open_pr(&mut sim, 1, 7, HEAD);
    pause(&mut sim, 1);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert!(decisions.contains(&waits_for(2, &[1])), "{decisions:?}");
    assert_eq!(sim.task_state(2), queued(None));
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..seen(7, HEAD)
    }));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// No command pauses a task yet.
fn pause(sim: &mut Sim, n: u64) -> TaskState {
    let paused = TaskState::Paused {
        reason: "the user looks into it".into(),
    };
    let from = sim.task_state(n);
    sim.input(changed(n, from, paused.clone(), TransitionCause::Dispatch));
    assert_eq!(sim.task_state(n), paused);
    paused
}

/// The run of T-1 asked something at its end, so T-3 goes on with its work and is dropped
/// at once. Pull request 7 of T-1 is open until GitHub shows the close.
#[test]
fn the_undo_waits_for_a_row_that_handed_its_work_on_until_its_pull_request_is_closed() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "again"));
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    answer_b(&mut sim, "D-1");

    finish_with(&mut sim, 1, &asks);

    assert_eq!(sim.task_state(3), replaced("D-1"));
    assert_eq!(sim.task_state(2), queued(None));
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..observation(HEAD, STOPPED)
    }));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// No poll ever shows the close of a pull request that was deleted, so the undo starts.
#[test]
fn the_undo_does_not_wait_for_a_pull_request_that_was_deleted() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    open_pr(&mut sim, 1, 7, HEAD);
    pause(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert_eq!(sim.task_state(2), queued(None));
    assert_eq!(
        why_not(&sim, &remove_dep(2, 1)),
        "T-2 waits for T-1, and no command removes that. T-1 has ended, and somebody has to merge \
         or close its open pull request on GitHub"
    );

    show_deleted(&mut sim, 7);

    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(told(&sim, AlertKind::PrUnreadable), DELETED);
}

// ---------- the copies ----------

/// No option makes T-1, and its work is undone with option A. So T-11 does it once more.
#[test]
fn a_row_that_ran_with_the_old_option_is_copied_for_the_new_one() {
    let original = TaskCreated {
        title: "add the parser".into(),
        text: "It reads the new format.".into(),
        kind: TaskKind::Research,
        goal: Some(GoalId(1)),
        priority: Priority::P1,
        deps: vec![done(8), ended(9)],
        source: TaskSource::FollowUp { parent: TaskId(5) },
        rulings: vec![ruling_ref("D-4", 1)],
        ..needing(1, &["D-1"])
    };
    let mut sim = ready_for_research();
    add_goal(&mut sim, 1);
    for n in [8, 9] {
        add(&mut sim, without_area(n));
        finish(&mut sim, n);
    }
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    add(&mut sim, original.clone());
    sim.start(sim.current(1));

    let decisions = answer_b(&mut sim, "D-1");

    let copy = TaskCreated {
        task_id: TaskId(11),
        deps: vec![done(8)],
        ..original
    };
    assert_eq!(created(&decisions)[1..], [copy]);
    let copied = CopiedTask {
        task_id: TaskId(11),
        copy_of: TaskId(1),
        state: queued(None),
    };
    assert_eq!(carried_out(&decisions).copies, [copied]);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(task_of(&sim, 11).copy_of, Some(TaskId(1)));
}

/// T-1 did its work with option A before its goal was withdrawn. That stays in the product, so
/// the copy T-3 brings it back after the undo T-2, for no goal.
#[test]
fn work_of_a_withdrawn_goal_is_copied_for_no_goal() {
    let mut sim = with_default(&[], &[]);
    add_goal(&mut sim, 1);
    let of_the_goal = TaskCreated {
        goal: Some(GoalId(1)),
        ..needing(1, &["D-1"])
    };
    add(&mut sim, of_the_goal);
    finish(&mut sim, 1);
    sim.input(goal_withdrawn(1));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(3, 1)]);
    assert_eq!(task_of(&sim, 3).goal, None);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

/// T-2 undoes option A, and the copy T-3 waits for that. It then runs with option B.
#[test]
fn a_copy_starts_once_the_old_option_is_undone() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let held = answer_b(&mut sim, "D-1");
    assert!(held.contains(&waits_for(3, &[2])), "{held:?}");

    finish(&mut sim, 1);
    assert_eq!(sim.task_state(3), queued(None));
    finish(&mut sim, 2);

    assert_eq!(sim.task_state(1), DONE);
    assert_eq!(sim.task_state(3), TaskState::Running);
    let ran_with = |n| task_of(&sim, n).ran_with.clone();
    assert_eq!(ran_with(1), [ruling_ref("D-1", 1)]);
    assert_eq!(ran_with(3), [ruling_ref("D-1", 2)]);
}

/// A person paused the work, and another option does not end that.
#[test]
fn the_copy_of_a_paused_row_is_paused() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let paused = pause(&mut sim, 1);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert_eq!(carried_out(&decisions).copies[0].state, paused);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), paused);
}

/// The table of §7.1: T-1 is of the option, T-2 was dropped by a person after it ran, and
/// T-3 never ran.
#[test]
fn only_a_row_that_ran_and_that_no_option_makes_is_copied() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    add(&mut sim, needing(2, &["D-1"]));
    sim.start(sim.current(2));
    sim.input(death(sim.current(2), Cause::HostLost));
    sim.input(drop_task(2));
    assert!(sim.task_state(2).is_terminal());
    let waits = TaskCreated {
        deps: vec![done(1)],
        ..needing(3, &["D-1"])
    };
    add(&mut sim, waits);
    assert_eq!(task_of(&sim, 1).ran_with, [ruling_ref("D-1", 1)]);
    assert_eq!(task_of(&sim, 2).ran_with, [ruling_ref("D-1", 1)]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
    assert_eq!(sim.task_state(3), queued(None));
}

/// T-2 repairs the pull request of T-1 and ran with the same option. It follows that pull
/// request, so the undo waits for T-1 alone and T-2 has no copy. T-9 left its work to T-2.
#[test]
fn a_repair_is_neither_copied_nor_waited_for() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(observed(PrObserved {
        mergeable: Mergeable::Conflicting,
        ..seen(7, HEAD)
    }));
    let repair = fix_round(&sim).unwrap();
    sim.start(repair);
    let ran_with = [ruling_ref("D-1", 1)];
    assert_eq!(task_of(&sim, 2).ran_with, ran_with);
    add(&mut sim, without_area(9));
    ends_as_a_duplicate(&mut sim, 9, 2);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(11, 1), (12, 9)]);
    assert!(decisions.contains(&waits_for(10, &[1])), "{decisions:?}");
}

/// T-1 ran with option A, and its pull request needs a repair after B replaced A. The undo
/// waits for that pull request, so the repair does not wait for the undo. The repair runs
/// with option B, but it is no work for that one. So the third option has nothing to undo.
#[test]
fn a_repair_of_an_old_row_waits_for_no_undo_and_is_no_reason_for_one() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    let decisions = next_default(&mut sim, 2, "B", &[]);
    assert!(decisions.contains(&waits_for(2, &[1])), "{decisions:?}");

    sim.input(observed(PrObserved {
        mergeable: Mergeable::Conflicting,
        ..seen(7, HEAD)
    }));

    let repair = task_of(&sim, 4);
    assert!(repair.fix_of.is_some());
    assert_eq!(repair.needs, ["D-1".into()]);
    assert_eq!(repair.state, TaskState::Running);
    assert_eq!(repair.ran_with, [ruling_ref("D-1", 2)]);
    let decisions = next_default(&mut sim, 3, "C", &[]);
    assert_eq!(created(&decisions), []);
}

/// The merge queue holds pull request 7 of T-1 when option B comes, and nothing takes it out.
/// The queue does, because its checks fail. The core arms the head once more and then starts a
/// repair, as for any task. The undo, T-2, waits for all of it.
#[test]
fn the_merge_queue_keeps_the_pull_request_of_an_old_row_and_its_removals_lead_to_a_repair() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    let green = PrObserved {
        merge_state: MergeState::Clean,
        ..observation(HEAD, Some(Conclusion::Success))
    };
    let queued_at = |removal: LastRemoval| PrObserved {
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: None,
            commit_sha: None,
        }),
        last_removal: removal,
        ..green.clone()
    };
    let removed = |at: &str| LastRemoval::Removed {
        at: at.into(),
        reason: "failed_checks".into(),
        failed: vec![],
    };
    let out = |at: &str| PrObserved {
        last_removal: removed(at),
        ..green.clone()
    };
    sim.input(observed(green.clone()));
    sim.input(armed(HEAD));
    sim.input(observed(queued_at(LastRemoval::Never)));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(
        names(&decisions),
        [
            "task.created",
            "task.created",
            "decision.carried",
            "queue.held",
            "queue.held"
        ]
    );
    let again = sim.input(observed(out("1")));
    assert_eq!(names(&again), ["lander.arm_requested"]);
    sim.input(armed(HEAD));
    sim.input(observed(queued_at(removed("1"))));
    sim.input(observed(out("2")));
    let repair = task_of(&sim, 4);
    assert!(repair.fix_of.is_some());
    assert_eq!(repair.state, TaskState::Running);
    assert_eq!(sim.task_state(2), queued(None));

    show_merged(&mut sim, 7);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// The rounds of T-1 are used up while the undo waits for its pull request. An investigator
/// looks into it, and finds that no repair helps. T-1 ends, and then the undo starts.
#[test]
fn the_undo_starts_when_no_repair_of_the_old_row_helps() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    sim.start(sim.current(1));
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    let conflict = |sim: &mut Sim, sha: &str| {
        red::show(sim, sha, |shown| shown.mergeable = Mergeable::Conflicting);
    };
    conflict(&mut sim, HEAD);
    for n in 2..=4 {
        repair(&mut sim, &red::sha(n));
        conflict(&mut sim, &red::sha(n));
    }
    assert_eq!(red::red_investigator(&sim).map(|(row, _)| row), Some(7));

    red::investigated(&mut sim, &red::redesign(), &red::sha(4));

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert_eq!(sim.task_state(2), queued(None));
    red::show(&mut sim, &red::sha(4), |shown| {
        shown.state = PrState::Closed;
    });
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// T-1 came to need the decision while it ran, so it names no option. T-2 ran with option A.
/// T-1 goes on, and starts again only for the option after the undo.
#[test]
fn a_running_row_that_names_no_option_goes_on_without_a_copy() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, without_area(1));
    sim.start(sim.current(1));
    sim.state.tasks.get_mut(&TaskId(1)).unwrap().needs = vec!["D-1".into()];
    add(&mut sim, needing(2, &["D-1"]));
    sim.start(sim.current(2));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(4, 2)]);
    assert!(decisions.contains(&waits_for(3, &[2])), "{decisions:?}");
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim.input(death(sim.current(1), Cause::InvalidResult));
    assert_eq!(sim.task_state(1), queued(None));
    finish(&mut sim, 2);
    finish(&mut sim, 3);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(task_of(&sim, 1).ran_with, [ruling_ref("D-1", 2)]);
}

/// §7.4 test 1. T-1 runs through both replacements. Its copy T-3 never started, so the
/// second one leaves it as it is.
#[test]
fn two_replacements_under_a_running_row_make_one_copy() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let first = next_default(&mut sim, 2, "B", &[]);
    assert_eq!(copies(&first), [(3, 1)]);

    let second = next_default(&mut sim, 3, "C", &[]);

    assert_eq!(created(&second), []);
    assert_eq!(copies(&second), []);
    assert_eq!(sim.task_state(1), TaskState::Running);
    finish(&mut sim, 1);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), TaskState::Running);
    assert_eq!(task_of(&sim, 3).ran_with, [ruling_ref("D-1", 3)]);
}

/// The copy T-3 ran with option B, so T-5 does the work for option C. T-9 waited for T-1.
#[test]
fn a_copy_that_ran_is_copied_again_and_an_edge_goes_to_the_newest() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    next_default(&mut sim, 2, "B", &[]);
    finish(&mut sim, 1);
    finish(&mut sim, 2);
    sim.start(sim.current(3));

    let second = next_default(&mut sim, 3, "C", &[]);

    assert_eq!(copies(&second), [(5, 3)]);
    assert!(second.contains(&waits_for(4, &[3])), "{second:?}");
    let waiting = TaskCreated {
        deps: vec![done(1)],
        ..without_area(9)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 9), [done(5)]);
}

/// T-1 of option A of D-1 ended as a duplicate of T-3, which D-9 made for T-2. T-3 ran with A, and
/// so did T-2. Their copies T-6 and T-5 ran with option B. Then D-9 left the option of T-3, so
/// nobody asks for the work of T-1 or T-3 any more. When A comes back, it copies T-5 alone.
#[test]
fn work_that_only_options_from_before_the_last_one_asked_for_is_not_copied() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, needing(2, &["D-1"]));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject: Some(DecisionSubject::Task { task_id: TaskId(2) }),
        raised_by: None,
        ..question("D-9")
    }));
    let options = [option_with_rows("A", &[row("s1")]), option("B", "easy")];
    sim.input(drafted("D-9", 1, &options));
    ends_as_a_duplicate(&mut sim, 1, 3);
    finish(&mut sim, 3);
    finish(&mut sim, 2);
    assert_eq!(
        copies(&next_default(&mut sim, 2, "B", &[])),
        [(5, 2), (6, 3)]
    );
    for n in [4, 5, 6] {
        finish(&mut sim, n);
    }
    assert_eq!(copies(&answer_b(&mut sim, "D-9")), []);

    let decisions = next_default(&mut sim, 3, "A", &[row("r1")]);

    assert_eq!(copies(&decisions), [(10, 5)]);
}

/// T-1 ran with D-1 and D-2. The first replacement gives its work to the copy, and the
/// second has nothing to add.
#[test]
fn a_row_of_two_old_options_is_copied_once() {
    let mut sim = Sim::ready();
    for id in ["D-1", "D-2"] {
        default_a(&mut sim, id, &[], &json!({}), &[]);
    }
    add(&mut sim, needing(1, &["D-1", "D-2"]));
    sim.start(sim.current(1));

    let first = answer_b(&mut sim, "D-1");
    let second = answer_b(&mut sim, "D-2");

    assert_eq!(copies(&first), [(3, 1)]);
    assert_eq!(copies(&second), []);
    assert_eq!(carried_out(&second).revert_tasks, [TaskId(4)]);
    finish(&mut sim, 1);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), queued(None));
    finish(&mut sim, 4);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

/// The run of T-`n` finds that T-`of` does the same work, and T-`n` ends.
fn ends_as_a_duplicate(sim: &mut Sim, n: u64, of: u64) {
    let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
    finish_with(sim, n, &json!({"outcome": "hold", "hold": hold}));
    let reason = DropReason::DuplicateOf {
        task_id: TaskId(of),
    };
    assert_eq!(sim.task_state(n), TaskState::Dropped { reason });
}

/// A person asked for T-9, and T-1 did the same for option A. The undo takes that back, and
/// option B does not make it. T-10 waited for T-9, and so for T-1.
#[test]
fn a_task_that_left_its_work_to_a_row_of_the_old_option_is_copied() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    add(&mut sim, needing(9, &[]));
    ends_as_a_duplicate(&mut sim, 9, 1);
    let waiting = TaskCreated {
        deps: vec![done(9)],
        ..without_area(10)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 10), [done(1)]);
    sim.start(sim.current(1));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(13, 9)]);
    let copy = TaskCreated {
        title: "task 9".into(),
        ..needing(13, &["D-1"])
    };
    assert_eq!(created(&decisions)[2], copy);
    assert_eq!(edges_of(&sim, 10), [done(12), done(13)]);
    finish(&mut sim, 1);
    assert_eq!(sim.task_state(13), queued(None));
    finish(&mut sim, 11);
    assert_eq!(sim.task_state(13), TaskState::Running);

    let of_t9 = TaskCreated {
        deps: vec![done(9)],
        ..without_area(14)
    };
    add(&mut sim, of_t9);
    assert_eq!(edges_of(&sim, 14), [done(13)]);
    let second = next_default(&mut sim, 3, "C", &[]);
    assert_eq!(copies(&second), [(16, 13)]);
}

/// T-9 left its work to T-1, and T-8 to T-9. The copy of T-9 has the work of both. That of
/// T-7 is with T-2, which no option made.
#[test]
fn a_duplicate_of_a_task_that_goes_on_is_not_copied() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    for n in [2, 7, 8, 9] {
        add(&mut sim, without_area(n));
    }
    for (n, of) in [(7, 2), (9, 1), (8, 9)] {
        ends_as_a_duplicate(&mut sim, n, of);
    }

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(11, 9)]);
    let waiting = TaskCreated {
        deps: vec![done(7), done(8)],
        ..without_area(12)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 12), [done(2), done(11)]);
}

/// The same as a fact, which no run could say of these two.
fn ended_as_a_duplicate(sim: &mut Sim, n: u64, of: u64) {
    let from = sim.task_state(n);
    let reason = DropReason::DuplicateOf {
        task_id: TaskId(of),
    };
    let to = TaskState::Dropped { reason };
    sim.input(changed(n, from, to, TransitionCause::Hold));
}

/// Two tasks each ended as the other. Neither has an original.
#[test]
fn duplicates_that_name_each_other_are_not_copied() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    for (n, of) in [(8, 9), (9, 8)] {
        add(&mut sim, without_area(n));
        ended_as_a_duplicate(&mut sim, n, of);
    }

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
}

/// T-9 left its work to T-1, and T-1 to T-2, which D-2 made. Nobody asks for T-1 once D-1
/// has another option.
#[test]
fn a_duplicate_is_copied_when_the_last_task_with_its_work_is_undone() {
    let mut sim = with_default(&[row("r1")], &[]);
    default_a(&mut sim, "D-2", &[row("s1")], &json!(null), &[]);
    add(&mut sim, without_area(9));
    sim.start(sim.current(1));
    ends_as_a_duplicate(&mut sim, 9, 1);
    sim.start(sim.current(2));
    ends_as_a_duplicate(&mut sim, 1, 2);

    let first = answer_b(&mut sim, "D-1");
    assert_eq!(copies(&first), []);

    let second = answer_b(&mut sim, "D-2");
    assert_eq!(copies(&second), [(12, 9)]);
}

/// S-`n` files its bug as T-`bug`, or goes to the one that a person names.
fn open_surgery(sim: &mut Sim, n: u64, bug: u64, same_as: Option<TaskId>) {
    let opened = EventBody::SurgeryOpened(SurgeryOpened {
        surgery_id: SurgeryId(n),
        reason: "nothing is launched".into(),
        tried: "core effect retry".into(),
        same_as,
        bug_task: TaskId(bug),
        repo: REPO.into(),
        crash_loop: None,
        other_crash_loops: vec![],
        mode: SurgeryMode::Commands,
        repair: None,
    });
    assert!(sim.state.admit(&opened).is_ok());
    sim.input(opened);
}

/// T-2 is the bug of S-1 and left its work to T-1, which is for option A. T-4 is its copy, so a
/// person can add S-2 to that.
#[test]
fn the_copy_of_a_bug_is_about_the_same_surgeries() {
    let mut sim = with_default(&[row("r1")], &[]);
    open_surgery(&mut sim, 1, 2, None);
    sim.start(sim.current(1));
    ends_as_a_duplicate(&mut sim, 2, 1);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(4, 2)]);
    open_surgery(&mut sim, 2, 4, Some(TaskId(4)));
    let surgeries = sim.state.surgeries_for(task_of(&sim, 4));
    let surgeries: Vec<SurgeryId> = surgeries.map(|it| it.surgery_id).collect();
    assert_eq!(surgeries, [SurgeryId(1), SurgeryId(2)]);
}

/// T-1 is ordinary work and ran with option A. T-2 is the bug of a surgery. When it left its
/// work to T-1, the prompts of the undo T-3 and of the copy T-4 have the ban of flow 8 §7.1.
#[test]
fn the_undo_and_the_copy_of_the_work_of_a_surgery_began_with_it() {
    for is_duplicate in [true, false] {
        let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
        open_surgery(&mut sim, 1, 2, None);
        if is_duplicate {
            ends_as_a_duplicate(&mut sim, 2, 1);
        }
        finish(&mut sim, 1);

        let decisions = answer_b(&mut sim, "D-1");

        assert_eq!(carried_out(&decisions).revert_tasks, [TaskId(3)]);
        assert_eq!(copies(&decisions), [(4, 1)]);
        let began = [1, 3, 4].map(|n| sim.state.began_with_a_surgery(task_of(&sim, n)));
        assert_eq!(began, [is_duplicate; 3]);
    }
}

/// T-9 ran with D-1 and left its work to T-2, which D-2 made. The undo of D-1 leaves that
/// work, and the undo of D-2 does not.
#[test]
fn a_duplicate_that_ran_with_an_old_option_is_copied_when_its_original_is_undone() {
    let mut sim = with_default(&[], &[]);
    default_a(&mut sim, "D-2", &[row("s1")], &json!(null), &[]);
    add(&mut sim, needing(9, &["D-1"]));
    sim.start(sim.current(1));
    ends_as_a_duplicate(&mut sim, 9, 1);
    assert_eq!(task_of(&sim, 9).ran_with, [ruling_ref("D-1", 1)]);

    let first = answer_b(&mut sim, "D-1");
    assert_eq!(copies(&first), []);

    let second = answer_b(&mut sim, "D-2");
    assert_eq!(copies(&second), [(12, 9)]);
}

/// T-1 ran with option A and T-2 goes on with its work, so the copy of T-1 also does what
/// T-9 left to T-2.
#[test]
fn work_that_went_on_in_another_row_is_copied_once() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    add(&mut sim, without_area(9));
    ended_as_a_duplicate(&mut sim, 9, 2);
    let waiting = TaskCreated {
        deps: vec![done(9)],
        ..without_area(10)
    };
    add(&mut sim, waiting);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(12, 1)]);
    assert_eq!(edges_of(&sim, 10), [done(12)]);
}

/// T-2 is a follow-up of T-1, and the copy of T-1 can end without one. So T-9, which left its
/// work to T-2, has its own copy.
#[test]
fn a_duplicate_of_a_follow_up_is_copied_beside_the_row_that_it_came_out_of() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    finish_with(&mut sim, 1, &one_follow_up());
    add(&mut sim, without_area(9));
    sim.start(sim.current(2));
    ends_as_a_duplicate(&mut sim, 9, 2);
    let waiting = TaskCreated {
        deps: vec![done(9)],
        ..without_area(10)
    };
    add(&mut sim, waiting);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(12, 1), (13, 9)]);
    assert_eq!(edges_of(&sim, 10), [done(12), done(13)]);
}

/// T-1 ran with option A. T-2 went on with its work and found it in T-9.
#[test]
fn only_the_last_row_with_the_work_is_copied() {
    for (needs, expected) in [(&[][..], vec![]), (&["D-1"], vec![(11, 9)])] {
        let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
        let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
        finish_with(&mut sim, 1, &asks);
        add(&mut sim, needing(9, needs));
        ended_as_a_duplicate(&mut sim, 2, 9);

        let decisions = answer_b(&mut sim, "D-1");

        assert_eq!(copies(&decisions), expected, "{needs:?}");
    }
}

/// A person dropped T-2, which went on with the work of T-1.
#[test]
fn work_that_a_person_gave_up_is_not_copied() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    sim.input(drop_task(2));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
}

/// Pull request 7 of T-1 was closed, and somebody opened it again. A person dropped T-1 before
/// its next run. If 7 had merged by then, the work is in the product, and the undo of A takes it
/// back.
#[test]
fn work_that_merged_is_copied_although_a_person_dropped_its_task() {
    for (is_merged, expected) in [(true, &[(3, 1)][..]), (false, &[])] {
        let mut sim = with_default(&[], &[]);
        add(&mut sim, needing(1, &["D-1"]));
        open_pr(&mut sim, 1, 7, HEAD);
        sim.input(red::stop(StopScope::Hard));
        show_closed(&mut sim, 7);
        if is_merged {
            show_open(&mut sim, 7);
            show_merged(&mut sim, 7);
        }
        sim.input(drop_task(1));
        let reason = DropReason::User;
        assert_eq!(sim.task_state(1), TaskState::Dropped { reason });

        let decisions = answer_b(&mut sim, "D-1");

        assert_eq!(copies(&decisions), expected, "{is_merged}");
    }
}

/// T-1 runs with option A again, because somebody closed its pull request 7, which is merged
/// after all. The rest of the work goes to another task, and a person drops that one. The undo
/// of A takes back what merged.
#[test]
fn the_part_that_merged_is_copied_when_a_person_dropped_the_rest() {
    let merged_part = || {
        let mut sim = with_default(&[], &[]);
        add(&mut sim, needing(1, &["D-1"]));
        open_pr(&mut sim, 1, 7, HEAD);
        show_closed(&mut sim, 7);
        show_open(&mut sim, 7);
        show_merged(&mut sim, 7);
        assert_eq!(sim.task_state(1), TaskState::Running);
        sim
    };

    let mut sim = merged_part();
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    assert_eq!(sim.task_state(1), finished_by(2));
    sim.input(drop_task(2));
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 1)]);

    let mut sim = merged_part();
    add(&mut sim, needing(2, &["D-1"]));
    add(
        &mut sim,
        TaskCreated {
            deps: vec![done(2)],
            ..without_area(3)
        },
    );
    ends_as_a_duplicate(&mut sim, 1, 3);
    sim.input(drop_task(3));
    assert_eq!(sim.state.alerts, []);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(5, 1), (6, 2)]);
}

/// Row T-1 of option A left its work to T-2, which a person had dropped, after pull request 7 of
/// T-1 merged. Option B replaces T-1, and nothing of T-2 was in the product.
#[test]
fn what_a_person_gave_up_is_not_copied_for_the_merge_of_a_row_of_the_option() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, needing(2, &["D-1"]));
    sim.input(red::stop(StopScope::Hard));
    sim.input(death(sim.current(2), Cause::HostLost));
    sim.input(drop_task(2));
    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));
    open_pr(&mut sim, 1, 7, HEAD);
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    ends_as_a_duplicate(&mut sim, 1, 2);

    assert_eq!(copies(&answer_b(&mut sim, "D-1")), []);
}

/// T-1 is for option A of D-1. T-2 ran with that of D-2 and D-3 and merged, and left the rest to
/// T-1. A person dropped the copy T-4 of T-2: its work was in the product. T-5 is to take it from
/// there, so T-4 is copied, and T-2 gets no second copy. A person drops T-5 and that copy T-6 as
/// well, so the work stays until T-7 undoes the option of D-3.
#[test]
fn what_merged_is_copied_again_after_a_person_dropped_the_copy() {
    let mut sim = with_default(&[row("r1")], &[]);
    default_a(&mut sim, "D-2", &[], &json!({}), &[]);
    default_a(&mut sim, "D-3", &[], &json!({}), &[]);
    add(&mut sim, needing(2, &["D-2", "D-3"]));
    open_pr(&mut sim, 2, 7, HEAD);
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    ends_as_a_duplicate(&mut sim, 2, 1);
    finish(&mut sim, 1);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 2)]);
    sim.input(drop_task(4));
    sim.input(red::stop(StopScope::Hard));

    assert_eq!(copies(&answer_b(&mut sim, "D-2")), [(6, 4)]);

    for n in [5, 6] {
        sim.input(drop_task(n));
        let reason = DropReason::User;
        assert_eq!(sim.task_state(n), TaskState::Dropped { reason });
    }
    assert_eq!(copies(&answer_b(&mut sim, "D-3")), [(8, 6)]);
}

/// Pull request `number` of T-`n` merges after somebody closed it and opened it again, so T-`n`
/// goes on.
fn merges_a_part(sim: &mut Sim, n: u64, number: u64) {
    open_pr(sim, n, number, HEAD);
    show_closed(sim, number);
    show_open(sim, number);
    show_merged(sim, number);
}

/// T-1 merged for option A and ended as a duplicate of T-2. A person dropped T-2, whose own merge
/// stays in the product. That one has the work of both.
#[test]
fn a_duplicate_of_a_dropped_task_whose_merge_stays_is_not_copied() {
    for has_merged in [false, true] {
        let mut sim = with_default(&[], &[]);
        add(&mut sim, needing(1, &["D-1"]));
        add(&mut sim, without_area(2));
        merges_a_part(&mut sim, 1, 7);
        if has_merged {
            merges_a_part(&mut sim, 2, 8);
        }
        ends_as_a_duplicate(&mut sim, 1, 2);
        sim.input(red::stop(StopScope::Hard));
        sim.input(death(sim.current(2), Cause::HostLost));
        sim.input(drop_task(2));

        let decisions = answer_b(&mut sim, "D-1");

        let again: &[(u64, u64)] = if has_merged { &[] } else { &[(4, 1)] };
        assert_eq!(copies(&decisions), again);
    }
}

/// T-1 merged for option A and ended as a duplicate of T-2. T-2 merged only a part, and left the
/// rest to T-3 after a question. A person dropped T-3, so nobody does what T-1 had done.
#[test]
fn a_duplicate_of_a_task_that_merged_only_a_part_is_copied() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, needing(1, &["D-1"]));
    add(&mut sim, without_area(2));
    merges_a_part(&mut sim, 1, 7);
    merges_a_part(&mut sim, 2, 8);
    ends_as_a_duplicate(&mut sim, 1, 2);
    sim.input(from_nobody("D-9"));
    assert_eq!(goes_on_with(&mut sim, 2, "D-9"), 3);
    sim.input(drop_task(3));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(5, 1)]);
}

/// T-1 merged a part for option A, and left the rest to T-2 after a question. A person dropped T-2,
/// and then T-3 ended as its duplicate. The undo takes the part of T-1 back, so T-3 is copied.
#[test]
fn a_duplicate_is_copied_when_what_merged_before_the_question_is_taken_back() {
    let mut sim = with_default(&[row("r1")], &[]);
    merges_a_part(&mut sim, 1, 7);
    sim.input(from_nobody("D-9"));
    assert_eq!(goes_on_with(&mut sim, 1, "D-9"), 2);
    sim.input(drop_task(2));
    add(&mut sim, without_area(3));
    ends_as_a_duplicate(&mut sim, 3, 2);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(5, 3)]);
}

/// T-1 merged a part for option A, and D-9 split its work between T-2 and T-3. T-2 ran with A too.
/// A person dropped T-3, so T-2 has the work, and its copy. When both are dropped, only the merge
/// of T-1 had any.
#[test]
fn a_part_that_merged_before_a_redesign_is_copied_only_when_each_task_of_it_was_dropped() {
    for is_each in [false, true] {
        let mut sim = with_default(&[], &[]);
        add(&mut sim, needing(1, &["D-1"]));
        merges_a_part(&mut sim, 1, 7);
        asks_for_a_redesign(&mut sim, "D-9", 1, 8);
        let parts = [row("r1"), entry_row("r2", &["r1"])];
        redesigned(&mut sim, "D-9", (1, 8), &parts, &[]);
        assert_eq!(sim.task_state(2), TaskState::Running);
        sim.input(drop_task(3));
        if is_each {
            sim.input(red::stop(StopScope::Hard));
            sim.input(death(sim.current(2), Cause::HostLost));
            sim.input(drop_task(2));
        }

        let decisions = answer_b(&mut sim, "D-1");

        let again = if is_each { (5, 1) } else { (5, 2) };
        assert_eq!(copies(&decisions), [again]);
    }
}

/// T-1 merged for option A of D-1 and ended as a duplicate of T-2, which was for option A of D-2.
/// T-9 waits for that work. A person dropped the copy of T-1, and then D-1 is replaced too.
#[test]
fn an_edge_goes_from_a_dropped_copy_to_the_newer_one() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, needing(1, &["D-1"]));
    default_a(&mut sim, "D-2", &[row("r1")], &json!({}), &[]);
    merges_a_part(&mut sim, 1, 7);
    ends_as_a_duplicate(&mut sim, 1, 2);
    let waits = TaskCreated {
        deps: vec![done(1)],
        ..without_area(9)
    };
    add(&mut sim, waits);
    assert_eq!(edges_of(&sim, 9), [done(2)]);
    sim.input(red::stop(StopScope::Hard));
    let first = answer_b(&mut sim, "D-2");
    let [(copy, 1)] = copies(&first)[..] else {
        panic!("{first:?}")
    };
    assert_eq!(edges_of(&sim, 9), [done(copy)]);
    sim.input(drop_task(copy));
    assert_eq!(edges_of(&sim, 9), [done(copy)]);

    let second = answer_b(&mut sim, "D-1");

    let [(newer, of)] = copies(&second)[..] else {
        panic!("{second:?}")
    };
    assert_eq!(of, copy);
    assert_eq!(edges_of(&sim, 9), [done(newer)]);
    let lost = |alert: &&Alert| alert.kind == AlertKind::DepDropped;
    assert_eq!(sim.state.alerts.iter().find(lost), None);
}

/// T-1 merged with option A of D-1 and D-2. T-2 took that back for D-1, and a person dropped the
/// copy T-3. So nothing is left to do again when the option of D-2 is replaced too.
#[test]
fn what_merged_and_was_taken_back_before_a_drop_is_not_copied() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    default_a(&mut sim, "D-2", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1", "D-2"]));
    open_pr(&mut sim, 1, 7, HEAD);
    show_merged(&mut sim, 7);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(3, 1)]);
    sim.input(drop_task(3));
    finish(&mut sim, 2);

    assert_eq!(copies(&answer_b(&mut sim, "D-2")), []);
}

/// T-1 went on as T-2 for option A of D-1, and pull request 7 of T-1 merged after that. A person
/// dropped the copy T-4 of T-2, which was made for option A too. So T-1 is copied, and not T-4.
#[test]
fn what_merged_is_copied_again_from_a_row_that_no_replaced_option_made() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    default_a(&mut sim, "D-2", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    open_pr(&mut sim, 1, 7, HEAD);
    show_closed(&mut sim, 7);
    assert_eq!(goes_on_with(&mut sim, 1, "D-2"), 2);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    finish(&mut sim, 2);
    assert_eq!(copies(&answer_b(&mut sim, "D-2")), [(4, 2)]);
    sim.input(red::stop(StopScope::Hard));
    sim.input(drop_task(4));

    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(6, 1)]);

    assert_eq!(sim.task_state(6), queued(None));
}

/// D-1 and D-2 have the default A. T-2 is for that of D-2 and needs D-1 too, and T-3 left its
/// work to T-2. D-5 redesigned T-2, and T-4 has the work. Then option B replaces A of D-1, and
/// the core drops T-4. Nobody gave up what T-3 asked for, and B of D-2 does not make it.
#[test]
fn work_is_copied_when_the_core_dropped_the_task_that_had_it() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        raised_by: None,
        ..question("D-2")
    }));
    let options = [
        option_with_rows("A", &[row("r1")]),
        option_with_rows("B", &[row("s1")]),
    ];
    sim.input(drafted("D-2", 1, &options));
    assert_eq!(task_of(&sim, 2).needs, ["D-2".into(), "D-1".into()]);
    add(&mut sim, without_area(3));
    ends_as_a_duplicate(&mut sim, 3, 2);
    asks_for_a_redesign(&mut sim, "D-5", 2, 7);
    redesigned(&mut sim, "D-5", (2, 7), &[row("t1")], &[]);
    sim.start(sim.current(4));
    answer_b(&mut sim, "D-1");
    assert_eq!(task_of(&sim, 7).copy_of, Some(TaskId(4)));
    sim.input(death(sim.current(4), Cause::HostLost));
    assert_eq!(sim.task_state(4), replaced("D-1"));

    let decisions = answer_b(&mut sim, "D-2");

    assert_eq!(copies(&decisions), [(10, 3)]);
}

/// T-1 went on as T-2, and that one as T-3, which did the work. Option B of D-2 took it back,
/// and a person dropped the copy T-5. So nobody wants the work of T-1 any more.
#[test]
fn work_that_a_person_gave_up_is_not_copied_for_a_task_that_did_it_before() {
    let mut sim = with_default(&[], &[]);
    for id in ["D-2", "D-3"] {
        default_a(&mut sim, id, &[], &json!({}), &[]);
    }
    add(&mut sim, needing(1, &["D-1"]));
    assert_eq!(goes_on_with(&mut sim, 1, "D-2"), 2);
    assert_eq!(goes_on_with(&mut sim, 2, "D-3"), 3);
    finish(&mut sim, 3);
    assert_eq!(copies(&answer_b(&mut sim, "D-2")), [(5, 2)]);
    sim.input(drop_task(5));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
}

/// T-4 is the copy of T-2, with which T-1 went on after a question. It ran with the second
/// option, which the third one replaces.
#[test]
fn the_copy_of_a_task_that_went_on_after_a_question_is_copied_again() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, without_area(1));
    assert_eq!(goes_on_with(&mut sim, 1, "D-1"), 2);
    finish(&mut sim, 2);
    assert_eq!(copies(&next_default(&mut sim, 2, "O2", &[])), [(4, 2)]);
    finish(&mut sim, 3);
    finish(&mut sim, 4);

    let decisions = next_default(&mut sim, 3, "O3", &[]);

    assert_eq!(copies(&decisions), [(6, 4)]);
}

/// T-2 left its work to T-1. D-9 redesigned T-1, and T-4 of that found its work in T-3, which
/// follows no option. So the undo of option A leaves that work.
#[test]
fn work_that_stands_with_another_task_is_not_copied() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, needing(1, &["D-1"]));
    add(&mut sim, without_area(2));
    ends_as_a_duplicate(&mut sim, 2, 1);
    add(&mut sim, without_area(3));
    asks_for_a_redesign(&mut sim, "D-9", 1, 7);
    redesigned(&mut sim, "D-9", (1, 7), &[row("r1")], &[]);
    ends_as_a_duplicate(&mut sim, 4, 3);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
}

// ---------- who waits ----------

fn one_follow_up() -> Value {
    json!({"outcome": "finish", "follow_ups": [{"name": "next", "text": "Go on.",
        "footprint": {"files": [], "area": ""}, "deps": [], "required_tags": []}]})
}

/// §7.4 test 4. T-1 ran with option A, T-2 came out of it, and T-3 out of T-2. The copy T-6
/// makes such rows again if it still needs them.
#[test]
fn an_edge_to_a_later_part_of_the_work_goes_to_the_copy_of_the_first_row() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    finish_with(&mut sim, 1, &one_follow_up());
    finish_with(&mut sim, 2, &one_follow_up());
    let waiting = TaskCreated {
        deps: vec![done(3)],
        ..without_area(4)
    };
    add(&mut sim, waiting);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(6, 1)]);
    let moved = EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(4),
        dep: TaskId(3),
        to: vec![TaskId(6)],
        cause: DepCause::RulingReplaced,
    });
    assert!(decisions.contains(&moved), "{decisions:?}");
    assert_eq!(edges_of(&sim, 4), [done(6)]);
}

/// The core makes no row that came out of itself. The search for the first one ends all the
/// same.
#[test]
fn a_row_that_names_itself_as_its_source_has_no_copy() {
    let mut sim = with_default(&[row("r1")], &[]);
    let of_itself = TaskCreated {
        rulings: vec![ruling_ref("D-1", 1)],
        source: TaskSource::FollowUp { parent: TaskId(5) },
        deps: vec![done(1)],
        ..without_area(5)
    };
    add(&mut sim, of_itself);
    let waiting = TaskCreated {
        deps: vec![done(5)],
        ..without_area(6)
    };
    add(&mut sim, waiting);
    let of_its_question = TaskCreated {
        rulings: vec![ruling_ref("D-1", 1)],
        source: TaskSource::NeedsDecision { parent: TaskId(7) },
        ..without_area(7)
    };
    add(&mut sim, of_its_question);
    assert_eq!(sim.task_state(7), TaskState::Running);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
    assert_eq!(sim.task_state(5), replaced("D-1"));
    assert_eq!(edges_of(&sim, 6), [done(5)]);
}

/// The same for a row that went on once a question was answered.
#[test]
fn an_edge_to_a_row_that_took_the_work_over_goes_to_the_copy() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[row("b1")]);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    let waiting = TaskCreated {
        deps: vec![done(1)],
        ..without_area(9)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 9), [done(2)]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(12, 1)]);
    assert_eq!(edges_of(&sim, 9), [done(12)]);
}

/// T-2 left its work to T-1 of option A, and T-3 went on with that after a question. The edge of
/// T-9 followed the work to T-3. The copy T-12 of T-2 has it now, beside the row of option B.
#[test]
fn an_edge_goes_to_the_copy_of_a_row_that_left_its_work_two_steps_before() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    add(&mut sim, without_area(2));
    ends_as_a_duplicate(&mut sim, 2, 1);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    let waiting = TaskCreated {
        deps: vec![done(2)],
        ..without_area(9)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 9), [done(3)]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(12, 2)]);
    assert_eq!(edges_of(&sim, 9), [done(11), done(12)]);
}

/// T-2 left its work to T-1 of option A, and D-5 redesigned T-1. There option B replaced the first
/// one, so T-5 has the work and the edge of T-9. The copy T-11 of T-2 has it after that.
#[test]
fn an_edge_goes_to_the_copy_of_a_row_whose_work_went_to_another_option_of_a_redesign() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, without_area(2));
    ends_as_a_duplicate(&mut sim, 2, 1);
    asks_for_a_redesign(&mut sim, "D-5", 1, 7);
    redesigned(&mut sim, "D-5", (1, 7), &[row("s1")], &[row("t1")]);
    answer_b(&mut sim, "D-5");
    let waiting = TaskCreated {
        deps: vec![done(2)],
        ..without_area(9)
    };
    add(&mut sim, waiting);
    assert_eq!(edges_of(&sim, 9), [done(5)]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(11, 2)]);
    assert_eq!(edges_of(&sim, 9), [done(11)]);
}

/// T-2 left its work to T-1, and T-3, T-4 and T-5 have that after a redesign. T-3 and T-4 are
/// duplicates of each other, which a log from before F4-J70 can hold. The walk from T-2 comes to
/// T-3 twice, and still ends at T-5.
#[test]
fn a_circle_of_duplicates_does_not_hide_who_has_the_work_of_a_replaced_option() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, without_area(2));
    ends_as_a_duplicate(&mut sim, 2, 1);
    asks_for_a_redesign(&mut sim, "D-5", 1, 7);
    let rows = [row("s1"), row("s2"), row("s3")];
    redesigned(&mut sim, "D-5", (1, 7), &rows, &[]);
    ends_as_a_duplicate(&mut sim, 3, 4);
    sim.start(sim.current(4));
    let reason = DropReason::DuplicateOf { task_id: TaskId(3) };
    let (from, to) = (TaskState::Running, TaskState::Dropped { reason });
    sim.input(changed(4, from, to, TransitionCause::Duplicate));
    let waiting = TaskCreated {
        deps: vec![done(5)],
        ..without_area(9)
    };
    add(&mut sim, waiting);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(11, 2)]);
    assert_eq!(edges_of(&sim, 9), [done(11)]);
}

fn defer(id: &str, until: u64) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: id.into(),
        until: TaskId(until),
        by: Person::Driver,
    })
}

/// `id` is open, with a draft that no judge has seen.
fn open_question(sim: &mut Sim, id: &str) {
    sim.input(from_nobody(id));
    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted(id, 1, &options));
}

/// §7.4 test 5.
#[test]
fn a_hold_on_a_row_that_ran_goes_on_with_its_copy() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[row("b1"), row("b2")]);
    open_question(&mut sim, "D-2");
    sim.input(defer("D-2", 1));

    answer_b(&mut sim, "D-1");

    let on_the_copy = DecisionState::Held { until: TaskId(5) };
    assert_eq!(sim.state.decisions[&"D-2".into()].state, on_the_copy);
}

/// T-9 undoes option A. T-8 came before that and T-20 comes after it, and both need D-1.
/// T-21 does not.
#[test]
fn what_needs_the_decision_waits_for_the_undo_whenever_it_comes() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, without_area(6));
    let early = TaskCreated {
        deps: vec![done(6)],
        ..needing(8, &["D-1"])
    };
    add(&mut sim, early);
    sim.start(sim.current(1));
    answer_b(&mut sim, "D-1");
    finish(&mut sim, 6);

    let decisions = add(&mut sim, needing(20, &["D-1"]));
    add(&mut sim, without_area(21));

    assert!(decisions.contains(&waits_for(20, &[9])), "{decisions:?}");
    let states = |sim: &Sim| [8, 20, 21].map(|n| sim.task_state(n));
    let runs = TaskState::Running;
    assert_eq!(states(&sim), [queued(None), queued(None), runs.clone()]);
    assert_eq!(edges_of(&sim, 20), []);
    assert_eq!(
        why_not(&sim, &remove_dep(20, 9)),
        "T-20 waits for T-9, and no command removes that. T-9 undoes option \"A\" of D-1, which \
         another option replaced. `core task drop T-9 --reason <text>` gives that up"
    );

    sim.input(drop_task(9));

    assert_eq!(states(&sim), [runs.clone(), runs.clone(), runs]);
    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-9 had to undo option \"A\" of D-1, which another option replaced. It was dropped, so \
             no task does that now, and the tasks of the option that applies now do not wait for \
             it. If it still matters, add a task for it: {ADD_A_TASK}"
        )
    );
}

/// The undo T-2 asks D-9 and goes on in T-4. The option is not undone before that ends.
#[test]
fn the_wait_goes_on_with_a_task_that_took_the_undo_over() {
    let mut sim = with_default(&[row("r1")], &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    add(&mut sim, needing(3, &["D-1"]));
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});

    let decisions = finish_with(&mut sim, 2, &asks);

    let finished_by = Some(TaskId(4));
    assert_eq!(sim.task_state(2), TaskState::Done { finished_by });
    assert!(decisions.contains(&waits_for(3, &[4])), "{decisions:?}");
    let asked = sim.state.decisions.keys().next_back().unwrap().0.clone();

    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted(&asked, 1, &options));
    let refused = why_not(&sim, &defer(&asked, 3));
    assert!(
        refused.starts_with(&format!("T-3 waits for {asked} itself")),
        "{refused}"
    );
    let reader = Reader {
        person: Person::Driver,
        defaults_apply: false,
        time: |at| at.0.to_string(),
    };
    let page = sim.state.decision_page(&asked.as_str().into(), reader);
    let page = format!("{:?}", page.unwrap());
    let held_up = "1 task waits for the answer, and 1 more waits for it:";
    assert!(page.contains(held_up), "{page}");

    sim.input(answered(&asked, 1, "B", Person::User));
    finish(&mut sim, 4);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

/// T-3 undoes option A after T-2. T-2 asked a question that turned out to be D-1, and T-4
/// goes on with its part. T-4 and T-3 would wait for each other.
#[test]
fn a_task_that_the_undo_waits_for_does_not_wait_for_the_undo() {
    let plan = json!({"rows": [row("u1"), entry_row("u2", &["u1"])]});
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[row("r1")], &plan, &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 2, &asks);
    assert_eq!(edges_of(&sim, 3), [done(4)]);
    let asked = task_of(&sim, 4).needs[0].clone();
    assert_eq!(sim.task_state(4), queued(None));

    let by = "D-1".into();
    sim.input(closed(&asked.0, ClosedAs::Superseded { by }));

    assert_eq!(task_of(&sim, 4).needs, ["D-1".into()]);
    assert_eq!(sim.task_state(4), TaskState::Running);
    finish(&mut sim, 4);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

// ---------- what is stored ----------

/// The names in a stored event are for ever.
#[test]
fn the_undo_and_the_copies_are_stored_as_the_flows_name_them() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);

    let decisions = answer_b(&mut sim, "D-1");

    let undo = serde_json::to_value(&created(&decisions)[0].source).unwrap();
    let source = json!({"kind": "revert", "decision_id": "D-1", "ruling_no": 1});
    assert_eq!(undo, source);
    let carried = EventBody::DecisionCarried(carried_out(&decisions));
    let stored = serde_json::to_value(&carried).unwrap();
    assert_eq!(
        stored,
        json!({"type": "decision.carried", "version": 2, "payload": {
            "decision_id": "D-1", "ruling_no": 2, "option_id": "B",
            "carried_by": {"kind": "work-only"}, "revert_tasks": ["T-2"],
            "copies": [{"task_id": "T-3", "copy_of": "T-1",
                "state": serde_json::to_value(queued(None)).unwrap()}],
        }})
    );
    assert_eq!(
        serde_json::from_value::<EventBody>(stored).unwrap(),
        carried
    );
}
