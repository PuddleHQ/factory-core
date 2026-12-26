//! Flow 4 §2: what becomes of an edge when the task behind it ends.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn row_with(n: u64, edges: Vec<Edge>) -> EventBody {
    let mut row = without_area(n);
    row.deps = edges;
    EventBody::TaskCreated(row)
}

fn waiting_for(n: u64, deps: &[u64]) -> EventBody {
    row_with(n, deps.iter().map(|n| Edge::done(TaskId(*n))).collect())
}

fn ended(n: u64) -> Edge {
    Edge {
        task_id: TaskId(n),
        until: Until::Ended,
    }
}

fn deps(tasks: &[u64]) -> Binding {
    Binding::Deps {
        tasks: tasks.iter().map(|n| TaskId(*n)).collect(),
    }
}

fn duplicate_of(n: u64) -> TaskState {
    TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(n) },
    }
}

const BY_USER: TaskState = TaskState::Dropped {
    reason: DropReason::User,
};
const DONE: TaskState = TaskState::Done { finished_by: None };

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

/// Puts row `n` in state `to`, for an end that no rule gives it yet.
fn put(sim: &mut Sim, n: u64, to: TaskState) -> Vec<EventBody> {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold))
}

fn finish(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    let payload = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(sim.current(n), payload, None))
}

/// The work of row `n` goes on in a follow-up that waits for a decision.
fn finish_undecided(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    let payload =
        worker_payload(&json!({"outcome": "finish-needs-decision", "needs_decision": "q1"}));
    sim.input(result(sim.current(n), payload, None))
}

/// The worker of row `n` finds that it is a duplicate of `of`.
fn hold_duplicate(sim: &mut Sim, n: u64, of: u64) -> Vec<EventBody> {
    let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
    let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
    sim.input(result(sim.current(n), payload, None))
}

fn moved(row: u64, dep: u64, to: &[u64], cause: DepCause) -> EventBody {
    EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(row),
        dep: TaskId(dep),
        to: to.iter().map(|n| TaskId(*n)).collect(),
        cause,
    })
}

/// The decisions on edges and on what holds a row.
fn on_edges(decisions: Vec<EventBody>) -> Vec<EventBody> {
    decisions
        .into_iter()
        .filter(|body| matches!(body, EventBody::TaskDepChanged(_) | EventBody::QueueHeld(_)))
        .collect()
}

fn edges_of(sim: &Sim, n: u64) -> Vec<(u64, Until)> {
    let deps = &sim.state.tasks[&TaskId(n)].deps;
    deps.iter().map(|(dep, until)| (dep.0, *until)).collect()
}

fn lost(row: u64, dep: u64) -> Alert {
    Alert {
        kind: AlertKind::DepDropped,
        subject: Subject::Task {
            task_id: TaskId(row),
        },
        detail: format!("T-{dep} ended, and no task does its work"),
    }
}

/// `Sim::ready` with a running T-1 and T-2, which waits for it.
fn one_waits() -> Sim {
    let (mut sim, _) = Sim::running();
    sim.input(waiting_for(2, &[1]));
    sim
}

#[test]
fn an_edge_follows_the_row_that_finishes_the_work() {
    let mut sim = one_waits();
    let payload =
        worker_payload(&json!({"outcome": "finish-needs-decision", "needs_decision": "q1"}));

    let decisions = sim.input(result(sim.current(1), payload, None));

    let undecided = Binding::Needs {
        decisions: ["D-1".into()].into(),
    };
    // No tier has a runtime for the drafter of the decision.
    let drafter = *sim.state.jobs.keys().next_back().unwrap();
    let no_tier = Binding::Runtime {
        runtime: None,
        tags: Tags::default(),
    };
    assert_eq!(
        on_edges(decisions),
        [
            moved(2, 1, &[3], DepCause::FinishedBy),
            row_held(2, deps(&[3])),
            row_held(3, undecided),
            job_held(drafter.0, no_tier),
        ]
    );
    assert_eq!(sim.task_state(2), queued(None));
    sim.assert_replays();
}

#[test]
fn an_edge_follows_a_duplicate_to_its_original_and_its_end_releases_the_row() {
    let mut sim = one_waits();
    sim.start_task(3);

    let on_drop = hold_duplicate(&mut sim, 1, 3);
    let waits = sim.task_state(2);
    finish(&mut sim, 3);

    assert_eq!(
        on_edges(on_drop),
        [
            moved(2, 1, &[3], DepCause::Duplicate),
            row_held(2, deps(&[3])),
        ]
    );
    assert_eq!(waits, queued(None));
    assert_eq!(sim.task_state(2), TaskState::Running);
    sim.assert_replays();
}

#[test]
fn an_edge_that_moves_to_a_done_task_releases_the_row_in_the_same_pass() {
    let mut sim = one_waits();
    sim.start_task(3);
    finish(&mut sim, 3);

    let decisions = hold_duplicate(&mut sim, 1, 3);

    assert_eq!(
        on_edges(decisions),
        [moved(2, 1, &[3], DepCause::Duplicate)]
    );
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// T-3 waits for T-1, a duplicate of T-2 whose pull request is in review. The
/// verdict ends nothing: T-2 is done with its merge.
#[test]
fn a_row_behind_a_reviewed_pull_request_waits_for_its_merge_and_not_for_the_verdict() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 2, 7, HEAD);
    sim.start_task(1);
    sim.input(waiting_for(3, &[1]));
    let review = start_review(&mut sim, head(7, HEAD));

    let on_move = hold_duplicate(&mut sim, 1, 2);
    let held_by = [edges_of(&sim, 3), vec![(2, Until::Done)]];
    let under_review = active_review(&sim, 7);
    sim.input(verdict_of(review, "pass", &[]));
    let after_the_verdict = [sim.task_state(2), sim.task_state(3)];
    let mut merged = seen(7, HEAD);
    merged.state = PrState::Merged;
    sim.input(observed(merged));

    assert!(on_move.contains(&moved(3, 1, &[2], DepCause::Duplicate)));
    assert_eq!(held_by[0], held_by[1]);
    assert_eq!(under_review, Some((review.job_id.0, head(7, HEAD))));
    assert_eq!(after_the_verdict, [TaskState::Running, queued(None)]);
    assert_eq!(
        [sim.task_state(2), sim.task_state(3)],
        [DONE, TaskState::Running]
    );
    sim.assert_replays();
}

/// The work of T-1 goes on in the follow-up T-3 while a review of its pull
/// request runs. The merge of that pull request is not the end of the work.
#[test]
fn an_edge_that_moved_to_a_follow_up_is_not_met_by_the_merge_of_the_reviewed_pull_request() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let review = reviewed_by_the_core(&mut sim);
    sim.input(waiting_for(2, &[1]));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
    sim.start(sim.current(1));

    let on_finish = finish_undecided(&mut sim, 1);
    sim.input(death(review, Cause::Cancelled));
    let mut merged = seen(7, HEAD);
    merged.state = PrState::Merged;
    sim.input(observed(merged));

    assert!(on_finish.contains(&moved(2, 1, &[3], DepCause::FinishedBy)));
    assert_eq!(sim.task_state(1), finished_by(3));
    assert_eq!(edges_of(&sim, 2), [(3, Until::Done)]);
    assert_eq!(sim.task_state(2), queued(None));
}

#[test]
fn an_edge_moves_along_a_chain_to_its_last_task() {
    let mut sim = one_waits();
    sim.start_task(3);
    sim.start_row(without_area(4));
    put(&mut sim, 3, finished_by(4));

    let decisions = hold_duplicate(&mut sim, 1, 3);

    assert_eq!(
        on_edges(decisions),
        [
            moved(2, 1, &[3], DepCause::Duplicate),
            moved(2, 3, &[4], DepCause::FinishedBy),
            row_held(2, deps(&[4])),
        ]
    );
}

#[test]
fn a_new_row_that_names_a_duplicate_waits_for_the_original() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    hold_duplicate(&mut sim, 1, 2);

    let decisions = sim.input(waiting_for(3, &[1]));

    assert_eq!(
        on_edges(decisions),
        [
            moved(3, 1, &[2], DepCause::Duplicate),
            row_held(3, deps(&[2])),
        ]
    );
}

/// T-4 waits for T-3 and T-3 for T-2, so T-2 cannot wait for T-4.
#[test]
fn a_move_that_would_close_a_cycle_removes_the_edge() {
    let mut sim = one_waits();
    sim.input(waiting_for(3, &[2]));
    sim.input(waiting_for(4, &[3]));

    let decisions = hold_duplicate(&mut sim, 1, 4);

    assert_eq!(on_edges(decisions), [moved(2, 1, &[], DepCause::Cycle)]);
    assert_eq!(edges_of(&sim, 2), []);
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(edges_of(&sim, 4), [(3, Until::Done)]);
}

#[test]
fn a_task_that_is_a_duplicate_of_the_row_that_waits_for_it_releases_the_row() {
    let mut sim = one_waits();

    let decisions = hold_duplicate(&mut sim, 1, 2);

    assert_eq!(on_edges(decisions), [moved(2, 1, &[], DepCause::Cycle)]);
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// T-2 runs while its edge is not met, as one that `unstick` started does. It
/// can return to the queue, so its edge still counts in the search.
#[test]
fn a_cycle_through_a_running_row_is_found() {
    let mut sim = one_waits();
    sim.start_task(3);
    put(&mut sim, 2, TaskState::Running);
    sim.input(waiting_for(4, &[2]));
    sim.input(row_with(5, vec![Edge::done(TaskId(3))]));
    put(&mut sim, 1, finished_by(5));
    put(&mut sim, 2, TaskState::QUEUED);
    assert_eq!(edges_of(&sim, 2), [(5, Until::Done)]);
    put(&mut sim, 2, TaskState::Running);

    let decisions = hold_duplicate(&mut sim, 3, 4);

    assert_eq!(on_edges(decisions)[0], moved(5, 3, &[], DepCause::Cycle));
}

#[test]
fn a_move_to_a_task_with_an_edge_leaves_one_edge_and_done_wins() {
    let cases = [
        (Edge::done(TaskId(1)), ended(3), Until::Done),
        (ended(1), Edge::done(TaskId(3)), Until::Done),
        (ended(1), ended(3), Until::Ended),
    ];
    for (to_the_duplicate, to_the_original, left) in cases {
        let (mut sim, _) = Sim::running();
        sim.input(EventBody::TaskCreated(without_area(2)));
        sim.start_task(3);
        sim.input(row_with(4, vec![to_the_duplicate, to_the_original]));

        hold_duplicate(&mut sim, 1, 3);

        assert_eq!(edges_of(&sim, 4), [(3, left)]);
    }
}

#[test]
fn two_edges_to_one_task_are_one_where_done_wins() {
    let (mut sim, _) = Sim::running();

    sim.input(row_with(2, vec![Edge::done(TaskId(1)), ended(1)]));
    sim.input(row_with(3, vec![ended(1), Edge::done(TaskId(1))]));

    assert_eq!(edges_of(&sim, 2), [(1, Until::Done)]);
    assert_eq!(edges_of(&sim, 3), [(1, Until::Done)]);
}

#[test]
fn an_ended_edge_that_moves_stays_an_ended_edge() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    sim.input(row_with(3, vec![ended(1)]));

    hold_duplicate(&mut sim, 1, 2);

    assert_eq!(edges_of(&sim, 3), [(2, Until::Ended)]);
    put(&mut sim, 2, BY_USER);
    assert_eq!(sim.task_state(3), TaskState::Running);
}

#[test]
fn a_task_dropped_for_another_reason_holds_the_row_with_an_alert() {
    let mut sim = one_waits();

    let on_drop = put(&mut sim, 1, BY_USER);
    let later = sim.tick();
    let on_the_end_of_the_row = put(&mut sim, 2, BY_USER);

    assert_eq!(on_edges(on_drop.clone()), []);
    assert!(on_drop.contains(&EventBody::AlertRaised(lost(2, 1))));
    assert_eq!(later, []);
    assert!(on_the_end_of_the_row.contains(&EventBody::AlertCleared(lost(2, 1))));
    assert_eq!(edges_of(&sim, 2), [(1, Until::Done)]);
}

/// Each is a duplicate of the other, so nobody does the work. A log from before
/// F4-J70 can hold that. The edge does not move round, and the pass settles.
#[test]
fn an_edge_into_a_circle_of_duplicates_is_lost() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    hold_duplicate(&mut sim, 1, 2);
    sim.input(waiting_for(3, &[1]));
    assert_eq!(edges_of(&sim, 3), [(2, Until::Done)]);

    let decisions = put(&mut sim, 2, duplicate_of(1));

    assert_eq!(on_edges(decisions), []);
    assert_eq!(sim.task_state(3), queued(None));
    assert_eq!(sim.state.alerts, [lost(3, 2)]);
}

/// T-1 ended because T-2 does its work. Dropped as a duplicate of T-1, nobody
/// would do it. The run gets the refusal and starts again.
#[test]
fn a_duplicate_that_leads_back_to_the_row_is_refused() {
    for through_a_third in [false, true] {
        let (mut sim, _) = Sim::running();
        sim.start_task(2);
        if through_a_third {
            sim.input(waiting_for(3, &[]));
            put(&mut sim, 3, duplicate_of(2));
            put(&mut sim, 1, duplicate_of(3));
        } else {
            put(&mut sim, 1, finished_by(2));
        }

        let decisions = hold_duplicate(&mut sim, 2, 1);

        let refusal = decisions.iter().find_map(|body| {
            let EventBody::ResultRefused(refused) = body else {
                return None;
            };
            Some((refused.refusal, refused.reason.clone()))
        });
        assert_eq!(
            refusal,
            Some((
                ResultRefusal::UnknownTask,
                "duplicate of T-1, which ended because T-2 does its work".to_owned()
            ))
        );
        assert_eq!(sim.task_state(2), TaskState::Running);
    }
}

/// The task has ended, and that is all that an `ended` edge waits for.
#[test]
fn an_ended_edge_into_a_circle_of_duplicates_is_met() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    hold_duplicate(&mut sim, 1, 2);
    sim.input(row_with(3, vec![ended(1)]));

    put(&mut sim, 2, duplicate_of(1));

    assert_eq!(sim.task_state(3), TaskState::Running);
    assert_eq!(sim.state.alerts, []);
}

/// `done` alone does not meet the edge: the follow-up that should finish the
/// work was dropped as a duplicate of the task itself.
#[test]
fn a_done_task_whose_follow_up_is_a_duplicate_of_it_is_lost_and_no_fault_of_the_core() {
    let mut sim = one_waits();
    sim.start_task(3);
    put(&mut sim, 3, duplicate_of(1));

    put(&mut sim, 1, finished_by(3));

    assert_eq!(edges_of(&sim, 2), [(1, Until::Done)]);
    assert_eq!(sim.task_state(2), queued(None));
    assert_eq!(sim.state.alerts, [lost(2, 1)]);
}

#[test]
fn an_edge_to_a_task_that_does_not_exist_is_lost() {
    let mut sim = Sim::ready();

    sim.input(waiting_for(1, &[9]));

    assert_eq!(sim.task_state(1), queued(None));
    assert_eq!(sim.state.alerts, [lost(1, 9)]);
}

#[test]
fn an_ended_edge_waits_until_the_pr_of_the_dropped_task_closes() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(row_with(2, vec![ended(1)]));

    put(&mut sim, 1, BY_USER);
    let while_open = sim.task_state(2);
    let mut closed = observation(HEAD, None);
    closed.state = PrState::Closed;
    sim.input(observed(closed));

    assert_eq!(while_open, queued(None));
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(sim.state.alerts, []);
}

/// The core owes a row that ended no pull request (F6-J140). One that a call
/// under way still makes is closed.
#[test]
fn an_ended_edge_does_not_wait_for_a_pr_that_the_core_will_not_open() {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    sim.input(row_with(2, vec![ended(1)]));

    let while_opening = sim.task_state(2);

    put(&mut sim, 1, BY_USER);

    assert_eq!(while_opening, queued(None));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

#[test]
fn an_ended_edge_is_met_by_a_task_that_is_done() {
    let (mut sim, _) = Sim::running();
    sim.input(row_with(2, vec![ended(1)]));
    let while_running = sim.task_state(2);

    finish(&mut sim, 1);

    assert_eq!(while_running, queued(None));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

#[test]
fn the_edges_of_every_row_that_has_not_started_move() {
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };
    for state in [paused, blocked] {
        let mut sim = one_waits();
        sim.start_task(3);
        put(&mut sim, 2, state);

        hold_duplicate(&mut sim, 1, 3);

        assert_eq!(edges_of(&sim, 2), [(3, Until::Done)]);
    }
}

#[test]
fn the_edges_of_a_running_row_move_only_once_it_waits_again() {
    let mut sim = one_waits();
    sim.start_task(3);
    put(&mut sim, 2, TaskState::Running);

    let while_running = hold_duplicate(&mut sim, 1, 3);
    let on_return = put(&mut sim, 2, TaskState::QUEUED);

    assert_eq!(on_edges(while_running), []);
    assert_eq!(
        on_edges(on_return),
        [
            moved(2, 1, &[3], DepCause::Duplicate),
            row_held(2, deps(&[3])),
        ]
    );
}

#[test]
fn all_rows_behind_one_task_move_before_anything_launches() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    for n in 3..6 {
        sim.input(waiting_for(n, &[1]));
    }

    let decisions = hold_duplicate(&mut sim, 1, 2);

    assert_eq!(
        on_edges(decisions),
        [
            moved(3, 1, &[2], DepCause::Duplicate),
            moved(4, 1, &[2], DepCause::Duplicate),
            moved(5, 1, &[2], DepCause::Duplicate),
            row_held(3, deps(&[2])),
            row_held(4, deps(&[2])),
            row_held(5, deps(&[2])),
        ]
    );
}

#[test]
fn a_changed_edge_is_stored_as_flow_4_names_it() {
    let json = |body: EventBody| serde_json::to_value(body).unwrap();

    assert_eq!(
        json(moved(2, 1, &[3], DepCause::FinishedBy)),
        json!({
            "type": "task.dep_changed",
            "version": 1,
            "payload": {"task_id": "T-2", "dep": "T-1", "to": ["T-3"], "cause": "finished-by"}
        })
    );
    let causes = [
        DepCause::Duplicate,
        DepCause::RulingReplaced,
        DepCause::Cycle,
    ];
    let causes = causes.map(|cause| json(moved(2, 1, &[], cause))["payload"]["cause"].clone());
    assert_eq!(causes, ["duplicate", "ruling-replaced", "cycle"]);
    assert_eq!(
        moved(2, 1, &[], DepCause::Cycle).kind(),
        Kind::Decision,
        "only the core moves an edge"
    );
}

// ---------- many small graphs against a model ----------

type Edges = BTreeMap<(u64, u64), Until>;

/// The edge table of flow 4 §2, as slow and plain as it can be: one edge at a
/// time, and a cycle is what is left once no row without an edge is.
#[derive(Default)]
struct Model {
    rows: BTreeMap<u64, TaskState>,
    edges: Edges,
}

impl Model {
    fn successor(&self, n: u64) -> Option<u64> {
        match self.rows[&n] {
            TaskState::Done {
                finished_by: Some(to),
            }
            | TaskState::Dropped {
                reason: DropReason::DuplicateOf { task_id: to },
            } => Some(to.0),
            TaskState::Done { finished_by: None }
            | TaskState::Dropped {
                reason:
                    DropReason::User
                    | DropReason::PrClosed
                    | DropReason::Redesign
                    | DropReason::RulingReplaced { .. }
                    | DropReason::GoalWithdrawn { .. },
            }
            | TaskState::Queued { .. }
            | TaskState::Running
            | TaskState::Paused { .. }
            | TaskState::Blocked { .. } => None,
        }
    }

    fn goes_round(&self, n: u64) -> bool {
        let mut at = Some(n);
        for _ in 0..=self.rows.len() {
            at = at.and_then(|n| self.successor(n));
        }
        at.is_some()
    }

    fn has_cycle(&self, edges: &Edges) -> bool {
        let live = |n: &u64| !self.rows[n].is_terminal();
        let mut left: BTreeSet<u64> = self.rows.keys().copied().filter(live).collect();
        loop {
            let waits = |n: &u64| {
                edges
                    .keys()
                    .any(|(row, dep)| row == n && left.contains(dep))
            };
            let next: BTreeSet<u64> = left.iter().copied().filter(waits).collect();
            if next.len() == left.len() {
                return !left.is_empty();
            }
            left = next;
        }
    }

    fn unstarted(&self, n: u64) -> bool {
        !self.rows[&n].is_terminal() && self.rows[&n] != TaskState::Running
    }

    fn settle(&mut self) {
        while let Some((row, dep, to)) = self.edges.keys().find_map(|(row, dep)| {
            let to = self.successor(*dep)?;
            (self.unstarted(*row) && !self.goes_round(*dep)).then_some((*row, *dep, to))
        }) {
            let until = self.edges.remove(&(row, dep)).unwrap();
            let mut with = self.edges.clone();
            let known = with.get(&(row, to)).copied();
            with.insert((row, to), known.map_or(until, |known| known.max(until)));
            if !self.has_cycle(&with) {
                self.edges = with;
            }
        }
    }

    fn is_met(&self, dep: u64, until: Until) -> bool {
        self.rows[&dep] == DONE || until == Until::Ended && self.rows[&dep].is_terminal()
    }

    fn lost(&self) -> BTreeSet<Alert> {
        self.edges
            .iter()
            .filter(|((row, dep), until)| {
                self.unstarted(*row) && self.rows[dep].is_terminal() && !self.is_met(*dep, **until)
            })
            .map(|((row, dep), _)| lost(*row, *dep))
            .collect()
    }

    fn unmet(&self, n: u64) -> Vec<u64> {
        self.edges
            .iter()
            .filter(|((row, dep), until)| *row == n && !self.is_met(*dep, **until))
            .map(|((_, dep), _)| *dep)
            .collect()
    }
}

/// A graph without a host, so that nothing launches by itself.
struct Walk {
    dice: Dice,
    state: State,
    model: Model,
}

impl Walk {
    fn new(seed: u64) -> Self {
        Self {
            dice: Dice(seed),
            state: State::default(),
            model: Model::default(),
        }
    }

    fn any_row(&mut self) -> u64 {
        1 + self.dice.below(self.model.rows.len() as u64)
    }

    /// A new row, or an existing one in another state.
    fn next(&mut self) -> EventBody {
        let count = self.model.rows.len() as u64;
        if count < 3 || (count < 9 && self.dice.below(3) == 0) {
            let edges: Vec<Edge> = (0..self.dice.below(3).min(count))
                .map(|_| Edge {
                    task_id: TaskId(self.any_row()),
                    until: [Until::Done, Until::Ended][usize::from(self.dice.below(4) == 0)],
                })
                .collect();
            for edge in &edges {
                let until = self.model.edges.entry((count + 1, edge.task_id.0));
                let until = until.or_insert(edge.until);
                *until = edge.until.max(*until);
            }
            self.model.rows.insert(count + 1, TaskState::QUEUED);
            return row_with(count + 1, edges);
        }
        let n = self.any_row();
        let from = self.model.rows[&n].clone();
        let other = self.any_row();
        let to = match self.dice.below(8) {
            _ if from.is_terminal() => from.clone(),
            0..=2 if other != n => duplicate_of(other),
            3 if other != n => finished_by(other),
            4 => DONE,
            5 => BY_USER,
            6 => TaskState::Running,
            _ => TaskState::QUEUED,
        };
        self.model.rows.insert(n, to.clone());
        changed(n, from, to, TransitionCause::Hold)
    }

    fn edges(&self) -> Edges {
        let of = |row: &state::Task| {
            let n = row.task_id.0;
            let edges = row.deps.iter();
            let edges = edges.map(move |(dep, until)| ((n, dep.0), *until));
            edges.collect::<Vec<_>>()
        };
        self.state.tasks.values().flat_map(of).collect()
    }
}

#[test]
fn every_edge_of_a_random_graph_ends_where_the_model_puts_it() {
    let mut causes = BTreeSet::new();
    let mut alerts = 0;
    for seed in 0..300 {
        let mut walk = Walk::new(seed);
        for turn in 0..30 {
            let body = walk.next();
            let decisions = step(&mut walk.state, &body).unwrap();
            walk.model.settle();

            let at = format!("seed {seed}, turn {turn}, after {body:?}");
            let edges = walk.edges();
            assert_eq!(edges, walk.model.edges, "{at}");
            assert!(!walk.model.has_cycle(&edges), "{at}");
            assert_eq!(decide(&walk.state), Ok(vec![]), "{at}");
            // No tier has a runtime here, so each row also has an alert for that.
            let raised = walk.state.alerts.iter();
            let raised = raised.filter(|alert| alert.kind != AlertKind::Unfittable);
            let raised: BTreeSet<Alert> = raised.cloned().collect();
            assert_eq!(raised, walk.model.lost(), "{at}");
            for row in walk.state.tasks.values() {
                if row.state == TaskState::QUEUED {
                    let held = row.held.as_ref().map(|hold| hold.binding.clone());
                    let unmet = walk.model.unmet(row.task_id.0);
                    let expected = if unmet.is_empty() {
                        Binding::Runtime {
                            runtime: None,
                            tags: ["linux".to_owned()].into(),
                        }
                    } else {
                        deps(&unmet)
                    };
                    assert_eq!(held, Some(expected), "{at}");
                }
            }
            alerts += raised.len();
            causes.extend(decisions.iter().filter_map(|body| {
                let EventBody::TaskDepChanged(change) = body else {
                    return None;
                };
                Some(format!("{:?}", change.cause))
            }));
        }
    }
    // The walks reach every line of the table.
    assert_eq!(
        causes,
        ["Cycle", "Duplicate", "FinishedBy"]
            .map(String::from)
            .into()
    );
    assert!(alerts > 0);
}

/// Several tasks end before one pass, as in the log of older rules. Which of
/// the edges of a cycle goes then depends on the order, but none is left.
#[test]
fn edges_that_move_to_several_tasks_in_one_pass_close_no_cycle() {
    for seed in 0..300 {
        let mut walk = Walk::new(seed);
        for turn in 0..10 {
            for _ in 0..3 {
                let event = Event {
                    seq: walk.state.last_seq + 1,
                    recorded_at: T0,
                    actor: Actor::Core,
                    idem_key: None,
                    body: walk.next(),
                };
                walk.state.apply(&event);
            }
            let clock = tick(walk.state.tick_no + 1, T0, TickTrigger::Periodic);
            step(&mut walk.state, &clock).unwrap();

            let at = format!("seed {seed}, turn {turn}");
            walk.model.edges = walk.edges();
            assert!(!walk.model.has_cycle(&walk.model.edges), "{at}");
            walk.model.settle();
            assert_eq!(walk.edges(), walk.model.edges, "{at}: an edge did not move");
        }
    }
}
