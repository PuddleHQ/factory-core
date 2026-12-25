//! The result schema of a run (flow 5 §5), and the parts that the schema of
//! each kind is built from.

use super::drafter::drafter_payload_schema;
use super::fixer::fixer_payload_schema;
use super::investigator::{investigator_payload_schema, red_payload_schema};
use super::judge::judge_payload_schema;
use super::questions::questions_schema;
use super::research::research_payload_schema;
use super::review::review_payload_schema;
use super::wire_name;
use fc_domain::knobs;
use fc_domain::model::JobKind;
use serde_json::{Value, json};

/// The result schema a job's runtime is held to (flow 5 §5): the envelope of
/// §5.1 around the payload of the job's kind. It requires what the kind's
/// parser in `fc_domain::result` requires, so a result the runtime's own
/// schema check passes is one the core can read; the descriptions are the
/// agent's instructions for the fields.
pub(super) fn result_schema(kind: JobKind) -> String {
    let claim = object(
        &["claim", "command"],
        json!({"claim": text(), "command": {"type": "string",
            "description": "The command you ran that shows the claim."}}),
    );
    let asks = kind == JobKind::Worker;
    let open_questions = if asks {
        json!({"type": "array", "items": text(),
            "description": "Notes for a run that comes after this one. No person answers them: a \
                question to a person is an entry of `questions`."})
    } else {
        list(text())
    };
    let brief_final = object(
        &[
            "finished",
            "done",
            "verified",
            "decisions",
            "dead_ends",
            "next_step",
        ],
        json!({
            "finished": {"type": "string", "maxLength": 400,
                "description": "What is finished, in one or two sentences."},
            "done": list(text()),
            "verified": list(claim.clone()),
            "assumed": list(claim),
            "decisions": list(object(
                &["chose", "rejected", "why"],
                json!({"chose": text(), "rejected": text(), "why": text()}),
            )),
            "dead_ends": list(object(
                &["tried", "evidence"],
                json!({"tried": text(), "evidence": text()}),
            )),
            "open_questions": open_questions,
            "next_step": {"type": "string",
                "description": "What a successor would do next; `none` when the task is finished."},
        }),
    );
    let payload = match kind {
        JobKind::Worker => worker_payload_schema(),
        JobKind::Fixer => fixer_payload_schema(),
        JobKind::Research => research_payload_schema(),
        JobKind::Review => review_payload_schema(),
        JobKind::DecisionDrafter => drafter_payload_schema(),
        JobKind::Judge => judge_payload_schema(),
        JobKind::Investigator => investigator_payload_schema(),
        JobKind::RedInvestigator => red_payload_schema(),
    };
    let fields = json!({
        "schema": {"enum": [kind.schema()]},
        "kind": {"enum": [wire_name(kind.result_kind())]},
        "payload": payload,
        "brief_final": brief_final,
    });
    let fields = if asks {
        with(fields, "questions", questions_schema())
    } else {
        fields
    };
    object(&["schema", "kind", "payload", "brief_final"], fields).to_string()
}

fn with(mut fields: Value, name: &str, field: Value) -> Value {
    if let Some(fields) = fields.as_object_mut() {
        fields.insert(name.to_owned(), field);
    }
    fields
}

pub(super) fn text() -> Value {
    json!({"type": "string"})
}

fn schema_of<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

pub(super) fn list(items: Value) -> Value {
    schema_of([("type", "array".into()), ("items", items)])
}

pub(super) fn object(required: &[&str], properties: Value) -> Value {
    schema_of([
        ("type", "object".into()),
        ("required", required.into()),
        ("properties", properties),
    ])
}

/// The branch that holds the work of a run, as its result names it.
pub(super) fn pushed_branch_schema(description: &str) -> Value {
    json!({"type": "object", "required": ["name", "head_sha"],
        "description": description,
        "properties": {
            "name": text(),
            "head_sha": {"type": "string",
                "description": "The full sha `git rev-parse HEAD` prints once the work is pushed."}}})
}

/// The new tasks that a result asks for. Only a run that can ask has `needs`: the
/// others know no decision.
pub(super) fn follow_ups_schema(can_ask: bool) -> Value {
    let files = list(json!({"type": "string",
        "description": "paths from the root of the repo, as git writes them"}));
    let fields = json!({
        "name": text(),
        "text": text(),
        "footprint": object(&["files", "area"], json!({"files": files, "area": text()})),
        "required_tags": list(text()),
        "deps": list(json!({"type": "string", "description": "A task id, T-<n>."})),
    });
    let fields = if can_ask {
        let needs = list(json!({"type": "string",
            "description": "The `key` of an entry of `questions`, or the id of a decision, D-<n>. \
                The new task waits for its answer."}));
        with(fields, "needs", needs)
    } else {
        fields
    };
    let follow_up = object(&["name", "text", "footprint", "required_tags"], fields);
    json!({"type": "array", "items": follow_up, "maxItems": knobs::MAX_FOLLOW_UPS,
        "description": "Work this task leaves for a new task. A result with more entries is refused."})
}

/// §5.2.
fn worker_payload_schema() -> Value {
    object(
        &["outcome"],
        json!({
            "outcome": {"enum": ["finish", "checkpoint", "hold", "finish-needs-decision"],
                "description": "finish: the work is committed and pushed, or the task needed no \
                    change. checkpoint: you stop before the work is finished and the brief says \
                    where it stands. hold: the task cannot be done as written; fill `hold`. \
                    finish-needs-decision: nothing of it is of use without the answer that \
                    `needs_decision` names."},
            "branch": pushed_branch_schema(
                "The branch that holds the work, also when an earlier attempt \
                    pushed it and you made no commit. Leave it out only when the task needs no \
                    change."),
            "pr": {"type": "object",
                "description": "The text of the pull request the factory opens from the branch.",
                "properties": {"title": text(), "body_md": text()}},
            "follow_ups": follow_ups_schema(true),
            "hold": {"type": "object", "required": ["reason"], "properties": {
                "reason": {"enum": ["not-reproducible", "duplicate"]},
                "check": object(&["kind", "name"],
                    json!({"kind": {"enum": ["ci_job", "test"]}, "name": text()})),
                "of_task": {"type": "string", "description": "duplicate: the task id, T-<n>."}}},
            "needs_decision": {"type": "string",
                "description": "finish-needs-decision: the `key` of an entry of `questions`, or the \
                    id of a decision, D-<n>."},
        }),
    )
}
