//! Milestones and goals (flow 11).

use fc_domain::goal::*;
use fc_domain::payload::*;
use fc_domain::*;

/// M-`n`, directly behind M-`after`, or at the end.
pub fn milestone(n: u64, after: Option<u64>) -> MilestoneCreated {
    MilestoneCreated {
        milestone_id: MilestoneId(n),
        name: format!("milestone {n}"),
        after: after.map(MilestoneId),
        proceed: Proceed::Release,
    }
}

pub fn milestone_done(n: u64) -> EventBody {
    EventBody::MilestoneStateChanged(MilestoneStateChanged {
        milestone_id: MilestoneId(n),
        from: MilestoneState::Active,
        to: MilestoneState::Done,
    })
}

/// GL-`n` in M-`milestone`, with the criteria a1, a2 and so on.
pub fn goal(n: u64, milestone: u64, criteria: &[&str]) -> GoalCreated {
    GoalCreated {
        goal_id: GoalId(n),
        name: format!("goal {n}"),
        repo: super::REPO.into(),
        milestone: MilestoneId(milestone),
        spec_ids: vec![],
        acceptance: (1..)
            .zip(criteria)
            .map(|(n, text)| Criterion {
                id: CriterionId(n),
                text: (*text).to_owned(),
                from: ItemFrom::Driver,
            })
            .collect(),
        exit_check: ExitCheck::Agent,
        source: GoalSource::Driver,
    }
}

/// GL-`n` in M-1, which starts.
pub fn add_goal(sim: &mut super::Sim, n: u64) {
    sim.input(EventBody::MilestoneCreated(milestone(1, None)));
    sim.input(EventBody::GoalCreated(goal(n, 1, &["it works"])));
}

/// An edit of GL-`n` that changes nothing by itself.
pub fn goal_changed(n: u64) -> GoalChanged {
    GoalChanged {
        goal_id: GoalId(n),
        name: None,
        milestone: None,
        spec_ids: None,
        acceptance: None,
        exit_check: None,
        source: GoalSource::Driver,
    }
}

pub fn goal_withdrawn(n: u64) -> EventBody {
    EventBody::GoalWithdrawn(GoalWithdrawn {
        goal_id: GoalId(n),
        reason: "nobody needs it".into(),
        source: GoalSource::Driver,
    })
}
