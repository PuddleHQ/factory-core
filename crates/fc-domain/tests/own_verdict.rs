//! Flow 6 §3.5, group 10: on a repo that requires `review`, only the core's
//! own verdict makes a pull request green, red or armed, and `review-mismatch`
//! names one where GitHub says otherwise.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::AutoMerge;
use fc_domain::*;
use serde_json::json;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const Q1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

const PASS: Option<Conclusion> = Some(Conclusion::Success);
const FAIL: Option<Conclusion> = Some(Conclusion::Failure);

/// PR 7 at `sha` with `ci` green and these other checks, as GitHub shows them
/// to a poll that asks now.
fn shows(sim: &Sim, sha: &str, others: &[(&str, Option<Conclusion>)]) -> PrObserved {
    let mut seen = observation(sha, PASS);
    seen.checks
        .extend(others.iter().map(|(name, conclusion)| Check {
            name: (*name).into(),
            required: *name == "review",
            conclusion: *conclusion,
            run_id: None,
        }));
    seen.observed_at = sim.clock;
    seen
}

fn state_of(sim: &Sim, number: u64) -> Option<LandingState> {
    sim.state.landing(&pr(number)).map(|record| record.state)
}

fn arm_requested(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

fn disarm_requested(reason: DisarmReason) -> EventBody {
    EventBody::LanderDisarmRequested(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason,
    })
}

/// The decisions of a pass that also creates and places the review of `sha`,
/// without those.
fn beside_the_review(decisions: &[EventBody], sha: &str) -> Vec<EventBody> {
    let created = reviews_created(decisions).into_iter();
    let subjects: Vec<ReviewSubject> = created.map(|(_, subject)| subject).collect();
    assert_eq!(subjects, [head(7, sha)]);
    let is_other = |body: &&EventBody| !matches!(body, EventBody::JobCreated(_));
    let from = decisions.iter().take_while(is_other).count();
    let (before, created) = decisions.split_at(from);
    let (placed, after) = created.split_at(5);
    assert_eq!(
        names(placed),
        [
            "job.created",
            "attempt.created",
            "reservation.charged",
            "job.assign_pending",
            "token.mint_ordered"
        ]
    );
    [before, after].concat()
}

fn owed_arms(sim: &Sim) -> usize {
    let outbox = sim.state.outbox();
    let is_arm = |intent: &&Intent| matches!(intent, Intent::Arm { .. });
    outbox.iter().filter(is_arm).count()
}

/// The status of V-`judgment` on `HEAD` for PR 7.
fn on_head(judgment: u64, state: StatusState) -> ReviewStatus {
    ReviewStatus {
        repo: REPO.into(),
        pr: 7,
        sha: HEAD.into(),
        head_sha: HEAD.into(),
        state,
        judgment_id: JudgmentId(judgment),
    }
}

fn mismatch(detail: String) -> Alert {
    Alert {
        kind: AlertKind::ReviewMismatch,
        subject: Subject::Pr { pr: pr(7) },
        detail,
    }
}

fn mismatches(sim: &Sim) -> Vec<Alert> {
    let alerts = sim.state.alerts.iter();
    alerts
        .filter(|alert| alert.kind == AlertKind::ReviewMismatch)
        .cloned()
        .collect()
}

/// PR 7 at `HEAD` with the verdict V-1, whose status was read back a second
/// ago.
fn posted_verdict(verdict: &str) -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    judge(&mut sim, head(7, HEAD), verdict, &[verdict == "block"]);
    let state = if verdict == "block" {
        StatusState::Failure
    } else {
        StatusState::Success
    };
    sim.input(posted(on_head(1, state)));
    sim.advance(Span::secs(1));
    sim
}

// ---------- green, red and armed ----------

/// GitHub ignores the case of a context, and a workflow can make a check run
/// of the same name. None of them is the core's word.
#[test]
fn whatever_github_shows_as_review_an_unreviewed_head_stays_open_and_unarmed() {
    for name in ["review", "Review", "REVIEW"] {
        for conclusion in [PASS, FAIL, None] {
            for run_id in [None, Some(4)] {
                let mut sim = landing_on(&["ci", "review"]);
                let mut forged = shows(&sim, HEAD, &[(name, conclusion)]);
                forged.checks[1].run_id = run_id;
                forged.checks[1].required = true;

                let decisions = sim.input(observed(forged));

                assert_eq!(
                    beside_the_review(&decisions, HEAD),
                    [],
                    "{name} {conclusion:?}"
                );
                assert_eq!(state_of(&sim, 7), Some(LandingState::Open));
                assert_eq!(owed_arms(&sim), 0);
            }
        }
    }
}

#[test]
fn a_passing_verdict_arms_the_head_in_its_own_pass() {
    for verdict in ["pass", "notes"] {
        let mut sim = landing_on(&["ci", "review"]);
        let on_poll = sim.input(green(HEAD));

        let on_verdict = judge(&mut sim, head(7, HEAD), verdict, &[]);

        assert_eq!(beside_the_review(&on_poll, HEAD), []);
        assert_eq!(
            names(&on_verdict),
            [
                "result.applied",
                "judgment.recorded",
                "reservation.released",
                "job.finished",
                "lander.arm_requested",
                "review.status_requested",
                "cleanup.requested",
                "token.revoke_ordered"
            ]
        );
        assert_eq!(on_verdict[4], arm_requested(HEAD));
        assert_eq!(state_of(&sim, 7), Some(LandingState::Green));
        assert_eq!(owed_arms(&sim), 1);
        sim.assert_replays();
    }
}

#[test]
fn a_block_makes_the_pull_request_red_in_its_own_pass_whatever_github_shows() {
    for others in [&[][..], &[("review", PASS)], &[("Review", PASS)]] {
        let mut sim = landing_on(&["ci", "review"]);
        let seen = shows(&sim, HEAD, others);
        sim.input(observed(seen));

        let on_verdict = block(&mut sim, head(7, HEAD));

        assert_eq!(state_of(&sim, 7), Some(LandingState::Red));
        assert!(names(&on_verdict).contains(&"task.created"));
        assert_eq!(owed_arms(&sim), 0);
        let seen = shows(&sim, HEAD, others);
        sim.input(observed(seen));
        assert_eq!(state_of(&sim, 7), Some(LandingState::Red));
        block_round(&mut sim);
        assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
        sim.assert_replays();
    }
}

#[test]
fn a_passing_verdict_stands_for_review_alone_and_not_for_another_check() {
    let mut sim = landing_on(&["ci", "review"]);
    pass_placed(&mut sim, head(7, HEAD));

    let before_any_poll = state_of(&sim, 7);
    sim.input(observed(observation(HEAD, None)));
    let ci_runs = state_of(&sim, 7);
    let mut another_runs = shows(&sim, HEAD, &[("codeql", None)]);
    another_runs.checks[1].required = true;
    sim.input(observed(another_runs));
    let codeql_runs = state_of(&sim, 7);
    sim.input(observed(observation(HEAD, FAIL)));

    assert_eq!(before_any_poll, Some(LandingState::Open));
    assert_eq!(ci_runs, Some(LandingState::Open));
    assert_eq!(codeql_runs, Some(LandingState::Open));
    assert_eq!(state_of(&sim, 7), Some(LandingState::Red));
}

#[test]
fn a_head_whose_only_required_check_is_review_is_green_on_the_verdict() {
    let mut sim = landing_on(&["review"]);
    let mut no_check = observation(HEAD, None);
    no_check.checks.clear();
    sim.input(observed(no_check));
    let unreviewed = state_of(&sim, 7);

    let on_verdict = pass(&mut sim, head(7, HEAD));

    assert_eq!(unreviewed, Some(LandingState::Open));
    assert!(on_verdict.contains(&arm_requested(HEAD)));
}

/// `Review` in a ruleset is the check of somebody's workflow (F6-J60).
#[test]
fn a_repo_that_requires_another_spelling_reads_it_from_github_as_before() {
    let mut sim = landing_on(&["ci", "Review"]);
    let without = sim.input(green(HEAD));
    let seen = shows(&sim, HEAD, &[("Review", PASS)]);

    let with = sim.input(observed(seen));

    assert_eq!(without, []);
    assert_eq!(with, [arm_requested(HEAD)]);
}

#[test]
fn a_head_pushed_after_a_pass_needs_a_verdict_of_its_own() {
    let mut sim = landing_on(&["ci", "review"]);
    pass(&mut sim, head(7, HEAD));
    let forged = shows(&sim, HEAD2, &[("review", PASS)]);

    let on_push = sim.input(observed(forged));
    let after_push = state_of(&sim, 7);
    let back = sim.input(green(HEAD));

    // Nobody attested it either, so it is refused before any review (F6-J100).
    assert_eq!(names(&on_push), ["lander.precheck_refused", "alert.raised"]);
    assert_eq!(after_push, Some(LandingState::Refused));
    assert_eq!(names(&back), ["lander.arm_requested", "alert.cleared"]);
}

/// Issue 13 with a forged status: the head that the worker pushes passes every
/// check on GitHub at once, while auto-merge is still on from the head before.
#[test]
fn the_workers_second_head_is_not_armed_on_a_forged_review() {
    let mut sim = landing_on(&["ci", "review"]);
    sim.input(green(HEAD));
    pass(&mut sim, head(7, HEAD));
    sim.input(armed(HEAD));
    let auto_merge_on = |seen: PrObserved| PrObserved {
        auto_merge: true,
        ..seen
    };
    sim.input(observed(auto_merge_on(observation(HEAD, STOPPED))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "ci is red".into(),
        surgery_id: None,
    }));
    let second = sim.current(1);
    sim.start(second);
    sim.input(finish_with_branch(second, HEAD2));

    let forged = shows(&sim, HEAD2, &[("review", PASS)]);
    let on_push = sim.input(observed(auto_merge_on(forged.clone())));
    let after_push = state_of(&sim, 7);
    let mut on_read_back = sim.input(took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::LiveAttempt,
    }));
    on_read_back.extend(sim.input(observed(forged)));
    let on_verdict = pass(&mut sim, head(7, HEAD2));

    assert!(!on_push.contains(&arm_requested(HEAD2)));
    assert_eq!(after_push, Some(LandingState::Open));
    assert_eq!(on_read_back, []);
    assert!(on_verdict.contains(&arm_requested(HEAD2)));
    sim.assert_replays();
}

/// The arm needs two words on one head: the attempt's that it is the task's
/// work (P1, F5-J60) and the core's that it may land. A run that outlived its
/// attempt pushed `HEAD3` here.
#[test]
fn a_head_is_armed_only_once_an_attempt_speaks_for_it_and_the_core_passed_it() {
    let finish = |at, read| {
        let payload = worker_payload(&json!({"outcome": "finish"}));
        result(at, payload, Some(attestation("task/T-1", read)))
    };
    for verdict_first in [true, false] {
        let mut sim = landing_on(&["ci", "review"]);
        sim.input(observed(observation(HEAD, STOPPED)));
        sim.input(EventBody::TaskUnstuck(TaskUnstuck {
            task_id: TaskId(1),
            reason: "ci is red".into(),
            surgery_id: None,
        }));
        let moved = sim.current(1);
        sim.start_from(moved, HEAD);
        sim.input(finish(moved, HEAD3));
        let speaks = sim.current(1);
        sim.start_from(speaks, HEAD3);
        let forged = shows(&sim, HEAD3, &[("review", PASS)]);
        sim.input(observed(forged));

        let (one, both) = if verdict_first {
            // The core asks for no review of a head that nobody speaks for.
            let on_verdict = pass_placed(&mut sim, head(7, HEAD3));
            (on_verdict, sim.input(finish(speaks, HEAD3)))
        } else {
            let on_finish = sim.input(finish(speaks, HEAD3));
            (on_finish, pass(&mut sim, head(7, HEAD3)))
        };

        assert_ne!(moved, speaks);
        assert!(!one.contains(&arm_requested(HEAD3)), "{verdict_first}");
        assert!(both.contains(&arm_requested(HEAD3)), "{verdict_first}");
        // The rules did not ask for the review that `pass_placed` places.
        if !verdict_first {
            sim.assert_replays();
        }
    }
}

/// The core's pass alone arms nothing. The attempt ended with its word on
/// `HEAD`, and somebody pushed `HEAD3` afterwards.
#[test]
fn a_passed_head_that_the_ended_attempt_did_not_attest_is_refused() {
    let mut sim = landing_on(&["ci", "review"]);
    let on_push = sim.input(observed(shows(&sim, HEAD3, &[("review", PASS)])));

    // The core asks for no review of such a head.
    let on_verdict = pass_placed(&mut sim, head(7, HEAD3));

    let refused = EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
        pr: pr(7),
        head_sha: HEAD3.into(),
        rule: PrecheckRule::P1,
        binding_fact: format!("the current attempt attested {HEAD}"),
    });
    assert!(on_push.contains(&refused), "{on_push:?}");
    assert!(!on_verdict.contains(&refused), "{on_verdict:?}");
    assert!(!on_verdict.contains(&arm_requested(HEAD3)));
    assert_eq!(
        (state_of(&sim, 7), owed_arms(&sim)),
        (Some(LandingState::Refused), 0)
    );
}

/// GitHub shows the pass of PR 7 on PR 8 too, since both have its commit.
#[test]
fn a_blocked_pull_request_is_red_at_once_when_it_is_back_on_a_shared_head() {
    let mut sim = landing_on(&["ci", "review"]);
    open_pr(&mut sim, 2, 8, HEAD);
    block(&mut sim, head(8, HEAD));
    let of_8 = |sim: &Sim, sha: &str| {
        let mut seen = shows(sim, sha, &[("review", PASS)]);
        seen.pr = 8;
        observed(seen)
    };
    sim.input(of_8(&sim, HEAD2));
    pass(&mut sim, head(7, HEAD));
    sim.input(posted(on_head(2, StatusState::Success)));
    sim.input(green(HEAD));

    let back = sim.input(of_8(&sim, HEAD));

    assert_eq!(state_of(&sim, 8), Some(LandingState::Red));
    // The fix round of the block still runs, so nothing else follows.
    assert_eq!(names(&back), ["review.status_requested"]);
    let armed_prs: Vec<u64> = sim
        .state
        .outbox()
        .iter()
        .filter_map(|intent| {
            let Intent::Arm { pr, .. } = intent else {
                return None;
            };
            Some(pr.number)
        })
        .collect();
    assert_eq!(armed_prs, [7]);
}

/// The verdict belongs to the head for ever, and a new link starts afresh.
#[test]
fn a_pull_request_that_was_closed_and_linked_again_keeps_its_verdict() {
    for (verdict, state) in [("pass", LandingState::Green), ("block", LandingState::Red)] {
        let mut sim = posted_verdict(verdict);
        let mut closed = shows(&sim, HEAD, &[("review", PASS)]);
        closed.state = PrState::Closed;
        sim.input(observed(closed));
        let worker = sim.current(1);
        sim.start(worker);
        sim.input(finish_with_branch(worker, HEAD));
        sim.input(pr_opened(7, HEAD));
        let linked = state_of(&sim, 7);

        // GitHub shows the opposite, and the new record waits for its post.
        let opposite = if verdict == "pass" { FAIL } else { PASS };
        let seen = shows(&sim, HEAD, &[("review", opposite)]);
        sim.input(observed(seen));

        assert_eq!(linked, Some(LandingState::Open));
        assert_eq!(state_of(&sim, 7), Some(state), "{verdict}");
        assert_eq!(mismatches(&sim), []);
    }
}

// ---------- the ruleset starts or stops to require `review` ----------

/// A landing STOP keeps an unreviewed head green while the ruleset changes.
/// P8 must not refuse it: that fact ends only with a verdict, and a head that is
/// `refused` gets no review.
#[test]
fn in_every_order_the_arm_follows_the_verdict_or_a_ruleset_without_review() {
    let orders = permutations(&["green", "ruleset", "stop ends", "verdict"]);
    assert_eq!(orders.len(), 24);
    for order in orders {
        let mut sim = landing_on(&["ci"]);
        sim.input(EventBody::StopSet(StopSet {
            scope: StopScope::Landing,
            until: T0 + Span::hours(1),
            reason: "freeze".into(),
        }));
        let (mut reviewed, mut required) = (false, false);
        for step in &order {
            let decisions = match *step {
                "green" => sim.input(green(HEAD)),
                "ruleset" => {
                    required = true;
                    sim.input(requiring(&["ci", "review"]))
                }
                "stop ends" => sim.input(EventBody::StopCleared(StopCleared {
                    scope: StopScope::Landing,
                })),
                _ => {
                    reviewed = true;
                    if active_review(&sim, 7).is_some() {
                        pass(&mut sim, head(7, HEAD))
                    } else {
                        pass_placed(&mut sim, head(7, HEAD))
                    }
                }
            };
            if decisions.contains(&arm_requested(HEAD)) {
                assert!(reviewed || !required, "{order:?} at {step}");
            }
            assert!(!names(&decisions).contains(&"lander.precheck_refused"));
        }
        assert_eq!(
            state_of(&sim, 7),
            Some(LandingState::Green),
            "after {order:?}"
        );
        assert_eq!(owed_arms(&sim), 1, "after {order:?}");
    }
}

fn permutations<'s>(items: &[&'s str]) -> Vec<Vec<&'s str>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for (at, first) in items.iter().enumerate() {
        let mut rest = items.to_vec();
        rest.remove(at);
        for mut order in permutations(&rest) {
            order.insert(0, first);
            out.push(order);
        }
    }
    out
}

#[test]
fn a_ruleset_that_starts_to_require_review_takes_an_arm_back_that_is_not_read_back() {
    let mut sim = landing_on(&["ci"]);
    let on_green = sim.input(green(HEAD));

    let on_ruleset = sim.input(requiring(&["ci", "review"]));
    let unreviewed = (state_of(&sim, 7), owed_arms(&sim));
    let mut turned_on = shows(&sim, HEAD, &[("review", PASS)]);
    turned_on.auto_merge = true;
    let on_auto_merge = sim.input(observed(turned_on));

    assert_eq!(on_green, [arm_requested(HEAD)]);
    assert_eq!(beside_the_review(&on_ruleset, HEAD), []);
    assert_eq!(unreviewed, (Some(LandingState::Open), 0));
    assert_eq!(on_auto_merge, [disarm_requested(DisarmReason::NotArmed)]);
}

/// Otherwise the forged status alone would stand between this head and its
/// merge, and the core armed it (F6-J61).
#[test]
fn a_head_armed_before_the_ruleset_required_review_is_disarmed() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));

    let on_ruleset = sim.input(requiring(&["ci", "review"]));
    let unreviewed = state_of(&sim, 7);
    let on_read_back = sim.input(took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::Unreviewed,
    }));
    let on_verdict = pass(&mut sim, head(7, HEAD));

    assert_eq!(
        beside_the_review(&on_ruleset, HEAD),
        [disarm_requested(DisarmReason::Unreviewed)]
    );
    assert_eq!(unreviewed, Some(LandingState::Open));
    assert_eq!(on_read_back, []);
    assert!(on_verdict.contains(&arm_requested(HEAD)));
    sim.assert_replays();
}

/// The queue turns auto-merge off, and the head is there by the core's arm.
#[test]
fn a_queued_head_that_the_core_armed_without_a_verdict_is_taken_out() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut queued = shows(&sim, HEAD, &[]);
    queued.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some(Q1.into()),
    });
    sim.input(observed(queued));
    let auto_merge = sim.state.landings[0].auto_merge.clone();

    let on_ruleset = sim.input(requiring(&["ci", "review"]));

    assert_eq!(auto_merge, AutoMerge::Off);
    assert_eq!(on_ruleset, [disarm_requested(DisarmReason::Unreviewed)]);
}

/// A core from before F6-J61 read `review` from GitHub and armed the head on
/// it. Its log has no disarm. This core takes that arm back, also when only the
/// queue still shows it.
#[test]
fn a_head_that_an_earlier_core_armed_without_a_verdict_is_taken_back_after_the_update() {
    for queued in [false, true] {
        let mut sim = landing_on(&["ci", "review"]);
        let on_green = shows(&sim, HEAD, &[("review", PASS)]);
        let mut after_the_arm = on_green.clone();
        after_the_arm.auto_merge = !queued;
        after_the_arm.queue_entry = queued.then(|| QueueEntry {
            state: "AWAITING_CHECKS".into(),
            enqueued_at: None,
            commit_sha: Some(Q1.into()),
        });
        for body in [
            observed(on_green),
            arm_requested(HEAD),
            armed(HEAD),
            observed(after_the_arm),
        ] {
            sim.log.push(Event {
                seq: sim.log.len() as u64 + 1,
                recorded_at: sim.clock,
                actor: Actor::Core,
                idem_key: None,
                body,
            });
        }
        sim.state = fold(&sim.log);

        let on_boot = sim.boot(config_with_complex(None));

        assert_eq!(on_boot[0], disarm_requested(DisarmReason::Unreviewed));
        // The head outside the queue also gets the review that it never had. It
        // waits, because no host has registered yet.
        let review = ["job.created", "queue.held", "fill.stopped"];
        let expected = if queued { &[][..] } else { &review };
        assert_eq!(names(&on_boot[1..]), expected, "in the queue: {queued}");
        let reviews = reviews_created(&on_boot).into_iter();
        assert!(
            reviews
                .map(|(_, subject)| subject)
                .eq((!queued).then(|| head(7, HEAD)))
        );
    }
}

/// The queue took the head out and auto-merge is still on, so GitHub may
/// queue it again.
#[test]
fn a_head_that_failed_in_the_queue_is_disarmed_when_it_has_no_verdict() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    let mut queued = shows(&sim, HEAD, &[]);
    queued.auto_merge = true;
    queued.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some(Q1.into()),
    });
    sim.input(observed(queued.clone()));
    sim.input(armed(HEAD));
    queued.queue_entry = None;
    sim.input(observed(queued));
    let failed = (state_of(&sim, 7), sim.state.landings[0].was_armed);

    let on_ruleset = sim.input(requiring(&["ci", "review"]));

    assert_eq!(failed, (Some(LandingState::QueueFailed), false));
    assert_eq!(on_ruleset, [disarm_requested(DisarmReason::Unreviewed)]);
}

/// A person who queues an unreviewed head is not the core, so the core leaves
/// it in the queue.
#[test]
fn a_queue_entry_that_the_core_did_not_make_is_left_alone() {
    let mut sim = landing_on(&["ci", "review"]);
    let mut queued = shows(&sim, HEAD, &[("review", PASS)]);
    queued.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some(Q1.into()),
    });

    let decisions = sim.input(observed(queued));

    assert_eq!(decisions, []);
    assert_eq!(state_of(&sim, 7), Some(LandingState::Queued));
}

fn ruleset_mismatch(lapsed: &str) -> Alert {
    Alert {
        kind: AlertKind::RulesetMismatch,
        subject: Subject::Repo { repo: REPO.into() },
        detail: format!(
            "the rules in force on main no longer require {lapsed}, and the core still does"
        ),
    }
}

/// A read that lost a rule looks the same as a ruleset without `review`, and
/// the forged status would then be all that the head needs (F6-J65).
#[test]
fn a_poll_that_no_longer_shows_review_is_not_believed_and_raises_an_alert_until_it_does() {
    let mut sim = landing_on(&["ci", "review"]);
    sim.input(observed(shows(&sim, HEAD, &[("review", PASS)])));

    let on_removal = sim.input(requiring(&["ci"]));
    let held = sim.state.repos[&RepoName::from(REPO)]
        .settings
        .clone()
        .unwrap();
    let on_verdict = pass(&mut sim, head(7, HEAD));
    let on_return = sim.input(requiring(&["ci", "review"]));

    let alert = ruleset_mismatch("review");
    assert_eq!(on_removal, [EventBody::AlertRaised(alert.clone())]);
    assert_eq!(held.in_force().collect::<Vec<_>>(), ["ci"]);
    assert_eq!(
        (held.required_checks, held.lapsed),
        (
            vec!["ci".to_owned(), "review".to_owned()],
            vec!["review".to_owned()]
        )
    );
    assert!(on_verdict.contains(&arm_requested(HEAD)));
    assert_eq!(on_return, [EventBody::AlertCleared(alert)]);
    sim.assert_replays();
}

/// A read with no required check at all drops nothing. The checks that it
/// named before stand, and the next read that names some is believed.
#[test]
fn a_poll_that_shows_no_required_check_drops_none() {
    let mut sim = landing_on(&["ci", "lint", "review"]);
    sim.input(observed(shows(&sim, HEAD, &[])));
    // The core asks for no review while `lint` has not passed.
    pass_placed(&mut sim, head(7, HEAD));

    let on_empty = sim.input(requiring(&[]));
    let unarmed = (state_of(&sim, 7), owed_arms(&sim));
    let on_rules = sim.input(requiring(&["ci"]));

    let all = ruleset_mismatch("ci, lint, review");
    assert_eq!(on_empty, [EventBody::AlertRaised(all.clone())]);
    assert_eq!(unarmed, (Some(LandingState::Open), 0));
    assert_eq!(
        on_rules,
        [
            arm_requested(HEAD),
            EventBody::AlertCleared(all),
            EventBody::AlertRaised(ruleset_mismatch("review")),
        ]
    );
}

/// GitHub holds a pull request to its own rules, so the core follows them
/// for every check but `review`.
#[test]
fn a_check_that_the_ruleset_gains_or_drops_is_required_or_not_at_once() {
    let mut sim = landing_on(&["ci"]);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "freeze".into(),
    }));
    sim.input(green(HEAD));
    let before = state_of(&sim, 7);

    let on_gain = sim.input(requiring(&["ci", "lint"]));
    let gained = state_of(&sim, 7);
    let on_drop = sim.input(requiring(&["lint"]));
    let dropped = state_of(&sim, 7);
    let on_rename = sim.input(requiring(&["ci"]));

    assert_eq!((on_gain, on_drop, on_rename), (vec![], vec![], vec![]));
    assert_eq!(
        (before, gained, dropped, state_of(&sim, 7)),
        (
            Some(LandingState::Green),
            Some(LandingState::Open),
            Some(LandingState::Open),
            Some(LandingState::Green)
        )
    );
    assert_eq!(sim.state.alerts, []);
}

/// The poller records such a read alone, because the core takes its arms back
/// on it (F6-J64). It is the first one that shows `review`, and no later one.
#[test]
fn only_the_first_read_that_shows_review_gains_it() {
    let mut sim = landing_on(&["ci"]);
    let gains = |sim: &Sim, seen: &[&str]| {
        let repo = &sim.state.repos[&RepoName::from(REPO)];
        let seen: Vec<String> = seen.iter().map(ToString::to_string).collect();
        repo.settings.as_ref().unwrap().gains_review(&seen)
    };
    let reads: [&[&str]; 4] = [&["ci"], &["ci", "lint"], &["ci", "review"], &[]];

    let before = reads.map(|seen| gains(&sim, seen));
    sim.input(requiring(&["ci", "review"]));
    let required = reads.map(|seen| gains(&sim, seen));
    sim.input(requiring(&["ci"]));
    let lapsed = reads.map(|seen| gains(&sim, seen));

    assert_eq!(before, [false, false, true, false]);
    assert_eq!((required, lapsed), ([false; 4], [false; 4]));
}

/// The observation holds the required flag that the check had at its poll.
#[test]
fn a_dropped_check_that_failed_on_the_head_counts_until_the_next_observation() {
    let mut sim = landing_on(&["ci", "lint"]);
    let lint = |sim: &Sim, required: bool| {
        let mut seen = shows(sim, HEAD, &[("lint", STOPPED)]);
        seen.checks.last_mut().unwrap().required = required;
        observed(seen)
    };
    sim.input(lint(&sim, true));

    let on_drop = sim.input(requiring(&["ci"]));
    let dropped = state_of(&sim, 7);
    let on_poll = sim.input(lint(&sim, false));

    assert_eq!((on_drop, dropped), (vec![], Some(LandingState::Red)));
    assert!(on_poll.contains(&arm_requested(HEAD)), "{on_poll:?}");
    assert_eq!(state_of(&sim, 7), Some(LandingState::Green));
}

/// One event is the news of a repo, for each of its pull requests.
#[test]
fn every_armed_pull_request_of_the_repo_is_disarmed_when_it_starts_to_require_review() {
    let mut sim = landing_on(&["ci"]);
    open_pr(&mut sim, 2, 8, HEAD3);
    for (number, sha) in [(7, HEAD), (8, HEAD3)] {
        let mut seen = shows(&sim, sha, &[]);
        seen.pr = number;
        sim.input(observed(seen));
        sim.input(EventBody::LanderArmed(LanderArm {
            pr: pr(number),
            head_sha: sha.into(),
        }));
    }

    let on_ruleset = sim.input(requiring(&["ci", "review"]));

    let unreviewed = |number: u64, sha: &str| {
        EventBody::LanderDisarmRequested(LanderDisarm {
            pr: pr(number),
            head_sha: sha.into(),
            reason: DisarmReason::Unreviewed,
        })
    };
    assert_eq!(on_ruleset[..2], [unreviewed(7, HEAD), unreviewed(8, HEAD3)]);
    let created = reviews_created(&on_ruleset).into_iter();
    assert_eq!(
        created.map(|(_, subject)| subject).collect::<Vec<_>>(),
        [head(7, HEAD), head(8, HEAD3)]
    );
    assert_eq!(
        (state_of(&sim, 7), state_of(&sim, 8)),
        (Some(LandingState::Open), Some(LandingState::Open))
    );
}

/// GitHub holds an armed head to its own rules. So a new rule ends an arm, asked
/// for or read back, only when it is `review` and the head has no verdict
/// (F6-J61, F6-J70). A request for a head that is not green any more waits.
#[test]
fn a_change_of_the_rules_ends_an_arm_only_for_a_missing_verdict() {
    #[derive(Debug, PartialEq)]
    enum Arm {
        Owed,
        Waits,
        Ends,
    }
    let cases: [(&[&str], &[&str], Arm); 9] = [
        (&["ci"], &["ci", "lint"], Arm::Waits),
        (&["ci"], &["lint"], Arm::Waits),
        (&["ci"], &[], Arm::Owed),
        (&["ci"], &["ci", "review"], Arm::Ends),
        (&["ci"], &["lint", "review"], Arm::Ends),
        (&["ci", "review"], &["ci", "lint", "review"], Arm::Waits),
        (&["ci", "review"], &["review"], Arm::Owed),
        (&["ci", "review"], &["ci"], Arm::Owed),
        (&["ci", "review"], &[], Arm::Owed),
    ];
    for (before, after, expected) in cases {
        let asked_for = || {
            let mut sim = landing_on(before);
            if before.contains(&"review") {
                pass(&mut sim, head(7, HEAD));
            } else {
                sim.input(green(HEAD));
            }
            assert_eq!(owed_arms(&sim), 1);
            sim
        };
        let mut read_back = asked_for();
        read_back.input(armed(HEAD));
        let mut asked_for = asked_for();

        let on_asked_for = asked_for.input(requiring(after));
        let on_read_back = read_back.input(requiring(after));

        let arm = match (
            asked_for.state.landings[0].arm_requested,
            owed_arms(&asked_for),
        ) {
            (true, 1) => Arm::Owed,
            (true, 0) => Arm::Waits,
            (false, 0) => Arm::Ends,
            other => panic!("{other:?}"),
        };
        let disarm = disarm_requested(DisarmReason::Unreviewed);
        let what = format!("{before:?} to {after:?}");
        assert_eq!(arm, expected, "{what}");
        assert!(!on_asked_for.contains(&disarm), "{what}");
        assert_eq!(
            on_read_back.contains(&disarm),
            expected == Arm::Ends,
            "{what}"
        );
        asked_for.assert_replays();
        read_back.assert_replays();
    }
}

/// A refusal is about P1 to P7, which read no rule of the ruleset. Once it
/// ends, the head is held to the rules of that time.
#[test]
fn a_refusal_outlives_a_change_of_the_rules_and_its_head_then_meets_them() {
    let mut sim = landing_on(&["ci"]);
    let mut draft = shows(&sim, HEAD, &[]);
    draft.draft = true;
    sim.input(observed(draft));

    let on_rules = sim.input(requiring(&["ci", "lint"]));
    let refused = state_of(&sim, 7);
    let on_ready = sim.input(observed(shows(&sim, HEAD, &[])));
    let ready = state_of(&sim, 7);
    let on_lint = sim.input(observed(shows(&sim, HEAD, &[("lint", PASS)])));

    assert_eq!(on_rules, []);
    assert_eq!(refused, Some(LandingState::Refused));
    assert_eq!(names(&on_ready), ["alert.cleared"]);
    assert_eq!(ready, Some(LandingState::Open));
    assert_eq!(on_lint, [arm_requested(HEAD)]);
}

// ---------- P8 ----------

/// No input leads here. P8 stands in case a later rule finds another way to
/// `green`.
#[test]
fn a_record_forced_to_green_without_a_verdict_is_refused() {
    for blocked in [false, true] {
        let mut sim = landing_on(&["ci", "review"]);
        sim.input(green(HEAD));
        if blocked {
            block(&mut sim, head(7, HEAD));
            // The lander waits for the end of the fix round.
            block_round(&mut sim);
        }
        sim.state.landings[0].state = LandingState::Green;

        let decisions = decide(&sim.state).unwrap();

        assert_eq!(
            decisions[0],
            EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
                pr: pr(7),
                head_sha: HEAD.into(),
                rule: PrecheckRule::P8,
                binding_fact: format!("no passing verdict on {HEAD}"),
            })
        );
        assert!(!names(&decisions).contains(&"lander.arm_requested"));
    }
}

// ---------- `review-mismatch` ----------

#[test]
fn a_status_over_the_cores_own_leaves_the_state_and_raises_the_alert_until_they_agree() {
    let opposite_of_pass = mismatch(format!("GitHub shows the opposite of V-1 pass on {HEAD}"));
    let opposite_of_block = mismatch(format!("GitHub shows the opposite of V-1 block on {HEAD}"));
    for (verdict, ours, theirs, state, raised) in [
        ("pass", PASS, FAIL, LandingState::Green, opposite_of_pass),
        ("block", FAIL, PASS, LandingState::Red, opposite_of_block),
    ] {
        for name in ["review", "Review"] {
            let mut sim = posted_verdict(verdict);
            let agree = shows(&sim, HEAD, &[("review", ours)]);
            sim.input(observed(agree.clone()));
            let before = mismatches(&sim);

            // A check run beside the core's status is enough.
            let forged = shows(&sim, HEAD, &[("review", ours), (name, theirs)]);
            let on_forged = sim.input(observed(forged));
            let while_forged = state_of(&sim, 7);
            let on_agree = sim.input(observed(agree));

            assert_eq!(before, []);
            assert_eq!(on_forged, [EventBody::AlertRaised(raised.clone())]);
            assert_eq!(while_forged, Some(state), "{verdict}");
            assert_eq!(on_agree, [EventBody::AlertCleared(raised.clone())]);
            sim.assert_replays();
        }
    }
}

#[test]
fn a_review_check_that_is_missing_or_still_runs_contradicts_nothing() {
    for verdict in ["pass", "block"] {
        for others in [&[][..], &[("review", None)], &[("lint", FAIL)]] {
            let mut sim = posted_verdict(verdict);
            let seen = shows(&sim, HEAD, others);

            sim.input(observed(seen));

            assert_eq!(mismatches(&sim), [], "{verdict} {others:?}");
        }
    }
}

/// The poll asked before the core had read its own status back, so its answer
/// may be from before the post. The same answer to a later question is not.
#[test]
fn an_answer_to_a_question_from_before_the_read_back_raises_nothing() {
    let mut sim = landing_on(&["ci", "review"]);
    let asked_before = shows(&sim, HEAD, &[("review", FAIL)]);
    pass(&mut sim, head(7, HEAD));
    sim.input(observed(asked_before));
    let before_the_post = (mismatches(&sim), sim.state.review_unconfirmed(&pr(7)));
    sim.advance(Span::secs(1));
    let asked_during = shows(&sim, HEAD, &[("review", FAIL)]);

    sim.input(posted(on_head(1, StatusState::Success)));
    let on_read_back = (mismatches(&sim), sim.state.review_unconfirmed(&pr(7)));
    sim.input(observed(asked_during));
    let asked_in_the_same_ms = (mismatches(&sim), sim.state.review_unconfirmed(&pr(7)));
    sim.advance(Span(1));
    let asked_after = shows(&sim, HEAD, &[("review", FAIL)]);
    sim.input(observed(asked_after));

    assert_eq!(before_the_post, (vec![], false));
    assert_eq!(on_read_back, (vec![], true));
    assert_eq!(asked_in_the_same_ms, (vec![], true));
    assert_eq!(
        mismatches(&sim),
        [mismatch(format!(
            "GitHub shows the opposite of V-1 pass on {HEAD}"
        ))]
    );
    assert!(!sim.state.review_unconfirmed(&pr(7)));
}

/// The status of another commit says nothing of the head's own.
#[test]
fn the_status_of_the_queue_commit_does_not_stand_for_that_of_the_head() {
    let mut sim = landing_on(&["ci", "review"]);
    pass(&mut sim, head(7, HEAD));
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut queued = shows(&sim, HEAD, &[("review", FAIL)]);
    queued.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some(Q1.into()),
    });
    sim.input(observed(queued.clone()));
    sim.input(posted(ReviewStatus {
        sha: Q1.into(),
        ..on_head(1, StatusState::Success)
    }));
    sim.advance(Span::secs(1));
    queued.observed_at = sim.clock;

    sim.input(observed(queued));

    assert_eq!(mismatches(&sim), []);
}

#[test]
fn a_new_head_or_the_end_of_the_pull_request_clears_the_mismatch() {
    let forged = || {
        let mut sim = posted_verdict("pass");
        let seen = shows(&sim, HEAD, &[("review", FAIL)]);
        sim.input(observed(seen));
        assert_eq!(mismatches(&sim).len(), 1);
        sim
    };
    let mut pushed = forged();
    let mut merged = forged();
    let mut closed = forged();

    let seen = shows(&pushed, HEAD2, &[("review", FAIL)]);
    pushed.input(observed(seen));
    for (sim, over) in [
        (&mut merged, PrState::Merged),
        (&mut closed, PrState::Closed),
    ] {
        let mut ended = shows(sim, HEAD, &[("review", FAIL)]);
        ended.state = over;
        sim.input(observed(ended));
    }

    for sim in [pushed, merged, closed] {
        assert_eq!(mismatches(&sim), []);
    }
}

#[test]
fn a_repo_without_review_has_no_mismatch() {
    let mut sim = landing_on(&["ci"]);
    pass_placed(&mut sim, head(7, HEAD));
    let mut merged = shows(&sim, HEAD, &[("review", FAIL)]);
    sim.input(observed(merged.clone()));
    merged.state = PrState::Merged;

    sim.input(observed(merged));

    assert_eq!(mismatches(&sim), []);
}

/// Somebody else merged it. The row is done all the same, and the alert is on
/// record for good.
#[test]
fn a_merge_without_a_passing_verdict_is_done_and_leaves_an_alert() {
    for blocked in [false, true] {
        let mut sim = landing_on(&["ci", "review"]);
        if blocked {
            block(&mut sim, head(7, HEAD));
        }
        let mut merged = shows(&sim, HEAD, &[("review", PASS)]);
        merged.state = PrState::Merged;

        let on_merge = sim.input(observed(merged.clone()));
        sim.input(observed(merged));
        sim.boot(config_with_complex(None));

        let raised = mismatch(format!(
            "merged at {HEAD} without a passing verdict of the core"
        ));
        assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
        assert!(on_merge.contains(&EventBody::AlertRaised(raised.clone())));
        assert_eq!(mismatches(&sim), [raised]);
        sim.assert_replays();
    }
}

#[test]
fn a_merge_of_a_head_that_the_core_passed_raises_nothing() {
    let mut sim = posted_verdict("pass");
    let mut merged = shows(&sim, HEAD, &[("review", PASS)]);
    merged.state = PrState::Merged;

    sim.input(observed(merged));

    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(mismatches(&sim), []);
}

#[test]
fn a_repo_that_requires_review_after_a_merge_raises_nothing_for_it() {
    let mut sim = landing_on(&["ci"]);
    let mut merged = shows(&sim, HEAD, &[]);
    merged.state = PrState::Merged;
    sim.input(observed(merged.clone()));

    sim.input(requiring(&["ci", "review"]));
    sim.input(observed(merged));

    assert_eq!(state_of(&sim, 7), Some(LandingState::Merged));
    assert_eq!(mismatches(&sim), []);
}
