//! J101: only the newest attempt of a task's current job is current.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::TaskUnstuck;
use fc_domain::*;

#[test]
fn only_the_newest_attempt_of_the_current_job_is_current() {
    let (mut sim, first) = Sim::running();
    sim.input(death(first, Cause::Network));
    sim.wait(Span::mins(6));
    let second = sim.current(1);

    assert_eq!(second, at(13, 2));
    assert!(!sim.state.is_current(first));
    assert!(sim.state.is_current(second));
    assert!(!sim.state.is_current(at(13, 3)));
    assert!(!sim.state.is_current(at(99, 1)));
}

#[test]
fn an_attempt_of_a_job_the_task_moved_on_from_is_not_current() {
    let (mut sim, first) = Sim::running();
    sim.input(finish_with_branch(first, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "red PR".into(),
    }));
    let fix = sim.current(1);

    assert_ne!(fix.job_id, first.job_id);
    assert!(!sim.state.is_current(first));
    assert!(sim.state.is_current(fix));
}

#[test]
fn a_start_deadline_needs_an_online_host_with_a_session_of_this_boot() {
    let mut sim = Sim::ready();
    sim.input(add_task(1, Priority::P2));
    let at = sim.current(1);
    let deadline = |sim: &Sim| {
        let attempt = sim.state.attempt(at).cloned();
        attempt.and_then(|a| sim.state.start_deadline(&a))
    };
    let assigned = deadline(&sim);
    let mut suspect = Sim::ready();
    suspect.input(add_task(1, Priority::P2));
    suspect.advance(Span::secs(30)).tick();

    sim.boot(config(None));

    assert_eq!(assigned, Some(T0 + Span::mins(10)));
    assert_eq!(
        sim.state.hosts[&HostId::from("h1")].state,
        HostState::Online
    );
    assert_eq!(deadline(&sim), None);
    assert_eq!(
        suspect.state.hosts[&HostId::from("h1")].state,
        HostState::Suspect
    );
    assert_eq!(deadline(&suspect), None);
}
