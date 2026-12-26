//! Flow 4 §6: why a pass stopped launching, and the alerts of a factory that
//! stands still.

mod common;
use common::*;
use fc_domain::binding::{Binding, BindingKind, IdleReason};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::*;
use serde_json::json;

const ONE_MS: Span = Span(1);

fn just_under(span: Span) -> Span {
    Span(span.0 - ONE_MS.0)
}

fn fills(events: &[EventBody]) -> Vec<&FillStopped> {
    events
        .iter()
        .filter_map(|event| {
            let EventBody::FillStopped(fill) = event else {
                return None;
            };
            Some(fill)
        })
        .collect()
}

/// The alerts that stand of the three kinds of this file.
fn alerts(sim: &Sim) -> Vec<Alert> {
    let of_fill = |alert: &&Alert| {
        matches!(
            alert.kind,
            AlertKind::FillViolation | AlertKind::Idle | AlertKind::ReservationWait
        )
    };
    sim.state.alerts.iter().filter(of_fill).cloned().collect()
}

/// Every raise and clear of those alerts in the log of the run.
fn alert_changes(sim: &Sim) -> usize {
    let changes = sim.log.iter().filter(|event| {
        matches!(
            &event.body,
            EventBody::AlertRaised(alert) | EventBody::AlertCleared(alert)
                if matches!(
                    alert.kind,
                    AlertKind::FillViolation | AlertKind::Idle | AlertKind::ReservationWait
                )
        )
    });
    changes.count()
}

fn idle(detail: &str) -> Alert {
    Alert {
        kind: AlertKind::Idle,
        subject: Subject::Core,
        detail: detail.into(),
    }
}

fn no_room_since(n: u64, since: Timestamp) -> Alert {
    Alert {
        kind: AlertKind::ReservationWait,
        subject: Subject::Task { task_id: TaskId(n) },
        detail: format!(
            "waits since {}. That counts the time in which a file or the area of the task was \
             taken, no host had a free slot, or the pace let only 2 jobs start in 30 min",
            since.0
        ),
    }
}

/// A `Register` of `h1` with `cores` cores and `slots` slots.
fn host_with(cores: u32, slots: u32, running: &[AttemptRef]) -> EventBody {
    let mut registration = registration("h1", cores, running);
    registration.runtimes = vec![runtime(true, slots)];
    EventBody::HostRegistered(registration)
}

fn finish(sim: &mut Sim, at: AttemptRef) -> Vec<EventBody> {
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ))
}

fn row(n: u64, change: impl FnOnce(&mut TaskCreated)) -> EventBody {
    let mut row = task(n, Priority::P2);
    change(&mut row);
    EventBody::TaskCreated(row)
}

fn waiting_for(n: u64, dep: u64) -> EventBody {
    row(n, |row| row.deps = vec![Edge::done(TaskId(dep))])
}

fn tagged(n: u64, tag: &str) -> EventBody {
    row(n, |row| row.required_tags = [tag.to_owned()].into())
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

/// A sample at 95 % of the 5 h window, whose reset is at `resets_at`.
fn at_the_limit(resets_at: Option<Timestamp>) -> EventBody {
    let mut body = sample(95, 10, T0);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h.resets_at = resets_at;
    }
    body
}

/// T-1 with a red PR, and with an `unstick` that no slot takes.
fn waiting_unstick(sim: &mut Sim, cores: u32, slots: u32) {
    let at = sim.start_task(1);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(host_with(cores, slots, &[]));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
}

// ---------- fill.stopped ----------

#[test]
fn a_factory_starts_short_of_work_and_records_no_reason_for_it() {
    let sim = Sim::ready();

    let decided: Vec<EventBody> = sim.log.iter().map(|event| event.body.clone()).collect();

    assert_eq!(fills(&decided), Vec::<&FillStopped>::new());
    assert_eq!(sim.state.fill, state::Fill::default());
}

#[test]
fn a_full_host_stops_the_pass_until_the_last_candidate_launches() {
    let mut sim = Sim::ready();
    sim.input(host_with(16, 1, &[]));
    let first = sim.start_task(1);

    let on_second = sim.input(add_task(2, Priority::P2));
    let on_third = sim.input(add_task(3, Priority::P2));
    let on_first_end = finish(&mut sim, first);
    let second = sim.current(2);
    sim.start(second);
    let on_second_end = finish(&mut sim, second);

    let full = no_slot(&["linux"]);
    assert_eq!(
        on_second,
        vec![
            row_held(2, full.clone()),
            fill_stopped(IdleReason::Limit, full.clone(), 1)
        ]
    );
    // One row more is another number and no other reason, and so is a row that
    // takes the slot of the one before it.
    assert_eq!(on_third, vec![row_held(3, full)]);
    assert_eq!(fills(&on_first_end), Vec::<&FillStopped>::new());
    assert_eq!(on_second_end.last(), Some(&shortage(1)));
    sim.assert_replays();
}

#[test]
fn the_gate_that_holds_the_most_is_the_reason_and_the_first_gate_wins_a_tie() {
    // 6 cores: the first row takes 4, and the next one lacks room.
    let mut sim = Sim::ready();
    sim.input(host_with(6, 4, &[]));
    sim.start_task(1);

    let no_room_alone = sim.input(add_task(2, Priority::P2));
    let tie = sim.input(tagged(3, "gpu"));
    let more_without_a_host = sim.input(tagged(4, "arm"));
    let tie_again = sim.input(add_task(5, Priority::P2));
    let more_without_room = sim.input(add_task(6, Priority::P2));

    let fill = |binding: Binding, held: &[(BindingKind, u32)]| FillStopped {
        idle_reason: IdleReason::Limit,
        binding: Some(binding),
        held: held.iter().copied().collect(),
        waiting: [].into(),
        live_attempts: 1,
    };
    let (runtime, reservation) = (BindingKind::Runtime, BindingKind::Reservation);
    assert_eq!(
        fills(&no_room_alone),
        [&fill(no_room(), &[(reservation, 1)])]
    );
    assert_eq!(
        fills(&tie),
        [&fill(no_slot(&["gpu"]), &[(runtime, 1), (reservation, 1)])]
    );
    assert_eq!(fills(&more_without_a_host), Vec::<&FillStopped>::new());
    assert_eq!(fills(&tie_again), Vec::<&FillStopped>::new());
    assert_eq!(
        fills(&more_without_room),
        [&fill(no_room(), &[(runtime, 2), (reservation, 3)])]
    );
}

#[test]
fn rows_that_only_wait_are_a_shortage_and_leave_the_queue_dry() {
    let mut sim = Sim::ready();
    let until = T0 + Span::hours(1);
    let dry = |sim: &Sim| Board::of(&sim.state).queue_is_dry();
    sim.start_task(1);
    let empty = dry(&sim);
    let on_wait = sim.input(waiting_for(2, 1));
    sim.input(waiting_for(3, 1));
    let only_waiting = dry(&sim);
    sim.input(stop_until(until));
    sim.input(add_task(4, Priority::P2));
    let under_a_stop = dry(&sim);

    let on_clear = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));

    assert_eq!((empty, only_waiting, under_a_stop), (true, true, false));
    assert_eq!(fills(&on_wait), Vec::<&FillStopped>::new());
    assert_eq!(
        fills(&on_clear),
        [&FillStopped {
            idle_reason: IdleReason::Shortage,
            binding: None,
            held: [].into(),
            waiting: [(BindingKind::Deps, 2)].into(),
            live_attempts: 2,
        }]
    );
}

#[test]
fn the_reason_has_the_numbers_of_its_own_pass() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let (first_end, later_end) = (T0 + Span::hours(1), T0 + Span::hours(2));
    sim.input(host_with(16, 0, &[]));
    sim.input(add_task(1, Priority::P2));
    sim.input(stop_until(first_end));
    // Another end of the STOP is no other reason: T-1 keeps the first one.
    let prolonged = sim.input(stop_until(later_end));

    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));
    let again = sim.input(stop_until(later_end));

    assert_eq!(prolonged, vec![]);
    assert_eq!(
        again,
        vec![
            row_held(1, hard_stop(later_end)),
            fill_stopped(IdleReason::Stop, hard_stop(later_end), 0)
        ]
    );
}

#[test]
fn an_unstick_that_waits_is_no_reason_and_no_candidate() {
    let mut sim = Sim::ready();
    waiting_unstick(&mut sim, 16, 0);

    assert_eq!(sim.state.fill.binding, None);
    assert!(Board::of(&sim.state).queue_is_dry());
}

#[test]
fn a_gate_that_flips_records_one_reason_whatever_the_number_of_rows() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    sim.input(host_with(16, 0, &[]));
    for n in 1..=20 {
        sim.input(add_task(n, Priority::P2));
    }

    let to_stop = sim.input(sample(95, 10, T0));
    let quiet: usize = (0..20).map(|_| sim.input(sample(96, 10, T0)).len()).sum();
    let back = sim.input(sample(10, 10, T0));

    let counts = |events: &[EventBody]| (events.len(), fills(events).len());
    assert_eq!(counts(&to_stop), (21, 1));
    assert_eq!(quiet, 0);
    assert_eq!(counts(&back), (21, 1));
}

/// Stores the state as the projection does, and boots on it.
fn restart(sim: &mut Sim) -> Vec<EventBody> {
    let config = sim.state.config.clone();
    if let Ok(state) = serde_json::to_value(&sim.state).and_then(serde_json::from_value) {
        sim.state = state;
    }
    sim.boot(config)
}

#[test]
fn a_core_restart_repeats_neither_the_reason_nor_its_alert() {
    let mut sim = Sim::ready();
    sim.input(tagged(1, "gpu"));
    sim.wait(Span::hours(2));
    let before = sim.state.fill.clone();

    let on_boot = restart(&mut sim);
    let on_register = sim.input(register("h1", 16, &[]));

    assert_eq!(on_boot, vec![]);
    assert_eq!(on_register.len(), 1, "{on_register:?}");
    assert_eq!(sim.state.fill, before);
    assert_eq!(alerts(&sim).len(), 1);
    assert_eq!(alert_changes(&sim), 1);
    sim.assert_replays();
}

#[test]
fn fill_stopped_is_stored_with_its_reason_and_its_counts() {
    let body = EventBody::FillStopped(FillStopped {
        idle_reason: IdleReason::Limit,
        binding: Some(no_slot(&["linux"])),
        held: [(BindingKind::Runtime, 2), (BindingKind::Reservation, 1)].into(),
        waiting: [(BindingKind::Deps, 3)].into(),
        live_attempts: 1,
    });

    assert_eq!(
        serde_json::to_value(&body).ok(),
        Some(json!({
            "type": "fill.stopped", "version": 1,
            "payload": {
                "idle_reason": "limit",
                "binding": {"kind": "runtime", "runtime": "claude-cli", "tags": ["linux"]},
                "held": {"runtime": 2, "reservation": 1},
                "waiting": {"deps": 3},
                "live_attempts": 1
            }
        }))
    );
    let shortage = serde_json::to_value(shortage(0)).ok();
    assert_eq!(
        shortage,
        Some(json!({
            "type": "fill.stopped", "version": 1,
            "payload": {
                "idle_reason": "shortage", "binding": null, "held": {}, "waiting": {},
                "live_attempts": 0
            }
        }))
    );
}

// ---------- idle ----------

#[test]
fn an_empty_factory_is_idle_2_h_after_its_boot_until_work_comes() {
    let mut sim = Sim::ready();

    let early = sim.wait(just_under(Span::hours(2)));
    let due = sim.state.next_due();
    let on_time = sim.wait(ONE_MS);
    let standing = sim.wait(Span::hours(3));
    let on_task = sim.input(add_task(1, Priority::P2));

    let idle = idle("nothing runs since 1797000000000: shortage");
    assert_eq!(early, vec![]);
    assert_eq!(due, Some(T0 + Span::hours(2)));
    assert_eq!(on_time, vec![EventBody::AlertRaised(idle.clone())]);
    assert_eq!(standing, vec![]);
    assert_eq!(on_task.last(), Some(&EventBody::AlertCleared(idle)));
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim.assert_replays();
}

#[test]
fn a_run_that_ends_after_3_h_leaves_an_idle_factory_2_h_later() {
    let (mut sim, at) = Sim::running();
    for turn_no in 1..=12 {
        sim.wait(Span::mins(15));
        if turn_no < 12 {
            sim.input(turn(at, turn_no));
        }
    }
    let end = sim.clock;
    finish(&mut sim, at);

    sim.wait(just_under(Span::hours(2)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(end, T0 + Span::hours(3));
    assert_eq!(early, vec![]);
    let detail = format!("nothing runs since {}: shortage", end.0);
    assert_eq!(alerts(&sim), vec![idle(&detail)]);
}

#[test]
fn a_live_attempt_keeps_the_factory_from_being_idle() {
    let mut sim = Sim::ready();
    sim.input(host_with(16, 1, &[]));
    let at = sim.start_task(1);
    sim.input(add_task(2, Priority::P2));

    for turn_no in 1..=9 {
        sim.wait(Span::mins(15));
        sim.input(turn(at, turn_no));
    }

    assert_eq!(alerts(&sim), vec![]);
}

#[test]
fn a_new_reason_does_not_start_the_2_h_again() {
    let mut sim = Sim::ready();
    sim.wait(Span::hours(1));
    sim.input(tagged(1, "gpu"));

    sim.wait(just_under(Span::hours(1)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(early, vec![]);
    assert_eq!(
        alerts(&sim),
        vec![idle("nothing runs since 1797000000000: limit")]
    );
}

/// T-1 needs 4 cores, `h1` has 2, and `h2` with its 16 is lost. Nothing has run
/// since `T0`, 10 min ago.
fn no_host_with_room() -> Sim {
    let mut sim = Sim::ready();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.input(host_with(2, 4, &[]));
    let lost = T0 + knobs::HOST_LOST;
    while sim.clock < lost {
        sim.advance(Span::secs(20));
        sim.input(heartbeat("h1"));
    }
    sim.input(add_task(1, Priority::P2));
    sim
}

/// The reasons of the log, each with the kind of binding it cites.
fn reasons(sim: &Sim) -> Vec<(IdleReason, Option<BindingKind>)> {
    let decided: Vec<EventBody> = sim.log.iter().map(|event| event.body.clone()).collect();
    fills(&decided)
        .iter()
        .map(|fill| (fill.idle_reason, fill.binding.as_ref().map(Binding::kind)))
        .collect()
}

const NO_SLOT: (IdleReason, Option<BindingKind>) = (IdleReason::Limit, Some(BindingKind::Runtime));
const NO_ROOM: (IdleReason, Option<BindingKind>) =
    (IdleReason::Limit, Some(BindingKind::Reservation));

#[test]
fn a_host_that_misses_its_lease_now_and_then_leaves_the_factory_idle() {
    let mut sim = no_host_with_room();
    let start = sim.clock;

    for _ in 0..3 {
        sim.wait(Span::mins(110));
        // No heartbeat for 40 s: `h1` is suspect, and comes back.
        sim.advance(Span::secs(40)).tick();
        sim.input(heartbeat("h1"));
    }

    assert_eq!(
        reasons(&sim),
        [
            NO_ROOM, NO_SLOT, NO_ROOM, NO_SLOT, NO_ROOM, NO_SLOT, NO_ROOM
        ]
    );
    let since_boot = idle("nothing runs since 1797000000000: limit");
    assert_eq!(alerts(&sim), vec![since_boot, no_room_since(1, start)]);
    // Each was raised once, and no flip cleared it.
    assert_eq!(alert_changes(&sim), 2);
    sim.assert_replays();
}

#[test]
fn a_core_that_restarts_now_and_then_leaves_the_factory_idle() {
    let mut sim = no_host_with_room();
    let start = sim.clock;

    for _ in 0..3 {
        sim.wait(Span::mins(110));
        restart(&mut sim);
        sim.input(host_with(2, 4, &[]));
    }

    assert_eq!(
        reasons(&sim),
        [
            NO_ROOM, NO_SLOT, NO_ROOM, NO_SLOT, NO_ROOM, NO_SLOT, NO_ROOM
        ]
    );
    let since_boot = idle("nothing runs since 1797000000000: limit");
    assert_eq!(alerts(&sim), vec![since_boot, no_room_since(1, start)]);
    assert_eq!(alert_changes(&sim), 2);
}

#[test]
fn another_limit_is_the_same_reason_for_the_2_h() {
    let mut sim = no_host_with_room();
    sim.wait(Span::hours(1));

    // Two rows without a host outnumber the one without room.
    sim.input(tagged(2, "gpu"));
    sim.input(tagged(3, "gpu"));
    sim.wait(just_under(Span::mins(50)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(reasons(&sim), [NO_ROOM, NO_SLOT]);
    assert_eq!(early, vec![]);
    let since_boot = idle("nothing runs since 1797000000000: limit");
    assert_eq!(alerts(&sim), vec![since_boot]);
}

#[test]
fn another_pool_is_the_same_reason_for_the_2_h() {
    let mut config = config(Some("subscription:acct"));
    let mut other = config
        .tiers
        .get(&Tier::Standard)
        .cloned()
        .unwrap_or_default();
    for choice in &mut other {
        choice.pool = Some("subscription:other".into());
    }
    config.tiers.insert(Tier::Complex, other);
    let mut sim = Sim::ready_with(config);
    place_review(&mut sim, head(7, HEAD));
    sim.wait(Span::hours(1));

    // The row goes before the job, and its pool is another one.
    let on_row = sim.input(add_task(1, Priority::P0));
    sim.wait(just_under(Span::hours(1)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(fills(&on_row).len(), 1);
    assert_eq!(early, vec![]);
    assert_eq!(
        alerts(&sim),
        vec![idle("nothing runs since 1797000000000: usage")]
    );
}

#[test]
fn a_stop_starts_the_2_h_of_the_reason_after_it() {
    let mut sim = no_host_with_room();
    sim.wait(Span::hours(1));
    let until = sim.clock + Span::mins(30);
    sim.input(stop_until(until));
    sim.wait(Span::mins(30));

    sim.wait(just_under(Span::hours(2)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(early, vec![]);
    let detail = format!("nothing runs since {}: limit", until.0);
    assert_eq!(alerts(&sim), vec![idle(&detail)]);
}

#[test]
fn a_reset_that_became_known_later_starts_the_2_h_too() {
    let mut sim = Sim::ready_on_subscription();
    let reset = T0 + Span::hours(5);
    sim.input(at_the_limit(None));
    sim.input(add_task(1, Priority::P2));
    sim.input(at_the_limit(Some(reset)));

    sim.wait(Span::hours(5));
    sim.wait(just_under(Span::hours(2)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(early, vec![]);
    let detail = format!("nothing runs since {}: usage", reset.0);
    assert_eq!(alerts(&sim), vec![idle(&detail)]);
}

#[test]
fn an_unstick_that_a_stop_holds_has_an_end_ahead() {
    let mut sim = Sim::ready();
    waiting_unstick(&mut sim, 16, 0);
    sim.input(stop_until(T0 + Span::hours(5)));

    sim.wait(just_under(Span::hours(5)));

    assert_eq!(sim.state.fill.binding, None);
    assert_eq!(alert_changes(&sim), 0);
}

#[test]
fn a_stop_with_its_end_ahead_is_not_idle() {
    let mut sim = Sim::ready();
    sim.input(stop_until(T0 + Span::hours(5)));
    sim.input(add_task(1, Priority::P2));

    let during = sim.wait(just_under(Span::hours(5)));
    sim.wait(ONE_MS);

    assert_eq!(during, vec![]);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(alert_changes(&sim), 0);
}

#[test]
fn a_stopped_pool_with_its_reset_ahead_is_not_idle_and_goes_stale_at_the_reset() {
    let mut sim = Sim::ready_on_subscription();
    let reset = T0 + Span::hours(5);
    sim.input(at_the_limit(Some(reset)));
    sim.input(add_task(1, Priority::P2));

    sim.wait(Span::hours(5));
    let at_the_reset = alerts(&sim);
    sim.wait(just_under(Span::hours(2)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    // The stale pool is a new reason, and the probe has 2 h to end it.
    assert_eq!((at_the_reset, early), (vec![], vec![]));
    let detail = format!("nothing runs since {}: usage", reset.0);
    assert_eq!(alerts(&sim), vec![idle(&detail)]);
}

#[test]
fn a_stale_pool_has_no_end_and_is_idle() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(add_task(1, Priority::P2));

    sim.wait(just_under(Span::hours(2)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    assert_eq!(early, vec![]);
    assert_eq!(
        alerts(&sim),
        vec![idle("nothing runs since 1797000000000: usage")]
    );
}

#[test]
fn a_stopped_pool_is_idle_only_while_its_reset_is_unknown() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(at_the_limit(None));
    sim.input(add_task(1, Priority::P2));
    sim.wait(Span::hours(2));
    let unknown = alerts(&sim);

    // The binding of the row and the reason of the pass stay the same.
    let known = sim.input(at_the_limit(Some(T0 + Span::hours(5))));

    let idle = idle("nothing runs since 1797000000000: usage");
    assert_eq!(unknown, vec![idle.clone()]);
    assert_eq!(known, vec![EventBody::AlertCleared(idle)]);
}

#[test]
fn a_shortage_with_a_backoff_that_ends_is_not_idle() {
    let mut sim = Sim::ready();
    // Four network deaths: the next backoff is 2 h, and then 6 h.
    sim.input(add_task(1, Priority::P2));
    for _ in 0..4 {
        let at = sim.current(1);
        sim.start(at);
        sim.input(death(at, Cause::Network));
        sim.wait(Span::mins(121));
    }
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    sim.input(waiting_for(2, 1));

    sim.wait(Span::hours(5));

    assert_eq!(sim.state.fill.binding, None);
    assert!(matches!(
        sim.task_state(1),
        TaskState::Queued {
            not_before: Some(_)
        }
    ));
    assert_eq!(alert_changes(&sim), 0);
}

#[test]
fn a_shortage_of_rows_that_wait_for_a_decision_is_idle() {
    let mut sim = Sim::ready();
    sim.input(row(1, |row| row.needs = vec!["D-1".into()]));

    sim.wait(Span::hours(2));

    assert_eq!(
        alerts(&sim),
        vec![idle("nothing runs since 1797000000000: shortage")]
    );
}

// ---------- reservation-wait ----------

/// `h1` has 6 cores. T-1 runs on 4 of them, and T-2 lacks room from `T0` on.
fn no_room_for_the_second() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready();
    sim.input(host_with(6, 4, &[]));
    let first = sim.start_task(1);
    sim.input(add_task(2, Priority::P2));
    (sim, first)
}

/// Lets `span` pass while `at` keeps working.
fn work_on(sim: &mut Sim, at: AttemptRef, span: Span) {
    let end = sim.clock + span;
    while sim.clock < end {
        sim.wait(Span(end.0 - sim.clock.0).min(Span::mins(15)));
        sim.input(turn(at, 1));
    }
}

#[test]
fn a_row_that_lacks_room_for_3_h_raises_an_alert_until_it_launches() {
    let (mut sim, first) = no_room_for_the_second();
    // T-1 dies and starts again later, so its own cap is not at the 3 h.
    work_on(&mut sim, first, Span::mins(10));
    sim.input(death(first, Cause::InvalidResult));
    let first = sim.current(1);
    sim.start(first);

    work_on(&mut sim, first, just_under(Span::mins(170)));
    let early = alerts(&sim);
    let due = sim.state.next_due();
    let at_3_h = sim.advance(ONE_MS).tick();
    let waiting = alerts(&sim);
    let on_death = sim.input(death(first, Cause::InvalidResult));

    assert_eq!(early, vec![]);
    assert_eq!(due, Some(T0 + Span::hours(3)));
    assert!(at_3_h.contains(&EventBody::AlertRaised(no_room_since(2, T0))));
    assert_eq!(waiting, vec![no_room_since(2, T0)]);
    // T-1 is older and takes its room again: T-2 still waits.
    assert_eq!(sim.task_state(2), queued(None));
    assert!(!on_death.contains(&EventBody::AlertCleared(no_room_since(2, T0))));
    let relaunched = sim.current(1);
    sim.start(relaunched);
    let on_finish = finish(&mut sim, relaunched);
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert!(on_finish.contains(&EventBody::AlertCleared(no_room_since(2, T0))));
    assert_eq!(alerts(&sim), vec![]);
    assert_eq!(alert_changes(&sim), 2);
    sim.assert_replays();
}

/// `h1` stays silent for 40 s, so no host takes a launch. It comes back, and
/// `at` works on.
fn miss_the_lease(sim: &mut Sim, at: AttemptRef) -> Vec<EventBody> {
    let decisions = sim.advance(Span::secs(40)).tick();
    sim.input(heartbeat("h1"));
    sim.input(turn(at, 1));
    decisions
}

#[test]
fn a_wait_for_room_goes_on_through_a_time_without_a_slot() {
    let (mut sim, first) = no_room_for_the_second();
    work_on(&mut sim, first, Span::hours(1));

    let on_silence = miss_the_lease(&mut sim, first);

    assert!(on_silence.contains(&row_held(2, no_slot(&["linux"]))));
    let hold = sim.state.tasks.get(&TaskId(2)).and_then(|t| t.held.clone());
    assert_eq!(
        hold,
        Some(state::Hold {
            binding: no_room(),
            since: sim.clock,
            no_room_since: Some(T0),
        })
    );
}

/// Another row takes T-2's file for a while, and another two its area. In a
/// busy repo that happens all the time, and it would keep the alert away.
#[test]
fn a_wait_for_room_goes_on_while_a_file_or_the_area_is_taken() {
    let (mut sim, first) = no_room_for_the_second();
    work_on(&mut sim, first, Span::hours(1));
    let held = |sim: &Sim| sim.state.tasks.get(&TaskId(2)).and_then(|t| t.held.clone());
    let bindings = [
        Binding::Overlap {
            file: "src/a.rs".into(),
            task_id: TaskId(1),
            files_unknown: false,
        },
        Binding::AreaCap {
            area: "core".into(),
            running: [TaskId(3), TaskId(4)].into(),
        },
    ];
    for binding in bindings {
        let body = row_held(2, binding.clone());
        sim.state.apply(&Event {
            seq: sim.state.last_seq + 1,
            recorded_at: sim.clock,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
        let no_room_since = Some(T0);
        assert_eq!(
            held(&sim),
            Some(state::Hold {
                binding,
                since: sim.clock,
                no_room_since,
            })
        );
    }
}

/// No slot at the end of the 3 h: the alert waits until room is what lacks.
/// From then on it stands, also while no slot is free.
#[test]
fn the_alert_comes_while_room_lacks_and_stands_while_no_slot_is_free() {
    let (mut sim, first) = no_room_for_the_second();
    // The run outlives its wall cap while a tool runs.
    sim.input(tool_use(first, "toolu_1"));
    sim.wait(just_under(Span::hours(3)));
    let due = sim.state.next_due();
    sim.advance(Span::secs(40)).tick();
    let without_a_slot = (alerts(&sim), sim.state.next_due());
    let back = sim.input(heartbeat("h1"));
    let on_silence = sim.advance(Span::secs(40)).tick();
    let standing = alerts(&sim);

    let alert = no_room_since(2, T0);
    assert_eq!(due, Some(T0 + Span::hours(3)));
    assert_eq!(without_a_slot.0, vec![]);
    assert!(back.contains(&EventBody::AlertRaised(alert.clone())));
    assert!(on_silence.contains(&row_held(2, no_slot(&["linux"]))));
    assert_eq!(standing, vec![alert]);
    assert_eq!(alert_changes(&sim), 1);
    sim.assert_replays();
}

#[test]
fn a_row_that_waited_for_a_slot_starts_the_3_h_when_it_lacks_room() {
    let mut sim = Sim::ready();
    sim.input(host_with(6, 1, &[]));
    let first = sim.start_task(1);
    sim.input(add_task(2, Priority::P2));
    let held = |sim: &Sim| sim.state.tasks.get(&TaskId(2)).and_then(|t| t.held.clone());
    let without_a_slot = held(&sim);

    // The heartbeat offers 4 slots, so room is what lacks from here on.
    sim.advance(Span::secs(20));
    sim.input(heartbeat("h1"));

    assert_eq!(first, sim.current(1));
    assert_eq!(
        (without_a_slot, held(&sim)),
        (
            Some(state::Hold {
                binding: no_slot(&["linux"]),
                since: T0,
                no_room_since: None,
            }),
            Some(state::Hold {
                binding: no_room(),
                since: T0 + Span::secs(20),
                no_room_since: Some(T0 + Span::secs(20)),
            })
        )
    );
}

#[test]
fn a_stop_ends_the_wait_for_room() {
    let (mut sim, first) = no_room_for_the_second();
    work_on(&mut sim, first, Span::hours(1));
    let until = sim.clock + Span::mins(30);
    sim.input(stop_until(until));
    let under_the_stop = sim.state.tasks.get(&TaskId(2)).and_then(|t| t.held.clone());
    work_on(&mut sim, first, Span::mins(30));

    let after = sim.state.tasks.get(&TaskId(2)).and_then(|t| t.held.clone());
    assert_eq!(
        (under_the_stop, after),
        (
            Some(state::Hold {
                binding: hard_stop(until),
                since: T0 + Span::hours(1),
                no_room_since: None,
            }),
            Some(state::Hold {
                binding: no_room(),
                since: until,
                no_room_since: Some(until),
            })
        )
    );
}

#[test]
fn an_unstick_that_lacks_room_raises_the_alert_too() {
    let mut sim = Sim::ready();
    waiting_unstick(&mut sim, 2, 4);

    sim.wait(just_under(Span::hours(3)));
    let early = alerts(&sim);
    sim.wait(ONE_MS);

    let idle = idle("nothing runs since 1797000000000: shortage");
    assert_eq!(early, vec![idle.clone()]);
    assert_eq!(alerts(&sim), vec![idle, no_room_since(1, T0)]);
}

/// `Sim::ready` with `cores` cores on `h1`, and a job without a task. Returns the
/// decisions on the job.
fn with_a_review(cores: u32) -> (Sim, Vec<EventBody>) {
    let mut config = config(None);
    if let Some(choices) = config.tiers.get(&Tier::Standard).cloned() {
        config.tiers.insert(Tier::Complex, choices);
    }
    let mut sim = Sim::ready_with(config);
    sim.input(host_with(cores, 4, &[]));
    let (_, decisions) = place_review(&mut sim, head(7, HEAD));
    (sim, decisions)
}

#[test]
fn a_job_without_a_task_is_work_while_it_runs() {
    let (mut sim, _) = with_a_review(16);
    let review = sim.state.jobs.keys().next().map(|job| at(job.0, 1));
    let review = review.unwrap_or_else(|| panic!("no job was created"));
    sim.start(review);

    work_on(&mut sim, review, Span::mins(150));

    assert_eq!(sim.attempt_state(review), state::AttemptState::Running);
    assert_eq!(alert_changes(&sim), 0);
}

#[test]
fn a_job_without_a_task_lacks_room_and_stands_still_like_a_row() {
    let (mut sim, requested) = with_a_review(2);

    sim.wait(Span::hours(3));

    assert_eq!(fills(&requested).len(), 1);
    assert!(!Board::of(&sim.state).queue_is_dry());
    let job = sim.state.jobs.keys().next().copied();
    let kinds: Vec<(AlertKind, Option<Subject>)> = alerts(&sim)
        .into_iter()
        .map(|alert| (alert.kind, Some(alert.subject)))
        .collect();
    assert_eq!(
        kinds,
        [
            (AlertKind::Idle, Some(Subject::Core)),
            (
                AlertKind::ReservationWait,
                job.map(|job_id| Subject::Job { job_id })
            ),
        ]
    );
}

#[test]
fn every_row_that_lacks_room_gets_its_alert_in_one_pass() {
    let (mut sim, first) = no_room_for_the_second();
    for n in 3..=20 {
        sim.input(add_task(n, Priority::P2));
    }
    work_on(&mut sim, first, just_under(Span::hours(3)));

    sim.advance(ONE_MS).tick();

    let expected: Vec<Alert> = (2..=20).map(|n| no_room_since(n, T0)).collect();
    assert_eq!(alerts(&sim), expected);
}
