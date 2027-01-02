//! What the shell around the core reads from the state: whether to record an
//! operator command, which effects are still owed, and when to tick next.

use crate::event::EventBody;
use crate::goal::Goal;
use crate::ids::{AttemptRef, HostId, ItemId, JudgmentId, PrRef, RepoName, TaskId, Timestamp};
use crate::knobs;
use crate::landing::{first_look_until, last_push};
use crate::model::{
    CleanupOf, DisarmReason, Edge, Effect, FinishedAttempt, HostState, KillReason, LandingState,
    Priority, ReviewSubject, StopScope, TaskState,
};
use crate::payload::{
    HostEnrolled, HostSpoolAcked, PrClose, RepoEnrolled, ReviewStatus, TaskCreated,
};
use crate::rules::dispatch::token_scope;
use crate::rules::repair_holds;
use crate::rules::reviews::{self, NoReview};
use crate::state::{
    Attempt, AttemptState, FailingEffect, Handover, LandingRecord, Leftover, Owner, Refused, State,
};
use std::collections::BTreeMap;

/// An effect the core decided and has no read-back for yet. The effect
/// runner executes each idempotently (read first, then write) and records
/// the read-back as an input. After a restart it drives them all again
/// (J88 step 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Closed by `repo.settings_applied`.
    ApplyRepoSettings { repo: RepoName },
    /// Closed by `token.minted`.
    MintToken {
        at: AttemptRef,
        repo: RepoName,
        permissions: Vec<String>,
    },
    /// Send `Assign`; it goes out once the attempt's token is minted (J100).
    /// Closed by the daemon's `Accept` or `Reject`.
    Assign { at: AttemptRef, host_id: HostId },
    /// Send `Kill`. Closed by the attempt's death; one of a stray is closed
    /// by the daemon's `CmdAck` or by the attempt's end (F5-J47).
    Kill {
        at: AttemptRef,
        host_id: HostId,
        reason: KillReason,
    },
    /// Send the checkpoint directive (flow 5 §8.2). Closed by
    /// `directive.delivered`, and by whatever ends the run or its room to
    /// hand over: its result, its death or a kill.
    Checkpoint { at: AttemptRef, host_id: HostId },
    /// Closed by `token.revoked`.
    RevokeToken { at: AttemptRef, fingerprint: String },
    /// Closed by `branch.read`.
    ReadBranch {
        task_id: TaskId,
        at: AttemptRef,
        repo: RepoName,
        branch: String,
    },
    /// Closed by `pr.opened` or `pr.updated`.
    OpenPr {
        task_id: TaskId,
        at: AttemptRef,
        repo: RepoName,
        branch: String,
        head_sha: String,
    },
    /// Closed by `lander.armed`.
    Arm { pr: PrRef, head_sha: String },
    /// Turn auto-merge off. Closed by `lander.disarmed`.
    Disarm {
        pr: PrRef,
        head_sha: String,
        reason: DisarmReason,
    },
    /// Close the PR of a row that ended. Closed by `pr.closed`.
    ClosePr(PrClose),
    /// Post the status `review`. Closed by `review.status_posted`. It is owed
    /// only while `rules::reviews::allowed` holds it.
    PostStatus {
        status: ReviewStatus,
        description: String,
    },
    /// Send `Cleanup`. Closed by `cleanup.done`.
    Cleanup {
        of: CleanupOf,
        host_id: HostId,
        paths: Vec<String>,
    },
}

impl Intent {
    /// The effect on GitHub this is; `None` for a command that travels on
    /// the host's stream.
    #[must_use]
    pub fn effect(&self) -> Option<Effect> {
        Some(match self {
            Self::ApplyRepoSettings { repo } => Effect::RepoSettings { repo: repo.clone() },
            Self::MintToken { at, .. } => Effect::MintToken { at: *at },
            Self::RevokeToken { at, fingerprint } => Effect::RevokeToken {
                at: *at,
                fingerprint: fingerprint.clone(),
            },
            Self::ReadBranch { task_id, at, .. } => Effect::ReadBranch {
                task_id: *task_id,
                at: *at,
            },
            Self::OpenPr { task_id, at, .. } => Effect::OpenPr {
                task_id: *task_id,
                at: *at,
            },
            Self::Arm { pr, head_sha } => Effect::Arm {
                pr: pr.clone(),
                head_sha: head_sha.clone(),
            },
            Self::Disarm { pr, .. } => Effect::Disarm { pr: pr.clone() },
            Self::ClosePr(asked) => Effect::ClosePr {
                task_id: asked.task_id,
                pr: asked.pr_ref(),
            },
            Self::PostStatus { status, .. } => Effect::PostStatus {
                pr: status.pr_ref(),
                sha: status.sha.clone(),
                judgment_id: status.judgment_id,
            },
            Self::Assign { .. }
            | Self::Kill { .. }
            | Self::Checkpoint { .. }
            | Self::Cleanup { .. } => return None,
        })
    }
}

impl State {
    /// J106: what the writer records once the host's spool of `boot_id` is
    /// committed through `seq`, at a `Register` and before each ack. `Some`
    /// when the host reported an attempt finished at or below `seq` and no
    /// `Result` or `Death` came for it: the attempt then dies `core-restart`.
    #[must_use]
    pub fn spool_acked(&self, host_id: &HostId, boot_id: &str, seq: u64) -> Option<EventBody> {
        let host = self.hosts.get(host_id)?;
        let settles = |claim: &FinishedAttempt| {
            claim.boot_id == boot_id
                && claim.seq <= seq
                && self.attempt(claim.at).is_some_and(|attempt| {
                    attempt.host_id == *host_id
                        && attempt.state.is_live()
                        && !attempt.end_received()
                })
        };
        host.finished.iter().any(settles).then(|| {
            EventBody::HostSpoolAcked(HostSpoolAcked {
                host_id: host_id.clone(),
                boot_id: boot_id.to_owned(),
                seq,
            })
        })
    }

    /// The outbox: every intent with no read-back that is not given up
    /// (F6-J36), in a stable order.
    #[must_use]
    pub fn outbox(&self) -> Vec<Intent> {
        let given_up =
            |effect: &Effect| self.failing(effect).is_some_and(FailingEffect::is_given_up);
        let mut out = self.owed();
        out.retain(|intent| !intent.effect().as_ref().is_some_and(given_up));
        out
    }

    /// Every intent with no read-back, the given-up ones too.
    pub(crate) fn owed(&self) -> Vec<Intent> {
        let mut out = Vec::new();
        for repo in self.repos.values().filter(|repo| repo.settings.is_none()) {
            out.push(Intent::ApplyRepoSettings {
                repo: repo.repo.clone(),
            });
        }
        for job in self.jobs.values() {
            let Some((repo, permissions)) = token_scope(self, job) else {
                continue;
            };
            for attempt in &job.attempts {
                let at = AttemptRef {
                    job_id: job.job_id,
                    attempt: attempt.no,
                };
                let live = attempt.state.is_live();
                if live && attempt.mint_pending {
                    out.push(Intent::MintToken {
                        at,
                        repo: repo.clone(),
                        permissions: permissions.clone(),
                    });
                }
                if attempt.state == AttemptState::Assigned && !attempt.tokens.is_empty() {
                    out.push(Intent::Assign {
                        at,
                        host_id: attempt.host_id.clone(),
                    });
                }
                if let Some(order) = attempt.kill_ordered.as_ref().filter(|_| live) {
                    out.push(Intent::Kill {
                        at,
                        host_id: attempt.host_id.clone(),
                        reason: order.reason,
                    });
                }
                if live && attempt.handover == Handover::Owed && !attempt.is_ending() {
                    out.push(Intent::Checkpoint {
                        at,
                        host_id: attempt.host_id.clone(),
                    });
                }
                for token in &attempt.tokens {
                    if token.revoke == Some(crate::state::Revoke::Ordered) {
                        out.push(Intent::RevokeToken {
                            at,
                            fingerprint: token.fingerprint.clone(),
                        });
                    }
                }
            }
        }
        for task in self.tasks.values() {
            if let Some((job, attempt)) = self.current_attempt(task)
                && attempt.result.as_ref().map(|r| r.left) == Some(Leftover::Ordered)
            {
                out.push(Intent::ReadBranch {
                    task_id: task.task_id,
                    at: AttemptRef {
                        job_id: job.job_id,
                        attempt: attempt.no,
                    },
                    repo: task.repo.clone(),
                    branch: task.branch(),
                });
            }
            if let Some(intent) = task.pr_to_open() {
                out.push(Intent::OpenPr {
                    task_id: task.task_id,
                    at: intent.at,
                    repo: intent.repo.clone(),
                    branch: intent.branch.clone(),
                    head_sha: intent.head_sha.clone(),
                });
            }
        }
        // Before the cleanups: the daemon gives a run it is told to kill a
        // limited time to end before it removes the directory (F6-J38).
        for stray in &self.strays {
            out.push(Intent::Kill {
                at: stray.at,
                host_id: stray.host_id.clone(),
                reason: KillReason::Superseded,
            });
        }
        for (of, cleanup) in self.cleanups().filter(|(_, cleanup)| cleanup.owed) {
            out.push(Intent::Cleanup {
                of,
                host_id: cleanup.host_id.clone(),
                paths: cleanup.paths.clone(),
            });
        }
        self.owed_to_landings(&mut out);
        out
    }

    fn owed_to_landings(&self, out: &mut Vec<Intent>) {
        for record in &self.landings {
            // Before the arm: a `failure` is to stand when GitHub sees that.
            for status in reviews::allowed(self, record) {
                let asked = record
                    .review_post(&status)
                    .is_some_and(|post| post.posted_at.is_none());
                let judgment = self.judgments.get(&status.judgment_id).filter(|_| asked);
                if let Some(description) = judgment.and_then(reviews::description) {
                    out.push(Intent::PostStatus {
                        status,
                        description,
                    });
                }
            }
            // The queue can hold the head before the arm is read back. Without
            // that read-back the entry counts as somebody else's, and its
            // commit gets no status (F6-J93).
            let is_unread = match record.state {
                LandingState::Green => true,
                LandingState::Queued => !record.was_armed,
                LandingState::Open
                | LandingState::Refused
                | LandingState::Armed
                | LandingState::Merged
                | LandingState::MergedElsewhere
                | LandingState::Red
                | LandingState::QueueFailed
                | LandingState::Conflict
                | LandingState::Closed => false,
            };
            if record.arm_requested && is_unread {
                out.push(Intent::Arm {
                    pr: record.pr.clone(),
                    head_sha: record.head_sha.clone(),
                });
            }
            if let Some(asked) = &record.disarm_requested {
                out.push(Intent::Disarm {
                    pr: asked.pr.clone(),
                    head_sha: asked.head_sha.clone(),
                    reason: asked.reason,
                });
            }
            if let Some(asked) = record.close_requested() {
                out.push(Intent::ClosePr(asked.clone()));
            }
        }
    }

    /// Each PR whose `success` is held back, with the PR whose `block` does it
    /// and that verdict: both have the same head (F6-J43).
    #[must_use]
    pub fn reviews_held(&self) -> BTreeMap<&PrRef, (&PrRef, JudgmentId)> {
        reviews::held(self)
    }

    /// Whether the last observation of `pr` contradicts the core's posted
    /// status and may be older than it. The same answer to a later question is
    /// news then: somebody posted over the core's status (F6-J62).
    #[must_use]
    pub fn review_unconfirmed(&self, pr: &PrRef) -> bool {
        self.landing(pr)
            .and_then(|record| reviews::contradiction(self, record))
            .is_some_and(|shown| !shown.is_later)
    }

    /// Whether GitHub has yet to show the head that the current attempt on the
    /// PR attested (F6-J96). The wait runs from the last runtime event of the
    /// run, which is on the core's clock. It is normally just before the
    /// result. When the machine slept in between, the wait can be over already.
    #[must_use]
    pub fn awaits_head(&self, record: &LandingRecord, now: Timestamp) -> bool {
        self.awaited_head(record)
            .is_some_and(|(_, until)| now < until)
    }

    /// Whether GitHub can still queue a head of the repo whose arm just ended,
    /// with no new arm after it (F6-J113). During a rate limit no read helps.
    #[must_use]
    pub fn expects_a_late_entry(&self, repo: &RepoName, now: Timestamp) -> bool {
        let limited_until = self
            .repos
            .get(repo)
            .and_then(|record| record.rate_limited_until);
        let just_ended = |record: &LandingRecord| {
            let is_armed_again = record.arm_requested || record.was_armed;
            let ended = record
                .arm_ended
                .filter(|_| !is_armed_again && record.is_open());
            ended.is_some_and(|at| now < at + knobs::LATE_ENTRY)
        };
        let mut landings = self.landings.iter().filter(|l| l.pr.repo == *repo);
        limited_until.is_none_or(|until| until <= now) && landings.any(just_ended)
    }

    /// The attempt that wrote the branch of the PR last, if it attested another
    /// head than the one on record, and until when GitHub is expected to show it.
    pub(crate) fn awaited_head<'a>(
        &'a self,
        record: &'a LandingRecord,
    ) -> Option<(&'a Attempt, Timestamp)> {
        let last = last_push(self, record, reviews::row(self, record)?)?;
        let until = last.attempt.last_activity? + knobs::HEAD_WAIT;
        (last.head? != record.head_sha).then_some((last.attempt, until))
    }

    /// Whether the current head of `pr` needs a review now, and why not when
    /// it does not (flow 6 §3.1). `None` for a PR that the core does not track.
    #[must_use]
    pub fn review_due(&self, pr: &PrRef) -> Option<Result<ReviewSubject, NoReview>> {
        Some(reviews::due(self, self.landing(pr)?))
    }

    /// The earliest time after `now` at which a rule may fire with no new
    /// input: the writer sets its timer to it, with `TICK_S` as the backstop
    /// (J87).
    #[must_use]
    pub fn next_due(&self) -> Option<Timestamp> {
        let mut due: Vec<Timestamp> = Vec::new();
        let booted = self.boot.as_ref().map(|boot| boot.at);
        for host in self.hosts.values() {
            let Some(since) = booted.max(host.last_seen) else {
                continue;
            };
            match host.state {
                HostState::Online => due.push(since + knobs::LEASE_TTL),
                HostState::Suspect => due.push(since + knobs::HOST_LOST),
                HostState::Enrolled | HostState::Lost | HostState::Revoked => {}
            }
        }
        for task in self.tasks.values() {
            if let TaskState::Queued {
                not_before: Some(t),
            } = task.state
            {
                due.push(t);
            }
        }
        for job in self.jobs.values() {
            if let Owner::Own { wait, .. } = &job.owner {
                due.extend(wait.not_before);
            }
        }
        for (_, attempt) in self.live_attempts() {
            due.extend(self.start_deadline(attempt));
            if let (Some(order), Some(deadline)) =
                (&attempt.kill_ordered, self.kill_deadline(attempt))
            {
                due.push(deadline);
                // The usage feed can hold the death at the deadline until
                // then (§7.2).
                due.push(order.at + knobs::USAGE_FRESH);
            }
            if let Some(report) = &attempt.death_report {
                due.push(report.at + knobs::USAGE_FRESH);
            }
            let (Some(run), Some(idle_since)) = (&attempt.run, self.idle_since(attempt)) else {
                continue;
            };
            due.push(run.started_at + knobs::WALL_CAP_WORKER);
            if attempt.open_tool_calls.is_empty() {
                due.push(idle_since + knobs::RUN_IDLE);
            }
        }
        for pool in self.pools.values() {
            due.extend(pool.limit.as_ref().map(|limit| limit.reset_at));
            due.extend(pool.pace_hold(self.now).and_then(|hold| hold.until));
            if let Some(sample) = &pool.last_sample {
                due.push(sample.sampled_at + knobs::USAGE_FRESH);
                due.extend(sample.five_h.resets_at);
                due.extend(sample.seven_d.resets_at);
            }
        }
        due.extend(self.stops.iter().map(|stop| stop.until));
        due.extend(
            self.landings
                .iter()
                .filter_map(|record| match reviews::due(self, record) {
                    Err(NoReview::Failed { until, .. }) => Some(until),
                    Ok(_) | Err(_) => None,
                }),
        );
        due.extend(
            self.landings
                .iter()
                .filter_map(|record| first_look_until(self, record)),
        );
        due.extend(
            self.landings
                .iter()
                .filter(|record| record.is_open())
                .filter_map(|record| record.files_unknown_since)
                .map(|since| since + knobs::FILES_UNKNOWN_ALERT),
        );
        due.extend(
            self.waits()
                .filter_map(|(_, hold)| hold.filter(|hold| hold.lacks_room())?.no_room_since)
                .map(|since| since + knobs::RESERVATION_WAIT_ALERT),
        );
        due.extend(repair_holds::due_times(self));
        due.extend(
            self.idle_from()
                .map(|since| since + knobs::IDLE_REASON_STALE),
        );
        due.into_iter().filter(|t| *t > self.now).min()
    }

    fn admit_task(&self, e: &TaskCreated) -> Result<(), Refused> {
        let refuse = |why: String| Err(Refused(why));
        if e.task_id != self.next_task_id() {
            return refuse(format!("{} is not the next task id", e.task_id));
        }
        if !self.repos.contains_key(&e.repo) {
            return refuse(format!("{} is not an enrolled repo", e.repo));
        }
        if let Some(id) = e.goal {
            match self.goals.get(&id).filter(|goal| goal.is_open()) {
                None => return refuse(format!("{id} is not an open goal")),
                Some(goal) if goal.repo != e.repo => {
                    return refuse(format!(
                        "{id} is a goal of {}, not of {}",
                        goal.repo, e.repo
                    ));
                }
                Some(_) => {}
            }
        }
        if let Some(id) = e.fault_of {
            if !self.goals.contains_key(&id) {
                return refuse(format!("{id} is not a goal"));
            }
            if let Some(goal) = e.goal {
                return refuse(format!(
                    "a fault of {id} links no goal, because it holds none open: leave out {goal}"
                ));
            }
        }
        let goal = e.goal.and_then(|id| self.goals.get(&id));
        let items: Vec<ItemId> = goal.into_iter().flat_map(Goal::items).collect();
        if let Some(item) = e.covers.iter().find(|item| !items.contains(item)) {
            return refuse(format!("{item} is not an item of the goal of the task"));
        }
        let known = |edge: &&Edge| self.tasks.contains_key(&edge.task_id);
        if let Some(edge) = e.deps.iter().find(|edge| !known(edge)) {
            return refuse(format!("dep {} is not a task", edge.task_id));
        }
        self.can_start_before_later_milestones(e)
    }

    fn admit_repo(&self, e: &RepoEnrolled) -> Result<(), Refused> {
        if self.repos.contains_key(&e.repo) {
            return Err(Refused(format!("{} is already enrolled", e.repo)));
        }
        if e.integration_branch.is_empty() {
            return Err(Refused(
                "an integration branch is required: no branch name is assumed".into(),
            ));
        }
        Ok(())
    }

    /// A row that has not ended takes another priority (F4-J65). A running one
    /// does too: its reviews and its next launch go by it.
    fn can_set_priority(&self, task_id: TaskId, to: Priority) -> Result<(), Refused> {
        let why = match self.tasks.get(&task_id) {
            None => format!("{task_id} is not a task"),
            Some(task) => match task.state {
                TaskState::Done { .. } => format!("{task_id} is done already"),
                TaskState::Dropped { .. } => format!("{task_id} is dropped already"),
                TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. } => {
                    if task.priority != to {
                        return Ok(());
                    }
                    format!("{task_id} is {to:?} already")
                }
            },
        };
        Err(Refused(why))
    }

    fn can_retry_effects(&self) -> Result<(), Refused> {
        if self.failing_effects.iter().any(FailingEffect::is_given_up) {
            Ok(())
        } else {
            Err(Refused(
                "no effect was given up: one that is still owed is tried by itself".into(),
            ))
        }
    }

    fn admit_host(&self, enrolled: &HostEnrolled) -> Result<(), Refused> {
        let host_id = &enrolled.host_id;
        match self.hosts.get(host_id) {
            None => Ok(()),
            Some(host) if host.is_revoked() => Err(Refused(format!(
                "{host_id} is revoked for good. Enrol the machine under another name"
            ))),
            Some(_) => Err(Refused(format!("host {host_id} is already enrolled"))),
        }
    }

    fn can_clear_stop(&self, scope: &StopScope) -> Result<(), Refused> {
        if self.stop_is_on(scope) {
            return Ok(());
        }
        Err(Refused(format!(
            "no {scope} STOP is on, so there is nothing to clear"
        )))
    }

    /// Flow 1's creation checks for an operator command (J86). The writer
    /// calls it before it records the command; a refused command is answered
    /// with the refusal and records nothing.
    #[expect(
        clippy::too_many_lines,
        reason = "one match that names every event type, so a new command cannot be left out"
    )]
    pub fn admit(&self, command: &EventBody) -> Result<(), Refused> {
        match command {
            EventBody::RepoEnrolled(e) => self.admit_repo(e),
            EventBody::HostEnrolled(e) => self.admit_host(e),
            EventBody::MilestoneCreated(e) => self.can_add_milestone(e),
            EventBody::GoalCreated(e) => self.can_add_goal(e),
            EventBody::GoalChanged(e) => self.can_change_goal(e),
            EventBody::GoalWithdrawn(e) => self.can_withdraw_goal(e),
            EventBody::TaskCreated(e) => self.admit_task(e),
            EventBody::TaskUnstuck(e) => self.admit_unstick(e),
            EventBody::AttemptKillRequested(e) => self.admit_kill(e),
            EventBody::HostRevoked(e) => self.admit_revoke(e),
            EventBody::TaskDropRequested(e) => self.can_drop(e.task_id),
            EventBody::TaskPriorityChanged(e) => self.can_set_priority(e.task_id, e.to),
            EventBody::TaskDepChanged(e) => self.can_remove_dep(e.task_id, e.dep),
            EventBody::StopSet(e) if e.until <= self.now => {
                Err(Refused("a STOP needs an end after now".into()))
            }
            EventBody::StopCleared(e) => self.can_clear_stop(&e.scope),
            EventBody::EffectRetried(_) => self.can_retry_effects(),
            EventBody::SurgeryOpened(e) => self.can_open_surgery(e),
            EventBody::SurgeryClosed(e) => self.can_close_surgery(e.surgery_id),
            EventBody::DecisionAnswered(e) => self.can_answer(e),
            EventBody::DecisionMarkedFundamental(e) => self.can_mark_fundamental(e),
            EventBody::DecisionMarkedIrreversible(e) => self.can_mark_irreversible(e),
            EventBody::DecisionRedraftRequested(e) => self.can_redraft(e),
            EventBody::DecisionSteered(e) => self.can_steer(e),
            EventBody::DecisionDeferred(e) => self.can_defer(e),
            EventBody::DecisionWithdrawn(e) => self.can_withdraw(e),
            EventBody::JudgmentFlagged(e) => self.can_flag(e),
            EventBody::CoreBooted(_)
            | EventBody::CoreCrashLooped(_)
            | EventBody::TickClock(_)
            | EventBody::InputRefused(_)
            | EventBody::MilestoneStateChanged(_)
            | EventBody::TaskUnstickCancelled(_)
            | EventBody::StopSet(_)
            | EventBody::HostRegistered(_)
            | EventBody::HostSessionOpened(_)
            | EventBody::HostSpoolAcked(_)
            | EventBody::HostHeartbeat(_)
            | EventBody::HostCmdAcked(_)
            | EventBody::HostSuspect(_)
            | EventBody::HostLost(_)
            | EventBody::HostRecovered(_)
            | EventBody::UsageSampled(_)
            | EventBody::UsageProbeDown(_)
            | EventBody::UsageProbeRestarted(_)
            | EventBody::UsageLimitHit(_)
            | EventBody::QueueHeld(_)
            | EventBody::FillStopped(_)
            | EventBody::JobCreated(_)
            | EventBody::AttemptCreated(_)
            | EventBody::ReservationCharged(_)
            | EventBody::JobAssignPending(_)
            | EventBody::ReservationReleased(_)
            | EventBody::JobFinished(_)
            | EventBody::TokenMintOrdered(_)
            | EventBody::TokenMinted(_)
            | EventBody::TokenRevokeOrdered(_)
            | EventBody::TokenRevoked(_)
            | EventBody::TokenRequested(_)
            | EventBody::AttemptAccepted(_)
            | EventBody::AttemptRejected(_)
            | EventBody::AttemptStarted(_)
            | EventBody::RuntimeSessionInit(_)
            | EventBody::RuntimeTurn(_)
            | EventBody::RuntimeToolUse(_)
            | EventBody::RuntimeToolResult(_)
            | EventBody::RuntimeApiError(_)
            | EventBody::RuntimeLimitError(_)
            | EventBody::ResourceSampled(_)
            | EventBody::BriefUpdated(_)
            | EventBody::BriefUpdateRefused(_)
            | EventBody::DirectiveIssued(_)
            | EventBody::DirectiveDelivered(_)
            | EventBody::AttemptResultResumed(_)
            | EventBody::AttachmentStored(_)
            | EventBody::ResultReceived(_)
            | EventBody::BranchReadOrdered(_)
            | EventBody::BranchRead(_)
            | EventBody::ResultApplied(_)
            | EventBody::ResultRefused(_)
            | EventBody::JudgmentRecorded(_)
            | EventBody::DecisionRaised(_)
            | EventBody::DecisionPosted(_)
            | EventBody::DecisionDefaulted(_)
            | EventBody::DecisionCarried(_)
            | EventBody::DecisionHeld(_)
            | EventBody::DecisionReleased(_)
            | EventBody::DecisionClosed(_)
            | EventBody::DeathReported(_)
            | EventBody::AttemptKillOrdered(_)
            | EventBody::DeathClassified(_)
            | EventBody::DeathsExcused(_)
            | EventBody::TaskStateChanged(_)
            | EventBody::TaskPrLinked(_)
            | EventBody::TaskPrUnlinked(_)
            | EventBody::RepoSettingsApplied(_)
            | EventBody::PrOpenRequested(_)
            | EventBody::PrOpened(_)
            | EventBody::PrUpdated(_)
            | EventBody::PrHeadAttested(_)
            | EventBody::GhPrObserved(_)
            | EventBody::GhPrUnreadable(_)
            | EventBody::GhBranchRunObserved(_)
            | EventBody::GhRulesObserved(_)
            | EventBody::GhPoll(_)
            | EventBody::GhRateLimited(_)
            | EventBody::LanderPrecheckRefused(_)
            | EventBody::LanderArmRequested(_)
            | EventBody::LanderArmed(_)
            | EventBody::LanderDisarmRequested(_)
            | EventBody::LanderDisarmed(_)
            | EventBody::PrCloseRequested(_)
            | EventBody::PrClosed(_)
            | EventBody::ReviewStatusRequested(_)
            | EventBody::ReviewStatusPosted(_)
            | EventBody::CleanupRequested(_)
            | EventBody::CleanupDone(_)
            | EventBody::EffectFailed(_)
            | EventBody::EffectGivenUp(_)
            | EventBody::TaskEvidenceAdded(_)
            | EventBody::AlertRaised(_)
            | EventBody::AlertCleared(_) => Ok(()),
        }
    }
}
