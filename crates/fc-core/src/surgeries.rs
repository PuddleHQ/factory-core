//! The record of a surgery on the running factory, and the commands that need one
//! (flow 8 §7.1, §7.2): what comes in, and what a person reads back.
//! `fc_domain::surgery` holds the refusals that need only the state.

mod direct;

use crate::config::OperatorActor;
use crate::operator::{self, MAX_SHOWN_REASON, OperatorService, check_shown_reason, invalid};
use crate::stops::utc;
use crate::writer::{self, Build};
use fc_domain::model::{SurgeryMode, SurgeryOutcome};
use fc_domain::payload::{AttemptKillRequested, HostRevoked, SurgeryClosed, SurgeryOpened};
use fc_domain::state::{Host, Refused};
use fc_domain::surgery::{Surgery, kill_command, revoke_command};
use fc_domain::{
    AttemptRef, EventBody, HostId, PoolId, RepoName, State, SurgeryId, TaskId, Timestamp,
};
use fc_proto::link;
use fc_proto::operator::v1 as pb;
use fc_store::Appended;
use std::collections::BTreeSet;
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
    let key = r.idempotency_key;
    check_shown_reason("a surgery", &r.reason)?;
    let direct = r.direct.as_ref();
    let direct = direct.map(|it| direct::read(it, writer::now()));
    let repair = direct.transpose().map_err(invalid)?;
    if r.tried.trim().is_empty() && repair.is_none() {
        return Err(invalid(
            "a surgery needs --tried: the ordinary actions that did not help. Without one, try \
             those first",
        ));
    }
    let (what, by_hand) = match &repair {
        None => ("--tried has", 0),
        Some(repair) => (
            "--tried, the steps and the versions have",
            repair.told().len(),
        ),
    };
    let length = r.tried.len() + by_hand;
    if length > TRIED_MAX {
        return Err(invalid(format!(
            "{what} {length} bytes, at most {TRIED_MAX}"
        )));
    }
    let same_as: Option<TaskId> = match r.same_as.as_str() {
        "" => None,
        task => Some(operator::id(task)?),
    };
    let loops: BTreeSet<Timestamp> = r.crash_loops.into_iter().map(Timestamp).collect();
    let mut loops = loops.into_iter();
    let (crash_loop, other_crash_loops) = (loops.next(), loops.collect::<Vec<_>>());
    let mode = match repair {
        Some(_) => SurgeryMode::Direct,
        None => SurgeryMode::Commands,
    };
    // The core gives the rest.
    let told = move |surgery_id, bug_task, repo| SurgeryOpened {
        surgery_id,
        reason: r.reason.clone(),
        tried: r.tried.clone(),
        same_as,
        bug_task,
        repo,
        crash_loop,
        other_crash_loops: other_crash_loops.clone(),
        mode,
        repair: repair.clone(),
    };
    let opened = told.clone();
    let factory_repo = service.factory_repo.clone();
    let build: Build = Box::new(move |state: &State| {
        let named = same_as.and_then(|bug| state.tasks.get(&bug));
        let repo = match named {
            Some(bug) => bug.repo.clone(),
            None => bug_repo(state, factory_repo.as_ref())?,
        };
        let bug_task = same_as.unwrap_or_else(|| state.next_task_id());
        let opened = opened(state.next_surgery_id(), bug_task, repo);
        Ok(EventBody::SurgeryOpened(opened))
    });
    let (input, appended) = service.append(&key, holder.actor(), build).await?;
    if let EventBody::SurgeryOpened(e) = &input.body
        && *e == told(e.surgery_id, e.bug_task, e.repo.clone())
    {
        return Ok(pb::SurgeryOpenReply {
            event_seq: input.seq,
            duplicate: matches!(appended, Appended::Duplicate(_)),
            surgery_id: e.surgery_id.to_string(),
            bug_task: e.bug_task.to_string(),
            repaired_before: repaired_before(&service.state(), e),
        });
    }
    Err(operator::key_is_taken(&input))
}

/// The crash loops of `opened` that belong to an earlier surgery: the state keeps the
/// first one of each. Whether its bug has ended is as of now, also for a retry.
fn repaired_before(state: &State, opened: &SurgeryOpened) -> Vec<pb::RepairedBefore> {
    let before = opened.crash_loops().filter_map(|at| {
        let first = state.crash_loops.get(&at)?.surgery?;
        let first = state.surgeries.get(&first)?;
        let bug = state.tasks.get(&first.bug_task);
        (first.surgery_id != opened.surgery_id).then(|| pb::RepairedBefore {
            crash_loop: at.0,
            surgery_id: first.surgery_id.to_string(),
            bug_task: first.bug_task.to_string(),
            bug_ended: bug.is_none_or(|bug| bug.state.is_terminal()),
        })
    });
    before.collect()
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
    let (input, appended) = service
        .append_as_is(&r.idempotency_key, holder.actor(), command)
        .await?;
    let taken_back = appended.events().iter().filter_map(|event| {
        let EventBody::TaskUnstickCancelled(cancelled) = &event.body else {
            return None;
        };
        Some(cancelled.task_id.to_string())
    });
    Ok(pb::SurgeryCloseReply {
        event_seq: input.seq,
        duplicate: matches!(appended, Appended::Duplicate(_)),
        taken_back: taken_back.collect(),
    })
}

/// The surgery that a command names. What a command without one needs is said by
/// `State::admit`, which knows the open ones.
pub(crate) fn named(surgery: &str) -> Result<Option<SurgeryId>, Status> {
    match surgery {
        "" => Ok(None),
        id => operator::id(id).map(Some),
    }
}

/// `State::needs_surgery`. Its refusal says how to open one, so it also says when that
/// would be refused.
pub(crate) fn needed(
    state: &State,
    id: Option<SurgeryId>,
    command: &str,
    factory_repo: Option<&RepoName>,
) -> Result<SurgeryId, String> {
    let needed = state.needs_surgery(id, command);
    needed.map_err(|Refused(why)| match bug_repo(state, factory_repo) {
        Ok(_) => why,
        Err(not_now) => {
            format!("{why}. No surgery that needs a new bug can be opened yet: {not_now}")
        }
    })
}

/// `J-41/2`, as `core status` writes an attempt.
fn attempt(text: &str) -> Result<AttemptRef, Status> {
    let read = text.split_once('/').and_then(|(job, no)| {
        Some(AttemptRef {
            job_id: job.parse().ok()?,
            attempt: no.parse().ok()?,
        })
    });
    read.filter(|at| at.to_string() == text).ok_or_else(|| {
        invalid(format!(
            "{text:?} is not an attempt: write its job and its number, as J-41/2"
        ))
    })
}

pub(crate) async fn kill(
    service: &OperatorService,
    request: Request<pb::AttemptKillRequest>,
) -> Result<pb::AttemptKillReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let at = attempt(&r.attempt)?;
    check_shown_reason("a kill", &r.reason)?;
    let surgery_id = named(&r.surgery_id)?;
    let reason = r.reason.clone();
    let factory_repo = service.factory_repo.clone();
    let build: Build = Box::new(move |state: &State| {
        state.can_kill(at).map_err(|refused| refused.0)?;
        let command = kill_command(at);
        Ok(EventBody::AttemptKillRequested(AttemptKillRequested {
            at,
            surgery_id: needed(state, surgery_id, &command, factory_repo.as_ref())?,
            reason,
        }))
    });
    let (input, appended) = service
        .append(&r.idempotency_key, holder.actor(), build)
        .await?;
    if !matches!(&input.body, EventBody::AttemptKillRequested(e)
        if (e.at, Some(e.surgery_id), &e.reason) == (at, surgery_id, &r.reason))
    {
        return Err(operator::key_is_taken(&input));
    }
    let told = appended.events().iter().find_map(|event| {
        if let EventBody::AttemptKillOrdered(order) = &event.body
            && order.at == at
        {
            Some(order.host_id.to_string())
        } else {
            None
        }
    });
    Ok(pb::AttemptKillReply {
        event_seq: input.seq,
        duplicate: matches!(appended, Appended::Duplicate(_)),
        told: told.unwrap_or_default(),
    })
}

/// The pool whose usage only the revoked host reported.
fn unprobed<'s>(state: &'s State, revoked: &HostId) -> Option<&'s PoolId> {
    let pool = state.hosts.get(revoked)?.usage_probe_pool.as_ref()?;
    let mut others = state.hosts.values().filter(|host| !host.is_revoked());
    (!others.any(|host| host.usage_probe_pool.as_ref() == Some(pool))).then_some(pool)
}

pub(crate) async fn revoke(
    service: &OperatorService,
    request: Request<pb::HostRevokeRequest>,
) -> Result<pb::HostRevokeReply, Status> {
    let holder = service.holder(&request)?;
    let r = request.into_inner();
    let host_id = HostId(r.host_id);
    check_shown_reason("a revoke", &r.reason)?;
    let surgery_id = named(&r.surgery_id)?;
    let command = EventBody::HostRevoked(HostRevoked {
        host_id: host_id.clone(),
        surgery_id,
        reason: r.reason,
    });
    let build = command.clone();
    let is_free = holder == OperatorActor::User;
    let of = host_id.clone();
    let factory_repo = service.factory_repo.clone();
    let build: Build = Box::new(move |state: &State| {
        state.can_revoke(&of).map_err(|refused| refused.0)?;
        if surgery_id.is_some() || !is_free {
            let command = revoke_command(&of);
            needed(state, surgery_id, &command, factory_repo.as_ref())?;
        }
        Ok(build)
    });
    let (input, appended) = service
        .append(&r.idempotency_key, holder.actor(), build)
        .await?;
    operator::same_command(&input, &command)?;
    let state = service.state();
    let ended = appended.events().iter().filter_map(|event| {
        let EventBody::DeathClassified(death) = &event.body else {
            return None;
        };
        let was_there = state
            .attempt(death.at)
            .is_some_and(|a| a.host_id == host_id);
        was_there.then(|| death.at.to_string())
    });
    let probed = unprobed(&state, &host_id);
    Ok(pb::HostRevokeReply {
        event_seq: input.seq,
        duplicate: matches!(appended, Appended::Duplicate(_)),
        ended: ended.collect(),
        usage_probe_pool: probed.map_or_else(String::new, |pool| pool.0.clone()),
        none_left: state.hosts.values().all(Host::is_revoked),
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
        link::cut(&mut shown.repaired, TRIED_SHOWN);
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
        repaired: surgery
            .repair
            .as_ref()
            .map_or_else(String::new, direct::shown),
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
