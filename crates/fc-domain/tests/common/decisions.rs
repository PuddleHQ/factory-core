//! Decisions and their events (flow 2).

use fc_domain::decision::*;
use fc_domain::payload::*;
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
            evidence: bounded(vec!["src/a.rs".to_owned()]),
            reason: words("read the store"),
        },
    })
}

pub fn flagged(n: u64, reason: &str) -> EventBody {
    EventBody::JudgmentFlagged(JudgmentFlagged {
        judgment_id: JudgmentId(n),
        reason: words(reason),
        by: Person::User,
    })
}
