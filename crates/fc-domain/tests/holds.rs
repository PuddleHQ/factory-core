//! Flow 2 §2 and §8: a decision that waits for a task first. A question can come with
//! that, `core decision defer` asks for it, and `core decision steer` makes the task.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::goals::{add_goal, goal_withdrawn};
use common::*;
use fc_domain::binding::Binding;
use fc_domain::decision::*;
use fc_domain::decision_view::Reader;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::{Value, json};

const BOTH: [bool; 2] = [false, true];
const WHY_NOT: &str = "why not a database?";

fn config_with_frontier() -> CoreConfig {
    let mut config = config_with_complex(None);
    let frontier = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "opus".into(),
        pool: None,
    };
    config.tiers.insert(Tier::Frontier, vec![frontier]);
    config
}

fn host() -> EventBody {
    let mut host = registration("h1", 400, &[]);
    host.resources.ram_mb = 1_000_000;
    host.runtimes = vec![runtime(true, 100)];
    EventBody::HostRegistered(host)
}

/// A core with T-1, whose run goes on, and D-1, which came up in it. It has the first
/// draft, of A and B, and no judge agrees with it. So it waits for the driver.
fn asked_with(config: CoreConfig, defaults_apply: bool) -> Sim {
    let mut sim = Sim::ready_with(config);
    sim.defaults_apply = defaults_apply;
    sim.input(host());
    add_goal(&mut sim, 3);
    sim.start_row(TaskCreated {
        goal: Some(GoalId(3)),
        priority: Priority::P1,
        ..without_area(1)
    });
    ask(&mut sim, "D-1");
    sim
}

fn asked() -> Sim {
    asked_with(config_with_frontier(), true)
}

fn offers(ids: &[&str]) -> Value {
    let options: Vec<Value> = ids.iter().map(|id| full_option(id, "easy", &[])).collect();
    json!({"entry": entry_of(&options)})
}

/// Its first option waits for the word of a judge.
fn moderate() -> Value {
    let grade = "/entry/options/0/reversibility";
    with(offers(&["A", "B"]), grade, json!("moderate"))
}

fn ask(sim: &mut Sim, id: &str) {
    sim.input(raised(id));
    draft(sim, id, 1, &moderate());
    judge_draft(sim, id, 1, &verdict("disagree", "moderate"));
    assert_eq!(state_of(sim, id), DecisionState::Open);
}

fn decision<'s>(sim: &'s Sim, id: &str) -> &'s Decision {
    &sim.state.decisions[&id.into()]
}

fn state_of(sim: &Sim, id: &str) -> DecisionState {
    decision(sim, id).state.clone()
}

fn held_on(n: u64) -> DecisionState {
    DecisionState::Held { until: TaskId(n) }
}

fn steer(id: &str, by: Person) -> EventBody {
    EventBody::DecisionSteered(DecisionSteered {
        decision_id: id.into(),
        proposal: words(WHY_NOT),
        by,
    })
}

fn defer(id: &str, until: u64, by: Person) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: id.into(),
        until: TaskId(until),
        by,
    })
}

fn held(id: &str, until: u64, cause: HoldCause) -> EventBody {
    EventBody::DecisionHeld(DecisionHeld {
        decision_id: id.into(),
        until: TaskId(until),
        cause,
    })
}

fn released(id: &str, trigger: u64, outcome: ReleaseOutcome) -> EventBody {
    EventBody::DecisionReleased(DecisionReleased {
        decision_id: id.into(),
        trigger: TaskId(trigger),
        outcome,
    })
}

/// Gives a command that the core has to take. A core that restarts before the pass is
/// over reads the same state.
fn give(sim: &mut Sim, command: EventBody) -> Vec<EventBody> {
    assert_eq!(sim.state.admit(&command), Ok(()));
    sim.input(command)
}

fn refusal(sim: &Sim, command: &EventBody) -> String {
    let Err(Refused(why)) = sim.state.admit(command) else {
        panic!("{command:?} is taken");
    };
    why
}

/// Puts row `n` in state `to`, for an end that takes many events otherwise.
fn put(sim: &mut Sim, n: u64, to: TaskState) -> Vec<EventBody> {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold))
}

const DONE: TaskState = TaskState::Done { finished_by: None };
const BY_USER: TaskState = TaskState::Dropped {
    reason: DropReason::User,
};

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

fn duplicate_of(n: u64) -> TaskState {
    TaskState::Dropped {
        reason: DropReason::DuplicateOf { task_id: TaskId(n) },
    }
}

/// The end of the research row `n`, as its run reports it.
fn found(sim: &mut Sim, n: u64, findings: &str) -> Vec<EventBody> {
    let at = sim.current(n);
    sim.start(at);
    let payload = json!({"schema": "research/1", "kind": "research",
        "payload": {"findings": findings}, "brief_final": brief_final()});
    sim.input(result(at, payload, None))
}

/// What the pass did with holds and drafts, without all else that it did.
fn on_decisions(decisions: &[EventBody]) -> Vec<&EventBody> {
    let of_one = |body: &&EventBody| body.type_name().starts_with("decision.");
    decisions.iter().filter(of_one).collect()
}

/// A row that no host can take, and that waits for these tasks and decisions.
fn waiting(n: u64, deps: &[u64], needs: &[&str]) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        required_tags: ["mars".to_owned()].into(),
        deps: deps.iter().map(|n| Edge::done(TaskId(*n))).collect(),
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        ..without_area(n)
    })
}

// ---------- steer ----------

/// The whole pass: one row, and the hold on it.
#[test]
fn a_steer_makes_one_research_row_and_the_decision_waits_for_it() {
    for defaults_apply in BOTH {
        for by in [Person::User, Person::Driver] {
            let mut sim = asked_with(config_with_frontier(), defaults_apply);

            let decisions = give(&mut sim, steer("D-1", by));

            let row = TaskCreated {
                task_id: TaskId(2),
                repo: REPO.into(),
                title: "Look into a proposal for decision D-1".into(),
                text: "Decision D-1 is open. A person proposes something that it does not offer, \
                       or doubts what it says. Find out whether the proposal is possible in this \
                       repo, what it would take, what follows from it for the user, and what \
                       speaks against it. A new draft of D-1 is then written from what you \
                       find.\n\nThe proposal:\n\nwhy not a database?"
                    .into(),
                kind: TaskKind::Research,
                goal: Some(GoalId(3)),
                priority: Priority::P1,
                footprint: Footprint::default(),
                required_tags: [].into(),
                deps: vec![],
                needs: vec![],
                source: TaskSource::Steer {
                    decision_id: "D-1".into(),
                },
                fix_of: None,
                rulings: vec![],
            };
            assert_eq!(
                decisions[..2],
                [
                    EventBody::TaskCreated(row),
                    held("D-1", 2, HoldCause::Steered)
                ]
            );
            assert_eq!(state_of(&sim, "D-1"), held_on(2));
            assert_eq!(sim.state.tasks.len(), 2);
            assert_eq!(sim.task_state(2), TaskState::Running);
            assert_eq!(decision(&sim, "D-1").drafts_ordered, 1);
            assert_eq!(
                decision(&sim, "D-1").holds,
                [Hold {
                    why: HeldFor::Steer {
                        by,
                        proposal: words(WHY_NOT)
                    },
                    at: sim.clock,
                    on: vec![(TaskId(2), sim.clock)],
                    released: None,
                }]
            );
            assert_eq!(fold(&sim.log), sim.state);
        }
    }
}

/// The row has the priority of the most urgent task that waits for the decision.
#[test]
fn the_row_of_a_steer_is_as_urgent_as_the_work_that_waits() {
    let mut sim = asked();
    sim.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        priority: Priority::P0,
        ..without_area(2)
    }));

    give(&mut sim, steer("D-1", Person::Driver));

    assert_eq!(sim.state.tasks[&TaskId(3)].priority, Priority::P0);
}

/// T-1 runs for GL-3, which takes no tasks any more (F11-J28).
#[test]
fn the_row_of_a_steer_is_maintenance_when_the_goal_of_its_subject_was_withdrawn() {
    let mut sim = asked();
    sim.input(goal_withdrawn(3));

    give(&mut sim, steer("D-1", Person::Driver));

    assert_eq!(sim.state.tasks[&TaskId(2)].goal, None);
    assert_eq!(sim.task_state(2), TaskState::Running);
}

/// The hold ends with the row, and the new draft is ordered in the same pass. With the
/// gate open its default applies, and with the gate shut it waits for a person.
#[test]
fn the_end_of_the_research_orders_a_draft_and_a_default_waits_for_that() {
    for (defaults_apply, after) in [
        (false, DecisionState::Open),
        (true, DecisionState::Defaulted),
    ] {
        let mut sim = asked_with(config_with_frontier(), defaults_apply);
        give(&mut sim, steer("D-1", Person::Driver));

        let decisions = found(&mut sim, 2, "A database takes a server.");

        assert_eq!(sim.task_state(2), DONE);
        assert_eq!(
            on_decisions(&decisions),
            [&released("D-1", 2, ReleaseOutcome::Done)]
        );
        let released_at = sim.clock;
        let d1 = decision(&sim, "D-1");
        assert_eq!((&d1.state, d1.drafts_ordered), (&DecisionState::Open, 2));
        assert_eq!(d1.ordered_by, [(2, Person::Driver)].into());
        assert_eq!(d1.dates.ordered, [(2, released_at)].into());
        assert_eq!(d1.awaited_draft(), Some(2));
        assert_eq!(
            d1.holds[0].released,
            Some(Released {
                at: released_at,
                outcome: ReleaseOutcome::Done,
                draft_no: Some(2),
            })
        );
        assert_eq!(d1.holds[0].done(), Some((TaskId(2), 2)));

        draft(&mut sim, "D-1", 2, &offers(&["C", "A"]));
        assert_eq!(state_of(&sim, "D-1"), after);
        assert_eq!(fold(&sim.log), sim.state);
    }
}

/// Nobody looked into it, so the old options are all there is.
#[test]
fn a_research_row_that_is_dropped_opens_the_decision_with_no_new_draft() {
    for by in [Person::User, Person::Driver] {
        let mut sim = asked();
        give(&mut sim, steer("D-1", by));

        let decisions = put(&mut sim, 2, BY_USER);

        assert_eq!(
            on_decisions(&decisions),
            [&released("D-1", 2, ReleaseOutcome::Dropped)]
        );
        let d1 = decision(&sim, "D-1");
        assert_eq!((&d1.state, d1.drafts_ordered), (&DecisionState::Open, 1));
        assert_eq!(d1.holds[0].done(), None);
        assert_eq!(
            sim.state.admit(&steer("D-1", by)),
            Ok(()),
            "it can be proposed again"
        );
    }
}

/// `core task drop` ends the wait of a decision, whatever the row does.
#[test]
fn dropping_a_waiting_research_row_ends_the_hold() {
    let mut sim = asked_with(config_with_complex(None), true);
    give(&mut sim, steer("D-1", Person::Driver));
    let drop = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "no model for it".into(),
    });

    give(&mut sim, drop);

    assert_eq!(state_of(&sim, "D-1"), DecisionState::Open);
}

/// Without a model for research the row waits, and an alert says so.
#[test]
fn a_config_without_a_frontier_model_holds_the_row_with_an_alert() {
    let mut sim = asked_with(config_with_complex(None), true);

    give(&mut sim, steer("D-1", Person::Driver));

    let alert = Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Task { task_id: TaskId(2) },
        detail: "`tiers.frontier` names no runtime".into(),
    };
    assert!(sim.state.alerts.contains(&alert), "{:?}", sim.state.alerts);
    assert_eq!(state_of(&sim, "D-1"), held_on(2));

    sim.boot(config_with_frontier());
    sim.input(host());
    found(&mut sim, 2, "It takes a server.");
    assert_eq!(decision(&sim, "D-1").awaited_draft(), Some(2));
}

/// The command is taken, and nothing starts before the STOP ends.
#[test]
fn a_hard_stop_holds_the_research_row_and_the_decision_waits() {
    let mut sim = asked();
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: sim.clock + Span::hours(1),
        reason: "look first".into(),
    }));

    let decisions = give(&mut sim, steer("D-1", Person::User));

    assert!(!names(&decisions).contains(&"attempt.created"));
    assert_eq!(state_of(&sim, "D-1"), held_on(2));
    assert!(matches!(sim.task_state(2), TaskState::Queued { .. }));

    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));
    assert_eq!(sim.task_state(2), TaskState::Running);
    sim.assert_no_launch_under_a_hard_stop();
}

/// F2-J87: the driver cannot end the drafter whose draft the user ordered. The end of
/// the hold would order a newer one.
#[test]
fn the_driver_cannot_hold_a_decision_while_a_draft_of_the_user_is_to_come() {
    let mut sim = asked();
    sim.input(EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: "D-1".into(),
        by: Person::User,
    }));
    sim.input(waiting(2, &[], &[]));

    for (command, again) in [
        (
            steer("D-1", Person::Driver),
            "core decision steer D-1 \"<proposal>\"",
        ),
        (
            defer("D-1", 2, Person::Driver),
            "core decision defer D-1 --until T-2",
        ),
    ] {
        assert_eq!(
            refusal(&sim, &command),
            format!(
                "the user ordered draft 2 of D-1, and its drafter has not finished, so the driver \
                 cannot hold D-1. D-1 is not rated yet: the drafter of draft 2 has not finished, \
                 and what it finds can still make this the user's decision. Wait for the draft, \
                 or ask the user to run `{again}` with the user's own token"
            )
        );
    }
    assert_eq!(sim.state.admit(&steer("D-1", Person::User)), Ok(()));

    draft(&mut sim, "D-1", 2, &moderate());
    assert_eq!(sim.state.admit(&steer("D-1", Person::Driver)), Ok(()));
}

/// The same draft is no way round it once its drafter failed: then nothing comes.
#[test]
fn a_failed_draft_of_the_user_stops_no_hold_of_the_driver() {
    let mut sim = asked();
    sim.input(EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: "D-1".into(),
        by: Person::User,
    }));
    fail_drafter(&mut sim, 2);

    assert_eq!(sim.state.admit(&steer("D-1", Person::Driver)), Ok(()));
}

fn fail_drafter(sim: &mut Sim, draft_no: u32) {
    while decision(sim, "D-1").awaited_draft() == Some(draft_no) && !told(sim).iter().any(is_failed)
    {
        let at = start_drafter(sim, "D-1", draft_no);
        sim.input(death(at, Cause::InvalidResult));
    }
}

fn is_failed(alert: &Alert) -> bool {
    alert.kind == AlertKind::DecisionDraftFailed
}

fn told(sim: &Sim) -> Vec<Alert> {
    sim.state.alerts.clone()
}

type End = fn(&mut Sim) -> Vec<EventBody>;

/// F2-J86 and F2-J147. A draft of the user's decision keeps every option, unless the
/// user ordered it.
#[test]
fn a_draft_after_a_hold_keeps_the_options_of_the_users_decision() {
    let missing = "there is no option \"A\", which a new draft has to keep under this `id`; there \
                   is no option \"B\", which a new draft has to keep under this `id`";
    let end_of_research = |sim: &mut Sim| found(sim, 2, "It takes a server.");
    let end_of_task = |sim: &mut Sim| put(sim, 2, DONE);
    let cases: [(EventBody, End, Option<&str>); 4] = [
        (steer("D-1", Person::Driver), end_of_research, Some(missing)),
        (defer("D-1", 2, Person::Driver), end_of_task, Some(missing)),
        (steer("D-1", Person::User), end_of_research, None),
        (defer("D-1", 2, Person::User), end_of_task, None),
    ];
    for (command, end, refusal) in cases {
        let mut sim = asked();
        sim.input(EventBody::DecisionMarkedFundamental(marked(
            "D-1",
            "x",
            Person::Driver,
        )));
        if matches!(command, EventBody::DecisionDeferred(_)) {
            sim.input(waiting(2, &[], &[]));
        }
        give(&mut sim, command);
        end(&mut sim);

        let decisions = draft(&mut sim, "D-1", 2, &offers(&["C", "D"]));

        assert_eq!(refused(&decisions), refusal);
    }
}

// ---------- defer ----------

#[test]
fn a_deferral_holds_until_the_task_is_done_and_then_orders_a_draft() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));

    let decisions = give(&mut sim, defer("D-1", 2, Person::User));

    assert_eq!(
        on_decisions(&decisions),
        [&held("D-1", 2, HoldCause::Deferred)]
    );
    assert_eq!(sim.state.tasks.len(), 2);
    assert_eq!(state_of(&sim, "D-1"), held_on(2));
    let why = &decision(&sim, "D-1").holds[0].why;
    assert_eq!(
        *why,
        HeldFor::Defer {
            by: Person::User,
            until: TaskId(2)
        }
    );

    let ended = put(&mut sim, 2, DONE);
    assert_eq!(
        on_decisions(&ended),
        [&released("D-1", 2, ReleaseOutcome::Done)]
    );
    assert_eq!(decision(&sim, "D-1").ordered_by, [(2, Person::User)].into());
}

/// A task in any repo can be waited for.
#[test]
fn a_decision_can_wait_for_a_task_of_another_repo() {
    let mut sim = asked();
    let mut enrolled = enrol_repo();
    if let EventBody::RepoEnrolled(e) = &mut enrolled {
        e.repo = "acme/other".into();
    }
    sim.input(enrolled);
    let mut row = waiting(2, &[], &[]);
    if let EventBody::TaskCreated(e) = &mut row {
        e.repo = "acme/other".into();
    }
    sim.input(row);

    give(&mut sim, defer("D-1", 2, Person::Driver));
    put(&mut sim, 2, DONE);

    assert_eq!(decision(&sim, "D-1").awaited_draft(), Some(2));
}

/// One end releases both, in the order of their ids.
#[test]
fn two_decisions_can_wait_for_one_task() {
    let mut sim = asked();
    ask(&mut sim, "D-2");
    sim.input(waiting(2, &[], &[]));
    give(&mut sim, defer("D-2", 2, Person::Driver));
    give(&mut sim, defer("D-1", 2, Person::Driver));

    let decisions = put(&mut sim, 2, DONE);

    assert_eq!(
        on_decisions(&decisions),
        [
            &released("D-1", 2, ReleaseOutcome::Done),
            &released("D-2", 2, ReleaseOutcome::Done)
        ]
    );
}

/// Each of them would end the hold at once, or never.
#[test]
fn a_task_that_ended_or_waits_for_the_decision_cannot_be_waited_for() {
    let mut sim = asked();
    ask(&mut sim, "D-2");
    // T-2 needs it, T-3 waits for T-2, and T-4 waits for D-2, which waits for T-3.
    sim.input(waiting(2, &[], &["D-1"]));
    sim.input(waiting(3, &[2], &[]));
    sim.input(waiting(4, &[], &["D-2"]));
    give(&mut sim, defer("D-2", 3, Person::Driver));
    for (n, state) in [
        (5, DONE),
        (6, BY_USER),
        (7, finished_by(8)),
        (9, duplicate_of(7)),
        (10, finished_by(5)),
        (11, duplicate_of(6)),
        (12, finished_by(3)),
    ] {
        sim.input(waiting(n, &[], &[]));
        if n == 7 {
            sim.input(waiting(8, &[], &[]));
        }
        put(&mut sim, n, state);
    }
    let circle = |n| {
        format!(
            "T-{n} waits for D-1 itself, by its own needs or through other tasks, so neither would \
             ever go on. Name another task"
        )
    };
    for (until, why) in [
        (2, circle(2)),
        (3, circle(3)),
        (4, circle(4)),
        (
            5,
            "T-5 is done already, so D-1 has nothing to wait for".to_owned(),
        ),
        (
            6,
            "T-6 has ended, and no task does its work, so D-1 cannot wait for it".to_owned(),
        ),
        (
            7,
            "T-8 goes on with the work of T-7. Name that one".to_owned(),
        ),
        (
            9,
            "T-8 goes on with the work of T-9. Name that one".to_owned(),
        ),
        (
            10,
            "T-10 handed its work to T-5, which is done already, so D-1 has nothing to wait for"
                .to_owned(),
        ),
        (
            11,
            "T-11 handed its work to T-6, which has ended, and no task does its work, so D-1 \
             cannot wait for it"
                .to_owned(),
        ),
        (
            12,
            "T-12 handed its work to T-3, which waits for D-1 itself, by its own needs or through \
             other tasks, so neither would ever go on. Name another task"
                .to_owned(),
        ),
        (
            99,
            "T-99 is not a task, so D-1 cannot wait for it".to_owned(),
        ),
    ] {
        let told = refusal(&sim, &defer("D-1", until, Person::Driver));
        assert_eq!(
            told,
            format!(
                "{why}. D-1 is the driver's decision. It is open. Not started before the answer: \
                 T-2. To answer it, run `core decision answer D-1 --draft 1 --option <option>`"
            )
        );
    }
    assert_eq!(sim.state.admit(&defer("D-1", 8, Person::Driver)), Ok(()));
}

/// The command would be refused for the user too, so nobody is sent to the user with it.
#[test]
fn a_task_that_cannot_be_waited_for_is_told_before_whose_turn_it_is() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));
    put(&mut sim, 2, DONE);
    give(
        &mut sim,
        EventBody::DecisionRedraftRequested(DecisionRedraft {
            decision_id: "D-1".into(),
            by: Person::User,
        }),
    );

    let gone = refusal(&sim, &defer("D-1", 99, Person::Driver));
    let ended = refusal(&sim, &defer("D-1", 2, Person::Driver));
    let unknown = refusal(&sim, &defer("D-9", 99, Person::Driver));

    assert!(
        gone.starts_with("T-99 is not a task, so D-1 cannot wait for it. "),
        "{gone}"
    );
    assert!(
        ended.starts_with("T-2 is done already, so D-1 has nothing to wait for. "),
        "{ended}"
    );
    for told in [gone, ended] {
        assert!(!told.contains("core decision defer"), "{told}");
    }
    assert_eq!(
        unknown,
        "unknown decision D-9: the core has no decision with this id"
    );
}

/// Until another option can replace a default, the new draft could only be answered with
/// the option that a mark took back (F2-J151).
#[test]
fn a_decision_whose_default_a_mark_stopped_cannot_be_held() {
    let mut sim = asked();
    draft_of_a_default(&mut sim);
    sim.input(waiting(2, &[], &[]));
    let mark =
        EventBody::DecisionMarkedFundamental(marked("D-3", "it sets the API", Person::Driver));
    give(&mut sim, mark);
    assert_eq!(state_of(&sim, "D-3"), DecisionState::Open);

    for (by, to_answer) in [
        (
            Person::User,
            "run `core decision answer D-3 --draft 1 --option A`",
        ),
        (
            Person::Driver,
            "ask the user to run `core decision answer D-3 --draft 1 --option A` with the user's \
             own token",
        ),
    ] {
        for command in [steer("D-3", by), defer("D-3", 2, by)] {
            let told = refusal(&sim, &command);
            let end = format!(
                " Only that option can be chosen now, so a new draft would change nothing. To \
                 choose it, {to_answer}"
            );
            assert!(
                told.starts_with(
                    "D-3 cannot wait for a task: option \"A\" was the default of D-3, and it waits \
                     for the user's answer. D-3 is the user's decision"
                ),
                "{told}"
            );
            assert!(told.ends_with(&end), "{told}");
        }
    }
}

/// A need that is met holds nothing up, so no circle goes through it.
#[test]
fn a_task_whose_need_is_met_can_be_waited_for() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &["D-1"]));
    ask(&mut sim, "D-2");
    give(&mut sim, answered("D-1", 1, "A", Person::User));

    assert_eq!(sim.state.admit(&defer("D-2", 2, Person::Driver)), Ok(()));
}

// ---------- what a held decision takes ----------

#[test]
fn a_held_decision_takes_an_answer_and_no_other_hold_or_draft() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));
    give(&mut sim, defer("D-1", 2, Person::Driver));

    for command in [
        steer("D-1", Person::User),
        defer("D-1", 2, Person::User),
        steer("D-1", Person::Driver),
    ] {
        assert_eq!(
            refusal(&sim, &command),
            "D-1 waits for T-2 already, and it can wait for one task at a time. D-1 is the \
             driver's decision. A new draft is ordered when T-2 is done. To answer it before \
             that, run `core decision answer D-1 --draft 1 --option <option>`"
        );
    }
    let why = refusal(&sim, &redraft("D-1"));
    assert!(why.contains("T-2"), "{why}");

    give(&mut sim, answered("D-1", 1, "B", Person::Driver));
    assert!(decision(&sim, "D-1").is_closed());
    let later = put(&mut sim, 2, DONE);
    assert_eq!(on_decisions(&later), Vec::<&EventBody>::new());
}

#[test]
fn a_decision_without_a_draft_or_with_a_default_cannot_be_held() {
    let mut sim = asked();
    sim.input(raised("D-2"));
    let mut failed = sim_with_a_failed_first_draft();
    draft_of_a_default(&mut sim);

    assert_eq!(
        refusal(&sim, &steer("D-2", Person::User)),
        "D-2 has no draft yet, so there is nothing to hold. D-2 is not rated yet: the drafter of \
         draft 1 has not finished, and what it finds can still make this the user's decision. \
         Wait for the draft"
    );
    assert_eq!(
        refusal(&failed, &steer("D-1", Person::User)),
        "D-1 has no draft yet, so there is nothing to hold. D-1 is not rated yet: the drafter of \
         draft 1 failed, and only a new draft can rate it. To order a new draft, run `core \
         decision redraft D-1`"
    );
    give(&mut failed, redraft("D-1"));
    assert_eq!(
        refusal(&sim, &steer("D-3", Person::Driver)),
        "D-3 cannot wait for a task while its default applies: option \"A\" is the default of \
         D-3 and applies now. D-3 is the driver's decision. To keep it, run `core decision answer D-3 --draft 1 \
         --option A`. To stop it and give the decision to the user, run `core decision \
         mark-fundamental D-3 --reason <why>`"
    );
    give(&mut sim, answered("D-1", 1, "A", Person::User));
    assert!(refusal(&sim, &steer("D-1", Person::User)).starts_with("D-1 is closed: "));
}

fn sim_with_a_failed_first_draft() -> Sim {
    let mut sim = Sim::ready_with(config_with_frontier());
    sim.input(raised("D-1"));
    fail_drafter(&mut sim, 1);
    sim
}

fn draft_of_a_default(sim: &mut Sim) {
    sim.input(raised("D-3"));
    draft(sim, "D-3", 1, &offers(&["A", "B"]));
    assert_eq!(state_of(sim, "D-3"), DecisionState::Defaulted);
}

/// The task goes on after the answer, and a person has to hear of that.
#[test]
fn a_research_row_that_nobody_waits_for_is_named_after_the_answer() {
    let mut sim = asked_with(config_with_complex(None), true);
    give(&mut sim, steer("D-1", Person::Driver));
    let goes_on = |sim: &Sim| sim.state.still_looking_into(&"D-1".into());
    let nobody = "T-2 still looks into the proposal for D-1, and nobody waits for that any more";

    give(&mut sim, answered("D-1", 1, "A", Person::Driver));

    assert_eq!(
        goes_on(&sim),
        Some(format!(
            "{nobody}. To end it, run `core task drop T-2 --reason <why>`"
        ))
    );
    sim.boot(config_with_frontier());
    sim.input(host());
    assert_eq!(goes_on(&sim), Some(format!("{nobody}. It ends by itself")));
    found(&mut sim, 2, "It takes a server.");
    assert_eq!(goes_on(&sim), None);
    assert_eq!(decision(&sim, "D-1").drafts_ordered, 1);
}

/// The page of D-1 for the driver, with each line as the core has it.
fn page(sim: &Sim) -> String {
    let reader = Reader {
        person: Person::Driver,
        defaults_apply: false,
        time: |at| at.0.to_string(),
    };
    let page = sim.state.decision_page(&"D-1".into(), reader);
    format!("{:?}", page.expect("a page"))
}

#[test]
fn the_page_says_when_the_drafter_of_the_findings_failed() {
    let mut sim = asked();
    give(&mut sim, steer("D-1", Person::Driver));
    found(&mut sim, 2, "It takes a server.");
    let is_said = |sim: &Sim, draft_2: &str| {
        page(sim).contains(&format!(
            "T-2 looked into a proposal first. {draft_2}. What it left"
        ))
    };
    assert!(is_said(
        &sim,
        "Draft 2 is to be made from that, and is not written yet"
    ));

    fail_drafter(&mut sim, 2);

    assert!(is_said(
        &sim,
        "Draft 2 was to be made from that, and its drafter failed"
    ));
}

/// The drop of the row would open D-2 with nothing found, and T-3 would never start.
#[test]
fn a_research_row_that_other_work_waits_for_is_not_offered_to_be_dropped() {
    let mut sim = asked_with(config_with_complex(None), true);
    ask(&mut sim, "D-2");
    give(&mut sim, steer("D-1", Person::Driver));
    sim.input(waiting(3, &[2], &[]));
    sim.input(waiting(4, &[3], &[]));
    give(&mut sim, defer("D-2", 2, Person::Driver));
    let goes_on = |sim: &Sim| sim.state.still_looking_into(&"D-1".into());
    let still = "T-2 still looks into the proposal for D-1";
    let to_go_on = "To go on without it";
    let others = "Other work waits for T-2 too: D-2, T-3.";
    assert!(page(&sim).contains(others) && !page(&sim).contains(to_go_on));

    give(&mut sim, answered("D-1", 1, "A", Person::Driver));

    assert_eq!(
        goes_on(&sim),
        Some(format!("{still}. Other work waits for T-2: D-2, T-3"))
    );
    put(&mut sim, 3, BY_USER);
    assert_eq!(
        goes_on(&sim),
        Some(format!("{still}. Other work waits for T-2: D-2"))
    );
    give(&mut sim, answered("D-2", 1, "A", Person::Driver));
    assert_eq!(
        goes_on(&sim),
        Some(format!(
            "{still}, and nobody waits for that any more. To end it, run `core task drop T-2 \
             --reason <why>`"
        ))
    );
}

/// D-2 has no draft yet, and is held on the task as soon as it has one.
#[test]
fn a_question_that_names_the_research_row_waits_for_it_before_its_first_draft() {
    let mut sim = asked_with(config_with_complex(None), true);
    give(&mut sim, steer("D-1", Person::Driver));
    sim.input(waiting(3, &[], &[]));
    sim.input(named(2, "D-2"));
    sim.input(named(3, "D-3"));
    give(&mut sim, answered("D-1", 1, "A", Person::Driver));
    let goes_on = |sim: &Sim| sim.state.still_looking_into(&"D-1".into());
    let others = |others: &str| {
        Some(format!(
            "T-2 still looks into the proposal for D-1. Other work waits for T-2: {others}"
        ))
    };

    assert_eq!(goes_on(&sim), others("D-2"));
    // The hold of D-3 will go on to T-2.
    put(&mut sim, 3, duplicate_of(2));
    assert_eq!(goes_on(&sim), others("D-2, D-3"));
    draft(&mut sim, "D-2", 1, &moderate());
    assert_eq!(goes_on(&sim), others("D-2, D-3"));
}

// ---------- the task hands its work on ----------

#[test]
fn a_hold_follows_the_task_that_goes_on_with_the_work() {
    for hand_on in [finished_by, duplicate_of] {
        let mut sim = asked();
        for n in 2..=5 {
            sim.input(waiting(n, &[], &[]));
        }
        give(&mut sim, defer("D-1", 2, Person::Driver));
        // T-3 has handed its work on before, so the hold goes on to T-4 at once.
        put(&mut sim, 3, hand_on(4));

        let moved = put(&mut sim, 2, hand_on(3));

        assert_eq!(
            on_decisions(&moved),
            [&held("D-1", 4, HoldCause::TriggerMoved)]
        );
        put(&mut sim, 4, hand_on(5));
        assert_eq!(state_of(&sim, "D-1"), held_on(5));
        let hold = &decision(&sim, "D-1").holds;
        let on: Vec<u64> = hold[0].on.iter().map(|(n, _)| n.0).collect();
        assert_eq!((hold.len(), on), (1, vec![2, 4, 5]));
        let ended = put(&mut sim, 5, DONE);
        assert_eq!(
            on_decisions(&ended),
            [&released("D-1", 5, ReleaseOutcome::Done)]
        );
        assert_eq!(decision(&sim, "D-1").drafts_ordered, 2);
    }
}

/// Two tasks that were each dropped as a duplicate of the other do no work.
#[test]
fn a_hold_on_tasks_that_name_each_other_ends_as_dropped() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));
    sim.input(waiting(3, &[], &[]));
    put(&mut sim, 3, duplicate_of(2));
    give(&mut sim, defer("D-1", 2, Person::Driver));

    let decisions = put(&mut sim, 2, duplicate_of(3));

    assert_eq!(
        on_decisions(&decisions),
        [&released("D-1", 2, ReleaseOutcome::Dropped)]
    );
}

/// The research row of a steer is dropped, because a worker task does that already.
#[test]
fn a_steer_goes_on_with_the_task_that_its_row_repeats() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));
    give(&mut sim, steer("D-1", Person::Driver));

    put(&mut sim, 3, duplicate_of(2));
    assert_eq!(state_of(&sim, "D-1"), held_on(2));
    put(&mut sim, 2, DONE);

    let d1 = decision(&sim, "D-1");
    assert_eq!(d1.holds[0].done(), Some((TaskId(2), 2)));
}

// ---------- a circle ----------

/// The task came to wait for the decision after the hold began.
#[test]
fn a_hold_ends_when_its_task_comes_to_wait_for_the_decision() {
    // T-2 hands its work to a row that needs D-1, or to one that waits for such a row.
    for (n, deps, needs) in [(4, &[][..], &["D-1"][..]), (5, &[4], &[])] {
        let mut sim = asked();
        sim.input(waiting(2, &[], &[]));
        sim.input(waiting(4, &[], &["D-1"]));
        if n == 5 {
            sim.input(waiting(n, deps, needs));
        }
        give(&mut sim, defer("D-1", 2, Person::Driver));

        let decisions = put(&mut sim, 2, finished_by(n));

        assert_eq!(
            on_decisions(&decisions),
            [&released("D-1", 2, ReleaseOutcome::Cycle)]
        );
        let d1 = decision(&sim, "D-1");
        assert_eq!((&d1.state, d1.drafts_ordered), (&DecisionState::Open, 1));
        assert_eq!(d1.holds[0].done(), None);
    }
}

/// T-4 needs D-1, whose default applies in the same pass, but only after the hold ended.
#[test]
fn a_circle_ends_the_hold_also_when_a_default_then_ends_the_circle() {
    let mut sim = Sim::ready_with(config_with_frontier());
    sim.input(waiting(2, &[], &[]));
    sim.input(raised_until(2));
    sim.input(waiting(4, &[], &["D-1"]));
    draft(&mut sim, "D-1", 1, &offers(&["A", "B"]));
    assert_eq!(state_of(&sim, "D-1"), held_on(2));

    let decisions = put(&mut sim, 2, finished_by(4));

    let on_it = on_decisions(&decisions);
    assert_eq!(on_it[0], &released("D-1", 2, ReleaseOutcome::Cycle));
    assert_eq!(on_it[1].type_name(), "decision.defaulted");
}

/// T-3 waits for T-2. Then T-2 hands its work to T-4, which needs the decision: the
/// task that D-1 waits for has not ended, and waits for D-1 all the same.
#[test]
fn a_hold_ends_when_a_task_behind_its_own_comes_to_wait_for_the_decision() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &[]));
    sim.input(waiting(3, &[2], &[]));
    sim.input(waiting(4, &[], &["D-1"]));
    give(&mut sim, defer("D-1", 3, Person::Driver));

    let decisions = put(&mut sim, 2, finished_by(4));

    assert_eq!(
        on_decisions(&decisions),
        [&released("D-1", 3, ReleaseOutcome::Cycle)]
    );
}

/// D-1 waits for T-2, which needs D-2. D-2 would come to wait for T-3, which needs D-1.
/// So the wait of D-2 ends, and that of D-1 goes on.
#[test]
fn two_holds_never_close_a_circle() {
    let mut sim = asked();
    ask(&mut sim, "D-2");
    sim.input(waiting(2, &[], &["D-2"]));
    sim.input(waiting(3, &[], &["D-1"]));
    sim.input(waiting(4, &[], &[]));
    give(&mut sim, defer("D-1", 2, Person::Driver));
    assert!(refusal(&sim, &defer("D-2", 3, Person::Driver)).starts_with("T-3 waits for D-2"));

    give(&mut sim, defer("D-2", 4, Person::Driver));
    let decisions = put(&mut sim, 4, finished_by(3));

    assert_eq!(
        on_decisions(&decisions),
        [&released("D-2", 4, ReleaseOutcome::Cycle)]
    );
    assert_eq!(state_of(&sim, "D-1"), held_on(2));
}

// ---------- a question that comes with a hold ----------

/// A question that names T-`n` as the task that has to end first.
fn named(n: u64, id: &str) -> EventBody {
    EventBody::DecisionRaised(DecisionRaised {
        held_until: Some(TaskId(n)),
        ..question(id)
    })
}

fn raised_until(n: u64) -> EventBody {
    named(n, "D-1")
}

/// The draft would apply by itself, and the hold begins in the same pass.
#[test]
fn a_question_that_names_a_task_is_held_with_its_first_draft() {
    let mut sim = Sim::ready_with(config_with_frontier());
    sim.input(waiting(1, &[], &[]));
    sim.input(raised_until(1));
    assert_eq!(state_of(&sim, "D-1"), DecisionState::Raised);

    let decisions = draft(&mut sim, "D-1", 1, &offers(&["A", "B"]));

    let of_it = on_decisions(&decisions);
    assert_eq!(of_it[0].type_name(), "decision.posted");
    assert_eq!(of_it[1..], [&held("D-1", 1, HoldCause::Posted)]);
    assert_eq!(state_of(&sim, "D-1"), held_on(1));
    let d1 = decision(&sim, "D-1");
    assert_eq!(d1.holds[0].why, HeldFor::Question);

    put(&mut sim, 1, DONE);
    let d1 = decision(&sim, "D-1");
    assert_eq!((d1.drafts_ordered, d1.ordered_by.len()), (2, 0));
    // It is not held once more.
    draft(&mut sim, "D-1", 2, &offers(&["A", "B"]));
    assert_eq!(state_of(&sim, "D-1"), DecisionState::Defaulted);
}

/// The first draft lacks what the task left, so the hold begins and ends at once.
#[test]
fn a_task_that_ended_before_the_first_draft_still_decides_what_comes_next() {
    for (end, outcome, after, ordered) in [
        (DONE, ReleaseOutcome::Done, DecisionState::Open, 2),
        (
            BY_USER,
            ReleaseOutcome::Dropped,
            DecisionState::Defaulted,
            1,
        ),
    ] {
        let mut sim = Sim::ready_with(config_with_frontier());
        sim.input(waiting(1, &[], &[]));
        sim.input(raised_until(1));
        put(&mut sim, 1, end);

        let decisions = draft(&mut sim, "D-1", 1, &offers(&["A", "B"]));

        let of_it = on_decisions(&decisions);
        assert_eq!(
            of_it[1..3],
            [
                &held("D-1", 1, HoldCause::Posted),
                &released("D-1", 1, outcome)
            ]
        );
        let d1 = decision(&sim, "D-1");
        assert_eq!((&d1.state, d1.drafts_ordered), (&after, ordered));
    }
}

/// F2-J147: nobody ordered this draft, so it takes nothing away from the user.
#[test]
fn a_draft_after_the_hold_of_a_question_keeps_the_options_of_the_users_decision() {
    let mut sim = Sim::ready_with(config_with_frontier());
    sim.input(waiting(1, &[], &[]));
    sim.input(raised_until(1));
    draft(&mut sim, "D-1", 1, &offers(&["A", "B"]));
    sim.input(EventBody::DecisionMarkedFundamental(marked(
        "D-1",
        "x",
        Person::Driver,
    )));
    put(&mut sim, 1, DONE);

    let decisions = draft(&mut sim, "D-1", 2, &offers(&["A", "C"]));

    assert_eq!(
        refused(&decisions),
        Some("there is no option \"B\", which a new draft has to keep under this `id`")
    );
}

// ---------- the alert of a failed draft ----------

fn draft_failed(sim: &Sim) -> Vec<String> {
    let alerts = told(sim).into_iter().filter(is_failed);
    alerts.map(|alert| alert.detail).collect()
}

/// F2-J148. The way to a new draft is another one while the decision is held.
#[test]
fn the_alert_of_a_failed_draft_names_the_way_that_is_open_now() {
    let mut sim = asked();
    sim.input(redraft("D-1"));
    fail_drafter(&mut sim, 2);
    let job = sim
        .state
        .jobs
        .values()
        .find(|job| job.state == JobState::Failed);
    let job = job.expect("a failed job").job_id;
    let text = |way: &str| {
        vec![format!(
            "draft 2 was not written, so D-1 has no new draft. {way}. {job} failed after 3 counted \
             deaths"
        )]
    };
    let to_order = text("To order a new draft, run `core decision redraft D-1`");
    assert_eq!(draft_failed(&sim), to_order);
    sim.input(waiting(2, &[], &[]));
    sim.input(waiting(3, &[], &[]));

    give(&mut sim, defer("D-1", 2, Person::Driver));
    assert_eq!(
        draft_failed(&sim),
        text("A new draft is ordered when T-2 is done")
    );
    put(&mut sim, 2, finished_by(3));
    assert_eq!(
        draft_failed(&sim),
        text("A new draft is ordered when T-3 is done")
    );
    let mut dropped = Sim::ready();
    dropped.state = sim.state.clone();
    dropped.clock = sim.clock;
    put(&mut dropped, 3, BY_USER);
    assert_eq!(draft_failed(&dropped), to_order);
    let ended = put(&mut sim, 3, DONE);
    assert_eq!(draft_failed(&sim), Vec::<String>::new());
    // It is not told once more for the new draft, which has not failed.
    let of_it = ended.iter().filter(|body| {
        matches!(body, EventBody::AlertCleared(alert) | EventBody::AlertRaised(alert) if is_failed(alert))
    });
    let of_it: Vec<&str> = of_it.map(EventBody::type_name).collect();
    assert_eq!(of_it, ["alert.cleared"]);
}

// ---------- what is stored ----------

#[test]
fn the_events_of_a_hold_are_stored_with_these_words() {
    let stored = |body: EventBody| {
        let envelope = body.to_envelope();
        let whole = serde_json::to_value(&envelope).expect("JSON");
        assert_eq!(serde_json::from_value(whole).ok(), Some(body));
        (envelope.payload, envelope.version)
    };
    assert_eq!(
        stored(steer("D-1", Person::User)),
        (
            json!({"decision_id": "D-1", "proposal": WHY_NOT, "by": "user"}),
            1
        )
    );
    assert_eq!(
        stored(defer("D-1", 2, Person::Driver)),
        (
            json!({"decision_id": "D-1", "until": "T-2", "by": "driver"}),
            1
        )
    );
    for (cause, word) in [
        (HoldCause::Posted, "posted"),
        (HoldCause::Steered, "steered"),
        (HoldCause::Deferred, "deferred"),
        (HoldCause::TriggerMoved, "trigger-moved"),
    ] {
        let payload = json!({"decision_id": "D-1", "until": "T-2", "cause": word});
        assert_eq!(stored(held("D-1", 2, cause)), (payload, 1));
    }
    for (outcome, word) in [
        (ReleaseOutcome::Done, "done"),
        (ReleaseOutcome::Dropped, "dropped"),
        (ReleaseOutcome::Cycle, "cycle"),
    ] {
        let payload = json!({"decision_id": "D-1", "trigger": "T-2", "outcome": word});
        assert_eq!(stored(released("D-1", 2, outcome)), (payload, 1));
    }
}

// ---------- events that fit no state ----------

fn fold_in(state: &mut State, body: EventBody) {
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
}

/// The rules make none of these. The fold keeps the state that it had.
#[test]
fn an_event_that_fits_no_hold_changes_nothing() {
    let mut open = asked();
    open.input(waiting(2, &[], &[]));
    let mut on_hold = asked();
    on_hold.input(waiting(2, &[], &[]));
    give(&mut on_hold, defer("D-1", 2, Person::Driver));
    let mut closed = asked();
    give(&mut closed, answered("D-1", 1, "A", Person::User));
    let causes = [
        HoldCause::Posted,
        HoldCause::Steered,
        HoldCause::Deferred,
        HoldCause::TriggerMoved,
    ];
    let holds = causes.map(|cause| held("D-1", 2, cause));
    let ends = [2, 3].map(|n| released("D-1", n, ReleaseOutcome::Done));
    let [posted, steered, deferred, moved] = holds.clone();
    let asks = [steer("D-1", Person::User), defer("D-1", 2, Person::User)];
    let unfitting = [
        (&open, vec![steered, deferred, moved, ends[0].clone()]),
        (
            &on_hold,
            [&[posted][..], &holds[1..3], &ends[1..], &asks].concat(),
        ),
        (&closed, [&holds[..], &ends, &asks].concat()),
    ];
    for (sim, events) in unfitting {
        for event in events {
            let mut state = sim.state.clone();
            fold_in(&mut state, event.clone());
            assert_eq!(state.decisions, sim.state.decisions, "{event:?}");
        }
    }
}

// ---------- the rows and the rules ----------

/// The row waits like every other one, and says why.
#[test]
fn a_row_that_needs_a_held_decision_goes_on_waiting_for_it() {
    let mut sim = asked();
    sim.input(waiting(2, &[], &["D-1"]));
    give(&mut sim, steer("D-1", Person::Driver));

    let hold = sim.state.tasks[&TaskId(2)].held.as_ref();
    let binding = hold.map(|held| held.binding.clone());
    assert_eq!(
        binding,
        Some(Binding::Needs {
            decisions: ["D-1".into()].into()
        })
    );
}
