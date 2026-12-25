//! Flow 6 §7: somebody merged the pull request of a task into a branch that is
//! not the integration branch (F6-J186, issue 121).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::*;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

/// PR 7 as a poll shows it that asked now, merged into `base`.
fn merged_into(sim: &mut Sim, base: &str) -> Vec<EventBody> {
    pr_merged_into(sim, 7, base)
}

fn pr_merged_into(sim: &mut Sim, number: u64, base: &str) -> Vec<EventBody> {
    let mut merged = seen(number, HEAD);
    merged.base = base.into();
    merged.state = PrState::Merged;
    merged.merge_commit_sha = Some("d".repeat(40));
    merged.observed_at = sim.clock;
    sim.input(observed(merged))
}

fn told(name: &str) -> Alert {
    Alert {
        kind: AlertKind::PrMergedElsewhere,
        subject: Subject::Pr { pr: pr(7) },
        detail: format!(
            "it was merged into `release` and not into `main`, so {name} is not done. The core \
             leaves that merge as it is. `core task unstick {name} --reason <text>` starts a run \
             that brings the work to `main` with a new pull request. `core task drop {name} \
             --reason <text>` ends {name}, if the work belongs on `release` alone"
        ),
    }
}

fn drop_task() -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "it belongs on the release branch".into(),
    })
}

fn unlinked() -> EventBody {
    EventBody::TaskPrUnlinked(TaskPrUnlinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        reason: UnlinkReason::MergedElsewhere,
    })
}

fn landing(sim: &Sim) -> LandingState {
    sim.state.landing(&pr(7)).unwrap().state
}

/// T-1 waits for a person: its PR 7 was merged into `release`.
fn waiting() -> Sim {
    let mut sim = landing_on(&["ci"]);
    merged_into(&mut sim, "release");
    sim
}

#[test]
fn a_merge_into_another_branch_keeps_the_task_open_and_tells_a_person_once() {
    let mut sim = landing_on(&["ci"]);

    let on_merge = merged_into(&mut sim, "release");
    let later = sim.wait(Span::hours(1));

    assert_eq!(on_merge, [EventBody::AlertRaised(told("T-1"))]);
    assert_eq!(later, []);
    assert_eq!(landing(&sim), LandingState::MergedElsewhere);
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim.assert_replays();
}

#[test]
fn a_merge_into_the_integration_branch_still_ends_the_task() {
    let mut sim = landing_on(&["ci"]);

    let on_merge = merged_into(&mut sim, "main");

    assert_eq!(
        names(&on_merge),
        ["task.state_changed", "cleanup.requested"]
    );
    assert_eq!(landing(&sim), LandingState::Merged);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
}

/// The rules of the other branch ask for no `review`, so no merge went past
/// one.
#[test]
fn a_merge_into_another_branch_is_no_merge_without_a_verdict() {
    let mut sim = landing_on(&["ci", "review"]);

    merged_into(&mut sim, "release");

    let kinds: Vec<_> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(kinds, [AlertKind::PrMergedElsewhere]);
}

#[test]
fn an_unstick_brings_the_work_to_the_integration_branch_with_a_new_pull_request() {
    let mut sim = waiting();

    assert_eq!(sim.state.admit(&unstick(1, "main needs it")), Ok(()));
    let on_unstick = sim.input(unstick(1, "main needs it"));
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD2));
    sim.input(pr_opened(8, HEAD2));
    let linked = sim.state.tasks[&TaskId(1)].prs.clone();
    let mut merged = seen(8, HEAD2);
    merged.state = PrState::Merged;
    sim.input(observed(merged));

    assert!(on_unstick.contains(&unlinked()), "{on_unstick:?}");
    assert!(on_unstick.contains(&EventBody::AlertCleared(told("T-1"))));
    assert_eq!(linked, [pr(8)]);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

fn linked(sim: &Sim) -> &[PrRef] {
    &sim.state.tasks[&TaskId(1)].prs
}

/// The run of an `unstick` of T-1 has ended at `HEAD2`, and the core is to open a
/// pull request for it.
fn pushed_again() -> Sim {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "ci is red"));
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD2));
    sim
}

/// The poll that shows the merge can be late: the core has opened the next pull
/// request by then.
#[test]
fn a_merge_that_shows_once_the_next_pull_request_is_open_does_not_hold_the_task() {
    let mut sim = pushed_again();
    sim.input(pr_opened(8, HEAD2));

    let on_merge = merged_into(&mut sim, "release");
    let after = linked(&sim).to_vec();
    pr_merged_into(&mut sim, 8, "main");

    assert_eq!(names(&on_merge), ["task.pr_unlinked", "alert.cleared"]);
    assert_eq!(after, [pr(8)]);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

#[test]
fn a_merge_that_shows_while_the_core_opens_the_next_pull_request_does_not_hold_the_task() {
    let mut sim = pushed_again();

    let on_merge = merged_into(&mut sim, "release");
    sim.input(pr_opened(8, HEAD2));

    assert_eq!(names(&on_merge), ["task.pr_unlinked", "alert.cleared"]);
    assert_eq!(linked(&sim), [pr(8)]);
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim.assert_replays();
}

/// The rules of an older core left both pull requests with the task. The first
/// pass of this one repairs that.
#[test]
fn a_task_of_an_older_log_with_both_pull_requests_ends_with_the_later_one() {
    let mut sim = pushed_again();
    sim.input(pr_opened(8, HEAD2));
    merged_into(&mut sim, "release");
    let is_unlink = |event: &Event| matches!(event.body, EventBody::TaskPrUnlinked(_));
    let unlink = sim.log.iter().position(is_unlink).unwrap();
    sim.log.truncate(unlink);
    sim.state = replay::fold(&sim.log);
    let before = linked(&sim).to_vec();

    let on_boot = sim.boot(config_with_complex(None));
    pr_merged_into(&mut sim, 8, "main");

    assert_eq!(before, [pr(7), pr(8)]);
    assert!(on_boot.contains(&unlinked()), "{on_boot:?}");
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
}

/// The merge of an earlier pull request does not bring the work of the last one.
#[test]
fn a_last_pull_request_that_was_merged_into_another_branch_waits_beside_a_landed_one() {
    let mut sim = pushed_again();
    sim.input(pr_opened(8, HEAD2));
    merged_into(&mut sim, "main");

    pr_merged_into(&mut sim, 8, "release");

    assert_eq!(linked(&sim), [pr(7), pr(8)]);
    assert_eq!(sim.task_state(1), TaskState::Running);
    let alerts: Vec<_> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::PrMergedElsewhere]);
}

/// T-1 landed pull request 7. Pull request 8 was merged into `release`, and a run
/// is at work on what that one brought.
fn half_landed() -> Sim {
    let mut sim = pushed_again();
    sim.input(pr_opened(8, HEAD2));
    merged_into(&mut sim, "main");
    pr_merged_into(&mut sim, 8, "release");
    sim.input(unstick(1, "main needs it"));
    sim.start(sim.current(1));
    assert_eq!(linked(&sim), [pr(7)]);
    sim
}

/// Its last pull request that it still has landed, and the work of the lost one did
/// not.
#[test]
fn a_task_at_its_cap_is_not_done_by_the_merge_before_the_one_into_another_branch() {
    let mut sim = half_landed();

    for _ in 0..3 {
        let run = sim.current(1);
        sim.start(run);
        sim.input(death(run, Cause::InvalidResult));
    }

    let reason = BlockedReason::RelaunchCap;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(investigators(&sim).len(), 1);
    sim.assert_replays();
}

/// A STOP holds the next run, so nobody is at work on the branch.
#[test]
fn a_task_between_two_runs_is_not_done_by_the_merge_before_the_one_into_another_branch() {
    let mut sim = half_landed();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: sim.clock + Span::hours(9),
        reason: "maintenance".into(),
    }));

    sim.input(death(sim.current(1), Cause::InvalidResult));

    assert!(!sim.task_state(1).is_terminal());
    sim.assert_replays();
}

/// The run of the `unstick` after the merge has ended, and says that nothing was
/// left to do. GitHub deleted the branch of T-1 with the merge.
fn finished_with_nothing() -> (Sim, AttemptRef, Vec<EventBody>) {
    let mut sim = waiting();
    sim.input(unstick(1, "look again"));
    let at = sim.current(1);
    sim.start(at);
    let on_result = finishes_with_nothing(&mut sim, at);
    (sim, at, on_result)
}

fn finishes_with_nothing(sim: &mut Sim, at: AttemptRef) -> Vec<EventBody> {
    let payload = worker_payload(&serde_json::json!({"outcome": "finish"}));
    sim.input(result(at, payload, None))
}

/// The answer of GitHub: the branch is gone.
fn nothing_there(at: AttemptRef, lacks_merged: bool) -> EventBody {
    EventBody::BranchRead(BranchRead {
        at,
        repo: REPO.into(),
        branch: "task/T-1".into(),
        head: None,
        lacks_merged,
    })
}

/// Somebody merged the other branch into the integration branch meanwhile.
#[test]
fn a_run_that_finds_the_work_on_the_integration_branch_ends_the_task_once_github_says_so() {
    let (mut sim, at, on_result) = finished_with_nothing();
    let while_it_waits = sim.task_state(1);

    sim.input(nothing_there(at, false));

    assert_eq!(names(&on_result), ["branch.read_ordered"]);
    assert_eq!(while_it_waits, TaskState::Running);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

/// A run that starts without the work, and says that it is there, would end the
/// task for good. The deaths of three such runs are the task's own, so a person
/// hears of them.
#[test]
fn a_run_that_finds_nothing_to_do_does_not_end_the_task_without_the_work() {
    let (mut sim, first, _) = finished_with_nothing();
    let refused = |at| {
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::UnattestedHead,
            reason: "result names no branch, and main does not have what was merged into \
                     another branch: acme/widgets#7 into release"
                .into(),
        })
    };

    let on_read = sim.input(nothing_there(first, true));
    for _ in 0..2 {
        let at = sim.current(1);
        sim.start(at);
        finishes_with_nothing(&mut sim, at);
        assert!(sim.input(nothing_there(at, true)).contains(&refused(at)));
    }

    assert_eq!(on_read[0], refused(first));
    let reason = BlockedReason::RelaunchCap;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(sim.state.alerts, []);
    let look = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, first.job_id.0, 0);
    sim.input(result(look, verdict, None));
    // The task has lost the pull request, so one alert names the way out.
    let alerts: Vec<_> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::RelaunchCap]);
    assert_eq!(sim.state.admit(&unstick(1, "main needs it")), Ok(()));
    sim.assert_replays();
}

/// The later pull request landed, so nobody asks for the commits of the first:
/// a squash leaves them off the integration branch.
#[test]
fn a_run_after_a_later_merge_ends_the_task_without_a_question() {
    let mut sim = pushed_again();
    sim.input(pr_opened(8, HEAD2));
    merged_into(&mut sim, "release");
    let mut red = observation(HEAD2, STOPPED);
    red.pr = 8;
    sim.input(observed(red));
    sim.input(unstick(1, "ci is red"));
    let at = sim.current(1);
    sim.start(at);
    pr_merged_into(&mut sim, 8, "main");

    let on_result = finishes_with_nothing(&mut sim, at);

    assert!(!names(&on_result).contains(&"branch.read_ordered"));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
}

/// GitHub never opens a merged pull request again, so the arm of the core is over.
#[test]
fn a_merge_into_another_branch_ends_the_arm_of_the_core() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let is_armed = |sim: &Sim| sim.state.landing(&pr(7)).unwrap().was_armed;
    let before = is_armed(&sim);

    merged_into(&mut sim, "release");

    assert!(before);
    assert!(!is_armed(&sim));
}

#[test]
fn a_drop_ends_the_task_and_leaves_the_merge_as_it_is() {
    let mut sim = waiting();

    assert_eq!(sim.state.admit(&drop_task()), Ok(()));
    let on_drop = sim.input(drop_task());

    assert_eq!(
        names(&on_drop),
        ["task.state_changed", "cleanup.requested", "alert.cleared"]
    );
    assert_eq!(on_drop[2], EventBody::AlertCleared(told("T-1")));
    assert_eq!(
        sim.task_state(1),
        TaskState::Dropped {
            reason: DropReason::User
        }
    );
    sim.assert_replays();
}

/// The run was there before the merge. It goes on, and brings a pull request of
/// its own.
#[test]
fn a_merge_into_another_branch_while_a_run_lives_unlinks_the_pull_request() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "ci is red"));
    sim.start(sim.current(1));

    let on_merge = merged_into(&mut sim, "release");

    assert_eq!(on_merge, [unlinked()]);
    assert_eq!(sim.task_state(1), TaskState::Running);
}

/// The merge ends the repair, as a close does, and then a person decides.
#[test]
fn a_fix_row_of_a_pull_request_merged_into_another_branch_is_dropped() {
    let mut sim = landing_on(&["ci"]);
    let run = start_repair(&mut sim, fix_row(2));

    let on_merge = merged_into(&mut sim, "release");
    let on_death = sim.input(death(run, Cause::Cancelled));

    assert_eq!(names(&on_merge), ["attempt.kill_ordered"]);
    assert_eq!(
        sim.task_state(2),
        TaskState::Dropped {
            reason: DropReason::PrClosed
        }
    );
    assert!(on_death.contains(&EventBody::AlertRaised(told("T-1"))));
    assert_eq!(sim.task_state(1), TaskState::Running);
}

/// Its worker said that the work cannot be done, so the failure that it names
/// brings the row back, or a person.
#[test]
fn a_blocked_row_whose_pull_request_was_merged_into_another_branch_names_both_ways_out() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "ci is red"));
    let at = sim.current(1);
    sim.start(at);
    let hold = serde_json::json!({
        "reason": "not-reproducible",
        "check": {"kind": "ci_job", "name": "ci"}
    });
    let payload = worker_payload(&serde_json::json!({"outcome": "hold", "hold": hold}));
    sim.input(result(at, payload, None));
    assert!(matches!(sim.task_state(1), TaskState::Blocked { .. }));

    let on_merge = merged_into(&mut sim, "release");

    assert!(on_merge.contains(&EventBody::AlertRaised(told("T-1"))));
    assert_eq!(sim.state.admit(&unstick(1, "main needs it")), Ok(()));
    assert_eq!(sim.state.admit(&drop_task()), Ok(()));
}
