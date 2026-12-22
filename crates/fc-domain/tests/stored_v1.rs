//! The events the walking skeleton stored still decode and replay, and the
//! current wire shape of a job with and without a task.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{Outcome, fold, replay};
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

/// The state the log rebuilds. Version 1 of the rules decided it, so all of
/// its `inputs` are recomputed while `RULES_VERSION` is 1.
///
/// The first raise of `RULES_VERSION` changes this function and nothing else
/// in this file: the log is then one folded `Part` of version 1, with the
/// outcome `NotChecked` and 0 inputs recomputed. Every assertion on the
/// state stays, since it then is what still tests the upcasters and the fold.
fn replayed_in_full(log: &[Event], inputs: u64) -> State {
    let replayed = replay(log);
    assert_eq!(
        (replayed.outcome, replayed.recomputed, replayed.folded),
        (Outcome::Passed, inputs, vec![])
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
fn the_log_the_skeleton_stored_decodes_and_replays() {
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
    let state = replayed_in_full(&log, 89);

    assert_eq!(fold(&log), state);
    assert_eq!(state.last_seq, 130);
    let job = &state.jobs[&JobId(13)];
    assert_eq!(
        job.owner,
        Owner::Task {
            kind: TaskKind::Worker,
            task_id: TaskId(1)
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
fn a_refusal_of_a_kind_that_exists_now_replays_with_the_text_it_was_stored_with() {
    let log = events(REFUSED_REVIEW_LOG);

    let state = replayed_in_full(&log, 19);

    assert_eq!(fold(&log), state);
    assert_eq!(
        refusals(&log),
        ["unknown variant `review`, expected `worker`"]
    );
}

#[test]
fn a_refusal_of_a_kind_that_never_existed_replays_with_the_text_it_was_stored_with() {
    let log = events(REFUSED_FIXER_LOG);

    let state = replayed_in_full(&log, 19);

    assert_eq!(fold(&log), state);
    assert_eq!(
        refusals(&log),
        ["unknown variant `fixer`, expected `worker`"]
    );
}

#[test]
fn the_scenes_the_skeleton_stored_replay() {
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

    let state = replayed_in_full(&log, 349);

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
