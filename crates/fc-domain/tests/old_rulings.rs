//! Flow 2 §7: another option replaces a default. What becomes of the rows of the old
//! option, of the edges to them and of the decisions that wait for them. No command and no
//! default can replace an option yet, so these tests give the raw answer. What undoes the
//! old option and copies what ran with it is in `replace.rs`.
#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::{investigators, reach_the_cap};
use common::decisions::*;
use common::red::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::Reader;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::{Value, json};

const DONE: TaskState = TaskState::Done { finished_by: None };

fn replaced(id: &str) -> TaskState {
    TaskState::Dropped {
        reason: DropReason::RulingReplaced {
            decision_id: id.into(),
        },
    }
}

fn ruling_ref(id: &str, ruling_no: u32) -> RulingRef {
    RulingRef {
        decision_id: id.into(),
        ruling_no,
    }
}

fn from_nobody(id: &str) -> EventBody {
    EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        raised_by: None,
        ..question(id)
    })
}

/// `id` is about no task, and option A of these rows is its default. Option B has the
/// rows `b`. The rows of A are the next tasks.
fn default_a(sim: &mut Sim, id: &str, a: &[Value], b: &[Value]) {
    sim.input(from_nobody(id));
    let options = [option_with_rows("A", a), option_with_rows("B", b)];
    let pass = sim.input(drafted(id, 1, &options));
    if !names(&pass).contains(&"decision.defaulted") {
        sim.input(defaulted(id, 1, "A"));
    }
    assert_eq!(decision(sim, id).state, DecisionState::Defaulted);
}

/// D-1 has the default A of these rows, which are T-1 and up.
fn with_default(a: &[Value], b: &[Value]) -> Sim {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", a, b);
    sim
}

fn answer_b(sim: &mut Sim, id: &str) -> Vec<EventBody> {
    sim.input(answered(id, 1, "B", Person::User))
}

fn row(key: &str) -> Value {
    entry_row(key, &[])
}

fn decision<'s>(sim: &'s Sim, id: &str) -> &'s Decision {
    &sim.state.decisions[&id.into()]
}

fn waiting_for(n: u64, deps: Vec<Edge>) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        deps,
        ..without_area(n)
    })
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

fn edges_of(sim: &Sim, n: u64) -> Vec<(u64, Until)> {
    let deps = &sim.state.tasks[&TaskId(n)].deps;
    deps.iter().map(|(dep, until)| (dep.0, *until)).collect()
}

fn moved(row: u64, dep: u64, to: &[u64], cause: DepCause) -> EventBody {
    EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(row),
        dep: TaskId(dep),
        to: to.iter().map(|n| TaskId(*n)).collect(),
        cause,
    })
}

fn of_type(decisions: &[EventBody], name: &str) -> Vec<EventBody> {
    let events = decisions.iter().filter(|event| event.type_name() == name);
    events.cloned().collect()
}

fn alerts_of(sim: &Sim, kind: AlertKind) -> Vec<(Subject, String)> {
    let alerts = sim.state.alerts.iter().filter(|alert| alert.kind == kind);
    alerts
        .map(|alert| (alert.subject.clone(), alert.detail.clone()))
        .collect()
}

fn on(n: u64) -> Subject {
    Subject::Task { task_id: TaskId(n) }
}

fn finish(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    let payload = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(sim.current(n), payload, None))
}

// ---------- the rows ----------

/// T-1 runs and T-2 waits for it. T-3 undoes their option, and the one that replaces it
/// makes T-4.
#[test]
fn the_unstarted_rows_of_the_old_option_end_once_the_new_one_has_its_rows() {
    let mut sim = with_default(&[row("r1"), entry_row("r2", &["r1"])], &[row("b1")]);
    sim.start(sim.current(1));

    let decisions = answer_b(&mut sim, "D-1");

    let carried_by = CarriedBy::Tasks {
        tasks: vec![TaskId(4)],
    };
    let by = TransitionCause::RulingReplaced;
    let two_rows = ["task.created"; 2];
    assert_eq!(names(&decisions)[..2], two_rows);
    assert_eq!(
        decisions[2..4],
        [
            EventBody::DecisionCarried(DecisionCarried {
                decision_id: "D-1".into(),
                ruling_no: 2,
                option_id: "B".into(),
                carried_by: carried_by.clone(),
                revert_tasks: vec![TaskId(3)],
                copies: vec![],
            }),
            changed(2, queued(None), replaced("D-1"), by),
        ]
    );
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.task_state(2), replaced("D-1"));
    assert_eq!(sim.task_state(4), queued(None));
    assert_eq!(of_type(&decisions, "attempt.created"), []);
    assert_eq!(sim.state.alerts, []);

    let ruling = |ruling_no, option_id: &str, source, carried_by| Ruling {
        ruling_no,
        option_id: option_id.into(),
        draft_no: 1,
        source,
        carried_by: Some(carried_by),
        suspended: false,
    };
    let of_a = CarriedBy::Tasks {
        tasks: vec![TaskId(1), TaskId(2)],
    };
    let default = RulingSource::Default { judgment_id: None };
    let answer = RulingSource::Answer {
        by: Person::User,
        note: Some(words("keep it small")),
    };
    let decision = decision(&sim, "D-1");
    let old = Replaced {
        decision_id: "D-1".into(),
        ruling: ruling(1, "A", default, of_a),
        undone_by: vec![TaskId(3)],
    };
    assert_eq!(decision.replaced, [old]);
    assert_eq!(decision.ruling, Some(ruling(2, "B", answer, carried_by)));
}

/// Ends the run of T-1, or its pull request.
type End = fn(&mut Sim) -> Vec<EventBody>;

fn how_a_row_would_start_again() -> Vec<(&'static str, End)> {
    vec![
        ("a death", |sim| {
            sim.input(death(sim.current(1), Cause::InvalidResult))
        }),
        ("a checkpoint", |sim| {
            sim.input(death(sim.current(1), Cause::Checkpoint))
        }),
        ("its pull request closed", |sim| {
            open_pr(sim, 1, 7, HEAD);
            sim.input(observed(PrObserved {
                state: PrState::Closed,
                ..seen(7, HEAD)
            }))
        }),
        ("a hold on a test", |sim| {
            let check = json!({"kind": "test", "name": "parses"});
            let hold = json!({"reason": "not-reproducible", "check": check});
            let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
            sim.input(result(sim.current(1), payload, None))
        }),
        ("a duplicate", |sim| {
            let hold = json!({"reason": "duplicate", "of_task": "T-9"});
            let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
            sim.input(result(sim.current(1), payload, None))
        }),
    ]
}

/// The new option has the work, so nobody relaunches the row, looks into it or waits for
/// what it names. Only T-10 starts, which undoes the old option.
#[test]
fn a_running_row_of_the_old_option_ends_when_it_would_start_again() {
    for (how, end) in how_a_row_would_start_again() {
        let mut sim = with_default(&[row("r1")], &[]);
        sim.start(sim.current(1));
        sim.input(EventBody::TaskCreated(without_area(9)));
        answer_b(&mut sim, "D-1");
        assert_eq!(sim.task_state(1), TaskState::Running, "{how}");

        let decisions = end(&mut sim);

        assert_eq!(sim.task_state(1), replaced("D-1"), "{how}");
        let started = of_type(&decisions, "attempt.created").len();
        assert_eq!(
            (started, sim.task_state(10)),
            (1, TaskState::Running),
            "{how}"
        );
        let jobs = sim.state.jobs.values();
        let row = |job| sim.state.task_of(job).map(|row| row.task_id.0);
        let mut of_the_row = jobs.filter(|job| row(job) == Some(1));
        assert!(of_the_row.all(|job| job.state != JobState::Active), "{how}");
    }
}

/// Its work lands like any other, and T-2 undoes it after that.
#[test]
fn a_running_row_of_the_old_option_can_still_land_its_work() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    open_pr(&mut sim, 1, 7, HEAD);
    answer_b(&mut sim, "D-1");
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.task_state(2), queued(None));

    sim.input(observed(PrObserved {
        state: PrState::Merged,
        merge_commit_sha: Some("c".repeat(40)),
        ..seen(7, HEAD)
    }));

    assert_eq!(sim.task_state(1), DONE);
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// T-1 is at its cap, and an investigator looks into its deaths.
#[test]
fn a_blocked_row_of_the_old_option_ends_with_its_investigator() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    default_a(&mut sim, "D-1", &[row("r1")], &[]);
    reach_the_cap(&mut sim, 1);
    let looks = |sim: &Sim| {
        investigators(sim)
            .into_iter()
            .map(|(.., state)| state)
            .collect()
    };
    let at_work: Vec<JobState> = looks(&sim);
    assert_eq!(at_work, [JobState::Active]);

    answer_b(&mut sim, "D-1");

    assert_eq!(sim.task_state(1), replaced("D-1"));
    let after: Vec<JobState> = looks(&sim);
    assert_eq!(after, [JobState::Cancelled]);
    let relaunch_cap = alerts_of(&sim, AlertKind::RelaunchCap);
    assert_eq!(relaunch_cap, []);
}

/// T-1 needed D-1 and ran with its default. T-2 needs it too and never ran. T-4 undoes the
/// old option.
#[test]
fn a_row_that_ran_with_the_old_option_ends_and_one_that_waited_follows_the_new_one() {
    let mut sim = Sim::ready();
    let needs = |n, deps| {
        EventBody::TaskCreated(TaskCreated {
            needs: vec!["D-1".into()],
            deps,
            ..without_area(n)
        })
    };
    sim.input(needs(1, vec![]));
    sim.input(EventBody::TaskCreated(without_area(3)));
    sim.input(needs(2, vec![done(3)]));
    default_a(&mut sim, "D-1", &[], &[]);
    sim.start(sim.current(1));
    answer_b(&mut sim, "D-1");

    sim.input(death(sim.current(1), Cause::InvalidResult));
    for n in [3, 4] {
        assert_eq!(sim.task_state(2), queued(None));
        sim.start(sim.current(n));
        finish(&mut sim, n);
    }

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert_eq!(sim.task_state(2), TaskState::Running);
    let ran_with = |n| sim.state.tasks[&TaskId(n)].ran_with.clone();
    assert_eq!(ran_with(1), [ruling_ref("D-1", 1)]);
    assert_eq!(ran_with(2), [ruling_ref("D-1", 2)]);
}

/// The follow-ups of a row belong to its option, whatever they say. Their text can be
/// about something else, so a person hears of each.
#[test]
fn a_follow_up_of_the_old_option_is_dropped_and_the_driver_is_told() {
    let mut sim = with_default(&[row("r1")], &[]);
    let at = sim.current(1);
    sim.start(at);
    answer_b(&mut sim, "D-1");
    let follow_up = |name: &str| {
        json!({"name": name, "text": "A bug in the parser.",
            "footprint": {"files": [], "area": ""}, "deps": [], "required_tags": []})
    };
    let payload = worker_payload(
        &json!({"outcome": "finish", "follow_ups": [follow_up("one"), follow_up("see `two`")]}),
    );

    sim.input(result(at, payload, None));

    assert_eq!(sim.task_state(1), DONE);
    assert_eq!(sim.task_state(3), replaced("D-1"));
    assert_eq!(sim.task_state(4), replaced("D-1"));
    let told = |n: u64, title: &str| {
        format!(
            "T-1 asked for T-{n}, {title}, while it worked on option \"A\" of D-1, which another \
             option replaced. So the core dropped T-{n}, and it cannot tell whether T-{n} is about \
             something else. If it still matters, add it again: {ADD_A_TASK}"
        )
    };
    let expected = [
        (on(3), told(3, "\"one\"")),
        (on(4), told(4, "\"see \\u{60}two\\u{60}\"")),
    ];
    assert_eq!(alerts_of(&sim, AlertKind::FollowUpsDropped), expected);
    sim.wait(Span::hours(2));
    assert_eq!(alerts_of(&sim, AlertKind::FollowUpsDropped), expected);
}

/// T-1 is a follow-up of work that has nothing to do with D-1. It needed D-1 and ran with
/// its default, so what it is for is known.
#[test]
fn a_follow_up_that_only_ran_with_the_old_option_is_dropped_with_no_alert() {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        source: TaskSource::FollowUp { parent: TaskId(9) },
        ..without_area(1)
    }));
    default_a(&mut sim, "D-1", &[], &[]);
    sim.start(sim.current(1));
    answer_b(&mut sim, "D-1");

    sim.input(death(sim.current(1), Cause::InvalidResult));

    assert_eq!(sim.task_state(1), replaced("D-1"));
    assert_eq!(sim.state.alerts, []);
}

/// Draft 2 leads D-1 from the default A to the default B. The state is that of a default
/// which a person steered: no command does that to a default yet, and the gate does not
/// follow such a draft.
fn default_b(sim: &mut Sim, a: &[Value], b: &[Value]) {
    let decision = sim.state.decisions.get_mut(&"D-1".into()).unwrap();
    decision.state = DecisionState::Open;
    decision.drafts_ordered = 2;
    let options = [option_with_rows("B", b), option_with_rows("A", a)];
    sim.input(drafted("D-1", 2, &options));
    sim.input(defaulted("D-1", 2, "B"));
}

/// D-1 goes from A to B and back to A. T-1 ran for the first A, and T-2 undoes it. T-3 was
/// for B and never ran, so nothing undoes that. T-4 is for the second A.
#[test]
fn an_option_that_comes_back_gets_rows_of_its_own() {
    let (a, b) = ([row("r1")], [row("b1")]);
    let mut sim = with_default(&a, &b);
    default_b(&mut sim, &a, &b);
    assert_eq!(sim.task_state(3), queued(None));

    sim.input(answered("D-1", 1, "A", Person::User));

    let of_d1 = decision(&sim, "D-1");
    let old = of_d1.replaced.iter().map(|old| {
        let ruling = (old.ruling.ruling_no, old.ruling.option_id.0.as_str());
        (ruling, old.undone_by.clone())
    });
    assert_eq!(
        old.collect::<Vec<_>>(),
        [((1, "A"), vec![TaskId(2)]), ((2, "B"), vec![])]
    );
    assert_eq!(of_d1.ruling.as_ref().unwrap().ruling_no, 3);
    assert_eq!(sim.task_state(3), replaced("D-1"));
    let rulings = &sim.state.tasks[&TaskId(4)].rulings;
    assert_eq!(*rulings, [ruling_ref("D-1", 3)]);

    sim.input(death(sim.current(1), Cause::InvalidResult));
    assert_eq!(sim.task_state(1), replaced("D-1"));
    sim.start(sim.current(2));
    finish(&mut sim, 2);
    sim.input(death(sim.current(4), Cause::InvalidResult));
    assert!(!sim.task_state(4).is_terminal());
}

/// The rows of a ruling stay old when the decision closes with no option.
#[test]
fn a_row_of_the_old_option_stays_old_when_its_decision_closes() {
    let mut sim = with_default(&[row("r1")], &[]);
    default_b(&mut sim, &[], &[]);
    sim.input(closed("D-1", ClosedAs::RulingReplaced));

    sim.input(death(sim.current(1), Cause::InvalidResult));

    assert_eq!(sim.task_state(1), replaced("D-1"));
}

// ---------- repairs and redesigns ----------

/// Makes D-9 with the default A, for which T-1 was, and replaces it. T-1 is there
/// already, so its field says so.
fn replace_the_option_of_t1(sim: &mut Sim) {
    default_a(sim, "D-9", &[], &[row("b1")]);
    let task = sim.state.tasks.get_mut(&TaskId(1)).unwrap();
    task.rulings.push(ruling_ref("D-9", 1));
    answer_b(sim, "D-9");
}

fn close_requested(decisions: &[EventBody]) -> Vec<EventBody> {
    of_type(decisions, "pr.close_requested")
}

fn close_of(reason: CloseReason, head: &str) -> EventBody {
    EventBody::PrCloseRequested(PrClose {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: head.into(),
        reason,
    })
}

/// Pull request 7 is red after its rounds, and an investigator says that no repair helps.
/// The new option has the work, so nobody is asked.
#[test]
fn the_repairs_of_an_old_row_go_on_and_no_redesign_follows_them() {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    replace_the_option_of_t1(&mut sim);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));

    let decisions = investigated(&mut sim, &redesign(), &sha(4));

    assert_eq!(of_type(&decisions, "decision.raised"), []);
    assert_eq!(sim.task_state(1), replaced("D-9"));
    assert_eq!(
        close_requested(&decisions),
        [close_of(CloseReason::Dropped, &sha(4))]
    );
    let pr_closed = DropReason::PrClosed;
    assert_eq!(sim.task_state(5), TaskState::Dropped { reason: pr_closed });
}

/// A round of an old row is a row like any other: its death gives it another run.
#[test]
fn a_repair_of_an_old_row_starts_again() {
    let mut sim = landing_on(&["ci", "review"]);
    show_red(&mut sim, HEAD);
    replace_the_option_of_t1(&mut sim);
    let round = fix_round(&sim).unwrap();
    let ruled = [ruling_ref("D-9", 1)];
    let task = sim.state.tasks.get_mut(&TaskId(2)).unwrap();
    task.ran_with = ruled.to_vec();
    sim.start(round);

    sim.input(death(round, Cause::InvalidResult));

    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// T-1 waits for the redesign D-1, which has a draft of the driver's.
fn waits_for_a_redesign() -> Sim {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    investigated(&mut sim, &redesign(), &sha(4));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    sim
}

#[test]
fn a_redesign_of_an_old_row_closes_as_its_ruling_was_replaced() {
    let mut sim = waits_for_a_redesign();

    default_a(&mut sim, "D-9", &[], &[row("b1")]);
    let task = sim.state.tasks.get_mut(&TaskId(1)).unwrap();
    task.rulings.push(ruling_ref("D-9", 1));
    let decisions = answer_b(&mut sim, "D-9");

    assert_eq!(sim.task_state(1), replaced("D-9"));
    assert_eq!(
        of_type(&decisions, "decision.closed"),
        [closed("D-1", ClosedAs::RulingReplaced)]
    );
    assert_eq!(
        close_requested(&decisions),
        [close_of(CloseReason::Dropped, &sha(4))]
    );
}

/// The redesign is the user's, so it stays open. Nobody answered it, and the alert on a
/// push must not say so.
#[test]
fn a_push_on_an_old_row_is_not_put_down_to_an_answer_of_its_redesign() {
    let mut sim = waits_for_a_redesign();
    let mark = marked("D-1", "it sets the API", Person::User);
    sim.input(EventBody::DecisionMarkedFundamental(mark));
    show_red(&mut sim, &sha(6));
    assert_eq!(alerts_of(&sim, AlertKind::PrPushed).len(), 1);

    replace_the_option_of_t1(&mut sim);

    assert_eq!(sim.task_state(1), replaced("D-9"));
    assert_eq!(decision(&sim, "D-1").state, DecisionState::Open);
    assert_eq!(alerts_of(&sim, AlertKind::PrPushed), []);
}

// ---------- unstick ----------

/// What a person reads of T-1 in place of `core task unstick`.
fn no_new_run(id: &str) -> String {
    format!(
        "T-1 worked for option \"A\" of {id}, which another option replaced, so no new run of it \
         starts. Close acme/widgets#7 on GitHub, and the core then drops T-1"
    )
}

/// T-1 worked for the default A of D-1: as its row, or because it needs D-1. Its pull
/// request 7 has a check that somebody stopped, so it waits for a person.
fn stuck_rows() -> [Sim; 2] {
    let of_the_option = with_default(&[row("r1")], &[]);
    let mut that_needs_it = with_default(&[], &[]);
    that_needs_it.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..without_area(1)
    }));
    [of_the_option, that_needs_it].map(|mut sim| {
        open_pr(&mut sim, 1, 7, HEAD);
        sim.input(observed(observation(HEAD, STOPPED)));
        assert_eq!(admitted(&sim.state, &unstick(1, "again")), Ok(()));
        sim
    })
}

/// A new run of T-1 would go on with the old option, or be told the new one while it
/// does. The way out that the refusal names does end the task.
#[test]
fn no_unstick_starts_an_old_row_again() {
    for mut sim in stuck_rows() {
        answer_b(&mut sim, "D-1");

        assert_eq!(why_not(&sim, &unstick(1, "again")), no_new_run("D-1"));
        let decisions = sim.input(unstick(1, "again"));
        assert_eq!(decisions, []);
        assert_eq!(sim.state.tasks[&TaskId(1)].ran_with, [ruling_ref("D-1", 1)]);
        assert_eq!(sim.task_state(1), TaskState::Running);

        sim.input(observed(PrObserved {
            state: PrState::Closed,
            ..observation(HEAD, STOPPED)
        }));
        assert_eq!(sim.task_state(1), replaced("D-1"));
    }
}

/// A person gave the command under a hard STOP, and the option was replaced before its end.
#[test]
fn an_unstick_that_waits_ends_when_the_option_of_its_row_is_replaced() {
    for mut sim in stuck_rows() {
        sim.input(stop(StopScope::Hard));
        sim.input(unstick(1, "again"));
        assert!(sim.state.tasks[&TaskId(1)].unstick.is_some());

        let decisions = answer_b(&mut sim, "D-1");

        let cancelled = EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
            task_id: TaskId(1),
            reason: no_new_run("D-1"),
        });
        assert_eq!(of_type(&decisions, "task.unstick_cancelled"), [cancelled]);
        let after = sim.input(EventBody::StopCleared(StopCleared {
            scope: StopScope::Hard,
        }));
        assert_eq!(of_type(&after, "attempt.created"), []);
    }
}

fn armed_and_held() -> Sim {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let held = |sim: &mut Sim| {
        sim.input(observed(PrObserved {
            auto_merge: true,
            merge_state: MergeState::Blocked,
            observed_at: sim.clock,
            ..observation(HEAD, Some(Conclusion::Success))
        }))
    };
    held(&mut sim);
    sim.wait(knobs::BLOCKED_WAIT);
    held(&mut sim);
    sim
}

fn without_a_verdict() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    sim.input(green(HEAD));
    for _ in 0..2 {
        let review = start_review(&mut sim, head(7, HEAD));
        for attempt in 1..=3 {
            let run = at(review.job_id.0, attempt);
            sim.start(run);
            sim.input(death(run, Cause::BudgetExceeded));
        }
        sim.wait(knobs::TASKLESS_RETRY);
    }
    sim
}

fn shown(mut seen: PrObserved, change: impl FnOnce(&mut PrObserved)) -> Sim {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    change(&mut seen);
    sim.input(observed(seen));
    sim
}

/// The alert was there before the option of T-1 was replaced, and named the command.
#[test]
fn no_alert_on_the_pull_request_of_an_old_row_names_unstick() {
    let merged = |seen: &mut PrObserved| {
        seen.state = PrState::Merged;
        seen.base = "release".into();
        seen.merge_commit_sha = Some("d".repeat(40));
    };
    let ends_by_a_drop = "T-1 worked for option \"A\" of D-9, which another option replaced, so \
                          no new run of it starts. `core task drop T-1 --reason <text>` ends it";
    let scenes = [
        (
            AlertKind::PrRed,
            shown(observation(HEAD, STOPPED), |_| {}),
            no_new_run("D-9"),
        ),
        (
            AlertKind::PrRefused,
            shown(observation(HEAD2, Some(Conclusion::Success)), |_| {}),
            no_new_run("D-9"),
        ),
        (AlertKind::PrNotQueued, armed_and_held(), no_new_run("D-9")),
        (
            AlertKind::PrUnjudged,
            without_a_verdict(),
            no_new_run("D-9"),
        ),
        (
            AlertKind::PrMergedElsewhere,
            shown(seen(7, HEAD), merged),
            ends_by_a_drop.to_owned(),
        ),
    ];
    for (kind, mut sim, way_out) in scenes {
        let told = |sim: &Sim| {
            let mut alerts = alerts_of(sim, kind);
            assert_eq!(alerts.len(), 1, "{kind:?}");
            alerts.remove(0).1
        };
        let command = "`core task unstick T-1 --surgery <S-n> --reason <text>`";
        assert!(told(&sim).contains(command), "{}", told(&sim));

        replace_the_option_of_t1(&mut sim);

        let after = told(&sim);
        assert!(!after.contains("unstick"), "{after}");
        assert!(after.ends_with(&format!(". {way_out}")), "{after}");
        assert_eq!(sim.task_state(1), TaskState::Running);
    }
}

/// Somebody merged the work into another branch, and only the drop is left.
#[test]
fn an_old_row_that_was_merged_elsewhere_can_be_dropped() {
    let mut sim = shown(seen(7, HEAD), |seen| {
        seen.state = PrState::Merged;
        seen.base = "release".into();
        seen.merge_commit_sha = Some("d".repeat(40));
    });
    replace_the_option_of_t1(&mut sim);

    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "it belongs on the release branch".into(),
    }));

    let reason = DropReason::User;
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
    assert_eq!(alerts_of(&sim, AlertKind::PrMergedElsewhere), []);
}

/// GitHub does not say which files pull request 7 changes, and T-2 waits for them.
#[test]
fn the_alert_on_unknown_files_says_what_a_close_does_to_an_old_row() {
    let mut sim = shown(observation(HEAD, None), |seen| seen.changed_files = None);
    sim.input(EventBody::TaskCreated(without_area(2)));
    replace_the_option_of_t1(&mut sim);

    sim.wait(knobs::FILES_UNKNOWN_ALERT);

    let [(_, told)] = &alerts_of(&sim, AlertKind::PrFilesUnknown)[..] else {
        panic!("one alert");
    };
    let close = " A close lets the others go on. After a close on GitHub the core drops T-1. If ";
    assert!(told.contains(close), "{told}");
}

/// GitHub refused `refusals` times in `failing_s` to open the pull request of T-1.
fn does_not_open(at: AttemptRef, refusals: u32, failing_s: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at,
        },
        refusals,
        failing_s,
        reason: "GitHub answered 422: Validation Failed".into(),
    })
}

fn opened(n: u64, number: u64) -> EventBody {
    EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: REPO.into(),
        number,
        head_sha: HEAD.into(),
    })
}

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "not needed".into(),
    })
}

/// T-1 finished for the old option, and the core cannot open its pull request at first. T-2
/// waits for the end of T-1.
fn t1_waits_for_its_pull_request() -> (Sim, AttemptRef) {
    let (mut sim, run) = Sim::running();
    sim.input(EventBody::TaskCreated(TaskCreated {
        deps: vec![Edge {
            task_id: TaskId(1),
            until: Until::Ended,
        }],
        ..without_area(2)
    }));
    sim.input(finish_with_branch(run, HEAD));
    sim.input(does_not_open(run, 5, 900));
    assert_eq!(admitted(&sim.state, &unstick(1, "again")), Ok(()));
    replace_the_option_of_t1(&mut sim);
    (sim, run)
}

const WORKED_FOR_A: &str = "T-1 worked for option \"A\" of D-9, which another option replaced, so \
                            no new run of it starts. ";

/// The work is on the integration branch already, so GitHub never takes the pull request.
/// No close can end T-1, and no retry helps.
#[test]
fn an_old_row_whose_pull_request_never_opens_ends_with_a_drop() {
    let (mut sim, run) = t1_waits_for_its_pull_request();

    sim.input(does_not_open(run, 10, 900));

    let way_out = format!("{WORKED_FOR_A}`core task drop T-1 --reason <text>` ends it");
    assert_eq!(why_not(&sim, &unstick(1, "again")), way_out);
    let failing = alerts_of(&sim, AlertKind::EffectFailing);
    let [(_, told)] = &failing[..] else {
        panic!("{failing:?}");
    };
    let told = told.split_once("tries it again): ").unwrap().1;
    let refused = "GitHub answered 422: Validation Failed";
    assert_eq!(told, format!("{refused}. {way_out}"));
    assert_eq!(sim.task_state(2), queued(None));

    assert_eq!(admitted(&sim.state, &drop_task(1)), Ok(()));
    sim.input(drop_task(1));

    let dropped = TaskState::Dropped {
        reason: DropReason::User,
    };
    assert_eq!(sim.task_state(1), dropped);
    assert_eq!(sim.task_state(2), TaskState::Running);

    // Somebody retries all the same, and GitHub takes it now.
    let late = sim.input(opened(1, 7));
    let closes = [close_of(CloseReason::Dropped, HEAD)];
    assert_eq!(close_requested(&late), closes);
    let failing = alerts_of(&sim, AlertKind::EffectFailing);
    assert!(
        failing.iter().all(|(_, told)| !told.contains("T-1 worked")),
        "{failing:?}"
    );
}

/// Until the core gives up, it can still open the pull request, and no command ends T-1.
#[test]
fn an_old_row_whose_pull_request_opens_late_ends_with_its_close() {
    let (mut sim, _) = t1_waits_for_its_pull_request();

    let wait = "The core still opens its pull request. Wait until `core status` shows that one, \
                and close it on GitHub: the core then drops T-1. If the core gives it up, `core \
                task drop T-1 --reason <text>` ends T-1";
    let told = why_not(&sim, &unstick(1, "again"));
    assert_eq!(told, format!("{WORKED_FOR_A}{wait}"));
    let told = why_not(&sim, &drop_task(1));
    let not_yet = "T-1 cannot be dropped yet. ";
    assert_eq!(told, format!("{not_yet}{WORKED_FOR_A}{wait}"));

    sim.input(opened(1, 7));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(observed(PrObserved {
        state: PrState::Closed,
        ..observation(HEAD, STOPPED)
    }));

    assert_eq!(sim.task_state(1), replaced("D-9"));
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// The core takes no drop while a run works, so no alert names one. A person started this
/// run before the option was replaced.
#[test]
fn the_alert_on_a_pull_request_that_does_not_open_names_no_drop_during_a_run() {
    let (mut sim, run) = Sim::running();
    sim.input(finish_with_branch(run, HEAD));
    sim.input(does_not_open(run, 10, 900));
    sim.input(unstick(1, "again"));
    sim.start(sim.current(1));

    replace_the_option_of_t1(&mut sim);

    let told = why_not(&sim, &drop_task(1));
    assert_eq!(told, "T-1 has a live attempt: wait for the end of its run");
    let failing = alerts_of(&sim, AlertKind::EffectFailing);
    let [(_, told)] = &failing[..] else {
        panic!("{failing:?}");
    };
    let reason = ": GitHub answered 422: Validation Failed";
    assert!(told.ends_with(reason), "{told}");
}

/// Pull request 7 was deleted, or the token of the core no longer shows it. No close on
/// GitHub can end T-1 then. The alert goes on after the end of T-1, and names no drop.
#[test]
fn an_old_row_whose_pull_request_github_does_not_show_ends_with_a_drop() {
    let gone = "Could not resolve to a PullRequest with the number of 7";
    let mut sim = shown(observation(HEAD, STOPPED), |_| {});
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: format!("{gone}."),
    }));

    replace_the_option_of_t1(&mut sim);

    let way_out = format!("{WORKED_FOR_A}`core task drop T-1 --reason <text>` ends it");
    assert_eq!(why_not(&sim, &unstick(1, "again")), way_out);
    let unreadable = |told| [(Subject::Pr { pr: pr(7) }, told)];
    assert_eq!(
        alerts_of(&sim, AlertKind::PrUnreadable),
        unreadable(format!("{gone}. {way_out}"))
    );

    assert_eq!(admitted(&sim.state, &drop_task(1)), Ok(()));
    let decisions = sim.input(drop_task(1));

    let reason = DropReason::User;
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
    let closes = [close_of(CloseReason::Dropped, HEAD)];
    assert_eq!(close_requested(&decisions), closes);
    assert_eq!(
        alerts_of(&sim, AlertKind::PrUnreadable),
        unreadable(format!("{gone}."))
    );
}

/// The close ends an old row. Any other one would launch again.
#[test]
fn the_refusal_of_a_drop_says_what_a_close_does_to_an_old_row() {
    let [mut sim, _] = stuck_rows();
    answer_b(&mut sim, "D-1");

    let told = why_not(
        &sim,
        &EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "not needed".into(),
        }),
    );

    let why = "T-1 is running, with the open pull request acme/widgets#7: a running task is dropped \
               only when a review of the current head of its pull request failed and none has given \
               a verdict on that head. ";
    assert_eq!(told, format!("{why}{}", no_new_run("D-1")));
}

/// T-1 lost pull request 7 by a close and runs again. Then somebody opened that one again,
/// and nothing links it. It would stay open with the work of the old option. The person who
/// did that reads what became of it.
#[test]
fn the_end_of_an_old_row_also_closes_a_pull_request_that_was_opened_again() {
    let pushed = "d".repeat(40);
    let of_a_person = format!(
        "no run of T-1 or of its repairs reported {pushed}, so it can be the work of a person"
    );
    let again = "somebody opened this pull request again after a close";
    for (head, why) in [(HEAD, again), (pushed.as_str(), of_a_person.as_str())] {
        let [mut sim, _] = stuck_rows();
        for (state, head) in [(PrState::Closed, HEAD), (PrState::Open, head)] {
            sim.input(observed(PrObserved {
                state,
                ..observation(head, STOPPED)
            }));
        }
        let again = sim.current(1);
        sim.start(again);
        assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
        answer_b(&mut sim, "D-1");

        let decisions = sim.input(death(again, Cause::InvalidResult));

        assert_eq!(sim.task_state(1), replaced("D-1"));
        let closes = [close_of(CloseReason::Dropped, head)];
        assert_eq!(close_requested(&decisions), closes);
        let subject = Subject::Pr { pr: pr(7) };
        let told = format!(
            "{why}. The core closes the pull request, because T-1 worked for option \"A\" of D-1, \
             which another option replaced. The branch task/T-1 stays. Once the pull request is \
             closed, you can open it again on GitHub, and the core leaves it open"
        );
        assert_eq!(alerts_of(&sim, AlertKind::PrClosed), [(subject, told)]);
    }
}

/// No option was replaced. Somebody wants pull request 7, and T-1 no longer has to do with it.
#[test]
fn a_pull_request_that_was_opened_again_stays_open_when_a_task_of_no_old_option_ends() {
    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-9"}});
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let as_duplicate = TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(9) },
    };
    let as_question = TaskState::Done {
        finished_by: Some(TaskId(10)),
    };
    for (payload, end) in [(duplicate, as_duplicate), (asks, as_question)] {
        let mut sim = shown(seen(7, HEAD), |_| {});
        sim.input(EventBody::TaskCreated(without_area(9)));
        for state in [PrState::Closed, PrState::Open] {
            sim.input(observed(PrObserved {
                state,
                ..seen(7, HEAD)
            }));
        }
        let again = sim.current(1);
        sim.start(again);
        assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);

        let decisions = sim.input(result(again, worker_payload(&payload), None));

        assert_eq!(sim.task_state(1), end);
        assert_eq!(close_requested(&decisions), []);
        assert_eq!(alerts_of(&sim, AlertKind::PrClosed), []);
    }
}

/// Nobody but the core worked on pull request 7, so its close is no news.
#[test]
fn no_alert_tells_of_a_closed_pull_request_with_the_head_of_a_run() {
    let [mut sim, _] = stuck_rows();
    sim.input(unstick(1, "again"));
    answer_b(&mut sim, "D-1");

    let decisions = sim.input(death(sim.current(1), Cause::HostLost));

    assert_eq!(sim.task_state(1), replaced("D-1"));
    let closes = [close_of(CloseReason::Dropped, HEAD)];
    assert_eq!(close_requested(&decisions), closes);
    assert_eq!(alerts_of(&sim, AlertKind::PrClosed), []);
}

// ---------- the edges ----------

/// T-1 is done, T-2 runs and T-3 waits, all of the old option. T-11 to T-13 wait for one
/// each. T-14 undoes the old option, and the new one makes T-15 and T-16.
#[test]
fn an_edge_to_an_old_row_moves_to_every_row_of_the_new_option_whatever_its_state() {
    let a = [row("r1"), row("r2"), entry_row("r3", &["r2"])];
    let mut sim = with_default(&a, &[row("b1"), row("b2")]);
    sim.start(sim.current(1));
    sim.start(sim.current(2));
    finish(&mut sim, 1);
    sim.input(EventBody::TaskCreated(without_area(10)));
    sim.input(waiting_for(11, vec![done(1), done(10)]));
    sim.input(waiting_for(12, vec![done(2)]));
    sim.input(waiting_for(13, vec![done(3)]));

    let decisions = answer_b(&mut sim, "D-1");

    let by = DepCause::RulingReplaced;
    assert_eq!(
        of_type(&decisions, "task.dep_changed"),
        [
            moved(11, 1, &[15, 16], by),
            moved(12, 2, &[15, 16], by),
            moved(13, 3, &[15, 16], by),
        ]
    );
    let until = Until::Done;
    assert_eq!(edges_of(&sim, 11), [(10, until), (15, until), (16, until)]);
    assert_eq!(alerts_of(&sim, AlertKind::DepDropped), []);
}

/// A task that comes later can name an old row too.
#[test]
fn a_new_edge_to_an_old_row_moves_at_once() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    sim.start(sim.current(1));
    finish(&mut sim, 1);
    answer_b(&mut sim, "D-1");

    sim.input(waiting_for(9, vec![done(1)]));

    assert_eq!(edges_of(&sim, 9), [(3, Until::Done)]);
}

/// The new option makes nothing, so no task does the work of T-1, though it is done.
#[test]
fn an_edge_with_no_row_of_the_new_option_is_lost_also_when_the_old_row_is_done() {
    let mut sim = with_default(&[row("r1"), row("r2")], &[]);
    sim.start(sim.current(1));
    sim.start(sim.current(2));
    finish(&mut sim, 1);
    sim.input(waiting_for(8, vec![done(2)]));
    answer_b(&mut sim, "D-1");

    sim.input(waiting_for(19, vec![done(1)]));

    let told = |n: u64| {
        format!(
            "T-{n} was for option \"A\" of D-1, which another option replaced, and no task does \
             its work"
        )
    };
    let lost = alerts_of(&sim, AlertKind::DepDropped);
    assert_eq!(lost, [(on(8), told(2)), (on(19), told(1))]);
    assert_eq!(sim.task_state(19), queued(None));

    sim.input(EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(19),
        dep: TaskId(1),
        to: vec![],
        cause: DepCause::Removed,
    }));

    assert_eq!(sim.task_state(19), TaskState::Running);
}

/// It waits for the end of the row, and not for its work.
#[test]
fn an_ended_edge_to_an_old_row_stays_and_is_met_when_the_row_ends() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    sim.start(sim.current(1));
    sim.input(waiting_for(9, vec![ended(1)]));

    answer_b(&mut sim, "D-1");

    assert_eq!(edges_of(&sim, 9), [(1, Until::Ended)]);
    assert_eq!(sim.task_state(9), queued(None));
    assert_eq!(alerts_of(&sim, AlertKind::DepDropped), []);
    finish(&mut sim, 1);
    assert_eq!(sim.task_state(9), TaskState::Running);
}

/// T-1 went on in T-2, which inherited its option. So the edge moves twice.
#[test]
fn an_edge_follows_the_work_of_an_old_row_first_and_then_the_new_option() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    let at = sim.current(1);
    sim.start(at);
    let payload =
        worker_payload(&json!({"outcome": "finish-needs-decision", "needs_decision": "q1"}));
    sim.input(result(at, payload, None));
    assert_eq!(sim.task_state(2), queued(None));
    answer_b(&mut sim, "D-1");

    let decisions = sim.input(waiting_for(9, vec![done(1)]));

    assert_eq!(
        of_type(&decisions, "task.dep_changed"),
        [
            moved(9, 1, &[2], DepCause::FinishedBy),
            moved(9, 2, &[4], DepCause::RulingReplaced),
        ]
    );
}

/// The row of the new option waits for T-9 itself, so neither would ever start.
#[test]
fn an_edge_that_would_close_a_cycle_with_the_new_option_is_removed() {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(without_area(1)));
    sim.start(sim.current(1));
    let b = [entry_row("b1", &["T-9"])];
    default_a(&mut sim, "D-1", &[entry_row("r1", &["T-1"])], &b);
    sim.input(waiting_for(9, vec![done(2)]));

    let decisions = answer_b(&mut sim, "D-1");

    assert_eq!(
        of_type(&decisions, "task.dep_changed"),
        [moved(9, 2, &[], DepCause::Cycle)]
    );
}

/// T-3 was for D-1 and for D-2, and both have another option now. T-6 is for the one of D-1
/// and T-8 for the one of D-2.
#[test]
fn an_edge_to_a_row_of_two_old_options_moves_to_the_rows_of_both() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    default_a(&mut sim, "D-2", &[row("r2")], &[row("b2")]);
    let of_both = TaskCreated {
        rulings: vec![ruling_ref("D-1", 1), ruling_ref("D-2", 1)],
        deps: vec![done(1)],
        ..without_area(3)
    };
    sim.input(EventBody::TaskCreated(of_both));
    sim.input(waiting_for(4, vec![done(3)]));

    answer_b(&mut sim, "D-1");
    assert_eq!(edges_of(&sim, 4), [(6, Until::Done)]);
    answer_b(&mut sim, "D-2");
    sim.input(waiting_for(9, vec![done(3)]));

    assert_eq!(edges_of(&sim, 9), [(6, Until::Done), (8, Until::Done)]);
}

// ---------- the holds ----------

/// The page of D-2, with each line as the core has it.
fn page(sim: &Sim) -> String {
    let reader = Reader {
        person: Person::Driver,
        defaults_apply: false,
        time: |at| at.0.to_string(),
    };
    let page = sim.state.decision_page(&"D-2".into(), reader);
    format!("{:?}", page.unwrap())
}

/// D-2 is open, with a draft that no judge has seen, and a person put it off until T-`n`.
fn hold_until(sim: &mut Sim, n: u64) {
    sim.input(from_nobody("D-2"));
    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted("D-2", 1, &options));
    sim.input(defer(n));
    assert_eq!(decision(sim, "D-2").state, held_on(n));
}

fn defer(until: u64) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: "D-2".into(),
        until: TaskId(until),
        by: Person::Driver,
    })
}

fn held_on(n: u64) -> DecisionState {
    DecisionState::Held { until: TaskId(n) }
}

/// What the replacement did to the hold of D-2 on T-1, which runs.
fn hold_after_a_replacement(b: &[Value]) -> (Sim, Vec<EventBody>) {
    let mut sim = with_default(&[row("r1")], b);
    sim.start(sim.current(1));
    hold_until(&mut sim, 1);
    let mut decisions = answer_b(&mut sim, "D-1");
    decisions.retain(|event| matches!(event.type_name(), "decision.held" | "decision.released"));
    (sim, decisions)
}

#[test]
fn a_hold_on_an_old_row_goes_on_with_the_one_row_of_the_new_option() {
    let (sim, decisions) = hold_after_a_replacement(&[row("b1")]);

    let moved = EventBody::DecisionHeld(DecisionHeld {
        decision_id: "D-2".into(),
        until: TaskId(3),
        cause: HoldCause::TriggerMoved,
    });
    assert_eq!(decisions, [moved]);
    assert_eq!(decision(&sim, "D-2").state, held_on(3));
}

/// No single task has the work of T-1, so nothing can say when to go on. No draft is
/// ordered, because nothing new is known.
#[test]
fn a_hold_on_an_old_row_ends_when_the_new_option_has_no_row_or_several() {
    for b in [vec![], vec![row("b1"), row("b2")]] {
        let (sim, decisions) = hold_after_a_replacement(&b);

        let outcome = ReleaseOutcome::RulingReplaced;
        let released = EventBody::DecisionReleased(DecisionReleased {
            decision_id: "D-2".into(),
            trigger: TaskId(1),
            outcome,
        });
        assert_eq!(decisions, [released]);
        let decision = decision(&sim, "D-2");
        assert_eq!(decision.state, DecisionState::Open);
        assert_eq!(decision.drafts_ordered, 1);
        let came_of_it = decision.holds[0].released.as_ref().unwrap();
        assert_eq!((came_of_it.outcome, came_of_it.draft_no), (outcome, None));
        let page = page(&sim);
        for told in [
            "D-2 waited for T-1 first. T-1 worked for an option that another one replaced, and no \
             single task has its work now. So D-2 is open again, with no new draft.",
            "T-1 worked for an option that another one replaced, and no single task has its work, \
             so the wait ended",
        ] {
            assert!(page.contains(told), "{page}");
        }
    }
}

/// T-1 waits for D-2 by its new option, so the hold would never end.
#[test]
fn a_hold_ends_when_the_row_of_the_new_option_waits_for_its_decision() {
    let mut sim = Sim::ready();
    let about = TaskCreated {
        needs: vec!["D-2".into()],
        ..without_area(1)
    };
    sim.input(EventBody::TaskCreated(about));
    let b = [entry_row("b1", &["T-1"])];
    default_a(&mut sim, "D-1", &[row("r1")], &b);
    hold_until(&mut sim, 2);

    let decisions = answer_b(&mut sim, "D-1");

    let released = EventBody::DecisionReleased(DecisionReleased {
        decision_id: "D-2".into(),
        trigger: TaskId(2),
        outcome: ReleaseOutcome::Cycle,
    });
    assert_eq!(of_type(&decisions, "decision.released"), [released]);
}

// ---------- what a person and a run read ----------

/// D-2 came up in T-1.
#[test]
fn the_page_of_a_question_says_that_its_task_works_for_an_old_option() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    sim.start(sim.current(1));
    sim.input(raised("D-2"));
    let says = |sim: &Sim, state: &str| {
        let page = page(sim);
        assert!(page.contains(&format!("  T-1 ({state}):")), "{page}");
    };
    says(&sim, "running");

    answer_b(&mut sim, "D-1");

    let old = "for option \\\"A\\\" of D-1, which another option replaced";
    says(&sim, &format!("running {old}"));
    finish(&mut sim, 1);
    says(&sim, &format!("done {old}"));
}

fn why_not(sim: &Sim, command: &EventBody) -> String {
    let Err(Refused(why)) = admitted(&sim.state, command) else {
        panic!("{command:?} is taken");
    };
    why
}

#[test]
fn a_decision_cannot_be_put_off_until_an_old_row() {
    for (b, why) in [
        (
            vec![],
            "T-1 worked for an option that another one replaced, and no single task has its work \
             now, so D-2 cannot wait for it. ",
        ),
        (
            vec![row("b1")],
            "T-3 goes on with the work of T-1. Name that one. ",
        ),
    ] {
        let mut sim = with_default(&[row("r1")], &b);
        sim.start(sim.current(1));
        answer_b(&mut sim, "D-1");
        sim.input(from_nobody("D-2"));
        let options = [option("A", "moderate"), option("B", "easy")];
        sim.input(drafted("D-2", 1, &options));

        let told = why_not(&sim, &defer(1));

        assert!(told.starts_with(why), "{told}");
    }
}

/// The run of T-`n` finds that T-`of` does the same work.
fn names_a_duplicate(sim: &mut Sim, n: u64, of: u64) -> Vec<EventBody> {
    let at = sim.current(n);
    sim.start(at);
    let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
    let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
    sim.input(result(at, payload, None))
}

fn why_refused(decisions: &[EventBody]) -> String {
    let refused = of_type(decisions, "result.refused");
    let [EventBody::ResultRefused(refused)] = &refused[..] else {
        panic!("{refused:?}");
    };
    refused.reason.clone()
}

/// T-3 has the work of T-1 now, and T-2 undid it. If T-1 took it, nobody would do it.
#[test]
fn a_row_of_the_new_option_is_no_duplicate_of_an_old_one() {
    let mut sim = with_default(&[row("r1")], &[row("b1")]);
    sim.start(sim.current(1));
    answer_b(&mut sim, "D-1");
    finish(&mut sim, 1);
    sim.start(sim.current(2));
    finish(&mut sim, 2);

    let decisions = names_a_duplicate(&mut sim, 3, 1);

    assert_eq!(
        why_refused(&decisions),
        "duplicate of T-1, which worked for an option that another one replaced, so its work does \
         not stay"
    );
}

/// A person asked for T-9 and T-10. T-9 left its work to T-1 of the old option, and then a
/// person dropped T-1. Nobody would do T-10 if it ended as one of these.
#[test]
fn no_task_ends_as_a_duplicate_of_work_for_an_old_option() {
    let mut sim = with_default(&[row("r1"), row("r2")], &[]);
    for n in [1, 2] {
        sim.start(sim.current(n));
    }
    for n in [9, 10] {
        sim.input(EventBody::TaskCreated(without_area(n)));
    }
    names_a_duplicate(&mut sim, 9, 1);
    sim.input(death(sim.current(1), Cause::HostLost));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    }));
    let dropped = TaskState::Dropped {
        reason: DropReason::User,
    };
    assert_eq!(sim.task_state(1), dropped);
    answer_b(&mut sim, "D-1");

    let refused = [2, 9].map(|of| why_refused(&names_a_duplicate(&mut sim, 10, of)));

    let gone = [
        "T-2, which worked for an option that another one replaced",
        "T-9, which left its work to a task of an option that another one replaced",
    ];
    let expected = gone.map(|of| format!("duplicate of {of}, so its work does not stay"));
    assert_eq!(refused, expected);
    assert_eq!(sim.task_state(10), TaskState::Running);

    sim.input(from_nobody("D-2"));
    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted("D-2", 1, &options));
    let told = why_not(&sim, &defer(9));
    let why = "T-9 left its work to a task of an option that another one replaced, and no single \
               task has its work now, so D-2 cannot wait for it. ";
    assert!(told.starts_with(why), "{told}");
}

/// T-9 ended as a duplicate of T-1 before the option was replaced, so T-12 is its copy and
/// does the work of both.
#[test]
fn a_task_can_end_as_a_duplicate_of_one_that_was_copied() {
    let mut sim = with_default(&[row("r1")], &[]);
    sim.start(sim.current(1));
    for n in [9, 10] {
        sim.input(EventBody::TaskCreated(without_area(n)));
    }
    names_a_duplicate(&mut sim, 9, 1);
    answer_b(&mut sim, "D-1");
    assert_eq!(sim.state.tasks[&TaskId(12)].copy_of, Some(TaskId(9)));

    names_a_duplicate(&mut sim, 10, 9);

    let of_t9 = DropReason::DuplicateOf { task_id: TaskId(9) };
    assert_eq!(sim.task_state(10), TaskState::Dropped { reason: of_t9 });
    sim.input(waiting_for(13, vec![done(10)]));
    assert_eq!(edges_of(&sim, 13), [(12, Until::Done)]);
}

/// The names in a stored event are for ever.
#[test]
fn a_replaced_ruling_is_stored_as_the_flows_name_it() {
    let dropped = serde_json::to_value(replaced("D-1")).unwrap();
    assert_eq!(
        dropped["reason"],
        json!({"kind": "ruling-replaced", "decision_id": "D-1"})
    );
    let names = [
        serde_json::to_value(TransitionCause::RulingReplaced),
        serde_json::to_value(ReleaseOutcome::RulingReplaced),
        serde_json::to_value(AlertKind::FollowUpsDropped),
    ];
    assert_eq!(
        names.map(Result::unwrap),
        ["ruling-replaced", "ruling-replaced", "follow-ups-dropped"]
    );
}
