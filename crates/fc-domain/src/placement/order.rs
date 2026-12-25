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

/// The first two are one band of flow 4 §3: work of the second is not P0, so
/// its priority puts it behind the first in any case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    P0,
    /// Begun work that a P0 row waits for (F4-J64).
    AsP0,
    /// Maintenance rows of small work.
    Small,
    Rest,
}

impl SortKey {
    #[must_use]
    pub fn band(self) -> Band {
        self.band
    }
}

impl<'a> Board<'a> {
    /// The computed launch queue: the candidates in the total order.
    #[must_use]
    pub fn queue(&self) -> Vec<Candidate<'a>> {
        let mut queue: Vec<Candidate<'a>> = self.candidates().collect();
        queue.sort_by_cached_key(|candidate| self.sort_key(candidate));
        queue
    }

    /// A review goes with the row of its pull request, and an investigator with
    /// the row whose deaths it looks into. One without such a row, and any other
    /// job, has its own priority and age. The id of a job is the number of the event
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
            Candidate::Job(job, taskless) => {
                if let Some(row) = self.state.row_behind(taskless) {
                    return of_row(row);
                }
                let priority = self.state.priority_of(taskless);
                SortKey {
                    band: match priority {
                        Priority::P0 => Band::P0,
                        Priority::P1 | Priority::P2 | Priority::P3 => Band::Rest,
                    },
                    priority,
                    created_seq: job.job_id.0,
                    id,
                }
            }
        }
    }

    fn band(&self, row: &Task) -> Band {
        if row.is_p0() {
            Band::P0
        } else if self.goes_as_p0(row) {
            Band::AsP0
        } else if self.is_small(row) {
            Band::Small
        } else {
            Band::Rest
        }
    }

    /// Small work: one area, no goal, and a class whose runs are short.
    fn is_small(&self, row: &Task) -> bool {
        row.goal.is_none() && !row.footprint.area.is_empty() && self.small.contains(&&row.class())
    }
}
