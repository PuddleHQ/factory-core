//! The commands of a person over the page door (flow 2 §8), with a real core. The
//! rules are those of the CLI: `decisions.rs` tests them, and here each command
//! arrives whole, from the right person, and with the words of the core.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
#[expect(dead_code, reason = "each test binary uses part of this shared module")]
#[path = "../../fc-domain/tests/common/decisions.rs"]
mod events;

use common::page::{Page, bearer};
use common::{OPERATOR_TOKEN, REPO, USER_TOKEN};
use events::*;
use fc_domain::decision::Person;
use fc_domain::model::{Footprint, Priority, TaskKind, TaskSource};
use fc_domain::payload::{
    DecisionAnswered, DecisionDeferred, DecisionRedraft, DecisionSteered, DecisionWithdrawn,
    JudgmentFlagged, TaskCreated,
};
use fc_domain::{Actor, AttemptRef, DecisionId, EventBody, JobId, JudgmentId, TaskId};
use serde_json::{Value, json};

fn at(job: u64, attempt: u32) -> AttemptRef {
    AttemptRef {
        job_id: JobId(job),
        attempt,
    }
}

/// T-1, and D-1 to D-7. Each decision offers A and B, and waits for the driver.
fn log() -> Vec<EventBody> {
    let mut log = vec![EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(1),
        repo: REPO.into(),
        title: "store the reports".into(),
        text: "do it".into(),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint {
            files: vec!["src/a.rs".into()],
            area: String::new(),
        },
        required_tags: ["linux".to_owned()].into(),
        deps: Vec::new(),
        needs: Vec::new(),
        source: TaskSource::Cli,
        fix_of: None,
        rulings: Vec::new(),
        covers: vec![],
        fault_of: None,
    })];
    for n in 1..=7 {
        let id = format!("D-{n}");
        log.push(raised(&id));
        log.extend(left_open(n, &id));
    }
    log
}

async fn page() -> Page {
    let page = Page::on(&log()).await;
    let add = ["repo", "add", REPO, "--integration-branch", "master"];
    page.core.cli(&add).await.unwrap();
    page
}

fn goes_on(task: &str, decision: &str) -> String {
    format!(
        "{task} still looks into the proposal for {decision}, and nobody waits for that any more. \
         To end it, run `core task drop {task} --reason <why>`"
    )
}

/// An address, a command without its key, the event, and what else the reply says.
type Case = (&'static str, Value, EventBody, Value);

/// Every command, in an order that gives the answer and the withdrawal a task that still
/// looks into a proposal.
fn commands(by: Person) -> [Case; 10] {
    let id = |n: u64| DecisionId::from(format!("D-{n}").as_str());
    let text = "why not X?";
    let steered = |n: u64| {
        EventBody::DecisionSteered(DecisionSteered {
            decision_id: id(n),
            proposal: words(text),
            by,
        })
    };
    let answered = |n: u64, note: Option<&str>| {
        EventBody::DecisionAnswered(DecisionAnswered {
            decision_id: id(n),
            draft_no: 1,
            option_id: "B".into(),
            note: note.map(words),
            by,
        })
    };
    [
        (
            "decisions/D-1/answer",
            json!({"draft_no": 1, "option_id": "B", "note": "keep it small"}),
            answered(1, Some("keep it small")),
            json!({"option": "\"a title\"", "goes_on": ""}),
        ),
        (
            "decisions/D-2/steer",
            json!({ "proposal": text }),
            steered(2),
            json!({"task_id": "T-2"}),
        ),
        (
            "decisions/D-2/withdraw",
            json!({ "reason": text }),
            EventBody::DecisionWithdrawn(DecisionWithdrawn {
                decision_id: id(2),
                reason: words(text),
                by,
            }),
            json!({ "goes_on": goes_on("T-2", "D-2") }),
        ),
        (
            "decisions/D-3/steer",
            json!({ "proposal": text }),
            steered(3),
            json!({"task_id": "T-3"}),
        ),
        (
            "decisions/D-3/answer",
            json!({"draft_no": 1, "option_id": "B"}),
            answered(3, None),
            json!({ "option": "\"a title\"", "goes_on": goes_on("T-3", "D-3") }),
        ),
        (
            "decisions/D-4/defer",
            json!({"until": "T-1"}),
            EventBody::DecisionDeferred(DecisionDeferred {
                decision_id: id(4),
                until: TaskId(1),
                by,
            }),
            json!({}),
        ),
        (
            "decisions/D-5/mark-fundamental",
            json!({ "reason": text }),
            EventBody::DecisionMarkedFundamental(marked("D-5", text, by)),
            json!({}),
        ),
        (
            "decisions/D-6/mark-irreversible",
            json!({ "reason": text }),
            EventBody::DecisionMarkedIrreversible(marked("D-6", text, by)),
            json!({}),
        ),
        (
            "decisions/D-7/redraft",
            json!({}),
            EventBody::DecisionRedraftRequested(DecisionRedraft {
                decision_id: id(7),
                by,
            }),
            json!({"draft_no": 2}),
        ),
        (
            "judgments/V-1/flag",
            json!({ "reason": text }),
            EventBody::JudgmentFlagged(JudgmentFlagged {
                judgment_id: JudgmentId(1),
                reason: words(text),
                by,
            }),
            json!({}),
        ),
    ]
}

#[tokio::test]
async fn each_command_is_recorded_once_as_the_person_gave_it() {
    let people = [
        (Person::User, Actor::User, USER_TOKEN),
        (Person::Driver, Actor::Driver, OPERATOR_TOKEN),
    ];
    for (by, actor, token) in people {
        let page = page().await;
        for (n, (path, mut command, recorded, more)) in commands(by).into_iter().enumerate() {
            command["key"] = json!(format!("k{n}"));
            // Whose it is comes from the token alone.
            let mut signed = command.clone();
            signed["by"] = json!("user");
            let (status, refusal) = page.post(path, token, &signed).await;
            let said = refusal["error"].as_str().unwrap();
            assert_eq!(status, 400, "{path}: {said}");
            assert!(said.starts_with("unknown field `by`"), "{path}: {said}");

            let first = page.post(path, token, &command).await;
            let again = page.post(path, token, &command).await;

            let events = page.core.events().await;
            let key = format!("op/k{n}");
            let mut events = events.iter();
            let event = events.find(|event| event.idem_key.as_deref() == Some(&key));
            let event = event.unwrap_or_else(|| panic!("{path}: {first:?}"));
            assert_eq!((&event.actor, &event.body), (&actor, &recorded));
            for ((status, mut reply), duplicate) in [(first, false), (again, true)] {
                // The drafter gets the number of its event, which other passes move.
                if path.ends_with("redraft") {
                    let job = reply.as_object_mut().unwrap().remove("job_id").unwrap();
                    assert!(job.as_str().unwrap().starts_with("J-"), "{job}");
                }
                let mut expected = json!({"event_seq": event.seq, "duplicate": duplicate});
                let more = more.as_object().unwrap().clone();
                expected.as_object_mut().unwrap().extend(more);
                assert_eq!((status, reply), (200, expected), "{path}");
            }
        }
    }
}

/// A person who answered in the terminal and presses the button too.
#[tokio::test]
async fn both_doors_know_the_same_keys_and_say_the_same() {
    let page = page().await;
    let answer = json!({"key": "k1", "draft_no": 1, "option_id": "B"});
    let (status, first) = page.post("decisions/D-1/answer", USER_TOKEN, &answer).await;
    assert_eq!((status, &first["duplicate"]), (200, &json!(false)));
    let line = ["--idem-key", "k1", "decision", "answer", "D-1"];
    let line = [&line[..], &["--draft", "1", "--option", "B"]].concat();
    let again = page.core.cli_with("user.token", &line).await.unwrap();
    let seq = &first["event_seq"];
    assert!(
        again.starts_with(&format!("answered D-1 as event {seq} (")),
        "{again}"
    );

    let other = json!({"key": "k2", "draft_no": 1, "option_id": "A"});
    let (status, refusal) = page.post("decisions/D-1/answer", USER_TOKEN, &other).await;
    let line = ["decision", "answer", "D-1", "--draft", "1", "--option", "A"];
    let by_cli = page.core.cli_with("user.token", &line).await.unwrap_err();
    let said = refusal["error"].as_str().unwrap();
    assert_eq!(status, 409);
    assert!(said.starts_with("D-1 is closed: "), "{said}");
    assert!(by_cli.ends_with(&format!("message: {said:?}")), "{by_cli}");
}

#[tokio::test]
async fn the_driver_cannot_answer_for_the_user() {
    let page = page().await;
    let mark = json!({"key": "k1", "reason": "it sets the direction"});
    let marked = page
        .post("decisions/D-1/mark-fundamental", OPERATOR_TOKEN, &mark)
        .await;
    assert_eq!(marked.0, 200);
    let answer = json!({"key": "k2", "draft_no": 1, "option_id": "B"});
    let (status, refusal) = page
        .post("decisions/D-1/answer", OPERATOR_TOKEN, &answer)
        .await;
    assert_eq!(status, 409);
    let said = refusal["error"].as_str().unwrap();
    let whose = "D-1 is the user's decision, because it sets the direction (fundamental), so the \
                 driver cannot";
    assert!(said.starts_with(whose), "{said}");
    // It recorded nothing, so the key is still free.
    let (status, _) = page.post("decisions/D-1/answer", USER_TOKEN, &answer).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn a_command_that_is_not_whole_is_refused_and_records_nothing() {
    let page = page().await;
    let path = "decisions/D-1/answer";
    let whole = json!({"key": "k1", "draft_no": 1, "option_id": "B"});
    let error = |why: &str| json!({ "error": why });
    let refused: [(&str, &str, Value, u16, Value); 8] = [
        (
            path,
            "fco_of_nobody",
            whole.clone(),
            401,
            error("unknown operator token"),
        ),
        (
            path,
            USER_TOKEN,
            json!({"key": "k1", "option_id": "B"}),
            400,
            error("missing field `draft_no` at line 1 column 28"),
        ),
        (
            path,
            USER_TOKEN,
            json!({"by": "user", "key": "k1", "draft_no": 1, "option_id": "B"}),
            400,
            error(
                "unknown field `by`, expected one of `key`, `draft_no`, `option_id`, `note` at \
                 line 1 column 5",
            ),
        ),
        // The same fields in their order.
        (
            path,
            USER_TOKEN,
            json!(["k1", 1, "B", ""]),
            400,
            error("a command is a JSON object"),
        ),
        (
            "decisions/%FF/answer",
            USER_TOKEN,
            whole.clone(),
            400,
            error("Invalid URL: Invalid UTF-8 in `id`"),
        ),
        (
            "decisions/D-01/answer",
            USER_TOKEN,
            whole.clone(),
            400,
            error("\"D-01\" is no id of a decision: write it as D-1"),
        ),
        (
            path,
            USER_TOKEN,
            json!({"key": "", "draft_no": 1, "option_id": "B"}),
            400,
            error("an idempotency key is required"),
        ),
        (
            path,
            USER_TOKEN,
            json!({"key": "k1", "draft_no": 1, "option_id": "B", "note": "x".repeat(65_536)}),
            400,
            error("a command has at most 65536 bytes"),
        ),
    ];
    for (path, token, command, status, why) in refused {
        let answer = page.post(path, token, &command).await;
        assert_eq!(answer, (status, why), "{path} {token}");
    }

    // The types that a form of another page can send.
    for kind in ["Content-Type: text/plain", "X-No-Type: 1"] {
        let answer = page
            .command(path, USER_TOKEN, kind, &whole.to_string())
            .await;
        let why = r#"{"error":"a command is application/json"}"#;
        assert_eq!(answer.seen(), (400, "application/json", why), "{kind}");
    }

    // The rest of it never comes.
    let headers = [
        &format!("Origin: http://{}", page.address),
        &bearer(USER_TOKEN),
        "Content-Type: application/json",
        "Content-Length: 100",
    ];
    let answer = page.own(&format!("POST /api/{path}"), &headers).await;
    let late = r#"{"error":"the command did not come in within 10 seconds"}"#;
    assert_eq!(answer.seen(), (400, "application/json", late));

    let now = page.core.events().await;
    let answered = now
        .iter()
        .any(|event| matches!(event.body, EventBody::DecisionAnswered(_)));
    assert!(!answered);
}
