//! What the core decides about an attempt's own stream: rejects, results,
//! deaths, hung runs, limits and tokens (flow 5 §5, §7, §3.9).

use super::dispatch::token_scope;
use super::raise::Asked;
use super::{
    Batch, at, death, death_that, drafts, finished, fixer, investigator, judges, landing, name,
    release, research, reviews, stopped, subject_job_failed, undo,
};
use crate::event::EventBody;
use crate::ids::{DecisionId, PrRef, TaskId, Timestamp};
use crate::knobs;
use crate::model::{
    Alert, AlertKind, Applied, AttestedBy, BlockedReason, Cause, CloseReason, DirectiveKind, Edge,
    Effect, HostState, JobOutcome, KillReason, LandingState, LimitSource, RejectReason,
    ReleaseCause, ResultRefusal, ReviewSubject, ReviewVerdict, StopScope, Subject, TaskKind,
    TaskSource, TaskState, TasklessWork, TransitionCause,
};
use crate::payload::{
    Answer, AttemptKillOrdered, BranchReadOrdered, BriefUpdateRefused, DirectiveIssued, Evidence,
    JobFinished, Judged, JudgmentRecorded, PrOpenRequested, ResultApplied, ResultRefused,
    TaskCreated, TaskStateChanged, TokenMintOrdered, TokenRevokeOrdered, UsageLimitHit,
};
use crate::result::{
    BranchClaim, FollowUp, Hold, Outcome, WorkerResult, parse_review_result, parse_worker_result,
};
use crate::state::{
    Attempt, AttemptState, DeathReport, Handover, Job, Leftover, Owner, ReceivedResult, State, Task,
};
use serde_json::Value;

pub(crate) fn brief_refusals(state: &State) -> Batch {
    state
        .brief_refusals
        .first()
        .map(|refusal| {
            EventBody::BriefUpdateRefused(BriefUpdateRefused {
                at: refusal.at,
                brief_key: refusal.brief_key.clone(),
                request_id: refusal.request_id.clone(),
                errors: refusal.errors.clone(),
            })
        })
        .into_iter()
        .collect()
}

/// J103: on the first typed limit signal of an attempt the pool enters
/// `stop` until the reset time and the run, which would wait on the limit,
/// is killed. J126: a signal with no reset time kills the run too. J132:
/// the pool then stops when that kill's death is classified.
pub(crate) fn limit_signals(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let Some(limit) = &attempt.limit else {
            continue;
        };
        let mut out = Vec::new();
        let unrecorded = attempt.pool.as_ref().filter(|_| !limit.hit_recorded);
        if let (Some(pool), Some(reset_at)) = (unrecorded, limit.reset_at) {
            out.push(EventBody::UsageLimitHit(UsageLimitHit {
                pool: pool.clone(),
                reset_at,
                source: LimitSource::Runtime,
                at: at(job, attempt),
            }));
        }
        if !attempt.is_ending() {
            out.push(EventBody::AttemptKillOrdered(AttemptKillOrdered {
                at: at(job, attempt),
                host_id: attempt.host_id.clone(),
                reason: KillReason::UsageLimit,
            }));
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

fn host_rejected(job: &Job, attempt: &Attempt, reason: RejectReason) -> EventBody {
    EventBody::AlertRaised(Alert {
        kind: AlertKind::HostRejected,
        subject: Subject::Host {
            host_id: attempt.host_id.clone(),
        },
        detail: format!("{}: {}", at(job, attempt), name(reason)),
    })
}

/// J81: a `Reject` is not a death. The reservation is released, an alert is
/// raised, and the job is placed again on the next tick.
///
/// A job without a task has no row to requeue. Its delay is set when its
/// `attempt.rejected` is folded, and the released reservation marks the
/// reject as handled. The fifth reject in a row that counts fails it (F5-J42).
pub(crate) fn rejects(state: &State) -> Batch {
    for task in state
        .tasks
        .values()
        .filter(|t| t.state == TaskState::Running)
    {
        let Some((job, attempt)) = state.current_attempt(task) else {
            continue;
        };
        let AttemptState::Rejected { reason } = attempt.state else {
            continue;
        };
        let mut out: Batch = release(job, attempt, ReleaseCause::Rejected)
            .into_iter()
            .collect();
        out.push(host_rejected(job, attempt, reason));
        out.push(EventBody::TaskStateChanged(TaskStateChanged {
            task_id: task.task_id,
            from: TaskState::Running,
            to: TaskState::Queued {
                not_before: Some(state.now + knobs::TICK),
            },
            cause: TransitionCause::Rejected,
        }));
        if reviews::is_cancelled(state, job) {
            out.push(finished(job, JobOutcome::Cancelled));
        }
        return out;
    }
    state
        .jobs
        .values()
        .find_map(|job| {
            let Owner::Own { wait, .. } = &job.owner else {
                return None;
            };
            let attempt = job.attempts.last()?;
            let AttemptState::Rejected { reason } = attempt.state else {
                return None;
            };
            let released = release(job, attempt, ReleaseCause::Rejected)?;
            let mut out = vec![released, host_rejected(job, attempt, reason)];
            if reviews::is_cancelled(state, job) {
                out.push(finished(job, JobOutcome::Cancelled));
            } else if wait.rejects >= knobs::REJECTS_MAX {
                let why = format!(
                    "{} rejects in a row that count, the last {}",
                    wait.rejects,
                    name(reason)
                );
                out.extend(subject_job_failed(state, job, why));
            }
            Some(out)
        })
        .unwrap_or_default()
}

/// Applies or refuses a received result (flow 5 §5). A result only
/// proposes: the core applies it after its own checks. A result that comes
/// after the attempt's death was reported is recorded and not applied
/// (F5-J49). One of an attempt that is not `running` yet is applied: the
/// start deadline and every rule of a `Register` leave an attempt with a
/// result alone (J111), so nothing else would end it.
///
/// The payload is parsed here, as the result of the job's kind, so each
/// kind's result reaches only that kind's rule.
pub(crate) fn results(state: &State) -> Batch {
    state
        .live_attempts()
        .filter(|(_, attempt)| attempt.death_report.is_none())
        .find_map(|(job, attempt)| {
            let received = attempt.result.as_ref()?;
            let payload = &received.payload;
            let refuse_schema = |reason| refuse(state, job, attempt, ResultRefusal::Schema, reason);
            let decided = match &job.owner {
                Owner::Task {
                    kind: TaskKind::Worker,
                    task_id,
                    ..
                } => {
                    let task = state.tasks.get(task_id)?;
                    match parse_worker_result(payload) {
                        Ok(result) => apply_worker(state, task, job, attempt, received, &result),
                        Err(reason) => refuse_schema(reason),
                    }
                }
                Owner::Task {
                    kind: TaskKind::Fixer,
                    task_id,
                    ..
                } => fixer::result(state, state.tasks.get(task_id)?, job, attempt, received),
                Owner::Task {
                    kind: TaskKind::Research,
                    task_id,
                    ..
                } => research::result(state, state.tasks.get(task_id)?, job, attempt, received),
                Owner::Task {
                    kind: TaskKind::Investigator,
                    task_id,
                    ..
                } => {
                    let row = state.tasks.get(task_id)?;
                    investigator::red_result(state, row, job, attempt, received)
                }
                Owner::Own { job: taskless, .. } => match &taskless.work {
                    TasklessWork::Review { subject } => {
                        match read_review(state, subject, payload) {
                            Ok(review) => apply_review(state, subject, job, attempt, review),
                            Err(reason) => refuse_schema(reason),
                        }
                    }
                    TasklessWork::DecisionDrafter { .. } => {
                        drafts::result(state, job, attempt, payload)
                    }
                    TasklessWork::Judge { .. } => judges::result(state, job, attempt, payload),
                    TasklessWork::Investigator { subject, .. } => {
                        investigator::result(state, subject, job, attempt, payload)
                    }
                },
            };
            // One that waits for the read of its branch holds up no other.
            Some(decided).filter(|decided| !decided.is_empty())
        })
        .unwrap_or_default()
}

/// Refuses a result: the attempt dies `invalid-result`, which counts
/// (refusal 7).
pub(super) fn refuse(
    state: &State,
    job: &Job,
    attempt: &Attempt,
    refusal: ResultRefusal,
    reason: String,
) -> Batch {
    let counts = Cause::InvalidResult.counts();
    refuse_that(counts, state, job, attempt, refusal, reason)
}

fn refuse_that(
    counts: bool,
    state: &State,
    job: &Job,
    attempt: &Attempt,
    refusal: ResultRefusal,
    reason: String,
) -> Batch {
    let mut died = death_that(
        counts,
        state,
        job,
        attempt,
        Cause::InvalidResult,
        AttestedBy::Core,
        None,
    );
    // A person who sees that the job gave up also sees what to put right.
    for decision in &mut died {
        if let EventBody::AlertRaised(alert) = decision {
            alert.detail = format!("{}, the last one: {reason}", alert.detail);
        }
    }
    let mut out = vec![EventBody::ResultRefused(ResultRefused {
        at: at(job, attempt),
        refusal,
        reason,
    })];
    out.extend(died);
    out
}

/// Refuses the result of a job that nobody waits for: it ends, and no run writes
/// the result again (F2-J75).
pub(super) fn refuse_unwanted(
    state: &State,
    job: &Job,
    attempt: &Attempt,
    reason: String,
) -> Batch {
    let mut out = vec![EventBody::ResultRefused(ResultRefused {
        at: at(job, attempt),
        refusal: ResultRefusal::Schema,
        reason,
    })];
    let (cause, by) = (Cause::Cancelled, AttestedBy::Core);
    out.extend(death(state, job, attempt, cause, by, None));
    out
}

/// A review result that passed every check of flow 5 §5.6.
struct Review {
    verdict: ReviewVerdict,
    evidence: Vec<Evidence>,
    previous: Vec<Answer>,
    summary: String,
}

/// The last verdict of a PR cannot change while a review of it runs, since a
/// PR has one active review (F6-J25). So this is the verdict that the run read.
fn read_review(state: &State, subject: &ReviewSubject, payload: &Value) -> Result<Review, String> {
    let result = parse_review_result(payload)?;
    let (verdict, summary) = (result.verdict, result.summary.clone());
    let (evidence, previous) = result.held_to(state.last_verdict(subject))?;
    Ok(Review {
        verdict,
        evidence,
        previous,
        summary,
    })
}

/// A review result ends its job, and its verdict is recorded.
/// `reviews::statuses` posts it, and nothing here touches a task.
///
/// The record names the head the job was created for. A result has no field
/// for one, so it cannot speak for another. A head that has a verdict gets
/// no second one: the first stands (F2-J25).
fn apply_review(
    state: &State,
    subject: &ReviewSubject,
    job: &Job,
    attempt: &Attempt,
    review: Review,
) -> Batch {
    let mut out = vec![EventBody::ResultApplied(ResultApplied {
        at: at(job, attempt),
        outcome: Applied::Review {
            verdict: review.verdict,
        },
    })];
    if state.verdict_on(subject).is_none() {
        out.push(EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id: state.next_judgment_id(),
            job_id: job.job_id,
            judged: Judged::Review {
                subject: subject.clone(),
                verdict: review.verdict,
                evidence: review.evidence,
                previous: review.previous,
                reason: review.summary,
            },
        }));
    }
    out.extend(release(job, attempt, ReleaseCause::Ended));
    out.push(EventBody::JobFinished(JobFinished {
        job_id: job.job_id,
        outcome: JobOutcome::Succeeded,
    }));
    out
}

/// F5-J105: no cap ends a job that hands over again and again, because none of
/// its runs failed. So a person is told, once for each job. `received` is the
/// result of the run that hands over now.
pub(super) fn fifth_handover(
    task: &Task,
    job: &Job,
    received: &ReceivedResult,
) -> Option<EventBody> {
    let handed_over = |attempt: &&Attempt| {
        let cause = Cause::Checkpoint;
        let counted = false;
        attempt.state == AttemptState::Dead { cause, counted }
    };
    if job.attempts.iter().filter(handed_over).count() + 1 != knobs::HANDOVER_ALERT {
        return None;
    }
    // The run after the first handover started from the branch as that one
    // left it.
    let mut since = job.attempts.iter().skip_while(|a| !handed_over(a)).skip(1);
    let from = since.find_map(|attempt| attempt.run.as_ref());
    let task_id = task.task_id;
    let branch = task.branch();
    let what = match &received.attestation {
        Some(read) if from.is_some_and(|run| run.base_sha == read.remote_head_sha) => {
            format!("the branch {branch} has not moved since the first of them")
        }
        Some(_) => format!("the branch {branch} has moved since the first of them"),
        None if received.left == Leftover::Nothing => format!("the branch {branch} is not pushed"),
        None => {
            format!("whether the branch {branch} has moved since the first of them is not known")
        }
    };
    let (scope, others, end) = if let Some(fix) = &task.fix_of {
        let no_more = format!("ends the automatic repairs of {}", fix.pr_ref());
        (StopScope::Repairs, "every other repair", no_more)
    } else {
        let class = StopScope::TaskClass(task.class());
        (class, "the other tasks of its class", "is final".to_owned())
    };
    let scope = shell_word(&scope.to_string());
    let way_out = format!(
        "To step in, hold {task_id} back with `core stop set --scope {scope} --until <time> \
         --reason <text>`, which holds {others} too, and wait until its run ends. Then push the \
         help to {branch}: the next run starts from the remote head of that branch. Or give the \
         task up with `core task drop {task_id} --reason <text>`, which {end}. After either one, \
         clear the STOP with `core stop clear --scope {scope}`"
    );
    Some(EventBody::AlertRaised(Alert {
        kind: AlertKind::Handovers,
        subject: Subject::Task { task_id },
        detail: format!(
            "{} runs of {} handed over, and {what}. No number of handovers ends a job. {way_out}",
            knobs::HANDOVER_ALERT,
            job.job_id
        ),
    }))
}

/// `text` as one word of a shell, which expands nothing in it. For a command
/// that a person pastes, with a value that a run can choose.
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[expect(
    clippy::too_many_lines,
    reason = "one match over every worker outcome, each arm beside its refusals"
)]
fn apply_worker(
    state: &State,
    task: &Task,
    job: &Job,
    attempt: &Attempt,
    received: &ReceivedResult,
    result: &WorkerResult,
) -> Batch {
    let at = at(job, attempt);
    let refuse = |refusal, reason: String| refuse(state, job, attempt, refusal, reason);
    let known = |id: &TaskId| state.tasks.contains_key(id);
    if let Some(reason) = unknown_dep(state, &result.follow_ups) {
        return refuse(ResultRefusal::UnknownTask, reason);
    }
    let asked = Asked {
        questions: &result.questions,
        needs_decision: match &result.outcome {
            Outcome::FinishNeedsDecision { decision } => Some(decision),
            Outcome::Finish { .. } | Outcome::Checkpoint | Outcome::Hold(_) => None,
        },
        follow_ups: &result.follow_ups,
    };
    let raised = match asked.raise(state, task, attempt, at) {
        Ok(raised) => raised,
        Err(why) => return refuse_that(why.counts, state, job, attempt, why.refusal, why.reason),
    };

    let applied = EventBody::ResultApplied(ResultApplied {
        at,
        outcome: Applied::Worker {
            outcome: result.outcome.kind(),
        },
    });
    let transition = |to, cause| {
        EventBody::TaskStateChanged(TaskStateChanged {
            task_id: task.task_id,
            from: task.state.clone(),
            to,
            cause,
        })
    };
    let follow_ups = follow_up_rows(state, task, task, &result.follow_ups, &raised.needs);
    let next_id = TaskId(state.next_task_id().0 + follow_ups.len() as u64);

    let mut out = vec![applied];
    if result.outcome != Outcome::Checkpoint {
        out.extend(release(job, attempt, ReleaseCause::Ended));
        out.push(EventBody::JobFinished(JobFinished {
            job_id: job.job_id,
            outcome: JobOutcome::Succeeded,
        }));
    }
    out.extend(raised.events);
    let last = match &result.outcome {
        // A planned death: the job goes on with a fresh attempt from the brief.
        Outcome::Checkpoint => {
            out.extend(follow_ups);
            out.extend(death(
                state,
                job,
                attempt,
                Cause::Checkpoint,
                AttestedBy::Result,
                None,
            ));
            out.extend(fifth_handover(task, job, received));
            return out;
        }
        Outcome::Finish {
            branch: Some(claim),
        } => {
            if let Err(reason) = attested(task, received, claim) {
                return refuse(ResultRefusal::UnattestedHead, reason);
            }
            Some(EventBody::PrOpenRequested(PrOpenRequested {
                task_id: task.task_id,
                at,
                repo: task.repo.clone(),
                branch: claim.name.clone(),
                head_sha: claim.head_sha.clone(),
            }))
        }
        // A `finish` that names no branch speaks for the head it started from
        // (F5-J60). A branch that moved while it ran holds a push that this
        // result does not name, its own or another run's, and no rule would
        // ever land or report that head.
        //
        // A row with no open PR closes on such a result, so the core first
        // makes sure that the branch holds no work that would stay there
        // (F5-J83).
        Outcome::Finish { branch: None } => {
            let merged = |pr: &PrRef| {
                state
                    .landing(pr)
                    .is_some_and(|landing| landing.state == LandingState::Merged)
            };
            let has_open_pr = state.is_to_open(task) || !task.prs.iter().all(merged);
            let spoken_for = attempt.unmoved_head();
            let read = received.attestation.as_ref().map(|a| &a.remote_head_sha);
            let moved_to = read.filter(|_| spoken_for.is_none());
            let base = state.repos.get(&task.repo).map(|r| &r.integration_branch);
            let merged_at = |head: &String| {
                task.prs
                    .iter()
                    .filter(|pr| merged(pr))
                    .filter_map(|pr| state.landing(pr)?.observation.as_ref())
                    .any(|seen| seen.head_sha == *head && Some(&seen.base) == base)
            };
            let has_work = match received.left {
                _ if has_open_pr => true,
                // The daemon saw a push of moments ago. GitHub may not show
                // it yet, so its answer could only lose it. A merge at that
                // very head took it in.
                Leftover::Unread if let Some(head) = moved_to => !merged_at(head),
                Leftover::Unread => {
                    return vec![EventBody::BranchReadOrdered(BranchReadOrdered {
                        task_id: task.task_id,
                        at,
                        repo: task.repo.clone(),
                        branch: task.branch(),
                    })];
                }
                Leftover::Ordered => {
                    let read = Effect::ReadBranch {
                        task_id: task.task_id,
                        at,
                    };
                    let failing = state.failing(&read);
                    let Some(given_up) = failing.filter(|failing| failing.is_given_up()) else {
                        return Vec::new();
                    };
                    // Nobody will answer, and a result that waits for good
                    // would keep its place on the host.
                    return refuse(
                        ResultRefusal::UnattestedHead,
                        format!(
                            "result names no branch, and GitHub does not say what is on {}: {}",
                            task.branch(),
                            given_up.reason
                        ),
                    );
                }
                // The branch can be gone since the merge, and the run then
                // started without that work.
                Leftover::MergedElsewhere => {
                    let merged = state.merged_elsewhere(task).filter_map(|record| {
                        let base = &record.observation.as_ref()?.base;
                        Some(format!("{} into {base}", record.pr))
                    });
                    let merged: Vec<String> = merged.collect();
                    return refuse(
                        ResultRefusal::UnattestedHead,
                        format!(
                            "result names no branch, and {} does not have what was merged into \
                             another branch: {}",
                            base.map_or("the integration branch", String::as_str),
                            merged.join(", ")
                        ),
                    );
                }
                Leftover::Nothing => false,
                Leftover::Commits => true,
            };
            if has_work && spoken_for.is_none() {
                let started = attempt.run.as_ref().map_or("nothing", |run| &run.base_sha);
                let by = if received.left == Leftover::Commits {
                    "GitHub has"
                } else {
                    "the daemon attested"
                };
                let seen = received.attestation.as_ref().map_or_else(
                    || "nothing".to_owned(),
                    |a| format!("{} at {}", a.branch, a.remote_head_sha),
                );
                return refuse(
                    ResultRefusal::UnattestedHead,
                    format!(
                        "result names no branch, the attempt started from {started}, {by} {seen}"
                    ),
                );
            }
            match spoken_for.filter(|_| has_work && !has_open_pr) {
                Some(head_sha) => Some(EventBody::PrOpenRequested(PrOpenRequested {
                    task_id: task.task_id,
                    at,
                    repo: task.repo.clone(),
                    branch: task.branch(),
                    head_sha: head_sha.to_owned(),
                })),
                // A finish alone never closes a row that has a PR (flow 6
                // refusal 6).
                None => (task.prs.is_empty() && !has_open_pr).then(|| {
                    transition(
                        TaskState::Done { finished_by: None },
                        TransitionCause::Finish,
                    )
                }),
            }
        }
        Outcome::Hold(Hold::NotReproducible { check }) => Some(transition(
            TaskState::Blocked {
                reason: BlockedReason::NotReproducible {
                    check: check.clone(),
                },
            },
            TransitionCause::Hold,
        )),
        Outcome::Hold(Hold::Duplicate { of_task }) => {
            if !known(of_task) || *of_task == task.task_id {
                return refuse(
                    ResultRefusal::UnknownTask,
                    format!("duplicate of {of_task}, which is not another task"),
                );
            }
            if let Some(why) = state.keeps_the_undo(task.task_id) {
                let what = format!("duplicate of {of_task}: {why}");
                return refuse(ResultRefusal::UnknownTask, what);
            }
            // Nobody would do the work of the row once that of the old option is undone.
            let followed_by = state.followed_by(*of_task);
            let is_old = |task_id: &TaskId| state.replaced_in_words(*task_id).is_some();
            let why = if followed_by.iter().any(is_old) {
                let gone = state.gone_with_an_option(*of_task);
                Some(format!("{gone}, so its work does not stay"))
            } else {
                let is_its_own = followed_by.contains(&task.task_id);
                is_its_own.then(|| format!("ended because {} does its work", task.task_id))
            };
            if let Some(why) = why {
                return refuse(
                    ResultRefusal::UnknownTask,
                    format!("duplicate of {of_task}, which {why}"),
                );
            }
            Some(transition(
                TaskState::Blocked {
                    reason: BlockedReason::Duplicate { of: *of_task },
                },
                TransitionCause::Hold,
            ))
        }
        Outcome::FinishNeedsDecision { .. } => {
            // Q1: a follow-up carries the context and waits on the decision;
            // the original closes `done`, finished by it.
            out.extend(follow_ups.iter().cloned());
            // The new row has a branch of its own, so its text says where
            // the work of this one is.
            let is_or_may_be = match (&received.attestation, received.left) {
                (Some(_), _) => Some("is"),
                (None, Leftover::Nothing) => None,
                (None, _) => Some("may be"),
            };
            let so_far = is_or_may_be.map_or_else(String::new, |is| {
                let (task_id, branch) = (task.task_id, task.branch());
                format!(
                    "\n\nThe work of {task_id} so far {is} on the branch `{branch}`. \
                     `git merge origin/{branch}` brings it into yours."
                )
            });
            out.push(EventBody::TaskCreated(TaskCreated {
                task_id: next_id,
                repo: task.repo.clone(),
                title: task.title.clone(),
                text: format!("{}{so_far}", task.text),
                kind: task.kind,
                goal: state.open_goal(task),
                priority: task.priority,
                footprint: task.footprint.clone(),
                required_tags: task.required_tags.clone(),
                deps: Vec::new(),
                needs: once_each(task.needs.iter().chain(&raised.needs_decision)),
                source: TaskSource::NeedsDecision {
                    parent: task.task_id,
                },
                fix_of: None,
                rulings: once_each(task.rulings.iter().chain(&task.ran_with)),
                covers: Vec::new(),
                fault_of: task.fault_of,
            }));
            out.push(transition(
                TaskState::Done {
                    finished_by: Some(next_id),
                },
                TransitionCause::FinishedBy,
            ));
            out.extend(landing::closes(state, task, CloseReason::FinishedBy));
            return out;
        }
    };
    out.extend(follow_ups);
    out.extend(last);
    out
}

/// Whether the daemon read the branch of `task` at the head that the result
/// names, or why the result is refused. The sha comes from the daemon's read
/// of the remote, never from the payload's word alone (§3.7).
pub(super) fn attested(
    task: &Task,
    received: &ReceivedResult,
    claim: &BranchClaim,
) -> Result<(), String> {
    let read = received.attestation.as_ref();
    let is_the_claim = read.is_some_and(|a| {
        a.remote_head_sha == claim.head_sha
            && a.repo == task.repo
            && a.branch == task.branch()
            && claim.name == task.branch()
    });
    if is_the_claim {
        return Ok(());
    }
    let seen = read.map_or_else(
        || "nothing".to_owned(),
        |a| format!("{} at {}", a.branch, a.remote_head_sha),
    );
    Err(format!(
        "result names {} at {}, the daemon attested {seen}",
        claim.name, claim.head_sha
    ))
}

/// The refusal of the first dependency of `entries` that is no task.
pub(super) fn unknown_dep(state: &State, entries: &[FollowUp]) -> Option<String> {
    let mut deps = entries.iter().flat_map(|entry| &entry.deps);
    let dep = deps.find(|dep| !state.tasks.contains_key(dep))?;
    Some(format!("follow-up dep {dep} is not a task"))
}

/// One row per entry of the `follow_ups` in a result of `parent`, with the
/// priority and the goal of `inherited`: the parent (J10), or for a fix row the
/// row that it repairs the pull request of (F5-J124).
pub(super) fn follow_up_rows(
    state: &State,
    parent: &Task,
    inherited: &Task,
    entries: &[FollowUp],
    needs: &[Vec<DecisionId>],
) -> Batch {
    let first = state.next_task_id().0;
    let followed = inherited.rulings.iter().chain(&inherited.ran_with);
    let rulings = once_each(followed.chain(&parent.ran_with));
    let undoes = state.undoes(parent.task_id);
    let leave_nothing = undoes.map_or_else(String::new, |old| undo::leave_nothing(state, old));
    entries
        .iter()
        .zip(needs)
        .zip(first..)
        .map(|((entry, needs), number)| {
            EventBody::TaskCreated(TaskCreated {
                task_id: TaskId(number),
                repo: parent.repo.clone(),
                title: entry.name.clone(),
                text: format!("{}{leave_nothing}", entry.text),
                kind: TaskKind::Worker,
                goal: state.open_goal(inherited),
                priority: inherited.priority,
                footprint: entry.footprint.normalised(),
                required_tags: entry.required_tags.clone(),
                deps: entry.deps.iter().copied().map(Edge::done).collect(),
                needs: once_each(inherited.needs.iter().chain(needs)),
                source: TaskSource::FollowUp {
                    parent: parent.task_id,
                },
                fix_of: None,
                rulings: rulings.clone(),
                covers: Vec::new(),
                fault_of: inherited.fault_of,
            })
        })
        .collect()
}

/// The items in their order, each of them once.
pub(super) fn once_each<'a, T: Clone + PartialEq + 'a>(
    items: impl Iterator<Item = &'a T>,
) -> Vec<T> {
    items.fold(Vec::new(), |mut kept, item| {
        if !kept.contains(item) {
            kept.push(item.clone());
        }
        kept
    })
}

/// Classifies a reported death (flow 5 §7.1–7.2). An `unknown` death of a
/// subscription job waits for the usage-feed check before it is classified.
pub(crate) fn deaths(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let Some(report) = &attempt.death_report else {
            continue;
        };
        let Some(verdict) = classify(state, attempt, report) else {
            continue;
        };
        let mut out = limit_hit(job, attempt, &verdict);
        out.extend(death(
            state,
            job,
            attempt,
            verdict.cause,
            verdict.attested_by,
            verdict.reset_at,
        ));
        return out;
    }
    Vec::new()
}

/// The `usage.limit_hit` of a verdict that puts the pool in `stop`.
fn limit_hit(job: &Job, attempt: &Attempt, verdict: &Verdict) -> Batch {
    let (Some(pool), Some(reset_at), Some(source)) =
        (&attempt.pool, verdict.reset_at, verdict.limit_hit)
    else {
        return Vec::new();
    };
    vec![EventBody::UsageLimitHit(UsageLimitHit {
        pool: pool.clone(),
        reset_at,
        source,
        at: at(job, attempt),
    })]
}

struct Verdict {
    cause: Cause,
    attested_by: AttestedBy,
    reset_at: Option<Timestamp>,
    /// Set when this verdict is what puts the pool in `stop`.
    limit_hit: Option<LimitSource>,
}

fn classify(state: &State, attempt: &Attempt, report: &DeathReport) -> Option<Verdict> {
    let plain = |cause, attested_by| Verdict {
        cause,
        attested_by,
        reset_at: None,
        limit_hit: None,
    };
    // A typed limit signal with its reset time explains the death, whatever
    // the daemon mapped the exit to. Its `usage.limit_hit` is recorded
    // already. One with no reset time leaves the death to the arms below.
    if let Some(reset_at) = attempt.limit.as_ref().and_then(|limit| limit.reset_at) {
        return Some(Verdict {
            cause: Cause::Usage,
            attested_by: AttestedBy::Runtime,
            reset_at: Some(reset_at),
            limit_hit: None,
        });
    }
    let core_ordered = |reason| attempt.kill_ordered_for(reason);
    match report.cause {
        Cause::Usage if report.limit_reset_at.is_some() => {
            return Some(Verdict {
                cause: Cause::Usage,
                attested_by: AttestedBy::Daemon,
                reset_at: report.limit_reset_at,
                limit_hit: Some(LimitSource::Runtime),
            });
        }
        // J132: the core ordered this kill on the runtime's limit signal,
        // which named no reset time. The pool stops for a default span.
        Cause::Usage if core_ordered(KillReason::UsageLimit) => {
            return Some(Verdict {
                cause: Cause::Usage,
                attested_by: AttestedBy::Core,
                reset_at: Some(report.at + knobs::LIMIT_RESET_DEFAULT),
                limit_hit: Some(LimitSource::Runtime),
            });
        }
        cause @ (Cause::Network | Cause::RuntimeDropped | Cause::InvalidResult) => {
            return Some(plain(cause, AttestedBy::Daemon));
        }
        // The daemon echoes the reason of a kill the core ordered (§3.8).
        Cause::CoreRestart if core_ordered(KillReason::CoreRestart) => {
            return Some(plain(Cause::CoreRestart, AttestedBy::Core));
        }
        Cause::Cancelled
            if core_ordered(KillReason::Cancelled) || core_ordered(KillReason::Superseded) =>
        {
            return Some(plain(Cause::Cancelled, AttestedBy::Core));
        }
        Cause::BudgetExceeded if core_ordered(KillReason::BudgetExceeded) => {
            return Some(plain(Cause::BudgetExceeded, AttestedBy::Core));
        }
        // No daemon knows this reason, and each calls such a death `unknown`.
        Cause::Surgery | Cause::Unknown if core_ordered(KillReason::Surgery) => {
            return Some(plain(Cause::Surgery, AttestedBy::Core));
        }
        // The run ended at TURN_CEILING, which the adapter reads from the
        // runtime's typed exit (§7.4). The cause counts, so taking the
        // daemon's word hides no death from the count (refusal 11).
        Cause::BudgetExceeded => {
            return Some(plain(Cause::BudgetExceeded, AttestedBy::Daemon));
        }
        // Refusal 11: an infrastructure cause that is not attested counts.
        Cause::Usage
        | Cause::HostLost
        | Cause::CoreRestart
        | Cause::Cancelled
        | Cause::Checkpoint
        | Cause::Surgery
        | Cause::Unknown => {}
    }

    // §7.2: the first sample of the pool recorded after the death decides,
    // and only ever turns `unknown` into `usage`.
    let Some(pool) = attempt.pool.as_ref().and_then(|id| state.pools.get(id)) else {
        return Some(plain(Cause::Unknown, AttestedBy::Daemon));
    };
    match pool
        .last_sample
        .as_ref()
        .filter(|sample| sample.seq > report.seq)
    {
        Some(sample) => {
            let at_the_line = [sample.five_h, sample.seven_d]
                .into_iter()
                .filter(|w| w.used >= knobs::USAGE_STOP)
                .filter_map(|w| w.resets_at)
                .max();
            Some(match at_the_line {
                Some(reset_at) => Verdict {
                    cause: Cause::Usage,
                    attested_by: AttestedBy::FeedCheck,
                    reset_at: Some(reset_at),
                    limit_hit: Some(LimitSource::FeedCheck),
                },
                None => plain(Cause::Unknown, AttestedBy::FeedCheck),
            })
        }
        None if state.now - report.at >= knobs::USAGE_FRESH => {
            Some(plain(Cause::Unknown, AttestedBy::FeedCheck))
        }
        None => None,
    }
}

/// Whether the host of the attempt is online in a session of this core boot.
fn is_reachable(state: &State, attempt: &Attempt) -> bool {
    state.hosts.get(&attempt.host_id).is_some_and(|host| {
        host.state == HostState::Online && host.session_boot == state.boot_count
    })
}

/// `core attempt kill` (F8-J10). The host is told whatever its state, and a run
/// that ended by itself before that keeps its own end.
pub(crate) fn surgical_kills(state: &State) -> Batch {
    state
        .live_attempts()
        .filter(|(_, attempt)| attempt.kill_asked)
        .find_map(|(job, attempt)| stopped(state, job, attempt, KillReason::Surgery))
        .unwrap_or_default()
}

/// §7.5: a run that stopped producing events is killed. The idle clock does
/// not run while a tool call is open; the wall cap always does.
///
/// Like host silence, the idle clock counts only the core's uptime since its
/// current boot, and a kill needs a host session of this boot to travel on.
/// Otherwise a core restart longer than `RUN_IDLE_MIN` would order a hung kill
/// for every running attempt before its daemon has re-registered.
pub(crate) fn hung(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let Some(idle_since) = state.idle_since(attempt) else {
            continue;
        };
        let Some(run) = &attempt.run else { continue };
        if attempt.is_ending() || !is_reachable(state, attempt) {
            continue;
        }
        let reason = if state.now - run.started_at >= knobs::WALL_CAP_WORKER {
            KillReason::HungWall
        } else if attempt.open_tool_calls.is_empty() && state.now - idle_since >= knobs::RUN_IDLE {
            KillReason::HungIdle
        } else {
            continue;
        };
        return vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: at(job, attempt),
            host_id: attempt.host_id.clone(),
            reason,
        })];
    }
    Vec::new()
}

/// §8.2: a run at `TURN_BUDGET` or `TOKEN_BUDGET` is told once to hand over,
/// and one at `TOKEN_CEILING` is killed. `TURN_CEILING` is the runtime's own
/// cap. The turns between budget and ceiling are its room to hand over.
///
/// A run of an earlier core boot is killed when its daemon registers (§3.5),
/// so nothing is decided about it before that.
pub(crate) fn budgets(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        if attempt.is_ending() || !is_reachable(state, attempt) {
            continue;
        }
        let (at, limits) = (at(job, attempt), &job.limits);
        if attempt.context_tokens >= limits.token_ceiling {
            return vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
                at,
                host_id: attempt.host_id.clone(),
                reason: KillReason::BudgetExceeded,
            })];
        }
        let past_budget =
            attempt.turns >= limits.turn_budget || attempt.context_tokens >= limits.token_budget;
        if past_budget && job.kind().hands_over() && attempt.handover == Handover::NotAsked {
            return vec![EventBody::DirectiveIssued(DirectiveIssued {
                at,
                kind: DirectiveKind::Checkpoint,
                at_turn: attempt.turns,
                at_context_tokens: attempt.context_tokens,
            })];
        }
    }
    Vec::new()
}

/// F5-J55: an online host did not report the end of a run `KILL_DEADLINE`
/// after the core told it to kill the run. The core classifies the death as
/// the one that the daemon would have reported, and the job goes on.
///
/// The reservation stays charged, since the run may still live on the host.
/// `released_late` and `hosts::sessions` release it, and `alerts::raise`
/// names the host until then.
pub(crate) fn unanswered_kills(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let (Some(order), Some(deadline)) = (&attempt.kill_ordered, state.kill_deadline(attempt))
        else {
            continue;
        };
        if state.now < deadline || attempt.end_received() {
            continue;
        }
        let echo = DeathReport {
            cause: order.reason.cause(),
            limit_reset_at: None,
            schema_errors: Vec::new(),
            at: order.at,
            seq: order.seq,
        };
        // `None` while the usage feed may still explain a hung run (§7.2).
        let Some(verdict) = classify(state, attempt, &echo) else {
            continue;
        };
        let attested_by = match verdict.attested_by {
            AttestedBy::Daemon => AttestedBy::Core,
            by @ (AttestedBy::Core
            | AttestedBy::Runtime
            | AttestedBy::Result
            | AttestedBy::FeedCheck) => by,
        };
        let mut out = limit_hit(job, attempt, &verdict);
        out.extend(death(
            state,
            job,
            attempt,
            verdict.cause,
            attested_by,
            verdict.reset_at,
        ));
        out.retain(|event| !matches!(event, EventBody::ReservationReleased(_)));
        return out;
    }
    Vec::new()
}

/// The host of a run that died at the kill deadline reports its end after
/// all. The reservation is released, and nothing else follows: the death is
/// classified and counted already (F5-J55).
pub(crate) fn released_late(state: &State) -> Batch {
    state
        .unanswered()
        .filter(|(_, _, order)| order.ended_late)
        .find_map(|(job, attempt, _)| release(job, attempt, ReleaseCause::Dead))
        .into_iter()
        .collect()
}

/// J111: an attempt its online host holds but never starts ends uncounted,
/// cause `runtime-dropped`. A late `Started` for it is a stray and is killed.
/// The host is alerted once per job, if the core had a token and so asked it.
/// The fifth such end in a row fails a job without a task (F5-J62).
pub(crate) fn not_started(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let Some(deadline) = state.start_deadline(attempt) else {
            continue;
        };
        if state.now < deadline || attempt.end_received() {
            continue;
        }
        let mut out = death(
            state,
            job,
            attempt,
            Cause::RuntimeDropped,
            AttestedBy::Core,
            None,
        );
        let alert = Alert {
            kind: AlertKind::StartDeadline,
            subject: Subject::Host {
                host_id: attempt.host_id.clone(),
            },
            detail: format!(
                "{}: an attempt was not started in {} s",
                job.job_id,
                knobs::START_DEADLINE.as_secs(),
            ),
        };
        if !attempt.tokens.is_empty() && !state.alerts.contains(&alert) {
            out.push(EventBody::AlertRaised(alert));
        }
        return out;
    }
    Vec::new()
}

/// A refresh after a `TokenRequest` is a new mint intent for the same
/// attempt, and only for a current, live one (refusal 13).
pub(crate) fn token_requests(state: &State) -> Batch {
    state
        .live_attempts()
        .filter(|(_, attempt)| attempt.token_requested && !attempt.mint_pending)
        .filter_map(|(job, attempt)| {
            let (repo, permissions) = token_scope(state, job)?;
            Some(EventBody::TokenMintOrdered(TokenMintOrdered {
                at: at(job, attempt),
                repo,
                permissions,
            }))
        })
        .take(1)
        .collect()
}

/// On the attempt's end or death the core orders its tokens revoked. Best
/// effort: the head-sha fence is the guarantee (F5-J13).
pub(crate) fn token_revokes(state: &State) -> Batch {
    for job in state.jobs.values() {
        for attempt in job.attempts.iter().filter(|a| !a.state.is_live()) {
            let usable = |expires: Option<Timestamp>| expires.is_none_or(|t| state.now < t);
            if let Some(token) = attempt
                .tokens
                .iter()
                .find(|t| t.revoke.is_none() && usable(t.expires_at))
            {
                return vec![EventBody::TokenRevokeOrdered(TokenRevokeOrdered {
                    at: at(job, attempt),
                    fingerprint: token.fingerprint.clone(),
                })];
            }
        }
    }
    Vec::new()
}
