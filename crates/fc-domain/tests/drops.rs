//! Flow 4 §2: `core task drop` and `core task remove-dep`, the two ways out
//! for a row that waits for something that will never come.

mod common;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

const DROPPED: TaskState = TaskState::Dropped {
    reason: DropReason::User,
};
const CAPPED: TaskState = TaskState::Blocked {
    reason: BlockedReason::RelaunchCap,
};

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

fn remove_dep(row: u64, dep: u64) -> EventBody {
    EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(row),
        dep: TaskId(dep),
        to: vec![],
        cause: DepCause::Removed,
    })
}

fn dropped(n: u64, from: TaskState) -> EventBody {
    changed(n, from, DROPPED, TransitionCause::Dropped)
}

fn verdict(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

/// Records the command as the writer does: only when it is admitted.
fn give(sim: &mut Sim, command: EventBody) -> Vec<EventBody> {
    assert_eq!(verdict(sim, &command), "admitted");
    sim.input(command)
}

fn row_with(n: u64, edges: Vec<Edge>) -> EventBody {
    let mut row = task(n, Priority::P2);
    row.deps = edges;
    EventBody::TaskCreated(row)
}

fn waiting_for(n: u64, dep: u64) -> EventBody {
    row_with(n, vec![Edge::done(TaskId(dep))])
}

fn lost(row: u64, dep: u64) -> Alert {
    Alert {
        kind: AlertKind::DepDropped,
        subject: Subject::Task {
            task_id: TaskId(row),
        },
        detail: format!("T-{dep} ended, and no task does its work"),
    }
}

/// Puts row `n` in state `to`, for a state that no rule gives it here.
fn put(sim: &mut Sim, n: u64, to: TaskState) {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold));
}

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "try again".into(),
    })
}

/// PR 7 of T-1, observed in `state`.
fn seen(state: PrState) -> EventBody {
    let mut seen = observation(HEAD, Some(Conclusion::Failure));
    seen.state = state;
    observed(seen)
}

/// T-1 in a backoff with its red PR 7 still open: the run of an `unstick`
/// died.
fn queued_with_a_pr() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(seen(PrState::Open));
    sim.input(unstick());
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    sim
}

/// T-1 is running, T-2 waits for it and T-3 for T-2.
fn line() -> Sim {
    let (mut sim, _) = Sim::running();
    sim.input(waiting_for(2, 1));
    sim.input(waiting_for(3, 2));
    sim
}

#[test]
fn a_dropped_row_ends_and_the_row_behind_it_gets_the_alert() {
    let mut sim = line();

    let decisions = give(&mut sim, drop_task(2));

    assert_eq!(
        decisions,
        [dropped(2, queued(None)), EventBody::AlertRaised(lost(3, 2)),]
    );
    assert_eq!(sim.task_state(2), DROPPED);
    let row = &sim.state.tasks[&TaskId(2)];
    assert_eq!(row.drop.as_deref(), Some("nobody needs it"));
    assert_eq!(row.held, None);
    sim.assert_replays();
}

#[test]
fn a_row_without_the_lost_dep_launches_and_its_alert_ends() {
    let mut sim = line();
    give(&mut sim, drop_task(2));

    let decisions = give(&mut sim, remove_dep(3, 2));

    assert_eq!(sim.task_state(3), TaskState::Running);
    assert!(sim.state.tasks[&TaskId(3)].deps.is_empty());
    assert_eq!(decisions[0].type_name(), "job.created");
    assert_eq!(decisions.last(), Some(&EventBody::AlertCleared(lost(3, 2))));
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// The other work goes on, so the removed edge need not be a lost one.
#[test]
fn a_dep_on_a_task_that_still_runs_can_be_removed_and_the_others_stay() {
    let (mut sim, _) = Sim::running();
    sim.start_task(2);
    let edges = [1, 2].map(|n| Edge::done(TaskId(n)));
    sim.input(row_with(3, edges.into()));

    let decisions = give(&mut sim, remove_dep(3, 1));

    let waits = Binding::Deps {
        tasks: [TaskId(2)].into(),
    };
    assert_eq!(decisions, [row_held(3, waits)]);
    assert_eq!(sim.task_state(3), queued(None));
}

/// The dead run left an active job, a worktree and a token. Its reservation
/// is free since its death.
#[test]
fn a_row_dropped_in_its_backoff_leaves_no_job_and_no_worktree_behind() {
    let (mut sim, at) = Sim::running();
    sim.input(death(at, Cause::Network));
    let waiting = sim.task_state(1);

    let decisions = give(&mut sim, drop_task(1));

    let cleanup = EventBody::CleanupRequested(CleanupRequested {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        paths: vec!["/work/J-13/a1".into()],
    });
    assert_eq!(
        decisions,
        [
            dropped(1, waiting),
            job_finished(13, JobOutcome::Cancelled),
            cleanup,
        ]
    );
    assert_eq!(sim.state.reserved_on(&"h1".into()), Size::default());
    assert_eq!(
        sim.state.outbox(),
        [
            Intent::RevokeToken {
                at,
                fingerprint: "fp-J-13/1".into()
            },
            Intent::Cleanup {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec!["/work/J-13/a1".into()]
            },
        ]
    );
    let later = sim.wait(Span::hours(1));
    assert!(!later.iter().any(|d| d.type_name() == "attempt.created"));
    sim.assert_replays();
}

/// T-1 waits for room: `h1` got too small for it, and J-13/1 ended at its start
/// deadline. `token` is the one that it had.
fn queued_after_its_start_deadline(token: Option<EventBody>) -> Sim {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    if let Some(token) = token {
        sim.input(token);
    }
    sim.input(register("h1", 2, &[]));
    sim.wait(Span::mins(10));
    assert_eq!(sim.task_state(1), queued(None));
    sim
}

/// Its launch is still pending, and so is its token. No later pass may launch
/// it, and a token that comes late is revoked.
#[test]
fn a_row_that_lacks_a_token_is_dropped_with_the_alert_on_it() {
    let mut sim = queued_after_its_start_deadline(None);
    let no_token = Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Job { job_id: JobId(13) },
        detail: "no GitHub token 600 s after a launch; the last launch was not sent to a host"
            .into(),
    };
    let before = sim.state.alerts.clone();

    give(&mut sim, drop_task(1));
    let after = sim.state.alerts.clone();
    let on_token = sim.input(minted(at(13, 1)));
    sim.input(register("h1", 16, &[]));
    sim.wait(Span::mins(10));

    assert!(before.contains(&no_token), "{before:?}");
    assert_eq!(after, []);
    assert_eq!(on_token, [revoke_ordered(at(13, 1))]);
    assert_eq!(sim.task_state(1), DROPPED);
    assert_eq!(sim.current(1), at(13, 1));
    assert_eq!(sim.state.jobs[&JobId(13)].state, JobState::Cancelled);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// While the attempt that waits for its token lives, the drop is refused.
#[test]
fn a_row_whose_launch_waits_for_its_token_is_not_dropped() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));

    assert_eq!(
        verdict(&sim, &drop_task(1)),
        "T-1 has a live attempt: wait for the end of its run"
    );
}

/// The start that the host missed says something about the host, whatever
/// becomes of the row. The worktree that failed was about the row.
#[test]
fn the_drop_ends_the_alert_on_a_host_only_when_it_is_about_the_row() {
    let on_h1 = |kind, detail: &str| Alert {
        kind,
        subject: Subject::Host {
            host_id: "h1".into(),
        },
        detail: detail.into(),
    };
    let of_the_host = on_h1(
        AlertKind::StartDeadline,
        "J-13: an attempt was not started in 600 s",
    );
    let of_the_row = on_h1(AlertKind::HostRejected, "J-13/1: worktree-failed");
    let missed = queued_after_its_start_deadline(Some(minted(at(13, 1))));
    let mut rejected = Sim::ready();
    rejected.input(add_task(1, Priority::P2));
    rejected.input(minted(at(13, 1)));
    rejected.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: at(13, 1),
        reason: RejectReason::WorktreeFailed,
        detail: "why".into(),
    }));

    for (mut sim, alert, stays) in [(missed, of_the_host, true), (rejected, of_the_row, false)] {
        assert!(sim.state.alerts.contains(&alert));

        give(&mut sim, drop_task(1));

        assert_eq!(sim.task_state(1), DROPPED);
        assert_eq!(sim.state.alerts.contains(&alert), stays, "{alert:?}");
        sim.assert_replays();
    }
}

/// The host was lost with the run on it, and returns after the drop.
#[test]
fn a_run_that_outlives_the_drop_on_a_lost_host_gets_a_kill_and_its_cleanup_is_requested() {
    let (mut sim, at) = Sim::running();
    sim.advance(Span::secs(40)).tick();
    sim.advance(Span::mins(10)).tick();
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    give(&mut sim, drop_task(1));

    let on_return = sim.input(register("h1", 16, &[at]));

    let kill = Disposition {
        at,
        action: DispositionAction::Kill,
    };
    let answer = on_return.iter().find_map(|decision| {
        let EventBody::HostSessionOpened(opened) = decision else {
            return None;
        };
        Some(opened.dispositions.clone())
    });
    assert_eq!(answer, Some(vec![kill]));
    let cleanup = Intent::Cleanup {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        paths: vec!["/work/J-13/a1".into()],
    };
    assert!(sim.state.outbox().contains(&cleanup));
    assert_eq!(sim.task_state(1), DROPPED);
    // The daemon answers after the end of the run. Until then the core asks
    // each new session, also after a restart of its own.
    sim.input(death(at, Cause::CoreRestart));
    sim.boot(sim.state.config.clone());
    sim.input(register("h1", 16, &[]));
    assert!(sim.state.outbox().contains(&cleanup));
    sim.input(EventBody::CleanupDone(CleanupDone {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        removed: vec!["/work/J-13/a1".into()],
        kept: vec![],
    }));
    assert!(!sim.state.outbox().contains(&cleanup));
    sim.assert_replays();
}

/// Drops T-1 after the core gave up waiting for the end of its killed run
/// (F5-J55). Returns the run, which may still live on `h1`.
fn dropped_beside_its_run() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.wait(Span::mins(25));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    let waiting = sim.task_state(1);

    let decisions = give(&mut sim, drop_task(1));

    assert_eq!(
        decisions,
        [dropped(1, waiting), job_finished(13, JobOutcome::Cancelled)]
    );
    (sim, at)
}

/// The daemon would remove the directory under the run. So the core asks for
/// that once the host says that the run is over, and a push that comes with it
/// opens no pull request.
#[test]
fn a_run_that_may_outlive_the_drop_keeps_its_directory_and_its_push_opens_nothing() {
    let cleanup = EventBody::CleanupRequested(CleanupRequested {
        of: CleanupOf::Task(TaskId(1)),
        host_id: "h1".into(),
        paths: vec!["/work/J-13/a1".into()],
    });
    let ends: [fn(AttemptRef) -> EventBody; 2] = [
        |at| death(at, Cause::Cancelled),
        |at| finish_with_branch(at, HEAD),
    ];
    for end in ends {
        let (mut sim, at) = dropped_beside_its_run();
        assert_eq!(sim.wait(Span::mins(30)), []);

        let late = sim.input(end(at));

        assert_eq!(
            late[..2],
            [released(at, ReleaseCause::Dead), cleanup.clone()]
        );
        assert_eq!(names(&late[2..]), ["alert.cleared"]);
        assert_eq!(sim.state.landings, []);
        let of_a_pr = |intent: &Intent| matches!(intent, Intent::OpenPr { .. });
        assert!(!sim.state.outbox().iter().any(of_a_pr));
        assert_eq!(sim.task_state(1), DROPPED);
        sim.assert_replays();
    }
}

/// T-1 is queued behind a red `ci` after the run of an `unstick` died, and its
/// pull request 7 is open on a repo that requires `review`.
fn queued_on_a_repo_with_reviews(mut sim: Sim) -> Sim {
    sim.input(seen(PrState::Open));
    sim.input(unstick());
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(death(worker, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    sim
}

/// The pull request of the dropped T-1 is opened again, with `ci` passing.
fn reopened_after_the_drop(sim: &mut Sim) -> Vec<EventBody> {
    sim.input(seen(PrState::Closed));
    give(sim, drop_task(1));
    let mut decisions = sim.input(green(HEAD));
    decisions.extend(sim.wait(Span::hours(1)));
    assert_eq!(sim.task_state(1), DROPPED);
    let is_open = |record: &state::LandingRecord| record.is_open();
    assert_eq!(sim.state.landing(&pr(7)).map(is_open), Some(true));
    decisions
}

#[test]
fn the_running_review_of_a_dropped_row_is_cancelled_and_no_other_is_created() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let review = reviewed_by_the_core(&mut sim);
    let mut sim = queued_on_a_repo_with_reviews(sim);
    assert_eq!(
        active_review(&sim, 7),
        Some((review.job_id.0, head(7, HEAD)))
    );

    sim.input(seen(PrState::Closed));
    let kill = EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at: review,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    });
    let ordered = sim.log.iter().filter(|event| event.body == kill).count();
    give(&mut sim, drop_task(1));
    let on_death = sim.input(death(review, Cause::Cancelled));
    let mut later = sim.input(green(HEAD));
    later.extend(sim.wait(Span::hours(1)));

    assert_eq!(ordered, 1);
    let end = job_finished(review.job_id.0, JobOutcome::Cancelled);
    assert!(on_death.contains(&end), "{on_death:?}");
    assert_eq!(reviews_created(&later), []);
    assert_eq!(active_review(&sim, 7), None);
    sim.assert_replays();
}

/// The head has no review yet, and only the row keeps it from one.
#[test]
fn a_head_that_waits_for_its_review_gets_none_after_the_drop_of_its_row() {
    let mut sim = queued_on_a_repo_with_reviews(landing_on(&["ci", "review"]));

    let decisions = reopened_after_the_drop(&mut sim);

    assert_eq!(reviews_created(&decisions), []);
    assert_eq!(active_review(&sim, 7), None);
}

/// The head has the core's `pass` and turns green after the drop.
#[test]
fn the_pull_request_of_a_dropped_row_is_not_armed() {
    let mut sim = landing_on(&["ci", "review"]);
    let review = start_review(&mut sim, head(7, HEAD));
    sim.input(seen(PrState::Open));
    sim.input(verdict_of(review, "pass", &[]));
    let mut sim = queued_on_a_repo_with_reviews(sim);

    reopened_after_the_drop(&mut sim);

    let arms = |event: &&Event| matches!(event.body, EventBody::LanderArmRequested(_));
    assert_eq!(sim.log.iter().filter(arms).count(), 0);
    let owed_arm = |intent: &Intent| matches!(intent, Intent::Arm { .. });
    assert!(!sim.state.outbox().iter().any(owed_arm));
}

/// The lander asked for the arm, and somebody closed the pull request before
/// anything carried it out. The request ended there (F6-J70), so none waits for
/// the pull request of a row that is gone.
#[test]
fn an_arm_that_was_not_read_back_does_not_outlive_the_drop() {
    let mut sim = landing_on(&["ci", "review"]);
    let arms = |sim: &Sim| {
        let outbox = sim.state.outbox().into_iter();
        let arms = outbox.filter(|intent| matches!(intent, Intent::Arm { .. }));
        arms.collect::<Vec<_>>()
    };
    pass(&mut sim, head(7, HEAD));
    let requested = arms(&sim);
    // The row stays in the queue once its pull request is closed.
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));

    let after_the_close = reopened_after_the_drop(&mut sim);

    let arm = Intent::Arm {
        pr: pr(7),
        head_sha: HEAD.into(),
    };
    assert_eq!(requested, [arm]);
    assert!(!names(&after_the_close).contains(&"lander.arm_requested"));
    assert_eq!(arms(&sim), []);
    sim.assert_replays();
}

#[test]
fn a_blocked_row_is_dropped_with_the_unstick_that_waits() {
    let (mut sim, first) = Sim::running();
    let mut at = first;
    for _ in 0..3 {
        sim.input(result(at, json!({"not": "a result"}), None));
        at = sim.current(1);
        if sim.task_state(1) == TaskState::Running {
            sim.start(at);
        }
    }
    assert_eq!(sim.task_state(1), CAPPED);
    sim.advance(Span::secs(30)).tick();
    sim.input(unstick());
    assert!(sim.state.tasks[&TaskId(1)].unstick.is_some());

    let decisions = give(&mut sim, drop_task(1));

    let types: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
    assert_eq!(
        types,
        [
            "task.state_changed",
            "cleanup.requested",
            "task.unstick_cancelled"
        ]
    );
    assert_eq!(decisions[0], dropped(1, CAPPED));
    assert_eq!(sim.state.tasks[&TaskId(1)].unstick, None);
    assert_eq!(sim.state.tasks[&TaskId(1)].held, None);
}

#[test]
fn a_paused_row_is_dropped() {
    let mut sim = line();
    let paused = TaskState::Paused {
        reason: "later".into(),
    };
    put(&mut sim, 2, paused.clone());

    let decisions = give(&mut sim, drop_task(2));

    assert_eq!(decisions[0], dropped(2, paused));
}

/// The pull request holds the row until GitHub shows it closed. Its review
/// ends with it, and the drop leaves nothing of either.
#[test]
fn a_row_is_dropped_once_its_pull_request_is_closed() {
    let mut sim = queued_with_a_pr();
    let review = start_placed_review(&mut sim, head(7, HEAD));
    let while_open = verdict(&sim, &drop_task(1));

    sim.input(seen(PrState::Closed));
    let waiting = sim.task_state(1);
    let decisions = give(&mut sim, drop_task(1));
    sim.input(death(review, Cause::Cancelled));

    assert_eq!(
        while_open,
        "T-1 has the open pull request acme/widgets#7: close it on GitHub, and drop the task \
         once `core status` no longer shows it"
    );
    assert_eq!(decisions[0], dropped(1, waiting));
    let active = |job: &&state::Job| job.state == JobState::Active;
    assert_eq!(sim.state.jobs.values().find(active), None);
    assert_eq!(sim.state.live_attempts().count(), 0);
    let kinds: Vec<Option<Effect>> = sim.state.outbox().iter().map(Intent::effect).collect();
    assert!(
        kinds
            .iter()
            .all(|effect| matches!(effect, None | Some(Effect::RevokeToken { .. }))),
        "{kinds:?}"
    );
}

#[test]
fn a_blocked_row_with_an_open_pull_request_is_not_dropped() {
    let mut sim = queued_with_a_pr();
    put(&mut sim, 1, CAPPED);

    assert_eq!(
        verdict(&sim, &drop_task(1)),
        "T-1 has the open pull request acme/widgets#7: close it on GitHub, and drop the task \
         once `core status` no longer shows it"
    );
}

/// The close took the pull request from the row, so `core status` shows none.
/// Nobody would close it after the drop. It holds no other row.
#[test]
fn a_row_whose_pull_request_was_closed_and_opened_again_is_not_dropped() {
    let mut sim = queued_with_a_pr();
    sim.input(waiting_for(2, 1));

    let texts = [PrState::Closed, PrState::Open, PrState::Closed].map(|state| {
        sim.input(seen(state));
        assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
        [1, 2].map(|n| verdict(&sim, &drop_task(n)))
    });

    let open_again = "acme/widgets#7, which T-1 lost when it was closed, is open again, and \
                      `core status` does not show it: close it on GitHub, and drop the task \
                      after the next poll";
    assert_eq!(
        texts,
        [
            ["admitted", "admitted"],
            [open_again, "admitted"],
            ["admitted", "admitted"],
        ]
    );
}

/// The pull request could appear after the drop, and nobody would close it.
#[test]
fn a_row_whose_pull_request_the_core_still_opens_is_not_dropped() {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    let running = verdict(&sim, &drop_task(1));
    put(&mut sim, 1, CAPPED);

    let why = "the core still opens the pull request of T-1, which cannot be dropped before that \
               pull request is closed";
    assert_eq!([running, verdict(&sim, &drop_task(1))], [why, why]);
}

/// `core status` does not show that pull request until somebody has it tried
/// again. What the core gave up for another row says nothing on this one.
#[test]
fn a_row_whose_pull_request_the_core_gave_up_opening_names_the_retry() {
    let (mut sim, first) = Sim::running();
    sim.start_task(2);
    let second = sim.current(2);
    sim.input(finish_with_branch(first, HEAD));
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": "task/T-2", "head_sha": HEAD},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    sim.input(result(second, payload, Some(attestation("task/T-2", HEAD))));
    sim.input(EventBody::EffectFailed(EffectFailed {
        effect: Effect::OpenPr {
            task_id: TaskId(1),
            at: first,
        },
        refusals: 10,
        failing_s: 900,
        reason: "GitHub answered 404: Not Found".into(),
    }));
    let given_up = [1, 2].map(|n| verdict(&sim, &drop_task(n)));
    sim.input(EventBody::EffectRetried(EffectRetried {
        reason: "the token has the scope now".into(),
    }));

    let opens = |n| {
        format!(
            "the core still opens the pull request of T-{n}, which cannot be dropped before that \
             pull request is closed"
        )
    };
    let gave_up = "the core gave up opening the pull request of T-1: `core effect retry --reason <text>` tries it \
                   again. T-1 cannot be dropped before that pull request is closed";
    assert_eq!(given_up, [gave_up.to_owned(), opens(2)]);
    assert_eq!(verdict(&sim, &drop_task(1)), opens(1));
}

/// Why the refusal of a running row does not send the driver to GitHub.
#[test]
fn a_close_of_the_pull_request_of_a_running_row_launches_it_in_the_same_pass() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);

    sim.input(seen(PrState::Closed));

    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(
        verdict(&sim, &drop_task(1)),
        "T-1 has a live attempt: wait for the end of its run"
    );
}

/// No rule leaves a live attempt on such a row, and its run must not lose its
/// row if one ever does.
#[test]
fn an_unstarted_row_with_a_live_attempt_is_not_dropped() {
    let (mut sim, _) = Sim::running();
    put(&mut sim, 1, CAPPED);

    assert_eq!(
        verdict(&sim, &drop_task(1)),
        "T-1 has a live attempt: wait for the end of its run"
    );
}

#[test]
fn a_running_or_ended_or_unknown_row_is_not_dropped() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.start_task(2);
    for n in [3, 4] {
        sim.input(waiting_for(n, 2));
    }
    put(&mut sim, 3, TaskState::Done { finished_by: None });
    put(&mut sim, 4, DROPPED);

    let texts = [1, 2, 3, 4, 9].map(|n| verdict(&sim, &drop_task(n)));

    assert_eq!(
        texts,
        [
            "T-1 is running, with the open pull request acme/widgets#7: it cannot be dropped \
             until the core can close its pull request. A close on GitHub does not help, because \
             T-1 then launches again as soon as a host has room",
            "T-2 has a live attempt: wait for the end of its run",
            "T-3 is done already",
            "T-4 is dropped already",
            "T-9 is not a task",
        ]
    );
}

/// No rule leaves a row like this one, and the refusal stays true for it.
#[test]
fn a_running_row_with_neither_a_run_nor_a_pull_request_is_not_dropped() {
    let mut sim = line();
    put(&mut sim, 2, TaskState::Running);

    assert_eq!(
        verdict(&sim, &drop_task(2)),
        "T-2 is running: only a queued, paused or blocked task can be dropped"
    );
}

/// The backoff ends between the check of the command and its record. The tick
/// of the command launches the row, so the drop does nothing, then or later.
#[test]
fn a_row_that_launches_before_its_drop_is_recorded_runs_on() {
    let (mut sim, first) = Sim::running();
    sim.input(death(first, Cause::Network));
    sim.advance(Span::secs(20)).input(heartbeat("h1"));
    let TaskState::Queued {
        not_before: Some(end),
    } = sim.task_state(1)
    else {
        panic!("a backoff: {:?}", sim.task_state(1));
    };
    while sim.clock + Span::secs(20) < end {
        sim.advance(Span::secs(20)).input(heartbeat("h1"));
    }
    assert_eq!(verdict(&sim, &drop_task(1)), "admitted");
    sim.clock = end;

    let decisions = sim.input(drop_task(1));

    assert_eq!(decisions[0].type_name(), "attempt.created");
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.state.tasks[&TaskId(1)].drop, None);
    let second = sim.current(1);
    sim.start(second);
    sim.input(death(second, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));
    sim.assert_replays();
}

#[test]
fn a_second_drop_in_the_log_changes_nothing() {
    let mut sim = line();
    give(&mut sim, drop_task(2));
    let again = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "another reason".into(),
    });

    assert_eq!(sim.input(again), []);
    assert_eq!(sim.input(drop_task(9)), []);
    assert_eq!(
        sim.state.tasks[&TaskId(2)].drop.as_deref(),
        Some("nobody needs it")
    );
}

#[test]
fn only_a_done_edge_of_a_row_that_has_not_started_is_removed() {
    let mut sim = line();
    let ended = Edge {
        task_id: TaskId(1),
        until: Until::Ended,
    };
    sim.input(row_with(4, vec![ended]));
    sim.input(waiting_for(5, 1));
    put(&mut sim, 5, DROPPED);
    sim.input(waiting_for(6, 1));
    put(&mut sim, 6, TaskState::Running);

    let texts = [(9, 1), (2, 3), (4, 1), (5, 1), (6, 1), (2, 1)]
        .map(|(row, dep)| verdict(&sim, &remove_dep(row, dep)));

    assert_eq!(
        texts,
        [
            "T-9 is not a task",
            "T-2 has no dep on T-3",
            "the core set the dep of T-4 on T-1, which ends once T-1 has ended: no command \
             removes it",
            "T-5 has started or ended, so it does not wait for a dep",
            "T-6 has started or ended, so it does not wait for a dep",
            "admitted",
        ]
    );
}

#[test]
fn a_removed_dep_cannot_be_removed_again() {
    let mut sim = line();
    give(&mut sim, remove_dep(3, 2));

    assert_eq!(
        verdict(&sim, &remove_dep(3, 2)),
        "T-3 has started or ended, so it does not wait for a dep"
    );
    sim.input(waiting_for(4, 1));
    let edges = [1, 2].map(|n| Edge::done(TaskId(n)));
    sim.input(row_with(5, edges.into()));
    give(&mut sim, remove_dep(5, 1));
    assert_eq!(verdict(&sim, &remove_dep(5, 1)), "T-5 has no dep on T-1");
}

#[test]
fn both_commands_are_inputs_and_stored_as_flow_4_names_them() {
    let stored = |body: EventBody| {
        let envelope = body.to_envelope();
        (
            body.kind(),
            envelope.event_type,
            envelope.version,
            envelope.payload,
        )
    };

    assert_eq!(
        stored(drop_task(2)),
        (
            Kind::Input,
            "task.drop_requested".into(),
            1,
            json!({"task_id": "T-2", "reason": "nobody needs it"})
        )
    );
    assert_eq!(
        stored(remove_dep(2, 1)),
        (
            Kind::Input,
            "task.dep_changed".into(),
            1,
            json!({"task_id": "T-2", "dep": "T-1", "to": [], "cause": "removed"})
        )
    );
    assert_eq!(
        stored(dropped(2, queued(None))).3,
        json!({
            "task_id": "T-2",
            "from": {"state": "queued", "not_before": null},
            "to": {"state": "dropped", "reason": {"kind": "user"}},
            "cause": "dropped"
        })
    );
}
