//! Flow 5 §7: death causes, counting, backoff and the relaunch cap.

mod common;
use common::*;
use fc_domain::binding::{IdleReason, UsageHold};
use fc_domain::brief::LastFailure;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

const BACKOFF_1: Span = Span(5 * 60_000 + 1_000);

fn subject() -> Subject {
    Subject::Task { task_id: TaskId(1) }
}

#[test]
fn a_death_of_unknown_cause_counts_and_backs_off_on_the_network_schedule() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(death(at, Cause::Unknown));
    let during = sim.wait(Span::mins(5));
    let after = sim.wait(Span::secs(20));

    // 5 min, plus 1 s of jitter from the task id.
    let wait = queued(Some(T0 + BACKOFF_1));
    assert_eq!(
        decisions,
        vec![
            classified(at, Cause::Unknown, AttestedBy::Daemon, true),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                wait.clone(),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, backoff(T0 + BACKOFF_1)),
        ]
    );
    assert_eq!(during, vec![]);
    assert_eq!(
        after,
        redispatch(common::at(13, 2), 1, wait, AttemptReason::Relaunch)
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
}

#[test]
fn the_third_counted_death_blocks_the_task_at_the_relaunch_cap() {
    let (mut sim, first) = Sim::running();

    let one = sim.input(death(first, Cause::InvalidResult));
    let second = sim.current(1);
    sim.start(second);
    let two = sim.input(death(second, Cause::InvalidResult));
    let third = sim.current(1);
    sim.start(third);
    let three = sim.input(death(third, Cause::InvalidResult));

    // Two relaunches, each a fresh attempt of the same job.
    assert_eq!(
        one[4],
        attempt_created(at(13, 2), "h1", AttemptReason::Relaunch)
    );
    assert_eq!(
        two[4],
        attempt_created(at(13, 3), "h1", AttemptReason::Relaunch)
    );
    // The investigator of these deaths finds no model of its tier here, so a
    // person has to go on.
    let look_into = [
        "token.revoke_ordered",
        "job.created",
        "queue.held",
        "fill.stopped",
        "alert.raised",
    ];
    assert_eq!(names(&three[4..]), look_into);
    let [alert] = sim.state.alerts.as_slice() else {
        panic!("one alert: {:?}", sim.state.alerts);
    };
    assert_eq!(alert.kind, AlertKind::RelaunchCap);
    assert_eq!(
        three[..4],
        [
            classified(third, Cause::InvalidResult, AttestedBy::Daemon, true),
            released(third, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                TaskState::Blocked {
                    reason: BlockedReason::RelaunchCap
                },
                TransitionCause::RelaunchCap
            ),
            job_finished(13, JobOutcome::Failed),
        ]
    );
}

#[test]
fn a_network_death_does_not_count_and_its_backoff_grows() {
    let (mut sim, first) = Sim::running();

    let one = sim.input(death(first, Cause::Network));
    sim.wait(Span::secs(320));
    let second = sim.current(1);
    sim.start(second);
    let two = sim.input(death(second, Cause::Network));

    assert_eq!(
        one[0],
        classified(first, Cause::Network, AttestedBy::Daemon, false)
    );
    assert_eq!(
        one[2],
        changed(
            1,
            TaskState::Running,
            queued(Some(T0 + BACKOFF_1)),
            TransitionCause::Relaunch
        )
    );
    assert_eq!(
        sim.state.attempt(second).unwrap().reason,
        AttemptReason::Infra
    );
    // The second step of the schedule: 15 min, from the time of the death.
    let again = T0 + Span::secs(320) + Span::mins(15) + Span::secs(1);
    assert_eq!(
        two[2],
        changed(
            1,
            TaskState::Running,
            queued(Some(again)),
            TransitionCause::Relaunch
        )
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_usage_cause_with_no_limit_signal_is_not_attested_and_counts() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(death(at, Cause::Usage));

    assert_eq!(
        decisions[0],
        classified(at, Cause::Unknown, AttestedBy::Daemon, true)
    );
}

#[test]
fn a_core_kill_the_core_never_ordered_is_not_believed() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(death(at, Cause::CoreRestart));

    assert_eq!(
        decisions[0],
        classified(at, Cause::Unknown, AttestedBy::Daemon, true)
    );
}

#[test]
fn an_invalid_result_death_leaves_its_schema_errors_as_the_relaunch_hint() {
    let (mut sim, at) = Sim::running();
    let mut report = death(at, Cause::InvalidResult);
    if let EventBody::DeathReported(report) = &mut report {
        report.schema_errors = vec!["payload.outcome: missing".into()];
    }

    let decisions = sim.input(report);

    assert_eq!(
        decisions[0],
        classified(at, Cause::InvalidResult, AttestedBy::Daemon, true)
    );
    assert_eq!(
        sim.state.tasks[&TaskId(1)].brief.last_failure,
        Some(LastFailure {
            kind: "invalid-result".into(),
            schema_errors: vec!["payload.outcome: missing".into()],
        })
    );
}

#[test]
fn five_infrastructure_requeues_in_a_row_raise_an_alert_and_never_a_stop() {
    let (mut sim, _) = Sim::running();
    for _ in 0..4 {
        let current = sim.current(1);
        sim.input(register("h1", 16, &[current]));
    }

    let current = sim.current(1);
    let fifth = sim.input(register("h1", 16, &[current]));

    assert_eq!(
        fifth[4],
        alert(
            AlertKind::InfraRequeues,
            subject(),
            "5 infrastructure requeues in a row"
        )
    );
    assert_eq!(
        fifth[5],
        attempt_created(at(13, 6), "h1", AttemptReason::CoreRestart)
    );
}

// ---------- usage deaths (J103, §7.2) ----------

fn pool() -> PoolId {
    POOL.into()
}

/// A task running on the subscription pool, with a fresh sample at `T0`.
fn running_on_subscription() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    (sim, at)
}

#[test]
fn the_first_limit_error_stops_the_pool_and_kills_the_waiting_run() {
    let (mut sim, at) = running_on_subscription();
    let reset = T0 + Span::hours(2);

    let on_limit = sim.input(limit_error(at, reset));
    let repeated = sim.input(limit_error(at, reset + Span::hours(1)));
    let on_death = sim.input(death(at, Cause::Unknown));

    assert_eq!(
        on_limit,
        vec![
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: pool(),
                reset_at: reset,
                source: LimitSource::Runtime,
                at,
            }),
            EventBody::AttemptKillOrdered(AttemptKillOrdered {
                at,
                host_id: "h1".into(),
                reason: KillReason::UsageLimit,
            }),
        ]
    );
    assert_eq!(repeated, vec![]);
    // The limit signal attests the cause: not counted, and the next attempt
    // waits for the reset.
    assert_eq!(
        on_death,
        vec![
            classified(at, Cause::Usage, AttestedBy::Runtime, false),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                queued(Some(reset)),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, backoff(reset)),
        ]
    );
    assert_eq!(
        sim.state.pools[&pool()].state(sim.state.now),
        PoolState::Stop
    );
}

#[test]
fn after_the_reset_and_a_fresh_sample_the_task_relaunches() {
    let (mut sim, at) = running_on_subscription();
    let reset = T0 + Span::hours(2);
    sim.input(limit_error(at, reset));
    sim.input(death(at, Cause::Unknown));

    let waiting = sim.wait(Span::hours(2));
    let resumed = sim.input(sample(12, 10, sim.clock));

    // The sample of T0 aged out meanwhile: the pool went from stop to stale.
    assert_eq!(
        waiting,
        vec![
            row_held(1, usage(UsageHold::Stale)),
            fill_stopped(IdleReason::Usage, usage(UsageHold::Stale), 0),
            alert(
                AlertKind::UsageStale,
                Subject::Pool { pool: pool() },
                "last sample at 1797000000000"
            ),
        ]
    );
    let second = AttemptRef {
        job_id: at.job_id,
        attempt: 2,
    };
    // The fresh sample ends the stale condition, so its alert is cleared.
    let mut expected = redispatch(second, 1, queued(Some(reset)), AttemptReason::Infra);
    expected.push(shortage(1));
    expected.push(EventBody::AlertCleared(Alert {
        kind: AlertKind::UsageStale,
        subject: Subject::Pool { pool: pool() },
        detail: "last sample at 1797000000000".into(),
    }));
    assert_eq!(resumed, expected);
    assert_eq!(sim.state.alerts, vec![]);
}

#[test]
fn a_death_the_daemon_attests_as_usage_stops_the_pool_until_its_reset() {
    let (mut sim, at) = running_on_subscription();
    let reset = T0 + Span::hours(3);
    let mut report = death(at, Cause::Usage);
    if let EventBody::DeathReported(report) = &mut report {
        report.limit_reset_at = Some(reset);
    }

    let decisions = sim.input(report);

    assert_eq!(
        decisions[..2],
        [
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: pool(),
                reset_at: reset,
                source: LimitSource::Runtime,
                at,
            }),
            classified(at, Cause::Usage, AttestedBy::Daemon, false),
        ]
    );
}

#[test]
fn a_run_ended_at_the_turn_ceiling_dies_budget_exceeded_with_no_feed_check_and_no_backoff() {
    let (mut sim, at) = running_on_subscription();

    // `--max-turns` ended the run, and the adapter mapped the exit (§7.4).
    let decisions = sim.input(death(at, Cause::BudgetExceeded));

    let second = AttemptRef {
        job_id: at.job_id,
        attempt: 2,
    };
    let mut expected = vec![
        classified(at, Cause::BudgetExceeded, AttestedBy::Daemon, true),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(second, 1, queued(None), AttemptReason::Relaunch));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 1);
}

/// J126: the runtime may name no reset time. The run still waits on the
/// limit, so it is killed. J132: the kill is the core's own, so the core
/// attests the death it caused. The death once waited for the feed check,
/// and a sample under the stop line made it `unknown` and counted.
#[test]
fn a_limit_error_with_no_reset_time_kills_the_run_and_the_core_attests_the_usage_death() {
    let (mut sim, at) = running_on_subscription();

    let on_limit = sim.input(limit_error_resetting(at, None));
    let pool_after_limit = sim.state.pools[&pool()].limit.clone();
    sim.wait(Span::secs(20));
    let on_death = sim.input(death(at, Cause::Usage));
    let pool_after_death = sim.state.pools[&pool()].state(sim.state.now);
    sim.wait(Span::secs(40));
    let on_sample = sim.input(sample(12, 10, sim.clock));

    assert_eq!(
        on_limit,
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at,
            host_id: "h1".into(),
            reason: KillReason::UsageLimit,
        })]
    );
    assert_eq!(pool_after_limit, None);
    // No reset time is known: the pool stops for LIMIT_RESET_DEFAULT from
    // the death, and the next attempt waits as long.
    let reset = T0 + Span::secs(20) + Span::hours(1);
    assert_eq!(
        on_death,
        vec![
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: pool(),
                reset_at: reset,
                source: LimitSource::Runtime,
                at,
            }),
            classified(at, Cause::Usage, AttestedBy::Core, false),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                queued(Some(reset)),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, backoff(reset)),
        ]
    );
    assert_eq!(pool_after_death, PoolState::Stop);
    assert_eq!(on_sample, vec![]);
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 0);
}

#[test]
fn an_unknown_death_on_the_subscription_waits_for_the_next_usage_sample() {
    let (mut sim, at) = running_on_subscription();

    let on_death = sim.input(death(at, Cause::Unknown));
    sim.wait(Span::secs(40));
    let on_sample = sim.input(sample(95, 10, sim.clock));

    // The sample shows the 5 h window at the stop line: the death was the limit.
    let reset = T0 + Span::hours(5);
    assert_eq!(on_death, vec![]);
    assert_eq!(
        on_sample,
        vec![
            EventBody::UsageLimitHit(UsageLimitHit {
                pool: pool(),
                reset_at: reset,
                source: LimitSource::FeedCheck,
                at,
            }),
            classified(at, Cause::Usage, AttestedBy::FeedCheck, false),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                queued(Some(reset)),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, backoff(reset)),
        ]
    );
}

#[test]
fn a_sample_under_the_line_leaves_the_death_unknown_and_counted() {
    let (mut sim, at) = running_on_subscription();
    sim.input(death(at, Cause::Unknown));
    sim.wait(Span::secs(40));

    let on_sample = sim.input(sample(50, 10, sim.clock));

    let wait = queued(Some(T0 + Span::secs(40) + BACKOFF_1));
    assert_eq!(
        on_sample,
        vec![
            classified(at, Cause::Unknown, AttestedBy::FeedCheck, true),
            released(at, ReleaseCause::Dead),
            changed(1, TaskState::Running, wait, TransitionCause::Relaunch),
            revoke_ordered(at),
            row_held(1, backoff(T0 + Span::secs(40) + BACKOFF_1)),
        ]
    );
}

/// F5-J49: the first end that is reported counts, for a worker too. The late
/// `finish` opens no PR, and its payload leaves the state with the attempt.
#[test]
fn a_finish_after_the_reported_death_is_not_applied_and_the_task_relaunches() {
    let (mut sim, at) = running_on_subscription();
    let on_death = sim.input(death(at, Cause::Unknown));

    let on_finish = sim.input(finish_with_branch(at, HEAD));
    sim.wait(Span::secs(40));
    let on_sample = sim.input(sample(30, 10, sim.clock));

    let wait = queued(Some(T0 + Span::secs(40) + BACKOFF_1));
    assert_eq!((on_death, on_finish), (vec![], vec![]));
    assert_eq!(
        on_sample,
        vec![
            classified(at, Cause::Unknown, AttestedBy::FeedCheck, true),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                wait.clone(),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, backoff(T0 + Span::secs(40) + BACKOFF_1)),
        ]
    );
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 1);
    assert_eq!(sim.state.attempt(at).unwrap().result, None);

    let on_backoff = sim.wait(BACKOFF_1);

    let second = common::at(at.job_id.0, 2);
    assert_eq!(
        on_backoff,
        redispatch(second, 1, wait, AttemptReason::Relaunch)
    );
}

#[test]
fn with_no_sample_within_the_freshness_window_the_death_stays_unknown() {
    let (mut sim, at) = running_on_subscription();
    sim.input(death(at, Cause::Unknown));

    let early = sim.wait(Span::secs(1_180));
    let at_the_window = sim.wait(Span::secs(20));

    let wait = queued(Some(T0 + Span::mins(20) + BACKOFF_1));
    assert_eq!(early, vec![]);
    assert_eq!(
        at_the_window,
        vec![
            classified(at, Cause::Unknown, AttestedBy::FeedCheck, true),
            released(at, ReleaseCause::Dead),
            changed(1, TaskState::Running, wait, TransitionCause::Relaunch),
            revoke_ordered(at),
            row_held(1, backoff(T0 + Span::mins(20) + BACKOFF_1)),
            alert(
                AlertKind::UsageStale,
                Subject::Pool { pool: pool() },
                "last sample at 1797000000000"
            ),
        ]
    );
}
