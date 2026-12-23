//! Flow 4 §3, the total order of the launch queue.

use super::{Board, Candidate};
use crate::model::Priority;

impl<'a> Board<'a> {
    /// The computed launch queue: the candidates by priority, then by age.
    #[must_use]
    pub fn queue(&self) -> Vec<Candidate<'a>> {
        let mut queue: Vec<Candidate<'a>> = self.candidates().collect();
        queue.sort_by_key(sort_key);
        queue
    }
}

/// Flow 4 §3, cut to the keys the code has: the priority, then the sequence
/// number of the event that created the row or the job. A job's id is that
/// number (F5-J1).
fn sort_key(candidate: &Candidate<'_>) -> (Priority, u64) {
    match candidate {
        Candidate::Row(task) => (task.priority, task.created_seq),
        Candidate::Job(job, taskless) => (taskless.priority(), job.job_id.0),
    }
}
