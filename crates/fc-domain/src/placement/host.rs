//! Flow 4 §4, gate 7: the hosts that qualify and have room, and the choice
//! between them (flow 5 §2.1).

use super::{Board, Candidate};
use crate::binding::Binding;
use crate::ids::{HostId, RuntimeName, Size};
use crate::knobs;
use crate::model::{HostState, TaskClass};
use crate::state::{Host, Registration, State};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// A registered host with what is on it now.
#[derive(Debug)]
pub(super) struct HostRoom<'a> {
    host: &'a Host,
    registration: &'a Registration,
    /// It is online and registered since the core booted (J88 step 4).
    open: bool,
    /// Its resources under its load ceiling.
    capacity: Size,
    /// Its live attempts, per runtime.
    live: BTreeMap<&'a RuntimeName, usize>,
    /// Its ledger: the sum of its unreleased reservations.
    reserved: Size,
}

pub(super) fn rooms<'a>(state: &'a State) -> Vec<HostRoom<'a>> {
    let mut live: BTreeMap<&HostId, BTreeMap<&RuntimeName, usize>> = BTreeMap::new();
    // A run whose kill no host answered may still hold its slot (F5-J55).
    let unanswered = state.unanswered().map(|(job, attempt, _)| (job, attempt));
    for (_, attempt) in state.live_attempts().chain(unanswered) {
        *live
            .entry(&attempt.host_id)
            .or_default()
            .entry(&attempt.runtime)
            .or_default() += 1;
    }
    let mut reserved = state.ledgers();
    let room = |host: &'a Host| {
        let registration = host.registration.as_ref()?;
        Some(HostRoom {
            host,
            registration,
            open: host.state == HostState::Online && host.session_boot == state.boot_count,
            capacity: registration
                .resources
                .capacity()
                .scaled(host.load_ceiling_pct()),
            live: live.remove(&host.host_id).unwrap_or_default(),
            reserved: reserved.remove(&host.host_id).unwrap_or_default(),
        })
    };
    state.hosts.values().filter_map(room).collect()
}

impl HostRoom<'_> {
    /// It takes placements, can serve the class, and offers the runtime with a
    /// free slot under its job cap.
    fn qualifies(&self, runtime: &RuntimeName, class: &TaskClass) -> bool {
        self.open && self.serves(class) && self.has_free_slot(runtime)
    }

    /// It has the tags, and its daemon can place what the kind works on: an
    /// older one takes a judged head from the mirror, which a worker can write
    /// (F5-J44).
    fn serves(&self, class: &TaskClass) -> bool {
        let minor = self.registration.protocol.minor;
        self.registration.tags.is_superset(&class.tags)
            && (!class.kind.judges_a_head() || minor >= knobs::JUDGED_HEAD_MINOR)
    }

    fn has_free_slot(&self, runtime: &RuntimeName) -> bool {
        let Some(info) = self
            .registration
            .runtimes
            .iter()
            .find(|i| i.runtime == *runtime && i.available)
        else {
            return false;
        };
        let in_use = self.live.get(runtime).copied().unwrap_or_default();
        let jobs: usize = self.live.values().sum();
        in_use < info.slots as usize && self.host.max_jobs().is_none_or(|max| jobs < max as usize)
    }

    /// The free cores, in millicores, left once `size` is charged beside the
    /// ledger, or `None` when `size` does not fit.
    fn free_cores_after(&self, size: Size) -> Option<u32> {
        let charged = self.reserved.plus(size);
        charged
            .fits_within(self.capacity)
            .then(|| self.capacity.cores_milli - charged.cores_milli)
    }
}

/// Among the hosts that qualify and have room, the one with the most free
/// cores after placement; ties by `host_id`.
pub(super) fn host<'a>(
    board: &Board<'a>,
    runtime: &RuntimeName,
    class: &TaskClass,
    size: Size,
) -> Result<&'a Host, Binding> {
    let mut qualifying = board
        .hosts
        .iter()
        .filter(|room| room.qualifies(runtime, class))
        .peekable();
    if qualifying.peek().is_none() {
        return Err(Binding::Runtime {
            runtime: Some(runtime.clone()),
            tags: class.tags.clone(),
        });
    }
    qualifying
        .filter_map(|room| Some((room.host, room.free_cores_after(size)?)))
        .max_by_key(|(host, free)| (*free, Reverse(&host.host_id)))
        .map(|(host, _)| host)
        .ok_or_else(|| Binding::Reservation {
            size,
            tags: class.tags.clone(),
        })
}

impl Board<'_> {
    /// Whether any registered host could hold the candidate at all: it serves
    /// the class and the reservation fits it when it is empty. One no host
    /// could ever fit raises an alert instead of waiting silently (J56).
    #[must_use]
    pub fn could_ever_fit(&self, candidate: &Candidate<'_>) -> bool {
        let class = candidate.class();
        let size = self.class_size(&class);
        self.hosts
            .iter()
            .any(|room| room.serves(&class) && size.fits_within(room.capacity))
    }
}
