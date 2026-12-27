//! Flow 2 §7.2: the wait for the undo of an option ends, whatever becomes of the tasks and
//! the pull requests behind it. And a redesign of a task has its work, so an undo behind it
//! does not build that a second time.

mod common;
use common::decisions::*;
use common::replaced::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};

const RUNS: TaskState = TaskState::Running;

fn rows_of(decisions: &[EventBody]) -> Vec<(u64, String)> {
    let rows = created(decisions).into_iter();
    rows.map(|row| (row.task_id.0, row.title)).collect()
}

fn titled(rows: &[(u64, &str)]) -> Vec<(u64, String)> {
    let rows = rows.iter();
    rows.map(|(n, title)| (*n, (*title).to_owned())).collect()
}

/// T-1 undoes option A of D-1, which has no rows. T-9 needs D-1.
fn an_undo_runs() -> Sim {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    add(&mut sim, needing(9, &["D-1"]));
    assert_eq!(copies_of(&sim), [(3, 1)]);
    assert_eq!(
        [2, 3, 9].map(|n| sim.task_state(n)),
        [RUNS, queued(None), queued(None)]
    );
    sim
}

type PullRequestEnds = fn(&mut Sim, u64) -> Vec<EventBody>;

fn kinds_of_alerts(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|alert| alert.kind).collect()
}

fn states_of(sim: &Sim) -> Vec<TaskState> {
    let tasks = sim.state.tasks.values();
    tasks.map(|task| task.state.clone()).collect()
}

fn copies_of(sim: &Sim) -> Vec<(u64, u64)> {
    let tasks = sim.state.tasks.values();
    tasks
        .filter_map(|task| Some((task.task_id.0, task.copy_of?.0)))
        .collect()
}

// ---------- a redesign ----------

/// D-5 redesigns the undo T-2: T-10 did that with its option A, and T-12 does it with B. T-2
/// is not copied, or option A of D-1 would be undone twice.
#[test]
fn an_undo_that_is_redesigned_twice_comes_once() {
    let mut sim = an_undo_runs();
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    redesigned(
        &mut sim,
        "D-5",
        (2, 8),
        &[entry_row("r1", &[])],
        &[entry_row("b1", &[])],
    );
    finish(&mut sim, 10);
    assert_eq!(sim.task_state(9), RUNS);
    add(&mut sim, needing(20, &["D-1"]));

    let decisions = answer_b(&mut sim, "D-5");

    let rows = titled(&[(21, "undo \"A\" of D-5"), (22, "build b1")]);
    assert_eq!(rows_of(&decisions), rows);
}

/// D-5 redesigned the undo T-2 of option A of D-1, and T-10 did that work. T-20 needs both
/// decisions and runs when option B of D-5 comes. Its row T-22 has the undo then, and starts
/// after T-21 took the work of T-10 back.
#[test]
fn a_redesigned_undo_starts_after_the_option_before_it_is_undone() {
    let mut sim = an_undo_runs();
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    redesigned(&mut sim, "D-5", (2, 8), &[row("r1")], &[row("b1")]);
    finish(&mut sim, 10);
    add(&mut sim, needing(20, &["D-1", "D-5"]));
    assert_eq!(sim.task_state(20), RUNS);

    let decisions = answer_b(&mut sim, "D-5");

    let rows = titled(&[(21, "undo \"A\" of D-5"), (22, "build b1"), (23, "task 20")]);
    assert_eq!(rows_of(&decisions), rows);
    let states = |sim: &Sim| [21, 22].map(|n| sim.task_state(n));
    assert_eq!(states(&sim), [queued(None), queued(None)]);
    finish(&mut sim, 20);
    assert_eq!(states(&sim), [RUNS, queued(None)]);
    finish(&mut sim, 21);
    assert_eq!(states(&sim), [DONE, RUNS]);
}

/// D-1 redesigns T-1, and option B replaced its option A. T-2 ran for A and with the default
/// of D-7, which is replaced after that. T-4 has the work of T-1 all the same.
#[test]
fn a_redesign_has_the_work_also_after_another_decision_changes() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-7", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-7"]));
    asks_for_a_redesign(&mut sim, "D-1", 1, 7);
    redesigned(
        &mut sim,
        "D-1",
        (1, 7),
        &[entry_row("r1", &[])],
        &[entry_row("b1", &[])],
    );
    sim.start(sim.current(2));
    let decisions = answer_b(&mut sim, "D-1");
    let rows = titled(&[(3, "undo \"A\" of D-1"), (4, "build b1")]);
    assert_eq!(rows_of(&decisions), rows);

    let decisions = answer_b(&mut sim, "D-7");

    assert_eq!(rows_of(&decisions), titled(&[(5, "undo \"A\" of D-7")]));
}

/// T-1 ran with option A, and T-2 went on with its work after the question D-2. D-9 redesigned T-2
/// for that option, with these rows from T-3 on.
fn redesigned_for_option_a(rows: &[Value]) -> Sim {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 1, &asks);
    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted("D-2", 1, &options));
    sim.input(answered("D-2", 1, "B", Person::User));
    asks_for_a_redesign(&mut sim, "D-9", 2, 7);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    redesigned(&mut sim, "D-9", (2, 7), rows, &[row("b1")]);
    sim
}

/// The rows of D-9 go with option A. T-1 is copied, or nobody had the work.
#[test]
fn work_is_copied_when_its_redesign_goes_with_the_option() {
    let mut sim = redesigned_for_option_a(&[row("r1")]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(5, 1)]);
}

/// D-9 split the work in two. A person gave up one half, whichever it is, and the other half
/// goes with option A.
#[test]
fn work_is_copied_when_a_person_dropped_only_a_part_of_it() {
    for dropped in [3, 4] {
        let mut sim = redesigned_for_option_a(&[row("r1"), row("r2")]);
        sim.input(drop_task(dropped));

        let decisions = answer_b(&mut sim, "D-1");

        assert_eq!(copies(&decisions), [(6, 1)], "T-{dropped}");
    }
}

#[test]
fn work_is_not_copied_when_a_person_dropped_each_part_of_it() {
    let mut sim = redesigned_for_option_a(&[row("r1"), row("r2")]);
    sim.input(drop_task(3));
    sim.input(drop_task(4));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), []);
}

/// T-1 ran with option A, and D-9 asks how it goes on. Its copy T-3 starts afresh for option
/// B, whatever the answer to D-9 is.
#[test]
fn the_copy_of_a_task_that_waits_for_its_redesign_does_not_wait_for_that() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    asks_for_a_redesign(&mut sim, "D-9", 1, 7);
    assert_eq!(task_of(&sim, 1).needs, ["D-1".into(), "D-9".into()]);

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(copies(&decisions), [(3, 1)]);
    assert_eq!(task_of(&sim, 3).needs, ["D-1".into()]);
    show_closed(&mut sim, 7);
    finish(&mut sim, 2);
    assert_eq!(sim.task_state(3), RUNS);
}

// ---------- a pull request that somebody opened again ----------

/// Pull request 7 of T-1 was closed, so T-1 ran again and opened 8. Somebody opened 7 again.
/// Then option B replaced the option of T-1, and 8 merged. T-2 undoes option A.
fn done_with_another_one_open() -> Sim {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    show_closed(&mut sim, 7);
    open_pr(&mut sim, 1, 8, HEAD);
    show_open(&mut sim, 7);
    answer_b(&mut sim, "D-1");
    show_merged(&mut sim, 8);
    assert_eq!(sim.task_state(1), DONE);
    sim
}

/// Pull request 7 can still bring work for option A, so the undo waits for its end.
#[test]
fn the_undo_waits_for_a_pull_request_that_somebody_opened_again() {
    let mut sim = done_with_another_one_open();

    assert_eq!(sim.task_state(2), queued(None));
    assert_eq!(
        told(&sim, AlertKind::PrStillOpen),
        "T-1 has ended, so the core neither lands this pull request nor closes it. T-1 worked for \
         option \"A\" of D-1, which another option replaced. No run starts of T-2 before somebody \
         merges or closes it on GitHub. The undo then takes back what has merged. If that work \
         still matters and no other task has it, add a task for it: `core task add --repo <repo> \
         --title <title> --maintenance --priority <priority> --footprint-area <area> --text-file \
         <file>`"
    );

    show_merged(&mut sim, 7);

    assert_eq!(sim.task_state(2), RUNS);
    assert_eq!(sim.state.alerts, []);
}

/// No poll reads it any more, so the undo does not wait. When it merges after that, a person
/// hears that nobody undoes its work.
#[test]
fn the_undo_does_not_wait_for_one_that_was_opened_again_and_then_deleted() {
    let mut sim = done_with_another_one_open();

    show_deleted(&mut sim, 7);

    assert_eq!(sim.task_state(2), RUNS);
    assert_eq!(told(&sim, AlertKind::PrUnreadable), DELETED);
    assert_eq!(kinds_of_alerts(&sim), [AlertKind::PrUnreadable]);

    show_merged(&mut sim, 7);

    assert_eq!(kinds_of_alerts(&sim), [AlertKind::OptionNotUndone]);
    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        MERGED_AFTER_THE_UNDO
    );
}

/// What the alert on pull request 7 of T-1 says.
const MERGED_AFTER_THE_UNDO: &str = "T-1 worked for option \"A\" of D-1, which another option \
    replaced. This pull request merged when a task that undoes the option had started already, or \
    when none was left, so its work can stay on the integration branch. If that work is still there, add \
    a task that takes it back: `core task add --repo <repo> --title <title> --maintenance --priority \
    <priority> --footprint-area <area> --text-file <file>`";

/// T-1 waits for a run when option B comes, so it is dropped at once. The core asks for the
/// close of pull request 7, which can merge before that.
#[test]
fn the_undo_waits_for_the_close_of_one_that_a_waiting_task_had_lost() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(red::stop(StopScope::Hard));
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);
    assert_eq!(sim.task_state(1), queued(None));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert!(decisions.contains(&waits_for(2, &[1])), "{decisions:?}");
    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));
    assert_eq!(sim.task_state(2), queued(None));
    show_closed(&mut sim, 7);
    assert_eq!(sim.task_state(2), RUNS);
}

/// T-1 had ended before somebody opened its pull request 7 again, and T-2 has undone option A
/// by then.
#[test]
fn an_alert_names_a_pull_request_of_the_old_option_that_comes_back_after_the_undo() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    finish(&mut sim, 2);
    assert_eq!(sim.state.alerts, []);

    show_open(&mut sim, 7);

    assert_eq!(
        told(&sim, AlertKind::PrStillOpen),
        "T-1 has ended, so the core neither lands this pull request nor closes it. T-1 worked for \
         option \"A\" of D-1, which another option replaced. The undo of that option does not wait \
         for this pull request, so close it on GitHub, or add a task that takes its work back \
         once it has merged"
    );
    show_closed(&mut sim, 7);
    assert_eq!(sim.state.alerts, []);
}

/// The same pull request merges after the undo, and nothing takes its work back. The alert
/// on the open one goes with the merge, so another one says what stays, and it does not go.
#[test]
fn an_alert_tells_of_work_for_the_old_option_that_merges_after_the_undo() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    finish(&mut sim, 2);
    show_open(&mut sim, 7);

    let decisions = show_merged(&mut sim, 7);

    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        MERGED_AFTER_THE_UNDO
    );
    assert_eq!(kinds_of_alerts(&sim), [AlertKind::OptionNotUndone]);
    let raised = names(&decisions).into_iter();
    assert_eq!(raised.filter(|name| *name == "alert.raised").count(), 1);
    sim.tick();
    assert_eq!(kinds_of_alerts(&sim), [AlertKind::OptionNotUndone]);
}

/// T-2 is blocked with its own pull request 8, and ends when somebody merges that, also after a
/// close. So nobody looks for what pull request 7 brings now.
#[test]
fn an_alert_tells_of_work_that_merges_while_the_undo_only_waits_for_its_own_pull_request() {
    for is_closed in [false, true] {
        let mut sim = with_default(&[entry_row("r1", &[])], &[]);
        open_pr(&mut sim, 1, 7, HEAD);
        answer_b(&mut sim, "D-1");
        show_closed(&mut sim, 7);
        asks_for_a_redesign(&mut sim, "D-5", 2, 8);
        if is_closed {
            show_closed(&mut sim, 8);
        }

        show_open(&mut sim, 7);

        assert_eq!(
            told(&sim, AlertKind::PrStillOpen),
            "T-1 has ended, so the core neither lands this pull request nor closes it. T-1 worked \
             for option \"A\" of D-1, which another option replaced. No run starts of T-2 before \
             somebody merges or closes it on GitHub. A part of the undo has run already, so close \
             it on GitHub, or add a task that takes its work back once it has merged"
        );
        show_merged(&mut sim, 7);
        assert_eq!(
            told(&sim, AlertKind::OptionNotUndone),
            MERGED_AFTER_THE_UNDO
        );
        if is_closed {
            show_open(&mut sim, 8);
        }
        show_merged(&mut sim, 8);
        assert_eq!(sim.task_state(2), DONE);
    }
}

/// T-3 had the undo by option A of the redesign, and T-5 has it by option B. So the drop of T-3
/// loses nothing.
#[test]
fn no_alert_comes_for_an_undo_whose_redesign_has_another_option_now() {
    let mut sim = with_default(&[row("r1")], &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    redesigned(&mut sim, "D-5", (2, 8), &[row("s1")], &[row("t1")]);
    open_pr(&mut sim, 3, 9, HEAD);
    show_deleted(&mut sim, 9);
    answer_b(&mut sim, "D-5");

    sim.input(drop_task(3));

    let reason = DropReason::User;
    assert_eq!(sim.task_state(3), TaskState::Dropped { reason });
    let mut alerts = sim.state.alerts.iter();
    assert_eq!(
        alerts.find(|it| it.kind == AlertKind::OptionNotUndone),
        None
    );
}

/// A person dropped T-3, which had the undo by option A of the redesign. T-5 has it by option B.
#[test]
fn the_alert_on_a_dropped_undo_ends_when_its_redesign_gets_another_option() {
    let mut sim = with_default(&[row("r1")], &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    sim.input(red::stop(StopScope::Hard));
    redesigned(&mut sim, "D-5", (2, 8), &[row("s1")], &[row("t1")]);
    sim.input(drop_task(3));
    assert!(
        told(&sim, AlertKind::OptionNotUndone).starts_with("T-3 had to undo option \"A\" of D-1")
    );

    answer_b(&mut sim, "D-5");

    assert_eq!(sim.state.alerts, []);
}

/// The undo went on as T-3, which ran with option A of D-2, and a person dropped that. T-5 of
/// option B builds something else.
#[test]
fn the_alert_on_a_dropped_undo_stays_when_the_task_after_it_has_other_work() {
    let mut sim = with_default(&[row("r1")], &[]);
    default_a(&mut sim, "D-2", &[], &json!({}), &[row("b1")]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    assert_eq!(goes_on_with(&mut sim, 2, "D-2"), 3);
    open_pr(&mut sim, 3, 7, HEAD);
    show_deleted(&mut sim, 7);
    sim.input(drop_task(3));

    answer_b(&mut sim, "D-2");

    assert_eq!(task_of(&sim, 5).title, "build b1");
    let alert = told(&sim, AlertKind::OptionNotUndone);
    assert!(
        alert.starts_with("T-3 had to undo option \"A\" of D-1"),
        "{alert}"
    );
}

/// Somebody merged pull request 8 of T-2 into another branch. No merge ends T-2 after that, so
/// its next run finds what pull request 7 brings.
#[test]
fn an_undo_that_merged_elsewhere_still_takes_back_what_merges_now() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        base: "release".into(),
        ..seen(8, HEAD)
    }));
    show_open(&mut sim, 7);

    show_merged(&mut sim, 7);

    let mut alerts = sim.state.alerts.iter();
    assert_eq!(
        alerts.find(|it| it.kind == AlertKind::OptionNotUndone),
        None
    );
}

/// A person dropped T-2 before it started, so nobody takes back what pull request 7 brings.
#[test]
fn an_alert_tells_of_work_that_merges_when_nobody_is_left_to_undo_it() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(red::stop(StopScope::Hard));
    answer_b(&mut sim, "D-1");
    sim.input(drop_task(2));
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);

    show_merged(&mut sim, 7);

    let on = |alert: &Alert| (alert.kind, alert.subject.clone());
    let alerts: Vec<_> = sim.state.alerts.iter().map(on).collect();
    let of_t2 = Subject::Task { task_id: TaskId(2) };
    let of_7 = Subject::Pr { pr: pr(7) };
    let kind = AlertKind::OptionNotUndone;
    assert_eq!(alerts, [(kind, of_t2), (kind, of_7)]);
    assert_eq!(sim.state.alerts[1].detail, MERGED_AFTER_THE_UNDO);
}

/// The undo T-2 still waits when the pull request merges, so T-2 finds that work.
#[test]
fn no_alert_tells_of_work_for_the_old_option_that_merges_before_the_undo() {
    let mut sim = with_default(&[entry_row("r1", &[])], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    assert_eq!(sim.task_state(2), queued(None));

    show_merged(&mut sim, 7);

    assert_eq!(sim.task_state(2), RUNS);
    assert_eq!(sim.state.alerts, []);
}

/// T-2 did its part of the undo before the merge, and T-3 has its own part still to do.
#[test]
fn an_alert_tells_of_work_that_merges_when_only_a_part_of_the_undo_is_to_come() {
    let mut sim = Sim::ready();
    let plan = json!({"rows": [row("u1"), entry_row("u2", &["u1"])]});
    default_a(&mut sim, "D-1", &[row("r1")], &plan, &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    sim.start(sim.current(2));
    sim.input(red::stop(StopScope::Hard));
    finish(&mut sim, 2);
    show_open(&mut sim, 7);
    assert_eq!(states_of(&sim), [replaced("D-1"), DONE, queued(None)]);

    show_merged(&mut sim, 7);

    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        MERGED_AFTER_THE_UNDO
    );
}

/// T-1 worked with option A of D-1 and of D-2. T-2 has undone that of D-1, and T-9, which needs
/// D-1, runs. T-10 repairs its pull request, and is no work of its own. T-11 is still to undo the
/// option of D-2, so it finds what merges now.
#[test]
fn an_alert_on_work_that_merges_late_names_the_tasks_that_started_and_the_undo_to_come() {
    let mut sim = Sim::ready();
    for id in ["D-1", "D-2"] {
        default_a(&mut sim, id, &[], &json!({}), &[]);
    }
    add(&mut sim, needing(1, &["D-1", "D-2"]));
    open_pr(&mut sim, 1, 7, HEAD);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(3, 1)]);
    show_closed(&mut sim, 7);
    finish(&mut sim, 2);
    finish(&mut sim, 3);
    add(&mut sim, needing(9, &["D-1"]));
    open_pr(&mut sim, 9, 8, HEAD);
    sim.input(observed(PrObserved {
        mergeable: Mergeable::Conflicting,
        ..seen(8, HEAD)
    }));
    let repairs = task_of(&sim, 10).fix_of.as_ref().map(|it| it.task_id);
    assert_eq!((repairs, sim.task_state(10)), (Some(TaskId(9)), RUNS));
    sim.input(red::stop(StopScope::Hard));
    show_open(&mut sim, 7);
    answer_b(&mut sim, "D-2");
    assert_eq!(sim.task_state(11), queued(None));

    show_merged(&mut sim, 7);

    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-1 worked for option \"A\" of D-1, which another option replaced. This pull request \
             merged when a task that undoes the option had started already, or when none was left, \
             so its work can stay on the integration branch. These tasks need D-1 and have started: \
             T-9. T-1 worked for another option too, so wait first for its undo: T-11. If that work \
             is still there, add a task that takes it back: {ADD_A_TASK}"
        )
    );
}

/// GitHub refused to open the pull request of the undo T-2, which then waits for its redesign. Pull
/// request 7 of T-1 merges. After `core effect retry` the one of T-2 opens and merges too, so T-2
/// ends without another run and has not seen the work of T-1.
#[test]
fn an_alert_tells_of_work_that_merges_when_the_pull_request_of_the_undo_can_still_open() {
    let mut sim = with_default(&[row("r1")], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    let at = sim.start_task(2);
    let opens_one = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-2", "head_sha": HEAD},
        "pr": {"title": "undo it", "body_md": "done"},
    }));
    sim.input(result(at, opens_one, Some(attestation("task/T-2", HEAD))));
    let task_id = TaskId(2);
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr { task_id, at },
        refusals: 10,
        failing_s: 900,
        reason: "GitHub answered 422: Validation Failed".into(),
    }));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        subject: Some(DecisionSubject::Task { task_id }),
        raised_by: None,
        ..question("D-5")
    }));
    let reason = BlockedReason::Redesign;
    let blocked = TaskState::Blocked { reason };
    sim.input(changed(2, RUNS, blocked, TransitionCause::Redesign));
    show_open(&mut sim, 7);

    show_merged(&mut sim, 7);

    let kind = AlertKind::OptionNotUndone;
    assert_eq!(told(&sim, kind), MERGED_AFTER_THE_UNDO);
    let reason = "GitHub works again".into();
    sim.input(EventBody::EffectRetried(EffectRetried { reason }));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id,
        repo: REPO.into(),
        number: 8,
        head_sha: HEAD.into(),
    }));
    show_merged(&mut sim, 8);
    assert_eq!(sim.task_state(2), DONE);
    assert_eq!(told(&sim, kind), MERGED_AFTER_THE_UNDO);
}

/// T-2 runs on with option A of D-1. A person dropped the undo T-3, so the copy T-4 of T-2 runs
/// with option B, and only that one can miss that the work of T-1 is there.
#[test]
fn an_alert_on_work_that_merges_late_names_no_running_task_of_the_old_option() {
    let mut sim = with_default(&[row("r1")], &[]);
    add(&mut sim, needing(2, &["D-1"]));
    sim.start(sim.current(2));
    open_pr(&mut sim, 1, 7, HEAD);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 2)]);
    sim.input(drop_task(3));
    assert_eq!([2, 4].map(|n| sim.task_state(n)), [RUNS, RUNS]);

    show_merged(&mut sim, 7);

    let on_a_pr = |alert: &&Alert| matches!(alert.subject, Subject::Pr { .. });
    let of_the_pr = sim.state.alerts.iter().find(on_a_pr).unwrap();
    let started = "These tasks need D-1 and have started: T-4. ";
    assert!(of_the_pr.detail.contains(started), "{of_the_pr:?}");
}

/// A person dropped T-2 after its part of the undo had merged. So that part does not find what
/// merges now, and T-3 has its own part still to do.
#[test]
fn a_dropped_task_that_merged_has_done_its_part_of_the_undo() {
    let mut sim = Sim::ready();
    let plan = json!({"rows": [row("u1"), row("u2")]});
    default_a(&mut sim, "D-1", &[row("r1")], &plan, &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    show_closed(&mut sim, 7);
    open_pr(&mut sim, 2, 8, HEAD);
    sim.input(red::stop(StopScope::Hard));
    sim.input(death(sim.current(3), Cause::HostLost));
    show_closed(&mut sim, 8);
    show_open(&mut sim, 8);
    show_merged(&mut sim, 8);
    sim.input(drop_task(2));
    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-2 had to undo option \"A\" of D-1, which another option replaced. It was dropped \
             after acme/widgets#8 merged, so no task does that now, and the tasks of the option \
             that applies now do not wait for it. The rest of that work is with T-3. If it still \
             matters, add a task for it: {ADD_A_TASK}"
        )
    );
    show_open(&mut sim, 7);
    assert!(matches!(sim.task_state(3), TaskState::Queued { .. }));

    show_merged(&mut sim, 7);

    let on_a_pr = |alert: &&Alert| matches!(alert.subject, Subject::Pr { .. });
    let of_the_pr = sim.state.alerts.iter().filter(on_a_pr);
    let told: Vec<&str> = of_the_pr.map(|alert| alert.detail.as_str()).collect();
    assert_eq!(told, [MERGED_AFTER_THE_UNDO]);
}

// ---------- the pull request of the undo itself ----------

/// The undo T-2 ended with a question, and a person dropped T-10, which was to go on with it.
/// Pull request 8 of T-2 is open, and the core asked for the close.
fn given_up_with_an_open_one() -> Sim {
    let mut sim = an_undo_runs();
    open_pr(&mut sim, 2, 8, HEAD);
    let stopped = observation(HEAD, STOPPED);
    sim.input(observed(PrObserved { pr: 8, ..stopped }));
    sim.input(unstick(2, "again"));
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 2, &asks);
    sim.input(drop_task(10));
    let finished_by = Some(TaskId(10));
    assert_eq!(sim.task_state(2), TaskState::Done { finished_by });
    sim
}

/// The undo is given up, and an alert says so. So nothing waits for the pull request that it
/// left.
#[test]
fn nothing_waits_for_the_open_pull_request_of_an_undo_that_ended() {
    let sim = given_up_with_an_open_one();

    assert_eq!(sim.task_state(9), RUNS);
    let kinds = kinds_of_alerts(&sim);
    assert!(kinds.contains(&AlertKind::OptionNotUndone), "{kinds:?}");
    assert!(!kinds.contains(&AlertKind::PrStillOpen), "{kinds:?}");
}

#[test]
fn a_person_drops_an_undo_whose_pull_request_was_deleted() {
    let mut sim = an_undo_runs();
    open_pr(&mut sim, 2, 8, HEAD);
    show_open(&mut sim, 8);
    let open = why_not(&sim, &drop_task(2));
    assert_eq!(
        why_not(&sim, &remove_dep(9, 2)),
        format!(
            "T-9 waits for T-2, and no command removes that. T-2 undoes option \"A\" of D-1, \
             which another option replaced. Only a drop of T-2 gives that up, and it is refused \
             now: {open}"
        )
    );

    show_deleted(&mut sim, 8);

    assert_eq!(
        told(&sim, AlertKind::PrUnreadable),
        format!(
            "{DELETED}. T-2 undoes option \"A\" of D-1, which another option replaced. `core task \
             drop T-2 --reason <text>` gives that up"
        )
    );
    assert_eq!(sim.task_state(9), queued(None));
    assert_eq!(sim.state.admit(&drop_task(2)), Ok(()));
    sim.input(drop_task(2));
    assert_eq!(sim.task_state(9), RUNS);
}

/// Pull request 8 of T-2 was closed and opened again, and the core closes no such one. So a
/// person closes it before the drop, or it could still merge after that.
#[test]
fn an_undo_is_not_dropped_while_a_pull_request_that_it_lost_can_still_merge() {
    let mut sim = an_undo_runs();
    open_pr(&mut sim, 2, 8, HEAD);
    show_closed(&mut sim, 8);
    open_pr(&mut sim, 2, 9, HEAD);
    show_open(&mut sim, 8);

    show_deleted(&mut sim, 9);

    let first = "acme/widgets#8, which T-2 lost when it was closed, is open again, and `core \
                 status` does not show it: close it on GitHub, and drop the task after the next \
                 poll";
    assert_eq!(why_not(&sim, &drop_task(2)), first);
    assert_eq!(
        told(&sim, AlertKind::PrUnreadable),
        format!(
            "{DELETED}. T-2 undoes option \"A\" of D-1, which another option replaced. Only a drop \
             of T-2 gives that up, and it is refused now: {first}"
        )
    );
    show_closed(&mut sim, 8);
    assert_eq!(sim.state.admit(&drop_task(2)), Ok(()));
}

/// T-1 undoes nothing, so nobody waits for its end. Its pull request can come back.
#[test]
fn a_task_that_undoes_nothing_is_not_dropped_with_a_deleted_pull_request() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    show_open(&mut sim, 7);
    let open = why_not(&sim, &drop_task(1));

    show_deleted(&mut sim, 7);

    assert_eq!(why_not(&sim, &drop_task(1)), open);
    assert_eq!(told(&sim, AlertKind::PrUnreadable), DELETED);
}

// ---------- the undo that another task has ----------

/// GitHub refuses the pull request of the undo T-2. The refusal of its drop names what comes
/// first, and the alert says no more than why.
#[test]
fn the_alert_on_a_pull_request_that_cannot_be_opened_names_no_drop_of_an_undo() {
    let mut sim = an_undo_runs();
    let at = sim.current(2);
    sim.start(at);
    let branch = "task/T-2";
    let payload = json!({"outcome": "finish", "branch": {"name": branch, "head_sha": HEAD},
        "pr": {"title": "undo it", "body_md": "done"}});
    let attested = attestation(branch, HEAD);
    sim.input(result(at, worker_payload(&payload), Some(attested)));

    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(2),
            at,
        },
        refusals: 10,
        failing_s: 900,
        reason: "GitHub answered 422: Validation Failed".into(),
    }));

    let told = told(&sim, AlertKind::EffectFailing);
    let end = "tries it again): GitHub answered 422: Validation Failed";
    assert!(told.ends_with(end), "{told}");
}

/// T-20 can be undone itself one day, and that would bring the work for option A back. So T-2
/// does the undo, and so does T-21, to which a redesign gave it.
#[test]
fn a_task_that_undoes_an_option_is_no_duplicate_of_another_one() {
    let mut sim = an_undo_runs();
    add(&mut sim, without_area(20));
    let refused = |sim: &mut Sim, n| {
        let hold = json!({"reason": "duplicate", "of_task": "T-20"});
        finish_with(sim, n, &json!({"outcome": "hold", "hold": hold}));
        // The next run reads it.
        assert_eq!([n, 9].map(|n| sim.task_state(n)), [RUNS, queued(None)]);
        let brief = &task_of(sim, n).brief;
        brief.last_failure.clone().unwrap().schema_errors.remove(0)
    };
    let why = |n| {
        format!(
            "duplicate of T-20: T-{n} undoes option \"A\" of D-1, which another option replaced, \
             and no other task takes that over. Take back what is left of it, and return `finish`, \
             also when nothing is left"
        )
    };

    assert_eq!(refused(&mut sim, 2), why(2));

    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    redesigned(&mut sim, "D-5", (2, 8), &[row("r1")], &[]);
    assert_eq!(refused(&mut sim, 21), why(21));
}

/// What a run leaves to a new task.
fn a_part(needs: &[&str]) -> Value {
    json!({"name": "drop the table", "text": "Drop it.", "required_tags": [],
        "footprint": {"files": [], "area": ""}, "needs": needs})
}

/// T-2 lands what stands and leaves the rest to T-10, as its page says for a part that needs an
/// answer. T-3 and T-9 wait for that part too, and nobody drops it without an alert.
#[test]
fn what_an_undo_leaves_to_a_new_task_is_a_part_of_the_undo() {
    let waits = [queued(None), queued(None)];
    for needs in [&["q1"][..], &[]] {
        let mut sim = an_undo_runs();
        let left = json!({"outcome": "finish", "follow_ups": [a_part(needs)]});

        finish_with(&mut sim, 2, &left);

        assert_eq!(sim.task_state(2), DONE);
        assert_eq!([3, 9].map(|n| sim.task_state(n)), waits);
        assert_eq!(
            task_of(&sim, 10).text,
            "Drop it.\n\nIf this brings back work for an option that was replaced before, take \
             that back too, until nothing of a replaced option is left."
        );
        if needs.is_empty() {
            finish(&mut sim, 10);
            assert_eq!(sim.state.alerts, []);
        } else {
            sim.input(drop_task(10));
            let detail = told(&sim, AlertKind::OptionNotUndone);
            let start = "T-10 had to undo option \"A\" of D-1, which another option replaced. It was \
                         dropped, so no task does that now";
            assert!(detail.starts_with(start), "{detail}");
        }
        assert_eq!([3, 9].map(|n| sim.task_state(n)), [RUNS, RUNS]);
    }
}

/// The undo went on as T-10 for option A of D-2, and T-10 left the part T-11 to a new task. A
/// person dropped T-10, and then T-11 ended with that option. So nobody has that part.
#[test]
fn an_alert_tells_of_a_part_of_an_undo_that_ended_with_its_own_option() {
    let mut sim = an_undo_runs();
    default_a(&mut sim, "D-2", &[], &json!({}), &[]);
    assert_eq!(goes_on_with(&mut sim, 2, "D-2"), 10);
    let at = sim.start_task(10);
    let left = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-10", "head_sha": HEAD},
        "pr": {"title": "undo it", "body_md": "done"},
        "follow_ups": [a_part(&["q1"])],
    }));
    sim.input(result(at, left, Some(attestation("task/T-10", HEAD))));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(10),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD.into(),
    }));
    show_deleted(&mut sim, 7);
    sim.input(drop_task(10));

    answer_b(&mut sim, "D-2");

    assert_eq!(sim.task_state(11), replaced("D-2"));
    let alerts = sim.state.alerts.iter();
    let alerts = alerts.filter(|it| it.kind == AlertKind::OptionNotUndone);
    let on: Vec<Subject> = alerts.map(|it| it.subject.clone()).collect();
    let of = |n| Subject::Task { task_id: TaskId(n) };
    assert_eq!(on, [of(10), of(11)]);
}

/// T-10 repairs the pull request of the undo, and its page tells it to leave each other fault
/// that it sees to a new task. T-11 has nothing to do with the option, and T-9 does not wait.
#[test]
fn what_the_repair_of_an_undo_leaves_is_no_part_of_the_undo() {
    let mut sim = an_undo_runs();
    open_pr(&mut sim, 2, 7, HEAD);
    sim.input(observed(PrObserved {
        mergeable: Mergeable::Conflicting,
        ..seen(7, HEAD)
    }));
    let at = sim.current(10);
    sim.start(at);
    let mut part = a_part(&[]);
    part.as_object_mut().unwrap().remove("needs");
    let pushed = json!({"outcome": "finish", "branch": {"name": "task/T-2", "head_sha": HEAD2},
        "follow_ups": [part]});
    let read = Some(attestation("task/T-2", HEAD2));
    sim.input(result(at, fixer_payload(&pushed), read));
    assert_eq!(task_of(&sim, 11).text, "Drop it.");

    sim.input(observed(PrObserved {
        state: PrState::Merged,
        ..seen(7, HEAD2)
    }));

    assert_eq!([2, 11, 9].map(|n| sim.task_state(n)), [DONE, RUNS, RUNS]);
}

/// The undo T-2 asks a question. T-10 goes on with it, and with what the answer brings.
fn an_undo_asks() -> (Sim, String) {
    let mut sim = an_undo_runs();
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 2, &asks);
    let finished_by = Some(TaskId(10));
    assert_eq!(sim.task_state(2), TaskState::Done { finished_by });
    let needs = task_of(&sim, 10).needs.iter();
    let asked = needs.map(|id| id.0.as_str()).collect();
    (sim, asked)
}

#[test]
fn an_alert_says_that_an_option_is_not_undone_when_another_task_with_the_undo_is_dropped() {
    let (mut sim, _) = an_undo_asks();
    assert_eq!(sim.task_state(9), queued(None));
    assert_eq!(
        why_not(&sim, &remove_dep(9, 10)),
        "T-9 waits for T-10, and no command removes that. T-10 undoes option \"A\" of D-1, which \
         another option replaced. `core task drop T-10 --reason <text>` gives that up"
    );

    sim.input(drop_task(10));

    assert_eq!(sim.task_state(9), RUNS);
    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-10 had to undo option \"A\" of D-1, which another option replaced. It was dropped, so \
             no task does that now, and the tasks of the option that applies now do not wait for \
             it. If it still matters, add a task for it: {ADD_A_TASK}"
        )
    );
}

/// T-10 ran with option A of its own question. Its pull request was deleted, so a person drops
/// it after option B replaced that one. T-12 is its copy.
#[test]
fn no_alert_tells_of_a_dropped_task_when_a_copy_has_the_undo() {
    let (mut sim, asked) = an_undo_asks();
    sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
    open_pr(&mut sim, 10, 7, HEAD);
    assert_eq!(copies(&answer_b(&mut sim, &asked)), [(12, 10)]);
    show_deleted(&mut sim, 7);

    sim.input(drop_task(10));

    let reason = DropReason::User;
    assert_eq!(sim.task_state(10), TaskState::Dropped { reason });
    assert_eq!(kinds_of_alerts(&sim), [AlertKind::PrUnreadable]);
}

/// T-10 went on with the undo T-2, and D-5 asks how T-10 goes on. Option B replaces the one that
/// T-10 ran with, so the copy T-12 has the undo. D-5 is for a person, so it stays open, and the
/// answer comes after that. Its row T-13 has no undo, so T-9 does not wait for it.
#[test]
fn an_answer_about_a_task_that_ended_with_its_option_makes_no_second_undo() {
    let (mut sim, asked) = an_undo_asks();
    sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
    asks_for_a_redesign(&mut sim, "D-5", 10, 7);
    let mark = marked("D-5", "it is for me", Person::User);
    sim.input(EventBody::DecisionMarkedFundamental(mark));
    assert_eq!(copies(&answer_b(&mut sim, &asked)), [(12, 10)]);
    show_closed(&mut sim, 7);
    sim.input(drafted("D-5", 1, &[option_with_rows("A", &[row("r1")])]));

    let decisions = sim.input(answered("D-5", 1, "A", Person::User));

    assert_eq!(rows_of(&decisions), titled(&[(13, "build r1")]));
    finish(&mut sim, 11);
    let states = |sim: &Sim| [12, 13, 9].map(|n| sim.task_state(n));
    assert_eq!(states(&sim), [RUNS, RUNS, queued(None)]);
    finish(&mut sim, 12);
    assert_eq!(states(&sim), [DONE, RUNS, RUNS]);
}

/// Pull request 7 of T-10 was closed and opened again, and the other one was deleted. T-10 did
/// not say that nothing of the option is left, also when its pull request merged.
#[test]
fn an_alert_on_a_dropped_undo_names_what_merged_of_it() {
    let after: [(PullRequestEnds, &str); 2] = [
        (show_merged, " after acme/widgets#7 merged"),
        (show_closed, ""),
    ];
    for (ends, merged) in after {
        let (mut sim, asked) = an_undo_asks();
        sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
        open_pr(&mut sim, 10, 7, HEAD);
        show_closed(&mut sim, 7);
        open_pr(&mut sim, 10, 8, HEAD);
        show_open(&mut sim, 7);
        ends(&mut sim, 7);
        show_deleted(&mut sim, 8);
        assert_eq!(sim.task_state(10), RUNS);

        sim.input(drop_task(10));

        let reason = DropReason::User;
        assert_eq!(sim.task_state(10), TaskState::Dropped { reason });
        assert_eq!(
            told(&sim, AlertKind::OptionNotUndone),
            format!(
                "T-10 had to undo option \"A\" of D-1, which another option replaced. It was \
                 dropped{merged}, so no task does that now, and the tasks of the option that \
                 applies now do not wait for it. If it still matters, add a task for it: \
                 {ADD_A_TASK}"
            )
        );
    }
}

/// T-10 undid option A of D-1 with pull request 7, and a person dropped it before its next run.
/// T-10 had run with an option of its own question. T-11 takes that one back, and the work for
/// option A of D-1 is there again. So the copy T-12 has the undo, and T-9 waits for it.
#[test]
fn the_undo_of_a_dropped_task_that_merged_is_copied() {
    let (mut sim, asked) = an_undo_asks();
    sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
    open_pr(&mut sim, 10, 7, HEAD);
    sim.input(red::stop(StopScope::Hard));
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    sim.input(drop_task(10));
    let reason = DropReason::User;
    assert_eq!(sim.task_state(10), TaskState::Dropped { reason });
    assert_eq!(kinds_of_alerts(&sim), [AlertKind::OptionNotUndone]);

    assert_eq!(copies(&answer_b(&mut sim, &asked)), [(12, 10)]);
    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));

    let states = |sim: &Sim| [11, 12, 9].map(|n| sim.task_state(n));
    assert_eq!(states(&sim), [RUNS, queued(None), queued(None)]);
    finish(&mut sim, 11);
    assert_eq!(states(&sim), [DONE, RUNS, queued(None)]);
    finish(&mut sim, 12);
    assert_eq!(states(&sim), [DONE, DONE, RUNS]);
    assert_eq!(sim.state.alerts, []);
}

/// T-10 asked a question after pull request 7 merged, and a person dropped T-11, which was to go on.
/// The copy T-13 of T-10 has the whole undo again, so the alert on T-11 ends.
#[test]
fn the_alert_on_a_dropped_undo_ends_when_a_task_before_it_gets_a_copy() {
    let (mut sim, asked) = an_undo_asks();
    sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
    open_pr(&mut sim, 10, 7, HEAD);
    show_closed(&mut sim, 7);
    show_open(&mut sim, 7);
    show_merged(&mut sim, 7);
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    finish_with(&mut sim, 10, &asks);
    sim.input(drop_task(11));
    assert!(told(&sim, AlertKind::OptionNotUndone).starts_with("T-11 had to undo"));

    assert_eq!(copies(&answer_b(&mut sim, &asked)), [(13, 10)]);

    assert!(!kinds_of_alerts(&sim).contains(&AlertKind::OptionNotUndone));
}

/// Nothing had merged of T-10, so nobody does its undo again when option B replaces the option
/// that T-10 ran with.
#[test]
fn the_alert_on_a_dropped_undo_stays_when_no_task_gets_a_copy() {
    let (mut sim, asked) = an_undo_asks();
    sim.input(drafted(&asked, 1, &["A", "B"].map(|it| option(it, "easy"))));
    sim.input(red::stop(StopScope::Hard));
    sim.input(death(sim.current(10), Cause::HostLost));
    sim.input(drop_task(10));
    let before = told(&sim, AlertKind::OptionNotUndone).to_owned();

    assert_eq!(copies(&answer_b(&mut sim, &asked)), []);

    assert_eq!(told(&sim, AlertKind::OptionNotUndone), before);
}

/// T-11 found that the undo T-10 does its work, so the alert on the option names T-11 too.
#[test]
fn an_alert_on_a_dropped_undo_names_the_rows_that_ended_as_its_duplicate() {
    let (mut sim, _) = an_undo_asks();
    add(&mut sim, without_area(11));
    ends_as_a_duplicate(&mut sim, 11, 10);

    sim.input(drop_task(10));

    assert!(!kinds_of_alerts(&sim).contains(&AlertKind::DuplicatesDropped));
    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-10 had to undo option \"A\" of D-1, which another option replaced. It was dropped, so \
             no task does that now, and the tasks of the option that applies now do not wait for \
             it. No task does the work of these either, which ended as duplicates: T-11 (\"task \
             11\"). If it still matters, add a task for it: {ADD_A_TASK}"
        )
    );
}

/// T-9 waits for T-1, which merged for option A of D-1. No option goes on with that work.
#[test]
fn a_lost_edge_names_the_merge_of_an_old_option_once_nobody_undoes_it() {
    let mut sim = with_default(&[row("r1")], &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    let waits = TaskCreated {
        deps: vec![done(1)],
        needs: vec!["D-9".into()],
        ..without_area(9)
    };
    sim.input(from_nobody("D-9"));
    add(&mut sim, waits);
    sim.input(red::stop(StopScope::Hard));
    show_merged(&mut sim, 7);
    answer_b(&mut sim, "D-1");
    let was_for = "T-1 was for option \"A\" of D-1, which another option replaced, ";
    let nobody = format!("{was_for}and no task does its work");
    assert_eq!(told(&sim, AlertKind::DepDropped), nobody);

    sim.input(drop_task(10));

    let stays = format!(
        "{was_for}but acme/widgets#7 merged with work of it. If T-9 needs no more than that, \
         `core task remove-dep T-9 T-1` lets it go on"
    );
    assert_eq!(told(&sim, AlertKind::DepDropped), stays);
}

/// The undo T-10 asked a question, and a person dropped T-11, which went on with it. Or pull
/// request 8 of T-10 merged before the drop of T-10, and can have taken the work of T-1 back.
#[test]
fn a_lost_edge_names_no_merge_of_an_old_option_when_a_part_of_its_undo_merged() {
    for has_merged in [false, true] {
        let mut sim = with_default(&[row("r1")], &[]);
        open_pr(&mut sim, 1, 7, HEAD);
        sim.input(from_nobody("D-9"));
        let waits = TaskCreated {
            deps: vec![done(1)],
            ..needing(9, &["D-9"])
        };
        add(&mut sim, waits);
        show_merged(&mut sim, 7);
        answer_b(&mut sim, "D-1");
        if has_merged {
            open_pr(&mut sim, 10, 8, HEAD);
            sim.input(red::stop(StopScope::Hard));
            show_closed(&mut sim, 8);
            show_open(&mut sim, 8);
            show_merged(&mut sim, 8);
            sim.input(drop_task(10));
        } else {
            assert_eq!(goes_on_with(&mut sim, 10, "D-9"), 11);
            sim.input(drop_task(11));
        }

        let rest = if has_merged {
            "and no task does its work"
        } else {
            "but acme/widgets#7 merged with work of it. If T-9 needs no more than that, `core task \
             remove-dep T-9 T-1` lets it go on"
        };
        assert_eq!(
            told(&sim, AlertKind::DepDropped),
            format!("T-1 was for option \"A\" of D-1, which another option replaced, {rest}")
        );
    }
}

/// D-5 split the undo T-2 between T-10, T-11 and T-12, and a person gives up two of them.
#[test]
fn an_alert_says_who_has_the_rest_of_an_undo_that_was_split() {
    let mut sim = an_undo_runs();
    asks_for_a_redesign(&mut sim, "D-5", 2, 8);
    let behind = ["r2", "r3"].map(|key| entry_row(key, &["r1"]));
    let rows = [&[row("r1")][..], &behind].concat();
    redesigned(&mut sim, "D-5", (2, 8), &rows, &[]);

    sim.input(drop_task(11));
    sim.input(drop_task(12));

    let of_it = sim.state.alerts.iter();
    let of_it = of_it.filter(|alert| alert.kind == AlertKind::OptionNotUndone);
    let said: Vec<&str> = of_it.map(|alert| alert.detail.as_str()).collect();
    let part = |n, rest| {
        format!(
            "T-{n} had to undo option \"A\" of D-1, which another option replaced. It was dropped, \
             so no task does that now, and the tasks of the option that applies now do not wait \
             for it. The rest of that work is with {rest}. If it still matters, add a task for it: \
             {ADD_A_TASK}"
        )
    };
    assert_eq!(said, [part(11, "T-10, T-12"), part(12, "T-10")]);
}

/// The title of T-2 is the drafter's and does not say what the task is for.
#[test]
fn an_alert_tells_of_a_dropped_task_of_the_undo_plan() {
    let mut sim = Sim::ready();
    let plan = json!({"rows": [row("u1"), entry_row("u2", &["u1"])]});
    default_a(&mut sim, "D-1", &[row("r1")], &plan, &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    let at = sim.current(2);
    sim.start(at);
    sim.input(red::stop(StopScope::Hard));
    sim.input(death(at, Cause::InvalidResult));
    assert_eq!(task_of(&sim, 2).title, "build u1");

    sim.input(drop_task(2));

    assert_eq!(
        told(&sim, AlertKind::OptionNotUndone),
        format!(
            "T-2 had to undo option \"A\" of D-1, which another option replaced. It was dropped, so \
             no task does that now, and the tasks of the option that applies now do not wait for \
             it. The rest of that work is with T-3. If it still matters, add a task for it: \
             {ADD_A_TASK}"
        )
    );
}

/// T-4 and then T-5 went on with the undo T-2 after a question. D-5 redesigned T-5, and T-6
/// had the work. T-6 ended with the option of D-1, and the copy of T-4 has the undo. The third
/// option of D-1 has no rows.
#[test]
fn no_alert_tells_of_a_task_with_the_undo_that_ended_with_its_option() {
    let mut sim = with_default(&[], &[]);
    for id in ["D-2", "D-3"] {
        default_a(&mut sim, id, &[], &json!({}), &[]);
    }
    add(&mut sim, needing(1, &["D-2"]));
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-2");
    assert_eq!(goes_on_with(&mut sim, 2, "D-1"), 4);
    assert_eq!(goes_on_with(&mut sim, 4, "D-3"), 5);
    asks_for_a_redesign(&mut sim, "D-5", 5, 7);
    redesigned(&mut sim, "D-5", (5, 7), &[row("r1")], &[]);
    let run = sim.current(6);
    sim.start(run);
    let decisions = next_default(&mut sim, 2, "O2", &[row("b1")]);
    assert_eq!(copies(&decisions), [(9, 4)]);
    sim.input(death(run, Cause::HostLost));
    assert_eq!(sim.task_state(6), replaced("D-1"));

    next_default(&mut sim, 3, "O3", &[]);

    assert!(!kinds_of_alerts(&sim).contains(&AlertKind::OptionNotUndone));
}

/// The names in a stored event are for ever.
#[test]
fn the_new_alerts_are_stored_as_the_flow_names_them() {
    let kinds = [AlertKind::OptionNotUndone, AlertKind::PrStillOpen];
    let stored = kinds.map(|kind| serde_json::to_value(kind).unwrap());
    assert_eq!(stored, ["option-not-undone", "pr-still-open"]);
}
