//! Flow 2 §11, flow 5 §5 and flow 8 §3: a question, a steer, a redesign and a repair go
//! from end to end through a real core and a real daemon, which die on the way. Whatever
//! died, the tasks, the decisions, the jobs and what GitHub has are those of a run
//! without a fault.
//!
//! Each flow is written once. It runs without a fault, with a core that dies at each
//! point of a list, and with a daemon and a core that die at the runs of a list while a
//! hard STOP is on, so that nothing starts before the user clears it. A path that is the
//! same in two flows has its deaths in one of them.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::rig::*;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::decision::{DecisionState, Person, RulingSource};
use fc_domain::model::{Cause, Conclusion, JobKind, JobState, StopScope, TaskState};
use fc_domain::replay::fold;
use fc_domain::state::{AttemptState, Job, State};
use fc_domain::{AttemptRef, Event, EventBody, RepoName, TaskId};
use fc_store::Store;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::ops::RangeInclusive;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// The time of a whole test. nextest shows no log of the core or of the daemon when it
/// ends one. It does so after 120 s, and after 300 s with the `mutants` profile, where
/// the build for a mutant comes first and these tests all run side by side.
fn test_max() -> Duration {
    let is_of_mutants = std::env::var("NEXTEST_PROFILE").is_ok_and(|name| name == "mutants");
    Duration::from_secs(if is_of_mutants { 200 } else { 100 })
}

/// The folder with a file for each attempt, which has a line for each of its processes.
const SPAWNED: &str = "spawned";
/// The folder with a file for each attempt, which has what the run says last.
const SAYS: &str = "says";

/// What dies while a flow runs.
enum Faults {
    Nothing,
    /// A core at each of these points, one after another.
    Cores(&'static [&'static str]),
    /// A daemon at each of these points, one after another.
    Daemons(&'static [&'static str]),
    /// At each of these runs of the flow, counted from 1: the daemon while the run goes
    /// on, then the core before its result comes, and then the daemon that has the result.
    AtRuns(&'static [usize]),
}

/// The log at one moment.
struct Seen {
    events: Vec<Event>,
    state: State,
    /// Where the core that runs dies.
    armed: Option<&'static str>,
    /// A daemon has still to die.
    is_daemon_armed: bool,
    /// The number of the last event before a daemon died.
    daemon_died: u64,
}

impl Seen {
    fn last(&self, name: &str) -> u64 {
        let mut events = self.events.iter().rev();
        let event = events.find(|event| event.body.type_name() == name);
        event.map_or(0, |event| event.seq)
    }

    fn count(&self, name: &str) -> usize {
        count(&self.events, |body| body.type_name() == name)
    }

    fn is_done(&self, task: u64) -> bool {
        let row = self.state.tasks.get(&TaskId(task));
        row.is_some_and(|row| matches!(row.state, TaskState::Done { .. }))
    }

    /// The core that runs and the daemon that runs know each other.
    fn is_linked(&self) -> bool {
        self.last("host.registered") > self.daemon_died.max(self.last("core.booted"))
    }

    /// Nothing runs, nothing is owed to a host or to GitHub, and all that had to die did.
    fn is_at_rest(&self) -> bool {
        let is_active = |job: &Job| job.state == JobState::Active;
        !self.state.jobs.values().any(is_active)
            && self.state.outbox().is_empty()
            && self.armed.is_none()
            && !self.is_daemon_armed
    }

    /// The last job of this kind.
    fn job(&self, kind: JobKind) -> &Job {
        let mut jobs = self.state.jobs.values().rev();
        jobs.find(|job| job.kind() == kind).unwrap()
    }
}

/// The run of this kind of job, and of this task when several are possible.
type Who = (JobKind, Option<u64>);

/// What a run does last.
enum Last<'a> {
    Says(String),
    /// It pushes a commit to this branch and says so. Never before it runs, because
    /// nobody else may push there.
    Pushes(&'a str),
}

struct Factory {
    rig: Rig,
    /// One connection for every look at the log.
    store: Store,
    /// Where cores still have to die. The one that runs is armed with the first.
    points: VecDeque<&'static str>,
    /// Where daemons still have to die, in the same way.
    daemon_points: VecDeque<&'static str>,
    /// The runs at which the daemon and the core die.
    fatal_runs: &'static [usize],
    /// How many runs of the flow have begun to end.
    runs: usize,
    daemon_died: u64,
    /// The number of the `stop.set` that holds every launch now.
    stopped: Option<u64>,
    commands: u32,
    pushes: u32,
    /// What the test waits for, and what the log had at the last look.
    waits_for: String,
    happened: Vec<&'static str>,
}

impl Factory {
    /// The core requires `checks`. Every run plays the same script, whose end comes from
    /// a file of the attempt. So a line reaches the one attempt that it is for.
    async fn start(checks: &str, faults: Faults) -> Self {
        let none: &[&str] = &[];
        let (points, daemon_points, fatal_runs) = match faults {
            Faults::Nothing => (none, none, &[][..]),
            Faults::Cores(points) => (points, none, &[][..]),
            Faults::Daemons(points) => (none, points, &[][..]),
            Faults::AtRuns(runs) => (none, none, runs),
        };
        let tiers = format!("{COMPLEX}{}", COMPLEX.replace("complex", "frontier"));
        let runtime = "[runtimes.fake]\nbin = \"{fake}\"\nslots = 4\n";
        let kill_at = [points.first().copied(), daemon_points.first().copied()];
        let rig = Rig::armed(checks, &tiers, runtime, kill_at).await;
        let store = rig.h.db.store().await;
        for folder in [SPAWNED, SAYS] {
            std::fs::create_dir(rig.path(folder)).unwrap();
        }
        let mut factory = Self {
            rig,
            store,
            points: points.iter().copied().collect(),
            daemon_points: daemon_points.iter().copied().collect(),
            fatal_runs,
            runs: 0,
            daemon_died: 0,
            stopped: None,
            commands: 0,
            pushes: 0,
            waits_for: String::new(),
            happened: Vec::new(),
        };
        factory.push("master");
        factory
    }

    /// Starts the next core or daemon when the last one died where it was armed to.
    async fn go_on(&mut self) {
        if self.rig.h.exited() {
            let log = self.rig.h.log();
            assert_died_at(self.points.pop_front(), &log);
            self.rig.h.start(self.points.front().copied()).await;
        }
        if self.rig.daemon.try_wait().unwrap().is_some() {
            let log = self.rig.daemon_log();
            assert_died_at(self.daemon_points.pop_front(), &log);
            self.next_daemon().await;
        }
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Seen) -> bool) -> Seen {
        what.clone_into(&mut self.waits_for);
        loop {
            self.go_on().await;
            let events = self.store.load_events().await.unwrap();
            self.happened = types(&events);
            let seen = Seen {
                state: fold(&events),
                events,
                armed: self.points.front().copied(),
                is_daemon_armed: !self.daemon_points.is_empty(),
                daemon_died: self.daemon_died,
            };
            if done(&seen) {
                return seen;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The test ran out of time.
    fn is_late(&self) -> ! {
        panic!(
            "no {} within {:?}; armed: {:?} {:?}\ncore:\n{}\ndaemon:\n{}\nevents: {:?}",
            self.waits_for,
            test_max(),
            self.points,
            self.daemon_points,
            self.rig.h.log(),
            self.rig.daemon_log(),
            self.happened,
        );
    }

    /// A person gives a command. Without an answer the CLI sends the same key again. A
    /// host is there, so a launch that follows from it is of the same transaction.
    async fn command(&mut self, token: &str, line: &str) {
        self.commands += 1;
        let line = format!("{line} --idem-key command-{}", self.commands);
        let line: Vec<&str> = line.split(' ').collect();
        loop {
            self.until("host", Seen::is_linked).await;
            self.waits_for = format!("answer to {line:?}");
            let Err(why) = self.rig.h.cli_with(token, &line).await else {
                return;
            };
            assert!(!self.points.is_empty(), "{line:?}: {why}");
            // A core that lives refused the command, and then this wait has no end.
            self.waits_for = format!("death of the core after {line:?}: {why}");
            while !self.rig.h.exited() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            self.go_on().await;
        }
    }

    fn ci_ends_as(&self, conclusion: Conclusion) {
        let set = |world: &mut fc_github::World| {
            let repo = world.repos.get_mut(&RepoName::from(REPO));
            repo.unwrap().ci.checks = vec![("ci".into(), conclusion)];
        };
        self.rig.h.fake.with_world(set).unwrap();
    }

    async fn add_task(&mut self, title: &str, more: &str) {
        let text = self.rig.path("task.json");
        std::fs::write(&text, self.script()).unwrap();
        let files = format!("{title}/**");
        let line = format!(
            "task add --repo {REPO} --title {title} --maintenance --priority P2 \
             --footprint-area {title} --tags linux --footprint-files {files} --text-file {text}{more}"
        );
        self.command("operator.token", &line).await;
    }

    /// What every run plays.
    fn script(&self) -> String {
        let [spawned, says] = [SPAWNED, SAYS].map(|name| self.rig.path(name));
        let init = json!({"type": "system", "subtype": "init", "session_id": "s1",
            "model": "fake-model", "tools": ["Read"]});
        let steps = json!([{"emit": init}, {"await": format!("{says}/{{run}}")}]);
        json!({"spawn_log": format!("{spawned}/{{run}}"), "steps": steps}).to_string()
    }

    /// One more commit on `branch`. Returns it.
    fn push(&mut self, branch: &str) -> String {
        self.pushes += 1;
        let seed = self.rig.work.path().join("seed");
        std::fs::write(seed.join("fake-script.json"), self.script()).unwrap();
        std::fs::write(seed.join("change"), format!("{}\n", self.pushes)).unwrap();
        git(&seed, &["add", "fake-script.json", "change"]);
        git(&seed, &["commit", "-q", "-m", "a change"]);
        let to = format!("HEAD:refs/heads/{branch}");
        git(&seed, &["push", "-q", "origin", &to]);
        git(&seed, &["rev-parse", "HEAD"])
    }

    // ---------- a hard STOP ----------

    async fn stop(&mut self) {
        let line = "stop set --scope hard --until 2h --reason reboot";
        self.command("user.token", line).await;
        let seen = self.until("STOP", |seen| seen.last("stop.set") > 0).await;
        self.stopped = Some(seen.last("stop.set"));
    }

    /// Clears the STOP that is on, once it holds a launch.
    async fn clear_once_it_holds(&mut self) {
        let Some(set) = self.stopped else {
            return;
        };
        self.until("launch that the STOP holds", |seen| {
            let mut later = seen.events.iter().filter(|event| event.seq > set);
            let is_launch = |event: &&Event| matches!(event.body, EventBody::AttemptCreated(_));
            let launch = later.clone().find(is_launch);
            assert!(launch.is_none(), "under the STOP of {set}: {launch:?}");
            let is_held = |body: &EventBody| {
                matches!(body, EventBody::QueueHeld(held)
                    if matches!(&held.binding, Binding::Stop { scope: StopScope::Hard, .. }))
            };
            later.any(|event| is_held(&event.body))
        })
        .await;
        self.clear().await;
    }

    async fn clear(&mut self) {
        if self.stopped.take().is_some() {
            self.command("user.token", "stop clear --scope hard").await;
        }
    }

    // ---------- a run ----------

    /// Waits until an attempt of `who` runs, and the core and the daemon that are up
    /// know of it. No process of an earlier attempt of its job is left then.
    async fn runs(&mut self, (kind, task): Who) -> AttemptRef {
        let live = |seen: &Seen| {
            let mut live = seen.state.live_attempts();
            let of_it = live.find(|(job, _)| {
                job.kind() == kind && (task.is_none() || job.task_id() == task.map(TaskId))
            });
            let (job, attempt) = of_it?;
            (seen.is_linked() && attempt.state == AttemptState::Running).then_some(AttemptRef {
                job_id: job.job_id,
                attempt: attempt.no,
            })
        };
        let what = format!("run of the {kind} {task:?}");
        let seen = self.until(&what, |seen| live(seen).is_some()).await;
        let at = live(&seen).unwrap();
        let work_root = self.rig.work.path().join("work");
        for attempt in 1..at.attempt {
            let earlier = AttemptRef { attempt, ..at };
            let left = processes_of_run(&work_root, earlier);
            assert_eq!(left, Vec::<String>::new(), "{earlier} beside {at}");
        }
        at
    }

    /// The next run of the flow is of `who`, and ends with `last`.
    async fn ends(&mut self, who: Who, last: Last<'_>) {
        self.runs += 1;
        self.clear_once_it_holds().await;
        let mut at = self.runs(who).await;
        if !self.fatal_runs.contains(&self.runs) {
            self.does(who, at, last);
            return self.is_applied(who, at).await;
        }
        self.stop().await;
        self.the_daemon_dies().await;
        self.clear_once_it_holds().await;
        at = self.runs(who).await;
        self.stop().await;
        self.rig.h.stop().await;
        self.does(who, at, last);
        self.waits_for = format!("end of the process of {at}");
        let record = self
            .rig
            .path(&format!("state/attempts/{}.json", file_of(at)));
        while !std::fs::read_to_string(&record)
            .unwrap()
            .contains(r#""phase":"ended""#)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.the_daemon_dies().await;
        self.rig.h.start(None).await;
        self.is_applied(who, at).await;
    }

    fn does(&mut self, (kind, _): Who, at: AttemptRef, last: Last<'_>) {
        let line = match last {
            Last::Says(line) => line,
            Last::Pushes(branch) => {
                let head = self.push(branch);
                let branch = json!({"name": branch, "head_sha": head});
                let payload = json!({"outcome": "finish", "branch": branch});
                result_line_of(&kind.to_string(), &payload)
            }
        };
        // The run sees the whole line or no file.
        let said = self.rig.path(&format!("{SAYS}/{}", file_of(at)));
        let part = format!("{said}.part");
        std::fs::write(&part, format!("{line}\n")).unwrap();
        std::fs::rename(&part, &said).unwrap();
    }

    async fn is_applied(&mut self, (kind, _): Who, at: AttemptRef) {
        let of_the_result = format!("{kind}:result-");
        self.until("result", |seen| {
            let is_it = |body: &EventBody| matches!(body, EventBody::ResultApplied(applied) if applied.at == at);
            let is_owed = seen.armed.is_some_and(|point| point.starts_with(&of_the_result));
            !is_owed && count(&seen.events, is_it) == 1
        })
        .await;
    }

    async fn the_daemon_dies(&mut self) {
        self.rig.daemon.kill().await.unwrap();
        self.next_daemon().await;
    }

    async fn next_daemon(&mut self) {
        let events = self.store.load_events().await.unwrap();
        self.daemon_died = events.last().unwrap().seq;
        let point = self.daemon_points.front().copied();
        self.rig.daemon = spawn_daemon(self.rig.work.path(), point);
    }
}

/// The name of the files of an attempt, those of the daemon too.
fn file_of(at: AttemptRef) -> String {
    format!("{}.a{}", at.job_id, at.attempt)
}

fn assert_died_at(point: Option<&str>, log: &str) {
    let last = log.lines().rfind(|line| line.contains("kill point "));
    let is_there = |point| last.is_some_and(|line| line.ends_with(point));
    assert!(
        point.is_some_and(is_there),
        "died, armed for {point:?}:\n{log}"
    );
}

/// A flow gives `expected`, whatever dies, and the faults end `lost` attempts.
async fn assert_flow(
    checks: &str,
    faults: Faults,
    flow: impl AsyncFnOnce(&mut Factory),
    expected: &str,
    lost: RangeInclusive<usize>,
) {
    // A build that has to come first is not of the test.
    bins();
    let deadline = Instant::now() + test_max();
    let factory = timeout_at(deadline, Factory::start(checks, faults)).await;
    // The core and the daemon have a shorter limit to come up, which shows their logs.
    let mut factory = factory.unwrap_or_else(|_| panic!("no database or no git in time"));
    let ended = timeout_at(deadline, async {
        flow(&mut factory).await;
        factory.clear().await;
        let seen = factory.until("rest", Seen::is_at_rest).await;
        factory.rig.daemon.kill().await.unwrap();
        factory.rig.h.stop().await;
        "replay".clone_into(&mut factory.waits_for);
        fc_testkit::assert_replays(&mut factory.store).await;
        seen
    })
    .await;
    let seen = ended.unwrap_or_else(|_| factory.is_late());

    assert_nothing_launches_under_a_stop(&seen.events);
    let work_root = factory.rig.work.path().join("work");
    assert_eq!(processes_of(&work_root), Vec::<String>::new());
    assert_eq!(seen.state.alerts, []);
    let ended_by_faults = assert_each_attempt_ran_once(&factory.rig, &seen);
    assert_eq!(census(&factory.rig, &seen), expected);
    assert!(
        lost.contains(&ended_by_faults),
        "a fault ended {ended_by_faults} attempts"
    );
}

/// By the numbers of the events alone, and not by what the core takes for a STOP.
fn assert_nothing_launches_under_a_stop(events: &[Event]) {
    let mut set = None;
    for event in events {
        match event.body.type_name() {
            "stop.set" => set = Some(event.seq),
            "stop.cleared" => set = None,
            "attempt.created" => assert_eq!(set, None, "event {} launches", event.seq),
            _ => {}
        }
    }
}

/// No attempt of `task` was made before each task of `others` was done.
fn assert_launches_after(events: &[Event], task: u64, others: &[u64]) {
    let mut state = State::default();
    for event in events {
        state.apply(event);
        if let EventBody::AttemptCreated(run) = &event.body
            && state.jobs[&run.at.job_id].task_id() == Some(TaskId(task))
        {
            let is_done =
                |n: &u64| matches!(state.tasks[&TaskId(*n)].state, TaskState::Done { .. });
            assert!(others.iter().all(is_done), "T-{task} is too early: {run:?}");
        }
    }
}

/// Each attempt started once at most, by the log and by its processes, and each job came
/// to its end with its last one. A fault ended every other one, and none of them counts.
/// Returns how many those are.
fn assert_each_attempt_ran_once(rig: &Rig, seen: &Seen) -> usize {
    let mut starts: BTreeMap<String, u32> = BTreeMap::new();
    // The state of an attempt has the reason and not the words of the daemon.
    let mut rejects = Vec::new();
    for event in &seen.events {
        if let EventBody::AttemptStarted(started) = &event.body {
            *starts.entry(started.at.to_string()).or_default() += 1;
        }
        if let EventBody::AttemptRejected(reject) = &event.body {
            rejects.push(reject);
        }
    }
    assert!(starts.values().all(|times| *times == 1), "{starts:?}");
    let (mut all, mut of_the_end, mut lost) = (BTreeSet::new(), BTreeSet::new(), 0);
    for job in seen.state.jobs.values() {
        let (newest, before) = job.attempts.split_last().unwrap();
        assert_eq!(newest.state, AttemptState::Ended, "{rejects:?} {job:?}");
        let by_a_fault = AttemptState::Dead {
            cause: Cause::CoreRestart,
            counted: false,
        };
        let are_of_a_fault = before.iter().all(|it| it.state == by_a_fault);
        assert!(are_of_a_fault, "{rejects:?} {before:?}");
        lost += before.len();
        let file = |attempt| {
            let job_id = job.job_id;
            file_of(AttemptRef { job_id, attempt })
        };
        all.extend(job.attempts.iter().map(|it| file(it.no)));
        of_the_end.insert(file(newest.no));
    }
    let mut spawned = BTreeSet::new();
    for entry in std::fs::read_dir(rig.path(SPAWNED)).unwrap() {
        let path = entry.unwrap().path();
        let processes = std::fs::read_to_string(&path).unwrap();
        assert_eq!(processes.lines().count(), 1, "{}", path.display());
        spawned.insert(path.file_name().unwrap().to_str().unwrap().to_owned());
    }
    assert!(spawned.is_subset(&all), "{spawned:?} of {all:?}");
    assert!(
        spawned.is_superset(&of_the_end),
        "{spawned:?} without {of_the_end:?}"
    );
    lost
}

/// The events that a run without a fault has fewer of: those of the processes, the
/// attempts and their tokens, and those of a poll or a tick. A request that the daemon
/// gets twice has two answers.
const OF_A_FAULT: [&str; 16] = [
    "attempt.",
    "cleanup.done",
    "core.",
    "death.",
    "fill.",
    "gh.",
    "host.",
    "job.assign_pending",
    "queue.",
    "reservation.",
    "resource.",
    "runtime.",
    "stop.",
    "task.state_changed",
    "tick.",
    "token.",
];

/// The rows, the decisions, the jobs, what GitHub has, and how often each thing happened.
fn census(rig: &Rig, seen: &Seen) -> String {
    let mut out = String::new();
    for row in seen.state.tasks.values() {
        let state = serde_json::to_string(&row.state).unwrap().replace('"', "");
        let ran_with: Vec<String> = row
            .ran_with
            .iter()
            .filter_map(|named| Some(seen.state.ruling(named)?.1.option_id.to_string()))
            .collect();
        let with = if ran_with.is_empty() { "" } else { " with " };
        let ran_with = ran_with.join(", ");
        writeln!(
            out,
            "{} {:?}: {state}{with}{ran_with}",
            row.task_id, row.kind
        )
        .unwrap();
    }
    for (id, decision) in &seen.state.decisions {
        let ruling = decision.ruling.as_ref().map(|ruling| {
            let RulingSource::Answer { by, .. } = &ruling.source else {
                panic!("no default applies: {ruling:?}");
            };
            let by = if *by == Person::User {
                "user"
            } else {
                "driver"
            };
            format!("{} by the {by}", ruling.option_id)
        });
        let ruling = ruling.unwrap_or_else(|| {
            assert_eq!(decision.state, DecisionState::Open);
            "open".into()
        });
        writeln!(out, "{id}: {} drafts, {ruling}", decision.drafts.len()).unwrap();
    }
    let mut jobs: BTreeMap<String, u32> = BTreeMap::new();
    for job in seen.state.jobs.values() {
        *jobs
            .entry(format!("{} {:?}", job.kind(), job.state))
            .or_default() += 1;
    }
    writeln!(out, "jobs: {jobs:?}").unwrap();

    let world = rig.h.fake.world().unwrap();
    let repo = &world.repos[&RepoName::from(REPO)];
    for pr in &repo.prs {
        writeln!(out, "#{} {} {:?}", pr.number, pr.head, pr.state).unwrap();
    }
    let statuses: Vec<usize> = repo.statuses.values().map(Vec::len).collect();
    writeln!(out, "merges {:?}, statuses {statuses:?}", repo.merged).unwrap();
    let branches = git(&rig.remote, &["for-each-ref", "--format=%(refname:short)"]);
    writeln!(out, "branches {}", branches.replace('\n', " ")).unwrap();

    let mut happened: BTreeMap<&str, u32> = BTreeMap::new();
    for event in &seen.events {
        let name = event.body.type_name();
        if !OF_A_FAULT.iter().any(|prefix| name.starts_with(prefix)) {
            // A core that died before the answer finds the pull request there.
            let is_opened = name == "pr.updated";
            let name = if is_opened { "pr.opened" } else { name };
            *happened.entry(name).or_default() += 1;
        }
    }
    for (name, times) in happened {
        writeln!(out, "{name} {times}").unwrap();
    }
    out
}

// ---------- what the runs say ----------

const WORKER: Who = (JobKind::Worker, None);
const FIXER: Who = (JobKind::Fixer, None);
const DRAFTER: Who = (JobKind::DecisionDrafter, None);
const JUDGE: Who = (JobKind::Judge, None);
const RESEARCH: Who = (JobKind::Research, None);
const REVIEW: Who = (JobKind::Review, None);
const INVESTIGATOR: Who = (JobKind::RedInvestigator, None);

fn says(kind: &str, payload: &Value) -> Last<'static> {
    Last::Says(result_line_of(kind, payload))
}

/// The work of T-1 needs an answer to go on, and T-2 is what is left of it.
fn asks(factory: &Factory) -> Last<'static> {
    let left = json!({"name": "use the store", "text": factory.script(), "needs": ["q1"],
        "footprint": {"files": [], "area": "core"}, "required_tags": ["linux"]});
    let payload = json!({"outcome": "finish", "follow_ups": [left]});
    let mut line: Value = serde_json::from_str(&result_line_of("worker", &payload)).unwrap();
    line["structured_output"]["questions"] = json!([{"key": "q1", "question": "which store?",
        "context": "both are in use", "options_seen": ["files"]}]);
    Last::Says(line.to_string())
}

/// A draft that recommends A, which is `grade` to undo. `rows` carry A out.
fn draft(grade: &str, rows: &[Value]) -> Last<'static> {
    let option = |id: &str, grade: &str, rows: &[Value]| {
        json!({"id": id, "title": format!("Place {id}"), "summary": "One place for all.",
            "effort_days": 0.5, "reversibility": grade, "why": "Much is built on it.",
            "irreversible_class": null, "rows": rows})
    };
    let other = rows.get(..1).unwrap_or_default();
    let entry = json!({"question": "Where do we keep the widgets?",
        "options": [option("A", grade, rows), option("B", "easy", other)],
        "recommended": "A", "recommendation_why": "It is there already.",
        "undo_plan": {"files": ["src/store.rs"], "config": [], "knobs": [], "prs": [], "rows": []},
        "priority": "P2", "detail_md": ""});
    says("decision-drafter", &json!({"entry": entry}))
}

// ---------- the flows ----------

/// A run asks, a drafter and a judge look at the question, the driver answers, and the
/// row that waited runs with the answer and merges.
async fn a_question(factory: &mut Factory) {
    factory.add_task("store", "").await;
    factory.ends(WORKER, asks(factory)).await;
    factory.ends(DRAFTER, draft("moderate", &[])).await;
    let word = json!({"verdict": "disagree", "rated": "moderate", "irreversible_options": [],
        "reason": "files are slow", "evidence": ["README"]});
    factory.ends(JUDGE, says("judge", &word)).await;
    let answer = "decision answer D-1 --draft 1 --option B";
    factory.command("operator.token", answer).await;
    factory.ends(WORKER, Last::Pushes("task/T-2")).await;
    factory.until("merge", |seen| seen.is_done(2)).await;
}

/// The user proposes something else for an open decision, a run looks into it, and only
/// what it found leads to a new draft.
async fn a_steer(factory: &mut Factory) {
    factory.add_task("store", "").await;
    factory.ends(WORKER, asks(factory)).await;
    factory.ends(DRAFTER, draft("fundamental", &[])).await;
    let steer = "decision steer D-1 why-not-a-database?";
    factory.command("user.token", steer).await;
    let found = json!({"findings": "A database is there already."});
    factory.ends(RESEARCH, says("research", &found)).await;
    factory.ends(DRAFTER, draft("fundamental", &[])).await;
    let has_two = |seen: &Seen| seen.count("decision.posted") == 2;
    let seen = factory.until("new draft", has_two).await;
    let research = seen.job(JobKind::Research).job_id;
    let is_found = |event: &&Event| matches!(&event.body, EventBody::ResultApplied(applied) if applied.at.job_id == research);
    let found = seen.events.iter().find(is_found).unwrap().seq;
    // The id of a job is the number of its `job.created`.
    let drafter = seen.job(JobKind::DecisionDrafter).job_id;
    assert!(found < drafter.0, "{drafter} is older than event {found}");
}

/// Three repairs leave the pull request of T-1 red, and an investigator says that it
/// needs a redesign. The user chooses the option with two rows. T-2 waited for T-1.
async fn a_redesign(factory: &mut Factory) {
    factory.ci_ends_as(Conclusion::Failure);
    factory.add_task("parser", "").await;
    factory.add_task("page", " --deps T-1").await;
    for who in [WORKER, FIXER, FIXER, FIXER] {
        factory.ends(who, Last::Pushes("task/T-1")).await;
    }
    let head = git(&factory.rig.remote, &["rev-parse", "task/T-1"]);
    let found = json!({"mode": "red", "verdict": "needs-redesign",
        "root_cause": "both formats are in use", "redesign_question": "Which format stays?",
        "branch": {"name": "task/T-1", "head_sha": head}});
    factory
        .ends(INVESTIGATOR, says("investigator", &found))
        .await;
    let rows = [7, 8].map(|n| {
        json!({"key": format!("r{n}"), "kind": "worker", "name": format!("part {n}"),
            "text": factory.script(), "required_tags": ["linux"], "deps": [],
            "footprint": {"files": [format!("part{n}/**")], "area": format!("part{n}")},
            "goal": "maintenance"})
    });
    factory.ends(DRAFTER, draft("fundamental", &rows)).await;
    let answer = "decision answer D-1 --draft 1 --option A";
    factory.command("user.token", answer).await;
    factory
        .until("close", |seen| {
            let is_owed = seen.armed.is_some_and(|point| point.starts_with("close-"));
            !is_owed && seen.count("pr.closed") == 1
        })
        .await;
    factory.ci_ends_as(Conclusion::Success);
    for n in [7, 8] {
        let branch = format!("task/T-{n}");
        let row = (JobKind::Worker, Some(n));
        factory.ends(row, Last::Pushes(&branch)).await;
        factory.until("merge", |seen| seen.is_done(n)).await;
    }
    let nothing_left = says("worker", &json!({"outcome": "finish"}));
    factory.ends((JobKind::Worker, Some(2)), nothing_left).await;
    let seen = factory.until("end of T-2", |seen| seen.is_done(2)).await;
    assert_launches_after(&seen.events, 2, &[7, 8]);
}

/// A review blocks a pull request, a repair pushes a new head, and that one merges.
async fn a_block(factory: &mut Factory) {
    factory.add_task("page", "").await;
    factory.ends(WORKER, Last::Pushes("task/T-1")).await;
    let block = json!({"verdict": "block", "summary": "no test", "findings": [{"file": "page",
        "line": 1, "what": "no test", "why": "it breaks", "way_out": "add one", "blocking": true}]});
    let block = review_result_of(&block).to_string();
    factory.ends(REVIEW, Last::Says(block)).await;
    factory.ends(FIXER, Last::Pushes("task/T-1")).await;
    let pass = json!({"verdict": "pass", "summary": "good", "findings": [],
        "previous": [{"finding": "V-1.1", "fixed": true, "why": "it is there"}]});
    let pass = review_result_of(&pass).to_string();
    factory.ends(REVIEW, Last::Says(pass)).await;
    let is_over = |seen: &Seen| seen.is_done(1) && seen.is_done(2);
    factory.until("merge", is_over).await;
}

const QUESTION: &str = r#"T-1 Worker: {state:done,finished_by:null}
T-2 Worker: {state:done,finished_by:null} with B
D-1: 1 drafts, B by the driver
jobs: {"decision-drafter Succeeded": 1, "judge Succeeded": 1, "worker Succeeded": 2}
#1 task/T-2 Merged
merges [1], statuses []
branches master task/T-2
cleanup.requested 4
decision.answered 1
decision.carried 1
decision.posted 1
decision.raised 1
job.created 4
job.finished 4
judgment.recorded 2
lander.arm_requested 1
lander.armed 1
pr.open_requested 1
pr.opened 1
repo.enrolled 1
repo.settings_applied 1
result.applied 4
result.received 4
task.created 2
task.pr_linked 1
"#;

async fn question(faults: Faults, lost: RangeInclusive<usize>) {
    assert_flow(CI, faults, a_question, QUESTION, lost).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_without_a_fault() {
    question(Faults::Nothing, 0..=0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_cores_die_to_the_draft() {
    question(
        Faults::Cores(&[
            "worker:dispatch-before-commit",
            "worker:assign-before-send",
            "worker:accept-after-commit",
            "worker:result-before-commit",
            "decision-drafter:dispatch-before-commit",
            "worker:result-before-ack",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_cores_die_from_the_draft() {
    question(
        Faults::Cores(&[
            "decision-drafter:assign-before-send",
            "decision-drafter:accept-after-commit",
            "decision-drafter:result-before-commit",
            "judge:dispatch-before-commit",
            "decision-drafter:result-before-ack",
            "judge:assign-before-send",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_cores_die_from_the_judge() {
    question(
        Faults::Cores(&[
            "judge:assign-after-send",
            "judge:result-before-commit",
            "judge:result-before-ack",
            "worker:dispatch-before-commit",
            "worker:assign-before-send",
            "worker:accept-after-commit",
            "worker:result-before-commit",
            "worker:result-before-ack",
            "pr-before-create",
            "pr-after-create",
            "arm-after-enable",
        ]),
        2..=2,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_daemons_die_to_the_draft() {
    question(Faults::AtRuns(&[1, 2]), 2..=2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_daemons_die_from_the_judge() {
    question(Faults::AtRuns(&[3, 4]), 2..=2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_while_daemons_die_as_they_place_a_run() {
    question(
        Faults::Daemons(&[
            "worker:placed-before-accept",
            "worker:accept-before-spawn",
            "decision-drafter:placed-before-accept",
            "decision-drafter:accept-before-spawn",
        ]),
        4..=4,
    )
    .await;
}

const STEER: &str = r#"T-1 Worker: {state:done,finished_by:null}
T-2 Worker: {state:queued,not_before:null}
T-3 Research: {state:done,finished_by:null}
D-1: 2 drafts, open
jobs: {"decision-drafter Succeeded": 2, "research Succeeded": 1, "worker Succeeded": 1}
merges [], statuses []
branches master
cleanup.requested 4
decision.held 1
decision.posted 2
decision.raised 1
decision.released 1
decision.steered 1
job.created 4
job.finished 4
judgment.recorded 2
repo.enrolled 1
repo.settings_applied 1
result.applied 4
result.received 4
task.created 3
"#;

async fn steer(faults: Faults, lost: RangeInclusive<usize>) {
    assert_flow(CI, faults, a_steer, STEER, lost).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_without_a_fault() {
    steer(Faults::Nothing, 0..=0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_while_cores_die() {
    steer(
        Faults::Cores(&[
            "research:dispatch-before-commit",
            "research:assign-before-send",
            "research:accept-after-commit",
            "research:result-before-commit",
            "decision-drafter:dispatch-before-commit",
            "research:result-before-ack",
            "decision-drafter:result-before-commit",
            "decision-drafter:result-before-ack",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_while_daemons_die_from_the_research() {
    steer(Faults::AtRuns(&[3, 4]), 2..=2).await;
}

const REDESIGN: &str = r#"T-1 Worker: {state:done,finished_by:T-7}
T-2 Worker: {state:done,finished_by:null}
T-3 Fixer: {state:done,finished_by:T-4}
T-4 Fixer: {state:done,finished_by:T-5}
T-5 Fixer: {state:done,finished_by:T-6}
T-6 Investigator: {state:dropped,reason:{kind:redesign}}
T-7 Worker: {state:done,finished_by:null} with A
T-8 Worker: {state:done,finished_by:null} with A
D-1: 1 drafts, A by the user
jobs: {"decision-drafter Succeeded": 1, "fixer Succeeded": 3, "red-investigator Succeeded": 1, "worker Succeeded": 4}
#1 task/T-1 Closed
#2 task/T-7 Merged
#3 task/T-8 Merged
merges [2, 3], statuses []
branches master task/T-1 task/T-7 task/T-8
cleanup.requested 9
decision.answered 1
decision.carried 1
decision.posted 1
decision.raised 1
job.created 9
job.finished 9
judgment.recorded 2
lander.arm_requested 2
lander.armed 2
pr.close_requested 1
pr.closed 1
pr.head_attested 4
pr.open_requested 3
pr.opened 3
repo.enrolled 1
repo.settings_applied 1
result.applied 9
result.received 9
task.created 8
task.dep_changed 1
task.pr_linked 3
"#;

async fn redesign(faults: Faults, lost: RangeInclusive<usize>) {
    assert_flow(CI, faults, a_redesign, REDESIGN, lost).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_without_a_fault() {
    redesign(Faults::Nothing, 0..=0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_cores_die_to_the_draft() {
    redesign(
        Faults::Cores(&[
            "red-investigator:dispatch-before-commit",
            "red-investigator:assign-before-send",
            "red-investigator:accept-after-commit",
            "red-investigator:result-before-commit",
            "decision-drafter:dispatch-before-commit",
            "red-investigator:result-before-ack",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_cores_die_to_the_close() {
    redesign(
        Faults::Cores(&[
            "decision-drafter:result-before-ack",
            "worker:dispatch-before-commit",
            "close-before",
        ]),
        0..=2,
    )
    .await;
}

/// A core that dies loses each run that has not started yet: at the close both rows can
/// be such runs, and at each result of the first row the second one can.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_cores_die_from_the_close() {
    redesign(
        Faults::Cores(&[
            "close-after",
            "worker:result-before-commit",
            "worker:result-before-ack",
        ]),
        0..=4,
    )
    .await;
}

/// The last three points are in the life of the task that waited for both rows, and two
/// of them lose its run. The second row can be lost at the first point.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_cores_die_from_the_first_merge() {
    redesign(
        Faults::Cores(&[
            "arm-after-enable",
            "worker:dispatch-before-commit",
            "worker:assign-before-send",
            "worker:accept-after-commit",
        ]),
        2..=3,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_daemons_die_to_the_draft() {
    redesign(Faults::AtRuns(&[5, 6]), 2..=2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redesign_while_daemons_die_from_the_answer() {
    redesign(Faults::AtRuns(&[7]), 1..=3).await;
}

const BLOCK: &str = r#"T-1 Worker: {state:done,finished_by:null}
T-2 Fixer: {state:done,finished_by:null}
jobs: {"fixer Succeeded": 1, "review Succeeded": 2, "worker Succeeded": 1}
#1 task/T-1 Merged
merges [1], statuses [1, 1, 1]
branches master task/T-1
cleanup.requested 4
job.created 4
job.finished 4
judgment.recorded 2
lander.arm_requested 1
lander.armed 1
pr.head_attested 1
pr.open_requested 1
pr.opened 1
repo.enrolled 1
repo.settings_applied 1
result.applied 4
result.received 4
review.status_posted 3
review.status_requested 3
task.created 2
task.pr_linked 1
"#;

async fn block(faults: Faults, lost: RangeInclusive<usize>) {
    assert_flow(CI_AND_REVIEW, faults, a_block, BLOCK, lost).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_without_a_fault() {
    block(Faults::Nothing, 0..=0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_while_cores_die_to_the_repair() {
    block(
        Faults::Cores(&[
            "review:dispatch-before-commit",
            "review:assign-before-send",
            "review:accept-after-commit",
            "review:result-before-commit",
            "fixer:dispatch-before-commit",
            "review:result-before-ack",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_while_cores_die_from_the_repair() {
    block(
        Faults::Cores(&[
            "fixer:dispatch-before-commit",
            "fixer:assign-before-send",
            "fixer:accept-after-commit",
            "fixer:result-before-commit",
            "fixer:result-before-ack",
            "review:assign-before-send",
            "review:result-before-commit",
            "review:result-before-ack",
            "status-before-post",
            "status-after-post",
        ]),
        1..=1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_while_daemons_die_to_the_review() {
    block(Faults::AtRuns(&[1, 2]), 2..=2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_while_daemons_die_from_the_repair() {
    block(Faults::AtRuns(&[3, 4]), 2..=2).await;
}
