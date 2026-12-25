//! Flow 2 §6: a ruling and what carries it out are one pass, and a launch
//! records the rulings that it follows.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn needing(n: u64, priority: Priority, needs: &[&str]) -> TaskCreated {
    TaskCreated {
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        priority,
        ..without_area(n)
    }
}

fn add(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row))
}

fn ruling(id: &str, ruling_no: u32) -> RulingRef {
    RulingRef {
        decision_id: id.into(),
        ruling_no,
    }
}

fn tasks(ids: &[u64]) -> CarriedBy {
    CarriedBy::Tasks {
        tasks: ids.iter().copied().map(TaskId).collect(),
    }
}

fn row(sim: &Sim, n: u64) -> &state::Task {
    &sim.state.tasks[&TaskId(n)]
}

fn decision<'s>(sim: &'s Sim, id: &str) -> &'s Decision {
    &sim.state.decisions[&DecisionId::from(id)]
}

fn deps(sim: &Sim, n: u64) -> Vec<u64> {
    row(sim, n).deps.keys().map(|dep| dep.0).collect()
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "it sets the store", Person::Driver))
}

/// Raises `asked`, and posts a draft with an `easy` option A of `rows` and an
/// option B with one row. Returns what the pass decides once A is the default.
fn default_of(sim: &mut Sim, asked: DecisionRaised, rows: &[Value]) -> Vec<EventBody> {
    let id = asked.decision_id.0.clone();
    sim.input(EventBody::DecisionRaised(asked));
    let b = option_with_rows("B", &[entry_row("b1", &[])]);
    let pass = sim.input(drafted(&id, 1, &[option_with_rows("A", rows), b]));
    after_the_default(pass, &id)
}

/// The decisions of `pass` after the default A of draft 1.
fn after_the_default(mut pass: Vec<EventBody>, id: &str) -> Vec<EventBody> {
    let default = defaulted(id, 1, "A");
    let at = pass.iter().position(|decision| *decision == default);
    pass.split_off(at.unwrap() + 1)
}

/// A question about no task, which no job of the state raised.
fn from_nobody(id: &str) -> DecisionRaised {
    DecisionRaised {
        subject: None,
        ..question(id)
    }
}

fn redesign(id: &str, of: u64) -> DecisionRaised {
    DecisionRaised {
        source: DecisionSource::Redesign,
        subject: Some(DecisionSubject::Task {
            task_id: TaskId(of),
        }),
        ..question(id)
    }
}

/// T-1 raised D-1, and T-2 and T-3 wait for it.
#[test]
fn a_default_makes_the_rows_of_its_option_in_the_pass_of_the_ruling() {
    let mut sim = Sim::ready();
    sim.start_row(without_area(1));
    sim.input(raised("D-1"));
    add(&mut sim, needing(2, Priority::P1, &["D-1"]));
    add(&mut sim, needing(3, Priority::P3, &["D-1"]));
    let mut second = entry_row("r2", &["r1", "T-1"]);
    second["footprint"] = json!({"files": ["./src//b.rs", "../c.rs"], "area": " ui "});
    second["required_tags"] = json!(["linux"]);
    let options = [
        option_with_rows("A", &[entry_row("r1", &[]), second]),
        option("B", "easy"),
    ];

    let pass = sim.input(drafted("D-1", 1, &options));

    let pass = after_the_default(pass, "D-1");
    let first = TaskCreated {
        task_id: TaskId(4),
        repo: REPO.into(),
        title: "build r1".into(),
        text: "Build r1.".into(),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P1,
        footprint: Footprint {
            files: vec!["src/r1.rs".into()],
            area: String::new(),
        },
        required_tags: Tags::default(),
        deps: vec![],
        needs: vec!["D-1".into()],
        source: TaskSource::Decision {
            decision_id: "D-1".into(),
            option_id: "A".into(),
        },
        fix_of: None,
        rulings: vec![ruling("D-1", 1)],
    };
    let second = TaskCreated {
        task_id: TaskId(5),
        title: "build r2".into(),
        text: "Build r2.".into(),
        footprint: Footprint {
            files: vec!["src/b.rs".into()],
            area: "ui".into(),
        },
        required_tags: ["linux".to_owned()].into(),
        deps: vec![Edge::done(TaskId(1)), Edge::done(TaskId(4))],
        ..first.clone()
    };
    let expected = [
        EventBody::TaskCreated(first),
        EventBody::TaskCreated(second),
        carried("D-1", 1, "A", tasks(&[4, 5])),
    ];
    assert_eq!(pass[..3], expected);
    assert_eq!(expected[0].kind(), Kind::Decision);
    // The rows of the option and those that waited launch in that pass too.
    let launched = [2, 3, 4, 5].map(|n| !row(&sim, n).jobs.is_empty());
    assert_eq!(launched, [true, true, true, false]);
}

#[test]
fn an_option_without_rows_is_carried_by_the_work_that_needs_it() {
    let mut sim = Sim::ready();
    add(&mut sim, needing(1, Priority::P2, &["D-1"]));

    let pass = default_of(&mut sim, from_nobody("D-1"), &[]);

    assert_eq!(pass[0], carried("D-1", 1, "A", CarriedBy::WorkOnly));
    assert_eq!(sim.state.tasks.len(), 1);
    assert_eq!(row(&sim, 1).ran_with, [ruling("D-1", 1)]);
}

/// One free slot. T-2 waits behind T-1 with P1, so the new row is P1 and goes
/// before T-3, which could start in the same pass.
#[test]
fn the_rows_of_an_option_compete_for_the_free_slot_in_the_pass_that_makes_them() {
    let mut sim = Sim::ready();
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, 2)];
    sim.input(EventBody::HostRegistered(host));
    sim.start_row(without_area(1));
    let mut behind = needing(2, Priority::P1, &["D-1"]);
    behind.deps = vec![Edge::done(TaskId(1))];
    add(&mut sim, behind);
    add(&mut sim, needing(3, Priority::P3, &["D-1"]));

    default_of(&mut sim, question("D-1"), &[entry_row("r1", &[])]);

    let launched = [2, 3, 4].map(|n| !row(&sim, n).jobs.is_empty());
    assert_eq!(launched, [false, false, true]);
}

/// The highest priority among the rows that wait, else that of the task that
/// raised the question, else P2.
#[test]
fn a_carried_row_has_the_priority_of_what_it_unblocks() {
    let block = |sim: &mut Sim, n| {
        let reason = BlockedReason::RelaunchCap;
        sim.state.tasks.get_mut(&TaskId(n)).unwrap().state = TaskState::Blocked { reason };
    };
    let carried_by = |sim: &mut Sim, asked| {
        let next = sim.state.next_task_id().0;
        default_of(sim, asked, &[entry_row("r1", &[])]);
        row(sim, next).priority
    };
    let start = || {
        let mut sim = Sim::ready();
        let mut raiser = without_area(1);
        raiser.priority = Priority::P3;
        let at = sim.start_row(raiser);
        (sim, at)
    };

    let (mut sim, _) = start();
    add(&mut sim, needing(2, Priority::P2, &["D-1"]));
    add(&mut sim, needing(3, Priority::P1, &["D-1"]));
    add(&mut sim, needing(4, Priority::P0, &["D-9"]));
    assert_eq!(
        carried_by(&mut sim, question("D-1")),
        Priority::P1,
        "waiting"
    );

    let (mut sim, _) = start();
    add(&mut sim, needing(2, Priority::P1, &["D-1"]));
    block(&mut sim, 2);
    assert_eq!(
        carried_by(&mut sim, question("D-1")),
        Priority::P1,
        "blocked"
    );

    let (mut sim, _) = start();
    sim.start_row(needing(2, Priority::P1, &[]));
    let running = sim.state.tasks.get_mut(&TaskId(2)).unwrap();
    running.needs = vec!["D-1".into()];
    assert_eq!(
        carried_by(&mut sim, question("D-1")),
        Priority::P3,
        "running"
    );

    let (mut sim, _) = start();
    sim.input(raised("D-7"));
    sim.input(EventBody::DecisionRaised(from_nobody("D-1")));
    sim.input(superseded("D-7", "D-1"));
    add(&mut sim, needing(2, Priority::P1, &["D-7"]));
    assert_eq!(
        carried_by(&mut sim, from_nobody("D-1")),
        Priority::P1,
        "a duplicate"
    );

    let (mut sim, _) = start();
    assert_eq!(
        carried_by(&mut sim, question("D-1")),
        Priority::P3,
        "the subject"
    );

    let (mut sim, at) = start();
    let by_job = DecisionRaised {
        raised_by: Some(at),
        ..from_nobody("D-1")
    };
    assert_eq!(carried_by(&mut sim, by_job), Priority::P3, "the job");

    let (mut sim, _) = start();
    assert_eq!(
        carried_by(&mut sim, from_nobody("D-1")),
        Priority::P2,
        "nobody"
    );
}

/// J10 and J32. No goal is open while the core has none.
#[test]
fn a_carried_row_is_in_the_maintenance_lane_unless_it_goes_on_with_a_redesigned_row() {
    let rows = || {
        let mut row = entry_row("r1", &[]);
        row["goal"] = json!("GL-3");
        [row]
    };
    let start = || {
        let mut sim = Sim::ready();
        let original = TaskCreated {
            goal: Some("GL-3".into()),
            priority: Priority::P3,
            ..without_area(1)
        };
        sim.start_row(original);
        add(&mut sim, needing(2, Priority::P1, &["D-1"]));
        sim
    };
    let mut asked = start();
    let mut redesigned = start();

    default_of(&mut asked, question("D-1"), &rows());
    default_of(&mut redesigned, redesign("D-1", 1), &rows());

    let got = |sim: &Sim| (row(sim, 3).goal.clone(), row(sim, 3).priority);
    assert_eq!(got(&asked), (None, Priority::P1));
    assert_eq!(got(&redesigned), (Some("GL-3".into()), Priority::P3));
}

/// F2-J20: the work goes on from T-1, so it waits for what T-1 waited for. Of
/// the rulings of T-1, D-3 has another one by now.
#[test]
fn a_carried_row_takes_the_needs_and_the_current_rulings_of_the_task_it_is_about() {
    let mut sim = Sim::ready();
    for id in ["D-2", "D-3"] {
        sim.input(EventBody::DecisionRaised(from_nobody(id)));
        sim.input(drafted(id, 1, &[option("A", "easy"), option("B", "easy")]));
    }
    sim.input(answered("D-3", 1, "B", Person::User));
    let about = TaskCreated {
        rulings: vec![ruling("D-2", 1), ruling("D-3", 1)],
        ..needing(1, Priority::P2, &["D-2", "D-1"])
    };
    add(&mut sim, about);

    default_of(&mut sim, question("D-1"), &[entry_row("r1", &[])]);

    let made = row(&sim, 2);
    assert_eq!(made.needs, ["D-1".into(), "D-2".into()]);
    assert_eq!(made.rulings, [ruling("D-1", 1), ruling("D-2", 1)]);
}

/// T-1 ended, so nothing waits for D-2 until the row of D-1 does. The drafter of
/// D-2 starts in that same pass, and is as urgent as that row makes it.
#[test]
fn a_drafter_that_starts_in_the_pass_of_a_ruling_counts_the_new_rows() {
    let mut sim = Sim::ready();
    add(&mut sim, needing(1, Priority::P2, &["D-1", "D-2"]));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    }));
    sim.input(raised("D-1"));
    let rows = [entry_row("r1", &[])];
    let options = [option_with_rows("A", &rows), option("B", "easy")];
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: sim.clock,
        actor: Actor::Core,
        idem_key: None,
        body: EventBody::DecisionRaised(from_nobody("D-2")),
    });

    let pass = step_with_defaults(&mut sim.state, &drafted("D-1", 1, &options)).unwrap();

    let drafters = pass.iter().filter_map(|body| {
        let EventBody::JobCreated(e) = body else {
            return None;
        };
        let Work::Taskless(job) = &e.work else {
            return None;
        };
        Some(job.priority)
    });
    assert_eq!(row(&sim, 2).needs, ["D-1".into(), "D-2".into()]);
    assert_eq!(drafters.collect::<Vec<_>>(), [Some(Priority::P1)]);
}

/// T-1 and T-2 exist, so the rows of the option are T-3 and up.
#[test]
fn a_row_waits_for_rows_of_its_option_and_for_tasks_and_a_bad_dep_is_left_out() {
    let made = |rows: &[Value]| -> Vec<Vec<u64>> {
        let mut sim = Sim::ready();
        for n in [1, 2] {
            add(&mut sim, without_area(n));
        }
        default_of(&mut sim, from_nobody("D-1"), rows);
        assert!(
            decision(&sim, "D-1")
                .ruling
                .as_ref()
                .unwrap()
                .carried_by
                .is_some()
        );
        (3..sim.state.next_task_id().0)
            .map(|n| deps(&sim, n))
            .collect()
    };
    let r = entry_row;

    let order = [r("a", &["c", "T-2"]), r("b", &["a", "a"]), r("c", &[])];
    assert_eq!(made(&order), [vec![2, 5], vec![3], vec![]]);
    let unknown = [r("a", &["T-9", "T-3", "x", "", "T-1"])];
    assert_eq!(made(&unknown), [vec![1]]);
    let itself = [r("a", &["a"]), r("b", &["a"])];
    assert_eq!(made(&itself), [vec![], vec![3]]);
    // The edge that would close the circle goes, and the others stay.
    let circle = [r("a", &["b", "T-1"]), r("b", &["c"]), r("c", &["a"])];
    assert_eq!(made(&circle), [vec![1], vec![5], vec![3]]);
    // A dep on a row in a circle is a good one, for a row outside that circle.
    let outside = [r("x", &["a"]), r("a", &["b"]), r("b", &["a"])];
    assert_eq!(made(&outside), [vec![4], vec![], vec![4]]);
    let two_circles = [
        r("a", &["b", "c"]),
        r("b", &["a"]),
        r("c", &["d"]),
        r("d", &["c"]),
    ];
    assert_eq!(made(&two_circles), [vec![5], vec![3], vec![], vec![5]]);
    let same_key = [r("a", &[]), r("a", &[]), r("b", &["a"])];
    assert_eq!(made(&same_key), [vec![], vec![], vec![3]]);
    let like_a_task = [r("T-1", &[]), r("b", &["T-1"])];
    assert_eq!(made(&like_a_task), [vec![], vec![3]]);
}

/// The tasks that `from` waits for through any number of deps.
fn behind(edges: &[(u64, u64)], from: u64) -> BTreeSet<u64> {
    let mut found = BTreeSet::new();
    let mut open = vec![from];
    while let Some(row) = open.pop() {
        let next = edges.iter().filter(|(waiter, _)| *waiter == row);
        open.extend(next.map(|(_, dep)| *dep).filter(|dep| found.insert(*dep)));
    }
    found
}

#[test]
fn on_any_list_only_deps_of_a_circle_are_left_out_and_no_circle_stays() {
    let mut dice = Dice(1);
    let mut left_out = 0;
    for _ in 0..200 {
        let size = 2 + dice.below(5);
        let pairs = (1..=size).flat_map(|row| (1..=size).map(move |dep| (row, dep)));
        let given: Vec<(u64, u64)> = pairs.filter(|_| dice.below(4) == 0).collect();
        let rows: Vec<Value> = (1..=size)
            .map(|row| {
                let deps = given.iter().filter(|(waiter, _)| *waiter == row);
                let deps: Vec<String> = deps.map(|(_, dep)| format!("k{dep}")).collect();
                let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
                entry_row(&format!("k{row}"), &deps)
            })
            .collect();
        let mut sim = Sim::ready();

        default_of(&mut sim, from_nobody("D-1"), &rows);

        let kept =
            (1..=size).flat_map(|row| deps(&sim, row).into_iter().map(move |dep| (row, dep)));
        let kept: Vec<(u64, u64)> = kept.collect();
        for row in 1..=size {
            assert!(!behind(&kept, row).contains(&row), "{given:?} {kept:?}");
        }
        for (row, dep) in given.iter().filter(|edge| !kept.contains(edge)) {
            assert!(
                behind(&given, *dep).contains(row) || row == dep,
                "{given:?} {kept:?}"
            );
            left_out += 1;
        }
    }
    assert!(left_out > 100, "{left_out}");
}

/// F2-J61. Each dep on a dropped task makes decisions of its own, so rows times
/// deps can go over the limit of a pass. So the check of a draft caps them
/// (F2-J72), and only the log can hold this one.
#[test]
fn a_list_with_too_many_deps_that_move_is_refused_whole() {
    let mut sim = Sim::ready();
    let ids: Vec<String> = (1..=100).map(|n| format!("T-{n}")).collect();
    let all: Vec<&str> = ids.iter().map(String::as_str).collect();
    for n in 1..=100 {
        add(&mut sim, without_area(n));
        let task_id = TaskId(n);
        let reason = "not needed".into();
        sim.input(EventBody::TaskDropRequested(TaskDropRequested {
            task_id,
            reason,
        }));
    }
    let rows: Vec<Value> = (0..110).map(|n| entry_row(&n.to_string(), &all)).collect();
    sim.input(EventBody::DecisionRaised(from_nobody("D-1")));
    let mut a = option_with_rows("A", &rows);
    a["reversibility"] = json!("moderate");
    sim.input(drafted("D-1", 1, &[a, option("B", "easy")]));

    let refused = step_with_defaults(
        &mut sim.state.clone(),
        &answered("D-1", 1, "A", Person::User),
    );

    assert_eq!(refused.unwrap_err().firing, "alert.raised");
}

/// A fixer without a pull request could never end well.
#[test]
fn a_row_that_calls_itself_a_fixer_is_a_worker() {
    let mut sim = Sim::ready();
    let mut fixer = entry_row("r1", &[]);
    fixer["kind"] = json!("fixer");

    default_of(&mut sim, from_nobody("D-1"), &[fixer]);

    assert_eq!(row(&sim, 1).kind, TaskKind::Worker);
}

/// An entry has room for 140 rows that all wait for each other, and for 900 of
/// the shortest rows. The pass of either is below the limit of a pass.
#[test]
fn the_longest_lists_of_rows_settle() {
    let made = |rows: &[Value]| {
        let mut sim = Sim::ready();
        default_of(&mut sim, from_nobody("D-1"), rows);
        let draft = &decision(&sim, "D-1").drafts[&1];
        let bytes = serde_json::to_string(&draft.entry).unwrap().len();
        let max = knobs::DECISION_ENTRY_MAX;
        assert!((max * 9 / 10..max).contains(&bytes), "{bytes}");
        sim
    };
    let keys: Vec<String> = (0..140).map(|n| n.to_string()).collect();
    let all: Vec<&str> = keys.iter().map(String::as_str).collect();
    let circles: Vec<Value> = all.iter().map(|key| entry_row(key, &all)).collect();
    let empty = json!({
        "key": "", "name": "", "text": "", "footprint": {"files": [], "area": ""},
        "goal": "maintenance",
    });

    let circles = made(&circles);
    let short = made(&vec![empty; 900]);

    assert_eq!(circles.state.tasks.len(), 140);
    assert_eq!(deps(&circles, 1), Vec::<u64>::new());
    assert_eq!(deps(&circles, 140), (1..140).collect::<Vec<u64>>());
    assert_eq!(short.state.tasks.len(), 900);
}

/// F2-J31.
#[test]
fn an_answer_that_keeps_a_default_makes_no_second_row() {
    let started = || {
        let mut sim = Sim::ready();
        let rows = [entry_row("r1", &[]), entry_row("r2", &["r1"])];
        default_of(&mut sim, from_nobody("D-1"), &rows);
        sim
    };
    let mut kept = started();
    let mut suspended = started();

    let keep = kept.input(answered("D-1", 1, "A", Person::Driver));
    let mark = suspended.input(fundamental("D-1"));
    let confirm = suspended.input(answered("D-1", 1, "A", Person::User));
    suspended.tick();

    assert_eq!([keep, mark, confirm], [vec![], vec![], vec![]]);
    for sim in [kept, suspended] {
        assert_eq!(sim.state.tasks.len(), 2);
        let ruling = decision(&sim, "D-1").ruling.as_ref().unwrap();
        assert_eq!(ruling.carried_by, Some(tasks(&[1, 2])));
        assert_eq!(ruling.ruling_no, 1);
    }
}

/// F2-J15: the row that runs goes on, and the one that has not started waits
/// for the user.
#[test]
fn a_suspended_ruling_holds_its_rows_that_have_not_started() {
    let mut sim = Sim::ready();
    let rows = [entry_row("r1", &[]), entry_row("r2", &["r1"])];
    default_of(&mut sim, from_nobody("D-1"), &rows);
    let first = sim.current(1);
    sim.start(first);

    let marked = sim.input(fundamental("D-1"));
    let running = sim.task_state(1);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    let ended = sim.input(result(first, finish, None));
    let answer = sim.input(answered("D-1", 1, "A", Person::User));

    let waits = Binding::Needs {
        decisions: ["D-1".into()].into(),
    };
    assert_eq!((marked, running), (vec![], TaskState::Running));
    assert!(ended.contains(&row_held(2, waits)));
    assert_eq!(names(&answer)[0], "job.created");
    assert_eq!(row(&sim, 2).ran_with, [ruling("D-1", 1)]);
}

/// D-1 as a core without this rule left it: option A has one row and is the
/// default, and nothing carries it. `more` came in the same pass.
fn left_uncarried(more: Option<EventBody>) -> Sim {
    let mut sim = Sim::ready();
    let [a, b] = ["A", "B"].map(|id| option_with_rows(id, &[entry_row(id, &[])]));
    let left = [
        EventBody::DecisionRaised(from_nobody("D-1")),
        drafted("D-1", 1, &[a, b]),
        defaulted("D-1", 1, "A"),
    ];
    for body in left.into_iter().chain(more) {
        sim.state.apply(&Event {
            seq: sim.state.last_seq + 1,
            recorded_at: sim.clock,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
    }
    sim
}

#[test]
fn a_ruling_that_an_older_core_left_is_carried_on_the_next_pass_and_only_then() {
    let mut sim = left_uncarried(None);

    let first = sim.boot(config(None));
    let second = sim.boot(config(None));

    assert_eq!(names(&first)[..2], ["task.created", "decision.carried"]);
    assert_eq!(sim.state.tasks.len(), 1);
    assert!(!names(&second).contains(&"decision.carried"));
}

/// The user can still choose the other option.
#[test]
fn a_ruling_that_was_suspended_first_makes_no_row_before_the_answer() {
    let mut sim = left_uncarried(Some(fundamental("D-1")));

    let suspended = sim.tick();
    sim.input(answered("D-1", 1, "B", Person::User));

    assert_eq!(suspended, []);
    let titles: Vec<&str> = sim
        .state
        .tasks
        .values()
        .map(|row| row.title.as_str())
        .collect();
    assert_eq!(titles, ["build B"]);
    assert_eq!(row(&sim, 1).rulings, [ruling("D-1", 2)]);
}

/// F2-J17. D-7 closed as a duplicate of D-1 before T-1 was added, so no event
/// moved its need. T-1 names both, and D-9 is no decision.
#[test]
fn a_launch_records_the_ruling_in_force_of_each_decision_that_its_row_needs() {
    let mut sim = Sim::ready();
    for id in ["D-1", "D-2", "D-7"] {
        sim.input(EventBody::DecisionRaised(from_nobody(id)));
    }
    sim.input(superseded("D-7", "D-1"));
    let options = [option("A", "easy"), option("B", "easy")];
    add(&mut sim, needing(1, Priority::P2, &["D-7", "D-1", "D-2"]));
    sim.input(drafted("D-2", 1, &options));
    let waiting = row(&sim, 1).ran_with.clone();
    sim.input(drafted("D-1", 1, &options));
    let launched = row(&sim, 1).ran_with.clone();

    let at = sim.current(1);
    sim.start(at);
    sim.input(answered("D-1", 1, "A", Person::User));
    let checkpoint = worker_payload(&json!({"outcome": "checkpoint"}));
    sim.input(result(at, checkpoint, None));

    let both = [ruling("D-1", 1), ruling("D-2", 1)];
    assert_eq!(waiting, []);
    assert_eq!(launched, both);
    assert_eq!(sim.current(1).attempt, 2);
    assert_eq!(row(&sim, 1).ran_with, both);
}

/// T-1 ran three times under the default before the mark, and what those
/// launches followed stays on record.
#[test]
fn an_unstick_past_a_suspended_ruling_keeps_what_the_row_ran_with() {
    let mut sim = Sim::ready();
    default_of(&mut sim, from_nobody("D-1"), &[]);
    add(&mut sim, needing(1, Priority::P2, &["D-1"]));
    for _ in 0..3 {
        let at = sim.current(1);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    sim.input(fundamental("D-1"));
    let before = sim.current(1);

    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "the option is safe".into(),
    }));

    assert_ne!(sim.current(1).job_id, before.job_id);
    assert_eq!(row(&sim, 1).ran_with, [ruling("D-1", 1)]);
}

/// F4-J33: an `unstick` passes the decision, and no ruling is in force then.
#[test]
fn an_unstick_past_a_suspended_ruling_records_none() {
    let mut sim = Sim::ready();
    default_of(&mut sim, from_nobody("D-1"), &[]);
    add(&mut sim, without_area(1));
    for _ in 0..3 {
        let at = sim.current(1);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    sim.state.tasks.get_mut(&TaskId(1)).unwrap().needs = vec!["D-1".into()];
    sim.input(fundamental("D-1"));
    let before = sim.current(1);

    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "the option is safe".into(),
    }));

    assert_ne!(sim.current(1).job_id, before.job_id);
    assert_eq!(row(&sim, 1).ran_with, []);
}

/// No result makes a decision yet, so in a real log nothing is carried out. The
/// change that raises questions takes this test out.
#[test]
fn no_result_makes_a_row_that_a_ruling_carries() {
    let outcomes = [
        json!({"outcome": "finish", "questions": [{"key": "q1", "question": "which?"}]}),
        json!({"outcome": "finish-needs-decision", "needs_decision": "D-1"}),
    ];
    for outcome in outcomes {
        let (mut sim, at) = Sim::running();

        sim.input(result(at, worker_payload(&outcome), None));

        assert_eq!(sim.state.decisions.len(), 0);
        assert!(sim.state.tasks.values().all(|row| row.rulings.is_empty()));
    }
}

// ---------- random orders ----------

/// Three decisions move in any order beside rows that wait for them, runs that
/// die, and a core that dies between two passes or before one is recorded.
struct Walk {
    sim: Sim,
    dice: Dice,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut sim = Sim::ready();
        let mut host = registration("h1", 4_000, &[]);
        host.resources.ram_mb = 10_000_000;
        host.resources.disk_gb_free = 100_000;
        host.resources.disk_gb_total = 100_000;
        host.runtimes = vec![runtime(true, 6)];
        sim.input(EventBody::HostRegistered(host));
        Self {
            sim,
            dice: Dice(seed),
            reached: [].into(),
        }
    }

    /// Records `body`, unless the core dies before the pass is stored: then
    /// nothing of it is there, and the input comes again after the boot.
    fn input(&mut self, body: EventBody) {
        if self.dice.below(4) == 0 {
            let lost = step_with_defaults(&mut self.sim.state, &body).unwrap();
            if names(&lost).contains(&"decision.carried") {
                self.reached.insert("a crash loses a ruling with its rows");
            }
            self.restart();
        }
        let decisions = self.sim.input(body);
        self.check_pass(&decisions);
    }

    /// The core comes back with what the store has.
    fn restart(&mut self) {
        self.sim.state = fold(&self.sim.log);
        let decisions = self.sim.boot(config(None));
        assert!(!names(&decisions).contains(&"decision.carried"));
        self.sim.input(register("h1", 4_000, &[]));
    }

    fn a_decision_moves(&mut self) {
        let id = format!("D-{}", 1 + self.dice.below(3));
        let Some(decision) = self.sim.state.decisions.get(&id.as_str().into()) else {
            let about = [question(&id), from_nobody(&id)];
            let asked = about[usize::from(self.dice.below(2) == 0)].clone();
            self.input(EventBody::DecisionRaised(asked));
            let rows = [entry_row("r1", &["r2"]), entry_row("r2", &[])];
            let count = usize::try_from(self.dice.below(3)).unwrap();
            let mut a = option_with_rows("A", &rows[..count]);
            let applies = self.dice.below(3) > 0;
            if !applies {
                a["reversibility"] = json!("moderate");
            }
            self.input(drafted(&id, 1, &[a, option("B", "easy")]));
            if !applies {
                let n = self.sim.state.judgments.len() as u64 + 1;
                self.input(judged(n, &id, 1, Agreement::Disagree, None));
            }
            return;
        };
        let whose = decision.whose();
        let next = match (&decision.state, self.dice.below(3)) {
            (DecisionState::Open, 0) if whose == Whose::Driver => fundamental(&id),
            (DecisionState::Open, _) if whose == Whose::Driver => {
                answered(&id, 1, "A", Person::Driver)
            }
            (DecisionState::Open, _) => {
                if decision.ruling.is_some() {
                    self.reached.insert("an answer keeps a suspended default");
                }
                answered(&id, 1, "A", Person::User)
            }
            (DecisionState::Defaulted, 0) => {
                self.reached.insert("an answer keeps a default");
                answered(&id, 1, "A", Person::Driver)
            }
            (DecisionState::Defaulted, _) => fundamental(&id),
            _ => return,
        };
        self.input(next);
    }

    fn a_run_ends(&mut self) {
        let live = self.sim.state.live_attempts();
        let runs: Vec<AttemptRef> = live
            .map(|(job, attempt)| at(job.job_id.0, attempt.no))
            .collect();
        if runs.is_empty() {
            return;
        }
        let run = runs[usize::try_from(self.dice.below(runs.len() as u64)).unwrap()];
        self.input(death(run, Cause::RuntimeDropped));
    }

    fn step(&mut self) {
        match self.dice.below(8) {
            0..4 => self.a_decision_moves(),
            4 => {
                let need = format!("D-{}", 1 + self.dice.below(3));
                let next = self.sim.state.next_task_id().0;
                if next < 30 {
                    let row = needing(next, Priority::P2, &[&need]);
                    self.input(EventBody::TaskCreated(row));
                }
            }
            5 => self.a_run_ends(),
            6 => self.restart(),
            _ => {
                self.sim.tick();
            }
        }
        self.check();
    }

    /// The rows of a ruling stand together, right before what names them.
    fn check_pass(&mut self, pass: &[EventBody]) {
        let mut made = Vec::new();
        for body in pass {
            if let EventBody::TaskCreated(row) = body {
                made.push(row.task_id);
                continue;
            }
            let rows = std::mem::take(&mut made);
            let EventBody::DecisionCarried(e) = body else {
                assert_eq!(rows, []);
                continue;
            };
            let (named, what) = match &e.carried_by {
                CarriedBy::Tasks { tasks } => (tasks.clone(), "an option with rows"),
                CarriedBy::WorkOnly => (vec![], "an option without rows"),
            };
            assert_eq!(named, rows);
            self.reached.insert(what);
        }
        assert_eq!(made, []);
    }

    fn check(&mut self) {
        let state = &self.sim.state;
        for (id, decision) in &state.decisions {
            let of_it = |source: &TaskSource| matches!(source, TaskSource::Decision { decision_id, .. } if decision_id == id);
            let rows = state.tasks.values().filter(|row| of_it(&row.source));
            let rows: Vec<TaskId> = rows.map(|row| row.task_id).collect();
            let expected = decision.ruling.as_ref().map(|ruling| {
                assert_eq!(ruling.ruling_no, 1);
                let option = decision.drafts[&1].entry.option(&ruling.option_id);
                option.unwrap().rows.len()
            });
            assert_eq!(rows.len(), expected.unwrap_or_default(), "{id}");
            let carried_by = expected.map(|count| match count {
                0 => CarriedBy::WorkOnly,
                _ => CarriedBy::Tasks { tasks: rows },
            });
            let ruling = decision.ruling.as_ref();
            assert_eq!(ruling.and_then(|r| r.carried_by.clone()), carried_by);
        }
        for row in state.tasks.values() {
            let needs = row.needs.iter().map(|need| ruling(&need.0, 1));
            let expected: Vec<RulingRef> = needs.filter(|_| !row.jobs.is_empty()).collect();
            assert_eq!(row.ran_with, expected, "{}", row.task_id);
            if row.ran_with.is_empty() {
                self.reached.insert("a row still waits");
            }
        }
        assert_eq!(fold(&self.sim.log), self.sim.state);
    }
}

#[test]
fn any_order_of_defaults_answers_marks_and_crashes_makes_the_rows_of_a_ruling_once() {
    let mut reached = BTreeSet::new();
    for seed in 0..60 {
        let mut walk = Walk::new(seed);
        for _ in 0..40 {
            walk.step();
        }
        reached.append(&mut walk.reached);
    }
    let all = [
        "a crash loses a ruling with its rows",
        "a row still waits",
        "an answer keeps a default",
        "an answer keeps a suspended default",
        "an option with rows",
        "an option without rows",
    ];
    assert_eq!(reached, BTreeSet::from(all));
}
