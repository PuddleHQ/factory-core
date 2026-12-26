//! Flow 4 §4, gate 7: the hosts that qualify and have room, and the choice
//! between them (flow 5 §2.1).

use super::{Board, Candidate, gates};
use crate::binding::Binding;
use crate::ids::{HostId, RuntimeName, Size};
use crate::model::{HostState, RuntimeChoice, StopScope, TaskClass};
use crate::state::{Host, Registration, State, Stop};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// A registered host with what is on it now.
#[derive(Debug)]
pub(super) struct HostRoom<'a> {
    host: &'a Host,
    registration: &'a Registration,
    /// It is online and registered since the core booted (J88 step 4).
    open: bool,
    /// The STOP on one of its tags that ends last. Until then it takes no
    /// placement, whatever tags the candidate requires (F4-J8).
    stop: Option<&'a Stop>,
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
        let registration = host.registration.as_ref().filter(|_| !host.is_revoked())?;
        let on_its_tags = state.stops_on().filter(|stop| {
            matches!(&stop.scope, StopScope::HostTag(tag) if registration.tags.contains(tag))
        });
        Some(HostRoom {
            host,
            registration,
            open: host.state == HostState::Online && host.session_boot == state.boot_count,
            stop: gates::last_to_end(on_its_tags),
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
    /// It is open, can serve the class, and offers the runtime with a free slot
    /// under its job cap.
    fn qualifies(&self, runtime: &RuntimeName, class: &TaskClass) -> bool {
        self.open && self.serves(class) && self.has_free_slot(runtime)
    }

    /// It has the tags, and its daemon can place what the kind works on.
    fn serves(&self, class: &TaskClass) -> bool {
        self.registration.tags.is_superset(&class.tags)
            && self.registration.places(class.kind.checkout())
    }

    /// It is not lost, and offers one of these runtimes with a slot when it
    /// runs nothing.
    fn can_run(&self, choices: &[RuntimeChoice]) -> bool {
        let is_offered = |choice: &RuntimeChoice| self.has_slot_beside(&choice.runtime, 0, 0);
        self.host.state != HostState::Lost && choices.iter().any(is_offered)
    }

    fn has_free_slot(&self, runtime: &RuntimeName) -> bool {
        let in_use = self.live.get(runtime).copied().unwrap_or_default();
        self.has_slot_beside(runtime, in_use, self.live.values().sum())
    }

    /// Whether it offers the runtime with a slot under its job cap, beside
    /// `in_use` runs of the runtime and `jobs` in all.
    fn has_slot_beside(&self, runtime: &RuntimeName, in_use: usize, jobs: usize) -> bool {
        let Some(info) = self
            .registration
            .runtimes
            .iter()
            .find(|i| i.runtime == *runtime && i.available)
        else {
            return false;
        };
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

/// Among the hosts that qualify, have room and are not stopped, the one with
/// the most free cores after placement; ties by `host_id`. A repair takes a
/// stopped host when no other one can take it (F4-J80).
///
/// When there is none, a STOP is the reason if a stopped host would take the
/// candidate now, or if only stopped ones qualify (F4-J27, F4-J56). The one
/// named is the first whose end frees a host.
pub(super) fn host<'a>(
    board: &Board<'a>,
    runtime: &RuntimeName,
    class: &TaskClass,
    size: Size,
    is_repair: bool,
) -> Result<&'a Host, Binding> {
    let qualifying = board
        .hosts
        .iter()
        .filter(|room| room.qualifies(runtime, class));
    let (stopped, free): (Vec<_>, Vec<_>) =
        qualifying.partition(|room| room.stop.is_some() && !is_repair);
    let best = free
        .iter()
        .filter_map(|room| Some((room, room.free_cores_after(size)?)))
        .max_by_key(|(room, cores)| (room.stop.is_none(), *cores, Reverse(&room.host.host_id)));
    if let Some((room, _)) = best {
        return Ok(room.host);
    }
    let (with_room, full): (Vec<_>, Vec<_>) = stopped
        .into_iter()
        .partition(|room| room.free_cores_after(size).is_some());
    // The end of a STOP on a full host frees nothing while another has room.
    let named = if free.is_empty() && with_room.is_empty() {
        full
    } else {
        with_room
    };
    let first_to_end = named
        .iter()
        .filter_map(|room| room.stop)
        .min_by_key(|stop| (stop.until, &stop.scope));
    Err(if let Some(stop) = first_to_end {
        stop.into()
    } else if free.is_empty() {
        Binding::Runtime {
            runtime: Some(runtime.clone()),
            tags: class.tags.clone(),
        }
    } else {
        Binding::Reservation {
            size,
            tags: class.tags.clone(),
        }
    })
}

impl Board<'_> {
    /// The most of `size` that one registered host of the class holds when it
    /// is empty: all of it, unless it is over every host. A host without room
    /// for `least` of it does not count, or a run would start on a full disk.
    ///
    /// One that cannot run the candidate counts only when no other is left:
    /// without it a short loss would raise `unfittable`.
    pub(super) fn whole_host(
        &self,
        candidate: &Candidate<'_>,
        size: Size,
        least: Size,
    ) -> Option<Size> {
        let class = candidate.class();
        let choices = self.choices(candidate);
        self.hosts
            .iter()
            .filter(|room| room.serves(&class) && size.min(least).fits_within(room.capacity))
            .map(|room| (room.can_run(choices), size.min(room.capacity)))
            // Too little disk fails a run, and too few cores only slow it.
            .max_by_key(|(can_run, held)| (*can_run, held.disk_mb, held.ram_mb, held.cores_milli))
            .map(|(_, held)| held)
    }

    /// Whether any registered host could hold the candidate at all: it serves
    /// the class and the reservation fits it when it is empty. One no host
    /// could ever fit raises an alert instead of waiting silently (J56).
    #[must_use]
    pub fn could_ever_fit(&self, candidate: &Candidate<'_>) -> bool {
        let class = candidate.class();
        let size = self.class_size(candidate);
        self.hosts
            .iter()
            .any(|room| room.serves(&class) && size.fits_within(room.capacity))
    }
}
