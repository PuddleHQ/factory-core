//! The default gate (flow 2 §5): the one place that decides whether the core
//! follows a recommendation that no person chose. What it cannot tell for sure is
//! no default, and the decision stays open for the person it belongs to.

use super::{Batch, carry, edges};
use crate::decision::{
    Decision, DecisionSource, DecisionSubject, DraftSubject, Grade, Person, Rating, Ruling,
};
use crate::event::EventBody;
use crate::ids::{DecisionId, JudgmentId};
use crate::model::{Alert, AlertKind, Subject};
use crate::payload::{Agreement, DecisionDefaulted, Judged};
use crate::state::State;

/// The first default that applies now. `decide` leaves it out while
/// `DEFAULTS_APPLY` holds the gate (F2-J93).
///
/// One default at a time: the next one waits until the rows of the last are there
/// and their deps have moved. So of a pass that grows too large, the last default
/// is the one that made it so (F2-J94).
pub(crate) fn defaults(state: &State) -> Batch {
    let mut decisions = state.decisions.values();
    let default = decisions.find_map(|decision| {
        default_of(state, decision).filter(|default| !is_too_large(state, &default.decision_id))
    });
    let is_settled = || carry::rulings(state).is_empty() && edges::moves(state).is_empty();
    let default = default.filter(|_| is_settled());
    let default = default.map(EventBody::DecisionDefaulted);
    default.into_iter().collect()
}

/// The recommendation of the newest draft, if the core may follow it:
///
/// | grade | the judge of this draft | |
/// |---|---|---|
/// | `easy` | there is none | applies |
/// | `moderate` | agrees, and rates it `easy` or `moderate` | applies |
/// | anything else | | waits for a person |
///
/// And only while [`Decision::takes_default`] says that the decision is open and
/// the driver's: no mark, no class, no hold, and no drafter or judge at work.
fn default_of(state: &State, decision: &Decision) -> Option<DecisionDefaulted> {
    default_by(state, decision, agrees)
}

/// Whether the core would follow the recommendation of the newest draft if each
/// judge that is at work agrees. The page of a decision says so (F2-J93).
pub(crate) fn follows_if_judged(state: &State, decision: &Decision, defaults_apply: bool) -> bool {
    let is_refused = is_too_large(state, &decision.asked.decision_id);
    let judged = decision.with_each_draft_judged();
    let default = default_by(state, &judged, |_, _, _| true);
    defaults_apply && !is_refused && default.is_some()
}

/// `agrees` says whether that judgment is the word of a judge for that draft.
fn default_by(
    state: &State,
    decision: &Decision,
    agrees: impl Fn(&State, JudgmentId, &DraftSubject) -> bool,
) -> Option<DecisionDefaulted> {
    let decision_id = decision.asked.decision_id.clone();
    let (draft_no, entry) = decision.newest_draft()?;
    let option = entry.option(&entry.recommended)?;
    let subject = DraftSubject {
        decision_id: decision_id.clone(),
        draft_no,
    };
    let grade = decision.grade(draft_no, &option.id)?;
    let judgment_id = decision.drafts.get(&draft_no)?.verdict;
    let has_its_word = match (grade, option.rating(), judgment_id) {
        (Grade::Easy, Rating::Easy, verdict) => verdict.is_none(),
        (Grade::Moderate, Rating::Moderate, Some(verdict)) => agrees(state, verdict, &subject),
        (Grade::Easy | Grade::Moderate | Grade::Fundamental, _, _) => false,
    };
    // The core cannot replace a ruling yet (flow 2 §7).
    let replaces = |ruling: &Ruling| ruling.option_id != option.id;
    // Nothing begins or ends a hold yet. So the gate reads that one was asked for.
    let is_asked_to_wait = decision.asked.held_until.is_some();
    let may_apply = has_its_word
        && !is_asked_to_wait
        && entry.undo_plan.is_some()
        && decision.takes_default(draft_no, &option.id)
        && !decision.ruling.as_ref().is_some_and(replaces)
        && !has_lost_its_row(state, decision);
    may_apply.then(|| DecisionDefaulted {
        decision_id,
        draft_no,
        option_id: option.id.clone(),
        judgment_id,
    })
}

/// Whether the judgment is the word of a judge, on exactly this draft, that the
/// option is sound and no harder to undo than `moderate`, and that later work can
/// undo each other option too.
fn agrees(state: &State, judgment_id: JudgmentId, draft: &DraftSubject) -> bool {
    let judgment = state.judgments.get(&judgment_id);
    judgment.is_some_and(|judgment| {
        matches!(
            &judgment.judged,
            Judged::DecisionDefault {
                subject,
                verdict: Agreement::Agree,
                rated: Some(Rating::Easy | Rating::Moderate),
                irreversible_options,
                ..
            } if subject == draft && irreversible_options.is_empty()
        )
    })
}

/// Whether the row that the decision wants to replace has ended. Its option would
/// build work that nobody asks for any more (flow 2 §8.1).
fn has_lost_its_row(state: &State, decision: &Decision) -> bool {
    let subject = decision.asked.subject.as_ref();
    let row = subject.and_then(|DecisionSubject::Task { task_id }| state.tasks.get(task_id));
    decision.asked.source == DecisionSource::Redesign
        && row.is_none_or(|row| row.state.is_terminal())
}

/// Whether the core has found that the default of the newest draft is more than a
/// pass can decide. The alert is the record of it, and `alerts` ends it with the
/// default.
fn is_too_large(state: &State, decision_id: &DecisionId) -> bool {
    let of_it = Subject::Decision {
        decision_id: decision_id.clone(),
    };
    let mut alerts = state.alerts.iter();
    alerts.any(|alert| alert.kind == AlertKind::DecisionDefaultTooLarge && alert.subject == of_it)
}

/// Whether the core would still follow the recommendation, but for its size.
pub(super) fn is_wanted(state: &State, decision_id: &DecisionId) -> bool {
    let decision = state.decisions.get(decision_id);
    decision.is_some_and(|decision| default_of(state, decision).is_some())
}

/// What a person reads of a default that was taken back, because the pass with
/// its tasks did not end within `max` decisions. `firing` is the last of them.
pub(crate) fn too_large(
    state: &State,
    default: &DecisionDefaulted,
    max: usize,
    firing: &str,
) -> Alert {
    let DecisionDefaulted {
        decision_id,
        draft_no,
        option_id,
        ..
    } = default;
    let decision = state.decisions.get(decision_id);
    let whose = decision.map(|decision| state.whose_in_words(decision));
    let answer = decision.map(|decision| decision.to_answer(Person::Driver, None));
    Alert {
        kind: AlertKind::DecisionDefaultTooLarge,
        subject: Subject::Decision {
            decision_id: decision_id.clone(),
        },
        detail: format!(
            "draft {draft_no} recommends option {option_id}, and the core did not follow it by \
             itself: with the tasks of that option it had to decide more than {max} things at once, \
             the last one a `{firing}`. {}. To answer it, {}. An answer with option {option_id} can \
             be refused for the same reason, and then another option is the way on",
            whose.unwrap_or_default(),
            answer.unwrap_or_default(),
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ids::JobId;
    use crate::payload::{DecisionPosted, DecisionRaised};
    use serde_json::json;

    /// D-1 with an `easy` draft, before a rule has read it.
    pub(crate) fn with_a_default_to_apply() -> State {
        let mut state = State::default();
        add_a_default_to_apply(&mut state, "D-1");
        state
    }

    pub(crate) fn add_a_default_to_apply(state: &mut State, id: &str) {
        let raised: DecisionRaised = serde_json::from_value(json!({
            "decision_id": id, "source": "result", "subject": null, "repo": "acme/widgets",
            "question": "?", "context": "", "options_seen": [], "raised_by": null,
            "held_until": null,
        }))
        .unwrap();
        let posted: DecisionPosted = serde_json::from_value(json!({
            "decision_id": id, "draft_no": 1, "job_id": JobId(1),
            "entry": {
                "question": "?", "recommended": "A", "recommendation_why": "", "undo_plan": {},
                "priority": "P2", "detail_md": "",
                "options": [{"id": "A", "title": "", "summary": "", "effort_days": 1,
                    "reversibility": "easy", "why": ""}],
            },
        }))
        .unwrap();
        state.apply_next(&EventBody::DecisionRaised(raised));
        state.apply_next(&EventBody::DecisionPosted(posted));
    }
}
