//! The Operator service as the `core` CLI calls it: each command checked at
//! the boundary, recorded under its key with the actor of its token, and the
//! status of what the writer holds.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use fc_core::config::{OperatorActor, OperatorToken, token_hash};
use fc_core::convert::render_prompt;
use fc_core::operator::OperatorService;
use fc_core::writer::{Writer, now};
use fc_domain::model::{
    AttemptReason, AttestedBy, BranchAttestation, Cause, Check, Conclusion, CoreConfig, Effect,
    Exit, Footprint, HostProperties, JobOutcome, JobState, Mergeable, PrState, Priority, Protocol,
    Resources, ReviewSubject, RuntimeChoice, RuntimeInfo, SampleSource, StopScope, TaskKind,
    TaskSource, Taskless, TasklessWork, Tier, Totals, UsageWindow, Work,
};
use fc_domain::payload::{
    AttemptAccepted, AttemptCreated, AttemptStarted, CoreBooted, DeathClassified, DeathReported,
    EffectFailed, EffectRetried, HostEnrolled, HostRegistered, JobCreated, JobFinished, PrObserved,
    PrReadBack, RepoEnrolled, RepoSettingsApplied, ResultReceived, StopSet, TaskCreated,
    TaskUnstuck, TokenMinted, UsageSampled,
};
use fc_domain::state::Owner;
use fc_domain::{
    Actor, AttemptRef, Bp, Event, EventBody, HostId, JobId, PoolId, RepoName, RuntimeName, Span,
    TaskId, Timestamp, knobs,
};
use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::Operator;
use fc_store::NewEvent;
use fc_testkit::TestDb;
use tonic::{Code, Request};

const USER: &str = "fco_user";

fn host() -> HostId {
    HostId("work-1".into())
}
const DRIVER: &str = "fco_driver";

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
    let db = fc_testkit::test_db().await;
    db.append(log).await;
    let mut store = db.store().await;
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
                        pool: None,
                    };
                    (*tier, vec![choice])
                })
                .collect(),
        },
    };
    let writer = Writer::start(store, state, booted).await.unwrap();
    let tokens = vec![
        OperatorToken {
            actor: OperatorActor::User,
            hash: token_hash(USER),
        },
        OperatorToken {
            actor: OperatorActor::Driver,
            hash: token_hash(DRIVER),
        },
    ];
    let service = OperatorService::new(writer.clone(), tokens, dev_mode);
    Core {
        db,
        writer,
        service,
    }
}

async fn core() -> Core {
    core_in(true).await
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
        self.submit(EventBody::HostRegistered(HostRegistered {
            host_id: host(),
            boot_id: "work-1-boot".into(),
            daemon_version: "0.1.0".into(),
            protocol: Protocol { major: 1, minor: 1 },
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
        let at = self.current(n);
        self.run(at, format!("task/T-{n}")).await;
        at
    }

    /// Drives the attempt `at`, which works on `branch`, to running.
    async fn run(&self, at: AttemptRef, branch: String) {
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
            branch,
            base_sha: "0000".into(),
        }))
        .await;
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

    /// The current attempt of task `n` pushes `sha` and finishes.
    async fn push(&self, n: u64, sha: &str) {
        let at = self.start(n).await;
        let branch = format!("task/T-{n}");
        let payload = serde_json::json!({
            "outcome": "finish",
            "branch": {"name": branch, "head_sha": sha},
            "pr": {"title": "ignored", "body_md": "done"}
        });
        let attested = BranchAttestation {
            repo: RepoName("acme/widgets".into()),
            branch,
            remote_head_sha: sha.into(),
            read_at: now(),
        };
        self.result(at, "worker", &payload, Some(attested)).await;
    }

    async fn result(
        &self,
        at: AttemptRef,
        kind: &str,
        payload: &serde_json::Value,
        branch_attestation: Option<BranchAttestation>,
    ) {
        let payload = serde_json::json!({
            "schema": format!("{kind}/1"),
            "kind": kind,
            "payload": payload,
            "brief_final": {"finished": "f", "done": [], "verified": [], "decisions": [],
                "dead_ends": [], "next_step": "none"}
        });
        self.submit(EventBody::ResultReceived(ResultReceived {
            host_id: host(),
            at,
            payload,
            exit: Exit::default(),
            totals: Totals::default(),
            branch_attestation,
            result_resumed: false,
            raw_tail_ref: None,
        }))
        .await;
    }

    /// The review `at` ends as `block` with one finding.
    async fn block(&self, at: AttemptRef) {
        let finding = serde_json::json!({
            "file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": true
        });
        let block = serde_json::json!({
            "verdict": "block", "findings": [finding], "summary": "one finding"
        });
        self.result(at, "review", &block, None).await;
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
            checks: vec![Check {
                name: "ci".into(),
                required: true,
                conclusion: ci,
                run_id: Some(1),
            }],
            auto_merge: false,
            queue_entry: None,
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
            let TasklessWork::Review { subject } = &taskless.work;
            job.state == JobState::Active && subject.pr == pr
        });
        active.unwrap().job_id
    }

    /// Three runs of the review `job_id` go over their budget.
    async fn exhaust(&self, job_id: JobId) {
        for attempt in 1..=3 {
            let at = AttemptRef { job_id, attempt };
            self.run(at, String::new()).await;
            self.die(at, Cause::BudgetExceeded).await;
        }
    }

    /// What the status says about the review of the one PR of task `n`.
    async fn review_status(&self, n: usize) -> String {
        self.status().await.tasks[n - 1].prs[0].review.clone()
    }

    async fn status(&self) -> pb::StatusReply {
        self.service
            .status(request(USER, pb::StatusRequest {}))
            .await
            .unwrap()
            .into_inner()
    }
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
            })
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
            (Priority::P1, vec![TaskId(1)]),
            (Priority::P2, vec![TaskId(1)]),
            (Priority::P3, vec![TaskId(1)]),
        ]
    );
}

#[tokio::test]
async fn a_task_on_a_goal_is_checked_against_the_open_goals() {
    let core = core().await;
    core.repo_add("repo", "acme/widgets").await.unwrap();
    let on_goal = pb::TaskAddRequest {
        lane: Some(pb::task_add_request::Lane::Goal("g-1".into())),
        ..task("k1", "t")
    };
    assert_eq!(
        refusal(core.task_add(on_goal).await),
        (Code::FailedPrecondition, "g-1 is not an open goal".into())
    );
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
            })
        )
    );
    // The next attempt was created, and its worker is told why.
    let unstuck = &core.writer.state().tasks[&TaskId(1)];
    let prompt = render_prompt(unstuck, &unstuck.brief);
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
    let fc_domain::model::TaskState::Queued {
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
        blocked_reason: String::new(),
        wait: String::new(),
        current_job: String::new(),
        attempt: 0,
        attempt_state: String::new(),
        host_id: String::new(),
        counted_deaths: 0,
        prs: Vec::new(),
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
                    wait: format!("backoff until {} ms", backoff.0),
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
            }],
            pools: vec![pb::PoolStatus {
                pool: "sub".into(),
                state: "ok".into(),
                five_h_pct: 12.5,
                seven_d_pct: 75.5,
            }],
            alerts: vec![pb::AlertStatus {
                kind: "relaunch-cap".into(),
                subject: r#"{"kind":"task","task_id":"T-1"}"#.into(),
                detail: format!("{}: 3 counted deaths", blocked.job_id),
            }],
            jobs: Vec::new(),
        }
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
    };
    assert_eq!(
        core.status().await.jobs,
        [
            job(first, "acme/widgets#7 at aaa", "P1"),
            job(second, "acme/widgets#8 at aaa", "P0"),
        ]
    );
}

/// Flow 6 §14: the review of the head, or what holds it back.
#[tokio::test]
async fn the_status_of_a_pr_says_what_its_review_does_or_waits_for() {
    const PASSED: Option<Conclusion> = Some(Conclusion::Success);
    const FAILED: Option<Conclusion> = Some(Conclusion::Failure);
    let log = [failed_review(901, 4), failed_review(902, 4)].concat();
    let core = core_with(true, &[Tier::Standard, Tier::Complex], &log).await;
    core.ready_with(Some(8)).await;
    for n in 1..=4 {
        core.task_add(task(&format!("t{n}"), "a change"))
            .await
            .unwrap();
        core.push(n, "aaa").await;
        core.submit(EventBody::PrOpened(PrReadBack {
            task_id: TaskId(n),
            repo: RepoName("acme/widgets".into()),
            number: n,
            head_sha: "aaa".into(),
        }))
        .await;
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
            String::new(),
            "none (P6)".into(),
            "none".into(),
            format!("running {first}"),
            format!(
                "none ({first} failed, the next not before {} ms)",
                failed_at.0 + 21_600_000
            ),
            "none (at least 6 counted deaths in the failed reviews of the head)".into(),
        ]
    );

    core.observe(2, "aaa", PASSED, false).await;
    let old = AttemptRef {
        job_id: core.review_of(2),
        attempt: 1,
    };
    core.run(old, String::new()).await;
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
    core.run(next, String::new()).await;
    core.block(next).await;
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
    let split = &core.writer.state().tasks[&TaskId(4)];
    let prompt = render_prompt(split, &split.brief);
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
        fc_domain::model::TaskState::Queued {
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
