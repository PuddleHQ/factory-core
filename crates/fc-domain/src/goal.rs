//! Milestones and goals: what the driver wants the factory to reach, and in
//! which order (flow 11 §1.4, §1.5).

use crate::binding::Binding;
use crate::ids::{CriterionId, GoalId, MilestoneId, RepoName};
use crate::knobs::{CRITERIA_MAX, CRITERION_TEXT_MAX, GOAL_NAME_MAX};
use crate::line::{is_control, is_visible};
use crate::payload::{GoalCreated, MilestoneCreated};
use crate::state::{Refused, State, Task};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub milestone_id: MilestoneId,
    pub name: String,
    pub proceed: Proceed,
    pub state: MilestoneState,
}

/// Flow 11 §8.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MilestoneState {
    /// Behind the current one.
    Pending,
    /// The current one.
    Active,
    Done,
}

/// What ends a milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Proceed {
    /// The release run of each repo of its goals passes.
    Release,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub goal_id: GoalId,
    pub name: String,
    pub repo: RepoName,
    pub milestone: MilestoneId,
    pub spec_ids: Vec<SpecItem>,
    pub acceptance: Vec<Criterion>,
    pub exit_check: ExitCheck,
    pub source: GoalSource,
}

/// What a goal has to reach, in the words of whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Criterion {
    pub id: CriterionId,
    pub text: String,
    pub from: ItemFrom,
}

/// A part of the spec of the repo that the goal has to build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecItem {
    pub id: String,
    pub from: ItemFrom,
}

/// Who added a criterion or a spec id (F11-J24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ItemFrom {
    Driver,
}

/// Who made a goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum GoalSource {
    Driver,
}

/// Who says whether the goal is reached (flow 11 §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ExitCheck {
    Agent,
}

impl State {
    /// The place of the current milestone in the sequence: the first that is not `done`, or
    /// behind the last one.
    pub(crate) fn current_milestone(&self) -> usize {
        let mut sequence = self.milestones.iter();
        let current = sequence.position(|m| m.state != MilestoneState::Done);
        current.unwrap_or(self.milestones.len())
    }

    /// The milestone of the row's goal, with its place in the sequence. A row without a goal
    /// is maintenance, and has none.
    pub(crate) fn milestone_of(&self, row: &Task) -> Option<(usize, &Milestone)> {
        let goal = self.goals.get(&row.goal?)?;
        let mut sequence = self.milestones.iter().enumerate();
        sequence.find(|(_, m)| m.milestone_id == goal.milestone)
    }

    /// The milestone that the row waits for (F4-J3). A fix row waits for none: it repairs a
    /// pull request that is there already, and that can still merge (F4-J105).
    pub(crate) fn awaited_milestone(&self, row: &Task) -> Option<(usize, &Milestone)> {
        let is_awaited = |m: &Milestone| m.state == MilestoneState::Pending && row.fix_of.is_none();
        self.milestone_of(row).filter(|(_, m)| is_awaited(m))
    }

    pub(crate) fn milestone_hold(&self, row: &Task) -> Option<Binding> {
        let (_, milestone) = self.awaited_milestone(row)?;
        Some(Binding::Milestone {
            goal_id: row.goal?,
            milestone_id: milestone.milestone_id,
        })
    }

    #[must_use]
    pub fn next_milestone_id(&self) -> MilestoneId {
        let highest = self.milestones.iter().map(|m| m.milestone_id.0).max();
        MilestoneId(highest.unwrap_or(0) + 1)
    }

    #[must_use]
    pub fn next_goal_id(&self) -> GoalId {
        let highest = self.goals.keys().next_back();
        GoalId(highest.map_or(1, |id| id.0 + 1))
    }

    /// Exactly one milestone is the current one, so a new one never comes before
    /// it.
    pub(crate) fn can_add_milestone(&self, e: &MilestoneCreated) -> Result<(), Refused> {
        if e.milestone_id != self.next_milestone_id() {
            return refuse(format!("{} is not the next milestone id", e.milestone_id));
        }
        check_name(&e.name)?;
        let Some(after) = e.after else {
            return Ok(());
        };
        let mut sequence = self.milestones.iter();
        if !sequence.any(|m| m.milestone_id == after) {
            return refuse(format!("{after} is not a milestone"));
        }
        let behind = sequence.next();
        if let Some(started) = behind.filter(|m| m.state != MilestoneState::Pending) {
            return refuse(format!(
                "{} comes directly after {after} and has started",
                started.milestone_id
            ));
        }
        Ok(())
    }

    pub(crate) fn can_add_goal(&self, e: &GoalCreated) -> Result<(), Refused> {
        if e.goal_id != self.next_goal_id() {
            return refuse(format!("{} is not the next goal id", e.goal_id));
        }
        check_name(&e.name)?;
        if !self.repos.contains_key(&e.repo) {
            return refuse(format!("{} is not an enrolled repo", e.repo));
        }
        let mut sequence = self.milestones.iter();
        let milestone = sequence.find(|m| m.milestone_id == e.milestone);
        match milestone.map(|milestone| milestone.state) {
            None => return refuse(format!("{} is not a milestone", e.milestone)),
            Some(MilestoneState::Done) => {
                return refuse(format!("{} is done, so it takes no goal", e.milestone));
            }
            Some(MilestoneState::Pending | MilestoneState::Active) => {}
        }
        if !e.spec_ids.is_empty() {
            return refuse("the core reads no spec yet, so a goal has criteria only".into());
        }
        check_criteria(&e.acceptance)
    }
}

fn refuse(why: String) -> Result<(), Refused> {
    Err(Refused(why))
}

fn check_name(name: &str) -> Result<(), Refused> {
    let characters = name.chars().count();
    if characters > GOAL_NAME_MAX {
        return refuse(format!(
            "the name has {characters} characters, at most {GOAL_NAME_MAX}"
        ));
    }
    if name.contains(is_control) || !name.contains(is_visible) {
        return refuse("a name is one line that a person can see".into());
    }
    Ok(())
}

/// Each needs evidence before the goal can close (F11-J4, F11-J17), so there is
/// at least one.
fn check_criteria(criteria: &[Criterion]) -> Result<(), Refused> {
    if criteria.is_empty() {
        return refuse("a goal needs at least one criterion".into());
    }
    if criteria.len() > CRITERIA_MAX {
        return refuse(format!(
            "the goal has {} criteria, at most {CRITERIA_MAX}",
            criteria.len()
        ));
    }
    for (next, Criterion { id, text, .. }) in (1..).map(CriterionId).zip(criteria) {
        if *id != next {
            return refuse(format!("{id} is not the next criterion id, {next} is"));
        }
        let characters = text.chars().count();
        if characters > CRITERION_TEXT_MAX {
            return refuse(format!(
                "criterion {id} has {characters} characters, at most {CRITERION_TEXT_MAX}"
            ));
        }
        if !text.contains(is_visible) {
            return refuse(format!("criterion {id} is empty"));
        }
    }
    Ok(())
}
