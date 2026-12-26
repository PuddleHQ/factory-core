//! `State::apply` on its own: how each event folds into the state, and that
//! an event about something the state does not hold changes nothing.

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{
    AttemptState, BriefRefusal, ClassStats, Pool, ReceivedResult, Run, Stop, Stray,
};
use fc_domain::*;
use serde_json::{Value, json};

/// `state` with `body` folded in as the next event, and no rule run.
fn fold(state: &State, body: EventBody) -> State {
    let mut after = state.clone();
    after.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
    after
}

/// `state` as it is after any event, with nothing else changed.
fn advanced(state: &State) -> State {
    let mut expected = state.clone();
    expected.last_seq += 1;
    expected
}

fn assert_ignored(state: &State, body: EventBody) {
    let name = body.type_name();
    assert_eq!(fold(state, body), advanced(state), "{name} changes nothing");
}

fn attempt_mut(state: &mut State, at: AttemptRef) -> &mut state::Attempt {
    state
        .jobs
        .get_mut(&at.job_id)
        .and_then(|job| job.attempts.last_mut())
        .expect("the attempt exists")
}

fn rejected(at: AttemptRef) -> EventBody {
    EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at,
        reason: RejectReason::Capacity,
        detail: String::new(),
    })
}

fn applied(at: AttemptRef, outcome: WorkerOutcome) -> EventBody {
    EventBody::ResultApplied(ResultApplied {
        at,
        outcome: Applied::Worker { outcome },
    })
}

fn linked(number: u64) -> EventBody {
    EventBody::TaskPrLinked(TaskPrLinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number,
    })
}

fn unlinked(number: u64) -> EventBody {
    EventBody::TaskPrUnlinked(TaskPrUnlinked {
        task_id: TaskId(1),
        repo: REPO.into(),
        number,
        reason: UnlinkReason::ClosedUnmerged,
    })
}

fn stop(scope: StopScope, until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope,
        until,
        reason: "hold".into(),
    })
}

/// A job of a task the state does not hold, with one assigned attempt.
fn orphan_job() -> (State, AttemptRef) {
    let mut state = Sim::ready().state;
    let at = at(50, 1);
    state = fold(&state, job_created(50, 9));
    state = fold(&state, attempt_created(at, "h1", AttemptReason::First));
    (state, at)
}

#[test]
fn a_host_enrolled_with_a_usage_probe_opens_its_pool() {
    let mut host = enrol_host("h1");
    if let EventBody::HostEnrolled(e) = &mut host {
        e.usage_probe_pool = Some(POOL.into());
    }

    let state = fold(&State::default(), host);

    assert_eq!(state.pools, [(PoolId::from(POOL), Pool::default())].into());
}

#[test]
fn a_heartbeat_before_any_registration_records_only_the_load() {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_host("h1"));
    let load = HostLoad {
        cores_used_milli: 1_500,
        ram_used_mb: 2_048,
        disk_gb_free: 40,
    };

    let state = fold(
        &sim.state,
        EventBody::HostHeartbeat(HostHeartbeat {
            host_id: "h1".into(),
            load,
            runtimes: vec![runtime(true, 4)],
        }),
    );

    let host = &state.hosts[&HostId::from("h1")];
    assert_eq!(host.load, Some(load));
    assert_eq!(host.registration, None);
}

#[test]
fn a_job_finishes_in_the_state_of_its_outcome() {
    let (sim, at) = Sim::running();
    let finish =
        |outcome| fold(&sim.state, job_finished(at.job_id.0, outcome)).jobs[&at.job_id].state;

    assert_eq!(finish(JobOutcome::Succeeded), JobState::Succeeded);
    assert_eq!(finish(JobOutcome::Failed), JobState::Failed);
    assert_eq!(finish(JobOutcome::Cancelled), JobState::Cancelled);
}

#[test]
fn events_about_an_attempt_the_state_does_not_hold_change_nothing() {
    let (sim, _) = Sim::running();
    let unknown = at(99, 1);

    assert_ignored(&sim.state, minted(unknown));
    assert_ignored(
        &sim.state,
        attempt_created(unknown, "h1", AttemptReason::First),
    );
    assert_ignored(&sim.state, rejected(unknown));
    assert_ignored(&sim.state, applied(unknown, WorkerOutcome::Finish));
    assert_ignored(
        &sim.state,
        classified(unknown, Cause::Network, AttestedBy::Daemon, true),
    );
}

#[test]
fn a_pr_link_needs_a_known_task_and_links_a_pr_once() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let mut unknown_task = linked(8);
    if let EventBody::TaskPrLinked(e) = &mut unknown_task {
        e.task_id = TaskId(9);
    }

    assert_eq!(sim.state.tasks[&TaskId(1)].prs, vec![pr(7)]);
    assert_ignored(&sim.state, linked(7));
    assert_ignored(&sim.state, unknown_task);
}

#[test]
fn unlinking_a_pr_clears_the_briefs_pr_only_when_it_is_that_pr() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let other = fold(&sim.state, linked(8));

    let unlinked_7 = fold(&other, unlinked(7));
    let unlinked_8 = fold(&other, unlinked(8));

    let task = |state: &State| state.tasks[&TaskId(1)].clone();
    assert_eq!(task(&other).brief.state.pr, Some(pr(8)));
    assert_eq!(task(&unlinked_7).prs, vec![pr(8)]);
    assert_eq!(task(&unlinked_7).brief.state.pr, Some(pr(8)));
    assert_eq!(task(&unlinked_8).prs, vec![pr(7)]);
    assert_eq!(task(&unlinked_8).brief.state.pr, None);
}

#[test]
fn a_pr_read_back_with_no_intent_and_no_link_changes_nothing() {
    let (sim, _) = Sim::running();

    assert_ignored(&sim.state, pr_opened(7, HEAD));
}

#[test]
fn a_runtime_event_of_an_attempt_that_is_not_running_is_ignored() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);

    assert_eq!(sim.attempt_state(at), AttemptState::Assigned);
    assert_ignored(&sim.state, turn(at, 1));
}

#[test]
fn a_reject_after_the_start_is_ignored() {
    let (sim, at) = Sim::running();

    assert_ignored(&sim.state, rejected(at));
}

#[test]
fn a_duplicate_accept_or_start_from_the_holding_host_changes_nothing() {
    let (sim, at) = Sim::running();
    let mut restarted = started("h1", at);
    if let EventBody::AttemptStarted(e) = &mut restarted {
        e.pgid = 7;
    }

    assert_ignored(&sim.state, accept("h1", at));
    assert_ignored(&sim.state, restarted);
}

#[test]
fn the_start_writes_the_run_into_the_tasks_brief() {
    let (sim, _) = Sim::running();

    let brief = &sim.state.tasks[&TaskId(1)].brief;
    assert_eq!(brief.started_at, Some(T0));
    assert_eq!(brief.worktree.as_deref(), Some("/work/J-13/a1"));
    assert_eq!(brief.branch.as_deref(), Some("task/T-1"));
}

#[test]
fn a_start_or_accept_for_an_ended_current_attempt_is_a_stray_and_writes_no_brief() {
    let (sim, at) = Sim::running();
    let dead = fold(
        &sim.state,
        classified(at, Cause::Network, AttestedBy::Daemon, true),
    );
    let mut late = started("h1", at);
    if let EventBody::AttemptStarted(e) = &mut late {
        e.worktree_path = "/late".into();
    }
    let mut expected = advanced(&dead);
    expected.strays = vec![Stray {
        at,
        host_id: "h1".into(),
        ordered: false,
    }];

    assert_eq!(fold(&dead, late), expected);
    assert_eq!(fold(&dead, accept("h1", at)), expected);
}

#[test]
fn a_result_or_death_is_recorded_once_and_only_for_a_live_attempt() {
    let (sim, at) = Sim::running();
    let finish = worker_payload(&json!({"outcome": "finish"}));
    let hold = worker_payload(&json!({"outcome": "hold"}));
    let with_result = fold(&sim.state, result(at, finish, None));
    let with_death = fold(&sim.state, death(at, Cause::Network));
    let dead = fold(
        &sim.state,
        classified(at, Cause::Network, AttestedBy::Daemon, true),
    );

    assert!(with_result.attempt(at).expect("attempt").result.is_some());
    assert_ignored(&with_result, result(at, hold.clone(), None));
    assert!(
        with_death
            .attempt(at)
            .expect("attempt")
            .death_report
            .is_some()
    );
    assert_ignored(&with_death, death(at, Cause::Unknown));
    assert_ignored(&dead, result(at, hold, None));
    assert_ignored(&dead, death(at, Cause::Unknown));
}

/// Version 1 of the rules applied such a result, so its logs hold both.
#[test]
fn a_result_applied_after_a_reported_death_still_updates_the_brief() {
    let (sim, at) = Sim::running();
    let died = fold(&sim.state, death(at, Cause::Unknown));
    let received = fold(&died, finish_with_branch(at, HEAD));

    let ended = fold(&received, applied(at, WorkerOutcome::Finish));

    let brief = &ended.tasks[&TaskId(1)].brief;
    assert_eq!(brief.state.head_sha.as_deref(), Some(HEAD));
    assert!(brief.finished.is_some());
}

#[test]
fn an_applied_result_with_no_received_result_ends_the_attempt_and_measures_its_run() {
    let (sim, at) = Sim::running();
    let mut expected = advanced(&sim.state);
    attempt_mut(&mut expected, at).state = AttemptState::Ended;
    expected.class_stats = vec![ClassStats {
        class: worker_class(),
        peaks: vec![],
        runs: vec![Span(0)],
    }];

    assert_eq!(
        fold(&sim.state, applied(at, WorkerOutcome::Finish)),
        expected
    );
}

#[test]
fn an_attempt_whose_task_is_gone_still_ends_and_dies() {
    let (state, at) = orphan_job();
    let mut ended = advanced(&state);
    attempt_mut(&mut ended, at).state = AttemptState::Ended;
    let mut dead = advanced(&state);
    attempt_mut(&mut dead, at).state = AttemptState::Dead {
        cause: Cause::Network,
        counted: true,
    };
    dead.jobs.get_mut(&at.job_id).expect("job").counted_deaths = 1;

    assert_eq!(fold(&state, applied(at, WorkerOutcome::Finish)), ended);
    assert_eq!(
        fold(
            &state,
            classified(at, Cause::Network, AttestedBy::Daemon, true)
        ),
        dead
    );
}

#[test]
fn a_stop_replaces_the_stop_of_its_scope_and_a_clear_ends_only_its_scope() {
    let hard_until = T0 + Span::mins(5);
    let mut state = Sim::ready().state;
    state = fold(&state, stop(StopScope::Hard, T0 + Span::mins(1)));
    state = fold(&state, stop(StopScope::Landing, T0 + Span::mins(2)));
    state.now = T0 + Span::secs(40);
    state = fold(&state, stop(StopScope::Hard, hard_until));

    let hard = Stop {
        scope: StopScope::Hard,
        since: T0,
        until: hard_until,
        reason: "hold".into(),
    };
    assert_eq!(
        state.stops,
        vec![
            Stop {
                scope: StopScope::Landing,
                since: T0,
                until: T0 + Span::mins(2),
                reason: "hold".into(),
            },
            hard.clone(),
        ]
    );
    let cleared = fold(
        &state,
        EventBody::StopCleared(StopCleared {
            scope: StopScope::Landing,
        }),
    );
    assert_eq!(cleared.stops, vec![hard]);
}

#[test]
fn a_stop_that_is_set_after_the_end_of_the_last_one_starts_anew() {
    let mut state = Sim::ready().state;
    state = fold(&state, stop(StopScope::Hard, T0 + Span::mins(1)));
    state.now = T0 + Span::mins(1);

    let again = fold(&state, stop(StopScope::Hard, T0 + Span::mins(9)));

    let since: Vec<Timestamp> = again.stops.iter().map(|stop| stop.since).collect();
    assert_eq!(since, [T0 + Span::mins(1)]);
}

#[test]
fn a_lander_event_applies_only_to_the_record_of_its_pr_at_its_head() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let arm = |number, head: &str| {
        EventBody::LanderArmRequested(LanderArm {
            pr: pr(number),
            head_sha: head.into(),
        })
    };

    assert_ignored(&sim.state, arm(7, HEAD2));
    assert_ignored(&sim.state, arm(8, HEAD));
    assert!(
        fold(&sim.state, arm(7, HEAD))
            .landing(&pr(7))
            .expect("record")
            .arm_requested
    );
}

#[test]
fn a_refusal_of_another_head_or_of_another_pr_changes_nothing() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let refused = |number, head: &str| {
        EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
            pr: pr(number),
            head_sha: head.into(),
            rule: PrecheckRule::P1,
            binding_fact: "nobody attested it".into(),
        })
    };

    assert_ignored(&sim.state, refused(7, HEAD2));
    assert_ignored(&sim.state, refused(8, HEAD));
    let of_the_head = fold(&sim.state, refused(7, HEAD));
    let record = of_the_head.landing(&pr(7)).expect("record");
    assert_eq!(record.state, LandingState::Refused);
}

#[test]
fn an_arm_or_disarm_of_a_pr_with_no_landing_record_changes_nothing() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let disarm = || LanderDisarm {
        pr: pr(8),
        head_sha: HEAD.into(),
        reason: DisarmReason::HeadMoved,
    };

    assert_ignored(
        &sim.state,
        EventBody::LanderArmed(LanderArm {
            pr: pr(8),
            head_sha: HEAD.into(),
        }),
    );
    assert_ignored(&sim.state, EventBody::LanderDisarmRequested(disarm()));
    assert_ignored(&sim.state, took_out(disarm()));
}

#[test]
fn only_an_unstick_attempt_clears_the_waiting_unstick() {
    let (mut sim, at) = Sim::running();
    sim.state = fold(
        &sim.state,
        classified(at, Cause::Network, AttestedBy::Daemon, true),
    );
    sim.state.tasks.get_mut(&TaskId(1)).expect("task").unstick = Some(state::Unstick {
        reason: "red PR".into(),
        surgery_id: None,
    });
    let next = AttemptRef {
        job_id: at.job_id,
        attempt: 2,
    };
    let unstick = |reason| {
        fold(&sim.state, attempt_created(next, "h1", reason)).tasks[&TaskId(1)]
            .unstick
            .clone()
            .map(|asked| asked.reason)
    };

    assert_eq!(unstick(AttemptReason::Relaunch), Some("red PR".into()));
    assert_eq!(unstick(AttemptReason::Unstick), None);
}

#[test]
fn events_about_a_host_or_task_the_state_does_not_hold_change_nothing() {
    let (sim, _) = Sim::running();
    let mut unlink_unknown = unlinked(7);
    if let EventBody::TaskPrUnlinked(e) = &mut unlink_unknown {
        e.task_id = TaskId(9);
    }
    let mut opened_unknown = pr_opened(7, HEAD);
    if let EventBody::PrOpened(e) = &mut opened_unknown {
        e.task_id = TaskId(9);
    }

    assert_ignored(&sim.state, heartbeat("h9"));
    assert_ignored(&sim.state, unlink_unknown);
    assert_ignored(&sim.state, opened_unknown);
}

/// An attempt of a job whose task is gone, with a result that the daemon
/// attested at `HEAD`. It started from `base`, if it started.
fn with_result(payload: &Value, base: Option<&str>) -> (State, AttemptRef) {
    let (mut state, at) = orphan_job();
    attempt_mut(&mut state, at).run = base.map(|base| Run {
        started_at: T0,
        pgid: 4242,
        pid: 4243,
        worktree_path: "/work/J-50/a1".into(),
        branch: "task/T-9".into(),
        base_sha: base.into(),
    });
    attempt_mut(&mut state, at).result = Some(ReceivedResult {
        payload: worker_payload(payload),
        attestation: Some(attestation("task/T-9", HEAD)),
        left: state::Leftover::Unread,
        totals: Totals::default(),
    });
    (state, at)
}

fn reported_head(state: &State, at: AttemptRef, outcome: WorkerOutcome) -> Option<String> {
    fold(state, applied(at, outcome))
        .attempt(at)
        .expect("attempt")
        .reported_head_sha
        .clone()
}

#[test]
fn an_applied_finish_records_the_head_it_names_even_when_the_task_is_gone() {
    let named = json!({"outcome": "finish", "branch": {"name": "task/T-9", "head_sha": HEAD}});
    let (state, at) = with_result(&named, None);
    let mut expected = advanced(&state);
    let attempt = attempt_mut(&mut expected, at);
    attempt.state = AttemptState::Ended;
    attempt.reported_head_sha = Some(HEAD.into());

    assert_eq!(fold(&state, applied(at, WorkerOutcome::Finish)), expected);
}

#[test]
fn an_applied_finish_that_names_no_branch_records_only_the_head_it_started_from() {
    let finish = json!({"outcome": "finish"});
    let (unmoved, at) = with_result(&finish, Some(HEAD));
    let (moved, _) = with_result(&finish, Some(HEAD2));
    let (never_started, _) = with_result(&finish, None);
    let head = |state| reported_head(state, at, WorkerOutcome::Finish);

    assert_eq!(head(&unmoved), Some(HEAD.into()));
    assert_eq!(head(&moved), None);
    assert_eq!(head(&never_started), None);
}

#[test]
fn an_applied_finish_whose_payload_does_not_parse_records_no_head_it_did_not_start_from() {
    let (mut state, at) = orphan_job();
    attempt_mut(&mut state, at).result = Some(ReceivedResult {
        payload: json!({"schema": "worker/1"}),
        attestation: Some(attestation("task/T-9", HEAD)),
        left: state::Leftover::Unread,
        totals: Totals::default(),
    });
    let mut expected = advanced(&state);
    attempt_mut(&mut expected, at).state = AttemptState::Ended;

    assert_eq!(fold(&state, applied(at, WorkerOutcome::Finish)), expected);
}

#[test]
fn an_outcome_that_is_no_finish_records_no_head() {
    let hold = json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    });
    let (state, at) = with_result(&hold, Some(HEAD));

    assert_eq!(reported_head(&state, at, WorkerOutcome::Hold), None);
}

#[test]
fn a_refusal_answer_or_a_superseded_kill_settles_only_its_own_entry() {
    let mut state = Sim::ready().state;
    let refusal = |n: u32, request: &str| BriefRefusal {
        at: at(13, n),
        brief_key: "T-1".into(),
        request_id: request.into(),
        errors: vec![],
    };
    let stray = |n: u32, host: &str, ordered: bool| Stray {
        at: at(13, n),
        host_id: host.into(),
        ordered,
    };
    state.brief_refusals = vec![refusal(1, "r1"), refusal(1, "r2"), refusal(2, "r1")];
    state.strays = vec![
        stray(1, "h1", false),
        stray(1, "h2", false),
        stray(2, "h1", false),
    ];

    let answered = fold(
        &state,
        EventBody::BriefUpdateRefused(BriefUpdateRefused {
            at: at(13, 1),
            brief_key: "T-1".into(),
            request_id: "r1".into(),
            errors: vec![],
        }),
    );
    let killed = fold(
        &state,
        EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: at(13, 1),
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        }),
    );

    assert_eq!(
        answered.brief_refusals,
        vec![refusal(1, "r2"), refusal(2, "r1")]
    );
    assert_eq!(
        killed.strays,
        vec![
            stray(1, "h1", true),
            stray(1, "h2", false),
            stray(2, "h1", false),
        ]
    );
}

#[test]
fn an_attempt_takes_the_pool_of_its_runtime_and_model() {
    let mut state = Sim::ready().state;
    let choice = |model: &str, pool: &str| RuntimeChoice {
        runtime: "claude-cli".into(),
        model: model.into(),
        pool: Some(pool.into()),
    };
    state.config.tiers = [(
        Tier::Standard,
        vec![choice("opus", "pool:opus"), choice("sonnet", "pool:sonnet")],
    )]
    .into();
    let state = fold(&state, add_task(1, Priority::P2));
    let state = fold(&state, job_created(50, 1));

    let state = fold(
        &state,
        attempt_created(at(50, 1), "h1", AttemptReason::First),
    );

    assert_eq!(
        state.attempt(at(50, 1)).expect("attempt").pool,
        Some(PoolId::from("pool:sonnet"))
    );
}

#[test]
fn a_terminal_state_ends_the_wait_of_a_row_and_of_a_job() {
    let mut sim = Sim::ready();
    let row = add_task(1, Priority::P2);
    let review = EventBody::JobCreated(JobCreated {
        job_id: JobId(50),
        work: Work::Taskless(Taskless {
            work: TasklessWork::Review {
                subject: ReviewSubject {
                    repo: REPO.into(),
                    pr: 7,
                    head_sha: HEAD.into(),
                },
            },
            priority: None,
        }),
        tier: Tier::Complex,
        limits: knobs::READER_LIMITS,
        schema: "review/1".into(),
    });
    sim.state = fold(&fold(&sim.state, row), review);
    let waiting = fold(&sim.state, row_held(1, backoff(T0)));
    let waiting = fold(&waiting, job_held(50, backoff(T0)));
    let dropped = TaskState::Dropped {
        reason: DropReason::User,
    };

    let row_ended = fold(
        &waiting,
        changed(1, queued(None), dropped, TransitionCause::Hold),
    );
    let job_ended = fold(&waiting, job_finished(50, JobOutcome::Cancelled));

    assert_eq!(sim.state.tasks[&TaskId(1)].held, None);
    let hold = Some(state::Hold {
        binding: backoff(T0),
        since: T0,
        no_room_since: None,
    });
    assert_eq!(waiting.tasks[&TaskId(1)].held, hold);
    assert_eq!(row_ended.tasks[&TaskId(1)].held, None);
    let wait = |state: &State| match &state.jobs[&JobId(50)].owner {
        state::Owner::Own { wait, .. } => wait.held.clone(),
        state::Owner::Task { .. } => None,
    };
    assert_eq!(wait(&waiting), hold);
    assert_eq!(wait(&job_ended), None);
}

#[test]
fn a_hold_of_something_unknown_changes_nothing() {
    let (sim, at) = Sim::running();

    assert_ignored(&sim.state, row_held(9, backoff(T0)));
    assert_ignored(&sim.state, job_held(99, backoff(T0)));
    // A task's job does not wait itself: its row does.
    assert_ignored(&sim.state, job_held(at.job_id.0, backoff(T0)));
}

#[test]
fn a_change_of_an_edge_that_the_state_does_not_hold_changes_nothing() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    for row in [1, 9] {
        let change = TaskDepChanged {
            task_id: TaskId(row),
            dep: TaskId(5),
            to: vec![TaskId(6)],
            cause: DepCause::Duplicate,
        };
        assert_ignored(&sim.state, EventBody::TaskDepChanged(change));
    }
}

#[test]
fn a_new_row_keeps_what_it_repairs_and_its_rulings_and_ran_with_none() {
    let fix_of = FixOf {
        task_id: TaskId(1),
        repo: REPO.into(),
        pr: 7,
        head_sha: HEAD.into(),
        reason: FixReason::Conflict,
        checks: Vec::new(),
        plan: None,
    };
    let rulings = vec![RulingRef {
        decision_id: "D-1".into(),
        ruling_no: 2,
    }];
    let created = EventBody::TaskCreated(TaskCreated {
        source: TaskSource::Fix,
        fix_of: Some(fix_of.clone()),
        rulings: rulings.clone(),
        ..task(2, Priority::P0)
    });

    let state = fold(&State::default(), created);

    let row = state.tasks.get(&TaskId(2)).expect("row");
    assert_eq!(
        (&row.fix_of, &row.rulings, &row.ran_with),
        (&Some(fix_of), &rulings, &vec![])
    );
}

#[test]
fn the_head_that_a_fix_row_pushed_last_is_on_the_record_of_its_pull_request() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let attested = |state: &State| {
        let last = state.landing(&pr(7)).expect("record").attested.clone();
        last.map(|last| (last.head_sha, last.at))
    };
    let (first, second) = (self::at(20, 1), self::at(30, 1));

    let after_one = fold(&sim.state, head_attested(7, HEAD2, first));
    let after_two = fold(&after_one, head_attested(7, HEAD, second));

    assert_eq!(attested(&sim.state), None);
    assert_eq!(attested(&after_one), Some((HEAD2.to_owned(), first)));
    assert_eq!(attested(&after_two), Some((HEAD.to_owned(), second)));
    assert_ignored(&sim.state, head_attested(8, HEAD2, first));
}

/// F6-J10: a run that ended before the merge says nothing of it.
#[test]
fn a_merge_keeps_the_commit_of_each_run_that_the_core_knew_by_then() {
    let run = |workflow: &str, sha: &str| {
        EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            head_sha: sha.into(),
            workflow: workflow.into(),
            conclusion: Conclusion::Success,
            run_id: 5,
        })
    };
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let before = fold(&fold(&sim.state, run("ci", "b1")), run("docs", "b0"));
    let merged = PrObserved {
        state: PrState::Merged,
        ..seen(7, HEAD)
    };

    let after = fold(&before, observed(merged.clone()));
    let later = fold(&fold(&after, run("ci", "b2")), observed(merged));

    let known = |state: &State| state.landing(&pr(7)).expect("record").runs_at_merge.clone();
    let runs = [("ci", "b1"), ("docs", "b0")].map(|(w, sha)| (w.to_owned(), sha.to_owned()));
    assert_eq!(known(&before), [].into());
    assert_eq!(known(&after), runs.clone().into());
    assert_eq!(known(&later), runs.into());
}

/// A poll that cannot read the pull request still brings the run of its merge
/// commit, and the next one shows the merge.
#[test]
fn a_run_of_the_merge_commit_is_not_one_from_before_the_merge() {
    let run = |workflow: &str, sha: &str| {
        EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            head_sha: sha.into(),
            workflow: workflow.into(),
            conclusion: Conclusion::Failure,
            run_id: 5,
        })
    };
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let before = fold(&fold(&sim.state, run("ci", "m")), run("docs", "b0"));

    let after = fold(
        &before,
        observed(PrObserved {
            state: PrState::Merged,
            merge_commit_sha: Some("m".into()),
            ..seen(7, HEAD)
        }),
    );

    let known = &after.landing(&pr(7)).expect("record").runs_at_merge;
    assert_eq!(*known, [("docs".to_owned(), "b0".to_owned())].into());
}
