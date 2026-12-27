//! How large one message of the host link may be (flow 5 §3.2, F5-J53), and how
//! long a connection to the core may take.
//!
//! gRPC ends a stream on a message over the reader's limit, and the reader
//! never learns which message it was. A daemon would send that message
//! first again in every later session, with everything behind it in its
//! spool. So a daemon spools nothing over [`DAEMON_MSG_MAX`], and both ends
//! read far more than that, up to [`MESSAGE_MAX`]. The core holds what it
//! reads to the same rule, [`fit`], for a daemon from before the rule.
#![warn(clippy::pedantic)]

use crate::hostlink::v1::{
    Cause, DaemonMsg, Death, Result as RunResult, daemon_msg::Body, runtime_event::Kind,
};
use prost::Message;
use std::time::Duration;
use tonic::transport::{Channel, Endpoint};

/// How long a connection to the core may take, with its TLS. Both ends hold the
/// other to it.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(30);

/// A connection to the core. `Endpoint::connect_timeout` ends before the TLS begins,
/// and a core that stands still takes the connection.
///
/// # Errors
///
/// Why there is no connection, with the address of the core.
pub async fn connect(endpoint: &Endpoint) -> Result<Channel, String> {
    let core = endpoint.uri();
    match tokio::time::timeout(CONNECT_WITHIN, endpoint.connect()).await {
        Ok(connected) => {
            connected.map_err(|e| format!("no connection to the core at {core}: {}", whole(&e)))
        }
        Err(_) => Err(format!(
            "no connection to the core at {core}: no answer in {} s",
            CONNECT_WITHIN.as_secs()
        )),
    }
}

/// `error` with its causes. Alone it is `transport error`, whatever went wrong.
pub fn whole(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        let why = error.to_string();
        // Some errors say what their cause says.
        if !text.ends_with(&why) {
            text = format!("{text}: {why}");
        }
        cause = error.source();
    }
    text
}

/// The most bytes of one message that either end of the link reads. It is
/// 16 times what a daemon may send, so that the core reads the message of a
/// daemon from before [`DAEMON_MSG_MAX`] and makes it fit itself. gRPC's
/// default, 4 MiB, was less than a message that such a daemon sent.
pub const MESSAGE_MAX: usize = 16 * 1024 * 1024;

/// The most bytes of one `DaemonMsg`, counted as it is sent.
pub const DAEMON_MSG_MAX: usize = 1024 * 1024;

/// The most bytes of the JSON of a result. The rest of [`DAEMON_MSG_MAX`]
/// is for what travels with it: the exit, the totals and the attestation.
pub const RESULT_PAYLOAD_MAX: usize = DAEMON_MSG_MAX - 64 * 1024;

/// The bytes of `msg` as it is sent.
pub fn size(msg: &impl Message) -> usize {
    msg.encoded_len()
}

/// The most levels of a JSON text that a run wrote: its result, or a value of
/// a `brief_update` (F5-J90). `serde_json` reads 127 levels, and each thing
/// that holds the text on its way adds levels of its own.
pub const JSON_DEPTH_MAX: usize = 64;

/// Why the JSON of `what` is not carried, when it has more levels than
/// [`JSON_DEPTH_MAX`]. A text that is no JSON is left to its parser.
#[must_use]
pub fn too_deep(what: &str, json: &[u8]) -> Option<String> {
    let levels = depth(json);
    (levels > JSON_DEPTH_MAX).then(|| {
        format!(
            "{what} is nested {levels} levels deep, and JSON of at most {JSON_DEPTH_MAX} levels is carried"
        )
    })
}

/// How many arrays and objects of `json` are open at once at the most. It
/// parses nothing, because a parser has a limit of its own.
fn depth(json: &[u8]) -> usize {
    let (mut open, mut deepest) = (0_usize, 0);
    let (mut in_string, mut escaped) = (false, false);
    for byte in json {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = in_string,
            b'"' => in_string = !in_string,
            _ if in_string => {}
            b'[' | b'{' => {
                open += 1;
                deepest = deepest.max(open);
            }
            b']' | b'}' => open = open.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// The bytes of `msg` as it is sent, when its reader would end the stream
/// on it: more than [`MESSAGE_MAX`].
pub fn unreadable(msg: &impl Message) -> Option<usize> {
    let bytes = msg.encoded_len();
    (bytes > MESSAGE_MAX).then_some(bytes)
}

/// The longest note that [`fit`] ends a cut text with.
const NOTE_MAX: usize = 64;

/// What [`fit`] made of a message over [`DAEMON_MSG_MAX`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fitted {
    /// Its texts were cut.
    Cut,
    /// It was a `Result`, and is a `Death` that says so.
    Death,
    /// It has no body left. The core records such a message as refused.
    Emptied,
}

/// A message that was over [`DAEMON_MSG_MAX`]: its bytes then, and what it
/// is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oversize {
    pub bytes: usize,
    pub now: Fitted,
}

impl std::fmt::Display for Oversize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let now = match self.now {
            Fitted::Cut => "its texts are cut",
            Fitted::Death => "its result is left out, and it is a death that says so",
            Fitted::Emptied => "its body is left out",
        };
        write!(
            f,
            "{} bytes, and one message carries at most {DAEMON_MSG_MAX}: {now}",
            self.bytes
        )
    }
}

/// Makes `msg` fit in [`DAEMON_MSG_MAX`], and says what that took. `None`
/// when it fits already.
///
/// A `Result` becomes a `Death` of the cause `INVALID_RESULT` whose one
/// error names both sizes: a result cut short is no result. In any other
/// message the texts share the room equally, and a text over its share is
/// cut at a character boundary and ends with how many bytes were cut. A
/// message whose share is too small for that note keeps no body.
///
/// The boot id is not a text of the body and is never cut: a daemon makes
/// its own, and the core has read the message by the time it asks.
///
/// A text that held JSON holds none once it is cut, because the note is
/// outside any string. The core reads a `Death.schema_errors_json` that is
/// no JSON as one error, and refuses a `BriefUpdate` whose `value_json` is
/// no JSON, on the record.
pub fn fit(msg: &mut DaemonMsg) -> Option<Oversize> {
    let bytes = msg.encoded_len();
    if bytes <= DAEMON_MSG_MAX {
        return None;
    }
    let mut now = Fitted::Cut;
    if let Some(Body::Result(result)) = &mut msg.body {
        msg.body = Some(Body::Death(refused(std::mem::take(result), bytes)));
        now = Fitted::Death;
    }
    // What is no text stays, so the texts share what it leaves. A text is
    // never longer than its share, so the message fits.
    let all = msg.encoded_len();
    let mut texts = msg.body.as_mut().map(texts).unwrap_or_default();
    let in_texts: usize = texts.iter().map(|text| text.len()).sum();
    let share = DAEMON_MSG_MAX.saturating_sub(all - in_texts) / texts.len().max(1);
    if share >= 2 * NOTE_MAX {
        for text in &mut texts {
            cut(text, share);
        }
    } else {
        msg.body = None;
        now = Fitted::Emptied;
    }
    Some(Oversize { bytes, now })
}

/// The death of an attempt whose `Result` was a message of `bytes` bytes.
fn refused(result: RunResult, bytes: usize) -> Death {
    Death {
        job_id: result.job_id,
        attempt: result.attempt,
        cause: Cause::InvalidResult as i32,
        exit: result.exit,
        schema_errors_json: format!(
            "[\"the result is left out: its message was {bytes} bytes, and one message carries at most {DAEMON_MSG_MAX}\"]"
        ),
        raw_tail_ref: result.raw_tail_ref,
        ..Death::default()
    }
}

/// Cuts `text` to at most `share` bytes, the note included.
pub fn cut(text: &mut String, share: usize) {
    let was = text.len();
    if was <= share {
        return;
    }
    let keep = text.floor_char_boundary(share - NOTE_MAX);
    let note = format!("… [{} of {was} bytes cut]", was - keep);
    text.truncate(keep);
    text.push_str(&note);
}

/// Every text of a message, its ids included: a message fits once each of
/// them is short.
fn texts(body: &mut Body) -> Vec<&mut String> {
    match body {
        Body::Accept(m) => vec![&mut m.job_id],
        Body::Reject(m) => vec![&mut m.job_id, &mut m.detail],
        Body::Started(m) => vec![
            &mut m.job_id,
            &mut m.worktree_path,
            &mut m.branch,
            &mut m.base_sha,
        ],
        Body::RuntimeEvent(m) => {
            let mut out = vec![&mut m.job_id];
            match &mut m.kind {
                Some(Kind::Init(k)) => {
                    out.extend([&mut k.session_ref, &mut k.model]);
                    out.extend(&mut k.tools);
                }
                Some(Kind::ToolUse(k)) => out.extend([&mut k.tool, &mut k.tool_use_id]),
                Some(Kind::ToolResult(k)) => out.push(&mut k.tool_use_id),
                Some(Kind::LimitError(k)) => out.push(&mut k.window),
                Some(Kind::ApiError(k)) => out.push(&mut k.r#type),
                Some(Kind::DirectiveDelivered(k)) => out.push(&mut k.channel),
                Some(Kind::ResultResume(k)) => out.extend(&mut k.errors),
                Some(Kind::Turn(_)) | None => {}
            }
            out
        }
        Body::ResourceSample(m) => vec![&mut m.job_id],
        Body::BriefUpdate(m) => {
            let mut out = vec![&mut m.job_id, &mut m.request_id];
            for op in &mut m.ops {
                out.extend([&mut op.field, &mut op.value_json]);
            }
            out
        }
        Body::Death(m) => {
            let mut out = vec![
                &mut m.job_id,
                &mut m.schema_errors_json,
                &mut m.raw_tail_ref,
            ];
            out.extend(m.exit.as_mut().map(|exit| &mut exit.runtime_subtype));
            if let Some(pushed) = &mut m.wip_push {
                out.extend([
                    &mut pushed.repo,
                    &mut pushed.branch,
                    &mut pushed.remote_head_sha,
                ]);
            }
            out
        }
        Body::Heartbeat(m) => {
            let mut out = Vec::new();
            for runtime in &mut m.runtimes {
                out.extend([
                    &mut runtime.runtime,
                    &mut runtime.version,
                    &mut runtime.probe_detail,
                ]);
            }
            out
        }
        Body::UsageSample(m) => vec![&mut m.pool, &mut m.job_id],
        Body::TokenRequest(m) => vec![&mut m.job_id],
        Body::Attachment(m) => vec![&mut m.id, &mut m.job_id, &mut m.kind],
        Body::CleanupDone(m) => {
            let mut out = vec![&mut m.task_id];
            out.extend(&mut m.removed);
            for kept in &mut m.kept {
                out.extend([&mut kept.path, &mut kept.reason]);
            }
            out
        }
        Body::UsageProbe(m) => vec![&mut m.pool, &mut m.detail],
        // A `Result` is a `Death` before its texts are asked for.
        Body::Result(_) | Body::CmdAck(_) => Vec::new(),
    }
}
