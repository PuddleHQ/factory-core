//! `core decision list`, `next` and `show` as a person sees them (flow 2 §9): the
//! real CLI against a real core. The fixtures are what the terminal shows.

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

use common::page::Page;
use common::{Harness, OPERATOR_TOKEN, REPO, USER_TOKEN};
use events::*;
use fc_domain::decision::{CarriedBy, DecisionSubject, HoldCause, Person, Rating};
use fc_domain::model::{
    BlockedReason, Edge, Footprint, Priority, TaskKind, TaskSource, TaskState, TransitionCause,
    Until,
};
use fc_domain::payload::{
    Agreement, DecisionHeld, DecisionPosted, DecisionRaised, DecisionSteered, Judged, TaskCreated,
    TaskStateChanged, TickClock, TickTrigger,
};
use fc_domain::{AttemptRef, EventBody, JobId, TaskId, Timestamp, knobs};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

const FOR_THE_USER: &str = include_str!("fixtures/decision-for-the-user.txt");
const FOR_THE_DRIVER: &str = include_str!("fixtures/decision-for-the-driver.txt");
const SUSPENDED: &str = include_str!("fixtures/decision-suspended.txt");
const RULED: &str = include_str!("fixtures/decision-ruled.txt");
const HELD: &str = include_str!("fixtures/decision-held.txt");
const LIST: &str = include_str!("fixtures/decision-list.txt");
/// The tests of the page read these too, so the two sides agree on them.
const PAGE_LIST: &str = include_str!("../../../web/test/fixtures/list.json");
const PAGE_DECISION: &str = include_str!("../../../web/test/fixtures/decision.json");

fn at(job: u64, attempt: u32) -> AttemptRef {
    AttemptRef {
        job_id: JobId(job),
        attempt,
    }
}

/// The clock of the log, in minutes after 2026-12-24T09:00:00Z.
fn clock(minutes: i64) -> EventBody {
    EventBody::TickClock(TickClock {
        tick_no: minutes.unsigned_abs() + 1,
        now: Timestamp(1_798_102_800_000 + minutes * 60_000),
        trigger: TickTrigger::Input,
    })
}

fn task(n: u64, title: &str, needs: &[&str], deps: &[u64]) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(n),
        repo: REPO.into(),
        title: title.into(),
        text: "do it".into(),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint {
            files: vec![format!("src/{n}.rs")],
            area: String::new(),
        },
        required_tags: ["linux".to_owned()].into(),
        deps: deps
            .iter()
            .map(|dep| Edge {
                task_id: TaskId(*dep),
                until: Until::Done,
            })
            .collect(),
        needs: needs.iter().map(|id| (*id).into()).collect(),
        source: TaskSource::Cli,
        fix_of: None,
        rulings: Vec::new(),
    })
}

fn asked(id: &str, about: u64, question: &str, context: &str) -> EventBody {
    EventBody::DecisionRaised(DecisionRaised {
        subject: Some(DecisionSubject::Task {
            task_id: TaskId(about),
        }),
        question: words(question),
        context: words(context),
        ..events::question(id)
    })
}

struct Choice<'a> {
    id: &'a str,
    title: &'a str,
    summary: &'a str,
    days: f64,
    grade: &'a str,
    why: &'a str,
    class: Option<&'a str>,
    rows: &'a [&'a str],
}

impl Choice<'_> {
    fn json(&self) -> Value {
        let row = |(n, name): (usize, &&str)| {
            json!({
                "key": format!("r{n}"), "name": name, "text": "do it",
                "footprint": {"files": ["src/export.rs"], "area": ""},
                "deps": [], "goal": "maintenance",
            })
        };
        let rows: Vec<Value> = self.rows.iter().enumerate().map(row).collect();
        json!({
            "id": self.id, "title": self.title, "summary": self.summary,
            "effort_days": self.days, "reversibility": self.grade, "why": self.why,
            "irreversible_class": self.class, "rows": rows,
        })
    }
}

/// Draft 1, which recommends the first of `options`.
fn draft(id: &str, job: u64, question: &str, why: &str, options: &[Choice<'_>]) -> EventBody {
    let entry = json!({
        "question": question, "recommended": options[0].id, "recommendation_why": why,
        "options": options.iter().map(Choice::json).collect::<Vec<_>>(),
        "undo_plan": {"files": ["src/export.rs"], "prs": [], "rows": []},
        "priority": if id == "D-3" { "P0" } else { "P1" },
        "detail_md": "## Where\nThe writer is in `src/export.rs`.",
    });
    EventBody::DecisionPosted(DecisionPosted {
        decision_id: id.into(),
        draft_no: 1,
        job_id: JobId(job),
        entry: serde_json::from_value(entry).unwrap(),
    })
}

/// D-1 is the user's, D-2 the driver's, and D-3 has a default that a mark
/// suspended.
fn three_questions() -> Vec<EventBody> {
    [of_the_user(), of_the_driver(), suspended()].concat()
}

fn of_the_user() -> Vec<EventBody> {
    vec![
        clock(0),
        task(1, "Export the monthly report", &[], &[]),
        task(4, "Clean up old uploads", &[], &[]),
        asked(
            "D-1",
            1,
            "Which file format should the export have?",
            "The task says \"a file that people can open\". It does not say in what.",
        ),
        task(2, "Add an export button", &["D-1"], &[]),
        task(3, "Export the yearly report", &["D-1"], &[]),
        task(5, "Explain the export in the manual", &[], &[2]),
        EventBody::TaskStateChanged(TaskStateChanged {
            task_id: TaskId(3),
            from: TaskState::QUEUED,
            to: TaskState::Blocked {
                reason: BlockedReason::Redesign,
            },
            cause: TransitionCause::RelaunchCap,
        }),
        clock(12),
        draft(
            "D-1",
            20,
            "Which file format should people get when they export a report?",
            "Most people open a report in a spreadsheet, and this is the format that every \
             spreadsheet opens.",
            &[
                Choice {
                    id: "A",
                    title: "A plain table (CSV)",
                    summary: "Every spreadsheet opens it. Colours and charts are lost.",
                    days: 0.5,
                    grade: "fundamental",
                    why: "People build their own sheets on the format, and those break when it \
                          changes.",
                    class: None,
                    rows: &["Write reports as a plain table"],
                },
                Choice {
                    id: "B",
                    title: "A finished page (PDF)",
                    summary: "It looks the same everywhere. Nobody can calculate with it.",
                    days: 2.0,
                    grade: "moderate",
                    why: "The page layout has to be built, and taken out again.",
                    class: None,
                    rows: &[],
                },
            ],
        ),
    ]
}

fn of_the_driver() -> Vec<EventBody> {
    let mut log = vec![
        clock(20),
        asked("D-2", 4, "How long do we keep uploads?", ""),
        clock(31),
        draft(
            "D-2",
            21,
            "After how many days may an upload that nobody opened go to the archive?",
            "It frees most of the space, and nobody asked for an older one so far.",
            &[
                Choice {
                    id: "30-days",
                    title: "After 30 days",
                    summary: "The archive gets 80 percent of the files.",
                    days: 1.0,
                    grade: "moderate",
                    why: "The files have to be moved back.",
                    class: None,
                    rows: &["Move old uploads to the archive"],
                },
                Choice {
                    id: "never",
                    title: "Never",
                    summary: "Nothing changes, and the disk is full in about a year.",
                    days: 0.0,
                    grade: "easy",
                    why: "Nothing is done.",
                    class: None,
                    rows: &[],
                },
            ],
        ),
        clock(40),
    ];
    let EventBody::JudgmentRecorded(mut judgment) =
        judged(1, "D-2", 1, Agreement::Disagree, Some(Rating::Moderate))
    else {
        unreachable!()
    };
    if let Judged::DecisionDefault { reason, .. } = &mut judgment.judged {
        *reason = words("Three support requests this year asked for an upload of 60 days old.");
    }
    log.push(EventBody::JudgmentRecorded(judgment));
    log
}

const OWNERS: Choice<'_> = Choice {
    id: "A",
    title: "Only the owners",
    summary: "Each owner gets one mail a month.",
    days: 0.5,
    grade: "easy",
    why: "It is one setting.",
    class: None,
    rows: &["Send each owner one mail a month"],
};
const EVERYBODY: Choice<'_> = Choice {
    id: "B",
    title: "Everybody",
    summary: "Every member gets one mail a month.",
    days: 0.5,
    grade: "easy",
    why: "It is one setting.",
    class: None,
    rows: &[],
};

fn suspended() -> Vec<EventBody> {
    vec![
        clock(50),
        asked("D-3", 1, "Who gets the monthly report?", ""),
        task(6, "Send the monthly report", &["D-3"], &[]),
        clock(55),
        draft(
            "D-3",
            22,
            "Who gets the monthly report by mail?",
            "They asked for it.",
            &[OWNERS, EVERYBODY],
        ),
        defaulted("D-3", 1, "A"),
        clock(75),
        EventBody::DecisionMarkedIrreversible(marked(
            "D-3",
            "A mail that was sent cannot be taken back.",
            Person::Driver,
        )),
    ]
}

/// Option A of D-3 started T-7 before the mark, and draft 2 recommends B.
fn ruled() -> Vec<EventBody> {
    let why = "The members asked for it too.";
    let second = draft(
        "D-3",
        23,
        "Who gets the monthly report by mail?",
        why,
        &[EVERYBODY, OWNERS],
    );
    let EventBody::DecisionPosted(second) = second else {
        unreachable!()
    };
    let tasks = vec![TaskId(7)];
    let mut log = [clock(0), task(1, "Export the monthly report", &[], &[])].to_vec();
    log.extend(suspended());
    log.extend([
        task(7, "Send each owner one mail a month", &[], &[]),
        carried("D-3", 1, "A", CarriedBy::Tasks { tasks }),
        clock(80),
        redraft("D-3"),
        clock(90),
        EventBody::DecisionPosted(DecisionPosted {
            draft_no: 2,
            ..second
        }),
    ]);
    log
}

async fn core_on(log: &[EventBody]) -> Harness {
    let mut core = Harness::new().await;
    core.db.append(log).await;
    core.start(None).await;
    core
}

#[tokio::test]
async fn a_person_reads_the_questions_that_wait_and_what_each_one_is_about() {
    let core = core_on(&three_questions()).await;
    let user = async |args: &[&str]| core.cli_with("user.token", args).await.unwrap();

    let pages = [
        user(&["decision", "next", "--for", "user"]).await,
        core.cli(&["decision", "next", "--for", "driver"])
            .await
            .unwrap(),
        user(&["decision", "show", "D-3"]).await,
        user(&["decision", "list"]).await,
    ];

    assert_eq!(pages, [FOR_THE_USER, FOR_THE_DRIVER, SUSPENDED, LIST]);
}

#[tokio::test]
async fn the_status_counts_the_questions_that_wait_for_a_person() {
    let status = async |log: &[EventBody]| {
        let core = core_on(log).await;
        core.cli(&["status"]).await.unwrap()
    };
    let line = "3 questions wait for a person: `core decision next` shows the first";

    assert_eq!(status(&three_questions()).await.lines().nth(1), Some(line));
    assert!(!status(&[]).await.contains("for a person"));
}

/// The option that is recommended is not the one that can be answered.
#[tokio::test]
async fn a_person_reads_that_only_the_applied_option_can_be_chosen_now() {
    let core = core_on(&ruled()).await;
    let page = core.cli_with("user.token", &["decision", "show", "D-3"]);
    assert_eq!(page.await.unwrap(), RULED);
}

/// The page tells who can run its commands, so it depends on the token.
#[tokio::test]
async fn the_page_of_one_decision_is_written_for_the_token_that_reads_it() {
    let core = core_on(&three_questions()).await;
    let answers = "    core decision answer D-1 --draft 1 --option A\n    core decision answer D-1 \
                   --draft 1 --option B\n";
    let own = format!("\nAn answer is final.\nTo answer, run one of these:\n{answers}");
    let of_the_user = format!(
        "\nAn answer is final.\nOnly the user can choose options A, B.\nWith the user's own token, run \
         one of these:\n{answers}"
    );
    for line in [
        &["decision", "show", "D-1"][..],
        &["decision", "next"],
        &["decision", "next", "--for", "user"],
    ] {
        let for_the_user = core.cli_with("user.token", line).await.unwrap();
        let for_the_driver = core.cli_with("operator.token", line).await.unwrap();

        assert!(for_the_user.contains(&own), "{for_the_user}");
        assert!(for_the_driver.contains(&of_the_user), "{for_the_driver}");
        assert!(
            !for_the_driver.contains("To answer, run"),
            "{for_the_driver}"
        );
    }
}

#[tokio::test]
async fn the_flags_of_the_list_choose_its_order_and_its_start() {
    let mut log = three_questions();
    log.push(asked("D-4", 1, "In which language?", ""));
    let core = core_on(&log).await;
    let ids = async |flags: &[&str]| -> Vec<String> {
        let list = core.cli(&[&["decision", "list"], flags].concat()).await;
        let list = list.unwrap();
        let heads = list.lines().filter(|line| line.contains(". Decision "));
        heads.map(str::to_owned).collect()
    };
    let [first, second, third] = ["1. Decision D-1", "2. Decision D-3", "3. Decision D-2"];

    assert_eq!(ids(&[]).await, [first, second, third]);
    assert_eq!(ids(&["--skip", "1"]).await, [second, third]);
    assert_eq!(
        ids(&["--all"]).await,
        [first, second, third, "4. Decision D-4"]
    );
    assert_eq!(
        ids(&["--sort", "priority"]).await,
        ["1. Decision D-3", "2. Decision D-1", "3. Decision D-2"]
    );
    let next = core.cli(&["decision", "next", "--sort", "priority"]).await;
    assert!(
        next.unwrap()
            .starts_with("Decision D-3 asks, as the first of 3 ")
    );
}

/// D-2, for which the driver proposed something else that T-8 looks into.
fn steered() -> Vec<EventBody> {
    let mut log = three_questions();
    let EventBody::TaskCreated(row) = task(8, "Look into a proposal for decision D-2", &[], &[])
    else {
        unreachable!()
    };
    let source = TaskSource::Steer {
        decision_id: "D-2".into(),
    };
    log.extend([
        clock(95),
        EventBody::DecisionSteered(DecisionSteered {
            decision_id: "D-2".into(),
            proposal: words("Could we pack the old uploads instead, and delete nothing?"),
            by: Person::Driver,
        }),
        EventBody::TaskCreated(TaskCreated {
            kind: TaskKind::Research,
            source,
            ..row
        }),
        EventBody::DecisionHeld(DecisionHeld {
            decision_id: "D-2".into(),
            until: TaskId(8),
            cause: HoldCause::Steered,
        }),
    ]);
    log
}

#[tokio::test]
async fn a_person_reads_what_a_held_decision_waits_for_and_how_to_go_on() {
    let core = core_on(&steered()).await;

    let page = core.cli(&["decision", "show", "D-2"]).await.unwrap();
    assert_eq!(page, HELD);

    // Each command that the page names works.
    let queue = core.cli(&["queue"]).await.unwrap();
    assert!(queue.contains("T-8"), "{queue}");
    let drop = ["task", "drop", "T-8", "--reason", "no longer needed"];
    core.cli(&drop).await.unwrap();
    let page = core.cli(&["decision", "show", "D-2"]).await.unwrap();
    let page = page.replace('\n', " ");
    assert!(
        page.contains(
            "D-2 waited for T-8 first, which ended without its work. So D-2 is open again, with no \
             new draft. Nobody looked into the proposal."
        ),
        "{page}"
    );
}

/// The commands as a person types them, and what the terminal shows.
#[tokio::test]
async fn a_person_steers_one_decision_and_puts_another_one_off() {
    let core = core_on(&three_questions()).await;
    let driver = async |args: &[&str]| core.cli(args).await.unwrap().replace('\n', " ");

    let steered = driver(&["decision", "steer", "D-2", "could we pack them?"]).await;
    let deferred = driver(&["decision", "defer", "D-1", "--until", "T-6"]).await;

    let number = |line: &str| -> String {
        let (_, rest) = line.split_once(" as event ").unwrap();
        rest.chars().take_while(char::is_ascii_digit).collect()
    };
    assert_eq!(
        steered,
        format!(
            "steered D-2 as event {}: T-7 looks into the proposal. D-2 is the driver's decision. It \
             is held until T-7 has ended. To answer it, run `core decision answer D-2 --draft 1 \
             --option <option>` ",
            number(&steered)
        )
    );
    assert!(
        deferred.starts_with(&format!(
            "deferred D-1 until T-6 as event {}. D-1 is the user's decision",
            number(&deferred)
        )),
        "{deferred}"
    );
    assert!(
        deferred.contains("It is held until T-6 has ended."),
        "{deferred}"
    );
    let list = driver(&["decision", "list"]).await;
    assert!(list.contains("held until T-7 ends"), "{list}");
    assert!(list.contains("held until T-6 ends"), "{list}");
}

/// The person copies the line that `next` prints, and the core takes it.
#[tokio::test]
async fn the_printed_command_of_the_first_question_answers_it() {
    let mut core = core_on(&three_questions()).await;
    let next = ["decision", "next", "--for", "user"];
    let page = core.cli_with("user.token", &next).await.unwrap();
    let mut commands = page
        .lines()
        .filter_map(|line| line.trim().strip_prefix("core decision answer "));
    let command = commands.next().unwrap();
    let line: Vec<&str> = ["decision", "answer"]
        .into_iter()
        .chain(command.split(' '))
        .collect();

    let answered = core.cli_with("user.token", &line).await.unwrap();

    assert!(answered.contains("A plain table (CSV)"), "{answered}");
    let page = core.cli_with("user.token", &next).await.unwrap();
    assert!(
        page.starts_with("Decision D-3 asks, as the only question that waits for the user:\n"),
        "{page}"
    );
    let closed = core.cli(&["decision", "show", "D-1"]).await.unwrap();
    assert!(
        closed.contains("D-1 is closed: option \"A\" is its answer.\n"),
        "{closed}"
    );
    assert!(
        closed.contains(" the user answered, and option "),
        "{closed}"
    );

    core.stop().await;
    core.start(None).await;
    let from_the_log = core.cli(&["decision", "show", "D-1"]).await.unwrap();
    assert_eq!(from_the_log, closed);
}

/// What a person sees until a run asks something.
#[tokio::test]
async fn on_a_core_with_no_decision_both_tokens_read_that_no_question_waits() {
    let core = core_on(&[]).await;
    for token in ["user.token", "operator.token"] {
        for command in ["list", "next"] {
            for (whose, said) in [
                (&[][..], "No question waits for an answer.\n"),
                (&["--for", "user"], "No question waits for the user.\n"),
                (&["--for", "driver"], "No question waits for the driver.\n"),
            ] {
                let line = [&["decision", command], whose].concat();
                assert_eq!(core.cli_with(token, &line).await.unwrap(), said);
            }
        }
    }
    for (line, refused) in [
        (
            &["decision", "show", "D-9"][..],
            "unknown decision D-9: the core has no decision with this id",
        ),
        (
            &["decision", "show", "D-9", "--draft", "1"],
            "unknown decision D-9: the core has no decision with this id",
        ),
        (&["decision", "show", "nine"], "nine"),
    ] {
        let error = core.cli(line).await.unwrap_err();
        assert!(error.contains(refused), "{error}");
    }
}

/// The largest page reaches the terminal, and each draft can be read whole.
#[tokio::test]
async fn a_decision_with_many_long_drafts_can_be_read() {
    let mut log = vec![clock(0), asked("D-1", 1, "which store?", "")];
    let details = "a\n".repeat(20_000);
    for draft_no in 1..=40 {
        let EventBody::DecisionPosted(posted) =
            drafted("D-1", draft_no, &[option("A", "easy"), option("B", "easy")])
        else {
            unreachable!()
        };
        let mut entry = serde_json::to_value(&posted.entry).unwrap();
        entry["detail_md"] = json!(details);
        let posted = DecisionPosted {
            entry: serde_json::from_value(entry).unwrap(),
            ..posted
        };
        log.extend([EventBody::DecisionPosted(posted), redraft("D-1")]);
    }
    log.pop();
    let core = core_on(&log).await;

    let page = core.cli(&["decision", "show", "D-1"]).await.unwrap();
    let unwrapped = page.replace('\n', " ");
    let end = " are left out. `core decision show <id> --draft <number>` prints one draft. ";
    assert!(unwrapped.ends_with(end), "{page}");
    let whole = core
        .cli(&["decision", "show", "D-1", "--draft", "1"])
        .await
        .unwrap();
    assert_eq!(whole.matches("\n  | a\n").count(), 10_000);
    assert_eq!(
        whole.lines().filter(|line| *line == "  | a").count(),
        20_000
    );
}

/// F2-J93: a page promises a default only while the core applies one.
#[tokio::test]
async fn the_pages_follow_the_constant_that_holds_the_gate() {
    let options = [option("A", "moderate"), option("B", "easy")];
    let draft = drafted("D-1", 1, &options);
    let core = core_on(&[clock(0), asked("D-1", 1, "which store?", ""), draft]).await;
    let told = if knobs::DEFAULTS_APPLY {
        "the recommended option can apply by itself if the judge of draft 1 agrees"
    } else {
        "nothing is chosen, and D-1 stays open for as long as it takes"
    };

    for command in [&["decision", "next"][..], &["decision", "show", "D-1"]] {
        let page = core.cli(command).await.unwrap().replace('\n', " ");
        assert!(page.contains(told), "{page}");
    }
}

/// The number of the last event moves with every pass of the core, so the fixtures
/// have another one.
fn without_its_place((status, mut read): (u16, Value)) -> Value {
    assert_eq!(status, 200, "{read}");
    assert!(read["at"].as_u64().unwrap() > 0);
    read["at"] = json!(120);
    read
}

#[tokio::test]
async fn the_page_gets_what_the_terminal_prints_in_parts() {
    let page = Page::on(&three_questions()).await;
    let read = async |path: &str| without_its_place(page.get(path, USER_TOKEN).await);
    let expected = |fixture: &str| serde_json::from_str::<Value>(fixture).unwrap();

    let list = read("decisions?for=user").await;
    assert_eq!(list, expected(PAGE_LIST), "{list:#}");
    let decision = read("decisions/D-1").await;
    assert_eq!(decision, expected(PAGE_DECISION), "{decision:#}");

    let ids = async |path: &str| -> Vec<String> {
        let list = read(path).await;
        let listed = list["decisions"].as_array().unwrap().iter();
        listed
            .map(|one| one["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids("decisions").await, ["D-1", "D-3", "D-2"]);
    let by_priority = "decisions?for=user&sort=priority";
    assert_eq!(ids(by_priority).await, ["D-3", "D-1"]);
    assert_eq!(ids("decisions?for=driver").await, ["D-2"]);

    // The driver cannot answer what is the user's.
    let of_the_driver = without_its_place(page.get("decisions/D-1", OPERATOR_TOKEN).await);
    let options = of_the_driver["options"].as_array().unwrap().iter();
    let can: Vec<&Value> = options.map(|option| &option["can_choose"]).collect();
    assert_eq!(can, [&json!(false), &json!(false)]);
}

#[tokio::test]
async fn a_read_that_finds_nothing_says_why() {
    let page = Page::on(&three_questions()).await;
    let refused = [
        (
            "decisions/D-9",
            USER_TOKEN,
            404,
            "unknown decision D-9: the core has no decision with this id",
        ),
        (
            "decisions/9",
            USER_TOKEN,
            400,
            "\"9\" is no id of a decision: write it as D-1",
        ),
        (
            "decisions/%FF",
            USER_TOKEN,
            400,
            "Invalid URL: Invalid UTF-8 in `id`",
        ),
        (
            "decisions?for=me",
            USER_TOKEN,
            400,
            "--for \"me\" is not user or driver",
        ),
        ("decisions", "fco_of_nobody", 401, NOT_SIGNED_IN),
        ("decisions/D-1", "fco_of_nobody", 401, NOT_SIGNED_IN),
        ("changes", "fco_of_nobody", 401, NOT_SIGNED_IN),
    ];
    for (path, token, status, why) in refused {
        let answer = page.get(path, token).await;
        assert_eq!(answer, (status, json!({ "error": why })), "{path} {token}");
    }
}

#[tokio::test]
async fn a_text_that_would_look_like_another_one_shows_what_it_is() {
    let log = [asked("D-1", 1, "Keep it?\u{202e}?on tI", "")];
    let log = [&[clock(0), task(1, "Export", &[], &[])][..], &log].concat();
    let page = Page::on(&log).await;
    let (_, decision) = page.get("decisions/D-1", USER_TOKEN).await;
    let shown = json!([{ "text": "Keep it?\\u{202e}?on tI", "quoted": true }]);
    assert_eq!(decision["question"], shown);
}

/// Asks for the changes as a page does, and reads the first line of the answer.
async fn follow(page: &Page, token: &str) -> (String, BufReader<TcpStream>) {
    let mut socket = page.connect().await;
    let request = format!(
        "GET /api/changes HTTP/1.1\r\nHost: {}\r\n{}\r\nConnection: close\r\n\r\n",
        page.address,
        page.bearer(token)
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut stream = BufReader::new(socket);
    let mut status = String::new();
    stream.read_line(&mut status).await.unwrap();
    (status, stream)
}
const NOT_SIGNED_IN: &str =
    "you are not signed in any more. `core page` prints a link that signs you in";

/// Reads the stream up to the next number.
async fn next_change(stream: &mut BufReader<TcpStream>) -> u64 {
    let read = async {
        loop {
            let mut line = String::new();
            assert_ne!(stream.read_line(&mut line).await.unwrap(), 0, "it ended");
            if let Some(number) = line.strip_prefix("data: ") {
                return number.trim().parse().unwrap();
            }
        }
    };
    let within = tokio::time::timeout(Duration::from_secs(60), read);
    within.await.expect("a change")
}

#[tokio::test]
async fn the_page_hears_of_each_change() {
    let page = Page::on(&three_questions()).await;
    let (_, mut stream) = follow(&page, USER_TOKEN).await;
    assert!(next_change(&mut stream).await > 0);

    let answer = json!({"key": "k1", "draft_no": 1, "option_id": "B"});
    let (status, recorded) = page.post("decisions/D-1/answer", USER_TOKEN, &answer).await;
    assert_eq!(status, 200, "{recorded}");
    let seq = recorded["event_seq"].as_u64().unwrap();
    while next_change(&mut stream).await < seq {}

    // The next link ends the session, and the first change after it ends the stream.
    page.link("user.token").await;
    let answer = json!({"key": "k2", "reason": "it sets the direction"});
    let marked = "decisions/D-2/mark-fundamental";
    assert_eq!(page.post(marked, OPERATOR_TOKEN, &answer).await.0, 200);
    let mut rest = String::new();
    let end = tokio::io::AsyncReadExt::read_to_string(&mut stream, &mut rest);
    let within = tokio::time::timeout(Duration::from_secs(60), end);
    within.await.expect("the end of the stream").unwrap();
}

/// The page reads again when the stream is ahead of what it shows, so a read that says more
/// than it has would hide a change.
#[tokio::test]
async fn a_read_says_which_event_is_the_last_one_in_it() {
    let page = Page::on(&three_questions()).await;
    for path in ["decisions", "decisions/D-1"] {
        let (_, mut stream) = follow(&page, USER_TOKEN).await;
        let before = next_change(&mut stream).await;
        let (_, read) = page.get(path, USER_TOKEN).await;
        let (_, mut stream) = follow(&page, USER_TOKEN).await;
        let after = next_change(&mut stream).await;
        let at = read["at"].as_u64().unwrap();
        assert!((before..=after).contains(&at), "{before} {at} {after}");
    }
}

#[tokio::test]
async fn a_person_can_follow_the_changes_in_four_pages() {
    let page = Page::start().await;
    let mut open = Vec::new();
    for token in [USER_TOKEN; 4].into_iter().chain([OPERATOR_TOKEN; 4]) {
        let (status, stream) = follow(&page, token).await;
        assert_eq!(status, "HTTP/1.1 200 OK\r\n");
        open.push(stream);
    }
    let why = json!({ "error": "4 pages follow the changes already, so close one of them" });
    for token in [USER_TOKEN, OPERATOR_TOKEN] {
        assert_eq!(page.get("changes", token).await, (429, why.clone()));
        // The rest of the page still works.
        assert_eq!(page.get("me", token).await.0, 200);
    }
    // The first of these is the user's.
    open.swap_remove(0);
    while follow(&page, USER_TOKEN).await.0 != "HTTP/1.1 200 OK\r\n" {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(page.get("changes", OPERATOR_TOKEN).await, (429, why));

    // A new session does not wait for the streams of the last one to end.
    let (_, code) = page.link("operator.token").await;
    let (_, opened) = page.sign_in(&code).await;
    let (status, _) = follow(&page, opened["session"].as_str().unwrap()).await;
    assert_eq!(status, "HTTP/1.1 200 OK\r\n");
}
