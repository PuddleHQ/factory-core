//! The daemon-local MCP server of flow 5 §3.11. `factory-daemon mcp --socket
//! <s> --job <id> --attempt <n>` speaks MCP over stdio to the runtime and
//! offers `brief_update`; each call goes to the daemon's `mcp.sock`, which
//! checks it, spools a `BriefUpdate` and waits a short while for the core's
//! `BriefUpdateReply`. While the stream is down the call is spooled and
//! answered `accepted, pending` (F5-J17). `submit_result` is not offered: the
//! only runtime, `claude -p`, returns its result as `structured_output`.

use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use fc_proto::hostlink::v1::{BriefOp, BriefUpdate, BriefUpdateReply, brief_op, daemon_msg::Body};
use fc_proto::link;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::oneshot;

use crate::ledger::AttemptKey;
use crate::spool::Outbox;

/// The MCP server name: the tool is `mcp__factory__brief_update`.
pub const SERVER: &str = "factory";
/// How long a call waits for the core's verdict before it answers `pending`.
const REPLY_WAIT: Duration = Duration::from_secs(10);

/// One `brief_update` call, from the MCP process to the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub job_id: String,
    pub attempt: u32,
    pub ops: Value,
}

/// The daemon's answer to a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Answer {
    Accepted { directives: Vec<String> },
    Pending,
    Refused { errors: Vec<String> },
}

/// Parses the tool's `ops` argument: a non-empty list of `{op, field,
/// value}` with `op` one of `set`, `append`, `replace`. The field and the
/// value's shape are the core's to check (§6), but for the depth of the value
/// (F5-J90): the run then reads why also while the core is away.
pub fn parse_ops(ops: &Value) -> Result<Vec<BriefOp>, Vec<String>> {
    let Some(list) = ops.as_array().filter(|l| !l.is_empty()) else {
        return Err(vec!["ops must be a non-empty array".to_owned()]);
    };
    let mut errors = Vec::new();
    let mut out = Vec::new();
    for (i, op) in list.iter().enumerate() {
        let kind = match op["op"].as_str() {
            Some("set") => brief_op::Op::Set,
            Some("append") => brief_op::Op::Append,
            Some("replace") => brief_op::Op::Replace,
            other => {
                errors.push(format!(
                    "ops[{i}].op must be set, append or replace, not {other:?}"
                ));
                continue;
            }
        };
        let Some(field) = op["field"].as_str().filter(|f| !f.is_empty()) else {
            errors.push(format!("ops[{i}].field must be a non-empty string"));
            continue;
        };
        let Some(value) = op.get("value") else {
            errors.push(format!("ops[{i}].value is missing"));
            continue;
        };
        let value_json = value.to_string();
        if let Some(why) = link::too_deep(&format!("ops[{i}].value"), value_json.as_bytes()) {
            errors.push(why);
            continue;
        }
        out.push(BriefOp {
            op: kind as i32,
            field: field.to_owned(),
            value_json,
        });
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The daemon side: spools checked calls and routes the core's replies back.
pub struct Desk {
    outbox: Outbox,
    request_prefix: String,
    next: AtomicU64,
    waiting: Mutex<HashMap<String, oneshot::Sender<BriefUpdateReply>>>,
}

impl Desk {
    #[must_use]
    pub fn new(outbox: Outbox, boot_id: &str) -> Self {
        Self {
            outbox,
            request_prefix: boot_id.to_owned(),
            next: AtomicU64::new(1),
            waiting: Mutex::default(),
        }
    }

    /// A `BriefUpdateReply` from the core. One nobody waits for any more
    /// (the call answered `pending`) is dropped.
    pub fn reply(&self, reply: BriefUpdateReply) {
        let waiter = self
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&reply.request_id);
        if let Some(tx) = waiter {
            // The call may have timed out and dropped its receiver just now.
            tx.send(reply).ok();
        }
    }

    /// One call. `live` says whether this daemon runs the attempt now.
    pub async fn call(&self, call: Call, live: bool) -> Answer {
        if !live {
            return Answer::Refused {
                errors: vec![format!(
                    "{}/a{} is not an attempt running on this host",
                    call.job_id, call.attempt
                )],
            };
        }
        let ops = match parse_ops(&call.ops) {
            Ok(ops) => ops,
            Err(errors) => return Answer::Refused { errors },
        };
        let request_id = format!(
            "{}-{}",
            self.request_prefix,
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        let (tx, rx) = oneshot::channel();
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request_id.clone(), tx);
        let body = Body::BriefUpdate(BriefUpdate {
            job_id: call.job_id,
            attempt: call.attempt,
            request_id: request_id.clone(),
            ops,
        });
        if let Err(e) = self.outbox.send(body) {
            self.waiting
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&request_id);
            return Answer::Refused {
                errors: vec![format!("the daemon could not spool the update: {e}")],
            };
        }
        match tokio::time::timeout(REPLY_WAIT, rx).await {
            Ok(Ok(reply)) if reply.ok => Answer::Accepted {
                directives: reply.directives,
            },
            Ok(Ok(reply)) => Answer::Refused {
                errors: reply.errors,
            },
            _ => {
                self.waiting
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&request_id);
                Answer::Pending
            }
        }
    }

    /// Serves calls on `path` (mode 0600 in the 0700 state dir): one JSON
    /// `Call` line in, one JSON `Answer` line out.
    pub async fn serve(
        self: std::sync::Arc<Self>,
        path: &Path,
        live: impl Fn(&AttemptKey) -> bool + Send + Sync + Clone + 'static,
    ) -> std::io::Result<()> {
        // A socket left by an earlier run, if any; bind reports any real problem.
        std::fs::remove_file(path).ok();
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        loop {
            let (stream, _) = listener.accept().await?;
            let (me, live) = (self.clone(), live.clone());
            tokio::spawn(async move {
                let (rd, mut wr) = stream.into_split();
                let request = BufReader::new(rd)
                    .lines()
                    .next_line()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let answer = match serde_json::from_str::<Call>(&request) {
                    Ok(call) => {
                        let key = AttemptKey {
                            job_id: call.job_id.clone(),
                            attempt: call.attempt,
                        };
                        me.call(call, live(&key)).await
                    }
                    Err(e) => Answer::Refused {
                        errors: vec![format!("malformed call: {e}")],
                    },
                };
                let mut out = serde_json::to_string(&answer).unwrap_or_default();
                out.push('\n');
                // A runtime that hung up gets no answer; nothing else to do.
                wr.write_all(out.as_bytes()).await.ok();
            });
        }
    }
}

/// The `brief_update` tool as `tools/list` shows it.
#[must_use]
pub fn brief_update_tool() -> Value {
    json!({
        "name": "brief_update",
        "description": "Record progress in this task's brief, which the next attempt reads. \
            Each op is {op, field, value}: `set` a scalar field (next_step, state.notes), \
            `append` to a list (done, decisions, dead_ends, verified, assumed), or `replace` \
            a whole field (target_dirs, open_questions).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "ops": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "op": {"type": "string", "enum": ["set", "append", "replace"]},
                            "field": {"type": "string"},
                            "value": {}
                        },
                        "required": ["op", "field", "value"]
                    }
                }
            },
            "required": ["ops"]
        }
    })
}

/// One JSON-RPC message from the runtime, and the reply to write, if any.
/// `call` runs a `brief_update` with the tool's arguments.
pub fn handle(msg: &Value, call: impl FnOnce(&Value) -> Answer) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": msg
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")}
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": [brief_update_tool()]}),
        "tools/call"
            if msg.pointer("/params/name").and_then(Value::as_str) == Some("brief_update") =>
        {
            let ops = msg.pointer("/params/arguments/ops").unwrap_or(&Value::Null);
            let (text, is_error) = match call(ops) {
                Answer::Accepted { directives } if directives.is_empty() => {
                    ("accepted".to_owned(), false)
                }
                Answer::Accepted { directives } => (
                    format!("accepted; directives: {}", directives.join("; ")),
                    false,
                ),
                Answer::Pending => ("accepted, pending".to_owned(), false),
                Answer::Refused { errors } => (format!("refused: {}", errors.join("; ")), true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        "tools/call" => {
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": {
                "code": -32602, "message": format!("unknown tool {}", msg.pointer("/params/name").unwrap_or(&Value::Null))}}));
        }
        other => {
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": {
                "code": -32601, "message": format!("method {other} not found")}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// The reply to one line of the runtime, if any. A request that cannot be read
/// is answered with an error: its run waits for the reply, and it can wait up
/// to its wall clock (F5-J90). Nobody waits for a line without an `id`.
pub fn answer(line: &str, call: impl FnOnce(&Value) -> Answer) -> Option<Value> {
    /// What names a request. The parser reads past the rest of the line at any
    /// depth.
    #[derive(Deserialize)]
    struct Named {
        id: Value,
    }
    match serde_json::from_str(line) {
        Ok(msg) => handle(&msg, call),
        Err(error) => {
            let named: Named = serde_json::from_str(line).ok()?;
            let why = link::too_deep("the request", line.as_bytes())
                .unwrap_or_else(|| format!("the request cannot be read: {error}"));
            Some(json!({"jsonrpc": "2.0", "id": named.id, "error": {
                "code": -32700, "message": why}}))
        }
    }
}

/// `factory-daemon mcp`: the stdio loop the runtime starts.
pub fn mcp_main(socket: &Path, job_id: &str, attempt: u32) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let reply = answer(&line?, |ops| {
            ask_daemon(
                socket,
                &Call {
                    job_id: job_id.to_owned(),
                    attempt,
                    ops: ops.clone(),
                },
            )
            .unwrap_or_else(|e| Answer::Refused {
                errors: vec![format!("the daemon is not reachable: {e}")],
            })
        });
        if let Some(reply) = reply {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn ask_daemon(socket: &Path, call: &Call) -> std::io::Result<Answer> {
    let mut s = std::os::unix::net::UnixStream::connect(socket)?;
    let mut line = serde_json::to_string(call)?;
    line.push('\n');
    s.write_all(line.as_bytes())?;
    s.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    Ok(serde_json::from_str(reply.trim())?)
}
