//! The skeleton's `unstick` (J80, J98) and the operator command checks (J86).

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    })
}

/// T-1 running with PR 7 linked and red.
fn red_pr() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    (sim, at)
}

/// T-1 blocked at the relaunch cap after three counted deaths.
fn capped() -> Sim {
    let (mut sim, mut at) = Sim::running();
    for _ in 0..2 {
        sim.input(death(at, Cause::InvalidResult));
        at = sim.current(1);
        sim.start(at);
    }
    sim.input(death(at, Cause::InvalidResult));
    sim
}

#[test]
fn unstick_on_a_red_pr_starts_a_new_worker_job_and_the_task_stays_running() {
    let (mut sim, _) = red_pr();

    let decisions = sim.input(unstick());

    let new = sim.current(1);
    assert_eq!(
        decisions,
        vec![
            job_created(new.job_id.0, 1),
            attempt_created(new, "h1", AttemptReason::Unstick),
            charged(new, 1, "h1"),
            assign_pending(new, "h1"),
            mint_ordered(new),
        ]
    );
    assert_eq!(new.attempt, 1);
    assert_eq!(sim.task_state(1), TaskState::Running);
    // J101: the pointer moves to the new job.
    assert_eq!(sim.state.tasks[&TaskId(1)].current_job, Some(new.job_id));
    assert_eq!(sim.state.tasks[&TaskId(1)].jobs.len(), 2);
}

#[test]
fn the_head_an_unstick_job_attests_passes_the_fence() {
    let (mut sim, _) = red_pr();
    sim.input(unstick());
    let new = sim.current(1);
    sim.start(new);

    let on_finish = sim.input(finish_with_branch(new, HEAD2));
    let on_read_back = sim.input(EventBody::PrUpdated(PrReadBack {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD2.into(),
    }));
    let on_green = sim.input(green(HEAD2));

    assert_eq!(
        on_finish[3],
        EventBody::PrOpenRequested(PrOpenRequested {
            task_id: TaskId(1),
            at: new,
            repo: REPO.into(),
            branch: "task/T-1".into(),
            head_sha: HEAD2.into(),
        })
    );
    // The PR is linked already: the read-back only closes the intent.
    assert_eq!(on_read_back, vec![]);
    assert_eq!(
        on_green,
        vec![EventBody::LanderArmRequested(LanderArm {
            pr: pr(7),
            head_sha: HEAD2.into()
        })]
    );
}

#[test]
fn the_pre_check_waits_while_an_unstick_job_holds_the_pr() {
    let (mut sim, _) = red_pr();
    sim.input(unstick());

    let decisions = sim.input(green(HEAD));

    // The live attempt will attest a head; refusing now would hold that head.
    assert_eq!(decisions, vec![]);
    assert_eq!(
        sim.state.landing(&pr(7)).unwrap().state,
        LandingState::Green
    );
}

#[test]
fn unstick_at_the_relaunch_cap_starts_a_job_with_no_counted_deaths() {
    let mut sim = capped();

    let decisions = sim.input(unstick());

    let new = sim.current(1);
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };
    assert_eq!(
        decisions,
        vec![
            job_created(new.job_id.0, 1),
            attempt_created(new, "h1", AttemptReason::Unstick),
            charged(new, 1, "h1"),
            changed(1, blocked, TaskState::Running, TransitionCause::Unstick),
            assign_pending(new, "h1"),
            mint_ordered(new),
        ]
    );
    assert_eq!(sim.state.jobs[&new.job_id].counted_deaths, 0);
}

#[test]
fn an_unstick_waits_for_a_host_and_is_placed_when_one_fits() {
    let mut sim = capped();
    sim.advance(Span::secs(30)).tick();

    let waiting = sim.input(unstick());
    let placed = sim.input(heartbeat("h1"));

    assert_eq!(waiting, vec![]);
    assert_eq!(placed[1], job_created(sim.current(1).job_id.0, 1));
    assert_eq!(
        placed[2],
        attempt_created(sim.current(1), "h1", AttemptReason::Unstick)
    );
}

#[test]
fn p4_refuses_a_pr_whose_task_is_not_running() {
    let (mut sim, _) = red_pr();
    sim.input(unstick());
    let new = sim.current(1);
    sim.start(new);
    let hold = worker_payload(json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    }));
    sim.input(result(new, hold, None));

    let decisions = sim.input(green(HEAD));

    assert_eq!(
        decisions,
        vec![EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
            pr: pr(7),
            head_sha: HEAD.into(),
            rule: PrecheckRule::P4,
            binding_fact: "T-1 is not running".into(),
        })]
    );
}

fn refusal(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

#[test]
fn unstick_is_refused_for_a_task_with_nothing_stuck() {
    let (sim, _) = Sim::running();

    assert_eq!(refusal(&sim, &unstick()), "T-1 has a live attempt");
    assert_eq!(refusal(&capped(), &unstick()), "admitted");
    assert_eq!(refusal(&red_pr().0, &unstick()), "admitted");
}

#[test]
fn a_recorded_unstick_that_does_not_apply_changes_nothing() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(unstick());

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.current(1), at);
    assert_eq!(sim.state.tasks[&TaskId(1)].unstick, None);
}

#[test]
fn task_add_is_checked_against_the_board() {
    let (sim, _) = Sim::running();
    let mut unknown_dep = task(2, Priority::P1);
    unknown_dep.deps = vec![TaskId(9)];
    let mut unknown_repo = task(2, Priority::P1);
    unknown_repo.repo = "acme/other".into();
    let mut with_goal = task(2, Priority::P1);
    with_goal.goal = Some("G-1".into());

    assert_eq!(refusal(&sim, &add_task(2, Priority::P1)), "admitted");
    assert_eq!(
        refusal(&sim, &add_task(1, Priority::P1)),
        "T-1 is not the next task id"
    );
    assert_eq!(
        refusal(&sim, &EventBody::TaskCreated(unknown_dep)),
        "dep T-9 is not a task"
    );
    assert_eq!(
        refusal(&sim, &EventBody::TaskCreated(unknown_repo)),
        "acme/other is not an enrolled repo"
    );
    assert_eq!(
        refusal(&sim, &EventBody::TaskCreated(with_goal)),
        "G-1 is not an open goal"
    );
    assert_eq!(sim.state.next_task_id(), TaskId(2));
}

#[test]
fn enrolling_a_repo_or_a_host_twice_is_refused() {
    let sim = Sim::ready();

    assert_eq!(
        refusal(&sim, &enrol_repo()),
        "acme/widgets is already enrolled"
    );
    assert_eq!(
        refusal(&sim, &enrol_host("h1")),
        "host h1 is already enrolled"
    );
    assert_eq!(refusal(&sim, &enrol_host("h2")), "admitted");
}
