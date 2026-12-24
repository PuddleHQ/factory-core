//! Flow 6 §3.5, group 13: the faults of a review that need no process to die.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;

/// The heads that got a verdict, in order.
fn judged(sim: &Sim) -> Vec<&str> {
    let mut heads = Vec::new();
    for event in &sim.log {
        if let EventBody::JudgmentRecorded(judgment) = &event.body {
            let review = judgment.judged.review();
            heads.extend(review.map(|review| review.subject.head_sha.as_str()));
        }
    }
    heads
}

/// The heads that the core owes a status and an arm, each in order.
fn owed(sim: &Sim) -> [Vec<String>; 2] {
    let [mut posts, mut arms] = [vec![], vec![]];
    for effect in sim.state.outbox() {
        if let Intent::PostStatus { status, .. } = &effect {
            posts.push(status.sha.clone());
        }
        if let Intent::Arm { head_sha, .. } = effect {
            arms.push(head_sha);
        }
    }
    [posts, arms]
}

/// The host was only cut off, so its daemon still has the run, and delivers
/// what that one said.
#[test]
fn a_host_that_is_silent_for_ten_minutes_costs_an_attempt_and_no_second_verdict() {
    let mut sim = landing_on(&["ci", "review"]);
    let first = start_review(&mut sim, head(7, HEAD));
    let second = at(first.job_id.0, 2);

    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::secs(570)).tick();
    let lost = sim.attempt_state(first);
    let back = sim.input(register("h1", 16, &[first]));
    sim.start(second);
    let late = sim.input(verdict_of(first, "block", &[true]));
    let judged_late = judged(&sim).len();
    sim.input(verdict_of(second, "pass", &[]));

    let uncounted = AttemptState::Dead {
        cause: Cause::HostLost,
        counted: false,
    };
    assert_eq!(lost, uncounted);
    let EventBody::HostSessionOpened(session) = &back[0] else {
        unreachable!("{back:?}")
    };
    let kill = Disposition {
        at: first,
        action: DispositionAction::Kill,
    };
    assert_eq!(session.dispositions, [kill]);
    assert_eq!((late, judged_late), (vec![], 0));
    assert_eq!(judged(&sim), [HEAD]);
    assert_eq!(owed(&sim), [[HEAD], [HEAD]]);
    sim.assert_replays();
}

#[test]
fn two_pull_requests_on_one_slot_get_one_review_after_the_other() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    open_pr(&mut sim, 2, 8, HEAD2);
    let mut one_slot = registration("h1", 16, &[]);
    one_slot.runtimes = vec![runtime(true, 1)];
    sim.input(EventBody::HostRegistered(one_slot));
    for (pr, sha) in [(7, HEAD), (8, HEAD2)] {
        let ci = observation(sha, Some(Conclusion::Success));
        sim.input(observed(PrObserved { pr, ..ci }));
    }

    let mut attempts = Vec::new();
    for (pr, sha) in [(7, HEAD), (8, HEAD2)] {
        let of = |sim: &Sim, pr| {
            let job = active_review(sim, pr).map(|(job, _)| JobId(job));
            job.map_or(0, |job| sim.state.jobs[&job].attempts.len())
        };
        attempts.push([of(&sim, 7), of(&sim, 8)]);
        let review = start_review(&mut sim, head(pr, sha));
        sim.input(verdict_of(review, "pass", &[]));
    }

    assert_eq!(attempts, [[1, 0], [0, 1]]);
    assert_eq!(judged(&sim), [HEAD, HEAD2]);
    assert_eq!(owed(&sim), [[HEAD, HEAD2], [HEAD, HEAD2]]);
    sim.assert_replays();
}
