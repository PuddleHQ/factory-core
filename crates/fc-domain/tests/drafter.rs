//! Flow 2 §4: the job that writes a draft of a decision. Nothing raises a
//! decision yet, so each test records one itself.

#![expect(
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::binding::*;
use fc_domain::brief::LastFailure;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::replay::{Outcome, replay};
use fc_domain::state::{AttemptState, Wait};
use fc_domain::*;
use serde_json::{Value, json};

/// The first job of a `ready` core whose first event is `decision.raised`.
const J: u64 = 13;

fn ready() -> Sim {
    Sim::ready_with(config_with_complex(None))
}

/// A core with the question D-1, whose drafter J-13 has an attempt.
fn asked() -> Sim {
    let mut sim = ready();
    sim.input(raised("D-1"));
    sim
}

/// As `asked`, and the attempt runs.
fn writing() -> Sim {
    let mut sim = asked();
    sim.start(at(J, 1));
    sim
}

fn needing(n: u64, decision: &str) -> TaskCreated {
    TaskCreated {
        needs: vec![decision.into()],
        ..without_area(n)
    }
}

/// The drafters in the state: the job, the decision, the draft and how it ended.
fn drafters(sim: &Sim) -> Vec<(u64, String, u32, JobState)> {
    let jobs = sim.state.jobs.values();
    jobs.filter_map(|job| {
        let state::Owner::Own { job: taskless, .. } = &job.owner else {
            return None;
        };
        let draft = taskless.work.draft()?;
        let id = draft.decision_id.to_string();
        Some((job.job_id.0, id, draft.draft_no, job.state))
    })
    .collect()
}

fn of(job: u64, id: &str, draft_no: u32, state: JobState) -> (u64, String, u32, JobState) {
    (job, id.to_owned(), draft_no, state)
}

fn drafter_result(at: AttemptRef, payload: &Value) -> EventBody {
    let payload = json!({
        "schema": "decision-drafter/1",
        "kind": "decision-drafter",
        "payload": payload,
        "brief_final": brief_final(),
    });
    result(at, payload, None)
}

fn failed_drafts(sim: &Sim) -> Vec<&str> {
    let alerts = sim.state.alerts.iter();
    alerts
        .filter(|alert| {
            let decision_id = "D-1".into();
            alert.kind == AlertKind::DecisionDraftFailed
                && alert.subject == Subject::Decision { decision_id }
        })
        .map(|alert| alert.detail.as_str())
        .collect()
}

fn created(sim: &Sim) -> usize {
    let events = sim.log.iter();
    events
        .filter(|event| event.body.type_name() == "job.created")
        .count()
}

/// Lets the runs of the drafter `job` end without a result until it fails.
fn fail(sim: &mut Sim, job: u64) {
    for no in 1..=3 {
        sim.start(at(job, no));
        sim.input(death(at(job, no), Cause::InvalidResult));
    }
    assert_eq!(sim.state.jobs[&JobId(job)].state, JobState::Failed);
}

/// The whole pass, as the log holds it.
#[test]
fn a_question_gets_one_drafter_that_starts_in_the_same_pass() {
    let mut sim = ready();

    let decisions = sim.input(raised("D-1"));

    let drafter = at(J, 1);
    let EventBody::JobCreated(job) = &decisions[0] else {
        panic!("{:?}", names(&decisions));
    };
    assert_eq!(
        serde_json::to_value(job).ok(),
        Some(json!({
            "job_id": "J-13",
            "kind": "decision-drafter",
            "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": 1},
            "repo": "acme/widgets",
            "priority": "P2",
            "tier": "complex",
            "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
                "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
            "schema": "decision-drafter/1",
        }))
    );
    assert_eq!(
        decisions[1..],
        [
            attempt_created(drafter, "h1", AttemptReason::First),
            EventBody::ReservationCharged(ReservationCharged {
                at: drafter,
                task_id: None,
                host_id: "h1".into(),
                class: TaskClass {
                    kind: JobKind::DecisionDrafter,
                    area: String::new(),
                    tags: Tags::new(),
                },
                size: Size {
                    cores_milli: 4_000,
                    ram_mb: 8_192,
                    disk_mb: 20_480,
                },
            }),
            assign_pending(drafter, "h1"),
            EventBody::TokenMintOrdered(TokenMintOrdered {
                at: drafter,
                repo: REPO.into(),
                permissions: vec!["contents:read".into()],
            }),
        ]
    );
}

#[test]
fn a_stored_drafter_reads_back_as_it_was() {
    let sim = asked();

    let stored = serde_json::to_string(&sim.state).expect("a state is JSON");

    let read: State = serde_json::from_str(&stored).expect("the state reads back");
    assert_eq!(read, sim.state);
}

/// Neither time, nor a boot, nor the end of the job makes a second one.
#[test]
fn a_draft_never_gets_a_second_job() {
    let mut sim = writing();
    sim.wait(Span::mins(1));
    sim.boot(config_with_complex(None));
    sim.tick();
    assert_eq!(drafters(&sim), [of(J, "D-1", 1, JobState::Active)]);

    let mut ended = writing();
    ended.input(drafter_result(at(J, 1), &json!({"duplicate_of": "D-9"})));
    ended.wait(Span::hours(7));
    assert_eq!(drafters(&ended), [of(J, "D-1", 1, JobState::Succeeded)]);

    let mut failed = asked();
    fail(&mut failed, J);
    failed.wait(Span::hours(7));
    failed.boot(config_with_complex(None));
    assert_eq!(drafters(&failed), [of(J, "D-1", 1, JobState::Failed)]);
}

/// No rule raises a decision yet, so another version of the rules left it in this
/// log. The boot of this version orders the drafter. From there on a replay
/// decides all of it again, and makes the same jobs.
#[test]
fn a_replay_makes_the_same_drafters() {
    let mut sim = ready();
    let before = sim.log.len();
    sim.input(raised("D-1"));
    sim.log.truncate(before + 2);
    let EventBody::CoreBooted(booted) = &mut sim.log[0].body else {
        panic!("a log starts with a boot");
    };
    booted.rules_version = RULES_VERSION + 1;
    sim.state = State::default();
    for event in &sim.log {
        sim.state.apply(event);
    }

    let decisions = sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    let first = drafters(&sim)[0].0;
    fail(&mut sim, first);
    sim.input(EventBody::TaskCreated(needing(1, "D-1")));
    sim.input(redraft("D-1"));
    let second = drafters(&sim)[1].0;
    sim.start(at(second, 1));
    sim.input(drafter_result(at(second, 1), &json!({})));

    assert!(names(&decisions).contains(&"job.created"));
    assert_eq!(
        drafters(&sim),
        [
            of(first, "D-1", 1, JobState::Failed),
            of(second, "D-1", 2, JobState::Succeeded),
        ]
    );
    let replayed = replay(&sim.log);
    assert_eq!(replayed.outcome, Outcome::Passed);
    assert_eq!(replayed.state, sim.state);
}

#[test]
fn each_question_gets_its_own_drafter_and_a_closed_one_gets_none() {
    let mut sim = asked();
    sim.input(raised("D-2"));

    let two: Vec<_> = drafters(&sim)
        .into_iter()
        .map(|(_, id, no, _)| (id, no))
        .collect();
    assert_eq!(two, [("D-1".to_owned(), 1), ("D-2".to_owned(), 1)]);

    let mut stopped = ready();
    stopped.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
    stopped.input(raised("D-1"));
    stopped.input(withdrawn("D-1"));
    let jobs = created(&stopped);
    stopped.input(redraft("D-1"));
    assert_eq!(created(&stopped), jobs);
}

/// The job of the task in which the question came up is no drafter.
#[test]
fn a_question_gets_its_drafter_while_a_task_runs() {
    let mut sim = ready();
    sim.start_row(without_area(1));

    sim.input(raised("D-1"));

    let made: Vec<_> = drafters(&sim)
        .into_iter()
        .map(|(_, id, no, state)| (id, no, state))
        .collect();
    assert_eq!(made, [("D-1".to_owned(), 1, JobState::Active)]);
    assert_eq!(sim.state.jobs.len(), 2);
}

/// F2-J29: a redraft orders the next number, also while the older drafter
/// writes, and a draft that is in needs no drafter.
#[test]
fn a_new_draft_gets_a_job_of_its_own() {
    let mut sim = writing();

    sim.input(redraft("D-1"));

    let second = drafters(&sim)[1].0;
    let both = [
        of(J, "D-1", 1, JobState::Active),
        of(second, "D-1", 2, JobState::Active),
    ];
    assert_eq!(drafters(&sim), both);

    let easy = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &easy));
    sim.input(drafted("D-1", 2, &easy));
    assert_eq!(drafters(&sim), both);
}

/// F2-J19: the option in force, and each that any draft graded `fundamental`.
#[test]
fn a_new_draft_keeps_the_option_in_force_and_the_fundamental_ones() {
    let first = [option("A", "easy"), option("B", "fundamental")];
    let with_a_draft = || {
        let mut sim = asked();
        sim.input(drafted("D-1", 1, &first));
        sim
    };
    let keeps = |sim: &Sim| -> Vec<String> {
        let decision = &sim.state.decisions[&"D-1".into()];
        let kept = decision.options_to_keep().into_iter();
        kept.map(|id| id.0.clone()).collect()
    };

    let mut ruled = with_a_draft();
    assert_eq!(keeps(&ruled), ["B"]);
    ruled.input(defaulted("D-1", 1, "A"));
    assert_eq!(keeps(&ruled), ["A", "B"]);

    let mut sim = with_a_draft();
    sim.input(redraft("D-1"));
    let second = [option("C", "moderate"), option("D", "fundamental")];
    sim.input(drafted("D-1", 2, &second));
    assert_eq!(keeps(&sim), ["B", "D"]);
}

fn queue(sim: &Sim) -> Vec<Waiter> {
    let queue = Board::of(&sim.state).queue();
    queue.iter().map(Candidate::waiter).collect()
}

/// F2-J3: P1 while a row that has not ended needs the decision, else P2. The
/// row can come, move or end after the job was made.
#[test]
fn a_drafter_goes_before_p2_work_while_a_row_needs_its_decision() {
    let mut sim = ready();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(24),
        reason: "maintenance".into(),
    }));
    sim.input(EventBody::TaskCreated(without_area(1)));
    sim.input(raised("D-1"));
    let drafter = drafters(&sim)[0].0;
    let row = Waiter::Task { task_id: TaskId(1) };
    let job = Waiter::Job {
        job_id: JobId(drafter),
    };
    assert_eq!(queue(&sim), [row, job]);

    sim.input(EventBody::TaskCreated(needing(2, "D-1")));
    assert_eq!(queue(&sim), [job, row]);

    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "not needed".into(),
    }));
    assert_eq!(queue(&sim), [row, job]);

    // D-2 is the same question, and T-3 names it.
    sim.input(raised("D-2"));
    sim.input(superseded("D-2", "D-1"));
    sim.input(EventBody::TaskCreated(needing(3, "D-2")));
    assert_eq!(queue(&sim)[0], job);
}

#[test]
fn the_priority_of_the_job_as_it_was_made_is_in_the_log() {
    let mut sim = ready();
    sim.input(EventBody::TaskCreated(needing(1, "D-1")));

    let decisions = sim.input(raised("D-1"));

    let made = decisions.iter().find_map(|decision| {
        let EventBody::JobCreated(JobCreated {
            work: Work::Taskless(job),
            ..
        }) = decision
        else {
            return None;
        };
        Some(job.priority)
    });
    assert_eq!(made, Some(Some(Priority::P1)));
}

/// What holds the drafter of D-1 in a core that `prepare` changed.
fn binding(config: CoreConfig, prepare: impl FnOnce(&mut Sim)) -> Option<Binding> {
    let mut sim = Sim::ready_with(config);
    prepare(&mut sim);
    sim.input(raised("D-1"));
    let board = Board::of(&sim.state);
    let held = board.held().next();
    held.map(|held| held.binding)
}

fn stop(sim: &mut Sim, scope: StopScope) {
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
}

/// Flow 4 §4: it is no repair, and it has no area and no class of a row.
#[test]
fn a_stop_the_usage_and_the_pace_hold_a_drafter() {
    let plain = || config_with_complex(None);
    let of_rows = [
        StopScope::Area("ui".into()),
        StopScope::TaskClass(worker_class()),
        StopScope::Landing,
    ];
    let metered = || config_with_complex(Some(POOL));
    let used = |pct| move |sim: &mut Sim| drop(sim.input(sample(pct, 10, T0)));

    assert_eq!(binding(plain(), |_| ()), None);
    for scope in [StopScope::Hard, StopScope::HostTag("linux".into())] {
        assert_eq!(
            binding(plain(), |sim| stop(sim, scope.clone())),
            Some(Binding::Stop {
                scope,
                until: T0 + Span::hours(1)
            })
        );
    }
    for scope in of_rows {
        assert_eq!(binding(plain(), |sim| stop(sim, scope)), None);
    }
    assert_eq!(binding(metered(), used(10)), None);
    assert_eq!(
        binding(metered(), used(85)).map(|held| held.kind()),
        Some(BindingKind::Pace)
    );
    assert_eq!(
        binding(metered(), used(95)).map(|held| held.kind()),
        Some(BindingKind::Usage)
    );
}

/// F5-J111: an older daemon rejects the head of a branch.
#[test]
fn a_drafter_waits_for_a_daemon_that_places_a_branch_to_read() {
    let mut sim = ready();
    let mut older = registration("h1", 16, &[]);
    older.protocol.minor = 2;
    sim.input(EventBody::HostRegistered(older));

    let decisions = sim.input(raised("D-1"));

    assert!(!names(&decisions).contains(&"attempt.created"));
    let subject = Subject::Job { job_id: JobId(16) };
    let detail = "no registered host has the tags and the capacity, with a daemon of protocol \
                  minor 3 or later";
    assert!(decisions.contains(&alert(AlertKind::Unfittable, subject, detail)));

    let decisions = sim.input(register("h1", 16, &[]));

    assert!(names(&decisions).contains(&"attempt.created"));
}

/// F2-J41: until a draft is read and posted, a result ends its job and no more.
#[test]
fn the_result_of_a_drafter_ends_its_job_and_changes_no_decision() {
    let mut sim = asked();
    sim.input(EventBody::TaskCreated(needing(1, "D-1")));
    sim.start(at(J, 1));
    let before = sim.state.clone();
    let entry = json!({"entry": {"question": "?", "options": []}, "duplicate_of": "D-7"});

    let decisions = sim.input(drafter_result(at(J, 1), &entry));

    let EventBody::ResultApplied(applied) = &decisions[0] else {
        panic!("{:?}", names(&decisions));
    };
    assert_eq!(
        serde_json::to_value(applied).ok(),
        Some(json!({"job_id": "J-13", "attempt": 1, "kind": "decision-drafter"}))
    );
    assert_eq!(
        decisions[1..],
        [
            released(at(J, 1), ReleaseCause::Ended),
            job_finished(J, JobOutcome::Succeeded),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Job(JobId(J)),
                host_id: "h1".into(),
                paths: vec![],
            }),
            revoke_ordered(at(J, 1)),
        ]
    );
    assert_eq!(sim.state.decisions, before.decisions);
    assert_eq!(sim.state.tasks, before.tasks);
    assert_eq!(sim.state.alerts, before.alerts);
    assert_eq!(sim.attempt_state(at(J, 1)), AttemptState::Ended);
}

fn wait_of(sim: &Sim) -> Wait {
    let state::Owner::Own { wait, .. } = &sim.state.jobs[&JobId(J)].owner else {
        panic!("a drafter has no task");
    };
    (**wait).clone()
}

#[test]
fn a_result_that_is_not_one_of_a_drafter_is_refused_and_counts() {
    let of_kind = |kind: &str, schema: &str| json!({"schema": schema, "kind": kind, "payload": {}, "brief_final": brief_final()});
    let cases = [
        (
            of_kind("worker", "worker/1"),
            "kind \"worker\", expected \"decision-drafter\"",
        ),
        (
            of_kind("decision-drafter", "decision-drafter/2"),
            "schema \"decision-drafter/2\", expected \"decision-drafter/1\"",
        ),
        (
            json!({"schema": "decision-drafter/1", "kind": "decision-drafter"}),
            "missing field `payload`",
        ),
    ];
    for (payload, reason) in cases {
        let mut sim = writing();

        let decisions = sim.input(result(at(J, 1), payload, None));

        assert_eq!(
            decisions[..2],
            [
                EventBody::ResultRefused(ResultRefused {
                    at: at(J, 1),
                    refusal: ResultRefusal::Schema,
                    reason: reason.to_owned(),
                }),
                classified(at(J, 1), Cause::InvalidResult, AttestedBy::Core, true),
            ]
        );
        assert_eq!(
            wait_of(&sim).last_failure,
            Some(LastFailure {
                kind: "invalid-result".into(),
                schema_errors: vec![reason.to_owned()],
            })
        );
        assert!(names(&decisions).contains(&"attempt.created"));
    }
}

/// Flow 2 §4: the failure is told once, and the decision stays as it was.
#[test]
fn a_drafter_that_fails_at_its_cap_raises_one_alert_and_the_decision_stays_raised() {
    let mut sim = asked();
    let decision = sim.state.decisions.clone();
    for no in 1..=2 {
        sim.start(at(J, no));
        sim.input(death(at(J, no), Cause::InvalidResult));
    }
    assert_eq!(failed_drafts(&sim), Vec::<&str>::new());
    sim.start(at(J, 3));

    let decisions = sim.input(result(at(J, 3), json!({"kind": "worker"}), None));

    let detail = "draft 1 was not written, so D-1 has no new draft. `core decision \
                  redraft D-1` orders a new draft: that command is not built yet, and comes with \
                  unit D8. J-13 failed after 3 counted deaths, the last one: missing field `schema`";
    let subject = Subject::Decision {
        decision_id: "D-1".into(),
    };
    assert!(decisions.contains(&job_finished(J, JobOutcome::Failed)));
    let raised: Vec<_> = decisions
        .iter()
        .filter(|decision| decision.type_name() == "alert.raised")
        .collect();
    assert_eq!(
        raised,
        [&alert(AlertKind::DecisionDraftFailed, subject, detail)]
    );

    sim.wait(Span::hours(7));
    sim.boot(config_with_complex(None));
    assert_eq!(failed_drafts(&sim), [detail]);
    assert_eq!(sim.state.decisions, decision);
}

/// F2-J42: a new order takes the way out that the alert names, a draft that
/// came late does the work, and a closed decision waits for nothing.
#[test]
fn the_alert_ends_once_the_decision_waits_for_no_draft_that_failed() {
    let easy = [option("A", "easy"), option("B", "easy")];
    for ends in [
        redraft("D-1"),
        drafted("D-1", 1, &easy),
        withdrawn("D-1"),
        closed("D-1", ClosedAs::OriginalDropped),
    ] {
        let mut sim = asked();
        fail(&mut sim, J);
        assert_eq!(failed_drafts(&sim).len(), 1);

        let decisions = sim.input(ends);

        assert!(names(&decisions).contains(&"alert.cleared"));
        assert_eq!(failed_drafts(&sim), Vec::<&str>::new());
    }
}

#[test]
fn each_draft_that_fails_is_told() {
    let mut sim = asked();
    fail(&mut sim, J);
    sim.input(redraft("D-1"));
    let second = drafters(&sim)[1].0;

    fail(&mut sim, second);

    let told = failed_drafts(&sim);
    assert_eq!(told.len(), 1);
    assert!(told[0].starts_with("draft 2 was not written"), "{told:?}");
}

/// The older drafter still writes when the next draft is ordered, and nobody
/// waits for it any more.
#[test]
fn a_drafter_that_nobody_waits_for_fails_without_an_alert() {
    let mut sim = writing();
    sim.input(redraft("D-1"));
    let second = drafters(&sim)[1].0;
    fail(&mut sim, second);
    let told = failed_drafts(&sim).join("");

    sim.input(death(at(J, 1), Cause::InvalidResult));
    for no in 2..=3 {
        sim.start(at(J, no));
        sim.input(death(at(J, no), Cause::InvalidResult));
    }

    assert_eq!(sim.state.jobs[&JobId(J)].state, JobState::Failed);
    assert_eq!(failed_drafts(&sim), [told]);
    let others = sim.state.alerts.iter();
    let of_jobs = others.filter(|alert| alert.kind == AlertKind::SubjectJobFailed);
    assert_eq!(of_jobs.count(), 0);
}

/// F6-J58: what is told of a job, or of a host because of a job, ends when
/// nobody waits for the job.
#[test]
fn the_alerts_on_a_drafter_end_with_its_decision() {
    let reject = |sim: &mut Sim, at| {
        sim.input(minted(at));
        sim.input(EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at,
            reason: RejectReason::WorktreeFailed,
            detail: "no such branch".into(),
        }));
    };
    let mut rejected = asked();
    reject(&mut rejected, at(J, 1));
    let mut requeued = asked();
    for no in 1..=5 {
        requeued.wait(Span::mins(30));
        requeued.start(at(J, no));
        requeued.input(death(at(J, no), Cause::Network));
    }
    let told = |sim: &Sim, kind| sim.state.alerts.iter().any(|alert| alert.kind == kind);

    for (sim, kind) in [
        (&mut rejected, AlertKind::HostRejected),
        (&mut requeued, AlertKind::InfraRequeues),
    ] {
        assert!(told(sim, kind));

        sim.input(withdrawn("D-1"));

        assert!(!told(sim, kind), "{kind:?}");
    }
}

/// D3 is dark: until a result can ask a question, none raises a decision, and
/// so nothing makes a drafter.
#[test]
fn no_result_raises_a_decision() {
    let mut sim = ready();
    let question = json!([{"key": "q1", "question": "which store?", "context": "both work"}]);
    let follow_up = json!([{"name": "a", "text": "b", "footprint": {"files": [], "area": ""},
        "required_tags": [], "needs": ["q1"]}]);
    for (n, payload) in [
        json!({"outcome": "finish", "questions": question, "follow_ups": follow_up}),
        json!({"outcome": "checkpoint", "questions": question}),
        json!({"outcome": "finish-needs-decision", "needs_decision": "q1", "questions": question}),
    ]
    .iter()
    .enumerate()
    {
        let row = sim.start_row(without_area(n as u64 * 100 + 1));
        sim.input(result(row, worker_payload(payload), None));
    }
    let review = start_placed_review(&mut sim, head(7, HEAD));
    let payload = json!({"verdict": "pass", "summary": "", "questions": question});
    sim.input(result(review, review_result(&payload), None));

    let of_decisions = sim.log.iter().map(|event| event.body.type_name());
    let of_decisions = of_decisions.filter(|name| name.starts_with("decision."));
    assert_eq!(of_decisions.count(), 0);
    assert_eq!(sim.state.decisions.len(), 0);
    assert_eq!(drafters(&sim), []);
}
