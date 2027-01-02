//! What a page says of the tasks that a decision waited for (flow 2 §2): the one that it
//! waits for now, what came of each, and what a person can read of it.

use super::page::{Page, TEXT_MAX};
use crate::decision::{Decision, DecisionState, HeldFor, Hold, ReleaseOutcome, listed};
use crate::edges::EdgeState;
use crate::goal::Behind;
use crate::ids::{TaskId, Timestamp};
use crate::model::{TaskSource, TaskState, Until};
use crate::rules::drafts;
use crate::state::State;

impl Page<'_> {
    /// Why the decision is held, and on what.
    pub(super) fn held_on(&mut self, decision: &Decision, until: TaskId) {
        let id = &decision.asked.decision_id;
        if let Some(hold) = decision.holds.last() {
            self.why_held(hold);
        }
        self.say("The task that it waits for:");
        self.task(until);
        let task = self.state.tasks.get(&until);
        match task.map(|task| &task.state) {
            Some(TaskState::Queued { .. }) => self.say(format!(
                "  `core queue` prints why {until} has not started, if something holds it."
            )),
            Some(TaskState::Blocked { .. } | TaskState::Paused { .. }) => self.say(format!(
                "  `core status` prints why {until} does not go on."
            )),
            Some(TaskState::Running | TaskState::Done { .. } | TaskState::Dropped { .. })
            | None => {}
        }
        // Other work can wait for any other task, so nobody is told to drop that.
        let is_for_it = matches!(task.map(|task| &task.source), Some(TaskSource::Steer { decision_id }) if decision_id == id);
        if !is_for_it {
            return;
        }
        let others = self.state.others_that_wait_for(until, id);
        if !others.is_empty() {
            self.say(format!(
                "  Other work waits for {until} too: {}.",
                listed(others.iter())
            ));
        } else if self.state.can_drop(until).is_ok() {
            self.say(format!(
                "  To go on without it, run `core task drop {until} --reason <why>`. {id} is then \
                 open again, with no new draft."
            ));
        }
    }

    fn why_held(&mut self, hold: &Hold) {
        let at = self.time(hold.at);
        match &hold.why {
            HeldFor::Question => {
                self.say("The run that asked said that a task has to end first.");
            }
            HeldFor::Defer { by, .. } => {
                self.say(format!("The {} put it off, at {at}.", by.name()));
            }
            HeldFor::Steer { by, proposal } => {
                self.say(format!(
                    "The {} proposed something else, at {at}:",
                    by.name()
                ));
                self.quote(proposal);
            }
        }
    }

    /// What came of the last wait, before the options that it could have changed. Nothing
    /// once something newer happened.
    pub(super) fn last_hold(&mut self, decision: &Decision, in_full: bool) {
        let id = &decision.asked.decision_id;
        let Some(hold) = decision.holds.last() else {
            return;
        };
        let (Some(released), Some(task_id)) = (&hold.released, hold.trigger()) else {
            return;
        };
        let is_steer = matches!(hold.why, HeldFor::Steer { .. });
        let mut drafts = decision.drafts.values();
        let is_as_it_was_left = decision.state == DecisionState::Open
            && decision.awaited_draft().is_none()
            && drafts.all(|draft| draft.posted_at <= released.at);
        let came_of_it = match (released.outcome, released.draft_no) {
            (ReleaseOutcome::Done, Some(draft_no)) => {
                let newest = decision.newest_draft().map(|(no, _)| no);
                let made = if newest == Some(draft_no) {
                    "is made from that"
                } else if decision.awaited_draft() != Some(draft_no) {
                    return;
                } else if drafts::has_failed(self.state, id) {
                    "was to be made from that, and its drafter failed"
                } else {
                    "is to be made from that, and is not written yet"
                };
                let first = if is_steer {
                    format!("{task_id} looked into a proposal first")
                } else {
                    format!("{id} waited for {task_id} first, and that is done")
                };
                let what_it_left = if in_full {
                    "What it left stands further down".to_owned()
                } else {
                    format!("`core decision show {id}` prints what it left")
                };
                format!("{first}. Draft {draft_no} {made}. {what_it_left}.")
            }
            _ if !is_as_it_was_left => return,
            (ReleaseOutcome::Cycle, _) => {
                // The hold ended at the task that has the work now.
                let last = self.state.last_successor(task_id).unwrap_or(task_id);
                let behind = self.state.behind(last, id);
                let who = if last == task_id {
                    format!("{task_id} came to wait")
                } else if behind.is_some() {
                    format!("{last}, which goes on with its work, waits")
                } else {
                    "its work came to wait".to_owned()
                };
                let why = match behind {
                    Some(Behind::Milestone(never)) => format!(
                        ": it waits for {}. {}",
                        never.milestone.milestone_id,
                        never.in_words(id)
                    ),
                    Some(Behind::Itself) | None => String::new(),
                };
                format!(
                    "{id} waited for {task_id} first, and {who} for {id} itself{why}. So {id} is \
                     open again, with no new draft."
                )
            }
            (ReleaseOutcome::RulingReplaced, _) => format!(
                "{id} waited for {task_id} first. {task_id} {}, and no single task has its work \
                 now. So {id} is open again, with no new draft.",
                self.state.gone_with_an_option(task_id)
            ),
            (ReleaseOutcome::Done | ReleaseOutcome::Dropped, _) => {
                let nobody = if is_steer {
                    " Nobody looked into the proposal."
                } else {
                    ""
                };
                format!(
                    "{id} waited for {task_id} first, which ended without its work. So {id} is open \
                     again, with no new draft.{nobody}"
                )
            }
        };
        self.blank();
        self.say(came_of_it);
    }

    /// Each proposal, and what each task left that the decision waited for, the newest
    /// first. A task can also be done after the answer, and then no draft came of it.
    pub(super) fn looked_into(&mut self, decision: &Decision) {
        let id = &decision.asked.decision_id;
        let ended = decision
            .holds
            .iter()
            .rev()
            .filter_map(|hold| Some((hold, hold.trigger()?)))
            .filter(|(hold, task_id)| {
                hold.released.is_some()
                    || self.state.edge_state(*task_id, Until::Done) == EdgeState::Met
            });
        let count = ended.clone().count();
        for (hold, task_id) in ended.take(self.named_at_most()) {
            self.blank();
            self.why_held(hold);
            let brief = self.state.tasks.get(&task_id).map(|task| &task.brief);
            let has_no_draft = hold.released.is_none();
            let brief = brief.filter(|_| hold.done().is_some() || has_no_draft);
            let findings = brief.and_then(|brief| brief.findings.as_ref());
            let finished = brief.and_then(|brief| brief.finished.as_ref());
            if let Some(findings) = findings {
                self.say(format!("What {task_id} found:"));
                self.quote_up_to(findings.len(), findings, "");
            } else if let Some(finished) = finished {
                self.say(format!("What {task_id} says of its work:"));
                let rest = if has_no_draft {
                    ""
                } else {
                    "The drafter got all of it"
                };
                self.quote_up_to(TEXT_MAX, finished, rest);
            } else {
                self.say(format!("{task_id} left nothing for {id}."));
            }
        }
        self.and_more(count);
    }
}

/// The drafts that the end of a hold ordered.
pub(super) fn drafts_after_holds(decision: &Decision) -> impl Iterator<Item = u32> + '_ {
    let done = decision.holds.iter().filter_map(Hold::done);
    done.map(|(_, draft_no)| draft_no)
}

/// What happened with each hold, and when.
pub(super) fn holds_in_words(state: &State, decision: &Decision) -> Vec<(Timestamp, String)> {
    let mut happened = Vec::new();
    for hold in &decision.holds {
        happened.extend(hold.on.first().map(|(first, _)| {
            let why = match &hold.why {
                HeldFor::Question => {
                    format!("it was held until {first} ends, as the run that asked said")
                }
                HeldFor::Steer { by, .. } => {
                    format!(
                        "the {} proposed something else, and {first} looks into it",
                        by.name()
                    )
                }
                HeldFor::Defer { by, .. } => {
                    format!("the {} put it off until {first} ends", by.name())
                }
            };
            (hold.at, why)
        }));
        happened.extend(hold.on.iter().skip(1).map(|(next, at)| {
            (
                *at,
                format!("{next} went on with that work, and it was held until {next} ends"),
            )
        }));
        let Some((released, task_id)) = hold.released.as_ref().zip(hold.trigger()) else {
            continue;
        };
        let how = match (released.outcome, released.draft_no) {
            (ReleaseOutcome::Cycle, _) => {
                format!("{task_id} came to wait for this decision itself, so the wait ended")
            }
            (ReleaseOutcome::RulingReplaced, _) => format!(
                "{task_id} {}, and no single task has its work, so the wait ended",
                state.gone_with_an_option(task_id)
            ),
            (ReleaseOutcome::Done, Some(draft_no)) => {
                format!("{task_id} was done, and draft {draft_no} was ordered")
            }
            (ReleaseOutcome::Done | ReleaseOutcome::Dropped, _) => {
                format!("{task_id} ended without its work, so the wait ended")
            }
        };
        happened.push((released.at, how));
    }
    happened
}
