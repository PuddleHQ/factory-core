//! Milestones and goals: what the driver wants the factory to reach, and in
//! which order (flow 11 §1.4, §1.5).

use crate::binding::Binding;
use crate::ids::{CriterionId, GoalId, ItemId, MilestoneId, RepoName};
use crate::knobs::{CRITERIA_MAX, CRITERION_TEXT_MAX, GOAL_NAME_MAX, WITHDRAWAL_REASON_MAX};
use crate::line::{is_control, is_visible};
use crate::payload::{GoalChanged, GoalCreated, GoalWithdrawn, MilestoneCreated};
use crate::state::{Refused, State, Task};
use serde::{Deserialize, Serialize};

mod decisions;
pub(crate) use decisions::{Behind, Way};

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
    pub state: GoalState,
    /// The highest criterion that it ever had. A new one comes after it, so a task that covered
    /// a criterion which is gone never counts for another one (F11-J36).
    pub last_criterion: CriterionId,
    /// Why somebody gave it up.
    pub withdrawal: Option<String>,
}

/// Flow 11 §6.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GoalState {
    /// It takes tasks and edits.
    Open,
    /// Its exit check decides.
    Closing,
    Closed,
    /// Somebody gave it up.
    Withdrawn,
}

/// What a person asks to change of a goal. [`State::edited`] makes the event of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GoalEdit {
    pub name: Option<String>,
    pub milestone: Option<MilestoneId>,
    /// The texts of new criteria.
    pub add: Vec<String>,
    pub remove: Vec<CriterionId>,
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

impl Goal {
    pub(crate) fn is_open(&self) -> bool {
        self.state == GoalState::Open
    }

    /// What it has to reach.
    pub(crate) fn items(&self) -> impl Iterator<Item = ItemId> {
        let criteria = self.acceptance.iter().map(|it| ItemId::from(it.id));
        let spec = self.spec_ids.iter().map(|it| ItemId(it.id.clone()));
        criteria.chain(spec)
    }

    pub(crate) fn change(&mut self, e: &GoalChanged) {
        if let Some(name) = &e.name {
            self.name.clone_from(name);
        }
        if let Some(milestone) = e.milestone {
            self.milestone = milestone;
        }
        if let Some(spec_ids) = &e.spec_ids {
            self.spec_ids.clone_from(spec_ids);
        }
        if let Some(acceptance) = &e.acceptance {
            let ids = acceptance.iter().map(|criterion| criterion.id);
            self.last_criterion = ids.fold(self.last_criterion, CriterionId::max);
            self.acceptance.clone_from(acceptance);
        }
        if let Some(exit_check) = &e.exit_check {
            self.exit_check.clone_from(exit_check);
        }
    }
}

impl State {
    /// The goal of a row that the core makes for the work of `row`. The new row is maintenance
    /// when that goal takes no tasks any more (F11-J28).
    pub(crate) fn open_goal(&self, row: &Task) -> Option<GoalId> {
        let goal = self.goals.get(&row.goal?)?;
        goal.is_open().then_some(goal.goal_id)
    }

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
        self.milestone_with(row.goal?)
    }

    /// The milestone that the goal is in, with its place.
    fn milestone_with(&self, goal: GoalId) -> Option<(usize, &Milestone)> {
        let goal = self.goals.get(&goal)?;
        let mut sequence = self.milestones.iter().enumerate();
        sequence.find(|(_, m)| m.milestone_id == goal.milestone)
    }

    /// The milestone that the row waits for (F4-J3). A fix row waits for none: it repairs a
    /// pull request that is there already, and that can still merge (F4-J105).
    pub(crate) fn awaited_milestone(&self, row: &Task) -> Option<(usize, &Milestone)> {
        self.awaited_by_goal(row.goal.filter(|_| row.fix_of.is_none())?)
    }

    /// The milestone that the rows of the goal wait for.
    pub(crate) fn awaited_by_goal(&self, goal: GoalId) -> Option<(usize, &Milestone)> {
        let milestone = self.milestone_with(goal);
        milestone.filter(|(_, m)| m.state == MilestoneState::Pending)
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
        self.takes_a_goal(e.milestone)?;
        check_spec_ids(&e.spec_ids)?;
        if e.acceptance.is_empty() {
            return refuse("a goal needs at least one criterion".into());
        }
        check_criteria(&e.acceptance, &[], CriterionId(0))
    }

    fn takes_a_goal(&self, id: MilestoneId) -> Result<(), Refused> {
        let mut sequence = self.milestones.iter();
        let milestone = sequence.find(|m| m.milestone_id == id);
        match milestone.map(|milestone| milestone.state) {
            None => refuse(format!("{id} is not a milestone")),
            Some(MilestoneState::Done) => refuse(format!("{id} is done, so it takes no goal")),
            Some(MilestoneState::Pending | MilestoneState::Active) => Ok(()),
        }
    }

    /// The goal, when a person can still change it or give it up.
    fn goal_in_hand(&self, id: GoalId) -> Result<&Goal, Refused> {
        let Some(goal) = self.goals.get(&id) else {
            return Err(Refused(format!("{id} is not a goal")));
        };
        let why = match goal.state {
            GoalState::Open => return Ok(goal),
            GoalState::Closing => "is closing: wait for the end of its exit check",
            GoalState::Closed => "is closed already",
            GoalState::Withdrawn => "is withdrawn already",
        };
        Err(Refused(format!("{id} {why}")))
    }

    /// The event of an edit. It has the whole list of criteria, so it is made of the goal as it
    /// is when the event is recorded: a list that somebody made of an older goal would take back
    /// what another person added since.
    pub fn edited(&self, goal_id: GoalId, edit: &GoalEdit) -> Result<GoalChanged, Refused> {
        let goal = self.goal_in_hand(goal_id)?;
        let is_there = |id: &&CriterionId| goal.acceptance.iter().any(|had| had.id == **id);
        if let Some(id) = edit.remove.iter().find(|id| !is_there(id)) {
            return Err(Refused(format!("{id} is not a criterion of {goal_id}")));
        }
        let kept = goal.acceptance.iter();
        let kept = kept.filter(|criterion| !edit.remove.contains(&criterion.id));
        let new = (goal.last_criterion.0 + 1..).zip(&edit.add);
        let new = new.map(|(n, text)| Criterion {
            id: CriterionId(n),
            text: text.clone(),
            from: ItemFrom::Driver,
        });
        let acceptance: Vec<Criterion> = kept.cloned().chain(new).collect();
        Ok(GoalChanged {
            goal_id,
            name: edit.name.clone(),
            milestone: edit.milestone,
            spec_ids: None,
            acceptance: (acceptance != goal.acceptance).then_some(acceptance),
            exit_check: None,
            source: GoalSource::Driver,
        })
    }

    pub(crate) fn can_change_goal(&self, e: &GoalChanged) -> Result<(), Refused> {
        let (id, goal) = (e.goal_id, self.goal_in_hand(e.goal_id)?);
        if let Some(name) = &e.name {
            check_name(name)?;
        }
        if let Some(milestone) = e.milestone {
            self.takes_a_goal(milestone)?;
        }
        check_spec_ids(e.spec_ids.as_deref().unwrap_or_default())?;
        if let Some(acceptance) = &e.acceptance {
            if acceptance.is_empty() {
                return refuse(format!(
                    "a goal needs at least one criterion: `core goal withdraw {id} --reason \
                     <text>` gives {id} up"
                ));
            }
            check_criteria(acceptance, &goal.acceptance, goal.last_criterion)?;
        }
        let mut after = goal.clone();
        after.change(e);
        if after == *goal {
            return refuse(format!("the edit changes nothing of {id}"));
        }
        self.strands_no_task(e)
    }

    pub(crate) fn can_withdraw_goal(&self, e: &GoalWithdrawn) -> Result<(), Refused> {
        self.goal_in_hand(e.goal_id)?;
        if !e.reason.contains(is_visible) {
            return refuse(format!("say why {} is given up", e.goal_id));
        }
        let characters = e.reason.chars().count();
        if characters > WITHDRAWAL_REASON_MAX {
            return refuse(format!(
                "the reason has {characters} characters, at most {WITHDRAWAL_REASON_MAX}"
            ));
        }
        Ok(())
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

fn check_spec_ids(spec_ids: &[SpecItem]) -> Result<(), Refused> {
    if spec_ids.is_empty() {
        return Ok(());
    }
    refuse("the core reads no spec yet, so a goal has criteria only".into())
}

/// The criteria that a goal gets. It `had` some, and `last` is the highest that it ever had: a
/// kept one is as it was, and each new one takes the next number.
fn check_criteria(
    criteria: &[Criterion],
    had: &[Criterion],
    last: CriterionId,
) -> Result<(), Refused> {
    if criteria.len() > CRITERIA_MAX {
        return refuse(format!(
            "the goal has {} criteria, at most {CRITERIA_MAX}",
            criteria.len()
        ));
    }
    let mut before = CriterionId(0);
    let mut highest = last;
    for criterion in criteria {
        let Criterion { id, text, .. } = criterion;
        if let Some(kept) = had.iter().find(|kept| kept.id == *id) {
            if kept != criterion {
                return refuse(format!(
                    "criterion {id} is not as it was: a criterion that changes gets a new id"
                ));
            }
            if *id <= before {
                return refuse(format!(
                    "criterion {id} is twice there, or not in its place"
                ));
            }
        } else {
            let next = CriterionId(highest.0 + 1);
            if *id != next {
                return refuse(format!("{id} is not the next criterion id, {next} is"));
            }
            highest = next;
        }
        before = *id;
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
