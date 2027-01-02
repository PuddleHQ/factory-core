//! The fold: `State::apply` is total over every event. An event that does not
//! fit the state (an answer for an attempt that is not current, an unknown
//! id) changes nothing beyond the sign of life: it is recorded, never applied.

use crate::binding::{BindingKind, Waiter};
use crate::brief::Brief;
use crate::decision::HeldFor;
use crate::event::{Event, EventBody};
use crate::ids::{AttemptRef, HostId, JobId, PoolId, PrRef, Size, TaskId, Timestamp};
use crate::knobs;
use crate::landing;
use crate::model::{
    Applied, AttemptReason, BranchAttestation, Cause, CleanupOf, DisarmReason, Edge, Effect,
    HostProperties, HostState, JobOutcome, JobState, KillReason, LandingState, LastRemoval,
    RejectReason, TaskClass, TaskSource, TaskState, Until, Work, WorkerOutcome,
};
use crate::pace::PaceWindow;
use crate::payload::{
    AttemptCreated, AttemptRejected, AttemptStarted, BriefUpdated, DeathClassified, DeathsExcused,
    EffectFailed, JobCreated, ResultApplied, TaskCreated, TaskPrLinked,
};
use crate::result::Taken;
use crate::rules::{BRIEF_MAX_BYTES_SINCE, ahead};
use crate::state::{
    ApiErrors, Attempt, AttemptState, AutoMerge, Boot, BranchRun, BriefRefusal, ClassStats,
    Cleanup, Close, DeathReport, FailingEffect, Fill, GivenUp, Handover, Hold, Host, Job,
    KillOrder, LandingRecord, Leftover, LimitHit, LimitSignal, NextRemoval, Owner, Poll, PrIntent,
    ProbeHealth, ReceivedResult, Refusal, Registered, Registration, Release, Removals, Repo,
    RepoSettings, Reservation, ReviewPost, Revoke, Run, Sample, State, Stop, Stray, Task, Token,
    Unstick, Wait,
};
use crate::views::Intent;
use std::collections::{BTreeMap, BTreeSet};

mod decisions;
mod goals;

impl State {
    pub fn apply(&mut self, event: &Event) {
        self.apply_body(event.seq, &event.body);
    }

    /// Applies `body` as the next event of the log.
    pub(crate) fn apply_next(&mut self, body: &EventBody) {
        self.apply_body(self.last_seq + 1, body);
    }

    fn apply_body(&mut self, seq: u64, body: &EventBody) {
        self.last_seq = seq;
        self.fold(seq, body);
        // An arm request stands only while the lander would make it again.
        // Any event can end that: the task leaves `running`, the PR is
        // unlinked or becomes a draft, a STOP starts (F6-J70).
        self.each_landing(|state, record| {
            if record.arm_requested && !matches!(landing::may_arm(state, record), Some(Ok(()))) {
                record.withdraw_arm(state.now);
            }
            // A refusal stands only while the pre-check would give it again
            // (F6-J71).
            if record.refusal.is_some() && !landing::refusal_stands(state, record) {
                record.refusal = None;
                landing::settle(state, record);
            }
            landing::watch_queue(state, record);
        });
        self.drop_settled_failures();
    }

    /// The factory went on by itself until now, if it did so as the last pass
    /// left it (F4-J57).
    fn time_goes_on_to(&mut self, now: Timestamp) {
        let went_on = self.live_attempts().next().is_none() && ahead::goes_on_by_itself(self);
        self.now = self.now.max(now);
        if went_on {
            self.went_on_until = self.now;
        }
        let now = self.now;
        self.boots.retain(|boot| now - boot.at < knobs::BOOTS_SHOWN);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the fold is one match with an arm per event type"
    )]
    fn fold(&mut self, seq: u64, body: &EventBody) {
        match body {
            EventBody::CoreBooted(e) => {
                let last_pass = self.boot.as_ref().map(|_| self.now);
                self.time_goes_on_to(e.at);
                self.last_run_end.get_or_insert(self.now);
                let boot = Boot {
                    core_version: e.core_version.clone(),
                    boot_id: e.boot_id.clone(),
                    at: self.now,
                    rules_version: e.rules_version,
                    down_for: last_pass.map(|last| self.now - last),
                };
                keep_last(&mut self.boots, knobs::BOOTS_KEPT, boot.clone());
                self.boot = Some(boot);
                self.boot_count += 1;
                // A core that starts again and again is no fault of a host.
                for host in self.hosts.values_mut() {
                    host.unproven.clear();
                }
                self.retry_effects();
                self.config = e.config.clone();
                let pools: Vec<PoolId> = e
                    .config
                    .tiers
                    .values()
                    .flatten()
                    .filter_map(|c| c.pool.clone())
                    .collect();
                for pool in pools {
                    self.pools.entry(pool).or_default();
                }
            }
            EventBody::TickClock(e) => {
                self.tick_no = e.tick_no;
                self.time_goes_on_to(e.now);
                self.drop_strays_of_lost_hosts();
            }
            EventBody::InputRefused(e) => self.refused_input = Some(e.clone()),

            EventBody::RepoEnrolled(e) => {
                self.repos.entry(e.repo.clone()).or_insert_with(|| Repo {
                    repo: e.repo.clone(),
                    integration_branch: e.integration_branch.clone(),
                    installation_id: e.installation_id,
                    spec_paths: e.spec_paths.clone(),
                    own: e.own,
                    settings: None,
                    branch_runs: BTreeMap::default(),
                    last_poll: None,
                    rate_limited_until: None,
                });
            }
            EventBody::RepoSettingsApplied(e) => {
                if let Some(repo) = self.repos.get_mut(&e.repo) {
                    repo.settings = Some(RepoSettings {
                        ruleset: e.ruleset.clone(),
                        required_checks: e.required_checks.clone(),
                        lapsed: Vec::new(),
                        auto_delete_branches: e.auto_delete_branches,
                        merge_queue: e.merge_queue,
                    });
                }
                self.each_landing(|state, record| {
                    if record.pr.repo == e.repo {
                        landing::settle(state, record);
                    }
                });
            }
            EventBody::HostEnrolled(e) => {
                if let Some(pool) = &e.usage_probe_pool {
                    self.pools.entry(pool.clone()).or_default();
                }
                self.hosts.entry(e.host_id.clone()).or_insert_with(|| Host {
                    host_id: e.host_id.clone(),
                    name: e.name.clone(),
                    enrolled_tags: e.tags.clone(),
                    token_hash: e.token_hash.clone(),
                    usage_probe_pool: e.usage_probe_pool.clone(),
                    enrolled: HostProperties {
                        load_ceiling_pct: e.load_ceiling_pct,
                        max_jobs: e.max_jobs,
                    },
                    state: HostState::Enrolled,
                    session_epoch: 0,
                    session_boot: 0,
                    registration: None,
                    pending_register: None,
                    finished: Vec::new(),
                    spool_acked: BTreeMap::default(),
                    last_seen: None,
                    last_cmd_acked: 0,
                    session_opened_at: None,
                    online_since: None,
                    load: None,
                    unproven: Vec::new(),
                });
            }
            EventBody::HostRevoked(e) => {
                self.set_host_state(&e.host_id, HostState::Revoked);
                if let Some(host) = self.hosts.get_mut(&e.host_id) {
                    host.unproven.clear();
                }
            }
            EventBody::MilestoneCreated(e) => self.milestone_created(e),
            EventBody::MilestoneStateChanged(e) => self.milestone_state_changed(e),
            EventBody::GoalCreated(e) => self.goal_created(e),
            EventBody::GoalChanged(e) => self.goal_changed(e),
            EventBody::GoalWithdrawn(e) => self.goal_withdrawn(e),
            EventBody::TaskCreated(e) => self.task_created(seq, e),
            EventBody::TaskUnstuck(e) => {
                if self.can_unstick(e.task_id).is_ok()
                    && let Some(task) = self.tasks.get_mut(&e.task_id)
                {
                    task.unstick = Some(Unstick {
                        reason: e.reason.clone(),
                        surgery_id: e.surgery_id,
                    });
                }
            }
            EventBody::TaskUnstickCancelled(e) => {
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    task.unstick = None;
                    task.held = None;
                }
            }
            // An older core also recorded a command whose tick had launched the
            // row, and nothing else that `can_drop` reads refused after a tick. So
            // one that takes more rows folds an old log as before, while it
            // refuses a row with a live attempt: an old core recorded no request
            // that it refused.
            EventBody::TaskDropRequested(e) => {
                if self.can_drop(e.task_id).is_ok()
                    && let Some(task) = self.tasks.get_mut(&e.task_id)
                {
                    task.drop = Some(e.reason.clone());
                }
            }
            EventBody::StopSet(e) => {
                let since = self.stop(&e.scope).map_or(self.now, |on| on.since);
                // One whose end has passed goes too: there is no limit to the
                // scopes that a log can name.
                let now = self.now;
                self.stops
                    .retain(|stop| stop.scope != e.scope && now < stop.until);
                self.stops.push(Stop {
                    scope: e.scope.clone(),
                    since,
                    until: e.until,
                    reason: e.reason.clone(),
                });
            }
            EventBody::StopCleared(e) => self.stops.retain(|stop| stop.scope != e.scope),

            // Its call passed the check of the token before the revoke.
            EventBody::HostRegistered(e) if self.is_revoked(&e.host_id) => {}
            EventBody::HostRegistered(e) => {
                let now = self.now;
                if let Some(host) = self.hosts.get_mut(&e.host_id) {
                    host.registration = Some(Registration {
                        boot_id: e.boot_id.clone(),
                        daemon_version: e.daemon_version.clone(),
                        protocol: e.protocol,
                        tags: e.tags.clone(),
                        resources: e.resources,
                        properties: e.properties,
                        runtimes: e.runtimes.clone(),
                    });
                    host.last_seen = Some(now);
                    host.last_cmd_acked = e.last_cmd_seq_applied;
                    host.pending_register = Some(e.running.clone());
                    host.finished.clone_from(&e.finished);
                    host.unproven.push(Registered {
                        at: now,
                        boot_id: e.boot_id.clone(),
                    });
                    if host.unproven.len() > knobs::RECONNECTS_ALERT {
                        host.unproven.remove(0);
                    }
                }
                self.set_host_state(&e.host_id, HostState::Online);
            }
            EventBody::HostSessionOpened(e) => {
                let (boot_count, now) = (self.boot_count, self.now);
                if let Some(host) = self.hosts.get_mut(&e.host_id) {
                    host.session_epoch = e.session_epoch;
                    host.session_boot = boot_count;
                    host.session_opened_at = Some(now);
                    host.pending_register = None;
                }
            }
            EventBody::HostSpoolAcked(e) => {
                if let Some(host) = self.hosts.get_mut(&e.host_id) {
                    let acked = host.spool_acked.entry(e.boot_id.clone()).or_default();
                    *acked = (*acked).max(e.seq);
                }
            }
            EventBody::HostHeartbeat(e) => {
                if let Some(host) = self.touch(&e.host_id) {
                    host.load = Some(e.load);
                    host.unproven.clear();
                    if let Some(registration) = &mut host.registration {
                        registration.runtimes.clone_from(&e.runtimes);
                    }
                }
            }
            EventBody::HostCmdAcked(e) => {
                if let Some(host) = self.touch(&e.host_id) {
                    host.last_cmd_acked = host.last_cmd_acked.max(e.cmd_seq);
                }
                if let Some(at) = e.kill_of {
                    self.stray_answered(at, &e.host_id);
                }
            }
            EventBody::HostSuspect(e) => self.set_host_state(&e.host_id, HostState::Suspect),
            EventBody::HostLost(e) => self.set_host_state(&e.host_id, HostState::Lost),
            EventBody::HostRecovered(e) => self.set_host_state(&e.host_id, HostState::Online),

            EventBody::UsageSampled(e) => {
                self.touch(&e.host_id);
                // The daemon's clock is not the core's: a sample is never
                // newer than the tick it was recorded at.
                let sampled_at = e.sampled_at.min(self.now);
                let pool = self.pools.entry(e.pool.clone()).or_default();
                // A spool replay can deliver an older sample after a newer one.
                let is_newest = pool
                    .last_sample
                    .as_ref()
                    .is_none_or(|last| last.sampled_at <= sampled_at);
                if is_newest {
                    pool.last_sample = Some(Sample {
                        five_h: e.five_h.within(PaceWindow::FiveH.span(), self.now),
                        seven_d: e.seven_d.within(PaceWindow::SevenD.span(), self.now),
                        sampled_at,
                        source: e.source,
                        seq,
                    });
                }
            }
            EventBody::UsageProbeDown(e) => {
                self.touch(&e.host_id);
                self.pools.entry(e.pool.clone()).or_default().probe = ProbeHealth::Down {
                    reason: e.reason,
                    detail: e.detail.clone(),
                };
            }
            EventBody::UsageProbeRestarted(e) => {
                self.touch(&e.host_id);
                self.pools.entry(e.pool.clone()).or_default().probe = ProbeHealth::Restarted {
                    detail: e.detail.clone(),
                };
            }
            EventBody::UsageLimitHit(e) => {
                let pool = self.pools.entry(e.pool.clone()).or_default();
                let reset_at = pool
                    .limit
                    .as_ref()
                    .map_or(e.reset_at, |old| old.reset_at.max(e.reset_at));
                pool.limit = Some(LimitHit {
                    reset_at,
                    source: e.source,
                });
                if let Some(limit) = self.attempt_mut(e.at).and_then(|a| a.limit.as_mut()) {
                    limit.hit_recorded = true;
                }
            }

            EventBody::QueueHeld(e) => {
                let now = self.now;
                if let Some(held) = self.held_mut(e.subject) {
                    let known = held.as_ref().and_then(|hold| hold.no_room_since);
                    let no_room_since = match e.binding.kind() {
                        BindingKind::Reservation => known.or(Some(now)),
                        // These come and go with each run and each pull
                        // request of the repo.
                        BindingKind::Overlap | BindingKind::AreaCap | BindingKind::Runtime => known,
                        // In slow mode smaller rows still start and take the
                        // room. Under a hold nothing does (F4-J61).
                        BindingKind::Pace => known.filter(|_| e.binding.is_slow()),
                        BindingKind::Backoff
                        | BindingKind::Deps
                        | BindingKind::Needs
                        | BindingKind::Milestone
                        | BindingKind::Repair
                        | BindingKind::Stop
                        | BindingKind::Usage => None,
                    };
                    *held = Some(Hold {
                        binding: e.binding.clone(),
                        since: now,
                        no_room_since,
                    });
                }
            }
            EventBody::FillStopped(e) => {
                self.fill = Fill {
                    binding: e.binding.clone(),
                };
            }

            EventBody::JobCreated(e) => self.job_created(e),
            EventBody::AttemptCreated(e) => {
                self.attempt_created(e);
                self.launched_under_rulings(e.at.job_id);
            }
            EventBody::ReservationCharged(e) => {
                let now = self.now;
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.reservation = Some(Reservation {
                        host_id: e.host_id.clone(),
                        class: e.class.clone(),
                        size: e.size,
                        charged_at: now,
                        released: None,
                    });
                }
            }
            // The outbox entry of §2.2. The state already shows it: the
            // attempt is `assigned`.
            EventBody::JobAssignPending(_) => {}
            // Every attempt that was live is released at its end. One that
            // died at the kill deadline is released later, when its host says
            // that the run is over. For the idle clock that run ended at its
            // death (F5-J55).
            EventBody::ReservationReleased(e) => {
                let now = self.now;
                let dead = self
                    .attempt(e.at)
                    .is_some_and(|attempt| matches!(attempt.state, AttemptState::Dead { .. }));
                if !dead {
                    self.last_run_end = Some(now);
                }
                let measured = self
                    .attempt_mut(e.at)
                    .and_then(|a| a.reservation.as_mut())
                    .filter(|r| r.released.is_none())
                    .map(|reservation| {
                        reservation.released = Some(Release {
                            at: now,
                            cause: e.cause,
                            peaks: e.peaks,
                        });
                        reservation.class.clone()
                    });
                if let Some(class) = measured
                    && e.peaks != Size::default()
                {
                    self.measured(class, |stats| {
                        keep_last(&mut stats.peaks, knobs::CLASS_PEAKS_KEPT, e.peaks);
                    });
                }
            }
            EventBody::JobFinished(e) => {
                let now = self.now;
                if let Some(job) = self.jobs.get_mut(&e.job_id) {
                    job.finished_at = Some(now);
                    job.state = match e.outcome {
                        JobOutcome::Succeeded => JobState::Succeeded,
                        JobOutcome::Failed => JobState::Failed,
                        JobOutcome::Cancelled => JobState::Cancelled,
                    };
                }
                self.wait_ended(Waiter::Job { job_id: e.job_id });
            }

            EventBody::TokenMintOrdered(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.mint_pending = true;
                    attempt.token_requested = false;
                }
            }
            EventBody::TokenMinted(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    if attempt.state.is_live() {
                        attempt.mint_pending = false;
                    }
                    // One token per fingerprint, since a revoke names the
                    // fingerprint: the dev credential mode mints the same
                    // token on every request (J105).
                    attempt.tokens.retain(|t| t.fingerprint != e.fingerprint);
                    attempt.tokens.push(Token {
                        fingerprint: e.fingerprint.clone(),
                        permissions: e.permissions.clone(),
                        expires_at: e.expires_at,
                        revoke: None,
                    });
                }
            }
            EventBody::TokenRevokeOrdered(e) => {
                self.set_revoke(e.at, &e.fingerprint, Revoke::Ordered);
            }
            EventBody::TokenRevoked(e) => {
                self.set_revoke(
                    e.at,
                    &e.fingerprint,
                    Revoke::ReadBack { outcome: e.outcome },
                );
            }
            EventBody::TokenRequested(e) => {
                if let Some(attempt) = self.attempt_of(&e.host_id, e.at)
                    && attempt.state.is_live()
                {
                    attempt.token_requested = true;
                }
            }

            EventBody::AttemptAccepted(e) => {
                let now = self.now;
                let stray = match self.attempt_of(&e.host_id, e.at) {
                    Some(attempt) if attempt.state == AttemptState::Assigned => {
                        attempt.state = AttemptState::Accepted;
                        attempt.accepted_boot_id = Some(e.boot_id.clone());
                        attempt.accepted_at = Some(now);
                        false
                    }
                    // A duplicate from the host that holds the attempt (§2.3).
                    Some(attempt) => !attempt.state.is_live(),
                    None => true,
                };
                if !stray && let Some(wait) = self.wait_of_mut(e.at.job_id) {
                    wait.rejects = 0;
                }
                self.note_stray(stray, e.at, &e.host_id);
            }
            EventBody::AttemptRejected(e) => self.attempt_rejected(e),
            EventBody::AttemptStarted(e) => self.attempt_started(e),
            EventBody::RuntimeSessionInit(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.session_ref = Some(e.session_ref.clone());
                }
            }
            EventBody::RuntimeTurn(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.turns = attempt.turns.saturating_add(1);
                    attempt.context_tokens = e.context_tokens;
                    attempt.total_tokens = [
                        e.input_tokens,
                        e.output_tokens,
                        e.cache_read_tokens,
                        e.cache_write_tokens,
                    ]
                    .into_iter()
                    .fold(attempt.total_tokens, u64::saturating_add);
                }
            }
            EventBody::RuntimeToolUse(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.open_tool_calls.insert(e.tool_use_id.clone());
                }
            }
            EventBody::RuntimeToolResult(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.open_tool_calls.remove(&e.tool_use_id);
                }
            }
            EventBody::RuntimeApiError(e) => {
                let now = self.now;
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    let before = attempt.api_errors.as_ref().map_or(0, |errors| errors.count);
                    attempt.api_errors = Some(ApiErrors {
                        count: before.saturating_add(1),
                        last_type: e.error_type.clone(),
                        last_status: e.status,
                        last_at: now,
                    });
                }
            }
            EventBody::RuntimeLimitError(e) => {
                let reset_at = self.limit_reset(e.reset_at);
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.limit.get_or_insert(LimitSignal {
                        reset_at,
                        hit_recorded: false,
                    });
                }
            }
            EventBody::DirectiveIssued(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.handover = Handover::Owed;
                }
            }
            EventBody::DirectiveDelivered(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at)
                    && attempt.handover == Handover::Owed
                {
                    attempt.handover = Handover::Closed;
                }
            }
            EventBody::AttemptResultResumed(e) => {
                if let Some(attempt) = self.activity(&e.host_id, e.at) {
                    attempt.handover = Handover::Closed;
                    attempt.context_tokens = e.context_tokens;
                }
            }
            EventBody::ResourceSampled(e) => {
                if let Some(attempt) = self.attempt_of(&e.host_id, e.at) {
                    attempt.peaks = attempt.peaks.max(e.usage);
                }
            }
            EventBody::AttachmentStored(e) => {
                self.touch(&e.host_id);
            }
            EventBody::BriefUpdated(e) => self.brief_updated(e),
            EventBody::BriefUpdateRefused(e) => {
                self.brief_refusals
                    .retain(|r| !(r.at == e.at && r.request_id == e.request_id));
            }
            EventBody::ResultReceived(e) => {
                self.stray_answered(e.at, &e.host_id);
                self.ended_late(e.at, &e.host_id);
                // GitHub can delete the branch with the merge, so a branch that
                // is not there says nothing of the integration branch (F6-J186).
                let job = self.jobs.get(&e.at.job_id);
                let task = job.and_then(|job| self.task_of(job));
                let is_elsewhere =
                    task.is_some_and(|task| self.merged_elsewhere(task).next().is_some());
                if let Some(attempt) = self.attempt_of(&e.host_id, e.at)
                    && attempt.state.is_live()
                    && attempt.result.is_none()
                {
                    attempt.exit = Some(e.exit.clone());
                    attempt.result = Some(ReceivedResult {
                        payload: e.payload.clone(),
                        attestation: e.branch_attestation.clone(),
                        left: if e.branch_absent && !is_elsewhere {
                            Leftover::Nothing
                        } else {
                            Leftover::Unread
                        },
                        totals: e.totals,
                    });
                }
            }
            EventBody::BranchReadOrdered(e) => {
                if let Some(received) = self.result_mut(e.at) {
                    received.left = Leftover::Ordered;
                }
            }
            EventBody::BranchRead(e) => {
                let read_at = self.now;
                if let Some(received) = self
                    .result_mut(e.at)
                    .filter(|received| received.left == Leftover::Ordered)
                {
                    let unmerged = e.head.as_ref().is_some_and(|head| head.unmerged);
                    received.left = if unmerged {
                        Leftover::Commits
                    } else if e.lacks_merged {
                        Leftover::MergedElsewhere
                    } else {
                        Leftover::Nothing
                    };
                    received.attestation = e.head.as_ref().map(|head| BranchAttestation {
                        repo: e.repo.clone(),
                        branch: e.branch.clone(),
                        remote_head_sha: head.sha.clone(),
                        read_at,
                    });
                }
            }
            EventBody::ResultApplied(e) => self.result_applied(e),
            EventBody::JudgmentRecorded(e) => {
                self.judgments.insert(e.judgment_id, e.clone());
                self.draft_judged(e);
                let pr = e.judged.review().map(|review| review.subject.pr_ref());
                self.each_landing(|state, record| {
                    if pr.as_ref() == Some(&record.pr) {
                        landing::settle(state, record);
                    }
                });
            }
            EventBody::JudgmentFlagged(e) => self.judgment_flagged(e),

            EventBody::DecisionRaised(e) => self.decision_raised(seq, e),
            EventBody::DecisionRedraftRequested(e) => self.decision_redraft(e),
            EventBody::DecisionPosted(e) => self.decision_posted(e),
            EventBody::DecisionDefaulted(e) => self.decision_defaulted(e),
            EventBody::DecisionAnswered(e) => self.decision_answered(e),
            EventBody::DecisionCarried(e) => self.decision_carried(e),
            EventBody::DecisionSteered(e) => {
                let why = HeldFor::Steer {
                    by: e.by,
                    proposal: e.proposal.clone(),
                };
                self.hold_asked(&e.decision_id, why);
            }
            EventBody::DecisionDeferred(e) => {
                let (by, until) = (e.by, e.until);
                self.hold_asked(&e.decision_id, HeldFor::Defer { by, until });
            }
            EventBody::DecisionHeld(e) => self.decision_held(e),
            EventBody::DecisionReleased(e) => self.decision_released(e),
            EventBody::DecisionMarkedFundamental(e) => self.marked_fundamental(e),
            EventBody::DecisionMarkedIrreversible(e) => self.marked_irreversible(e),
            EventBody::DecisionWithdrawn(e) => self.decision_withdrawn(e),
            EventBody::DecisionClosed(e) => self.decision_closed(e),

            EventBody::ResultRefused(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.refused = Some(e.reason.clone());
                }
                let failure = crate::brief::LastFailure {
                    kind: "invalid-result".into(),
                    schema_errors: vec![e.reason.clone()],
                };
                self.failed(e.at.job_id, failure);
            }
            EventBody::DeathReported(e) => {
                self.stray_answered(e.at, &e.host_id);
                self.ended_late(e.at, &e.host_id);
                let now = self.now;
                let limit_reset_at = self.limit_reset(e.limit_reset_at);
                if let Some(attempt) = self.attempt_of(&e.host_id, e.at)
                    && attempt.state.is_live()
                    && attempt.death_report.is_none()
                {
                    attempt.exit = Some(e.exit.clone());
                    attempt.death_report = Some(DeathReport {
                        cause: e.cause,
                        limit_reset_at,
                        schema_errors: e.schema_errors.clone(),
                        at: now,
                        seq,
                    });
                }
            }
            EventBody::AttemptKillRequested(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.kill_asked = true;
                }
            }
            EventBody::AttemptKillOrdered(e) => {
                let now = self.now;
                // No live attempt is a stray, so the two never meet (F2-J83).
                if e.reason == KillReason::Superseded
                    && let Some(stray) = self.stray_mut(e.at, &e.host_id)
                {
                    stray.ordered = true;
                } else if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.kill_ordered = Some(KillOrder {
                        reason: e.reason,
                        at: now,
                        seq,
                        ended_late: false,
                    });
                }
            }
            EventBody::DeathClassified(e) => self.death_classified(e),
            EventBody::DeathsExcused(e) => self.deaths_excused(e),

            EventBody::TaskStateChanged(e) => {
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    task.state = e.to.clone();
                }
                self.wait_ended(Waiter::Task { task_id: e.task_id });
            }
            EventBody::TaskPriorityChanged(e) => {
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    task.priority = e.to;
                }
            }
            EventBody::TaskDepChanged(e) => {
                if let Some(deps) = self.tasks.get_mut(&e.task_id).map(|row| &mut row.deps)
                    && let Some(until) = deps.remove(&e.dep)
                {
                    for task_id in e.to.iter().copied() {
                        add_edge(deps, Edge { task_id, until });
                    }
                }
            }
            EventBody::TaskPrLinked(e) => self.pr_linked(e),
            EventBody::TaskPrUnlinked(e) => {
                let pr = PrRef {
                    repo: e.repo.clone(),
                    number: e.number,
                };
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    task.prs.retain(|linked| *linked != pr);
                    if task.brief.state.pr.as_ref() == Some(&pr) {
                        task.brief.state.pr = None;
                    }
                }
            }

            EventBody::PrOpenRequested(e) => {
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    task.pr_intent = Some(PrIntent {
                        at: e.at,
                        repo: e.repo.clone(),
                        branch: e.branch.clone(),
                        head_sha: e.head_sha.clone(),
                        number: None,
                    });
                }
            }
            EventBody::PrOpened(e) | EventBody::PrUpdated(e) => {
                let pr = PrRef {
                    repo: e.repo.clone(),
                    number: e.number,
                };
                // One that the core found, and did not make, can be a person's.
                // An ended row does not link it and keeps the intent, so
                // `core status` still says that a PR may be open (F6-J140).
                let is_found = matches!(body, EventBody::PrUpdated(_));
                if let Some(task) = self.tasks.get_mut(&e.task_id) {
                    if task.prs.contains(&pr) {
                        // The read-back closes the intent, and links nothing.
                        task.pr_intent = None;
                    } else if let Some(intent) = &mut task.pr_intent
                        && !(is_found && task.state.is_terminal())
                    {
                        intent.number = Some(e.number);
                    }
                }
            }
            EventBody::GhPrObserved(e) => {
                let pr = e.pr_ref();
                self.landing_shown(&pr, |state, record| {
                    landing::observe(state, record, seq, e);
                });
                // Of a PR that somebody closed, the core's own close needs only
                // the read. GitHub may allow that where it refused the close.
                if self.landing(&pr).is_some_and(|record| !record.is_open()) {
                    self.failing_effects.retain(
                        |f| !matches!(&f.effect, Effect::ClosePr { pr: of, .. } if *of == pr),
                    );
                }
            }
            EventBody::PrHeadAttested(e) => {
                if let Some(attempt) = self.attempt_mut(e.at) {
                    attempt.reported_head_sha = Some(e.head_sha.clone());
                }
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == e.pr) {
                    record.attested = Some(e.clone());
                }
            }
            EventBody::GhPrUnreadable(e) => {
                let pr = PrRef {
                    repo: e.repo.clone(),
                    number: e.pr,
                };
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == pr) {
                    record.unreadable = Some(e.reason.clone());
                }
            }
            EventBody::GhRulesObserved(e) => {
                let settings = self
                    .repos
                    .get_mut(&e.repo)
                    .and_then(|r| r.settings.as_mut());
                if let Some(settings) = settings {
                    landing::observe_rules(settings, &e.required_checks);
                    self.each_landing(|state, record| {
                        if record.pr.repo == e.repo {
                            landing::settle(state, record);
                        }
                    });
                }
            }
            EventBody::GhBranchRunObserved(e) => {
                if let Some(repo) = self.repos.get_mut(&e.repo)
                    && repo.integration_branch == e.branch
                {
                    repo.branch_runs.insert(
                        e.workflow.clone(),
                        BranchRun {
                            head_sha: e.head_sha.clone(),
                            conclusion: e.conclusion,
                            run_id: e.run_id,
                        },
                    );
                }
            }
            EventBody::GhPoll(e) => {
                if let Some(repo) = self.repos.get_mut(&e.repo) {
                    repo.last_poll = Some(Poll {
                        polled_at: e.polled_at,
                        rate_remaining: e.rate_remaining,
                    });
                }
            }
            EventBody::GhRateLimited(e) => {
                if let Some(repo) = self.repos.get_mut(&e.repo) {
                    repo.rate_limited_until = Some(e.until);
                }
            }
            EventBody::LanderPrecheckRefused(e) => {
                if let Some(record) = self.landing_at_head(&e.pr, &e.head_sha) {
                    record.refusal = Some(Refusal {
                        rule: e.rule,
                        binding_fact: e.binding_fact.clone(),
                    });
                    record.state = LandingState::Refused;
                }
            }
            EventBody::LanderArmRequested(e) => {
                self.each_landing(|state, record| {
                    if record.pr == e.pr && record.head_sha == e.head_sha {
                        landing::arm_requested(state, record);
                    }
                });
            }
            EventBody::LanderArmed(e) => {
                let now = self.now;
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == e.pr) {
                    // The arm is a fact about GitHub whatever the record's
                    // head and state are by now: a later disarm needs it. It
                    // is the core's arm of this head only while the request
                    // stands. The read-back of one that was taken back shows
                    // auto-merge on with no request behind it (F6-J70).
                    record.auto_merge = if e.head_sha == record.head_sha && !record.arm_requested {
                        AutoMerge::Unarmed
                    } else {
                        AutoMerge::Armed {
                            head: e.head_sha.clone(),
                        }
                    };
                    // `was_armed` lets the queue's commit get a `success`, so
                    // a late read-back for a head the PR left must not set it.
                    // The disarm that such a read-back brings is no substitute:
                    // it is over once `lander.disarmed` is there.
                    //
                    // The core armed this head also when the request is gone
                    // by now. A log of a core that armed on GitHub's `review`
                    // has no disarm behind that arm, and once the queue holds
                    // the head only this says whose arm it was (F6-J61).
                    if e.head_sha == record.head_sha && record.is_open() {
                        record.was_armed = true;
                        if let NextRemoval::TheCores { armed_at } = &mut record.removals.next {
                            *armed_at = Some(now);
                        }
                    }
                    if record.is_armed() && record.state == LandingState::Green {
                        record.state = LandingState::Armed;
                    }
                }
            }
            EventBody::LanderDisarmRequested(e) => {
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == e.pr) {
                    landing::disarm_requested(record, e);
                    if e.reason == DisarmReason::NotQueued {
                        record.unqueued_arms += 1;
                    }
                }
            }
            EventBody::LanderDisarmed(e) => {
                self.each_landing(|state, record| {
                    if record.pr == e.disarm.pr {
                        landing::disarmed(state, record, e.entry);
                    }
                });
            }
            EventBody::PrCloseRequested(e) => {
                let now = self.now;
                let pr = e.pr_ref();
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == pr) {
                    record.close = Some(Close::Requested {
                        asked: e.clone(),
                        at: now,
                    });
                }
            }
            EventBody::PrClosed(e) => {
                let pr = e.close.pr_ref();
                self.landing_shown(&pr, |state, record| {
                    landing::closed(state, record, seq, e);
                });
            }
            EventBody::ReviewStatusRequested(e) => {
                // GitHub shows the newest status of a commit on every PR with
                // that head. So this one covers the opposite one of another PR,
                // which is due again once it is allowed again (F6-J43).
                for record in self.landings.iter_mut().filter(|l| l.pr.repo == e.repo) {
                    record
                        .review_posts
                        .retain(|post| post.sha != e.sha || post.state == e.state);
                }
                let pr = e.pr_ref();
                if let Some(record) = self.landings.iter_mut().find(|l| l.pr == pr) {
                    record.review_posts.push(ReviewPost {
                        sha: e.sha.clone(),
                        state: e.state,
                        judgment_id: e.judgment_id,
                        posted_at: None,
                    });
                }
            }
            EventBody::ReviewStatusPosted(e) => {
                let (pr, now) = (e.pr_ref(), self.now);
                if let Some(post) = self
                    .landings
                    .iter_mut()
                    .filter(|l| l.pr == pr)
                    .flat_map(|l| &mut l.review_posts)
                    .find(|post| post.sha == e.sha && post.judgment_id == e.judgment_id)
                {
                    post.posted_at = Some(now);
                }
            }
            EventBody::CleanupRequested(e) => {
                if let Some(cleanups) = self.cleanups_mut(e.of) {
                    let asked = Cleanup {
                        host_id: e.host_id.clone(),
                        paths: e.paths.clone(),
                        owed: true,
                        kept: Vec::new(),
                        answered_by: None,
                    };
                    match cleanups.iter_mut().find(|c| c.host_id == e.host_id) {
                        // What the last answer kept stands until the next.
                        Some(again) => again.owed = true,
                        None => cleanups.push(asked),
                    }
                }
            }
            EventBody::CleanupDone(e) => {
                self.touch(&e.host_id);
                let boot = self.daemon_boot(&e.host_id).map(str::to_owned);
                if let Some(cleanup) = self
                    .cleanups_mut(e.of)
                    .and_then(|all| all.iter_mut().find(|c| c.host_id == e.host_id))
                {
                    cleanup.owed = false;
                    cleanup.kept.clone_from(&e.kept);
                    cleanup.answered_by = boot;
                }
            }

            EventBody::EffectFailed(e) => self.effect_failed(e),
            EventBody::EffectGivenUp(e) => {
                let given_up = GivenUp {
                    at: self.now,
                    retried: false,
                };
                for failing in &mut self.failing_effects {
                    if failing.effect == e.effect {
                        failing.given_up = Some(given_up);
                    }
                }
            }
            EventBody::EffectRetried(_) => self.retry_effects(),

            EventBody::CoreCrashLooped(e) => self.crash_looped(e),
            EventBody::SurgeryOpened(e) => self.surgery_opened(e),
            EventBody::SurgeryClosed(e) => self.surgery_closed(e),
            EventBody::TaskEvidenceAdded(e) => self.evidence_added(e),

            EventBody::AlertRaised(alert) => self.alerts.push(alert.clone()),
            EventBody::AlertCleared(alert) => self.alerts.retain(|a| a != alert),
        }
    }

    /// Any daemon message is a sign of life (F5-J6).
    fn touch(&mut self, host_id: &HostId) -> Option<&mut Host> {
        let now = self.now;
        let host = self.hosts.get_mut(host_id)?;
        host.last_seen = Some(now);
        Some(host)
    }

    fn set_host_state(&mut self, host_id: &HostId, state: HostState) {
        let now = self.now;
        if let Some(host) = self.hosts.get_mut(host_id) {
            if state == HostState::Online && host.state != HostState::Online {
                host.online_since = Some(now);
            }
            host.state = state;
        }
    }

    /// The host says that a run is over whose death the core classified at
    /// the kill deadline (F5-J55).
    fn ended_late(&mut self, at: AttemptRef, host_id: &HostId) {
        let unanswered = self
            .attempt_mut(at)
            .filter(|attempt| attempt.host_id == *host_id && attempt.unanswered_kill().is_some());
        if let Some(order) = unanswered.and_then(|attempt| attempt.kill_ordered.as_mut()) {
            order.ended_late = true;
        }
    }

    fn task_of_mut(&mut self, job_id: JobId) -> Option<&mut Task> {
        let task_id = self.jobs.get(&job_id)?.task_id()?;
        self.tasks.get_mut(&task_id)
    }

    /// The backoff of a job that waits in the launch queue itself.
    fn wait_of_mut(&mut self, job_id: JobId) -> Option<&mut Wait> {
        match &mut self.jobs.get_mut(&job_id)?.owner {
            Owner::Own { wait, .. } => Some(wait),
            Owner::Task { .. } => None,
        }
    }

    /// The cleanups of a task, or of a job with directories of its own.
    fn cleanups_mut(&mut self, of: CleanupOf) -> Option<&mut Vec<Cleanup>> {
        match of {
            CleanupOf::Task(task_id) => Some(&mut self.tasks.get_mut(&task_id)?.cleanups),
            CleanupOf::Job(job_id) => match &mut self.jobs.get_mut(&job_id)?.owner {
                Owner::Own { cleanups, .. } | Owner::Task { cleanups, .. } => Some(cleanups),
            },
        }
    }

    fn held_mut(&mut self, waiter: Waiter) -> Option<&mut Option<Hold>> {
        match waiter {
            Waiter::Task { task_id } => self.tasks.get_mut(&task_id).map(|task| &mut task.held),
            Waiter::Job { job_id } => self.wait_of_mut(job_id).map(|wait| &mut wait.held),
        }
    }

    fn wait_ended(&mut self, waiter: Waiter) {
        if let Some(held) = self.held_mut(waiter) {
            *held = None;
        }
    }

    /// Keeps the hint the job's relaunch carries (flow 5 §7.1): in the
    /// brief of its task, or with the job that waits by itself.
    fn failed(&mut self, job_id: JobId, failure: crate::brief::LastFailure) {
        if let Some(wait) = self.wait_of_mut(job_id) {
            wait.last_failure = Some(failure.clone());
        }
        if let Some(task) = self.task_of_mut(job_id) {
            task.brief.last_failure = Some(failure);
        }
    }

    fn job_created(&mut self, e: &JobCreated) {
        let owner = match &e.work {
            Work::Task { kind, task_id } => {
                if let Some(task) = self.tasks.get_mut(task_id) {
                    task.current_job = Some(e.job_id);
                    task.jobs.push(e.job_id);
                    task.unstuck_for = None;
                }
                Owner::Task {
                    kind: *kind,
                    task_id: *task_id,
                    cleanups: Vec::new(),
                }
            }
            Work::Taskless(job) => Owner::Own {
                job: job.clone(),
                wait: Box::default(),
                cleanups: Vec::new(),
            },
        };
        self.jobs.insert(
            e.job_id,
            Job {
                job_id: e.job_id,
                owner,
                tier: e.tier,
                limits: e.limits,
                schema: e.schema.clone(),
                state: JobState::Active,
                counted_deaths: 0,
                attempts: Vec::new(),
                finished_at: None,
            },
        );
    }

    /// The attempt a daemon message is about, when it is current and placed
    /// on the sending host. Also records the sign of life.
    fn attempt_of(&mut self, host_id: &HostId, at: AttemptRef) -> Option<&mut Attempt> {
        self.touch(host_id);
        if !self.is_current(at) {
            return None;
        }
        self.attempt_mut(at)
            .filter(|attempt| attempt.host_id == *host_id)
    }

    fn measured(&mut self, class: TaskClass, add: impl FnOnce(&mut ClassStats)) {
        if let Some(stats) = self.class_stats.iter_mut().find(|c| c.class == class) {
            add(stats);
        } else {
            let mut stats = ClassStats {
                class,
                peaks: Vec::new(),
                runs: Vec::new(),
            };
            add(&mut stats);
            self.class_stats.push(stats);
        }
    }

    /// Flow 4 §3: how long the job of an applied result ran. The runs that
    /// ended in a checkpoint count with the one that finishes the job
    /// (F4-J25), and a run that died otherwise says nothing about the size. Nor
    /// does the job of an `unstick`, which mends the work of another.
    fn run_measured(&mut self, at: AttemptRef) {
        let (Some(last), Some(job)) = (self.attempt(at), self.jobs.get(&at.job_id)) else {
            return;
        };
        let (Some(run), Some(reservation)) = (&last.run, &last.reservation) else {
            return;
        };
        let first = job.attempts.first();
        if first.is_some_and(|first| first.reason == AttemptReason::Unstick) {
            return;
        }
        let checkpoints = job.attempts.iter().filter_map(|attempt| {
            let AttemptState::Dead {
                cause: Cause::Checkpoint,
                ..
            } = attempt.state
            else {
                return None;
            };
            let end = attempt.reservation.as_ref()?.released.as_ref()?.at;
            Some(end - attempt.run.as_ref()?.started_at)
        });
        let ran = checkpoints.fold(self.now - run.started_at, |ran, before| ran + before);
        self.measured(reservation.class.clone(), |stats| {
            keep_last(&mut stats.runs, knobs::CLASS_RUNS_KEPT, ran);
        });
    }

    /// A runtime event of a running attempt: the idle clock restarts.
    fn activity(&mut self, host_id: &HostId, at: AttemptRef) -> Option<&mut Attempt> {
        let now = self.now;
        let attempt = self.attempt_of(host_id, at)?;
        if attempt.state != AttemptState::Running {
            return None;
        }
        attempt.last_activity = Some(now);
        Some(attempt)
    }

    fn effect_failed(&mut self, e: &EffectFailed) {
        let known = self
            .failing_effects
            .iter_mut()
            .find(|failing| failing.effect == e.effect);
        if let Some(known) = known {
            known.refusals = e.refusals;
            known.failing_s = known.failing_s.max(e.failing_s);
            known.reason.clone_from(&e.reason);
        } else {
            self.failing_effects.push(FailingEffect {
                effect: e.effect.clone(),
                refusals: e.refusals,
                failing_s: e.failing_s,
                reason: e.reason.clone(),
                given_up: None,
            });
        }
    }

    /// Owes every given-up effect again. Its alert stands until it succeeds.
    fn retry_effects(&mut self) {
        for failing in &mut self.failing_effects {
            if let Some(given_up) = &mut failing.given_up {
                given_up.retried = true;
            }
            failing.refusals = 0;
        }
    }

    /// Forgets the failures of an effect that is not owed any more: it
    /// succeeded, or its head, attempt or landing moved on.
    fn drop_settled_failures(&mut self) {
        if self.failing_effects.is_empty() {
            return;
        }
        let owed: Vec<Effect> = self.owed().iter().filter_map(Intent::effect).collect();
        self.failing_effects
            .retain(|failing| owed.contains(&failing.effect));
    }

    /// Every report of a stray asks for a `Kill`, also while an earlier one
    /// is still owed: a log recorded before F5-J47 has one order per report.
    fn note_stray(&mut self, stray: bool, at: AttemptRef, host_id: &HostId) {
        if !stray {
            return;
        }
        if let Some(known) = self.stray_mut(at, host_id) {
            known.ordered = false;
        } else {
            self.strays.push(Stray {
                at,
                host_id: host_id.clone(),
                ordered: false,
            });
        }
    }

    fn stray_mut(&mut self, at: AttemptRef, host_id: &HostId) -> Option<&mut Stray> {
        self.strays
            .iter_mut()
            .find(|stray| stray.at == at && stray.host_id == *host_id)
    }

    /// The daemon applied the stray's `Kill`, or says that the attempt ended.
    fn stray_answered(&mut self, at: AttemptRef, host_id: &HostId) {
        self.strays
            .retain(|stray| !(stray.at == at && stray.host_id == *host_id));
    }

    /// A revoked host gets no session again, and nobody can tell it anything.
    ///
    /// A lost host that is still silent has no session to send a `Kill` on.
    /// If it returns, its `Register` names every attempt it runs, and each is
    /// answered with KILL (flow 5 §3.6), so nothing is owed to it (F5-J47).
    fn drop_strays_of_lost_hosts(&mut self) {
        let mut strays = std::mem::take(&mut self.strays);
        strays.retain(|stray| {
            self.hosts.get(&stray.host_id).is_some_and(|host| {
                let is_gone =
                    host.state == HostState::Lost && self.silence(host) >= knobs::HOST_LOST;
                !(is_gone || host.is_revoked())
            })
        });
        self.strays = strays;
    }

    fn set_revoke(&mut self, at: AttemptRef, fingerprint: &str, revoke: Revoke) {
        if let Some(token) = self
            .attempt_mut(at)
            .and_then(|a| a.tokens.iter_mut().find(|t| t.fingerprint == fingerprint))
        {
            token.revoke = Some(revoke);
        }
    }

    /// Runs `fold` on each landing record, with the rest of the state to read.
    fn each_landing(&mut self, mut fold: impl FnMut(&Self, &mut LandingRecord)) {
        let mut landings = std::mem::take(&mut self.landings);
        for record in &mut landings {
            fold(self, record);
        }
        self.landings = landings;
    }

    /// Folds what GitHub shows of one pull request. A merge can come too late for the undo of
    /// an option, and that is settled after the fold: other merges have a say in it, and
    /// [`Self::each_landing`] hides them.
    fn landing_shown(&mut self, pr: &PrRef, fold: impl Fn(&Self, &mut LandingRecord)) {
        let is_merged = |state: &Self| {
            let record = state.landing(pr);
            record.is_some_and(|it| it.state == LandingState::Merged)
        };
        let was_merged = is_merged(self);
        self.each_landing(|state, record| {
            if record.pr == *pr {
                fold(state, record);
            }
        });
        if was_merged || !is_merged(self) {
            return;
        }
        let row = self.landing(pr).and_then(|it| self.tasks.get(&it.task_id));
        let late = row.into_iter().flat_map(|row| self.too_late_for(row));
        let late = late.map(|old| old.decision_id.clone()).collect();
        if let Some(record) = self.landings.iter_mut().find(|it| it.pr == *pr) {
            record.too_late_for = late;
        }
    }

    fn landing_at_head(&mut self, pr: &PrRef, head_sha: &str) -> Option<&mut LandingRecord> {
        self.landings
            .iter_mut()
            .find(|l| l.pr == *pr && l.head_sha == head_sha)
    }

    fn task_created(&mut self, seq: u64, e: &TaskCreated) {
        self.next_task_no = self.next_task_no.max(e.task_id.0 + 1);
        if let TaskSource::Surgery { surgery_id } = e.source {
            self.surgery_filed(surgery_id, e.task_id);
        }
        self.hands_the_undo_on(e);
        let mut deps = BTreeMap::new();
        for edge in &e.deps {
            add_edge(&mut deps, *edge);
        }
        self.tasks.entry(e.task_id).or_insert_with(|| Task {
            task_id: e.task_id,
            repo: e.repo.clone(),
            title: e.title.clone(),
            text: e.text.clone(),
            kind: e.kind,
            goal: e.goal,
            priority: e.priority,
            footprint: e.footprint.clone(),
            required_tags: e.required_tags.clone(),
            deps,
            needs: e.needs.clone(),
            source: e.source.clone(),
            evidence: Vec::new(),
            fix_of: e.fix_of.clone(),
            copy_of: None,
            rulings: e.rulings.clone(),
            covers: e.covers.clone(),
            fault_of: e.fault_of,
            ran_with: Vec::new(),
            state: TaskState::QUEUED,
            current_job: None,
            jobs: Vec::new(),
            prs: Vec::new(),
            pr_intent: None,
            unstick: None,
            unstuck_for: None,
            drop: None,
            backoff_step: 0,
            infra_streak: 0,
            brief: Brief::default(),
            cleanups: Vec::new(),
            created_seq: seq,
            held: None,
        });
    }

    fn attempt_created(&mut self, e: &AttemptCreated) {
        let now = self.now;
        let Some(job) = self.jobs.get_mut(&e.at.job_id) else {
            return;
        };
        let pool = self
            .config
            .tiers
            .get(&job.tier)
            .into_iter()
            .flatten()
            .find(|choice| choice.runtime == e.runtime && choice.model == e.model)
            .and_then(|choice| choice.pool.clone());
        let paced = pool.as_ref().filter(|_| e.paced);
        if let Some(pool) = paced.and_then(|pool| self.pools.get_mut(pool)) {
            pool.paced_start(e.at, now);
        }
        match &mut job.owner {
            Owner::Task { task_id, .. } => {
                if let Some(task) = self.tasks.get_mut(task_id) {
                    task.held = None;
                    if e.reason == AttemptReason::Unstick {
                        task.unstuck_for = task.unstick.take().map(|asked| asked.reason);
                    }
                }
            }
            Owner::Own { wait, .. } => wait.held = None,
        }
        job.attempts.push(Attempt {
            no: e.at.attempt,
            host_id: e.host_id.clone(),
            runtime: e.runtime.clone(),
            model: e.model.clone(),
            pool,
            reason: e.reason,
            state: AttemptState::Assigned,
            created_at: now,
            reservation: None,
            accepted_boot_id: None,
            accepted_at: None,
            run: None,
            session_ref: None,
            last_activity: None,
            open_tool_calls: BTreeSet::new(),
            turns: 0,
            context_tokens: 0,
            total_tokens: 0,
            peaks: Size::default(),
            limit: None,
            kill_asked: false,
            kill_ordered: None,
            handover: Handover::NotAsked,
            result: None,
            death_report: None,
            exit: None,
            refused: None,
            api_errors: None,
            reported_head_sha: None,
            tokens: Vec::new(),
            mint_pending: false,
            token_requested: false,
        });
    }

    fn attempt_rejected(&mut self, e: &AttemptRejected) {
        self.stray_answered(e.at, &e.host_id);
        let Some(attempt) = self.attempt_of(&e.host_id, e.at) else {
            return;
        };
        // A `Reject` arrives before the runtime starts (J81).
        if !matches!(
            attempt.state,
            AttemptState::Assigned | AttemptState::Accepted
        ) {
            return;
        }
        attempt.state = AttemptState::Rejected { reason: e.reason };
        // It stays pending only for a first token (F5-J63).
        attempt.mint_pending &= attempt.tokens.is_empty();
        let runtime = attempt.runtime.clone();
        // It ran nothing, so it is no start for slow mode (F4-J31).
        for pool in self.pools.values_mut() {
            pool.paced_starts.retain(|start| start.of != e.at);
        }
        // A row is requeued by the rule that handles the reject. A job that
        // waits itself is a candidate again on the next tick, or after the
        // backoff of a reject that counts (§7.1).
        let now = self.now;
        if let Some(wait) = self.wait_of_mut(e.at.job_id) {
            let pause = if e.reason.counts() {
                wait.rejects += 1;
                knobs::backoff(wait.rejects - 1, e.at.job_id.0)
            } else {
                knobs::TICK
            };
            wait.not_before = Some(now + pause);
        }
        // Until the next heartbeat reports it available again, so placement
        // does not pick the same host at once.
        if e.reason == RejectReason::RuntimeUnavailable
            && let Some(info) = self
                .hosts
                .get_mut(&e.host_id)
                .and_then(|host| host.registration.as_mut())
                .and_then(|r| r.runtimes.iter_mut().find(|info| info.runtime == runtime))
        {
            info.available = false;
        }
    }

    fn attempt_started(&mut self, e: &AttemptStarted) {
        let now = self.now;
        let stray = match self.attempt_of(&e.host_id, e.at) {
            Some(attempt)
                if matches!(
                    attempt.state,
                    AttemptState::Assigned | AttemptState::Accepted
                ) =>
            {
                attempt.state = AttemptState::Running;
                attempt.last_activity = Some(now);
                attempt.run = Some(Run {
                    started_at: now,
                    pgid: e.pgid,
                    pid: e.pid,
                    worktree_path: e.worktree_path.clone(),
                    branch: e.branch.clone(),
                    base_sha: e.base_sha.clone(),
                });
                false
            }
            Some(attempt) => !attempt.state.is_live(),
            None => true,
        };
        self.note_stray(stray, e.at, &e.host_id);
        if !stray && let Some(task) = self.task_of_mut(e.at.job_id) {
            task.brief.started_at.get_or_insert(now);
            task.brief.worktree = Some(e.worktree_path.clone());
            task.brief.branch = Some(e.branch.clone());
        }
    }

    /// The reset of a limit that a host reported: no later than a whole window
    /// of the longest kind from now.
    fn limit_reset(&self, reset_at: Option<Timestamp>) -> Option<Timestamp> {
        reset_at.map(|at| at.min(self.now + PaceWindow::SevenD.span()))
    }

    /// The most bytes of a brief under the rules that recorded these events.
    fn brief_max(&self) -> usize {
        let since = BRIEF_MAX_BYTES_SINCE;
        let limited = self
            .boot
            .as_ref()
            .is_some_and(|boot| boot.rules_version >= since);
        if limited {
            knobs::BRIEF_MAX_BYTES
        } else {
            usize::MAX
        }
    }

    fn brief_updated(&mut self, e: &BriefUpdated) {
        let max = self.brief_max();
        let live = self
            .attempt_of(&e.host_id, e.at)
            .is_some_and(|a| a.state.is_live());
        let task = self.task_of_mut(e.at.job_id);
        let outcome = match task {
            // Refusal 6: only the current attempt writes, and only its own brief.
            Some(task) if live && task.task_id.to_string() == e.brief_key => {
                task.brief.update(&e.ops, e.ts_host, max)
            }
            _ => Err(vec![format!(
                "{} may not write brief {}",
                e.at, e.brief_key
            )]),
        };
        if let Err(errors) = outcome {
            self.brief_refusals.push(BriefRefusal {
                at: e.at,
                brief_key: e.brief_key.clone(),
                request_id: e.request_id.clone(),
                errors,
            });
        }
    }

    fn result_mut(&mut self, at: AttemptRef) -> Option<&mut ReceivedResult> {
        self.attempt_mut(at)?.result.as_mut()
    }

    fn result_applied(&mut self, e: &ResultApplied) {
        let outcome = e.outcome.of_a_row();
        if outcome.is_some_and(|outcome| outcome != WorkerOutcome::Checkpoint) {
            self.run_measured(e.at);
        }
        let Some(attempt) = self.attempt_mut(e.at) else {
            return;
        };
        let Some(outcome) = outcome else {
            // It ends its job and leaves no brief behind.
            attempt.state = AttemptState::Ended;
            // The judgment holds what the core keeps of a review.
            attempt.result = None;
            return;
        };
        // A checkpoint is a planned death: its `death.classified` follows.
        if outcome != WorkerOutcome::Checkpoint {
            attempt.state = AttemptState::Ended;
        }
        let Some(received) = &attempt.result else {
            return;
        };
        let head = received
            .attestation
            .as_ref()
            .map(|a| a.remote_head_sha.clone());
        let taken = Taken(&received.payload);
        let last = taken.brief_final();
        let named = taken.branch().is_some();
        let findings = match e.outcome {
            Applied::Research => taken.findings(),
            Applied::Worker { .. }
            | Applied::Fixer { .. }
            | Applied::Review { .. }
            | Applied::DecisionDrafter
            | Applied::Judge { .. }
            | Applied::Investigator
            | Applied::RedInvestigator => None,
        };
        // The fence of §3.7 lands the head that the attempt speaks for: the
        // one it named, or the one it started from and left in place. Any
        // other head on the branch is somebody else's push (F5-J60). An investigator
        // names a head that it need not speak for, and `pr.head_attested` says when it
        // does (F5-J156).
        let speaks = e.outcome != Applied::RedInvestigator
            && outcome == WorkerOutcome::Finish
            && (named || attempt.unmoved_head().is_some());
        if speaks {
            attempt.reported_head_sha.clone_from(&head);
        }
        let max = self.brief_max();
        if let Some(task) = self.task_of_mut(e.at.job_id) {
            if let Some(last) = last {
                task.brief.merge_final(&last, max);
            }
            if findings.is_some() {
                task.brief.findings = findings;
            }
            if let Some(head) = head {
                task.brief.state.head_sha = Some(head);
            }
            task.brief.last_failure = None;
            task.backoff_step = 0;
            task.infra_streak = 0;
            // Its own head is newer than that of every fix row before it
            // (F6-J160).
            if speaks {
                let owner = task.task_id;
                let records = self.landings.iter_mut();
                for record in records.filter(|record| record.task_id == owner) {
                    record.attested = None;
                }
            }
        }
    }

    fn death_classified(&mut self, e: &DeathClassified) {
        // A death at the kill deadline releases nothing (F5-J55), and the
        // run is over for the idle clock all the same.
        self.last_run_end = Some(self.now);
        let Some(attempt) = self.attempt_mut(e.at) else {
            return;
        };
        attempt.state = AttemptState::Dead {
            cause: e.cause,
            counted: e.counted,
        };
        // It stays pending only for a first token (F5-J63).
        attempt.mint_pending &= attempt.tokens.is_empty();

        // Nothing applies it now. It is not dropped when it comes after a
        // reported death: version 1 of the rules applied such a result, and
        // the fold of `result.applied` reads it.
        attempt.result = None;
        let schema_errors = attempt
            .death_report
            .as_ref()
            .map(|r| r.schema_errors.clone());
        if let Some(job) = self.jobs.get_mut(&e.at.job_id)
            && e.counted
        {
            job.counted_deaths += 1;
        }
        if e.cause == Cause::InvalidResult
            && let Some(schema_errors) = schema_errors
        {
            let failure = crate::brief::LastFailure {
                kind: "invalid-result".into(),
                schema_errors,
            };
            self.failed(e.at.job_id, failure);
        }
        if let Some(wait) = self.wait_of_mut(e.at.job_id) {
            wait.not_before = e.next_attempt_at;
            wait.infra_streak = if e.cause.is_infrastructure() {
                wait.infra_streak + 1
            } else {
                0
            };
            if matches!(e.cause, Cause::Network | Cause::Unknown) {
                wait.backoff_step += 1;
            }
        }
        let Some(task) = self.task_of_mut(e.at.job_id) else {
            return;
        };
        task.infra_streak = if e.cause.is_infrastructure() {
            task.infra_streak + 1
        } else {
            0
        };
        if matches!(e.cause, Cause::Network | Cause::Unknown) {
            task.backoff_step += 1;
        }
    }

    /// The job goes on from the deaths that still count. The cause that each
    /// death was classified with stays, because it says what the core knows of
    /// the run.
    fn deaths_excused(&mut self, e: &DeathsExcused) {
        let Some(job) = self.jobs.get_mut(&e.job_id) else {
            return;
        };
        for attempt in &mut job.attempts {
            if let AttemptState::Dead { counted, .. } = &mut attempt.state
                && e.excused.iter().any(|death| death.attempt == attempt.no)
            {
                *counted = false;
            }
        }
        job.counted_deaths = u32::try_from(job.counted().count()).unwrap_or(u32::MAX);
        job.state = JobState::Active;
        job.finished_at = None;
        // Its next run makes a new directory, also on a host that removed the old ones.
        if let Owner::Task { cleanups, .. } = &mut job.owner {
            cleanups.clear();
        }
        // As after a death that the core itself put down to the network.
        let is_network = e.excused.iter().any(|death| death.cause == Cause::Network);
        if let Some(task) = self.tasks.get_mut(&e.task_id).filter(|_| is_network) {
            task.backoff_step += 1;
        }
    }

    fn pr_linked(&mut self, e: &TaskPrLinked) {
        let pr = PrRef {
            repo: e.repo.clone(),
            number: e.number,
        };
        let Some(task) = self.tasks.get_mut(&e.task_id) else {
            return;
        };
        if task.prs.contains(&pr) {
            return;
        }
        let head_sha = task
            .pr_intent
            .take()
            .map(|intent| intent.head_sha)
            .unwrap_or_default();
        task.prs.push(pr.clone());
        task.brief.state.pr = Some(pr.clone());
        // A PR that was closed and opened again starts afresh (F6-J53).
        self.landings.retain(|landing| landing.pr != pr);
        self.landings.push(LandingRecord {
            pr,
            task_id: e.task_id,
            head_sha,
            head_seq: None,
            state: LandingState::Open,
            observation: None,
            unreadable: None,
            files_unknown_since: Some(self.now),
            arm_requested: false,
            auto_merge: AutoMerge::Off,
            disarm_requested: None,
            close: None,
            closed_at: None,
            arm_ended: None,
            was_queued: false,
            removals: Removals {
                latest: LastRemoval::Unknown,
                next: NextRemoval::FromBefore,
                is_named: false,
                entered_at: None,
                taken_out_from: None,
                gone_at: None,
                is_in_doubt: false,
                rearmed: Vec::new(),
            },
            was_armed: false,
            unqueued: None,
            unqueued_arms: 0,
            merged_unreviewed: None,
            too_late_for: BTreeSet::new(),
            runs_at_merge: BTreeMap::new(),
            attested: None,
            refusal: None,
            review_posts: Vec::new(),
        });
    }
}

fn keep_last<T>(values: &mut Vec<T>, kept: usize, value: T) {
    values.push(value);
    if values.len() > kept {
        values.remove(0);
    }
}

/// F4-J23: one edge to a task, and `done` wins.
fn add_edge(deps: &mut BTreeMap<TaskId, Until>, edge: Edge) {
    let until = deps.entry(edge.task_id).or_insert(edge.until);
    *until = edge.until.max(*until);
}
