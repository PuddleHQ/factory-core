//! The record of a surgery on the running factory (flow 8 §7.1, F8-J9).

use crate::decision::listed;
use crate::ids::{AttemptRef, HostId, RepoName, SurgeryId, TaskId, Timestamp};
use crate::model::{
    DirectRepair, EvidenceFrom, StoreChange, SurgeryMode, SurgeryOutcome, TaskSource,
};
use crate::payload::{
    AttemptKillRequested, CoreCrashLooped, HostRevoked, SurgeryClosed, SurgeryOpened,
    TaskEvidenceAdded, TaskUnstuck,
};
use crate::state::{Attempt, Refused, State, Task};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Surgery {
    pub surgery_id: SurgeryId,
    pub opened_at: Timestamp,
    pub reason: String,
    /// Empty only for a direct repair.
    pub tried: String,
    pub repair: Option<DirectRepair>,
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

/// A crash loop of the core. Its journal is in the event alone: the state is written
/// whole at each pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashLoop {
    pub core_version: String,
    pub exit_status: String,
    /// The first surgery that named it.
    pub surgery: Option<SurgeryId>,
}

impl DirectRepair {
    /// What a run and a person read of it, a line for each part.
    #[must_use]
    pub fn told(&self) -> String {
        let store = match self.store_change {
            StoreChange::None => "nothing was changed in the store",
            StoreChange::ProjectionRebuilt => {
                "the stored state was deleted, and the core made it again from the log"
            }
            StoreChange::Restored => "a dump was restored",
        };
        let steps = self.steps.iter().zip(1..);
        let mut lines: Vec<String> = steps.map(|(step, n)| format!("{n}. {step}")).collect();
        lines.push(format!("version before: {}", self.from_version));
        lines.push(format!("version after: {}", self.to_version));
        lines.push(store.to_owned());
        lines.join("\n")
    }
}

/// What a person types to start a new run of `task_id`, as each alert says it.
pub(crate) fn unstick_command(task_id: TaskId) -> String {
    format!(
        "`{} --surgery <S-n> --reason <text>`",
        start_of_unstick(task_id)
    )
}

/// The start of a command, as a refusal repeats it.
#[must_use]
pub fn start_of_unstick(task_id: TaskId) -> String {
    format!("core task unstick {task_id}")
}

/// As `start_of_unstick`.
#[must_use]
pub fn kill_command(at: AttemptRef) -> String {
    format!("core attempt kill {at}")
}

/// As `start_of_unstick`.
#[must_use]
pub fn revoke_command(host_id: &HostId) -> String {
    format!("core host revoke {host_id}")
}

/// The most open surgeries that a refusal names.
const NAMED_MAX: usize = 3;

impl State {
    #[must_use]
    pub fn next_surgery_id(&self) -> SurgeryId {
        let highest = self.surgeries.keys().next_back();
        SurgeryId(highest.map_or(1, |id| id.0 + 1))
    }

    /// The surgeries that showed the fault of `task`, or of the row whose text it
    /// took over, oldest first.
    pub fn surgeries_for(&self, task: &Task) -> impl Iterator<Item = &Surgery> {
        let rows = self.with_the_text_of(task);
        self.surgeries
            .values()
            .filter(move |surgery| rows.contains(&surgery.bug_task))
    }

    /// Whether the bug of a surgery is behind the work of `task`: a follow-up of that
    /// bug, a row of an option for it, a repair of its pull request and a row that it
    /// is a duplicate of are about the running factory too, under a text of their own.
    #[must_use]
    pub fn began_with_a_surgery(&self, task: &Task) -> bool {
        let mut seen = BTreeSet::new();
        let mut rows = vec![task];
        while let Some(row) = rows.pop() {
            if matches!(row.source, TaskSource::Surgery { .. }) {
                return true;
            }
            // Two rows can each have ended as a duplicate of the other.
            if seen.insert(row.task_id) {
                rows.extend(self.rows_before(row));
            }
        }
        false
    }

    pub(crate) fn surgery_opened(&mut self, e: &SurgeryOpened) {
        // No other rule of this pass may take the number.
        self.next_task_no = self.next_task_no.max(e.bug_task.0 + 1);
        let surgery = Surgery {
            surgery_id: e.surgery_id,
            opened_at: self.now,
            reason: e.reason.clone(),
            tried: e.tried.clone(),
            repair: e.repair.clone(),
            bug_task: e.bug_task,
            repo: e.repo.clone(),
            is_same_fault: e.same_as.is_some(),
            added_after: None,
            is_filed_again: false,
            closed: None,
        };
        self.surgeries.insert(e.surgery_id, surgery);
        for at in e.crash_loops() {
            if let Some(repaired) = self.crash_loops.get_mut(&at) {
                repaired.surgery.get_or_insert(e.surgery_id);
            }
        }
    }

    pub(crate) fn crash_looped(&mut self, e: &CoreCrashLooped) {
        let crash_loop = CrashLoop {
            core_version: e.core_version.clone(),
            exit_status: e.exit_status.clone(),
            surgery: None,
        };
        self.crash_loops.insert(e.failed_at, crash_loop);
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
        if (e.mode == SurgeryMode::Direct) != e.repair.is_some() {
            return Err(Refused(
                "a surgery has a repair when its mode is `direct`, and only then".into(),
            ));
        }
        let mut crash_loops = e.crash_loops();
        if let Some(at) = crash_loops.find(|at| !self.crash_loops.contains_key(at)) {
            return Err(Refused(format!(
                "no crash loop of the core is recorded for {}. The alert `repair-unrecorded` in \
                 `core status` has the number to give",
                at.0
            )));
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
            Some(task) if !self.with_the_text_of(task).iter().any(is_filed) => {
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

    fn is_open(&self, id: SurgeryId) -> bool {
        self.surgeries.get(&id).is_some_and(|s| s.closed.is_none())
    }

    /// Whether the surgery of a recorded request is over. One from before
    /// surgeries has none that could end.
    pub(crate) fn has_ended(&self, id: Option<SurgeryId>) -> bool {
        id.is_some_and(|id| !self.is_open(id))
    }

    /// The surgery that a surgical `command` belongs to, which is open (flow 8
    /// §11). The refusal says what to type next.
    pub fn needs_surgery(
        &self,
        id: Option<SurgeryId>,
        command: &str,
    ) -> Result<SurgeryId, Refused> {
        let why = match id.map(|id| (id, self.surgeries.get(&id))) {
            None => "this command belongs to a surgery, and none is named".to_owned(),
            Some((id, None)) => format!("{id} is not a surgery"),
            Some((id, Some(surgery))) if surgery.closed.is_none() => return Ok(id),
            Some((id, Some(_))) => format!("{id} is closed"),
        };
        let newest_first = self.surgeries.keys().rev();
        let open: Vec<String> = newest_first
            .filter(|id| self.is_open(**id))
            .take(NAMED_MAX)
            .map(|id| format!("`{command} --surgery {id} --reason <text>`"))
            .collect();
        let go_on = if open.is_empty() {
            String::new()
        } else {
            format!(
                " For the fault of a surgery that is open, give {}. For another fault:",
                open.join(" or ")
            )
        };
        Err(Refused(format!(
            "{why}.{go_on} `core surgery open --reason <what is wrong> --tried <the ordinary \
             actions that did not help>` prints an id S-n, and then `{command} --surgery <S-n> \
             --reason <text>` does this"
        )))
    }

    /// The checks of `core attempt kill` on the attempt itself. They come before
    /// that on the surgery, so that nobody opens one for nothing.
    pub fn can_kill(&self, at: AttemptRef) -> Result<(), Refused> {
        let why = match self.attempt(at) {
            None => format!("{at} is not an attempt"),
            Some(attempt) if !attempt.state.is_live() => format!("{at} has ended already"),
            Some(attempt) if attempt.end_received() => {
                format!("{at} has ended by itself, and the core is about to record how")
            }
            Some(attempt) if attempt.kill_ordered.is_some() => {
                format!(
                    "{at} is being ended already, and {} was told so",
                    attempt.host_id
                )
            }
            Some(_) => return Ok(()),
        };
        Err(Refused(why))
    }

    /// As `can_kill`, of `core host revoke`.
    pub fn can_revoke(&self, host_id: &HostId) -> Result<(), Refused> {
        let why = match self.hosts.get(host_id) {
            None => format!("{host_id} is not a host"),
            Some(host) if host.is_revoked() => format!("{host_id} is revoked already"),
            Some(_) => return Ok(()),
        };
        Err(Refused(why))
    }

    pub(crate) fn admit_unstick(&self, e: &TaskUnstuck) -> Result<(), Refused> {
        self.can_unstick(e.task_id)?;
        self.needs_surgery(e.surgery_id, &start_of_unstick(e.task_id))?;
        Ok(())
    }

    pub(crate) fn admit_kill(&self, e: &AttemptKillRequested) -> Result<(), Refused> {
        self.can_kill(e.at)?;
        self.needs_surgery(Some(e.surgery_id), &kill_command(e.at))?;
        Ok(())
    }

    pub(crate) fn admit_revoke(&self, e: &HostRevoked) -> Result<(), Refused> {
        self.can_revoke(&e.host_id)?;
        if e.surgery_id.is_some() {
            self.needs_surgery(e.surgery_id, &revoke_command(&e.host_id))?;
        }
        Ok(())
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

    /// The row, and each one that it has its text from: over a decision, or as its copy.
    fn with_the_text_of(&self, task: &Task) -> BTreeSet<TaskId> {
        let mut rows = BTreeSet::new();
        let mut open = vec![task];
        while let Some(row) = open.pop() {
            let mut more = self.one_task(row);
            more.retain(|it| !rows.contains(it));
            let copied = more.iter().filter_map(|it| self.tasks.get(it)?.copy_of);
            open.extend(copied.filter_map(|of| self.tasks.get(&of)));
            rows.extend(more);
        }
        rows
    }

    /// `bug`, and the rows that took over its text and its surgeries.
    fn rows_after(&self, bug: TaskId) -> impl Iterator<Item = &Task> {
        let rows = self.followed_by(bug).into_iter();
        rows.filter_map(|id| self.tasks.get(&id))
            .filter(move |row| self.with_the_text_of(row).contains(&bug))
    }

    /// Whether one of them took over the text of the other, over any number of steps.
    pub(crate) fn is_one_bug(&self, one: TaskId, other: TaskId) -> bool {
        // A row is younger than the one whose text it took over.
        let first = |bug| {
            let rows = self.tasks.get(&bug).map(|row| self.with_the_text_of(row));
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
