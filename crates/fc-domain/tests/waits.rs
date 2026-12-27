//! Flow 2 §7.2: who waits for whom while options replace each other, and which undo goes
//! first when these waits go round.

#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::replaced::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

const RUNS: TaskState = TaskState::Running;

fn states<const N: usize>(sim: &Sim, rows: [u64; N]) -> [TaskState; N] {
    rows.map(|n| sim.task_state(n))
}

fn goes_before(sim: &Sim, n: u64) -> Vec<TaskId> {
    sim.state.goes_before(task_of(sim, n))
}

/// Each of these decisions has another option now, and one task ran with the old one. Gives
/// for each of them the task that undoes that option, and the copy.
fn replaced_one_after_the_other(ids: &[&str]) -> (Sim, Vec<(u64, u64)>) {
    let mut sim = Sim::ready();
    for (n, id) in (1..).zip(ids) {
        default_a(&mut sim, id, &[], &json!({}), &[]);
        add(&mut sim, needing(n, &[id]));
        finish(&mut sim, n);
    }
    let made = ids.iter().map(|id| {
        let carried = carried_out(&answer_b(&mut sim, id));
        (carried.revert_tasks[0].0, carried.copies[0].task_id.0)
    });
    let made = made.collect();
    (sim, made)
}

/// Each undo needs the decision of the other one. The newer one goes first, and then the
/// older one starts on a branch without work of an old option.
#[test]
fn of_two_undos_that_wait_for_each_other_the_newer_one_goes_first() {
    let (mut sim, made) = replaced_one_after_the_other(&["D-1", "D-2"]);
    assert_eq!(made, [(3, 4), (5, 6)]);

    let of_d1 = goes_on_with(&mut sim, 3, "D-2");
    let of_d2 = goes_on_with(&mut sim, 5, "D-1");

    assert_eq!([of_d1, of_d2], [7, 8]);
    let waits = queued(None);
    assert_eq!(states(&sim, [7, 8]), [waits.clone(), RUNS]);
    assert_eq!(goes_before(&sim, 8), [TaskId(7)]);
    assert_eq!(goes_before(&sim, 7), []);
    assert_eq!(states(&sim, [4, 6]), [waits.clone(), waits.clone()]);

    finish(&mut sim, 8);
    assert_eq!(states(&sim, [7, 4, 6]), [RUNS, waits, RUNS]);
    finish(&mut sim, 7);
    assert_eq!(sim.task_state(4), RUNS);
}

/// The undo of D-1 needs D-2, that of D-2 needs D-3, and that of D-3 needs D-1.
#[test]
fn of_three_undos_in_a_ring_the_newest_goes_first_and_the_others_follow_one_by_one() {
    let (mut sim, made) = replaced_one_after_the_other(&["D-1", "D-2", "D-3"]);
    assert_eq!(made, [(4, 5), (6, 7), (8, 9)]);

    let ring = [(4, "D-2"), (6, "D-3"), (8, "D-1")];
    let ring = ring.map(|(n, id)| goes_on_with(&mut sim, n, id));

    assert_eq!(ring, [10, 11, 12]);
    let waits = queued(None);
    assert_eq!(states(&sim, ring), [waits.clone(), waits.clone(), RUNS]);
    assert_eq!(goes_before(&sim, 12), [TaskId(10)]);
    finish(&mut sim, 12);
    assert_eq!(states(&sim, ring), [waits, RUNS, DONE]);
    finish(&mut sim, 11);
    assert_eq!(states(&sim, ring), [RUNS, DONE, DONE]);
    finish(&mut sim, 10);
    assert_eq!(states(&sim, [5, 7, 9]), [RUNS, RUNS, RUNS]);
}

/// The undo of D-1 needs D-2 and the one of D-2 needs D-1, so the newer one goes before the
/// older one. The one of D-3 needs D-2 and waits for the newer one, and nothing waits for it.
#[test]
fn an_undo_outside_of_the_ring_waits_for_it() {
    let (mut sim, made) = replaced_one_after_the_other(&["D-1", "D-2", "D-3"]);
    assert_eq!(made, [(4, 5), (6, 7), (8, 9)]);
    let ring = [(4, "D-2"), (6, "D-1"), (8, "D-2")];

    let ring = ring.map(|(n, id)| goes_on_with(&mut sim, n, id));

    let waits = queued(None);
    assert_eq!(states(&sim, ring), [waits.clone(), RUNS, waits]);
    assert_eq!(goes_before(&sim, ring[2]), []);
}

/// D-5 redesigns the undo T-2 of option A of D-1. T-4 did that with option A, and option B
/// replaces it. T-5 undoes A of D-5, and so it brings the work for A of D-1 back. T-6 undoes
/// that once more, so it has to come last.
#[test]
fn an_undo_that_brings_older_work_back_goes_before_the_one_that_takes_it_away() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    asks_for_a_redesign(&mut sim, "D-5", 2, 7);
    redesigned(&mut sim, "D-5", (2, 7), &[row("r1")], &[row("s1")]);
    finish(&mut sim, 4);
    answer_b(&mut sim, "D-5");
    let end = "If this brings back work for an option that was replaced before, take that back \
               too, until nothing of a replaced option is left. Its tasks had to undo option \
               \"A\" of D-1, which another option replaced.";
    assert!(task_of(&sim, 5).text.ends_with(end));

    let last = goes_on_with(&mut sim, 5, "D-1");

    assert_eq!(last, 7);
    assert_eq!(states(&sim, [6, 7]), [queued(None), RUNS]);
    assert_eq!(goes_before(&sim, 7), [TaskId(6)]);
    finish(&mut sim, 7);
    assert_eq!(sim.task_state(6), RUNS);
}

/// T-9 has the undo of option A and a dep on T-8, which waits for the question D-2. That one
/// closes as D-1, so T-8 waits for T-9 now. T-8 would start on the work of option A, so T-9
/// goes first, without the work of its dep.
#[test]
fn an_undo_goes_before_its_dep_when_that_waits_for_the_undo() {
    let mut sim = with_default(&[row("r1")], &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    sim.input(from_nobody("D-2"));
    add(&mut sim, needing(8, &["D-2"]));
    asks_for_a_redesign(&mut sim, "D-5", 2, 7);
    redesigned(&mut sim, "D-5", (2, 7), &[entry_row("r1", &["T-8"])], &[]);
    assert_eq!(states(&sim, [8, 9]), [queued(None), queued(None)]);

    sim.input(superseded("D-2", "D-1"));

    assert_eq!(edges_of(&sim, 9), [done(8)]);
    assert_eq!(states(&sim, [8, 9]), [queued(None), RUNS]);
    assert_eq!(goes_before(&sim, 9), [TaskId(8)]);
    finish(&mut sim, 9);
    assert_eq!(sim.task_state(8), RUNS);
}

/// T-8 undoes the option of D-1 and has a dep on T-7, which comes to need D-1 and D-2. So T-8
/// goes before T-7. T-9 undoes the option of D-2, needs D-1 and waits for T-8, which waits
/// for nothing then. So no ring leads through T-9, although T-7 waits for it.
#[test]
fn a_wait_that_an_older_undo_lost_lets_no_newer_one_go() {
    let (mut sim, made) = replaced_one_after_the_other(&["D-1", "D-2"]);
    assert_eq!(made, [(3, 4), (5, 6)]);
    sim.input(from_nobody("D-3"));
    sim.input(from_nobody("D-4"));
    add(&mut sim, needing(7, &["D-3", "D-4"]));
    asks_for_a_redesign(&mut sim, "D-5", 3, 7);
    let a = [entry_row("r1", &["T-7"])];
    redesigned(&mut sim, "D-5", (3, 7), &a, &[]);
    assert_eq!(goes_on_with(&mut sim, 5, "D-1"), 9);
    sim.input(red::stop(StopScope::Hard));

    sim.input(superseded("D-3", "D-1"));
    sim.input(superseded("D-4", "D-2"));
    let waits = queued(None);
    let rows = [7, 8, 9];
    assert_eq!(
        states(&sim, rows),
        [waits.clone(), waits.clone(), waits.clone()]
    );
    assert_eq!(goes_before(&sim, 8), [TaskId(7)]);
    assert_eq!(goes_before(&sim, 9), []);

    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));
    assert_eq!(states(&sim, rows), [waits.clone(), RUNS, waits.clone()]);
    finish(&mut sim, 8);
    assert_eq!(states(&sim, rows), [waits, DONE, RUNS]);
    finish(&mut sim, 9);
    assert_eq!(states(&sim, rows), [RUNS, DONE, DONE]);
}

/// T-8 found that T-10 does its work, and T-10 needs D-1. So the dep of T-9 on T-8 goes to a
/// task that waits for T-9.
#[test]
fn an_undo_goes_before_a_task_that_took_the_work_of_its_dep_over() {
    let mut sim = with_default(&[row("r1")], &[]);
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    add(&mut sim, without_area(8));
    asks_for_a_redesign(&mut sim, "D-5", 2, 7);
    redesigned(&mut sim, "D-5", (2, 7), &[entry_row("r1", &["T-8"])], &[]);
    add(&mut sim, needing(10, &["D-1"]));
    assert_eq!(sim.task_state(9), queued(None));

    ends_as_a_duplicate(&mut sim, 8, 10);

    assert_eq!(edges_of(&sim, 9), [done(10)]);
    assert_eq!(states(&sim, [9, 10]), [RUNS, queued(None)]);
    assert_eq!(goes_before(&sim, 9), [TaskId(10)]);
}

/// D-5 gave the undo T-2 to T-10. T-9 needs D-1 and so it waits for T-10. The second draft
/// of D-5 names T-9 as a dep, which would come round to the undo again.
#[test]
fn no_draft_names_a_dep_that_waits_for_the_undo_which_the_draft_is_about() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");
    asks_for_a_redesign(&mut sim, "D-5", 2, 7);
    add(&mut sim, needing(9, &["D-1"]));
    let with_dep = |option: &str, deps: &[&str]| {
        let options = [
            full_option("A", "easy", &[row_of("r1", &[])]),
            full_option(option, "easy", &[row_of("r1", deps)]),
        ];
        json!({"entry": entry_of(&options)})
    };
    draft(&mut sim, "D-5", 1, &with_dep("B", &[]));
    sim.input(defaulted("D-5", 1, "A"));
    show_closed(&mut sim, 7);
    assert_eq!(sim.task_state(2), finished_by(10));
    assert_eq!(sim.task_state(9), queued(None));
    // As a steer leaves it, which no command does to a default yet.
    let decision = sim.state.decisions.get_mut(&"D-5".into()).unwrap();
    decision.state = DecisionState::Open;
    decision.drafts_ordered = 2;
    sim.tick();

    let decisions = draft(&mut sim, "D-5", 2, &with_dep("C", &["T-9"]));

    let why = "option C, row r1: the dep \"T-9\" is the task that this redesign replaces, or waits \
               for it: that task closes once an option is chosen, and its work goes to the rows of \
               the option";
    assert_eq!(refused(&decisions), Some(why));
}

/// T-1 still runs with option A, so no drop of it is taken yet.
#[test]
fn an_undo_that_waits_for_a_run_says_so() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    answer_b(&mut sim, "D-1");
    assert_eq!(states(&sim, [1, 2]), [RUNS, queued(None)]);

    assert_eq!(
        why_not(&sim, &remove_dep(2, 1)),
        "T-2 waits for T-1, and no command removes that. T-1 worked for option \"A\" of D-1, which \
         another option replaced, so no new run of it starts. T-1 has a live attempt: wait for \
         the end of its run"
    );
}

/// Pull request 7 of T-1 has a conflict after option B replaced the one of T-1, and the undo
/// waits for it. Each run of its repair dies. What the core says of that ends the wait.
#[test]
fn an_undo_waits_for_the_repair_of_an_old_row_and_a_person_can_end_that() {
    let mut sim = t1_runs_with_a(needing(1, &["D-1"]), &[]);
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    red::show(&mut sim, HEAD, |shown| {
        shown.mergeable = Mergeable::Conflicting;
    });
    assert!(task_of(&sim, 4).fix_of.is_some());

    for _ in 0..=knobs::RELAUNCH_MAX {
        let at = sim.current(4);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }

    let reason = BlockedReason::RelaunchCap;
    let blocked = TaskState::Blocked { reason };
    assert_eq!(states(&sim, [1, 2, 4]), [RUNS, queued(None), blocked]);
    let way_out = "T-1 worked for option \"A\" of D-1, which another option replaced, so no new \
                   run of it starts. Close acme/widgets#7 on GitHub, and the core then drops T-1";
    assert!(told(&sim, AlertKind::PrConflict).ends_with(way_out));
    assert_eq!(
        why_not(&sim, &remove_dep(2, 1)),
        format!("T-2 waits for T-1, and no command removes that. {way_out}")
    );
    assert_eq!(admitted(&sim.state, &unstick(4, "again")), Ok(()));

    show_closed(&mut sim, 7);

    assert_eq!(states(&sim, [1, 2]), [replaced("D-1"), RUNS]);
}
