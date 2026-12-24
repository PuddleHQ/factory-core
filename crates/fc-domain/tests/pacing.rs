//! Flow 4 §5: work that is not P0 stays under a line that rises over each usage
//! window. At the line it waits, and close to it 2 attempts start in 30 min.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{Binding, BindingKind, IdleReason, Waiter};
use fc_domain::knobs;
use fc_domain::model::*;
use fc_domain::pace::PaceMode::{Hold, Slow};
use fc_domain::pace::PaceWindow::{FiveH, SevenD};
use fc_domain::pace::{PaceHold, PaceMode, PaceWindow};
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::state::{Pool, Sample};
use fc_domain::*;
use serde_json::json;

const ONE_MS: Span = Span(1);
const FIVE_H: Span = Span::hours(5);
const SEVEN_D: Span = Span::hours(168);

/// The use of a window in basis points, and its reset.
type Used = (u32, Option<Timestamp>);

fn before(at: Timestamp) -> Timestamp {
    at + Span(-ONE_MS.0)
}

#[expect(clippy::unnecessary_wraps, reason = "a window has a reset or none")]
fn resets_in(span: Span) -> Option<Timestamp> {
    Some(T0 + span)
}

/// The week at its start with 10 % used: it never binds.
fn quiet() -> Used {
    (1_000, resets_in(SEVEN_D))
}

fn window((used, resets_at): Used) -> UsageWindow {
    UsageWindow {
        used: Bp(used),
        resets_at,
    }
}

fn used(five: Used, seven: Used, at: Timestamp) -> EventBody {
    let mut body = sample(0, 0, at);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h = window(five);
        sampled.seven_d = window(seven);
    }
    body
}

/// A pool whose newest sample is this, at `T0`.
fn pool(five: Used, seven: Used) -> Pool {
    Pool {
        last_sample: Some(Sample {
            five_h: window(five),
            seven_d: window(seven),
            sampled_at: T0,
            source: SampleSource::Probe,
            seq: 1,
        }),
        ..Pool::default()
    }
}

/// `h1` on the subscription at this use, with room for ten rows.
fn at_use(five: Used, seven: Used) -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(Some(POOL)));
    sim.input(roomy());
    sim.input(used(five, seven, T0));
    sim
}

fn roomy() -> EventBody {
    let mut host = registration("h1", 40, &[]);
    host.resources.ram_mb = 400_000;
    host.runtimes = vec![runtime(true, 10)];
    EventBody::HostRegistered(host)
}

fn row(n: u64, priority: Priority) -> TaskCreated {
    let mut row = without_area(n);
    row.priority = priority;
    row
}

fn add(sim: &mut Sim, n: u64, priority: Priority) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row(n, priority)))
}

/// Starts the row, and a tool call of the run stays open, so that it runs for
/// hours without a sign.
fn long_run(sim: &mut Sim, n: u64, priority: Priority) -> AttemptRef {
    let at = sim.start_row(row(n, priority));
    sim.input(tool_use(at, "build"));
    at
}

fn held(sim: &Sim, n: u64) -> Option<Binding> {
    binding_of(sim, Waiter::Task { task_id: TaskId(n) })
}

fn binding_of(sim: &Sim, waiter: Waiter) -> Option<Binding> {
    let board = Board::of(&sim.state);
    let hold = board.held().find(|held| held.waiter() == waiter)?;
    Some(hold.binding)
}

fn pace(hold: PaceHold) -> Binding {
    Binding::Pace {
        pool: POOL.into(),
        hold,
    }
}

fn hold(
    window: PaceWindow,
    used: u32,
    line: u32,
    mode: PaceMode,
    until: Option<Timestamp>,
) -> PaceHold {
    PaceHold {
        window,
        used: Bp(used),
        line: Bp(line),
        mode,
        until,
    }
}

/// Of three P2 rows, how many launch at once, and what holds the last.
fn three_rows(five: Used, seven: Used) -> (usize, Option<Binding>) {
    let mut sim = at_use(five, seven);
    for n in 1..=3 {
        add(&mut sim, n, Priority::P2);
    }
    sim.assert_replays();
    (sim.state.live_attempts().count(), held(&sim, 3))
}

fn kinds(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|alert| alert.kind).collect()
}

/// Time passes, and every 10 min a sample shows the same use.
fn goes_on(sim: &mut Sim, span: Span, five: Used, seven: Used) -> Vec<EventBody> {
    let end = sim.clock + span;
    let mut decisions = Vec::new();
    while sim.clock < end {
        decisions.extend(sim.input(used(five, seven, sim.clock)));
        let left = end - sim.clock;
        decisions.extend(sim.wait(left.min(Span::mins(10))));
    }
    decisions
}

fn holds_recorded(events: &[EventBody]) -> usize {
    let holds = |event: &&EventBody| matches!(event, EventBody::QueueHeld(_));
    events.iter().filter(holds).count()
}

fn restart(sim: &mut Sim, running: &[AttemptRef]) {
    sim.boot(config_with_complex(Some(POOL)));
    let mut host = roomy();
    if let EventBody::HostRegistered(host) = &mut host {
        host.running = registration("h1", 40, running).running;
    }
    sim.input(host);
}

// ---------- the line ----------

#[test]
fn the_line_rises_from_the_burst_to_80_percent() {
    let at = |window: PaceWindow, left: Span| window.line(Some(T0 + left), T0).map(|line| line.0);
    let five = [FIVE_H, Span::mins(150), ONE_MS].map(|left| at(FiveH, left));
    let seven = [SEVEN_D, Span::hours(84), ONE_MS].map(|left| at(SevenD, left));

    // One millisecond before the end the line is still rounded down.
    assert_eq!(five, [Some(4_000), Some(6_000), Some(7_999)]);
    assert_eq!(seven, [Some(2_000), Some(5_000), Some(7_999)]);
    for window in [FiveH, SevenD] {
        assert_eq!(at(window, Span(0)), None);
        assert_eq!(at(window, Span(-1)), None);
    }
    // No reset is known, or it is further away than the window is long.
    assert_eq!(FiveH.line(None, T0), Some(Bp(4_000)));
    assert_eq!(at(FiveH, Span::hours(90)), Some(4_000));
    assert_eq!(at(FiveH, Span(i64::MAX)), Some(4_000));
}

#[test]
fn a_row_waits_at_the_line_and_two_start_from_85_percent_of_it() {
    let three_h = resets_in(Span::hours(3));
    let five =
        |used, line, mode, until: Span| Some(pace(hold(FiveH, used, line, mode, resets_in(until))));

    // 40 % of the window has passed, so the line is at 56 %. One basis point
    // of it is 4.5 s.
    assert_eq!(
        three_rows((5_600, three_h), quiet()),
        (0, five(5_600, 5_600, Hold, Span(4_500)))
    );
    // The line is over 5599 / 0.85 = 6587 in 74 min. Before that a start comes
    // after 30 min.
    assert_eq!(
        three_rows((5_599, three_h), quiet()),
        (2, five(5_599, 5_600, Slow, Span::mins(30)))
    );
    assert_eq!(
        three_rows((4_760, three_h), quiet()),
        (2, five(4_760, 5_600, Slow, Span(4_500)))
    );
    assert_eq!(three_rows((4_759, three_h), quiet()), (3, None));
    // A fresh window: 85 % of 40 % is 34 %.
    let fresh = resets_in(FIVE_H);
    assert_eq!(
        three_rows((3_400, fresh), quiet()),
        (2, five(3_400, 4_000, Slow, Span(4_500)))
    );
    assert_eq!(three_rows((3_399, fresh), quiet()), (3, None));
}

/// The numbers of 2026-11-17 and of 2026-12-05 (flow 4 §5).
#[test]
fn both_incidents_would_have_held_new_work_and_no_p0_row() {
    let of_november = ((6_600, resets_in(Span::hours(3))), quiet());
    // 56 % of the week has passed.
    let of_december = (
        (1_000, resets_in(FIVE_H)),
        (5_400, resets_in(Span::secs(266_112))),
    );

    let expected = [
        hold(
            FiveH,
            6_600,
            5_600,
            Hold,
            // The line is at 66.01 % after 65.025 % of the 5 h.
            resets_in(Span(4_504_500)),
        ),
        hold(
            SevenD,
            5_400,
            5_360,
            Hold,
            // 41 steps of 100.8 s.
            resets_in(Span(4_132_800)),
        ),
    ];
    for ((five, seven), expected) in [of_november, of_december].into_iter().zip(expected) {
        assert_eq!(three_rows(five, seven), (0, Some(pace(expected))));
        let mut sim = at_use(five, seven);
        add(&mut sim, 1, Priority::P0);
        assert_eq!(sim.task_state(1), TaskState::Running);
    }
}

#[test]
fn p0_work_runs_up_to_the_stop_at_90_percent() {
    let reset = resets_in(Span::hours(1));
    let launched = [8_999, 9_000, 15_000].map(|share| {
        let mut sim = at_use((share, reset), (share, reset));
        add(&mut sim, 1, Priority::P0);
        add(&mut sim, 2, Priority::P1);
        let kinds = [1, 2].map(|n| held(&sim, n).map(|binding| binding.kind()));
        sim.assert_replays();
        kinds
    });

    let stop = Some(BindingKind::Usage);
    assert_eq!(
        launched,
        [[None, Some(BindingKind::Pace)], [stop, stop], [stop, stop]]
    );
}

#[test]
fn a_window_with_no_known_reset_has_the_line_of_its_start_and_names_no_end() {
    let hold = |used| pool((used, None), quiet()).pace_hold(T0);

    assert_eq!(hold(3_999), None);
    let at_the_line = PaceHold {
        window: FiveH,
        used: Bp(4_000),
        line: Bp(4_000),
        mode: Hold,
        until: None,
    };
    assert_eq!(hold(4_000), Some(at_the_line));
    // The 5 h window has an end, and the week has none.
    let both = pool((5_000, resets_in(FIVE_H)), (2_000, None));
    assert_eq!(both.pace_hold(T0).unwrap().until, None);
}

#[test]
fn a_window_whose_reset_has_passed_holds_nothing_and_is_no_judge() {
    let passed = Some(T0);
    assert_eq!(three_rows((8_500, passed), quiet()), (3, None));
    assert_eq!(
        three_rows((1_000, resets_in(FIVE_H)), (8_500, passed)),
        (3, None)
    );

    let judged = pool((8_500, passed), quiet());
    assert_eq!(judged.state(before(T0)), PoolState::Judge);
    assert_eq!(judged.state(T0), PoolState::Ok);
    // A window that has just reset starts at its burst again.
    let next = pool((200, resets_in(FIVE_H)), quiet());
    assert_eq!(next.pace_hold(T0), None);
}

#[test]
fn of_two_windows_the_stricter_one_is_named_and_then_the_last_to_end() {
    let half = resets_in(Span::mins(150));
    let half_a_week = resets_in(Span::hours(84));
    let named = |five: u32, seven: u32| {
        let mut sim = at_use((five, half), (seven, half_a_week));
        for n in 1..=3 {
            add(&mut sim, n, Priority::P2);
        }
        let Some(Binding::Pace { hold, .. }) = held(&sim, 3) else {
            return None;
        };
        Some((hold.window, hold.mode))
    };

    assert_eq!(named(5_100, 5_000), Some((SevenD, Hold)));
    assert_eq!(named(6_000, 4_250), Some((FiveH, Hold)));
    // 1 basis point of the line is 4.5 s of the 5 h window, and 100.8 s of
    // the week.
    assert_eq!(named(6_000, 5_000), Some((SevenD, Hold)));
    assert_eq!(named(6_500, 5_000), Some((FiveH, Hold)));
    assert_eq!(named(5_100, 4_250), Some((SevenD, Slow)));
    assert_eq!(named(5_099, 4_250), Some((SevenD, Slow)));
    assert_eq!(named(5_099, 4_249), None);
}

#[test]
fn of_two_equal_holds_the_one_with_no_known_end_is_named_and_then_the_5_h_one() {
    let named = |five, seven| pool((8_000, five), (8_000, seven)).pace_hold(T0);
    let window = |five, seven| named(five, seven).map(|hold| (hold.window, hold.until));
    let (hour, day) = (resets_in(Span::hours(1)), resets_in(Span::hours(24)));

    assert_eq!(window(hour, day), Some((SevenD, day)));
    assert_eq!(window(hour, hour), Some((FiveH, hour)));
    assert_eq!(window(None, day), Some((FiveH, None)));
    assert_eq!(window(hour, None), Some((SevenD, None)));
    assert_eq!(window(None, None), Some((FiveH, None)));
}

/// Whatever the sample says, the pool admits work at the end that it names,
/// and not one millisecond earlier.
#[test]
fn the_pool_opens_exactly_at_the_end_that_it_names() {
    let mut dice = Dice(7);
    let mut seen = [0_u32; 3];
    for _ in 0..20_000 {
        let mut used = |span: Span| {
            let left = i64::try_from(dice.below(u64::try_from(span.0).unwrap() + 1)).unwrap();
            let share = u32::try_from(dice.below(9_000)).unwrap();
            let is_known = dice.below(20) > 0;
            (share, is_known.then_some(T0 + Span(left)))
        };
        let mut pool = pool(used(FIVE_H), used(SEVEN_D));
        for n in 0..dice.below(4) {
            let ago = i64::try_from(dice.below(31 * 60_000)).unwrap();
            pool.paced_starts.push(pace::PacedStart {
                of: at(n, 1),
                started: T0 + Span(-ago),
            });
        }
        pool.paced_starts.sort_by_key(|start| start.started);
        let Some(hold) = pool.pace_hold(T0) else {
            seen[0] += 1;
            continue;
        };
        let Some(until) = hold.until else {
            assert_eq!(hold.mode, Hold);
            seen[1] += 1;
            continue;
        };
        seen[2] += 1;
        assert!(until > T0);
        assert!(pool.pace_hold(before(until)).is_some(), "{pool:?}");
        assert_eq!(pool.pace_hold(until), None, "{pool:?}");
    }
    assert!(seen.iter().all(|count| *count > 100), "{seen:?}");
}

#[test]
fn a_share_far_over_100_percent_waits_for_the_reset() {
    let hold = pool((u32::MAX, resets_in(FIVE_H)), quiet()).pace_hold(T0);

    assert_eq!(hold.unwrap().until, resets_in(FIVE_H));
}

// ---------- slow mode ----------

#[test]
fn in_slow_mode_the_third_row_starts_30_min_after_the_first() {
    let reset = resets_in(Span::hours(3));
    let mut sim = at_use((5_000, reset), quiet());
    for n in 1..=2 {
        long_run(&mut sim, n, Priority::P2);
    }
    let third = add(&mut sim, 3, Priority::P2);
    let slow = |used, line, until| pace(hold(FiveH, used, line, Slow, resets_in(until)));
    // The line is over 50 / 0.85 = 58.82 % before a start is free again.
    let binding = slow(5_000, 5_600, Span(1_273_500));
    assert_eq!(
        third,
        [
            row_held(3, binding.clone()),
            fill_stopped(IdleReason::Limit, binding, 2)
        ]
    );

    sim.wait(Span::mins(19));
    sim.input(used((5_200, reset), quiet(), sim.clock));
    sim.wait(Span::mins(11) + Span(-ONE_MS.0));
    assert_eq!(held(&sim, 3), Some(slow(5_200, 5_999, Span::mins(30))));
    assert_eq!(sim.state.next_due(), resets_in(Span::mins(30)));
    sim.advance(ONE_MS);
    let at_the_end = sim.tick();

    assert!(names(&at_the_end).contains(&"attempt.created"));
    assert_eq!(held(&sim, 3), None);
    sim.assert_replays();
}

#[test]
fn p0_starts_do_not_count_for_slow_mode() {
    let mut sim = at_use((5_000, resets_in(Span::hours(3))), quiet());
    for (n, priority) in (1..).zip([
        Priority::P0,
        Priority::P0,
        Priority::P2,
        Priority::P1,
        Priority::P3,
        Priority::P0,
    ]) {
        add(&mut sim, n, priority);
    }

    let waits = [1, 2, 3, 4, 5, 6].map(|n| held(&sim, n).is_some());
    assert_eq!(waits, [false, false, false, false, true, false]);
}

#[test]
fn a_rejected_attempt_ran_nothing_and_does_not_count() {
    let mut sim = at_use((5_000, resets_in(Span::hours(3))), quiet());
    add(&mut sim, 1, Priority::P2);
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: sim.current(1),
        reason: RejectReason::RuntimeUnavailable,
        detail: "no".into(),
    }));
    assert_eq!(sim.state.pools[&POOL.into()].paced_starts, []);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    }));
    let mut host = heartbeat("h1");
    if let EventBody::HostHeartbeat(host) = &mut host {
        host.runtimes = vec![runtime(true, 10)];
    }
    sim.input(host);

    for n in 2..=4 {
        add(&mut sim, n, Priority::P2);
    }

    let waits = [2, 3, 4].map(|n| held(&sim, n).is_some());
    assert_eq!(waits, [false, false, true]);
    sim.assert_replays();
}

#[test]
fn the_starts_of_slow_mode_outlive_a_restart_of_the_core() {
    let mut sim = at_use((5_000, resets_in(Span::hours(3))), quiet());
    let runs = [1, 2].map(|n| long_run(&mut sim, n, Priority::P2));
    add(&mut sim, 3, Priority::P2);
    let before = held(&sim, 3);

    restart(&mut sim, &runs);

    assert_eq!(sim.state.pools[&POOL.into()].paced_starts.len(), 2);
    assert!(before.is_some());
    assert_eq!(held(&sim, 3), before);
    sim.assert_replays();
}

#[test]
fn the_starts_that_no_longer_count_leave_the_state() {
    let mut sim = at_use((1_000, resets_in(FIVE_H)), quiet());
    long_run(&mut sim, 1, Priority::P2);
    goes_on(
        &mut sim,
        Span::mins(29),
        (1_000, resets_in(FIVE_H)),
        quiet(),
    );
    long_run(&mut sim, 2, Priority::P2);
    let two = sim.state.pools[&POOL.into()].paced_starts.len();
    goes_on(&mut sim, Span::mins(1), (1_000, resets_in(FIVE_H)), quiet());
    long_run(&mut sim, 3, Priority::P2);

    let kept = sim.state.pools[&POOL.into()].paced_starts.iter();
    let kept: Vec<_> = kept.map(|start| start.of).collect();
    assert_eq!((two, kept), (2, vec![sim.current(2), sim.current(3)]));
}

// ---------- what the pace holds ----------

#[test]
fn a_second_choice_with_no_pool_takes_the_row_and_each_pool_counts_its_own_starts() {
    let choice = |model: &str, pool: Option<&str>| RuntimeChoice {
        runtime: "claude-cli".into(),
        model: model.into(),
        pool: pool.map(PoolId::from),
    };
    let on = |second: Option<&str>| {
        let choices = vec![choice("sonnet", Some(POOL)), choice("haiku", second)];
        let mut sim = Sim::ready_with(CoreConfig {
            tiers: [(Tier::Standard, choices)].into(),
        });
        sim.input(roomy());
        let slow = (5_000, resets_in(Span::hours(3)));
        sim.input(used(slow, quiet(), T0));
        let mut other = used(slow, quiet(), T0);
        if let EventBody::UsageSampled(sampled) = &mut other {
            sampled.pool = "other".into();
        }
        sim.input(other);
        for n in 1..=5 {
            add(&mut sim, n, Priority::P2);
        }
        let models: Vec<String> = sim
            .state
            .live_attempts()
            .map(|(_, attempt)| attempt.model.clone())
            .collect();
        (models, held(&sim, 5).map(|binding| binding.kind()))
    };

    let of_none = ["sonnet", "sonnet", "haiku", "haiku", "haiku"].map(str::to_owned);
    assert_eq!(on(None), (of_none.to_vec(), None));
    assert_eq!(
        on(Some("other")),
        (of_none[..4].to_vec(), Some(BindingKind::Pace))
    );
}

#[test]
fn pace_binds_after_the_pool_and_before_a_file() {
    let mut sim = at_use((5_600, resets_in(Span::hours(3))), quiet());
    let mut first = row(1, Priority::P0);
    first.footprint.files = vec!["src/a.rs".into()];
    let mut second = row(2, Priority::P2);
    second.footprint.files = vec!["src/a.rs".into()];
    sim.input(EventBody::TaskCreated(first));
    sim.input(EventBody::TaskCreated(second));
    let kind = |sim: &Sim| held(sim, 2).map(|binding| binding.kind());

    let at_the_line = kind(&sim);
    sim.input(used((9_000, resets_in(Span::hours(3))), quiet(), T0));
    let at_the_stop = kind(&sim);
    sim.input(used((1_000, resets_in(Span::hours(3))), quiet(), T0));

    assert_eq!(at_the_line, Some(BindingKind::Pace));
    assert_eq!(at_the_stop, Some(BindingKind::Usage));
    assert_eq!(kind(&sim), Some(BindingKind::Overlap));
}

#[test]
fn a_live_run_goes_on_at_the_line_and_its_relaunch_waits() {
    let reset = resets_in(Span::hours(3));
    let mut sim = at_use((1_000, reset), quiet());
    let at = long_run(&mut sim, 1, Priority::P2);

    let on_the_line = sim.input(used((6_000, reset), quiet(), T0));
    assert_eq!(on_the_line, []);
    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
    sim.input(death(at, Cause::InvalidResult));

    assert_eq!(sim.task_state(1), queued(None));
    let until = resets_in(Span(1_804_500));
    let expected = hold(FiveH, 6_000, 5_600, Hold, until);
    assert_eq!(held(&sim, 1), Some(pace(expected)));
}

/// T-1 has a red pull request, and one start of slow mode is left.
fn red_pr(priority: Priority) -> Sim {
    let mut sim = at_use((1_000, resets_in(Span::hours(3))), quiet());
    let at = sim.start_row(row(1, priority));
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim
}

fn unstick(sim: &mut Sim) -> Vec<EventBody> {
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }))
}

/// F4-J33: the pace holds an `unstick` as it holds a launch of its row.
#[test]
fn an_unstick_waits_at_the_line_unless_its_row_is_p0() {
    let reset = resets_in(Span::hours(3));
    let mut sim = red_pr(Priority::P2);
    sim.input(used((5_600, reset), quiet(), T0));

    unstick(&mut sim);
    let at_the_line = held(&sim, 1).map(|binding| binding.kind());
    let under_it = sim.input(used((5_000, reset), quiet(), T0));
    add(&mut sim, 2, Priority::P2);

    assert_eq!(at_the_line, Some(BindingKind::Pace));
    let second = sim.current(1);
    assert!(under_it.contains(&attempt_created(second, "h1", AttemptReason::Unstick)));
    // The first run of T-1 and its `unstick` are the two starts.
    assert_eq!(
        held(&sim, 2).map(|binding| binding.kind()),
        Some(BindingKind::Pace)
    );
    sim.assert_replays();

    let mut fixes = red_pr(Priority::P0);
    fixes.input(used((5_600, reset), quiet(), T0));
    let launched = unstick(&mut fixes);
    assert!(names(&launched).contains(&"attempt.created"));
}

/// F4-J59: a review is paced as the row whose head it reviews.
#[test]
fn a_review_waits_at_the_line_unless_its_row_is_p0() {
    let reset = resets_in(Span::hours(3));
    let review_at = |priority, share| {
        let mut sim = at_use((1_000, reset), quiet());
        sim.input(requiring(&["ci", "review"]));
        let first = sim.start_row(row(1, priority));
        sim.input(finish_with_branch(first, HEAD));
        sim.input(pr_opened(7, HEAD));
        sim.input(used((share, reset), quiet(), T0));
        sim.input(green(HEAD));
        let (job, _) = active_review(&sim, 7).unwrap();
        let waiter = Waiter::Job { job_id: JobId(job) };
        let kind = binding_of(&sim, waiter).map(|binding| binding.kind());
        let starts = sim.state.pools[&POOL.into()].paced_starts.len();
        sim.assert_replays();
        (kind, starts)
    };

    assert_eq!(review_at(Priority::P2, 5_600), (Some(BindingKind::Pace), 1));
    assert_eq!(review_at(Priority::P2, 5_000), (None, 2));
    assert_eq!(review_at(Priority::P0, 5_600), (None, 0));

    let mut own = at_use((5_600, reset), quiet());
    let (_, decisions) = place_review_as(&mut own, head(7, HEAD), Some(Priority::P0));
    assert!(names(&decisions).contains(&"attempt.created"));
    assert_eq!(own.state.pools[&POOL.into()].paced_starts, []);
}

// ---------- what a P0 row waits for ----------

/// T-`n`, P2 in the area `core`, has finished: its pull request 6 + `n`
/// changes `src/<n>.rs`, its checks pass, and only the review is missing.
fn finishes(sim: &mut Sim, n: u64) {
    let sha = format!("{n:040}");
    open_pr(sim, n, n + 6, &sha);
    let mut seen = observation(&sha, Some(Conclusion::Success));
    seen.pr = n + 6;
    seen.changed_files = Some(vec![format!("src/{n}.rs")]);
    sim.input(observed(seen));
}

/// The week is at 75 % with 74 h to go, so its line is at 53.5 %.
const WEEK: Used = (7_500, Some(Timestamp(T0.0 + 74 * 3_600_000)));

/// T-1 to T-`count` have finished, and their reviews wait for the week.
fn finished(count: u64) -> Sim {
    let mut sim = at_use(quiet_5_h(), WEEK_AT_REST);
    sim.input(requiring(&["ci", "review"]));
    for n in 1..=count {
        sim.input(add_task(n, Priority::P2));
    }
    sim.input(used(quiet_5_h(), WEEK, T0));
    for n in 1..=count {
        finishes(&mut sim, n);
    }
    let paced = Some(BindingKind::Pace);
    for n in 1..=count {
        assert_eq!(review_held(&sim, n), paced);
    }
    sim
}

const WEEK_AT_REST: Used = (1_000, Some(Timestamp(T0.0 + 168 * 3_600_000)));

fn quiet_5_h() -> Used {
    (1_000, resets_in(FIVE_H))
}

/// What holds the review of T-`n`. `None` when it runs.
fn review_held(sim: &Sim, n: u64) -> Option<BindingKind> {
    let (job, _) = active_review(sim, n + 6).unwrap();
    let hold = binding_of(sim, Waiter::Job { job_id: JobId(job) });
    let has_run = !sim.state.jobs[&JobId(job)].attempts.is_empty();
    assert_eq!(hold.is_none(), has_run);
    hold.map(|binding| binding.kind())
}

fn starts(sim: &Sim) -> usize {
    sim.state.pools[&POOL.into()].paced_starts.len()
}

/// T-9, P0.
fn urgent(change: impl FnOnce(&mut TaskCreated)) -> EventBody {
    let mut row = row(9, Priority::P0);
    change(&mut row);
    EventBody::TaskCreated(row)
}

/// F4-J64: both rows have a place that the P0 row waits for.
#[test]
fn the_pace_lets_the_reviews_pass_that_a_p0_row_waits_for() {
    let mut area = finished(2);
    let before = starts(&area);
    area.input(add_task(9, Priority::P0));
    assert_eq!(held(&area, 9).unwrap().kind(), BindingKind::AreaCap);
    assert_eq!([1, 2].map(|n| review_held(&area, n)), [None, None]);
    // They take no start of slow mode.
    assert_eq!((before, starts(&area)), (2, 2));
    area.assert_replays();

    let mut file = finished(2);
    file.input(urgent(|row| row.footprint.files = vec!["src/2.rs".into()]));
    assert_eq!(held(&file, 9).unwrap().kind(), BindingKind::Overlap);
    let paced = Some(BindingKind::Pace);
    assert_eq!([1, 2].map(|n| review_held(&file, n)), [paced, None]);

    let mut dep = finished(2);
    dep.input(urgent(|row| row.deps = vec![Edge::done(TaskId(1))]));
    assert_eq!(held(&dep, 9).unwrap().kind(), BindingKind::Deps);
    assert_eq!([1, 2].map(|n| review_held(&dep, n)), [None, paced]);
}

/// New work over the line is what the user ruled out.
#[test]
fn a_row_that_has_not_begun_waits_for_the_pace_also_before_a_p0_row() {
    let mut sim = at_use(quiet_5_h(), WEEK);
    add(&mut sim, 1, Priority::P2);

    sim.input(urgent(|row| row.deps = vec![Edge::done(TaskId(1))]));

    assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Pace);
    assert_eq!(held(&sim, 9).unwrap().kind(), BindingKind::Deps);
}

/// T-1, P2, has no pull request yet and is back in the queue. A P0 row has a
/// dep on it.
#[test]
fn a_row_that_lost_its_run_has_begun_and_one_with_a_rejected_attempt_has_not() {
    let after = |end: fn(&mut Sim, AttemptRef)| {
        let mut sim = at_use(quiet_5_h(), WEEK_AT_REST);
        let created = sim.input(add_task(1, Priority::P2));
        assert!(names(&created).contains(&"attempt.created"));
        sim.input(used(quiet_5_h(), WEEK, T0));
        let first = sim.current(1);
        end(&mut sim, first);
        sim.wait(Span::mins(6));
        let alone = held(&sim, 1).map(|binding| binding.kind());
        sim.input(urgent(|row| row.deps = vec![Edge::done(TaskId(1))]));
        assert_eq!(held(&sim, 9).unwrap().kind(), BindingKind::Deps);
        sim.assert_replays();
        (alone, held(&sim, 1).map(|binding| binding.kind()))
    };
    let paced = Some(BindingKind::Pace);

    let lost = after(|sim, first| {
        sim.start(first);
        sim.input(death(first, Cause::Network));
    });
    assert_eq!(lost, (paced, None));
    let rejected = after(|sim, first| {
        sim.input(EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at: first,
            reason: RejectReason::RuntimeUnavailable,
            detail: "no".into(),
        }));
    });
    assert_eq!(rejected, (paced, paced));
}

/// The end of T-1 would start nothing.
#[test]
fn a_p0_row_that_waits_for_something_else_first_lets_nothing_pass() {
    let mut decision = finished(1);
    decision.input(urgent(|row| {
        row.footprint.files = vec!["src/1.rs".into()];
        row.needs = vec!["D-1".into()];
    }));
    assert_eq!(held(&decision, 9).unwrap().kind(), BindingKind::Needs);
    assert_eq!(review_held(&decision, 1), Some(BindingKind::Pace));

    let mut stopped = finished(1);
    stopped.input(EventBody::StopSet(StopSet {
        scope: StopScope::Area("docs".into()),
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
    stopped.input(urgent(|row| {
        row.footprint.files = vec!["src/1.rs".into()];
        row.footprint.area = "docs".into();
    }));
    assert_eq!(held(&stopped, 9).unwrap().kind(), BindingKind::Stop);
    assert_eq!(review_held(&stopped, 1), Some(BindingKind::Pace));

    // Its first wait is the dep, and the decision comes after it.
    let mut both = finished(1);
    both.input(urgent(|row| {
        row.deps = vec![Edge::done(TaskId(1))];
        row.needs = vec!["D-1".into()];
    }));
    assert_eq!(held(&both, 9).unwrap().kind(), BindingKind::Deps);
    assert_eq!(review_held(&both, 1), None);
}

#[test]
fn the_pace_holds_the_review_again_when_the_p0_row_is_gone() {
    let mut sim = finished(1);
    sim.input(urgent(|row| row.footprint.files = vec!["src/1.rs".into()]));
    let (job, _) = active_review(&sim, 7).unwrap();
    let review = at(job, 1);
    sim.start(review);

    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(9),
        reason: "nobody needs it".into(),
    }));
    let runs_on = sim.state.attempt(review).unwrap().state.is_live();
    sim.input(death(review, Cause::Network));
    sim.wait(Span::mins(10));

    assert!(runs_on);
    let waiter = Waiter::Job { job_id: JobId(job) };
    let hold = binding_of(&sim, waiter).map(|binding| binding.kind());
    assert_eq!(hold, Some(BindingKind::Pace));
}

/// The stop at 90 % holds it as it holds the P0 row.
#[test]
fn a_review_that_a_p0_row_waits_for_stays_under_the_stop_of_the_pool() {
    let mut sim = finished(1);
    sim.input(used((9_000, resets_in(FIVE_H)), WEEK, T0));

    sim.input(urgent(|row| row.footprint.files = vec!["src/1.rs".into()]));

    assert_eq!(review_held(&sim, 1), Some(BindingKind::Usage));
}

#[test]
fn an_unstick_that_a_p0_row_waits_for_passes_the_pace() {
    let mut sim = red_pr(Priority::P2);
    let mut red = observation(HEAD, Some(Conclusion::Failure));
    red.changed_files = Some(vec!["src/a.rs".into()]);
    sim.input(observed(red));
    sim.input(used((7_900, resets_in(FIVE_H)), quiet(), T0));
    unstick(&mut sim);
    let alone = held(&sim, 1).map(|binding| binding.kind());

    sim.input(urgent(|row| row.footprint.files = vec!["src/a.rs".into()]));

    assert_eq!(alone, Some(BindingKind::Pace));
    assert_eq!(held(&sim, 1), None);
    assert_eq!(starts(&sim), 1);
}

/// T-9 waits for a file of T-1. T-1 died and waits for a place, and T-2 and
/// T-3 have both.
#[test]
fn the_pace_lets_pass_what_the_holder_waits_for() {
    let mut sim = at_use(quiet_5_h(), WEEK_AT_REST);
    sim.input(requiring(&["ci", "review"]));
    sim.input(add_task(1, Priority::P2));
    finishes(&mut sim, 1);
    let mut red = observation(&format!("{:040}", 1), Some(Conclusion::Failure));
    red.changed_files = Some(vec!["src/1.rs".into()]);
    sim.input(observed(red));
    let (job, _) = active_review(&sim, 7).unwrap();
    sim.start(at(job, 1));
    sim.input(death(at(job, 1), Cause::BudgetExceeded));
    unstick(&mut sim);
    let second = sim.current(1);
    sim.start(second);
    sim.input(add_task(2, Priority::P2));
    sim.input(add_task(3, Priority::P2));
    sim.input(death(second, Cause::Network));
    sim.input(used(quiet_5_h(), WEEK, T0));
    for n in [2, 3] {
        finishes(&mut sim, n);
    }
    let before = [2, 3].map(|n| review_held(&sim, n));

    sim.input(urgent(|row| row.footprint.files = vec!["src/1.rs".into()]));
    sim.wait(Span::mins(6));

    assert_eq!(before, [Some(BindingKind::Pace); 2]);
    assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::AreaCap);
    assert_eq!(held(&sim, 9).unwrap().kind(), BindingKind::Overlap);
    assert_eq!([2, 3].map(|n| review_held(&sim, n)), [None, None]);
}

// ---------- the wait ----------

#[test]
fn a_row_that_waits_for_hours_is_recorded_once_and_launches_at_the_named_end() {
    let reset = resets_in(FIVE_H);
    let five = (5_600, reset);
    let mut sim = at_use(five, quiet());
    let first = add(&mut sim, 1, Priority::P2);
    // 1601 steps of 4.5 s.
    let end = T0 + Span(7_204_500);
    let expected = |line| hold(FiveH, 5_600, line, Hold, Some(end));
    assert_eq!(first[0], row_held(1, pace(expected(4_000))));

    let meanwhile = goes_on(&mut sim, Span::hours(2), five, quiet());

    assert_eq!(meanwhile, []);
    assert_eq!(held(&sim, 1), Some(pace(expected(5_600))));
    assert_eq!(sim.state.next_due(), Some(end));
    sim.clock = before(end);
    assert_eq!(sim.tick(), []);
    sim.clock = end;
    let launched = sim.tick();
    assert_eq!(names(&launched)[..2], ["job.created", "attempt.created"]);
    sim.assert_replays();
}

/// Nothing is recorded for a sample that changes the numbers alone, and one
/// `queue.held` for each change of the mode.
#[test]
fn a_waiting_row_records_each_change_of_the_mode_and_no_sample() {
    let reset = resets_in(Span::hours(3));
    let mut sim = at_use((5_000, reset), quiet());
    for n in 1..=3 {
        add(&mut sim, n, Priority::P2);
    }
    let mut on = |share| holds_recorded(&sim.input(used((share, reset), quiet(), T0)));

    assert_eq!(on(5_100), 0);
    assert_eq!([on(5_600), on(5_700), on(7_000)], [1, 0, 0]);
    assert_eq!([on(5_500), on(5_000)], [1, 0]);
}

#[test]
fn a_clock_that_moves_back_lowers_no_line_and_forgets_no_start() {
    let mut sim = at_use((5_599, resets_in(Span::hours(3))), quiet());
    for n in 1..=3 {
        add(&mut sim, n, Priority::P2);
    }
    let there = held(&sim, 3);

    sim.clock = T0 + Span::hours(-2);

    assert_eq!(sim.tick(), []);
    assert_eq!(held(&sim, 3), there);
    assert_eq!(there.map(|b| b.kind()), Some(BindingKind::Pace));
}

#[test]
fn a_sample_that_goes_stale_holds_the_row_by_the_pool_and_not_by_the_pace() {
    let mut sim = at_use((5_600, resets_in(FIVE_H)), quiet());
    add(&mut sim, 1, Priority::P2);

    sim.wait(knobs::USAGE_FRESH);

    assert_eq!(
        held(&sim, 1).map(|binding| binding.kind()),
        Some(BindingKind::Usage)
    );
}

// ---------- the alerts ----------

#[test]
fn a_wait_with_its_end_ahead_is_not_idle_and_one_with_no_end_is() {
    let idle_after = |reset: Option<Timestamp>, span| {
        let five = (7_900, reset);
        let mut sim = at_use(five, quiet());
        add(&mut sim, 1, Priority::P2);
        goes_on(&mut sim, span, five, quiet());
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Pace);
        sim.assert_replays();
        kinds(&sim)
    };

    // 79.01 % is the line after 4 h 52 min.
    assert_eq!(idle_after(resets_in(FIVE_H), Span::mins(290)), []);
    assert_eq!(idle_after(None, Span::mins(119)), []);
    assert_eq!(idle_after(None, Span::hours(2)), [AlertKind::Idle]);
}

/// The end of the pace is one for the rows that it holds. It is none for a row
/// that waits for something else.
#[test]
fn the_pace_silences_idle_for_no_row_that_waits_for_something_else() {
    let five = (7_900, resets_in(FIVE_H));
    let beside = |sim: &mut Sim, change: fn(&mut TaskCreated)| {
        for n in 2..=4 {
            let mut row = row(n, Priority::P2);
            if n == 4 {
                change(&mut row);
            }
            sim.input(EventBody::TaskCreated(row));
        }
    };
    let after_2_h = |mut sim: Sim, change: fn(&mut TaskCreated)| {
        sim.input(used(five, quiet(), T0));
        beside(&mut sim, change);
        goes_on(&mut sim, Span::hours(2), five, quiet());
        assert_eq!(held(&sim, 2).unwrap().kind(), BindingKind::Pace);
        sim.assert_replays();
        (
            held(&sim, 4).unwrap().kind(),
            kinds(&sim).contains(&AlertKind::Idle),
        )
    };
    let is_idle = |change| after_2_h(at_use(five, quiet()), change);
    // T-1 waits on its red pull request, which changes `src/a.rs`.
    let beside_a_red_pr = |change| {
        let mut sim = red_pr(Priority::P2);
        let mut red = observation(HEAD, Some(Conclusion::Failure));
        red.changed_files = Some(vec!["src/a.rs".into()]);
        sim.input(observed(red));
        after_2_h(sim, change)
    };
    let decision = |row: &mut TaskCreated| row.needs = vec!["D-1".into()];
    let host = |row: &mut TaskCreated| {
        row.priority = Priority::P0;
        row.required_tags = ["gpu".to_owned()].into();
    };
    let overlap = |row: &mut TaskCreated| {
        row.priority = Priority::P0;
        row.footprint.files = vec!["src/a.rs".into()];
    };
    let red_dep = |row: &mut TaskCreated| row.deps = vec![Edge::done(TaskId(1))];

    assert_eq!(is_idle(|_| {}), (BindingKind::Pace, false));
    assert_eq!(is_idle(decision), (BindingKind::Needs, true));
    assert_eq!(is_idle(host), (BindingKind::Runtime, true));
    assert_eq!(beside_a_red_pr(|_| {}), (BindingKind::Pace, true));
    assert_eq!(beside_a_red_pr(overlap), (BindingKind::Overlap, true));
    assert_eq!(beside_a_red_pr(red_dep), (BindingKind::Deps, true));
}

/// The week binds after the 5 h window, and the row that waits for a host has
/// waited all the time.
#[test]
fn another_window_of_the_pace_does_not_start_the_2_h_again() {
    let mut sim = at_use((5_600, resets_in(FIVE_H)), quiet());
    let mut gpu = row(3, Priority::P0);
    gpu.required_tags = ["gpu".to_owned()].into();
    for n in 1..=2 {
        add(&mut sim, n, Priority::P2);
    }
    sim.input(EventBody::TaskCreated(gpu));
    let five = (5_600, resets_in(FIVE_H));
    goes_on(&mut sim, Span::mins(110), five, quiet());
    let (low, week) = ((1_000, resets_in(FIVE_H)), (3_000, resets_in(SEVEN_D)));

    goes_on(&mut sim, Span::mins(10) + Span(-ONE_MS.0), low, week);
    let early = kinds(&sim).contains(&AlertKind::Idle);
    goes_on(&mut sim, ONE_MS, low, week);

    let Some(Binding::Pace { hold, .. }) = &sim.state.fill.binding else {
        panic!("{:?}", sim.state.fill);
    };
    assert_eq!(hold.window, SevenD);
    assert_eq!(
        (early, kinds(&sim).contains(&AlertKind::Idle)),
        (false, true)
    );
}

/// T-3 waits for T-2, and T-2 for T-1. T-4 waits for the pace alone.
#[test]
fn a_row_behind_other_tasks_has_the_end_of_the_first_wait() {
    let five = (7_900, resets_in(FIVE_H));
    let is_idle = |change: fn(&mut TaskCreated), then: fn(&mut Sim)| {
        let mut sim = at_use(five, quiet());
        let mut first = row(1, Priority::P2);
        change(&mut first);
        sim.input(EventBody::TaskCreated(first));
        for n in 2..=3 {
            let mut behind = row(n, Priority::P2);
            behind.deps = vec![Edge::done(TaskId(n - 1))];
            sim.input(EventBody::TaskCreated(behind));
        }
        add(&mut sim, 4, Priority::P2);
        then(&mut sim);
        goes_on(&mut sim, Span::hours(2), five, quiet());
        assert_eq!(held(&sim, 3).unwrap().kind(), BindingKind::Deps);
        kinds(&sim).contains(&AlertKind::Idle)
    };
    let decision = |row: &mut TaskCreated| row.needs = vec!["D-1".into()];
    let dropped = |sim: &mut Sim| {
        sim.input(EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "nobody needs it".into(),
        }));
    };

    assert!(!is_idle(|_| {}, |_| {}));
    assert!(is_idle(decision, |_| {}));
    assert!(is_idle(|_| {}, dropped));
}

/// The hold is on the review and not on the row, which is in no queue.
#[test]
fn a_row_whose_review_the_pace_holds_has_an_end_and_so_has_one_behind_it() {
    let after_3_h = |change: fn(&mut Sim)| {
        let mut sim = finished(1);
        change(&mut sim);
        for _ in 0..18 {
            let now = sim.clock;
            sim.input(used((1_000, Some(now + FIVE_H)), WEEK, now));
            sim.wait(Span::mins(10));
        }
        assert_eq!(review_held(&sim, 1), Some(BindingKind::Pace));
        kinds(&sim).contains(&AlertKind::Idle)
    };
    let behind = |sim: &mut Sim| {
        let mut row = row(2, Priority::P2);
        row.deps = vec![Edge::done(TaskId(1))];
        sim.input(EventBody::TaskCreated(row));
    };
    let decision = |sim: &mut Sim| {
        let mut row = row(2, Priority::P2);
        row.needs = vec!["D-1".into()];
        sim.input(EventBody::TaskCreated(row));
    };

    assert!(!after_3_h(|_| {}));
    assert!(!after_3_h(behind));
    assert!(after_3_h(decision));
}

/// An `unstick` is no candidate, so the reason is a shortage.
#[test]
fn an_unstick_that_the_pace_holds_silences_idle_for_itself_alone() {
    let five = (7_900, resets_in(FIVE_H));
    let is_idle = |has_decision: bool| {
        let mut sim = red_pr(Priority::P2);
        sim.input(used(five, quiet(), T0));
        unstick(&mut sim);
        if has_decision {
            let mut waits = row(2, Priority::P2);
            waits.needs = vec!["D-1".into()];
            sim.input(EventBody::TaskCreated(waits));
        }
        goes_on(&mut sim, Span::hours(2), five, quiet());
        assert_eq!(sim.state.fill.binding, None);
        kinds(&sim).contains(&AlertKind::Idle)
    };

    assert_eq!([false, true].map(is_idle), [false, true]);
}

/// The time up to the end was expected. What holds the row after it has 2 h of
/// its own.
#[test]
fn the_2_h_of_idle_start_again_when_the_pace_ends() {
    let after = |reset| {
        let five = (6_000, reset);
        let mut sim = at_use(five, quiet());
        sim.input(EventBody::TaskCreated(TaskCreated {
            required_tags: ["gpu".to_owned()].into(),
            ..row(1, Priority::P2)
        }));
        goes_on(&mut sim, Span::mins(110), five, quiet());
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Pace);
        let since = sim.clock;
        let low = (1_000, reset);
        sim.input(used(low, quiet(), since));
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Runtime);
        goes_on(&mut sim, Span::mins(119), low, quiet());
        let early = kinds(&sim).contains(&AlertKind::Idle);
        goes_on(&mut sim, Span::mins(1), low, quiet());
        (early, kinds(&sim).contains(&AlertKind::Idle))
    };

    assert_eq!(after(resets_in(FIVE_H)), (false, true));
    // With no end ahead the wait was no expected one, and its time counts.
    assert_eq!(after(None), (true, true));
}

/// The end changes 30 min after the start, and the pace ends 80 min later.
#[test]
fn an_end_that_becomes_known_or_unknown_counts_for_the_2_h_of_idle() {
    let after = |first, then, runtime| {
        let mut sim = at_use((6_000, first), quiet());
        let mut gpu = row(1, Priority::P2);
        gpu.required_tags = ["gpu".to_owned()].into();
        sim.input(EventBody::TaskCreated(gpu));
        goes_on(&mut sim, Span::mins(30), (6_000, first), quiet());
        goes_on(&mut sim, Span::mins(80), (6_000, then), quiet());
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Pace);
        goes_on(&mut sim, runtime, (1_000, then), quiet());
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Runtime);
        sim.assert_replays();
        kinds(&sim).contains(&AlertKind::Idle)
    };
    let reset = resets_in(FIVE_H);

    // The 2 h start with the end of the pace.
    assert!(!after(None, reset, Span::mins(119)));
    assert!(after(None, reset, Span::mins(120)));
    // They start when the end is no longer known.
    assert!(!after(reset, None, Span::mins(39)));
    assert!(after(reset, None, Span::mins(40)));
}

/// The core is down from 10 min after `T0` until long after the end of the
/// pace. No sample is fresh then.
#[test]
fn a_pace_that_ended_while_the_core_was_down_leaves_2_h_from_the_boot() {
    let boots = |reset| {
        let five = (6_000, reset);
        let mut sim = at_use(five, quiet());
        let mut gpu = row(1, Priority::P2);
        gpu.required_tags = ["gpu".to_owned()].into();
        sim.input(EventBody::TaskCreated(gpu));
        goes_on(&mut sim, Span::mins(10), five, quiet());
        assert_eq!(held(&sim, 1).unwrap().kind(), BindingKind::Pace);
        sim.clock = sim.clock + Span::hours(8);
        restart(&mut sim, &[]);
        let is_idle = |sim: &Sim| kinds(sim).contains(&AlertKind::Idle);
        let at_the_boot = is_idle(&sim);
        sim.wait(Span::mins(119));
        let before = is_idle(&sim);
        sim.wait(Span::mins(1));
        sim.assert_replays();
        [at_the_boot, before, is_idle(&sim)]
    };

    assert_eq!(boots(resets_in(FIVE_H)), [false, false, true]);
    assert_eq!(boots(None), [true, true, true]);
}

/// F4-J61: in slow mode smaller rows still take the room, and at the line
/// nothing does.
#[test]
fn the_wait_for_room_goes_on_in_slow_mode_and_ends_at_the_line() {
    let since = |share| {
        let reset = resets_in(Span::hours(3));
        let mut sim = at_use((5_000, reset), quiet());
        let mut small = registration("h1", 6, &[]);
        small.runtimes = vec![runtime(true, 10)];
        sim.input(EventBody::HostRegistered(small));
        add(&mut sim, 1, Priority::P2);
        add(&mut sim, 2, Priority::P2);
        assert_eq!(held(&sim, 2).unwrap().kind(), BindingKind::Reservation);
        let at = sim.current(1);
        sim.start(at);
        // The relaunch of T-1 is the second start.
        sim.input(death(at, Cause::InvalidResult));
        sim.input(used((share, reset), quiet(), T0));
        let hold = sim.state.tasks[&TaskId(2)].held.clone().unwrap();
        assert_eq!(hold.binding.kind(), BindingKind::Pace);
        hold.no_room_since
    };

    assert_eq!(since(5_000), Some(T0));
    assert_eq!(since(5_600), None);
}

#[test]
fn a_pass_that_only_the_pace_holds_is_stopped_by_a_limit() {
    let mut sim = at_use((5_600, resets_in(Span::hours(3))), quiet());

    let decisions = add(&mut sim, 1, Priority::P2);

    assert_eq!(
        serde_json::to_value(&decisions[1]).unwrap()["payload"],
        json!({
            "idle_reason": "limit",
            "binding": {
                "kind": "pace", "pool": POOL, "window": "five-h", "used": 5600, "line": 5600,
                "mode": "hold", "until": T0.0 + 4_500
            },
            "held": {"pace": 1},
            "waiting": {},
            "live_attempts": 0
        })
    );
}
