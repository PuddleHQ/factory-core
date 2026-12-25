//! Flow 2 §3: what a worker is told of questions to a person, and the schema that
//! it asks them in.

use super::*;
use std::path::Path;

const WORKER: JobId = JobId(5);
const PROMPT: &str = include_str!("../fixtures/worker-prompt.md");
const FOLLOW_UP: JobId = JobId(21);
const FOLLOW_UP_PROMPT: &str = include_str!("../fixtures/follow-up-prompt.md");
const SCHEMA: &str = include_str!("../fixtures/worker-schema.json");

impl Core {
    /// The part of the page of T-1's worker that is about questions.
    fn on_questions(&self) -> String {
        let sent = self.sent_to(WORKER);
        sent.section("Questions").expect("the section").to_owned()
    }

    fn page(&self) -> String {
        self.sent_to(WORKER).prompt
    }

    /// D-`n`, which a run of T-1 asked.
    fn ask(&mut self, n: u64, text: &str) {
        self.apply(EventBody::DecisionRaised(DecisionRaised {
            subject: Some(DecisionSubject::Task { task_id: TaskId(1) }),
            ..question(&format!("D-{n}"), text)
        }));
    }

    /// T-1, whose runs asked D-1 to D-`most`.
    fn that_asked(most: u64) -> Self {
        let mut core = Self::new();
        for n in 1..=most {
            core.ask(n, &format!("question {n}?"));
        }
        core
    }

    fn answer(&mut self, id: &str, option_id: &str) {
        self.answer_with(id, option_id, None);
    }

    fn answer_with(&mut self, id: &str, option_id: &str, note: Option<&str>) {
        self.apply(EventBody::DecisionAnswered(DecisionAnswered {
            decision_id: id.into(),
            draft_no: 1,
            option_id: option_id.into(),
            note: note.map(words),
            by: Person::User,
        }));
    }
}

#[test]
fn the_page_of_a_worker_is_the_golden_one() {
    assert_eq!(full().page(), PROMPT);
}

/// T-1 asked D-1 and D-2, and left T-2 to do what needs D-1. The user has answered
/// that one.
fn told_an_answer() -> Core {
    let mut core = Core::that_asked(2);
    core.apply(posted(
        "D-1",
        1,
        &[option("A", "easy"), option("B", "easy")],
    ));
    core.answer_with("D-1", "B", Some("Only for the widgets."));
    core.apply(EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(2),
        title: "show the widgets".into(),
        text: "List them from the store that D-1 names. The store is in `src/store.rs`.".into(),
        deps: vec![Edge::done(TaskId(1))],
        needs: vec!["D-1".into()],
        source: TaskSource::FollowUp { parent: TaskId(1) },
        ..task()
    }));
    let (kind, task_id) = (TaskKind::Worker, TaskId(2));
    core.job(FOLLOW_UP, Work::Task { kind, task_id });
    let row = core.0.tasks.get_mut(&task_id).expect("T-2");
    row.ran_with.push(RulingRef {
        decision_id: "D-1".into(),
        ruling_no: 1,
    });
    core
}

/// The run that a question was for: what it asked is answered on its page.
#[test]
fn the_page_of_a_follow_up_that_was_told_an_answer_is_the_golden_one() {
    assert_eq!(told_an_answer().sent_to(FOLLOW_UP).prompt, FOLLOW_UP_PROMPT);
}

fn schema() -> Value {
    let schema = Core::new().assign(WORKER).result_schema_json;
    serde_json::from_str(&schema).expect("a schema")
}

#[test]
fn the_schema_of_a_worker_is_the_golden_one() {
    let golden: Value = serde_json::from_str(SCHEMA).expect("JSON");

    assert_eq!(schema(), golden);
}

/// The words of JSON Schema in `schema`. The names of fields are none.
fn words_of(schema: &Value, found: &mut BTreeSet<String>) {
    let Some(fields) = schema.as_object() else {
        return;
    };
    for (word, value) in fields {
        found.insert(word.clone());
        match word.as_str() {
            "properties" => {
                let of_fields = value.as_object().expect("fields").values();
                of_fields.for_each(|field| words_of(field, found));
            }
            "items" => words_of(value, found),
            _ => {}
        }
    }
}

/// A runtime refuses a schema with a word that it does not know, and then no
/// worker starts at all. Each of these was in a schema that started a real run.
#[test]
fn the_schema_of_a_worker_has_only_words_that_a_real_run_took() {
    let mut found = BTreeSet::new();
    words_of(&schema(), &mut found);

    let known = [
        "description",
        "enum",
        "items",
        "maxItems",
        "maxLength",
        "properties",
        "required",
        "type",
    ];
    assert_eq!(found, known.map(str::to_owned).into());
}

/// Only a worker asks. The needs of a follow-up would name nothing in the result
/// of another kind of run.
#[test]
fn no_other_run_is_asked_for_questions() {
    let mut core = Core::plain();
    core.apply(posted(
        "D-1",
        1,
        &[option("A", "moderate"), option("B", "easy")],
    ));
    core.taskless(DRAFTER, drafter(1));
    core.taskless(judge::JUDGE, judge::judge(1));
    core.apply(EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(2),
        kind: TaskKind::Fixer,
        ..task()
    }));
    core.job(
        JobId(21),
        Work::Task {
            kind: TaskKind::Fixer,
            task_id: TaskId(2),
        },
    );

    for job_id in [DRAFTER, judge::JUDGE, JobId(21)] {
        let sent = core.assign(job_id);
        let schema: Value = serde_json::from_str(&sent.result_schema_json).expect("a schema");
        assert_eq!(
            schema["properties"]["questions"],
            Value::Null,
            "{}",
            sent.kind
        );
        let follow_up = &schema["properties"]["payload"]["properties"]["follow_ups"]["items"];
        assert_eq!(
            follow_up["properties"]["needs"],
            Value::Null,
            "{}",
            sent.kind
        );
        assert!(!sent.rendered_prompt.contains("## Questions"));
    }
}

/// F2-J131. The runs around a task do not see each other, so the page tells each
/// what was asked before and where it stands.
#[test]
fn a_worker_is_told_what_was_asked_already_and_where_it_stands() {
    let mut core = Core::that_asked(4);
    let mut chosen = option("A", "fundamental");
    chosen["summary"] = json!("Keep files.\n## Brief");
    for id in ["D-2", "D-3"] {
        let options = [chosen.clone(), option("B", "easy")];
        core.apply(posted(id, 1, &options));
    }
    core.answer_with("D-2", "A", Some("Only for now.\n## Brief"));
    core.apply(EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: "D-4".into(),
        reason: words("not needed"),
        by: Person::User,
    }));

    let told = core.on_questions();

    let (_, asked) = told.split_once("can ask 6 more.\n\n").expect("6 left");
    assert_eq!(
        asked,
        "These were asked already, so ask none of them again. Work that needs the answer to one has \
         its id in `needs` or `needs_decision`. The lines that start with `| ` quote the runs that \
         asked and answered, and a person who wrote a note.\n\n\
         - D-1 waits for its answer:\n\n| question 1?\n\n\
         - D-2 is answered:\n\n| question 2?\n\n  The answer:\n\n| title of A\n| \n| Keep files.\n\
         | ## Brief\n\n  The note of the person who chose it:\n\n| Only for now.\n| ## Brief\n\n\
         - D-3 waits for its answer:\n\n| question 3?\n\n\
         - D-4 was closed, and no answer to it comes:\n\n| question 4?\n"
    );
}

/// An option that was applied by default holds like an answer, and nobody wrote a note.
#[test]
fn a_question_whose_recommendation_was_applied_is_told_as_answered() {
    let mut core = Core::that_asked(1);
    let mut easy = option("A", "easy");
    easy["summary"] = json!("Keep files.");
    core.apply(posted("D-1", 1, &[easy, option("B", "easy")]));
    core.apply(EventBody::DecisionDefaulted(DecisionDefaulted {
        decision_id: "D-1".into(),
        draft_no: 1,
        option_id: "A".into(),
        judgment_id: None,
    }));

    let told = core.on_questions();

    let (_, asked) = told.split_once("who wrote a note.\n\n").expect("a list");
    assert_eq!(
        asked,
        "- D-1 is answered:\n\n| question 1?\n\n  The answer:\n\n| title of A\n| \n| Keep files.\n"
    );
}

/// The answer that this run was launched with stands under "Decisions" already.
#[test]
fn a_question_whose_answer_the_run_was_told_is_not_listed_again() {
    let mut core = Core::that_asked(1);
    core.apply(posted(
        "D-1",
        1,
        &[option("A", "easy"), option("B", "easy")],
    ));
    core.answer("D-1", "A");
    let answered = core.on_questions();
    core.task_mut().ran_with.push(RulingRef {
        decision_id: "D-1".into(),
        ruling_no: 1,
    });
    let told = core.on_questions();

    assert!(answered.contains("- D-1 is answered:\n"), "{answered}");
    assert!(!told.contains("asked already"), "{told}");
    assert!(told.ends_with(" can ask 9 more."), "{told}");
}

/// F2-J132. One result asks 5 at most, and all the work of a task 10. With none
/// left the page does not say how to ask.
#[test]
fn a_worker_is_told_how_many_questions_are_left() {
    for (asked, told) in [
        (
            0,
            "This result can ask 5 at most. All the work that began with T-1 can ask 10 more.",
        ),
        (
            5,
            "This result can ask 5 at most. All the work that began with T-1 can ask 5 more.",
        ),
        (
            6,
            "This result can ask 4 at most. All the work that began with T-1 can ask 4 more.",
        ),
        (
            9,
            "This result can ask 1 at most. All the work that began with T-1 can ask 1 more.",
        ),
    ] {
        let page = Core::that_asked(asked).on_questions();
        assert!(
            page.contains(&format!("Ask one thing in one question. {told}")),
            "{page}"
        );
    }
    let none = Core::that_asked(10).on_questions();
    let how = "You cannot ask a person anything here: the work that began with T-1 has asked 10 \
               questions, and that is the most. What can be undone, choose yourself, and write in \
               `brief_final.decisions` what you chose and what you rejected. What needs an answer \
               all the same, leave out, and write in `pr.body_md` what you left out and what the \
               question is.\n\nThese were asked already";
    assert!(none.starts_with(how), "{none}");
    assert!(!none.contains("finish-needs-decision"), "{none}");
}

/// Ten of the longest questions fit, with a long answer and a long note to each. No
/// cut takes an id.
#[test]
fn the_longest_questions_are_all_on_the_page() {
    let mut core = Core::new();
    for n in 1..=10 {
        core.ask(n, &"\n".repeat(knobs::DECISION_TEXT_MAX / 2 - 1));
    }
    let open = core.on_questions();
    let mut long = option("A", "easy");
    long["summary"] = json!("\n".repeat(60_000));
    for n in 1..=10 {
        let id = format!("D-{n}");
        core.apply(posted(&id, 1, &[long.clone(), option("B", "easy")]));
        let note = "x".repeat(knobs::DECISION_TEXT_MAX - 2);
        core.answer_with(&id, "A", Some(&note));
    }
    let answered = core.on_questions();

    assert_eq!(open.matches(" waits for its answer:\n").count(), 10);
    assert!(!open.contains(" bytes cut]"));
    assert_eq!(answered.matches(" is answered:\n").count(), 10);
    assert_eq!(answered.matches(" bytes cut]\n").count(), 20);
    assert_eq!((open.len(), answered.len()), (120_876, 279_236));
}

/// Writes what Claude is started with for each kind of run that this work is about,
/// byte for byte, so that a person can start it once by hand:
///
/// `cargo nextest run -p fc-core --test drafter --run-ignored only --no-capture`
#[test]
#[ignore = "writes files for a start by hand"]
fn write_what_claude_is_started_with() {
    let mut core = full();
    core.taskless(DRAFTER, drafter(1));
    core.apply(posted(
        "D-1",
        1,
        &[option("A", "moderate"), option("B", "easy")],
    ));
    core.taskless(judge::JUDGE, judge::judge(1));

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("claude-start");
    std::fs::create_dir_all(&dir).expect("a directory");
    for job_id in [WORKER, DRAFTER, judge::JUDGE] {
        let sent = core.assign(job_id);
        let schema = dir.join(format!("{}.schema.json", sent.kind));
        std::fs::write(&schema, sent.result_schema_json).expect("written");
        let page = dir.join(format!("{}.prompt.md", sent.kind));
        std::fs::write(&page, sent.rendered_prompt).expect("written");
        println!("{}\n{}", schema.display(), page.display());
    }
    let page = dir.join("follow-up.prompt.md");
    std::fs::write(&page, told_an_answer().sent_to(FOLLOW_UP).prompt).expect("written");
    println!("{}", page.display());
}
