//! Why the pass stopped launching, and the alerts that keep a factory from
//! standing still in silence (flow 4 §6, steps 3 to 5).

use super::{Batch, ahead, name};
use crate::binding::{Binding, BindingKind, IdleReason, Waiter};
use crate::event::EventBody;
use crate::knobs;
use crate::model::{Alert, AlertKind, Subject};
use crate::payload::{FillStopped, QueueHeld};
use crate::placement::{Board, Held};
use crate::state::State;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Records what holds each row, job and `unstick` that did not launch, once
/// it is another reason than the one on record. Then why the pass stopped,
/// once that is another reason.
///
/// It runs after `dispatch::launch` finds nothing more to place, so a wait
/// that ends in the pass that began it records nothing. One walk gives both,
/// so that both have the numbers of this pass.
pub(crate) fn record(state: &State) -> Batch {
    let rows: Vec<Held<'_>> = Board::of(state).held().collect();
    let Stopped {
        binding,
        held,
        waiting,
    } = Stopped::of(&rows);
    let unrecorded = rows.into_iter().filter(|row| row.since().is_none());
    let mut out: Batch = unrecorded
        .map(|row| {
            EventBody::QueueHeld(QueueHeld {
                subject: row.waiter(),
                binding: row.binding,
            })
        })
        .collect();
    if !same_reason(state.fill.binding.as_ref(), binding.as_ref()) {
        let live = state.live_attempts().count();
        out.push(EventBody::FillStopped(FillStopped {
            idle_reason: IdleReason::of(binding.as_ref()),
            binding,
            held,
            waiting,
            live_attempts: u32::try_from(live).unwrap_or(u32::MAX),
        }));
    }
    out
}

/// Why nothing more launches, from everything that waits.
pub(crate) struct Stopped {
    /// Of the gate that holds the most candidates, the binding of the first of
    /// them in the total order (F4-J67). `None` when nothing is a candidate.
    pub binding: Option<Binding>,
    /// The candidates per gate.
    pub held: BTreeMap<BindingKind, u32>,
    /// The rows and jobs that are no candidate, per filter.
    pub waiting: BTreeMap<BindingKind, u32>,
}

impl Stopped {
    /// An `unstick` has no place in the queue and counts for nothing here.
    pub(crate) fn of(rows: &[Held<'_>]) -> Self {
        let mut held = BTreeMap::new();
        let mut waiting = BTreeMap::new();
        let mut in_order = BTreeMap::new();
        for row in rows {
            let Some(place) = row.place else {
                continue;
            };
            let kind = row.binding.kind();
            let counts = if kind.is_filter() {
                &mut waiting
            } else {
                in_order.insert((kind, place), &row.binding);
                &mut held
            };
            *counts.entry(kind).or_insert(0_u32) += 1;
        }
        // Ties go to the earlier gate.
        let most = held
            .iter()
            .max_by_key(|(kind, count)| (**count, Reverse(**kind)))
            .map(|(kind, _)| *kind);
        let binding = in_order
            .into_iter()
            .find(|((kind, _), _)| Some(*kind) == most)
            .map(|(_, binding)| binding.clone());
        Self {
            binding,
            held,
            waiting,
        }
    }
}

fn same_reason(recorded: Option<&Binding>, now: Option<&Binding>) -> bool {
    match (recorded, now) {
        (Some(recorded), Some(now)) => recorded.same_subject(now),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// The alerts of flow 4 §6 on the facts on record. None of them asks the
/// board, so `fill-violation` can catch a fault in its walk.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let unbound = state
        .waits()
        .filter(|(waiter, hold)| hold.is_none_or(|hold| has_passed(state, *waiter, &hold.binding)))
        .map(|(waiter, _)| Alert {
            kind: AlertKind::FillViolation,
            subject: waiter.into(),
            detail: "no binding".to_owned(),
        });
    let standing: BTreeSet<&Alert> = state
        .alerts
        .iter()
        .filter(|alert| alert.kind == AlertKind::ReservationWait)
        .collect();
    let no_room = state.waits().filter_map(move |(waiter, hold)| {
        let hold = hold?;
        let since = hold.no_room_since?;
        if state.now - since < knobs::RESERVATION_WAIT_ALERT {
            return None;
        }
        let alert = Alert {
            kind: AlertKind::ReservationWait,
            subject: waiter.into(),
            detail: format!(
                "waits since {}. That counts the time in which a file or the area of the task was \
                 taken, no host had a free slot, or the pace let only {} jobs start in {} min",
                since.0,
                knobs::PACE_SLOW_STARTS,
                knobs::PACE_SLOW_SPAN.as_secs() / 60
            ),
        };
        // It comes only while room is what lacks, and stands from then on.
        (hold.lacks_room() || standing.contains(&alert)).then_some(alert)
    });
    unbound.chain(no_room).chain(idle(state))
}

/// Whether the filter of a recorded binding holds nothing any more. A gate
/// never has: whether it still holds is for the walk to say.
fn has_passed(state: &State, waiter: Waiter, binding: &Binding) -> bool {
    match binding {
        Binding::Backoff { until } => *until <= state.now,
        Binding::Deps { tasks } => match waiter {
            Waiter::Task { task_id } => state
                .tasks
                .get(&task_id)
                .is_none_or(|row| state.waits_on(row).is_disjoint(tasks)),
            // A job has no edges.
            Waiter::Job { .. } => true,
        },
        Binding::Needs { decisions } => match waiter {
            Waiter::Task { task_id } => state
                .tasks
                .get(&task_id)
                .is_none_or(|row| state.unmet_needs(row).is_disjoint(decisions)),
            // A job needs no decision.
            Waiter::Job { .. } => true,
        },
        Binding::Milestone { .. } => match waiter {
            Waiter::Task { task_id } => {
                let row = state.tasks.get(&task_id);
                row.and_then(|row| state.milestone_hold(row)).as_ref() != Some(binding)
            }
            // A job has no goal.
            Waiter::Job { .. } => true,
        },
        // Whether a run would help the pull request is for the walk to say too.
        Binding::Repair { .. }
        | Binding::Stop { .. }
        | Binding::Usage { .. }
        | Binding::Pace { .. }
        | Binding::Overlap { .. }
        | Binding::AreaCap { .. }
        | Binding::Runtime { .. }
        | Binding::Reservation { .. } => false,
    }
}

fn idle(state: &State) -> Option<Alert> {
    let since = state.idle_from()?;
    if state.now - since < knobs::IDLE_REASON_STALE || ahead::goes_on_by_itself(state) {
        return None;
    }
    // The binding may change while the reason stands, so it is no part of the
    // alert.
    let reason = name(IdleReason::of(state.fill.binding.as_ref()));
    let mut detail = format!("nothing runs since {}: {reason}", since.0);
    if let Some(decisions) = state.awaited_decisions() {
        detail += "; tasks wait for ";
        detail += &decisions;
    }
    Some(Alert {
        kind: AlertKind::Idle,
        subject: Subject::Core,
        detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::step;
    use crate::goal::{ExitCheck, GoalSource, Proceed};
    use crate::ids::{GoalId, JobId, MilestoneId, TaskId, Timestamp};
    use crate::model::{
        Footprint, JobOutcome, Priority, ReviewSubject, RuntimeChoice, TaskKind, TaskSource,
        TaskState, Taskless, TasklessWork, Tier, TransitionCause, Until, Work,
    };
    use crate::payload::{
        GoalCreated, JobCreated, JobFinished, MilestoneCreated, TaskCreated, TaskStateChanged,
        TickClock, TickTrigger,
    };
    use crate::rules::alerts;
    use crate::state::Hold;

    const NOW: Timestamp = Timestamp(1_000);

    fn tick() -> EventBody {
        EventBody::TickClock(TickClock {
            tick_no: 1,
            now: NOW,
            trigger: TickTrigger::Periodic,
        })
    }

    /// Folds the events alone, as no pass does: nothing records a binding.
    fn folded(events: &[EventBody]) -> State {
        let mut state = State::default();
        let choice = RuntimeChoice {
            runtime: "claude".into(),
            model: "a model".into(),
            pool: None,
        };
        let tiers = [Tier::Standard, Tier::Complex];
        state.config.tiers = tiers.map(|tier| (tier, vec![choice.clone()])).into();
        state.apply_next(&tick());
        for body in events {
            state.apply_next(body);
        }
        state
    }

    fn row(n: u64) -> EventBody {
        EventBody::TaskCreated(TaskCreated {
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
        })
    }

    fn job(n: u64) -> EventBody {
        EventBody::JobCreated(JobCreated {
            job_id: JobId(n),
            work: Work::Taskless(Taskless {
                work: TasklessWork::Review {
                    subject: ReviewSubject {
                        repo: "acme/widgets".into(),
                        pr: 7,
                        head_sha: "abc".into(),
                    },
                },
                priority: None,
            }),
            tier: Tier::Complex,
            limits: knobs::READER_LIMITS,
            schema: knobs::REVIEW_SCHEMA.into(),
        })
    }

    fn done(n: u64) -> EventBody {
        EventBody::TaskStateChanged(TaskStateChanged {
            task_id: TaskId(n),
            from: TaskState::Running,
            to: TaskState::Done { finished_by: None },
            cause: TransitionCause::Finish,
        })
    }

    fn violation(subject: Subject) -> Alert {
        Alert {
            kind: AlertKind::FillViolation,
            subject,
            detail: "no binding".into(),
        }
    }

    #[test]
    fn a_wait_with_nothing_on_record_is_a_violation_until_a_pass_records_why() {
        let finished = EventBody::JobFinished(JobFinished {
            job_id: JobId(8),
            outcome: JobOutcome::Failed,
        });
        let mut state = folded(&[row(1), row(2), done(2), job(7), job(8), finished]);

        let raised = alerts::raise(&state);
        for body in &raised {
            state.apply_next(body);
        }
        let again = alerts::raise(&state);
        let settled = step(&mut state, &tick()).unwrap();

        let of_the_row = violation(Subject::Task { task_id: TaskId(1) });
        let of_the_job = violation(Subject::Job { job_id: JobId(7) });
        assert_eq!(
            raised,
            [
                EventBody::AlertRaised(of_the_row.clone()),
                EventBody::AlertRaised(of_the_job.clone())
            ]
        );
        assert_eq!(again, []);
        assert_eq!(
            settled[settled.len() - 2..],
            [
                EventBody::AlertCleared(of_the_row),
                EventBody::AlertCleared(of_the_job)
            ]
        );
    }

    #[test]
    fn deps_or_a_decision_on_record_for_a_job_are_a_violation() {
        let deps = Binding::Deps {
            tasks: [TaskId(1)].into(),
        };
        let needs = Binding::Needs {
            decisions: ["D-1".into()].into(),
        };
        for binding in [deps, needs] {
            let mut state = folded(&[row(1), job(7)]);
            state.apply_next(&EventBody::QueueHeld(QueueHeld {
                subject: Waiter::Job { job_id: JobId(7) },
                binding,
            }));

            let raised: Vec<Alert> = alerts(&state).collect();

            assert_eq!(
                raised,
                [
                    violation(Subject::Task { task_id: TaskId(1) }),
                    violation(Subject::Job { job_id: JobId(7) })
                ]
            );
        }
    }

    #[test]
    fn a_filter_on_record_that_has_passed_is_a_violation_and_a_gate_is_none() {
        let deps = |tasks: &[u64]| Binding::Deps {
            tasks: tasks.iter().map(|n| TaskId(*n)).collect(),
        };
        let cases = [
            (Binding::Backoff { until: NOW }, true),
            (
                Binding::Backoff {
                    until: Timestamp(NOW.0 + 1),
                },
                false,
            ),
            (deps(&[1]), true),
            (deps(&[1, 3]), false),
            // The row has no edge to it any more.
            (deps(&[4]), true),
            (
                Binding::Needs {
                    decisions: ["D-1".into()].into(),
                },
                false,
            ),
            // The row does not need it any more.
            (
                Binding::Needs {
                    decisions: ["D-2".into()].into(),
                },
                true,
            ),
            (
                Binding::Runtime {
                    runtime: None,
                    tags: [].into(),
                },
                false,
            ),
        ];
        for (binding, violated) in cases {
            let mut state = folded(&[row(1), done(1), row(2), row(3)]);
            let waits = state.tasks.get_mut(&TaskId(2)).unwrap();
            waits.needs = vec!["D-1".into()];
            waits.deps = [1, 3].map(|n| (TaskId(n), Until::Done)).into();
            waits.held = Some(Hold {
                binding: binding.clone(),
                since: NOW,
                no_room_since: None,
            });
            state.tasks.get_mut(&TaskId(3)).unwrap().state = TaskState::Running;

            let raised: Vec<Alert> = alerts(&state).collect();

            let expected = violated.then(|| violation(Subject::Task { task_id: TaskId(2) }));
            assert_eq!(raised, Vec::from_iter(expected), "{binding:?}");
        }
    }

    /// GL-1 is in M-2, behind M-1.
    #[test]
    fn a_milestone_on_record_is_a_violation_once_the_row_does_not_wait_for_it() {
        let milestone = |n: u64| {
            EventBody::MilestoneCreated(MilestoneCreated {
                milestone_id: MilestoneId(n),
                name: "a milestone".into(),
                after: None,
                proceed: Proceed::Release,
            })
        };
        let goal = EventBody::GoalCreated(GoalCreated {
            goal_id: GoalId(1),
            name: "a goal".into(),
            repo: "acme/widgets".into(),
            milestone: MilestoneId(2),
            spec_ids: vec![],
            acceptance: vec![],
            exit_check: ExitCheck::Agent,
            source: GoalSource::Driver,
        });
        let mut state = folded(&[milestone(1), milestone(2), goal, row(1), job(9)]);
        let waits_for = |n: u64| Binding::Milestone {
            goal_id: GoalId(1),
            milestone_id: MilestoneId(n),
        };
        let mut violated = |waiter, of: Option<GoalId>, recorded: u64| {
            state.tasks.get_mut(&TaskId(1)).unwrap().goal = of;
            state.apply_next(&EventBody::QueueHeld(QueueHeld {
                subject: waiter,
                binding: waits_for(recorded),
            }));
            alerts(&state).any(|alert| alert == violation(waiter.into()))
        };
        let task_id = TaskId(1);
        let of_the_row = Waiter::Task { task_id };

        assert!(!violated(of_the_row, Some(GoalId(1)), 2));
        assert!(violated(of_the_row, Some(GoalId(1)), 3));
        assert!(violated(of_the_row, None, 2));
        let job_id = JobId(9);
        assert!(violated(Waiter::Job { job_id }, Some(GoalId(1)), 2));
    }
}
