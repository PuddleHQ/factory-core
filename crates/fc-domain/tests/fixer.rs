//! Flow 1 §4 and flow 5 §5.2: the result of a fix row, whose run repairs the
//! pull request of another row on that row's branch.

#![expect(clippy::panic, reason = "test support: a panic is how a test fails")]

mod common;
use common::goals::{goal, milestone};
use common::*;
use fc_domain::brief::LastFailure;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::json;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const OWNERS_BRANCH: &str = "task/T-1";

/// T-1 waits for its pull request 7 at `HEAD`, and T-2 repairs it.
fn repairing() -> (Sim, AttemptRef) {
    let mut sim = landing_on(&["ci"]);
    let at = start_repair(&mut sim, fix_row(2));
    (sim, at)
}

/// The rows that the decisions make.
fn rows(decisions: &[EventBody]) -> Vec<&TaskCreated> {
    decisions
        .iter()
        .filter_map(|decision| {
            let EventBody::TaskCreated(row) = decision else {
                return None;
            };
            Some(row)
        })
        .collect()
}

/// Why the first decision refused a result.
fn refusal(decisions: &[EventBody]) -> (ResultRefusal, &str) {
    let Some(EventBody::ResultRefused(refused)) = decisions.first() else {
        panic!("no refusal: {:?}", names(decisions));
    };
    (refused.refusal, &refused.reason)
}

fn assert_counted_and_relaunched(sim: &Sim, decisions: &[EventBody], at: AttemptRef) {
    let died = classified(at, Cause::InvalidResult, AttestedBy::Core, true);
    assert!(decisions.contains(&died), "{decisions:?}");
    assert!(!names(decisions).contains(&"pr.head_attested"));
    let next = sim.current(2);
    assert_eq!((next.job_id, next.attempt), (at.job_id, at.attempt + 1));
}

#[test]
fn a_fixer_works_on_the_branch_of_the_row_that_it_repairs() {
    let (sim, at) = repairing();

    assert_eq!(sim.state.tasks[&TaskId(2)].branch(), OWNERS_BRANCH);
    assert_eq!(sim.state.jobs[&at.job_id].kind(), JobKind::Fixer);
}

#[test]
fn a_fixer_that_moved_the_head_ends_its_job_and_names_the_head() {
    let (mut sim, at) = repairing();
    let owner = sim.state.tasks[&TaskId(1)].clone();
    // The end is later than the last answer of GitHub, as it always is.
    sim.input(turn(at, 1));
    sim.advance(Span::secs(1));

    let decisions = sim.input(fixer_pushed(at, OWNERS_BRANCH, HEAD2));

    assert_eq!(
        decisions,
        vec![
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::Fixer {
                    outcome: FixerOutcome::Finish
                },
            }),
            released(at, ReleaseCause::Ended),
            job_finished(at.job_id.0, JobOutcome::Succeeded),
            head_attested(7, HEAD2, at),
            revoke_ordered(at),
        ]
    );
    let attempt = sim.state.attempt(at).unwrap();
    assert_eq!(attempt.state, AttemptState::Ended);
    assert_eq!(attempt.reported_head_sha.as_deref(), Some(HEAD2));
    // A fix counts only when it is merged (flow 1 §4).
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(sim.state.tasks[&TaskId(1)], owner);
    let brief = &sim.state.tasks[&TaskId(2)].brief;
    assert_eq!(brief.done, vec!["step one".to_owned()]);
    assert_eq!(brief.state.head_sha.as_deref(), Some(HEAD2));
    sim.assert_replays();
}

#[test]
fn a_fixer_that_did_not_move_the_head_is_refused_and_it_counts() {
    let (mut sim, at) = repairing();

    let decisions = sim.input(fixer_pushed(at, OWNERS_BRANCH, HEAD));

    let reason = "the head of task/T-1 did not move";
    assert_eq!(refusal(&decisions), (ResultRefusal::UnmovedHead, reason));
    assert_counted_and_relaunched(&sim, &decisions, at);
    assert_eq!(
        sim.state.tasks[&TaskId(2)].brief.last_failure,
        Some(LastFailure {
            kind: "invalid-result".into(),
            schema_errors: vec![reason.into()],
        })
    );
    sim.assert_replays();
}

/// The round is over when the head moved, whichever of its attempts moved it.
#[test]
fn a_head_that_an_earlier_attempt_pushed_counts_as_moved() {
    let (mut sim, first) = repairing();
    sim.input(result(first, json!("not a result"), None));
    let second = sim.current(2);
    sim.start_from(second, HEAD2);

    let decisions = sim.input(fixer_pushed(second, OWNERS_BRANCH, HEAD2));

    assert!(decisions.contains(&head_attested(7, HEAD2, second)));
}

#[test]
fn a_fixer_that_pushed_another_branch_than_the_owners_is_refused() {
    let (mut sim, at) = repairing();

    let decisions = sim.input(fixer_pushed(at, "task/T-2", HEAD2));

    assert_eq!(
        refusal(&decisions),
        (
            ResultRefusal::UnattestedHead,
            format!("result names task/T-2 at {HEAD2}, the daemon attested task/T-2 at {HEAD2}")
                .as_str()
        )
    );
    assert_counted_and_relaunched(&sim, &decisions, at);
}

/// The word of the run is not enough, for the branch or for the head.
#[test]
fn a_head_that_the_daemon_did_not_read_is_refused() {
    let named = json!({"outcome": "finish",
        "branch": {"name": OWNERS_BRANCH, "head_sha": HEAD2}});
    let elsewhere = BranchAttestation {
        repo: "acme/other".into(),
        ..attestation(OWNERS_BRANCH, HEAD2)
    };
    for (read, seen) in [
        (None, "nothing".to_owned()),
        (
            Some(attestation(OWNERS_BRANCH, HEAD3)),
            format!("task/T-1 at {HEAD3}"),
        ),
        (
            Some(attestation(OWNERS_BRANCH, HEAD)),
            format!("task/T-1 at {HEAD}"),
        ),
        (Some(elsewhere), format!("task/T-1 at {HEAD2}")),
    ] {
        let (mut sim, at) = repairing();

        let decisions = sim.input(result(at, fixer_payload(&named), read));

        assert_eq!(
            refusal(&decisions),
            (
                ResultRefusal::UnattestedHead,
                format!("result names task/T-1 at {HEAD2}, the daemon attested {seen}").as_str()
            )
        );
        assert_counted_and_relaunched(&sim, &decisions, at);
    }
}

#[test]
fn a_fixer_result_of_another_shape_is_refused_with_what_is_wrong() {
    let branch = json!({"name": OWNERS_BRANCH, "head_sha": HEAD2});
    let follow_ups = vec![
        json!({"name": "a", "text": "b", "footprint": {"files": [], "area": ""}, "required_tags": []});
        21
    ];
    let hold = json!({"outcome": "hold", "hold": {"check": "budget-reset"}});
    for (payload, reason) in [
        (
            fixer_payload(&hold),
            "unknown variant `hold`, expected `finish` or `checkpoint`",
        ),
        (
            fixer_payload(&json!({"outcome": "finish-needs-decision"})),
            "unknown variant `finish-needs-decision`, expected `finish` or `checkpoint`",
        ),
        (
            fixer_payload(&json!({"outcome": "finish"})),
            "outcome finish requires `branch`",
        ),
        (
            fixer_payload(&json!({"outcome": "finish", "branch": branch,
                "follow_ups": follow_ups})),
            "follow_ups has 21 entries, at most 20",
        ),
        (
            worker_payload(&json!({"outcome": "finish", "branch": branch})),
            "kind \"worker\", expected \"fixer\"",
        ),
    ] {
        let (mut sim, at) = repairing();
        let read = Some(attestation(OWNERS_BRANCH, HEAD2));

        let decisions = sim.input(result(at, payload, read));

        assert_eq!(refusal(&decisions), (ResultRefusal::Schema, reason));
        assert_counted_and_relaunched(&sim, &decisions, at);
    }
}

#[test]
fn a_fixer_that_stops_half_way_goes_on_in_a_new_attempt_that_does_not_count() {
    let (mut sim, at) = repairing();

    let decisions = sim.input(result(
        at,
        fixer_payload(&json!({"outcome": "checkpoint"})),
        None,
    ));

    assert_eq!(
        decisions.first(),
        Some(&EventBody::ResultApplied(ResultApplied {
            at,
            outcome: Applied::Fixer {
                outcome: FixerOutcome::Checkpoint
            },
        }))
    );
    let died = classified(at, Cause::Checkpoint, AttestedBy::Result, false);
    assert!(decisions.contains(&died));
    assert!(!names(&decisions).contains(&"pr.head_attested"));
    assert_eq!(sim.current(2).attempt, 2);
    let brief = &sim.state.tasks[&TaskId(2)].brief;
    assert_eq!(brief.done, vec!["step one".to_owned()]);
}

/// F5-J126: it hands over as a worker does, but no STOP holds its row back.
#[test]
fn a_fixer_is_told_to_hand_over_and_the_fifth_alert_names_what_ends_a_repair() {
    let (mut sim, first) = repairing();
    let mut told = Vec::new();
    for turn_no in 1..=76 {
        told.extend(sim.input(turn(first, turn_no)));
    }
    let mut alerts = Vec::new();
    for no in 1..=6 {
        let at = sim.current(2);
        assert_eq!(at.attempt, no);
        if no > 1 {
            sim.start_from(at, HEAD);
        }
        let payload = fixer_payload(&json!({"outcome": "checkpoint"}));
        let read = Some(attestation(OWNERS_BRANCH, HEAD));
        for decision in sim.input(result(at, payload, read)) {
            if let EventBody::AlertRaised(alert) = decision {
                alerts.push((no, alert));
            }
        }
    }

    let directive = EventBody::DirectiveIssued(DirectiveIssued {
        at: first,
        kind: DirectiveKind::Checkpoint,
        at_turn: 75,
        at_context_tokens: 1_150,
    });
    assert_eq!(told, [directive]);
    let detail = format!(
        "5 runs of {} handed over, and the branch task/T-1 has not moved since the first of them. \
         No number of handovers ends a job. To step in, hold T-2 back with `core stop set --scope \
         'repairs' --until <time> --reason <text>`, which holds every other repair too, and wait \
         until its run ends. Then push the help to task/T-1: the next run starts from the remote \
         head of that branch. Or give the task up with `core task drop T-2 --reason <text>`, which \
         ends the automatic repairs of {}. After either one, clear the STOP with `core stop clear \
         --scope 'repairs'`",
        first.job_id,
        pr(7)
    );
    let alert = Alert {
        kind: AlertKind::Handovers,
        subject: Subject::Task { task_id: TaskId(2) },
        detail,
    };
    assert_eq!(alerts, [(5, alert)]);
    sim.assert_replays();
}

fn with_follow_up(at: AttemptRef, outcome: &str, dep: &str) -> EventBody {
    let payload = json!({"outcome": outcome,
        "branch": {"name": OWNERS_BRANCH, "head_sha": HEAD2},
        "follow_ups": [{"name": "tidy", "text": "later", "footprint": {"files": [], "area": ""},
            "required_tags": [], "deps": [dep]}]});
    result(
        at,
        fixer_payload(&payload),
        Some(attestation(OWNERS_BRANCH, HEAD2)),
    )
}

/// A repair is `P0`. The work that it leaves is not. T-1 is of GL-1, and T-2 names no goal.
#[test]
fn a_follow_up_of_a_fixer_has_the_priority_and_the_goal_of_the_row_it_repairs() {
    for outcome in ["finish", "checkpoint"] {
        let (mut sim, at) = repairing();
        sim.input(EventBody::MilestoneCreated(milestone(1, None)));
        sim.input(EventBody::GoalCreated(goal(1, 1, &["it works"])));
        let owner = sim.state.tasks.get_mut(&TaskId(1));
        let owner = owner.unwrap();
        (owner.goal, owner.fault_of) = (Some(GoalId(1)), Some(GoalId(2)));

        let decisions = sim.input(with_follow_up(at, outcome, "T-1"));

        let rows = rows(&decisions);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].priority, Priority::P2);
        assert_eq!(rows[0].goal, Some(GoalId(1)));
        assert_eq!(rows[0].fault_of, Some(GoalId(2)));
        assert_eq!(rows[0].source, TaskSource::FollowUp { parent: TaskId(2) });
        assert_eq!((rows[0].kind, &rows[0].fix_of), (TaskKind::Worker, &None));
    }
}

#[test]
fn a_follow_up_of_a_fixer_that_waits_for_no_known_task_is_refused() {
    let (mut sim, at) = repairing();

    let decisions = sim.input(with_follow_up(at, "finish", "T-99"));

    assert_eq!(
        refusal(&decisions),
        (
            ResultRefusal::UnknownTask,
            "follow-up dep T-99 is not a task"
        )
    );
    assert_counted_and_relaunched(&sim, &decisions, at);
}

#[test]
fn the_result_of_a_fixer_whose_row_repairs_nothing_is_refused() {
    let mut sim = Sim::ready();
    let at = sim.start_row(TaskCreated {
        fix_of: None,
        ..fix_row(2)
    });

    let decisions = sim.input(fixer_pushed(at, "task/T-2", HEAD2));

    assert_eq!(
        refusal(&decisions),
        (ResultRefusal::Schema, "T-2 repairs no pull request")
    );
}

/// An older daemon leaves out the files that the prompt names (F5-J122).
#[test]
fn a_fixer_is_placed_only_on_a_daemon_that_writes_its_files() {
    let mut sim = landing_on(&["ci"]);
    let mut older = registration("h1", 16, &[]);
    older.protocol.minor = 3;
    sim.input(EventBody::HostRegistered(older));

    let decisions = add_repair(&mut sim, fix_row(2));

    assert!(!names(&decisions).contains(&"attempt.created"));
    let details: Vec<&str> = decisions
        .iter()
        .filter_map(|decision| {
            let EventBody::AlertRaised(alert) = decision else {
                return None;
            };
            Some(alert.detail.as_str())
        })
        .collect();
    assert_eq!(
        details,
        [
            "no registered host has the tags and the capacity, with a daemon of protocol minor 4 or \
          later"
        ]
    );

    let decisions = sim.input(register("h1", 16, &[]));

    assert!(names(&decisions).contains(&"attempt.created"));
}

/// Only the core starts a repair (`rounds.rs`), so no result makes a fix row.
#[test]
fn no_result_makes_a_row_that_repairs_a_pull_request() {
    let mut sim = landing_on(&["ci"]);
    let mut decisions = block_placed(&mut sim, head(7, HEAD));
    let worker = sim.start_row(without_area(50));
    let payload = json!({"outcome": "checkpoint", "follow_ups": [{"name": "a", "text": "b",
        "footprint": {"files": [], "area": ""}, "required_tags": [], "kind": "fixer", "source": {"kind": "fix"}, "fix_of": {"task_id": "T-1", "repo": REPO,
            "pr": 7, "head_sha": HEAD, "reason": {"kind": "conflict"}, "checks": []}}]});
    decisions.extend(sim.input(result(worker, worker_payload(&payload), None)));
    let fixer = start_repair(&mut sim, fix_row(8));
    decisions.extend(sim.input(result(fixer, fixer_payload(&payload), None)));

    let made: Vec<_> = rows(&decisions)
        .iter()
        .map(|row| (row.kind, row.fix_of.clone()))
        .collect();
    assert_eq!(made, vec![(TaskKind::Worker, None); 2]);
}
