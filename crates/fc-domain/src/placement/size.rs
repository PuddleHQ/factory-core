//! §1.3: what a candidate's reservation is charged, by its class. Measured,
//! never estimated.

use super::Board;
use crate::ids::Size;
use crate::knobs;
use crate::model::{JobKind, TaskClass};
use crate::state::State;

impl Board<'_> {
    /// The nearest-rank percentile of each dimension of the class's measured
    /// peaks once there are enough of them, else the per-kind default.
    pub(super) fn class_size(&self, class: &TaskClass) -> Size {
        let measured = self.sizes.iter().find(|(measured, _)| *measured == class);
        measured.map_or(
            match class.kind {
                JobKind::Worker => knobs::WORKER_SIZE,
                JobKind::Review => knobs::REVIEW_SIZE,
            },
            |(_, size)| *size,
        )
    }
}

/// The size of every class that has enough peaks.
pub(super) fn measured(state: &State) -> Vec<(&TaskClass, Size)> {
    state
        .class_peaks
        .iter()
        .filter_map(|c| Some((&c.class, measured_size(&c.peaks)?)))
        .collect()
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
