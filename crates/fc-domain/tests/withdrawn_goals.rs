//! Flow 11 §6.1 and F11-J28: what becomes of the rows of a goal that somebody gives up, of what
//! waits for them and of the questions about them. No command does it yet, so the tests give
//! the event.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::{investigators, reach_the_cap};
use common::decisions::*;
use common::drafts::draft;
use common::goals::{add_goal, goal, goal_withdrawn};
use common::red::*;
use common::*;
use fc_domain::decision::{DecisionState, Person};
use fc_domain::decision_view::{Line, Reader};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::{Value, json};

const DONE: TaskState = TaskState::Done { finished_by: None };
const GONE: TaskState = TaskState::Dropped {
    reason: DropReason::GoalWithdrawn { goal_id: GoalId(1) },
};

fn of_goal(n: u64) -> TaskCreated {
    TaskCreated {
        goal: Some(GoalId(1)),
        ..without_area(n)
    }
}

fn after(row: TaskCreated, deps: Vec<Edge>) -> EventBody {
    EventBody::TaskCreated(TaskCreated { deps, ..row })
}

/// GL-1 with these rows, on a host with 8 slots.
fn with_rows(rows: &[u64]) -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut host = registration("h1", 64, &[]);
    host.runtimes = vec![runtime(true, 8)];
    sim.input(EventBody::HostRegistered(host));
    add_goal(&mut sim, 1);
    for n in rows {
        sim.input(EventBody::TaskCreated(of_goal(*n)));
    }
    sim
}

/// Puts T-1 of a scene that has no goals in GL-1. It is there already, so its field says so.
fn give_t1_a_goal(sim: &mut Sim) {
    add_goal(sim, 1);
    sim.state.tasks.get_mut(&TaskId(1)).unwrap().goal = Some(GoalId(1));
}

fn done(n: u64) -> Edge {
    Edge::done(TaskId(n))
}

fn ended(n: u64) -> Edge {
    Edge {
        task_id: TaskId(n),
        until: Until::Ended,
    }
}

fn on(n: u64) -> Subject {
    Subject::Task { task_id: TaskId(n) }
}

fn of_type(decisions: &[EventBody], name: &str) -> Vec<EventBody> {
    let events = decisions.iter().filter(|event| event.type_name() == name);
    events.cloned().collect()
}

fn alerts_of(sim: &Sim, kind: AlertKind) -> Vec<(Subject, &str)> {
    let alerts = sim.state.alerts.iter().filter(|alert| alert.kind == kind);
    alerts
        .map(|alert| (alert.subject.clone(), alert.detail.as_str()))
        .collect()
}

fn ends_with(sim: &mut Sim, n: u64, payload: &Value) -> Vec<EventBody> {
    sim.input(result(sim.current(n), worker_payload(payload), None))
}

fn merged(sim: &mut Sim, head: &str) -> Vec<EventBody> {
    show(sim, head, |shown| {
        shown.state = PrState::Merged;
        shown.merge_commit_sha = Some("c".repeat(40));
    })
}

fn close_of(head: &str) -> EventBody {
    EventBody::PrCloseRequested(PrClose {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: head.into(),
        reason: CloseReason::Dropped,
    })
}

const FOLLOW_UP: &str = "a bug in the parser";

fn follow_up() -> Value {
    json!({"name": FOLLOW_UP, "text": "Fix it.", "deps": [], "required_tags": [],
        "footprint": {"files": [], "area": ""}})
}

// ---------- the rows ----------

/// T-1 waits for T-2, T-2 runs, and T-3 is at its cap with an investigator at work. T-4 is of
/// another goal, and T-5 of none.
fn one_of_each() -> Sim {
    let mut sim = with_rows(&[2, 3]);
    sim.input(EventBody::GoalCreated(goal(2, 1, &["it works"])));
    sim.start(sim.current(2));
    sim.input(after(of_goal(1), vec![done(2)]));
    reach_the_cap(&mut sim, 3);
    sim.input(EventBody::TaskCreated(TaskCreated {
        goal: Some(GoalId(2)),
        ..without_area(4)
    }));
    sim.input(EventBody::TaskCreated(without_area(5)));
    sim
}

fn investigator_states(sim: &Sim) -> Vec<JobState> {
    let all = investigators(sim).into_iter();
    all.map(|(.., state)| state).collect()
}

#[test]
fn a_withdrawal_drops_the_rows_that_do_not_run() {
    let mut sim = one_of_each();
    assert_eq!(investigator_states(&sim), [JobState::Active]);
    let blocked = sim.task_state(3);

    let decisions = sim.input(goal_withdrawn(1));

    let by = TransitionCause::GoalWithdrawn;
    assert_eq!(
        of_type(&decisions, "task.state_changed"),
        [
            changed(1, queued(None), GONE, by),
            changed(3, blocked, GONE, by)
        ]
    );
    assert_eq!(investigator_states(&sim), [JobState::Cancelled]);
    for n in [2, 4, 5] {
        assert_eq!(sim.task_state(n), TaskState::Running, "T-{n}");
    }
    assert_eq!(sim.state.alerts, []);
    assert_eq!(sim.input(goal_withdrawn(1)), []);
    sim.assert_replays();
}

/// What T-2 found on the way is work of its own, so it goes on without the goal.
#[test]
fn a_running_row_of_a_withdrawn_goal_lands_and_its_follow_up_has_no_goal() {
    let mut sim = with_rows(&[1]);
    let at = sim.current(1);
    sim.start(at);
    sim.input(goal_withdrawn(1));

    let branch = "task/T-1";
    let payload = json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": HEAD},
        "pr": {"title": "do the thing", "body_md": "done"},
        "follow_ups": [follow_up()],
    });
    sim.input(result(
        at,
        worker_payload(&payload),
        Some(attestation(branch, HEAD)),
    ));
    sim.input(pr_opened(7, HEAD));
    let found = &sim.state.tasks[&TaskId(2)];
    assert_eq!((found.title.as_str(), found.goal), (FOLLOW_UP, None));
    assert_eq!(found.state, TaskState::Running);
    assert_eq!(sim.task_state(1), TaskState::Running);
    merged(&mut sim, HEAD);

    assert_eq!(sim.task_state(1), DONE);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// T-1 ends for its question, and the row that goes on with the work is a follow-up too.
#[test]
fn work_that_waits_for_a_question_goes_on_without_the_withdrawn_goal() {
    for is_withdrawn in [false, true] {
        let mut sim = with_rows(&[1]);
        let at = sim.current(1);
        sim.start(at);
        if is_withdrawn {
            sim.input(goal_withdrawn(1));
        }

        let payload = json!({"outcome": "finish-needs-decision", "needs_decision": "store"});
        sim.input(result(at, asking(&payload, &[asked("store")]), None));

        let goes_on = &sim.state.tasks[&TaskId(2)];
        let goal = (!is_withdrawn).then_some(GoalId(1));
        assert_eq!((goes_on.goal, &goes_on.state), (goal, &queued(None)));
        sim.assert_replays();
    }
}

/// T-`n` was made for the default of D-1. The goal is withdrawn, and then another option replaces
/// that one.
fn replaced_option_of(sim: &mut Sim, n: u64) {
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        raised_by: None,
        ..question("D-1")
    }));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    sim.input(defaulted("D-1", 1, "A"));
    let task = sim.state.tasks.get_mut(&TaskId(n)).unwrap();
    task.rulings.push(RulingRef {
        decision_id: "D-1".into(),
        ruling_no: 1,
    });
    sim.input(goal_withdrawn(1));
    sim.input(answered("D-1", 1, "B", Person::User));
}

/// T-1 is of the goal and was made for the default of D-1, which another option replaced. What
/// waits for it moves to the rows of that option, so the reason has to be this one.
#[test]
fn a_row_of_a_replaced_option_and_a_withdrawn_goal_ends_for_the_option() {
    let mut sim = with_rows(&[1]);
    sim.start(sim.current(1));
    replaced_option_of(&mut sim, 1);

    sim.input(death(sim.current(1), Cause::InvalidResult));

    let decision_id = "D-1".into();
    let reason = DropReason::RulingReplaced { decision_id };
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
}

/// Ends the run of T-1, or its pull request.
type End = fn(&mut Sim) -> Vec<EventBody>;

#[test]
fn a_running_row_of_a_withdrawn_goal_ends_when_it_would_start_again() {
    let ends: [(&str, End); 4] = [
        ("a death", |sim| {
            sim.input(death(sim.current(1), Cause::InvalidResult))
        }),
        ("a checkpoint", |sim| {
            sim.input(death(sim.current(1), Cause::Checkpoint))
        }),
        ("its pull request closed", |sim| {
            open_pr_of_t1(sim);
            show(sim, HEAD, |shown| shown.state = PrState::Closed)
        }),
        ("a hold on a test", |sim| {
            let check = json!({"kind": "test", "name": "parses"});
            let hold = json!({"reason": "not-reproducible", "check": check});
            ends_with(sim, 1, &json!({"outcome": "hold", "hold": hold}))
        }),
    ];
    for (how, end) in ends {
        let mut sim = with_rows(&[1]);
        sim.start(sim.current(1));
        sim.input(goal_withdrawn(1));
        assert_eq!(sim.task_state(1), TaskState::Running, "{how}");

        let decisions = end(&mut sim);

        assert_eq!(sim.task_state(1), GONE, "{how}");
        assert_eq!(of_type(&decisions, "attempt.created"), [], "{how}");
        sim.assert_replays();
    }
}

/// The run of T-1 finishes with pull request 7.
fn open_pr_of_t1(sim: &mut Sim) {
    sim.input(finish_with_branch(sim.current(1), HEAD));
    sim.input(pr_opened(7, HEAD));
}

/// T-1 is paused.
#[test]
fn a_withdrawal_drops_a_paused_row() {
    let mut sim = with_rows(&[]);
    sim.input(EventBody::DecisionRaised(question("D-1")));
    sim.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..of_goal(1)
    }));
    let paused = TaskState::Paused {
        reason: "a person looks at it".into(),
    };
    sim.input(changed(
        1,
        queued(None),
        paused.clone(),
        TransitionCause::Hold,
    ));
    assert_eq!(sim.task_state(1), paused);

    sim.input(goal_withdrawn(1));

    assert_eq!(sim.task_state(1), GONE);
}

/// The job of T-1 waits for its next attempt when the withdrawal comes.
#[test]
fn a_withdrawal_cancels_the_job_of_a_row_that_waits_for_its_next_run() {
    let mut sim = with_rows(&[1]);
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    assert_eq!(sim.state.jobs[&at.job_id].state, JobState::Active);

    sim.input(goal_withdrawn(1));

    assert_eq!(sim.task_state(1), GONE);
    assert_eq!(sim.state.jobs[&at.job_id].state, JobState::Cancelled);
}

/// The core gives up opening the pull request of T-1, so nobody can close one.
#[test]
fn a_row_whose_pull_request_the_core_gave_up_is_dropped_by_the_command() {
    let mut sim = with_rows(&[1]);
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD));
    let drop_it = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "nobody needs it".into(),
    });
    sim.input(goal_withdrawn(1));
    let still_opens = "T-1 cannot be dropped yet. T-1 is of GL-1, which was withdrawn, so no new \
                       run of it starts. The core still opens its pull request. Wait until `core \
                       status` shows that one, and close it on GitHub: the core then drops T-1. If \
                       the core gives it up, `core task drop T-1 --reason <text>` ends T-1";
    assert_eq!(
        sim.state.admit(&drop_it),
        Err(Refused(still_opens.to_owned()))
    );

    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at,
        },
        refusals: 10,
        failing_s: 900,
        reason: "GitHub answered 404: Not Found".into(),
    }));

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.state.admit(&drop_it), Ok(()));
    sim.input(drop_it);
    let reason = DropReason::User;
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
}

/// Nobody has decided on the death yet when the withdrawal comes.
#[test]
fn a_run_that_died_before_the_withdrawal_gets_no_other_one() {
    for withdrawn_first in [false, true] {
        let mut sim = with_rows(&[1]);
        let at = sim.current(1);
        sim.start(at);
        let mut both = [death(at, Cause::InvalidResult), goal_withdrawn(1)];
        if withdrawn_first {
            both.reverse();
        }
        let mut state = sim.state.clone();
        for body in both {
            state.apply(&Event {
                seq: state.last_seq + 1,
                recorded_at: state.now,
                actor: Actor::Core,
                idem_key: None,
                body,
            });
        }

        let decisions = decide(&state).unwrap();

        assert_eq!(of_type(&decisions, "attempt.created"), []);
        let last = of_type(&decisions, "task.state_changed").pop();
        let Some(EventBody::TaskStateChanged(last)) = last else {
            panic!("{:?}", names(&decisions));
        };
        assert_eq!((last.task_id, last.to), (TaskId(1), GONE));
    }
}

/// T-1 finds that T-9 does the same, so what waits for T-1 follows T-9.
#[test]
fn a_duplicate_of_a_withdrawn_goal_leaves_what_waits_for_it_to_the_original() {
    let mut sim = with_rows(&[1]);
    sim.start(sim.current(1));
    sim.start_row(without_area(9));
    sim.input(after(without_area(5), vec![done(1)]));
    sim.input(goal_withdrawn(1));

    let hold = json!({"reason": "duplicate", "of_task": "T-9"});
    ends_with(&mut sim, 1, &json!({"outcome": "hold", "hold": hold}));

    let task_id = TaskId(9);
    let reason = DropReason::DuplicateOf { task_id };
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
    ends_with(&mut sim, 9, &json!({"outcome": "finish"}));
    assert_eq!(sim.task_state(5), TaskState::Running);
    assert_eq!(sim.state.alerts, []);
}

// ---------- the pull request ----------

/// The withdrawal is no reason to take work back that is on its way.
#[test]
fn an_armed_or_queued_pull_request_of_a_withdrawn_goal_still_merges() {
    for is_queued in [false, true] {
        let mut sim = with_rows(&[1]);
        sim.start(sim.current(1));
        open_pr_of_t1(&mut sim);
        show(&mut sim, HEAD, |_| {});
        sim.input(armed(HEAD));
        show(&mut sim, HEAD, |shown| {
            shown.auto_merge = true;
            shown.queue_entry = is_queued.then(|| QueueEntry {
                state: "QUEUED".into(),
                enqueued_at: None,
                commit_sha: None,
            });
        });

        assert_eq!(sim.input(goal_withdrawn(1)), []);
        assert_eq!(sim.task_state(1), TaskState::Running);
        merged(&mut sim, HEAD);

        assert_eq!(sim.task_state(1), DONE);
        assert_eq!(sim.state.alerts, []);
        sim.assert_replays();
    }
}

#[test]
fn a_review_goes_on_when_the_goal_is_withdrawn() {
    let mut sim = landing_on(&["ci", "review"]);
    give_t1_a_goal(&mut sim);
    show(&mut sim, HEAD, |shown| shown.checks.truncate(1));
    let review = start_review(&mut sim, head(7, HEAD));

    let decisions = sim.input(goal_withdrawn(1));

    assert_eq!(decisions, []);
    assert_eq!(sim.state.jobs[&review.job_id].state, JobState::Active);
    sim.input(verdict_of(review, "pass", &[]));
    assert_eq!(sim.state.judgments.len(), 1);
}

/// T-2 repairs pull request 7 of T-1. It is a row of the goal too, and a new round has none.
#[test]
fn the_repairs_of_a_withdrawn_goal_go_on() {
    let mut sim = landing_on(&["ci", "review"]);
    give_t1_a_goal(&mut sim);
    show_red(&mut sim, HEAD);
    let round = fix_round(&sim).unwrap();
    sim.start(round);
    assert_eq!(sim.state.tasks[&TaskId(2)].goal, Some(GoalId(1)));

    sim.input(goal_withdrawn(1));
    assert_eq!(sim.task_state(2), TaskState::Running);
    sim.input(death(round, Cause::InvalidResult));
    assert_eq!(sim.task_state(2), TaskState::Running);

    next_red_head(&mut sim, &sha(2));

    let next = &sim.state.tasks[&TaskId(3)];
    assert_eq!((&next.state, next.goal), (&TaskState::Running, None));
    assert_eq!(sim.task_state(1), TaskState::Running);
}

/// The investigator T-5 says that no repair helps. Nobody wants a new plan either.
#[test]
fn no_redesign_is_asked_for_a_withdrawn_goal() {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    give_t1_a_goal(&mut sim);
    sim.input(goal_withdrawn(1));
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));

    let decisions = investigated(&mut sim, &redesign(), &sha(4));

    assert_eq!(of_type(&decisions, "decision.raised"), []);
    assert_eq!(sim.task_state(1), GONE);
    assert_eq!(
        of_type(&decisions, "pr.close_requested"),
        [close_of(&sha(4))]
    );
    let reason = DropReason::PrClosed;
    assert_eq!(sim.task_state(5), TaskState::Dropped { reason });
}

/// T-1 lost pull request 7 by a close and runs again. Then somebody opened that one again.
#[test]
fn the_end_of_the_row_closes_a_pull_request_that_was_opened_again_and_says_why() {
    let mut sim = with_rows(&[1]);
    sim.start(sim.current(1));
    open_pr_of_t1(&mut sim);
    for state in [PrState::Closed, PrState::Open] {
        show(&mut sim, HEAD, |shown| shown.state = state);
    }
    let again = sim.current(1);
    sim.start(again);
    sim.input(goal_withdrawn(1));
    assert_eq!(sim.task_state(1), TaskState::Running);

    let decisions = sim.input(death(again, Cause::InvalidResult));

    assert_eq!(sim.task_state(1), GONE);
    assert_eq!(of_type(&decisions, "pr.close_requested"), [close_of(HEAD)]);
    let told = "somebody opened this pull request again after a close. The core closes the pull \
                request, because T-1 is of GL-1, which was withdrawn. The branch task/T-1 stays. \
                Once the pull request is closed, you can open it again on GitHub, and the core \
                leaves it open";
    let subject = Subject::Pr { pr: pr(7) };
    assert_eq!(alerts_of(&sim, AlertKind::PrClosed), [(subject, told)]);
}

// ---------- a STOP, and unstick ----------

/// What a person reads of T-1 in place of `core task unstick`.
const NO_NEW_RUN: &str = "T-1 is of GL-1, which was withdrawn, so no new run of it starts. Close \
                          acme/widgets#7 on GitHub, and the core then drops T-1";

/// Pull request 7 of T-1 has a check that somebody stopped, so T-1 waits for a person. The
/// command that a person gave under the STOP waits for its end.
#[test]
fn a_hard_stop_does_not_hold_the_drops_and_no_unstick_waits_for_its_end() {
    let mut sim = with_rows(&[1]);
    sim.start(sim.current(1));
    open_pr_of_t1(&mut sim);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(stop(StopScope::Hard));
    sim.input(EventBody::TaskCreated(of_goal(2)));
    sim.input(unstick(1, "again"));
    assert!(sim.state.tasks[&TaskId(1)].unstick.is_some());

    let decisions = sim.input(goal_withdrawn(1));

    assert_eq!(sim.task_state(2), GONE);
    assert_eq!(sim.task_state(1), TaskState::Running);
    let cancelled = EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
        task_id: TaskId(1),
        reason: NO_NEW_RUN.into(),
    });
    assert_eq!(of_type(&decisions, "task.unstick_cancelled"), [cancelled]);
    let after = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));
    assert_eq!(of_type(&after, "attempt.created"), []);
    assert_eq!(
        sim.state.admit(&unstick(1, "again")),
        Err(Refused(NO_NEW_RUN.into()))
    );
    let [(_, red)] = alerts_of(&sim, AlertKind::PrRed)[..] else {
        panic!("one alert");
    };
    assert!(red.ends_with(NO_NEW_RUN), "{red}");

    // The way out that both name does end the task.
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..observation(HEAD, STOPPED)
    }));
    assert_eq!(sim.task_state(1), GONE);
}

/// GitHub does not say which files pull request 7 changes, and T-2 waits for them.
#[test]
fn the_alert_on_unknown_files_says_that_a_close_drops_the_row() {
    let mut sim = with_rows(&[1]);
    sim.start(sim.current(1));
    open_pr_of_t1(&mut sim);
    let mut shown = observation(HEAD, None);
    shown.changed_files = None;
    sim.input(observed(shown));
    let mut waits = without_area(2);
    waits.footprint.files = vec!["src/a.rs".into()];
    sim.input(EventBody::TaskCreated(waits));
    sim.input(goal_withdrawn(1));

    sim.wait(knobs::FILES_UNKNOWN_ALERT);

    let [(_, told)] = alerts_of(&sim, AlertKind::PrFilesUnknown)[..] else {
        panic!("one alert");
    };
    let close = " A close lets the others go on. After a close on GitHub the core drops T-1. If ";
    assert!(told.contains(close), "{told}");
}

// ---------- what waits for the rows ----------

/// T-1 is dropped, and T-2 runs to its end. T-3 to T-6 are of no goal or of another one, and wait
/// for the work of one of them or for its end.
#[test]
fn a_row_that_waits_for_the_work_of_a_dropped_one_is_told_and_one_that_waits_for_its_end_starts() {
    let mut sim = with_rows(&[2]);
    sim.input(EventBody::GoalCreated(goal(2, 1, &["it works"])));
    sim.start(sim.current(2));
    sim.input(after(of_goal(1), vec![done(2)]));
    let of_another = TaskCreated {
        goal: Some(GoalId(2)),
        ..without_area(4)
    };
    sim.input(after(without_area(3), vec![done(1)]));
    sim.input(after(of_another, vec![done(1)]));
    sim.input(after(without_area(5), vec![ended(1)]));
    sim.input(after(without_area(6), vec![done(2)]));

    sim.input(goal_withdrawn(1));

    let told = "T-1 was dropped with its goal GL-1, which was withdrawn, and no task does its work";
    let lost = alerts_of(&sim, AlertKind::DepDropped);
    assert_eq!(lost, [(on(3), told), (on(4), told)]);
    for n in [3, 4, 6] {
        assert_eq!(sim.task_state(n), queued(None), "T-{n}");
    }
    assert_eq!(sim.task_state(5), TaskState::Running);

    // The work of T-2 stays, so it counts.
    ends_with(&mut sim, 2, &json!({"outcome": "finish"}));
    assert_eq!(sim.task_state(6), TaskState::Running);

    // A person says that T-3 does not need it, as with `core task remove-dep`.
    sim.input(EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(3),
        dep: TaskId(1),
        to: vec![],
        cause: DepCause::Removed,
    }));
    assert_eq!(sim.task_state(3), TaskState::Running);
    assert_eq!(alerts_of(&sim, AlertKind::DepDropped), [(on(4), told)]);
    sim.assert_replays();
}

/// GitHub merged pull request 7 of T-1 before the core could close it. Only a person knows whether
/// T-2 needs more than what merged.
#[test]
fn a_row_that_waits_for_a_dropped_one_whose_pull_request_merged_first_is_told_of_the_merge() {
    let ways: [(&str, End); 2] = [
        ("a poll shows it", |sim| merged(sim, HEAD)),
        ("the close finds it", |sim| {
            let EventBody::PrCloseRequested(close) = close_of(HEAD) else {
                panic!("a close");
            };
            sim.input(EventBody::PrClosed(PrClosed {
                close,
                merge_commit_sha: Some("c".repeat(40)),
            }))
        }),
    ];
    for (how, merges) in ways {
        let mut sim = with_rows(&[1]);
        sim.start(sim.current(1));
        open_pr_of_t1(&mut sim);
        sim.input(observed(observation(HEAD, STOPPED)));
        sim.input(after(without_area(2), vec![done(1)]));
        sim.input(unstick(1, "again"));
        reach_the_cap(&mut sim, 1);
        sim.input(goal_withdrawn(1));
        assert_eq!(sim.task_state(1), GONE, "{how}");
        let gone =
            "T-1 was dropped with its goal GL-1, which was withdrawn, and no task does its work";
        assert_eq!(alerts_of(&sim, AlertKind::DepDropped), [(on(2), gone)]);

        merges(&mut sim);

        let told = "T-1 was dropped with its goal GL-1, which was withdrawn, but acme/widgets#7 \
                    merged with work of it. If T-2 needs no more than that, `core task remove-dep \
                    T-2 T-1` lets it go on";
        assert_eq!(
            alerts_of(&sim, AlertKind::DepDropped),
            [(on(2), told)],
            "{how}"
        );
        let removed = EventBody::TaskDepChanged(TaskDepChanged {
            task_id: TaskId(2),
            dep: TaskId(1),
            to: vec![],
            cause: DepCause::Removed,
        });
        assert_eq!(sim.state.admit(&removed), Ok(()));
        sim.input(removed);
        assert_eq!(sim.task_state(2), TaskState::Running, "{how}");
        assert_eq!(alerts_of(&sim, AlertKind::DepDropped), []);
    }
}

/// T-1 found T-2 before the withdrawal, and T-2 did not start. T-3 is no follow-up.
#[test]
fn a_follow_up_that_goes_with_the_goal_is_told() {
    let mut sim = with_rows(&[1]);
    let at = sim.current(1);
    sim.start(at);
    // No room comes free for what waits.
    sim.input(EventBody::HostHeartbeat(HostHeartbeat {
        host_id: "h1".into(),
        load: HostLoad::default(),
        runtimes: vec![runtime(true, 0)],
    }));
    sim.input(after(of_goal(2), vec![done(1)]));
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish", "follow_ups": [follow_up()]})),
        None,
    ));
    let found = &sim.state.tasks[&TaskId(3)];
    assert_eq!((&found.state, found.goal), (&queued(None), Some(GoalId(1))));

    sim.input(goal_withdrawn(1));

    assert_eq!((sim.task_state(2), sim.task_state(3)), (GONE, GONE));
    let told = format!(
        "T-1 asked for T-3, \"a bug in the parser\", while it worked on GL-1, which was withdrawn. \
         So the core dropped T-3, and it cannot tell whether T-3 is about something else. If it \
         still matters, add it again: {ADD_A_TASK}"
    );
    assert_eq!(
        alerts_of(&sim, AlertKind::FollowUpsDropped),
        [(on(3), told.as_str())]
    );
}

/// T-1 found T-2 for the default of D-1, which another option replaced, and the goal of both was
/// withdrawn. The option is the reason of the drop, so the alert names that.
#[test]
fn a_follow_up_of_a_replaced_option_and_a_withdrawn_goal_is_told_of_the_option() {
    let mut sim = with_rows(&[1]);
    let at = sim.current(1);
    sim.start(at);
    ends_with(
        &mut sim,
        1,
        &json!({"outcome": "finish", "follow_ups": [follow_up()]}),
    );
    sim.start(sim.current(2));
    replaced_option_of(&mut sim, 2);

    sim.input(death(sim.current(2), Cause::InvalidResult));

    let decision_id = "D-1".into();
    let reason = DropReason::RulingReplaced { decision_id };
    assert_eq!(sim.task_state(2), TaskState::Dropped { reason });
    let told = format!(
        "T-1 asked for T-2, \"a bug in the parser\", while it worked on option \"A\" of D-1, \
         which another option replaced. So the core dropped T-2, and it cannot tell whether \
         T-2 is about something else. If it still matters, add it again: {ADD_A_TASK}"
    );
    assert_eq!(
        alerts_of(&sim, AlertKind::FollowUpsDropped),
        [(on(2), told.as_str())]
    );
}

// ---------- the questions ----------

/// A question from a result can be about more than the row that waits for it, so it stays, as
/// after `core task drop`. Nobody needs the answer now, so the driver can withdraw it.
#[test]
fn a_row_that_waits_for_a_decision_is_dropped_and_the_question_stays() {
    let mut sim = with_rows(&[]);
    sim.defaults_apply = false;
    sim.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..of_goal(1)
    }));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        raised_by: None,
        ..question("D-1")
    }));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    assert_eq!(sim.task_state(1), queued(None));
    assert!(sim.state.admit(&withdrawn("D-1")).is_err());

    sim.input(goal_withdrawn(1));

    assert_eq!(sim.task_state(1), GONE);
    let state = |sim: &Sim| sim.state.decisions[&"D-1".into()].state.clone();
    assert_eq!(state(&sim), DecisionState::Open);
    assert_eq!(sim.state.admit(&withdrawn("D-1")), Ok(()));
    sim.input(answered("D-1", 1, "A", Person::Driver));
    assert_eq!(sim.task_state(1), GONE);
}

/// T-1 waits for the redesign D-1.
fn asks() -> Sim {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    give_t1_a_goal(&mut sim);
    investigated(&mut sim, &redesign(), &sha(4));
    assert_eq!(
        sim.task_state(1),
        TaskState::Blocked {
            reason: BlockedReason::Redesign
        }
    );
    sim
}

fn write_the_draft(sim: &mut Sim) -> Vec<EventBody> {
    let of = |id, key: &str| full_option(id, "easy", &[row_of(key, &[])]);
    let entry = entry_of(&[of("A", "r1"), of("B", "b1")]);
    draft(sim, "D-1", 1, &json!({"entry": entry}))
}

fn page(sim: &Sim) -> String {
    let reader = Reader {
        person: Person::User,
        time: |at| at.0.to_string(),
        defaults_apply: false,
    };
    let lines = decision_shown(&sim.state, "D-1", reader);
    let lines = lines.into_iter().map(|line| match line {
        Line::Core(text) | Line::Command(text) | Line::Terminal(text) => format!("{text}\n"),
        Line::Quote(text) => format!("| {text}\n"),
    });
    lines.collect()
}

/// Flow 2 §8.1. A question of the user waits for the user, whatever becomes of the goal.
#[test]
fn a_withdrawal_closes_the_redesign_of_the_driver_and_not_that_of_the_user() {
    let state = |sim: &Sim| sim.state.decisions[&"D-1".into()].state.clone();
    let mut drivers = asks();
    write_the_draft(&mut drivers);
    let mut users = asks();
    write_the_draft(&mut users);
    let mark = marked("D-1", "it sets the direction", Person::User);
    users.input(EventBody::DecisionMarkedFundamental(mark));
    let mut unrated = asks();

    let decisions = drivers.input(goal_withdrawn(1));
    users.input(goal_withdrawn(1));
    unrated.input(goal_withdrawn(1));

    let closes = closed("D-1", decision::ClosedAs::OriginalDropped);
    assert_eq!(
        of_type(&decisions, "decision.closed"),
        std::slice::from_ref(&closes)
    );
    assert_eq!(
        of_type(&decisions, "pr.close_requested"),
        [close_of(&sha(4))]
    );
    for sim in [&drivers, &users, &unrated] {
        assert_eq!(sim.task_state(1), GONE);
    }
    assert_eq!(state(&users), DecisionState::Open);
    assert_eq!(state(&unrated), DecisionState::Raised);
    // The draft rates it as the driver's, and nobody needs the answer.
    let decisions = write_the_draft(&mut unrated);
    assert_eq!(of_type(&decisions, "decision.closed"), [closes]);

    let page = page(&users);
    let who = "T-1 (dropped, because its goal GL-1 was withdrawn):\n";
    assert!(page.contains(who), "{page}");
    let why = "Whoever withdrew GL-1 gave this reason:\n| nobody needs it\nT-1 has ended.";
    assert!(page.contains(why), "{page}");
    // The answer starts the work all the same, and the goal takes no row of it.
    users.input(answered("D-1", 1, "A", Person::User));
    let made = &users.state.tasks[&TaskId(6)];
    assert_eq!((&made.state, made.goal), (&TaskState::Running, None));
    assert_eq!(users.task_state(1), GONE);
}

// ---------- the names ----------

/// The names in a stored event are for ever.
#[test]
fn a_withdrawn_goal_is_stored_as_the_flows_name_it() {
    let reason = DropReason::GoalWithdrawn { goal_id: GoalId(1) };
    let stored = json!({"kind": "goal-withdrawn", "goal_id": "GL-1"});
    assert_eq!(serde_json::to_value(&reason).unwrap(), stored);
    assert_eq!(
        serde_json::from_value::<DropReason>(stored).unwrap(),
        reason
    );
    let cause = serde_json::to_value(TransitionCause::GoalWithdrawn).unwrap();
    assert_eq!(cause, "goal-withdrawn");
}
