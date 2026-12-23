//! Flow 5 §1.4 and §3.3–3.6: suspect, lost, core-up counting and re-register.

mod common;
use common::*;
use fc_domain::binding::IdleReason;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;

fn silence(variant: fn(HostSilence) -> EventBody, silence_s: i64) -> EventBody {
    variant(HostSilence {
        host_id: "h1".into(),
        silence_s,
    })
}

#[test]
fn a_host_silent_for_the_lease_is_suspect_and_nothing_new_is_placed_on_it() {
    let mut sim = Sim::ready();

    let early = sim.advance(Span::secs(29)).tick();
    let at_the_lease = sim.advance(Span::secs(1)).tick();
    let placed = sim.input(add_task(1, Priority::P0));

    assert_eq!(early, vec![]);
    assert_eq!(at_the_lease, vec![silence(EventBody::HostSuspect, 30)]);
    assert_eq!(
        placed,
        vec![
            row_held(1, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 0)
        ]
    );
}

#[test]
fn a_suspect_host_that_speaks_again_recovers_and_takes_work() {
    let mut sim = Sim::ready();
    sim.advance(Span::secs(30)).tick();
    sim.input(add_task(1, Priority::P0));

    let decisions = sim.input(heartbeat("h1"));

    assert_eq!(decisions[0], silence(EventBody::HostRecovered, 0));
    assert_eq!(decisions[1], job_created(sim.current(1).job_id.0, 1));
}

#[test]
fn a_suspect_host_keeps_its_reservations_until_it_is_lost() {
    let (mut sim, at) = Sim::running();

    sim.advance(Span::secs(30)).tick();
    let while_suspect = sim.state.reserved_on(&"h1".into());
    let early = sim.advance(Span::secs(569)).tick();
    let lost = sim.advance(Span::secs(1)).tick();

    assert_eq!(while_suspect, WORKER_SIZE);
    assert_eq!(early, vec![]);
    // One transaction: the host, then its attempt dies `host-lost`, not
    // counted, and the task requeues with no timer.
    assert_eq!(
        lost,
        vec![
            silence(EventBody::HostLost, 600),
            classified(at, Cause::HostLost, AttestedBy::Core, false),
            released(at, ReleaseCause::Dead),
            changed(
                1,
                TaskState::Running,
                queued(None),
                TransitionCause::Relaunch
            ),
            revoke_ordered(at),
            row_held(1, no_slot(&["linux"])),
            fill_stopped(IdleReason::Limit, no_slot(&["linux"]), 0),
        ]
    );
    assert_eq!(sim.state.reserved_on(&"h1".into()), Size::default());
}

#[test]
fn a_task_of_a_lost_host_relaunches_on_another_host_with_the_tags() {
    let (mut sim, at) = Sim::running();
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(570)).tick();
    sim.input(enrol_host("h2"));

    let decisions = sim.input(register("h2", 16, &[]));

    let second = AttemptRef {
        job_id: at.job_id,
        attempt: 2,
    };
    assert_eq!(
        decisions[1],
        attempt_created(second, "h2", AttemptReason::Infra)
    );
}

#[test]
fn host_silence_counts_only_the_cores_uptime_since_its_current_boot() {
    let (mut sim, at) = Sim::running();

    // The core is down for an hour, then boots: no host is lost for that.
    sim.advance(Span::hours(1));
    let on_boot = sim.boot(config(None));
    let at_the_lease = sim.advance(Span::secs(30)).tick();
    let early = sim.advance(Span::secs(569)).tick();
    let lost = sim.advance(Span::secs(1)).tick();

    assert_eq!(on_boot, vec![]);
    assert_eq!(at_the_lease, vec![silence(EventBody::HostSuspect, 30)]);
    assert_eq!(early, vec![]);
    assert_eq!(
        lost[..2],
        [
            silence(EventBody::HostLost, 600),
            classified(at, Cause::HostLost, AttestedBy::Core, false),
        ]
    );
}

#[test]
fn a_core_boot_alone_does_not_recover_a_suspect_host() {
    let mut sim = Sim::ready();
    sim.advance(Span::secs(30)).tick();

    sim.advance(Span::mins(5));
    sim.boot(config(None));
    let after_boot = sim.advance(Span::secs(1)).tick();

    assert_eq!(after_boot, vec![]);
    assert_eq!(
        sim.state.hosts[&HostId::from("h1")].state,
        HostState::Suspect
    );
}

#[test]
fn a_running_attempt_reported_at_register_is_killed_and_relaunched_uncounted() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(register("h1", 16, &[at]));

    let mut expected = vec![
        EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at,
                action: DispositionAction::Kill,
            }],
        }),
        classified(at, Cause::CoreRestart, AttestedBy::Core, false),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(
        common::at(13, 2),
        1,
        queued(None),
        AttemptReason::CoreRestart,
    ));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn a_zombie_attempt_reported_at_register_is_answered_with_kill_only() {
    let mut sim = Sim::ready();
    let zombie = at(99, 1);

    let decisions = sim.input(register("h1", 16, &[zombie]));

    assert_eq!(
        decisions,
        vec![EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at: zombie,
                action: DispositionAction::Kill
            }],
        })]
    );
}

/// A `Register` of `h1` under `boot_id` that reports nothing running.
fn register_as(boot_id: &str) -> EventBody {
    let mut registration = registration("h1", 16, &[]);
    registration.boot_id = boot_id.into();
    EventBody::HostRegistered(registration)
}

fn session_opened(session_epoch: u64) -> EventBody {
    EventBody::HostSessionOpened(HostSessionOpened {
        host_id: "h1".into(),
        session_epoch,
        dispositions: vec![],
    })
}

/// The attempt dies `core-restart`, not counted, and the task's next attempt
/// is placed in the same pass.
fn relaunched_uncounted(at: AttemptRef) -> Vec<EventBody> {
    let mut expected = vec![
        classified(at, Cause::CoreRestart, AttestedBy::Core, false),
        released(at, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        revoke_ordered(at),
    ];
    expected.extend(redispatch(
        common::at(13, 2),
        1,
        queued(None),
        AttemptReason::CoreRestart,
    ));
    expected
}

/// T-1 dispatched as J-13 attempt 1 with its token minted: `assigned`.
fn assigned() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    sim.input(minted(at));
    (sim, at)
}

#[test]
fn a_running_attempt_the_daemon_does_not_report_at_register_is_relaunched_uncounted() {
    let (mut sim, at) = Sim::running();

    let decisions = sim.input(register_as("h1-boot"));

    let mut expected = vec![session_opened(2)];
    expected.extend(relaunched_uncounted(at));
    assert_eq!(decisions, expected);
    assert_eq!(
        sim.attempt_state(at),
        AttemptState::Dead {
            cause: Cause::CoreRestart,
            counted: false
        }
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn an_accepted_attempt_of_a_daemon_killed_before_started_is_relaunched_uncounted() {
    let (mut sim, at) = assigned();
    sim.input(accept("h1", at));

    // The daemon restarts before `Started` and holds no process.
    let decisions = sim.input(register_as("h1-boot-2"));

    let mut expected = vec![session_opened(2)];
    expected.extend(relaunched_uncounted(at));
    assert_eq!(decisions, expected);
    assert_eq!(sim.state.reserved_on(&"h1".into()), WORKER_SIZE);
    assert_eq!(sim.current(1), common::at(13, 2));
}

#[test]
fn an_assigned_attempt_survives_a_register_and_its_assign_is_sent_again() {
    let (mut sim, at) = assigned();

    let decisions = sim.input(register_as("h1-boot-2"));

    assert_eq!(decisions, vec![session_opened(2)]);
    assert_eq!(sim.attempt_state(at), AttemptState::Assigned);
    assert_eq!(
        sim.state.outbox(),
        vec![Intent::Assign {
            at,
            host_id: "h1".into()
        }]
    );
}

#[test]
fn an_accept_replayed_from_a_daemon_boot_that_is_gone_relaunches_the_attempt() {
    let (mut sim, at) = assigned();
    sim.input(register_as("h1-boot-2"));

    // The spool of the first boot is replayed after the `Register` (§3.2):
    // that daemon accepted the pair, and its successor never spawns it.
    let on_replayed_accept = sim.input(accept("h1", at));
    let second = common::at(13, 2);
    sim.input(minted(second));
    let on_accept_of_the_new_boot = sim.input(EventBody::AttemptAccepted(AttemptAccepted {
        host_id: "h1".into(),
        at: second,
        boot_id: "h1-boot-2".into(),
    }));

    assert_eq!(on_replayed_accept, relaunched_uncounted(at));
    assert_eq!(on_accept_of_the_new_boot, vec![]);
    assert_eq!(sim.attempt_state(second), AttemptState::Accepted);
}

// ---------- J106: an attempt that ended while the stream was down ----------

/// The decisions of an applied `finish` with an attested branch.
fn finished_with_a_pr_intent(at: AttemptRef) -> Vec<EventBody> {
    vec![
        EventBody::ResultApplied(ResultApplied {
            at,
            outcome: Applied::Worker {
                outcome: WorkerOutcome::Finish,
            },
        }),
        released(at, ReleaseCause::Ended),
        job_finished(13, JobOutcome::Succeeded),
        EventBody::PrOpenRequested(PrOpenRequested {
            task_id: TaskId(1),
            at,
            repo: REPO.into(),
            branch: "task/T-1".into(),
            head_sha: HEAD.into(),
        }),
        revoke_ordered(at),
    ]
}

#[test]
fn an_attempt_reported_finished_at_register_waits_for_its_spooled_result() {
    let (mut sim, at) = Sim::running();

    let on_register = sim.input(register_finished("h1-boot", at));
    // The `Link` replays the spool after the `Register` (§3.2).
    let on_replayed_result = sim.input(finish_with_branch(at, HEAD));

    assert_eq!(on_register, vec![session_opened(2)]);
    assert_eq!(on_replayed_result, finished_with_a_pr_intent(at));
    assert_eq!(sim.attempt_state(at), AttemptState::Ended);
    assert_eq!(sim.current(1), at);
    // The writer has nothing to record when it acks the `Result`.
    assert_eq!(sim.state.spool_acked(&"h1".into(), "h1-boot", 9), None);
}

#[test]
fn a_finished_attempt_whose_result_never_comes_is_relaunched_once_the_spool_is_acked_past_it() {
    let (mut sim, at) = Sim::running();
    sim.input(register_finished("h1-boot", at));
    let h1 = HostId::from("h1");

    // The writer asks before each ack. Seq 8 settles nothing, and neither
    // does the spool of another boot; seq 9 was to be the `Result`.
    let below = sim.state.spool_acked(&h1, "h1-boot", 8);
    let another_boot = sim.state.spool_acked(&h1, "h1-boot-2", 9);
    let reached = sim.state.spool_acked(&h1, "h1-boot", 9);
    let decisions = sim.input(spool_acked(9));
    let after = sim.state.spool_acked(&h1, "h1-boot", 10);

    assert_eq!((below, another_boot), (None, None));
    assert_eq!(reached, Some(spool_acked(9)));
    assert_eq!(decisions, relaunched_uncounted(at));
    assert_eq!(after, None);
}

#[test]
fn a_register_that_repeats_a_finished_attempt_the_spool_is_acked_past_relaunches_it() {
    let (mut sim, at) = Sim::running();
    sim.input(register_finished("h1-boot", at));
    sim.input(spool_acked(9));
    let second = common::at(13, 2);
    sim.start(second);

    // Seq 9 of this boot is acked: no `Result` can still come at it.
    let decisions = sim.input(register_finished("h1-boot", second));

    assert_eq!(decisions[0], session_opened(3));
    assert_eq!(
        decisions[1],
        classified(second, Cause::CoreRestart, AttestedBy::Core, false)
    );
}

#[test]
fn a_spooled_death_that_waits_for_the_usage_feed_is_not_overdue() {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    sim.input(register_finished("h1-boot", at));

    // An `unknown` death of a subscription job is classified by the next
    // usage sample (§7.2). The attempt is live until then.
    let on_replayed_death = sim.input(death(at, Cause::Unknown));
    let to_record = sim.state.spool_acked(&"h1".into(), "h1-boot", 9);
    let on_a_later_ack = sim.input(spool_acked(12));

    assert_eq!(on_replayed_death, vec![]);
    assert_eq!(to_record, None);
    assert_eq!(on_a_later_ack, vec![]);
    assert_eq!(sim.attempt_state(at), AttemptState::Running);
}

#[test]
fn a_finished_attempt_of_a_daemon_boot_that_is_gone_waits_for_its_spooled_result() {
    let (mut sim, at) = Sim::running();

    // The daemon restarted after the run ended: the first boot accepted the
    // attempt, and its spool holds the `Result`.
    let on_register = sim.input(register_finished("h1-boot-2", at));
    let on_replayed_result = sim.input(finish_with_branch(at, HEAD));

    assert_eq!(on_register, vec![session_opened(2)]);
    assert_eq!(on_replayed_result, finished_with_a_pr_intent(at));
}

#[test]
fn a_spooled_death_of_a_finished_attempt_is_classified_with_its_own_cause() {
    let (mut sim, at) = Sim::running();

    let on_register = sim.input(register_finished("h1-boot", at));
    let on_replayed_death = sim.input(death(at, Cause::Network));

    assert_eq!(on_register, vec![session_opened(2)]);
    assert_eq!(
        on_replayed_death[0],
        classified(at, Cause::Network, AttestedBy::Daemon, false)
    );
}

#[test]
fn a_register_that_repeats_a_finished_attempt_keeps_waiting_for_its_result() {
    let (mut sim, at) = Sim::running();
    sim.input(register_finished("h1-boot", at));

    // The stream dropped again before the replay reached the `Result`.
    let on_second_register = sim.input(register_finished("h1-boot", at));
    let on_replayed_result = sim.input(finish_with_branch(at, HEAD));

    assert_eq!(on_second_register, vec![session_opened(3)]);
    assert_eq!(on_replayed_result, finished_with_a_pr_intent(at));
}

#[test]
fn the_next_register_relaunches_a_finished_attempt_it_no_longer_reports() {
    let (mut sim, at) = Sim::running();
    sim.input(register_finished("h1-boot", at));

    let decisions = sim.input(register_as("h1-boot"));

    let mut expected = vec![session_opened(3)];
    expected.extend(relaunched_uncounted(at));
    assert_eq!(decisions, expected);
}

#[test]
fn an_attempt_reported_both_running_and_finished_is_killed_on_the_host_and_waits() {
    let (mut sim, at) = Sim::running();
    // A daemon killed between spooling the `Result` and recording the end.
    let EventBody::HostRegistered(mut registration) = register("h1", 16, &[at]) else {
        unreachable!()
    };
    registration.finished = vec![FinishedAttempt {
        at,
        boot_id: "h1-boot".into(),
        seq: 9,
    }];

    let on_register = sim.input(EventBody::HostRegistered(registration));
    let on_replayed_result = sim.input(finish_with_branch(at, HEAD));

    assert_eq!(
        on_register,
        vec![EventBody::HostSessionOpened(HostSessionOpened {
            host_id: "h1".into(),
            session_epoch: 2,
            dispositions: vec![Disposition {
                at,
                action: DispositionAction::Kill,
            }],
        })]
    );
    assert_eq!(on_replayed_result, finished_with_a_pr_intent(at));
}
