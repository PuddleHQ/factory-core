//! Flow 5 §1.2, §2.3, §5 and §6: accept, reject, start, results and briefs.

mod common;
use common::goals::{goal, milestone};
use common::*;
use fc_domain::binding::IdleReason;
use fc_domain::brief::{Claim, LastFailure};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::{Value, json};

const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};

fn assigned() -> Sim {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim
}

#[test]
fn accept_then_started_take_the_attempt_to_running() {
    let mut sim = assigned();

    let on_accept = sim.input(accept("h1", J));
    let accepted = sim.attempt_state(J);
    let on_started = sim.input(started("h1", J));

    assert_eq!((on_accept, on_started), (vec![], vec![]));
    assert_eq!(accepted, AttemptState::Accepted);
    assert_eq!(sim.attempt_state(J), AttemptState::Running);
}

#[test]
fn an_accept_from_a_host_the_attempt_was_not_placed_on_is_answered_with_kill() {
    let mut sim = assigned();
    sim.input(enrol_host("h2"));

    let decisions = sim.input(accept("h2", J));

    assert_eq!(
        decisions,
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: J,
            host_id: "h2".into(),
            reason: KillReason::Superseded,
        })]
    );
    assert_eq!(sim.attempt_state(J), AttemptState::Assigned);
}

#[test]
fn a_started_for_an_attempt_that_is_not_current_is_answered_with_kill() {
    let mut sim = assigned();
    let stale = AttemptRef {
        job_id: JobId(13),
        attempt: 7,
    };

    let decisions = sim.input(started("h1", stale));

    assert_eq!(
        decisions,
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: stale,
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        })]
    );
}

#[test]
fn a_duplicate_accept_from_the_same_host_is_a_no_op() {
    let mut sim = assigned();
    sim.input(accept("h1", J));

    let decisions = sim.input(accept("h1", J));

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.attempt_state(J), AttemptState::Accepted);
}

fn reject(reason: RejectReason) -> EventBody {
    EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: J,
        reason,
        detail: "no space".into(),
    })
}

#[test]
fn a_reject_is_not_a_death_and_the_job_is_placed_again_on_the_next_tick() {
    let mut sim = assigned();

    let on_reject = sim.input(reject(RejectReason::DiskFull));
    let same_tick = sim.tick();
    let next_tick = sim.advance(Span::secs(15)).tick();

    let wait = queued(Some(T0 + Span::secs(15)));
    assert_eq!(
        on_reject,
        vec![
            released(J, ReleaseCause::Rejected),
            alert(
                AlertKind::HostRejected,
                Subject::Host {
                    host_id: "h1".into()
                },
                "J-13/1: disk-full"
            ),
            changed(
                1,
                TaskState::Running,
                wait.clone(),
                TransitionCause::Rejected
            ),
            row_held(1, backoff(T0 + Span::secs(15))),
        ]
    );
    assert_eq!(same_tick, vec![]);
    assert_eq!(
        next_tick,
        redispatch(at(13, 2), 1, wait, AttemptReason::Rejected)
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
    // A reject reports one occurrence: its alert is not cleared.
    let kinds: Vec<AlertKind> = sim.state.alerts.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [AlertKind::HostRejected]);
}

#[test]
fn a_runtime_unavailable_reject_keeps_the_host_out_until_a_heartbeat_reports_the_runtime() {
    let mut sim = assigned();
    sim.input(reject(RejectReason::RuntimeUnavailable));

    let next_tick = sim.advance(Span::secs(15)).tick();
    let after_heartbeat = sim.input(heartbeat("h1"));

    assert_eq!(
        next_tick,
        vec![
            row_held(1, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 0)
        ]
    );
    assert_eq!(
        after_heartbeat[0],
        attempt_created(at(13, 2), "h1", AttemptReason::Rejected)
    );
}

#[test]
fn a_finish_with_an_attested_branch_requests_the_pr_and_the_task_keeps_running() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(finish_with_branch(at, HEAD));

    assert_eq!(
        decisions,
        vec![
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::Worker {
                    outcome: WorkerOutcome::Finish,
                },
            }),
            released(at, ReleaseCause::Ended),
            job_finished(13, JobOutcome::Succeeded),
            EventBody::PrOpenRequested(PrOpenRequested {
                task_id: TaskId(1),
                at,
                repo: REPO.into(),
                branch: "task/T-1".into(),
                head_sha: HEAD.into(),
            }),
            revoke_ordered(at),
        ]
    );
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(
        sim.state.attempt(at).unwrap().reported_head_sha.as_deref(),
        Some(HEAD)
    );
}

#[test]
fn a_finish_whose_head_the_daemon_did_not_attest_is_refused_and_counts() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1", "head_sha": HEAD}
    }));

    let decisions = sim.input(result(at, payload, Some(attestation("task/T-1", HEAD2))));

    let mut expected = vec![
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::UnattestedHead,
            reason: format!(
                "result names task/T-1 at {HEAD}, the daemon attested task/T-1 at {HEAD2}"
            ),
        }),
        classified(at, Cause::InvalidResult, AttestedBy::Core, true),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(
        common::at(13, 2),
        1,
        queued(None),
        AttemptReason::Relaunch,
    ));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
}

#[test]
fn a_result_that_fails_the_schema_is_refused_with_the_error_as_the_relaunch_hint() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(
        at,
        json!({"schema": "worker/1", "kind": "worker"}),
        None,
    ));

    assert_eq!(
        decisions[0],
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::Schema,
            reason: "missing field `payload`".into(),
        })
    );
    assert_eq!(
        decisions[1],
        classified(at, Cause::InvalidResult, AttestedBy::Core, true)
    );
    assert_eq!(
        sim.state.tasks[&TaskId(1)].brief.last_failure,
        Some(LastFailure {
            kind: "invalid-result".into(),
            schema_errors: vec!["missing field `payload`".into()],
        })
    );
}

#[test]
fn a_finish_with_no_branch_closes_the_task_and_requests_cleanup() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(
        decisions,
        vec![
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::Worker {
                    outcome: WorkerOutcome::Finish,
                },
            }),
            released(at, ReleaseCause::Ended),
            job_finished(13, JobOutcome::Succeeded),
            changed(
                1,
                TaskState::Running,
                TaskState::Done { finished_by: None },
                TransitionCause::Finish
            ),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec!["/work/J-13/a1".into()],
            }),
            revoke_ordered(at),
        ]
    );
    let brief = &sim.state.tasks[&TaskId(1)].brief;
    assert_eq!(brief.finished.as_deref(), Some("implemented the thing"));
    assert_eq!(
        brief.verified,
        vec![Claim {
            claim: "tests pass".into(),
            command: "cargo test".into()
        }]
    );
}

#[test]
fn a_checkpoint_is_a_planned_death_that_relaunches_without_counting() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(
        at,
        worker_payload(&json!({"outcome": "checkpoint"})),
        None,
    ));

    let mut expected = vec![
        EventBody::ResultApplied(ResultApplied {
            at,
            outcome: Applied::Worker {
                outcome: WorkerOutcome::Checkpoint,
            },
        }),
        classified(at, Cause::Checkpoint, AttestedBy::Result, false),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(
        common::at(13, 2),
        1,
        queued(None),
        AttemptReason::Checkpoint,
    ));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_not_reproducible_hold_blocks_the_task_with_its_check() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "test", "name": "it_flakes"}}
    }));

    let decisions = sim.input(result(at, payload, None));

    let check = HoldCheck {
        kind: HoldCheckKind::Test,
        name: "it_flakes".into(),
    };
    assert_eq!(
        decisions[3],
        changed(
            1,
            TaskState::Running,
            TaskState::Blocked {
                reason: BlockedReason::NotReproducible { check }
            },
            TransitionCause::Hold
        )
    );
    assert_eq!(decisions.len(), 5);
}

#[test]
fn a_duplicate_hold_drops_the_task_naming_the_original() {
    let mut sim = Sim::ready();
    sim.start_task(1);
    let second = sim.start_task(2);
    let payload = worker_payload(
        &json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-1"}}),
    );

    let decisions = sim.input(result(second, payload, None));

    let blocked = TaskState::Blocked {
        reason: BlockedReason::Duplicate { of: TaskId(1) },
    };
    let dropped = TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(1) },
    };
    assert_eq!(
        decisions[3..5],
        [
            changed(
                2,
                TaskState::Running,
                blocked.clone(),
                TransitionCause::Hold
            ),
            changed(2, blocked, dropped, TransitionCause::Duplicate),
        ]
    );
}

#[test]
fn a_duplicate_hold_of_an_unknown_task_is_refused() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(
        &json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-9"}}),
    );

    let decisions = sim.input(result(at, payload, None));

    assert_eq!(
        decisions[0],
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::UnknownTask,
            reason: "duplicate of T-9, which is not another task".into(),
        })
    );
}

#[test]
fn a_finish_that_needs_a_decision_hands_over_to_a_follow_up() {
    let (mut sim, at) = Sim::running();
    let payload =
        worker_payload(&json!({"outcome": "finish-needs-decision", "needs_decision": "q1"}));

    let decisions = sim.input(result(at, payload, None));

    let mut follow_up = task(2, Priority::P2);
    follow_up.title = "task 1".into();
    follow_up.needs = vec!["D-1".into()];
    follow_up.source = TaskSource::NeedsDecision { parent: TaskId(1) };
    assert_eq!(
        decisions[4..6],
        [
            EventBody::TaskCreated(follow_up),
            changed(
                1,
                TaskState::Running,
                TaskState::Done {
                    finished_by: Some(TaskId(2))
                },
                TransitionCause::FinishedBy
            ),
        ]
    );
    assert_eq!(sim.task_state(2), queued(None));
}

#[test]
fn a_follow_up_of_a_decision_has_the_goal_of_its_parent() {
    let mut sim = Sim::ready();
    sim.input(EventBody::MilestoneCreated(milestone(1, None)));
    sim.input(EventBody::GoalCreated(goal(1, 1, &["it works"])));
    let at = sim.start_row(TaskCreated {
        goal: Some(GoalId(1)),
        ..task(1, Priority::P2)
    });
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});

    sim.input(result(at, worker_payload(&undecided), None));

    assert_eq!(sim.state.tasks[&TaskId(2)].goal, Some(GoalId(1)));
    sim.assert_replays();
}

/// F5-J83: the follow-up works on a branch of its own, so its text says where
/// the work of the row before it is, as far as the core knows.
#[test]
fn a_follow_up_of_a_decision_says_where_the_work_so_far_is() {
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let text_after = |ending: fn(AttemptRef, Value) -> EventBody| {
        let (mut sim, at) = Sim::running();
        sim.input(ending(at, worker_payload(&undecided)));
        sim.state.tasks[&TaskId(2)].text.clone()
    };
    let text = task(1, Priority::P2).text;

    let pushed = |at, payload| result(at, payload, Some(attestation("task/T-1", HEAD)));
    assert_eq!(
        text_after(pushed),
        format!(
            "{text}\n\nThe work of T-1 so far is on the branch `task/T-1`. \
             `git merge origin/task/T-1` brings it into yours."
        )
    );
    assert_eq!(
        text_after(unread),
        format!(
            "{text}\n\nThe work of T-1 so far may be on the branch `task/T-1`. \
             `git merge origin/task/T-1` brings it into yours."
        )
    );
    assert_eq!(text_after(|at, payload| result(at, payload, None)), text);
}

#[test]
fn each_follow_up_of_a_result_becomes_a_row_with_the_parents_priority() {
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "follow_ups": [{
            "name": "tidy the docs",
            "text": "the README is stale",
            "footprint": {"files": ["README.md"], "area": "docs"},
            "required_tags": ["linux"],
            "deps": ["T-1"]
        }]
    }));

    let decisions = sim.input(result(at, payload, None));

    let mut row = task(2, Priority::P2);
    row.title = "tidy the docs".into();
    row.text = "the README is stale".into();
    row.footprint = Footprint {
        files: vec!["README.md".into()],
        area: "docs".into(),
    };
    row.deps = vec![Edge::done(TaskId(1))];
    row.source = TaskSource::FollowUp { parent: TaskId(1) };
    assert_eq!(decisions[3], EventBody::TaskCreated(row));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// The worker is gone, so nobody could answer a refusal.
#[test]
fn a_follow_up_gets_its_paths_as_git_writes_them() {
    let cases = [
        ("src/a.rs", Some("src/a.rs")),
        (" ./src//a.rs ", Some("src/a.rs")),
        ("/src/a.rs", Some("src/a.rs")),
        ("src\\a.rs", Some("src/a.rs")),
        ("docs/../src/./a.rs", Some("src/a.rs")),
        ("src/", Some("src/**")),
        ("src/**", Some("src/**")),
        ("Src/A b.rs", Some("Src/A b.rs")),
        ("app/[id]/page.tsx", Some("app/[id]/page.tsx")),
        ("", None),
        (" / ", None),
        (".", None),
        ("src/../../a.rs", None),
        ("C:\\repo\\a.rs", None),
        ("src\\{a,b}.rs", None),
        ("app/[id\\]/page.tsx", None),
        ("src/{a\\}.rs", None),
        ("app/\\[id]/page.tsx", None),
    ];
    let (mut sim, at) = Sim::running();
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "follow_ups": [{
            "name": "x",
            "text": "",
            "footprint": {"files": cases.map(|(file, _)| file), "area": " docs "},
            "required_tags": []
        }]
    }));

    sim.input(result(at, payload, None));

    let footprint = &sim.state.tasks[&TaskId(2)].footprint;
    let files: Vec<&str> = cases.into_iter().filter_map(|(_, path)| path).collect();
    assert_eq!(footprint.files, files);
    assert_eq!(footprint.area, "docs");
}

fn follow_ups(n: usize) -> Value {
    let entry = json!({
        "name": "x",
        "text": "",
        "footprint": {"files": [], "area": "a"},
        "required_tags": []
    });
    worker_payload(&json!({"outcome": "finish", "follow_ups": vec![entry; n]}))
}

fn created(decisions: &[EventBody]) -> usize {
    decisions
        .iter()
        .filter(|d| matches!(d, EventBody::TaskCreated(_)))
        .count()
}

#[test]
fn a_result_with_more_follow_ups_than_the_cap_is_refused_and_creates_no_row() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(at, follow_ups(10_000), None));

    assert_eq!(
        decisions[0],
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::Schema,
            reason: "follow_ups has 10000 entries, at most 20".into(),
        })
    );
    assert_eq!(
        decisions[1],
        classified(at, Cause::InvalidResult, AttestedBy::Core, true)
    );
    assert_eq!(created(&decisions), 0);
}

#[test]
fn a_result_with_exactly_the_cap_of_follow_ups_is_applied() {
    let (mut sim, at) = Sim::running();

    let at_the_cap = sim.input(result(at, follow_ups(knobs::MAX_FOLLOW_UPS), None));

    assert_eq!(knobs::MAX_FOLLOW_UPS, 20);
    assert_eq!(created(&at_the_cap), 20);

    let (mut sim, at) = Sim::running();
    let one_over = sim.input(result(at, follow_ups(21), None));
    assert_eq!(created(&one_over), 0);
}

#[test]
fn a_result_for_an_attempt_that_is_not_current_is_recorded_and_never_applied() {
    let (mut sim, at) = Sim::running();
    let stale = AttemptRef {
        job_id: at.job_id,
        attempt: 9,
    };

    let decisions = sim.input(result(
        stale,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.attempt_state(at), AttemptState::Running);
    assert_eq!(sim.task_state(1), TaskState::Running);
}

fn brief_update(at: AttemptRef, key: &str, ops: Vec<BriefOp>) -> EventBody {
    EventBody::BriefUpdated(BriefUpdated {
        host_id: "h1".into(),
        at,
        brief_key: key.into(),
        request_id: "req-1".into(),
        ops,
        ts_host: T0 + Span::secs(5),
    })
}

#[test]
fn a_brief_update_from_the_current_attempt_is_folded_into_the_brief() {
    let (mut sim, at) = Sim::running();
    let ops = vec![
        BriefOp {
            op: BriefOpKind::Set,
            field: "next_step".into(),
            value: json!("cargo test"),
        },
        BriefOp {
            op: BriefOpKind::Append,
            field: "done".into(),
            value: json!("wrote the parser"),
        },
    ];

    let decisions = sim.input(brief_update(at, "T-1", ops));

    let brief = &sim.state.tasks[&TaskId(1)].brief;
    assert_eq!(decisions, vec![]);
    assert_eq!(brief.next_step, "cargo test");
    assert_eq!(brief.done, vec!["wrote the parser".to_owned()]);
    assert_eq!(brief.updated_at, Some(T0 + Span::secs(5)));
    assert_eq!(brief.worktree.as_deref(), Some("/work/J-13/a1"));
}

#[test]
fn a_brief_update_with_a_wrong_op_is_refused_whole() {
    let (mut sim, at) = Sim::running();
    let ops = vec![
        BriefOp {
            op: BriefOpKind::Append,
            field: "done".into(),
            value: json!("kept out"),
        },
        BriefOp {
            op: BriefOpKind::Set,
            field: "finished".into(),
            value: json!("early"),
        },
    ];

    let decisions = sim.input(brief_update(at, "T-1", ops));

    assert_eq!(
        decisions,
        vec![EventBody::BriefUpdateRefused(BriefUpdateRefused {
            at,
            brief_key: "T-1".into(),
            request_id: "req-1".into(),
            errors: vec!["finished: no Set op on this field".into()],
        })]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].brief.done, Vec::<String>::new());
}

#[test]
fn a_brief_update_for_another_tasks_brief_is_refused() {
    let (mut sim, at) = Sim::running();
    let ops = vec![BriefOp {
        op: BriefOpKind::Set,
        field: "next_step".into(),
        value: json!("x"),
    }];

    let decisions = sim.input(brief_update(at, "T-2", ops));

    assert_eq!(
        decisions,
        vec![EventBody::BriefUpdateRefused(BriefUpdateRefused {
            at,
            brief_key: "T-2".into(),
            request_id: "req-1".into(),
            errors: vec!["J-13/1 may not write brief T-2".into()],
        })]
    );
}

#[test]
fn a_token_request_of_a_live_attempt_orders_a_fresh_mint() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(EventBody::TokenRequested(TokenRequested {
        host_id: "h1".into(),
        at,
    }));

    assert_eq!(decisions, vec![mint_ordered(at)]);
}

/// The dev credential mode mints the user's one token every time (J105), so
/// the mint a push asks for has the fingerprint of the attempt's first.
#[test]
fn a_token_minted_twice_for_an_attempt_is_revoked_once() {
    let (mut sim, at) = Sim::running();
    sim.input(EventBody::TokenRequested(TokenRequested {
        host_id: "h1".into(),
        at,
    }));
    sim.input(minted(at));

    let decisions = sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    let revokes: Vec<&EventBody> = decisions
        .iter()
        .filter(|d| matches!(d, EventBody::TokenRevokeOrdered(_)))
        .collect();
    assert_eq!(
        revokes,
        [&EventBody::TokenRevokeOrdered(TokenRevokeOrdered {
            at,
            fingerprint: format!("fp-{at}"),
        })]
    );
}

#[test]
fn a_token_request_of_an_ended_attempt_orders_nothing() {
    let (mut sim, at) = Sim::running();
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    let decisions = sim.input(EventBody::TokenRequested(TokenRequested {
        host_id: "h1".into(),
        at,
    }));

    assert_eq!(decisions, vec![]);
}
