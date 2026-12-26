//! Flow 1's creation checks: `State::admit` on the operator commands the
//! writer records only when admitted (J86).

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;

fn verdict(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

fn enrol(repo: &str, branch: &str) -> EventBody {
    EventBody::RepoEnrolled(RepoEnrolled {
        repo: repo.into(),
        integration_branch: branch.into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    })
}

fn stop_until(until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    })
}

#[test]
fn a_repo_is_enrolled_once_and_only_with_an_integration_branch() {
    let sim = Sim::ready();

    assert_eq!(
        verdict(&sim, &enrol(REPO, "main")),
        "acme/widgets is already enrolled"
    );
    assert_eq!(
        verdict(&sim, &enrol(REPO, "")),
        "acme/widgets is already enrolled"
    );
    assert_eq!(
        verdict(&sim, &enrol("acme/gadgets", "")),
        "an integration branch is required: no branch name is assumed"
    );
    assert_eq!(verdict(&sim, &enrol("acme/gadgets", "main")), "admitted");
}

#[test]
fn a_host_is_enrolled_once() {
    let sim = Sim::ready();

    assert_eq!(
        verdict(&sim, &enrol_host("h1")),
        "host h1 is already enrolled"
    );
    assert_eq!(verdict(&sim, &enrol_host("h2")), "admitted");
}

#[test]
fn a_task_takes_the_next_id_an_enrolled_repo_no_goal_and_known_deps() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let with = |change: fn(&mut TaskCreated)| {
        let mut created = task(2, Priority::P2);
        change(&mut created);
        EventBody::TaskCreated(created)
    };

    assert_eq!(verdict(&sim, &with(|_| {})), "admitted");
    assert_eq!(
        verdict(&sim, &with(|t| t.task_id = TaskId(3))),
        "T-3 is not the next task id"
    );
    assert_eq!(
        verdict(&sim, &with(|t| t.repo = "acme/gadgets".into())),
        "acme/gadgets is not an enrolled repo"
    );
    assert_eq!(
        verdict(&sim, &with(|t| t.goal = Some(GoalId(1)))),
        "GL-1 is not an open goal"
    );
    assert_eq!(
        verdict(
            &sim,
            &with(|t| t.deps = [1, 9].map(|n| Edge::done(TaskId(n))).into())
        ),
        "dep T-9 is not a task"
    );
    assert_eq!(
        verdict(&sim, &with(|t| t.deps = vec![Edge::done(TaskId(1))])),
        "admitted"
    );
}

#[test]
fn a_stop_needs_an_end_after_now() {
    let sim = Sim::ready();

    assert_eq!(
        verdict(&sim, &stop_until(T0)),
        "a STOP needs an end after now"
    );
    assert_eq!(
        verdict(&sim, &stop_until(T0 + Span(-1))),
        "a STOP needs an end after now"
    );
    assert_eq!(verdict(&sim, &stop_until(T0 + Span(1))), "admitted");
}

#[test]
fn an_input_that_is_no_operator_command_is_admitted() {
    let sim = Sim::ready();

    assert_eq!(verdict(&sim, &heartbeat("h1")), "admitted");
}

#[test]
fn an_unstick_needs_a_known_task_with_no_unstick_waiting() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let unstick = |n| {
        EventBody::TaskUnstuck(TaskUnstuck {
            task_id: TaskId(n),
            reason: "red PR".into(),
            surgery_id: None,
        })
    };
    if let Some(task) = sim.state.tasks.get_mut(&TaskId(1)) {
        task.unstick = Some(state::Unstick {
            reason: "red PR".into(),
            surgery_id: None,
        });
    }

    assert_eq!(verdict(&sim, &unstick(9)), "T-9 is not a task");
    assert_eq!(
        verdict(&sim, &unstick(1)),
        "T-1 already has an unstick waiting"
    );
}

#[test]
fn a_refusal_displays_as_its_reason() {
    let sim = Sim::ready();

    let refused = sim.state.admit(&enrol_host("h1")).unwrap_err();

    assert_eq!(refused.to_string(), "host h1 is already enrolled");
}

#[test]
fn only_a_stop_that_is_on_can_be_cleared() {
    let clear = |scope| EventBody::StopCleared(StopCleared { scope });
    let mut sim = Sim::ready();
    sim.input(stop_until(T0 + Span::mins(1)));

    let while_it_is_on = [StopScope::Hard, StopScope::Landing].map(|s| verdict(&sim, &clear(s)));
    sim.wait(Span::mins(1));

    assert_eq!(
        while_it_is_on,
        [
            "admitted",
            "no landing STOP is on, so there is nothing to clear"
        ]
    );
    assert_eq!(
        verdict(&sim, &clear(StopScope::Hard)),
        "no hard STOP is on, so there is nothing to clear"
    );
}
