//! The commands on a decision (flow 2 §8): what comes in, and what a person
//! reads back. `fc_domain::decision` holds the refusals, which need the state.

use crate::operator::{OperatorService, invalid};
use crate::stops::{echoed, echoed_to};
use fc_domain::decision::{Bounded, Words};
use fc_domain::payload::{DecisionAnswered, DecisionWithdrawn};
use fc_domain::{DecisionId, EventBody, OptionId, State};
use fc_proto::operator::v1 as pb;
use tonic::{Request, Status};

pub(crate) async fn answer(
    service: &OperatorService,
    request: Request<pb::DecisionAnswerRequest>,
) -> Result<pb::DecisionAnswerReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let answered = DecisionAnswered {
        decision_id: id(&r.decision_id)?,
        draft_no: r.draft_no,
        option_id: OptionId(r.option_id),
        note: match r.note.trim() {
            "" => None,
            _ => Some(words("the note", r.note)?),
        },
        by: holder.person(),
    };
    let command = EventBody::DecisionAnswered(answered.clone());
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::DecisionAnswerReply {
        event_seq: input.seq,
        duplicate,
        option: title(&service.state(), &answered).unwrap_or_default(),
    })
}

pub(crate) async fn withdraw(
    service: &OperatorService,
    request: Request<pb::DecisionWithdrawRequest>,
) -> Result<pb::DecisionWithdrawReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    if r.reason.trim().is_empty() {
        return Err(invalid("a withdrawal needs --reason"));
    }
    let command = EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id,
        reason: words("the reason", r.reason)?,
        by: holder.person(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::DecisionWithdrawReply {
        event_seq: input.seq,
        duplicate,
    })
}

/// The title of the chosen option. A run wrote it, so it can have any length.
fn title(state: &State, answered: &DecisionAnswered) -> Option<String> {
    let decision = state.decisions.get(&answered.decision_id)?;
    let draft = decision.drafts.get(&answered.draft_no)?;
    let option = draft.entry.option(&answered.option_id)?;
    Some(echoed_to(200, &option.title))
}

/// An id as the core writes it.
fn id(text: &str) -> Result<DecisionId, Status> {
    let number = text
        .strip_prefix("D-")
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| format!("D-{n}") == text);
    match number {
        Some(_) => Ok(text.into()),
        None => Err(invalid(format!(
            "{} is no id of a decision: write it as D-1",
            echoed(text)
        ))),
    }
}

/// What a person wrote, refused over the limit and never cut (F2-J28).
fn words(what: &str, text: String) -> Result<Words, Status> {
    Bounded::new(text).map_err(|long| {
        invalid(format!(
            "{what} is too long: {long}. Nothing was recorded. Write it shorter"
        ))
    })
}
