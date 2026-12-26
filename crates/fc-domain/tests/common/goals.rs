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
