//! The two investigators (flow 5 §5.3 and §7.3).
//!
//! One is of a task whose runs keep dying: one job each time a job of the task
//! reaches its relaunch cap. It says of each death whether the task or the
//! infrastructure caused it. Its job has no row and waits by itself. So nothing of
//! it reaches the brief, the backoff or the current job of the task that it looks
//! into (F5-J140).
//!
//! The other is of a pull request that its fix rounds left red. It is the run of a
//! row that `rounds::start` makes, so it waits, launches and ends as a fix round
//! does. Only [`red_result`] is of its own.

use super::attempts::{attested, refuse, refuse_unwanted};
use super::dispatch::job_created;
use super::{Batch, at, backoff_end, cancel_first, finished, release};
use crate::decision::{Bounded, WordList, Words};
use crate::event::EventBody;
use crate::knobs;
use crate::model::{
    Alert, AlertKind, Applied, BlockedReason, Cause, DeathsSubject, JobOutcome, JobState,
    KillReason, ReleaseCause, ResultRefusal, Subject, TaskKind, TaskState, Taskless, TasklessWork,
    TransitionCause, Work,
};
use crate::payload::{
    DeathsExcused, ExcusedDeath, Handoff, Investigated, InvestigationVerdict, Judged,
    JudgmentRecorded, PrHeadAttested, ResultApplied, TaskStateChanged,
};
use crate::result::{
    Investigation, RedVerdict, parse_investigator_result, parse_red_investigation,
};
use crate::state::{Attempt, Hold, Job, ReceivedResult, State, Task};
use crate::surgery::unstick_command;
use serde::Serialize;
use serde_json::Value;

/// The deaths that the job looks into. `None` for a job of another kind.
fn deaths_of(job: &Job) -> Option<&DeathsSubject> {
    job.own()?.0.work.deaths()
}

/// The investigators of the task, oldest first. A cancelled one gave no verdict
/// and never will, so it is as if it had not been.
fn investigators_of<'s>(
    state: &'s State,
    row: &Task,
) -> impl Iterator<Item = (&'s Job, &'s DeathsSubject)> {
    let task_id = row.task_id;
    state
        .jobs
        .values()
        .filter(|job| job.state != JobState::Cancelled)
        .filter_map(|job| Some((job, deaths_of(job)?)))
        .filter(move |(_, deaths)| deaths.task_id == task_id)
}

/// The cap that the row is blocked at, and the job that reached it.
fn cap_of<'s>(state: &'s State, row: &Task) -> Option<(DeathsSubject, &'s Job)> {
    let reason = BlockedReason::RelaunchCap;
    if row.state != (TaskState::Blocked { reason }) {
        return None;
    }
    let (job, last) = state.current_attempt(row)?;
    let subject = DeathsSubject {
        task_id: row.task_id,
        job_id: job.job_id,
        attempt: last.no,
    };
    (job.state == JobState::Failed).then_some((subject, job))
}

/// Why a row at its relaunch cap gets no new investigator now.
enum NoInvestigator<'s> {
    /// A person started a new run of the task, which waits for its launch.
    UnstickWaits,
    /// Somebody merged its pull request into another branch, and the task waits for
    /// a person. The alert on the pull request says so (F6-J186).
    MergedElsewhere,
    /// One is at work, or the end of an older one is under way.
    Active,
    /// One waits, and the config names no model for its tier. So it waits until a
    /// person changes that.
    NoModel(&'s Job),
    /// A run repairs the pull request of the task. A verdict could start the task
    /// beside it, on the same branch (F6-J160).
    BranchInUse,
    /// The one of this cap failed. Its own alert says so.
    Failed,
    /// The one of this cap did not put every death down to the infrastructure.
    Judged(&'s Job),
    /// The job had as many as it gets.
    Spent,
    /// The row looks into a red pull request, and no investigator gets one itself.
    IsOne,
}

/// Whether the row, which is at its cap, needs an investigator now. The rule, the
/// alert and what a person is told read this one answer, so that a task at its cap
/// never waits for nobody.
fn due<'s>(
    state: &'s State,
    row: &Task,
    cap: &DeathsSubject,
) -> Result<DeathsSubject, NoInvestigator<'s>> {
    if row.unstick.is_some() {
        return Err(NoInvestigator::UnstickWaits);
    }
    if row.kind == TaskKind::Investigator {
        return Err(NoInvestigator::IsOne);
    }
    if state.waits_after_merge_elsewhere(row) {
        return Err(NoInvestigator::MergedElsewhere);
    }
    if let Some(job) = active(state, row) {
        return Err(if lacks_a_model(state, job) {
            NoInvestigator::NoModel(job)
        } else {
            NoInvestigator::Active
        });
    }
    if state.live_fix_of(row).is_some() {
        return Err(NoInvestigator::BranchInUse);
    }
    if let Some((job, _)) = investigators_of(state, row).find(|(_, deaths)| *deaths == cap) {
        return Err(if job.state == JobState::Failed {
            NoInvestigator::Failed
        } else {
            NoInvestigator::Judged(job)
        });
    }
    let of_the_job = investigators_of(state, row).filter(|(_, deaths)| deaths.job_id == cap.job_id);
    if of_the_job.count() >= knobs::INVESTIGATORS_MAX {
        return Err(NoInvestigator::Spent);
    }
    Ok(*cap)
}

fn active<'s>(state: &'s State, row: &Task) -> Option<&'s Job> {
    let mut investigators = investigators_of(state, row).map(|(job, _)| job);
    investigators.find(|job| job.state == JobState::Active)
}

/// Whether the job waits for a launch that the config rules out. Its hold does not
/// say so: a STOP or a backoff can come first there.
fn lacks_a_model(state: &State, job: &Job) -> bool {
    let is_placed = job.attempts.last().is_some_and(|run| run.state.is_live());
    !is_placed && state.config.choices(job.tier).is_empty()
}

/// Creates the investigator of the first task at its cap that needs one. It
/// cannot repeat: from then on the job is active, or its end stands for this cap.
pub(crate) fn create(state: &State) -> Batch {
    let created = state.tasks.values().find_map(|row| {
        let (cap, _) = cap_of(state, row)?;
        let subject = due(state, row, &cap).ok()?;
        let work = TasklessWork::Investigator {
            subject,
            repo: row.repo.clone(),
        };
        let priority = Some(row.priority);
        Some(job_created(state, Work::Taskless(Taskless { work, priority })).1)
    });
    created.into_iter().collect()
}

/// Whether the job is an investigator whose task is not blocked at the cap any
/// more that it looks into, or waits there for a person because its pull request
/// was merged into another branch (F6-J186).
pub(super) fn is_moot(state: &State, job: &Job) -> bool {
    deaths_of(job).is_some_and(|deaths| {
        let row = state.tasks.get(&deaths.task_id);
        let cap = row
            .filter(|row| !state.waits_after_merge_elsewhere(row))
            .and_then(|row| cap_of(state, row));
        cap.is_none_or(|(cap, _)| cap != *deaths)
    })
}

/// Whether the job is an investigator whose verdict nobody waits for: it
/// [`is_moot`], a person started a new run of it, or a run repairs its pull
/// request. After the end of that run the cap gets a new one.
pub(super) fn is_over(state: &State, job: &Job) -> bool {
    let has_a_writer = |deaths: &DeathsSubject| {
        let row = state.tasks.get(&deaths.task_id);
        row.is_some_and(|row| row.unstick.is_some() || state.live_fix_of(row).is_some())
    };
    is_moot(state, job) || deaths_of(job).is_some_and(has_a_writer)
}

/// Cancels each investigator that is over.
pub(crate) fn cancel(state: &State) -> Batch {
    cancel_first(state, KillReason::Superseded, is_over)
}

/// Whether the row is blocked at its cap and an investigator can still send it
/// back to the queue. Then it may go on by itself, and needs nobody yet.
pub(super) fn may_send_back(state: &State, row: &Task) -> bool {
    let cap = cap_of(state, row);
    cap.is_some_and(|(cap, _)| {
        let due = due(state, row, &cap);
        matches!(due, Ok(_) | Err(NoInvestigator::Active))
    })
}

/// What the investigator of the cap found that the row is blocked at, when it did not
/// put every death down to the infrastructure.
pub(super) fn found_of_the_task<'s>(state: &'s State, row: &Task) -> Option<&'s JudgmentRecorded> {
    let (cap, _) = cap_of(state, row)?;
    let Err(NoInvestigator::Judged(by)) = due(state, row, &cap) else {
        return None;
    };
    verdict_of(state, by)
}

fn verdict_of<'s>(state: &'s State, by: &Job) -> Option<&'s JudgmentRecorded> {
    let mut newest = state.judgments.values().rev();
    newest.find(|judgment| judgment.job_id == by.job_id)
}

/// What holds the investigator of the row, while it waits for a launch.
pub(super) fn hold_of<'s>(state: &'s State, row: &Task) -> Option<&'s Hold> {
    active(state, row)?.own()?.1.held.as_ref()
}

/// Why the core refused the last result of the job, if it did. It can be all that
/// a person has to put right. The reason can repeat what the run wrote.
fn last_refusal(job: &Job) -> String {
    let reason = job.attempts.last().and_then(|run| run.refused.as_ref());
    reason.map_or_else(String::new, |reason| {
        format!(
            ". The last result of {} was refused: {}",
            job.job_id,
            in_quotes(reason)
        )
    })
}

/// What a person can do for a task that stays at its cap.
fn ways_out(row: &Task) -> String {
    let task_id = row.task_id;
    let too = row.fix_of.as_ref().map_or_else(String::new, |fix| {
        format!(" and every repair of {} by the core", fix.pr_ref())
    });
    format!(
        "{} starts a new run, which reads that reason. `core task drop {task_id} --reason <text>` \
         ends the task{too}",
        unstick_command(task_id)
    )
}

/// What an investigator that failed raises in place of a bare
/// `subject-job-failed`: `None` for a job of another kind.
pub(super) fn failure(state: &State, job: &Job, why: &str) -> Option<Alert> {
    let deaths = deaths_of(job)?;
    let row = state.tasks.get(&deaths.task_id)?;
    Some(Alert {
        kind: AlertKind::SubjectJobFailed,
        subject: Subject::Job { job_id: job.job_id },
        detail: format!(
            "nobody found out why the runs of {} in {} die, so it stays blocked{}. {}. {} failed \
             after {why}",
            row.task_id,
            deaths.job_id,
            state
                .jobs
                .get(&deaths.job_id)
                .map_or_else(String::new, last_refusal),
            ways_out(row),
            job.job_id
        ),
    })
}

/// Each task that stays at its relaunch cap until a person does something.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.tasks.values().filter_map(|row| {
        let (cap, job) = cap_of(state, row)?;
        let why = match due(state, row, &cap) {
            Ok(_)
            | Err(
                NoInvestigator::UnstickWaits
                | NoInvestigator::MergedElsewhere
                | NoInvestigator::Active
                | NoInvestigator::BranchInUse
                | NoInvestigator::Failed,
            ) => return None,
            Err(NoInvestigator::NoModel(by)) => {
                format!(
                    "its investigator waits: `tiers.{}` names no runtime{}",
                    super::name(by.tier),
                    last_refusal(job)
                )
            }
            Err(NoInvestigator::Judged(by)) => {
                let verdict = verdict_of(state, by)?;
                let id = verdict.judgment_id;
                format!(
                    "{id} does not put every one of them down to the infrastructure. The words of \
                     the run that looked into it: {}. `core judgment show {id}` prints what it says \
                     of each death",
                    in_quotes(verdict.judged.reason())
                )
            }
            Err(NoInvestigator::Spent) => {
                format!(
                    "a job gets at most {} investigators, so nobody looks into these{}",
                    knobs::INVESTIGATORS_MAX,
                    last_refusal(job)
                )
            }
            Err(NoInvestigator::IsOne) => {
                format!(
                    "it looks into a red pull request itself, so nobody looks into these{}",
                    last_refusal(job)
                )
            }
        };
        Some(Alert {
            kind: AlertKind::RelaunchCap,
            subject: Subject::Task {
                task_id: row.task_id,
            },
            detail: format!(
                "{}: {} counted deaths, and {why}. {}",
                job.job_id,
                job.counted_deaths,
                ways_out(row)
            ),
        })
    })
}

/// The words of a run in a sentence of the core. They hold no line end, no quote
/// that ends them, and no command between backticks.
pub(super) fn in_quotes(text: &str) -> String {
    format!("{text:?}").replace('`', "\\u{60}")
}

/// Ends the job with its verdict. The task goes back to the queue only when the
/// infrastructure caused every death that counts. A verdict that nobody waits for
/// changes nothing, and a bad one is refused, which counts.
pub(super) fn result(
    state: &State,
    subject: &DeathsSubject,
    job: &Job,
    attempt: &Attempt,
    payload: &Value,
) -> Batch {
    let row = state.tasks.get(&subject.task_id);
    let of_the_cap = row.and_then(|row| Some((row, cap_of(state, row)?.1)));
    let Some((row, dead)) = of_the_cap.filter(|_| !is_over(state, job)) else {
        let reason = "nobody waits for this verdict any more".to_owned();
        return refuse_unwanted(state, job, attempt, reason);
    };
    let found = match found(dead, payload) {
        Ok(found) => found,
        Err(reason) => return refuse(state, job, attempt, ResultRefusal::Schema, reason),
    };
    let cause = found.cause;
    let verdict = if cause.is_some() {
        InvestigationVerdict::Infrastructure
    } else {
        InvestigationVerdict::Task
    };
    let judgment_id = state.next_judgment_id();
    let mut out = vec![
        EventBody::ResultApplied(ResultApplied {
            at: at(job, attempt),
            outcome: Applied::Investigator,
        }),
        EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id,
            job_id: job.job_id,
            judged: Judged::Investigation {
                subject: Investigated::Deaths {
                    task_id: subject.task_id,
                    job_id: subject.job_id,
                },
                verdict,
                handoff: None,
                evidence: found.evidence,
                reason: found.reason,
            },
        }),
    ];
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    if let Some(cause) = cause {
        out.push(EventBody::DeathsExcused(DeathsExcused {
            task_id: subject.task_id,
            job_id: subject.job_id,
            judgment_id,
            excused: found.excused,
        }));
        // The core counts no death with a known reset time, so none is lost here.
        let not_before = backoff_end(state, cause, None, row.backoff_step, row.task_id.0);
        out.push(EventBody::TaskStateChanged(TaskStateChanged {
            task_id: row.task_id,
            from: row.state.clone(),
            to: TaskState::Queued { not_before },
            cause: TransitionCause::Investigated,
        }));
    }
    out
}

/// What an investigator found, as the record keeps it.
struct Found {
    excused: Vec<ExcusedDeath>,
    /// What the task waits for, when each death that counts is excused.
    cause: Option<Cause>,
    evidence: WordList,
    reason: Words,
}

fn found(dead: &Job, payload: &Value) -> Result<Found, String> {
    let counted: Vec<u32> = dead.counted().map(|attempt| attempt.no).collect();
    let Investigation { deaths, root_cause } = parse_investigator_result(payload, &counted)?;
    let excused = deaths.iter().filter_map(|death| {
        Some(ExcusedDeath {
            attempt: death.attempt,
            cause: death.infrastructure?,
        })
    });
    let excused: Vec<ExcusedDeath> = excused.collect();
    // The only cause with a timer goes first.
    let network = excused.iter().find(|death| death.cause == Cause::Network);
    let waits_for = network.or_else(|| excused.first()).map(|death| death.cause);
    let cause = waits_for.filter(|_| excused.len() == counted.len());
    let evidence = deaths.iter().map(|death| {
        let class = death
            .infrastructure
            .map_or_else(|| "task".to_owned(), super::name);
        format!(
            "{}/{}, {class}: {}",
            dead.job_id, death.attempt, death.evidence
        )
    });
    Ok(Found {
        excused,
        cause,
        evidence: bounded("the evidence of all deaths together", evidence.collect())?,
        reason: bounded("root_cause", root_cause)?,
    })
}

fn bounded<T: Serialize, const MAX: usize>(
    what: &str,
    value: T,
) -> Result<Bounded<T, MAX>, String> {
    Bounded::new(value).map_err(|long| format!("{what}: {long}"))
}

/// Applies the result of the investigator of a red pull request, or refuses it,
/// which counts. The row stays `running` until the pull request merges or another
/// row writes its branch, as a fix row does. What comes next is for `rounds::due`.
///
/// It names the head of the branch, whether it pushed or not, and speaks for that head
/// in two cases: it says that it pushed it, or it is the one that the row began with.
/// Any other head is a push of somebody else, or a try that the run does not stand
/// for. Nothing arms or repairs that one before a person looked (F5-J156).
pub(super) fn red_result(
    state: &State,
    row: &Task,
    job: &Job,
    attempt: &Attempt,
    received: &ReceivedResult,
) -> Batch {
    let refuse = |refusal, reason| refuse(state, job, attempt, refusal, reason);
    let Some(fix) = &row.fix_of else {
        let reason = format!("{} looks into no pull request", row.task_id);
        return refuse(ResultRefusal::Schema, reason);
    };
    let found = match parse_red_investigation(&received.payload) {
        Ok(found) => found,
        Err(reason) => return refuse(ResultRefusal::Schema, reason),
    };
    if let Err(reason) = attested(row, received, &found.branch) {
        return refuse(ResultRefusal::UnattestedHead, reason);
    }
    let head_sha = found.branch.head_sha;
    let (verdict, handoff, evidence) = match found.verdict {
        RedVerdict::Plan { steps, handoff } => (InvestigationVerdict::Plan, Some(handoff), steps),
        RedVerdict::NeedsRedesign { question } => {
            (InvestigationVerdict::NeedsRedesign, None, vec![question])
        }
    };
    if handoff == Some(Handoff::Itself) && head_sha == fix.head_sha {
        let reason = format!(
            "the hand-off is self, and the head of {} did not move",
            row.branch()
        );
        return refuse(ResultRefusal::UnmovedHead, reason);
    }
    let words = bounded("the plan", evidence).and_then(|evidence: WordList| {
        let reason: Words = bounded("root_cause", found.root_cause)?;
        Ok((evidence, reason))
    });
    let (evidence, reason) = match words {
        Ok(words) => words,
        Err(reason) => return refuse(ResultRefusal::Schema, reason),
    };
    let at = at(job, attempt);
    let mut out = vec![
        EventBody::ResultApplied(ResultApplied {
            at,
            outcome: Applied::RedInvestigator,
        }),
        EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id: state.next_judgment_id(),
            job_id: job.job_id,
            judged: Judged::Investigation {
                subject: Investigated::Red {
                    task_id: fix.task_id,
                    repo: fix.repo.clone(),
                    pr: fix.pr,
                    head_sha: fix.head_sha.clone(),
                },
                verdict,
                handoff,
                evidence,
                reason,
            },
        }),
    ];
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(finished(job, JobOutcome::Succeeded));
    if handoff == Some(Handoff::Itself) || head_sha == fix.head_sha {
        out.push(EventBody::PrHeadAttested(PrHeadAttested {
            pr: fix.pr_ref(),
            head_sha,
            at,
        }));
    }
    out
}
