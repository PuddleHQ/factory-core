//! Flow 4 §4, gate 4: the work that is not P0 and that the pace lets pass,
//! because it finishes what a P0 row waits for (F4-J64).

use super::{Board, Candidate};
use crate::binding::Binding;
use crate::ids::TaskId;
use crate::model::{Priority, TasklessWork};
use crate::rules::reviews;
use crate::state::Task;
use std::collections::BTreeSet;

impl Board<'_> {
    /// Whether the pace of a pool may hold the candidate, and slow mode counts
    /// its start.
    pub(super) fn is_paced(&self, candidate: &Candidate<'_>) -> bool {
        let row = match candidate {
            Candidate::Row(row) => Some(*row),
            Candidate::Job(_, taskless) if taskless.priority() == Priority::P0 => return false,
            Candidate::Job(_, taskless) => {
                let TasklessWork::Review { subject } = &taskless.work;
                let landing = self.state.landing(&subject.pr_ref());
                landing.and_then(|record| reviews::row(self.state, record))
            }
        };
        !row.is_some_and(|row| row.is_p0() || self.waited_for().contains(&row.task_id))
    }

    fn waited_for(&self) -> &BTreeSet<TaskId> {
        self.waited_for.get_or_init(|| {
            let mut found = BTreeSet::new();
            let mut ends = self.ends_of_the_waits(Task::is_p0);
            while let Some(task_id) = ends.pop() {
                // One that has not begun would be new work over the line.
                if self.has_begun(task_id) && found.insert(task_id) {
                    ends.extend(self.ends_of_the_waits(|row| row.task_id == task_id));
                }
            }
            found
        })
    }

    /// Whether a run of the row has started. A rejected attempt never did, and an
    /// open pull request comes from a run.
    fn has_begun(&self, task_id: TaskId) -> bool {
        let row = self.state.tasks.get(&task_id);
        let jobs = row.into_iter().flat_map(|row| &row.jobs);
        jobs.filter_map(|job_id| self.state.jobs.get(job_id))
            .flat_map(|job| &job.attempts)
            .any(|attempt| attempt.run.is_some())
    }

    /// The rows that end the waits of these queued rows, whatever the pace says.
    fn ends_of_the_waits(&self, of: impl Fn(&Task) -> bool) -> Vec<TaskId> {
        let waiting = self.waiting().filter(|waiting| match waiting.candidate {
            Candidate::Row(row) => of(row),
            Candidate::Job(..) => false,
        });
        let bindings = waiting.filter_map(|waiting| {
            let place = || self.place_as(&waiting.candidate, || false).err();
            waiting.filter.or_else(place)
        });
        bindings.flat_map(rows_of).collect()
    }
}

/// The rows whose end is the end of this wait.
fn rows_of(binding: Binding) -> BTreeSet<TaskId> {
    match binding {
        Binding::Deps { tasks } => tasks,
        Binding::Overlap { task_id, .. } => [task_id].into(),
        Binding::AreaCap { running, .. } => running,
        Binding::Backoff { .. }
        | Binding::Needs { .. }
        | Binding::Stop { .. }
        | Binding::Usage { .. }
        | Binding::Pace { .. }
        | Binding::Runtime { .. }
        | Binding::Reservation { .. } => BTreeSet::new(),
    }
}
