//! What `core queue` shows (flow 4 §10): what launches next, and why each
//! thing waits. It adds no rule. Every fact comes from the function that a
//! launch goes by, at the clock of the state.

use crate::binding::{Binding, UsageHold};
use crate::ids::{Bp, PoolId, Timestamp};
use crate::pace::{PaceMode, PaceWindow};
use crate::placement::{Board, Held};
use crate::rules::fill::Stopped;
use crate::state::{Pool, State};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueView<'a> {
    /// The attempts that are live.
    pub running: usize,
    /// What holds the most candidates. `None` when nothing is a candidate: a
    /// shortage.
    pub stopped_by: Option<Binding>,
    pub pools: Vec<PoolView<'a>>,
    /// The `unstick` requests that wait, in the order in which the core tries
    /// them. They wait outside the queue and are tried before it (F4-J33).
    pub unsticks: Vec<Waits<'a>>,
    /// Every waiting row and job in the total order.
    pub queue: Vec<Waits<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waits<'a> {
    /// Its number among the candidates, from 1. `None` for one that a filter
    /// holds and for an `unstick`.
    pub number: Option<usize>,
    pub held: Held<'a>,
    /// When the reason that holds it now began to.
    pub since: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolView<'a> {
    pub pool: &'a PoolId,
    /// Why nothing starts on it, P0 or not.
    pub hold: Option<UsageHold>,
    /// The mode of pacing. `None` is free.
    pub mode: Option<PaceMode>,
    /// The windows of the newest sample.
    pub windows: Vec<WindowView>,
    /// When work that is not P0 can next start. `None` when nobody knows.
    pub next_start: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowView {
    pub window: PaceWindow,
    pub used: Bp,
    /// `None` once the reset has passed: the use is that of the old window.
    pub line: Option<Bp>,
}

impl<'a> Waits<'a> {
    fn of(held: Held<'a>, number: Option<usize>, now: Timestamp) -> Self {
        Self {
            number,
            since: held.since().unwrap_or(now),
            held,
        }
    }
}

impl State {
    #[must_use]
    pub fn queue_view(&self) -> QueueView<'_> {
        let rows: Vec<Held<'_>> = Board::of(self).held().collect();
        let stopped_by = Stopped::of(&rows).binding;
        let (mut queue, unsticks): (Vec<_>, Vec<_>) =
            rows.into_iter().partition(|row| row.place.is_some());
        queue.sort_by_key(|row| row.place);
        let mut candidates = 0;
        let queue = queue.into_iter().map(|held| {
            let is_candidate = !held.binding.kind().is_filter();
            candidates += usize::from(is_candidate);
            Waits::of(held, is_candidate.then_some(candidates), self.now)
        });
        let queue = queue.collect();
        QueueView {
            running: self.live_attempts().count(),
            stopped_by,
            pools: self
                .pools
                .iter()
                .map(|(id, pool)| pool_view(id, pool, self.now))
                .collect(),
            unsticks: unsticks
                .into_iter()
                .map(|held| Waits::of(held, None, self.now))
                .collect(),
            queue,
        }
    }
}

fn pool_view<'a>(id: &'a PoolId, pool: &Pool, now: Timestamp) -> PoolView<'a> {
    let sample = pool.last_sample.iter();
    let windows = sample.flat_map(|sample| {
        [
            (PaceWindow::FiveH, sample.five_h),
            (PaceWindow::SevenD, sample.seven_d),
        ]
    });
    PoolView {
        pool: id,
        hold: pool.hold(now),
        mode: pool.pace_mode(now),
        windows: windows
            .map(|(window, seen)| WindowView {
                window,
                used: seen.used,
                line: window.line(seen.resets_at, now),
            })
            .collect(),
        next_start: pool.next_start(now),
    }
}
