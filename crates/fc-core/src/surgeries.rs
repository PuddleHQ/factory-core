//! The record of a surgery on the running factory (flow 8 §7.1): what comes in,
//! and what a person reads back. `fc_domain::surgery` holds the refusals that need
//! only the state.

use crate::operator::{self, MAX_SHOWN_REASON, OperatorService, check_shown_reason, invalid};
use crate::stops::utc;
use crate::writer::Build;
use fc_domain::model::SurgeryOutcome;
use fc_domain::payload::{SurgeryClosed, SurgeryOpened};
use fc_domain::surgery::Surgery;
use fc_domain::{EventBody, RepoName, State, SurgeryId, TaskId};
use fc_proto::link;
use fc_proto::operator::v1 as pb;
use fc_store::Appended;
use tonic::{Request, Status};

/// The most bytes of what was tried. The state keeps it for ever.
const TRIED_MAX: usize = 20_000;
/// The most bytes of it in `core status`.
const TRIED_SHOWN: usize = 300;

/// The repository that gets the bug of a surgery, or why none can be opened and
/// what changes that. This is the one place that refuses it (question Q4).
/// The CLI escapes a double quote in a refusal, so the line has single ones.
pub(crate) fn bug_repo(state: &State, factory_repo: Option<&RepoName>) -> Result<RepoName, String> {
    let Some(repo) = factory_repo else {
        return Err(
            "core.toml does not say which repository is the one of factory-core, and a surgery \
             files a bug there. Put this line above the first [section] of core.toml, and start \
             the core again: factory_repo = '<owner>/<repo>'"
                .into(),
        );
    };
    if state.repos.contains_key(repo) {
        return Ok(repo.clone());
    }
    let not_enrolled = format!(
        "{repo} is the factory_repo of core.toml and is not enrolled, and a surgery files a bug there"
    );
    let mut enrolled = state.repos.keys();
    Err(
        match enrolled.find(|name| name.0.eq_ignore_ascii_case(&repo.0)) {
            Some(name) => format!(
                "{not_enrolled}. {name} is enrolled: write it so in core.toml, and start the core again"
            ),
            None => format!(
                "{not_enrolled}. Enrol it: core repo add {repo} --integration-branch <branch>, or \
             correct the name in core.toml and start the core again"
            ),
        },
    )
}

pub(crate) async fn open(
    service: &OperatorService,
    request: Request<pb::SurgeryOpenRequest>,
) -> Result<pb::SurgeryOpenReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    check_shown_reason("a surgery", &r.reason)?;
    if r.tried.trim().is_empty() {
        return Err(invalid(
            "a surgery needs --tried: the ordinary actions that did not help. Without one, try \
             those first",
        ));
    }
    if r.tried.len() > TRIED_MAX {
        return Err(invalid(format!(
            "--tried has {} bytes, at most {TRIED_MAX}",
            r.tried.len()
        )));
    }
    let same_as: Option<TaskId> = match r.same_as.as_str() {
        "" => None,
        task => Some(operator::id(task)?),
    };
    let (reason, tried) = (r.reason.clone(), r.tried.clone());
    let factory_repo = service.factory_repo.clone();
    let build: Build = Box::new(move |state: &State| {
        let named = same_as.and_then(|bug| state.tasks.get(&bug));
        let repo = match named {
            Some(bug) => bug.repo.clone(),
            None => bug_repo(state, factory_repo.as_ref())?,
        };
        Ok(EventBody::SurgeryOpened(SurgeryOpened {
            surgery_id: state.next_surgery_id(),
            reason,
            tried,
            same_as,
            bug_task: same_as.unwrap_or_else(|| state.next_task_id()),
            repo,
        }))
    });
    let (input, appended) = service
        .append(&r.idempotency_key, holder.actor(), build)
        .await?;
    if let EventBody::SurgeryOpened(e) = &input.body
        && (&e.reason, &e.tried, e.same_as) == (&r.reason, &r.tried, same_as)
    {
        return Ok(pb::SurgeryOpenReply {
            event_seq: input.seq,
            duplicate: matches!(appended, Appended::Duplicate(_)),
            surgery_id: e.surgery_id.to_string(),
            bug_task: e.bug_task.to_string(),
        });
    }
    Err(operator::key_is_taken(&input))
}

pub(crate) async fn close(
    service: &OperatorService,
    request: Request<pb::SurgeryCloseRequest>,
) -> Result<pb::SurgeryCloseReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let surgery_id: SurgeryId = operator::id(&r.surgery_id)?;
    let outcome = match r.outcome.as_str() {
        "resolved" => SurgeryOutcome::Resolved,
        "failed" => SurgeryOutcome::Failed,
        "escalated" => SurgeryOutcome::Escalated,
        other => {
            return Err(invalid(format!(
                "the outcome {other:?} is not resolved, failed or escalated"
            )));
        }
    };
    let length = r.detail.chars().count();
    if length > MAX_SHOWN_REASON {
        return Err(invalid(format!(
            "--detail has {length} characters, at most {MAX_SHOWN_REASON}"
        )));
    }
    let command = EventBody::SurgeryClosed(SurgeryClosed {
        surgery_id,
        outcome,
        detail: r.detail.trim().to_owned(),
    });
    let (input, duplicate) = service
        .record_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    Ok(pb::SurgeryCloseReply {
        event_seq: input.seq,
        duplicate,
    })
}

/// The open ones first, then the closed ones; in both, the newest first.
pub(crate) fn list(state: &State) -> Vec<pb::SurgeryStatus> {
    let closed = state
        .surgeries
        .values()
        .rev()
        .filter(|s| s.closed.is_some());
    opened(state).chain(closed).map(shown).collect()
}

/// Those that are open, each with the start of what was tried: `core surgery list`
/// has all of it.
pub(crate) fn open_ones(state: &State) -> Vec<pb::SurgeryStatus> {
    let short = |surgery| {
        let mut shown = shown(surgery);
        link::cut(&mut shown.tried, TRIED_SHOWN);
        shown
    };
    opened(state).map(short).collect()
}

fn opened(state: &State) -> impl Iterator<Item = &Surgery> {
    let newest_first = state.surgeries.values().rev();
    newest_first.filter(|surgery| surgery.closed.is_none())
}

fn shown(surgery: &Surgery) -> pb::SurgeryStatus {
    let open = pb::SurgeryStatus {
        surgery_id: surgery.surgery_id.to_string(),
        bug_task: surgery.bug_task.to_string(),
        opened_at: utc(surgery.opened_at),
        reason: surgery.reason.clone(),
        tried: surgery.tried.clone(),
        ..pb::SurgeryStatus::default()
    };
    match &surgery.closed {
        None => open,
        Some(closed) => pb::SurgeryStatus {
            outcome: crate::convert::wire_name(closed.outcome),
            closed_at: utc(closed.at),
            detail: closed.detail.clone(),
            ..open
        },
    }
}
