//! Flow 6 §9: what a repair waits for although a host is free, and when nobody
//! needs it any more (F6-J174 to F6-J176).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::binding::{Binding, RepairHold, Waiter};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::json;
use std::collections::BTreeSet;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const FAILED: Option<Conclusion> = Some(Conclusion::Failure);
const DONE: TaskState = TaskState::Done { finished_by: None };
const CHECKS_WAIT: Span = Span::hours(2);

/// GitHub shows pull request `number` now, with every check green but for
/// `change`.
fn show(
    sim: &mut Sim,
    number: u64,
    sha: &str,
    change: impl FnOnce(&mut PrObserved),
) -> Vec<EventBody> {
    let mut shown = seen(number, sha);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

fn show_red(sim: &mut Sim, number: u64, sha: &str) -> Vec<EventBody> {
    show(sim, number, sha, |shown| {
        shown.checks[0].conclusion = FAILED;
    })
}

/// Somebody started `ci` again, or a push did.
fn show_running(sim: &mut Sim, number: u64, sha: &str) -> Vec<EventBody> {
    show(sim, number, sha, |shown| shown.checks[0].conclusion = None)
}

fn show_green(sim: &mut Sim, number: u64, sha: &str) -> Vec<EventBody> {
    show(sim, number, sha, |_| {})
}

fn show_conflict(sim: &mut Sim, number: u64, sha: &str) -> Vec<EventBody> {
    show(sim, number, sha, |shown| {
        shown.mergeable = Mergeable::Conflicting;
    })
}

/// The first `rows` rows have the pull requests from 7 on, open at `HEAD`.
fn opened(rows: u64) -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    for n in 2..=rows {
        let at = sim.start_row(without_area(n));
        sim.input(opens(n, at, REPO.into()));
        sim.input(EventBody::PrOpened(PrReadBack {
            task_id: TaskId(n),
            repo: REPO.into(),
            number: 6 + n,
            head_sha: HEAD.into(),
        }));
    }
    sim
}

/// The run `at` of T-`n` pushed `HEAD`, for a pull request in `repo`.
fn opens(n: u64, at: AttemptRef, repo: RepoName) -> EventBody {
    let branch = format!("task/T-{n}");
    let payload = json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": HEAD},
        "pr": {"title": "do the thing", "body_md": "done"}
    });
    let attested = BranchAttestation {
        repo,
        ..attestation(&branch, HEAD)
    };
    result(at, worker_payload(&payload), Some(attested))
}

/// The detail of each alert on a pull request.
fn on_prs(sim: &Sim) -> Vec<(AlertKind, String)> {
    let alerts = sim.state.alerts.iter();
    alerts
        .filter(|alert| matches!(alert.subject, Subject::Pr { .. }))
        .map(|alert| (alert.kind, alert.detail.clone()))
        .collect()
}

/// `ci` failed on `HEAD` of pull request 7, and T-2 runs to repair it.
fn being_repaired() -> (Sim, AttemptRef) {
    let mut sim = opened(1);
    show_red(&mut sim, 7, HEAD);
    let at = sim.current(2);
    sim.start(at);
    (sim, at)
}

fn slots(sim: &mut Sim, slots: u32) -> Vec<EventBody> {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host))
}

fn on_main(sim: &mut Sim, run_id: u64, conclusion: Conclusion) -> Vec<EventBody> {
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: format!("b{run_id}"),
        workflow: "ci".into(),
        conclusion,
        run_id,
    }))
}

/// The run of row `n` pushes `sha` to the branch of `owner`.
fn pushes(sim: &mut Sim, n: u64, owner: u64, sha: &str) {
    let at = sim.current(n);
    if sim.attempt_state(at) != AttemptState::Running {
        sim.start(at);
    }
    sim.input(turn(at, 1));
    sim.advance(Span::secs(1));
    sim.input(fixer_pushed(at, &format!("task/T-{owner}"), sha));
}

/// The relaunches of row `n` are spent.
fn block_row(sim: &mut Sim, n: u64) {
    while sim.task_state(n) == TaskState::Running {
        let at = sim.current(n);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
}

/// What holds row `n` now, as `core queue` and `core status` say it.
fn held(sim: &Sim, n: u64) -> Option<String> {
    let waiter = Waiter::Task { task_id: TaskId(n) };
    let board = Board::of(&sim.state);
    let row = board.held().find(|held| held.waiter() == waiter)?;
    let recorded = sim.state.tasks[&TaskId(n)].held.as_ref().unwrap();
    assert_eq!(recorded.binding, row.binding);
    Some(row.binding.words(&sim.state, |at| at.0.to_string()))
}

/// How many runs row `n` had.
fn runs(sim: &Sim, n: u64) -> usize {
    let jobs = sim.state.tasks[&TaskId(n)].jobs.iter();
    jobs.map(|id| sim.state.jobs[id].attempts.len()).sum()
}

fn is_live(sim: &Sim, n: u64) -> bool {
    sim.state.has_live_attempt(&sim.state.tasks[&TaskId(n)])
}

/// The alerts on pull requests.
fn alerts(sim: &Sim) -> Vec<(AlertKind, u64, &str)> {
    let alerts = sim.state.alerts.iter();
    let on_prs = alerts.filter_map(|alert| {
        let Subject::Pr { pr } = &alert.subject else {
            return None;
        };
        Some((alert.kind, pr.number, alert.detail.as_str()))
    });
    on_prs.collect()
}

fn titles(decisions: &[EventBody]) -> Vec<&str> {
    let created = decisions.iter().filter_map(|event| {
        let EventBody::TaskCreated(row) = event else {
            return None;
        };
        Some(row.title.as_str())
    });
    created.collect()
}

fn polled(sim: &Sim) -> EventBody {
    EventBody::GhPoll(GhPoll {
        repo: REPO.into(),
        polled_at: sim.clock,
        rate_remaining: 4_000,
    })
}

type Shows = fn(&mut Sim, u64, &str) -> Vec<EventBody>;

const NOT_RED: &str = "waits for the checks of acme/widgets#7, which is not red now";

// ---------- a pull request that needs the repair no longer (F6-J174) ----------

#[test]
fn a_repair_that_nobody_needs_before_its_first_run_ends_and_is_no_round() {
    let cases: [(Shows, &str); 2] = [(show_red, "a check"), (show_conflict, "a conflict")];
    for (breaks, title) in cases {
        let mut sim = opened(1);
        slots(&mut sim, 0);
        breaks(&mut sim, 7, HEAD);
        assert_eq!(sim.task_state(2), queued(None), "{title}");

        let on_green = show_green(&mut sim, 7, HEAD);
        let on_red = breaks(&mut sim, 7, HEAD);

        let ended = changed(2, queued(None), DONE, TransitionCause::NotNeeded);
        assert!(on_green.contains(&ended), "{title}: {on_green:?}");
        assert_eq!(runs(&sim, 2), 0);
        // The first row had no run, so this is the first round.
        assert_eq!(titles(&on_red), ["fix round 1 of acme/widgets#7"]);
        assert_eq!(sim.task_state(3), queued(None));
        sim.assert_replays();
    }
}

#[test]
fn a_repair_does_not_go_on_while_the_checks_run_again_and_ends_when_they_pass() {
    let (mut sim, first) = being_repaired();
    show_running(&mut sim, 7, HEAD);
    sim.input(death(first, Cause::Network));
    sim.wait(Span::hours(1));
    let while_they_run = (runs(&sim, 2), held(&sim, 2), alerts(&sim).len());

    show_red(&mut sim, 7, HEAD);
    let second = sim.current(2);
    let on_red = is_live(&sim, 2);
    sim.start(second);
    sim.input(death(second, Cause::Network));
    show_green(&mut sim, 7, HEAD);
    sim.wait(Span::hours(1));

    assert_eq!(while_they_run, (1, Some(NOT_RED.to_owned()), 0));
    assert!(on_red);
    assert_eq!((sim.task_state(2), runs(&sim, 2)), (DONE, 2));
    sim.assert_replays();
}

/// The head had its round, so the next red of the same check is for a person.
#[test]
fn a_check_that_fails_again_after_a_run_for_its_head_is_for_a_person() {
    let (mut sim, first) = being_repaired();
    sim.input(death(first, Cause::Network));
    show_green(&mut sim, 7, HEAD);

    show_red(&mut sim, 7, HEAD);

    let detail = left(HEAD, 1, "T-2 was for this head already");
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, 7, detail.as_str())]);
    assert_eq!(sim.state.tasks.len(), 2);
}

/// The checks pass, and GitHub does not say yet whether the head can merge.
#[test]
fn a_repair_of_a_conflict_ends_only_once_github_says_that_the_head_can_merge() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_conflict(&mut sim, 7, HEAD);

    show(&mut sim, 7, HEAD, |shown| {
        shown.mergeable = Mergeable::Unknown;
    });
    slots(&mut sim, 4);
    let while_unknown = (sim.task_state(2), held(&sim, 2), runs(&sim, 2));
    show_green(&mut sim, 7, HEAD);

    let waits = Some(NOT_RED.to_owned());
    assert_eq!(while_unknown, (queued(None), waits, 0));
    assert_eq!(sim.task_state(2), DONE);
}

#[test]
fn a_repair_waits_two_hours_for_checks_that_do_not_end_and_then_ends() {
    let (mut sim, first) = being_repaired();
    show_running(&mut sim, 7, HEAD);
    sim.input(death(first, Cause::Network));
    sim.wait(Span::mins(6));
    let since = sim.state.tasks[&TaskId(2)].held.as_ref().unwrap().since;
    assert_eq!(held(&sim, 2), Some(NOT_RED.to_owned()));

    sim.wait(Span(since.0 + CHECKS_WAIT.0 - sim.clock.0 - 10_000));
    let ten_seconds_before = (sim.task_state(2), sim.state.next_due());
    sim.wait(Span::secs(10));

    let waits = matches!(ten_seconds_before.0, TaskState::Queued { .. });
    assert!(waits, "{ten_seconds_before:?}");
    assert_eq!(ten_seconds_before.1, Some(since + CHECKS_WAIT));
    assert_eq!((sim.task_state(2), runs(&sim, 2)), (DONE, 1));
    sim.assert_replays();
}

/// A person pushed over the head before the repair began, and what is wrong with
/// the new head is another matter.
#[test]
fn a_repair_without_a_run_ends_when_the_pull_request_has_another_head() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_red(&mut sim, 7, HEAD);

    show_red(&mut sim, 7, HEAD2);
    slots(&mut sim, 4);

    assert_eq!((sim.task_state(2), runs(&sim, 2)), (DONE, 0));
    let why = format!("none starts, because the current attempt attested {HEAD}");
    let detail = left(HEAD2, 0, &why);
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, 7, detail.as_str())]);
    assert_eq!(sim.state.tasks.len(), 2);
}

/// The host never began the run, so the row had none.
#[test]
fn a_run_that_the_host_rejected_makes_no_round() {
    let mut sim = opened(1);
    show_red(&mut sim, 7, HEAD);
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: sim.current(2),
        reason: RejectReason::WorktreeFailed,
        detail: String::new(),
    }));

    show_green(&mut sim, 7, HEAD);
    let on_red = show_red(&mut sim, 7, HEAD);

    assert_eq!(sim.task_state(2), DONE);
    assert_eq!(titles(&on_red), ["fix round 1 of acme/widgets#7"]);
}

/// The host had the run and died before it said that the run began. The turn of
/// its pull request ends with it.
#[test]
fn a_run_that_was_lost_before_it_started_makes_no_round() {
    let mut sim = opened(2);
    show_red(&mut sim, 7, HEAD);
    show_red(&mut sim, 8, HEAD);
    let lost = sim.current(3);
    let while_it_starts = held(&sim, 4);
    sim.input(minted(lost));
    sim.input(accept("h1", lost));
    sim.input(death(lost, Cause::HostLost));
    let next_is_live = is_live(&sim, 4);

    show_green(&mut sim, 7, HEAD);
    let on_red = show_red(&mut sim, 7, HEAD);

    assert_eq!((while_it_starts, next_is_live), (Some(behind(3)), true));
    assert_eq!(sim.task_state(3), DONE);
    assert_eq!(titles(&on_red), ["fix round 1 of acme/widgets#7"]);
}

/// F6-J171 holds for a row that never ran, too.
#[test]
fn the_drop_of_a_repair_that_never_ran_ends_the_rounds() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_red(&mut sim, 7, HEAD);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "I repair it".into(),
    }));

    show_red(&mut sim, 7, HEAD);

    let detail = left(HEAD, 0, "T-2 was dropped, so no other one starts");
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, 7, detail.as_str())]);
    assert_eq!(sim.state.tasks.len(), 2);
}

// ---------- a repair that waits for a person ----------

/// No run helps against these, also when the row was there before. The alert
/// says why the row does not start.
#[test]
fn a_repair_that_only_a_person_can_let_go_on_says_so_on_its_pull_request() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_red(&mut sim, 7, HEAD);

    show(&mut sim, 7, HEAD, |shown| {
        shown.checks[0].conclusion = STOPPED;
    });
    slots(&mut sim, 4);
    let stopped = held(&sim, 2);
    let why = format!("T-2 does not start: {NO_FAULT}");
    let on_stopped = [(AlertKind::PrRed, 7, left(HEAD, 1, &why))];
    assert_eq!(
        alerts(&sim),
        on_stopped.each_ref().map(|(k, n, d)| (*k, *n, d.as_str()))
    );

    on_main(&mut sim, 5, Conclusion::Failure);
    show_red(&mut sim, 7, HEAD);
    let red_main = held(&sim, 2);
    let is_red = "ci fails on main as well, so the fault can be there. The core goes on once it \
                  passes there";
    let detail = left(HEAD, 1, &format!("T-2 does not start: {is_red}"));
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, 7, detail.as_str())]);
    assert_eq!(runs(&sim, 2), 0);
    on_main(&mut sim, 6, Conclusion::Success);

    assert_eq!(stopped, Some(NO_FAULT.to_owned()));
    assert_eq!(red_main, Some(is_red.to_owned()));
    assert_eq!((alerts(&sim), is_live(&sim, 2)), (vec![], true));
    sim.assert_replays();
}

/// A person queued the head by hand while its check ran again, and the queue
/// took it out.
#[test]
fn no_repair_goes_on_for_a_head_that_the_merge_queue_took_out() {
    let (mut sim, first) = being_repaired();
    sim.input(death(first, Cause::Network));
    let entry = QueueEntry {
        state: "QUEUED".into(),
        enqueued_at: None,
        commit_sha: None,
    };
    show(&mut sim, 7, HEAD, |shown| {
        shown.checks[0].conclusion = None;
        shown.queue_entry = Some(entry);
    });
    sim.wait(Span::hours(1));
    let while_queued = (held(&sim, 2), alerts(&sim).len());

    show_running(&mut sim, 7, HEAD);
    sim.wait(Span::hours(3));
    show_running(&mut sim, 7, HEAD);

    assert_eq!(while_queued, (Some(NOT_RED.to_owned()), 0));
    assert_eq!((held(&sim, 2), runs(&sim, 2)), (Some(NOT_NAMED.into()), 1));
    let detail = left(HEAD, 1, &format!("T-2 does not start: {NOT_NAMED}"));
    assert_eq!(
        alerts(&sim),
        [(AlertKind::PrQueueFailed, 7, detail.as_str())]
    );
}

/// No rule of the core pauses a row yet.
#[test]
fn a_paused_repair_holds_the_next_round_and_asks_for_a_person() {
    let (mut sim, first) = being_repaired();
    sim.input(death(first, Cause::Network));
    let reason = "I look at it".to_owned();
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: sim.clock,
        actor: Actor::Core,
        idem_key: None,
        body: changed(
            2,
            sim.task_state(2),
            TaskState::Paused { reason },
            TransitionCause::Hold,
        ),
    });

    sim.tick();

    let detail = left(HEAD, 1, "T-2 repairs it, and does not go on by itself");
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, 7, detail.as_str())]);
    assert_eq!(sim.state.tasks.len(), 2);
}

/// `core task unstick` is refused while one waits, so nothing names it then.
#[test]
fn an_unstick_that_waits_ends_the_alert_that_names_the_command() {
    let (mut sim, _) = being_repaired();
    pushes(&mut sim, 2, 1, HEAD2);
    show_green(&mut sim, 7, HEAD3);
    let fact = format!("the last fix row, T-2, attested {HEAD2}");
    let detail = unattested(HEAD3, &fact);
    assert_eq!(alerts(&sim), [(AlertKind::PrRefused, 7, detail.as_str())]);
    slots(&mut sim, 0);

    sim.input(unstick(1, "take the head of my colleague"));

    assert!(sim.state.can_unstick(TaskId(1)).is_err());
    assert_eq!(alerts(&sim), []);
}

/// Both are wrong with the head once it is no draft any more.
#[test]
fn a_block_goes_before_a_conflict() {
    let mut sim = opened(1);
    show_green(&mut sim, 7, HEAD);
    let review = start_review(&mut sim, head(7, HEAD));
    show(&mut sim, 7, HEAD, |shown| {
        shown.draft = true;
        shown.mergeable = Mergeable::Conflicting;
    });
    sim.input(verdict_of(review, "block", &[true]));
    assert_eq!(sim.state.tasks.len(), 1);

    show_conflict(&mut sim, 7, HEAD);

    let fix = sim.state.tasks[&TaskId(2)].fix_of.as_ref().unwrap();
    let judgment_id = JudgmentId(1);
    assert_eq!(fix.reason, FixReason::Block { judgment_id });
}

// ---------- the checks that a run is told of ----------

/// GitHub shows pull request 7 at `sha`, where each of `names` failed and `ci`
/// did not. Returns the row of its repair as that was made, when only `ci` had
/// failed at `HEAD`.
fn failing_since(sim: &mut Sim, sha: &str, names: &[&str]) -> FixOf {
    show_red(sim, 7, HEAD);
    let row = sim.state.tasks[&TaskId(2)].fix_of.clone().unwrap();
    show(sim, 7, sha, |shown| {
        shown.checks.extend(names.iter().map(|name| Check {
            name: (*name).into(),
            required: true,
            conclusion: FAILED,
            run_id: Some(9),
        }));
    });
    row
}

fn checks_of(checks: &[FailedCheck]) -> Vec<&str> {
    checks.iter().map(|check| check.name.as_str()).collect()
}

#[test]
fn a_run_is_told_of_the_checks_that_fail_on_the_head_now() {
    let mut sim = opened(1);
    let row = failing_since(&mut sim, HEAD, &["docs", "lint"]);

    let told = sim.state.checks_to_fix(&row);

    assert_eq!(checks_of(&row.checks), ["ci"]);
    assert_eq!(checks_of(&told), ["docs", "lint"]);
    assert_eq!(told[0].run_id, Some(9));
}

#[test]
fn a_run_is_told_of_the_checks_of_its_row_once_github_shows_another_head() {
    let mut sim = opened(1);
    let row = failing_since(&mut sim, HEAD2, &["docs", "lint"]);

    assert_eq!(checks_of(&sim.state.checks_to_fix(&row)), ["ci"]);
}

/// A row for failed checks has nothing else to say. One for a `block` has.
#[test]
fn a_run_is_told_of_checks_that_pass_now_only_when_they_are_its_reason() {
    let mut sim = opened(1);
    let of_checks = failing_since(&mut sim, HEAD, &[]);
    let judgment_id = JudgmentId(1);
    let of_a_block = FixOf {
        reason: FixReason::Block { judgment_id },
        ..of_checks.clone()
    };

    assert_eq!(of_checks.reason, FixReason::Checks);
    assert_eq!(checks_of(&sim.state.checks_to_fix(&of_checks)), ["ci"]);
    assert_eq!(checks_of(&of_a_block.checks), ["ci"]);
    assert_eq!(sim.state.checks_to_fix(&of_a_block), []);
}

// ---------- one repair of failed checks at a time (F6-J176) ----------

/// `ci` fails on three pull requests, and T-4 runs for the first of them.
fn three_red_prs() -> Sim {
    let mut sim = opened(3);
    for number in [7, 8, 9] {
        show_red(&mut sim, number, HEAD);
    }
    let at = sim.current(4);
    sim.start(at);
    sim
}

fn behind(n: u64) -> String {
    format!("waits for T-{n}, which repairs failed checks of the same repo")
}

#[test]
fn the_other_red_pull_requests_wait_until_the_first_one_is_green() {
    let mut sim = three_red_prs();
    let at_first = [5, 6].map(|n| (held(&sim, n), runs(&sim, n)));
    let told = alerts(&sim).len();

    pushes(&mut sim, 4, 1, HEAD2);
    show_running(&mut sim, 7, HEAD2);
    let while_its_checks_run = held(&sim, 5);
    show_green(&mut sim, 7, HEAD2);

    assert_eq!(at_first, [(); 2].map(|()| (Some(behind(4)), 0)));
    assert_eq!(told, 0);
    assert_eq!(while_its_checks_run, Some(behind(4)));
    assert!(is_live(&sim, 5));
    assert_eq!((held(&sim, 6), runs(&sim, 6)), (Some(behind(5)), 0));
    sim.assert_replays();
}

/// A person is asked after its last round, and then the next one starts.
#[test]
fn a_pull_request_keeps_its_turn_through_its_rounds() {
    let mut sim = three_red_prs();
    for (row, sha, next) in [(4, HEAD2, 7), (7, HEAD3, 8)] {
        pushes(&mut sim, row, 1, sha);
        show_red(&mut sim, 7, sha);
        assert_eq!(held(&sim, 5), Some(behind(next)));
    }
    let sha = "4444444444444444444444444444444444444444";
    pushes(&mut sim, 8, 1, sha);
    assert_eq!(held(&sim, 5), Some(behind(8)));

    show_red(&mut sim, 7, sha);
    assert_eq!(held(&sim, 5), Some(behind(9)));
    assert_eq!(alerts(&sim), []);
    red::investigated(&mut sim, &red::redesign(), sha);

    let reason = BlockedReason::Redesign;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(alerts(&sim), []);
    assert!(is_live(&sim, 5));
    assert_eq!(held(&sim, 6), Some(behind(5)));
}

#[test]
fn a_repair_that_is_blocked_or_that_a_person_has_to_let_go_on_holds_nobody() {
    let mut blocked = three_red_prs();
    block_row(&mut blocked, 4);

    let mut stopped = three_red_prs();
    let at = stopped.current(4);
    show(&mut stopped, 7, HEAD, |shown| {
        shown.checks[0].conclusion = STOPPED;
    });
    let while_it_runs = held(&stopped, 5);
    stopped.input(death(at, Cause::Network));

    assert!(is_live(&blocked, 5));
    assert_eq!(while_it_runs, Some(behind(4)));
    assert!(is_live(&stopped, 5));
}

/// GitHub never says how the checks of the push end.
#[test]
fn the_others_wait_two_hours_for_the_checks_of_a_push() {
    let mut sim = three_red_prs();
    pushes(&mut sim, 4, 1, HEAD2);
    let pushed_at = sim.clock;
    show_running(&mut sim, 7, HEAD2);

    sim.wait(Span(CHECKS_WAIT.0 - 10_000));
    let ten_seconds_before = (held(&sim, 5), sim.state.next_due());
    sim.wait(Span::secs(10));
    let after = (is_live(&sim, 5), held(&sim, 6));
    // The first one is red after all, and is behind the one that runs now.
    show_red(&mut sim, 7, HEAD2);

    assert_eq!(
        ten_seconds_before,
        (Some(behind(4)), Some(pushed_at + CHECKS_WAIT))
    );
    assert_eq!(after, (true, Some(behind(5))));
    assert_eq!((held(&sim, 7), held(&sim, 5)), (Some(behind(5)), None));
    sim.assert_replays();
}

fn gpu() -> BTreeSet<String> {
    ["gpu".to_owned()].into()
}

/// `h2` is there. It takes one run.
fn register_h2(sim: &mut Sim) {
    let mut host = registration("h2", 16, &[]);
    host.tags = gpu();
    host.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(host));
}

/// `ci` fails on pull requests 8 and 7. T-3 repairs the first of them on `h2`:
/// no other host has the tag that its task needs.
fn repaired_on_h2() -> (Sim, AttemptRef) {
    let mut sim = landing_on(&["ci", "review"]);
    let mut enrolled = enrol_host("h2");
    if let EventBody::HostEnrolled(host) = &mut enrolled {
        host.tags = gpu();
    }
    sim.input(enrolled);
    register_h2(&mut sim);
    let start = |sim: &mut Sim, n: u64| {
        let at = sim.current(n);
        for event in [minted(at), accept("h2", at), started("h2", at)] {
            sim.input(event);
        }
        at
    };
    sim.input(EventBody::TaskCreated(TaskCreated {
        required_tags: gpu(),
        ..without_area(2)
    }));
    let at = start(&mut sim, 2);
    let mut finished = opens(2, at, REPO.into());
    if let EventBody::ResultReceived(result) = &mut finished {
        result.host_id = "h2".into();
    }
    sim.input(finished);
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(2),
        repo: REPO.into(),
        number: 8,
        head_sha: HEAD.into(),
    }));
    show_red(&mut sim, 8, HEAD);
    show_red(&mut sim, 7, HEAD);
    let at = start(&mut sim, 3);
    (sim, at)
}

/// What holds T-4 until 2 h after `end`, with the next tick, and whether it runs
/// after that. Only `h1` is there.
fn around_the_end_of_the_turn(sim: &mut Sim, end: Timestamp) -> (Option<String>, Timestamp, bool) {
    let last = end + CHECKS_WAIT;
    only_beats(sim, "h1", Span(last.0 - sim.clock.0 - 30_000));
    let before = held(sim, 4);
    let due = sim.state.next_due().unwrap();
    sim.clock = last;
    sim.input(heartbeat("h1"));
    (before, due, is_live(sim, 4))
}

/// T-3 can never go on, and its pull request stays red.
#[test]
fn a_repair_whose_host_is_gone_holds_the_others_for_two_hours() {
    let (mut sim, at) = repaired_on_h2();
    let while_it_runs = held(&sim, 4);
    only_beats(&mut sim, "h1", Span::mins(11));
    let run = sim.state.attempt(at).unwrap();
    let released = run.reservation.as_ref().unwrap().released.as_ref();
    let lost_at = released.unwrap().at;

    let around = around_the_end_of_the_turn(&mut sim, lost_at);
    register_h2(&mut sim);

    assert_eq!(while_it_runs, Some(behind(3)));
    assert_eq!(around, (Some(behind(3)), lost_at + CHECKS_WAIT, true));
    assert_eq!((held(&sim, 3), runs(&sim, 3)), (Some(behind(4)), 1));
    sim.assert_replays();
}

/// The turn was over long ago, and T-3 has a host again. The next run has the
/// turn from its launch on, before it starts.
#[test]
fn a_repair_whose_host_comes_back_holds_the_others_again() {
    let (mut sim, _) = repaired_on_h2();
    only_beats(&mut sim, "h1", Span::mins(11));
    stop(&mut sim, StopScope::Repairs, hour(9));
    only_beats(&mut sim, "h1", Span::hours(3));
    register_h2(&mut sim);

    clear(&mut sim, StopScope::Repairs);

    assert_eq!((is_live(&sim, 3), runs(&sim, 3)), (true, 2));
    assert_eq!(held(&sim, 4), Some(behind(3)));
}

/// `h2` never says that the run it had to kill is over, so its one slot stays
/// taken.
#[test]
fn a_repair_whose_kill_nobody_answers_holds_the_others_for_two_hours() {
    let (mut sim, at) = repaired_on_h2();
    sim.wait(Span::mins(26));
    let run = sim.state.attempt(at).unwrap();
    let killed_at = run.unanswered_kill().unwrap().at;

    let around = around_the_end_of_the_turn(&mut sim, killed_at);

    assert_eq!(around, (Some(behind(3)), killed_at + CHECKS_WAIT, true));
    assert_eq!(runs(&sim, 3), 1);
    sim.assert_replays();
}

/// The core launches T-3 again each time that its run did not start in time.
#[test]
fn a_repair_that_no_host_starts_holds_the_others_for_two_hours() {
    let mut sim = opened(2);
    show_red(&mut sim, 7, HEAD);
    show_red(&mut sim, 8, HEAD);

    sim.wait(Span(CHECKS_WAIT.0 - 10_000));
    let ten_seconds_before = (held(&sim, 4), is_live(&sim, 3), runs(&sim, 3));
    sim.wait(Span::secs(10));

    assert_eq!(ten_seconds_before, (Some(behind(3)), true, 12));
    assert!(is_live(&sim, 4));
    sim.assert_replays();
}

/// Each is about its own head, whatever service is down.
#[test]
fn a_repair_of_a_block_or_a_conflict_waits_for_no_other_and_holds_none() {
    let mut sim = opened(3);
    show_conflict(&mut sim, 7, HEAD);
    show_red(&mut sim, 8, HEAD);
    show_conflict(&mut sim, 9, HEAD);

    assert_eq!([4, 5, 6].map(|n| runs(&sim, n)), [1, 1, 1]);
}

/// The reason of each row that repairs pull request 8, with its state, how many
/// runs it had and whether one is live.
fn repairs_of_8(sim: &Sim) -> Vec<(FixReason, TaskState, usize, bool)> {
    let rows = sim.state.tasks.values().filter_map(|row| {
        let fix = row.fix_of.as_ref().filter(|fix| fix.pr == 8)?;
        let n = row.task_id.0;
        Some((
            fix.reason.clone(),
            row.state.clone(),
            runs(sim, n),
            is_live(sim, n),
        ))
    });
    rows.collect()
}

/// The base moved while its row waited for the repair of another one. A run of
/// that row would be told of the checks alone, so the next row has the run.
#[test]
fn a_red_pull_request_that_comes_into_conflict_is_repaired_for_the_conflict_at_once() {
    let mut sim = three_red_prs();
    let before = held(&sim, 5);

    let decisions = show_conflict(&mut sim, 8, HEAD);

    assert_eq!(before, Some(behind(4)));
    assert_eq!(
        repairs_of_8(&sim),
        [
            (FixReason::Checks, DONE, 0, false),
            (FixReason::Conflict, TaskState::Running, 1, true)
        ]
    );
    assert_eq!(titles(&decisions), ["fix round 1 of acme/widgets#8"]);
    assert!(is_live(&sim, 4));
    sim.assert_replays();
}

/// The review of the head goes on while its row waits. The run gets the findings
/// from the reason of its row.
#[test]
fn a_red_pull_request_that_is_blocked_is_repaired_for_the_block_at_once() {
    let mut sim = opened(2);
    show_red(&mut sim, 7, HEAD);
    show_green(&mut sim, 8, HEAD);
    let (_, subject) = active_review(&sim, 8).unwrap();
    show_red(&mut sim, 8, HEAD);
    let before = repairs_of_8(&sim);

    block(&mut sim, subject);

    let judgment_id = JudgmentId(1);
    let of_the_block = FixReason::Block { judgment_id };
    assert_eq!(before.len(), 1);
    assert_eq!((&before[0].0, before[0].2), (&FixReason::Checks, 0));
    assert_eq!(
        repairs_of_8(&sim),
        [
            (FixReason::Checks, DONE, 0, false),
            (of_the_block, TaskState::Running, 1, true)
        ]
    );
}

/// Both came into conflict, and the base moved again before either had a run.
/// Each gets a row for its checks, and one of them has its run.
#[test]
fn repairs_made_for_a_conflict_that_is_gone_do_not_all_start_for_their_checks() {
    let mut sim = opened(3);
    slots(&mut sim, 0);
    for number in [7, 8, 9] {
        show_conflict(&mut sim, number, HEAD);
    }

    for number in [7, 8, 9] {
        show_red(&mut sim, number, HEAD);
    }
    slots(&mut sim, 4);

    let live = [4, 5, 6, 7, 8, 9].map(|n| is_live(&sim, n));
    assert_eq!([4, 5, 6].map(|n| sim.task_state(n)), [DONE, DONE, DONE]);
    assert_eq!(live, [false, false, false, true, false, false]);
    assert_eq!(
        [8, 9].map(|n| held(&sim, n)),
        [Some(behind(7)), Some(behind(7))]
    );
}

/// T-4 was made for a conflict. The base moved again, and only a failed check is
/// left.
#[test]
fn a_repair_made_for_a_conflict_waits_once_only_failed_checks_are_left() {
    let mut sim = opened(2);
    show_red(&mut sim, 7, HEAD);
    show_conflict(&mut sim, 8, HEAD);
    let [first, second] = [3, 4].map(|n| sim.current(n));
    sim.start(first);
    sim.start(second);
    sim.input(death(second, Cause::Network));

    show_red(&mut sim, 8, HEAD);
    sim.wait(Span::mins(6));
    let while_the_first_runs = (held(&sim, 4), runs(&sim, 4));
    show_green(&mut sim, 7, HEAD);

    assert_eq!(while_the_first_runs, (Some(behind(3)), 1));
    assert_eq!((is_live(&sim, 4), runs(&sim, 4)), (true, 2));
    sim.assert_replays();
}

/// The run of T-3 pushed a head, and its host was gone for so long that T-4 has
/// the turn. No check of that head failed, so nothing has to wait.
#[test]
fn a_repair_that_has_only_to_attest_its_push_waits_for_nobody() {
    let (mut sim, _) = repaired_on_h2();
    show_running(&mut sim, 8, HEAD2);
    only_beats(&mut sim, "h1", Span::mins(11) + CHECKS_WAIT);
    let before = [3, 4].map(|n| is_live(&sim, n));

    register_h2(&mut sim);

    assert_eq!(before, [false, true]);
    assert_eq!([3, 4].map(|n| is_live(&sim, n)), [true, true]);
}

#[test]
fn a_repair_in_another_repo_waits_for_nobody() {
    let other = || RepoName::from("acme/other");
    let mut sim = opened(1);
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: other(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    }));
    sim.input(EventBody::RepoSettingsApplied(RepoSettingsApplied {
        repo: other(),
        ruleset: "factory".into(),
        required_checks: vec!["ci".into()],
        auto_delete_branches: true,
        merge_queue: true,
    }));
    let at = sim.start_row(TaskCreated {
        repo: other(),
        ..without_area(2)
    });
    sim.input(opens(2, at, other()));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(2),
        repo: other(),
        number: 7,
        head_sha: HEAD.into(),
    }));
    show_red(&mut sim, 7, HEAD);

    let mut shown = seen(7, HEAD);
    shown.repo = other();
    shown.checks[0].conclusion = FAILED;
    sim.input(observed(shown));

    assert!(is_live(&sim, 3) && is_live(&sim, 4));
}

// ---------- a core that just started ----------

/// What the core knows of GitHub can be days old. The binding says so, and no
/// alert does: only a rate limit has one.
#[test]
fn no_repair_starts_before_github_answered_a_core_that_just_started() {
    // T-2 waits for its next run, and T-4 has no round yet.
    let mut sim = opened(2);
    show_conflict(&mut sim, 7, HEAD);
    let at = sim.current(3);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    on_main(&mut sim, 5, Conclusion::Failure);
    show_red(&mut sim, 8, HEAD);
    let of_the_main = sim.state.alerts.clone();
    sim.advance(Span::hours(30));

    let on_boot = sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    on_main(&mut sim, 6, Conclusion::Success);
    sim.wait(Span::hours(1));
    let before = (runs(&sim, 3), held(&sim, 3), sim.state.tasks.len());
    sim.input(polled(&sim));

    assert!(!names(&on_boot).contains(&"alert.cleared"), "{on_boot:?}");
    assert!(of_the_main.iter().any(|a| a.kind == AlertKind::PrRed));
    let waits = "waits for an answer of GitHub about acme/widgets#7";
    assert_eq!(before, (1, Some(waits.to_owned()), 3));
    assert_eq!(runs(&sim, 3), 2);
    assert!(is_live(&sim, 4));
    sim.assert_replays();
}

/// The first poll read the others, and not this one.
#[test]
fn a_pull_request_that_github_cannot_read_after_a_start_gets_no_run() {
    let (mut sim, at) = being_repaired();
    sim.input(death(at, Cause::Network));
    sim.advance(Span::hours(1));
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "GitHub answered 502".into(),
    }));
    sim.input(polled(&sim));
    let unreadable = (runs(&sim, 2), held(&sim, 2));

    show_red(&mut sim, 7, HEAD);

    let waits = "waits for an answer of GitHub about acme/widgets#7".to_owned();
    assert_eq!(unreadable, (1, Some(waits)));
    assert_eq!(runs(&sim, 2), 2);
}

/// An answer about the pull request itself is one, too.
#[test]
fn an_observation_of_the_pull_request_lets_its_repair_go_on() {
    let (mut sim, at) = being_repaired();
    sim.input(death(at, Cause::Network));
    sim.advance(Span::hours(1));
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    let before = runs(&sim, 2);

    show_red(&mut sim, 7, HEAD);

    assert_eq!((before, runs(&sim, 2)), (1, 2));
}

// ---------- the rest of the core goes by it ----------

/// The first poll of a core records its news before the `gh.poll` that lets the
/// unchanged pull requests go on. T-4 had the turn before the start.
#[test]
fn between_the_news_of_the_first_poll_and_its_end_no_second_repair_starts() {
    let live_after = |away| {
        let mut sim = three_red_prs();
        let at = sim.current(4);
        sim.input(death(at, Cause::Network));
        sim.advance(away);
        sim.boot(config_with_complex(None));
        sim.input(register("h1", 16, &[]));
        show_red(&mut sim, 8, HEAD);
        let after_the_news = [4, 5, 6].map(|n| is_live(&sim, n));
        sim.input(polled(&sim));
        (after_the_news, [4, 5, 6].map(|n| is_live(&sim, n)))
    };

    let its_turn = ([false; 3], [true, false, false]);
    let over = ([false, true, false], [false, true, false]);
    assert_eq!(live_after(Span::hours(1)), its_turn);
    assert_eq!(live_after(Span::hours(3)), over);
}

/// The binding is that of a wait, so the queue is dry and not stopped.
#[test]
fn a_repair_that_is_held_is_no_candidate() {
    let (mut sim, first) = being_repaired();
    show_running(&mut sim, 7, HEAD);
    sim.input(death(first, Cause::Network));
    sim.wait(Span::mins(6));

    let queue = sim.state.queue_view();
    let held = Binding::Repair {
        pr: pr(7),
        hold: RepairHold::NotRed,
    };

    assert_eq!(queue.stopped_by, None);
    assert_eq!(queue.queue.len(), 1);
    assert_eq!(queue.queue[0].number, None);
    assert_eq!(queue.queue[0].held.binding, held);
    assert!(Board::of(&sim.state).queue_is_dry());
}

/// T-3 needs D-1, and T-2 repairs a check that runs again. Each has its own
/// wait, and the end of one is not the end of the other.
#[test]
fn a_row_that_needs_a_decision_and_a_repair_wait_beside_each_other() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_red(&mut sim, 7, HEAD);
    show_running(&mut sim, 7, HEAD);
    sim.input(raised("D-1"));
    let mut needs = without_area(3);
    needs.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(needs));
    slots(&mut sim, 9);
    let checks = || Some("waits for the checks of acme/widgets#7, which is not red now".to_owned());
    let decision = "waits for decision D-1 (draft 1 is not written yet)".to_owned();
    assert_eq!([held(&sim, 2), held(&sim, 3)], [checks(), Some(decision)]);

    sim.input(drafted(
        "D-1",
        1,
        &[option("A", "easy"), option("B", "easy")],
    ));
    sim.input(defaulted("D-1", 1, "A"));
    let once_decided = (held(&sim, 2), [2, 3].map(|n| runs(&sim, n)));
    show_red(&mut sim, 7, HEAD);

    assert_eq!(once_decided, (checks(), [0, 1]));
    assert_eq!([2, 3].map(|n| runs(&sim, n)), [1, 1]);
}

/// A person made a draft of it, and GitHub does not say yet if it merges.
#[test]
fn a_refused_pull_request_is_told_once_nobody_waits_to_repair_it() {
    let mut sim = opened(1);
    slots(&mut sim, 0);
    show_red(&mut sim, 7, HEAD);
    show(&mut sim, 7, HEAD, |shown| {
        shown.draft = true;
        shown.mergeable = Mergeable::Unknown;
    });
    let state = sim.state.landings[0].state;
    let while_it_waits = (held(&sim, 2), on_prs(&sim));

    sim.wait(CHECKS_WAIT);

    assert_eq!(state, LandingState::Refused);
    let checks = "waits for the checks of acme/widgets#7, which is not red now".to_owned();
    assert_eq!(while_it_waits, (Some(checks), vec![]));
    assert_eq!(sim.task_state(2), DONE);
    let kinds: Vec<_> = on_prs(&sim).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, [AlertKind::PrRefused]);
}

// ---------- a STOP on the repairs (F4-J84) ----------

/// So many hours after the start.
fn hour(n: i64) -> Timestamp {
    T0 + Span::hours(n)
}

fn stop(sim: &mut Sim, scope: StopScope, until: Timestamp) -> Vec<EventBody> {
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until,
        reason: "too many repairs".into(),
    }))
}

fn stopped(scope: StopScope, until: Timestamp) -> Binding {
    Binding::Stop { scope, until }
}

fn binding(sim: &Sim, waiter: Waiter) -> Option<Binding> {
    let board = Board::of(&sim.state);
    let found = board.held().find(|held| held.waiter() == waiter);
    found.map(|held| held.binding)
}

fn of_row(n: u64) -> Waiter {
    Waiter::Task { task_id: TaskId(n) }
}

#[test]
fn a_stop_on_the_repairs_starts_no_round_and_the_alert_says_so_until_its_end() {
    let mut sim = opened(1);
    stop(&mut sim, StopScope::Repairs, hour(1));
    show_red(&mut sim, 7, HEAD);

    let none = (sim.state.tasks.len(), on_prs(&sim));
    let kept = sim.boot(config_with_complex(None));
    sim.advance(Span::hours(1));
    slots(&mut sim, 9);
    show_red(&mut sim, 7, HEAD);

    let why = format!(
        "{HEAD} after 0 of 3 fix rounds: the next fix round starts after the end of the `repairs` STOP. \
         `core task unstick T-1 --surgery <S-n> --reason <text>` starts a run of T-1"
    );
    assert_eq!(none, (1, vec![(AlertKind::PrRed, why)]));
    let of_an_alert =
        |body: &EventBody| matches!(body, EventBody::AlertRaised(_) | EventBody::AlertCleared(_));
    assert!(!kept.iter().any(of_an_alert), "{kept:?}");
    assert_eq!((runs(&sim, 2), on_prs(&sim)), (1, vec![]));
    sim.assert_replays();
}

#[test]
fn a_person_can_still_start_a_run_of_the_task_itself() {
    let mut sim = opened(1);
    stop(&mut sim, StopScope::Repairs, hour(1));
    show_red(&mut sim, 7, HEAD);

    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "by hand".into(),
        surgery_id: None,
    }));

    assert_eq!((runs(&sim, 1), on_prs(&sim)), (2, vec![]));
}

#[test]
fn a_repair_that_runs_goes_on_and_one_that_waits_is_held_until_the_end() {
    let (mut sim, _) = being_repaired();
    let before = sim.state.live_attempts().count();
    let on_stop = stop(&mut sim, StopScope::Repairs, hour(1));
    let killed = |body: &EventBody| matches!(body, EventBody::AttemptKillOrdered(_));
    assert!(!on_stop.iter().any(killed));
    assert_eq!(sim.state.live_attempts().count(), before);

    // Other work goes on beside it.
    sim.input(EventBody::TaskCreated(without_area(3)));
    assert_eq!(runs(&sim, 3), 1);

    let at = sim.current(2);
    sim.input(death(at, Cause::InvalidResult));
    assert_eq!(
        (binding(&sim, of_row(2)), runs(&sim, 2)),
        (Some(stopped(StopScope::Repairs, hour(1))), 1)
    );

    sim.wait(Span::hours(1));
    show_red(&mut sim, 7, HEAD);
    assert_eq!(runs(&sim, 2), 2);
    sim.assert_replays();
}

#[test]
fn it_holds_the_unstick_of_a_fix_row_until_somebody_clears_it() {
    let (mut sim, _) = being_repaired();
    for _ in 0..3 {
        let at = sim.current(2);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    stop(&mut sim, StopScope::Repairs, hour(1));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(2),
        reason: "again".into(),
        surgery_id: None,
    }));
    let held = binding(&sim, of_row(2));

    let scope = StopScope::Repairs;
    sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert_eq!(held, Some(stopped(StopScope::Repairs, hour(1))));
    assert_eq!((binding(&sim, of_row(2)), runs(&sim, 2)), (None, 4));
}

/// T-2 repaired pull request 7 under a STOP on the repairs, and no host has a
/// slot for the review of its head.
fn repaired_under_a_stop(until: Timestamp) -> (Sim, Waiter) {
    let mut sim = opened(1);
    show_red(&mut sim, 7, HEAD);
    stop(&mut sim, StopScope::Repairs, until);
    slots(&mut sim, 0);
    pushes(&mut sim, 2, 1, HEAD2);
    show_green(&mut sim, 7, HEAD2);
    let (job, _) = active_review(&sim, 7).unwrap();
    (sim, Waiter::Job { job_id: JobId(job) })
}

#[test]
fn the_review_of_a_repaired_head_goes_on_under_it_and_waits_for_a_hard_one_beside_it() {
    let (mut alone, review) = repaired_under_a_stop(hour(1));
    slots(&mut alone, 9);
    assert_eq!(binding(&alone, review), None);

    for of_repairs in [1, 2, 3] {
        let (mut sim, review) = repaired_under_a_stop(hour(of_repairs));
        stop(&mut sim, StopScope::Hard, hour(2));
        slots(&mut sim, 9);
        let under_it = binding(&sim, review);
        sim.wait(Span::hours(2));
        slots(&mut sim, 9);

        assert_eq!(under_it, Some(stopped(StopScope::Hard, hour(2))));
        assert_eq!(binding(&sim, review), None, "{of_repairs} h");
        sim.assert_replays();
    }
}

#[test]
fn a_repair_waits_for_the_last_of_a_hard_stop_and_one_on_the_repairs() {
    for (of_repairs, hard, named) in [
        (1, 2, StopScope::Hard),
        (2, 1, StopScope::Repairs),
        (2, 2, StopScope::Hard),
    ] {
        let (mut sim, at) = being_repaired();
        stop(&mut sim, StopScope::Repairs, hour(of_repairs));
        stop(&mut sim, StopScope::Hard, hour(hard));

        sim.input(death(at, Cause::InvalidResult));

        assert_eq!(binding(&sim, of_row(2)), Some(stopped(named, hour(2))));
    }
}

// ---------- a hard STOP (F4-J86) ----------

/// The pull request needs nobody, so it has no alert.
#[test]
fn a_round_under_a_hard_stop_waits_for_its_end_and_starts_by_itself() {
    let mut sim = opened(1);
    stop(&mut sim, StopScope::Hard, hour(30));
    show_red(&mut sim, 7, HEAD);
    let under_it = (runs(&sim, 2), binding(&sim, of_row(2)), on_prs(&sim));

    sim.advance(Span::hours(30));
    slots(&mut sim, 4);

    let by_the_stop = Some(stopped(StopScope::Hard, hour(30)));
    assert_eq!(under_it, (0, by_the_stop, vec![]));
    assert_eq!((runs(&sim, 2), sim.state.tasks.len()), (1, 2));
    sim.assert_no_launch_under_a_hard_stop();
    sim.assert_replays();
}

/// The run of T-2 goes on under the STOP, and what it pushes fails. None of the
/// rows that came and went after it had a run, so they used up no round and not
/// the head.
#[test]
fn what_the_pull_request_needs_at_the_end_of_a_long_hard_stop_is_what_starts() {
    let (mut sim, _) = being_repaired();
    stop(&mut sim, StopScope::Hard, hour(30));
    pushes(&mut sim, 2, 1, HEAD2);
    let shows: [Shows; 4] = [show_red, show_green, show_red, show_conflict];
    let made = shows.map(|shows| {
        sim.advance(Span::hours(6));
        let decisions = shows(&mut sim, 7, HEAD2);
        titles(&decisions).join(", ")
    });
    let under_it = sim.state.live_attempts().count();

    sim.advance(Span::hours(6));
    slots(&mut sim, 4);

    let second = "fix round 2 of acme/widgets#7";
    assert_eq!(made, [second, "", second, second]);
    assert_eq!(under_it, 0);
    let ended = [3, 4].map(|n| (sim.task_state(n), runs(&sim, n)));
    assert_eq!(ended, [(DONE, 0), (DONE, 0)]);
    let fix = sim.state.tasks[&TaskId(5)].fix_of.as_ref().unwrap();
    assert_eq!((&fix.reason, runs(&sim, 5)), (&FixReason::Conflict, 1));
    sim.assert_no_launch_under_a_hard_stop();
}

/// The STOP was for a reboot, and ended while the core was down.
#[test]
fn after_a_hard_stop_and_a_restart_a_repair_waits_for_an_answer_of_github() {
    let mut sim = opened(1);
    stop(&mut sim, StopScope::Hard, hour(1));
    show_red(&mut sim, 7, HEAD);
    sim.advance(Span::hours(5));
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    let before = (runs(&sim, 2), held(&sim, 2));

    show_green(&mut sim, 7, HEAD);

    let waits = "waits for an answer of GitHub about acme/widgets#7".to_owned();
    assert_eq!(before, (0, Some(waits)));
    assert_eq!((sim.task_state(2), runs(&sim, 2)), (DONE, 0));
}

#[test]
fn of_the_repairs_that_waited_for_a_hard_stop_one_starts_at_a_time() {
    let mut sim = opened(3);
    stop(&mut sim, StopScope::Hard, hour(1));
    for number in [7, 8, 9] {
        show_red(&mut sim, number, HEAD);
    }
    let under_it = [4, 5, 6].map(|n| is_live(&sim, n));

    clear(&mut sim, StopScope::Hard);

    assert_eq!(under_it, [false; 3]);
    assert_eq!([4, 5, 6].map(|n| is_live(&sim, n)), [true, false, false]);
    assert_eq!(
        [5, 6].map(|n| held(&sim, n)),
        [4, 4].map(|n| Some(behind(n)))
    );
}

fn drop_row(sim: &mut Sim, n: u64) {
    let command = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "I go on with it".into(),
    });
    assert_eq!(sim.state.admit(&command), Ok(()));
    sim.input(command);
}

fn clear(sim: &mut Sim, scope: StopScope) {
    sim.input(EventBody::StopCleared(StopCleared { scope }));
}

#[test]
fn a_person_ends_the_repairs_of_one_pull_request_and_keeps_it_open() {
    let (mut sim, at) = being_repaired();
    stop(&mut sim, StopScope::Repairs, hour(1));
    sim.input(death(at, Cause::InvalidResult));
    drop_row(&mut sim, 2);
    clear(&mut sim, StopScope::Repairs);
    show_red(&mut sim, 7, HEAD);

    let rows = [1, 2].map(|n| sim.task_state(n));
    let reason = DropReason::User;
    assert_eq!(rows, [TaskState::Running, TaskState::Dropped { reason }]);
    let kinds: Vec<_> = on_prs(&sim).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, [AlertKind::PrRed]);
    assert_eq!(sim.state.live_attempts().count(), 0);
}

/// Once its pull request is closed T-1 would start again. A STOP holds it for
/// the time that the drop takes, and one on its area is enough for that.
#[test]
fn a_person_ends_the_whole_task_under_a_stop_that_holds_it() {
    for scope in [StopScope::Hard, StopScope::Area("core".into())] {
        let (mut sim, at) = being_repaired();
        stop(&mut sim, scope.clone(), hour(1));
        show(&mut sim, 7, HEAD, |shown| shown.state = PrState::Closed);
        sim.input(death(at, Cause::Cancelled));
        drop_row(&mut sim, 1);
        clear(&mut sim, scope);

        let reasons = [DropReason::User, DropReason::PrClosed];
        let dropped = reasons.map(|reason| TaskState::Dropped { reason });
        assert_eq!([1, 2].map(|n| sim.task_state(n)), dropped);
        assert_eq!(sim.state.live_attempts().count(), 0);
    }
}

/// Its pull request has an alert, and the round starts by itself.
#[test]
fn a_pull_request_that_waits_for_the_end_of_the_stop_is_no_idle_factory() {
    let idle = |sim: &mut Sim| {
        sim.wait(Span::hours(3));
        let mut alerts = sim.state.alerts.iter();
        alerts.any(|alert| alert.kind == AlertKind::Idle)
    };
    let mut waits = opened(1);
    stop(&mut waits, StopScope::Repairs, hour(9));
    show_red(&mut waits, 7, HEAD);
    assert!(!idle(&mut waits));

    // GitHub has to answer about pull request 8, and no STOP hides that.
    let mut beside_another = opened(2);
    stop(&mut beside_another, StopScope::Repairs, hour(9));
    show_red(&mut beside_another, 7, HEAD);
    assert!(idle(&mut beside_another));

    let mut needs_a_person = opened(1);
    stop(&mut needs_a_person, StopScope::Repairs, hour(9));
    show(&mut needs_a_person, 7, HEAD, |shown| {
        shown.checks[0].conclusion = Some(Conclusion::Cancelled);
    });
    assert!(idle(&mut needs_a_person));
}
