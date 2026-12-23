//! Death verdicts for kills the core ordered, result refusals, and the
//! cleanup of a worktree two attempts shared.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

fn kill_ordered(at: AttemptRef, reason: KillReason) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason,
    })
}

/// The decisions of a running attempt's death by `cause`, after the core
/// ordered its kill for `ordered`.
fn verdict(ordered: Option<KillReason>, cause: Cause) -> Vec<EventBody> {
    let (mut sim, at) = Sim::running();
    if let Some(reason) = ordered {
        sim.input(kill_ordered(at, reason));
    }
    sim.input(death(at, cause))
}

#[test]
fn a_death_echoing_a_kill_the_core_ordered_is_attested_by_the_core() {
    let at = at(13, 1);

    assert_eq!(
        verdict(Some(KillReason::CoreRestart), Cause::CoreRestart)[0],
        classified(at, Cause::CoreRestart, AttestedBy::Core, false)
    );
    assert_eq!(
        verdict(Some(KillReason::BudgetExceeded), Cause::BudgetExceeded)[0],
        classified(at, Cause::BudgetExceeded, AttestedBy::Core, true)
    );
    assert_eq!(
        verdict(Some(KillReason::Cancelled), Cause::Cancelled),
        vec![
            classified(at, Cause::Cancelled, AttestedBy::Core, false),
            released(at, ReleaseCause::Dead),
            job_finished(13, JobOutcome::Cancelled),
            revoke_ordered(at),
        ]
    );
}

#[test]
fn a_death_claiming_a_kill_the_core_did_not_order_is_unknown() {
    let at = at(13, 1);
    let unknown = classified(at, Cause::Unknown, AttestedBy::Daemon, true);

    assert_eq!(verdict(None, Cause::CoreRestart)[0], unknown);
    assert_eq!(verdict(None, Cause::Cancelled)[0], unknown);
    assert_eq!(
        verdict(Some(KillReason::HungIdle), Cause::Cancelled)[0],
        unknown
    );
    assert_eq!(
        verdict(None, Cause::BudgetExceeded)[0],
        classified(at, Cause::BudgetExceeded, AttestedBy::Daemon, true)
    );
}

fn refusal(at: AttemptRef, refusal: ResultRefusal, reason: &str) -> EventBody {
    EventBody::ResultRefused(ResultRefused {
        at,
        refusal,
        reason: reason.into(),
    })
}

#[test]
fn a_follow_up_with_an_unknown_dep_refuses_the_result() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "follow_ups": [{
            "name": "docs",
            "text": "write the docs",
            "footprint": {"files": ["docs/**"], "area": "docs"},
            "required_tags": ["linux"],
            "deps": ["T-1", "T-9"]
        }]
    }));

    let decisions = sim.input(result(at, payload, None));

    assert_eq!(
        decisions[0],
        refusal(
            at,
            ResultRefusal::UnknownTask,
            "follow-up dep T-9 is not a task"
        )
    );
}

#[test]
fn a_branch_with_no_attestation_at_all_refuses_the_result() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1", "head_sha": HEAD},
    }));

    let decisions = sim.input(result(at, payload, None));

    assert_eq!(
        decisions[0],
        refusal(
            at,
            ResultRefusal::UnattestedHead,
            &format!("result names task/T-1 at {HEAD}, the daemon attested nothing")
        )
    );
}

#[test]
fn a_worktree_two_attempts_shared_is_cleaned_once() {
    let (mut sim, first) = Sim::running();
    sim.input(result(
        first,
        worker_payload(&json!({"outcome": "checkpoint"})),
        None,
    ));
    let second = sim.current(1);
    sim.input(minted(second));
    sim.input(accept("h1", second));
    let mut same_worktree = started("h1", second);
    if let EventBody::AttemptStarted(e) = &mut same_worktree {
        e.worktree_path = "/work/J-13/a1".into();
    }
    sim.input(same_worktree);

    let decisions = sim.input(result(
        second,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    let cleanups: Vec<&EventBody> = decisions
        .iter()
        .filter(|d| matches!(d, EventBody::CleanupRequested(_)))
        .collect();
    assert_eq!(second, at(13, 2));
    assert_eq!(
        cleanups,
        vec![&EventBody::CleanupRequested(CleanupRequested {
            of: CleanupOf::Task(TaskId(1)),
            host_id: "h1".into(),
            paths: vec!["/work/J-13/a1".into()],
        })]
    );
}

#[test]
fn an_attempt_that_never_started_leaves_no_worktree_to_clean() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let first = sim.current(1);
    sim.input(minted(first));
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: first,
        reason: RejectReason::Capacity,
        detail: String::new(),
    }));
    sim.wait(Span::secs(20));
    let second = sim.current(1);
    sim.start(second);

    let decisions = sim.input(result(
        second,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(second, at(13, 2));
    assert!(sim.state.attempt(first).is_some_and(|a| a.run.is_none()));
    assert!(
        decisions.contains(&EventBody::CleanupRequested(CleanupRequested {
            of: CleanupOf::Task(TaskId(1)),
            host_id: "h1".into(),
            paths: vec!["/work/J-13/a2".into()],
        }))
    );
}
