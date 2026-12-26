//! Flow 11 §1.4, §1.5 and §8.1: the sequence of the milestones, the goals in
//! them, and what the core refuses of both. No command makes one yet, so the
//! tests give the events as the writer would record them.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::goals::*;
use common::*;
use fc_domain::goal::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::json;

fn add_milestone(sim: &mut Sim, n: u64, after: Option<u64>) -> Vec<EventBody> {
    sim.input(EventBody::MilestoneCreated(milestone(n, after)))
}

fn add_goal(sim: &mut Sim, n: u64, milestone: u64) -> Vec<EventBody> {
    sim.input(EventBody::GoalCreated(goal(n, milestone, &["it works"])))
}

/// `M-1:active` and so on, in the order of the sequence.
fn sequence(sim: &Sim) -> Vec<String> {
    let milestones = sim.state.milestones.iter();
    milestones
        .map(|m| format!("{}:{}", m.milestone_id, json!(m.state).as_str().unwrap()))
        .collect()
}

fn started(n: u64) -> EventBody {
    EventBody::MilestoneStateChanged(MilestoneStateChanged {
        milestone_id: MilestoneId(n),
        from: MilestoneState::Pending,
        to: MilestoneState::Active,
    })
}

fn verdict(sim: &Sim, command: &EventBody) -> String {
    match sim.state.admit(command) {
        Err(Refused(why)) => why,
        Ok(()) => "admitted".to_owned(),
    }
}

#[test]
fn the_first_milestone_that_is_not_done_is_the_current_one() {
    let mut sim = Sim::ready();

    assert_eq!(add_milestone(&mut sim, 1, None), [started(1)]);
    assert_eq!(add_milestone(&mut sim, 2, None), []);
    assert_eq!(sequence(&sim), ["M-1:active", "M-2:pending"]);
    sim.assert_replays();

    // No rule ends a milestone yet.
    assert_eq!(sim.input(milestone_done(1)), [started(2)]);
    assert_eq!(sim.input(milestone_done(2)), []);
    assert_eq!(sequence(&sim), ["M-1:done", "M-2:done"]);

    assert_eq!(add_milestone(&mut sim, 3, None), [started(3)]);
    assert_eq!(sequence(&sim), ["M-1:done", "M-2:done", "M-3:active"]);
}

#[test]
fn a_new_milestone_goes_behind_the_one_it_names_or_to_the_end() {
    let mut sim = Sim::ready();
    for (n, after) in [(1, None), (2, None), (3, Some(1)), (4, Some(2)), (5, None)] {
        add_milestone(&mut sim, n, after);
    }

    assert_eq!(
        sequence(&sim),
        [
            "M-1:active",
            "M-3:pending",
            "M-2:pending",
            "M-4:pending",
            "M-5:pending"
        ]
    );
    assert_eq!(sim.input(milestone_done(1)), [started(3)]);
}

#[test]
fn a_milestone_is_refused_before_one_that_has_started() {
    let mut sim = Sim::ready();
    for n in 1..=3 {
        add_milestone(&mut sim, n, None);
    }
    sim.input(milestone_done(1));
    assert_eq!(sequence(&sim), ["M-1:done", "M-2:active", "M-3:pending"]);
    let with = |after| verdict(&sim, &EventBody::MilestoneCreated(milestone(4, after)));

    assert_eq!(
        with(Some(1)),
        "M-2 comes directly after M-1 and has started"
    );
    assert_eq!(with(Some(2)), "admitted");
    assert_eq!(with(Some(3)), "admitted");
    assert_eq!(with(None), "admitted");
    assert_eq!(with(Some(9)), "M-9 is not a milestone");
    assert_eq!(with(Some(4)), "M-4 is not a milestone");
    assert_eq!(
        verdict(&sim, &EventBody::MilestoneCreated(milestone(3, None))),
        "M-3 is not the next milestone id"
    );
    assert_eq!(sim.state.next_milestone_id(), MilestoneId(4));

    sim.input(milestone_done(2));
    sim.input(milestone_done(3));
    let between_two_that_are_done = EventBody::MilestoneCreated(milestone(4, Some(2)));
    assert_eq!(
        verdict(&sim, &between_two_that_are_done),
        "M-3 comes directly after M-2 and has started"
    );
}

/// The ids do not follow the sequence, so the next one is above all of them.
#[test]
fn the_next_ids_are_above_every_id_in_use() {
    let mut sim = Sim::ready();
    assert_eq!(sim.state.next_milestone_id(), MilestoneId(1));
    assert_eq!(sim.state.next_goal_id(), GoalId(1));

    for (n, after) in [(1, None), (2, None), (3, Some(1))] {
        add_milestone(&mut sim, n, after);
    }
    add_goal(&mut sim, 1, 1);
    add_goal(&mut sim, 2, 1);

    assert_eq!(sim.state.next_milestone_id(), MilestoneId(4));
    assert_eq!(sim.state.next_goal_id(), GoalId(3));
}

#[test]
fn a_name_is_one_line_that_a_person_can_see() {
    let mut sim = Sim::ready();
    add_milestone(&mut sim, 1, None);
    let not_a_line = "a name is one line that a person can see";
    let long = "\u{e9}".repeat(200);
    let longer = format!("{long}x");

    for (name, said) in [
        ("two words".to_owned(), "admitted"),
        (long, "admitted"),
        (longer, "the name has 201 characters, at most 200"),
        (String::new(), not_a_line),
        (" \u{200b}".to_owned(), not_a_line),
        ("two\nlines".to_owned(), not_a_line),
    ] {
        let of_milestone = MilestoneCreated {
            name: name.clone(),
            ..milestone(2, None)
        };
        let of_goal = GoalCreated {
            name,
            ..goal(1, 1, &["it works"])
        };
        assert_eq!(
            verdict(&sim, &EventBody::MilestoneCreated(of_milestone)),
            said
        );
        assert_eq!(verdict(&sim, &EventBody::GoalCreated(of_goal)), said);
    }
}

#[test]
fn a_goal_has_an_enrolled_repo_and_a_milestone_that_is_not_done() {
    let mut sim = Sim::ready();
    for n in 1..=3 {
        add_milestone(&mut sim, n, None);
    }
    sim.input(milestone_done(1));
    let with = |change: fn(&mut GoalCreated)| {
        let mut created = goal(1, 2, &["it works"]);
        change(&mut created);
        verdict(&sim, &EventBody::GoalCreated(created))
    };

    assert_eq!(with(|_| {}), "admitted");
    assert_eq!(with(|g| g.milestone = MilestoneId(3)), "admitted");
    assert_eq!(
        with(|g| g.milestone = MilestoneId(1)),
        "M-1 is done, so it takes no goal"
    );
    assert_eq!(
        with(|g| g.milestone = MilestoneId(9)),
        "M-9 is not a milestone"
    );
    assert_eq!(
        with(|g| g.repo = "acme/gadgets".into()),
        "acme/gadgets is not an enrolled repo"
    );
    assert_eq!(
        with(|g| g.goal_id = GoalId(2)),
        "GL-2 is not the next goal id"
    );
    assert_eq!(
        with(|g| g.spec_ids = vec![SpecItem {
            id: "PX-12".into(),
            from: ItemFrom::Driver
        }]),
        "the core reads no spec yet, so a goal has criteria only"
    );
}

#[test]
fn a_goal_has_1_to_50_criteria_with_ids_in_order_and_a_text() {
    let mut sim = Sim::ready();
    add_milestone(&mut sim, 1, None);
    let with = |criteria: &[&str]| verdict(&sim, &EventBody::GoalCreated(goal(1, 1, criteria)));
    let long = "\u{e9}".repeat(2_000);
    let longer = format!("{long}x");

    assert_eq!(with(&[]), "a goal needs at least one criterion");
    assert_eq!(with(&["x"; 50]), "admitted");
    assert_eq!(with(&["x"; 51]), "the goal has 51 criteria, at most 50");
    assert_eq!(with(&["it works", "two\nlines", &long]), "admitted");
    assert_eq!(
        with(&["it works", &longer]),
        "criterion a2 has 2001 characters, at most 2000"
    );
    assert_eq!(with(&["it works", "\u{200b}\n"]), "criterion a2 is empty");

    let mut twice = goal(1, 1, &["it works", "it is fast"]);
    twice.acceptance[1].id = CriterionId(1);
    assert_eq!(
        verdict(&sim, &EventBody::GoalCreated(twice)),
        "a1 is not the next criterion id, a2 is"
    );
}

/// J32. A task of a goal in a later milestone can be made ahead.
#[test]
fn a_task_links_an_open_goal_of_its_own_repo() {
    let mut sim = Sim::ready();
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: "acme/gadgets".into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    }));
    add_milestone(&mut sim, 1, None);
    add_milestone(&mut sim, 2, None);
    add_goal(&mut sim, 1, 1);
    add_goal(&mut sim, 2, 2);
    let of = |goal: u64, repo: &str| {
        EventBody::TaskCreated(TaskCreated {
            goal: Some(GoalId(goal)),
            repo: repo.into(),
            ..task(1, Priority::P2)
        })
    };

    assert_eq!(verdict(&sim, &of(1, REPO)), "admitted");
    assert_eq!(verdict(&sim, &of(2, REPO)), "admitted");
    assert_eq!(verdict(&sim, &of(3, REPO)), "GL-3 is not an open goal");
    assert_eq!(
        verdict(&sim, &of(1, "acme/gadgets")),
        "GL-1 is a goal of acme/widgets, not of acme/gadgets"
    );

    sim.input(of(1, REPO));
    assert_eq!(sim.state.tasks[&TaskId(1)].goal, Some(GoalId(1)));
}

/// Flow 11 §11. A log keeps these shapes for ever.
#[test]
fn milestones_and_goals_are_stored_as_the_flow_names_them() {
    let first = EventBody::MilestoneCreated(milestone(1, None));
    let behind = EventBody::MilestoneCreated(milestone(3, Some(1)));
    let created = EventBody::GoalCreated(GoalCreated {
        spec_ids: vec![SpecItem {
            id: "PX-12".into(),
            from: ItemFrom::Driver,
        }],
        ..goal(1, 3, &["it works", "it is fast"])
    });

    for (body, kind, stored) in [
        (
            &first,
            Kind::Input,
            json!({"type": "milestone.created", "version": 1,
                   "payload": {"milestone_id": "M-1", "name": "milestone 1", "after": null,
                               "proceed": "release"}}),
        ),
        (
            &behind,
            Kind::Input,
            json!({"type": "milestone.created", "version": 1,
                   "payload": {"milestone_id": "M-3", "name": "milestone 3", "after": "M-1",
                               "proceed": "release"}}),
        ),
        (
            &started(1),
            Kind::Decision,
            json!({"type": "milestone.state_changed", "version": 1,
                   "payload": {"milestone_id": "M-1", "from": "pending", "to": "active"}}),
        ),
        (
            &milestone_done(1),
            Kind::Decision,
            json!({"type": "milestone.state_changed", "version": 1,
                   "payload": {"milestone_id": "M-1", "from": "active", "to": "done"}}),
        ),
        (
            &created,
            Kind::Input,
            json!({"type": "goal.created", "version": 1,
                   "payload": {"goal_id": "GL-1", "name": "goal 1", "repo": "acme/widgets",
                               "milestone": "M-3",
                               "spec_ids": [{"id": "PX-12", "from": {"kind": "driver"}}],
                               "acceptance": [
                                   {"id": "a1", "text": "it works", "from": {"kind": "driver"}},
                                   {"id": "a2", "text": "it is fast", "from": {"kind": "driver"}}],
                               "exit_check": {"kind": "agent"},
                               "source": {"kind": "driver"}}}),
        ),
    ] {
        assert_eq!(serde_json::to_value(body).unwrap(), stored);
        assert_eq!(&serde_json::from_value::<EventBody>(stored).unwrap(), body);
        assert_eq!(body.kind(), kind);
    }
}

#[test]
fn a_goal_is_kept_as_it_was_given_and_survives_the_projection() {
    let mut sim = Sim::ready();
    add_milestone(&mut sim, 1, None);
    let given = goal(1, 1, &["it works", "it is fast"]);
    assert_eq!(sim.input(EventBody::GoalCreated(given.clone())), []);

    assert_eq!(
        sim.state.goals[&GoalId(1)],
        Goal {
            goal_id: GoalId(1),
            name: "goal 1".into(),
            repo: "acme/widgets".into(),
            milestone: MilestoneId(1),
            spec_ids: vec![],
            acceptance: given.acceptance,
            exit_check: ExitCheck::Agent,
            source: GoalSource::Driver,
            state: GoalState::Open,
            last_criterion: CriterionId(2),
            withdrawal: None,
        }
    );
    let json = serde_json::to_value(&sim.state).unwrap();
    assert_eq!(serde_json::from_value::<State>(json).unwrap(), sim.state);
    sim.assert_replays();
}

#[test]
fn an_event_that_does_not_fit_changes_nothing() {
    let mut sim = Sim::ready();
    add_milestone(&mut sim, 1, None);
    add_milestone(&mut sim, 2, None);
    add_goal(&mut sim, 1, 1);
    let renamed_goal = GoalCreated {
        name: "another".into(),
        ..goal(1, 2, &["something else"])
    };

    for body in [
        EventBody::MilestoneCreated(milestone(1, Some(2))),
        milestone_done(9),
        EventBody::GoalCreated(renamed_goal),
    ] {
        let mut after = sim.state.clone();
        after.apply(&Event {
            seq: after.last_seq + 1,
            recorded_at: after.now,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
        after.last_seq -= 1;
        assert_eq!(after, sim.state);
    }
}
