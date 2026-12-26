//! The skeleton's `unstick` (J80, J98) and the operator command checks (J86).

mod common;
use common::*;
use fc_domain::binding::{Binding, IdleReason};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    })
}

/// T-1 running with PR 7 linked and red.
fn red_pr() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    (sim, at)
}

/// The `pr-red` alert of PR 7 ends: the PR is held by a live attempt, or no
/// longer red.
fn red_cleared() -> EventBody {
    red_cleared_that_said(NO_FAULT)
}

fn red_cleared_that_said(why: &str) -> EventBody {
    EventBody::AlertCleared(Alert {
        kind: AlertKind::PrRed,
        subject: Subject::Pr { pr: pr(7) },
        detail: left(HEAD, 0, why),
    })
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
            red_cleared(),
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
        vec![
            EventBody::LanderArmRequested(LanderArm {
                pr: pr(7),
                head_sha: HEAD2.into()
            }),
            red_cleared_that_said(&format!(
                "none starts, because the current attempt attested {HEAD2}"
            )),
        ]
    );
}

/// F6-J96: the poller reads the PR fast while this holds.
#[test]
fn an_attested_head_is_awaited_for_ten_minutes_until_github_shows_it() {
    let (mut sim, _) = red_pr();
    let awaited = |sim: &Sim, after: Span| {
        let record = sim.state.landing(&pr(7)).unwrap();
        sim.state.awaits_head(record, sim.clock + after)
    };
    let at_rest = awaited(&sim, Span(0));
    sim.input(unstick());
    let second = sim.current(1);
    sim.start(second);
    sim.wait(Span::mins(15));
    sim.input(turn(second, 1));
    let while_it_runs = awaited(&sim, Span(0));
    sim.input(finish_with_branch(second, HEAD2));
    let reported = [
        awaited(&sim, Span(0)),
        awaited(&sim, Span::mins(10) + Span(-1)),
        awaited(&sim, Span::mins(10)),
    ];
    sim.input(observed(observation(HEAD, STOPPED)));
    let old_head_again = awaited(&sim, Span(0));
    sim.input(unstick());
    let third = sim.current(1);
    let with_a_newer_attempt = awaited(&sim, Span(0));
    sim.start(third);
    sim.input(finish_with_branch(third, HEAD2));
    let reported_again = awaited(&sim, Span(0));
    sim.input(observed(observation(HEAD2, STOPPED)));

    assert_eq!((at_rest, while_it_runs), (false, false));
    assert_eq!(reported, [true, true, false]);
    assert_eq!((old_head_again, with_a_newer_attempt), (true, false));
    assert_eq!((reported_again, awaited(&sim, Span(0))), (true, false));
}

/// The row left the PR when somebody closed it, and its next attempt attests
/// a head for another PR.
#[test]
fn a_pr_that_somebody_opens_again_awaits_no_head_of_its_old_row() {
    let (mut sim, _) = red_pr();
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..observation(HEAD, STOPPED)
    }));
    let second = sim.current(1);
    sim.start(second);
    sim.input(finish_with_branch(second, HEAD2));

    sim.input(observed(observation(HEAD, STOPPED)));

    let (_, attempt) = sim
        .state
        .current_attempt(&sim.state.tasks[&TaskId(1)])
        .unwrap();
    let record = sim.state.landing(&pr(7)).unwrap();
    assert_eq!(attempt.reported_head_sha.as_deref(), Some(HEAD2));
    assert_eq!(record.state, LandingState::Red);
    assert!(!sim.state.awaits_head(record, sim.clock));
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
    let (investigator, _, _) = deaths::investigators(&sim)[0];

    let decisions = sim.input(unstick());

    let new = sim.current(1);
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };
    assert_eq!(
        decisions[..7],
        [
            job_finished(investigator, JobOutcome::Cancelled),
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
    let (investigator, _, _) = deaths::investigators(&sim)[0];
    sim.advance(Span::secs(30)).tick();

    let waiting = sim.input(unstick());
    let placed = sim.input(heartbeat("h1"));

    assert_eq!(
        waiting[..2],
        [
            job_finished(investigator, JobOutcome::Cancelled),
            row_held(1, no_slot(&["linux"]))
        ]
    );
    assert_eq!(placed[1], job_created(sim.current(1).job_id.0, 1));
    assert_eq!(
        placed[2],
        attempt_created(sim.current(1), "h1", AttemptReason::Unstick)
    );
}

/// T-1 with PR 7 red and an unstick that waits: `h1` is suspect, so the
/// new job has no host.
fn waiting_unstick() -> Sim {
    let (mut sim, _) = red_pr();
    sim.advance(Span::secs(30)).tick();
    let decisions = sim.input(unstick());
    // T-1 is to launch, so the pull request needs nobody.
    assert_eq!(
        decisions,
        vec![row_held(1, no_slot(&["linux"])), red_cleared()]
    );
    sim
}

fn unstick_cancelled(state: &str) -> EventBody {
    EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
        task_id: TaskId(1),
        reason: format!(
            "T-1 is {state}: unstick needs blocked relaunch-cap, or running or blocked with a red, \
             conflicting, queue-failed, refused or unqueued PR, or one that was merged into another branch"
        ),
    })
}

#[test]
fn a_waiting_unstick_is_cancelled_when_its_pr_merges_and_the_task_closes_done() {
    let mut sim = waiting_unstick();
    let mut merged = observation(HEAD, STOPPED);
    merged.state = PrState::Merged;

    let on_merge = sim.input(observed(merged));
    let on_recovery = sim.input(heartbeat("h1"));

    assert_eq!(
        on_merge,
        vec![
            unstick_cancelled("Running"),
            changed(
                1,
                TaskState::Running,
                TaskState::Done { finished_by: None },
                TransitionCause::PrsMerged
            ),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec!["/work/J-13/a1".into()],
            }),
        ]
    );
    // The host is back, and no job starts on the merged task.
    assert_eq!(
        on_recovery,
        vec![EventBody::HostRecovered(HostSilence {
            host_id: "h1".into(),
            silence_s: 0,
        })]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].jobs, vec![JobId(13)]);
}

#[test]
fn a_waiting_unstick_is_cancelled_when_its_pr_turns_green() {
    let mut sim = waiting_unstick();

    let decisions = sim.input(green(HEAD));

    assert_eq!(
        decisions,
        vec![
            EventBody::LanderArmRequested(LanderArm {
                pr: pr(7),
                head_sha: HEAD.into()
            }),
            unstick_cancelled("Running"),
        ]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].unstick, None);
}

#[test]
fn a_waiting_unstick_is_cancelled_when_its_pr_closes_and_the_task_requeues() {
    let mut sim = waiting_unstick();
    let mut closed = observation(HEAD, None);
    closed.state = PrState::Closed;

    let on_close = sim.input(observed(closed));
    let on_recovery = sim.input(heartbeat("h1"));

    assert_eq!(
        on_close,
        vec![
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
            unstick_cancelled("Queued { not_before: None }"),
            // The row now waits in the queue: that is a wait of its own.
            row_held(1, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 0),
        ]
    );
    let next = sim.current(1);
    assert_eq!(on_recovery[1], job_created(next.job_id.0, 1));
    assert_eq!(
        on_recovery[2],
        attempt_created(next, "h1", AttemptReason::First)
    );
}

#[test]
fn an_unstick_waits_for_the_end_of_a_hard_stop() {
    let (mut sim, _) = red_pr();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: sim.clock + Span::hours(5),
        reason: "maintenance".into(),
    }));

    let under_stop = sim.input(unstick());
    let waiting = sim.state.tasks[&TaskId(1)].unstick.clone();
    let after_stop = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));

    assert_eq!(
        under_stop,
        vec![
            row_held(
                1,
                Binding::Stop {
                    scope: StopScope::Hard,
                    until: T0 + Span::hours(5),
                }
            ),
            red_cleared(),
        ]
    );
    assert_eq!(waiting.map(|asked| asked.reason), Some("red PR".to_owned()));
    let new = sim.current(1);
    assert_eq!(
        after_stop,
        vec![
            job_created(new.job_id.0, 1),
            attempt_created(new, "h1", AttemptReason::Unstick),
            charged(new, 1, "h1"),
            assign_pending(new, "h1"),
            mint_ordered(new),
        ]
    );
}

#[test]
fn p4_refuses_a_pr_whose_task_is_not_running() {
    let (mut sim, _) = red_pr();
    sim.input(unstick());
    let new = sim.current(1);
    sim.start(new);
    let hold = worker_payload(&json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    }));
    sim.input(result(new, hold, None));

    let decisions = sim.input(green(HEAD));

    assert_eq!(
        decisions,
        vec![
            EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
                pr: pr(7),
                head_sha: HEAD.into(),
                rule: PrecheckRule::P4,
                binding_fact: "T-1 is not running".into(),
            }),
            red_cleared_that_said("none starts, because T-1 is not running"),
            alert(
                AlertKind::PrRefused,
                Subject::Pr { pr: pr(7) },
                &format!(
                    "P4 refuses {HEAD}: T-1 is not running. It is blocked. Start a new run with \
                     `core task unstick T-1 --surgery <S-n> --reason <text>`, or end it with \
                     `core task drop T-1 --reason <text>`, which closes the PR"
                ),
            ),
        ]
    );
}

fn refusal(sim: &Sim, command: &EventBody) -> String {
    match admitted(&sim.state, command) {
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
    unknown_dep.deps = vec![Edge::done(TaskId(9))];
    let mut unknown_repo = task(2, Priority::P1);
    unknown_repo.repo = "acme/other".into();
    let mut with_goal = task(2, Priority::P1);
    with_goal.goal = Some(GoalId(1));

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
        "GL-1 is not an open goal"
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
