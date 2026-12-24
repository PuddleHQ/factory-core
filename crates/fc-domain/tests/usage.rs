//! §1.14 and flow 5 §1.6: the usage pool from probe and job-stream samples.

#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{IdleReason, UsageHold};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

fn pool() -> PoolId {
    POOL.into()
}

fn pool_state(sim: &Sim) -> PoolState {
    sim.state.pools[&pool()].state(sim.state.now)
}

fn stale_alert(detail: &str) -> EventBody {
    alert(
        AlertKind::UsageStale,
        Subject::Pool { pool: pool() },
        detail,
    )
}

#[test]
fn a_pool_with_no_sample_is_stale_and_the_user_is_alerted() {
    let mut sim = Sim::new();

    let decisions = sim.boot(config(Some(POOL)));

    assert_eq!(decisions, vec![stale_alert("no sample")]);
    assert_eq!(pool_state(&sim), PoolState::Stale);
}

#[test]
fn a_stale_pool_launches_nothing_p0_included_until_a_fresh_sample() {
    let mut sim = Sim::ready_on_subscription();

    let stale = sim.input(add_task(1, Priority::P0));
    let fresh = sim.input(sample(10, 10, T0));

    assert_eq!(
        stale,
        vec![
            row_held(1, usage(UsageHold::Stale)),
            fill_stopped(IdleReason::Usage, usage(UsageHold::Stale), 0)
        ]
    );
    assert_eq!(fresh[0], job_created(18, 1));
    assert_eq!(fresh.len(), 8);
    assert_eq!(fresh[6], shortage(1));
    assert_eq!(
        fresh[7],
        EventBody::AlertCleared(Alert {
            kind: AlertKind::UsageStale,
            subject: Subject::Pool { pool: POOL.into() },
            detail: "no sample".into(),
        })
    );
    assert_eq!(sim.state.alerts, vec![]);
    assert_eq!(pool_state(&sim), PoolState::Ok);
}

#[test]
fn a_sample_older_than_the_freshness_window_makes_the_pool_stale() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));

    let early = sim.wait(Span::secs(1_180));
    let at_the_window = sim.wait(Span::secs(20));
    let placed = sim.input(add_task(1, Priority::P0));

    assert_eq!(early, vec![]);
    assert_eq!(
        at_the_window,
        vec![stale_alert("last sample at 1797000000000")]
    );
    assert_eq!(
        placed,
        vec![
            row_held(1, usage(UsageHold::Stale)),
            fill_stopped(IdleReason::Usage, usage(UsageHold::Stale), 0)
        ]
    );
}

#[test]
fn a_sample_dated_in_the_future_is_fresh_only_from_its_receipt() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0 + Span::hours(24)));
    let on_receipt = pool_state(&sim);

    let early = sim.wait(Span::secs(1_180));
    let at_the_window = sim.wait(Span::secs(20));
    let placed = sim.input(add_task(1, Priority::P0));

    assert_eq!(on_receipt, PoolState::Ok);
    assert_eq!(early, vec![]);
    // The daemon's clock said T0 + 24 h; the core received it at T0.
    assert_eq!(
        at_the_window,
        vec![stale_alert("last sample at 1797000000000")]
    );
    assert_eq!(
        placed,
        vec![
            row_held(1, usage(UsageHold::Stale)),
            fill_stopped(IdleReason::Usage, usage(UsageHold::Stale), 0)
        ]
    );
    assert_eq!(pool_state(&sim), PoolState::Stale);
}

#[test]
fn an_older_sample_recorded_after_a_newer_one_does_not_replace_it() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));

    // A spool replay delivers a sample taken 30 minutes earlier, at the line.
    let decisions = sim.input(sample(95, 95, Timestamp(T0.0 - 1_800_000)));

    assert_eq!(decisions, vec![]);
    assert_eq!(pool_state(&sim), PoolState::Ok);
    let kept = sim.state.pools[&pool()].last_sample.as_ref().unwrap();
    assert_eq!((kept.five_h.used, kept.sampled_at), (Bp::pct(10), T0));
}

#[test]
fn running_jobs_continue_while_the_pool_is_stale() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    sim.wait(Span::mins(19));
    sim.input(turn(at, 1));

    let decisions = sim.wait(Span::mins(2));

    assert_eq!(decisions, vec![stale_alert("last sample at 1797000000000")]);
    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
}

#[test]
fn a_job_stream_sample_renews_the_pools_freshness_like_a_probe_sample() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    sim.wait(Span::mins(19));
    let mut from_the_run = sample(12, 10, sim.clock);
    if let EventBody::UsageSampled(sampled) = &mut from_the_run {
        sampled.source = SampleSource::JobStream { at };
    }

    sim.input(from_the_run);
    sim.input(turn(at, 1));
    let decisions = sim.wait(Span::mins(2));

    assert_eq!(decisions, vec![]);
    assert_eq!(pool_state(&sim), PoolState::Ok);
}

#[test]
fn a_window_at_the_stop_line_stops_launches_on_the_pool() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 90, T0));

    let decisions = sim.input(add_task(1, Priority::P0));

    let stop = usage(UsageHold::Stop {
        reset_at: Some(T0 + Span::hours(100)),
    });
    assert_eq!(
        decisions,
        vec![
            row_held(1, stop.clone()),
            fill_stopped(IdleReason::Usage, stop, 0)
        ]
    );
    assert_eq!(pool_state(&sim), PoolState::Stop);
}

#[test]
fn the_judge_level_still_admits_standard_work() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(70, 10, T0));

    let decisions = sim.input(add_task(1, Priority::P0));

    // Seq 16 is the `alert.cleared` of the stale alert the sample ended.
    assert_eq!(decisions[0], job_created(17, 1));
    assert_eq!(pool_state(&sim), PoolState::Judge);
}

#[test]
fn a_limit_error_outranks_a_fresh_sample_under_the_line() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    sim.input(limit_error(at, T0 + Span::hours(2)));

    sim.input(sample(11, 10, T0));

    assert_eq!(pool_state(&sim), PoolState::Stop);
}

#[test]
fn a_probe_report_is_recorded_for_the_ui_and_changes_no_verdict() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));

    let decisions = sim.input(EventBody::UsageProbeDown(UsageProbeDown {
        host_id: "h1".into(),
        pool: pool(),
        reason: ProbeDownReason::NoRefresh,
        detail: "two prompts with no refresh".into(),
    }));

    assert_eq!(decisions, vec![]);
    assert_eq!(pool_state(&sim), PoolState::Ok);
    assert_eq!(
        sim.state.pools[&pool()].probe,
        state::ProbeHealth::Down {
            reason: ProbeDownReason::NoRefresh,
            detail: "two prompts with no refresh".into(),
        }
    );
}

/// A daemon can name any reset. The pool waits for no more than the window.
#[test]
fn a_reset_further_away_than_its_window_is_taken_as_the_end_of_a_whole_window() {
    let far = Some(Timestamp(i64::MAX));
    let mut body = sample(100, 100, T0);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h.resets_at = far;
        sampled.seven_d.resets_at = far;
    }
    let mut sim = Sim::ready_on_subscription();

    sim.input(body);

    let kept = sim.state.pools[&pool()].last_sample.clone().unwrap();
    assert_eq!(kept.five_h.resets_at, Some(sim.clock + Span::hours(5)));
    assert_eq!(kept.seven_d.resets_at, Some(sim.clock + Span::hours(168)));
}

#[test]
fn a_limit_that_resets_centuries_ahead_stops_the_pool_for_a_week_at_most() {
    let run = || {
        let mut sim = Sim::ready_on_subscription();
        sim.input(sample(10, 10, T0));
        let at = sim.start_task(1);
        (sim, at)
    };
    let week = |sim: &Sim| Some(sim.clock + Span::hours(168));
    let (mut in_stream, at) = run();
    let (mut in_death, dead) = run();

    in_stream.input(EventBody::RuntimeLimitError(RuntimeLimitError {
        host_id: "h1".into(),
        at,
        window: "seven_day".into(),
        reset_at: Some(Timestamp(i64::MAX)),
    }));
    let mut report = death(dead, Cause::Usage);
    if let EventBody::DeathReported(report) = &mut report {
        report.limit_reset_at = Some(Timestamp(i64::MAX));
    }
    in_death.input(report);

    for sim in [in_stream, in_death] {
        let limit = sim.state.pools[&pool()].limit.as_ref();
        assert_eq!(limit.map(|limit| limit.reset_at), week(&sim));
        sim.assert_replays();
    }
}
