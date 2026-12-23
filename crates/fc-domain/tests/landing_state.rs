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

/// The settings can be read back after the first poll of the PR. The next poll
/// shows nothing new, so no observation would move it.
#[test]
fn a_head_that_was_seen_before_the_ruleset_is_armed_when_the_ruleset_is_read_back() {
    let mut sim = linked(false);

    let on_green = sim.input(green(HEAD));
    let on_ruleset = sim.input(settings_applied());

    assert_eq!(on_green, []);
    assert_eq!(
        on_ruleset,
        [EventBody::LanderArmRequested(LanderArm {
            pr: pr(7),
            head_sha: HEAD.into(),
        })]
    );
    sim.assert_replays();
}

/// "Every required check passed" held for a head with no check at all
/// when the ruleset required none, and the core armed it (F6-J18).
#[test]
fn a_ruleset_that_requires_no_check_makes_no_head_green() {
    let mut sim = linked(false);
    sim.input(EventBody::RepoSettingsApplied(RepoSettingsApplied {
        repo: REPO.into(),
        ruleset: "factory".into(),
        required_checks: Vec::new(),
        auto_delete_branches: true,
        merge_queue: true,
    }));
    let no_check = with_checks(Vec::new());
    let optional_passing = with_checks(vec![named("lint", false, PASS)]);
    let flagged_passing = with_checks(vec![named("ci", true, PASS)]);

    assert_eq!(state_after(&sim, no_check), LandingState::Open);
    assert_eq!(state_after(&sim, optional_passing), LandingState::Open);
    assert_eq!(state_after(&sim, flagged_passing), LandingState::Open);
}

/// J125: GitHub's auto-merge names no head, so only the core's own
/// `lander.armed` makes a head armed.
#[test]
fn auto_merge_on_at_github_does_not_make_a_head_armed() {
    let sim = linked(true);
    let auto_merge_on = PrObserved {
        auto_merge: true,
        ..observation(HEAD, PASS)
    };

    assert_eq!(state_after(&sim, auto_merge_on), LandingState::Green);
}

/// No poll records the rules of a repo before its settings are read back
/// (F6-J18). The fold takes any log, and such a record sets nothing.
#[test]
fn rules_observed_before_the_settings_are_read_back_set_nothing() {
    let mut sim = linked(false);
    let before = sim.state.landings.clone();

    let decisions = sim.input(EventBody::GhRulesObserved(RulesObserved {
        repo: REPO.into(),
        required_checks: vec!["ci".into(), "review".into()],
    }));

    assert_eq!(decisions, []);
    assert_eq!(sim.state.repos[&RepoName::from(REPO)].settings, None);
    assert_eq!(sim.state.landings, before);
    sim.assert_replays();
}
