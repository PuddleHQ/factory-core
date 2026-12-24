//! What holds a waiting row or job (flow 4 §1): the first waiting filter or
//! gate that refuses it, with the fact it refuses on. And why a pass stopped
//! launching (§6), which is the binding of most candidates.
//!
//! `queue.held` and `fill.stopped` store a binding, so a change of its shape
//! needs an upcaster.
//! A filter or gate brings its variant with it.

use crate::ids::{DecisionId, JobId, PoolId, RuntimeName, Size, Tags, TaskId, Timestamp};
use crate::knobs;
use crate::model::{StopScope, Subject};
use crate::pace::{PaceHold, PaceMode};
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
            Some(BindingKind::Backoff | BindingKind::Deps | BindingKind::Needs) | None => {
                Self::Shortage
            }
        }
    }
}

/// Why a pool admits no job (§1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum UsageHold {
    /// `None` when no reset time is known.
    Stop {
        reset_at: Option<Timestamp>,
    },
    Stale,
}

impl Binding {
    #[must_use]
    pub fn kind(&self) -> BindingKind {
        match self {
            Self::Backoff { .. } => BindingKind::Backoff,
            Self::Deps { .. } => BindingKind::Deps,
            Self::Needs { .. } => BindingKind::Needs,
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
            Self::Overlap { .. } => self == other,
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
    fn same_state(self, other: Self) -> bool {
        match self {
            Self::Stop { reset_at: _ } => matches!(other, Self::Stop { .. }),
            Self::Stale => other == Self::Stale,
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

/// The reason in words, for the operator.
impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backoff { until } => write!(f, "backoff until {} ms", until.0),
            Self::Deps { tasks } => write!(f, "waits for {}", list(tasks)),
            Self::Needs { decisions } => write!(f, "waits for decision {}", list(decisions)),
            Self::Stop { scope, until } => {
                write!(f, "{scope} STOP until {} ms", until.0)
            }
            Self::Usage { pool, hold } => match hold {
                UsageHold::Stop {
                    reset_at: Some(reset_at),
                } => write!(f, "usage limit of {pool} until {} ms", reset_at.0),
                UsageHold::Stop { reset_at: None } => {
                    write!(f, "usage limit of {pool}, with no known reset time")
                }
                UsageHold::Stale => write!(f, "no fresh usage sample of {pool}"),
            },
            Self::Pace { pool, hold } => {
                f.write_str(&hold.words(pool, |time| format!("{} ms", time.0)))
            }
            Self::Overlap {
                task_id,
                files_unknown: true,
                ..
            } => write!(
                f,
                "waits until GitHub shows which files the pull request of {task_id} changes"
            ),
            Self::Overlap { file, task_id, .. } => {
                write!(f, "waits for {task_id}, which may change {file}")
            }
            Self::AreaCap { area, running } => write!(
                f,
                "waits for a place in the area {area}: {} are running, and the cap is {}",
                list(running),
                knobs::FILL_AREA_CAP
            ),
            Self::Runtime {
                runtime: Some(runtime),
                tags,
            } => write!(
                f,
                "no online host{} has a free slot for {runtime}",
                with_tags(tags)
            ),
            Self::Runtime { runtime: None, .. } => {
                write!(f, "the config names no runtime for its tier")
            }
            Self::Reservation { size, tags } => write!(
                f,
                "no host{} has {} mcores, {} MB RAM and {} MB disk free",
                with_tags(tags),
                size.cores_milli,
                size.ram_mb,
                size.disk_mb
            ),
        }
    }
}
