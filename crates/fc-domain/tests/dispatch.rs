//! Flow 5 §2: eligibility, order, placement and the dispatch transaction.

mod common;
use common::*;
use fc_domain::binding::{Binding, IdleReason};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::*;
use serde_json::json;

#[test]
fn a_queued_task_is_dispatched_in_one_transaction() {
    let mut sim = Sim::ready();

    let decisions = sim.input(add_task(1, Priority::P2));

    // The job's id is the sequence number of its `job.created` (F5-J1).
    assert_eq!(
        decisions,
        vec![
            job_created(13, 1),
            attempt_created(at(13, 1), "h1", AttemptReason::First),
            charged(at(13, 1), 1, "h1"),
            changed(
                1,
                queued(None),
                TaskState::Running,
                TransitionCause::Dispatch
            ),
            assign_pending(at(13, 1), "h1"),
            mint_ordered(at(13, 1)),
        ]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].current_job, Some(JobId(13)));
}

#[test]
fn a_job_token_for_a_workflow_footprint_asks_for_the_workflows_permission() {
    let mut sim = Sim::ready();
    let mut row = task(1, Priority::P2);
    row.footprint.files = vec![".github/workflows/ci.yml".into()];

    let decisions = sim.input(EventBody::TaskCreated(row));

    assert_eq!(
        decisions.last(),
        Some(&EventBody::TokenMintOrdered(TokenMintOrdered {
            at: at(13, 1),
            repo: REPO.into(),
            permissions: vec!["contents:write".into(), "workflows".into()],
        }))
    );
}

fn one_slot(sim: &mut Sim) {
    let mut one = registration("h1", 16, &[]);
    one.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(one));
}

#[test]
fn the_queue_orders_by_priority_then_creation() {
    let mut sim = Sim::ready();
    one_slot(&mut sim);
    let first = sim.start_task(1);
    let full = no_slot(&["linux"]);
    assert_eq!(
        sim.input(add_task(2, Priority::P2)),
        vec![
            row_held(2, full.clone()),
            fill_stopped(IdleReason::Limit, full.clone(), 1)
        ]
    );
    assert_eq!(
        sim.input(add_task(3, Priority::P0)),
        vec![row_held(3, full)]
    );
    assert_eq!(
        Board::of(&sim.state).place(&Candidate::Row(&sim.state.tasks[&TaskId(2)])),
        Err(no_slot(&["linux"]))
    );

    let finish = worker_payload(&json!({"outcome": "finish"}));
    let decisions = sim.input(result(first, finish, None));

    // The slot frees up, and the P0 row created last takes it.
    let third = sim.current(3);
    assert_eq!(
        decisions[..5],
        [
            EventBody::ResultApplied(ResultApplied {
                at: first,
                outcome: Applied::Worker {
                    outcome: WorkerOutcome::Finish,
                },
            }),
            released(first, ReleaseCause::Ended),
            job_finished(first.job_id.0, JobOutcome::Succeeded),
            changed(
                1,
                TaskState::Running,
                TaskState::Done { finished_by: None },
                TransitionCause::Finish
            ),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec![format!("/work/{}/a1", first.job_id)],
            }),
        ]
    );
    assert_eq!(decisions[5], revoke_ordered(first));
    assert_eq!(decisions[6], job_created(third.job_id.0, 3));
    assert_eq!(sim.task_state(2), queued(None));
}

#[test]
fn rows_of_one_priority_launch_in_creation_order() {
    let mut sim = Sim::ready();
    one_slot(&mut sim);
    let first = sim.start_task(1);
    sim.input(add_task(2, Priority::P1));
    sim.input(add_task(3, Priority::P1));

    sim.input(result(
        first,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(sim.task_state(3), queued(None));
}

#[test]
fn a_row_that_cannot_be_placed_does_not_block_the_row_behind_it() {
    let mut sim = Sim::ready();
    let mut windows = task(1, Priority::P0);
    windows.required_tags = ["windows".to_owned()].into();

    let waiting = sim.input(EventBody::TaskCreated(windows));
    let decisions = sim.input(add_task(2, Priority::P3));

    // No registered host carries the tag: an alert, not a silent wait (J56).
    assert_eq!(
        waiting,
        vec![
            row_held(1, no_slot(&["windows"])),
            fill_stopped(IdleReason::Limit, no_slot(&["windows"]), 0),
            alert(
                AlertKind::Unfittable,
                Subject::Task { task_id: TaskId(1) },
                "no registered host has the tags and the capacity"
            ),
        ]
    );
    assert_eq!(decisions[0], job_created(18, 2));
    assert_eq!(sim.task_state(1), queued(None));
}

#[test]
fn placement_takes_the_host_with_the_most_free_cores() {
    let mut sim = Sim::ready();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 32, &[]));

    let decisions = sim.input(add_task(1, Priority::P2));

    assert_eq!(
        decisions[1],
        attempt_created(sim.current(1), "h2", AttemptReason::First)
    );
}

#[test]
fn a_tie_in_free_cores_goes_to_the_lower_host_id() {
    let mut sim = Sim::ready();
    sim.input(enrol_host("h0"));
    sim.input(register("h0", 16, &[]));

    let decisions = sim.input(add_task(1, Priority::P2));

    assert_eq!(
        decisions[1],
        attempt_created(sim.current(1), "h0", AttemptReason::First)
    );
}

#[test]
fn a_reservation_must_fit_under_the_load_ceiling() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    let mut desktop = enrol_host("h1");
    if let EventBody::HostEnrolled(host) = &mut desktop {
        host.load_ceiling_pct = Some(75);
    }
    sim.input(desktop);
    // 8 cores at 75 %: 6 cores of capacity, so one 4-core worker fits.
    sim.input(register("h1", 8, &[]));

    let first = sim.input(add_task(1, Priority::P2));
    let second = sim.input(add_task(2, Priority::P2));

    assert_eq!(first.len(), 6);
    assert_eq!(
        second,
        vec![
            row_held(2, no_room()),
            fill_stopped(IdleReason::Limit, no_room(), 1)
        ]
    );
    assert_eq!(
        Board::of(&sim.state).place(&Candidate::Row(&sim.state.tasks[&TaskId(2)])),
        Err(no_room())
    );
}

#[test]
fn max_jobs_caps_the_live_attempts_of_a_host() {
    let mut sim = Sim::ready();
    let mut capped = registration("h1", 16, &[]);
    capped.properties.max_jobs = Some(1);
    sim.input(EventBody::HostRegistered(capped));

    sim.input(add_task(1, Priority::P2));
    let second = sim.input(add_task(2, Priority::P2));

    assert_eq!(
        second,
        vec![
            row_held(2, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 1)
        ]
    );
}

#[test]
fn a_row_waits_until_its_deps_are_done() {
    let mut sim = Sim::ready();
    let first = sim.start_task(1);
    let mut dependent = task(2, Priority::P0);
    dependent.deps = vec![Edge::done(TaskId(1))];

    let waiting = sim.input(EventBody::TaskCreated(dependent));
    let decisions = sim.input(result(
        first,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(
        waiting,
        vec![row_held(
            2,
            Binding::Deps {
                tasks: [TaskId(1)].into()
            }
        )]
    );
    assert!(decisions.contains(&job_created(sim.current(2).job_id.0, 2)));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

#[test]
fn a_hard_stop_blocks_launches_until_it_ends() {
    let mut sim = Sim::ready();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::secs(20),
        reason: "maintenance".into(),
    }));

    let stopped = sim.input(add_task(1, Priority::P0));
    let resumed = sim.advance(Span::secs(20)).tick();

    let stop = Binding::Stop {
        scope: StopScope::Hard,
        until: T0 + Span::secs(20),
    };
    assert_eq!(
        stopped,
        vec![
            row_held(1, stop.clone()),
            fill_stopped(IdleReason::Stop, stop, 0)
        ]
    );
    assert_eq!(resumed[0], job_created(18, 1));
}

#[test]
fn a_host_from_before_a_core_restart_is_not_placed_on_until_it_registers() {
    let mut sim = Sim::ready();
    sim.boot(config(None));

    let before = sim.input(add_task(1, Priority::P2));
    let after = sim.input(register("h1", 16, &[]));

    assert_eq!(
        before,
        vec![
            row_held(1, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 0)
        ]
    );
    assert_eq!(
        after[0],
        EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![],
        })
    );
    assert_eq!(after[1], job_created(19, 1));
}
