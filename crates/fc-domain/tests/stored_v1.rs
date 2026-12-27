//! The events the walking skeleton stored still decode and fold, and the
//! current wire shape of a job with and without a task.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{Outcome, Part, Unchecked, fold, replay};
use fc_domain::state::Owner;
use fc_domain::*;
use serde_json::{Value, json};

/// A log the skeleton's code recorded before `job.created`,
/// `reservation.charged`, `death.classified` and `result.applied` moved to
/// v2: a task relaunched after two deaths and a reject, then finished, with
/// its PR opened and green.
const SKELETON_LOG: &str = include_str!("fixtures/skeleton-v1-log.jsonl");

/// Recorded by the same code (044e0be), by `fixtures/record_044e0be.rs`:
/// three rows on a host with one slot, a refused result, a checkpoint, a
/// follow-up, a network death with its backoff, the relaunch cap, an
/// unstick, and a host that is lost with an attempt on it and returns.
const SCENES_LOG: &str = include_str!("fixtures/skeleton-v1-scenes.jsonl");

/// Recorded by the same code: a worker result whose envelope names another
/// kind. `fixer` was no kind then and is none now; `review` is one now.
const REFUSED_FIXER_LOG: &str = include_str!("fixtures/v1-refused-kind-fixer.jsonl");
const REFUSED_REVIEW_LOG: &str = include_str!("fixtures/v1-refused-kind-review.jsonl");

fn events(log: &str) -> Vec<Event> {
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The state the log rebuilds. Version 1 of the rules decided it, so the
/// replay folds it as one part and checks no decision of it. The assertions
/// on the state test the upcasters and the fold.
fn folded(log: &[Event]) -> State {
    let replayed = replay(log);
    let whole = Part {
        first_seq: 1,
        last_seq: log.len() as u64,
        rules_version: 1,
    };
    assert_eq!(
        (replayed.outcome, replayed.recomputed, replayed.folded),
        (Outcome::NotChecked(Unchecked::NoInput), 0, vec![whole])
    );
    replayed.state
}

/// The reason of every `result.refused` of the log.
fn refusals(log: &[Event]) -> Vec<&str> {
    log.iter()
        .filter_map(|event| {
            let EventBody::ResultRefused(refused) = &event.body else {
                return None;
            };
            Some(refused.reason.as_str())
        })
        .collect()
}

const AT: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};

/// F6-J186: a stored answer of before the field says that nothing is missing, and
/// the core acted on it.
#[test]
fn a_v1_read_of_a_branch_lacks_no_merged_work() {
    let answer = branch_read(AT, None);
    let mut payload = answer.to_envelope().payload;
    let removed = payload.as_object_mut().unwrap().remove("lacks_merged");
    assert_eq!(removed, Some(json!(false)));

    assert_eq!(v1("branch.read", payload).unwrap(), answer);
}

/// F5-J83: a stored result of before the field says nothing of the branch.
#[test]
fn a_v1_result_does_not_say_that_the_branch_is_absent() {
    let mut envelope = result(AT, json!({}), None).to_envelope();
    assert_eq!(envelope.version, 2);
    envelope.version = 1;
    envelope
        .payload
        .as_object_mut()
        .unwrap()
        .remove("branch_absent");

    let body = EventBody::from_envelope(envelope).unwrap();

    assert_eq!(body, unread(AT, json!({})));
}

fn stored(event_type: &str, version: u32, payload: Value) -> Envelope {
    Envelope {
        event_type: event_type.into(),
        version,
        payload,
    }
}

fn v1(event_type: &str, payload: Value) -> Result<EventBody, DecodeError> {
    EventBody::from_envelope(stored(event_type, 1, payload))
}

fn worker_job_v1() -> Value {
    json!({
        "job_id": "J-13", "kind": "worker", "schema": "worker/1", "task_id": "T-1",
        "tier": "standard",
        "limits": {
            "result_resume_max_tokens": 100_000, "token_budget": 250_000,
            "token_ceiling": 375_000, "turn_budget": 75, "turn_ceiling": 150
        }
    })
}

fn review_job() -> Value {
    json!({
        "job_id": "J-13", "kind": "review", "schema": "review/1", "priority": "P0",
        "subject": {"kind": "review", "repo": REPO, "pr": 7, "head_sha": HEAD},
        "tier": "complex",
        "limits": {
            "result_resume_max_tokens": 100_000, "token_budget": 400_000,
            "token_ceiling": 600_000, "turn_budget": 75, "turn_ceiling": 150
        }
    })
}

#[test]
fn the_log_the_skeleton_stored_decodes_and_folds() {
    let v1_of = |event_type: &str| {
        let marker = format!("\"type\":\"{event_type}\",\"version\":1");
        SKELETON_LOG.lines().filter(|l| l.contains(&marker)).count()
    };
    assert_eq!(
        [
            v1_of("job.created"),
            v1_of("reservation.charged"),
            v1_of("death.classified"),
            v1_of("result.applied")
        ],
        [1, 4, 2, 1]
    );

    let log = events(SKELETON_LOG);
    let state = folded(&log);

    assert_eq!(fold(&log), state);
    assert_eq!(state.last_seq, 130);
    let job = &state.jobs[&JobId(13)];
    assert_eq!(
        job.owner,
        Owner::Task {
            kind: TaskKind::Worker,
            task_id: TaskId(1),
            cleanups: vec![],
        }
    );
    assert_eq!(
        (job.state, job.attempts.len(), job.counted_deaths),
        (JobState::Succeeded, 4, 2)
    );
    // The row stays `running` while its PR lands.
    assert_eq!(state.tasks[&TaskId(1)].state, TaskState::Running);
}

#[test]
fn a_refusal_of_a_kind_that_exists_now_folds_with_the_text_it_was_stored_with() {
    let log = events(REFUSED_REVIEW_LOG);

    let state = folded(&log);

    assert_eq!(fold(&log), state);
    assert_eq!(
        refusals(&log),
        ["unknown variant `review`, expected `worker`"]
    );
}

#[test]
fn a_refusal_of_a_kind_that_never_existed_folds_with_the_text_it_was_stored_with() {
    let log = events(REFUSED_FIXER_LOG);

    let state = folded(&log);

    assert_eq!(fold(&log), state);
    assert_eq!(
        refusals(&log),
        ["unknown variant `fixer`, expected `worker`"]
    );
}

#[test]
fn the_scenes_the_skeleton_stored_fold() {
    let log = events(SCENES_LOG);
    let count = |event_type: &str| {
        log.iter()
            .filter(|event| event.body.type_name() == event_type)
            .count()
    };
    let deaths: Vec<Cause> = log
        .iter()
        .filter_map(|event| {
            let EventBody::DeathClassified(death) = &event.body else {
                return None;
            };
            Some(death.cause)
        })
        .collect();

    let state = folded(&log);

    assert_eq!(fold(&log), state);
    assert_eq!(state.last_seq, 488);
    assert_eq!(refusals(&log), ["missing field `head_sha`"; 4]);
    assert_eq!(
        deaths,
        [
            Cause::InvalidResult,
            Cause::Checkpoint,
            Cause::Network,
            Cause::InvalidResult,
            Cause::InvalidResult,
            Cause::InvalidResult,
            Cause::RuntimeDropped,
            Cause::HostLost,
        ]
    );
    assert_eq!(
        [
            count("task.created"),
            count("task.unstuck"),
            count("host.lost"),
            count("job.created"),
            count("attempt.created"),
        ],
        [5, 1, 1, 6, 13]
    );
    // T-4 is the follow-up of T-1, and T-9 runs again on the returned host.
    assert_eq!(
        state.tasks[&TaskId(4)].source,
        TaskSource::FollowUp { parent: TaskId(1) }
    );
    assert_eq!(
        [1, 2, 3, 4, 9].map(|n| state.tasks[&TaskId(n)].state.clone()),
        [
            TaskState::Done { finished_by: None },
            TaskState::Done { finished_by: None },
            TaskState::Done { finished_by: None },
            TaskState::Done { finished_by: None },
            TaskState::Running,
        ]
    );
}

#[test]
fn a_v1_boot_was_decided_by_version_1_of_the_rules() {
    let body = v1(
        "core.booted",
        json!({"core_version": "0.1.0", "boot_id": "b1", "at": 7, "config": {"tiers": {}}}),
    )
    .unwrap();

    assert_eq!(
        body,
        EventBody::CoreBooted(CoreBooted {
            core_version: "0.1.0".into(),
            boot_id: "b1".into(),
            at: Timestamp(7),
            config: CoreConfig::default(),
            rules_version: 1,
        })
    );
}

#[test]
fn a_v1_job_is_the_worker_job_of_its_task() {
    let body = v1("job.created", worker_job_v1()).unwrap();

    assert_eq!(body, job_created(13, 1));
    // Every v1 payload is a v2 payload: a worker job is stored as before.
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        json!({"type": "job.created", "version": 2, "payload": worker_job_v1()})
    );
}

#[test]
fn a_job_without_a_task_is_stored_with_its_subject_and_priority() {
    let body = EventBody::JobCreated(JobCreated {
        job_id: JobId(13),
        work: Work::Taskless(Taskless {
            work: TasklessWork::Review {
                subject: ReviewSubject {
                    repo: REPO.into(),
                    pr: 7,
                    head_sha: HEAD.into(),
                },
            },
            priority: Some(Priority::P0),
        }),
        tier: Tier::Complex,
        limits: knobs::READER_LIMITS,
        schema: "review/1".into(),
    });

    let json = serde_json::to_value(&body).unwrap();

    assert_eq!(
        json,
        json!({"type": "job.created", "version": 2, "payload": review_job()})
    );
    assert_eq!(serde_json::from_value::<EventBody>(json).unwrap(), body);
}

#[test]
fn a_job_is_not_stored_with_the_owner_of_another_kind() {
    let decode = |payload: Value| {
        EventBody::from_envelope(stored("job.created", 2, payload))
            .map_err(|error| error.to_string())
    };
    let without = |mut payload: Value, field: &str| {
        payload.as_object_mut().unwrap().remove(field);
        payload
    };
    let mut review_of_a_task = without(review_job(), "subject");
    review_of_a_task["task_id"] = json!("T-1");
    let refused = Err(
        "job.created payload does not decode: data did not match any variant of untagged \
         enum Work"
            .to_owned(),
    );

    assert_eq!(decode(without(worker_job_v1(), "task_id")), refused);
    assert_eq!(decode(review_of_a_task), refused);
    assert_eq!(decode(without(review_job(), "subject")), refused);
}

#[test]
fn a_v1_reservation_names_its_task() {
    let body = v1(
        "reservation.charged",
        json!({
            "job_id": "J-13", "attempt": 1, "host_id": "h1", "task_id": "T-1",
            "class": {"area": "core", "kind": "worker", "tags": ["linux"]},
            "size": {"cores_milli": 4_000, "disk_mb": 20_480, "ram_mb": 8_192}
        }),
    )
    .unwrap();

    assert_eq!(body, charged(AT, 1, "h1"));
}

#[test]
fn a_v1_death_has_no_backoff_end_of_its_own() {
    let body = v1(
        "death.classified",
        json!({
            "job_id": "J-13", "attempt": 1, "attested_by": "daemon", "cause": "unknown",
            "counted": true
        }),
    )
    .unwrap();

    assert_eq!(
        body,
        classified(AT, Cause::Unknown, AttestedBy::Daemon, true)
    );
}

#[test]
fn a_v1_applied_result_is_a_workers() {
    let body = v1(
        "result.applied",
        json!({"job_id": "J-13", "attempt": 4, "outcome": "finish"}),
    )
    .unwrap();

    assert_eq!(
        body,
        EventBody::ResultApplied(ResultApplied {
            at: at(13, 4),
            outcome: Applied::Worker {
                outcome: WorkerOutcome::Finish
            },
        })
    );
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        json!({
            "type": "result.applied", "version": 2,
            "payload": {"job_id": "J-13", "attempt": 4, "kind": "worker", "outcome": "finish"}
        })
    );
}

#[test]
fn an_applied_review_is_stored_with_its_verdict() {
    let body = EventBody::ResultApplied(ResultApplied {
        at: AT,
        outcome: Applied::Review {
            verdict: ReviewVerdict::Notes,
        },
    });

    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        json!({
            "type": "result.applied", "version": 2,
            "payload": {"job_id": "J-13", "attempt": 1, "kind": "review", "verdict": "notes"}
        })
    );
}

fn row_v1(deps: &Value) -> Value {
    json!({
        "task_id": "T-3", "repo": REPO, "title": "task 3", "text": "do the thing",
        "kind": "worker", "goal": null, "priority": "P2",
        "footprint": {"files": ["src/**"], "area": "core"},
        "required_tags": ["linux"], "deps": deps, "needs": [], "source": {"kind": "cli"}
    })
}

#[test]
fn a_v1_dep_waits_until_the_task_is_done() {
    let mut expected = task(3, Priority::P2);
    expected.deps = [1, 2].map(|n| Edge::done(TaskId(n))).into();

    let body = v1("task.created", row_v1(&json!(["T-1", "T-2"]))).unwrap();

    assert_eq!(body, EventBody::TaskCreated(expected));
    assert_eq!(
        body.to_envelope().payload["deps"],
        json!([{"task_id": "T-1", "until": "done"}, {"task_id": "T-2", "until": "done"}])
    );
}

/// A v1 row could name one task twice.
#[test]
fn a_stored_row_with_v1_deps_folds_to_one_edge_for_each_task() {
    let mut log = events(SKELETON_LOG);
    let mut row = log.last().unwrap().clone();
    row.seq += 1;
    row.body = v1("task.created", row_v1(&json!(["T-1", "T-1"]))).unwrap();
    log.push(row);

    let state = folded(&log);

    assert_eq!(
        state.tasks[&TaskId(3)].deps,
        [(TaskId(1), Until::Done)].into()
    );
}

#[test]
fn a_v1_row_without_a_list_of_deps_does_not_decode() {
    for deps in [Value::Null, json!("T-1")] {
        let error = v1("task.created", row_v1(&deps)).unwrap_err();
        assert!(matches!(error, DecodeError::Payload { .. }), "{error:?}");
    }
}

/// A v2 row was from before rows that repair a pull request and rows that a
/// decision made.
#[test]
fn a_v2_row_repairs_nothing_and_comes_from_no_ruling() {
    let deps = json!([{"task_id": "T-1", "until": "ended"}]);
    let expected = TaskCreated {
        deps: vec![Edge {
            task_id: TaskId(1),
            until: Until::Ended,
        }],
        fix_of: None,
        rulings: Vec::new(),
        ..task(3, Priority::P2)
    };

    let body = EventBody::from_envelope(stored("task.created", 2, row_v1(&deps))).unwrap();

    assert_eq!(body, EventBody::TaskCreated(expected));
    let now = body.to_envelope();
    assert_eq!(now.version, 4);
    assert_eq!(now.payload["fix_of"], Value::Null);
    assert_eq!(now.payload["rulings"], json!([]));
}

/// Flow 11 §6.3 and §7.1.
#[test]
fn a_v3_row_covers_nothing_and_repairs_no_fault_of_a_goal() {
    let mut old = row_v1(&json!([]));
    old["fix_of"] = Value::Null;
    old["rulings"] = json!([{"decision_id": "D-1", "ruling_no": 2}]);
    old["goal"] = json!("GL-4");
    let expected = TaskCreated {
        goal: Some(GoalId(4)),
        rulings: vec![RulingRef {
            decision_id: "D-1".into(),
            ruling_no: 2,
        }],
        ..task(3, Priority::P2)
    };

    let body = EventBody::from_envelope(stored("task.created", 3, old)).unwrap();

    assert_eq!(body, EventBody::TaskCreated(expected));
    let now = body.to_envelope();
    assert_eq!(now.version, 4);
    assert_eq!(now.payload["covers"], json!([]));
    assert_eq!(now.payload["fault_of"], Value::Null);
}

#[test]
fn a_row_is_stored_with_what_it_covers_and_with_the_goal_of_its_fault() {
    let built = stored_row(TaskCreated {
        goal: Some(GoalId(4)),
        covers: vec![CriterionId(2).into(), "S-USER-3".into()],
        source: TaskSource::FollowUp { parent: TaskId(1) },
        ..task(3, Priority::P2)
    });
    let repairs = stored_row(TaskCreated {
        fault_of: Some(GoalId(4)),
        source: TaskSource::FollowUp { parent: TaskId(1) },
        ..task(3, Priority::P2)
    });

    assert_eq!(built["covers"], json!(["a2", "S-USER-3"]));
    assert_eq!(built["fault_of"], Value::Null);
    assert_eq!(repairs["covers"], json!([]));
    assert_eq!(repairs["fault_of"], json!("GL-4"));
}

/// `row` as the log keeps it, once it reads back as the same row.
fn stored_row(row: TaskCreated) -> Value {
    let body = EventBody::TaskCreated(row);
    assert_eq!(body.kind(), Kind::Decision);
    let envelope = body.to_envelope();
    assert_eq!(EventBody::from_envelope(envelope.clone()).unwrap(), body);
    envelope.payload
}

fn fix_of(reason: FixReason, checks: Vec<FailedCheck>) -> FixOf {
    FixOf {
        task_id: TaskId(1),
        repo: REPO.into(),
        pr: 7,
        head_sha: HEAD.into(),
        reason,
        checks,
        plan: None,
    }
}

/// Flow 1 §1.
#[test]
fn a_fix_row_is_stored_with_the_pull_request_and_the_head_that_it_repairs() {
    let payload = stored_row(TaskCreated {
        source: TaskSource::Fix,
        fix_of: Some(fix_of(FixReason::Conflict, Vec::new())),
        ..task(2, Priority::P0)
    });

    assert_eq!(payload["source"], json!({"kind": "fix"}));
    assert_eq!(
        payload["fix_of"],
        json!({
            "task_id": "T-1",
            "repo": REPO,
            "pr": 7,
            "head_sha": HEAD,
            "reason": {"kind": "conflict"},
            "checks": [],
        })
    );
    assert_eq!(fix_of(FixReason::Conflict, Vec::new()).pr_ref(), pr(7));
}

/// Flow 1 §4.
#[test]
fn a_fix_row_is_stored_with_why_its_round_started() {
    let failed = |name: &str, run_id| Check {
        name: name.into(),
        required: true,
        conclusion: Some(Conclusion::Failure),
        run_id,
    };
    let checks = FailedCheck::list(&[failed("test", Some(9)), failed("lint", None)]);
    let named = json!([{"name": "test", "run_id": 9}, {"name": "lint", "run_id": null}]);
    let stored = |reason| {
        let row = stored_row(TaskCreated {
            source: TaskSource::Fix,
            fix_of: Some(fix_of(reason, checks.clone())),
            ..task(2, Priority::P0)
        });
        // Whatever the reason: a head can be in conflict and red at once.
        assert_eq!(row["fix_of"]["checks"], named);
        row["fix_of"]["reason"].clone()
    };

    assert_eq!(
        stored(FixReason::Block {
            judgment_id: JudgmentId(3),
        }),
        json!({"kind": "block", "judgment_id": "V-3"})
    );
    assert_eq!(stored(FixReason::Checks), json!({"kind": "checks"}));
    assert_eq!(stored(FixReason::Conflict), json!({"kind": "conflict"}));
    assert_eq!(
        stored(FixReason::QueueRemoval {
            reason: GithubText::new("failed_checks"),
            checks: checks.clone(),
        }),
        json!({"kind": "queue-removal", "reason": "failed_checks", "checks": named})
    );
}

/// J79: a row is stored for good, so no text of GitHub makes it large.
#[test]
fn the_reason_of_a_fix_round_has_limits() {
    let failed: Vec<Check> = (0..51)
        .map(|n| Check {
            name: format!("{n}{}", "\u{e9}".repeat(600)),
            required: true,
            conclusion: Some(Conclusion::Failure),
            run_id: Some(n),
        })
        .collect();

    let named = FailedCheck::list(&failed);

    assert_eq!(named.len(), 50);
    assert_eq!(named[49].run_id, Some(49));
    let name = format!("49{}", "\u{e9}".repeat(498));
    assert_eq!(named[49].name.as_str(), name);
}

/// Flow 2 §6 and §10.
#[test]
fn a_row_of_a_decision_is_stored_with_its_option_and_its_ruling() {
    let decision_id = DecisionId::from("D-1");
    let option = stored_row(TaskCreated {
        needs: vec![decision_id.clone()],
        source: TaskSource::Decision {
            decision_id: decision_id.clone(),
            option_id: "A".into(),
        },
        rulings: vec![RulingRef {
            decision_id: decision_id.clone(),
            ruling_no: 1,
        }],
        ..task(4, Priority::P2)
    });
    let research = stored_row(TaskCreated {
        source: TaskSource::Steer { decision_id },
        ..task(5, Priority::P2)
    });

    assert_eq!(
        option["source"],
        json!({"kind": "decision", "decision_id": "D-1", "option_id": "A"})
    );
    assert_eq!(
        option["rulings"],
        json!([{"decision_id": "D-1", "ruling_no": 1}])
    );
    assert_eq!(
        research["source"],
        json!({"kind": "steer", "decision_id": "D-1"})
    );
}

/// Flow 6 §7 and §11.
#[test]
fn the_end_of_a_fix_row_and_the_head_it_pushed_are_stored_as_flow_6_names_them() {
    let dropped = changed(
        2,
        TaskState::Running,
        TaskState::Dropped {
            reason: DropReason::PrClosed,
        },
        TransitionCause::PrClosed,
    );
    let attested = head_attested(7, HEAD2, at(20, 1));

    for body in [&dropped, &attested] {
        assert_eq!(&EventBody::from_envelope(body.to_envelope()).unwrap(), body);
    }
    assert_eq!(
        dropped.to_envelope().payload["to"],
        json!({"state": "dropped", "reason": {"kind": "pr-closed"}})
    );
    assert_eq!(
        serde_json::to_value(&attested).unwrap(),
        json!({
            "type": "pr.head_attested", "version": 1,
            "payload": {
                "repo": REPO, "number": 7, "head_sha": HEAD2, "job_id": "J-20", "attempt": 1
            }
        })
    );
}
