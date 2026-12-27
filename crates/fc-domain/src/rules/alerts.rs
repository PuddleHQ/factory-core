//! Alerts for conditions that hold over time. Each is raised once per
//! instance of its condition: the alert's `detail` names the instance, and
//! an alert already in the state is not raised again. It is cleared once
//! its instance no longer holds. A report of one occurrence stays, but for those
//! on a job, a host (F6-J58) or a decision (F2-J42), for [`AlertKind::DuplicatesDropped`], and for
//! [`AlertKind::OptionNotUndone`] on a task. One on a job
//! ends with a later job of its subject. One on a host ends when that host shows that it is over. One on a
//! decision ends once the decision does not wait for the draft that failed. That on lost duplicates ends
//! when their work merges after all (F4-J107), and that on a dropped undo when another task has it (F2-J187).

use super::reviews::{self, NoReview};
use super::rounds::{self, NoRound};
use super::{
    ADD_A_TASK, Batch, drafts, duplicates, edges, fill, gate, investigator, judges, name, raise,
    redesign, undo,
};
use crate::decision::listed;
use crate::event::EventBody;
use crate::ids::{HostId, JobId, TaskId, Timestamp};
use crate::knobs;
use crate::landing::{may_arm, owns, requires_review};
use crate::later_milestone;
use crate::model::{
    Alert, AlertKind, BlockedReason, Effect, JobState, LandingState, PoolState, PrecheckRule,
    RejectReason, RulingRef, Subject, TaskState, TasklessWork, Tier,
};
use crate::placement::{Board, Candidate};
use crate::state::{Attempt, AttemptState, GivenUp, Job, LandingRecord, Owner, Repo, Stall, State};
use crate::surgery::unstick_command;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn raise(state: &State) -> Batch {
    let wanted = wanted(state);
    let holds: BTreeSet<&Alert> = wanted.iter().collect();
    let later = Later::of(state);
    let ended = state
        .alerts
        .iter()
        .filter(|alert| {
            if alert.kind.clears() {
                !holds.contains(alert)
            } else {
                later.ends(alert)
            }
        })
        .cloned()
        .map(EventBody::AlertCleared);
    let mut known: BTreeSet<&Alert> = state.alerts.iter().collect();
    let new = wanted
        .iter()
        .filter(|alert| known.insert(alert))
        .cloned()
        .map(EventBody::AlertRaised);
    let retold = state.alerts.iter().filter_map(|alert| {
        let now = drafts::retold(state, alert)?;
        let old = EventBody::AlertCleared(alert.clone());
        Some([old, EventBody::AlertRaised(now)])
    });
    ended.chain(new).chain(retold.flatten()).collect()
}

/// What a job works for. A later job of the same subject does the same work.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Of<'s> {
    Task(TaskId),
    Work(&'s TasklessWork),
}

impl<'s> From<&'s Owner> for Of<'s> {
    fn from(owner: &'s Owner) -> Self {
        match owner {
            Owner::Task { task_id, .. } => Self::Task(*task_id),
            Owner::Own { job, .. } => Self::Work(&job.work),
        }
    }
}

/// What came after the reports of one occurrence.
struct Later<'s> {
    state: &'s State,
    /// In the order of creation.
    jobs: BTreeMap<Of<'s>, Vec<&'s Job>>,
}

impl<'s> Later<'s> {
    fn of(state: &'s State) -> Self {
        let mut jobs: BTreeMap<_, Vec<&Job>> = BTreeMap::new();
        for job in state.jobs.values() {
            jobs.entry(Of::from(&job.owner)).or_default().push(job);
        }
        Self { state, jobs }
    }

    /// Whether the report of one occurrence is over.
    fn ends(&self, alert: &Alert) -> bool {
        match &alert.subject {
            Subject::Job { job_id } => self.replaces(*job_id) || self.is_for_nobody(*job_id),
            Subject::Host { host_id } => {
                self.state.is_revoked(host_id) || self.clears_host(host_id, alert).unwrap_or(false)
            }
            Subject::Decision { decision_id } => {
                if alert.kind == AlertKind::DecisionDefaultTooLarge {
                    !gate::is_wanted(self.state, decision_id)
                } else {
                    !drafts::has_failed(self.state, decision_id)
                }
            }
            Subject::Task { task_id } => {
                let is = |kind| alert.kind == kind;
                is(AlertKind::DuplicatesDropped) && duplicates::has_merged(self.state, *task_id)
                    || is(AlertKind::OptionNotUndone) && undo::is_with_another(self.state, *task_id)
            }
            Subject::Pool { .. } | Subject::Pr { .. } | Subject::Repo { .. } | Subject::Core => {
                false
            }
        }
    }

    fn jobs_of(&self, job: &'s Job) -> impl Iterator<Item = &'s Job> {
        let jobs = self.jobs.get(&Of::from(&job.owner));
        jobs.into_iter().flatten().copied()
    }

    /// A later job says by itself how the work of the one before it goes.
    fn replaces(&self, job_id: JobId) -> bool {
        let before = self.state.jobs.get(&job_id);
        before.is_some_and(|before| self.jobs_of(before).any(|job| job.job_id > job_id))
    }

    /// Whether nobody waits for the job: a review whose row ended, a drafter whose
    /// draft its decision does not wait for, a judge whose decision is closed, or an
    /// investigator whose task waits for no verdict on that cap. An `unstick` that still waits can be
    /// cancelled, and leaves the task where it was.
    fn is_for_nobody(&self, job_id: JobId) -> bool {
        let job = self.state.jobs.get(&job_id);
        job.is_some_and(|job| {
            reviews::has_no_row(self.state, job)
                || drafts::is_over(self.state, job)
                || judges::is_over(self.state, job)
                || investigator::is_moot(self.state, job)
        })
    }

    /// Whether what `host_id` did to an attempt says nothing about the host any
    /// more. `None` when no attempt of the state is the one of the report.
    fn clears_host(&self, host_id: &HostId, alert: &Alert) -> Option<bool> {
        let (job, attempt) = self.reported(host_id, alert)?;
        let since = attempt.reservation.as_ref()?.released.as_ref()?.at;
        // The later job has a report of its own.
        let is_newer = self
            .jobs_of(job)
            .filter(|later| later.job_id > job.job_id)
            .flat_map(|later| &later.attempts)
            .any(|later| later.host_id == *host_id && later.blames_host());
        let reason = match attempt.state {
            AttemptState::Rejected { reason } => Some(reason),
            AttemptState::Assigned
            | AttemptState::Accepted
            | AttemptState::Running
            | AttemptState::Ended
            | AttemptState::Dead { .. } => None,
        };
        let is_well = if reason.is_some_and(RejectReason::counts) {
            // What the job asks for can cause these, so the start of another
            // job is no answer.
            starts(self.jobs_of(job), host_id, since).next().is_some() || self.has_ended(job)
        } else {
            // One runtime of a host can hang while another works.
            let of_a_runtime = matches!(reason, None | Some(RejectReason::RuntimeUnavailable));
            starts(self.state.jobs.values(), host_id, since)
                .any(|run| !of_a_runtime || run.runtime == attempt.runtime)
        };
        Some(is_newer || is_well)
    }

    /// The attempt that a report on a host is about: the one that its detail
    /// names, or the last start that the host missed of the job that it names.
    fn reported(&self, host_id: &HostId, alert: &Alert) -> Option<(&'s Job, &'s Attempt)> {
        let (named, _) = alert.detail.split_once(':')?;
        let (job_id, no) = match named.split_once('/') {
            Some((job_id, no)) => (job_id, Some(no.parse::<u32>().ok()?)),
            None => (named, None),
        };
        let job = self.state.jobs.get(&job_id.parse().ok()?)?;
        let is_it = |attempt: &&Attempt| match no {
            Some(no) => attempt.no == no,
            None => attempt.host_id == *host_id && attempt.missed_start(),
        };
        Some((job, job.attempts.iter().rfind(is_it)?))
    }

    /// Whether nobody needs the work of `job` any more.
    fn has_ended(&self, job: &Job) -> bool {
        match &job.owner {
            Owner::Task { task_id, .. } => {
                let task = self.state.tasks.get(task_id);
                task.is_some_and(|task| task.state.is_terminal())
            }
            Owner::Own { .. } => {
                reviews::has_left_its_head(self.state, job)
                    || drafts::is_over(self.state, job)
                    || judges::is_over(self.state, job)
                    || investigator::is_moot(self.state, job)
            }
        }
    }
}

/// The attempts of `jobs` that `host_id` started at `since` or later.
fn starts<'s>(
    jobs: impl Iterator<Item = &'s Job>,
    host_id: &HostId,
    since: Timestamp,
) -> impl Iterator<Item = &'s Attempt> {
    jobs.flat_map(|job| &job.attempts).filter(move |attempt| {
        let run = attempt.run.as_ref();
        attempt.host_id == *host_id && run.is_some_and(|run| run.started_at >= since)
    })
}

/// J124: a refused input is recorded and raises one alert. A refusal with
/// the same input and reason as one already alerted raises nothing more, and
/// neither does one of an input with `REFUSALS_ALERTED` alerts, the last of
/// which says so.
pub(crate) fn refused_input(state: &State) -> Batch {
    let Some(refused) = &state.refused_input else {
        return Batch::new();
    };
    let of_input = format!("{}: ", refused.input);
    let detail = format!("{of_input}{}", refused.reason);
    let alerted: Vec<&str> = state
        .alerts
        .iter()
        .filter(|alert| alert.kind == AlertKind::InputRefused)
        .map(|alert| alert.detail.as_str())
        .filter(|alerted| alerted.starts_with(&of_input))
        .collect();
    let max = knobs::REFUSALS_ALERTED;
    if alerted.len() >= max || alerted.contains(&detail.as_str()) {
        return Batch::new();
    }
    let detail = if alerted.len() + 1 == max {
        format!(
            "{detail} (the last of {max} such alerts: what is refused after it is in the log only)"
        )
    } else {
        detail
    };
    vec![EventBody::AlertRaised(Alert {
        kind: AlertKind::InputRefused,
        subject: Subject::Core,
        detail,
    })]
}

/// A core that boots again after a crash loop was repaired, and nobody else than the
/// one who did it knows how (flow 8 §8).
fn unrecorded_repairs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let loops = state.crash_loops.iter();
    let unrecorded = loops.filter(|(_, crash_loop)| crash_loop.surgery.is_none());
    unrecorded.map(|(Timestamp(at), crash_loop)| Alert {
        kind: AlertKind::RepairUnrecorded,
        subject: Subject::Core,
        detail: format!(
            "the core of version {} ended again and again, the last time with exit status {}, and was given up \
             at {at}. Record how it was repaired: `core surgery open --crash-loop {at} --reason \
             <what was wrong> --tried <what was done>`",
            crash_loop.core_version, crash_loop.exit_status
        ),
    })
}

/// One PR a poll cannot read is that PR's alert alone, until it reads
/// again: the rest of the repo is observed and lands (F6-J17).
fn unreadable_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        Some(Alert {
            kind: AlertKind::PrUnreadable,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: with_the_way_out(state, record.task_id, record.unreadable.as_ref()?),
        })
    })
}

/// An open pull request of an ended task of a replaced option. Somebody opened it again, or
/// the core would have asked for its close (F6-J141).
fn prs_still_open(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let open = state.landings.iter().filter(|record| record.is_open());
    let open = open.filter(|record| record.unreadable.is_none());
    let open = open.filter(|record| record.close_requested().is_none());
    open.filter_map(|record| {
        let task = state.tasks.get(&record.task_id)?;
        let task_id = task.state.is_terminal().then_some(task.task_id)?;
        let option = state.replaced_in_words(task_id)?;
        let undo = state.replaced_rulings(task).flat_map(|old| &old.undone_by);
        let undo = undo.filter_map(|id| state.tasks.get(id));
        // Each of them waits for this one (flow 2 §7.2): the task has ended, so it is in no ring.
        let undo = undo.filter(|it| it.state.is_unstarted());
        let undo: BTreeSet<&TaskId> = undo.map(|it| &it.task_id).collect();
        let close_it = "so close it on GitHub, or add a task that takes its work back once it has \
                        merged";
        let what = if undo.is_empty() {
            format!(
                "{task_id} worked for {option}. The undo of that option does not wait for this \
                 pull request, {close_it}"
            )
        } else {
            let undo = listed(undo.into_iter());
            let merged = if state.too_late_for(task).next().is_some() {
                format!("A part of the undo has run already, {close_it}")
            } else {
                format!(
                    "The undo then takes back what has merged. If that work still matters and no \
                     other task has it, add a task for it: {ADD_A_TASK}"
                )
            };
            format!(
                "{task_id} worked for {option}. No run starts of {undo} before somebody merges or \
                 closes it on GitHub. {merged}"
            )
        };
        Some(Alert {
            kind: AlertKind::PrStillOpen,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: format!(
                "{task_id} has ended, so the core neither lands this pull request nor closes it. \
                 {what}"
            ),
        })
    })
}

/// A PR whose files GitHub does not show, while a row that names a file waits
/// for them (F4-J52). GitHub never lists more than 3,000. The poll that finds
/// the PR closed needs no list, so a close ends the wait, until the row opens
/// another PR like it.
fn unlisted_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let late = |record: &&LandingRecord| {
        let since = record.files_unknown_since;
        since.is_some_and(|since| state.now - since >= knobs::FILES_UNKNOWN_ALERT)
            && record.is_open()
            && reviews::row(state, record).is_some()
    };
    let mut late = state.landings.iter().filter(late).peekable();
    let waiting = if late.peek().is_some() {
        Board::of(state).repos_that_wait_for_a_list()
    } else {
        BTreeSet::new()
    };
    late.filter(move |record| waiting.contains(&record.pr.repo))
        .filter_map(|record| {
            let task_id = record.task_id;
            let row = state.tasks.get(&task_id);
            let after_a_close = if row.is_some_and(|row| state.unwanted(row).is_some()) {
                format!("After a close on GitHub the core drops {task_id}")
            } else {
                format!(
                    "While {task_id} is not running, `core task drop {task_id} --reason <text>` \
                     closes the pull request and ends the task. After a close on GitHub {task_id} \
                     runs again, unless it is blocked or paused. It can run before the others, and \
                     a new pull request of the same size holds the repo again"
                )
            };
            Some(Alert {
                kind: AlertKind::PrFilesUnknown,
                subject: Subject::Pr {
                    pr: record.pr.clone(),
                },
                detail: format!(
                    "GitHub has not shown since {} which files it changes, so every task of the \
                     repo that names a file waits until it merges. If it changes more than 3,000 \
                     files, GitHub never shows them. A close lets the others go on. {after_a_close}. \
                     If the reads failed, the core tries again by itself. A restart reads them at \
                     once, but not while GitHub's rate limit is on",
                    record.files_unknown_since?.0
                ),
            })
        })
}

/// A red, conflicting or queue-failed pull request that needs a person (flow 6
/// §9): the core starts no round for it, or no more of them. The pull request
/// of a row that ended is not stuck: the core closes it, or somebody opened it
/// again (F6-J144).
fn stuck_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        let kind = match record.state {
            LandingState::Red => AlertKind::PrRed,
            LandingState::Conflict => AlertKind::PrConflict,
            LandingState::QueueFailed => AlertKind::PrQueueFailed,
            LandingState::Open
            | LandingState::Green
            | LandingState::Refused
            | LandingState::Armed
            | LandingState::Queued
            | LandingState::Merged
            | LandingState::MergedElsewhere
            | LandingState::Closed => return None,
        };
        let Err(NoRound::ForAPerson(detail) | NoRound::Stopped(detail)) =
            rounds::due(state, record)
        else {
            return None;
        };
        let pr = record.pr.clone();
        Some(Alert {
            kind,
            subject: Subject::Pr { pr },
            detail,
        })
    })
}

/// A head that the lander does not arm, though its row links the PR and nobody
/// repairs it. `unstick` takes a running row (F6-J71), and goes on from a head
/// that no run attested. One that rests says what to do about its PR, because
/// nothing else would name it (F6-J103). A queued row launches again, a paused
/// one waits for the user, and the other two blocked ones wait for a decision or
/// are dropped.
fn refused_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        let refusal = record.refusal.as_ref()?;
        let task = state.tasks.get(&record.task_id)?;
        let is_stuck = record.state == LandingState::Refused
            && task.prs.contains(&record.pr)
            && record.close_requested().is_none()
            && !rounds::is_in_hand(state, record, task);
        // Nobody posts `review` on the queue commit of an ended row.
        let or_merge = if requires_review(state, &record.pr.repo) {
            ""
        } else {
            ", or merge it there when no STOP holds landings. If the core takes it out of the \
             merge queue, wait 10 min before you add it again"
        };
        let ended = |how| {
            format!(
                ". It is {how}, and no command takes it. The core turns auto-merge off. Close the PR \
                 on GitHub{or_merge}"
            )
        };
        let way_out = match &task.state {
            TaskState::Running if refusal.rule == PrecheckRule::P1 => {
                let unstick = || {
                    format!(
                        "{} starts a run of {}, which goes on from that head",
                        unstick_command(task.task_id),
                        task.task_id
                    )
                };
                let way_out = state.starts_no_new_run(task).unwrap_or_else(unstick);
                format!(". {way_out}")
            }
            TaskState::Running => String::new(),
            TaskState::Blocked {
                reason: BlockedReason::RelaunchCap | BlockedReason::NotReproducible { .. },
            } => format!(
                ". It is blocked. Start a new run with {}, or end it with `core task drop {} \
                 --reason <text>`, which closes the PR",
                unstick_command(task.task_id),
                task.task_id
            ),
            TaskState::Done { .. } => ended("done"),
            TaskState::Dropped { .. } => ended("dropped"),
            TaskState::Queued { .. } | TaskState::Paused { .. } | TaskState::Blocked { .. } => {
                return None;
            }
        };
        is_stuck.then(|| Alert {
            kind: AlertKind::PrRefused,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: format!(
                "{} refuses {}: {}{}{way_out}",
                name(refusal.rule),
                record.head_sha,
                refusal.binding_fact,
                rounds::found_for_a_person(state, &record.pr)
            ),
        })
    })
}

/// A pull request that somebody merged into another branch, for as long as
/// `unstick` takes its row (F6-J186). The core does not know whether the work is
/// to be there alone, so a person says how it goes on. A row of a replaced ruling
/// does not go on, and a drop is all that is left.
fn prs_merged_elsewhere(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let merged = |record: &&LandingRecord| record.state == LandingState::MergedElsewhere;
    state.landings.iter().filter(merged).filter_map(|record| {
        let task = state.tasks.get(&record.task_id)?;
        let old = state.starts_no_new_run(task);
        let takes_a_command = match old {
            Some(_) => state.can_drop(task.task_id),
            None => state.can_unstick(task.task_id),
        };
        let waits = task.prs.contains(&record.pr) && takes_a_command.is_ok();
        let base = &record.observation.as_ref().filter(|_| waits)?.base;
        let branch = &state.repos.get(&record.pr.repo)?.integration_branch;
        let task_id = task.task_id;
        let way_out = old.unwrap_or_else(|| {
            format!(
                "{} starts a run that brings the work to `{branch}` with a new pull request. \
                 `core task drop {task_id} --reason <text>` ends {task_id}, if the work belongs on \
                 `{base}` alone",
                unstick_command(task_id)
            )
        });
        Some(Alert {
            kind: AlertKind::PrMergedElsewhere,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: format!(
                "it was merged into `{base}` and not into `{branch}`, so {task_id} is not done. The \
                 core leaves that merge as it is. {way_out}"
            ),
        })
    })
}

/// An armed head that does not get into the merge queue, though each required
/// check passes: GitHub leaves it out arm after arm (F6-J92), or says that
/// something else holds it (F6-J94). The alert ends once GitHub queues it. The
/// first of the two also ends while the core would not arm the head again.
fn unqueued_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        let task = state.tasks.get(&record.task_id)?;
        if !owns(task, &record.pr) {
            return None;
        }
        let subject = Subject::Pr {
            pr: record.pr.clone(),
        };
        let head = &record.head_sha;
        let way_out = state.starts_no_new_run(task).map_or_else(
            || {
                format!(
                    ", or get a new head with {}",
                    unstick_command(task.task_id)
                )
            },
            |old| format!(". {old}"),
        );
        let why = match record.stall()? {
            Stall::PassedOver => {
                may_arm(state, record)?.ok()?;
                format!(
                    "{head}: GitHub could merge it and did not queue it after {} arms. The core arms it \
                     again each time GitHub could merge it for {} min. Add it to the merge queue \
                     on GitHub",
                    knobs::UNQUEUED_ARMS_ALERT,
                    knobs::QUEUE_WAIT_SLOW.as_secs() / 60
                )
            }
            Stall::Held(says) => {
                let said = format!(
                    "{head}: it is armed, its required checks pass, and after {} min GitHub said `{}`",
                    knobs::BLOCKED_WAIT.as_secs() / 60,
                    name(says)
                );
                // It names the checks of its raise. With those of now, each one
                // that ends would end the alert and raise it again.
                let stands = |alert: &&Alert| {
                    alert.kind == AlertKind::PrNotQueued
                        && alert.subject == subject
                        && alert.detail.starts_with(&said)
                        && alert.detail.ends_with(&way_out)
                };
                if let Some(alert) = state.alerts.iter().find(stands) {
                    return Some(alert.clone());
                }
                format!(
                    "{said}{}. Look on GitHub for the rule that holds it, such as a missing code \
                     scanning result",
                    still_running(record)
                )
            }
        };
        Some(Alert {
            kind: AlertKind::PrNotQueued,
            subject,
            detail: format!("{why}{way_out}"),
        })
    })
}

/// Names the checks of the head that have not ended.
fn still_running(record: &LandingRecord) -> String {
    let checks = record.observation.iter().flat_map(|seen| &seen.checks);
    let running: BTreeSet<&str> = checks
        .filter(|check| check.conclusion.is_none())
        .map(|check| check.name.as_str())
        .collect();
    if running.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = running.into_iter().collect();
    format!(", while these checks still ran: {}", names.join(", "))
}

/// A PR where GitHub and the core's own verdict disagree (F6-J32). The core
/// repairs neither: a workflow could answer each post with another.
fn review_mismatches(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        let detail = if let Some(head) = &record.merged_unreviewed {
            format!("merged at {head} without a passing verdict of the core")
        } else {
            let shown = reviews::contradiction(state, record).filter(|shown| shown.is_later)?;
            let review = shown.judgment.judged.review()?;
            format!(
                "GitHub shows the opposite of {} {} on {}",
                shown.judgment.judgment_id,
                name(review.verdict),
                record.head_sha
            )
        };
        Some(Alert {
            kind: AlertKind::ReviewMismatch,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail,
        })
    })
}

/// An effect that keeps failing, given up or not, until it succeeds or is
/// not owed any more (F6-J36, F6-J37).
fn failing_effects(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state
        .failing_effects
        .iter()
        .filter(|failing| failing.is_lasting())
        .map(|failing| Alert {
            kind: if failing.effect.is_disarm() {
                AlertKind::DisarmFailing
            } else {
                AlertKind::EffectFailing
            },
            subject: failing.effect.subject(),
            detail: match failing.given_up {
                Some(GivenUp { at, .. }) => {
                    let why = if let Effect::OpenPr { task_id, .. } = &failing.effect {
                        with_the_way_out(state, *task_id, &failing.reason)
                    } else {
                        failing.reason.clone()
                    };
                    format!(
                        "{} (given up at {}; `core effect retry --reason <text>` tries it again): \
                         {why}",
                        failing.effect, at.0
                    )
                }
                None if failing.effect.is_disarm() => format!(
                    "{}, and until then GitHub can merge the head: {}",
                    failing.effect, failing.reason
                ),
                None => format!("{}: {}", failing.effect, failing.reason),
            },
        })
}

/// Why the core cannot open or read a pull request, and how a person ends its row when
/// that is of a replaced ruling or undoes one. While a run works on the branch the reason
/// stands alone, because no drop is taken before that ends.
fn with_the_way_out(state: &State, task_id: TaskId, reason: &str) -> String {
    let row = state.tasks.get(&task_id);
    let at_rest = row.filter(|row| !row.state.is_terminal() && state.writer_of(row).is_none());
    let undo = |row| {
        let waits_for_a_drop = state.has_only_unreadable_prs(row);
        waits_for_a_drop.then(|| state.gives_the_undo_up(task_id))?
    };
    let way_out = at_rest.and_then(|row| state.starts_no_new_run(row).or_else(|| undo(row)));
    way_out.map_or_else(
        || reason.to_owned(),
        |way_out| format!("{}. {way_out}", reason.trim_end_matches('.')),
    )
}

/// A job that cannot start because the core gets no token for it, until it has
/// one. Its attempts end at the start deadline, before the mint of one of them
/// has failed for long enough to be in `failing_effects` as lasting (F5-J63).
fn jobs_without_a_token(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state
        .jobs
        .values()
        .filter(|job| job.state == JobState::Active && job.lacks_token())
        .map(|job| Alert {
            kind: AlertKind::EffectFailing,
            subject: Subject::Job { job_id: job.job_id },
            detail: format!(
                "no GitHub token {} s after a launch; the last launch was not sent to a host",
                knobs::START_DEADLINE.as_secs()
            ),
        })
}

/// A head that gets no more reviews (F6-J34).
fn unjudged_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let spent = |record: &&LandingRecord| reviews::due(state, record) == Err(NoReview::Spent);
    state.landings.iter().filter(spent).map(|record| {
        let owner = state.tasks.get(&record.task_id);
        let old = owner.and_then(|owner| state.starts_no_new_run(owner));
        let way_out = old.unwrap_or_else(|| {
            format!(
                "Get a new head with {}, or end the task with `core task drop {} --reason <text>`, \
                 which closes the PR",
                unstick_command(record.task_id),
                record.task_id
            )
        });
        Alert {
            kind: AlertKind::PrUnjudged,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: format!(
                "{}: at least {} counted deaths in its failed reviews. {way_out}",
                record.head_sha,
                knobs::REVIEW_DEATHS_MAX
            ),
        }
    })
}

/// A repo that requires `review` while no runtime can give one. It stands
/// before any review waits (F6-J35).
fn repos_without_a_reviewer(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let no_reviewer = state.config.choices(Tier::Complex).is_empty();
    state
        .repos
        .values()
        .filter(move |repo| no_reviewer && requires_review(state, &repo.repo))
        .map(|repo| Alert {
            kind: AlertKind::Unfittable,
            subject: Subject::Repo {
                repo: repo.repo.clone(),
            },
            detail: "the ruleset requires `review`, and `tiers.complex` names no runtime"
                .to_owned(),
        })
}

/// A task that runs on with the default of an irreversible decision, which waits
/// for the user (flow 2 §1.2). One alert for each task, so that the end of one
/// raises none again (F2-J82).
fn irreversible_in_force(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let defaults = state
        .decisions
        .values()
        .filter_map(|decision| Some((decision, decision.irreversible_default()?)));
    defaults.flat_map(move |(decision, default)| {
        let decision_id = &decision.asked.decision_id;
        let followed = RulingRef {
            decision_id: decision_id.clone(),
            ruling_no: default.ruling_no,
        };
        let running = state.tasks.values().filter(move |task| {
            task.state == TaskState::Running && task.ran_with.contains(&followed)
        });
        running.map(move |task| Alert {
            kind: AlertKind::IrreversibleInForce,
            subject: Subject::Decision {
                decision_id: decision_id.clone(),
            },
            detail: format!(
                "{} runs with the default of {decision_id}, which waits for the user, because it \
                 can lead to something that cannot be undone. The core does not stop the task. \
                 To keep its pull request from landing meanwhile, ask the user to run `core stop \
                 set --scope landing --until 2h --reason <why>`, which holds every pull request",
                task.task_id
            ),
        })
    })
}

fn unfittable(candidate: &Candidate<'_>) -> Alert {
    let daemon = match candidate.class().kind.checkout().daemon_minor() {
        0 => String::new(),
        minor => format!(", with a daemon of protocol minor {minor} or later"),
    };
    Alert {
        kind: AlertKind::Unfittable,
        subject: candidate.waiter().into(),
        detail: format!("no registered host has the tags and the capacity{daemon}"),
    }
}

/// A host that did not report the end of a run it was told to kill, until it
/// says that the run is over (F5-J55). A revoked host cannot say it.
fn unanswered_kills(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let can_answer = |attempt: &Attempt| !state.is_revoked(&attempt.host_id);
    let unanswered = state.unanswered().filter(move |(_, a, _)| can_answer(a));
    unanswered.map(|(job, attempt, order)| Alert {
        kind: AlertKind::KillUnanswered,
        subject: Subject::Host {
            host_id: attempt.host_id.clone(),
        },
        detail: format!(
            "{}/{}: no end reported {} s after its kill ({}); the run may still live, \
             and its reservation is kept",
            job.job_id,
            attempt.no,
            knobs::KILL_DEADLINE.as_secs(),
            name(order.reason),
        ),
    })
}

/// A host that registers again and again and sends no heartbeat, until it sends
/// one or registers less often (F5-J91). Each `Register` is a sign of life, so
/// the host stays `online`, and nothing else tells that no work gets through.
fn reconnecting_hosts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.hosts.values().filter_map(|host| {
        let sessions = &host.unproven;
        let first = sessions.first()?;
        let is_loop = sessions.len() >= knobs::RECONNECTS_ALERT
            && state.now - first.at < knobs::RECONNECTS_SPAN;
        let mut pairs = sessions.iter().zip(sessions.iter().skip(1));
        let why = if pairs.all(|(one, next)| one.boot_id != next.boot_id) {
            ", each time under another boot id, and no session lasted until a heartbeat. The \
             likely cause is a daemon that ends soon after its start, or two daemons with the \
             token of this host"
        } else {
            ", and no session lasted until a heartbeat. The likely cause is a message that one \
             end cannot read: it ends each session, and nothing behind it arrives. The log of \
             the core or of the daemon says which"
        };
        is_loop.then(|| Alert {
            kind: AlertKind::HostReconnects,
            subject: Subject::Host {
                host_id: host.host_id.clone(),
            },
            detail: format!(
                "its daemon registered {} times within {} min{why}",
                knobs::RECONNECTS_ALERT,
                knobs::RECONNECTS_SPAN.as_secs() / 60
            ),
        })
    })
}

/// A repo whose rules in force no longer name a check that the core holds
/// on to, until a poll shows it again (F6-J65).
fn ruleset_mismatch(repo: &Repo) -> Option<Alert> {
    let lapsed = &repo.settings.as_ref()?.lapsed;
    (!lapsed.is_empty()).then(|| Alert {
        kind: AlertKind::RulesetMismatch,
        subject: Subject::Repo {
            repo: repo.repo.clone(),
        },
        detail: format!(
            "the rules in force on {} no longer require {}, and the core still does",
            repo.integration_branch,
            lapsed.join(", ")
        ),
    })
}

fn wanted(state: &State) -> Vec<Alert> {
    let mut out: Vec<Alert> = failing_effects(state).collect();

    // The hard fail of the usage feed (§1.14): the user is alerted.
    for (pool_id, pool) in &state.pools {
        if pool.state(state.now) == PoolState::Stale {
            out.push(Alert {
                kind: AlertKind::UsageStale,
                subject: Subject::Pool {
                    pool: pool_id.clone(),
                },
                detail: match &pool.last_sample {
                    Some(sample) => format!("last sample at {}", sample.sampled_at.0),
                    None => "no sample".to_owned(),
                },
            });
        }
    }

    out.extend(stuck_prs(state));
    out.extend(jobs_without_a_token(state));
    out.extend(unanswered_kills(state));
    out.extend(reconnecting_hosts(state));
    out.extend(refused_prs(state));
    out.extend(unqueued_prs(state));
    out.extend(prs_merged_elsewhere(state));
    out.extend(unreadable_prs(state));
    out.extend(prs_still_open(state));
    out.extend(unlisted_prs(state));
    out.extend(unjudged_prs(state));
    out.extend(repos_without_a_reviewer(state));
    out.extend(review_mismatches(state));
    out.extend(fill::alerts(state));
    out.extend(edges::alerts(state));
    out.extend(later_milestone::alerts(state));
    out.extend(irreversible_in_force(state));
    out.extend(judges::alerts(state));
    out.extend(investigator::alerts(state));
    out.extend(raise::alerts(state));
    out.extend(redesign::alerts(state));
    out.extend(unrecorded_repairs(state));

    let any_registered = state.hosts.values().any(|host| host.registration.is_some());
    let board = Board::of(state);
    for candidate in board.candidates() {
        if any_registered && !board.could_ever_fit(&candidate) {
            out.push(unfittable(&candidate));
        }
        // Of an investigator the alert `relaunch-cap` says it, and of the reviews of a
        // repo the one alert of that repo. Nothing else says why other work waits
        // (F5-J153).
        let tier = candidate.tier();
        let is_told = match &candidate {
            Candidate::Row(_) => false,
            Candidate::Job(_, taskless) => {
                let (dead, head) = (taskless.work.deaths(), taskless.work.review());
                dead.is_some() || head.is_some_and(|head| requires_review(state, &head.repo))
            }
        };
        if state.config.choices(tier).is_empty() && !is_told {
            out.push(Alert {
                kind: AlertKind::Unfittable,
                subject: candidate.waiter().into(),
                detail: format!("`tiers.{}` names no runtime", name(tier)),
            });
        }
    }

    for (of, cleanup) in state.cleanups().filter(|(_, c)| !c.kept.is_empty()) {
        let paths: Vec<&str> = cleanup.kept.iter().map(|k| k.path.as_str()).collect();
        out.push(Alert {
            kind: AlertKind::CleanupKept,
            subject: of.into(),
            detail: format!("{}: {}", cleanup.host_id, paths.join(", ")),
        });
    }

    for repo in state.repos.values() {
        for (workflow, run) in &repo.branch_runs {
            if !run.conclusion.passes() {
                out.push(Alert {
                    kind: AlertKind::IntegrationRed,
                    subject: Subject::Repo {
                        repo: repo.repo.clone(),
                    },
                    detail: format!("{workflow} run {}", run.run_id),
                });
            }
        }
        out.extend(ruleset_mismatch(repo));
        if let Some(until) = repo.rate_limited_until.filter(|until| state.now < *until) {
            out.push(Alert {
                kind: AlertKind::GithubStale,
                subject: Subject::Repo {
                    repo: repo.repo.clone(),
                },
                detail: format!("rate limited until {}", until.0),
            });
        }
    }

    out
}
