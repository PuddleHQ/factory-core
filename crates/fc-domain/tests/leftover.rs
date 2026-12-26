//! F5-J83: a `finish` that names no branch closes a task only when nothing is
//! left on the task's branch. The core asks GitHub unless the daemon read that
//! the branch is not there.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{AttemptState, Leftover};
use fc_domain::*;
use serde_json::{Value, json};

fn finish() -> Value {
    worker_payload(&json!({"outcome": "finish"}))
}

/// T-1, whose attempt started from `base` and has ended with a `finish` that
/// names no branch. `read` is the daemon's read of the branch, `None` for one
/// that failed. Returns what the core decided.
fn finished(base: &str, read: Option<&str>) -> (Sim, AttemptRef, Vec<EventBody>) {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    sim.start_from(at, base);
    let decisions = sim.input(match read {
        Some(sha) => result(at, finish(), Some(attestation("task/T-1", sha))),
        None => unread(at, finish()),
    });
    (sim, at, decisions)
}

fn asked(at: AttemptRef) -> EventBody {
    EventBody::BranchReadOrdered(BranchReadOrdered {
        task_id: TaskId(1),
        at,
        repo: REPO.into(),
        branch: "task/T-1".into(),
    })
}

fn owed(at: AttemptRef) -> Vec<Intent> {
    vec![Intent::ReadBranch {
        task_id: TaskId(1),
        at,
        repo: REPO.into(),
        branch: "task/T-1".into(),
    }]
}

fn asks(sim: &Sim) -> bool {
    let mut outbox = sim.state.outbox().into_iter();
    outbox.any(|intent| matches!(intent, Intent::ReadBranch { .. }))
}

fn done(cause: TransitionCause) -> EventBody {
    let done = TaskState::Done { finished_by: None };
    changed(1, TaskState::Running, done, cause)
}

fn open_requested(at: AttemptRef, sha: &str) -> EventBody {
    EventBody::PrOpenRequested(PrOpenRequested {
        task_id: TaskId(1),
        at,
        repo: REPO.into(),
        branch: "task/T-1".into(),
        head_sha: sha.into(),
    })
}

fn refused(at: AttemptRef, started: &str, seen: &str) -> EventBody {
    EventBody::ResultRefused(ResultRefused {
        at,
        refusal: ResultRefusal::UnattestedHead,
        reason: format!(
            "result names no branch, the attempt started from {started}, GitHub has task/T-1 at \
             {seen}"
        ),
    })
}

fn reported_head(sim: &Sim, at: AttemptRef) -> Option<&str> {
    sim.state.attempt(at)?.reported_head_sha.as_deref()
}

#[test]
fn a_task_whose_branch_the_daemon_did_not_find_closes_without_a_question() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(result(at, finish(), None));

    assert_eq!(
        names(&decisions)[..4],
        [
            "result.applied",
            "reservation.released",
            "job.finished",
            "task.state_changed"
        ]
    );
    assert!(decisions.contains(&done(TransitionCause::Finish)));
}

/// Issue 79, and issue 116: whether the daemon read the head that was there
/// before or could read nothing, the result waits, and the core asks GitHub.
#[test]
fn a_result_that_names_no_branch_waits_for_the_cores_own_read_of_it() {
    for read in [Some(HEAD), None] {
        let (sim, at, decisions) = finished(HEAD, read);

        assert_eq!(decisions, [asked(at)], "{read:?}");
        assert_eq!(sim.state.outbox(), owed(at));
        assert_eq!(sim.task_state(1), TaskState::Running);
        assert_eq!(sim.attempt_state(at), AttemptState::Running);
    }
}

/// Issue 79: an earlier attempt pushed the work, and this one had nothing to
/// add. It speaks for the head that it started from.
#[test]
fn work_that_was_there_when_the_attempt_started_gets_its_pull_request() {
    for read in [Some(HEAD), None] {
        let (mut sim, at, _) = finished(HEAD, read);

        let decisions = sim.input(branch_read(at, Some((HEAD, true))));

        assert_eq!(
            decisions[..4],
            [
                EventBody::ResultApplied(ResultApplied {
                    at,
                    outcome: Applied::Worker {
                        outcome: WorkerOutcome::Finish
                    },
                }),
                released(at, ReleaseCause::Ended),
                job_finished(at.job_id.0, JobOutcome::Succeeded),
                open_requested(at, HEAD),
            ],
            "{read:?}"
        );
        assert_eq!(sim.task_state(1), TaskState::Running);
        assert_eq!(reported_head(&sim, at), Some(HEAD));

        sim.input(pr_opened(7, HEAD));
        let on_green = sim.input(green(HEAD));

        assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
        let arm = EventBody::LanderArmRequested(LanderArm {
            pr: pr(7),
            head_sha: HEAD.into(),
        });
        assert_eq!(on_green.first(), Some(&arm), "{read:?}");
    }
}

/// Issue 116: the run pushed, and its result does not say so.
#[test]
fn a_push_that_the_result_does_not_name_is_refused_when_github_shows_it() {
    let (mut sim, at, _) = finished(HEAD, None);

    let decisions = sim.input(branch_read(at, Some((HEAD2, true))));

    assert_eq!(
        decisions[..2],
        [
            refused(at, HEAD, HEAD2),
            classified(at, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    assert_eq!(sim.current(1).attempt, 2);
    assert!(!asks(&sim));
}

/// GitHub may not show a push of moments ago yet, and the daemon saw it.
#[test]
fn a_push_that_the_daemon_saw_is_refused_without_a_question() {
    let (sim, at, decisions) = finished(HEAD, Some(HEAD2));

    let EventBody::ResultRefused(first) = &decisions[0] else {
        panic!("{decisions:?}")
    };
    assert_eq!(
        first.reason,
        format!(
            "result names no branch, the attempt started from {HEAD}, the daemon attested \
             task/T-1 at {HEAD2}"
        )
    );
    assert_eq!((first.at, sim.current(1).attempt), (at, 2));
    assert!(!asks(&sim));
}

/// The branch moved after the daemon read it. The later read counts.
#[test]
fn a_push_between_the_two_reads_is_refused() {
    let (mut sim, at, _) = finished(HEAD, Some(HEAD));

    let decisions = sim.input(branch_read(at, Some((HEAD2, true))));

    assert_eq!(decisions[0], refused(at, HEAD, HEAD2));
}

#[test]
fn a_task_with_nothing_left_on_its_branch_closes() {
    let rows = [
        // A branch that is gone, one at a commit of the integration branch,
        // and one that moved to such a commit during the run.
        (None, None),
        (Some((HEAD, false)), Some(HEAD)),
        (Some((HEAD2, false)), None),
    ];
    for (head, reported) in rows {
        let (mut sim, at, _) = finished(HEAD, None);

        let decisions = sim.input(branch_read(at, head));

        assert!(
            decisions.contains(&done(TransitionCause::Finish)),
            "{head:?}: {decisions:?}"
        );
        assert_eq!(reported_head(&sim, at), reported, "{head:?}");
        assert!(!asks(&sim), "{head:?}");
    }
}

/// T-1 with the red pull request 7 at `HEAD`, and the unstick job of it, which
/// started from `HEAD`.
fn unstick() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
    let fix = sim.current(1);
    sim.start_from(fix, HEAD);
    (sim, fix)
}

/// The same, and the pull request merged at `HEAD` while the job runs.
fn unstick_with_a_merged_pr() -> (Sim, AttemptRef) {
    let (mut sim, fix) = unstick();
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        ..observation(HEAD, Some(Conclusion::Success))
    }));
    (sim, fix)
}

/// The same, and the job has ended with a `finish` that names no branch.
fn finished_after_the_merge() -> (Sim, AttemptRef) {
    let (mut sim, fix) = unstick_with_a_merged_pr();
    assert_eq!(sim.input(unread(fix, finish())), [asked(fix)]);
    (sim, fix)
}

/// A squash leaves the commits of a branch off the integration branch.
#[test]
fn a_branch_that_merged_at_its_head_closes_its_task() {
    let (mut sim, fix) = finished_after_the_merge();

    let decisions = sim.input(branch_read(fix, Some((HEAD, false))));

    assert!(
        decisions.contains(&done(TransitionCause::PrsMerged)),
        "{decisions:?}"
    );
}

/// The pull request merged, and the daemon then saw another push. GitHub may
/// still answer with the head that it merged, so nobody asks it.
#[test]
fn a_push_after_the_merge_that_the_daemon_saw_is_refused_without_a_question() {
    let (mut sim, fix) = unstick_with_a_merged_pr();

    let read = Some(attestation("task/T-1", HEAD2));
    let decisions = sim.input(result(fix, finish(), read));

    let EventBody::ResultRefused(first) = &decisions[0] else {
        panic!("{decisions:?}")
    };
    assert_eq!(
        (first.at, first.refusal),
        (fix, ResultRefusal::UnattestedHead)
    );
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.current(1).attempt, fix.attempt + 1);
    assert!(!asks(&sim));
}

/// Somebody pushed during the run and merged that head by hand. The daemon read
/// a head that the attempt did not start from, and nothing is left on it. A
/// merge into another branch says nothing of the integration branch.
#[test]
fn a_merge_at_the_head_that_the_daemon_read_costs_no_attempt() {
    for (base, relaunches) in [("main", false), ("release", true)] {
        let (mut sim, fix) = unstick();
        sim.input(observed(PrObserved {
            state: PrState::Merged,
            base: base.into(),
            ..observation(HEAD2, Some(Conclusion::Success))
        }));

        let read = Some(attestation("task/T-1", HEAD2));
        let decisions = sim.input(result(fix, finish(), read));

        let closed = decisions.contains(&done(TransitionCause::PrsMerged));
        assert_eq!(closed, !relaunches, "{base}: {decisions:?}");
        assert_eq!(sim.current(1).attempt > fix.attempt, relaunches, "{base}");
        assert!(!asks(&sim));
    }
}

#[test]
fn a_push_after_the_merge_does_not_stay_behind_on_the_branch() {
    let (mut sim, fix) = finished_after_the_merge();

    let decisions = sim.input(branch_read(fix, Some((HEAD2, true))));

    assert_eq!(decisions[0], refused(fix, HEAD, HEAD2));
    let next = sim.current(1);
    sim.start_from(next, HEAD2);
    sim.input(result(next, finish(), Some(attestation("task/T-1", HEAD2))));
    let decisions = sim.input(branch_read(next, Some((HEAD2, true))));
    assert_eq!(decisions[3], open_requested(next, HEAD2));
}

#[test]
fn a_result_that_waits_outlives_its_host_and_a_restart_of_either_side() {
    let (mut sim, at, _) = finished(HEAD, None);

    sim.boot(config(None));
    sim.input(register("h1", 16, &[]));
    assert_eq!(sim.state.outbox(), owed(at));
    sim.advance(Span::hours(5)).tick();
    sim.tick();

    assert_eq!(sim.state.hosts[&"h1".into()].state, HostState::Lost);
    assert_eq!(sim.state.outbox(), owed(at));
    let decisions = sim.input(branch_read(at, Some((HEAD, true))));
    assert_eq!(decisions[3], open_requested(at, HEAD));
    sim.assert_replays();
}

fn failed(at: AttemptRef, refusals: u32, failing_s: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect: Effect::ReadBranch {
            task_id: TaskId(1),
            at,
        },
        refusals,
        failing_s,
        reason: "GitHub answered 502".into(),
    })
}

#[test]
fn a_read_that_keeps_failing_is_told_and_goes_on() {
    let (mut sim, at, _) = finished(HEAD, None);
    let told = Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Task { task_id: TaskId(1) },
        detail: format!(
            "read what is on the branch after {at}, whose result waits: GitHub answered 502"
        ),
    };

    assert_eq!(sim.input(failed(at, 0, 899)), []);
    let on_limit = sim.input(failed(at, 0, 900));
    assert_eq!(on_limit, [EventBody::AlertRaised(told.clone())]);
    assert_eq!(sim.state.outbox(), owed(at));

    let decisions = sim.input(branch_read(at, None));
    assert!(decisions.contains(&EventBody::AlertCleared(told)));
}

/// GitHub refuses the read for good. The result does not wait for an answer
/// that never comes: it is refused, whatever the daemon read, and the task
/// gets to a state that `unstick` takes, with its investigator.
#[test]
fn a_read_that_was_given_up_ends_in_the_relaunch_cap() {
    for read in [Some(HEAD), None] {
        let (mut sim, first, _) = finished(HEAD, read);
        assert_eq!(sim.input(failed(first, 9, 900)).len(), 1, "the alert");

        let mut at = first;
        for attempt in 1..=3 {
            if attempt > 1 {
                at = sim.current(1);
                sim.start_from(at, HEAD);
                assert_eq!(sim.input(unread(at, finish())), [asked(at)]);
            }
            assert_eq!(at.attempt, attempt);
            let decisions = sim.input(failed(at, 10, 900));
            assert!(
                decisions.contains(&EventBody::ResultRefused(ResultRefused {
                    at,
                    refusal: ResultRefusal::UnattestedHead,
                    reason: "result names no branch, and GitHub does not say what is on \
                             task/T-1: GitHub answered 502"
                        .into(),
                })),
                "{read:?}: {decisions:?}"
            );
            assert!(!asks(&sim));
        }

        let row = &sim.state.tasks[&TaskId(1)];
        let reason = BlockedReason::RelaunchCap;
        assert_eq!(row.state, TaskState::Blocked { reason });
        assert_eq!(sim.state.unstick_applies(row).map_err(|r| r.0), Ok(()));
        let last = sim.state.attempt(at).and_then(|run| run.refused.as_deref());
        let why = "result names no branch, and GitHub does not say what is on task/T-1: GitHub \
                   answered 502";
        assert_eq!(last, Some(why), "{read:?}");
        // Its investigator has no model here, so the alert has to say why.
        let told = format!(
            "J-13: 3 counted deaths, and its investigator waits: `tiers.complex` names no \
             runtime. The last result of J-13 was refused: \"{why}\". "
        );
        let [alert] = sim.state.alerts.as_slice() else {
            panic!("{read:?}: {:?}", sim.state.alerts);
        };
        assert!(alert.detail.starts_with(&told), "{}", alert.detail);
        let looked_into = deaths::investigators(&sim);
        assert_eq!(looked_into[0].1, deaths::cap(1, 13, 3), "{read:?}");
    }
}

#[test]
fn a_result_that_waits_holds_up_no_other() {
    let mut sim = Sim::ready();
    let first = sim.start_task(1);
    let second = sim.start_task(2);
    sim.input(unread(first, finish()));

    let decisions = sim.input(result(second, finish(), None));

    assert!(first < second);
    assert!(decisions.contains(&changed(
        2,
        TaskState::Running,
        TaskState::Done { finished_by: None },
        TransitionCause::Finish
    )));
}

/// Nothing asked, so nothing is learned from the answer: the result of an
/// attempt keeps what its daemon read.
#[test]
fn an_answer_that_nobody_waits_for_changes_nothing() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    let kept = sim.state.attempt(at).unwrap().result.clone();

    assert_eq!(sim.input(branch_read(at, Some((HEAD2, true)))), []);

    assert_eq!(sim.state.attempt(at).unwrap().result, kept);
    assert_eq!(kept.unwrap().left, Leftover::Unread);
}
