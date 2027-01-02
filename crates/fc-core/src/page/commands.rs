//! The commands of a person as JSON (flow 2 §8). Each one calls the function that the
//! gRPC server calls, so a command and its refusal are the same at both doors. An
//! answer leaves out the `standing` of gRPC, because the page reads the decision again.
//! A refusal and `goes_on` come as they are, and can name a command of the CLI.

use super::{Door, Id, Refused};
use crate::config::OperatorActor;
use crate::decisions;
use crate::operator::new_secret;
use crate::writer::now;
use axum::extract::{Extension, FromRequest, Request, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::Response;
use axum::routing::{MethodRouter, post};
use fc_proto::operator::v1 as pb;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;

/// The most bytes of a command. A text in it has at most
/// [`fc_domain::knobs::DECISION_TEXT_MAX`].
const BODY_MAX: usize = 64 * 1024;

/// How long the body of a command may take. The head has a limit of its own.
const BODY_LASTS: Duration = Duration::from_secs(10);

/// A command that came in.
pub(super) struct Given<T>(T);

impl<T: DeserializeOwned> FromRequest<Door> for Given<T> {
    type Rejection = Refused;

    async fn from_request(request: Request, _: &Door) -> Result<Self, Refused> {
        let bad = |why: String| Refused(StatusCode::BAD_REQUEST, why);
        // Of the types that a page can send without asking first, none is this one.
        let kind = request.headers().get(CONTENT_TYPE);
        if kind.is_none_or(|kind| kind != "application/json") {
            return Err(bad("a command is application/json".into()));
        }
        let body = axum::body::to_bytes(request.into_body(), BODY_MAX);
        let body = tokio::time::timeout(BODY_LASTS, body).await;
        let late = |_| bad("the command did not come in within 10 seconds".into());
        let body = body.map_err(late)?;
        let body = body.map_err(|_| bad(format!("a command has at most {BODY_MAX} bytes")))?;
        // Serde also takes the fields by their order, from an array.
        if body.trim_ascii_start().first() != Some(&b'{') {
            return Err(bad("a command is a JSON object".into()));
        }
        let command = serde_json::from_slice(&body).map_err(|why| bad(why.to_string()))?;
        Ok(Self(command))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Answer {
    key: String,
    draft_no: u32,
    option_id: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reasoned {
    key: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Steer {
    key: String,
    proposal: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Defer {
    key: String,
    until: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Redraft {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SignIn {
    code: String,
}

type Outcome = Result<Response, Refused>;

fn done(reply: &Value) -> Response {
    super::json(StatusCode::OK, reply)
}

/// Gives a session for the code of a link, once.
pub(super) async fn sign_in(
    State(door): State<Door>,
    Given(SignIn { code }): Given<SignIn>,
) -> Outcome {
    let session = new_secret()?;
    let by = door.operator.sessions.open(&code, &session, now());
    let by = by.map_err(|why| Refused(StatusCode::UNAUTHORIZED, why.to_string()))?;
    let person = by.person();
    crate::diag(format_args!("the {} signed in at the page", person.name()));
    Ok(done(&json!({ "session": session, "person": person })))
}

pub(super) async fn answer(
    State(door): State<Door>,
    Id(decision_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Answer>,
) -> Outcome {
    let request = pb::DecisionAnswerRequest {
        idempotency_key: command.key,
        decision_id,
        draft_no: command.draft_no,
        option_id: command.option_id,
        note: command.note,
    };
    let reply = decisions::answer(&door.operator, by, request).await?;
    Ok(done(&json!({
        "event_seq": reply.event_seq, "duplicate": reply.duplicate,
        "option": reply.option, "goes_on": reply.goes_on,
    })))
}

pub(super) async fn withdraw(
    State(door): State<Door>,
    Id(decision_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Reasoned>,
) -> Outcome {
    let request = pb::DecisionWithdrawRequest {
        idempotency_key: command.key,
        decision_id,
        reason: command.reason,
    };
    let reply = decisions::withdraw(&door.operator, by, request).await?;
    Ok(done(&json!({
        "event_seq": reply.event_seq, "duplicate": reply.duplicate, "goes_on": reply.goes_on,
    })))
}

pub(super) async fn steer(
    State(door): State<Door>,
    Id(decision_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Steer>,
) -> Outcome {
    let request = pb::DecisionSteerRequest {
        idempotency_key: command.key,
        decision_id,
        proposal: command.proposal,
    };
    let reply = decisions::steer(&door.operator, by, request).await?;
    Ok(done(&json!({
        "event_seq": reply.event_seq, "duplicate": reply.duplicate, "task_id": reply.task_id,
    })))
}

pub(super) async fn defer(
    State(door): State<Door>,
    Id(decision_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Defer>,
) -> Outcome {
    let request = pb::DecisionDeferRequest {
        idempotency_key: command.key,
        decision_id,
        until: command.until,
    };
    let reply = decisions::defer(&door.operator, by, request).await?;
    Ok(done(
        &json!({ "event_seq": reply.event_seq, "duplicate": reply.duplicate }),
    ))
}

/// The route of one of the two marks.
pub(super) fn mark(event: decisions::Mark) -> MethodRouter<Door> {
    post(
        async move |State(door): State<Door>,
                    Id(decision_id): Id,
                    Extension(by): Extension<OperatorActor>,
                    Given(command): Given<Reasoned>|
                    -> Outcome {
            let request = pb::DecisionMarkRequest {
                idempotency_key: command.key,
                decision_id,
                reason: command.reason,
            };
            let reply = decisions::mark(&door.operator, by, request, event).await?;
            Ok(done(
                &json!({ "event_seq": reply.event_seq, "duplicate": reply.duplicate }),
            ))
        },
    )
}

pub(super) async fn redraft(
    State(door): State<Door>,
    Id(decision_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Redraft>,
) -> Outcome {
    let request = pb::DecisionRedraftRequest {
        idempotency_key: command.key,
        decision_id,
    };
    let reply = decisions::redraft(&door.operator, by, request).await?;
    Ok(done(&json!({
        "event_seq": reply.event_seq, "duplicate": reply.duplicate,
        "draft_no": reply.draft_no, "job_id": reply.job_id,
    })))
}

pub(super) async fn flag(
    State(door): State<Door>,
    Id(judgment_id): Id,
    Extension(by): Extension<OperatorActor>,
    Given(command): Given<Reasoned>,
) -> Outcome {
    let request = pb::JudgmentFlagRequest {
        idempotency_key: command.key,
        judgment_id,
        reason: command.reason,
    };
    let reply = decisions::flag(&door.operator, by, request).await?;
    Ok(done(
        &json!({ "event_seq": reply.event_seq, "duplicate": reply.duplicate }),
    ))
}
