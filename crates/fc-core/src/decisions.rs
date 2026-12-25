//! The commands on a decision and on a judgment (flow 2 §8): what comes in, and
//! what a person reads back. `fc_domain::decision` holds the refusals, which need the state.

use crate::operator::{self, OperatorService, invalid, judgment_id};
use crate::stops::{echoed, echoed_to, utc};
use fc_domain::decision::{Bounded, Person, Words};
use fc_domain::decision_view::{Line, Reader, Sort, View, Which};
use fc_domain::model::Work;
use fc_domain::payload::{
    DecisionAnswered, DecisionDeferred, DecisionMarked, DecisionRedraft, DecisionSteered,
    DecisionWithdrawn, JobCreated, JudgmentFlagged,
};
use fc_domain::{DecisionId, Event, EventBody, JobId, OptionId, State, TaskId};
use fc_proto::operator::v1 as pb;
use fc_store::Appended;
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
    let state = service.state();
    Ok(pb::DecisionAnswerReply {
        event_seq: input.seq,
        duplicate,
        option: title(&state, &answered.decision_id).unwrap_or_default(),
        goes_on: state
            .still_looking_into(&answered.decision_id)
            .unwrap_or_default(),
    })
}

pub(crate) async fn withdraw(
    service: &OperatorService,
    request: Request<pb::DecisionWithdrawRequest>,
) -> Result<pb::DecisionWithdrawReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    let command = EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: decision_id.clone(),
        reason: reason("a withdrawal", r.reason)?,
        by: holder.person(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    let goes_on = service.state().still_looking_into(&decision_id);
    Ok(pb::DecisionWithdrawReply {
        event_seq: input.seq,
        duplicate,
        goes_on: goes_on.unwrap_or_default(),
    })
}

pub(crate) async fn steer(
    service: &OperatorService,
    request: Request<pb::DecisionSteerRequest>,
) -> Result<pb::DecisionSteerReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    if r.proposal.trim().is_empty() {
        return Err(invalid(
            "a steer needs a proposal, such as \"could we do X instead?\"",
        ));
    }
    let command = EventBody::DecisionSteered(DecisionSteered {
        decision_id: decision_id.clone(),
        proposal: words("the proposal", r.proposal)?,
        by: holder.person(),
    });
    let (input, appended) = service
        .append_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    let task_id = held_on(appended.events(), &decision_id)
        .ok_or_else(|| Status::internal("no task looks into the proposal"))?;
    Ok(pb::DecisionSteerReply {
        event_seq: input.seq,
        duplicate: matches!(appended, Appended::Duplicate(_)),
        task_id: task_id.to_string(),
        standing: service.state().standing(&decision_id, holder.person()),
    })
}

/// The task that the decision came to wait for in the pass of the command.
fn held_on(events: &[Event], id: &DecisionId) -> Option<TaskId> {
    events.iter().find_map(|event| {
        let EventBody::DecisionHeld(held) = &event.body else {
            return None;
        };
        (held.decision_id == *id).then_some(held.until)
    })
}

pub(crate) async fn defer(
    service: &OperatorService,
    request: Request<pb::DecisionDeferRequest>,
) -> Result<pb::DecisionDeferReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    let command = EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: decision_id.clone(),
        until: operator::id(&r.until)?,
        by: holder.person(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::DecisionDeferReply {
        event_seq: input.seq,
        duplicate,
        standing: service.state().standing(&decision_id, holder.person()),
    })
}

/// `mark` is one of the two events that a mark can be.
pub(crate) async fn mark(
    service: &OperatorService,
    request: Request<pb::DecisionMarkRequest>,
    mark: fn(DecisionMarked) -> EventBody,
) -> Result<pb::DecisionMarkReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    let command = mark(DecisionMarked {
        decision_id: decision_id.clone(),
        reason: reason("a mark", r.reason)?,
        by: holder.person(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::DecisionMarkReply {
        event_seq: input.seq,
        duplicate,
        standing: service.state().standing(&decision_id, holder.person()),
    })
}

pub(crate) async fn redraft(
    service: &OperatorService,
    request: Request<pb::DecisionRedraftRequest>,
) -> Result<pb::DecisionRedraftReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let decision_id = id(&r.decision_id)?;
    let command = EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: decision_id.clone(),
        by: holder.person(),
    });
    let (input, appended) = service
        .append_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    let (job_id, draft_no) = ordered(appended.events(), &decision_id)
        .ok_or_else(|| Status::internal("no drafter was ordered"))?;
    Ok(pb::DecisionRedraftReply {
        event_seq: input.seq,
        duplicate: matches!(appended, Appended::Duplicate(_)),
        draft_no,
        job_id: job_id.to_string(),
        standing: service.state().standing(&decision_id, holder.person()),
    })
}

/// The drafter that the core made for a redraft, and its draft: the newest of the
/// pass.
fn ordered(events: &[Event], decision_id: &DecisionId) -> Option<(JobId, u32)> {
    events.iter().rev().find_map(|event| {
        let EventBody::JobCreated(JobCreated {
            job_id,
            work: Work::Taskless(taskless),
            ..
        }) = &event.body
        else {
            return None;
        };
        let draft = taskless.work.draft()?;
        (draft.decision_id == *decision_id).then_some((*job_id, draft.draft_no))
    })
}

pub(crate) async fn flag(
    service: &OperatorService,
    request: Request<pb::JudgmentFlagRequest>,
) -> Result<pb::JudgmentFlagReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let command = EventBody::JudgmentFlagged(JudgmentFlagged {
        judgment_id: judgment_id(&r.judgment_id)?,
        reason: reason("a flag", r.reason)?,
        by: holder.person(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::JudgmentFlagReply {
        event_seq: input.seq,
        duplicate,
    })
}

pub(crate) fn list(
    service: &OperatorService,
    request: Request<pb::DecisionListRequest>,
) -> Result<pb::DecisionPage, Status> {
    let reader = reader(service, &request)?;
    let r = request.into_inner();
    let mut view = view(&r.whose, &r.sort)?;
    if r.all {
        if !r.whose.is_empty() {
            return Err(invalid("--all and --for do not go together"));
        }
        view.which = Which::All;
    }
    let skip = usize::try_from(r.skip).unwrap_or(usize::MAX);
    Ok(page(service.state().decision_list(view, skip, reader)))
}

pub(crate) fn next(
    service: &OperatorService,
    request: Request<pb::DecisionNextRequest>,
) -> Result<pb::DecisionPage, Status> {
    let reader = reader(service, &request)?;
    let r = request.into_inner();
    let view = view(&r.whose, &r.sort)?;
    Ok(page(service.state().next_decision(view, reader)))
}

pub(crate) fn show(
    service: &OperatorService,
    request: &Request<pb::DecisionShowRequest>,
) -> Result<pb::DecisionPage, Status> {
    let reader = reader(service, request)?;
    let r = request.get_ref();
    let id = id(&r.decision_id)?;
    let state = service.state();
    let lines = match r.draft_no {
        0 => state.decision_page(&id, reader),
        draft_no => state.draft_page(&id, draft_no, reader),
    };
    lines
        .map(page)
        .map_err(|refused| Status::not_found(refused.0))
}

fn reader<T>(service: &OperatorService, request: &Request<T>) -> Result<Reader, Status> {
    Ok(Reader {
        person: service.holder(request)?.person(),
        time: utc,
        defaults_apply: fc_domain::knobs::DEFAULTS_APPLY,
    })
}

fn view(whose: &str, sort: &str) -> Result<View, Status> {
    let which = match whose {
        "" => Which::Open,
        "user" => Which::For(Person::User),
        "driver" => Which::For(Person::Driver),
        other => {
            let other = echoed(other);
            return Err(invalid(format!("--for {other} is not user or driver")));
        }
    };
    let sort = match sort {
        "" | "blocking" => Sort::Blocking,
        "priority" => Sort::Priority,
        other => {
            let other = echoed(other);
            return Err(invalid(format!(
                "--sort {other} is not blocking or priority"
            )));
        }
    };
    Ok(View { which, sort })
}

fn page(lines: Vec<Line>) -> pb::DecisionPage {
    let line = |line| {
        let (text, quoted, command) = match line {
            Line::Core(text) => (text, false, false),
            Line::Command(text) => (text, false, true),
            Line::Quote(text) => (text, true, false),
        };
        pb::DecisionLine {
            text,
            quoted,
            command,
        }
    };
    pb::DecisionPage {
        lines: lines.into_iter().map(line).collect(),
    }
}

/// The title of the chosen option, from the draft that is carried out: an answer
/// that keeps a default keeps its draft too. A run wrote it, so it can have any
/// length.
fn title(state: &State, decision_id: &DecisionId) -> Option<String> {
    let (_, option) = state.decisions.get(decision_id)?.ruled_option()?;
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

fn reason(command: &str, text: String) -> Result<Words, Status> {
    if text.trim().is_empty() {
        return Err(invalid(format!("{command} needs --reason")));
    }
    words("the reason", text)
}

/// What a person wrote, refused over the limit and never cut (F2-J28).
fn words(what: &str, text: String) -> Result<Words, Status> {
    Bounded::new(text).map_err(|long| {
        invalid(format!(
            "{what} is too long: {long}. Nothing was recorded. Write it shorter"
        ))
    })
}
