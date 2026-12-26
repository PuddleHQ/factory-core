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
        "T-1 has ended, so the core neither lands this pull request nor closes it. No run starts \
         of T-2 before somebody merges or closes it on GitHub"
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
    when none was left, so its work can stay on the integration branch. If it is still there, add \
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

/// Pull request 7 of T-10 was closed and opened again, and the other one was deleted.
#[test]
fn an_alert_tells_of_a_dropped_task_unless_its_work_was_merged() {
    let not_undone = AlertKind::OptionNotUndone;
    let after: [(PullRequestEnds, &[AlertKind]); 2] =
        [(show_merged, &[]), (show_closed, &[not_undone])];
    for (ends, expected) in after {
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
        let mut told = kinds_of_alerts(&sim);
        told.retain(|kind| *kind != AlertKind::PrUnreadable);
        assert_eq!(told, expected);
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
