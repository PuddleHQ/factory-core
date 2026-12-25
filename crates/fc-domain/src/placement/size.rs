//! What the runs of a class say about the next one: the size that its
//! reservation is charged (§1.3), and whether it is small work (flow 4 §3).
//! Measured, never estimated.

use super::{Board, Candidate};
use crate::ids::Size;
use crate::knobs;
use crate::model::{JobKind, TaskClass};
use crate::state::{ClassStats, State};
use std::collections::BTreeSet;

impl Board<'_> {
    /// The nearest-rank percentile of each dimension of the class's measured
    /// peaks once there are enough of them, else the per-kind default. A
    /// measured one is at most the whole of a host as it is now (F5-J93).
    pub(super) fn class_size(&self, candidate: &Candidate<'_>) -> Size {
        let class = candidate.class();
        let default = match class.kind {
            JobKind::Worker | JobKind::Fixer | JobKind::RedInvestigator => knobs::WORKER_SIZE,
            JobKind::Research
            | JobKind::Review
            | JobKind::DecisionDrafter
            | JobKind::Judge
            | JobKind::Investigator => knobs::REVIEW_SIZE,
        };
        let measured = self.sizes.iter().find(|(measured, _)| **measured == class);
        measured.map_or(default, |(_, size)| {
            self.whole_host(candidate, *size, default).unwrap_or(*size)
        })
    }
}

/// The size of every class that has enough peaks.
pub(super) fn measured(state: &State) -> Vec<(&TaskClass, Size)> {
    state
        .class_stats
        .iter()
        .filter_map(|c| Some((&c.class, measured_size(&c.peaks)?)))
        .collect()
}

/// The classes with enough runs whose median is under `SMALL_TASK`.
pub(super) fn small(state: &State) -> BTreeSet<&TaskClass> {
    let is_small = |stats: &&ClassStats| {
        stats.runs.len() >= knobs::CLASS_RUNS_MIN
            && nearest_rank(stats.runs.clone(), 50).is_some_and(|median| median < knobs::SMALL_TASK)
    };
    let small = state.class_stats.iter().filter(is_small);
    small.map(|stats| &stats.class).collect()
}

/// The nearest-rank percentile of each dimension, or `None` below
/// `CLASS_PEAKS_MIN` peaks.
fn measured_size(peaks: &[Size]) -> Option<Size> {
    if peaks.len() < knobs::CLASS_PEAKS_MIN {
        return None;
    }
    let pct = knobs::CLASS_SIZE_PCT;
    Some(Size {
        cores_milli: nearest_rank(peaks.iter().map(|p| p.cores_milli).collect(), pct)?,
        ram_mb: nearest_rank(peaks.iter().map(|p| p.ram_mb).collect(), pct)?,
        disk_mb: nearest_rank(peaks.iter().map(|p| p.disk_mb).collect(), pct)?,
    })
}

/// The nearest-rank percentile. The median of an even number of values is the
/// lower of the two in the middle.
fn nearest_rank<T: Ord + Copy>(mut values: Vec<T>, pct: usize) -> Option<T> {
    values.sort_unstable();
    let rank = (values.len() * pct).div_ceil(100).checked_sub(1)?;
    values.get(rank).copied()
}
