//! Flow 4 §4: the gates before the host, in their order. A gate takes the
//! board and scans no tasks or jobs.

use super::Board;
use crate::binding::{Binding, UsageHold, Waiter};
use crate::knobs;
use crate::model::{RuntimeChoice, StopScope, TaskClass};
use crate::state::{Stop, Task};
use std::cmp::Reverse;

/// Gate 1: a STOP that is on holds the candidate. A hard one holds everything
/// (F4-J86). No other one holds a repair, but that on the repairs holds the fix
/// rows (F4-J84).
pub(super) fn stop(board: &Board<'_>, waiter: Waiter, class: &TaskClass) -> Result<(), Binding> {
    let is_repair = board.state.is_repair(waiter);
    let is_fix_row = is_repair && matches!(waiter, Waiter::Task { .. });
    let holding = board.state.stops_on().filter(|stop| match stop.scope {
        StopScope::Hard => true,
        StopScope::Repairs => is_fix_row,
        StopScope::Landing
        | StopScope::HostTag(_)
        | StopScope::Area(_)
        | StopScope::TaskClass(_) => !is_repair && stop.scope.holds(class),
    });
    last_to_end(holding).map_or(Ok(()), |stop| Err(stop.into()))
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

/// Gate 3: the choice's pool is in `judge`. It holds only the tier `frontier`
/// (F4-J12), which is for the caller.
pub(super) fn frontier(board: &Board<'_>, choice: &RuntimeChoice) -> Result<(), Binding> {
    let pool = choice.pool.as_ref();
    pool.and_then(|pool| {
        let hold = board.frontier_holds.get(pool).copied()?;
        Some(Binding::Usage {
            pool: pool.clone(),
            hold,
        })
    })
    .map_or(Ok(()), Err)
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
