//! The rows of a ruling that another option replaced (flow 2 §7.1). One that runs goes on
//! to its end, and none of them ever starts again, not even by `core task unstick`: the
//! option that applies now has the work.

use super::investigator::in_quotes;
use super::{Batch, cancelled_jobs, landing, redesign};
use crate::decision::{Decision, Ruling, listed, quoted};
use crate::event::EventBody;
use crate::ids::{PrRef, TaskId};
use crate::model::{
    Alert, AlertKind, CloseReason, DropReason, RulingRef, Subject, TaskSource, TaskState,
    TransitionCause,
};
use crate::state::{LandingRecord, State, Task};

impl State {
    /// Each replaced ruling that the row was made for or ran with, with its decision. A
    /// fix row has none, because it follows its pull request.
    pub(crate) fn replaced_rulings<'s>(
        &'s self,
        row: &'s Task,
    ) -> impl Iterator<Item = (&'s Decision, &'s Ruling)> {
        let named = row.rulings.iter().chain(&row.ran_with);
        let named = named.filter(|_| row.fix_of.is_none());
        named.filter_map(|named| self.replaced_ruling(named))
    }

    fn replaced_ruling(&self, named: &RulingRef) -> Option<(&Decision, &Ruling)> {
        let decision = self.decisions.get(&named.decision_id)?;
        Some((decision, decision.replaced(named.ruling_no)?))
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
    /// for a row of no replaced ruling.
    pub(crate) fn starts_no_new_run(&self, row: &Task) -> Option<String> {
        let (task_id, option) = (row.task_id, self.replaced_in_words(row.task_id)?);
        let linked = row.prs.iter().filter_map(|pr| self.landing(pr));
        let open = linked.filter(|record| record.is_open());
        let open: Vec<&PrRef> = open.map(|record| &record.pr).collect();
        let has_none_to_close = self.has_no_pr_to_close(row);
        let way_out = if !open.is_empty() && !has_none_to_close {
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
        Some(format!(
            "{task_id} worked for {option}, so no new run of it starts. {way_out}"
        ))
    }
}

fn in_words((decision, old): (&Decision, &Ruling)) -> String {
    let (id, option) = (&decision.asked.decision_id, quoted(&old.option_id));
    format!("option {option} of {id}, which another option replaced")
}

/// Drops the first row of a replaced ruling that waits for a launch or would come to wait
/// for one: also a run that died, or whose pull request was closed.
pub(crate) fn drops(state: &State) -> Batch {
    let mut unstarted = state.tasks.values().filter(|row| row.state.is_unstarted());
    let dropped = unstarted.find_map(|row| dropped(state, row));
    dropped.unwrap_or_default()
}

/// The end of a row of a replaced ruling in any state, and the close of its open pull
/// requests, also of one that somebody opened again after a close. `None` for any other row.
pub(super) fn dropped(state: &State, row: &Task) -> Option<Batch> {
    let (decision, _) = state.replaced_rulings(row).next()?;
    let decision_id = decision.asked.decision_id.clone();
    let reason = DropReason::RulingReplaced { decision_id };
    let to = TaskState::Dropped { reason };
    let ended = landing::transition(row, to, TransitionCause::RulingReplaced);
    let batch = std::iter::once(ended)
        .chain(cancelled_jobs(state, row))
        .chain(landing::closes(state, row, CloseReason::Dropped))
        .chain(told(state, row));
    Some(batch.collect())
}

/// The alert on a pull request that the core closes with a row of a replaced ruling although
/// a person can want it.
pub(super) fn closes(state: &State, row: &Task, record: &LandingRecord) -> Option<EventBody> {
    let option = state.replaced_in_words(row.task_id)?;
    let why = redesign::why_wanted(state, row, record)?;
    let (task_id, branch) = (row.task_id, row.branch());
    Some(EventBody::AlertRaised(Alert {
        kind: AlertKind::PrClosed,
        subject: Subject::Pr {
            pr: record.pr.clone(),
        },
        detail: format!(
            "{why}. The core closes the pull request, because {task_id} worked for {option}. The \
             branch {branch} stays. Once the pull request is closed, you can open it again on \
             GitHub, and the core leaves it open"
        ),
    }))
}

/// The alert on a follow-up of work for the option. The core reads no text, so it cannot
/// tell whether the row is about the option at all. A follow-up of other work that only ran
/// with the option is no such row. No command prints the text of a dropped row, so the alert
/// has its title.
fn told(state: &State, row: &Task) -> Option<EventBody> {
    let TaskSource::FollowUp { parent } = &row.source else {
        return None;
    };
    let mut made_for = row.rulings.iter();
    let option = in_words(made_for.find_map(|named| state.replaced_ruling(named))?);
    let (task_id, title) = (row.task_id, in_quotes(&row.title));
    Some(EventBody::AlertRaised(Alert {
        kind: AlertKind::FollowUpsDropped,
        subject: Subject::Task { task_id },
        detail: format!(
            "{parent} asked for {task_id}, {title}, while it worked on {option}. So the core \
             dropped {task_id}, and it cannot tell whether {task_id} is about something else. If \
             it still matters, add it again with `core task add`"
        ),
    }))
}
