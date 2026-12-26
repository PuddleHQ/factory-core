//! Flow 4 §1 and §6: every waiting row, job and `unstick` has one binding,
//! and `queue.held` records it when the reason changes.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::raised;
use common::*;
use fc_domain::binding::{Binding, IdleReason, UsageHold};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::*;
use serde_json::json;

fn holds(event: &EventBody) -> bool {
    matches!(event, EventBody::QueueHeld(_))
}

fn held_of(sim: &Sim, n: u64) -> Option<Binding> {
    let hold = sim.state.tasks[&TaskId(n)].held.clone();
    hold.map(|hold| hold.binding)
}

/// A registration of `h1` with `slots` slots.
fn with_slots(slots: u32) -> EventBody {
    let mut registration = registration("h1", 16, &[]);
    registration.runtimes = vec![runtime(true, slots)];
    EventBody::HostRegistered(registration)
}

/// `Sim::ready` with one slot on `h1`, and T-1 running in it.
fn full_host() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready();
    sim.input(with_slots(1));
    let at = sim.start_task(1);
    (sim, at)
}

fn finish(sim: &mut Sim, at: AttemptRef) -> Vec<EventBody> {
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ))
}

fn waiting_for(n: u64, deps: &[u64]) -> EventBody {
    let mut row = task(n, Priority::P2);
    row.deps = deps.iter().map(|n| Edge::done(TaskId(*n))).collect();
    EventBody::TaskCreated(row)
}

fn deps(tasks: &[u64]) -> Binding {
    Binding::Deps {
        tasks: tasks.iter().map(|n| TaskId(*n)).collect(),
    }
}

fn stop_until(until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    })
}

fn hard_stop(until: Timestamp) -> Binding {
    Binding::Stop {
        scope: StopScope::Hard,
        until,
    }
}

fn stopped(reset_at: Timestamp) -> Binding {
    usage(UsageHold::Stop {
        reset_at: Some(reset_at),
    })
}

#[test]
fn a_row_with_no_free_slot_is_held_by_the_runtime_once() {
    let (mut sim, _) = full_host();

    let on_add = sim.input(add_task(2, Priority::P2));
    let on_tick = sim.advance(Span::secs(10)).tick();
    let on_input = sim.input(EventBody::HostCmdAcked(HostCmdAcked {
        host_id: "h1".into(),
        cmd_seq: 1,
        kill_of: None,
    }));

    assert_eq!(
        on_add,
        vec![
            row_held(2, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 1)
        ]
    );
    assert_eq!((on_tick, on_input), (vec![], vec![]));
    assert_eq!(held_of(&sim, 2), Some(no_slot(&["linux"])));
    sim.assert_replays();
}

#[test]
fn a_row_with_a_slot_and_no_room_is_held_by_the_reservation() {
    let mut sim = Sim::ready();
    let mut small = registration("h1", 16, &[]);
    small.resources.ram_mb = 12_000;
    sim.input(EventBody::HostRegistered(small));
    sim.start_task(1);

    let decisions = sim.input(add_task(2, Priority::P2));

    assert_eq!(
        decisions,
        vec![
            row_held(2, no_room()),
            fill_stopped(IdleReason::Limit, no_room(), 1)
        ]
    );
}

#[test]
fn a_row_waits_for_its_deps_and_launches_in_the_pass_that_ends_the_last() {
    let (mut sim, first) = Sim::running();

    let on_add = sim.input(waiting_for(2, &[1]));
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    let on_merge = sim.input(observed(merged));

    assert_eq!(on_add, vec![row_held(2, deps(&[1]))]);
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert!(!on_merge.iter().any(holds), "{on_merge:?}");
    assert_eq!(held_of(&sim, 2), None);
}

#[test]
fn one_dep_less_is_another_reason() {
    let (mut sim, first) = Sim::running();
    sim.start_task(2);

    let on_add = sim.input(waiting_for(3, &[2, 1, 2]));
    let on_finish = finish(&mut sim, first);

    assert_eq!(on_add, vec![row_held(3, deps(&[1, 2]))]);
    assert_eq!(on_finish.last(), Some(&row_held(3, deps(&[2]))));
}

#[test]
fn a_row_with_a_need_waits_for_its_decision() {
    let mut sim = Sim::ready();
    let mut row = task(1, Priority::P0);
    row.needs = vec!["D-1".into()];

    let decisions = sim.input(EventBody::TaskCreated(row));

    assert_eq!(
        decisions,
        vec![row_held(
            1,
            Binding::Needs {
                decisions: [DecisionId::from("D-1")].into()
            }
        )]
    );
}

#[test]
fn a_death_binds_its_row_to_the_backoff_until_the_relaunch() {
    let (mut sim, at) = Sim::running();
    // 5 min, plus 1 s of jitter from the task id.
    let until = T0 + Span::secs(301);

    let on_death = sim.input(death(at, Cause::Network));
    let held = held_of(&sim, 1);
    let during = sim.wait(Span::secs(300));
    sim.wait(Span::secs(1));

    assert_eq!(on_death.last(), Some(&row_held(1, backoff(until))));
    assert_eq!(held, Some(backoff(until)));
    assert_eq!(during, vec![]);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(held_of(&sim, 1), None);
}

#[test]
fn a_later_end_of_a_stop_is_no_new_reason() {
    let mut sim = Sim::ready();
    let until = T0 + Span::hours(1);
    sim.input(stop_until(until));

    let on_add = sim.input(add_task(1, Priority::P2));
    let prolonged = sim.input(stop_until(until + Span::hours(1)));
    let cleared = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));

    assert_eq!(
        on_add,
        vec![
            row_held(1, hard_stop(until)),
            fill_stopped(IdleReason::Stop, hard_stop(until), 0)
        ]
    );
    assert_eq!(prolonged, vec![]);
    assert_eq!(cleared[0], job_created(21, 1));
    assert_eq!(held_of(&sim, 1), None);
}

#[test]
fn a_stale_and_a_stopped_pool_are_two_reasons_and_another_percentage_is_none() {
    let mut sim = Sim::ready_on_subscription();

    let no_sample = sim.input(add_task(1, Priority::P2));
    let at_95 = sim.input(sample(95, 10, T0));
    let at_96 = sim.input(sample(96, 10, T0));

    assert_eq!(
        no_sample,
        vec![
            row_held(1, usage(UsageHold::Stale)),
            fill_stopped(IdleReason::Usage, usage(UsageHold::Stale), 0)
        ]
    );
    assert_eq!(at_95[0], row_held(1, stopped(T0 + Span::hours(5))));
    assert_eq!(at_96, vec![]);
}

#[test]
fn a_large_row_with_no_room_does_not_hold_the_small_one_behind_it() {
    let mut sim = Sim::ready();
    let large = |n| {
        let mut row = task(n, Priority::P0);
        row.footprint.area = "large".into();
        EventBody::TaskCreated(row)
    };
    let peak = Size {
        cores_milli: 14_000,
        ram_mb: 1_024,
        disk_mb: 1_024,
    };
    for n in 1..=5 {
        sim.input(large(n));
        let at = sim.current(n);
        sim.start(at);
        sim.input(EventBody::ResourceSampled(ResourceSampled {
            host_id: "h1".into(),
            at,
            usage: peak,
        }));
        finish(&mut sim, at);
    }
    sim.start_task(6);

    let on_large = sim.input(large(7));
    sim.input(add_task(8, Priority::P3));

    let no_room = Binding::Reservation {
        size: peak,
        tags: ["linux".to_owned()].into(),
    };
    assert_eq!(
        on_large,
        vec![
            row_held(7, no_room.clone()),
            fill_stopped(IdleReason::Limit, no_room, 1)
        ]
    );
    assert_eq!(sim.task_state(7), queued(None));
    assert_eq!(sim.task_state(8), TaskState::Running);
}

#[test]
fn a_job_without_a_task_is_held_by_itself() {
    let mut config = config(None);
    let choices = config.tiers[&Tier::Standard].clone();
    config.tiers.insert(Tier::Complex, choices);
    let mut sim = Sim::ready_with(config);
    sim.input(with_slots(1));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    let first = sim.start_task(2);
    let wait = |sim: &Sim, job: u64| match &sim.state.jobs[&JobId(job)].owner {
        state::Owner::Own { wait, .. } => wait.held.clone().map(|hold| hold.binding),
        state::Owner::Task { .. } => None,
    };

    let on_green = sim.input(green(HEAD));
    assert_eq!(active_review(&sim, 7), Some((56, head(7, HEAD))));
    let held = wait(&sim, 56);
    finish(&mut sim, first);
    let launched = wait(&sim, 56);
    let job = at(56, 1);
    sim.start(job);
    let on_death = sim.input(death(job, Cause::Network));

    let no_slot = no_slot(&[]);
    assert_eq!(
        on_green[1..],
        [
            job_held(56, no_slot.clone()),
            fill_stopped(IdleReason::Limit, no_slot.clone(), 1)
        ]
    );
    assert_eq!(held, Some(no_slot));
    assert_eq!(launched, None);
    // 5 min, plus 56 s of jitter from the job id.
    assert_eq!(
        on_death.last(),
        Some(&job_held(56, backoff(T0 + Span::secs(356))))
    );
    sim.assert_replays();
}

#[test]
fn a_tier_with_no_runtime_is_held_without_the_name_of_one() {
    let mut sim = Sim::ready();

    let (_, decisions) = place_review(&mut sim, head(7, HEAD));

    let no_runtime = Binding::Runtime {
        runtime: None,
        tags: Tags::new(),
    };
    assert_eq!(
        decisions,
        [
            job_held(13, no_runtime.clone()),
            fill_stopped(IdleReason::Limit, no_runtime, 0),
            EventBody::AlertRaised(Alert {
                kind: AlertKind::Unfittable,
                subject: Subject::Job { job_id: JobId(13) },
                detail: "`tiers.complex` names no runtime".into(),
            })
        ]
    );
}

/// F5-J153: work that waits for a tier says so, and nobody hears of a tier that
/// nothing waits for.
#[test]
fn an_alert_names_each_tier_that_waiting_work_lacks_and_no_other() {
    let no_model = |subject, tier: &str| Alert {
        kind: AlertKind::Unfittable,
        subject,
        detail: format!("`tiers.{tier}` names no runtime"),
    };
    let mut no_tier = config(None);
    no_tier.tiers.clear();
    let mut sim = Sim::ready_with(no_tier);
    assert_eq!(sim.state.alerts, []);

    sim.input(add_task(1, Priority::P2));
    let decisions = sim.input(raised("D-1"));

    let drafter = decisions.iter().find_map(|body| {
        let EventBody::JobCreated(job) = body else {
            return None;
        };
        Some(Subject::Job { job_id: job.job_id })
    });
    let row = Subject::Task { task_id: TaskId(1) };
    assert_eq!(
        sim.state.alerts,
        [
            no_model(row, "standard"),
            no_model(drafter.unwrap(), "complex")
        ]
    );
    sim.boot(config_with_complex(None));
    assert_eq!(sim.state.alerts, []);
}

#[test]
fn a_pool_the_state_does_not_hold_is_stale() {
    let (mut sim, _) = full_host();
    sim.input(add_task(2, Priority::P2));
    let standard = sim.state.config.tiers.get_mut(&Tier::Standard).unwrap();
    standard[0].pool = Some(POOL.into());

    let bindings: Vec<Binding> = Board::of(&sim.state).held().map(|h| h.binding).collect();

    assert_eq!(bindings, [usage(UsageHold::Stale)]);
}

#[test]
fn the_first_filter_and_then_the_first_gate_binds() {
    // T-2 has all three filters against it, under a STOP and on a full host.
    let (mut sim, first) = full_host();
    let mut row = task(2, Priority::P2);
    row.deps = vec![Edge::done(TaskId(1))];
    row.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(row));
    sim.input(stop_until(T0 + Span::hours(1)));
    sim.input(add_task(3, Priority::P2));
    let bindings = |state: &State| -> Vec<Binding> {
        Board::of(state).held().map(|held| held.binding).collect()
    };
    // No rule queues a row again while a dep of it is not done.
    let mut backing_off = sim.state.clone();
    let row = backing_off.tasks.get_mut(&TaskId(2)).unwrap();
    row.state = queued(Some(T0 + Span::secs(1)));

    let in_backoff = bindings(&backing_off);
    let before = bindings(&sim.state);
    finish(&mut sim, first);
    let after = bindings(&sim.state);

    let needs = Binding::Needs {
        decisions: [DecisionId::from("D-1")].into(),
    };
    let stop = hard_stop(T0 + Span::hours(1));
    assert_eq!(in_backoff, [backoff(T0 + Span::secs(1)), stop.clone()]);
    assert_eq!(before, [deps(&[1]), stop.clone()]);
    assert_eq!(after, [needs, stop]);
}

/// T-1 with a red PR, on `sim`.
fn red_pr(sim: &mut Sim) {
    let at = sim.start_task(1);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
}

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    })
}

#[test]
fn an_unstick_is_held_by_each_gate_in_turn_and_keeps_waiting() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    red_pr(&mut sim);
    sim.input(with_slots(0));
    let until = T0 + Span::hours(1);
    sim.input(stop_until(until));
    sim.input(sample(95, 10, T0));

    let under_stop = sim.input(unstick());
    let on_clear = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));
    let on_sample = sim.input(sample(10, 10, T0));
    let requested = sim.state.tasks[&TaskId(1)].unstick.clone();
    let on_slot = sim.input(with_slots(1));

    assert_eq!(under_stop[0], row_held(1, hard_stop(until)));
    assert_eq!(names(&under_stop[1..]), ["alert.cleared"]);
    assert_eq!(on_clear, vec![row_held(1, stopped(T0 + Span::hours(5)))]);
    assert_eq!(on_sample, vec![row_held(1, no_slot(&["linux"]))]);
    assert_eq!(requested.unwrap().reason, "red PR");
    let new = sim.current(1);
    assert!(on_slot.contains(&attempt_created(new, "h1", AttemptReason::Unstick)));
    assert!(!on_slot.iter().any(holds), "{on_slot:?}");
    assert_eq!(held_of(&sim, 1), None);
    sim.assert_replays();
}

#[test]
fn a_cancelled_unstick_is_held_no_longer() {
    let mut sim = Sim::ready();
    red_pr(&mut sim);
    sim.input(stop_until(T0 + Span::hours(1)));
    sim.input(unstick());
    let waiting = held_of(&sim, 1);

    sim.input(green(HEAD));

    assert_eq!(waiting, Some(hard_stop(T0 + Span::hours(1))));
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(held_of(&sim, 1), None);
}

/// Stores the state as the projection does, reads it back, and boots.
fn restart(sim: &mut Sim) -> Vec<EventBody> {
    let stored = serde_json::to_value(&sim.state).unwrap();
    sim.state = serde_json::from_value(stored).unwrap();
    let config = sim.state.config.clone();
    let mut decisions = sim.boot(config);
    decisions.extend(sim.tick());
    decisions.extend(sim.input(with_slots(0)));
    decisions
}

#[test]
fn a_core_restart_repeats_no_reason_that_still_holds() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    red_pr(&mut sim);
    sim.input(with_slots(0));
    sim.input(unstick());
    sim.input(waiting_for(2, &[1]));
    let on_add = sim.input(add_task(3, Priority::P2));

    let on_full_host = restart(&mut sim);
    let on_stop = sim.input(sample(95, 10, T0));
    let on_stopped_pool = restart(&mut sim);

    assert_eq!(on_add[..1], [row_held(3, no_slot(&["linux"]))]);
    assert!(!on_full_host.iter().any(holds), "{on_full_host:?}");
    let stop = stopped(T0 + Span::hours(5));
    assert_eq!(on_stop[..2], [row_held(1, stop.clone()), row_held(3, stop)]);
    assert_eq!(on_stop.len(), 3);
    assert!(!on_stopped_pool.iter().any(holds), "{on_stopped_pool:?}");
    sim.assert_replays();
}

/// No host has registered with the new core yet, so for a while the reason is
/// another one.
#[test]
fn a_restart_changes_a_wait_for_room_until_the_host_is_back() {
    let mut sim = Sim::ready();
    sim.input(register("h1", 4, &[]));
    let first = sim.start_task(1);
    sim.input(add_task(2, Priority::P2));
    assert_eq!(held_of(&sim, 2), Some(no_room()));

    let on_boot = sim.boot(config(None));
    let on_register = sim.input(EventBody::HostRegistered(HostRegistered {
        running: vec![],
        ..registration("h1", 4, &[first])
    }));

    assert_eq!(
        on_boot,
        vec![
            row_held(2, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 1)
        ]
    );
    // T-1 dies with the restart and takes the room again.
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(
        on_register[on_register.len() - 2..],
        [
            row_held(2, no_room()),
            fill_stopped(IdleReason::Limit, no_room(), 1)
        ]
    );
}

#[test]
fn a_gate_that_flips_records_one_event_per_waiting_row_and_no_pass_repeats_it() {
    const ROWS: usize = 40;
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    sim.input(with_slots(0));
    for n in 1..=40 {
        sim.input(add_task(n, Priority::P2));
    }
    // A row that a filter holds does not see the gate flip.
    sim.input(waiting_for(41, &[1]));
    let count = |events: Vec<EventBody>| events.iter().filter(|e| holds(e)).count();

    let to_stop = count(sim.input(sample(95, 10, T0)));
    let same_state: usize = (0..20).map(|_| count(sim.input(sample(96, 10, T0)))).sum();
    let ticks: usize = (0..20).map(|_| count(sim.tick())).sum();
    let back = count(sim.input(sample(10, 10, T0)));

    assert_eq!((to_stop, same_state, ticks, back), (ROWS, 0, 0, ROWS));
}
