//! Flow 4 §4: the gates before the host, in their order. A gate takes the
//! board and scans no tasks or jobs.

use super::Board;
use crate::binding::{Binding, UsageHold};
use crate::model::{RuntimeChoice, StopScope};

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
