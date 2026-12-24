//! Flow 5 §8.2: the checkpoint directive, and the kill at `TOKEN_CEILING`.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::json;

fn issued(at: AttemptRef, at_turn: u32, at_context_tokens: u64) -> EventBody {
    EventBody::DirectiveIssued(DirectiveIssued {
        at,
        kind: DirectiveKind::Checkpoint,
        at_turn,
        at_context_tokens,
    })
}

fn delivered(at: AttemptRef) -> EventBody {
    EventBody::DirectiveDelivered(DirectiveDelivered {
        host_id: "h1".into(),
        at,
        channel: "stdin".into(),
    })
}

/// The next turn of the run, with a session of `context_tokens`.
fn turn_of(at: AttemptRef, turn_no: u32, context_tokens: u64) -> EventBody {
    EventBody::RuntimeTurn(RuntimeTurn {
        host_id: "h1".into(),
        at,
        job_seq: u64::from(turn_no),
        turn_no,
        input_tokens: 100,
        output_tokens: 20,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        context_tokens,
    })
}

/// The decisions of `n` more turns.
fn turns(sim: &mut Sim, at: AttemptRef, n: u32) -> Vec<EventBody> {
    (1..=n).flat_map(|no| sim.input(turn(at, no))).collect()
}

/// Whether the core still owes the host the directive.
fn is_owed(sim: &Sim, at: AttemptRef) -> bool {
    sim.state.outbox().contains(&Intent::Checkpoint {
        at,
        host_id: "h1".into(),
    })
}

fn checkpoint(at: AttemptRef) -> EventBody {
    result(at, worker_payload(&json!({"outcome": "checkpoint"})), None)
}

fn killed_for_its_budget(at: AttemptRef) -> Vec<EventBody> {
    vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason: KillReason::BudgetExceeded,
    })]
}

/// T-1 runs and has its directive.
fn told() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    turns(&mut sim, at, 75);
    sim.input(delivered(at));
    (sim, at)
}

#[test]
fn a_run_at_its_turn_budget_is_told_once_to_hand_over() {
    let (mut sim, at) = Sim::running();

    let before = turns(&mut sim, at, 74);
    let at_the_budget = sim.input(turn(at, 75));
    let owed = is_owed(&sim, at);
    sim.input(delivered(at));
    let after = turns(&mut sim, at, 74);

    assert_eq!(before, vec![]);
    assert_eq!(at_the_budget, vec![issued(at, 75, 1_150)]);
    assert!(owed);
    assert_eq!(after, vec![]);
    assert!(!is_owed(&sim, at));
    sim.assert_replays();
}

#[test]
fn a_run_at_its_token_budget_is_told_before_its_turn_budget() {
    let (mut sim, at) = Sim::running();

    let below = sim.input(turn_of(at, 1, 249_999));
    let at_the_budget = sim.input(turn_of(at, 2, 250_000));

    assert_eq!(below, vec![]);
    assert_eq!(at_the_budget, vec![issued(at, 2, 250_000)]);
}

#[test]
fn a_directive_that_no_daemon_reports_as_delivered_stays_owed_and_is_issued_once() {
    let (mut sim, at) = Sim::running();
    turns(&mut sim, at, 75);

    let later = turns(&mut sim, at, 20);

    assert_eq!(later, vec![]);
    assert!(is_owed(&sim, at));
}

#[test]
fn a_handover_is_no_counted_death_and_the_next_run_has_a_budget_of_its_own() {
    let (mut sim, at) = told();

    sim.input(checkpoint(at));

    let next = sim.current(1);
    assert_eq!(
        sim.attempt_state(at),
        AttemptState::Dead {
            cause: Cause::Checkpoint,
            counted: false
        }
    );
    assert_eq!(next.attempt, 2);
    assert_eq!(
        sim.state.attempt(next).map(|a| a.reason),
        Some(AttemptReason::Checkpoint)
    );
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 0);
    sim.start(next);
    assert_eq!(turns(&mut sim, next, 74), vec![]);
    assert_eq!(sim.input(turn(next, 75)), vec![issued(next, 75, 1_150)]);
}

#[test]
fn a_run_that_ignores_the_directive_dies_at_the_turn_ceiling_and_counts() {
    let (mut sim, at) = told();

    let decisions = sim.input(death(at, Cause::BudgetExceeded));

    assert_eq!(
        decisions[0],
        classified(at, Cause::BudgetExceeded, AttestedBy::Daemon, true)
    );
}

#[test]
fn a_finish_after_the_directive_is_taken_as_a_finish() {
    let (mut sim, at) = told();

    sim.input(finish_with_branch(at, HEAD));

    assert_eq!(sim.attempt_state(at), AttemptState::Ended);
    assert_eq!(sim.state.jobs[&at.job_id].state, JobState::Succeeded);
}

#[test]
fn a_run_that_reaches_its_token_ceiling_is_killed_and_the_death_counts() {
    let (mut sim, at) = Sim::running();
    sim.input(turn_of(at, 1, 250_000));
    sim.input(delivered(at));

    let below = sim.input(turn_of(at, 2, 374_999));
    let at_the_ceiling = sim.input(turn_of(at, 3, 375_000));
    let later = sim.input(turn_of(at, 4, 380_000));
    let dead = sim.input(death(at, Cause::BudgetExceeded));

    assert_eq!(below, vec![]);
    assert_eq!(at_the_ceiling, killed_for_its_budget(at));
    assert_eq!(later, vec![]);
    assert_eq!(
        dead[0],
        classified(at, Cause::BudgetExceeded, AttestedBy::Core, true)
    );
}

/// The end of the run was on its way when the directive was issued.
#[test]
fn a_directive_is_owed_to_no_run_that_ended() {
    for end in [
        |at| finish_with_branch(at, HEAD),
        |at| death(at, Cause::Unknown),
        checkpoint,
    ] {
        let (mut sim, at) = Sim::running();
        turns(&mut sim, at, 75);
        assert!(is_owed(&sim, at));

        sim.input(end(at));
        let late = sim.input(delivered(at));

        assert!(!is_owed(&sim, at));
        assert_eq!(late, vec![]);
    }
}

#[test]
fn a_run_that_the_core_kills_is_told_nothing() {
    let (mut sim, at) = Sim::running();
    turns(&mut sim, at, 74);
    sim.input(limit_error(at, sim.clock + Span::hours(1)));

    let decisions = sim.input(turn(at, 75));

    assert_eq!(decisions, vec![]);
    assert!(!is_owed(&sim, at));
}

/// §7.4: the daemon asks such a run for its result alone, in three turns.
#[test]
fn a_run_that_is_asked_for_its_result_is_told_nothing() {
    let resumed = |at| {
        EventBody::AttemptResultResumed(AttemptResultResumed {
            host_id: "h1".into(),
            at,
            errors: vec!["payload.outcome: missing".into()],
            context_tokens: 40_000,
        })
    };
    let (mut sim, at) = Sim::running();
    turns(&mut sim, at, 74);
    sim.input(resumed(at));
    assert_eq!(turns(&mut sim, at, 3), vec![]);

    let (mut sim, at) = Sim::running();
    turns(&mut sim, at, 75);
    sim.input(resumed(at));
    assert!(!is_owed(&sim, at));
}

/// A `Register` ends every run of the time before it (§3.5).
#[test]
fn a_restart_of_the_core_or_the_daemon_neither_repeats_nor_adds_a_directive() {
    for (before, reboots) in [(74, true), (75, true), (74, false), (75, false)] {
        let (mut sim, at) = Sim::running();
        turns(&mut sim, at, before);
        let mut decisions = Vec::new();
        if reboots {
            decisions.extend(sim.boot(config(None)));
            // From the spool of the daemon.
            decisions.extend(sim.input(turn(at, before + 1)));
        }
        decisions.extend(sim.input(register("h1", 16, &[at])));
        decisions.extend(sim.input(turn(at, before + 2)));

        assert!(!names(&decisions).contains(&"directive.issued"));
        assert!(!is_owed(&sim, at));
        assert_eq!(
            sim.attempt_state(at),
            AttemptState::Dead {
                cause: Cause::CoreRestart,
                counted: false
            }
        );
        sim.assert_replays();
    }
}

/// F5-J100: a review has no outcome to hand over with. Its ceilings hold.
#[test]
fn a_review_past_its_budgets_is_told_nothing_and_is_killed_at_its_token_ceiling() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let at = reviewed_by_the_core(&mut sim);

    let past_both = turns(&mut sim, at, 80)
        .into_iter()
        .chain(sim.input(turn_of(at, 81, 400_000)))
        .chain(sim.input(turn_of(at, 82, 599_999)))
        .collect::<Vec<_>>();
    let at_the_ceiling = sim.input(turn_of(at, 83, 600_000));

    assert_eq!(past_both, vec![]);
    assert!(!is_owed(&sim, at));
    assert_eq!(at_the_ceiling, killed_for_its_budget(at));
}

/// T-1's job after `n` handovers, and the alerts that they raised, with the
/// number of the handover. `head` gives the pushed head after each, from which
/// the next run starts: `""` is no branch, and `None` one that the daemon could
/// not read.
fn handed_over(n: u32, head: impl Fn(u32) -> Option<&'static str>) -> (Sim, Vec<(u32, Alert)>) {
    handed_over_by(task(1, Priority::P2), n, head)
}

fn handed_over_by(
    row: TaskCreated,
    n: u32,
    head: impl Fn(u32) -> Option<&'static str>,
) -> (Sim, Vec<(u32, Alert)>) {
    let mut sim = Sim::ready();
    sim.start_row(row);
    let mut raised = Vec::new();
    for no in 1..=n {
        let at = sim.current(1);
        assert_eq!(at.attempt, no);
        if no > 1 {
            sim.start_from(at, head(no - 1).unwrap_or_default());
        }
        let mut handover = checkpoint(at);
        if let EventBody::ResultReceived(received) = &mut handover {
            received.branch_absent = head(no) == Some("");
            received.branch_attestation = head(no)
                .filter(|sha| !sha.is_empty())
                .map(|sha| attestation("task/T-1", sha));
        }
        for decision in sim.input(handover) {
            if let EventBody::AlertRaised(alert) = decision {
                raised.push((no, alert));
            }
        }
    }
    (sim, raised)
}

#[test]
fn the_fifth_handover_of_a_job_raises_one_alert_and_the_job_goes_on() {
    for (first, fifth, what) in [
        (
            Some(HEAD),
            Some(HEAD),
            "the branch task/T-1 has not moved since the first of them",
        ),
        (
            Some(HEAD),
            Some(HEAD2),
            "the branch task/T-1 has moved since the first of them",
        ),
        (
            Some(""),
            Some(HEAD),
            "the branch task/T-1 has moved since the first of them",
        ),
        (Some(HEAD), Some(""), "the branch task/T-1 is not pushed"),
        (
            Some(HEAD),
            None,
            "whether the branch task/T-1 has moved since the first of them is not known",
        ),
    ] {
        let (sim, raised) = handed_over(7, |no| match no {
            1 => first,
            5 => fifth,
            _ => Some(HEAD2),
        });

        let job = sim.current(1).job_id;
        let detail = format!(
            "5 runs of {job} handed over, and {what}. No number of handovers ends a job. To step \
             in, hold T-1 back with `core stop set --scope 'task-class=worker:core:linux' \
             --until <time> --reason <text>`, which holds the other tasks of its class too, and \
             wait until its run ends. Then push the help to task/T-1: the next run starts from \
             the remote head of that branch. Or give the task up with `core task drop T-1 \
             --reason <text>`, which is final. After either one, clear the STOP with `core stop \
             clear --scope 'task-class=worker:core:linux'`"
        );
        let alert = Alert {
            kind: AlertKind::Handovers,
            subject: Subject::Task { task_id: TaskId(1) },
            detail,
        };
        assert_eq!(raised, [(5, alert)]);
        assert_eq!(sim.current(1).attempt, 8);
        assert_eq!(sim.state.jobs[&job].counted_deaths, 0);
        sim.assert_replays();
    }
}

/// A run can choose the area of a task, and a person pastes the command.
#[test]
fn a_shell_runs_nothing_of_the_area_in_the_commands_of_the_alert() {
    for (area, word) in [
        (
            "x$(echo RAN >&2)",
            "'task-class=worker:x$(echo RAN >&2):linux'",
        ),
        (
            "it's `echo RAN`",
            r"'task-class=worker:it'\''s `echo RAN`:linux'",
        ),
    ] {
        let mut row = task(1, Priority::P2);
        row.footprint.area = area.into();
        let (_, raised) = handed_over_by(row, 5, |_| Some(HEAD));

        let detail = &raised[0].1.detail;
        let scopes: Vec<&str> = detail.split("--scope ").skip(1).collect();
        assert_eq!(scopes.len(), 2);
        assert!(
            scopes[0].starts_with(&format!("{word} --until <time>")),
            "{detail}"
        );
        assert_eq!(scopes[1], format!("{word}`"));
    }
}

/// The commands that the alert names, one after the other.
#[test]
fn a_stop_holds_a_task_back_after_its_handover_until_it_is_cleared_and_a_drop_ends_it() {
    let (mut sim, _) = handed_over(5, |_| Some(HEAD));
    let at = sim.current(1);
    sim.start(at);
    let scope = StopScope::TaskClass(worker_class());
    sim.input(EventBody::StopSet(StopSet {
        scope: scope.clone(),
        until: T0 + Span::hours(48),
        reason: "T-1 hands over and over".into(),
    }));

    sim.input(checkpoint(at));
    let after_the_run = sim.task_state(1);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: scope.clone(),
    }));
    let next = sim.current(1);
    sim.start_from(next, HEAD2);
    let helped = sim.state.attempt(next).unwrap().state.clone();

    sim.input(EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(48),
        reason: "T-1 is too large".into(),
    }));
    sim.input(checkpoint(next));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "too large".into(),
    }));

    assert_eq!(after_the_run, TaskState::Queued { not_before: None });
    assert_eq!(
        (next.attempt, helped),
        (at.attempt + 1, AttemptState::Running)
    );
    assert!(matches!(sim.task_state(1), TaskState::Dropped { .. }));
}
