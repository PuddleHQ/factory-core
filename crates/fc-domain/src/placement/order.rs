//! Flow 4 §3, the total order of the launch queue: one key that is compared
//! field by field, so the order of the fields is the order.

use super::{Board, Candidate};
use crate::binding::Waiter;
use crate::model::Priority;
use crate::state::Task;

/// The place of a candidate in the launch queue. The lowest goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SortKey {
    band: Band,
    priority: Priority,
    /// The sequence number of the event that created the row, which a
    /// relaunch keeps.
    created_seq: u64,
    /// Between a row and the jobs that take its place (F4-J26).
    id: Waiter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Band {
    /// Also begun work that a P0 row waits for (F4-J64).
    P0,
    /// Maintenance rows of small work.
    Outranking,
    Rest,
}

impl<'a> Board<'a> {
    /// The computed launch queue: the candidates in the total order.
    #[must_use]
    pub fn queue(&self) -> Vec<Candidate<'a>> {
        let mut queue: Vec<Candidate<'a>> = self.candidates().collect();
        queue.sort_by_cached_key(|candidate| self.sort_key(candidate));
        queue
    }

    /// A review goes with the row of its pull request. One without such a row
    /// has its own priority and age. The id of a job is the number of the event
    /// that created it (F5-J1).
    pub(super) fn sort_key(&self, candidate: &Candidate<'_>) -> SortKey {
        let id = candidate.waiter();
        let of_row = |row: &Task| SortKey {
            band: self.band(row),
            priority: row.priority,
            created_seq: row.created_seq,
            id,
        };
        match candidate {
            Candidate::Row(row) => of_row(row),
            Candidate::Job(job, taskless) => match self.state.reviewed_row(taskless) {
                Some(row) => of_row(row),
                None => SortKey {
                    band: match taskless.priority() {
                        Priority::P0 => Band::P0,
                        Priority::P1 | Priority::P2 | Priority::P3 => Band::Rest,
                    },
                    priority: taskless.priority(),
                    created_seq: job.job_id.0,
                    id,
                },
            },
        }
    }

    fn band(&self, row: &Task) -> Band {
        if self.goes_as_p0(row) {
            Band::P0
        } else if self.is_small(row) {
            Band::Outranking
        } else {
            Band::Rest
        }
    }

    /// Small work: one area, no goal, and a class whose runs are short.
    fn is_small(&self, row: &Task) -> bool {
        row.goal.is_none() && !row.footprint.area.is_empty() && self.small.contains(&&row.class())
    }
}
