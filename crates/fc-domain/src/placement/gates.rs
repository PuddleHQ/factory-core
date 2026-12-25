//! Flow 4 §4: the gates before the host, in their order. A gate takes the
//! board and scans no tasks or jobs.

use super::Board;
use crate::binding::{Binding, UsageHold, Waiter};
use crate::knobs;
use crate::model::{RuntimeChoice, StopScope, TaskClass};
use crate::state::{Stop, Task};
use std::cmp::Reverse;

/// Gate 1: a STOP that is on holds the class of the candidate, or the
/// candidate is a repair and the scope `repairs` holds it (F4-J84).
pub(super) fn stop(board: &Board<'_>, waiter: Waiter, class: &TaskClass) -> Result<(), Binding> {
    let holding = board
        .state
        .stops_on()
        .filter(|stop| stop.scope.holds(class));
    let holding = last_to_end(holding);
    let held_by = if board.state.is_repair(waiter) {
        let of_repairs = board.state.stop(&StopScope::Repairs);
        match waiter {
            Waiter::Task { .. } => of_repairs,
            // The end of either one frees the review of a repaired head.
            Waiter::Job { .. } => of_repairs.zip(holding).map(|(of_repairs, held)| {
                if held.until < of_repairs.until {
                    held
                } else {
                    of_repairs
                }
            }),
        }
    } else {
        holding
    };
    held_by.map_or(Ok(()), |stop| Err(stop.into()))
}

/// Of the STOPs that hold one thing, the one that frees it with its end
/// (F4-J55). Of two with one end it is the first in the order of the scopes.
pub(super) fn last_to_end<'a>(stops: impl Iterator<Item = &'a Stop>) -> Option<&'a Stop> {
    stops.min_by_key(|stop| (Reverse(stop.until), &stop.scope))
}

impl From<&Stop> for Binding {
    fn from(stop: &Stop) -> Self {
        Self::Stop {
            scope: stop.scope.clone(),
            until: stop.until,
        }
    }
}

/// Gate 2: the choice's pool is in `stop` or `stale`, or the state has no
/// such pool. A choice that names no pool passes.
pub(super) fn usage(board: &Board<'_>, choice: &RuntimeChoice) -> Result<(), Binding> {
    let Some(pool) = &choice.pool else {
        return Ok(());
    };
    let known = board.pools.get(pool).copied();
    known
        .unwrap_or(Some(UsageHold::Stale))
        .map_or(Ok(()), |hold| {
            Err(Binding::Usage {
                pool: pool.clone(),
                hold,
            })
        })
}

/// Gate 4: the choice's pool is at its pacing line, or close to it with no
/// start left. Whether the pace may hold the candidate is for the caller.
pub(super) fn pace(board: &Board<'_>, choice: &RuntimeChoice) -> Result<(), Binding> {
    let pool = choice.pool.as_ref();
    pool.and_then(|pool| {
        let hold = board.paces.get(pool).copied()?;
        Some(Binding::Pace {
            pool: pool.clone(),
            hold,
        })
    })
    .map_or(Ok(()), Err)
}

/// Gate 5: another row may change a file that this one names.
pub(super) fn overlap(board: &Board<'_>, row: &Task) -> Result<(), Binding> {
    board.taken().file_of(row).map_or(Ok(()), |shared| {
        Err(Binding::Overlap {
            file: shared.file.to_owned(),
            task_id: shared.holder,
            files_unknown: shared.files_unknown,
        })
    })
}

/// Gate 6: the area of the row is full in its repo.
pub(super) fn area_cap(board: &Board<'_>, row: &Task) -> Result<(), Binding> {
    let running = board.taken().running_in_area_of(row);
    if running.len() < knobs::FILL_AREA_CAP {
        return Ok(());
    }
    Err(Binding::AreaCap {
        area: row.footprint.area.clone(),
        running,
    })
}
