//! The minimal flow 4 of the skeleton (J87) and the placement rule of
//! flow 5 §2.1: which rows are eligible, in what order, and on which host a
//! row's next attempt fits.

use crate::ids::{HostId, RuntimeName, Size, TaskId};
use crate::knobs;
use crate::model::{HostState, JobKind, TaskClass, TaskState};
use crate::state::{Host, Registration, State, Task};
use std::cmp::Reverse;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub host_id: HostId,
    pub runtime: RuntimeName,
    pub model: String,
    pub class: TaskClass,
    pub size: Size,
}

/// Why a row has no placement now: the binding constraint of the first
/// (runtime, model) choice of its tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// The runtime's pool is in `stop` or `stale`.
    Usage,
    /// No online host with the required tags offers the runtime with a free slot.
    Runtime,
    /// A host qualifies, but the reservation does not fit beside the ledger.
    Reservation,
}

/// §1.3: the reservation of a row of `class`. The nearest-rank percentile
/// of each dimension of the class's measured peaks once there are enough of
/// them, else the per-kind default. Measured, never estimated.
#[must_use]
pub fn class_size(state: &State, class: &TaskClass) -> Size {
    measured_size(state.peaks_of(class)).unwrap_or(match class.kind {
        JobKind::Worker => knobs::WORKER_SIZE,
    })
}

/// The nearest-rank percentile of each dimension, or `None` below
/// `CLASS_PEAKS_MIN` peaks.
fn measured_size(peaks: &[Size]) -> Option<Size> {
    if peaks.len() < knobs::CLASS_PEAKS_MIN {
        return None;
    }
    let rank = (peaks.len() * knobs::CLASS_SIZE_PCT)
        .div_ceil(100)
        .checked_sub(1)?;
    Some(Size {
        cores_milli: nearest_rank(peaks.iter().map(|p| p.cores_milli).collect(), rank)?,
        ram_mb: nearest_rank(peaks.iter().map(|p| p.ram_mb).collect(), rank)?,
        disk_mb: nearest_rank(peaks.iter().map(|p| p.disk_mb).collect(), rank)?,
    })
}

fn nearest_rank<T: Ord + Copy>(mut values: Vec<T>, rank: usize) -> Option<T> {
    values.sort_unstable();
    values.get(rank).copied()
}

/// §1.2, cut to the skeleton: `queued`, out of backoff, every dep `done`, no
/// decision awaited. A decision cannot be answered in the skeleton, so a row
/// with `needs` waits.
#[must_use]
pub fn is_eligible(state: &State, task: &Task) -> bool {
    let TaskState::Queued { not_before } = task.state else {
        return false;
    };
    let done = |dep: &TaskId| {
        state
            .tasks
            .get(dep)
            .is_some_and(|t| matches!(t.state, TaskState::Done { .. }))
    };
    not_before.is_none_or(|t| state.now >= t) && task.needs.is_empty() && task.deps.iter().all(done)
}

/// The computed launch queue: eligible rows by priority, then creation order.
#[must_use]
pub fn launch_queue(state: &State) -> Vec<&Task> {
    let mut queue: Vec<&Task> = state
        .tasks
        .values()
        .filter(|task| is_eligible(state, task))
        .collect();
    queue.sort_by_key(|task| (task.priority, task.task_id));
    queue
}

fn accepts_placements(state: &State, host: &Host) -> bool {
    // A host from before a core restart is not placed on until it
    // re-registers (J88 step 4).
    host.state == HostState::Online && host.session_boot == state.boot_count
}

fn has_free_slot(
    state: &State,
    host: &Host,
    registration: &Registration,
    runtime: &RuntimeName,
) -> bool {
    let on_host = || {
        state
            .live_attempts()
            .filter(|(_, a)| a.host_id == host.host_id)
    };
    let Some(info) = registration
        .runtimes
        .iter()
        .find(|i| i.runtime == *runtime && i.available)
    else {
        return false;
    };
    let in_use = on_host().filter(|(_, a)| a.runtime == *runtime).count();
    let jobs = on_host().count();
    in_use < info.slots as usize && host.max_jobs().is_none_or(|max| jobs < max as usize)
}

/// The free cores, in millicores, left on the host once `size` is charged
/// beside its ledger, or `None` when `size` does not fit.
fn free_cores_after(
    state: &State,
    host: &Host,
    registration: &Registration,
    size: Size,
) -> Option<u32> {
    let capacity = registration
        .resources
        .capacity()
        .scaled(host.load_ceiling_pct());
    let charged = state.reserved_on(&host.host_id).plus(size);
    charged
        .fits_within(capacity)
        .then(|| capacity.cores_milli - charged.cores_milli)
}

/// Flow 5 §2.1: the host for the row's next attempt. Among the hosts that
/// qualify and fit, the one with the most free cores after placement; ties
/// by `host_id`. The tier's choices are tried in the user's order.
pub fn place(state: &State, task: &Task) -> Result<Placement, Binding> {
    let class = task.class();
    let size = class_size(state, &class);
    let choices = state
        .config
        .tiers
        .get(&task.kind.tier())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut binding = None;
    for choice in choices {
        let pool = choice.pool.as_ref().map(|id| state.pools.get(id));
        if let Some(pool) = pool
            && !pool.is_some_and(|pool| pool.state(state.now).admits())
        {
            binding.get_or_insert(Binding::Usage);
            continue;
        }
        let qualifying: Vec<(&Host, &Registration)> = state
            .hosts
            .values()
            .filter(|host| accepts_placements(state, host))
            .filter_map(|host| {
                host.registration
                    .as_ref()
                    .filter(|r| r.tags.is_superset(&task.required_tags))
                    .map(|r| (host, r))
            })
            .filter(|(host, r)| has_free_slot(state, host, r, &choice.runtime))
            .collect();
        if qualifying.is_empty() {
            binding.get_or_insert(Binding::Runtime);
            continue;
        }
        let best = qualifying
            .into_iter()
            .filter_map(|(host, r)| free_cores_after(state, host, r, size).map(|free| (host, free)))
            .max_by_key(|(host, free)| (*free, Reverse(host.host_id.clone())));
        match best {
            Some((host, _)) => {
                return Ok(Placement {
                    host_id: host.host_id.clone(),
                    runtime: choice.runtime.clone(),
                    model: choice.model.clone(),
                    class,
                    size,
                });
            }
            None => {
                binding.get_or_insert(Binding::Reservation);
            }
        }
    }
    Err(binding.unwrap_or(Binding::Runtime))
}

/// Whether any registered host could hold the row at all: its tags cover the
/// row's and the reservation fits an empty host. A row no host could ever fit
/// raises an alert instead of waiting silently (J56).
#[must_use]
pub fn could_ever_fit(state: &State, task: &Task) -> bool {
    let size = class_size(state, &task.class());
    state.hosts.values().any(|host| {
        host.registration.as_ref().is_some_and(|r| {
            r.tags.is_superset(&task.required_tags)
                && size.fits_within(r.resources.capacity().scaled(host.load_ceiling_pct()))
        })
    })
}
