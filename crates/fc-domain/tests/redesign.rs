//! Flow 5 §5.3 and flow 2 §6: a task that no repair can save. A decision asks how its
//! work goes on, and the rows of the option take its place.

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::{death_verdict, reach_the_cap, start_investigator};
use common::decisions::*;
use common::drafts::*;
use common::red::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const REDESIGN: TaskState = TaskState::Blocked {
    reason: BlockedReason::Redesign,
};

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

fn dropped(reason: DropReason) -> TaskState {
    TaskState::Dropped { reason }
}

fn drop_row(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

const NONE: [&EventBody; 0] = [];

fn d(sim: &Sim, n: u64) -> &Decision {
    &sim.state.decisions[&DecisionId(format!("D-{n}"))]
}

fn needs(sim: &Sim, n: u64) -> Vec<&str> {
    let needs = sim.state.tasks[&TaskId(n)].needs.iter();
    needs.map(|id| id.0.as_str()).collect()
}

fn deps(sim: &Sim, n: u64) -> Vec<u64> {
    let deps = sim.state.tasks[&TaskId(n)].deps.keys();
    deps.map(|dep| dep.0).collect()
}

fn of_type<'a>(decisions: &'a [EventBody], name: &str) -> Vec<&'a EventBody> {
    let events = decisions.iter();
    events.filter(|event| event.type_name() == name).collect()
}

fn raised_in(decisions: &[EventBody]) -> &DecisionRaised {
    let [EventBody::DecisionRaised(raised)] = of_type(decisions, "decision.raised")[..] else {
        panic!("{:?}", names(decisions));
    };
    raised
}

/// Pull request 7 of T-1 is red after three rounds. The investigator T-5 says that T-1
/// needs a redesign, so D-1 asks. No default applies, as in the core.
fn asks() -> Sim {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    investigated(&mut sim, &redesign(), &sha(4));
    assert_eq!(sim.task_state(1), REDESIGN);
    sim
}

fn asks_with_defaults() -> Sim {
    let mut sim = asks();
    sim.defaults_apply = true;
    sim
}

/// A draft whose option A has these rows. It is the driver's to answer.
fn entry(rows: &[Value]) -> Value {
    let b = full_option("B", "easy", &[row_of("b1", &[])]);
    json!({"entry": entry_of(&[full_option("A", "easy", rows), b])})
}

fn two_rows() -> Value {
    entry(&[row_of("r1", &[]), row_of("r2", &["r1"])])
}

fn answer(id: &str) -> EventBody {
    answered(id, 1, "A", Person::Driver)
}

fn close_request(head: &str) -> EventBody {
    EventBody::PrCloseRequested(close_of(head))
}

fn close_of(head: &str) -> PrClose {
    PrClose {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: head.into(),
        reason: CloseReason::FinishedBy,
    }
}

/// The core read back that pull request 7 is closed, at `head`.
fn is_closed(head: &str) -> EventBody {
    EventBody::PrClosed(PrClosed {
        close: close_of(head),
        merge_commit_sha: None,
    })
}

/// Nothing starts, and nothing changes but the clock.
fn assert_rests(sim: &mut Sim) {
    let made = sim.state.tasks.len();
    let decisions = sim.wait(Span::mins(30));
    let names = names(&decisions);
    for never in ["task.created", "decision.raised", "lander.arm_requested"] {
        assert!(!names.contains(&never), "{names:?}");
    }
    assert_eq!(sim.state.tasks.len(), made);
}

// ---------- the three triggers ----------

#[test]
fn an_investigator_that_says_so_raises_its_question_and_ends_the_repairs_in_one_pass() {
    let mut sim = looks_into();
    sim.defaults_apply = false;

    let decisions = investigated(&mut sim, &redesign(), &sha(4));

    let expected = DecisionRaised {
        decision_id: "D-1".into(),
        source: DecisionSource::Redesign,
        subject: Some(DecisionSubject::Task { task_id: TaskId(1) }),
        repo: REPO.into(),
        question: words(QUESTION),
        context: words(
            "acme/widgets#7, the pull request of T-1, is not ready to merge after 3 fix rounds and \
             1 of 2 investigators. V-1 says that no repair of it helps, and that the task needs \
             another plan. What the last run found that looked into it (V-1):\n\nthe parser reads \
             the length before it is written",
        ),
        options_seen: bounded(vec![]),
        raised_by: None,
        held_until: None,
    };
    let at = decisions
        .iter()
        .position(|event| event.type_name() == "decision.raised");
    let by = TransitionCause::Redesign;
    let ended = dropped(DropReason::Redesign);
    assert_eq!(
        decisions[at.unwrap()..][..3],
        [
            EventBody::DecisionRaised(expected),
            changed(1, TaskState::Running, REDESIGN, by),
            changed(5, TaskState::Running, ended, by),
        ]
    );
    // The drafter starts in the same pass.
    assert!(names(&decisions).contains(&"attempt.created"));
    assert_eq!(needs(&sim, 1), ["D-1"]);
    assert_eq!(alerts(&sim), []);
    draft(&mut sim, "D-1", 1, &two_rows());
    assert_rests(&mut sim);
    show_red(&mut sim, &sha(4));
    assert_eq!(sim.state.tasks.len(), 5);
    assert_eq!(alerts(&sim), []);
    sim.assert_replays();
}

#[test]
fn two_cycles_without_a_merge_ask_how_the_work_goes_on() {
    let mut sim = looks_into();
    sim.defaults_apply = false;

    to_the_end(&mut sim);

    let asked = &d(&sim, 1).asked;
    assert_eq!(asked.source, DecisionSource::Redesign);
    assert_eq!(
        *asked.question,
        "How does the work of T-1 go on? Its pull request cannot merge, and no repair helped."
    );
    assert_eq!(
        *asked.context,
        "acme/widgets#7, the pull request of T-1, is not ready to merge after 7 fix rounds and 2 of \
         2 investigators. What 2 investigators found did not repair it. What the last run found that \
         looked into it (V-2):\n\nthe parser reads the length before it is written"
    );
    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(sim.task_state(10), dropped(DropReason::Redesign));
    assert_eq!(alerts(&sim), []);
    assert_rests(&mut sim);
    sim.assert_replays();
}

#[test]
fn deaths_that_the_task_caused_ask_how_the_work_goes_on() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.defaults_apply = false;
    sim.start_task(1);
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, 13, 2);

    let decisions = sim.input(result(at, verdict, None));

    let raised = raised_in(&decisions);
    assert_eq!(
        *raised.question,
        "How does the work of T-1 go on? The runs that work on it end without a result, again and \
         again."
    );
    assert_eq!(
        *raised.context,
        "The runs of T-1 end without a result. V-1 does not put every one of those ends down to the \
         infrastructure. What the last run found that looked into it (V-1):\n\nthe host went away"
    );
    let reason = BlockedReason::RelaunchCap;
    let capped = TaskState::Blocked { reason };
    let blocked = changed(1, capped, REDESIGN, TransitionCause::Redesign);
    assert!(decisions.contains(&blocked), "{decisions:?}");
    assert_eq!(needs(&sim, 1), ["D-1"]);
    assert_eq!(alerts(&sim), []);
    assert_rests(&mut sim);
    sim.assert_replays();
}

/// The round T-2 of pull request 7 dies until it is blocked, and its investigator puts
/// that down to the task. So the decision is about T-1, and T-2 ends.
#[test]
fn deaths_of_a_round_ask_about_the_task_whose_pull_request_it_repairs() {
    let mut sim = landing_on(&["ci"]);
    sim.defaults_apply = false;
    show_red(&mut sim, HEAD);
    reach_the_cap(&mut sim, 2);
    let at = start_investigator(&mut sim);
    let job = sim.state.tasks[&TaskId(2)].jobs[0].0;
    let verdict = death_verdict(&sim, job, 0);

    let decisions = sim.input(result(at, verdict, None));

    let raised = raised_in(&decisions);
    let subject = Some(DecisionSubject::Task { task_id: TaskId(1) });
    assert_eq!(raised.subject, subject);
    assert_eq!(
        *raised.context,
        "acme/widgets#7, the pull request of T-1, is not ready to merge after 1 of 3 fix rounds. The \
         runs of T-2 end without a result. V-1 does not put every one of those ends down to the \
         infrastructure. What the last run found that looked into it (V-1):\n\nthe host went away"
    );
    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(sim.task_state(2), dropped(DropReason::Redesign));
    assert_eq!(alerts(&sim), []);
    assert_rests(&mut sim);
    sim.assert_replays();
}

/// A run of T-2 can push and die before it says so. That is no reason to wait for a
/// person. A pull request that somebody made a draft is one.
#[test]
fn deaths_of_a_round_ask_whatever_head_it_left_and_not_on_a_draft() {
    let left = sha(9);
    for (head, is_draft, state) in [
        (left.as_str(), false, REDESIGN),
        (HEAD, true, TaskState::Running),
    ] {
        let mut sim = landing_on(&["ci"]);
        show_red(&mut sim, HEAD);
        reach_the_cap(&mut sim, 2);
        let at = start_investigator(&mut sim);
        let job = sim.state.tasks[&TaskId(2)].jobs[0].0;
        let verdict = death_verdict(&sim, job, 0);
        show(&mut sim, head, |shown| {
            shown.checks[0].conclusion = FAILED;
            shown.draft = is_draft;
        });

        sim.input(result(at, verdict, None));

        assert_eq!(sim.task_state(1), state);
    }
}

/// The same while `main` is red: the fault can be there, so the question waits for it.
#[test]
fn deaths_of_a_round_ask_only_once_main_is_green() {
    let mut sim = landing_on(&["ci"]);
    show_red(&mut sim, HEAD);
    reach_the_cap(&mut sim, 2);
    let at = start_investigator(&mut sim);
    let job = sim.state.tasks[&TaskId(2)].jobs[0].0;
    let verdict = death_verdict(&sim, job, 0);
    main_ran(&mut sim, "b1", 1, Conclusion::Failure);

    sim.input(result(at, verdict, None));

    assert_eq!(sim.task_state(1), TaskState::Running);
    let told = way_out(&format!(
        "{HEAD} after 1 of 3 fix rounds: it needs a redesign, because the runs of T-2 die and V-1 \
         does not put every one of them down to the infrastructure, and the core does not ask for \
         one now: ci fails on main as well, so the fault can be there. The core goes on once it \
         passes there. `core judgment show V-1` prints what the last investigator found"
    ));
    assert_eq!(alert_on_the_pr(&sim).unwrap().detail, told);

    main_ran(&mut sim, "b2", 2, Conclusion::Success);

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(alert_on_the_pr(&sim), None);
}

/// F2-J132: the core asks these, and no run of the work.
#[test]
fn a_redesign_takes_none_of_the_questions_of_the_work() {
    let sim = asks();

    let row = &sim.state.tasks[&TaskId(1)];
    assert_eq!(sim.state.questions_left(row), 10);
}

// ---------- the answer ----------

#[test]
fn the_rows_of_the_option_take_the_place_of_the_task_and_its_pull_request_is_closed() {
    let mut sim = asks();
    let waits = TaskCreated {
        deps: vec![Edge::done(TaskId(1))],
        ..without_area(6)
    };
    sim.input(EventBody::TaskCreated(waits));
    draft(&mut sim, "D-1", 1, &two_rows());

    let decisions = sim.input(answer("D-1"));

    let created = of_type(&decisions, "task.created");
    let created = created.into_iter().map(|event| {
        let EventBody::TaskCreated(row) = event else {
            panic!("{event:?}");
        };
        (row.task_id.0, row.priority, row.deps.clone())
    });
    let created: Vec<_> = created.collect();
    let first = Edge::done(TaskId(7));
    let p2 = Priority::P2;
    assert_eq!(created, [(7, p2, vec![]), (8, p2, vec![first])]);
    assert_eq!(sim.task_state(1), finished_by(7));
    assert_eq!(
        of_type(&decisions, "pr.close_requested"),
        [&close_request(&sha(4))]
    );
    // It waits for both rows, and not for the first one alone.
    assert_eq!(deps(&sim, 6), [7, 8]);
    assert_eq!(sim.task_state(7), TaskState::Running);
    assert_eq!(needs(&sim, 8), ["D-1"]);
    assert_eq!(alerts(&sim), []);
    sim.input(is_closed(&sha(4)));
    assert_eq!(alerts(&sim), []);
    assert_eq!(sim.task_state(1), finished_by(7));
    sim.assert_replays();
}

/// The page of a decision and the name of its state for a row that waits.
#[test]
fn a_task_that_was_replaced_names_every_row_that_goes_on_with_it() {
    let mut sim = asks();
    let other = DecisionRaised {
        decision_id: "D-2".into(),
        ..question("D-2")
    };
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(EventBody::DecisionRaised(other));

    sim.input(answer("D-1"));

    let page = page(&sim, "D-2");
    let line = "  T-1 (ended, and T-6, T-7 go on with its work):";
    assert!(page.contains(&line.to_owned()), "{page:#?}");
}

fn page(sim: &Sim, id: &str) -> Vec<String> {
    let reader = decision_view::Reader {
        person: Person::Driver,
        time: |at| at.0.to_string(),
        defaults_apply: false,
    };
    let lines = decision_shown(&sim.state, id, reader);
    let lines = lines.into_iter().map(|line| match line {
        decision_view::Line::Quote(text) => format!("| {text}"),
        decision_view::Line::Core(text)
        | decision_view::Line::Command(text)
        | decision_view::Line::Terminal(text) => text,
    });
    lines.collect()
}

// ---------- what keeps the question away ----------

/// The alert on a pull request that needs a redesign and gets none now.
fn not_now(sha: &str, tried: &str, why: &str) -> String {
    way_out(&format!(
        "{sha} after {tried}: it needs a redesign, says V-1, and the core does not ask for one now: \
         {why}. `core judgment show V-1` prints what the last investigator found"
    ))
}

/// A person pushed the head while the investigator worked. The redesign would throw
/// that work away, so a person says first what becomes of it.
#[test]
fn a_head_that_a_person_pushed_before_the_verdict_keeps_the_question_away() {
    let mut sim = looks_into();
    show_red(&mut sim, &sha(9));

    let decisions = investigated(&mut sim, &redesign(), &sha(9));

    assert!(!names(&decisions).contains(&"decision.raised"));
    assert_eq!(sim.task_state(1), TaskState::Running);
    let fact = "the last fix row, T-5, attested no head";
    let tried = "3 fix rounds and 1 of 2 investigators";
    let told = not_now(&sha(9), tried, fact);
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, told.as_str())]);

    // A run of T-1 goes on from that head, and pushes. That head is red too.
    next_red_head(&mut sim, &sha(5));

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(alerts(&sim), []);
    sim.assert_replays();
}

/// The merge queue took the head out because a person said so, and only a person puts
/// it back.
#[test]
fn a_head_that_a_person_took_out_of_the_queue_waits_for_that_person() {
    let mut sim = looks_into();
    show(&mut sim, &sha(4), |shown| {
        shown.checks[0].conclusion = FAILED;
        shown.last_removal = LastRemoval::Removed {
            at: "1".into(),
            reason: "manual".into(),
            failed: vec![],
        };
    });

    investigated(&mut sim, &redesign(), &sha(4));

    assert_eq!(sim.task_state(1), TaskState::Running);
    let tried = "3 fix rounds and 1 of 2 investigators";
    let told = not_now(&sha(4), tried, TAKEN_OUT);
    assert_eq!(alerts(&sim), [(AlertKind::PrQueueFailed, told.as_str())]);
}

fn main_ran(sim: &mut Sim, sha: &str, run_id: u64, conclusion: Conclusion) -> Vec<EventBody> {
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: sha.into(),
        workflow: "ci".into(),
        conclusion,
        run_id,
    }))
}

/// T-5 says that T-1 needs a redesign while `main` is red itself.
fn judged_while_main_is_red() -> Sim {
    let mut sim = looks_into();
    main_ran(&mut sim, "b1", 1, Conclusion::Failure);
    investigated(&mut sim, &redesign(), &sha(4));
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim
}

fn alert_on_the_pr(sim: &Sim) -> Option<&Alert> {
    let subject = Subject::Pr { pr: pr(7) };
    sim.state.alerts.iter().find(|it| it.subject == subject)
}

/// The fault can be on the integration branch, so nobody has to choose another plan.
#[test]
fn a_red_integration_branch_puts_the_question_off_until_it_is_green() {
    let mut sim = judged_while_main_is_red();
    let tried = "3 fix rounds and 1 of 2 investigators";
    let why = "ci fails on main as well, so the fault can be there. The core goes on once it \
               passes there";
    let told = not_now(&sha(4), tried, why);
    assert_eq!(alert_on_the_pr(&sim).unwrap().detail, told);

    main_ran(&mut sim, "b2", 2, Conclusion::Success);

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(alerts(&sim), []);
}

/// A STOP on the repairs holds launches of repairs. A question launches nothing on the
/// branch, and its drafter is no repair.
#[test]
fn a_stop_on_the_repairs_does_not_hold_the_question() {
    let mut sim = looks_into();
    sim.input(stop(StopScope::Repairs));

    investigated(&mut sim, &redesign(), &sha(4));

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(alerts(&sim), []);
    start_drafter(&mut sim, "D-1", 1);
}

/// The question is on the board at once, and the drafter waits for the end of the STOP.
/// So does each row of the answer. The close of the pull request is no launch.
#[test]
fn a_hard_stop_holds_every_launch_of_a_redesign_and_nothing_else() {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    let scope = StopScope::Hard;
    sim.input(stop(scope.clone()));

    let decisions = investigated(&mut sim, &redesign(), &sha(4));

    assert_eq!(sim.task_state(1), REDESIGN);
    assert!(!names(&decisions).contains(&"attempt.created"));
    let clear = || {
        EventBody::StopCleared(StopCleared {
            scope: scope.clone(),
        })
    };
    sim.input(clear());
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(stop(scope.clone()));

    let decisions = sim.input(answer("D-1"));

    assert_eq!(sim.task_state(1), finished_by(6));
    assert_eq!(sim.task_state(6), queued(None));
    assert_eq!(of_type(&decisions, "pr.close_requested").len(), 1);
    sim.input(clear());
    assert_eq!(sim.task_state(6), TaskState::Running);
    sim.assert_no_launch_under_a_hard_stop();
    sim.assert_replays();
}

/// What the core knows of the pull request is from before the start. A person can have
/// merged it since. The log of an older version has the alert that the task needs a
/// redesign, and the first answer of GitHub turns it into a question.
#[test]
fn after_a_start_the_question_waits_for_the_first_answer_of_github() {
    let mut sim = judged_while_main_is_red();
    let old = alert_on_the_pr(&sim).unwrap().clone();
    sim.advance(Span::mins(1));
    sim.boot(config_with_complex(None));

    main_ran(&mut sim, "b2", 2, Conclusion::Success);

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.state.decisions.len(), 0);
    let mut state = sim.state.clone();
    state.alerts.push(old.clone());

    let decisions = show_red(&mut sim, &sha(4));

    assert_eq!(raised_in(&decisions).decision_id, "D-1".into());
    assert_eq!(sim.task_state(1), REDESIGN);
    let mut shown = seen(7, &sha(4));
    shown.observed_at = sim.clock;
    shown.checks[0].conclusion = FAILED;
    let decisions = step(&mut state, &observed(shown)).unwrap();
    assert_eq!(raised_in(&decisions).decision_id, "D-1".into());
    assert!(decisions.contains(&EventBody::AlertCleared(old)));
}

/// The same for the deaths of a task that has a pull request.
#[test]
fn deaths_ask_only_once_github_can_show_the_pull_request() {
    let mut sim = landing_on(&["ci"]);
    show(&mut sim, HEAD, |shown| shown.checks[0].conclusion = STOPPED);
    sim.input(unstick(1, "try again"));
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, sim.current(1).job_id.0, 0);
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "HTTP 502".into(),
    }));

    sim.input(result(at, verdict, None));

    let reason = BlockedReason::RelaunchCap;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    let kinds: BTreeSet<_> = alerts(&sim).into_iter().map(|(kind, _)| kind).collect();
    assert!(kinds.contains(&AlertKind::RelaunchCap), "{kinds:?}");

    show(&mut sim, HEAD, |shown| shown.checks[0].conclusion = STOPPED);

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(alerts(&sim).len(), 0, "{:?}", alerts(&sim));
}

/// Somebody closed the pull request of a task at its cap and opened it again, so the task
/// does not link it. A person can have merged it while the core was down, so the core reads
/// it before it asks.
#[test]
fn after_a_start_deaths_wait_for_a_pull_request_that_was_opened_again() {
    let mut sim = landing_on(&["ci"]);
    let stopped = |shown: &mut PrObserved| shown.checks[0].conclusion = STOPPED;
    show(&mut sim, HEAD, stopped);
    sim.input(unstick(1, "try again"));
    reach_the_cap(&mut sim, 1);
    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    show(&mut sim, HEAD, stopped);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, sim.current(1).job_id.0, 0);
    sim.advance(Span::mins(1));
    sim.boot(config_with_complex(None));

    sim.input(result(at, verdict, None));

    let reason = BlockedReason::RelaunchCap;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(sim.state.decisions.len(), 0);

    show(&mut sim, HEAD, stopped);

    assert_eq!(sim.task_state(1), REDESIGN);
}

/// A person dropped a round, so the person has the pull request in hand.
#[test]
fn a_pull_request_that_a_person_took_over_gets_no_question() {
    let mut sim = looks_into();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    let (_, at) = red_investigator(&sim).unwrap();
    sim.start(at);
    sim.input(death(at, Cause::RuntimeDropped));
    sim.input(drop_row(5));
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));

    show_red(&mut sim, &sha(4));

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.state.decisions.len(), 0);
}

// ---------- what a person does while the question is open ----------

#[test]
fn a_task_whose_pull_request_a_person_merges_is_done_and_its_question_closes() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());

    let decisions = show(&mut sim, &sha(4), |shown| shown.state = PrState::Merged);

    let closed = closed("D-1", ClosedAs::OriginalDone);
    assert!(decisions.contains(&closed), "{decisions:?}");
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(needs(&sim, 1), [""; 0]);
    let page = page(&sim, "D-1");
    let line = "D-1 is closed: the task that it was about is done.";
    assert!(page.contains(&line.to_owned()), "{page:#?}");
    assert_rests(&mut sim);
    sim.assert_replays();
}

/// GitHub merges into the branch that the pull request names, and the task is not done
/// by that (F6-J186). The answer goes on with the work.
#[test]
fn a_merge_into_another_branch_leaves_the_question_open() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());

    show(&mut sim, &sha(4), |shown| {
        shown.state = PrState::Merged;
        shown.base = "release".into();
    });

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(d(&sim, 1).state, DecisionState::Open);
    let decisions = sim.input(answer("D-1"));
    assert_eq!(of_type(&decisions, "pr.close_requested"), NONE);
    assert_eq!(sim.task_state(1), finished_by(6));
}

#[test]
fn a_person_who_closes_the_pull_request_leaves_the_question_open_and_starts_nothing() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());

    show(&mut sim, &sha(4), |shown| shown.state = PrState::Closed);

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
    assert_rests(&mut sim);
    let decisions = sim.input(answer("D-1"));
    assert_eq!(of_type(&decisions, "pr.close_requested"), NONE);
    assert_eq!(sim.task_state(1), finished_by(6));
    assert_eq!(sim.task_state(6), TaskState::Running);
}

/// The core turns off auto-merge that it did not ask for (F6-J70). It leaves a place in the
/// merge queue that a person gave the pull request.
#[test]
fn auto_merge_of_a_person_is_turned_off_and_a_place_in_the_merge_queue_stays() {
    let mut queued = asks();
    let mut armed = asks();

    let to_the_queue = show(&mut queued, &sha(4), |shown| {
        shown.queue_entry = Some(QueueEntry {
            state: "QUEUED".into(),
            commit_sha: None,
            enqueued_at: None,
        });
    });
    let to_auto_merge = show(&mut armed, &sha(4), |shown| shown.auto_merge = true);

    let disarms = |decisions: &[EventBody]| of_type(decisions, "lander.disarm_requested").len();
    assert_eq!([disarms(&to_the_queue), disarms(&to_auto_merge)], [0, 1]);
    assert_eq!(
        [&queued, &armed].map(|sim| sim.task_state(1)),
        [REDESIGN; 2]
    );
}

/// T-1 lost its only pull request at the close, and nothing links it again. Its merge
/// ends T-1 all the same.
#[test]
fn a_pull_request_that_a_person_closes_opens_again_and_merges_ends_its_task() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());

    show(&mut sim, &sha(4), |shown| shown.state = PrState::Closed);
    show(&mut sim, &sha(4), |_| {});
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
    assert_eq!(sim.task_state(1), REDESIGN);
    let decisions = show(&mut sim, &sha(4), |shown| shown.state = PrState::Merged);

    let closed = closed("D-1", ClosedAs::OriginalDone);
    assert!(decisions.contains(&closed), "{decisions:?}");
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_rests(&mut sim);
    sim.assert_replays();
}

/// F2-J10 and flow 2 §8.1: whose the decision is says what a drop of the task does.
#[test]
fn a_drop_of_the_task_closes_the_question_of_the_driver_and_not_that_of_the_user() {
    let mut drivers = asks();
    draft(&mut drivers, "D-1", 1, &two_rows());
    let mut users = asks();
    draft(&mut users, "D-1", 1, &two_rows());
    users.input(EventBody::DecisionMarkedFundamental(marked(
        "D-1",
        "it sets the direction",
        Person::User,
    )));
    let mut unrated = asks();

    let decisions = drivers.input(drop_row(1));
    users.input(drop_row(1));
    unrated.input(drop_row(1));

    let closed = closed("D-1", ClosedAs::OriginalDropped);
    assert!(decisions.contains(&closed), "{decisions:?}");
    for sim in [&drivers, &users, &unrated] {
        assert_eq!(sim.task_state(1), dropped(DropReason::User));
    }
    assert_eq!(d(&users, 1).state, DecisionState::Open);
    assert_eq!(d(&unrated, 1).state, DecisionState::Raised);
    // The draft rates it as the driver's, and nobody needs the answer.
    let decisions = draft(&mut unrated, "D-1", 1, &two_rows());
    assert!(decisions.contains(&closed), "{decisions:?}");
    // The answer of the user starts the work, and changes nothing of the task.
    users.input(answered("D-1", 1, "A", Person::User));
    assert_eq!(users.task_state(1), dropped(DropReason::User));
    assert_eq!(users.task_state(6), TaskState::Running);
}

/// T-7 waits for the answer of D-1 too, because its own question was the same one. An end
/// of T-1 gives T-7 no answer, so D-1 closes only once T-7 has ended as well.
#[test]
fn a_question_that_another_task_needs_outlives_the_task_that_it_is_about() {
    let drop: fn(&mut Sim) -> Vec<EventBody> = |sim| sim.input(drop_row(1));
    let merge = |sim: &mut Sim| show(sim, &sha(4), |shown| shown.state = PrState::Merged);
    for (ends, closed_as) in [
        (drop, ClosedAs::OriginalDropped),
        (merge, ClosedAs::OriginalDone),
    ] {
        let needed = || {
            let mut sim = asks();
            draft(&mut sim, "D-1", 1, &two_rows());
            sim.input(raised("D-2"));
            sim.input(EventBody::TaskCreated(TaskCreated {
                needs: vec!["D-2".into()],
                ..without_area(7)
            }));
            draft(&mut sim, "D-2", 1, &json!({"duplicate_of": "D-1"}));
            ends(&mut sim);
            sim
        };
        let mut answers = needed();
        let mut gives_up = needed();
        assert_eq!(d(&answers, 1).state, DecisionState::Open);
        assert!(matches!(answers.task_state(7), TaskState::Queued { .. }));
        let page = page(&answers, "D-1");
        let told = "T-1 has ended. An option starts its tasks all the same. The answer is for T-7 \
                    alone.";
        assert!(page.contains(&told.to_owned()), "{page:#?}");

        answers.input(answer("D-1"));
        let decisions = gives_up.input(drop_row(7));

        assert_eq!(answers.task_state(7), TaskState::Running);
        let closed = closed("D-1", closed_as);
        assert!(decisions.contains(&closed), "{decisions:?}");
    }
}

/// The drafter of D-1 failed, so nobody rated D-1, and it can be the user's. Once T-1 has
/// ended, a new draft would help nobody but a task that needs the same answer.
#[test]
fn a_failed_draft_asks_for_no_new_one_once_the_task_has_ended() {
    let not_drafted = || {
        let mut sim = asks();
        for _ in 1..=3 {
            let run = start_drafter(&mut sim, "D-1", 1);
            sim.input(death(run, Cause::InvalidResult));
        }
        sim
    };
    let mut sim = not_drafted();
    let failed = " J-144 failed after 3 counted deaths";
    let to_redraft = format!(
        "draft 1 was not written, so D-1 has no new draft. To order a new draft, run `core decision \
         redraft D-1`.{failed}"
    );
    let kind = AlertKind::DecisionDraftFailed;
    assert_eq!(alerts(&sim), [(kind, to_redraft.as_str())]);
    let mut needed = not_drafted();
    needed.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..without_area(7)
    }));

    sim.input(drop_row(1));
    needed.input(drop_row(1));

    let nobody = "So no task needs an answer to D-1. Only the user can withdraw it: `core decision \
                  withdraw D-1 --reason <why>`.";
    let over = format!(
        "draft 1 was not written, and T-1, which D-1 asks about, has ended. {nobody}{failed}"
    );
    assert_eq!(alerts(&sim), [(kind, over.as_str())]);
    let on_the_page = format!("T-1 has ended. {nobody}");
    let page = page(&sim, "D-1");
    assert!(page.contains(&on_the_page), "{page:#?}");
    assert_eq!(alerts(&needed), [(kind, to_redraft.as_str())]);
    let withdraw = EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: "D-1".into(),
        reason: words("T-1 is over"),
        by: Person::User,
    });
    assert_eq!(sim.state.admit(&withdraw), Ok(()));
    sim.input(withdraw);
    assert_eq!(alerts(&sim), []);
}

/// The default of D-1 applied, the user stopped it, and its task has ended too. Nobody can
/// withdraw D-1 any more, so the alert does not say so.
#[test]
fn a_failed_draft_names_no_withdrawal_while_a_stopped_default_stands() {
    let mut sim = asks_with_defaults();
    draft(&mut sim, "D-1", 1, &entry(&[row_of("r1", &[])]));
    assert_eq!(sim.task_state(1), finished_by(6));
    let run = sim.current(6);
    sim.start(run);
    let stop = marked("D-1", "it sets the direction", Person::User);
    sim.input(EventBody::DecisionMarkedFundamental(stop));
    sim.input(EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: "D-1".into(),
        by: Person::User,
    }));
    for _ in 1..=3 {
        let run = start_drafter(&mut sim, "D-1", 2);
        sim.input(death(run, Cause::InvalidResult));
    }
    sim.input(death(run, Cause::HostLost));

    sim.input(drop_row(6));

    assert_eq!(sim.task_state(6), dropped(DropReason::User));
    let told = alerts(&sim);
    let [(AlertKind::DecisionDraftFailed, told)] = told[..] else {
        panic!("{told:?}");
    };
    let to_redraft = "draft 2 was not written, so D-1 has no new draft. To order a new draft, run \
                      `core decision redraft D-1`. ";
    assert!(told.starts_with(to_redraft), "{told}");
    let withdraw = EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: "D-1".into(),
        reason: words("T-1 is over"),
        by: Person::User,
    });
    assert!(sim.state.admit(&withdraw).is_err());
}

#[test]
fn an_unstick_of_the_task_says_what_it_waits_for() {
    let sim = asks();

    let refused = sim.state.can_unstick(TaskId(1)).unwrap_err();

    assert_eq!(
        refused.0,
        "T-1 waits for decision D-1 (draft 1 is not written yet), which asks how its work goes on: \
         the tasks of the option that is chosen take its place, so no run of T-1 starts. `core task \
         drop T-1 --reason <text>` ends it"
    );
    let wait = |n: u64| sim.state.redesign_wait(&sim.state.tasks[&TaskId(n)]);
    let waits = "waits for decision D-1 (draft 1 is not written yet)";
    assert_eq!(wait(1).as_deref(), Some(waits));
    assert_eq!(wait(5), None);
}

/// The task needs the answer itself, so nobody can withdraw the question or make it wait
/// for the task.
#[test]
fn a_question_about_a_redesign_is_answered_or_its_task_is_dropped() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());
    let defer = EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: "D-1".into(),
        until: TaskId(1),
        by: Person::User,
    });

    let withdrawn = sim.state.admit(&withdrawn("D-1")).unwrap_err();
    let deferred = sim.state.admit(&defer).unwrap_err();

    assert_eq!(
        withdrawn.0,
        "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1. D-1 is the \
         driver's decision. To answer it, run `core decision answer D-1 --draft 1 --option \
         <option>`. To withdraw it, end each of those tasks first, as with `core task drop T-1 \
         --reason <why>`"
    );
    let cycle = "T-1 waits for D-1 itself, by its own needs or through other tasks, so neither \
                 would ever go on. Name another task";
    assert!(deferred.0.starts_with(cycle), "{deferred:?}");
}

// ---------- the pull request that an answer closes ----------

/// The alert on a head of pull request 7 that no run of T-1 reported.
fn pushed(sha: &str, what: &str) -> String {
    format!(
        "no run of T-1 or of its repairs reported {sha}, so it can be the work of a person. {what}"
    )
}

const OPENED_AGAIN: &str = "somebody opened this pull request again after a close";

const BEFORE_THE_ANSWER: &str = "T-1 waits for decision D-1, which asks how its work goes on. The core \
     lands nothing of this pull request before that, and closes it once an option is chosen. The \
     branch task/T-1 stays. The tasks of the option read the note of the answer, so name this head \
     there if they have to use it";

fn after_the_answer(closes: &str) -> String {
    format!(
        "The core {closes} the pull request, because decision D-1 is answered and other tasks go on \
         with the work of T-1: T-6. They know of this head only if that answer names it. The branch \
         task/T-1 stays. Once the pull request is closed, you can open it again on GitHub, and the \
         core leaves it open"
    )
}

/// A person pushes a green head while the question is open. The core does not land it,
/// says so, and an answer closes the pull request.
#[test]
fn a_person_who_pushes_while_the_question_is_open_is_told_what_becomes_of_it() {
    let mut sim = asks_with_defaults();

    let decisions = show(&mut sim, &sha(9), |_| {});

    // No review, and so no arm.
    assert_eq!(of_type(&decisions, "job.created").len(), 0);
    let told = pushed(&sha(9), BEFORE_THE_ANSWER);
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
    assert_eq!(sim.task_state(1), REDESIGN);
    let line = |sha: &str| {
        format!("No run of the factory reported its head {sha}, so it can be the work of a person.")
    };
    assert!(page(&sim, "D-1").contains(&line(&sha(9))));

    // The easy recommendation does not apply by itself: only a person throws it away.
    let decisions = draft(&mut sim, "D-1", 1, &two_rows());
    assert!(!names(&decisions).contains(&"decision.defaulted"));
    assert_eq!(d(&sim, 1).state, DecisionState::Open);

    let decisions = sim.input(answer("D-1"));

    let asked = of_type(&decisions, "pr.close_requested");
    assert_eq!(asked, [&close_request(&sha(9))]);
    let told = pushed(
        &sha(9),
        &after_the_answer("closes").replace("T-6", "T-6, T-7"),
    );
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
    sim.input(is_closed(&sha(9)));
    let told = pushed(
        &sha(9),
        &after_the_answer("closed").replace("T-6", "T-6, T-7"),
    );
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
}

/// A person closes the pull request and opens it again. T-1 lost it at the close, and it
/// counts all the same: the page and an alert name it, no default goes past it, and an
/// answer closes it.
#[test]
fn a_pull_request_that_a_person_opens_again_is_named_and_closed_like_any_other() {
    let mut sim = asks_with_defaults();
    let closes = "Any option closes its pull request acme/widgets#7 and starts other tasks in the \
                  place of T-1. The branch of T-1 stays.";
    let again = "Somebody closed acme/widgets#7 before, and opened it again.";
    let on_the_page = |sim: &Sim| {
        let page = page(sim, "D-1");
        [closes, again].map(|line| page.contains(&line.to_owned()))
    };
    assert_eq!(on_the_page(&sim), [true, false]);
    show(&mut sim, &sha(4), |shown| shown.state = PrState::Closed);
    assert_eq!(on_the_page(&sim), [false, false]);

    show(&mut sim, &sha(4), |_| {});

    assert_eq!(on_the_page(&sim), [true, true]);
    let told = format!("{OPENED_AGAIN}. {BEFORE_THE_ANSWER}");
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
    let decisions = draft(&mut sim, "D-1", 1, &two_rows());
    assert!(!names(&decisions).contains(&"decision.defaulted"));
    assert_eq!(d(&sim, 1).state, DecisionState::Open);

    show(&mut sim, &sha(9), |_| {});
    let told = pushed(&sha(9), BEFORE_THE_ANSWER);
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
    let decisions = sim.input(answer("D-1"));
    let asked = of_type(&decisions, "pr.close_requested");
    assert_eq!(asked, [&close_request(&sha(9))]);
    sim.input(is_closed(&sha(9)));
    let after = after_the_answer("closed").replace("T-6", "T-6, T-7");
    let told = pushed(&sha(9), &after);
    assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
}

/// Nobody pushed to it, so the alert alone tells whoever opened it again what the core did.
#[test]
fn a_close_of_a_pull_request_that_was_opened_again_is_told_until_the_new_work_ends() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &entry(&[row_of("r1", &[])]));
    show(&mut sim, &sha(4), |shown| shown.state = PrState::Closed);
    show(&mut sim, &sha(4), |_| {});

    let decisions = sim.input(answer("D-1"));

    let asked = of_type(&decisions, "pr.close_requested");
    assert_eq!(asked, [&close_request(&sha(4))]);
    let told = |closes: &str| format!("{OPENED_AGAIN}. {}", after_the_answer(closes));
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrPushed, told("closes").as_str())]
    );
    sim.input(is_closed(&sha(4)));
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrPushed, told("closed").as_str())]
    );
    let at = sim.current(6);
    sim.start(at);
    let nothing_left = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(at, nothing_left, None));
    assert_eq!(alerts(&sim), []);
    sim.assert_replays();
}

/// The push comes between the answer and the close. GitHub's word on the head comes
/// with the close, and nothing else would tell the person.
#[test]
fn a_push_between_the_answer_and_the_close_is_told_until_the_new_work_ends() {
    let closed = || {
        let mut sim = asks();
        draft(&mut sim, "D-1", 1, &entry(&[row_of("r1", &[])]));
        sim.input(answer("D-1"));
        assert_eq!(alerts(&sim), []);
        sim.input(is_closed(&sha(9)));
        let told = pushed(&sha(9), &after_the_answer("closed"));
        assert_eq!(alerts(&sim), [(AlertKind::PrPushed, told.as_str())]);
        sim
    };
    let mut opened_again = closed();
    let mut ended = closed();

    show(&mut opened_again, &sha(9), |_| {});
    let at = ended.current(6);
    ended.start(at);
    let nothing_left = worker_payload(&json!({"outcome": "finish"}));
    ended.input(result(at, nothing_left, None));

    // The person has it in hand, and the core does not close it again (F6-J141).
    let kinds: Vec<_> = alerts(&opened_again).into_iter().map(|it| it.0).collect();
    assert!(!kinds.contains(&AlertKind::PrPushed), "{kinds:?}");
    let decisions = opened_again.wait(Span::mins(10));
    assert_eq!(of_type(&decisions, "pr.close_requested").len(), 0);
    assert_eq!(ended.task_state(6), TaskState::Done { finished_by: None });
    assert_eq!(alerts(&ended), []);
}

/// GitHub merged it before the close (F6-J41). The work is on `main`, and the rows of
/// the option go on.
#[test]
fn a_merge_just_before_the_close_leaves_the_rows_of_the_option() {
    let mut sim = asks();
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(answer("D-1"));

    sim.input(EventBody::PrClosed(PrClosed {
        close: close_of(&sha(9)),
        merge_commit_sha: Some("abc".into()),
    }));

    assert_eq!(
        sim.state.landing(&pr(7)).unwrap().state,
        LandingState::Merged
    );
    assert_eq!(sim.task_state(1), finished_by(6));
    assert_eq!(sim.task_state(6), TaskState::Running);
    let kinds: Vec<_> = alerts(&sim).into_iter().map(|it| it.0).collect();
    assert!(!kinds.contains(&AlertKind::PrPushed), "{kinds:?}");
}

/// T-1 has pull request 8 as well, linked after 7.
fn link_a_second(sim: &mut Sim) {
    sim.input(EventBody::TaskPrLinked(TaskPrLinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 8,
    }));
}

/// T-1 has a second pull request, which is green. Nothing of T-1 lands while the
/// question is open, and the answer closes both.
#[test]
fn a_second_pull_request_does_not_land_and_is_closed_as_well() {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    link_a_second(&mut sim);
    investigated(&mut sim, &redesign(), &sha(4));
    let unseen = "GitHub has not shown its head yet, so it can be the work of a person.";
    assert!(page(&sim, "D-1").contains(&unseen.to_owned()));
    assert_eq!(alerts(&sim), []);

    let decisions = sim.input(observed(seen(8, &sha(4))));

    let refused = EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
        pr: pr(8),
        head_sha: sha(4),
        rule: PrecheckRule::P4,
        binding_fact: "T-1 is not running".into(),
    });
    assert_eq!(decisions, [refused]);
    assert_eq!(alerts(&sim), []);
    draft(&mut sim, "D-1", 1, &two_rows());
    let line = |n| {
        format!(
            "Any option closes its pull request acme/widgets#{n} and starts other tasks in the place \
             of T-1. The branch of T-1 stays."
        )
    };
    let lines = page(&sim, "D-1");
    assert!(
        lines.contains(&line(7)) && lines.contains(&line(8)),
        "{lines:#?}"
    );

    let decisions = sim.input(answer("D-1"));

    let asked = of_type(&decisions, "pr.close_requested");
    let second = PrClose {
        number: 8,
        ..close_of(&sha(4))
    };
    assert_eq!(
        asked,
        [
            &close_request(&sha(4)),
            &EventBody::PrCloseRequested(second)
        ]
    );
    assert!(!page(&sim, "D-1").contains(&line(7)));
}

/// A person merges the earlier pull request of T-1 and closes the last one while the
/// question is open. The work of the last one is on no branch that landed, so T-1 is not
/// done by the earlier merge, and the answer goes on with the work.
#[test]
fn an_earlier_merge_does_not_end_a_task_that_lost_its_last_pull_request() {
    let mut sim = looks_into();
    sim.defaults_apply = false;
    link_a_second(&mut sim);
    investigated(&mut sim, &redesign(), &sha(4));
    draft(&mut sim, "D-1", 1, &two_rows());

    show(&mut sim, &sha(4), |shown| shown.state = PrState::Merged);
    let mut last = seen(8, &sha(2));
    last.state = PrState::Closed;
    sim.input(observed(last));

    assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(d(&sim, 1).state, DecisionState::Open);
    sim.input(answer("D-1"));
    assert_eq!(sim.task_state(1), finished_by(6));
    assert_eq!(sim.task_state(6), TaskState::Running);
}

// ---------- the default, which the core has shut ----------

/// The way of the brief with the gate open: the easy recommendation applies in the pass
/// of its draft.
#[test]
fn an_easy_recommendation_applies_by_default_once_the_gate_is_open() {
    let mut sim = asks_with_defaults();

    let decisions = draft(&mut sim, "D-1", 1, &two_rows());

    assert!(names(&decisions).contains(&"decision.defaulted"));
    assert_eq!(d(&sim, 1).state, DecisionState::Defaulted);
    assert_eq!(sim.task_state(1), finished_by(6));
    assert_eq!(of_type(&decisions, "pr.close_requested").len(), 1);
    // The decision goes on, though its task has ended.
    assert_eq!(of_type(&decisions, "decision.closed").len(), 0);
}

#[test]
fn the_draft_of_a_redesign_waits_for_an_answer_as_the_core_is_now() {
    let mut sim = asks();

    let decisions = draft(&mut sim, "D-1", 1, &two_rows());

    assert!(!names(&decisions).contains(&"decision.defaulted"));
    assert_eq!(d(&sim, 1).state, DecisionState::Open);
    assert_rests(&mut sim);
    assert_eq!(sim.task_state(1), REDESIGN);
}

// ---------- what waits for the task ----------

/// The second row of the option waits for T-6. After the draft T-6 came to wait for
/// T-1, because T-7 was a duplicate of it. So T-6 waits for the other rows only, or
/// neither would ever start.
#[test]
fn a_row_that_waits_for_the_task_does_not_wait_for_a_row_that_waits_for_it() {
    let mut sim = asks();
    let waits_for = |n: u64, dep: u64| {
        EventBody::TaskCreated(TaskCreated {
            deps: vec![Edge::done(TaskId(dep))],
            ..without_area(n)
        })
    };
    let at = sim.start_task(6);
    sim.input(waits_for(7, 6));
    sim.input(waits_for(8, 7));
    let rows = [row_of("r1", &[]), row_of("r2", &["T-7"]), row_of("r3", &[])];
    draft(&mut sim, "D-1", 1, &entry(&rows));
    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-1"}});
    sim.input(result(at, worker_payload(&duplicate), None));
    assert_eq!(deps(&sim, 7), [1]);

    let decisions = sim.input(answer("D-1"));

    let moved = EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(7),
        dep: TaskId(1),
        to: vec![TaskId(9), TaskId(11)],
        cause: DepCause::FinishedBy,
    });
    assert_eq!(of_type(&decisions, "task.dep_changed"), [&moved]);
    assert_eq!(deps(&sim, 10), [7]);
    assert_eq!(sim.state.alerts, []);
}

/// T-42 and T-43 wait for T-1 through two duplicates of it, and each row of the option
/// waits for one of them. T-42 can wait for the second row. T-43 then waits for neither,
/// or all four would wait for each other for ever.
#[test]
fn two_rows_that_the_option_waits_for_do_not_wait_for_each_other() {
    let mut sim = asks();
    let duplicates = [sim.start_task(40), sim.start_task(41)];
    for (n, dep) in [(42, 40), (43, 41)] {
        sim.input(EventBody::TaskCreated(TaskCreated {
            deps: vec![Edge::done(TaskId(dep))],
            ..without_area(n)
        }));
    }
    let rows = [row_of("r1", &["T-42"]), row_of("r2", &["T-43"])];
    draft(&mut sim, "D-1", 1, &entry(&rows));
    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-1"}});
    for at in duplicates {
        sim.input(result(at, worker_payload(&duplicate), None));
    }

    let decisions = sim.input(answer("D-1"));

    let moved = |n: u64, to: &[u64], cause| {
        EventBody::TaskDepChanged(TaskDepChanged {
            task_id: TaskId(n),
            dep: TaskId(1),
            to: to.iter().map(|n| TaskId(*n)).collect(),
            cause,
        })
    };
    assert_eq!(
        of_type(&decisions, "task.dep_changed"),
        [
            &moved(42, &[45], DepCause::FinishedBy),
            &moved(43, &[], DepCause::Cycle),
        ]
    );
    assert_eq!([44, 45].map(|n| deps(&sim, n)), [[42], [43]]);
    assert_eq!(sim.task_state(43), TaskState::Running);
}

/// T-6 and T-7 are the rows of the option. A person starts T-6 again, and its repair T-8
/// ends in favour of it. What waited for T-8 waits for T-6, and not for T-7 as well.
#[test]
fn what_waits_for_a_repair_of_one_row_waits_for_that_row_alone() {
    let mut sim = asks();
    let apart = entry(&[row_of("r1", &[]), row_of("r2", &[])]);
    draft(&mut sim, "D-1", 1, &apart);
    sim.input(answer("D-1"));
    let run = sim.current(6);
    sim.start(run);
    let payload = json!({"outcome": "finish",
        "branch": {"name": "task/T-6", "head_sha": sha(5)}});
    let read = Some(attestation("task/T-6", &sha(5)));
    sim.input(result(run, worker_payload(&payload), read));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(6),
        repo: REPO.into(),
        number: 8,
        head_sha: sha(5),
    }));
    let mut shown = seen(8, &sha(5));
    shown.checks[0].conclusion = FAILED;
    sim.input(observed(shown));
    sim.input(EventBody::TaskCreated(TaskCreated {
        deps: vec![Edge::done(TaskId(8))],
        ..without_area(9)
    }));
    reach_the_cap(&mut sim, 8);

    let decisions = sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(6),
        reason: "the repair stands still".into(),
        surgery_id: None,
    }));

    assert_eq!(sim.task_state(8), finished_by(6));
    assert_eq!(of_type(&decisions, "task.dep_changed").len(), 1);
    assert_eq!(deps(&sim, 9), [6]);
}

/// Only what waited for T-1 waits for every row. T-6 is a duplicate of one of them.
#[test]
fn a_row_that_waits_for_a_duplicate_of_one_row_waits_for_that_one_alone() {
    let mut sim = asks();
    let at = sim.start_task(6);
    let waits = TaskCreated {
        deps: vec![Edge::done(TaskId(6))],
        ..without_area(7)
    };
    sim.input(EventBody::TaskCreated(waits));
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(answer("D-1"));
    let duplicate = json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": "T-8"}});

    sim.input(result(at, worker_payload(&duplicate), None));

    assert_eq!(sim.task_state(1), finished_by(8));
    assert_eq!(deps(&sim, 7), [8]);
}

/// A decision that waits for the task goes on with the first row (flow 2 §2).
#[test]
fn a_decision_that_waits_for_the_task_waits_for_the_first_row() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.defaults_apply = false;
    sim.start_task(1);
    sim.input(raised("D-1"));
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: "D-1".into(),
        until: TaskId(1),
        by: Person::Driver,
    }));
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, sim.current(1).job_id.0, 0);
    sim.input(result(at, verdict, None));
    assert_eq!(needs(&sim, 1), ["D-2"]);
    draft(&mut sim, "D-2", 1, &two_rows());

    sim.input(answer("D-2"));

    let until = TaskId(2);
    assert_eq!(sim.task_state(1), finished_by(2));
    assert_eq!(d(&sim, 1).state, DecisionState::Held { until });
}

// ---------- a redesign of a redesign ----------

/// The first row of the option dies as T-1 did. It gets a question of its own, which
/// waits for an answer too. The rows of that answer need both decisions.
#[test]
fn a_row_of_an_option_that_fails_gets_a_question_of_its_own() {
    let mut sim = asks();
    let waits = TaskCreated {
        deps: vec![Edge::done(TaskId(1))],
        ..without_area(6)
    };
    sim.input(EventBody::TaskCreated(waits));
    draft(&mut sim, "D-1", 1, &two_rows());
    sim.input(answer("D-1"));
    reach_the_cap(&mut sim, 7);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, sim.current(7).job_id.0, 0);

    sim.input(result(at, verdict, None));

    assert_eq!(sim.task_state(7), REDESIGN);
    assert_eq!(needs(&sim, 7), ["D-1", "D-2"]);
    assert_eq!(deps(&sim, 6), [7, 8]);
    draft(&mut sim, "D-2", 1, &two_rows());
    assert_rests(&mut sim);
    sim.input(answer("D-2"));
    assert_eq!(sim.task_state(7), finished_by(9));
    assert_eq!(needs(&sim, 9), ["D-2", "D-1"]);
    // T-8 waited for T-7, and T-6 for both of them.
    assert_eq!(deps(&sim, 8), [9, 10]);
    assert_eq!(deps(&sim, 6), [8, 9, 10]);
    let row = &sim.state.tasks[&TaskId(9)];
    assert_eq!(sim.state.questions_left(row), 10);
    sim.assert_replays();
}

// ---------- the draft ----------

/// What a drafter can answer to a redesign (flow 2 §4).
#[test]
fn a_draft_of_a_redesign_needs_a_row_in_each_option_and_names_no_duplicate() {
    let refusal = |payload: &Value| {
        let mut sim = asks();
        let decisions = draft(&mut sim, "D-1", 1, payload);
        refused(&decisions).unwrap_or_default().to_owned()
    };
    let bare = entry_of(&[
        full_option("A", "easy", &[row_of("r1", &[])]),
        full_option("B", "easy", &[]),
    ]);
    let on_itself = entry(&[row_of("r1", &["T-1"])]);

    let without_rows = refusal(&json!({"entry": bare}));
    let duplicate = refusal(&json!({"duplicate_of": "D-1"}));
    let on_itself = refusal(&on_itself);

    assert_eq!(
        without_rows,
        "option B: `rows` is empty, and a redesign needs a task"
    );
    assert_eq!(
        duplicate,
        "`duplicate_of` is not for a redesign, which needs tasks of its own"
    );
    let why = "is the task that this redesign replaces";
    assert!(on_itself.contains(why), "{on_itself}");
}

/// T-6 and T-7 took the place of T-1, and a person dropped T-6, the first of them. So a
/// row that waits for T-1 would wait for work that nobody does.
#[test]
fn a_draft_cannot_wait_for_a_task_when_one_row_that_replaced_it_was_dropped() {
    let mut sim = asks();
    let apart = entry(&[row_of("r1", &[]), row_of("r2", &[])]);
    draft(&mut sim, "D-1", 1, &apart);
    sim.input(answer("D-1"));
    let run = sim.current(6);
    sim.start(run);
    sim.input(death(run, Cause::HostLost));
    sim.input(drop_row(6));
    assert_eq!(sim.task_state(6), dropped(DropReason::User));
    assert_eq!(sim.task_state(7), TaskState::Running);
    sim.input(raised("D-2"));

    let decisions = draft(&mut sim, "D-2", 1, &entry(&[row_of("r1", &["T-1"])]));

    let why = "the dep \"T-1\" has ended without its work, and no other task does it";
    let refused = refused(&decisions).unwrap_or_default();
    assert!(refused.contains(why), "{refused}");
}
