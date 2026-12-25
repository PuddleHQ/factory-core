//! What a row waits for when it needs a decision (flow 4 §2), and whose turn it
//! is. [`Decision::in_force`] says whether a need is met, and nothing else does.

use crate::decision::{Decision, DecisionState, RatingJob, Ruling, Whose};
use crate::ids::DecisionId;
use crate::knobs;
use crate::model::RulingRef;
use crate::rules::drafts;
use crate::state::{State, Task};
use std::collections::BTreeSet;

/// What a decision waits for now, whoever's it is and whether or not it is held.
/// Every text that tells a person so is made from this (F2-J116).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Awaited {
    /// The drafter of this draft, which has not finished.
    Draft(u32),
    /// The drafter of this draft failed, so somebody has to order a new one.
    NewDraft {
        failed: u32,
    },
    /// The judge of this draft, which is not always the newest.
    Verdict(u32),
    Answer,
}

impl State {
    pub(crate) fn awaited(&self, decision: &Decision) -> Awaited {
        let id = &decision.asked.decision_id;
        match (decision.awaited_draft(), decision.whose()) {
            (Some(failed), _) if drafts::has_failed(self, id) => Awaited::NewDraft { failed },
            (Some(draft_no), _) => Awaited::Draft(draft_no),
            (None, Whose::Unrated(RatingJob::Judge { draft_no })) => Awaited::Verdict(draft_no),
            (None, _) => Awaited::Answer,
        }
    }

    /// The decisions that the row waits for. One that closed as a duplicate has
    /// the name of the one that replaced it. An id that no decision has is
    /// never in force.
    #[must_use]
    pub fn unmet_needs(&self, row: &Task) -> BTreeSet<DecisionId> {
        let unmet = row
            .needs
            .iter()
            .filter_map(|need| match self.needed_decision(need) {
                Some(decision) if decision.in_force().is_some() => None,
                Some(decision) => Some(&decision.asked.decision_id),
                None => Some(need),
            });
        unmet.cloned().collect()
    }

    /// The ruling, with its decision, unless another option replaced it.
    #[must_use]
    pub fn ruling(&self, named: &RulingRef) -> Option<(&Decision, &Ruling)> {
        let decision = self.decisions.get(&named.decision_id)?;
        let ruling = decision.ruling.as_ref()?;
        (ruling.ruling_no == named.ruling_no).then_some((decision, ruling))
    }

    /// The decisions that hold rows which have not started, in words: the
    /// oldest ones, and how many more. An id that no decision has is left out,
    /// because nobody can answer it.
    pub(crate) fn awaited_decisions(&self) -> Option<String> {
        let rows = self.tasks.values().filter(|row| row.state.is_unstarted());
        let ids: BTreeSet<DecisionId> = rows.flat_map(|row| self.unmet_needs(row)).collect();
        let known = ids.iter().filter_map(|id| self.decisions.get(id));
        let mut oldest: Vec<&Decision> = known.collect();
        oldest.sort_by_key(|decision| decision.raised_seq);
        let named = oldest.iter().take(knobs::IDLE_DECISIONS_NAMED);
        let named = self.decisions_in_words(named.map(|decision| &decision.asked.decision_id));
        match oldest.len().saturating_sub(knobs::IDLE_DECISIONS_NAMED) {
            _ if oldest.is_empty() => None,
            0 => Some(named),
            more => Some(format!("{named} and {more} more")),
        }
    }

    /// `decision <id> (<whose turn it is>)`, for each of them.
    pub(crate) fn decisions_in_words<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a DecisionId>,
    ) -> String {
        let turn = |id| {
            let decision = self.decisions.get(id);
            decision.map_or_else(|| "no decision has this id".to_owned(), |it| self.turn(it))
        };
        let ids = ids.into_iter();
        let each: Vec<String> = ids.map(|id| format!("{id} ({})", turn(id))).collect();
        format!("decision {}", each.join(", "))
    }

    /// Who or what a decision that is not in force waits for.
    fn turn(&self, decision: &Decision) -> String {
        let awaited = self.awaited(decision);
        // The core itself orders the next draft of a held one, when its task is done.
        let failed = |draft_no| match decision.state {
            DecisionState::Held { .. } => format!("draft {draft_no} failed"),
            DecisionState::Raised
            | DecisionState::Open
            | DecisionState::Defaulted
            | DecisionState::Answered { .. } => {
                format!("draft {draft_no} failed, and a new one has to be ordered")
            }
        };
        let turn = if decision.whose() == Whose::User {
            // An answer names a draft, and a raised decision has none.
            match awaited {
                Awaited::Draft(draft_no) if decision.state == DecisionState::Raised => {
                    format!("the user's, once draft {draft_no} is written")
                }
                Awaited::NewDraft { failed: draft_no }
                    if decision.state == DecisionState::Raised =>
                {
                    format!("the user's, {}", failed(draft_no))
                }
                Awaited::Draft(_)
                | Awaited::NewDraft { .. }
                | Awaited::Verdict(_)
                | Awaited::Answer => "the user's".to_owned(),
            }
        } else {
            match awaited {
                Awaited::Draft(draft_no) => format!("draft {draft_no} is not written yet"),
                Awaited::NewDraft { failed: draft_no } => failed(draft_no),
                Awaited::Verdict(draft_no) => format!("draft {draft_no} is not judged yet"),
                Awaited::Answer => "the driver's".to_owned(),
            }
        };
        match &decision.state {
            DecisionState::Held { until } => format!("{turn}, held until {until} ends"),
            DecisionState::Answered { .. } => "closed with no option".to_owned(),
            DecisionState::Raised | DecisionState::Open | DecisionState::Defaulted => turn,
        }
    }
}
