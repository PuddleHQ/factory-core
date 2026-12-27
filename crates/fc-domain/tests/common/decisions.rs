//! Decisions and their events (flow 2).

use fc_domain::decision::*;
use fc_domain::decision_view::{Line, Reader};
use fc_domain::payload::*;
use fc_domain::state::State;
use fc_domain::*;
use serde::Serialize;
use serde_json::{Value, json};

pub fn bounded<T: Serialize, const MAX: usize>(value: T) -> Bounded<T, MAX> {
    Bounded::new(value).expect("within the limit")
}

pub fn words(text: &str) -> Words {
    bounded(text.to_owned())
}

pub fn question(id: &str) -> DecisionRaised {
    DecisionRaised {
        decision_id: id.into(),
        source: DecisionSource::Result,
        subject: Some(DecisionSubject::Task { task_id: TaskId(1) }),
        repo: super::REPO.into(),
        question: words("which store?"),
        context: words("both are in use"),
        options_seen: bounded(vec!["files".to_owned()]),
        raised_by: Some(super::at(12, 1)),
        held_until: None,
    }
}

pub fn raised(id: &str) -> EventBody {
    EventBody::DecisionRaised(question(id))
}

pub fn redraft(id: &str) -> EventBody {
    let decision_id = id.into();
    EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id,
        by: Person::Driver,
    })
}

/// An option as a drafter writes it. The reason of its grade is `<id> is <grade>`.
pub fn option(id: &str, grade: &str) -> Value {
    json!({
        "id": id, "title": "a title", "summary": "a summary", "effort_days": 0.5,
        "reversibility": grade, "why": format!("{id} is {grade}"),
    })
}

/// As `option`, carried out by `rows`.
pub fn option_with_rows(id: &str, rows: &[Value]) -> Value {
    let mut option = option(id, "easy");
    option["rows"] = json!(rows);
    option
}

/// A row of an option as a drafter writes it, which any host can take.
pub fn entry_row(key: &str, deps: &[&str]) -> Value {
    json!({
        "key": key, "name": format!("build {key}"), "text": format!("Build {key}."),
        "footprint": {"files": [format!("src/{key}.rs")], "area": ""},
        "deps": deps, "goal": "maintenance",
    })
}

/// As `option`, and it cannot be undone.
pub fn option_of_class(id: &str, grade: &str, class: &str) -> Value {
    let mut option = option(id, grade);
    option["irreversible_class"] = json!(class);
    option
}

/// A draft that recommends the first of `options`.
pub fn drafted(id: &str, draft_no: u32, options: &[Value]) -> EventBody {
    let entry = json!({
        "question": "which store?", "options": options, "recommended": options[0]["id"],
        "recommendation_why": "it is there already", "undo_plan": {"files": ["src/a.rs"]},
        "priority": "P2", "detail_md": "",
    });
    EventBody::DecisionPosted(DecisionPosted {
        decision_id: id.into(),
        draft_no,
        job_id: JobId(20),
        entry: serde_json::from_value(entry).expect("an entry"),
    })
}

/// `draft` with another plan to undo what it recommends.
pub fn with_undo_plan(mut draft: EventBody, plan: &Value) -> EventBody {
    if let EventBody::DecisionPosted(posted) = &mut draft {
        let mut entry = serde_json::to_value(&posted.entry).expect("an entry");
        entry["undo_plan"] = plan.clone();
        posted.entry = serde_json::from_value(entry).expect("an entry");
    }
    draft
}

pub fn defaulted(id: &str, draft_no: u32, option_id: &str) -> EventBody {
    EventBody::DecisionDefaulted(DecisionDefaulted {
        decision_id: id.into(),
        draft_no,
        option_id: option_id.into(),
        judgment_id: None,
    })
}

pub fn answered(id: &str, draft_no: u32, option_id: &str, by: Person) -> EventBody {
    EventBody::DecisionAnswered(DecisionAnswered {
        decision_id: id.into(),
        draft_no,
        option_id: option_id.into(),
        note: Some(words("keep it small")),
        by,
    })
}

pub fn carried(id: &str, ruling_no: u32, option_id: &str, carried_by: CarriedBy) -> EventBody {
    EventBody::DecisionCarried(DecisionCarried {
        decision_id: id.into(),
        ruling_no,
        option_id: option_id.into(),
        carried_by,
        revert_tasks: vec![],
        copies: vec![],
    })
}

pub fn marked(id: &str, reason: &str, by: Person) -> DecisionMarked {
    DecisionMarked {
        decision_id: id.into(),
        reason: words(reason),
        by,
    }
}

pub fn withdrawn(id: &str) -> EventBody {
    EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: id.into(),
        reason: words("no longer asked"),
        by: Person::Driver,
    })
}

pub fn closed(id: &str, closed_as: ClosedAs) -> EventBody {
    EventBody::DecisionClosed(DecisionClosed {
        decision_id: id.into(),
        closed_as,
    })
}

pub fn superseded(id: &str, by: &str) -> EventBody {
    closed(id, ClosedAs::Superseded { by: by.into() })
}

/// The end of the judging pass `V-<n>`.
pub fn judged(
    n: u64,
    id: &str,
    draft_no: u32,
    verdict: Agreement,
    rated: Option<Rating>,
) -> EventBody {
    EventBody::JudgmentRecorded(JudgmentRecorded {
        judgment_id: JudgmentId(n),
        job_id: JobId(30),
        judged: Judged::DecisionDefault {
            subject: DraftSubject {
                decision_id: id.into(),
                draft_no,
            },
            verdict,
            rated,
            irreversible_options: [].into(),
            evidence: bounded(vec!["src/a.rs".to_owned()]),
            reason: words("read the store"),
        },
    })
}

/// As `judged`, and these options cannot be undone.
pub fn judged_irreversible(n: u64, id: &str, draft_no: u32, options: &[&str]) -> EventBody {
    let mut event = judged(n, id, draft_no, Agreement::Agree, Some(Rating::Moderate));
    if let EventBody::JudgmentRecorded(judgment) = &mut event
        && let Judged::DecisionDefault {
            irreversible_options,
            ..
        } = &mut judgment.judged
    {
        irreversible_options.extend(options.iter().map(|id| OptionId::from(*id)));
    }
    event
}

pub fn flagged(n: u64, reason: &str) -> EventBody {
    EventBody::JudgmentFlagged(JudgmentFlagged {
        judgment_id: JudgmentId(n),
        reason: words(reason),
        by: Person::User,
    })
}

/// A row of an option or an undo plan, with all that the page of the drafter asks.
pub fn row_of(key: &str, deps: &[&str]) -> Value {
    json!({
        "key": key, "kind": "worker", "name": "move the store", "text": "Move it.",
        "footprint": {"files": ["src/a.rs"], "area": "store"}, "required_tags": ["linux"],
        "deps": deps, "goal": "maintenance",
    })
}

/// As `option`, with every field.
pub fn full_option(id: &str, grade: &str, rows: &[Value]) -> Value {
    let mut option = option(id, grade);
    option["irreversible_class"] = Value::Null;
    option["rows"] = json!(rows);
    option
}

/// An entry that the core accepts. It recommends the first of `options`.
pub fn entry_of(options: &[Value]) -> Value {
    json!({
        "question": "which store?", "options": options, "recommended": options[0]["id"],
        "recommendation_why": "it is there already",
        "undo_plan": {"files": ["src/a.rs"], "config": [], "knobs": [], "prs": [], "rows": []},
        "priority": "P2", "detail_md": "",
    })
}

/// `entry_of` two options: A is `easy` with the row r1, and B is `moderate`.
pub fn good_entry() -> Value {
    entry_of(&[
        full_option("A", "easy", &[row_of("r1", &[])]),
        full_option("B", "moderate", &[]),
    ])
}

/// `json` with `value` at the JSON pointer `at`.
pub fn with(mut json: Value, at: &str, value: Value) -> Value {
    *json.pointer_mut(at).expect("a place in the JSON") = value;
    json
}

pub fn without(mut json: Value, within: &str, field: &str) -> Value {
    let object = json.pointer_mut(within).and_then(Value::as_object_mut);
    let removed = object.expect("an object").remove(field);
    assert!(removed.is_some(), "{within} has {field}");
    json
}

/// What the daemon sends of a drafter that answered `payload`.
pub fn drafter_answer(payload: &Value) -> Value {
    json!({
        "schema": "decision-drafter/1", "kind": "decision-drafter", "payload": payload,
        "brief_final": {"finished": "the draft", "done": [], "verified": [], "decisions": [],
            "dead_ends": [], "next_step": "none"},
    })
}

/// What a judge says of a draft, with a reason and a place in the code.
pub fn verdict(verdict: &str, rated: &str) -> Value {
    json!({
        "verdict": verdict, "rated": rated, "irreversible_options": [], "reason": "read the store",
        "evidence": ["src/a.rs"],
    })
}

/// What the daemon sends of a judge that answered `payload`.
pub fn judge_answer(payload: &Value) -> Value {
    let mut answer = drafter_answer(payload);
    answer["schema"] = json!("judge/1");
    answer["kind"] = json!("judge");
    answer
}

/// Draft 1 of the decision, and the verdict `V-<n>` that leaves it open: no default
/// applies, and the decision is the driver's.
pub fn left_open(n: u64, id: &str) -> [EventBody; 2] {
    let options = [option("A", "moderate"), option("B", "easy")];
    let rated = Some(Rating::Moderate);
    [
        drafted(id, 1, &options),
        judged(n, id, 1, Agreement::Disagree, rated),
    ]
}

/// What `core decision show` prints. The page in the browser has to get each of its lines
/// but the commands, so every test that reads this text checks that too. Then a new sentence
/// cannot be missing there without a word (F2-J183).
#[track_caller]
pub fn decision_shown(state: &State, id: &str, reader: Reader) -> Vec<Line> {
    let printed = state.decision_page(&id.into(), reader).expect("a decision");
    let card = state.decision_card(&id.into(), reader).expect("a decision");
    let options = card.options.iter().map(|option| &option.about);
    let given = [&card.question, &card.about]
        .into_iter()
        .chain(options)
        .chain([&card.recommendation, &card.undo, &card.detail])
        .chain([&card.unanswered, &card.answering, &card.history]);
    // The page has the newest draft alone.
    let is_older = |line: &&Line| matches!(line, Line::Core(text) if text.starts_with("Draft ") && text.ends_with(" replaced it."));
    let newest = printed.iter().take_while(|line| !is_older(line));
    assert_reach_the_page(newest, given.flatten());

    let before = || card.about.iter().chain(&card.answering);
    for option in card.options.iter().filter(|option| !option.can_choose) {
        assert!(
            before().any(|line| says_why_not(line, &option.id)),
            "no word on why {:?} cannot be chosen: {card:#?}",
            option.id
        );
    }
    let awaited = state.decisions[&id.into()].awaited_draft();
    let is_said = |no: u32| {
        let draft = format!("raft {no} ");
        let ends = ["failed", "written", "has not finished"];
        let says = |text: &str| text.contains(&draft) && ends.iter().any(|end| text.contains(end));
        before()
            .chain(&card.unanswered)
            .any(|line| matches!(line, Line::Core(text) if says(text)))
    };
    assert!(
        awaited.is_none_or(is_said),
        "no word on draft {awaited:?}: {card:#?}"
    );
    printed
}

/// Whether the line says why the reader cannot choose this option.
fn says_why_not(line: &Line, id: &OptionId) -> bool {
    let Line::Core(text) = line else { return false };
    let is_it = |named: &str| named == id.0 || named == format!("{:?}", id.0);
    let of_the_user = text.strip_prefix("Only the user can choose option");
    let of_the_user = of_the_user.map(|ids| ids.trim_start_matches('s').trim_end_matches('.'));
    let applied = text.strip_prefix("Only option ");
    let applied = applied.and_then(|rest| rest.split_once(" can be chosen now."));
    text.contains(" is closed: ")
        || text.ends_with(", only the user can answer.")
        || of_the_user.is_some_and(|ids| ids.split(", ").any(|it| is_it(it.trim())))
        || applied.is_some_and(|(it, _)| !is_it(it))
}

/// Every text that the page in the browser does not get, because it has a button or a
/// field in its place. A new one is added here on purpose.
fn is_for_a_terminal(text: &str) -> bool {
    let starts = [
        "Decision ",
        "To answer, run ",
        "With the user's own token, run ",
        "  Add `--note ",
        "  <option> is ",
        "The first ",
        "`core decision next",
    ];
    let has = [". Decision D-", " more come after these: "];
    starts.iter().any(|start| text.starts_with(start)) || has.iter().any(|it| text.contains(it))
}

/// Each line that is printed is also given, in the same order. A text that is cut in the
/// terminal is whole in the page.
#[track_caller]
pub fn assert_reach_the_page<'a>(
    printed: impl Iterator<Item = &'a Line>,
    mut given: impl Iterator<Item = &'a Line>,
) {
    for line in printed {
        let is_given = match line {
            Line::Command(_) => true,
            Line::Terminal(text) => is_for_a_terminal(text),
            Line::Core(text) if text.is_empty() => true,
            Line::Core(text) if text.contains(" left out.") => true,
            Line::Core(text) if text.starts_with("  and ") && text.ends_with(" more.") => true,
            Line::Core(_) => given.any(|it| it == line),
            Line::Quote(text) => {
                given.any(|it| matches!(it, Line::Quote(whole) if whole.starts_with(text)))
            }
        };
        assert!(
            is_given,
            "the page does not get, or not in this place: {line:?}"
        );
    }
}
