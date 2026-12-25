//! One task from `core task add` to `done` through a real `factory-core`
//! process, the `core` CLI, a scripted daemon on `HostLink` and the file
//! GitHub; then the same run with the core killed at each kill point of
//! flow 5 §2.3 and around the PR, arm and `review` status intents, and
//! restarted.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::daemon::StubDaemon;
use common::*;
use fc_domain::brief::Claim;
use fc_domain::model::Priority::{P0, P1, P2};
use fc_domain::model::{Check, CleanupOf, Conclusion, PrState, TaskState};
use fc_domain::result::{BranchClaim, Outcome, parse_worker_result};
use fc_domain::{AttemptRef, EventBody, RepoName, Span, TaskId, Timestamp};
use fc_github::{FakeQueue, FakeStatus, KeptOut};
use fc_proto::hostlink::v1::ToolProfile;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

const TASK_ADD: &[&str] = &[
    "task",
    "add",
    "--repo",
    REPO,
    "--title",
    "add a health endpoint",
    "--maintenance",
    "--priority",
    "P2",
    "--footprint-files",
    "src/**",
    "--footprint-area",
    "core",
    "--tags",
    "linux",
    "--idem-key",
    "task-1",
];

async fn wait_for(what: &str, h: &mut Harness, mut done: impl AsyncFnMut(&mut Harness) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if done(h).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}:\n{}", h.log());
}

async fn enrol_repo(h: &mut Harness) {
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
}

/// Enrols the repo and a host, and starts the daemon of the host.
async fn enrol(h: &mut Harness) -> StubDaemon {
    enrol_repo(h).await;
    let daemon = enrol_host(h, &[]).await;
    wait_for("the host to come online", h, async |h| {
        h.cli(&["status"])
            .await
            .is_ok_and(|s| s.contains("host work-1 online"))
    })
    .await;
    daemon
}

/// Enrols a host and starts its daemon, whose runs of the named tasks end with
/// these outcomes.
async fn enrol_host(h: &mut Harness, outcomes: &[(&str, Value)]) -> StubDaemon {
    let out = h
        .cli(&["host", "add", "work-1", "--tags", "linux"])
        .await
        .unwrap();
    let token = out
        .lines()
        .find_map(|l| l.strip_prefix("token (shown once): "))
        .expect("host add prints the token");
    let daemon = StubDaemon::spawn(h.endpoint(), h.ca(), "work-1", token, h.fake.path().into());
    for (task_id, outcome) in outcomes {
        daemon.ends_with(task_id, outcome.clone());
    }
    daemon
}

/// Runs one task to `done` and its cleanup, restarting the core whenever it
/// dies. With `kill_at`, the first core process is armed to die there.
async fn task_to_done(kill_at: Option<&str>) -> (Harness, StubDaemon) {
    task_to_done_on(Harness::new().await, kill_at).await
}

async fn task_to_done_on(mut h: Harness, kill_at: Option<&str>) -> (Harness, StubDaemon) {
    h.start(kill_at).await;
    let daemon = enrol(&mut h).await;
    if let Err(lost) = h.cli(TASK_ADD).await {
        // The core died inside the command's transaction: the retry under
        // the same key is the first recording.
        assert_eq!(
            kill_at,
            Some("worker:dispatch-before-commit"),
            "task add failed: {lost}"
        );
        h.wait_exit().await;
        h.start(None).await;
        let retried = h.cli(TASK_ADD).await.unwrap();
        assert!(!retried.contains("already recorded"), "{retried}");
    }
    wait_for("the task's cleanup", &mut h, async |h| {
        if h.exited() {
            h.start(None).await;
        }
        h.events()
            .await
            .iter()
            .any(|e| e.body.type_name() == "cleanup.done")
    })
    .await;
    (h, daemon)
}

/// The invariants every run must end in, killed or not.
/// `attempts` is how many attempts ran: a kill while an attempt is live
/// ends it `core-restart` at the re-registration, and a second one runs.
async fn assert_converged(
    mut h: Harness,
    daemon: StubDaemon,
    kill_at: Option<&str>,
    attempts: usize,
) {
    let status = h.cli(&["status"]).await.unwrap();
    assert!(
        status.lines().any(|line| {
            line.starts_with("task T-1 [P2] done ") && line.ends_with(r#" "add a health endpoint""#)
        }),
        "{status}"
    );
    h.stop().await;
    let mut store = h.db.store().await;
    let events = store.load_events().await.unwrap();
    let state = store.rebuild().await.unwrap();

    assert_eq!(
        state.tasks[&TaskId(1)].state,
        TaskState::Done { finished_by: None }
    );
    let mut accepted: BTreeMap<AttemptRef, usize> = BTreeMap::new();
    for event in &events {
        if let EventBody::AttemptAccepted(a) = &event.body {
            *accepted.entry(a.at).or_default() += 1;
        }
    }
    assert!(
        accepted.values().all(|n| *n == 1),
        "one Accept per (job, attempt): {accepted:?}"
    );
    assert!(
        daemon.starts().values().all(|n| *n == 1),
        "one start per (job, attempt): {:?}",
        daemon.starts()
    );
    assert!(daemon.cleanups().contains(&"T-1".to_owned()));
    assert_eq!(
        daemon.starts().len(),
        attempts,
        "attempts run: {:?}",
        daemon.starts()
    );
    let restarts = count(
        &events,
        |b| matches!(b, EventBody::DeathClassified(d) if d.cause == fc_domain::model::Cause::CoreRestart && !d.counted),
    );
    assert_eq!(restarts, attempts - 1, "uncounted core-restart deaths");

    let world = h.fake.world().unwrap();
    let repo = &world.repos[&RepoName::from(REPO)];
    assert_eq!(repo.prs.len(), 1, "one PR");
    assert_eq!(repo.merged, [1], "one merge");
    assert_eq!(
        count(&events, |b| matches!(b, EventBody::TaskPrLinked(_))),
        1,
        "the PR is linked once"
    );

    fc_testkit::assert_replays(&mut store).await;
    if let Some(point) = kill_at {
        assert_eq!(h.deaths, 1, "the core died once");
        assert!(
            h.log().contains(&format!("kill point {point}")),
            "{}",
            h.log()
        );
    } else {
        assert_eq!(h.deaths, 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_task_goes_from_task_add_to_merged_done_and_cleaned_up() {
    let (h, daemon) = task_to_done(None).await;
    let events = h.events().await;
    // The effect runner applies the repo's settings while the CLI enrols
    // the host and the core dispatches, so the read-back is checked apart.
    let landmarks = [
        "repo.enrolled",
        "host.enrolled",
        "host.registered",
        "host.session_opened",
        "task.created",
        "job.created",
        "token.mint_ordered",
        "token.minted",
        "attempt.accepted",
        "attempt.started",
        "runtime.turn",
        "result.received",
        "result.applied",
        "pr.open_requested",
        "pr.opened",
        "task.pr_linked",
        "gh.pr_observed",
        "lander.arm_requested",
        "lander.armed",
        "task.state_changed",
        "cleanup.requested",
        "cleanup.done",
    ];
    let mut rest = types(&events).into_iter();
    for landmark in landmarks {
        assert!(
            rest.any(|t| t == landmark),
            "{landmark} in order in {:?}",
            types(&events)
        );
    }
    let at = |landmark: &str| types(&events).iter().position(|t| *t == landmark);
    // The landing needs the required checks the read-back brings.
    assert!(
        at("repo.settings_applied").is_some()
            && at("repo.settings_applied") < at("lander.arm_requested"),
        "repo.settings_applied before lander.arm_requested in {:?}",
        types(&events)
    );
    assert_eq!(
        daemon.starts(),
        BTreeMap::from([((format!("J-{}", job_seq(&events)), 1), 1)]),
        "one attempt ran"
    );
    assert_converged(h, daemon, None, 1).await;
}

/// An instance of `schema` built from the schema alone: its required
/// properties and empty arrays, or with `full` every property and one item
/// in each array of objects.
fn instance(schema: &Value, full: bool) -> Value {
    if let Some(first) = schema.get("enum").and_then(|e| e.get(0)) {
        return first.clone();
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("object") => {
            let required: Vec<&str> = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let properties = schema["properties"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            properties
                .iter()
                .filter(|(name, _)| full || required.contains(&name.as_str()))
                .map(|(name, property)| (name.clone(), instance(property, full)))
                .collect::<serde_json::Map<_, _>>()
                .into()
        }
        Some("array") if full && schema["items"]["type"] == "object" => {
            json!([instance(&schema["items"], full)])
        }
        Some("array") => json!([]),
        Some("string") => json!(""),
        other => panic!("the schema has a node of type {other:?} with no enum: {schema}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_is_assigned_the_tools_and_the_result_schema_of_flow_5() {
    let (_h, daemon) = task_to_done(None).await;
    let assign = daemon.last_assign();
    let list = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let files_and_shell = ["Read", "Edit", "Write", "Glob", "Grep", "Bash"];
    assert_eq!(
        assign.tools,
        Some(ToolProfile {
            tools: list(&files_and_shell),
            allow: list(&[
                "Read",
                "Edit",
                "Write",
                "Glob",
                "Grep",
                "Bash",
                "mcp__factory__brief_update"
            ]),
            deny: list(&[
                "WebFetch",
                "WebSearch",
                "Bash(git push --force*)",
                "Bash(gh *)",
                "Bash(curl *)",
            ]),
        })
    );

    let schema: Value = serde_json::from_str(&assign.result_schema_json).unwrap();
    let smallest = instance(&schema, false);
    assert_eq!(
        smallest,
        json!({
            "schema": "worker/1",
            "kind": "worker",
            "payload": {"outcome": "finish"},
            "brief_final": {"finished": "", "done": [], "verified": [], "decisions": [],
                "dead_ends": [], "next_step": ""},
        })
    );
    let parsed = parse_worker_result(&smallest).expect("the core accepts the smallest result");
    assert_eq!(parsed.outcome, Outcome::Finish { branch: None });

    let mut fullest = instance(&schema, true);
    fullest["questions"][0]["key"] = json!("q1");
    fullest["questions"][0]["question"] = json!("which store?");
    let fullest =
        parse_worker_result(&fullest).expect("the core accepts a result that fills every field");
    assert_eq!(
        fullest.outcome,
        Outcome::Finish {
            branch: Some(BranchClaim {
                name: String::new(),
                head_sha: String::new()
            })
        }
    );
    assert_eq!(fullest.follow_ups.len(), 1);
    assert_eq!(fullest.questions.len(), 1);
    assert_eq!(
        fullest.brief_final.verified,
        [Claim {
            claim: String::new(),
            command: String::new()
        }]
    );
    assert_eq!(fullest.brief_final.decisions.len(), 1);
    assert_eq!(fullest.brief_final.dead_ends.len(), 1);
}

/// The repo's idle cadence is far longer than the test's deadline, and its
/// last idle poll was at enrolment: the PR is still observed as it lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pr_opened_between_two_idle_polls_is_observed_at_once() {
    let h = Harness::with_slow_poll(600_000).await;
    let (h, daemon) = task_to_done_on(h, None).await;
    assert_converged(h, daemon, None, 1).await;
}

fn job_seq(events: &[fc_domain::Event]) -> u64 {
    events
        .iter()
        .find(|e| e.body.type_name() == "job.created")
        .unwrap()
        .seq
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_command_is_recorded_once() {
    let mut h = Harness::new().await;
    h.start(None).await;
    h.cli(&[
        "repo",
        "add",
        REPO,
        "--integration-branch",
        "master",
        "--idem-key",
        "r1",
    ])
    .await
    .unwrap();

    let again = h
        .cli(&[
            "repo",
            "add",
            REPO,
            "--integration-branch",
            "master",
            "--idem-key",
            "r1",
        ])
        .await
        .unwrap();
    let refused = h
        .cli(&[
            "repo",
            "add",
            REPO,
            "--integration-branch",
            "master",
            "--idem-key",
            "r2",
        ])
        .await
        .unwrap_err();

    assert!(
        again.ends_with("(already recorded under this key)\n"),
        "{again}"
    );
    assert!(
        refused.contains("PuddleHQ/factory-core is already enrolled"),
        "{refused}"
    );
    assert_eq!(
        count(&h.events().await, |b| matches!(
            b,
            EventBody::RepoEnrolled(_)
        )),
        1
    );
    h.stop().await;
}

macro_rules! kill_point {
    ($name:ident, $point:literal, attempts: $attempts:literal) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            let (h, daemon) = task_to_done(Some($point)).await;
            assert_converged(h, daemon, Some($point), $attempts).await;
        }
    };
}

kill_point!(killed_before_the_dispatch_commits, "worker:dispatch-before-commit", attempts: 1);
kill_point!(killed_after_the_commit_before_assign, "worker:assign-before-send", attempts: 1);
kill_point!(killed_after_assign_before_accept, "worker:assign-after-send", attempts: 2);
kill_point!(killed_after_accept_before_started, "worker:accept-after-commit", attempts: 2);
kill_point!(killed_mid_run, "worker:turn-after-commit", attempts: 2);
kill_point!(killed_after_the_result_before_its_ack, "worker:result-before-ack", attempts: 1);
kill_point!(
    killed_after_the_pr_intent_before_the_call,
    "pr-before-create",
    attempts: 1
);
kill_point!(
    killed_after_creating_the_pr_before_its_read_back,
    "pr-after-create",
    attempts: 1
);
kill_point!(killed_after_arming_before_its_read_back, "arm-after-enable", attempts: 1);

fn posted(events: &[fc_domain::Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| {
            let EventBody::ReviewStatusPosted(status) = &event.body else {
                return None;
            };
            Some(status.sha.clone())
        })
        .collect()
}

/// Whose directories were cleaned up.
fn cleaned(events: &[fc_domain::Event]) -> HashSet<CleanupOf> {
    events
        .iter()
        .filter_map(|event| {
            let EventBody::CleanupDone(done) = &event.body else {
                return None;
            };
            Some(done.of)
        })
        .collect()
}

/// Somebody with write access posts `review: success` on the head, and a
/// workflow makes a check run of that name, on the queue's commit as well. So
/// GitHub would merge the head as soon as anything turns auto-merge on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forged_review_lands_nothing_until_the_core_itself_has_passed_the_head() {
    let mut h = Harness::with_review().await;
    h.ci_after(u32::MAX);
    h.start(None).await;
    let daemon = enrol(&mut h).await;
    h.fake
        .with_world(|world| {
            let ci = &mut world.repos.get_mut(&RepoName::from(REPO)).unwrap().ci;
            ci.checks.push(("review".into(), Conclusion::Success));
        })
        .unwrap();
    h.cli(TASK_ADD).await.unwrap();
    wait_for("the PR", &mut h, async |h| {
        types(&h.events().await).contains(&"task.pr_linked")
    })
    .await;
    // The core makes its review as soon as CI passes, and it waits for the
    // daemon.
    daemon.stay_offline(true);
    h.stop().await;
    h.fake
        .with_world(|world| {
            let repo = world.repos.get_mut(&RepoName::from(REPO)).unwrap();
            let head = repo.prs[0].head_sha.clone();
            let forged = FakeStatus {
                context: "review".into(),
                state: "success".into(),
                description: None,
            };
            repo.statuses.insert(head, vec![forged]);
        })
        .unwrap();
    h.start(None).await;
    h.ci_after(0);
    let everything_passes = |body: &EventBody| {
        let EventBody::GhPrObserved(seen) = body else {
            return false;
        };
        let passed = |c: &Check| c.required && c.conclusion == Some(Conclusion::Success);
        seen.checks.len() == 3 && seen.checks.iter().all(passed)
    };
    // Ten polls find nothing new after the one that shows every check green.
    wait_for("ten more polls", &mut h, async |h| {
        let events = h.events().await;
        let green = events.iter().position(|e| everything_passes(&e.body));
        green.is_some_and(|at| {
            types(&events[at..])
                .iter()
                .filter(|t| **t == "gh.poll")
                .count()
                >= 10
        })
    })
    .await;
    let unreviewed = h.events().await;
    let merged_unreviewed = merged(&h);
    daemon.stay_offline(false);
    wait_for("the merge", &mut h, async |h| merged(h) == [1]).await;
    h.stop().await;

    assert_eq!(merged_unreviewed, Vec::<u64>::new());
    assert!(!types(&unreviewed).contains(&"lander.arm_requested"));
    let events = types(&h.events().await).join(" ");
    let (before, after) = events.split_once("judgment.recorded").unwrap();
    assert!(!before.contains("lander."));
    assert!(after.contains("lander.arm_requested"));
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// Runs one task to `done` on a repo that requires `review`: the verdict, its
/// statuses, the merge and both cleanups. CI has no word on the head until the
/// core that is armed to die at `kill_at` runs, so that one makes the review.
/// Whatever it posted before it died, each commit gets one status and one
/// read-back. `at_death` is how many statuses GitHub and how many read-backs
/// the log had when it died.
async fn assert_one_status_per_commit(kill_at: &str, at_death: (usize, usize)) {
    let mut h = Harness::with_review().await;
    h.ci_after(u32::MAX);
    h.start(None).await;
    let daemon = enrol(&mut h).await;
    h.cli(TASK_ADD).await.unwrap();
    wait_for("the PR", &mut h, async |h| {
        types(&h.events().await).contains(&"task.pr_linked")
    })
    .await;
    // The daemon is away while the core starts, so the core answers before it
    // can die.
    daemon.stay_offline(true);
    h.stop().await;
    let set_queue = |h: &Harness, queue| {
        h.fake
            .with_world(|world| world.repos.get_mut(&RepoName::from(REPO)).unwrap().queue = queue)
            .unwrap();
    };
    let pr = |h: &Harness| h.fake.world().unwrap().repos[&RepoName::from(REPO)].prs[0].clone();
    // The queue would merge between the post and the restart, and a merged PR
    // is owed no read-back.
    set_queue(&h, FakeQueue::Holds);
    let head = pr(&h).head_sha;
    h.start(Some(kill_at)).await;
    h.ci_after(0);
    daemon.stay_offline(false);
    let mut seen_at_death = Vec::new();
    wait_for("both read-backs", &mut h, async |h| {
        if h.exited() {
            let world = h.fake.world().unwrap();
            let statuses = &world.repos[&RepoName::from(REPO)].statuses;
            seen_at_death.push((
                statuses.values().map(Vec::len).sum::<usize>(),
                posted(&h.events().await).len(),
            ));
            h.start(None).await;
        }
        posted(&h.events().await).len() == 2
    })
    .await;
    let queue_commit = pr(&h).queue_commit.unwrap();
    set_queue(&h, FakeQueue::Runs);
    wait_for(
        "the cleanup of the review and of the task",
        &mut h,
        async |h| cleaned(&h.events().await).len() == 2,
    )
    .await;
    h.stop().await;

    let events = h.events().await;
    let commits = [head, queue_commit];
    assert_eq!(posted(&events), commits);
    let requested = |body: &EventBody| matches!(body, EventBody::ReviewStatusRequested(_));
    assert_eq!(count(&events, requested), 2);
    let mut store = h.db.store().await;
    let state = store.rebuild().await.unwrap();
    let judgment = state.judgments.values().next().unwrap();
    let status = FakeStatus {
        context: "review".into(),
        state: "success".into(),
        description: Some(format!(
            "V-1 notes by {}: 1 finding, 0 blocking",
            judgment.job_id
        )),
    };
    assert_eq!(
        cleaned(&events),
        HashSet::from([CleanupOf::Job(judgment.job_id), CleanupOf::Task(TaskId(1))])
    );
    let world = h.fake.world().unwrap();
    let repo = &world.repos[&RepoName::from(REPO)];
    assert_eq!(
        repo.statuses,
        commits.map(|sha| (sha, vec![status.clone()])).into()
    );
    assert_eq!(repo.merged, [1]);
    assert_eq!(
        state.tasks[&TaskId(1)].state,
        TaskState::Done { finished_by: None }
    );
    assert_eq!(seen_at_death, [at_death], "the core died once, and there");
    assert!(h.log().contains(&format!("kill point {kill_at}")));
    fc_testkit::assert_replays(&mut store).await;
}

macro_rules! status_kill_point {
    ($name:ident, $point:literal, statuses: $statuses:literal, read_backs: $read_backs:literal) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_one_status_per_commit($point, ($statuses, $read_backs)).await;
        }
    };
}

status_kill_point!(
    killed_before_posting_the_status_of_a_head,
    "status-before-post",
    statuses: 0,
    read_backs: 0
);
status_kill_point!(
    killed_after_posting_the_status_of_a_head,
    "status-after-post",
    statuses: 1,
    read_backs: 0
);
status_kill_point!(
    killed_before_posting_the_status_of_a_queue_commit,
    "queue-status-before-post",
    statuses: 1,
    read_backs: 1
);
status_kill_point!(
    killed_after_posting_the_status_of_a_queue_commit,
    "queue-status-after-post",
    statuses: 2,
    read_backs: 1
);

async fn add_row(h: &Harness, title: &str, deps: Option<&str>) {
    let mut args = vec!["task", "add", "--repo", REPO, "--title", title];
    args.extend(["--maintenance", "--priority", "P2", "--tags", "linux"]);
    args.extend(["--footprint-area", "core", "--idem-key", title]);
    args.extend(deps.into_iter().flat_map(|dep| ["--deps", dep]));
    h.cli(&args).await.unwrap();
}

/// T-3 waits for T-1, which is a duplicate of T-2. T-5 waits for T-4, whose
/// work waits for a decision in the follow-up T-6.
#[tokio::test]
async fn a_row_waits_for_the_task_that_does_the_work_of_the_one_it_named() {
    let mut h = Harness::new().await;
    h.start(None).await;
    enrol_repo(&mut h).await;
    add_row(&h, "again", None).await;
    add_row(&h, "original", None).await;
    add_row(&h, "after the duplicate", Some("T-1")).await;
    add_row(&h, "undecided", None).await;
    add_row(&h, "after the undecided", Some("T-4")).await;
    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-2"}});
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});

    let _daemon = enrol_host(&mut h, &[("T-1", duplicate), ("T-4", undecided)]).await;
    let ended = |n: u64| move |e: &fc_domain::Event| matches!(&e.body, EventBody::TaskStateChanged(c) if c.task_id == TaskId(n) && c.to.is_terminal());
    wait_for("the first three tasks to end", &mut h, async |h| {
        let events = h.events().await;
        [1, 2, 4].iter().all(|n| events.iter().any(ended(*n)))
    })
    .await;

    let events = h.events().await;
    let mut moves: Vec<Value> = events
        .iter()
        .filter(|e| e.body.type_name() == "task.dep_changed")
        .map(|e| e.body.to_envelope().payload)
        .collect();
    // The runs end in any order.
    moves.sort_by_key(|payload| payload["task_id"].to_string());
    assert_eq!(
        moves,
        [
            json!({"task_id": "T-3", "dep": "T-1", "to": ["T-2"], "cause": "duplicate"}),
            json!({"task_id": "T-5", "dep": "T-4", "to": ["T-6"], "cause": "finished-by"}),
        ]
    );
    let status = h.cli(&["status"]).await.unwrap();
    for line in [
        "task T-5 [P2] queued held: \"waits for T-6\" \"after the undecided\"\n",
        "task T-6 [P2] queued held: \"waits for decision D-1 (draft 1 is not written yet)\" \"undecided\"\n",
    ] {
        assert!(status.contains(line), "{status}");
    }

    wait_for("the row behind the duplicate to end", &mut h, async |h| {
        h.events().await.iter().any(ended(3))
    })
    .await;
    let events = h.events().await;
    let original_done = events.iter().find(|e| ended(2)(e)).unwrap().seq;
    let launched = events
        .iter()
        .find(
            |e| matches!(&e.body, EventBody::ReservationCharged(c) if c.task_id == Some(TaskId(3))),
        )
        .unwrap()
        .seq;
    assert!(original_done < launched, "{original_done} < {launched}");
    h.stop().await;
    let mut store = h.db.store().await;
    fc_testkit::assert_replays(&mut store).await;
}

/// F6-J35: the ruleset of one repo stops no core. The alert names what is
/// missing, before any review waits, and a restart keeps the one alert.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_without_a_complex_tier_starts_and_names_the_repo_that_requires_review() {
    let alert = format!(
        "alert unfittable {{\"kind\":\"repo\",\"repo\":\"{REPO}\"}} the ruleset requires \
         `review`, and `tiers.complex` names no runtime"
    );
    let alerts = async |h: &Harness| -> Vec<String> {
        let status = h.cli(&["status"]).await.unwrap();
        let lines = status.lines().filter(|line| line.starts_with("alert "));
        lines.map(str::to_owned).collect()
    };
    let mut h = Harness::with_config(CI_AND_REVIEW, "").await;
    h.start(None).await;
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    wait_for("the alert of the repo", &mut h, async |h| {
        !alerts(h).await.is_empty()
    })
    .await;
    let raised = alerts(&h).await;

    h.stop().await;
    h.start(None).await;

    assert_eq!(raised, [alert]);
    assert_eq!(alerts(&h).await, raised);
    assert_eq!(h.deaths, 0);
}

/// Whether the log shows ten more polls after its first `from` events.
async fn polled_ten_times(h: &Harness, from: usize) -> bool {
    let events = h.events().await;
    let polls = types(&events[from..]);
    polls.iter().filter(|name| **name == "gh.poll").count() >= 10
}

fn keep_out(h: &Harness, why: KeptOut) {
    let change = |world: &mut fc_github::World| {
        world.repos.get_mut(&RepoName::from(REPO)).unwrap().prs[0].kept_out = why;
    };
    h.fake.with_world(change).unwrap();
}

fn merged(h: &Harness) -> Vec<u64> {
    let world = h.fake.world().unwrap();
    world.repos[&RepoName::from(REPO)].merged.clone()
}

async fn shows(h: &Harness, text: &str) -> bool {
    h.cli(&["status"]).await.unwrap().contains(text)
}

/// Runs one task up to the arm of its head, which GitHub keeps out of the
/// queue.
async fn armed_and_kept_out(h: &mut Harness) -> StubDaemon {
    h.ci_after(u32::MAX);
    h.start(None).await;
    let daemon = enrol(h).await;
    h.cli(TASK_ADD).await.unwrap();
    wait_for("the PR", h, async |h| {
        types(&h.events().await).contains(&"task.pr_linked")
    })
    .await;
    keep_out(h, KeptOut::Held);
    h.ci_after(0);
    wait_for("the arm", h, async |h| shows(h, "#1 armed at ").await).await;
    daemon
}

/// The names of the branches that GitHub holds, and its first pull request.
fn on_github(h: &Harness) -> (Vec<String>, fc_github::FakePr) {
    let mut world = h.fake.world().unwrap();
    let repo = world.repos.remove(&RepoName::from(REPO)).unwrap();
    let pr = repo.prs.into_iter().next().unwrap();
    (repo.branches.into_keys().collect(), pr)
}

/// The check of T-1's pull request was stopped, which starts no fix round, and
/// the run of an `unstick` could not reproduce a fault. The core dies at `kill_at`, and starts again.
async fn blocked_behind_a_red_pr(h: &mut Harness, kill_at: Option<&str>) -> StubDaemon {
    h.fake
        .with_world(|world| {
            let repo = world.repos.entry(RepoName::from(REPO)).or_default();
            repo.ci.checks = vec![("ci".into(), Conclusion::Cancelled)];
        })
        .unwrap();
    h.start(kill_at).await;
    let daemon = enrol(h).await;
    h.cli(TASK_ADD).await.unwrap();
    wait_for("the red PR", h, async |h| shows(h, "#1 red at ").await).await;
    let hold = json!({"outcome": "hold", "hold": {
        "reason": "not-reproducible",
        "check": {"kind": "ci_job", "name": "ci"}
    }});
    daemon.ends_with("T-1", hold);
    h.cli(&["task", "unstick", "T-1", "--reason", "it is red"])
        .await
        .unwrap();
    wait_for("the blocked row", h, async |h| {
        shows(h, "task T-1 [P2] blocked").await
    })
    .await;
    daemon
}

const DROP: [&str; 7] = [
    "--idem-key",
    "drop-1",
    "task",
    "drop",
    "T-1",
    "--reason",
    "nobody needs it",
];

/// Flow 6 §7 through the CLI: the drop of a blocked row closes its pull request
/// on GitHub, whose branch stays. A core that dies in a step of the close leaves
/// it to the next one, which ends it once.
async fn drop_closes_the_pull_request(kill_at: Option<&str>) {
    let mut h = Harness::new().await;
    let _daemon = blocked_behind_a_red_pr(&mut h, kill_at).await;
    let (branches, _) = on_github(&h);
    let alerted = h.cli(&["status"]).await.unwrap();

    // A core that dies at the close can die before this answer.
    let answer = h.cli(&DROP).await;
    if kill_at.is_some() {
        h.wait_exit().await;
        h.start(None).await;
    }
    let closed = |e: &fc_domain::Event| e.body.type_name() == "pr.closed";
    wait_for("the close", &mut h, async |h| {
        h.events().await.iter().any(closed)
    })
    .await;
    let again = h.cli(&DROP).await.unwrap();
    let from = h.events().await.len();
    wait_for("ten more polls", &mut h, async |h| {
        polled_ten_times(h, from).await
    })
    .await;
    let status = h.cli(&["status"]).await.unwrap();
    h.stop().await;

    let events = h.events().await;
    let asked = events
        .iter()
        .find(|e| e.body.type_name() == "task.drop_requested");
    let asked = asked.unwrap().seq;
    let tail = format!(": the core closes {REPO}#1, and deletes no branch\n");
    if kill_at.is_none() {
        assert_eq!(
            answer.unwrap(),
            format!("dropped T-1 as event {asked}{tail}")
        );
    }
    assert_eq!(
        again,
        format!("dropped T-1 as event {asked} (already recorded under this key){tail}")
    );
    let (left, pr) = on_github(&h);
    assert_eq!(
        (pr.state, pr.auto_merge, pr.queued),
        (PrState::Closed, false, false)
    );
    assert_eq!(left, branches);
    assert!(left.contains(&"task/T-1".to_owned()), "{left:?}");
    assert!(alerted.contains("alert pr-red"), "{alerted}");
    assert!(!status.contains("alert "), "{status}");
    let line = status.lines().find(|l| l.starts_with("task T-1")).unwrap();
    assert!(line.starts_with("task T-1 [P2] dropped"), "{line}");
    assert!(line.contains("#1 closed at "), "{line}");
    assert_eq!(
        events.iter().filter(|e| closed(e)).count(),
        1,
        "{kill_at:?}"
    );
    let after_the_drop = types(&events[usize::try_from(asked).unwrap()..]);
    for never in ["task.pr_unlinked", "attempt.created", "effect.failed"] {
        assert!(!after_the_drop.contains(&never), "{never}: {kill_at:?}");
    }
    assert_eq!(h.deaths, u32::from(kill_at.is_some()));
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_task_has_its_open_pull_request_closed() {
    drop_closes_the_pull_request(None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killed_before_the_close_of_a_pull_request() {
    drop_closes_the_pull_request(Some("close-before")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killed_after_the_close_of_a_pull_request_before_its_read_back() {
    drop_closes_the_pull_request(Some("close-after")).await;
}

/// Flow 4 §10 and flow 6 §5: the user stops the landing and lets it go on, all
/// through the CLI.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_user_takes_an_armed_head_out_with_a_landing_stop_and_lands_it_with_the_clear() {
    let mut h = Harness::new().await;
    let _daemon = armed_and_kept_out(&mut h).await;

    let set = [
        "stop",
        "set",
        "--scope",
        "landing",
        "--until",
        "2099-12-24T18:00:00+01:00",
        "--reason",
        "release freeze",
    ];
    let by_the_driver = h.cli(&set).await.unwrap_err();
    let answer = h.cli_with("user.token", &set).await.unwrap();
    wait_for("the head to go out", &mut h, async |h| {
        shows(h, "#1 green at ").await
    })
    .await;
    let status = h.cli(&["status"]).await.unwrap();
    // GitHub could merge the head from here on, if it were still armed.
    keep_out(&h, KeptOut::No);
    let from = h.events().await.len();
    wait_for("ten more polls", &mut h, async |h| {
        polled_ten_times(h, from).await
    })
    .await;
    let under_the_stop = merged(&h);
    let clear = ["stop", "clear", "--scope", "landing"];
    let cleared = h.cli_with("user.token", &clear).await.unwrap();
    wait_for("the merge", &mut h, async |h| merged(h) == [1]).await;
    let after = h.cli(&["status"]).await.unwrap();
    h.stop().await;

    assert!(
        by_the_driver.contains("only the user sets or clears a STOP: ask the user"),
        "{by_the_driver}"
    );
    let events = h.events().await;
    let seq_of = |name: &str| {
        let event = events.iter().find(|e| e.body.type_name() == name);
        event.unwrap().seq
    };
    assert_eq!(
        answer,
        format!(
            "landing STOP until 2099-12-24T17:00:00Z as event {}: the core arms nothing, also \
             no repaired pull request, and takes out the heads that it armed, and those ready to land that somebody else queued before the STOP. Jobs go on. On a \
             repo that does not require `review`, a head that GitHub is just queueing can still merge: look at its merged \
             pull requests in a few minutes\n",
            seq_of("stop.set")
        )
    );
    assert_eq!(
        cleared,
        format!(
            "cleared the landing STOP as event {}\n",
            seq_of("stop.cleared")
        )
    );
    let lines: Vec<&str> = status.lines().collect();
    assert!(
        lines[1].starts_with("stop landing since 20")
            && lines[1].ends_with(r#"Z until 2099-12-24T17:00:00Z reason: "release freeze""#),
        "{status}"
    );
    assert!(
        lines[2].ends_with(
            r#", held by landing STOP until 2099-12-24T17:00:00Z "add a health endpoint""#
        ),
        "{status}"
    );
    assert_eq!(under_the_stop, Vec::<u64>::new());
    assert!(
        !after.contains("STOP") && !after.contains("stop "),
        "{after}"
    );
    let lander: Vec<&str> = types(&events)
        .into_iter()
        .filter(|name| name.starts_with("lander.") || name.starts_with("stop."))
        .collect();
    assert_eq!(
        lander,
        [
            "lander.arm_requested",
            "lander.armed",
            "stop.set",
            "lander.disarm_requested",
            "lander.disarmed",
            "stop.cleared",
            "lander.arm_requested",
            "lander.armed",
        ]
    );
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// Flow 4 §10: two scoped STOPs through the CLI, kept over a restart of the
/// core. The row runs when the last of them is cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scoped_stops_hold_a_task_over_a_restart_until_both_are_cleared() {
    let mut h = Harness::new().await;
    h.start(None).await;
    let _daemon = enrol(&mut h).await;
    let set = async |h: &Harness, scope: &str, until: &str| {
        let line = ["stop", "set", "--scope", scope, "--until", until];
        let line = [&line[..], &["--reason", "release"]].concat();
        h.cli_with("user.token", &line).await.unwrap()
    };
    let clear = async |h: &Harness, scope: &str| {
        let line = ["stop", "clear", "--scope", scope];
        h.cli_with("user.token", &line).await.unwrap()
    };
    let waits = async |h: &Harness| {
        let status = h.cli(&["status"]).await.unwrap();
        let task = status.lines().find(|line| line.starts_with("task T-1"));
        task.unwrap().to_owned()
    };

    set(&h, "area=core", "2099-12-24T17:00:00Z").await;
    set(&h, "task-class=worker:core:linux", "2099-12-24T18:00:00Z").await;
    h.cli(TASK_ADD).await.unwrap();
    let before = waits(&h).await;
    h.stop().await;
    h.start(None).await;
    let after_restart = waits(&h).await;
    clear(&h, "task-class=worker:core:linux").await;
    let of_the_area = waits(&h).await;
    clear(&h, "area=core").await;
    wait_for("the launch", &mut h, async |h| {
        types(&h.events().await).contains(&"attempt.created")
    })
    .await;
    h.stop().await;

    let by = |scope: &str, hour: u32| {
        format!("task T-1 [P2] queued held: \"{scope} STOP until 2099-12-24T{hour}:00:00Z\"")
    };
    let of_the_class = by("task-class=worker:core:linux", 18);
    assert!(before.starts_with(&of_the_class), "{before}");
    assert_eq!(after_restart, before);
    assert!(
        of_the_area.starts_with(&by("area=core", 17)),
        "{of_the_area}"
    );
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// A scripted sample at 70 % of the 5 h window holds a P2 row, over a restart
/// of the core, and lets a P0 row run. Then one whose line is just under the
/// use: the row launches by the clock alone, and not before the named end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pace_holds_a_p2_row_over_a_restart_and_lets_it_go_when_the_line_has_risen() {
    let mut h = Harness::with_config(CI, "pool = \"sub\"\n").await;
    h.start(None).await;
    let daemon = enrol(&mut h).await;
    daemon.ends_with("T-1", json!({"outcome": "finish"}));
    daemon.ends_with("T-2", json!({"outcome": "finish"}));
    let waits = async |h: &Harness| {
        let status = h.cli(&["status"]).await.unwrap();
        let task = status.lines().find(|line| line.starts_with("task T-1"));
        task.unwrap_or_default().to_owned()
    };
    // Each 0.01 % of the line above its 40 % at the start takes 4.5 s.
    let line_is_over = |basis_points: i64, resets_at: Timestamp| {
        resets_at + Span((basis_points + 1 - 4_000) * 4_500 - Span::hours(5).0)
    };

    let whole = fc_core::writer::now().0 / 1_000 * 1_000;
    let resets_at = Timestamp(whole) + Span::hours(3);
    daemon.shows_usage(70.0, resets_at);
    h.cli(TASK_ADD).await.unwrap();
    wait_for("the hold", &mut h, async |h| {
        waits(h).await.contains("pacing line")
    })
    .await;
    let before = waits(&h).await;
    h.stop().await;
    h.start(None).await;
    let after_restart = waits(&h).await;
    let mut urgent = TASK_ADD.to_vec();
    for (old, new) in [("P2", "P0"), ("task-1", "task-2")] {
        let place = urgent.iter().position(|arg| *arg == old).unwrap();
        urgent[place] = new;
    }
    h.cli(&urgent).await.unwrap();
    let launch_of = |events: &[fc_domain::Event], n: u64| {
        let launch = events.iter().find(
            |e| matches!(&e.body, EventBody::ReservationCharged(c) if c.task_id == Some(TaskId(n))),
        );
        launch.map(|e| e.recorded_at)
    };
    wait_for("the launch of the P0 row", &mut h, async |h| {
        launch_of(&h.events().await, 2).is_some()
    })
    .await;
    assert_eq!(launch_of(&h.events().await, 1), None);

    let resets_soon = fc_core::writer::now() + Span::hours(3) + Span::secs(2);
    daemon.shows_usage(56.0, resets_soon);
    wait_for("the launch of the P2 row", &mut h, async |h| {
        launch_of(&h.events().await, 1).is_some()
    })
    .await;
    h.stop().await;

    let events = h.events().await;
    let opens = line_is_over(5_600, resets_soon);
    assert!(launch_of(&events, 1).unwrap() >= opens);
    let holds = events.iter().filter(|e| {
        matches!(&e.body, EventBody::QueueHeld(held)
            if held.binding.kind() == fc_domain::binding::BindingKind::Pace)
    });
    assert_eq!(holds.count(), 1);
    let end = fc_core::convert::proto_time(line_is_over(7_000, resets_at));
    let (used, reached) = before
        .split_once(" and has reached the pacing line of ")
        .unwrap();
    assert_eq!(
        used,
        "task T-1 [P2] queued held: \"the use of the 5 h window of sub is 70 %"
    );
    let end = format!(
        "; the next start can come at {}Z if no more is used\" \"add a health endpoint\"",
        end.to_string().split(['.', 'Z']).next().unwrap()
    );
    assert!(reached.ends_with(&end), "{before}");
    assert!(after_restart.starts_with(used), "{after_restart}");
    assert!(after_restart.ends_with(&end), "{after_restart}");
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// The use is over the pacing line, so two P2 rows wait. `core task
/// set-priority` puts the younger one first, and P0 takes it past the line. A
/// restart of the core keeps both, and the other row still waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_raised_to_p0_passes_the_line_that_holds_an_older_one() {
    let mut h = Harness::with_config(CI, "pool = \"sub\"\n").await;
    h.start(None).await;
    let daemon = enrol(&mut h).await;
    daemon.ends_with("T-2", json!({"outcome": "finish"}));
    daemon.shows_usage(70.0, fc_core::writer::now() + Span::hours(3));
    wait_for("the sample", &mut h, async |h| {
        types(&h.events().await).contains(&"usage.sampled")
    })
    .await;
    add_row(&h, "older", None).await;
    add_row(&h, "younger", None).await;
    let set = async |h: &Harness, key: &str, priority: &str| {
        let line = ["--idem-key", key, "task", "set-priority", "T-2", priority];
        h.cli(&line).await.unwrap()
    };

    let raised = set(&h, "raise", "P1").await;
    h.stop().await;
    h.start(None).await;
    let retried = set(&h, "raise", "P1").await;
    let held = h.cli(&["status"]).await.unwrap();
    let urgent = set(&h, "urgent", "P0").await;
    let refused = h.cli(&["task", "set-priority", "T-2", "P0"]).await;
    wait_for("the end of T-2", &mut h, async |h| {
        shows(h, "task T-2 [P0] done").await
    })
    .await;
    let after = h.cli(&["status"]).await.unwrap();
    h.stop().await;

    let events = h.events().await;
    let changes = events.iter().filter_map(|e| {
        let EventBody::TaskPriorityChanged(change) = &e.body else {
            return None;
        };
        Some((e.seq, change.from, change.to))
    });
    let [(first, P2, P1), (second, P1, P0)] = changes.collect::<Vec<_>>()[..] else {
        panic!("two changes in {:?}", types(&events));
    };
    let place = "it is number 1 of 2 in the queue: the use of the 5 h window of sub is 70 %";
    for (answer, note) in [
        (&raised, ""),
        (&retried, " (already recorded under this key)"),
    ] {
        let start = format!("set T-2 from P2 to P1 as event {first}{note}: {place}");
        assert!(answer.starts_with(&start), "{answer}");
    }
    assert!(held.contains("task T-2 [P1] queued held: "), "{held}");
    let start = format!("set T-2 from P1 to P0 as event {second}: it ");
    assert!(urgent.starts_with(&start), "{urgent}");
    let refused = refused.unwrap_err();
    assert!(refused.contains("T-2 is "), "{refused}");
    assert!(after.contains("task T-1 [P2] queued held: "), "{after}");
    let launches = types(&events)
        .iter()
        .filter(|name| **name == "attempt.created")
        .count();
    assert_eq!(launches, 1);
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// Each time of the text as `<time>`.
fn without_times(text: &str) -> String {
    let is_time = |word: &str| word.len() == 20 && word.starts_with("20") && word.ends_with('Z');
    let mut shown = String::new();
    let mut rest = text;
    while let Some(at) = (0..rest.len()).find(|at| rest.get(*at..at + 20).is_some_and(is_time)) {
        shown.push_str(&rest[..at]);
        shown.push_str("<time>");
        rest = &rest[at + 20..];
    }
    shown.push_str(rest);
    shown
}

/// Flow 4 §10: what `core queue` prints of a small factory with no host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_says_in_its_order_why_each_task_waits() {
    let mut h = Harness::with_config(CI, &format!("{COMPLEX}pool = \"reviews\"\n")).await;
    h.start(None).await;
    enrol_repo(&mut h).await;
    let empty = h.cli(&["queue"]).await.unwrap();
    add_row(&h, "an old one", None).await;
    add_row(&h, "behind it", Some("T-1")).await;
    add_row(&h, "a \"new\"\nline", None).await;
    h.cli(&["task", "set-priority", "T-3", "P0"]).await.unwrap();
    let stop = [
        "stop",
        "set",
        "--scope",
        "area=docs",
        "--until",
        "2h",
        "--reason",
        "x",
    ];
    h.cli_with("user.token", &stop).await.unwrap();
    let mut stopped = TASK_ADD.to_vec();
    let area = stopped.iter().position(|arg| *arg == "core").unwrap();
    stopped[area] = "docs";
    h.cli(&stopped).await.unwrap();

    let shown = h.cli(&["queue"]).await.unwrap();
    h.stop().await;

    let pool = "pool reviews stale | 5 h: no sample | 7 d: no sample | the pool lets work that is not P0 start: \
                not known\n";
    assert_eq!(
        empty,
        format!("0 running, 0 ready but held, 0 not ready yet\n{pool}")
    );
    let full = "\"no online host with linux has a free slot for fake\"";
    assert_eq!(
        without_times(&shown),
        format!(
            "0 running, 3 ready but held, 1 not ready yet; held most often by limit: {full}\n\
             {pool}\
             1. T-3 [P0] P0 | since <time>: {full} | \"a \\\"new\\\"\\nline\"\n\
             2. T-1 [P2] normal | since <time>: {full} | \"an old one\"\n\
             - T-2 [P2] normal | since <time>: \"waits for T-1\" | \"behind it\"\n\
             3. T-4 [P2] normal | since <time>: \"area=docs STOP until <time>\" | \"add a health endpoint\"\n"
        )
    );
}

/// Flow 2 §8, through the CLI: nobody asked anything, so there is nothing to answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_that_was_asked_nothing_has_no_decision_to_answer() {
    let mut h = Harness::new().await;
    h.start(None).await;
    let before = h.events().await.len();
    let answer = ["decision", "answer", "D-1", "--draft", "1", "--option", "A"];
    let withdraw = ["decision", "withdraw", "D-1", "--reason", "not needed"];

    for line in [&answer[..], &withdraw] {
        for token in ["user.token", "operator.token"] {
            let refused = h.cli_with(token, line).await.unwrap_err();
            let why = "unknown decision D-1: the core has no decision with this id";
            assert!(refused.contains(why), "{refused}");
        }
    }

    let events = h.events().await;
    let mut types = events[before..].iter().map(|event| event.body.type_name());
    assert!(!types.any(|name| name.starts_with("decision.")));
}
