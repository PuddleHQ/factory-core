//! The typed results of flow 5 §5: one per job kind on the shared envelope.
//! The runtime's JSON is parsed here into a shape that cannot hold the
//! schema's illegal combinations: a hold without its reason, a
//! needs-decision without its id, a `block` with nothing that blocks.
//!
//! Each parser takes the payload of one kind and refuses any other, and the
//! rule that applies a result parses it where it matches the job's kind. So
//! a result of one kind never reaches a job of another.
//!
//! A refusal's text is stored and replayed, so it must never change for a
//! payload a log already holds (`tests/refusal_texts.rs`).

use crate::brief::BriefFinal;
use crate::decision::{Rating, WordList, Words};
use crate::ids::{DecisionId, OptionId, Tags, TaskId};
use crate::knobs::{MAX_FOLLOW_UPS, REVIEW_FINDINGS_MAX, REVIEW_NAME_MAX, REVIEW_TEXT_MAX};
use crate::model::{FixerOutcome, Footprint, HoldCheck, JobKind, ReviewVerdict, WorkerOutcome};
use crate::payload::{Agreement, Answer, Evidence, JudgmentRecorded, Repeats};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchClaim {
    pub name: String,
    pub head_sha: String,
}

/// Display text only; no rule reads it (Q2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrText {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body_md: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUp {
    pub name: String,
    pub text: String,
    pub footprint: Footprint,
    pub required_tags: Tags,
    #[serde(default)]
    pub deps: Vec<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum Hold {
    NotReproducible { check: HoldCheck },
    Duplicate { of_task: TaskId },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Finish { branch: Option<BranchClaim> },
    Checkpoint,
    Hold(Hold),
    FinishNeedsDecision { decision: DecisionId },
}

impl Outcome {
    #[must_use]
    pub fn kind(&self) -> WorkerOutcome {
        match self {
            Self::Finish { .. } => WorkerOutcome::Finish,
            Self::Checkpoint => WorkerOutcome::Checkpoint,
            Self::Hold(_) => WorkerOutcome::Hold,
            Self::FinishNeedsDecision { .. } => WorkerOutcome::FinishNeedsDecision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerResult {
    pub outcome: Outcome,
    pub pr: Option<PrText>,
    pub follow_ups: Vec<FollowUp>,
    pub brief_final: BriefFinal,
}

/// How the run of a fix row ended. A `finish` names what it pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixerEnd {
    Finish { branch: BranchClaim },
    Checkpoint,
}

/// The typed result of a `fixer` job (§5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixerResult {
    pub end: FixerEnd,
    pub follow_ups: Vec<FollowUp>,
    pub brief_final: BriefFinal,
}

/// One finding of a review as its run returns it (§5.6). The record holds it
/// as an [`Evidence`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub file: String,
    pub line: Option<u32>,
    pub what: String,
    pub why: String,
    pub way_out: String,
    pub blocking: bool,
    /// The id of the old finding that this one brings back, unchecked.
    pub repeats: Option<String>,
}

/// What became of a blocking finding of the previous verdict (§5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviousFinding {
    pub finding: String,
    pub fixed: bool,
    pub why: String,
}

/// The typed result of a `review` job. A `block` has a blocking finding,
/// and a `pass` or `notes` has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewResult {
    pub verdict: ReviewVerdict,
    pub findings: Vec<Finding>,
    pub previous: Vec<PreviousFinding>,
    pub summary: String,
    pub brief_final: BriefFinal,
}

/// The envelope of §5.1 around a payload `P`, with its `kind` read as `K`.
///
/// The text of a refusal is a recorded decision (`result.refused.reason`),
/// and replay recomputes it. A text that serde derives from an enum lists
/// the enum's variants, so no enum that can grow is parsed here: `kind` is
/// a [`WorkerTag`] for a worker and a string for every later kind. The
/// names `RawEnvelope` and `RawPayload` are in stored texts too.
#[derive(Deserialize)]
struct RawEnvelope<K, P> {
    schema: String,
    kind: K,
    payload: P,
    brief_final: BriefFinal,
}

/// The `kind` of a worker result. It keeps its one variant for ever: the
/// logs since the skeleton hold `` unknown variant `<kind>`, expected
/// `worker` `` for every other string.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum WorkerTag {
    Worker,
}

/// The payload and the final brief of a result of a kind later than
/// `worker`, named `kind` on the wire. A result of any other kind is
/// refused with one text, whatever kinds exist, before its payload is read.
fn envelope_of<P: DeserializeOwned>(
    kind: &str,
    schema: &str,
    payload: &Value,
) -> Result<(P, BriefFinal), String> {
    let raw: RawEnvelope<String, Value> =
        serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
    if raw.kind != kind {
        return Err(format!("kind {:?}, expected {kind:?}", raw.kind));
    }
    if raw.schema != schema {
        return Err(format!("schema {:?}, expected {schema:?}", raw.schema));
    }
    let payload = serde_json::from_value(raw.payload).map_err(|e| e.to_string())?;
    Ok((payload, raw.brief_final))
}

#[derive(Deserialize)]
struct RawPayload {
    outcome: WorkerOutcome,
    branch: Option<BranchClaim>,
    pr: Option<PrText>,
    #[serde(default)]
    follow_ups: Vec<FollowUp>,
    hold: Option<Hold>,
    needs_decision: Option<DecisionId>,
}

/// The core's own validation of a worker result; its verdict is authoritative
/// (flow 5 §3.11). The error names what failed.
pub fn parse_worker_result(payload: &Value) -> Result<WorkerResult, String> {
    let raw: RawEnvelope<WorkerTag, RawPayload> =
        serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
    let expected = JobKind::Worker.schema();
    if raw.schema != expected {
        return Err(format!("schema {:?}, expected {expected:?}", raw.schema));
    }
    let WorkerTag::Worker = raw.kind;
    check_length(&raw.payload.follow_ups)?;
    let outcome = match raw.payload.outcome {
        WorkerOutcome::Finish => Outcome::Finish {
            branch: raw.payload.branch,
        },
        WorkerOutcome::Checkpoint => Outcome::Checkpoint,
        WorkerOutcome::Hold => {
            Outcome::Hold(raw.payload.hold.ok_or("outcome hold requires `hold`")?)
        }
        WorkerOutcome::FinishNeedsDecision => Outcome::FinishNeedsDecision {
            decision: raw
                .payload
                .needs_decision
                .ok_or("outcome finish-needs-decision requires `needs_decision`")?,
        },
    };
    Ok(WorkerResult {
        outcome,
        pr: raw.payload.pr,
        follow_ups: raw.payload.follow_ups,
        brief_final: raw.brief_final,
    })
}

fn check_length(follow_ups: &[FollowUp]) -> Result<(), String> {
    let entries = follow_ups.len();
    if entries > MAX_FOLLOW_UPS {
        return Err(format!(
            "follow_ups has {entries} entries, at most {MAX_FOLLOW_UPS}"
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct RawFix {
    outcome: FixerOutcome,
    branch: Option<BranchClaim>,
    #[serde(default)]
    follow_ups: Vec<FollowUp>,
}

/// The core's own validation of a fixer result (flow 5 §5.2, F5-J120).
pub fn parse_fixer_result(payload: &Value) -> Result<FixerResult, String> {
    let (fix, brief_final): (RawFix, BriefFinal) =
        envelope_of("fixer", JobKind::Fixer.schema(), payload)?;
    check_length(&fix.follow_ups)?;
    let end = match fix.outcome {
        FixerOutcome::Finish => FixerEnd::Finish {
            branch: fix.branch.ok_or("outcome finish requires `branch`")?,
        },
        FixerOutcome::Checkpoint => FixerEnd::Checkpoint,
    };
    Ok(FixerResult {
        end,
        follow_ups: fix.follow_ups,
        brief_final,
    })
}

#[derive(Deserialize)]
struct RawReview {
    verdict: ReviewVerdict,
    #[serde(default)]
    findings: Vec<Finding>,
    #[serde(default)]
    previous: Vec<PreviousFinding>,
    summary: String,
}

impl RawReview {
    /// The refusal of the first text that is too long, in the order of §5.6.
    /// It names the text and its length, and never repeats a word of it.
    fn too_long(&self) -> Option<String> {
        let findings = self.findings.iter().zip(1..).flat_map(|(finding, n)| {
            [
                ("file", &finding.file, REVIEW_NAME_MAX),
                ("what", &finding.what, REVIEW_TEXT_MAX),
                ("why", &finding.why, REVIEW_TEXT_MAX),
                ("way_out", &finding.way_out, REVIEW_TEXT_MAX),
            ]
            .map(|(field, text, max)| (format!("finding {n}: {field}"), text, max))
        });
        let previous = self.previous.iter().zip(1..).flat_map(|(answer, n)| {
            [
                ("finding", &answer.finding, REVIEW_NAME_MAX),
                ("why", &answer.why, REVIEW_TEXT_MAX),
            ]
            .map(|(field, text, max)| (format!("previous {n}: {field}"), text, max))
        });
        let summary = ("summary".to_owned(), &self.summary, REVIEW_TEXT_MAX);
        findings
            .chain(previous)
            .chain([summary])
            .find_map(|(field, text, max)| {
                let characters = text.chars().count();
                (characters > max)
                    .then(|| format!("{field} has {characters} characters, at most {max}"))
            })
    }
}

/// The core's own validation of a review result (flow 5 §5.6).
pub fn parse_review_result(payload: &Value) -> Result<ReviewResult, String> {
    let (review, brief_final): (RawReview, BriefFinal) =
        envelope_of("review", JobKind::Review.schema(), payload)?;
    let findings = review.findings.len();
    if findings > REVIEW_FINDINGS_MAX {
        return Err(format!(
            "{findings} findings, at most {REVIEW_FINDINGS_MAX}"
        ));
    }
    if let Some(refusal) = review.too_long() {
        return Err(refusal);
    }
    let blocking = review.findings.iter().any(|f| f.blocking);
    match review.verdict {
        ReviewVerdict::Block if !blocking => {
            return Err("verdict block requires a blocking finding".into());
        }
        ReviewVerdict::Pass | ReviewVerdict::Notes if blocking => {
            return Err("a blocking finding requires the verdict block".into());
        }
        ReviewVerdict::Pass | ReviewVerdict::Notes | ReviewVerdict::Block => {}
    }
    Ok(ReviewResult {
        verdict: review.verdict,
        findings: review.findings,
        previous: review.previous,
        summary: review.summary,
        brief_final,
    })
}

/// The payload of a drafter's result (flow 2 §4), which `entry::read` checks: that
/// takes the decision that it is for.
pub fn parse_drafter_result(payload: &Value) -> Result<Value, String> {
    let kind = JobKind::DecisionDrafter;
    let (payload, _) = envelope_of("decision-drafter", kind.schema(), payload)?;
    Ok(payload)
}

/// What a judge says of a draft (flow 2 §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeResult {
    pub verdict: Agreement,
    pub rated: Rating,
    pub irreversible_options: BTreeSet<OptionId>,
    pub reason: Words,
    pub evidence: WordList,
}

/// The core's own validation of a judge's result. A refusal names every fault, as
/// that of a draft does (F2-J70). `options` are those of the draft.
///
/// The rating beats the verdict: a judge that agrees with an option and rates it
/// `fundamental` or `irreversible` disagrees with the grade of the draft.
pub fn parse_judge_result(
    payload: &Value,
    options: &BTreeSet<&OptionId>,
) -> Result<JudgeResult, String> {
    let (said, _): (Value, _) = envelope_of("judge", JobKind::Judge.schema(), payload)?;
    let verdict = one_of(&said, "verdict", "verdict", |verdict| match verdict {
        "agree" => Some(Agreement::Agree),
        "disagree" => Some(Agreement::Disagree),
        "unsure" => Some(Agreement::Unsure),
        _ => None,
    });
    let rated = one_of(&said, "rated", "rating", |rated| match rated {
        "easy" => Some(Rating::Easy),
        "moderate" => Some(Rating::Moderate),
        "fundamental" => Some(Rating::Fundamental),
        "irreversible" => Some(Rating::Irreversible),
        _ => None,
    });
    let reason = text_of(&said, "reason").and_then(|reason| {
        if reason.trim().is_empty() {
            return Err("`reason` is empty".to_owned());
        }
        Words::new(reason.to_owned()).map_err(|long| format!("`reason` is too long: {long}"))
    });
    let irreversible = texts_of(&said, "irreversible_options").and_then(|ids| {
        let ids: BTreeSet<OptionId> = ids.into_iter().map(OptionId).collect();
        let unknown = ids.iter().filter(|id| !options.contains(id));
        let mut unknown = unknown.map(|id| format!("\"{}\"", quoted(&id.0)));
        let named: Vec<String> = unknown.by_ref().take(IDS_NAMED).collect();
        if named.is_empty() {
            return Ok(ids);
        }
        let more = match unknown.count() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let named = named.join(", ");
        Err(format!(
            "`irreversible_options` has {named}{more}, and the draft has no option with such an `id`"
        ))
    });
    let evidence = texts_of(&said, "evidence").and_then(|texts| {
        WordList::new(texts).map_err(|long| format!("`evidence` is too long: {long}"))
    });
    match (verdict, rated, irreversible, reason, evidence) {
        (Ok(verdict), Ok(rated), Ok(irreversible_options), Ok(reason), Ok(evidence)) => {
            Ok(JudgeResult {
                verdict: match (verdict, rated) {
                    (Agreement::Agree, Rating::Fundamental | Rating::Irreversible) => {
                        Agreement::Disagree
                    }
                    (said, _) => said,
                },
                rated,
                irreversible_options,
                reason,
                evidence,
            })
        }
        (verdict, rated, irreversible, reason, evidence) => {
            let faults = [
                verdict.err(),
                rated.err(),
                irreversible.err(),
                reason.err(),
                evidence.err(),
            ];
            Err(faults.into_iter().flatten().collect::<Vec<_>>().join("; "))
        }
    }
}

fn field_of<'j>(json: &'j Value, name: &str) -> Result<&'j Value, String> {
    let field = json.get(name).filter(|value| !value.is_null());
    field.ok_or_else(|| format!("`{name}` is missing"))
}

fn text_of<'j>(json: &'j Value, name: &str) -> Result<&'j str, String> {
    let text = field_of(json, name)?.as_str();
    text.ok_or_else(|| format!("`{name}` is not a text"))
}

fn texts_of(json: &Value, name: &str) -> Result<Vec<String>, String> {
    let list = field_of(json, name)?.as_array();
    let texts = list.and_then(|list| {
        let texts = list.iter().map(|text| text.as_str().map(str::to_owned));
        texts.collect()
    });
    texts.ok_or_else(|| format!("`{name}` is not a list of texts"))
}

fn one_of<T>(
    json: &Value,
    name: &str,
    what: &str,
    read: impl FnOnce(&str) -> Option<T>,
) -> Result<T, String> {
    let text = text_of(json, name)?;
    read(text).ok_or_else(|| format!("`{name}` \"{}\" is no {what}", quoted(text)))
}

impl ReviewResult {
    /// Holds the result to the last verdict of the PR, and returns its
    /// findings and its answers as the record keeps them (flow 5 §5.6).
    /// Refused is only what leaves open whether an old blocking finding still
    /// blocks. An answer to anything else is ignored.
    pub fn held_to(
        self,
        last: Option<&JudgmentRecorded>,
    ) -> Result<(Vec<Evidence>, Vec<Answer>), String> {
        let old: Vec<(String, bool)> = last
            .into_iter()
            .flat_map(JudgmentRecorded::findings)
            .map(|(id, finding)| (id.to_string(), finding.blocking))
            .collect();
        // Of two answers, both have to say fixed.
        let answer_to = |id: &String| {
            let answers = self.previous.iter().filter(|a| a.finding.trim() == id);
            answers.min_by_key(|answer| answer.fixed)
        };
        let answers: Vec<Answer> = old
            .iter()
            .filter_map(|(id, _)| {
                answer_to(id).map(|answer| Answer {
                    finding: id.clone(),
                    fixed: answer.fixed,
                    why: answer.why.clone(),
                })
            })
            .collect();
        let blocked = || old.iter().filter(|(_, blocking)| *blocking);
        if let Some((id, _)) = blocked().find(|(id, _)| answer_to(id).is_none()) {
            return Err(format!("previous names no answer to {id}"));
        }
        let is_repeated = |id: &String| {
            let mut repeats = self.findings.iter().filter(|f| f.blocking);
            repeats.any(|f| f.repeats.as_ref().is_some_and(|named| named.trim() == id))
        };
        let is_open = |id: &String| answer_to(id).is_some_and(|answer| !answer.fixed);
        if let Some((id, _)) = blocked().find(|(id, _)| is_open(id) && !is_repeated(id)) {
            return Err(format!(
                "{id} is not fixed, and no blocking finding repeats it"
            ));
        }
        let repeats = |named: String| {
            let named = named.trim();
            if old.iter().any(|(id, _)| id == named) {
                Repeats::Known(named.to_owned())
            } else {
                Repeats::Unknown(quoted(named))
            }
        };
        let evidence = self
            .findings
            .into_iter()
            .map(|finding| Evidence {
                file: finding.file,
                line: finding.line,
                what: finding.what,
                why: finding.why,
                way_out: finding.way_out,
                blocking: finding.blocking,
                repeats: finding.repeats.map(repeats),
            })
            .collect();
        Ok((evidence, answers))
    }
}

/// The most characters of a result's string that a field of the core quotes.
const QUOTED_MAX: usize = 80;

/// The most unknown ids that one refusal names. It counts the others.
const IDS_NAMED: usize = 20;

/// The text, or its first [`QUOTED_MAX`] characters and three dots.
pub(crate) fn shortened(text: &str) -> String {
    let mut cut: String = text.chars().take(QUOTED_MAX).collect();
    if cut.len() < text.len() {
        cut.push_str("...");
    }
    cut
}

/// A string of a result as the core quotes it in a field of its own (F5-J46):
/// cut, then escaped as `{:?}` does, without the outer quotes. A log holds
/// what this returns, so it never changes.
pub(crate) fn quoted(text: &str) -> String {
    let escaped = format!("{:?}", shortened(text));
    let inner = escaped.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
    inner.unwrap_or_default().to_owned()
}
