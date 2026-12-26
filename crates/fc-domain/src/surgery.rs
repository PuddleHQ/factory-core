//! The record of a surgery on the running factory (flow 8 §7.1, F8-J9).

use crate::decision::listed;
use crate::ids::{AttemptRef, RepoName, SurgeryId, TaskId, Timestamp};
use crate::model::{EvidenceFrom, SurgeryOutcome, TaskSource};
use crate::payload::{SurgeryClosed, SurgeryOpened, TaskEvidenceAdded};
use crate::state::{Attempt, Refused, State, Task};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Surgery {
    pub surgery_id: SurgeryId,
    pub opened_at: Timestamp,
    pub reason: String,
    pub tried: String,
    /// The task that has the fault, from this surgery or an earlier one.
    pub bug_task: TaskId,
    /// Where the bug goes.
    pub repo: RepoName,
    /// Whether a person named `bug_task`, so that this surgery creates none.
    pub is_same_fault: bool,
    /// The last attempt of `bug_task` when a person added this surgery to it. A run
    /// from before that does not know of it.
    pub added_after: Option<AttemptRef>,
    /// Whether that bug ended before a run knew of it, so that `bug_task` is new.
    pub is_filed_again: bool,
    /// `None` while it is open.
    pub closed: Option<Closed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closed {
    pub at: Timestamp,
    pub outcome: SurgeryOutcome,
    pub detail: String,
}

impl State {
    #[must_use]
    pub fn next_surgery_id(&self) -> SurgeryId {
        let highest = self.surgeries.keys().next_back();
        SurgeryId(highest.map_or(1, |id| id.0 + 1))
    }

    /// The surgeries that showed the fault of `task`, or of the row whose text it
    /// took over, oldest first.
    pub fn surgeries_for(&self, task: &Task) -> impl Iterator<Item = &Surgery> {
        let rows = self.one_task(task);
        self.surgeries
            .values()
            .filter(move |surgery| rows.contains(&surgery.bug_task))
    }

    pub(crate) fn surgery_opened(&mut self, e: &SurgeryOpened) {
        // No other rule of this pass may take the number.
        self.next_task_no = self.next_task_no.max(e.bug_task.0 + 1);
        let surgery = Surgery {
            surgery_id: e.surgery_id,
            opened_at: self.now,
            reason: e.reason.clone(),
            tried: e.tried.clone(),
            bug_task: e.bug_task,
            repo: e.repo.clone(),
            is_same_fault: e.same_as.is_some(),
            added_after: None,
            is_filed_again: false,
            closed: None,
        };
        self.surgeries.insert(e.surgery_id, surgery);
    }

    /// `surgery` has a bug of its own, the first time or because the one that a
    /// person named ended (F8-J22).
    pub(crate) fn surgery_filed(&mut self, id: SurgeryId, bug_task: TaskId) {
        if let Some(surgery) = self.surgeries.get_mut(&id) {
            surgery.bug_task = bug_task;
            surgery.is_same_fault = false;
        }
    }

    pub(crate) fn evidence_added(&mut self, e: &TaskEvidenceAdded) {
        let last = self.tasks.get(&e.task_id).and_then(|bug| {
            let runs = self.attempts_of(bug);
            runs.map(|(at, _)| at).max()
        });
        let EvidenceFrom::Surgery { surgery_id } = e.from;
        if let Some(surgery) = self.surgeries.get_mut(&surgery_id) {
            surgery.is_filed_again = surgery.bug_task != e.task_id;
            surgery.bug_task = e.task_id;
            surgery.added_after = last;
        }
        if let Some(bug) = self.tasks.get_mut(&e.task_id) {
            bug.evidence.push(e.from);
        }
    }

    fn attempts_of(&self, task: &Task) -> impl Iterator<Item = (AttemptRef, &Attempt)> {
        let jobs = task.jobs.iter().filter_map(|id| self.jobs.get(id));
        jobs.flat_map(|job| {
            job.attempts.iter().map(|attempt| {
                let at = AttemptRef {
                    job_id: job.job_id,
                    attempt: attempt.no,
                };
                (at, attempt)
            })
        })
    }

    pub(crate) fn surgery_closed(&mut self, e: &SurgeryClosed) {
        let at = self.now;
        if let Some(surgery) = self.surgeries.get_mut(&e.surgery_id) {
            surgery.closed = Some(Closed {
                at,
                outcome: e.outcome,
                detail: e.detail.clone(),
            });
        }
    }

    pub(crate) fn can_open_surgery(&self, e: &SurgeryOpened) -> Result<(), Refused> {
        if !self.repos.contains_key(&e.repo) {
            return Err(Refused(format!("{} is not an enrolled repo", e.repo)));
        }
        let Some(bug) = e.same_as else {
            return Ok(());
        };
        let is_filed = |row: &TaskId| {
            let source = self.tasks.get(row).map(|row| &row.source);
            matches!(source, Some(TaskSource::Surgery { .. }))
        };
        let why = match self.tasks.get(&bug) {
            None => format!("{bug} is not a task"),
            Some(task) if !self.one_task(task).iter().any(is_filed) => {
                format!("{bug} did not come from a surgery")
            }
            Some(task) if task.state.is_terminal() => {
                let mut rows = self.rows_after(bug);
                match rows.find(|row| !row.state.is_terminal()) {
                    Some(next) => format!(
                        "{bug} has ended, and {0} goes on with it: write --same-as {0}",
                        next.task_id
                    ),
                    None => match self.followed_by(bug).split_off(1) {
                        after if after.is_empty() => {
                            format!("{bug} has ended, so nobody would read this")
                        }
                        after => format!(
                            "{bug} has ended, and its work went to {}, which would not read this",
                            listed(after.iter())
                        ),
                    },
                }
            }
            Some(_) => return Ok(()),
        };
        Err(Refused(format!(
            "{why}. Leave out --same-as, and the surgery gets a bug of its own"
        )))
    }

    pub(crate) fn can_close_surgery(&self, id: SurgeryId) -> Result<(), Refused> {
        match self.surgeries.get(&id) {
            None => Err(Refused(format!("{id} is not a surgery"))),
            Some(surgery) if surgery.closed.is_some() => {
                Err(Refused(format!("{id} is closed already")))
            }
            Some(_) => Ok(()),
        }
    }

    /// `bug`, and the rows that took over its text and its surgeries.
    fn rows_after(&self, bug: TaskId) -> impl Iterator<Item = &Task> {
        let rows = self.followed_by(bug).into_iter();
        rows.filter_map(|id| self.tasks.get(&id))
            .filter(move |row| self.one_task(row).contains(&bug))
    }

    /// Whether one of them took over the text of the other, over any number of steps.
    pub(crate) fn is_one_bug(&self, one: TaskId, other: TaskId) -> bool {
        // A row is younger than the one whose text it took over.
        let first = |bug| {
            let rows = self.tasks.get(&bug).map(|row| self.one_task(row));
            rows.and_then(|rows| rows.first().copied())
        };
        first(one) == first(other)
    }

    /// The surgeries that a person added to a bug that ended before a run could
    /// read of them. Nothing else would repair their fault (F8-J22).
    pub(crate) fn unread_surgeries(&self) -> impl Iterator<Item = &Surgery> {
        let is_unread = |surgery: &&Surgery| {
            let knows = |(at, attempt): (AttemptRef, &Attempt)| {
                Some(at) > surgery.added_after && attempt.run.is_some()
            };
            self.rows_after(surgery.bug_task)
                .all(|row| row.state.is_terminal() && !self.attempts_of(row).any(knows))
        };
        let surgeries = self.surgeries.values();
        let added = surgeries.filter(|s| s.is_same_fault && !s.is_filed_again);
        added.filter(is_unread)
    }

    /// The surgeries whose task is not created yet, or does not name them yet.
    pub(crate) fn unfiled_surgeries(&self) -> impl Iterator<Item = &Surgery> {
        self.surgeries.values().filter(|surgery| {
            let from = EvidenceFrom::Surgery {
                surgery_id: surgery.surgery_id,
            };
            match self.tasks.get(&surgery.bug_task) {
                None => !surgery.is_same_fault,
                Some(bug) => surgery.is_same_fault && !bug.evidence.contains(&from),
            }
        })
    }
}
