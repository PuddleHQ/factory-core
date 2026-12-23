//! Why the pass stopped launching, and the alerts that keep a factory from
//! standing still in silence (flow 4 §6, steps 3 to 5).

use super::{Batch, name};
use crate::binding::{Binding, BindingKind, IdleReason, UsageHold};
use crate::event::EventBody;
use crate::knobs;
use crate::model::{Alert, AlertKind, Subject};
use crate::payload::{FillStopped, QueueHeld};
use crate::placement::Board;
use crate::state::State;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// Records what holds each row, job and `unstick` that did not launch, once
/// it is another reason than the one on record. Then why the pass stopped,
/// once that is another reason.
///
/// It runs after `dispatch::launch` finds nothing more to place, so a wait
/// that ends in the pass that began it records nothing. One walk gives both,
/// so that both have the numbers of this pass.
pub(crate) fn record(state: &State) -> Batch {
    let mut out = Batch::new();
    let mut held = BTreeMap::new();
    let mut waiting = BTreeMap::new();
    let mut first = BTreeMap::new();
    for row in Board::of(state).held() {
        let kind = row.binding.kind();
        if row.in_queue {
            let counts = if kind.is_filter() {
                &mut waiting
            } else {
                first.entry(kind).or_insert_with(|| row.binding.clone());
                &mut held
            };
            *counts.entry(kind).or_insert(0_u32) += 1;
        }
        if !row
            .recorded
            .is_some_and(|last| last.same_subject(&row.binding))
        {
            out.push(EventBody::QueueHeld(QueueHeld {
                subject: row.waiter,
                binding: row.binding,
            }));
        }
    }
    // Ties go to the earlier gate.
    let binding = held
        .iter()
        .max_by_key(|(kind, count)| (**count, Reverse(**kind)))
        .and_then(|(kind, _)| first.remove(kind));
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
        .filter(|(_, hold)| hold.is_none_or(|hold| has_passed(state, &hold.binding)))
        .map(|(waiter, _)| Alert {
            kind: AlertKind::FillViolation,
            subject: waiter.into(),
            detail: "no binding".to_owned(),
        });
    let no_room = state
        .waits_for_room()
        .filter(|(_, since)| state.now - *since >= knobs::RESERVATION_WAIT_ALERT)
        .map(|(waiter, since)| Alert {
            kind: AlertKind::ReservationWait,
            subject: waiter.into(),
            detail: format!("since {}", since.0),
        });
    unbound.chain(no_room).chain(idle(state))
}

/// Whether the filter of a recorded binding holds nothing any more. A gate
/// never has: whether it still holds is for the walk to say.
fn has_passed(state: &State, binding: &Binding) -> bool {
    match binding {
        Binding::Backoff { until } => *until <= state.now,
        Binding::Deps { tasks } => tasks.iter().all(|task_id| state.is_done(*task_id)),
        Binding::Needs { .. }
        | Binding::Stop { .. }
        | Binding::Usage { .. }
        | Binding::Runtime { .. }
        | Binding::Reservation { .. } => false,
    }
}

fn idle(state: &State) -> Option<Alert> {
    let since = state.idle_from()?;
    if state.now - since < knobs::IDLE_REASON_STALE || end_is_ahead(state) {
        return None;
    }
    let binding = state.fill.binding.as_ref();
    let reason = name(IdleReason::of(binding));
    let cites = binding.map(|b| format!(", {b}")).unwrap_or_default();
    Some(Alert {
        kind: AlertKind::Idle,
        subject: Subject::Core,
        detail: format!("nothing runs since {}: {reason}{cites}", since.0),
    })
}

/// Whether the idle reason has an end that the core knows (F4-J32). It ends
/// by itself then, and needs nobody.
fn end_is_ahead(state: &State) -> bool {
    match &state.fill.binding {
        // The end on record is that of the first pass with this reason. A
        // STOP always has one, and the pool names its current one.
        Some(Binding::Stop { .. }) => true,
        Some(Binding::Usage { pool, .. }) => {
            let hold = state.pools.get(pool).and_then(|p| p.hold(state.now));
            matches!(hold, Some(UsageHold::Stop { reset_at: Some(_) }))
        }
        Some(
            Binding::Runtime { .. }
            | Binding::Reservation { .. }
            | Binding::Backoff { .. }
            | Binding::Deps { .. }
            | Binding::Needs { .. },
        ) => false,
        None => state
            .waits()
            .filter_map(|(_, hold)| hold)
            .any(|hold| hold.binding.kind() == BindingKind::Backoff),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::step;
    use crate::ids::{JobId, TaskId, Timestamp};
    use crate::model::{
        Footprint, JobOutcome, Priority, ReviewSubject, TaskKind, TaskSource, TaskState, Taskless,
        TasklessWork, Tier, TransitionCause, Work,
    };
    use crate::payload::{
        JobCreated, JobFinished, TaskCreated, TaskStateChanged, TickClock, TickTrigger,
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
            (
                Binding::Needs {
                    decisions: ["D-1".into()].into(),
                },
                false,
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
            let mut state = folded(&[row(1), done(1), row(2)]);
            state.tasks.get_mut(&TaskId(2)).unwrap().held = Some(Hold {
                binding: binding.clone(),
                since: NOW,
            });

            let raised: Vec<Alert> = alerts(&state).collect();

            let expected = violated.then(|| violation(Subject::Task { task_id: TaskId(2) }));
            assert_eq!(raised, Vec::from_iter(expected), "{binding:?}");
        }
    }
}
