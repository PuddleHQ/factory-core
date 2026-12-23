//! No number a daemon sends can panic or wrap the fold: arithmetic on
//! tokens, times and host sizes saturates.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::*;

#[test]
fn token_counts_at_the_limit_of_the_wire_type_saturate() {
    let (mut sim, at) = Sim::running();
    let mut huge = turn(at, 1);
    if let EventBody::RuntimeTurn(turn) = &mut huge {
        turn.input_tokens = u64::MAX;
        turn.output_tokens = u64::MAX;
    }

    sim.input(huge.clone());
    sim.input(huge);

    let attempt = sim.state.attempt(at).unwrap();
    assert_eq!(attempt.total_tokens, u64::MAX);
    assert_eq!(attempt.turns, 2);
}

#[test]
fn a_sample_dated_at_the_start_of_time_is_stale() {
    let mut sim = Sim::ready_on_subscription();

    let decisions = sim.input(sample(10, 10, Timestamp(i64::MIN)));

    // The stale alert of "no sample" gives way to the one of this sample.
    assert_eq!(
        decisions,
        vec![
            EventBody::AlertCleared(Alert {
                kind: AlertKind::UsageStale,
                subject: Subject::Pool { pool: POOL.into() },
                detail: "no sample".into(),
            }),
            alert(
                AlertKind::UsageStale,
                Subject::Pool { pool: POOL.into() },
                "last sample at -9223372036854775808",
            ),
        ]
    );
    assert_eq!(
        sim.state.pools[&PoolId::from(POOL)].state(sim.state.now),
        PoolState::Stale
    );
    assert_eq!(sim.state.next_due(), Some(T0 + Span::secs(30)));
}

#[test]
fn a_host_that_reports_the_largest_sizes_and_ceiling_takes_work() {
    let mut sim = Sim::ready();
    let mut vast = registration("h1", u32::MAX, &[]);
    vast.resources.ram_mb = u64::MAX;
    vast.resources.disk_gb_free = u64::MAX;
    vast.properties.load_ceiling_pct = Some(u32::MAX);
    let everything = Size {
        cores_milli: u32::MAX,
        ram_mb: u64::MAX,
        disk_mb: u64::MAX,
    };

    sim.input(EventBody::HostRegistered(vast.clone()));
    let placed = sim.input(add_task(1, Priority::P2));

    assert_eq!(vast.resources.capacity(), everything);
    assert_eq!(everything.scaled(u32::MAX), everything);
    assert_eq!(everything.plus(WORKER_SIZE), everything);
    assert_eq!(placed[0], job_created(sim.current(1).job_id.0, 1));
    assert_eq!(
        Board::of(&sim.state)
            .place(&Candidate::Row(&sim.state.tasks[&TaskId(1)]))
            .map(|p| p.host_id),
        Ok("h1".into())
    );
}

#[test]
fn times_at_the_ends_of_the_range_saturate() {
    assert_eq!(Timestamp(i64::MAX) + Span::hours(1), Timestamp(i64::MAX));
    assert_eq!(Timestamp(i64::MAX) - Timestamp(i64::MIN), Span(i64::MAX));
    assert_eq!(Timestamp(i64::MIN) - Timestamp(1), Span(i64::MIN));
    assert_eq!(Span(i64::MAX) + Span::secs(1), Span(i64::MAX));
}
