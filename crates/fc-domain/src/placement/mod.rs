//! The minimal flow 4 of the skeleton (J87) and the placement rule of
//! flow 5 §2.1: which rows and jobs are candidates, in what order, and on
//! which host a candidate's next attempt fits.
//!
//! One walk of the launch queue reads one [`Board`]. What the gates compare
//! a candidate with is computed when the board is made, so a gate takes the
//! board and scans no tasks or jobs.
//!
//! - `filters`: the waiting filters (flow 4 §2).
//! - `order`: the total order (flow 4 §3).
//! - `gates`: the gates on the candidate and its runtime (flow 4 §4).
//! - `host`: the last gate, which also picks the host (flow 5 §2.1).
//! - `size`: what a candidate's reservation is charged (§1.3).

mod filters;
mod gates;
mod host;
mod order;
mod size;

use crate::ids::{HostId, PoolId, RuntimeName, Size, Tags};
use crate::model::{PoolState, Subject, TaskClass, Taskless, Tier};
use crate::state::{Job, State, Task};
use host::HostRoom;
use std::collections::BTreeMap;

/// The state as one walk of the launch queue reads it. A launch changes the
/// state, so the next walk needs a new board.
#[derive(Debug)]
pub struct Board<'a> {
    state: &'a State,
    /// Every registered host, in id order.
    hosts: Vec<HostRoom<'a>>,
    pools: BTreeMap<&'a PoolId, PoolState>,
    /// The classes with enough measured peaks to be sized by them.
    sizes: Vec<(&'a TaskClass, Size)>,
}

impl<'a> Board<'a> {
    #[must_use]
    pub fn of(state: &'a State) -> Self {
        Self {
            state,
            hosts: host::rooms(state),
            pools: state
                .pools
                .iter()
                .map(|(id, pool)| (id, pool.state(state.now)))
                .collect(),
            sizes: size::measured(state),
        }
    }

    /// Flow 5 §2.1: the host for the candidate's next attempt. The tier's
    /// choices are tried in the user's order. When none passes, the binding
    /// is that of the first.
    pub fn place(&self, candidate: &Candidate<'_>) -> Result<Placement, Binding> {
        let class = candidate.class();
        let size = self.class_size(&class);
        let choices = self
            .state
            .config
            .tiers
            .get(&candidate.tier())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut binding = None;
        for choice in choices {
            let host = gates::usage(self, choice)
                .and_then(|()| host::host(self, &choice.runtime, &class.tags, size));
            match host {
                Ok(host) => {
                    return Ok(Placement {
                        host_id: host.host_id.clone(),
                        runtime: choice.runtime.clone(),
                        model: choice.model.clone(),
                        class,
                        size,
                    });
                }
                Err(refused) => {
                    binding.get_or_insert(refused);
                }
            }
        }
        Err(binding.unwrap_or(Binding::Runtime))
    }
}

/// [`Board::queue`] on a board of its own.
#[must_use]
pub fn launch_queue(state: &State) -> Vec<Candidate<'_>> {
    Board::of(state).queue()
}

/// [`Board::place`] on a board of its own.
pub fn place(state: &State, candidate: &Candidate<'_>) -> Result<Placement, Binding> {
    Board::of(state).place(candidate)
}

/// Something the core could launch now (flow 4 §1): a queued row, or a job
/// without a task that has no live attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Candidate<'a> {
    Row(&'a Task),
    Job(&'a Job, &'a Taskless),
}

impl Candidate<'_> {
    /// §1.3: the class its reservation is sized by. A job without a task
    /// has no area and requires no tag.
    #[must_use]
    pub fn class(&self) -> TaskClass {
        match self {
            Self::Row(task) => task.class(),
            Self::Job(_, taskless) => TaskClass {
                kind: taskless.work.kind(),
                area: String::new(),
                tags: Tags::new(),
            },
        }
    }

    /// What an alert about the candidate names.
    #[must_use]
    pub fn subject(&self) -> Subject {
        match self {
            Self::Row(task) => Subject::Task {
                task_id: task.task_id,
            },
            Self::Job(job, _) => Subject::Job { job_id: job.job_id },
        }
    }

    /// §1.10: the tier of the candidate's work.
    #[must_use]
    pub fn tier(&self) -> Tier {
        match self {
            Self::Row(task) => task.kind.tier(),
            Self::Job(_, taskless) => taskless.work.tier(),
        }
    }
}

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
