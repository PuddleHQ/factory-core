//! The `claude -p` stream-json output, parsed at the boundary into the
//! normalised messages of flow 5 §4.1, and the end-of-run verdict (§7.4).
//!
//! Pure: lines in, typed values out. The fake runtime speaks the same format,
//! so one parser serves both adapters.

use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fc_proto::hostlink::v1::{
    ApiError, Cause, LimitError, SessionInit, ToolResult, ToolUse, Totals, Turn, UsageSample,
    runtime_event::Kind, usage_sample::Source,
};
use fc_proto::link::{self, RESULT_PAYLOAD_MAX};
use serde_json::Value;

/// One normalised output of a stream line.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Event {
        job_seq: u64,
        kind: Kind,
    },
    /// A job-stream sample; the caller fills `job_id`, `attempt` and `pool`.
    Usage(UsageSample),
}

/// The stream's final `result` event, as far as the verdict needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
    pub subtype: String,
    pub structured_output: Option<Value>,
    pub errors: Vec<String>,
    pub totals: Totals,
}

/// Everything one run's stream said, folded line by line.
#[derive(Debug, Default)]
pub struct StreamParser {
    line_no: u64,
    seen_messages: HashSet<String>,
    turn_no: u32,
    pub session_ref: Option<String>,
    /// The latest turn's input + cache-read + cache-write tokens (F5-J26).
    pub context_tokens: u64,
    pub result: Option<RunResult>,
    /// The daemon ended the run at its result: no output after it counts.
    pub closed: bool,
    /// The first usage limit the stream attested (J102, G33).
    pub limit: Option<LimitError>,
}

impl StreamParser {
    /// A parser whose turn and line counters continue from `prev`, for the
    /// bounded result resume (§7.4): one job's events stay one series.
    #[must_use]
    pub fn continuing(prev: &Self) -> Self {
        Self {
            line_no: prev.line_no,
            turn_no: prev.turn_no,
            session_ref: prev.session_ref.clone(),
            ..Self::default()
        }
    }

    /// The `job_seq` the next line will get.
    #[must_use]
    pub fn next_line(&self) -> u64 {
        self.line_no
    }

    /// Whether the run returned a structured output.
    fn has_output(&self) -> bool {
        (self.result.as_ref()).is_some_and(|r| r.structured_output.is_some())
    }

    /// Whether the run returned an output that the core can take.
    #[must_use]
    pub fn has_valid_output(&self) -> bool {
        matches!(verdict(self, None, None, 0), Verdict::Valid { .. })
    }

    pub fn feed(&mut self, line: &str, now: SystemTime) -> Vec<Out> {
        let job_seq = self.line_no;
        self.line_no += 1;
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let event = |kind| Out::Event { job_seq, kind };
        match (str_at(&v, "type"), str_at(&v, "subtype")) {
            ("system", "init") => {
                self.session_ref = v
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let tools = v
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| t.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                vec![event(Kind::Init(SessionInit {
                    session_ref: self.session_ref.clone().unwrap_or_default(),
                    model: str_at(&v, "model").to_owned(),
                    tools,
                }))]
            }
            ("system", "api_retry") => vec![event(self.api_retry(&v))],
            ("assistant", _) => self.assistant(&v).into_iter().map(event).collect(),
            ("user", _) => content_blocks(&v)
                .filter(|b| str_at(b, "type") == "tool_result")
                .map(|b| {
                    event(Kind::ToolResult(ToolResult {
                        tool_use_id: str_at(b, "tool_use_id").to_owned(),
                    }))
                })
                .collect(),
            ("rate_limit_event", _) => self.rate_limit(&v, now, job_seq),
            // The last output is the result of the run, up to the one at which
            // the daemon ended it (§8.2).
            ("result", _)
                if self.has_output()
                    && (self.closed || v.get("structured_output").is_none_or(Value::is_null)) =>
            {
                Vec::new()
            }
            ("result", subtype) => {
                let usage = v.get("usage").unwrap_or(&Value::Null);
                self.result = Some(RunResult {
                    subtype: subtype.to_owned(),
                    structured_output: v.get("structured_output").filter(|s| !s.is_null()).cloned(),
                    errors: v
                        .get("errors")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|e| e.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                    totals: Totals {
                        turns: u32_at(&v, "num_turns"),
                        input_tokens: u64_at(usage, "input_tokens"),
                        output_tokens: u64_at(usage, "output_tokens"),
                        cache_read_tokens: u64_at(usage, "cache_read_input_tokens"),
                        cache_write_tokens: u64_at(usage, "cache_creation_input_tokens"),
                        cost_usd_estimate: v
                            .get("total_cost_usd")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0),
                    },
                });
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// One `Turn` per `message.id`: its usage repeats on every event of the
    /// id, so only the first counts (verified, fixtures 2026-12-20).
    fn assistant(&mut self, v: &Value) -> Vec<Kind> {
        let mut out = Vec::new();
        let msg = &v["message"];
        let id = str_at(msg, "id");
        if !id.is_empty() && self.seen_messages.insert(id.to_owned()) {
            self.turn_no += 1;
            let u = &msg["usage"];
            let (input, read, write) = (
                u64_at(u, "input_tokens"),
                u64_at(u, "cache_read_input_tokens"),
                u64_at(u, "cache_creation_input_tokens"),
            );
            self.context_tokens = input + read + write;
            out.push(Kind::Turn(Turn {
                turn_no: self.turn_no,
                input_tokens: input,
                output_tokens: u64_at(u, "output_tokens"),
                cache_read_tokens: read,
                cache_write_tokens: write,
                context_tokens: self.context_tokens,
            }));
        }
        for b in content_blocks(v).filter(|b| str_at(b, "type") == "tool_use") {
            out.push(Kind::ToolUse(ToolUse {
                tool: str_at(b, "name").to_owned(),
                tool_use_id: str_at(b, "id").to_owned(),
            }));
        }
        out
    }

    /// `usage_limit` present: the documented limit shape (G33, v2.1.348 with
    /// `CLAUDE_CODE_RETRY_WATCHDOG`). Otherwise a structured API error.
    fn api_retry(&mut self, v: &Value) -> Kind {
        if let Some(limit) = v.get("usage_limit").filter(|l| l.is_object()) {
            let err = LimitError {
                window: str_at(limit, "rate_limit_type").to_owned(),
                reset_at: limit["resets_at"].as_u64().map(epoch_ts),
            };
            self.limit.get_or_insert_with(|| err.clone());
            return Kind::LimitError(err);
        }
        Kind::ApiError(ApiError {
            r#type: str_at(v, "error").to_owned(),
            status: u32_at(v, "error_status"),
        })
    }

    /// `unifiedWindows` with both windows → one sample (J102); a window whose
    /// status is `rejected` → a `LimitError` too. No windows → nothing.
    fn rate_limit(&mut self, v: &Value, now: SystemTime, job_seq: u64) -> Vec<Out> {
        let w = v
            .pointer("/rate_limit_info/unifiedWindows")
            .unwrap_or(&Value::Null);
        let (five, seven) = (&w["five_hour"], &w["seven_day"]);
        let (Some(five_u), Some(seven_u)) =
            (five["utilization"].as_f64(), seven["utilization"].as_f64())
        else {
            return Vec::new();
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the wire type of a percentage is f32"
        )]
        let mut out = vec![Out::Usage(UsageSample {
            five_h_pct: (five_u * 100.0) as f32,
            seven_d_pct: (seven_u * 100.0) as f32,
            five_h_resets_at: five["resetsAt"].as_u64().map(epoch_ts),
            seven_d_resets_at: seven["resetsAt"].as_u64().map(epoch_ts),
            sampled_at: Some(now.into()),
            source: Source::JobStream as i32,
            ..UsageSample::default()
        })];
        for (name, win) in [("five_hour", five), ("seven_day", seven)] {
            if is_limited(str_at(win, "status")) {
                let err = LimitError {
                    window: name.to_owned(),
                    reset_at: win["resetsAt"].as_u64().map(epoch_ts),
                };
                self.limit.get_or_insert_with(|| err.clone());
                out.push(Out::Event {
                    job_seq,
                    kind: Kind::LimitError(err),
                });
            }
        }
        out
    }
}

/// `allowed_warning` still serves requests (SDK types: `allowed |
/// allowed_warning | rejected`); only a refusal is a limit. Judgment, logged.
fn is_limited(status: &str) -> bool {
    !matches!(status, "allowed" | "allowed_warning" | "")
}

/// The verdict on one run, decided once its process has exited.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Valid {
        payload: Value,
    },
    /// §7.4: resume once with `submit your result: <errors>`.
    Resume {
        errors: Vec<String>,
        context_tokens: u64,
    },
    Death {
        cause: Cause,
        limit_reset_at: Option<prost_types::Timestamp>,
        errors: Vec<String>,
    },
}

/// `ordered` is the cause the core named in a `Kill` this run received; it
/// wins over the exit code (§3.8). For the resume run, `resume_of` holds the
/// errors the first run ended with.
#[must_use]
pub fn verdict(
    p: &StreamParser,
    ordered: Option<Cause>,
    resume_of: Option<&[String]>,
    resume_max_tokens: u64,
) -> Verdict {
    let death = |cause, errors| Verdict::Death {
        cause,
        limit_reset_at: if cause == Cause::Usage {
            p.limit.as_ref().and_then(|l| l.reset_at)
        } else {
            None
        },
        errors,
    };
    if let Some(cause) = ordered {
        return death(cause, Vec::new());
    }
    // F5-J53: a result that one message cannot carry is not valid. The run
    // is asked once more, as for a result that breaks its schema.
    let invalid = |errors| {
        if resume_of.is_none() && p.session_ref.is_some() && p.context_tokens < resume_max_tokens {
            Verdict::Resume {
                errors,
                context_tokens: p.context_tokens,
            }
        } else {
            death(Cause::InvalidResult, errors)
        }
    };
    if let Some(payload) = p.result.as_ref().and_then(|r| r.structured_output.as_ref()) {
        let json = payload.to_string();
        if let Some(why) = link::too_deep("the result", json.as_bytes()) {
            return invalid(vec![format!("{why}: submit a flatter one")]);
        }
        let bytes = json.len();
        if bytes <= RESULT_PAYLOAD_MAX {
            return Verdict::Valid {
                payload: payload.clone(),
            };
        }
        return invalid(vec![format!(
            "the result is {bytes} bytes, and one of at most {RESULT_PAYLOAD_MAX} bytes is carried: submit a shorter one"
        )]);
    }
    if p.limit.is_some() {
        return death(Cause::Usage, Vec::new());
    }
    let Some(result) = &p.result else {
        return death(Cause::Unknown, Vec::new());
    };
    if result.subtype == "error_max_turns" {
        return match resume_of {
            // §7.4: the resume ran into its own three-turn cap, not the
            // job's turn ceiling. It still has no valid result, for the
            // reasons the first run ended with.
            Some(first_errors) => death(Cause::InvalidResult, first_errors.to_vec()),
            None => death(Cause::BudgetExceeded, Vec::new()),
        };
    }
    invalid(if result.errors.is_empty() {
        vec![format!(
            "the run ended `{}` without structured_output",
            result.subtype
        )]
    } else {
        result.errors.clone()
    })
}

/// Maps a `Kill.reason` (fc-domain `KillReason`, kebab-case) to the death
/// cause (§3.8, §7.1). An unknown reason is `unknown`.
#[must_use]
pub fn cause_of_kill_reason(reason: &str) -> Cause {
    match reason {
        "core-restart" => Cause::CoreRestart,
        "cancelled" | "superseded" => Cause::Cancelled,
        "budget-exceeded" => Cause::BudgetExceeded,
        "usage-limit" => Cause::Usage,
        _ => Cause::Unknown,
    }
}

fn content_blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v.pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn u64_at(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

fn u32_at(v: &Value, key: &str) -> u32 {
    v[key]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

#[must_use]
pub fn epoch_ts(secs: u64) -> prost_types::Timestamp {
    (UNIX_EPOCH + Duration::from_secs(secs)).into()
}
