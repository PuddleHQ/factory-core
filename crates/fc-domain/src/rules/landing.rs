//! PR linking, the lander, computed `done` and cleanup (flow 6; flow 1 §2).

use super::Batch;
use crate::event::EventBody;
use crate::ids::{HostId, PrRef};
use crate::landing::precheck;
use crate::model::{
    BlockedReason, DropReason, LandingState, StopScope, TaskState, TransitionCause, UnlinkReason,
};
use crate::payload::{
    CleanupRequested, LanderArm, LanderPrecheckRefused, TaskPrLinked, TaskPrUnlinked,
    TaskStateChanged,
};
use crate::state::{State, Task};
use std::collections::BTreeMap;

fn transition(task: &Task, to: TaskState, cause: TransitionCause) -> EventBody {
    EventBody::TaskStateChanged(TaskStateChanged {
        task_id: task.task_id,
        from: task.state.clone(),
        to,
        cause,
    })
}

/// `blocked: duplicate` exits to `dropped`, naming the original (flow 1 §2).
pub(crate) fn duplicates(state: &State) -> Batch {
    state
        .tasks
        .values()
        .find_map(|task| match task.state {
            TaskState::Blocked {
                reason: BlockedReason::Duplicate { of },
            } => Some(transition(
                task,
                TaskState::Dropped {
                    reason: DropReason::DuplicateOf { task_id: of },
                },
                TransitionCause::Duplicate,
            )),
            TaskState::Queued { .. }
            | TaskState::Running
            | TaskState::Paused { .. }
            | TaskState::Blocked { .. }
            | TaskState::Done { .. }
            | TaskState::Dropped { .. } => None,
        })
        .into_iter()
        .collect()
}

/// `task.pr_linked` is the one event that adds a PR to `prs` (J93). It
/// follows the read-back of the PR intent.
pub(crate) fn pr_links(state: &State) -> Batch {
    state
        .tasks
        .values()
        .find_map(|task| {
            let intent = task.pr_intent.as_ref()?;
            Some(EventBody::TaskPrLinked(TaskPrLinked {
                task_id: task.task_id,
                repo: intent.repo.clone(),
                number: intent.number?,
            }))
        })
        .into_iter()
        .collect()
}

/// J80: a PR closed unmerged by another actor is unlinked, and the task
/// requeues fresh from its brief. Not counted, no backoff.
pub(crate) fn closed_prs(state: &State) -> Batch {
    for record in state
        .landings
        .iter()
        .filter(|l| l.state == LandingState::Closed)
    {
        let Some(task) = state
            .tasks
            .get(&record.task_id)
            .filter(|t| t.prs.contains(&record.pr))
        else {
            continue;
        };
        let mut out = vec![EventBody::TaskPrUnlinked(TaskPrUnlinked {
            task_id: task.task_id,
            repo: record.pr.repo.clone(),
            number: record.pr.number,
            reason: UnlinkReason::ClosedUnmerged,
        })];
        if task.state == TaskState::Running && !state.has_live_attempt(task) {
            out.push(transition(
                task,
                TaskState::QUEUED,
                TransitionCause::PrClosed,
            ));
        }
        return out;
    }
    Vec::new()
}

/// Pre-checks a green head and requests the arm (flow 6 §4, §5). It waits
/// while a live attempt holds the PR, since that attempt will attest a new
/// head, and while a landing STOP is on (P5).
pub(crate) fn lander(state: &State) -> Batch {
    if state.stop_is_on(StopScope::Landing) {
        return Vec::new();
    }
    for record in state
        .landings
        .iter()
        .filter(|l| l.state == LandingState::Green)
    {
        let (Some(task), false) = (state.tasks.get(&record.task_id), record.arm_requested) else {
            continue;
        };
        let Some(repo) = state.repos.get(&record.pr.repo) else {
            continue;
        };
        if state.has_live_attempt(task) {
            continue;
        }
        let (pr, head_sha) = (record.pr.clone(), record.head_sha.clone());
        return vec![match precheck(state, record, task, repo) {
            Ok(()) => EventBody::LanderArmRequested(LanderArm { pr, head_sha }),
            Err((rule, binding_fact)) => EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
                pr,
                head_sha,
                rule,
                binding_fact,
            }),
        }];
    }
    Vec::new()
}

/// The computed path to `done`: every PR in `prs` merged, by GitHub's word,
/// and nothing of the task still in flight (flow 6 §7).
pub(crate) fn done(state: &State) -> Batch {
    let merged = |pr: &PrRef| {
        state
            .landing(pr)
            .is_some_and(|l| l.state == LandingState::Merged)
    };
    state
        .tasks
        .values()
        .find(|task| {
            task.state == TaskState::Running
                && !task.prs.is_empty()
                && task.prs.iter().all(merged)
                && task.pr_intent.is_none()
                && task.unstick.is_none()
                && !state.has_live_attempt(task)
        })
        .map(|task| {
            transition(
                task,
                TaskState::Done { finished_by: None },
                TransitionCause::PrsMerged,
            )
        })
        .into_iter()
        .collect()
}

/// On `done` or `dropped`, one cleanup request per host that held one of the
/// task's attempts, with the worktree paths their `Started` events named
/// (flow 6 §8).
pub(crate) fn cleanup(state: &State) -> Batch {
    for task in state.tasks.values().filter(|t| t.state.is_terminal()) {
        let mut paths: BTreeMap<&HostId, Vec<String>> = BTreeMap::new();
        let attempts = task
            .jobs
            .iter()
            .filter_map(|id| state.jobs.get(id))
            .flat_map(|j| &j.attempts);
        for attempt in attempts {
            if let Some(run) = &attempt.run {
                let of_host = paths.entry(&attempt.host_id).or_default();
                if !of_host.contains(&run.worktree_path) {
                    of_host.push(run.worktree_path.clone());
                }
            }
        }
        let out: Batch = paths
            .into_iter()
            .filter(|(host_id, _)| !task.cleanups.iter().any(|c| c.host_id == **host_id))
            .map(|(host_id, paths)| {
                EventBody::CleanupRequested(CleanupRequested {
                    task_id: task.task_id,
                    host_id: host_id.clone(),
                    paths,
                })
            })
            .collect();
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}
