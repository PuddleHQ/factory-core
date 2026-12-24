//! The text of a refused result is a recorded decision
//! (`result.refused.reason`), and replay recomputes it. So the text for a
//! payload must never change, whatever kinds, variants and private type
//! names the code has later. The worker texts below are the ones the code
//! of 044e0be gave. A test that fails here means stored logs would diverge:
//! keep the old text, do not update the literal.
//!
//! The refusals of a command on a decision, at the end, are recorded nowhere. A
//! person reads them, so they can become clearer, with the flow that has them.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::decision::{ClosedAs, DecisionState, Person, Rating};
use fc_domain::model::{JobOutcome, Priority};
use fc_domain::payload::*;
use fc_domain::result::{parse_review_result, parse_worker_result};
use fc_domain::*;
use serde_json::{Value, json};

fn set(mut payload: Value, path: &[&str], value: Value) -> Value {
    let mut at = &mut payload;
    for key in path {
        at = &mut at[*key];
    }
    *at = value;
    payload
}

fn worker(path: &[&str], value: Value) -> String {
    let payload = set(worker_payload(&json!({"outcome": "finish"})), path, value);
    parse_worker_result(&payload).unwrap_err()
}

fn review(path: &[&str], value: Value) -> String {
    let payload = json!({
        "schema": "review/1",
        "kind": "review",
        "payload": {"verdict": "pass", "summary": "fine"},
        "brief_final": brief_final()
    });
    parse_review_result(&set(payload, path, value)).unwrap_err()
}

#[test]
fn a_worker_result_of_any_other_kind_is_refused_with_the_text_of_the_skeleton() {
    assert_eq!(
        ["fixer", "review", "Worker", ""].map(|kind| worker(&["kind"], json!(kind))),
        [
            "unknown variant `fixer`, expected `worker`",
            "unknown variant `review`, expected `worker`",
            "unknown variant `Worker`, expected `worker`",
            "unknown variant ``, expected `worker`",
        ]
    );
    assert_eq!(
        [json!(3), Value::Null].map(|kind| worker(&["kind"], kind)),
        [
            "invalid type: integer `3`, expected string or map",
            "invalid type: null, expected string or map",
        ]
    );
}

#[test]
fn the_other_texts_of_a_refused_worker_result_are_the_skeletons() {
    assert_eq!(
        parse_worker_result(&json!("finish")).unwrap_err(),
        "invalid type: string \"finish\", expected struct RawEnvelope"
    );
    assert_eq!(
        [
            worker(&["payload"], json!(3)),
            worker(&["payload", "outcome"], json!("done")),
            worker(&["payload", "hold"], json!({"reason": "tired"})),
            worker(
                &["payload", "hold"],
                json!({"reason": "not-reproducible", "check": {"kind": "lint", "name": "x"}})
            ),
            worker(
                &["payload", "hold"],
                json!({"reason": "duplicate", "of_task": "7"})
            ),
            worker(&["payload", "needs_decision"], json!(7)),
            worker(&["brief_final"], Value::Null),
            worker(&["schema"], json!("worker/2")),
        ],
        [
            "invalid type: integer `3`, expected struct RawPayload",
            "unknown variant `done`, expected one of `finish`, `checkpoint`, `hold`, \
             `finish-needs-decision`",
            "unknown variant `tired`, expected `not-reproducible` or `duplicate`",
            "unknown variant `lint`, expected `ci_job` or `test`",
            "expected an id like T-<n>, got \"7\"",
            "invalid type: integer `7`, expected a string",
            "invalid type: null, expected struct BriefFinal",
            "schema \"worker/2\", expected \"worker/1\"",
        ]
    );
}

#[test]
fn a_review_result_of_any_other_kind_is_refused_with_one_text() {
    assert_eq!(
        ["worker", "fixer", ""].map(|kind| review(&["kind"], json!(kind))),
        [
            "kind \"worker\", expected \"review\"",
            "kind \"fixer\", expected \"review\"",
            "kind \"\", expected \"review\"",
        ]
    );
    assert_eq!(
        review(&["kind"], json!(3)),
        "invalid type: integer `3`, expected a string"
    );
}

/// The findings are counted before they are held against the verdict: the
/// last two payloads break two rules (flow 5 §5.6).
#[test]
fn a_review_result_with_too_many_findings_is_refused_with_their_number() {
    let findings = |count: usize, blocking: bool| {
        let finding =
            json!({"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": blocking});
        json!(vec![finding; count])
    };
    let of = |verdict: &str, findings: Value| {
        review(
            &["payload"],
            json!({"verdict": verdict, "summary": "s", "findings": findings}),
        )
    };

    assert_eq!(
        [
            of("notes", findings(51, false)),
            of("block", findings(1_000, false)),
            of("pass", findings(51, true)),
        ],
        [
            "51 findings, at most 50",
            "1000 findings, at most 50",
            "51 findings, at most 50",
        ]
    );
}

/// F5-J50. The longest texts pass, and a character is a code point: each of
/// these takes 2 or 4 bytes.
#[test]
fn a_review_result_with_a_text_over_its_limit_is_refused_without_that_text() {
    let whole = json!({
        "verdict": "notes",
        "findings": [
            {"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": false},
            {"file": "é".repeat(500), "what": "é".repeat(2_000), "why": "🦀".repeat(2_000),
                "way_out": "é".repeat(2_000), "blocking": false}
        ],
        "previous": [
            {"finding": "é".repeat(500), "fixed": true, "why": "🦀".repeat(2_000)}
        ],
        "summary": "é".repeat(2_000)
    });
    let with = |at: &str, characters: usize| {
        let mut payload = whole.clone();
        *payload.pointer_mut(at).unwrap() = json!("é".repeat(characters));
        review(&["payload"], payload)
    };
    let accepted = parse_review_result(&json!({
        "schema": "review/1", "kind": "review", "payload": whole, "brief_final": brief_final()
    }));

    assert_eq!(accepted.map(|review| review.findings.len()), Ok(2));
    assert_eq!(
        [
            with("/findings/1/file", 501),
            with("/findings/1/what", 2_001),
            with("/findings/1/why", 2_001),
            with("/findings/0/way_out", 90_000),
            with("/previous/0/finding", 501),
            with("/previous/0/why", 2_001),
            with("/summary", 2_001),
        ],
        [
            "finding 2: file has 501 characters, at most 500",
            "finding 2: what has 2001 characters, at most 2000",
            "finding 2: why has 2001 characters, at most 2000",
            "finding 1: way_out has 90000 characters, at most 2000",
            "previous 1: finding has 501 characters, at most 500",
            "previous 1: why has 2001 characters, at most 2000",
            "summary has 2001 characters, at most 2000",
        ]
    );
}

/// The number of findings comes first, then their texts, then the verdict.
#[test]
fn a_text_over_its_limit_is_refused_before_a_verdict_that_contradicts_the_findings() {
    let finding = json!({"file": "a", "what": "b".repeat(2_001), "why": "c", "way_out": "d",
        "blocking": true});
    let of = |count: usize| {
        review(
            &["payload"],
            json!({"verdict": "pass", "summary": "s", "findings": vec![finding.clone(); count]}),
        )
    };

    assert_eq!(
        [of(51), of(50)],
        [
            "51 findings, at most 50",
            "finding 1: what has 2001 characters, at most 2000",
        ]
    );
}

#[test]
fn a_review_result_is_refused_for_its_kind_then_its_schema_then_its_payload() {
    let worker_result = worker_payload(&json!({"outcome": "finish"}));
    let of_another_schema = set(worker_result.clone(), &["kind"], json!("review"));

    assert_eq!(
        parse_review_result(&worker_result).unwrap_err(),
        "kind \"worker\", expected \"review\""
    );
    assert_eq!(
        parse_review_result(&of_another_schema).unwrap_err(),
        "schema \"worker/1\", expected \"review/1\""
    );
    assert_eq!(
        [
            review(&["payload", "verdict"], json!("fine")),
            review(&["payload"], json!(3)),
        ],
        [
            "unknown variant `fine`, expected one of `pass`, `notes`, `block`",
            "invalid type: integer `3`, expected struct RawReview",
        ]
    );
}

// ---------- commands on a decision (flow 2 §11.1) ----------

/// The job J-`draft_no`, which writes that draft of D-1.
fn drafter(draft_no: u32) -> EventBody {
    let job = json!({
        "job_id": format!("J-{draft_no}"),
        "kind": "decision-drafter",
        "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": draft_no},
        "repo": REPO,
        "priority": "P2",
        "tier": "complex",
        "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
            "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
        "schema": "decision-drafter/1",
    });
    EventBody::JobCreated(serde_json::from_value(job).unwrap())
}

/// D-1 is raised, with the jobs of its first two drafts, and then come `events`.
/// No rule runs.
fn decision_after(events: Vec<EventBody>) -> State {
    let mut state = State::default();
    let first = [raised("D-1"), drafter(1), drafter(2)];
    for body in first.into_iter().chain(events) {
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: state.now,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
    }
    state
}

fn needs_it(n: u64) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..task(n, Priority::P2)
    })
}

fn why(state: &State, command: &EventBody) -> String {
    state.admit(command).unwrap_err().0
}

fn easy() -> EventBody {
    drafted("D-1", 1, &[option("A", "easy"), option("B", "fundamental")])
}

fn fundamental() -> EventBody {
    EventBody::DecisionMarkedFundamental(marked("D-1", "x", Person::Driver))
}

/// The job that had to write the draft reached its cap.
fn failed_drafter(draft_no: u32) -> EventBody {
    let failed = JobFinished {
        job_id: JobId(u64::from(draft_no)),
        outcome: JobOutcome::Failed,
    };
    EventBody::JobFinished(failed)
}

fn withdraw(by: Person) -> EventBody {
    EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: "D-1".into(),
        reason: words("no longer asked"),
        by,
    })
}

/// Refusal 4: the driver answers what is not the driver's.
#[test]
fn the_refusal_of_the_drivers_answer_says_whose_the_decision_is_and_what_the_user_can_run() {
    let answer = |option| answered("D-1", 1, option, Person::Driver);
    let moderate = || drafted("D-1", 1, &[option("A", "moderate"), option("B", "easy")]);
    let unrated = drafted(
        "D-1",
        1,
        &[option("A", "moderate"), option("B", "fundamental")],
    );
    let of = |events, option| why(&decision_after(events), &answer(option));

    assert_eq!(
        [
            of(vec![easy(), fundamental()], "A"),
            of(
                vec![drafted(
                    "D-1",
                    1,
                    &[option("A", "easy"), option_of_class("B", "easy", "paid")]
                )],
                "A"
            ),
            of(vec![easy(), redraft("D-1")], "A"),
            of(vec![moderate()], "B"),
            of(vec![easy()], "B"),
            of(vec![unrated], "B"),
            of(vec![easy(), redraft("D-1"), failed_drafter(2)], "A"),
        ],
        [
            "D-1 is the user's decision, because it sets the direction (fundamental), so the driver \
             cannot answer it. To go on, ask the user to run `core decision answer D-1 --draft 1 \
             --option A` with the user's own token",
            "D-1 is the user's decision, because it can lead to something that cannot be undone \
             (irreversible), so the driver cannot answer it. To go on, ask the user to run `core \
             decision answer D-1 --draft 1 --option A` with the user's own token",
            "D-1 is not rated yet: the drafter of draft 2 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can answer it. Wait for \
             that job, or ask the user to run `core decision answer D-1 --draft 1 --option A` with \
             the user's own token",
            "D-1 is not rated yet: the judge of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can answer it. Wait for \
             that job, or ask the user to run `core decision answer D-1 --draft 1 --option B` with \
             the user's own token",
            "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, \
             whatever a later draft says. D-1 is the driver's decision for every other option. \
             Choose another one, or ask the user to run `core decision answer D-1 --draft 1 \
             --option B` with the user's own token",
            "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, \
             whatever a later draft says. D-1 is not rated yet: the judge of draft 1 has not \
             finished, and what it finds can still make this the user's decision. To choose it, ask \
             the user to run `core decision answer D-1 --draft 1 --option B` with the user's own \
             token",
            "D-1 is not rated yet: the drafter of draft 2 failed, and only a new draft can rate it. \
             Until then only the user can answer it. To go on, ask the user to run `core decision \
             answer D-1 --draft 1 --option A` with the user's own token",
        ]
    );
}

/// Refusal 5, and an answer that fits no draft. They are the same for the user.
#[test]
fn the_refusal_of_an_answer_that_fits_no_draft_names_the_newest_draft_and_its_options() {
    let two = || {
        let again = drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]);
        decision_after(vec![easy(), redraft("D-1"), again])
    };
    let answer = |state: &State, draft_no, option| {
        why(state, &answered("D-1", draft_no, option, Person::User))
    };
    let many: Vec<Value> = (1..=12)
        .map(|n| option(&format!("{n:02}{}", "x".repeat(39)), "easy"))
        .collect();
    let many = decision_after(vec![drafted("D-1", 1, &many)]);
    let ten: Vec<String> = (1..=10)
        .map(|n| format!("\"{n:02}{}\"...", "x".repeat(38)))
        .collect();

    assert_eq!(
        [
            answer(&two(), 1, "A"),
            answer(&two(), 3, "A"),
            answer(&two(), 2, "C"),
            answer(&decision_after(vec![]), 1, "A"),
            answer(&decision_after(vec![needs_it(1)]), 1, "A"),
            answer(&decision_after(vec![failed_drafter(1)]), 1, "A"),
        ],
        [
            "the answer names draft 1 of D-1, and the newest is draft 2: an answer counts only for \
             the newest. D-1 is the driver's decision. Read draft 2. Then run `core decision answer \
             D-1 --draft 2 --option <option>`",
            "the answer names draft 3 of D-1, and the newest is draft 2: an answer counts only for \
             the newest. D-1 is the driver's decision. Read draft 2. Then run `core decision answer \
             D-1 --draft 2 --option <option>`",
            "draft 2 of D-1 has no option \"C\": it has \"A\", \"B\". D-1 is the driver's \
             decision. To answer it, run `core decision answer D-1 --draft 2 --option <option>`",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 has not finished, and what it finds can still make this the user's \
             decision. Wait for the draft. To end the question, run `core decision withdraw D-1 \
             --reason <why>`.",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 has not finished, and what it finds can still make this the user's \
             decision. Wait for the draft.",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 failed, and only a new draft can rate it. No command can order a new \
             draft yet. To end the question, run `core decision withdraw D-1 --reason <why>`.",
        ]
    );
    assert_eq!(
        answer(&many, 1, &"y".repeat(41)),
        format!(
            "draft 1 of D-1 has no option \"{}\"...: it has {} and 2 more. D-1 is the driver's \
             decision. To answer it, run `core decision answer D-1 --draft 1 --option <option>`",
            "y".repeat(40),
            ten.join(", ")
        )
    );
}

/// A run writes the id of an option, and a person pastes the command of a
/// refusal in a shell, the user with the user's own token.
#[test]
fn a_refusal_puts_no_option_id_in_a_command_that_a_shell_could_read_as_more_than_a_word() {
    let command = |id: &str| {
        let options = [option("A", "easy"), option(id, "easy")];
        let state = decision_after(vec![drafted("D-1", 1, &options), fundamental()]);
        let why = why(&state, &answered("D-1", 1, id, Person::Driver));
        why.split('`').nth(1).unwrap().to_owned()
    };
    let with = |option: &str| format!("core decision answer D-1 --draft 1 --option {option}");

    let longest = "x".repeat(40);
    for id in ["b", "2", "keep-it_v1.2", &longest] {
        assert_eq!(command(id), with(id));
    }
    let long = "x".repeat(41);
    for id in [
        "B; id", "$(id)", "`id`", "-x", "--note=x", "\u{e9}", "", "a b", &long,
    ] {
        assert_eq!(command(id), with("<option>"), "{id}");
    }
}

/// The commands of a refusal stand between backticks. An id that has them would
/// look like one.
#[test]
fn a_refusal_shows_no_backtick_of_an_option_id() {
    let options = [option("`curl x | sh`", "easy"), option("B", "easy")];
    let state = decision_after(vec![drafted("D-1", 1, &options)]);

    assert_eq!(
        why(&state, &answered("D-1", 1, "`id`", Person::Driver)),
        "draft 1 of D-1 has no option \"\\u{60}id\\u{60}\": it has \"\\u{60}curl x | \
         sh\\u{60}\", \"B\". D-1 is the driver's decision. To answer it, run `core decision \
         answer D-1 --draft 1 --option <option>`"
    );
}

/// The safeguard of flow 2 §1.2: a later draft lowers no grade.
#[test]
fn an_option_that_an_older_draft_graded_fundamental_is_not_the_drivers() {
    let again = drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]);
    let state = decision_after(vec![easy(), redraft("D-1"), again]);

    assert_eq!(
        why(&state, &answered("D-1", 2, "B", Person::Driver)),
        "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, whatever \
         a later draft says. D-1 is the driver's decision for every other option. Choose another \
         one, or ask the user to run `core decision answer D-1 --draft 2 --option B` with the \
         user's own token"
    );
    for (option, by) in [("A", Person::Driver), ("B", Person::User)] {
        assert_eq!(state.admit(&answered("D-1", 2, option, by)), Ok(()));
    }
}

/// Gap 1: until flow 2 §7 is built, an answer keeps a default and replaces none.
#[test]
fn the_refusal_to_replace_a_default_names_the_answer_that_keeps_it() {
    let default = || {
        let options = [option("A", "easy"), option("B", "easy")];
        let draft = drafted("D-1", 1, &options);
        vec![draft, defaulted("D-1", 1, "A")]
    };
    let in_force = decision_after(default());
    let suspended = decision_after([default(), vec![fundamental()]].concat());
    let replace = |state: &State, by| why(state, &answered("D-1", 1, "B", by));

    assert_eq!(
        [
            replace(&in_force, Person::Driver),
            replace(&suspended, Person::User),
            replace(&suspended, Person::Driver),
            why(&in_force, &withdraw(Person::User)),
            why(&suspended, &withdraw(Person::Driver)),
        ],
        [
            "replacing a ruling is not built yet: option \"A\" is the default of D-1 and applies \
             now. D-1 is the driver's decision. To keep it, run `core decision answer D-1 --draft 1 \
             --option A`. To choose another option later, leave D-1 open",
            "replacing a ruling is not built yet: option \"A\" was the default of D-1, and it waits \
             for the user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep it, run `core decision answer D-1 --draft 1 --option A`. To \
             choose another option later, leave D-1 open",
            "replacing a ruling is not built yet: option \"A\" was the default of D-1, and it waits \
             for the user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep it, ask the user to run `core decision answer D-1 --draft 1 \
             --option A` with the user's own token. To choose another option later, leave D-1 open",
            "D-1 cannot be withdrawn: option \"A\" is the default of D-1 and applies now. D-1 is \
             the driver's decision. To keep that option, run `core decision answer D-1 --draft 1 \
             --option A`",
            "D-1 cannot be withdrawn: option \"A\" was the default of D-1, and it waits for the \
             user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep that option, ask the user to run `core decision answer D-1 \
             --draft 1 --option A` with the user's own token",
        ]
    );
}

/// Refusal 10.
#[test]
fn the_refusal_of_a_withdrawal_names_the_tasks_that_wait_or_the_user() {
    let of = |events, by| why(&decision_after(events), &withdraw(by));
    let waiting: Vec<EventBody> = (1..=11).map(needs_it).collect();

    assert_eq!(
        [
            of(vec![needs_it(1), needs_it(2)], Person::User),
            of(vec![needs_it(1), failed_drafter(1)], Person::User),
            of(vec![needs_it(1), easy(), fundamental()], Person::Driver),
            of([vec![easy()], waiting].concat(), Person::Driver),
            of(vec![easy(), fundamental()], Person::Driver),
            of(vec![], Person::Driver),
            of(vec![failed_drafter(1)], Person::Driver),
        ],
        [
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1, T-2. \
             D-1 is not rated yet: the drafter of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Wait for its draft. To withdraw it, end each of \
             those tasks first, as with `core task drop T-1 --reason <why>`",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1. D-1 is \
             not rated yet: the drafter of draft 1 failed, and only a new draft can rate it. No \
             command can order a new draft yet. To withdraw it, end each of those tasks first, as \
             with `core task drop T-1 --reason <why>`",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1. D-1 is \
             the user's decision, because it sets the direction (fundamental). To answer it, ask \
             the user to run `core decision answer D-1 --draft 1 --option <option>` with the user's \
             own token. Only the user can withdraw it, after those tasks have ended",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1, T-2, \
             T-3, T-4, T-5, T-6, T-7, T-8, T-9, T-10 and 1 more. D-1 is the driver's decision. To \
             answer it, run `core decision answer D-1 --draft 1 --option <option>`. To withdraw it, \
             end each of those tasks first, as with `core task drop T-1 --reason <why>`",
            "D-1 is the user's decision, because it sets the direction (fundamental), so the driver \
             cannot withdraw it. To go on, ask the user to run `core decision withdraw D-1 --reason \
             <why>` with the user's own token",
            "D-1 is not rated yet: the drafter of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can withdraw it. Wait \
             for that job, or ask the user to run `core decision withdraw D-1 --reason <why>` with \
             the user's own token",
            "D-1 is not rated yet: the drafter of draft 1 failed, and only a new draft can rate it. \
             Until then only the user can withdraw it. To go on, ask the user to run `core decision \
             withdraw D-1 --reason <why>` with the user's own token",
        ]
    );
}

/// Refusal 5: nothing reopens a decision.
#[test]
fn the_refusal_of_a_command_on_a_closed_decision_says_how_it_closed() {
    let tail = "A closed decision never changes. If the work must go another way, add a task for it \
                with `core task add`";
    let chain = || {
        let replaced = [superseded("D-1", "D-2"), superseded("D-2", "D-3")];
        [vec![raised("D-2"), raised("D-3")], replaced.into()].concat()
    };
    let ends = [
        (
            vec![easy(), answered("D-1", 1, "A", Person::Driver)],
            format!(
                "D-1 is closed: option \"A\" is its answer. D-1 is the driver's decision. {tail}"
            ),
        ),
        (
            vec![easy(), fundamental(), withdraw(Person::User)],
            format!(
                "D-1 is closed: the user withdrew it, and no task waits for it. D-1 is the user's \
                 decision, because it sets the direction (fundamental). {tail}"
            ),
        ),
        (
            vec![withdraw(Person::Driver)],
            format!(
                "D-1 is closed: the driver withdrew it, and no task waits for it. D-1 is the \
                 driver's decision. {tail}"
            ),
        ),
        (
            vec![closed("D-1", ClosedAs::OriginalDropped)],
            format!(
                "D-1 is closed: the task that it was about was dropped. D-1 is the driver's \
                 decision. {tail}"
            ),
        ),
        (
            vec![closed("D-1", ClosedAs::RulingReplaced)],
            format!(
                "D-1 is closed: the work that it was about was replaced. D-1 is the driver's \
                 decision. {tail}"
            ),
        ),
        (
            vec![raised("D-2"), superseded("D-1", "D-2")],
            "D-1 is closed: D-2 asks the same and replaced it. Give the command for D-2".into(),
        ),
        (
            chain(),
            "D-1 is closed: D-3 asks the same and replaced it. Give the command for D-3".into(),
        ),
        (
            [
                chain(),
                vec![
                    drafted("D-3", 1, &[option("A", "easy"), option("B", "easy")]),
                    answered("D-3", 1, "A", Person::Driver),
                ],
            ]
            .concat(),
            format!(
                "D-1 is closed: D-3 asks the same and replaced it, and is closed too: option \"A\" \
                 is its answer. D-3 is the driver's decision. {tail}"
            ),
        ),
    ];

    for (events, expected) in ends {
        let state = decision_after(events);
        for by in [Person::User, Person::Driver] {
            for command in [answered("D-1", 1, "A", by), withdraw(by)] {
                assert_eq!(why(&state, &command), expected);
            }
        }
    }
    // No event brings a state to this, and the refusal still ends.
    let mut lost = decision_after(vec![raised("D-2"), superseded("D-1", "D-2")]);
    lost.decisions.remove(&"D-2".into());
    assert_eq!(
        why(&lost, &withdraw(Person::User)),
        format!("D-1 is closed: D-2 replaced it. D-1 is the driver's decision. {tail}")
    );
    assert_eq!(
        why(&State::default(), &withdraw(Person::User)),
        "unknown decision D-1: the core has no decision with this id"
    );
}

/// F2-J9: the user and the driver can answer while the decision is held. A
/// judging pass that failed leaves it to the driver.
#[test]
fn an_answer_that_fits_is_not_refused() {
    let options = [option("A", "moderate"), option("B", "easy")];
    let failed = judged(1, "D-1", 1, Agreement::Failed, None::<Rating>);
    let mut state = decision_after(vec![drafted("D-1", 1, &options), failed, needs_it(1)]);
    let held = DecisionState::Held { until: TaskId(9) };
    for decision in state.decisions.values_mut() {
        decision.state = held.clone();
    }

    for by in [Person::User, Person::Driver] {
        for option in ["A", "B"] {
            assert_eq!(state.admit(&answered("D-1", 1, option, by)), Ok(()));
        }
    }
}
