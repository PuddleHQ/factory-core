//! Flow 6 §3.5, group 13: a task with one review goes from `core task add` to
//! its merge through a real core and a real daemon, which die on the way. After
//! it there is one verdict, one status per commit, one merge, and nothing of a
//! run on the host. Each core and daemon is armed for a point of a review from
//! its start, so the worker's run passes the same places unharmed.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::rig::*;
use common::*;
use fc_domain::model::{Cause, CleanupOf, JobKind, JobOutcome, JobState, PrState};
use fc_domain::payload::Judged;
use fc_domain::state::{AttemptState, Job, State};
use fc_domain::{Event, EventBody, RepoName};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(60);

/// A run that adds its pid to `pids`, takes one turn, and then says what comes
/// from `fifo`. It takes a second to end on a SIGTERM, so a run that starts
/// before the one before it has ended is seen beside it (F6-J151).
fn takes_a_turn(pids: &Path, fifo: &Path) -> Value {
    json!({"spawn_log": pids.display().to_string(), "ends_in_ms": 1000, "steps": [
        {"emit": {"type": "system", "subtype": "init", "session_id": "s1", "model": "fake-model", "tools": ["Read"]}},
        {"emit": {"type": "assistant", "message": {"id": "m1", "content": [],
            "usage": {"input_tokens": 3, "output_tokens": 7}}}},
        {"replay": fifo.display().to_string()}
    ]})
}

/// The worker of the one task pushes a change that its review plays. Returns the
/// head.
async fn push_a_change(rig: &Rig, pids: &Path, fifo: &Path) -> String {
    let script = takes_a_turn(pids, fifo).to_string();
    let commit = json!({"file": "fake-script.json", "content": script, "message": "a change"});
    rig.work_and_push(&commit, &[]).await
}

/// The runs in `pids`, in the order of their start.
fn runs(pids: &Path) -> Vec<String> {
    let log = std::fs::read_to_string(pids).unwrap_or_default();
    let pid = |line: &str| line.split(' ').next().unwrap().to_owned();
    log.lines().map(pid).collect()
}

fn is_alive(pid: &str) -> bool {
    std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| !env.is_empty())
}

/// The processes of any attempt of this daemon.
fn processes_of(work_root: &Path) -> Vec<String> {
    let marker = format!("FC_ATTEMPT={}:", work_root.display());
    let is_of_one = |pid: &String| {
        let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        env.split(|b| *b == 0)
            .any(|var| var.starts_with(marker.as_bytes()))
    };
    let all = std::fs::read_dir("/proc").unwrap().flatten();
    let pids = all.map(|entry| entry.file_name().to_string_lossy().into_owned());
    pids.filter(is_of_one).collect()
}

fn reviews(state: &State) -> Vec<&Job> {
    let jobs = state.jobs.values();
    jobs.filter(|job| job.kind() == JobKind::Review).collect()
}

/// How many attempts the reviews have had so far.
async fn attempts_so_far(rig: &Rig) -> usize {
    let state = rig.h.db.store().await.rebuild().await.unwrap();
    reviews(&state).iter().map(|job| job.attempts.len()).sum()
}

/// What must hold after each fault: the task landed `head` with one verdict,
/// one status per commit and one merge, and nothing is left on the host.
/// Returns the state.
async fn assert_landed_once(rig: &mut Rig, head: &str) -> State {
    rig.until("the cleanup of each review", PATIENCE, async |rig| {
        let state = rig.h.db.store().await.rebuild().await.unwrap();
        let done =
            |of| move |e: &Event| matches!(&e.body, EventBody::CleanupDone(done) if done.of == of);
        let events = rig.h.events().await;
        let mut jobs = reviews(&state)
            .into_iter()
            .map(|job| CleanupOf::Job(job.job_id));
        jobs.len() > 0 && jobs.all(|of| events.iter().any(done(of)))
    })
    .await;
    assert_eq!(rig.landed(PATIENCE).await, head);

    let bodies: Vec<EventBody> = rig.h.events().await.into_iter().map(|e| e.body).collect();
    let mut verdicts = Vec::new();
    let mut read_backs = Vec::new();
    for body in &bodies {
        if let EventBody::JudgmentRecorded(judgment) = body {
            let Judged::Review { subject, .. } = &judgment.judged;
            verdicts.push(subject.head_sha.as_str());
        }
        if let EventBody::ReviewStatusPosted(status) = body {
            read_backs.push(status.sha.clone());
        }
        if let EventBody::CleanupDone(done) = body {
            assert!(done.kept.is_empty(), "{done:?}");
        }
    }
    assert_eq!(verdicts, [head]);

    let world = rig.h.fake.world().unwrap();
    let repo = &world.repos[&RepoName::from(REPO)];
    assert_eq!(repo.prs[0].state, PrState::Merged);
    // The other commit is that of the merge queue.
    assert_eq!((read_backs.len(), read_backs[0].as_str()), (2, head));
    let on_github = repo
        .statuses
        .iter()
        .map(|(sha, posted)| (sha.clone(), posted.len()));
    let mut once = [(read_backs[0].clone(), 1), (read_backs[1].clone(), 1)];
    once.sort_unstable();
    assert_eq!(on_github.collect::<Vec<_>>(), once, "one status per commit");

    let work_root = rig.work.path().join("work");
    let left: Vec<PathBuf> = std::fs::read_dir(&work_root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|dir| std::fs::read_dir(dir).unwrap().next().is_some() || !dir.ends_with("T-1"))
        .collect();
    assert_eq!(left, Vec::<PathBuf>::new(), "no directory is left");
    assert_eq!(processes_of(&work_root), Vec::<String>::new());

    let state = rig.h.db.store().await.rebuild().await.unwrap();
    assert_eq!(state.alerts, []);
    state
}

/// The one review ran `lost` attempts that died with a core or a daemon, and
/// one more to its end. None of the deaths counts.
fn assert_attempts(state: &State, lost: usize) {
    let [review] = reviews(state)[..] else {
        unreachable!("one review: {:?}", state.jobs);
    };
    let mut expected = vec![
        AttemptState::Dead {
            cause: Cause::CoreRestart,
            counted: false,
        };
        lost
    ];
    expected.push(AttemptState::Ended);
    let states: Vec<AttemptState> = review.attempts.iter().map(|a| a.state.clone()).collect();
    assert_eq!((review.state, states), (JobState::Succeeded, expected));
}

/// Waits until attempt `n` of the review took its turn. By then the run of each
/// attempt before it is dead.
async fn takes_its_turn(rig: &Rig, pids: &Path, n: u32) {
    rig.until_event(
        "the turn of the last attempt",
        |body| matches!(body, EventBody::RuntimeTurn(turn) if turn.at.attempt == n),
    )
    .await;
    let alive: Vec<bool> = runs(pids).iter().map(|pid| is_alive(pid)).collect();
    let (last, before) = alive.split_last().unwrap();
    assert!(*last && !before.contains(&true), "{alive:?}");
}

/// Five cores die at a point of the one review each. Its attempt goes on when no
/// daemon has heard of it, and is given up otherwise.
///
/// The turn comes first of the points that lose the attempt. A core that dies at
/// one of the others leaves the turn of that attempt in the daemon's spool, and
/// the next core would die at that one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_whose_core_dies_at_each_step_of_its_run_gives_one_verdict() {
    // The point, and the attempts that the review had when the core died.
    let deaths = [
        ("review:dispatch-before-commit", 0),
        ("review:assign-before-send", 1),
        ("review:turn-after-commit", 1),
        ("review:accept-after-commit", 2),
        ("review:assign-after-send", 3),
    ];
    let mut rig = Rig::reviewing([Some(deaths[0].0), None]).await;
    let pids = rig.work.path().join("pids");
    let fifo = mkfifo(rig.work.path(), "verdict.fifo");
    let head = push_a_change(&rig, &pids, &fifo).await;

    for (n, (point, attempts)) in deaths.into_iter().enumerate() {
        rig.core_dies_at(point).await;
        assert_eq!(attempts_so_far(&rig).await, attempts, "{point}");
        rig.h.start(deaths.get(n + 1).map(|next| next.0)).await;
    }
    takes_its_turn(&rig, &pids, 4).await;
    std::fs::write(&fifo, format!("{}\n", review_result())).unwrap();

    let state = assert_landed_once(&mut rig, &head).await;
    assert_attempts(&state, 3);
}

/// Four daemons die at a step of the one review each, and a fifth half way
/// through the cleanup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_whose_daemon_dies_at_each_step_of_its_run_gives_one_verdict() {
    let first = "review:placement-after-fetch";
    let mut rig = Rig::reviewing([None, Some(first)]).await;
    let pids = rig.work.path().join("pids");
    let fifo = mkfifo(rig.work.path(), "verdict.fifo");
    let head = push_a_change(&rig, &pids, &fifo).await;

    let steps = [
        first,
        "review:accept-before-spawn",
        "review:turn-after-spool",
        "review:result-after-spool",
    ];
    for step in steps.windows(2) {
        rig.daemon_after(step[0], Some(step[1])).await;
    }
    takes_its_turn(&rig, &pids, 4).await;
    std::fs::write(&fifo, format!("{}\n", review_result())).unwrap();
    rig.daemon_after(steps[3], Some("review:cleanup-half-done"))
        .await;
    rig.daemon_after("review:cleanup-half-done", None).await;

    let state = assert_landed_once(&mut rig, &head).await;
    assert_attempts(&state, 3);
}

/// The run ends while no core is there, and its daemon dies before one is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_that_ends_while_its_core_and_then_its_daemon_die_gives_its_verdict() {
    let mut rig = Rig::reviewing([None, None]).await;
    let pids = rig.work.path().join("pids");
    let fifo = mkfifo(rig.work.path(), "verdict.fifo");
    let head = push_a_change(&rig, &pids, &fifo).await;
    takes_its_turn(&rig, &pids, 1).await;

    rig.h.stop().await;
    std::fs::write(&fifo, format!("{}\n", review_result())).unwrap();
    let ledger = rig.work.path().join("state/attempts");
    let live = |entry: std::fs::DirEntry| {
        let record = std::fs::read_to_string(entry.path()).unwrap_or_default();
        !record.contains(r#""phase":"ended""#)
    };
    rig.until("the end of the run", PATIENCE, async |_| {
        !std::fs::read_dir(&ledger).unwrap().flatten().any(live)
    })
    .await;
    rig.daemon.kill().await.unwrap();
    rig.daemon = spawn_daemon(rig.work.path(), None);
    rig.h.start(None).await;

    let state = assert_landed_once(&mut rig, &head).await;
    assert_attempts(&state, 0);
}

/// Somebody pushes while the review runs, and the core dies before it sends the
/// kill of that review. No run attested the new head, so the core refuses it
/// until an `unstick` takes the row, and then it gets the one verdict.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_head_that_moves_during_its_review_lands_on_the_verdict_of_the_new_one() {
    let mut rig = Rig::reviewing([Some("review:kill-before-send"), None]).await;
    let pids = rig.work.path().join("pids");
    let [worker, old, new] = ["worker", "old", "new"].map(|name| mkfifo(rig.work.path(), name));
    let say = |fifo: &Path, line: &dyn std::fmt::Display| {
        std::fs::write(fifo, format!("{line}\n")).unwrap();
    };
    std::fs::write(
        rig.work.path().join("script.json"),
        play(&worker).to_string(),
    )
    .unwrap();
    rig.add_task("add a health endpoint", "src/**", "script.json")
        .await;
    rig.started(false, 1).await;
    let first = rig.push_script(&takes_a_turn(&pids, &old));
    say(&worker, &result_line(&first));
    takes_its_turn(&rig, &pids, 1).await;

    let moved = rig.push_script(&play(&new));
    rig.take_over_after("review:kill-before-send").await;
    rig.until_event(
        "the end of the first review",
        |body| matches!(body, EventBody::JobFinished(end) if end.outcome == JobOutcome::Cancelled),
    )
    .await;
    rig.until("the refusal of the new head", PATIENCE, async |rig| {
        let status = rig.h.cli(&["status"]).await.unwrap();
        status.contains("alert pr-refused")
    })
    .await;
    let unstick = ["task", "unstick", "T-1", "--reason", "somebody pushed"];
    rig.h.cli(&unstick).await.unwrap();
    rig.started(false, 2).await;
    say(&worker, &result_line(&moved));
    rig.started(true, 2).await;
    say(&new, &review_result());

    let state = assert_landed_once(&mut rig, &moved).await;
    let ends: Vec<(JobState, usize)> = reviews(&state)
        .iter()
        .map(|job| (job.state, job.attempts.len()))
        .collect();
    assert_eq!(ends, [(JobState::Cancelled, 1), (JobState::Succeeded, 1)]);
    let ordered = |body: &EventBody| matches!(body, EventBody::AttemptKillOrdered(_));
    assert_eq!(count(&rig.h.events().await, ordered), 1);
}
