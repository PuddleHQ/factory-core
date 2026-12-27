//! Flow 2 §3 and flow 5 §5: the questions of a worker's result, the decisions that
//! they become, and what the rows that wait for them get.

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::result::{PrText, Taken};
use fc_domain::*;
use serde_json::{Value, json};

/// A core with room for 12 runs, and a tier for drafters and judges.
fn roomy() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut host = registration("h1", 4_000, &[]);
    host.resources.ram_mb = 10_000_000;
    host.resources.disk_gb_free = 100_000;
    host.resources.disk_gb_total = 100_000;
    host.runtimes = vec![runtime(true, 12)];
    sim.input(EventBody::HostRegistered(host));
    sim
}

/// A follow-up in no area, so that it runs beside the others.
fn follow_up(needs: &[&str]) -> Value {
    json!({
        "name": "the rest", "text": "Do the rest.", "required_tags": ["linux"],
        "footprint": {"files": [], "area": ""}, "needs": needs,
    })
}

fn finish(follow_ups: &[Value]) -> Value {
    json!({"outcome": "finish", "follow_ups": follow_ups})
}

fn hands_over(needs_decision: &str) -> Value {
    json!({"outcome": "finish-needs-decision", "needs_decision": needs_decision})
}

/// The result of the newest run of T-`n`, with a question for each key.
fn ends(sim: &mut Sim, n: u64, payload: &Value, keys: &[&str]) -> Vec<EventBody> {
    let questions: Vec<Value> = keys.iter().map(|key| asked(key)).collect();
    sim.input(result(sim.current(n), asking(payload, &questions), None))
}

fn row(sim: &Sim, n: u64) -> &state::Task {
    &sim.state.tasks[&TaskId(n)]
}

fn needs(sim: &Sim, n: u64) -> Vec<&str> {
    let needs = row(sim, n).needs.iter();
    needs.map(|need| need.0.as_str()).collect()
}

fn decision<'s>(sim: &'s Sim, id: &str) -> &'s Decision {
    &sim.state.decisions[&id.into()]
}

fn raised_ids(decisions: &[EventBody]) -> Vec<&str> {
    let raised = decisions.iter().filter_map(|body| {
        let EventBody::DecisionRaised(raised) = body else {
            return None;
        };
        Some(raised.decision_id.0.as_str())
    });
    raised.collect()
}

fn refusal(decisions: &[EventBody]) -> (ResultRefusal, &str) {
    let Some(EventBody::ResultRefused(refused)) = decisions.first() else {
        panic!("no refusal: {:?}", names(decisions));
    };
    (refused.refusal, &refused.reason)
}

fn ruling(id: &str, ruling_no: u32) -> RulingRef {
    RulingRef {
        decision_id: id.into(),
        ruling_no,
    }
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "x", Person::Driver))
}

/// Draft 1 of D-1 from its drafter: A, which it recommends, and B.
fn first_draft(sim: &mut Sim, id: &str, grade: &str) -> Vec<EventBody> {
    let options = [full_option("A", grade, &[]), full_option("B", "easy", &[])];
    let decisions = draft(sim, id, 1, &json!({"entry": entry_of(&options)}));
    assert_eq!(refused(&decisions), None);
    decisions
}

// ---------- what a result makes ----------

#[test]
fn a_question_becomes_a_decision_its_drafter_and_the_row_that_waits_in_one_pass() {
    let mut sim = roomy();
    let at = sim.start_row(without_area(1));

    let decisions = ends(&mut sim, 1, &hands_over("q1"), &["q1"]);

    let raised = EventBody::DecisionRaised(DecisionRaised {
        decision_id: "D-1".into(),
        source: DecisionSource::Result,
        subject: Some(DecisionSubject::Task { task_id: TaskId(1) }),
        repo: REPO.into(),
        question: words("which store?"),
        context: words("both are in use"),
        options_seen: bounded(vec!["files".to_owned()]),
        raised_by: Some(at),
        held_until: None,
    });
    let waits = TaskCreated {
        title: "task 1".into(),
        needs: vec!["D-1".into()],
        source: TaskSource::NeedsDecision { parent: TaskId(1) },
        ..without_area(2)
    };
    let end = changed(
        1,
        TaskState::Running,
        TaskState::Done {
            finished_by: Some(TaskId(2)),
        },
        TransitionCause::FinishedBy,
    );
    assert_eq!(
        names(&decisions)[..3],
        ["result.applied", "reservation.released", "job.finished"]
    );
    assert_eq!(
        decisions[3..6],
        [raised, EventBody::TaskCreated(waits), end]
    );
    let created = |body: &&EventBody| body.type_name() == "job.created";
    assert_eq!(decisions.iter().filter(created).count(), 1);
    let drafter = start_drafter(&mut sim, "D-1", 1);
    assert_eq!(
        sim.state.jobs[&drafter.job_id].kind(),
        JobKind::DecisionDrafter
    );
    let undecided = Binding::Needs {
        decisions: ["D-1".into()].into(),
    };
    assert!(decisions.contains(&row_held(2, undecided)));
    sim.assert_replays();
}

#[test]
fn every_outcome_can_ask() {
    let hold = json!({"reason": "not-reproducible", "check": {"kind": "test", "name": "x"}});
    for payload in [
        finish(&[]),
        json!({"outcome": "checkpoint"}),
        json!({"outcome": "hold", "hold": hold}),
    ] {
        let mut sim = roomy();
        sim.start_row(without_area(1));

        let decisions = ends(&mut sim, 1, &payload, &["q1", "q2"]);

        assert_eq!(raised_ids(&decisions), ["D-1", "D-2"], "{payload}");
        assert_eq!(sim.state.questions_left(row(&sim, 1)), 8);
    }
}

#[test]
fn a_part_waits_for_its_own_questions_while_the_rest_goes_on() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let parts = [
        follow_up(&["q2", "q1", "q2"]),
        follow_up(&["q1"]),
        follow_up(&[]),
    ];

    let decisions = ends(&mut sim, 1, &finish(&parts), &["q1", "q2"]);

    assert_eq!(raised_ids(&decisions), ["D-1", "D-2"]);
    assert_eq!(needs(&sim, 2), ["D-2", "D-1"]);
    assert_eq!(needs(&sim, 3), ["D-1"]);
    assert_eq!(needs(&sim, 4), [""; 0]);
    let queued = TaskState::Queued { not_before: None };
    assert_eq!(
        [1, 2, 3, 4].map(|n| sim.task_state(n)),
        [
            TaskState::Done { finished_by: None },
            queued.clone(),
            queued,
            TaskState::Running
        ]
    );
}

#[test]
fn a_question_has_a_number_above_every_one_that_the_state_has() {
    let highest = u64::MAX;
    let last = format!("D-{highest}");
    let one_less = format!("D-{}", highest - 1);
    let cases: [(&[&str], &[&str], [&str; 2]); 7] = [
        (&[], &[], ["D-1", "D-2"]),
        (&["D-2", "D-10", "D-9"], &[], ["D-11", "D-12"]),
        // Runs of an old core named what they liked.
        (&["D-3"], &["D-7"], ["D-8", "D-9"]),
        (
            &[],
            &["D-007", "D-+9", "D-9x", "d-9", "D-", "9"],
            ["D-8", "D-9"],
        ),
        (&[], &["D-18446744073709551616"], ["D-1", "D-2"]),
        (&["D-1"], &[&last], ["D-2", "D-3"]),
        (&["D-1"], &[&one_less], [&last, "D-2"]),
    ];
    for (decisions, needed, expected) in cases {
        let mut sim = roomy();
        sim.start_row(without_area(1));
        let mut old = without_area(2);
        old.needs = needed.iter().map(|need| DecisionId::from(*need)).collect();
        sim.input(EventBody::TaskCreated(old));
        for id in decisions {
            sim.input(EventBody::DecisionRaised(DecisionRaised {
                source: DecisionSource::Redesign,
                ..question(id)
            }));
        }

        let raised = ends(&mut sim, 1, &finish(&[]), &["q1", "q2"]);

        assert_eq!(raised_ids(&raised), expected, "{decisions:?} {needed:?}");
    }
}

/// The task of each question goes with it, and an id that no task has is a fault.
#[test]
fn a_question_can_name_a_task_that_has_to_end_first() {
    let with_tasks = |tasks: [&str; 2]| {
        let mut questions = [asked("a"), asked("b")];
        for (question, task) in questions.iter_mut().zip(tasks) {
            question["held_until"] = json!(task);
        }
        let mut sim = roomy();
        let at = sim.start_task(1);
        sim.input(EventBody::TaskCreated(without_area(2)));
        sim.input(result(at, asking(&finish(&[]), &questions), None))
    };

    let decisions = with_tasks(["T-2", ""]);

    let named: Vec<Option<TaskId>> = decisions
        .iter()
        .filter_map(|body| {
            let EventBody::DecisionRaised(raised) = body else {
                return None;
            };
            Some(raised.held_until)
        })
        .collect();
    assert_eq!(named, [Some(TaskId(2)), None]);
    assert_eq!(
        refusal(&with_tasks(["T-2", "T-9"])),
        (
            ResultRefusal::UnusableDecision,
            "`held_until` of question 2 names T-9, and no task has this id"
        )
    );
}

#[test]
fn the_ids_of_decisions_stand_in_the_order_of_their_numbers() {
    let mut ids = ["D-10", "x", "D-2", "D-02", "D-1", "D-"].map(DecisionId::from);
    ids.sort();
    let ids: Vec<&str> = ids.iter().map(|id| id.0.as_str()).collect();
    assert_eq!(ids, ["x", "D-", "D-1", "D-2", "D-02", "D-10"]);
    assert!(DecisionId::from("D-9") < DecisionId::from("D-10"));
}

// ---------- what a name can stand for ----------

#[test]
fn a_result_that_names_no_usable_decision_is_refused_whole_and_counts() {
    let mut sim = roomy();
    let at = sim.start_row(without_area(1));

    let decisions = ends(&mut sim, 1, &finish(&[follow_up(&["q9"])]), &["q1"]);

    assert_eq!(refusal(&decisions).0, ResultRefusal::UnusableDecision);
    let died = classified(at, Cause::InvalidResult, AttestedBy::Core, true);
    assert!(decisions.contains(&died));
    assert_eq!((sim.state.decisions.len(), sim.state.tasks.len()), (0, 1));
    assert_eq!(sim.current(1).attempt, 2);
}

#[test]
fn a_row_waits_for_the_decision_that_replaced_the_one_it_names() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    for id in ["D-1", "D-2", "D-3"] {
        sim.input(raised(id));
    }
    sim.input(superseded("D-1", "D-2"));
    sim.input(superseded("D-2", "D-3"));

    ends(&mut sim, 1, &finish(&[follow_up(&["D-1", "D-3"])]), &[]);

    assert_eq!(needs(&sim, 2), ["D-3"]);
}

/// The option can have come while the run was at work. The row that takes over
/// starts at once, and a run of it that names the decision again was told.
#[test]
fn a_run_waits_no_second_time_for_the_option_that_it_was_told() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    sim.input(raised("D-1"));
    first_draft(&mut sim, "D-1", "fundamental");
    sim.input(answered("D-1", 1, "A", Person::User));

    ends(&mut sim, 1, &hands_over("D-1"), &[]);
    assert_eq!(row(&sim, 2).ran_with, [ruling("D-1", 1)]);
    let at = sim.current(2);
    sim.start(at);
    let again = ends(&mut sim, 2, &hands_over("D-1"), &[]);

    let reason = "`needs_decision` names D-1, which is decided, and this run was told its option: \
                  finish the work with that option, or ask a new question";
    assert_eq!(refusal(&again), (ResultRefusal::UnusableDecision, reason));
    assert_eq!(sim.state.tasks.len(), 2);
}

#[test]
fn a_run_that_was_told_one_option_can_wait_for_another_decision() {
    let mut sim = built_on_an_option();
    sim.input(raised("D-2"));
    first_draft(&mut sim, "D-2", "fundamental");
    sim.input(answered("D-2", 1, "A", Person::User));

    ends(&mut sim, 2, &hands_over("D-2"), &[]);

    assert_eq!(needs(&sim, 3), ["D-1", "D-2"]);
    assert_eq!(row(&sim, 3).ran_with, [ruling("D-1", 1), ruling("D-2", 1)]);
}

/// Only the user has the right to end a wait for a suspended option.
#[test]
fn a_run_can_wait_for_an_option_that_was_suspended_after_its_launch() {
    let mut sim = roomy();
    sim.start_row(without_area(9));
    sim.input(raised("D-1"));
    let mut waiting = without_area(10);
    waiting.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(waiting));
    first_draft(&mut sim, "D-1", "easy");
    let at = sim.current(10);
    sim.start(at);
    sim.input(fundamental("D-1"));

    ends(&mut sim, 10, &hands_over("D-1"), &[]);

    assert_eq!(needs(&sim, 11), ["D-1"]);
    assert_eq!(row(&sim, 11).rulings, [ruling("D-1", 1)]);
    assert_eq!(sim.task_state(11), TaskState::Queued { not_before: None });
}

// ---------- what a row gets from the one before it ----------

/// T-2 waited for D-1, runs with its option, and exists for a ruling of D-9.
fn built_on_an_option() -> Sim {
    let mut sim = roomy();
    sim.input(raised("D-1"));
    let mut row = without_area(2);
    row.needs = vec!["D-1".into()];
    row.rulings = vec![ruling("D-9", 3)];
    sim.input(EventBody::TaskCreated(row));
    first_draft(&mut sim, "D-1", "easy");
    let at = sim.current(2);
    sim.start(at);
    sim
}

#[test]
fn what_comes_from_a_row_gets_its_needs_and_the_rulings_that_it_followed() {
    let both = [ruling("D-9", 3), ruling("D-1", 1)];

    let mut sim = built_on_an_option();
    let part = follow_up(&["q1", "D-1"]);
    ends(&mut sim, 2, &finish(&[part, follow_up(&[])]), &["q1"]);
    assert_eq!(needs(&sim, 3), ["D-1", "D-2"]);
    assert_eq!(needs(&sim, 4), ["D-1"]);
    assert_eq!(
        (&row(&sim, 3).rulings[..], &row(&sim, 4).rulings[..]),
        (&both[..], &both[..])
    );

    let mut sim = built_on_an_option();
    ends(&mut sim, 2, &hands_over("q1"), &["q1"]);
    assert_eq!(needs(&sim, 3), ["D-1", "D-2"]);
    assert_eq!(row(&sim, 3).rulings, both);
}

/// A row that waits for a suspended option hands its needs to the parts it leaves,
/// and to a part that the run of its repair leaves (F5-J124).
#[test]
fn a_part_that_a_repair_leaves_gets_what_the_row_of_the_pull_request_followed() {
    let mut sim = with_a_red_pull_request();
    let repair = sim.current(3);
    sim.start(repair);
    let pushed = fixer_payload(&json!({
        "outcome": "finish", "branch": {"name": "task/T-2", "head_sha": HEAD2},
        "follow_ups": [follow_up(&["D-1"])],
    }));
    let unknown = with(pushed.clone(), "/payload/follow_ups/0/needs/0", json!("q1"));
    let attested = || Some(attestation("task/T-2", HEAD2));

    let refused = sim.input(result(repair, unknown, attested()));
    let next = sim.current(3);
    sim.start(next);
    sim.input(result(next, pushed, attested()));

    let reason = "`needs` of follow-up 1 names \"q1\", and no question has this key and no \
                  decision this id";
    assert_eq!(refusal(&refused), (ResultRefusal::UnusableDecision, reason));
    assert_eq!(needs(&sim, 4), ["D-1"]);
    assert_eq!(row(&sim, 4).rulings, [ruling("D-9", 3), ruling("D-1", 1)]);
    assert_eq!(sim.state.decisions.len(), 1);
}

// ---------- a repair and a suspended option ----------

/// The pull request 7 of T-2, which followed an option of D-1, is red, and T-3
/// repairs it.
fn with_a_red_pull_request() -> Sim {
    let mut sim = built_on_an_option();
    pull_request_of(&mut sim, 2, 7);
    show_red(&mut sim);
    assert_eq!(row(&sim, 3).source, TaskSource::Fix);
    sim
}

fn pull_request_of(sim: &mut Sim, n: u64, number: u64) {
    let branch = format!("task/T-{n}");
    let payload = json!({"outcome": "finish", "branch": {"name": branch, "head_sha": HEAD}});
    let attested = Some(attestation(&branch, HEAD));
    sim.input(result(sim.current(n), worker_payload(&payload), attested));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: REPO.into(),
        number,
        head_sha: HEAD.into(),
    }));
}

fn show_red(sim: &mut Sim) {
    let mut shown = seen(7, HEAD);
    shown.observed_at = sim.clock;
    shown.checks[0].conclusion = Some(Conclusion::Failure);
    sim.input(observed(shown));
}

#[test]
fn no_repair_builds_on_an_option_that_is_suspended() {
    let mut sim = built_on_an_option();
    pull_request_of(&mut sim, 2, 7);
    sim.input(fundamental("D-1"));

    show_red(&mut sim);

    assert_eq!(needs(&sim, 3), ["D-1"]);
    let undecided = Binding::Needs {
        decisions: ["D-1".into()].into(),
    };
    assert_eq!(
        row(&sim, 3).held.as_ref().map(|held| &held.binding),
        Some(&undecided)
    );

    sim.input(answered("D-1", 1, "A", Person::User));

    assert_eq!(sim.task_state(3), TaskState::Running);
    assert_eq!(row(&sim, 3).ran_with, [ruling("D-1", 1)]);
}

// ---------- how many questions ----------

/// The core makes no such rows. The search for the first row of their work ends all the same.
#[test]
fn rows_that_name_themselves_or_each_other_as_their_source_can_ask() {
    let mut sim = roomy();
    for (n, parent) in [(1, 1), (2, 3), (3, 2)] {
        let parent = TaskId(parent);
        sim.input(EventBody::TaskCreated(TaskCreated {
            source: TaskSource::FollowUp { parent },
            ..without_area(n)
        }));
    }
    assert_eq!([1, 2, 3].map(|n| left(&sim, n)), [10; 3]);
}

/// Nor these: the ends of a chain of rows that took each other's work over.
#[test]
fn rows_that_took_over_their_own_work_have_an_end() {
    let mut sim = roomy();
    for (n, parent) in [(1, 1), (2, 3), (3, 2)] {
        let parent = TaskId(parent);
        sim.input(EventBody::TaskCreated(TaskCreated {
            source: TaskSource::NeedsDecision { parent },
            ..without_area(n)
        }));
    }
    for n in 1..=3 {
        assert_eq!(
            (unanswered(&sim, n), left_to_others(&sim, n)),
            (vec![], vec![])
        );
    }
}

/// T-1 asked 5 questions, and T-2 to T-4 came from it. T-9 did not.
fn five_asked() -> Sim {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let parts = [follow_up(&[]), follow_up(&[]), follow_up(&[])];
    let keys = ["q1", "q2", "q3", "q4", "q5"];
    ends(&mut sim, 1, &finish(&parts), &keys);
    sim.start_row(without_area(9));
    for n in 2..=4 {
        let at = sim.current(n);
        sim.start(at);
    }
    sim
}

fn left(sim: &Sim, n: u64) -> usize {
    sim.state.questions_left(row(sim, n))
}

fn question_caps(sim: &Sim) -> Vec<(&Subject, &str)> {
    let alerts = sim.state.alerts.iter();
    alerts
        .filter(|alert| alert.kind == AlertKind::QuestionCap)
        .map(|alert| (&alert.subject, alert.detail.as_str()))
        .collect()
}

#[test]
fn the_work_of_one_task_asks_ten_questions_and_then_a_person_is_told() {
    let mut sim = five_asked();
    assert_eq!([1, 2, 9].map(|n| left(&sim, n)), [5, 5, 10]);
    ends(&mut sim, 2, &finish(&[follow_up(&[])]), &["a", "b"]);
    assert_eq!([1, 3, 10].map(|n| left(&sim, n)), [3, 3, 3]);

    let refused = ends(&mut sim, 3, &finish(&[]), &["a", "b", "c", "d"]);
    let reason = "the result asks 4 questions, and the work that began with T-1 can ask 3 more of its \
                  10. Choose yourself what can be undone, and leave out what needs an answer all \
                  the same";
    assert_eq!(refusal(&refused), (ResultRefusal::QuestionCap, reason));
    assert_eq!(question_caps(&sim), []);

    let at = sim.current(3);
    sim.start(at);
    let raised = ends(&mut sim, 3, &finish(&[]), &["a", "b", "c"]);
    assert_eq!(raised_ids(&raised), ["D-8", "D-9", "D-10"]);
    assert_eq!([1, 4, 9].map(|n| left(&sim, n)), [0, 0, 10]);
    let subject = Subject::Task { task_id: TaskId(1) };
    let told = "the work that began with T-1 has asked 10 questions, and it can ask no more: D-1, D-2, \
                D-3, D-4, D-5, D-6, D-7, D-8, D-9, D-10. Its runs leave out what needs an answer, and \
                the text of the pull request says what that is. To let such work go on, add a new \
                task for it, with your answer in its text. That task can ask again";
    assert_eq!(question_caps(&sim), [(&subject, told)]);

    // T-4 and T-10 can still meet a question. After them nobody can.
    ends(&mut sim, 4, &finish(&[]), &[]);
    assert_eq!(question_caps(&sim).len(), 1);
    let at = sim.current(10);
    sim.start(at);
    ends(&mut sim, 10, &finish(&[]), &[]);
    assert_eq!(question_caps(&sim), []);
}

/// The question can be about work that a decision, a hand-over or a repair made.
#[test]
fn all_that_came_from_a_task_counts_as_its_work() {
    let mut sim = with_a_red_pull_request();
    // D-1 is about T-1, which is not there.
    assert_eq!(left(&sim, 3), 10);
    let repair = sim.current(3);
    sim.start(repair);
    let part = json!({
        "outcome": "finish", "branch": {"name": "task/T-2", "head_sha": HEAD2},
        "follow_ups": [follow_up(&[])],
    });
    let attested = Some(attestation("task/T-2", HEAD2));
    sim.input(result(repair, fixer_payload(&part), attested));
    let at = sim.current(4);
    sim.start(at);
    ends(&mut sim, 4, &hands_over("q1"), &["q1"]);
    let options = [
        full_option("A", "easy", &[row_of("r1", &[])]),
        full_option("B", "easy", &[]),
    ];
    draft(&mut sim, "D-2", 1, &json!({"entry": entry_of(&options)}));

    let (handed, carried) = (row(&sim, 5), row(&sim, 6));
    assert_eq!(
        handed.source,
        TaskSource::NeedsDecision { parent: TaskId(4) }
    );
    assert!(matches!(carried.source, TaskSource::Decision { .. }));
    let undo = TaskCreated {
        source: TaskSource::Revert {
            decision_id: "D-2".into(),
            ruling_no: 1,
        },
        ..without_area(7)
    };
    sim.input(EventBody::TaskCreated(undo));
    assert_eq!([2, 3, 4, 5, 6, 7].map(|n| left(&sim, n)), [9; 6]);
}

/// Nobody but the core asks what became of work that it cannot repair, so that
/// takes nothing from what a run can ask.
#[test]
fn a_redesign_uses_no_question_up() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        ..question("D-1")
    }));
    assert_eq!(left(&sim, 1), 10);
}

fn deaths_counted(decisions: &[EventBody]) -> Vec<bool> {
    let counted = decisions.iter().filter_map(|body| {
        let EventBody::DeathClassified(death) = body else {
            return None;
        };
        Some(death.counted)
    });
    counted.collect()
}

/// F2-J140: a run cannot know what the runs beside it ask after its launch.
#[test]
fn a_run_pays_for_no_question_that_another_one_asked_since_its_launch() {
    let mut sim = five_asked();
    sim.wait(Span::mins(1));
    ends(&mut sim, 2, &finish(&[]), &["a", "b", "c"]);

    let beaten = ends(&mut sim, 3, &finish(&[]), &["a", "b", "c", "d", "e"]);
    // Its page said that 5 were left, and that no other name is there.
    let slip = finish(&[follow_up(&["b"])]);
    let with_a_slip = ends(&mut sim, 4, &slip, &["a", "c", "d"]);

    let over = "the result asks 5 questions, and the work that began with T-1 can ask 2 more of its \
                10. Choose yourself what can be undone, and leave out what needs an answer all \
                the same";
    assert_eq!(refusal(&beaten), (ResultRefusal::QuestionCap, over));
    assert_eq!(deaths_counted(&beaten), [false]);
    let both = "`needs` of follow-up 1 names \"b\", and no question has this key and no decision this \
                id; the result asks 3 questions, and the work that began with T-1 can ask 2 more of \
                its 10. Choose yourself what can be undone, and leave out what needs an answer all \
                the same";
    assert_eq!(refusal(&with_a_slip), (ResultRefusal::QuestionCap, both));
    assert_eq!(deaths_counted(&with_a_slip), [true]);

    // The page of the next run says that 2 are left.
    sim.wait(Span::mins(10));
    let next = sim.current(3);
    sim.start(next);
    let again = ends(&mut sim, 3, &finish(&[]), &["a", "b", "c"]);
    assert_eq!(refusal(&again).0, ResultRefusal::QuestionCap);
    assert_eq!(deaths_counted(&again), [true]);
}

/// What its page did not allow is its own fault, whoever asked since.
#[test]
fn a_run_that_asks_more_than_its_page_allowed_pays_for_it() {
    let mut sim = five_asked();
    ends(&mut sim, 2, &finish(&[follow_up(&[])]), &["a", "b"]);
    sim.wait(Span::mins(1));
    let told_three = sim.current(10);
    sim.start(told_three);
    sim.wait(Span::mins(1));
    ends(&mut sim, 3, &finish(&[]), &["a"]);

    let refused = ends(&mut sim, 10, &finish(&[]), &["a", "b", "c", "d"]);

    assert_eq!(refusal(&refused).0, ResultRefusal::QuestionCap);
    assert_eq!(deaths_counted(&refused), [true]);
}

#[test]
fn no_chain_of_tasks_asks_for_ever() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let mut rounds = 0;
    for n in 1.. {
        let id = format!("D-{n}");
        let decisions = ends(&mut sim, n, &hands_over("q1"), &["q1"]);
        if refused(&decisions).is_some() {
            break;
        }
        first_draft(&mut sim, &id, "easy");
        let next = sim.current(n + 1);
        sim.start(next);
        rounds += 1;
    }
    assert_eq!(rounds, 10);
    assert_eq!(question_caps(&sim).len(), 1);
}

// ---------- a result that an older core took ----------

/// A core before this one checked none of these fields. What it took keeps its
/// brief and its head at every start of a newer core (F2-J139).
#[test]
fn a_check_that_is_newer_than_a_result_takes_nothing_of_it_away() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let payload = json!({
        "outcome": "finish", "branch": {"name": "task/T-1", "head_sha": HEAD},
        "follow_ups": [follow_up(&[])],
    });
    let attested = Some(attestation("task/T-1", HEAD));
    sim.input(result(sim.current(1), worker_payload(&payload), attested));
    let kept = |state: &State| {
        let task = &state.tasks[&TaskId(1)];
        let (_, attempt) = state.current_attempt(task).unwrap();
        (attempt.reported_head_sha.clone(), task.brief.clone())
    };
    let taken = kept(&sim.state);
    assert_eq!(taken.0.as_deref(), Some(HEAD));
    assert_eq!(taken.1.finished.as_deref(), Some("implemented the thing"));

    let part = follow_up(&[]);
    for (at, value) in [
        ("/questions", json!(["which store?"])),
        ("/payload/questions", json!([asked("q1")])),
        ("/payload/needs_decision", json!("D-9")),
        ("/payload/follow_ups/0/needs", Value::Null),
        ("/payload/follow_ups", json!(vec![part; 30])),
    ] {
        let mut log = sim.log.clone();
        for event in &mut log {
            if let EventBody::ResultReceived(received) = &mut event.body {
                let (within, field) = at.rsplit_once('/').unwrap();
                received.payload.pointer_mut(within).unwrap()[field] = value.clone();
            }
        }
        assert_eq!(kept(&replay::fold(&log)), taken, "{at}");
    }
}

/// The pull request is opened after the end of its run, and can be opened by a
/// newer core.
#[test]
fn the_text_of_a_pull_request_is_read_whatever_stands_beside_it() {
    let text = json!({"title": "a title", "body_md": "a body"});
    let mut payload = worker_payload(&json!({"outcome": "finish", "pr": text}));
    payload["questions"] = json!(["which store?"]);

    let read = Taken(&payload).pr();

    let expected = PrText {
        title: "a title".into(),
        body_md: "a body".into(),
    };
    assert_eq!(read, Some(expected));
    assert_eq!(Taken(&worker_payload(&json!({}))).pr(), None);
}

// ---------- what a task asked and left ----------

fn unanswered(sim: &Sim, n: u64) -> Vec<(&str, bool)> {
    let questions = sim.state.unanswered_questions(row(sim, n));
    questions
        .map(|(decision, is_closed)| (decision.asked.decision_id.0.as_str(), is_closed))
        .collect()
}

fn chosen_for(sim: &Sim, n: u64) -> Vec<(&str, &str)> {
    ids_of(sim.state.chosen_for(row(sim, n)))
}

fn chosen_for_others(sim: &Sim, n: u64) -> Vec<(&str, &str)> {
    ids_of(sim.state.chosen_for_others(row(sim, n)))
}

fn ids_of<'s>(chosen: Vec<(&'s Decision, &'s Ruling)>) -> Vec<(&'s str, &'s str)> {
    let chosen = chosen.into_iter();
    chosen
        .map(|(it, ruling)| (it.asked.decision_id.0.as_str(), ruling.option_id.0.as_str()))
        .collect()
}

fn left_to_others(sim: &Sim, n: u64) -> Vec<u64> {
    let others = sim.state.left_to_others(row(sim, n));
    others.map(|other| other.task_id.0).collect()
}

/// T-1 leaves T-2 and hands over to T-3, which leaves T-4 and hands over to T-5.
/// The three have one text, and each knows what the ones before it did.
#[test]
fn a_task_knows_what_all_its_runs_asked_and_what_others_got_of_it() {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let mut hands_on = hands_over("q1");
    hands_on["follow_ups"] = json!([follow_up(&["q2"])]);
    ends(&mut sim, 1, &hands_on, &["q1", "q2"]);
    assert_eq!(unanswered(&sim, 3), [("D-1", false), ("D-2", false)]);
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        ..question("D-90")
    }));
    first_draft(&mut sim, "D-1", "easy");
    let at = sim.current(3);
    sim.start(at);
    ends(&mut sim, 3, &hands_on, &["q1", "q2"]);
    sim.input(withdrawn("D-92"));

    assert_eq!(
        row(&sim, 3).source,
        TaskSource::NeedsDecision { parent: TaskId(1) }
    );
    let open = [("D-2", false), ("D-91", false), ("D-92", true)];
    assert_eq!(unanswered(&sim, 5), open);
    assert_eq!(unanswered(&sim, 2), []);
    let others = [1, 2, 3, 4, 5].map(|n| left_to_others(&sim, n));
    assert_eq!(
        others,
        [vec![2, 3], vec![], vec![2, 4, 5], vec![], vec![2, 4]]
    );
}

/// Nobody waits for the answers, so no run of T-1 was told them. The review of its
/// work and a repair have to know them all the same, and who carries them out.
#[test]
fn an_answer_that_no_run_was_told_holds_for_the_task_that_asked() {
    let mut sim = roomy();
    sim.defaults_apply = false;
    sim.start_row(without_area(1));
    ends(&mut sim, 1, &finish(&[]), &["q1", "q2", "q3"]);
    sim.start_row(without_area(9));
    let mut built = entry_row("r1", &[]);
    built["kind"] = json!("worker");
    built["required_tags"] = json!([]);
    let options = [
        full_option("A", "easy", &[built]),
        full_option("B", "easy", &[]),
    ];
    let decisions = draft(&mut sim, "D-1", 1, &json!({"entry": entry_of(&options)}));
    assert_eq!(refused(&decisions), None);
    first_draft(&mut sim, "D-2", "easy");
    draft(&mut sim, "D-3", 1, &json!({"duplicate_of": "D-1"}));
    let before = (
        chosen_for(&sim, 1),
        unanswered(&sim, 1),
        left_to_others(&sim, 1),
    );
    assert_eq!(
        before,
        (
            vec![],
            vec![("D-1", false), ("D-2", false), ("D-3", false)],
            vec![]
        )
    );

    sim.input(answered("D-1", 1, "A", Person::User));
    sim.input(answered("D-2", 1, "B", Person::User));

    assert_eq!(row(&sim, 1).ran_with, []);
    assert_eq!(chosen_for(&sim, 1), [("D-1", "A"), ("D-2", "B")]);
    assert_eq!(unanswered(&sim, 1), []);
    let of_the_option = TaskSource::Decision {
        decision_id: "D-1".into(),
        option_id: "A".into(),
    };
    assert_eq!(row(&sim, 10).source, of_the_option);
    assert_eq!(left_to_others(&sim, 1), [10]);
    // The row of the option follows it, and is not left to another task by itself.
    assert_eq!(chosen_for(&sim, 10), [("D-1", "A")]);
    assert_eq!(left_to_others(&sim, 10), [0; 0]);
    assert_eq!(
        (chosen_for(&sim, 9), left_to_others(&sim, 9)),
        (vec![], vec![])
    );
}

/// The run that waited for the answer was told it. It stands once.
#[test]
fn an_answer_that_a_run_was_told_is_not_there_twice() {
    let mut sim = roomy();
    sim.defaults_apply = false;
    sim.start_row(without_area(1));
    ends(&mut sim, 1, &hands_over("q1"), &["q1", "q2"]);
    for id in ["D-1", "D-2"] {
        first_draft(&mut sim, id, "easy");
        sim.input(answered(id, 1, "B", Person::User));
    }

    assert_eq!(row(&sim, 2).ran_with, [ruling("D-1", 1)]);
    assert_eq!(chosen_for(&sim, 2), [("D-1", "B"), ("D-2", "B")]);
}

/// The options that hold for a task are not among those of the other tasks of its
/// work, and what still waits is in neither list.
#[test]
fn a_task_knows_the_answers_that_other_tasks_of_its_work_got() {
    let mut sim = roomy();
    sim.defaults_apply = false;
    sim.start_row(without_area(1));
    let parts = [follow_up(&["q1"]), follow_up(&[])];
    ends(&mut sim, 1, &finish(&parts), &["q1", "q2"]);
    sim.start_row(without_area(9));
    let at = sim.current(3);
    sim.start(at);
    ends(&mut sim, 3, &finish(&[]), &["q1", "q2"]);
    for id in ["D-1", "D-2", "D-3"] {
        first_draft(&mut sim, id, "easy");
        sim.input(answered(id, 1, "B", Person::User));
    }

    let own = [1, 2, 3, 9].map(|n| chosen_for(&sim, n));
    let others = [1, 2, 3, 9].map(|n| chosen_for_others(&sim, n));

    let [one, two, three] = [("D-1", "B"), ("D-2", "B"), ("D-3", "B")];
    assert_eq!(own, [vec![one, two], vec![one], vec![three], vec![]]);
    assert_eq!(
        others,
        [vec![three], vec![two, three], vec![one, two], vec![]]
    );
}

/// What a repair of the pull request leaves is left by the task that owns it. The
/// repair itself is no other task.
#[test]
fn what_a_repair_leaves_is_no_work_of_the_task_that_owns_the_pull_request() {
    let mut sim = with_a_red_pull_request();
    let repair = sim.current(3);
    sim.start(repair);
    let pushed = fixer_payload(&json!({
        "outcome": "finish", "branch": {"name": "task/T-2", "head_sha": HEAD2},
        "follow_ups": [follow_up(&[])],
    }));
    let attested = Some(attestation("task/T-2", HEAD2));
    sim.input(result(repair, pushed, attested));

    assert_eq!(
        [2, 3, 4].map(|n| left_to_others(&sim, n)),
        [vec![4], vec![], vec![]]
    );
}

// ---------- the whole way ----------

/// T-1 finishes what it can, and leaves T-2, which waits for the question.
fn left_a_question() -> Sim {
    let mut sim = roomy();
    sim.start_row(without_area(1));
    ends(&mut sim, 1, &finish(&[follow_up(&["q1"])]), &["q1"]);
    sim
}

fn launches(decisions: &[EventBody], n: u64) -> bool {
    decisions.iter().any(|body| {
        matches!(body, EventBody::TaskStateChanged(change)
            if change.task_id == TaskId(n) && change.to == TaskState::Running)
    })
}

/// The gate is open or shut (F2-J135). The core that runs has [`knobs::DEFAULTS_APPLY`].
#[test]
fn an_easy_question_starts_the_waiting_row_at_its_draft_or_at_an_answer() {
    for defaults_apply in [true, false] {
        let mut sim = left_a_question();
        sim.defaults_apply = defaults_apply;

        let on_draft = first_draft(&mut sim, "D-1", "easy");

        assert_eq!(launches(&on_draft, 2), defaults_apply);
        if !defaults_apply {
            assert!(
                !sim.wait(Span::hours(12))
                    .iter()
                    .any(|body| body.type_name() == "job.created")
            );
            assert_eq!(sim.task_state(2), TaskState::Queued { not_before: None });
            let on_answer = sim.input(answered("D-1", 1, "B", Person::Driver));
            assert!(launches(&on_answer, 2));
        }
        assert_eq!(row(&sim, 2).ran_with, [ruling("D-1", 1)]);
        let chosen = &decision(&sim, "D-1").ruling.as_ref().unwrap().option_id;
        assert_eq!(chosen.0, if defaults_apply { "A" } else { "B" });
        if defaults_apply == knobs::DEFAULTS_APPLY {
            sim.assert_replays();
        }
    }
}

#[test]
fn a_moderate_question_starts_the_waiting_row_at_the_verdict_or_at_an_answer() {
    for defaults_apply in [true, false] {
        let mut sim = left_a_question();
        sim.defaults_apply = defaults_apply;

        let on_draft = first_draft(&mut sim, "D-1", "moderate");
        let on_verdict = judge_draft(&mut sim, "D-1", 1, &verdict("agree", "moderate"));

        assert_eq!(
            [&on_draft, &on_verdict].map(|d| launches(d, 2)),
            [false, defaults_apply]
        );
        if !defaults_apply {
            let on_answer = sim.input(answered("D-1", 1, "A", Person::Driver));
            assert!(launches(&on_answer, 2));
        }
        assert_eq!(row(&sim, 2).ran_with, [ruling("D-1", 1)]);
    }
}

fn hard_stop(clear: bool) -> EventBody {
    if clear {
        return EventBody::StopCleared(StopCleared {
            scope: StopScope::Hard,
        });
    }
    EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(900),
        reason: "look first".into(),
    })
}

/// A question that a run asks under a STOP is kept. Its drafter, its judge and the
/// row that waits for it all start after the STOP.
#[test]
fn a_hard_stop_holds_the_drafter_the_judge_and_the_waiting_row() {
    let is_launch = |body: &EventBody| body.type_name() == "attempt.created";
    let mut sim = roomy();
    sim.start_row(without_area(1));
    let held = |sim: &mut Sim, step: &mut dyn FnMut(&mut Sim) -> Vec<EventBody>| {
        sim.input(hard_stop(false));
        let mut decisions = step(sim);
        decisions.extend(sim.wait(Span::mins(10)));
        assert!(!decisions.iter().any(is_launch), "{:?}", names(&decisions));
        let after = sim.input(hard_stop(true));
        assert_eq!(after.iter().filter(|body| is_launch(body)).count(), 1);
    };

    held(&mut sim, &mut |sim| {
        ends(sim, 1, &finish(&[follow_up(&["q1"])]), &["q1"])
    });
    let drafter = start_drafter(&mut sim, "D-1", 1);
    let options = [
        full_option("A", "moderate", &[]),
        full_option("B", "easy", &[]),
    ];
    let entry = json!({"entry": entry_of(&options)});
    held(&mut sim, &mut |sim| {
        sim.input(drafter_result(drafter, &entry))
    });
    let judge = start_judge(&mut sim, "D-1", 1);
    sim.input(judge_result(judge, &verdict("unsure", "moderate")));
    held(&mut sim, &mut |sim| {
        sim.input(answered("D-1", 1, "A", Person::Driver))
    });

    assert_eq!(sim.task_state(2), TaskState::Running);
    sim.assert_no_launch_under_a_hard_stop();
}
