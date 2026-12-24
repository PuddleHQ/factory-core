//! Flow 4 §4, gates 5 and 6: a row waits while another one may change one of
//! its files, and while its area has two running rows in the repo.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{Binding, BindingKind, IdleReason, UsageHold, Waiter};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::ops::Range;

const A: &str = "src/a.rs";
const B: &str = "src/b.rs";
const OTHER_REPO: &str = "acme/gadgets";

/// A row of the area `area` that names `files`.
fn row(n: u64, files: &[&str], area: &str) -> TaskCreated {
    let mut row = task(n, Priority::P2);
    row.footprint = Footprint {
        files: files.iter().map(ToString::to_string).collect(),
        area: area.into(),
    };
    row
}

/// Adds a row with no area, so that only its files can hold it.
fn add(sim: &mut Sim, n: u64, files: &[&str]) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row(n, files, "")))
}

fn add_in(sim: &mut Sim, n: u64, area: &str) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row(n, &[], area)))
}

fn overlap(file: &str, holder: u64) -> Binding {
    Binding::Overlap {
        file: file.into(),
        task_id: TaskId(holder),
        files_unknown: false,
    }
}

/// GitHub does not show what the pull request of `holder` changes.
fn unknown(file: &str, holder: u64) -> Binding {
    Binding::Overlap {
        file: file.into(),
        task_id: TaskId(holder),
        files_unknown: true,
    }
}

fn area_cap(area: &str, running: &[u64]) -> Binding {
    Binding::AreaCap {
        area: area.into(),
        running: running.iter().copied().map(TaskId).collect(),
    }
}

/// What holds row `n` now, or `None` when it runs.
fn held(sim: &Sim, n: u64) -> Option<Binding> {
    let now = Board::of(&sim.state)
        .held()
        .find(|held| held.waiter == Waiter::Task { task_id: TaskId(n) })
        .map(|held| held.binding);
    let recorded = sim.state.tasks[&TaskId(n)].held.as_ref();
    let is_recorded = match (recorded, &now) {
        (Some(hold), Some(now)) => hold.binding.same_subject(now),
        (None, None) => true,
        _ => false,
    };
    assert!(is_recorded, "{recorded:?} is on record, and {now:?} holds");
    assert_eq!(now.is_none(), sim.task_state(n) == TaskState::Running);
    now
}

/// Row `n` finishes at `sha`, and the core is to open its pull request.
fn finish_at(sim: &mut Sim, n: u64, sha: &str) {
    let at = sim.current(n);
    sim.start(at);
    let branch = format!("task/T-{n}");
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": sha},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    sim.input(result(at, payload, Some(attestation(&branch, sha))));
}

fn opened(n: u64, number: u64) -> EventBody {
    EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: REPO.into(),
        number,
        head_sha: HEAD.into(),
    })
}

/// Row `n` waits on its open pull request `number`, which no poll has shown.
fn with_pr(sim: &mut Sim, n: u64, number: u64) {
    finish_at(sim, n, HEAD);
    sim.input(opened(n, number));
}

/// GitHub shows the pull request with these files. Its check fails, so that
/// the row can take an `unstick`.
fn show(sim: &mut Sim, number: u64, files: Option<&[&str]>) -> Vec<EventBody> {
    show_as(sim, number, files, PrState::Open)
}

fn show_as(sim: &mut Sim, number: u64, files: Option<&[&str]>, state: PrState) -> Vec<EventBody> {
    let mut seen = observation(HEAD, Some(Conclusion::Failure));
    seen.pr = number;
    seen.state = state;
    seen.observed_at = sim.clock;
    seen.changed_files = files.map(|files| files.iter().map(ToString::to_string).collect());
    sim.input(observed(seen))
}

fn unstick(sim: &mut Sim, n: u64) -> AttemptRef {
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "again".into(),
    }));
    let at = sim.current(n);
    sim.start(at);
    at
}

/// The attempt dies on the network, and its row waits about 5 min.
fn dies(sim: &mut Sim, n: u64) {
    let at = sim.current(n);
    sim.input(death(at, Cause::Network));
}

fn hard_stop() -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    })
}

fn stop_cleared() -> EventBody {
    EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    })
}

// ---------- gate 5 ----------

#[test]
fn a_row_waits_for_the_running_row_that_names_its_file() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &[A]);

    let on_add = add(&mut sim, 2, &[B, A]);
    let on_tick = sim.tick();
    let on_other = add(&mut sim, 3, &[B]);

    assert_eq!(
        on_add,
        [
            row_held(2, overlap(A, 1)),
            fill_stopped(IdleReason::Limit, overlap(A, 1), 1)
        ]
    );
    assert_eq!(on_tick, []);
    // T-2 waits for T-1, and holds B against nobody.
    assert_eq!(held(&sim, 3), None);
    assert!(!on_other.contains(&row_held(2, overlap(B, 3))));
    sim.assert_replays();
}

#[test]
fn the_binding_names_the_first_shared_path_and_its_lowest_holder() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**"]);
    add(&mut sim, 2, &["src/z.rs"]);
    add(&mut sim, 3, &[A]);
    add(&mut sim, 4, &["src/z.rs", B, A]);

    let by_name = held(&sim, 4);
    with_pr(&mut sim, 2, 7);
    show(&mut sim, 7, Some(&[A]));
    let by_name_and_change = held(&sim, 4);
    show(&mut sim, 7, None);
    let by_any_file = held(&sim, 4);
    with_pr(&mut sim, 1, 8);
    let by_two_with_any_file = held(&sim, 4);

    assert_eq!(by_name, Some(overlap(A, 3)));
    assert_eq!(by_name_and_change, Some(overlap(A, 2)));
    assert_eq!(by_any_file, Some(unknown(A, 2)));
    assert_eq!(by_two_with_any_file, Some(unknown(A, 1)));
}

/// T-3 names the file that a known row holds, which sorts after the first
/// path that the row with unknown files shares.
#[test]
fn a_holder_with_unknown_files_shares_the_first_path_of_the_row() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &[B]);
    add(&mut sim, 2, &["docs/**"]);
    with_pr(&mut sim, 2, 7);

    add(&mut sim, 3, &["src/**", B, A]);

    assert_eq!(held(&sim, 3), Some(unknown(A, 2)));
}

#[test]
fn one_path_in_two_repos_is_two_files() {
    let mut sim = Sim::ready();
    let mut enrol = enrol_repo();
    if let EventBody::RepoEnrolled(repo) = &mut enrol {
        repo.repo = OTHER_REPO.into();
    }
    sim.input(enrol);
    sim.input(EventBody::TaskCreated(row(1, &[A], "ui")));
    sim.input(EventBody::TaskCreated(row(2, &[B], "ui")));
    let there = |n| {
        let mut row = row(n, &[A], "ui");
        row.repo = OTHER_REPO.into();
        EventBody::TaskCreated(row)
    };

    sim.input(there(3));
    sim.input(there(4));
    let before = held(&sim, 4);
    with_pr(&mut sim, 1, 7);

    // The area `ui` is full here and has one row there.
    assert_eq!(held(&sim, 3), None);
    assert_eq!(before, Some(overlap(A, 3)));
    // T-1 may change every file of its own repo, and none of the other.
    assert_eq!(held(&sim, 4), Some(overlap(A, 3)));
}

#[test]
fn a_glob_holds_nothing_until_its_pull_request_shows_the_files() {
    for glob in ["src/**", "src/a.r?", "src/[a].rs", "src/{a,b}.rs"] {
        let mut sim = Sim::ready();
        add(&mut sim, 1, &[glob]);
        add(&mut sim, 2, &[glob]);
        with_pr(&mut sim, 1, 7);
        show(&mut sim, 7, Some(&[A, glob]));

        add(&mut sim, 3, &[A]);
        add(&mut sim, 4, &[glob]);

        assert_eq!(held(&sim, 2), None, "{glob}");
        assert_eq!(held(&sim, 3), Some(overlap(A, 1)), "{glob}");
        assert_eq!(held(&sim, 4), None, "{glob}");
    }
}

#[test]
fn a_row_launches_in_the_pass_that_ends_its_holder() {
    let mut merges = Sim::ready();
    add(&mut merges, 1, &[A]);
    with_pr(&mut merges, 1, 7);
    show(&mut merges, 7, Some(&[A]));
    add(&mut merges, 2, &[A]);
    let mut without_a_pr = Sim::ready();
    add(&mut without_a_pr, 1, &[A]);
    let at = without_a_pr.current(1);
    without_a_pr.start(at);
    add(&mut without_a_pr, 2, &[A]);
    let before = [held(&merges, 2), held(&without_a_pr, 2)];

    let on_merge = show_as(&mut merges, 7, Some(&[A]), PrState::Merged);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    let on_finish = without_a_pr.input(result(at, finish, None));

    assert_eq!(before, [Some(overlap(A, 1)), Some(overlap(A, 1))]);
    for (sim, decisions) in [(merges, on_merge), (without_a_pr, on_finish)] {
        assert_eq!(held(&sim, 2), None);
        assert!(!names(&decisions).contains(&"queue.held"));
        sim.assert_replays();
    }
}

/// The task ended as a duplicate while its pull request was open.
#[test]
fn a_row_that_ended_holds_nothing_with_an_open_pull_request() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["docs/**"]);
    add(&mut sim, 2, &[A]);
    with_pr(&mut sim, 2, 7);
    show(&mut sim, 7, Some(&[A]));
    add(&mut sim, 3, &[A]);
    let before = held(&sim, 3);
    let at = unstick(&mut sim, 2);

    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-1"}});
    sim.input(result(at, worker_payload(&duplicate), None));

    assert_eq!(before, Some(overlap(A, 2)));
    assert!(sim.task_state(2).is_terminal());
    assert!(sim.state.landing(&pr(7)).unwrap().is_open());
    assert_eq!(held(&sim, 3), None);
}

/// T-1 is `queued` again with its pull request open, and T-2 runs on the same
/// file, because the pull request showed it later.
#[test]
fn a_row_with_an_open_pull_request_holds_its_files_and_waits_for_nobody() {
    for (files, holds) in [(Some([A].as_slice()), overlap(A, 1)), (None, unknown(A, 1))] {
        let mut sim = Sim::ready();
        add(&mut sim, 1, &["src/**", B]);
        add(&mut sim, 2, &[A]);
        with_pr(&mut sim, 1, 7);
        show(&mut sim, 7, files);
        unstick(&mut sim, 1);
        dies(&mut sim, 1);
        assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);

        add(&mut sim, 3, &[A]);
        let in_backoff = [held(&sim, 1), held(&sim, 3)];
        sim.wait(Span::secs(301));

        let until = T0 + Span::secs(301);
        assert_eq!(in_backoff, [Some(backoff(until)), Some(holds.clone())]);
        assert_eq!(held(&sim, 1), None);
        assert_eq!(held(&sim, 3), Some(holds));
    }
}

#[test]
fn an_empty_list_of_changed_files_leaves_the_named_ones_and_an_unknown_one_holds_the_repo() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**", B]);
    with_pr(&mut sim, 1, 7);
    show(&mut sim, 7, None);
    add(&mut sim, 2, &["docs/**"]);
    add(&mut sim, 3, &["docs/x.md"]);
    add(&mut sim, 4, &[B]);
    add(&mut sim, 5, &[]);
    let cut = [2, 3, 4, 5].map(|n| held(&sim, n));

    show(&mut sim, 7, Some(&[]));

    let empty = [3, 4].map(|n| held(&sim, n));
    assert_eq!(
        cut,
        [
            None,
            Some(unknown("docs/x.md", 1)),
            Some(overlap(B, 1)),
            None
        ]
    );
    assert_eq!(empty, [None, Some(overlap(B, 1))]);
}

/// The pass that takes the result also frees the slot. T-2 would launch in it,
/// just before the pull request shows that it changes the same file.
#[test]
fn a_pull_request_that_the_core_still_opens_holds_the_repo_until_the_core_gives_up() {
    let waiting = || {
        let mut sim = Sim::ready();
        let mut one_slot = registration("h1", 16, &[]);
        one_slot.runtimes = vec![runtime(true, 1)];
        sim.input(EventBody::HostRegistered(one_slot));
        add(&mut sim, 1, &["src/**"]);
        add(&mut sim, 2, &[A]);
        assert_eq!(held(&sim, 2), Some(no_slot(&["linux"])));
        finish_at(&mut sim, 1, HEAD);
        sim
    };
    let failed = |sim: &Sim, refusals| {
        EventBody::EffectFailed(EffectFailed {
            effect: Effect::OpenPr {
                task_id: TaskId(1),
                at: sim.current(1),
            },
            refusals,
            failing_s: 900,
            reason: "GitHub answered 404: Not Found".into(),
        })
    };
    let mut opens = waiting();
    let mut gives_up = waiting();

    let opening = held(&opens, 2);
    opens.input(opened(1, 7));
    let linked = held(&opens, 2);
    show(&mut opens, 7, Some(&[B]));
    gives_up.input(failed(&gives_up, 9));
    let failing = held(&gives_up, 2);
    gives_up.input(failed(&gives_up, 10));

    let by_the_first = Some(unknown(A, 1));
    assert_eq!(
        [opening, linked, failing],
        [(); 3].map(|()| by_the_first.clone())
    );
    assert_eq!(held(&opens, 2), None);
    assert!(gives_up.state.failing_effects[0].is_given_up());
    assert_eq!(held(&gives_up, 2), None);
}

#[test]
fn a_push_to_an_open_pull_request_keeps_the_files_that_it_showed() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**"]);
    with_pr(&mut sim, 1, 7);
    show(&mut sim, 7, Some(&[A]));
    unstick(&mut sim, 1);

    finish_at(&mut sim, 1, HEAD2);
    add(&mut sim, 2, &[A]);
    add(&mut sim, 3, &[B]);

    assert!(sim.state.tasks[&TaskId(1)].pr_intent.is_some());
    assert_eq!(held(&sim, 2), Some(overlap(A, 1)));
    assert_eq!(held(&sim, 3), None);
}

#[test]
fn a_review_neither_holds_a_file_nor_waits_for_one() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    add(&mut sim, 1, &["src/**"]);
    with_pr(&mut sim, 1, 7);
    show(&mut sim, 7, Some(&[A]));

    let at = start_placed_review(&mut sim, head(7, HEAD));
    add(&mut sim, 2, &[B]);

    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
    assert_eq!(held(&sim, 2), None);
}

#[test]
fn a_p0_row_that_fixes_no_other_row_waits_too() {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(row(1, &[A], "ui")));
    sim.input(EventBody::TaskCreated(row(2, &[B], "ui")));
    for (n, files) in [(3, [A].as_slice()), (4, &[])] {
        let mut urgent = row(n, files, "ui");
        urgent.priority = Priority::P0;
        sim.input(EventBody::TaskCreated(urgent));
    }

    assert_eq!(held(&sim, 3), Some(overlap(A, 1)));
    assert_eq!(held(&sim, 4), Some(area_cap("ui", &[1, 2])));
}

/// Both become ready when the STOP ends. The first launches, and is then what
/// holds the second.
#[test]
fn of_two_rows_that_are_ready_in_one_pass_the_first_launches() {
    let mut sim = Sim::ready();
    sim.input(hard_stop());
    add(&mut sim, 1, &[A, B]);
    add(&mut sim, 2, &[B, A]);

    let on_clear = sim.input(stop_cleared());

    assert_eq!(held(&sim, 1), None);
    assert_eq!(held(&sim, 2), Some(overlap(A, 1)));
    assert_eq!(on_clear[on_clear.len() - 2], row_held(2, overlap(A, 1)));
    sim.assert_replays();
}

/// The queue lets go of the head between two polls (F6-J120). It failed there,
/// or the queue merged it and GitHub still shows it as open.
#[test]
fn a_pull_request_that_left_the_merge_queue_keeps_its_files_and_its_place_until_it_merges() {
    let ways = [
        ("failed_checks", LandingState::QueueFailed),
        ("merged", LandingState::Queued),
    ];
    let lists = [
        (Some(vec![A.to_owned()]), overlap(A, 1)),
        (None, unknown(A, 1)),
    ];
    for ((reason, state), (files, holds)) in ways
        .iter()
        .flat_map(|way| lists.iter().cloned().map(move |list| (way, list)))
    {
        let mut sim = Sim::ready();
        sim.input(EventBody::TaskCreated(row(1, &["src/**"], "ui")));
        sim.input(EventBody::TaskCreated(row(2, &[], "ui")));
        with_pr(&mut sim, 1, 7);
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        seen.changed_files = files;
        sim.input(observed(seen.clone()));
        sim.input(armed(HEAD));
        add(&mut sim, 3, &[A]);
        add_in(&mut sim, 4, "ui");

        seen.last_removal = LastRemoval::Removed {
            at: "2026-12-24T01:19:03Z".into(),
            reason: (*reason).into(),
        };
        sim.input(observed(seen.clone()));

        assert_eq!(sim.state.landing(&pr(7)).unwrap().state, *state);
        assert_eq!(held(&sim, 3), Some(holds));
        assert_eq!(held(&sim, 4), Some(area_cap("ui", &[1, 2])));

        seen.state = PrState::Merged;
        sim.input(observed(seen));
        assert_eq!([held(&sim, 3), held(&sim, 4)], [None, None]);
        sim.assert_replays();
    }
}

// ---------- a pull request whose files stay unknown ----------

const LATE: Span = Span::secs(15 * 60);

fn unlisted(sim: &Sim) -> Vec<Alert> {
    let alerts = sim.state.alerts.iter();
    alerts
        .filter(|alert| alert.kind == AlertKind::PrFilesUnknown)
        .cloned()
        .collect()
}

/// How often the alert was raised and cleared.
fn changes_of_the_alert(sim: &Sim) -> usize {
    let is_it = |alert: &Alert| alert.kind == AlertKind::PrFilesUnknown;
    let changes = sim.log.iter().filter(|event| {
        matches!(&event.body, EventBody::AlertRaised(a) | EventBody::AlertCleared(a) if is_it(a))
    });
    changes.count()
}

fn files_unknown(number: u64, holder: u64, since: Timestamp) -> Alert {
    Alert {
        kind: AlertKind::PrFilesUnknown,
        subject: Subject::Pr { pr: pr(number) },
        detail: format!(
            "GitHub has not shown since {} which files it changes, so every task of the repo that \
             names a file waits until it merges. If it changes more than 3,000 files, GitHub never \
             shows them. Close the pull request on GitHub to let the others go on. T-{holder} then \
             runs again, unless it is blocked or paused. It can run before the others, and a new \
             pull request of the same size holds the repo again. If the reads failed, the core \
             tries again by itself. A restart reads them at once, but not while GitHub's rate \
             limit is on",
            since.0
        ),
    }
}

/// T-1 waits on its pull request 7, whose files nobody knows, and T-2 waits
/// for them.
fn behind_an_unknown_list() -> Sim {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**"]);
    with_pr(&mut sim, 1, 7);
    add(&mut sim, 2, &[A]);
    sim
}

/// The core wakes for it, the polls that still show no files and a STOP leave
/// it alone, and it ends when the files are known.
#[test]
fn files_that_stay_unknown_for_15_min_raise_one_alert_until_github_shows_them() {
    let mut sim = behind_an_unknown_list();
    sim.wait(Span(LATE.0 - 1));
    show(&mut sim, 7, None);
    let just_before = unlisted(&sim);
    let wakes_at = sim.state.next_due();
    sim.clock = T0 + LATE;
    sim.tick();
    let raised = unlisted(&sim);

    let mut next_head = observation(HEAD2, Some(Conclusion::Failure));
    next_head.changed_files = None;
    sim.input(observed(next_head));
    sim.input(hard_stop());
    sim.wait(Span::mins(30));
    sim.input(stop_cleared());
    let standing = (unlisted(&sim), changes_of_the_alert(&sim));
    show(&mut sim, 7, Some(&[B]));

    let alert = vec![files_unknown(7, 1, T0)];
    assert_eq!(just_before, []);
    assert_eq!(wakes_at, Some(T0 + LATE));
    assert_eq!(raised, alert);
    assert_eq!(standing, (alert, 1));
    assert_eq!(unlisted(&sim), []);
    assert_eq!(held(&sim, 2), None);

    // The list is lost again, and the 15 min start again.
    let lost_at = sim.clock;
    show(&mut sim, 7, None);
    add(&mut sim, 3, &["docs/x.md"]);
    sim.wait(Span(LATE.0 - 1));
    let early = unlisted(&sim);
    sim.wait(Span(1));
    assert_eq!(early, []);
    assert_eq!(unlisted(&sim), [files_unknown(7, 1, lost_at)]);
    sim.assert_replays();
}

/// What the alert says to do.
#[test]
fn a_close_on_github_ends_the_alert_and_both_rows_run() {
    let mut sim = behind_an_unknown_list();
    sim.wait(LATE);
    assert_eq!(unlisted(&sim), [files_unknown(7, 1, T0)]);

    show_as(&mut sim, 7, None, PrState::Closed);

    assert_eq!(unlisted(&sim), []);
    assert_eq!([held(&sim, 1), held(&sim, 2)], [None, None]);
    assert!(sim.state.has_live_attempt(&sim.state.tasks[&TaskId(1)]));
}

#[test]
fn unknown_files_raise_nothing_while_no_row_waits_for_them() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**"]);
    with_pr(&mut sim, 1, 7);
    add(&mut sim, 2, &["docs/**"]);
    let mut behind = row(3, &[A], "");
    behind.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(behind));
    let mut enrol = enrol_repo();
    if let EventBody::RepoEnrolled(repo) = &mut enrol {
        repo.repo = OTHER_REPO.into();
    }
    sim.input(enrol);
    let mut there = row(4, &[A], "");
    there.repo = OTHER_REPO.into();
    let mut there_too = there.clone();
    there_too.task_id = TaskId(5);
    sim.input(EventBody::TaskCreated(there));
    sim.input(EventBody::TaskCreated(there_too));
    assert_eq!(held(&sim, 5), Some(overlap(A, 4)));
    sim.wait(LATE);
    let without_a_waiter = unlisted(&sim);

    add(&mut sim, 6, &[A]);
    let with_one = unlisted(&sim);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(6),
        reason: "not needed".into(),
    }));

    assert_eq!(without_a_waiter, []);
    assert_eq!(with_one, [files_unknown(7, 1, T0)]);
    assert_eq!(unlisted(&sim), []);
}

/// T-1 is in the queue again with its pull request open, so it waits for none.
/// Then its task ends, and its pull request holds nothing.
#[test]
fn a_row_does_not_wait_for_the_files_of_its_own_pull_request() {
    let mut sim = Sim::ready();
    add(&mut sim, 1, &["src/**", B]);
    with_pr(&mut sim, 1, 7);
    show(&mut sim, 7, None);
    sim.wait(LATE);
    unstick(&mut sim, 1);

    dies(&mut sim, 1);
    sim.input(hard_stop());
    sim.wait(Span::secs(301));

    assert_eq!(sim.task_state(1), queued(Some(T0 + LATE + Span::secs(301))));
    assert_eq!(unlisted(&sim), []);
}

#[test]
fn an_ended_row_raises_nothing_with_an_open_pull_request() {
    let mut sim = behind_an_unknown_list();
    add(&mut sim, 3, &[A]);
    show(&mut sim, 7, None);
    let at = unstick(&mut sim, 1);
    sim.wait(LATE);
    let before = unlisted(&sim);

    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-2"}});
    sim.input(result(at, worker_payload(&duplicate), None));

    assert_eq!(before, [files_unknown(7, 1, T0)]);
    assert!(sim.task_state(1).is_terminal());
    assert!(sim.state.landing(&pr(7)).unwrap().is_open());
    assert_eq!(held(&sim, 3), Some(overlap(A, 2)));
    assert_eq!(unlisted(&sim), []);
}

// ---------- gate 6 ----------

#[test]
fn a_third_row_of_an_area_waits_and_one_of_another_area_launches() {
    let mut sim = Sim::ready();
    add_in(&mut sim, 1, "ui");
    let second = add_in(&mut sim, 2, "ui");

    let third = add_in(&mut sim, 3, "ui");
    add_in(&mut sim, 4, "core");

    assert_eq!(names(&second)[0], "job.created");
    assert_eq!(
        third,
        [
            row_held(3, area_cap("ui", &[1, 2])),
            fill_stopped(IdleReason::Limit, area_cap("ui", &[1, 2]), 2)
        ]
    );
    assert_eq!(held(&sim, 4), None);
    sim.assert_replays();
}

#[test]
fn a_row_that_waits_on_its_pull_request_counts_until_it_ends() {
    let mut sim = Sim::ready();
    for n in 1..=3 {
        add_in(&mut sim, n, "ui");
    }
    with_pr(&mut sim, 1, 7);
    show(&mut sim, 7, Some(&[A]));
    let while_open = held(&sim, 3);

    show_as(&mut sim, 7, Some(&[A]), PrState::Merged);

    assert_eq!(while_open, Some(area_cap("ui", &[1, 2])));
    assert_eq!(held(&sim, 3), None);
}

#[test]
fn rows_without_an_area_have_no_cap() {
    let mut sim = Sim::ready();
    for n in 1..=4 {
        add_in(&mut sim, n, "");
        assert_eq!(held(&sim, n), None);
    }
}

// ---------- the order of the gates ----------

#[test]
fn overlap_binds_after_the_pool_and_before_the_area_cap_and_the_host() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    sim.input(EventBody::TaskCreated(row(1, &[A], "ui")));
    sim.input(EventBody::TaskCreated(row(2, &[], "ui")));
    let mut full = registration("h1", 16, &[]);
    full.runtimes = vec![runtime(true, 0)];
    sim.input(EventBody::HostRegistered(full));

    sim.input(EventBody::TaskCreated(row(3, &[A], "ui")));
    sim.input(EventBody::TaskCreated(row(4, &[], "ui")));
    sim.input(EventBody::TaskCreated(row(5, &[], "core")));
    let open = [3, 4, 5].map(|n| held(&sim, n));
    let mut no_tier = sim.state.clone();
    no_tier.config.tiers.clear();
    let unnamed: Vec<Binding> = Board::of(&no_tier).held().map(|h| h.binding).collect();
    sim.input(sample(95, 10, T0));
    let stopped = [3, 4, 5].map(|n| held(&sim, n));

    let runtime_unnamed = Binding::Runtime {
        runtime: None,
        tags: ["linux".to_owned()].into(),
    };
    assert_eq!(
        open,
        [
            Some(overlap(A, 1)),
            Some(area_cap("ui", &[1, 2])),
            Some(no_slot(&["linux"]))
        ]
    );
    assert_eq!(
        unnamed,
        [overlap(A, 1), area_cap("ui", &[1, 2]), runtime_unnamed]
    );
    let stop = usage(UsageHold::Stop {
        reset_at: Some(T0 + Span::hours(5)),
    });
    assert_eq!(stopped, [stop.clone(), stop.clone(), stop].map(Some));
}

// ---------- unstick and relaunch ----------

/// T-1 blocks at the relaunch cap. T-2 then takes its file, and T-2 and T-3
/// fill its area.
fn blocked_behind_its_successors() -> Sim {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(row(1, &[A], "ui")));
    for _ in 0..3 {
        let at = sim.current(1);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    sim.input(EventBody::TaskCreated(row(2, &[A], "ui")));
    sim.input(EventBody::TaskCreated(row(3, &[], "ui")));
    assert_eq!([held(&sim, 2), held(&sim, 3)], [None, None]);
    sim
}

#[test]
fn an_unstick_passes_both_gates_and_its_relaunch_passes_neither() {
    let mut sim = blocked_behind_its_successors();
    add_in(&mut sim, 4, "ui");

    unstick(&mut sim, 1);
    let unstuck = held(&sim, 1);
    // A third row over the cap is another number and not another reason.
    let recorded = sim.state.tasks[&TaskId(4)].held.clone().unwrap().binding;
    let now = Board::of(&sim.state).held().next().unwrap().binding;
    dies(&mut sim, 1);
    sim.wait(Span::secs(301));
    let relaunch = held(&sim, 1);
    finish_without_a_branch(&mut sim, 2);
    // T-1 and T-4 both wait for the free place, and T-1 is older.
    let after_the_file = [held(&sim, 1), held(&sim, 4)];

    assert_eq!(unstuck, None);
    assert_eq!(recorded, area_cap("ui", &[2, 3]));
    assert_eq!(now, area_cap("ui", &[1, 2, 3]));
    assert_eq!(relaunch, Some(overlap(A, 2)));
    assert_eq!(after_the_file, [None, Some(area_cap("ui", &[1, 3]))]);
    sim.assert_replays();
}

fn finish_without_a_branch(sim: &mut Sim, n: u64) {
    let at = sim.current(n);
    sim.start(at);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(at, finish, None));
}

#[test]
fn a_relaunch_waits_for_a_place_in_its_area() {
    let mut sim = Sim::ready();
    for n in 1..=3 {
        add_in(&mut sim, n, "ui");
    }
    let at = sim.current(1);
    sim.start(at);

    dies(&mut sim, 1);
    sim.wait(Span::secs(301));

    assert_eq!(held(&sim, 3), None);
    assert_eq!(held(&sim, 1), Some(area_cap("ui", &[2, 3])));
}

// ---------- random boards ----------

/// The last to end of the STOPs that name the row.
fn stopped(state: &State, row: &state::Task) -> Option<Binding> {
    let (area, tags) = (&row.footprint.area, &row.required_tags);
    let names = |scope: &StopScope| match scope {
        StopScope::Hard => true,
        StopScope::Landing => false,
        StopScope::HostTag(tag) => tags.contains(tag),
        StopScope::Area(stopped) => stopped == area,
        StopScope::TaskClass(class) => (&class.area, &class.tags) == (area, tags),
    };
    let on = state.stops.iter().filter(|stop| state.now < stop.until);
    let mut on: Vec<_> = on.filter(|stop| names(&stop.scope)).collect();
    on.sort_by(|a, b| b.until.cmp(&a.until).then(a.scope.cmp(&b.scope)));
    on.first().map(|stop| Binding::Stop {
        scope: stop.scope.clone(),
        until: stop.until,
    })
}

/// The gates 1, 5 and 6 as flow 4 §4 words them, one row against every other.
/// `None` lets the row launch. Of these an `unstick` passes only the first.
fn by_the_flow(state: &State, row: &state::Task, is_unstick: bool) -> Option<Binding> {
    let stop = stopped(state, row);
    if stop.is_some() || is_unstick {
        return stop;
    }
    let open: fn(&State, &state::Task) -> Vec<Option<Vec<String>>> = |state, task| {
        let records = task.prs.iter().filter_map(|pr| state.landing(pr));
        let shown = records
            .filter(|record| record.is_open())
            .map(|record| record.observation.clone().and_then(|o| o.changed_files));
        let mut files: Vec<_> = shown.collect();
        if files.is_empty() && task.pr_intent.is_some() {
            files.push(None);
        }
        files
    };
    let mut files = row.footprint.files.clone();
    files.retain(|file| !file.contains('*'));
    files.sort();
    let others = || {
        let tasks = state.tasks.values();
        tasks.filter(|t| t.task_id != row.task_id && t.repo == row.repo && !t.state.is_terminal())
    };
    if open(state, row).is_empty() {
        for file in files {
            let holder = others().find_map(|other| {
                let prs = open(state, other);
                let in_flight = other.state == TaskState::Running || !prs.is_empty();
                let shown = prs.iter().flatten().flatten().any(|c| *c == file);
                let named = in_flight && other.footprint.files.contains(&file);
                (named || shown || prs.contains(&None)).then_some((other, named || shown))
            });
            if let Some((holder, is_known)) = holder {
                let binding = if is_known { overlap } else { unknown };
                return Some(binding(&file, holder.task_id.0));
            }
        }
    }
    let area = &row.footprint.area;
    let running: Vec<u64> = others()
        .filter(|other| other.state == TaskState::Running && other.footprint.area == *area)
        .map(|other| other.task_id.0)
        .collect();
    (!area.is_empty() && running.len() >= 2).then(|| area_cap(area, &running))
}

/// `h1` and `h2` have room for every row, and `h2` alone has the tag `gpu`. So
/// no other gate holds.
fn roomy(id: &str) -> HostRegistered {
    let mut host = registration(id, 400, &[]);
    host.resources.ram_mb = 4_000_000;
    host.resources.disk_gb_free = 40_000;
    host.resources.disk_gb_total = 40_000;
    host.runtimes = vec![runtime(true, 100)];
    if id == "h2" {
        host.tags.insert("gpu".into());
    }
    host
}

struct Walk {
    dice: Dice,
    state: State,
    clock: Timestamp,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut sim = Sim::ready();
        sim.input(EventBody::HostRegistered(roomy("h1")));
        sim.input(enrol_host("h2"));
        sim.input(EventBody::HostRegistered(roomy("h2")));
        Self {
            dice: Dice(seed),
            state: sim.state,
            clock: T0,
            reached: [].into(),
        }
    }

    /// Records `body`, and checks every launch of the pass against the board
    /// that it met, and every hold against the board that is left.
    fn input(&mut self, body: &EventBody) {
        let mut before = self.state.clone();
        let decisions = step(&mut self.state, body).unwrap();
        for event in std::iter::once(body).chain(&decisions) {
            if let EventBody::AttemptCreated(launch) = event
                && let state::Owner::Task { task_id, .. } = before.jobs[&launch.at.job_id].owner
            {
                let row = &before.tasks[&task_id];
                let is_unstick = launch.reason == AttemptReason::Unstick;
                assert_eq!(by_the_flow(&before, row, is_unstick), None, "{launch:?}");
                let gpu = StopScope::HostTag("gpu".into());
                assert!(launch.host_id.0 == "h1" || !before.stop_is_on(&gpu));
            }
            before.apply(&Event {
                seq: before.last_seq + 1,
                recorded_at: self.clock,
                actor: Actor::Core,
                idem_key: None,
                body: event.clone(),
            });
        }
        let nothing_runs = !self.rows().any(|t| t.state == TaskState::Running);
        for held in Board::of(&self.state).held() {
            if held.binding.kind().is_filter() {
                continue;
            }
            let is_waiter = |row: &&state::Task| {
                held.waiter
                    == Waiter::Task {
                        task_id: row.task_id,
                    }
            };
            let row = self.rows().find(is_waiter).unwrap();
            let flow = by_the_flow(&self.state, row, !held.in_queue);
            assert_eq!(Some(&held.binding), flow.as_ref());
            let what = if let Binding::Stop { scope, .. } = &held.binding {
                match scope {
                    StopScope::Hard => "a hard STOP",
                    StopScope::Landing => "a landing STOP",
                    StopScope::HostTag(_) => "a STOP on a host tag",
                    StopScope::Area(_) => "a STOP on an area",
                    StopScope::TaskClass(_) => "a STOP on a class",
                }
            } else if let Binding::Overlap { task_id, .. } = held.binding {
                let holder = &self.state.tasks[&task_id];
                let waits = holder.held.as_ref().map(|hold| hold.binding.kind());
                // No circle: a holder that waits, waits for no file.
                assert_ne!(waits, Some(BindingKind::Overlap));
                if matches!(holder.state, TaskState::Blocked { .. }) {
                    "overlap with a blocked row"
                } else if waits == Some(BindingKind::Stop) {
                    "overlap with a row that a STOP holds"
                } else if nothing_runs {
                    assert_eq!(waits, Some(BindingKind::Backoff));
                    "overlap with a row in backoff"
                } else {
                    "overlap with a row that goes on"
                }
            } else {
                assert!(!nothing_runs, "{} waits for nobody", row.task_id);
                "area cap"
            };
            self.reached.insert(what);
        }
    }

    /// Flow 4 §6: whether `row` goes on with nobody at it. `behind` are the rows
    /// that wait for it.
    fn goes_on(&self, row: &state::Task, behind: &[TaskId]) -> bool {
        if behind.contains(&row.task_id) {
            return false;
        }
        let behind = [behind, &[row.task_id]].concat();
        let other = |id: &TaskId| self.goes_on(&self.state.tasks[id], &behind);
        let waits = match row.state {
            // Its pull request is red or its check never ends, or it is blocked.
            TaskState::Running | TaskState::Blocked { .. } => row.unstick.is_some(),
            TaskState::Queued { not_before } => {
                if not_before.is_some_and(|until| self.state.now < until) {
                    return true;
                }
                let undone =
                    |id: &&TaskId| !matches!(self.state.tasks[*id].state, TaskState::Done { .. });
                let undone: Vec<&TaskId> = row.deps.keys().filter(undone).collect();
                if !undone.is_empty() {
                    return undone.into_iter().all(other);
                }
                true
            }
            TaskState::Paused { .. } | TaskState::Done { .. } | TaskState::Dropped { .. } => false,
        };
        waits
            && match by_the_flow(&self.state, row, row.unstick.is_some()) {
                Some(Binding::Stop { .. }) => true,
                Some(Binding::Overlap { task_id, .. }) => other(&task_id),
                Some(Binding::AreaCap { running, .. }) => running.iter().any(other),
                _ => false,
            }
    }

    /// Whether a hard STOP is what a row waits for. While every row waits for
    /// something before it, its end starts nothing.
    fn waits_for_a_hard_stop(&self) -> bool {
        let is_held = |row: &state::Task| {
            let is_ready = row
                .deps
                .keys()
                .all(|id| matches!(self.state.tasks[id].state, TaskState::Done { .. }));
            match row.state {
                TaskState::Queued { not_before } => {
                    is_ready && not_before.is_none_or(|until| until <= self.state.now)
                }
                TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. }
                | TaskState::Done { .. }
                | TaskState::Dropped { .. } => row.unstick.is_some(),
            }
        };
        self.state.stop_is_on(&StopScope::Hard) && self.rows().any(is_held)
    }

    /// `None` when no row is open.
    fn goes_on_by_itself(&self) -> Option<bool> {
        let all = self.rows().all(|row| self.goes_on(row, &[]));
        self.rows().next()?;
        Some(all || self.waits_for_a_hard_stop())
    }

    fn is_idle(&self) -> bool {
        self.state.alerts.iter().any(|a| a.kind == AlertKind::Idle)
    }

    /// Every run ends, up to three STOPs come, and nobody does anything for more
    /// than 2 h. `idle` says so, unless each open row has an end ahead.
    fn stands_still(&mut self) {
        let open: Vec<TaskId> = self.rows().map(|row| row.task_id).collect();
        if !open.is_empty() {
            let mut last = without_area(self.state.next_task_id().0);
            last.deps = vec![Edge::done(self.of(&open))];
            self.input(&EventBody::TaskCreated(last));
        }
        for _ in 0..self.dice.below(4) {
            let scope = self.a_scope();
            let mins = self.of(&[30, 3 * 60, 24 * 60]);
            self.input(&EventBody::StopSet(StopSet {
                scope,
                until: self.clock + Span::mins(mins),
                reason: "a release".into(),
            }));
        }
        for _ in 0..40 {
            let live: Vec<TaskId> = self
                .rows()
                .filter(|row| {
                    self.state
                        .current_attempt(row)
                        .is_some_and(|(_, a)| a.state.is_live())
                })
                .map(|row| row.task_id)
                .collect();
            if live.is_empty() {
                break;
            }
            for row in live {
                let task = self.state.tasks[&row].clone();
                let run = self.state.current_attempt(&task);
                let run = run.map(|(job, attempt)| at(job.job_id.0, attempt.no));
                let mut prs = task.prs.iter().filter_map(|pr| self.state.landing(pr));
                // Few runs of the walk block their row.
                match run.filter(|_| prs.any(state::LandingRecord::is_open)) {
                    Some(run) => self.ends(&task, run, End::Holds),
                    None => self.turn(row, false),
                }
                let task = self.state.tasks[&row].clone();
                if let Some(intent) = &task.pr_intent {
                    self.read_back(&task, intent);
                }
            }
        }
        // On most boards somebody has done what a person can do, for each row or
        // for each but one. A blocked row is the rarer one to be left.
        let rows: Vec<TaskId> = self.rows().map(|row| row.task_id).collect();
        let how = self.dice.below(4);
        if how > 0 && !rows.is_empty() {
            let blocked = |row: &&state::Task| matches!(row.state, TaskState::Blocked { .. });
            let blocked = self.rows().find(blocked).map(|row| row.task_id);
            let left = blocked.unwrap_or_else(|| self.of(&rows));
            for task_id in rows {
                if how == 1 || task_id != left {
                    self.somebody_acts(task_id);
                }
            }
        }
        let start = self.clock;
        let mut since = start;
        let mut quiet = self.goes_on_by_itself();
        for _ in 0..460 {
            let went_on = quiet == Some(true);
            for body in self.a_moment() {
                step(&mut self.state, &body).unwrap();
            }
            if self.state.live_attempts().next().is_some() {
                break;
            }
            // The 2 h start when the factory no longer goes on by itself. At
            // the start they can be under way.
            if went_on {
                since = self.clock;
            }
            quiet = self.goes_on_by_itself();
            let idle = quiet != Some(true) && self.clock >= since + Span::hours(2);
            if idle || quiet == Some(true) || since > start {
                assert_eq!(self.is_idle(), idle, "{quiet:?}");
            }
            if self.clock >= start + Span::hours(2) && (idle || quiet == Some(true)) {
                self.reached.extend(self.standstill(quiet));
                if idle && since > start {
                    self.reached.insert("idle 2 h after an end");
                }
                break;
            }
        }
        let on: Vec<StopScope> = self.state.stops_on().map(|s| s.scope.clone()).collect();
        for scope in on {
            self.input(&EventBody::StopCleared(StopCleared { scope }));
        }
    }

    /// A STOP holds the `unstick` of the row, so it waits. Any other row at its
    /// pull request gets merged: an `unstick` that launches ends the standstill.
    fn somebody_acts(&mut self, task_id: TaskId) {
        let task = self.state.tasks[&task_id].clone();
        if let Some(intent) = &task.pr_intent {
            self.read_back(&task, intent);
        }
        let task = &self.state.tasks[&task_id];
        let waits = self.state.can_unstick(task_id).is_ok()
            && (task.state != TaskState::Running || stopped(&self.state, task).is_some());
        let record = task.prs.iter().find_map(|pr| self.state.landing(pr));
        if waits {
            self.input(&EventBody::TaskUnstuck(TaskUnstuck {
                task_id,
                reason: "again".into(),
            }));
        } else if let Some(record) = record.cloned() {
            self.shows(&record, PrState::Merged);
        }
    }

    /// What a board that stands still shows, by what somebody could overlook.
    fn standstill(&self, quiet: Option<bool>) -> Vec<&'static str> {
        let hard = self.state.stop(&StopScope::Hard);
        let last = self.state.stops_on().map(|stop| stop.until).max();
        // The rows that wait for a person, without those that wait for them.
        let mut stuck = self.rows().filter(|row| {
            !matches!(row.state, TaskState::Queued { .. }) && !self.goes_on(row, &[])
        });
        let stuck_state = stuck.next().map(|row| &row.state);
        let alone = stuck_state.filter(|_| stuck.next().is_none());
        let behind_a_dep = |row: &state::Task| {
            matches!(
                row.held.as_ref().map(|hold| hold.binding.kind()),
                Some(BindingKind::Deps)
            )
        };
        let cases = [
            ("quiet", quiet == Some(true)),
            (
                "quiet under a hard STOP that ends first",
                quiet == Some(true) && hard.is_some_and(|hard| Some(hard.until) < last),
            ),
            (
                "quiet with a row behind a dep",
                quiet == Some(true) && hard.is_none() && self.rows().any(behind_a_dep),
            ),
            ("idle", quiet == Some(false)),
            (
                "idle for one blocked row alone",
                quiet == Some(false) && matches!(alone, Some(TaskState::Blocked { .. })),
            ),
            (
                "idle for one row at its pull request alone",
                quiet == Some(false) && matches!(alone, Some(TaskState::Running)),
            ),
        ];
        let reached = cases.into_iter().filter(|(_, is_reached)| *is_reached);
        reached.map(|(case, _)| case).collect()
    }

    /// 20 s go by, and every host stays online.
    fn a_moment(&mut self) -> [EventBody; 3] {
        self.clock = self.clock + Span::secs(20);
        let beats = ["h1", "h2"].map(|host| {
            EventBody::HostHeartbeat(HostHeartbeat {
                host_id: host.into(),
                load: HostLoad::default(),
                runtimes: vec![runtime(true, 100)],
            })
        });
        let [one, two] = beats;
        let no = self.state.tick_no + 1;
        [tick(no, self.clock, TickTrigger::Input), one, two]
    }

    fn rows(&self) -> impl Iterator<Item = &state::Task> {
        self.state.tasks.values().filter(|t| !t.state.is_terminal())
    }

    fn of<T: Clone>(&mut self, items: &[T]) -> T {
        items[usize::try_from(self.dice.below(items.len() as u64)).unwrap()].clone()
    }

    fn files(&mut self) -> Vec<String> {
        let count = self.dice.below(3);
        let paths = [A, B, "docs/x.md", "src/**"];
        (0..count).map(|_| self.of(&paths).to_owned()).collect()
    }

    fn add_row(&mut self) {
        let n = self.state.next_task_id().0;
        let mut row = without_area(n);
        row.priority = self.of(&[Priority::P0, Priority::P2]);
        row.footprint.files = self.files();
        row.footprint.area = self.of(&["", "ui", "core"]).into();
        if self.dice.below(4) == 0 {
            row.required_tags.insert("gpu".into());
        }
        if self.dice.below(4) == 0 && n > 1 {
            row.deps = vec![Edge::done(TaskId(1 + self.dice.below(n - 1)))];
        }
        self.input(&EventBody::TaskCreated(row));
    }

    /// A STOP is set for at most 12 min, or one is cleared.
    fn stop(&mut self) {
        let on: Vec<StopScope> = self.state.stops_on().map(|s| s.scope.clone()).collect();
        if !on.is_empty() && self.dice.below(3) == 0 {
            let scope = self.of(&on);
            return self.input(&EventBody::StopCleared(StopCleared { scope }));
        }
        let scope = self.a_scope();
        let minutes = self.of(&[2, 5, 12]);
        self.input(&EventBody::StopSet(StopSet {
            scope,
            until: self.clock + Span::mins(minutes),
            reason: "maintenance".into(),
        }));
    }

    fn a_scope(&mut self) -> StopScope {
        self.of(&[
            StopScope::Hard,
            StopScope::HostTag("linux".into()),
            StopScope::HostTag("gpu".into()),
            StopScope::Area("ui".into()),
            StopScope::Area("core".into()),
            StopScope::TaskClass(TaskClass {
                kind: JobKind::Worker,
                area: "ui".into(),
                tags: ["linux".to_owned()].into(),
            }),
        ])
    }

    /// 6 min pass, and every host stays online.
    fn time_passes(&mut self) {
        for _ in 0..18 {
            for body in self.a_moment() {
                self.input(&body);
            }
        }
    }

    /// The run of `at` starts and ends.
    fn ends(&mut self, task: &state::Task, at: AttemptRef, how: End) {
        let host = self.state.attempt(at).unwrap().host_id.0.clone();
        for body in [minted(at), accept(&host, at), started(&host, at)] {
            self.input(&body);
        }
        let mut end = match how {
            End::Dies(cause) => death(at, cause),
            End::Finishes => result(at, worker_payload(&json!({"outcome": "finish"})), None),
            End::Holds => {
                let why = json!({
                    "reason": "not-reproducible",
                    "check": {"kind": "ci_job", "name": "ci"}
                });
                result(
                    at,
                    worker_payload(&json!({"outcome": "hold", "hold": why})),
                    None,
                )
            }
            End::OpensPr => {
                let sha = format!("{:040}", self.state.last_seq);
                let payload = worker_payload(&json!({
                    "outcome": "finish",
                    "branch": {"name": task.branch(), "head_sha": sha},
                    "pr": {"title": "do the thing", "body_md": "done"}
                }));
                result(at, payload, Some(attestation(&task.branch(), &sha)))
            }
        };
        if let EventBody::DeathReported(DeathReported { host_id, .. })
        | EventBody::ResultReceived(ResultReceived { host_id, .. }) = &mut end
        {
            *host_id = host.as_str().into();
        }
        self.input(&end);
    }

    /// The pull request that the core opens or updates is there.
    fn read_back(&mut self, task: &state::Task, intent: &state::PrIntent) {
        let linked = task.prs.first().map(|pr| pr.number);
        let back = PrReadBack {
            task_id: task.task_id,
            repo: REPO.into(),
            number: linked.unwrap_or(self.state.last_seq),
            head_sha: intent.head_sha.clone(),
        };
        self.input(&match linked {
            Some(_) => EventBody::PrUpdated(back),
            None => EventBody::PrOpened(back),
        });
    }

    fn shows(&mut self, record: &state::LandingRecord, state: PrState) {
        let mut seen = observation(&record.head_sha, Some(Conclusion::Failure));
        seen.pr = record.pr.number;
        seen.state = state;
        seen.observed_at = self.clock;
        seen.changed_files = (self.dice.below(4) > 0).then(|| {
            let files: BTreeSet<String> = self.files().into_iter().collect();
            files.into_iter().collect()
        });
        self.input(&observed(seen));
    }

    /// Something happens to the row. With `on`, it is what takes it to its end.
    fn turn(&mut self, task_id: TaskId, on: bool) {
        let task = self.state.tasks[&task_id].clone();
        let live = self
            .state
            .current_attempt(&task)
            .filter(|(_, attempt)| attempt.state.is_live())
            .map(|(job, attempt)| at(job.job_id.0, attempt.no));
        let record = task
            .prs
            .iter()
            .find_map(|pr| self.state.landing(pr))
            .cloned();
        let open = record.as_ref().is_some_and(state::LandingRecord::is_open);
        let blocked = matches!(task.state, TaskState::Blocked { .. });
        if let Some(at) = live {
            let ends = [
                End::Finishes,
                End::OpensPr,
                End::OpensPr,
                End::Dies(Cause::Network),
                End::Dies(Cause::InvalidResult),
                // A row that rests without a pull request takes no `unstick`.
                if open { End::Holds } else { End::Finishes },
            ];
            let how = match (on, &record) {
                (true, None) => End::Finishes,
                (true, Some(_)) => End::OpensPr,
                (false, _) => self.of(&ends),
            };
            self.ends(&task, at, how);
        } else if let Some(intent) = &task.pr_intent {
            self.read_back(&task, intent);
        } else if self.state.can_unstick(task_id).is_ok() && !(on && open && !blocked) {
            self.input(&EventBody::TaskUnstuck(TaskUnstuck {
                task_id,
                reason: "again".into(),
            }));
        } else if let Some(record) = record {
            let states = [
                PrState::Open,
                PrState::Open,
                PrState::Merged,
                PrState::Closed,
            ];
            // One that rests would keep a pull request that merged or closed.
            let state = if blocked {
                PrState::Open
            } else if on {
                PrState::Merged
            } else {
                self.of(&states)
            };
            self.shows(&record, state);
        }
    }
}

#[derive(Clone, Copy)]
enum End {
    Dies(Cause),
    Finishes,
    Holds,
    OpensPr,
}

/// Each launch and each hold is what the flow says, and nothing stands still:
/// while no row runs, a row waits for a file only when its holder is blocked,
/// in backoff or held by a STOP. A STOP holds the rows that it names and no
/// other one. When nobody does anything for 2 h, `idle` stays away only while
/// every open row has an end ahead. At the end every row gets through.
/// `not_met` names what these boards do not come across.
fn no_board_deadlocks(seeds: Range<u64>, not_met: &[&str]) {
    let mut reached = BTreeSet::new();
    for seed in seeds {
        let mut walk = Walk::new(seed);
        for _ in 0..45 {
            let rows: Vec<TaskId> = walk.rows().map(|row| row.task_id).collect();
            match walk.dice.below(40) {
                0..=2 => walk.time_passes(),
                39 => walk.stop(),
                3..=13 if rows.len() < 8 => walk.add_row(),
                _ if rows.is_empty() => walk.add_row(),
                _ => {
                    let row = walk.of(&rows);
                    walk.turn(row, false);
                }
            }
        }
        // More than 2 h in steps of 20 s cost more than the walk itself.
        if seed % 2 == 0 {
            walk.stands_still();
        }
        for round in 0.. {
            let rows: Vec<TaskId> = walk.rows().map(|row| row.task_id).collect();
            if rows.is_empty() {
                break;
            }
            assert!(round < 200, "seed {seed}: {rows:?} never end");
            for row in rows {
                if !walk.state.tasks[&row].state.is_terminal() {
                    walk.turn(row, true);
                }
            }
            if round % 8 == 7 {
                walk.time_passes();
            }
        }
        reached.extend(walk.reached);
    }
    let mut expected = BTreeSet::from([
        "a STOP on a class",
        "a STOP on a host tag",
        "a STOP on an area",
        "a hard STOP",
        "area cap",
        "idle",
        "idle 2 h after an end",
        "idle for one blocked row alone",
        "idle for one row at its pull request alone",
        "overlap with a blocked row",
        "overlap with a row in backoff",
        "overlap with a row that a STOP holds",
        "overlap with a row that goes on",
        "quiet",
        "quiet under a hard STOP that ends first",
        "quiet with a row behind a dep",
    ]);
    expected.retain(|what| !not_met.contains(what));
    assert_eq!(reached, expected);
}

// Five tests, so that none takes more than 10 s. Each case is met by one of
// them.

#[test]
fn no_random_board_from_0_to_39_deadlocks() {
    no_board_deadlocks(
        0..40,
        &[
            "idle 2 h after an end",
            "overlap with a row in backoff",
            "overlap with a row that a STOP holds",
            "quiet under a hard STOP that ends first",
        ],
    );
}

#[test]
fn no_random_board_from_40_to_79_deadlocks() {
    no_board_deadlocks(
        40..80,
        &[
            "idle 2 h after an end",
            "idle for one row at its pull request alone",
            "quiet with a row behind a dep",
        ],
    );
}

#[test]
fn no_random_board_from_80_to_119_deadlocks() {
    no_board_deadlocks(
        80..120,
        &[
            "overlap with a row in backoff",
            "quiet under a hard STOP that ends first",
        ],
    );
}

#[test]
fn no_random_board_from_120_to_159_deadlocks() {
    no_board_deadlocks(
        120..160,
        &[
            "idle for one row at its pull request alone",
            "overlap with a row that a STOP holds",
        ],
    );
}

#[test]
fn no_random_board_from_160_to_199_deadlocks() {
    no_board_deadlocks(
        160..200,
        &[
            "idle 2 h after an end",
            "idle for one blocked row alone",
            "idle for one row at its pull request alone",
        ],
    );
}
