//! A simulated writer for rule tests: it records a `tick.clock` before each
//! input, as the real writer does, and returns the decisions of the pass.

#![allow(dead_code, reason = "each test binary uses part of this shared module")]
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

pub mod deaths;
pub mod decisions;
pub mod drafts;
pub mod gate_model;
pub mod goals;
pub mod red;
pub mod replaced;

use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{Outcome, ReplayError, Replayed, replay};
use fc_domain::*;
use serde_json::{Value, json};

pub const T0: Timestamp = Timestamp(1_797_000_000_000);
pub const POOL: &str = "subscription:acct";
pub const REPO: &str = "acme/widgets";
pub const HEAD: &str = "1111111111111111111111111111111111111111";
pub const HEAD2: &str = "2222222222222222222222222222222222222222";
/// The end of a check that makes a head red and starts no fix round: somebody
/// stopped it (F6-J172). It is for a test that needs a red pull request which
/// waits for a person.
pub const STOPPED: Option<Conclusion> = Some(Conclusion::Cancelled);

/// A pass of the core with the default gate open, whatever `DEFAULTS_APPLY` says:
/// the tests of what a default does hold then too (F2-J93).
pub fn step_with_defaults(
    state: &mut State,
    input: &EventBody,
) -> Result<Vec<EventBody>, Unsettled> {
    step_with(state, input, true)
}

/// The same of `decide`.
pub fn decide_with_defaults(state: &State) -> Result<Vec<EventBody>, Unsettled> {
    decide_with(state, true)
}

pub struct Sim {
    pub state: State,
    pub clock: Timestamp,
    /// Every event of the run, as the store would hold it.
    pub log: Vec<Event>,
    /// Whether the default gate is open: it is, unless a test says otherwise. A
    /// replay decides with `DEFAULTS_APPLY`, so a log for one takes that.
    pub defaults_apply: bool,
}

impl Sim {
    pub fn new() -> Self {
        Self {
            state: State::default(),
            clock: T0,
            log: Vec::new(),
            defaults_apply: true,
        }
    }

    /// A booted core with one enrolled repo and one registered host, `h1`,
    /// with 16 cores. The standard tier maps to a runtime with no usage pool.
    pub fn ready() -> Self {
        Self::ready_with(config(None))
    }

    /// As `ready`, with the standard tier on the subscription pool.
    pub fn ready_on_subscription() -> Self {
        Self::ready_with(config(Some(POOL)))
    }

    pub fn ready_with(config: CoreConfig) -> Self {
        let mut sim = Self::new();
        sim.boot(config);
        sim.input(enrol_repo());
        sim.input(settings_applied());
        sim.input(enrol_host("h1"));
        sim.input(register("h1", 16, &[]));
        sim
    }

    /// `ready`, plus task T-1 dispatched as J-13 attempt 1, its token minted,
    /// accepted and started on `h1`.
    pub fn running() -> (Self, AttemptRef) {
        let mut sim = Self::ready();
        let at = sim.start_task(1);
        (sim, at)
    }

    /// Adds task `n` and drives its first attempt to `running`.
    pub fn start_task(&mut self, n: u64) -> AttemptRef {
        self.start_row(task(n, Priority::P2))
    }

    /// Adds the row and drives its first attempt to `running`.
    pub fn start_row(&mut self, row: TaskCreated) -> AttemptRef {
        let n = row.task_id.0;
        self.input(EventBody::TaskCreated(row));
        let at = self.current(n);
        self.start(at);
        at
    }

    /// Drives an assigned attempt on `h1` to `running`.
    pub fn start(&mut self, at: AttemptRef) {
        self.input(minted(at));
        self.input(accept("h1", at));
        self.input(started("h1", at));
    }

    /// `start`, in a worktree made from `base`, the head of the task's branch.
    pub fn start_from(&mut self, at: AttemptRef, base: &str) {
        self.input(minted(at));
        self.input(accept("h1", at));
        self.input(started_from("h1", at, base));
    }

    pub fn advance(&mut self, span: Span) -> &mut Self {
        self.clock = self.clock + span;
        self
    }

    /// Records a tick and then `body`. Returns the decisions of both passes.
    pub fn input(&mut self, body: EventBody) -> Vec<EventBody> {
        let mut decisions = self.pass(tick(self.state.tick_no + 1, self.clock, TickTrigger::Input));
        decisions.extend(self.pass(body));
        decisions
    }

    /// Records `core.booted` at the clock. No tick precedes it.
    pub fn boot(&mut self, config: CoreConfig) -> Vec<EventBody> {
        self.pass(EventBody::CoreBooted(CoreBooted {
            core_version: "0.1.0".into(),
            boot_id: "core-boot".into(),
            at: self.clock,
            config,
            rules_version: RULES_VERSION,
        }))
    }

    /// Asserts that a replay recomputes every input of the log and rebuilds
    /// the state.
    pub fn assert_replays(&self) {
        assert_eq!(replay(&self.log), in_full(&self.log, &self.state));
    }

    /// Nothing passes a hard STOP: no attempt of the log began under one
    /// (F4-J86).
    pub fn assert_no_launch_under_a_hard_stop(&self) {
        let mut state = State::default();
        for event in &self.log {
            if let EventBody::AttemptCreated(run) = &event.body {
                assert!(!state.stop_is_on(&StopScope::Hard), "{run:?}");
            }
            state.apply(event);
        }
    }

    /// Lets `span` pass with every online host heartbeating, so that only
    /// the rule under test reacts to the time. Returns every decision made.
    pub fn wait(&mut self, span: Span) -> Vec<EventBody> {
        let end = self.clock + span;
        let mut decisions = Vec::new();
        while self.clock < end {
            self.clock = (self.clock + Span::secs(20)).min(end);
            let online: Vec<HostId> = self
                .state
                .hosts
                .values()
                .filter(|host| host.state == HostState::Online)
                .map(|host| host.host_id.clone())
                .collect();
            for host in online {
                decisions.extend(self.input(heartbeat(&host.0)));
            }
        }
        decisions
    }

    /// The periodic tick.
    pub fn tick(&mut self) -> Vec<EventBody> {
        self.pass(tick(
            self.state.tick_no + 1,
            self.clock,
            TickTrigger::Periodic,
        ))
    }

    fn pass(&mut self, body: EventBody) -> Vec<EventBody> {
        let first_seq = self.state.last_seq + 1;
        let decisions = step_with(&mut self.state, &body, self.defaults_apply);
        let decisions = decisions.expect("the pass settles");
        assert_eq!(
            decide_with(&self.state, self.defaults_apply),
            Ok(vec![]),
            "decide reaches a fixpoint after {body:?}"
        );
        let bodies = std::iter::once(body).chain(decisions.iter().cloned());
        self.log
            .extend(bodies.zip(first_seq..).map(|(body, seq)| Event {
                seq,
                recorded_at: self.clock,
                actor: Actor::Core,
                idem_key: None,
                body,
            }));
        decisions
    }

    /// The current attempt of task `n`.
    pub fn current(&self, n: u64) -> AttemptRef {
        let task = &self.state.tasks[&TaskId(n)];
        let (job, attempt) = self
            .state
            .current_attempt(task)
            .expect("the task has an attempt");
        AttemptRef {
            job_id: job.job_id,
            attempt: attempt.no,
        }
    }

    pub fn task_state(&self, n: u64) -> TaskState {
        self.state.tasks[&TaskId(n)].state.clone()
    }

    pub fn attempt_state(&self, at: AttemptRef) -> state::AttemptState {
        self.state
            .attempt(at)
            .expect("the attempt exists")
            .state
            .clone()
    }
}

// ---------- inputs ----------

pub fn tick(tick_no: u64, now: Timestamp, trigger: TickTrigger) -> EventBody {
    EventBody::TickClock(TickClock {
        tick_no,
        now,
        trigger,
    })
}

pub fn config(pool: Option<&str>) -> CoreConfig {
    let choice = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "sonnet".into(),
        pool: pool.map(PoolId::from),
    };
    CoreConfig {
        tiers: [(Tier::Standard, vec![choice])].into(),
    }
}

pub fn enrol_repo() -> EventBody {
    EventBody::RepoEnrolled(RepoEnrolled {
        repo: REPO.into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    })
}

pub fn settings_applied() -> EventBody {
    EventBody::RepoSettingsApplied(RepoSettingsApplied {
        repo: REPO.into(),
        ruleset: "factory".into(),
        required_checks: vec!["ci".into()],
        auto_delete_branches: true,
        merge_queue: true,
    })
}

pub fn enrol_host(id: &str) -> EventBody {
    EventBody::HostEnrolled(HostEnrolled {
        host_id: id.into(),
        name: id.into(),
        tags: ["linux".to_owned()].into(),
        token_hash: format!("sha256:{id}"),
        usage_probe_pool: None,
        load_ceiling_pct: None,
        max_jobs: None,
    })
}

pub fn registration(id: &str, cores: u32, running: &[AttemptRef]) -> HostRegistered {
    HostRegistered {
        host_id: id.into(),
        boot_id: format!("{id}-boot"),
        daemon_version: "0.1.0".into(),
        protocol: Protocol { major: 1, minor: 4 },
        tags: ["linux".to_owned()].into(),
        resources: Resources {
            cores,
            ram_mb: 65_536,
            disk_gb_free: 500,
            disk_gb_total: 1_000,
        },
        properties: HostProperties::default(),
        runtimes: vec![runtime(true, 4)],
        running: running
            .iter()
            .map(|at| RunningAttempt {
                at: *at,
                pgid: 4242,
                started_at: T0,
            })
            .collect(),
        finished: vec![],
        spool: vec![],
        last_cmd_seq_applied: 0,
    }
}

pub fn register(id: &str, cores: u32, running: &[AttemptRef]) -> EventBody {
    EventBody::HostRegistered(registration(id, cores, running))
}

/// A `Register` of `h1` under `boot_id` that reports nothing running and
/// `at` ended, with its terminal message at seq 9 of the spool of `h1-boot`.
pub fn register_finished(boot_id: &str, at: AttemptRef) -> EventBody {
    let mut registration = registration("h1", 16, &[]);
    registration.boot_id = boot_id.into();
    registration.finished = vec![FinishedAttempt {
        at,
        boot_id: "h1-boot".into(),
        seq: 9,
    }];
    EventBody::HostRegistered(registration)
}

/// The spool of `h1-boot` is committed through `seq`.
pub fn spool_acked(seq: u64) -> EventBody {
    EventBody::HostSpoolAcked(HostSpoolAcked {
        host_id: "h1".into(),
        boot_id: "h1-boot".into(),
        seq,
    })
}

pub fn runtime(available: bool, slots: u32) -> RuntimeInfo {
    RuntimeInfo {
        runtime: "claude-cli".into(),
        version: "2.1.353".into(),
        available,
        slots,
        probe_detail: String::new(),
    }
}

pub fn heartbeat(id: &str) -> EventBody {
    EventBody::HostHeartbeat(HostHeartbeat {
        host_id: id.into(),
        load: HostLoad::default(),
        runtimes: vec![runtime(true, 4)],
    })
}

/// Time goes on for `span`, and only `host` sends heartbeats.
pub fn only_beats(sim: &mut Sim, host: &str, span: Span) {
    let end = sim.clock + span;
    while sim.clock < end {
        sim.advance(Span::secs(30));
        sim.input(heartbeat(host));
    }
}

pub fn task(n: u64, priority: Priority) -> TaskCreated {
    TaskCreated {
        task_id: TaskId(n),
        repo: REPO.into(),
        title: format!("task {n}"),
        text: "do the thing".into(),
        kind: TaskKind::Worker,
        goal: None,
        priority,
        footprint: Footprint {
            files: vec!["src/**".into()],
            area: "core".into(),
        },
        required_tags: ["linux".to_owned()].into(),
        deps: vec![],
        needs: vec![],
        source: TaskSource::Cli,
        fix_of: None,
        rulings: Vec::new(),
        covers: vec![],
        fault_of: None,
    }
}

/// `task`, for a test with more than two running rows: no area has a cap
/// that could hold it.
pub fn without_area(n: u64) -> TaskCreated {
    let mut row = task(n, Priority::P2);
    row.footprint.area.clear();
    row
}

pub fn add_task(n: u64, priority: Priority) -> EventBody {
    EventBody::TaskCreated(task(n, priority))
}

#[expect(
    clippy::similar_names,
    reason = "the two usage windows are named by their spans"
)]
pub fn sample(pct_5h: u32, pct_7d: u32, sampled_at: Timestamp) -> EventBody {
    EventBody::UsageSampled(UsageSampled {
        host_id: "h1".into(),
        pool: POOL.into(),
        source: SampleSource::Probe,
        five_h: UsageWindow {
            used: Bp::pct(pct_5h),
            resets_at: Some(T0 + Span::hours(5)),
        },
        seven_d: UsageWindow {
            used: Bp::pct(pct_7d),
            resets_at: Some(T0 + Span::hours(100)),
        },
        sampled_at,
    })
}

pub fn minted(at: AttemptRef) -> EventBody {
    EventBody::TokenMinted(TokenMinted {
        at,
        repo: REPO.into(),
        permissions: vec!["contents:write".into()],
        expires_at: None,
        fingerprint: format!("fp-{at}"),
    })
}

pub fn accept(host: &str, at: AttemptRef) -> EventBody {
    EventBody::AttemptAccepted(AttemptAccepted {
        host_id: host.into(),
        at,
        boot_id: format!("{host}-boot"),
    })
}

pub fn started(host: &str, at: AttemptRef) -> EventBody {
    EventBody::AttemptStarted(AttemptStarted {
        host_id: host.into(),
        at,
        pgid: 4242,
        pid: 4243,
        worktree_path: format!("/work/{}/a{}", at.job_id, at.attempt),
        branch: "task/T-1".into(),
        base_sha: "0000000000000000000000000000000000000000".into(),
    })
}

/// `started`, in a worktree made from `base`.
pub fn started_from(host: &str, at: AttemptRef, base: &str) -> EventBody {
    let mut event = started(host, at);
    if let EventBody::AttemptStarted(e) = &mut event {
        e.base_sha = base.into();
    }
    event
}

pub fn turn(at: AttemptRef, turn_no: u32) -> EventBody {
    EventBody::RuntimeTurn(RuntimeTurn {
        host_id: "h1".into(),
        at,
        job_seq: u64::from(turn_no),
        turn_no,
        input_tokens: 100,
        output_tokens: 20,
        cache_read_tokens: 1_000,
        cache_write_tokens: 50,
        context_tokens: 1_150,
    })
}

pub fn tool_use(at: AttemptRef, id: &str) -> EventBody {
    EventBody::RuntimeToolUse(RuntimeToolUse {
        host_id: "h1".into(),
        at,
        tool: "Bash".into(),
        tool_use_id: id.into(),
    })
}

pub fn tool_result(at: AttemptRef, id: &str) -> EventBody {
    EventBody::RuntimeToolResult(RuntimeToolResult {
        host_id: "h1".into(),
        at,
        tool_use_id: id.into(),
    })
}

pub fn limit_error(at: AttemptRef, reset_at: Timestamp) -> EventBody {
    limit_error_resetting(at, Some(reset_at))
}

pub fn limit_error_resetting(at: AttemptRef, reset_at: Option<Timestamp>) -> EventBody {
    EventBody::RuntimeLimitError(RuntimeLimitError {
        host_id: "h1".into(),
        at,
        window: "seven_day".into(),
        reset_at,
    })
}

pub fn brief_final() -> Value {
    json!({
        "finished": "implemented the thing",
        "done": ["step one"],
        "verified": [{"claim": "tests pass", "command": "cargo test"}],
        "decisions": [],
        "dead_ends": [],
        "next_step": "none"
    })
}

/// One that waits for the question `q1` asks it.
pub fn worker_payload(payload: &Value) -> Value {
    let of_the_rest = &payload["follow_ups"][0]["needs"][0];
    if payload["needs_decision"] == "q1" || of_the_rest == "q1" {
        return asking(payload, &[asked("q1")]);
    }
    json!({
        "schema": "worker/1",
        "kind": "worker",
        "payload": payload,
        "brief_final": brief_final()
    })
}

/// A worker's result with `questions` beside its payload.
pub fn asking(payload: &Value, questions: &[Value]) -> Value {
    json!({
        "schema": "worker/1",
        "kind": "worker",
        "payload": payload,
        "questions": questions,
        "brief_final": brief_final()
    })
}

/// A question as a worker asks it.
pub fn asked(key: &str) -> Value {
    json!({
        "key": key, "question": "which store?", "context": "both are in use",
        "options_seen": ["files"],
    })
}

pub fn attestation(branch: &str, sha: &str) -> BranchAttestation {
    BranchAttestation {
        repo: REPO.into(),
        branch: branch.into(),
        remote_head_sha: sha.into(),
        read_at: T0,
    }
}

/// `None`: the daemon read that the branch is not on the remote.
pub fn result(at: AttemptRef, payload: Value, attested: Option<BranchAttestation>) -> EventBody {
    EventBody::ResultReceived(ResultReceived {
        host_id: "h1".into(),
        at,
        payload,
        exit: Exit {
            code: Some(0),
            signal: None,
            runtime_subtype: "success".into(),
        },
        totals: Totals::default(),
        branch_absent: attested.is_none(),
        branch_attestation: attested,
        result_resumed: false,
        raw_tail_ref: None,
    })
}

/// A result with nothing on the branch: an older daemon, or a failed read.
pub fn unread(at: AttemptRef, payload: Value) -> EventBody {
    let mut body = result(at, payload, None);
    if let EventBody::ResultReceived(e) = &mut body {
        e.branch_absent = false;
    }
    body
}

/// What GitHub says of the branch of T-1: no branch, or its head and whether
/// that has commits that the integration branch lacks.
pub fn branch_read(at: AttemptRef, head: Option<(&str, bool)>) -> EventBody {
    EventBody::BranchRead(BranchRead {
        lacks_merged: false,
        at,
        repo: REPO.into(),
        branch: "task/T-1".into(),
        head: head.map(|(sha, unmerged)| BranchHead {
            sha: sha.into(),
            unmerged,
        }),
    })
}

/// A `finish` result naming the task's branch at `sha`, attested at `sha`.
pub fn finish_with_branch(at: AttemptRef, sha: &str) -> EventBody {
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1", "head_sha": sha},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    result(at, payload, Some(attestation("task/T-1", sha)))
}

pub fn death(at: AttemptRef, cause: Cause) -> EventBody {
    EventBody::DeathReported(DeathReported {
        host_id: "h1".into(),
        at,
        cause,
        exit: Exit {
            code: Some(1),
            signal: None,
            runtime_subtype: String::new(),
        },
        limit_reset_at: None,
        schema_errors: vec![],
        wip_push: None,
        raw_tail_ref: None,
    })
}

pub fn pr_opened(number: u64, sha: &str) -> EventBody {
    EventBody::PrOpened(PrReadBack {
        task_id: TaskId(1),
        repo: REPO.into(),
        number,
        head_sha: sha.into(),
    })
}

pub fn pr(number: u64) -> PrRef {
    PrRef {
        repo: REPO.into(),
        number,
    }
}

pub fn check(conclusion: Option<Conclusion>) -> Check {
    Check {
        name: "ci".into(),
        required: true,
        conclusion,
        run_id: Some(900),
    }
}

/// An open, mergeable PR 7 at `sha` with the required check `ci` at `ci`.
pub fn observation(sha: &str, ci: Option<Conclusion>) -> PrObserved {
    PrObserved {
        repo: REPO.into(),
        pr: 7,
        head_sha: sha.into(),
        base: "main".into(),
        state: PrState::Open,
        draft: false,
        mergeable: Mergeable::Mergeable,
        merge_state: MergeState::Unknown,
        checks: vec![check(ci)],
        auto_merge: false,
        queue_entry: None,
        last_removal: LastRemoval::Never,
        merge_commit_sha: None,
        changed_files: Some(vec![]),
        observed_at: T0,
    }
}

pub fn observed(observation: PrObserved) -> EventBody {
    EventBody::GhPrObserved(observation)
}

pub fn green(sha: &str) -> EventBody {
    observed(observation(sha, Some(Conclusion::Success)))
}

// ---------- reviews ----------

pub fn head(pr: u64, sha: &str) -> ReviewSubject {
    ReviewSubject {
        repo: REPO.into(),
        pr,
        head_sha: sha.into(),
    }
}

/// A review runs in the tier `complex` (F6-J15).
pub fn config_with_complex(pool: Option<&str>) -> CoreConfig {
    let mut config = config(pool);
    let standard = config.tiers.get(&Tier::Standard).cloned();
    config.tiers.extend(standard.map(|t| (Tier::Complex, t)));
    config
}

/// The `job.created` of a review as the event `job`.
pub fn review_created(job: u64, subject: ReviewSubject) -> EventBody {
    review_created_as(job, subject, None)
}

fn review_created_as(job: u64, subject: ReviewSubject, priority: Option<Priority>) -> EventBody {
    EventBody::JobCreated(JobCreated {
        job_id: JobId(job),
        work: Work::Taskless(Taskless {
            work: TasklessWork::Review { subject },
            priority,
        }),
        tier: Tier::Complex,
        limits: Limits {
            turn_budget: 75,
            turn_ceiling: 150,
            token_budget: 400_000,
            token_ceiling: 600_000,
            result_resume_max_tokens: 100_000,
        },
        schema: "review/1".into(),
    })
}

/// A review of `subject` that the core did not decide: the subject needs
/// none, or its repo asks for none. It is what the rest of the core has to
/// deal with, whoever made the job. Such a log does not replay. Returns the
/// job's id and what the core decides on it.
pub fn place_review(sim: &mut Sim, subject: ReviewSubject) -> (u64, Vec<EventBody>) {
    place_review_as(sim, subject, None)
}

pub fn place_review_as(
    sim: &mut Sim,
    subject: ReviewSubject,
    priority: Option<Priority>,
) -> (u64, Vec<EventBody>) {
    let clock = sim.clock;
    for _ in 0..2 {
        let next = tick(sim.state.tick_no + 1, clock, TickTrigger::Input);
        sim.pass(next);
    }
    let job = sim.state.last_seq + 1;
    let decisions = sim.pass(review_created_as(job, subject, priority));
    (job, decisions)
}

/// As [`place_review`], with the first attempt driven to `running`.
pub fn start_placed_review(sim: &mut Sim, subject: ReviewSubject) -> AttemptRef {
    let (job, _) = place_review(sim, subject);
    sim.start(at(job, 1));
    at(job, 1)
}

/// The core creates the review of `subject` by itself, at the latest when
/// GitHub shows the head with `ci` passing, and its first attempt runs. The
/// repo has to require `review`, and the row of the PR to have pushed the head.
pub fn start_review(sim: &mut Sim, subject: ReviewSubject) -> AttemptRef {
    if active_review(sim, subject.pr).is_none() {
        let mut seen = observation(&subject.head_sha, Some(Conclusion::Success));
        seen.pr = subject.pr;
        sim.input(observed(seen));
    }
    let active = active_review(sim, subject.pr).expect("the core created a review");
    let job = active.0;
    assert_eq!(active, (job, subject));
    sim.start(at(job, 1));
    at(job, 1)
}

/// T-1's pull request 7 is open at `HEAD` on a repo that requires `ci` and
/// `review`, and the review that the core made of it runs.
pub fn reviewed_by_the_core(sim: &mut Sim) -> AttemptRef {
    sim.input(requiring(&["ci", "review"]));
    open_pr(sim, 1, 7, HEAD);
    start_review(sim, head(7, HEAD))
}

/// The active review of a PR of `REPO`, with what it reviews.
pub fn active_review(sim: &Sim, pr: u64) -> Option<(u64, ReviewSubject)> {
    let active = |job: &&state::Job| job.state == JobState::Active;
    sim.state.jobs.values().filter(active).find_map(|job| {
        let state::Owner::Own { job: taskless, .. } = &job.owner else {
            return None;
        };
        let subject = taskless.work.review()?;
        (subject.repo.0 == REPO && subject.pr == pr).then(|| (job.job_id.0, subject.clone()))
    })
}

/// The jobs of a log that review something, with what they review.
pub fn reviews_created(decisions: &[EventBody]) -> Vec<(u64, ReviewSubject)> {
    decisions
        .iter()
        .filter_map(|body| {
            let EventBody::JobCreated(created) = body else {
                return None;
            };
            let Work::Taskless(taskless) = &created.work else {
                return None;
            };
            let subject = taskless.work.review()?;
            Some((created.job_id.0, subject.clone()))
        })
        .collect()
}

/// The envelope of a `review` result.
pub fn review_result(payload: &Value) -> Value {
    json!({
        "schema": "review/1",
        "kind": "review",
        "payload": payload,
        "brief_final": brief_final()
    })
}

/// A poll read that the rules in force require `checks`. The repo was
/// enrolled with `ci` alone.
pub fn requiring(checks: &[&str]) -> EventBody {
    EventBody::GhRulesObserved(RulesObserved {
        repo: REPO.into(),
        required_checks: checks.iter().map(ToString::to_string).collect(),
    })
}

/// T-`task` finished at `sha`, and its pull request `number` is open.
pub fn open_pr(sim: &mut Sim, task: u64, number: u64, sha: &str) {
    let at = sim.start_task(task);
    let branch = format!("task/T-{task}");
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": sha},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    sim.input(result(at, payload, Some(attestation(&branch, sha))));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(task),
        repo: REPO.into(),
        number,
        head_sha: sha.into(),
    }));
}

/// Runs the core's own review of `subject` to `verdict`, with these findings
/// by whether they block. The last verdict's findings are answered as fixed.
/// Returns the decisions of its result.
pub fn judge(
    sim: &mut Sim,
    subject: ReviewSubject,
    verdict: &str,
    blocking: &[bool],
) -> Vec<EventBody> {
    let answers = all_fixed(sim, &subject);
    let at = start_review(sim, subject);
    sim.input(verdict_after(at, verdict, blocking, &answers))
}

/// As [`judge`], for a subject that the core gives no review.
pub fn judge_placed(
    sim: &mut Sim,
    subject: ReviewSubject,
    verdict: &str,
    blocking: &[bool],
) -> Vec<EventBody> {
    let answers = all_fixed(sim, &subject);
    let at = start_placed_review(sim, subject);
    sim.input(verdict_after(at, verdict, blocking, &answers))
}

/// `previous` of a review of `subject` that finds every old finding fixed.
fn all_fixed(sim: &Sim, subject: &ReviewSubject) -> Vec<Value> {
    let last = sim.state.last_verdict(subject);
    last.into_iter()
        .flat_map(JudgmentRecorded::findings)
        .map(|(id, _)| json!({"finding": id.to_string(), "fixed": true, "why": "changed"}))
        .collect()
}

/// The result of the review `at`, the first one of its pull request.
pub fn verdict_of(at: AttemptRef, verdict: &str, blocking: &[bool]) -> EventBody {
    verdict_after(at, verdict, blocking, &[])
}

fn verdict_after(
    at: AttemptRef,
    verdict: &str,
    blocking: &[bool],
    previous: &[Value],
) -> EventBody {
    let findings: Vec<_> = blocking
        .iter()
        .map(|blocking| {
            json!({"file": "a", "what": "reviewer's word", "why": "c", "way_out": "d",
                "blocking": blocking})
        })
        .collect();
    let payload = json!({"verdict": verdict, "findings": findings, "previous": previous,
        "summary": "reviewer's word"});
    result(at, review_result(&payload), None)
}

/// T-1's pull request 7 is open at `HEAD`, on a repo with these checks.
pub fn landing_on(checks: &[&str]) -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    if checks != ["ci"] {
        sim.input(requiring(checks));
    }
    open_pr(&mut sim, 1, 7, HEAD);
    sim
}

pub fn pass(sim: &mut Sim, subject: ReviewSubject) -> Vec<EventBody> {
    judge(sim, subject, "pass", &[])
}

pub fn block(sim: &mut Sim, subject: ReviewSubject) -> Vec<EventBody> {
    judge(sim, subject, "block", &[true, false])
}

/// As [`pass`], for a subject that the core gives no review.
pub fn pass_placed(sim: &mut Sim, subject: ReviewSubject) -> Vec<EventBody> {
    judge_placed(sim, subject, "pass", &[])
}

/// As [`block`], for a subject that the core gives no review.
pub fn block_placed(sim: &mut Sim, subject: ReviewSubject) -> Vec<EventBody> {
    judge_placed(sim, subject, "block", &[true, false])
}

/// The current head of PR `number`, with every required check green.
pub fn seen(number: u64, sha: &str) -> PrObserved {
    let mut seen = observation(sha, Some(Conclusion::Success));
    seen.pr = number;
    seen.checks.push(Check {
        name: "review".into(),
        ..check(Some(Conclusion::Success))
    });
    seen
}

/// The core took the entry out of the merge queue.
pub fn took_out(disarm: LanderDisarm) -> EventBody {
    let entry = EntryAtDisarm::TakenOut;
    EventBody::LanderDisarmed(LanderDisarmed { disarm, entry })
}

/// The merge queue held no entry when the core was to take it out.
pub fn found_none(disarm: LanderDisarm) -> EventBody {
    let entry = EntryAtDisarm::NotThere;
    EventBody::LanderDisarmed(LanderDisarmed { disarm, entry })
}

pub fn armed(sha: &str) -> EventBody {
    EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

/// A fix row's attempt `at` pushed `sha` to pull request `number`.
pub fn head_attested(number: u64, sha: &str, at: AttemptRef) -> EventBody {
    EventBody::PrHeadAttested(PrHeadAttested {
        pr: pr(number),
        head_sha: sha.into(),
        at,
    })
}

/// A row that repairs pull request 7 of T-1 at `HEAD`, without the round of the
/// core that makes one.
pub fn fix_row(n: u64) -> TaskCreated {
    TaskCreated {
        kind: TaskKind::Fixer,
        fix_of: Some(FixOf {
            task_id: TaskId(1),
            repo: REPO.into(),
            pr: 7,
            head_sha: HEAD.into(),
            reason: FixReason::Conflict,
            checks: Vec::new(),
            plan: None,
        }),
        ..task(n, Priority::P0)
    }
}

/// Adds the row, and GitHub then shows that its pull request is in conflict.
/// Before that the row waits, and the other way round the core makes a row of
/// its own.
pub fn add_repair(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    let pr = row.fix_of.as_ref().expect("a fix row").pr_ref();
    let mut decisions = sim.input(EventBody::TaskCreated(row));
    let last = sim.state.landing(&pr).and_then(|r| r.observation.clone());
    let seen = PrObserved {
        pr: pr.number,
        mergeable: Mergeable::Conflicting,
        observed_at: sim.clock,
        ..last.unwrap_or_else(|| observation(HEAD, Some(Conclusion::Success)))
    };
    decisions.extend(sim.input(observed(seen)));
    decisions
}

/// [`add_repair`], and the first run of the row starts.
pub fn start_repair(sim: &mut Sim, row: TaskCreated) -> AttemptRef {
    let n = row.task_id.0;
    add_repair(sim, row);
    let at = sim.current(n);
    sim.start(at);
    at
}

pub fn fixer_payload(payload: &Value) -> Value {
    json!({"schema": "fixer/1", "kind": "fixer", "payload": payload,
        "brief_final": brief_final()})
}

/// A `finish` result of a fixer that names `branch` at `sha`, attested there.
pub fn fixer_pushed(at: AttemptRef, branch: &str, sha: &str) -> EventBody {
    let payload = json!({"outcome": "finish", "branch": {"name": branch, "head_sha": sha}});
    result(at, fixer_payload(&payload), Some(attestation(branch, sha)))
}

/// Why [`STOPPED`] checks start no round.
pub const NO_FAULT: &str = "the checks that did not pass were stopped or never ran, and no change \
     of the code helps against that. Start them again on GitHub";
/// Why the core leaves a head alone that a person took out of the merge queue.
pub const TAKEN_OUT: &str = "a person took the head out of the merge queue, so the core does not \
     put it back. Add it to the queue on GitHub to land it";
/// Why it waits after an entry that ended without a word of GitHub.
pub const NOT_NAMED: &str = "the merge queue took the head out, and GitHub has not said why. A \
     person can have done it, so the core goes on only once GitHub says why. Add the head to the \
     queue on GitHub to land it now";

/// The detail of the alert on a pull request of T-1 that waits for a person,
/// `tried` rounds after the core began to repair it.
pub fn left(sha: &str, tried: usize, why: &str) -> String {
    format!(
        "{sha} after {tried} of 3 fix rounds: {why}. `core task unstick T-1 --surgery <S-n> --reason <text>` \
         starts a run of T-1"
    )
}

/// The detail of `pr-refused` for a head of T-1 that no run attested.
pub fn unattested(sha: &str, fact: &str) -> String {
    format!(
        "P1 refuses {sha}: {fact}. `core task unstick T-1 --surgery <S-n> --reason <text>` starts a run of T-1, \
         which goes on from that head"
    )
}

/// What the core says of `command`. An `unstick` of these tests names no surgery, as
/// one of a log from before surgeries: only its row decides here.
pub fn admitted(state: &State, command: &EventBody) -> Result<(), state::Refused> {
    if let EventBody::TaskUnstuck(asked) = command
        && asked.surgery_id.is_none()
    {
        return state.can_unstick(asked.task_id);
    }
    state.admit(command)
}

/// The command that alerts give to a person who wants the work after all.
pub const ADD_A_TASK: &str = "`core task add --repo <repo> --title <title> --maintenance \
                              --priority <priority> --footprint-area <area> --text-file <file>`";

pub fn unstick(task: u64, reason: &str) -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(task),
        reason: reason.into(),
        surgery_id: None,
    })
}

/// The fix row of pull request 7 that runs.
pub fn fix_round(sim: &Sim) -> Option<AttemptRef> {
    let mut rows = sim.state.tasks.values();
    let row = rows.find(|row| row.fix_of.is_some() && sim.state.has_live_attempt(row))?;
    Some(sim.current(row.task_id.0))
}

/// Each run of the fix round of pull request 7 dies with a death that counts,
/// until the row is blocked. Its investigator fails too, so it waits for a person.
pub fn block_round(sim: &mut Sim) {
    while let Some(at) = fix_round(sim) {
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    deaths::fail_investigator(sim);
}

/// The run that repairs pull request 7 of T-1 pushes `sha`: that of the fix
/// round which the core started, or else of an `unstick`.
pub fn repair(sim: &mut Sim, sha: &str) {
    let round = fix_round(sim);
    if round.is_none() {
        sim.input(unstick(1, "red PR"));
    }
    let at = round.unwrap_or_else(|| sim.current(1));
    sim.start(at);
    // The end is later than the last answer of GitHub, as it always is.
    sim.input(turn(at, 1));
    sim.advance(Span::secs(1));
    sim.input(if round.is_some() {
        fixer_pushed(at, "task/T-1", sha)
    } else {
        finish_with_branch(at, sha)
    });
}

pub fn posted(status: ReviewStatus) -> EventBody {
    EventBody::ReviewStatusPosted(status)
}

pub fn names(decisions: &[EventBody]) -> Vec<&str> {
    decisions.iter().map(EventBody::type_name).collect()
}

// ---------- expected decisions ----------

pub fn at(job: u64, attempt: u32) -> AttemptRef {
    AttemptRef {
        job_id: JobId(job),
        attempt,
    }
}

pub fn worker_class() -> TaskClass {
    TaskClass {
        kind: JobKind::Worker,
        area: "core".into(),
        tags: ["linux".to_owned()].into(),
    }
}

pub const WORKER_SIZE: Size = Size {
    cores_milli: 4_000,
    ram_mb: 8_192,
    disk_mb: 20_480,
};

pub fn job_created(job: u64, task: u64) -> EventBody {
    EventBody::JobCreated(JobCreated {
        job_id: JobId(job),
        work: Work::Task {
            kind: TaskKind::Worker,
            task_id: TaskId(task),
        },
        tier: Tier::Standard,
        limits: Limits {
            turn_budget: 75,
            turn_ceiling: 150,
            token_budget: 250_000,
            token_ceiling: 375_000,
            result_resume_max_tokens: 100_000,
        },
        schema: "worker/1".into(),
    })
}

pub fn attempt_created(at: AttemptRef, host: &str, reason: AttemptReason) -> EventBody {
    EventBody::AttemptCreated(AttemptCreated {
        at,
        host_id: host.into(),
        runtime: "claude-cli".into(),
        model: "sonnet".into(),
        reason,
        paced: true,
    })
}

pub fn charged(at: AttemptRef, task: u64, host: &str) -> EventBody {
    EventBody::ReservationCharged(ReservationCharged {
        at,
        task_id: Some(TaskId(task)),
        host_id: host.into(),
        class: worker_class(),
        size: WORKER_SIZE,
    })
}

pub fn changed(task: u64, from: TaskState, to: TaskState, cause: TransitionCause) -> EventBody {
    EventBody::TaskStateChanged(TaskStateChanged {
        task_id: TaskId(task),
        from,
        to,
        cause,
    })
}

pub fn assign_pending(at: AttemptRef, host: &str) -> EventBody {
    EventBody::JobAssignPending(JobAssignPending {
        at,
        host_id: host.into(),
    })
}

pub fn mint_ordered(at: AttemptRef) -> EventBody {
    EventBody::TokenMintOrdered(TokenMintOrdered {
        at,
        repo: REPO.into(),
        permissions: vec!["contents:write".into()],
    })
}

pub fn revoke_ordered(at: AttemptRef) -> EventBody {
    EventBody::TokenRevokeOrdered(TokenRevokeOrdered {
        at,
        fingerprint: format!("fp-{at}"),
    })
}

pub fn released(at: AttemptRef, cause: ReleaseCause) -> EventBody {
    EventBody::ReservationReleased(ReservationReleased {
        at,
        cause,
        peaks: Size::default(),
    })
}

pub fn classified(at: AttemptRef, cause: Cause, by: AttestedBy, counted: bool) -> EventBody {
    EventBody::DeathClassified(DeathClassified {
        at,
        cause,
        attested_by: by,
        counted,
        next_attempt_at: None,
    })
}

pub fn job_finished(job: u64, outcome: JobOutcome) -> EventBody {
    EventBody::JobFinished(JobFinished {
        job_id: JobId(job),
        outcome,
    })
}

pub fn alert(kind: AlertKind, subject: Subject, detail: &str) -> EventBody {
    EventBody::AlertRaised(Alert {
        kind,
        subject,
        detail: detail.into(),
    })
}

/// `queue.held` for the row of task `n`.
pub fn row_held(n: u64, binding: Binding) -> EventBody {
    EventBody::QueueHeld(QueueHeld {
        subject: Waiter::Task { task_id: TaskId(n) },
        binding,
    })
}

/// `queue.held` for the job `n`, which has no task.
pub fn job_held(n: u64, binding: Binding) -> EventBody {
    EventBody::QueueHeld(QueueHeld {
        subject: Waiter::Job { job_id: JobId(n) },
        binding,
    })
}

/// `fill.stopped` for `binding`, which holds the one candidate there is.
pub fn fill_stopped(idle_reason: IdleReason, binding: Binding, live_attempts: u32) -> EventBody {
    EventBody::FillStopped(FillStopped {
        idle_reason,
        held: [(binding.kind(), 1)].into(),
        binding: Some(binding),
        waiting: [].into(),
        live_attempts,
    })
}

/// `fill.stopped` for want of a candidate, with nothing that waits.
pub fn shortage(live_attempts: u32) -> EventBody {
    EventBody::FillStopped(FillStopped {
        idle_reason: IdleReason::Shortage,
        binding: None,
        held: [].into(),
        waiting: [].into(),
        live_attempts,
    })
}

/// No online host with the `tags` has a free slot for the test runtime.
pub fn no_slot(tags: &[&str]) -> Binding {
    Binding::Runtime {
        runtime: Some("claude-cli".into()),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
    }
}

pub fn backoff(until: Timestamp) -> Binding {
    Binding::Backoff { until }
}

/// The worker class's default size does not fit on any host.
pub fn no_room() -> Binding {
    Binding::Reservation {
        size: WORKER_SIZE,
        tags: ["linux".to_owned()].into(),
    }
}

pub fn usage(hold: UsageHold) -> Binding {
    Binding::Usage {
        pool: POOL.into(),
        hold,
    }
}

pub fn queued(not_before: Option<Timestamp>) -> TaskState {
    TaskState::Queued { not_before }
}

/// The dispatch transaction of a relaunch: a new attempt of the same job.
pub fn redispatch(
    at: AttemptRef,
    task: u64,
    from: TaskState,
    reason: AttemptReason,
) -> Vec<EventBody> {
    vec![
        attempt_created(at, "h1", reason),
        charged(at, task, "h1"),
        changed(task, from, TaskState::Running, TransitionCause::Dispatch),
        assign_pending(at, "h1"),
        mint_ordered(at),
    ]
}

/// The replay of a log that the current rules decided from its first event.
pub fn in_full(log: &[Event], state: &State) -> Replayed {
    let inputs = log.iter().filter(|e| e.body.kind() == Kind::Input).count();
    Replayed {
        outcome: Outcome::Passed,
        state: state.clone(),
        recomputed: inputs as u64,
        folded: vec![],
    }
}

/// Why the replay of the log fails, if it does.
pub fn replay_error(log: &[Event]) -> Option<ReplayError> {
    if let Outcome::Failed(error) = replay(log).outcome {
        Some(error)
    } else {
        None
    }
}

// ---------- random runs ----------

/// Numbers from a seed, the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, n: u64) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}
