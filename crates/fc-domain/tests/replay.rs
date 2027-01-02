//! Replay and serialisation: the log rebuilds the state, every recorded
//! decision is the one the rules make, and every event type survives JSON.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::*;
use common::decisions::*;
use common::drafts::{draft, judge_draft};
use common::goals::{goal, goal_changed, goal_withdrawn, milestone, milestone_done};
use common::*;
use fc_domain::binding::{Binding, BindingKind, Waiter};
use fc_domain::decision::{DecisionState, Person, ReleaseOutcome};
use fc_domain::model::*;
use fc_domain::pace::{PaceMode, PaceWindow};
use fc_domain::payload::*;
use fc_domain::replay::{Outcome, ReplayError, fold, replay};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn on_h1(at: AttemptRef) -> Vec<EventBody> {
    let host_id: HostId = "h1".into();
    vec![
        EventBody::RuntimeSessionInit(RuntimeSessionInit {
            host_id: host_id.clone(),
            at,
            session_ref: "sess-1".into(),
            model: "sonnet".into(),
        }),
        turn(at, 1),
        tool_use(at, "toolu_1"),
        tool_result(at, "toolu_1"),
        EventBody::ResourceSampled(ResourceSampled {
            host_id: host_id.clone(),
            at,
            usage: Size {
                cores_milli: 2_500,
                ram_mb: 3_000,
                disk_mb: 700,
            },
        }),
        EventBody::RuntimeApiError(RuntimeApiError {
            host_id: host_id.clone(),
            at,
            error_type: "overloaded_error".into(),
            status: 529,
        }),
        EventBody::DirectiveDelivered(DirectiveDelivered {
            host_id: host_id.clone(),
            at,
            channel: "stdin".into(),
        }),
        EventBody::AttemptResultResumed(AttemptResultResumed {
            host_id: host_id.clone(),
            at,
            errors: vec!["payload.outcome: missing".into()],
            context_tokens: 40_000,
        }),
        EventBody::AttachmentStored(AttachmentStored {
            host_id: host_id.clone(),
            at,
            id: "att-1".into(),
            kind: "raw-tail".into(),
            size: 1_024,
            sha256: "ab".repeat(32),
        }),
        EventBody::TokenRequested(TokenRequested {
            host_id: host_id.clone(),
            at,
        }),
        EventBody::HostCmdAcked(HostCmdAcked {
            host_id: host_id.clone(),
            cmd_seq: 3,
            kill_of: None,
        }),
        EventBody::UsageProbeDown(UsageProbeDown {
            host_id: host_id.clone(),
            pool: POOL.into(),
            reason: ProbeDownReason::Gone,
            detail: "tmux session gone".into(),
        }),
        EventBody::UsageProbeRestarted(UsageProbeRestarted {
            host_id: host_id.clone(),
            pool: POOL.into(),
            detail: "restarted".into(),
        }),
        EventBody::BriefUpdated(BriefUpdated {
            host_id: host_id.clone(),
            at,
            brief_key: "T-1".into(),
            request_id: "req-1".into(),
            ops: vec![BriefOp {
                op: BriefOpKind::Append,
                field: "decisions".into(),
                value: json!({"chose": "a", "rejected": "b", "why": "simpler"}),
            }],
            ts_host: T0,
        }),
        EventBody::BriefUpdated(BriefUpdated {
            host_id,
            at,
            brief_key: "T-1".into(),
            request_id: "req-2".into(),
            ops: vec![BriefOp {
                op: BriefOpKind::Set,
                field: "started_at".into(),
                value: json!(1),
            }],
            ts_host: T0,
        }),
    ]
}

/// One task from `core task add` to `done`: a relaunch after a counted
/// death, a PR, green checks, the merge queue, cleanup.
fn lifecycle() -> Sim {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let first = sim.start_task(1);
    for input in on_h1(first) {
        sim.input(input);
    }
    sim.input(death(first, Cause::InvalidResult));
    sim.input(EventBody::TokenRevoked(TokenRevoked {
        at: first,
        fingerprint: format!("fp-{first}"),
        outcome: RevokeOutcome::Revoked,
    }));
    let second = sim.current(1);
    sim.start(second);
    sim.input(finish_with_branch(second, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(EventBody::GhPoll(GhPoll {
        repo: REPO.into(),
        polled_at: T0,
        rate_remaining: 4_900,
    }));
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: HEAD.into(),
        workflow: "ci".into(),
        conclusion: Conclusion::Success,
        run_id: 41,
    }));
    sim.input(EventBody::GhRateLimited(GhRateLimited {
        repo: REPO.into(),
        status: 429,
        retry_after_s: None,
        until: T0 + Span::secs(120),
    }));
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "Could not resolve to a PullRequest with the number of 7.".into(),
    }));
    sim.input(green(HEAD));
    sim.input(EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }));
    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    merged.merge_commit_sha = Some(HEAD2.into());
    sim.input(observed(merged));
    sim.input(EventBody::CleanupDone(CleanupDone {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        removed: vec![format!("/work/{}/a1", first.job_id)],
        kept: vec![],
    }));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim
}

/// The paths the lifecycle does not take: a reject, a lost host, a limit, a
/// refused result, a refused head, an unstick, a closed PR, a STOP, a
/// cancelled unstick.
fn detours() -> Vec<Sim> {
    let mut rejected = Sim::ready();
    rejected.input(add_task(1, Priority::P2));
    rejected.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: at(13, 1),
        reason: RejectReason::Capacity,
        detail: "busy".into(),
    }));
    rejected.advance(Span::secs(30)).tick();
    rejected.input(heartbeat("h1"));
    rejected.advance(Span::secs(30)).tick();
    rejected.advance(Span::mins(10)).tick();

    let mut limited = Sim::ready_on_subscription();
    limited.input(sample(10, 10, T0));
    let running = limited.start_task(1);
    limited.input(limit_error(running, T0 + Span::hours(2)));
    limited.input(death(running, Cause::Usage));

    let (mut stuck, first) = Sim::running();
    stuck.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "freeze".into(),
    }));
    stuck.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    stuck.input(finish_with_branch(first, HEAD));
    stuck.input(pr_opened(7, HEAD));
    stuck.input(green(HEAD2));
    stuck.input(observed(observation(HEAD, STOPPED)));
    stuck.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
    let unstuck = stuck.current(1);
    stuck.start(unstuck);
    stuck.input(accept("h1", at(99, 1)));
    stuck.input(result(unstuck, json!({"not": "a result"}), None));
    let relaunched = stuck.current(1);
    stuck.start(relaunched);
    stuck.input(finish_with_branch(relaunched, HEAD2));
    stuck.input(EventBody::PrUpdated(PrReadBack {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD2.into(),
    }));
    let mut closed = observation(HEAD2, None);
    closed.state = PrState::Closed;
    stuck.input(observed(closed));

    // An unstick that waits for a host while its red PR turns green.
    let (mut overtaken, first) = Sim::running();
    overtaken.input(finish_with_branch(first, HEAD));
    overtaken.input(pr_opened(7, HEAD));
    overtaken.input(observed(observation(HEAD, STOPPED)));
    overtaken.advance(Span::secs(30)).tick();
    overtaken.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
    overtaken.input(green(HEAD));

    // A finished attempt whose `Result` never comes (J106).
    let (mut undelivered, first) = Sim::running();
    undelivered.input(register_finished("h1-boot", first));
    undelivered.input(spool_acked(9));
    // A push to an armed PR, with auto-merge still on at GitHub (J125).
    let mut pushed = observation(HEAD2, Some(Conclusion::Success));
    pushed.auto_merge = true;
    overtaken.input(EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }));
    overtaken.input(observed(pushed));
    overtaken.input(took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD2.into(),
        reason: DisarmReason::HeadMoved,
    }));

    // An input the core refused (J124).
    undelivered.input(EventBody::InputRefused(InputRefused {
        input: "LimitError".into(),
        reason: "no attempt".into(),
    }));

    vec![rejected, limited, stuck, overtaken, undelivered]
}

/// Settings that GitHub refuses until an operator has them tried again.
fn refused_settings() -> Sim {
    let mut refused = Sim::new();
    refused.boot(config(None));
    refused.input(enrol_repo());
    refused.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::RepoSettings { repo: REPO.into() },
        refusals: 12,
        failing_s: 1_111,
        reason: "GitHub answered 404: Not Found".into(),
    }));
    refused.input(EventBody::EffectRetried(EffectRetried {
        reason: "the token has the scope now".into(),
    }));
    refused.input(settings_applied());
    refused
}

/// Three rows for a host with one slot. They run one after the other, by
/// priority, and each finishes without a branch. T-2, the last, first runs
/// into every counted death, is blocked, and is unstuck.
fn one_slot() -> Sim {
    let mut sim = Sim::ready();
    let mut registration = registration("h1", 16, &[]);
    registration.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(registration));
    for (id, priority) in [(1, Priority::P2), (2, Priority::P1), (3, Priority::P0)] {
        sim.input(add_task(id, priority));
    }
    let finish = worker_payload(&json!({"outcome": "finish"}));
    for id in [1, 3] {
        let at = sim.current(id);
        sim.start(at);
        sim.input(result(at, finish.clone(), None));
    }
    while sim.task_state(2) == TaskState::Running {
        let at = sim.current(2);
        sim.start(at);
        sim.input(result(at, json!({"not": "a result"}), None));
    }
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(2),
        reason: "the text is repaired".into(),
        surgery_id: None,
    }));
    let at = sim.current(2);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    sim.wait(Span::mins(6));
    let at = sim.current(2);
    sim.start(at);
    sim.input(result(at, finish, None));
    for id in [1, 2, 3] {
        assert_eq!(sim.task_state(id), TaskState::Done { finished_by: None });
    }
    sim
}

/// Lets `span` pass on a host that stays online, with a pass one
/// millisecond before its end and one at its end. So a deadline of `span`
/// decides otherwise in the log once it moves either way.
fn up_to(sim: &mut Sim, span: Span) {
    let end = sim.clock + span;
    let just_before = Timestamp(end.0 - 1);
    while sim.clock < just_before {
        sim.clock = (sim.clock + Span::mins(9)).min(just_before);
        sim.input(heartbeat("h1"));
    }
    sim.clock = end;
    sim.input(heartbeat("h1"));
}

/// One run per deadline that a tick can reach, each ending at it.
fn deadlines() -> Vec<Sim> {
    let mut silent = Sim::ready();
    for lease in [knobs::LEASE_TTL, knobs::HOST_LOST] {
        let end = T0 + lease;
        silent.clock = Timestamp(end.0 - 1);
        silent.tick();
        silent.clock = end;
        silent.tick();
    }

    let mut not_started = Sim::ready();
    not_started.input(add_task(1, Priority::P2));
    up_to(&mut not_started, knobs::START_DEADLINE);

    let (mut idle, _) = Sim::running();
    up_to(&mut idle, knobs::RUN_IDLE);

    let (mut endless, at) = Sim::running();
    let end = endless.clock + knobs::WALL_CAP_WORKER;
    let mut turn_no = 0;
    while endless.clock + Span::mins(18) < end {
        up_to(&mut endless, Span::mins(18));
        turn_no += 1;
        endless.input(turn(at, turn_no));
    }
    let rest = Span(end.0 - endless.clock.0);
    up_to(&mut endless, rest);

    let mut stale = Sim::ready_on_subscription();
    stale.input(sample(10, 10, T0));
    up_to(&mut stale, knobs::USAGE_FRESH);

    vec![silent, not_started, idle, endless, stale]
}

/// A row and a review whose host never starts them, up to the fifth missed
/// start (F5-J62). The row goes on, and the host starts the next review of the
/// head, 6 h later. The token of a third job comes after its start deadline.
fn missed_starts() -> Vec<Sim> {
    let mut row = Sim::ready();
    row.input(add_task(1, Priority::P2));
    let (mut review, job) = under_review();
    for attempt in 1..=5 {
        row.input(minted(at(13, attempt)));
        up_to(&mut row, knobs::START_DEADLINE);
        while review.state.attempt(at(job, attempt)).is_none() {
            up_to(&mut review, Span::mins(5));
        }
        review.input(minted(at(job, attempt)));
        up_to(&mut review, knobs::START_DEADLINE);
    }
    assert_eq!(row.current(1), at(13, 6));
    assert_eq!(review.state.jobs[&JobId(job)].state, JobState::Failed);
    up_to(&mut review, knobs::TASKLESS_RETRY);
    let (next, _) = active_review(&review, 7).unwrap();
    review.start(at(next, 1));
    assert_eq!(review.state.alerts, []);
    let (mut no_token, job) = under_review();
    up_to(&mut no_token, knobs::START_DEADLINE);
    no_token.input(minted(at(job, 1)));
    assert_eq!(no_token.state.alerts.len(), 1);
    no_token.start(at(job, 2));
    assert_eq!(no_token.state.alerts, []);
    // A row that waits for room and for its token, and is dropped.
    let mut dropped = Sim::ready();
    dropped.input(add_task(1, Priority::P2));
    dropped.input(register("h1", 2, &[]));
    up_to(&mut dropped, knobs::START_DEADLINE);
    let lacks_token = |a: &Alert| a.kind == AlertKind::EffectFailing;
    assert!(dropped.state.alerts.iter().any(lacks_token));
    dropped.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "nobody needs it".into(),
    }));
    dropped.input(minted(at(13, 1)));
    assert!(dropped.task_state(1).is_terminal());
    vec![row, review, no_token, dropped]
}

/// Kills that `h1` never answers (F5-J55). A worker whose `Death` comes
/// late, after its relaunch. One whose host registers again, first with the
/// run and then without it. And a review of a head that moved.
fn unanswered_kills() -> Vec<Sim> {
    // The clock of the deadline starts anew when the host misses its lease,
    // so these runs take the heartbeats of `wait` and not the steps of `up_to`.
    let (mut late, first) = Sim::running();
    late.wait(knobs::RUN_IDLE);
    late.wait(knobs::KILL_DEADLINE);
    late.wait(Span::mins(6));
    late.input(death(first, Cause::Unknown));

    let (mut registered, at) = Sim::running();
    registered.wait(knobs::RUN_IDLE);
    miss_the_lease(&mut registered);
    registered.wait(knobs::KILL_DEADLINE);
    registered.input(register("h1", 16, &[at]));
    registered.input(register("h1", 16, &[]));

    let mut review = Sim::ready_with(config_with_complex(None));
    let judged = reviewed_by_the_core(&mut review);
    review.input(observed(observation(HEAD2, None)));
    review.wait(knobs::KILL_DEADLINE);
    review.input(death(judged, Cause::Cancelled));

    // One heartbeat every 45 s: the host misses its lease every time, and
    // the deadline falls all the same.
    let (mut flapping, _) = Sim::running();
    flapping.wait(knobs::RUN_IDLE);
    for _ in 0..20 {
        flapping.advance(Span::secs(45));
        flapping.input(heartbeat("h1"));
    }
    flapping.input(register("h1", 16, &[]));

    // The relaunch finishes the task while the old run may live. The
    // worktrees are cleaned up when the host says that it is over.
    let (mut done, old) = Sim::running();
    done.wait(knobs::RUN_IDLE);
    done.wait(knobs::KILL_DEADLINE);
    done.wait(Span::mins(6));
    let relaunch = done.current(1);
    done.start(relaunch);
    let finish = worker_payload(&json!({"outcome": "finish"}));
    done.input(result(relaunch, finish, None));
    done.input(death(old, Cause::Unknown));

    let runs = vec![late, registered, review, flapping, done];
    for sim in &runs {
        let raised = sim.log.iter().filter(|event| {
            matches!(&event.body, EventBody::AlertRaised(a) if a.kind == AlertKind::KillUnanswered)
        });
        assert_eq!((raised.count(), sim.state.unanswered().count()), (1, 0));
    }
    runs
}

/// A `finish` that names no branch, on a task with a pull request. The
/// branch moved under the first one, which is refused. The next attempt
/// starts from the moved head and speaks for it, and that head is armed.
fn unnamed_heads() -> Sim {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id: None,
    }));
    let finish = |at, read| {
        let payload = worker_payload(&json!({"outcome": "finish"}));
        result(at, payload, Some(attestation("task/T-1", read)))
    };
    let moved = sim.current(1);
    sim.start_from(moved, HEAD);
    sim.input(finish(moved, HEAD2));
    let unmoved = sim.current(1);
    sim.start_from(unmoved, HEAD2);
    sim.input(finish(unmoved, HEAD2));
    let armed = sim.input(green(HEAD2));
    assert!(matches!(armed[..], [EventBody::LanderArmRequested(_), ..]));
    sim
}

/// A `finish` that names no branch, on a task with no pull request, whose
/// branch moved under it. It is refused, and the next attempt starts from the
/// moved head and closes the task.
fn unnamed_head_without_a_pr() -> Sim {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let finish = |at| {
        let payload = worker_payload(&json!({"outcome": "finish"}));
        result(at, payload, Some(attestation("task/T-1", HEAD2)))
    };
    let moved = sim.current(1);
    sim.start_from(moved, HEAD);
    sim.input(finish(moved));
    let unmoved = sim.current(1);
    sim.start_from(unmoved, HEAD2);
    sim.input(finish(unmoved));
    sim.input(branch_read(unmoved, Some((HEAD2, false))));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim
}

/// A `finish` that names no branch, on a task whose earlier attempt pushed the
/// work. The core asks GitHub, across a restart, until it gives the question
/// up and refuses the result. The next attempt gets its answer, and the pull
/// request opens.
fn work_of_an_earlier_attempt() -> Sim {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let finish = worker_payload(&json!({"outcome": "finish"}));
    let first = sim.current(1);
    sim.start_from(first, HEAD);
    sim.input(unread(first, finish.clone()));
    for refusals in [0, 10] {
        sim.boot(config(None));
        sim.input(register("h1", 16, &[]));
        sim.input(EventBody::EffectFailed(EffectFailed {
            effect: Effect::ReadBranch {
                task_id: TaskId(1),
                at: first,
            },
            refusals,
            failing_s: 900,
            reason: "GitHub answered 404".into(),
        }));
    }
    let second = sim.current(1);
    assert_eq!(second.attempt, 2);
    sim.start_from(second, HEAD);
    sim.input(unread(second, finish));
    let opened = sim.input(branch_read(second, Some((HEAD, true))));
    assert!(names(&opened).contains(&"pr.open_requested"), "{opened:?}");
    sim
}

/// `h1` stays silent past its lease and comes back.
fn miss_the_lease(sim: &mut Sim) {
    sim.advance(Span::secs(40)).tick();
    sim.input(heartbeat("h1"));
}

/// Factories in which nothing runs, or a row lacks room, until the alert for
/// it: an empty one, one on a pool that stops and then goes stale, one under a
/// STOP, one with a run that takes the room for as long as it may, and one whose
/// host is too small and misses its lease.
fn standstills() -> Vec<Sim> {
    let mut empty = Sim::ready();
    up_to(&mut empty, knobs::IDLE_REASON_STALE);

    let mut no_usage = Sim::ready_on_subscription();
    no_usage.input(sample(95, 10, T0));
    no_usage.input(add_task(1, Priority::P2));
    up_to(&mut no_usage, Span::hours(5));
    up_to(&mut no_usage, knobs::IDLE_REASON_STALE);

    let mut stopped = Sim::ready();
    stopped.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(3),
        reason: "maintenance".into(),
    }));
    stopped.input(add_task(1, Priority::P2));
    up_to(&mut stopped, Span::hours(3));

    let mut no_room = Sim::ready();
    no_room.input(register("h1", 6, &[]));
    let first = no_room.start_task(1);
    no_room.input(tool_use(first, "toolu_1"));
    no_room.input(add_task(2, Priority::P2));
    let end = T0 + knobs::RESERVATION_WAIT_ALERT;
    let just_before = Timestamp(end.0 - 1);
    while no_room.clock < just_before {
        // Within the lease, or no host takes a launch while `h1` is suspect.
        no_room.clock = (no_room.clock + Span::secs(29)).min(just_before);
        no_room.input(heartbeat("h1"));
    }
    no_room.clock = end;
    no_room.input(heartbeat("h1"));
    miss_the_lease(&mut no_room);

    // The binding flips between room and a slot, and the reason stands.
    let mut no_host = Sim::ready();
    no_host.input(register("h1", 2, &[]));
    no_host.input(add_task(1, Priority::P2));
    up_to(&mut no_host, Span::hours(1));
    miss_the_lease(&mut no_host);
    up_to(&mut no_host, Span::hours(2));
    miss_the_lease(&mut no_host);

    let runs = vec![empty, no_usage, stopped, no_room, no_host];
    let standing =
        |sim: &Sim| -> Vec<AlertKind> { sim.state.alerts.iter().map(|a| a.kind).collect() };
    let alerts: Vec<Vec<AlertKind>> = runs.iter().map(standing).collect();
    assert_eq!(
        alerts,
        [
            vec![AlertKind::Idle],
            vec![AlertKind::UsageStale, AlertKind::Idle],
            vec![],
            vec![AlertKind::ReservationWait],
            vec![
                AlertKind::Unfittable,
                AlertKind::Idle,
                AlertKind::ReservationWait
            ],
        ]
    );
    runs
}

/// A P0 row runs at 89 % of its pool, the next one waits at 90 %, and a limit
/// signal that names no reset time holds the pool for the default time.
fn usage_limits() -> Sim {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(89, 10, T0));
    let first = sim.start_row(task(1, Priority::P0));
    sim.input(sample(90, 10, T0));
    sim.input(add_task(2, Priority::P0));
    assert_eq!(sim.task_state(2), queued(None));
    sim.input(sample(10, 10, T0));
    let second = sim.current(2);
    sim.start(second);
    sim.input(finish_with_branch(second, HEAD));
    sim.input(limit_error_resetting(first, None));
    sim.input(death(first, Cause::Usage));
    for _ in 0..4 {
        up_to(&mut sim, Span::mins(15));
        sim.input(sample(10, 10, sim.clock));
    }
    assert_eq!(sim.task_state(1), TaskState::Running);
    sim
}

/// GitHub shows PR `number` at `sha` with `ci` passing.
fn show(sim: &mut Sim, number: u64, sha: &str) -> Vec<EventBody> {
    let mut seen = observation(sha, Some(Conclusion::Success));
    seen.pr = number;
    sim.input(observed(seen))
}

/// The core reviews T-1's pull request 7. Returns its job.
fn under_review() -> (Sim, u64) {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    show(&mut sim, 7, HEAD);
    let (job, _) = active_review(&sim, 7).unwrap();
    (sim, job)
}

/// A review that its host rejects: once for its own reason, four times for
/// one that counts, and then five in a row after an accept. The next review of
/// the head starts 6 h after that.
fn rejects() -> Sim {
    let (mut sim, job) = under_review();
    let reject = |sim: &mut Sim, attempt, reason, wait| {
        sim.input(EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at: at(job, attempt),
            reason,
            detail: "no".into(),
        }));
        up_to(sim, wait);
    };
    // The job's id is the jitter of each wait of the schedule.
    let jitter = Span::secs(i64::try_from(job % 60).unwrap());
    let waits = [5, 15, 45, 120].map(|mins| Span::mins(mins) + jitter);
    reject(&mut sim, 1, RejectReason::Capacity, Span::secs(15));
    for (attempt, wait) in (2..).zip(waits) {
        reject(&mut sim, attempt, RejectReason::WorktreeFailed, wait);
    }
    sim.start(at(job, 6));
    sim.input(death(at(job, 6), Cause::Unknown));
    up_to(&mut sim, waits[0]);
    for (attempt, wait) in (7..).zip(waits) {
        reject(&mut sim, attempt, RejectReason::Other, wait);
    }
    reject(&mut sim, 11, RejectReason::Other, knobs::TASKLESS_RETRY);
    assert_eq!(sim.state.jobs[&JobId(job)].state, JobState::Failed);
    assert_ne!(active_review(&sim, 7), None);
    sim
}

/// A review job that dies once, waits for its backoff, gives one finding too
/// many and then a verdict. The review of another pull request has a text that
/// is too long, and then blocks it.
fn review() -> (Sim, u64) {
    let (mut sim, first) = under_review();
    sim.start(at(first, 1));
    sim.input(death(at(first, 1), Cause::Unknown));
    up_to(&mut sim, Span::mins(6));
    sim.start(at(first, 2));
    let verdict = |verdict: &str, findings: usize| {
        let finding = json!({"file": "a", "what": "b", "why": "c", "way_out": "d",
            "blocking": verdict == "block"});
        json!({
            "schema": "review/1",
            "kind": "review",
            "payload": {"verdict": verdict, "findings": vec![finding; findings], "summary": "s"},
            "brief_final": brief_final(),
        })
    };
    sim.input(result(at(first, 2), verdict("notes", 51), None));
    sim.start(at(first, 3));
    sim.input(result(at(first, 3), verdict("notes", 50), None));
    assert_eq!(sim.state.jobs[&JobId(first)].state, JobState::Succeeded);
    open_pr(&mut sim, 2, 8, HEAD2);
    let second = start_review(&mut sim, head(8, HEAD2)).job_id.0;
    let mut too_long = verdict("block", 1);
    too_long["payload"]["summary"] = json!("s".repeat(2_001));
    sim.input(result(at(second, 1), too_long, None));
    sim.start(at(second, 2));
    sim.input(result(at(second, 2), verdict("block", 1), None));
    assert_eq!(sim.state.judgments.len(), 2);
    (sim, first)
}

/// Reviews that end with their head or their pull request: before the token,
/// in a backoff, by a kill, by a reject after the order, with a lost host, and
/// in the queue. Each is of `HEAD`, which the worker pushed: the head that
/// comes between gets none.
fn obsolete_reviews() -> Sim {
    let (mut sim, first) = under_review();
    let next = |sim: &mut Sim| {
        show(sim, 7, HEAD);
        at(active_review(sim, 7).unwrap().0, 1)
    };
    let reject = |at| {
        EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at,
            reason: RejectReason::WorktreeFailed,
            detail: "no".into(),
        })
    };

    let no_token = at(first, 1);
    show(&mut sim, 7, HEAD2);

    let in_backoff = next(&mut sim);
    sim.input(reject(in_backoff));
    show(&mut sim, 7, HEAD2);

    let killed = next(&mut sim);
    sim.start(killed);
    show(&mut sim, 7, HEAD2);
    sim.input(death(killed, Cause::Cancelled));

    let rejected = next(&mut sim);
    sim.input(minted(rejected));
    show(&mut sim, 7, HEAD2);
    sim.input(reject(rejected));

    let lost = next(&mut sim);
    sim.start(lost);
    show(&mut sim, 7, HEAD2);
    miss_the_lease(&mut sim);
    up_to(&mut sim, Span::mins(10));
    sim.input(register("h1", 16, &[]));

    let end = sim.clock + Span::hours(1);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: end,
        reason: "maintenance".into(),
    }));
    let queued = next(&mut sim);
    assert_eq!(sim.state.attempt(queued), None);
    let mut closed = observation(HEAD, Some(Conclusion::Success));
    closed.state = PrState::Closed;
    sim.input(observed(closed));

    for at in [no_token, in_backoff, killed, rejected, lost, queued] {
        assert_eq!(sim.state.jobs[&at.job_id].state, JobState::Cancelled);
    }
    sim
}

/// Two reviews of one head run out of their budget three times each. A STOP
/// then holds the `unstick` of the row, and with it any review, until its end.
/// The new head gets its own review.
fn unjudged() -> Sim {
    let (mut sim, _) = under_review();
    for _ in 0..2 {
        let (job, _) = active_review(&sim, 7).unwrap();
        for attempt in 1..=3 {
            sim.start(at(job, attempt));
            sim.input(death(at(job, attempt), Cause::BudgetExceeded));
        }
        up_to(&mut sim, knobs::TASKLESS_RETRY);
    }
    assert_eq!(active_review(&sim, 7), None);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: sim.clock + Span::mins(8),
        reason: "maintenance".into(),
    }));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "split this".into(),
        surgery_id: None,
    }));
    up_to(&mut sim, Span::mins(8));
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, HEAD2));
    show(&mut sim, 7, HEAD2);
    assert_eq!(
        active_review(&sim, 7).map(|(_, subject)| subject),
        Some(head(7, HEAD2))
    );
    sim
}

/// After a `block`, the review of the next head leaves its finding out, then
/// loses it, and then repeats it.
fn answered_verdict() -> Sim {
    let (mut sim, first) = under_review();
    sim.start(at(first, 1));
    sim.input(verdict_of(at(first, 1), "block", &[true]));
    repair(&mut sim, HEAD2);
    show(&mut sim, 7, HEAD2);
    let (second, _) = active_review(&sim, 7).unwrap();
    let open = json!([{"finding": "V-1.1", "fixed": false, "why": "still there"}]);
    let answers = [
        (json!([]), None),
        (open.clone(), None),
        (open, Some("V-1.1")),
    ];
    for ((previous, repeats), attempt) in answers.into_iter().zip(1..) {
        let found = |repeats: Option<&str>| {
            json!({"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": true,
                "repeats": repeats})
        };
        let payload = json!({"verdict": "block", "findings": [found(repeats), found(Some("V-9.9"))],
            "previous": previous, "summary": "s"});
        sim.start(at(second, attempt));
        sim.input(result(at(second, attempt), review_result(&payload), None));
    }
    assert_eq!(sim.state.judgments.len(), 2);
    sim
}

/// A fixer leaves the head where it is, and its next attempt moves it.
fn fix_round() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let first = start_repair(&mut sim, fix_row(2));
    sim.input(fixer_pushed(first, "task/T-1", HEAD));
    let next = sim.current(2);
    sim.start(next);
    sim.input(fixer_pushed(next, "task/T-1", HEAD2));
    sim
}

/// The host of an assigned review registers with a daemon that cannot place
/// it, and then with one that can.
fn older_daemon() -> Sim {
    let (mut sim, job) = under_review();
    let mut older = registration("h1", 16, &[]);
    older.protocol.minor = 1;
    sim.input(EventBody::HostRegistered(older));
    assert_eq!(sim.state.attempt(at(job, 2)), None);
    sim.input(register("h1", 16, &[]));
    assert!(sim.state.attempt(at(job, 2)).is_some());
    sim
}

/// The review of a core without a `complex` tier waits until the core starts
/// with one.
fn no_reviewer() -> Sim {
    let mut sim = Sim::ready();
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    show(&mut sim, 7, HEAD);
    let (job, _) = active_review(&sim, 7).unwrap();
    assert_eq!(sim.state.attempt(at(job, 1)), None);
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    assert!(sim.state.attempt(at(job, 1)).is_some());
    sim
}

/// A pull request that is closed, opened again, linked again and armed.
fn relinked() -> Sim {
    let mut sim = Sim::ready();
    for state in [PrState::Closed, PrState::Open] {
        let worker = if sim.state.tasks.is_empty() {
            sim.start_task(1)
        } else {
            let worker = sim.current(1);
            sim.start(worker);
            worker
        };
        sim.input(finish_with_branch(worker, HEAD));
        sim.input(pr_opened(7, HEAD));
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        seen.state = state;
        sim.input(observed(seen));
    }
    assert_eq!(sim.state.landings.len(), 1);
    sim
}

/// A verdict that goes on its head and on two commits of the merge queue, the
/// second one after a landing STOP. Its first post fails for good and is tried
/// again. A pull request with the same head is blocked before that, so the
/// pass waits until that one has another head. At the end it is back.
fn posted_verdicts() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    open_pr(&mut sim, 2, 8, HEAD);
    let seen = |number: u64, sha: &str, commit: Option<&str>| {
        let mut seen = observation(sha, Some(Conclusion::Success));
        seen.pr = number;
        seen.checks.push(Check {
            name: "review".into(),
            ..check(Some(Conclusion::Success))
        });
        seen.queue_entry = commit.map(|commit| QueueEntry {
            state: "AWAITING_CHECKS".into(),
            enqueued_at: None,
            commit_sha: Some(commit.into()),
        });
        observed(seen)
    };
    judge(&mut sim, head(8, HEAD), "block", &[true]);
    judge(&mut sim, head(7, HEAD), "notes", &[false]);
    sim.input(seen(8, HEAD2, None));
    let (q1, q2) = ("a".repeat(40), "b".repeat(40));
    let status = |sha: &str| ReviewStatus {
        repo: REPO.into(),
        pr: 7,
        sha: sha.into(),
        head_sha: HEAD.into(),
        state: StatusState::Success,
        judgment_id: JudgmentId(2),
    };
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::PostStatus {
            pr: pr(7),
            sha: HEAD.into(),
            judgment_id: JudgmentId(2),
        },
        refusals: 12,
        failing_s: 1_111,
        reason: "GitHub answered 403: Forbidden".into(),
    }));
    sim.input(EventBody::EffectRetried(EffectRetried {
        reason: "the token has the scope now".into(),
    }));
    sim.input(EventBody::ReviewStatusPosted(status(HEAD)));
    sim.input(seen(7, HEAD, None));
    sim.input(EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }));
    sim.input(seen(7, HEAD, Some(&q1)));
    sim.input(EventBody::ReviewStatusPosted(status(&q1)));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: sim.clock + Span::mins(8),
        reason: "freeze".into(),
    }));
    sim.input(took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::LandingStop,
    }));
    sim.input(seen(7, HEAD, None));
    up_to(&mut sim, Span::mins(8));
    sim.input(armed(HEAD));
    sim.input(seen(7, HEAD, Some(&q2)));
    sim.input(seen(8, HEAD, None));
    let requested: Vec<(u64, &str)> = sim
        .log
        .iter()
        .filter_map(|event| {
            let EventBody::ReviewStatusRequested(status) = &event.body else {
                return None;
            };
            Some((status.pr, status.sha.as_str()))
        })
        .collect();
    assert_eq!(
        requested,
        [(8, HEAD), (7, HEAD), (7, &q1), (7, &q2), (8, HEAD)]
    );
    sim
}

/// A head that the core armed before its ruleset required `review`. It is
/// disarmed and passed, and somebody posts over the core's status. The next
/// head has a forged status and no verdict, and somebody merges it.
fn overruled_verdicts() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    sim.input(requiring(&["ci", "review"]));
    sim.input(took_out(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::Unreviewed,
    }));
    judge(&mut sim, head(7, HEAD), "pass", &[]);
    sim.input(posted(ReviewStatus {
        repo: REPO.into(),
        pr: 7,
        sha: HEAD.into(),
        head_sha: HEAD.into(),
        state: StatusState::Success,
        judgment_id: JudgmentId(1),
    }));
    let shows = |sim: &mut Sim, sha: &str, review, state| {
        up_to(sim, Span::mins(1));
        let mut seen = seen(7, sha);
        seen.checks[1].conclusion = Some(review);
        seen.state = state;
        seen.observed_at = sim.clock;
        sim.input(observed(seen));
        let alerts = sim.state.alerts.iter();
        alerts
            .filter(|alert| alert.kind == AlertKind::ReviewMismatch)
            .count()
    };
    let raised = [
        shows(&mut sim, HEAD, Conclusion::Failure, PrState::Open),
        shows(&mut sim, HEAD, Conclusion::Success, PrState::Open),
        shows(&mut sim, HEAD2, Conclusion::Success, PrState::Open),
        shows(&mut sim, HEAD2, Conclusion::Success, PrState::Merged),
    ];
    assert_eq!(raised, [1, 0, 0, 1]);
    sim
}

/// Rows that wait for a dep, for a decision, for the end of a STOP and for
/// room on the host.
fn holds() -> Sim {
    let mut sim = Sim::ready();
    sim.input(register("h1", 6, &[]));
    let first = sim.start_task(1);
    let mut dependent = task(2, Priority::P0);
    dependent.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(dependent));
    let mut undecided = task(3, Priority::P0);
    undecided.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(undecided));
    sim.input(add_task(4, Priority::P1));
    let end = sim.clock + Span::mins(8);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: end,
        reason: "maintenance".into(),
    }));
    let finish = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(first, finish, None));
    up_to(&mut sim, Span::mins(8));
    let kinds: BTreeSet<String> = sim
        .log
        .iter()
        .filter_map(|event| {
            let EventBody::QueueHeld(held) = &event.body else {
                return None;
            };
            let binding = serde_json::to_value(&held.binding).unwrap();
            Some(binding["kind"].as_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(
        kinds,
        ["deps", "needs", "reservation", "stop"]
            .map(String::from)
            .into()
    );
    sim
}

/// Rows that wait for a file and for a place in their area. The pull request of
/// T-1 may change any file for so long that a person hears of it, then shows
/// that it changes the one of T-4, and merges.
fn shared_files() -> Sim {
    let mut sim = Sim::ready();
    let row = |n, file: &str| {
        let mut row = task(n, Priority::P2);
        row.footprint.files = vec![file.into()];
        row
    };
    let first = sim.start_row(row(1, "src/**"));
    sim.start_row(row(2, "src/a.rs"));
    sim.input(EventBody::TaskCreated(row(3, "docs/x.md")));
    sim.input(finish_with_branch(first, HEAD));
    sim.input(EventBody::TaskCreated(row(4, "src/b.rs")));
    sim.input(pr_opened(7, HEAD));
    up_to(&mut sim, Span::mins(15));
    let late = [AlertKind::PrFilesUnknown];
    assert!(sim.state.alerts.iter().map(|alert| alert.kind).eq(late));
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.changed_files = Some(vec!["src/b.rs".into()]);
    sim.input(observed(seen.clone()));
    assert_eq!(sim.state.alerts, []);
    seen.state = PrState::Merged;
    sim.input(observed(seen));
    let of_row = |n| {
        let of = Waiter::Task { task_id: TaskId(n) };
        let bodies = sim.log.iter().map(|event| &event.body);
        let bindings = bodies.filter_map(|body| {
            let EventBody::QueueHeld(held) = body else {
                return None;
            };
            (held.subject == of).then(|| {
                held.binding
                    .words(&sim.state, |time| format!("{} ms", time.0))
            })
        });
        bindings.collect::<Vec<_>>()
    };
    let unknown = "waits until GitHub shows which files the pull request of T-1 changes";
    let full = "waits for a place in the area core: T-1, T-2 are running, and the cap is 2";
    assert_eq!(of_row(3), [full, unknown, full]);
    // T-3 takes the place of T-1.
    assert_eq!(
        of_row(4),
        [
            unknown,
            "waits for T-1, which may change src/b.rs",
            "waits for a place in the area core: T-2, T-3 are running, and the cap is 2"
        ]
    );
    assert_eq!(sim.task_state(3), TaskState::Running);
    sim
}

/// STOPs on a host tag, an area and a class, on two hosts. T-1 runs on the
/// host with the tag and goes on. Its `unstick` waits, and so does T-4 for its
/// file. Each STOP ends by its time or by a clear.
fn scoped_stops() -> Sim {
    let mut sim = Sim::ready();
    sim.input(register("h1", 6, &[]));
    sim.input(enrol_host("h2"));
    let mut two = registration("h2", 32, &[]);
    two.tags.insert("gpu".into());
    sim.input(EventBody::HostRegistered(two));
    let row = |n, area: &str, file: &str, tag: Option<&str>| {
        let mut row = task(n, Priority::P2);
        row.footprint.area = area.into();
        row.footprint.files = vec![file.into()];
        row.required_tags.extend(tag.map(str::to_owned));
        row
    };
    let gpu = StopScope::HostTag("gpu".into());
    let ui = StopScope::Area("ui".into());
    let class = StopScope::TaskClass(TaskClass {
        area: "docs".into(),
        ..worker_class()
    });
    sim.input(EventBody::TaskCreated(row(1, "ui", "src/a.rs", None)));
    let first = sim.current(1);
    let end = sim.clock + Span::hours(3);
    for (scope, until) in [(&gpu, sim.clock + Span::mins(8)), (&ui, end), (&class, end)] {
        sim.input(EventBody::StopSet(StopSet {
            scope: scope.clone(),
            until,
            reason: "maintenance".into(),
        }));
    }
    sim.input(minted(first));
    sim.input(accept("h2", first));
    sim.input(started("h2", first));
    let mut done = finish_with_branch(first, HEAD);
    if let EventBody::ResultReceived(e) = &mut done {
        e.host_id = "h2".into();
    }
    sim.input(done);
    sim.input(pr_opened(7, HEAD));
    let mut red = observation(HEAD, STOPPED);
    red.changed_files = Some(vec!["src/a.rs".into()]);
    sim.input(observed(red));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed".into(),
        surgery_id: None,
    }));
    sim.input(EventBody::TaskCreated(row(2, "core", "src/b.rs", None)));
    sim.input(EventBody::TaskCreated(row(
        3,
        "core",
        "src/c.rs",
        Some("gpu"),
    )));
    sim.input(EventBody::TaskCreated(row(4, "core", "src/a.rs", None)));
    sim.input(EventBody::TaskCreated(row(5, "docs", "docs/x.md", None)));
    // Only `h1` is free, and it has room for one.
    assert_eq!(sim.state.attempt(sim.current(2)).unwrap().host_id.0, "h1");
    // `h2` is silent for less than its lease, so it can take T-3 at the end.
    up_to(&mut sim, Span::secs(460));
    sim.input(heartbeat("h2"));
    up_to(&mut sim, Span::secs(20));
    let holds = |sim: &Sim| {
        [1, 3, 4, 5].map(|n| {
            let hold = sim.state.tasks[&TaskId(n)].held.as_ref();
            hold.map(|hold| {
                hold.binding
                    .words(&sim.state, |time| format!("{} ms", time.0))
            })
        })
    };
    let until = |scope: &str| Some(format!("{scope} STOP until {} ms", end.0));
    let behind = Some("waits for T-1, which may change src/a.rs".to_owned());
    let docs = until("task-class=worker:docs:linux");
    assert_eq!(holds(&sim), [until("area=ui"), None, behind.clone(), docs]);
    sim.input(EventBody::StopCleared(StopCleared { scope: class }));
    assert_eq!(holds(&sim), [until("area=ui"), None, behind, None]);
    sim.input(EventBody::StopCleared(StopCleared { scope: ui }));
    assert_eq!(holds(&sim)[0], None);
    sim
}

/// Edges that move to a follow-up and to the original of a duplicate, one that
/// is removed, and a duplicate that is refused because it leads back.
fn edges() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    for n in 1..=4 {
        sim.start_row(without_area(n));
    }
    for (n, dep) in [(5, 1), (6, 2), (7, 3)] {
        let mut row = without_area(n);
        row.deps = vec![Edge::done(TaskId(dep))];
        sim.input(EventBody::TaskCreated(row));
    }
    let duplicate =
        |of: &str| json!({"outcome": "hold", "hold": {"reason": "duplicate", "of_task": of}});
    let decision = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    for (n, payload) in [
        (1, decision),
        (2, duplicate("T-4")),
        (3, duplicate("T-7")),
        (4, duplicate("T-2")),
    ] {
        sim.input(result(sim.current(n), worker_payload(&payload), None));
    }
    let causes: Vec<DepCause> = sim
        .log
        .iter()
        .filter_map(|event| {
            let EventBody::TaskDepChanged(change) = &event.body else {
                return None;
            };
            Some(change.cause)
        })
        .collect();
    assert_eq!(
        causes,
        [DepCause::FinishedBy, DepCause::Duplicate, DepCause::Cycle]
    );
    assert_eq!(sim.state.alerts, []);
    assert_eq!(sim.task_state(4), TaskState::Running);
    sim
}

/// T-2 ends as a duplicate of T-4 before that one is dropped, and T-3 after it.
fn lost_duplicates() -> Sim {
    let (mut sim, _) = Sim::running();
    sim.start_row(without_area(2));
    sim.start_row(without_area(3));
    let mut waits = without_area(4);
    waits.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(waits));
    let hold = json!({"reason": "duplicate", "of_task": "T-4"});
    let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
    sim.input(result(sim.current(2), payload.clone(), None));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(4),
        reason: "nobody needs it".into(),
    }));
    sim.input(result(sim.current(3), payload, None));
    let lost: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(lost, [AlertKind::DuplicatesDropped; 2]);
    sim
}

/// The ways out of a wait: a row dropped in its backoff, one dropped while it
/// is queued, one whose drop comes after its launch, and an edge to a dropped
/// row that is removed.
fn ways_out() -> Sim {
    let (mut sim, first) = Sim::running();
    let drop_task = |n| {
        EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(n),
            reason: "nobody needs it".into(),
        })
    };
    let row = |n, dep| {
        let mut row = task(n, Priority::P2);
        row.deps = vec![Edge::done(TaskId(dep))];
        EventBody::TaskCreated(row)
    };
    sim.input(row(2, 1));
    sim.input(row(3, 2));
    sim.input(death(first, Cause::Network));
    sim.input(drop_task(1));
    sim.input(drop_task(2));
    let lost: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(lost, [AlertKind::DepDropped]);
    sim.input(EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(3),
        dep: TaskId(2),
        to: vec![],
        cause: DepCause::Removed,
    }));
    sim.input(drop_task(3));
    let dropped = TaskState::Dropped {
        reason: DropReason::User,
    };
    assert_eq!(
        [1, 2, 3].map(|n| sim.task_state(n)),
        [dropped.clone(), dropped, TaskState::Running]
    );
    sim
}

/// A checkpoint, and the refused results whose texts replay recomputes
/// (F5-J35): of another kind, and of a branch without its `head_sha`.
fn refusals() -> Sim {
    let mut sim = Sim::ready();
    let of_kind = |kind: &str| {
        let mut payload = worker_payload(&json!({"outcome": "finish"}));
        payload["kind"] = json!(kind);
        payload
    };
    let no_sha = json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1"},
        "pr": {"title": "do the thing", "body_md": "done"}
    });
    let scenes = [
        (1, of_kind("fixer")),
        (1, worker_payload(&json!({"outcome": "checkpoint"}))),
        (1, worker_payload(&no_sha)),
        (1, worker_payload(&json!({"outcome": "finish"}))),
        (2, of_kind("review")),
        (2, worker_payload(&json!({"outcome": "finish"}))),
    ];
    for id in [1, 2] {
        sim.input(add_task(id, Priority::P2));
    }
    for (id, payload) in scenes {
        let at = sim.current(id);
        sim.start(at);
        sim.input(result(at, payload, None));
    }
    let reasons: Vec<&str> = sim
        .log
        .iter()
        .filter_map(|event| {
            let EventBody::ResultRefused(refused) = &event.body else {
                return None;
            };
            Some(refused.reason.as_str())
        })
        .collect();
    assert_eq!(
        reasons,
        [
            "unknown variant `fixer`, expected `worker`",
            "missing field `head_sha`",
            "unknown variant `review`, expected `worker`",
        ]
    );
    for id in [1, 2] {
        assert_eq!(sim.task_state(id), TaskState::Done { finished_by: None });
    }
    sim
}

/// The host keeps the directory of a finished review. Its next daemon is
/// asked again and removes it.
fn kept_directory() -> Sim {
    let (mut sim, first) = review();
    let of = CleanupOf::Job(JobId(first));
    let answer = |kept: Vec<KeptPath>| {
        EventBody::CleanupDone(CleanupDone {
            of,
            host_id: "h1".into(),
            removed: vec![],
            kept,
        })
    };
    sim.input(answer(vec![KeptPath {
        path: format!("/work/J-{first}/a2"),
        reason: "live process".into(),
    }]));
    let mut next_daemon = registration("h1", 16, &[]);
    next_daemon.boot_id = "h1-boot-2".into();
    sim.input(EventBody::HostRegistered(next_daemon));
    sim.input(answer(vec![]));
    let requested: Vec<CleanupOf> = sim
        .log
        .iter()
        .filter_map(|event| {
            let EventBody::CleanupRequested(request) = &event.body else {
                return None;
            };
            Some(request.of)
        })
        .collect();
    // One for each of the two reviews, and the first again.
    assert_eq!(requested.iter().filter(|asked| **asked == of).count(), 2);
    assert_eq!(requested.len(), 3);
    // The second review blocks its pull request, and a fix round starts for it.
    let repairs = |row: &state::Task| row.fix_of.is_some();
    assert_eq!(
        sim.state.tasks.values().filter(|row| repairs(row)).count(),
        1
    );
    assert_eq!(sim.state.alerts, []);
    sim
}

/// An arm that is requested and not read back when its PR is closed. Its
/// read-back comes late, and somebody opens the PR again with auto-merge on.
fn stale_arm() -> Sim {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(1),
        reason: "maintenance".into(),
    }));
    sim.input(green(HEAD));
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.state = PrState::Closed;
    sim.input(observed(seen.clone()));
    sim.input(armed(HEAD));
    seen.state = PrState::Open;
    seen.auto_merge = true;
    sim.input(observed(seen));
    let disarm = LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::NotArmed,
    };
    assert_eq!(sim.state.landings[0].disarm_requested, Some(disarm.clone()));
    sim.input(took_out(disarm));
    assert_eq!(sim.state.landings[0].state, LandingState::Refused);
    sim
}

/// A head that GitHub could merge and leaves out of its queue. Its third arm
/// raises the alert and the fourth comes half an hour later, with a landing
/// STOP between off and on that ends the alert for a while. Then a rule holds
/// the head, a check that starts leaves that alert as it is, and `unstick`
/// starts a worker for a new head.
fn left_out_heads() -> Sim {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    let show = |sim: &mut Sim, says: MergeState| {
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        seen.auto_merge = sim.state.landings[0].is_armed();
        seen.merge_state = says;
        seen.observed_at = sim.clock;
        sim.input(observed(seen));
    };
    let disarmed = || {
        took_out(LanderDisarm {
            pr: pr(7),
            head_sha: HEAD.into(),
            reason: DisarmReason::NotQueued,
        })
    };
    show(&mut sim, MergeState::Unknown);
    for wait in [Span::mins(2), Span::mins(2), Span::mins(2), Span::mins(30)] {
        sim.input(armed(HEAD));
        show(&mut sim, MergeState::Clean);
        sim.wait(wait);
        show(&mut sim, MergeState::Clean);
        if wait == Span::mins(30) {
            sim.input(EventBody::StopSet(StopSet {
                scope: StopScope::Landing,
                until: T0 + Span::hours(9),
                reason: "release freeze".into(),
            }));
        }
        sim.input(disarmed());
    }
    assert_eq!(sim.state.landings[0].unqueued_arms, 4);
    assert_eq!(sim.state.alerts, []);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    sim.input(armed(HEAD));
    show(&mut sim, MergeState::Blocked);
    let after_arms = sim.state.alerts.clone();
    sim.wait(Span::mins(15));
    show(&mut sim, MergeState::Blocked);
    assert_eq!(after_arms[0].kind, AlertKind::PrNotQueued);
    assert_eq!(sim.state.alerts[0].kind, AlertKind::PrNotQueued);
    assert_ne!(sim.state.alerts, after_arms);
    let held = sim.state.alerts.clone();
    let mut scanning = observation(HEAD, Some(Conclusion::Success));
    scanning.auto_merge = true;
    scanning.merge_state = MergeState::Blocked;
    scanning.checks.push(Check {
        name: "CodeQL".into(),
        required: false,
        conclusion: None,
        run_id: None,
    });
    scanning.observed_at = sim.clock;
    sim.input(observed(scanning));
    assert_eq!(sim.state.alerts, held);
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "GitHub scans only a new head".into(),
        surgery_id: None,
    }));
    assert_eq!(sim.state.tasks[&TaskId(1)].jobs.len(), 2);
    assert_eq!(sim.state.alerts, []);
    sim
}

/// A draft that is made ready. A second one gets another head from an
/// `unstick`, which the poll shows only after the run. Then somebody pushes the
/// old head again, which that run did not attest. The next `unstick` starts a run for it, which dies once before the
/// head is armed. The queue holds the head when the status of its verdict fails
/// for good, and the row leaves `running` once more.
fn ended_refusals() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    pass(&mut sim, head(7, HEAD));
    let mut draft = seen(7, HEAD);
    draft.draft = true;
    sim.input(observed(draft.clone()));
    sim.input(observed(seen(7, HEAD)));
    sim.input(observed(draft));
    let unstick = || {
        EventBody::TaskUnstuck(TaskUnstuck {
            task_id: TaskId(1),
            reason: "nobody speaks for the head".into(),
            surgery_id: None,
        })
    };
    sim.input(unstick());
    let other = sim.current(1);
    sim.start_from(other, HEAD);
    sim.input(finish_with_branch(other, HEAD2));
    pass(&mut sim, head(7, HEAD2));
    sim.input(observed(seen(7, HEAD)));
    sim.input(unstick());
    let first = sim.current(1);
    sim.start_from(first, HEAD);
    sim.input(death(first, Cause::Network));
    up_to(&mut sim, Span::mins(6));
    let second = sim.current(1);
    sim.start_from(second, HEAD);
    sim.input(finish_with_branch(second, HEAD));
    sim.input(armed(HEAD));
    let mut queued = seen(7, HEAD);
    queued.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some("a".repeat(40)),
    });
    sim.input(observed(queued));
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::PostStatus {
            pr: pr(7),
            sha: HEAD.into(),
            judgment_id: JudgmentId(1),
        },
        refusals: 12,
        failing_s: 1_111,
        reason: "GitHub answered 403: Forbidden".into(),
    }));
    sim.input(unstick());
    let third = sim.current(1);
    sim.start_from(third, HEAD);
    sim.input(death(third, Cause::Network));
    let decided: Vec<String> = sim
        .log
        .iter()
        .filter_map(|event| {
            if let EventBody::LanderPrecheckRefused(refused) = &event.body {
                return Some(format!("{:?}", refused.rule));
            }
            let name = event.body.type_name();
            matches!(name, "lander.arm_requested" | "lander.disarm_requested").then(|| name.into())
        })
        .collect();
    let (arm, disarm) = ("lander.arm_requested", "lander.disarm_requested");
    assert_eq!(
        decided,
        [arm, "P6", arm, "P6", "P1", arm, "P1", "P4", arm, disarm]
    );
    sim
}

/// A draft that the core refused before its ruleset required `review`. It gets
/// its review when it is ready. Its arm is not read back when somebody closes
/// the pull request, and opens it again after the drop of the row.
fn dropped_after_a_refusal() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let mut draft = seen(7, HEAD);
    draft.draft = true;
    sim.input(observed(draft));
    sim.input(requiring(&["ci", "review"]));
    pass(&mut sim, head(7, HEAD));
    assert!(sim.state.landings[0].arm_requested);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    let mut closed = seen(7, HEAD);
    closed.state = PrState::Closed;
    sim.input(observed(closed));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "nobody needs it".into(),
    }));
    sim.input(observed(seen(7, HEAD)));
    assert!(sim.state.tasks[&TaskId(1)].state.is_terminal());
    assert!(!sim.state.landings[0].arm_requested);
    sim
}

/// A fix row starts on an armed pull request, which a person then merges or
/// closes while the row runs. The next fix row waits, and the owner goes on. A
/// source of the command line makes that row an input.
fn ended_fix_rows(state: PrState) -> Sim {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut conflicting = observation(HEAD, Some(Conclusion::Success));
    conflicting.mergeable = Mergeable::Conflicting;
    sim.input(observed(conflicting));
    let at = sim.current(2);
    sim.start(at);
    let mut row = fix_row(3);
    row.footprint.area.clear();
    sim.input(EventBody::TaskCreated(row));
    sim.input(observed(PrObserved {
        state,
        ..observation(HEAD, Some(Conclusion::Success))
    }));
    sim.input(death(at, Cause::Cancelled));
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: HEAD2.into(),
        workflow: "ci".into(),
        conclusion: Conclusion::Success,
        run_id: 5,
    }));
    assert!([2, 3].iter().all(|n| sim.task_state(*n).is_terminal()));
    sim
}

/// Under a STOP on its tag and over the pacing line a fix row launches and another
/// P0 row waits. Then the pool stops, and holds the relaunch of the fix row.
fn repaired_under_a_stop() -> Sim {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, sim.clock));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(sample(85, 10, sim.clock));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::HostTag("linux".into()),
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    sim.input(add_task(2, Priority::P0));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    let at = sim.current(3);
    sim.start(at);
    sim.input(sample(95, 10, sim.clock));
    sim.input(death(at, Cause::Network));
    sim.wait(Span::hours(1));
    let held = [2, 3].map(|n| {
        let hold = sim.state.tasks[&TaskId(n)].held.as_ref();
        hold.map(|hold| hold.binding.kind())
    });
    assert_eq!(held, [Some(BindingKind::Stop), Some(BindingKind::Usage)]);
    sim
}

/// The STOP holds the round of a red pull request, and then the relaunch of that
/// round. A person clears it in between. Under a hard one the row is made and
/// waits.
fn repairs_that_a_stop_holds(scope: &StopScope) -> Sim {
    let rows = if *scope == StopScope::Hard { 2 } else { 1 };
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    let set = |sim: &mut Sim| {
        sim.input(EventBody::StopSet(StopSet {
            scope: scope.clone(),
            until: sim.clock + Span::hours(1),
            reason: "too many repairs".into(),
        }));
    };
    set(&mut sim);
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    assert_eq!(
        (sim.state.tasks.len(), sim.state.live_attempts().count()),
        (rows, 0)
    );
    sim.input(EventBody::StopCleared(StopCleared {
        scope: scope.clone(),
    }));
    let at = sim.current(2);
    sim.start(at);
    set(&mut sim);
    sim.input(death(at, Cause::InvalidResult));
    let held = sim.state.tasks[&TaskId(2)].held.as_ref();
    assert_eq!(
        held.map(|hold| hold.binding.kind()),
        Some(BindingKind::Stop)
    );
    sim.wait(Span::hours(1));
    assert_eq!(sim.current(2).attempt, 2);
    sim
}

/// The three rounds of a pull request: for a block, for a conflict, and for a
/// failed check once `main` is green. The last one is blocked until a person
/// starts it again, and the head that it pushes is red as well. So an investigator
/// looks into it.
fn three_rounds() -> Sim {
    let on_main = |sim: &mut Sim, sha: &str, run_id, conclusion| {
        sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            head_sha: sha.into(),
            workflow: "ci".into(),
            conclusion,
            run_id,
        }));
    };
    let show = |sim: &mut Sim, sha: &str, change: fn(&mut PrObserved)| {
        let mut shown = seen(7, sha);
        shown.observed_at = sim.clock;
        change(&mut shown);
        sim.input(observed(shown));
    };
    let is_red: fn(&mut PrObserved) = |shown| {
        shown.checks[0].conclusion = Some(Conclusion::Failure);
    };
    let [head3, head4] = ["3", "4"].map(|digit| digit.repeat(40));
    let mut sim = landing_on(&["ci", "review"]);
    show(&mut sim, HEAD, |_| {});
    block(&mut sim, head(7, HEAD));
    repair(&mut sim, HEAD2);
    show(&mut sim, HEAD2, |shown| {
        shown.mergeable = Mergeable::Conflicting;
    });
    repair(&mut sim, &head3);
    on_main(&mut sim, "b1", 1, Conclusion::Failure);
    show(&mut sim, &head3, is_red);
    assert_eq!(sim.state.tasks.len(), 3);
    on_main(&mut sim, "b2", 2, Conclusion::Success);
    block_round(&mut sim);
    sim.input(unstick(4, "try again"));
    repair(&mut sim, &head4);
    show(&mut sim, &head4, is_red);
    let rounds = sim.state.tasks.values().filter(|row| row.fix_of.is_some());
    assert_eq!(rounds.count(), 4);
    assert_eq!(sim.state.alerts, []);
    sim
}

/// Both investigators of a pull request. The first one says that it carried its plan
/// out and did not, and then plans for a fixer. The second one leaves a head that is
/// red, or finds that the work needs a redesign. A decision asks how the work goes on,
/// and a drafter starts for it.
fn repaired_to_the_end(needs_redesign: bool) -> Sim {
    let mut sim = three_rounds();
    let mut heads = (5..).map(|n| format!("{n:040}"));
    let mut next_red_head = |sim: &mut Sim, pushes: &dyn Fn(&mut Sim, &str)| {
        let sha = heads.next().unwrap();
        pushes(sim, &sha);
        let mut shown = seen(7, &sha);
        shown.observed_at = sim.clock;
        shown.checks[0].conclusion = Some(Conclusion::Failure);
        sim.input(observed(shown));
        sha
    };
    let fourth = "4".repeat(40);
    red::investigated(&mut sim, &red::plan("self"), &fourth);
    red::investigated(&mut sim, &red::plan("fixer"), &fourth);
    for _ in 0..2 {
        next_red_head(&mut sim, &repair);
    }
    let last = next_red_head(&mut sim, &repair);
    if needs_redesign {
        red::investigated(&mut sim, &red::redesign(), &last);
    } else {
        next_red_head(&mut sim, &|sim, sha| {
            red::investigated(sim, &red::plan("self"), sha);
        });
    }
    let rounds = sim.state.tasks.values().filter(|row| row.fix_of.is_some());
    assert_eq!(rounds.count(), 8);
    let reason = BlockedReason::Redesign;
    assert_eq!(sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(sim.state.decisions.len(), 1);
    assert_eq!(sim.state.alerts, []);
    sim
}

/// A decision asks how the work of T-1 goes on, and T-6 waits for T-1. A person pushes to
/// the pull request that the answer closes. The first row of the option dies as T-1 did.
/// The user takes that second question, and drops the row.
fn redesigned() -> Sim {
    let mut sim = three_rounds();
    sim.defaults_apply = knobs::DEFAULTS_APPLY;
    let waits = TaskCreated {
        deps: vec![Edge::done(TaskId(1))],
        ..without_area(6)
    };
    sim.input(EventBody::TaskCreated(waits));
    let fourth = "4".repeat(40);
    red::investigated(&mut sim, &red::redesign(), &fourth);
    let rows = [row_of("r1", &[]), row_of("r2", &["r1"])];
    let options = ["A", "B"].map(|id| full_option(id, "easy", &rows));
    let entry = json!({"entry": entry_of(&options)});
    draft(&mut sim, "D-1", 1, &entry);
    let pushed = "9".repeat(40);
    let mut shown = seen(7, &pushed);
    shown.observed_at = sim.clock;
    sim.input(observed(shown));
    sim.input(answered("D-1", 1, "A", Person::Driver));
    sim.input(EventBody::PrClosed(PrClosed {
        close: PrClose {
            task_id: TaskId(1),
            repo: REPO.into(),
            number: 7,
            head_sha: pushed,
            reason: CloseReason::FinishedBy,
        },
        merge_commit_sha: None,
    }));
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::PrPushed]);
    reach_the_cap(&mut sim, 7);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, sim.current(7).job_id.0, 0);
    sim.input(result(at, verdict, None));
    draft(&mut sim, "D-2", 1, &entry);
    let marked = marked("D-2", "it sets the direction", Person::User);
    sim.input(EventBody::DecisionMarkedFundamental(marked));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(7),
        reason: "not now".into(),
    }));
    assert_eq!(
        sim.state.decisions[&"D-2".into()].state,
        DecisionState::Open
    );
    sim
}

/// A person merges the pull request of a task that waits for its redesign, or drops the
/// task. So nobody needs the answer.
fn redesign_that_nobody_needs(is_merged: bool) -> Sim {
    let mut sim = three_rounds();
    sim.defaults_apply = knobs::DEFAULTS_APPLY;
    let fourth = "4".repeat(40);
    red::investigated(&mut sim, &red::redesign(), &fourth);
    let options = ["A", "B"].map(|id| full_option(id, "easy", &[row_of("r1", &[])]));
    draft(&mut sim, "D-1", 1, &json!({"entry": entry_of(&options)}));
    sim.input(if is_merged {
        let mut shown = seen(7, &fourth);
        shown.observed_at = sim.clock;
        shown.state = PrState::Merged;
        observed(shown)
    } else {
        EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "not now".into(),
        })
    });
    assert!(sim.state.decisions[&"D-1".into()].is_closed());
    sim
}

/// A person pushes while the investigator works, and the run says that the work needs a
/// redesign. The head of the person is green, and does not land.
fn pushed_beside_an_investigator() -> Sim {
    let mut sim = three_rounds();
    let sha = "9".repeat(40);
    red::investigated(&mut sim, &red::redesign(), &sha);
    let mut shown = seen(7, &sha);
    shown.observed_at = sim.clock;
    sim.input(observed(shown));
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::PrRefused]);
    sim
}

/// The runs of T-1 die until it is at its cap. Its investigator puts all deaths
/// down to the infrastructure, twice, and the third time a person has to look.
fn looked_into() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.start_task(1);
    reach_the_cap(&mut sim, 1);
    for _ in 0..2 {
        let at = start_investigator(&mut sim);
        sim.input(result(at, finding(&[], "I saw nothing"), None));
        let at = start_investigator(&mut sim);
        let answer = death_verdict(&sim, 13, 3);
        sim.input(result(at, answer, None));
        while sim.task_state(1) != TaskState::Running {
            sim.wait(Span::mins(1));
        }
        reach_the_cap(&mut sim, 1);
    }
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::RelaunchCap]);
    sim
}

/// Nobody finds out why the runs of T-1 die. A person starts it again, and does not wait
/// for the second investigator. The third one fails too.
fn looked_into_in_vain() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.start_task(1);
    reach_the_cap(&mut sim, 1);
    fail_investigator(&mut sim);
    sim.input(unstick(1, "smaller steps"));
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    sim.input(unstick(1, "again"));
    sim.input(death(at, Cause::Cancelled));
    reach_the_cap(&mut sim, 1);
    fail_investigator(&mut sim);
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::SubjectJobFailed]);
    sim
}

/// A person drops a round that pushed a head. The next red head gets no round,
/// and he merges the pull request.
fn dropped_round() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let red = |sha| observed(observation(sha, Some(Conclusion::Failure)));
    sim.input(red(HEAD));
    repair(&mut sim, HEAD2);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "I repair it".into(),
    }));
    sim.input(red(HEAD2));
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::PrRed]);
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        ..observation(HEAD2, Some(Conclusion::Failure))
    }));
    assert_eq!(sim.state.tasks.len(), 2);
    assert!([1, 2].iter().all(|n| sim.task_state(*n).is_terminal()));
    sim
}

/// Somebody merges the pull request into another branch. An `unstick` brings a
/// new one, or a drop ends the row (F6-J186).
fn merged_elsewhere(brings_a_new_one: bool) -> Sim {
    let mut sim = landing_on(&["ci"]);
    let merged = |number, base: &str| {
        observed(PrObserved {
            base: base.into(),
            state: PrState::Merged,
            ..seen(number, HEAD)
        })
    };
    sim.input(merged(7, "release"));
    if brings_a_new_one {
        sim.input(unstick(1, "main needs it"));
        let at = sim.current(1);
        sim.start(at);
        sim.input(finish_with_branch(at, HEAD));
        sim.input(pr_opened(8, HEAD));
        sim.input(merged(8, "main"));
    } else {
        sim.input(EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "it belongs there".into(),
        }));
    }
    assert!(sim.task_state(1).is_terminal());
    assert_eq!(sim.state.alerts, []);
    sim
}

/// The merge into another branch shows once the next pull request is open. That
/// one is merged there too, and GitHub deletes the branch. A run finds nothing to
/// do, first without the work on the integration branch, and then with it.
fn merged_elsewhere_twice() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let merged = |number| {
        observed(PrObserved {
            base: "release".into(),
            state: PrState::Merged,
            ..seen(number, HEAD)
        })
    };
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "ci is red"));
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(8, HEAD));
    sim.input(merged(7));
    sim.input(merged(8));
    sim.input(unstick(1, "main needs it"));
    for lacks_merged in [true, false] {
        let at = sim.current(1);
        sim.start(at);
        let payload = worker_payload(&json!({"outcome": "finish"}));
        sim.input(result(at, payload, None));
        assert_eq!(sim.task_state(1), TaskState::Running);
        sim.input(EventBody::BranchRead(BranchRead {
            at,
            repo: REPO.into(),
            branch: "task/T-1".into(),
            head: None,
            lacks_merged,
        }));
    }
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim
}

/// T-1 is at its cap when somebody merges its pull request into another branch.
/// The investigator ends, and a person drops the task (F6-J186).
fn merged_elsewhere_at_the_cap() -> Sim {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "ci is red"));
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    sim.input(observed(PrObserved {
        base: "release".into(),
        state: PrState::Merged,
        ..seen(7, HEAD)
    }));
    sim.input(death(at, Cause::Cancelled));
    let alerts: Vec<AlertKind> = sim.state.alerts.iter().map(|alert| alert.kind).collect();
    assert_eq!(alerts, [AlertKind::PrMergedElsewhere]);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "it belongs there".into(),
    }));
    assert!(sim.task_state(1).is_terminal());
    sim
}

/// The head that the core armed is taken out of the queue for a run of its row
/// (F6-J187). A STOP takes the next one out while its check runs again (F6-J188).
fn taken_out_for_a_run() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let take_out = |sim: &mut Sim, head_sha: &str, reason| {
        let disarm = LanderDisarm {
            pr: pr(7),
            head_sha: head_sha.into(),
            reason,
        };
        assert_eq!(
            sim.state.landing(&pr(7)).unwrap().disarm_requested,
            Some(disarm.clone())
        );
        sim.input(took_out(disarm));
    };
    let stop = |scope| {
        EventBody::StopSet(StopSet {
            scope,
            until: T0 + Span::hours(9),
            reason: "maintenance".into(),
        })
    };
    sim.input(stop(StopScope::Repairs));
    sim.input(green(HEAD));
    sim.input(armed(HEAD));
    let mut conflict = seen(7, HEAD);
    conflict.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        enqueued_at: None,
        commit_sha: None,
    });
    conflict.mergeable = Mergeable::Conflicting;
    sim.input(observed(conflict));
    sim.input(unstick(1, "bring the branch in"));
    let at = sim.current(1);
    take_out(&mut sim, HEAD, DisarmReason::LiveAttempt);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD2));
    sim.input(pr_opened(7, HEAD2));
    sim.input(green(HEAD2));
    sim.input(armed(HEAD2));
    let runs_again = |auto_merge| {
        observed(PrObserved {
            auto_merge,
            ..observation(HEAD2, None)
        })
    };
    sim.input(runs_again(true));
    sim.input(stop(StopScope::Landing));
    take_out(&mut sim, HEAD2, DisarmReason::LandingStop);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    let record = sim.state.landing(&pr(7)).unwrap();
    assert_eq!(
        (record.state, record.arm_requested),
        (LandingState::Open, false)
    );
    sim
}

/// The ways in which an open pull request waited in silence: a head that has no
/// verdict and cannot land, one that GitHub shows after its run, and a green
/// one of a blocked row. A landing STOP then takes its arm back before the
/// read-back, and the queue shows an entry of it twice.
fn named_waits() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    let show = |sim: &mut Sim, sha: &str, change: fn(&mut PrObserved)| {
        let mut seen = observation(sha, Some(Conclusion::Success));
        seen.observed_at = sim.clock;
        change(&mut seen);
        sim.input(observed(seen));
    };
    let kinds = |sim: &Sim| -> Vec<AlertKind> { sim.state.alerts.iter().map(|a| a.kind).collect() };
    let unstick = |sim: &mut Sim| {
        sim.input(EventBody::TaskUnstuck(TaskUnstuck {
            task_id: TaskId(1),
            reason: "the head waits".into(),
            surgery_id: None,
        }));
        let at = sim.current(1);
        sim.start_from(at, HEAD);
        sim.wait(Span::mins(1));
        at
    };
    show(&mut sim, HEAD, |seen| seen.draft = true);
    assert_eq!(kinds(&sim), [AlertKind::PrRefused]);
    let pushes = unstick(&mut sim);
    sim.input(finish_with_branch(pushes, HEAD2));
    assert_eq!(kinds(&sim), []);
    sim.wait(Span::mins(10));
    assert_eq!(kinds(&sim), [AlertKind::PrRefused]);
    let holds = unstick(&mut sim);
    let hold = json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    });
    sim.input(result(holds, worker_payload(&hold), None));
    show(&mut sim, HEAD, |_| {});
    assert_eq!(kinds(&sim), [AlertKind::PrRefused]);
    let speaks = unstick(&mut sim);
    sim.input(finish_with_branch(speaks, HEAD));
    pass(&mut sim, head(7, HEAD));
    assert!(sim.state.landings[0].arm_requested);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "release freeze".into(),
    }));
    for _ in 0..2 {
        sim.wait(Span::secs(30));
        show(&mut sim, HEAD, |seen| {
            seen.queue_entry = Some(QueueEntry {
                state: "QUEUED".into(),
                enqueued_at: None,
                commit_sha: None,
            });
        });
        let disarm = sim.state.landings[0].disarm_requested.clone().unwrap();
        assert_eq!(disarm.reason, DisarmReason::NotArmed);
        sim.input(took_out(disarm));
    }
    sim.wait(Span::mins(2));
    show(&mut sim, HEAD, |_| {});
    assert_eq!(sim.state.landings[0].arm_ended, None);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    assert!(sim.state.landings[0].arm_requested);
    assert_eq!(kinds(&sim), []);
    sim
}

/// Two landing STOPs. The first takes an armed head out, gets a later end and
/// ends by itself. The second takes the head out of the queue and ends while
/// GitHub refuses that. GitHub shows the old entry twice more, before the next
/// arm and after it. Then the head merges.
fn stopped_landings() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let show = |sim: &mut Sim, change: fn(&mut PrObserved)| {
        sim.wait(Span::secs(20));
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        seen.observed_at = sim.clock;
        change(&mut seen);
        sim.input(observed(seen));
    };
    let stop = |sim: &mut Sim, span: Span| {
        sim.input(EventBody::StopSet(StopSet {
            scope: StopScope::Landing,
            until: sim.clock + span,
            reason: "release freeze".into(),
        }));
    };
    let take_out = |sim: &mut Sim, reason: DisarmReason| {
        let disarm = sim.state.landings[0].disarm_requested.clone().unwrap();
        assert_eq!(disarm.reason, reason);
        sim.input(took_out(disarm));
    };
    let queued = |seen: &mut PrObserved| {
        seen.queue_entry = Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: None,
            commit_sha: None,
        });
    };
    show(&mut sim, |_| {});
    sim.input(armed(HEAD));
    show(&mut sim, |seen| seen.auto_merge = true);
    stop(&mut sim, Span::mins(5));
    take_out(&mut sim, DisarmReason::LandingStop);
    stop(&mut sim, Span::mins(10));
    sim.wait(Span::mins(10));
    sim.input(armed(HEAD));
    show(&mut sim, queued);
    stop(&mut sim, Span::hours(1));
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::Disarm { pr: pr(7) },
        refusals: 0,
        failing_s: 121,
        reason: "GitHub answered 502".into(),
    }));
    assert_eq!(sim.state.alerts[0].kind, AlertKind::DisarmFailing);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    take_out(&mut sim, DisarmReason::LandingStop);
    show(&mut sim, queued);
    take_out(&mut sim, DisarmReason::NotArmed);
    show(&mut sim, |_| {});
    show(&mut sim, queued);
    sim.input(armed(HEAD));
    show(&mut sim, |_| {});
    assert_eq!(sim.state.landings[0].state, LandingState::Green);
    sim.input(armed(HEAD));
    show(&mut sim, |seen| {
        seen.state = PrState::Merged;
        seen.merge_commit_sha = Some(HEAD2.into());
    });
    assert!(sim.state.tasks[&TaskId(1)].state.is_terminal());
    assert_eq!(sim.state.alerts, []);
    sim
}

const HEAD3: &str = "3333333333333333333333333333333333333333";

/// No poll shows an entry here: GitHub names only its removal. A landing STOP
/// of some seconds took the first one out, which is no failure. An answer that
/// is older than the one before does not name it. The queue failed the second one,
/// and the third one of the same head, so a round makes a new head. A person takes
/// that one out, and `unstick` starts a worker for the next. The queue merges it,
/// and GitHub names the merge before it shows it.
fn removals_between_polls() -> Sim {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    let show = |sim: &mut Sim, head: &str, removal: Option<(&str, &str)>| {
        sim.wait(Span::mins(1));
        let mut seen = observation(head, Some(Conclusion::Success));
        seen.auto_merge = sim.state.landings[0].is_armed();
        seen.last_removal =
            removal.map_or(LastRemoval::Never, |(at, reason)| LastRemoval::Removed {
                at: at.into(),
                reason: reason.into(),
                failed: Vec::new(),
            });
        seen.observed_at = sim.clock;
        sim.input(observed(seen));
    };
    let own = Some(("10:00:00Z", "manual"));
    let failed = Some(("10:05:00Z", "failed_checks"));
    show(&mut sim, HEAD, None);
    sim.input(armed(HEAD));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "release freeze".into(),
    }));
    let disarm = sim.state.landings[0].disarm_requested.clone().unwrap();
    sim.input(took_out(disarm));
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    }));
    sim.input(armed(HEAD));
    show(&mut sim, HEAD, own);
    show(&mut sim, HEAD, own);
    show(&mut sim, HEAD, None);
    show(&mut sim, HEAD, own);
    assert_eq!(sim.state.landings[0].state, LandingState::Armed);
    show(&mut sim, HEAD, failed);
    assert_eq!(sim.state.landings[0].removals.rearmed, ["failed_checks"]);
    sim.input(armed(HEAD));
    let failed = Some(("10:10:00Z", "failed_checks"));
    show(&mut sim, HEAD, failed);
    assert_eq!(sim.state.landings[0].state, LandingState::QueueFailed);
    assert!(common::fix_round(&sim).is_some());
    let disarm = sim.state.landings[0].disarm_requested.clone().unwrap();
    sim.input(found_none(disarm));
    repair(&mut sim, HEAD2);
    let person = Some(("10:20:00Z", "manual"));
    show(&mut sim, HEAD2, failed);
    sim.input(armed(HEAD2));
    show(&mut sim, HEAD2, failed);
    show(&mut sim, HEAD2, person);
    assert_eq!(sim.state.alerts[0].kind, AlertKind::PrQueueFailed);
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "it lacks a test".into(),
        surgery_id: None,
    }));
    let worker = sim.current(1);
    sim.start_from(worker, HEAD2);
    sim.input(finish_with_branch(worker, HEAD3));
    show(&mut sim, HEAD3, person);
    assert_eq!(sim.state.alerts, []);
    sim.input(armed(HEAD3));
    show(&mut sim, HEAD3, Some(("10:30:00Z", "merged")));
    assert_eq!(sim.state.landings[0].state, LandingState::Queued);
    sim
}

/// The pace of both windows. At the line T-1 waits and the P0 row T-2 runs. In
/// slow mode the runs of T-1 and T-3 are the two starts, T-4 waits, and so does
/// the `unstick` of T-1. The start that a daemon rejects makes room for T-4.
/// Then the week holds T-5 over a restart of the core until its line is over
/// the use, and a window with no known reset holds T-6.
fn paced() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(Some(POOL)));
    let show = |sim: &mut Sim, five: u32, seven: u32, week_left: Option<Span>| {
        let mut body = sample(five, seven, sim.clock);
        if let EventBody::UsageSampled(sampled) = &mut body {
            sampled.five_h.resets_at = Some(T0 + Span::hours(3));
            sampled.seven_d.resets_at = week_left.map(|left| T0 + left);
        }
        sim.input(body);
    };
    let row = |n, priority| {
        let mut row = without_area(n);
        row.priority = priority;
        EventBody::TaskCreated(row)
    };
    let binding = |sim: &Sim, n| {
        let held = sim.state.tasks[&TaskId(n)].held.as_ref()?;
        let Binding::Pace { hold, .. } = held.binding else {
            return None;
        };
        Some((hold.window, hold.mode))
    };
    let week = Some(Span::hours(84));
    show(&mut sim, 60, 10, week);
    sim.input(row(1, Priority::P2));
    sim.input(row(2, Priority::P0));
    assert_eq!(binding(&sim, 1), Some((PaceWindow::FiveH, PaceMode::Hold)));
    assert_eq!(sim.task_state(2), TaskState::Running);
    let fixer = sim.current(2);
    sim.start(fixer);
    sim.input(finish_with_branch(fixer, HEAD2));
    show(&mut sim, 50, 10, week);
    let first = sim.current(1);
    sim.start(first);
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(row(3, Priority::P2));
    sim.input(row(4, Priority::P2));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed".into(),
        surgery_id: None,
    }));
    let two_starts = Some((PaceWindow::FiveH, PaceMode::Slow));
    assert_eq!([1, 4].map(|n| binding(&sim, n)), [two_starts; 2]);
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: sim.current(3),
        reason: RejectReason::Capacity,
        detail: "no".into(),
    }));
    show(&mut sim, 50, 50, week);
    sim.input(row(5, Priority::P2));
    let of_the_week = Some((PaceWindow::SevenD, PaceMode::Hold));
    assert_eq!(binding(&sim, 5), of_the_week);
    sim.boot(config_with_complex(Some(POOL)));
    sim.input(register("h1", 32, &[]));
    assert_eq!(binding(&sim, 5), of_the_week);
    up_to(&mut sim, Span::mins(3));
    assert_ne!(binding(&sim, 5), of_the_week);
    show(&mut sim, 10, 50, None);
    sim.input(row(6, Priority::P2));
    assert_eq!(binding(&sim, 6), of_the_week);
    sim
}

/// A P0 row waits for a row that has begun and that the pace holds.
fn passes_the_pace() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(Some(POOL)));
    sim.input(sample(10, 10, T0));
    let first = sim.start_row(without_area(1));
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(sample(70, 10, T0));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "a check failed".into(),
        surgery_id: None,
    }));
    assert!(sim.state.tasks[&TaskId(1)].held.is_some());
    let mut urgent = without_area(2);
    urgent.priority = Priority::P0;
    urgent.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(urgent));
    let (_, attempt) = sim
        .state
        .current_attempt(&sim.state.tasks[&TaskId(1)])
        .unwrap();
    assert_eq!(attempt.reason, AttemptReason::Unstick);
    assert_eq!(sim.state.pools[&POOL.into()].paced_starts.len(), 1);
    sim
}

/// Five short runs make the area `core` small work, one of them with a
/// checkpoint. On one slot wait the review of T-5, a P1 row of another area and
/// a P3 row of `core`, and `core task set-priority` changes who goes first. The
/// review goes before that row, raised to P1, once a P0 row waits for T-5.
fn ordered() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(host));
    let finish = worker_payload(&json!({"outcome": "finish"}));
    for n in 1..=4 {
        let at = sim.start_task(n);
        sim.advance(Span::mins(1));
        sim.input(result(at, finish.clone(), None));
    }
    let first = sim.start_task(5);
    sim.advance(Span::mins(1));
    let checkpoint = worker_payload(&json!({"outcome": "checkpoint"}));
    sim.input(result(first, checkpoint, None));
    let second = sim.current(5);
    sim.start(second);
    sim.input(result(
        second,
        worker_payload(&json!({
            "outcome": "finish",
            "branch": {"name": "task/T-5", "head_sha": HEAD},
            "pr": {"title": "do the thing", "body_md": "done"}
        })),
        Some(attestation("task/T-5", HEAD)),
    ));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(5),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD.into(),
    }));
    let docs = |n, priority| {
        let mut row = task(n, priority);
        row.footprint = Footprint {
            files: vec!["docs/**".into()],
            area: "docs".into(),
        };
        EventBody::TaskCreated(row)
    };
    sim.input(docs(6, Priority::P2));
    let busy = sim.current(6);
    sim.start(busy);
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.changed_files = Some(vec!["src/lib.rs".into()]);
    sim.input(observed(seen));
    sim.input(docs(7, Priority::P1));
    sim.input(add_task(8, Priority::P3));
    let set = |task_id, from, to| {
        EventBody::TaskPriorityChanged(TaskPriorityChanged {
            task_id: TaskId(task_id),
            from,
            to,
        })
    };
    sim.input(set(5, Priority::P2, Priority::P3));
    sim.input(set(7, Priority::P1, Priority::P0));
    sim.input(result(busy, finish.clone(), None));
    assert_eq!(sim.task_state(7), TaskState::Running);
    let urgent = sim.current(7);
    sim.start(urgent);
    sim.input(set(8, Priority::P3, Priority::P1));
    let mut behind_the_pr = task(9, Priority::P0);
    behind_the_pr.footprint.files = vec!["src/lib.rs".into()];
    sim.input(EventBody::TaskCreated(behind_the_pr));
    sim.input(result(urgent, finish, None));
    let (review, _) = active_review(&sim, 7).unwrap();
    assert_eq!(
        sim.attempt_state(at(review, 1)),
        state::AttemptState::Assigned
    );
    assert_eq!(sim.task_state(8), queued(None));
    sim
}

/// Two surgeries for one fault, the end of the first, and that of their bug before a
/// run read of the second. The fault was a crash loop, which the second one names.
fn surgeries() -> Sim {
    let mut sim = Sim::ready();
    let failed_at = Timestamp(5);
    sim.input(EventBody::CoreCrashLooped(CoreCrashLooped {
        failed_at,
        core_version: "0.1.0".into(),
        exit_status: "70".into(),
        journal_tail: String::new(),
    }));
    for (n, same_as) in [(1, None), (2, Some(TaskId(1)))] {
        sim.input(EventBody::SurgeryOpened(SurgeryOpened {
            surgery_id: SurgeryId(n),
            reason: "nothing is launched".into(),
            tried: "core effect retry".into(),
            same_as,
            bug_task: TaskId(1),
            repo: REPO.into(),
            crash_loop: same_as.map(|_| failed_at),
            other_crash_loops: vec![],
            mode: SurgeryMode::Commands,
            repair: None,
        }));
    }
    let alerts = &sim.state.alerts;
    assert!(!alerts.iter().any(|a| a.kind == AlertKind::RepairUnrecorded));
    sim.input(EventBody::SurgeryClosed(SurgeryClosed {
        surgery_id: SurgeryId(1),
        outcome: SurgeryOutcome::Resolved,
        detail: "the host is new".into(),
    }));
    sim.input(death(sim.current(1), Cause::Network));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "known".into(),
    }));
    assert_eq!(sim.state.surgeries[&SurgeryId(2)].bug_task, TaskId(2));
    sim
}

/// The three commands of a surgery: `h2` takes over the run of T-1.
fn surgical() -> Sim {
    let (mut sim, run) = Sim::running();
    let surgery_id = SurgeryId(1);
    sim.input(EventBody::SurgeryOpened(SurgeryOpened {
        surgery_id,
        reason: "it hangs".into(),
        tried: "core effect retry".into(),
        same_as: Some(TaskId(1)),
        bug_task: TaskId(1),
        repo: REPO.into(),
        crash_loop: None,
        other_crash_loops: vec![],
        mode: SurgeryMode::Commands,
        repair: None,
    }));
    sim.input(EventBody::AttemptKillRequested(AttemptKillRequested {
        at: run,
        surgery_id,
        reason: "no turn".into(),
    }));
    sim.input(death(run, Cause::Unknown));
    let next = sim.current(1);
    sim.start(next);
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.input(EventBody::HostRevoked(HostRevoked {
        host_id: "h1".into(),
        surgery_id: Some(surgery_id),
        reason: "it breaks each run".into(),
    }));
    assert_ne!(sim.current(1), next);
    sim
}

/// T-1 waits for a run behind its red pull request 7, and somebody drops it.
fn dropped_with_its_pr() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let mut red = seen(7, HEAD);
    red.checks[0].conclusion = STOPPED;
    sim.input(observed(red));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "it is red".into(),
        surgery_id: None,
    }));
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(death(worker, Cause::Network));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "nobody needs it".into(),
    }));
    assert!(sim.state.landings[0].close_requested().is_some());
    sim
}

/// GitHub's answer to the close of T-1's pull request 7.
fn pr_closed(reason: CloseReason, merge: Option<&str>) -> EventBody {
    EventBody::PrClosed(PrClosed {
        close: PrClose {
            task_id: TaskId(1),
            repo: REPO.into(),
            number: 7,
            head_sha: HEAD.into(),
            reason,
        },
        merge_commit_sha: merge.map(Into::into),
    })
}

/// GitHub refuses the close until the core gives it up. Somebody closes the
/// pull request, and later opens it again.
fn closed_with_its_row() -> Sim {
    let mut sim = dropped_with_its_pr();
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::ClosePr {
            task_id: TaskId(1),
            pr: pr(7),
        },
        refusals: 12,
        failing_s: 1_100,
        reason: "GitHub answered 403: Must have write access".into(),
    }));
    let mut closed = seen(7, HEAD);
    closed.state = PrState::Closed;
    closed.observed_at = sim.clock;
    sim.input(observed(closed));
    sim.input(pr_closed(CloseReason::Dropped, None));
    sim.advance(Span::secs(30));
    let mut again = seen(7, HEAD);
    again.observed_at = sim.clock;
    sim.input(observed(again));
    // P4 refuses the head: its row has ended.
    assert_eq!(sim.state.landings[0].state, LandingState::Refused);
    assert_eq!(sim.state.landings[0].close_requested(), None);
    sim
}

/// The pull request merged before the core could close it.
fn merged_before_its_close() -> Sim {
    let mut sim = dropped_with_its_pr();
    sim.input(pr_closed(CloseReason::Dropped, Some("m7")));
    assert_eq!(sim.state.landings[0].state, LandingState::Merged);
    sim
}

/// The core still opens the pull request of a row that ends. The call that was
/// under way makes it, or finds the one of a person (F6-J140).
fn opened_after_its_row(made: bool) -> Sim {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at: first,
        },
        refusals: 12,
        failing_s: 1_100,
        reason: "GitHub answered 403: Must have write access".into(),
    }));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "decide first".into(),
        surgery_id: None,
    }));
    let second = sim.current(1);
    sim.start(second);
    sim.input(result(second, worker_payload(&undecided), None));
    assert!(sim.task_state(1).is_terminal());
    let answer = PrReadBack {
        task_id: TaskId(1),
        repo: REPO.into(),
        number: 7,
        head_sha: HEAD.into(),
    };
    sim.input(if made {
        EventBody::PrOpened(answer)
    } else {
        EventBody::PrUpdated(answer)
    });
    assert_eq!(sim.state.tasks[&TaskId(1)].prs.is_empty(), !made);
    sim
}

/// Issue 59: registrations without end, up to the deadline of the attempt, and
/// a brief that would be too long.
fn hostile_host() -> Sim {
    let mut sim = Sim::ready();
    let at = sim.start_row(without_area(1));
    let kind = AlertKind::HostReconnects;
    let raised = |sim: &Sim| sim.state.alerts.iter().any(|alert| alert.kind == kind);
    let op = BriefOp {
        op: BriefOpKind::Set,
        field: "next_step".into(),
        value: "x".repeat(knobs::BRIEF_MAX_BYTES).into(),
    };
    let refused = sim.input(EventBody::BriefUpdated(BriefUpdated {
        host_id: "h1".into(),
        at,
        brief_key: "T-1".into(),
        request_id: "req".into(),
        ops: vec![op],
        ts_host: sim.clock,
    }));
    assert!(matches!(refused[..], [EventBody::BriefUpdateRefused(_)]));
    for _ in 0..12 {
        sim.advance(Span::secs(1));
        sim.input(register("h1", 16, &[]));
    }
    assert!(raised(&sim));
    sim.input(heartbeat("h1"));
    assert!(!raised(&sim));
    sim
}

/// Budgets (§8.2). The first run of T-1 is told to hand over at its turn
/// budget and does. The second one is told at its token budget, goes on, and
/// is killed at the token ceiling.
fn handed_over() -> Sim {
    let mut sim = Sim::ready();
    let turn_with = |at, turn_no, context_tokens| {
        let mut body = turn(at, turn_no);
        if let EventBody::RuntimeTurn(turn) = &mut body {
            turn.context_tokens = context_tokens;
        }
        body
    };
    let delivered = |at| {
        EventBody::DirectiveDelivered(DirectiveDelivered {
            host_id: "h1".into(),
            at,
            channel: "stdin".into(),
        })
    };
    let first = sim.start_task(1);
    for turn_no in 1..=76 {
        sim.input(turn(first, turn_no));
    }
    sim.input(delivered(first));
    let checkpoint = worker_payload(&json!({"outcome": "checkpoint"}));
    sim.input(result(first, checkpoint, None));
    let second = sim.current(1);
    sim.start(second);
    for (turn_no, context_tokens) in [(1, 249_999), (2, 250_000), (3, 375_000)] {
        sim.input(turn_with(second, turn_no, context_tokens));
    }
    sim.input(death(second, Cause::BudgetExceeded));
    let told = sim.log.iter().filter_map(|event| {
        let EventBody::DirectiveIssued(told) = &event.body else {
            return None;
        };
        Some((told.at, told.at_turn, told.at_context_tokens))
    });
    assert_eq!(
        told.collect::<Vec<_>>(),
        [(first, 75, 1_150), (second, 2, 250_000)]
    );
    assert_eq!(sim.state.jobs[&first.job_id].counted_deaths, 1);
    sim
}

/// The commands on a decision and on a judgment that the core does not have. They
/// change nothing, and `State::admit` refuses them.
fn commands_on_no_decision() -> Sim {
    let mut sim = Sim::ready();
    for command in [
        answered("D-1", 1, "B", Person::Driver),
        withdrawn("D-1"),
        redraft("D-1"),
        EventBody::DecisionMarkedFundamental(marked("D-1", "x", Person::Driver)),
        EventBody::DecisionMarkedIrreversible(marked("D-1", "x", Person::User)),
        flagged(1, "x"),
    ] {
        assert!(sim.state.admit(&command).is_err());
        assert_eq!(sim.input(command), []);
    }
    sim
}

/// A core with a tier for drafters and judges, as `DEFAULTS_APPLY` has it, whose
/// T-1 asked `q1` and left T-2, which waits for the answer.
fn asked_by_a_worker() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.defaults_apply = knobs::DEFAULTS_APPLY;
    let at = sim.start_row(without_area(1));
    let rest = json!({
        "name": "the rest", "text": "Do the rest.", "needs": ["q1"],
        "footprint": {"files": [], "area": ""}, "required_tags": [],
    });
    let payload = json!({"outcome": "finish", "follow_ups": [rest]});
    sim.input(result(at, asking(&payload, &[asked("q1")]), None));
    sim
}

/// An entry that recommends A, which has a row.
fn entry_with_a_row(grade: &str) -> Value {
    json!({"entry": entry_of(&[
        full_option("A", grade, &[row_of("r1", &[])]),
        full_option("B", "easy", &[]),
    ])})
}

/// A question of a worker, its draft, the word of a judge on a `moderate` one, and
/// the option that applies by itself or is answered. T-2 runs with it and hands on.
fn asked_and_decided(grade: &str) -> Sim {
    let mut sim = asked_by_a_worker();
    draft(&mut sim, "D-1", 1, &entry_with_a_row(grade));
    if grade == "moderate" {
        judge_draft(&mut sim, "D-1", 1, &verdict("agree", "moderate"));
    }
    let ruled = |sim: &Sim| sim.state.decisions[&"D-1".into()].ruling.is_some();
    assert_eq!(ruled(&sim), knobs::DEFAULTS_APPLY);
    if !ruled(&sim) {
        sim.input(answered("D-1", 1, "A", Person::Driver));
    }
    let at = sim.current(2);
    sim.start(at);
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    sim.input(result(at, worker_payload(&undecided), None));
    let handed_on = &sim.state.tasks[&TaskId(4)];
    assert_eq!(handed_on.needs, ["D-1".into(), "D-2".into()]);
    assert_eq!(handed_on.rulings.len(), 1);
    sim
}

/// Two tasks ask the same. The drafter of the second question finds that out.
fn asked_twice() -> Sim {
    let mut sim = asked_by_a_worker();
    let at = sim.start_row(without_area(3));
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    sim.input(result(at, worker_payload(&undecided), None));
    draft(&mut sim, "D-2", 1, &json!({"duplicate_of": "D-1"}));
    assert_eq!(sim.state.tasks[&TaskId(4)].needs, ["D-1".into()]);
    sim
}

/// A result with a name that stands for nothing, and one with too many questions.
fn asked_in_vain() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut at = sim.start_row(without_area(1));
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "D-9"});
    sim.input(result(at, worker_payload(&undecided), None));
    let questions = ["a", "b", "c", "d", "e"].map(asked);
    for outcome in ["checkpoint", "checkpoint", "finish"] {
        at = sim.current(1);
        sim.start(at);
        sim.input(result(
            at,
            asking(&json!({"outcome": outcome}), &questions),
            None,
        ));
    }
    assert_eq!(sim.state.decisions.len(), 10);
    assert_eq!(sim.state.questions_left(&sim.state.tasks[&TaskId(1)]), 0);
    let alerts = sim.state.alerts.iter();
    let caps = alerts.filter(|alert| alert.kind == AlertKind::QuestionCap);
    assert_eq!(caps.count(), 1);
    sim
}

/// Four decisions that wait for a task first: the question named it, the user steered,
/// and the driver put two off. The tasks are done, dropped and handed on, and the last
/// one comes to wait for its own decision.
fn held_decisions() -> Sim {
    let mut config = config_with_complex(None);
    let frontier = config.tiers[&Tier::Complex].clone();
    config.tiers.insert(Tier::Frontier, frontier);
    let mut sim = Sim::ready_with(config);
    sim.defaults_apply = knobs::DEFAULTS_APPLY;
    let mut host = registration("h1", 400, &[]);
    host.resources.ram_mb = 1_000_000;
    host.runtimes = vec![runtime(true, 100)];
    sim.input(EventBody::HostRegistered(host));
    let at = sim.start_row(without_area(1));
    let builds = sim.start_row(without_area(2));
    let mut questions = ["a", "b", "c", "d"].map(asked);
    questions[0]["held_until"] = json!("T-2");
    let payload = json!({"outcome": "checkpoint"});
    sim.input(result(at, asking(&payload, &questions), None));
    for id in ["D-1", "D-2", "D-3", "D-4"] {
        draft(&mut sim, id, 1, &entry_with_a_row("fundamental"));
    }
    let steered = |by| {
        EventBody::DecisionSteered(DecisionSteered {
            decision_id: "D-2".into(),
            proposal: words("why not a database?"),
            by,
        })
    };
    let deferred = |id: &str, until| {
        EventBody::DecisionDeferred(DecisionDeferred {
            decision_id: id.into(),
            until: TaskId(until),
            by: Person::Driver,
        })
    };
    sim.input(steered(Person::User));
    // No host can take it, so it can be dropped at any time.
    sim.input(EventBody::TaskCreated(TaskCreated {
        required_tags: ["mars".to_owned()].into(),
        ..without_area(4)
    }));
    sim.input(deferred("D-3", 4));
    sim.input(deferred("D-4", 2));
    // The fold and the rules leave out what `State::admit` refuses.
    sim.input(steered(Person::Driver));
    let research = sim.current(3);
    sim.start(research);
    let findings = json!({"schema": "research/1", "kind": "research",
        "payload": {"findings": "A database takes a server."}, "brief_final": brief_final()});
    sim.input(result(research, findings, None));
    // What is left of T-2 needs D-4, and T-5 does that.
    let undecided = json!({"outcome": "finish-needs-decision", "needs_decision": "D-4"});
    sim.input(result(builds, worker_payload(&undecided), None));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(4),
        reason: "not needed".into(),
    }));
    let ends = ["D-1", "D-2", "D-3", "D-4"].map(|id| {
        let holds = &sim.state.decisions[&id.into()].holds;
        holds[0].released.as_ref().map(|it| it.outcome)
    });
    let [done, dropped, cycle] = [
        ReleaseOutcome::Done,
        ReleaseOutcome::Dropped,
        ReleaseOutcome::Cycle,
    ];
    assert_eq!(ends, [None, Some(done), Some(dropped), Some(cycle)]);
    let first = &sim.state.decisions[&"D-1".into()].state;
    assert_eq!(*first, DecisionState::Held { until: TaskId(5) });
    sim
}

fn every_run() -> Vec<Sim> {
    let mut runs = detours();
    runs.push(refused_settings());
    runs.extend([
        one_slot(),
        usage_limits(),
        rejects(),
        review().0,
        obsolete_reviews(),
        unjudged(),
        no_reviewer(),
        relinked(),
        kept_directory(),
        holds(),
        edges(),
        ways_out(),
        lost_duplicates(),
        refusals(),
        posted_verdicts(),
        surgeries(),
        surgical(),
    ]);
    runs.extend(deadlines());
    runs.extend(missed_starts());
    runs.extend(unanswered_kills());
    runs.extend([
        unnamed_heads(),
        unnamed_head_without_a_pr(),
        work_of_an_earlier_attempt(),
    ]);
    runs.extend(standstills());
    runs.push(lifecycle());
    runs.push(overruled_verdicts());
    runs.push(answered_verdict());
    runs.push(older_daemon());
    runs.push(stale_arm());
    runs.push(left_out_heads());
    runs.push(ended_refusals());
    runs.push(dropped_after_a_refusal());
    runs.push(named_waits());
    runs.push(stopped_landings());
    runs.push(removals_between_polls());
    runs.push(shared_files());
    runs.push(scoped_stops());
    runs.push(paced());
    runs.push(passes_the_pace());
    runs.push(ordered());
    runs.push(closed_with_its_row());
    runs.push(merged_before_its_close());
    runs.extend([true, false].map(opened_after_its_row));
    runs.push(hostile_host());
    runs.push(handed_over());
    runs.extend([PrState::Merged, PrState::Closed].map(ended_fix_rows));
    runs.push(repaired_under_a_stop());
    let scopes = [StopScope::Repairs, StopScope::Hard];
    runs.extend(scopes.iter().map(repairs_that_a_stop_holds));
    runs.push(fix_round());
    runs.push(commands_on_no_decision());
    runs.extend(["easy", "moderate"].map(asked_and_decided));
    runs.push(asked_twice());
    runs.push(asked_in_vain());
    runs.push(held_decisions());
    runs.push(three_rounds());
    runs.extend([true, false].map(repaired_to_the_end));
    runs.push(redesigned());
    runs.extend([true, false].map(redesign_that_nobody_needs));
    runs.push(pushed_beside_an_investigator());
    runs.push(dropped_round());
    runs.push(looked_into());
    runs.push(looked_into_in_vain());
    runs.extend([true, false].map(merged_elsewhere));
    runs.push(merged_elsewhere_twice());
    runs.push(merged_elsewhere_at_the_cap());
    runs.push(taken_out_for_a_run());
    runs
}

#[test]
fn replaying_a_log_recomputes_every_decision_and_rebuilds_the_state() {
    for sim in every_run() {
        sim.assert_replays();
        assert_eq!(fold(&sim.log), sim.state);
    }
}

/// A core of before F6-J183 stored the same answers of GitHub as version 5.
#[test]
fn a_log_with_the_answers_of_version_5_replays_as_it_did() {
    let sim = removals_between_polls();
    let mut removals = 0;
    let old: Vec<Event> = sim
        .log
        .iter()
        .map(|event| {
            let mut stored = serde_json::to_value(event).unwrap();
            let body = &mut stored["body"];
            if body["type"] == "gh.pr_observed" {
                assert_eq!(body["version"], 7);
                body["version"] = 5.into();
                let removed = body.pointer_mut("/payload/last_removal/removed");
                if let Some(removed) = removed.and_then(Value::as_object_mut) {
                    assert_eq!(removed.remove("failed"), Some(json!([])));
                    removals += 1;
                }
            }
            serde_json::from_value(stored).unwrap()
        })
        .collect();

    assert_eq!(removals, 10);
    assert_eq!(old, sim.log);
    assert_eq!(replay(&old), in_full(&old, &sim.state));
}

/// Every run of this file, as `RULES_VERSION` recorded it.
const RECORDED: &str = include_str!("fixtures/current-rules.jsonl");
const RECORD: &str = "cargo nextest run -p fc-domain --test replay --run-ignored only";

/// The recorded logs one after the other. Each starts with event 1.
fn recorded() -> Vec<Event> {
    RECORDED
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The versions of the rules that decided the recorded logs.
fn recorded_versions() -> BTreeSet<u32> {
    recorded()
        .iter()
        .filter_map(|event| {
            let EventBody::CoreBooted(booted) = &event.body else {
                return None;
            };
            Some(booted.rules_version)
        })
        .collect()
}

#[test]
fn the_rules_decide_what_their_version_recorded() {
    assert_eq!(
        recorded_versions(),
        BTreeSet::from([RULES_VERSION]),
        "RULES_VERSION changed: record its log with `{RECORD}`"
    );
    for log in recorded().chunk_by(|_, next| next.seq != 1) {
        let replayed = replay(log);
        if let Outcome::Failed(error) = &replayed.outcome {
            panic!("the rules changed, so raise RULES_VERSION: {error}");
        }
        assert_eq!(replayed, in_full(log, &fold(log)));
    }
}

#[test]
#[ignore = "writes a fixture: run it once after RULES_VERSION was raised"]
fn record_the_log_of_the_current_rules() {
    assert!(
        !recorded_versions().contains(&RULES_VERSION),
        "this version has its log: raise RULES_VERSION first"
    );
    let lines: Vec<String> = every_run()
        .iter()
        .flat_map(|sim| &sim.log)
        .map(|event| serde_json::to_string(event).unwrap())
        .collect();
    std::fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/current-rules.jsonl"
        ),
        format!("{}\n", lines.join("\n")),
    )
    .unwrap();
}

#[test]
fn a_tampered_decision_fails_the_replay_at_its_input() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let job_created_at = sim
        .log
        .iter()
        .position(|e| e.body.type_name() == "job.created")
        .unwrap();
    sim.log[job_created_at].body = job_created(13, 7);

    let error = replay_error(&sim.log).unwrap();

    assert_eq!(
        error.to_string(),
        "the decisions after input 12 diverge: \
         recorded [job.created, attempt.created, reservation.charged, task.state_changed, \
         job.assign_pending, token.mint_ordered], \
         recomputed [job.created, attempt.created, reservation.charged, task.state_changed, \
         job.assign_pending, token.mint_ordered]"
    );
    assert!(matches!(error, ReplayError::Diverged { input_seq: 12, .. }));
}

#[test]
fn a_decision_missing_from_the_log_fails_the_replay() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.log.pop();

    let error = replay_error(&sim.log).unwrap();

    assert!(
        matches!(error, ReplayError::Diverged { input_seq: 12, ref recorded, .. } if recorded.len() == 5)
    );
}

#[test]
fn a_gap_in_the_sequence_fails_the_replay() {
    let mut sim = Sim::ready();
    sim.log.remove(3);

    assert_eq!(
        replay_error(&sim.log).unwrap(),
        ReplayError::Gap {
            expected_seq: 4,
            found_seq: 5
        }
    );
}

/// One event of each type that no rule and no command records yet. The change
/// that brings the first one adds a run with it, and takes it out here.
fn not_recorded_yet() -> Vec<EventBody> {
    let mut bodies = vec![
        EventBody::MilestoneCreated(milestone(1, None)),
        milestone_done(1),
        EventBody::GoalCreated(goal(1, 1, &["it works"])),
        EventBody::GoalChanged(goal_changed(1)),
        goal_withdrawn(1),
    ];
    let is_shut = !knobs::DEFAULTS_APPLY;
    bodies.extend(is_shut.then(|| defaulted("D-1", 1, "A")));
    bodies
}

#[test]
fn every_event_type_of_the_catalogue_survives_json() {
    let runs = every_run();
    let events: Vec<&Event> = runs.iter().flat_map(|sim| &sim.log).collect();

    for event in &events {
        let json = serde_json::to_string(event).unwrap();
        assert_eq!(&&serde_json::from_str::<Event>(&json).unwrap(), event);
    }
    let mut reached: BTreeSet<&str> = events.iter().map(|e| e.body.type_name()).collect();
    for body in not_recorded_yet() {
        let json = serde_json::to_string(&body).unwrap();
        assert_eq!(serde_json::from_str::<EventBody>(&json).unwrap(), body);
        let name = body.type_name();
        assert!(reached.insert(name), "a run records {name} by now");
    }
    // Together they are every type, so none is serialised untested.
    let catalogue: BTreeSet<&str> = EventBody::CATALOGUE
        .iter()
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(reached, catalogue);
}

#[test]
fn the_state_survives_json_as_the_projection_stores_it() {
    for sim in every_run() {
        let json = serde_json::to_value(&sim.state).unwrap();
        assert_eq!(serde_json::from_value::<State>(json).unwrap(), sim.state);
    }
}

#[test]
fn an_event_is_stored_as_type_version_and_payload() {
    let body = EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(7),
        reason: "red PR".into(),
        surgery_id: None,
    });

    let json = serde_json::to_value(&body).unwrap();

    assert_eq!(
        json,
        json!({
            "type": "task.unstuck",
            "version": 1,
            "payload": {"task_id": "T-7", "reason": "red PR"}
        })
    );
    assert_eq!(body.kind(), Kind::Input);
}

#[test]
fn a_register_stored_before_it_could_name_finished_attempts_names_none() {
    let body = register("h1", 16, &[]);
    let mut stored = body.to_envelope();
    assert_eq!(stored.version, 2);
    stored.version = 1;
    stored.payload.as_object_mut().unwrap().remove("finished");

    assert_eq!(EventBody::from_envelope(stored).unwrap(), body);
}

#[test]
fn a_job_stream_sample_is_stored_with_its_source_and_attempt() {
    let mut body = sample(12, 3, T0);
    if let EventBody::UsageSampled(sampled) = &mut body {
        sampled.source = SampleSource::JobStream { at: at(13, 2) };
    }

    let payload = serde_json::to_value(&body).unwrap()["payload"].clone();

    assert_eq!(
        payload,
        json!({
            "host_id": "h1",
            "pool": "subscription:acct",
            "source": "job-stream",
            "job_id": "J-13",
            "attempt": 2,
            "five_h": {"used": 1200, "resets_at": 1_797_018_000_000_i64},
            "seven_d": {"used": 300, "resets_at": 1_797_360_000_000_i64},
            "sampled_at": 1_797_000_000_000_i64
        })
    );
}

#[test]
fn a_follow_up_row_is_a_decision_and_a_cli_row_is_an_input() {
    let mut follow_up = task(2, Priority::P2);
    follow_up.source = TaskSource::FollowUp { parent: TaskId(1) };

    assert_eq!(EventBody::TaskCreated(follow_up).kind(), Kind::Decision);
    assert_eq!(add_task(2, Priority::P2).kind(), Kind::Input);
}
