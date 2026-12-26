//! A second model beside the default gate and the rights of the driver (flow 2 §5 and
//! §11), read from the log by the words of the flow.

use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What the log says of one decision, by the words of flow 2 §5 and not by those
/// of the code.
#[derive(Debug, Default)]
pub struct Seen {
    pub ordered: u32,
    pub entries: BTreeMap<u32, Value>,
    pub verdicts: BTreeMap<u32, (JudgmentId, String, Option<String>)>,
    /// A judge found an option that no later work can undo.
    has_irreversible: bool,
    /// What stands in the way whatever the drafts say: a mark, a hold, the end of
    /// the decision, and the end of the row that a redesign replaces.
    pub in_the_way: BTreeSet<&'static str>,
}

impl Seen {
    pub fn see(&mut self, body: &EventBody) {
        let stored = body.to_envelope();
        let payload = &stored.payload;
        let draft_no = || {
            payload["draft_no"]
                .as_u64()
                .and_then(|no| u32::try_from(no).ok())
                .expect("a number")
        };
        match body.type_name() {
            "decision.raised" => self.ordered = 1,
            "decision.redraft_requested" => self.ordered += 1,
            "decision.posted" => {
                self.entries.insert(draft_no(), payload["entry"].clone());
            }
            "decision.marked_fundamental" | "decision.marked_irreversible" => {
                self.in_the_way.insert("mark");
            }
            "decision.defaulted" | "decision.answered" | "decision.withdrawn"
            | "decision.closed" => {
                self.in_the_way.insert("end");
            }
            "decision.held" => {
                self.in_the_way.insert("hold");
            }
            "decision.released" => {
                self.in_the_way.remove("hold");
                // The task did its work, and a new draft is made from that.
                self.ordered += u32::from(payload["outcome"] == "done");
            }
            other => assert!(
                ["decision.carried", "decision.deferred", "decision.steered"].contains(&other),
                "the model does not know {other}"
            ),
        }
    }

    pub fn judge(&mut self, judgment: &JudgmentRecorded) {
        if let Judged::DecisionDefault {
            subject,
            verdict,
            rated,
            irreversible_options,
            ..
        } = &judgment.judged
        {
            self.has_irreversible |= !irreversible_options.is_empty();
            let word = |value: Value| value.as_str().map(str::to_owned);
            let said = word(json!(verdict)).expect("a word");
            let verdict = (judgment.judgment_id, said, word(json!(rated)));
            self.verdicts.insert(subject.draft_no, verdict);
        }
    }

    /// Whether the id of an option is all that stands in the way of a default.
    pub fn waits_for_an_id(&mut self) -> bool {
        let has_one = std::mem::take(&mut self.has_irreversible);
        let is_allowed = self.allowed().is_some();
        self.has_irreversible = has_one;
        has_one && is_allowed
    }

    /// The draft, the option and the judgment of the default that the flow allows.
    pub fn allowed(&self) -> Option<(u32, String, Option<JudgmentId>)> {
        if !self.in_the_way.is_empty() || !self.is_the_drivers() {
            return None;
        }
        let chosen = recommended(&self.entries[&self.ordered]);
        let id = chosen["id"].as_str().expect("an id").to_owned();
        if chosen["reversibility"] == "easy" {
            return Some((self.ordered, id, None));
        }
        let (judgment, verdict, _) = &self.verdicts[&self.ordered];
        (verdict == "agree").then_some((self.ordered, id, Some(*judgment)))
    }

    /// Whether the driver may settle it: nobody marked it, no draft and no judge gave it
    /// to the user, and each draft is in and has the word of its judge if it needs one.
    pub fn is_the_drivers(&self) -> bool {
        let is_marked = self.in_the_way.contains("mark");
        if is_marked || self.has_irreversible || !self.entries.contains_key(&self.ordered) {
            return false;
        }
        let mut was_fundamental = BTreeSet::new();
        for (draft_no, entry) in &self.entries {
            for option in entry["options"].as_array().expect("options") {
                if !option["irreversible_class"].is_null() {
                    return false;
                }
                if option["reversibility"] == "fundamental" {
                    was_fundamental.insert(option["id"].to_string());
                }
            }
            let chosen = recommended(entry);
            if was_fundamental.contains(&chosen["id"].to_string()) {
                return false;
            }
            let needs_a_judge = chosen["reversibility"] == "moderate";
            let rated = self.verdicts.get(draft_no).map(|(_, _, rated)| rated);
            let is_the_users = matches!(
                rated,
                Some(Some(rated)) if ["fundamental", "irreversible"].contains(&rated.as_str())
            );
            if is_the_users || (needs_a_judge && rated.is_none()) {
                return false;
            }
        }
        true
    }
}

/// The option that a draft recommends.
fn recommended(entry: &Value) -> Value {
    let options = entry["options"].as_array().expect("options").iter();
    let mut options = options.filter(|option| option["id"] == entry["recommended"]);
    options.next().expect("the recommended option").clone()
}

/// The decision that an event is about.
pub fn decision_of(body: &EventBody) -> Option<String> {
    let payload = body.to_envelope().payload;
    let is_of_one = body.type_name().starts_with("decision.");
    let id = payload["decision_id"].as_str()?;
    is_of_one.then(|| id.to_owned())
}
