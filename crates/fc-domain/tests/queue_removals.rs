//! Flow 6 §5: a head that the merge queue takes out between two polls. No poll
//! shows its entry, and GitHub names the removal (F6-J120).

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::LandingRecord;
use fc_domain::*;

fn removed(at: &str, reason: &str) -> LastRemoval {
    LastRemoval::Removed {
        at: at.into(),
        reason: reason.into(),
    }
}

/// PR 7 at `sha` with its checks green, out of the queue and with auto-merge
/// off. That is what GitHub shows once the queue let go of it.
fn out(sha: &str, last_removal: LastRemoval) -> PrObserved {
    PrObserved {
        merge_state: MergeState::Clean,
        last_removal,
        ..observation(sha, Some(Conclusion::Success))
    }
}

fn queued(last_removal: LastRemoval) -> PrObserved {
    PrObserved {
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
            commit_sha: None,
        }),
        ..out(HEAD, last_removal)
    }
}

/// The head waits for its entry with auto-merge on. GitHub does not say whether
/// it could merge it, so no wait for the queue ends (F6-J90).
fn waiting(last_removal: LastRemoval) -> PrObserved {
    PrObserved {
        auto_merge: true,
        merge_state: MergeState::Unknown,
        ..out(HEAD, last_removal)
    }
}

/// The same head, and GitHub could merge it.
fn passed_over() -> PrObserved {
    PrObserved {
        merge_state: MergeState::Clean,
        ..waiting(LastRemoval::Never)
    }
}

/// Records what a poll a minute later shows.
fn poll(sim: &mut Sim, seen: PrObserved) -> Vec<EventBody> {
    let mut decisions = sim.wait(Span::mins(1));
    decisions.extend(sim.input(observed(PrObserved {
        observed_at: sim.clock,
        ..seen
    })));
    decisions
}

fn arm_requested(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

fn disarm(reason: DisarmReason) -> LanderDisarm {
    LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason,
    }
}

fn queue_failed(sha: &str) -> Alert {
    queue_failed_and(sha, TAKEN_OUT)
}

fn queue_failed_and(sha: &str, why: &str) -> Alert {
    Alert {
        kind: AlertKind::PrQueueFailed,
        subject: Subject::Pr { pr: pr(7) },
        detail: left(sha, 0, why),
    }
}

fn record(sim: &Sim) -> &LandingRecord {
    sim.state.landing(&pr(7)).expect("PR 7 has a record")
}

/// PR 7, whose head the core armed. GitHub said `before` of its last removal in
/// the answer before the arm.
fn armed_after(before: LastRemoval) -> Sim {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    assert_eq!(poll(&mut sim, out(HEAD, before)), [arm_requested(HEAD)]);
    sim.input(armed(HEAD));
    sim
}

fn stop() -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "release freeze".into(),
    })
}

fn stop_ends() -> EventBody {
    EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    })
}

/// A landing STOP of some seconds: the disarm took an entry of the core out,
/// and the head is armed again. No poll came in between. Before the arm GitHub
/// said `before` of the last removal.
fn stopped_and_armed_again(before: LastRemoval) -> Sim {
    let mut sim = armed_after(before);
    sim.input(stop());
    sim.input(EventBody::LanderDisarmed(disarm(DisarmReason::LandingStop)));
    assert_eq!(sim.input(stop_ends()), [arm_requested(HEAD)]);
    sim.input(armed(HEAD));
    sim
}

/// Issue 109. The core armed such a head again at every poll, with no end and
/// no alert. The words are those that GitHub gave on 12 public repositories,
/// one that it never gave, and none.
#[test]
fn a_head_that_the_queue_took_out_between_two_polls_has_failed_there() {
    for reason in [
        "failed_checks",
        "checks_timed_out",
        "merge_conflict",
        "invalid_merge_commit",
        "stack_invalidated",
        "manual",
        "queue_cleared",
        "a_new_word",
        "",
    ] {
        let mut sim = armed_after(LastRemoval::Never);

        let first = poll(&mut sim, out(HEAD, removed("01:19:03Z", reason)));
        let second = poll(&mut sim, out(HEAD, removed("01:19:03Z", reason)));

        assert_eq!(
            (first, second),
            (vec![EventBody::AlertRaised(queue_failed(HEAD))], vec![]),
            "{reason}"
        );
        assert_eq!(record(&sim).state, LandingState::QueueFailed);
        assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
        sim.assert_replays();
    }
}

/// The entry can fail before the core has read its own arm back.
#[test]
fn a_head_that_fails_before_its_arm_is_read_back_has_failed_too() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    poll(&mut sim, out(HEAD, LastRemoval::Never));

    let failed = poll(&mut sim, out(HEAD, removed("01:19:03Z", "failed_checks")));

    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// GitHub can name the merge a moment before it shows the PR as merged.
#[test]
fn a_head_that_the_queue_merged_is_not_armed_again_and_did_not_fail() {
    let mut sim = armed_after(LastRemoval::Never);
    poll(&mut sim, queued(LastRemoval::Never));

    let leaves = poll(&mut sim, out(HEAD, removed("01:19:03Z", "merged")));
    let state = record(&sim).state;
    let merged = poll(
        &mut sim,
        PrObserved {
            state: PrState::Merged,
            merge_commit_sha: Some(HEAD2.into()),
            ..out(HEAD, removed("01:19:03Z", "merged"))
        },
    );

    assert_eq!((leaves, state), (vec![], LandingState::Queued));
    assert_eq!(names(&merged), ["task.state_changed", "cleanup.requested"]);
}

/// The queue failed the head before this one. That removal is on the PR when
/// the new head comes, and it stays there.
#[test]
fn a_removal_of_an_earlier_head_says_nothing_of_the_new_one() {
    let old = || removed("01:19:03Z", "failed_checks");
    let mut sim = armed_after(LastRemoval::Never);
    poll(&mut sim, out(HEAD, old()));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed in the queue".into(),
    }));
    let worker = sim.current(1);
    sim.start_from(worker, HEAD);
    sim.input(finish_with_branch(worker, HEAD2));

    let shown = poll(&mut sim, out(HEAD2, old()));
    sim.input(armed(HEAD2));
    let waits = poll(&mut sim, out(HEAD2, old()));
    let failed = poll(&mut sim, out(HEAD2, removed("02:40:10Z", "failed_checks")));

    assert_eq!(
        shown,
        [
            arm_requested(HEAD2),
            EventBody::AlertCleared(queue_failed_and(
                HEAD,
                &format!("none starts, because the current attempt attested {HEAD2}")
            ))
        ]
    );
    // GitHub dropped the arm, and nothing says that the queue did it.
    assert_eq!(waits, [arm_requested(HEAD2)]);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD2))]);
}

/// GitHub lags behind a push: the removal of the old head comes one answer
/// after the new head. The new one is not armed yet.
#[test]
fn a_removal_of_an_earlier_head_that_github_names_late_says_nothing_of_the_new_one() {
    let late = || removed("01:19:03Z", "failed_checks");
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    let pending = PrObserved {
        last_removal: LastRemoval::Never,
        ..observation(HEAD, None)
    };
    poll(&mut sim, pending.clone());

    let named = poll(
        &mut sim,
        PrObserved {
            last_removal: late(),
            ..pending
        },
    );
    let ready = poll(&mut sim, out(HEAD, late()));
    sim.input(armed(HEAD));
    let still = poll(&mut sim, waiting(late()));

    assert_eq!(named, []);
    assert_eq!(ready, [arm_requested(HEAD)]);
    assert_eq!(still, []);
    assert_eq!(record(&sim).state, LandingState::Armed);
}

/// The core took its own entry out for a landing STOP of some seconds, and the
/// head is armed again when GitHub first names that removal. For 2 min after
/// an arm ended no removal counts (F6-J111). The next one does.
#[test]
fn a_removal_by_the_cores_own_disarm_is_no_failure_and_a_later_one_is() {
    let own = || removed("01:19:03Z", "manual");
    let mut sim = stopped_and_armed_again(LastRemoval::Never);

    let named = poll(&mut sim, waiting(own()));
    let settled = poll(&mut sim, waiting(own()));
    let state = record(&sim).state;
    let failed = poll(&mut sim, out(HEAD, removed("01:23:10Z", "failed_checks")));

    assert_eq!((named, settled), (vec![], vec![]));
    assert_eq!(state, LandingState::Armed);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// GitHub does not say for a while whether the core's disarm took an entry
/// out. The first removal that it names then can be that one.
#[test]
fn a_removal_that_github_did_not_say_after_a_disarm_is_no_failure_later() {
    let mut sim = stopped_and_armed_again(LastRemoval::Never);
    for _ in 0..2 {
        poll(&mut sim, waiting(LastRemoval::Unknown));
    }
    assert_eq!(record(&sim).arm_ended, None);

    let named = poll(&mut sim, waiting(removed("01:19:03Z", "manual")));
    let failed = poll(&mut sim, out(HEAD, removed("01:23:10Z", "failed_checks")));

    assert_eq!(named, []);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

// ---------- answers that are older than the last one ----------

/// An answer can come from a copy of GitHub's data that lags behind. It names
/// an older removal, or none, and the next answer names the known one again.
#[test]
fn an_old_answer_names_no_new_removal() {
    let known = || removed("01:19:03Z", "failed_checks");
    let mut sim = armed_after(known());

    let older = [
        LastRemoval::Never,
        removed("00:40:12Z", "merge_conflict"),
        known(),
    ]
    .map(|answer| poll(&mut sim, waiting(answer)));
    let state = record(&sim).state;
    let failed = poll(&mut sim, out(HEAD, removed("01:23:10Z", "failed_checks")));

    assert_eq!(older, [const { vec![] }; 3]);
    assert_eq!(state, LandingState::Armed);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// The first answer about a new head lags behind, and does not name the
/// removal of the head before it.
#[test]
fn an_old_first_answer_about_a_head_lets_no_earlier_removal_count() {
    let of_the_old_head = || removed("01:19:03Z", "failed_checks");
    let mut sim = armed_after(LastRemoval::Never);
    poll(&mut sim, out(HEAD, of_the_old_head()));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed in the queue".into(),
    }));
    let worker = sim.current(1);
    sim.start_from(worker, HEAD);
    sim.input(finish_with_branch(worker, HEAD2));
    poll(&mut sim, out(HEAD2, LastRemoval::Never));
    sim.input(armed(HEAD2));

    let named = poll(
        &mut sim,
        PrObserved {
            auto_merge: true,
            ..out(HEAD2, of_the_old_head())
        },
    );
    let failed = poll(&mut sim, out(HEAD2, removed("02:40:10Z", "failed_checks")));

    assert_eq!(named, []);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD2))]);
}

/// Each answer in the 2 min after the core's disarm lags behind it.
#[test]
fn an_old_answer_after_a_disarm_does_not_say_that_the_core_took_nothing_out() {
    let mut sim = stopped_and_armed_again(removed("01:19:03Z", "failed_checks"));
    for _ in 0..2 {
        poll(&mut sim, waiting(LastRemoval::Never));
    }
    assert_eq!(record(&sim).arm_ended, None);

    let named = poll(&mut sim, waiting(removed("01:40:00Z", "manual")));
    let failed = poll(&mut sim, out(HEAD, removed("01:44:10Z", "failed_checks")));

    assert_eq!(named, []);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// A core of before F6-J120 recorded no removal. The first one that a poll
/// names can be an old one.
#[test]
fn the_first_removal_that_github_names_says_nothing_and_the_next_one_does() {
    let mut sim = armed_after(LastRemoval::Unknown);

    let first = poll(&mut sim, out(HEAD, removed("01:19:03Z", "failed_checks")));
    sim.input(armed(HEAD));
    let next = poll(&mut sim, out(HEAD, removed("01:21:40Z", "failed_checks")));

    assert_eq!(first, [arm_requested(HEAD)]);
    assert_eq!(next, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// Without a disarm of the core nothing went unsaid that the next answer does
/// not name.
#[test]
fn an_answer_that_does_not_say_it_hides_no_failure() {
    let mut sim = armed_after(removed("01:19:03Z", "failed_checks"));

    let silent = poll(&mut sim, out(HEAD, LastRemoval::Unknown));
    sim.input(armed(HEAD));
    let named = poll(&mut sim, out(HEAD, removed("01:21:40Z", "failed_checks")));

    assert_eq!(silent, [arm_requested(HEAD)]);
    assert_eq!(named, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// A person queued the head during a STOP, and the queue failed it. The core
/// has no arm there, so it finds out for itself after the STOP.
#[test]
fn a_removal_of_an_entry_that_the_core_did_not_make_is_no_failure() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(stop());
    poll(&mut sim, out(HEAD, LastRemoval::Never));

    let failed = poll(&mut sim, out(HEAD, removed("01:19:03Z", "failed_checks")));
    let after = sim.input(stop_ends());

    assert_eq!(failed, []);
    assert_eq!(after, [arm_requested(HEAD)]);
}

/// GitHub passed over two arms and queues the third one at the end of its
/// wait. The disarm takes that entry out, and a poll in between names it. The
/// two arms stay counted.
#[test]
fn a_removal_during_a_disarm_leaves_the_arms_that_github_passed_over() {
    let mut sim = armed_after(LastRemoval::Never);
    for arms in 1..=2 {
        for _ in 0..3 {
            poll(&mut sim, passed_over());
        }
        assert_eq!(record(&sim).unqueued_arms, arms);
        if arms == 1 {
            sim.input(EventBody::LanderDisarmed(disarm(DisarmReason::NotQueued)));
            sim.input(armed(HEAD));
        }
    }

    let named = poll(&mut sim, out(HEAD, removed("01:19:03Z", "manual")));
    let during = record(&sim).unqueued_arms;
    let off = sim.input(EventBody::LanderDisarmed(disarm(DisarmReason::NotQueued)));

    assert_eq!((named, during), (vec![], 2));
    assert_eq!(off, [arm_requested(HEAD)]);
    assert_eq!(record(&sim).unqueued_arms, 2);
}

/// GitHub passed over three arms, so `pr-not-queued` stands and the next arm
/// waits for half an hour. The queue takes that one and fails it between two
/// polls: the alert that says so replaces the first.
#[test]
fn a_failure_in_the_queue_replaces_the_alert_after_three_arms_in_vain() {
    let mut sim = armed_after(LastRemoval::Never);
    for _ in 0..3 {
        for _ in 0..3 {
            poll(&mut sim, passed_over());
        }
        sim.input(EventBody::LanderDisarmed(disarm(DisarmReason::NotQueued)));
        sim.input(armed(HEAD));
    }
    for _ in 0..3 {
        poll(&mut sim, passed_over());
    }
    let stands = sim.state.alerts.clone();

    let failed = poll(&mut sim, out(HEAD, removed("01:19:03Z", "failed_checks")));

    let kinds: Vec<AlertKind> = stands.iter().map(|alert| alert.kind).collect();
    assert_eq!(kinds, [AlertKind::PrNotQueued]);
    assert_eq!(
        failed,
        [
            EventBody::AlertCleared(stands[0].clone()),
            EventBody::AlertRaised(queue_failed(HEAD)),
        ]
    );
    assert_eq!(record(&sim).unqueued_arms, 0);
}

/// Whoever queued the head again stands behind it, and the queue decides anew.
#[test]
fn a_head_that_is_queued_again_after_a_failure_has_no_alert_until_it_fails_again() {
    let first = || removed("01:19:03Z", "failed_checks");
    let mut sim = armed_after(LastRemoval::Never);
    poll(&mut sim, out(HEAD, first()));

    let again = poll(&mut sim, queued(first()));
    let failed = poll(&mut sim, out(HEAD, removed("01:40:00Z", "failed_checks")));

    assert_eq!(again, [EventBody::AlertCleared(queue_failed(HEAD))]);
    assert_eq!(failed, [EventBody::AlertRaised(queue_failed(HEAD))]);
}

/// The poller records an answer that does not repeat the last one. GitHub can
/// leave out the merge state and the last removal (F6-J121).
#[test]
fn an_answer_is_news_when_it_says_something_that_the_last_one_did_not() {
    let failed = || removed("01:19:03Z", "failed_checks");
    let last = out(HEAD, failed());
    let later = |merge_state, last_removal| PrObserved {
        merge_state,
        last_removal,
        observed_at: T0 + Span::mins(1),
        ..last.clone()
    };
    let (clean, unsaid) = (MergeState::Clean, MergeState::Unknown);

    for less in [
        later(clean, failed()),
        later(unsaid, failed()),
        later(clean, LastRemoval::Unknown),
        later(unsaid, LastRemoval::Unknown),
    ] {
        assert!(less.repeats(&last), "{less:?}");
    }
    for news in [
        later(MergeState::Blocked, failed()),
        later(clean, removed("01:21:40Z", "failed_checks")),
        PrObserved {
            auto_merge: true,
            ..later(unsaid, LastRemoval::Unknown)
        },
    ] {
        assert!(!news.repeats(&last), "{news:?}");
    }
    let said_again = later(clean, failed());
    assert!(!said_again.repeats(&later(unsaid, failed())));
    assert!(!said_again.repeats(&later(clean, LastRemoval::Unknown)));
}
