//! The fold of the decision events (flow 2 §10). An event that does not fit
//! the state changes nothing: a second close, an option that no draft has, an
//! id that no decision has.

use crate::decision::{
    ClosedAs, Dates, Decision, DecisionSource, DecisionState, DecisionSubject, Draft, Flag,
    HeldFor, Hold, HoldCause, Mark, MarkedBy, NoOption, Person, Rating, Ruling, RulingSource,
};
use crate::ids::{DecisionId, JobId};
use crate::model::{DropReason, RulingRef, TaskSource, TaskState};
use crate::payload::{
    DecisionAnswered, DecisionCarried, DecisionClosed, DecisionDefaulted, DecisionHeld,
    DecisionMarked, DecisionPosted, DecisionRaised, DecisionRedraft, DecisionReleased,
    DecisionWithdrawn, Judged, JudgmentFlagged, JudgmentRecorded, TaskCreated,
};
use crate::state::{State, Task};
use std::collections::btree_map::Entry;

impl State {
    /// The decision, unless it is closed: nothing reopens one (§2).
    fn unclosed(&mut self, id: &DecisionId) -> Option<&mut Decision> {
        self.decisions.get_mut(id).filter(|d| !d.is_closed())
    }

    /// The task that a redesign is about needs the decision from here on (flow 2 §6).
    pub(super) fn decision_raised(&mut self, seq: u64, e: &DecisionRaised) {
        let now = self.now;
        let Entry::Vacant(place) = self.decisions.entry(e.decision_id.clone()) else {
            return;
        };
        place.insert(Decision {
            asked: e.clone(),
            raised_seq: seq,
            state: DecisionState::Raised,
            drafts_ordered: 1,
            ordered_by: [].into(),
            drafts: [].into(),
            fundamental: None,
            irreversible: None,
            ruling: None,
            replaced: vec![],
            holds: vec![],
            dates: Dates {
                raised: now,
                ordered: [].into(),
                fundamental: None,
                irreversible: None,
                defaulted: None,
                closed: None,
            },
        });
        if let (DecisionSource::Redesign, Some(DecisionSubject::Task { task_id })) =
            (e.source, &e.subject)
            && let Some(row) = self.tasks.get_mut(task_id)
        {
            row.needs.push(e.decision_id.clone());
        }
    }

    pub(super) fn decision_redraft(&mut self, e: &DecisionRedraft) {
        let now = self.now;
        if let Some(decision) = self.unclosed(&e.decision_id)
            && matches!(decision.state, DecisionState::Raised | DecisionState::Open)
        {
            decision.order_a_draft(Some(e.by), now);
        }
    }

    /// A person asked for a hold. The rules begin it, with the task that it waits
    /// for.
    pub(super) fn hold_asked(&mut self, id: &DecisionId, why: HeldFor) {
        let at = self.now;
        if let Some(decision) = self.unclosed(id)
            && decision.state == DecisionState::Open
        {
            decision.holds.push(Hold {
                why,
                at,
                on: vec![],
                released: None,
            });
        }
    }

    pub(super) fn decision_held(&mut self, e: &DecisionHeld) {
        let now = self.now;
        let Some(decision) = self.unclosed(&e.decision_id) else {
            return;
        };
        let is_held = matches!(decision.state, DecisionState::Held { .. });
        let fits = match e.cause {
            HoldCause::Posted => decision.state == DecisionState::Open,
            HoldCause::Steered | HoldCause::Deferred => decision.hold_to_begin().is_some(),
            HoldCause::TriggerMoved => is_held,
        };
        if !fits {
            return;
        }
        if e.cause == HoldCause::Posted {
            decision.holds.push(Hold {
                why: HeldFor::Question,
                at: now,
                on: vec![],
                released: None,
            });
        }
        decision.state = DecisionState::Held { until: e.until };
        if let Some(hold) = decision.holds.last_mut() {
            hold.on.push((e.until, now));
        }
    }

    pub(super) fn decision_released(&mut self, e: &DecisionReleased) {
        let now = self.now;
        let held = DecisionState::Held { until: e.trigger };
        if let Some(decision) = self.unclosed(&e.decision_id)
            && decision.state == held
        {
            decision.release(e.outcome, now);
        }
    }

    pub(super) fn decision_posted(&mut self, e: &DecisionPosted) {
        let now = self.now;
        let Some(decision) = self.unclosed(&e.decision_id) else {
            return;
        };
        if !(1..=decision.drafts_ordered).contains(&e.draft_no) {
            return;
        }
        decision.drafts.entry(e.draft_no).or_insert_with(|| Draft {
            job_id: e.job_id,
            posted_at: now,
            entry: e.entry.clone(),
            verdict: None,
            judged_at: None,
        });
        if decision.state == DecisionState::Raised {
            decision.state = DecisionState::Open;
        }
        decision.mark_as_drafted(now);
    }

    pub(super) fn decision_defaulted(&mut self, e: &DecisionDefaulted) {
        let now = self.now;
        if let Some(decision) = self.unclosed(&e.decision_id)
            && decision.takes_default(e.draft_no, &e.option_id)
        {
            let judgment_id = e.judgment_id;
            let source = RulingSource::Default { judgment_id };
            decision.rule(e.draft_no, &e.option_id, source);
            decision.state = DecisionState::Defaulted;
            decision.dates.defaulted = Some(now);
        }
    }

    pub(super) fn decision_answered(&mut self, e: &DecisionAnswered) {
        let now = self.now;
        if let Some(decision) = self.unclosed(&e.decision_id)
            && decision.offers(e.draft_no, &e.option_id)
        {
            let source = RulingSource::Answer {
                by: e.by,
                note: e.note.clone(),
            };
            decision.rule(e.draft_no, &e.option_id, source);
            decision.close(None, now);
        }
    }

    /// An answer closes the decision before it is carried out, so a closed one
    /// takes this event.
    pub(super) fn decision_carried(&mut self, e: &DecisionCarried) {
        let Some(decision) = self.decisions.get_mut(&e.decision_id) else {
            return;
        };
        let is_it = |it: &&mut Ruling| (it.ruling_no, &it.option_id) == (e.ruling_no, &e.option_id);
        let Some(ruling) = decision.ruling.as_mut().filter(is_it) else {
            return;
        };
        ruling.carried_by = Some(e.carried_by.clone());
        if let Some(old) = decision.replaced.last_mut() {
            old.undone_by.clone_from(&e.revert_tasks);
        }
        for copy in &e.copies {
            if let Some(row) = self.tasks.get_mut(&copy.task_id) {
                row.copy_of = Some(copy.copy_of);
                row.state = copy.state.clone();
            }
        }
    }

    /// A row that goes on with the work of one that undoes an option undoes it too: after a
    /// question, for a redesign, or as a copy, which has the source of its original. Nothing
    /// goes on from a row that ended with its option: that replacement has provided for its
    /// work, and a person can still answer an older question about it.
    pub(super) fn hands_the_undo_on(&mut self, e: &TaskCreated) {
        let before = match &e.source {
            TaskSource::NeedsDecision { parent } => Some(*parent),
            TaskSource::Decision { decision_id, .. } => {
                let decision = self.decisions.get(decision_id);
                decision.and_then(Decision::redesign_of)
            }
            TaskSource::Cli
            | TaskSource::FollowUp { .. }
            | TaskSource::Fix
            | TaskSource::Steer { .. }
            | TaskSource::Revert { .. }
            | TaskSource::Surgery { .. } => None,
        };
        let ended_with_its_option = |row: &Task| {
            matches!(
                row.state,
                TaskState::Dropped {
                    reason: DropReason::RulingReplaced { .. }
                }
            )
        };
        let before = before.filter(|it| !self.tasks.get(it).is_some_and(ended_with_its_option));
        let replaced = self.decisions.values_mut().flat_map(|it| &mut it.replaced);
        for old in replaced {
            if before.is_some_and(|before| old.undone_by.contains(&before)) {
                old.undone_by.push(e.task_id);
            }
        }
    }

    /// A launch follows the ruling in force of each decision that its row needs
    /// (F2-J17). An `unstick` can pass a decision that has none.
    pub(super) fn launched_under_rulings(&mut self, job_id: JobId) {
        let Some(row) = self.jobs.get(&job_id).and_then(|job| self.task_of(job)) else {
            return;
        };
        let mut ran_with = row.ran_with.clone();
        for need in &row.needs {
            let decision = self.needed_decision(need);
            let in_force = decision.and_then(|decision| Some((decision, decision.in_force()?)));
            let followed = in_force.map(|(decision, ruling)| RulingRef {
                decision_id: decision.asked.decision_id.clone(),
                ruling_no: ruling.ruling_no,
            });
            ran_with.extend(followed.filter(|ruling| !ran_with.contains(ruling)));
        }
        let row = self.tasks.entry(row.task_id);
        row.and_modify(|row| row.ran_with = ran_with);
    }

    pub(super) fn marked_fundamental(&mut self, e: &DecisionMarked) {
        let now = self.now;
        if let Some(decision) = self.unclosed(&e.decision_id) {
            decision.mark(Some(e.into()), None, now);
        }
    }

    pub(super) fn marked_irreversible(&mut self, e: &DecisionMarked) {
        let now = self.now;
        if let Some(decision) = self.unclosed(&e.decision_id) {
            decision.mark(None, Some(e.into()), now);
        }
    }

    pub(super) fn decision_withdrawn(&mut self, e: &DecisionWithdrawn) {
        let decision = self.decisions.get(&e.decision_id);
        if decision.is_some_and(|decision| decision.ruling.is_none()) {
            let how = NoOption::Withdrawn {
                by: e.by,
                reason: e.reason.clone(),
            };
            self.close(&e.decision_id, how, None);
        }
    }

    pub(super) fn decision_closed(&mut self, e: &DecisionClosed) {
        let by = match &e.closed_as {
            // The needs would wait for a ruling that can never come.
            ClosedAs::Superseded { by } if *by == e.decision_id || !self.can_rule(by) => return,
            ClosedAs::Superseded { by } => Some(by),
            ClosedAs::OriginalDropped | ClosedAs::OriginalDone | ClosedAs::RulingReplaced => None,
        };
        self.close(&e.decision_id, NoOption::Closed(e.closed_as.clone()), by);
    }

    /// Whether the decision has a ruling or can still get one.
    fn can_rule(&self, id: &DecisionId) -> bool {
        let decision = self.decisions.get(id);
        decision.is_some_and(|decision| !decision.is_closed() || decision.ruling.is_some())
    }

    /// Closes a decision with no option. What needed it needs `by` from now on,
    /// or nothing (F2-J10).
    fn close(&mut self, id: &DecisionId, how: NoOption, by: Option<&DecisionId>) {
        let now = self.now;
        let Some(decision) = self.unclosed(id) else {
            return;
        };
        decision.close(Some(how), now);
        decision.ruling = None;
        let marks = (decision.fundamental.clone(), decision.irreversible.clone());
        if let Some(by) = by.and_then(|by| self.decisions.get_mut(by)) {
            by.mark(marks.0, marks.1, now);
        }
        for task in self.tasks.values_mut() {
            let before = task.needs.len();
            task.needs.retain(|need| need != id);
            let moves = task.needs.len() < before;
            let to = by.filter(|by| moves && !task.needs.contains(by));
            task.needs.extend(to.cloned());
        }
    }

    /// What the judging pass of a draft says of the decision. Its rating
    /// counts also when a newer draft was posted (§5).
    pub(super) fn draft_judged(&mut self, e: &JudgmentRecorded) {
        let Judged::DecisionDefault {
            subject,
            rated,
            irreversible_options,
            reason,
            ..
        } = &e.judged
        else {
            return;
        };
        let now = self.now;
        let Some(decision) = self.unclosed(&subject.decision_id) else {
            return;
        };
        let Some(draft) = decision.drafts.get_mut(&subject.draft_no) else {
            return;
        };
        draft.verdict.get_or_insert(e.judgment_id);
        draft.judged_at.get_or_insert(now);
        let mark = Some(Mark {
            by: MarkedBy::Judge {
                draft_no: subject.draft_no,
                judgment_id: e.judgment_id,
            },
            reason: reason.to_string(),
        });
        let is_fundamental = *rated == Some(Rating::Fundamental);
        let is_irreversible =
            *rated == Some(Rating::Irreversible) || !irreversible_options.is_empty();
        decision.mark(
            mark.clone().filter(|_| is_fundamental),
            mark.filter(|_| is_irreversible),
            now,
        );
    }

    pub(super) fn judgment_flagged(&mut self, e: &JudgmentFlagged) {
        if self.judgments.contains_key(&e.judgment_id) {
            self.judgment_flags
                .entry(e.judgment_id)
                .or_insert_with(|| Flag {
                    by: e.by,
                    reason: e.reason.clone(),
                });
        }
    }
}

impl From<&DecisionMarked> for Mark {
    fn from(e: &DecisionMarked) -> Self {
        Self {
            by: match e.by {
                Person::User => MarkedBy::User,
                Person::Driver => MarkedBy::Driver,
            },
            reason: e.reason.to_string(),
        }
    }
}
