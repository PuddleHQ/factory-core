//! Flow 6 §3.3 and §3.5, group 8: which commit gets the core's verdict as the
//! status `review`, and when. A wrong one lets GitHub merge unreviewed code.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::ReviewPost;
use fc_domain::*;
use serde_json::json;

const Q1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const Q2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const Q3: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn landing() -> Sim {
    landing_on(&["ci", "review"])
}

/// The result of a review that is running.
fn passes(review: AttemptRef) -> EventBody {
    let payload = json!({"verdict": "pass", "findings": [], "summary": "reviewer's word"});
    result(review, review_result(&payload), None)
}

/// PR 7 at `sha` in the merge queue, whose entry names `commit`.
fn in_queue(sha: &str, commit: Option<&str>) -> EventBody {
    let mut seen = seen(7, sha);
    seen.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: commit.map(str::to_owned),
    });
    observed(seen)
}

/// The core asks for the arm of `HEAD` again. Its read-back counts only
/// with this request before it (F6-J70).
fn arm_requested() -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    })
}

/// PR 7 at `HEAD`, passed as V-1, and armed by the core.
fn passed_and_armed() -> Sim {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    sim.input(observed(seen(7, HEAD)));
    sim.input(armed(HEAD));
    sim
}

/// The status of V-`judgment` for PR 7 at `HEAD`, on `sha`.
fn status(judgment: u64, sha: &str, state: StatusState) -> ReviewStatus {
    ReviewStatus {
        repo: REPO.into(),
        pr: 7,
        sha: sha.into(),
        head_sha: HEAD.into(),
        state,
        judgment_id: JudgmentId(judgment),
    }
}

fn success(judgment: u64, sha: &str) -> ReviewStatus {
    status(judgment, sha, StatusState::Success)
}

fn requested(decisions: &[EventBody]) -> Vec<ReviewStatus> {
    decisions
        .iter()
        .filter_map(|body| {
            let EventBody::ReviewStatusRequested(status) = body else {
                return None;
            };
            Some(status.clone())
        })
        .collect()
}

/// Every status that the log asks for, in order.
fn all_requested(sim: &Sim) -> Vec<ReviewStatus> {
    let bodies: Vec<EventBody> = sim.log.iter().map(|event| event.body.clone()).collect();
    requested(&bodies)
}

/// What the effect runner is to post now.
fn owed(sim: &Sim) -> Vec<ReviewStatus> {
    sim.state
        .outbox()
        .into_iter()
        .filter_map(|intent| {
            let Intent::PostStatus { status, .. } = intent else {
                return None;
            };
            Some(status)
        })
        .collect()
}

/// The text of each status to post.
fn descriptions(sim: &Sim) -> Vec<String> {
    sim.state
        .outbox()
        .into_iter()
        .filter_map(|intent| {
            let Intent::PostStatus { description, .. } = intent else {
                return None;
            };
            Some(description)
        })
        .collect()
}

fn landing_stop(until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until,
        reason: "freeze".into(),
    })
}

#[test]
fn notes_on_the_current_head_are_a_success_on_it_in_the_pass_of_the_verdict() {
    let mut sim = landing();

    let decisions = judge(&mut sim, head(7, HEAD), "notes", &[false]);

    assert_eq!(
        names(&decisions),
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
    let stored = serde_json::to_value(&decisions[5]).unwrap();
    assert_eq!(
        stored,
        json!({
            "type": "review.status_requested",
            "version": 1,
            "payload": {
                "repo": REPO, "pr": 7, "sha": HEAD, "head_sha": HEAD,
                "state": "success", "judgment_id": "V-1"
            }
        })
    );
    assert_eq!(owed(&sim), [success(1, HEAD)]);
    let job = sim.state.judgments[&JudgmentId(1)].job_id;
    assert_eq!(
        descriptions(&sim),
        [format!("V-1 notes by {job}: 1 finding, 0 blocking")]
    );
    sim.assert_replays();
}

#[test]
fn a_block_is_a_failure_and_a_pass_a_success_in_the_cores_own_words() {
    let mut blocked = landing();
    let on_block = block(&mut blocked, head(7, HEAD));
    let mut passed = landing();
    let on_pass = pass(&mut passed, head(7, HEAD));

    assert_eq!(
        requested(&on_block),
        [status(1, HEAD, StatusState::Failure)]
    );
    assert_eq!(requested(&on_pass), [success(1, HEAD)]);
    let job = blocked.state.judgments[&JudgmentId(1)].job_id;
    assert_eq!(
        (descriptions(&blocked), descriptions(&passed)),
        (
            vec![format!("V-1 block by {job}: 2 findings, 1 blocking")],
            vec![format!("V-1 pass by {job}: 0 findings, 0 blocking")]
        )
    );
}

#[test]
fn a_verdict_on_a_head_that_moved_posts_nothing_until_that_head_is_back() {
    let mut sim = landing();
    let at = start_review(&mut sim, head(7, HEAD));
    sim.input(observed(seen(7, HEAD2)));

    let late = sim.input(result(
        at,
        review_result(&json!({"verdict": "pass", "summary": "s"})),
        None,
    ));
    let owed_then = owed(&sim);
    let back = sim.input(observed(seen(7, HEAD)));

    assert_eq!((requested(&late), owed_then), (vec![], vec![]));
    assert_eq!(requested(&back), [success(1, HEAD)]);
}

#[test]
fn a_verdict_for_another_pull_request_or_repo_posts_nothing() {
    for subject in [
        head(8, HEAD),
        ReviewSubject {
            repo: "acme/gadgets".into(),
            ..head(7, HEAD)
        },
    ] {
        let mut sim = landing();

        pass_placed(&mut sim, subject.clone());
        sim.input(observed(seen(7, HEAD)));

        assert_eq!(sim.state.judgments.len(), 1);
        assert_eq!(all_requested(&sim), [], "{subject:?}");
    }
}

#[test]
fn a_repo_that_does_not_require_review_gets_no_status_until_it_does() {
    let mut sim = landing_on(&["ci", "Review"]);

    let on_verdict = pass_placed(&mut sim, head(7, HEAD));
    let on_ruleset = sim.input(requiring(&["ci", "review"]));

    assert_eq!(requested(&on_verdict), []);
    assert_eq!(requested(&on_ruleset), [success(1, HEAD)]);
}

#[test]
fn each_commit_of_the_merge_queue_gets_one_status() {
    let mut sim = passed_and_armed();

    let no_commit = sim.input(in_queue(HEAD, None));
    let first = sim.input(in_queue(HEAD, Some(Q1)));
    let owed_first = owed(&sim);
    let rebuilt = sim.input(in_queue(HEAD, Some(Q2)));
    let owed_rebuilt = owed(&sim);
    let again = sim.input(in_queue(HEAD, Some(Q1)));

    assert_eq!(requested(&no_commit), []);
    assert_eq!(requested(&first), [success(1, Q1)]);
    assert_eq!(owed_first, [success(1, HEAD), success(1, Q1)]);
    assert_eq!(requested(&rebuilt), [success(1, Q2)]);
    assert_eq!(owed_rebuilt, [success(1, HEAD), success(1, Q2)]);
    assert_eq!(requested(&again), []);
    assert_eq!(owed(&sim), [success(1, HEAD), success(1, Q1)]);
    sim.assert_replays();
}

/// GitHub takes 1,000 statuses per commit and context.
#[test]
fn a_status_that_was_posted_is_never_asked_for_again() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));
    let on_read_back = [
        sim.input(posted(success(1, HEAD))),
        sim.input(posted(success(1, Q1))),
    ];
    let after = owed(&sim);

    sim.boot(config_with_complex(None));
    // Somebody else posted a failure over it, and the entry is built again.
    let mut covered = seen(7, HEAD);
    covered.checks[1].conclusion = Some(Conclusion::Failure);
    sim.input(observed(covered));
    sim.input(observed(seen(7, HEAD2)));
    sim.input(observed(seen(7, HEAD)));
    sim.input(armed(HEAD));
    sim.input(in_queue(HEAD, Some(Q1)));

    assert_eq!(on_read_back, [vec![], vec![]]);
    assert_eq!((after, owed(&sim)), (vec![], vec![]));
    assert_eq!(all_requested(&sim), [success(1, HEAD), success(1, Q1)]);
    let post = |sha: &str| ReviewPost {
        sha: sha.into(),
        state: StatusState::Success,
        judgment_id: JudgmentId(1),
        posted_at: Some(T0),
    };
    assert_eq!(sim.state.landings[0].review_posts, [post(HEAD), post(Q1)]);
}

#[test]
fn a_read_back_of_another_status_leaves_the_one_that_is_owed() {
    let mut sim = passed_and_armed();
    let mut of_another_pr = success(1, HEAD);
    of_another_pr.pr = 8;

    for other in [of_another_pr, success(2, HEAD), success(1, Q1)] {
        sim.input(posted(other));
    }

    assert_eq!(owed(&sim), [success(1, HEAD)]);
}

/// Without its own arm the core does not know who queued the head.
#[test]
fn a_queue_entry_of_a_head_that_the_core_did_not_arm_gets_no_status() {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    sim.input(observed(seen(7, HEAD)));

    let not_armed = sim.input(in_queue(HEAD, Some(Q1)));

    assert_eq!(requested(&not_armed), []);
    assert_eq!(owed(&sim), [success(1, HEAD)]);
}

/// Auto-merge on with a live attempt is taken back. From the request of the
/// disarm on, the queue's commit gets nothing, also when the read-back of a
/// late arm comes between.
#[test]
fn a_disarm_takes_the_queue_commit_back_until_the_core_arms_again() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));
    let before = owed(&sim);
    let disarm = LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::LiveAttempt,
    };

    sim.input(EventBody::LanderDisarmRequested(disarm.clone()));
    let pending = owed(&sim);
    sim.input(armed(HEAD));
    let rebuilt = sim.input(in_queue(HEAD, Some(Q2)));
    let on_disarm = sim.input(took_out(disarm));
    let after = sim.input(in_queue(HEAD, Some(Q2)));
    sim.input(observed(seen(7, HEAD)));
    sim.input(arm_requested());
    sim.input(armed(HEAD));
    let armed_again = sim.input(in_queue(HEAD, Some(Q2)));

    assert_eq!(before, [success(1, HEAD), success(1, Q1)]);
    assert_eq!(pending, [success(1, HEAD)]);
    for decisions in [rebuilt, on_disarm, after] {
        assert_eq!(requested(&decisions), []);
    }
    assert_eq!(requested(&armed_again), [success(1, Q2)]);
}

/// The core may have armed the head before the ruleset required `review`.
#[test]
fn a_queue_entry_of_an_armed_head_without_a_passing_verdict_gets_no_success() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    sim.input(requiring(&["ci", "review"]));

    let unreviewed = sim.input(in_queue(HEAD, Some(Q1)));
    let on_block = block(&mut sim, head(7, HEAD));

    assert_eq!(requested(&unreviewed), []);
    assert_eq!(
        requested(&on_block),
        [status(1, HEAD, StatusState::Failure)]
    );
}

/// Whoever opens the pull request again and queues it is not the core.
#[test]
fn a_pull_request_that_was_closed_or_merged_is_not_armed_by_the_core_any_more() {
    for over in [PrState::Closed, PrState::Merged] {
        let mut sim = passed_and_armed();
        let mut ended = seen(7, HEAD);
        ended.state = over;
        sim.input(observed(ended));

        let queued_by_another = sim.input(in_queue(HEAD, Some(Q1)));

        assert_eq!(requested(&queued_by_another), [], "{over:?}");
        assert_eq!(owed(&sim), [success(1, HEAD)], "{over:?}");
    }
}

#[test]
fn a_head_that_the_queue_took_out_needs_a_new_arm_of_the_core() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));
    sim.input(observed(seen(7, HEAD)));
    let after_failure = sim.state.landings[0].state;

    let queued_by_another = sim.input(in_queue(HEAD, Some(Q2)));
    sim.input(arm_requested());
    let on_arm = sim.input(armed(HEAD));

    assert_eq!(after_failure, LandingState::QueueFailed);
    assert_eq!(requested(&queued_by_another), []);
    assert_eq!(requested(&on_arm), [success(1, Q2)]);
}

/// The core armed `HEAD`, and the push came before the read-back. The disarm
/// that follows would hold the queue's commit back too, so the record itself
/// says whether the new head counts as armed.
#[test]
fn a_late_read_back_of_the_arm_of_an_old_head_does_not_arm_the_new_one() {
    let mut sim = landing();
    sim.input(observed(seen(7, HEAD2)));
    pass_placed(&mut sim, head(7, HEAD2));

    sim.input(armed(HEAD));
    let counts_as_armed = sim.state.landings[0].was_armed;
    sim.input(in_queue(HEAD2, Some(Q1)));

    assert!(!counts_as_armed);
    let commits: Vec<String> = all_requested(&sim).into_iter().map(|s| s.sha).collect();
    assert_eq!(commits, [HEAD2]);
}

/// It is not known what GitHub does to the entry of a head that was pushed
/// over, nor which head its commit then holds.
#[test]
fn a_push_to_a_queued_pull_request_ends_the_arm_of_its_entry() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));

    let pushed = sim.input(in_queue(HEAD2, Some(Q1)));
    let owed_after_push = owed(&sim);
    let on_pass = pass_placed(&mut sim, head(7, HEAD2));
    let back = sim.input(in_queue(HEAD, Some(Q2)));

    let of_new_head = ReviewStatus {
        head_sha: HEAD2.into(),
        ..success(2, HEAD2)
    };
    assert_eq!((requested(&pushed), owed_after_push), (vec![], vec![]));
    assert_eq!(requested(&on_pass), [of_new_head]);
    assert_eq!(requested(&back), []);
    assert_eq!(owed(&sim), [success(1, HEAD)]);
}

#[test]
fn a_landing_stop_holds_the_status_of_a_queue_commit_and_not_that_of_a_head() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));
    let end = T0 + Span::mins(1);

    sim.input(landing_stop(end));
    let held = owed(&sim);
    // The queue builds again before the disarm gets there.
    let rebuilt = sim.input(in_queue(HEAD, Some(Q2)));
    sim.input(taken_out_by_the_stop());
    sim.input(observed(seen(7, HEAD)));
    open_pr(&mut sim, 2, 8, HEAD2);
    let of_another = pass(&mut sim, head(8, HEAD2));
    let on_end = sim.wait(Span::mins(1));
    sim.input(armed(HEAD));
    let on_entry = sim.input(in_queue(HEAD, Some(Q3)));

    let of_8 = ReviewStatus {
        pr: 8,
        head_sha: HEAD2.into(),
        ..success(2, HEAD2)
    };
    assert_eq!(held, [success(1, HEAD)]);
    assert_eq!(requested(&rebuilt), []);
    assert_eq!(requested(&of_another), slice(&of_8));
    assert!(on_end.contains(&arm_requested()));
    assert_eq!(requested(&on_end), []);
    assert_eq!(requested(&on_entry), [success(1, Q3)]);
    assert_eq!(owed(&sim), [success(1, HEAD), success(1, Q3), of_8]);
    sim.assert_replays();
}

fn taken_out_by_the_stop() -> EventBody {
    took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::LandingStop,
    })
}

fn slice(status: &ReviewStatus) -> &[ReviewStatus] {
    std::slice::from_ref(status)
}

/// The STOP takes the entry out, so the request that it finds in the outbox is
/// never carried out, also when the STOP ends before the disarm gets there.
#[test]
fn a_status_of_a_queue_commit_asked_for_before_a_landing_stop_is_never_posted() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, Some(Q1)));
    let before = owed(&sim);
    sim.input(landing_stop(T0 + Span::mins(1)));

    let on_end = sim.wait(Span::mins(1));
    let after_the_stop = owed(&sim);
    sim.input(taken_out_by_the_stop());

    assert_eq!(before, [success(1, HEAD), success(1, Q1)]);
    assert_eq!(requested(&on_end), []);
    assert_eq!(after_the_stop, [success(1, HEAD)]);
    assert_eq!(owed(&sim), [success(1, HEAD)]);
}

/// The status of V-`judgment` for PR 8 at `HEAD`, on that head.
fn on_8(judgment: u64, state: StatusState) -> ReviewStatus {
    ReviewStatus {
        pr: 8,
        ..status(judgment, HEAD, state)
    }
}

/// GitHub keeps a status per commit, so the success of one pull request
/// would show on the other, which the core blocked.
#[test]
fn a_block_on_one_of_two_pull_requests_with_the_same_head_stands_on_the_commit() {
    let failure = on_8(1, StatusState::Failure);
    let mut sim = landing();
    open_pr(&mut sim, 2, 8, HEAD);
    let on_block = block(&mut sim, head(8, HEAD));
    let on_pass = pass(&mut sim, head(7, HEAD));
    let while_blocked = owed(&sim);
    let held_by = |sim: &Sim, number| {
        let held = sim.state.reviews_held().remove(&pr(number));
        held.map(|(by, verdict)| (by.clone(), verdict))
    };
    let held = (held_by(&sim, 7), held_by(&sim, 8));
    let on_fix = sim.input(observed(seen(8, HEAD2)));
    let held_after_the_fix = held_by(&sim, 7);

    assert_eq!(requested(&on_block), slice(&failure));
    assert_eq!(requested(&on_pass), []);
    assert_eq!(while_blocked, slice(&failure));
    assert_eq!(held, (Some((pr(8), JudgmentId(1))), None));
    assert_eq!(requested(&on_fix), [success(2, HEAD)]);
    assert_eq!(held_after_the_fix, None);
}

/// The success of the other pull request went over its failure. The head is
/// green on GitHub then, and the core arms only the one that it passed.
#[test]
fn a_blocked_pull_request_that_is_back_on_a_shared_head_fails_it_again() {
    let mut sim = landing();
    open_pr(&mut sim, 2, 8, HEAD);
    let failure = on_8(1, StatusState::Failure);
    block(&mut sim, head(8, HEAD));
    sim.input(posted(failure.clone()));
    pass(&mut sim, head(7, HEAD));
    sim.input(observed(seen(8, HEAD2)));
    sim.input(posted(success(2, HEAD)));

    let back = sim.input(observed(seen(8, HEAD)));
    let mut due: Vec<Effect> = sim
        .state
        .outbox()
        .iter()
        .filter_map(Intent::effect)
        .collect();
    due.retain(|effect| matches!(effect, Effect::Arm { .. } | Effect::PostStatus { .. }));
    sim.input(posted(failure.clone()));
    let seen_again = sim.input(observed(seen(8, HEAD)));
    let away_again = sim.input(observed(seen(8, HEAD2)));

    assert_eq!(requested(&back), slice(&failure));
    assert_eq!(
        due,
        [
            Effect::Arm {
                pr: pr(7),
                head_sha: HEAD.into(),
            },
            Effect::PostStatus {
                pr: pr(8),
                sha: HEAD.into(),
                judgment_id: JudgmentId(1),
            }
        ]
    );
    assert_eq!(requested(&seen_again), []);
    assert_eq!(requested(&away_again), [success(2, HEAD)]);
    sim.assert_replays();
}

#[test]
fn a_block_after_the_pass_of_another_pull_request_covers_it_while_both_have_the_head() {
    let mut sim = landing();
    open_pr(&mut sim, 2, 8, HEAD);
    pass(&mut sim, head(7, HEAD));
    sim.input(posted(success(1, HEAD)));

    let on_block = block(&mut sim, head(8, HEAD));
    let while_blocked = owed(&sim);
    let on_fix = sim.input(observed(seen(8, HEAD2)));

    let failure = on_8(2, StatusState::Failure);
    assert_eq!(requested(&on_block), slice(&failure));
    assert_eq!(while_blocked, slice(&failure));
    assert_eq!(requested(&on_fix), [success(1, HEAD)]);
}

/// Two passes say the same of the commit, so neither covers the other.
#[test]
fn two_passes_on_one_head_are_posted_once_each() {
    let mut sim = landing();
    open_pr(&mut sim, 2, 8, HEAD);
    pass(&mut sim, head(7, HEAD));
    pass(&mut sim, head(8, HEAD));
    sim.input(observed(seen(8, HEAD)));

    assert_eq!(
        all_requested(&sim),
        [success(1, HEAD), on_8(2, StatusState::Success)]
    );
}

/// `core status` names a hold only where a success is to come.
#[test]
fn a_pull_request_that_is_over_or_needs_no_review_is_held_by_nothing() {
    let held_on = |checks: &[&str]| {
        let mut sim = landing_on(checks);
        open_pr(&mut sim, 2, 8, HEAD);
        block_placed(&mut sim, head(8, HEAD));
        pass_placed(&mut sim, head(7, HEAD));
        sim
    };
    let holder = |sim: &Sim| {
        let held = sim.state.reviews_held().remove(&pr(7));
        held.map(|(by, _)| by.clone())
    };
    let mut closed = held_on(&["ci", "review"]);
    let while_open = holder(&closed);
    let mut ended = seen(7, HEAD);
    ended.state = PrState::Closed;
    closed.input(observed(ended));

    assert_eq!(while_open, Some(pr(8)));
    assert_eq!(holder(&closed), None);
    assert_eq!(holder(&held_on(&["ci"])), None);
}

#[test]
fn only_an_open_pull_request_of_the_same_repo_and_head_holds_a_success_back() {
    let mut closed = landing();
    open_pr(&mut closed, 2, 8, HEAD);
    block(&mut closed, head(8, HEAD));
    let mut seen_closed = seen(8, HEAD);
    seen_closed.state = PrState::Closed;
    closed.input(observed(seen_closed));
    let beside_closed = pass(&mut closed, head(7, HEAD));

    let mut elsewhere = landing();
    open_pr(&mut elsewhere, 2, 8, HEAD2);
    block(&mut elsewhere, head(8, HEAD2));
    let beside_another_head = pass(&mut elsewhere, head(7, HEAD));

    assert_eq!(requested(&beside_closed), [success(2, HEAD)]);
    assert_eq!(requested(&beside_another_head), [success(2, HEAD)]);
}

/// The commit of a fork is the same commit, and its statuses are its own.
#[test]
fn a_block_in_another_repo_with_the_same_head_holds_nothing_back() {
    let mut sim = landing();
    let gadgets = RepoName::from("acme/gadgets");
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: gadgets.clone(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    }));
    sim.input(EventBody::RepoSettingsApplied(RepoSettingsApplied {
        repo: gadgets.clone(),
        ruleset: "factory".into(),
        required_checks: vec!["ci".into(), "review".into()],
        auto_delete_branches: true,
        merge_queue: true,
    }));
    let mut second = task(2, Priority::P2);
    second.repo = gadgets.clone();
    sim.input(EventBody::TaskCreated(second));
    let at = sim.current(2);
    sim.start(at);
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-2", "head_sha": HEAD}
    }));
    let mut attested = attestation("task/T-2", HEAD);
    attested.repo = gadgets.clone();
    sim.input(result(at, payload, Some(attested)));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(2),
        repo: gadgets.clone(),
        number: 7,
        head_sha: HEAD.into(),
    }));
    let there = block_placed(
        &mut sim,
        ReviewSubject {
            repo: gadgets.clone(),
            ..head(7, HEAD)
        },
    );

    let here = pass(&mut sim, head(7, HEAD));

    assert_eq!(
        requested(&there),
        [ReviewStatus {
            repo: gadgets,
            ..status(1, HEAD, StatusState::Failure)
        }]
    );
    assert_eq!(requested(&here), [success(2, HEAD)]);
}

/// One head gets one verdict (F6-J25), so a second review changes neither the
/// record nor the status. The core never makes one.
#[test]
fn a_second_verdict_on_a_head_posts_nothing_over_the_first() {
    let mut pass_first = landing();
    pass(&mut pass_first, head(7, HEAD));
    let on_block = block_placed(&mut pass_first, head(7, HEAD));
    let mut block_first = landing();
    block(&mut block_first, head(7, HEAD));
    let on_pass = pass_placed(&mut block_first, head(7, HEAD));

    assert_eq!(
        (requested(&on_block), requested(&on_pass)),
        (vec![], vec![])
    );
    assert_eq!(owed(&pass_first), [success(1, HEAD)]);
    assert_eq!(owed(&block_first), [status(1, HEAD, StatusState::Failure)]);
}

#[test]
fn a_pull_request_that_merged_or_closed_gets_no_status_until_it_is_open_again() {
    for over in [PrState::Merged, PrState::Closed] {
        let mut sim = landing();
        // The review ran when the pull request ended, and its verdict comes
        // before the death that the cancel ordered.
        let review = start_review(&mut sim, head(7, HEAD));
        let mut ended = seen(7, HEAD);
        ended.state = over;
        sim.input(observed(ended));

        let on_verdict = sim.input(passes(review));
        let reopened = sim.input(observed(seen(7, HEAD)));

        assert_eq!(requested(&on_verdict), [], "{over:?}");
        assert_eq!(requested(&reopened), [success(1, HEAD)], "{over:?}");
    }
}

// ---------- a review that is cancelled (§3.1) ----------

/// What a push that nobody attested does to a head under review.
const CANCELLED_AND_REFUSED: [&str; 3] = [
    "lander.precheck_refused",
    "attempt.kill_ordered",
    "alert.raised",
];

fn job_state(sim: &Sim, review: AttemptRef) -> Option<JobState> {
    sim.state.jobs.get(&review.job_id).map(|job| job.state)
}

#[test]
fn a_verdict_that_overtakes_the_kill_is_posted_once_its_head_is_back() {
    let mut sim = landing();
    let review = start_review(&mut sim, head(7, HEAD));
    let moved = sim.input(observed(seen(7, HEAD2)));

    let on_verdict = sim.input(passes(review));
    let back = sim.input(observed(seen(7, HEAD)));

    assert_eq!(names(&moved), CANCELLED_AND_REFUSED);
    assert_eq!(sim.state.judgments.len(), 1);
    assert_eq!(requested(&on_verdict), []);
    assert_eq!(requested(&back), [success(1, HEAD)]);
    assert_eq!(job_state(&sim, review), Some(JobState::Succeeded));
    sim.assert_replays();
}

#[test]
fn a_verdict_after_the_end_of_a_cancelled_review_is_neither_recorded_nor_posted() {
    let mut sim = landing();
    let review = start_review(&mut sim, head(7, HEAD));
    sim.input(observed(seen(7, HEAD2)));
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(570)).tick();
    assert_eq!(job_state(&sim, review), Some(JobState::Cancelled));
    sim.input(register("h1", 16, &[]));

    let on_verdict = sim.input(passes(review));
    let back = sim.input(observed(seen(7, HEAD)));

    assert_eq!(names(&on_verdict), Vec::<&str>::new());
    assert_eq!(sim.state.judgments.len(), 0);
    assert_eq!(requested(&back), []);
    assert_eq!(job_state(&sim, review), Some(JobState::Cancelled));
}

/// The status rests on the verdict and not on the job (F6-J42). The core
/// makes no second review of a head, so the test places it.
#[test]
fn a_cancel_neither_drops_nor_repeats_the_status_of_an_earlier_verdict() {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    let second = start_placed_review(&mut sim, head(7, HEAD));

    let moved = sim.input(observed(seen(7, HEAD2)));
    let while_away = owed(&sim);
    let back = sim.input(observed(seen(7, HEAD)));
    let on_death = sim.input(death(second, Cause::Cancelled));

    assert_eq!(names(&moved), CANCELLED_AND_REFUSED);
    assert_eq!(while_away, []);
    assert_eq!(requested(&back), []);
    assert_eq!(owed(&sim), [success(1, HEAD)]);
    assert_eq!(
        names(&on_death),
        [
            "death.classified",
            "reservation.released",
            "job.finished",
            "cleanup.requested",
            "token.revoke_ordered"
        ]
    );
    assert_eq!(job_state(&sim, second), Some(JobState::Cancelled));
}

/// The new record of the pull request holds no request (F6-J53), so the
/// status is asked for once more. The read-back of the first post counts for
/// it: the commit and the verdict are the same.
#[test]
fn a_status_owed_when_the_pull_request_closed_is_asked_for_again_after_the_new_link() {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    sim.input(failed(HEAD, 12, 1_111));
    let mut closed = seen(7, HEAD);
    closed.state = PrState::Closed;
    sim.input(observed(closed));
    let while_closed = (owed(&sim), sim.state.failing_effects.clone());
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, HEAD));

    let on_link = sim.input(pr_opened(7, HEAD));
    let owed_again = owed(&sim);
    sim.input(posted(success(1, HEAD)));
    let on_poll = sim.input(observed(seen(7, HEAD)));

    assert_eq!(while_closed, (vec![], vec![]));
    assert_eq!(
        on_link,
        [
            EventBody::TaskPrLinked(TaskPrLinked {
                task_id: TaskId(1),
                repo: REPO.into(),
                number: 7,
            }),
            EventBody::ReviewStatusRequested(success(1, HEAD)),
        ]
    );
    assert_eq!(owed_again, [success(1, HEAD)]);
    assert_eq!(requested(&on_poll), []);
    assert_eq!(owed(&sim), []);
    assert_eq!(sim.state.landings.len(), 1);
    sim.assert_replays();
}

// ---------- a post that fails ----------

const FORBIDDEN: &str = "GitHub answered 403: Forbidden";

fn post_effect(sha: &str) -> Effect {
    Effect::PostStatus {
        pr: pr(7),
        sha: sha.into(),
        judgment_id: JudgmentId(1),
    }
}

fn failed(sha: &str, refusals: u32, failing_s: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect: post_effect(sha),
        refusals,
        failing_s,
        reason: FORBIDDEN.into(),
    })
}

fn effect_failing(detail: String) -> Alert {
    Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Pr { pr: pr(7) },
        detail,
    }
}

#[test]
fn a_head_that_moves_while_its_post_fails_is_owed_nothing() {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    let failing = effect_failing(format!(
        "post the review status of V-1 on {HEAD}: {FORBIDDEN}"
    ));
    let raised = sim.input(failed(HEAD, 0, 900));

    let moved = sim.input(observed(observation(HEAD2, None)));
    let after = (owed(&sim), sim.state.failing_effects.clone());
    let back = sim.input(observed(seen(7, HEAD)));

    assert_eq!(raised, [EventBody::AlertRaised(failing.clone())]);
    assert_eq!(moved, [EventBody::AlertCleared(failing)]);
    assert_eq!(after, (vec![], vec![]));
    // The request of before still stands, so there is no second one.
    assert_eq!(requested(&back), []);
    assert_eq!(owed(&sim), [success(1, HEAD)]);
}

/// The ways out of a head whose status was given up (F6-J44).
#[test]
fn a_status_given_up_is_tried_again_after_a_retry_or_a_restart() {
    let given_up = || {
        let mut sim = landing();
        pass(&mut sim, head(7, HEAD));
        let decisions = sim.input(failed(HEAD, 12, 1_111));
        assert_eq!(
            decisions,
            [
                EventBody::EffectGivenUp(EffectGivenUp {
                    effect: post_effect(HEAD)
                }),
                EventBody::AlertRaised(effect_failing(format!(
                    "post the review status of V-1 on {HEAD} (given up at {}; \
                     `core effect retry --reason <text>` tries it again): {FORBIDDEN}",
                    T0.0
                ))),
            ]
        );
        assert_eq!(owed(&sim), []);
        sim
    };
    let mut asked = given_up();
    let mut restarted = given_up();

    asked.input(EventBody::EffectRetried(EffectRetried {
        reason: "the token has the scope now".into(),
    }));
    restarted.boot(config_with_complex(None));

    for mut sim in [asked, restarted] {
        assert_eq!(owed(&sim), [success(1, HEAD)]);
        let on_success = sim.input(posted(success(1, HEAD)));
        assert_eq!(names(&on_success), ["alert.cleared"]);
        assert_eq!(all_requested(&sim), [success(1, HEAD)]);
        sim.assert_replays();
    }
}

/// A commit that has 1,000 `review` statuses takes no more for ever. Only a
/// new head helps, so `unstick` takes the row.
#[test]
fn an_unstick_takes_a_task_whose_heads_status_cannot_be_posted() {
    let mut sim = landing();
    let second = sim.start_task(2);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    pass(&mut sim, head(7, HEAD));

    sim.input(failed(HEAD, 10, 899));
    let before_the_alert = sim.state.can_unstick(TaskId(1)).is_ok();
    sim.input(failed(HEAD, 12, 1_111));

    assert!(!before_the_alert);
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
    let decisions = sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "push another commit".into(),
        surgery_id: None,
    }));
    assert_eq!(decisions[0].type_name(), "job.created");
    // The row of another task is not stuck by it.
    sim.input(result(second, finish, None));
    assert!(sim.state.can_unstick(TaskId(2)).is_err());
}

/// The core armed the head and the queue holds it. Its status is given up, so
/// `unstick` takes the row, and the queue is not to merge the head under that run
/// (F6-J187). The row then leaves `running`, and the head stays out.
#[test]
fn a_queued_head_is_taken_out_once_when_a_run_of_its_row_starts() {
    let mut sim = passed_and_armed();
    sim.input(in_queue(HEAD, None));
    sim.input(failed(HEAD, 12, 1_111));
    let on_unstick = sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "push another commit".into(),
        surgery_id: None,
    }));
    let at = sim.current(1);
    sim.start(at);
    let while_live = sim.input(in_queue(HEAD, Some(Q1)));
    let disarm = LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::LiveAttempt,
    };

    let on_death = sim.input(death(at, Cause::Network));
    sim.input(took_out(disarm.clone()));
    let after = sim.input(observed(seen(7, HEAD)));

    for later in [while_live, on_death] {
        assert!(!names(&later).contains(&"lander.disarm_requested"));
    }
    assert_eq!(
        on_unstick
            .iter()
            .filter(|body| body.type_name() == "lander.disarm_requested")
            .collect::<Vec<_>>(),
        [&EventBody::LanderDisarmRequested(disarm)]
    );
    assert_eq!(names(&after), ["lander.precheck_refused"]);
    sim.assert_replays();
}

/// A new head does not help an arm that fails: the core arms that one too.
#[test]
fn an_unstick_does_not_take_a_task_for_an_arm_that_fails() {
    let mut sim = landing();
    pass(&mut sim, head(7, HEAD));
    sim.input(posted(success(1, HEAD)));
    sim.input(observed(seen(7, HEAD)));

    let raised = sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::Arm {
            pr: pr(7),
            head_sha: HEAD.into(),
        },
        refusals: 0,
        failing_s: 900,
        reason: FORBIDDEN.into(),
    }));

    assert_eq!(names(&raised), ["alert.raised"]);
    assert!(sim.state.can_unstick(TaskId(1)).is_err());
}

/// The queue takes out an entry whose status never comes, and then the row is
/// stuck as `queue-failed`.
#[test]
fn an_unstick_does_not_take_a_task_for_the_status_of_a_queue_commit() {
    let mut sim = passed_and_armed();
    sim.input(posted(success(1, HEAD)));
    sim.input(in_queue(HEAD, Some(Q1)));

    sim.input(failed(Q1, 12, 1_111));
    let in_the_queue = sim.state.can_unstick(TaskId(1)).is_ok();
    sim.input(observed(seen(7, HEAD)));

    assert!(!in_the_queue);
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
}
