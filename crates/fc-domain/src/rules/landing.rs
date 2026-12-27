//! PR linking, the lander, computed `done` and cleanup (flow 6; flow 1 §2).

use super::{Batch, duplicates, old_rulings, redesign};
use crate::event::EventBody;
use crate::ids::{HostId, PrRef, TaskId};
use crate::landing::{
    goes_back, is_queued_by_another, lacks_only_the_verdict, may_arm, own_verdict, owns,
};
use crate::model::{
    BlockedReason, CleanupOf, CloseReason, DisarmReason, DropReason, JobState, LandingState,
    PrecheckRule, StopScope, TaskState, TransitionCause, UnlinkReason,
};
use crate::payload::{
    CleanupRequested, LanderArm, LanderDisarm, LanderPrecheckRefused, PrClose, TaskPrLinked,
    TaskPrUnlinked, TaskStateChanged,
};
use crate::state::{Attempt, AttemptState, AutoMerge, LandingRecord, Leftover, State, Task};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn transition(task: &Task, to: TaskState, cause: TransitionCause) -> EventBody {
    EventBody::TaskStateChanged(TaskStateChanged {
        task_id: task.task_id,
        from: task.state.clone(),
        to,
        cause,
    })
}

/// Asks for the close of each open PR of a row that ends without merging it
/// (F6-J14). It goes in the batch that ends the row, and in no other: a PR that
/// somebody opens again after that stays open (F6-J141).
pub(super) fn closes(state: &State, task: &Task, reason: CloseReason) -> Batch {
    let linked = task.prs.iter().filter_map(|pr| state.landing(pr));
    // Nobody goes on with such a row, also not with what somebody opened again.
    let is_old = state.unwanted(task).is_some();
    let lost = state
        .prs_of(task)
        .filter(|it| is_old && !task.prs.contains(&it.pr));
    let open = linked.chain(lost).filter(|record| record.is_open());
    let open: Vec<&LandingRecord> = open.collect();
    let told = open
        .iter()
        .filter_map(|it| old_rulings::closes(state, task, it));
    let told: Batch = told.collect();
    let mut out = closes_these(state, task.task_id, open.into_iter(), reason);
    out.extend(told);
    out
}

/// Asks for the close of these PRs, but for one that a live row links as well.
pub(super) fn closes_these<'s>(
    state: &State,
    task_id: TaskId,
    records: impl Iterator<Item = &'s LandingRecord>,
    reason: CloseReason,
) -> Batch {
    records
        .filter(|record| !is_linked_by_another(state, task_id, &record.pr))
        .map(|record| close(task_id, &record.pr, &record.head_sha, reason))
        .collect()
}

/// Whether a row that has not ended links the PR as well. Then it is not over
/// with the end of `task_id`.
fn is_linked_by_another(state: &State, task_id: TaskId, pr: &PrRef) -> bool {
    state
        .tasks
        .values()
        .any(|task| task.task_id != task_id && !task.state.is_terminal() && task.prs.contains(pr))
}

fn close(task_id: TaskId, pr: &PrRef, head_sha: &str, reason: CloseReason) -> EventBody {
    EventBody::PrCloseRequested(PrClose {
        task_id,
        repo: pr.repo.clone(),
        number: pr.number,
        head_sha: head_sha.to_owned(),
        reason,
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
            } => {
                let ended = transition(
                    task,
                    TaskState::Dropped {
                        reason: DropReason::DuplicateOf { task_id: of },
                    },
                    TransitionCause::Duplicate,
                );
                let closes = closes(state, task, CloseReason::Dropped);
                let told = duplicates::told_of_the_end(state, task, of);
                Some(std::iter::once(ended).chain(closes).chain(told).collect())
            }
            TaskState::Queued { .. }
            | TaskState::Running
            | TaskState::Paused { .. }
            | TaskState::Blocked { .. }
            | TaskState::Done { .. }
            | TaskState::Dropped { .. } => None,
        })
        .unwrap_or_default()
}

/// `task.pr_linked` is the one event that adds a PR to `prs` (J93). It
/// follows the read-back of the PR intent. The row can have ended before that
/// read-back, and nobody else would close the PR then.
pub(crate) fn pr_links(state: &State) -> Batch {
    state
        .tasks
        .values()
        .find_map(|task| {
            let intent = task.pr_intent.as_ref()?;
            let pr = PrRef {
                repo: intent.repo.clone(),
                number: intent.number?,
            };
            let reason = match task.state {
                TaskState::Done { .. } => Some(CloseReason::FinishedBy),
                TaskState::Dropped { .. } => Some(CloseReason::Dropped),
                TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. } => None,
            };
            let close = reason.map(|reason| close(task.task_id, &pr, &intent.head_sha, reason));
            let linked = EventBody::TaskPrLinked(TaskPrLinked {
                task_id: task.task_id,
                repo: pr.repo,
                number: pr.number,
            });
            Some(std::iter::once(linked).chain(close).collect())
        })
        .unwrap_or_default()
}

/// J80: a PR closed unmerged by another actor is unlinked, and the task
/// requeues fresh from its brief. Not counted, no backoff. A row that has ended
/// keeps the PR that it had, whoever closed it (F6-J14). The run of a
/// fix row ends first: the fresh job writes the same branch (F6-J162).
///
/// A PR that somebody merged into another branch stays with its row while no
/// other PR brings the work: neither a run, nor a request to open one, nor a
/// later PR of the row. The row could never be `done` with this one (F6-J186).
/// An earlier PR that merged does not bring the work of this one.
pub(crate) fn closed_prs(state: &State) -> Batch {
    for record in state.landings.iter().filter(|l| !l.is_open()) {
        let Some(task) = state
            .tasks
            .get(&record.task_id)
            .filter(|t| !t.state.is_terminal() && t.prs.contains(&record.pr))
            .filter(|t| state.live_fix_of(t).is_none())
        else {
            continue;
        };
        let reason = if record.state == LandingState::Closed {
            UnlinkReason::ClosedUnmerged
        } else if record.state == LandingState::MergedElsewhere
            && (state.has_live_attempt(task)
                || state.is_to_open(task)
                || task.prs.iter().any(|pr| pr.number > record.pr.number))
        {
            UnlinkReason::MergedElsewhere
        } else {
            continue;
        };
        let mut out = vec![EventBody::TaskPrUnlinked(TaskPrUnlinked {
            task_id: task.task_id,
            repo: record.pr.repo.clone(),
            number: record.pr.number,
            reason,
        })];
        if record.state == LandingState::Closed
            && task.state == TaskState::Running
            && !state.has_live_attempt(task)
        {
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

/// J125: GitHub's auto-merge merges whichever head turns green, so it may
/// be on only for a head the core armed and only while no attempt can push
/// another. Anything else is turned off, and the head is armed afresh after
/// its own pre-check (the P1 fence).
///
/// An arm from before the ruleset required `review` is turned off too, also
/// once the queue holds the head: only the status on GitHub would then stand
/// between that head and its merge, and anybody can forge it (F6-J61).
///
/// An arm is the core's only while a running task links the PR. One that
/// outlives that is turned off like auto-merge that somebody else turned on,
/// also once the queue holds the head (F6-J70).
///
/// Somebody can change the base of an armed pull request. GitHub would then merge it
/// into that branch by the arm of the core. So the arm ends, P2 refuses the head, and
/// the lander checks it afresh once the base is the integration branch again
/// (F6-J186).
///
/// A landing STOP takes out every head that the core armed, also once the queue
/// holds it. The lander arms it afresh when the STOP ends (F6-J110).
///
/// An arm that GitHub does not act on is made again: the lander arms the head
/// afresh once this disarm is read back (F6-J90).
///
/// A run that starts, of the row or of a fix row, takes out the head that the core
/// armed, also once the queue holds it. Its push would else come after the merge of
/// the head that it replaces (F6-J160, F6-J187).
pub(crate) fn disarm(state: &State) -> Batch {
    for record in state
        .landings
        .iter()
        .filter(|l| l.is_open())
        .filter(|l| l.disarm_requested.is_none())
    {
        let task = state.tasks.get(&record.task_id);
        let live = task.is_some_and(|task| state.writer_of(task).is_some());
        let repo = state.repos.get(&record.pr.repo);
        let seen = record.observation.as_ref();
        let has_its_base = repo
            .zip(seen)
            .is_none_or(|(repo, seen)| seen.base == repo.integration_branch);
        let owned = has_its_base && task.is_some_and(|task| owns(task, &record.pr));
        let by_the_core = record.is_armed() || record.was_armed;
        let armed_unreviewed =
            by_the_core && !own_verdict(state, &record.pr, &record.head_sha).lets_land();
        let reason = match &record.auto_merge {
            AutoMerge::Armed { head } if *head != record.head_sha => DisarmReason::HeadMoved,
            AutoMerge::Unarmed if live => DisarmReason::LiveAttempt,
            _ if by_the_core && live => DisarmReason::LiveAttempt,
            _ if armed_unreviewed => DisarmReason::Unreviewed,
            // An arm with no read-back yet is the core's own.
            AutoMerge::Unarmed if !record.arm_requested => DisarmReason::NotArmed,
            // A person took the head out, so the arm of the core is over (F6-J181).
            AutoMerge::Armed { .. } if record.removals.is_by_a_person() => DisarmReason::NotArmed,
            _ if by_the_core && !owned => DisarmReason::NotArmed,
            _ if by_the_core && state.stop_is_on(&StopScope::Landing) => DisarmReason::LandingStop,
            _ if record.is_passed_over() => DisarmReason::NotQueued,
            // A new request keeps the entry: its read-back makes it the
            // core's again (F6-J93).
            _ if record.has_left_over_entry() && !by_the_core && !record.arm_requested => {
                DisarmReason::NotArmed
            }
            AutoMerge::Off | AutoMerge::Unarmed | AutoMerge::Armed { .. } => continue,
        };
        return vec![EventBody::LanderDisarmRequested(LanderDisarm {
            pr: record.pr.clone(),
            head_sha: record.head_sha.clone(),
            reason,
        })];
    }
    Vec::new()
}

/// Pre-checks a head and requests the arm of a green one (flow 6 §4, §5). It
/// waits as `may_arm` says, and while auto-merge is still on from before or
/// its disarm has no read-back yet (J125): the rest of that disarm would undo
/// the arm.
///
/// A head that lacks only the core's verdict is pre-checked too, and never
/// armed. One that P1 to P7 refuse gets no review, so it would never be green,
/// and nothing would name it (F6-J100).
///
/// A head that the merge queue took out goes back (F6-J180), also if auto-merge is
/// still on by the core's own arm: the new request is what counts it.
///
/// One that somebody else put in the queue becomes the core's (F6-J184): the
/// queue's commit gets its `review` only for an arm of the core.
pub(crate) fn lander(state: &State) -> Batch {
    let is_off = |l: &LandingRecord| l.auto_merge == AutoMerge::Off;
    for record in state
        .landings
        .iter()
        .filter(|l| {
            let is_ready = l.state == LandingState::Green || lacks_only_the_verdict(state, l);
            is_ready && is_off(l) || goes_back(state, l) || is_queued_by_another(state, l)
        })
        .filter(|l| l.disarm_requested.is_none() && !l.arm_requested)
        .filter(|l| l.close_requested().is_none())
    {
        let (pr, head_sha) = (record.pr.clone(), record.head_sha.clone());
        return vec![match may_arm(state, record) {
            None => continue,
            // The head waits for its review.
            Some(Err((PrecheckRule::P8, _))) if record.state == LandingState::Open => continue,
            Some(Ok(())) => EventBody::LanderArmRequested(LanderArm { pr, head_sha }),
            Some(Err((rule, binding_fact))) => {
                EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
                    pr,
                    head_sha,
                    rule,
                    binding_fact,
                })
            }
        }];
    }
    Vec::new()
}

/// The computed path to `done`: every PR in `prs` merged into the integration
/// branch, by GitHub's word, and nothing of the task still in flight (flow 6 §7). A
/// row at its relaunch cap ends too: a new run would start work that has landed
/// (F5-J147). It stays when it lost its last pull request, because no run has brought
/// that work: somebody merged it into another branch (F6-J186), or closed it unmerged
/// (F6-J194). A row that waits for its redesign ends and stays by the same test
/// (F6-J197). A row whose pull request the core gave up opening ends only by a run that
/// found nothing left on the branch: the head of that request is on no pull request
/// (F6-J189).
pub(crate) fn done(state: &State) -> Batch {
    let merged = |pr: &PrRef| {
        state
            .landing(pr)
            .is_some_and(|l| l.state == LandingState::Merged)
    };
    let reason = BlockedReason::RelaunchCap;
    let gets_no_run = [TaskState::Blocked { reason }, redesign::WAITS];
    let has_pr = |task: &Task| !task.prs.is_empty();
    // The one that was linked last. It counts also when the row lost it, and it can be
    // the only one. A fix row has the pull request of its owner, and no record.
    let last_merged = |task: &Task| {
        let mut landings = state.landings.iter();
        let last = landings.rfind(|l| l.task_id == task.task_id);
        last.map_or_else(|| has_pr(task), |l| l.state == LandingState::Merged)
    };
    let may_end = |task: &Task| {
        (task.state == TaskState::Running && has_pr(task))
            || (gets_no_run.contains(&task.state) && last_merged(task))
    };
    // A result is dropped with the death that refuses it.
    let found_nothing_left = |task: &Task| {
        let last = state.current_attempt(task);
        let result = last.and_then(|(_, attempt)| attempt.result.as_ref());
        result.is_some_and(|received| received.left == Leftover::Nothing)
    };
    let leaves_no_open = |task: &Task| {
        task.pr_intent.is_none() || !state.is_to_open(task) && found_nothing_left(task)
    };
    state
        .tasks
        .values()
        .find(|task| {
            may_end(task)
                && task.prs.iter().all(merged)
                && leaves_no_open(task)
                && task.unstick.is_none()
                && state.writer_of(task).is_none()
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

/// A host that has not said whether a run of `attempts` is over, after the
/// kill deadline (F5-J55). A cleanup now would find the run's directory in
/// use and keep it, and nothing asks a second time. The release of the
/// reservation makes the cleanup due.
fn may_still_run<'a>(mut attempts: impl Iterator<Item = &'a Attempt>, host_id: &HostId) -> bool {
    attempts.any(|attempt| attempt.host_id == *host_id && attempt.unanswered_kill().is_some())
}

/// On `done` or `dropped`, one cleanup request per host that held one of the
/// task's attempts, with the worktree paths their `Started` events named
/// (flow 6 §8). A job with directories of its own has its cleanup in
/// [`job_cleanup`].
pub(crate) fn cleanup(state: &State) -> Batch {
    for task in state.tasks.values().filter(|t| t.state.is_terminal()) {
        let mut paths: BTreeMap<&HostId, Vec<String>> = BTreeMap::new();
        let attempts = || {
            task.jobs
                .iter()
                .filter_map(|id| state.jobs.get(id))
                .filter(|job| job.cleanups().is_none())
                .flat_map(|j| &j.attempts)
        };
        for attempt in attempts() {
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
            .filter(|(host_id, _)| !may_still_run(attempts(), host_id))
            .map(|(host_id, paths)| {
                EventBody::CleanupRequested(CleanupRequested {
                    of: CleanupOf::Task(task.task_id),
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

/// Once a job that writes no branch has finished, whatever its outcome, one cleanup
/// request per host on which an attempt was placed, unless the host rejected
/// it (F6-J31). A host that never got the `Assign` answers that it has nothing. It names no path: the daemon removes what its ledger holds for
/// the job, also the directory of an attempt that never started.
///
/// A host that kept something is asked again once its daemon has started
/// anew (F6-J38). By then the process that held a directory can be gone, or
/// the daemon can be one that knows these directories.
pub(crate) fn job_cleanup(state: &State) -> Batch {
    for job in state.jobs.values().filter(|j| j.state != JobState::Active) {
        let Some(cleanups) = job.cleanups() else {
            continue;
        };
        let hosts: BTreeSet<&HostId> = job
            .attempts
            .iter()
            .filter(|attempt| !matches!(attempt.state, AttemptState::Rejected { .. }))
            .map(|attempt| &attempt.host_id)
            .collect();
        let is_due = |host_id: &HostId| {
            cleanups
                .iter()
                .find(|c| c.host_id == *host_id)
                .is_none_or(|last| {
                    !last.owed
                        && !last.kept.is_empty()
                        && last.answered_by.as_deref() != state.daemon_boot(host_id)
                })
        };
        let out: Batch = hosts
            .into_iter()
            .filter(|host_id| is_due(host_id))
            .filter(|host_id| !may_still_run(job.attempts.iter(), host_id))
            .map(|host_id| {
                EventBody::CleanupRequested(CleanupRequested {
                    of: CleanupOf::Job(job.job_id),
                    host_id: host_id.clone(),
                    paths: Vec::new(),
                })
            })
            .collect();
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}
