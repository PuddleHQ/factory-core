//! The core's GitHub side on a scripted GitHub: the effect runner records
//! each intent's read-back and retries a failure with a doubling wait, and
//! the poller records what changed at its cadence. Time is tokio's paused
//! clock once the writer runs, so every wait is measured exactly.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use fc_core::config::{OperatorActor, OperatorToken, token_hash};
use fc_core::effects;
use fc_core::operator::OperatorService;
use fc_core::poller::{self, Cadence};
use fc_core::writer::{Writer, now};
use fc_domain::model::{
    Alert, AlertKind, BranchAttestation, BranchHead, Cause, Check, Conclusion, CoreConfig,
    DisarmReason, Effect, Exit, FailedCheck, FixReason, Footprint, GithubText, HostProperties,
    JobState, LandingState, LastRemoval, MergeState, Mergeable, PrState, PrecheckRule, Priority,
    Protocol, QueueEntry, RejectReason, Resources, ReviewSubject, RevokeOutcome, RuntimeChoice,
    RuntimeInfo, StatusState, StopScope, Subject, TaskKind, TaskSource, TaskState, TasklessWork,
    Tier, Totals, Work,
};
use fc_domain::payload::{
    AttemptAccepted, AttemptRejected, AttemptStarted, BranchRead, BranchRunObserved, CoreBooted,
    DeathReported, EffectFailed, EffectRetried, EntryAtDisarm, GhPoll, GhRateLimited, HostEnrolled,
    HostRegistered, InputRefused, LanderArm, LanderDisarm, LanderDisarmed, PrObserved, PrReadBack,
    PrUnreadable, RepoEnrolled, RepoSettingsApplied, ResultReceived, RulesObserved, StopCleared,
    StopSet, TaskCreated, TaskDropRequested, TaskUnstuck, TokenMinted, TokenRevoked,
};
use fc_domain::state::{Close, FailingEffect, Owner, Revoke};
use fc_domain::{
    Actor, AttemptRef, Event, EventBody, HostId, Kind, NoReview, PrRef, RepoName, RuntimeName,
    Span, TaskId, Timestamp,
};
use fc_github::{
    AppliedSettings, ArmState, ClosedPr, FakeQueue, FakeStatus, FileFake, GitHub, GitHubError,
    KeptOut, MintedToken, NewPr, PrHandle, RepoSnapshot, Secret, SeenStatus,
};
use fc_proto::operator::v1::operator_server::Operator as _;
use fc_proto::operator::v1::{StatusReply, StatusRequest};
use fc_store::NewEvent;
use fc_testkit::TestDb;
use std::collections::VecDeque;
use std::slice;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

const MAIN_HEAD: &str = "1111111111111111111111111111111111111111";

fn repo() -> RepoName {
    RepoName("acme/widgets".into())
}

/// What GitHub does by itself between two calls of the core.
type Between = Box<dyn FnOnce(&Scripted) + Send>;

/// The file GitHub, with failures scripted per call and the time of every call.
struct Scripted {
    fake: FileFake,
    _dir: tempfile::TempDir,
    failures: Mutex<VecDeque<(&'static str, GitHubError)>>,
    /// What happens right before the next call of each name.
    between: Mutex<Vec<(&'static str, Between)>>,
    /// What the next `arm_state` answers, whatever GitHub holds by then.
    stale: Mutex<Option<ArmState>>,
    /// What is left of the hourly budget, as each `observe` says.
    remaining: Mutex<u32>,
    /// Whether `observe` leaves out what GitHub can fail to say of a PR.
    terse: Mutex<bool>,
    /// Until when every call answers 502.
    down_until: Mutex<Option<Instant>>,
    /// Calls whose next answer is lost after GitHub did the write.
    lost: Mutex<Vec<&'static str>>,
    calls: Mutex<Vec<(&'static str, Instant)>>,
    /// Each observation's time and the PRs it was asked to track.
    observed: Mutex<Vec<(Instant, Vec<u64>)>>,
    /// The PR of each `arm_state`.
    arm_reads: Mutex<Vec<u64>>,
    /// How long `arm_state`, `apply_settings` and `review_status` hang before
    /// they fail.
    hangs: Mutex<Option<Duration>>,
    /// Where the failures of effects are recorded, once a test measures time.
    recorder: Mutex<Option<watch::Receiver<Arc<fc_domain::State>>>>,
    /// The repo of each settings call, in their order.
    configured: Mutex<Vec<RepoName>>,
    /// While a test holds it, a poll has read GitHub and gets no answer.
    answers: tokio::sync::Mutex<()>,
}

impl Scripted {
    fn new() -> Arc<Self> {
        let dir = tempfile::tempdir().unwrap();
        let fake = FileFake::open(dir.path().join("github.json"));
        fake.push(&repo(), "main", MAIN_HEAD).unwrap();
        Arc::new(Self {
            fake,
            _dir: dir,
            failures: Mutex::new(VecDeque::new()),
            between: Mutex::new(Vec::new()),
            stale: Mutex::new(None),
            remaining: Mutex::new(5_000),
            terse: Mutex::new(false),
            down_until: Mutex::new(None),
            lost: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            observed: Mutex::new(Vec::new()),
            arm_reads: Mutex::new(Vec::new()),
            hangs: Mutex::new(None),
            recorder: Mutex::new(None),
            configured: Mutex::new(Vec::new()),
            answers: tokio::sync::Mutex::new(()),
        })
    }

    /// From now on GitHub answers no read before a disarm or a status and no
    /// settings call: each ends at the client's timeout.
    fn hang(&self, timeout: Duration) {
        *self.hangs.lock().unwrap() = Some(timeout);
    }

    fn answer_again(&self) {
        *self.hangs.lock().unwrap() = None;
    }

    async fn hung(&self) -> fc_github::Result<()> {
        let Some(timeout) = *self.hangs.lock().unwrap() else {
            return Ok(());
        };
        // The core may give the call up before the client does.
        let _ended = HoldsClock(self);
        // This is no wait for a condition: it is how long the call takes
        // before the client gives up, and the test's paused clock jumps it.
        tokio::time::sleep(timeout).await;
        Err(GitHubError::Transport("operation timed out".into()))
    }

    fn fail(&self, call: &'static str, error: GitHubError) {
        self.failures.lock().unwrap().push_back((call, error));
    }

    /// Has GitHub do `what` right before the next `call`. To reach a later
    /// call of the same name, ask for it in the `what` of a call in between.
    fn before(&self, call: &'static str, what: impl FnOnce(&Self) + Send + 'static) {
        self.between.lock().unwrap().push((call, Box::new(what)));
    }

    fn enter(&self, call: &'static str) -> Result<(), GitHubError> {
        let due = {
            let mut between = self.between.lock().unwrap();
            let at = between.iter().position(|(next, _)| *next == call);
            at.map(|at| between.remove(at).1)
        };
        if let Some(what) = due {
            what(self);
        }
        self.calls.lock().unwrap().push((call, Instant::now()));
        let down_until = *self.down_until.lock().unwrap();
        if down_until.is_some_and(|until| Instant::now() < until) {
            self.hold_clock();
            return Err(api_error());
        }
        let mut failures = self.failures.lock().unwrap();
        match failures.front() {
            Some((next, _)) if *next == call => {
                self.hold_clock();
                Err(failures.pop_front().unwrap().1)
            }
            _ => Ok(()),
        }
    }

    /// Has the clock stand still while the core records a failure of an
    /// effect, from now on.
    fn hold_clock_for(&self, writer: &Writer) {
        *self.recorder.lock().unwrap() = Some(writer.watch());
    }

    /// The paused clock jumps to the next timer whenever every task waits,
    /// also when one waits for Postgres. It does not while a blocking task
    /// runs, so one runs until the failure is in the state. A failure after
    /// the effect's alert may never be recorded, so it holds nothing.
    fn hold_clock(&self) {
        let Some(state) = self.recorder.lock().unwrap().clone() else {
            return;
        };
        let before = state.borrow().failing_effects.clone();
        if before.iter().any(FailingEffect::is_lasting) {
            return;
        }
        tokio::task::spawn_blocking(move || {
            let since = std::time::Instant::now();
            // A writer that is gone, at the end of a test, records nothing.
            while state.has_changed().is_ok()
                && state.borrow().failing_effects == before
                && since.elapsed() < PATIENCE
            {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
    }

    fn lose(&self, call: &'static str) {
        self.lost.lock().unwrap().push(call);
    }

    /// The answer of a write GitHub did, unless its answer is to be lost.
    fn answer<T>(&self, call: &'static str, answer: fc_github::Result<T>) -> fc_github::Result<T> {
        let mut lost = self.lost.lock().unwrap();
        match lost.iter().position(|c| *c == call) {
            Some(at) if answer.is_ok() => {
                lost.remove(at);
                Err(GitHubError::Transport("connection reset".into()))
            }
            _ => answer,
        }
    }

    /// The names of the calls made so far, in their order.
    fn calls(&self) -> Vec<&'static str> {
        let calls = self.calls.lock().unwrap();
        calls.iter().map(|(call, _)| *call).collect()
    }

    /// When each call from the `start`th on was made, in whole seconds
    /// after that call.
    fn secs_from(&self, start: usize) -> Vec<u128> {
        let calls = self.calls.lock().unwrap();
        let (_, first) = calls[start];
        calls[start..]
            .iter()
            .map(|(_, at)| ((*at - first).as_millis() + 500) / 1_000)
            .collect()
    }

    fn count(&self, call: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| *c == call)
            .count()
    }

    /// The waits between the calls named `call`, in milliseconds.
    fn gaps(&self, call: &str) -> Vec<u128> {
        let times: Vec<Instant> = self
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| *c == call)
            .map(|(_, at)| *at)
            .collect();
        times
            .windows(2)
            .map(|w| (w[1] - w[0]).as_millis())
            .collect()
    }

    /// The waits between the calls named `call`, in whole seconds: a timer
    /// fires at the first millisecond at or after its deadline.
    fn gap_secs(&self, call: &str) -> Vec<u128> {
        self.gaps(call)
            .iter()
            .map(|ms| (ms + 500) / 1_000)
            .collect()
    }
}

/// Holds the clock of a call that hangs, once the call ends.
struct HoldsClock<'a>(&'a Scripted);

impl Drop for HoldsClock<'_> {
    fn drop(&mut self) {
        self.0.hold_clock();
    }
}

impl GitHub for Scripted {
    async fn find_open_pr(
        &self,
        repo: &RepoName,
        head: &str,
        base: &str,
        linked: &[u64],
    ) -> fc_github::Result<Option<PrHandle>> {
        self.enter("find_open_pr")?;
        self.fake.find_open_pr(repo, head, base, linked).await
    }

    async fn branch_head(
        &self,
        repo: &RepoName,
        branch: &str,
        base: &str,
    ) -> fc_github::Result<Option<BranchHead>> {
        self.enter("branch_head")?;
        self.fake.branch_head(repo, branch, base).await
    }

    async fn has_commit(&self, repo: &RepoName, base: &str, sha: &str) -> fc_github::Result<bool> {
        self.enter("has_commit")?;
        self.fake.has_commit(repo, base, sha).await
    }

    async fn create_pr(&self, pr: &NewPr) -> fc_github::Result<PrHandle> {
        self.enter("create_pr")?;
        let created = self.fake.create_pr(pr).await;
        self.answer("create_pr", created)
    }

    async fn update_pr(
        &self,
        repo: &RepoName,
        number: u64,
        title: &str,
        body: &str,
    ) -> fc_github::Result<PrHandle> {
        self.enter("update_pr")?;
        self.fake.update_pr(repo, number, title, body).await
    }

    async fn observe(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> fc_github::Result<RepoSnapshot> {
        self.enter("observe")?;
        self.observed
            .lock()
            .unwrap()
            .push((Instant::now(), tracked.to_vec()));
        let seen = self.fake.observe(repo, integration_branch, tracked).await;
        drop(self.answers.lock().await);
        let mut snapshot = seen?;
        snapshot.rate_remaining = *self.remaining.lock().unwrap();
        if *self.terse.lock().unwrap() {
            for pr in &mut snapshot.prs {
                pr.merge_state = MergeState::Unknown;
                pr.last_removal = LastRemoval::Unknown;
            }
        }
        Ok(snapshot)
    }

    async fn arm_state(&self, pr: &PrRef) -> fc_github::Result<ArmState> {
        self.enter("arm_state")?;
        self.arm_reads.lock().unwrap().push(pr.number);
        self.hung().await?;
        let stale = self.stale.lock().unwrap().take();
        if let Some(stale) = stale {
            return Ok(stale);
        }
        let seen = self.fake.arm_state(pr).await;
        if seen.is_err() {
            self.hold_clock();
        }
        seen
    }

    async fn enable_auto_merge(&self, pr: &PrRef, expected_head: &str) -> fc_github::Result<()> {
        self.enter("enable_auto_merge")?;
        let enabled = self.fake.enable_auto_merge(pr, expected_head).await;
        self.answer("enable_auto_merge", enabled)
    }

    async fn disable_auto_merge(&self, pr: &PrRef) -> fc_github::Result<()> {
        self.enter("disable_auto_merge")?;
        let disabled = self.fake.disable_auto_merge(pr).await;
        self.answer("disable_auto_merge", disabled)
    }

    async fn dequeue(&self, pr: &PrRef) -> fc_github::Result<()> {
        self.enter("dequeue")?;
        self.fake.dequeue(pr).await
    }

    async fn merge(&self, pr: &PrRef, sha: &str) -> fc_github::Result<String> {
        self.enter("merge")?;
        self.fake.merge(pr, sha).await
    }

    async fn review_status(
        &self,
        repo: &RepoName,
        sha: &str,
    ) -> fc_github::Result<Option<SeenStatus>> {
        self.enter("review_status")?;
        self.hung().await?;
        self.fake.review_status(repo, sha).await
    }

    async fn post_status(
        &self,
        repo: &RepoName,
        sha: &str,
        state: StatusState,
        description: &str,
    ) -> fc_github::Result<()> {
        self.enter("post_status")?;
        let posted = self.fake.post_status(repo, sha, state, description).await;
        self.answer("post_status", posted)
    }

    async fn close_pr(&self, pr: &PrRef) -> fc_github::Result<ClosedPr> {
        self.enter("close_pr")?;
        let closed = self.fake.close_pr(pr).await;
        self.answer("close_pr", closed)
    }

    async fn apply_settings(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        required_checks: &[String],
    ) -> fc_github::Result<AppliedSettings> {
        self.enter("apply_settings")?;
        self.configured.lock().unwrap().push(repo.clone());
        self.hung().await?;
        self.fake
            .apply_settings(repo, integration_branch, required_checks)
            .await
    }

    async fn mint_token(
        &self,
        repo: &RepoName,
        permissions: &[String],
    ) -> fc_github::Result<MintedToken> {
        self.enter("mint_token")?;
        self.fake.mint_token(repo, permissions).await
    }

    async fn revoke_token(&self, fingerprint: &str) -> fc_github::Result<RevokeOutcome> {
        self.enter("revoke_token")?;
        self.fake.revoke_token(fingerprint).await
    }

    fn token(&self, fingerprint: &str) -> Option<Secret> {
        self.fake.token(fingerprint)
    }
}

async fn start(db: &TestDb) -> Writer {
    start_with(db, CoreConfig::default()).await
}

async fn start_with(db: &TestDb, config: CoreConfig) -> Writer {
    let mut store = db.store().await;
    let state = store.load_state().await.unwrap();
    let booted = CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: now(),
        config,
        rules_version: fc_domain::RULES_VERSION,
    };
    Writer::start(store, state, booted).await.unwrap()
}

async fn enrol(writer: &Writer) {
    enrol_repo(writer, repo()).await;
}

async fn enrol_repo(writer: &Writer, repo: RepoName) {
    writer
        .submit(NewEvent::new(
            Actor::User,
            EventBody::RepoEnrolled(RepoEnrolled {
                repo,
                integration_branch: "main".into(),
                installation_id: None,
                spec_paths: Vec::new(),
                own: true,
            }),
        ))
        .await
        .unwrap();
}

/// How long a test waits for the core, in real time.
const PATIENCE: Duration = Duration::from_secs(45);

/// A wait that fails after `PATIENCE`, so a test whose condition never holds
/// fails and does not hang. A thread measures it: a tokio timer would pass
/// at once on the paused clock, and move that clock under the test.
struct Wait {
    expired: tokio::sync::oneshot::Receiver<()>,
    /// Dropped with the wait, which ends the thread.
    _waiting: std::sync::mpsc::Sender<()>,
}

impl Wait {
    fn start() -> Self {
        let (waiting, ended) = std::sync::mpsc::channel::<()>();
        let (expire, expired) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            if ended.recv_timeout(PATIENCE) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                expire.send(()).ok();
            }
        });
        Self {
            expired,
            _waiting: waiting,
        }
    }

    /// The writer's next state.
    async fn next_state<T>(&mut self, watch: &mut watch::Receiver<T>) {
        tokio::select! {
            changed = watch.changed() => changed.unwrap(),
            _ = &mut self.expired => panic!("the core did not get there in {PATIENCE:?}"),
        }
    }
}

/// Waits on the writer's state until `done` holds.
async fn until(writer: &Writer, done: impl Fn(&fc_domain::State) -> bool) {
    let mut wait = Wait::start();
    let mut watch = writer.watch();
    while !done(&watch.borrow_and_update()) {
        wait.next_state(&mut watch).await;
    }
}

/// Waits on the paused clock until `done` holds, for what no new state
/// announces: a failed effect records nothing.
async fn poll_until(done: impl Fn() -> bool) {
    let since = std::time::Instant::now();
    while !done() {
        assert!(
            since.elapsed() < PATIENCE,
            "the core did not get there in {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn recorded(db: &TestDb, pick: impl Fn(&EventBody) -> bool) -> Vec<Event> {
    db.store()
        .await
        .load_events()
        .await
        .unwrap()
        .into_iter()
        .filter(|e| pick(&e.body))
        .collect()
}

fn api_error() -> GitHubError {
    GitHubError::Api {
        status: 502,
        message: "bad gateway".into(),
    }
}

fn rate_limited(until: Timestamp) -> GitHubError {
    GitHubError::RateLimited {
        status: 429,
        retry_after_s: Some(60),
        until,
    }
}

fn settings_applied(state: &fc_domain::State) -> bool {
    state
        .repos
        .get(&repo())
        .is_some_and(|r| r.settings.is_some())
}

#[tokio::test]
async fn an_enrolled_repo_gets_its_settings_applied_and_read_back() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    enrol(&writer).await;
    until(&writer, settings_applied).await;
    let applied = recorded(&db, |b| matches!(b, EventBody::RepoSettingsApplied(_))).await;
    assert_eq!(
        (applied.len(), &applied[0].actor, &applied[0].body),
        (
            1,
            &Actor::Core,
            &EventBody::RepoSettingsApplied(RepoSettingsApplied {
                repo: repo(),
                ruleset: "factory".into(),
                required_checks: vec!["ci".into()],
                auto_delete_branches: true,
                merge_queue: true,
            })
        )
    );
}

#[tokio::test]
async fn a_failed_effect_is_retried_with_a_wait_doubling_to_five_minutes() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    for _ in 0..10 {
        gh.fail("apply_settings", api_error());
    }
    enrol(&writer).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, settings_applied).await;
    assert_eq!(
        gh.gap_secs("apply_settings"),
        [1, 2, 4, 8, 16, 32, 64, 128, 256, 300]
    );
    // Ten minutes on the paused clock pass at once when the runner is idle:
    // an applied intent is not tried again.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(gh.count("apply_settings"), 11);
}

#[tokio::test]
async fn a_rate_limited_effect_waits_until_the_limit_ends() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    // A limit already over waits the first retry; one a minute out waits
    // what is left of the minute, and the wait after it doubles from there.
    // The limit ends on the wall clock, so what is left is the minute less
    // the real time this test took, which is more on a loaded machine.
    let since = std::time::Instant::now();
    gh.fail("apply_settings", rate_limited(Timestamp(0)));
    gh.fail("apply_settings", rate_limited(Timestamp(now().0 + 60_000)));
    gh.fail("apply_settings", api_error());
    enrol(&writer).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, settings_applied).await;
    let took = since.elapsed().as_millis() + 1;
    let gaps = gh.gaps("apply_settings");
    assert_eq!(gaps.len(), 3, "{gaps:?}");
    assert!(
        (1_000..=1_002).contains(&gaps[0])
            && (60_000_u128.saturating_sub(took)..=60_002).contains(&gaps[1])
            && gaps[2].abs_diff(2 * gaps[1]) <= 2,
        "{gaps:?} in {took} ms"
    );
}

const FAST: Duration = Duration::from_secs(1);
const SLOW: Duration = Duration::from_secs(10);

fn spawn_poller(gh: &Arc<Scripted>, writer: &Writer) {
    spawn_poller_with(gh, writer, FAST, SLOW);
}

fn spawn_poller_with(gh: &Arc<Scripted>, writer: &Writer, fast: Duration, slow: Duration) {
    let late = fast;
    let cadence = Cadence { fast, slow, late };
    tokio::spawn(poller::run(gh.clone(), writer.clone(), cadence));
}

/// The cadence of a landing on the real clock: the runner's idle wait would
/// fire during every store round trip on a paused one. A slow wait is longer
/// than `PATIENCE`, so a poll that waits slow where it has to be fast fails its
/// test, however slow the machine is. A test that wants the slow poll pauses
/// the clock first.
const LANDING_FAST: Duration = Duration::from_millis(100);
const LANDING_SLOW: Duration = Duration::from_mins(10);

/// The wait between the last poll and the next one, of a repo at rest since the
/// last one.
async fn wait_at_rest(gh: &Scripted, writer: &Writer) -> Duration {
    let polls = gh.count("observe");
    // A poller that does not rest polls again within this wait. The paused
    // clock cannot show that: it can jump past the slow wait while the last
    // poll is still being recorded.
    tokio::time::sleep(5 * LANDING_FAST).await;
    tokio::time::pause();
    until(writer, |_| gh.count("observe") > polls).await;
    let calls = gh.observed.lock().unwrap();
    calls[polls].0 - calls[polls - 1].0
}

#[tokio::test]
async fn a_quiet_repo_is_polled_at_the_slow_cadence_and_records_each_poll() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    enrol(&writer).await;
    tokio::time::pause();
    spawn_poller(&gh, &writer);
    until(&writer, |state| {
        state.repos[&repo()]
            .last_poll
            .as_ref()
            .is_some_and(|_| gh.count("observe") >= 3)
    })
    .await;
    assert_eq!(gh.gap_secs("observe")[..2], [10, 10]);
    let quiet = recorded(&db, |b| matches!(b, EventBody::GhPoll(_))).await;
    let EventBody::GhPoll(GhPoll {
        repo: polled,
        rate_remaining,
        polled_at,
    }) = &quiet[0].body
    else {
        unreachable!()
    };
    assert_eq!((polled, *rate_remaining), (&repo(), 5_000));
    assert!((now().0 - polled_at.0).abs() < 60_000, "{polled_at:?}");
}

#[tokio::test]
async fn a_failed_poll_is_tried_again_at_the_fast_cadence() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    gh.fail("observe", api_error());
    enrol(&writer).await;
    tokio::time::pause();
    spawn_poller(&gh, &writer);
    until(&writer, |_| gh.count("observe") >= 3).await;
    assert_eq!(gh.gap_secs("observe")[..2], [1, 10]);
}

#[tokio::test]
async fn a_rate_limited_poll_is_recorded_and_waits_until_the_limit_ends() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    // The limit ends on the wall clock, so the wait is the minute less the
    // real time that this test took until the poll.
    let since = std::time::Instant::now();
    let until_limit = Timestamp(now().0 + 60_000);
    gh.fail("observe", rate_limited(until_limit));
    gh.fail("observe", rate_limited(Timestamp(0)));
    enrol(&writer).await;
    tokio::time::pause();
    spawn_poller(&gh, &writer);
    until(&writer, |_| gh.count("observe") >= 3).await;
    let took = since.elapsed().as_millis() + 1;
    let gaps = gh.gaps("observe");
    assert!(
        gaps[0] + took >= 60_000 && gaps[0] <= 60_002 && (1_000..=1_002).contains(&gaps[1]),
        "{gaps:?} in {took} ms"
    );
    until(&writer, |state| state.repos[&repo()].last_poll.is_some()).await;
    let limited = recorded(&db, |b| matches!(b, EventBody::GhRateLimited(_))).await;
    assert_eq!(
        limited.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [
            &EventBody::GhRateLimited(GhRateLimited {
                repo: repo(),
                status: 429,
                retry_after_s: Some(60),
                until: until_limit,
            }),
            &EventBody::GhRateLimited(GhRateLimited {
                repo: repo(),
                status: 429,
                retry_after_s: Some(60),
                until: Timestamp(0),
            }),
        ]
    );
}

#[tokio::test]
async fn a_new_branch_run_is_recorded_once() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    let run = BranchRunObserved {
        repo: repo(),
        branch: "main".into(),
        head_sha: MAIN_HEAD.into(),
        workflow: "ci".into(),
        conclusion: Conclusion::Success,
        run_id: 7,
    };
    gh.fake
        .with_world(|world| {
            world
                .repos
                .get_mut(&repo())
                .unwrap()
                .branch_runs
                .push(run.clone());
        })
        .unwrap();
    enrol(&writer).await;
    tokio::time::pause();
    spawn_poller(&gh, &writer);
    until(&writer, |state| {
        state.repos[&repo()].last_poll.is_some() && gh.count("observe") >= 2
    })
    .await;
    let observed = recorded(&db, |b| {
        matches!(
            b,
            EventBody::GhBranchRunObserved(_) | EventBody::GhPoll(_) | EventBody::GhPrObserved(_)
        )
    })
    .await;
    let kinds: Vec<&str> = observed.iter().map(|e| e.body.type_name()).collect();
    assert_eq!(kinds[..2], ["gh.branch_run_observed", "gh.poll"]);
    assert_eq!(observed[0].body, EventBody::GhBranchRunObserved(run));
}

async fn input(writer: &Writer, body: EventBody) {
    writer
        .submit(NewEvent::new(Actor::Daemon(HostId("h1".into())), body))
        .await
        .unwrap();
}

/// Enrols and registers `h1` and adds task T-1, which is dispatched to it.
async fn dispatch_one(writer: &Writer) -> AttemptRef {
    input(
        writer,
        EventBody::HostEnrolled(HostEnrolled {
            host_id: HostId("h1".into()),
            name: "h1".into(),
            tags: ["linux".to_owned()].into(),
            token_hash: "sha256:00".into(),
            usage_probe_pool: None,
            load_ceiling_pct: None,
            max_jobs: None,
        }),
    )
    .await;
    input(
        writer,
        EventBody::HostRegistered(HostRegistered {
            host_id: HostId("h1".into()),
            boot_id: "h1-boot".into(),
            daemon_version: "0.1.0".into(),
            protocol: Protocol { major: 1, minor: 2 },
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
        }),
    )
    .await;
    add_task(writer, 1).await
}

/// Adds task T-`n`, which is dispatched to `h1`.
async fn add_task(writer: &Writer, n: u64) -> AttemptRef {
    writer
        .command(
            format!("op/t{n}"),
            Actor::User,
            Box::new(|state| {
                Ok(EventBody::TaskCreated(TaskCreated {
                    task_id: state.next_task_id(),
                    repo: repo(),
                    title: "add a health endpoint".into(),
                    text: String::new(),
                    kind: TaskKind::Worker,
                    goal: None,
                    priority: Priority::P2,
                    footprint: Footprint::default(),
                    required_tags: ["linux".to_owned()].into(),
                    deps: Vec::new(),
                    needs: Vec::new(),
                    source: TaskSource::Cli,
                    fix_of: None,
                    rulings: Vec::new(),
                    covers: vec![],
                    fault_of: None,
                }))
            }),
        )
        .await
        .unwrap();
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(n)]).unwrap();
    AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    }
}

/// A task dispatched to `h1` once the effect runner applied the repo's
/// settings; the runner then mints its token.
#[tokio::test]
async fn a_dispatched_attempt_gets_a_token_and_its_end_revokes_it() {
    let db = fc_testkit::test_db().await;
    let config = CoreConfig {
        tiers: [(
            Tier::Standard,
            vec![RuntimeChoice {
                runtime: RuntimeName("claude-cli".into()),
                model: "sonnet".into(),
                pool: None,
            }],
        )]
        .into(),
    };
    let writer = start_with(&db, config).await;
    let gh = Scripted::new();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    enrol(&writer).await;
    until(&writer, settings_applied).await;
    let at = dispatch_one(&writer).await;
    until(&writer, |state| {
        state.attempt(at).is_some_and(|a| !a.tokens.is_empty())
    })
    .await;
    let minted = recorded(&db, |b| matches!(b, EventBody::TokenMinted(_))).await;
    let fingerprint = gh
        .fake
        .world()
        .unwrap()
        .tokens
        .keys()
        .next()
        .unwrap()
        .clone();
    assert_eq!(
        minted.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [&EventBody::TokenMinted(TokenMinted {
            at,
            repo: repo(),
            permissions: vec!["contents:write".into()],
            expires_at: None,
            fingerprint: fingerprint.clone(),
        })]
    );
    input(
        &writer,
        EventBody::AttemptRejected(AttemptRejected {
            host_id: HostId("h1".into()),
            at,
            reason: RejectReason::Capacity,
            detail: "full".into(),
        }),
    )
    .await;
    until(&writer, |state| {
        state.attempt(at).is_some_and(|a| {
            a.tokens
                .iter()
                .all(|t| matches!(t.revoke, Some(Revoke::ReadBack { .. })))
        })
    })
    .await;
    let revoked = recorded(&db, |b| matches!(b, EventBody::TokenRevoked(_))).await;
    assert_eq!(
        revoked[0].body,
        EventBody::TokenRevoked(TokenRevoked {
            at,
            fingerprint,
            outcome: RevokeOutcome::Revoked,
        })
    );
}

const TASK_HEAD: &str = "2222222222222222222222222222222222222222";

fn standard_tier() -> CoreConfig {
    CoreConfig {
        tiers: [(
            Tier::Standard,
            vec![RuntimeChoice {
                runtime: RuntimeName("claude-cli".into()),
                model: "sonnet".into(),
                pool: None,
            }],
        )]
        .into(),
    }
}

/// Runs T-1 to a `finish` result whose brief verified `verified`, with the
/// effect runner on `gh` and, with a `(fast, slow)` cadence, the poller.
async fn finish(
    db: &TestDb,
    gh: &Arc<Scripted>,
    verified: serde_json::Value,
    cadence: Option<(Duration, Duration)>,
) -> (Writer, tokio::task::JoinHandle<()>) {
    let writer = start_with(db, standard_tier()).await;
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    if let Some((fast, slow)) = cadence {
        spawn_poller_with(gh, &writer, fast, slow);
    }
    finish_first(&writer, gh, verified).await;
    (writer, runner)
}

/// Enrols the repo and runs T-1 on it to a `finish` result.
async fn finish_first(writer: &Writer, gh: &Scripted, verified: serde_json::Value) {
    enrol(writer).await;
    until(writer, settings_applied).await;
    let at = dispatch_one(writer).await;
    report_finish(writer, gh, at, 1, verified).await;
}

/// Runs the attempt `at` of T-`n`, once its token is minted, to a `finish`
/// result on the pushed branch `task/T-<n>`.
async fn report_finish(
    writer: &Writer,
    gh: &Scripted,
    at: AttemptRef,
    n: u64,
    verified: serde_json::Value,
) {
    report_finish_at(writer, gh, at, n, TASK_HEAD, verified).await;
}

/// As `report_finish`, with the branch pushed to `head`.
async fn report_finish_at(
    writer: &Writer,
    gh: &Scripted,
    at: AttemptRef,
    n: u64,
    head: &str,
    verified: serde_json::Value,
) {
    gh.fake.push(&repo(), &format!("task/T-{n}"), head).unwrap();
    attest_finish(writer, at, n, head, verified).await;
}

/// The result of `report_finish_at` alone: whoever calls it pushes `head`.
async fn attest_finish(
    writer: &Writer,
    at: AttemptRef,
    n: u64,
    head: &str,
    verified: serde_json::Value,
) {
    let outcome = serde_json::json!({
        "outcome": "finish",
        "branch": {"name": format!("task/T-{n}"), "head_sha": head},
        "pr": {"title": "ignored", "body_md": "Adds GET /health."}
    });
    attest_result(writer, at, n, head, outcome, verified).await;
}

/// Runs the attempt `at` of T-`n` to `outcome`, with its branch at `head`.
async fn attest_result(
    writer: &Writer,
    at: AttemptRef,
    n: u64,
    head: &str,
    outcome: serde_json::Value,
    verified: serde_json::Value,
) {
    let branch = format!("task/T-{n}");
    until(writer, |state| {
        state.attempt(at).is_some_and(|a| !a.tokens.is_empty())
    })
    .await;
    input(
        writer,
        EventBody::AttemptAccepted(AttemptAccepted {
            host_id: HostId("h1".into()),
            at,
            boot_id: "h1-boot".into(),
        }),
    )
    .await;
    input(
        writer,
        EventBody::AttemptStarted(AttemptStarted {
            host_id: HostId("h1".into()),
            at,
            pgid: 1,
            pid: 2,
            worktree_path: format!("/w/T-{n}"),
            branch: branch.clone(),
            base_sha: MAIN_HEAD.into(),
        }),
    )
    .await;
    let questions = outcome["needs_decision"].as_str().map(|key| {
        [serde_json::json!({"key": key, "question": "which store?", "context": "both are in use"})]
    });
    let payload = serde_json::json!({
        "schema": "worker/1",
        "kind": "worker",
        "questions": questions,
        "payload": outcome,
        "brief_final": {
            "finished": "the endpoint serves",
            "done": ["the route"],
            "verified": verified,
            "decisions": [],
            "dead_ends": [],
            "next_step": "none"
        }
    });
    input(
        writer,
        EventBody::ResultReceived(ResultReceived {
            host_id: HostId("h1".into()),
            at,
            payload,
            exit: Exit::default(),
            totals: Totals::default(),
            branch_absent: false,
            branch_attestation: Some(BranchAttestation {
                repo: repo(),
                branch,
                remote_head_sha: head.into(),
                read_at: now(),
            }),
            result_resumed: false,
            raw_tail_ref: None,
        }),
    )
    .await;
}

/// Runs the first attempt of T-1, in a worktree made from `base`, to a
/// `finish` that names no branch, from a daemon that could not read the head.
async fn finish_unnamed(writer: &Writer, base: &str) -> AttemptRef {
    enrol(writer).await;
    until(writer, settings_applied).await;
    let at = dispatch_one(writer).await;
    report_unnamed(writer, at, base, false).await;
    at
}

/// Runs the attempt `at` of T-1 to a `finish` that names no branch. The daemon
/// found no branch, or could not read it.
async fn report_unnamed(writer: &Writer, at: AttemptRef, base: &str, branch_absent: bool) {
    until(writer, |state| {
        state.attempt(at).is_some_and(|a| !a.tokens.is_empty())
    })
    .await;
    let host_id = HostId("h1".into());
    let accepted = AttemptAccepted {
        host_id: host_id.clone(),
        at,
        boot_id: "h1-boot".into(),
    };
    input(writer, EventBody::AttemptAccepted(accepted)).await;
    let started = AttemptStarted {
        host_id: host_id.clone(),
        at,
        pgid: 1,
        pid: 2,
        worktree_path: "/w/T-1".into(),
        branch: "task/T-1".into(),
        base_sha: base.into(),
    };
    input(writer, EventBody::AttemptStarted(started)).await;
    let payload = serde_json::json!({
        "schema": "worker/1",
        "kind": "worker",
        "payload": {"outcome": "finish"},
        "brief_final": {"finished": "nothing was left", "done": [], "verified": [],
            "decisions": [], "dead_ends": [], "next_step": "none"}
    });
    let result = ResultReceived {
        host_id,
        at,
        payload,
        exit: Exit::default(),
        totals: Totals::default(),
        branch_absent,
        branch_attestation: None,
        result_resumed: false,
        raw_tail_ref: None,
    };
    input(writer, EventBody::ResultReceived(result)).await;
}

/// Issue 116: GitHub is away for the daemon's read and for the core's. The
/// result waits, also across a restart of the core, and nothing is lost.
///
/// The failures are refusals, so that each one changes the state: that is
/// what `hold_clock` waits for.
#[tokio::test]
async fn a_result_waits_for_github_to_say_what_is_on_its_branch() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.fake.push(&repo(), "task/T-1", TASK_HEAD).unwrap();
    for _ in 0..8 {
        gh.fail("branch_head", not_found());
    }
    let run =
        |writer: &Writer| tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let writer = start_with(&db, standard_tier()).await;
    let runner = run(&writer);
    let at = finish_unnamed(&writer, TASK_HEAD).await;
    until(&writer, |state| !state.failing_effects.is_empty()).await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    drop(writer);

    let writer = start_with(&db, standard_tier()).await;
    let state = writer.state();
    assert_eq!(state.tasks[&TaskId(1)].state, TaskState::Running);
    assert!(state.attempt(at).unwrap().result.is_some());
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let runner = run(&writer);
    until(&writer, |state| state.tasks[&TaskId(1)].prs == [pr()]).await;
    runner.abort();
    tokio::time::resume();

    let read = recorded(&db, |b| matches!(b, EventBody::BranchRead(_))).await;
    assert_eq!(
        read.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [&EventBody::BranchRead(BranchRead {
            at,
            repo: repo(),
            branch: "task/T-1".into(),
            head: Some(BranchHead {
                sha: TASK_HEAD.into(),
                unmerged: true,
            }),
            lacks_merged: false,
        })]
    );
    assert_eq!(gh.count("branch_head"), 9);
    let state = writer.state();
    let reported = state.attempt(at).unwrap().reported_head_sha.as_deref();
    assert_eq!(reported, Some(TASK_HEAD));
}

#[tokio::test]
async fn a_result_whose_branch_github_does_not_have_closes_its_task() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = start_with(&db, standard_tier()).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    finish_unnamed(&writer, MAIN_HEAD).await;
    let done = TaskState::Done { finished_by: None };
    until(&writer, |state| state.tasks[&TaskId(1)].state == done).await;
    assert_eq!((gh.count("branch_head"), gh.count("create_pr")), (1, 0));
}

/// Waits until the core recorded an event `pick` matches and published the
/// state that holds it.
async fn recorded_once(db: &TestDb, writer: &Writer, pick: impl Fn(&EventBody) -> bool) {
    recorded_nth(db, writer, 0, pick).await;
}

/// The event number `n`, from 0, that `pick` matches, once the state holds
/// it. The writer commits before it publishes, so for a moment the log is
/// ahead of the state.
async fn recorded_nth(
    db: &TestDb,
    writer: &Writer,
    n: usize,
    pick: impl Fn(&EventBody) -> bool,
) -> Event {
    let mut wait = Wait::start();
    let mut watch = writer.watch();
    let event = loop {
        if let Some(event) = recorded(db, &pick).await.into_iter().nth(n) {
            break event;
        }
        wait.next_state(&mut watch).await;
    };
    while watch.borrow_and_update().last_seq < event.seq {
        wait.next_state(&mut watch).await;
    }
    event
}

/// `finish`, with the poller on the landing cadence, until the PR is armed.
async fn finish_and_arm(
    db: &TestDb,
    gh: &Arc<Scripted>,
    verified: serde_json::Value,
) -> (Writer, tokio::task::JoinHandle<()>) {
    let (writer, runner) = finish(db, gh, verified, Some((LANDING_FAST, LANDING_SLOW))).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    (writer, runner)
}

fn pr() -> PrRef {
    PrRef {
        repo: repo(),
        number: 1,
    }
}

fn the_pr(gh: &Scripted) -> fc_github::FakePr {
    gh.fake.world().unwrap().repos[&repo()].prs[0].clone()
}

#[tokio::test]
async fn a_finished_task_gets_its_pr_opened_with_the_verified_claims_and_armed() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let verified = serde_json::json!([
        {"claim": "GET /health answers 200", "command": "cargo test health"},
        {"claim": "it builds", "command": "cargo build"}
    ]);
    finish_and_arm(&db, &gh, verified).await;
    let opened = the_pr(&gh);
    assert_eq!(
        (
            opened.title.as_str(),
            opened.body.as_str(),
            opened.base.as_str(),
            opened.head.as_str()
        ),
        (
            "T-1: add a health endpoint",
            "Adds GET /health.\n\n## Verified\n\n- GET /health answers 200 (`cargo test health`)\n- it builds (`cargo build`)\n\nTask: T-1\n",
            "main",
            "task/T-1"
        )
    );
    let pr_events = recorded(&db, |b| {
        matches!(
            b,
            EventBody::PrOpened(_) | EventBody::PrUpdated(_) | EventBody::LanderArmed(_)
        )
    })
    .await;
    assert_eq!(
        pr_events.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [
            &EventBody::PrOpened(PrReadBack {
                task_id: TaskId(1),
                repo: repo(),
                number: 1,
                head_sha: TASK_HEAD.into(),
            }),
            &EventBody::LanderArmed(LanderArm {
                pr: pr(),
                head_sha: TASK_HEAD.into(),
            }),
        ]
    );
    assert_eq!(
        (gh.count("create_pr"), gh.count("enable_auto_merge")),
        (1, 1)
    );
}

#[tokio::test]
async fn a_lost_answer_to_the_pr_create_is_read_back_and_not_created_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.lose("create_pr");
    finish_and_arm(&db, &gh, serde_json::json!([])).await;
    assert_eq!(the_pr(&gh).body, "Adds GET /health.\n\nTask: T-1\n");
    let pr_events = recorded(&db, |b| {
        matches!(
            b,
            EventBody::PrOpened(_) | EventBody::PrUpdated(_) | EventBody::LanderArmed(_)
        )
    })
    .await;
    assert_eq!(
        pr_events.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [
            &EventBody::PrUpdated(PrReadBack {
                task_id: TaskId(1),
                repo: repo(),
                number: 1,
                head_sha: TASK_HEAD.into(),
            }),
            &EventBody::LanderArmed(LanderArm {
                pr: pr(),
                head_sha: TASK_HEAD.into(),
            }),
        ]
    );
    assert_eq!(
        (
            gh.count("create_pr"),
            gh.count("update_pr"),
            gh.count("enable_auto_merge")
        ),
        (1, 1, 1)
    );
}

#[tokio::test]
async fn a_landing_pr_is_tracked_and_polled_fast_until_it_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish_and_arm(&db, &gh, serde_json::json!([])).await;
    // It merges after several polls, and one slow wait among them would take
    // longer than `until` does.
    until(&writer, |state| {
        matches!(state.tasks[&TaskId(1)].state, TaskState::Done { .. })
    })
    .await;
    let after = wait_at_rest(&gh, &writer).await;
    let observed = gh.observed.lock().unwrap().clone();
    let landing: Vec<usize> = (0..observed.len())
        .filter(|i| observed[*i].1 == [1])
        .collect();
    let (first, last) = (landing[0], landing[landing.len() - 1]);
    assert!(
        observed[..first].iter().all(|(_, t)| t.is_empty())
            && observed[last + 1..].iter().all(|(_, t)| t.is_empty())
            && last + 1 < observed.len(),
        "the merged PR is tracked only while it lands: {observed:?}"
    );
    assert!(after >= LANDING_SLOW, "slow once merged: {after:?}");
    let seen = recorded(&db, |b| matches!(b, EventBody::GhPrObserved(_))).await;
    let seen: Vec<&PrObserved> = seen
        .iter()
        .filter_map(|e| {
            let EventBody::GhPrObserved(seen) = &e.body else {
                return None;
            };
            Some(seen)
        })
        .collect();
    assert!(seen.len() >= 2, "{seen:?}");
    for pair in seen.windows(2) {
        assert_ne!(
            PrObserved {
                observed_at: Timestamp(0),
                ..pair[0].clone()
            },
            PrObserved {
                observed_at: Timestamp(0),
                ..pair[1].clone()
            },
            "only a change is recorded"
        );
    }
    let now = now().0;
    assert!(
        seen.iter()
            .all(|s| (now - 600_000..=now).contains(&s.observed_at.0)),
        "stamped with the poll's time: {seen:?}"
    );
}

#[tokio::test]
async fn a_poller_with_no_repo_waits() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    tokio::time::pause();
    spawn_poller(&gh, &writer);
    // On the paused clock this passes at once, but only while the poller
    // waits rather than spins.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(gh.count("observe"), 0);
}

/// The repo's PR as the poller would record it after its checks ran.
async fn observed_green(gh: &Scripted) -> EventBody {
    let tracked = [1];
    gh.fake.observe(&repo(), "main", &tracked).await.unwrap();
    let snapshot = gh.fake.observe(&repo(), "main", &tracked).await.unwrap();
    EventBody::GhPrObserved(PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    })
}

#[tokio::test]
async fn a_lost_answer_to_the_arm_is_read_back_and_not_enabled_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.lose("enable_auto_merge");
    // Without a merge queue the armed PR stays as the lost write left it:
    // auto-merge on, neither queued nor merged. No poller runs, so the
    // runner's retry is the only read.
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    gh.fake
        .with_world(|world| {
            if let Some(ruleset) = &mut world.repos.get_mut(&repo()).unwrap().ruleset {
                ruleset.merge_queue = false;
            }
        })
        .unwrap();
    writer
        .submit(NewEvent::new(Actor::Core, observed_green(&gh).await))
        .await
        .unwrap();
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    assert_eq!(
        (gh.count("enable_auto_merge"), the_pr(&gh).auto_merge),
        (1, true)
    );
}

/// The arm reads first too: with no read of the PR, it enables nothing.
#[tokio::test]
async fn an_arm_waits_while_its_pr_cannot_be_read() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    let green = observed_green(&gh).await;
    make_unreadable(
        &gh,
        Some("Could not resolve to a PullRequest with the number of 1."),
    );
    let reads = gh.count("arm_state");

    tokio::time::pause();
    writer
        .submit(NewEvent::new(Actor::Core, green))
        .await
        .unwrap();
    // The runner's second read shows that its first one ended, and how.
    poll_until(|| gh.count("arm_state") >= reads + 2 || landing_of(&writer).is_armed()).await;
    let while_unreadable = (
        gh.count("enable_auto_merge"),
        landing_of(&writer).is_armed(),
    );
    make_unreadable(&gh, None);
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;

    assert_eq!(while_unreadable, (0, false));
    assert_eq!(
        (
            gh.count("arm_state") - reads,
            gh.count("enable_auto_merge"),
            the_pr(&gh).auto_merge
        ),
        (3, 1, true)
    );
}

const PUSHED_HEAD: &str = "3333333333333333333333333333333333333333";

/// T-1's PR armed at `TASK_HEAD` with no poller, then a push of a head
/// nobody attested. GitHub keeps auto-merge on across it. CI takes
/// `ci_polls` observations to report on a head.
async fn armed_then_pushed(db: &TestDb, gh: &Arc<Scripted>, ci_polls: u32) -> Writer {
    armed_then_pushed_with_runner(db, gh, ci_polls).await.0
}

/// `armed_then_pushed`, with the handle of its effect runner.
async fn armed_then_pushed_with_runner(
    db: &TestDb,
    gh: &Arc<Scripted>,
    ci_polls: u32,
) -> (Writer, tokio::task::JoinHandle<()>) {
    let (writer, runner) = finish(db, gh, serde_json::json!([]), None).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    writer
        .submit(NewEvent::new(Actor::Core, observed_green(gh).await))
        .await
        .unwrap();
    recorded_once(db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().ci.polls = ci_polls)
        .unwrap();
    gh.fake.push(&repo(), "task/T-1", PUSHED_HEAD).unwrap();
    assert!(the_pr(gh).auto_merge, "the push kept auto-merge on");
    (writer, runner)
}

/// One step of the fake's CI and queue, recorded as the poller would.
async fn observe_and_record(gh: &Scripted, writer: &Writer) {
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    let seen = PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    };
    input(writer, EventBody::GhPrObserved(seen)).await;
}

fn read_back(disarm: LanderDisarm, entry: EntryAtDisarm) -> EventBody {
    EventBody::LanderDisarmed(LanderDisarmed { disarm, entry })
}

fn landing_of(writer: &Writer) -> fc_domain::state::LandingRecord {
    writer.state().landing(&pr()).unwrap().clone()
}

/// J125, the P1 fence end to end: the pushed head goes green with
/// auto-merge still on, and only the core's disarm keeps it from merging.
#[tokio::test]
async fn a_push_to_an_armed_pr_is_disarmed_and_does_not_merge_unattested() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 3).await;

    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    for _ in 0..6 {
        observe_and_record(&gh, &writer).await;
    }

    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.auto_merge, after.head_sha.as_str()),
        (PrState::Open, false, PUSHED_HEAD)
    );
    assert_eq!(
        (
            gh.count("disable_auto_merge"),
            gh.count("dequeue"),
            gh.count("enable_auto_merge")
        ),
        (1, 0, 1)
    );
    let disarms = recorded(&db, |b| {
        matches!(
            b,
            EventBody::LanderDisarmRequested(_) | EventBody::LanderDisarmed(_)
        )
    })
    .await;
    let disarm = LanderDisarm {
        pr: pr(),
        head_sha: PUSHED_HEAD.into(),
        reason: DisarmReason::HeadMoved,
    };
    assert_eq!(
        disarms.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [
            &EventBody::LanderDisarmRequested(disarm.clone()),
            &read_back(disarm, EntryAtDisarm::NotThere)
        ]
    );
    // Green by its checks, and refused: nobody attested this head.
    let record = landing_of(&writer);
    assert_eq!(
        (record.state, record.refusal.map(|r| r.rule)),
        (LandingState::Refused, Some(PrecheckRule::P1))
    );
}

/// With CI this fast the queue takes the pushed head at the runner's own
/// read, before the disarm.
#[tokio::test]
async fn a_pushed_head_the_queue_already_holds_is_taken_out_of_it() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 0).await;
    set_queue(&gh, FakeQueue::Holds);

    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    set_queue(&gh, FakeQueue::Runs);
    for _ in 0..3 {
        observe_and_record(&gh, &writer).await;
    }

    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.queued, after.auto_merge),
        (PrState::Open, false, false)
    );
    assert_eq!(
        (gh.count("dequeue"), gh.count("disable_auto_merge")),
        (1, 1)
    );
    // The core's own removal is not a queue failure.
    assert_eq!(landing_of(&writer).state, LandingState::Refused);
}

fn change_the_pr(gh: &Scripted, change: impl FnOnce(&mut fc_github::FakePr)) {
    gh.fake
        .with_world(|world| change(&mut world.repos.get_mut(&repo()).unwrap().prs[0]))
        .unwrap();
}

/// GitHub puts the head in the merge queue, as it does when auto-merge is on
/// and the last required check passes. Twelve queued PRs of `ClickHouse` and
/// Kibana all showed auto-merge off, and seven of them had it on before. That
/// is observed there and not documented, so each test says what it takes.
fn queue_the_head(gh: &Scripted, auto_merge: bool) {
    change_the_pr(gh, |pr| {
        pr.queued = true;
        pr.auto_merge = auto_merge;
    });
}

const MERGE_COMMIT: &str = "4444444444444444444444444444444444444444";

/// Somebody merges the PR past the queue. Auto-merge stays as it is.
fn merge_the_head(gh: &Scripted) {
    change_the_pr(gh, |pr| {
        pr.state = PrState::Merged;
        pr.queued = false;
        pr.merge_commit = Some(MERGE_COMMIT.into());
    });
}

/// Each read is a step of the fake's queue, so a test holds the queue while
/// the core acts.
fn set_queue(gh: &Scripted, queue: FakeQueue) {
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().queue = queue)
        .unwrap();
}

/// What a disarm did, and what became of the PR.
#[derive(Debug, PartialEq)]
struct TakenBack {
    calls: Vec<&'static str>,
    failures: Vec<String>,
    pr: PrState,
    record: LandingState,
}

/// Somebody pushes to the armed PR, and the core takes its arm back while
/// GitHub does what `meanwhile` asks for. Then the queue runs on.
async fn taken_back_while(meanwhile: impl FnOnce(&Scripted)) -> TakenBack {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    set_queue(&gh, FakeQueue::Holds);
    let before = gh.calls().len();
    meanwhile(&gh);
    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    let calls = gh.calls().split_off(before);
    set_queue(&gh, FakeQueue::Runs);
    for _ in 0..3 {
        observe_and_record(&gh, &writer).await;
    }
    let failures = recorded(&db, |b| matches!(b, EventBody::EffectFailed(_))).await;
    TakenBack {
        calls,
        failures: failures
            .into_iter()
            .filter_map(|e| {
                let EventBody::EffectFailed(failed) = e.body else {
                    return None;
                };
                Some(failed.reason)
            })
            .collect(),
        pr: the_pr(&gh).state,
        record: landing_of(&writer).state,
    }
}

/// Issue 89. GitHub queues the head after the core read the PR and before
/// auto-merge is off. The core acted on that read alone, so the entry stayed
/// and the pushed head merged.
#[tokio::test]
async fn a_head_that_github_queues_before_auto_merge_goes_off_is_taken_out_of_the_queue() {
    for auto_merge_stays_on in [true, false] {
        let after = taken_back_while(|gh| {
            gh.before("disable_auto_merge", move |gh| {
                queue_the_head(gh, auto_merge_stays_on);
            });
        })
        .await;

        // If the queue turned auto-merge off, GitHub refuses the call that
        // turns it off. That is no failure of the disarm.
        assert_eq!(
            after,
            TakenBack {
                calls: vec!["arm_state", "disable_auto_merge", "arm_state", "dequeue"],
                failures: vec![],
                pr: PrState::Open,
                record: LandingState::Open,
            },
            "auto-merge stays on in the queue: {auto_merge_stays_on}"
        );
    }
}

/// GitHub had begun to queue the head when auto-merge went off.
#[tokio::test]
async fn an_entry_that_comes_just_after_auto_merge_went_off_is_taken_out_of_the_queue() {
    let after = taken_back_while(|gh| {
        gh.before("disable_auto_merge", |gh| {
            gh.before("arm_state", |gh| queue_the_head(gh, false));
        });
    })
    .await;

    assert_eq!(
        after,
        TakenBack {
            calls: vec!["arm_state", "disable_auto_merge", "arm_state", "dequeue"],
            failures: vec![],
            pr: PrState::Open,
            record: LandingState::Open,
        }
    );
}

#[tokio::test]
async fn a_head_queued_before_the_first_read_with_auto_merge_off_needs_the_dequeue_alone() {
    let after = taken_back_while(|gh| {
        gh.before("arm_state", |gh| queue_the_head(gh, false));
    })
    .await;

    assert_eq!(
        after,
        TakenBack {
            calls: vec!["arm_state", "dequeue"],
            failures: vec![],
            pr: PrState::Open,
            record: LandingState::Open,
        }
    );
}

/// The head merged with auto-merge still on, before the core read the PR.
/// There is nothing left to turn off.
#[tokio::test]
async fn a_head_that_merged_before_the_first_read_takes_no_other_call() {
    let after = taken_back_while(|gh| gh.before("arm_state", merge_the_head)).await;

    assert_eq!(
        after,
        TakenBack {
            calls: vec!["arm_state"],
            failures: vec![],
            pr: PrState::Merged,
            record: LandingState::Merged,
        }
    );
}

/// GitHub shows the entry only after the last read of the disarm. It is still
/// the one of the arm that ended (F6-J102).
#[tokio::test]
async fn an_entry_that_shows_after_the_disarm_is_taken_out_of_the_queue() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    set_queue(&gh, FakeQueue::Holds);
    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    queue_the_head(&gh, false);
    observe_and_record(&gh, &writer).await;
    recorded_nth(&db, &writer, 1, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;
    set_queue(&gh, FakeQueue::Runs);
    for _ in 0..3 {
        observe_and_record(&gh, &writer).await;
    }

    assert_eq!(gh.count("dequeue"), 1);
    assert_eq!(the_pr(&gh).state, PrState::Open);
    assert_ne!(landing_of(&writer).state, LandingState::QueueFailed);
}

/// A landing STOP starts after auto-merge went off to be turned on again, so
/// no arm follows. Then GitHub shows the entry of the first arm. The poller and
/// the effects are the core's own.
#[tokio::test]
async fn an_entry_that_shows_under_a_landing_stop_waits_outside_the_queue_and_merges_after_it() {
    let gh = Scripted::new();
    let db = passed_over(&gh).await;
    let writer = start_with(&db, standard_tier()).await;
    observe_and_record(&gh, &writer).await;
    assert_eq!(
        landing_of(&writer).disarm_requested.map(|d| d.reason),
        Some(DisarmReason::NotQueued)
    );
    landing_stop(&writer).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    recorded_nth(&db, &writer, 0, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;

    set_queue(&gh, FakeQueue::Holds);
    queue_the_head(&gh, false);
    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_SLOW);
    recorded_nth(&db, &writer, 1, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;
    set_queue(&gh, FakeQueue::Runs);
    let polls = gh.count("observe");
    until(&writer, |_| gh.count("observe") >= polls + 3).await;
    let under_the_stop = (the_pr(&gh).state, landing_of(&writer).state);
    landing_stop_ends(&writer).await;
    until_merged(&writer).await;

    assert_eq!(under_the_stop, (PrState::Open, LandingState::Green));
    assert_eq!(
        lander_events(&db).await,
        [
            "lander.arm_requested",
            "lander.armed",
            "disarm for NotQueued",
            "lander.disarmed",
            "disarm for NotArmed",
            "lander.disarmed",
            "lander.arm_requested",
            "lander.armed",
        ]
    );
    assert_eq!(writer.state().alerts, []);
}

async fn landing_stop(writer: &Writer) {
    let stop = StopSet {
        scope: StopScope::Landing,
        until: now() + Span::hours(1),
        reason: "release freeze".into(),
    };
    input(writer, EventBody::StopSet(stop)).await;
}

async fn landing_stop_ends(writer: &Writer) {
    let scope = StopScope::Landing;
    input(writer, EventBody::StopCleared(StopCleared { scope })).await;
}

/// The core armed the head, and a poll showed it in `state`. A landing STOP
/// starts, and GitHub could merge the head from then on. The STOP ends after
/// three polls. The poller and the effects are the core's own.
async fn stopped_in(db: &TestDb, gh: &Arc<Scripted>, writer: &Writer, state: LandingState) {
    until(writer, |s| s.landing(&pr()).unwrap().state == state).await;

    landing_stop(writer).await;
    recorded_once(db, writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    change_the_pr(gh, |pr| pr.kept_out = KeptOut::No);
    set_queue(gh, FakeQueue::Runs);
    let polls = gh.count("observe");
    until(writer, |_| gh.count("observe") >= polls + 3).await;
    let under_the_stop = (the_pr(gh).state, landing_of(writer).state);
    landing_stop_ends(writer).await;
    until_merged(writer).await;

    assert_eq!(under_the_stop, (PrState::Open, LandingState::Green));
    assert_eq!(
        lander_events(db).await,
        [
            "lander.arm_requested",
            "lander.armed",
            "disarm for LandingStop",
            "lander.disarmed",
            "lander.arm_requested",
            "lander.armed",
        ]
    );
    assert_eq!(writer.state().alerts, []);
}

#[tokio::test]
async fn an_armed_head_does_not_merge_under_a_landing_stop_and_merges_after_it() {
    let gh = Scripted::new();
    let db = armed_before_the_scan(&gh, Span::secs(1), MergeState::Clean).await;
    let writer = run_core(&db, &gh).await;

    stopped_in(&db, &gh, &writer, LandingState::Armed).await;

    assert_eq!(gh.count("dequeue"), 0);
}

#[tokio::test]
async fn a_queued_head_does_not_merge_under_a_landing_stop_and_merges_after_it() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.before("enable_auto_merge", |gh| set_queue(gh, FakeQueue::Holds));
    let (writer, _runner) = finish_and_arm(&db, &gh, serde_json::json!([])).await;

    stopped_in(&db, &gh, &writer, LandingState::Queued).await;

    assert_eq!(gh.count("dequeue"), 1);
}

fn a_person_takes_it_out(gh: &Scripted) {
    change_the_pr(gh, |pr| {
        pr.auto_merge = false;
        pr.queued = false;
        pr.queue_commit = None;
        pr.removals.push("manual".into());
    });
}

/// The core armed the head, and the queue holds it. Its runner of effects stopped.
async fn in_the_queue(db: &TestDb, gh: &Arc<Scripted>) -> Writer {
    gh.before("enable_auto_merge", |gh| set_queue(gh, FakeQueue::Holds));
    let (writer, runner) = finish(db, gh, serde_json::json!([]), None).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    input(&writer, observed_green(gh).await).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    observe_and_record(gh, &writer).await;
    assert_eq!(landing_of(&writer).state, LandingState::Queued);
    runner.abort();
    writer
}

/// A person takes the head out, and a landing STOP starts before a poll shows it.
/// The read-back of the STOP's disarm says that the core took nothing out, so the
/// head stays out after the STOP.
#[tokio::test]
async fn a_disarm_says_whether_the_core_took_the_head_out_of_the_queue() {
    let by_the_core: fn(&Scripted) = |_| {};
    let by_a_person_before: fn(&Scripted) = a_person_takes_it_out;
    // GitHub refuses the core's own call then.
    let by_a_person_before_the_call: fn(&Scripted) = |gh| {
        gh.before("dequeue", a_person_takes_it_out);
    };
    // The core gets no answer, and the next try finds no entry.
    let by_nobody_knows_whom: fn(&Scripted) = |gh| {
        gh.before("dequeue", a_person_takes_it_out);
        gh.fail("dequeue", GitHubError::Transport("timed out".into()));
    };
    // The first read shows the entry, and the one after auto-merge went off does not.
    let by_nobody_knows_whom_between_two_reads: fn(&Scripted) = |gh| {
        change_the_pr(gh, |pr| pr.auto_merge = true);
        gh.before("disable_auto_merge", a_person_takes_it_out);
    };
    // The first try fails after it took the entry out.
    let by_the_core_in_two_tries: fn(&Scripted) = |gh| {
        gh.before("disable_auto_merge", |gh| queue_the_head(gh, true));
        change_the_pr(gh, |pr| pr.auto_merge = true);
        gh.fail("disable_auto_merge", api_error());
    };
    for (who, entry, arms) in [
        (by_the_core, EntryAtDisarm::TakenOut, 2),
        (by_a_person_before, EntryAtDisarm::NotThere, 1),
        (by_a_person_before_the_call, EntryAtDisarm::NotThere, 1),
        (by_nobody_knows_whom, EntryAtDisarm::NotKnown, 1),
        (by_the_core_in_two_tries, EntryAtDisarm::TakenOut, 2),
        (
            by_nobody_knows_whom_between_two_reads,
            EntryAtDisarm::NotKnown,
            1,
        ),
    ] {
        let db = fc_testkit::test_db().await;
        let gh = Scripted::new();
        let writer = in_the_queue(&db, &gh).await;
        tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));

        who(&gh);
        landing_stop(&writer).await;
        let disarmed = recorded_nth(&db, &writer, 0, |b| {
            matches!(b, EventBody::LanderDisarmed(_))
        })
        .await;
        observe_and_record(&gh, &writer).await;
        landing_stop_ends(&writer).await;
        until(&writer, |state| state.outbox().is_empty()).await;

        let EventBody::LanderDisarmed(disarmed) = disarmed.body else {
            unreachable!();
        };
        assert_eq!(disarmed.entry, entry);
        assert_eq!(gh.count("enable_auto_merge"), arms, "{entry:?}");
        let kinds: Vec<AlertKind> = writer.state().alerts.iter().map(|a| a.kind).collect();
        let asked: &[AlertKind] = if arms == 1 {
            &[AlertKind::PrQueueFailed]
        } else {
            &[]
        };
        assert_eq!(kinds, asked, "{entry:?}");
    }
}

/// The earlier core stopped with the disarm open. It can have taken the head out.
#[tokio::test]
async fn a_disarm_after_a_restart_that_finds_no_entry_does_not_know_who_took_it_out() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = in_the_queue(&db, &gh).await;
    landing_stop(&writer).await;
    // GitHub shows the core's own call in the same way.
    a_person_takes_it_out(&gh);
    drop(writer);

    let writer = start_with(&db, standard_tier()).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let disarmed = recorded_nth(&db, &writer, 0, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;

    let disarm = LanderDisarm {
        pr: pr(),
        head_sha: TASK_HEAD.into(),
        reason: DisarmReason::LandingStop,
    };
    assert_eq!(disarmed.body, read_back(disarm, EntryAtDisarm::NotKnown));
}

/// GitHub begins to queue the head just as auto-merge goes off, so the entry
/// shows after the last read of the disarm. The next read of a landing is an
/// hour away here, and a queue can merge sooner than that (F6-J113).
#[tokio::test]
async fn an_entry_that_shows_after_the_disarm_of_a_landing_stop_is_out_before_the_next_poll() {
    let gh = Scripted::new();
    let db = armed_before_the_scan(&gh, Span::secs(1), MergeState::Clean).await;
    let writer = start_with(&db, standard_tier()).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let polls = gh.count("observe");
    let cadence = Cadence {
        fast: HOUR,
        slow: HOUR,
        late: LANDING_FAST,
    };
    tokio::spawn(poller::run(gh.clone(), writer.clone(), cadence));
    until(&writer, |_| gh.count("observe") > polls).await;

    landing_stop(&writer).await;
    recorded_nth(&db, &writer, 0, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;
    set_queue(&gh, FakeQueue::Holds);
    queue_the_head(&gh, false);
    recorded_nth(&db, &writer, 1, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;

    assert_eq!(gh.count("dequeue"), 1);
    assert_eq!(the_pr(&gh).state, PrState::Open);
}

/// The gaps between the first three reads after a disarm under a landing STOP,
/// with `remaining` left of the hourly budget.
async fn gaps_after_a_disarm(remaining: u32) -> Vec<u128> {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;
    runner.abort();
    landing_stop(&writer).await;
    let disarmed = read_back(
        LanderDisarm {
            pr: pr(),
            head_sha: TASK_HEAD.into(),
            reason: DisarmReason::LandingStop,
        },
        EntryAtDisarm::TakenOut,
    );
    input(&writer, disarmed).await;
    *gh.remaining.lock().unwrap() = remaining;
    tokio::time::pause();
    let cadence = Cadence {
        fast: HOUR,
        slow: SLOW,
        late: FAST,
    };
    tokio::spawn(poller::run(gh.clone(), writer.clone(), cadence));
    until(&writer, |_| gh.count("observe") >= 3).await;
    gh.gap_secs("observe")[..2].to_vec()
}

#[tokio::test]
async fn a_repo_is_read_more_often_after_a_disarm_until_the_budget_runs_low() {
    assert_eq!(gaps_after_a_disarm(1_000).await, [1, 1]);
}

#[tokio::test]
async fn a_low_budget_ends_the_reads_after_a_disarm() {
    assert_eq!(gaps_after_a_disarm(999).await, [10, 10]);
}

/// A read that still shows auto-merge on is older than the call that turned
/// it off. So it may miss the queue entry as well.
#[tokio::test]
async fn a_read_from_before_auto_merge_went_off_does_not_end_the_disarm() {
    let after = taken_back_while(|gh| {
        gh.before("disable_auto_merge", |gh| {
            queue_the_head(gh, true);
            *gh.stale.lock().unwrap() = Some(ArmState {
                head_sha: PUSHED_HEAD.into(),
                auto_merge: true,
                queued: false,
                merge_commit: None,
                closed: false,
                reopened_at: None,
            });
        });
    })
    .await;

    assert_eq!(
        after,
        TakenBack {
            calls: vec![
                "arm_state",
                "disable_auto_merge",
                "arm_state",
                "arm_state",
                "dequeue"
            ],
            failures: vec![
                "GitHub answered 200: auto-merge is still on after the call that turns it off"
                    .into()
            ],
            pr: PrState::Open,
            record: LandingState::Open,
        }
    );
}

/// Auto-merge that does not go off is no reason to leave the entry: out of the
/// queue, the head has to pass its checks there again.
#[tokio::test]
async fn an_entry_is_taken_out_also_when_auto_merge_does_not_go_off() {
    let after = taken_back_while(|gh| {
        gh.fail("disable_auto_merge", not_found());
        gh.before("disable_auto_merge", |gh| queue_the_head(gh, true));
    })
    .await;

    assert_eq!(
        after,
        TakenBack {
            calls: vec![
                "arm_state",
                "disable_auto_merge",
                "arm_state",
                "dequeue",
                "arm_state",
                "disable_auto_merge",
                "arm_state"
            ],
            failures: vec![r#"GitHub answered 404: {"message":"Not Found"}"#.into()],
            pr: PrState::Open,
            record: LandingState::Open,
        }
    );
}

/// The merge comes before the disarm is over. No call fails for good, and the
/// next poll records the merge.
#[tokio::test]
async fn a_pr_that_merges_during_the_disarm_ends_it_and_is_recorded_as_merged() {
    let before_the_off = taken_back_while(|gh| {
        gh.before("disable_auto_merge", merge_the_head);
    })
    .await;
    let before_the_dequeue = taken_back_while(|gh| {
        gh.before("disable_auto_merge", |gh| queue_the_head(gh, true));
        gh.before("dequeue", merge_the_head);
    })
    .await;

    assert_eq!(
        before_the_off,
        TakenBack {
            calls: vec!["arm_state", "disable_auto_merge", "arm_state"],
            failures: vec![],
            pr: PrState::Merged,
            record: LandingState::Merged,
        }
    );
    // GitHub refuses to take out what is not in the queue. The next try reads
    // that there is nothing left to do.
    assert_eq!(
        before_the_dequeue,
        TakenBack {
            calls: vec![
                "arm_state",
                "disable_auto_merge",
                "arm_state",
                "dequeue",
                "arm_state"
            ],
            failures: vec!["GitHub answered 422: PR #1 is not in the merge queue".into()],
            pr: PrState::Merged,
            record: LandingState::Merged,
        }
    );
}

/// The disarm fails until its alert stands. Then somebody merges the PR past
/// the queue, and GitHub shows auto-merge on for good.
#[tokio::test]
async fn a_merge_past_the_queue_ends_an_owed_disarm_and_its_alert_with_auto_merge_still_on() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 1_000).await;
    for _ in 0..60 {
        gh.fail("disable_auto_merge", not_found());
    }
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    input(&writer, EventBody::GhPrObserved(snapshot.prs[0].clone())).await;
    until(&writer, |state| !effect_alerts(state).is_empty()).await;
    let alerts: Vec<AlertKind> = effect_alerts(&writer.state())
        .iter()
        .map(|alert| alert.kind)
        .collect();

    gh.fake.merge(&pr(), PUSHED_HEAD).await.unwrap();
    let (reads, calls) = (gh.count("arm_state"), gh.count("disable_auto_merge"));
    poll_until(|| {
        landing_of(&writer).disarm_requested.is_none() || gh.count("arm_state") >= reads + 6
    })
    .await;
    let on_github = the_pr(&gh);
    observe_and_record(&gh, &writer).await;

    assert_eq!(alerts, [AlertKind::DisarmFailing]);
    assert_eq!(
        (on_github.state, on_github.auto_merge),
        (PrState::Merged, true)
    );
    let record = landing_of(&writer);
    assert_eq!(
        (record.disarm_requested, record.state),
        (None, LandingState::Merged)
    );
    assert_eq!(effect_alerts(&writer.state()), []);
    // A try that was running at the merge may still make its call.
    assert!(gh.count("disable_auto_merge") <= calls + 1);
}

/// The core stops after auto-merge went off, and GitHub shows the entry before
/// it starts again.
#[tokio::test]
async fn a_disarm_that_a_restart_cut_in_two_is_finished_by_the_next_core() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = armed_then_pushed_with_runner(&db, &gh, 10).await;
    set_queue(&gh, FakeQueue::Holds);
    let before = gh.calls().len();
    gh.before("disable_auto_merge", |gh| gh.hang(HOUR));
    observe_and_record(&gh, &writer).await;
    poll_until(|| gh.calls().len() == before + 3 || landing_of(&writer).disarm_requested.is_none())
        .await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    let at_the_stop = (
        the_pr(&gh).auto_merge,
        landing_of(&writer).disarm_requested.is_some(),
    );

    gh.answer_again();
    queue_the_head(&gh, false);
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    assert_eq!(at_the_stop, (false, true));
    assert_eq!(
        gh.calls()[before..],
        [
            "arm_state",
            "disable_auto_merge",
            "arm_state",
            "arm_state",
            "dequeue"
        ]
    );
    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.queued, after.auto_merge),
        (PrState::Open, false, false)
    );
    assert_eq!(failures(&db).await, []);
}

/// The arm reads first as well, and here GitHub merges the head before the
/// call. The refusal is no lasting failure: the next read shows the merge.
#[tokio::test]
async fn a_pr_that_merges_between_the_read_and_the_arm_is_recorded_as_merged() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    let green = observed_green(&gh).await;
    let before = gh.calls().len();
    gh.before("enable_auto_merge", merge_the_head);

    input(&writer, green).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    observe_and_record(&gh, &writer).await;

    assert_eq!(
        gh.calls()[before..],
        ["arm_state", "enable_auto_merge", "arm_state"]
    );
    assert_eq!(landing_of(&writer).state, LandingState::Merged);
}

#[tokio::test]
async fn a_lost_answer_to_the_disarm_is_read_back_and_not_disabled_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.lose("disable_auto_merge");
    let writer = armed_then_pushed(&db, &gh, 3).await;

    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    assert_eq!(
        (gh.count("disable_auto_merge"), the_pr(&gh).auto_merge),
        (1, false)
    );
    assert_eq!(
        landing_of(&writer).auto_merge,
        fc_domain::state::AutoMerge::Off
    );
}

/// A PR GitHub cannot read says nothing of its auto-merge. The poller read
/// the pushed head, and GitHub loses the PR before the runner's own read:
/// the disarm does nothing and records nothing until the PR reads again.
#[tokio::test]
async fn a_disarm_waits_while_its_pr_cannot_be_read_and_the_pushed_head_does_not_merge() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    make_unreadable(
        &gh,
        Some("Could not resolve to a PullRequest with the number of 1."),
    );
    let reads = gh.count("arm_state");
    let disarm = LanderDisarm {
        pr: pr(),
        head_sha: PUSHED_HEAD.into(),
        reason: DisarmReason::HeadMoved,
    };

    tokio::time::pause();
    let pushed = PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    };
    input(&writer, EventBody::GhPrObserved(pushed)).await;
    // The runner's second read shows that its first one ended, and how.
    poll_until(|| {
        gh.count("arm_state") >= reads + 2 || landing_of(&writer).disarm_requested.is_none()
    })
    .await;
    let waiting = landing_of(&writer);
    let on_github = the_pr(&gh);
    make_unreadable(&gh, None);
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    let reads_to_disarm = gh.count("arm_state") - reads;
    // CI reports on the pushed head at its tenth observation, and GitHub
    // would merge it then if auto-merge were still on. The core records none
    // of these steps, so no second disarm can turn it off in time.
    for _ in 0..12 {
        gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    }
    observe_and_record(&gh, &writer).await;

    assert_eq!(
        (waiting.auto_merge, waiting.disarm_requested),
        (
            fc_domain::state::AutoMerge::Armed {
                head: TASK_HEAD.into()
            },
            Some(disarm.clone())
        )
    );
    assert_eq!(
        (on_github.state, on_github.auto_merge),
        (PrState::Open, true)
    );
    // Two reads found the PR unreadable. The third read it, and the fourth
    // showed auto-merge off.
    assert_eq!(
        (
            reads_to_disarm,
            gh.count("disable_auto_merge"),
            gh.count("dequeue")
        ),
        (4, 1, 0)
    );
    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.auto_merge, after.head_sha.as_str()),
        (PrState::Open, false, PUSHED_HEAD)
    );
    assert_eq!(
        recorded(&db, |b| matches!(b, EventBody::LanderDisarmed(_)))
            .await
            .into_iter()
            .map(|e| e.body)
            .collect::<Vec<_>>(),
        vec![read_back(disarm, EntryAtDisarm::NotThere)]
    );
    let record = landing_of(&writer);
    assert_eq!(
        (
            record.auto_merge,
            record.state,
            record.refusal.map(|r| r.rule)
        ),
        (
            fc_domain::state::AutoMerge::Off,
            LandingState::Refused,
            Some(PrecheckRule::P1)
        )
    );
}

const HOUR: Duration = Duration::from_hours(1);

/// One poll of the repo: a poller polls at once when it starts, and at this
/// cadence not again within a test. Returns the kind of what the poll
/// recorded first: `gh.rules_observed` for other required checks,
/// `gh.pr_observed` for news of the PR, `gh.poll` for none. The first poll of
/// a core is over when this returns.
async fn poll_once(db: &TestDb, gh: &Arc<Scripted>, writer: &Writer) -> &'static str {
    let of_a_poll = |b: &EventBody| {
        matches!(
            b,
            EventBody::GhPoll(_) | EventBody::GhPrObserved(_) | EventBody::GhRulesObserved(_)
        )
    };
    let before = recorded(db, of_a_poll).await.len();
    spawn_poller_with(gh, writer, HOUR, HOUR);
    let first = recorded_nth(db, writer, before, of_a_poll).await;
    first_poll_is_over(writer).await;
    first.body.type_name()
}

/// Until the first poll since the start of the core is over. It records a
/// `gh.poll` after its news (F6-J177), which a test that goes on at the news
/// would take for the next poll.
async fn first_poll_is_over(writer: &Writer) {
    until(writer, |state| {
        let last = state.repos[&repo()].last_poll.as_ref();
        state.is_since_start(last.map(|poll| poll.polled_at))
    })
    .await;
}

/// The last two observations of PR 1 that the core recorded, without their times.
async fn last_two_observations(db: &TestDb) -> (PrObserved, PrObserved) {
    let seen = observations_of(db, 1).await;
    (seen[seen.len() - 2].clone(), seen[seen.len() - 1].clone())
}

/// The core's disarm moved its belief to "off" with no observation, and
/// the last recorded observation still said "on". A poll that found
/// auto-merge on again was equal to that one and was skipped, so the core
/// held it off while GitHub could merge the pushed head.
#[tokio::test]
async fn auto_merge_turned_on_again_before_the_next_poll_is_seen_and_turned_off() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    let pushed = poll_once(&db, &gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    let disarmed = (the_pr(&gh).auto_merge, landing_of(&writer).auto_merge);

    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().prs[0].auto_merge = true)
        .unwrap();
    let on_again = poll_once(&db, &gh, &writer).await;
    assert_eq!((pushed, on_again), ("gh.pr_observed", "gh.pr_observed"));
    // GitHub's flag goes off a moment before the core records the read-back
    // that this test reads.
    recorded_nth(&db, &writer, 1, |b| {
        matches!(b, EventBody::LanderDisarmed(_))
    })
    .await;

    assert_eq!(disarmed, (false, fc_domain::state::AutoMerge::Off));
    let (before, after) = last_two_observations(&db).await;
    assert_eq!((before.auto_merge, &before), (true, &after));
    let reasons: Vec<DisarmReason> = recorded(&db, |b| matches!(b, EventBody::LanderDisarmed(_)))
        .await
        .into_iter()
        .filter_map(|e| {
            let EventBody::LanderDisarmed(disarm) = e.body else {
                return None;
            };
            Some(disarm.disarm.reason)
        })
        .collect();
    assert_eq!(reasons, [DisarmReason::HeadMoved, DisarmReason::NotArmed]);
    let after = the_pr(&gh);
    assert_eq!((after.state, after.auto_merge), (PrState::Open, false));
}

/// Issue 82, through the poller and the effect runner. The arm was requested
/// and the PR was closed before anything carried it out. The request outlived
/// the close, so the runner armed the PR when somebody opened it again, for a
/// task that no longer had it. Here GitHub has auto-merge on by then, as if
/// the arm had been on its way.
#[tokio::test]
async fn a_pr_closed_before_its_arm_and_opened_again_is_disarmed_and_not_armed() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    runner.abort();
    runner.await.unwrap_err();
    let in_the_fake = |change: fn(&mut fc_github::FakePr)| {
        gh.fake
            .with_world(|world| {
                let repo = world.repos.get_mut(&repo()).unwrap();
                // Without a merge queue the PR stays open with auto-merge on.
                if let Some(ruleset) = &mut repo.ruleset {
                    ruleset.merge_queue = false;
                }
                change(&mut repo.prs[0]);
            })
            .unwrap();
    };
    // T-1 stays in the queue once its PR is closed.
    let stop = StopSet {
        scope: StopScope::Hard,
        until: Timestamp(now().0 + 3_600_000),
        reason: "maintenance".into(),
    };
    input(&writer, EventBody::StopSet(stop)).await;
    input(&writer, observed_green(&gh).await).await;
    let requested = landing_of(&writer).arm_requested;

    in_the_fake(|pr| pr.state = PrState::Closed);
    let closed = poll_once(&db, &gh, &writer).await;
    let unlinked = writer.state().tasks[&TaskId(1)].prs.clone();
    in_the_fake(|pr| {
        pr.state = PrState::Open;
        pr.auto_merge = true;
    });
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let reopened = poll_once(&db, &gh, &writer).await;
    let is_read_back =
        |b: &EventBody| matches!(b, EventBody::LanderArmed(_) | EventBody::LanderDisarmed(_));
    let first = recorded_nth(&db, &writer, 0, is_read_back).await;

    assert!(requested, "the arm was requested before the close");
    assert_eq!((closed, reopened), ("gh.pr_observed", "gh.pr_observed"));
    assert_eq!(unlinked, []);
    assert_eq!(
        first.body,
        read_back(
            LanderDisarm {
                pr: pr(),
                head_sha: TASK_HEAD.into(),
                reason: DisarmReason::NotArmed,
            },
            EntryAtDisarm::NotThere
        )
    );
    let refused = recorded(&db, |b| matches!(b, EventBody::LanderPrecheckRefused(_))).await;
    let rules: Vec<PrecheckRule> = refused
        .into_iter()
        .filter_map(|e| {
            let EventBody::LanderPrecheckRefused(refusal) = e.body else {
                return None;
            };
            Some(refusal.rule)
        })
        .collect();
    assert_eq!(rules, [PrecheckRule::P4]);
    assert_eq!(
        recorded(&db, is_read_back).await.len(),
        1,
        "one disarm and no arm"
    );
    assert_eq!(gh.count("enable_auto_merge"), 0);
    assert_eq!(
        (the_pr(&gh).state, the_pr(&gh).auto_merge),
        (PrState::Open, false)
    );
}

/// The other way round: the core's arm moved its belief to "on", and the
/// last recorded observation still said "off". GitHub dropped the auto-merge
/// before the next poll, whose answer was equal to that one and was skipped,
/// so the PR stayed `armed` for good and never merged.
#[tokio::test]
async fn auto_merge_that_github_dropped_before_the_next_poll_is_seen_and_armed_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    // Without a merge queue the armed PR stays open, as in the test of the
    // lost arm above.
    gh.fake
        .with_world(|world| {
            if let Some(ruleset) = &mut world.repos.get_mut(&repo()).unwrap().ruleset {
                ruleset.merge_queue = false;
            }
        })
        .unwrap();
    writer
        .submit(NewEvent::new(Actor::Core, observed_green(&gh).await))
        .await
        .unwrap();
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    let armed = (the_pr(&gh).auto_merge, landing_of(&writer).state);

    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().prs[0].auto_merge = false)
        .unwrap();
    let dropped = poll_once(&db, &gh, &writer).await;
    assert_eq!(dropped, "gh.pr_observed");
    until(&writer, |_| gh.count("enable_auto_merge") == 2).await;

    assert_eq!(armed, (true, LandingState::Armed));
    let (before, after) = last_two_observations(&db).await;
    assert_eq!((before.auto_merge, &before), (false, &after));
    assert!(the_pr(&gh).auto_merge, "armed again");
}

/// The runner makes one call at a time, and it took the due effects in the
/// order of the outbox, where a disarm comes last. Every effect that was due
/// with the disarm was tried before it, while auto-merge stayed on.
#[tokio::test]
async fn a_due_disarm_is_tried_before_every_other_due_effect() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = armed_then_pushed_with_runner(&db, &gh, 10).await;
    // A runner that starts anew finds everything below due at once.
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    for other in ["acme/gears", "acme/sprockets"] {
        enrol_repo(&writer, RepoName(other.into())).await;
        gh.fail("apply_settings", api_error());
    }
    observe_and_record(&gh, &writer).await;
    let before = gh.calls().len();

    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    poll_until(|| gh.calls().len() >= before + 5).await;

    assert_eq!(
        gh.calls()[before..before + 5],
        [
            "arm_state",
            "disable_auto_merge",
            "arm_state",
            "apply_settings",
            "apply_settings"
        ]
    );
    assert!(!the_pr(&gh).auto_merge);
}

/// Disarms went before every other effect each time they were due. Two
/// disarms that each took the 30 s of a call's timeout to fail were due
/// again in turn, and no other effect ran at all.
#[tokio::test]
async fn disarms_that_fail_slowly_leave_every_other_effect_its_turn() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    let second = add_task(&writer, 2).await;
    report_finish(&writer, &gh, second, 2, serde_json::json!([])).await;
    let second_pr = PrRef {
        repo: repo(),
        number: 2,
    };
    until(&writer, |state| state.landing(&second_pr).is_some()).await;
    until(&writer, |state| {
        !state.outbox().iter().any(|intent| {
            matches!(
                intent,
                fc_domain::Intent::MintToken { .. }
                    | fc_domain::Intent::RevokeToken { .. }
                    | fc_domain::Intent::OpenPr { .. }
            )
        })
    })
    .await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    // Someone turned auto-merge on for both PRs: each gets a disarm. Two
    // more repos are enrolled, so two other effects are due as well.
    gh.fake
        .with_world(|world| {
            for pr in &mut world.repos.get_mut(&repo()).unwrap().prs {
                pr.auto_merge = true;
            }
        })
        .unwrap();
    let snapshot = gh.fake.observe(&repo(), "main", &[1, 2]).await.unwrap();
    for seen in snapshot.prs {
        input(&writer, EventBody::GhPrObserved(seen)).await;
    }
    for other in ["acme/gears", "acme/sprockets"] {
        enrol_repo(&writer, RepoName(other.into())).await;
    }
    gh.hang(Duration::from_secs(30));
    let before = gh.calls().len();
    let read_before = gh.arm_reads.lock().unwrap().len();

    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    poll_until(|| gh.calls().len() >= before + 7).await;

    // Each disarm is tried once before anything else. From then on one other
    // effect goes between two disarms, and the disarms take turns.
    assert_eq!(
        gh.calls()[before..before + 7],
        [
            "arm_state",
            "arm_state",
            "apply_settings",
            "arm_state",
            "apply_settings",
            "arm_state",
            "apply_settings"
        ]
    );
    assert_eq!(
        gh.arm_reads.lock().unwrap()[read_before..read_before + 4],
        [1, 2, 1, 2]
    );
    // So the first other effect ran after one try of each disarm.
    assert_eq!(gh.secs_from(before)[..7], [0, 30, 60, 90, 120, 150, 180]);
}

/// The runner took the due effects in the order of the outbox. Eight calls
/// that each hang for 30 s take longer than the waits between their tries,
/// so the first ones were due again and the last ones never ran.
#[tokio::test]
async fn effects_that_fail_slowly_all_have_their_turn() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    let repos: Vec<RepoName> = (1..=8)
        .map(|n| RepoName(format!("acme/widgets-{n}")))
        .collect();
    for repo in &repos {
        enrol_repo(&writer, repo.clone()).await;
    }
    gh.hang(Duration::from_secs(30));
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    poll_until(|| gh.count("apply_settings") >= 16).await;

    let configured = gh.configured.lock().unwrap().clone();
    assert_eq!(configured[..16], [repos.clone(), repos].concat());
    assert_eq!(gh.secs_from(0)[7], 210);
}

/// The waits between the runner's reads of the PR for its disarm, in whole
/// seconds. The read before them was for the arm.
fn disarm_read_gaps(gh: &Scripted) -> Vec<u128> {
    gh.gap_secs("arm_state")[1..].to_vec()
}

/// A disarm waited like any failed effect, doubling to five minutes. When
/// GitHub answered again after an outage, the disarm was up to five minutes
/// away, auto-merge was still on, and the pushed head merged. No poll
/// brought it back: the first good poll had nothing new to record.
#[tokio::test]
async fn a_disarm_is_never_more_than_thirty_seconds_away_while_github_fails() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    for _ in 0..7 {
        gh.fail("arm_state", api_error());
    }
    // A rate limit is the one wait that outlasts the cap. Its end is a time
    // on the real clock, which runs on while the paused one jumps.
    let since = std::time::Instant::now();
    gh.fail("arm_state", rate_limited(Timestamp(now().0 + 120_000)));
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let pushed = PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    };
    input(&writer, EventBody::GhPrObserved(pushed)).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    let took = u128::from(since.elapsed().as_secs()) + 1;
    let gaps = disarm_read_gaps(&gh);
    assert_eq!(gaps[..7], [1, 2, 4, 8, 16, 30, 30], "{gaps:?}");
    // The last read is the one after auto-merge went off.
    assert!(
        gaps.len() == 9 && gaps[7] + took >= 120 && gaps[7] <= 120 && gaps[8] == 0,
        "{gaps:?} in {took} s"
    );
    let after = the_pr(&gh);
    assert_eq!(
        (
            gh.count("disable_auto_merge"),
            after.state,
            after.auto_merge
        ),
        (1, PrState::Open, false)
    );
}

/// The same cap while the PR alone cannot be read: after minutes of it, the
/// disarm follows the first read within thirty seconds.
#[tokio::test]
async fn a_disarm_is_never_more_than_thirty_seconds_away_while_its_pr_is_unreadable() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 10).await;
    set_queue(&gh, FakeQueue::Holds);
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    make_unreadable(
        &gh,
        Some("Could not resolve to a PullRequest with the number of 1."),
    );
    let reads = gh.count("arm_state");
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let pushed = PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    };
    input(&writer, EventBody::GhPrObserved(pushed)).await;
    // Ten failed reads are more than six minutes at the cap.
    poll_until(|| gh.count("arm_state") >= reads + 10).await;
    let while_unreadable = (gh.count("disable_auto_merge"), the_pr(&gh).auto_merge);
    make_unreadable(&gh, None);
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    let gaps = disarm_read_gaps(&gh);
    assert_eq!(gaps[..7], [1, 2, 4, 8, 16, 30, 30], "{gaps:?}");
    assert_eq!(gaps.iter().max(), Some(&30), "{gaps:?}");
    assert_eq!(while_unreadable, (0, true));
    set_queue(&gh, FakeQueue::Runs);
    observe_and_record(&gh, &writer).await;
    let after = the_pr(&gh);
    assert_eq!(
        (
            gh.count("disable_auto_merge"),
            after.state,
            after.auto_merge
        ),
        (1, PrState::Open, false)
    );
}

#[tokio::test]
async fn a_pr_the_queue_already_holds_is_not_armed_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    gh.fake
        .with_world(|world| {
            if let Some(ruleset) = &mut world.repos.get_mut(&repo()).unwrap().ruleset {
                ruleset.merge_queue = false;
            }
        })
        .unwrap();
    let green = observed_green(&gh).await;
    // By the runner's read before the arm, a queue has taken the PR: GitHub
    // reports a queue entry and no auto-merge request.
    gh.fake
        .with_world(|world| {
            let pr = &mut world.repos.get_mut(&repo()).unwrap().prs[0];
            pr.queued = true;
            pr.auto_merge = false;
        })
        .unwrap();
    writer
        .submit(NewEvent::new(Actor::Core, green))
        .await
        .unwrap();
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    assert_eq!(gh.count("enable_auto_merge"), 0);
}

#[tokio::test]
async fn an_unchanged_red_pr_is_recorded_once() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.fake
        .with_world(|world| {
            world.repos.get_mut(&repo()).unwrap().ci = fc_github::CiScript {
                checks: vec![("ci".into(), Conclusion::Failure)],
                polls: 1,
            };
        })
        .unwrap();
    let fast = Duration::from_millis(50);
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), Some((fast, fast))).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    let opened_at = gh.count("observe");
    until(&writer, |_| gh.count("observe") >= opened_at + 6).await;
    let seen = recorded(&db, |b| matches!(b, EventBody::GhPrObserved(_))).await;
    let checks: Vec<Vec<Conclusion>> = seen
        .iter()
        .filter_map(|e| {
            let EventBody::GhPrObserved(seen) = &e.body else {
                return None;
            };
            Some(seen.checks.iter().filter_map(|c| c.conclusion).collect())
        })
        .collect();
    // The first poll may see the checks still running; the red result
    // seen on every poll after it is recorded once.
    let red = checks
        .iter()
        .filter(|c| **c == [Conclusion::Failure])
        .count();
    assert_eq!(
        (red, checks.last()),
        (1, Some(&vec![Conclusion::Failure])),
        "{checks:?}"
    );
}

/// `ci` ran on the integration branch, and fails on every pull request.
fn ci_ran_on_main(gh: &Scripted, run_id: u64, conclusion: Conclusion) {
    let run = BranchRunObserved {
        repo: repo(),
        branch: "main".into(),
        head_sha: MAIN_HEAD.into(),
        workflow: "ci".into(),
        conclusion,
        run_id,
    };
    gh.fake
        .with_world(|world| {
            let repo = world.repos.get_mut(&repo()).unwrap();
            repo.branch_runs = vec![run];
            repo.ci = fc_github::CiScript {
                checks: vec![("ci".into(), Conclusion::Failure)],
                polls: 0,
            };
        })
        .unwrap();
}

/// The first poll of `writer`, the core number `nth` on the log. Returns the
/// kinds of what it recorded, and how many tasks there are after it.
async fn first_poll(
    db: &TestDb,
    gh: &Arc<Scripted>,
    writer: &Writer,
    nth: usize,
) -> (Vec<&'static str>, usize) {
    let is_poll = |b: &EventBody| matches!(b, EventBody::GhPoll(_));
    let of_a_poll = |b: &EventBody| {
        let seen = matches!(
            b,
            EventBody::GhPrObserved(_) | EventBody::GhBranchRunObserved(_)
        );
        seen || is_poll(b)
    };
    let known = recorded(db, of_a_poll).await.len();
    spawn_poller_with(gh, writer, HOUR, HOUR);
    recorded_nth(db, writer, nth, is_poll).await;
    let events = recorded(db, of_a_poll).await.into_iter().skip(known);
    let kinds = events.map(|event| event.body.type_name()).collect();
    (kinds, writer.state().tasks.len())
}

/// No repair starts for a fault of the integration branch, also when one poll
/// shows both. After a restart the news of that branch says nothing about the
/// pull request, and the repair starts in the same poll all the same.
#[tokio::test]
async fn the_first_poll_of_a_core_shows_the_branch_before_a_red_pr_and_lets_an_unchanged_one_go_on()
{
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    ci_ran_on_main(&gh, 5, Conclusion::Failure);
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;

    let both_are_red = first_poll(&db, &gh, &writer, 0).await;
    runner.abort();
    ci_ran_on_main(&gh, 6, Conclusion::Success);
    let restarted = start_with(&db, standard_tier()).await;
    let the_branch_passes = first_poll(&db, &gh, &restarted, 1).await;

    let run = "gh.branch_run_observed";
    assert_eq!(both_are_red, (vec![run, "gh.pr_observed", "gh.poll"], 1));
    assert_eq!(the_branch_passes, (vec![run, "gh.poll"], 2));
    assert_eq!(landing_of(&restarted).state, LandingState::Red);
}

/// What waits for the first new run after a merge finds the later one, also when
/// one poll shows both (F6-J165).
#[tokio::test]
async fn a_poll_shows_a_merge_before_a_later_run_on_the_integration_branch() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    ci_ran_on_main(&gh, 5, Conclusion::Success);
    merge_the_head(&gh);

    let (kinds, _) = first_poll(&db, &gh, &writer, 0).await;

    assert_eq!(
        kinds,
        ["gh.pr_observed", "gh.branch_run_observed", "gh.poll"]
    );
}

/// What GitHub says of PR 1 while it cannot resolve it, or `None` to let
/// it be read again.
fn make_unreadable(gh: &Scripted, reason: Option<&str>) {
    gh.fake
        .with_world(|world| {
            world.repos.get_mut(&repo()).unwrap().prs[0].unreadable = reason.map(str::to_owned);
        })
        .unwrap();
}

fn is_done(state: &fc_domain::State, task: u64) -> bool {
    matches!(state.tasks[&TaskId(task)].state, TaskState::Done { .. })
}

/// The observations of `number` the poller recorded, without their times.
async fn observations_of(db: &TestDb, number: u64) -> Vec<PrObserved> {
    recorded(db, |_| true)
        .await
        .into_iter()
        .filter_map(|e| {
            let EventBody::GhPrObserved(seen) = e.body else {
                return None;
            };
            Some(PrObserved {
                observed_at: Timestamp(0),
                ..seen
            })
        })
        .filter(|seen| seen.pr == number)
        .collect()
}

fn alert_kinds(state: &fc_domain::State) -> Vec<AlertKind> {
    state.alerts.iter().map(|alert| alert.kind).collect()
}

/// One PR that GitHub could not resolve once failed every poll of its repo,
/// so no PR of the repo was observed and none landed (F6-J17).
#[tokio::test]
async fn a_pr_that_cannot_be_read_alerts_alone_while_another_pr_of_the_repo_lands() {
    let gone = "Could not resolve to a PullRequest with the number of 1.";
    let unreadable = Alert {
        kind: AlertKind::PrUnreadable,
        subject: Subject::Pr { pr: pr() },
        detail: gone.into(),
    };
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;
    // A draft is refused by the pre-check, so PR 1 waits with one unchanged
    // observation. The alert of that refusal stands to the end.
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().prs[0].draft = true)
        .unwrap();
    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_FAST);
    until(&writer, |state| {
        state.landing(&pr()).unwrap().state == LandingState::Refused
    })
    .await;
    let read_before = observations_of(&db, 1).await;

    make_unreadable(&gh, Some(gone));
    until(&writer, |state| state.alerts.contains(&unreadable)).await;
    // GitHub words the failure anew on a later poll: the alert keeps its
    // first reason and does not end and start again.
    make_unreadable(
        &gh,
        Some("Something went wrong while executing your query."),
    );
    let second = add_task(&writer, 2).await;
    report_finish(&writer, &gh, second, 2, serde_json::json!([])).await;
    until(&writer, |state| is_done(state, 2)).await;
    let while_unreadable = writer.state();
    let failures = recorded(&db, |b| matches!(b, EventBody::GhPrUnreadable(_))).await;
    make_unreadable(&gh, None);
    until(&writer, |state| {
        alert_kinds(state) == [AlertKind::PrRefused]
    })
    .await;

    assert_eq!(
        alert_kinds(&while_unreadable),
        [AlertKind::PrRefused, AlertKind::PrUnreadable]
    );
    assert_eq!(while_unreadable.alerts[1], unreadable);
    assert_eq!(gh.fake.world().unwrap().repos[&repo()].merged, [2]);
    // Every poll since found the PR unreadable, the later ones for another
    // reason; the failure is recorded once.
    assert_eq!(
        failures.into_iter().map(|e| e.body).collect::<Vec<_>>(),
        vec![EventBody::GhPrUnreadable(PrUnreadable {
            repo: repo(),
            pr: 1,
            reason: gone.into(),
        })]
    );
    // The PR reads again as it read before: that observation is recorded
    // all the same, and ends the alert.
    let read_after = observations_of(&db, 1).await;
    assert_eq!(
        read_after,
        [
            read_before.clone(),
            vec![read_before[read_before.len() - 1].clone()]
        ]
        .concat()
    );
    assert_eq!(
        recorded(&db, |b| matches!(b, EventBody::AlertCleared(_)))
            .await
            .into_iter()
            .map(|e| e.body)
            .collect::<Vec<_>>(),
        vec![EventBody::AlertCleared(unreadable)]
    );
}

fn not_found() -> GitHubError {
    GitHubError::Api {
        status: 404,
        message: r#"{"message":"Not Found"}"#.into(),
    }
}

fn effect_alerts(state: &fc_domain::State) -> Vec<Alert> {
    state
        .alerts
        .iter()
        .filter(|a| matches!(a.kind, AlertKind::EffectFailing | AlertKind::DisarmFailing))
        .cloned()
        .collect()
}

async fn failures(db: &TestDb) -> Vec<(u32, u32)> {
    recorded(db, |b| matches!(b, EventBody::EffectFailed(_)))
        .await
        .into_iter()
        .filter_map(|e| {
            if let EventBody::EffectFailed(e) = e.body {
                Some((e.refusals, e.failing_s))
            } else {
                None
            }
        })
        .collect()
}

/// When the one effect that was given up was, as its alert says it.
async fn given_up_at(db: &TestDb) -> i64 {
    let given_up = recorded(db, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    assert_eq!(given_up.len(), 1);
    given_up[0].recorded_at.0
}

/// Issues 6 and 43. The settings of a repo the token cannot see were tried
/// for ever, and only a line on stderr said so.
#[tokio::test]
async fn an_effect_github_refuses_for_good_is_recorded_alerts_and_stops_until_a_restart() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    for _ in 0..13 {
        gh.fail("apply_settings", not_found());
    }
    enrol(&writer).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    let gaps = gh.gap_secs("apply_settings");
    let recorded_failures = failures(&db).await;
    // The wait shows that no try follows, so there is no condition to poll
    // for. It passes at once on the paused clock.
    tokio::time::sleep(Duration::from_hours(24)).await;
    let a_day_later = gh.count("apply_settings");
    let alerts = effect_alerts(&writer.state());

    // The core stops and starts. It tries once more, GitHub still refuses,
    // and then the repo is there.
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    drop(writer);
    tokio::time::resume();
    let writer = start(&db).await;
    let on_restart = effect_alerts(&writer.state());
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, settings_applied).await;

    assert_eq!(gaps, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
    let since_first = [0, 1, 3, 7, 15, 31, 63, 127, 255, 511, 811, 1_111];
    assert_eq!(
        recorded_failures
            .iter()
            .map(|(n, _)| *n)
            .collect::<Vec<_>>(),
        (1..=12).collect::<Vec<_>>()
    );
    assert!(
        recorded_failures
            .iter()
            .zip(since_first)
            .all(|((_, s), at)| s.abs_diff(at) <= 1),
        "{recorded_failures:?}"
    );
    assert_eq!(a_day_later, 12);
    let alert = Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Repo { repo: repo() },
        detail: format!(
            "apply the repo settings (given up at {}; `core effect retry --reason <text>` tries it \
             again): GitHub answered 404: {{\"message\":\"Not Found\"}}",
            given_up_at(&db).await
        ),
    };
    assert_eq!(alerts, slice::from_ref(&alert));
    assert_eq!(on_restart, [alert]);
    assert_eq!(gh.count("apply_settings"), 14);
    assert_eq!(effect_alerts(&writer.state()), []);
}

/// GitHub answers with refusals too while it fails. Ten minutes of them are
/// ten tries, and the eleventh succeeds.
#[tokio::test]
async fn an_outage_of_ten_minutes_gives_nothing_up_and_raises_no_alert() {
    for error in [not_found(), api_error()] {
        let db = fc_testkit::test_db().await;
        let writer = start(&db).await;
        let gh = Scripted::new();
        for _ in 0..10 {
            gh.fail("apply_settings", error.clone());
        }
        enrol(&writer).await;
        gh.hold_clock_for(&writer);
        tokio::time::pause();
        tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
        until(&writer, settings_applied).await;

        assert_eq!(gh.count("apply_settings"), 11, "{error}");
        let decided = recorded(&db, |b| {
            matches!(b, EventBody::EffectGivenUp(_) | EventBody::AlertRaised(_))
        })
        .await;
        assert_eq!(decided, [], "{error}");
        tokio::time::resume();
    }
}

/// Only refusals in a row count. A failure of another kind keeps the time
/// and ends the count, so GitHub gets ten more tries to change its answer. A
/// used-up budget is such a failure.
#[tokio::test]
async fn an_outage_among_the_refusals_starts_their_count_again() {
    for passing in [api_error(), rate_limited(Timestamp(now().0 + 60_000))] {
        let db = fc_testkit::test_db().await;
        let writer = start(&db).await;
        let gh = Scripted::new();
        for error in [not_found(), not_found(), passing.clone(), not_found()] {
            gh.fail("apply_settings", error);
        }
        enrol(&writer).await;
        gh.hold_clock_for(&writer);
        tokio::time::pause();
        tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
        until(&writer, settings_applied).await;

        let counts: Vec<u32> = failures(&db).await.iter().map(|(n, _)| *n).collect();
        assert_eq!(counts, [1, 2, 0, 1], "{passing}");
        tokio::time::resume();
    }
}

/// Once its alert stands, a failure of another kind adds nothing to the log.
#[tokio::test]
async fn an_outage_that_lasts_raises_one_alert_and_the_retries_go_on() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    for _ in 0..30 {
        gh.fail("apply_settings", api_error());
    }
    enrol(&writer).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, settings_applied).await;

    assert_eq!(gh.count("apply_settings"), 31);
    assert_eq!(failures(&db).await.len(), 12);
    let alerts = recorded(&db, |b| {
        matches!(b, EventBody::AlertRaised(_) | EventBody::AlertCleared(_))
    })
    .await;
    let kinds: Vec<&str> = alerts.iter().map(|e| e.body.type_name()).collect();
    assert_eq!(kinds, ["alert.raised", "alert.cleared"]);
}

/// The failures of an effect, as their count of refusals, with the give-up
/// and the alerts between them, in the order of the log.
async fn failure_log(db: &TestDb) -> Vec<String> {
    let told = recorded(db, |b| {
        let name = b.type_name();
        name.starts_with("effect.") || name.starts_with("alert.")
    });
    let step = |event: Event| {
        if let EventBody::EffectFailed(e) = event.body {
            e.refusals.to_string()
        } else {
            event.body.type_name().to_owned()
        }
    };
    told.await.into_iter().map(step).collect()
}

/// The alert of an outage stands when GitHub starts to refuse. Only recorded
/// refusals give the effect up, so each of them is recorded all the same.
/// After the last scripted failure the call succeeds, so a runner that does
/// not give up ends the test too.
#[tokio::test]
async fn refusals_after_the_alert_of_an_outage_are_recorded_and_give_the_effect_up() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let gh = Scripted::new();
    for error in [vec![api_error(); 12], vec![not_found(); 10]].concat() {
        gh.fail("apply_settings", error);
    }
    enrol(&writer).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, |state| {
        settings_applied(state) || state.failing_effects.iter().any(FailingEffect::is_given_up)
    })
    .await;

    let outage = ["0"; 12];
    let first_refusal = ["alert.raised", "1", "alert.cleared", "alert.raised"];
    let refusals = ["2", "3", "4", "5", "6", "7", "8", "9", "10"];
    let end = ["effect.given_up", "alert.cleared", "alert.raised"];
    assert_eq!(
        failure_log(&db).await,
        [&outage[..], &first_refusal, &refusals, &end].concat()
    );
    assert_eq!(gh.count("apply_settings"), 22);
}

/// A task whose pull request GitHub refuses waited for ever, with nothing in
/// the log. The operator's command has it opened.
#[tokio::test]
async fn a_pull_request_github_refuses_is_given_up_until_the_operator_asks() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    for _ in 0..12 {
        gh.fail("create_pr", GitHubError::Refused("no commits".into()));
    }
    let writer = start_with(&db, standard_tier()).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    enrol(&writer).await;
    until(&writer, settings_applied).await;
    let at = dispatch_one(&writer).await;
    report_finish(&writer, &gh, at, 1, serde_json::json!([])).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    // The wait shows that no try follows, so there is no condition to poll
    // for. It passes at once on the paused clock.
    tokio::time::sleep(Duration::from_hours(1)).await;
    let tries = gh.count("create_pr");
    let alerts = effect_alerts(&writer.state());

    input(
        &writer,
        EventBody::EffectRetried(EffectRetried {
            reason: "the branch has commits now".into(),
        }),
    )
    .await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;

    assert_eq!(tries, 12);
    assert_eq!(
        alerts,
        [Alert {
            kind: AlertKind::EffectFailing,
            subject: Subject::Task { task_id: TaskId(1) },
            detail: format!(
                "open the pull request of {at} (given up at {}; `core effect retry --reason <text>` \
                 tries it again): GitHub refused the call: no commits",
                given_up_at(&db).await
            ),
        }]
    );
    assert_eq!(gh.count("create_pr"), 13);
    assert_eq!(effect_alerts(&writer.state()), []);
}

/// The kinds of the alerts in the order `core status` shows them.
async fn alert_kinds_of_status(writer: &Writer) -> Vec<String> {
    let reply = status_of_core(writer).await;
    reply.alerts.into_iter().map(|a| a.kind).collect()
}

async fn status_of_core(writer: &Writer) -> StatusReply {
    let token = OperatorToken {
        actor: OperatorActor::User,
        hash: token_hash("fco_user"),
    };
    let service = OperatorService::new(writer.clone(), vec![token], true, None);
    let mut request = tonic::Request::new(StatusRequest {});
    request
        .metadata_mut()
        .insert("authorization", "Bearer fco_user".parse().unwrap());
    service.status(request).await.unwrap().into_inner()
}

/// F6-J37: a disarm GitHub refuses is tried every thirty seconds for as long
/// as it takes, also by a core that starts in the middle, and its alert
/// stands until it succeeds.
#[tokio::test]
async fn a_disarm_github_refuses_is_never_given_up_and_raises_the_gravest_alert() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = armed_then_pushed_with_runner(&db, &gh, 1_000).await;
    let snapshot = gh.fake.observe(&repo(), "main", &[1]).await.unwrap();
    for _ in 0..60 {
        gh.fail("disable_auto_merge", not_found());
    }
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let pushed = PrObserved {
        observed_at: now(),
        ..snapshot.prs[0].clone()
    };
    let refused = InputRefused {
        input: "LimitError".into(),
        reason: "an older alert".into(),
    };
    input(&writer, EventBody::InputRefused(refused)).await;
    input(&writer, EventBody::GhPrObserved(pushed)).await;
    poll_until(|| gh.count("disable_auto_merge") >= 40).await;
    // The runner stops before the reads of the log below: while one waits for
    // Postgres the clock jumps, and the runner would reach the last failure.
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    let alerts = effect_alerts(&writer.state());
    let before_restart = failures(&db).await.len();
    let listed = alert_kinds_of_status(&writer).await;
    let tries_before_restart = gh.count("disable_auto_merge");

    drop(writer);
    tokio::time::resume();
    let writer = start_with(&db, standard_tier()).await;
    let on_restart = effect_alerts(&writer.state());
    tokio::time::pause();
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;

    let alert = Alert {
        kind: AlertKind::DisarmFailing,
        subject: Subject::Pr { pr: pr() },
        detail: r#"turn auto-merge off and take the head out of the merge queue, and until then GitHub can merge the head: GitHub answered 404: {"message":"Not Found"}"#.into(),
    };
    assert_eq!(alerts, slice::from_ref(&alert));
    assert_eq!(on_restart, [alert]);
    assert_eq!(listed, ["disarm-failing", "input-refused"]);
    // Failures at 0, 1, 3, 7, 15, 31, 61, 91 and 121 s: the last one raised
    // the alert, and the log does not grow with the tries after it.
    assert_eq!(before_restart, 9);
    assert_eq!(failures(&db).await.len(), 9);
    assert_eq!(gh.count("disable_auto_merge"), 61);
    // The wait across the restart holds the time the core was down.
    let mut gaps = gh.gap_secs("disable_auto_merge");
    gaps.remove(tries_before_restart - 1);
    assert_eq!(gaps.iter().max(), Some(&30), "{gaps:?}");
    assert_eq!(effect_alerts(&writer.state()), []);
    assert!(!the_pr(&gh).auto_merge);
}

/// A core runs until its one failing effect has failed for `failing_s`, and
/// then it stops.
async fn run_until_failing_for(gh: &Arc<Scripted>, writer: Writer, failing_s: u32) {
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    until(&writer, |state| {
        let failing = state.failing_effects.first();
        failing.is_some_and(|f| f.failing_s >= failing_s)
    })
    .await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    tokio::time::resume();
}

/// Runs `writer`, then a new core for each further entry of `stops`, and
/// asserts that the alert `kind` comes with the last failure of the last one.
async fn assert_alerts_at_last(
    db: &TestDb,
    gh: &Arc<Scripted>,
    writer: Writer,
    stops: [u32; 3],
    kind: AlertKind,
) {
    let mut writer = Some(writer);
    for (core, stop) in stops.into_iter().enumerate() {
        let writer = match writer.take() {
            Some(first) => first,
            None => start_with(db, standard_tier()).await,
        };
        run_until_failing_for(gh, writer.clone(), stop).await;
        let kinds: Vec<AlertKind> = effect_alerts(&writer.state())
            .iter()
            .map(|a| a.kind)
            .collect();
        let expected = if core == 2 { vec![kind] } else { vec![] };
        assert_eq!(kinds, expected, "core {core}, {stop} s");
    }
}

/// Asserts the `failing_s` of every recorded failure, to the second.
async fn assert_failed_at(db: &TestDb, expected: &[u32]) {
    let seconds: Vec<u32> = failures(db).await.into_iter().map(|(_, s)| s).collect();
    assert_eq!(seconds.len(), expected.len(), "{seconds:?}");
    let near = |(a, b): (&u32, &u32)| a.abs_diff(*b) <= 1;
    assert!(seconds.iter().zip(expected).all(near), "{seconds:?}");
}

/// Each core used to measure from its own first failure, so an effect that
/// failed just short of the limit before each restart never alerted.
///
/// The failures are refusals: their count starts again with each core, so
/// every failure changes the state, which is what `hold_clock` waits for.
#[tokio::test]
async fn the_time_to_the_alert_goes_on_across_restarts() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    for _ in 0..40 {
        gh.fail("apply_settings", not_found());
    }
    let writer = start(&db).await;
    enrol(&writer).await;

    let stops = [811, 842, 900];
    assert_alerts_at_last(&db, &gh, writer, stops, AlertKind::EffectFailing).await;

    let first = [0, 1, 3, 7, 15, 31, 63, 127, 255, 511, 811];
    let second = [811, 812, 814, 818, 826, 842];
    let third = [842, 843, 845, 849, 857, 873, 905];
    assert_failed_at(&db, &[&first[..], &second, &third].concat()).await;
}

#[tokio::test]
async fn the_time_to_the_alert_of_a_disarm_goes_on_across_restarts() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = armed_then_pushed_with_runner(&db, &gh, 1_000).await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    for _ in 0..40 {
        gh.fail("disable_auto_merge", not_found());
    }
    observe_and_record(&gh, &writer).await;

    let stops = [91, 106, 120];
    assert_alerts_at_last(&db, &gh, writer, stops, AlertKind::DisarmFailing).await;

    let first = [0, 1, 3, 7, 15, 31, 61, 91];
    let second = [91, 92, 94, 98, 106];
    let third = [106, 107, 109, 113, 121];
    assert_failed_at(&db, &[&first[..], &second, &third].concat()).await;
}

/// What GitHub lists as the changed files of PR 1, or `None` while it gives
/// no complete list.
fn set_changed_files(gh: &Scripted, paths: Option<&[&str]>) {
    gh.fake
        .with_world(|world| {
            world.repos.get_mut(&repo()).unwrap().prs[0].changed_files =
                paths.map(|paths| paths.iter().map(|path| (*path).to_owned()).collect());
        })
        .unwrap();
}

/// The changed files of each observation of PR 1, after a check that
/// nothing else about the PR differs between them.
async fn files_observed(db: &TestDb) -> Vec<Option<String>> {
    let seen = observations_of(db, 1).await;
    for one in &seen {
        assert_eq!(
            *one,
            PrObserved {
                changed_files: one.changed_files.clone(),
                ..seen[0].clone()
            }
        );
    }
    seen.into_iter()
        .map(|one| one.changed_files.map(|paths| paths.join(" ")))
        .collect()
}

/// The order of GitHub's list is no news, and other paths are: with CI that
/// never reports, nothing else about the PR changes but its head.
#[tokio::test]
async fn changed_files_in_another_order_are_no_news_and_other_files_are() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().ci.polls = 1_000)
        .unwrap();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;

    set_changed_files(&gh, Some(&["src/b.rs", "src/a.rs"]));
    let first = poll_once(&db, &gh, &writer).await;
    set_changed_files(&gh, Some(&["src/a.rs", "src/b.rs"]));
    let reordered = poll_once(&db, &gh, &writer).await;
    set_changed_files(&gh, Some(&["src/a.rs", "src/c.rs"]));
    let others = poll_once(&db, &gh, &writer).await;

    assert_eq!(
        (first, reordered, others),
        ("gh.pr_observed", "gh.poll", "gh.pr_observed")
    );
    assert_eq!(
        files_observed(&db).await,
        [
            Some("src/a.rs src/b.rs".to_owned()),
            Some("src/a.rs src/c.rs".to_owned())
        ]
    );
}

/// A list GitHub did not give whole is an unknown one: the PR is observed
/// all the same, with no alert. It is news when the list becomes known.
#[tokio::test]
async fn unknown_changed_files_are_recorded_once_and_again_when_they_become_known() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().ci.polls = 1_000)
        .unwrap();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;

    set_changed_files(&gh, None);
    let unknown = poll_once(&db, &gh, &writer).await;
    let still_unknown = poll_once(&db, &gh, &writer).await;
    let alerts = writer.state().alerts.clone();
    set_changed_files(&gh, Some(&["src/a.rs"]));
    let known = poll_once(&db, &gh, &writer).await;

    assert_eq!(
        (unknown, still_unknown, known),
        ("gh.pr_observed", "gh.poll", "gh.pr_observed")
    );
    assert_eq!(alerts, vec![]);
    assert_eq!(
        files_observed(&db).await,
        [None, Some("src/a.rs".to_owned())]
    );
}

/// The P1 fence does not depend on the changed files. If unknown files made
/// the PR unreadable, a push of more files than GitHub lists would hide its
/// head from the core, and GitHub would merge it.
#[tokio::test]
async fn a_push_whose_changed_files_are_unknown_is_seen_and_disarmed() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = armed_then_pushed(&db, &gh, 3).await;
    set_changed_files(&gh, None);

    let pushed = poll_once(&db, &gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    // Enough steps for CI to pass the pushed head and the queue to merge it.
    for _ in 0..6 {
        observe_and_record(&gh, &writer).await;
    }

    assert_eq!(pushed, "gh.pr_observed");
    let disarms: Vec<EventBody> = recorded(&db, |b| matches!(b, EventBody::LanderDisarmed(_)))
        .await
        .into_iter()
        .map(|e| e.body)
        .collect();
    assert_eq!(
        disarms,
        [read_back(
            LanderDisarm {
                pr: pr(),
                head_sha: PUSHED_HEAD.into(),
                reason: DisarmReason::HeadMoved,
            },
            EntryAtDisarm::NotThere
        )]
    );
    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.auto_merge, after.head_sha.as_str()),
        (PrState::Open, false, PUSHED_HEAD)
    );
    let record = landing_of(&writer);
    let seen = record.observation.unwrap();
    assert_eq!(
        (
            seen.head_sha.as_str(),
            seen.changed_files,
            record.unreadable
        ),
        (PUSHED_HEAD, None, None)
    );
}

/// A PR with more files than GitHub lists lands like any other.
#[tokio::test]
async fn a_pr_whose_changed_files_stay_unknown_is_armed_and_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;
    set_changed_files(&gh, None);

    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_FAST);
    until(&writer, |state| is_done(state, 1)).await;

    assert_eq!(gh.fake.world().unwrap().repos[&repo()].merged, [1]);
}

/// An answer to a question from before a disarm says nothing about the time
/// after it. When the next poll shows the same entry, the entry outlived its
/// arm, and without that news the core would leave it there (F6-J102).
#[tokio::test]
async fn an_entry_that_only_an_answer_from_before_a_disarm_showed_is_news_once() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;
    gh.fake
        .with_world(|world| {
            let fake = world.repos.get_mut(&repo()).unwrap();
            fake.queue = FakeQueue::Holds;
            fake.prs[0].queued = true;
        })
        .unwrap();
    poll_once(&db, &gh, &writer).await;
    let disarmed = read_back(
        LanderDisarm {
            pr: pr(),
            head_sha: TASK_HEAD.into(),
            reason: DisarmReason::NotQueued,
        },
        EntryAtDisarm::NotThere,
    );
    input(&writer, disarmed).await;
    let before = landing_of(&writer).disarm_requested;
    // Nothing takes the entry out here.
    runner.abort();

    let first = poll_once(&db, &gh, &writer).await;
    let second = poll_once(&db, &gh, &writer).await;

    assert_eq!((first, second), ("gh.pr_observed", "gh.poll"));
    let after = landing_of(&writer).disarm_requested.map(|d| d.reason);
    assert_eq!((before, after), (None, Some(DisarmReason::NotArmed)));
}

/// The commit of a queue entry changes when GitHub builds the entry anew,
/// with the PR's head and state as they were.
#[tokio::test]
async fn another_commit_of_the_queue_entry_alone_is_news() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::TaskPrLinked(_))).await;
    let queue_commit = |sha: &str| {
        gh.fake
            .with_world(|world| {
                let fake = world.repos.get_mut(&repo()).unwrap();
                fake.queue = FakeQueue::Holds;
                fake.prs[0].queued = true;
                fake.prs[0].queue_commit = Some(sha.to_owned());
            })
            .unwrap();
    };

    queue_commit("q1");
    let first = poll_once(&db, &gh, &writer).await;
    let same = poll_once(&db, &gh, &writer).await;
    queue_commit("q2");
    let rebuilt = poll_once(&db, &gh, &writer).await;

    assert_eq!(
        (first, same, rebuilt),
        ("gh.pr_observed", "gh.poll", "gh.pr_observed")
    );
    let seen = observations_of(&db, 1).await;
    let entry = |sha: &str| {
        Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some("2000-07-01T00:00:00Z".into()),
            commit_sha: Some(sha.to_owned()),
        })
    };
    assert_eq!(
        seen,
        [
            PrObserved {
                queue_entry: entry("q1"),
                ..seen[0].clone()
            },
            PrObserved {
                queue_entry: entry("q2"),
                ..seen[0].clone()
            }
        ]
    );
}

// ---------- the core's verdict as a status (flow 6 §3.3) ----------

fn with_review() -> Vec<String> {
    vec!["ci".into(), "review".into()]
}

/// T-1's PR is open at `TASK_HEAD` on a repo that requires `review`. No
/// poller runs.
async fn open_pr_to_review(
    db: &TestDb,
    gh: &Arc<Scripted>,
) -> (Writer, tokio::task::JoinHandle<()>) {
    let mut config = standard_tier();
    let choices = config.tiers[&Tier::Standard].clone();
    config.tiers.insert(Tier::Complex, choices);
    let writer = start_with(db, config).await;
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), with_review()));
    finish_first(&writer, gh, serde_json::json!([])).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    (writer, runner)
}

/// The core makes a review of PR `number` at `TASK_HEAD`, at the latest when
/// GitHub shows that `ci` passes, and it starts.
async fn start_review(writer: &Writer, number: u64) -> AttemptRef {
    start_review_of(writer, number, TASK_HEAD).await
}

/// As `start_review`, for the head `head`.
async fn start_review_of(writer: &Writer, number: u64, head: &str) -> AttemptRef {
    let subject = ReviewSubject {
        repo: repo(),
        pr: number,
        head_sha: head.into(),
    };
    let active = |state: &fc_domain::State| {
        state.jobs.values().find_map(|job| {
            let Owner::Own { job: taskless, .. } = &job.owner else {
                return None;
            };
            let review = TasklessWork::Review {
                subject: subject.clone(),
            };
            (job.state == JobState::Active && taskless.work == review).then_some(job.job_id)
        })
    };
    if active(&writer.state()).is_none() {
        let passed = PrObserved {
            repo: repo(),
            pr: number,
            head_sha: head.into(),
            base: "main".into(),
            state: PrState::Open,
            draft: false,
            mergeable: Mergeable::Mergeable,
            merge_state: MergeState::Clean,
            checks: vec![Check {
                name: "ci".into(),
                required: true,
                conclusion: Some(Conclusion::Success),
                run_id: Some(1),
            }],
            auto_merge: false,
            queue_entry: None,
            last_removal: LastRemoval::Never,
            merge_commit_sha: None,
            changed_files: None,
            observed_at: now(),
        };
        input(writer, EventBody::GhPrObserved(passed)).await;
    }
    let job_id = active(&writer.state()).unwrap();
    let at = AttemptRef { job_id, attempt: 1 };
    until(writer, |state| {
        state.attempt(at).is_some_and(|a| !a.tokens.is_empty())
    })
    .await;
    input(
        writer,
        EventBody::AttemptAccepted(AttemptAccepted {
            host_id: HostId("h1".into()),
            at,
            boot_id: "h1-boot".into(),
        }),
    )
    .await;
    input(
        writer,
        EventBody::AttemptStarted(AttemptStarted {
            host_id: HostId("h1".into()),
            at,
            pgid: 3,
            pid: 4,
            worktree_path: format!("/w/{job_id}/a1"),
            branch: String::new(),
            base_sha: head.into(),
        }),
    )
    .await;
    at
}

/// Ends the review `at` as `notes` with one finding.
async fn give_notes(writer: &Writer, at: AttemptRef) {
    give(writer, at, "notes", false).await;
}

/// Ends the review `at` as `verdict` with one finding.
async fn give(writer: &Writer, at: AttemptRef, verdict: &str, blocking: bool) {
    let payload = serde_json::json!({
        "schema": "review/1",
        "kind": "review",
        "payload": {
            "verdict": verdict,
            "findings": [{"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": blocking}],
            "summary": "one finding"
        },
        "brief_final": {"finished": "f", "done": [], "verified": [], "decisions": [],
            "dead_ends": [], "next_step": "none"}
    });
    input(
        writer,
        EventBody::ResultReceived(ResultReceived {
            host_id: HostId("h1".into()),
            at,
            payload,
            exit: Exit::default(),
            totals: Totals::default(),
            branch_absent: false,
            branch_attestation: None,
            result_resumed: false,
            raw_tail_ref: None,
        }),
    )
    .await;
}

fn status_of(at: AttemptRef) -> FakeStatus {
    FakeStatus {
        context: "review".into(),
        state: "success".into(),
        description: Some(format!("V-1 notes by {}: 1 finding, 0 blocking", at.job_id)),
    }
}

fn statuses_on(gh: &Scripted, sha: &str) -> Vec<FakeStatus> {
    let world = gh.fake.world().unwrap();
    let statuses = world.repos[&repo()].statuses.get(sha);
    statuses.cloned().unwrap_or_default()
}

/// The commits of the recorded read-backs, in order.
async fn posted_on(db: &TestDb) -> Vec<String> {
    recorded(db, |b| matches!(b, EventBody::ReviewStatusPosted(_)))
        .await
        .into_iter()
        .filter_map(|event| {
            let EventBody::ReviewStatusPosted(status) = event.body else {
                return None;
            };
            Some(status.sha)
        })
        .collect()
}

async fn until_posted(writer: &Writer) {
    until(writer, |state| {
        let post = state.landing(&pr()).and_then(|l| l.review_posts.last());
        post.is_some_and(|post| post.posted_at.is_some())
    })
    .await;
}

/// The ruleset asks for `review` on the head and on the queue's commit, and
/// only the core reports it.
#[tokio::test]
async fn a_verdict_is_posted_on_the_head_and_on_the_queue_commit_and_the_pr_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    observe_and_record(&gh, &writer).await;
    observe_and_record(&gh, &writer).await;
    let unreviewed = landing_of(&writer).state;

    let at = start_review(&writer, 1).await;
    give_notes(&writer, at).await;
    until_posted(&writer).await;
    let on_head = statuses_on(&gh, TASK_HEAD);
    // The verdict itself arms the head, with no new observation.
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    observe_and_record(&gh, &writer).await;
    let queue_commit = the_pr(&gh).queue_commit.unwrap();
    until_posted(&writer).await;
    let on_queue_commit = statuses_on(&gh, &queue_commit);
    observe_and_record(&gh, &writer).await;

    assert_eq!(unreviewed, LandingState::Open);
    assert_eq!(on_head, [status_of(at)]);
    assert_eq!(on_queue_commit, [status_of(at)]);
    assert_eq!(the_pr(&gh).state, PrState::Merged);
    assert_eq!(posted_on(&db).await, [TASK_HEAD.to_owned(), queue_commit]);
}

/// A person takes the head out of the queue and adds it again, as the alert asks.
/// The queue's commit waits for `review`, and only the core reports it.
#[tokio::test]
async fn a_head_that_a_person_puts_back_in_the_queue_gets_its_status_there_and_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    gh.before("enable_auto_merge", |gh| set_queue(gh, FakeQueue::Holds));
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    observe_and_record(&gh, &writer).await;
    observe_and_record(&gh, &writer).await;
    let at = start_review(&writer, 1).await;
    give_notes(&writer, at).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    observe_and_record(&gh, &writer).await;

    a_person_takes_it_out(&gh);
    observe_and_record(&gh, &writer).await;
    let out = landing_of(&writer).state;
    let kinds: Vec<AlertKind> = writer.state().alerts.iter().map(|a| a.kind).collect();
    queue_the_head(&gh, false);
    set_queue(&gh, FakeQueue::Runs);
    observe_and_record(&gh, &writer).await;
    recorded_nth(&db, &writer, 1, |b| matches!(b, EventBody::LanderArmed(_))).await;
    until_posted(&writer).await;
    let queue_commit = the_pr(&gh).queue_commit.unwrap();
    observe_and_record(&gh, &writer).await;

    assert_eq!(out, LandingState::QueueFailed);
    assert_eq!(kinds, [AlertKind::PrQueueFailed]);
    assert_eq!(statuses_on(&gh, &queue_commit), [status_of(at)]);
    assert_eq!(the_pr(&gh).state, PrState::Merged);
    assert_eq!(writer.state().alerts, []);
    // The core made no entry of its own: it found this one.
    assert_eq!(gh.count("enable_auto_merge"), 1);
}

/// The person takes the entry out again after the poll that showed it, and before
/// the core took it over. The core turns nothing on, so GitHub has nothing to merge.
#[tokio::test]
async fn an_entry_that_is_gone_before_the_core_takes_it_over_stays_out() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    runner.abort();
    set_queue(&gh, FakeQueue::Holds);
    let green = observed_green(&gh).await;
    queue_the_head(&gh, false);
    let EventBody::GhPrObserved(mut shown) = green else {
        unreachable!();
    };
    shown.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        enqueued_at: Some("2000-07-01T00:00:00Z".into()),
        commit_sha: None,
    });
    input(&writer, EventBody::GhPrObserved(shown)).await;
    assert!(landing_of(&writer).arm_requested);
    a_person_takes_it_out(&gh);

    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    recorded_nth(&db, &writer, 0, |b| matches!(b, EventBody::EffectFailed(_))).await;
    observe_and_record(&gh, &writer).await;

    let record = landing_of(&writer);
    assert_eq!(
        (record.state, record.arm_requested),
        (LandingState::QueueFailed, false)
    );
    assert_eq!(gh.count("enable_auto_merge"), 0);
    assert_eq!(writer.state().failing_effects, []);
    let on_github = the_pr(&gh);
    assert_eq!(
        (on_github.state, on_github.auto_merge, on_github.queued),
        (PrState::Open, false, false)
    );
}

#[tokio::test]
async fn a_post_that_fails_three_times_is_tried_after_1_2_and_4_seconds_and_posts_once() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    let at = start_review(&writer, 1).await;
    for _ in 0..3 {
        gh.fail("post_status", api_error());
    }
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    give_notes(&writer, at).await;
    until_posted(&writer).await;

    assert_eq!(gh.gap_secs("post_status"), [1, 2, 4]);
    assert_eq!(statuses_on(&gh, TASK_HEAD), [status_of(at)]);
    assert_eq!(posted_on(&db).await, [TASK_HEAD]);
}

/// The waits double up to five minutes, and the alert of a failing effect comes
/// after fifteen, so nobody is asked for anything.
#[tokio::test]
async fn ten_minutes_of_502_during_the_post_delay_the_one_status_and_the_merge() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    observe_and_record(&gh, &writer).await;
    observe_and_record(&gh, &writer).await;
    let at = start_review(&writer, 1).await;
    until(&writer, |state| state.outbox().is_empty()).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    gh.before("review_status", |gh| {
        *gh.down_until.lock().unwrap() = Some(Instant::now() + Duration::from_mins(10));
    });

    give_notes(&writer, at).await;
    until_posted(&writer).await;
    let reads = gh.gap_secs("review_status");
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    observe_and_record(&gh, &writer).await;
    let queue_commit = the_pr(&gh).queue_commit.unwrap();
    until_posted(&writer).await;
    observe_and_record(&gh, &writer).await;

    // The last read is the first after the ten minutes, and the post follows it.
    assert_eq!(reads, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300]);
    assert_eq!(statuses_on(&gh, TASK_HEAD), [status_of(at)]);
    assert_eq!(statuses_on(&gh, &queue_commit), [status_of(at)]);
    assert_eq!(posted_on(&db).await, [TASK_HEAD.to_owned(), queue_commit]);
    assert_eq!(the_pr(&gh).state, PrState::Merged);
    let raised = recorded(&db, |b| matches!(b, EventBody::AlertRaised(_))).await;
    assert_eq!(raised, []);
}

#[tokio::test]
async fn a_lost_answer_to_the_post_is_read_back_and_not_posted_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    let at = start_review(&writer, 1).await;
    gh.lose("post_status");

    give_notes(&writer, at).await;
    until_posted(&writer).await;

    assert_eq!((gh.count("review_status"), gh.count("post_status")), (2, 1));
    assert_eq!(posted_on(&db).await, [TASK_HEAD]);
}

/// The ruleset takes only the exact context, and GitHub may keep the spelling
/// of an earlier status. So the core posts beside it, and trusts its own post.
#[tokio::test]
async fn a_status_of_another_spelling_is_posted_over_once() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    let at = start_review(&writer, 1).await;
    let other = FakeStatus {
        context: "Review".into(),
        ..status_of(at)
    };
    gh.fake
        .with_world(|world| {
            let statuses = &mut world.repos.get_mut(&repo()).unwrap().statuses;
            statuses.insert(TASK_HEAD.into(), vec![other.clone()]);
        })
        .unwrap();

    give_notes(&writer, at).await;
    until_posted(&writer).await;

    assert_eq!(statuses_on(&gh, TASK_HEAD), [other, status_of(at)]);
    assert_eq!(gh.count("review_status"), 1);
}

/// A read of ten pages could take five minutes, and a disarm waits for it.
#[tokio::test]
async fn a_read_of_the_statuses_that_hangs_ends_and_is_tried_again() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    // Or the arm of the passed head hangs between the reads.
    let stop = StopSet {
        scope: StopScope::Landing,
        until: Timestamp(now().0 + 3_600_000),
        reason: "freeze".into(),
    };
    input(&writer, EventBody::StopSet(stop)).await;
    let at = start_review(&writer, 1).await;
    gh.hang(Duration::from_hours(1));
    gh.hold_clock_for(&writer);
    tokio::time::pause();

    give_notes(&writer, at).await;
    poll_until(|| gh.count("review_status") == 3).await;
    gh.answer_again();
    until_posted(&writer).await;

    // Each read ends after 30 s, and the waits after it are 1, 2 and 4 s.
    assert_eq!(gh.gap_secs("review_status"), [31, 32, 34]);
    let failed = recorded(&db, |b| matches!(b, EventBody::EffectFailed(_))).await;
    let EventBody::EffectFailed(failed) = &failed[0].body else {
        unreachable!()
    };
    assert_eq!(
        (failed.refusals, failed.reason.as_str()),
        (0, "transport: the read of the statuses timed out")
    );
    assert_eq!(statuses_on(&gh, TASK_HEAD), [status_of(at)]);
}

/// The post on another pull request waits for the disarm.
#[tokio::test]
async fn a_due_disarm_is_tried_before_a_due_status() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner) = open_pr_to_review(&db, &gh).await;
    let second = add_task(&writer, 2).await;
    report_finish(&writer, &gh, second, 2, serde_json::json!([])).await;
    let second_pr = PrRef {
        repo: repo(),
        number: 2,
    };
    until(&writer, |state| state.landing(&second_pr).is_some()).await;
    let at = start_review(&writer, 2).await;
    until(&writer, |state| state.outbox().is_empty()).await;
    // A runner that starts anew finds everything below due at once.
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    // Someone turned auto-merge on for the first, which has no verdict.
    gh.fake
        .with_world(|world| {
            let prs = &mut world.repos.get_mut(&repo()).unwrap().prs;
            prs[0].auto_merge = true;
        })
        .unwrap();
    gh.fake.push(&repo(), "task/T-1", PUSHED_HEAD).unwrap();
    give_notes(&writer, at).await;
    observe_and_record(&gh, &writer).await;
    let before = gh.calls().len();

    tokio::spawn(effects::run(gh.clone(), writer.clone(), with_review()));
    poll_until(|| gh.calls().len() >= before + 6).await;

    assert_eq!(
        gh.calls()[before..before + 6],
        [
            "arm_state",
            "disable_auto_merge",
            "arm_state",
            "revoke_token",
            "review_status",
            "post_status"
        ]
    );
}

/// GitHub takes 1,000 statuses for a commit and context, and refuses each
/// one after.
#[tokio::test]
async fn a_status_github_refuses_is_given_up_until_the_operator_asks() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    let at = start_review(&writer, 1).await;
    for _ in 0..12 {
        gh.fail("post_status", GitHubError::Refused("too many".into()));
    }
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    give_notes(&writer, at).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    // The wait shows that no try follows, so there is no condition to poll
    // for. It passes at once on the paused clock.
    tokio::time::sleep(Duration::from_hours(1)).await;
    let tries = gh.count("post_status");
    let alerts = effect_alerts(&writer.state());

    input(
        &writer,
        EventBody::EffectRetried(EffectRetried {
            reason: "somebody asked GitHub".into(),
        }),
    )
    .await;
    until_posted(&writer).await;

    assert_eq!(tries, 12);
    assert_eq!(
        alerts,
        [Alert {
            kind: AlertKind::EffectFailing,
            subject: Subject::Pr { pr: pr() },
            detail: format!(
                "post the review status of V-1 on {TASK_HEAD} (given up at {}; `core effect \
                 retry --reason <text>` tries it again): GitHub refused the call: too many",
                given_up_at(&db).await
            ),
        }]
    );
    assert_eq!(statuses_on(&gh, TASK_HEAD), [status_of(at)]);
    assert_eq!(effect_alerts(&writer.state()), []);
}

/// Somebody posts `state` as `review` on the head of T-1's PR.
fn forge(gh: &Scripted, state: &str) {
    let forged = FakeStatus {
        context: "review".into(),
        state: state.into(),
        description: None,
    };
    gh.fake
        .with_world(|world| {
            let statuses = &mut world.repos.get_mut(&repo()).unwrap().statuses;
            statuses.entry(TASK_HEAD.into()).or_default().push(forged);
        })
        .unwrap();
}

fn mismatches(writer: &Writer) -> Vec<String> {
    let state = writer.state();
    let alerts = state.alerts.iter();
    alerts
        .filter(|alert| alert.kind == AlertKind::ReviewMismatch)
        .map(|alert| alert.detail.clone())
        .collect()
}

/// The first poll reads somebody's status and answers after the core has
/// posted over it. The second one shows the same as the first, and is news:
/// somebody posted again.
#[tokio::test]
async fn a_status_over_the_cores_own_is_named_by_a_poll_that_asked_after_the_read_back() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    // CI has reported, and nothing arms, so only `review` changes below.
    observed_green(&gh).await;
    let stop = StopSet {
        scope: StopScope::Landing,
        until: Timestamp(now().0 + 3_600_000),
        reason: "freeze".into(),
    };
    input(&writer, EventBody::StopSet(stop)).await;
    let at = start_review(&writer, 1).await;
    forge(&gh, "failure");

    let held = gh.answers.lock().await;
    spawn_poller_with(&gh, &writer, HOUR, HOUR);
    poll_until(|| gh.count("observe") == 1).await;
    give_notes(&writer, at).await;
    until_posted(&writer).await;
    drop(held);
    first_poll_is_over(&writer).await;
    let of_the_first = (landing_of(&writer).state, mismatches(&writer));
    forge(&gh, "failure");
    let second = poll_once(&db, &gh, &writer).await;
    let of_the_second = (landing_of(&writer).state, mismatches(&writer));
    let third = poll_once(&db, &gh, &writer).await;

    assert_eq!(of_the_first, (LandingState::Green, vec![]));
    assert_eq!((second, third), ("gh.pr_observed", "gh.poll"));
    let named = format!("GitHub shows the opposite of V-1 notes on {TASK_HEAD}");
    assert_eq!(of_the_second, (LandingState::Green, vec![named]));
    assert_eq!(gh.count("post_status"), 1);
}

/// Issue 13: GitHub keeps auto-merge on across the push of the row's next
/// worker, the checks of the new head pass at once, and here the disarm never
/// gets through. The head still
/// needs the core's `review` to enter the queue, and its queue commit gets
/// none, because the core did not arm the head.
#[tokio::test]
async fn a_second_head_is_not_queued_before_the_core_judged_it_and_does_not_merge() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    observe_and_record(&gh, &writer).await;
    observe_and_record(&gh, &writer).await;
    let at = start_review(&writer, 1).await;
    give_notes(&writer, at).await;
    until_posted(&writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    for _ in 0..100 {
        gh.fail("arm_state", api_error());
    }
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().ci.polls = 0)
        .unwrap();
    // GitHub itself is not asked, or it would queue the head.
    let mut red = landing_of(&writer).observation.unwrap();
    red.auto_merge = true;
    for check in &mut red.checks {
        check.conclusion = Some(Conclusion::Failure);
    }
    input(&writer, EventBody::GhPrObserved(red)).await;
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "ci is red".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
    let second = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    report_finish_at(&writer, &gh, second, 1, PUSHED_HEAD, serde_json::json!([])).await;

    let mut unjudged = Vec::new();
    for _ in 0..10 {
        observe_and_record(&gh, &writer).await;
        let pr = the_pr(&gh);
        unjudged.push((pr.auto_merge, pr.queued, pr.state));
    }
    let state = landing_of(&writer).state;
    let at = start_review_of(&writer, 1, PUSHED_HEAD).await;
    give_notes(&writer, at).await;
    until_posted(&writer).await;
    observe_and_record(&gh, &writer).await;
    let judged = the_pr(&gh).queued;
    for _ in 0..3 {
        observe_and_record(&gh, &writer).await;
    }

    assert_eq!(unjudged, [(true, false, PrState::Open); 10]);
    assert_eq!(state, LandingState::Open);
    assert!(judged);
    assert_eq!(the_pr(&gh).state, PrState::Open);
    assert_eq!(posted_on(&db).await, [TASK_HEAD, PUSHED_HEAD]);
}

/// The passed one waits with nothing else to say why.
#[tokio::test]
async fn the_status_names_the_block_that_holds_back_a_pass_on_the_same_head() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = open_pr_to_review(&db, &gh).await;
    let second = add_task(&writer, 2).await;
    report_finish(&writer, &gh, second, 2, serde_json::json!([])).await;
    let second_pr = PrRef {
        repo: repo(),
        number: 2,
    };
    until(&writer, |state| state.landing(&second_pr).is_some()).await;
    let at = start_review(&writer, 2).await;
    give(&writer, at, "block", true).await;
    let at = start_review(&writer, 1).await;
    give_notes(&writer, at).await;

    let shown: Vec<(String, String)> = status_of_core(&writer)
        .await
        .tasks
        .into_iter()
        .flat_map(|task| task.prs)
        .map(|pr| (pr.review, pr.review_held_by))
        .collect();

    assert_eq!(
        shown,
        [
            ("V-2 notes", "acme/widgets#2 (V-1 block)"),
            ("V-1 block", "")
        ]
        .map(|(review, held)| (review.to_owned(), held.to_owned()))
    );
}

// ---------- a ruleset that changes after the enrolment (flow 6 §6) ----------

/// Somebody sets the required checks of the ruleset of `repo`, or with no
/// check takes the ruleset away.
fn require(gh: &Scripted, repo: &RepoName, checks: &[&str]) {
    gh.fake
        .with_world(|world| {
            let ruleset = &mut world.repos.get_mut(repo).unwrap().ruleset;
            if checks.is_empty() {
                *ruleset = None;
            } else {
                ruleset.as_mut().unwrap().required_checks =
                    checks.iter().map(ToString::to_string).collect();
            }
        })
        .unwrap();
}

fn of_the_rules(body: &EventBody) -> bool {
    matches!(body, EventBody::GhRulesObserved(_))
}

async fn rules_observed(db: &TestDb) -> Vec<EventBody> {
    let events = recorded(db, of_the_rules).await;
    events.into_iter().map(|event| event.body).collect()
}

fn rules_of(repo: &RepoName, checks: &[&str]) -> EventBody {
    EventBody::GhRulesObserved(RulesObserved {
        repo: repo.clone(),
        required_checks: checks.iter().map(ToString::to_string).collect(),
    })
}

/// What the core holds for required on `repo`, and which of it lapsed.
fn held(writer: &Writer, repo: &RepoName) -> (Vec<String>, Vec<String>) {
    let settings = writer.state().repos[repo].settings.clone().unwrap();
    (settings.required_checks, settings.lapsed)
}

/// One poll of each of two repos without a pull request. Such a poll records
/// one event. Returns the kinds of the two, in the order of the repos.
async fn poll_both(db: &TestDb, gh: &Arc<Scripted>, writer: &Writer) -> [&'static str; 2] {
    let of_a_poll = |b: &EventBody| matches!(b, EventBody::GhPoll(_)) || of_the_rules(b);
    let before = recorded(db, of_a_poll).await.len();
    spawn_poller_with(gh, writer, HOUR, HOUR);
    let first = recorded_nth(db, writer, before, of_a_poll).await;
    let second = recorded_nth(db, writer, before + 1, of_a_poll).await;
    [first.body.type_name(), second.body.type_name()]
}

/// Each poll reads the rules in force. What it read is recorded when it
/// differs from the last read, for that repo alone. A read without any
/// required check and one without `review` drop nothing (F6-J64, F6-J65).
#[tokio::test]
async fn a_poll_records_the_required_checks_when_they_changed_and_only_then() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = start(&db).await;
    let _runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let gadgets = RepoName("acme/gadgets".into());
    gh.fake.push(&gadgets, "main", MAIN_HEAD).unwrap();
    enrol_repo(&writer, gadgets.clone()).await;
    enrol(&writer).await;
    until(&writer, |state| {
        state.repos.len() == 2 && state.repos.values().all(|repo| repo.settings.is_some())
    })
    .await;
    let alerts = |writer: &Writer| {
        let state = writer.state();
        let of_rules = |alert: &&Alert| alert.kind == AlertKind::RulesetMismatch;
        let alerts = state.alerts.iter().filter(of_rules);
        alerts.map(|alert| alert.detail.clone()).collect::<Vec<_>>()
    };

    let unchanged = poll_both(&db, &gh, &writer).await;
    require(&gh, &repo(), &["ci", "review"]);
    let gained = poll_both(&db, &gh, &writer).await;
    let after_gain = (held(&writer, &repo()), alerts(&writer));
    let settled = poll_both(&db, &gh, &writer).await;
    require(&gh, &repo(), &[]);
    let emptied = poll_both(&db, &gh, &writer).await;
    let after_empty = (held(&writer, &repo()), alerts(&writer));
    let still_empty = poll_both(&db, &gh, &writer).await;
    gh.fake
        .apply_settings(&repo(), "main", &["ci".into()])
        .await
        .unwrap();
    let without_review = poll_both(&db, &gh, &writer).await;
    let after_return = (held(&writer, &repo()), alerts(&writer));

    let quiet = ["gh.poll", "gh.poll"];
    let news = ["gh.poll", "gh.rules_observed"];
    assert_eq!(
        [
            unchanged,
            gained,
            settled,
            emptied,
            still_empty,
            without_review
        ],
        [quiet, news, quiet, news, quiet, news]
    );
    assert_eq!(
        rules_observed(&db).await,
        [
            rules_of(&repo(), &["ci", "review"]),
            rules_of(&repo(), &[]),
            rules_of(&repo(), &["ci"]),
        ]
    );
    let both = vec!["ci".to_owned(), "review".to_owned()];
    let review = vec!["review".to_owned()];
    let lapsed = |checks: &str| {
        format!("the rules in force on main no longer require {checks}, and the core still does")
    };
    assert_eq!(after_gain, ((both.clone(), vec![]), vec![]));
    assert_eq!(
        after_empty,
        ((both.clone(), both.clone()), vec![lapsed("ci, review")])
    );
    assert_eq!(after_return, ((both, review), vec![lapsed("review")]));
    assert_eq!(held(&writer, &gadgets), (vec!["ci".to_owned()], vec![]));
}

/// One poll of the repo and then of `other`, which has no news. Returns what
/// the poll of the repo recorded.
async fn poll_before(
    db: &TestDb,
    gh: &Arc<Scripted>,
    writer: &Writer,
    other: &RepoName,
) -> Vec<EventBody> {
    let ends = |b: &EventBody| matches!(b, EventBody::GhPoll(poll) if poll.repo == *other);
    let news = |b: &EventBody| of_the_rules(b) || matches!(b, EventBody::GhPrObserved(_));
    let ended = recorded(db, ends).await.len();
    let known = recorded(db, news).await.len();
    spawn_poller_with(gh, writer, HOUR, HOUR);
    recorded_nth(db, writer, ended, ends).await;
    let events = recorded(db, news).await.into_iter().skip(known);
    events.map(|event| event.body).collect()
}

/// Two polls that read the same checks in another order read the same rules.
/// Rules that do change at each poll come with the news of the pull request,
/// which the core judges by the new ones (F6-J64).
#[tokio::test]
async fn rules_that_change_at_each_poll_hold_back_no_news_of_a_pull_request() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    let last = RepoName("acme/zebras".into());
    gh.fake.push(&last, "main", MAIN_HEAD).unwrap();
    enrol_repo(&writer, last.clone()).await;
    until(&writer, |state| {
        state.repos.values().all(|repo| repo.settings.is_some())
    })
    .await;

    let mut polls = Vec::new();
    for (n, checks) in [
        ["ci", "lint"],
        ["lint", "ci"],
        ["ci", "docs"],
        ["ci", "lint"],
    ]
    .iter()
    .enumerate()
    {
        require(&gh, &repo(), checks);
        gh.fake
            .with_world(|world| {
                let pr = &mut world.repos.get_mut(&repo()).unwrap().prs[0];
                pr.changed_files = Some(vec![format!("src/{n}.rs")]);
            })
            .unwrap();
        let of_the_poll = poll_before(&db, &gh, &writer, &last).await;
        let named = of_the_poll.into_iter().map(|body| {
            if let EventBody::GhRulesObserved(rules) = body {
                return rules.required_checks;
            }
            let EventBody::GhPrObserved(seen) = body else {
                unreachable!("{body:?}")
            };
            seen.changed_files.unwrap()
        });
        polls.push(named.collect::<Vec<_>>());
    }

    assert_eq!(
        polls,
        [
            vec![vec!["ci", "lint"], vec!["src/0.rs"]],
            vec![vec!["src/1.rs"]],
            vec![vec!["ci", "docs"], vec!["src/2.rs"]],
            vec![vec!["ci", "lint"], vec!["src/3.rs"]],
        ]
    );
    assert_eq!(
        held(&writer, &repo()),
        (vec!["ci".to_owned(), "lint".to_owned()], vec![])
    );
}

/// The acceptance of issue 80, first half. The repo was enrolled with `ci`
/// alone. Its ruleset gains `review`, and somebody posts `review: success`.
/// The core read the ruleset once, so it took that status for a passed check
/// and armed the head.
#[tokio::test]
async fn a_forged_review_arms_nothing_once_the_ruleset_requires_review() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    require(&gh, &repo(), &["ci", "review"]);
    forge(&gh, "success");

    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_SLOW);
    poll_until(|| gh.count("observe") >= 10).await;

    let open = the_pr(&gh);
    let shown = landing_of(&writer).observation.unwrap().checks;
    let passed = |name: &str| (name.to_owned(), true, Some(Conclusion::Success));
    assert_eq!(
        shown
            .iter()
            .map(|check| (check.name.clone(), check.required, check.conclusion))
            .collect::<Vec<_>>(),
        [passed("ci"), passed("review")]
    );
    assert_eq!(
        (
            open.state,
            open.auto_merge,
            open.queued,
            landing_of(&writer).state
        ),
        (PrState::Open, false, false, LandingState::Open)
    );
    assert_eq!(gh.count("enable_auto_merge"), 0);
    assert_eq!(
        rules_observed(&db).await,
        [rules_of(&repo(), &["ci", "review"])]
    );
    assert_eq!(
        recorded(&db, |b| matches!(b, EventBody::LanderArmRequested(_)))
            .await
            .len(),
        0
    );
}

/// The repo was enrolled with `ci` alone, and a landing STOP holds its green
/// heads. Its ruleset gains `review`: the core reviews each open pull request
/// that a pass would land, and lands those by its verdict.
#[tokio::test]
async fn every_ready_pull_request_is_reviewed_and_lands_once_the_ruleset_requires_review() {
    const HEADS: [&str; 3] = [
        TASK_HEAD,
        PUSHED_HEAD,
        "5555555555555555555555555555555555555555",
    ];
    let number = |n: usize| n as u64 + 1;
    let of = |n: usize| PrRef {
        repo: repo(),
        number: number(n),
    };
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let mut config = standard_tier();
    let choices = config.tiers[&Tier::Standard].clone();
    config.tiers.insert(Tier::Complex, choices);
    let writer = start_with(&db, config).await;
    let _runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    let stop = StopSet {
        scope: StopScope::Landing,
        until: Timestamp(now().0 + 3_600_000),
        reason: "freeze".into(),
    };
    input(&writer, EventBody::StopSet(stop)).await;
    finish_first(&writer, &gh, serde_json::json!([])).await;
    for (n, sha) in HEADS.iter().enumerate().skip(1) {
        let at = add_task(&writer, number(n)).await;
        report_finish_at(&writer, &gh, at, number(n), sha, serde_json::json!([])).await;
    }
    until(&writer, |state| {
        (0..3).all(|n| state.landing(&of(n)).is_some())
    })
    .await;
    gh.fake
        .with_world(|world| {
            let prs = &mut world.repos.get_mut(&repo()).unwrap().prs;
            prs.iter_mut().find(|pr| pr.number == 3).unwrap().draft = true;
        })
        .unwrap();
    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_SLOW);
    until(&writer, |state| {
        (0..3).all(|n| state.landing(&of(n)).unwrap().state == LandingState::Green)
    })
    .await;
    let before = reviews_made(&db).await;

    require(&gh, &repo(), &["ci", "review"]);
    until(&writer, |state| {
        matches!(state.review_due(&of(1)), Some(Err(NoReview::Active { .. })))
    })
    .await;
    let lifted = StopCleared {
        scope: StopScope::Landing,
    };
    input(&writer, EventBody::StopCleared(lifted)).await;
    let polls = gh.count("observe");
    poll_until(|| gh.count("observe") >= polls + 5).await;
    let unreviewed = (
        gh.count("enable_auto_merge"),
        writer.state().landings.iter().map(|l| l.state).collect(),
    );
    for (n, sha) in HEADS.iter().enumerate().take(2) {
        let at = start_review_of(&writer, number(n), sha).await;
        give_notes(&writer, at).await;
    }
    until(&writer, |state| is_done(state, 1) && is_done(state, 2)).await;

    assert_eq!(before, []);
    // The third is a draft.
    let waiting = vec![
        LandingState::Open,
        LandingState::Open,
        LandingState::Refused,
    ];
    assert_eq!(unreviewed, (0, waiting));
    let made = [(1, TASK_HEAD), (2, PUSHED_HEAD)].map(|(pr, sha)| (pr, sha.to_owned()));
    assert_eq!(reviews_made(&db).await, made);
    let mut merged = gh.fake.world().unwrap().repos[&repo()].merged.clone();
    merged.sort_unstable();
    assert_eq!(merged, [1, 2]);
    assert_eq!(
        writer.state().review_due(&of(2)),
        Some(Err(NoReview::Precheck(PrecheckRule::P6)))
    );
    assert_eq!(mismatches(&writer), Vec::<String>::new());
}

/// The pull requests that the core made a review for, with the head of each.
async fn reviews_made(db: &TestDb) -> Vec<(u64, String)> {
    let created = recorded(db, |b| matches!(b, EventBody::JobCreated(_))).await;
    created
        .into_iter()
        .filter_map(|event| {
            let EventBody::JobCreated(job) = event.body else {
                return None;
            };
            let Work::Taskless(review) = job.work else {
                return None;
            };
            let subject = review.work.review()?;
            Some((subject.pr, subject.head_sha.clone()))
        })
        .collect()
}

/// The second half. The core armed the head while the ruleset required `ci`
/// alone. The poll that shows `review` in the ruleset takes that arm back, and
/// a forged status afterwards does not bring it again. That poll records no
/// observation: it read auto-merge on, and recorded after the disarm it would
/// have the core turn off an auto-merge that is off.
#[tokio::test]
async fn an_arm_is_taken_back_once_the_ruleset_requires_review() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    poll_once(&db, &gh, &writer).await;
    poll_once(&db, &gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    let armed = (the_pr(&gh).auto_merge, landing_of(&writer).state);

    require(&gh, &repo(), &["ci", "review"]);
    let before = observations_of(&db, 1).await.len();
    let on_ruleset = poll_once(&db, &gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    let of_that_poll = observations_of(&db, 1).await.len() - before;
    forge(&gh, "success");
    let polls = gh.count("observe");
    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_SLOW);
    poll_until(|| gh.count("observe") >= polls + 10).await;

    assert_eq!(armed, (true, LandingState::Armed));
    assert_eq!((on_ruleset, of_that_poll), ("gh.rules_observed", 0));
    let open = the_pr(&gh);
    assert_eq!(
        (
            open.state,
            open.auto_merge,
            open.queued,
            landing_of(&writer).state
        ),
        (PrState::Open, false, false, LandingState::Open)
    );
    let disarm = LanderDisarm {
        pr: pr(),
        head_sha: TASK_HEAD.into(),
        reason: DisarmReason::Unreviewed,
    };
    let arms = recorded(&db, |b| {
        matches!(
            b,
            EventBody::LanderArmRequested(_)
                | EventBody::LanderDisarmRequested(_)
                | EventBody::LanderDisarmed(_)
        )
    })
    .await;
    assert_eq!(
        arms.iter().map(|e| &e.body).collect::<Vec<_>>(),
        [
            &EventBody::LanderArmRequested(LanderArm {
                pr: pr(),
                head_sha: TASK_HEAD.into(),
            }),
            &EventBody::LanderDisarmRequested(disarm.clone()),
            &read_back(disarm, EntryAtDisarm::NotThere),
        ]
    );
    assert_eq!(
        (
            gh.count("enable_auto_merge"),
            gh.count("disable_auto_merge")
        ),
        (1, 1)
    );
}

/// The core armed the head by the old ruleset. The ruleset gains `review`, and
/// the core takes that arm back while GitHub does what `meanwhile` asks for.
async fn own_arm_taken_back_while(
    db: &TestDb,
    gh: &Arc<Scripted>,
    meanwhile: impl FnOnce(&Scripted),
) -> Writer {
    let mut config = standard_tier();
    let choices = config.tiers[&Tier::Standard].clone();
    config.tiers.insert(Tier::Complex, choices);
    let writer = start_with(db, config).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    finish_first(&writer, gh, serde_json::json!([])).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    input(&writer, observed_green(gh).await).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    set_queue(gh, FakeQueue::Holds);
    require(gh, &repo(), &["ci", "review"]);
    meanwhile(gh);
    input(&writer, rules_of(&repo(), &["ci", "review"])).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::LanderDisarmed(_))).await;
    set_queue(gh, FakeQueue::Runs);
    writer
}

/// A poll comes before the core passes the head, as a review takes minutes.
/// Six more follow, each after the core did what it owes GitHub.
async fn pass_and_poll(gh: &Scripted, writer: &Writer) {
    observe_and_record(gh, writer).await;
    let at = start_review(writer, 1).await;
    give_notes(writer, at).await;
    for _ in 0..6 {
        until(writer, |state| {
            state
                .outbox()
                .iter()
                .all(|intent| intent.effect().is_none())
        })
        .await;
        observe_and_record(gh, writer).await;
    }
}

/// An entry that outlived the disarm hurt an honest head too. Once a poll
/// showed it, the core did not arm the head after the pass. It posted `review`
/// on the head alone, and the queue waited for one on its own commit.
#[tokio::test]
async fn a_head_that_was_queued_during_the_disarm_is_armed_again_after_its_pass_and_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = own_arm_taken_back_while(&db, &gh, |gh| {
        gh.before("disable_auto_merge", |gh| queue_the_head(gh, true));
    })
    .await;

    pass_and_poll(&gh, &writer).await;

    assert_eq!(
        (the_pr(&gh).state, landing_of(&writer).state),
        (PrState::Merged, LandingState::Merged)
    );
    let posted = posted_on(&db).await;
    assert_eq!((posted.len(), posted[0].as_str()), (2, TASK_HEAD));
    assert_eq!((gh.count("dequeue"), gh.count("enable_auto_merge")), (1, 2));
}

/// The same head, whose entry GitHub shows only after the disarm. It waited in
/// the queue for a `review` that never came, and ended as `queue-failed`.
#[tokio::test]
async fn a_head_whose_entry_shows_after_the_disarm_is_armed_again_after_its_pass_and_merges() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let writer = own_arm_taken_back_while(&db, &gh, |_| {}).await;
    queue_the_head(&gh, false);

    pass_and_poll(&gh, &writer).await;

    assert_eq!(
        (the_pr(&gh).state, landing_of(&writer).state),
        (PrState::Merged, LandingState::Merged)
    );
    assert_eq!((gh.count("dequeue"), gh.count("enable_auto_merge")), (1, 2));
}

// ---------- a head that GitHub leaves out of its queue (F6-J90) ----------

/// The log of `db` as if all of it had happened `by` earlier, in a database of
/// its own. The core reads the machine's clock, so a wait of minutes has to
/// lie behind it.
async fn aged(db: &TestDb, by: Span) -> TestDb {
    let old = fc_testkit::test_db().await;
    let mut store = old.store().await;
    let mut state = store.load_state().await.unwrap();
    let earlier = |at: Timestamp| Timestamp(at.0 - by.0);
    // The store makes a tick of its own before each input.
    let is_input = |b: &EventBody| b.kind() == Kind::Input && !matches!(b, EventBody::TickClock(_));
    for mut event in recorded(db, is_input).await {
        if let EventBody::CoreBooted(boot) = &mut event.body {
            boot.at = earlier(boot.at);
        } else if let EventBody::GhPrObserved(seen) = &mut event.body {
            seen.observed_at = earlier(seen.observed_at);
        }
        let input = NewEvent::new(event.actor, event.body);
        let at = earlier(event.recorded_at);
        store.submit(&mut state, at, input).await.unwrap();
    }
    old
}

/// `ci` passes, the core arms the head, and code scanning passes last. The log
/// ends `ago` with a poll of that head, and GitHub says `says` of it. No core
/// runs.
async fn armed_before_the_scan(gh: &Arc<Scripted>, ago: Span, says: MergeState) -> TestDb {
    let db = fc_testkit::test_db().await;
    let (writer, runner) = finish(&db, gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    gh.fake
        .with_world(|world| world.repos.get_mut(&repo()).unwrap().code_scanning = Some(5))
        .unwrap();
    input(&writer, observed_green(gh).await).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    if says == MergeState::Blocked {
        change_the_pr(gh, |pr| pr.kept_out = KeptOut::Held);
    }
    for _ in 0..6 {
        observe_and_record(gh, &writer).await;
    }
    let seen = landing_of(&writer).observation.unwrap();
    assert_eq!(
        (seen.merge_state, seen.auto_merge, seen.queue_entry),
        (says, true, None)
    );
    runner.abort();
    aged(&db, ago).await
}

/// The live case of 2026-12-23: GitHub could merge the head for three minutes,
/// and does not queue it.
async fn passed_over(gh: &Arc<Scripted>) -> TestDb {
    let db = armed_before_the_scan(gh, Span::mins(3), MergeState::Clean).await;
    assert_eq!(the_pr(gh).kept_out, KeptOut::PassedOver);
    db
}

/// The core on the log of `db`, with its effects and its poller.
async fn run_core(db: &TestDb, gh: &Arc<Scripted>) -> Writer {
    let writer = start_with(db, standard_tier()).await;
    tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    spawn_poller_with(gh, &writer, LANDING_FAST, LANDING_SLOW);
    writer
}

async fn until_merged(writer: &Writer) {
    until(writer, |state| {
        state.landing(&pr()).unwrap().state == LandingState::Merged
    })
    .await;
}

/// What the lander asked for and read back, in order.
async fn lander_events(db: &TestDb) -> Vec<String> {
    let of_the_lander = |b: &EventBody| b.type_name().starts_with("lander.");
    let name = |event: Event| {
        if let EventBody::LanderDisarmRequested(e) = event.body {
            format!("disarm for {:?}", e.reason)
        } else {
            event.body.type_name().to_owned()
        }
    };
    let events = recorded(db, of_the_lander).await;
    events.into_iter().map(name).collect()
}

const ARMED_TWICE: [&str; 6] = [
    "lander.arm_requested",
    "lander.armed",
    "disarm for NotQueued",
    "lander.disarmed",
    "lander.arm_requested",
    "lander.armed",
];

#[tokio::test]
async fn a_head_that_github_does_not_queue_after_a_late_scan_is_armed_again_and_merges() {
    let gh = Scripted::new();
    let db = passed_over(&gh).await;

    let writer = run_core(&db, &gh).await;
    until_merged(&writer).await;

    assert_eq!(the_pr(&gh).state, PrState::Merged);
    assert_eq!(lander_events(&db).await, ARMED_TWICE);
    assert_eq!(
        (
            gh.count("enable_auto_merge"),
            gh.count("disable_auto_merge"),
            gh.count("dequeue")
        ),
        (2, 1, 0)
    );
    assert_eq!(writer.state().alerts, []);
}

/// Issue 109: the queue fails the head in seconds, so no poll shows its entry.
/// The core once armed it again at every poll, with no end and no alert.
#[tokio::test]
async fn a_head_that_the_queue_fails_between_two_polls_goes_back_once_and_gets_a_repair() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    set_queue(&gh, FakeQueue::FailsAtOnce);
    let cadence = Some((LANDING_FAST, LANDING_FAST));
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), cadence).await;

    recorded_once(&db, &writer, |b| matches!(b, EventBody::LanderArmed(_))).await;
    until(&writer, |state| {
        state.tasks.values().any(|row| row.fix_of.is_some())
    })
    .await;
    let failed_at = gh.count("observe");
    until(&writer, |_| gh.count("observe") >= failed_at + 8).await;

    assert_eq!(the_pr(&gh).removals, ["failed_checks"; 2]);
    assert_eq!(gh.count("enable_auto_merge"), 2);
    assert_eq!(landing_of(&writer).state, LandingState::QueueFailed);
    let round = &writer.state().tasks[&TaskId(2)];
    let ci = FailedCheck {
        name: GithubText::new("ci"),
        run_id: None,
    };
    let reason = FixReason::QueueRemoval {
        reason: GithubText::new("failed_checks"),
        checks: vec![ci],
    };
    assert_eq!(round.fix_of.as_ref().unwrap().reason, reason);
    let subjects: Vec<Subject> = writer
        .state()
        .alerts
        .iter()
        .map(|a| a.subject.clone())
        .collect();
    assert!(
        !subjects.contains(&Subject::Pr { pr: pr() }),
        "{subjects:?}"
    );
}

/// A poll that GitHub answers in part says less than the one before. That is
/// no news, and nothing changes back when GitHub says it again (issue 105).
#[tokio::test]
async fn an_answer_that_leaves_out_what_github_said_before_is_no_news() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    set_queue(&gh, FakeQueue::FailsAtOnce);
    let cadence = Some((LANDING_FAST, LANDING_FAST));
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), cadence).await;
    until(&writer, |state| {
        state.tasks.values().any(|row| row.fix_of.is_some())
    })
    .await;
    let before = observations_of(&db, 1).await;

    for terse in [true, false, true, false] {
        *gh.terse.lock().unwrap() = terse;
        let polled = gh.count("observe");
        until(&writer, |_| gh.count("observe") >= polled + 3).await;
    }

    assert_eq!(observations_of(&db, 1).await, before);
}

/// The core stops after auto-merge went off and before it is on again. Its
/// second try to arm waits for GitHub at that moment.
#[tokio::test]
async fn a_restart_between_off_and_on_still_arms_the_head_again() {
    let gh = Scripted::new();
    let db = passed_over(&gh).await;
    gh.before("enable_auto_merge", |gh| gh.hang(HOUR));
    gh.fail("enable_auto_merge", api_error());
    let writer = start_with(&db, standard_tier()).await;
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    observe_and_record(&gh, &writer).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectFailed(_))).await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    let between = (the_pr(&gh).auto_merge, landing_of(&writer).state);
    drop(writer);

    gh.answer_again();
    let restarted = run_core(&db, &gh).await;
    until_merged(&restarted).await;

    assert_eq!(between, (false, LandingState::Green));
    assert_eq!(lander_events(&db).await, ARMED_TWICE);
}

/// GitHub queues the head by itself in the moment that the core takes it out,
/// or in the moment that the core arms it again. It merges once either way.
#[tokio::test]
async fn a_head_that_github_queues_while_it_is_armed_again_merges() {
    for (call, dequeued) in [("disable_auto_merge", 1), ("enable_auto_merge", 0)] {
        let gh = Scripted::new();
        let db = passed_over(&gh).await;
        gh.before(call, move |gh| {
            queue_the_head(gh, true);
            // The core reads the entry before the queue has merged it.
            if dequeued > 0 {
                set_queue(gh, FakeQueue::Holds);
                gh.before("dequeue", |gh| set_queue(gh, FakeQueue::Runs));
            }
        });

        let writer = run_core(&db, &gh).await;
        until_merged(&writer).await;

        assert_eq!(lander_events(&db).await, ARMED_TWICE, "{call}");
        assert_eq!(gh.count("dequeue"), dequeued, "{call}");
        assert_eq!(gh.fake.world().unwrap().repos[&repo()].merged, [1]);
        assert_eq!(writer.state().alerts, []);
    }
}

/// The second case of the live trial: every check is green, and a rule that no
/// check shows holds the head. Another arm frees nothing, so the core asks for
/// a person.
#[tokio::test]
async fn a_head_that_github_blocks_for_a_quarter_raises_an_alert_and_keeps_its_arm() {
    let gh = Scripted::new();
    let db = armed_before_the_scan(&gh, Span::mins(16), MergeState::Blocked).await;
    let calls = gh.count("disable_auto_merge");

    let writer = run_core(&db, &gh).await;
    until(&writer, |state| !state.alerts.is_empty()).await;

    let state = writer.state();
    let kinds: Vec<AlertKind> = state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(kinds, [AlertKind::PrNotQueued]);
    assert_eq!(state.can_unstick(TaskId(1)), Ok(()));
    assert_eq!(
        (gh.count("disable_auto_merge"), the_pr(&gh).auto_merge),
        (calls, true)
    );
}

// ---------- a head that the core knows and did not see yet (F6-J96) ----------

/// T-1's PR is red at `TASK_HEAD`, and an `unstick` gave the row a second
/// attempt. No poller runs.
async fn red_with_a_second_attempt(
    db: &TestDb,
    gh: &Arc<Scripted>,
) -> (Writer, tokio::task::JoinHandle<()>, AttemptRef) {
    gh.fake
        .with_world(|world| {
            world.repos.get_mut(&repo()).unwrap().ci = fc_github::CiScript {
                checks: vec![("ci".into(), Conclusion::Failure)],
                polls: 0,
            };
        })
        .unwrap();
    let (writer, runner) = finish(db, gh, serde_json::json!([]), None).await;
    recorded_once(db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    observe_and_record(gh, &writer).await;
    assert_eq!(landing_of(&writer).state, LandingState::Red);
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "ci is red".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
    let second = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    (writer, runner, second)
}

/// What the core did about the open PR of a row that ended, and what is left.
#[derive(Debug, PartialEq)]
struct Closing {
    calls: Vec<&'static str>,
    pr: PrState,
    auto_merge: bool,
    queued: bool,
    record: LandingState,
    close: Option<Close>,
    /// The head and the merge commit of each `pr.closed`.
    read_backs: Vec<(String, Option<String>)>,
}

fn drop_first() -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "nobody needs it".into(),
    })
}

/// T-1 waits for its next attempt behind its red PR.
async fn queued_behind_its_pr(
    db: &TestDb,
    gh: &Arc<Scripted>,
) -> (Writer, tokio::task::JoinHandle<()>) {
    let (writer, runner, second) = red_with_a_second_attempt(db, gh).await;
    let death = DeathReported {
        host_id: HostId("h1".into()),
        at: second,
        cause: Cause::Network,
        exit: Exit::default(),
        limit_reset_at: None,
        schema_errors: vec![],
        wip_push: None,
        raw_tail_ref: None,
    };
    input(&writer, EventBody::DeathReported(death)).await;
    (writer, runner)
}

async fn read_backs_of_closes(db: &TestDb) -> Vec<(String, Option<String>)> {
    let of_a_close = |event: Event| {
        let EventBody::PrClosed(closed) = event.body else {
            return None;
        };
        Some((closed.close.head_sha, closed.merge_commit_sha))
    };
    let events = recorded(db, |b| matches!(b, EventBody::PrClosed(_))).await;
    events.into_iter().filter_map(of_a_close).collect()
}

/// The calls on the PR from the `start`th call on.
fn calls_on_the_pr(gh: &Scripted, start: usize) -> Vec<&'static str> {
    let calls = gh.calls().split_off(start).into_iter();
    let on_the_pr = ["arm_state", "disable_auto_merge", "dequeue", "close_pr"];
    calls.filter(|call| on_the_pr.contains(call)).collect()
}

/// Somebody drops T-1 while GitHub does what `meanwhile` asks for.
async fn dropped_while(meanwhile: impl FnOnce(&Scripted)) -> Closing {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = queued_behind_its_pr(&db, &gh).await;
    let before = gh.calls().len();
    meanwhile(&gh);
    input(&writer, drop_first()).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrClosed(_))).await;
    let calls = calls_on_the_pr(&gh, before);
    observe_and_record(&gh, &writer).await;

    let state = writer.state();
    assert!(state.tasks[&TaskId(1)].state.is_terminal());
    assert_eq!(state.tasks[&TaskId(1)].prs, [pr()]);
    let world = gh.fake.world().unwrap();
    assert!(world.repos[&repo()].branches.contains_key("task/T-1"));
    let pr = the_pr(&gh);
    let record = landing_of(&writer);
    Closing {
        calls,
        pr: pr.state,
        auto_merge: pr.auto_merge,
        queued: pr.queued,
        record: record.state,
        close: record.close,
        read_backs: read_backs_of_closes(&db).await,
    }
}

fn closed_after(calls: &[&'static str]) -> Closing {
    Closing {
        calls: calls.to_vec(),
        pr: PrState::Closed,
        auto_merge: false,
        queued: false,
        record: LandingState::Closed,
        close: None,
        read_backs: vec![(TASK_HEAD.into(), None)],
    }
}

fn merged_after(calls: &[&'static str]) -> Closing {
    Closing {
        pr: PrState::Merged,
        record: LandingState::Merged,
        close: Some(Close::MergedFirst),
        read_backs: vec![(TASK_HEAD.into(), Some(MERGE_COMMIT.into()))],
        ..closed_after(calls)
    }
}

/// Group 12 of flow 6 §3.5. The branch stays.
#[tokio::test]
async fn the_open_pr_of_a_dropped_row_is_closed() {
    let after = dropped_while(|_| {}).await;

    assert_eq!(after, closed_after(&["arm_state", "arm_state", "close_pr"]));
}

/// Somebody armed it, and GitHub holds it in the queue. A close that left both
/// could still merge.
#[tokio::test]
async fn a_queued_pr_of_a_dropped_row_leaves_the_queue_before_it_is_closed() {
    let after = dropped_while(|gh| {
        set_queue(gh, FakeQueue::Holds);
        queue_the_head(gh, true);
    })
    .await;

    assert_eq!(
        after,
        closed_after(&[
            "arm_state",
            "disable_auto_merge",
            "arm_state",
            "dequeue",
            "arm_state",
            "close_pr"
        ])
    );
}

/// GitHub was first: before the core read the PR, or between that read and the
/// close. The row stays dropped, and its record says that the work landed.
#[tokio::test]
async fn a_pr_that_merges_before_the_close_is_read_back_as_merged() {
    let before_the_read = dropped_while(merge_the_head).await;
    let before_the_close = dropped_while(|gh| gh.before("close_pr", merge_the_head)).await;

    assert_eq!(before_the_read, merged_after(&["arm_state", "arm_state"]));
    assert_eq!(
        before_the_close,
        merged_after(&["arm_state", "arm_state", "close_pr"])
    );
}

/// The request names the head that the core knew.
#[tokio::test]
async fn a_head_pushed_just_before_the_close_is_the_one_that_is_recorded() {
    let after = dropped_while(|gh| {
        gh.before("close_pr", |gh| {
            gh.fake.push(&repo(), "task/T-1", PUSHED_HEAD).unwrap();
        });
    })
    .await;

    assert_eq!(
        after,
        Closing {
            read_backs: vec![(PUSHED_HEAD.into(), None)],
            ..closed_after(&["arm_state", "arm_state", "close_pr"])
        }
    );
}

#[tokio::test]
async fn a_pr_that_somebody_closed_first_is_not_closed_again() {
    let after = dropped_while(|gh| change_the_pr(gh, |pr| pr.state = PrState::Closed)).await;

    assert_eq!(after, closed_after(&["arm_state", "arm_state"]));
}

/// The core does not know whether GitHub did it, so it reads again.
#[tokio::test]
async fn a_close_whose_answer_is_lost_is_read_back_and_not_sent_again() {
    let after = dropped_while(|gh| gh.lose("close_pr")).await;

    assert_eq!(
        after,
        closed_after(&[
            "arm_state",
            "arm_state",
            "close_pr",
            "arm_state",
            "arm_state"
        ])
    );
}

fn open_again(gh: &Scripted, at: &str) {
    change_the_pr(gh, |pr| {
        pr.state = PrState::Open;
        pr.reopened_at = Some(at.into());
    });
}

/// The core closed it and does not know that. Whoever opened it again since
/// then, and queued it, keeps it open and in the queue.
#[tokio::test]
async fn a_pr_that_somebody_opens_again_after_a_lost_answer_is_not_closed_once_more() {
    let after = dropped_while(|gh| {
        set_queue(gh, FakeQueue::Holds);
        gh.lose("close_pr");
        gh.before("close_pr", |gh| {
            gh.before("arm_state", |gh| {
                open_again(gh, "2999-01-01T00:00:00Z");
                queue_the_head(gh, false);
            });
        });
    })
    .await;

    assert_eq!(
        after,
        Closing {
            pr: PrState::Open,
            queued: true,
            record: LandingState::Queued,
            ..closed_after(&["arm_state", "arm_state", "close_pr", "arm_state"])
        }
    );
}

#[tokio::test]
async fn a_pr_that_somebody_opened_again_before_the_drop_is_closed() {
    let after = dropped_while(|gh| open_again(gh, "2026-01-01T00:00:00Z")).await;

    assert_eq!(after, closed_after(&["arm_state", "arm_state", "close_pr"]));
}

/// Somebody gave the linked pull request another base. The new result updates
/// it, and P2 refuses its base.
#[tokio::test]
async fn a_linked_pr_with_another_base_is_updated_and_gets_no_second_one() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner, second) = red_with_a_second_attempt(&db, &gh).await;
    change_the_pr(&gh, |pr| pr.base = "release".into());

    report_finish_at(&writer, &gh, second, 1, PUSHED_HEAD, serde_json::json!([])).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrUpdated(_))).await;

    assert_eq!(gh.count("create_pr"), 1);
    let world = gh.fake.world().unwrap();
    assert_eq!(world.repos[&repo()].prs.len(), 1);
    assert_eq!(writer.state().tasks[&TaskId(1)].prs, [pr()]);
}

/// Somebody merged the pull request into `release`, so the work is not on
/// `main`. The next run opens a second pull request (F6-J186, issue 121).
#[tokio::test]
async fn a_pr_merged_into_another_branch_waits_for_an_unstick_that_opens_a_new_one() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    change_the_pr(&gh, |pr| pr.base = "release".into());
    merge_the_head(&gh);

    assert_eq!(poll_once(&db, &gh, &writer).await, "gh.pr_observed");
    let shown = status_of_core(&writer).await.tasks[0].clone();
    let alerts = alert_kinds(&writer.state());
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "main needs it".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
    let second = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    report_finish_at(&writer, &gh, second, 1, PUSHED_HEAD, serde_json::json!([])).await;
    recorded_nth(&db, &writer, 1, |b| matches!(b, EventBody::PrOpened(_))).await;

    assert_eq!(
        (shown.state.as_str(), shown.prs[0].landing_state.as_str()),
        ("running", "merged-elsewhere")
    );
    assert_eq!(alerts, [AlertKind::PrMergedElsewhere]);
    let repo = repo();
    assert_eq!(
        writer.state().tasks[&TaskId(1)].prs,
        [PrRef { repo, number: 2 }]
    );
}

/// GitHub deletes the branch with the merge into `release`. So a run that starts
/// from `main` finds no branch, and the core asks whether `main` has the work.
#[tokio::test]
async fn a_task_merged_into_another_branch_ends_without_a_push_only_once_main_has_the_work() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    change_the_pr(&gh, |pr| pr.base = "release".into());
    merge_the_head(&gh);
    let set_branch = |name: &str, head: Option<&str>| {
        let change = |world: &mut fc_github::World| {
            let branches = &mut world.repos.get_mut(&repo()).unwrap().branches;
            branches.remove(name);
            branches.extend(head.map(|head| (name.to_owned(), head.to_owned())));
        };
        gh.fake.with_world(change).unwrap();
    };
    set_branch("task/T-1", None);
    assert_eq!(poll_once(&db, &gh, &writer).await, "gh.pr_observed");
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "look again".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let current = |state: &fc_domain::State| {
        let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
        AttemptRef {
            job_id: job.job_id,
            attempt: attempt.no,
        }
    };
    let second = current(&writer.state());

    report_unnamed(&writer, second, MAIN_HEAD, true).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::ResultRefused(_))).await;
    let asked = gh.count("has_commit");
    until(&writer, |state| current(state) != second).await;
    set_branch("main", Some(MERGE_COMMIT));
    report_unnamed(&writer, current(&writer.state()), MAIN_HEAD, true).await;

    until(&writer, |state| is_done(state, 1)).await;
    // The merge commit and the head, and then the merge commit alone.
    assert_eq!((asked, gh.count("has_commit")), (2, 3));
    assert_eq!(gh.count("create_pr"), 1);
}

/// Commits of its own decide on the result, so what was merged elsewhere is no
/// question then.
#[tokio::test]
async fn a_branch_with_unmerged_commits_costs_no_question_about_the_merge_elsewhere() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = finish(&db, &gh, serde_json::json!([]), None).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrOpened(_))).await;
    change_the_pr(&gh, |pr| pr.base = "release".into());
    merge_the_head(&gh);
    assert_eq!(poll_once(&db, &gh, &writer).await, "gh.pr_observed");
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "look again".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
    let second = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };

    report_unnamed(&writer, second, MAIN_HEAD, false).await;
    let read = recorded_nth(&db, &writer, 0, |b| matches!(b, EventBody::BranchRead(_))).await;

    let EventBody::BranchRead(read) = read.body else {
        panic!("not a read: {read:?}");
    };
    assert_eq!(read.head.map(|head| head.unmerged), Some(true));
    assert!(!read.lacks_merged);
    assert_eq!(gh.count("has_commit"), 0);
}

/// GitHub refused the pull request of T-1, and then the row ended. A person
/// opens one from its branch by hand. A log of an older core can also hold
/// failures from after the end, as long as that core still owed the call.
#[tokio::test]
async fn a_pr_that_a_person_opens_from_the_branch_of_an_ended_row_is_left_alone() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    for _ in 0..12 {
        gh.fail("create_pr", GitHubError::Refused("no commits".into()));
    }
    let writer = start_with(&db, standard_tier()).await;
    let runner = tokio::spawn(effects::run(gh.clone(), writer.clone(), vec!["ci".into()]));
    enrol(&writer).await;
    until(&writer, settings_applied).await;
    let first = dispatch_one(&writer).await;
    report_finish(&writer, &gh, first, 1, serde_json::json!([])).await;
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    tokio::time::resume();
    let unlinked = status_of_core(&writer).await.tasks[0].unlinked_pr.clone();
    assert_eq!(unlinked, "");
    let unstick = TaskUnstuck {
        task_id: TaskId(1),
        reason: "decide first".into(),
        surgery_id: None,
    };
    input(&writer, EventBody::TaskUnstuck(unstick)).await;
    let state = writer.state();
    let (job, attempt) = state.current_attempt(&state.tasks[&TaskId(1)]).unwrap();
    let second = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    let undecided = serde_json::json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let verified = serde_json::json!([]);
    attest_result(&writer, second, 1, TASK_HEAD, undecided, verified).await;
    assert!(writer.state().tasks[&TaskId(1)].state.is_terminal());
    let unlinked = status_of_core(&writer).await.tasks[0].unlinked_pr.clone();
    assert_eq!(unlinked, "a pull request from task/T-1 may be open");
    let by_hand = NewPr {
        repo: repo(),
        head: "task/T-1".into(),
        base: "main".into(),
        title: "By hand".into(),
        body: "A person wrote this.".into(),
    };
    gh.fake.create_pr(&by_hand).await.unwrap();
    let before = the_pr(&gh);
    let calls = gh.calls().len();
    let retry = || {
        EventBody::EffectRetried(EffectRetried {
            reason: "try again".into(),
        })
    };

    input(&writer, retry()).await;
    let of_an_older_core = EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at: first,
        },
        refusals: 12,
        failing_s: 1_100,
        reason: "GitHub refused the call: no commits".into(),
    };
    input(&writer, EventBody::EffectFailed(of_an_older_core)).await;
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    drop(writer);
    let writer = run_core(&db, &gh).await;
    input(&writer, retry()).await;
    tokio::time::pause();
    // The runner has had its turn long before the poller read twice.
    poll_until(|| gh.count("observe") > 2).await;

    let on_a_pr = ["find_open_pr", "create_pr", "update_pr", "close_pr"];
    let made: Vec<_> = gh.calls().split_off(calls);
    assert_eq!(
        made.iter().filter(|c| on_a_pr.contains(c)).count(),
        0,
        "{made:?}"
    );
    let after = the_pr(&gh);
    assert_eq!(
        (after.state, after.title, after.body),
        (PrState::Open, before.title, before.body)
    );
    assert_eq!(writer.state().tasks[&TaskId(1)].prs, []);
    assert_eq!(effect_alerts(&writer.state()), []);
}

/// GitHub is away for a while, in each step of the close.
#[tokio::test]
async fn a_close_that_github_does_not_answer_is_tried_again() {
    let after = dropped_while(|gh| {
        gh.fail("arm_state", api_error());
        gh.fail("close_pr", api_error());
    })
    .await;

    assert_eq!(
        after,
        closed_after(&[
            "arm_state",
            "arm_state",
            "arm_state",
            "close_pr",
            "arm_state",
            "arm_state",
            "close_pr"
        ])
    );
}

#[tokio::test]
async fn a_close_that_github_refuses_is_given_up_and_done_after_a_retry() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner) = queued_behind_its_pr(&db, &gh).await;
    until(&writer, |state| {
        state.outbox().iter().all(|i| i.effect().is_none())
    })
    .await;
    for _ in 0..12 {
        gh.fail("close_pr", not_found());
    }
    gh.hold_clock_for(&writer);
    tokio::time::pause();
    input(&writer, drop_first()).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::EffectGivenUp(_))).await;
    // The wait shows that no try follows.
    tokio::time::sleep(Duration::from_hours(24)).await;
    let given_up = (
        gh.count("close_pr"),
        the_pr(&gh).state,
        effect_alerts(&writer.state()),
    );

    let retry = EffectRetried {
        reason: "the token has the scope now".into(),
    };
    input(&writer, EventBody::EffectRetried(retry)).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrClosed(_))).await;

    let alert = Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Pr { pr: pr() },
        detail: format!(
            "close the pull request of T-1, which has ended (given up at {}; `core effect retry \
             --reason <text>` tries it again): GitHub answered 404: {{\"message\":\"Not \
             Found\"}}",
            given_up_at(&db).await
        ),
    };
    assert_eq!(given_up, (12, PrState::Open, vec![alert]));
    assert_eq!(gh.count("close_pr"), 13);
    assert_eq!(the_pr(&gh).state, PrState::Closed);
    assert_eq!(effect_alerts(&writer.state()), []);
}

fn is_at(state: &fc_domain::State, head: &str) -> bool {
    state.landing(&pr()).unwrap().head_sha == head
}

/// The live case of 2026-12-23: the worker repaired a red PR, and the core
/// read GitHub 4 min 18 s after its result. No cadence is due in this test,
/// so the second read is the one that the result asks for.
#[tokio::test]
async fn a_repaired_head_of_a_red_pr_is_read_once_and_at_once_after_the_result() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner, second) = red_with_a_second_attempt(&db, &gh).await;
    assert_eq!(poll_once(&db, &gh, &writer).await, "gh.poll");

    report_finish_at(&writer, &gh, second, 1, PUSHED_HEAD, serde_json::json!([])).await;
    until(&writer, |state| is_at(state, PUSHED_HEAD)).await;

    assert_eq!(gh.count("observe"), 2);
}

/// GitHub shows the push late. Once it shows it, the PR is red again and at
/// rest, with the attempt that attested its head still the current one.
#[tokio::test]
async fn an_attested_head_is_read_fast_until_github_shows_it_and_slowly_after_that() {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, _runner, second) = red_with_a_second_attempt(&db, &gh).await;
    spawn_poller_with(&gh, &writer, LANDING_FAST, LANDING_SLOW);

    attest_finish(&writer, second, 1, PUSHED_HEAD, serde_json::json!([])).await;
    let reported = gh.count("observe");
    until(&writer, |_| gh.count("observe") >= reported + 5).await;
    gh.fake.push(&repo(), "task/T-1", PUSHED_HEAD).unwrap();
    until(&writer, |state| is_at(state, PUSHED_HEAD)).await;
    let resting = wait_at_rest(&gh, &writer).await;

    assert_eq!(landing_of(&writer).state, LandingState::Red);
    assert!(resting >= LANDING_SLOW, "{resting:?}");
}

/// The gaps between the first three reads of a core that starts `ago` after
/// the result, while GitHub never shows the attested head.
async fn gaps_with_a_lost_push(ago: Span) -> Vec<u128> {
    let db = fc_testkit::test_db().await;
    let gh = Scripted::new();
    let (writer, runner, second) = red_with_a_second_attempt(&db, &gh).await;
    attest_finish(&writer, second, 1, PUSHED_HEAD, serde_json::json!([])).await;
    recorded_once(&db, &writer, |b| matches!(b, EventBody::PrUpdated(_))).await;
    runner.abort();
    drop(writer);
    let later = start_with(&aged(&db, ago).await, standard_tier()).await;
    tokio::time::pause();
    spawn_poller(&gh, &later);
    until(&later, |_| gh.count("observe") >= 3).await;
    assert!(is_at(&later.state(), TASK_HEAD));
    gh.gap_secs("observe")[..2].to_vec()
}

#[tokio::test]
async fn a_head_that_github_has_not_shown_for_eight_minutes_is_read_fast() {
    assert_eq!(gaps_with_a_lost_push(Span::mins(8)).await, [1, 1]);
}

#[tokio::test]
async fn a_head_that_github_has_not_shown_for_eleven_minutes_is_read_slowly() {
    assert_eq!(gaps_with_a_lost_push(Span::mins(11)).await, [10, 10]);
}
