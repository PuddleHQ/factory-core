//! The `HostLink` server (flow 5 §3): `Register` opens a session, `Link`
//! carries it. Every daemon message is committed before it is acked, under
//! the key `<host_id>/<boot_id>/<seq>`, so a message replayed from the spool
//! is recorded once. Commands are not events: each session sends what the
//! state owes its host (Assign, Kill, Directive, Cleanup, `TokenGrant`) and
//! numbers them from the `last_cmd_seq_applied` the daemon registered with.

use crate::config::token_hash;
use crate::convert;
use crate::kill;
use crate::writer::{WriteError, Writer};
use fc_domain::model::{CleanupOf, KillReason};
use fc_domain::payload::{HostSessionOpened, InputRefused};
use fc_domain::state::{AttemptState, Host, State, Stray};
use fc_domain::{Actor, AttemptRef, EventBody, HostId, Intent, RepoName, knobs};
use fc_github::GitHub;
use fc_proto::hostlink::v1 as pb;
use fc_proto::hostlink::v1::host_link_server::HostLink;
use fc_proto::link;
use fc_proto::remote::without_logins;
use fc_store::NewEvent;
use pb::core_msg::Body as Cmd;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::metadata::MetadataMap;
use tonic::{Code, Request, Response, Status, Streaming};

pub const PROTOCOL_MAJOR: u32 = 1;

/// Repo name to the remote daemons clone and push, when it is not GitHub.
pub type Remotes = Arc<BTreeMap<RepoName, String>>;

pub struct HostLinkService<G> {
    writer: Writer,
    gh: Arc<G>,
    remotes: Remotes,
}

impl<G: GitHub> HostLinkService<G> {
    pub fn new(writer: Writer, gh: Arc<G>, remotes: Remotes) -> Self {
        Self {
            writer,
            gh,
            remotes,
        }
    }
}

/// The most bytes of the reason of a refused message.
const REASON_MAX: usize = 512;

/// Ends the wait of a finished-attempt claim once the spool is acked past
/// its terminal message without that message having arrived (J106).
async fn settle_finished(
    writer: &Writer,
    host: &HostId,
    boot_id: &str,
    seq: u64,
) -> Result<(), WriteError> {
    if let Some(body) = writer.state().spool_acked(host, boot_id, seq) {
        writer.submit(NewEvent::new(Actor::Core, body)).await?;
    }
    Ok(())
}

/// A daemon attests the remote it was given; events name the repo. The login in the URL
/// can have changed since then, and no event may have it.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only these two events carry a branch attestation"
)]
fn repo_names(body: &mut EventBody, remotes: &Remotes) {
    let attestation = match body {
        EventBody::ResultReceived(r) => r.branch_attestation.as_mut(),
        EventBody::DeathReported(d) => d.wip_push.as_mut(),
        _ => None,
    };
    if let Some(a) = attestation {
        let url = without_logins(&a.repo.0);
        let of_url = |(_, remote): &(&RepoName, &String)| without_logins(remote) == url;
        let known = remotes.iter().find(of_url);
        a.repo = known.map_or(RepoName(url), |(repo, _)| repo.clone());
    }
}

/// The core's log line for a session whose stream ended on `status`, when
/// the status is gRPC's verdict on a message of the daemon (F5-J53): one
/// over `link::MESSAGE_MAX` (`OutOfRange`), which only a daemon from before
/// the size check sends, or one that does not decode (`Internal`), such as
/// a string that is no UTF-8. gRPC names no message, so the core cannot ack
/// it, and the daemon sends it again.
///
/// A connection that broke ends the stream on a status too, and some of
/// those are `Internal`. Each has the transport's error as its source, and
/// a verdict on a message has none.
#[must_use]
pub fn unreadable_message(host: &HostId, status: &Status) -> Option<String> {
    let verdict = matches!(status.code(), Code::OutOfRange | Code::Internal)
        && std::error::Error::source(status).is_none();
    verdict.then(|| {
        format!(
            "the session of {host} ends on what it sent: {}",
            status.message()
        )
    })
}

/// The bearer token of a call is that of an enrolled host. As an
/// interceptor this runs on the headers, before the server reads a body of
/// up to `link::MESSAGE_MAX`.
pub fn enrolled(state: &State, metadata: &MetadataMap) -> Result<(), Status> {
    host_of_token(state, bearer(metadata)?).map(|_| ())
}

pub fn bearer(metadata: &MetadataMap) -> Result<&str, Status> {
    metadata
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| Status::unauthenticated("authorization: Bearer <token> is required"))
}

#[must_use]
pub fn write_status(error: WriteError) -> Status {
    match error {
        WriteError::Refused(why) => Status::failed_precondition(why),
        WriteError::Stopped => Status::unavailable("the core is stopping"),
    }
}

/// The host whose enrolment token this is (refusal 14). `core host revoke` ends
/// the token.
fn host_of_token<'s>(state: &'s State, token: &str) -> Result<&'s Host, Status> {
    let hash = token_hash(token);
    state
        .hosts
        .values()
        .find(|host| host.token_hash == hash && !host.is_revoked())
        .ok_or_else(|| Status::unauthenticated("unknown or revoked host token"))
}

#[tonic::async_trait]
impl<G: GitHub> HostLink for HostLinkService<G> {
    async fn register(
        &self,
        request: Request<pb::RegisterRequest>,
    ) -> Result<Response<pb::RegisterReply>, Status> {
        let host_id = host_of_token(&self.writer.state(), bearer(request.metadata())?)?
            .host_id
            .clone();
        let register = request.into_inner();
        if register.host_id != host_id.0 {
            return Err(Status::permission_denied(format!(
                "this token is enrolled for {host_id}, not {}",
                register.host_id
            )));
        }
        if register.protocol_major != PROTOCOL_MAJOR {
            return Err(Status::failed_precondition(format!(
                "protocol major {} is not supported; the core speaks {PROTOCOL_MAJOR}",
                register.protocol_major
            )));
        }
        let usage_probe_pool = self.writer.state().hosts[&host_id]
            .usage_probe_pool
            .as_ref()
            .map_or_else(String::new, |pool| pool.0.clone());
        // The spool of a daemon holds no `Register`, so there is none to cut
        // or to keep: it is refused whole (F5-J90).
        let bytes = link::size(&register);
        if bytes > link::DAEMON_MSG_MAX {
            return Err(Status::invalid_argument(format!(
                "the Register is {bytes} bytes, and one of at most {} bytes is read",
                link::DAEMON_MSG_MAX
            )));
        }
        let resend_cmds_from = register.last_cmd_seq_applied;
        let cursors: Vec<String> = register.spool.iter().map(|s| s.boot_id.clone()).collect();
        let event = convert::registered(&host_id, register).map_err(Status::invalid_argument)?;
        let input = NewEvent::new(
            Actor::Daemon(host_id.clone()),
            EventBody::HostRegistered(event),
        );
        let appended = self.writer.submit(input).await.map_err(write_status)?;
        let opened: HostSessionOpened = appended
            .events()
            .iter()
            .find_map(|e| {
                if let EventBody::HostSessionOpened(o) = &e.body
                    && o.host_id == host_id
                {
                    Some(o.clone())
                } else {
                    None
                }
            })
            .ok_or_else(|| Status::internal("the registration opened no session"))?;
        let mut acked = Vec::new();
        for boot_id in cursors {
            convert::key_segment("boot_id", &boot_id).map_err(Status::invalid_argument)?;
            let last_seq = self
                .writer
                .last_key_number(format!("{host_id}/{boot_id}/"))
                .await
                .map_err(write_status)?;
            settle_finished(&self.writer, &host_id, &boot_id, last_seq)
                .await
                .map_err(write_status)?;
            acked.push(pb::SpoolCursor { boot_id, last_seq });
        }
        Ok(Response::new(pb::RegisterReply {
            session_epoch: opened.session_epoch,
            heartbeat_s: convert::whole_secs(knobs::HEARTBEAT),
            lease_ttl_s: convert::whole_secs(knobs::LEASE_TTL),
            acked,
            resend_cmds_from,
            dispositions: opened
                .dispositions
                .iter()
                .map(convert::disposition)
                .collect(),
            usage_probe_pool,
        }))
    }

    type LinkStream = ReceiverStream<Result<pb::CoreMsg, Status>>;

    async fn link(
        &self,
        request: Request<Streaming<pb::DaemonMsg>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        let state = self.writer.state();
        let host = host_of_token(&state, bearer(request.metadata())?)?;
        let host_id = host.host_id.clone();
        let epoch: u64 = request
            .metadata()
            .get("x-session-epoch")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Status::invalid_argument("x-session-epoch is required"))?;
        // Refusal 4: a stale epoch, or a session of an earlier core boot.
        if host.session_epoch != epoch || host.session_boot != state.boot_count {
            return Err(Status::failed_precondition(format!(
                "session epoch {epoch} is not the current one: register again"
            )));
        }
        let (out, stream) = mpsc::channel(64);
        let session = Session {
            host: host_id,
            epoch,
            writer: self.writer.clone(),
            gh: self.gh.clone(),
            remotes: self.remotes.clone(),
            out,
            next_cmd: host.last_cmd_acked + 1,
            sent: HashSet::new(),
            stray_kills: BTreeMap::new(),
        };
        tokio::spawn(session.run(request.into_inner()));
        Ok(Response::new(ReceiverStream::new(stream)))
    }
}

/// What a session has sent, so a state change sends only what is new. A
/// new session starts empty and re-sends everything still owed (§2.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Sent {
    Assign(AttemptRef),
    Kill(AttemptRef, KillReason),
    /// Of a stray. An attempt that the core killed can come back as one.
    StrayKill(AttemptRef),
    Checkpoint(AttemptRef),
    Cleanup(CleanupOf),
    Grant(AttemptRef, usize),
}

struct Session<G> {
    host: HostId,
    epoch: u64,
    writer: Writer,
    gh: Arc<G>,
    remotes: Remotes,
    out: mpsc::Sender<Result<pb::CoreMsg, Status>>,
    next_cmd: u64,
    sent: HashSet<Sent>,
    /// The `cmd_seq` of each `Kill` this session sent for a stray, until its
    /// `CmdAck`: the ack names only the number.
    stray_kills: BTreeMap<u64, AttemptRef>,
}

impl<G: GitHub> Session<G> {
    async fn run(mut self, mut inbound: Streaming<pb::DaemonMsg>) {
        let mut watch = self.writer.watch();
        let state = watch.borrow_and_update().clone();
        if !self.sync(&state).await {
            return; // the first sync could not send
        }
        loop {
            tokio::select! {
                msg = inbound.next() => match msg {
                    Some(Ok(msg)) => {
                        if !self.receive(msg).await {
                            return; // receive ended the session
                        }
                    }
                    Some(Err(status)) => {
                        if let Some(note) = unreadable_message(&self.host, &status) {
                            crate::diag(format_args!("{note}"));
                            // The daemon is told why. It may be gone already.
                            self.out.send(Err(status)).await.ok();
                        }
                        return;
                    }
                    None => return,
                },
                // The channel fails only when the writer has stopped, which
                // ends the process.
                Ok(()) = watch.changed() => {
                    let state = watch.borrow_and_update().clone();
                    if !self.sync(&state).await {
                        return;
                    }
                }
            }
        }
    }

    /// `body` as this session's next command.
    fn command(&mut self, body: Cmd) -> pb::CoreMsg {
        let msg = pb::CoreMsg {
            cmd_seq: self.next_cmd,
            body: Some(body),
        };
        self.next_cmd += 1;
        msg
    }

    async fn send(&mut self, body: Cmd) -> bool {
        let msg = self.command(body);
        self.out.send(Ok(msg)).await.is_ok()
    }

    /// The record of a message that is not read. `reason` can quote the
    /// message, and `core status` lists it.
    fn refusal(&self, mut reason: String) -> EventBody {
        link::cut(&mut reason, REASON_MAX);
        EventBody::InputRefused(InputRefused {
            input: format!("DaemonMsg of {}", self.host),
            reason,
        })
    }

    /// Replies (acks, brief replies) are not commands: no `cmd_seq`.
    async fn reply(&self, body: Cmd) -> bool {
        let msg = pb::CoreMsg {
            cmd_seq: 0,
            body: Some(body),
        };
        self.out.send(Ok(msg)).await.is_ok()
    }

    /// Commit, then ack (flow 5 §3.2).
    ///
    /// J124: a message the core cannot read is recorded as `input.refused`
    /// and acked like any other. A session that ended on it instead would
    /// leave it unacked, and the daemon would replay it on every reconnect
    /// with everything behind it in the spool.
    ///
    /// F5-J53: a message over `link::DAEMON_MSG_MAX` is from a daemon
    /// without the size check. It is made to fit here, by the daemon's own
    /// rule, so the record does not depend on the daemon's version.
    async fn receive(&mut self, mut msg: pb::DaemonMsg) -> bool {
        let (boot_id, seq) = (msg.boot_id.clone(), msg.seq);
        // A boot id or a seq that makes no key: the refusal is recorded
        // without one.
        let key = convert::message_key(&self.host, &boot_id, seq);
        let oversize = link::fit(&mut msg);
        if let Some(oversize) = oversize {
            // The key, or why there is none: never a boot id of any length.
            let (Ok(named) | Err(named)) = &key;
            crate::diag(format_args!(
                "a message of {} ({named}) was {oversize}",
                self.host
            ));
        }
        let brief_request = match &msg.body {
            Some(pb::daemon_msg::Body::BriefUpdate(update)) => Some(update.request_id.clone()),
            _ => None,
        };
        let read = key.clone().and_then(|_| match oversize {
            Some(emptied) if msg.body.is_none() => Err(format!("a DaemonMsg of {emptied}")),
            _ => convert::daemon_event(&self.host, &self.writer.state(), msg),
        });
        let event = match read {
            Ok(Some(mut body)) => {
                repo_names(&mut body, &self.remotes);
                Some(body)
            }
            Ok(None) => None,
            Err(reason) => Some(self.refusal(reason)),
        };
        let kill_point = match &event {
            Some(EventBody::AttemptAccepted(e)) => Some(("accept-after-commit", e.at)),
            Some(EventBody::RuntimeTurn(e)) => Some(("turn-after-commit", e.at)),
            Some(EventBody::ResultReceived(e)) => Some(("result-before-ack", e.at)),
            _ => None,
        };
        let keyed = key.is_ok();
        let mut refused = Vec::new();
        let mut updated = None;
        if let Some(mut body) = event {
            if let EventBody::BriefUpdated(update) = &body {
                updated = Some(update.at);
            }
            let mut killed = None;
            if let EventBody::HostCmdAcked(ack) = &mut body {
                killed = self.stray_kills.remove(&ack.cmd_seq);
                ack.kill_of = killed;
            }
            let input = NewEvent {
                actor: Actor::Daemon(self.host.clone()),
                idem_key: key.ok(),
                body,
            };
            let Ok(appended) = self.writer.submit(input).await else {
                return false;
            };
            // Nothing owes that Kill now. If the daemon reports the stray
            // again, the core owes it another.
            if let Some(at) = killed {
                self.sent.remove(&Sent::StrayKill(at));
            }
            refused = appended
                .events()
                .iter()
                .filter_map(|e| {
                    if let EventBody::BriefUpdateRefused(r) = &e.body
                        && Some(&r.request_id) == brief_request.as_ref()
                    {
                        Some(r.errors.clone())
                    } else if let EventBody::InputRefused(r) = &e.body {
                        // J124: the update was recorded as refused and
                        // changed no brief.
                        Some(vec![r.reason.clone()])
                    } else {
                        None
                    }
                })
                .flatten()
                .collect();
        }
        if let Some((point, at)) = kill_point {
            kill::in_job(point, &self.writer.state(), at.job_id);
        }
        if let Some(request_id) = brief_request {
            let reply = pb::BriefUpdateReply {
                request_id,
                ok: refused.is_empty(),
                errors: refused,
                directives: self.directives(updated),
            };
            if !self.reply(Cmd::BriefReply(reply)).await {
                return false; // the brief reply could not be sent
            }
        }
        // The seq of a message without a key is no place in the spool.
        if keyed
            && settle_finished(&self.writer, &self.host, &boot_id, seq)
                .await
                .is_err()
        {
            return false;
        }
        self.reply(Cmd::Ack(pb::Ack { boot_id, seq })).await
    }

    /// The second channel of the directive (flow 5 §8.2): each answer to a
    /// `brief_update` carries it until the daemon reports it delivered.
    fn directives(&self, updated: Option<AttemptRef>) -> Vec<String> {
        let host_id = self.host.clone();
        let owed = updated.map(|at| Intent::Checkpoint { at, host_id });
        if owed.is_some_and(|owed| self.writer.state().outbox().contains(&owed)) {
            vec![convert::CHECKPOINT.to_owned()]
        } else {
            Vec::new()
        }
    }

    /// Sends what the state owes this host and this session has not sent.
    /// A newer session of the host ends this one, and so does its revoke.
    async fn sync(&mut self, state: &State) -> bool {
        if state
            .hosts
            .get(&self.host)
            .is_none_or(|host| host.session_epoch != self.epoch || host.is_revoked())
        {
            return false;
        }
        for intent in state.outbox() {
            let ok = match intent {
                Intent::Assign { at, host_id } if host_id == self.host => {
                    if !self.sent.insert(Sent::Assign(at)) {
                        continue;
                    }
                    self.send_assign(state, at).await
                }
                Intent::Kill {
                    at,
                    host_id,
                    reason,
                } if host_id == self.host => self.send_kill(state, at, reason).await,
                Intent::Checkpoint { at, host_id } if host_id == self.host => {
                    if !self.sent.insert(Sent::Checkpoint(at)) {
                        continue;
                    }
                    self.send(Cmd::Directive(convert::checkpoint(at))).await
                }
                Intent::Cleanup { of, host_id, paths } if host_id == self.host => {
                    if !self.sent.insert(Sent::Cleanup(of)) {
                        continue;
                    }
                    let cleanup = pb::Cleanup {
                        task_id: of.to_string(),
                        paths,
                    };
                    self.send(Cmd::Cleanup(cleanup)).await
                }
                // Another host's intent, or one the core carries out itself.
                Intent::ApplyRepoSettings { .. }
                | Intent::MintToken { .. }
                | Intent::Assign { .. }
                | Intent::Kill { .. }
                | Intent::Checkpoint { .. }
                | Intent::RevokeToken { .. }
                | Intent::ReadBranch { .. }
                | Intent::OpenPr { .. }
                | Intent::Arm { .. }
                | Intent::Disarm { .. }
                | Intent::ClosePr(_)
                | Intent::PostStatus { .. }
                | Intent::Cleanup { .. } => continue,
            };
            if !ok {
                return false; // a command could not be sent
            }
        }
        // A refreshed token for a running attempt (F5-J15). The first token
        // travels in `Assign`.
        let refreshed: Vec<(AttemptRef, usize, String, Option<fc_domain::Timestamp>)> = state
            .live_attempts()
            .filter(|(_, a)| a.host_id == self.host && a.state != AttemptState::Assigned)
            .filter(|(_, a)| a.tokens.len() > 1)
            .filter_map(|(job, a)| {
                let token = a.tokens.last()?;
                let at = AttemptRef {
                    job_id: job.job_id,
                    attempt: a.no,
                };
                Some((
                    at,
                    a.tokens.len(),
                    token.fingerprint.clone(),
                    token.expires_at,
                ))
            })
            .collect();
        for (at, n, fingerprint, expires_at) in refreshed {
            if !self.sent.insert(Sent::Grant(at, n)) {
                continue;
            }
            let Some(secret) = self.gh.token(&fingerprint) else {
                crate::diag(format_args!("no secret for token {fingerprint} of {at}"));
                continue;
            };
            let grant = convert::token_grant(at, secret.expose(), expires_at);
            if !self.send(Cmd::TokenGrant(grant)).await {
                return false; // the token grant could not be sent
            }
        }
        true
    }

    /// Sends each `Kill` once. The ack settles that of a stray, and only the end
    /// of the run settles that of an attempt.
    async fn send_kill(&mut self, state: &State, at: AttemptRef, reason: KillReason) -> bool {
        let is_it = |stray: &Stray| stray.at == at && stray.host_id == self.host;
        let is_stray = state.strays.iter().any(is_it);
        let sent = if is_stray {
            Sent::StrayKill(at)
        } else {
            Sent::Kill(at, reason)
        };
        if !self.sent.insert(sent) {
            return true;
        }
        kill::in_job("kill-before-send", state, at.job_id);
        if is_stray {
            self.stray_kills.insert(self.next_cmd, at);
        }
        self.send(Cmd::Kill(convert::kill(at, reason))).await
    }

    async fn send_assign(&mut self, state: &State, at: AttemptRef) -> bool {
        let (Some(attempt), Some(work)) = (
            state.attempt(at),
            state
                .jobs
                .get(&at.job_id)
                .and_then(|job| convert::Assigned::of(state, job)),
        ) else {
            return true;
        };
        let repo = work.repo();
        let token = attempt.tokens.last().and_then(|token| {
            let secret = self.gh.token(&token.fingerprint);
            if secret.is_none() {
                crate::diag(format_args!(
                    "no secret for token {} of {at}; Assign goes without one",
                    token.fingerprint
                ));
            }
            Some(convert::token_grant(at, secret?.expose(), token.expires_at))
        });
        // The daemon resolves the branch's head and reports it in `Started`,
        // so the core sends nothing it read from GitHub and did not record.
        let base_branch = repo
            .and_then(|repo| state.repos.get(repo))
            .map(|repo| repo.integration_branch.clone())
            .unwrap_or_default();
        let remote = repo
            .map(|repo| {
                self.remotes
                    .get(repo)
                    .cloned()
                    .unwrap_or_else(|| repo.0.clone())
            })
            .unwrap_or_default();
        let assign = convert::assign(work, at, attempt, remote, base_branch, token);
        let msg = self.command(Cmd::Assign(assign));
        // F5-J53: the daemon ends its session on a command it cannot read,
        // and this one is owed until an `Accept`. Nothing but this line
        // tells an operator why the host reconnects.
        if let Some(bytes) = link::unreadable(&msg) {
            crate::diag(format_args!(
                "the Assign of {at} is {bytes} bytes, and a daemon reads at most {}: every session of {} ends on it",
                link::MESSAGE_MAX,
                self.host
            ));
        }
        kill::in_job("assign-before-send", state, at.job_id);
        let sent = self.out.send(Ok(msg)).await.is_ok();
        if kill::armed_in_job("assign-after-send", state, at.job_id) {
            // Let the frame reach the daemon, and read nothing from it, so
            // the core dies with the Assign out and no Accept recorded.
            tokio::time::sleep(Duration::from_millis(300)).await;
            kill::in_job("assign-after-send", state, at.job_id);
        }
        sent
    }
}
