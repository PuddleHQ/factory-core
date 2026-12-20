//! The landing record's state from one GitHub observation (flow 6 §1),
//! folded with no rule run after it.

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

/// T-1 running with PR 7 at `HEAD` linked. `settings` says whether the
/// repo's ruleset, which requires `ci`, is read back.
fn linked(settings: bool) -> Sim {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    if settings {
        sim.input(settings_applied());
    }
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 16, &[]));
    let at = sim.start_task(1);
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim
}

/// The landing state after `seen` is folded in.
fn state_after(sim: &Sim, seen: PrObserved) -> LandingState {
    let mut state = sim.state.clone();
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body: observed(seen),
    });
    state.landing(&pr(7)).expect("PR 7 has a record").state
}

fn named(name: &str, required: bool, conclusion: Option<Conclusion>) -> Check {
    Check {
        name: name.into(),
        required,
        conclusion,
        run_id: None,
    }
}

fn with_checks(checks: Vec<Check>) -> PrObserved {
    PrObserved {
        checks,
        ..observation(HEAD, None)
    }
}

const PASS: Option<Conclusion> = Some(Conclusion::Success);
const FAIL: Option<Conclusion> = Some(Conclusion::Failure);

#[test]
fn a_failing_check_is_red_only_when_github_or_the_ruleset_requires_it() {
    let sim = linked(true);
    let optional = with_checks(vec![named("ci", true, PASS), named("lint", false, FAIL)]);
    let required_by_github =
        with_checks(vec![named("ci", true, PASS), named("codeql", true, FAIL)]);
    let required_by_ruleset = with_checks(vec![named("ci", false, FAIL)]);

    assert_eq!(state_after(&sim, optional), LandingState::Green);
    assert_eq!(state_after(&sim, required_by_github), LandingState::Red);
    assert_eq!(state_after(&sim, required_by_ruleset), LandingState::Red);
}

#[test]
fn green_needs_the_rulesets_checks_and_githubs_required_checks_to_pass() {
    let sim = linked(true);
    let github_required_pending =
        with_checks(vec![named("ci", true, PASS), named("codeql", true, None)]);
    let ruleset_check_passing_unflagged = with_checks(vec![named("ci", false, PASS)]);
    let ruleset_check_pending_beside_a_passing_one =
        with_checks(vec![named("ci", false, None), named("lint", false, PASS)]);

    assert_eq!(
        state_after(&sim, github_required_pending),
        LandingState::Open
    );
    assert_eq!(
        state_after(&sim, ruleset_check_passing_unflagged),
        LandingState::Green
    );
    assert_eq!(
        state_after(&sim, ruleset_check_pending_beside_a_passing_one),
        LandingState::Open
    );
}

#[test]
fn a_head_is_never_green_before_the_ruleset_is_read_back() {
    let sim = linked(false);

    assert_eq!(
        state_after(&sim, observation(HEAD, PASS)),
        LandingState::Open
    );
}

#[test]
fn auto_merge_pinned_to_the_head_is_armed_and_one_pinned_elsewhere_is_not() {
    let sim = linked(true);
    let pinned = |head: &str| PrObserved {
        auto_merge: Some(AutoMerge {
            expected_head: head.into(),
        }),
        ..observation(HEAD, PASS)
    };

    assert_eq!(state_after(&sim, pinned(HEAD)), LandingState::Armed);
    assert_eq!(state_after(&sim, pinned(HEAD2)), LandingState::Green);
}
