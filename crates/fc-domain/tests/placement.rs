//! Flow 5 §2.1 placement over more than one host and against a job cap.

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::*;

fn host_of(sim: &Sim, n: u64) -> HostId {
    let at = sim.current(n);
    sim.state.attempt(at).expect("attempt").host_id.clone()
}

#[test]
fn placement_compares_the_cores_left_free_not_their_share() {
    // h2 has twice the cores of h1. With two workers on it, it still has
    // more cores left after a third (20 against 12), at a smaller share.
    let mut sim = Sim::ready();
    sim.input(enrol_host("h2"));
    sim.input(register("h2", 32, &[]));

    for n in 1..=3 {
        sim.input(EventBody::TaskCreated(without_area(n)));
    }

    let hosts: Vec<HostId> = (1..=3).map(|n| host_of(&sim, n)).collect();
    assert_eq!(hosts, vec!["h2".into(), "h2".into(), "h2".into()]);
}

#[test]
fn max_jobs_admits_live_attempts_up_to_the_cap() {
    let mut sim = Sim::ready();
    let mut capped = registration("h1", 16, &[]);
    capped.properties.max_jobs = Some(2);
    sim.input(EventBody::HostRegistered(capped));

    for n in 1..=3 {
        sim.input(EventBody::TaskCreated(without_area(n)));
    }

    assert_eq!(host_of(&sim, 1), HostId::from("h1"));
    assert_eq!(host_of(&sim, 2), HostId::from("h1"));
    assert_eq!(sim.task_state(3), queued(None));
    assert_eq!(
        Board::of(&sim.state).place(&Candidate::Row(&sim.state.tasks[&TaskId(3)])),
        Err(no_slot(&["linux"]))
    );
}
