//! Applied results: the id of the decision row after follow-ups, and a
//! finish on a task that has a PR.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

#[test]
fn the_decision_row_takes_the_id_after_the_follow_ups() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish-needs-decision",
        "needs_decision": "D-12",
        "follow_ups": [{
            "name": "docs",
            "text": "write the docs",
            "footprint": {"files": ["docs/**"], "area": "core"},
            "required_tags": ["linux"]
        }]
    }));

    let decisions = sim.input(result(at, payload, None));

    let created: Vec<(TaskId, TaskSource)> = decisions
        .iter()
        .filter_map(|d| {
            if let EventBody::TaskCreated(t) = d {
                Some((t.task_id, t.source.clone()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        created,
        vec![
            (TaskId(2), TaskSource::FollowUp { parent: TaskId(1) }),
            (TaskId(3), TaskSource::NeedsDecision { parent: TaskId(1) }),
        ]
    );
    assert!(decisions.contains(&changed(
        1,
        TaskState::Running,
        TaskState::Done {
            finished_by: Some(TaskId(3))
        },
        TransitionCause::FinishedBy
    )));
}

/// T-1 has the red pull request 7 at `HEAD`, and its unstick job is
/// assigned. Returns that job's attempt.
fn unstuck() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    let fix = sim.current(1);
    (sim, fix)
}

/// A `finish` that names no branch, with the daemon's read of the branch.
fn finish(at: AttemptRef, read: Option<&str>) -> EventBody {
    result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        read.map(|sha| attestation("task/T-1", sha)),
    )
}

fn refused(at: AttemptRef, reason: &str) -> EventBody {
    EventBody::ResultRefused(ResultRefused {
        at,
        refusal: ResultRefusal::UnattestedHead,
        reason: reason.into(),
    })
}

fn armed(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

/// The head that the attempt speaks for, if any.
fn reported_head(sim: &Sim, at: AttemptRef) -> Option<&str> {
    sim.state.attempt(at)?.reported_head_sha.as_deref()
}

#[test]
fn a_finish_without_a_branch_does_not_close_a_task_that_has_a_pr() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);

    sim.input(finish(fix, Some(HEAD)));

    assert_eq!(sim.state.jobs[&fix.job_id].state, JobState::Succeeded);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, vec![pr(7)]);
    assert_eq!(sim.state.tasks[&TaskId(1)].pr_intent, None);
    assert_eq!(sim.task_state(1), TaskState::Running);
}

#[test]
fn a_finish_without_a_branch_speaks_for_the_head_it_started_from() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);

    sim.input(finish(fix, Some(HEAD)));
    let on_green = sim.input(green(HEAD));

    assert_eq!(reported_head(&sim, fix), Some(HEAD));
    assert_eq!(on_green.first(), Some(&armed(HEAD)));
}

#[test]
fn a_finish_without_a_branch_is_refused_when_the_branch_moved_under_it() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);

    let decisions = sim.input(finish(fix, Some(HEAD2)));

    assert_eq!(
        decisions[..2],
        [
            refused(
                fix,
                &format!(
                    "result names no branch, the attempt started from {HEAD}, the daemon \
                     attested task/T-1 at {HEAD2}"
                )
            ),
            classified(fix, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    assert_eq!(
        sim.attempt_state(fix),
        state::AttemptState::Dead {
            cause: Cause::InvalidResult,
            counted: true
        }
    );
    assert_eq!(reported_head(&sim, fix), None);
    assert_eq!(sim.state.jobs[&fix.job_id].state, JobState::Active);
}

#[test]
fn the_attempt_after_such_a_refusal_starts_from_the_moved_head_and_speaks_for_it() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);
    sim.input(finish(fix, Some(HEAD2)));
    let next = sim.current(1);
    sim.start_from(next, HEAD2);

    sim.input(finish(next, Some(HEAD2)));
    let on_green = sim.input(green(HEAD2));

    assert_eq!(next.attempt, 2);
    assert_eq!(reported_head(&sim, next), Some(HEAD2));
    assert_eq!(on_green.first(), Some(&armed(HEAD2)));
}

#[test]
fn a_finish_without_a_branch_is_refused_when_the_daemon_read_no_head() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);

    let decisions = sim.input(finish(fix, None));

    assert_eq!(
        decisions[0],
        refused(
            fix,
            &format!(
                "result names no branch, the attempt started from {HEAD}, the daemon attested \
                 nothing"
            )
        )
    );
}

#[test]
fn a_finish_without_a_branch_is_refused_when_the_attempt_never_started() {
    let (mut sim, fix) = unstuck();
    sim.input(minted(fix));
    sim.input(accept("h1", fix));

    let decisions = sim.input(finish(fix, Some(HEAD)));

    assert_eq!(
        decisions[0],
        refused(
            fix,
            &format!(
                "result names no branch, the attempt started from nothing, the daemon attested \
                 task/T-1 at {HEAD}"
            )
        )
    );
}

/// The observation of pull request 7 at `HEAD`, in `state`.
fn pr_now(state: PrState) -> EventBody {
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.state = state;
    observed(seen)
}

#[test]
fn a_finish_without_a_branch_after_the_merge_closes_the_task_though_the_branch_is_gone() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);
    sim.input(pr_now(PrState::Merged));

    let decisions = sim.input(finish(fix, None));

    assert_eq!(sim.state.jobs[&fix.job_id].state, JobState::Succeeded);
    assert!(decisions.contains(&changed(
        1,
        TaskState::Running,
        TaskState::Done { finished_by: None },
        TransitionCause::PrsMerged
    )));
}

#[test]
fn a_finish_without_a_branch_is_refused_while_one_pr_of_the_task_has_not_merged() {
    let (mut sim, fix) = unstuck();
    sim.start_from(fix, HEAD);
    sim.input(pr_now(PrState::Open));

    let decisions = sim.input(finish(fix, None));

    assert_eq!(
        decisions[0],
        refused(
            fix,
            &format!(
                "result names no branch, the attempt started from {HEAD}, the daemon attested \
                 nothing"
            )
        )
    );
}

fn done() -> EventBody {
    changed(
        1,
        TaskState::Running,
        TaskState::Done { finished_by: None },
        TransitionCause::Finish,
    )
}

#[test]
fn a_finish_without_a_branch_closes_a_task_with_no_pr_and_no_branch_on_the_remote() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(finish(at, None));

    assert!(decisions.contains(&done()), "{decisions:?}");
    assert_eq!(sim.attempt_state(at), state::AttemptState::Ended);
    assert_eq!(reported_head(&sim, at), None);
}

#[test]
fn a_finish_without_a_branch_closes_a_task_with_no_pr_whose_branch_is_where_it_started() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    sim.start_from(at, HEAD);

    sim.input(finish(at, Some(HEAD)));
    let decisions = sim.input(branch_read(at, Some((HEAD, false))));

    assert!(decisions.contains(&done()), "{decisions:?}");
    assert_eq!(reported_head(&sim, at), Some(HEAD));
}

#[test]
fn a_finish_without_a_branch_on_a_task_with_no_pr_is_refused_when_its_branch_moved() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    sim.start_from(at, HEAD);

    let decisions = sim.input(finish(at, Some(HEAD2)));

    assert_eq!(
        decisions[..2],
        [
            refused(
                at,
                &format!(
                    "result names no branch, the attempt started from {HEAD}, the daemon \
                     attested task/T-1 at {HEAD2}"
                )
            ),
            classified(at, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    assert!(!decisions.contains(&done()), "{decisions:?}");
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.current(1).attempt, 2);
}

#[test]
fn a_pr_closed_while_a_live_attempt_holds_the_task_only_unlinks_it() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    let fix = sim.current(1);
    sim.start(fix);
    let mut closed = observation(HEAD, Some(Conclusion::Failure));
    closed.state = PrState::Closed;

    let decisions = sim.input(observed(closed));

    let transitions: Vec<&EventBody> = decisions
        .iter()
        .filter(|d| matches!(d, EventBody::TaskStateChanged(_)))
        .collect();
    assert!(
        decisions.contains(&EventBody::TaskPrUnlinked(TaskPrUnlinked {
            task_id: TaskId(1),
            repo: REPO.into(),
            number: 7,
            reason: UnlinkReason::ClosedUnmerged,
        }))
    );
    assert_eq!(transitions, Vec::<&EventBody>::new());
    assert_eq!(sim.attempt_state(fix), state::AttemptState::Running);
    assert_eq!(sim.task_state(1), TaskState::Running);
}
