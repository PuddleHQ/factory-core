//! Flow 5 §1.1 and flow 4 §2–3: a job without a task waits in the launch
//! queue itself, for its first attempt and for every later one.

mod common;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::result::{Finding, PreviousFinding, ReviewResult, parse_review_result};
use fc_domain::*;
use serde_json::{Value, json};

/// The first job of a `ready` core: its `job.created` is event 13.
const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
/// 5 min, plus 13 s of jitter from the job id.
const BACKOFF_1: Span = Span(5 * 60_000 + 13_000);

fn tiers() -> CoreConfig {
    let choice = |model: &str| RuntimeChoice {
        runtime: "claude-cli".into(),
        model: model.into(),
        pool: None,
    };
    CoreConfig {
        tiers: [
            (Tier::Standard, vec![choice("sonnet")]),
            (Tier::Complex, vec![choice("opus")]),
        ]
        .into(),
    }
}

fn ready() -> Sim {
    Sim::ready_with(tiers())
}

fn review(priority: Option<Priority>) -> Taskless {
    Taskless {
        work: TasklessWork::Review {
            subject: ReviewSubject {
                repo: REPO.into(),
                pr: 7,
                head_sha: HEAD.into(),
            },
        },
        priority,
    }
}

fn requested(priority: Option<Priority>) -> EventBody {
    EventBody::JobRequested(JobRequested {
        job: review(priority),
    })
}

fn created(job: u64, priority: Option<Priority>) -> EventBody {
    EventBody::JobCreated(JobCreated {
        job_id: JobId(job),
        work: Work::Taskless(review(priority)),
        tier: Tier::Complex,
        limits: Limits {
            turn_budget: 75,
            turn_ceiling: 150,
            token_budget: 400_000,
            token_ceiling: 600_000,
            result_resume_max_tokens: 100_000,
        },
        schema: "review/1".into(),
    })
}

/// The dispatch transaction of a job without a task: no row changes state.
fn dispatched(at: AttemptRef, reason: AttemptReason) -> Vec<EventBody> {
    vec![
        EventBody::AttemptCreated(AttemptCreated {
            at,
            host_id: "h1".into(),
            runtime: "claude-cli".into(),
            model: "opus".into(),
            reason,
        }),
        EventBody::ReservationCharged(ReservationCharged {
            at,
            task_id: None,
            host_id: "h1".into(),
            class: TaskClass {
                kind: JobKind::Review,
                area: String::new(),
                tags: Tags::new(),
            },
            size: WORKER_SIZE,
        }),
        assign_pending(at, "h1"),
        EventBody::TokenMintOrdered(TokenMintOrdered {
            at,
            repo: REPO.into(),
            permissions: vec!["contents:read".into()],
        }),
    ]
}

/// Drives an assigned attempt of a review job to `running`.
fn start(sim: &mut Sim, at: AttemptRef) {
    sim.input(EventBody::TokenMinted(TokenMinted {
        at,
        repo: REPO.into(),
        permissions: vec!["contents:read".into()],
        expires_at: None,
        fingerprint: format!("fp-{at}"),
    }));
    sim.input(accept("h1", at));
    sim.input(started("h1", at));
}

/// A review job requested on a `ready` core, running as J-13 attempt 1.
fn running() -> Sim {
    let mut sim = ready();
    sim.input(requested(None));
    start(&mut sim, J);
    sim
}

fn job_subject() -> Subject {
    Subject::Job { job_id: JobId(13) }
}

fn review_payload(payload: &Value) -> Value {
    json!({
        "schema": "review/1",
        "kind": "review",
        "payload": payload,
        "brief_final": brief_final()
    })
}

fn pass() -> Value {
    review_payload(&json!({"verdict": "pass", "summary": "nothing to change"}))
}

fn applied(at: AttemptRef, verdict: ReviewVerdict) -> EventBody {
    EventBody::ResultApplied(ResultApplied {
        at,
        outcome: Applied::Review { verdict },
    })
}

/// The request to remove the directories of `job` on `h1` (F6-J31).
fn cleanup_of(job: u64) -> EventBody {
    EventBody::CleanupRequested(CleanupRequested {
        of: CleanupOf::Job(JobId(job)),
        host_id: "h1".into(),
        paths: vec![],
    })
}

fn died(at: AttemptRef, cause: Cause, by: AttestedBy, next: Option<Timestamp>) -> EventBody {
    EventBody::DeathClassified(DeathClassified {
        at,
        cause,
        attested_by: by,
        counted: cause.counts(),
        next_attempt_at: next,
    })
}

fn one_slot(sim: &mut Sim) {
    let mut one = registration("h1", 16, &[]);
    one.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(one));
}

fn queue(sim: &Sim) -> Vec<Waiter> {
    Board::of(&sim.state)
        .queue()
        .iter()
        .map(Candidate::waiter)
        .collect()
}

#[test]
fn a_requested_job_is_created_placed_and_reserved_without_a_row() {
    let mut sim = ready();

    let decisions = sim.input(requested(None));

    let mut expected = vec![created(13, None)];
    expected.extend(dispatched(J, AttemptReason::First));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.tasks.len(), 0);
    assert_eq!(sim.state.job_requests, vec![]);
    assert_eq!(sim.state.reserved_on(&"h1".into()), WORKER_SIZE);
    assert_eq!(queue(&sim), vec![]);
}

#[test]
fn two_equal_requests_make_two_jobs() {
    let mut sim = ready();

    let first = sim.input(requested(None));
    let second = sim.input(requested(None));

    assert_eq!(first[0], created(13, None));
    assert_eq!(second[0], created(20, None));
    assert_eq!(sim.state.job_requests, vec![]);
}

#[test]
fn the_queue_orders_jobs_and_rows_by_priority_then_creation() {
    let mut sim = ready();
    one_slot(&mut sim);
    let first = sim.start_task(1);
    sim.input(add_task(2, Priority::P2));

    // A job with no priority of its own sorts as P1.
    assert_eq!(
        sim.input(requested(None)),
        vec![created(34, None), job_held(34, no_slot(&[]))]
    );
    assert_eq!(
        sim.input(requested(Some(Priority::P2))),
        vec![created(38, Some(Priority::P2)), job_held(38, no_slot(&[])),]
    );
    sim.input(add_task(3, Priority::P0));

    let task = |n| Waiter::Task { task_id: TaskId(n) };
    let job = |n| Waiter::Job { job_id: JobId(n) };
    assert_eq!(queue(&sim), vec![task(3), job(34), task(2), job(38)]);

    // The slot frees up. The P0 row takes it, then the P1 job.
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(first, finish.clone(), None));
    assert_eq!(queue(&sim), vec![job(34), task(2), job(38)]);
    let third = sim.current(3);
    sim.start(third);
    let freed = sim.input(result(third, finish, None));

    let at = at(34, 1);
    assert_eq!(freed[6..], dispatched(at, AttemptReason::First));
    assert_eq!(queue(&sim), vec![task(2), job(38)]);
    assert_eq!(sim.task_state(2), queued(None));
}

#[test]
fn a_pass_ends_the_job_and_touches_no_task() {
    let mut sim = ready();
    let row = sim.start_task(1);
    assert_eq!(sim.input(requested(None))[0], created(27, None));
    let at = at(27, 1);
    start(&mut sim, at);
    let tasks = sim.state.tasks.clone();

    let decisions = sim.input(result(at, pass(), None));

    assert_eq!(
        decisions,
        vec![
            applied(at, ReviewVerdict::Pass),
            EventBody::JudgmentRecorded(JudgmentRecorded {
                judgment_id: JudgmentId(1),
                job_id: JobId(27),
                judged: Judged::Review {
                    subject: ReviewSubject {
                        repo: REPO.into(),
                        pr: 7,
                        head_sha: HEAD.into(),
                    },
                    verdict: ReviewVerdict::Pass,
                    evidence: vec![],
                },
                reason: "nothing to change".into(),
            }),
            released(at, ReleaseCause::Ended),
            job_finished(27, JobOutcome::Succeeded),
            cleanup_of(27),
            revoke_ordered(at),
        ]
    );
    assert_eq!(sim.state.tasks, tasks);
    assert_eq!(sim.attempt_state(at), state::AttemptState::Ended);
    assert_eq!(sim.attempt_state(row), state::AttemptState::Running);
    assert_eq!(sim.state.reserved_on(&"h1".into()), WORKER_SIZE);
}

#[test]
fn a_block_is_applied_with_its_verdict() {
    let mut sim = running();
    let block = review_payload(&json!({
        "verdict": "block",
        "findings": [{
            "file": "src/lib.rs", "line": 7, "what": "unchecked index",
            "why": "panics on an empty list", "way_out": "use get", "blocking": true
        }],
        "summary": "one panic"
    }));

    let decisions = sim.input(result(J, block, None));

    assert_eq!(decisions[0], applied(J, ReviewVerdict::Block));
    assert_eq!(decisions[3], job_finished(13, JobOutcome::Succeeded));
}

#[test]
fn a_result_of_another_kind_is_refused_and_the_death_counts() {
    let mut sim = running();
    let worker = worker_payload(&json!({"outcome": "finish"}));

    let decisions = sim.input(result(J, worker, None));

    let mut expected = vec![
        EventBody::ResultRefused(ResultRefused {
            at: J,
            refusal: ResultRefusal::Schema,
            reason: "kind \"worker\", expected \"review\"".into(),
        }),
        died(J, Cause::InvalidResult, AttestedBy::Core, None),
        released(J, ReleaseCause::Dead),
        revoke_ordered(J),
    ];
    expected.extend(dispatched(at(13, 2), AttemptReason::Relaunch));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 1);
}

#[test]
fn a_review_result_is_refused_by_a_worker_job() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(at, pass(), None));

    assert_eq!(
        decisions[0],
        EventBody::ResultRefused(ResultRefused {
            at,
            refusal: ResultRefusal::Schema,
            // The text the skeleton stored for this payload (tests/stored_v1.rs).
            reason: "unknown variant `review`, expected `worker`".into(),
        })
    );
}

#[test]
fn a_review_result_is_parsed_into_its_verdict_and_findings() {
    let payload = review_payload(&json!({
        "verdict": "notes",
        "findings": [{
            "file": "README.md", "what": "stale command",
            "why": "the flag was renamed", "way_out": "write --all", "blocking": false
        }],
        "previous": [{"finding": "unchecked index", "fixed": true, "why": "uses get now"}],
        "summary": "one note"
    }));

    let parsed = parse_review_result(&payload).unwrap();

    assert_eq!(
        parsed,
        ReviewResult {
            verdict: ReviewVerdict::Notes,
            findings: vec![Finding {
                file: "README.md".into(),
                line: None,
                what: "stale command".into(),
                why: "the flag was renamed".into(),
                way_out: "write --all".into(),
                blocking: false,
            }],
            previous: vec![PreviousFinding {
                finding: "unchecked index".into(),
                fixed: true,
                why: "uses get now".into(),
            }],
            summary: "one note".into(),
            brief_final: serde_json::from_value(brief_final()).unwrap(),
        }
    );
}

#[test]
fn a_verdict_that_disagrees_with_its_findings_is_refused() {
    let finding = |blocking: bool| json!({"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": blocking});
    let verdict = |verdict: &str, findings: Value| {
        parse_review_result(&review_payload(
            &json!({"verdict": verdict, "findings": findings, "summary": "s"}),
        ))
        .map(|result| result.verdict)
    };

    assert_eq!(
        verdict("block", json!([finding(false)])),
        Err("verdict block requires a blocking finding".into())
    );
    assert_eq!(
        verdict("block", json!([])),
        Err("verdict block requires a blocking finding".into())
    );
    assert_eq!(
        verdict("pass", json!([finding(true)])),
        Err("a blocking finding requires the verdict block".into())
    );
    assert_eq!(
        verdict("notes", json!([finding(false), finding(true)])),
        Err("a blocking finding requires the verdict block".into())
    );
    assert_eq!(
        verdict("block", json!([finding(false), finding(true)])),
        Ok(ReviewVerdict::Block)
    );
    assert_eq!(verdict("pass", json!([])), Ok(ReviewVerdict::Pass));
}

#[test]
fn a_review_result_of_another_schema_version_is_refused() {
    let mut payload = pass();
    payload["schema"] = json!("review/2");

    assert_eq!(
        parse_review_result(&payload).map(|r| r.verdict),
        Err("schema \"review/2\", expected \"review/1\"".into())
    );
}

#[test]
fn an_uncounted_death_backs_off_and_the_job_itself_is_relaunched() {
    let mut sim = running();

    let decisions = sim.input(death(J, Cause::Network));
    let during = sim.wait(Span::mins(5));
    let after = sim.wait(Span::secs(20));

    assert_eq!(
        decisions,
        vec![
            died(J, Cause::Network, AttestedBy::Daemon, Some(T0 + BACKOFF_1)),
            released(J, ReleaseCause::Dead),
            revoke_ordered(J),
            job_held(13, backoff(T0 + BACKOFF_1)),
        ]
    );
    assert_eq!(during, vec![]);
    assert_eq!(after, dispatched(at(13, 2), AttemptReason::Infra));
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_counted_death_backs_off_longer_each_time() {
    let mut sim = running();

    let first = sim.input(death(J, Cause::Unknown));
    sim.wait(Span::mins(6));
    let second = at(13, 2);
    start(&mut sim, second);
    let died_at = sim.clock;
    let again = sim.input(death(second, Cause::Unknown));

    assert_eq!(
        first[0],
        died(J, Cause::Unknown, AttestedBy::Daemon, Some(T0 + BACKOFF_1))
    );
    // The second step of the schedule: 15 min, plus the same jitter.
    assert_eq!(
        again[0],
        died(
            second,
            Cause::Unknown,
            AttestedBy::Daemon,
            Some(died_at + Span::mins(15) + Span::secs(13))
        )
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 2);
}

#[test]
fn the_third_counted_death_fails_the_job_and_raises_an_alert() {
    let mut sim = running();

    sim.input(death(J, Cause::InvalidResult));
    let second = at(13, 2);
    start(&mut sim, second);
    sim.input(death(second, Cause::InvalidResult));
    let third = at(13, 3);
    start(&mut sim, third);
    let decisions = sim.input(death(third, Cause::InvalidResult));
    let later = sim.wait(Span::hours(1));

    assert_eq!(
        decisions,
        vec![
            died(third, Cause::InvalidResult, AttestedBy::Daemon, None),
            released(third, ReleaseCause::Dead),
            job_finished(13, JobOutcome::Failed),
            alert(
                AlertKind::SubjectJobFailed,
                job_subject(),
                "3 counted deaths"
            ),
            cleanup_of(13),
            revoke_ordered(third),
        ]
    );
    // The failed job has left the queue.
    assert_eq!(later, vec![]);
    assert_eq!(queue(&sim), vec![]);
    assert_eq!(sim.state.jobs[&JobId(13)].state, JobState::Failed);
}

#[test]
fn a_usage_death_waits_for_the_reset_of_the_limit() {
    let mut sim = running();
    let reset = T0 + Span::hours(2);

    sim.input(limit_error(J, reset));
    let decisions = sim.input(death(J, Cause::Usage));

    assert_eq!(
        decisions[0],
        died(J, Cause::Usage, AttestedBy::Runtime, Some(reset))
    );
    assert_eq!(sim.wait(Span::secs(7_199)), vec![]);
    assert_eq!(
        sim.wait(Span::secs(1)),
        dispatched(at(13, 2), AttemptReason::Infra)
    );
}

#[test]
fn a_core_restart_kills_the_attempt_and_relaunches_the_job_uncounted() {
    let mut sim = running();

    let decisions = sim.input(register("h1", 16, &[J]));

    let mut expected = vec![
        EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at: J,
                action: DispositionAction::Kill,
            }],
        }),
        died(J, Cause::CoreRestart, AttestedBy::Core, None),
        released(J, ReleaseCause::Dead),
        revoke_ordered(J),
    ];
    expected.extend(dispatched(at(13, 2), AttemptReason::CoreRestart));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn the_fifth_infrastructure_requeue_in_a_row_raises_an_alert() {
    let mut sim = running();

    let mut last = Vec::new();
    for attempt in 1..=5 {
        let at = at(13, attempt);
        if attempt > 1 {
            start(&mut sim, at);
        }
        last = sim.input(register("h1", 16, &[at]));
    }

    assert_eq!(
        last[1..4],
        [
            died(at(13, 5), Cause::CoreRestart, AttestedBy::Core, None),
            released(at(13, 5), ReleaseCause::Dead),
            alert(
                AlertKind::InfraRequeues,
                job_subject(),
                "5 infrastructure requeues in a row"
            ),
        ]
    );
    let alerts = |sim: &Sim| sim.state.alerts.len();
    assert_eq!(alerts(&sim), 1);
    // A sixth requeue in the same streak raises nothing more.
    start(&mut sim, at(13, 6));
    sim.input(register("h1", 16, &[at(13, 6)]));
    assert_eq!(alerts(&sim), 1);
}

#[test]
fn a_reject_releases_the_reservation_and_the_job_is_placed_again_on_the_next_tick() {
    let mut sim = ready();
    sim.input(requested(None));

    let on_reject = sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: J,
        reason: RejectReason::DiskFull,
        detail: "no space".into(),
    }));
    let same_tick = sim.tick();
    let due = sim.state.next_due();
    let next_tick = sim.advance(Span::secs(15)).tick();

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
            job_held(13, backoff(T0 + Span::secs(15))),
        ]
    );
    assert_eq!(same_tick, vec![]);
    assert_eq!(due, Some(T0 + Span::secs(15)));
    assert_eq!(next_tick, dispatched(at(13, 2), AttemptReason::Rejected));
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_job_no_host_could_hold_raises_an_alert_and_waits() {
    let mut sim = Sim::new();
    sim.boot(tiers());
    sim.input(enrol_repo());
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 2, &[]));

    let decisions = sim.input(requested(None));

    let no_room = Binding::Reservation {
        size: WORKER_SIZE,
        tags: Tags::new(),
    };
    assert_eq!(
        decisions,
        vec![
            created(11, None),
            job_held(11, no_room.clone()),
            fill_stopped(IdleReason::Limit, no_room, 0),
            alert(
                AlertKind::Unfittable,
                Subject::Job { job_id: JobId(11) },
                "no registered host has the tags and the capacity"
            ),
        ]
    );
    assert_eq!(queue(&sim), vec![Waiter::Job { job_id: JobId(11) }]);
}

#[test]
fn a_hard_stop_holds_a_requested_job_in_the_queue() {
    let mut sim = ready();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));

    let decisions = sim.input(requested(None));

    let stop = Binding::Stop {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
    };
    assert_eq!(
        decisions,
        vec![
            created(15, None),
            job_held(15, stop.clone()),
            fill_stopped(IdleReason::Stop, stop, 0),
        ]
    );
    assert_eq!(queue(&sim), vec![Waiter::Job { job_id: JobId(15) }]);
}

#[test]
fn a_token_request_of_a_review_attempt_is_minted_read_only() {
    let mut sim = running();

    let decisions = sim.input(EventBody::TokenRequested(TokenRequested {
        host_id: "h1".into(),
        at: J,
    }));

    assert_eq!(
        decisions,
        vec![EventBody::TokenMintOrdered(TokenMintOrdered {
            at: J,
            repo: REPO.into(),
            permissions: vec!["contents:read".into()],
        })]
    );
}

#[test]
fn the_outbox_owes_a_read_only_token_and_then_the_assign() {
    let mut sim = ready();
    sim.input(requested(None));

    assert_eq!(
        sim.state.outbox(),
        vec![Intent::MintToken {
            at: J,
            repo: REPO.into(),
            permissions: vec!["contents:read".into()],
        }]
    );
}

#[test]
fn a_run_of_a_job_without_a_task_replays() {
    let mut sim = running();
    sim.input(death(J, Cause::Unknown));
    sim.wait(Span::mins(6));
    start(&mut sim, at(13, 2));
    sim.input(result(at(13, 2), pass(), None));

    sim.assert_replays();
    let json = serde_json::to_string(&sim.log).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Event>>(&json).unwrap(), sim.log);
    let projection = serde_json::to_value(&sim.state).unwrap();
    assert_eq!(
        serde_json::from_value::<State>(projection).unwrap(),
        sim.state
    );
}

/// The backoff and the hint of J-13, which waits in the queue itself.
fn wait_of(sim: &Sim) -> state::Wait {
    let own = |job: &state::Job| match &job.owner {
        state::Owner::Own { wait, .. } => Some((**wait).clone()),
        state::Owner::Task { .. } => None,
    };
    sim.state
        .jobs
        .get(&JobId(13))
        .and_then(own)
        .unwrap_or_default()
}

fn invalid(errors: &[&str]) -> brief::LastFailure {
    brief::LastFailure {
        kind: "invalid-result".into(),
        schema_errors: errors.iter().map(|e| (*e).to_owned()).collect(),
    }
}

#[test]
fn a_refused_result_is_the_hint_of_the_jobs_next_attempt() {
    let mut sim = running();
    let before = wait_of(&sim).last_failure;

    sim.input(result(
        J,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(before, None);
    assert_eq!(
        wait_of(&sim).last_failure,
        Some(invalid(&["kind \"worker\", expected \"review\""]))
    );
}

#[test]
fn the_schema_errors_of_an_invalid_result_death_are_the_hint_of_the_next_attempt() {
    let mut sim = running();
    let EventBody::DeathReported(mut report) = death(J, Cause::InvalidResult) else {
        panic!("death() makes a death.reported");
    };
    report.schema_errors = vec!["no StructuredOutput call".into()];

    sim.input(EventBody::DeathReported(report));

    assert_eq!(
        wait_of(&sim).last_failure,
        Some(invalid(&["no StructuredOutput call"]))
    );
}

#[test]
fn a_death_of_another_cause_leaves_the_hint_as_it_was() {
    let mut sim = running();

    sim.input(death(J, Cause::Network));

    assert_eq!(wait_of(&sim).last_failure, None);
}

#[test]
fn a_death_that_is_no_infrastructure_fault_ends_the_streak_of_requeues() {
    let mut sim = running();
    for attempt in 1..=4 {
        let at = at(13, attempt);
        if attempt > 1 {
            start(&mut sim, at);
        }
        sim.input(register("h1", 16, &[at]));
    }
    let after_four = wait_of(&sim).infra_streak;

    // The fifth attempt dies of its own result, the sixth of a restart.
    start(&mut sim, at(13, 5));
    sim.input(result(
        at(13, 5),
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));
    let after_the_refusal = wait_of(&sim).infra_streak;
    start(&mut sim, at(13, 6));
    sim.input(register("h1", 16, &[at(13, 6)]));

    assert_eq!(after_four, 4);
    assert_eq!(after_the_refusal, 0);
    assert_eq!(wait_of(&sim).infra_streak, 1);
    assert_eq!(sim.state.alerts, vec![]);
}

#[test]
fn only_a_death_with_a_timed_backoff_moves_the_job_along_the_schedule() {
    let mut sim = running();

    // A refused result relaunches at once and takes no step.
    sim.input(result(
        J,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));
    let after_the_refusal = wait_of(&sim).backoff_step;
    let second = at(13, 2);
    start(&mut sim, second);
    let died_at = sim.clock;
    let decisions = sim.input(death(second, Cause::Network));

    assert_eq!(after_the_refusal, 0);
    assert_eq!(
        decisions[0],
        died(
            second,
            Cause::Network,
            AttestedBy::Daemon,
            Some(died_at + BACKOFF_1)
        )
    );
    assert_eq!(wait_of(&sim).backoff_step, 1);
}

#[test]
fn a_lost_host_kills_the_attempt_uncounted_and_the_job_waits_for_a_host() {
    let mut sim = running();

    sim.advance(Span::secs(30)).tick();
    let lost = sim.advance(Span::secs(570)).tick();
    let waiting = queue(&sim);
    let back = sim.input(register("h1", 16, &[]));

    assert_eq!(
        lost,
        vec![
            EventBody::HostLost(HostSilence {
                host_id: "h1".into(),
                silence_s: 600,
            }),
            died(J, Cause::HostLost, AttestedBy::Core, None),
            released(J, ReleaseCause::Dead),
            revoke_ordered(J),
            job_held(13, no_slot(&[])),
            fill_stopped(IdleReason::Limit, no_slot(&[]), 0),
        ]
    );
    assert_eq!(waiting, vec![Waiter::Job { job_id: JobId(13) }]);
    let mut relaunched = dispatched(at(13, 2), AttemptReason::Infra);
    relaunched.push(shortage(1));
    assert_eq!(back[1..], relaunched);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
    assert_eq!(wait_of(&sim).infra_streak, 1);
}
