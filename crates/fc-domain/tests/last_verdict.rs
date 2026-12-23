//! Flow 5 §5.6 and flow 6 §3.5, group 11: a review answers the blocking
//! findings of the last verdict on its pull request.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;
use serde_json::{Value, json};

const HEAD3: &str = "3333333333333333333333333333333333333333";

fn finding(what: &str, blocking: bool) -> Value {
    json!({"file": "src/lib.rs", "what": what, "why": "w", "way_out": "o", "blocking": blocking})
}

fn repeating(id: &str, blocking: bool) -> Value {
    let mut finding = finding("again", blocking);
    finding["repeats"] = json!(id);
    finding
}

fn answer(id: &str, fixed: bool) -> Value {
    json!({"finding": id, "fixed": fixed, "why": "looked"})
}

/// A result with the verdict that its findings ask for.
fn answering(previous: &[Value], findings: &[Value]) -> Value {
    let blocks = findings.iter().any(|finding| finding["blocking"] == true);
    review_result(&json!({
        "verdict": if blocks { "block" } else { "notes" },
        "findings": findings,
        "previous": previous,
        "summary": "s",
    }))
}

/// The worker that an `unstick` starts pushes `sha`, and the core's review of
/// it runs.
fn review_after_unstick(sim: &mut Sim, sha: &str) -> AttemptRef {
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "fix the findings".into(),
    }));
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, sha));
    start_review(sim, head(7, sha))
}

/// The core's review of `HEAD` gave V-1 with these findings, and its review of
/// `HEAD2` runs.
fn second_review(findings: &[Value]) -> (Sim, AttemptRef) {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let first = reviewed_by_the_core(&mut sim);
    sim.input(result(first, answering(&[], findings), None));
    let second = review_after_unstick(&mut sim, HEAD2);
    (sim, second)
}

/// V-1 blocks with V-1.1 and has the note V-1.2.
fn after_a_block() -> (Sim, AttemptRef) {
    second_review(&[
        finding("unchecked index", true),
        finding("stale command", false),
    ])
}

/// The refusal of the result, if it is refused.
fn refused(decisions: &[EventBody]) -> Option<&str> {
    decisions.iter().find_map(|body| {
        let EventBody::ResultRefused(refused) = body else {
            return None;
        };
        assert_eq!(refused.refusal, ResultRefusal::Schema);
        Some(refused.reason.as_str())
    })
}

/// The id of the verdict and the record that the decisions append.
fn recorded(decisions: &[EventBody]) -> Option<(String, Value)> {
    decisions.iter().find_map(|body| {
        let envelope = body.to_envelope();
        (envelope.event_type == "judgment.recorded").then(|| {
            let id = envelope.payload["judgment_id"].as_str().unwrap().to_owned();
            (id, envelope.payload)
        })
    })
}

const ACCEPTED: &str = "accepted";

/// Why the second review is refused after a block, with these `previous` and
/// `findings`, or [`ACCEPTED`], and then it is V-2.
fn refusal(previous: &[Value], findings: &[Value]) -> String {
    let (mut sim, second) = after_a_block();
    let decisions = sim.input(result(second, answering(previous, findings), None));
    sim.assert_replays();
    let why = refused(&decisions).map(str::to_owned);
    let id = recorded(&decisions).map(|(id, _)| id);
    let accepted = why.is_none().then(|| "V-2".to_owned());
    assert_eq!(id, accepted, "{why:?}");
    why.unwrap_or_else(|| ACCEPTED.to_owned())
}

fn no_answer(id: &str) -> String {
    format!("previous names no answer to {id}")
}

fn lost(id: &str) -> String {
    format!("{id} is not fixed, and no blocking finding repeats it")
}

#[test]
fn a_blocking_finding_of_the_last_verdict_needs_an_answer_and_a_note_needs_none() {
    assert_eq!(refusal(&[], &[]), no_answer("V-1.1"));
    assert_eq!(refusal(&[answer("V-1.2", true)], &[]), no_answer("V-1.1"));
    assert_eq!(refusal(&[answer("V-1.10", true)], &[]), no_answer("V-1.1"));
    assert_eq!(refusal(&[answer("V-1.1", true)], &[]), ACCEPTED);
    assert_eq!(
        refusal(&[], &[repeating("V-1.1", true)]),
        no_answer("V-1.1")
    );
}

#[test]
fn a_finding_that_is_not_fixed_has_to_be_repeated_by_one_that_blocks() {
    let open = [answer("V-1.1", false)];

    assert_eq!(refusal(&open, &[]), lost("V-1.1"));
    assert_eq!(refusal(&open, &[finding("new", true)]), lost("V-1.1"));
    assert_eq!(
        refusal(&open, &[repeating("V-1.1", false), finding("new", true)]),
        lost("V-1.1")
    );
    assert_eq!(refusal(&open, &[repeating("V-1.2", true)]), lost("V-1.1"));
    assert_eq!(refusal(&open, &[repeating("V-1.1", true)]), ACCEPTED);
}

/// White space around an id is no other id, and the record has none of it.
#[test]
fn an_id_is_read_without_the_white_space_around_it() {
    let (mut sim, second) = after_a_block();
    let findings = [repeating("\tV-1.1 ", true), repeating(" V-9.9\n", false)];

    let payload = answering(&[answer(" V-1.1\n", false)], &findings);
    let decisions = sim.input(result(second, payload, None));

    let (_, record) = recorded(&decisions).unwrap();
    assert_eq!(record["evidence"][0]["repeats"], json!("V-1.1"));
    assert_eq!(record["evidence"][1]["repeats_unknown"], json!("V-9.9"));
    assert_eq!(
        record["previous"],
        json!([{"finding": "V-1.1", "fixed": false, "why": "looked"}])
    );
}

/// Flow 2 §1.4: one answer for each earlier finding that has one, in the
/// order of the last verdict. Of two, the one that counts.
#[test]
fn the_record_keeps_what_the_review_said_of_each_earlier_finding() {
    let blocks = [finding("a", true), finding("b", true), finding("c", false)];
    let said =
        |id: &str, fixed: bool, why: &str| json!({"finding": id, "fixed": fixed, "why": why});
    let (mut sim, second) = second_review(&[&blocks[..], &[finding("d", false)]].concat());

    let previous = [
        said("V-7.1", false, "of no verdict"),
        said("V-1.3", true, "renamed"),
        said("V-1.2", true, "first"),
        said("V-1.2", true, "second"),
        said("V-1.1", true, "looks fixed"),
        said("V-1.1", false, "panics still"),
        said("V-1.1", false, "said again"),
    ];
    let payload = answering(&previous, &[repeating("V-1.1", true)]);
    let decisions = sim.input(result(second, payload, None));

    let (_, record) = recorded(&decisions).unwrap();
    assert_eq!(
        record["previous"],
        json!([
            said("V-1.1", false, "panics still"),
            said("V-1.2", true, "first"),
            said("V-1.3", true, "renamed"),
        ])
    );
    sim.assert_replays();
}

/// The note V-1.2 did not block, so an open answer to it asks for nothing.
#[test]
fn an_answer_that_nobody_asked_for_is_ignored() {
    let fixed = answer("V-1.1", true);

    assert_eq!(
        refusal(&[answer("V-7.1", false), fixed.clone()], &[]),
        ACCEPTED
    );
    assert_eq!(
        refusal(&[answer("V-1.2", false), fixed.clone()], &[]),
        ACCEPTED
    );
    assert_eq!(refusal(&[answer("V-1.3", false), fixed], &[]), ACCEPTED);
}

#[test]
fn two_answers_to_one_finding_count_as_not_fixed_if_either_says_so() {
    let (yes, no) = (answer("V-1.1", true), answer("V-1.1", false));

    assert_eq!(refusal(&[yes.clone(), no.clone()], &[]), lost("V-1.1"));
    assert_eq!(refusal(&[no, yes.clone()], &[]), lost("V-1.1"));
    assert_eq!(refusal(&[yes.clone(), yes], &[]), ACCEPTED);
}

/// F6-J71: the lander refuses the reviewed head, and `unstick` brings a new
/// one. Its review answers the verdict on the refused head, not an older one.
#[test]
fn the_review_after_an_unstick_of_a_refused_head_answers_the_verdict_on_that_head() {
    let (mut sim, second) = after_a_block();
    let payload = answering(&[answer("V-1.1", true)], &[finding("a typo", false)]);
    sim.input(result(second, payload, None));
    let mut draft = seen(7, HEAD2);
    draft.draft = true;
    sim.input(observed(draft));
    let refused_head = sim.state.landings[0].state;

    let third = review_after_unstick(&mut sim, HEAD3);
    let last = last_of(&sim, &head(7, HEAD3));
    let answers = [answer("V-1.1", false), answer("V-2.1", false)];
    let payload = answering(&answers, &[repeating("V-2.1", false)]);
    let decisions = sim.input(result(third, payload, None));

    assert_eq!(refused_head, LandingState::Refused);
    assert_eq!(last, Some(JudgmentId(2)));
    let (id, record) = recorded(&decisions).unwrap();
    assert_eq!(id, "V-3");
    assert_eq!(record["evidence"][0]["repeats"], json!("V-2.1"));
    assert_eq!(record["previous"], json!([answer("V-2.1", false)]));
    assert!(
        decisions.contains(&EventBody::LanderArmRequested(LanderArm {
            pr: pr(7),
            head_sha: HEAD3.into(),
        }))
    );
    sim.assert_replays();
}

/// The table of flow 5 §5.6: the first line that applies gives the text.
#[test]
fn a_missing_answer_is_named_before_an_open_finding_and_after_a_wrong_verdict() {
    let blocks = [finding("a", true), finding("b", true), finding("c", true)];
    let open_then_missing = [answer("V-1.1", false), answer("V-1.2", false)];
    let of = |payload: Value| {
        let (mut sim, second) = second_review(&blocks);
        let decisions = sim.input(result(second, payload, None));
        refused(&decisions).map(str::to_owned)
    };
    let mut contradiction = answering(&[], &[finding("new", true)]);
    contradiction["payload"]["verdict"] = json!("pass");

    assert_eq!(
        [
            of(answering(&open_then_missing, &[])),
            of(answering(
                &[&open_then_missing[..], &[answer("V-1.3", true)]].concat(),
                &[repeating("V-1.1", true)]
            )),
            of(contradiction),
        ],
        [
            Some("previous names no answer to V-1.3".to_owned()),
            Some("V-1.2 is not fixed, and no blocking finding repeats it".to_owned()),
            Some("a blocking finding requires the verdict block".to_owned()),
        ]
    );
}

/// A refused result is a counted death. The next attempt gets the reason, and
/// the third one ends the job. No verdict is recorded.
#[test]
fn a_review_that_never_answers_dies_three_times_and_fails() {
    let (mut sim, second) = after_a_block();
    let why = "previous names no answer to V-1.1";

    let mut decisions = vec![];
    for attempt in 1..=3 {
        let run = at(second.job_id.0, attempt);
        if attempt > 1 {
            sim.start(run);
        }
        decisions = sim.input(result(run, answering(&[], &[]), None));
        assert_eq!(refused(&decisions), Some(why));
        assert_eq!(
            decisions[1],
            classified(run, Cause::InvalidResult, AttestedBy::Core, true)
        );
        let state::Owner::Own { wait, .. } = &sim.state.jobs[&second.job_id].owner else {
            panic!("a review has no task");
        };
        assert_eq!(wait.last_failure.as_ref().unwrap().schema_errors, [why]);
    }

    assert!(decisions.contains(&job_finished(second.job_id.0, JobOutcome::Failed)));
    assert_eq!(sim.state.judgments.len(), 1);
    sim.assert_replays();
}

#[test]
fn the_first_review_of_a_pull_request_answers_nothing() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let first = reviewed_by_the_core(&mut sim);
    assert_eq!(sim.state.last_verdict(&head(7, HEAD)), None);

    let payload = answering(&[answer("V-1.1", false)], &[repeating("V-1.1", false)]);
    let decisions = sim.input(result(first, payload, None));

    let (id, record) = recorded(&decisions).unwrap();
    assert_eq!(id, "V-1");
    // Its own id is not one of an earlier verdict.
    assert_eq!(record["evidence"][0]["repeats_unknown"], json!("V-1.1"));
    assert_eq!(record["evidence"][0].get("repeats"), None);
    assert_eq!(record["previous"], json!([]));
}

/// F5-J46: cut to 80 characters first, then escaped as `{:?}` does.
#[test]
fn the_record_says_what_a_finding_repeats_and_escapes_an_id_that_nobody_has() {
    let (mut sim, second) = after_a_block();
    let long = format!("\u{1b}[31m\"é\\'{}", "x".repeat(191));
    assert_eq!(long.chars().count(), 200);
    let edge = "y".repeat(80);
    let findings = [
        repeating("V-1.1", true),
        repeating("V-1.2", false),
        repeating("V-9.9", false),
        repeating(&long, false),
        repeating(&edge, false),
        finding("new", false),
    ];

    let payload = answering(&[answer("V-1.1", false)], &findings);
    let decisions = sim.input(result(second, payload, None));

    let (_, record) = recorded(&decisions).unwrap();
    let named: Vec<(Option<&str>, Option<&str>)> = record["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            let field = |name| finding.get(name).and_then(Value::as_str);
            (field("repeats"), field("repeats_unknown"))
        })
        .collect();
    let cut = format!("\\u{{1b}}[31m\\\"é\\\\'{}...", "x".repeat(71));
    assert_eq!(
        named,
        [
            (Some("V-1.1"), None),
            (Some("V-1.2"), None),
            (None, Some("V-9.9")),
            (None, Some(cut.as_str())),
            (None, Some(edge.as_str())),
            (None, None),
        ]
    );
    sim.assert_replays();
}

fn last_of(sim: &Sim, subject: &ReviewSubject) -> Option<JudgmentId> {
    let last = sim.state.last_verdict(subject);
    last.map(|judgment| judgment.judgment_id)
}

/// The newest one counts, also when it is the verdict on an older head or a
/// pass. Another pull request on the same head has its own.
#[test]
fn the_last_verdict_is_the_newest_one_of_the_pull_request_on_another_head() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    block_placed(&mut sim, head(7, HEAD));
    assert_eq!(last_of(&sim, &head(7, HEAD2)), Some(JudgmentId(1)));
    assert_eq!(last_of(&sim, &head(7, HEAD)), None);
    assert_eq!(last_of(&sim, &head(8, HEAD)), None);
    assert_eq!(last_of(&sim, &head(8, HEAD2)), None);
    let mut elsewhere = head(7, HEAD2);
    elsewhere.repo = "acme/gadgets".into();
    assert_eq!(last_of(&sim, &elsewhere), None);

    pass_placed(&mut sim, head(8, HEAD2));
    assert_eq!(last_of(&sim, &head(7, HEAD3)), Some(JudgmentId(1)));
    assert_eq!(last_of(&sim, &head(8, HEAD3)), Some(JudgmentId(2)));

    let run = start_placed_review(&mut sim, head(7, HEAD2));
    let fixed = answering(&[answer("V-1.1", true)], &[]);
    sim.input(result(run, fixed, None));
    assert_eq!(last_of(&sim, &head(7, HEAD3)), Some(JudgmentId(3)));
    // A head that has its verdict reads the newest of the others.
    assert_eq!(last_of(&sim, &head(7, HEAD2)), Some(JudgmentId(1)));
}

/// A review that was cancelled and one that failed left no verdict, so the
/// review after them still answers V-1.
#[test]
fn a_cancelled_and_a_failed_review_in_between_leave_the_last_verdict_as_it_is() {
    let (mut sim, cancelled) = after_a_block();
    sim.input(observed(observation(HEAD3, Some(Conclusion::Failure))));
    sim.input(death(cancelled, Cause::Cancelled));
    assert_eq!(sim.state.jobs[&cancelled.job_id].state, JobState::Cancelled);
    assert_eq!(last_of(&sim, &head(7, HEAD3)), Some(JudgmentId(1)));

    let [head4, head5] = ["4", "5"].map(|digit| digit.repeat(40));
    let failed = review_after_unstick(&mut sim, &head4);
    for attempt in 1..=3 {
        let run = at(failed.job_id.0, attempt);
        if attempt > 1 {
            sim.start(run);
        }
        sim.input(death(run, Cause::BudgetExceeded));
    }
    assert_eq!(sim.state.jobs[&failed.job_id].state, JobState::Failed);

    let last = review_after_unstick(&mut sim, &head5);
    let decisions = sim.input(result(last, answering(&[], &[]), None));

    assert_eq!(
        refused(&decisions),
        Some("previous names no answer to V-1.1")
    );
    sim.assert_replays();
}

/// The verdict belongs to the pull request, and the task to the row that holds
/// it now (flow 6 §3.1).
#[test]
fn a_pull_request_that_another_row_takes_over_keeps_its_verdict_and_changes_its_task() {
    let row = |sim: &Sim| sim.state.row_of(&pr(7)).map(|task| task.task_id);
    let mut sim = Sim::ready_with(config_with_complex(None));
    assert_eq!(row(&sim), None);
    let first = reviewed_by_the_core(&mut sim);
    sim.input(result(first, answering(&[], &[finding("a", true)]), None));
    assert_eq!(row(&sim), Some(TaskId(1)));
    let mut closed = observation(HEAD, Some(Conclusion::Success));
    closed.state = PrState::Closed;
    sim.input(observed(closed));
    assert_eq!(row(&sim), None);

    let worker = sim.start_task(2);
    let branch = "task/T-2";
    let finish = worker_payload(&json!({
        "outcome": "finish", "branch": {"name": branch, "head_sha": HEAD2}
    }));
    sim.input(result(worker, finish, Some(attestation(branch, HEAD2))));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(2),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD2.into(),
    }));

    assert_eq!(row(&sim), Some(TaskId(2)));
    assert_eq!(last_of(&sim, &head(7, HEAD2)), Some(JudgmentId(1)));
}

/// A core from before this change placed the review, or its daemon was
/// replaced by an older one. The prompt names files that this daemon does not
/// write, so the attempt ends uncounted. A later daemon gets the next one.
#[test]
fn an_assigned_review_ends_uncounted_when_its_host_registers_with_an_older_daemon() {
    let registers = |minor: u32| {
        let mut registration = registration("h1", 16, &[]);
        registration.protocol.minor = minor;
        EventBody::HostRegistered(registration)
    };
    let mut sim = landing_on(&["ci", "review"]);
    sim.input(observed(observation(HEAD, Some(Conclusion::Success))));
    let (job, _) = active_review(&sim, 7).unwrap();
    let first = at(job, 1);
    sim.input(add_task(2, Priority::P2));
    let worker = sim.current(2);

    let same = sim.input(registers(2));
    let state_after_the_same = sim.attempt_state(first);
    let older = sim.input(registers(1));
    let live_after_the_older = active_attempt(&sim, job);
    sim.input(registers(2));

    assert!(matches!(same.as_slice(), [EventBody::HostSessionOpened(_)]));
    assert_eq!(state_after_the_same, state::AttemptState::Assigned);
    assert!(older.contains(&classified(
        first,
        Cause::CoreRestart,
        AttestedBy::Core,
        false
    )));
    assert_eq!(live_after_the_older, None);
    assert_eq!(active_attempt(&sim, job), Some(2));
    assert_eq!(sim.state.jobs[&JobId(job)].counted_deaths, 0);
    // A worker needs no such daemon, and keeps its attempt.
    assert_eq!(sim.attempt_state(worker), state::AttemptState::Assigned);
    sim.assert_replays();
}

fn active_attempt(sim: &Sim, job: u64) -> Option<u32> {
    let mut live = sim.state.live_attempts();
    live.find(|(live, _)| live.job_id.0 == job)
        .map(|(_, attempt)| attempt.no)
}

/// `body` as a core of version 1 of `judgment.recorded` stored it.
fn as_version_1(body: &EventBody) -> Value {
    let mut stored = serde_json::to_value(body).unwrap();
    if stored["type"] == "judgment.recorded" {
        stored["version"] = json!(1);
        let payload = stored["payload"].as_object_mut().unwrap();
        payload.remove("previous").unwrap();
    }
    stored
}

/// A core that read no `previous` accepted a review without it. Its log folds
/// to the same state, and the next review answers the verdict.
#[test]
fn a_log_with_the_result_of_a_real_review_of_version_1_folds() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let first = reviewed_by_the_core(&mut sim);
    let mut payload = answering(&[], &[finding("unchecked index", true)]);
    let fields = payload["payload"].as_object_mut().unwrap();
    fields.remove("previous").unwrap();
    sim.input(result(first, payload, None));

    let mut versions = Vec::new();
    let log: Vec<Event> = sim
        .log
        .iter()
        .map(|event| {
            let stored = as_version_1(&event.body);
            if stored["type"] == "judgment.recorded" {
                versions.push(stored["version"].clone());
            }
            Event {
                body: serde_json::from_value(stored).unwrap(),
                ..event.clone()
            }
        })
        .collect();

    assert_eq!(versions, [json!(1)]);
    assert_eq!(fold(&log), sim.state);
    let second = review_after_unstick(&mut sim, HEAD2);
    let decisions = sim.input(result(
        second,
        answering(&[answer("V-1.1", true)], &[]),
        None,
    ));
    assert_eq!(recorded(&decisions).unwrap().0, "V-2");
}

/// A verdict from before `repeats` and the answers existed has neither.
#[test]
fn a_judgment_that_version_1_stored_repeats_and_answers_nothing() {
    let payload = json!({
        "judgment_id": "V-1", "job_id": "J-13", "kind": "review",
        "subject": {"kind": "review", "repo": REPO, "pr": 7, "head_sha": HEAD},
        "verdict": "notes", "reason": "one note",
        "evidence": [{"file": "README.md", "line": null, "what": "stale command",
            "why": "the flag was renamed", "way_out": "write --all", "blocking": false}]
    });
    let stored = json!({"type": "judgment.recorded", "version": 1, "payload": payload});

    let body: EventBody = serde_json::from_value(stored).unwrap();

    let mut payload = payload;
    payload["previous"] = json!([]);
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        json!({"type": "judgment.recorded", "version": 2, "payload": payload})
    );
}
