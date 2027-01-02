//! A wait that never ends (F4-J22): a row keeps a milestone and waits for a row of a later
//! one. The later row launches once the milestone is `done`, and the milestone waits for the
//! first row. The refusal of a command and the alert read the one answer here.

use crate::decision::listed;
use crate::event::EventBody;
use crate::goal::{GoalSource, Milestone, MilestoneState};
use crate::ids::{GoalId, MilestoneId, TaskId};
use crate::model::{Alert, AlertKind, Subject};
use crate::payload::{GoalChanged, TaskCreated};
use crate::placement::Taken;
use crate::rules::edges;
use crate::state::{Refused, State, Task};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The ways in which one row waits for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ways {
    /// What a command is refused for. The pull request that holds a file is paid work, and
    /// it may still merge.
    Edges,
    EdgesAndFiles,
}

/// One row waits for another, directly.
#[derive(Debug, Clone, Copy)]
struct Wait<'a> {
    row: TaskId,
    on: TaskId,
    /// The file that `on` holds. `None` for an edge.
    file: Option<&'a str>,
}

/// A row that never starts.
#[derive(Debug)]
struct Stuck<'a> {
    /// The milestone that waits for the row.
    keeps: MilestoneId,
    /// The first step on a shortest way to the later row.
    wait: Wait<'a>,
    later: TaskId,
    later_milestone: MilestoneId,
}

/// A row that a move of a goal would keep from ever starting.
struct Stranded {
    row: TaskId,
    /// The first task that it waits for.
    on: TaskId,
    /// What the row waits for, and why that does not end.
    words: String,
    /// The goal at the other end of the wait. It has to go along.
    other: GoalId,
}

impl State {
    /// The milestone that cannot end before the row does, with its place in the sequence.
    /// Flow 11 §8.1 has the list of what keeps one.
    fn kept_milestone(&self, row: &Task) -> Option<(usize, &Milestone)> {
        let of_goal = self.milestone_of(row);
        of_goal.filter(|(_, m)| m.state != MilestoneState::Done)
    }

    /// Every unstarted row that keeps a milestone and waits for an unstarted row of a later
    /// one, over any number of unstarted rows.
    ///
    /// The search goes back from the later rows, so its cost does not grow with the length
    /// of the ways, and no circle holds it.
    fn stuck_behind_later_milestones(&self, ways: Ways) -> Vec<Stuck<'_>> {
        let rows = self.tasks.values().filter(|row| row.state.is_unstarted());
        let rows: Vec<&Task> = rows.collect();
        let held: Vec<(usize, MilestoneId, TaskId)> = rows
            .iter()
            .filter_map(|row| {
                let (place, milestone) = self.awaited_milestone(row)?;
                Some((place, milestone.milestone_id, row.task_id))
            })
            .collect();
        // The usual case, and this runs in every pass.
        if held.is_empty() {
            return Vec::new();
        }
        let mut keepers: BTreeMap<usize, Vec<(MilestoneId, TaskId)>> = BTreeMap::new();
        for row in &rows {
            if let Some((place, milestone)) = self.kept_milestone(row) {
                let of_place = keepers.entry(place).or_default();
                of_place.push((milestone.milestone_id, row.task_id));
            }
        }
        let waits = self.waits_by_what_they_wait_on(&rows, ways);
        let mut stuck = Vec::new();
        for (place, keepers) in keepers {
            let later = held.iter().filter(|(at, ..)| *at > place);
            let nearest = nearest(&waits, later.map(|(_, milestone, row)| (*row, *milestone)));
            stuck.extend(keepers.into_iter().filter_map(|(keeps, row)| {
                let (wait, later, later_milestone) = *nearest.get(&row)?;
                Some(Stuck {
                    keeps,
                    wait,
                    later,
                    later_milestone,
                })
            }));
        }
        stuck
    }

    /// The edges before the files.
    fn waits_by_what_they_wait_on<'a>(
        &'a self,
        rows: &[&'a Task],
        ways: Ways,
    ) -> BTreeMap<TaskId, Vec<Wait<'a>>> {
        let edges = rows.iter().flat_map(|row| {
            let on = self.waits_on(row).into_iter();
            on.map(|on| (on, row.task_id, None))
        });
        let mut waits: Vec<(TaskId, TaskId, Option<&str>)> = edges.collect();
        if ways == Ways::EdgesAndFiles {
            let taken = Taken::of(self);
            // No file holds a repair.
            for row in rows.iter().filter(|row| row.fix_of.is_none()) {
                let held = taken.held_against(row);
                waits.extend(held.map(|(file, holder)| (holder, row.task_id, Some(file))));
            }
        }
        let mut by_what: BTreeMap<TaskId, Vec<Wait<'a>>> = BTreeMap::new();
        for (on, row, file) in waits {
            by_what.entry(on).or_default().push(Wait { row, on, file });
        }
        by_what
    }

    /// Refuses a new task that would wait for a later milestone than the one it keeps.
    pub(crate) fn can_start_before_later_milestones(&self, e: &TaskCreated) -> Result<(), Refused> {
        // Maintenance keeps no milestone.
        if e.goal.is_none() {
            return Ok(());
        }
        let after = self.with_task(e.clone());
        let Some(stuck) = after.stuck_row(e.task_id) else {
            return Ok(());
        };
        // Each dep by itself, because a moved edge does not say which one it was.
        let alone = e.deps.iter().map(|dep| {
            let deps = vec![*dep];
            (
                dep.task_id,
                self.with_task(TaskCreated { deps, ..e.clone() }),
            )
        });
        let alone: Vec<(TaskId, Self)> = alone.collect();
        let bad = alone
            .iter()
            .filter_map(|(dep, state)| Some((*dep, state.stuck_row(e.task_id)?)));
        let bad: Vec<(TaskId, TaskId)> = bad.map(|(dep, stuck)| (dep, stuck.wait.on)).collect();
        let handed_on = bad.iter().filter(|(dep, on)| dep != on);
        let handed_on = handed_on.map(|(dep, on)| format!(". {on} has the work of {dep} now"));
        let handed_on = handed_on.collect::<Vec<_>>().concat();
        Err(Refused(format!(
            "{} would never start: it waits for {}{handed_on}. Leave out the dep on {}, or use a \
             goal of {}",
            e.task_id,
            stuck.words(),
            listed(bad.iter().map(|(dep, _)| dep)),
            after.last_milestone_behind(&stuck)
        )))
    }

    /// The state once the task is there and each edge has gone to the task that has the work.
    fn with_task(&self, e: TaskCreated) -> Self {
        let mut after = self.clone();
        after.apply_next(&EventBody::TaskCreated(e));
        loop {
            let moved = edges::moves(&after);
            if moved.is_empty() {
                return after;
            }
            for body in &moved {
                after.apply_next(body);
            }
        }
    }

    /// The latest milestone that the row waits for. From there nothing holds it for ever.
    fn last_milestone_behind(&self, stuck: &Stuck<'_>) -> MilestoneId {
        let mut last = (0, stuck.later_milestone);
        let mut open = vec![stuck.wait.row];
        let mut seen = BTreeSet::new();
        while let Some(row) = open.pop() {
            let row = self.tasks.get(&row).filter(|row| row.state.is_unstarted());
            let Some(row) = row.filter(|row| seen.insert(row.task_id)) else {
                continue;
            };
            let awaited = self.awaited_milestone(row);
            last = last.max(awaited.map_or(last, |(place, m)| (place, m.milestone_id)));
            open.extend(self.waits_on(row));
        }
        last.1
    }

    fn stuck_row(&self, row: TaskId) -> Option<Stuck<'_>> {
        let stuck = self.stuck_behind_later_milestones(Ways::Edges);
        stuck.into_iter().find(|stuck| stuck.wait.row == row)
    }

    /// Refuses to move a goal when a task would never start after that. One that never starts
    /// as it is does not count, or no edit could free the others.
    pub(crate) fn strands_no_task(&self, e: &GoalChanged) -> Result<(), Refused> {
        let Some(milestone) = e.milestone else {
            return Ok(());
        };
        let Some(stranded) = self.stranded(e) else {
            return Ok(());
        };
        let Stranded {
            row,
            on,
            words,
            other,
        } = stranded;
        let goal = e.goal_id;
        let way_out = if self.moves_go_round(goal, other, milestone) {
            let remove = self.remove_dep(row, on);
            let remove = remove.map_or_else(String::new, |command| format!("{command} or "));
            format!(
                "{other} cannot move first either. What lets {goal} move: {remove}a `core task \
                 drop` of one of the tasks"
            )
        } else {
            format!("Move {other} to {milestone} first")
        };
        Err(Refused(format!(
            "{goal} cannot move to {milestone}, because {row} would never start: it waits for \
             {words}. {way_out}"
        )))
    }

    /// The first row that would never start after the edit, and would start as it is.
    fn stranded(&self, e: &GoalChanged) -> Option<Stranded> {
        let before = self.stuck_behind_later_milestones(Ways::Edges);
        let before: BTreeSet<TaskId> = before.iter().map(|stuck| stuck.wait.row).collect();
        let mut after = self.clone();
        after.apply_next(&EventBody::GoalChanged(e.clone()));
        let stuck = after.stuck_behind_later_milestones(Ways::Edges).into_iter();
        let mut stuck = stuck.filter(|it| !before.contains(&it.wait.row));
        stuck.find_map(|stuck| {
            // Only the move made it stuck, so one of the two is of the goal that moves.
            let both = [stuck.wait.row, stuck.later].into_iter();
            let mut goals = both.filter_map(|row| after.tasks.get(&row)?.goal);
            Some(Stranded {
                row: stuck.wait.row,
                on: stuck.wait.on,
                words: stuck.words(),
                other: goals.find(|goal| *goal != e.goal_id)?,
            })
        })
    }

    /// Whether no order of the moves works, because each goal on the way names another one
    /// that has to go first.
    fn moves_go_round(&self, goal: GoalId, other: GoalId, milestone: MilestoneId) -> bool {
        let mut seen = BTreeSet::from([goal]);
        let mut next = other;
        while seen.insert(next) {
            let first = self.stranded(&GoalChanged {
                goal_id: next,
                name: None,
                milestone: Some(milestone),
                spec_ids: None,
                acceptance: None,
                exit_check: None,
                source: GoalSource::Driver,
            });
            let Some(first) = first else {
                return false;
            };
            next = first.other;
        }
        true
    }

    /// The command that takes the edge away. `None` for an edge of the core, which no command
    /// removes, and for a wait for a file.
    fn remove_dep(&self, row: TaskId, dep: TaskId) -> Option<String> {
        let can = self.can_remove_dep(row, dep);
        can.is_ok()
            .then(|| format!("`core task remove-dep {row} {dep}`"))
    }
}

/// The step on a shortest way from each row to one of `later`, with that one and its
/// milestone.
fn nearest<'a>(
    waits: &BTreeMap<TaskId, Vec<Wait<'a>>>,
    later: impl Iterator<Item = (TaskId, MilestoneId)>,
) -> BTreeMap<TaskId, (Wait<'a>, TaskId, MilestoneId)> {
    let mut found = BTreeMap::new();
    let mut open: VecDeque<_> = later.map(|(row, of)| (row, row, of)).collect();
    while let Some((at, later, milestone)) = open.pop_front() {
        for wait in waits.get(&at).into_iter().flatten() {
            if let Entry::Vacant(new) = found.entry(wait.row) {
                new.insert((*wait, later, milestone));
                open.push_back((wait.row, later, milestone));
            }
        }
    }
    found
}

impl Stuck<'_> {
    fn words(&self) -> String {
        let Self {
            keeps,
            wait: Wait { row, on, file },
            later,
            later_milestone,
        } = self;
        let first = match file {
            Some(file) => format!("{file}, which the pull request of {on} holds"),
            None => on.to_string(),
        };
        let then = if on == later {
            String::new()
        } else {
            format!(", and through {on} for {later}")
        };
        format!(
            "{first}{then}. {later} is of {later_milestone}, which cannot start before {keeps} is \
             done, and {keeps} cannot be done before {row} is"
        )
    }
}

/// One alert for each such row. The core removes no edge: only the one who set it knows
/// whether the work is needed.
pub(crate) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let stuck = state.stuck_behind_later_milestones(Ways::EdgesAndFiles);
    stuck.into_iter().map(|stuck| {
        let Wait { row, on, .. } = stuck.wait;
        let remove = state.remove_dep(row, on);
        let remove = remove.map_or_else(String::new, |command| format!("{command}, "));
        Alert {
            kind: AlertKind::DepLaterMilestone,
            subject: Subject::Task { task_id: row },
            detail: format!(
                "it waits for {}. What ends the wait: {remove}both goals in one milestone, or a \
                 `core task drop` of one of the tasks",
                stuck.words()
            ),
        }
    })
}
