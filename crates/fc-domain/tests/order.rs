//! Flow 4 §3: the total order of the launch queue, and `core task
//! set-priority`. One host with one slot, so that the order alone decides what
//! launches when a run ends.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::{entry_of, full_option};
use common::drafts::draft;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::pace::PaceMode;
use fc_domain::payload::*;
use fc_domain::placement::{Band, Board, Candidate, SortKey};
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

const POOL: &str = "subscription:acct";

fn slots(sim: &mut Sim, slots: u32) {
    let mut host = registration("h1", 40, &[]);
    host.resources.ram_mb = 400_000;
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host));
}

fn one_slot() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    slots(&mut sim, 1);
    sim
}

fn next(sim: &Sim) -> u64 {
    sim.state.next_task_id().0
}

/// The next row, with a file of its own.
fn row(sim: &Sim, area: &str, priority: Priority) -> TaskCreated {
    let n = next(sim);
    let mut row = task(n, priority);
    row.footprint = Footprint {
        files: vec![format!("src/{n}.rs")],
        area: area.into(),
    };
    row
}

fn add(sim: &mut Sim, area: &str, priority: Priority) -> u64 {
    let row = row(sim, area, priority);
    let n = row.task_id.0;
    sim.input(EventBody::TaskCreated(row));
    n
}

/// Lets time pass while the host keeps its slots.
fn wait(sim: &mut Sim, time: Span) {
    let end = sim.clock + time;
    while sim.clock < end {
        sim.clock = (sim.clock + Span::secs(20)).min(end);
        let host = &sim.state.hosts[&HostId::from("h1")];
        let runtimes = host.registration.as_ref().unwrap().runtimes.clone();
        sim.input(EventBody::HostHeartbeat(HostHeartbeat {
            host_id: "h1".into(),
            load: HostLoad::default(),
            runtimes,
        }));
    }
}

/// Lets an attempt run this long, with a tool call open so that it is not idle.
fn work(sim: &mut Sim, at: AttemptRef, time: Span) {
    sim.start(at);
    sim.input(tool_use(at, "build"));
    wait(sim, time);
}

fn end(sim: &mut Sim, at: AttemptRef, outcome: &serde_json::Value) {
    sim.input(result(at, worker_payload(outcome), None));
}

fn finish(sim: &mut Sim, at: AttemptRef) {
    end(sim, at, &json!({"outcome": "finish"}));
}

fn checkpoint(sim: &mut Sim, at: AttemptRef) {
    end(sim, at, &json!({"outcome": "checkpoint"}));
}

/// Runs one row of the area to its end, for each of these times.
fn runs(sim: &mut Sim, area: &str, times: &[Span]) {
    for time in times {
        let n = add(sim, area, Priority::P2);
        let at = sim.current(n);
        work(sim, at, *time);
        finish(sim, at);
    }
}

fn mins<const N: usize>(times: [i64; N]) -> [Span; N] {
    times.map(Span::mins)
}

fn class(area: &str) -> TaskClass {
    TaskClass {
        kind: JobKind::Worker,
        area: area.into(),
        tags: ["linux".to_owned()].into(),
    }
}

fn queue(sim: &Sim) -> Vec<Waiter> {
    let queue = Board::of(&sim.state).queue();
    queue.iter().map(Candidate::waiter).collect()
}

fn of_row(n: u64) -> Waiter {
    Waiter::Task { task_id: TaskId(n) }
}

fn of_job(n: u64) -> Waiter {
    Waiter::Job { job_id: JobId(n) }
}

/// The rows in the order in which the one slot takes them, from the one that
/// runs now.
fn launches(sim: &mut Sim) -> Vec<u64> {
    let mut order = Vec::new();
    loop {
        let mut rows = sim.state.tasks.values();
        let Some(task) = rows.find(|task| task.state == TaskState::Running) else {
            return order;
        };
        let n = task.task_id.0;
        order.push(n);
        let at = sim.current(n);
        sim.start(at);
        finish(sim, at);
    }
}

fn set_priority(n: u64, from: Priority, to: Priority) -> EventBody {
    EventBody::TaskPriorityChanged(TaskPriorityChanged {
        task_id: TaskId(n),
        from,
        to,
    })
}

#[test]
fn rows_launch_by_priority_in_whatever_order_they_were_created() {
    use Priority::{P0, P1, P2, P3};
    for created in [
        [P0, P1, P2, P3],
        [P3, P2, P1, P0],
        [P2, P0, P3, P1],
        [P1, P3, P0, P2],
    ] {
        let mut sim = one_slot();
        let busy = add(&mut sim, "core", P2);
        let rows = created.map(|priority| (priority, add(&mut sim, "core", priority)));
        let of = |wanted| rows.iter().find(|(p, _)| *p == wanted).unwrap().1;

        assert_eq!(launches(&mut sim), [busy, of(P0), of(P1), of(P2), of(P3)]);
        sim.assert_replays();
    }
}

/// With `ran` runs of 10 minutes in the area `ui`, the order of a P1 row of
/// another area and a P3 row of `ui`.
fn after_short_runs(ran: usize) -> [&'static str; 2] {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([10; 5])[..ran]);
    let busy = add(&mut sim, "docs", Priority::P2);
    let core = add(&mut sim, "core", Priority::P1);
    let ui = add(&mut sim, "ui", Priority::P3);
    let order = launches(&mut sim);
    assert_eq!(order[0], busy);
    sim.assert_replays();
    if order[1..] == [core, ui] {
        ["P1 core", "P3 ui"]
    } else {
        assert_eq!(order[1..], [ui, core]);
        ["P3 ui", "P1 core"]
    }
}

#[test]
fn small_work_goes_first_from_the_fifth_applied_run_of_its_class() {
    assert_eq!(after_short_runs(4), ["P1 core", "P3 ui"]);
    assert_eq!(after_short_runs(5), ["P3 ui", "P1 core"]);
}

/// Whether a P3 row of the area `ui` goes before a P1 row of another area.
fn is_small(sim: &mut Sim) -> bool {
    slots(sim, 0);
    let row = row(sim, "ui", Priority::P3);
    small(sim, row)
}

fn small(sim: &mut Sim, row: TaskCreated) -> bool {
    let n = row.task_id.0;
    sim.input(EventBody::TaskCreated(row));
    let other = add(sim, "core", Priority::P1);
    let places = queue(sim);
    let place = |n| places.iter().position(|waiter| *waiter == of_row(n));
    assert!(place(n).is_some() && place(other).is_some());
    place(n) < place(other)
}

#[test]
fn a_class_is_small_when_the_median_of_its_runs_is_under_30_min() {
    let after = |times: &[Span]| {
        let mut sim = one_slot();
        runs(&mut sim, "ui", times);
        assert_eq!(sim.state.runs_of(&class("ui")), times);
        is_small(&mut sim)
    };
    assert!(!after(&mins([50, 10, 30, 40, 10])));
    assert!(after(&mins([50, 10, 29, 40, 10])));
    // Of an even number the lower of the two in the middle counts.
    assert!(after(&mins([10, 10, 29, 30, 40, 50])));
    assert!(!after(&mins([10, 10, 30, 30, 40, 50])));
}

#[test]
fn a_class_keeps_the_times_of_its_last_20_runs() {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([1; 11]));
    runs(&mut sim, "ui", &mins([31; 10]));
    let kept = [&mins([1; 10])[..], &mins([31; 10])].concat();
    assert_eq!(sim.state.runs_of(&class("ui")), kept);
    assert!(is_small(&mut sim));

    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([1; 10]));
    runs(&mut sim, "ui", &mins([31; 11]));
    assert!(!is_small(&mut sim));
}

#[test]
fn a_run_that_died_says_nothing_about_the_size_of_its_class() {
    let mut sim = one_slot();
    for _ in 0..5 {
        let n = add(&mut sim, "ui", Priority::P2);
        let at = sim.current(n);
        work(&mut sim, at, Span::mins(1));
        sim.input(death(at, Cause::Network));
        sim.input(EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(n),
            reason: "not needed".into(),
        }));
    }

    assert_eq!(sim.state.runs_of(&class("ui")), []);
    assert!(!is_small(&mut sim));
}

#[test]
fn the_time_of_a_checkpoint_counts_with_the_run_that_finishes_the_job() {
    let mut sim = one_slot();
    let n = add(&mut sim, "ui", Priority::P2);
    for _ in 0..5 {
        let at = sim.current(n);
        work(&mut sim, at, Span::mins(5));
        checkpoint(&mut sim, at);
        // The time between two runs is none of the job.
        wait(&mut sim, Span::mins(7));
    }
    assert_eq!(sim.state.runs_of(&class("ui")), []);

    // A death says nothing, also between a checkpoint and the end.
    let at = sim.current(n);
    work(&mut sim, at, Span::mins(3));
    sim.input(death(at, Cause::Network));
    wait(&mut sim, Span::hours(1));
    let at = sim.current(n);
    work(&mut sim, at, Span::mins(10));
    finish(&mut sim, at);

    assert_eq!(sim.state.runs_of(&class("ui")), mins([35]));
    sim.assert_replays();
}

#[test]
fn a_result_that_ends_a_row_without_a_change_counts_as_a_run_and_a_review_does_not() {
    let mut sim = one_slot();
    let hold = json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    });
    let decision = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    for (time, outcome) in [(3, hold), (4, decision)] {
        let n = add(&mut sim, "ui", Priority::P2);
        let at = sim.current(n);
        work(&mut sim, at, Span::mins(time));
        end(&mut sim, at, &outcome);
    }
    // The drafter of the question has the slot, and nobody but the user answers.
    let of_the_user = [
        full_option("A", "fundamental", &[]),
        full_option("B", "easy", &[]),
    ];
    draft(
        &mut sim,
        "D-1",
        1,
        &json!({"entry": entry_of(&of_the_user)}),
    );
    let (job, _) = place_review(&mut sim, head(7, HEAD));
    work(&mut sim, at(job, 1), Span::mins(5));
    sim.input(verdict_of(at(job, 1), "pass", &[]));

    assert_eq!(sim.attempt_state(at(job, 1)), state::AttemptState::Ended);
    let stats = sim.state.class_stats.iter();
    let runs: Vec<_> = stats
        .filter(|stats| !stats.runs.is_empty())
        .map(|stats| (&stats.class, stats.runs.clone()))
        .collect();
    assert_eq!(runs, [(&class("ui"), mins([3, 4]).to_vec())]);
}

#[test]
fn the_runs_of_an_unstick_say_nothing_about_the_size_of_its_class() {
    let mut sim = one_slot();
    let n = add(&mut sim, "ui", Priority::P2);
    for _ in 0..3 {
        let at = sim.current(n);
        work(&mut sim, at, Span::mins(1));
        sim.input(death(at, Cause::InvalidResult));
    }
    let blocked = sim.task_state(n);
    assert!(matches!(blocked, TaskState::Blocked { .. }), "{blocked:?}");
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "the cause is gone".into(),
        surgery_id: None,
    }));

    // Nor does the relaunch of one that died.
    let at = sim.current(n);
    work(&mut sim, at, Span::mins(2));
    sim.input(death(at, Cause::Network));
    wait(&mut sim, Span::hours(1));
    let at = sim.current(n);
    work(&mut sim, at, Span::mins(3));
    finish(&mut sim, at);

    assert_eq!(sim.task_state(n), TaskState::Done { finished_by: None });
    assert_eq!(sim.state.runs_of(&class("ui")), []);
    sim.assert_replays();
}

#[test]
fn only_a_row_of_one_area_and_no_goal_is_small_work() {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([1; 5]));
    runs(&mut sim, "", &mins([1; 5]));
    slots(&mut sim, 0);

    let plain = row(&sim, "ui", Priority::P3);
    assert!(small(&mut sim, plain));
    let mut of_goal = row(&sim, "ui", Priority::P3);
    of_goal.goal = Some(GoalId(1));
    assert!(!small(&mut sim, of_goal));
    let no_area = row(&sim, "", Priority::P3);
    assert!(!small(&mut sim, no_area));
    let mut other_class = row(&sim, "ui", Priority::P3);
    other_class.required_tags.insert("gpu".into());
    assert!(!small(&mut sim, other_class));
}

#[test]
fn small_work_goes_by_its_own_priority_and_after_p0() {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([1; 5]));
    slots(&mut sim, 0);
    let late = add(&mut sim, "ui", Priority::P3);
    let small = add(&mut sim, "ui", Priority::P1);
    let urgent = add(&mut sim, "core", Priority::P0);
    let small_urgent = add(&mut sim, "ui", Priority::P0);
    let rest = add(&mut sim, "core", Priority::P1);

    let order = [urgent, small_urgent, small, late, rest].map(of_row);
    assert_eq!(queue(&sim), order);
}

#[test]
fn a_relaunched_row_keeps_its_age() {
    let mut sim = one_slot();
    let old = add(&mut sim, "core", Priority::P2);
    let first = sim.current(old);
    let busy = add(&mut sim, "core", Priority::P2);
    sim.start(first);
    sim.input(death(first, Cause::Network));
    let young = add(&mut sim, "core", Priority::P2);
    let at = sim.current(busy);
    work(&mut sim, at, Span::mins(30));

    assert_eq!(queue(&sim), [old, young].map(of_row));
    finish(&mut sim, at);
    assert_eq!(sim.current(old).attempt, 2);
    assert_eq!(sim.task_state(young), queued(None));
}

/// The next row is at its pull request and P3, with a review that waits. The
/// host has no slot. Returns the row and the review.
fn reviewed_row(sim: &mut Sim) -> (u64, u64) {
    let n = next(sim);
    sim.input(requiring(&["ci", "review"]));
    open_pr(sim, n, 7, HEAD);
    slots(sim, 0);
    sim.input(set_priority(n, Priority::P2, Priority::P3));
    sim.input(green(HEAD));
    let (job, _) = active_review(sim, 7).unwrap();
    (n, job)
}

#[test]
fn a_review_goes_in_the_place_of_the_row_of_its_pull_request() {
    let mut sim = one_slot();
    let (reviewed, job) = reviewed_row(&mut sim);
    let other = add(&mut sim, "docs", Priority::P2);
    assert_eq!(queue(&sim), [of_row(other), of_job(job)]);

    sim.input(set_priority(reviewed, Priority::P3, Priority::P1));
    assert_eq!(queue(&sim), [of_job(job), of_row(other)]);

    // Among rows of one priority it has the age of its row.
    sim.input(set_priority(reviewed, Priority::P1, Priority::P2));
    assert_eq!(queue(&sim), [of_job(job), of_row(other)]);

    slots(&mut sim, 1);
    assert_eq!(sim.attempt_state(at(job, 1)), state::AttemptState::Assigned);
    assert_eq!(sim.task_state(other), queued(None));
    sim.assert_replays();
}

/// F4-J64: without this, a stream of P2 rows keeps the P0 row waiting without end.
#[test]
fn a_review_that_a_p0_row_waits_for_goes_before_newer_p2_work() {
    let mut sim = one_slot();
    let (_, job) = reviewed_row(&mut sim);
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.changed_files = Some(vec!["src/lib.rs".into()]);
    sim.input(observed(seen));
    let busy = add(&mut sim, "docs", Priority::P2);
    slots(&mut sim, 1);
    let later = add(&mut sim, "docs", Priority::P2);
    assert_eq!(queue(&sim), [of_row(later), of_job(job)]);

    let mut waits = row(&sim, "other", Priority::P0);
    waits.footprint.files = vec!["src/lib.rs".into()];
    let urgent = waits.task_id.0;
    sim.input(EventBody::TaskCreated(waits));
    let ready = add(&mut sim, "other", Priority::P0);
    // Among the P0 work it has the priority of its own row.
    let order = [of_row(urgent), of_row(ready), of_job(job), of_row(later)];
    assert_eq!(queue(&sim), order);

    // It ends with the wait.
    sim.input(set_priority(urgent, Priority::P0, Priority::P1));
    let order = [ready, urgent, later].map(of_row);
    assert_eq!(queue(&sim)[..3], order);
    assert_eq!(queue(&sim)[3..], [of_job(job)]);
    sim.input(set_priority(urgent, Priority::P1, Priority::P0));

    for n in [busy, ready] {
        let at = sim.current(n);
        sim.start(at);
        finish(&mut sim, at);
    }
    assert_eq!(sim.attempt_state(at(job, 1)), state::AttemptState::Assigned);
    assert_eq!(sim.task_state(later), queued(None));
    sim.assert_replays();
}

#[test]
fn a_row_that_has_not_begun_keeps_its_place_when_a_p0_row_waits_for_it() {
    let mut sim = one_slot();
    slots(&mut sim, 0);
    let first = add(&mut sim, "core", Priority::P3);
    let other = add(&mut sim, "core", Priority::P2);
    let mut urgent = row(&sim, "core", Priority::P0);
    urgent.deps = vec![Edge::done(TaskId(first))];
    sim.input(EventBody::TaskCreated(urgent));

    assert_eq!(queue(&sim), [other, first].map(of_row));
}

#[test]
fn a_review_of_small_work_goes_with_the_small_work() {
    let mut sim = one_slot();
    runs(&mut sim, "core", &mins([1; 5]));
    let (_, job) = reviewed_row(&mut sim);
    let other = add(&mut sim, "docs", Priority::P1);

    assert_eq!(queue(&sim), [of_job(job), of_row(other)]);
}

#[test]
fn a_review_without_a_row_has_its_own_priority_and_age() {
    let mut sim = one_slot();
    slots(&mut sim, 0);
    let old = add(&mut sim, "core", Priority::P1);
    let (plain, _) = place_review(&mut sim, head(7, HEAD));
    let (late, _) = place_review_as(&mut sim, head(8, HEAD), Some(Priority::P3));
    let (urgent, _) = place_review_as(&mut sim, head(9, HEAD), Some(Priority::P0));
    let young = add(&mut sim, "core", Priority::P1);

    assert_eq!(
        queue(&sim),
        [
            of_job(urgent),
            of_row(old),
            of_job(plain),
            of_row(young),
            of_job(late)
        ]
    );
}

#[test]
fn a_row_goes_before_the_review_of_its_own_pull_request() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed".into(),
        surgery_id: None,
    }));
    let fixer = sim.current(1);
    sim.start(fixer);
    slots(&mut sim, 0);
    sim.input(death(fixer, Cause::Network));
    let (job, _) = place_review(&mut sim, head(7, HEAD));
    wait(&mut sim, Span::hours(1));

    assert_eq!(queue(&sim), [of_row(1), of_job(job)]);
}

#[test]
fn the_reason_of_a_stop_cites_the_first_row_of_the_queue() {
    let mut sim = one_slot();
    slots(&mut sim, 0);
    add(&mut sim, "core", Priority::P3);
    let mut urgent = row(&sim, "core", Priority::P1);
    urgent.required_tags.insert("gpu".into());
    let on_row = sim.input(EventBody::TaskCreated(urgent));

    let cited = |tags: &[&str]| {
        let EventBody::FillStopped(mut stopped) = fill_stopped(IdleReason::Limit, no_slot(tags), 0)
        else {
            unreachable!()
        };
        stopped.held = [(BindingKind::Runtime, 2)].into();
        EventBody::FillStopped(stopped)
    };
    assert!(on_row.contains(&cited(&["gpu", "linux"])), "{on_row:?}");
    // The first row changes, and with it the reason.
    let raised = sim.input(set_priority(1, Priority::P3, Priority::P0));
    assert_eq!(raised, [cited(&["linux"])]);
}

#[test]
fn a_raised_row_launches_before_an_older_one() {
    let mut sim = one_slot();
    let busy = add(&mut sim, "core", Priority::P2);
    let old = add(&mut sim, "core", Priority::P2);
    let raised = add(&mut sim, "core", Priority::P3);

    let decisions = sim.input(set_priority(raised, Priority::P3, Priority::P1));

    assert_eq!(decisions, []);
    assert_eq!(sim.state.tasks[&TaskId(raised)].priority, Priority::P1);
    assert_eq!(launches(&mut sim), [busy, raised, old]);
    sim.assert_replays();
}

#[test]
fn a_priority_is_set_on_every_row_that_has_not_ended() {
    let mut sim = one_slot();
    let done = add(&mut sim, "core", Priority::P2);
    let at = sim.current(done);
    sim.start(at);
    finish(&mut sim, at);
    let running = add(&mut sim, "core", Priority::P2);
    let dropped = add(&mut sim, "core", Priority::P2);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(dropped),
        reason: "not needed".into(),
    }));
    let waiting = add(&mut sim, "core", Priority::P2);

    let verdict = |n, to| sim.state.admit(&set_priority(n, Priority::P2, to));
    let refused = |why: &str| Err(Refused(why.into()));
    assert_eq!(verdict(9, Priority::P1), refused("T-9 is not a task"));
    assert_eq!(verdict(done, Priority::P1), refused("T-1 is done already"));
    assert_eq!(
        verdict(dropped, Priority::P1),
        refused("T-3 is dropped already")
    );
    assert_eq!(verdict(waiting, Priority::P2), refused("T-4 is P2 already"));
    assert_eq!(verdict(waiting, Priority::P3), Ok(()));
    assert_eq!(verdict(running, Priority::P0), Ok(()));
}

#[test]
fn the_run_of_a_row_goes_on_under_its_new_priority() {
    let mut sim = one_slot();
    let running = add(&mut sim, "core", Priority::P2);
    let at = sim.current(running);
    sim.start(at);

    let decisions = sim.input(set_priority(running, Priority::P2, Priority::P0));

    assert_eq!(decisions, []);
    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
    // A task that its run splits off has the new one.
    let split = json!({"outcome": "finish", "follow_ups": [
        {"name": "the rest", "text": "do it", "footprint": {"files": ["b"], "area": "core"},
            "required_tags": []}
    ]});
    end(&mut sim, at, &split);
    assert_eq!(sim.state.tasks[&TaskId(2)].priority, Priority::P0);
}

/// The pool is over its line, so only P0 work launches.
fn over_the_line() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(Some(POOL)));
    slots(&mut sim, 9);
    let mut body = sample(60, 10, sim.clock);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h.resets_at = Some(T0 + Span::hours(3));
    }
    sim.input(body);
    sim
}

fn paced(sim: &Sim, n: u64) -> bool {
    let held = Board::of(&sim.state)
        .held()
        .find(|held| held.waiter() == of_row(n));
    matches!(held.map(|held| held.binding),
        Some(Binding::Pace { hold, .. }) if hold.mode == PaceMode::Hold)
}

#[test]
fn a_row_raised_to_p0_passes_the_line_and_one_lowered_waits_for_it() {
    let mut sim = over_the_line();
    let raised = add(&mut sim, "core", Priority::P2);
    assert!(paced(&sim, raised));
    sim.input(set_priority(raised, Priority::P2, Priority::P1));
    assert!(paced(&sim, raised));

    sim.input(set_priority(raised, Priority::P1, Priority::P0));
    assert_eq!(sim.task_state(raised), TaskState::Running);

    // Back to P2 while it runs: the run goes on, and the next launch waits.
    let first = sim.current(raised);
    sim.start(first);
    sim.input(set_priority(raised, Priority::P0, Priority::P2));
    assert_eq!(sim.attempt_state(first), state::AttemptState::Running);
    sim.input(death(first, Cause::RuntimeDropped));
    wait(&mut sim, Span::mins(2));
    assert!(paced(&sim, raised));

    // A P0 row that waits for a host is held by the line once it is P2.
    slots(&mut sim, 0);
    let lowered = add(&mut sim, "docs", Priority::P0);
    assert!(!paced(&sim, lowered));
    sim.input(set_priority(lowered, Priority::P0, Priority::P2));
    assert!(paced(&sim, lowered));
}

/// One slot and 12 rows: some behind another row, some that no host takes, and
/// some under a STOP. The rows of `ui` are small work.
fn random_board(dice: &mut Dice) -> Sim {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([10; 5]));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Area("ops".into()),
        until: T0 + Span::hours(2_000),
        reason: "maintenance".into(),
    }));
    let first = next(&sim);
    for n in first..first + 12 {
        let area = pick(dice, &["ui", "core", "docs", "ops"]);
        let mut row = row(&sim, area, any_priority(dice));
        if dice.below(6) == 0 {
            row.required_tags = ["gpu".to_owned()].into();
        }
        if n > first && dice.below(3) == 0 {
            row.deps = vec![Edge::done(TaskId(first + dice.below(n - first)))];
        }
        sim.input(EventBody::TaskCreated(row));
    }
    sim
}

fn any_priority(dice: &mut Dice) -> Priority {
    pick(
        dice,
        &[Priority::P0, Priority::P1, Priority::P2, Priority::P3],
    )
}

fn pick<T: Copy>(dice: &mut Dice, from: &[T]) -> T {
    from[usize::try_from(dice.below(from.len() as u64)).unwrap()]
}

/// The first row of the view that the end of `running` lets go: it waits for
/// the slot or for that row alone.
fn next_in_the_view(sim: &Sim, running: u64) -> Option<Waiter> {
    let after = Binding::Deps {
        tasks: [TaskId(running)].into(),
    };
    let view = sim.state.queue_view();
    let mut freed = view.queue.iter().filter(|waits| {
        let binding = &waits.held.binding;
        let is_open = match waits.held.candidate {
            Candidate::Row(row) => {
                row.footprint.area != "ops" && !row.required_tags.contains("gpu")
            }
            Candidate::Job(..) => true,
        };
        *binding == no_slot(&["linux"]) || (*binding == after && is_open)
    });
    freed.next().map(|waits| waits.held.waiter())
}

/// A person reads the first row that nothing else holds. That one launches when
/// the slot is free.
#[test]
fn the_first_free_row_of_the_view_launches_next_on_any_board() {
    let mut launched = 0;
    for seed in 0..10 {
        let mut dice = Dice(seed);
        let mut sim = random_board(&mut dice);
        loop {
            let mut rows = sim.state.tasks.values();
            let Some(row) = rows.find(|task| task.state == TaskState::Running) else {
                break;
            };
            let (n, is_small) = (row.task_id.0, row.footprint.area == "ui");
            if let Some((row, from)) = any_waiting(&sim, &mut dice) {
                let to = any_priority(&mut dice);
                sim.input(set_priority(row, from, to));
            }
            let at = sim.current(n);
            work(&mut sim, at, Span::mins(if is_small { 10 } else { 40 }));
            let expected = next_in_the_view(&sim, n);
            let view = sim.state.queue_view().queue;
            let candidates = view.iter().filter(|waits| waits.number.is_some());
            let numbered: Vec<_> = candidates
                .clone()
                .filter_map(|waits| waits.number)
                .collect();
            let order: Vec<_> = candidates.map(|waits| waits.held.waiter()).collect();
            assert_eq!(order, queue(&sim), "seed {seed}");
            assert_eq!(numbered, Vec::from_iter(1..=order.len()), "seed {seed}");

            finish(&mut sim, at);

            let running = sim.state.tasks.values();
            let next = running.filter(|task| task.state == TaskState::Running);
            let next: Vec<_> = next.map(|task| of_row(task.task_id.0)).collect();
            assert_eq!(next, Vec::from_iter(expected), "seed {seed} after T-{n}");
            launched += next.len();
        }
    }
    assert!(launched > 30, "{launched}");
}

/// Any row that waits, with its priority.
fn any_waiting(sim: &Sim, dice: &mut Dice) -> Option<(u64, Priority)> {
    let rows = sim.state.tasks.values();
    let waiting: Vec<_> = rows
        .filter(|task| task.state == queued(None))
        .map(|task| (task.task_id.0, task.priority))
        .collect();
    (!waiting.is_empty()).then(|| pick(dice, &waiting))
}

#[test]
fn the_view_says_which_band_a_row_is_in() {
    let mut sim = one_slot();
    runs(&mut sim, "ui", &mins([10; 5]));
    let begun = add(&mut sim, "core", Priority::P3);
    let at = sim.current(begun);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    let busy = add(&mut sim, "docs", Priority::P2);
    let mut behind = row(&sim, "docs", Priority::P0);
    behind.deps = vec![Edge::done(TaskId(begun))];
    let urgent = behind.task_id.0;
    sim.input(EventBody::TaskCreated(behind));
    let rest = add(&mut sim, "docs", Priority::P1);
    let small = add(&mut sim, "ui", Priority::P3);

    let view = sim.state.queue_view();

    let bands = view.queue.iter().map(|waits| {
        let band = waits.held.place.map(SortKey::band);
        (waits.held.waiter(), band)
    });
    assert_eq!(sim.task_state(busy), TaskState::Running);
    assert_eq!(
        bands.collect::<Vec<_>>(),
        [
            (of_row(urgent), Some(Band::P0)),
            (of_row(begun), Some(Band::AsP0)),
            (of_row(small), Some(Band::Small)),
            (of_row(rest), Some(Band::Rest)),
        ]
    );
}
