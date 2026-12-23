//! Flow 6: PR intents, the landing record, the pre-check, arming, computed
//! `done`, cleanup and the skeleton's alerts.

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AutoMerge;
use fc_domain::*;
use serde_json::json;

/// T-1 finished with an attested branch at `HEAD`, and its PR intent is open.
fn finished() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    (sim, at)
}

/// `finished`, with PR 7 opened and linked.
fn linked() -> (Sim, AttemptRef) {
    let (mut sim, at) = finished();
    sim.input(pr_opened(7, HEAD));
    (sim, at)
}

fn landing_state(sim: &Sim) -> LandingState {
    sim.state
        .landing(&pr(7))
        .expect("PR 7 has a landing record")
        .state
}

fn arm_requested(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

fn armed(sha: &str) -> EventBody {
    EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

fn disarm_requested(sha: &str, reason: DisarmReason) -> EventBody {
    EventBody::LanderDisarmRequested(LanderDisarm {
        pr: pr(7),
        head_sha: sha.into(),
        reason,
    })
}

fn disarmed(sha: &str, reason: DisarmReason) -> EventBody {
    EventBody::LanderDisarmed(LanderDisarm {
        pr: pr(7),
        head_sha: sha.into(),
        reason,
    })
}

/// An observation of PR 7 at `sha` with auto-merge on at GitHub.
fn auto_merge_on(sha: &str, ci: Option<Conclusion>) -> PrObserved {
    PrObserved {
        auto_merge: true,
        ..observation(sha, ci)
    }
}

fn auto_merge(sim: &Sim) -> AutoMerge {
    sim.state
        .landing(&pr(7))
        .expect("PR 7 has a landing record")
        .auto_merge
        .clone()
}

fn disarms(decisions: &[EventBody]) -> Vec<EventBody> {
    let is_disarm = |d: &&EventBody| matches!(d, EventBody::LanderDisarmRequested(_));
    decisions.iter().filter(is_disarm).cloned().collect()
}

fn landing_intents(sim: &Sim) -> Vec<Intent> {
    let of_the_lander = |i: &Intent| matches!(i, Intent::Arm { .. } | Intent::Disarm { .. });
    sim.state
        .outbox()
        .into_iter()
        .filter(of_the_lander)
        .collect()
}

/// PR 7 armed at `HEAD` by the core, as GitHub then shows it.
fn armed_at_head() -> (Sim, AttemptRef) {
    let (mut sim, at) = linked();
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));
    (sim, at)
}

fn refused(sha: &str, rule: PrecheckRule, fact: &str) -> EventBody {
    EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
        pr: pr(7),
        head_sha: sha.into(),
        rule,
        binding_fact: fact.into(),
    })
}

fn pr_alert(kind: AlertKind, sha: &str) -> EventBody {
    alert(kind, Subject::Pr { pr: pr(7) }, sha)
}

#[test]
fn the_pr_read_back_links_the_pr_and_the_task_waits_on_it() {
    let (mut sim, _) = finished();

    let decisions = sim.input(pr_opened(7, HEAD));

    assert_eq!(
        decisions,
        vec![EventBody::TaskPrLinked(TaskPrLinked {
            task_id: TaskId(1),
            repo: REPO.into(),
            number: 7,
        })]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, vec![pr(7)]);
    assert_eq!(landing_state(&sim), LandingState::Open);
    assert_eq!(sim.task_state(1), TaskState::Running);
    // Waiting on a PR holds no reservation.
    assert_eq!(sim.state.reserved_on(&"h1".into()), Size::default());
}

#[test]
fn a_repeated_read_back_links_nothing_twice() {
    let (mut sim, _) = linked();

    let decisions = sim.input(pr_opened(7, HEAD));

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.state.landings.len(), 1);
}

#[test]
fn pending_checks_leave_the_landing_open() {
    let (mut sim, _) = linked();

    let decisions = sim.input(observed(observation(HEAD, None)));

    assert_eq!(decisions, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Open);
}

#[test]
fn a_green_attested_head_is_armed_through_an_intent_and_its_read_back() {
    let (mut sim, _) = linked();

    let on_green = sim.input(green(HEAD));
    let repeated = sim.input(green(HEAD));
    let on_read_back = sim.input(armed(HEAD));

    assert_eq!(on_green, vec![arm_requested(HEAD)]);
    assert_eq!(repeated, vec![]);
    assert_eq!(on_read_back, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Armed);
}

#[test]
fn a_check_that_passes_only_by_being_absent_is_not_green() {
    let (mut sim, _) = linked();
    let mut none_reported = observation(HEAD, None);
    none_reported.checks = vec![];

    let decisions = sim.input(observed(none_reported));

    // The ruleset requires `ci`, and it has not reported on this head.
    assert_eq!(decisions, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Open);
}

#[test]
fn merged_by_githubs_word_closes_the_task_and_requests_cleanup() {
    let (mut sim, at) = linked();
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut queued_up = observation(HEAD, Some(Conclusion::Success));
    queued_up.auto_merge = true;
    queued_up.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        commit_sha: None,
    });
    let mut merged = queued_up.clone();
    merged.state = PrState::Merged;
    merged.queue_entry = None;
    merged.merge_commit_sha = Some("3333333333333333333333333333333333333333".into());

    let in_queue = sim.input(observed(queued_up));
    let queued_state = landing_state(&sim);
    let on_merge = sim.input(observed(merged));

    assert_eq!(in_queue, vec![]);
    assert_eq!(queued_state, LandingState::Queued);
    assert_eq!(
        on_merge,
        vec![
            changed(
                1,
                TaskState::Running,
                TaskState::Done { finished_by: None },
                TransitionCause::PrsMerged
            ),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec![format!("/work/{}/a1", at.job_id)],
            }),
        ]
    );
}

#[test]
fn an_arm_call_is_never_taken_as_a_merge() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));

    sim.input(armed(HEAD));

    assert_eq!(sim.task_state(1), TaskState::Running);
}

#[test]
fn a_red_required_check_is_an_alert_in_the_skeleton() {
    let (mut sim, _) = linked();

    let decisions = sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    let repeated = sim.input(observed(observation(HEAD, Some(Conclusion::TimedOut))));

    assert_eq!(decisions, vec![pr_alert(AlertKind::PrRed, HEAD)]);
    assert_eq!(repeated, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Red);
}

#[test]
fn a_conflict_is_an_alert_in_the_skeleton() {
    let (mut sim, _) = linked();
    let mut conflicting = observation(HEAD, Some(Conclusion::Success));
    conflicting.mergeable = Mergeable::Conflicting;

    let decisions = sim.input(observed(conflicting));

    assert_eq!(decisions, vec![pr_alert(AlertKind::PrConflict, HEAD)]);
    assert_eq!(landing_state(&sim), LandingState::Conflict);
}

#[test]
fn a_pr_removed_from_the_queue_is_an_alert_in_the_skeleton() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut in_queue = observation(HEAD, Some(Conclusion::Success));
    in_queue.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        commit_sha: None,
    });
    sim.input(observed(in_queue));

    let decisions = sim.input(green(HEAD));

    assert_eq!(decisions, vec![pr_alert(AlertKind::PrQueueFailed, HEAD)]);
    assert_eq!(landing_state(&sim), LandingState::QueueFailed);
}

#[test]
fn p1_refuses_a_head_the_current_attempt_did_not_attest() {
    let (mut sim, _) = linked();

    let decisions = sim.input(green(HEAD2));
    let same_head_again = sim.input(green(HEAD2));

    assert_eq!(
        decisions,
        vec![refused(
            HEAD2,
            PrecheckRule::P1,
            &format!("the current attempt attested {HEAD}")
        )]
    );
    // A refused head stays refused until the head changes.
    assert_eq!(same_head_again, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Refused);
}

#[test]
fn a_new_head_is_pre_checked_again() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD2));

    let decisions = sim.input(green(HEAD));

    assert_eq!(decisions, vec![arm_requested(HEAD)]);
}

#[test]
fn p2_refuses_a_base_that_is_not_the_integration_branch() {
    let (mut sim, _) = linked();
    let mut wrong_base = observation(HEAD, Some(Conclusion::Success));
    wrong_base.base = "release".into();

    let decisions = sim.input(observed(wrong_base));

    assert_eq!(
        decisions,
        vec![refused(
            HEAD,
            PrecheckRule::P2,
            "base release, integration branch main"
        )]
    );
}

#[test]
fn p6_refuses_a_draft() {
    let (mut sim, _) = linked();
    let mut draft = observation(HEAD, Some(Conclusion::Success));
    draft.draft = true;

    let decisions = sim.input(observed(draft));

    assert_eq!(
        decisions,
        vec![refused(HEAD, PrecheckRule::P6, "the PR is a draft")]
    );
}

#[test]
fn p7_refuses_a_repo_that_is_not_configured_as_own() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    let mut foreign = enrol_repo();
    if let EventBody::RepoEnrolled(repo) = &mut foreign {
        repo.own = false;
    }
    sim.input(foreign);
    sim.input(settings_applied());
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 16, &[]));
    let at = sim.start_task(1);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));

    let decisions = sim.input(green(HEAD));

    assert_eq!(
        decisions,
        vec![refused(
            HEAD,
            PrecheckRule::P7,
            "acme/widgets is not an own repo"
        )]
    );
}

#[test]
fn p5_holds_arming_while_a_landing_stop_is_on_and_arms_when_it_ends() {
    let (mut sim, _) = linked();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));

    let held = sim.input(green(HEAD));
    let released = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));

    assert_eq!(held, vec![]);
    assert_eq!(released, vec![arm_requested(HEAD)]);
}

/// The arm was requested before the STOP, so the pre-check's hold came too
/// late for it. The STOP takes it back, and it is requested again when the
/// STOP ends.
#[test]
fn an_arm_requested_before_a_landing_stop_is_carried_out_only_when_it_ends() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    let arm = vec![Intent::Arm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }];

    let before = landing_intents(&sim);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));
    let held = landing_intents(&sim);
    let released = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));

    assert_eq!(
        (before, held, landing_intents(&sim)),
        (arm.clone(), vec![], arm)
    );
    assert_eq!(released, vec![arm_requested(HEAD)]);
}

/// An arm that waited through a STOP was carried out as it was requested,
/// though the PR had become a draft in the meantime. The STOP takes the
/// request back, and the head is pre-checked again when it ends.
#[test]
fn a_head_is_pre_checked_again_after_a_landing_stop_and_refused_if_it_changed() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));
    sim.input(observed(PrObserved {
        draft: true,
        ..observation(HEAD, Some(Conclusion::Success))
    }));

    let released = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));

    assert_eq!(
        released,
        vec![refused(HEAD, PrecheckRule::P6, "the PR is a draft")]
    );
    assert_eq!(landing_intents(&sim), vec![]);
}

/// With the arm request still standing, auto-merge that someone turned on
/// during the STOP was read as the core's own arm and stayed on.
#[test]
fn auto_merge_turned_on_during_a_landing_stop_is_turned_off() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));

    let decisions = sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));

    assert_eq!(
        decisions,
        vec![disarm_requested(HEAD, DisarmReason::NotArmed)]
    );
}

/// A STOP of another scope leaves an arm on its way: it is not taken back,
/// so it is not requested a second time either.
#[test]
fn a_stop_of_another_scope_takes_back_no_arm() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));

    let decisions = sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));

    assert_eq!(decisions, vec![]);
    assert_eq!(
        landing_intents(&sim),
        vec![Intent::Arm {
            pr: pr(7),
            head_sha: HEAD.into(),
        }]
    );
}

/// Only arming pauses: a disarm keeps a head from merging, STOP or not.
#[test]
fn a_disarm_is_carried_out_during_a_landing_stop() {
    let (mut sim, _) = armed_at_head();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));

    sim.input(observed(auto_merge_on(HEAD2, None)));

    assert_eq!(
        landing_intents(&sim),
        vec![Intent::Disarm {
            pr: pr(7),
            head_sha: HEAD2.into(),
            reason: DisarmReason::HeadMoved,
        }]
    );
}

#[test]
fn an_arm_github_dropped_is_requested_again() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));

    let decisions = sim.input(green(HEAD));

    assert_eq!(decisions, vec![arm_requested(HEAD)]);
}

#[test]
fn a_pr_closed_unmerged_is_unlinked_and_the_task_starts_a_fresh_job() {
    let (mut sim, _) = linked();
    let mut closed = observation(HEAD, None);
    closed.state = PrState::Closed;

    let decisions = sim.input(observed(closed));

    let next = sim.current(1);
    assert_eq!(
        decisions[..4],
        [
            EventBody::TaskPrUnlinked(TaskPrUnlinked {
                task_id: TaskId(1),
                repo: REPO.into(),
                number: 7,
                reason: UnlinkReason::ClosedUnmerged,
            }),
            changed(
                1,
                TaskState::Running,
                queued(None),
                TransitionCause::PrClosed
            ),
            job_created(next.job_id.0, 1),
            attempt_created(next, "h1", AttemptReason::First),
        ]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, vec![]);
    // Not a death: nothing is counted.
    assert_eq!(sim.state.jobs[&next.job_id].counted_deaths, 0);
}

fn linked_again() -> EventBody {
    EventBody::TaskPrLinked(TaskPrLinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
    })
}

/// The states of the landing records of PR 7.
fn landings(sim: &Sim) -> Vec<LandingState> {
    sim.state.landings.iter().map(|l| l.state).collect()
}

#[test]
fn a_pr_that_was_closed_and_opened_again_is_linked_once_with_a_fresh_record() {
    let (mut sim, _) = linked();
    let mut closed = observation(HEAD, None);
    closed.state = PrState::Closed;
    sim.input(observed(closed));
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, HEAD));

    let on_link = sim.input(pr_opened(7, HEAD));
    let on_green = sim.input(green(HEAD));

    assert_eq!(on_link, vec![linked_again()]);
    assert_eq!(landings(&sim), [LandingState::Green]);
    assert_eq!(sim.current(1), worker, "no other worker");
    assert_eq!(on_green, vec![arm_requested(HEAD)]);
    sim.assert_replays();
}

/// A merged PR stays with its row, so nothing links it a second time.
#[test]
fn a_pr_that_merged_while_a_worker_ran_is_not_linked_again() {
    let (mut sim, _) = linked();
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    let worker = sim.current(1);
    sim.start(worker);
    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    sim.input(observed(merged));
    sim.input(finish_with_branch(worker, HEAD2));

    let decisions = sim.input(pr_opened(7, HEAD2));

    assert!(!decisions.contains(&linked_again()), "{decisions:?}");
    assert_eq!(landings(&sim), [LandingState::Merged]);
    assert_eq!(
        decisions[0],
        changed(
            1,
            TaskState::Running,
            TaskState::Done { finished_by: None },
            TransitionCause::PrsMerged
        )
    );
}

#[test]
fn a_kept_worktree_raises_an_alert_and_is_never_forced() {
    let (mut sim, at) = Sim::running();
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    let decisions = sim.input(EventBody::CleanupDone(CleanupDone {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        removed: vec![],
        kept: vec![KeptPath {
            path: "/work/J-13/a1".into(),
            reason: "dirty tree".into(),
        }],
    }));

    assert_eq!(
        decisions,
        vec![alert(
            AlertKind::CleanupKept,
            Subject::Task { task_id: TaskId(1) },
            "h1: /work/J-13/a1"
        )]
    );
}

#[test]
fn a_red_run_on_the_integration_branch_is_an_alert() {
    let mut sim = Sim::ready();
    let run = |conclusion, run_id| {
        EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            head_sha: HEAD.into(),
            workflow: "ci".into(),
            conclusion,
            run_id,
        })
    };

    let green_run = sim.input(run(Conclusion::Success, 41));
    let red_run = sim.input(run(Conclusion::Failure, 42));

    assert_eq!(green_run, vec![]);
    assert_eq!(
        red_run,
        vec![alert(
            AlertKind::IntegrationRed,
            Subject::Repo { repo: REPO.into() },
            "ci run 42"
        )]
    );
}

#[test]
fn a_rate_limited_reader_is_an_alert() {
    let mut sim = Sim::ready();

    let decisions = sim.input(EventBody::GhRateLimited(GhRateLimited {
        repo: REPO.into(),
        status: 403,
        retry_after_s: Some(120),
        until: T0 + Span::secs(120),
    }));

    assert_eq!(
        decisions,
        vec![alert(
            AlertKind::GithubStale,
            Subject::Repo { repo: REPO.into() },
            "rate limited until 1797000120000"
        )]
    );
}

fn unreadable(reason: &str) -> EventBody {
    EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: reason.into(),
    })
}

/// F6-J17: the alert names the PR and its reason, is raised once, and the
/// last observation that did read stands meanwhile.
#[test]
fn a_pr_that_a_poll_cannot_read_is_an_alert_until_it_reads_again() {
    let gone = "Could not resolve to a PullRequest with the number of 7.";
    let (mut sim, _) = linked();
    sim.input(observed(observation(HEAD, None)));

    let on_failure = sim.input(unreadable(gone));
    let again = sim.input(unreadable(gone));
    let standing = landing_state(&sim);
    let another_reason = sim.input(unreadable("Resource not accessible"));
    let on_read = sim.input(observed(observation(HEAD, None)));

    assert_eq!(on_failure, vec![pr_alert(AlertKind::PrUnreadable, gone)]);
    assert_eq!(again, vec![]);
    assert_eq!(standing, LandingState::Open);
    assert_eq!(
        another_reason,
        vec![
            EventBody::AlertCleared(Alert {
                kind: AlertKind::PrUnreadable,
                subject: Subject::Pr { pr: pr(7) },
                detail: gone.into(),
            }),
            pr_alert(AlertKind::PrUnreadable, "Resource not accessible"),
        ]
    );
    assert_eq!(
        on_read,
        vec![EventBody::AlertCleared(Alert {
            kind: AlertKind::PrUnreadable,
            subject: Subject::Pr { pr: pr(7) },
            detail: "Resource not accessible".into(),
        })]
    );
    assert_eq!(sim.state.alerts, vec![]);
}

/// A PR the core does not track has no record to hold the failure.
#[test]
fn an_unreadable_pr_with_no_landing_record_is_ignored() {
    let (mut sim, _) = linked();

    let decisions = sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 8,
        reason: "gone".into(),
    }));

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.state.alerts, vec![]);
}

/// J125, the P1 fence: GitHub keeps auto-merge on when a writer pushes, and
/// would merge the new head once it is green.
#[test]
fn a_push_to_an_armed_pr_is_disarmed_and_the_new_head_is_pre_checked_before_any_arm() {
    let (mut sim, _) = armed_at_head();
    let disarm = Intent::Disarm {
        pr: pr(7),
        head_sha: HEAD2.into(),
        reason: DisarmReason::HeadMoved,
    };

    let on_push = sim.input(observed(auto_merge_on(HEAD2, Some(Conclusion::Success))));
    let owed = landing_intents(&sim);
    let still_on = sim.input(observed(auto_merge_on(HEAD2, None)));
    let on_read_back = sim.input(disarmed(HEAD2, DisarmReason::HeadMoved));
    sim.input(green(HEAD2));

    assert_eq!(
        on_push,
        vec![disarm_requested(HEAD2, DisarmReason::HeadMoved)]
    );
    assert_eq!(owed, vec![disarm]);
    assert_eq!(still_on, vec![]);
    // The head nobody attested is refused, not armed.
    assert_eq!(on_read_back, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Refused);
    assert_eq!(auto_merge(&sim), AutoMerge::Off);
    assert_eq!(landing_intents(&sim), vec![]);
}

/// The disarm takes the head out of the queue before `lander.disarmed` is
/// recorded. A poll in between once read the empty queue as a failure there
/// and raised `pr-queue-failed` for a head the core itself had dequeued.
#[test]
fn a_head_the_pending_disarm_took_out_of_the_queue_did_not_fail_there() {
    let (mut sim, _) = armed_at_head();
    let mut in_queue = auto_merge_on(HEAD2, Some(Conclusion::Success));
    in_queue.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        commit_sha: None,
    });

    let on_push = sim.input(observed(in_queue));
    let dequeued = sim.input(observed(auto_merge_on(HEAD2, Some(Conclusion::Success))));
    let between = landing_state(&sim);
    let on_read_back = sim.input(disarmed(HEAD2, DisarmReason::HeadMoved));

    assert_eq!(
        on_push,
        vec![disarm_requested(HEAD2, DisarmReason::HeadMoved)]
    );
    assert_eq!(dequeued, vec![]);
    assert_eq!(between, LandingState::Green);
    // After the disarm the head is pre-checked like any green head.
    assert_eq!(
        on_read_back,
        vec![refused(
            HEAD2,
            PrecheckRule::P1,
            &format!("the current attempt attested {HEAD}")
        )]
    );
    assert_eq!(sim.state.alerts, vec![]);
}

#[test]
fn a_new_head_that_github_disarmed_itself_needs_no_disarm() {
    let (mut sim, _) = armed_at_head();

    let decisions = sim.input(green(HEAD2));

    assert_eq!(
        decisions,
        vec![refused(
            HEAD2,
            PrecheckRule::P1,
            &format!("the current attempt attested {HEAD}")
        )]
    );
    assert_eq!(auto_merge(&sim), AutoMerge::Off);
}

/// The reviewer's case: a red armed PR is unstuck, and the new worker's
/// first push would merge as soon as it is green.
#[test]
fn a_live_attempt_on_an_armed_pr_disarms_it_before_it_can_push() {
    let (mut sim, _) = armed_at_head();
    sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Failure))));

    let on_unstick = sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    // The check passes on a rerun before the disarm is read back.
    sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));
    let armed_meanwhile = landing_state(&sim);
    let on_read_back = sim.input(disarmed(HEAD, DisarmReason::LiveAttempt));

    assert_eq!(
        disarms(&on_unstick),
        vec![disarm_requested(HEAD, DisarmReason::LiveAttempt)]
    );
    assert_eq!(armed_meanwhile, LandingState::Armed);
    // The lander waits for the attempt, with auto-merge off.
    assert_eq!(on_read_back, vec![]);
    assert_eq!(landing_state(&sim), LandingState::Green);
    assert_eq!(auto_merge(&sim), AutoMerge::Off);
}

#[test]
fn auto_merge_that_the_core_did_not_arm_is_turned_off() {
    let (mut sim, _) = linked();

    let decisions = sim.input(observed(auto_merge_on(HEAD, None)));

    assert_eq!(
        decisions,
        vec![disarm_requested(HEAD, DisarmReason::NotArmed)]
    );
    assert_eq!(auto_merge(&sim), AutoMerge::Unarmed);
}

/// The disarm turns auto-merge off at GitHub before `lander.disarmed` is
/// recorded. A poll in between once had the lander request an arm that the
/// rest of the same disarm then undid.
#[test]
fn a_head_whose_disarm_waits_for_its_read_back_is_not_armed() {
    let (mut sim, _) = linked();

    let on_foreign_arm = sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));
    let off_at_github = sim.input(green(HEAD));
    let between = landing_intents(&sim);
    let on_read_back = sim.input(disarmed(HEAD, DisarmReason::NotArmed));

    assert_eq!(
        on_foreign_arm,
        vec![disarm_requested(HEAD, DisarmReason::NotArmed)]
    );
    assert_eq!(off_at_github, vec![]);
    assert_eq!(
        between,
        vec![Intent::Disarm {
            pr: pr(7),
            head_sha: HEAD.into(),
            reason: DisarmReason::NotArmed,
        }]
    );
    assert_eq!(on_read_back, vec![arm_requested(HEAD)]);
}

/// The poller may see the core's own arm before its read-back is recorded.
#[test]
fn an_arm_seen_at_github_before_its_read_back_is_not_disarmed() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));

    let seen_first = sim.input(observed(auto_merge_on(HEAD, Some(Conclusion::Success))));
    let unarmed = auto_merge(&sim);
    let read_back = sim.input(armed(HEAD));

    assert_eq!((seen_first, read_back), (vec![], vec![]));
    assert_eq!(unarmed, AutoMerge::Unarmed);
    assert_eq!(landing_state(&sim), LandingState::Armed);
}

/// The arm is a fact about GitHub whatever became of the checks, and a
/// later disarm needs it.
#[test]
fn an_arm_read_back_after_the_head_turned_red_is_still_kept() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));

    sim.input(armed(HEAD));

    assert_eq!(landing_state(&sim), LandingState::Red);
    assert_eq!(auto_merge(&sim), AutoMerge::Armed { head: HEAD.into() });
}

/// The push came between the arm and its read-back, and GitHub's flag has
/// not been seen on the new head yet.
#[test]
fn an_arm_read_back_for_a_head_the_pr_left_is_disarmed() {
    let (mut sim, _) = linked();
    sim.input(green(HEAD));
    sim.input(observed(observation(HEAD2, None)));

    let decisions = sim.input(armed(HEAD));

    assert_eq!(
        decisions,
        vec![disarm_requested(HEAD2, DisarmReason::HeadMoved)]
    );
    assert_eq!(landing_state(&sim), LandingState::Open);
}

#[test]
fn a_merged_or_closed_pr_is_never_disarmed() {
    for state in [PrState::Merged, PrState::Closed] {
        let (mut sim, _) = linked();
        let mut ended = auto_merge_on(HEAD, Some(Conclusion::Success));
        ended.state = state;

        let decisions = sim.input(observed(ended));

        assert_eq!(disarms(&decisions), vec![], "{state:?}");
    }
}
