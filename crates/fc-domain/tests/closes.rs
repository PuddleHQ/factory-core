//! Flow 6 §7: the core closes the open pull requests of a row that ended
//! without merging them (F6-J14, group 12 of §3.5).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{Close, Refused};
use fc_domain::*;
use serde_json::json;

const DROPPED: TaskState = TaskState::Dropped {
    reason: DropReason::User,
};

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

/// Records the drop as the writer does: only when it is admitted.
fn give_drop(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    assert_eq!(sim.state.admit(&drop_task(n)), Ok(()));
    sim.input(drop_task(n))
}

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "try again".into(),
        surgery_id: None,
    })
}

fn close_of(number: u64, reason: CloseReason) -> PrClose {
    PrClose {
        task_id: TaskId(1),
        repo: REPO.into(),
        number,
        head_sha: HEAD.into(),
        reason,
    }
}

fn close_requested() -> EventBody {
    EventBody::PrCloseRequested(close_of(7, CloseReason::Dropped))
}

/// GitHub's answer to the close of PR 7.
fn closed(merge: Option<&str>) -> EventBody {
    EventBody::PrClosed(PrClosed {
        close: close_of(7, CloseReason::Dropped),
        merge_commit_sha: merge.map(Into::into),
    })
}

/// PR 7 at `HEAD` as a poll shows it that asked now.
fn poll(sim: &mut Sim, change: impl FnOnce(&mut PrObserved)) -> Vec<EventBody> {
    let mut shown = seen(7, HEAD);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

fn red(shown: &mut PrObserved) {
    shown.checks[0].conclusion = STOPPED;
}

/// T-1 is queued behind its red PR 7: the run of an `unstick` lost its host's
/// network.
fn queued_with_a_pr() -> Sim {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, red);
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    sim
}

/// T-1 is dropped, and the core has yet to close its red PR 7.
fn closing() -> Sim {
    let mut sim = queued_with_a_pr();
    give_drop(&mut sim, 1);
    sim
}

fn closes_owed(sim: &Sim) -> Vec<PrClose> {
    let outbox = sim.state.outbox().into_iter();
    let asked = |intent| {
        let Intent::ClosePr(asked) = intent else {
            return None;
        };
        Some(asked)
    };
    outbox.filter_map(asked).collect()
}

fn on_the_pr(kind: AlertKind, detail: &str) -> Alert {
    Alert {
        kind,
        subject: Subject::Pr { pr: pr(7) },
        detail: detail.into(),
    }
}

fn landing(sim: &Sim) -> LandingState {
    sim.state.landings[0].state
}

/// The red head needs nobody any more. Its alert ends with the row, before
/// GitHub answers.
#[test]
fn the_drop_of_a_row_asks_for_the_close_of_its_open_pull_request() {
    let mut sim = queued_with_a_pr();
    let waiting = sim.task_state(1);
    let is_red = on_the_pr(
        AlertKind::PrRed,
        &format!("{HEAD} after 0 of 3 fix rounds: none starts, because T-1 is not running"),
    );
    assert_eq!(sim.state.alerts, std::slice::from_ref(&is_red));

    let decisions = give_drop(&mut sim, 1);

    assert_eq!(
        decisions[..3],
        [
            changed(1, waiting, DROPPED, TransitionCause::Dropped),
            job_finished(sim.current(1).job_id.0, JobOutcome::Cancelled),
            close_requested(),
        ]
    );
    assert_eq!(
        names(&decisions[3..]),
        ["cleanup.requested", "alert.cleared"]
    );
    assert_eq!(decisions.last(), Some(&EventBody::AlertCleared(is_red)));
    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
    assert_eq!(sim.wait(Span::hours(1)), []);
    sim.assert_replays();
}

#[test]
fn the_close_ends_what_the_core_owes_and_unlinks_and_requeues_nothing() {
    let mut sim = closing();

    let on_close = sim.input(closed(None));
    let on_poll = poll(&mut sim, |shown| shown.state = PrState::Closed);

    assert_eq!([on_close, on_poll], [vec![], vec![]]);
    assert_eq!(landing(&sim), LandingState::Closed);
    assert_eq!(sim.state.landings[0].close, None);
    assert_eq!(closes_owed(&sim), []);
    assert_eq!(sim.task_state(1), DROPPED);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// Somebody was faster. The core still reads that back, and it is no close
/// that starts the row again.
#[test]
fn a_poll_that_shows_the_pull_request_closed_before_the_core_did_changes_nothing() {
    let mut sim = closing();

    let on_poll = poll(&mut sim, |shown| shown.state = PrState::Closed);

    assert_eq!(on_poll, []);
    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
    assert_eq!(sim.input(closed(None)), []);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
    assert_eq!(closes_owed(&sim), []);
}

/// Somebody had queued it. Its record keeps neither the arm nor the entry, which
/// the close ended.
#[test]
fn a_closed_pull_request_is_neither_armed_nor_queued_any_more() {
    let mut sim = queued_with_a_pr();
    poll(&mut sim, |shown| {
        shown.auto_merge = true;
        shown.queue_entry = Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: None,
            commit_sha: None,
        });
    });
    give_drop(&mut sim, 1);

    sim.input(closed(None));

    let shown = sim.state.landings[0].observation.as_ref().unwrap();
    assert_eq!((shown.auto_merge, &shown.queue_entry), (false, &None));
    assert_eq!(landing(&sim), LandingState::Closed);
}

/// The row stays dropped, because a drop is final. Its line says what landed.
#[test]
fn a_pull_request_that_merged_first_is_recorded_as_merged() {
    let mut sim = closing();

    let on_merge = sim.input(closed(Some("m7")));

    assert_eq!(on_merge, []);
    let record = &sim.state.landings[0];
    assert_eq!(record.state, LandingState::Merged);
    assert_eq!(record.close, Some(Close::MergedFirst));
    let shown = record.observation.as_ref().unwrap();
    assert_eq!(shown.merge_commit_sha.as_deref(), Some("m7"));
    assert_eq!(sim.task_state(1), DROPPED);
    assert_eq!(closes_owed(&sim), []);
    sim.assert_replays();
}

/// GitHub merged a head that somebody pushed after the drop, and that the core
/// never judged.
#[test]
fn a_merge_before_the_close_of_a_head_without_a_verdict_raises_the_alert() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, red);
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    give_drop(&mut sim, 1);
    let mut merge = PrClosed {
        close: close_of(7, CloseReason::Dropped),
        merge_commit_sha: Some("m7".into()),
    };
    merge.close.head_sha = HEAD2.into();

    let on_merge = sim.input(EventBody::PrClosed(merge));

    assert_eq!(
        on_merge,
        [EventBody::AlertRaised(on_the_pr(
            AlertKind::ReviewMismatch,
            &format!("merged at {HEAD2} without a passing verdict of the core")
        ))]
    );
    assert_eq!(sim.state.landings[0].head_sha, HEAD2);
}

/// The core never saw the pull request before it closed it.
#[test]
fn a_pull_request_that_no_poll_showed_is_closed_or_merged_by_the_answer_alone() {
    for (merge, state) in [
        (None, LandingState::Closed),
        (Some("m7"), LandingState::Merged),
    ] {
        let mut sim = landing_on(&["ci"]);
        let running = sim.task_state(1);
        sim.input(changed(
            1,
            running,
            TaskState::Paused {
                reason: "later".into(),
            },
            TransitionCause::Hold,
        ));
        give_drop(&mut sim, 1);

        sim.input(closed(merge));

        assert_eq!(landing(&sim), state);
        assert_eq!(closes_owed(&sim), []);
    }
}

/// No poll ever read it, and the last one said why.
#[test]
fn the_answer_to_the_close_ends_the_alert_and_judges_the_merge_of_a_head_that_no_poll_showed() {
    let mut sim = landing_on(&["ci", "review"]);
    let asked_at = sim.clock;
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "GitHub answered 502".into(),
    }));
    let unread = sim.state.alerts[0].clone();
    assert_eq!(unread.kind, AlertKind::PrUnreadable);
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    sim.input(changed(
        1,
        TaskState::Running,
        paused,
        TransitionCause::Hold,
    ));
    give_drop(&mut sim, 1);
    let mut merge = PrClosed {
        close: close_of(7, CloseReason::Dropped),
        merge_commit_sha: Some("m7".into()),
    };
    merge.close.head_sha = HEAD2.into();

    let on_merge = sim.advance(Span::secs(2)).input(EventBody::PrClosed(merge));
    let late = poll(&mut sim, |shown| shown.observed_at = asked_at);

    let unreviewed = on_the_pr(
        AlertKind::ReviewMismatch,
        &format!("merged at {HEAD2} without a passing verdict of the core"),
    );
    assert_eq!(
        on_merge,
        [
            EventBody::AlertCleared(unread),
            EventBody::AlertRaised(unreviewed)
        ]
    );
    assert_eq!(late, []);
    assert_eq!(landing(&sim), LandingState::Merged);
}

/// The poll asked before the close, and its answer came after it.
#[test]
fn an_answer_from_before_the_close_does_not_open_the_pull_request_again() {
    let mut sim = closing();
    let asked_at = sim.clock;
    sim.advance(Span::secs(2)).input(closed(None));

    let late = poll(&mut sim, |shown| {
        shown.observed_at = asked_at;
        shown.auto_merge = true;
    });

    assert_eq!(late, []);
    assert_eq!(landing(&sim), LandingState::Closed);
}

/// The core records the close after GitHub made it. So a poll that asked at that
/// time asked after the close: somebody opened it again.
#[test]
fn an_answer_from_the_time_of_the_close_shows_that_somebody_opened_the_pull_request_again() {
    let mut sim = closing();
    sim.input(closed(None));

    let on_open = poll(&mut sim, red);

    assert_eq!(on_open, []);
    assert_eq!(landing(&sim), LandingState::Red);
}

/// Whoever opens it again wants it open. The core has no row for it.
#[test]
fn a_pull_request_that_somebody_opens_again_stays_open_and_the_core_lands_nothing() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, red);
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    give_drop(&mut sim, 1);
    sim.input(closed(None));

    sim.advance(Span::secs(5));
    let on_open = poll(&mut sim, |shown| shown.auto_merge = true);
    let later = sim.wait(Span::hours(1));

    assert_eq!(names(&on_open), ["lander.disarm_requested"]);
    assert_eq!(names(&later), Vec::<&str>::new());
    assert_eq!(landing(&sim), LandingState::Open);
    assert_eq!(closes_owed(&sim), []);
    assert_eq!(sim.task_state(1), DROPPED);
    sim.assert_replays();
}

/// It is red or in conflict. Whoever opened it sees that, and
/// no command takes the row.
#[test]
fn a_pull_request_that_is_opened_again_after_its_row_ended_raises_no_alert() {
    for state in [LandingState::Red, LandingState::Conflict] {
        let mut sim = closing();
        sim.input(closed(None));
        sim.advance(Span::secs(5));

        let on_open = poll(&mut sim, |shown| {
            if state == LandingState::Red {
                red(shown);
            } else {
                shown.mergeable = Mergeable::Conflicting;
            }
        });

        assert_eq!(on_open, []);
        assert_eq!(landing(&sim), state);
        assert_eq!(sim.state.alerts, []);
    }
}

/// T-1 ends `done`, and T-2 finishes its work.
#[test]
fn a_row_that_another_one_finishes_asks_for_the_close_of_its_pull_request() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, red);
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});

    let decisions = sim.input(result(
        at,
        worker_payload(&undecided),
        Some(attestation("task/T-1", HEAD)),
    ));

    let finished = TaskState::Done {
        finished_by: Some(TaskId(2)),
    };
    let end = changed(1, TaskState::Running, finished, TransitionCause::FinishedBy);
    let end_at = decisions.iter().position(|d| *d == end).unwrap();
    assert_eq!(
        decisions[end_at + 1],
        EventBody::PrCloseRequested(close_of(7, CloseReason::FinishedBy))
    );
    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::FinishedBy)]);
    sim.assert_replays();
}

#[test]
fn a_duplicate_asks_for_the_close_of_its_pull_request() {
    let mut sim = landing_on(&["ci"]);
    sim.input(add_task(2, Priority::P2));
    poll(&mut sim, red);
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    let duplicate = json!({
        "outcome": "hold",
        "hold": {"reason": "duplicate", "of_task": "T-2"}
    });

    let decisions = sim.input(result(
        at,
        worker_payload(&duplicate),
        Some(attestation("task/T-1", HEAD)),
    ));

    let to = TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(2) },
    };
    assert_eq!(sim.task_state(1), to);
    assert!(decisions.contains(&close_requested()), "{decisions:?}");
    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
}

/// The first run finished, and the core still opens its pull request while an
/// `unstick` ends the row with `outcome`.
fn ended_before_its_pr(outcome: &serde_json::Value) -> Sim {
    let (mut sim, first) = Sim::running();
    sim.input(add_task(2, Priority::P2));
    sim.input(finish_with_branch(first, HEAD));
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at: first,
        },
        refusals: 0,
        failing_s: 900,
        reason: "GitHub answered 502".into(),
    }));
    sim.input(unstick());
    let second = sim.current(1);
    sim.start(second);
    sim.input(result(
        second,
        worker_payload(outcome),
        Some(attestation("task/T-1", HEAD)),
    ));
    assert!(sim.task_state(1).is_terminal());
    sim
}

fn undecided() -> serde_json::Value {
    json!({"outcome": "finish-needs-decision", "needs_decision": "q1"})
}

fn opens_owed(sim: &Sim) -> usize {
    let outbox = sim.state.outbox();
    let is_open = |intent: &&Intent| matches!(intent, Intent::OpenPr { .. });
    outbox.iter().filter(is_open).count()
}

/// Whoever opened a pull request from the branch since then wants it. So the
/// core looks for none and makes none, whatever a retry or a restart owes again.
#[test]
fn a_row_that_ended_before_its_pull_request_opened_is_owed_none() {
    let mut sim = ended_before_its_pr(&undecided());

    let on_the_end = (opens_owed(&sim), sim.state.alerts.clone());
    let config = sim.state.config.clone();
    sim.boot(config);
    sim.input(EventBody::EffectRetried(EffectRetried {
        reason: "the login may write now".into(),
    }));

    // The config has no runtime for the drafter of the question.
    let no_drafter = Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Job { job_id: JobId(66) },
        detail: "`tiers.complex` names no runtime".into(),
    };
    assert_eq!(on_the_end, (0, vec![no_drafter]));
    assert_eq!(opens_owed(&sim), 0);
    sim.assert_replays();
}

/// The call that was under way found it. It can be a person's, or the core's
/// own from a create whose answer was lost, so the row keeps its intent and
/// `core status` still says that a pull request may be open.
#[test]
fn a_pull_request_that_the_core_found_for_a_row_that_ended_is_neither_linked_nor_closed() {
    let mut sim = ended_before_its_pr(&undecided());

    let decisions = sim.input(EventBody::PrUpdated(PrReadBack {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD.into(),
    }));

    assert_eq!(decisions, []);
    let row = &sim.state.tasks[&TaskId(1)];
    assert_eq!(row.prs, []);
    let intent = row.pr_intent.as_ref().unwrap();
    assert_eq!((intent.branch.as_str(), intent.number), ("task/T-1", None));
    assert_eq!((closes_owed(&sim), opens_owed(&sim)), (vec![], 0));
    sim.assert_replays();
}

/// PR 7 is linked, and GitHub refuses to take the work that came after it.
#[test]
fn a_row_that_ended_with_its_pull_request_open_gets_no_second_one() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, red);
    sim.input(unstick());
    let second = sim.current(1);
    sim.start(second);
    sim.input(finish_with_branch(second, HEAD2));
    assert_eq!(opens_owed(&sim), 1);
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at: second,
        },
        refusals: 12,
        failing_s: 1_100,
        reason: "GitHub answered 403: Must have write access".into(),
    }));
    sim.input(unstick());
    let third = sim.current(1);
    sim.start(third);
    sim.input(result(
        third,
        worker_payload(&undecided()),
        Some(attestation("task/T-1", HEAD2)),
    ));
    let owed: Vec<u64> = closes_owed(&sim).iter().map(|asked| asked.number).collect();
    let mut asked = close_of(7, CloseReason::FinishedBy);
    asked.head_sha = HEAD2.into();
    sim.input(EventBody::PrClosed(PrClosed {
        close: asked,
        merge_commit_sha: None,
    }));

    sim.input(EventBody::EffectRetried(EffectRetried {
        reason: "the login may write now".into(),
    }));

    assert_eq!(owed, [7]);
    assert_eq!((opens_owed(&sim), closes_owed(&sim)), (0, vec![]));
    sim.assert_replays();
}

/// Nobody else would close it: the row was not there any more to link it.
#[test]
fn a_pull_request_that_opens_after_the_end_of_its_row_is_linked_and_closed() {
    let duplicate = json!({
        "outcome": "hold",
        "hold": {"reason": "duplicate", "of_task": "T-2"}
    });
    for (outcome, reason) in [
        (&undecided(), CloseReason::FinishedBy),
        (&duplicate, CloseReason::Dropped),
    ] {
        let mut sim = ended_before_its_pr(outcome);

        let decisions = sim.input(pr_opened(7, HEAD));

        assert_eq!(
            decisions,
            [
                EventBody::TaskPrLinked(TaskPrLinked {
                    task_id: TaskId(1),
                    repo: REPO.into(),
                    number: 7,
                }),
                EventBody::PrCloseRequested(close_of(7, reason)),
            ]
        );
        assert_eq!(closes_owed(&sim), [close_of(7, reason)]);
        sim.assert_replays();
    }
}

/// The run died, the row waits, and nothing of it ended.
#[test]
fn a_row_that_has_not_ended_gets_no_request() {
    let sim = queued_with_a_pr();

    let asked = |event: &Event| matches!(event.body, EventBody::PrCloseRequested(_));
    assert!(!sim.log.iter().any(asked));
    assert_eq!(closes_owed(&sim), []);
}

/// No rule makes two rows link one pull request. If a log ever holds that, the
/// work of the row that lives is not thrown away.
#[test]
fn a_pull_request_that_a_live_row_links_too_stays_open_until_that_row_ends() {
    let mut sim = queued_with_a_pr();
    let mut second = without_area(2);
    second.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(second));
    let link = |n| {
        EventBody::TaskPrLinked(TaskPrLinked {
            task_id: TaskId(n),
            repo: REPO.into(),
            number: 7,
        })
    };
    sim.input(link(2));
    poll(&mut sim, red);

    let of_the_first = give_drop(&mut sim, 1);
    let owed = closes_owed(&sim);
    let of_the_second = give_drop(&mut sim, 2);

    assert!(!names(&of_the_first).contains(&"pr.close_requested"));
    assert_eq!(owed, []);
    assert!(names(&of_the_second).contains(&"pr.close_requested"));
}

/// Only the open one of the two is closed.
#[test]
fn a_pull_request_that_is_closed_or_merged_already_is_not_closed_again() {
    let mut sim = queued_with_a_pr();
    sim.input(EventBody::TaskPrLinked(TaskPrLinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 8,
    }));
    let mut merged = seen(8, HEAD2);
    merged.state = PrState::Merged;
    merged.merge_commit_sha = Some("m8".into());
    sim.input(observed(merged));

    give_drop(&mut sim, 1);

    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
    let of_8 = sim.state.landing(&pr(8)).unwrap();
    assert_eq!((of_8.state, &of_8.close), (LandingState::Merged, &None));
}

/// The row leaves its files and the edge at once, but what waits for the *end*
/// of the row waits for the close too: until then GitHub can merge it (F4-J42).
#[test]
fn a_row_that_waits_for_the_file_starts_at_once_and_one_that_waits_for_the_end_after_the_close() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, |shown| {
        red(shown);
        shown.changed_files = Some(vec!["src/a.rs".into()]);
    });
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    let mut same_file = without_area(2);
    same_file.footprint.files = vec!["src/a.rs".into()];
    sim.input(EventBody::TaskCreated(same_file));
    let mut after_the_end = without_area(3);
    after_the_end.deps = vec![Edge {
        task_id: TaskId(1),
        until: Until::Ended,
    }];
    sim.input(EventBody::TaskCreated(after_the_end));
    let held = |sim: &Sim, n| {
        let hold = sim.state.tasks[&TaskId(n)].held.as_ref();
        hold.map(|hold| hold.binding.clone())
    };
    let behind_the_file = Binding::Overlap {
        file: "src/a.rs".into(),
        task_id: TaskId(1),
        files_unknown: false,
    };
    assert_eq!(held(&sim, 2), Some(behind_the_file));

    give_drop(&mut sim, 1);
    let on_drop = [2, 3].map(|n| sim.task_state(n));
    sim.input(closed(None));

    assert_eq!(on_drop, [TaskState::Running, queued(None)]);
    assert_eq!(sim.task_state(3), TaskState::Running);
    sim.assert_replays();
}

/// The active review of PR 7 dies at the relaunch cap.
fn fail_the_review(sim: &mut Sim) {
    let (job, _) = active_review(sim, 7).unwrap();
    for attempt in 1..=3 {
        sim.start(at(job, attempt));
        sim.input(death(at(job, attempt), Cause::BudgetExceeded));
    }
}

/// T-1 is running, and two reviews of its head failed at the relaunch cap.
fn unjudged() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, |_| {});
    for _ in 0..2 {
        fail_the_review(&mut sim);
        sim.wait(knobs::TASKLESS_RETRY);
    }
    assert_eq!(active_review(&sim, 7), None);
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim
}

#[test]
fn a_running_row_whose_head_no_review_can_judge_is_dropped_and_its_pull_request_closed() {
    let mut sim = unjudged();
    let alert = on_the_pr(
        AlertKind::PrUnjudged,
        &format!(
            "{HEAD}: at least 6 counted deaths in its failed reviews. Get a new head with \
             `core task unstick T-1 --surgery <S-n> --reason <text>`, or end the task with `core task drop T-1 \
             --reason <text>`, which closes the PR"
        ),
    );
    assert!(sim.state.alerts.contains(&alert), "{:?}", sim.state.alerts);

    let decisions = give_drop(&mut sim, 1);

    assert_eq!(
        decisions[..2],
        [
            changed(1, TaskState::Running, DROPPED, TransitionCause::Dropped),
            close_requested(),
        ]
    );
    assert!(decisions.contains(&EventBody::AlertCleared(alert)));
    let of_the_pr = |alert: &&Alert| alert.subject == Subject::Pr { pr: pr(7) };
    assert_eq!(sim.state.alerts.iter().find(of_the_pr), None);
    sim.assert_replays();
}

/// The reports of the reviews that failed end with the row they were for.
#[test]
fn the_reports_on_the_failed_reviews_of_a_row_end_with_its_drop() {
    let mut sim = unjudged();
    let of_a_review = |sim: &Sim| {
        let alerts = sim.state.alerts.iter();
        let failed = |alert: &&Alert| alert.kind == AlertKind::SubjectJobFailed;
        alerts.filter(failed).count()
    };
    assert_eq!(of_a_review(&sim), 1);

    give_drop(&mut sim, 1);

    assert_eq!(of_a_review(&sim), 0);
    sim.assert_replays();
}

/// The wait for the next review ends with the tick of the drop, which creates
/// it. The drop cancels it.
#[test]
fn a_drop_whose_tick_creates_the_next_review_is_carried_out() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, |_| {});
    fail_the_review(&mut sim);
    sim.wait(Span(knobs::TASKLESS_RETRY.0 - 1));
    assert_eq!(active_review(&sim, 7), None);
    assert_eq!(sim.state.admit(&drop_task(1)), Ok(()));

    sim.advance(Span(1));
    let decisions = sim.input(drop_task(1));

    assert_eq!(reviews_created(&decisions).len(), 1);
    assert!(decisions.contains(&close_requested()), "{decisions:?}");
    assert_eq!(sim.task_state(1), DROPPED);
    assert_eq!(active_review(&sim, 7), None);
    sim.assert_replays();
}

/// T-1 has the open PR 8 as well, whose head is `HEAD2`.
fn link_another(sim: &mut Sim) {
    sim.input(EventBody::TaskPrLinked(TaskPrLinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 8,
    }));
}

/// The first of the two waits for `ci`.
#[test]
fn a_failed_review_of_any_open_pull_request_lets_the_running_row_be_dropped() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, red);
    link_another(&mut sim);
    let subject = head(8, HEAD2);
    let (job, _) = place_review(&mut sim, subject);
    let mut shown = seen(8, HEAD2);
    shown.observed_at = sim.clock;
    sim.input(observed(shown));
    let before = sim.state.admit(&drop_task(1)).is_ok();
    for attempt in 1..=3 {
        sim.start(at(job, attempt));
        sim.input(death(at(job, attempt), Cause::BudgetExceeded));
    }

    give_drop(&mut sim, 1);

    assert!(!before);
    let closed: Vec<u64> = closes_owed(&sim).iter().map(|asked| asked.number).collect();
    assert_eq!(closed, [7, 8]);
}

/// The pre-check still refuses the draft, and the way out that the alert would
/// name is what the core does already.
#[test]
fn a_refused_pull_request_that_the_core_closes_asks_nobody_to_close_it() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, |shown| shown.draft = true);
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    sim.input(changed(
        1,
        TaskState::Running,
        paused,
        TransitionCause::Hold,
    ));

    give_drop(&mut sim, 1);

    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
    assert_eq!(sim.state.alerts, []);
    assert!(sim.state.landings[0].refusal.is_some());
}

/// The verdict can still land it.
#[test]
fn a_running_row_whose_pull_request_waits_for_its_review_is_not_dropped() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, |_| {});
    assert!(active_review(&sim, 7).is_some());

    let Err(Refused(why)) = sim.state.admit(&drop_task(1)) else {
        panic!("admitted");
    };

    assert_eq!(
        why,
        "T-1 is running, with the open pull request acme/widgets#7: a running task is dropped only \
         when a review of the current head of its pull request failed and none has given a verdict \
         on that head. A close on GitHub does not help, because T-1 then launches again as soon as a host has room"
    );
}

#[test]
fn the_running_review_is_cancelled_in_the_pass_that_drops_the_row() {
    let mut sim = landing_on(&["ci", "review"]);
    poll(&mut sim, |_| {});
    let (job, _) = active_review(&sim, 7).unwrap();
    sim.start(at(job, 1));
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    sim.input(changed(
        1,
        TaskState::Running,
        paused,
        TransitionCause::Hold,
    ));

    let decisions = give_drop(&mut sim, 1);

    let kill = EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at: at(job, 1),
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    });
    assert!(decisions.contains(&close_requested()));
    assert!(decisions.contains(&kill), "{decisions:?}");
}

/// Closing is no merge, so a landing STOP does not hold it. What the STOP takes
/// out goes out for the end of the row as well.
#[test]
fn a_landing_stop_does_not_hold_the_close() {
    let mut sim = queued_with_a_pr();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "release freeze".into(),
    }));

    give_drop(&mut sim, 1);

    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
}

/// The disarm has an alert of its own and is never given up, so it does not
/// wait for the close (F6-J37).
#[test]
fn an_armed_head_is_disarmed_and_closed() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, |_| {});
    sim.input(armed(HEAD));
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    let on_pause = sim.input(changed(
        1,
        TaskState::Running,
        paused,
        TransitionCause::Hold,
    ));
    assert_eq!(names(&on_pause), ["lander.disarm_requested"]);

    give_drop(&mut sim, 1);

    let owed = sim.state.outbox();
    let of_the_pr = owed.iter().filter_map(Intent::effect);
    let of_the_pr = of_the_pr.filter(|effect| effect.subject() == Subject::Pr { pr: pr(7) });
    assert_eq!(
        of_the_pr.collect::<Vec<_>>(),
        [Effect::Disarm { pr: pr(7) }, close_effect()]
    );
    let asked = sim.state.landings[0].disarm_requested.clone().unwrap();
    let on_disarm = sim.input(took_out(asked));
    // The head is green, and no pre-check says that its row has ended.
    assert_eq!(landing(&sim), LandingState::Green);
    assert_eq!(on_disarm, []);
}

/// The answer to the close came 2 min after the disarm. It says that no entry
/// outlived the arm, so the poller has nothing more to record (F6-J102).
#[test]
fn the_answer_to_the_close_ends_the_wait_for_an_entry_of_the_arm_that_ended() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, |_| {});
    sim.input(armed(HEAD));
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    sim.input(changed(
        1,
        TaskState::Running,
        paused,
        TransitionCause::Hold,
    ));
    let asked = sim.state.landings[0].disarm_requested.clone().unwrap();
    sim.input(took_out(asked));
    give_drop(&mut sim, 1);
    sim.advance(Span::secs(120));
    let awaits = |sim: &Sim| sim.state.landings[0].awaits_answer(sim.clock);
    let before = awaits(&sim);

    sim.input(closed(None));

    assert_eq!((before, awaits(&sim)), (true, false));
}

fn close_effect() -> Effect {
    Effect::ClosePr {
        task_id: TaskId(1),
        pr: pr(7),
    }
}

fn close_failed(refusals: u32, failing_s: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect: close_effect(),
        refusals,
        failing_s,
        reason: "GitHub answered 403: Must have write access".into(),
    })
}

#[test]
fn a_close_that_github_refuses_is_given_up_with_an_alert_until_somebody_retries() {
    let mut sim = closing();
    assert_eq!(sim.input(close_failed(9, 600)), []);

    let given_up = sim.input(close_failed(12, 1_100));
    let owed_then = closes_owed(&sim);
    sim.input(EventBody::EffectRetried(EffectRetried {
        reason: "the login may write now".into(),
    }));
    let owed_after = closes_owed(&sim);
    let on_close = sim.input(closed(None));

    let alert = on_the_pr(
        AlertKind::EffectFailing,
        &format!(
            "close the pull request of T-1, which has ended (given up at {}; `core effect retry \
             --reason <text>` tries it again): GitHub answered 403: Must have write access",
            sim.clock.0
        ),
    );
    assert_eq!(
        given_up,
        [
            EventBody::EffectGivenUp(EffectGivenUp {
                effect: close_effect()
            }),
            EventBody::AlertRaised(alert.clone()),
        ]
    );
    assert_eq!(owed_then, []);
    assert_eq!(owed_after, [close_of(7, CloseReason::Dropped)]);
    assert_eq!(on_close, [EventBody::AlertCleared(alert)]);
    sim.assert_replays();
}

/// GitHub lets the login read the pull request, and that is all it takes now.
#[test]
fn a_close_that_was_given_up_is_owed_again_once_somebody_closed_the_pull_request() {
    let mut sim = closing();
    sim.input(close_failed(12, 1_100));
    let still_open = poll(&mut sim, |_| {});
    let owed_then = closes_owed(&sim);

    let on_poll = poll(&mut sim, |shown| shown.state = PrState::Closed);

    assert_eq!((still_open, owed_then), (vec![], vec![]));
    assert_eq!(names(&on_poll), ["alert.cleared"]);
    assert_eq!(closes_owed(&sim), [close_of(7, CloseReason::Dropped)]);
    sim.input(closed(None));
    assert_eq!(sim.state.alerts, []);
    assert_eq!(closes_owed(&sim), []);
}

/// GitHub refuses the close of both, and somebody closes one.
#[test]
fn a_close_by_somebody_else_forgets_the_failures_of_that_pull_request_alone() {
    let mut sim = queued_with_a_pr();
    link_another(&mut sim);
    give_drop(&mut sim, 1);
    sim.input(close_failed(12, 1_100));
    let mut of_8 = close_failed(12, 1_100);
    if let EventBody::EffectFailed(failed) = &mut of_8 {
        failed.effect = Effect::ClosePr {
            task_id: TaskId(1),
            pr: pr(8),
        };
    }
    sim.input(of_8);
    assert_eq!(closes_owed(&sim), []);

    poll(&mut sim, |shown| shown.state = PrState::Closed);

    let owed: Vec<u64> = closes_owed(&sim).iter().map(|asked| asked.number).collect();
    assert_eq!(owed, [7]);
}

/// GitHub shows no poll of a pull request that is gone, so its close is what
/// ends the alert.
#[test]
fn the_close_ends_the_alert_on_a_pull_request_that_no_poll_could_read() {
    let mut sim = closing();
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "GitHub answered 502".into(),
    }));
    assert_eq!(sim.state.alerts[0].kind, AlertKind::PrUnreadable);

    sim.input(closed(None));

    assert_eq!(sim.state.alerts, []);
}

#[test]
fn the_request_and_its_read_back_are_stored_as_flow_6_names_them() {
    let stored = |body: EventBody| {
        let kind = body.kind();
        let envelope = body.to_envelope();
        (
            kind,
            envelope.event_type,
            envelope.version,
            envelope.payload,
        )
    };

    assert_eq!(
        stored(EventBody::PrCloseRequested(close_of(
            7,
            CloseReason::FinishedBy
        ))),
        (
            Kind::Decision,
            "pr.close_requested".into(),
            1,
            json!({"task_id": "T-1", "repo": REPO, "number": 7, "head_sha": HEAD,
                "reason": "finished-by"})
        )
    );
    assert_eq!(
        stored(closed(Some("m7"))),
        (
            Kind::Input,
            "pr.closed".into(),
            1,
            json!({"task_id": "T-1", "repo": REPO, "number": 7, "head_sha": HEAD,
                "reason": "dropped", "merge_commit_sha": "m7"})
        )
    );
}
