//! An alert with an end clears at that end, not a tick later.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::json;

fn reject(at: AttemptRef, reason: RejectReason) -> EventBody {
    EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at,
        reason,
        detail: "why".into(),
    })
}

fn on_h1(kind: AlertKind, detail: &str) -> Alert {
    Alert {
        kind,
        subject: Subject::Host {
            host_id: "h1".into(),
        },
        detail: detail.into(),
    }
}

/// T-1 has J-13 and T-2 has J-19, both assigned to `h1`.
fn two_rows() -> (Sim, AttemptRef, AttemptRef) {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(add_task(2, Priority::P2));
    let (first, second) = (sim.current(1), sim.current(2));
    (sim, first, second)
}

#[test]
fn a_rate_limit_alert_clears_when_the_limit_ends() {
    let mut sim = Sim::ready();
    sim.input(EventBody::GhRateLimited(GhRateLimited {
        repo: REPO.into(),
        status: 403,
        retry_after_s: Some(120),
        until: T0 + Span::secs(120),
    }));
    let stale = || {
        EventBody::AlertCleared(Alert {
            kind: AlertKind::GithubStale,
            subject: Subject::Repo { repo: REPO.into() },
            detail: "rate limited until 1797000120000".into(),
        })
    };

    let before_the_end = sim.wait(Span(119_999));
    let at_the_end = sim.wait(Span(1));

    assert_eq!(before_the_end, vec![]);
    assert_eq!(at_the_end, vec![stale()]);
}

// ---------- the alerts on a host (F6-J58) ----------

/// `h1` does not start J-13/1, and gets J-13/2 at once.
fn missed() -> (Sim, Alert) {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    sim.input(minted(at(13, 1)));
    sim.wait(Span::mins(10));
    let alert = on_h1(
        AlertKind::StartDeadline,
        "J-13: an attempt was not started in 600 s",
    );
    assert_eq!(sim.state.alerts, std::slice::from_ref(&alert));
    (sim, alert)
}

#[test]
fn a_missed_start_is_over_when_the_host_starts_the_same_job() {
    let (mut sim, alert) = missed();
    let again = at(13, 2);
    sim.input(minted(again));
    let on_accept = sim.input(accept("h1", again));

    let on_start = sim.input(started("h1", again));

    assert_eq!(on_accept, vec![]);
    assert_eq!(on_start, [EventBody::AlertCleared(alert)]);
    sim.assert_replays();
}

#[test]
fn a_missed_start_is_over_when_the_host_starts_another_job() {
    let (mut sim, alert) = missed();
    sim.input(add_task(2, Priority::P2));

    sim.start(sim.current(2));

    assert_eq!(sim.state.alerts, []);
    // The next one that it misses is another report, of the same words.
    sim.input(minted(at(13, 2)));
    sim.wait(Span::mins(10));
    assert_eq!(sim.state.alerts, [alert]);
    sim.assert_replays();
}

/// A run from before says nothing about the start that the host missed later,
/// and a run on another host says nothing about this one.
#[test]
fn a_missed_start_stands_with_an_older_run_and_with_a_run_elsewhere() {
    let (mut sim, first, second) = two_rows();
    sim.start(second);
    sim.input(minted(first));
    sim.wait(Span::mins(10));
    let alerts = [on_h1(
        AlertKind::StartDeadline,
        &format!("{}: an attempt was not started in 600 s", first.job_id),
    )];
    let with_an_older_run = sim.state.alerts.clone();
    // `h1` has no room any more, and `h2` has.
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    sim.input(register("h1", 2, &[second, sim.current(1)]));
    let elsewhere = sim.current(1);
    assert_eq!(
        sim.state.attempt(elsewhere).map(|a| a.host_id.clone()),
        Some("h2".into())
    );

    sim.input(minted(elsewhere));
    sim.input(accept("h2", elsewhere));
    sim.input(started("h2", elsewhere));

    assert_eq!(with_an_older_run, alerts);
    assert_eq!(sim.state.alerts, alerts);
    sim.assert_replays();
}

/// What a job asks for can cause `worktree-failed` and `other`, so the start of
/// another job disproves only the reasons that are about the host.
#[test]
fn a_reject_is_over_when_the_host_starts_another_job_if_the_reason_is_the_hosts() {
    let cases = [
        (RejectReason::RuntimeUnavailable, true),
        (RejectReason::DiskFull, true),
        (RejectReason::Capacity, true),
        (RejectReason::WorktreeFailed, false),
        (RejectReason::Other, false),
    ];
    for (reason, is_over) in cases {
        let (mut sim, first, second) = two_rows();
        sim.input(minted(first));
        sim.input(reject(first, reason));
        assert_eq!(sim.state.alerts.len(), 1, "{reason:?}");

        sim.start(second);

        assert_eq!(sim.state.alerts.is_empty(), is_over, "{reason:?}");
        sim.assert_replays();
    }
}

/// Two rows on `claude-cli` and a review on `other-cli`, all assigned to `h1`.
fn two_runtimes() -> (Sim, AttemptRef, AttemptRef, AttemptRef) {
    let mut with_two = config_with_complex(None);
    if let Some(choices) = with_two.tiers.get_mut(&Tier::Complex) {
        for choice in choices {
            choice.runtime = "other-cli".into();
        }
    }
    let mut both = registration("h1", 16, &[]);
    both.runtimes.push(RuntimeInfo {
        runtime: "other-cli".into(),
        ..runtime(true, 4)
    });
    let mut sim = Sim::ready_with(with_two);
    sim.input(EventBody::HostRegistered(both));
    sim.input(add_task(1, Priority::P2));
    sim.input(add_task(2, Priority::P2));
    let (first, second) = (sim.current(1), sim.current(2));
    let review = place_review(&mut sim, head(7, HEAD)).0;
    (sim, first, second, at(review, 1))
}

#[test]
fn a_missing_runtime_is_over_only_when_the_host_starts_that_runtime() {
    let (mut sim, first, second, review) = two_runtimes();
    sim.input(minted(first));
    sim.input(reject(first, RejectReason::RuntimeUnavailable));
    let alert = on_h1(
        AlertKind::HostRejected,
        &format!("{first}: runtime-unavailable"),
    );

    sim.start(review);
    let after_the_other = sim.state.alerts.clone();
    sim.start(second);

    assert_eq!(after_the_other, [alert]);
    assert_eq!(sim.state.alerts, []);
}

/// One runtime of a host can hang while another works.
#[test]
fn a_missed_start_is_over_only_when_the_host_starts_that_runtime() {
    let (mut sim, first, second, review) = two_runtimes();
    sim.input(minted(first));
    sim.input(accept("h1", first));
    // Their deadlines are later than the one of `first`.
    sim.wait(Span::mins(5));
    for later in [second, review] {
        sim.input(minted(later));
        sim.input(accept("h1", later));
    }
    sim.wait(Span::mins(5));
    let alert = on_h1(
        AlertKind::StartDeadline,
        &format!("{}: an attempt was not started in 600 s", first.job_id),
    );
    let missed = sim.state.alerts.clone();

    sim.input(started("h1", review));
    let after_the_other = sim.state.alerts.clone();
    sim.input(started("h1", second));

    assert_eq!(missed, std::slice::from_ref(&alert));
    assert_eq!(after_the_other, [alert]);
    assert_eq!(sim.state.alerts, []);
}

/// `h1` could not make the worktree of T-1.
fn worktree_failed() -> (Sim, AttemptRef, Alert) {
    let (mut sim, first, second) = two_rows();
    sim.input(minted(first));
    sim.input(reject(first, RejectReason::WorktreeFailed));
    let alert = on_h1(
        AlertKind::HostRejected,
        &format!("{first}: worktree-failed"),
    );
    assert_eq!(sim.state.alerts, std::slice::from_ref(&alert));
    (sim, second, alert)
}

/// The next attempt of T-1, once it is on a host.
fn placed(sim: &mut Sim) -> AttemptRef {
    while !sim
        .state
        .attempt(sim.current(1))
        .is_some_and(|attempt| attempt.state.is_live())
    {
        sim.wait(Span::mins(1));
    }
    sim.current(1)
}

#[test]
fn a_worktree_that_failed_is_over_when_the_host_starts_the_row() {
    let (mut sim, _, _) = worktree_failed();
    let again = placed(&mut sim);

    sim.start(again);

    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

#[test]
fn a_worktree_that_failed_is_over_when_the_row_has_ended() {
    let (mut sim, second, alert) = worktree_failed();
    // `h1` has no room any more, and `h2` has.
    sim.input(register("h1", 2, &[second]));
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 16, &[]));
    let on_h2 = placed(&mut sim);
    sim.input(minted(on_h2));
    sim.input(accept("h2", on_h2));
    sim.input(started("h2", on_h2));
    let while_it_runs = sim.state.alerts.clone();
    let mut finished = result(on_h2, worker_payload(&json!({"outcome": "finish"})), None);
    if let EventBody::ResultReceived(e) = &mut finished {
        e.host_id = "h2".into();
    }

    sim.input(finished);

    assert_eq!(while_it_runs, [alert]);
    assert!(sim.task_state(1).is_terminal());
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// The start that `h1` missed is about `h1`, and its reject was about that
/// review.
#[test]
fn a_merge_ends_a_worktree_that_failed_and_no_missed_start() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(green(HEAD));
    let job = active_review(&sim, 7)
        .map(|(job, _)| job)
        .unwrap_or_default();
    sim.input(minted(at(job, 1)));
    sim.wait(Span::mins(10));
    sim.wait(Span::mins(6));
    sim.input(reject(at(job, 2), RejectReason::WorktreeFailed));
    let missed = on_h1(
        AlertKind::StartDeadline,
        &format!("J-{job}: an attempt was not started in 600 s"),
    );
    let rejected = on_h1(
        AlertKind::HostRejected,
        &format!("J-{job}/2: worktree-failed"),
    );
    assert_eq!(sim.state.alerts, [missed.clone(), rejected]);

    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    sim.input(observed(merged));

    let mut after = sim.state.alerts.clone();
    after.retain(|alert| matches!(alert.subject, Subject::Host { .. }));
    assert_eq!(after, [missed]);
    sim.assert_replays();
}
