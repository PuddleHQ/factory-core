//! The commands that belong to a surgery (flow 8 §7.2, F8-J10).

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

/// Opens a surgery that is evidence for `task`, so that it files no bug here.
fn open(sim: &mut Sim, task: u64) -> SurgeryId {
    let surgery_id = sim.state.next_surgery_id();
    sim.input(EventBody::SurgeryOpened(SurgeryOpened {
        surgery_id,
        reason: "it hangs".into(),
        tried: "core effect retry".into(),
        same_as: Some(TaskId(task)),
        bug_task: TaskId(task),
        repo: REPO.into(),
        crash_loop: None,
        other_crash_loops: vec![],
        mode: SurgeryMode::Commands,
        repair: None,
    }));
    surgery_id
}

fn close(sim: &mut Sim, surgery_id: SurgeryId) -> Vec<EventBody> {
    sim.input(EventBody::SurgeryClosed(SurgeryClosed {
        surgery_id,
        outcome: SurgeryOutcome::Resolved,
        detail: String::new(),
    }))
}

fn unstick_in(surgery_id: Option<SurgeryId>) -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
        surgery_id,
    })
}

fn kill(at: AttemptRef, surgery_id: SurgeryId) -> EventBody {
    EventBody::AttemptKillRequested(AttemptKillRequested {
        at,
        surgery_id,
        reason: "no turn for an hour".into(),
    })
}

fn revoke(host: &str, surgery_id: Option<SurgeryId>) -> EventBody {
    EventBody::HostRevoked(HostRevoked {
        host_id: host.into(),
        surgery_id,
        reason: "it breaks each run".into(),
    })
}

fn verdict(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".into(),
    }
}

/// The writer records a command only when `admit` takes it.
fn give(sim: &mut Sim, command: EventBody) -> Vec<EventBody> {
    assert_eq!(verdict(sim, &command), "admitted");
    sim.input(command)
}

fn stop(on: bool) -> EventBody {
    if on {
        EventBody::StopSet(StopSet {
            scope: StopScope::Hard,
            until: T0 + Span::hours(9),
            reason: "a repair".into(),
        })
    } else {
        EventBody::StopCleared(StopCleared {
            scope: StopScope::Hard,
        })
    }
}

/// T-1 runs with PR 7, which is red, so an `unstick` takes it.
fn red_pr() -> Sim {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim
}

fn kill_ordered(at: AttemptRef) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason: KillReason::Surgery,
    })
}

/// How `at` ended.
fn end_of(sim: &Sim, at: AttemptRef) -> Vec<EventBody> {
    let ends = sim.log.iter().map(|event| &event.body);
    let of_it = |e: &&EventBody| matches!(e, EventBody::DeathClassified(d) if d.at == at);
    ends.filter(of_it).cloned().collect()
}

const HOW_TO_OPEN: &str = "`core surgery open --reason <what is wrong> --tried <the ordinary actions \
     that did not help>` prints an id S-n, and then";

/// A refusal says what to type next, with the surgeries that are open.
#[test]
fn a_surgical_command_needs_an_open_surgery() {
    let mut sim = red_pr();
    let then = |command: &str| {
        format!("{HOW_TO_OPEN} `{command} --surgery <S-n> --reason <text>` does this")
    };
    let unstick = "core task unstick T-1";

    assert_eq!(
        verdict(&sim, &unstick_in(None)),
        format!(
            "this command belongs to a surgery, and none is named. {}",
            then(unstick)
        )
    );
    assert_eq!(
        verdict(&sim, &unstick_in(Some(SurgeryId(4)))),
        format!("S-4 is not a surgery. {}", then(unstick))
    );
    let first = open(&mut sim, 1);
    close(&mut sim, first);
    for _ in 0..4 {
        open(&mut sim, 1);
    }
    let of = |id: u64, command: &str| format!("`{command} --surgery S-{id} --reason <text>`");
    let go_on = |command: &str| {
        format!(
            "For the fault of a surgery that is open, give {} or {} or {}. For another fault: {}",
            of(5, command),
            of(4, command),
            of(3, command),
            then(command)
        )
    };
    assert_eq!(
        verdict(&sim, &unstick_in(Some(first))),
        format!("S-1 is closed. {}", go_on(unstick))
    );
    assert_eq!(verdict(&sim, &unstick_in(Some(SurgeryId(2)))), "admitted");

    let (mut sim, at) = Sim::running();
    let first = open(&mut sim, 1);
    close(&mut sim, first);
    assert_eq!(
        verdict(&sim, &kill(at, first)),
        format!("S-1 is closed. {}", then("core attempt kill J-13/1"))
    );
    assert_eq!(
        verdict(&sim, &revoke("h1", Some(first))),
        format!("S-1 is closed. {}", then("core host revoke h1"))
    );
    // The service asks the driver for a surgery. The user needs none (F8-J23).
    assert_eq!(verdict(&sim, &revoke("h1", None)), "admitted");
}

/// The hard STOP holds an `unstick` as it holds each launch, and the end of its
/// surgery takes it back.
#[test]
fn the_end_of_a_surgery_takes_back_an_unstick_that_waits() {
    let mut sim = red_pr();
    let (mine, other) = (open(&mut sim, 1), open(&mut sim, 1));
    sim.input(stop(true));
    give(&mut sim, unstick_in(Some(mine)));
    assert_eq!(
        verdict(&sim, &unstick_in(Some(other))),
        "T-1 already has an unstick waiting of S-1, and `core queue` says for what. It starts by \
         itself. `core surgery close S-1 --outcome <resolved|failed|escalated>` takes it back"
    );

    let by_other = close(&mut sim, other);
    let by_mine = close(&mut sim, mine);
    let after = sim.input(stop(false));

    let cancelled = |decisions: &[EventBody]| -> Vec<EventBody> {
        let is_one = |e: &&EventBody| matches!(e, EventBody::TaskUnstickCancelled(_));
        decisions.iter().filter(is_one).cloned().collect()
    };
    assert_eq!(cancelled(&by_other), []);
    let taken_back = EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
        task_id: TaskId(1),
        reason: "surgery-closed".into(),
    });
    assert_eq!(cancelled(&by_mine), [taken_back]);
    let launched = |d: &EventBody| matches!(d, EventBody::AttemptCreated(a) if a.reason == AttemptReason::Unstick);
    assert!(!after.iter().any(launched), "{after:?}");
    assert_eq!(sim.state.tasks[&TaskId(1)].unstick, None);
    sim.assert_no_launch_under_a_hard_stop();
    sim.assert_replays();
}

/// A log from before surgeries holds an `unstick` that waits. No end of a surgery
/// is about it.
#[test]
fn an_old_unstick_without_a_surgery_still_starts_its_run() {
    let mut sim = red_pr();
    let other = open(&mut sim, 1);
    sim.input(stop(true));
    let old = json!({"task_id": "T-1", "reason": "red PR"});
    let old = EventBody::TaskUnstuck(serde_json::from_value(old).unwrap());
    sim.input(old);
    assert_eq!(
        verdict(&sim, &unstick_in(Some(other))),
        "T-1 already has an unstick waiting"
    );
    close(&mut sim, other);

    let started = sim.input(stop(false));

    let run = sim.current(1);
    assert!(started.contains(&attempt_created(run, "h1", AttemptReason::Unstick)));
    assert_eq!(
        sim.state.tasks[&TaskId(1)].unstuck_for.as_deref(),
        Some("red PR")
    );
    sim.assert_replays();
}

/// The surgery ends while the host still ends the run. The kill goes on, and the
/// job has its next run at once, with no count and no backoff.
#[test]
fn a_killed_run_starts_again_without_a_count_also_when_its_surgery_ends_first() {
    let (mut sim, run) = Sim::running();
    let surgery = open(&mut sim, 1);

    let ordered = give(&mut sim, kill(run, surgery));

    assert_eq!(ordered, [kill_ordered(run)]);
    assert_eq!(
        verdict(&sim, &kill(run, surgery)),
        "J-13/1 is being ended already, and h1 was told so"
    );
    assert_eq!(close(&mut sim, surgery), []);
    // No daemon knows the reason `surgery`.
    let ended = sim.input(death(run, Cause::Unknown));

    let next = at(13, 2);
    assert_eq!(
        ended[0],
        classified(run, Cause::Surgery, AttestedBy::Core, false)
    );
    assert!(
        ended.contains(&attempt_created(next, "h1", AttemptReason::Relaunch)),
        "{ended:?}"
    );
    assert_eq!(sim.current(1), next);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
    assert_eq!(
        verdict(&sim, &kill(run, surgery)),
        "J-13/1 has ended already"
    );
    assert_eq!(
        verdict(&sim, &kill(at(13, 3), surgery)),
        "J-13/3 is not an attempt"
    );
    sim.assert_replays();
}

/// No host knows of it yet, so there is nobody to tell.
#[test]
fn a_run_that_was_not_sent_to_a_host_ends_at_once() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let surgery = open(&mut sim, 1);
    let run = sim.current(1);

    let ended = give(&mut sim, kill(run, surgery));

    assert_eq!(
        ended[0],
        classified(run, Cause::Surgery, AttestedBy::Core, false)
    );
    assert_eq!(sim.current(1), at(13, 2));
    sim.assert_replays();
}

/// The run was done when the kill came to its host. What it did counts.
#[test]
fn a_run_that_ends_by_itself_before_the_kill_reaches_it_keeps_its_end() {
    let started = || {
        let (mut sim, run) = Sim::running();
        let surgery = open(&mut sim, 1);
        give(&mut sim, kill(run, surgery));
        (sim, run)
    };

    let (mut done, run) = started();
    done.input(finish_with_branch(run, HEAD));
    done.input(pr_opened(7, HEAD));
    assert_eq!(end_of(&done, run), []);
    assert_eq!(done.attempt_state(run), state::AttemptState::Ended);
    assert_eq!(done.state.jobs[&JobId(13)].state, JobState::Succeeded);

    let (mut failed, run) = started();
    failed.input(death(run, Cause::InvalidResult));
    let own = classified(run, Cause::InvalidResult, AttestedBy::Daemon, true);
    assert_eq!(end_of(&failed, run), [own]);
    done.assert_replays();
    failed.assert_replays();
}

/// The end of the run is recorded, and the core has not judged it yet. A kill would
/// tell nobody anything.
#[test]
fn a_run_whose_end_is_recorded_is_not_killed() {
    let (mut sim, run) = Sim::running();
    let surgery = open(&mut sim, 1);
    sim.input(unread(run, worker_payload(&json!({"outcome": "finish"}))));

    assert_eq!(
        verdict(&sim, &kill(run, surgery)),
        "J-13/1 has ended by itself, and the core is about to record how"
    );
    sim.input(kill(run, surgery));
    let is_kill = |e: &Event| matches!(e.body, EventBody::AttemptKillOrdered(_));
    assert!(!sim.log.iter().any(is_kill));
}

/// The host never says that the run is over. The core ends it after the deadline
/// that each kill has.
#[test]
fn a_kill_that_no_host_answers_still_ends_as_a_surgery() {
    let (mut sim, run) = Sim::running();
    let surgery = open(&mut sim, 1);
    give(&mut sim, kill(run, surgery));

    sim.wait(Span::mins(30));

    assert_eq!(
        end_of(&sim, run),
        [classified(run, Cause::Surgery, AttestedBy::Core, false)]
    );
    sim.assert_replays();
}

/// `h1` holds the only checkout of T-1. Its next run starts on `h2` from what was
/// pushed, and nothing of `h1` is waited for.
#[test]
fn the_runs_of_a_revoked_host_go_on_elsewhere_and_it_never_comes_back() {
    let (mut sim, run) = Sim::running();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    let surgery = open(&mut sim, 1);

    let ended = give(&mut sim, revoke("h1", Some(surgery)));

    assert_eq!(
        ended[0],
        classified(run, Cause::HostLost, AttestedBy::Core, false)
    );
    let next = at(13, 2);
    assert!(
        ended.contains(&attempt_created(next, "h2", AttemptReason::Infra)),
        "{ended:?}"
    );
    sim.input(minted(next));
    sim.input(accept("h2", next));
    sim.input(started("h2", next));
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
    assert_eq!(
        verdict(&sim, &revoke("h1", Some(surgery))),
        "h1 is revoked already"
    );
    assert_eq!(verdict(&sim, &revoke("h3", None)), "h3 is not a host");
    assert_eq!(
        verdict(&sim, &enrol_host("h1")),
        "h1 is revoked for good. Enrol the machine under another name"
    );

    // Its daemon still runs, and its last calls passed the check of the token.
    sim.input(register("h1", 64, &[run]));
    sim.input(heartbeat("h1"));
    sim.input(started("h1", run));
    sim.input(finish_with_branch(run, HEAD));
    for n in 2..5 {
        sim.input(EventBody::TaskCreated(without_area(n)));
    }
    only_beats(&mut sim, "h2", Span::mins(20));

    assert_eq!(
        sim.state.hosts[&HostId::from("h1")].state,
        HostState::Revoked
    );
    assert_eq!(sim.current(1), next);
    let on_h1 = |(_, a): &(&state::Job, &state::Attempt)| a.host_id == "h1".into();
    assert_eq!(sim.state.live_attempts().filter(on_h1).count(), 0);
    let about_the_host =
        |a: &&Alert| matches!(&a.subject, Subject::Host { host_id } if *host_id == "h1".into());
    assert_eq!(sim.state.alerts.iter().find(about_the_host), None);
    let is_to_h1 = |intent: &Intent| format!("{intent:?}").contains("h1\"");
    assert!(
        !sim.state.outbox().iter().any(is_to_h1),
        "{:?}",
        sim.state.outbox()
    );
    sim.assert_replays();
}

/// A review runs on it, and there is no other host. The review waits, and starts on
/// the next host.
#[test]
fn a_review_on_a_revoked_host_waits_for_another_one() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let run = reviewed_by_the_core(&mut sim);
    let ended = give(&mut sim, revoke("h1", None));

    assert_eq!(
        ended[0],
        classified(run, Cause::HostLost, AttestedBy::Core, false)
    );
    only_beats(&mut sim, "h9", Span::hours(1));
    assert_eq!(sim.state.live_attempts().count(), 0);
    let no_host = |a: &Alert| {
        a.kind == AlertKind::Unfittable && a.subject == Subject::Job { job_id: run.job_id }
    };
    assert!(
        sim.state.alerts.iter().any(no_host),
        "{:?}",
        sim.state.alerts
    );

    sim.input(enrol_host("h2"));
    let placed = sim.input(register("h2", 16, &[]));

    let next = AttemptRef { attempt: 2, ..run };
    assert!(
        placed.contains(&attempt_created(next, "h2", AttemptReason::Infra)),
        "{placed:?}"
    );
    sim.assert_replays();
}

/// The host was told to end a run, and is revoked before it did.
#[test]
fn a_kill_that_is_under_way_ends_with_its_host() {
    let (mut sim, run) = Sim::running();
    let surgery = open(&mut sim, 1);
    give(&mut sim, kill(run, surgery));

    let ended = give(&mut sim, revoke("h1", Some(surgery)));

    assert_eq!(
        ended[0],
        classified(run, Cause::HostLost, AttestedBy::Core, false)
    );
    sim.wait(Span::hours(1));
    let unanswered = |a: &Alert| a.kind == AlertKind::KillUnanswered;
    assert!(
        !sim.state.alerts.iter().any(unanswered),
        "{:?}",
        sim.state.alerts
    );
    sim.assert_replays();
}

/// No host answers the kill in time, and an alert names the host. A revoked host can
/// never answer, so the alert goes with it.
#[test]
fn an_alert_about_a_kill_goes_with_the_host_that_did_not_answer() {
    let (mut sim, run) = Sim::running();
    let surgery = open(&mut sim, 1);
    give(&mut sim, kill(run, surgery));
    sim.wait(Span::mins(30));
    let unanswered = |sim: &Sim| {
        let is_one = |a: &&Alert| a.kind == AlertKind::KillUnanswered;
        sim.state.alerts.iter().filter(is_one).count()
    };
    assert_eq!(unanswered(&sim), 1);

    give(&mut sim, revoke("h1", Some(surgery)));

    assert_eq!(unanswered(&sim), 0);
    sim.assert_replays();
}

/// A report on a host stays until the host starts a run again, which this one never does.
#[test]
fn a_report_on_a_host_goes_when_it_is_revoked() {
    let (mut sim, first) = Sim::running();
    sim.input(death(first, Cause::RuntimeDropped));
    sim.wait(Span::mins(5));
    let second = sim.current(1);
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: second,
        reason: RejectReason::DiskFull,
        detail: String::new(),
    }));
    let reports = |sim: &Sim| {
        let is_one = |a: &&Alert| a.kind == AlertKind::HostRejected;
        sim.state.alerts.iter().filter(is_one).count()
    };
    assert_eq!(reports(&sim), 1);

    give(&mut sim, revoke("h1", None));

    assert_eq!(reports(&sim), 0);
    sim.assert_replays();
}

/// A last call of its daemon passed the check of the token before the revoke, and
/// tells of a run that is over for the core. No kill for it stays owed.
#[test]
fn no_kill_is_owed_to_a_revoked_host() {
    let (mut sim, run) = Sim::running();
    give(&mut sim, revoke("h1", None));

    let ordered = sim.input(started("h1", run));
    assert!(
        matches!(&ordered[..], [EventBody::AttemptKillOrdered(o)] if o.at == run),
        "{ordered:?}"
    );
    sim.tick();

    assert_eq!(sim.state.strays, []);
    sim.assert_replays();
}

/// T-1 is done, and its worktree is on `h1`. That is left to a person.
#[test]
fn nothing_is_cleaned_up_on_a_revoked_host() {
    let (mut sim, run) = Sim::running();
    sim.input(finish_with_branch(run, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        merge_commit_sha: Some("m7".into()),
        ..observation(HEAD, STOPPED)
    }));
    let cleanups = |sim: &Sim| {
        let outbox = sim.state.outbox();
        let is_one = |i: &&Intent| matches!(i, Intent::Cleanup { .. });
        outbox.iter().filter(is_one).count()
    };
    assert_eq!(cleanups(&sim), 1);

    give(&mut sim, revoke("h1", None));

    assert_eq!(cleanups(&sim), 0);
    sim.assert_replays();
}

/// The core starts again while a kill and an `unstick` wait. It forgets neither.
#[test]
fn a_restart_of_the_core_keeps_what_a_surgery_asked_for() {
    let (mut killed, run) = Sim::running();
    let surgery = open(&mut killed, 1);
    give(&mut killed, kill(run, surgery));
    let owed = killed.state.outbox();
    assert_eq!(
        owed,
        [Intent::Kill {
            at: run,
            host_id: "h1".into(),
            reason: KillReason::Surgery,
        }]
    );

    killed.boot(config(None));
    assert_eq!(killed.state.outbox(), owed);
    // Its daemon links again, and that ends each run on it. No count here either.
    killed.input(register("h1", 16, &[run]));
    let own = classified(run, Cause::CoreRestart, AttestedBy::Core, false);
    assert_eq!(end_of(&killed, run), [own]);
    assert_eq!(killed.current(1), at(13, 2));

    let mut waits = red_pr();
    let surgery = open(&mut waits, 1);
    waits.input(stop(true));
    give(&mut waits, unstick_in(Some(surgery)));
    waits.boot(config(None));
    waits.input(register("h1", 16, &[]));
    assert!(waits.state.tasks[&TaskId(1)].unstick.is_some());
    let launched = waits.input(stop(false));
    let new = waits.current(1);
    assert!(launched.contains(&attempt_created(new, "h1", AttemptReason::Unstick)));
    // The close comes after the launch, and takes nothing back.
    assert_eq!(close(&mut waits, surgery), []);
    assert_eq!(waits.current(1), new);
    waits.assert_no_launch_under_a_hard_stop();
    killed.assert_replays();
    waits.assert_replays();
}
