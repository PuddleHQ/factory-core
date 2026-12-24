//! Flow 4 §4: the gates before the host, in their order. A gate takes the
//! board and scans no tasks or jobs.

use super::Board;
use crate::binding::{Binding, UsageHold};
use crate::knobs;
use crate::model::{RuntimeChoice, StopScope};
use crate::state::Task;

/// Gate 1: a hard STOP is on.
pub(super) fn stop(board: &Board<'_>) -> Result<(), Binding> {
    board.state.stop(StopScope::Hard).map_or(Ok(()), |stop| {
        Err(Binding::Stop {
            scope: stop.scope,
            until: stop.until,
        })
    })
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
