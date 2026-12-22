//! Flow 5 §7.2: a reported death that waits for the usage-feed check is
//! classified by that check, and a re-register or a lost host does not end
//! it first as an uncounted `core-restart` or `host-lost`.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

/// T-1's attempt on the subscription pool, dead of an unknown cause that no
/// usage sample has explained yet.
fn pending_unknown_death() -> (Sim, AttemptRef) {
    let mut sim = Sim::ready_on_subscription();
    sim.input(sample(10, 10, T0));
    let at = sim.start_task(1);
    assert_eq!(sim.input(death(at, Cause::Unknown)), vec![]);
    (sim, at)
}

fn classifications(decisions: &[EventBody]) -> Vec<EventBody> {
    let is_classified = |d: &&EventBody| matches!(d, EventBody::DeathClassified(_));
    decisions.iter().filter(is_classified).cloned().collect()
}

fn counted_unknown(at: AttemptRef) -> Vec<EventBody> {
    vec![classified(at, Cause::Unknown, AttestedBy::FeedCheck, true)]
}

#[test]
fn a_daemon_that_registers_again_leaves_the_death_to_the_feed_check() {
    let (mut sim, at) = pending_unknown_death();
    sim.advance(Span::secs(40));

    let on_register = sim.input(register("h1", 16, &[at]));
    let on_sample = sim.input(sample(50, 10, sim.clock));

    assert_eq!(classifications(&on_register), vec![]);
    assert_eq!(classifications(&on_sample), counted_unknown(at));
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 1);
}

#[test]
fn a_daemon_that_registers_under_a_new_boot_leaves_the_death_to_the_feed_check() {
    let (mut sim, at) = pending_unknown_death();
    let mut restarted = registration("h1", 16, &[]);
    restarted.boot_id = "h1-boot-2".into();
    sim.advance(Span::secs(40));

    let on_register = sim.input(EventBody::HostRegistered(restarted));
    let on_sample = sim.input(sample(50, 10, sim.clock));

    assert_eq!(classifications(&on_register), vec![]);
    assert_eq!(classifications(&on_sample), counted_unknown(at));
}

#[test]
fn a_host_that_is_lost_leaves_the_death_to_the_feed_check() {
    let (mut sim, at) = pending_unknown_death();
    let lost = EventBody::HostLost(HostSilence {
        host_id: "h1".into(),
        silence_s: 600,
    });

    sim.advance(Span::secs(30)).tick();
    let on_loss = sim.advance(Span::secs(570)).tick();
    let once_stale = sim.advance(Span::mins(10)).tick();

    assert_eq!(on_loss, vec![lost]);
    assert_eq!(classifications(&once_stale), counted_unknown(at));
}
