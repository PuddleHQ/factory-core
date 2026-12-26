//! What holds a waiting row or job (flow 4 §1): the first waiting filter or
//! gate that refuses it, with the fact it refuses on. And why a pass stopped
//! launching (§6), which is the binding of most candidates.
//!
//! `queue.held` and `fill.stopped` store a binding, so a change of its shape
//! needs an upcaster.
//! A filter or gate brings its variant with it.

use crate::ids::{
    DecisionId, GoalId, JobId, MilestoneId, PoolId, PrRef, RuntimeName, Size, Tags, TaskId,
    Timestamp,
};
use crate::knobs;
use crate::model::{StopScope, Subject};
use crate::pace::{PaceHold, PaceMode};
use crate::state::State;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Who waits for an attempt: a row, or a job without a task. Rows come before
/// jobs (F4-J26).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Waiter {
    Task { task_id: TaskId },
    Job { job_id: JobId },
}

impl From<Waiter> for Subject {
    fn from(waiter: Waiter) -> Self {
        match waiter {
            Waiter::Task { task_id } => Self::Task { task_id },
            Waiter::Job { job_id } => Self::Job { job_id },
        }
    }
}

/// In the order of the checks: the waiting filters (§2), then the gates (§4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Binding {
    Backoff {
        until: Timestamp,
    },
    Deps {
        tasks: BTreeSet<TaskId>,
    },
    Needs {
        decisions: BTreeSet<DecisionId>,
    },
    /// The sequence of the milestones has not reached that of the row's goal.
    Milestone {
        goal_id: GoalId,
        milestone_id: MilestoneId,
    },
    /// The row repairs `pr`, and a run would not help it now (flow 6 §9).
    Repair {
        pr: PrRef,
        #[serde(flatten)]
        hold: RepairHold,
    },
    Stop {
        scope: StopScope,
        until: Timestamp,
    },
    Usage {
        pool: PoolId,
        #[serde(flatten)]
        hold: UsageHold,
    },
    /// The pool is close to its pacing line or over it, and the work is not P0.
    Pace {
        pool: PoolId,
        #[serde(flatten)]
        hold: PaceHold,
    },
    /// Another row may change a file that this one is to change.
    Overlap {
        file: String,
        task_id: TaskId,
        /// GitHub has not shown which files the other row's pull request
        /// changes, and that row does not name the file.
        files_unknown: bool,
    },
    /// The area has as many `running` rows in the repo as it may have.
    AreaCap {
        area: String,
        running: BTreeSet<TaskId>,
    },
    /// No online host with the tags offers the runtime with a free slot.
    Runtime {
        /// `None` when the config names no runtime for the tier.
        runtime: Option<RuntimeName>,
        tags: Tags,
    },
    /// A host qualifies, but the reservation does not fit beside its ledger.
    Reservation {
        size: Size,
        tags: Tags,
    },
}

/// A [`Binding`] without its fields, in the same order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingKind {
    Backoff,
    Deps,
    Needs,
    Milestone,
    Repair,
    Stop,
    Usage,
    Pace,
    Overlap,
    AreaCap,
    Runtime,
    Reservation,
}

/// Why a pass stopped launching: one of four facts (flow 4 §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdleReason {
    Stop,
    Usage,
    Limit,
    Shortage,
}

impl IdleReason {
    /// The fact behind `binding`, which holds most of the candidates. There
    /// is none when nothing is a candidate, and a row that a filter holds is
    /// no candidate either.
    #[must_use]
    pub fn of(binding: Option<&Binding>) -> Self {
        // The pool goes on with the other tiers (F4-J15).
        if let Some(Binding::Usage {
            hold: UsageHold::Judge { .. },
            ..
        }) = binding
        {
            return Self::Limit;
        }
        match binding.map(Binding::kind) {
            Some(BindingKind::Stop) => Self::Stop,
            Some(BindingKind::Usage) => Self::Usage,
            Some(
                BindingKind::Pace
                | BindingKind::Overlap
                | BindingKind::AreaCap
                | BindingKind::Runtime
                | BindingKind::Reservation,
            ) => Self::Limit,
            Some(
                BindingKind::Backoff
                | BindingKind::Deps
                | BindingKind::Needs
                | BindingKind::Milestone
                | BindingKind::Repair,
            )
            | None => Self::Shortage,
        }
    }
}

/// Why a pool does not admit a job (§1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum UsageHold {
    /// `None` when no reset time is known.
    Stop {
        reset_at: Option<Timestamp>,
    },
    Stale,
    /// It admits every job but one of the tier `frontier`. `None` when the end
    /// of its 5 h window is not known.
    Judge {
        reset_at: Option<Timestamp>,
    },
}

/// Why a fix row does not launch though a host is free (F6-J174 to F6-J176).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum RepairHold {
    /// GitHub has not answered about it since the core started, or could not read
    /// it the last time.
    Unread,
    /// Its checks run again, or it can merge.
    NotRed,
    /// A person took the head out of the merge queue, or emptied it.
    TakenOut,
    /// A person or the core itself took it out: an earlier try of the core ended
    /// without GitHub's answer.
    TakenOutInDoubt,
    /// The merge queue took the head out, and GitHub has not said why.
    NotNamed,
    /// The merge queue took the head out, and by itself the head does not pass
    /// what it needs to go back.
    NotGreen,
    /// The merge queue took the head out twice for checks that were stopped or
    /// never ran there.
    StoppedInQueue,
    /// The checks that did not pass were stopped or never ran.
    Stopped,
    /// The integration branch is red itself.
    RedBranch { workflow: String, branch: String },
    /// The failed checks of another pull request are under repair.
    Behind { task_id: TaskId },
}

impl RepairHold {
    /// Whether nothing but a person or a red integration branch ends it.
    pub(crate) fn is_for_a_person(&self) -> bool {
        match self {
            Self::TakenOut
            | Self::TakenOutInDoubt
            | Self::NotNamed
            | Self::NotGreen
            | Self::StoppedInQueue
            | Self::Stopped
            | Self::RedBranch { .. } => true,
            Self::Unread | Self::NotRed | Self::Behind { .. } => false,
        }
    }

    /// The reason in words, for the repair of `pr`.
    pub(crate) fn words(&self, pr: &PrRef) -> String {
        match self {
            Self::Unread => format!("waits for an answer of GitHub about {pr}"),
            Self::NotRed => format!("waits for the checks of {pr}, which is not red now"),
            Self::TakenOut => {
                "a person took the head out of the merge queue, so the core does not put it back. \
                 Add it to the queue on GitHub to land it"
                    .to_owned()
            }
            Self::TakenOutInDoubt => {
                "the head left the merge queue while the core was to take it out, and the core \
                 does not know whether a person did it, so it does not put it back. Add it to the \
                 queue on GitHub to land it"
                    .to_owned()
            }
            Self::NotNamed => {
                "the merge queue took the head out, and GitHub has not said why. A person can have \
                 done it, so the core goes on only once GitHub says why. Add the head to the queue \
                 on GitHub to land it now"
                    .to_owned()
            }
            Self::NotGreen => {
                "the merge queue took the head out, and since then a required check or the review \
                 of the head is missing. The core goes on once they pass, but \
                 it starts no review of a head that the queue took out"
                    .to_owned()
            }
            Self::StoppedInQueue => {
                "the checks that did not pass in the merge queue were stopped or never ran, and no \
                 change of the code helps against that. Add the head to the queue on GitHub again"
                    .to_owned()
            }
            Self::Stopped => {
                "the checks that did not pass were stopped or never ran, and no change of the code \
                 helps against that. Start them again on GitHub"
                    .to_owned()
            }
            Self::RedBranch { workflow, branch } => format!(
                "{workflow} fails on {branch} as well, so the fault can be there. The core goes \
                 on once it passes there"
            ),
            Self::Behind { task_id } => {
                format!("waits for {task_id}, which repairs failed checks of the same repo")
            }
        }
    }
}

impl Binding {
    #[must_use]
    pub fn kind(&self) -> BindingKind {
        match self {
            Self::Backoff { .. } => BindingKind::Backoff,
            Self::Deps { .. } => BindingKind::Deps,
            Self::Needs { .. } => BindingKind::Needs,
            Self::Milestone { .. } => BindingKind::Milestone,
            Self::Repair { .. } => BindingKind::Repair,
            Self::Stop { .. } => BindingKind::Stop,
            Self::Usage { .. } => BindingKind::Usage,
            Self::Pace { .. } => BindingKind::Pace,
            Self::Overlap { .. } => BindingKind::Overlap,
            Self::AreaCap { .. } => BindingKind::AreaCap,
            Self::Runtime { .. } => BindingKind::Runtime,
            Self::Reservation { .. } => BindingKind::Reservation,
        }
    }

    /// Whether the pace of slow mode holds.
    pub(crate) fn is_slow(&self) -> bool {
        matches!(self, Self::Pace { hold, .. } if hold.mode == PaceMode::Slow)
    }

    /// Whether both name one reason. Another end, reset time or size is the
    /// same reason with other numbers (F4-J34, F4-J35), so it is no change to
    /// record.
    #[must_use]
    pub fn same_subject(&self, other: &Self) -> bool {
        match self {
            Self::Backoff { until: _ } => matches!(other, Self::Backoff { .. }),
            Self::Deps { tasks } => matches!(other, Self::Deps { tasks: t } if t == tasks),
            Self::Needs { decisions } => {
                matches!(other, Self::Needs { decisions: d } if d == decisions)
            }
            Self::Stop { scope, until: _ } => {
                matches!(other, Self::Stop { scope: s, .. } if s == scope)
            }
            Self::Usage { pool, hold } => {
                matches!(other, Self::Usage { pool: p, hold: h } if p == pool && h.same_state(*hold))
            }
            Self::Pace { pool, hold } => {
                matches!(other, Self::Pace { pool: p, hold: h } if p == pool && h.same_state(*hold))
            }
            Self::Milestone { .. } | Self::Repair { .. } | Self::Overlap { .. } => self == other,
            Self::AreaCap { area, running: _ } => {
                matches!(other, Self::AreaCap { area: a, .. } if a == area)
            }
            Self::Runtime { runtime, tags } => {
                matches!(other, Self::Runtime { runtime: r, tags: t } if r == runtime && t == tags)
            }
            Self::Reservation { size: _, tags } => {
                matches!(other, Self::Reservation { tags: t, .. } if t == tags)
            }
        }
    }
}

impl BindingKind {
    /// Whether it is a waiting filter (§2) and not a gate (§4).
    #[must_use]
    pub fn is_filter(self) -> bool {
        self < Self::Stop
    }
}

impl UsageHold {
    /// The state of the pool that it is of, as the glossary names it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Stop { .. } => "stop",
            Self::Stale => "stale",
            Self::Judge { .. } => "judge",
        }
    }

    /// When it ends, if that is known.
    #[must_use]
    pub fn ends_at(self) -> Option<Timestamp> {
        match self {
            Self::Stop { reset_at } | Self::Judge { reset_at } => reset_at,
            Self::Stale => None,
        }
    }

    fn same_state(self, other: Self) -> bool {
        match self {
            Self::Stop { reset_at: _ } => matches!(other, Self::Stop { .. }),
            Self::Stale => other == Self::Stale,
            Self::Judge { reset_at: _ } => matches!(other, Self::Judge { .. }),
        }
    }
}

/// The items of a list, separated by commas.
fn list<T: fmt::Display>(items: &BTreeSet<T>) -> String {
    let items: Vec<String> = items.iter().map(T::to_string).collect();
    items.join(", ")
}

/// ` with <tags>`, or nothing when there are none.
fn with_tags(tags: &Tags) -> String {
    if tags.is_empty() {
        String::new()
    } else {
        format!(" with {}", list(tags))
    }
}

impl Binding {
    /// The reason in words, for the operator, with a time as `time` writes it.
    /// `state` says whose turn a decision is.
    #[must_use]
    pub fn words(&self, state: &State, time: impl Fn(Timestamp) -> String) -> String {
        match self {
            Self::Backoff { until } => format!("backoff until {}", time(*until)),
            Self::Deps { tasks } => format!("waits for {}", list(tasks)),
            Self::Needs { decisions } => {
                format!("waits for {}", state.decisions_in_words(decisions))
            }
            Self::Milestone {
                goal_id,
                milestone_id,
            } => format!("waits until {milestone_id} starts, the milestone of {goal_id}"),
            Self::Repair { pr, hold } => hold.words(pr),
            Self::Stop { scope, until } => format!("{scope} STOP until {}", time(*until)),
            Self::Usage { pool, hold } => match hold {
                UsageHold::Stop {
                    reset_at: Some(reset_at),
                } => format!("usage limit of {pool} until {}", time(*reset_at)),
                UsageHold::Stop { reset_at: None } => {
                    format!("usage limit of {pool}, with no known reset time")
                }
                UsageHold::Stale => format!("no fresh usage sample of {pool}"),
                UsageHold::Judge { reset_at } => {
                    let until = reset_at.map_or_else(
                        || "its 5 h window resets, at a time that is not known".to_owned(),
                        time,
                    );
                    format!(
                        "{pool} has used {} or more of its 5 h window, so no frontier work starts \
                         until {until}",
                        knobs::USAGE_JUDGE
                    )
                }
            },
            Self::Pace { pool, hold } => hold.words(pool, time),
            Self::Overlap {
                task_id,
                files_unknown: true,
                ..
            } => format!(
                "waits until GitHub shows which files the pull request of {task_id} changes"
            ),
            Self::Overlap { file, task_id, .. } => {
                format!("waits for {task_id}, which may change {file}")
            }
            Self::AreaCap { area, running } => format!(
                "waits for a place in the area {area}: {} are running, and the cap is {}",
                list(running),
                knobs::FILL_AREA_CAP
            ),
            Self::Runtime {
                runtime: Some(runtime),
                tags,
            } => format!(
                "no online host{} has a free slot for {runtime}",
                with_tags(tags)
            ),
            Self::Runtime { runtime: None, .. } => {
                "the config names no runtime for its tier".to_owned()
            }
            Self::Reservation { size, tags } => format!(
                "no host{} has {} mcores, {} MB RAM and {} MB disk free",
                with_tags(tags),
                size.cores_milli,
                size.ram_mb,
                size.disk_mb
            ),
        }
    }
}
