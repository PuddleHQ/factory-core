//! F5-J55: an online host that never reports the end of a run it was told to
//! kill. `KILL_DEADLINE` (5 min) after the order the core classifies the
//! death itself. The reservation stays charged until the host says that the
//! run is over, and an alert names the host until then.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
const J2: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 2,
};
const HEAD3: &str = "3333333333333333333333333333333333333333";
/// The idle kill of `hung` is ordered here.
const ORDERED: Timestamp = Timestamp(T0.0 + 20 * 60_000);

fn h1() -> HostId {
    "h1".into()
}

fn unanswered(at: AttemptRef, reason: &str) -> Alert {
    Alert {
        kind: AlertKind::KillUnanswered,
        subject: Subject::Host { host_id: h1() },
        detail: format!(
            "{at}: no end reported 300 s after its kill ({reason}); the run may still live, \
             and its reservation is kept"
        ),
    }
}

fn kill_ordered(at: AttemptRef, reason: KillReason) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: h1(),
        reason,
    })
}

/// T-1 runs as `J` on `h1`, and its idle kill is ordered at `ORDERED`.
fn hung() -> Sim {
    let (mut sim, at) = Sim::running();
    let order = sim.wait(Span::mins(20));
    assert_eq!(order, [kill_ordered(at, KillReason::HungIdle)]);
    sim
}

/// The first backoff of T-1 after an `unknown` death at `died`.
fn backoff_from(died: Timestamp) -> TaskState {
    queued(Some(died + Span::mins(5) + Span::secs(1)))
}

/// What the deadline decides for the hung run of `hung`.
fn dead_at_the_deadline() -> Vec<EventBody> {
    vec![
        classified(J, Cause::Unknown, AttestedBy::Core, true),
        changed(
            1,
            TaskState::Running,
            backoff_from(ORDERED + Span::mins(5)),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(J),
        row_held(1, backoff(ORDERED + Span::mins(10) + Span::secs(1))),
        EventBody::AlertRaised(unanswered(J, "hung-idle")),
    ]
}

fn released_and_cleared(at: AttemptRef, reason: &str) -> Vec<EventBody> {
    vec![
        released(at, ReleaseCause::Dead),
        EventBody::AlertCleared(unanswered(at, reason)),
    ]
}

#[test]
fn a_worker_whose_kill_is_never_answered_dies_five_minutes_after_the_order() {
    let mut sim = hung();

    let before = sim.wait(Span::secs(280));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, dead_at_the_deadline());
    assert_eq!(
        sim.attempt_state(J),
        state::AttemptState::Dead {
            cause: Cause::Unknown,
            counted: true
        }
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
    // The run may still live on the host, so its room is not given away.
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    assert_eq!(sim.state.last_run_end, Some(ORDERED + Span::mins(5)));
    sim.assert_replays();
}

#[test]
fn the_relaunch_runs_beside_the_reservation_of_the_run_that_may_still_live() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    let relaunch = sim.wait(Span::mins(6));

    assert_eq!(sim.current(1), J2);
    assert_eq!(
        relaunch.first(),
        Some(&attempt_created(J2, "h1", AttemptReason::Relaunch))
    );
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE.plus(WORKER_SIZE));
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

#[test]
fn a_review_whose_cancel_is_never_answered_ends_cancelled_at_the_deadline() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(observed(observation(HEAD, None)));
    let review = start_review(&mut sim, head(7, HEAD));
    let order = sim.input(observed(observation(HEAD2, None)));
    assert_eq!(order, [kill_ordered(review, KillReason::Cancelled)]);

    let before = sim.wait(Span::secs(280));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(
        at_the_deadline,
        [
            classified(review, Cause::Cancelled, AttestedBy::Core, false),
            job_finished(review.job_id.0, JobOutcome::Cancelled),
            revoke_ordered(review),
            EventBody::AlertRaised(unanswered(review, "cancelled")),
        ]
    );
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    sim.assert_replays();
}

#[test]
fn the_directory_of_a_review_is_cleaned_up_once_its_host_says_that_the_run_is_over() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(observed(observation(HEAD, None)));
    let review = start_review(&mut sim, head(7, HEAD));
    sim.input(observed(observation(HEAD2, None)));
    sim.wait(Span::mins(5));

    let while_it_may_live = sim.wait(Span::mins(30));
    let late = sim.input(death(review, Cause::Cancelled));

    assert_eq!(while_it_may_live, vec![]);
    assert_eq!(
        late,
        [
            released(review, ReleaseCause::Dead),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Job(review.job_id),
                host_id: h1(),
                paths: vec![],
            }),
            EventBody::AlertCleared(unanswered(review, "cancelled")),
        ]
    );
}

#[test]
fn the_worktrees_of_a_task_are_cleaned_up_once_its_host_says_that_the_run_is_over() {
    let mut sim = hung();
    sim.wait(Span::mins(11));
    sim.start(J2);
    let finish = worker_payload(&json!({"outcome": "finish"}));

    let done = sim.input(result(J2, finish, None));
    let late = sim.input(death(J, Cause::Unknown));

    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(
        done.iter()
            .find(|e| matches!(e, EventBody::CleanupRequested(_))),
        None
    );
    assert_eq!(
        late,
        [
            released(J, ReleaseCause::Dead),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Task(TaskId(1)),
                host_id: h1(),
                paths: vec!["/work/J-13/a1".into(), "/work/J-13/a2".into()],
            }),
            EventBody::AlertCleared(unanswered(J, "hung-idle")),
        ]
    );
}

#[test]
fn a_host_with_no_unanswered_kill_of_the_task_is_cleaned_up_at_once() {
    let mut sim = hung();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.wait(Span::mins(11));
    let relaunch = sim.state.attempt(J2).cloned().unwrap();
    sim.input(minted(J2));
    sim.input(accept(&relaunch.host_id.0, J2));
    sim.input(started(&relaunch.host_id.0, J2));
    let mut finish = result(J2, worker_payload(&json!({"outcome": "finish"})), None);
    let EventBody::ResultReceived(received) = &mut finish else {
        unreachable!("result() makes a result.received")
    };
    received.host_id = relaunch.host_id.clone();

    let done = sim.input(finish);

    assert_eq!(relaunch.host_id, HostId::from("h2"));
    assert_eq!(
        done.iter()
            .filter(|e| matches!(e, EventBody::CleanupRequested(_)))
            .collect::<Vec<_>>(),
        [&EventBody::CleanupRequested(CleanupRequested {
            of: CleanupOf::Task(TaskId(1)),
            host_id: "h2".into(),
            paths: vec!["/work/J-13/a2".into()],
        })]
    );
}

#[test]
fn a_death_that_comes_in_time_is_classified_as_before_and_raises_nothing() {
    let mut sim = hung();
    sim.wait(Span::secs(280));

    let answered = sim.input(death(J, Cause::Unknown));
    let later = sim.wait(Span::mins(1));

    assert_eq!(
        answered,
        [
            classified(J, Cause::Unknown, AttestedBy::Daemon, true),
            released(J, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                backoff_from(ORDERED + Span::secs(280)),
                TransitionCause::Relaunch,
            ),
            revoke_ordered(J),
            row_held(
                1,
                backoff(ORDERED + Span::secs(280) + Span::mins(5) + Span::secs(1))
            ),
        ]
    );
    assert_eq!(later, vec![]);
    assert_eq!(sim.state.alerts, []);
}

#[test]
fn a_late_death_releases_the_reservation_and_is_not_counted_again() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    sim.wait(Span::mins(1));
    let late = sim.input(death(J, Cause::Unknown));
    let again = sim.input(death(J, Cause::Unknown));

    assert_eq!(late, released_and_cleared(J, "hung-idle"));
    assert_eq!(again, vec![]);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
    assert_eq!(sim.state.reserved_on(&h1()), Size::default());
    // For the idle clock the run ended at its death.
    assert_eq!(sim.state.last_run_end, Some(ORDERED + Span::mins(5)));
    assert_eq!(sim.task_state(1), backoff_from(ORDERED + Span::mins(5)));
    sim.assert_replays();
}

#[test]
fn a_late_result_releases_the_reservation_and_is_not_applied() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    let late = sim.input(finish_with_branch(J, HEAD));

    assert_eq!(late, released_and_cleared(J, "hung-idle"));
    assert_eq!(sim.task_state(1), backoff_from(ORDERED + Span::mins(5)));
    assert_eq!(sim.state.tasks[&TaskId(1)].pr_intent, None);
}

#[test]
fn a_late_death_after_the_relaunch_ends_only_the_wait_for_the_old_run() {
    let mut sim = hung();
    sim.wait(Span::mins(11));
    sim.start(J2);

    let late = sim.input(death(J, Cause::Unknown));

    assert_eq!(late, released_and_cleared(J, "hung-idle"));
    assert_eq!(sim.attempt_state(J2), state::AttemptState::Running);
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
}

#[test]
fn a_death_from_another_host_does_not_answer_for_the_host_of_the_run() {
    let mut sim = hung();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.wait(Span::mins(5));
    let mut elsewhere = death(J, Cause::Unknown);
    let EventBody::DeathReported(report) = &mut elsewhere else {
        unreachable!("death() makes a death.reported")
    };
    report.host_id = "h2".into();

    let late = sim.input(elsewhere);

    assert_eq!(
        late.iter()
            .find(|e| matches!(e, EventBody::ReservationReleased(_))),
        None
    );
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

#[test]
fn a_register_that_does_not_report_the_run_releases_the_reservation() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    let registered = sim.input(register("h1", 16, &[]));

    assert_eq!(
        registered,
        [
            EventBody::HostSessionOpened(HostSessionOpened {
                host_id: h1(),
                session_epoch: 2,
                dispositions: vec![],
            }),
            released(J, ReleaseCause::Dead),
            EventBody::AlertCleared(unanswered(J, "hung-idle")),
        ]
    );
    assert_eq!(sim.state.reserved_on(&h1()), Size::default());
}

#[test]
fn a_register_that_reports_the_run_keeps_the_reservation_until_its_death() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    let registered = sim.input(register("h1", 16, &[J]));
    let died = sim.input(death(J, Cause::CoreRestart));

    assert_eq!(
        registered,
        [EventBody::HostSessionOpened(HostSessionOpened {
            host_id: h1(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at: J,
                action: DispositionAction::Kill,
            }],
        })]
    );
    assert_eq!(died, released_and_cleared(J, "hung-idle"));
}

#[test]
fn the_register_of_another_host_releases_nothing() {
    let mut sim = hung();
    sim.input(enrol_host("h2"));
    sim.wait(Span::mins(5));

    sim.input(register("h2", 16, &[]));

    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

#[test]
fn a_host_with_one_slot_takes_no_run_while_the_kill_is_unanswered() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    sim.input(settings_applied());
    let mut one_job = enrol_host("h1");
    let EventBody::HostEnrolled(enrolled) = &mut one_job else {
        unreachable!("enrol_host() makes a host.enrolled")
    };
    enrolled.max_jobs = Some(1);
    sim.input(one_job);
    sim.input(register("h1", 16, &[]));
    sim.start_task(1);
    sim.wait(Span::mins(25));

    let held = sim.wait(Span::mins(6));
    let freed = sim.input(death(J, Cause::Unknown));

    assert_eq!(held.first(), Some(&row_held(1, no_slot(&["linux"]))));
    assert_eq!(
        held.iter()
            .find(|e| matches!(e, EventBody::AttemptCreated(_))),
        None
    );
    assert_eq!(freed.first(), Some(&released(J, ReleaseCause::Dead)));
    assert!(freed.contains(&attempt_created(J2, "h1", AttemptReason::Relaunch)));
    assert_eq!(sim.state.alerts, []);
}

#[test]
fn a_host_without_room_takes_no_run_while_the_kill_is_unanswered() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    sim.input(settings_applied());
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 4, &[]));
    sim.start_task(1);
    sim.wait(Span::mins(25));

    let held = sim.wait(Span::mins(6));

    assert_eq!(sim.current(1), J);
    assert_eq!(held.first(), Some(&row_held(1, no_room())));
}

#[test]
fn the_clock_does_not_run_while_the_host_is_silent() {
    let mut sim = hung();
    sim.advance(Span::secs(40));
    let suspect = sim.tick();
    sim.advance(Span::mins(6));
    let silent = sim.tick();

    assert!(matches!(suspect[..], [EventBody::HostSuspect(_)]));
    assert_eq!(silent, vec![]);
    assert_eq!(sim.attempt_state(J), state::AttemptState::Running);
    let attempt = sim.state.attempt(J).cloned().unwrap();
    assert_eq!(sim.state.kill_deadline(&attempt), None);
}

#[test]
fn a_host_that_speaks_again_gets_the_whole_time_from_then() {
    let mut sim = hung();
    sim.advance(Span::secs(40)).tick();
    sim.advance(Span::mins(6));
    let recovered = sim.input(heartbeat("h1"));
    let back = sim.clock;

    let before = sim.wait(Span::secs(280));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert!(matches!(recovered[..], [EventBody::HostRecovered(_)]));
    assert_eq!(before, vec![]);
    assert_eq!(
        at_the_deadline.first(),
        Some(&classified(J, Cause::Unknown, AttestedBy::Core, true))
    );
    assert_eq!(sim.clock, back + Span::mins(5));
}

#[test]
fn a_host_that_falls_silent_and_speaks_again_for_ever_does_not_hold_the_deadline_for_ever() {
    let mut sim = hung();
    // One heartbeat every 45 s: suspect at each tick, and online again.
    let beat = |sim: &mut Sim| {
        sim.advance(Span::secs(45));
        sim.input(heartbeat("h1"))
    };

    let before: Vec<_> = (0..19).flat_map(|_| beat(&mut sim)).collect();
    let at_the_deadline = beat(&mut sim);

    assert_eq!(
        before
            .iter()
            .find(|e| !matches!(e, EventBody::HostSuspect(_) | EventBody::HostRecovered(_))),
        None
    );
    // HOST_LOST after the order the host counts as back, whenever it spoke.
    assert_eq!(sim.clock, ORDERED + Span::mins(10) + Span::mins(5));
    assert_eq!(
        at_the_deadline[2],
        classified(J, Cause::Unknown, AttestedBy::Core, true)
    );
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

#[test]
fn a_silent_host_is_lost_as_before_and_leaves_no_unanswered_kill() {
    let mut sim = hung();
    sim.advance(Span::secs(40)).tick();
    sim.advance(Span::mins(10));

    let lost = sim.tick();

    assert_eq!(
        lost[1..3],
        [
            classified(J, Cause::HostLost, AttestedBy::Core, false),
            released(J, ReleaseCause::Dead),
        ]
    );
    assert_eq!(sim.state.unanswered().count(), 0);
}

#[test]
fn the_loss_of_the_host_keeps_the_reservation_and_the_alert_of_an_unanswered_kill() {
    let mut sim = hung();
    sim.wait(Span::mins(5));
    sim.advance(Span::secs(40)).tick();
    sim.advance(Span::mins(10));

    let lost = sim.tick();

    assert!(matches!(lost.first(), Some(EventBody::HostLost(_))));
    assert_eq!(
        lost.iter()
            .find(|e| matches!(e, EventBody::ReservationReleased(_))),
        None
    );
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

/// The daemon of `h1` registers again and says that `J` ended, with its
/// `Death` still in the spool. The `Death` never comes.
fn awaited(sim: &mut Sim) {
    let registered = sim.input(register_finished("h1-boot", J));
    assert!(matches!(registered[..], [EventBody::HostSessionOpened(_)]));
    assert_eq!(sim.attempt_state(J), state::AttemptState::Running);
}

#[test]
fn a_host_that_registers_again_and_again_does_not_move_the_deadline() {
    let mut sim = hung();
    let mut decisions = Vec::new();
    for _ in 0..14 {
        sim.advance(Span::secs(20));
        awaited(&mut sim);
    }
    assert_eq!(sim.clock, ORDERED + Span::secs(280));

    sim.advance(Span::secs(20));
    decisions.extend(sim.input(heartbeat("h1")));

    assert_eq!(decisions, dead_at_the_deadline());
}

#[test]
fn a_core_that_was_down_counts_the_deadline_from_its_boot() {
    let mut sim = hung();
    sim.advance(Span::hours(1));
    sim.boot(config(None));
    awaited(&mut sim);
    let booted = sim.clock;

    let before = sim.wait(Span::secs(280));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(
        at_the_deadline.first(),
        Some(&classified(J, Cause::Unknown, AttestedBy::Core, true))
    );
    assert_eq!(sim.clock, booted + Span::mins(5));
}

#[test]
fn a_host_with_no_session_of_this_boot_has_no_deadline() {
    let mut sim = hung();
    sim.advance(Span::hours(1));
    sim.boot(config(None));

    let waited = sim.wait(Span::mins(6));

    assert_eq!(
        waited
            .iter()
            .find(|e| matches!(e, EventBody::DeathClassified(_))),
        None
    );
    let attempt = sim.state.attempt(J).cloned().unwrap();
    assert_eq!(sim.state.kill_deadline(&attempt), None);
}

#[test]
fn a_stop_does_not_hold_the_deadline_and_holds_the_relaunch() {
    let mut sim = hung();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "the operator stops the factory".into(),
    }));

    sim.wait(Span::mins(5));
    let stopped = sim.wait(Span::mins(30));

    assert_eq!(
        sim.attempt_state(J),
        state::AttemptState::Dead {
            cause: Cause::Unknown,
            counted: true
        }
    );
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
    assert_eq!(sim.current(1), J);
    assert_eq!(
        stopped
            .iter()
            .find(|e| matches!(e, EventBody::AttemptCreated(_))),
        None
    );
}

#[test]
fn the_alert_is_raised_once_while_the_kill_stays_unanswered() {
    let mut sim = hung();
    sim.wait(Span::mins(5));

    let later = sim.wait(Span::mins(4));

    assert_eq!(later, vec![]);
    assert_eq!(sim.state.alerts, [unanswered(J, "hung-idle")]);
}

#[test]
fn the_next_pass_is_due_at_the_kill_deadline() {
    let mut sim = hung();
    sim.wait(Span::secs(280));

    assert_eq!(sim.state.next_due(), Some(ORDERED + Span::mins(5)));
}

#[test]
fn the_next_pass_is_due_when_the_usage_feed_stops_holding_the_death() {
    let (mut sim, at) = on_subscription();
    sim.wait(Span::mins(1));
    sim.input(kill_ordered(at, KillReason::HungWall));
    sim.wait(Span::secs(1_180));
    sim.advance(Span::secs(10));

    sim.input(heartbeat("h1"));

    // The lease of the host runs out 30 s from here, and the feed check
    // gives the death up 10 s from here, USAGE_FRESH after the order.
    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
    assert_eq!(sim.state.next_due(), Some(T0 + Span::mins(21)));
}

#[test]
fn an_attempt_that_is_not_running_has_no_kill_deadline() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.input(accept("h1", J));
    sim.input(kill_ordered(J, KillReason::Cancelled));

    let attempt = sim.state.attempt(J).cloned().unwrap();

    assert_eq!(sim.state.kill_deadline(&attempt), None);
    assert_eq!(
        sim.state.start_deadline(&attempt),
        Some(T0 + Span::mins(10))
    );
}

/// T-1 runs on the subscription pool, whose last sample is under the line.
fn on_subscription() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    (sim, at)
}

/// As `on_subscription`, and the core ordered the kill for `reason` at `T0`.
fn ordered_on_subscription(reason: KillReason) -> (Sim, AttemptRef) {
    let (mut sim, at) = on_subscription();
    sim.input(kill_ordered(at, reason));
    (sim, at)
}

fn causes_at_the_deadline(sim: &mut Sim) -> Vec<EventBody> {
    sim.wait(Span::mins(5))
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                EventBody::DeathClassified(_) | EventBody::UsageLimitHit(_)
            )
        })
        .collect()
}

#[test]
fn a_budget_kill_that_is_never_answered_dies_budget_exceeded_which_counts() {
    let (mut sim, at) = ordered_on_subscription(KillReason::BudgetExceeded);

    assert_eq!(
        causes_at_the_deadline(&mut sim),
        [classified(
            at,
            Cause::BudgetExceeded,
            AttestedBy::Core,
            true
        )]
    );
}

#[test]
fn a_limit_kill_with_no_reset_time_stops_the_pool_for_the_default_span_from_the_order() {
    let (mut sim, at) = on_subscription();
    let order = sim.input(limit_error_resetting(at, None));
    assert_eq!(order, [kill_ordered(at, KillReason::UsageLimit)]);

    let decisions = causes_at_the_deadline(&mut sim);

    assert_eq!(
        decisions,
        [
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: POOL.into(),
                reset_at: T0 + Span::hours(1),
                source: LimitSource::Runtime,
                at,
            }),
            classified(at, Cause::Usage, AttestedBy::Core, false),
        ]
    );
}

#[test]
fn a_limit_kill_with_a_reset_time_dies_usage_by_the_word_of_the_runtime() {
    let (mut sim, at) = on_subscription();
    sim.input(limit_error(at, T0 + Span::hours(2)));

    assert_eq!(
        causes_at_the_deadline(&mut sim),
        [classified(at, Cause::Usage, AttestedBy::Runtime, false)]
    );
}

#[test]
fn a_hung_kill_on_a_subscription_waits_for_the_usage_feed_as_a_reported_death_does() {
    let (mut sim, at) = ordered_on_subscription(KillReason::HungWall);

    let at_the_deadline = causes_at_the_deadline(&mut sim);
    sim.wait(Span::mins(1));
    let at_the_line = sim.input(sample(95, 10, sim.clock));

    assert_eq!(at_the_deadline, vec![]);
    assert_eq!(
        at_the_line[..2],
        [
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: POOL.into(),
                reset_at: T0 + Span::hours(5),
                source: LimitSource::FeedCheck,
                at,
            }),
            classified(at, Cause::Usage, AttestedBy::FeedCheck, false),
        ]
    );
    assert_eq!(sim.state.reserved_on(&h1()), WORKER_SIZE);
}

#[test]
fn a_reported_death_that_waits_for_the_usage_feed_is_not_overtaken_by_the_deadline() {
    let (mut sim, at) = ordered_on_subscription(KillReason::HungWall);
    sim.wait(Span::mins(1));
    sim.input(death(at, Cause::Unknown));

    let past_the_deadline = sim.wait(Span::secs(1_180));
    let at_the_end = sim.wait(Span::secs(20));

    assert_eq!(
        past_the_deadline
            .iter()
            .find(|e| matches!(e, EventBody::DeathClassified(_))),
        None
    );
    assert_eq!(
        at_the_end[..2],
        [
            classified(at, Cause::Unknown, AttestedBy::FeedCheck, true),
            released(at, ReleaseCause::Dead),
        ]
    );
    assert_eq!(
        sim.state
            .alerts
            .iter()
            .find(|a| a.kind == AlertKind::KillUnanswered),
        None
    );
}

#[test]
fn a_hung_kill_with_no_fresh_sample_dies_unknown_twenty_minutes_after_the_order() {
    let (mut sim, at) = ordered_on_subscription(KillReason::HungWall);

    let before = sim.wait(Span::secs(1_180));
    let at_the_end = sim.wait(Span::secs(20));

    assert_eq!(
        before
            .iter()
            .find(|e| matches!(e, EventBody::DeathClassified(_))),
        None
    );
    assert_eq!(
        at_the_end.first(),
        Some(&classified(at, Cause::Unknown, AttestedBy::FeedCheck, true))
    );
}

#[test]
fn each_kill_reason_names_the_cause_that_the_daemon_reports_for_it() {
    let causes = [
        KillReason::CoreRestart,
        KillReason::Cancelled,
        KillReason::BudgetExceeded,
        KillReason::HungIdle,
        KillReason::HungWall,
        KillReason::Superseded,
        KillReason::UsageLimit,
    ]
    .map(KillReason::cause);

    assert_eq!(
        causes,
        [
            Cause::CoreRestart,
            Cause::Cancelled,
            Cause::BudgetExceeded,
            Cause::Unknown,
            Cause::Unknown,
            Cause::Cancelled,
            Cause::Usage,
        ]
    );
}

#[test]
fn a_core_restart_kill_that_is_never_answered_dies_core_restart() {
    let (mut sim, at) = Sim::running();
    sim.input(kill_ordered(at, KillReason::CoreRestart));

    let decisions = sim.wait(Span::mins(5));

    assert_eq!(
        decisions.first(),
        Some(&classified(at, Cause::CoreRestart, AttestedBy::Core, false))
    );
}

/// T-1 has the red pull request 7 at `HEAD`. Its unstick job runs from that
/// head, and the idle kill of the run is never answered. Returns the run.
fn unstick_with_an_unanswered_kill() -> (Sim, AttemptRef) {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    let old = sim.current(1);
    sim.start_from(old, HEAD);
    let order = sim.wait(Span::mins(20));
    assert_eq!(order, [kill_ordered(old, KillReason::HungIdle)]);
    sim.wait(Span::mins(5));
    assert_eq!(sim.state.alerts.last(), Some(&unanswered(old, "hung-idle")));
    (sim, old)
}

#[test]
fn a_push_of_the_run_that_may_still_live_does_not_land_by_the_finish_of_the_relaunch() {
    let (mut sim, old) = unstick_with_an_unanswered_kill();
    sim.wait(Span::mins(6));
    let new = sim.current(1);
    sim.start_from(new, HEAD);
    // The old run pushes `HEAD3`. The relaunch changed nothing and says so.
    let finish = worker_payload(&json!({"outcome": "finish"}));

    let on_result = sim.input(result(new, finish, Some(attestation("task/T-1", HEAD3))));
    let on_green = sim.input(green(HEAD3));

    assert_eq!(new.attempt, old.attempt + 1);
    assert_eq!(
        on_result[..2],
        [
            EventBody::ResultRefused(ResultRefused {
                at: new,
                refusal: ResultRefusal::UnattestedHead,
                reason: format!(
                    "result names no branch, the attempt started from {HEAD}, the daemon \
                     attested task/T-1 at {HEAD3}"
                ),
            }),
            classified(new, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    // The next attempt holds the pull request, and it starts from `HEAD3`.
    assert_eq!(on_green, vec![]);
    assert_eq!(sim.current(1).attempt, 3);
    assert_eq!(
        sim.state.landing(&pr(7)).unwrap().state,
        LandingState::Green
    );
    assert_eq!(sim.state.attempt(new).unwrap().reported_head_sha, None);
}

#[test]
fn a_push_of_the_run_that_may_still_live_does_not_go_unheard_when_the_relaunch_closes_the_row() {
    let mut sim = hung();
    sim.wait(Span::mins(11));
    sim.start(J2);
    // T-1 has no pull request. The old run pushes `HEAD3`, and the relaunch
    // changed nothing and says so.
    let finish = worker_payload(&json!({"outcome": "finish"}));

    let on_result = sim.input(result(J2, finish, Some(attestation("task/T-1", HEAD3))));

    assert_eq!(
        on_result[..2],
        [
            EventBody::ResultRefused(ResultRefused {
                at: J2,
                refusal: ResultRefusal::UnattestedHead,
                reason: format!(
                    "result names no branch, the attempt started from \
                     0000000000000000000000000000000000000000, the daemon attested task/T-1 at \
                     {HEAD3}"
                ),
            }),
            classified(J2, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    // The next attempt starts from `HEAD3`.
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.current(1).attempt, 3);
}
