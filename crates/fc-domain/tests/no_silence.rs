//! Flow 6 §4 and §5: an open pull request that waits is never silent, and an
//! arm that the core ended leaves nothing in the merge queue (F6-J100 to J103).

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{LandingRecord, Refused};
use fc_domain::*;
use serde_json::json;

const GREEN: Option<Conclusion> = Some(Conclusion::Success);
const BY_REVIEW: &[&str] = &["ci", "review"];

fn record(sim: &Sim) -> &LandingRecord {
    sim.state.landing(&pr(7)).unwrap()
}

/// Records what a poll at the clock of `sim` shows.
fn poll(sim: &mut Sim, seen: PrObserved) -> Vec<EventBody> {
    let observed_at = sim.clock;
    sim.input(observed(PrObserved {
        observed_at,
        ..seen
    }))
}

/// A poll after `span`, in which nothing came.
fn poll_after(sim: &mut Sim, span: Span, seen: PrObserved) -> Vec<EventBody> {
    let mut decisions = sim.wait(span);
    decisions.extend(poll(sim, seen));
    decisions
}

fn refused(sha: &str, rule: PrecheckRule, fact: &str) -> EventBody {
    EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
        pr: pr(7),
        head_sha: sha.into(),
        rule,
        binding_fact: fact.into(),
    })
}

fn pr_refused(detail: &str) -> Alert {
    Alert {
        kind: AlertKind::PrRefused,
        subject: Subject::Pr { pr: pr(7) },
        detail: detail.into(),
    }
}

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "it waits".into(),
        surgery_id: None,
    })
}

fn drop_task() -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    })
}

/// The driver's `unstick`. Returns its run, which has started from `HEAD`.
fn run_unstick(sim: &mut Sim) -> AttemptRef {
    sim.input(unstick());
    let at = sim.current(1);
    sim.start_from(at, HEAD);
    at
}

/// A worker that ends with nothing pushed.
fn answers(at: AttemptRef, payload: &serde_json::Value) -> EventBody {
    result(
        at,
        worker_payload(payload),
        Some(attestation("task/T-1", HEAD)),
    )
}

// ---------- a head that cannot land, before it has a verdict (F6-J100) ----------

type Change = fn(&mut PrObserved);

const NOBODY: &str = "the current attempt attested 1111111111111111111111111111111111111111";

#[test]
fn a_head_that_cannot_land_is_refused_before_its_review() {
    let cases: [(Change, PrecheckRule, &str); 3] = [
        (
            |seen| seen.head_sha = HEAD2.into(),
            PrecheckRule::P1,
            NOBODY,
        ),
        (
            |seen| seen.base = "develop".into(),
            PrecheckRule::P2,
            "base develop, integration branch main",
        ),
        (
            |seen| seen.draft = true,
            PrecheckRule::P6,
            "the PR is a draft",
        ),
    ];
    for checks in [BY_REVIEW, &["review"]] {
        for (change, rule, fact) in cases {
            let mut sim = landing_on(checks);
            let mut seen = observation(HEAD, None);
            change(&mut seen);
            let sha = seen.head_sha.clone();
            let while_ci_runs = poll(&mut sim, seen.clone());
            sim.wait(Span::secs(20));
            seen.checks = vec![check(GREEN)];

            let on_poll = poll(&mut sim, seen.clone());
            let while_it_stands = sim.state.can_unstick(TaskId(1));
            let on_the_same_answer = poll_after(&mut sim, Span::hours(1), seen);
            let on_the_end = poll(&mut sim, observation(HEAD, GREEN));

            let why = if rule == PrecheckRule::P1 {
                unattested(&sha, fact)
            } else {
                format!("{rule:?} refuses {sha}: {fact}")
            };
            let alert = pr_refused(&why);
            let stuck = vec![
                refused(&sha, rule, fact),
                EventBody::AlertRaised(alert.clone()),
            ];
            // Only a required check is waited for. The observation helper says
            // that `ci` is one.
            assert_eq!((while_ci_runs, on_poll), (vec![], stuck), "{checks:?}");
            assert_eq!(while_it_stands, Ok(()));
            assert_eq!(on_the_same_answer, []);
            assert!(on_the_end.contains(&EventBody::AlertCleared(alert)));
            assert_eq!(reviews_created(&on_the_end).len(), 1, "{on_the_end:?}");
            sim.assert_replays();
        }
    }
}

#[test]
fn a_repo_that_is_not_an_own_one_is_named_before_the_review() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let EventBody::RepoEnrolled(own) = enrol_repo() else {
        unreachable!("the helper makes this event")
    };
    let mut foreign = Sim::new();
    foreign.boot(config_with_complex(None));
    foreign.input(EventBody::RepoEnrolled(RepoEnrolled { own: false, ..own }));
    foreign.input(settings_applied());
    foreign.input(enrol_host("h1"));
    foreign.input(register("h1", 16, &[]));
    for sim in [&mut sim, &mut foreign] {
        sim.input(requiring(BY_REVIEW));
        open_pr(sim, 1, 7, HEAD);
        poll(sim, observation(HEAD, GREEN));
    }

    assert_eq!(sim.state.alerts, []);
    assert_eq!(
        foreign.state.alerts,
        [pr_refused(&format!(
            "P7 refuses {HEAD}: acme/widgets is not an own repo"
        ))]
    );
}

/// The way out by `unstick`: somebody pushed, and the new run speaks for
/// what is there.
#[test]
fn a_pushed_head_that_an_unstick_attests_gets_its_review_and_is_armed() {
    let mut sim = landing_on(BY_REVIEW);
    poll(&mut sim, observation(HEAD2, GREEN));

    sim.input(unstick());
    let run = sim.current(1);
    sim.start_from(run, HEAD2);
    let while_it_runs = sim.state.alerts.clone();
    sim.input(finish_with_branch(run, HEAD2));
    let on_pass = pass(&mut sim, head(7, HEAD2));

    assert_eq!(while_it_runs, []);
    assert!(names(&on_pass).contains(&"lander.arm_requested"));
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// A landing STOP holds the pre-check, and a head without news waits for its
/// first look.
#[test]
fn a_head_is_not_refused_under_a_landing_stop_nor_before_a_poll_showed_it() {
    let mut sim = landing_on(BY_REVIEW);
    let unseen = record(&sim).refusal.clone();
    sim.input(landing_stop());
    let mut draft = observation(HEAD, GREEN);
    draft.draft = true;

    let stopped = poll(&mut sim, draft);
    let released = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));

    assert_eq!((unseen, stopped), (None, vec![]));
    assert_eq!(
        names(&released),
        ["lander.precheck_refused", "alert.raised"]
    );
}

// ---------- the first look at an attested head (F6-J101) ----------

/// PR 7 is a draft at `HEAD`. An `unstick` ran for it, and its worker pushed
/// `HEAD2` and ended 30 s after its last event. No poll came since.
fn repaired() -> (Sim, Vec<EventBody>) {
    let mut sim = landing_on(BY_REVIEW);
    let mut draft = observation(HEAD, GREEN);
    draft.draft = true;
    poll(&mut sim, draft);
    let run = run_unstick(&mut sim);
    sim.wait(Span::mins(5));
    sim.input(turn(run, 1));
    sim.wait(Span::secs(30));
    let on_result = sim.input(finish_with_branch(run, HEAD2));
    (sim, on_result)
}

#[test]
fn a_result_whose_head_no_poll_showed_yet_raises_nothing() {
    let (mut sim, on_result) = repaired();

    let until_the_poll = sim.wait(Span::secs(60));
    let on_poll = poll(&mut sim, observation(HEAD2, GREEN));

    assert!(!names(&on_result).contains(&"lander.precheck_refused"));
    assert!(!names(&on_result).contains(&"alert.raised"));
    assert_eq!(until_the_poll, []);
    assert_eq!(reviews_created(&on_poll).len(), 1);
    assert_eq!(sim.state.alerts, []);
}

/// The bound is the one of the fast read (F6-J96): the push is lost, or
/// somebody pushed over it. The core wakes for it by itself.
#[test]
fn a_head_that_github_does_not_show_in_ten_minutes_is_refused() {
    let (mut sim, _) = repaired();
    let end = sim.clock + Span::mins(10) + Span::secs(-30);

    let due = sim.state.next_due();
    let before = sim.wait(Span(end.0 - sim.clock.0 - 1));
    sim.clock = end;
    let after = sim.tick();

    assert!(due.is_some_and(|due| due <= end));
    assert_eq!(before, []);
    let fact = format!("the current attempt attested {HEAD2}");
    assert_eq!(
        after,
        [
            refused(HEAD, PrecheckRule::P1, &fact),
            EventBody::AlertRaised(pr_refused(&unattested(HEAD, &fact))),
        ]
    );
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
}

/// Nothing else is due sooner: the timer names the end of the wait.
#[test]
fn the_core_wakes_at_the_end_of_the_first_look() {
    let (mut sim, _) = repaired();
    let end = sim.clock + Span::mins(10) + Span::secs(-30);
    sim.wait(Span::mins(9));
    let waiting = sim.state.next_due();
    sim.wait(Span::secs(15));

    // The lease of the host is due each time, and ends later than the wait.
    assert!(waiting.is_some_and(|due| due <= end));
    assert_eq!(sim.state.next_due(), Some(end));
}

/// An answer from after the run that shows another head is no old answer.
#[test]
fn a_push_after_the_run_is_refused_at_once() {
    let (mut sim, _) = repaired();
    sim.wait(Span::secs(1));

    let on_poll = poll(&mut sim, observation(HEAD, GREEN));

    assert_eq!(names(&on_poll), ["lander.precheck_refused", "alert.raised"]);
}

// ---------- a row that rests with its pull request open (F6-J103) ----------

const RESTS: &str = "P4 refuses 1111111111111111111111111111111111111111: T-1 is not running. ";

fn hold(of: &serde_json::Value) -> serde_json::Value {
    json!({"outcome": "hold", "hold": of})
}

fn not_reproducible() -> serde_json::Value {
    hold(&json!({"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}))
}

/// PR 7 is red at `HEAD`, and the worker of an `unstick` answered `payload`.
fn red_then(checks: &[&str], payload: &serde_json::Value) -> Sim {
    let mut sim = landing_on(checks);
    sim.input(EventBody::TaskCreated(task(2, Priority::P2)));
    poll(&mut sim, observation(HEAD, STOPPED));
    let run = run_unstick(&mut sim);
    sim.input(answers(run, payload));
    sim
}

#[test]
fn a_blocked_row_whose_red_head_turns_green_names_its_two_ways_out() {
    let mut sim = red_then(&["ci"], &not_reproducible());
    let while_red = sim.state.can_unstick(TaskId(1));

    let on_green = poll(&mut sim, observation(HEAD, GREEN));

    let alert = pr_refused(&format!(
        "{RESTS}It is blocked. Start a new run with `core task unstick T-1 --surgery <S-n> --reason <text>`, or end it with \
         `core task drop T-1 --reason <text>`, which closes the PR"
    ));
    assert!(matches!(sim.task_state(1), TaskState::Blocked { .. }));
    assert_eq!(while_red, Ok(()));
    assert_eq!(
        on_green[..2],
        [
            refused(HEAD, PrecheckRule::P4, "T-1 is not running"),
            EventBody::AlertCleared(Alert {
                kind: AlertKind::PrRed,
                subject: Subject::Pr { pr: pr(7) },
                detail: left(HEAD, 0, "none starts, because T-1 is not running"),
            }),
        ]
    );
    assert_eq!(on_green[2..], [EventBody::AlertRaised(alert.clone())]);

    // The first way: the new run finds nothing to do, and the head lands.
    let mut again = red_then(&["ci"], &not_reproducible());
    poll(&mut again, observation(HEAD, GREEN));
    let run = run_unstick(&mut again);
    let on_finish = again.input(answers(run, &json!({"outcome": "finish"})));
    assert_eq!(again.task_state(1), TaskState::Running);
    assert!(names(&on_finish).contains(&"lander.arm_requested"));
    assert_eq!(again.state.alerts, []);
    again.assert_replays();

    // The second way.
    let dropped = sim.input(drop_task());
    assert!(names(&dropped).contains(&"pr.close_requested"));
    assert!(dropped.contains(&EventBody::AlertCleared(alert)));
    assert!(sim.task_state(1).is_terminal());
    sim.assert_replays();
}

/// The core closes the pull request of the row that ended.
fn close(sim: &mut Sim) {
    let asked = record(sim).close_requested().cloned();
    sim.input(EventBody::PrClosed(PrClosed {
        close: asked.unwrap(),
        merge_commit_sha: None,
    }));
    sim.advance(Span::secs(1));
}

#[test]
fn a_pull_request_opened_again_after_the_end_of_its_row_says_what_is_left_to_do() {
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let duplicate = hold(&json!({"reason": "duplicate", "of_task": "T-2"}));
    let merge_there = ", or merge it there when no STOP holds landings. If the core takes it out \
                       of the merge queue, wait 10 min before you add it again";
    let cases = [
        (&undecided, "done", &["ci"][..], merge_there),
        (&duplicate, "dropped", &["ci"], merge_there),
        // The queue would wait for a `review` that nobody posts.
        (&undecided, "done", BY_REVIEW, ""),
        (&duplicate, "dropped", BY_REVIEW, ""),
    ];
    for (payload, is, checks, or_merge) in cases {
        let mut sim = red_then(checks, payload);
        close(&mut sim);

        poll(&mut sim, observation(HEAD, GREEN));

        let alert = pr_refused(&format!(
            "{RESTS}It is {is}, and no command takes it. The core turns auto-merge off. Close the \
             PR on GitHub{or_merge}"
        ));
        assert!(sim.task_state(1).is_terminal());
        assert!(sim.state.alerts.contains(&alert), "{:?}", sim.state.alerts);
        for end in [PrState::Closed, PrState::Merged] {
            let mut ended = observation(HEAD, GREEN);
            ended.state = end;
            let mut sim = red_then(checks, payload);
            close(&mut sim);
            poll(&mut sim, observation(HEAD, GREEN));
            let decisions = poll(&mut sim, ended);
            assert!(decisions.contains(&EventBody::AlertCleared(alert.clone())));
        }
    }
}

/// It launches again by itself, and the new attempt decides on the head.
#[test]
fn a_queued_row_raises_nothing_for_its_refused_head() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, observation(HEAD, STOPPED));
    let run = run_unstick(&mut sim);
    sim.input(death(run, Cause::Network));

    let on_green = poll(&mut sim, observation(HEAD, GREEN));

    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    assert!(on_green.contains(&refused(HEAD, PrecheckRule::P4, "T-1 is not running")));
    assert!(!names(&on_green).contains(&"alert.raised"), "{on_green:?}");
}

#[test]
fn a_blocked_row_with_nothing_wrong_at_its_pull_request_takes_no_unstick() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, observation(HEAD, STOPPED));
    let run = run_unstick(&mut sim);
    sim.input(answers(run, &not_reproducible()));
    let mut closed = observation(HEAD, None);
    closed.state = PrState::Closed;
    poll(&mut sim, closed);

    let why = "T-1 is Blocked { reason: NotReproducible { check: HoldCheck { kind: CiJob, name: \
               \"ci\" } } }: unstick needs blocked relaunch-cap, or running or blocked with a \
               red, conflicting, queue-failed, refused or unqueued PR, or one that was merged into another branch";
    assert_eq!(sim.state.can_unstick(TaskId(1)), Err(Refused(why.into())));
}

// ---------- an entry that outlives its arm (F6-J102) ----------

fn landing_stop() -> EventBody {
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

/// `HEAD` with its checks green, in no queue.
fn free() -> PrObserved {
    PrObserved {
        merge_state: MergeState::Clean,
        ..observation(HEAD, GREEN)
    }
}

fn queued() -> PrObserved {
    PrObserved {
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: None,
            commit_sha: None,
        }),
        ..free()
    }
}

fn the_arm() -> LanderArm {
    LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }
}

fn arm_requested() -> EventBody {
    EventBody::LanderArmRequested(the_arm())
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

fn disarmed(reason: DisarmReason) -> EventBody {
    took_out(disarm(reason))
}

/// The core armed `HEAD`, GitHub did not queue it, and the core takes that arm
/// back to make it again (F6-J90). The disarm is not read back yet.
fn armed_in_vain() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let waiting = PrObserved {
        auto_merge: true,
        ..free()
    };
    assert_eq!(poll(&mut sim, free()), [arm_requested()]);
    sim.input(armed(HEAD));
    poll(&mut sim, waiting.clone());
    assert_eq!(
        poll_after(&mut sim, Span::mins(2), waiting),
        [disarm_requested(DisarmReason::NotQueued)]
    );
    sim
}

/// A landing STOP starts between off and on, so no arm follows the disarm.
fn stopped_between_off_and_on() -> Sim {
    let mut sim = armed_in_vain();
    sim.input(landing_stop());
    sim.wait(Span::secs(1));
    assert_eq!(sim.input(disarmed(DisarmReason::NotQueued)), []);
    sim
}

#[test]
fn an_entry_that_shows_after_the_disarm_is_taken_out_and_the_head_lands_later() {
    let mut sim = stopped_between_off_and_on();

    let entry = poll_after(&mut sim, Span::secs(30), queued());
    let out = sim.input(disarmed(DisarmReason::NotArmed));
    let gone = poll_after(&mut sim, Span::secs(30), free());
    let after = record(&sim).state;
    let released = sim.input(stop_ends());

    assert_eq!(entry, [disarm_requested(DisarmReason::NotArmed)]);
    assert_eq!((out, gone), (vec![], vec![]));
    assert_eq!(after, LandingState::Green);
    assert_eq!(released, [arm_requested()]);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// The arm that follows at once keeps the entry. Its read-back makes it the
/// core's (F6-J93).
#[test]
fn an_entry_that_shows_while_the_next_arm_is_owed_stays() {
    let mut sim = armed_in_vain();
    let on = sim.input(disarmed(DisarmReason::NotQueued));

    let entry = poll(&mut sim, queued());
    let read_back = sim.input(armed(HEAD));
    let later = poll_after(&mut sim, Span::mins(1), queued());

    assert_eq!(on, [arm_requested()]);
    assert_eq!((entry, read_back, later), (vec![], vec![], vec![]));
    assert!(record(&sim).was_armed);
}

/// Then the STOP starts while the arm of the entry is owed: no read-back will
/// say that the entry is the core's.
#[test]
fn an_entry_of_a_request_that_was_taken_back_is_taken_out() {
    let mut sim = armed_in_vain();
    sim.input(disarmed(DisarmReason::NotQueued));
    poll(&mut sim, queued());
    sim.wait(Span::secs(10));

    let stopped = sim.input(landing_stop());
    let of_the_same_moment = record(&sim).awaits_answer(sim.clock);
    sim.wait(Span::secs(1));
    let is_news = record(&sim).awaits_answer(sim.clock);
    let entry = poll(&mut sim, queued());

    assert_eq!(stopped, []);
    assert_eq!((of_the_same_moment, is_news), (false, true));
    assert_eq!(entry, [disarm_requested(DisarmReason::NotArmed)]);
}

/// The head moved before the read-back of its arm came, and the core stopped
/// in between. The entry is of the old head's arm.
#[test]
fn an_entry_on_the_next_head_is_taken_out_when_the_last_arm_was_not_read_back() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, free());
    let mut pushed = queued();
    pushed.head_sha = HEAD2.into();

    let on_push = poll(&mut sim, pushed.clone());
    let next = poll_after(&mut sim, Span::secs(60), pushed);

    let mut expected = disarm(DisarmReason::NotArmed);
    expected.head_sha = HEAD2.into();
    assert_eq!(on_push, []);
    assert_eq!(next, [EventBody::LanderDisarmRequested(expected)]);
}

/// The row was dropped after a close, and somebody opened the pull request
/// again with the core's auto-merge still on. Nothing arms the head again.
#[test]
fn an_entry_that_outlives_its_row_is_taken_out() {
    let mut sim = landing_on(&["ci"]);
    poll(&mut sim, free());
    sim.input(armed(HEAD));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    let mut closed = free();
    closed.state = PrState::Closed;
    closed.auto_merge = true;
    let mut open_again = free();
    open_again.auto_merge = true;
    poll(&mut sim, closed);
    sim.input(drop_task());
    let off = poll(&mut sim, open_again);
    sim.wait(Span::secs(1));
    sim.input(disarmed(DisarmReason::NotArmed));

    let entry = poll_after(&mut sim, Span::secs(30), queued());

    assert!(
        off.contains(&disarm_requested(DisarmReason::NotArmed)),
        "{off:?}"
    );
    assert!(sim.task_state(1).is_terminal());
    assert_eq!(entry, [disarm_requested(DisarmReason::NotArmed)]);
}

/// An answer from two minutes after the disarm showed no entry. The next one
/// is somebody's own (F6-J61).
#[test]
fn an_entry_that_somebody_makes_later_stays() {
    for (wait, theirs) in [(Span::secs(119), false), (Span::mins(2), true)] {
        let mut sim = stopped_between_off_and_on();
        poll_after(&mut sim, wait, free());

        let entry = poll_after(&mut sim, Span::mins(1), queued());

        let expected = if theirs {
            vec![]
        } else {
            vec![disarm_requested(DisarmReason::NotArmed)]
        };
        assert_eq!(entry, expected, "{wait:?}");
    }
}

/// The core cannot tell a person's entry from a late one of its own arm. Each
/// one that it takes out starts the two minutes again.
#[test]
fn a_person_who_queues_the_head_again_within_two_minutes_loses_the_entry_each_time() {
    let mut sim = stopped_between_off_and_on();
    for _ in 0..3 {
        let entry = poll_after(&mut sim, Span::secs(119), queued());
        assert_eq!(entry, [disarm_requested(DisarmReason::NotArmed)]);
        sim.input(disarmed(DisarmReason::NotArmed));
    }
    poll_after(&mut sim, Span::mins(2), free());

    let after_the_wait = poll_after(&mut sim, Span::mins(1), queued());

    assert_eq!(after_the_wait, []);
}

/// Only an answer without an entry says that nothing was left.
#[test]
fn an_entry_that_shows_first_after_a_gap_in_the_polls_is_taken_out() {
    let mut sim = stopped_between_off_and_on();

    let entry = poll_after(&mut sim, Span::mins(30), queued());

    assert_eq!(entry, [disarm_requested(DisarmReason::NotArmed)]);
}

#[test]
fn the_poller_records_the_answers_that_settle_a_disarm_and_no_other() {
    let mut sim = stopped_between_off_and_on();
    let ended_at = sim.clock;
    let awaits = |sim: &Sim, after: Span| record(sim).awaits_answer(ended_at + after);
    let without_an_entry = [Span(0), Span::secs(119), Span::mins(2)].map(|s| awaits(&sim, s));
    poll_after(&mut sim, Span::mins(2), free());
    let settled = awaits(&sim, Span::hours(1));

    // A poll from before the disarm showed the entry that it took out.
    let mut shown = armed_in_vain();
    poll(&mut shown, queued());
    shown.input(landing_stop());
    shown.wait(Span::secs(1));
    shown.input(disarmed(DisarmReason::NotQueued));
    let ended_at = shown.clock;
    let with_an_entry =
        [Span(0), Span(1)].map(|after| record(&shown).awaits_answer(ended_at + after));

    assert_eq!(without_an_entry, [false, false, true]);
    assert!(!settled);
    assert_eq!(with_an_entry, [false, true]);
}
