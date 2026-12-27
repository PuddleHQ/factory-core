//! The rows of a ruling that another option replaced (flow 2 §7.1), and those of a withdrawn
//! goal (flow 11 §6.1). One that runs goes on to its end, and none of them ever starts again,
//! not even by `core task unstick`: the option that applies now has the work, or nobody wants
//! it.

use super::investigator::in_quotes;
use super::{ADD_A_TASK, Batch, cancelled_jobs, duplicates, landing, redesign};
use crate::decision::{Replaced, listed, quoted};
use crate::event::EventBody;
use crate::goal::GoalState;
use crate::ids::{GoalId, PrRef, TaskId};
use crate::model::{
    Alert, AlertKind, BlockedReason, CloseReason, DropReason, RulingRef, Subject, TaskSource,
    TaskState, TransitionCause,
};
use crate::state::{LandingRecord, State, Task};

/// Why no run of a row ever starts again.
pub(crate) enum Unwanted<'s> {
    /// Another option replaced the one that the row was made for or ran with.
    Option(&'s Replaced),
    Goal(GoalId),
}

impl Unwanted<'_> {
    fn in_words(&self, task_id: TaskId) -> String {
        match self {
            Self::Option(old) => format!("{task_id} worked for {}", in_words(old)),
            Self::Goal(goal_id) => format!("{task_id} is of {goal_id}, which was withdrawn"),
        }
    }

    fn drop_reason(&self) -> (DropReason, TransitionCause) {
        match self {
            Self::Option(old) => {
                let decision_id = old.decision_id.clone();
                let reason = DropReason::RulingReplaced { decision_id };
                (reason, TransitionCause::RulingReplaced)
            }
            Self::Goal(goal_id) => {
                let reason = DropReason::GoalWithdrawn { goal_id: *goal_id };
                (reason, TransitionCause::GoalWithdrawn)
            }
        }
    }
}

impl State {
    /// `None` for a row that can start. A fix row can always, because it follows its pull
    /// request, which can still merge.
    pub(crate) fn unwanted<'s>(&'s self, row: &'s Task) -> Option<Unwanted<'s>> {
        if let Some(old) = self.replaced_rulings(row).next() {
            return Some(Unwanted::Option(old));
        }
        self.withdrawn_goal(row).map(Unwanted::Goal)
    }

    /// Who asked for the row and does not any more. `None` also for one that only ran with a
    /// replaced option: somebody still wants its work, so it has a copy.
    pub(super) fn nobody_asks_for<'s>(&'s self, row: &'s Task) -> Option<Unwanted<'s>> {
        let mut made_for = row.rulings.iter().filter(|_| row.fix_of.is_none());
        let old = made_for.find_map(|named| self.replaced_ruling(named));
        let goal = || self.withdrawn_goal(row).map(Unwanted::Goal);
        old.map(Unwanted::Option).or_else(goal)
    }

    /// The goal of the row, when it was withdrawn. A fix row has none here, because it follows
    /// its pull request.
    fn withdrawn_goal(&self, row: &Task) -> Option<GoalId> {
        let goal = self.goals.get(&row.goal?)?;
        let is_withdrawn = goal.state == GoalState::Withdrawn && row.fix_of.is_none();
        is_withdrawn.then_some(goal.goal_id)
    }

    /// Each replaced ruling that the row was made for or ran with. A fix row has none,
    /// because it follows its pull request.
    pub(crate) fn replaced_rulings<'s>(
        &'s self,
        row: &'s Task,
    ) -> impl Iterator<Item = &'s Replaced> {
        let named = row.rulings.iter().chain(&row.ran_with);
        let named = named.filter(|_| row.fix_of.is_none());
        named.filter_map(|named| self.replaced_ruling(named))
    }

    pub(super) fn replaced_ruling(&self, named: &RulingRef) -> Option<&Replaced> {
        let decision = self.decisions.get(&named.decision_id)?;
        decision.replaced(named.ruling_no)
    }

    pub(crate) fn is_of_a_replaced_ruling(&self, row: &Task) -> bool {
        self.replaced_rulings(row).next().is_some()
    }

    /// The option that the task was for, when another one replaced it.
    pub(crate) fn replaced_in_words(&self, task_id: TaskId) -> Option<String> {
        let old = self.replaced_rulings(self.tasks.get(&task_id)?).next()?;
        Some(in_words(old))
    }

    /// Of a task whose work ended at an option that another one replaced: whether it worked
    /// for that option, or only left its work to one that did.
    pub(crate) fn gone_with_an_option(&self, task_id: TaskId) -> &'static str {
        if self.replaced_in_words(task_id).is_some() {
            "worked for an option that another one replaced"
        } else {
            "left its work to a task of an option that another one replaced"
        }
    }

    /// Why no command starts another run of a running row, and how a person ends it. `None`
    /// for a row that can start.
    pub(crate) fn starts_no_new_run(&self, row: &Task) -> Option<String> {
        let task_id = row.task_id;
        let why = self.unwanted(row)?.in_words(task_id);
        let linked = row.prs.iter().filter_map(|pr| self.landing(pr));
        let open = linked.filter(|record| record.is_open());
        let open: Vec<&PrRef> = open.map(|record| &record.pr).collect();
        let has_none_to_close = self.has_no_pr_to_close(row);
        let way_out = if let Some(writer) = self.writer_of(row) {
            format!(
                "{}: wait for the end of its run",
                writer.is_at_work_on(task_id)
            )
        } else if !open.is_empty() && !has_none_to_close {
            let open = listed(open.into_iter());
            format!("Close {open} on GitHub, and the core then drops {task_id}")
        } else if self.is_to_open(row) && !has_none_to_close {
            format!(
                "The core still opens its pull request. Wait until `core status` shows that one, \
                 and close it on GitHub: the core then drops {task_id}. If the core gives it up, \
                 `core task drop {task_id} --reason <text>` ends {task_id}"
            )
        } else {
            format!("`core task drop {task_id} --reason <text>` ends it")
        };
        Some(format!("{why}, so no new run of it starts. {way_out}"))
    }
}

pub(super) fn in_words(old: &Replaced) -> String {
    let (id, option) = (&old.decision_id, quoted(&old.ruling.option_id));
    format!("option {option} of {id}, which another option replaced")
}

/// Drops the first of these rows that waits for a launch or would come to wait for one: also
/// a run that died, or whose pull request was closed. A duplicate of a withdrawn goal ends as
/// one all the same ([`landing::duplicates`]), and what waits for it follows the original.
pub(crate) fn drops(state: &State) -> Batch {
    let ends_as_a_duplicate = |row: &&Task| {
        let is_one = matches!(
            &row.state,
            TaskState::Blocked {
                reason: BlockedReason::Duplicate { .. }
            }
        );
        is_one && !state.is_of_a_replaced_ruling(row)
    };
    let unstarted = state.tasks.values().filter(|row| row.state.is_unstarted());
    let mut unstarted = unstarted.filter(|row| !ends_as_a_duplicate(row));
    let dropped = unstarted.find_map(|row| dropped(state, row));
    dropped.unwrap_or_default()
}

/// The end of such a row in any state, and the close of its open pull requests, also of one
/// that somebody opened again after a close. `None` for any other row.
pub(super) fn dropped(state: &State, row: &Task) -> Option<Batch> {
    let (reason, cause) = state.unwanted(row)?.drop_reason();
    let ended = landing::transition(row, TaskState::Dropped { reason }, cause);
    let batch = std::iter::once(ended)
        .chain(cancelled_jobs(state, row))
        .chain(landing::closes(state, row, CloseReason::Dropped))
        .chain(told(state, row))
        .chain(duplicates::told_of_the_drop(state, row));
    Some(batch.collect())
}

/// The alert on a pull request that the core closes with such a row although a person can want
/// it.
pub(super) fn closes(state: &State, row: &Task, record: &LandingRecord) -> Option<EventBody> {
    let because = state.unwanted(row)?.in_words(row.task_id);
    let why = redesign::why_wanted(state, row, record)?;
    let branch = row.branch();
    Some(EventBody::AlertRaised(Alert {
        kind: AlertKind::PrClosed,
        subject: Subject::Pr {
            pr: record.pr.clone(),
        },
        detail: format!(
            "{why}. The core closes the pull request, because {because}. The branch \
             {branch} stays. Once the pull request is closed, you can open it again on GitHub, and \
             the core leaves it open"
        ),
    }))
}

/// The alert on a follow-up of work for the option or for the withdrawn goal. The core reads no
/// text, so it cannot tell whether the row is about either at all. A follow-up of other work
/// that only ran with the option is no such row. No command prints the text of a dropped row, so
/// the alert has its title.
fn told(state: &State, row: &Task) -> Option<EventBody> {
    let TaskSource::FollowUp { parent } = &row.source else {
        return None;
    };
    let work = match state.nobody_asks_for(row)? {
        Unwanted::Option(old) => in_words(old),
        Unwanted::Goal(goal_id) => format!("{goal_id}, which was withdrawn"),
    };
    let (task_id, title) = (row.task_id, in_quotes(&row.title));
    Some(EventBody::AlertRaised(Alert {
        kind: AlertKind::FollowUpsDropped,
        subject: Subject::Task { task_id },
        detail: format!(
            "{parent} asked for {task_id}, {title}, while it worked on {work}. So the core \
             dropped {task_id}, and it cannot tell whether {task_id} is about something else. If \
             it still matters, add it again: {ADD_A_TASK}"
        ),
    }))
}
