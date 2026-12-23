//! Flow 4 §4: the gates on a candidate and one (runtime, model) choice of
//! its tier. A gate takes the board and scans no tasks or jobs.

use super::{Binding, Board};
use crate::model::RuntimeChoice;

/// Gate 2: the choice's pool is in `stop` or `stale`, or the state has no
/// such pool. A choice that names no pool passes.
pub(super) fn usage(board: &Board<'_>, choice: &RuntimeChoice) -> Result<(), Binding> {
    let admits = choice
        .pool
        .as_ref()
        .is_none_or(|id| board.pools.get(id).is_some_and(|pool| pool.admits()));
    if admits { Ok(()) } else { Err(Binding::Usage) }
}
