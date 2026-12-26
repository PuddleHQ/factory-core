//! A binding on its own: its stored form, its words, and when two are one
//! reason.

mod common;
use common::*;
use fc_domain::binding::{Binding, RepairHold, UsageHold};
use fc_domain::model::{JobKind, StopScope, TaskClass};
use fc_domain::pace::{PaceHold, PaceMode, PaceWindow};
use fc_domain::*;
use serde_json::{Value, json};

fn tags(tags: &[&str]) -> Tags {
    tags.iter().map(|tag| (*tag).to_owned()).collect()
}

fn deps(tasks: &[u64]) -> Binding {
    Binding::Deps {
        tasks: tasks.iter().map(|n| TaskId(*n)).collect(),
    }
}

fn needs(decisions: &[&str]) -> Binding {
    Binding::Needs {
        decisions: decisions.iter().map(|d| DecisionId::from(*d)).collect(),
    }
}

fn milestone(goal: u64, milestone: u64) -> Binding {
    Binding::Milestone {
        goal_id: GoalId(goal),
        milestone_id: MilestoneId(milestone),
    }
}

fn repair(number: u64, hold: RepairHold) -> Binding {
    let repo = "acme/widgets".into();
    Binding::Repair {
        pr: PrRef { repo, number },
        hold,
    }
}

fn red_branch(workflow: &str) -> RepairHold {
    RepairHold::RedBranch {
        workflow: workflow.into(),
        branch: "main".into(),
    }
}

fn after(n: u64) -> RepairHold {
    let task_id = TaskId(n);
    RepairHold::Behind { task_id }
}

fn stop(scope: StopScope, until: i64) -> Binding {
    Binding::Stop {
        scope,
        until: Timestamp(until),
    }
}

fn class(kind: JobKind, area: &str, required: &[&str]) -> StopScope {
    StopScope::TaskClass(TaskClass {
        kind,
        area: area.into(),
        tags: tags(required),
    })
}

fn held_pool(pool: &str, hold: UsageHold) -> Binding {
    Binding::Usage {
        pool: pool.into(),
        hold,
    }
}

fn judges(reset_at: Option<i64>) -> UsageHold {
    UsageHold::Judge {
        reset_at: reset_at.map(Timestamp),
    }
}

fn until(reset_at: Option<i64>) -> UsageHold {
    UsageHold::Stop {
        reset_at: reset_at.map(Timestamp),
    }
}

fn paced(pool: &str, window: PaceWindow, mode: PaceMode) -> Binding {
    pace_at(pool, window, mode, 5_360, Some(7))
}

fn pace_at(
    pool: &str,
    window: PaceWindow,
    mode: PaceMode,
    line: u32,
    until: Option<i64>,
) -> Binding {
    Binding::Pace {
        pool: pool.into(),
        hold: PaceHold {
            window,
            used: Bp(5_400),
            line: Bp(line),
            mode,
            until: until.map(Timestamp),
        },
    }
}

fn overlap(file: &str, holder: u64) -> Binding {
    Binding::Overlap {
        file: file.into(),
        task_id: TaskId(holder),
        files_unknown: false,
    }
}

fn unknown(file: &str, holder: u64) -> Binding {
    Binding::Overlap {
        file: file.into(),
        task_id: TaskId(holder),
        files_unknown: true,
    }
}

fn area_cap(area: &str, running: &[u64]) -> Binding {
    Binding::AreaCap {
        area: area.into(),
        running: running.iter().copied().map(TaskId).collect(),
    }
}

fn runtime(name: Option<&str>, required: &[&str]) -> Binding {
    Binding::Runtime {
        runtime: name.map(RuntimeName::from),
        tags: tags(required),
    }
}

fn reservation(cores_milli: u32, required: &[&str]) -> Binding {
    Binding::Reservation {
        size: Size {
            cores_milli,
            ram_mb: 8_192,
            disk_mb: 20_480,
        },
        tags: tags(required),
    }
}

/// Every reason of this table differs from every other one.
fn reasons() -> Vec<Binding> {
    vec![
        backoff(Timestamp(1)),
        deps(&[1]),
        deps(&[1, 2]),
        needs(&["D-1"]),
        needs(&["D-2"]),
        milestone(1, 2),
        milestone(1, 3),
        milestone(2, 2),
        repair(7, RepairHold::Unread),
        repair(8, RepairHold::Unread),
        repair(7, RepairHold::NotRed),
        repair(7, RepairHold::TakenOut),
        repair(7, RepairHold::Stopped),
        repair(7, red_branch("ci")),
        repair(7, red_branch("docs")),
        repair(7, after(1)),
        repair(7, after(2)),
        stop(StopScope::Hard, 1),
        stop(StopScope::Landing, 1),
        stop(StopScope::HostTag("ui".into()), 1),
        stop(StopScope::HostTag("gpu".into()), 1),
        stop(StopScope::Area("ui".into()), 1),
        stop(class(JobKind::Worker, "ui", &["gpu"]), 1),
        stop(class(JobKind::Worker, "ui", &[]), 1),
        held_pool("a", until(Some(1))),
        held_pool("a", UsageHold::Stale),
        held_pool("b", until(Some(1))),
        held_pool("b", UsageHold::Stale),
        held_pool("a", judges(Some(1))),
        held_pool("b", judges(Some(1))),
        paced("a", PaceWindow::FiveH, PaceMode::Hold),
        paced("a", PaceWindow::FiveH, PaceMode::Slow),
        paced("a", PaceWindow::SevenD, PaceMode::Hold),
        paced("b", PaceWindow::FiveH, PaceMode::Hold),
        overlap("src/a.rs", 1),
        overlap("src/a.rs", 2),
        overlap("src/b.rs", 1),
        unknown("src/a.rs", 1),
        area_cap("core", &[1, 2]),
        area_cap("ui", &[1, 2]),
        runtime(Some("claude-cli"), &["linux"]),
        runtime(Some("codex-cli"), &["linux"]),
        runtime(Some("claude-cli"), &["windows"]),
        runtime(None, &["linux"]),
        reservation(4_000, &["linux"]),
        reservation(4_000, &["windows"]),
    ]
}

#[test]
fn a_reason_is_the_same_as_itself_alone() {
    for (i, one) in reasons().iter().enumerate() {
        for (j, other) in reasons().iter().enumerate() {
            assert_eq!(one.same_subject(other), i == j, "{one:?} and {other:?}");
        }
    }
}

#[test]
fn another_number_is_the_same_reason() {
    let pairs = [
        (backoff(Timestamp(1)), backoff(Timestamp(2))),
        (stop(StopScope::Hard, 1), stop(StopScope::Hard, 2)),
        (
            held_pool("a", until(Some(1))),
            held_pool("a", until(Some(2))),
        ),
        (held_pool("a", until(Some(1))), held_pool("a", until(None))),
        (
            held_pool("a", judges(Some(1))),
            held_pool("a", judges(None)),
        ),
        (
            paced("a", PaceWindow::FiveH, PaceMode::Hold),
            pace_at("a", PaceWindow::FiveH, PaceMode::Hold, 5_300, None),
        ),
        (area_cap("ui", &[1, 2]), area_cap("ui", &[1, 3])),
        (
            reservation(4_000, &["linux"]),
            reservation(7_000, &["linux"]),
        ),
    ];

    for (one, other) in pairs {
        assert_ne!(one, other);
        assert!(one.same_subject(&other), "{one:?} and {other:?}");
        assert!(other.same_subject(&one), "{other:?} and {one:?}");
    }
}

#[test]
fn the_hold_of_a_pool_in_judge_has_one_stored_form() {
    let hold = held_pool("sub", judges(Some(7)));
    let form = json!({"kind": "usage", "pool": "sub", "state": "judge", "reset_at": 7});

    assert_eq!(serde_json::to_value(&hold).ok(), Some(form.clone()));
    assert_eq!(serde_json::from_value(form).ok(), Some(hold));
}

#[test]
fn a_milestone_that_holds_has_one_stored_form_and_says_whose_it_is() {
    let hold = milestone(1, 2);
    let form = json!({"kind": "milestone", "goal_id": "GL-1", "milestone_id": "M-2"});

    assert_eq!(serde_json::to_value(&hold).ok(), Some(form.clone()));
    assert_eq!(
        hold.words(&State::default(), |_| String::new()),
        "waits until M-2 starts, the milestone of GL-1"
    );
    assert_eq!(serde_json::from_value(form).ok(), Some(hold));
}

#[test]
fn each_binding_has_one_stored_form() {
    let forms: Vec<(Binding, Value)> = vec![
        (
            backoff(Timestamp(7)),
            json!({"kind": "backoff", "until": 7}),
        ),
        (
            deps(&[12, 3]),
            json!({"kind": "deps", "tasks": ["T-3", "T-12"]}),
        ),
        (
            needs(&["D-1"]),
            json!({"kind": "needs", "decisions": ["D-1"]}),
        ),
        (
            repair(7, RepairHold::NotRed),
            json!({
                "kind": "repair", "pr": {"repo": "acme/widgets", "number": 7}, "state": "not-red"
            }),
        ),
        (
            repair(7, red_branch("ci")),
            json!({
                "kind": "repair", "pr": {"repo": "acme/widgets", "number": 7},
                "state": "red-branch", "workflow": "ci", "branch": "main"
            }),
        ),
        (
            repair(7, after(3)),
            json!({
                "kind": "repair", "pr": {"repo": "acme/widgets", "number": 7}, "state": "behind",
                "task_id": "T-3"
            }),
        ),
        (
            stop(StopScope::Hard, 7),
            json!({"kind": "stop", "scope": "hard", "until": 7}),
        ),
        (
            stop(StopScope::HostTag("gpu".into()), 7),
            json!({"kind": "stop", "scope": {"host-tag": "gpu"}, "until": 7}),
        ),
        (
            held_pool("sub", until(Some(7))),
            json!({"kind": "usage", "pool": "sub", "state": "stop", "reset_at": 7}),
        ),
        (
            held_pool("sub", until(None)),
            json!({"kind": "usage", "pool": "sub", "state": "stop", "reset_at": null}),
        ),
        (
            held_pool("sub", UsageHold::Stale),
            json!({"kind": "usage", "pool": "sub", "state": "stale"}),
        ),
        (
            paced("sub", PaceWindow::SevenD, PaceMode::Hold),
            json!({
                "kind": "pace", "pool": "sub", "window": "seven-d", "used": 5_400,
                "line": 5_360, "mode": "hold", "until": 7
            }),
        ),
        (
            pace_at("sub", PaceWindow::FiveH, PaceMode::Slow, 5_405, None),
            json!({
                "kind": "pace", "pool": "sub", "window": "five-h", "used": 5_400,
                "line": 5_405, "mode": "slow", "until": null
            }),
        ),
        (
            overlap("src/a.rs", 3),
            json!({
                "kind": "overlap", "file": "src/a.rs", "task_id": "T-3", "files_unknown": false
            }),
        ),
        (
            area_cap("ui", &[12, 3]),
            json!({"kind": "area-cap", "area": "ui", "running": ["T-3", "T-12"]}),
        ),
        (
            runtime(Some("claude-cli"), &["linux"]),
            json!({"kind": "runtime", "runtime": "claude-cli", "tags": ["linux"]}),
        ),
        (
            runtime(None, &[]),
            json!({"kind": "runtime", "runtime": null, "tags": []}),
        ),
        (
            reservation(4_000, &["linux"]),
            json!({
                "kind": "reservation",
                "size": {"cores_milli": 4_000, "ram_mb": 8_192, "disk_mb": 20_480},
                "tags": ["linux"]
            }),
        ),
    ];

    for (binding, form) in forms {
        assert_eq!(serde_json::to_value(&binding).unwrap(), form);
        assert_eq!(serde_json::from_value::<Binding>(form).unwrap(), binding);
    }
}

#[test]
fn a_hold_is_stored_with_the_row_or_the_job_it_is_about() {
    let stored = |body: EventBody| serde_json::to_value(body).unwrap();

    assert_eq!(
        stored(row_held(2, backoff(Timestamp(7)))),
        json!({
            "type": "queue.held", "version": 1,
            "payload": {
                "subject": {"kind": "task", "task_id": "T-2"},
                "binding": {"kind": "backoff", "until": 7}
            }
        })
    );
    assert_eq!(
        stored(job_held(13, deps(&[])))["payload"]["subject"],
        json!({"kind": "job", "job_id": "J-13"})
    );
}

#[test]
fn a_binding_says_its_reason_in_words() {
    let words = [
        (backoff(Timestamp(7)), "backoff until 7 ms"),
        (deps(&[3, 12]), "waits for T-3, T-12"),
        (
            needs(&["D-1", "D-2"]),
            "waits for decision D-1 (no decision has this id), D-2 (no decision has this id)",
        ),
        (stop(StopScope::Hard, 7), "hard STOP until 7 ms"),
        (stop(StopScope::Landing, 7), "landing STOP until 7 ms"),
        (
            stop(StopScope::HostTag("gpu".into()), 7),
            "host-tag=gpu STOP until 7 ms",
        ),
        (
            stop(StopScope::Area("ui".into()), 7),
            "area=ui STOP until 7 ms",
        ),
        (
            stop(class(JobKind::Worker, "ui", &["linux", "gpu"]), 7),
            "task-class=worker:ui:gpu,linux STOP until 7 ms",
        ),
        (
            stop(class(JobKind::Review, "", &[]), 7),
            "task-class=review:: STOP until 7 ms",
        ),
        (
            held_pool("sub", until(Some(7))),
            "usage limit of sub until 7 ms",
        ),
        (
            held_pool("sub", until(None)),
            "usage limit of sub, with no known reset time",
        ),
        (
            held_pool("sub", UsageHold::Stale),
            "no fresh usage sample of sub",
        ),
        (
            held_pool("sub", judges(Some(7))),
            "sub has used 70 % or more of its 5 h window, so no frontier work starts until 7 ms",
        ),
        (
            held_pool("sub", judges(None)),
            "sub has used 70 % or more of its 5 h window, so no frontier work starts until its 5 h \
             window resets, at a time that is not known",
        ),
        (
            paced("sub", PaceWindow::SevenD, PaceMode::Hold),
            "the use of the 7 d window of sub is 54 % and has reached the pacing line of 53.6 %; \
             the next start can come at 7 ms if no more is used",
        ),
        (
            pace_at("sub", PaceWindow::FiveH, PaceMode::Slow, 5_405, Some(7)),
            "the use of the 5 h window of sub is 54 % and is close to the pacing line of \
             54.05 %, so only 2 jobs start in 30 min; the next start can come at 7 ms if no more \
             is used",
        ),
        (
            pace_at("sub", PaceWindow::FiveH, PaceMode::Hold, 4_000, None),
            "the use of the 5 h window of sub is 54 % and has reached the pacing line of 40 %; no \
             reset time is known, so the next start is not known either",
        ),
        (
            overlap("src/a.rs", 3),
            "waits for T-3, which may change src/a.rs",
        ),
        (
            unknown("src/a.rs", 3),
            "waits until GitHub shows which files the pull request of T-3 changes",
        ),
        (
            area_cap("ui", &[1, 4]),
            "waits for a place in the area ui: T-1, T-4 are running, and the cap is 2",
        ),
        (
            runtime(Some("claude-cli"), &["gpu", "linux"]),
            "no online host with gpu, linux has a free slot for claude-cli",
        ),
        (
            runtime(Some("claude-cli"), &[]),
            "no online host has a free slot for claude-cli",
        ),
        (
            runtime(None, &["linux"]),
            "the config names no runtime for its tier",
        ),
        (
            reservation(4_000, &["linux"]),
            "no host with linux has 4000 mcores, 8192 MB RAM and 20480 MB disk free",
        ),
    ];

    for (binding, expected) in words {
        assert_eq!(
            binding.words(&State::default(), |time| format!("{} ms", time.0)),
            expected
        );
    }
}

#[test]
fn a_repair_that_is_held_says_why_in_words() {
    let words = [
        (
            repair(7, RepairHold::Unread),
            "waits for an answer of GitHub about acme/widgets#7",
        ),
        (
            repair(7, RepairHold::NotRed),
            "waits for the checks of acme/widgets#7, which is not red now",
        ),
        (repair(7, RepairHold::TakenOut), TAKEN_OUT),
        (repair(7, RepairHold::NotNamed), NOT_NAMED),
        (
            repair(7, RepairHold::NotGreen),
            "the merge queue took the head out, and since then a required check or the review of \
             the head is missing. The core goes on once they pass, but \
                 it starts no review of a head that the queue took out",
        ),
        (
            repair(7, RepairHold::StoppedInQueue),
            "the checks that did not pass in the merge queue were stopped or never ran, and no \
             change of the code helps against that. Add the head to the queue on GitHub again",
        ),
        (
            repair(7, RepairHold::Stopped),
            "the checks that did not pass were stopped or never ran, and no change of the code \
             helps against that. Start them again on GitHub",
        ),
        (
            repair(7, red_branch("ci")),
            "ci fails on main as well, so the fault can be there. The core goes on once it \
             passes there",
        ),
        (
            repair(7, after(3)),
            "waits for T-3, which repairs failed checks of the same repo",
        ),
    ];

    for (binding, expected) in words {
        assert_eq!(
            binding.words(&State::default(), |time| format!("{} ms", time.0)),
            expected
        );
    }
}
