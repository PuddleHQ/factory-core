//! F4-J107: a row that ended as a duplicate has ended, so an alert says it when nobody does its
//! work any more.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::goals::{add_goal, goal_withdrawn};
use common::red::*;
use common::replaced::{
    self, answer_b, copies, default_a, ends_as_a_duplicate, finish, goes_on_with, needing, row,
    show_closed, show_merged, show_open, with_default,
};
use common::*;
use fc_domain::decision::Person;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

const WAY_OUT: &str = "If it still matters, add it again: `core task add --repo <repo> --title \
                       <title> --maintenance --priority <priority> --footprint-area <area> \
                       --text-file <file>`";

/// T-1 to T-`n` run, on a host with 8 slots.
fn running(n: u64) -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut host = registration("h1", 64, &[]);
    host.runtimes = vec![runtime(true, 8)];
    sim.input(EventBody::HostRegistered(host));
    for n in 1..=n {
        sim.start_row(without_area(n));
    }
    sim
}

fn put(sim: &mut Sim, n: u64, to: TaskState) {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold));
}

/// The worker of T-`n` finds that T-`of` does the same.
fn is_a_duplicate(sim: &mut Sim, n: u64, of: u64) {
    let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
    let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
    sim.input(result(sim.current(n), payload, None));
    let task_id = TaskId(of);
    let reason = DropReason::DuplicateOf { task_id };
    assert_eq!(sim.task_state(n), TaskState::Dropped { reason });
}

/// T-`n` waits for the end of T-1.
fn waits(n: u64) -> TaskCreated {
    TaskCreated {
        deps: vec![Edge::done(TaskId(1))],
        ..without_area(n)
    }
}

fn add(sim: &mut Sim, row: TaskCreated) {
    sim.input(EventBody::TaskCreated(row));
}

fn drop_it(sim: &mut Sim, n: u64) {
    let asked = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "not now".into(),
    });
    assert_eq!(sim.state.admit(&asked), Ok(()));
    sim.input(asked);
}

/// What the alerts say, with the task of each.
fn told(sim: &Sim) -> Vec<(Subject, &str)> {
    let alerts = sim.state.alerts.iter();
    let of_kind = alerts.filter(|alert| alert.kind == AlertKind::DuplicatesDropped);
    of_kind
        .map(|alert| (alert.subject.clone(), alert.detail.as_str()))
        .collect()
}

/// The tasks of the alerts that were raised at any time, also of one that ended in the same pass.
fn ever_told(sim: &Sim) -> Vec<Subject> {
    let raised = sim.log.iter().filter_map(|event| {
        let EventBody::AlertRaised(alert) = &event.body else {
            return None;
        };
        (alert.kind == AlertKind::DuplicatesDropped).then(|| alert.subject.clone())
    });
    raised.collect()
}

fn on(n: u64) -> Subject {
    Subject::Task { task_id: TaskId(n) }
}

/// T-3 ends as a duplicate of T-4, and T-2 as one of T-3. T-5 is another task.
#[test]
fn the_drop_of_a_task_names_the_rows_that_ended_as_its_duplicate() {
    let mut sim = running(3);
    add(&mut sim, waits(4));
    add(&mut sim, waits(5));
    is_a_duplicate(&mut sim, 3, 4);
    is_a_duplicate(&mut sim, 2, 3);

    drop_it(&mut sim, 5);
    assert_eq!(told(&sim), []);
    drop_it(&mut sim, 4);

    let lost = format!(
        "T-4 was dropped, and no task does the work of these any more, which ended as \
                duplicates: T-2 (\"task 2\"), T-3 (\"task 3\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(4), lost.as_str())]);
    // The way out makes a new task, and what is told stays. Its own drop is no news of the others.
    let again = EventBody::TaskCreated(waits(6));
    assert_eq!(sim.state.admit(&again), Ok(()));
    sim.input(again);
    assert_eq!(told(&sim), [(on(4), lost.as_str())]);
    drop_it(&mut sim, 6);
    assert_eq!(told(&sim), [(on(4), lost.as_str())]);
    sim.assert_replays();
}

#[test]
fn a_row_that_ends_as_a_duplicate_of_a_dropped_task_is_named() {
    let mut sim = running(2);
    add(&mut sim, waits(3));
    drop_it(&mut sim, 3);

    is_a_duplicate(&mut sim, 2, 3);

    let lost = format!(
        "T-2 ended as a duplicate of T-3, whose work was dropped, and no task does the work of \
                these any more: T-2 (\"task 2\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(2), lost.as_str())]);
    sim.assert_replays();
}

/// T-3 ends as a duplicate of T-2, which still runs, and T-2 as one of the dropped T-4.
#[test]
fn the_middle_of_a_chain_takes_the_rows_behind_it_along() {
    for of_a_withdrawn_goal in [false, true] {
        let mut sim = running(1);
        add_goal(&mut sim, 1);
        sim.start_row(TaskCreated {
            goal: of_a_withdrawn_goal.then_some(GoalId(1)),
            ..without_area(2)
        });
        sim.start_row(without_area(3));
        add(&mut sim, waits(4));
        drop_it(&mut sim, 4);
        is_a_duplicate(&mut sim, 3, 2);
        sim.input(goal_withdrawn(1));
        assert_eq!(told(&sim), []);

        is_a_duplicate(&mut sim, 2, 4);

        let rows = if of_a_withdrawn_goal {
            "T-3 (\"task 3\")"
        } else {
            "T-2 (\"task 2\"), T-3 (\"task 3\")"
        };
        let lost = format!(
            "T-2 ended as a duplicate of T-4, whose work was dropped, and no task does the work of \
             these any more: {rows}. {WAY_OUT}"
        );
        assert_eq!(told(&sim), [(on(2), lost.as_str())]);
        sim.assert_replays();
    }
}

/// T-2 is of GL-1, which is open, and T-3 of no goal.
#[test]
fn a_duplicate_of_an_open_goal_can_be_added_to_it_again() {
    let mut sim = running(1);
    add_goal(&mut sim, 1);
    let of_goal = |n: u64| TaskCreated {
        goal: Some(GoalId(1)),
        ..without_area(n)
    };
    sim.start_row(of_goal(2));
    sim.start_row(without_area(3));
    add(&mut sim, waits(4));
    is_a_duplicate(&mut sim, 2, 4);
    is_a_duplicate(&mut sim, 3, 4);

    drop_it(&mut sim, 4);

    let lost = format!(
        "T-4 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-2 (\"task 2\" of GL-1), T-3 (\"task 3\"). {WAY_OUT}. For one of a goal, `--goal <goal>` \
         takes the place of `--maintenance`"
    );
    assert_eq!(told(&sim), [(on(4), lost.as_str())]);
    assert_eq!(sim.state.admit(&EventBody::TaskCreated(of_goal(5))), Ok(()));
}

#[test]
fn a_duplicate_of_a_task_that_is_done_is_not_named() {
    let mut sim = running(3);
    add(&mut sim, waits(4));
    is_a_duplicate(&mut sim, 2, 1);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(sim.current(1), finish, None));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });

    is_a_duplicate(&mut sim, 3, 1);
    sim.start(sim.current(4));
    is_a_duplicate(&mut sim, 4, 3);

    assert_eq!(ever_told(&sim), []);
}

/// T-4 and T-3 are of the goal, and T-2 is not. T-5 of the goal still runs at the withdrawal.
#[test]
fn a_withdrawal_names_the_duplicates_that_are_not_of_the_goal() {
    let mut sim = running(2);
    add_goal(&mut sim, 1);
    let of_goal = |row: TaskCreated| TaskCreated {
        goal: Some(GoalId(1)),
        ..row
    };
    sim.start_row(of_goal(without_area(3)));
    add(&mut sim, of_goal(waits(4)));
    sim.start_row(of_goal(without_area(5)));
    is_a_duplicate(&mut sim, 2, 4);
    is_a_duplicate(&mut sim, 3, 4);

    sim.input(goal_withdrawn(1));
    is_a_duplicate(&mut sim, 5, 4);

    let lost = format!(
        "T-4 was dropped, and no task does the work of these any more, which ended as \
                duplicates: T-2 (\"task 2\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(4), lost.as_str())]);
}

/// T-2 ends as a duplicate of T-3, whose work goes on in T-4.
#[test]
fn a_duplicate_is_named_when_the_last_task_with_its_work_is_dropped() {
    let mut sim = running(3);
    add(&mut sim, waits(4));
    is_a_duplicate(&mut sim, 2, 3);
    let finished_by = Some(TaskId(4));
    put(&mut sim, 3, TaskState::Done { finished_by });
    assert_eq!(told(&sim), []);

    drop_it(&mut sim, 4);

    let [(subject, lost)] = &told(&sim)[..] else {
        panic!("one alert");
    };
    assert_eq!(*subject, on(4));
    assert!(lost.contains("duplicates: T-2 (\"task 2\")."), "{lost}");
}

/// T-2 ended as a duplicate of T-1, whose pull request 7 somebody closed, so T-1 waits for its next
/// run.
fn with_a_closed_pull_request() -> Sim {
    let mut sim = running(3);
    is_a_duplicate(&mut sim, 2, 1);
    sim.input(finish_with_branch(sim.current(1), HEAD));
    sim.input(pr_opened(7, HEAD));
    show(&mut sim, HEAD, |_| {});
    sim.input(EventBody::HostHeartbeat(HostHeartbeat {
        host_id: "h1".into(),
        load: HostLoad::default(),
        runtimes: vec![runtime(true, 0)],
    }));
    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    sim
}

fn merges(sim: &mut Sim) {
    show(sim, HEAD, |shown| {
        shown.state = PrState::Merged;
        shown.merge_commit_sha = Some("c".repeat(40));
    });
}

const T1_DROPPED: &str = "T-1 was dropped, and no task does the work of these any more, which \
                          ended as duplicates: T-2 (\"task 2\"). ";

/// A pull request that is closed has no work that counts, and one that is open can still be closed.
/// Somebody can open it again and merge it, and then the work is there.
#[test]
fn only_a_merge_has_the_work_of_a_dropped_task() {
    let mut sim = with_a_closed_pull_request();

    drop_it(&mut sim, 1);
    is_a_duplicate(&mut sim, 3, 1);

    let of_t2 = format!("{T1_DROPPED}{WAY_OUT}");
    let of_t3 = format!(
        "T-3 ended as a duplicate of T-1, whose work was dropped, and no task does the work of \
         these any more: T-3 (\"task 3\"). {WAY_OUT}"
    );
    let both = [(on(1), of_t2.as_str()), (on(3), of_t3.as_str())];
    assert_eq!(told(&sim), both);
    show(&mut sim, HEAD, |_| {});
    assert_eq!(told(&sim), both);
    merges(&mut sim);
    assert_eq!(told(&sim), []);
    sim.assert_replays();
}

/// The core asks for the close of pull request 7 with the drop, and GitHub answers with the merge.
/// Another report on T-1 stays.
#[test]
fn the_alert_ends_when_github_merged_before_the_close() {
    let mut sim = running(3);
    is_a_duplicate(&mut sim, 2, 1);
    sim.input(finish_with_branch(sim.current(1), HEAD));
    sim.input(pr_opened(7, HEAD));
    show(&mut sim, HEAD, |shown| shown.checks[0].conclusion = STOPPED);
    sim.input(unstick(1, "try again"));
    sim.start(sim.current(1));
    sim.input(death(sim.current(1), Cause::Network));
    drop_it(&mut sim, 1);
    let of_t2 = format!("{T1_DROPPED}{WAY_OUT}");
    assert_eq!(told(&sim), [(on(1), of_t2.as_str())]);
    let other = Alert {
        kind: AlertKind::Handovers,
        subject: on(1),
        detail: "10 runs of J-1 handed over".into(),
    };
    sim.input(EventBody::AlertRaised(other.clone()));

    sim.input(EventBody::PrClosed(PrClosed {
        close: PrClose {
            task_id: TaskId(1),
            repo: REPO.into(),
            number: 7,
            head_sha: HEAD.into(),
            reason: CloseReason::Dropped,
        },
        merge_commit_sha: Some("c".repeat(40)),
    }));

    assert_eq!(told(&sim), []);
    assert!(sim.state.alerts.contains(&other));
    is_a_duplicate(&mut sim, 3, 1);
    assert_eq!(ever_told(&sim), [on(1)]);
}

#[test]
fn a_merge_that_is_known_at_the_drop_leaves_nothing_to_tell() {
    let mut sim = with_a_closed_pull_request();
    merges(&mut sim);
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));

    drop_it(&mut sim, 1);

    assert_eq!(ever_told(&sim), []);
}

/// T-1 merged a part of its work and left the rest to T-4. The merge does not have what T-4 had.
#[test]
fn a_merge_of_a_task_that_left_a_rest_does_not_have_the_rest() {
    let mut sim = with_a_closed_pull_request();
    add(&mut sim, waits(4));
    let finished_by = Some(TaskId(4));
    put(&mut sim, 1, TaskState::Done { finished_by });
    merges(&mut sim);

    drop_it(&mut sim, 4);
    is_a_duplicate(&mut sim, 3, 1);

    let of_t2 = format!(
        "T-4 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-2 (\"task 2\"). {WAY_OUT}"
    );
    let of_t3 = format!(
        "T-3 ended as a duplicate of T-1, whose work was dropped, and no task does the work of \
         these any more: T-3 (\"task 3\"). {WAY_OUT}"
    );
    assert_eq!(
        told(&sim),
        [(on(4), of_t2.as_str()), (on(3), of_t3.as_str())]
    );
}

/// T-1 ran with option A of D-1, and B replaces that one.
fn option_of_t1_is_replaced(sim: &mut Sim) -> Vec<EventBody> {
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        raised_by: None,
        ..question("D-1")
    }));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    sim.input(defaulted("D-1", 1, "A"));
    let task = sim.state.tasks.get_mut(&TaskId(1)).unwrap();
    let option_a = RulingRef {
        decision_id: "D-1".into(),
        ruling_no: 1,
    };
    task.rulings.push(option_a.clone());
    task.ran_with.push(option_a);
    sim.input(answered("D-1", 1, "B", Person::User))
}

fn for_the_option() -> TaskState {
    let decision_id = "D-1".into();
    let reason = DropReason::RulingReplaced { decision_id };
    TaskState::Dropped { reason }
}

/// T-1 merged for option A, whose undo T-4 takes that back. T-5 is the copy of T-2.
#[test]
fn the_copy_of_a_duplicate_has_its_work() {
    let mut sim = with_a_closed_pull_request();
    merges(&mut sim);

    let decisions = option_of_t1_is_replaced(&mut sim);

    assert_eq!(sim.task_state(1), for_the_option());
    assert_eq!(copies(&decisions), [(5, 2)]);
    assert_eq!(ever_told(&sim), []);
}

/// A person drops T-1, and somebody merges pull request 7 when option B has replaced that of
/// T-1. The undo T-4 is to take the work back. Then a person drops T-4, and the work stays.
#[test]
fn a_merge_for_a_replaced_option_has_the_work_only_when_nobody_undoes_it() {
    let mut sim = with_a_closed_pull_request();
    drop_it(&mut sim, 1);
    let of_t2 = format!("{T1_DROPPED}{WAY_OUT}");
    assert_eq!(told(&sim), [(on(1), of_t2.as_str())]);
    assert_eq!(copies(&option_of_t1_is_replaced(&mut sim)), []);

    merges(&mut sim);

    assert!(matches!(sim.task_state(4), TaskState::Queued { .. }));
    assert_eq!(told(&sim), [(on(1), of_t2.as_str())]);

    drop_it(&mut sim, 4);

    assert_eq!(told(&sim), []);
}

/// T-1 ran with option A of D-1 and D-2, and T-2 ended as its duplicate. Pull request 7 of T-1
/// merged when the undo T-3 of D-1 had started, so T-3 leaves that work there. The undo of D-2
/// finds it, when there is one. Only then the drop of the copy T-4 loses the work.
#[test]
fn work_that_merged_too_late_for_one_undo_is_lost_when_another_one_takes_it() {
    for is_undone in [false, true] {
        let mut sim = Sim::ready();
        default_a(&mut sim, "D-1", &[], &json!({}), &[]);
        default_a(&mut sim, "D-2", &[], &json!({}), &[]);
        replaced::add(&mut sim, needing(1, &["D-1", "D-2"]));
        replaced::add(&mut sim, without_area(2));
        ends_as_a_duplicate(&mut sim, 2, 1);
        open_pr(&mut sim, 1, 7, HEAD);
        assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 1)]);
        show_closed(&mut sim, 7);
        assert_eq!(sim.task_state(3), TaskState::Running);
        show_open(&mut sim, 7);
        show_merged(&mut sim, 7);
        if is_undone {
            assert_eq!(copies(&answer_b(&mut sim, "D-2")), []);
        }

        drop_it(&mut sim, 4);

        let lost: &[Subject] = if is_undone { &[on(4)] } else { &[] };
        assert_eq!(ever_told(&sim), lost);
    }
}

/// T-1 is for option A of D-1. T-2 ended as its duplicate, and T-3 as one of T-2. Option B
/// replaces A, T-4 undoes it, and the copy T-5 of T-2 has the work of both. Whoever drops T-5, or
/// the task that goes on with it after a question, knows what T-2 was for.
#[test]
fn the_drop_of_a_copy_names_the_rows_behind_its_original() {
    let ways = [(&[][..], false), (&[row("b1")], false), (&[], true)];
    for (b, asks) in ways {
        let mut sim = with_default(&[row("r1")], b);
        sim.start(sim.current(1));
        for n in [2, 3] {
            add(&mut sim, needing(n, &["D-1"]));
            ends_as_a_duplicate(&mut sim, n, n - 1);
        }
        let finish = worker_payload(&json!({"outcome": "finish"}));
        sim.input(result(sim.current(1), finish, None));
        let decisions = answer_b(&mut sim, "D-1");
        let [(mut copy, 2)] = copies(&decisions)[..] else {
            panic!("one copy of T-2: {decisions:?}");
        };
        if asks {
            let finish = worker_payload(&json!({"outcome": "finish"}));
            sim.start(sim.current(4));
            sim.input(result(sim.current(4), finish, None));
            let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
            sim.start(sim.current(copy));
            sim.input(result(sim.current(copy), worker_payload(&asks), None));
            copy = 6;
            let source = &sim.state.tasks[&TaskId(copy)].source;
            assert_eq!(source, &TaskSource::NeedsDecision { parent: TaskId(5) });
        }
        assert_eq!(told(&sim), []);

        drop_it(&mut sim, copy);

        let of_t3 = format!(
            "T-{copy} was dropped, and no task does the work of these any more, which ended as \
             duplicates: T-3 (\"task 3\"). {WAY_OUT}"
        );
        assert_eq!(told(&sim), [(on(copy), of_t3.as_str())]);
    }
}

/// T-2 merged, and ended as a duplicate of T-1, which was for option A of D-1. T-3 ended as one of
/// T-2. A person drops the copy T-5 of T-2, because the work is in the product by that merge.
#[test]
fn no_alert_tells_of_a_dropped_copy_when_the_merge_of_its_original_stays() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    for n in [2, 3] {
        add(&mut sim, without_area(n));
    }
    open_pr(&mut sim, 2, 8, HEAD);
    show_closed(&mut sim, 8);
    show_open(&mut sim, 8);
    show_merged(&mut sim, 8);
    ends_as_a_duplicate(&mut sim, 3, 2);
    ends_as_a_duplicate(&mut sim, 2, 1);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(5, 2)]);

    drop_it(&mut sim, 5);

    assert_eq!(ever_told(&sim), []);
}

/// T-2 merged, and ended as a duplicate of T-1, which was for option A of D-1. A person drops the
/// copy T-4 of T-2, and T-5 ends as a duplicate of T-4. The merge of T-2 has that work too.
#[test]
fn no_alert_tells_of_a_duplicate_of_a_dropped_copy_when_the_merge_of_the_original_stays() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    add(&mut sim, without_area(2));
    open_pr(&mut sim, 2, 8, HEAD);
    show_closed(&mut sim, 8);
    show_open(&mut sim, 8);
    show_merged(&mut sim, 8);
    ends_as_a_duplicate(&mut sim, 2, 1);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 2)]);
    drop_it(&mut sim, 4);
    add(&mut sim, without_area(5));

    ends_as_a_duplicate(&mut sim, 5, 4);

    assert_eq!(ever_told(&sim), []);
}

/// T-1 ran with option A of D-1, and merged too late for the undo T-2. T-4 ends as a duplicate of
/// the copy T-3, which was to do that work with option B, and which a person dropped.
#[test]
fn an_alert_tells_of_a_duplicate_of_a_dropped_copy_whose_original_worked_for_an_old_option() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, needing(1, &["D-1"]));
    open_pr(&mut sim, 1, 7, HEAD);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(3, 1)]);
    show_closed(&mut sim, 7);
    assert_eq!(sim.task_state(2), TaskState::Running);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    drop_it(&mut sim, 3);
    add(&mut sim, without_area(4));

    ends_as_a_duplicate(&mut sim, 4, 3);

    assert_eq!(ever_told(&sim), [on(4)]);
}

/// T-2 ended as a duplicate of T-1, which a person dropped. An alert told of that. T-4 is for the
/// option after that of T-1, and never had the work that the person gave up.
#[test]
fn the_drop_of_a_task_of_the_next_option_does_not_tell_of_the_same_loss_again() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    sim.start(sim.current(1));
    add(&mut sim, without_area(2));
    ends_as_a_duplicate(&mut sim, 2, 1);
    sim.input(stop(StopScope::Hard));
    sim.input(death(sim.current(1), Cause::HostLost));
    drop_it(&mut sim, 1);
    assert_eq!(ever_told(&sim), [on(1)]);
    answer_b(&mut sim, "D-1");

    drop_it(&mut sim, 4);

    assert_eq!(ever_told(&sim), [on(1)]);
}

/// The core makes no task that came out of itself. The search for the tasks before T-3 ends all
/// the same.
#[test]
fn the_drop_of_a_task_that_names_itself_as_its_source_names_its_duplicate() {
    let mut sim = running(2);
    let of_itself = TaskCreated {
        source: TaskSource::NeedsDecision { parent: TaskId(3) },
        ..waits(3)
    };
    add(&mut sim, of_itself);
    is_a_duplicate(&mut sim, 2, 3);

    drop_it(&mut sim, 3);

    let lost = format!(
        "T-3 was dropped, and no task does the work of these any more, which ended as \
         duplicates: T-2 (\"task 2\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(3), lost.as_str())]);
}

/// T-2 ended as a duplicate of T-1, which runs with option A. Option B replaces A, and the copy
/// T-4 of T-1 has the work of both. A person drops T-4, and then T-1 ends.
#[test]
fn the_end_of_a_row_that_left_its_work_to_a_copy_names_nobody_again() {
    let mut sim = with_default(&[], &[]);
    add(&mut sim, needing(1, &["D-1"]));
    add(&mut sim, needing(2, &["D-1"]));
    ends_as_a_duplicate(&mut sim, 2, 1);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 1)]);
    drop_it(&mut sim, 4);
    let of_t2 = format!(
        "T-4 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-2 (\"task 2\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(4), of_t2.as_str())]);

    sim.input(death(sim.current(1), Cause::HostLost));

    assert_eq!(sim.task_state(1), for_the_option());
    assert_eq!(told(&sim), [(on(4), of_t2.as_str())]);
}

/// T-1 needs D-1 and went on as T-2 after a question, so T-2 is for option A of D-1. It ended as a
/// duplicate of T-3, which stays when option B replaces that. Then the option of D-2 goes, and a
/// person drops the copy T-6 of T-3. Nobody asks for T-2 any more, but somebody does for T-1.
#[test]
fn a_lost_duplicate_is_named_when_somebody_asked_for_a_row_before_it() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    default_a(&mut sim, "D-2", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    assert_eq!(goes_on_with(&mut sim, 1, "D-2"), 2);
    add(&mut sim, needing(3, &["D-2"]));
    ends_as_a_duplicate(&mut sim, 2, 3);
    finish(&mut sim, 3);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), []);
    assert_eq!(copies(&answer_b(&mut sim, "D-2")), [(6, 3)]);

    drop_it(&mut sim, 6);

    let of_t2 = format!(
        "T-6 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-2 (\"task 1\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(6), of_t2.as_str())]);
}

fn ended_as_a_duplicate(sim: &mut Sim, n: u64, of: u64) {
    add(sim, without_area(n));
    let task_id = TaskId(of);
    let reason = DropReason::DuplicateOf { task_id };
    put(sim, n, TaskState::Dropped { reason });
}

/// T-2 repairs pull request 7 of T-1, and T-3 ended as a duplicate of T-2.
fn repaired() -> (Sim, AttemptRef) {
    let mut sim = landing_on(&["ci"]);
    show_red(&mut sim, HEAD);
    let at = fix_round(&sim).unwrap();
    sim.start(at);
    ended_as_a_duplicate(&mut sim, 3, 2);
    (sim, at)
}

/// The pull request closes, so the repair ends and T-1 does all of it again.
#[test]
fn the_duplicate_of_a_dropped_repair_is_named_when_its_owner_is_dropped() {
    let (mut sim, at) = repaired();

    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    sim.input(death(at, Cause::Cancelled));

    let reason = DropReason::PrClosed;
    assert_eq!(sim.task_state(2), TaskState::Dropped { reason });
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(told(&sim), []);

    ended_as_a_duplicate(&mut sim, 4, 1);
    sim.input(death(sim.current(1), Cause::Network));
    drop_it(&mut sim, 1);

    let lost = format!(
        "T-1 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-3 (\"task 3\"), T-4 (\"task 4\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(1), lost.as_str())]);
}

/// The head turns green while the repair T-2 waits for its next run, so T-2 ends as not needed. Then
/// somebody closes the pull request, and a person drops T-1.
#[test]
fn the_duplicate_of_a_repair_that_was_not_needed_is_named_when_its_owner_is_dropped() {
    let (mut sim, at) = repaired();
    sim.input(death(at, Cause::Network));
    show(&mut sim, HEAD, |_| {});
    let done = TaskState::Done { finished_by: None };
    assert_eq!(sim.task_state(2), done);
    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    sim.input(death(sim.current(1), Cause::Network));
    assert_eq!(told(&sim), []);

    drop_it(&mut sim, 1);

    let lost = format!(
        "T-1 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-3 (\"task 3\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(1), lost.as_str())]);
}

/// A person drops T-1 while its repair still runs.
#[test]
fn the_end_of_a_repair_names_its_duplicates_when_the_owner_ended_before() {
    let (mut sim, at) = repaired();
    let reason = DropReason::User;
    put(&mut sim, 1, TaskState::Dropped { reason });
    assert_eq!(told(&sim), []);

    sim.input(death(at, Cause::Cancelled));

    let lost = format!(
        "T-2 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-3 (\"task 3\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(2), lost.as_str())]);
}

/// The repair is `done` once the integration branch is green after the merge, also when T-1 worked
/// for an option that another one replaced.
#[test]
fn the_duplicate_of_a_repair_whose_pull_request_merged_is_not_named() {
    for is_replaced in [false, true] {
        let (mut sim, at) = repaired();
        if is_replaced {
            option_of_t1_is_replaced(&mut sim);
            put(&mut sim, 1, for_the_option());
        }
        merges(&mut sim);
        sim.input(death(at, Cause::Cancelled));

        sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            workflow: "ci".into(),
            head_sha: "b1".into(),
            run_id: 100,
            conclusion: Conclusion::Success,
        }));

        let done = TaskState::Done { finished_by: None };
        assert_eq!(sim.task_state(2), done, "{is_replaced}");
        assert_eq!(ever_told(&sim), [], "{is_replaced}");
    }
}

/// The investigator T-5 of the pull request of T-1 says that no repair helps, and T-6 had ended as
/// its duplicate. The decision is about the work of T-1, so nothing is lost before that ends.
#[test]
fn a_redesign_loses_no_duplicate_of_the_repairs_that_it_drops() {
    let mut sim = looks_into();
    ended_as_a_duplicate(&mut sim, 6, 5);

    investigated(&mut sim, &redesign(), &sha(4));

    let reason = DropReason::Redesign;
    assert_eq!(sim.task_state(5), TaskState::Dropped { reason });
    assert_eq!(told(&sim), []);

    drop_it(&mut sim, 1);

    let lost = format!(
        "T-1 was dropped, and no task does the work of these any more, which ended as duplicates: \
         T-6 (\"task 6\"). {WAY_OUT}"
    );
    assert_eq!(told(&sim), [(on(1), lost.as_str())]);
}

fn dep_dropped(sim: &Sim) -> Vec<&str> {
    let alerts = sim.state.alerts.iter();
    let lost = alerts.filter(|alert| alert.kind == AlertKind::DepDropped);
    lost.map(|alert| alert.detail.as_str()).collect()
}

/// T-4 waits for T-1, which a person drops. T-1 lost pull request 7 by the close, and somebody
/// opens it again and merges it.
#[test]
fn a_lost_edge_names_the_merge_of_a_dropped_task_and_not_a_close() {
    let mut sim = with_a_closed_pull_request();
    add(&mut sim, waits(4));
    drop_it(&mut sim, 1);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
    let nobody = "T-1 ended, and no task does its work";
    assert_eq!(dep_dropped(&sim), [nobody]);
    show(&mut sim, HEAD, |_| {});
    assert_eq!(dep_dropped(&sim), [nobody]);

    merges(&mut sim);

    assert_eq!(
        dep_dropped(&sim),
        [
            "T-1 ended, but acme/widgets#7 merged with work of it. If T-4 needs no more than that, \
             `core task remove-dep T-4 T-1` lets it go on"
        ]
    );
}
