//! Flow 6 §8, F6-J31 and F6-J38: the directories of a job without a task are
//! asked for when it finishes, once per host that may hold one, and again
//! only from a daemon that started anew after it kept something.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};

/// The first job of a `ready` core.
const JOB: u64 = 13;
const OF_JOB: CleanupOf = CleanupOf::Job(JobId(JOB));

/// A review job requested on a core with the one host `h1`.
fn requested() -> Sim {
    let mut config = config(None);
    let choices = config.tiers.values().next().cloned().unwrap();
    config.tiers.insert(Tier::Complex, choices);
    let mut sim = Sim::ready_with(config);
    sim.input(EventBody::JobRequested(JobRequested {
        job: Taskless {
            work: TasklessWork::Review {
                subject: ReviewSubject {
                    repo: REPO.into(),
                    pr: 7,
                    head_sha: HEAD.into(),
                },
            },
            priority: None,
        },
    }));
    sim
}

fn passed(attempt: u32) -> EventBody {
    let verdict = json!({
        "schema": "review/1", "kind": "review",
        "payload": {"verdict": "pass", "summary": "nothing to change"},
        "brief_final": brief_final(),
    });
    let mut body = result(at(JOB, attempt), verdict, None);
    if let EventBody::ResultReceived(result) = &mut body
        && attempt > 1
    {
        result.host_id = "h2".into();
    }
    body
}

/// A review that passed at its first attempt, on `h1`.
fn finished() -> (Sim, Vec<EventBody>) {
    let mut sim = requested();
    sim.start(at(JOB, 1));
    let decisions = sim.input(passed(1));
    (sim, decisions)
}

fn asked(host: &str) -> EventBody {
    EventBody::CleanupRequested(CleanupRequested {
        of: OF_JOB,
        host_id: host.into(),
        paths: vec![],
    })
}

fn owed(host: &str) -> Intent {
    Intent::Cleanup {
        of: OF_JOB,
        host_id: host.into(),
        paths: vec![],
    }
}

fn answer(of: CleanupOf, host: &str, kept: &[&str]) -> EventBody {
    EventBody::CleanupDone(CleanupDone {
        of,
        host_id: host.into(),
        removed: vec![],
        kept: kept
            .iter()
            .map(|path| KeptPath {
                path: (*path).into(),
                reason: "live process".into(),
            })
            .collect(),
    })
}

fn boot_of_daemon(host: &str, boot: &str) -> EventBody {
    let mut registration = registration(host, 16, &[]);
    registration.boot_id = boot.into();
    EventBody::HostRegistered(registration)
}

fn requests(decisions: &[EventBody]) -> Vec<EventBody> {
    decisions
        .iter()
        .filter(|d| matches!(d, EventBody::CleanupRequested(_)))
        .cloned()
        .collect()
}

fn cleanups_owed(sim: &Sim) -> Vec<Intent> {
    let mut owed = sim.state.outbox();
    owed.retain(|intent| matches!(intent, Intent::Cleanup { .. }));
    owed
}

fn kept_alert() -> Alert {
    Alert {
        kind: AlertKind::CleanupKept,
        subject: Subject::Job { job_id: JobId(JOB) },
        detail: "h1: /work/J-13/a1".into(),
    }
}

#[test]
fn a_finished_review_asks_each_host_that_held_an_attempt_once() {
    let mut sim = requested();
    sim.start(at(JOB, 1));
    sim.input(enrol_host("h2"));
    sim.advance(Span::mins(10)).tick();
    let relaunched = sim.input(register("h2", 16, &[]));
    assert!(relaunched.contains(&attempt_created(at(JOB, 2), "h2", AttemptReason::Infra)));
    assert_eq!(requests(&relaunched), vec![]);
    sim.input(minted(at(JOB, 2)));
    sim.input(accept("h2", at(JOB, 2)));
    sim.input(started("h2", at(JOB, 2)));

    let on_pass = sim.input(passed(2));

    assert_eq!(requests(&on_pass), vec![asked("h1"), asked("h2")]);
    assert_eq!(cleanups_owed(&sim), vec![owed("h1"), owed("h2")]);
    // The answer of one host leaves the other's cleanup owed, also over a
    // restart of the core.
    let on_answer = sim.input(answer(OF_JOB, "h2", &[]));
    let on_boot = sim.boot(sim.state.config.clone());
    assert_eq!((on_answer, on_boot), (vec![], vec![]));
    assert_eq!(cleanups_owed(&sim), vec![owed("h1")]);
    // The host that was away is back, and answers.
    let back = sim.input(boot_of_daemon("h1", "h1-boot-2"));
    let on_answer = sim.input(answer(OF_JOB, "h1", &[]));
    assert_eq!((requests(&back), on_answer), (vec![], vec![]));
    assert_eq!(cleanups_owed(&sim), vec![]);
    sim.assert_replays();
}

/// The first attempt was on `h1`, which was lost. The job passed on `h2`.
/// Then `h1` came back and still runs its attempt.
fn stray_of_a_finished_job() -> Sim {
    let mut sim = requested();
    sim.start(at(JOB, 1));
    sim.input(enrol_host("h2"));
    sim.advance(Span::mins(10)).tick();
    sim.input(register("h2", 16, &[]));
    sim.input(minted(at(JOB, 2)));
    sim.input(accept("h2", at(JOB, 2)));
    sim.input(started("h2", at(JOB, 2)));
    sim.input(passed(2));
    sim.input(register("h1", 16, &[]));

    sim.input(accept("h1", at(JOB, 1)));
    sim
}

/// A lost host comes back with its run of a job that has finished elsewhere.
/// It owes the end of that run and the cleanup, in this order.
#[test]
fn the_kill_of_a_stray_goes_out_before_the_cleanup_of_its_job() {
    let of_h1 = |sim: &Sim| {
        let mut owed = sim.state.outbox();
        owed.retain(|intent| {
            if let Intent::Kill { host_id, .. } | Intent::Cleanup { host_id, .. } = intent {
                host_id.0 == "h1"
            } else {
                false
            }
        });
        owed
    };
    let kill = Intent::Kill {
        at: at(JOB, 1),
        host_id: "h1".into(),
        reason: KillReason::Superseded,
    };
    let mut sim = stray_of_a_finished_job();
    assert_eq!(of_h1(&sim), vec![kill.clone(), owed("h1")]);
    // Neither answer waits for the other.
    let mut other_way_round = stray_of_a_finished_job();
    let acked = EventBody::HostCmdAcked(HostCmdAcked {
        host_id: "h1".into(),
        cmd_seq: 1,
        kill_of: Some(at(JOB, 1)),
    });
    sim.input(acked);
    other_way_round.input(answer(OF_JOB, "h1", &[]));
    assert_eq!(of_h1(&sim), vec![owed("h1")]);
    assert_eq!(of_h1(&other_way_round), vec![kill]);
}

#[test]
fn an_attempt_that_was_rejected_leaves_nothing_to_ask_for() {
    let mut sim = requested();
    let reject = |attempt| {
        EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at: at(JOB, attempt),
            reason: RejectReason::WorktreeFailed,
            detail: "no such commit".into(),
        })
    };
    sim.input(enrol_host("h2"));
    sim.input(reject(1));
    // The reject counts: the job waits 5 min and its jitter of 13 s.
    sim.wait(Span::mins(5));
    let mut unavailable = registration("h1", 16, &[]);
    unavailable.runtimes = vec![runtime(false, 4)];
    sim.input(EventBody::HostRegistered(unavailable));
    sim.input(register("h2", 16, &[]));
    sim.advance(Span::secs(15)).tick();
    sim.input(minted(at(JOB, 2)));
    sim.input(accept("h2", at(JOB, 2)));
    sim.input(started("h2", at(JOB, 2)));

    let on_pass = sim.input(passed(2));

    assert_eq!(
        sim.attempt_state(at(JOB, 1)),
        state::AttemptState::Rejected {
            reason: RejectReason::WorktreeFailed
        }
    );
    assert_eq!(requests(&on_pass), vec![asked("h2")]);
}

/// The host has a directory of a placement that was cut off, and never told
/// a path. The job fails later, on its counted deaths.
#[test]
fn a_failed_job_asks_the_host_of_an_attempt_that_never_started() {
    let mut sim = requested();
    sim.input(minted(at(JOB, 1)));
    sim.input(register("h1", 16, &[at(JOB, 1)]));
    assert!(sim.state.attempt(at(JOB, 1)).unwrap().run.is_none());
    let mut on_death = vec![];
    for attempt in 2..=4 {
        assert_eq!(requests(&on_death), vec![]);
        sim.start(at(JOB, attempt));
        on_death = sim.input(death(at(JOB, attempt), Cause::InvalidResult));
    }

    assert_eq!(sim.state.jobs[&JobId(JOB)].state, JobState::Failed);
    assert_eq!(requests(&on_death), vec![asked("h1")]);
}

#[test]
fn a_kept_directory_raises_one_alert_and_a_new_daemon_is_asked_again() {
    let (mut sim, _) = finished();
    let kept = &["/work/J-13/a1"];

    let on_kept = sim.input(answer(OF_JOB, "h1", kept));
    let mut idle = sim.wait(Span::hours(1));
    // The same daemon connects again: it is not asked again.
    idle.extend(requests(&sim.input(register("h1", 16, &[]))));

    assert_eq!(on_kept, vec![EventBody::AlertRaised(kept_alert())]);
    assert_eq!(idle, vec![]);
    assert_eq!(cleanups_owed(&sim), vec![]);

    let on_boot = sim.input(boot_of_daemon("h1", "h1-boot-2"));

    // The alert stands until the answer.
    assert_eq!(on_boot[1..], [asked("h1")]);
    assert_eq!(sim.state.alerts, vec![kept_alert()]);
    assert_eq!(cleanups_owed(&sim), vec![owed("h1")]);
    let again = sim.input(answer(OF_JOB, "h1", kept));
    assert_eq!((again, sim.wait(Span::mins(30))), (vec![], vec![]));

    let on_boot = sim.input(boot_of_daemon("h1", "h1-boot-3"));
    let on_removed = sim.input(answer(OF_JOB, "h1", &[]));

    assert_eq!(requests(&on_boot), vec![asked("h1")]);
    assert_eq!(on_removed, vec![EventBody::AlertCleared(kept_alert())]);
    let last_boot = sim.input(boot_of_daemon("h1", "h1-boot-4"));
    assert_eq!(requests(&last_boot), vec![]);
    sim.assert_replays();
}

/// Two streams each carried the cleanup, so the daemon answers twice.
#[test]
fn a_second_answer_to_one_request_counts_as_the_last() {
    let (mut sim, _) = finished();

    sim.input(answer(OF_JOB, "h1", &["/work/J-13/a1"]));
    let second = sim.input(answer(OF_JOB, "h1", &[]));

    assert_eq!(second, vec![EventBody::AlertCleared(kept_alert())]);
    assert_eq!(cleanups_owed(&sim), vec![]);
}

#[test]
fn an_answer_nobody_asked_for_changes_nothing() {
    let (mut sim, worker) = Sim::running();
    let paths = &["/work/T-1/a1"];

    for of in [
        CleanupOf::Task(TaskId(1)),
        CleanupOf::Task(TaskId(9)),
        CleanupOf::Job(worker.job_id),
        CleanupOf::Job(JobId(9)),
    ] {
        assert_eq!(sim.input(answer(of, "h1", paths)), vec![]);
    }

    assert_eq!(cleanups_owed(&sim), vec![]);
    assert_eq!(sim.state.cleanups().count(), 0);
}

fn decoded(event_type: &str, version: u32, payload: Value) -> Result<EventBody, String> {
    EventBody::from_envelope(Envelope {
        event_type: event_type.into(),
        version,
        payload,
    })
    .map_err(|e| e.to_string())
}

#[test]
fn a_v1_cleanup_is_a_tasks_and_keeps_its_payload() {
    let requested = json!({"task_id": "T-1", "host_id": "h1", "paths": ["/work/T-1/a1"]});
    let done = json!({"task_id": "T-1", "host_id": "h1", "removed": ["/work/T-1/a1"],
        "kept": [{"path": "/work/T-1/a2", "reason": "dirty tree"}]});

    let of_task = CleanupOf::Task(TaskId(1));
    let request = decoded("cleanup.requested", 1, requested.clone()).unwrap();
    let answer = decoded("cleanup.done", 1, done.clone()).unwrap();

    assert_eq!(
        request,
        EventBody::CleanupRequested(CleanupRequested {
            of: of_task,
            host_id: "h1".into(),
            paths: vec!["/work/T-1/a1".into()],
        })
    );
    assert_eq!(
        answer,
        EventBody::CleanupDone(CleanupDone {
            of: of_task,
            host_id: "h1".into(),
            removed: vec!["/work/T-1/a1".into()],
            kept: vec![KeptPath {
                path: "/work/T-1/a2".into(),
                reason: "dirty tree".into(),
            }],
        })
    );
    assert_eq!(
        [request.to_envelope(), answer.to_envelope()].map(|e| (e.version, e.payload.to_string())),
        [(2, requested.to_string()), (2, done.to_string())]
    );
}

#[test]
fn a_cleanup_is_stored_with_a_task_or_a_job_and_never_both() {
    let stored = asked("h1").to_envelope();
    assert_eq!(
        (stored.version, stored.payload),
        (2, json!({"job_id": "J-13", "host_id": "h1", "paths": []}))
    );
    let refused = Err(
        "cleanup.requested payload does not decode: a cleanup has a task_id or a job_id, and \
         not both"
            .to_owned(),
    );
    let both = json!({"task_id": "T-1", "job_id": "J-13", "host_id": "h1", "paths": []});
    let neither = json!({"host_id": "h1", "paths": []});
    assert_eq!(decoded("cleanup.requested", 2, both), refused);
    assert_eq!(decoded("cleanup.requested", 2, neither), refused);
}

/// The wire has one field for the two.
#[test]
fn the_owner_of_a_cleanup_is_written_as_its_id_and_read_back() {
    for (of, id) in [(CleanupOf::Task(TaskId(1)), "T-1"), (OF_JOB, "J-13")] {
        assert_eq!((of.to_string().as_str(), id.parse()), (id, Ok(of)));
    }
}
