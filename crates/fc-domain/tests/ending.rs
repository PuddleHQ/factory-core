//! An attempt that is already ending is not killed again, a kill needs a
//! host session of this boot, and an expired token is not revoked.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

fn kills(decisions: &[EventBody]) -> Vec<&EventBody> {
    decisions
        .iter()
        .filter(|d| matches!(d, EventBody::AttemptKillOrdered(_)))
        .collect()
}

fn kill(at: AttemptRef, reason: KillReason) -> EventBody {
    EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at,
        host_id: "h1".into(),
        reason,
    })
}

/// T-1 running on the subscription pool, with a fresh sample under the line.
fn running_on_subscription() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    (sim, at)
}

#[test]
fn a_hung_run_whose_death_is_reported_is_not_killed() {
    let (mut sim, at) = running_on_subscription();
    sim.wait(Span::mins(19));
    // The pool has no sample after the death: it waits to be classified.
    sim.input(death(at, Cause::Unknown));

    let past_idle = sim.wait(Span::mins(2));

    assert_eq!(kills(&past_idle), Vec::<&EventBody>::new());
    assert!(
        sim.state
            .attempt(at)
            .is_some_and(|a| a.death_report.is_some() && a.state.is_live())
    );
}

#[test]
fn a_hung_run_is_killed_when_no_end_is_reported() {
    let (mut sim, at) = running_on_subscription();
    sim.wait(Span::mins(19));

    let past_idle = sim.wait(Span::mins(2));

    assert_eq!(kills(&past_idle), vec![&kill(at, KillReason::HungIdle)]);
}

#[test]
fn a_hung_run_is_not_killed_before_its_host_registers_with_this_boot() {
    let (mut sim, at) = Sim::running();
    sim.boot(config(None));

    let past_idle = sim.wait(Span::mins(21));

    assert_eq!(kills(&past_idle), Vec::<&EventBody>::new());
    assert_eq!(sim.attempt_state(at), state::AttemptState::Running);
}

#[test]
fn a_limit_signal_after_a_reported_death_orders_no_kill() {
    let (mut sim, at) = running_on_subscription();
    sim.input(death(at, Cause::Unknown));

    let decisions = sim.input(limit_error(at, T0 + Span::hours(1)));

    assert_eq!(kills(&decisions), Vec::<&EventBody>::new());
    assert_eq!(
        decisions[0],
        EventBody::UsageLimitHit(UsageLimitHit {
            pool: POOL.into(),
            reset_at: T0 + Span::hours(1),
            source: LimitSource::Runtime,
            at,
        })
    );
}

#[test]
fn a_limit_signal_on_a_run_with_no_end_orders_its_kill() {
    let (mut sim, at) = running_on_subscription();

    let decisions = sim.input(limit_error(at, T0 + Span::hours(1)));

    assert_eq!(kills(&decisions), vec![&kill(at, KillReason::UsageLimit)]);
}

/// T-1's first attempt started with a token that expires at `expires_at`.
fn started_with_token(expires_at: Timestamp) -> (Sim, AttemptRef) {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    let mut token = minted(at);
    if let EventBody::TokenMinted(e) = &mut token {
        e.expires_at = Some(expires_at);
    }
    sim.input(token);
    sim.input(accept("h1", at));
    sim.input(started("h1", at));
    (sim, at)
}

fn revokes(decisions: &[EventBody]) -> Vec<&EventBody> {
    decisions
        .iter()
        .filter(|d| matches!(d, EventBody::TokenRevokeOrdered(_)))
        .collect()
}

#[test]
fn a_token_is_revoked_at_the_end_only_while_it_is_unexpired() {
    let expiry = T0 + Span::mins(10);
    let (mut fresh, fresh_at) = started_with_token(expiry);
    let (mut expired, expired_at) = started_with_token(expiry);
    fresh.wait(Span(Span::mins(10).0 - 1));
    expired.wait(Span::mins(10));

    let fresh_end = fresh.input(death(fresh_at, Cause::Network));
    let expired_end = expired.input(death(expired_at, Cause::Network));

    assert_eq!(revokes(&fresh_end), vec![&revoke_ordered(fresh_at)]);
    assert_eq!(revokes(&expired_end), Vec::<&EventBody>::new());
}
