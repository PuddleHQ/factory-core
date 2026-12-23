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

use crate::binding::{Binding, UsageHold, Waiter};
use crate::ids::{HostId, PoolId, RuntimeName, Size, Tags};
use crate::model::{TaskClass, Taskless, Tier};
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
    /// Every pool, with why it admits no job. `None` admits.
    pools: BTreeMap<&'a PoolId, Option<UsageHold>>,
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
                .map(|(id, pool)| (id, pool.hold(state.now)))
                .collect(),
            sizes: size::measured(state),
        }
    }

    /// Every gate of flow 4 §4 on the candidate, and the host for its next
    /// attempt (flow 5 §2.1). The tier's choices are tried in the user's
    /// order. When none passes, the binding is that of the first (F4-J30).
    pub fn place(&self, candidate: &Candidate<'_>) -> Result<Placement, Binding> {
        gates::stop(self)?;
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
        Err(binding.unwrap_or(Binding::Runtime {
            runtime: None,
            tags: class.tags,
        }))
    }

    /// Every row and job that waits for an attempt and cannot launch now,
    /// with the constraint that binds it: a held `unstick` by the gates alone
    /// (F4-J33), anything else by the filters first.
    pub fn held(&self) -> impl Iterator<Item = Held<'a>> {
        let unsticks = self.state.unsticks().map(|task| Waiting {
            candidate: Candidate::Row(task),
            filter: None,
            recorded: task.held.as_ref().map(|hold| &hold.binding),
        });
        unsticks.chain(self.waiting()).filter_map(|waiting| {
            let candidate = waiting.candidate;
            let binding = waiting.filter.or_else(|| self.place(&candidate).err())?;
            Some(Held {
                waiter: candidate.waiter(),
                in_queue: !candidate.is_unstick(),
                binding,
                recorded: waiting.recorded,
            })
        })
    }
}

/// A row or job that waits for an attempt.
struct Waiting<'a> {
    candidate: Candidate<'a>,
    /// The first filter that holds it. `None` makes it a candidate.
    filter: Option<Binding>,
    recorded: Option<&'a Binding>,
}

/// A row or job that cannot launch now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<'a> {
    pub waiter: Waiter,
    /// `false` for an `unstick`, which waits outside the launch queue.
    pub in_queue: bool,
    /// What holds it, with the numbers of this moment.
    pub binding: Binding,
    /// What the last `queue.held` of this wait recorded.
    pub recorded: Option<&'a Binding>,
}

/// Something the core could launch now if the gates admit it (flow 4 §1): a
/// queued row, or a job without a task that has no live attempt. One that a
/// filter still holds is *waiting*, and no candidate yet.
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

    /// Whether it is the `unstick` of its row. A `queued` row has none.
    fn is_unstick(&self) -> bool {
        match self {
            Self::Row(task) => task.unstick.is_some(),
            Self::Job(..) => false,
        }
    }

    #[must_use]
    pub fn waiter(&self) -> Waiter {
        match self {
            Self::Row(task) => Waiter::Task {
                task_id: task.task_id,
            },
            Self::Job(job, _) => Waiter::Job { job_id: job.job_id },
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
