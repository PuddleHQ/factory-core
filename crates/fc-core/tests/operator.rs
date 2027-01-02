//! The Operator service as the `core` CLI calls it: each command checked at
//! the boundary, recorded under its key with the actor of its token, and the
//! status of what the writer holds.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use clap::Parser as _;
use fc_cli::Cli;
use fc_core::config::{OperatorActor, OperatorToken, token_hash};
use fc_core::convert::{proto_time, render_prompt};
use fc_core::operator::OperatorService;
use fc_core::writer::{Writer, now};
use fc_domain::binding::Waiter;
use fc_domain::decision::{Bounded, DecisionSource};
use fc_domain::model::{
    AttemptReason, AttestedBy, BlockedReason, BranchAttestation, Cause, Check, CloseReason,
    Conclusion, CoreConfig, DepCause, DirectRepair, Edge, Effect, Exit, Footprint, HostLoad,
    HostProperties, JobKind, JobOutcome, JobState, LastRemoval, MergeState, Mergeable, PrState,
    Priority, Protocol, RejectReason, Resources, ReviewSubject, RuntimeChoice, RuntimeInfo,
    SampleSource, StopScope, StoreChange, SurgeryMode, TaskClass, TaskKind, TaskSource, TaskState,
    Taskless, TasklessWork, Tier, Totals, TransitionCause, UsageWindow, Work,
};
use fc_domain::payload::{
    AttemptAccepted, AttemptCreated, AttemptKillRequested, AttemptRejected, AttemptStarted,
    CoreBooted, CoreCrashLooped, DeathClassified, DeathReported, DecisionRaised, EffectFailed,
    EffectRetried, HostEnrolled, HostHeartbeat, HostRegistered, HostRevoked, JobCreated,
    JobFinished, PrClose, PrClosed, PrObserved, PrReadBack, RepoEnrolled, RepoSettingsApplied,
    ResultReceived, StopCleared, StopSet, SurgeryOpened, TaskCreated, TaskDepChanged,
    TaskDropRequested, TaskPriorityChanged, TaskStateChanged, TaskUnstuck, TickClock, TickTrigger,
    TokenMinted, UsageSampled,
};
use fc_domain::state::Owner;
use fc_domain::{
    Actor, AttemptRef, Bp, Event, EventBody, HostId, JobId, PoolId, PrRef, RepoName, RuntimeName,
    Span, State, TaskId, Timestamp, Unsettled, knobs,
};
use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::Operator;
use fc_store::{NewEvent, Step};
use fc_testkit::TestDb;
use std::collections::BTreeSet;
use tonic::{Code, Request};

const USER: &str = "fco_user";

fn host() -> HostId {
    HostId("work-1".into())
}
const DRIVER: &str = "fco_driver";
const PASSED: Option<Conclusion> = Some(Conclusion::Success);
const FAILED: Option<Conclusion> = Some(Conclusion::Failure);
/// Red, and only a person can start the check again: the core starts no fix
/// round for it.
const STOPPED: Option<Conclusion> = Some(Conclusion::Cancelled);

struct Core {
    db: TestDb,
    writer: Writer,
    service: OperatorService,
}

async fn core_in(dev_mode: bool) -> Core {
    core_with(dev_mode, &[Tier::Standard], &[]).await
}

/// The `job.created` of a review of the PR `pr` at "aaa".
fn review_created(job_id: u64, pr: u64, priority: Option<Priority>) -> EventBody {
    EventBody::JobCreated(JobCreated {
        job_id: JobId(job_id),
        work: Work::Taskless(Taskless {
            work: TasklessWork::Review {
                subject: ReviewSubject {
                    repo: RepoName("acme/widgets".into()),
                    pr,
                    head_sha: "aaa".into(),
                },
            },
            priority,
        }),
        tier: Tier::Complex,
        limits: knobs::READER_LIMITS,
        schema: knobs::REVIEW_SCHEMA.into(),
    })
}

/// A review of the PR `pr` at "aaa" that failed at the relaunch cap long ago.
fn failed_review(job_id: u64, pr: u64) -> Vec<EventBody> {
    let mut log = vec![review_created(job_id, pr, None)];
    for attempt in 1..=3 {
        let at = AttemptRef {
            job_id: JobId(job_id),
            attempt,
        };
        log.push(EventBody::AttemptCreated(AttemptCreated {
            at,
            host_id: host(),
            runtime: RuntimeName("claude-cli".into()),
            model: "sonnet".into(),
            reason: AttemptReason::First,
            paced: true,
        }));
        log.push(EventBody::DeathClassified(DeathClassified {
            at,
            cause: Cause::BudgetExceeded,
            attested_by: AttestedBy::Daemon,
            counted: true,
            next_attempt_at: None,
        }));
    }
    log.push(EventBody::JobFinished(JobFinished {
        job_id: JobId(job_id),
        outcome: JobOutcome::Failed,
    }));
    log
}

/// A core that starts on `log`, and whose `tiers` all run on `claude-cli`.
async fn core_with(dev_mode: bool, tiers: &[Tier], log: &[EventBody]) -> Core {
    core_with_pool(dev_mode, tiers, log, None).await
}

/// A core and a host whose workers use the pool `sub`.
async fn core_on_pool() -> Core {
    let core = core_with_pool(true, &[Tier::Standard], &[], Some("sub")).await;
    core.ready().await;
    core
}

async fn core_with_pool(
    dev_mode: bool,
    tiers: &[Tier],
    log: &[EventBody],
    pool: Option<&str>,
) -> Core {
    core_with_step(dev_mode, tiers, log, pool, fc_domain::step).await
}

async fn core_with_step(
    dev_mode: bool,
    tiers: &[Tier],
    log: &[EventBody],
    pool: Option<&str>,
    step: Step,
) -> Core {
    core_for(dev_mode, tiers, log, pool, step, None).await
}

fn tokens() -> Vec<OperatorToken> {
    let of = |(actor, token)| OperatorToken {
        actor,
        hash: token_hash(token),
    };
    [(OperatorActor::User, USER), (OperatorActor::Driver, DRIVER)]
        .map(of)
        .into()
}

/// `factory_repo` is the repository that gets the bugs of the surgeries.
async fn core_for(
    dev_mode: bool,
    tiers: &[Tier],
    log: &[EventBody],
    pool: Option<&str>,
    step: Step,
    factory_repo: Option<&str>,
) -> Core {
    let db = fc_testkit::test_db().await;
    db.append(log).await;
    let mut store = db.store().await.with_step(step);
    let state = store.load_state().await.unwrap();
    let booted = CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: now(),
        rules_version: fc_domain::RULES_VERSION,
        config: CoreConfig {
            tiers: tiers
                .iter()
                .map(|tier| {
                    let choice = RuntimeChoice {
                        runtime: RuntimeName("claude-cli".into()),
                        model: "sonnet".into(),
                        pool: pool.map(PoolId::from),
                    };
                    (*tier, vec![choice])
                })
                .collect(),
        },
    };
    let writer = Writer::start(store, state, booted).await.unwrap();
    let service = OperatorService::new(
        writer.clone(),
        tokens(),
        dev_mode,
        factory_repo.map(RepoName::from),
    );
    Core {
        db,
        writer,
        service,
    }
}

async fn core() -> Core {
    core_in(true).await
}

/// A core with a runtime and a host for reviews too, on a repo that requires
/// them.
async fn reviewing_core() -> Core {
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &[]).await;
    core.ready().await;
    core.require(&["ci", "review"]).await;
    core
}

fn request<T>(token: &str, message: T) -> Request<T> {
    let mut request = Request::new(message);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    request
}

/// The status of a refused call: its code and message.
fn refusal<T: std::fmt::Debug>(result: Result<T, tonic::Status>) -> (Code, String) {
    let status = result.unwrap_err();
    (status.code(), status.message().to_owned())
}

impl Core {
    /// The event recorded under the operator key `key`.
    async fn recorded(&self, key: &str) -> Event {
        let key = format!("op/{key}");
        self.db
            .store()
            .await
            .load_events()
            .await
            .unwrap()
            .into_iter()
            .find(|e| e.idem_key.as_deref() == Some(key.as_str()))
            .unwrap()
    }

    async fn submit(&self, body: EventBody) {
        self.writer
            .submit(NewEvent::new(Actor::Daemon(host()), body))
            .await
            .unwrap();
    }

    /// An enrolled repo whose settings are applied, and `work-1` online
    /// with room for every task.
    async fn ready(&self) {
        self.ready_with(Some(2)).await;
    }

    /// The ruleset of the repo requires `checks`.
    async fn require(&self, checks: &[&str]) {
        self.submit(EventBody::RepoSettingsApplied(RepoSettingsApplied {
            repo: RepoName("acme/widgets".into()),
            ruleset: "factory".into(),
            required_checks: checks.iter().map(|&check| check.to_owned()).collect(),
            auto_delete_branches: true,
            merge_queue: true,
        }))
        .await;
    }

    async fn ready_with(&self, max_jobs: Option<u32>) {
        self.repo_add("repo", "acme/widgets").await.unwrap();
        self.require(&["ci"]).await;
        let mut enrol = host_add("host", "work-1", "sub");
        enrol.get_mut().max_jobs = max_jobs;
        self.service.host_add(enrol).await.unwrap();
        self.register(2).await;
    }

    /// The daemon of `work-1` registers with this `protocol_minor`.
    async fn register(&self, minor: u32) {
        self.submit(EventBody::HostRegistered(HostRegistered {
            host_id: host(),
            boot_id: "work-1-boot".into(),
            daemon_version: "0.1.0".into(),
            protocol: Protocol { major: 1, minor },
            tags: ["linux".to_owned()].into(),
            resources: Resources {
                cores: 64,
                ram_mb: 262_144,
                disk_gb_free: 1_000,
                disk_gb_total: 2_000,
            },
            properties: HostProperties::default(),
            runtimes: vec![RuntimeInfo {
                runtime: RuntimeName("claude-cli".into()),
                version: "2.1".into(),
                available: true,
                slots: 8,
                probe_detail: String::new(),
            }],
            running: Vec::new(),
            finished: Vec::new(),
            spool: Vec::new(),
            last_cmd_seq_applied: 0,
        }))
        .await;
    }

    /// The current attempt of task `n`, as the writer holds it.
    fn current(&self, n: u64) -> AttemptRef {
        let state = self.writer.state();
        let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(n)]).unwrap();
        AttemptRef {
            job_id: job.job_id,
            attempt: attempt.no,
        }
    }

    /// Drives the current attempt of task `n` to running.
    async fn start(&self, n: u64) -> AttemptRef {
        self.start_at(self.current(n), &format!("task/T-{n}")).await
    }

    async fn start_at(&self, at: AttemptRef, branch: &str) -> AttemptRef {
        self.submit(EventBody::TokenMinted(TokenMinted {
            at,
            repo: RepoName("acme/widgets".into()),
            permissions: vec!["contents:write".into()],
            expires_at: None,
            fingerprint: format!("fp-{at}"),
        }))
        .await;
        self.submit(EventBody::AttemptAccepted(AttemptAccepted {
            host_id: host(),
            at,
            boot_id: "work-1-boot".into(),
        }))
        .await;
        self.submit(EventBody::AttemptStarted(AttemptStarted {
            host_id: host(),
            at,
            pgid: 4242,
            pid: 4243,
            worktree_path: format!("/work/{at}"),
            branch: branch.into(),
            base_sha: "0000".into(),
        }))
        .await;
        at
    }

    async fn die(&self, at: AttemptRef, cause: Cause) {
        self.die_until(at, cause, None).await;
    }

    async fn die_until(&self, at: AttemptRef, cause: Cause, limit_reset_at: Option<Timestamp>) {
        self.submit(EventBody::DeathReported(DeathReported {
            host_id: host(),
            at,
            cause,
            exit: Exit::default(),
            limit_reset_at,
            schema_errors: Vec::new(),
            wip_push: None,
            raw_tail_ref: None,
        }))
        .await;
    }

    /// Task `n` blocked at the relaunch cap: three counted deaths.
    async fn block_at_relaunch_cap(&self, n: u64) {
        for _ in 0..3 {
            let at = self.start(n).await;
            self.die(at, Cause::InvalidResult).await;
        }
    }

    async fn result(&self, at: AttemptRef, kind: &str, payload: serde_json::Value, head: &str) {
        self.result_on("task/T-1", at, kind, payload, head).await;
    }

    async fn result_on(
        &self,
        branch: &str,
        at: AttemptRef,
        kind: &str,
        payload: serde_json::Value,
        head: &str,
    ) {
        self.submit(EventBody::ResultReceived(ResultReceived {
            host_id: host(),
            at,
            payload: serde_json::json!({
                "schema": format!("{kind}/1"),
                "kind": kind,
                "payload": payload,
                "brief_final": {
                    "finished": "", "done": [], "verified": [], "decisions": [],
                    "dead_ends": [], "next_step": "none"
                }
            }),
            exit: Exit::default(),
            totals: Totals::default(),
            branch_absent: false,
            branch_attestation: Some(BranchAttestation {
                repo: RepoName("acme/widgets".into()),
                branch: branch.into(),
                remote_head_sha: head.into(),
                read_at: now(),
            }),
            result_resumed: false,
            raw_tail_ref: None,
        }))
        .await;
    }

    /// T-1 with its pull request acme/widgets#12 at `head`.
    async fn open_pr(&self, head: &str) {
        self.task_add(task("t1", "landing")).await.unwrap();
        self.finish_with_pr(1, 12, head).await;
    }

    /// The worker of task `n` finishes with acme/widgets#`number` at `head`.
    async fn finish_with_pr(&self, n: u64, number: u64, head: &str) {
        self.push(n, head).await;
        self.submit(EventBody::PrOpened(PrReadBack {
            task_id: TaskId(n),
            repo: RepoName("acme/widgets".into()),
            number,
            head_sha: head.into(),
        }))
        .await;
    }

    /// The current attempt of task `n` pushes `head` and finishes.
    async fn push(&self, n: u64, head: &str) {
        let at = self.start(n).await;
        let branch = format!("task/T-{n}");
        let finish = serde_json::json!({
            "outcome": "finish",
            "branch": {"name": branch, "head_sha": head},
            "pr": {"title": "ignored", "body_md": "Adds GET /health."}
        });
        self.result_on(&branch, at, "worker", finish, head).await;
    }

    /// The core's review of T-1's pull request acme/widgets#12 at `abc`.
    async fn review_a_pr(&self) -> JobId {
        self.open_pr("abc").await;
        self.observe(12, "abc", PASSED, false).await;
        self.review_of(12)
    }

    /// The newest attempt of `job`, driven to running.
    async fn start_review(&self, job: JobId) -> AttemptRef {
        self.start_at(self.newest(job), "").await
    }

    fn newest(&self, job: JobId) -> AttemptRef {
        AttemptRef {
            job_id: job,
            attempt: self.writer.state().jobs[&job].attempts.last().unwrap().no,
        }
    }

    async fn reject(&self, at: AttemptRef, reason: RejectReason) {
        self.submit(EventBody::AttemptRejected(AttemptRejected {
            host_id: host(),
            at,
            reason,
            detail: "fatal: could not read from remote".into(),
        }))
        .await;
    }

    /// Moves the core's clock to `at`. It never goes back.
    async fn clock(&self, at: Timestamp) {
        self.submit(EventBody::TickClock(TickClock {
            tick_no: self.writer.state().tick_no + 1,
            now: at,
            trigger: TickTrigger::Periodic,
        }))
        .await;
    }

    /// Moves the clock to the end of `job`'s backoff. The host sends
    /// heartbeats meanwhile, since a silent one gets no attempt.
    async fn wait_out_backoff(&self, job: JobId) {
        let end = self.backoff_of(job);
        while self.writer.state().now < end {
            let state = self.writer.state();
            let registration = state.hosts[&host()].registration.as_ref().unwrap();
            self.clock(end.min(state.now + Span::mins(5))).await;
            self.submit(EventBody::HostHeartbeat(HostHeartbeat {
                host_id: host(),
                load: HostLoad::default(),
                runtimes: registration.runtimes.clone(),
            }))
            .await;
        }
    }

    /// When the backoff of `job` ends.
    fn backoff_of(&self, job: JobId) -> Timestamp {
        let state = self.writer.state();
        let not_before = match &state.jobs[&job].owner {
            Owner::Own { wait, .. } => wait.not_before,
            Owner::Task { .. } => None,
        };
        not_before.unwrap()
    }

    async fn judgment_show(&self, id: &str) -> Result<pb::JudgmentShowReply, tonic::Status> {
        self.service
            .judgment_show(request(
                DRIVER,
                pb::JudgmentShowRequest {
                    judgment_id: id.into(),
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn repo_add(&self, key: &str, repo: &str) -> Result<pb::RepoAddReply, tonic::Status> {
        self.repo_add_on(key, repo, "main").await
    }

    async fn repo_add_on(
        &self,
        key: &str,
        repo: &str,
        branch: &str,
    ) -> Result<pb::RepoAddReply, tonic::Status> {
        self.service
            .repo_add(request(
                USER,
                pb::RepoAddRequest {
                    idempotency_key: key.into(),
                    repo: repo.into(),
                    integration_branch: branch.into(),
                    installation_id: None,
                    spec_paths: vec!["docs/spec.md".into()],
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn task_add(
        &self,
        request_body: pb::TaskAddRequest,
    ) -> Result<pb::TaskAddReply, tonic::Status> {
        self.service
            .task_add(request(DRIVER, request_body))
            .await
            .map(tonic::Response::into_inner)
    }

    /// The open surgery, or a new one that is evidence for `task`.
    async fn surgery_on(&self, task: &str) -> String {
        let state = self.writer.state();
        let open = state.surgeries.values().find(|s| s.closed.is_none());
        if let Some(open) = open {
            return open.surgery_id.to_string();
        }
        let mut rows = state.tasks.values();
        let Some(bug) = rows.find(|row| row.task_id.to_string() == task) else {
            return String::new();
        };
        let surgery_id = state.next_surgery_id();
        let opened = SurgeryOpened {
            surgery_id,
            reason: "it is stuck".into(),
            tried: "core effect retry".into(),
            same_as: Some(bug.task_id),
            bug_task: bug.task_id,
            repo: bug.repo.clone(),
            crash_loop: None,
            other_crash_loops: vec![],
            mode: SurgeryMode::Commands,
            repair: None,
        };
        self.submit(EventBody::SurgeryOpened(opened)).await;
        surgery_id.to_string()
    }

    /// Belongs to `surgery_on` of the task.
    async fn unstick(
        &self,
        key: &str,
        task: &str,
        reason: &str,
    ) -> Result<pb::TaskUnstickReply, tonic::Status> {
        self.service
            .task_unstick(request(
                USER,
                pb::TaskUnstickRequest {
                    idempotency_key: key.into(),
                    task_id: task.into(),
                    reason: reason.into(),
                    surgery_id: self.surgery_on(task).await,
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn drop_as(
        &self,
        token: &str,
        key: &str,
        task: &str,
        reason: &str,
    ) -> Result<pb::TaskDropReply, tonic::Status> {
        self.service
            .task_drop(request(
                token,
                pb::TaskDropRequest {
                    idempotency_key: key.into(),
                    task_id: task.into(),
                    reason: reason.into(),
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn set_priority_as(
        &self,
        token: &str,
        key: &str,
        task: &str,
        priority: &str,
    ) -> Result<pb::TaskSetPriorityReply, tonic::Status> {
        self.service
            .task_set_priority(request(
                token,
                pb::TaskSetPriorityRequest {
                    idempotency_key: key.into(),
                    task_id: task.into(),
                    priority: priority.into(),
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    /// Where the task stands after the command.
    async fn standing(&self, key: &str, task: &str, priority: &str) -> String {
        let reply = self.set_priority_as(DRIVER, key, task, priority).await;
        reply.unwrap().standing
    }

    async fn remove_dep(
        &self,
        key: &str,
        task: &str,
        dep: &str,
    ) -> Result<pb::TaskRemoveDepReply, tonic::Status> {
        self.service
            .task_remove_dep(request(
                DRIVER,
                pb::TaskRemoveDepRequest {
                    idempotency_key: key.into(),
                    task_id: task.into(),
                    dep: dep.into(),
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn effect_retry(
        &self,
        key: &str,
        reason: &str,
    ) -> Result<pb::EffectRetryReply, tonic::Status> {
        self.service
            .effect_retry(request(
                USER,
                pb::EffectRetryRequest {
                    idempotency_key: key.into(),
                    reason: reason.into(),
                },
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn stop_as(
        &self,
        token: &str,
        key: &str,
        [scope, until, reason]: [&str; 3],
    ) -> Result<pb::StopSetReply, tonic::Status> {
        let message = pb::StopSetRequest {
            idempotency_key: key.into(),
            scope: scope.into(),
            until: until.into(),
            reason: reason.into(),
        };
        let answer = self.service.stop_set(request(token, message)).await;
        answer.map(tonic::Response::into_inner)
    }

    async fn stop(&self, key: &str, stop: [&str; 3]) -> Result<pb::StopSetReply, tonic::Status> {
        self.stop_as(USER, key, stop).await
    }

    async fn clear_as(
        &self,
        token: &str,
        key: &str,
        scope: &str,
    ) -> Result<pb::StopClearReply, tonic::Status> {
        let message = pb::StopClearRequest {
            idempotency_key: key.into(),
            scope: scope.into(),
        };
        let answer = self.service.stop_clear(request(token, message)).await;
        answer.map(tonic::Response::into_inner)
    }

    async fn clear(&self, key: &str, scope: &str) -> Result<pb::StopClearReply, tonic::Status> {
        self.clear_as(USER, key, scope).await
    }

    /// GitHub shows the PR `pr` at `sha` with this outcome of `ci`.
    async fn observe(&self, pr: u64, sha: &str, ci: Option<Conclusion>, draft: bool) {
        self.submit(EventBody::GhPrObserved(PrObserved {
            repo: RepoName("acme/widgets".into()),
            pr,
            head_sha: sha.into(),
            base: "main".into(),
            state: PrState::Open,
            draft,
            mergeable: Mergeable::Mergeable,
            merge_state: MergeState::Clean,
            checks: vec![Check {
                name: "ci".into(),
                required: true,
                conclusion: ci,
                run_id: Some(1),
            }],
            auto_merge: false,
            queue_entry: None,
            last_removal: LastRemoval::Never,
            merge_commit_sha: None,
            changed_files: None,
            observed_at: now(),
        }))
        .await;
    }

    /// The active review of the PR `pr`.
    fn review_of(&self, pr: u64) -> JobId {
        let state = self.writer.state();
        let active = state.jobs.values().find(|job| {
            let Owner::Own { job: taskless, .. } = &job.owner else {
                return false;
            };
            let subject = taskless.work.review();
            job.state == JobState::Active && subject.is_some_and(|subject| subject.pr == pr)
        });
        active.unwrap().job_id
    }

    /// The job at work that looks into the deaths of a task.
    fn investigator(&self) -> JobId {
        let state = self.writer.state();
        let active = state.jobs.values().find(|job| {
            let Owner::Own { job: taskless, .. } = &job.owner else {
                return false;
            };
            job.state == JobState::Active && taskless.work.deaths().is_some()
        });
        active.unwrap().job_id
    }

    /// Three runs of the job without a task `job_id` go over their budget.
    async fn exhaust(&self, job_id: JobId) {
        for attempt in 1..=3 {
            let at = AttemptRef { job_id, attempt };
            self.start_at(at, "").await;
            self.die(at, Cause::BudgetExceeded).await;
        }
    }

    /// What the status says about the review of the one PR of task `n`.
    async fn review_status(&self, n: usize) -> String {
        self.status().await.tasks[n - 1].prs[0].review.clone()
    }

    async fn queue_as(&self, token: &str) -> Result<pb::QueueReply, tonic::Status> {
        let answer = self.service.queue(request(token, pb::QueueRequest {}));
        answer.await.map(tonic::Response::into_inner)
    }

    async fn status(&self) -> pb::StatusReply {
        self.service
            .status(request(USER, pb::StatusRequest {}))
            .await
            .unwrap()
            .into_inner()
    }
}

/// Whole seconds, as the core shows a time.
fn utc(at: Timestamp) -> String {
    proto_time(Timestamp(at.0 - at.0 % 1_000)).to_string()
}

fn task(key: &str, title: &str) -> pb::TaskAddRequest {
    pb::TaskAddRequest {
        idempotency_key: key.into(),
        repo: "acme/widgets".into(),
        title: title.into(),
        kind: "worker".into(),
        lane: Some(pb::task_add_request::Lane::Maintenance(true)),
        priority: "P2".into(),
        footprint_files: vec!["src/**".into()],
        footprint_area: "api".into(),
        tags: vec!["linux".into()],
        deps: Vec::new(),
        text: "Serve GET /health.".into(),
    }
}

#[tokio::test]
async fn a_call_without_a_known_operator_token_is_unauthenticated() {
    let core = core().await;
    assert_eq!(
        refusal(
            core.service
                .status(Request::new(pb::StatusRequest {}))
                .await
        ),
        (
            Code::Unauthenticated,
            "authorization: Bearer <token> is required".into()
        )
    );
    assert_eq!(
        refusal(
            core.service
                .status(request("fco_other", pb::StatusRequest {}))
                .await
        ),
        (Code::Unauthenticated, "unknown operator token".into())
    );
}

#[tokio::test]
async fn a_repo_is_enrolled_once_per_key_under_the_tokens_actor() {
    let core = core().await;
    let first = core.repo_add("k1", "acme/widgets").await.unwrap();
    let again = core.repo_add("k1", "acme/widgets").await.unwrap();
    assert_eq!(
        (again.event_seq, first.duplicate, again.duplicate),
        (first.event_seq, false, true)
    );
    let recorded = core.recorded("k1").await;
    assert_eq!(
        (recorded.seq, recorded.actor, recorded.body),
        (
            first.event_seq,
            Actor::User,
            EventBody::RepoEnrolled(RepoEnrolled {
                repo: RepoName("acme/widgets".into()),
                integration_branch: "main".into(),
                installation_id: None,
                spec_paths: vec!["docs/spec.md".into()],
                own: true,
            })
        )
    );
}

#[tokio::test]
async fn a_repo_must_be_owner_slash_repo() {
    let core = core().await;
    for bad in ["widgets", "acme/", "/widgets", "acme/widgets/x", "acme//x"] {
        assert_eq!(
            refusal(core.repo_add("k1", bad).await),
            (Code::InvalidArgument, format!("{bad:?} is not owner/repo"))
        );
    }
}

/// A name with `#`, or the name `.` or `..`, was enrolled, and no call to
/// GitHub could then reach the repo.
#[tokio::test]
async fn a_repo_is_one_that_github_can_name() {
    let core = core().await;
    let long_owner = format!("{}/widgets", "a".repeat(40));
    let long_name = format!("acme/{}", "w".repeat(101));
    for (bad, why) in [
        (
            "ac#me/widgets",
            "its owner has a character other than a letter, a digit, '-' or '_'",
        ),
        (
            "ac.me/widgets",
            "its owner has a character other than a letter, a digit, '-' or '_'",
        ),
        (
            "acme/wid#gets",
            "its name has a character other than a letter, a digit, '-', '_' or '.'",
        ),
        (
            "acme/wid gets",
            "its name has a character other than a letter, a digit, '-', '_' or '.'",
        ),
        ("acme/.", "its name is '.' or '..'"),
        ("acme/..", "its name is '.' or '..'"),
        ("acme/widgets.git", "its name ends in '.git'"),
        ("acme/widgets.GIT", "its name ends in '.git'"),
        ("acme/.git", "its name ends in '.git'"),
        (
            long_owner.as_str(),
            "its owner is longer than 39 bytes or its name longer than 100",
        ),
        (
            long_name.as_str(),
            "its owner is longer than 39 bytes or its name longer than 100",
        ),
    ] {
        assert_eq!(
            refusal(core.repo_add("k1", bad).await),
            (
                Code::InvalidArgument,
                format!("{bad:?} is not a repository on GitHub: {why}")
            )
        );
    }
    assert_eq!(core.writer.state().repos.len(), 0);

    let longest = format!("{}/{}", "a".repeat(39), "w".repeat(100));
    for (key, good) in [
        ("k1", "Acme-HQ_1/wid.gets_2-x"),
        ("k2", "acme/..."),
        ("k4", "acme/widgets.github"),
        ("k3", longest.as_str()),
    ] {
        core.repo_add(key, good).await.unwrap();
    }

    assert_eq!(
        core.writer.state().repos.keys().collect::<Vec<_>>(),
        [
            &RepoName("Acme-HQ_1/wid.gets_2-x".into()),
            &RepoName(longest.clone()),
            &RepoName("acme/...".into()),
            &RepoName("acme/widgets.github".into()),
        ]
    );
}

/// Only the command holds a name to the rule. A log that enrolled another
/// name before the rule replays to the state it had.
#[tokio::test]
async fn a_repo_name_enrolled_before_the_rule_still_replays() {
    let core = core().await;
    let old = RepoName("acme/wid#gets".into());
    core.submit(EventBody::RepoEnrolled(RepoEnrolled {
        repo: old.clone(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: Vec::new(),
        own: true,
    }))
    .await;

    let replayed = core.db.store().await.load_state().await.unwrap();

    assert_eq!(replayed.repos.keys().collect::<Vec<_>>(), [&old]);
    assert_eq!(replayed.repos, core.writer.state().repos);
}

/// The daemon holds every branch of an `Assign` to the same rule. A name
/// enrolled here that it refused made every dispatch for the repo a `Reject`.
#[tokio::test]
async fn an_integration_branch_is_a_branch_name_git_and_the_daemon_take() {
    let core = core().await;
    for (bad, why) in [
        ("-main", "starts with '-'"),
        ("release..1", "ends with '.', or has '..' or '@{'"),
        (
            "it's",
            "has one of | & ; < > ( ) $ ` \" ', which a shell reads",
        ),
    ] {
        assert_eq!(
            refusal(core.repo_add_on("k1", "acme/widgets", bad).await),
            (
                Code::InvalidArgument,
                format!(
                    "integration branch {bad:?} is not a branch name the factory takes: it {why}"
                )
            )
        );
    }
    assert_eq!(core.writer.state().repos.len(), 0);

    core.repo_add_on("k1", "acme/widgets", "release+1/@stable")
        .await
        .unwrap();

    let repos = &core.writer.state().repos;
    assert_eq!(
        repos[&RepoName("acme/widgets".into())].integration_branch,
        "release+1/@stable"
    );
}

#[tokio::test]
async fn a_command_needs_an_idempotency_key() {
    let core = core().await;
    assert_eq!(
        refusal(core.repo_add("", "acme/widgets").await),
        (
            Code::InvalidArgument,
            "an idempotency key is required".into()
        )
    );
}

#[tokio::test]
async fn an_installation_id_is_refused_in_the_dev_mode_and_kept_otherwise() {
    let with_installation = |key: &str| {
        request(
            USER,
            pb::RepoAddRequest {
                idempotency_key: key.into(),
                repo: "acme/widgets".into(),
                integration_branch: "main".into(),
                installation_id: Some(77),
                spec_paths: Vec::new(),
            },
        )
    };
    let dev = core_in(true).await;
    assert_eq!(
        refusal(dev.service.repo_add(with_installation("k1")).await),
        (
            Code::InvalidArgument,
            "the dev credential mode takes no --installation-id (J105)".into()
        )
    );
    let app = core_in(false).await;
    app.service.repo_add(with_installation("k1")).await.unwrap();
    assert_eq!(
        app.recorded("k1").await.body,
        EventBody::RepoEnrolled(RepoEnrolled {
            repo: RepoName("acme/widgets".into()),
            integration_branch: "main".into(),
            installation_id: Some(77),
            spec_paths: Vec::new(),
            own: true,
        })
    );
}

fn host_add(key: &str, name: &str, probe: &str) -> Request<pb::HostAddRequest> {
    request(
        DRIVER,
        pb::HostAddRequest {
            idempotency_key: key.into(),
            name: name.into(),
            tags: vec!["linux".into(), "gpu".into()],
            load_ceiling_pct: Some(70),
            max_jobs: Some(2),
            usage_probe_pool: probe.into(),
        },
    )
}

#[tokio::test]
async fn a_host_is_enrolled_with_a_token_shown_once() {
    let core = core().await;
    let first = core
        .service
        .host_add(host_add("k1", "work-1", "sub"))
        .await
        .unwrap()
        .into_inner();
    let token = first.enrolment_token.clone();
    let hex = token.strip_prefix("fch_").unwrap();
    assert!(
        hex.len() == 64
            && hex
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{token}"
    );
    let recorded = core.recorded("k1").await;
    assert_eq!(
        (recorded.seq, recorded.actor, recorded.body),
        (
            first.event_seq,
            Actor::Driver,
            EventBody::HostEnrolled(HostEnrolled {
                host_id: HostId("work-1".into()),
                name: "work-1".into(),
                tags: ["gpu".to_owned(), "linux".to_owned()].into(),
                token_hash: token_hash(&token),
                usage_probe_pool: Some(PoolId("sub".into())),
                load_ceiling_pct: Some(70),
                max_jobs: Some(2),
            })
        )
    );
    let again = core
        .service
        .host_add(host_add("k1", "work-1", "sub"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        again,
        pb::HostAddReply {
            event_seq: first.event_seq,
            duplicate: true,
            host_id: "work-1".into(),
            enrolment_token: String::new(),
        }
    );
    let second = core
        .service
        .host_add(host_add("k2", "work-2", ""))
        .await
        .unwrap()
        .into_inner();
    assert_ne!(second.enrolment_token, token);
    let EventBody::HostEnrolled(enrolled) = core.recorded("k2").await.body else {
        panic!("k2 records a host enrolment");
    };
    assert_eq!(enrolled.usage_probe_pool, None);
}

#[tokio::test]
async fn a_host_name_is_lowercase_letters_digits_and_dashes() {
    let core = core().await;
    for bad in ["", "Work-1", "work_1", "work 1", "wörk"] {
        assert_eq!(
            refusal(core.service.host_add(host_add("k1", bad, "")).await),
            (
                Code::InvalidArgument,
                format!("host name {bad:?} must be lowercase letters, digits and '-'")
            )
        );
    }
}

#[tokio::test]
async fn a_key_reused_for_another_command_answers_with_the_first_record() {
    let core = core().await;
    let repo = core.repo_add("k1", "acme/widgets").await.unwrap();
    let host = core
        .service
        .host_add(host_add("k1", "work-1", ""))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        host,
        pb::HostAddReply {
            event_seq: repo.event_seq,
            duplicate: true,
            host_id: "work-1".into(),
            enrolment_token: String::new(),
        }
    );
    let task = core.task_add(task("k1", "a title")).await.unwrap();
    assert_eq!(
        task,
        pb::TaskAddReply {
            event_seq: repo.event_seq,
            duplicate: true,
            task_id: String::new(),
        }
    );
}

#[tokio::test]
async fn a_task_is_created_with_the_next_id_once_per_key() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    let first = core
        .task_add(task("k1", "add a health endpoint"))
        .await
        .unwrap();
    let again = core
        .task_add(task("k1", "add a health endpoint"))
        .await
        .unwrap();
    assert_eq!(
        (first.task_id.as_str(), first.duplicate, again),
        (
            "T-1",
            false,
            pb::TaskAddReply {
                event_seq: first.event_seq,
                duplicate: true,
                task_id: "T-1".into(),
            }
        )
    );
    let recorded = core.recorded("k1").await;
    assert_eq!(
        (recorded.seq, recorded.actor, recorded.body),
        (
            first.event_seq,
            Actor::Driver,
            EventBody::TaskCreated(TaskCreated {
                task_id: TaskId(1),
                repo: RepoName("acme/widgets".into()),
                title: "add a health endpoint".into(),
                text: "Serve GET /health.".into(),
                kind: TaskKind::Worker,
                goal: None,
                priority: Priority::P2,
                footprint: Footprint {
                    files: vec!["src/**".into()],
                    area: "api".into(),
                },
                required_tags: ["linux".to_owned()].into(),
                deps: Vec::new(),
                needs: Vec::new(),
                source: TaskSource::Cli,
                fix_of: None,
                rulings: Vec::new(),
                covers: vec![],
                fault_of: None,
            })
        )
    );
}

/// The overlap gate compares paths as text, so a path that git writes in
/// another way would hold nobody and wait for nobody.
#[tokio::test]
async fn a_path_that_git_writes_in_another_way_is_refused_with_the_right_one() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    let add = async |key: &str, files: &[&str], area: &str| {
        let request = pb::TaskAddRequest {
            footprint_files: files.iter().map(ToString::to_string).collect(),
            footprint_area: area.into(),
            ..task(key, "t")
        };
        core.task_add(request).await
    };
    let refused = add("bad", &["src/b.rs", "./src/a.rs"], "api").await;
    assert_eq!(
        refusal(refused),
        (
            Code::InvalidArgument,
            "the footprint file `./src/a.rs` has the part . or .., and git writes a path without \
             them. Write `src/a.rs`"
                .to_owned()
        )
    );
    let good = ["src/a.rs", "Src/A b.rs", ".github/x..y", "src/**"];
    add("good", &good, " api ").await.unwrap();

    let EventBody::TaskCreated(created) = core.recorded("good").await.body else {
        panic!("a task is recorded");
    };
    assert_eq!(
        (created.task_id, created.footprint),
        (
            TaskId(1),
            Footprint {
                files: good.map(String::from).to_vec(),
                area: "api".into(),
            }
        )
    );
}

#[tokio::test]
async fn a_task_takes_its_priority_and_deps() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    for (n, priority) in ["P0", "P1", "P2", "P3"].into_iter().enumerate() {
        let added = core
            .task_add(pb::TaskAddRequest {
                priority: priority.into(),
                deps: if n == 0 {
                    Vec::new()
                } else {
                    vec!["T-1".into()]
                },
                ..task(priority, priority)
            })
            .await
            .unwrap();
        assert_eq!(added.task_id, format!("T-{}", n + 1));
    }
    let mut seen = Vec::new();
    for key in ["P0", "P1", "P2", "P3"] {
        let EventBody::TaskCreated(created) = core.recorded(key).await.body else {
            panic!("{key} records a task");
        };
        seen.push((created.priority, created.deps));
    }
    assert_eq!(
        seen,
        [
            (Priority::P0, vec![]),
            (Priority::P1, vec![Edge::done(TaskId(1))]),
            (Priority::P2, vec![Edge::done(TaskId(1))]),
            (Priority::P3, vec![Edge::done(TaskId(1))]),
        ]
    );
}

#[tokio::test]
async fn a_task_on_a_goal_is_checked_against_the_open_goals() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    for (goal, code, why) in [
        ("GL-1", Code::FailedPrecondition, "GL-1 is not an open goal"),
        (
            "g-1",
            Code::InvalidArgument,
            "expected an id like GL-<n>, got \"g-1\"",
        ),
        (
            "GL-01",
            Code::InvalidArgument,
            "\"GL-01\" is not an id: write GL-1",
        ),
    ] {
        let on_goal = pb::TaskAddRequest {
            lane: Some(pb::task_add_request::Lane::Goal(goal.into())),
            ..task("k1", "t")
        };
        assert_eq!(refusal(core.task_add(on_goal).await), (code, why.into()));
    }
}

#[tokio::test]
async fn a_task_is_checked_before_it_is_recorded() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    let cases = [
        (
            pb::TaskAddRequest {
                kind: "investigator".into(),
                ..task("k", "t")
            },
            "kind \"investigator\": the skeleton runs worker",
        ),
        (
            pb::TaskAddRequest {
                kind: "research".into(),
                ..task("k", "t")
            },
            "kind \"research\": the skeleton runs worker",
        ),
        // Only the core opens a round of repairs.
        (
            pb::TaskAddRequest {
                kind: "fixer".into(),
                ..task("k", "t")
            },
            "kind \"fixer\": the skeleton runs worker",
        ),
        (
            pb::TaskAddRequest {
                lane: None,
                ..task("k", "t")
            },
            "a task needs --goal <id> or --maintenance",
        ),
        (
            pb::TaskAddRequest {
                lane: Some(pb::task_add_request::Lane::Maintenance(false)),
                ..task("k", "t")
            },
            "a task needs --goal <id> or --maintenance",
        ),
        (
            pb::TaskAddRequest {
                priority: "P4".into(),
                ..task("k", "t")
            },
            "priority \"P4\" is not P0..P3",
        ),
        (task("k", "  "), "a task needs a title"),
        (
            pb::TaskAddRequest {
                deps: vec!["J-1".into()],
                ..task("k", "t")
            },
            "expected an id like T-<n>, got \"J-1\"",
        ),
    ];
    for (bad, why) in cases {
        assert_eq!(
            refusal(core.task_add(bad).await),
            (Code::InvalidArgument, why.into())
        );
    }
    let unknown_repo = pb::TaskAddRequest {
        repo: "acme/other".into(),
        ..task("k", "t")
    };
    assert_eq!(
        refusal(core.task_add(unknown_repo).await),
        (
            Code::FailedPrecondition,
            "acme/other is not an enrolled repo".into()
        )
    );
}

#[tokio::test]
async fn an_unstick_is_checked_and_recorded_for_a_blocked_task() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "add a health endpoint"))
        .await
        .unwrap();
    assert_eq!(
        refusal(core.unstick("u1", "1", "retry").await),
        (
            Code::InvalidArgument,
            "expected an id like T-<n>, got \"1\"".into()
        )
    );
    assert_eq!(
        refusal(core.unstick("u1", "T-1", " ").await),
        (Code::InvalidArgument, "an unstick needs --reason".into())
    );
    assert_eq!(
        refusal(core.unstick("u1", "T-1", "retry").await),
        (Code::FailedPrecondition, "T-1 has a live attempt".into())
    );
    core.block_at_relaunch_cap(1).await;
    // 256,001 bytes in fewer characters.
    let too_long = format!("{}x", "é".repeat(128_000));
    assert_eq!(
        refusal(core.unstick("u1", "T-1", &too_long).await),
        (
            Code::InvalidArgument,
            "the reason of an unstick has 256001 bytes, at most 256000".into()
        )
    );
    let first = core
        .unstick("u1", "T-1", "the flake is fixed")
        .await
        .unwrap();
    let again = core
        .unstick("u1", "T-1", "the flake is fixed")
        .await
        .unwrap();
    assert_eq!(
        (first.duplicate, again),
        (
            false,
            pb::TaskUnstickReply {
                event_seq: first.event_seq,
                duplicate: true,
                stopped_by: String::new(),
            }
        )
    );
    let recorded = core.recorded("u1").await;
    assert_eq!(
        (recorded.seq, recorded.actor, recorded.body),
        (
            first.event_seq,
            Actor::User,
            EventBody::TaskUnstuck(TaskUnstuck {
                task_id: TaskId(1),
                reason: "the flake is fixed".into(),
                surgery_id: Some(fc_domain::SurgeryId(1)),
            })
        )
    );
    // The next attempt was created, and its worker is told why.
    let state = core.writer.state();
    let unstuck = &state.tasks[&TaskId(1)];
    let prompt = render_prompt(&state, unstuck, &unstuck.brief);
    assert!(
        prompt.ends_with("## Unstick\n\nthe flake is fixed\n"),
        "{prompt}"
    );
}

#[tokio::test]
async fn an_unstick_takes_a_reason_of_256_000_bytes() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "add a health endpoint"))
        .await
        .unwrap();
    core.block_at_relaunch_cap(1).await;
    let longest = "x".repeat(256_000);

    core.unstick("u1", "T-1", &longest).await.unwrap();

    let state = core.writer.state();
    assert_eq!(state.tasks[&TaskId(1)].unstuck_for, Some(longest));
}

/// F5-J65: the next `Assign` of the task's review holds both.
#[tokio::test]
async fn a_task_takes_a_title_and_a_text_of_256_000_bytes_together() {
    let core = core().await;
    core.ready().await;
    let long = |key: &str, text: usize| pb::TaskAddRequest {
        text: "x".repeat(text),
        ..task(key, "title")
    };

    let refused = core.task_add(long("t1", 255_996)).await;
    core.task_add(long("t2", 255_995)).await.unwrap();

    assert_eq!(
        refusal(refused),
        (
            Code::InvalidArgument,
            "the title and the text of a task have 256001 bytes, at most 256000".to_owned()
        )
    );
    let state = core.writer.state();
    assert_eq!(state.tasks.len(), 1);
    assert_eq!(state.tasks[&TaskId(1)].text.len(), 255_995);
}

fn behind(key: &str, dep: &str) -> pb::TaskAddRequest {
    pb::TaskAddRequest {
        deps: vec![dep.into()],
        ..task(key, key)
    }
}

/// Who may drop a task is open question 2 of flow 4. Until the user answers,
/// both tokens may.
#[tokio::test]
async fn a_task_is_dropped_once_per_key_by_the_driver_and_by_the_user() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();
    for key in ["t2", "t3"] {
        core.task_add(behind(key, "T-1")).await.unwrap();
    }

    for (token, actor, key, name) in [
        (DRIVER, Actor::Driver, "d2", "T-2"),
        (USER, Actor::User, "d3", "T-3"),
    ] {
        let first = core.drop_as(token, key, name, "not needed").await.unwrap();
        let again = core.drop_as(token, key, name, "not needed").await.unwrap();
        let recorded = core.recorded(key).await;
        let reply = |duplicate| pb::TaskDropReply {
            event_seq: recorded.seq,
            duplicate,
            closes: vec![],
            unrepaired: String::new(),
        };
        assert_eq!([first, again], [reply(false), reply(true)]);
        assert_eq!(recorded.actor, actor);
        assert_eq!(
            recorded.body,
            EventBody::TaskDropRequested(TaskDropRequested {
                task_id: name.parse().unwrap(),
                reason: "not needed".into(),
            })
        );
        assert_eq!(
            refusal(core.drop_as(token, "new", name, "not needed").await),
            (
                Code::FailedPrecondition,
                format!("{name} is dropped already")
            )
        );
    }

    let dropped = &core.status().await.tasks[1];
    assert_eq!(
        (dropped.state.as_str(), dropped.drop_reason.as_str()),
        ("dropped", "not needed")
    );
    assert_eq!(
        refusal(core.drop_as("fco_other", "x", "T-1", "no").await),
        (Code::Unauthenticated, "unknown operator token".into())
    );
}

/// The person who drops a repair wants no other one (F6-J171), and the pull
/// request stays open.
#[tokio::test]
async fn the_drop_of_a_repair_names_the_pull_request_that_the_core_repairs_no_more() {
    let core = core().await;
    core.ready().await;
    core.open_pr("abc").await;
    core.observe(12, "abc", FAILED, false).await;
    // Somebody started the check again, before a daemon could take the repair.
    core.observe(12, "abc", None, false).await;
    let waits = core.status().await.tasks[1].wait.clone();

    let first = core.drop_as(DRIVER, "d1", "T-2", "no").await.unwrap();
    let again = core.drop_as(DRIVER, "d1", "T-2", "no").await.unwrap();

    assert_eq!(
        waits,
        "waits for the checks of acme/widgets#12, which is not red now"
    );
    for reply in [first, again] {
        assert_eq!(reply.unrepaired, "acme/widgets#12");
        assert_eq!(reply.closes, Vec::<String>::new());
    }
}

/// The answer names the pull request that the core closes, also under the key
/// again. The status says what became of it.
#[tokio::test]
async fn a_drop_names_the_pull_requests_that_the_core_closes() {
    let core = core().await;
    core.ready().await;
    core.open_pr("abc").await;
    core.observe(12, "abc", FAILED, false).await;
    core.unstick("u1", "T-1", "it is red").await.unwrap();
    core.die(core.current(1), Cause::Network).await;

    let first = core.drop_as(DRIVER, "d1", "T-1", "no").await.unwrap();
    let again = core.drop_as(DRIVER, "d1", "T-1", "no").await.unwrap();
    let while_owed = core.status().await.tasks[0].prs[0].close.clone();
    core.submit(EventBody::EffectFailed(EffectFailed {
        effect: Effect::ClosePr {
            task_id: TaskId(1),
            pr: PrRef {
                repo: RepoName("acme/widgets".into()),
                number: 12,
            },
        },
        refusals: 12,
        failing_s: 1_100,
        reason: "GitHub answered 403".into(),
    }))
    .await;
    let given_up = core.status().await.tasks[0].prs[0].close.clone();
    core.submit(EventBody::EffectRetried(EffectRetried {
        reason: "the login may write now".into(),
    }))
    .await;
    let retried = core.status().await.tasks[0].prs[0].close.clone();
    core.submit(EventBody::PrClosed(PrClosed {
        close: PrClose {
            task_id: TaskId(1),
            repo: RepoName("acme/widgets".into()),
            number: 12,
            head_sha: "abc".into(),
            reason: CloseReason::Dropped,
        },
        merge_commit_sha: Some("m12".into()),
    }))
    .await;
    let after = core.status().await.tasks[0].clone();

    assert_eq!(first.closes, ["acme/widgets#12"]);
    assert_eq!(again.closes, first.closes);
    assert_eq!((first.duplicate, again.duplicate), (false, true));
    assert_eq!(
        [while_owed, given_up, retried],
        [
            "the core closes it",
            "the core gave up closing it: `core effect retry --reason <text>` tries it again",
            "the core closes it",
        ]
    );
    let pr = &after.prs[0];
    assert_eq!(
        [&after.state, &pr.landing_state, &pr.close],
        ["dropped", "merged", "merged before the core could close it"]
    );
}

#[tokio::test]
async fn a_drop_needs_a_task_id_and_a_reason_of_at_most_1000_characters() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();
    core.task_add(behind("t2", "T-1")).await.unwrap();
    let long = "é".repeat(1_001);

    for (name, reason, why) in [
        ("2", "no", "expected an id like T-<n>, got \"2\""),
        ("T-2", " \n", "a drop needs --reason"),
        (
            "T-2",
            long.as_str(),
            "a reason has at most 1000 characters, and this one has 1001",
        ),
    ] {
        assert_eq!(
            refusal(core.drop_as(DRIVER, "d", name, reason).await),
            (Code::InvalidArgument, why.into())
        );
    }
    let longest = "é".repeat(1_000);
    core.drop_as(DRIVER, "d", "T-2", &longest).await.unwrap();
    assert_eq!(core.status().await.tasks[1].drop_reason, longest);
}

/// A rule that creates a row on a tick, as a repair of a pull request does.
fn creates_the_first_row_on_a_tick(
    state: &mut State,
    input: &EventBody,
) -> Result<Vec<EventBody>, Unsettled> {
    let mut decided = fc_domain::step(state, input)?;
    let is_tick = matches!(input, EventBody::TickClock(_));
    if is_tick && !state.repos.is_empty() && state.tasks.is_empty() {
        let row = EventBody::TaskCreated(TaskCreated {
            task_id: state.next_task_id(),
            repo: RepoName("acme/widgets".into()),
            title: "of the core".into(),
            text: String::new(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P0,
            footprint: Footprint {
                files: Vec::new(),
                area: "api".into(),
            },
            required_tags: BTreeSet::new(),
            deps: Vec::new(),
            needs: Vec::new(),
            source: TaskSource::Cli,
            fix_of: None,
            rulings: Vec::new(),
            covers: vec![],
            fault_of: None,
        });
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: state.now,
            actor: Actor::Core,
            idem_key: None,
            body: row.clone(),
        });
        decided.push(row);
    }
    Ok(decided)
}

/// The id of a task is chosen after the tick of its command.
#[tokio::test]
async fn a_task_that_is_added_as_the_core_creates_one_gets_the_next_id() {
    let step = creates_the_first_row_on_a_tick;
    let core = core_with_step(true, &[], &[], None, step).await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    assert_eq!(core.writer.state().tasks.len(), 0);

    let added = core.task_add(task("t1", "of a person")).await.unwrap();
    let again = core.task_add(task("t1", "of a person")).await.unwrap();

    assert_eq!((added.task_id.as_str(), added.duplicate), ("T-2", false));
    assert_eq!((again.task_id.as_str(), again.duplicate), ("T-2", true));
    let titles: Vec<_> = core
        .writer
        .state()
        .tasks
        .iter()
        .map(|(id, row)| (id.0, row.title.clone()))
        .collect();
    assert_eq!(
        titles,
        [(1, "of the core".into()), (2, "of a person".into())]
    );
}

/// The log of an older core can hold a request that dropped nothing, after a
/// launch in its own tick. The command that is tried again under its key gets the
/// answer of that core.
#[tokio::test]
async fn a_retried_drop_that_dropped_nothing_is_answered_as_refused() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();
    let overtaken = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    });
    let input = NewEvent::new(Actor::Driver, overtaken).with_key("op/d1");
    let recorded = core.writer.submit(input).await.unwrap();
    let seq = recorded.events().last().unwrap().seq;

    let answer = refusal(core.drop_as(DRIVER, "d1", "T-1", "not needed").await);

    assert_eq!(
        answer,
        (
            Code::FailedPrecondition,
            format!(
                "event {seq} did not drop T-1: the task launched before the core applied it. \
                 Wait for the end of the run, then drop it again under a new key"
            )
        )
    );
}

fn key_of_another(event: &Event) -> (Code, String) {
    let seq = event.seq;
    (
        Code::FailedPrecondition,
        format!(
            "this request did nothing: the key was first used by event {seq}, with another \
             command or other arguments. Use a new key"
        ),
    )
}

#[tokio::test]
async fn a_key_of_another_command_drops_nothing_and_removes_no_dep() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();
    core.task_add(behind("t2", "T-1")).await.unwrap();
    core.task_add(behind("t3", "T-1")).await.unwrap();
    core.drop_as(DRIVER, "d", "T-2", "not needed")
        .await
        .unwrap();

    let before = core.status().await;

    let of_the_drop = key_of_another(&core.recorded("d").await);
    let of_the_add = key_of_another(&core.recorded("t3").await);
    for (key, task, reason, expected) in [
        ("d", "T-3", "not needed", &of_the_drop),
        ("d", "T-2", "another reason", &of_the_drop),
        ("t3", "T-3", "not needed", &of_the_add),
    ] {
        let refused = refusal(core.drop_as(DRIVER, key, task, reason).await);
        assert_eq!(refused, *expected, "{key} {task} {reason}");
    }
    assert_eq!(
        [
            refusal(core.remove_dep("d", "T-3", "T-1").await),
            refusal(core.remove_dep("t3", "T-3", "T-1").await),
        ],
        [of_the_drop, of_the_add]
    );
    let after = core.status().await;
    assert_eq!(after, before);
    assert_eq!(after.tasks[2].state, "queued");
}

#[tokio::test]
async fn a_dep_is_removed_once_per_key() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();
    core.task_add(behind("t2", "T-1")).await.unwrap();
    for (name, dep) in [("2", "T-1"), ("T-2", "1")] {
        let refused = refusal(core.remove_dep("r", name, dep).await);
        assert_eq!(refused.0, Code::InvalidArgument);
    }
    assert_eq!(
        refusal(core.remove_dep("r", "T-2", "T-3").await),
        (Code::FailedPrecondition, "T-2 has no dep on T-3".into())
    );

    let first = core.remove_dep("r", "T-2", "T-1").await.unwrap();
    let again = core.remove_dep("r", "T-2", "T-1").await.unwrap();

    let recorded = core.recorded("r").await;
    let reply = |duplicate| pb::TaskRemoveDepReply {
        event_seq: recorded.seq,
        duplicate,
    };
    assert_eq!([first, again], [reply(false), reply(true)]);
    assert_eq!(
        (recorded.actor, recorded.body),
        (
            Actor::Driver,
            EventBody::TaskDepChanged(TaskDepChanged {
                task_id: TaskId(2),
                dep: TaskId(1),
                to: vec![],
                cause: DepCause::Removed,
            })
        )
    );
    assert_eq!(core.status().await.tasks[1].state, "running");
}

const FULL: &str = "no online host with linux has a free slot for claude-cli";

/// One slot, which T-1 has. T-2 and T-3 wait, each with files of its own.
async fn queue_of_two() -> Core {
    let core = core().await;
    core.ready_with(Some(1)).await;
    for n in 1..=3 {
        let mut row = task(&format!("t{n}"), "row");
        row.footprint_files = vec![format!("src/{n}.rs")];
        core.task_add(row).await.unwrap();
    }
    core
}

#[tokio::test]
async fn a_priority_is_set_once_per_key_by_the_driver_and_by_the_user() {
    let core = queue_of_two().await;

    let first = core.set_priority_as(DRIVER, "p1", "T-3", "P1").await;
    let again = core.set_priority_as(DRIVER, "p1", "T-3", "P1").await;
    let by_user = core.set_priority_as(USER, "p2", "T-2", "P0").await;

    let driver = core.recorded("p1").await;
    let user = core.recorded("p2").await;
    let reply = |event: &Event, duplicate, to: &str, place: &str| pb::TaskSetPriorityReply {
        event_seq: event.seq,
        duplicate,
        from: "P2".into(),
        to: to.into(),
        standing: format!("it is number {place} in the queue: {FULL}"),
    };
    assert_eq!(first.unwrap(), reply(&driver, false, "P1", "1 of 2"));
    assert_eq!(again.unwrap(), reply(&driver, true, "P1", "1 of 2"));
    assert_eq!(by_user.unwrap(), reply(&user, false, "P0", "1 of 2"));
    assert_eq!([driver.actor, user.actor], [Actor::Driver, Actor::User]);
    let changed = |n, to| {
        EventBody::TaskPriorityChanged(TaskPriorityChanged {
            task_id: TaskId(n),
            from: Priority::P2,
            to,
        })
    };
    assert_eq!(
        [driver.body, user.body],
        [changed(3, Priority::P1), changed(2, Priority::P0)]
    );
    let status = core.status().await;
    let shown = status.tasks.iter().map(|task| task.priority.as_str());
    assert_eq!(shown.collect::<Vec<_>>(), ["P2", "P0", "P1"]);
}

#[tokio::test]
async fn a_priority_that_cannot_be_set_is_refused_and_records_nothing() {
    let core = queue_of_two().await;
    core.drop_as(DRIVER, "d", "T-3", "not needed")
        .await
        .unwrap();
    let before = core.status().await;

    let of_the_drop = key_of_another(&core.recorded("d").await);
    let invalid = |why: &str| (Code::InvalidArgument, why.to_owned());
    let refused = |why: &str| (Code::FailedPrecondition, why.to_owned());
    for (key, task, priority, expected) in [
        ("p", "T-2", "P4", invalid(r#"priority "P4" is not P0..P3"#)),
        ("p", "T-2", "p1", invalid(r#"priority "p1" is not P0..P3"#)),
        (
            "p",
            "T-02",
            "P1",
            invalid(r#""T-02" is not an id: write T-2"#),
        ),
        ("p", "T-9", "P1", refused("T-9 is not a task")),
        ("p", "T-3", "P1", refused("T-3 is dropped already")),
        ("p", "T-2", "P2", refused("T-2 is P2 already")),
        ("d", "T-2", "P1", of_the_drop),
    ] {
        let got = refusal(core.set_priority_as(DRIVER, key, task, priority).await);
        assert_eq!(got, expected, "{key} {task} {priority}");
    }
    let unknown = core.set_priority_as("fco_other", "p", "T-2", "P1").await;
    assert_eq!(refusal(unknown).0, Code::Unauthenticated);
    assert_eq!(core.status().await, before);

    // The key belongs to the first command, also with one other argument.
    core.standing("p", "T-2", "P1").await;
    let taken = key_of_another(&core.recorded("p").await);
    for (task, priority) in [("T-2", "P0"), ("T-1", "P1")] {
        let got = refusal(core.set_priority_as(DRIVER, "p", task, priority).await);
        assert_eq!(got, taken);
    }
}

#[tokio::test]
async fn the_answer_to_a_set_priority_says_where_the_task_stands() {
    let core = queue_of_two().await;
    core.task_add(behind("t4", "T-1")).await.unwrap();

    assert_eq!(
        core.standing("a", "T-2", "P3").await,
        format!("it is number 2 of 2 in the queue: {FULL}")
    );
    assert_eq!(
        core.standing("b", "T-4", "P0").await,
        "it is no candidate yet: waits for T-1"
    );
    let running = "it is running: its next launch goes by the new priority, and so do its reviews, \
        unless a fix row pushed the head";
    assert_eq!(core.standing("c", "T-1", "P1").await, running);

    core.standing("d", "T-2", "P1").await;
    assert_eq!(
        core.standing("a", "T-2", "P3").await,
        format!("a later command made it P1, and it is number 1 of 2 in the queue: {FULL}")
    );
    core.drop_as(DRIVER, "e", "T-2", "not needed")
        .await
        .unwrap();
    assert_eq!(core.standing("a", "T-2", "P3").await, "it has ended");
}

#[tokio::test]
async fn the_answer_to_a_set_priority_names_an_unstick_that_waits_and_a_blocked_task() {
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &[]).await;
    core.ready_with(Some(1)).await;
    core.register(3).await;
    core.task_add(task("t1", "blocks")).await.unwrap();
    core.block_at_relaunch_cap(1).await;
    core.exhaust(core.investigator()).await;
    assert_eq!(
        core.standing("a", "T-1", "P1").await,
        "it does not wait for a launch now: its next one goes by the new priority"
    );

    core.task_add(task("t2", "runs")).await.unwrap();
    core.unstick("u", "T-1", "again").await.unwrap();

    assert_eq!(
        core.standing("b", "T-1", "P0").await,
        format!("its unstick waits outside the queue and is tried before it: {FULL}")
    );
}

#[tokio::test]
async fn a_review_has_the_priority_and_the_place_of_its_task() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    core.reject(core.newest(job), RejectReason::WorktreeFailed)
        .await;
    let in_backoff = core.standing("a", "T-1", "P3").await;
    core.stop("s", ["hard", "2h", "release"]).await.unwrap();
    core.wait_out_backoff(job).await;
    core.task_add(task("t2", "waits")).await.unwrap();

    let held = |place: &str| format!("its review {job} is number {place} in the queue: hard STOP");
    let last = core.standing("b", "T-1", "P2").await;
    core.standing("c", "T-2", "P1").await;
    let first = core.standing("d", "T-1", "P0").await;

    assert_eq!(
        in_backoff,
        "it is running: its next launch goes by the new priority, and so do its reviews, \
         unless a fix row pushed the head"
    );
    assert!(last.starts_with(&held("1 of 2")), "{last}");
    assert!(first.starts_with(&held("1 of 2")), "{first}");
    assert_eq!(core.status().await.jobs[0].priority, "P0");
    let lowered = core.standing("e", "T-1", "P3").await;
    assert!(lowered.starts_with(&held("2 of 2")), "{lowered}");
    assert_eq!(core.status().await.jobs[0].priority, "P3");
}

/// Flow 6 §3.5: the core repairs the pull request by itself, and the row that
/// did it says why it is still there after the merge.
#[tokio::test]
async fn the_status_says_what_a_fix_row_waits_for() {
    let core = core().await;
    core.ready().await;
    core.register(4).await;
    core.open_pr("abc").await;
    core.observe(12, "abc", FAILED, false).await;
    let while_it_waits_for_a_run = core.status().await.tasks[1].clone();
    let at = core.start(2).await;
    let finish = serde_json::json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1", "head_sha": "def"}
    });
    core.result_on("task/T-1", at, "fixer", finish, "def").await;
    let for_the_merge = core.status().await.tasks[1].wait.clone();
    let mut merged = core.writer.state().landings[0].observation.clone().unwrap();
    merged.head_sha = "def".into();
    merged.state = PrState::Merged;
    core.submit(EventBody::GhPrObserved(merged)).await;

    let after_the_merge = core.status().await.tasks[1].clone();

    assert_eq!(
        while_it_waits_for_a_run.title,
        "fix round 1 of acme/widgets#12"
    );
    assert_eq!(while_it_waits_for_a_run.wait, "");
    assert_eq!(for_the_merge, "waits for the merge of acme/widgets#12");
    assert_eq!(after_the_merge.state, "running");
    assert_eq!(after_the_merge.wait, "waits for the first new run on main");
}

#[tokio::test]
async fn the_answer_to_a_set_priority_names_the_review_of_a_blocked_task() {
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &[]).await;
    core.ready_with(Some(1)).await;
    core.require(&["ci", "review"]).await;
    core.open_pr("abc").await;
    core.task_add(task("t2", "busy")).await.unwrap();
    core.observe(12, "abc", PASSED, false).await;
    let job = core.review_of(12);
    core.observe(12, "abc", FAILED, false).await;
    core.unstick("u", "T-1", "red").await.unwrap();
    core.finish_with_pr(2, 13, "def").await;
    for _ in 0..2 {
        let at = core.start(1).await;
        core.die(at, Cause::InvalidResult).await;
    }
    let at = core.start(1).await;
    core.stop("s", ["hard", "2h", "release"]).await.unwrap();
    core.die(at, Cause::InvalidResult).await;

    let task = core.writer.state().tasks[&TaskId(1)].state.clone();
    assert!(matches!(task, TaskState::Blocked { .. }), "{task:?}");
    let answer = core.standing("a", "T-1", "P1").await;
    // The investigator of T-1 waits behind it.
    let place = format!("its review {job} is number 1 of 2 in the queue: hard STOP");
    assert!(answer.starts_with(&place), "{answer}");
}

/// Flow 5 §5.3: what a person sees of a task at its cap, in each state.
#[tokio::test]
async fn a_person_sees_who_looks_into_the_deaths_of_a_task_and_what_it_found() {
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &[]).await;
    core.ready_with(Some(1)).await;
    core.register(3).await;
    core.task_add(task("t1", "blocks")).await.unwrap();
    for _ in 0..2 {
        let at = core.start(1).await;
        core.die(at, Cause::InvalidResult).await;
    }
    let last = core.start(1).await;
    core.stop("h", ["hard", "2h", "release"]).await.unwrap();
    core.die(last, Cause::InvalidResult).await;

    let job = core.investigator();
    let answer = core.standing("a", "T-1", "P1").await;
    let place = format!("its investigator {job} is number 1 of 1 in the queue: hard STOP");
    assert!(answer.starts_with(&place), "{answer}");
    let held = core.status().await;
    let mut alerts = held.alerts.iter().map(|alert| alert.kind.as_str());
    assert!(alerts.all(|kind| kind == "usage-stale"));
    let shown = &held.jobs[0];
    let dead = last.job_id;
    let subject = format!("the deaths of T-1 in {dead}");
    assert_eq!(
        (
            shown.kind.as_str(),
            shown.subject.as_str(),
            shown.priority.as_str()
        ),
        ("investigator", subject.as_str(), "P1")
    );

    core.clear("c", "hard").await.unwrap();
    let at = core.start_at(core.newest(job), "").await;
    let death = |attempt: u32| serde_json::json!({"attempt": attempt, "class": "task", "evidence": format!("fact {attempt}")});
    let finding = serde_json::json!({
        "mode": "deaths",
        "classification": [death(1), death(2), death(3)],
        "root_cause": "The task is too large.",
    });
    core.result_on("", at, "investigator", finding, "").await;

    // The factory asks how the work of T-1 goes on.
    let mut status = core.status().await;
    status.alerts.retain(|alert| alert.kind != "usage-stale");
    assert_eq!(status.alerts, []);
    let row = &status.tasks[0];
    let shown = [&row.state, &row.blocked_reason, &row.wait].map(String::as_str);
    let waits = "waits for decision D-1 (draft 1 is not written yet)";
    assert_eq!(shown, ["blocked", "redesign", waits]);
    assert_eq!(
        core.standing("p", "T-1", "P0").await,
        format!("it {waits}: the tasks that take its place get its priority")
    );
    let judgment = core.judgment_show("V-1").await.unwrap();
    assert_eq!(
        (judgment.verdict, judgment.subject),
        ("task".into(), subject)
    );
    let facts = [1, 2, 3].map(|n| format!("{dead}/{n}, task: fact {n}"));
    assert_eq!(judgment.evidence, facts);
}

/// Flow 1 §4: what a person sees of a pull request that three rounds left red, from
/// the start of its investigator to the end of the repairs.
#[tokio::test]
async fn a_person_sees_who_looks_into_a_red_pull_request_and_what_it_found() {
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &[]).await;
    core.ready().await;
    core.register(4).await;
    core.open_pr("abc").await;
    core.observe(12, "abc", FAILED, false).await;
    for (row, head) in [(2, "b2"), (3, "c3"), (4, "d4")] {
        let at = core.start(row).await;
        let finish = serde_json::json!({
            "outcome": "finish",
            "branch": {"name": "task/T-1", "head_sha": head}
        });
        core.result_on("task/T-1", at, "fixer", finish, head).await;
        if row == 4 {
            core.stop("h", ["hard", "2h", "release"]).await.unwrap();
        }
        core.observe(12, head, FAILED, false).await;
    }

    let held = core.status().await;
    let row = held.tasks[4].clone();
    assert_eq!(
        (row.task_id.as_str(), row.title.as_str(), row.state.as_str()),
        ("T-5", "investigator 1 of acme/widgets#12", "queued")
    );
    let of_the_pr = |status: pb::StatusReply| {
        let of = status.alerts.into_iter();
        let mut of = of.filter(|alert| alert.kind == "pr-red");
        of.next().map(|alert| alert.detail)
    };
    assert_eq!(of_the_pr(held), None);
    let queue = core.queue_as(USER).await.unwrap();
    let line = &queue.queue[0];
    let words = [&line.id, &line.title, &line.wait].map(String::as_str);
    let title = "investigator 1 of acme/widgets#12";
    assert_eq!(words[..2], ["T-5", title]);
    assert!(words[2].starts_with("hard STOP"), "{line:?}");
    let answer = core.standing("a", "T-5", "P1").await;
    assert!(
        answer.starts_with("it is number 1 of 1 in the queue: hard STOP"),
        "{answer}"
    );

    core.clear("c", "hard").await.unwrap();
    let at = core.start(5).await;
    let while_it_runs = core.status().await.tasks[4].clone();
    assert_eq!(
        (while_it_runs.state.as_str(), while_it_runs.wait.as_str()),
        ("running", "")
    );
    let finding = serde_json::json!({
        "mode": "red",
        "verdict": "needs-redesign",
        "root_cause": "The two formats exclude each other.",
        "redesign_question": "Which format stays?",
        "branch": {"name": "task/T-1", "head_sha": "d4"},
    });
    core.result_on("task/T-1", at, "investigator", finding, "d4")
        .await;

    let status = core.status().await;
    let shown = |n: usize| {
        (
            status.tasks[n].state.as_str(),
            status.tasks[n].wait.as_str(),
        )
    };
    let waits = "waits for decision D-1 (draft 1 is not written yet)";
    assert_eq!(shown(0), ("blocked", waits));
    assert_eq!(shown(4), ("dropped", ""));
    assert_eq!(of_the_pr(status), None);
    let judgment = core.judgment_show("V-1").await.unwrap();
    assert_eq!(judgment.redesign_question, "Which format stays?");
}

fn effect_failed(effect: Effect, refusals: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect,
        refusals,
        failing_s: 900,
        reason: "GitHub answered 404: Not Found".into(),
    })
}

/// F6-J36: the operator's way to have a given-up effect tried again.
#[tokio::test]
async fn an_effect_retry_is_checked_and_recorded_when_an_effect_was_given_up() {
    let core = core().await;
    core.repo_add("r1", "acme/widgets").await.unwrap();
    let settings = Effect::RepoSettings {
        repo: "acme/widgets".into(),
    };
    core.submit(effect_failed(settings.clone(), 9)).await;

    let no_reason = refusal(core.effect_retry("e1", " ").await);
    let nothing_given_up = refusal(core.effect_retry("e1", "scope added").await);
    core.submit(effect_failed(settings.clone(), 10)).await;
    let given_up = core.writer.state().outbox();
    let first = core.effect_retry("e1", "scope added").await.unwrap();
    let again = core.effect_retry("e1", "scope added").await.unwrap();

    assert_eq!(
        no_reason,
        (
            Code::InvalidArgument,
            "an effect retry needs --reason".into()
        )
    );
    assert_eq!(
        nothing_given_up,
        (
            Code::FailedPrecondition,
            "no effect was given up: one that is still owed is tried by itself".into()
        )
    );
    assert_eq!(given_up, []);
    let recorded = core.recorded("e1").await;
    assert_eq!(
        (recorded.actor, recorded.body),
        (
            Actor::User,
            EventBody::EffectRetried(EffectRetried {
                reason: "scope added".into()
            })
        )
    );
    assert_eq!(
        (first, again),
        (
            pb::EffectRetryReply {
                event_seq: recorded.seq,
                duplicate: false
            },
            pb::EffectRetryReply {
                event_seq: recorded.seq,
                duplicate: true
            }
        )
    );
    assert_eq!(core.writer.state().outbox()[0].effect(), Some(settings));
}

/// What the status shows of the investigator of T-1 when the config has no model
/// for it.
fn unplaced(investigator: JobId, dead: JobId) -> (pb::JobStatus, Vec<pb::AlertStatus>) {
    let job = pb::JobStatus {
        job_id: investigator.to_string(),
        kind: "investigator".into(),
        subject: format!("the deaths of T-1 in {dead}"),
        priority: "P2".into(),
        wait: "the config names no runtime for its tier".into(),
        ..pb::JobStatus::default()
    };
    let alert = pb::AlertStatus {
        kind: "unfittable".into(),
        subject: format!(r#"{{"kind":"job","job_id":"{investigator}"}}"#),
        detail: "no registered host has the tags and the capacity, with a daemon of protocol \
                 minor 3 or later"
            .into(),
    };
    let capped = pb::AlertStatus {
        kind: "relaunch-cap".into(),
        subject: r#"{"kind":"task","task_id":"T-1"}"#.into(),
        detail: format!(
            "{dead}: 3 counted deaths, and its investigator waits: `tiers.complex` names no runtime. \
             `core task unstick T-1 --surgery <S-n> --reason <text>` starts a new run, which reads that reason. \
             `core task drop T-1 --reason <text>` ends the task"
        ),
    };
    (job, vec![capped, alert])
}

#[tokio::test]
async fn the_status_shows_tasks_hosts_pools_and_alerts() {
    let core = core().await;
    core.ready().await;
    for (key, title) in [
        ("t1", "blocked one"),
        ("t2", "backing off"),
        ("t3", "running"),
    ] {
        core.task_add(task(key, title)).await.unwrap();
    }
    core.block_at_relaunch_cap(1).await;
    let network = core.start(2).await;
    core.die(network, Cause::Network).await;
    let running = core.start(3).await;
    let window = |used| UsageWindow {
        used: Bp(used),
        resets_at: None,
    };
    core.submit(EventBody::UsageSampled(UsageSampled {
        host_id: host(),
        pool: PoolId("sub".into()),
        source: SampleSource::Probe,
        five_h: window(1_250),
        seven_d: window(7_550),
        sampled_at: now(),
    }))
    .await;
    let state = core.writer.state();
    let blocked = core.current(1);
    let (unplaced, unplaced_alerts) = unplaced(core.investigator(), blocked.job_id);
    let TaskState::Queued {
        not_before: Some(backoff),
    } = state.tasks[&TaskId(2)].state
    else {
        panic!("T-2 backs off: {:?}", state.tasks[&TaskId(2)].state);
    };
    let status = core.status().await;
    let task = |task_id: &str, title: &str, state: &str| pb::TaskStatus {
        task_id: task_id.into(),
        title: title.into(),
        priority: "P2".into(),
        state: state.into(),
        ..pb::TaskStatus::default()
    };
    assert_eq!(
        status,
        pb::StatusReply {
            last_event_seq: state.last_seq,
            tasks: vec![
                pb::TaskStatus {
                    blocked_reason: "relaunch-cap".into(),
                    current_job: blocked.job_id.to_string(),
                    attempt: 3,
                    attempt_state: "dead".into(),
                    host_id: "work-1".into(),
                    counted_deaths: 3,
                    ..task("T-1", "blocked one", "blocked")
                },
                pb::TaskStatus {
                    wait: format!("backoff until {}", utc(backoff)),
                    current_job: network.job_id.to_string(),
                    attempt: 1,
                    attempt_state: "dead".into(),
                    host_id: "work-1".into(),
                    ..task("T-2", "backing off", "queued")
                },
                pb::TaskStatus {
                    current_job: running.job_id.to_string(),
                    attempt: 1,
                    attempt_state: "running".into(),
                    host_id: "work-1".into(),
                    ..task("T-3", "running", "running")
                },
            ],
            hosts: vec![pb::HostStatus {
                host_id: "work-1".into(),
                name: "work-1".into(),
                state: "online".into(),
                live_attempts: 1,
                unavailable: Vec::new(),
            }],
            pools: vec![pb::PoolStatus {
                pool: "sub".into(),
                state: "ok".into(),
                five_h_pct: 12.5,
                seven_d_pct: 75.5,
            }],
            alerts: unplaced_alerts,
            jobs: vec![unplaced],
            failed_jobs: Vec::new(),
            stops: Vec::new(),
            questions: 0,
            surgeries: vec![],
            no_surgery: NO_FACTORY_REPO.into(),
            boots: vec![first_boot(&core)],
            more_boots: false,
        }
    );
}

#[tokio::test]
async fn the_status_says_why_a_host_cannot_start_a_runtime() {
    let core = core().await;
    core.ready().await;
    let runtime = |name: &str, available, detail: &str| RuntimeInfo {
        runtime: RuntimeName(name.into()),
        version: String::new(),
        available,
        slots: 1,
        probe_detail: detail.into(),
    };
    let why = "/bin/claude --version: no answer in 60s";
    core.submit(EventBody::HostHeartbeat(HostHeartbeat {
        host_id: host(),
        load: HostLoad::default(),
        runtimes: vec![
            runtime("claude-cli", false, why),
            runtime("fake", true, "/bin/fake"),
        ],
    }))
    .await;

    assert_eq!(
        core.status().await.hosts[0].unavailable,
        ["claude-cli: /bin/claude --version: no answer in 60s"]
    );
}

#[tokio::test]
async fn the_status_shows_an_active_job_without_a_task_and_what_holds_it() {
    let log = [
        review_created(900, 7, None),
        review_created(901, 8, Some(Priority::P0)),
    ];
    let core = core_with(true, &[Tier::Standard], &log).await;
    core.ready().await;

    let state = core.writer.state();
    let ids: Vec<String> = state.jobs.keys().map(ToString::to_string).collect();
    let [first, second] = ids.as_slice() else {
        panic!("two jobs: {ids:?}");
    };
    let job = |job_id: &String, subject: &str, priority: &str| pb::JobStatus {
        job_id: job_id.clone(),
        kind: "review".into(),
        subject: subject.into(),
        priority: priority.into(),
        wait: "the config names no runtime for its tier".into(),
        attempt: 0,
        attempt_state: String::new(),
        host_id: String::new(),
        counted_deaths: 0,
        rejects: 0,
    };
    assert_eq!(
        core.status().await.jobs,
        [
            job(first, "acme/widgets#7 at aaa", "P1"),
            job(second, "acme/widgets#8 at aaa", "P0"),
        ]
    );
}

/// Flow 2 §4: a core whose log holds a question makes one drafter for it.
#[tokio::test]
async fn the_status_and_the_queue_name_the_draft_that_a_drafter_writes() {
    let words = |text: &str| Bounded::new(text.to_owned()).unwrap();
    let raised = EventBody::DecisionRaised(DecisionRaised {
        decision_id: "D-1".into(),
        source: DecisionSource::Result,
        subject: None,
        repo: "acme/widgets".into(),
        question: words("which store?"),
        context: words(""),
        options_seen: Bounded::new(vec![]).unwrap(),
        raised_by: None,
        held_until: None,
    });
    let core = core_with(true, &[Tier::Standard], &[raised]).await;
    core.ready().await;

    let jobs = core.status().await.jobs;
    let [job] = jobs.as_slice() else {
        panic!("one job: {jobs:?}");
    };
    assert_eq!(
        (
            job.kind.as_str(),
            job.subject.as_str(),
            job.priority.as_str()
        ),
        ("decision-drafter", "D-1 draft 1", "P2")
    );
    let queue = core.queue_as(USER).await.unwrap();
    let titles: Vec<&str> = queue.queue.iter().map(|line| line.title.as_str()).collect();
    assert_eq!(titles, ["decision-drafter D-1 draft 1"]);
}

/// F5-J44: a daemon of minor 1 would write neither the last verdict nor the
/// task, so the review waits for a later one, and the status says for which.
#[tokio::test]
async fn the_status_of_a_review_names_the_daemon_that_it_waits_for() {
    let log = [review_created(900, 7, None)];
    let core = core_with(true, &[Tier::Complex], &log).await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    let host = host_add("host", "work-1", "sub");
    core.service.host_add(host).await.unwrap();
    core.register(1).await;

    let old = core.status().await;
    core.register(2).await;
    let new = core.status().await;

    let alerts = |status: &pb::StatusReply| -> Vec<String> {
        let unfittable = status.alerts.iter().filter(|a| a.kind == "unfittable");
        unfittable.map(|alert| alert.detail.clone()).collect()
    };
    assert_eq!(
        old.jobs[0].wait,
        "no online host has a free slot for claude-cli"
    );
    assert_eq!(
        alerts(&old),
        [
            "no registered host has the tags and the capacity, with a daemon of protocol minor 2 or \
          later"
        ]
    );
    assert_eq!((new.jobs[0].wait.as_str(), new.jobs[0].attempt), ("", 1));
    assert_eq!(alerts(&new), Vec::<String>::new());
}

/// Flow 6 §14: the review of the head, or what holds it back.
#[tokio::test]
async fn the_status_of_a_pr_says_what_its_review_does_or_waits_for() {
    let log = [failed_review(901, 4), failed_review(902, 4)].concat();
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &log).await;
    core.ready_with(Some(8)).await;
    for n in 1..=4 {
        let mut row = task(&format!("t{n}"), "a change");
        // Four rows of one area would be over its cap.
        row.footprint_area = format!("area-{n}");
        core.task_add(row).await.unwrap();
        core.finish_with_pr(n, n, "aaa").await;
    }

    let not_required = core.review_status(1).await;
    core.require(&["ci", "review"]).await;
    core.observe(1, "aaa", PASSED, true).await;
    let draft = core.review_status(1).await;
    core.observe(1, "aaa", None, false).await;
    let not_passed = core.review_status(1).await;
    core.observe(1, "aaa", PASSED, false).await;
    let first = core.review_of(1);
    let running = core.review_status(1).await;
    core.exhaust(first).await;
    let failed = core.review_status(1).await;
    let failed_at = core.writer.state().jobs[&first].finished_at.unwrap();
    let spent = core.review_status(4).await;

    assert_eq!(
        [not_required, draft, not_passed, running, failed, spent],
        [
            "none".into(),
            "none (P6)".into(),
            "none".into(),
            format!("running {first}"),
            format!(
                "none ({first} failed, the next not before {})",
                utc(failed_at + Span(21_600_000))
            ),
            "none (at least 6 counted deaths in the failed reviews of the head)".into(),
        ]
    );

    core.observe(2, "aaa", PASSED, false).await;
    let old = AttemptRef {
        job_id: core.review_of(2),
        attempt: 1,
    };
    core.start_at(old, "").await;
    core.observe(2, "aaa", FAILED, false).await;
    core.unstick("u2", "T-2", "red").await.unwrap();
    core.push(2, "bbb").await;
    core.observe(2, "bbb", PASSED, false).await;
    let another_head = core.review_status(2).await;
    core.observe(2, "aaa", PASSED, false).await;
    let came_back = core.review_status(2).await;
    core.observe(2, "bbb", PASSED, false).await;
    core.die(old, Cause::Cancelled).await;
    let next = AttemptRef {
        job_id: core.review_of(2),
        attempt: 1,
    };
    core.start_at(next, "").await;
    core.result(next, "review", blocked(), "bbb").await;
    let judged = core.review_status(2).await;

    assert_eq!(
        [another_head, came_back, judged],
        [
            format!("none ({} of another head has not ended)", old.job_id),
            format!("none ({} is cancelled and has not ended)", old.job_id),
            "V-1 block".into()
        ]
    );

    core.observe(3, "aaa", FAILED, false).await;
    core.unstick("u3", "T-3", "red").await.unwrap();
    core.observe(3, "aaa", PASSED, false).await;
    let live = core.review_status(3).await;
    // The review of T-1's head failed once, and that of T-4's twice.
    core.unstick("u4", "T-4", "split this").await.unwrap();
    let state = core.writer.state();
    let split = &state.tasks[&TaskId(4)];
    let prompt = render_prompt(&state, split, &split.brief);
    core.submit(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: now() + Span::hours(1),
        reason: "maintenance".into(),
    }))
    .await;
    core.unstick("u1", "T-1", "split this").await.unwrap();
    let waits = core.review_status(1).await;

    assert_eq!(
        [live, waits],
        ["none (live attempt)", "none (unstick waits)"]
    );
    assert!(prompt.ends_with("## Unstick\n\nsplit this\n"), "{prompt}");
}

/// The one line of a review in the status, before its attempt says more.
fn review_job(job: JobId, attempt: u32, attempt_state: &str) -> pb::JobStatus {
    pb::JobStatus {
        job_id: job.to_string(),
        kind: "review".into(),
        subject: "acme/widgets#12 at abc".into(),
        priority: "P2".into(),
        wait: String::new(),
        attempt,
        attempt_state: attempt_state.into(),
        host_id: "work-1".into(),
        counted_deaths: 0,
        rejects: 0,
    }
}

fn blocked() -> serde_json::Value {
    serde_json::json!({
        "verdict": "block",
        "findings": [
            {
                "file": "src/lib.rs", "line": 7, "what": "unchecked index",
                "why": "panics on an empty list", "way_out": "use get", "blocking": true
            },
            {
                "file": "README.md", "what": "stale command",
                "why": "the flag was renamed", "way_out": "write --all", "blocking": false
            }
        ],
        "summary": "one panic"
    })
}

/// Flow 6 §14: the review of a PR is that of its current head.
#[tokio::test]
async fn the_status_of_a_pr_shows_the_review_of_its_head() {
    let core = reviewing_core().await;
    core.open_pr("abc").await;
    let before = core.review_status(1).await;

    core.observe(12, "abc", PASSED, false).await;
    let job = core.review_of(12);
    let at = core.start_review(job).await;
    let running = core.status().await;
    core.require(&["ci"]).await;
    let not_required = core.review_status(1).await;
    core.require(&["ci", "review"]).await;
    core.result(at, "review", blocked(), "abc").await;
    let judged = core.status().await;
    core.observe(12, "abc", PASSED, false).await;
    let seen_again = core.status().await;
    core.observe(12, "def", None, false).await;
    let pushed = core.review_status(1).await;

    assert_eq!(before, "none");
    assert_eq!(running.jobs, [review_job(job, 1, "running")]);
    assert_eq!(
        running.tasks[0].prs,
        [pb::PrStatus {
            repo: "acme/widgets".into(),
            number: 12,
            landing_state: "open".into(),
            head_sha: "abc".into(),
            review: format!("running {job}"),
            review_held_by: String::new(),
            landing_held_by: String::new(),
            close: String::new(),
        }]
    );
    assert_eq!(not_required, format!("running {job}"));
    assert_eq!((judged.jobs, judged.failed_jobs), (vec![], vec![]));
    assert_eq!(judged.tasks[0].prs[0].review, "V-1 block");
    assert_eq!(seen_again.jobs, []);
    assert_eq!(seen_again.tasks[0].prs[0].review, "V-1 block");
    // No attempt speaks for it.
    assert_eq!(pushed, "none (P1)");
}

/// Flow 6 §14: a review with no live attempt waits, and the status says for what.
#[tokio::test]
async fn the_status_of_a_pr_says_what_its_active_review_waits_for() {
    let core = reviewing_core().await;
    core.open_pr("abc").await;
    let stop = |scope| {
        EventBody::StopSet(StopSet {
            scope,
            until: Timestamp(4_102_419_604_000),
            reason: "maintenance".into(),
        })
    };
    core.submit(stop(StopScope::Hard)).await;
    core.observe(12, "abc", PASSED, false).await;
    let job = core.review_of(12);
    let stopped = core.review_status(1).await;
    core.require(&["ci"]).await;
    let not_required = core.review_status(1).await;
    core.require(&["ci", "review"]).await;
    core.submit(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }))
    .await;
    let at = core.start_review(job).await;
    let running = core.review_status(1).await;
    core.die(at, Cause::Network).await;
    let status = core.status().await;

    let by_the_stop = format!("{job} waits: hard STOP until 2099-12-31T17:00:04Z");
    assert_eq!([stopped, not_required], [by_the_stop.clone(), by_the_stop]);
    assert_eq!(running, format!("running {job}"));
    let backoff = &status.jobs[0].wait;
    assert!(backoff.starts_with("backoff until "), "{backoff}");
    assert_eq!(
        status.tasks[0].prs[0].review,
        format!("{job} waits: {backoff}")
    );
}

/// Flow 6 §14: a repo that no longer requires `review` keeps the review that
/// runs, and the status does not call one that has ended running.
#[tokio::test]
async fn the_status_of_a_pr_leaves_out_a_review_that_ended_without_a_verdict() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    core.require(&["ci"]).await;
    let active = core.review_status(1).await;
    core.exhaust(job).await;
    let ended = core.review_status(1).await;

    assert_eq!([active, ended], [format!("running {job}"), "none".into()]);
}

/// Flow 6 §1, §3.3: on a repo that requires `review`, the state in the status
/// follows the verdict beside it. A pass whose head another PR blocks is green,
/// and the status says what holds it back.
#[tokio::test]
async fn the_state_of_a_pr_in_the_status_agrees_with_the_review_beside_it() {
    let core = reviewing_core().await;
    let repo = || RepoName("acme/widgets".into());
    core.open_pr("abc").await;
    core.task_add(task("t2", "the same head")).await.unwrap();
    core.finish_with_pr(2, 13, "abc").await;
    let passed = |name: &str| Check {
        name: name.into(),
        required: true,
        conclusion: Some(Conclusion::Success),
        run_id: None,
    };
    for pr in [12, 13] {
        core.submit(EventBody::GhPrObserved(PrObserved {
            repo: repo(),
            pr,
            head_sha: "abc".into(),
            base: "main".into(),
            draft: false,
            mergeable: Mergeable::Mergeable,
            merge_state: MergeState::Clean,
            checks: vec![passed("ci"), passed("review")],
            auto_merge: false,
            queue_entry: None,
            last_removal: LastRemoval::Never,
            state: PrState::Open,
            observed_at: now(),
            changed_files: None,
            merge_commit_sha: None,
        }))
        .await;
    }
    let shown = async || {
        let tasks = core.status().await.tasks;
        let prs = tasks.into_iter().flat_map(|task| task.prs);
        prs.map(|pr| [pr.landing_state, pr.review, pr.review_held_by])
            .collect::<Vec<_>>()
    };
    let unreviewed = shown().await;
    let pass = serde_json::json!({"verdict": "pass", "findings": [], "summary": "fine"});
    let (of_12, of_13) = (core.review_of(12), core.review_of(13));
    let at = core.start_review(of_12).await;
    core.result(at, "review", pass, "abc").await;
    let one_passed = shown().await;
    let at = core.start_review(of_13).await;
    core.result(at, "review", blocked(), "abc").await;
    let other_blocked = shown().await;

    let running = [of_12, of_13].map(|job| format!("running {job}"));
    assert_eq!(
        unreviewed,
        [["open", &running[0], ""], ["open", &running[1], ""]]
    );
    assert_eq!(
        one_passed,
        [["green", "V-1 pass", ""], ["open", &running[1], ""]]
    );
    assert_eq!(
        other_blocked,
        [
            ["green", "V-1 pass", "acme/widgets#13 (V-2 block)"],
            ["red", "V-2 block", ""]
        ]
    );
}

/// F5-J42: `worktree-failed` and `other` count until an accept. The other
/// reasons neither count nor end the count.
#[tokio::test]
async fn the_status_shows_the_backoff_and_the_counted_rejects_of_a_review() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    let mut seen = Vec::new();
    for reason in [
        RejectReason::WorktreeFailed,
        RejectReason::Capacity,
        RejectReason::Other,
    ] {
        core.reject(core.newest(job), reason).await;
        seen.push(core.status().await.jobs);
        core.wait_out_backoff(job).await;
    }
    let third = core.backoff_of(job);
    let at = core.start_review(job).await;
    seen.push(core.status().await.jobs);
    core.die(at, Cause::Network).await;
    let last = core.status().await.jobs;

    let [first, second, both, started] = seen.as_slice() else {
        panic!("four statuses: {seen:?}");
    };
    let rejects: Vec<u32> = [first, second, both, started, &last]
        .iter()
        .map(|jobs| jobs[0].rejects)
        .collect();
    assert_eq!(rejects, [1, 1, 2, 0, 0]);
    assert_eq!(
        *both,
        [pb::JobStatus {
            wait: format!("backoff until {}", utc(third)),
            rejects: 2,
            ..review_job(job, 3, "rejected")
        }]
    );
    assert_eq!(
        last,
        [pb::JobStatus {
            wait: format!("backoff until {}", utc(core.backoff_of(job))),
            ..review_job(job, 4, "dead")
        }]
    );
}

#[tokio::test]
async fn a_failed_review_stays_in_the_status_for_a_day_and_its_pr_says_when_the_next_starts() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    for _ in 0..3 {
        let at = core.start_review(job).await;
        core.die(at, Cause::InvalidResult).await;
    }
    let failed = core.status().await;
    let state = core.writer.state();
    let last = state.jobs[&job].attempts[2].reservation.as_ref().unwrap();
    let failed_at = last.released.as_ref().unwrap().at;

    let day = Span::hours(24);
    core.clock(failed_at + Span(day.0 - 1)).await;
    let within_the_day = core.status().await.failed_jobs;
    core.clock(failed_at + day).await;
    let after_it = core.status().await.failed_jobs;

    let line = [pb::JobStatus {
        counted_deaths: 3,
        ..review_job(job, 3, "dead")
    }];
    assert_eq!(failed.jobs, []);
    assert_eq!(failed.failed_jobs, line);
    assert_eq!(
        failed.tasks[0].prs[0].review,
        format!(
            "none ({job} failed, the next not before {})",
            utc(failed_at + Span(21_600_000))
        )
    );
    assert_eq!(within_the_day, line);
    assert_eq!(after_it, []);
}

#[tokio::test]
async fn a_judgment_is_shown_with_its_findings_by_id_and_records_nothing() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    let at = core.start_review(job).await;
    core.result(at, "review", blocked(), "abc").await;
    let recorded = core.writer.state().last_seq;

    let shown = core.judgment_show("V-1").await.unwrap();
    let unknown = refusal(core.judgment_show("V-9").await);
    let no_id = refusal(core.judgment_show("J-1").await);
    let other_spellings = [
        refusal(core.judgment_show("V-01").await),
        refusal(core.judgment_show("V-+1").await),
        refusal(core.unstick("u1", "T-01", "r").await),
        refusal(
            core.task_add(pb::TaskAddRequest {
                deps: vec!["T-+1".into()],
                ..task("t9", "dep")
            })
            .await,
        ),
    ];
    let stranger = pb::JudgmentShowRequest {
        judgment_id: "V-1".into(),
    };
    let stranger = refusal(core.service.judgment_show(request("fco_x", stranger)).await);

    let finding = |id: &str, file: &str, line, blocking, texts: [&str; 3]| pb::JudgmentFinding {
        id: id.into(),
        file: file.into(),
        line,
        what: texts[0].into(),
        why: texts[1].into(),
        way_out: texts[2].into(),
        blocking,
        repeats: String::new(),
        repeats_unknown: String::new(),
    };
    assert_eq!(
        shown,
        pb::JudgmentShowReply {
            judgment_id: "V-1".into(),
            kind: "review".into(),
            job_id: job.to_string(),
            subject: "acme/widgets#12 at abc".into(),
            verdict: "block".into(),
            reason: "one panic".into(),
            findings: vec![
                finding(
                    "V-1.1",
                    "src/lib.rs",
                    Some(7),
                    true,
                    ["unchecked index", "panics on an empty list", "use get"]
                ),
                finding(
                    "V-1.2",
                    "README.md",
                    None,
                    false,
                    ["stale command", "the flag was renamed", "write --all"]
                ),
            ],
            previous: vec![],
            ..pb::JudgmentShowReply::default()
        }
    );
    assert_eq!(unknown, (Code::NotFound, "no judgment V-9".into()));
    assert_eq!(no_id.0, Code::InvalidArgument);
    assert_eq!(
        other_spellings,
        [
            r#""V-01" is not an id: write V-1"#,
            r#""V-+1" is not an id: write V-1"#,
            r#""T-01" is not an id: write T-1"#,
            r#""T-+1" is not an id: write T-1"#,
        ]
        .map(|why| (Code::InvalidArgument, why.to_owned()))
    );
    assert_eq!(
        stranger,
        (Code::Unauthenticated, "unknown operator token".into())
    );
    assert_eq!(core.writer.state().last_seq, recorded);
}

/// F2-J33: a flag shows with its judgment, and changes nothing else.
#[tokio::test]
async fn a_flag_is_recorded_once_and_only_judgment_show_tells_of_it() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    let at = core.start_review(job).await;
    core.result(at, "review", blocked(), "abc").await;
    let before = core.writer.state();
    let shown = core.judgment_show("V-1").await.unwrap();
    let flag = async |token, key: &str, id: &str, reason: &str| {
        let message = pb::JudgmentFlagRequest {
            idempotency_key: key.into(),
            judgment_id: id.into(),
            reason: reason.into(),
        };
        let reply = core.service.judgment_flag(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    };

    let refused = [
        refusal(flag(DRIVER, "k1", "V-9", "x").await),
        refusal(flag(DRIVER, "k1", "J-1", "x").await),
        refusal(flag(DRIVER, "k1", "V-1", " \n").await),
        refusal(flag(DRIVER, "k1", "V-1", &"x".repeat(7_999)).await),
        refusal(flag("fco_x", "k1", "V-1", "x").await),
    ];
    let first = flag(DRIVER, "k1", "V-1", "the list is never empty").await;
    let again = flag(DRIVER, "k1", "V-1", "the list is never empty").await;
    let second = refusal(flag(USER, "k2", "V-1", "x").await);

    let unknown = "unknown judgment V-9: the core has no judgment with this id";
    let too_long = "the reason is too long: 8001 bytes as JSON, at most 8000. Nothing was recorded. \
                    Write it shorter";
    assert_eq!(refused[0], (Code::FailedPrecondition, unknown.into()));
    assert_eq!(refused[1].0, Code::InvalidArgument);
    assert_eq!(refused[2].1, "a flag needs --reason");
    assert_eq!(refused[3], (Code::InvalidArgument, too_long.into()));
    assert_eq!(refused[4].0, Code::Unauthenticated);
    let event_seq = first.as_ref().unwrap().event_seq;
    let reply = |duplicate| pb::JudgmentFlagReply {
        event_seq,
        duplicate,
    };
    assert_eq!(
        [first.unwrap(), again.unwrap()],
        [reply(false), reply(true)]
    );
    let stands = "the driver flagged V-1 already, and the first flag stands. `core judgment show \
                  V-1` prints it";
    assert_eq!(second, (Code::FailedPrecondition, stands.into()));
    assert_eq!(
        core.judgment_show("V-1").await.unwrap(),
        pb::JudgmentShowReply {
            flagged_by: "driver".into(),
            flag_reason: "the list is never empty".into(),
            ..shown
        }
    );
    let after = core.writer.state();
    assert_eq!(after.judgments, before.judgments);
    assert_eq!(after.jobs, before.jobs);
    assert_eq!(after.tasks, before.tasks);
    assert_eq!(after.alerts, before.alerts);
}

#[tokio::test]
async fn a_row_whose_backoff_has_passed_shows_the_gate_that_holds_it() {
    let core = core().await;
    core.ready_with(Some(1)).await;
    core.task_add(task("t1", "limited")).await.unwrap();
    let first = core.start(1).await;
    core.task_add(pb::TaskAddRequest {
        priority: "P0".into(),
        ..task("t2", "urgent")
    })
    .await
    .unwrap();
    // The usage limit ended long ago, but the urgent task takes the slot.
    core.die_until(first, Cause::Usage, Some(Timestamp(1_000)))
        .await;
    assert_eq!(
        core.writer.state().tasks[&TaskId(1)].state,
        TaskState::Queued {
            not_before: Some(Timestamp(1_000))
        }
    );
    let limited = &core.status().await.tasks[0];
    assert_eq!(
        (limited.state.as_str(), limited.wait.as_str()),
        (
            "queued",
            "no online host with linux has a free slot for claude-cli"
        )
    );
}

/// Since when the recorded reason of the task or the job holds it.
fn since(core: &Core, of: Waiter) -> String {
    let state = core.writer.state();
    let hold = match of {
        Waiter::Task { task_id } => state.tasks[&task_id].held.clone(),
        Waiter::Job { job_id } => match &state.jobs[&job_id].owner {
            Owner::Own { wait, .. } => wait.held.clone(),
            Owner::Task { .. } => None,
        },
    };
    utc(hold.unwrap().since)
}

fn row(n: u64) -> Waiter {
    Waiter::Task { task_id: TaskId(n) }
}

#[tokio::test]
async fn the_queue_is_shown_to_both_tokens_and_records_nothing() {
    let core = queue_of_two().await;
    core.task_add(behind("t4", "T-1")).await.unwrap();
    core.set_priority_as(DRIVER, "p", "T-3", "P0")
        .await
        .unwrap();
    let recorded = core.writer.state().last_seq;

    let [by_user, by_driver] = [core.queue_as(USER).await, core.queue_as(DRIVER).await];
    let stranger = refusal(core.queue_as("fco_other").await);

    let line = |n: u64, number, priority: &str, band: &str, wait: &str| pb::QueueLine {
        number,
        id: format!("T-{n}"),
        priority: priority.into(),
        band: band.into(),
        wait: wait.into(),
        since: since(&core, row(n)),
        title: core.writer.state().tasks[&TaskId(n)].title.clone(),
    };
    let shown = by_user.unwrap();
    assert_eq!(
        shown,
        pb::QueueReply {
            running: 1,
            candidates: 2,
            waiting: 1,
            stopped_by: "limit".into(),
            stopped_wait: FULL.into(),
            pools: vec![pb::QueuePool {
                pool: "sub".into(),
                mode: "stale".into(),
                five_h: None,
                seven_d: None,
                next_start: "not known".into(),
            }],
            unsticks: Vec::new(),
            queue: vec![
                line(3, Some(1), "P0", "P0", FULL),
                line(2, Some(2), "P2", "normal", FULL),
                line(4, None, "P2", "normal", "waits for T-1"),
            ],
            left_out: 0,
        }
    );
    assert_eq!(by_driver.unwrap(), shown);
    assert_eq!(
        stranger,
        (Code::Unauthenticated, "unknown operator token".into())
    );
    assert_eq!(core.writer.state().last_seq, recorded);
}

#[tokio::test]
async fn the_queue_shows_a_review_with_its_task_and_an_unstick_above_it() {
    let core = reviewing_core().await;
    let job = core.review_a_pr().await;
    core.reject(core.newest(job), RejectReason::WorktreeFailed)
        .await;
    core.standing("p", "T-1", "P3").await;
    core.task_add(task("t2", "blocks")).await.unwrap();
    core.block_at_relaunch_cap(2).await;
    core.stop("s", ["hard", "2099-12-24T17:00:00Z", "release"])
        .await
        .unwrap();
    core.unstick("u", "T-2", "again").await.unwrap();

    let shown = core.queue_as(DRIVER).await.unwrap();

    let stop = "hard STOP until 2099-12-24T17:00:00Z";
    assert_eq!(
        shown.unsticks,
        [pb::QueueLine {
            number: None,
            id: "T-2".into(),
            priority: "P2".into(),
            band: String::new(),
            wait: stop.into(),
            since: since(&core, row(2)),
            title: "blocks".into(),
        }]
    );
    assert_eq!(
        shown.queue,
        [pb::QueueLine {
            number: None,
            id: job.to_string(),
            priority: "P3".into(),
            band: "normal".into(),
            wait: format!("backoff until {}", utc(core.backoff_of(job))),
            since: since(&core, Waiter::Job { job_id: job }),
            title: "review acme/widgets#12 at abc".into(),
        }]
    );
    assert_eq!(
        (shown.candidates, shown.waiting, shown.stopped_by.as_str()),
        (0, 1, "shortage")
    );
    assert_eq!(shown.stopped_wait, "");
}

/// A sample at 48 % holds the row. One at 49 % records nothing, and the queue
/// shows it.
#[tokio::test]
async fn the_queue_shows_the_use_of_now_against_the_line() {
    let core = core_on_pool().await;
    let reset = Timestamp(now().0 + Span::hours(400).0);
    let sampled = |used| {
        EventBody::UsageSampled(UsageSampled {
            host_id: host(),
            pool: PoolId("sub".into()),
            source: SampleSource::Probe,
            five_h: UsageWindow {
                used: Bp(used),
                resets_at: Some(reset),
            },
            seven_d: UsageWindow {
                used: Bp(100),
                resets_at: None,
            },
            sampled_at: now(),
        })
    };
    core.submit(sampled(4_800)).await;
    core.task_add(task("t1", "paced")).await.unwrap();
    core.submit(sampled(4_900)).await;

    let shown = core.queue_as(DRIVER).await.unwrap();

    let next = shown.pools[0].next_start.clone();
    let wait = format!(
        "the use of the 5 h window of sub is 49 % and has reached the pacing line of 40 %; the \
         next start can come at {next} if no more is used"
    );
    let window = |used: &str, line: &str| {
        Some(pb::QueueWindow {
            used: used.into(),
            line: Some(line.into()),
        })
    };
    assert_eq!(
        shown.pools,
        [pb::QueuePool {
            pool: "sub".into(),
            mode: "hold".into(),
            five_h: window("49 %", "40 %"),
            seven_d: window("1 %", "20 %"),
            next_start: next,
        }]
    );
    assert_eq!(shown.queue[0].wait, wait);
    assert_eq!(shown.stopped_wait, wait);
}

#[tokio::test]
async fn the_queue_names_the_mode_of_a_pool_and_a_start_that_can_come_now() {
    let core = core_on_pool().await;
    let reset = Timestamp(now().0 + Span::hours(400).0);
    let mut seen = Vec::new();
    // The line is at 40 % at the start of a window, and slow mode begins at 34 %.
    for used in [1_000, 3_500, 9_500] {
        let window = |used, resets_at| UsageWindow {
            used: Bp(used),
            resets_at,
        };
        core.submit(EventBody::UsageSampled(UsageSampled {
            host_id: host(),
            pool: PoolId("sub".into()),
            source: SampleSource::Probe,
            five_h: window(used, Some(reset)),
            seven_d: window(100, None),
            sampled_at: now(),
        }))
        .await;
        let pool = core.queue_as(DRIVER).await.unwrap().pools.remove(0);
        seen.push((pool.mode, pool.next_start));
    }

    let shown = |mode: &str, next: &str| (mode.to_owned(), next.to_owned());
    assert_eq!(seen[..2], [shown("free", "now"), shown("slow", "now")]);
    // A reset after a whole window is taken as the end of that window (F5-J93).
    let state = core.writer.state();
    let sample = state.pools[&PoolId("sub".into())].last_sample.as_ref();
    let end = sample.unwrap().five_h.resets_at.unwrap();
    assert_eq!(seen[2], shown("stop", &utc(end)));
}

/// Every text at its longest, in characters of four bytes, below an `unstick`
/// that waits. An old log has a sample for a pool that the core does not know.
#[tokio::test]
async fn a_long_queue_is_cut_so_that_a_client_takes_the_answer() {
    let created = |n: u64| {
        EventBody::TaskCreated(TaskCreated {
            task_id: TaskId(n),
            repo: RepoName("acme/widgets".into()),
            title: "\u{1f980}".repeat(201),
            text: String::new(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P2,
            footprint: Footprint {
                files: Vec::new(),
                area: String::new(),
            },
            required_tags: ["\u{1f980}".repeat(2_000)].into(),
            deps: Vec::new(),
            needs: Vec::new(),
            source: TaskSource::Cli,
            fix_of: None,
            rulings: Vec::new(),
            covers: vec![],
            fault_of: None,
        })
    };
    let mut log: Vec<EventBody> = (1..=504).map(created).collect();
    log.push(EventBody::TaskStateChanged(TaskStateChanged {
        task_id: TaskId(504),
        from: TaskState::QUEUED,
        to: TaskState::Blocked {
            reason: BlockedReason::RelaunchCap,
        },
        cause: TransitionCause::RelaunchCap,
    }));
    log.push(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(504),
        reason: "again".into(),
        surgery_id: None,
    }));
    let unused = UsageWindow {
        used: Bp(0),
        resets_at: None,
    };
    log.push(EventBody::UsageSampled(UsageSampled {
        host_id: host(),
        pool: PoolId("\u{1f980}".repeat(201)),
        source: SampleSource::Probe,
        five_h: unused,
        seven_d: unused,
        sampled_at: now(),
    }));
    let core = core_with(true, &[Tier::Standard], &log).await;

    let shown = core.queue_as(DRIVER).await.unwrap();

    assert_eq!(
        (shown.unsticks.len(), shown.queue.len(), shown.left_out),
        (1, 499, 4)
    );
    assert_eq!(shown.candidates, 503);
    let last = shown.queue.last().unwrap();
    assert_eq!((last.id.as_str(), last.number), ("T-499", Some(499)));
    let name = format!("{}...", "\u{1f980}".repeat(200));
    assert_eq!(last.title, name);
    let [in_queue, in_status] = [&shown.pools[0].pool, &core.status().await.pools[0].pool];
    assert_eq!((in_queue, in_status), (&name, &name));
    let wait = format!("no online host with {}...", "\u{1f980}".repeat(980));
    assert_eq!((&last.wait, &shown.stopped_wait), (&wait, &wait));
    let bytes = prost::Message::encoded_len(&shown);
    assert!(bytes < 4 * 1024 * 1024, "{bytes}");
}

/// A person copies the command out of the alert. The recorded log has the alerts
/// of every scene of the rules.
#[test]
fn the_cli_takes_each_command_that_an_alert_prints() {
    let log = include_str!("../../fc-domain/tests/fixtures/current-rules.jsonl");
    let mut printed = BTreeSet::new();
    for line in log.lines() {
        let event: Event = serde_json::from_str(line).unwrap();
        if let EventBody::AlertRaised(alert) = event.body {
            let quoted = alert.detail.split('`').map(str::to_owned);
            printed.extend(quoted.filter(|text| text.starts_with("core ")));
        }
    }

    for command in &printed {
        let parsed = Cli::try_parse_from(command.split(' '));
        assert!(parsed.is_ok(), "{command}: {parsed:?}");
    }
    let commands = [
        "core effect retry --reason <text>",
        "core judgment show V-2",
        "core task add --repo <repo> --title <title> --maintenance --priority <priority> \
         --footprint-area <area> --text-file <file>",
        "core task drop T-1 --reason <text>",
        "core task drop T-2 --reason <text>",
        "core task drop T-4 --reason <text>",
        "core task unstick T-1 --surgery <S-n> --reason <text>",
        "core task unstick T-2 --surgery <S-n> --reason <text>",
        "core task unstick T-4 --surgery <S-n> --reason <text>",
    ];
    assert_eq!(printed, commands.map(str::to_owned).into());
}

const FREEZE: [&str; 3] = ["landing", "2099-12-24T18:00:00+01:00", "release freeze"];
/// The end of `FREEZE`.
const END: Timestamp = Timestamp(4_101_814_800_000);
const HARD_EFFECT: &str = "nothing is launched: no task, no repair of a pull request, no review and no `unstick`. \
    Runs that are assigned or running go on until they end, 0 now, and none follows them, also \
    not after a handover. Merging goes on. All of them have ended when `core queue` starts with \
    `0 running`, but a run on a lost host, or one that the alert `kill-unanswered` names, may still \
    live. What waits starts by itself after the end of the STOP";
const LANDING_EFFECT: &str = "the core arms nothing, also no repaired pull request, and takes \
    out the heads that it armed, and those ready to land that somebody else queued before the STOP. Jobs go on. On a repo that does not require `review`, a head that GitHub is just queueing can still \
    merge: look at its merged pull requests in a few minutes";

#[tokio::test]
async fn a_stop_is_set_and_cleared_once_per_key_as_the_user() {
    let core = core().await;

    let first = core.stop("s1", FREEZE).await.unwrap();
    let again = core.stop("s1", FREEZE).await.unwrap();
    let cleared = core.clear("c1", "landing").await.unwrap();
    let cleared_again = core.clear("c1", "landing").await.unwrap();
    let after_the_clear = core.stop("s1", FREEZE).await.unwrap();

    let [set, clear] = [core.recorded("s1").await, core.recorded("c1").await];
    let reply = |duplicate, effect: &str| pb::StopSetReply {
        event_seq: set.seq,
        duplicate,
        scope: "landing".into(),
        until: "2099-12-24T17:00:00Z".into(),
        effect: effect.into(),
    };
    assert_eq!(first, reply(false, LANDING_EFFECT));
    assert_eq!(again, reply(true, LANDING_EFFECT));
    assert_eq!(
        after_the_clear,
        reply(true, "it is not on any more, see `core status`")
    );
    assert_eq!(
        [cleared, cleared_again],
        [false, true].map(|duplicate| pb::StopClearReply {
            event_seq: clear.seq,
            duplicate,
            newer: String::new(),
        })
    );
    assert_eq!([&set.actor, &clear.actor], [&Actor::User; 2]);
    let scope = StopScope::Landing;
    assert_eq!(
        [set.body, clear.body],
        [
            EventBody::StopSet(StopSet {
                scope: scope.clone(),
                until: END,
                reason: "release freeze".into(),
            }),
            EventBody::StopCleared(StopCleared { scope }),
        ]
    );
    assert_eq!(core.status().await.stops, []);
    assert_eq!(core.writer.state().last_seq, clear.seq);
}

#[tokio::test]
async fn a_stop_on_the_repairs_says_what_it_holds() {
    let core = core().await;

    let repairs = core.stop("r1", ["repairs", FREEZE[1], "too many"]).await;

    assert_eq!(
        repairs.unwrap().effect,
        "the core starts no repair of a pull request by itself, and launches none that waits. A \
         repair that is assigned or running goes on, and what it pushes is reviewed and merged. \
         `core task unstick` of the task itself, in a surgery, still starts a run"
    );
}

/// A person who winds down for a reboot reads what still runs, and how to see
/// that all of it has ended.
#[tokio::test]
async fn a_hard_stop_says_how_many_runs_go_on_and_the_queue_shows_their_end() {
    let core = core().await;
    core.ready().await;
    core.task_add(task("t1", "runs")).await.unwrap();

    let set = core.stop("s1", ["hard", FREEZE[1], "a reboot"]).await;
    let shown = core.queue_as(USER).await.unwrap();

    let effect = HARD_EFFECT.replace(", 0 now,", ", 1 now,");
    assert_eq!((set.unwrap().effect, shown.running), (effect, 1));
}

#[tokio::test]
async fn a_hard_stop_holds_a_launch_until_it_is_cleared() {
    let core = core().await;
    core.ready().await;

    let set = core
        .stop("s1", ["hard", "2099-12-24T17:00:00Z", "I need the machine"])
        .await
        .unwrap();
    core.task_add(task("t1", "held")).await.unwrap();
    let held = core.status().await;
    core.clear("c1", "hard").await.unwrap();
    let launched = core.status().await;

    assert_eq!(set.effect, HARD_EFFECT);
    assert_eq!(
        [&held.tasks[0].state, &held.tasks[0].wait],
        ["queued", "hard STOP until 2099-12-24T17:00:00Z"]
    );
    assert_eq!(
        [&launched.tasks[0].state, &launched.tasks[0].wait],
        ["running", ""]
    );
}

#[tokio::test]
async fn the_status_names_the_file_and_the_area_that_a_row_waits_for() {
    let core = core().await;
    core.ready_with(Some(8)).await;
    let row = |n: u64, file: &str| pb::TaskAddRequest {
        footprint_files: vec![file.into()],
        ..task(&format!("t{n}"), "a change")
    };
    for (n, file) in [(1, "src/a.rs"), (2, "src/b.rs"), (3, "src/a.rs")] {
        core.task_add(row(n, file)).await.unwrap();
    }
    core.task_add(row(4, "src/c.rs")).await.unwrap();

    let status = core.status().await;

    let waits: Vec<&str> = status.tasks.iter().map(|task| task.wait.as_str()).collect();
    assert_eq!(
        waits,
        [
            "",
            "",
            "waits for T-1, which may change src/a.rs",
            "waits for a place in the area api: T-1, T-2 are running, and the cap is 2"
        ]
    );
}

#[tokio::test]
async fn the_status_names_the_landing_stop_beside_a_green_head_that_it_holds() {
    let core = core().await;
    core.ready().await;
    core.stop("s1", FREEZE).await.unwrap();
    core.open_pr("abc").await;
    let shown = async || {
        let pr = core.status().await.tasks[0].prs[0].clone();
        [pr.landing_state, pr.landing_held_by]
    };

    let unchecked = shown().await;
    core.observe(12, "abc", PASSED, false).await;
    let green = shown().await;
    core.clear("c1", "landing").await.unwrap();
    let on_clear = shown().await;

    assert_eq!(unchecked, ["open", ""]);
    assert_eq!(green, ["green", "landing STOP until 2099-12-24T17:00:00Z"]);
    assert_eq!(on_clear, ["green", ""]);
    let record = core.writer.state().landings[0].clone();
    assert!(record.arm_requested);
}

/// The second STOP of a scope has another end and another reason. The scope
/// was stopped all the time.
#[tokio::test]
async fn a_second_stop_replaces_the_first_of_its_scope_and_keeps_its_start() {
    let core = core().await;
    core.stop("s1", FREEZE).await.unwrap();
    let since = core.writer.state().stops[0].since;
    core.clock(since + Span::hours(2)).await;
    core.stop("s2", ["hard", "2099-01-01T00:00:00Z", "quiet"])
        .await
        .unwrap();
    let hard_since = core.writer.state().stops[1].since;

    core.stop("s3", ["landing", "2098-01-01T00:00:00Z", "another reason"])
        .await
        .unwrap();
    let replaced = core.stop("s1", FREEZE).await.unwrap();

    let utc = |at: Timestamp| {
        let whole = proto_time(Timestamp(at.0 / 1_000 * 1_000));
        whole.to_string()
    };
    let shown = |scope: &str, since, until: &str, reason: &str| pb::StopStatus {
        scope: scope.into(),
        since: utc(since),
        until: until.into(),
        reason: reason.into(),
    };
    assert_eq!(hard_since, since + Span::hours(2));
    assert_eq!(
        core.status().await.stops,
        [
            shown("hard", hard_since, "2099-01-01T00:00:00Z", "quiet"),
            shown("landing", since, "2098-01-01T00:00:00Z", "another reason"),
        ]
    );
    assert_eq!(replaced.effect, "it is not on any more, see `core status`");
}

/// A STOP with another end is another STOP, and so is one with another reason.
#[tokio::test]
async fn a_retried_set_does_not_take_a_stop_that_differs_in_one_field_for_its_own() {
    let core = core().await;
    let [scope, end, reason] = FREEZE;
    core.stop("s1", FREEZE).await.unwrap();

    core.stop("s2", [scope, "2098-01-01T00:00:00Z", reason])
        .await
        .unwrap();
    let other_end = core.stop("s1", FREEZE).await.unwrap();
    core.stop("s3", [scope, end, "another reason"])
        .await
        .unwrap();
    let other_reason = core.stop("s1", FREEZE).await.unwrap();

    assert_eq!(
        [other_end.effect, other_reason.effect],
        ["it is not on any more, see `core status`"; 2]
    );
}

/// The answer to the first clear was lost, and the user has set a STOP again.
#[tokio::test]
async fn a_clear_that_is_retried_under_a_newer_stop_names_that_stop() {
    let core = core().await;
    core.stop("s1", FREEZE).await.unwrap();
    let first = core.clear("c1", "landing").await.unwrap();
    // A time without seconds is the same time.
    let set = core
        .stop("s2", ["landing", "2099-12-24T18:00+01:00", "again"])
        .await
        .unwrap();

    let again = core.clear("c1", "landing").await.unwrap();

    assert_eq!(set.until, "2099-12-24T17:00:00Z");
    assert_eq!(first.newer, "");
    assert_eq!(
        again,
        pb::StopClearReply {
            event_seq: first.event_seq,
            duplicate: true,
            newer: "a newer landing STOP until 2099-12-24T17:00:00Z is on, see `core status`"
                .into(),
        }
    );
}

/// The end counts from the first call, so a retry of `2h` an hour later does
/// not move it.
#[tokio::test]
async fn a_time_from_now_counts_from_the_first_call_of_the_key() {
    let core = core().await;
    for (key, until, span) in [
        ("m", "45m", Span::mins(45)),
        ("h", "2h", Span::hours(2)),
        ("d", "3d", Span::hours(72)),
        ("longest", "90d", Span::hours(2_160)),
    ] {
        let first = core.stop(key, ["hard", until, "wind down"]).await.unwrap();
        let recorded = core.recorded(key).await;
        let EventBody::StopSet(set) = &recorded.body else {
            panic!("{recorded:?}");
        };
        let from = set.until - recorded.recorded_at;
        assert!(from <= span && span < from + Span::secs(30), "{from:?}");

        let again = core.stop(key, ["hard", until, "wind down"]).await.unwrap();
        assert_eq!(
            again,
            pb::StopSetReply {
                duplicate: true,
                ..first
            }
        );
    }

    let other = core.stop("h", ["hard", "119m", "wind down"]).await;
    assert_eq!(refusal(other), key_of_another(&core.recorded("h").await));
}

/// The first answer was lost, and the STOP has ended since.
#[tokio::test]
async fn a_stop_that_is_retried_after_its_end_gets_its_answer() {
    let core = core().await;
    let set = EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: Timestamp(1_000),
        reason: "wind down".into(),
    });
    let input = NewEvent::new(Actor::User, set).with_key("op/s1");
    let seq = core.writer.submit(input).await.unwrap().events()[1].seq;

    let answer = core
        .stop("s1", ["hard", "1970-01-01T00:00:01Z", "wind down"])
        .await;

    assert_eq!(
        answer.unwrap(),
        pb::StopSetReply {
            event_seq: seq,
            duplicate: true,
            scope: "hard".into(),
            until: "1970-01-01T00:00:01Z".into(),
            effect: "it is not on any more, see `core status`".into(),
        }
    );
}

fn no_end(text: &str) -> String {
    format!(
        "{text} is no end of a STOP: write a time from now as 45m, 2h or 3d, of at most 90 days, \
         or a time with its offset as 2026-12-24T18:00+01:00"
    )
}

#[tokio::test]
async fn the_end_of_a_stop_is_a_short_time_from_now_or_a_time_with_its_offset() {
    let core = core().await;
    let refused = async |end: &str| {
        let refused = refusal(core.stop("new", ["hard", end, "r"]).await);
        assert_eq!(refused.0, Code::InvalidArgument);
        refused.1
    };
    for end in [
        "",
        "soon",
        "2",
        "h",
        "-2h",
        "1.5h",
        "2099-12-24",
        "2099-12-24 18:00:00Z",
        "2099-13-24T18:00:00Z",
        "2099-12-24T18+01:00",
        "91d",
        "2161h",
        "4294967295d",
        "10000-01-01T00:00:00Z",
        "292277026596-12-04T15:30:07Z",
    ] {
        assert_eq!(refused(end).await, no_end(&format!("{end:?}")));
    }
    let cut = format!("\"{}\"...", "9".repeat(40));
    assert_eq!(refused(&"9".repeat(5_000)).await, no_end(&cut));
    for end in ["2099-12-24T18:00", "2099-12-24T18:00:00"] {
        let why = "has no offset from UTC: write that of your zone behind it, as +01:00, or Z for \
                   UTC";
        assert_eq!(refused(end).await, format!("{end:?} {why}"));
    }
}

#[tokio::test]
async fn an_end_that_has_passed_is_refused_with_the_clock_of_the_core() {
    let core = core().await;
    let before = core.writer.state().last_seq;

    for (end, passed) in [
        ("2026-12-01T00:00+01:00", "2026-11-30T23:00:00Z"),
        ("0m", "20"),
    ] {
        let refused = refusal(core.stop("new", ["hard", end, "r"]).await);
        let start = format!("a STOP needs an end after now, and {passed}");
        assert_eq!(refused.0, Code::FailedPrecondition);
        assert!(
            refused.1.starts_with(&start)
                && refused
                    .1
                    .contains("Z has passed: the clock of the core says 20"),
            "{refused:?}"
        );
    }
    assert_eq!(core.writer.state().last_seq, before);
}

/// The clock of the host went back by an hour, and the clock of the rules
/// does not.
#[tokio::test]
async fn an_end_behind_the_clock_of_the_rules_is_refused_with_that_clock() {
    let core = core().await;
    let ahead = Timestamp(now().0 / 1_000 * 1_000) + Span::hours(1);
    core.clock(ahead).await;
    let before = core.writer.state().last_seq;

    let refused = refusal(core.stop("new", ["hard", "45m", "r"]).await);

    assert_eq!(core.writer.state().last_seq, before);
    let clock = proto_time(ahead);
    let end = format!("Z has passed: the clock of the core says {clock}");
    assert_eq!(refused.0, Code::FailedPrecondition);
    assert!(refused.1.ends_with(&end), "{refused:?}");
    core.stop("new", ["hard", "2h", "r"]).await.unwrap();
}

fn no_scope(text: &str) -> String {
    format!(
        "scope {text} is not hard, landing, repairs, host-tag=<tag>, area=<area> or \
         task-class=<kind>:<area>:<tag,tag>"
    )
}

fn no_class(text: &str) -> String {
    format!(
        "{text} is no class of tasks: write <kind>:<area>:<tag,tag>, as worker:ui:linux. A task \
         with no area or no tags has that part empty, as worker::"
    )
}

#[tokio::test]
async fn a_scope_without_its_value_is_refused_with_the_way_to_write_it() {
    let core = core().await;
    let before = core.writer.state().last_seq;
    let no_tag = "the scope host-tag= names no tag: write host-tag=<tag>";
    let no_area = "the scope area= names no area: write area=<area>";
    let empty_tag =
        |class: &str| format!("the class {class:?} has an empty tag: write its tags as linux,gpu");

    for (scope, why) in [
        ("host-tag=", no_tag.to_owned()),
        ("host-tag= ", no_tag.to_owned()),
        ("area=", no_area.to_owned()),
        ("area= \t", no_area.to_owned()),
        ("host-tag", no_scope("\"host-tag\"")),
        ("area", no_scope("\"area\"")),
        ("task-class", no_scope("\"task-class\"")),
        ("hard=", no_scope("\"hard=\"")),
        ("landing=main", no_scope("\"landing=main\"")),
        ("Area=ui", no_scope("\"Area=ui\"")),
        ("host=gpu", no_scope("\"host=gpu\"")),
        ("task-class=", no_class("\"\"")),
        ("task-class=worker", no_class("\"worker\"")),
        ("task-class=worker:ui", no_class("\"worker:ui\"")),
        (
            "task-class=review::",
            "kind \"review\": the skeleton runs worker".into(),
        ),
        (
            "task-class=:ui:linux",
            "kind \"\": the skeleton runs worker".into(),
        ),
        ("task-class=worker:ui:,", empty_tag("worker:ui:,")),
        ("task-class=worker:ui:gpu,", empty_tag("worker:ui:gpu,")),
        ("task-class=worker:ui:a, ,b", empty_tag("worker:ui:a, ,b")),
    ] {
        let set = refusal(core.stop("new", [scope, "2h", "r"]).await);
        let cleared = refusal(core.clear("new", scope).await);
        assert_eq!(set, (Code::InvalidArgument, why), "{scope}");
        assert_eq!(cleared, set);
    }
    assert_eq!(core.writer.state().last_seq, before);
}

#[tokio::test]
async fn a_scope_with_a_value_is_stored_without_the_spaces_and_cleared_as_shown() {
    let core = core().await;
    let class = |area: &str, tags: &[&str]| {
        StopScope::TaskClass(TaskClass {
            kind: JobKind::Worker,
            area: area.into(),
            tags: tags.iter().map(ToString::to_string).collect(),
        })
    };
    let cases = [
        (
            "host-tag= gpu ",
            "host-tag=gpu",
            StopScope::HostTag("gpu".into()),
        ),
        ("area= ui ", "area=ui", StopScope::Area("ui".into())),
        ("area=a=b", "area=a=b", StopScope::Area("a=b".into())),
        (
            "task-class= worker : ui : linux , gpu,gpu",
            "task-class=worker:ui:gpu,linux",
            class("ui", &["gpu", "linux"]),
        ),
        ("task-class=worker::", "task-class=worker::", class("", &[])),
        (
            "task-class=worker:app:web:linux",
            "task-class=worker:app:web:linux",
            class("app:web", &["linux"]),
        ),
    ];
    for (i, (typed, shown, scope)) in cases.into_iter().enumerate() {
        let key = format!("s{i}");
        let end = "2099-12-24T17:00:00Z";

        let set = core.stop(&key, [typed, end, "r"]).await.unwrap();
        let again = core.stop(&key, [shown, end, "r"]).await.unwrap();
        let on = core.status().await.stops;
        let stored = core.recorded(&key).await.body;
        core.clear(&format!("c{i}"), shown).await.unwrap();

        assert_eq!((set.scope.as_str(), again.duplicate), (shown, true));
        let on: Vec<&str> = on.iter().map(|stop| stop.scope.as_str()).collect();
        assert_eq!(on, [shown]);
        assert!(matches!(stored, EventBody::StopSet(set) if set.scope == scope));
    }
    assert_eq!(core.status().await.stops, []);
    assert_eq!(
        refusal(core.clear("new", "area=ui").await),
        (
            Code::FailedPrecondition,
            "no area=ui STOP is on, so there is nothing to clear".into()
        )
    );
}

/// The answer says what is held and what goes on. A value that nothing has is
/// taken, because a host or a task that has it can come.
#[tokio::test]
async fn the_answer_to_a_scoped_stop_says_what_it_holds_and_when_nothing_has_the_value() {
    let core = core().await;
    core.ready_with(Some(8)).await;
    core.task_add(task("t1", "a change")).await.unwrap();
    let host = |tag: &str, note: &str| {
        format!(
            "no host with the tag {tag} gets a new job, also no review, and no task that requires \
             the tag is launched. Only the repair of a pull request, with the review of what it \
             pushes, goes there when no other host takes it. Jobs that are assigned or running go \
             on, merging goes on{note}"
        )
    };
    let rows = |of: &str, note: &str| {
        format!(
            "no task {of} is launched, and no `unstick` of one, in any repo. What is \
             assigned or running goes on, and the pull requests are repaired, reviewed and \
             merged{note}"
        )
    };
    let no_host = ". No registered host has the tag now";
    let no_task = ". No open task is one of them now";

    for (scope, effect) in [
        ("host-tag=linux", host("linux", "")),
        ("host-tag=gpu", host("gpu", no_host)),
        ("area=api", rows("of the area api", "")),
        ("area=ui", rows("of the area ui", no_task)),
        (
            "task-class=worker:api:linux",
            rows(
                "of the kind worker with the area api and exactly the tags linux",
                "",
            ),
        ),
        (
            "task-class=worker:api:linux,gpu",
            rows(
                "of the kind worker with the area api and exactly the tags gpu, linux",
                no_task,
            ),
        ),
        (
            "task-class=worker::",
            rows("of the kind worker with no area and no tags", no_task),
        ),
    ] {
        let set = core.stop(scope, [scope, "2h", "r"]).await.unwrap();
        assert_eq!(set.effect, effect, "{scope}");
    }
}

/// A task that ended is no reason to leave the note out.
#[tokio::test]
async fn a_dropped_task_is_not_one_that_a_stop_on_its_area_holds() {
    let core = core().await;
    core.ready().await;
    core.stop("s1", ["hard", "2h", "r"]).await.unwrap();
    core.task_add(task("t1", "a change")).await.unwrap();
    core.drop_as(USER, "d1", "T-1", "not needed").await.unwrap();

    let set = core.stop("s2", ["area=api", "2h", "r"]).await.unwrap();

    assert!(
        set.effect.ends_with(". No open task is one of them now"),
        "{}",
        set.effect
    );
}

#[tokio::test]
async fn the_status_shows_each_scoped_stop_and_names_it_beside_the_row_that_it_holds() {
    let core = core().await;
    core.ready_with(Some(8)).await;
    for scope in [
        "task-class=worker:docs:linux",
        "area=ui",
        "host-tag=gpu",
        "landing",
        "hard",
    ] {
        core.stop(scope, [scope, "2099-12-24T17:00:00Z", "r"])
            .await
            .unwrap();
    }
    core.clear("c1", "hard").await.unwrap();
    let row = |n: u64, area: &str, tags: &[&str]| pb::TaskAddRequest {
        footprint_files: Vec::new(),
        footprint_area: area.into(),
        tags: tags.iter().map(ToString::to_string).collect(),
        ..task(&format!("t{n}"), "a change")
    };
    for row in [
        row(1, "ui", &["linux"]),
        row(2, "docs", &["linux"]),
        row(3, "api", &["gpu"]),
        row(4, "api", &["linux"]),
    ] {
        core.task_add(row).await.unwrap();
    }

    let status = core.status().await;

    let stops: Vec<&str> = status.stops.iter().map(|s| s.scope.as_str()).collect();
    assert_eq!(
        stops,
        [
            "landing",
            "host-tag=gpu",
            "area=ui",
            "task-class=worker:docs:linux"
        ]
    );
    let waits: Vec<&str> = status.tasks.iter().map(|t| t.wait.as_str()).collect();
    assert_eq!(
        waits,
        [
            "area=ui STOP until 2099-12-24T17:00:00Z",
            "task-class=worker:docs:linux STOP until 2099-12-24T17:00:00Z",
            "host-tag=gpu STOP until 2099-12-24T17:00:00Z",
            ""
        ]
    );
}

#[tokio::test]
async fn the_answer_to_an_unstick_names_the_stop_that_holds_it_and_nothing_after_the_launch() {
    let core = core().await;
    core.ready_with(Some(8)).await;
    core.open_pr("abc").await;
    core.observe(12, "abc", STOPPED, false).await;
    core.stop("s1", ["area=api", "2099-12-24T17:00:00Z", "r"])
        .await
        .unwrap();

    let held = core.unstick("u1", "T-1", "red").await.unwrap();
    core.clear("c1", "area=api").await.unwrap();
    let launched = core.unstick("u1", "T-1", "red").await.unwrap();

    assert_eq!(
        (held.stopped_by.as_str(), held.duplicate),
        ("area=api STOP until 2099-12-24T17:00:00Z", false)
    );
    assert_eq!(
        (launched.stopped_by.as_str(), launched.duplicate),
        ("", true)
    );
}

/// Without a free slot the `unstick` waits too, and no STOP is the reason. The
/// STOP here holds another row.
#[tokio::test]
async fn the_answer_to_an_unstick_names_no_stop_that_does_not_hold_it() {
    let core = core().await;
    core.ready_with(Some(1)).await;
    core.open_pr("abc").await;
    core.observe(12, "abc", STOPPED, false).await;
    core.task_add(pb::TaskAddRequest {
        footprint_files: Vec::new(),
        ..task("t2", "takes the slot")
    })
    .await
    .unwrap();
    core.stop("s1", ["area=ui", "2h", "r"]).await.unwrap();
    core.task_add(pb::TaskAddRequest {
        footprint_area: "ui".into(),
        ..task("t3", "held")
    })
    .await
    .unwrap();

    let waits = core.unstick("u1", "T-1", "red").await.unwrap();

    let status = core.status().await;
    let slot = "no online host with linux has a free slot for claude-cli";
    assert_eq!(status.tasks[0].wait, slot);
    assert!(status.tasks[2].wait.starts_with("area=ui STOP until "));
    assert_eq!(waits.stopped_by, "");
}

#[tokio::test]
async fn a_stop_that_is_refused_records_nothing() {
    let core = core().await;
    core.stop("s1", FREEZE).await.unwrap();
    let recorded = core.recorded("s1").await;
    let long = "é".repeat(1_001);
    let long_scope = "é".repeat(41);
    let cut = no_scope(&format!("\"{}\"...", "é".repeat(40)));

    for (stop, why) in [
        (["Hard", "2h", "r"], no_scope("\"Hard\"").as_str()),
        ([&long_scope, "2h", "r"], &cut),
        (["hard", "2h", " \n"], "a STOP needs --reason"),
        (
            ["hard", "2h", &long],
            "a reason has at most 1000 characters, and this one has 1001",
        ),
    ] {
        let refused = refusal(core.stop("new", stop).await);
        assert_eq!(refused, (Code::InvalidArgument, why.into()));
    }

    let [scope, until, reason] = FREEZE;
    for other in [
        ["hard", until, reason],
        [scope, "2099-12-24T18:00:01+01:00", reason],
        [scope, until, "another reason"],
    ] {
        let refused = refusal(core.stop("s1", other).await);
        assert_eq!(refused, key_of_another(&recorded), "{other:?}");
    }
    assert_eq!(
        [
            refusal(core.clear("s1", "landing").await),
            refusal(core.clear("new", "hard").await),
            refusal(core.clear("new", "all").await),
        ],
        [
            key_of_another(&recorded),
            (
                Code::FailedPrecondition,
                "no hard STOP is on, so there is nothing to clear".into()
            ),
            (Code::InvalidArgument, no_scope("\"all\"")),
        ]
    );
    assert_eq!(core.writer.state().last_seq, recorded.seq);
}

/// Flow 4 refusal 13. A key of the user does not help the driver either.
#[tokio::test]
async fn the_driver_sets_and_clears_no_stop() {
    let core = core().await;
    core.stop("s1", FREEZE).await.unwrap();
    let recorded = core.recorded("s1").await.seq;

    let refused = [
        refusal(core.stop_as(DRIVER, "d1", FREEZE).await),
        refusal(core.stop_as(DRIVER, "s1", FREEZE).await),
        refusal(core.stop_as(DRIVER, "d1", ["area=ui", "2h", "r"]).await),
        refusal(core.stop_as(DRIVER, "d1", ["area=", "2h", "r"]).await),
        refusal(core.clear_as(DRIVER, "d2", "landing").await),
        refusal(core.clear_as(DRIVER, "d2", "host-tag=gpu").await),
    ];

    let why = "only the user sets or clears a STOP: ask the user";
    assert_eq!(
        refused,
        [(); 6].map(|()| (Code::PermissionDenied, why.into()))
    );
    assert_eq!(
        refusal(core.stop_as("fco_other", "d3", FREEZE).await),
        (Code::Unauthenticated, "unknown operator token".into())
    );
    assert_eq!(core.writer.state().last_seq, recorded);
    assert_eq!(core.status().await.stops.len(), 1);
}

/// A core whose surgeries file their bugs on `repo`.
async fn core_that_files_on(repo: Option<&str>) -> Core {
    core_for(true, &[Tier::Standard], &[], None, fc_domain::step, repo).await
}

fn surgery(key: &str) -> pb::SurgeryOpenRequest {
    pb::SurgeryOpenRequest {
        idempotency_key: key.into(),
        reason: "nothing is launched".into(),
        tried: "core effect retry".into(),
        same_as: String::new(),
        crash_loops: vec![],
        direct: None,
    }
}

fn the_end(key: &str, surgery: &str, outcome: &str, detail: &str) -> pb::SurgeryCloseRequest {
    pb::SurgeryCloseRequest {
        idempotency_key: key.into(),
        surgery_id: surgery.into(),
        outcome: outcome.into(),
        detail: detail.into(),
    }
}

impl Core {
    async fn open(
        &self,
        message: pb::SurgeryOpenRequest,
    ) -> Result<pb::SurgeryOpenReply, tonic::Status> {
        let reply = self.service.surgery_open(request(DRIVER, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn close(
        &self,
        message: pb::SurgeryCloseRequest,
    ) -> Result<pb::SurgeryCloseReply, tonic::Status> {
        let reply = self.service.surgery_close(request(USER, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn kill(
        &self,
        key: &str,
        attempt: &str,
        surgery: &str,
        reason: &str,
    ) -> Result<pb::AttemptKillReply, tonic::Status> {
        let message = pb::AttemptKillRequest {
            idempotency_key: key.into(),
            attempt: attempt.into(),
            surgery_id: surgery.into(),
            reason: reason.into(),
        };
        let reply = self.service.attempt_kill(request(DRIVER, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn revoke(
        &self,
        token: &str,
        key: &str,
        host: &str,
        surgery: &str,
        reason: &str,
    ) -> Result<pb::HostRevokeReply, tonic::Status> {
        let message = pb::HostRevokeRequest {
            idempotency_key: key.into(),
            host_id: host.into(),
            surgery_id: surgery.into(),
            reason: reason.into(),
        };
        let reply = self.service.host_revoke(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn surgeries(&self) -> Vec<pb::SurgeryStatus> {
        let asked = request(DRIVER, pb::SurgeryListRequest {});
        let reply = self.service.surgery_list(asked).await.unwrap();
        reply.into_inner().surgeries
    }
}

fn first_boot(core: &Core) -> pb::BootStatus {
    pb::BootStatus {
        at: whole_second(core.writer.state().boot.as_ref().unwrap().at),
        core_version: "0.1.0".into(),
        rules_version: fc_domain::RULES_VERSION,
        down_for: String::new(),
    }
}

/// The state keeps the last 50, so at 50 there can have been more.
#[tokio::test]
async fn the_status_says_when_its_list_of_boots_is_full() {
    let core = core_that_files_on(None).await;
    let boot = core.writer.state().boot.clone().unwrap();
    let booted = |n: usize| {
        EventBody::CoreBooted(CoreBooted {
            core_version: boot.core_version.clone(),
            boot_id: format!("boot-{n}"),
            at: boot.at,
            config: CoreConfig::default(),
            rules_version: boot.rules_version,
        })
    };
    let listed = async || {
        let status = core.status().await;
        (status.boots.len(), status.more_boots)
    };

    for n in 2..50 {
        core.submit(booted(n)).await;
    }
    assert_eq!(listed().await, (49, false));
    for n in 50..52 {
        core.submit(booted(n)).await;
        assert_eq!(listed().await, (50, true));
    }
}

fn whole_second(at: Timestamp) -> String {
    let whole = Timestamp(at.0 / 1_000 * 1_000);
    proto_time(whole).to_string()
}

const NO_FACTORY_REPO: &str = "core.toml does not say which repository is the one of \
    factory-core, and a surgery files a bug there. Put this line above the first [section] of \
    core.toml, and start the core again: factory_repo = '<owner>/<repo>'";
const NOT_ENROLLED: &str = "acme/factory is the factory_repo of core.toml and is not enrolled, \
    and a surgery files a bug there. Enrol it: core repo add acme/factory --integration-branch \
    <branch>, or correct the name in core.toml and start the core again";

/// GitHub takes a name in any case, and the core does not.
#[tokio::test]
async fn a_factory_repo_in_another_case_is_told_the_enrolled_name() {
    let core = core_that_files_on(Some("Acme/Widgets")).await;
    core.ready().await;

    let refused = refusal(core.open(surgery("s")).await);

    let why = "Acme/Widgets is the factory_repo of core.toml and is not enrolled, and a surgery \
               files a bug there. acme/widgets is enrolled: write it so in core.toml, and start \
               the core again";
    assert_eq!(refused, (Code::FailedPrecondition, why.into()));
}

/// The bug can be from before another name in `core.toml`.
#[tokio::test]
async fn a_surgery_for_the_same_fault_is_on_the_repository_of_its_bug() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.open(surgery("s1")).await.unwrap();
    let elsewhere = OperatorService::new(
        core.writer.clone(),
        tokens(),
        true,
        Some(RepoName("acme/other".into())),
    );
    let same = pb::SurgeryOpenRequest {
        same_as: "T-1".into(),
        ..surgery("s2")
    };

    elsewhere.surgery_open(request(DRIVER, same)).await.unwrap();

    let state = core.writer.state();
    let repos: Vec<_> = state
        .surgeries
        .values()
        .map(|s| s.repo.0.as_str())
        .collect();
    assert_eq!(repos, ["acme/widgets", "acme/widgets"]);
}

/// The status says it before a person needs a surgery, in the words of the refusal.
#[tokio::test]
async fn a_surgery_needs_the_enrolled_repository_of_the_factory() {
    let unset = core_that_files_on(None).await;
    let core = core_that_files_on(Some("acme/factory")).await;

    let refused = refusal(unset.open(surgery("s")).await);
    assert_eq!(refused, (Code::FailedPrecondition, NO_FACTORY_REPO.into()));
    assert_eq!(unset.status().await.no_surgery, NO_FACTORY_REPO);
    let refused = refusal(core.open(surgery("s")).await);
    assert_eq!(refused, (Code::FailedPrecondition, NOT_ENROLLED.into()));
    assert_eq!(core.status().await.no_surgery, NOT_ENROLLED);

    core.repo_add("repo", "acme/factory").await.unwrap();
    assert_eq!(core.status().await.no_surgery, "");
    assert_eq!(core.surgeries().await, []);
    core.open(surgery("s")).await.unwrap();
}

#[tokio::test]
async fn a_surgery_is_opened_once_per_key_and_added_to_the_bug_that_it_names() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.task_add(task("t1", "another")).await.unwrap();

    let first = core.open(surgery("s1")).await.unwrap();
    let again = core.open(surgery("s1")).await.unwrap();
    let same = pb::SurgeryOpenRequest {
        same_as: "T-2".into(),
        ..surgery("s2")
    };
    let second = core.open(same.clone()).await.unwrap();
    let second_again = core.open(same).await.unwrap();

    let reply = |seq, duplicate, id: &str| pb::SurgeryOpenReply {
        event_seq: seq,
        duplicate,
        surgery_id: id.into(),
        bug_task: "T-2".into(),
        repaired_before: vec![],
    };
    let [s1, s2] = [core.recorded("s1").await, core.recorded("s2").await];
    assert_eq!(
        [first, again],
        [false, true].map(|d| reply(s1.seq, d, "S-1"))
    );
    assert_eq!(
        [second, second_again],
        [false, true].map(|d| reply(s2.seq, d, "S-2"))
    );
    assert_eq!(s1.actor, Actor::Driver);
    let status = core.status().await;
    assert_eq!(status.tasks.len(), 2);
    let title = "The factory needed surgery S-1: nothing is launched";
    assert_eq!(status.tasks[1].title, title);

    // The same key for anything else is refused.
    let mut others = [(); 5].map(|()| surgery("s1")).to_vec();
    others.push(surgery("t1"));
    others[0].reason = "another".into();
    others[1].tried = "another".into();
    others[2].same_as = "T-2".into();
    others[3].crash_loops = vec![5];
    others[4].direct = Some(by_hand());
    for other in others {
        let refused = refusal(core.open(other).await);
        assert_eq!(refused.0, Code::FailedPrecondition);
        assert!(
            refused.1.contains("the key was first used by"),
            "{refused:?}"
        );
    }
}

#[tokio::test]
async fn a_surgery_without_a_usable_text_is_refused_and_records_nothing() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    let before = core.status().await.last_event_seq;
    let of = |change: fn(&mut pb::SurgeryOpenRequest)| {
        let mut message = surgery("s");
        change(&mut message);
        message
    };

    for (message, why) in [
        (of(|m| m.reason = " ".into()), "a surgery needs --reason"),
        (
            of(|m| m.tried = " \n".into()),
            "a surgery needs --tried: the ordinary actions that did not help. Without one, try \
             those first",
        ),
        (
            of(|m| m.tried = "x".repeat(20_001)),
            "--tried has 20001 bytes, at most 20000",
        ),
    ] {
        let refused = refusal(core.open(message).await);
        assert_eq!(refused, (Code::InvalidArgument, why.into()));
    }
    for message in [
        of(|m| m.reason = "x".repeat(1_001)),
        of(|m| m.same_as = "S-1".into()),
    ] {
        let refused = refusal(core.open(message).await);
        assert_eq!(refused.0, Code::InvalidArgument);
    }
    let unknown = refusal(core.open(of(|m| m.same_as = "T-9".into())).await);
    let why = "T-9 is not a task. Leave out --same-as, and the surgery gets a bug of its own";
    assert_eq!(unknown, (Code::FailedPrecondition, why.into()));
    let unknown = refusal(core.open(of(|m| m.crash_loops = vec![5])).await);
    let why = "no crash loop of the core is recorded for 5. The alert `repair-unrecorded` in \
               `core status` has the number to give";
    assert_eq!(unknown, (Code::FailedPrecondition, why.into()));
    assert_eq!(core.status().await.last_event_seq, before);

    let longest = of(|m| m.tried = "x".repeat(20_000));
    core.open(longest).await.unwrap();
    // The status has its start, and the list has all of it.
    let shown = &core.status().await.surgeries[0].tried;
    assert!(shown.starts_with("xxx") && shown.ends_with(" of 20000 bytes cut]"));
    assert!((250..=300).contains(&shown.len()), "{}", shown.len());
    assert_eq!(core.surgeries().await[0].tried.len(), 20_000);
}

fn by_hand() -> pb::DirectRepair {
    pb::DirectRepair {
        started_at: "2026-12-24T03:10+01:00".into(),
        ended_at: "2026-12-24T02:40:30Z".into(),
        steps: vec!["stopped the core".into(), " a new disk\n".into()],
        from_version: "aec7608".into(),
        to_version: "7567e34 ".into(),
        store_change: "projection-rebuilt".into(),
        dump_ref: "/srv/dumps/a.dump".into(),
    }
}

fn crash_loop(failed_at: i64) -> EventBody {
    EventBody::CoreCrashLooped(CoreCrashLooped {
        failed_at: Timestamp(failed_at),
        core_version: "0.1.0".into(),
        exit_status: "70".into(),
        journal_tail: String::new(),
    })
}

/// Flow 8 §8. It is recorded afterwards, so there can be nothing that was tried before.
#[tokio::test]
async fn a_repair_by_hand_is_recorded_with_what_was_done() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    for failed_at in [7, 5, 6] {
        core.submit(crash_loop(failed_at)).await;
    }
    let direct = pb::SurgeryOpenRequest {
        tried: String::new(),
        crash_loops: vec![7, 5, 7, 6],
        direct: Some(by_hand()),
        ..surgery("s1")
    };

    let first = core.open(direct.clone()).await.unwrap();
    // The order and a number that is there twice say nothing else.
    let retried = pb::SurgeryOpenRequest {
        crash_loops: vec![5, 6, 7],
        ..direct
    };
    let again = core.open(retried).await.unwrap();

    assert_eq!((first.duplicate, again.duplicate), (false, true));
    let recorded = core.recorded("s1").await;
    let EventBody::SurgeryOpened(opened) = recorded.body else {
        panic!("{recorded:?}");
    };
    let repair = DirectRepair {
        started_at: Timestamp(1_798_078_200_000),
        ended_at: Timestamp(1_798_080_030_000),
        steps: vec!["stopped the core".into(), "a new disk".into()],
        from_version: "aec7608".into(),
        to_version: "7567e34".into(),
        store_change: StoreChange::ProjectionRebuilt,
        dump_ref: "/srv/dumps/a.dump".into(),
    };
    assert_eq!(
        (opened.mode, opened.repair),
        (SurgeryMode::Direct, Some(repair))
    );
    assert_eq!(opened.crash_loop, Some(Timestamp(5)));
    assert_eq!(opened.other_crash_loops, [Timestamp(6), Timestamp(7)]);
    let shown = "from 2026-12-24T02:10:00Z to 2026-12-24T02:40:30Z, with the dump \
                 /srv/dumps/a.dump\n1. stopped the core\n2. a new disk\nversion before: \
                 aec7608\nversion after: 7567e34\nthe stored state was deleted, and the core made \
                 it again from the log";
    assert_eq!(core.surgeries().await[0].repaired, shown);
    let status = core.status().await;
    assert!(status.alerts.iter().all(|a| a.kind != "repair-unrecorded"));
    assert_eq!(status.surgeries[0].repaired, shown);
}

/// A second surgery on a crash loop files a second bug, and the answer says so. The first
/// one keeps the crash loop.
#[tokio::test]
async fn a_crash_loop_that_has_a_surgery_already_is_told() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    for failed_at in [5, 6] {
        core.submit(crash_loop(failed_at)).await;
    }
    let of = |key, crash_loops| pb::SurgeryOpenRequest {
        crash_loops,
        ..surgery(key)
    };

    let first = core.open(of("s1", vec![5])).await.unwrap();
    let second = core.open(of("s2", vec![6, 5])).await.unwrap();
    let [first_again, second_again] = [
        core.open(of("s1", vec![5])).await.unwrap(),
        core.open(of("s2", vec![6, 5])).await.unwrap(),
    ];

    let before = pb::RepairedBefore {
        crash_loop: 5,
        surgery_id: "S-1".into(),
        bug_task: first.bug_task.clone(),
        bug_ended: false,
    };
    assert_ne!(first.bug_task, second.bug_task);
    assert_eq!(
        (first.repaired_before, first_again.repaired_before),
        (vec![], vec![])
    );
    assert_eq!(second.repaired_before, [before]);
    assert_eq!(second_again.repaired_before, second.repaired_before);
}

/// The bug of the first surgery of the log is done, and that of the second is dropped
/// between the command and its retry.
#[tokio::test]
async fn the_bug_of_an_earlier_surgery_is_told_as_ended_when_it_is_done_or_dropped() {
    let repo = RepoName("acme/widgets".into());
    let filed = |n: u64| {
        let opened = SurgeryOpened {
            surgery_id: fc_domain::SurgeryId(n),
            reason: "it ends".into(),
            tried: "a new start".into(),
            same_as: None,
            bug_task: TaskId(n),
            repo: repo.clone(),
            crash_loop: Some(Timestamp(4 + i64::try_from(n).unwrap())),
            other_crash_loops: vec![],
            mode: SurgeryMode::Commands,
            repair: None,
        };
        let bug = TaskCreated {
            task_id: TaskId(n),
            repo: repo.clone(),
            title: "it ends".into(),
            text: String::new(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P2,
            footprint: Footprint::default(),
            required_tags: BTreeSet::new(),
            deps: Vec::new(),
            needs: Vec::new(),
            source: TaskSource::Surgery {
                surgery_id: fc_domain::SurgeryId(n),
            },
            fix_of: None,
            rulings: Vec::new(),
            covers: vec![],
            fault_of: None,
        };
        [
            EventBody::SurgeryOpened(opened),
            EventBody::TaskCreated(bug),
        ]
    };
    let mut log = vec![
        EventBody::RepoEnrolled(RepoEnrolled {
            repo: repo.clone(),
            integration_branch: "master".into(),
            installation_id: None,
            spec_paths: Vec::new(),
            own: true,
        }),
        crash_loop(5),
        crash_loop(6),
    ];
    log.extend([1, 2].into_iter().flat_map(filed));
    log.push(EventBody::TaskStateChanged(TaskStateChanged {
        task_id: TaskId(1),
        from: TaskState::QUEUED,
        to: TaskState::Done { finished_by: None },
        cause: TransitionCause::PrsMerged,
    }));
    let files_on = Some("acme/widgets");
    let core = core_for(true, &[], &log, None, fc_domain::step, files_on).await;
    let third = pb::SurgeryOpenRequest {
        crash_loops: vec![5, 6],
        ..surgery("s3")
    };
    let ended = |reply: pb::SurgeryOpenReply| {
        let before = reply.repaired_before.into_iter();
        let before = before.map(|it| (it.surgery_id, it.bug_task, it.bug_ended));
        before.collect::<Vec<_>>()
    };
    let told = |n: u64, bug_ended| (format!("S-{n}"), format!("T-{n}"), bug_ended);

    let opened = core.open(third.clone()).await.unwrap();
    core.drop_as(DRIVER, "d", "T-2", "not needed")
        .await
        .unwrap();
    let again = core.open(third).await.unwrap();

    assert_eq!(ended(opened), [told(1, true), told(2, false)]);
    assert_eq!(ended(again), [told(1, true), told(2, true)]);
}

type Change = fn(&mut pb::DirectRepair);

#[tokio::test]
async fn a_repair_by_hand_that_is_not_told_whole_is_refused() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    let before = core.status().await.last_event_seq;
    let open = async |direct: pb::DirectRepair| {
        let message = pb::SurgeryOpenRequest {
            direct: Some(direct),
            ..surgery("s")
        };
        core.open(message).await
    };

    let steps = "a direct repair needs --step once for each thing that was done";
    let no_time = "is no time with its offset from UTC: write it as 2026-12-24T18:00+01:00, or as \
                   2026-12-24T17:00Z";
    let no_start = format!("--started \"2026-12-24T03:10\" {no_time}");
    let no_end = format!("--ended \"\" {no_time}");
    let cases: [(Change, &str); 10] = [
        (|m| m.started_at = "2026-12-24T03:10".into(), &no_start),
        (|m| m.ended_at = String::new(), &no_end),
        (
            |m| m.ended_at = "2026-12-24T03:09:59+01:00".into(),
            "--ended is before --started",
        ),
        (|m| m.steps = vec![], steps),
        (|m| m.steps.push(" \n".into()), steps),
        (
            |m| m.store_change = "events".into(),
            "--store-change \"events\" is not none, projection-rebuilt or restored",
        ),
        (
            |m| m.from_version = " ".into(),
            "a direct repair needs --from-version",
        ),
        (
            |m| m.to_version = String::new(),
            "a direct repair needs --to-version",
        ),
        (
            |m| m.dump_ref = String::new(),
            "a direct repair needs --dump",
        ),
        (
            |m| m.dump_ref = "é".repeat(1_001),
            "--dump has 1001 characters, at most 1000",
        ),
    ];
    for (change, why) in cases {
        let mut direct = by_hand();
        change(&mut direct);
        let refused = refusal(open(direct).await);
        assert_eq!(refused, (Code::InvalidArgument, why.into()));
    }
    let of_tomorrow = pb::DirectRepair {
        ended_at: "2199-12-24T03:10Z".into(),
        ..by_hand()
    };
    let refused = refusal(open(of_tomorrow).await).1;
    let start = "--ended is after now, which is 20";
    assert!(refused.starts_with(start), "{refused}");
    assert!(refused.ends_with("Z. Look at the offset from UTC"));

    // What the run on the bug reads of it, without the step.
    let words = "1. \nversion before: aec7608\nversion after: 7567e34\nthe stored state was \
                 deleted, and the core made it again from the log";
    let most = 20_000 - "core effect retry".len() - words.len();
    let with_a_step_of = |length| pb::DirectRepair {
        steps: vec!["x".repeat(length)],
        ended_at: by_hand().started_at,
        dump_ref: "é".repeat(1_000),
        ..by_hand()
    };
    let too_long = refusal(open(with_a_step_of(most + 1)).await).1;
    let why = "--tried, the steps and the versions have 20001 bytes, at most 20000";
    assert_eq!(too_long, why);
    assert_eq!(core.status().await.last_event_seq, before);
    open(with_a_step_of(most)).await.unwrap();
    // The status has the start of it, as of what was tried.
    let shown = core.status().await.surgeries[0].repaired.len();
    assert!((250..=300).contains(&shown), "{shown}");
}

#[tokio::test]
async fn a_surgery_is_closed_once_with_its_outcome() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    for key in ["s1", "s2", "s3", "s4"] {
        core.open(surgery(key)).await.unwrap();
    }

    let first = core.close(the_end("c1", "S-1", "resolved", "")).await;
    let again = core.close(the_end("c1", "S-1", "resolved", "")).await;
    let failed = the_end("c2", "S-2", "failed", "no way in");
    core.close(failed).await.unwrap();
    let escalated = the_end("c3", "S-3", "escalated", "x");
    core.close(escalated).await.unwrap();

    let recorded = core.recorded("c1").await;
    let reply = |duplicate| pb::SurgeryCloseReply {
        event_seq: recorded.seq,
        duplicate,
        taken_back: vec![],
    };
    assert_eq!(
        [first.unwrap(), again.unwrap()],
        [reply(false), reply(true)]
    );
    assert_eq!(recorded.actor, Actor::User);
    let shown = core.surgeries().await;
    let ends: Vec<_> = shown
        .iter()
        .map(|s| [&s.surgery_id, &s.bug_task, &s.outcome, &s.detail].map(String::as_str))
        .collect();
    assert_eq!(
        ends,
        [
            ["S-4", "T-4", "", ""],
            ["S-3", "T-3", "escalated", "x"],
            ["S-2", "T-2", "failed", "no way in"],
            ["S-1", "T-1", "resolved", ""],
        ]
    );
    assert_eq!(core.status().await.surgeries, shown[..1]);
    assert_eq!(shown[0].closed_at, "");
    let state = core.writer.state();
    let last = &state.surgeries[&fc_domain::SurgeryId(1)];
    let closed_at = last.closed.as_ref().unwrap().at;
    assert_eq!(
        shown[3],
        pb::SurgeryStatus {
            surgery_id: "S-1".into(),
            bug_task: "T-1".into(),
            opened_at: whole_second(last.opened_at),
            reason: "nothing is launched".into(),
            tried: "core effect retry".into(),
            outcome: "resolved".into(),
            closed_at: whole_second(closed_at),
            detail: String::new(),
            repaired: String::new(),
        }
    );

    for (message, code, why) in [
        (
            the_end("c", "S-1", "failed", ""),
            Code::FailedPrecondition,
            "S-1 is closed already",
        ),
        (
            the_end("c", "S-9", "failed", ""),
            Code::FailedPrecondition,
            "S-9 is not a surgery",
        ),
        (
            the_end("c", "S-4", "done", ""),
            Code::InvalidArgument,
            "the outcome \"done\" is not resolved, failed or escalated",
        ),
    ] {
        assert_eq!(refusal(core.close(message).await), (code, why.into()));
    }
    let long = the_end("c", "S-4", "failed", &"x".repeat(1_001));
    let refused = refusal(core.close(long).await);
    let why = "--detail has 1001 characters, at most 1000";
    assert_eq!(refused, (Code::InvalidArgument, why.into()));
    let longest = "é".repeat(1_000);
    let blank = the_end("c5", "S-4", "failed", " \n");
    core.close(blank).await.unwrap();
    assert_eq!(core.surgeries().await[0].detail, "");
    core.open(surgery("s5")).await.unwrap();
    let end = the_end("c6", "S-5", "failed", &longest);
    core.close(end).await.unwrap();
    assert_eq!(core.surgeries().await[0].detail, longest);
}

#[tokio::test]
async fn a_surgery_command_needs_a_token() {
    let core = core().await;
    let open = core.service.surgery_open(request("x", surgery("s"))).await;
    let end = the_end("c", "S-1", "failed", "");
    let close = core.service.surgery_close(request("x", end)).await;
    let list = request("x", pb::SurgeryListRequest {});
    let list = core.service.surgery_list(list).await;
    let codes = [refusal(open).0, refusal(close).0, refusal(list).0];
    assert_eq!(codes, [Code::Unauthenticated; 3]);
}

/// What a refusal says when no surgery is open.
fn open_one_for(command: &str) -> String {
    format!(
        "`core surgery open --reason <what is wrong> --tried <the ordinary actions that did not \
         help>` prints an id S-n, and then `{command} --surgery <S-n> --reason <text>` does this"
    )
}

/// The refusal has the next commands, also for who types the command of an older core.
#[tokio::test]
async fn an_unstick_without_a_surgery_is_told_what_to_type() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.task_add(task("t1", "add a health endpoint"))
        .await
        .unwrap();
    core.block_at_relaunch_cap(1).await;
    let unstick = async |key: &str, surgery: &str| {
        let message = pb::TaskUnstickRequest {
            idempotency_key: key.into(),
            task_id: "T-1".into(),
            reason: "retry".into(),
            surgery_id: surgery.into(),
        };
        core.service.task_unstick(request(DRIVER, message)).await
    };

    let none = "this command belongs to a surgery, and none is named.";
    let open_one = open_one_for("core task unstick T-1");
    let why = format!("{none} {open_one}");
    assert_eq!(
        refusal(unstick("u", "").await),
        (Code::FailedPrecondition, why)
    );
    assert_eq!(
        refusal(unstick("u", "3").await),
        (
            Code::InvalidArgument,
            "expected an id like S-<n>, got \"3\"".into()
        )
    );
    core.open(surgery("s")).await.unwrap();
    let why = format!(
        "{none} For the fault of a surgery that is open, give `core task unstick T-1 --surgery S-1 \
         --reason <text>`. For another fault: {open_one}"
    );
    assert_eq!(
        refusal(unstick("u", "").await),
        (Code::FailedPrecondition, why)
    );
    unstick("u", "S-1").await.unwrap();
    let EventBody::TaskUnstuck(recorded) = core.recorded("u").await.body else {
        panic!("an unstick");
    };
    assert_eq!(recorded.surgery_id, Some(fc_domain::SurgeryId(1)));
}

/// `core surgery open` would be refused too, so each refusal says that and why.
#[tokio::test]
async fn a_core_without_a_repository_for_the_bug_says_so_before_a_surgery_is_opened() {
    let core = core_that_files_on(None).await;
    core.ready().await;
    core.task_add(task("t1", "one")).await.unwrap();
    let run = core.start(1).await;
    let run_name = run.to_string();
    let not_yet = |command: &str| {
        let why = format!(
            "this command belongs to a surgery, and none is named. {}. No surgery that needs a new \
             bug can be opened yet: core.toml does not say which repository is the one of \
             factory-core, and a surgery files a bug there. Put this line above the first [section] \
             of core.toml, and start the core again: factory_repo = '<owner>/<repo>'",
            open_one_for(command)
        );
        (Code::FailedPrecondition, why)
    };

    let kill = refusal(core.kill("k", &run_name, "", "r").await);
    let revoke = refusal(core.revoke(DRIVER, "r", "work-1", "", "r").await);
    core.die(run, Cause::InvalidResult).await;
    for _ in 0..2 {
        let next = core.start(1).await;
        core.die(next, Cause::InvalidResult).await;
    }
    let unstick = pb::TaskUnstickRequest {
        idempotency_key: "u".into(),
        task_id: "T-1".into(),
        reason: "r".into(),
        surgery_id: String::new(),
    };
    let unstick = refusal(core.service.task_unstick(request(DRIVER, unstick)).await);

    assert_eq!(kill, not_yet(&format!("core attempt kill {run}")));
    assert_eq!(revoke, not_yet("core host revoke work-1"));
    assert_eq!(unstick, not_yet("core task unstick T-1"));
}

/// A hard STOP holds the `unstick`, so the close of its surgery takes it back.
#[tokio::test]
async fn the_end_of_a_surgery_names_the_task_whose_unstick_it_takes_back() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.task_add(task("t1", "add a health endpoint"))
        .await
        .unwrap();
    core.block_at_relaunch_cap(1).await;
    core.open(surgery("s1")).await.unwrap();
    core.open(surgery("s2")).await.unwrap();
    core.stop("h", ["hard", "2h", "r"]).await.unwrap();
    let unstick = pb::TaskUnstickRequest {
        idempotency_key: "u".into(),
        task_id: "T-1".into(),
        reason: "retry".into(),
        surgery_id: "S-1".into(),
    };
    let unstick = core.service.task_unstick(request(DRIVER, unstick)).await;
    unstick.unwrap();

    let other = core.close(the_end("c2", "S-2", "resolved", "")).await;
    let its_own = core.close(the_end("c1", "S-1", "resolved", "")).await;
    let again = core.close(the_end("c1", "S-1", "resolved", "")).await;

    let taken_back = [other, its_own, again].map(|reply| reply.unwrap().taken_back);
    assert_eq!(
        taken_back,
        [vec![], vec!["T-1".to_owned()], vec!["T-1".to_owned()]]
    );
}

#[tokio::test]
async fn a_kill_is_recorded_once_and_says_which_host_is_told() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.open(surgery("s")).await.unwrap();
    let sent = core.start(1).await;
    core.task_add(task("t2", "another")).await.unwrap();
    let not_sent = core.current(2);
    let (sent_name, not_sent_name) = (sent.to_string(), not_sent.to_string());
    let before = core.status().await.last_event_seq;

    let not_an_attempt = |text: &str| {
        let why = format!("{text:?} is not an attempt: write its job and its number, as J-41/2");
        (Code::InvalidArgument, why)
    };
    for text in ["J-1", "J-01/1", "J-1/+1", "T-1/1", "J-1/x"] {
        let refused = refusal(core.kill("k", text, "S-1", "r").await);
        assert_eq!(refused, not_an_attempt(text));
    }
    assert_eq!(
        refusal(core.kill("k", &sent_name, "S-1", " ").await),
        (Code::InvalidArgument, "a kill needs --reason".into())
    );
    assert_eq!(
        refusal(core.kill("k", "J-99/1", "", "r").await),
        (Code::FailedPrecondition, "J-99/1 is not an attempt".into())
    );
    let refused = refusal(core.kill("k", &sent_name, "S-7", "r").await);
    assert_eq!(refused.0, Code::FailedPrecondition);
    assert!(
        refused.1.starts_with("S-7 is not a surgery."),
        "{refused:?}"
    );
    assert_eq!(core.status().await.last_event_seq, before);

    let first = core.kill("k1", &sent_name, "S-1", "it hangs").await;
    let again = core.kill("k1", &sent_name, "S-1", "it hangs").await;
    let other = core.kill("k2", &not_sent_name, "S-1", "it hangs").await;

    let recorded = core.recorded("k1").await;
    let reply = |duplicate| pb::AttemptKillReply {
        event_seq: recorded.seq,
        duplicate,
        told: "work-1".into(),
    };
    assert_eq!([first.unwrap(), again.unwrap()], [false, true].map(reply));
    assert_eq!(other.unwrap().told, "");
    assert_eq!(recorded.actor, Actor::Driver);
    let killed = AttemptKillRequested {
        at: sent,
        surgery_id: fc_domain::SurgeryId(1),
        reason: "it hangs".into(),
    };
    assert_eq!(recorded.body, EventBody::AttemptKillRequested(killed));

    // The same key for anything else is refused.
    for other in [
        core.kill("k1", &not_sent_name, "S-1", "it hangs").await,
        core.kill("k1", &sent_name, "S-2", "it hangs").await,
        core.kill("k1", &sent_name, "S-1", "another").await,
        core.kill("s", &sent_name, "S-1", "it hangs").await,
    ] {
        let refused = refusal(other);
        assert!(
            refused.1.contains("the key was first used by"),
            "{refused:?}"
        );
    }
}

/// The user can take a machine out for no fault (F8-J23). The driver repairs one.
#[tokio::test]
async fn a_host_is_revoked_once_and_the_driver_needs_a_surgery_for_it() {
    let core = core_that_files_on(Some("acme/widgets")).await;
    core.ready().await;
    core.service
        .host_add(host_add("h2", "work-2", ""))
        .await
        .unwrap();
    core.task_add(task("t1", "one")).await.unwrap();
    let run = core.start(1).await;

    let refused = refusal(core.revoke(DRIVER, "r", "work-2", "", "old").await);
    let why = format!(
        "this command belongs to a surgery, and none is named. {}",
        open_one_for("core host revoke work-2")
    );
    assert_eq!(refused, (Code::FailedPrecondition, why));
    let refused = refusal(core.revoke(DRIVER, "r", "work-3", "", "old").await);
    assert_eq!(
        refused,
        (Code::FailedPrecondition, "work-3 is not a host".into())
    );
    let refused = refusal(core.revoke(USER, "r", "work-2", "", " ").await);
    assert_eq!(
        refused,
        (Code::InvalidArgument, "a revoke needs --reason".into())
    );
    let idle = core.revoke(USER, "r1", "work-2", "", "old").await.unwrap();
    assert_eq!((idle.ended, idle.usage_probe_pool), (vec![], String::new()));
    assert!(!idle.none_left);

    core.open(surgery("s")).await.unwrap();
    let first = core.revoke(DRIVER, "r2", "work-1", "S-1", "broken").await;
    let again = core.revoke(DRIVER, "r2", "work-1", "S-1", "broken").await;

    let recorded = core.recorded("r2").await;
    let reply = |duplicate| pb::HostRevokeReply {
        event_seq: recorded.seq,
        duplicate,
        ended: vec![run.to_string(), core.current(2).to_string()],
        usage_probe_pool: "sub".into(),
        none_left: true,
    };
    assert_eq!([first.unwrap(), again.unwrap()], [false, true].map(reply));
    let revoked = HostRevoked {
        host_id: host(),
        surgery_id: Some(fc_domain::SurgeryId(1)),
        reason: "broken".into(),
    };
    assert_eq!(recorded.body, EventBody::HostRevoked(revoked));
    let other = refusal(core.revoke(DRIVER, "r2", "work-1", "S-1", "old").await);
    assert!(other.1.contains("the key was first used by"), "{other:?}");
    let shown = core.status().await;
    let states: Vec<_> = shown.hosts.iter().map(|h| h.state.as_str()).collect();
    assert_eq!(states, ["revoked", "revoked"]);
    // `work-1` registered with this tag.
    let stop = core.stop("s1", ["host-tag=linux", "2h", "r"]).await;
    let effect = stop.unwrap().effect;
    assert!(
        effect.ends_with(". No registered host has the tag now"),
        "{effect}"
    );
}

/// Another host still reports the usage of the pool.
#[tokio::test]
async fn a_revoke_names_no_pool_that_another_host_reports() {
    let core = core().await;
    core.ready().await;
    for (key, name) in [("h2", "work-2"), ("h3", "work-3")] {
        let enrol = host_add(key, name, "sub");
        core.service.host_add(enrol).await.unwrap();
    }

    let mut pools = Vec::new();
    for host in ["work-1", "work-2", "work-3"] {
        let reply = core.revoke(USER, host, host, "", "old").await.unwrap();
        pools.push(reply.usage_probe_pool);
    }

    assert_eq!(pools, ["", "", "sub"]);
}

#[tokio::test]
async fn a_kill_and_a_revoke_need_a_token() {
    let core = core().await;
    let kill = request("x", pb::AttemptKillRequest::default());
    let revoke = request("x", pb::HostRevokeRequest::default());
    let codes = [
        refusal(core.service.attempt_kill(kill).await).0,
        refusal(core.service.host_revoke(revoke).await).0,
    ];
    assert_eq!(codes, [Code::Unauthenticated; 2]);
}
