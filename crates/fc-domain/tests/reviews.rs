//! Flow 6 §3.5, groups 2 and 3: the rejects of a review that count, and the
//! end of a review that nobody needs any more.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

/// The review of a `ready` core: its `job.created` is event 13.
const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};
/// What the id of J-13 adds to each wait of the schedule.
const JITTER: Span = Span::secs(13);

/// A review runs in the tier `complex` (F6-J15).
fn ready() -> Sim {
    let mut config = config(None);
    let standard = config.tiers.get(&Tier::Standard).cloned();
    config.tiers.extend(standard.map(|t| (Tier::Complex, t)));
    Sim::ready_with(config)
}

fn requested(pr: u64, sha: &str) -> EventBody {
    EventBody::JobRequested(JobRequested {
        job: Taskless {
            work: TasklessWork::Review {
                subject: ReviewSubject {
                    repo: REPO.into(),
                    pr,
                    head_sha: sha.into(),
                },
            },
            priority: None,
        },
    })
}

fn rejected(at: AttemptRef, reason: RejectReason) -> EventBody {
    EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at,
        reason,
        detail: "no".into(),
    })
}

fn host_rejected(detail: &str) -> EventBody {
    alert(
        AlertKind::HostRejected,
        Subject::Host {
            host_id: "h1".into(),
        },
        detail,
    )
}

/// The attempts of J-13 that a pass made.
fn attempts(decisions: &[EventBody]) -> Vec<u32> {
    decisions
        .iter()
        .filter_map(|body| {
            let EventBody::AttemptCreated(created) = body else {
                return None;
            };
            Some(created.at.attempt)
        })
        .collect()
}

/// Has attempts 1 to `n` of J-13 rejected, each as soon as it is placed.
/// Returns the decisions on each reject.
fn reject_in_a_row(sim: &mut Sim, n: u32) -> Vec<Vec<EventBody>> {
    (1..=n)
        .map(|attempt| {
            while sim.state.attempt(at(13, attempt)).is_none() {
                sim.wait(Span::secs(20));
            }
            sim.input(rejected(at(13, attempt), RejectReason::WorktreeFailed))
        })
        .collect()
}

#[test]
fn a_reject_that_counts_waits_5_minutes_and_not_one_tick() {
    let mut sim = ready();
    sim.input(requested(7, HEAD));
    let until = T0 + Span::mins(5) + JITTER;

    let decisions = sim.input(rejected(J, RejectReason::WorktreeFailed));
    let before = sim.wait(Span(until.0 - T0.0 - 1));
    let after = sim.wait(Span(1));

    assert_eq!(
        decisions,
        vec![
            released(J, ReleaseCause::Rejected),
            host_rejected("J-13/1: worktree-failed"),
            job_held(13, backoff(until)),
        ]
    );
    assert_eq!(attempts(&before), Vec::<u32>::new());
    assert_eq!(attempts(&after), [2]);
    assert_eq!(sim.state.jobs[&JobId(13)].counted_deaths, 0);
}

#[test]
fn the_fifth_reject_in_a_row_that_counts_fails_the_job_after_3_hours() {
    let mut sim = ready();
    sim.input(requested(7, HEAD));

    let rejects = reject_in_a_row(&mut sim, 5);
    let failed_at = sim.clock;
    let later = sim.wait(Span::hours(7));

    let held: Vec<&EventBody> = rejects[..4].iter().map(|pass| &pass[2]).collect();
    let starts: Vec<Timestamp> = sim.state.jobs[&JobId(13)]
        .attempts
        .iter()
        .map(|attempt| attempt.created_at)
        .collect();
    let waits = [5, 15, 45, 120].map(|mins| Span::mins(mins) + JITTER);
    let expected: Vec<EventBody> = waits
        .iter()
        .zip(&starts)
        .map(|(wait, start)| job_held(13, backoff(*start + *wait)))
        .collect();
    assert_eq!(held, expected.iter().collect::<Vec<_>>());
    assert_eq!(
        rejects[4],
        vec![
            released(at(13, 5), ReleaseCause::Rejected),
            host_rejected("J-13/5: worktree-failed"),
            job_finished(13, JobOutcome::Failed),
            alert(
                AlertKind::SubjectJobFailed,
                Subject::Job { job_id: JobId(13) },
                "5 rejects in a row that count, the last worktree-failed"
            ),
        ]
    );
    assert!(failed_at - T0 >= Span::mins(185), "{:?}", failed_at - T0);
    assert_eq!(attempts(&later), Vec::<u32>::new());
    assert_eq!(sim.state.jobs[&JobId(13)].attempts.len(), 5);
    // Its waits were known, so none of them was a standstill.
    let idle =
        |body: &EventBody| matches!(body, EventBody::AlertRaised(a) if a.kind == AlertKind::Idle);
    let first_idle = sim.log.iter().find(|event| idle(&event.body));
    assert_eq!(
        first_idle.map(|event| event.recorded_at),
        Some(failed_at + Span::hours(2))
    );
    sim.assert_replays();
}

#[test]
fn an_accept_ends_the_row_of_rejects_and_leaves_the_backoff_of_deaths() {
    let mut sim = ready();
    sim.input(requested(7, HEAD));
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));
    let fifth = at(13, 5);
    sim.start(fifth);
    let died_at = sim.clock;

    let on_death = sim.input(death(fifth, Cause::Network));
    sim.wait(Span::mins(6));
    let rejected_at = sim.clock;
    let on_reject = sim.input(rejected(at(13, 6), RejectReason::Other));

    let first_step = Span::mins(5) + JITTER;
    assert_eq!(
        on_death.last(),
        Some(&job_held(13, backoff(died_at + first_step)))
    );
    assert_eq!(
        on_reject,
        vec![
            released(at(13, 6), ReleaseCause::Rejected),
            host_rejected("J-13/6: other"),
            job_held(13, backoff(rejected_at + first_step)),
        ]
    );
}

#[test]
fn a_reject_for_a_reason_of_the_host_never_counts() {
    let mut sim = ready();
    sim.input(requested(7, HEAD));
    // Four that count come first, so one more of them would end the job.
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));

    let of_the_host = [
        RejectReason::Capacity,
        RejectReason::DiskFull,
        RejectReason::RuntimeUnavailable,
    ];
    for (attempt, reason) in (5..15).zip(of_the_host.into_iter().cycle()) {
        let decisions = sim.input(rejected(at(13, attempt), reason));
        assert_eq!(
            decisions.last(),
            Some(&job_held(13, backoff(sim.clock + Span::secs(15)))),
            "attempt {attempt}"
        );
        assert_eq!(attempts(&sim.wait(Span::secs(15))), [attempt + 1]);
    }
    let last = sim.input(rejected(at(13, 15), RejectReason::Other));

    assert_eq!(last[2], job_finished(13, JobOutcome::Failed));
}

#[test]
fn a_death_before_the_accept_leaves_the_count_of_rejects() {
    let mut sim = ready();
    sim.input(requested(7, HEAD));
    reject_in_a_row(&mut sim, 4);
    sim.wait(Span::mins(121));

    // The host never answers the `Assign`, and the start deadline ends it.
    let unanswered = sim.wait(Span::mins(10));
    let fifth = sim.input(rejected(at(13, 6), RejectReason::WorktreeFailed));

    assert_eq!(attempts(&unanswered), [6]);
    assert_eq!(fifth[2], job_finished(13, JobOutcome::Failed));
}

#[test]
fn the_row_of_a_task_is_placed_again_after_each_reject_whatever_its_reason() {
    let mut sim = ready();
    sim.input(add_task(1, Priority::P2));

    for attempt in 1..=6 {
        let decisions = sim.input(rejected(at(13, attempt), RejectReason::WorktreeFailed));
        let until = sim.clock + Span::secs(15);
        assert_eq!(
            decisions,
            vec![
                released(at(13, attempt), ReleaseCause::Rejected),
                host_rejected(&format!("J-13/{attempt}: worktree-failed")),
                changed(
                    1,
                    TaskState::Running,
                    queued(Some(until)),
                    TransitionCause::Rejected
                ),
                row_held(1, backoff(until)),
            ]
        );
        sim.wait(Span::secs(15));
    }
}
