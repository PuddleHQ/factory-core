//! Flow 6 §5: a landing STOP takes out every head that the core armed, and the
//! head is armed again when the STOP ends (F6-J110 to J112).

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::LandingRecord;
use fc_domain::*;

const GREEN: Option<Conclusion> = Some(Conclusion::Success);

fn record(sim: &Sim) -> &LandingRecord {
    sim.state.landing(&pr(7)).unwrap()
}

/// `HEAD` with its checks green, auto-merge off and in no queue.
fn free() -> PrObserved {
    PrObserved {
        merge_state: MergeState::Clean,
        ..observation(HEAD, GREEN)
    }
}

/// Auto-merge is on, and GitHub waits for something.
fn waiting() -> PrObserved {
    PrObserved {
        auto_merge: true,
        merge_state: MergeState::Blocked,
        ..free()
    }
}

/// The queue turned auto-merge off.
fn queued() -> PrObserved {
    PrObserved {
        queue_entry: Some(QueueEntry {
            state: "AWAITING_CHECKS".into(),
            enqueued_at: None,
            commit_sha: None,
        }),
        ..free()
    }
}

fn merged() -> PrObserved {
    PrObserved {
        state: PrState::Merged,
        merge_commit_sha: Some("d".repeat(40)),
        ..free()
    }
}

/// Records what a poll at the clock of `sim` shows, 30 s after the last event.
fn poll(sim: &mut Sim, seen: PrObserved) -> Vec<EventBody> {
    let mut decisions = sim.wait(Span::secs(30));
    let observed_at = sim.clock;
    decisions.extend(sim.input(observed(PrObserved {
        observed_at,
        ..seen
    })));
    decisions
}

fn stop_until(scope: StopScope, until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope,
        until,
        reason: "release freeze".into(),
    })
}

fn stop() -> EventBody {
    stop_until(StopScope::Landing, T0 + Span::hours(9))
}

fn stop_ends() -> EventBody {
    EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    })
}

fn arm_requested() -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    })
}

fn disarm(reason: DisarmReason) -> LanderDisarm {
    LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason,
    }
}

fn disarm_requested(reason: DisarmReason) -> EventBody {
    EventBody::LanderDisarmRequested(disarm(reason))
}

fn taken_out() -> Vec<EventBody> {
    vec![disarm_requested(DisarmReason::LandingStop)]
}

fn disarmed() -> EventBody {
    took_out(disarm(DisarmReason::LandingStop))
}

fn owes_the_disarm(sim: &Sim) -> bool {
    let is_disarm = |intent: &Intent| matches!(intent, Intent::Disarm { .. });
    sim.state.outbox().iter().any(is_disarm)
}

/// PR 7 at `HEAD`, which the core armed, as a poll then shows it.
fn armed_and(seen: PrObserved) -> Sim {
    let mut sim = landing_on(&["ci"]);
    assert_eq!(poll(&mut sim, free()), [arm_requested()]);
    sim.input(armed(HEAD));
    assert_eq!(poll(&mut sim, seen), []);
    sim
}

#[test]
fn a_landing_stop_takes_an_armed_or_queued_head_out_and_it_lands_after_the_stop() {
    for (seen, was) in [
        (waiting(), LandingState::Armed),
        (queued(), LandingState::Queued),
    ] {
        let mut sim = armed_and(seen);
        assert_eq!(record(&sim).state, was);

        let on_stop = sim.input(stop());
        sim.wait(Span::secs(5));
        let on_read_back = sim.input(disarmed());
        let under_the_stop = [
            poll(&mut sim, free()),
            sim.wait(Span::hours(1)),
            poll(&mut sim, free()),
        ];
        let rests = record(&sim).state;
        let on_end = sim.input(stop_ends());
        sim.input(armed(HEAD));
        let entry = poll(&mut sim, queued());
        poll(&mut sim, merged());

        assert_eq!(on_stop, taken_out(), "{was:?}");
        assert_eq!(on_read_back, []);
        assert_eq!(under_the_stop.concat(), []);
        assert_eq!(rests, LandingState::Green);
        assert_eq!(on_end, [arm_requested()]);
        assert_eq!(entry, []);
        assert!(sim.task_state(1).is_terminal());
        assert_eq!(sim.state.alerts, []);
        sim.assert_replays();
    }
}

#[test]
fn every_armed_head_is_taken_out_in_the_pass_of_the_stop() {
    let mut sim = armed_and(waiting());
    open_pr(&mut sim, 2, 8, HEAD2);
    let mut second = observation(HEAD2, GREEN);
    second.pr = 8;
    sim.input(observed(second));
    let of_8 = |reason| LanderDisarm {
        pr: pr(8),
        head_sha: HEAD2.into(),
        reason,
    };
    sim.input(EventBody::LanderArmed(LanderArm {
        pr: pr(8),
        head_sha: HEAD2.into(),
    }));

    let on_stop = sim.input(stop());

    assert_eq!(
        on_stop,
        [
            disarm_requested(DisarmReason::LandingStop),
            EventBody::LanderDisarmRequested(of_8(DisarmReason::LandingStop)),
        ]
    );
}

/// A check that runs again and passes would merge the head during the STOP.
#[test]
fn an_armed_head_that_turned_red_is_taken_out_and_is_not_armed_while_it_is_red() {
    let mut red = waiting();
    red.checks = vec![check(STOPPED)];
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, free());
    sim.input(armed(HEAD));
    poll(&mut sim, red.clone());
    red.auto_merge = false;

    let on_stop = sim.input(stop());
    sim.input(disarmed());
    let on_end = sim.input(stop_ends());
    poll(&mut sim, red);
    let on_green = poll(&mut sim, free());

    assert_eq!(on_stop, taken_out());
    assert_eq!(on_end, []);
    assert!(on_green.contains(&arm_requested()));
}

/// The lander waits for a poll that shows the head outside the queue.
#[test]
fn a_stop_that_ends_before_a_poll_showed_the_queue_without_the_head_arms_it_on_that_poll() {
    let mut sim = armed_and(queued());
    sim.input(stop());
    sim.wait(Span::secs(5));
    sim.input(disarmed());

    let on_end = sim.input(stop_ends());
    let on_poll = poll(&mut sim, free());

    assert_eq!(on_end, []);
    assert_eq!(on_poll, [arm_requested()]);
    assert_eq!(sim.state.alerts, []);
}

/// Nobody knows how far the disarm got, so it is finished first.
#[test]
fn a_stop_that_ends_during_its_disarm_arms_the_head_once_the_disarm_is_read_back() {
    for seen in [waiting(), queued()] {
        let mut sim = armed_and(seen);
        sim.input(stop());

        let on_end = sim.input(stop_ends());
        let is_owed = owes_the_disarm(&sim);
        let without_an_entry = poll(&mut sim, free());
        let on_read_back = sim.input(disarmed());

        assert_eq!((on_end, is_owed), (vec![], true));
        assert_eq!(without_an_entry, []);
        assert_eq!(on_read_back, [arm_requested()]);
        assert_eq!(sim.state.alerts, []);
        sim.assert_replays();
    }
}

#[test]
fn a_stop_that_is_set_again_or_gets_another_end_takes_the_head_out_once() {
    let mut sim = armed_and(waiting());
    let first_end = sim.clock + Span::mins(10);
    let last_end = sim.clock + Span::mins(20);
    let on_stop = sim.input(stop_until(StopScope::Landing, first_end));

    let again = sim.input(stop_until(StopScope::Landing, first_end));
    sim.input(disarmed());
    let longer = sim.input(stop_until(StopScope::Landing, last_end));
    let until_the_last_end = sim.wait(Span(last_end.0 - sim.clock.0 - 1));
    let on_end = sim.wait(Span(1));

    assert_eq!(on_stop, taken_out());
    assert_eq!(
        (again, longer, until_the_last_end),
        (vec![], vec![], vec![])
    );
    assert_eq!(on_end, [arm_requested()]);
}

/// GitHub can queue the head just as auto-merge goes off, so the poller reads
/// the repo more often for a minute (F6-J113).
#[test]
fn a_late_entry_is_expected_for_a_minute_after_the_disarm_and_not_during_a_rate_limit() {
    let mut sim = armed_and(waiting());
    let repo = pr(7).repo;
    let while_armed = sim.state.expects_a_late_entry(&repo, sim.clock);
    sim.input(stop());
    sim.input(disarmed());
    let ended_at = sim.clock;
    let expects = |sim: &Sim, after| sim.state.expects_a_late_entry(&repo, ended_at + after);

    let minute = [Span(0), Span(59_999), Span(60_000)].map(|after| expects(&sim, after));
    let elsewhere = sim
        .state
        .expects_a_late_entry(&"acme/gadgets".into(), ended_at);
    sim.input(EventBody::GhRateLimited(GhRateLimited {
        repo: repo.clone(),
        status: 429,
        retry_after_s: Some(20),
        until: ended_at + Span::secs(20),
    }));
    let limited = [Span(19_999), Span(20_000)].map(|after| expects(&sim, after));
    sim.input(stop_ends());
    let armed_again = expects(&sim, Span::secs(20));
    sim.input(stop());
    let taken_back = expects(&sim, Span::secs(20));
    poll(&mut sim, merged());

    assert!(!while_armed);
    assert_eq!(minute, [true, true, false]);
    assert!(!elsewhere);
    assert_eq!(limited, [false, true]);
    assert_eq!((armed_again, taken_back), (false, true));
    assert!(!expects(&sim, Span::secs(40)));
}

/// The queue turns auto-merge off, and the request ends with that. The entry is
/// the one that the core asked for.
#[test]
fn no_late_entry_is_expected_once_the_queue_holds_the_head_by_a_new_arm() {
    let mut sim = armed_and(waiting());
    let repo = pr(7).repo;
    sim.input(stop());
    sim.input(disarmed());
    let after_the_disarm = sim.state.expects_a_late_entry(&repo, sim.clock);
    sim.input(stop_ends());
    sim.input(armed(HEAD));

    poll(&mut sim, queued());

    assert!(after_the_disarm);
    assert!(!record(&sim).arm_requested);
    assert!(!sim.state.expects_a_late_entry(&repo, sim.clock));
}

/// The STOP took the request back, so its read-back is no arm of the core.
#[test]
fn an_arm_that_was_on_its_way_when_the_stop_started_is_taken_out_once() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, free());

    let on_stop = sim.input(stop());
    let on_read_back = sim.input(armed(HEAD));
    let shown = poll(&mut sim, waiting());
    let off = sim.input(took_out(disarm(DisarmReason::NotArmed)));
    let on_end = sim.input(stop_ends());

    assert_eq!(on_stop, []);
    assert_eq!(on_read_back, [disarm_requested(DisarmReason::NotArmed)]);
    assert_eq!((shown, off), (vec![], vec![]));
    assert_eq!(on_end, [arm_requested()]);
}

#[test]
fn a_core_that_restarts_during_the_disarm_finishes_it_and_asks_for_no_second_one() {
    let mut sim = armed_and(waiting());
    sim.input(stop());

    let on_boot = sim.boot(config_with_complex(None));
    let is_owed = owes_the_disarm(&sim);
    sim.input(disarmed());
    let on_next_boot = sim.boot(config_with_complex(None));
    let on_end = sim.input(stop_ends());

    assert_eq!((on_boot, is_owed), (vec![], true));
    assert_eq!((on_next_boot, owes_the_disarm(&sim)), (vec![], false));
    assert_eq!(on_end, [arm_requested()]);
}

/// GitHub merged the head first. The core records the merge as any other.
#[test]
fn a_head_that_merges_before_its_disarm_is_done_and_no_error() {
    for read_back_first in [true, false] {
        let mut sim = armed_and(queued());
        sim.input(stop());

        if read_back_first {
            assert_eq!(sim.input(disarmed()), []);
        }
        let on_merge = poll(&mut sim, merged());
        if !read_back_first {
            assert_eq!(sim.input(disarmed()), []);
        }
        let on_end = sim.input(stop_ends());

        assert_eq!(record(&sim).state, LandingState::Merged);
        assert!(names(&on_merge).contains(&"task.state_changed"));
        assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
        assert_eq!(on_end, []);
        assert!(!owes_the_disarm(&sim));
        assert_eq!(sim.state.alerts, []);
        sim.assert_replays();
    }
}

/// While GitHub does not answer, the head can merge in spite of the STOP.
#[test]
fn a_disarm_that_fails_under_a_stop_says_that_the_head_can_still_merge() {
    let mut sim = armed_and(waiting());
    sim.input(stop());

    let failed = sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::Disarm { pr: pr(7) },
        refusals: 0,
        failing_s: 120,
        reason: "GitHub answered 502".into(),
    }));
    let off = sim.input(disarmed());

    let raised = Alert {
        kind: AlertKind::DisarmFailing,
        subject: Subject::Pr { pr: pr(7) },
        detail: "turn auto-merge off and take the head out of the merge queue, and until then \
                 GitHub can merge the head: GitHub answered 502"
            .into(),
    };
    assert_eq!(failed, [EventBody::AlertRaised(raised.clone())]);
    assert_eq!(off, [EventBody::AlertCleared(raised)]);
}

/// A hard STOP holds launches, and landing goes on (glossary §1.6).
#[test]
fn a_hard_stop_takes_no_head_out_and_holds_no_arm() {
    let hard = || stop_until(StopScope::Hard, T0 + Span::hours(9));
    for seen in [waiting(), queued()] {
        let mut sim = armed_and(seen.clone());

        let on_stop = sim.input(hard());
        let later = poll(&mut sim, seen);

        assert_eq!((on_stop, later), (vec![], vec![]));
    }
    let mut sim = landing_on(&["ci"]);
    sim.input(hard());
    assert_eq!(poll(&mut sim, free()), [arm_requested()]);
}

/// The core did not arm the head, so it does not know why it is in the queue
/// (F6-J61).
#[test]
fn an_entry_that_a_person_made_stays_under_a_stop() {
    let mut theirs = queued();
    theirs.checks = vec![check(None)];
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, theirs.clone());

    let on_stop = sim.input(stop());
    let later = poll(&mut sim, theirs);

    assert_eq!((on_stop, later), (vec![], vec![]));
    assert_eq!(record(&sim).state, LandingState::Queued);
}

/// GitHub answers with the entry that the disarm took out, after the STOP ended
/// and the core asked for the next arm. The queue failed nothing.
#[test]
fn an_old_answer_after_a_short_stop_is_no_failure_of_the_queue() {
    let mut sim = armed_and(waiting());
    sim.input(stop());
    sim.input(disarmed());
    let on_end = sim.input(stop_ends());

    let old = poll(&mut sim, queued());
    // The read before the arm shows the same old entry.
    sim.input(armed(HEAD));
    let gone = poll(&mut sim, free());

    assert_eq!((on_end, old), (vec![arm_requested()], vec![]));
    assert_eq!(gone, [arm_requested()]);
    assert_eq!(sim.state.alerts, []);
}

/// From two minutes after the disarm on, an entry is that of the new arm.
#[test]
fn a_failure_of_the_queue_after_a_stop_is_still_one() {
    let mut sim = armed_and(waiting());
    sim.input(stop());
    sim.input(disarmed());
    let ended_at = sim.clock;
    sim.input(stop_ends());
    sim.input(armed(HEAD));
    poll(&mut sim, queued());
    let settles =
        [Span::secs(119), Span::mins(2)].map(|after| record(&sim).awaits_answer(ended_at + after));
    sim.wait(Span::secs(60));
    poll(&mut sim, queued());

    poll(&mut sim, free());
    let out = poll(&mut sim, free());

    assert_eq!(settles, [false, true]);
    assert_eq!(record(&sim).state, LandingState::QueueFailed);
    assert_eq!(
        out,
        [alert(
            AlertKind::PrQueueFailed,
            Subject::Pr { pr: pr(7) },
            &left(HEAD, 0, NOT_NAMED)
        )]
    );
}

/// What `core status` names beside a head: the STOP that took it out or holds
/// its arm, and none for a head that waits for something else.
#[test]
fn a_head_names_the_landing_stop_only_while_that_is_what_keeps_it_from_its_merge() {
    let named = |sim: &Sim| {
        let stop = sim.state.landing_stop_of(record(sim));
        stop.map(|stop| (stop.scope.clone(), stop.until))
    };
    let landing = Some((StopScope::Landing, T0 + Span::hours(9)));
    let mut sim = armed_and(waiting());
    let before = named(&sim);
    sim.input(stop_until(StopScope::Hard, T0 + Span::hours(1)));
    let under_a_hard_stop = named(&sim);
    sim.input(stop());
    let on_its_way_out = named(&sim);
    sim.input(disarmed());
    poll(&mut sim, free());
    let taken_out = named(&sim);
    let mut red = free();
    red.checks = vec![check(STOPPED)];
    poll(&mut sim, red);
    let while_red = named(&sim);
    poll(
        &mut sim,
        PrObserved {
            draft: true,
            ..free()
        },
    );
    let while_a_draft = (record(&sim).state, named(&sim));
    poll(&mut sim, free());
    let green_again = named(&sim);
    sim.input(stop_ends());

    assert_eq!([before, under_a_hard_stop], [None, None]);
    assert_eq!(
        [on_its_way_out, taken_out, green_again],
        [(); 3].map(|()| landing.clone())
    );
    assert_eq!(while_red, None);
    assert_eq!(while_a_draft, (LandingState::Green, None));
    assert_eq!(named(&sim), None);
}

/// GitHub merged or closed the PR before the disarm was read back.
#[test]
fn a_merged_or_closed_pr_does_not_name_the_stop() {
    let closed = PrObserved {
        state: PrState::Closed,
        ..free()
    };
    for (ended, state) in [
        (merged(), LandingState::Merged),
        (closed, LandingState::Closed),
    ] {
        let mut sim = armed_and(waiting());
        assert_eq!(sim.input(stop()), taken_out());

        poll(&mut sim, ended);

        let record = record(&sim);
        assert_eq!(record.state, state);
        assert!(record.disarm_requested.is_some());
        assert_eq!(sim.state.landing_stop_of(record), None);
    }
}

/// Another disarm is under way when the STOP starts.
#[test]
fn a_head_that_goes_out_for_another_reason_does_not_name_the_stop() {
    let mut sim = armed_and(waiting());
    let mut pushed = waiting();
    pushed.head_sha = HEAD2.into();
    let on_push = poll(&mut sim, pushed);

    sim.input(stop());

    assert!(on_push.iter().any(|event| matches!(event,
        EventBody::LanderDisarmRequested(disarm) if disarm.reason == DisarmReason::HeadMoved)));
    assert_eq!(sim.state.landing_stop_of(record(&sim)), None);
}

/// A required check of the armed head runs again when the STOP starts. The head
/// waits for that check after the STOP, as any other one (F6-J188).
#[test]
fn a_head_that_was_taken_out_while_a_check_runs_is_armed_again_once_the_check_passes() {
    let mut runs_again = waiting();
    runs_again.checks[0].conclusion = None;
    let mut sim = armed_and(runs_again);
    let mut out = free();
    out.checks[0].conclusion = None;

    sim.input(stop());
    sim.input(disarmed());
    let after_the_disarm = record(&sim).state;
    let on_the_end = sim.input(stop_ends());
    let still_runs = poll(&mut sim, out);
    let passes = poll(&mut sim, free());

    assert_eq!(after_the_disarm, LandingState::Open);
    assert_eq!(on_the_end, []);
    assert_eq!(still_runs, []);
    assert_eq!(passes, [arm_requested()]);
    sim.assert_replays();
}

/// GitHub shows a conflict while the queue still holds the head by the core's
/// arm, and no round starts, so `unstick` takes the row. The conflict goes away,
/// and the queue could merge the old head before the run pushes its own
/// (F6-J187).
#[test]
fn a_queued_head_is_taken_out_when_a_run_of_its_row_starts() {
    let mut sim = armed_and(queued());
    sim.input(stop_until(StopScope::Repairs, T0 + Span::hours(9)));
    let mut conflict = queued();
    conflict.mergeable = Mergeable::Conflicting;
    poll(&mut sim, conflict);

    let on_unstick = sim.input(unstick(1, "bring the branch in"));
    let at = sim.current(1);
    sim.start(at);
    let while_it_runs = poll(&mut sim, queued());
    sim.input(took_out(disarm(DisarmReason::LiveAttempt)));
    let without_an_entry = poll(&mut sim, free());

    assert!(on_unstick.contains(&disarm_requested(DisarmReason::LiveAttempt)));
    assert_eq!(while_it_runs, []);
    assert_eq!(without_an_entry, []);
    assert_eq!(record(&sim).state, LandingState::Green);
    sim.assert_replays();
}
