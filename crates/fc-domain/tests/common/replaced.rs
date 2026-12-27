//! An option that replaces a default (flow 2 §7). No command and no default can do that yet, so
//! these helpers give the raw answer.
#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use super::decisions::*;
use super::*;
use fc_domain::decision::*;
use fc_domain::state::{Refused, Task};

pub const DONE: TaskState = TaskState::Done { finished_by: None };

pub fn replaced(id: &str) -> TaskState {
    TaskState::Dropped {
        reason: DropReason::RulingReplaced {
            decision_id: id.into(),
        },
    }
}

pub fn ruling_ref(id: &str, ruling_no: u32) -> RulingRef {
    RulingRef {
        decision_id: id.into(),
        ruling_no,
    }
}

pub fn from_nobody(id: &str) -> EventBody {
    EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        raised_by: None,
        ..question(id)
    })
}

/// `id` is about no task. Its default is option A of the rows `a`, which `plan` undoes, and
/// option B has the rows `b`.
pub fn default_a(sim: &mut Sim, id: &str, a: &[Value], plan: &Value, b: &[Value]) {
    sim.input(from_nobody(id));
    let options = [option_with_rows("A", a), option_with_rows("B", b)];
    let pass = sim.input(with_undo_plan(drafted(id, 1, &options), plan));
    if !names(&pass).contains(&"decision.defaulted") {
        sim.input(defaulted(id, 1, "A"));
    }
    let decision = &sim.state.decisions[&id.into()];
    assert_eq!(decision.state, DecisionState::Defaulted);
}

/// D-1 has the default A of these rows, which are T-1 and up. Its undo is one task.
pub fn with_default(a: &[Value], b: &[Value]) -> Sim {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", a, &json!({}), b);
    sim
}

/// T-1 needs D-1 and runs with its default A, which has no rows.
pub fn t1_runs_with_a(row: TaskCreated, b: &[Value]) -> Sim {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), b);
    sim.input(EventBody::TaskCreated(row));
    sim.start(sim.current(1));
    sim
}

pub fn ready_for_research() -> Sim {
    let mut config = config_with_complex(None);
    let complex = config.tiers[&Tier::Complex].clone();
    config.tiers.insert(Tier::Frontier, complex);
    Sim::ready_with(config)
}

pub fn answer_b(sim: &mut Sim, id: &str) -> Vec<EventBody> {
    sim.input(answered(id, 1, "B", Person::User))
}

/// Draft `draft_no` leads D-1 to another default. The state is that of a default which a
/// person steered: no command does that to a default yet, and the gate does not follow
/// such a draft.
pub fn next_default(
    sim: &mut Sim,
    draft_no: u32,
    option_id: &str,
    rows: &[Value],
) -> Vec<EventBody> {
    let decision = sim.state.decisions.get_mut(&"D-1".into()).unwrap();
    decision.state = DecisionState::Open;
    decision.drafts_ordered = draft_no;
    let options = [option_with_rows(option_id, rows), option("Z", "easy")];
    sim.input(drafted("D-1", draft_no, &options));
    sim.input(defaulted("D-1", draft_no, option_id))
}

pub fn row(key: &str) -> Value {
    entry_row(key, &[])
}

pub fn needing(n: u64, needs: &[&str]) -> TaskCreated {
    TaskCreated {
        needs: needs.iter().map(|need| (*need).into()).collect(),
        ..without_area(n)
    }
}

pub fn add(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row))
}

pub fn done(n: u64) -> Edge {
    Edge::done(TaskId(n))
}

pub fn ended(n: u64) -> Edge {
    Edge {
        task_id: TaskId(n),
        until: Until::Ended,
    }
}

pub fn task_of(sim: &Sim, n: u64) -> &Task {
    &sim.state.tasks[&TaskId(n)]
}

pub fn edges_of(sim: &Sim, n: u64) -> Vec<Edge> {
    let deps = task_of(sim, n).deps.iter();
    let edges = deps.map(|(dep, until)| Edge {
        task_id: *dep,
        until: *until,
    });
    edges.collect()
}

pub fn created(decisions: &[EventBody]) -> Vec<TaskCreated> {
    let rows = decisions.iter().filter_map(|event| {
        let EventBody::TaskCreated(row) = event else {
            return None;
        };
        Some(row.clone())
    });
    rows.collect()
}

pub fn carried_out(decisions: &[EventBody]) -> DecisionCarried {
    let mut carried = decisions.iter().filter_map(|event| {
        let EventBody::DecisionCarried(carried) = event else {
            return None;
        };
        Some(carried.clone())
    });
    let one = carried.next().unwrap();
    assert_eq!(carried.next(), None);
    one
}

/// The copies of a pass, as the copy and its original.
pub fn copies(decisions: &[EventBody]) -> Vec<(u64, u64)> {
    let copies = carried_out(decisions).copies.into_iter();
    copies
        .map(|copy| (copy.task_id.0, copy.copy_of.0))
        .collect()
}

pub fn finish(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    finish_with(sim, n, &json!({"outcome": "finish"}))
}

/// The run of T-`n` starts, and ends with this result.
pub fn finish_with(sim: &mut Sim, n: u64, payload: &Value) -> Vec<EventBody> {
    let at = sim.current(n);
    sim.start(at);
    sim.input(result(at, worker_payload(payload), None))
}

pub fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "not needed".into(),
    })
}

pub fn remove_dep(n: u64, dep: u64) -> EventBody {
    EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(n),
        dep: TaskId(dep),
        to: vec![],
        cause: DepCause::Removed,
    })
}

pub fn waits_for(n: u64, tasks: &[u64]) -> EventBody {
    let tasks = tasks.iter().map(|n| TaskId(*n)).collect();
    row_held(n, Binding::Deps { tasks })
}

pub fn why_not(sim: &Sim, command: &EventBody) -> String {
    let Err(Refused(why)) = sim.state.admit(command) else {
        panic!("{command:?} is taken");
    };
    why
}

/// The run of T-`n` finds that T-`of` does the same work, and T-`n` ends.
pub fn ends_as_a_duplicate(sim: &mut Sim, n: u64, of: u64) {
    let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
    finish_with(sim, n, &json!({"outcome": "hold", "hold": hold}));
    let reason = DropReason::DuplicateOf {
        task_id: TaskId(of),
    };
    assert_eq!(sim.task_state(n), TaskState::Dropped { reason });
}

pub fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

/// The run of T-`n` asks what `id` answers. Gives the task that goes on after it.
pub fn goes_on_with(sim: &mut Sim, n: u64, id: &str) -> u64 {
    let next = sim.state.next_task_id().0;
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": id});
    finish_with(sim, n, &asks);
    assert_eq!(sim.task_state(n), finished_by(next));
    assert!(task_of(sim, next).needs.contains(&id.into()));
    next
}

/// T-`n` is blocked with its open pull request `number`, and `id` asks how its work goes on.
pub fn asks_for_a_redesign(sim: &mut Sim, id: &str, n: u64, number: u64) {
    open_pr(sim, n, number, HEAD);
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        subject: Some(DecisionSubject::Task { task_id: TaskId(n) }),
        raised_by: None,
        ..question(id)
    }));
    let reason = BlockedReason::Redesign;
    let blocked = TaskState::Blocked { reason };
    let from = TaskState::Running;
    sim.input(changed(n, from, blocked.clone(), TransitionCause::Redesign));
    assert_eq!(sim.task_state(n), blocked);
}

/// The default of `id` is option A of the rows `a`, and T-`n` ends with the first of them.
/// Option B has the rows `b`. GitHub shows that pull request `number` of T-`n` is closed.
pub fn redesigned(sim: &mut Sim, id: &str, (n, number): (u64, u64), a: &[Value], b: &[Value]) {
    let first = sim.state.next_task_id();
    let options = [option_with_rows("A", a), option_with_rows("B", b)];
    sim.input(drafted(id, 1, &options));
    let finished_by = Some(first);
    assert_eq!(sim.task_state(n), TaskState::Done { finished_by });
    show_closed(sim, number);
}

pub fn show_closed(sim: &mut Sim, number: u64) -> Vec<EventBody> {
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..seen(number, HEAD)
    }))
}

pub fn show_merged(sim: &mut Sim, number: u64) -> Vec<EventBody> {
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        merge_commit_sha: Some("c".repeat(40)),
        ..seen(number, HEAD)
    }))
}

pub fn show_open(sim: &mut Sim, number: u64) -> Vec<EventBody> {
    sim.input(observed(seen(number, HEAD)))
}

/// Pull request `number` was deleted on GitHub, so no poll reads it any more.
pub fn show_deleted(sim: &mut Sim, number: u64) -> Vec<EventBody> {
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: number,
        reason: DELETED.into(),
    }))
}

pub const DELETED: &str = "Could not resolve to a PullRequest";

/// What the one alert of this kind says.
pub fn told(sim: &Sim, kind: AlertKind) -> &str {
    let mut alerts = sim.state.alerts.iter().filter(|alert| alert.kind == kind);
    let one = alerts.next().unwrap();
    assert_eq!(alerts.next(), None);
    &one.detail
}
