//! Flow 4 §10: `core queue` says what launches next and why each thing waits,
//! by the functions that the launch goes by.
#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{Binding, UsageHold, Waiter};
use fc_domain::model::*;
use fc_domain::pace::{PaceHold, PaceMode, PaceWindow, PacedStart};
use fc_domain::payload::*;
use fc_domain::placement::{Band, SortKey};
use fc_domain::queue_view::{PoolView, QueueView, Waits, WindowView};
use fc_domain::state::{LimitHit, Pool, Sample};
use fc_domain::*;

const REVIEWS: &str = "reviews";

fn of_row(n: u64) -> Waiter {
    Waiter::Task { task_id: TaskId(n) }
}

fn of_job(n: u64) -> Waiter {
    Waiter::Job { job_id: JobId(n) }
}

/// A row of its own area and file.
fn row(n: u64, priority: Priority) -> TaskCreated {
    let mut row = task(n, priority);
    row.footprint = Footprint {
        files: vec![format!("src/{n}.rs")],
        area: format!("a{n}"),
    };
    row
}

fn used(five_h: u32, resets_in: Span, at: Timestamp) -> EventBody {
    let mut body = sample(five_h, 10, at);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h.resets_at = Some(T0 + resets_in);
    }
    body
}

type Shown = (Option<usize>, Waiter, Option<Band>, Binding, i64);

/// Each line, with its `since` in seconds after `T0`.
fn lines(waits: &[Waits<'_>]) -> Vec<Shown> {
    let line = |waits: &Waits<'_>| {
        (
            waits.number,
            waits.held.waiter(),
            waits.held.place.map(SortKey::band),
            waits.held.binding.clone(),
            (waits.since - T0).as_secs(),
        )
    };
    waits.iter().map(line).collect()
}

/// Adds the row a second after the last input.
fn add(sim: &mut Sim, row: TaskCreated) {
    sim.advance(Span::secs(1));
    sim.input(EventBody::TaskCreated(row));
}

fn area_stop(area: &str) -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Area(area.into()),
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    })
}

/// T-1 and T-2 run in the area `core` and fill `h1`. T-3 died and is in
/// backoff. Then one row or job for each other binding.
fn one_per_binding() -> (Sim, u64) {
    let mut config = config(Some(POOL));
    let mut choice = config.tiers[&Tier::Standard][0].clone();
    choice.pool = Some(REVIEWS.into());
    config.tiers.insert(Tier::Complex, vec![choice]);
    let mut sim = Sim::ready_with(config);
    sim.input(used(10, Span::hours(3), T0));
    let mut first = row(1, Priority::P0);
    first.footprint.area = "core".into();
    let mut second = row(2, Priority::P0);
    second.footprint.area = "core".into();
    let running = [sim.start_row(first), sim.start_row(second)];
    let died = sim.start_row(row(3, Priority::P3));
    sim.input(used(60, Span::hours(3), T0));
    sim.input(area_stop("ui"));
    sim.input(death(died, Cause::Network));
    sim.input(register("h1", 8, &running));

    let mut behind = row(4, Priority::P0);
    behind.deps = vec![Edge::done(TaskId(3))];
    add(&mut sim, behind);
    let mut asks = row(5, Priority::P1);
    asks.needs = vec!["D-1".into()];
    add(&mut sim, asks);
    let mut stopped = row(6, Priority::P1);
    stopped.footprint.area = "ui".into();
    add(&mut sim, stopped);
    add(&mut sim, row(7, Priority::P2));
    let mut overlaps = row(8, Priority::P0);
    overlaps.footprint.files = vec!["src/1.rs".into()];
    add(&mut sim, overlaps);
    let mut third = row(9, Priority::P0);
    third.footprint.area = "core".into();
    add(&mut sim, third);
    let mut tagged = row(10, Priority::P0);
    tagged.required_tags = ["gpu".to_owned()].into();
    add(&mut sim, tagged);
    add(&mut sim, row(11, Priority::P0));
    sim.advance(Span::secs(1));
    let (job, _) = place_review(&mut sim, head(7, HEAD));
    (sim, job)
}

#[test]
fn each_binding_is_shown_in_the_total_order_with_its_band_and_since_when() {
    let (sim, job) = one_per_binding();

    let view = sim.state.queue_view();

    let at_the_line = PaceHold {
        window: PaceWindow::FiveH,
        used: Bp(6_000),
        line: Bp(5_602),
        mode: PaceMode::Hold,
        until: Some(T0 + Span(1_804_500)),
    };
    let expected = [
        (
            None,
            of_row(4),
            Some(Band::P0),
            Binding::Deps {
                tasks: [TaskId(3)].into(),
            },
            1,
        ),
        (
            Some(1),
            of_row(8),
            Some(Band::P0),
            Binding::Overlap {
                file: "src/1.rs".into(),
                task_id: TaskId(1),
                files_unknown: false,
            },
            5,
        ),
        (
            Some(2),
            of_row(9),
            Some(Band::P0),
            Binding::AreaCap {
                area: "core".into(),
                running: [TaskId(1), TaskId(2)].into(),
            },
            6,
        ),
        (Some(3), of_row(10), Some(Band::P0), no_slot(&["gpu"]), 7),
        (Some(4), of_row(11), Some(Band::P0), no_room(), 8),
        (
            None,
            of_row(3),
            Some(Band::AsP0),
            backoff(T0 + Span::secs(303)),
            0,
        ),
        (
            None,
            of_row(5),
            Some(Band::Rest),
            Binding::Needs {
                decisions: ["D-1".into()].into(),
            },
            2,
        ),
        (
            Some(5),
            of_row(6),
            Some(Band::Rest),
            Binding::Stop {
                scope: StopScope::Area("ui".into()),
                until: T0 + Span::hours(9),
            },
            3,
        ),
        (
            Some(6),
            of_job(job),
            Some(Band::Rest),
            Binding::Usage {
                pool: REVIEWS.into(),
                hold: UsageHold::Stale,
            },
            9,
        ),
        (
            Some(7),
            of_row(7),
            Some(Band::Rest),
            Binding::Pace {
                pool: POOL.into(),
                hold: at_the_line,
            },
            4,
        ),
    ];
    assert_eq!(lines(&view.queue), expected);
    assert_eq!(view.running, 2);
    assert_eq!(view.unsticks, []);
}

#[test]
fn the_numbers_are_those_of_now_and_the_start_is_that_of_the_reason() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(48, 10, T0));
    sim.input(add_task(1, Priority::P2));
    sim.advance(Span::secs(20));

    let on_sample = sim.input(sample(49, 10, sim.clock));

    let shown = |hold: PaceHold| (hold.used, hold.mode);
    let recorded = sim.state.tasks[&TaskId(1)].held.clone().unwrap().binding;
    let Binding::Pace { hold: recorded, .. } = recorded else {
        panic!("{recorded:?}");
    };
    let view = sim.state.queue_view();
    let Binding::Pace { hold: now, .. } = &view.queue[0].held.binding else {
        panic!("{view:?}");
    };
    assert_eq!(on_sample, []);
    assert_eq!(shown(recorded), (Bp(4_800), PaceMode::Hold));
    assert_eq!(shown(*now), (Bp(4_900), PaceMode::Hold));
    assert_eq!(view.queue[0].since, T0);
    assert_eq!(view.stopped_by.as_ref(), Some(&view.queue[0].held.binding));
    assert_eq!(view.pools[0].windows[0].used, Bp(4_900));
}

/// No pass has recorded the reason yet: it holds from now on.
#[test]
fn a_reason_that_is_not_on_record_holds_since_now() {
    let mut sim = Sim::ready();
    sim.input(area_stop("a1"));
    add(&mut sim, row(1, Priority::P2));
    sim.wait(Span::mins(1));
    let since = |state: &State| state.queue_view().queue[0].since;
    let on_record = since(&sim.state);

    let mut state = sim.state.clone();
    state.stops.clear();
    state.hosts.clear();

    assert_eq!(on_record, T0 + Span::secs(1));
    assert_eq!(since(&state), T0 + Span::secs(61));
}

#[test]
fn an_empty_queue_shows_the_pools_and_no_reason() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));

    let view = sim.state.queue_view();

    let pool = PoolId::from(POOL);
    let window = |window, line| WindowView {
        window,
        used: Bp(1_000),
        line: Some(Bp(line)),
    };
    assert_eq!(
        view,
        QueueView {
            running: 0,
            stopped_by: None,
            pools: vec![PoolView {
                pool: &pool,
                hold: None,
                mode: None,
                windows: vec![
                    window(PaceWindow::FiveH, 4_000),
                    window(PaceWindow::SevenD, 4_428)
                ],
                next_start: Some(T0),
            }],
            unsticks: vec![],
            queue: vec![],
        }
    );
}

#[test]
fn a_paused_and_a_blocked_row_are_not_in_the_queue_and_the_review_of_one_is() {
    let mut sim = landing_on(&["ci", "review"]);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
    let (job, _) = place_review(&mut sim, head(7, HEAD));
    for n in 2..=4 {
        sim.input(add_task(n, Priority::P2));
    }
    let mut state = sim.state.clone();
    let mut set = |n, to| state.tasks.get_mut(&TaskId(n)).unwrap().state = to;
    set(
        1,
        TaskState::Blocked {
            reason: BlockedReason::RelaunchCap,
        },
    );
    set(
        2,
        TaskState::Paused {
            reason: "later".into(),
        },
    );
    set(
        3,
        TaskState::Blocked {
            reason: BlockedReason::RelaunchCap,
        },
    );

    let view = state.queue_view();

    let shown: Vec<_> = view.queue.iter().map(|waits| waits.held.waiter()).collect();
    assert_eq!(shown, [of_job(job), of_row(4)]);
}

/// A window with this use, that resets after `resets_in`.
fn window(used: u32, resets_in: Span) -> UsageWindow {
    UsageWindow {
        used: Bp(used),
        resets_at: Some(T0 + resets_in),
    }
}

const THREE_H: Span = Span::hours(3);
const WEEK: Span = Span::hours(168);

/// A pool with this newest sample, at `T0`. The line of a 5 h window that
/// resets in 3 h is at 56 % then, and that of a week that begins at 20 %.
fn sampled(five_h: UsageWindow, seven_d: UsageWindow) -> Pool {
    Pool {
        last_sample: Some(Sample {
            five_h,
            seven_d,
            sampled_at: T0,
            source: SampleSource::Probe,
            seq: 1,
        }),
        ..Pool::default()
    }
}

fn with_pool(pool: Pool) -> State {
    State {
        now: T0,
        pools: [(PoolId::from(POOL), pool)].into(),
        ..State::default()
    }
}

/// What holds everything, the mode of pacing and the next start that is not P0.
fn shown(pool: Pool) -> (Option<UsageHold>, Option<PaceMode>, Option<Timestamp>) {
    let state = with_pool(pool);
    let pool = &state.queue_view().pools[0];
    (pool.hold, pool.mode, pool.next_start)
}

#[test]
fn a_pool_shows_its_mode_and_when_the_next_start_can_come() {
    let used = |five_h| sampled(window(five_h, THREE_H), window(100, WEEK));
    let started = |ago: &[i64]| {
        let start = |(n, ago): (u64, &i64)| PacedStart {
            of: at(n, 1),
            started: T0 + Span::mins(-ago),
        };
        Pool {
            paced_starts: (1..).zip(ago).map(start).collect(),
            ..used(5_000)
        }
    };
    let no_reset = UsageWindow {
        used: Bp(6_000),
        resets_at: None,
    };
    let after = |span| Some(T0 + span);

    let slow = Some(PaceMode::Slow);
    let hold = Some(PaceMode::Hold);
    assert_eq!(shown(used(1_000)), (None, None, Some(T0)));
    assert_eq!(shown(started(&[10])), (None, slow, Some(T0)));
    assert_eq!(
        shown(started(&[20, 10])),
        (None, slow, after(Span::mins(10)))
    );
    assert_eq!(shown(used(6_000)), (None, hold, after(Span(1_804_500))));
    assert_eq!(
        shown(sampled(no_reset, window(100, WEEK))),
        (None, hold, None)
    );
}

#[test]
fn a_pool_that_starts_nothing_shows_the_later_end_of_its_limit_and_its_line() {
    let limited = |week| Pool {
        limit: Some(LimitHit {
            reset_at: T0 + THREE_H,
            source: LimitSource::Runtime,
        }),
        ..sampled(window(1_000, THREE_H), window(week, WEEK))
    };
    let stop = Some(UsageHold::Stop {
        reset_at: Some(T0 + THREE_H),
    });
    let later = T0 + Span(15_220_800);

    assert_eq!(shown(limited(100)), (stop, None, Some(T0 + THREE_H)));
    assert_eq!(
        shown(limited(2_150)),
        (stop, Some(PaceMode::Hold), Some(later))
    );
    assert_eq!(shown(Pool::default()), (Some(UsageHold::Stale), None, None));
}

/// The use is that of a window that is over, so there is no line to hold it
/// against.
#[test]
fn a_window_that_has_reset_has_no_line() {
    let state = with_pool(sampled(
        window(9_500, Span(0)),
        window(4_990, Span::hours(84)),
    ));

    let view = state.queue_view();

    let shown = |window, used, line| WindowView {
        window,
        used: Bp(used),
        line,
    };
    assert_eq!(
        view.pools[0].windows,
        [
            shown(PaceWindow::FiveH, 9_500, None),
            shown(PaceWindow::SevenD, 4_990, Some(Bp(5_000)))
        ]
    );
}

/// The unstick of a row waits above the queue, and is no candidate.
#[test]
fn a_held_unstick_is_shown_outside_the_queue() {
    let mut sim = Sim::ready();
    let at = sim.start_task(1);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(area_stop("core"));
    sim.advance(Span::secs(5));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));

    let view = sim.state.queue_view();

    let stop = Binding::Stop {
        scope: StopScope::Area("core".into()),
        until: T0 + Span::hours(9),
    };
    assert_eq!(lines(&view.unsticks), [(None, of_row(1), None, stop, 5)]);
    assert_eq!((view.queue, view.stopped_by), (vec![], None));
    // The row is at its pull request, and nothing runs for it.
    assert_eq!(view.running, 0);
}
