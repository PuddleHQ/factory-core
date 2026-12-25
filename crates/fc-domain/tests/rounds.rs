//! Flow 1 §4 and flow 6 §3.5: the fix rounds that the core starts by itself for
//! a pull request that is blocked, red or in conflict, and when it asks for a
//! person instead.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const HEAD4: &str = "4444444444444444444444444444444444444444";
const HEAD5: &str = "5555555555555555555555555555555555555555";
const FAILED: Option<Conclusion> = Some(Conclusion::Failure);
const NO_MORE: &str = "no other one starts by itself";

/// GitHub shows pull request 7 now, with `ci` and `review` green but for
/// `change`.
fn show(sim: &mut Sim, sha: &str, change: impl FnOnce(&mut PrObserved)) -> Vec<EventBody> {
    let mut shown = seen(7, sha);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

fn show_red(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.checks[0].conclusion = FAILED)
}

fn show_conflict(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.mergeable = Mergeable::Conflicting)
}

/// Pull request 7 of T-1 is open at `HEAD`, on a repo that requires `ci` and
/// `review`.
fn opened() -> Sim {
    landing_on(&["ci", "review"])
}

/// `ci` failed on `HEAD`, and the run of T-2 has the round for it.
fn in_round_one() -> (Sim, AttemptRef) {
    let mut sim = opened();
    show_red(&mut sim, HEAD);
    let at = sim.current(2);
    sim.start(at);
    (sim, at)
}

/// The run of the round pushes `sha`, and `ci` fails there too.
fn next_red_head(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    repair(sim, sha);
    show_red(sim, sha)
}

/// Three rounds pushed a head each, and `ci` failed on the last one as well.
fn after_three_rounds() -> Sim {
    let mut sim = opened();
    show_red(&mut sim, HEAD);
    for sha in [HEAD2, HEAD3, HEAD4] {
        next_red_head(&mut sim, sha);
    }
    sim
}

/// The rows that repair a pull request, with the head that each is for.
fn rounds(sim: &Sim) -> Vec<(u64, &str)> {
    let rows = sim.state.tasks.values();
    rows.filter_map(|row| Some((row.task_id.0, row.fix_of.as_ref()?.head_sha.as_str())))
        .collect()
}

fn reason(sim: &Sim, n: u64) -> &FixReason {
    &sim.state.tasks[&TaskId(n)].fix_of.as_ref().unwrap().reason
}

fn alerts(sim: &Sim) -> Vec<(AlertKind, &str)> {
    let alerts = sim.state.alerts.iter();
    alerts
        .map(|alert| (alert.kind, alert.detail.as_str()))
        .collect()
}

/// Time passes in which nothing else happens, and the core decides 100 times.
fn a_hundred_passes(sim: &mut Sim) -> Vec<EventBody> {
    sim.wait(Span::secs(20 * 100))
}

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

fn slots(sim: &mut Sim, slots: u32) -> Vec<EventBody> {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host))
}

fn stop(sim: &mut Sim, scope: StopScope) {
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
}

/// The run `run_id` of `workflow` on the commit `sha` of `main` ended.
fn on_main(
    sim: &mut Sim,
    workflow: &str,
    sha: &str,
    run_id: u64,
    conclusion: Conclusion,
) -> Vec<EventBody> {
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: sha.into(),
        workflow: workflow.into(),
        conclusion,
        run_id,
    }))
}

// ---------- what starts a round ----------

#[test]
fn a_block_starts_one_round_in_its_own_pass_and_raises_nothing() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    let footprint = Footprint {
        files: vec!["src/a.rs".into()],
        area: "core".into(),
    };
    let goal = Some(GoalId::from("G-1"));
    let at = sim.start_row(TaskCreated {
        goal: goal.clone(),
        footprint: footprint.clone(),
        ..task(1, Priority::P2)
    });
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    show(&mut sim, HEAD, |_| {});

    let decisions = block(&mut sim, head(7, HEAD));

    let made: Vec<_> = decisions
        .iter()
        .filter(|event| event.type_name() == "task.created")
        .collect();
    let expected = EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(2),
        repo: REPO.into(),
        title: "fix round 1 of acme/widgets#7".into(),
        text: format!(
            "Repair acme/widgets#7, the pull request of T-1: the review V-1 blocks {HEAD}"
        ),
        kind: TaskKind::Fixer,
        goal,
        priority: Priority::P0,
        footprint,
        required_tags: ["linux".to_owned()].into(),
        deps: vec![],
        needs: vec![],
        source: TaskSource::Fix,
        fix_of: Some(FixOf {
            task_id: TaskId(1),
            repo: REPO.into(),
            pr: 7,
            head_sha: HEAD.into(),
            reason: FixReason::Block {
                judgment_id: JudgmentId(1),
            },
            checks: vec![],
        }),
        rulings: vec![],
    });
    assert_eq!(made, [&expected]);
    let names = names(&decisions);
    let jobs = names.iter().filter(|name| **name == "job.created");
    assert_eq!(jobs.count(), 1);
    assert!(!names.contains(&"alert.raised"), "{names:?}");
    sim.assert_replays();
}

/// The run gets every required check that failed, whatever the round is for.
/// The core's own verdict stands for `review`, so that is never one of them.
#[test]
fn each_reason_starts_a_round_that_names_the_failed_checks() {
    let checks = |sim: &mut Sim, change: fn(&mut PrObserved)| {
        show(sim, HEAD, |shown| {
            shown.checks[0].conclusion = FAILED;
            shown.checks[0].run_id = Some(71);
            shown.checks[1].conclusion = FAILED;
            shown.checks.push(Check {
                name: "optional".into(),
                required: false,
                conclusion: FAILED,
                run_id: Some(72),
            });
            change(shown);
        });
    };
    let [mut blocked, mut red, mut conflicting] = [opened(), opened(), opened()];
    // The red `main` holds the round for the checks until the verdict comes.
    on_main(&mut blocked, "ci", "b1", 5, Conclusion::Failure);
    checks(&mut blocked, |_| {});
    block_placed(&mut blocked, head(7, HEAD));
    checks(&mut red, |_| {});
    checks(&mut conflicting, |shown| {
        shown.mergeable = Mergeable::Conflicting;
    });

    let judgment_id = JudgmentId(1);
    assert_eq!(reason(&blocked, 2), &FixReason::Block { judgment_id });
    assert_eq!(reason(&red, 2), &FixReason::Checks);
    assert_eq!(reason(&conflicting, 2), &FixReason::Conflict);
    for sim in [&blocked, &red, &conflicting] {
        assert_eq!(rounds(sim), [(2, HEAD)]);
        let fix = sim.state.tasks[&TaskId(2)].fix_of.as_ref().unwrap();
        let failed = FailedCheck {
            name: GithubText::new("ci"),
            run_id: Some(71),
        };
        assert_eq!(fix.checks, [failed]);
    }
}

/// GitHub can name any number of checks, with names of any length.
#[test]
fn a_round_names_a_limited_number_of_checks_with_a_limited_name() {
    let mut sim = opened();

    show(&mut sim, HEAD, |shown| {
        shown.checks = (0..60)
            .map(|n| Check {
                name: format!("{n:0>600}"),
                ..check(FAILED)
            })
            .collect();
    });

    let fix = sim.state.tasks[&TaskId(2)].fix_of.as_ref().unwrap();
    assert_eq!(fix.checks.len(), 50);
    assert_eq!(fix.checks[49].name.as_str(), "0".repeat(500));
}

#[test]
fn two_pull_requests_get_their_rounds_in_one_pass() {
    let mut sim = opened();
    open_pr(&mut sim, 2, 8, HEAD2);
    on_main(&mut sim, "ci", "b1", 5, Conclusion::Failure);
    show_red(&mut sim, HEAD);
    let mut shown = seen(8, HEAD2);
    shown.checks[0].conclusion = FAILED;
    sim.input(observed(shown));
    assert_eq!(rounds(&sim), []);

    on_main(&mut sim, "ci", "b2", 6, Conclusion::Success);

    assert_eq!(rounds(&sim), [(3, HEAD), (4, HEAD2)]);
    let owner = |n| sim.state.tasks[&TaskId(n)].fix_of.as_ref().unwrap().task_id;
    assert_eq!([owner(3), owner(4)], [TaskId(1), TaskId(2)]);
}

/// Only a STOP on the repairs holds one (flow 4 §4).
#[test]
fn a_round_starts_and_runs_under_a_stop() {
    for scope in [StopScope::Hard, StopScope::Landing] {
        let mut sim = opened();
        stop(&mut sim, scope.clone());

        show_red(&mut sim, HEAD);

        let run = sim.state.attempt(sim.current(2));
        assert!(run.is_some_and(|run| run.state.is_live()), "{scope}");
    }
}

// ---------- one round for a head ----------

#[test]
fn the_same_answers_again_start_no_second_round() {
    let (mut sim, at) = in_round_one();

    let while_it_runs = [show_red(&mut sim, HEAD), a_hundred_passes(&mut sim)].concat();
    // The run ends without a push, and the head stays as it was.
    sim.input(death(at, Cause::Network));
    show_conflict(&mut sim, HEAD);
    show_red(&mut sim, HEAD);

    assert!(!names(&while_it_runs).contains(&"task.created"));
    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(alerts(&sim), []);
    sim.assert_replays();
}

/// GitHub answers late, and shows a head from before the round again. The round
/// for it is over, so it would find what is repaired already.
#[test]
fn a_head_that_comes_back_gets_no_round_again() {
    let (mut sim, _) = in_round_one();
    next_red_head(&mut sim, HEAD2);
    assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2)]);
    repair(&mut sim, HEAD3);

    show_red(&mut sim, HEAD2);
    show_red(&mut sim, HEAD);
    a_hundred_passes(&mut sim);
    show_red(&mut sim, HEAD2);

    assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2)]);
}

/// The run was stopped before it pushed, so the head is still that of T-1.
#[test]
fn a_head_whose_round_came_to_nothing_is_for_a_person() {
    let (mut sim, at) = in_round_one();
    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    show_red(&mut sim, HEAD);

    sim.input(death(at, Cause::Cancelled));

    assert_eq!(rounds(&sim), [(2, HEAD)]);
    let detail = left(HEAD, 1, "T-2 was for this head already");
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, detail.as_str())]);
}

/// The last batch before the crash has the verdict and not the round. The next
/// core makes it, and a restart after that makes no other one.
#[test]
fn a_core_that_died_between_the_verdict_and_the_round_starts_it_once() {
    let mut sim = opened();
    show(&mut sim, HEAD, |_| {});
    block(&mut sim, head(7, HEAD));
    let is_round = |event: &Event| event.body.type_name() == "task.created";
    let cut = sim.log.iter().rposition(is_round).unwrap();
    sim.log.truncate(cut);
    sim.state = fold(&sim.log);
    assert_eq!(rounds(&sim), []);

    let on_the_boot = sim.boot(config_with_complex(None));
    let after_it = sim.boot(config_with_complex(None));

    let made = |decisions: &[EventBody]| {
        let names = names(decisions);
        names.iter().filter(|name| **name == "task.created").count()
    };
    assert_eq!((made(&on_the_boot), made(&after_it)), (1, 0));
    assert_eq!(rounds(&sim), [(2, HEAD)]);
}

/// A core of the version before this one left a red pull request to a person.
#[test]
fn a_pull_request_that_was_red_before_the_rounds_gets_one_at_the_first_tick() {
    let mut sim = opened();
    show_red(&mut sim, HEAD);
    let is_round = |event: &Event| event.body.type_name() == "task.created";
    let cut = sim.log.iter().rposition(is_round).unwrap();
    sim.log.truncate(cut);
    sim.state = fold(&sim.log);
    let old = Alert {
        kind: AlertKind::PrRed,
        subject: Subject::Pr { pr: pr(7) },
        detail: HEAD.into(),
    };
    sim.state.alerts.push(old.clone());

    let decisions = sim.tick();

    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert!(decisions.contains(&EventBody::AlertCleared(old)));
    assert_eq!(alerts(&sim), []);
}

// ---------- the limit ----------

#[test]
fn a_red_head_that_a_round_pushed_starts_the_next_one_which_ends_it() {
    let (mut sim, _) = in_round_one();

    next_red_head(&mut sim, HEAD2);

    assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2)]);
    assert_eq!(sim.task_state(2), finished_by(3));
    assert_eq!(
        sim.state.tasks[&TaskId(3)].title,
        "fix round 2 of acme/widgets#7"
    );
    assert_eq!(
        sim.state.tasks[&TaskId(3)].text,
        format!(
            "Repair acme/widgets#7, the pull request of T-1: required checks failed on {HEAD2}"
        )
    );
    assert_eq!(alerts(&sim), []);
    sim.assert_replays();
}

#[test]
fn the_third_round_is_the_last_one_and_then_a_person_is_asked() {
    let mut sim = after_three_rounds();
    a_hundred_passes(&mut sim);

    assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2), (4, HEAD3)]);
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD4, 3, NO_MORE).as_str())]
    );
    let raised = names_of_the_log(&sim, "alert.raised");
    assert_eq!(raised, 1);
    sim.assert_replays();
}

fn names_of_the_log(sim: &Sim, name: &str) -> usize {
    let events = sim.log.iter();
    events
        .filter(|event| event.body.type_name() == name)
        .count()
}

/// The count is what the log has of the pull request. Neither a restart nor the
/// run of a person nor a pull request that opens again starts it anew.
#[test]
fn nothing_resets_the_count() {
    let mut restarted = after_three_rounds();
    restarted.state = fold(&restarted.log);
    restarted.boot(config_with_complex(None));
    let mut by_hand = after_three_rounds();
    next_red_head(&mut by_hand, HEAD5);
    let mut reopened = after_three_rounds();
    show(&mut reopened, HEAD4, |shown| shown.state = PrState::Closed);
    let at = reopened.current(1);
    reopened.start(at);
    reopened.input(finish_with_branch(at, HEAD5));
    reopened.input(pr_opened(7, HEAD5));
    show_red(&mut reopened, HEAD5);

    for (sim, sha) in [(restarted, HEAD4), (by_hand, HEAD5), (reopened, HEAD5)] {
        assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2), (4, HEAD3)]);
        assert_eq!(
            alerts(&sim),
            [(AlertKind::PrRed, left(sha, 3, NO_MORE).as_str())]
        );
    }
}

/// Each reason counts, and so does a round whose run a person overtook.
#[test]
fn rounds_for_different_reasons_share_one_count() {
    let mut sim = opened();
    show(&mut sim, HEAD, |_| {});
    block(&mut sim, head(7, HEAD));
    repair(&mut sim, HEAD2);
    show_conflict(&mut sim, HEAD2);
    next_red_head(&mut sim, HEAD3);
    let reasons = [2, 3, 4].map(|n| reason(&sim, n).clone());
    repair(&mut sim, HEAD4);

    show_conflict(&mut sim, HEAD4);

    let judgment_id = JudgmentId(1);
    let expected = [
        FixReason::Block { judgment_id },
        FixReason::Conflict,
        FixReason::Checks,
    ];
    assert_eq!(reasons, expected);
    assert_eq!(rounds(&sim).len(), 3);
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrConflict, left(HEAD4, 3, NO_MORE).as_str())]
    );
}

// ---------- the word of a person ----------

/// F6-J171. The rounds end for good: the next red head of the pull request is
/// for a person too, and the run that he starts.
#[test]
fn the_drop_of_a_round_by_a_person_ends_the_rounds_of_the_pull_request() {
    let (mut sim, _) = in_round_one();
    repair(&mut sim, HEAD2);
    show(&mut sim, HEAD2, |shown| shown.checks[0].conclusion = None);
    let dropped = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "I repair it".into(),
    });
    assert_eq!(sim.state.admit(&dropped), Ok(()));
    sim.input(dropped);

    show_red(&mut sim, HEAD2);
    a_hundred_passes(&mut sim);
    let on_its_head = alerts(&sim).first().map(|(_, detail)| (*detail).to_owned());
    next_red_head(&mut sim, HEAD3);

    let why = "T-2 was dropped, so no other one starts";
    assert_eq!(on_its_head, Some(left(HEAD2, 1, why)));
    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD3, 1, why).as_str())]
    );
}

/// The core drops the row when its pull request closes. That is no word of a
/// person on the rounds.
#[test]
fn the_close_of_the_pull_request_ends_the_round_and_not_the_next_ones() {
    let (mut sim, at) = in_round_one();
    show(&mut sim, HEAD, |shown| shown.state = PrState::Closed);
    sim.input(death(at, Cause::Cancelled));
    let reason = DropReason::PrClosed;
    assert_eq!(sim.task_state(2), TaskState::Dropped { reason });
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD2));
    sim.input(pr_opened(7, HEAD2));

    show_red(&mut sim, HEAD2);

    assert_eq!(rounds(&sim), [(2, HEAD), (3, HEAD2)]);
}

/// GitHub shows the push of a person when the review of the old head blocks it.
#[test]
fn a_block_of_a_head_that_a_person_pushed_over_starts_nothing() {
    let mut sim = opened();
    show(&mut sim, HEAD, |_| {});
    let review = start_review(&mut sim, head(7, HEAD));
    show(&mut sim, HEAD2, |shown| shown.checks[0].conclusion = None);

    sim.input(verdict_of(review, "block", &[true]));
    show_red(&mut sim, HEAD2);

    assert_eq!(rounds(&sim), []);
    let why = format!("none starts, because the current attempt attested {HEAD}");
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD2, 0, &why).as_str())]
    );
}

/// The same over the head of a round.
#[test]
fn the_push_of_a_person_over_a_round_starts_nothing() {
    let (mut sim, _) = in_round_one();
    repair(&mut sim, HEAD2);
    show(&mut sim, HEAD2, |shown| shown.checks[0].conclusion = None);

    show_red(&mut sim, HEAD3);

    assert_eq!(rounds(&sim), [(2, HEAD)]);
    let why = format!("none starts, because the last fix row, T-2, attested {HEAD2}");
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD3, 1, &why).as_str())]
    );
}

#[test]
fn a_draft_gets_no_round_until_it_is_ready() {
    let mut sim = opened();

    show(&mut sim, HEAD, |shown| {
        shown.draft = true;
        shown.checks[0].conclusion = FAILED;
    });
    let why = "none starts, because the PR is a draft";
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD, 0, why).as_str())]
    );
    show_red(&mut sim, HEAD);

    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(alerts(&sim), []);
}

/// The owner launches for the branch itself, or runs on it.
#[test]
fn a_run_of_the_owner_goes_before_a_round() {
    let mut sim = opened();
    show(&mut sim, HEAD, |shown| shown.checks[0].conclusion = STOPPED);
    slots(&mut sim, 0);
    sim.input(unstick(1, "try again"));
    show_red(&mut sim, HEAD);
    let while_it_waits = (rounds(&sim).len(), alerts(&sim).len());

    slots(&mut sim, 1);
    let at = sim.current(1);
    sim.start(at);
    show_red(&mut sim, HEAD);
    let while_it_runs = (rounds(&sim).len(), alerts(&sim).len());
    sim.input(death(at, Cause::Network));
    show_red(&mut sim, HEAD);
    let before_its_relaunch = alerts(&sim).first().map(|(_, detail)| (*detail).to_owned());

    assert_eq!(while_it_waits, (0, 0));
    assert_eq!(while_it_runs, (0, 0));
    assert_eq!(
        before_its_relaunch,
        Some(format!(
            "{HEAD} after 0 of 3 fix rounds: none starts, because T-1 is not running"
        ))
    );
    assert_eq!(rounds(&sim), []);
}

// ---------- a red that no fix changes (F6-J172) ----------

#[test]
fn a_check_that_never_reports_starts_nothing() {
    let mut sim = opened();
    show(&mut sim, HEAD, |shown| shown.checks[0].conclusion = None);

    sim.wait(Span::hours(4));

    assert_eq!(rounds(&sim), []);
    assert_eq!(sim.state.landings[0].state, LandingState::Open);
    let kinds: Vec<AlertKind> = alerts(&sim).iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [AlertKind::Idle]);
}

/// The factory failed, and not the pull request.
#[test]
fn a_review_that_fails_without_a_verdict_starts_nothing() {
    let mut sim = opened();
    show(&mut sim, HEAD, |_| {});
    for _ in 0..2 {
        let review = start_review(&mut sim, head(7, HEAD));
        for attempt in 1..=3 {
            let run = at(review.job_id.0, attempt);
            sim.start(run);
            sim.input(death(run, Cause::BudgetExceeded));
        }
        sim.wait(knobs::TASKLESS_RETRY);
    }

    assert_eq!(rounds(&sim), []);
    let raised = |of| alerts(&sim).iter().any(|(kind, _)| *kind == of);
    assert!(raised(AlertKind::PrUnjudged) && !raised(AlertKind::PrRed));
}

/// Of these only a failure and a run out of its time say something of the code.
#[test]
fn a_check_that_was_stopped_or_never_ran_is_for_a_person() {
    let starts = |conclusion| {
        let mut sim = opened();
        show(&mut sim, HEAD, |shown| {
            shown.checks[0].conclusion = Some(conclusion);
        });
        let expected = if rounds(&sim).is_empty() {
            vec![(AlertKind::PrRed, left(HEAD, 0, NO_FAULT))]
        } else {
            vec![]
        };
        let expected: Vec<_> = expected
            .iter()
            .map(|(kind, d)| (*kind, d.as_str()))
            .collect();
        assert_eq!(alerts(&sim), expected, "{conclusion:?}");
        rounds(&sim).len()
    };

    assert_eq!(starts(Conclusion::Failure), 1);
    assert_eq!(starts(Conclusion::TimedOut), 1);
    assert_eq!(starts(Conclusion::Cancelled), 0);
    assert_eq!(starts(Conclusion::ActionRequired), 0);
    assert_eq!(starts(Conclusion::Stale), 0);
    assert_eq!(starts(Conclusion::StartupFailure), 0);
}

/// One check that found a fault is enough, beside one that was stopped.
#[test]
fn a_stopped_check_beside_one_that_failed_holds_no_round() {
    let mut sim = landing_on(&["lint", "ci"]);

    show(&mut sim, HEAD, |shown| {
        shown.checks[1].name = "lint".into();
        shown.checks[1].conclusion = FAILED;
        shown.checks[0].conclusion = STOPPED;
    });

    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(
        sim.state.tasks[&TaskId(2)]
            .fix_of
            .as_ref()
            .unwrap()
            .checks
            .len(),
        2
    );
}

#[test]
fn a_red_main_holds_the_round_for_a_check_until_it_is_green() {
    let mut sim = opened();
    on_main(&mut sim, "ci", "b1", 5, Conclusion::Failure);

    show_red(&mut sim, HEAD);
    a_hundred_passes(&mut sim);
    let held = rounds(&sim).len();
    let why = "ci fails on main as well, so the fault can be there. The repair starts once it \
               passes there";
    assert_eq!(
        alerts(&sim),
        [
            (AlertKind::IntegrationRed, "ci run 5"),
            (AlertKind::PrRed, &left(HEAD, 0, why)),
        ]
    );
    on_main(&mut sim, "ci", "b2", 6, Conclusion::Success);

    assert_eq!(held, 0);
    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(alerts(&sim), []);
}

#[test]
fn a_red_main_holds_no_round_for_a_block_or_a_conflict() {
    let [mut blocked, mut conflicting] = [opened(), opened()];
    for sim in [&mut blocked, &mut conflicting] {
        on_main(sim, "ci", "b1", 5, Conclusion::Failure);
    }
    show(&mut blocked, HEAD, |_| {});
    block(&mut blocked, head(7, HEAD));
    show_conflict(&mut conflicting, HEAD);

    assert_eq!(rounds(&blocked), [(2, HEAD)]);
    assert_eq!(rounds(&conflicting), [(2, HEAD)]);
}

/// `nightly` runs at night, on a commit that `ci` passed, or on one that is no
/// longer the newest.
#[test]
fn main_is_red_when_no_workflow_passes_on_its_newest_commit() {
    let (red, green) = (Conclusion::Failure, Conclusion::Success);
    let holds = |runs: &[(&str, &str, Conclusion)]| {
        let mut sim = opened();
        for (&(workflow, sha, conclusion), run_id) in runs.iter().zip(1..) {
            on_main(&mut sim, workflow, sha, run_id, conclusion);
        }
        show_red(&mut sim, HEAD);
        rounds(&sim).is_empty()
    };

    assert!(!holds(&[]));
    assert!(!holds(&[("ci", "b1", green), ("nightly", "b1", red)]));
    assert!(!holds(&[("nightly", "b1", red), ("ci", "b2", green)]));
    assert!(holds(&[("nightly", "b1", green), ("ci", "b2", red)]));
    assert!(holds(&[("nightly", "b2", red), ("ci", "b2", red)]));
    assert!(!holds(&[("ci", "b2", Conclusion::Cancelled)]));
}

// ---------- what a person hears meanwhile ----------

#[test]
fn a_round_that_waits_for_a_slot_keeps_the_alert_away() {
    let mut sim = opened();
    slots(&mut sim, 0);

    show_red(&mut sim, HEAD);
    // The heartbeats of `wait` would give the slots back.
    for _ in 0..90 {
        sim.clock = sim.clock + Span::secs(20);
        slots(&mut sim, 0);
    }

    assert_eq!(sim.task_state(2), queued(None));
    assert!(
        alerts(&sim)
            .iter()
            .all(|(kind, _)| *kind != AlertKind::PrRed)
    );
    assert_eq!(rounds(&sim), [(2, HEAD)]);
}

/// The row is blocked, and holds the next round for as long as that lasts.
/// Flow 5 §3.10: the run of the owner still ends on the host, so the host has no
/// branch to give to the round.
#[test]
fn a_host_that_rejects_the_run_of_a_round_uses_none_up() {
    let mut sim = opened();
    show_red(&mut sim, HEAD);
    let first = sim.current(2);

    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: first,
        reason: RejectReason::WorktreeFailed,
        detail: String::new(),
    }));
    let is_red = |sim: &Sim| {
        alerts(sim)
            .iter()
            .any(|(kind, _)| *kind == AlertKind::PrRed)
    };
    assert!(!is_red(&sim), "{:?}", alerts(&sim));
    assert_eq!(rounds(&sim), [(2, HEAD)]);
    sim.wait(Span::mins(6));

    let second = sim.current(2);
    assert_eq!((second.job_id, second.attempt), (first.job_id, 2));
    assert_eq!(rounds(&sim), [(2, HEAD)]);
    assert_eq!(sim.state.jobs[&second.job_id].counted_deaths, 0);
}

#[test]
fn a_round_that_is_blocked_asks_for_a_person_and_says_which_row() {
    let (mut sim, _) = in_round_one();
    block_round(&mut sim);

    let detail = left(HEAD, 1, "T-2 repairs it, and does not go on by itself");
    assert!(alerts(&sim).contains(&(AlertKind::PrRed, &detail)));
    assert_eq!(rounds(&sim), [(2, HEAD)]);

    sim.input(unstick(2, "try again"));
    assert!(
        alerts(&sim)
            .iter()
            .all(|(kind, _)| *kind != AlertKind::PrRed)
    );
}

/// The push of a round takes GitHub a moment to show. Nobody has to act in
/// that time, and the old head gets no other round.
#[test]
fn nothing_is_raised_until_github_shows_the_head_of_a_round() {
    let (mut sim, _) = in_round_one();
    sim.wait(Span::mins(1));
    repair(&mut sim, HEAD2);

    let before = alerts(&sim).len();
    sim.wait(Span::mins(9));
    let in_nine_minutes = alerts(&sim).len();
    sim.wait(Span::mins(2));

    assert_eq!((before, in_nine_minutes), (0, 0));
    let why = format!("none starts, because the last fix row, T-2, attested {HEAD2}");
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrRed, left(HEAD, 1, &why).as_str())]
    );
    assert_eq!(rounds(&sim), [(2, HEAD)]);
}

/// The way out is an `unstick` of the owner, whatever the fix row is.
#[test]
fn a_refused_head_over_a_round_names_the_owner() {
    let (mut sim, _) = in_round_one();
    repair(&mut sim, HEAD2);
    show(&mut sim, HEAD3, |_| {});
    let fact = format!("the last fix row, T-2, attested {HEAD2}");
    let ended = [(AlertKind::PrRefused, unattested(HEAD3, &fact))];
    assert_eq!(
        alerts(&sim),
        ended.each_ref().map(|(kind, d)| (*kind, d.as_str()))
    );

    // A run whose host was lost can still push, so its old head is refused.
    let (mut sim, _) = in_round_one();
    while fix_round(&sim).is_some() {
        sim.clock = sim.clock + Span::mins(1);
        sim.tick();
    }
    sim.input(register("h1", 16, &[]));
    block_round(&mut sim);
    show(&mut sim, HEAD, |_| {});
    let detail = unattested(HEAD, "the last fix row, T-2, attested no head");
    assert!(alerts(&sim).contains(&(AlertKind::PrRefused, &detail)));
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
}
