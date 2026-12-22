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

#[test]
fn a_finish_without_a_branch_does_not_close_a_task_that_has_a_pr() {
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

    sim.input(result(
        fix,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(sim.state.jobs[&fix.job_id].state, JobState::Succeeded);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, vec![pr(7)]);
    assert_eq!(sim.state.tasks[&TaskId(1)].pr_intent, None);
    assert_eq!(sim.task_state(1), TaskState::Running);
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
