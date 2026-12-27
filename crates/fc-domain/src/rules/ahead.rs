//! Whether the factory goes on with nobody at it (flow 4 §6, F4-J57). It is
//! asked while nothing runs, and reads every open row: one that waits for
//! nothing that the core knows is a row that waits for somebody.

use super::rounds::{self, NoRound};
use super::{investigator, reviews};
use crate::binding::{Binding, RepairHold, UsageHold, Waiter};
use crate::ids::{RepoName, TaskId};
use crate::model::{StopScope, TaskState};
use crate::state::{Hold, State, Task};
use std::collections::{BTreeMap, BTreeSet};

/// What ends a hold.
enum End<'a> {
    /// The core knows when, and the whole factory waits for it.
    ForAll,
    /// The core knows when.
    Known,
    /// It ends once each of these rows goes on.
    WithEach(Vec<TaskId>),
    /// It ends once one of the rows with a place in the area goes on.
    WithAPlace { area: &'a str },
    /// It ends some time after each row of the current milestone.
    WithTheMilestone,
    /// Somebody has to do something, or nobody knows when.
    Unknown,
}

/// The one place that says it: a new binding has its arm here.
fn end_of<'a>(state: &State, binding: &'a Binding) -> End<'a> {
    match binding {
        // The STOP that is named can be another one that ends later (F4-J55).
        Binding::Stop { .. } if state.stop_is_on(&StopScope::Hard) => End::ForAll,
        Binding::Stop { .. } | Binding::Backoff { .. } => End::Known,
        // The end on record is that of the first pass with this binding, so the
        // pool has to name its current one.
        // It holds no work of another tier, so it is no wait of the whole factory.
        Binding::Usage {
            pool,
            hold: UsageHold::Judge { .. },
        } => {
            let pool = state.pools.get(pool);
            let hold = pool.and_then(|pool| pool.judge_hold(state.now));
            match hold.and_then(UsageHold::ends_at) {
                Some(_) => End::Known,
                None => End::Unknown,
            }
        }
        Binding::Usage { pool, .. } => {
            let hold = state.pools.get(pool).and_then(|pool| pool.hold(state.now));
            match hold.and_then(UsageHold::ends_at) {
                Some(_) => End::ForAll,
                None => End::Unknown,
            }
        }
        // P0 work passes the pace, so it is no wait of the whole factory.
        Binding::Pace { pool, .. } => {
            let pool = state.pools.get(pool);
            let hold = pool.and_then(|pool| pool.pace_hold(state.now));
            match hold.and_then(|hold| hold.until) {
                Some(_) => End::Known,
                None => End::Unknown,
            }
        }
        Binding::Overlap { task_id, .. } => End::WithEach(vec![*task_id]),
        Binding::Deps { tasks } => End::WithEach(tasks.iter().copied().collect()),
        Binding::AreaCap { area, .. } => End::WithAPlace { area },
        Binding::Repair { hold, .. } => match hold {
            // After this long the row ends.
            RepairHold::NotRed => End::Known,
            RepairHold::Behind { task_id } => End::WithEach(vec![*task_id]),
            RepairHold::Unread
            | RepairHold::TakenOut
            | RepairHold::TakenOutInDoubt
            | RepairHold::NotNamed
            | RepairHold::NotGreen
            | RepairHold::StoppedInQueue
            | RepairHold::Stopped
            | RepairHold::RedBranch { .. } => End::Unknown,
        },
        // After its last row a milestone waits for a release run, and nobody knows when that
        // passes.
        Binding::Milestone { .. } => End::WithTheMilestone,
        Binding::Needs { .. } | Binding::Runtime { .. } | Binding::Reservation { .. } => {
            End::Unknown
        }
    }
}

/// Whether nobody has to do anything: something waits for an end that holds the
/// whole factory, or every open row and every job of no row has an end ahead.
/// The fold stores what follows from it, so another answer here needs a new
/// `STATE_VERSION` as well as a new `RULES_VERSION`.
pub(crate) fn goes_on_by_itself(state: &State) -> bool {
    let mut holds = state.waits().filter_map(|(_, hold)| hold);
    if holds.any(|hold| matches!(end_of(state, &hold.binding), End::ForAll)) {
        return true;
    }
    let open = state.tasks.values().filter(|row| !row.state.is_terminal());
    let open: Vec<&Task> = open.collect();
    let rows = OpenRows::of(state, &open);
    // Only new work ends the wait of a factory with nothing in it.
    let mut waits = state.waits().peekable();
    (!open.is_empty() || waits.peek().is_some())
        && rows.going.len() == open.len()
        && waits.all(|(waiter, hold)| match waiter {
            Waiter::Task { .. } => true,
            Waiter::Job { .. } => rows.ends(hold, None),
        })
}

struct OpenRows<'a> {
    state: &'a State,
    /// The rows that have the places of each area now. The binding on record
    /// names those of its first pass.
    places: BTreeMap<(&'a RepoName, &'a str), Vec<TaskId>>,
    /// The open rows of the current milestone.
    current: Vec<TaskId>,
    /// The open rows with an end ahead. A row that waits for others gets in
    /// after them, so rows that wait in a circle never do.
    going: BTreeSet<TaskId>,
}

impl<'a> OpenRows<'a> {
    fn of(state: &'a State, open: &[&'a Task]) -> Self {
        let mut places: BTreeMap<_, Vec<TaskId>> = BTreeMap::new();
        let has_place = |row: &&&Task| row.state == TaskState::Running && row.fix_of.is_none();
        for row in open.iter().filter(has_place) {
            let area = (&row.repo, row.footprint.area.as_str());
            places.entry(area).or_default().push(row.task_id);
        }
        let at = state.current_milestone();
        let is_current = |row: &&&Task| {
            state
                .milestone_of(row)
                .is_some_and(|(place, _)| place == at)
        };
        let current = open
            .iter()
            .filter(is_current)
            .map(|row| row.task_id)
            .collect();
        let mut rows = Self {
            state,
            places,
            current,
            going: BTreeSet::new(),
        };
        // No chain of rows is longer than their number. Most rows wait for an
        // older one, so the second round mostly finds nothing.
        for _ in open {
            let before = rows.going.len();
            for row in open {
                if rows.has_end(row) {
                    rows.going.insert(row.task_id);
                }
            }
            if rows.going.len() == before {
                break;
            }
        }
        rows
    }

    /// The one answer about a row.
    fn has_end(&self, row: &Task) -> bool {
        if row.unstick.is_some() {
            return self.ends(row.held.as_ref(), Some(&row.repo));
        }
        match row.state {
            // A backoff or a dep is named first and hides the decision, which
            // a person may have to answer (F4-J93).
            TaskState::Queued { .. } => {
                self.state.unmet_needs(row).is_empty()
                    && self.ends(row.held.as_ref(), Some(&row.repo))
            }
            TaskState::Running => match &row.fix_of {
                Some(fix) => self.going.contains(&fix.task_id),
                None => {
                    self.lands_by_itself(row)
                        || self.is_fixed_by_itself(row)
                        || self.is_repaired_after_a_stop(row)
                }
            },
            // At its relaunch cap, an investigator can send it back.
            TaskState::Blocked { .. } => self.ends(investigator::hold_of(self.state, row), None),
            TaskState::Paused { .. } | TaskState::Done { .. } | TaskState::Dropped { .. } => false,
        }
    }

    /// Whether each open pull request of the row waits for the end of a landing
    /// STOP alone, or for a review that has its own end ahead.
    fn lands_by_itself(&self, row: &Task) -> bool {
        let records = row.prs.iter().filter_map(|pr| self.state.landing(pr));
        let mut open = records.filter(|record| record.is_open()).peekable();
        open.peek().is_some()
            && open.all(|record| {
                // A head that the STOP still takes out waits for GitHub, and it
                // can be red.
                (record.disarm_requested.is_none() && self.state.landing_stop_of(record).is_some())
                    || self.ends(reviews::hold_of_next(self.state, record), None)
            })
    }

    /// Whether a fix row of the row's pull request has an end ahead (F6-J166).
    fn is_fixed_by_itself(&self, row: &Task) -> bool {
        let mut fixes = self.state.fixes_of(row.task_id);
        fixes.any(|fix| self.going.contains(&fix.task_id))
    }

    /// Whether each open pull request of the row gets a repair once the STOP on
    /// the repairs ends (F4-J84).
    fn is_repaired_after_a_stop(&self, row: &Task) -> bool {
        let records = row.prs.iter().filter_map(|pr| self.state.landing(pr));
        let mut open = records.filter(|record| record.is_open()).peekable();
        open.peek().is_some()
            && open
                .all(|record| matches!(rounds::due(self.state, record), Err(NoRound::Stopped(_))))
    }

    /// `repo` is that of the row. A job of no row waits for no place.
    fn ends(&self, hold: Option<&Hold>, repo: Option<&RepoName>) -> bool {
        let goes_on = |row: &TaskId| self.going.contains(row);
        hold.is_some_and(|hold| match end_of(self.state, &hold.binding) {
            End::ForAll | End::Known => true,
            End::WithEach(rows) => rows.iter().all(goes_on),
            End::WithAPlace { area } => repo
                .and_then(|repo| self.places.get(&(repo, area)))
                .is_some_and(|rows| rows.iter().any(goes_on)),
            End::WithTheMilestone => !self.current.is_empty() && self.current.iter().all(goes_on),
            End::Unknown => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventBody;
    use crate::ids::{PrRef, Timestamp};
    use crate::model::{FixOf, FixReason, Footprint, Priority, TaskKind, TaskSource};
    use crate::payload::TaskCreated;
    use crate::state::Unstick;

    /// T-1 to T-3, each held as given.
    fn rows(holds: [Binding; 3]) -> State {
        let mut state = State::default();
        for (n, binding) in (1..).zip(holds) {
            state.apply_next(&EventBody::TaskCreated(TaskCreated {
                task_id: TaskId(n),
                repo: "acme/widgets".into(),
                title: "a row".into(),
                text: String::new(),
                kind: TaskKind::Worker,
                goal: None,
                priority: Priority::P2,
                footprint: Footprint {
                    files: vec![],
                    area: "core".into(),
                },
                required_tags: [].into(),
                deps: vec![],
                needs: vec![],
                source: TaskSource::Cli,
                fix_of: None,
                rulings: Vec::new(),
                covers: vec![],
                fault_of: None,
            }));
            let row = state.tasks.get_mut(&TaskId(n)).unwrap();
            row.held = Some(Hold {
                binding,
                since: Timestamp(0),
                no_room_since: None,
            });
        }
        state
    }

    fn behind(rows: &[u64]) -> Binding {
        Binding::Deps {
            tasks: rows.iter().map(|n| TaskId(*n)).collect(),
        }
    }

    fn backoff() -> Binding {
        Binding::Backoff {
            until: Timestamp(1),
        }
    }

    /// Each of `rows` has a place in the area, and its `unstick` waits.
    fn with_places(mut state: State, rows: &[u64]) -> State {
        for n in rows {
            let row = state.tasks.get_mut(&TaskId(*n)).unwrap();
            row.state = TaskState::Running;
            row.unstick = Some(Unstick {
                reason: "again".into(),
                surgery_id: None,
            });
        }
        state
    }

    fn for_the_file_of(row: u64) -> Binding {
        Binding::Overlap {
            file: "src/a.rs".into(),
            task_id: TaskId(row),
            files_unknown: false,
        }
    }

    /// The row that has a place waits for the file of the row that wants it.
    #[test]
    fn a_place_comes_free_with_one_of_the_rows_that_have_one_now() {
        let for_a_place = || Binding::AreaCap {
            area: "core".into(),
            running: [TaskId(1)].into(),
        };
        let another_holder = [for_the_file_of(3), backoff(), for_a_place()];
        let state = with_places(rows(another_holder.clone()), &[1, 2]);
        assert!(goes_on_by_itself(&state));

        // T-2 is of the area too, and has no place.
        let state = with_places(rows(another_holder.clone()), &[1]);
        assert!(!goes_on_by_itself(&state));

        // A fix row has none either, though it runs (F6-J163).
        let mut state = with_places(rows(another_holder), &[1, 2]);
        state.tasks.get_mut(&TaskId(2)).unwrap().fix_of = Some(FixOf {
            task_id: TaskId(9),
            repo: "acme/widgets".into(),
            pr: 7,
            head_sha: String::new(),
            reason: FixReason::Conflict,
            checks: Vec::new(),
            plan: None,
        });
        assert!(!goes_on_by_itself(&state));
    }

    #[test]
    fn a_repair_that_waits_for_checks_or_for_another_one_has_an_end() {
        let repair = |hold: RepairHold| Binding::Repair {
            pr: PrRef {
                repo: "acme/widgets".into(),
                number: 7,
            },
            hold,
        };
        let after = |n: u64| repair(RepairHold::Behind { task_id: TaskId(n) });
        let red_branch = RepairHold::RedBranch {
            workflow: "ci".into(),
            branch: "main".into(),
        };
        let cases = [
            ([repair(RepairHold::NotRed), after(1), after(2)], true),
            ([repair(RepairHold::Unread), after(1), backoff()], false),
            ([backoff(), repair(RepairHold::Unread), backoff()], false),
            ([backoff(), repair(RepairHold::Stopped), backoff()], false),
            ([backoff(), repair(RepairHold::TakenOut), backoff()], false),
            ([backoff(), repair(red_branch), backoff()], false),
        ];
        for (holds, goes_on) in cases {
            let state = rows(holds.clone());
            assert_eq!(goes_on_by_itself(&state), goes_on, "{holds:?}");
        }
    }

    /// The core lets no circle in, and one would wait for ever.
    #[test]
    fn rows_that_wait_in_a_circle_have_no_end() {
        let cases = [
            ([backoff(), behind(&[1]), behind(&[2])], true),
            // Each waits for a younger one.
            ([behind(&[2]), behind(&[3]), backoff()], true),
            ([behind(&[2]), behind(&[1]), backoff()], false),
            ([behind(&[2, 3]), behind(&[1]), backoff()], false),
            ([behind(&[1]), backoff(), backoff()], false),
        ];
        for (holds, goes_on) in cases {
            let state = rows(holds.clone());
            assert_eq!(goes_on_by_itself(&state), goes_on, "{holds:?}");
        }
    }
}
