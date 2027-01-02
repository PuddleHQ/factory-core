//! The Operator server behind the `core` CLI (J86). Each command is checked
//! at this boundary, then recorded by the writer under `op/<client key>`: a
//! retried key returns the first result with `duplicate` set.

use crate::config::{OperatorActor, OperatorToken, token_hash};
use crate::convert::{KEY_SEGMENT_MAX, wire_name, wire_tag};
use crate::decisions;
use crate::hostlink::{bearer, write_status};
use crate::page::sessions::Sessions;
use crate::queue;
use crate::stops::{self, End, utc};
use crate::surgeries;
use crate::writer::{Build, Writer, keyed, now};
use fc_domain::binding::Waiter;
use fc_domain::decision::DraftSubject;
use fc_domain::model::{
    Alert, AlertKind, DepCause, Edge, Footprint, JobState, Priority, ReviewSubject, ReviewVerdict,
    TaskKind, TaskSource, TaskState, TasklessWork, TransitionCause,
};
use fc_domain::payload::{
    Answer, EffectRetried, HostEnrolled, Investigated, InvestigationVerdict, Judged,
    JudgmentRecorded, PrClose, Repeats, RepoEnrolled, StopCleared, StopSet, TaskCreated,
    TaskDepChanged, TaskDropRequested, TaskPriorityChanged, TaskUnstuck,
};
use fc_domain::placement::{Board, Candidate};
use fc_domain::state::{Close, FailingEffect, Host, Job, LandingRecord, Owner, State, Task};
use fc_domain::surgery::start_of_unstick;
use fc_domain::{
    Actor, Bp, Event, EventBody, HostId, Intent, JobId, JudgmentId, NoReview, ParseIdError, PoolId,
    PrRef, RepoName, Span, TaskId, knobs,
};
use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::Operator;
use fc_store::Appended;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::{Arc, OnceLock};
use tokio::sync::watch;
use tonic::{Request, Response, Status};

pub struct OperatorService {
    writer: Writer,
    tokens: Vec<OperatorToken>,
    dev_mode: bool,
    pub(crate) factory_repo: Option<RepoName>,
    /// The name and the port of the page, once the core serves it.
    pub(crate) page: OnceLock<String>,
    pub(crate) sessions: Sessions,
}

impl OperatorService {
    #[must_use]
    pub fn new(
        writer: Writer,
        tokens: Vec<OperatorToken>,
        dev_mode: bool,
        factory_repo: Option<RepoName>,
    ) -> Self {
        Self {
            writer,
            tokens,
            dev_mode,
            factory_repo,
            page: OnceLock::new(),
            sessions: Sessions::default(),
        }
    }

    /// Whose token the request has.
    pub(crate) fn holder<T>(&self, request: &Request<T>) -> Result<OperatorActor, Status> {
        let hash = token_hash(bearer(request.metadata())?);
        self.tokens
            .iter()
            .find(|t| t.hash == hash)
            .map(|t| t.actor)
            .ok_or_else(|| Status::unauthenticated("unknown operator token"))
    }

    /// The token decides the recorded actor: the user's or the driver's.
    fn actor<T>(&self, request: &Request<T>) -> Result<Actor, Status> {
        self.holder(request).map(OperatorActor::actor)
    }

    pub(crate) fn state(&self) -> Arc<State> {
        self.writer.state()
    }

    /// The state after each change of it.
    pub(crate) fn watch(&self) -> watch::Receiver<Arc<State>> {
        self.writer.watch()
    }

    /// The actor of a command about a STOP, which the driver may not give
    /// (F4-J21).
    fn user<T>(&self, request: &Request<T>) -> Result<Actor, Status> {
        let actor = self.actor(request)?;
        if actor == Actor::User {
            return Ok(actor);
        }
        Err(Status::permission_denied(
            "only the user sets or clears a STOP: ask the user",
        ))
    }

    /// Records the command and returns the recorded input with whether it
    /// was a duplicate.
    async fn record(
        &self,
        idem_key: &str,
        actor: Actor,
        build: Build,
    ) -> Result<(Event, bool), Status> {
        let (input, appended) = self.append(idem_key, actor, build).await?;
        Ok((input, matches!(appended, Appended::Duplicate(_))))
    }

    /// As `record`, for a command that needs nothing of the state. A key that
    /// was first used for another event is refused.
    pub(crate) async fn record_as_is(
        &self,
        idem_key: &str,
        actor: Actor,
        command: EventBody,
    ) -> Result<(Event, bool), Status> {
        let (input, appended) = self.append_as_is(idem_key, actor, command).await?;
        Ok((input, matches!(appended, Appended::Duplicate(_))))
    }

    /// As `record_as_is`, with everything that the core decided on the command.
    pub(crate) async fn append_as_is(
        &self,
        idem_key: &str,
        actor: Actor,
        command: EventBody,
    ) -> Result<(Event, Appended), Status> {
        let build = command.clone();
        let build: Build = Box::new(move |_| Ok(build));
        let (input, appended) = self.append(idem_key, actor, build).await?;
        same_command(&input, &command)?;
        Ok((input, appended))
    }

    /// As `record`, with everything that the core decided on the command.
    pub(crate) async fn append(
        &self,
        idem_key: &str,
        actor: Actor,
        build: Build,
    ) -> Result<(Event, Appended), Status> {
        if idem_key.is_empty() {
            return Err(Status::invalid_argument("an idempotency key is required"));
        }
        check_key_text("an idempotency key", idem_key)?;
        let key = format!("op/{idem_key}");
        let appended = self
            .writer
            .command(key.clone(), actor, build)
            .await
            .map_err(write_status)?;
        let input = keyed(&appended, &key)
            .cloned()
            .ok_or_else(|| Status::internal("the command was not recorded"))?;
        Ok((input, appended))
    }
}

pub(crate) fn invalid(why: impl Into<String>) -> Status {
    Status::invalid_argument(why.into())
}

/// An id as the core writes it. The parser of the domain also takes `T-01` and
/// `T-+1`. It stays so, because the log keeps the text of a result, and a
/// replay reads the `deps` in it again.
pub(crate) fn id<T>(text: &str) -> Result<T, Status>
where
    T: std::str::FromStr<Err = ParseIdError> + std::fmt::Display,
{
    let id: T = text
        .parse()
        .map_err(|e: ParseIdError| invalid(e.to_string()))?;
    let written = id.to_string();
    if written == text {
        Ok(id)
    } else {
        Err(invalid(format!("{text:?} is not an id: write {written}")))
    }
}

pub(crate) fn judgment_id(text: &str) -> Result<JudgmentId, Status> {
    id(text)
}

/// The longest reason that `core status` shows on a line, of a drop or a STOP,
/// in characters. The reason of an `unstick`, which a worker reads as its
/// instructions, may be far longer.
pub(crate) const MAX_SHOWN_REASON: usize = 1_000;

/// Checks the reason of `command`, which `core status` shows.
pub(crate) fn check_shown_reason(command: &str, reason: &str) -> Result<(), Status> {
    if reason.trim().is_empty() {
        return Err(invalid(format!("{command} needs --reason")));
    }
    let length = reason.chars().count();
    if length > MAX_SHOWN_REASON {
        return Err(invalid(format!(
            "a reason has at most {MAX_SHOWN_REASON} characters, and this one has {length}"
        )));
    }
    Ok(())
}

fn priority(text: &str) -> Result<Priority, Status> {
    match text {
        "P0" => Ok(Priority::P0),
        "P1" => Ok(Priority::P1),
        "P2" => Ok(Priority::P2),
        "P3" => Ok(Priority::P3),
        other => Err(invalid(format!("priority {other:?} is not P0..P3"))),
    }
}

/// Refuses to answer `requested` with the record of another request, which
/// used the key first: another command, or the same with other arguments.
pub(crate) fn same_command(recorded: &Event, requested: &EventBody) -> Result<(), Status> {
    if recorded.body == *requested {
        return Ok(());
    }
    Err(key_is_taken(recorded))
}

pub(crate) fn key_is_taken(recorded: &Event) -> Status {
    Status::failed_precondition(format!(
        "this request did nothing: the key was first used by event {}, with another command or \
         other arguments. Use a new key",
        recorded.seq
    ))
}

/// Whether the core dropped the task, from what it appended for the request
/// `seq`. An older core also recorded a request whose tick had launched the
/// task, and its key still answers for it. This core refuses such a request
/// and records nothing (F2-J52).
fn dropped(events: &[Event], seq: u64, task_id: TaskId) -> Result<(), Status> {
    let ends = |event: &Event| {
        matches!(&event.body, EventBody::TaskStateChanged(change)
            if change.task_id == task_id && change.cause == TransitionCause::Dropped)
    };
    if events.iter().any(ends) {
        return Ok(());
    }
    Err(Status::failed_precondition(format!(
        "event {seq} did not drop {task_id}: the task launched before the core applied it. Wait \
         for the end of the run, then drop it again under a new key"
    )))
}

/// The pull requests that the core closes for the drop that appended `events`.
fn closes(events: &[Event]) -> Vec<String> {
    let of = |event: &Event| {
        let EventBody::PrCloseRequested(asked) = &event.body else {
            return None;
        };
        Some(asked.pr_ref().to_string())
    };
    events.iter().filter_map(of).collect()
}

/// The pull request that gets no other fix round after the drop of the row
/// (F6-J171). Empty for a row that repairs none.
fn unrepaired(state: &State, task_id: TaskId) -> String {
    let fix = state
        .tasks
        .get(&task_id)
        .and_then(|row| row.fix_of.as_ref());
    fix.map_or_else(String::new, |fix| fix.pr_ref().to_string())
}

pub(crate) fn task_kind(text: &str) -> Result<TaskKind, String> {
    match text {
        "worker" => Ok(TaskKind::Worker),
        other => Err(format!("kind {other:?}: the skeleton runs worker")),
    }
}

/// Checks the length of a text that becomes a part of an event's key. The store
/// indexes the key, and a longer entry can end the core (`key_segment`).
fn check_key_text(what: &str, text: &str) -> Result<(), Status> {
    let bytes = text.len();
    if bytes > KEY_SEGMENT_MAX {
        return Err(invalid(format!(
            "{what} has at most {KEY_SEGMENT_MAX} bytes, and this one has {bytes}"
        )));
    }
    Ok(())
}

/// A host name is also its id and a key segment.
fn host_name(name: &str) -> Result<HostId, Status> {
    check_key_text("a host name", name)?;
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    ok.then(|| HostId(name.to_owned())).ok_or_else(|| {
        invalid(format!(
            "host name {name:?} must be lowercase letters, digits and '-'"
        ))
    })
}

/// Random bytes from the OS, in hex.
pub(crate) fn random_hex<const BYTES: usize>() -> std::io::Result<String> {
    let mut bytes = [0u8; BYTES];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(crate::hex(&bytes))
}

pub(crate) fn new_secret() -> Result<String, Status> {
    random_hex::<32>().map_err(|e| Status::internal(format!("reading /dev/urandom: {e}")))
}

/// The most bytes of prose that one command brings into an `Assign`: the
/// reason of an `unstick`, or the title and the text of a task. It is the
/// 256 KB of an ingested document (F6-J57, F5-J65).
const MAX_PROSE: usize = 256_000;

/// GitHub's longest owner and repository names, in bytes.
const MAX_OWNER: usize = 39;
const MAX_REPO: usize = 100;

/// Passes `owner/repo` as GitHub names a repository: an owner of ASCII
/// letters, digits, `-` and `_`, and a name of those and `.` that is not
/// `.` or `..` and does not end in `.git`. Any other name is one that no
/// call could reach. Only this
/// command holds a name to the rule: a log that enrolled another name
/// before the rule replays as it was recorded (F6-J21).
fn check_repo(repo: &str) -> Result<(), Status> {
    repo_fault(repo).map_err(|why| invalid(format!("{repo:?} {why}")))
}

/// As `check_repo`, and the error does not have the name in it: in a config a secret can
/// stand in its place.
pub(crate) fn repo_fault(repo: &str) -> Result<(), String> {
    let (owner, name) = repo
        .split_once('/')
        .filter(|(owner, name)| !owner.is_empty() && !name.is_empty() && !name.contains('/'))
        .ok_or("is not owner/repo")?;
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let why = if !owner.chars().all(word) {
        "its owner has a character other than a letter, a digit, '-' or '_'"
    } else if !name.chars().all(|c| word(c) || c == '.') {
        "its name has a character other than a letter, a digit, '-', '_' or '.'"
    } else if name == "." || name == ".." {
        "its name is '.' or '..'"
    } else if name.to_ascii_lowercase().ends_with(".git") {
        "its name ends in '.git'"
    } else if owner.len() > MAX_OWNER || name.len() > MAX_REPO {
        "its owner is longer than 39 bytes or its name longer than 100"
    } else {
        return Ok(());
    };
    Err(format!("is not a repository on GitHub: {why}"))
}

#[tonic::async_trait]
impl Operator for OperatorService {
    async fn repo_add(
        &self,
        request: Request<pb::RepoAddRequest>,
    ) -> Result<Response<pb::RepoAddReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        check_repo(&r.repo)?;
        // An empty branch is the domain's to refuse: no name is assumed.
        if !r.integration_branch.is_empty() {
            fc_proto::branch::check(&r.integration_branch)
                .map_err(|why| invalid(format!("integration branch {why}")))?;
        }
        if self.dev_mode && r.installation_id.is_some() {
            return Err(invalid(
                "the dev credential mode takes no --installation-id (J105)",
            ));
        }
        let enrolled = EventBody::RepoEnrolled(RepoEnrolled {
            repo: RepoName(r.repo),
            integration_branch: r.integration_branch,
            installation_id: r.installation_id,
            spec_paths: r.spec_paths,
            own: true,
        });
        let (input, duplicate) = self
            .record(&r.idempotency_key, actor, Box::new(move |_| Ok(enrolled)))
            .await?;
        Ok(Response::new(pb::RepoAddReply {
            event_seq: input.seq,
            duplicate,
        }))
    }

    async fn host_add(
        &self,
        request: Request<pb::HostAddRequest>,
    ) -> Result<Response<pb::HostAddReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let host_id = host_name(&r.name)?;
        let token = format!("fch_{}", new_secret()?);
        let enrolled = EventBody::HostEnrolled(HostEnrolled {
            host_id: host_id.clone(),
            name: r.name,
            tags: r.tags.into_iter().collect(),
            token_hash: token_hash(&token),
            usage_probe_pool: Some(r.usage_probe_pool)
                .filter(|p| !p.is_empty())
                .map(PoolId),
            load_ceiling_pct: r.load_ceiling_pct,
            max_jobs: r.max_jobs,
        });
        let (input, duplicate) = self
            .record(&r.idempotency_key, actor, Box::new(move |_| Ok(enrolled)))
            .await?;
        let host_id = if let EventBody::HostEnrolled(e) = &input.body {
            e.host_id.clone()
        } else {
            host_id
        };
        Ok(Response::new(pb::HostAddReply {
            event_seq: input.seq,
            duplicate,
            host_id: host_id.0,
            // Shown once (J57): a retry cannot recover it.
            enrolment_token: if duplicate { String::new() } else { token },
        }))
    }

    async fn task_add(
        &self,
        request: Request<pb::TaskAddRequest>,
    ) -> Result<Response<pb::TaskAddReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let kind = task_kind(&r.kind).map_err(invalid)?;
        let goal = match r.lane {
            Some(pb::task_add_request::Lane::Goal(goal)) => Some(id(&goal)?),
            Some(pb::task_add_request::Lane::Maintenance(true)) => None,
            _ => return Err(invalid("a task needs --goal <id> or --maintenance")),
        };
        let priority = priority(&r.priority)?;
        if r.title.trim().is_empty() {
            return Err(invalid("a task needs a title"));
        }
        let prose = r.title.len() + r.text.len();
        if prose > MAX_PROSE {
            return Err(invalid(format!(
                "the title and the text of a task have {prose} bytes, at most {MAX_PROSE}"
            )));
        }
        let deps = r
            .deps
            .iter()
            .map(|dep| id(dep).map(Edge::done))
            .collect::<Result<_, _>>()?;
        let repo = RepoName(r.repo);
        let footprint = Footprint {
            files: r.footprint_files,
            area: r.footprint_area.trim().to_owned(),
        };
        footprint.check().map_err(invalid)?;
        let (title, text, tags) = (r.title, r.text, r.tags);
        let build: Build = Box::new(move |state: &State| {
            Ok(EventBody::TaskCreated(TaskCreated {
                task_id: state.next_task_id(),
                repo,
                title,
                text,
                kind,
                goal,
                priority,
                footprint,
                required_tags: tags.into_iter().collect(),
                deps,
                needs: Vec::new(),
                source: TaskSource::Cli,
                fix_of: None,
                rulings: Vec::new(),
            }))
        });
        let (input, duplicate) = self.record(&r.idempotency_key, actor, build).await?;
        let task_id = if let EventBody::TaskCreated(e) = &input.body {
            e.task_id.to_string()
        } else {
            String::new()
        };
        Ok(Response::new(pb::TaskAddReply {
            event_seq: input.seq,
            duplicate,
            task_id,
        }))
    }

    async fn task_unstick(
        &self,
        request: Request<pb::TaskUnstickRequest>,
    ) -> Result<Response<pb::TaskUnstickReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let task_id = id(&r.task_id)?;
        if r.reason.trim().is_empty() {
            return Err(invalid("an unstick needs --reason"));
        }
        if r.reason.len() > MAX_PROSE {
            return Err(invalid(format!(
                "the reason of an unstick has {} bytes, at most {MAX_PROSE}",
                r.reason.len()
            )));
        }
        let surgery_id = surgeries::named(&r.surgery_id)?;
        let factory_repo = self.factory_repo.clone();
        let build: Build = Box::new(move |state: &State| {
            state.can_unstick(task_id).map_err(|refused| refused.0)?;
            let command = start_of_unstick(task_id);
            surgeries::needed(state, surgery_id, &command, factory_repo.as_ref())?;
            Ok(EventBody::TaskUnstuck(TaskUnstuck {
                task_id,
                reason: r.reason,
                surgery_id,
            }))
        });
        let (input, duplicate) = self.record(&r.idempotency_key, actor, build).await?;
        Ok(Response::new(pb::TaskUnstickReply {
            event_seq: input.seq,
            duplicate,
            stopped_by: stops::on_unstick(&self.writer.state(), task_id),
        }))
    }

    async fn task_drop(
        &self,
        request: Request<pb::TaskDropRequest>,
    ) -> Result<Response<pb::TaskDropReply>, Status> {
        // Both tokens may drop a task. Whether only the user may is open
        // question 2 of flow 4, and this is the place for that check.
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let task_id = id(&r.task_id)?;
        check_shown_reason("a drop", &r.reason)?;
        let requested = EventBody::TaskDropRequested(TaskDropRequested {
            task_id,
            reason: r.reason,
        });
        let command = requested.clone();
        let build: Build = Box::new(move |_| Ok(command));
        let (input, appended) = self.append(&r.idempotency_key, actor, build).await?;
        same_command(&input, &requested)?;
        dropped(appended.events(), input.seq, task_id)?;
        Ok(Response::new(pb::TaskDropReply {
            event_seq: input.seq,
            duplicate: matches!(appended, Appended::Duplicate(_)),
            closes: closes(appended.events()),
            unrepaired: unrepaired(&self.writer.state(), task_id),
        }))
    }

    async fn task_remove_dep(
        &self,
        request: Request<pb::TaskRemoveDepRequest>,
    ) -> Result<Response<pb::TaskRemoveDepReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let removed = EventBody::TaskDepChanged(TaskDepChanged {
            task_id: id(&r.task_id)?,
            dep: id(&r.dep)?,
            to: Vec::new(),
            cause: DepCause::Removed,
        });
        let (input, duplicate) = self
            .record_as_is(&r.idempotency_key, actor, removed)
            .await?;
        Ok(Response::new(pb::TaskRemoveDepReply {
            event_seq: input.seq,
            duplicate,
        }))
    }

    async fn task_set_priority(
        &self,
        request: Request<pb::TaskSetPriorityRequest>,
    ) -> Result<Response<pb::TaskSetPriorityReply>, Status> {
        // Both tokens may (F4-J6), as `task add` lets both make a P0 row.
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        let task_id = id(&r.task_id)?;
        let to = priority(&r.priority)?;
        let build: Build = Box::new(move |state| {
            let row = state.tasks.get(&task_id);
            Ok(EventBody::TaskPriorityChanged(TaskPriorityChanged {
                task_id,
                // The command on an unknown task is refused.
                from: row.map_or(to, |row| row.priority),
                to,
            }))
        });
        let (input, duplicate) = self.record(&r.idempotency_key, actor, build).await?;
        let changed = if let EventBody::TaskPriorityChanged(changed) = &input.body
            && changed.task_id == task_id
            && changed.to == to
        {
            changed
        } else {
            return Err(key_is_taken(&input));
        };
        let state = self.writer.state();
        let row = state.tasks.get(&task_id);
        Ok(Response::new(pb::TaskSetPriorityReply {
            event_seq: input.seq,
            duplicate,
            from: format!("{:?}", changed.from),
            to: format!("{:?}", changed.to),
            standing: row.map_or_else(String::new, |row| standing(&state, row, to)),
        }))
    }

    async fn effect_retry(
        &self,
        request: Request<pb::EffectRetryRequest>,
    ) -> Result<Response<pb::EffectRetryReply>, Status> {
        let actor = self.actor(&request)?;
        let r = request.into_inner();
        if r.reason.trim().is_empty() {
            return Err(invalid("an effect retry needs --reason"));
        }
        let retried = EventBody::EffectRetried(EffectRetried { reason: r.reason });
        let (input, duplicate) = self
            .record(&r.idempotency_key, actor, Box::new(move |_| Ok(retried)))
            .await?;
        Ok(Response::new(pb::EffectRetryReply {
            event_seq: input.seq,
            duplicate,
        }))
    }

    async fn stop_set(
        &self,
        request: Request<pb::StopSetRequest>,
    ) -> Result<Response<pb::StopSetReply>, Status> {
        let actor = self.user(&request)?;
        let r = request.into_inner();
        let scope = stops::scope(&r.scope).map_err(invalid)?;
        let end: End = r.until.parse().map_err(invalid)?;
        check_shown_reason("a STOP", &r.reason)?;
        let reason = r.reason.clone();
        let requested = scope.clone();
        // Only a new key gets here, so a retry after the end has its answer.
        let build: Build = Box::new(move |state| {
            let now = now();
            let until = end.after(now);
            // The clock of the rules never goes back, so it can be ahead.
            let clock = state.now.max(now);
            if until <= clock {
                return Err(format!(
                    "a STOP needs an end after now, and {} has passed: the clock of the core says \
                     {}",
                    utc(until),
                    utc(clock)
                ));
            }
            Ok(EventBody::StopSet(StopSet {
                scope: requested,
                until,
                reason,
            }))
        });
        let (input, duplicate) = self.record(&r.idempotency_key, actor, build).await?;
        let set = if let EventBody::StopSet(set) = &input.body
            && set.scope == scope
            && set.reason == r.reason
            && end.gave(set.until, input.recorded_at)
        {
            set
        } else {
            return Err(key_is_taken(&input));
        };
        Ok(Response::new(pb::StopSetReply {
            event_seq: input.seq,
            duplicate,
            scope: scope.to_string(),
            until: utc(set.until),
            effect: stops::effect(&self.writer.state(), set),
        }))
    }

    async fn stop_clear(
        &self,
        request: Request<pb::StopClearRequest>,
    ) -> Result<Response<pb::StopClearReply>, Status> {
        let actor = self.user(&request)?;
        let r = request.into_inner();
        let scope = stops::scope(&r.scope).map_err(invalid)?;
        let cleared = EventBody::StopCleared(StopCleared {
            scope: scope.clone(),
        });
        let (input, duplicate) = self
            .record_as_is(&r.idempotency_key, actor, cleared)
            .await?;
        Ok(Response::new(pb::StopClearReply {
            event_seq: input.seq,
            duplicate,
            newer: stops::newer(&self.writer.state(), &scope),
        }))
    }

    async fn decision_answer(
        &self,
        request: Request<pb::DecisionAnswerRequest>,
    ) -> Result<Response<pb::DecisionAnswerReply>, Status> {
        decisions::answer(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn decision_mark_fundamental(
        &self,
        request: Request<pb::DecisionMarkRequest>,
    ) -> Result<Response<pb::DecisionMarkReply>, Status> {
        decisions::mark(
            self,
            self.holder(&request)?,
            request.into_inner(),
            EventBody::DecisionMarkedFundamental,
        )
        .await
        .map(Response::new)
    }

    async fn decision_mark_irreversible(
        &self,
        request: Request<pb::DecisionMarkRequest>,
    ) -> Result<Response<pb::DecisionMarkReply>, Status> {
        decisions::mark(
            self,
            self.holder(&request)?,
            request.into_inner(),
            EventBody::DecisionMarkedIrreversible,
        )
        .await
        .map(Response::new)
    }

    async fn decision_redraft(
        &self,
        request: Request<pb::DecisionRedraftRequest>,
    ) -> Result<Response<pb::DecisionRedraftReply>, Status> {
        decisions::redraft(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn decision_steer(
        &self,
        request: Request<pb::DecisionSteerRequest>,
    ) -> Result<Response<pb::DecisionSteerReply>, Status> {
        decisions::steer(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn decision_defer(
        &self,
        request: Request<pb::DecisionDeferRequest>,
    ) -> Result<Response<pb::DecisionDeferReply>, Status> {
        decisions::defer(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn decision_withdraw(
        &self,
        request: Request<pb::DecisionWithdrawRequest>,
    ) -> Result<Response<pb::DecisionWithdrawReply>, Status> {
        decisions::withdraw(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn judgment_flag(
        &self,
        request: Request<pb::JudgmentFlagRequest>,
    ) -> Result<Response<pb::JudgmentFlagReply>, Status> {
        decisions::flag(self, self.holder(&request)?, request.into_inner())
            .await
            .map(Response::new)
    }

    async fn status(
        &self,
        request: Request<pb::StatusRequest>,
    ) -> Result<Response<pb::StatusReply>, Status> {
        self.actor(&request)?;
        let state = self.writer.state();
        let bug_repo = surgeries::bug_repo(&state, self.factory_repo.as_ref());
        Ok(Response::new(pb::StatusReply {
            no_surgery: bug_repo.err().unwrap_or_default(),
            ..status(&state)
        }))
    }

    async fn queue(
        &self,
        request: Request<pb::QueueRequest>,
    ) -> Result<Response<pb::QueueReply>, Status> {
        self.actor(&request)?;
        Ok(Response::new(queue::reply(&self.writer.state())))
    }

    async fn page_link(
        &self,
        request: Request<pb::PageLinkRequest>,
    ) -> Result<Response<pb::PageLinkReply>, Status> {
        let by = self.holder(&request)?;
        let host = self.page.get().ok_or_else(|| {
            Status::failed_precondition(
                "the core serves no page: core.toml has no [page], or the core said at its start \
                 why it cannot",
            )
        })?;
        let code = new_secret()?;
        let last = self.sessions.link(by, &code);
        let again = last.as_ref().and_then(|last| last.again);
        Ok(Response::new(pb::PageLinkReply {
            url: format!("http://{host}/login#code={code}"),
            person: by.person().name().to_owned(),
            last_session_began: last.map(|last| utc(last.began)).unwrap_or_default(),
            last_link_used_again: again.map(utc).unwrap_or_default(),
        }))
    }

    async fn decision_list(
        &self,
        request: Request<pb::DecisionListRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        decisions::list(self, self.holder(&request)?, request.get_ref()).map(Response::new)
    }

    async fn decision_next(
        &self,
        request: Request<pb::DecisionNextRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        decisions::next(self, self.holder(&request)?, request.get_ref()).map(Response::new)
    }

    async fn decision_show(
        &self,
        request: Request<pb::DecisionShowRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        decisions::show(self, self.holder(&request)?, &request.into_inner()).map(Response::new)
    }

    async fn surgery_open(
        &self,
        request: Request<pb::SurgeryOpenRequest>,
    ) -> Result<Response<pb::SurgeryOpenReply>, Status> {
        surgeries::open(self, request).await.map(Response::new)
    }

    async fn attempt_kill(
        &self,
        request: Request<pb::AttemptKillRequest>,
    ) -> Result<Response<pb::AttemptKillReply>, Status> {
        surgeries::kill(self, request).await.map(Response::new)
    }

    async fn host_revoke(
        &self,
        request: Request<pb::HostRevokeRequest>,
    ) -> Result<Response<pb::HostRevokeReply>, Status> {
        surgeries::revoke(self, request).await.map(Response::new)
    }

    async fn surgery_close(
        &self,
        request: Request<pb::SurgeryCloseRequest>,
    ) -> Result<Response<pb::SurgeryCloseReply>, Status> {
        surgeries::close(self, request).await.map(Response::new)
    }

    async fn surgery_list(
        &self,
        request: Request<pb::SurgeryListRequest>,
    ) -> Result<Response<pb::SurgeryListReply>, Status> {
        self.actor(&request)?;
        let surgeries = surgeries::list(&self.writer.state());
        Ok(Response::new(pb::SurgeryListReply { surgeries }))
    }

    async fn judgment_show(
        &self,
        request: Request<pb::JudgmentShowRequest>,
    ) -> Result<Response<pb::JudgmentShowReply>, Status> {
        self.actor(&request)?;
        let id = judgment_id(&request.into_inner().judgment_id)?;
        let state = self.writer.state();
        let judgment = state
            .judgments
            .get(&id)
            .ok_or_else(|| Status::not_found(format!("no judgment {id}")))?;
        let flag = state.judgment_flags.get(&id);
        Ok(Response::new(pb::JudgmentShowReply {
            flagged_by: flag.map_or_else(String::new, |flag| flag.by.name().to_owned()),
            flag_reason: flag.map_or_else(String::new, |flag| flag.reason.to_string()),
            ..judgment_shown(judgment)
        }))
    }
}

fn judgment_shown(judgment: &JudgmentRecorded) -> pb::JudgmentShowReply {
    let shown = match &judgment.judged {
        Judged::Review {
            subject,
            verdict,
            previous,
            ..
        } => review_shown(judgment, subject, *verdict, previous),
        Judged::DecisionDraft {
            subject, verdict, ..
        } => plain_shown(draft_name(subject), *verdict),
        Judged::DecisionDefault {
            subject,
            verdict,
            rated,
            irreversible_options,
            evidence,
            ..
        } => pb::JudgmentShowReply {
            rated: rated.map(wire_name).unwrap_or_default(),
            irreversible_options: irreversible_options
                .iter()
                .map(ToString::to_string)
                .collect(),
            evidence: evidence.to_vec(),
            ..plain_shown(draft_name(subject), *verdict)
        },
        Judged::Investigation {
            subject,
            verdict,
            handoff,
            evidence,
            ..
        } => {
            let plain = plain_shown(investigated_name(subject), *verdict);
            match verdict {
                InvestigationVerdict::Plan => pb::JudgmentShowReply {
                    plan: evidence.to_vec(),
                    handoff: handoff.map(wire_name).unwrap_or_default(),
                    ..plain
                },
                InvestigationVerdict::NeedsRedesign => pb::JudgmentShowReply {
                    redesign_question: evidence.concat(),
                    ..plain
                },
                InvestigationVerdict::Task | InvestigationVerdict::Infrastructure => {
                    pb::JudgmentShowReply {
                        evidence: evidence.to_vec(),
                        ..plain
                    }
                }
            }
        }
    };
    pb::JudgmentShowReply {
        judgment_id: judgment.judgment_id.to_string(),
        kind: wire_tag(&judgment.judged),
        job_id: judgment.job_id.to_string(),
        reason: judgment.judged.reason().to_owned(),
        ..shown
    }
}

/// A judgment that has no findings.
fn plain_shown(subject: String, verdict: impl serde::Serialize) -> pb::JudgmentShowReply {
    pb::JudgmentShowReply {
        subject,
        verdict: wire_name(verdict),
        ..pb::JudgmentShowReply::default()
    }
}

fn draft_name(draft: &DraftSubject) -> String {
    format!("{} draft {}", draft.decision_id, draft.draft_no)
}

fn investigated_name(subject: &Investigated) -> String {
    match subject {
        Investigated::Deaths { task_id, job_id } => deaths_name(*task_id, *job_id),
        Investigated::Red {
            task_id,
            repo,
            pr,
            head_sha,
        } => format!("{repo}#{pr} of {task_id} at {head_sha}"),
    }
}

fn deaths_name(task_id: TaskId, job_id: JobId) -> String {
    format!("the deaths of {task_id} in {job_id}")
}

fn review_shown(
    judgment: &JudgmentRecorded,
    subject: &ReviewSubject,
    verdict: ReviewVerdict,
    previous: &[Answer],
) -> pb::JudgmentShowReply {
    let answers = previous.iter().map(|answer| pb::JudgmentAnswer {
        finding: answer.finding.clone(),
        fixed: answer.fixed,
        why: answer.why.clone(),
    });
    let findings = judgment.findings().map(|(finding_id, finding)| {
        let (repeats, repeats_unknown) = match finding.repeats.clone() {
            Some(Repeats::Known(id)) => (id, String::new()),
            Some(Repeats::Unknown(named)) => (String::new(), named),
            None => Default::default(),
        };
        pb::JudgmentFinding {
            id: finding_id.to_string(),
            file: finding.file.clone(),
            line: finding.line,
            what: finding.what.clone(),
            why: finding.why.clone(),
            way_out: finding.way_out.clone(),
            blocking: finding.blocking,
            repeats,
            repeats_unknown,
        }
    });
    pb::JudgmentShowReply {
        subject: head_name(subject),
        verdict: wire_name(verdict),
        findings: findings.collect(),
        previous: answers.collect(),
        ..pb::JudgmentShowReply::default()
    }
}

/// What a job without a task works on.
pub(crate) fn subject_name(work: &TasklessWork) -> String {
    match work {
        TasklessWork::Review { subject } => head_name(subject),
        TasklessWork::DecisionDrafter { subject, .. } | TasklessWork::Judge { subject, .. } => {
            draft_name(subject)
        }
        TasklessWork::Investigator { subject, .. } => deaths_name(subject.task_id, subject.job_id),
    }
}

fn head_name(head: &ReviewSubject) -> String {
    format!("{}#{} at {}", head.repo, head.pr, head.head_sha)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a usage share in basis points stays far below 2^24, where f32 is exact"
)]
fn percent(share: Bp) -> f32 {
    share.0 as f32 / 100.0
}

/// How long a job without a task that failed stays in the status (flow 5 §11).
const FAILED_SHOWN: Span = Span::hours(24);

/// The jobs without a task that `pick` takes.
fn job_statuses(state: &State, waits: &Waits, pick: impl Fn(&Job) -> bool) -> Vec<pb::JobStatus> {
    let own = |job: &Job| {
        let Owner::Own {
            job: taskless,
            wait,
            ..
        } = &job.owner
        else {
            return None;
        };
        let attempt = job.attempts.last();
        Some(pb::JobStatus {
            job_id: job.job_id.to_string(),
            kind: wire_name(taskless.work.kind()),
            subject: subject_name(&taskless.work),
            priority: format!("{:?}", state.priority_of(taskless)),
            wait: waits.jobs.get(&job.job_id).cloned().unwrap_or_default(),
            attempt: attempt.map_or(0, |a| a.no),
            attempt_state: attempt.map_or_else(String::new, |a| wire_tag(&a.state)),
            host_id: attempt.map_or_else(String::new, |a| a.host_id.0.clone()),
            counted_deaths: job.counted_deaths,
            rejects: wait.rejects,
        })
    };
    let picked = state.jobs.values().filter(|job| pick(job));
    picked.filter_map(own).collect()
}

/// What holds each waiting row and job now, in words.
#[derive(Default)]
struct Waits {
    tasks: BTreeMap<TaskId, String>,
    jobs: BTreeMap<JobId, String>,
}

impl Waits {
    fn of(state: &State) -> Self {
        let mut waits = Self::default();
        for held in Board::of(state).held() {
            let reason = held.binding.words(state, utc);
            match held.waiter() {
                Waiter::Task { task_id } => waits.tasks.insert(task_id, reason),
                Waiter::Job { job_id } => waits.jobs.insert(job_id, reason),
            };
        }
        waits
    }
}

/// Where a row stands after a `set-priority` to `to`. A retried command can
/// get its answer after the end of the row, or after another change.
fn standing(state: &State, task: &Task, to: Priority) -> String {
    let waits = Waits::of(state);
    let wait = waits.tasks.get(&task.task_id).map_or("", String::as_str);
    let now = match &task.state {
        TaskState::Done { .. } | TaskState::Dropped { .. } => return "it has ended".into(),
        _ if task.unstick.is_some() => {
            format!("its unstick waits outside the queue and is tried before it: {wait}")
        }
        TaskState::Queued { .. } => in_queue(state, task, &waits)
            .unwrap_or_else(|| format!("it is no candidate yet: {wait}")),
        TaskState::Running => in_queue(state, task, &waits).unwrap_or_else(|| {
            of_a_fix_row(state, task).unwrap_or_else(|| {
                "it is running: its next launch goes by the new priority, and so do its reviews, \
                 unless a fix row pushed the head"
                    .into()
            })
        }),
        TaskState::Paused { .. } | TaskState::Blocked { .. } => in_queue(state, task, &waits)
            .or_else(|| {
                let wait = state.redesign_wait(task)?;
                Some(format!(
                    "it {wait}: the tasks that take its place get its priority"
                ))
            })
            .unwrap_or_else(|| {
                "it does not wait for a launch now: its next one goes by the new priority".into()
            }),
    };
    if task.priority == to {
        now
    } else {
        format!("a later command made it {:?}, and {now}", task.priority)
    }
}

/// Where a running row stands whose pull request has a head of a fix row in
/// review: that review goes by the priority of the fix row (F4-J81).
fn of_a_fix_row(state: &State, task: &Task) -> Option<String> {
    let (job, fix_row) = state.jobs.values().find_map(|job| {
        let Owner::Own { job: taskless, .. } = &job.owner else {
            return None;
        };
        let pr = taskless.work.review()?.pr_ref();
        let row = state.reviewed_row(taskless)?;
        let is_another =
            job.state == JobState::Active && task.prs.contains(&pr) && row.task_id != task.task_id;
        is_another.then_some((job.job_id, row.task_id))
    })?;
    Some(format!(
        "it is running: its next launch goes by the new priority. Its review {job} goes by the \
         priority of {fix_row}, which pushed the head"
    ))
}

/// The place of the row in the launch queue, or else of its review or of the
/// investigator of its deaths, in words.
fn in_queue(state: &State, task: &Task, waits: &Waits) -> Option<String> {
    let queue = Board::of(state).queue();
    let places = queue.iter().zip(1..);
    let mut of_the_row = places.filter_map(|(candidate, place)| {
        let (row, who, wait) = match candidate {
            Candidate::Row(row) => (*row, "it".into(), waits.tasks.get(&row.task_id)),
            Candidate::Job(job, taskless) => (
                state.row_behind(taskless)?,
                format!("its {} {}", taskless.work.kind(), job.job_id),
                waits.jobs.get(&job.job_id),
            ),
        };
        let wait = wait.map_or("", String::as_str);
        let of = queue.len();
        (row.task_id == task.task_id)
            .then(|| format!("{who} is number {place} of {of} in the queue: {wait}"))
    });
    of_the_row.next()
}

/// What the core has on each PR, found without a walk per row.
struct Prs<'a> {
    state: &'a State,
    landings: BTreeMap<&'a PrRef, &'a LandingRecord>,
    /// The PR and the verdict that hold back the review of the first PR.
    held: BTreeMap<&'a PrRef, (&'a PrRef, JudgmentId)>,
    /// The verdict on each head.
    verdicts: BTreeMap<Head<'a>, (JudgmentId, ReviewVerdict)>,
    /// The active review of each head.
    active: BTreeMap<Head<'a>, JobId>,
    waits: &'a Waits,
}

/// Repo, PR and commit.
type Head<'a> = (&'a RepoName, u64, &'a str);

impl<'a> Prs<'a> {
    fn of(state: &'a State, waits: &'a Waits) -> Self {
        let head = |head: &'a ReviewSubject| (&head.repo, head.pr, head.head_sha.as_str());
        let active = state.jobs.values().filter_map(|job| match &job.owner {
            Owner::Own { job: taskless, .. } if job.state == JobState::Active => {
                Some((head(taskless.work.review()?), job.job_id))
            }
            Owner::Own { .. } | Owner::Task { .. } => None,
        });
        let verdicts = state.judgments.values().filter_map(|judgment| {
            let review = judgment.judged.review()?;
            Some((head(review.subject), (judgment.judgment_id, review.verdict)))
        });
        Self {
            state,
            held: state.reviews_held(),
            landings: state.landings.iter().map(|l| (&l.pr, l)).collect(),
            verdicts: verdicts.collect(),
            active: active.collect(),
            waits,
        }
    }

    /// The review of the PR's current head (flow 6 §14): its verdict, its
    /// active job, or `none` with what holds it back.
    fn review(&self, landing: &LandingRecord) -> String {
        let pr = &landing.pr;
        let at = (&pr.repo, pr.number, landing.head_sha.as_str());
        if let Some((judgment_id, verdict)) = self.verdicts.get(&at) {
            return format!("{judgment_id} {}", wire_name(verdict));
        }
        let held = match self.state.review_due(pr) {
            // A repo that stopped to require `review` keeps the job it has.
            None | Some(Err(NoReview::NotRequired)) => {
                return self
                    .active
                    .get(&at)
                    .map_or_else(|| "none".into(), |job_id| self.active_review(*job_id));
            }
            Some(Ok(_) | Err(NoReview::Ended | NoReview::NotReady | NoReview::Judged)) => {
                return "none".into();
            }
            Some(Err(NoReview::Active { job_id })) => return self.active_review(job_id),
            Some(Err(NoReview::Cancelled { job_id })) => {
                format!("{job_id} is cancelled and has not ended")
            }
            Some(Err(NoReview::OtherHead { job_id })) => {
                format!("{job_id} of another head has not ended")
            }
            Some(Err(NoReview::LiveAttempt)) => "live attempt".into(),
            Some(Err(NoReview::UnstickWaits)) => "unstick waits".into(),
            Some(Err(NoReview::Precheck(rule))) => format!("{rule:?}"),
            Some(Err(NoReview::Failed { job_id, until })) => {
                format!("{job_id} failed, the next not before {}", utc(until))
            }
            Some(Err(NoReview::Spent)) => format!(
                "at least {} counted deaths in the failed reviews of the head",
                knobs::REVIEW_DEATHS_MAX
            ),
        };
        format!("none ({held})")
    }

    /// Between two attempts, what it waits for.
    fn active_review(&self, job_id: JobId) -> String {
        self.waits.jobs.get(&job_id).map_or_else(
            || format!("running {job_id}"),
            |wait| format!("{job_id} waits: {wait}"),
        )
    }

    fn gave_up_closing(&self, asked: &PrClose) -> bool {
        let failing = Intent::ClosePr(asked.clone())
            .effect()
            .and_then(|effect| self.state.failing(&effect));
        failing.is_some_and(FailingEffect::is_given_up)
    }

    fn status(&self, pr: &PrRef) -> pb::PrStatus {
        let landing = self.landings.get(pr);
        pb::PrStatus {
            repo: pr.repo.0.clone(),
            number: pr.number,
            landing_state: landing.map_or_else(String::new, |l| wire_name(l.state)),
            head_sha: landing.map_or_else(String::new, |l| l.head_sha.clone()),
            review_held_by: self
                .held
                .get(pr)
                .map_or_else(String::new, |(by, id)| format!("{by} ({id} block)")),
            review: landing.map_or_else(|| "none".into(), |l| self.review(l)),
            landing_held_by: landing
                .and_then(|l| self.state.landing_stop_of(l))
                .map_or_else(String::new, |stop| stops::named(&stop.scope, stop.until)),
            close: match landing.and_then(|l| l.close.as_ref()) {
                Some(Close::Requested { asked, .. }) if self.gave_up_closing(asked) => {
                    "the core gave up closing it: `core effect retry --reason <text>` tries it \
                     again"
                        .into()
                }
                Some(Close::Requested { .. }) => "the core closes it".into(),
                Some(Close::MergedFirst) => "merged before the core could close it".into(),
                None => String::new(),
            },
        }
    }
}

/// The row ended while the core opened its PR, and no answer is on record. An
/// answer can be lost after GitHub made the PR (F6-J140).
fn unlinked_pr(task: &Task) -> String {
    let is_unanswered = task.state.is_terminal() && task.prs.is_empty();
    match &task.pr_intent {
        Some(intent) if is_unanswered => {
            format!("a pull request from {} may be open", intent.branch)
        }
        Some(_) | None => String::new(),
    }
}

fn host_status(state: &State, host: &Host) -> pb::HostStatus {
    let of_host = state
        .live_attempts()
        .filter(|(_, a)| a.host_id == host.host_id);
    let runtimes = host.registration.iter().flat_map(|r| &r.runtimes);
    pb::HostStatus {
        host_id: host.host_id.0.clone(),
        name: host.name.clone(),
        state: wire_name(host.state),
        live_attempts: u32::try_from(of_host.count()).unwrap_or(u32::MAX),
        unavailable: runtimes
            .filter(|runtime| !runtime.available)
            .map(|runtime| format!("{}: {}", runtime.runtime.0, runtime.probe_detail))
            .collect(),
    }
}

fn status(state: &State) -> pb::StatusReply {
    let waits = Waits::of(state);
    let prs = Prs::of(state, &waits);
    let tasks = state
        .tasks
        .values()
        .map(|task| {
            let current = state.current_attempt(task);
            let (state_name, blocked_reason) = match &task.state {
                TaskState::Blocked { reason } => ("blocked".to_owned(), wire_tag(reason)),
                other @ (TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Done { .. }
                | TaskState::Dropped { .. }) => (wire_tag(other), String::new()),
            };
            pb::TaskStatus {
                task_id: task.task_id.to_string(),
                title: task.title.clone(),
                priority: format!("{:?}", task.priority),
                state: state_name,
                blocked_reason,
                wait: waits
                    .tasks
                    .get(&task.task_id)
                    .cloned()
                    .or_else(|| Some(state.fix_waits_for(task)?.to_string()))
                    .or_else(|| state.redesign_wait(task))
                    .unwrap_or_default(),
                current_job: current.map_or_else(String::new, |(job, _)| job.job_id.to_string()),
                attempt: current.map_or(0, |(_, a)| a.no),
                attempt_state: current.map_or_else(String::new, |(_, a)| wire_tag(&a.state)),
                host_id: current.map_or_else(String::new, |(_, a)| a.host_id.0.clone()),
                counted_deaths: current.map_or(0, |(job, _)| job.counted_deaths),
                prs: task.prs.iter().map(|pr| prs.status(pr)).collect(),
                drop_reason: task.drop.clone().unwrap_or_default(),
                unlinked_pr: unlinked_pr(task),
            }
        })
        .collect();
    let pools = state
        .pools
        .iter()
        .map(|(id, pool)| pb::PoolStatus {
            pool: queue::pool_name(id),
            state: wire_name(pool.state(state.now)),
            five_h_pct: pool
                .last_sample
                .as_ref()
                .map_or(0.0, |s| percent(s.five_h.used)),
            seven_d_pct: pool
                .last_sample
                .as_ref()
                .map_or(0.0, |s| percent(s.seven_d.used)),
        })
        .collect();
    let mut alerts: Vec<&Alert> = state.alerts.iter().collect();
    // The most serious first (F6-J37).
    alerts.sort_by_key(|alert| alert.kind != AlertKind::DisarmFailing);
    let alerts = alerts
        .into_iter()
        .map(|alert| pb::AlertStatus {
            kind: wire_name(alert.kind),
            subject: serde_json::to_string(&alert.subject).unwrap_or_default(),
            detail: alert.detail.clone(),
        })
        .collect();
    pb::StatusReply {
        last_event_seq: state.last_seq,
        tasks,
        jobs: job_statuses(state, &waits, |job| job.state == JobState::Active),
        failed_jobs: job_statuses(state, &waits, |job| {
            let is_recent = |at| state.now - at < FAILED_SHOWN;
            job.state == JobState::Failed && job.finished_at.is_some_and(is_recent)
        }),
        hosts: state
            .hosts
            .values()
            .map(|host| host_status(state, host))
            .collect(),
        pools,
        alerts,
        stops: stops::on(state),
        boots: crate::boot::recent(state),
        more_boots: state.boots.len() == knobs::BOOTS_KEPT,
        questions: u32::try_from(state.questions_to_answer()).unwrap_or(u32::MAX),
        surgeries: surgeries::open_ones(state),
        no_surgery: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fc_domain::Timestamp;
    use fc_domain::decision::{DecisionSource, Person, Rating, WordList, Words};
    use fc_domain::ids::AttemptRef;
    use fc_domain::model::{AttemptReason, DropReason, FixOf, FixReason, Taskless, Tier, Work};
    use fc_domain::payload::{
        Agreement, AttemptCreated, DecisionMarked, DecisionRaised, Handoff, JobCreated,
        PrHeadAttested, PrReadBack, TaskPrLinked, TaskStateChanged, TickClock, TickTrigger,
    };
    use tonic::Code;

    const TASK: TaskId = TaskId(2);

    /// The subject, the verdict and what the run looked at of a judgment that is no
    /// review, as `core judgment show` prints them.
    fn shown(judged: Judged) -> (String, String, String, Vec<String>) {
        let reply = judgment_shown(&JudgmentRecorded {
            judgment_id: JudgmentId(3),
            job_id: JobId(9),
            judged,
        });
        assert_eq!(
            (reply.judgment_id.as_str(), reply.reason.as_str()),
            ("V-3", "why")
        );
        (reply.kind, reply.subject, reply.verdict, reply.evidence)
    }

    /// F2-J97: what decides whose the decision is stands in the reply too.
    #[test]
    fn a_judgment_on_a_draft_is_shown_with_its_rating_and_the_irreversible_options() {
        let shown = |rated, options: &[&str]| {
            let reply = judgment_shown(&JudgmentRecorded {
                judgment_id: JudgmentId(3),
                job_id: JobId(9),
                judged: Judged::DecisionDefault {
                    subject: DraftSubject {
                        decision_id: "D-1".into(),
                        draft_no: 2,
                    },
                    verdict: Agreement::Disagree,
                    rated,
                    irreversible_options: options.iter().map(|id| (*id).into()).collect(),
                    evidence: WordList::new(vec![]).expect("short"),
                    reason: Words::new("why".into()).expect("short"),
                },
            });
            (reply.rated, reply.irreversible_options)
        };

        let options = vec!["A".to_owned(), "B".to_owned()];
        assert_eq!(
            shown(Some(Rating::Irreversible), &["B", "A"]),
            ("irreversible".to_owned(), options)
        );
        assert_eq!(shown(None, &[]), (String::new(), vec![]));
    }

    #[test]
    fn a_judgment_that_is_no_review_is_shown_with_its_subject_and_verdict() {
        let subject = DraftSubject {
            decision_id: "D-1".into(),
            draft_no: 2,
        };
        let evidence = || WordList::new(vec!["src/a.rs".into()]).expect("short");
        let reason = || Words::new("why".into()).expect("short");
        let found = |subject, verdict| Judged::Investigation {
            subject,
            verdict,
            evidence: evidence(),
            reason: reason(),
            handoff: None,
        };

        let drafted = shown(Judged::DecisionDraft {
            subject: subject.clone(),
            verdict: Rating::Irreversible,
            reason: reason(),
        });
        let judged = shown(Judged::DecisionDefault {
            subject,
            verdict: Agreement::Disagree,
            rated: None,
            irreversible_options: [].into(),
            evidence: evidence(),
            reason: reason(),
        });
        let deaths = shown(found(
            Investigated::Deaths {
                task_id: TASK,
                job_id: JobId(8),
            },
            InvestigationVerdict::Task,
        ));
        let red = |verdict, handoff| {
            judgment_shown(&JudgmentRecorded {
                judgment_id: JudgmentId(3),
                job_id: JobId(9),
                judged: Judged::Investigation {
                    subject: Investigated::Red {
                        task_id: TASK,
                        repo: "acme/widgets".into(),
                        pr: 7,
                        head_sha: "abc".into(),
                    },
                    verdict,
                    handoff,
                    evidence: evidence(),
                    reason: reason(),
                },
            })
        };
        let plan = red(InvestigationVerdict::Plan, Some(Handoff::Itself));
        let redesign = red(InvestigationVerdict::NeedsRedesign, None);

        let line = |kind: &str, subject: &str, verdict: &str| {
            let looked_at = vec!["src/a.rs".to_owned()];
            (kind.into(), subject.into(), verdict.into(), looked_at)
        };
        let of_the_drafter = line("decision-draft", "D-1 draft 2", "irreversible");
        assert_eq!(
            drafted,
            (of_the_drafter.0, of_the_drafter.1, of_the_drafter.2, vec![])
        );
        assert_eq!(judged, line("decision-default", "D-1 draft 2", "disagree"));
        assert_eq!(
            deaths,
            line("investigation", "the deaths of T-2 in J-8", "task")
        );
        let of_the_head = |verdict: &str| pb::JudgmentShowReply {
            judgment_id: "V-3".into(),
            kind: "investigation".into(),
            job_id: "J-9".into(),
            subject: "acme/widgets#7 of T-2 at abc".into(),
            verdict: verdict.into(),
            reason: "why".into(),
            ..pb::JudgmentShowReply::default()
        };
        assert_eq!(
            plan,
            pb::JudgmentShowReply {
                plan: vec!["src/a.rs".into()],
                handoff: "self".into(),
                ..of_the_head("plan")
            }
        );
        assert_eq!(
            redesign,
            pb::JudgmentShowReply {
                redesign_question: "src/a.rs".into(),
                ..of_the_head("needs-redesign")
            }
        );
    }

    fn changed(task_id: TaskId, to: TaskState, cause: TransitionCause) -> EventBody {
        EventBody::TaskStateChanged(TaskStateChanged {
            task_id,
            from: TaskState::QUEUED,
            to,
            cause,
        })
    }

    /// The end of `task_id` by command.
    fn drop_of(task_id: TaskId) -> EventBody {
        let reason = DropReason::User;
        changed(
            task_id,
            TaskState::Dropped { reason },
            TransitionCause::Dropped,
        )
    }

    /// The events 41 and up of one append: the tick, what the tick decided,
    /// the request to drop T-2, and what the request decided.
    fn appended(on_tick: EventBody, on_request: Option<EventBody>) -> (Vec<Event>, u64) {
        let tick = EventBody::TickClock(TickClock {
            tick_no: 9,
            now: Timestamp(1_000),
            trigger: TickTrigger::Input,
        });
        let request = EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TASK,
            reason: "not needed".into(),
        });
        let events = [tick, on_tick, request].into_iter().chain(on_request);
        let events = (41..).zip(events).map(|(seq, body)| Event {
            seq,
            recorded_at: Timestamp(1_000),
            actor: Actor::Core,
            idem_key: None,
            body,
        });
        (events.collect(), 43)
    }

    fn row(n: u64, fix_of: Option<FixOf>) -> EventBody {
        EventBody::TaskCreated(TaskCreated {
            task_id: TaskId(n),
            repo: "acme/widgets".into(),
            title: "a row".into(),
            text: String::new(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P0,
            footprint: Footprint {
                files: vec![],
                area: String::new(),
            },
            required_tags: [].into(),
            deps: vec![],
            needs: vec![],
            source: TaskSource::Cli,
            fix_of,
            rulings: vec![],
        })
    }

    fn folded(log: impl IntoIterator<Item = EventBody>) -> State {
        let mut state = State::default();
        for body in log {
            state.apply(&Event {
                seq: state.last_seq + 1,
                recorded_at: Timestamp(1_000),
                actor: Actor::Core,
                idem_key: None,
                body,
            });
        }
        state
    }

    /// `core status`, `core queue` and the answer to a `set-priority`.
    #[test]
    fn each_view_of_a_waiting_row_names_its_decision_and_whose_it_is() {
        let words = |text: &str| Words::new(text.into()).expect("short");
        let mut waits = row(1, None);
        if let EventBody::TaskCreated(row) = &mut waits {
            row.needs = vec!["D-1".into()];
        }
        let state = folded([
            waits,
            EventBody::DecisionRaised(DecisionRaised {
                decision_id: "D-1".into(),
                source: DecisionSource::Result,
                subject: None,
                repo: "acme/widgets".into(),
                question: words("which store?"),
                context: words(""),
                options_seen: WordList::new(vec![]).expect("short"),
                raised_by: None,
                held_until: None,
            }),
            EventBody::DecisionMarkedFundamental(DecisionMarked {
                decision_id: "D-1".into(),
                reason: words("it sets the store"),
                by: Person::Driver,
            }),
        ]);

        let wait = "waits for decision D-1 (the user's, once draft 1 is written)";
        assert_eq!(status(&state).tasks[0].wait, wait);
        assert_eq!(queue::reply(&state).queue[0].wait, wait);
        assert_eq!(
            standing(&state, &state.tasks[&TaskId(1)], Priority::P0),
            format!("it is no candidate yet: {wait}")
        );
    }

    /// T-3 repaired the pull request of T-1, and J-6 reviews the head that it
    /// pushed, or the head after it.
    #[test]
    fn the_answer_to_a_set_priority_names_the_fix_row_that_a_review_goes_by() {
        let pr = PrRef {
            repo: "acme/widgets".into(),
            number: 7,
        };
        let job = |job_id, work| {
            EventBody::JobCreated(JobCreated {
                job_id,
                work,
                tier: Tier::Standard,
                limits: knobs::READER_LIMITS,
                schema: String::new(),
            })
        };
        let at = AttemptRef {
            job_id: JobId(5),
            attempt: 1,
        };
        let after_the_push = |reviewed: &str| {
            let subject = ReviewSubject {
                repo: pr.repo.clone(),
                pr: pr.number,
                head_sha: reviewed.into(),
            };
            let of_t3 = Work::Task {
                kind: TaskKind::Worker,
                task_id: TaskId(3),
            };
            let review = Work::Taskless(Taskless {
                work: TasklessWork::Review { subject },
                priority: None,
            });
            let log = [
                row(1, None),
                changed(TaskId(1), TaskState::Running, TransitionCause::Dispatch),
                EventBody::PrOpened(PrReadBack {
                    task_id: TaskId(1),
                    repo: pr.repo.clone(),
                    number: pr.number,
                    head_sha: "abc".into(),
                }),
                EventBody::TaskPrLinked(TaskPrLinked {
                    task_id: TaskId(1),
                    repo: pr.repo.clone(),
                    number: pr.number,
                }),
                row(
                    3,
                    Some(FixOf {
                        task_id: TaskId(1),
                        repo: pr.repo.clone(),
                        pr: pr.number,
                        head_sha: "abc".into(),
                        reason: FixReason::Conflict,
                        checks: Vec::new(),
                        plan: None,
                    }),
                ),
                changed(TaskId(3), TaskState::Running, TransitionCause::Dispatch),
                job(JobId(5), of_t3),
                EventBody::AttemptCreated(AttemptCreated {
                    at,
                    host_id: "h1".into(),
                    runtime: "claude-cli".into(),
                    model: "sonnet".into(),
                    reason: AttemptReason::First,
                    paced: false,
                }),
                EventBody::PrHeadAttested(PrHeadAttested {
                    pr: pr.clone(),
                    head_sha: "def".into(),
                    at,
                }),
                job(JobId(6), review),
            ];
            let state = folded(log);
            standing(&state, &state.tasks[&TaskId(1)], Priority::P0)
        };

        assert_eq!(
            after_the_push("def"),
            "it is running: its next launch goes by the new priority. Its review J-6 goes by the \
             priority of T-3, which pushed the head"
        );
        let of_its_own = after_the_push("0a1");
        assert!(
            of_its_own.starts_with("its review J-6 is number 1 of 1"),
            "{of_its_own}"
        );
    }

    /// From the log of an older core: the backoff of T-2 ended with the tick of
    /// its own drop.
    #[test]
    fn a_drop_whose_tick_launched_the_task_says_what_to_do_next() {
        let launch = changed(TASK, TaskState::Running, TransitionCause::Dispatch);
        let (events, seq) = appended(launch, None);

        let refused = dropped(&events, seq, TASK).unwrap_err();

        assert_eq!(
            (refused.code(), refused.message()),
            (
                Code::FailedPrecondition,
                "event 43 did not drop T-2: the task launched before the core applied it. Wait \
                 for the end of the run, then drop it again under a new key"
            )
        );
    }

    #[test]
    fn only_the_end_of_the_task_itself_answers_its_drop() {
        let launch = || changed(TaskId(3), TaskState::Running, TransitionCause::Dispatch);
        let answer = |end| {
            let (events, seq) = appended(launch(), Some(end));
            dropped(&events, seq, TASK).is_ok()
        };

        assert_eq!(
            [drop_of(TASK), drop_of(TaskId(3))].map(answer),
            [true, false]
        );
    }
}
