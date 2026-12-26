//! Flow 4 §4, the column "P0 fixer" of the gates: what holds a repair, which is
//! a fix row or the review of a head that one pushed, and what does not. The
//! core starts no round for the pull requests here, so that a test says when a
//! row comes, and what it needs.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::binding::{Binding, BindingKind, UsageHold, Waiter};
use fc_domain::decision::{DecisionState, Person, Whose};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::{Band, Board, Candidate, SortKey};
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const HOUR: Span = Span::hours(1);
const FILE: &str = "src/a.rs";

fn area(area: &str) -> StopScope {
    StopScope::Area(area.into())
}

fn fixer_class() -> TaskClass {
    TaskClass {
        kind: JobKind::Fixer,
        ..worker_class()
    }
}

fn host_tag(tag: &str) -> StopScope {
    StopScope::HostTag(tag.into())
}

/// Sets a STOP that ends 9 h after `T0`.
fn stop(sim: &mut Sim, scope: StopScope) {
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
}

fn stopped(scope: StopScope) -> Binding {
    let until = T0 + Span::hours(9);
    Binding::Stop { scope, until }
}

/// The 5 h window is used to `pct`, and resets at `resets_at`.
fn use_pool(sim: &mut Sim, pct: u32, resets_at: impl Into<Option<Timestamp>>) {
    let mut body = sample(pct, 10, sim.clock);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.five_h.resets_at = resets_at.into();
    }
    sim.input(body);
}

/// `host` with `cores`, `slots` and these tags.
fn host(sim: &mut Sim, id: &str, cores: u32, slots: u32, tags: &[&str]) {
    if !sim.state.hosts.contains_key(&HostId::from(id)) {
        sim.input(enrol_host(id));
    }
    let mut host = registration(id, cores, &[]);
    host.tags = tags.iter().map(ToString::to_string).collect();
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host));
}

/// GitHub shows pull request `number`, which changes `FILE`.
fn show(sim: &mut Sim, number: u64, sha: &str, ci: Conclusion) -> Vec<EventBody> {
    let mut shown = seen(number, sha);
    shown.observed_at = sim.clock;
    shown.checks[0].conclusion = Some(ci);
    shown.changed_files = Some(vec![FILE.into()]);
    sim.input(observed(shown))
}

/// The core then makes the row that repairs it.
fn in_conflict(sim: &mut Sim, number: u64, sha: &str) {
    let mut shown = seen(number, sha);
    shown.observed_at = sim.clock;
    shown.mergeable = Mergeable::Conflicting;
    shown.changed_files = Some(vec![FILE.into()]);
    sim.input(observed(shown));
}

/// T-1 and T-2 of the area `core` are at their pull requests 7 and 8, whose `ci`
/// was stopped (F6-J172), and which change `FILE`. Every tier runs on `pool`, and `h1` has room for all.
fn two_red_prs(pool: Option<&str>) -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(pool));
    sim.input(requiring(&["ci", "review"]));
    host(&mut sim, "h1", 64, 9, &["linux"]);
    if pool.is_some() {
        use_pool(&mut sim, 10, T0 + Span::hours(5));
    }
    for (n, number) in [(1, 7), (2, 8)] {
        open_pr(&mut sim, n, number, HEAD);
        show(&mut sim, number, HEAD, Conclusion::Cancelled);
    }
    sim
}

/// T-`n`, which repairs the pull request of T-1 or T-2, in the area and with the
/// file of that row.
fn fix_row(n: u64, owner: u64) -> TaskCreated {
    let mut row = common::fix_row(n);
    row.footprint.files = vec![FILE.into()];
    let fix = row.fix_of.as_mut().unwrap();
    (fix.task_id, fix.pr) = (TaskId(owner), owner + 6);
    row
}

/// A row in an area of its own that names no file.
fn plain(n: u64, priority: Priority) -> TaskCreated {
    let mut row = task(n, priority);
    row.footprint.area = format!("a{n}");
    row
}

fn add(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    if row.fix_of.is_some() {
        add_repair(sim, row)
    } else {
        sim.input(EventBody::TaskCreated(row))
    }
}

fn of_row(n: u64) -> Waiter {
    Waiter::Task { task_id: TaskId(n) }
}

/// What holds the row or the job now, as `core status` and `core queue` say it.
fn held(sim: &Sim, waiter: Waiter) -> Option<Binding> {
    let board = Board::of(&sim.state);
    let found = board.held().find(|held| held.waiter() == waiter);
    found.map(|held| held.binding)
}

fn queue(sim: &Sim) -> Vec<Waiter> {
    let queue = Board::of(&sim.state).queue();
    queue.iter().map(Candidate::waiter).collect()
}

fn is_running(sim: &Sim, n: u64) -> bool {
    let row = &sim.state.tasks[&TaskId(n)];
    let run = sim.state.current_attempt(row);
    let is_live = run.is_some_and(|(_, attempt)| attempt.state.is_live());
    assert_eq!(held(sim, of_row(n)).is_none(), is_live, "T-{n}");
    is_live
}

fn host_of(sim: &Sim, n: u64) -> &str {
    &sim.state.attempt(sim.current(n)).unwrap().host_id.0
}

fn has_alert(sim: &Sim, kind: AlertKind) -> bool {
    sim.state.alerts.iter().any(|alert| alert.kind == kind)
}

fn unstick(sim: &mut Sim, n: u64) {
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "again".into(),
        surgery_id: None,
    }));
}

/// The run of fix row `n` ends. It pushed `HEAD2` to the pull request of
/// `owner`, and GitHub shows that head with a green check.
fn pushes(sim: &mut Sim, n: u64, owner: u64) {
    let at = sim.current(n);
    sim.start(at);
    push_from(sim, at, owner, HEAD2);
}

fn push_from(sim: &mut Sim, at: AttemptRef, owner: u64, sha: &str) {
    let decisions = sim.input(fixer_pushed(at, &format!("task/T-{owner}"), sha));
    assert!(decisions.contains(&head_attested(owner + 6, sha, at)));
    show(sim, owner + 6, sha, Conclusion::Success);
}

/// The review of the head that pull request `number` has now.
fn review(sim: &Sim, number: u64) -> Waiter {
    let (job, _) = active_review(sim, number).unwrap();
    Waiter::Job { job_id: JobId(job) }
}

fn is_reviewed(sim: &Sim, number: u64) -> bool {
    let Waiter::Job { job_id } = review(sim, number) else {
        unreachable!()
    };
    let runs = !sim.state.jobs[&job_id].attempts.is_empty();
    assert_eq!(held(sim, review(sim, number)).is_none(), runs);
    runs
}

// ---------- a STOP ----------

#[test]
fn no_scoped_stop_on_launches_holds_a_fix_row_and_each_holds_a_plain_p0_row() {
    let class = StopScope::TaskClass(worker_class());
    for scope in [area("core"), class, host_tag("linux")] {
        let mut sim = two_red_prs(None);
        stop(&mut sim, scope.clone());
        stop(&mut sim, StopScope::TaskClass(fixer_class()));
        let mut other = task(3, Priority::P0);
        other.footprint.files = vec![];

        add(&mut sim, other);
        add(&mut sim, fix_row(4, 1));

        assert_eq!(held(&sim, of_row(3)), Some(stopped(scope.clone())));
        assert!(is_running(&sim, 4), "{scope}");
        sim.assert_replays();
    }
}

/// "The hard stop not holding them is a bit troublesome, a hard stop is hard for
/// a reason" (the user, F4-J86).
#[test]
fn a_hard_stop_holds_a_fix_row_and_a_plain_p0_row_until_it_ends() {
    let mut sim = two_red_prs(None);
    stop(&mut sim, StopScope::Hard);
    add(&mut sim, plain(3, Priority::P0));
    add(&mut sim, fix_row(4, 1));
    let under_it = [3, 4].map(|n| held(&sim, of_row(n)));

    clear_hard(&mut sim);

    let by_the_stop = Some(stopped(StopScope::Hard));
    assert_eq!(under_it, [by_the_stop.clone(), by_the_stop]);
    assert_eq!([3, 4].map(|n| is_running(&sim, n)), [true, true]);
    sim.assert_replays();
}

/// A run that lives goes on until it ends, and none follows it.
#[test]
fn a_hard_stop_lets_no_run_follow_one_that_hands_over_or_dies() {
    let hands_over = |payload: Value| move |at| result(at, payload.clone(), None);
    let checkpoint = json!({"outcome": "checkpoint"});
    let fixer = hands_over(fixer_payload(&checkpoint));
    let worker = hands_over(worker_payload(&checkpoint));
    let dies = |cause| move |at| death(at, cause);
    let ends: [(u64, &dyn Fn(AttemptRef) -> EventBody); 6] = [
        (3, &worker),
        (3, &dies(Cause::Network)),
        (3, &dies(Cause::InvalidResult)),
        (4, &fixer),
        (4, &dies(Cause::Network)),
        (4, &dies(Cause::InvalidResult)),
    ];
    for (n, end) in ends {
        let mut sim = two_red_prs(None);
        add(&mut sim, plain(3, Priority::P1));
        add(&mut sim, fix_row(4, 1));
        let at = sim.current(n);
        sim.start(at);
        stop(&mut sim, StopScope::Hard);
        assert!(is_running(&sim, n));

        sim.input(end(at));
        sim.wait(HOUR);
        let under_it = held(&sim, of_row(n));
        clear_hard(&mut sim);

        assert_eq!(under_it, Some(stopped(StopScope::Hard)), "T-{n}");
        assert!(is_running(&sim, n), "T-{n}");
    }
}

fn clear_hard(sim: &mut Sim) {
    let scope = StopScope::Hard;
    sim.input(EventBody::StopCleared(StopCleared { scope }));
}

#[test]
fn a_person_stops_a_repair_under_a_hard_stop_by_closing_its_pull_request() {
    let mut sim = two_red_prs(None);
    let mut waits = fix_row(4, 2);
    waits.required_tags = ["gpu".to_owned()].into();
    add(&mut sim, fix_row(3, 1));
    add(&mut sim, waits);
    let at = sim.current(3);
    sim.start(at);
    stop(&mut sim, StopScope::Hard);

    let mut on_close = Vec::new();
    for number in [7, 8] {
        let mut shown = seen(number, HEAD);
        shown.state = PrState::Closed;
        shown.observed_at = sim.clock;
        on_close.extend(sim.input(observed(shown)));
    }
    sim.input(death(at, Cause::Cancelled));

    let kill = EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    });
    assert!(on_close.contains(&kill));
    let reason = DropReason::PrClosed;
    let dropped = TaskState::Dropped { reason };
    assert_eq!(
        [3, 4].map(|n| sim.task_state(n)),
        [&dropped; 2].map(Clone::clone)
    );
    // The rows of the pull requests are work like any other.
    let of_the_stop = Some(stopped(StopScope::Hard));
    assert_eq!(
        [1, 2].map(|n| held(&sim, of_row(n))),
        [&of_the_stop; 2].map(Clone::clone)
    );
}

#[test]
fn the_stop_of_the_pool_holds_a_fix_row_that_a_stop_on_its_tag_lets_pass() {
    let mut sim = two_red_prs(Some(POOL));
    let reset_at = T0 + Span::hours(5);
    use_pool(&mut sim, 95, reset_at);
    stop(&mut sim, host_tag("linux"));
    add(&mut sim, plain(3, Priority::P1));
    let on_row = add(&mut sim, fix_row(4, 1));

    let by_the_pool = usage(UsageHold::Stop {
        reset_at: Some(reset_at),
    });
    assert!(on_row.contains(&row_held(4, by_the_pool.clone())));
    // One row for each reason: the earlier gate is the one that is cited.
    assert_eq!(sim.state.fill.binding, Some(stopped(host_tag("linux"))));
    let view = sim.state.queue_view();
    let shown = view.queue.iter().map(|waits| {
        let band = waits.held.place.map(SortKey::band);
        (waits.number, waits.held.waiter(), band)
    });
    let in_order = [(4, Band::P0), (3, Band::Rest)];
    let in_order = in_order.iter().zip(1..);
    let expected = in_order.map(|((n, band), number)| (Some(number), of_row(*n), Some(*band)));
    assert_eq!(Vec::from_iter(shown), Vec::from_iter(expected));

    // With nothing else that waits, the pool is what stops the pass.
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(3),
        reason: "nobody needs it".into(),
    }));
    assert_eq!(sim.state.fill.binding, Some(by_the_pool));

    sim.wait(Span::hours(5));
    use_pool(&mut sim, 5, T0 + Span::hours(10));
    assert!(is_running(&sim, 4));
}

#[test]
fn a_fix_row_waits_for_a_fresh_sample_like_any_row() {
    let mut sim = two_red_prs(Some(POOL));
    sim.wait(HOUR);

    add(&mut sim, fix_row(3, 1));

    assert_eq!(held(&sim, of_row(3)), Some(usage(UsageHold::Stale)));
}

/// J96: the job runs, and the pull request waits.
#[test]
fn a_landing_stop_lets_the_repair_and_its_review_run_and_holds_the_arm_until_its_end() {
    let mut sim = two_red_prs(None);
    stop(&mut sim, StopScope::Landing);
    add(&mut sim, fix_row(3, 1));
    pushes(&mut sim, 3, 1);
    let under_the_stop = pass(&mut sim, head(7, HEAD2));

    let cleared = EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    });
    let after_it = sim.input(cleared);

    let arms = |decisions: &[EventBody]| {
        let names = names(decisions);
        names.contains(&"lander.arm_requested")
    };
    assert!(!arms(&under_the_stop));
    assert!(arms(&after_it));
}

// ---------- a STOP on the tag of a host ----------

#[test]
fn a_fix_row_takes_a_stopped_host_only_when_no_other_one_takes_it() {
    let mut sim = two_red_prs(None);
    host(&mut sim, "h1", 6, 9, &["linux"]);
    host(&mut sim, "h2", 64, 9, &["linux", "gpu"]);
    stop(&mut sim, host_tag("gpu"));

    add(&mut sim, fix_row(3, 1));
    add(&mut sim, plain(4, Priority::P0));
    add(&mut sim, fix_row(5, 2));

    assert_eq!([host_of(&sim, 3), host_of(&sim, 5)], ["h1", "h2"]);
    assert_eq!(held(&sim, of_row(4)), Some(stopped(host_tag("gpu"))));
}

/// The end of the STOP would start neither.
#[test]
fn a_fix_row_that_no_host_takes_waits_for_room_or_a_slot_and_names_no_stop() {
    for (cores, slots, binding) in [(2, 9, no_room()), (64, 0, no_slot(&["linux"]))] {
        let mut sim = two_red_prs(None);
        host(&mut sim, "h1", cores, slots, &["linux"]);
        stop(&mut sim, host_tag("linux"));

        add(&mut sim, fix_row(3, 1));

        assert_eq!(held(&sim, of_row(3)), Some(binding));
    }
}

// ---------- the pace ----------

#[test]
fn a_fix_row_uses_the_reserve_up_to_the_stop_and_takes_no_start_of_slow_mode() {
    let mut sim = two_red_prs(Some(POOL));
    use_pool(&mut sim, 89, T0 + Span::hours(5));
    add(&mut sim, plain(3, Priority::P1));
    let on_row = add(&mut sim, fix_row(4, 1));
    let kind = |sim: &Sim, n| held(sim, of_row(n)).map(|binding| binding.kind());
    let on_the_plain_row = kind(&sim, 3);
    use_pool(&mut sim, 90, T0 + Span::hours(5));
    add(&mut sim, fix_row(5, 2));

    assert_eq!(on_the_plain_row, Some(BindingKind::Pace));
    assert!(is_running(&sim, 4));
    assert_eq!(kind(&sim, 5), Some(BindingKind::Usage));
    let mut paced = Vec::new();
    for event in &on_row {
        if let EventBody::AttemptCreated(launch) = event {
            paced.push(launch.paced);
        }
    }
    assert_eq!(paced, [false]);
}

/// The exemptions belong to `fix_of` (F4-J7), and the place to the priority.
#[test]
fn a_fix_row_that_a_person_lowered_goes_later_and_keeps_its_exemptions() {
    let mut sim = two_red_prs(Some(POOL));
    host(&mut sim, "h1", 64, 0, &["linux"]);
    use_pool(&mut sim, 85, T0 + Span::hours(5));
    stop(&mut sim, area("core"));
    add(&mut sim, fix_row(3, 1));
    add(&mut sim, plain(4, Priority::P1));
    sim.input(EventBody::TaskPriorityChanged(TaskPriorityChanged {
        task_id: TaskId(3),
        from: Priority::P0,
        to: Priority::P2,
    }));

    assert_eq!(queue(&sim), [of_row(4), of_row(3)]);
    let view = sim.state.queue_view();
    let bands = view.queue.iter().filter_map(|waits| waits.held.place);
    assert_eq!(Vec::from_iter(bands.map(SortKey::band)), [Band::Rest; 2]);

    host(&mut sim, "h1", 64, 9, &["linux"]);
    assert!(is_running(&sim, 3));
    assert!(!is_running(&sim, 4));
}

// ---------- files and areas ----------

/// T-1 and T-2 fill the area `core`, and hold `FILE`.
#[test]
fn fix_rows_of_two_owners_with_one_file_run_at_once_in_a_full_area() {
    let mut sim = two_red_prs(None);
    add(&mut sim, fix_row(3, 1));
    add(&mut sim, fix_row(4, 2));
    let mut same_area = task(5, Priority::P0);
    same_area.footprint.files = vec![];
    add(&mut sim, same_area);
    let mut same_file = plain(6, Priority::P0);
    same_file.footprint.files = vec![FILE.into()];
    add(&mut sim, same_file);

    assert!(is_running(&sim, 3) && is_running(&sim, 4));
    assert_eq!(
        held(&sim, of_row(5)),
        Some(Binding::AreaCap {
            area: "core".into(),
            running: [1, 2].map(TaskId).into(),
        })
    );
    assert_eq!(
        held(&sim, of_row(6)),
        Some(Binding::Overlap {
            file: FILE.into(),
            task_id: TaskId(1),
            files_unknown: false,
        })
    );
}

#[test]
fn a_pull_request_with_unknown_files_raises_no_alert_for_a_fix_row_that_waits() {
    let mut sim = two_red_prs(None);
    let mut shown = seen(8, HEAD);
    shown.changed_files = None;
    sim.input(observed(shown));
    let mut waits = fix_row(3, 1);
    waits.required_tags = ["gpu".to_owned()].into();
    add(&mut sim, waits);
    sim.wait(HOUR);
    assert!(held(&sim, of_row(3)).is_some());
    let for_the_fix_row = has_alert(&sim, AlertKind::PrFilesUnknown);

    let mut row = plain(4, Priority::P2);
    row.footprint.files = vec![FILE.into()];
    add(&mut sim, row);

    assert!(!for_the_fix_row);
    assert!(has_alert(&sim, AlertKind::PrFilesUnknown));
}

// ---------- the room of the host, and the order ----------

/// Backfill holds for a repair in both ways (F4-Q4 A).
#[test]
fn a_fix_row_waits_for_its_room_and_passes_a_large_p0_row_that_waits_for_more() {
    let mut sim = two_red_prs(None);
    let peak = Size {
        cores_milli: 12_000,
        ..WORKER_SIZE
    };
    let of_a_large_row = |class| state::ClassStats {
        class: TaskClass {
            area: "large".into(),
            ..class
        },
        peaks: vec![peak; 5],
        runs: vec![],
    };
    let stats = [worker_class(), fixer_class()].map(of_a_large_row);
    sim.state.class_stats.extend(stats);
    host(&mut sim, "h1", 16, 9, &["linux"]);
    add(&mut sim, plain(3, Priority::P2));
    add(&mut sim, plain(4, Priority::P2));
    let mut large = plain(5, Priority::P0);
    large.footprint.area = "large".into();
    add(&mut sim, large);

    add(&mut sim, fix_row(6, 1));
    let mut large_fix = fix_row(7, 2);
    large_fix.footprint.area = "large".into();
    add(&mut sim, large_fix);
    let for_room = Some(Binding::Reservation {
        size: peak,
        tags: ["linux".to_owned()].into(),
    });
    let on_a_full_host = [5, 7].map(|n| held(&sim, of_row(n)));
    let small_one_runs = is_running(&sim, 6);
    // Once there is room for one of them, the older one takes it.
    host(&mut sim, "h1", 24, 9, &["linux"]);

    assert_eq!(on_a_full_host, [for_room.clone(), for_room.clone()]);
    assert!(small_one_runs);
    assert!(is_running(&sim, 5));
    assert_eq!(held(&sim, of_row(7)), for_room);
}

#[test]
fn fix_rows_and_other_p0_rows_go_by_age() {
    let mut sim = two_red_prs(None);
    host(&mut sim, "h1", 64, 0, &["linux"]);
    add(&mut sim, plain(3, Priority::P1));
    add(&mut sim, plain(4, Priority::P0));
    add(&mut sim, fix_row(5, 1));
    add(&mut sim, plain(6, Priority::P0));
    add(&mut sim, fix_row(7, 2));

    assert_eq!(queue(&sim), [4, 5, 6, 7, 3].map(of_row));
}

// ---------- the review of the head that a fix row pushed ----------

/// T-3 repaired pull request 7. No host has a slot, so its review waits, and so
/// does that of pull request 8, whose head T-2 pushed.
fn two_reviews(pool: Option<&str>) -> Sim {
    let mut sim = two_red_prs(pool);
    add(&mut sim, fix_row(3, 1));
    host(&mut sim, "h1", 64, 0, &["linux"]);
    show(&mut sim, 8, HEAD, Conclusion::Success);
    pushes(&mut sim, 3, 1);
    sim
}

#[test]
fn a_hard_stop_holds_the_review_of_a_repaired_head_like_any_other_one() {
    let mut sim = two_reviews(None);
    stop(&mut sim, StopScope::Hard);

    host(&mut sim, "h1", 64, 9, &["linux"]);
    let under_it = [7, 8].map(|number| held(&sim, review(&sim, number)));
    clear_hard(&mut sim);

    let by_the_stop = Some(stopped(StopScope::Hard));
    assert_eq!(under_it, [by_the_stop.clone(), by_the_stop]);
    assert_eq!([7, 8].map(|number| is_reviewed(&sim, number)), [true, true]);
}

#[test]
fn the_review_of_a_repaired_head_has_the_place_of_the_fix_row_and_no_pace() {
    let mut sim = two_reviews(Some(POOL));
    add(&mut sim, plain(4, Priority::P0));
    add(&mut sim, plain(5, Priority::P1));

    let [repaired, other] = [7, 8].map(|number| review(&sim, number));
    assert_eq!(queue(&sim), [repaired, of_row(4), of_row(5), other]);

    use_pool(&mut sim, 85, T0 + Span::hours(5));
    host(&mut sim, "h1", 64, 9, &["linux"]);
    assert!(is_reviewed(&sim, 7));
    assert!(!is_reviewed(&sim, 8));
}

#[test]
fn the_review_of_a_repaired_head_waits_for_the_pool_and_takes_a_stopped_host() {
    let mut sim = two_reviews(Some(POOL));
    let reset_at = T0 + Span::hours(5);
    use_pool(&mut sim, 95, reset_at);
    stop(&mut sim, host_tag("linux"));
    host(&mut sim, "h1", 64, 9, &["linux"]);
    let hold = UsageHold::Stop {
        reset_at: Some(reset_at),
    };
    assert_eq!(held(&sim, review(&sim, 7)), Some(usage(hold)));

    use_pool(&mut sim, 10, reset_at);

    assert!(is_reviewed(&sim, 7));
    assert_eq!(
        held(&sim, review(&sim, 8)),
        Some(stopped(host_tag("linux")))
    );
}

/// The head came from it all the same (F4-J81).
#[test]
fn the_review_keeps_the_exemptions_when_the_fix_row_has_ended() {
    let mut sim = two_reviews(None);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(3),
        reason: "nobody needs it".into(),
    }));
    assert!(sim.task_state(3).is_terminal());
    stop(&mut sim, host_tag("linux"));

    host(&mut sim, "h1", 64, 9, &["linux"]);

    assert!(is_reviewed(&sim, 7));
}

/// The host of a later fix row and of both reviews is lost with their runs, so
/// no head is armed. The review of the head that T-3 attested is a repair as
/// before.
#[test]
fn the_review_of_a_repaired_head_keeps_the_exemptions_after_a_later_lost_run() {
    let mut sim = two_reviews(None);
    host(&mut sim, "h2", 64, 9, &["gpu"]);
    let mut later = fix_row(5, 1);
    later.required_tags = ["gpu".to_owned()].into();
    let fix = later.fix_of.as_mut().unwrap();
    fix.head_sha = HEAD2.into();
    show(&mut sim, 7, HEAD2, Conclusion::Cancelled);
    add(&mut sim, later);
    let at = sim.current(5);
    sim.start(at);
    stop(&mut sim, host_tag("linux"));
    while sim.state.attempt(at).unwrap().state.is_live() {
        sim.clock = sim.clock + Span::mins(1);
        sim.input(heartbeat("h1"));
    }
    show(&mut sim, 7, HEAD2, Conclusion::Success);
    sim.wait(HOUR);

    let Waiter::Job { job_id } = review(&sim, 7) else {
        unreachable!()
    };
    let last = sim.state.jobs[&job_id].attempts.last();
    assert!(last.is_some_and(|run| run.state.is_live() && run.host_id == "h1".into()));
    assert_eq!(
        held(&sim, review(&sim, 8)),
        Some(stopped(host_tag("linux")))
    );
}

/// T-3 pushed and GitHub does not show it yet: the review of the old head is
/// still that of T-1.
#[test]
fn the_review_of_another_head_than_the_attested_one_is_no_repair() {
    let mut sim = two_red_prs(None);
    host(&mut sim, "h1", 64, 0, &["linux"]);
    show(&mut sim, 7, HEAD, Conclusion::Success);
    let old = review(&sim, 7);
    stop(&mut sim, host_tag("linux"));
    in_conflict(&mut sim, 7, HEAD);
    host(&mut sim, "h1", 64, 1, &["linux"]);
    let at = sim.current(3);
    sim.start(at);
    sim.input(fixer_pushed(at, "task/T-1", HEAD2));

    assert_eq!(held(&sim, old), Some(stopped(host_tag("linux"))));
}

// ---------- `core task unstick` ----------

/// T-3 repairs pull request 7 and is blocked at its relaunch cap.
fn blocked_fix_row(pool: Option<&str>) -> Sim {
    let mut sim = two_red_prs(pool);
    add(&mut sim, fix_row(3, 1));
    for _ in 0..3 {
        let at = sim.current(3);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    assert!(matches!(sim.task_state(3), TaskState::Blocked { .. }));
    sim
}

#[test]
fn a_hard_stop_holds_the_unstick_of_a_fix_row_and_of_its_owner() {
    for n in [1, 3] {
        let mut sim = blocked_fix_row(None);
        stop(&mut sim, StopScope::Hard);
        unstick(&mut sim, n);
        let under_it = held(&sim, of_row(n));
        clear_hard(&mut sim);

        assert_eq!(under_it, Some(stopped(StopScope::Hard)), "T-{n}");
        assert!(is_running(&sim, n), "T-{n}");
    }
}

#[test]
fn the_unstick_of_a_fix_row_passes_a_scoped_stop_and_the_pace_and_waits_for_the_pool() {
    let mut sim = blocked_fix_row(Some(POOL));
    stop(&mut sim, area("core"));
    let reset_at = T0 + Span::hours(5);
    use_pool(&mut sim, 95, reset_at);
    unstick(&mut sim, 3);
    let hold = UsageHold::Stop {
        reset_at: Some(reset_at),
    };
    assert_eq!(held(&sim, of_row(3)), Some(usage(hold)));

    use_pool(&mut sim, 85, reset_at);

    assert!(is_running(&sim, 3));
}

/// F6-J161: the owner writes the branch next. Its job is no repair, so the STOP
/// holds it.
#[test]
fn a_held_unstick_of_the_owner_ends_the_fix_row_and_stays_under_the_stop() {
    let mut sim = two_red_prs(None);
    stop(&mut sim, area("core"));
    unstick(&mut sim, 1);

    add(&mut sim, fix_row(3, 1));
    add(&mut sim, fix_row(4, 2));

    let finished_by = Some(TaskId(1));
    assert_eq!(sim.task_state(3), TaskState::Done { finished_by });
    assert_eq!(held(&sim, of_row(1)), Some(stopped(area("core"))));
    assert!(is_running(&sim, 4));
}

// ---------- `idle` ----------

/// The end of the STOP starts the repairs too, so nothing else that holds one
/// has a word in it.
#[test]
fn a_hard_stop_is_a_wait_of_the_whole_factory_with_its_repairs() {
    let mut no_host = two_red_prs(None);
    let mut row = fix_row(3, 1);
    row.required_tags = ["gpu".to_owned()].into();
    stop(&mut no_host, StopScope::Hard);
    add(&mut no_host, row);

    // T-3 waits for the review, and nobody knows when the pool takes that.
    let mut no_reset = two_reviews(Some(POOL));
    use_pool(&mut no_reset, 95, None);
    stop(&mut no_reset, StopScope::Hard);

    for mut sim in [no_host, no_reset] {
        sim.wait(Span::hours(3));
        let under_it = has_alert(&sim, AlertKind::Idle);
        clear_hard(&mut sim);
        sim.wait(Span::hours(3));
        assert_eq!([under_it, has_alert(&sim, AlertKind::Idle)], [false, true]);
    }
}

// ---------- random boards ----------

/// Rows and STOPs come and go beside the repairs of two pull requests. `h1` has
/// room for all, so each hold is one of a filter or of the gates 1 to 6.
struct Walk {
    sim: Sim,
    dice: Dice,
    pushed: u64,
    /// Of the decisions, apart from `dice`.
    fate: Dice,
    in_force: BTreeSet<DecisionId>,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut sim = two_red_prs(Some(POOL));
        let mut host = registration("h1", 4_000, &[]);
        host.resources.ram_mb = 10_000_000;
        host.resources.disk_gb_free = 100_000;
        host.resources.disk_gb_total = 100_000;
        host.runtimes = vec![runtime(true, 500)];
        sim.input(EventBody::HostRegistered(host));
        Self {
            sim,
            dice: Dice(seed),
            pushed: 0,
            fate: Dice(seed + 100),
            in_force: [].into(),
            reached: [].into(),
        }
    }

    /// D-1 to D-3 get a default, lose it to a mark, and get an answer.
    fn a_decision_moves(&mut self) {
        let id = format!("D-{}", 1 + self.fate.below(3));
        let need = DecisionId::from(id.as_str());
        let has_draft = self.sim.state.decisions.contains_key(&need);
        if !has_draft {
            self.sim.input(raised(&id));
            let options = [option("A", "easy"), option("B", "easy")];
            self.sim.input(drafted(&id, 1, &options));
            self.in_force.insert(need);
            return;
        }
        let decision = &self.sim.state.decisions[&need];
        let next = match (&decision.state, decision.whose()) {
            (DecisionState::Defaulted, _) => {
                self.in_force.remove(&need);
                EventBody::DecisionMarkedFundamental(marked(&id, "x", Person::Driver))
            }
            (DecisionState::Open, Whose::User) => {
                self.in_force.insert(need);
                answered(&id, 1, "A", Person::User)
            }
            _ => return,
        };
        self.sim.input(next);
    }

    fn one_of<T: Clone>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.dice.below(of.len() as u64)).unwrap()].clone()
    }

    fn time_passes(&mut self) {
        for _ in 0..self.one_of(&[3, 15, 70]) {
            self.sim.advance(Span::secs(20));
            self.sim.input(EventBody::HostHeartbeat(HostHeartbeat {
                host_id: "h1".into(),
                load: HostLoad::default(),
                runtimes: vec![runtime(true, 500)],
            }));
            self.every_launch_starts();
        }
    }

    fn every_launch_starts(&mut self) {
        let assigned = |attempt: &state::Attempt| attempt.state == AttemptState::Assigned;
        let live = self.sim.state.live_attempts();
        let new = live.filter(|(_, attempt)| assigned(attempt));
        let new: Vec<_> = new
            .map(|(job, attempt)| at(job.job_id.0, attempt.no))
            .collect();
        for at in new {
            self.sim.start(at);
        }
    }

    /// A live run, with the pull request of its row when that is a fix row.
    fn a_run(&mut self) -> Option<(AttemptRef, Option<u64>)> {
        let state = &self.sim.state;
        let runs: Vec<_> = state
            .live_attempts()
            .map(|(job, attempt)| {
                let fix = state.task_of(job).and_then(|row| row.fix_of.as_ref());
                (at(job.job_id.0, attempt.no), fix.map(|fix| fix.task_id.0))
            })
            .collect();
        (!runs.is_empty()).then(|| self.one_of(&runs))
    }

    fn step(&mut self) {
        let next = self.sim.state.next_task_id().0;
        match self.dice.below(12) {
            0 | 1 => {
                let owner = self.one_of(&[1, 2]);
                add(&mut self.sim, fix_row(next, owner));
            }
            2 | 3 => {
                let priority = self.one_of(&[Priority::P0, Priority::P1, Priority::P3]);
                let mut row = task(next, priority);
                row.footprint.area = self.one_of(&["core", "ui", ""]).into();
                row.footprint.files = vec![self.one_of(&[FILE, "src/b.rs", "src/**"]).into()];
                if self.fate.below(2) == 0 {
                    row.needs = vec![format!("D-{}", 1 + self.fate.below(3)).as_str().into()];
                }
                add(&mut self.sim, row);
            }
            4 | 5 => {
                let [worker, fixer] = [worker_class(), fixer_class()].map(StopScope::TaskClass);
                let (area, tag) = (area("core"), host_tag("linux"));
                let scopes = [StopScope::Hard, area, tag, worker, fixer];
                let scope = self.one_of(&scopes);
                let until = self.sim.clock + self.one_of(&[Span::mins(10), HOUR]);
                self.sim.input(EventBody::StopSet(StopSet {
                    scope,
                    until,
                    reason: "maintenance".into(),
                }));
            }
            6 | 7 => {
                let pct = self.one_of(&[10, 60, 89, 95]);
                let resets_at = self.sim.clock + Span::hours(2);
                use_pool(&mut self.sim, pct, resets_at);
            }
            8 => {
                let command = EventBody::TaskUnstuck(TaskUnstuck {
                    task_id: TaskId(self.one_of(&[1, 2])),
                    reason: "again".into(),
                    surgery_id: None,
                });
                if admitted(&self.sim.state, &command).is_ok() {
                    self.sim.input(command);
                }
            }
            9 | 10 => match self.a_run() {
                Some((at, Some(owner))) if self.dice.below(2) == 0 => {
                    self.pushed += 1;
                    let sha = format!("{:040}", self.pushed);
                    push_from(&mut self.sim, at, owner, &sha);
                }
                Some((at, _)) => {
                    self.sim.input(death(at, Cause::Network));
                }
                None => {}
            },
            _ => self.time_passes(),
        }
        if self.fate.below(6) == 0 {
            self.a_decision_moves();
        }
        self.every_launch_starts();
        self.check();
    }

    fn check(&mut self) {
        let state = &self.sim.state;
        let pool = state.pools[&POOL.into()].hold(state.now);
        // Every other head than the first came from a fix row.
        let is_repair = |waiter: Waiter| match waiter {
            Waiter::Task { task_id } => state.tasks[&task_id].fix_of.is_some(),
            Waiter::Job { .. } => [7, 8].iter().any(|number| {
                let active = active_review(&self.sim, *number);
                active.is_some_and(|(job, subject)| {
                    waiter == Waiter::Job { job_id: JobId(job) } && subject.head_sha != HEAD
                })
            }),
        };
        let mut without = state.clone();
        without.tasks.retain(|_, row| row.fix_of.is_none());
        let others = Board::of(&without);
        let others: Vec<_> = others.held().map(|held| (held.waiter(), held)).collect();
        for held in Board::of(state).held() {
            let (waiter, kind) = (held.waiter(), held.binding.kind());
            if is_repair(waiter) {
                let by_a_hard_stop = matches!(&held.binding, Binding::Stop { scope, .. } if *scope == StopScope::Hard);
                let is_expected = by_a_hard_stop
                    || kind == BindingKind::Backoff
                    || (kind == BindingKind::Usage && pool.is_some());
                assert!(is_expected, "{waiter:?} waits for {:?}", held.binding);
                self.reached.insert(match (waiter, kind) {
                    (Waiter::Task { .. }, BindingKind::Stop) => "a fix row waits for a hard STOP",
                    (Waiter::Job { .. }, BindingKind::Stop) => "its review waits for a hard STOP",
                    (Waiter::Task { .. }, BindingKind::Usage) => "a fix row waits for the pool",
                    (Waiter::Job { .. }, BindingKind::Usage) => "its review waits for the pool",
                    _ => "a repair in backoff",
                });
            } else if let Waiter::Task { task_id } = waiter {
                // No fix row holds another row back.
                let same = others.iter().find(|(other, _)| *other == waiter);
                assert_eq!(same.map(|(_, held)| &held.binding), Some(&held.binding));
                let row = &state.tasks[&task_id];
                let unmet = row.needs.iter().any(|need| !self.in_force.contains(need));
                assert!(unmet == (kind == BindingKind::Needs) || kind == BindingKind::Backoff);
                self.reached.insert(match kind {
                    BindingKind::Needs => "another row waits for a decision",
                    BindingKind::Stop => "another row waits for a STOP",
                    BindingKind::Pace => "another row waits for the pace",
                    BindingKind::Overlap => "another row waits for a file",
                    BindingKind::AreaCap => "another row waits for a place",
                    BindingKind::Usage => "another row waits for the pool",
                    BindingKind::Backoff => "another row in backoff",
                    BindingKind::Deps
                    | BindingKind::Milestone
                    | BindingKind::Repair
                    | BindingKind::Runtime
                    | BindingKind::Reservation => "another row waits for something else",
                });
            }
        }
        for (job, _) in state.live_attempts() {
            let row = state.task_of(job);
            if row.is_some_and(|row| row.fix_of.is_some()) && state.stop_is_on(&StopScope::Hard) {
                self.reached.insert("a repair runs under a hard STOP");
            }
        }
    }
}

#[test]
fn a_hard_stop_holds_all_and_no_other_one_a_repair_which_holds_nobody_back_on_random_boards() {
    let mut reached = BTreeSet::new();
    for seed in 0..12 {
        let mut walk = Walk::new(seed);
        for _ in 0..60 {
            walk.step();
        }
        walk.sim.assert_no_launch_under_a_hard_stop();
        reached.append(&mut walk.reached);
    }
    let all = [
        "a fix row waits for a hard STOP",
        "a fix row waits for the pool",
        "a repair in backoff",
        "a repair runs under a hard STOP",
        "another row in backoff",
        "another row waits for a STOP",
        "another row waits for a decision",
        "another row waits for a file",
        "another row waits for a place",
        "another row waits for the pace",
        "another row waits for the pool",
        "its review waits for a hard STOP",
        "its review waits for the pool",
    ];
    assert_eq!(reached, BTreeSet::from(all));
}
