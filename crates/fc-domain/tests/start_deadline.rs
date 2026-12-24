//! J111: an attempt its online host holds but never starts ends uncounted
//! `START_DEADLINE` (10 min) after its `Accept`, or after its dispatch. The
//! fifth in a row that the host was asked to start ends a job without a task
//! (F5-J62).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
const J2: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 2,
};

fn not_started() -> Vec<EventBody> {
    let mut out = vec![
        classified(J, Cause::RuntimeDropped, AttestedBy::Core, false),
        released(J, ReleaseCause::Dead),
        changed(
            1,
            TaskState::Running,
            queued(None),
            TransitionCause::Relaunch,
        ),
        EventBody::AlertRaised(missed("h1", 13)),
        revoke_ordered(J),
    ];
    out.extend(redispatch(J2, 1, queued(None), AttemptReason::Infra));
    out
}

fn missed(host: &str, job: u64) -> Alert {
    Alert {
        kind: AlertKind::StartDeadline,
        subject: Subject::Host {
            host_id: host.into(),
        },
        detail: format!("J-{job}: an attempt was not started in 600 s"),
    }
}

/// The newest attempt of `job`.
fn newest(sim: &Sim, job: u64) -> AttemptRef {
    let attempts = &sim.state.jobs[&JobId(job)].attempts;
    at(job, attempts.last().unwrap().no)
}

/// The newest attempt of `job`, once it is on its host.
fn placed(sim: &mut Sim, job: u64) -> AttemptRef {
    while !sim.state.attempt(newest(sim, job)).unwrap().state.is_live() {
        sim.wait(Span::secs(20));
    }
    newest(sim, job)
}

/// The host gets the newest attempt of `job` `times` times and never starts it.
fn miss(sim: &mut Sim, job: u64, times: u32) {
    for _ in 0..times {
        let attempt = placed(sim, job);
        sim.input(minted(attempt));
        sim.wait(Span::mins(10));
    }
}

/// A core whose review of pull request 7 is placed. Returns its job.
fn under_review() -> (Sim, u64) {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(green(HEAD));
    let (job, _) = active_review(&sim, 7).unwrap();
    (sim, job)
}

fn job_state(sim: &Sim, job: u64) -> JobState {
    sim.state.jobs[&JobId(job)].state
}

fn alert_kinds(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|a| a.kind).collect()
}

#[test]
fn an_accepted_attempt_never_started_ends_uncounted_ten_minutes_after_its_accept() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.advance(Span::mins(3));
    sim.input(accept("h1", J));

    let before = sim.wait(Span::secs(580));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, not_started());
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn an_assigned_attempt_never_accepted_ends_ten_minutes_after_its_dispatch() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));

    let before = sim.wait(Span::secs(580));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, not_started());
}

#[test]
fn a_new_session_restarts_the_clock_of_an_assigned_attempt() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.wait(Span::mins(8));
    // The daemon re-registers: the `Assign` goes out again on the new session.
    sim.input(register("h1", 16, &[]));

    let at_the_old_deadline = sim.wait(Span::mins(9));
    let at_the_new_one = sim.wait(Span::mins(1));

    assert_eq!(at_the_old_deadline, vec![]);
    assert_eq!(at_the_new_one, not_started());
}

/// The session of a core that was down longer than `HOST_LOST` counts in full.
#[test]
fn the_clock_of_an_attempt_from_before_a_long_stop_of_the_core_starts_at_its_session() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.advance(Span::hours(3));
    sim.boot(config(None));
    sim.advance(Span::mins(4));
    sim.input(register("h1", 16, &[]));

    let before = sim.wait(Span::secs(580));
    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(before, vec![]);
    assert_eq!(at_the_deadline, not_started());
}

/// Issue 59: 41 registrations in 45 s, with a message that ends each session.
/// The session ends, and the daemon registers again within about a second.
#[test]
fn registering_again_and_again_does_not_hold_the_deadline_off() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    let dispatched = sim.clock;
    let mut ended_after = None;

    for _ in 0..41 * 40 {
        sim.advance(Span(1_100));
        sim.input(register("h1", 16, &[]));
        if ended_after.is_none() && !sim.attempt_state(J).is_live() {
            ended_after = Some(sim.clock - dispatched);
        }
    }

    // 10 min for the last session that counts, and 10 min for the attempt.
    assert_eq!(ended_after, Some(Span(1_200_100)));
}

#[test]
fn a_silent_host_is_left_to_host_loss() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.input(accept("h1", J));

    sim.advance(Span::mins(11));
    let decisions = sim.tick();

    assert!(
        decisions.iter().all(|d| !matches!(
            d,
            EventBody::DeathClassified(DeathClassified {
                cause: Cause::RuntimeDropped,
                ..
            })
        )),
        "{decisions:?}"
    );
    assert_eq!(sim.state.hosts[&HostId::from("h1")].state, HostState::Lost);
    assert_eq!(
        sim.attempt_state(J),
        state::AttemptState::Dead {
            cause: Cause::HostLost,
            counted: false
        }
    );
}

#[test]
fn a_started_that_comes_after_the_deadline_is_killed_as_a_stray() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.input(accept("h1", J));
    sim.wait(Span::mins(10));

    let decisions = sim.input(started("h1", J));

    assert_eq!(
        decisions,
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: J,
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        })]
    );
}

#[test]
fn the_deadline_is_a_due_time_of_the_pass_timer() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(J));
    sim.advance(Span::mins(2));
    sim.input(accept("h1", J));

    let accept_at = sim.clock;
    assert_eq!(
        sim.state.start_deadline(sim.state.attempt(J).unwrap()),
        Some(accept_at + Span::mins(10))
    );
}

// ---------- a job that no host starts (F5-J62) ----------

/// An infrastructure cause raises "an alert, never a stop" for a task (G12).
#[test]
fn a_task_is_relaunched_after_every_missed_start_with_one_alert_on_the_host() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));

    miss(&mut sim, 13, 1);
    let of_the_first = sim.state.alerts.clone();
    miss(&mut sim, 13, 3);
    let of_the_fourth = sim.state.alerts.clone();
    miss(&mut sim, 13, 8);

    assert_eq!(of_the_first, [missed("h1", 13)]);
    assert_eq!(of_the_fourth, of_the_first);
    assert_eq!(sim.current(1), at(13, 13));
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(
        alert_kinds(&sim),
        [AlertKind::StartDeadline, AlertKind::InfraRequeues]
    );
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
    sim.assert_replays();
}

/// An accept is no start.
#[test]
fn the_fifth_missed_start_in_a_row_fails_a_review_also_after_an_accept() {
    let (mut sim, job) = under_review();
    miss(&mut sim, job, 4);
    let after_four = job_state(&sim, job);
    let fifth = placed(&mut sim, job);
    sim.input(minted(fifth));
    sim.input(accept("h1", fifth));

    sim.wait(Span::mins(10));

    assert_eq!(after_four, JobState::Active);
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(
        alert_kinds(&sim),
        [AlertKind::StartDeadline, AlertKind::SubjectJobFailed]
    );
    sim.assert_replays();
}

/// The waits of a reject that counts (F5-J42), so that the fifth miss is about
/// 4 h after the first launch. A run starts them again.
#[test]
fn a_review_waits_longer_after_each_missed_start() {
    let (mut sim, job) = under_review();
    // 39 s of jitter: the number of the job.
    assert_eq!(job, 39);
    let relaunched = |sim: &mut Sim, wait: Span| {
        let missed = newest(sim, job);
        sim.wait(Span(wait.0 - 1));
        let before = newest(sim, job);
        sim.wait(Span(1));
        assert_eq!(before, missed);
        assert_eq!(newest(sim, job), at(job, missed.attempt + 1));
    };

    for wait in [339, 939, 2_739, 7_239] {
        miss(&mut sim, job, 1);
        relaunched(&mut sim, Span::secs(wait));
    }
    let ran = newest(&sim, job);
    sim.start(ran);
    sim.input(death(ran, Cause::RuntimeDropped));
    miss(&mut sim, job, 1);
    relaunched(&mut sim, Span::secs(339));

    sim.assert_replays();
}

/// A `Death` is an answer, whatever cause it names.
#[test]
fn an_attempt_that_its_daemon_reports_dropped_is_no_missed_start() {
    let (mut sim, job) = under_review();
    miss(&mut sim, job, 4);

    for _ in 0..5 {
        let attempt = placed(&mut sim, job);
        sim.input(minted(attempt));
        sim.input(death(attempt, Cause::RuntimeDropped));
    }
    let after_five_reports = job_state(&sim, job);
    miss(&mut sim, job, 1);

    assert_eq!(after_five_reports, JobState::Active);
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 10));
    sim.assert_replays();
}

/// The first token can come after the attempt has ended at its deadline. No
/// host was asked to start that attempt, so it stays a wait for a token.
#[test]
fn a_token_that_comes_after_the_end_of_its_attempt_makes_no_missed_start() {
    let (mut sim, job) = under_review();
    let first = newest(&sim, job);
    sim.wait(Span::mins(10));
    let at_the_deadline = sim.state.alerts.clone();

    let on_token = sim.input(minted(first));
    let with_a_late_token = sim.state.alerts.clone();
    miss(&mut sim, job, 4);
    let after_four = job_state(&sim, job);
    miss(&mut sim, job, 1);

    assert_eq!(on_token, [revoke_ordered(first)]);
    assert_eq!(at_the_deadline.len(), 1);
    assert_eq!(at_the_deadline[0].kind, AlertKind::EffectFailing);
    assert_eq!(with_a_late_token, at_the_deadline);
    assert_eq!(after_four, JobState::Active);
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 6));
    sim.assert_replays();
}

/// The host has a token and asks for a fresh one. It was asked to start the
/// attempt all the same.
#[test]
fn a_start_is_missed_also_while_the_core_mints_a_second_token() {
    let (mut sim, job) = under_review();

    for _ in 1..=5 {
        let attempt = placed(&mut sim, job);
        sim.input(minted(attempt));
        sim.input(EventBody::TokenRequested(TokenRequested {
            host_id: "h1".into(),
            at: attempt,
        }));
        assert!(sim.state.attempt(attempt).unwrap().mint_pending);
        sim.wait(Span::mins(10));
    }

    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 5));
    assert_eq!(
        alert_kinds(&sim),
        [AlertKind::StartDeadline, AlertKind::SubjectJobFailed]
    );
    sim.assert_replays();
}

/// The host had its token, asked for a fresh one and then rejected the attempt.
/// The last launch was sent, so nothing says that a token is missing.
#[test]
fn a_reject_while_the_core_mints_a_second_token_raises_no_alert_on_the_token() {
    let (mut sim, job) = under_review();
    sim.wait(Span::mins(10));
    let second = placed(&mut sim, job);
    let without_a_token = alert_kinds(&sim);
    sim.input(minted(second));
    sim.input(EventBody::TokenRequested(TokenRequested {
        host_id: "h1".into(),
        at: second,
    }));
    assert!(sim.state.attempt(second).unwrap().mint_pending);

    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: second,
        reason: RejectReason::Capacity,
        detail: "full".into(),
    }));

    assert_eq!(without_a_token, [AlertKind::EffectFailing]);
    assert_eq!(alert_kinds(&sim), [AlertKind::HostRejected]);
    sim.assert_replays();
}

#[test]
fn an_attempt_that_starts_ends_the_row_of_missed_starts() {
    let (mut sim, job) = under_review();
    miss(&mut sim, job, 4);
    let ran = placed(&mut sim, job);
    sim.start(ran);
    sim.input(death(ran, Cause::RuntimeDropped));

    miss(&mut sim, job, 4);
    let after_four = job_state(&sim, job);
    miss(&mut sim, job, 1);

    assert_eq!(after_four, JobState::Active);
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 10));
    sim.assert_replays();
}

/// A host that rejects an attempt or registers again between two missed starts
/// has not started anything.
#[test]
fn an_attempt_that_ends_otherwise_before_its_start_leaves_the_row_of_missed_starts() {
    let (mut sim, job) = under_review();
    miss(&mut sim, job, 4);
    placed(&mut sim, job);
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: at(job, 5),
        reason: RejectReason::Capacity,
        detail: "full".into(),
    }));
    sim.wait(Span::secs(15));
    let sixth = at(job, 6);
    sim.input(minted(sixth));
    sim.input(register("h1", 16, &[sixth]));
    let after_the_restart = job_state(&sim, job);

    miss(&mut sim, job, 1);

    assert_eq!(after_the_restart, JobState::Active);
    assert_eq!(
        sim.attempt_state(sixth),
        state::AttemptState::Dead {
            cause: Cause::CoreRestart,
            counted: false
        }
    );
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 7));
    sim.assert_replays();
}

/// A daemon that is too old for a review ends the attempt at its `Register`
/// (F5-J67). That is no missed start and no start: the host stays named and the
/// row goes on. While every daemon is old the job has no attempt, however long
/// that is and however often the daemon registers.
#[test]
fn an_older_daemon_neither_adds_to_a_row_of_missed_starts_nor_ends_it() {
    let registers = |minor: u32| {
        let mut registration = registration("h1", 16, &[]);
        registration.protocol.minor = minor;
        EventBody::HostRegistered(registration)
    };
    let (mut sim, job) = under_review();
    let misses = |sim: &Sim| sim.state.jobs[&JobId(job)].missed_starts();
    miss(&mut sim, job, 3);
    let fourth = placed(&mut sim, job);
    sim.input(minted(fourth));

    sim.input(registers(1));
    let after_the_older = (misses(&sim), alert_kinds(&sim));
    for _ in 0..10 {
        sim.wait(Span::mins(30));
        sim.input(registers(1));
    }
    let after_five_hours = (newest(&sim, job), misses(&sim), job_state(&sim, job));
    let hosts_alert = sim.state.alerts.contains(&missed("h1", 39));
    sim.input(registers(2));
    let on_the_newer = newest(&sim, job);
    miss(&mut sim, job, 1);
    let after_the_fourth_miss = job_state(&sim, job);
    miss(&mut sim, job, 1);

    assert_eq!(fourth, at(job, 4));
    assert_eq!(
        sim.attempt_state(fourth),
        state::AttemptState::Dead {
            cause: Cause::CoreRestart,
            counted: false
        }
    );
    assert_eq!(
        after_the_older,
        (3, vec![AlertKind::StartDeadline, AlertKind::Unfittable])
    );
    assert_eq!(after_five_hours, (fourth, 3, JobState::Active));
    assert!(hosts_alert);
    assert_eq!(on_the_newer, at(job, 5));
    assert_eq!(after_the_fourth_miss, JobState::Active);
    assert_eq!(job_state(&sim, job), JobState::Failed);
    assert_eq!(newest(&sim, job), at(job, 6));
    assert_eq!(misses(&sim), 5);
    assert!(sim.state.alerts.contains(&missed("h1", 39)));
    sim.assert_replays();
}

/// GitHub is down, so the core has no token and asks the host nothing. Such an
/// outage fails no review, however long it is, and its alert names the token
/// and not the host (F5-J63).
#[test]
fn a_job_that_waits_for_its_token_goes_on_with_an_alert_until_it_has_one() {
    let (mut sim, job) = under_review();
    let no_token = Alert {
        kind: AlertKind::EffectFailing,
        subject: Subject::Job { job_id: JobId(job) },
        detail: "no GitHub token 600 s after a launch; the last launch was not sent to a host"
            .into(),
    };

    let before = sim.wait(Span::secs(580));
    sim.wait(Span::secs(20));
    let of_the_first = sim.state.alerts.clone();
    sim.wait(Span::mins(110));
    let after_two_hours = sim.state.alerts.clone();
    let on_token = sim.input(minted(at(job, 13)));

    assert_eq!(before, vec![]);
    assert_eq!(of_the_first, std::slice::from_ref(&no_token));
    assert_eq!(after_two_hours[0], no_token);
    assert_eq!(after_two_hours[1].kind, AlertKind::InfraRequeues);
    assert_eq!(after_two_hours.len(), 2);
    assert_eq!(on_token, [EventBody::AlertCleared(no_token)]);
    assert_eq!(job_state(&sim, job), JobState::Active);
    assert_eq!(newest(&sim, job), at(job, 13));
    sim.assert_replays();
}

/// Only a start deadline that passes without a token says that one is missing.
#[test]
fn a_job_lacks_a_token_from_a_deadline_without_one_to_its_end() {
    let (mut sim, job) = under_review();
    miss(&mut sim, job, 1);
    let second = placed(&mut sim, job);
    sim.input(register("h1", 16, &[second]));
    let after_a_restart = alert_kinds(&sim);
    sim.wait(Span::mins(10));
    let after_the_deadline = alert_kinds(&sim);

    // The pull request has another head, which needs no review yet.
    sim.input(observed(observation(HEAD2, None)));

    assert_eq!(after_a_restart, [AlertKind::StartDeadline]);
    assert_eq!(
        after_the_deadline,
        [AlertKind::StartDeadline, AlertKind::EffectFailing]
    );
    assert_eq!(job_state(&sim, job), JobState::Cancelled);
    assert_eq!(alert_kinds(&sim), [AlertKind::StartDeadline]);
    sim.assert_replays();
}

#[test]
fn each_host_that_misses_a_start_of_the_job_is_named_once() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    miss(&mut sim, 13, 1);
    // `h1` has no room any more, and `h2` has.
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.input(register("h1", 2, &[at(13, 2)]));

    miss(&mut sim, 13, 2);

    assert_eq!(sim.state.alerts, [missed("h1", 13), missed("h2", 13)]);
    sim.assert_replays();
}
