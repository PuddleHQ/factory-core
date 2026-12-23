//! What the writer reads from the state: the outbox and the next due time.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::*;
use serde_json::json;

#[test]
fn a_repo_owes_its_settings_until_they_are_read_back() {
    let mut sim = Sim::new();
    sim.boot(config(None));

    sim.input(enrol_repo());
    let owed = sim.state.outbox();
    sim.input(settings_applied());

    assert_eq!(owed, vec![Intent::ApplyRepoSettings { repo: REPO.into() }]);
    assert_eq!(sim.state.outbox(), vec![]);
}

#[test]
fn assign_goes_out_once_the_token_is_minted_and_closes_on_accept() {
    let mut sim = Sim::ready();
    let at = at(13, 1);

    sim.input(add_task(1, Priority::P2));
    let after_dispatch = sim.state.outbox();
    sim.input(minted(at));
    let after_mint = sim.state.outbox();
    sim.input(accept("h1", at));

    assert_eq!(
        after_dispatch,
        vec![Intent::MintToken {
            at,
            repo: REPO.into(),
            permissions: vec!["contents:write".into()],
        }]
    );
    assert_eq!(
        after_mint,
        vec![Intent::Assign {
            at,
            host_id: "h1".into()
        }]
    );
    assert_eq!(sim.state.outbox(), vec![]);
}

#[test]
fn a_finished_attempt_owes_its_token_revoke_and_its_pr() {
    let (mut sim, at) = Sim::running();

    sim.input(finish_with_branch(at, HEAD));
    let after_finish = sim.state.outbox();
    sim.input(EventBody::TokenRevoked(payload::TokenRevoked {
        at,
        fingerprint: "fp-J-13/1".into(),
        outcome: RevokeOutcome::Skipped,
    }));
    sim.input(pr_opened(7, HEAD));
    sim.input(green(HEAD));

    assert_eq!(
        after_finish,
        vec![
            Intent::RevokeToken {
                at,
                fingerprint: "fp-J-13/1".into()
            },
            Intent::OpenPr {
                task_id: TaskId(1),
                at,
                repo: REPO.into(),
                branch: "task/T-1".into(),
                head_sha: HEAD.into(),
            },
        ]
    );
    assert_eq!(
        sim.state.outbox(),
        vec![Intent::Arm {
            pr: pr(7),
            head_sha: HEAD.into()
        }]
    );
}

#[test]
fn a_kill_and_a_cleanup_stay_owed_until_the_daemon_answers() {
    let (mut sim, at) = Sim::running();

    sim.wait(Span::mins(20));
    let after_kill = sim.state.outbox();
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(
        after_kill,
        vec![Intent::Kill {
            at,
            host_id: "h1".into(),
            reason: KillReason::HungIdle
        }]
    );
    assert_eq!(
        sim.state.outbox(),
        vec![
            Intent::RevokeToken {
                at,
                fingerprint: "fp-J-13/1".into()
            },
            Intent::Cleanup {
                of: CleanupOf::Task(TaskId(1)),
                host_id: "h1".into(),
                paths: vec!["/work/J-13/a1".into()],
            },
        ]
    );
}

#[test]
fn next_due_is_the_earliest_time_a_rule_can_fire_without_input() {
    let empty = State::default().next_due();
    let mut sim = Sim::ready();
    let lease = sim.state.next_due();

    sim.advance(Span::secs(30)).tick();
    let lost = sim.state.next_due();

    assert_eq!(empty, None);
    assert_eq!(lease, Some(T0 + Span::secs(30)));
    assert_eq!(lost, Some(T0 + Span::mins(10)));
}

#[test]
fn next_due_follows_a_backoff_and_a_runs_idle_clock() {
    let (mut sim, at) = Sim::running();
    sim.input(tool_use(at, "toolu_1"));
    sim.wait(Span::mins(1));
    // The lease is the nearest due time while the host heartbeats.
    let with_tool_call_open = sim.state.next_due();

    sim.input(death(at, Cause::Unknown));
    sim.advance(Span::secs(20));
    sim.input(heartbeat("h1"));
    sim.advance(Span::secs(25));

    assert_eq!(with_tool_call_open, Some(T0 + Span::secs(90)));
    assert_eq!(sim.state.next_due(), Some(T0 + Span::secs(110)));
    assert_eq!(sim.task_state(1), queued(Some(T0 + Span::secs(60 + 301))));
}
