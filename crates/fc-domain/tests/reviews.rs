//! Flow 6 §3.5, groups 2 and 3: the rejects of a review that count, and the
//! end of a review that nobody needs any more.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::{Value, json};

/// The review of a `ready` core: its `job.created` is event 13.
const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
/// What the id of J-13 adds to each wait of the schedule.
const JITTER: Span = Span::secs(13);

/// A head that is neither `HEAD` nor `HEAD2`.
const HEAD3: &str = "3333333333333333333333333333333333333333";

fn ready() -> Sim {
    Sim::ready_with(config_with_complex(None))
}

fn rejected(at: AttemptRef, reason: RejectReason) -> EventBody {
    EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at,
        reason,
        detail: "no".into(),
    })
}

fn host_rejected(detail: &str) -> EventBody {
    alert(
        AlertKind::HostRejected,
        Subject::Host {
            host_id: "h1".into(),
        },
        detail,
    )
}

/// The alert on the host for `at` is over.
fn reject_over(at: AttemptRef) -> EventBody {
    EventBody::AlertCleared(Alert {
        kind: AlertKind::HostRejected,
        subject: Subject::Host {
            host_id: "h1".into(),
        },
        detail: format!("{at}: worktree-failed"),
    })
}

/// The attempts of J-13 that a pass made.
fn attempts(decisions: &[EventBody]) -> Vec<u32> {
    decisions
        .iter()
        .filter_map(|body| {
            let EventBody::AttemptCreated(created) = body else {
                return None;
            };
            Some(created.at.attempt)
        })
        .collect()
}

/// Has attempts 1 to `n` of J-13 rejected, each as soon as it is placed.
/// Returns the decisions on each reject.
fn reject_in_a_row(sim: &mut Sim, n: u32) -> Vec<Vec<EventBody>> {
    (1..=n)
        .map(|attempt| {
            while sim.state.attempt(at(13, attempt)).is_none() {
                sim.wait(Span::secs(20));
            }
            sim.input(rejected(at(13, attempt), RejectReason::WorktreeFailed))
        })
        .collect()
}

#[test]
fn a_reject_that_counts_waits_5_minutes_and_not_one_tick() {
    let mut sim = ready();
    place_review(&mut sim, head(7, HEAD));
    let until = T0 + Span::mins(5) + JITTER;

    let decisions = sim.input(rejected(J, RejectReason::WorktreeFailed));
    let before = sim.wait(Span(until.0 - T0.0 - 1));
    let after = sim.wait(Span(1));

    assert_eq!(
        decisions,
        vec![
            released(J, ReleaseCause::Rejected),
            host_rejected("J-13/1: worktree-failed"),
            job_held(13, backoff(until)),
        ]
    );
    assert_eq!(attempts(&before), Vec::<u32>::new());
    assert_eq!(attempts(&after), [2]);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn the_fifth_reject_in_a_row_that_counts_fails_the_job_after_3_hours() {
    let mut sim = ready();
    place_review(&mut sim, head(7, HEAD));

    let rejects = reject_in_a_row(&mut sim, 5);
    let failed_at = sim.clock;
    let later = sim.wait(Span::hours(7));

    let held: Vec<&EventBody> = rejects[..4].iter().map(|pass| &pass[2]).collect();
    let starts: Vec<Timestamp> = sim.state.jobs[&JobId(13)]
        .attempts
        .iter()
        .map(|attempt| attempt.created_at)
        .collect();
    let waits = [5, 15, 45, 120].map(|mins| Span::mins(mins) + JITTER);
    let expected: Vec<EventBody> = waits
        .iter()
        .zip(&starts)
        .map(|(wait, start)| job_held(13, backoff(*start + *wait)))
        .collect();
    assert_eq!(held, expected.iter().collect::<Vec<_>>());
    assert_eq!(
        rejects[4],
        vec![
            released(at(13, 5), ReleaseCause::Rejected),
            host_rejected("J-13/5: worktree-failed"),
            job_finished(13, JobOutcome::Failed),
            alert(
                AlertKind::SubjectJobFailed,
                Subject::Job { job_id: JobId(13) },
                "5 rejects in a row that count, the last worktree-failed"
            ),
        ]
    );
    assert!(failed_at - T0 >= Span::mins(185), "{:?}", failed_at - T0);
    assert_eq!(attempts(&later), Vec::<u32>::new());
    assert_eq!(sim.state.jobs[&JobId(13)].attempts.len(), 5);
    // Its waits were known, so none of them was a standstill.
    let idle =
        |body: &EventBody| matches!(body, EventBody::AlertRaised(a) if a.kind == AlertKind::Idle);
    let first_idle = sim.log.iter().find(|event| idle(&event.body));
    assert_eq!(
        first_idle.map(|event| event.recorded_at),
        Some(failed_at + Span::hours(2))
    );
}

#[test]
fn an_accept_ends_the_row_of_rejects_and_leaves_the_backoff_of_deaths() {
    let mut sim = ready();
    place_review(&mut sim, head(7, HEAD));
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));
    let fifth = at(13, 5);
    sim.start(fifth);
    let died_at = sim.clock;

    let on_death = sim.input(death(fifth, Cause::Network));
    sim.wait(Span::mins(6));
    let rejected_at = sim.clock;
    let on_reject = sim.input(rejected(at(13, 6), RejectReason::Other));

    let first_step = Span::mins(5) + JITTER;
    assert_eq!(
        on_death.last(),
        Some(&job_held(13, backoff(died_at + first_step)))
    );
    assert_eq!(
        on_reject,
        vec![
            released(at(13, 6), ReleaseCause::Rejected),
            host_rejected("J-13/6: other"),
            job_held(13, backoff(rejected_at + first_step)),
        ]
    );
}

#[test]
fn a_reject_for_a_reason_of_the_host_never_counts() {
    let mut sim = ready();
    place_review(&mut sim, head(7, HEAD));
    // Four that count come first, so one more of them would end the job.
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));

    let of_the_host = [
        RejectReason::Capacity,
        RejectReason::DiskFull,
        RejectReason::RuntimeUnavailable,
    ];
    for (attempt, reason) in (5..15).zip(of_the_host.into_iter().cycle()) {
        let decisions = sim.input(rejected(at(13, attempt), reason));
        assert_eq!(
            decisions.last(),
            Some(&job_held(13, backoff(sim.clock + Span::secs(15)))),
            "attempt {attempt}"
        );
        assert_eq!(attempts(&sim.wait(Span::secs(15))), [attempt + 1]);
    }
    let last = sim.input(rejected(at(13, 15), RejectReason::Other));

    assert_eq!(last[2], job_finished(13, JobOutcome::Failed));
}

#[test]
fn a_death_before_the_accept_leaves_the_count_of_rejects() {
    let mut sim = ready();
    place_review(&mut sim, head(7, HEAD));
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));

    // The host never answers the `Assign`, and the start deadline ends it.
    let unanswered = sim.wait(Span::mins(10));
    let fifth = sim.input(rejected(at(13, 6), RejectReason::WorktreeFailed));

    assert_eq!(attempts(&unanswered), [6]);
    assert_eq!(fifth[2], job_finished(13, JobOutcome::Failed));
}

#[test]
fn the_row_of_a_task_is_placed_again_after_each_reject_whatever_its_reason() {
    let mut sim = ready();
    sim.input(add_task(1, Priority::P2));

    for attempt in 1..=6 {
        let decisions = sim.input(rejected(at(13, attempt), RejectReason::WorktreeFailed));
        let until = sim.clock + Span::secs(15);
        assert_eq!(
            decisions,
            vec![
                released(at(13, attempt), ReleaseCause::Rejected),
                host_rejected(&format!("J-13/{attempt}: worktree-failed")),
                changed(
                    1,
                    TaskState::Running,
                    queued(Some(until)),
                    TransitionCause::Rejected
                ),
                row_held(1, backoff(until)),
            ]
        );
        sim.wait(Span::secs(15));
    }
}

// ---------- the cancel (flow 6 §3.5, group 3) ----------

/// Places a review and returns its job's first attempt.
fn request(sim: &mut Sim, pr: u64, sha: &str) -> AttemptRef {
    at(place_review(sim, head(pr, sha)).0, 1)
}

/// The row T-1 waits on its pull request 7, which GitHub shows at `HEAD`.
fn with_pull_request_on(config: CoreConfig) -> Sim {
    let mut sim = Sim::ready_with(config);
    sim.input(sample(10, 10, T0));
    let worker = sim.start_task(1);
    sim.input(finish_with_branch(worker, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, None)));
    sim
}

fn with_pull_request() -> Sim {
    with_pull_request_on(config_with_complex(None))
}

/// A review of the head of pull request 7, running.
fn reviewing() -> (Sim, AttemptRef) {
    let mut sim = with_pull_request();
    let review = request(&mut sim, 7, HEAD);
    sim.start(review);
    (sim, review)
}

/// As `reviewing`, by the core's own decision, so that the log replays.
fn reviewing_by_the_core() -> (Sim, AttemptRef) {
    let mut sim = ready();
    let review = reviewed_by_the_core(&mut sim);
    (sim, review)
}

fn new_head() -> EventBody {
    observed(observation(HEAD2, None))
}

fn in_state(state: PrState) -> EventBody {
    let mut seen = observation(HEAD, None);
    seen.state = state;
    observed(seen)
}

fn kill_order(at: AttemptRef) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    })
}

fn cancelled(at: AttemptRef) -> EventBody {
    job_finished(at.job_id.0, JobOutcome::Cancelled)
}

/// The host is asked to remove the job's directories (F6-J31).
fn cleanup_asked(at: AttemptRef) -> EventBody {
    EventBody::CleanupRequested(CleanupRequested {
        of: CleanupOf::Job(at.job_id),
        host_id: "h1".into(),
        paths: vec![],
    })
}

fn job_state(sim: &Sim, at: AttemptRef) -> Option<JobState> {
    sim.state.jobs.get(&at.job_id).map(|job| job.state)
}

/// How many times the log has `body`.
fn times(sim: &Sim, body: &EventBody) -> usize {
    sim.log.iter().filter(|event| event.body == *body).count()
}

fn pass() -> Value {
    json!({
        "schema": "review/1",
        "kind": "review",
        "payload": {"verdict": "pass", "summary": "nothing to change"},
        "brief_final": brief_final()
    })
}

#[test]
fn a_new_head_cancels_the_running_review_of_the_old_one_with_one_order() {
    let (mut sim, review) = reviewing_by_the_core();

    let on_new_head = sim.input(new_head());
    let again = sim.input(observed(observation(HEAD2, Some(Conclusion::Success))));
    let on_death = sim.input(death(review, Cause::Cancelled));

    assert_eq!(on_new_head, vec![kill_order(review)]);
    assert!(!again.contains(&kill_order(review)), "{again:?}");
    assert_eq!(
        on_death,
        vec![
            classified(review, Cause::Cancelled, AttestedBy::Core, false),
            released(review, ReleaseCause::Dead),
            cancelled(review),
            cleanup_asked(review),
            revoke_ordered(review),
        ]
    );
    assert_eq!(job_state(&sim, review), Some(JobState::Cancelled));
    // Nobody attested the new head (F6-J100).
    let kinds: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(kinds, [AlertKind::PrRefused]);
    sim.assert_replays();
}

#[test]
fn a_review_that_waits_ends_with_its_pull_request_and_is_never_launched() {
    for ended in [PrState::Closed, PrState::Merged] {
        let mut sim = with_pull_request();
        sim.input(EventBody::StopSet(StopSet {
            scope: StopScope::Hard,
            until: T0 + Span::mins(5),
            reason: "maintenance".into(),
        }));
        let review = request(&mut sim, 7, HEAD);

        let decisions = sim.input(in_state(ended));
        sim.wait(Span::mins(6));

        assert!(decisions.contains(&cancelled(review)), "{decisions:?}");
        assert_eq!(sim.state.attempt(review), None);
    }
}

#[test]
fn a_cancelled_review_whose_host_is_lost_ends_without_a_second_attempt() {
    let (mut sim, review) = reviewing();
    sim.input(new_head());

    sim.advance(Span::secs(30)).tick();
    let lost = sim.advance(Span::secs(570)).tick();
    sim.input(register("h1", 16, &[]));

    assert_eq!(
        lost[1..4],
        [
            classified(review, Cause::HostLost, AttestedBy::Core, false),
            released(review, ReleaseCause::Dead),
            cancelled(review),
        ]
    );
    assert_eq!(sim.state.attempt(at(review.job_id.0, 2)), None);
}

#[test]
fn a_verdict_that_comes_before_the_death_of_a_cancelled_review_is_kept() {
    let (mut sim, review) = reviewing();
    sim.input(new_head());

    let on_result = sim.input(result(review, pass(), None));
    let on_death = sim.input(death(review, Cause::Cancelled));

    let names: Vec<&str> = on_result.iter().map(EventBody::type_name).collect();
    assert_eq!(
        names,
        [
            "result.applied",
            "judgment.recorded",
            "reservation.released",
            "job.finished",
            "cleanup.requested",
            "token.revoke_ordered"
        ]
    );
    assert_eq!(job_state(&sim, review), Some(JobState::Succeeded));
    assert_eq!(on_death, vec![]);
}

#[test]
fn a_review_in_backoff_whose_head_moved_ends_at_once() {
    let mut after_a_death = reviewing();
    after_a_death
        .0
        .input(death(after_a_death.1, Cause::Network));
    let mut sim = with_pull_request();
    let review = request(&mut sim, 7, HEAD);
    sim.input(rejected(review, RejectReason::WorktreeFailed));

    // A host that rejected the attempt holds nothing to remove. Its alert was
    // about that head.
    let after = vec![cleanup_asked(after_a_death.1)];
    let after_a_reject = vec![reject_over(review)];
    for ((mut sim, review), after) in [(after_a_death, after), ((sim, review), after_a_reject)] {
        assert_eq!(job_state(&sim, review), Some(JobState::Active));

        let decisions = sim.input(new_head());

        assert_eq!(decisions, [vec![cancelled(review)], after].concat());
        sim.wait(Span::mins(10));
        assert_eq!(sim.state.attempt(at(review.job_id.0, 2)), None);
    }
}

#[test]
fn a_restart_of_the_core_between_the_order_and_the_death_owes_the_same_kill() {
    let (mut sim, review) = reviewing_by_the_core();
    sim.input(new_head());
    let owed = Intent::Kill {
        at: review,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    };

    let on_boot = sim.boot(config_with_complex(None));
    let outbox = sim.state.outbox();
    let on_register = sim.input(register("h1", 16, &[review]));

    assert!(!on_boot.contains(&kill_order(review)), "{on_boot:?}");
    assert!(outbox.contains(&owed), "{outbox:?}");
    // The daemon kills what it reports running, and the job ends with it.
    assert_eq!(
        on_register[1..4],
        [
            classified(review, Cause::CoreRestart, AttestedBy::Core, false),
            released(review, ReleaseCause::Dead),
            cancelled(review),
        ]
    );
    assert_eq!(times(&sim, &kill_order(review)), 1);
    assert_eq!(sim.state.attempt(at(review.job_id.0, 2)), None);
    sim.assert_replays();
}

#[test]
fn every_end_of_a_cancelled_run_ends_the_job_and_raises_nothing() {
    let causes = [
        (Cause::Network, Cause::Network),
        (Cause::InvalidResult, Cause::InvalidResult),
        (Cause::BudgetExceeded, Cause::BudgetExceeded),
        // One the core did not order: `unknown`, which counts.
        (Cause::CoreRestart, Cause::Unknown),
    ];
    for (reported, cause) in causes {
        let (mut sim, first) = reviewing();
        // Two counted deaths first, so that a third would fail the job.
        sim.input(death(first, Cause::InvalidResult));
        let second = at(first.job_id.0, 2);
        sim.start(second);
        sim.input(death(second, Cause::InvalidResult));
        let third = at(first.job_id.0, 3);
        sim.start(third);
        assert_eq!(sim.input(new_head()), vec![kill_order(third)]);

        let decisions = sim.input(death(third, reported));

        assert_eq!(
            decisions,
            vec![
                classified(third, cause, AttestedBy::Daemon, cause.counts()),
                released(third, ReleaseCause::Dead),
                cancelled(third),
                cleanup_asked(third),
                revoke_ordered(third),
            ]
        );
        assert_eq!(sim.state.alerts, vec![]);
    }
}

#[test]
fn a_cancelled_review_whose_placement_fails_the_fifth_time_is_cancelled_and_not_failed() {
    let mut sim = with_pull_request();
    let review = request(&mut sim, 7, HEAD);
    let job = review.job_id.0;
    for attempt in 1..=4 {
        while sim.state.attempt(at(job, attempt)).is_none() {
            sim.wait(Span::secs(20));
        }
        sim.input(rejected(at(job, attempt), RejectReason::WorktreeFailed));
    }
    sim.wait(Span::mins(121));
    let fifth = at(job, 5);
    sim.input(minted(fifth));
    let mut on_new_head = vec![kill_order(fifth)];
    on_new_head.extend((1..=4).map(|attempt| reject_over(at(job, attempt))));
    assert_eq!(sim.input(new_head()), on_new_head);

    let decisions = sim.input(rejected(fifth, RejectReason::WorktreeFailed));

    assert_eq!(
        decisions[..3],
        [
            released(fifth, ReleaseCause::Rejected),
            host_rejected(&format!("{fifth}: worktree-failed")),
            cancelled(fifth),
        ]
    );
    assert_eq!(
        decisions[3..],
        [revoke_ordered(fifth), reject_over(fifth)],
        "no `subject-job-failed`"
    );
}

/// Without a token no `Assign` went out. A `Kill` would reach a host that
/// does not know the attempt, and the `Assign` after it would start the run.
#[test]
fn a_review_with_no_token_yet_ends_without_a_kill_and_is_never_assigned() {
    let mut sim = with_pull_request();
    let review = request(&mut sim, 7, HEAD);

    let decisions = sim.input(new_head());
    let owed = sim.state.outbox();
    let late_token = sim.input(minted(review));

    assert_eq!(
        decisions,
        vec![
            classified(review, Cause::Cancelled, AttestedBy::Core, false),
            released(review, ReleaseCause::Dead),
            cancelled(review),
            cleanup_asked(review),
        ]
    );
    let of_the_review =
        |intent: &Intent| matches!(intent, Intent::Assign { .. } | Intent::Kill { .. });
    assert!(!owed.iter().any(of_the_review), "{owed:?}");
    assert_eq!(late_token, vec![revoke_ordered(review)]);
}

#[test]
fn an_assigned_review_gets_its_assign_before_its_kill() {
    let mut sim = with_pull_request();
    let review = request(&mut sim, 7, HEAD);
    sim.input(minted(review));

    let decisions = sim.input(new_head());

    assert_eq!(decisions, vec![kill_order(review)]);
    assert_eq!(sim.attempt_state(review), AttemptState::Assigned);
    let host_id: HostId = "h1".into();
    let sent: Vec<Intent> = sim
        .state
        .outbox()
        .into_iter()
        .filter(|intent| intent.effect().is_none())
        .collect();
    assert_eq!(
        sent,
        vec![
            Intent::Assign {
                at: review,
                host_id: host_id.clone(),
            },
            Intent::Kill {
                at: review,
                host_id,
                reason: KillReason::Cancelled,
            },
        ]
    );
}

/// Flow 5 §7.2: the cause of the death waits for the usage feed. Nothing is
/// left to kill.
#[test]
fn a_review_that_is_dead_already_gets_no_order_and_ends_when_its_death_is_classified() {
    let mut sim = with_pull_request_on(config_with_complex(Some(POOL)));
    let review = request(&mut sim, 7, HEAD);
    sim.start(review);
    assert_eq!(sim.input(death(review, Cause::Unknown)), vec![]);

    let on_new_head = sim.input(new_head());
    sim.advance(Span::secs(10));
    let on_sample = sim.input(sample(10, 10, sim.clock));

    assert_eq!(on_new_head, vec![]);
    assert_eq!(
        on_sample[..3],
        [
            classified(review, Cause::Unknown, AttestedBy::FeedCheck, true),
            released(review, ReleaseCause::Dead),
            cancelled(review),
        ]
    );
}

#[test]
fn a_run_that_is_being_killed_for_another_reason_gets_no_second_order() {
    let (mut sim, review) = reviewing();
    let hung = sim.wait(Span::mins(20));
    assert_eq!(
        hung[0],
        EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: review,
            host_id: "h1".into(),
            reason: KillReason::HungIdle,
        })
    );

    let on_new_head = sim.input(new_head());
    let on_death = sim.input(death(review, Cause::Unknown));

    assert_eq!(on_new_head, vec![]);
    assert_eq!(on_death[2], cancelled(review));
}

/// The pull request of a `running` row that a worker takes up again.
#[test]
fn a_review_ends_with_the_row_and_with_a_merge_that_leaves_the_row_running() {
    let decided = worker_payload(&json!({
        "outcome": "finish-needs-decision",
        "needs_decision": "D-1"
    }));
    let by_the_merge = |_: AttemptRef| in_state(PrState::Merged);
    let by_the_row = |worker: AttemptRef| result(worker, decided.clone(), None);
    let ends: [&dyn Fn(AttemptRef) -> EventBody; 2] = [&by_the_merge, &by_the_row];
    for end in ends {
        let (mut sim, review) = reviewing();
        sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
        sim.input(EventBody::TaskUnstuck(TaskUnstuck {
            task_id: TaskId(1),
            reason: "red PR".into(),
        }));
        let worker = sim.current(1);
        sim.start(worker);
        assert_eq!(times(&sim, &kill_order(review)), 0);

        let decisions = sim.input(end(worker));

        assert!(decisions.contains(&kill_order(review)), "{decisions:?}");
    }
}

#[test]
fn a_head_that_was_on_record_before_the_review_does_not_cancel_it() {
    let mut sim = with_pull_request();
    // The worker pushed `HEAD2`, and no poll has shown it yet.
    let review = request(&mut sim, 7, HEAD2);
    sim.start(review);

    let same_head = sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    let its_own = sim.input(new_head());
    let next = sim.input(observed(observation(HEAD, None)));

    for decisions in [&same_head, &its_own] {
        assert!(!decisions.contains(&kill_order(review)), "{decisions:?}");
    }
    assert!(next.contains(&kill_order(review)), "{next:?}");
}

#[test]
fn a_head_that_comes_back_does_not_take_the_order_back_and_gets_a_new_review() {
    let (mut sim, review) = reviewing();
    sim.input(new_head());

    let back = sim.input(observed(observation(HEAD, None)));
    let lost = {
        sim.advance(Span::secs(30)).tick();
        sim.advance(Span::secs(570)).tick()
    };
    sim.input(register("h1", 16, &[]));
    let second = request(&mut sim, 7, HEAD);
    sim.start(second);
    let same_head = sim.input(observed(observation(HEAD, Some(Conclusion::Success))));

    assert_eq!(back, vec![]);
    assert!(lost.contains(&cancelled(review)), "{lost:?}");
    assert!(!same_head.contains(&kill_order(second)), "{same_head:?}");
    assert_eq!(job_state(&sim, second), Some(JobState::Active));
}

#[test]
fn of_two_reviews_of_one_pull_request_only_that_of_the_old_head_is_cancelled() {
    let (mut sim, old) = reviewing();
    let new = request(&mut sim, 7, HEAD2);
    sim.start(new);

    let decisions = sim.input(new_head());
    let both_old = sim.input(observed(observation(HEAD3, None)));

    assert_eq!(decisions, vec![kill_order(old)]);
    assert_eq!(both_old, vec![kill_order(new)]);
}

#[test]
fn a_review_of_a_pull_request_that_the_core_does_not_track_runs_on() {
    let mut sim = with_pull_request();
    let of_another = request(&mut sim, 8, HEAD);
    sim.start(of_another);
    let mut elsewhere = observation(HEAD2, None);
    elsewhere.pr = 8;

    let decisions = [
        sim.input(observed(elsewhere)),
        sim.input(new_head()),
        sim.input(in_state(PrState::Closed)),
    ]
    .concat();

    assert!(
        !decisions.contains(&kill_order(of_another)),
        "{decisions:?}"
    );
    assert_eq!(job_state(&sim, of_another), Some(JobState::Active));
}

/// The link names the head that the worker pushed. Only GitHub's own word
/// shows that a review from before it is of another head.
#[test]
fn a_review_from_before_the_link_is_judged_by_the_first_observation() {
    for (reviewed, is_cancelled) in [(HEAD, false), (HEAD2, true)] {
        let mut sim = Sim::ready_with(config_with_complex(None));
        let worker = sim.start_task(1);
        let review = request(&mut sim, 7, reviewed);
        sim.start(review);
        sim.input(finish_with_branch(worker, HEAD));

        let on_link = sim.input(pr_opened(7, HEAD));
        let on_poll = sim.input(observed(observation(HEAD, None)));

        assert!(!on_link.contains(&kill_order(review)), "{on_link:?}");
        assert_eq!(on_poll.contains(&kill_order(review)), is_cancelled);
    }
}

/// Only a review ends with an order that something else overtook. The job of
/// a row would leave the row `running` with no job.
#[test]
fn the_row_of_a_task_whose_killed_run_dies_of_another_cause_is_relaunched() {
    let mut sim = ready();
    let worker = sim.start_task(1);
    sim.input(kill_order(worker));

    let decisions = sim.input(death(worker, Cause::Network));

    let ended = |body: &EventBody| matches!(body, EventBody::JobFinished(_));
    assert!(!decisions.iter().any(ended), "{decisions:?}");
    assert_eq!(job_state(&sim, worker), Some(JobState::Active));
    assert_ne!(sim.task_state(1), TaskState::Running);
}
