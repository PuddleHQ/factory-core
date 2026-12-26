//! Flow 1 §4 and flow 6 §4, §5, §7: a fix row, which repairs the pull request
//! of another row. `rounds.rs` tests when the core starts one. A test that needs
//! a row which the core would not start adds it with [`add_fix`].

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{Binding, RepairHold};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{AttemptState, NextRemoval};
use fc_domain::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::ops::Range;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const DROPPED: TaskState = TaskState::Dropped {
    reason: DropReason::PrClosed,
};
const CAPPED: TaskState = TaskState::Blocked {
    reason: BlockedReason::RelaunchCap,
};
const NONE: [&str; 0] = [];
const DONE: TaskState = TaskState::Done { finished_by: None };

/// T-`n`, which repairs PR 7 of T-1, in no area.
fn fix_row(n: u64) -> TaskCreated {
    let mut row = common::fix_row(n);
    row.footprint.area.clear();
    row
}

fn add_fix(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    add_repair(sim, fix_row(n))
}

fn apply(state: &mut State, recorded_at: Timestamp, body: EventBody) {
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
}

/// Folds events that no rule decides yet, and lets the core decide.
fn fold_in(sim: &mut Sim, bodies: Vec<EventBody>) -> Vec<EventBody> {
    for body in bodies {
        apply(&mut sim.state, sim.clock, body);
    }
    sim.tick()
}

const OF_A_WORKER: Applied = Applied::Worker {
    outcome: WorkerOutcome::Finish,
};
const OF_A_FIXER: Applied = Applied::Fixer {
    outcome: FixerOutcome::Finish,
};

/// The run `at` ends, and says that it pushed `sha` to the branch of T-1. For a
/// log that the rules do not make: a head that it attests is not in it.
fn push_of(at: AttemptRef, outcome: Applied, sha: &str) -> [EventBody; 4] {
    let result = if outcome == OF_A_FIXER {
        fixer_pushed(at, "task/T-1", sha)
    } else {
        finish_with_branch(at, sha)
    };
    [
        result,
        EventBody::ResultApplied(ResultApplied { at, outcome }),
        released(at, ReleaseCause::Ended),
        job_finished(at.job_id.0, JobOutcome::Succeeded),
    ]
}

/// The run `at` of a fix row ends, and pushed `sha` to the branch of T-1.
fn pushes(sim: &mut Sim, at: AttemptRef, sha: &str) -> Vec<EventBody> {
    let decisions = sim.input(fixer_pushed(at, "task/T-1", sha));
    assert!(
        decisions.contains(&head_attested(7, sha, at)),
        "{decisions:?}"
    );
    decisions
}

/// GitHub shows PR 7 now.
fn show(sim: &mut Sim, sha: &str, change: impl FnOnce(&mut PrObserved)) -> Vec<EventBody> {
    let mut shown = seen(7, sha);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

fn show_green(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |_| {})
}

fn show_armed(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.auto_merge = true)
}

fn show_red(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| {
        shown.checks[0].conclusion = Some(Conclusion::Failure);
    })
}

/// `ci` was stopped, and only a person starts it again (F6-J172).
fn show_stopped(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.checks[0].conclusion = STOPPED)
}

/// The core then makes the row that repairs it.
fn show_conflict(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.mergeable = Mergeable::Conflicting)
}

fn show_closed(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.state = PrState::Closed)
}

fn show_merged(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.state = PrState::Merged)
}

fn branch_run(workflow: &str, sha: &str, conclusion: Conclusion) -> EventBody {
    EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: sha.into(),
        workflow: workflow.into(),
        conclusion,
        run_id: 5,
    })
}

/// PR 7 of T-1 is open at `HEAD`, and the core's review passes that head.
fn reviewed() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    show_green(&mut sim, HEAD);
    pass(&mut sim, head(7, HEAD));
    sim
}

/// The core armed `HEAD`, and GitHub shows it.
fn armed_by_the_core() -> Sim {
    let mut sim = reviewed();
    sim.input(armed(HEAD));
    show_armed(&mut sim, HEAD);
    sim
}

/// PR 7 is red at `HEAD`, and T-2, which the core made, runs to repair it.
fn being_fixed() -> (Sim, AttemptRef) {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    let at = sim.current(2);
    sim.start(at);
    (sim, at)
}

/// The heads that `decisions` ask to arm.
fn arms(decisions: &[EventBody]) -> Vec<&str> {
    let mut heads = Vec::new();
    for event in decisions {
        if let EventBody::LanderArmRequested(arm) = event {
            heads.push(arm.head_sha.as_str());
        }
    }
    heads
}

fn disarm(sha: &str, reason: DisarmReason) -> LanderDisarm {
    LanderDisarm {
        pr: pr(7),
        head_sha: sha.into(),
        reason,
    }
}

fn disarms(decisions: &[EventBody]) -> Vec<LanderDisarm> {
    let mut asked = Vec::new();
    for event in decisions {
        if let EventBody::LanderDisarmRequested(disarm) = event {
            asked.push(disarm.clone());
        }
    }
    asked
}

fn kill(at: AttemptRef) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    })
}

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

fn unstick(n: u64) -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "try again".into(),
        surgery_id: None,
    })
}

fn refusal(sim: &Sim, command: &EventBody) -> String {
    admitted(&sim.state, command).unwrap_err().to_string()
}

/// Every run of row `n` ends with a death that counts, until its row blocks.
fn spend_relaunches(sim: &mut Sim, n: u64) {
    for _ in 0..3 {
        let at = sim.current(n);
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
    assert_eq!(sim.task_state(n), CAPPED);
}

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

fn refused(sha: &str, fact: String) -> EventBody {
    EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
        pr: pr(7),
        head_sha: sha.into(),
        rule: PrecheckRule::P1,
        binding_fact: fact,
    })
}

fn no_head_of(n: u64) -> EventBody {
    refused(HEAD, format!("the last fix row, T-{n}, attested no head"))
}

/// No host speaks for `mins` minutes.
fn silence(sim: &mut Sim, mins: i64) -> Vec<EventBody> {
    let mut decisions = Vec::new();
    for _ in 0..mins {
        sim.clock = sim.clock + Span::mins(1);
        decisions.extend(sim.tick());
    }
    decisions
}

fn kinds(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|alert| alert.kind).collect()
}

fn has_job(decisions: &[EventBody]) -> bool {
    names(decisions).contains(&"job.created")
}

fn stop_landings(sim: &mut Sim) {
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "a release".into(),
    }));
}

fn take_every_slot(sim: &mut Sim) {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, 0)];
    sim.input(EventBody::HostRegistered(host));
}

// ---------- the fence ----------

#[test]
fn an_armed_head_is_disarmed_when_a_fix_row_starts_and_not_armed_while_it_runs() {
    let mut sim = armed_by_the_core();

    let on_start = show(&mut sim, HEAD, |shown| {
        shown.auto_merge = true;
        shown.mergeable = Mergeable::Conflicting;
    });
    let at = sim.current(2);
    sim.start(at);
    sim.input(took_out(disarm(HEAD, DisarmReason::LiveAttempt)));
    let while_it_runs = show_green(&mut sim, HEAD);

    assert_eq!(
        disarms(&on_start),
        [disarm(HEAD, DisarmReason::LiveAttempt)]
    );
    assert_eq!(while_it_runs, vec![]);
}

#[test]
fn the_head_that_a_fix_row_attested_is_armed_after_its_review_and_no_other_head() {
    let (mut sim, at) = being_fixed();
    let on_end = pushes(&mut sim, at, HEAD2);

    let on_new_head = show_green(&mut sim, HEAD2);
    let on_verdict = pass(&mut sim, head(7, HEAD2));
    let on_foreign_head = show_green(&mut sim, HEAD3);

    assert_eq!(arms(&on_end), NONE);
    assert_eq!(arms(&on_new_head), NONE);
    assert_eq!(arms(&on_verdict), [HEAD2]);
    assert_eq!(
        on_foreign_head[0],
        refused(HEAD3, format!("the last fix row, T-2, attested {HEAD2}"))
    );
    assert_eq!(arms(&on_foreign_head), NONE);
}

// ---------- the end of the pull request ----------

#[test]
fn a_person_who_closes_the_pull_request_ends_its_fix_row_first_and_then_requeues_its_row() {
    let (mut sim, at) = being_fixed();

    let on_close = show_closed(&mut sim, HEAD);
    let on_death = sim.input(death(at, Cause::Cancelled));

    assert_eq!(on_close[0], kill(at));
    assert_eq!(sim.task_state(2), DROPPED);
    let requeued = changed(
        1,
        TaskState::Running,
        queued(None),
        TransitionCause::PrClosed,
    );
    let dropped = changed(2, TaskState::Running, DROPPED, TransitionCause::PrClosed);
    let order: Vec<_> = on_death
        .iter()
        .filter(|event| **event == requeued || **event == dropped)
        .collect();
    assert_eq!(order, [&dropped, &requeued]);
}

#[test]
fn a_row_is_not_dropped_while_a_fix_row_of_its_pull_request_runs() {
    let (sim, _) = being_fixed();

    assert_eq!(
        refusal(&sim, &drop_task(1)),
        "T-2 repairs the pull request of T-1 and has a live attempt: wait for the end of its run"
    );
}

#[test]
fn a_fix_row_is_done_with_the_first_green_run_of_the_integration_branch_after_the_merge() {
    let (mut sim, at) = being_fixed();
    pushes(&mut sim, at, HEAD2);
    show_green(&mut sim, HEAD2);
    pass(&mut sim, head(7, HEAD2));
    sim.input(branch_run("ci", "b1", Conclusion::Success));

    show_merged(&mut sim, HEAD2);
    let at_the_merge = (sim.task_state(1), sim.task_state(2));
    sim.input(branch_run("ci", "b2", Conclusion::Failure));
    let on_red = sim.task_state(2);
    let alerts = sim.state.alerts.clone();
    let on_green = sim.input(branch_run("ci", "b3", Conclusion::Success));

    assert_eq!(at_the_merge, (DONE, TaskState::Running));
    assert_eq!(on_red, TaskState::Running);
    assert_eq!(
        alerts,
        [Alert {
            kind: AlertKind::IntegrationRed,
            subject: Subject::Repo { repo: REPO.into() },
            detail: "ci run 5".into(),
        }]
    );
    assert_eq!(
        on_green[0],
        changed(2, TaskState::Running, DONE, TransitionCause::PrsMerged)
    );
}

// ---------- a run that may live on after its death ----------

/// The row of the lost run ended with it, so no next run of it takes the hold
/// over: the refusal asks for a person.
#[test]
fn a_run_of_a_fix_row_whose_host_never_answers_the_kill_holds_the_head_of_the_owner() {
    let (mut sim, at) = being_fixed();
    show_closed(&mut sim, HEAD);
    show_green(&mut sim, HEAD);

    let decisions = sim.wait(Span::mins(6));
    let states = (sim.task_state(1), sim.task_state(2));
    let alerts = kinds(&sim);
    let on_the_same_head = show_green(&mut sim, HEAD);
    let a_way_out = admitted(&sim.state, &unstick(1));
    let on_the_late_end = sim.input(death(at, Cause::Cancelled));

    assert_eq!(states, (TaskState::Running, DROPPED));
    assert_eq!(arms(&decisions), NONE);
    assert!(decisions.contains(&no_head_of(2)), "{decisions:?}");
    assert!(alerts.contains(&AlertKind::PrRefused), "{alerts:?}");
    assert_eq!(arms(&on_the_same_head), NONE);
    assert_eq!(a_way_out, Ok(()));
    assert_eq!(arms(&on_the_late_end), [HEAD]);
    assert!(!kinds(&sim).contains(&AlertKind::PrRefused));
    sim.assert_replays();
}

/// The run hangs, and nobody closes the pull request.
#[test]
fn a_fix_row_that_waits_after_a_lost_run_holds_the_head_that_turned_green() {
    let (mut sim, at) = being_fixed();
    while sim.attempt_state(at).is_live() {
        sim.wait(Span::mins(1));
    }
    let waits = sim.task_state(2);

    let on_green = show_green(&mut sim, HEAD);

    assert!(matches!(waits, TaskState::Queued { .. }), "{waits:?}");
    assert_eq!(sim.clock, T0 + Span::mins(25));
    assert_eq!(arms(&on_green), NONE);
    assert!(on_green.contains(&no_head_of(2)), "{on_green:?}");
}

/// The next run ends with a word of its host. The one before it never did.
#[test]
fn a_run_on_a_lost_host_holds_the_head_also_after_the_next_run_died() {
    let (mut sim, first) = being_fixed();
    silence(&mut sim, 11);
    let of_the_first = sim.attempt_state(first);
    sim.input(register("h1", 16, &[]));
    let second = sim.current(2);
    sim.start(second);
    sim.input(death(second, Cause::Network));

    let after_the_second = show_green(&mut sim, HEAD);

    let lost = AttemptState::Dead {
        cause: Cause::HostLost,
        counted: false,
    };
    assert_eq!(of_the_first, lost);
    assert_eq!(second, at(first.job_id.0, 2));
    assert_eq!(arms(&after_the_second), NONE);
    assert_eq!(sim.state.landing(&pr(7)).unwrap().refusal, {
        let binding_fact = "the last fix row, T-2, attested no head".into();
        let rule = PrecheckRule::P1;
        Some(state::Refusal { rule, binding_fact })
    });
}

/// The host is lost before it accepts the run. It may have the order to start it,
/// which goes out with the token.
#[test]
fn a_run_that_a_lost_host_did_not_accept_holds_the_head_when_its_order_went_out() {
    let arms_after = |is_ordered: bool| {
        let mut sim = reviewed();
        show_red(&mut sim, HEAD);
        add_fix(&mut sim, 2);
        let at = sim.current(2);
        if is_ordered {
            sim.input(minted(at));
        }
        silence(&mut sim, 11);
        assert!(!sim.attempt_state(at).is_live());
        arms(&show_green(&mut sim, HEAD)).len()
    };

    assert_eq!((arms_after(true), arms_after(false)), (0, 1));
}

/// The start deadline ends a run that was told to stop, and its row with it. The
/// daemon can still start it.
#[test]
fn a_run_that_its_host_never_started_holds_the_head() {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    let at = sim.current(2);
    sim.input(minted(at));
    show_closed(&mut sim, HEAD);
    show_stopped(&mut sim, HEAD);
    sim.wait(Span::mins(10));

    let on_green = show_green(&mut sim, HEAD);

    assert_eq!(sim.task_state(2), DROPPED);
    assert_eq!(arms(&on_green), NONE);
    assert!(on_green.contains(&no_head_of(2)), "{on_green:?}");
}

/// `pr.head_attested` is in the batch of the `result.applied` (flow 6 §2). A
/// core that recorded it a pass later arms nothing in between.
#[test]
fn the_old_head_is_not_armed_between_the_result_of_a_fix_row_and_its_attestation() {
    let (mut sim, at) = being_fixed();
    show_green(&mut sim, HEAD);

    let on_the_result = fold_in(&mut sim, push_of(at, OF_A_FIXER, HEAD2).to_vec());
    let on_the_attestation = fold_in(&mut sim, vec![head_attested(7, HEAD2, at)]);
    show_green(&mut sim, HEAD2);
    let on_the_verdict = pass(&mut sim, head(7, HEAD2));

    assert_eq!(arms(&on_the_result), NONE);
    assert!(on_the_result.contains(&no_head_of(2)), "{on_the_result:?}");
    assert_eq!(arms(&on_the_attestation), NONE);
    assert_eq!(arms(&on_the_verdict), [HEAD2]);
}

// ---------- what else can hold or push the head ----------

#[test]
fn a_fix_row_takes_a_head_that_the_core_armed_out_of_the_merge_queue() {
    let mut sim = armed_by_the_core();
    let entry = QueueEntry {
        state: "QUEUED".into(),
        enqueued_at: None,
        commit_sha: None,
    };
    show(&mut sim, HEAD, |shown| {
        shown.queue_entry = Some(entry.clone());
    });

    let on_start = show(&mut sim, HEAD, |shown| {
        shown.queue_entry = Some(entry);
        shown.mergeable = Mergeable::Conflicting;
    });

    assert!(has_job(&on_start));
    assert_eq!(
        disarms(&on_start),
        [disarm(HEAD, DisarmReason::LiveAttempt)]
    );
}

#[test]
fn an_arm_that_was_not_carried_out_is_withdrawn_when_a_fix_row_starts() {
    let mut sim = reviewed();
    let arms_owed = |sim: &Sim| {
        let outbox = sim.state.outbox();
        let is_arm = |intent: &&Intent| matches!(intent, Intent::Arm { .. });
        outbox.iter().filter(is_arm).count()
    };
    let before = arms_owed(&sim);

    let on_start = show_conflict(&mut sim, HEAD);

    assert_eq!((before, arms_owed(&sim)), (1, 0));
    assert_eq!(disarms(&on_start), []);
}

#[test]
fn the_end_of_another_row_leaves_the_head_that_a_fix_row_attested() {
    let mut sim = reviewed();
    let of_another_row = sim.start_row(without_area(3));
    show_red(&mut sim, HEAD);
    let at = sim.current(4);
    sim.start(at);
    pushes(&mut sim, at, HEAD2);

    let payload = json!({"outcome": "finish",
        "branch": {"name": "task/T-3", "head_sha": HEAD3},
        "pr": {"title": "t", "body_md": "b"}});
    let attested = Some(attestation("task/T-3", HEAD3));
    sim.input(result(of_another_row, worker_payload(&payload), attested));
    show_green(&mut sim, HEAD2);
    let on_the_verdict = pass(&mut sim, head(7, HEAD2));

    assert_eq!(sim.attempt_state(of_another_row), AttemptState::Ended);
    assert_eq!(arms(&on_the_verdict), [HEAD2]);
}

/// The dead run said nothing of the branch. So the head of T-1 is still the
/// last one that the core has from an attempt of its own.
#[test]
fn a_fix_row_that_dies_leaves_the_attested_head_and_vouches_for_no_other() {
    let (mut sim, at) = being_fixed();
    sim.input(death(at, Cause::Network));
    let TaskState::Queued {
        not_before: Some(waits_until),
    } = sim.task_state(2)
    else {
        panic!("{:?}", sim.task_state(2));
    };

    let on_its_push = show_green(&mut sim, HEAD2);
    let relaunched = sim.wait(Span(waits_until.0 - T0.0));
    let second = sim.current(2);
    sim.input(death(second, Cause::Network));
    let on_the_old_head = show_green(&mut sim, HEAD);

    let fact = format!("the current attempt attested {HEAD}");
    assert_eq!(on_its_push[0], refused(HEAD2, fact));
    assert_eq!(arms(&on_its_push), NONE);
    assert_eq!(second, self::at(at.job_id.0, 2));
    assert_eq!(arms(&relaunched), NONE);
    assert_eq!(arms(&on_the_old_head), [HEAD]);
    assert_eq!(sim.task_state(2), DONE);
}

#[test]
fn only_an_attempt_that_repairs_the_pull_request_vouches_for_its_head() {
    let mut sim = reviewed();
    let mut other = without_area(3);
    other.fix_of = Some(FixOf {
        pr: 8,
        ..fix_row(3).fix_of.unwrap()
    });
    let of_no_fix_row = sim.start_row(without_area(2));
    let job = 5000;
    let of_another_pr = at(job, 1);
    let mut state = sim.state.clone();
    for body in [
        EventBody::TaskCreated(other),
        job_created(job, 3),
        attempt_created(of_another_pr, "h1", AttemptReason::First),
    ] {
        apply(&mut state, sim.clock, body);
    }

    for at in [of_no_fix_row, of_another_pr, at(999, 1)] {
        sim.state = state.clone();
        let decisions = fold_in(&mut sim, vec![head_attested(7, HEAD2, at)]);
        let decisions = [decisions, show_green(&mut sim, HEAD2)].concat();

        let fact = format!("the current attempt attested {HEAD}");
        assert!(decisions.contains(&refused(HEAD2, fact)), "{at:?}");
        assert!(!arms(&decisions).contains(&HEAD2), "{at:?}");
    }
}

#[test]
fn the_second_of_two_fix_rows_ends_the_first_and_speaks_for_the_branch() {
    let (mut sim, first) = being_fixed();
    pushes(&mut sim, first, HEAD2);

    let on_second = show_red(&mut sim, HEAD2);
    let second = sim.current(3);
    sim.start(second);
    let while_it_runs = show_green(&mut sim, HEAD2);
    pushes(&mut sim, second, HEAD3);
    let on_new_head = show_green(&mut sim, HEAD3);
    let on_verdict = pass(&mut sim, head(7, HEAD3));
    let on_old_head = show_green(&mut sim, HEAD2);

    assert!(on_second.contains(&changed(
        2,
        TaskState::Running,
        finished_by(3),
        TransitionCause::FinishedBy
    )));
    assert_eq!(while_it_runs, vec![]);
    assert_eq!(arms(&on_new_head), NONE);
    assert_eq!(arms(&on_verdict), [HEAD3]);
    let fact = format!("the last fix row, T-3, attested {HEAD3}");
    assert!(on_old_head.contains(&refused(HEAD2, fact)));
    assert_eq!(arms(&on_old_head), NONE);
}

/// Two rounds cannot run at once. The one that runs is never stopped for one
/// that waits.
#[test]
fn a_fix_row_that_runs_ends_one_that_was_added_after_it() {
    let (mut sim, at) = being_fixed();

    let decisions = add_fix(&mut sim, 3);

    assert_eq!(sim.task_state(3), finished_by(2));
    assert!(!has_job(&decisions));
    assert_eq!(sim.attempt_state(at), AttemptState::Running);
}

#[test]
fn an_unstick_of_the_owner_ends_a_fix_row_that_waits_and_then_speaks_for_the_branch() {
    let (mut sim, at) = being_fixed();
    pushes(&mut sim, at, HEAD2);
    show_stopped(&mut sim, HEAD2);

    let on_unstick = sim.input(unstick(1));
    let by_hand = sim.current(1);
    sim.start_from(by_hand, HEAD2);
    let while_it_runs = show_green(&mut sim, HEAD2);
    let on_its_end = sim.input(finish_with_branch(by_hand, HEAD3));
    sim.input(pr_opened(7, HEAD3));
    show_green(&mut sim, HEAD3);
    let on_verdict = pass(&mut sim, head(7, HEAD3));

    assert_eq!(
        on_unstick[0],
        changed(
            2,
            TaskState::Running,
            finished_by(1),
            TransitionCause::FinishedBy
        )
    );
    assert_eq!(while_it_runs, vec![]);
    let fact = format!("the current attempt attested {HEAD3}");
    assert!(on_its_end.contains(&refused(HEAD2, fact)), "{on_its_end:?}");
    assert_eq!(arms(&on_verdict), [HEAD3]);
}

/// The number of a job says when it was created, and not who pushed last. No
/// rule lets the two rows take turns like this (F6-J161), so the fold is given
/// the runs.
#[test]
fn the_last_head_counts_and_not_the_youngest_job() {
    let (mut sim, older) = being_fixed();
    let younger = at(5000, 1);
    let of_the_owner = [
        job_created(5000, 1),
        attempt_created(younger, "h1", AttemptReason::Unstick),
    ];
    for body in of_the_owner
        .into_iter()
        .chain(push_of(younger, OF_A_WORKER, HEAD2))
    {
        apply(&mut sim.state, sim.clock, body);
    }

    let on_end = pushes(&mut sim, older, HEAD3);
    show_green(&mut sim, HEAD3);
    let on_verdict = pass(&mut sim, head(7, HEAD3));
    let on_the_owners = show_green(&mut sim, HEAD2);

    assert_eq!(arms(&on_end), NONE);
    assert_eq!(arms(&on_verdict), [HEAD3]);
    let fact = format!("the last fix row, T-2, attested {HEAD3}");
    assert!(on_the_owners.contains(&refused(HEAD2, fact)));
}

/// The same for a run of a younger job that ended before, and attested nothing.
#[test]
fn a_run_that_attested_no_head_holds_no_head_of_a_later_run() {
    let (mut sim, first) = being_fixed();
    sim.input(death(first, Cause::Network));
    let of_a_younger_job = at(5000, 1);
    let relaunch = AttemptReason::Relaunch;
    for body in [
        EventBody::TaskCreated(fix_row(3)),
        job_created(5000, 3),
        attempt_created(of_a_younger_job, "h1", AttemptReason::First),
    ] {
        apply(&mut sim.state, sim.clock, body);
    }
    for body in push_of(of_a_younger_job, OF_A_FIXER, HEAD2) {
        apply(&mut sim.state, sim.clock, body);
    }
    let its_row_ends = changed(3, TaskState::Running, DROPPED, TransitionCause::PrClosed);
    apply(&mut sim.state, sim.clock, its_row_ends);
    sim.clock = sim.clock + Span::mins(1);
    let last = at(first.job_id.0, 2);
    let start = tick(sim.state.tick_no + 1, sim.clock, TickTrigger::Input);
    apply(&mut sim.state, sim.clock, start);
    apply(
        &mut sim.state,
        sim.clock,
        attempt_created(last, "h1", relaunch),
    );

    pushes(&mut sim, last, HEAD3);
    show_green(&mut sim, HEAD3);
    let on_the_verdict = pass(&mut sim, head(7, HEAD3));

    assert_eq!(arms(&on_the_verdict), [HEAD3]);
}

/// No host has a slot, so both rows wait. The word of a person goes first, and
/// the two never run at once.
#[test]
fn a_fix_row_that_waits_for_a_host_ends_when_the_owner_is_to_launch() {
    let mut sim = reviewed();
    take_every_slot(&mut sim);
    show_red(&mut sim, HEAD);
    assert_eq!(sim.task_state(2), queued(None));

    let decisions = sim.input(unstick(1));

    assert_eq!(sim.task_state(2), finished_by(1));
    assert!(!has_job(&decisions));
}

#[test]
fn an_owner_that_waits_for_its_relaunch_ends_a_fix_row() {
    let mut sim = reviewed();
    show_stopped(&mut sim, HEAD);
    sim.input(unstick(1));
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));

    let decisions = add_fix(&mut sim, 2);

    assert_eq!(sim.task_state(2), finished_by(1));
    assert!(!has_job(&decisions));
}

#[test]
fn an_unstick_of_the_owner_is_refused_while_a_fix_row_runs() {
    let (sim, _) = being_fixed();

    assert_eq!(
        refusal(&sim, &unstick(1)),
        "T-2 repairs the pull request of T-1 and has a live attempt"
    );
}

#[test]
fn a_landing_stop_holds_the_fixed_head_until_it_ends() {
    let (mut sim, at) = being_fixed();
    stop_landings(&mut sim);
    pushes(&mut sim, at, HEAD2);
    show_green(&mut sim, HEAD2);

    let on_verdict = pass(&mut sim, head(7, HEAD2));
    let on_end = sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));

    assert_eq!(arms(&on_verdict), NONE);
    assert_eq!(arms(&on_end), [HEAD2]);
}

/// GitHub can lag behind the push. The old head is then no push of somebody
/// else (F6-J101).
#[test]
fn the_core_waits_for_github_to_show_the_head_of_a_fix_row() {
    let (mut sim, at) = being_fixed();
    sim.input(turn(at, 1));
    let is_awaited = |sim: &Sim| {
        let record = sim.state.landing(&pr(7)).unwrap();
        sim.state.awaits_head(record, sim.clock)
    };

    pushes(&mut sim, at, HEAD2);
    let on_the_end = is_awaited(&sim);
    show_green(&mut sim, HEAD2);

    assert!(on_the_end);
    assert!(!is_awaited(&sim));
}

#[test]
fn a_pull_request_being_fixed_is_not_stuck_and_gets_no_review() {
    let mut sim = landing_on(&["ci", "review"]);
    show_stopped(&mut sim, HEAD);
    let before = kinds(&sim);

    show_red(&mut sim, HEAD);
    let at = sim.current(2);
    sim.start(at);
    let while_it_runs = kinds(&sim);
    let on_green = show(&mut sim, HEAD, |shown| {
        shown.checks.truncate(1);
    });
    pushes(&mut sim, at, HEAD2);
    show_stopped(&mut sim, HEAD2);

    assert_eq!(before, [AlertKind::PrRed]);
    assert_eq!(while_it_runs, []);
    assert!(!has_job(&on_green));
    assert_eq!(kinds(&sim), [AlertKind::PrRed]);
}

#[test]
fn a_refused_pull_request_being_fixed_is_not_stuck() {
    let (mut sim, at) = being_fixed();
    sim.input(death(at, Cause::Network));

    // The run pushed before it died, and the next one attests the head.
    show_green(&mut sim, HEAD2);
    let state = sim.state.landing(&pr(7)).unwrap().state;
    let while_it_waits = kinds(&sim);
    sim.wait(Span::mins(6));

    assert_eq!(state, LandingState::Refused);
    assert_eq!(while_it_waits, []);
    assert!(sim.attempt_state(sim.current(2)).is_live());
    assert_eq!(kinds(&sim), []);
}

// ---------- the other ends of a fix row ----------

#[test]
fn a_fix_row_that_never_ran_is_dropped_with_its_pull_request() {
    let mut sim = reviewed();
    take_every_slot(&mut sim);
    show_red(&mut sim, HEAD);

    let decisions = show_closed(&mut sim, HEAD);

    assert_eq!(
        decisions[0],
        changed(2, queued(None), DROPPED, TransitionCause::PrClosed)
    );
    assert_eq!(sim.task_state(1), queued(None));
    sim.assert_replays();
}

/// No host knows the attempt yet, so nothing waits for the end of a run.
#[test]
fn a_fix_row_without_a_token_ends_in_the_pass_of_the_close() {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    let at = sim.current(2);

    let decisions = show_closed(&mut sim, HEAD);

    assert!(!decisions.contains(&kill(at)));
    assert_eq!(sim.task_state(2), DROPPED);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_ne!(sim.current(1).job_id, at.job_id);
    sim.assert_replays();
}

#[test]
fn a_fix_row_that_was_told_to_stop_is_dropped_also_when_the_pull_request_opens_again() {
    let (mut sim, at) = being_fixed();
    show_closed(&mut sim, HEAD);
    show_stopped(&mut sim, HEAD);

    sim.input(death(at, Cause::Cancelled));

    assert_eq!(sim.task_state(2), DROPPED);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
    sim.assert_replays();
}

/// The third counted death would block the row and ask for a person.
#[test]
fn a_fix_row_that_was_told_to_stop_is_dropped_whatever_ends_its_run() {
    let (mut sim, at) = being_fixed();
    sim.input(death(at, Cause::InvalidResult));
    let second = sim.current(2);
    sim.start(second);
    sim.input(death(second, Cause::InvalidResult));
    let third = sim.current(2);
    sim.start(third);
    show_closed(&mut sim, HEAD);

    let decisions = sim.input(death(third, Cause::InvalidResult));

    assert_eq!(sim.task_state(2), DROPPED);
    assert!(
        !names(&decisions).contains(&"alert.raised"),
        "{decisions:?}"
    );
    sim.assert_replays();
}

/// A host that has no room for the run ends it as well.
#[test]
fn a_fix_row_that_was_told_to_stop_is_dropped_when_its_host_rejects_the_run() {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    let at = sim.current(2);
    sim.input(minted(at));
    let on_the_close = show_closed(&mut sim, HEAD);
    show_red(&mut sim, HEAD);

    let decisions = sim.input(EventBody::AttemptRejected(AttemptRejected {
        at,
        host_id: "h1".into(),
        reason: RejectReason::Capacity,
        detail: String::new(),
    }));

    assert_eq!(on_the_close[0], kill(at));
    assert!(decisions.contains(&job_finished(at.job_id.0, JobOutcome::Cancelled)));
    assert_eq!(sim.task_state(2), DROPPED);
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim.assert_replays();
}

/// Its host may still run it. As for the run of any row, the next run of the
/// owner speaks for the branch, whatever a lost one pushes (F5-J56).
#[test]
fn the_owner_goes_on_once_the_kill_of_a_fix_row_got_no_answer_for_its_deadline() {
    let (mut sim, _) = being_fixed();
    show_closed(&mut sim, HEAD);

    let before = sim.wait(Span::mins(4));
    let state_before = sim.task_state(2);
    sim.wait(Span::mins(2));

    assert!(!has_job(&before));
    assert_eq!(state_before, TaskState::Running);
    assert_eq!(sim.task_state(2), DROPPED);
    assert_ne!(sim.current(1).job_id, at(13, 1).job_id);
}

#[test]
fn a_merge_stops_the_fix_row_before_the_owner_is_done() {
    let (mut sim, at) = being_fixed();

    let on_merge = show_merged(&mut sim, HEAD);
    let owner_waits = sim.task_state(1);
    sim.input(death(at, Cause::Cancelled));
    let on_death = (sim.task_state(1), sim.task_state(2));
    sim.input(branch_run("ci", "b1", Conclusion::Success));

    assert_eq!(on_merge[0], kill(at));
    assert_eq!(owner_waits, TaskState::Running);
    assert_eq!(on_death, (DONE, TaskState::Running));
    assert_eq!(sim.task_state(2), DONE);
    sim.assert_replays();
}

/// It would launch for a branch that landed.
#[test]
fn a_merge_ends_a_fix_row_that_waits_for_its_relaunch() {
    let (mut sim, at) = being_fixed();
    sim.input(death(at, Cause::Network));

    let decisions = show_merged(&mut sim, HEAD);

    assert_eq!(sim.task_state(2), DONE);
    assert!(decisions.contains(&job_finished(at.job_id.0, JobOutcome::Cancelled)));
    sim.assert_replays();
}

/// It waits for a person, and its next run would push to a branch that landed.
#[test]
fn a_merge_ends_a_blocked_fix_row() {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    spend_relaunches(&mut sim, 2);

    show_merged(&mut sim, HEAD);

    assert_eq!((sim.task_state(1), sim.task_state(2)), (DONE, DONE));
    sim.assert_replays();
}

#[test]
fn a_fix_row_waits_for_news_of_the_integration_branch() {
    let merge = "4444444444444444444444444444444444444444";
    let (mut sim, at) = being_fixed();
    pushes(&mut sim, at, HEAD2);
    sim.input(branch_run("ci", "b1", Conclusion::Success));
    sim.input(branch_run("docs", "b1", Conclusion::Success));
    let mut delayed = sim.state.clone();
    show_merged(&mut sim, HEAD2);

    sim.input(branch_run("ci", "b1", Conclusion::Success));
    let on_an_old_run = sim.task_state(2);
    sim.input(branch_run("docs", "b2", Conclusion::Failure));
    sim.input(branch_run("ci", "b2", Conclusion::Success));
    let while_docs_is_red = sim.task_state(2);
    sim.input(branch_run("docs", "b3", Conclusion::Success));

    assert_eq!(on_an_old_run, TaskState::Running);
    assert_eq!(while_docs_is_red, TaskState::Running);
    assert_eq!(sim.task_state(2), DONE);

    // The core reads the run of the merge commit before the merge.
    std::mem::swap(&mut sim.state, &mut delayed);
    sim.input(branch_run("ci", merge, Conclusion::Success));
    let before_the_merge = sim.task_state(2);
    show(&mut sim, HEAD2, |shown| {
        shown.state = PrState::Merged;
        shown.merge_commit_sha = Some(merge.into());
    });

    assert_eq!(before_the_merge, TaskState::Running);
    assert_eq!(sim.task_state(2), DONE);
}

/// `core status` shows these words. Nothing else says why such a row is still
/// there.
#[test]
fn a_fix_row_at_rest_says_what_it_waits_for() {
    let (mut sim, at) = being_fixed();
    let waits = |sim: &Sim, n| {
        let row = &sim.state.tasks[&TaskId(n)];
        sim.state.fix_waits_for(row).map(|wait| wait.to_string())
    };
    let mut said = vec![waits(&sim, 2)];
    pushes(&mut sim, at, HEAD2);
    said.push(waits(&sim, 2));
    let of_the_owner = waits(&sim, 1);
    sim.input(branch_run("ci", "b1", Conclusion::Success));
    show_merged(&mut sim, HEAD2);
    said.push(waits(&sim, 2));
    sim.input(branch_run("ci", "b2", Conclusion::Success));
    let of_a_done_row = waits(&sim, 2);

    let (mut red, at) = being_fixed();
    pushes(&mut red, at, HEAD2);
    show_merged(&mut red, HEAD2);
    red.input(branch_run("docs", "b2", Conclusion::Failure));
    red.input(branch_run("ci", "b2", Conclusion::Success));
    said.push(waits(&red, 2));

    let words = [
        "waits for the merge of acme/widgets#7",
        "waits for the first new run on main",
        "waits for docs to pass on main, where its run 5 failed",
    ];
    assert_eq!(said[0], None);
    assert_eq!(said[1..], words.map(|wait| Some(wait.to_owned())));
    assert_eq!((of_the_owner, of_a_done_row), (None, None));
}

/// A workflow that runs at night. It may be red for weeks.
#[test]
fn a_workflow_without_a_run_since_the_merge_says_nothing_of_the_fix() {
    let (mut sim, at) = being_fixed();
    pushes(&mut sim, at, HEAD2);
    sim.input(branch_run("nightly", "b0", Conclusion::Failure));
    sim.input(branch_run("ci", "b1", Conclusion::Success));
    show_merged(&mut sim, HEAD2);
    let at_the_merge = sim.task_state(2);

    sim.input(branch_run("ci", "b2", Conclusion::Success));

    assert_eq!(at_the_merge, TaskState::Running);
    assert_eq!(sim.task_state(2), DONE);
}

/// The owner is blocked, with its red pull request open.
fn owner_is_blocked() -> Sim {
    let mut sim = reviewed();
    show_stopped(&mut sim, HEAD);
    sim.input(unstick(1));
    spend_relaunches(&mut sim, 1);
    sim
}

#[test]
fn the_drop_of_the_owner_drops_a_fix_row_that_waits_and_closes_the_pull_request_once() {
    let mut sim = owner_is_blocked();
    take_every_slot(&mut sim);
    add_fix(&mut sim, 2);
    admitted(&sim.state, &drop_task(1)).unwrap();

    let decisions = sim.input(drop_task(1));

    let closes = names(&decisions);
    let closes = closes.iter().filter(|name| **name == "pr.close_requested");
    assert_eq!(closes.count(), 1);
    assert_eq!(sim.task_state(2), DROPPED);
    assert!(!has_job(&decisions));
    sim.assert_replays();
}

/// The pull request belongs to the owner, so the end of a fix row closes
/// nothing (F6-J140).
#[test]
fn a_fix_row_that_waits_can_be_dropped_and_its_pull_request_stays_open() {
    let (mut sim, at) = being_fixed();
    let while_it_runs = refusal(&sim, &drop_task(2));
    pushes(&mut sim, at, HEAD2);
    show_green(&mut sim, HEAD2);
    admitted(&sim.state, &drop_task(2)).unwrap();

    let on_drop = sim.input(drop_task(2));
    let on_verdict = pass(&mut sim, head(7, HEAD2));

    assert_eq!(
        while_it_runs,
        "T-2 has a live attempt: wait for the end of its run"
    );
    let by_the_user = TaskState::Dropped {
        reason: DropReason::User,
    };
    assert_eq!(sim.task_state(2), by_the_user);
    assert!(!names(&on_drop).contains(&"pr.close_requested"));
    assert_eq!(arms(&on_verdict), [HEAD2]);
}

#[test]
fn a_blocked_fix_row_holds_nothing_and_an_unstick_makes_it_the_writer_again() {
    let mut sim = reviewed();
    show_red(&mut sim, HEAD);
    spend_relaunches(&mut sim, 2);
    let armed_while_blocked = arms(&show_green(&mut sim, HEAD)).len();

    let on_unstick = sim.input(unstick(2));
    let at = sim.current(2);
    sim.start(at);
    pushes(&mut sim, at, HEAD2);
    show_green(&mut sim, HEAD2);
    let on_verdict = pass(&mut sim, head(7, HEAD2));

    assert_eq!(armed_while_blocked, 1);
    assert!(has_job(&on_unstick));
    assert_eq!(arms(&on_verdict), [HEAD2]);
}

#[test]
fn a_fix_row_of_no_known_pull_request_is_dropped_before_it_launches() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));

    let decisions = add_fix(&mut sim, 2);

    assert_eq!(
        decisions,
        vec![changed(2, queued(None), DROPPED, TransitionCause::PrClosed)]
    );
}

// ---------- the board ----------

/// The owner of the pull request holds its files. A fix row rests for as long
/// as its pull request does, and after the merge as well.
#[test]
fn a_fix_row_holds_no_file_and_no_place_in_its_area() {
    let mut sim = reviewed();
    show_stopped(&mut sim, HEAD);
    let footprint = |file: &str| Footprint {
        files: vec![file.into()],
        area: "ui".into(),
    };
    let mut row = fix_row(2);
    row.footprint = footprint("src/a.rs");
    let at = start_repair(&mut sim, row);
    pushes(&mut sim, at, HEAD2);
    show(&mut sim, HEAD2, |shown| shown.changed_files = Some(vec![]));

    for (n, file) in [(3, "src/a.rs"), (4, "src/b.rs")] {
        let mut row = without_area(n);
        row.footprint = footprint(file);
        sim.input(EventBody::TaskCreated(row));
    }

    let states = [2, 3, 4].map(|n| sim.task_state(n));
    assert_eq!(states, [const { TaskState::Running }; 3]);
    assert!(
        sim.state
            .current_attempt(&sim.state.tasks[&TaskId(4)])
            .is_some()
    );
}

#[test]
fn a_fix_row_goes_on_by_itself_while_its_owner_does_and_the_other_way_round() {
    let idles = |sim: &mut Sim| {
        sim.wait(Span::hours(3));
        kinds(sim).contains(&AlertKind::Idle)
    };
    // The green head waits for the end of the STOP, and T-2 waits for it.
    let (mut sim, at) = being_fixed();
    pushes(&mut sim, at, HEAD2);
    show_green(&mut sim, HEAD2);
    pass(&mut sim, head(7, HEAD2));
    let mut held = sim.state.clone();
    show(&mut sim, HEAD2, |shown| {
        shown.checks[0].conclusion = None;
    });
    let waits_for_somebody = idles(&mut sim);
    std::mem::swap(&mut sim.state, &mut held);
    stop_landings(&mut sim);
    let waits_for_the_stop = idles(&mut sim);

    // The red head waits for T-2, which waits for a row that a STOP holds.
    let mut sim = reviewed();
    show_stopped(&mut sim, HEAD);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Area("ui".into()),
        until: T0 + Span::hours(9),
        reason: "a release".into(),
    }));
    let mut stopped = without_area(3);
    stopped.footprint.area = "ui".into();
    sim.input(EventBody::TaskCreated(stopped));
    let mut row = fix_row(2);
    row.deps = vec![Edge::done(TaskId(3))];
    sim.input(EventBody::TaskCreated(row));
    assert_eq!(sim.task_state(2), queued(None));
    let waits_for_the_fix_row = idles(&mut sim);

    assert!(waits_for_somebody);
    assert!(!waits_for_the_stop);
    assert!(!waits_for_the_fix_row);
}

#[test]
fn the_end_of_the_pull_request_clears_the_wait_of_a_fix_row_for_room() {
    let mut sim = reviewed();
    sim.input(register("h1", 2, &[]));
    show_red(&mut sim, HEAD);
    sim.wait(Span::hours(5));
    let while_open = kinds(&sim).contains(&AlertKind::ReservationWait);

    show_closed(&mut sim, HEAD);

    assert!(while_open);
    assert_eq!(sim.task_state(2), DROPPED);
    let of_the_fix_row = Subject::Task { task_id: TaskId(2) };
    assert!(!sim.state.alerts.iter().any(|a| a.subject == of_the_fix_row));
}

// ---------- random runs ----------

/// The last pull request of T-1 as GitHub has it.
struct Hub {
    number: u64,
    head: String,
    /// Somebody can merge the pull request into another branch than `main`.
    base: &'static str,
    state: PrState,
    auto_merge: bool,
    ci: Option<Conclusion>,
    conflicts: bool,
    is_queued: bool,
    last_removal: LastRemoval,
    /// When the entry came, by GitHub's clock.
    enqueued_at: String,
    /// GitHub's clock. It goes on with each entry and each removal.
    clock: usize,
    /// The merges of the pull requests before it that no poll has shown.
    unseen: Vec<PrObserved>,
    /// The last head that a run of T-1 named.
    named: String,
    /// What `named` was at the last merge into `main`.
    on_main: Option<String>,
}

impl Hub {
    fn ticks(&mut self) -> String {
        self.clock += 1;
        format!("{:06}", self.clock)
    }

    fn enters_the_queue(&mut self) {
        self.auto_merge = false;
        self.is_queued = true;
        self.enqueued_at = self.ticks();
    }

    fn leaves_the_queue(&mut self, reason: &str) {
        self.is_queued = false;
        self.last_removal = LastRemoval::Removed {
            at: self.ticks(),
            reason: reason.into(),
            failed: vec![],
        };
    }

    /// Somebody merges it into `base`. The branch can move on after that.
    fn merges(&mut self, base: &'static str) {
        self.state = PrState::Merged;
        self.base = base;
        if base == "main" {
            self.on_main = Some(self.named.clone());
        }
        let mut merged = seen(self.number, &self.head);
        merged.state = PrState::Merged;
        merged.base = base.into();
        self.unseen.push(merged);
    }

    /// What the core opens at the end of a run. GitHub never opens a merged one again.
    fn opens(&mut self) {
        if self.state == PrState::Merged {
            self.number += 1;
            self.auto_merge = false;
            self.is_queued = false;
            self.last_removal = LastRemoval::Never;
        }
        self.state = PrState::Open;
        self.base = "main";
    }

    /// The branch of T-1 is at `head` now. GitHub merges no other one.
    fn moves_to(&mut self, head: String) {
        self.head = head;
        if self.is_queued {
            self.leaves_the_queue("manual");
        }
    }
}

/// The core starts the fix rows here, for a block, a red check or a conflict.
struct Walk {
    sim: Sim,
    dice: Dice,
    /// Says which pull requests GitHub refuses to open.
    refusals: Dice,
    hub: Hub,
    /// Whether the repo requires `review`.
    is_reviewed: bool,
    /// Every run on the branch of T-1 that a host was asked to start.
    runs: Vec<AttemptRef>,
    /// The runs whose host said that they are over.
    over: BTreeSet<AttemptRef>,
    /// The last head that a run of the core vouched for at its end, whether one ended
    /// after it on a head of somebody else, and how many runs there were by then.
    attested: String,
    is_unsure: bool,
    runs_then: usize,
    heads: Vec<String>,
    /// The heads that a review of the core passed.
    passed: BTreeSet<String>,
    main_commit: u64,
    /// How many rounds there were when a person dropped one.
    rounds_at_the_drop: Option<usize>,
    /// The head that a person took out of the merge queue, once the core has read
    /// it, and until somebody puts it back.
    taken_out: Option<String>,
    pushed: u64,
    /// Nearly each head fails its check, whatever is pushed.
    is_stubborn: bool,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64, is_stubborn: bool) -> Self {
        let is_reviewed = seed.is_multiple_of(2);
        let checks: &[&str] = if is_reviewed {
            &["ci", "review"]
        } else {
            &["ci"]
        };
        let mut sim = landing_on(checks);
        // Up to two rows have a place on `h1`, and a review as well.
        sim.input(register("h1", 64, &[]));
        Self {
            sim,
            dice: Dice(seed),
            refusals: Dice(seed + 3),
            hub: Hub {
                number: 7,
                head: HEAD.into(),
                base: "main",
                state: PrState::Open,
                auto_merge: false,
                ci: None,
                conflicts: false,
                is_queued: false,
                last_removal: LastRemoval::Never,
                enqueued_at: String::new(),
                clock: 0,
                unseen: vec![],
                named: HEAD.into(),
                on_main: None,
            },
            is_reviewed,
            runs: Vec::new(),
            over: [].into(),
            attested: HEAD.into(),
            is_unsure: false,
            runs_then: 0,
            heads: vec![HEAD.into()],
            passed: [].into(),
            main_commit: 0,
            rounds_at_the_drop: None,
            taken_out: None,
            pushed: 0,
            is_stubborn,
            reached: [].into(),
        }
    }

    /// The live attempts of rows that push to the branch of T-1.
    fn writers(&self) -> Vec<(u64, AttemptRef)> {
        let writes = |row: &&state::Task| row.branch() == "task/T-1";
        let rows = self.sim.state.tasks.values().filter(writes);
        rows.filter_map(|row| {
            let (job, attempt) = self.sim.state.current_attempt(row)?;
            let at = at(job.job_id.0, attempt.no);
            attempt.state.is_live().then_some((row.task_id.0, at))
        })
        .collect()
    }

    fn pr(&self) -> PrRef {
        pr(self.hub.number)
    }

    fn input(&mut self, body: EventBody) {
        let decisions = self.sim.input(body);
        self.check(&decisions);
    }

    /// The runs that the core gave up, and that no host said the end of.
    fn lost(&self) -> Vec<AttemptRef> {
        let is_lost = |at: &&AttemptRef| {
            let is_live = self.sim.attempt_state(**at).is_live();
            !is_live && !self.over.contains(at)
        };
        self.runs.iter().filter(is_lost).copied().collect()
    }

    fn check(&mut self, decisions: &[EventBody]) {
        self.check_rounds(decisions);
        self.check_silence();
        let writers = self.writers();
        assert!(writers.len() <= 1, "two runs on one branch: {writers:?}");
        let Some(record) = self.sim.state.landing(&self.pr()) else {
            return;
        };
        let later = self.runs.iter().skip(self.runs_then);
        let can_push: Vec<_> = later.filter(|at| !self.over.contains(at)).collect();
        let rearmed = &record.removals.rearmed;
        let words: BTreeSet<&String> = rearmed.iter().collect();
        assert!(rearmed.len() <= 2 && words.len() == rearmed.len());
        for sha in arms(decisions) {
            assert_eq!(sha, self.attested, "an arm of a head that is not the last");
            assert!(!self.is_unsure, "an arm of a head that nobody vouched for");
            assert_ne!(Some(sha), self.taken_out.as_deref(), "a person took it out");
            if !rearmed.is_empty() {
                self.reached.insert("an arm after a removal");
            }
            let is_judged = !self.is_reviewed || self.passed.contains(sha);
            assert!(is_judged, "an arm of an unjudged head");
            assert!(can_push.is_empty(), "an arm while {can_push:?} can push");
            self.reached.insert("an arm");
        }
        if !can_push.is_empty() {
            assert!(!record.arm_requested, "an arm while {can_push:?} can push");
        }
        let refusal = record.refusal.as_ref();
        if refusal.is_some_and(|refusal| refusal.binding_fact.ends_with(", attested no head")) {
            self.reached.insert("a lost run that holds a green head");
        }
        if let [(row, _)] = writers[..] {
            assert!(!record.arm_requested, "an arm while T-{row} can push");
            let is_on = record.is_armed() || record.was_armed;
            let is_off = record.disarm_requested.is_some() || !record.is_open();
            assert!(!is_on || is_off, "{record:?} while T-{row} can push");
            if is_on && row > 1 {
                self.reached.insert("a fix row of an armed head");
            } else if is_on {
                self.reached.insert("a run of the owner of an armed head");
            }
        }
        for row in self.sim.state.tasks.values().filter(|t| t.fix_of.is_some()) {
            let is_live = writers.iter().any(|(n, _)| *n == row.task_id.0);
            let end = match &row.state {
                TaskState::Dropped {
                    reason: DropReason::PrClosed,
                } => "a fix row of a closed pull request",
                TaskState::Done {
                    finished_by: Some(TaskId(1)),
                } => "a fix row that the owner overtook",
                TaskState::Done {
                    finished_by: Some(_),
                } => "a fix row that the next one ended",
                TaskState::Done { finished_by: None } if record.is_open() => {
                    "a fix row that nobody needs any more"
                }
                TaskState::Done { finished_by: None } => "a fix row that landed",
                TaskState::Dropped { .. } => "a fix row that a person dropped",
                TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. } => {
                    assert!(record.state != LandingState::Closed || is_live, "{row:?}");
                    "a fix row that goes on"
                }
            };
            self.reached.insert(end);
        }
        self.check_merged_elsewhere();
        let record = self.sim.state.landing(&self.pr()).unwrap();
        let pr_is_closed = record.state == LandingState::Closed;
        let owner = &self.sim.state.tasks[&TaskId(1)];
        if pr_is_closed && owner.prs.contains(&self.pr()) && !owner.state.is_terminal() {
            assert!(!writers.is_empty(), "nobody requeues T-1");
            self.reached
                .insert("a close that waits for the end of a fix row");
        }
    }

    /// The work is not on `main`. So the task is not done by that merge, and it
    /// keeps the pull request only until it runs again or has a later one.
    fn check_merged_elsewhere(&mut self) {
        let state = &self.sim.state;
        let owner = &state.tasks[&TaskId(1)];
        let landings = || state.landings.iter().filter(|l| l.task_id == TaskId(1));
        let last = landings().max_by_key(|record| record.pr.number).unwrap();
        let mut merged = landings().filter(|l| l.state == LandingState::MergedElsewhere);
        if last.state == LandingState::MergedElsewhere {
            assert_ne!(owner.state, DONE, "the work is not on main");
        }
        if owner.state == DONE {
            let on_main = self.hub.on_main.as_ref();
            assert_eq!(on_main, Some(&self.hub.named), "not on main: {owner:?}");
        }
        let is_kept = merged.any(|record| owner.prs.contains(&record.pr));
        let kind = AlertKind::PrMergedElsewhere;
        let is_told = state.alerts.iter().any(|told| told.kind == kind);
        if is_kept {
            assert!(owner.prs.ends_with(std::slice::from_ref(&last.pr)));
            let writers = self.writers();
            let runs = writers.iter().any(|(row, _)| *row == 1);
            let intent = owner.pr_intent.as_ref();
            let is_to_open = intent.is_some_and(|open| Some(open.at.job_id) == owner.current_job);
            // The run of a fix row ends first (F6-J162), and the pull request leaves then.
            let is_later = is_to_open && !writers.is_empty();
            assert!(!runs && (!is_to_open || is_later), "{owner:?}");
            assert_eq!(is_told, state.can_unstick(TaskId(1)).is_ok(), "{owner:?}");
        } else {
            assert!(!is_told, "{owner:?}");
        }
        if is_told {
            self.reached
                .insert("a merge elsewhere that waits for a person");
        }
        if last.state == LandingState::Merged && owner.state == DONE {
            let mut earlier = landings().filter(|l| l.state == LandingState::MergedElsewhere);
            if earlier.next().is_some() {
                self.reached
                    .insert("a task that lands after a merge elsewhere");
            }
        }
    }

    /// Three rounds at most before each of two investigators, one round after the
    /// last of them, and none once the work needs a redesign. A head gets one round,
    /// and another one only with a plan. A row that ended before any run started does
    /// not count. Returns the rounds since the last investigator.
    fn check_ladder(&mut self) -> usize {
        let last = self.pr();
        let jobs = &self.sim.state.jobs;
        let rows = self.sim.state.tasks.values();
        let rows: Vec<(&state::Task, &FixOf)> = rows
            .filter_map(|row| Some((row, row.fix_of.as_ref()?)))
            .filter(|(_, fix)| fix.pr == last.number)
            .collect();
        let has_run = |row: &state::Task| {
            let mut attempts = row.jobs.iter().flat_map(|id| &jobs[id].attempts);
            attempts.any(|attempt| attempt.run.is_some())
        };
        let looks = |row: &state::Task| row.kind == TaskKind::Investigator;
        let counted = rows
            .iter()
            .filter(|(row, _)| !row.state.is_terminal() || has_run(row));
        let mut cycles = vec![0];
        let mut heads = BTreeSet::new();
        for (row, fix) in counted {
            if looks(row) {
                cycles.push(0);
                continue;
            }
            *cycles.last_mut().unwrap() += 1;
            let is_new = heads.insert(fix.head_sha.as_str());
            assert!(is_new || fix.plan.is_some(), "two rounds for one head");
        }
        assert!(cycles.iter().all(|rounds| *rounds <= 3), "{cycles:?}");
        assert!(cycles.len() <= 3, "{cycles:?}");
        if let [_, _, after_the_last] = cycles[..] {
            assert!(after_the_last <= 1, "{cycles:?}");
            self.reached.insert("a second investigator");
        }
        let needs_redesign = |row: &state::Task| {
            let found = self.sim.state.found_of_red(row).map(|found| &found.judged);
            let verdict = InvestigationVerdict::NeedsRedesign;
            matches!(found, Some(Judged::Investigation { verdict: of, .. }) if *of == verdict)
        };
        if let Some(at) = rows.iter().position(|(row, _)| needs_redesign(row)) {
            assert_eq!(rows.len(), at + 1, "a repair of what needs a redesign");
            self.reached.insert("a redesign");
        }
        cycles.last().copied().unwrap()
    }

    /// One row at a time, and none after a person dropped one. No run starts on a
    /// head that is not red any more.
    fn check_rounds(&mut self, decisions: &[EventBody]) {
        let count = self.check_ladder();
        let tasks = &self.sim.state.tasks;
        let last = self.pr();
        let rounds = || {
            let all = tasks
                .values()
                .filter_map(|row| Some((row, row.fix_of.as_ref()?)));
            all.filter(|(_, fix)| fix.pr == last.number)
        };
        let unfinished = rounds().filter(|(row, _)| !row.state.is_terminal());
        assert!(unfinished.count() <= 1, "two rounds at once");
        let by_a_person = TaskState::Dropped {
            reason: DropReason::User,
        };
        if rounds().any(|(row, _)| row.state == by_a_person) {
            let rows = rounds().count();
            let at_the_drop = *self.rounds_at_the_drop.get_or_insert(rows);
            assert_eq!(rows, at_the_drop, "a round after the drop of one");
        }
        let is_stopped = self.sim.state.stop_is_on(&StopScope::Repairs);
        let by_a_hard_stop = |held: Option<&state::Hold>| {
            let binding = held.map(|held| &held.binding);
            matches!(binding, Some(Binding::Stop { scope, .. }) if *scope == StopScope::Hard)
        };
        if rounds().any(|(row, _)| by_a_hard_stop(row.held.as_ref())) {
            self.reached.insert("a repair that waits for a hard STOP");
        }
        for body in decisions {
            if let EventBody::AttemptCreated(run) = body
                && let Some(row) = self.sim.state.task_of(&self.sim.state.jobs[&run.at.job_id])
                && let Some(fix) = &row.fix_of
            {
                assert!(!is_stopped, "{run:?} under a STOP on the repairs");
                if run.reason == AttemptReason::Unstick {
                    continue;
                }
                let record = self.sim.state.landing(&self.pr()).unwrap();
                let head = Some(&fix.head_sha);
                assert_ne!(head, self.taken_out.as_ref(), "a person took it out");
                let is_red = matches!(
                    record.state,
                    LandingState::Red | LandingState::Conflict | LandingState::QueueFailed
                );
                assert!(
                    is_red || record.head_sha != fix.head_sha,
                    "{run:?} for {record:?}"
                );
            }
            let EventBody::TaskCreated(made) = body else {
                continue;
            };
            assert!(!is_stopped, "{made:?} under a STOP on the repairs");
            let owner = &tasks[&TaskId(1)];
            let is_free = owner.state == TaskState::Running
                && owner.unstick.is_none()
                && !self.writers().iter().any(|(row, _)| *row == 1);
            assert!(is_free, "a round beside a run of T-1: {owner:?}");
            let fix = made.fix_of.as_ref().unwrap();
            if made.kind == TaskKind::Investigator {
                self.reached.insert("an investigator");
                continue;
            }
            if fix.plan.is_some() {
                self.reached.insert("a round with a plan");
            }
            self.reached.insert(match fix.reason {
                FixReason::Block { .. } => "a round for a block",
                FixReason::Checks => "a round for a check",
                FixReason::Conflict => "a round for a conflict",
                FixReason::QueueRemoval { .. } => "a round for a queue removal",
            });
            if count == 3 {
                self.reached.insert("a third round");
            }
        }
    }

    /// A pull request that cannot land as it is has a run or a row that is to
    /// launch for it, or a person was told. In between GitHub may have to show
    /// a push.
    fn check_silence(&mut self) {
        let state = &self.sim.state;
        let Some(record) = state.landing(&self.pr()) else {
            return;
        };
        let is_stuck = matches!(
            record.state,
            LandingState::Red
                | LandingState::Conflict
                | LandingState::QueueFailed
                | LandingState::Refused
        );
        let owner = &state.tasks[&TaskId(1)];
        if !is_stuck || !owner.prs.contains(&self.pr()) || owner.state.is_terminal() {
            return;
        }
        // The red integration branch holds the repair, and a person ends that.
        let is_held = |row: &state::Task| {
            let held = row.held.as_ref().map(|held| &held.binding);
            let red = |hold: &RepairHold| matches!(hold, RepairHold::RedBranch { .. });
            matches!(held, Some(Binding::Repair { hold, .. }) if red(hold))
        };
        let launches = |row: &state::Task| {
            matches!(row.state, TaskState::Queued { .. }) && !is_held(row) || row.unstick.is_some()
        };
        let at_work = JobState::Active;
        let mut looked_into = deaths::investigators(&self.sim).into_iter();
        let is_moving = !self.writers().is_empty()
            || state.tasks.values().any(launches)
            || looked_into.any(|(_, _, state)| state == at_work);
        let subject = Subject::Pr { pr: self.pr() };
        let is_told = state.alerts.iter().any(|alert| alert.subject == subject);
        // No round starts on what the core knows from before its start.
        let seen = record.observation.as_ref().map(|seen| seen.observed_at);
        let is_unread = seen < state.boot.as_ref().map(|boot| boot.at);
        // `core status` says it of a head that a landing STOP keeps from its arm.
        let is_held = state.landing_stop_of(record).is_some();
        // The next answer can show that the queue merged the head (F6-J193).
        let is_merging = seen.is_some() && record.removals.gone_at == seen;
        // The read-back of the disarm says whose the removal was.
        let is_to_say = record.disarm_requested.is_some()
            && matches!(record.removals.next, NextRemoval::Asked { came: true, .. });
        let is_awaited = state.awaits_head(record, self.sim.clock)
            || is_unread
            || is_held
            || is_merging
            || is_to_say;
        let reason = BlockedReason::Redesign;
        let is_asked = owner.state == TaskState::Blocked { reason } && {
            let open = |id| !state.decisions[id].is_closed();
            owner.needs.iter().any(open)
        };
        if is_asked {
            assert!(!is_told, "{:?}", state.alerts);
            self.reached.insert("a decision on how the work goes on");
        }
        assert!(
            is_moving || is_told || is_awaited || is_asked,
            "silence: {record:?}"
        );
        let alerts = &state.alerts;
        if alerts
            .iter()
            .any(|told| told.detail.contains("`repairs` STOP"))
        {
            self.reached
                .insert("a round that waits for the end of a STOP");
        }
        if is_told && self.rounds_at_the_drop.is_some() {
            self.reached.insert("a drop that left the rest to a person");
        }
    }

    /// The rows that wait with nobody at work and nobody told. A row that waits
    /// for the integration branch after the merge says so in `core status`.
    fn silent(&self) -> Vec<&state::Task> {
        let state = &self.sim.state;
        let is_held = [StopScope::Hard, StopScope::Landing, StopScope::Repairs]
            .iter()
            .any(|scope| state.stop_is_on(scope));
        let is_moving = state.live_attempts().next().is_some();
        // The alert on a row tells of the moment when it was blocked, and stays.
        let is_told = state.alerts.iter().any(|alert| {
            let Subject::Task { task_id } = alert.subject else {
                return true;
            };
            if alert.kind == AlertKind::EffectFailing {
                return true;
            }
            matches!(state.tasks[&task_id].state, TaskState::Blocked { .. })
        });
        if is_held || is_moving || is_told {
            return vec![];
        }
        let rows = state.tasks.values();
        rows.filter(|row| !row.state.is_terminal() && state.fix_waits_for(row).is_none())
            .collect()
    }

    /// Nobody acts any more, GitHub merges what is armed, and the integration
    /// branch is green. After the time that `idle` takes, whatever waits has
    /// told a person.
    fn ends_with_a_word(&mut self) {
        self.sim.assert_replays();
        self.effects();
        let merges = self.hub.auto_merge || self.hub.is_queued;
        if merges && self.hub.state == PrState::Open {
            self.hub.merges("main");
        }
        self.poll();
        // The poll goes on, and each answer after the first one says as much.
        let decisions = self.sim.wait(Span::mins(1));
        self.check(&decisions);
        self.poll();
        self.main_runs(Conclusion::Success);
        if !self.silent().is_empty() {
            let decisions = self.sim.wait(Span::hours(4));
            self.check(&decisions);
        }
        let landing = self.sim.state.landing(&self.pr());
        assert_eq!(self.silent(), Vec::<&state::Task>::new(), "{landing:?}");
    }

    /// The next core has the log and nothing else.
    fn a_restart(&mut self) {
        let state = replay::fold(&self.sim.log);
        assert_eq!(state, self.sim.state);
        self.sim.state = state;
        let decisions = self.sim.boot(config_with_complex(None));
        self.check(&decisions);
    }

    fn one_of<T: Clone>(&mut self, of: &[T]) -> T {
        let n = self.dice.below(of.len() as u64);
        of[usize::try_from(n).unwrap()].clone()
    }

    fn new_head(&mut self) -> String {
        self.pushed += 1;
        let head = format!("{:040}", self.pushed);
        self.heads.push(head.clone());
        head
    }

    fn moves_to(&mut self, head: String) {
        self.hub.moves_to(head);
        self.taken_out = None;
    }

    fn poll(&mut self) {
        for mut merged in std::mem::take(&mut self.hub.unseen) {
            merged.observed_at = self.sim.clock;
            self.input(observed(merged));
        }
        if self.hub.state == PrState::Merged {
            return;
        }
        let mut shown = seen(self.hub.number, &self.hub.head);
        shown.observed_at = self.sim.clock;
        shown.state = self.hub.state;
        shown.auto_merge = self.hub.auto_merge;
        shown.checks[0].conclusion = self.hub.ci;
        if self.hub.conflicts {
            shown.mergeable = Mergeable::Conflicting;
        }
        shown.queue_entry = self.hub.is_queued.then(|| QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some(self.hub.enqueued_at.clone()),
            commit_sha: None,
        });
        // GitHub leaves it out of some answers.
        shown.last_removal = match self.dice.below(8) {
            0 => LastRemoval::Unknown,
            _ => self.hub.last_removal.clone(),
        };
        self.input(observed(shown));
    }

    /// The merge queue goes on. Now and then it fails whatever the core arms.
    fn the_queue(&mut self) {
        if self.dice.below(4) > 0 {
            let words = [
                "failed_checks",
                "checks_timed_out",
                "merge_conflict",
                "manual",
            ];
            let word = self.one_of(&words);
            return self.the_queue_acts(word);
        }
        for _ in 0..6 {
            self.effects();
            self.the_queue_acts("failed_checks");
        }
    }

    /// The merge queue takes the pull request, or lets go of it. Now and then a
    /// person does.
    fn the_queue_acts(&mut self, word: &str) {
        let is_green = self.hub.ci == Some(Conclusion::Success) && !self.hub.conflicts;
        if self.hub.state != PrState::Open {
            return;
        }
        if !self.hub.is_queued {
            let by_a_person = self.dice.below(6) == 0;
            if is_green && (self.hub.auto_merge || by_a_person) {
                self.hub.enters_the_queue();
                self.taken_out = None;
                self.poll();
            }
            return;
        }
        self.hub.leaves_the_queue(word);
        if word == "manual" {
            // Of a head that the core never saw, GitHub does not say which head the
            // removal was of.
            let record = self.sim.state.landing(&self.pr()).unwrap();
            let is_known = record.head_sha == self.hub.head;
            let mut shown = record.observation.clone().unwrap();
            shown.observed_at = self.sim.clock;
            shown.queue_entry = None;
            // GitHub can name the removal some answers after the entry is gone. The
            // core waits for that only if it saw the entry.
            let is_late = record.was_queued && self.dice.below(3) == 0;
            if is_late {
                self.reached.insert("a removal that GitHub names late");
            } else {
                shown.last_removal = self.hub.last_removal.clone();
            }
            if is_known {
                self.taken_out = Some(self.hub.head.clone());
                self.reached.insert("a head that a person took out");
                self.input(observed(shown));
            }
        } else if self.dice.below(2) == 0 {
            self.poll();
        }
    }

    /// The run of a row goes on, or ends in one of its ways.
    fn a_run(&mut self) {
        let Some(&(row, at)) = self.writers().first() else {
            return;
        };
        if self.sim.attempt_state(at) != AttemptState::Running {
            if !self.runs.contains(&at) {
                self.runs.push(at);
            }
            // A message of the host can be late, or never come.
            let come = self.one_of(&[1, 2, 3, 3, 3, 3]);
            for body in [minted(at), accept("h1", at), started("h1", at)]
                .into_iter()
                .take(come)
            {
                if self.writers().contains(&(row, at)) {
                    self.input(body);
                }
            }
            return;
        }
        let how = self.dice.below(6);
        if how == 0 {
            // It pushed, and says nothing of it.
            let head = self.new_head();
            self.moves_to(head);
        }
        if how < 3 {
            let causes = [Cause::Network, Cause::InvalidResult, Cause::BudgetExceeded];
            let cause = self.one_of(&causes);
            self.over.insert(at);
            self.input(death(at, cause));
            return;
        }
        // Somebody merges what is there while the run of T-1 works on the next head.
        if row == 1 && self.hub.state == PrState::Open && self.dice.below(2) == 0 {
            let base = self.one_of(&["main", "release", "release"]);
            self.hub.merges(base);
        }
        let looks = self.sim.state.tasks[&TaskId(row)].kind == TaskKind::Investigator;
        let found = looks.then(|| self.dice.below(6));
        if let Some(found) = found.filter(|found| *found > 1) {
            // It pushes nothing, and leaves the branch where the remote has it.
            let sha = self.hub.head.clone();
            let fix = self.sim.state.tasks[&TaskId(row)].fix_of.as_ref();
            self.is_unsure = fix.unwrap().head_sha != sha;
            if self.is_unsure {
                self.reached
                    .insert("an investigator on a head of somebody else");
            } else {
                self.attested.clone_from(&sha);
            }
            self.over.insert(at);
            self.runs_then = self.runs.len();
            let payload = if found == 2 {
                red::redesign()
            } else {
                red::plan("fixer")
            };
            let read = Some(attestation("task/T-1", &sha));
            self.input(result(at, red::red_finding(&payload, &sha), read));
            return;
        }
        let sha = self.new_head();
        self.moves_to(sha.clone());
        self.attested.clone_from(&sha);
        self.is_unsure = false;
        self.over.insert(at);
        self.runs_then = self.runs.len();
        self.hub.ci = None;
        self.hub.conflicts = false;
        if row == 1 {
            self.input(finish_with_branch(at, &sha));
            let intent = self.sim.state.tasks[&TaskId(1)].pr_intent.as_ref();
            if intent.is_some_and(|open| open.head_sha == sha) {
                self.hub.named.clone_from(&sha);
                // The merge can show while the core opens the next one.
                if self.dice.below(3) == 0 {
                    self.poll();
                }
                self.an_open(at);
            }
        } else {
            let read = Some(attestation("task/T-1", &sha));
            let decisions = self.sim.input(if looks {
                result(at, red::red_finding(&red::plan("self"), &sha), read)
            } else {
                fixer_pushed(at, "task/T-1", &sha)
            });
            assert!(decisions.contains(&head_attested(self.hub.number, &sha, at)));
            self.check(&decisions);
        }
    }

    /// The core opens a pull request for the result of `at`. GitHub refuses one of
    /// three until the core gives it up.
    fn an_open(&mut self, at: AttemptRef) {
        if self.refusals.below(3) == 0 {
            let task_id = TaskId(1);
            self.input(EventBody::EffectFailed(EffectFailed {
                effect: Effect::OpenPr { task_id, at },
                refusals: 12,
                failing_s: 1_111,
                reason: "GitHub answered 403: Forbidden".into(),
            }));
            self.reached.insert("an open that the core gave up");
            if self.refusals.below(3) > 0 {
                self.runs_in_vain();
            }
            return;
        }
        let before = self.hub.number;
        self.hub.opens();
        if self.hub.number > before {
            self.rounds_at_the_drop = None;
        }
        let head = self.hub.head.clone();
        self.input(pr_opened(self.hub.number, &head));
    }

    /// A person starts T-1 again, and each run of it dies until it is at its cap.
    fn runs_in_vain(&mut self) {
        self.command(unstick(1));
        self.poll();
        for _ in 0..3 {
            let Some(&(1, at)) = self.writers().first() else {
                return;
            };
            self.runs.push(at);
            for body in [minted(at), accept("h1", at), started("h1", at)] {
                self.input(body);
            }
            self.over.insert(at);
            self.input(death(at, Cause::InvalidResult));
        }
        if self.hub.state == PrState::Merged {
            self.reached
                .insert("a cap after an open that the core gave up");
        }
    }

    /// A run that nobody hears of any more pushes, or its host speaks again.
    fn a_lost_run(&mut self) {
        let lost = self.lost();
        if lost.is_empty() {
            return;
        }
        let at = self.one_of(&lost);
        if self.dice.below(2) == 0 {
            let head = self.new_head();
            self.moves_to(head);
        } else {
            self.over.insert(at);
            self.input(death(at, Cause::Cancelled));
        }
    }

    /// `h1` is lost, or its daemon starts again at once. It has all of its runs
    /// after that, or none.
    fn a_new_session(&mut self) {
        if self.dice.below(2) == 0 {
            let decisions = silence(&mut self.sim, 11);
            self.check(&decisions);
        }
        let mut running = Vec::new();
        if self.dice.below(2) == 0 {
            running = self.lost();
            let live = self.sim.state.live_attempts();
            running.extend(live.map(|(job, attempt)| at(job.job_id.0, attempt.no)));
        } else {
            self.over.extend(&self.runs);
        }
        self.input(register("h1", 64, &running));
        // The order to start a run is sent again to a daemon that has none.
        let sim = &self.sim;
        self.over.retain(|at| !sim.attempt_state(*at).is_live());
    }

    fn a_review(&mut self) {
        let Some((job, subject)) = active_review(&self.sim, self.hub.number) else {
            return;
        };
        let record = &self.sim.state.jobs[&JobId(job)];
        let Some(attempt) = record.attempts.last().filter(|a| a.state.is_live()) else {
            return;
        };
        let at = at(job, attempt.no);
        self.sim.start(at);
        if self.sim.attempt_state(at) != AttemptState::Running {
            return;
        }
        let blocks = self.dice.below(2) == 0;
        if !blocks {
            self.passed.insert(subject.head_sha.clone());
        }
        let last = self.sim.state.last_verdict(&subject);
        let findings = last.into_iter().flat_map(JudgmentRecorded::findings);
        let answers: Vec<_> = findings
            .map(|(id, _)| json!({"finding": id.to_string(), "fixed": true, "why": "changed"}))
            .collect();
        let finding = json!({"file": "a", "what": "w", "why": "c", "way_out": "d",
            "blocking": true});
        let payload = json!({
            "verdict": if blocks { "block" } else { "pass" },
            "findings": if blocks { vec![finding] } else { vec![] },
            "previous": answers, "summary": "s"
        });
        self.input(result(at, review_result(&payload), None));
    }

    /// The core's calls to GitHub are carried out.
    fn effects(&mut self) {
        for intent in self.sim.state.outbox() {
            if let Intent::Arm { pr, head_sha } = intent {
                // The core takes over an entry that is there, and makes none.
                let record = self.sim.state.landing(&pr).unwrap();
                let takes_over = record.state == LandingState::Queued;
                if head_sha == self.hub.head && (!takes_over || self.hub.is_queued) {
                    self.hub.auto_merge = !takes_over;
                    self.input(EventBody::LanderArmed(LanderArm { pr, head_sha }));
                }
            } else if let Intent::Disarm {
                pr,
                head_sha,
                reason,
            } = intent
            {
                self.hub.auto_merge = false;
                let mut entry = EntryAtDisarm::NotThere;
                if self.hub.is_queued {
                    self.hub.leaves_the_queue("manual");
                    entry = EntryAtDisarm::TakenOut;
                }
                // The answer of the first try was lost.
                if self.dice.below(8) == 0 {
                    entry = EntryAtDisarm::NotKnown;
                }
                let disarm = LanderDisarm {
                    pr,
                    head_sha,
                    reason,
                };
                self.input(EventBody::LanderDisarmed(LanderDisarmed { disarm, entry }));
            } else if let Intent::OpenPr { at, .. } = intent {
                // A core that started again tries what the last one gave up.
                self.an_open(at);
            }
        }
    }

    fn command(&mut self, body: EventBody) {
        if admitted(&self.sim.state, &body).is_ok() {
            self.input(body);
        }
    }

    /// `ci` runs on the next commit of the integration branch.
    fn main_runs(&mut self, conclusion: Conclusion) {
        self.main_commit += 1;
        let sha = format!("b{}", self.main_commit);
        self.input(branch_run("ci", &sha, conclusion));
    }

    fn somebody_acts(&mut self) {
        let rows: Vec<u64> = self.sim.state.tasks.keys().map(|id| id.0).collect();
        match self.dice.below(8) {
            0 | 1 => self.command(unstick(1)),
            2 => {
                let row = self.one_of(&rows);
                self.command(unstick(row));
            }
            3 => {
                let row = self.one_of(&rows);
                self.command(drop_task(row));
            }
            4 => {
                let old = self.one_of(&self.heads.clone());
                let heads = [self.new_head(), self.attested.clone(), old];
                let head = self.one_of(&heads);
                self.moves_to(head);
            }
            5 => {
                let scopes = [StopScope::Hard, StopScope::Landing, StopScope::Repairs];
                let scope = self.one_of(&scopes);
                let is_on = self.sim.state.stop_is_on(&scope);
                let is_freeze = scope == StopScope::Landing && !is_on;
                self.command(if is_on {
                    EventBody::StopCleared(StopCleared { scope })
                } else {
                    let until = T0 + Span::hours(9);
                    let reason = "maintenance".into();
                    EventBody::StopSet(StopSet {
                        scope,
                        until,
                        reason,
                    })
                });
                // A person takes the head out before the core does.
                if is_freeze && self.hub.is_queued {
                    self.the_queue_acts("manual");
                }
            }
            6 if self.hub.state != PrState::Merged => {
                let states = [
                    PrState::Closed,
                    PrState::Closed,
                    PrState::Open,
                    PrState::Merged,
                ];
                match self.one_of(&states) {
                    PrState::Merged => {
                        let base = self.one_of(&["main", "release", "release"]);
                        self.hub.merges(base);
                    }
                    state @ (PrState::Open | PrState::Closed) => self.hub.state = state,
                }
                self.hub.is_queued = false;
                self.taken_out = None;
            }
            _ => {
                let ends = [
                    Conclusion::Success,
                    Conclusion::Success,
                    Conclusion::Failure,
                ];
                let conclusion = self.one_of(&ends);
                self.main_runs(conclusion);
            }
        }
    }

    fn step(&mut self) {
        if self.is_stubborn {
            match self.dice.below(5) {
                0 | 1 => return self.a_run(),
                // GitHub queues no head whose check fails.
                2 if !self.hub.is_queued => {
                    self.hub.ci = Some(Conclusion::Failure);
                    return self.poll();
                }
                _ => {}
            }
        }
        match self.dice.below(16) {
            0 if self.dice.below(3) == 0 => self.a_restart(),
            0 => {
                self.hub.conflicts = !self.hub.conflicts;
                if self.hub.conflicts && self.hub.is_queued {
                    self.hub.leaves_the_queue("merge_conflict");
                }
                self.poll();
            }
            1..=3 => self.a_run(),
            4 | 5 => self.poll(),
            6 | 7 => {
                let ends = [
                    Conclusion::Success,
                    Conclusion::Success,
                    Conclusion::Failure,
                ];
                self.hub.ci = Some(self.one_of(&ends));
                self.poll();
            }
            8 => self.a_review(),
            9 => self.effects(),
            10 => self.somebody_acts(),
            11 => self.a_lost_run(),
            12 if self.dice.below(3) == 0 => self.a_new_session(),
            13 | 14 => self.the_queue(),
            _ => {
                let mins = self.one_of(&[1, 5, 15]);
                let decisions = self.sim.wait(Span::mins(mins));
                self.check(&decisions);
            }
        }
    }
}

fn no_head_is_armed_beside_a_run(seeds: Range<u64>) {
    let mut reached = BTreeSet::new();
    for seed in seeds {
        let mut walk = Walk::new(seed, false);
        for _ in 0..170 {
            walk.step();
        }
        walk.ends_with_a_word();
        walk.sim.assert_no_launch_under_a_hard_stop();
        reached.append(&mut walk.reached);
    }
    let all = [
        "a cap after an open that the core gave up",
        "a close that waits for the end of a fix row",
        "a drop that left the rest to a person",
        "a fix row of a closed pull request",
        "a fix row of an armed head",
        "a fix row that a person dropped",
        "a fix row that goes on",
        "a fix row that landed",
        "a fix row that nobody needs any more",
        "a fix row that the next one ended",
        "a fix row that the owner overtook",
        "a head that a person took out",
        "a lost run that holds a green head",
        "a merge elsewhere that waits for a person",
        "a removal that GitHub names late",
        "a repair that waits for a hard STOP",
        "a round for a block",
        "a round for a check",
        "a round for a conflict",
        "a round for a queue removal",
        "a round that waits for the end of a STOP",
        "a task that lands after a merge elsewhere",
        "a run of the owner of an armed head",
        "a third round",
        "an arm",
        "an arm after a removal",
        "an open that the core gave up",
    ];
    let of_the_ladder = |what: &&str| what.contains("investigator") || what.contains("plan");
    reached.retain(|what| !of_the_ladder(what) && *what != "a redesign");
    assert_eq!(reached, BTreeSet::from(all));
}

/// The checks of T-1 fail again and again, so the repairs come to their end.
fn a_red_pull_request_ends_with_a_person(seeds: Range<u64>) {
    let mut reached = BTreeSet::new();
    for seed in seeds {
        let mut walk = Walk::new(seed, true);
        for _ in 0..200 {
            walk.step();
        }
        walk.ends_with_a_word();
        walk.sim.assert_no_launch_under_a_hard_stop();
        reached.append(&mut walk.reached);
    }
    let ladder = [
        "a redesign",
        "a round with a plan",
        "a second investigator",
        "a third round",
        "an investigator",
    ];
    let missing: Vec<_> = ladder
        .iter()
        .filter(|what| !reached.contains(*what))
        .collect();
    assert_eq!(missing, Vec::<&&str>::new());
}

#[test]
fn a_pull_request_that_stays_red_ends_with_a_person_on_random_boards_1000_to_1009() {
    a_red_pull_request_ends_with_a_person(1000..1010);
}

#[test]
fn a_pull_request_that_stays_red_ends_with_a_person_on_random_boards_1080_to_1089() {
    a_red_pull_request_ends_with_a_person(1080..1090);
}

#[test]
fn a_pull_request_that_stays_red_ends_with_a_person_on_random_boards_1160_to_1169() {
    a_red_pull_request_ends_with_a_person(1160..1170);
}

/// GitHub showed an older removal beside the entry that a person then took out, and
/// named that later (F6-J193).
#[test]
fn a_pull_request_that_stays_red_ends_with_a_person_on_random_board_1233() {
    let mut walk = Walk::new(1233, true);
    for _ in 0..200 {
        walk.step();
    }
    walk.ends_with_a_word();
    assert!(walk.reached.contains("a removal that GitHub names late"));
}

#[test]
fn no_head_is_armed_beside_a_run_and_no_red_one_is_silent_on_random_boards_0_to_29() {
    no_head_is_armed_beside_a_run(0..30);
}

#[test]
fn no_head_is_armed_beside_a_run_and_no_red_one_is_silent_on_random_boards_28_to_59() {
    no_head_is_armed_beside_a_run(28..60);
}

#[test]
fn no_head_is_armed_beside_a_run_and_no_red_one_is_silent_on_random_boards_60_to_89() {
    no_head_is_armed_beside_a_run(60..90);
}

#[test]
fn no_head_is_armed_beside_a_run_and_no_red_one_is_silent_on_random_boards_85_to_125() {
    no_head_is_armed_beside_a_run(85..126);
}

#[test]
fn no_head_is_armed_beside_a_run_and_no_red_one_is_silent_on_random_boards_120_to_155() {
    no_head_is_armed_beside_a_run(120..156);
}

// ---------- who makes such a row ----------

/// Only a round does. `core task add` sends no `fix_of`: `fc-core/tests/operator.rs`
/// compares its whole event.
#[test]
fn no_result_makes_a_row_that_repairs_a_pull_request() {
    let row = json!({
        "name": "fix it", "text": "do", "deps": [], "required_tags": [],
        "footprint": {"files": [], "area": ""}
    });
    let results = [
        json!({"outcome": "finish", "follow_ups": [row]}),
        json!({"outcome": "checkpoint", "follow_ups": [row]}),
    ];
    for payload in results {
        let (mut sim, at) = Sim::running();
        let decisions = sim.input(result(at, worker_payload(&payload), None));
        let mut made = Vec::new();
        for event in &decisions {
            if let EventBody::TaskCreated(row) = event {
                made.push((&row.source, &row.fix_of));
            }
        }
        let parent = TaskId(1);
        assert_eq!(made, [(&TaskSource::FollowUp { parent }, &None)]);
    }
}
