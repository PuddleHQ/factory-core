//! What a row waits for when it needs a decision (flow 4 §2), and whose turn it
//! is. [`Decision::in_force`] says whether a need is met, and nothing else does.

use crate::decision::{Decision, DecisionState, RatingJob, Ruling, Whose};
use crate::ids::DecisionId;
use crate::knobs;
use crate::model::RulingRef;
use crate::state::{State, Task};
use std::collections::BTreeSet;

impl State {
    /// The decisions that the row waits for. One that closed as a duplicate has
    /// the name of the one that replaced it. An id that no decision has is
    /// never in force.
    pub(crate) fn unmet_needs(&self, row: &Task) -> BTreeSet<DecisionId> {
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
            decision.map_or_else(|| "no decision has this id".to_owned(), turn)
        };
        let ids = ids.into_iter();
        let each: Vec<String> = ids.map(|id| format!("{id} ({})", turn(id))).collect();
        format!("decision {}", each.join(", "))
    }
}

/// Who or what a decision that is not in force waits for.
fn turn(decision: &Decision) -> String {
    let whose = match decision.whose() {
        Whose::User => "the user's".to_owned(),
        Whose::Driver => "the driver's".to_owned(),
        Whose::Unrated(RatingJob::Drafter { draft_no }) => {
            format!("draft {draft_no} is not written yet")
        }
        Whose::Unrated(RatingJob::Judge { draft_no }) => {
            format!("draft {draft_no} is not judged yet")
        }
    };
    match &decision.state {
        // An answer names a draft, and there is none.
        DecisionState::Raised if decision.whose() == Whose::User => {
            format!("{whose}, once draft {} is written", decision.drafts_ordered)
        }
        DecisionState::Held { until } => format!("{whose}, held until {until} ends"),
        DecisionState::Answered { .. } => "closed with no option".to_owned(),
        DecisionState::Raised | DecisionState::Open | DecisionState::Defaulted => whose,
    }
}
