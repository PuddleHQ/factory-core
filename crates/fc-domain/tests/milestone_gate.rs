//! Flow 4 §2 and §3 for goals: a row waits until its milestone has started, the order has the
//! place of the milestone, and no row waits in silence for a later milestone than the one it
//! keeps (F4-J22).
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::goals::*;
use common::replaced::{answer_b, copies, default_a, finish, finish_with, needing};
use common::*;
use fc_domain::binding::*;
use fc_domain::goal::MilestoneState;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;
use std::collections::BTreeSet;

const A: &str = "src/a.rs";
const B: &str = "src/b.rs";

/// M-1 to M-3 with GL-1 to GL-3, each goal in the milestone of its number, and GL-4 in M-1,
/// which is active.
fn planned(sim: &mut Sim) {
    for n in 1..=3 {
        sim.input(EventBody::MilestoneCreated(milestone(n, None)));
    }
    for n in 1..=3 {
        sim.input(EventBody::GoalCreated(goal(n, n, &["it works"])));
    }
    sim.input(EventBody::GoalCreated(goal(4, 1, &["it works"])));
}

fn board() -> Sim {
    let mut sim = Sim::ready();
    planned(&mut sim);
    sim
}

fn slots(sim: &mut Sim, slots: u32) {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host));
}

/// Row `n` of GL-`goal`, or of the maintenance lane, that waits for `deps`. Only a file that a
/// test gives it can hold it.
fn row(n: u64, goal: Option<u64>, deps: &[u64]) -> TaskCreated {
    TaskCreated {
        goal: goal.map(GoalId),
        deps: deps.iter().map(|n| Edge::done(TaskId(*n))).collect(),
        ..without_area(n)
    }
}

fn with_files(files: &[&str], row: TaskCreated) -> TaskCreated {
    let files = files.iter().map(ToString::to_string).collect();
    let area = String::new();
    TaskCreated {
        footprint: Footprint { files, area },
        ..row
    }
}

fn add(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row))
}

/// The answer to `core task add`.
fn verdict(sim: &Sim, row: TaskCreated) -> String {
    match sim.state.admit(&EventBody::TaskCreated(row)) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

fn waits_for_milestone(goal: u64, milestone: u64) -> Binding {
    Binding::Milestone {
        goal_id: GoalId(goal),
        milestone_id: MilestoneId(milestone),
    }
}

/// What the alerts of F4-J22 say, with the row of each.
fn alerts(sim: &Sim) -> Vec<(u64, &str)> {
    let alerts = sim.state.alerts.iter();
    let of_kind = alerts.filter(|alert| alert.kind == AlertKind::DepLaterMilestone);
    of_kind
        .map(|alert| {
            let row = sim.state.tasks.keys().find(|id| {
                let task_id = **id;
                alert.subject == Subject::Task { task_id }
            });
            (row.unwrap().0, alert.detail.as_str())
        })
        .collect()
}

fn stuck_rows(sim: &Sim) -> Vec<u64> {
    alerts(sim).into_iter().map(|(row, _)| row).collect()
}

/// Puts row `n` in state `to`, for an end that no rule gives it here.
fn put(sim: &mut Sim, n: u64, to: TaskState) -> Vec<EventBody> {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold))
}

/// The driver moves the goal.
fn move_goal(sim: &mut Sim, goal: u64, milestone: u64) {
    let milestone = Some(MilestoneId(milestone));
    let moved = GoalChanged {
        milestone,
        ..goal_changed(goal)
    };
    sim.input(EventBody::GoalChanged(moved));
}

fn is_running(sim: &Sim, n: u64) -> bool {
    sim.task_state(n) == TaskState::Running
}

/// Pull request `number` of T-`n` is open and changes `files`.
fn open_pr_with(sim: &mut Sim, n: u64, number: u64, files: &[&str], ci: Option<Conclusion>) {
    let at = sim.current(n);
    sim.start(at);
    open_pr_of(sim, n, number, files, ci);
}

/// The same for a run that is at work.
fn open_pr_of(sim: &mut Sim, n: u64, number: u64, files: &[&str], ci: Option<Conclusion>) {
    let at = sim.current(n);
    let branch = format!("task/T-{n}");
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": HEAD},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    sim.input(result(at, payload, Some(attestation(&branch, HEAD))));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: REPO.into(),
        number,
        head_sha: HEAD.into(),
    }));
    let mut seen = observation(HEAD, ci);
    seen.pr = number;
    seen.changed_files = Some(files.iter().map(ToString::to_string).collect());
    sim.input(observed(seen));
}

/// T-`n` is `queued` again, and its pull request `number` is still open.
fn dies_with_an_open_pr(sim: &mut Sim, n: u64, number: u64, files: &[&str]) {
    open_pr_with(sim, n, number, files, STOPPED);
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "again".into(),
        surgery_id: None,
    }));
    let at = sim.current(n);
    sim.start(at);
    sim.input(death(at, Cause::Network));
}

// ---------- the filter ----------

#[test]
fn a_row_of_a_later_milestone_waits_beside_a_free_host_and_launches_with_its_milestone() {
    let mut sim = board();
    let mut of_later = row(1, Some(2), &[]);
    of_later.priority = Priority::P1;
    let mut maintenance = row(2, None, &[]);
    maintenance.priority = Priority::P3;

    let on_add = add(&mut sim, of_later);
    let on_tick = sim.tick();
    add(&mut sim, maintenance);
    add(&mut sim, row(3, Some(1), &[]));

    assert_eq!(on_add, [row_held(1, waits_for_milestone(2, 2))]);
    assert_eq!(on_tick, []);
    assert_eq!([1, 2, 3].map(|n| is_running(&sim, n)), [false, true, true]);

    let on_done = sim.input(milestone_done(1));

    assert_eq!(names(&on_done)[0], "milestone.state_changed");
    assert!(is_running(&sim, 1));
    assert!(!names(&on_done).contains(&"queue.held"));
}

#[test]
fn no_priority_takes_a_row_past_its_milestone() {
    let mut sim = board();
    let mut urgent = row(1, Some(3), &[]);
    urgent.priority = Priority::P0;
    add(&mut sim, urgent);

    assert_eq!(
        sim.state.tasks[&TaskId(1)].held.as_ref().unwrap().binding,
        waits_for_milestone(3, 3)
    );
    sim.input(milestone_done(1));
    assert!(!is_running(&sim, 1));
    sim.input(milestone_done(2));
    assert!(is_running(&sim, 1));
}

#[test]
fn a_dep_is_named_before_the_milestone() {
    let mut sim = board();
    sim.start_row(row(1, None, &[]));
    let on_add = add(&mut sim, row(2, Some(2), &[1]));
    let payload = worker_payload(&json!({"outcome": "finish"}));
    let on_finish = sim.input(result(sim.current(1), payload, None));

    let deps = Binding::Deps {
        tasks: [TaskId(1)].into(),
    };
    assert_eq!(on_add, [row_held(2, deps)]);
    assert!(on_finish.contains(&row_held(2, waits_for_milestone(2, 2))));
    sim.assert_replays();
}

/// A person has to answer a decision, and the other wait ends by itself.
#[test]
fn a_decision_is_named_before_the_milestone() {
    let mut sim = board();
    sim.input(decisions::raised("D-1"));
    let mut both = row(1, Some(2), &[]);
    both.needs = vec!["D-1".into()];

    add(&mut sim, both);

    assert_eq!(
        sim.state.tasks[&TaskId(1)].held.as_ref().unwrap().binding,
        Binding::Needs {
            decisions: ["D-1".into()].into()
        }
    );
}

#[test]
fn a_row_of_a_milestone_that_is_done_launches() {
    let mut sim = board();
    slots(&mut sim, 0);
    add(&mut sim, row(1, Some(1), &[]));
    sim.input(milestone_done(1));

    slots(&mut sim, 4);

    assert!(is_running(&sim, 1));
}

/// Nobody knows when a milestone ends, so the factory asks for input after 2 h.
#[test]
fn a_queue_of_later_milestones_is_a_shortage_and_raises_idle() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));

    let board = Board::of(&sim.state);
    assert!(board.queue_is_dry());
    assert_eq!(sim.state.queue_view().stopped_by, None);
    sim.wait(Span::mins(119));
    assert_eq!(sim.state.alerts, []);
    sim.wait(Span::mins(2));

    let [alert] = &sim.state.alerts[..] else {
        panic!("{:?}", sim.state.alerts);
    };
    assert_eq!(alert.kind, AlertKind::Idle);
    assert!(alert.detail.ends_with(": shortage"), "{}", alert.detail);
    sim.assert_replays();
}

/// T-1 of M-1 waits for a start that the pace allows at a known time. T-2 waits for M-2, and that
/// comes after T-1. A last row waits for more than time.
#[test]
fn a_later_milestone_raises_no_idle_while_the_current_one_goes_on_by_itself() {
    let raises_idle = |milestones: &[u64], last: Option<TaskCreated>| {
        let mut sim = Sim::ready_with(config(Some(POOL)));
        planned(&mut sim);
        sim.input(sample(20, 80, sim.clock));
        for (n, milestone) in (1..).zip(milestones) {
            add(&mut sim, row(n, Some(*milestone), &[]));
        }
        if let Some(last) = last {
            if !last.needs.is_empty() {
                sim.input(decisions::raised("D-1"));
            }
            add(&mut sim, last);
        }
        for _ in 0..30 {
            sim.wait(Span::mins(5));
            sim.input(sample(20, 80, sim.clock));
        }
        assert!(sim.state.jobs.values().all(|job| job.attempts.is_empty()));
        let mut alerts = sim.state.alerts.iter();
        alerts.any(|alert| alert.kind == AlertKind::Idle)
    };

    assert!(!raises_idle(&[1], None));
    assert!(!raises_idle(&[1, 2, 3], None));
    assert!(raises_idle(&[2, 3], None));
    let mut needs_an_answer = row(9, Some(1), &[]);
    needs_an_answer.needs = vec!["D-1".into()];
    assert!(raises_idle(&[1, 2], Some(needs_an_answer)));
    // It waits for T-2, and M-2 waits for it. That T-1 goes on does not help.
    assert!(raises_idle(&[1, 2], Some(row(9, Some(1), &[2]))));
}

/// T-1 is of a goal that moves to M-2 while its pull request is open.
#[test]
fn a_repair_of_an_open_pull_request_waits_for_no_milestone() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[]));
    open_pr_with(&mut sim, 1, 7, &[A], None);
    move_goal(&mut sim, 1, 2);
    add(&mut sim, row(2, Some(4), &[1]));

    let mut red = observation(HEAD, Some(Conclusion::Failure));
    red.changed_files = Some(vec![A.into()]);
    sim.input(observed(red));

    let repair = &sim.state.tasks[&TaskId(3)];
    assert_eq!(repair.fix_of.as_ref().unwrap().task_id, TaskId(1));
    assert_eq!(
        (repair.goal, repair.priority),
        (Some(GoalId(1)), Priority::P0)
    );
    assert!(is_running(&sim, 3));

    // It waits out its backoff, and nothing else holds it. T-2 waits for work that can land.
    let at = sim.current(3);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    add(&mut sim, row(4, Some(4), &[3]));
    assert!(!is_running(&sim, 3));
    assert_eq!(stuck_rows(&sim), [0; 0]);
    sim.wait(Span::mins(20));
    assert!(is_running(&sim, 3));

    // The owner is back in the queue without a pull request, so it waits for M-2 now.
    let mut closed = observation(HEAD, Some(Conclusion::Failure));
    closed.state = PrState::Closed;
    closed.observed_at = sim.clock;
    sim.input(observed(closed));
    assert_eq!(
        sim.state.tasks[&TaskId(1)].held.as_ref().unwrap().binding,
        waits_for_milestone(1, 2)
    );
    assert!(stuck_rows(&sim).contains(&2));
}

// ---------- the order ----------

/// The rows of `core queue`, from the first.
fn queue(sim: &Sim) -> Vec<u64> {
    let view = sim.state.queue_view();
    let rows = view.queue.iter().map(|line| match line.held.waiter() {
        Waiter::Task { task_id } => task_id.0,
        Waiter::Job { job_id } => job_id.0,
    });
    rows.collect()
}

fn at_priority(priority: Priority, row: TaskCreated) -> TaskCreated {
    TaskCreated { priority, ..row }
}

#[test]
fn the_place_of_the_milestone_goes_before_the_priority_and_behind_p0() {
    use Priority::{P0, P1, P2, P3};
    let mut sim = board();
    slots(&mut sim, 0);
    let rows = [
        (Some(3), P1),
        (Some(2), P1),
        (Some(1), P3),
        // Maintenance has the place of M-1.
        (None, P2),
        (Some(1), P1),
        (Some(3), P0),
        (None, P0),
        (Some(2), P2),
    ];
    for (n, (goal, priority)) in (1..).zip(rows) {
        add(&mut sim, at_priority(priority, row(n, goal, &[])));
    }
    // T-7 is maintenance, so its goal does not count as not started.
    assert_eq!(queue(&sim), [7, 6, 5, 4, 3, 2, 8, 1]);

    sim.input(milestone_done(1));
    assert_eq!(queue(&sim), [7, 6, 5, 3, 2, 4, 8, 1]);
}

/// Without a current milestone every goal is of one before.
#[test]
fn maintenance_goes_behind_the_goals_once_every_milestone_is_done() {
    let mut sim = board();
    slots(&mut sim, 0);
    add(&mut sim, row(1, None, &[]));
    add(&mut sim, row(2, Some(3), &[]));
    assert_eq!(queue(&sim), [1, 2]);

    for n in 1..=3 {
        sim.input(milestone_done(n));
    }
    assert_eq!(queue(&sim), [2, 1]);
}

/// M-1 is done, and the place of a P0 row says nothing. T-1 and T-3 are maintenance.
#[test]
fn p0_work_and_what_it_waits_for_go_by_age_whatever_their_milestone() {
    use Priority::{P0, P2};
    for priority in [P0, P2] {
        let mut sim = board();
        let runs = [(1, None), (2, Some(1))]
            .map(|(n, goal)| sim.start_row(at_priority(priority, row(n, goal, &[]))));
        for at in runs {
            sim.input(death(at, Cause::Network));
        }
        slots(&mut sim, 0);
        add(&mut sim, at_priority(P0, row(3, None, &[1, 2])));
        sim.input(milestone_done(1));

        let of_the_two: Vec<u64> = queue(&sim).into_iter().filter(|n| *n < 3).collect();

        assert_eq!(of_the_two, [1, 2], "{priority:?}");
    }
}

/// T-2 cannot start before M-3 does, so nothing is gained when T-1 goes past T-4.
#[test]
fn a_p0_row_of_a_later_milestone_lifts_nothing_that_it_waits_for() {
    for (goal, first) in [(Some(1), 1), (Some(3), 4)] {
        let mut sim = board();
        let at = sim.start_row(at_priority(Priority::P3, row(1, None, &[])));
        sim.input(death(at, Cause::Network));
        slots(&mut sim, 0);
        add(&mut sim, at_priority(Priority::P0, row(2, goal, &[1])));
        add(&mut sim, at_priority(Priority::P1, row(4, Some(4), &[])));

        let of_the_two: Vec<u64> = queue(&sim).into_iter().filter(|n| *n != 2).collect();

        assert_eq!(of_the_two, [first, 5 - first], "{goal:?}");
    }
}

/// Pull request 7 of T-1 is open, and its goal moves to a later milestone. T-2 of M-1 wants a
/// file that it holds, and T-3 is maintenance.
#[test]
fn a_review_never_goes_behind_the_current_milestone() {
    for moves in [false, true] {
        let mut sim = Sim::ready_with(config_with_complex(None));
        planned(&mut sim);
        sim.input(requiring(&["ci", "review"]));
        add(&mut sim, with_files(&[A], row(1, Some(1), &[])));
        let at = sim.current(1);
        sim.start(at);
        sim.input(finish_with_branch(at, HEAD));
        slots(&mut sim, 0);
        sim.input(pr_opened(7, HEAD));
        let mut green = observation(HEAD, Some(Conclusion::Success));
        green.changed_files = Some(vec![A.into()]);
        sim.input(observed(green));
        if moves {
            move_goal(&mut sim, 1, 3);
        }
        let waits = with_files(&[A], row(2, Some(4), &[]));
        add(&mut sim, at_priority(Priority::P1, waits));
        add(&mut sim, at_priority(Priority::P3, row(3, None, &[])));

        let (review, _) = active_review(&sim, 7).unwrap();
        assert_eq!(queue(&sim), [2, review, 3], "{moves}");
    }
}

/// A review of work for the goal before the current one goes before the maintenance work, as
/// its row does. M-1 is done, and somebody moved no row of it.
#[test]
fn a_review_keeps_a_place_before_the_current_milestone() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    planned(&mut sim);
    sim.input(requiring(&["ci", "review"]));
    let at = sim.start_row(row(1, Some(1), &[]));
    sim.input(finish_with_branch(at, HEAD));
    slots(&mut sim, 0);
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Success))));
    add(&mut sim, at_priority(Priority::P1, row(2, None, &[])));
    let (review, _) = active_review(&sim, 7).unwrap();
    assert_eq!(queue(&sim), [2, review]);

    sim.input(milestone_done(1));

    assert_eq!(queue(&sim), [review, 2]);
}

/// The repair T-2 of T-1 has a lower priority from a person, and then the goal of both moves.
/// T-3 is maintenance, and T-4 is of M-2, as the repair is.
#[test]
fn a_repair_with_a_lower_priority_never_goes_behind_the_current_milestone() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[]));
    open_pr_with(&mut sim, 1, 7, &[A], None);
    slots(&mut sim, 0);
    let mut red = observation(HEAD, Some(Conclusion::Failure));
    red.changed_files = Some(vec![A.into()]);
    sim.input(observed(red));
    assert!(sim.state.tasks[&TaskId(2)].fix_of.is_some());
    sim.input(EventBody::TaskPriorityChanged(TaskPriorityChanged {
        task_id: TaskId(2),
        from: Priority::P0,
        to: Priority::P3,
    }));
    add(&mut sim, at_priority(Priority::P3, row(3, None, &[])));
    add(&mut sim, at_priority(Priority::P1, row(4, Some(2), &[])));
    assert_eq!(queue(&sim), [2, 3, 4]);

    move_goal(&mut sim, 1, 2);
    assert_eq!(queue(&sim), [2, 3, 4]);

    // Its own milestone ends, and it keeps the place before the current one.
    move_goal(&mut sim, 1, 1);
    sim.input(milestone_done(1));
    assert_eq!(queue(&sim), [2, 4, 3]);
}

/// A job that belongs to no row goes with the maintenance work.
#[test]
fn a_job_without_a_row_has_the_place_of_the_current_milestone() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    planned(&mut sim);
    slots(&mut sim, 0);
    add(&mut sim, at_priority(Priority::P1, row(1, Some(2), &[])));
    add(&mut sim, at_priority(Priority::P3, row(2, Some(1), &[])));
    let (job, _) = place_review_as(&mut sim, head(7, HEAD), Some(Priority::P2));

    assert_eq!(queue(&sim), [job, 2, 1]);
    sim.input(milestone_done(1));
    assert_eq!(queue(&sim), [2, 1, job]);
}

#[test]
fn work_on_a_started_goal_goes_first_at_its_priority() {
    let mut sim = board();
    // A launch counts, whatever became of it.
    let at = sim.start_row(row(1, Some(4), &[]));
    sim.input(death(at, Cause::Network));
    slots(&mut sim, 0);
    add(&mut sim, row(2, Some(1), &[]));
    add(&mut sim, row(3, None, &[]));
    add(&mut sim, row(4, Some(4), &[]));
    add(&mut sim, at_priority(Priority::P1, row(5, Some(1), &[])));

    assert_eq!(queue(&sim), [5, 1, 3, 4, 2]);
    sim.assert_replays();
}

/// The class of the rows has 5 short runs. Small work outranks every goal.
#[test]
fn small_work_has_no_place_of_a_milestone() {
    let mut sim = board();
    let small = |n: u64, priority| {
        let mut row = at_priority(priority, row(n, None, &[]));
        row.footprint.area = "ui".into();
        row
    };
    for n in 1..=5 {
        let at = sim.start_row(small(n, Priority::P2));
        let payload = worker_payload(&json!({"outcome": "finish"}));
        sim.input(result(at, payload, None));
    }
    sim.input(milestone_done(1));
    slots(&mut sim, 0);
    add(&mut sim, at_priority(Priority::P1, row(6, Some(2), &[])));
    add(&mut sim, small(7, Priority::P3));

    assert_eq!(queue(&sim), [7, 6]);
}

// ---------- the refusal ----------

#[test]
fn a_task_that_would_wait_for_a_later_milestone_is_refused() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    add(&mut sim, row(2, None, &[1]));
    add(&mut sim, row(3, Some(3), &[]));

    assert_eq!(
        verdict(&sim, row(4, Some(1), &[1])),
        "T-4 would never start: it waits for T-1. T-1 is of M-2, which cannot start before M-1 is \
         done, and M-1 cannot be done before T-4 is. Leave out the dep on T-1, or use a goal of M-2"
    );
    assert_eq!(
        verdict(&sim, row(4, Some(1), &[2])),
        "T-4 would never start: it waits for T-2, and through T-2 for T-1. T-1 is of M-2, which \
         cannot start before M-1 is done, and M-1 cannot be done before T-4 is. Leave out the dep \
         on T-2, or use a goal of M-2"
    );
    // The nearest one is named, and both deps have to go. In M-2 the task would wait for T-3.
    assert_eq!(
        verdict(&sim, row(4, Some(1), &[2, 3])),
        "T-4 would never start: it waits for T-3. T-3 is of M-3, which cannot start before M-1 is \
         done, and M-1 cannot be done before T-4 is. Leave out the dep on T-2, T-3, or use a goal \
         of M-3"
    );
    // Both are pending, and M-3 is still behind M-2.
    assert_eq!(
        verdict(&sim, row(4, Some(2), &[3])),
        "T-4 would never start: it waits for T-3. T-3 is of M-3, which cannot start before M-2 is \
         done, and M-2 cannot be done before T-4 is. Leave out the dep on T-3, or use a goal of M-3"
    );

    assert_eq!(verdict(&sim, row(4, None, &[1])), "admitted");
    assert_eq!(verdict(&sim, row(4, Some(2), &[1, 2])), "admitted");
    assert_eq!(verdict(&sim, row(4, Some(3), &[1, 2, 3])), "admitted");
    assert_eq!(verdict(&sim, row(4, Some(1), &[])), "admitted");

    // A dep on a task of the current milestone does no harm, so it is not named.
    add(&mut sim, row(4, Some(1), &[]));
    let one_is_bad = verdict(&sim, row(5, Some(1), &[4, 1]));
    let way_out = " Leave out the dep on T-1, or use a goal of M-2";
    assert!(one_is_bad.ends_with(way_out), "{one_is_bad}");
}

/// T-1 is of M-2 and T-2 of M-3, and T-3 waits for T-2. In M-2 the task would wait for M-3.
#[test]
fn the_refusal_names_the_last_milestone_behind_the_deps() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    add(&mut sim, row(2, Some(3), &[]));
    add(&mut sim, row(3, None, &[2]));

    for deps in [[1, 2], [1, 3]] {
        for goal in [1, 2] {
            let why = verdict(&sim, row(4, Some(goal), &deps));
            assert!(why.ends_with(", or use a goal of M-3"), "{why}");
        }
        assert_eq!(verdict(&sim, row(4, Some(3), &deps)), "admitted");
    }
}

/// Only an unstarted row waits for its milestone.
#[test]
fn a_task_may_wait_for_one_of_a_later_milestone_that_runs_or_has_ended() {
    let mut sim = board();
    add(&mut sim, row(1, Some(1), &[]));
    move_goal(&mut sim, 1, 2);
    let after = |sim: &mut Sim, state: Option<TaskState>| {
        if let Some(state) = state {
            put(sim, 1, state);
        }
        verdict(sim, row(2, Some(4), &[1]))
    };
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(after(&mut sim, None), "admitted");
    assert!(after(&mut sim, Some(blocked)).starts_with("T-2 would never start"));
    // `dep-dropped` tells of the first of these, and the other is met.
    let dropped = TaskState::Dropped {
        reason: DropReason::User,
    };
    assert_eq!(after(&mut sim, Some(dropped)), "admitted");
    let done = TaskState::Done { finished_by: None };
    assert_eq!(after(&mut sim, Some(done)), "admitted");
}

/// The edge goes to the task that has the work now, so the refusal looks there: T-3 was dropped
/// as a duplicate of T-2, whose work goes on in T-1.
#[test]
fn a_dep_on_a_task_that_handed_its_work_on_is_followed_to_the_end() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    add(&mut sim, row(2, None, &[]));
    add(&mut sim, row(3, None, &[]));
    let finished_by = Some(TaskId(1));
    put(&mut sim, 2, TaskState::Done { finished_by });
    put(&mut sim, 3, duplicate_of(2));

    assert_eq!(
        verdict(&sim, row(4, Some(1), &[3])),
        "T-4 would never start: it waits for T-1. T-1 is of M-2, which cannot start before M-1 is \
         done, and M-1 cannot be done before T-4 is. T-1 has the work of T-3 now. Leave out the \
         dep on T-3, or use a goal of M-2"
    );

    // T-5 and T-6 each hand their work to the other, so nobody has it.
    add(&mut sim, row(4, None, &[]));
    add(&mut sim, row(5, None, &[]));
    add(&mut sim, row(6, None, &[]));
    put(&mut sim, 5, duplicate_of(6));
    put(&mut sim, 6, duplicate_of(5));
    assert_eq!(verdict(&sim, row(7, Some(1), &[5])), "admitted");
}

// ---------- the alert ----------

/// Issue 27: a worker finds that its task is a duplicate of one of a later milestone.
#[test]
fn an_edge_that_moves_to_a_later_milestone_raises_an_alert_until_somebody_removes_it() {
    let mut sim = board();
    sim.start_row(row(1, None, &[]));
    add(&mut sim, row(2, Some(2), &[]));
    add(&mut sim, row(3, Some(1), &[1]));
    add(&mut sim, row(4, Some(1), &[3]));
    add(&mut sim, row(5, None, &[1]));
    assert_eq!(stuck_rows(&sim), [0; 0]);

    let hold = json!({"reason": "duplicate", "of_task": "T-2"});
    let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
    sim.input(result(sim.current(1), payload, None));

    // T-5 is maintenance, and only waits.
    assert_eq!(
        alerts(&sim),
        [
            (
                3,
                "it waits for T-2. T-2 is of M-2, which cannot start before M-1 is done, and M-1 \
                 cannot be done before T-3 is. What ends the wait: `core task remove-dep T-3 T-2`, \
                 both goals in one milestone, or a `core task drop` of one of the tasks"
            ),
            (
                4,
                "it waits for T-3, and through T-3 for T-2. T-2 is of M-2, which cannot start \
                 before M-1 is done, and M-1 cannot be done before T-4 is. What ends the wait: \
                 `core task remove-dep T-4 T-3`, both goals in one milestone, or a `core task \
                 drop` of one of the tasks"
            ),
        ]
    );
    assert_eq!(sim.tick(), []);

    sim.input(EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(3),
        dep: TaskId(2),
        to: vec![],
        cause: DepCause::Removed,
    }));

    assert_eq!(alerts(&sim), []);
    assert!(is_running(&sim, 3));
    sim.assert_replays();
}

/// T-4 undoes option A of D-1, and leaves a part to T-6, which builds on T-2 of M-2. T-3 of M-1
/// needs D-1, so it waits for that part, and no command takes that wait away.
#[test]
fn a_row_that_waits_for_an_undo_behind_a_later_milestone_raises_the_alert() {
    let mut sim = board();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    add(&mut sim, needing(1, &["D-1"]));
    finish(&mut sim, 1);
    add(&mut sim, row(2, Some(2), &[]));
    let first = row(3, Some(1), &[]);
    let needs = vec!["D-1".into()];
    sim.input(red::stop(StopScope::Hard));
    add(&mut sim, TaskCreated { needs, ..first });
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(5, 1)]);
    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));
    assert_eq!(stuck_rows(&sim), [0; 0]);

    let part = json!({"name": "drop the table", "text": "", "required_tags": [],
        "footprint": {"files": [], "area": ""}, "deps": ["T-2"]});
    finish_with(
        &mut sim,
        4,
        &json!({"outcome": "finish", "follow_ups": [part]}),
    );

    assert_eq!(
        alerts(&sim),
        [(
            3,
            "it waits for T-6, and through T-6 for T-2. T-2 is of M-2, which cannot start before \
             M-1 is done, and M-1 cannot be done before T-3 is. What ends the wait: both goals in \
             one milestone, or a `core task drop` of one of the tasks"
        )]
    );
}

/// The core made the edge, and no command removes it.
#[test]
fn the_alert_on_an_edge_of_the_core_names_no_command_that_removes_it() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    let mut undone = row(2, Some(1), &[]);
    undone.deps = vec![Edge {
        task_id: TaskId(1),
        until: Until::Ended,
    }];
    add(&mut sim, undone);

    assert_eq!(
        alerts(&sim),
        [(
            2,
            "it waits for T-1. T-1 is of M-2, which cannot start before M-1 is done, and M-1 \
             cannot be done before T-2 is. What ends the wait: both goals in one milestone, or a \
             `core task drop` of one of the tasks"
        )]
    );
}

/// T-6 to T-8 wait for T-3 to T-5, which each wait for T-2 of M-2. T-3 is dropped, T-4 is done
/// and T-5 is blocked. The alert `dep-dropped` tells of T-6.
#[test]
fn a_chain_ends_at_a_dropped_or_done_task_and_goes_on_through_a_blocked_one() {
    let mut sim = board();
    slots(&mut sim, 0);
    add(&mut sim, row(1, None, &[]));
    add(&mut sim, row(2, Some(2), &[]));
    add(&mut sim, row(3, None, &[2]));
    add(&mut sim, row(4, None, &[2]));
    add(&mut sim, row(5, None, &[2]));
    for (n, dep) in [(6, 3), (7, 4), (8, 5)] {
        add(&mut sim, row(n, Some(1), &[dep]));
    }
    assert_eq!(stuck_rows(&sim), [6, 7, 8]);

    let reason = DropReason::User;
    put(&mut sim, 3, TaskState::Dropped { reason });
    assert_eq!(stuck_rows(&sim), [7, 8]);
    put(&mut sim, 4, TaskState::Done { finished_by: None });
    assert_eq!(stuck_rows(&sim), [8]);
    let reason = BlockedReason::RelaunchCap;
    put(&mut sim, 5, TaskState::Blocked { reason });
    assert_eq!(stuck_rows(&sim), [8]);
    let lost = sim.state.alerts.iter();
    let lost = lost.filter(|alert| alert.kind == AlertKind::DepDropped);
    let of_row = Subject::Task { task_id: TaskId(6) };
    assert_eq!(lost.map(|it| &it.subject).collect::<Vec<_>>(), [&of_row]);
}

/// T-1 died with an open pull request, and its goal moved to M-2.
#[test]
fn a_file_that_a_row_of_a_later_milestone_holds_is_accepted_and_raises_the_alert() {
    let mut sim = board();
    add(&mut sim, with_files(&["docs/**"], row(1, Some(1), &[])));
    add(&mut sim, with_files(&[A], row(2, None, &[])));
    dies_with_an_open_pr(&mut sim, 1, 7, &[A, B]);
    let wants = with_files(&[A, B], row(3, Some(4), &[]));
    assert_eq!(verdict(&sim, wants.clone()), "admitted");
    add(&mut sim, wants);
    assert_eq!(stuck_rows(&sim), [0; 0]);

    move_goal(&mut sim, 1, 2);
    let through_a_file = row(4, Some(4), &[3]);
    assert_eq!(verdict(&sim, through_a_file.clone()), "admitted");
    add(&mut sim, through_a_file);

    assert_eq!(
        alerts(&sim),
        [
            (
                3,
                "it waits for src/a.rs, which the pull request of T-1 holds. T-1 is of M-2, which \
                 cannot start before M-1 is done, and M-1 cannot be done before T-3 is. What ends \
                 the wait: both goals in one milestone, or a `core task drop` of one of the tasks"
            ),
            (
                4,
                "it waits for T-3, and through T-3 for T-1. T-1 is of M-2, which cannot start \
                 before M-1 is done, and M-1 cannot be done before T-4 is. What ends the wait: \
                 `core task remove-dep T-4 T-3`, both goals in one milestone, or a `core task \
                 drop` of one of the tasks"
            ),
        ]
    );

    move_goal(&mut sim, 1, 1);
    assert_eq!(alerts(&sim), []);
}

/// T-1 runs and names the file too, and the gate shows its lower number. T-3 waits for the pull
/// request of T-2 all the same.
#[test]
fn a_holder_that_runs_does_not_hide_one_of_a_later_milestone() {
    let mut sim = board();
    add(&mut sim, with_files(&[A], row(1, None, &[])));
    add(&mut sim, with_files(&["docs/**"], row(2, Some(1), &[])));
    dies_with_an_open_pr(&mut sim, 2, 7, &[A]);
    move_goal(&mut sim, 1, 2);
    add(&mut sim, with_files(&[A], row(3, Some(4), &[])));

    let held = sim.state.tasks[&TaskId(3)].held.as_ref().unwrap();
    assert!(matches!(
        held.binding,
        Binding::Overlap {
            task_id: TaskId(1),
            ..
        }
    ));
    assert_eq!(stuck_rows(&sim), [3]);
}

/// T-1 waits for T-3, which wants the file that the open pull request of T-1 holds. The
/// search ends, and finds T-2 behind the circle.
#[test]
fn a_circle_of_an_edge_and_a_file_ends_the_search() {
    let mut sim = board();
    add(&mut sim, with_files(&["docs/**"], row(1, Some(1), &[])));
    dies_with_an_open_pr(&mut sim, 1, 7, &[A]);
    add(&mut sim, row(2, Some(2), &[]));
    add(&mut sim, with_files(&[A], row(3, Some(4), &[])));
    // A running row can come to wait like this, and no command makes it for one that has started.
    let mut gets_a_dep = |on: u64| {
        let row = sim.state.tasks.get_mut(&TaskId(1)).unwrap();
        row.deps.insert(TaskId(on), Until::Done);
        sim.tick();
        stuck_rows(&sim)
    };

    assert_eq!(gets_a_dep(3), [0; 0]);
    assert_eq!(gets_a_dep(2), [1, 3]);
}

/// T-2 of M-1 waits for T-1 of M-2, and T-4 of M-2 for T-3 of M-3. M-2 starts in the pass that
/// ends M-1.
#[test]
fn a_milestone_that_starts_in_the_pass_ends_the_waits_for_it_in_that_pass() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    add(&mut sim, row(2, Some(1), &[1]));
    add(&mut sim, row(3, Some(3), &[]));
    add(&mut sim, row(4, Some(2), &[3]));
    assert_eq!(stuck_rows(&sim), [2, 4]);

    sim.input(milestone_done(1));

    // M-1 is over, so T-2 keeps nothing any more.
    assert!(is_running(&sim, 1));
    assert_eq!(stuck_rows(&sim), [4]);
    sim.input(milestone_done(2));
    assert!(is_running(&sim, 3));
    assert_eq!(stuck_rows(&sim), [0; 0]);
}

/// Room comes free in the pass in which M-1 is over, as at the end of its release run. T-2 is
/// maintenance and could launch before M-2 has started.
#[test]
fn a_milestone_starts_before_other_work_takes_the_room() {
    let mut sim = board();
    slots(&mut sim, 1);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: sim.clock + Span::secs(20),
        reason: "maintenance".into(),
    }));
    add(&mut sim, at_priority(Priority::P1, row(1, Some(2), &[])));
    add(&mut sim, at_priority(Priority::P3, row(2, None, &[])));
    sim.state.milestones[0].state = MilestoneState::Done;

    sim.advance(Span::secs(20)).tick();

    assert_eq!([1, 2].map(|n| is_running(&sim, n)), [true, false]);
}

/// T-4 waits for T-1 of M-2, and also for T-3, which waits for T-2 of M-2.
#[test]
fn the_alert_names_the_later_row_that_is_the_fewest_steps_away() {
    let mut sim = board();
    add(&mut sim, row(1, Some(2), &[]));
    add(&mut sim, row(2, Some(2), &[]));
    add(&mut sim, row(3, None, &[2]));
    add(&mut sim, row(4, Some(1), &[1, 3]));

    let [(4, told)] = alerts(&sim)[..] else {
        panic!("{:?}", alerts(&sim));
    };
    assert!(
        told.starts_with("it waits for T-1. T-1 is of M-2"),
        "{told}"
    );
}

/// Nothing waits for T-2 once M-1 is over, though T-1 of M-3 has not started.
#[test]
fn a_row_of_a_milestone_that_is_done_keeps_nothing() {
    let mut sim = board();
    add(&mut sim, row(1, Some(3), &[]));
    add(&mut sim, row(2, Some(1), &[1]));
    assert_eq!(stuck_rows(&sim), [2]);

    sim.input(milestone_done(1));

    assert!(!is_running(&sim, 1));
    assert_eq!(stuck_rows(&sim), [0; 0]);
}

/// T-1 is back in the queue, and its goal is of M-2 now. Its open pull request holds the file
/// that the repair of T-2 changes. No file holds a repair.
#[test]
fn a_repair_beside_a_file_of_a_later_milestone_raises_no_alert() {
    let mut sim = board();
    add(&mut sim, with_files(&["docs/**"], row(1, Some(1), &[])));
    dies_with_an_open_pr(&mut sim, 1, 7, &[A]);
    move_goal(&mut sim, 1, 2);
    sim.start_row(with_files(&[B], row(2, Some(4), &[])));
    open_pr_of(&mut sim, 2, 8, &[B], Some(Conclusion::Failure));
    let mut repairs = sim.state.tasks.values().filter(|row| row.fix_of.is_some());
    let repair = repairs.next().unwrap().task_id.0;
    let names_the_file = sim.state.tasks.get_mut(&TaskId(repair)).unwrap();
    names_the_file.footprint.files = vec![A.into()];
    let at = sim.current(repair);
    sim.start(at);

    sim.input(death(at, Cause::Network));

    assert!(matches!(sim.task_state(repair), TaskState::Queued { .. }));
    assert_eq!(stuck_rows(&sim), [0; 0]);
}

fn duplicate_of(n: u64) -> TaskState {
    TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(n) },
    }
}

/// Every row that keeps a milestone and from which `waits` lead to a held row of a later one,
/// by going through all of them again and again.
fn stuck_by_the_model(goals: &[Option<u64>], waits: &BTreeSet<(u64, u64)>) -> Vec<u64> {
    let rows = 1..=u64::try_from(goals.len()).unwrap();
    let goal = |n: u64| goals[usize::try_from(n - 1).unwrap()];
    let mut reaches = waits.clone();
    loop {
        let steps = reaches.iter().flat_map(|(from, by)| {
            let next = waits.iter().filter(move |(row, _)| row == by);
            next.map(|(_, to)| (*from, *to))
        });
        let more: BTreeSet<(u64, u64)> = steps.collect();
        let before = reaches.len();
        reaches.extend(more);
        if reaches.len() == before {
            break;
        }
    }
    let is_stuck = |n: &u64| {
        let of = goal(*n);
        let mut behind = reaches.iter().filter(|(from, _)| from == n);
        of.is_some() && behind.any(|(_, to)| goal(*to) > of)
    };
    rows.filter(is_stuck).collect()
}

/// The goal of a row has the number of its milestone.
#[test]
fn the_alerts_name_the_rows_that_a_plain_search_finds_on_random_boards() {
    let mut seen = [false; 2];
    for seed in 1..=300 {
        let mut dice = Dice(seed);
        let mut sim = board();
        slots(&mut sim, 0);
        let mut goals = Vec::new();
        let mut waits = BTreeSet::new();
        for n in 1..=12 {
            let of = match dice.below(6) {
                0 | 1 => None,
                2 | 3 => Some(1),
                4 => Some(2),
                _ => Some(3),
            };
            let mut deps = BTreeSet::new();
            for _ in 0..dice.below(3) {
                if n > 1 {
                    deps.insert(1 + dice.below(n - 1));
                }
            }
            goals.push(of);
            waits.extend(deps.iter().map(|dep| (n, *dep)));
            let row = row(n, of, &Vec::from_iter(deps));
            let admitted = verdict(&sim, row.clone()) == "admitted";
            add(&mut sim, row);
            let stuck = stuck_by_the_model(&goals, &waits);
            assert_eq!(admitted, !stuck.contains(&n), "seed {seed}, T-{n}");
            assert_eq!(stuck_rows(&sim), stuck, "seed {seed}, T-{n}");
            seen[usize::from(admitted)] = true;
        }
    }
    assert_eq!(seen, [true, true]);
}

/// The same boards, of rows that nobody refused. A move is refused for the first row that is
/// stuck after it and was not before.
#[test]
fn a_move_is_refused_for_the_rows_that_a_plain_search_finds_on_random_boards() {
    let mut seen = [false; 2];
    for seed in 1..=300 {
        let mut dice = Dice(seed);
        let mut sim = board();
        slots(&mut sim, 0);
        let mut goals = Vec::new();
        let mut waits = BTreeSet::new();
        for n in 1..=8 {
            let of = Some(dice.below(4)).filter(|of| *of > 0);
            let deps = Vec::from_iter((n > 1).then(|| 1 + dice.below(n - 1)));
            goals.push(of);
            waits.extend(deps.iter().map(|dep| (n, *dep)));
            add(&mut sim, row(n, of, &deps));
        }
        let before = stuck_by_the_model(&goals, &waits);
        for (from, to) in [(1, 2), (1, 3), (2, 1), (2, 3), (3, 1), (3, 2)] {
            let moved = goals
                .iter()
                .map(|of| of.map(|of| if of == from { to } else { of }));
            let after = stuck_by_the_model(&moved.collect::<Vec<_>>(), &waits);
            let first = after.iter().find(|n| !before.contains(n));
            let edit = EventBody::GoalChanged(GoalChanged {
                milestone: Some(MilestoneId(to)),
                ..goal_changed(from)
            });
            let expected = first.map_or_else(
                || "admitted".to_owned(),
                |n| format!("GL-{from} cannot move to M-{to}, because T-{n} would never start: "),
            );
            let got = sim.state.admit(&edit);
            let got = got.map_or_else(|Refused(why)| why, |()| "admitted".to_owned());
            assert!(got.starts_with(&expected), "seed {seed}, GL-{from}: {got}");
            seen[usize::from(first.is_none())] = true;
        }
    }
    assert_eq!(seen, [true, true]);
}
