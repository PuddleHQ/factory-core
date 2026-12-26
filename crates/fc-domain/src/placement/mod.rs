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
//! - `taken`: what the rows in flight hold, for the gates 5 and 6.
//! - `host`: the last gate, which also picks the host (flow 5 §2.1).
//! - `waited_for`: what goes as P0 work for a P0 row that waits.
//! - `size`: what the runs of a class say about the next one: what its
//!   reservation is charged (§1.3), and whether it is small work.

mod filters;
mod gates;
mod host;
mod order;
mod size;
mod taken;
mod waited_for;

use crate::binding::{Binding, UsageHold, Waiter};
use crate::ids::{GoalId, HostId, PoolId, RepoName, RuntimeName, Size, Tags, TaskId, Timestamp};
use crate::model::{RuntimeChoice, TaskClass, Taskless, Tier};
use crate::pace::PaceHold;
use crate::state::{Hold, Job, State, Task};
use host::HostRoom;
pub use order::{Band, SortKey};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
pub(crate) use taken::Taken;

/// The state as one walk of the launch queue reads it. A launch changes the
/// state, so the next walk needs a new board.
#[derive(Debug)]
pub struct Board<'a> {
    state: &'a State,
    /// Every registered host, in id order.
    hosts: Vec<HostRoom<'a>>,
    /// Every pool, with why it admits no job. `None` admits.
    pools: BTreeMap<&'a PoolId, Option<UsageHold>>,
    /// The pools that admit no work of the tier `frontier` now, with the reason.
    frontier_holds: BTreeMap<&'a PoolId, UsageHold>,
    /// The pools that admit no work now that is not P0, with the reason.
    paces: BTreeMap<&'a PoolId, PaceHold>,
    /// The files and the areas that other rows hold, once a candidate gets as
    /// far as their gates.
    taken: OnceCell<Taken<'a>>,
    /// The rows that have begun and that a P0 row waits for, once a candidate
    /// that is not P0 asks.
    waited_for: OnceCell<BTreeSet<TaskId>>,
    /// The classes with enough measured peaks to be sized by them.
    sizes: Vec<(&'a TaskClass, Size)>,
    /// The classes whose runs are short.
    small: BTreeSet<&'a TaskClass>,
    /// The goals of which a row was launched.
    started: BTreeSet<GoalId>,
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
            frontier_holds: state
                .pools
                .iter()
                .filter_map(|(id, pool)| Some((id, pool.judge_hold(state.now)?)))
                .collect(),
            paces: state
                .pools
                .iter()
                .filter_map(|(id, pool)| Some((id, pool.pace_hold(state.now)?)))
                .collect(),
            taken: OnceCell::new(),
            waited_for: OnceCell::new(),
            sizes: size::measured(state),
            small: size::small(state),
            started: order::started(state),
        }
    }

    fn taken(&self) -> &Taken<'a> {
        self.taken.get_or_init(|| Taken::of(self.state))
    }

    /// The repos in which a candidate names a file and a pull request may
    /// change any. The gates before that one do not count, because each of them
    /// can come and go while the row still needs the file.
    pub(crate) fn repos_that_wait_for_a_list(&self) -> BTreeSet<&'a RepoName> {
        let taken = self.taken();
        self.candidates()
            .filter_map(|candidate| match candidate {
                Candidate::Row(row) if taken.waits_for_a_list(row) => Some(&row.repo),
                Candidate::Row(_) | Candidate::Job(..) => None,
            })
            .collect()
    }

    /// The choices of the candidate's tier, in the user's order.
    fn choices(&self, candidate: &Candidate<'_>) -> &'a [RuntimeChoice] {
        self.state.config.choices(candidate.tier())
    }

    /// Every gate of flow 4 §4 on the candidate, and the host for its next
    /// attempt (flow 5 §2.1). The tier's choices are tried in the user's
    /// order. When none passes, the binding is that of the first (F4-J30).
    pub fn place(&self, candidate: &Candidate<'_>) -> Result<Placement, Binding> {
        self.place_as(candidate, || self.is_paced(candidate))
    }

    fn place_as(
        &self,
        candidate: &Candidate<'_>,
        is_paced: impl Fn() -> bool,
    ) -> Result<Placement, Binding> {
        let class = candidate.class();
        gates::stop(self, candidate.waiter(), &class)?;
        // The host and the pool hold a repair as they hold other work.
        let is_repair = self.state.is_repair(candidate.waiter());
        let size = self.class_size(candidate);
        let choices = self.choices(candidate);
        // An `unstick` is outside the queue, and neither gate holds it.
        let row = candidate.queued_row().filter(|_| !is_repair);
        let shared = || {
            row.map_or(Ok(()), |row| {
                gates::overlap(self, row)?;
                gates::area_cap(self, row)
            })
        };
        let is_frontier = candidate.tier() == Tier::Frontier;
        let frontier = |choice| {
            if is_frontier {
                gates::frontier(self, choice)
            } else {
                Ok(())
            }
        };
        let pace = |choice| {
            gates::pace(self, choice).or_else(|hold| if is_paced() { Err(hold) } else { Ok(()) })
        };
        let mut binding = None;
        for choice in choices {
            let host = gates::usage(self, choice)
                .and_then(|()| frontier(choice))
                .and_then(|()| pace(choice))
                .and_then(|()| shared())
                .and_then(|()| host::host(self, &choice.runtime, &class, size, is_repair));
            match host {
                Ok(host) => {
                    return Ok(Placement {
                        host_id: host.host_id.clone(),
                        runtime: choice.runtime.clone(),
                        model: choice.model.clone(),
                        class,
                        size,
                        paced: is_paced(),
                    });
                }
                Err(refused) => {
                    binding.get_or_insert(refused);
                }
            }
        }
        if binding.is_none() {
            shared()?;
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
            recorded: task.held.as_ref(),
        });
        unsticks.chain(self.waiting()).filter_map(|waiting| {
            let candidate = waiting.candidate;
            let binding = waiting.filter.or_else(|| self.place(&candidate).err())?;
            Some(Held {
                candidate,
                place: (!candidate.is_unstick()).then(|| self.sort_key(&candidate)),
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
    recorded: Option<&'a Hold>,
}

/// A row or job that cannot launch now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<'a> {
    pub candidate: Candidate<'a>,
    /// Its place in the launch queue. `None` for an `unstick`, which waits
    /// outside it.
    pub place: Option<SortKey>,
    /// What holds it, with the numbers of this moment.
    pub binding: Binding,
    /// What the last `queue.held` of this wait recorded.
    recorded: Option<&'a Hold>,
}

impl Held<'_> {
    #[must_use]
    pub fn waiter(&self) -> Waiter {
        self.candidate.waiter()
    }

    /// Since when this reason holds it. `None` until a `queue.held` records the
    /// reason.
    #[must_use]
    pub fn since(&self) -> Option<Timestamp> {
        let hold = self.recorded?;
        hold.binding
            .same_subject(&self.binding)
            .then_some(hold.since)
    }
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

    /// The row, when it waits in the launch queue.
    fn queued_row(&self) -> Option<&Task> {
        match self {
            Self::Row(task) => (!self.is_unstick()).then_some(task),
            Self::Job(..) => None,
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
    /// Whether it counts as a start for slow mode.
    pub paced: bool,
}
