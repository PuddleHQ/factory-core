//! The `HostLink` boundary: daemon messages parsed into domain events, and
//! the core's commands rendered as protobuf. Nothing past this module sees
//! a wire type.

mod assign;
mod drafter;
mod files;
mod fixer;
mod investigator;
mod judge;
mod prompt;
mod questions;
mod red;
mod research;
mod review;
mod schema;
mod task;
mod tried;

pub use assign::{Assigned, FAKE_RUNTIME, assign};
pub use prompt::render_prompt;

use fc_domain::model::{
    BranchAttestation, BriefOp, BriefOpKind, Cause, Disposition, DispositionAction, Exit,
    FinishedAttempt, HostLoad, HostProperties, KeptPath, KillReason, ProbeDownReason, Protocol,
    RejectReason, Resources, RunningAttempt, RuntimeInfo, SampleSource, SpoolCursor, Totals,
    UsageWindow,
};
use fc_domain::payload::{
    AttachmentStored, AttemptAccepted, AttemptRejected, AttemptResultResumed, AttemptStarted,
    BriefUpdated, CleanupDone, DeathReported, DirectiveDelivered, HostCmdAcked, HostHeartbeat,
    HostRegistered, ResourceSampled, ResultReceived, RuntimeApiError, RuntimeLimitError,
    RuntimeSessionInit, RuntimeToolResult, RuntimeToolUse, RuntimeTurn, TokenRequested,
    UsageProbeDown, UsageProbeRestarted, UsageSampled,
};
use fc_domain::state::{Job, State};
use fc_domain::{
    AttemptRef, Bp, EventBody, HostId, JobId, ParseIdError, PoolId, RepoName, RuntimeName, Size,
    Span, Timestamp, knobs,
};
use fc_proto::hostlink::v1 as pb;
use fc_proto::link;
use pb::daemon_msg::Body;
use pb::runtime_event::Kind as RuntimeKind;
use serde_json::Value;

pub type Parsed<T> = Result<T, String>;

#[must_use]
pub fn timestamp(ts: Option<&prost_types::Timestamp>) -> Option<Timestamp> {
    ts.map(|t| {
        let millis = i64::from(t.nanos) / 1_000_000;
        Timestamp(t.seconds.saturating_mul(1_000).saturating_add(millis))
    })
}

#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "rem_euclid(1_000) * 1_000_000 is below 10^9, which fits i32"
)]
pub fn proto_time(t: Timestamp) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: t.0.div_euclid(1_000),
        nanos: (t.0.rem_euclid(1_000) * 1_000_000) as i32,
    }
}

fn attempt_ref(job_id: &str, attempt: u32) -> Parsed<AttemptRef> {
    let job_id = job_id.parse::<JobId>().map_err(|e| e.to_string())?;
    if attempt == 0 {
        return Err(format!("{job_id}: attempt 0 does not exist"));
    }
    Ok(AttemptRef { job_id, attempt })
}

fn pct(value: f32) -> Bp {
    Bp(rounded_u32(value * 100.0))
}

/// A wire quantity that cannot be negative, rounded. A float `as` cast
/// saturates and maps NaN to zero, which is the clamp these fields want.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-int `as` saturates, and the value is clamped at zero first"
)]
fn rounded_u32(value: f32) -> u32 {
    value.max(0.0).round() as u32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-int `as` saturates, and the value is clamped at zero first"
)]
fn rounded_u64(value: f64) -> u64 {
    value.max(0.0).round() as u64
}

fn exit(e: Option<pb::Exit>) -> Exit {
    e.map(|e| Exit {
        code: e.code,
        signal: e.signal,
        runtime_subtype: e.runtime_subtype,
    })
    .unwrap_or_default()
}

fn attestation(b: Option<pb::BranchAttestation>) -> Option<BranchAttestation> {
    b.filter(|b| !b.remote_head_sha.is_empty())
        .map(|b| BranchAttestation {
            repo: RepoName(b.repo),
            branch: b.branch,
            remote_head_sha: b.remote_head_sha,
            read_at: timestamp(b.read_at.as_ref()).unwrap_or_default(),
        })
}

fn runtimes(list: Vec<pb::RuntimeInfo>) -> Vec<RuntimeInfo> {
    list.into_iter()
        .map(|r| RuntimeInfo {
            runtime: RuntimeName(r.runtime),
            version: r.version,
            available: r.available,
            slots: r.slots,
            probe_detail: r.probe_detail,
        })
        .collect()
}

fn cause(c: pb::Cause) -> Cause {
    match c {
        pb::Cause::Unknown => Cause::Unknown,
        pb::Cause::Usage => Cause::Usage,
        pb::Cause::HostLost => Cause::HostLost,
        pb::Cause::RuntimeDropped => Cause::RuntimeDropped,
        pb::Cause::Network => Cause::Network,
        pb::Cause::CoreRestart => Cause::CoreRestart,
        pb::Cause::Cancelled => Cause::Cancelled,
        pb::Cause::Checkpoint => Cause::Checkpoint,
        pb::Cause::InvalidResult => Cause::InvalidResult,
        pb::Cause::BudgetExceeded => Cause::BudgetExceeded,
    }
}

/// The most bytes of a key segment. A daemon's boot id is a UUID of 36.
pub const KEY_SEGMENT_MAX: usize = 128;

/// A host id or boot id is a key segment of `<host>/<boot>/<seq>`.
///
/// The store indexes the key, and Postgres refuses an index entry over a
/// third of a page (2704 bytes), which fails the store and ends the core.
/// So a segment has at most [`KEY_SEGMENT_MAX`] bytes, and the refusal of a
/// longer one does not quote it: the text goes into an event and a status.
pub fn key_segment(what: &str, value: &str) -> Parsed<()> {
    if value.len() > KEY_SEGMENT_MAX {
        return Err(format!(
            "{what} of {} bytes: a key segment has at most {KEY_SEGMENT_MAX}",
            value.len()
        ));
    }
    let ok = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then_some(())
        .ok_or_else(|| format!("{what} {value:?} must be letters, digits, '-', '_' or '.'"))
}

/// The most entries of one list of a message (F5-J90). An entry can be empty in
/// a message and take about 90 bytes in the store.
pub const LIST_MAX: usize = 1_000;

/// Refuses a list over [`LIST_MAX`] of what the core acts on.
fn listed<T>(what: &str, list: &[T]) -> Parsed<()> {
    let count = list.len();
    if count > LIST_MAX {
        return Err(format!(
            "{count} {what} are named, and one message names at most {LIST_MAX}"
        ));
    }
    Ok(())
}

/// The first [`LIST_MAX`] entries of a list that only tells somebody something.
fn first<T>(mut list: Vec<T>) -> Vec<T> {
    list.truncate(LIST_MAX);
    list
}

/// Reads JSON that a run wrote, as the store gives it back.
fn run_json(json: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice(json).map(as_stored)
}

/// `value` with each number in the form in which `jsonb` returns it. The rules
/// see the value before the store does, and a replay sees it after. `jsonb` has
/// no -0.0, and it writes a double from 1e16 on as an integer (F5-J90).
fn as_stored(value: Value) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(as_stored).collect(),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(name, value)| (name, as_stored(value)))
            .collect(),
        Value::Number(number) if number.is_f64() => {
            let double = number.as_f64().unwrap_or_default();
            if double == 0.0 {
                return Value::from(0.0);
            }
            let digits = double.to_string();
            if double.abs() < 1e16 {
                Value::Number(number)
            } else if let Ok(integer) = digits.parse::<u64>() {
                Value::from(integer)
            } else if let Ok(integer) = digits.parse::<i64>() {
                Value::from(integer)
            } else {
                Value::Number(number)
            }
        }
        Value::Number(_) | Value::Null | Value::Bool(_) | Value::String(_) => value,
    }
}

/// Refuses a number of the protocol that the core counts on from: a `seq` or
/// a command number (F5-J90). A `bigint` of the store ends at [`i64::MAX`],
/// and there may be no number after a higher one.
///
/// The reason leaves the number out: each reason is an alert of its own, and
/// the next message has the next number.
fn countable(what: &str, number: u64) -> Parsed<()> {
    let max = i64::MAX;
    i64::try_from(number)
        .map(drop)
        .map_err(|_| format!("the {what} is over {max}, the highest that the core counts to"))
}

/// The idempotency key of a daemon message, or why it can have none.
pub fn message_key(host: &HostId, boot_id: &str, seq: u64) -> Parsed<String> {
    key_segment("boot_id", boot_id)?;
    countable("seq", seq)?;
    Ok(format!("{host}/{boot_id}/{seq}"))
}

/// Refuses a pool that no config of the core and no `core host add` has named
/// (F4-J75). The fold keeps every pool, so a daemon could add them without end.
///
/// The reason leaves the name out: each reason is an alert of its own.
fn known_pool(state: &State, pool: &PoolId) -> Parsed<()> {
    if state.pools.contains_key(pool) {
        return Ok(());
    }
    Err("a usage pool that neither the config nor `core host add` names".to_owned())
}

pub fn registered(host_id: &HostId, r: pb::RegisterRequest) -> Parsed<HostRegistered> {
    key_segment("boot_id", &r.boot_id)?;
    countable("last_cmd_seq_applied", r.last_cmd_seq_applied)?;
    listed("tags", &r.tags)?;
    listed("runtimes", &r.runtimes)?;
    listed("running attempts", &r.running)?;
    listed("finished attempts", &r.finished)?;
    listed("spools", &r.spool)?;
    let running = r
        .running
        .into_iter()
        .map(|a| {
            Ok(RunningAttempt {
                at: attempt_ref(&a.job_id, a.attempt)?,
                pgid: a.pgid,
                started_at: timestamp(a.started_at.as_ref()).unwrap_or_default(),
            })
        })
        .collect::<Parsed<_>>()?;
    let finished = r
        .finished
        .into_iter()
        .map(|f| {
            key_segment("boot_id", &f.boot_id)?;
            Ok(FinishedAttempt {
                at: attempt_ref(&f.job_id, f.attempt)?,
                boot_id: f.boot_id,
                seq: f.seq,
            })
        })
        .collect::<Parsed<_>>()?;
    let resources = r.resources.unwrap_or_default();
    let properties = r.properties.unwrap_or_default();
    Ok(HostRegistered {
        host_id: host_id.clone(),
        boot_id: r.boot_id,
        daemon_version: r.daemon_version,
        protocol: Protocol {
            major: r.protocol_major,
            minor: r.protocol_minor,
        },
        tags: r.tags.into_iter().collect(),
        resources: Resources {
            cores: resources.cores,
            ram_mb: resources.ram_mb,
            disk_gb_free: resources.disk_gb_free,
            disk_gb_total: resources.disk_gb_total,
        },
        properties: HostProperties {
            load_ceiling_pct: properties.load_ceiling_pct,
            max_jobs: properties.max_jobs,
        },
        runtimes: runtimes(r.runtimes),
        running,
        finished,
        spool: r
            .spool
            .into_iter()
            .map(|s| SpoolCursor {
                boot_id: s.boot_id,
                last_seq: s.last_seq,
            })
            .collect(),
        last_cmd_seq_applied: r.last_cmd_seq_applied,
    })
}

/// The event a daemon message records, or `None` for a message that records
/// nothing (an attachment chunk before its last). `state` names the brief a
/// `brief_update` writes: the task of its job (F5-J22).
#[expect(
    clippy::too_many_lines,
    reason = "the match covers the daemon's whole message protocol, one arm per message"
)]
pub fn daemon_event(host: &HostId, state: &State, msg: pb::DaemonMsg) -> Parsed<Option<EventBody>> {
    let host_id = host.clone();
    let ts_host = timestamp(msg.ts_host.as_ref()).unwrap_or_default();
    let body = msg.body.ok_or("a DaemonMsg without a body")?;
    let event = match body {
        Body::Accept(m) => EventBody::AttemptAccepted(AttemptAccepted {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            boot_id: msg.boot_id,
        }),
        Body::Reject(m) => EventBody::AttemptRejected(AttemptRejected {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            reason: match m.reason() {
                pb::reject::Reason::RuntimeUnavailable => RejectReason::RuntimeUnavailable,
                pb::reject::Reason::DiskFull => RejectReason::DiskFull,
                pb::reject::Reason::Capacity => RejectReason::Capacity,
                pb::reject::Reason::WorktreeFailed => RejectReason::WorktreeFailed,
                pb::reject::Reason::Other => RejectReason::Other,
            },
            detail: m.detail,
        }),
        Body::Started(m) => EventBody::AttemptStarted(AttemptStarted {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            pgid: m.pgid,
            pid: m.pid,
            worktree_path: m.worktree_path,
            branch: m.branch,
            base_sha: m.base_sha,
        }),
        Body::RuntimeEvent(m) => {
            let at = attempt_ref(&m.job_id, m.attempt)?;
            match m.kind.ok_or("a RuntimeEvent without a kind")? {
                RuntimeKind::Init(k) => EventBody::RuntimeSessionInit(RuntimeSessionInit {
                    host_id,
                    at,
                    session_ref: k.session_ref,
                    model: k.model,
                }),
                RuntimeKind::Turn(k) => EventBody::RuntimeTurn(RuntimeTurn {
                    host_id,
                    at,
                    job_seq: m.job_seq,
                    turn_no: k.turn_no,
                    input_tokens: k.input_tokens,
                    output_tokens: k.output_tokens,
                    cache_read_tokens: k.cache_read_tokens,
                    cache_write_tokens: k.cache_write_tokens,
                    context_tokens: k.context_tokens,
                }),
                RuntimeKind::ToolUse(k) => EventBody::RuntimeToolUse(RuntimeToolUse {
                    host_id,
                    at,
                    tool: k.tool,
                    tool_use_id: k.tool_use_id,
                }),
                RuntimeKind::ToolResult(k) => EventBody::RuntimeToolResult(RuntimeToolResult {
                    host_id,
                    at,
                    tool_use_id: k.tool_use_id,
                }),
                RuntimeKind::LimitError(k) => EventBody::RuntimeLimitError(RuntimeLimitError {
                    host_id,
                    at,
                    window: k.window,
                    reset_at: timestamp(k.reset_at.as_ref()),
                }),
                RuntimeKind::ApiError(k) => EventBody::RuntimeApiError(RuntimeApiError {
                    host_id,
                    at,
                    error_type: k.r#type,
                    status: k.status,
                }),
                RuntimeKind::DirectiveDelivered(k) => {
                    EventBody::DirectiveDelivered(DirectiveDelivered {
                        host_id,
                        at,
                        channel: k.channel,
                    })
                }
                RuntimeKind::ResultResume(k) => {
                    EventBody::AttemptResultResumed(AttemptResultResumed {
                        host_id,
                        at,
                        errors: first(k.errors),
                        context_tokens: k.context_tokens,
                    })
                }
            }
        }
        Body::ResourceSample(m) => EventBody::ResourceSampled(ResourceSampled {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            usage: Size {
                cores_milli: rounded_u32(m.cores * 1_000.0),
                ram_mb: rounded_u64(f64::from(m.rss_gb * 1_024.0)),
                disk_mb: rounded_u64(f64::from(m.disk_gb * 1_024.0)),
            },
        }),
        Body::BriefUpdate(m) => {
            listed("brief ops", &m.ops)?;
            let at = attempt_ref(&m.job_id, m.attempt)?;
            let brief_key = state
                .jobs
                .get(&at.job_id)
                .and_then(Job::task_id)
                .map_or_else(String::new, |task_id| task_id.to_string());
            let ops = m
                .ops
                .into_iter()
                .map(|op| {
                    if let Some(why) = link::too_deep("the value", op.value_json.as_bytes()) {
                        return Err(format!("brief op {}: {why}", op.field));
                    }
                    Ok(BriefOp {
                        op: match op.op() {
                            pb::brief_op::Op::Set => BriefOpKind::Set,
                            pb::brief_op::Op::Append => BriefOpKind::Append,
                            pb::brief_op::Op::Replace => BriefOpKind::Replace,
                        },
                        value: run_json(op.value_json.as_bytes())
                            .map_err(|e| format!("brief op {}: {e}", op.field))?,
                        field: op.field,
                    })
                })
                .collect::<Parsed<_>>()?;
            EventBody::BriefUpdated(BriefUpdated {
                host_id,
                at,
                brief_key,
                request_id: m.request_id,
                ops,
                ts_host,
            })
        }
        // As a result that is too large (F5-J53): the attempt has its end, and
        // the next one reads why.
        Body::Result(m) if let Some(why) = link::too_deep("the result", &m.payload_json) => {
            EventBody::DeathReported(DeathReported {
                host_id,
                at: attempt_ref(&m.job_id, m.attempt)?,
                cause: Cause::InvalidResult,
                exit: exit(m.exit),
                limit_reset_at: None,
                schema_errors: vec![why],
                wip_push: None,
                raw_tail_ref: Some(m.raw_tail_ref).filter(|r| !r.is_empty()),
            })
        }
        Body::Result(m) => {
            let totals = m.totals.unwrap_or_default();
            let branch = m.branch.as_ref();
            EventBody::ResultReceived(ResultReceived {
                host_id,
                at: attempt_ref(&m.job_id, m.attempt)?,
                // Bytes that are not JSON are kept as text: the core's own
                // validation refuses them, on the record.
                payload: run_json(&m.payload_json).unwrap_or_else(|_| {
                    Value::String(String::from_utf8_lossy(&m.payload_json).into_owned())
                }),
                exit: exit(m.exit),
                totals: Totals {
                    turns: totals.turns,
                    input_tokens: totals.input_tokens,
                    output_tokens: totals.output_tokens,
                    cache_read_tokens: totals.cache_read_tokens,
                    cache_write_tokens: totals.cache_write_tokens,
                    cost_usd_micros: rounded_u64(totals.cost_usd_estimate * 1e6),
                },
                branch_absent: branch.is_some_and(|b| b.absent && b.remote_head_sha.is_empty()),
                branch_attestation: attestation(m.branch),
                result_resumed: m.result_resumed,
                raw_tail_ref: Some(m.raw_tail_ref).filter(|r| !r.is_empty()),
            })
        }
        Body::Death(m) => EventBody::DeathReported(DeathReported {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            cause: cause(m.cause()),
            exit: exit(m.exit),
            limit_reset_at: timestamp(m.limit_reset_at.as_ref()),
            schema_errors: match m.schema_errors_json.as_str() {
                "" => Vec::new(),
                json => first(serde_json::from_str(json).unwrap_or_else(|_| vec![json.to_owned()])),
            },
            wip_push: attestation(m.wip_push),
            raw_tail_ref: Some(m.raw_tail_ref).filter(|r| !r.is_empty()),
        }),
        Body::Heartbeat(m) => {
            listed("runtimes", &m.runtimes)?;
            let load = m.load.unwrap_or_default();
            EventBody::HostHeartbeat(HostHeartbeat {
                host_id,
                load: HostLoad {
                    cores_used_milli: rounded_u32(load.cores_used * 1_000.0),
                    ram_used_mb: load.ram_used_mb,
                    disk_gb_free: load.disk_gb_free,
                },
                runtimes: runtimes(m.runtimes),
            })
        }
        Body::UsageSample(m) => {
            let source = match m.source() {
                pb::usage_sample::Source::Probe => SampleSource::Probe,
                pb::usage_sample::Source::JobStream => SampleSource::JobStream {
                    at: attempt_ref(&m.job_id, m.attempt)?,
                },
            };
            // A job stream does not know its pool: it is the attempt's
            // runtime's. A runtime with no pool has no window to record.
            let pool = match (&source, m.pool.is_empty()) {
                (_, false) => Some(PoolId(m.pool)),
                (SampleSource::JobStream { at }, true) => {
                    state.attempt(*at).and_then(|a| a.pool.clone())
                }
                (SampleSource::Probe, true) => state
                    .hosts
                    .get(host)
                    .and_then(|h| h.usage_probe_pool.clone()),
            };
            let Some(pool) = pool else {
                return Ok(None);
            };
            known_pool(state, &pool)?;
            EventBody::UsageSampled(UsageSampled {
                host_id,
                pool,
                source,
                five_h: UsageWindow {
                    used: pct(m.five_h_pct),
                    resets_at: timestamp(m.five_h_resets_at.as_ref()),
                },
                seven_d: UsageWindow {
                    used: pct(m.seven_d_pct),
                    resets_at: timestamp(m.seven_d_resets_at.as_ref()),
                },
                sampled_at: timestamp(m.sampled_at.as_ref()).unwrap_or(ts_host),
            })
        }
        Body::TokenRequest(m) => EventBody::TokenRequested(TokenRequested {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
        }),
        Body::Attachment(m) if !m.last => return Ok(None),
        Body::Attachment(m) => EventBody::AttachmentStored(AttachmentStored {
            host_id,
            at: attempt_ref(&m.job_id, m.attempt)?,
            sha256: fc_github::fingerprint(&String::from_utf8_lossy(&m.data)),
            size: m.data.len() as u64,
            id: m.id,
            kind: m.kind,
        }),
        Body::CleanupDone(m) => EventBody::CleanupDone(CleanupDone {
            of: m.task_id.parse().map_err(|e: ParseIdError| e.to_string())?,
            host_id,
            removed: first(m.removed),
            kept: first(m.kept)
                .into_iter()
                .map(|k| KeptPath {
                    path: k.path,
                    reason: k.reason,
                })
                .collect(),
        }),
        Body::CmdAck(m) => {
            countable("cmd_seq", m.cmd_seq)?;
            EventBody::HostCmdAcked(HostCmdAcked {
                host_id,
                cmd_seq: m.cmd_seq,
                // The session that sent the command fills it in.
                kill_of: None,
            })
        }
        Body::UsageProbe(m) => {
            let reason = match m.state() {
                pb::usage_probe::State::Restarted => None,
                pb::usage_probe::State::NoRefresh => Some(ProbeDownReason::NoRefresh),
                pb::usage_probe::State::Down => Some(ProbeDownReason::Gone),
            };
            let pool = PoolId(m.pool);
            known_pool(state, &pool)?;
            match reason {
                None => EventBody::UsageProbeRestarted(UsageProbeRestarted {
                    host_id,
                    pool,
                    detail: m.detail,
                }),
                Some(reason) => EventBody::UsageProbeDown(UsageProbeDown {
                    host_id,
                    pool,
                    reason,
                    detail: m.detail,
                }),
            }
        }
    };
    Ok(Some(event))
}

/// The wire name of a closed-set value: its serde name.
pub fn wire_name<T: serde::Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        _ => String::new(),
    }
}

/// The tag of an internally tagged enum (`state` or `kind`).
pub(crate) fn wire_tag<T: serde::Serialize>(value: &T) -> String {
    let value = serde_json::to_value(value).unwrap_or_default();
    value
        .get("state")
        .or_else(|| value.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn token_grant(at: AttemptRef, token: &str, expires_at: Option<Timestamp>) -> pb::TokenGrant {
    pb::TokenGrant {
        job_id: at.job_id.to_string(),
        attempt: at.attempt,
        token: token.to_owned(),
        expires_at: expires_at.map(proto_time),
    }
}

/// A span in whole seconds for a `u32` wire field, saturated at its ends.
#[must_use]
pub fn whole_secs(span: Span) -> u32 {
    u32::try_from(span.as_secs().max(0)).unwrap_or(u32::MAX)
}

#[must_use]
pub fn kill(at: AttemptRef, reason: KillReason) -> pb::Kill {
    pb::Kill {
        job_id: at.job_id.to_string(),
        attempt: at.attempt,
        reason: wire_name(reason),
        grace_s: whole_secs(knobs::KILL_GRACE),
    }
}

/// What a run at its budget is told, on both channels (flow 5 §8.2). It can
/// reach a run twice, and one that is about to end or has ended.
pub const CHECKPOINT: &str = "The factory asks you to hand over: this run has used its budget. \
    Finish only the step in hand. Commit it and push it with `git push`, also when the work is not \
    complete, because the next run starts from the pushed branch in a new worktree. Then bring the \
    brief up to date with `brief_update`: what is done, what you verified, what you tried that did \
    not work, and `next_step`. The next run knows only the brief and the branch. Wait until the \
    push has ended before you return the result. Then return the structured result with the \
    `outcome` `checkpoint`. That is planned and counts as no failure. \
    If the step in hand completes the task, return the result that you would return without this \
    message. If you have returned your result already, change nothing. You can get this message \
    twice, and it is one request.";

#[must_use]
pub fn checkpoint(at: AttemptRef) -> pb::Directive {
    pb::Directive {
        job_id: at.job_id.to_string(),
        attempt: at.attempt,
        kind: pb::directive::Kind::Checkpoint as i32,
        text: CHECKPOINT.to_owned(),
    }
}

#[must_use]
pub fn disposition(d: &Disposition) -> pb::Disposition {
    pb::Disposition {
        job_id: d.at.job_id.to_string(),
        attempt: d.at.attempt,
        action: match d.action {
            DispositionAction::Kill => pb::disposition::Action::Kill,
            DispositionAction::Adopt => pb::disposition::Action::Adopt,
        } as i32,
    }
}
