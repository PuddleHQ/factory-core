//! Flow 4 §3, the total order of the launch queue: one key that is compared
//! field by field, so the order of the fields is the order.

use super::{Board, Candidate};
use crate::binding::Waiter;
use crate::ids::GoalId;
use crate::model::Priority;
use crate::state::{State, Task};
use std::collections::BTreeSet;

/// The place of a candidate in the launch queue. The lowest goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SortKey {
    band: Band,
    /// The place of its milestone in the sequence. Work without a goal has the place of the
    /// current one, and in the bands before `Rest` the place says nothing.
    milestone: usize,
    priority: Priority,
    /// Work on a goal that is under way goes first.
    goal_not_started: bool,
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
    /// the row whose deaths it looks into. Both finish work that is there already, as a
    /// repair does. No milestone holds that work, so it never goes behind the current one.
    /// A job without such a row, and any other job, has its own priority and age. The id
    /// of a job is the number of the event that created it (F5-J1).
    pub(super) fn sort_key(&self, candidate: &Candidate<'_>) -> SortKey {
        let id = candidate.waiter();
        let finishes = |place: usize| place.min(self.state.current_milestone());
        let of_row = |row: &Task| {
            let band = self.band(row);
            let of_goal = self.state.milestone_of(row).map(|(place, _)| place);
            let place = self.place_in(band, of_goal);
            let is_repair = row.fix_of.is_some();
            SortKey {
                band,
                milestone: if is_repair { finishes(place) } else { place },
                priority: row.priority,
                goal_not_started: row.goal.is_some_and(|goal| !self.started.contains(&goal)),
                created_seq: row.created_seq,
                id,
            }
        };
        match candidate {
            Candidate::Row(row) => of_row(row),
            Candidate::Job(job, taskless) => {
                if let Some(row) = self.state.row_behind(taskless) {
                    let of_row = of_row(row);
                    return SortKey {
                        milestone: finishes(of_row.milestone),
                        ..of_row
                    };
                }
                let priority = self.state.priority_of(taskless);
                let band = match priority {
                    Priority::P0 => Band::P0,
                    Priority::P1 | Priority::P2 | Priority::P3 => Band::Rest,
                };
                SortKey {
                    band,
                    milestone: self.place_in(band, None),
                    priority,
                    goal_not_started: false,
                    created_seq: job.job_id.0,
                    id,
                }
            }
        }
    }

    fn place_in(&self, band: Band, of_goal: Option<usize>) -> usize {
        match band {
            Band::P0 | Band::AsP0 | Band::Small => 0,
            Band::Rest => of_goal.unwrap_or_else(|| self.state.current_milestone()),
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

/// The goals of which a row was ever launched.
pub(super) fn started(state: &State) -> BTreeSet<GoalId> {
    let was_launched = |row: &Task| {
        let mut jobs = row.jobs.iter().filter_map(|id| state.jobs.get(id));
        jobs.any(|job| !job.attempts.is_empty())
    };
    let of_goals = state
        .tasks
        .values()
        .filter_map(|row| Some((row.goal?, row)));
    let started = of_goals.filter(|(_, row)| was_launched(row));
    started.map(|(goal, _)| goal).collect()
}
