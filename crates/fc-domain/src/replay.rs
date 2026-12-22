//! Replay: refold the inputs, recompute every decision, and compare with
//! what was recorded (F5-J28). A mismatch is a failed replay.
//!
//! The rules change, and a log keeps what the old ones decided. So
//! [`replay`] folds what an older version of the rules decided and
//! recomputes the rest (F5-J38). [`diff`] recomputes the whole log with the
//! current rules and tells where they first decide something else.

use crate::decide::{Unsettled, step};
use crate::event::{Event, EventBody, Kind};
use crate::rules::RULES_VERSION;
use crate::state::State;
use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    /// The log does not start at 1 or skips a number.
    Gap { expected_seq: u64, found_seq: u64 },
    /// Newer rules than this code's decided a part of the log.
    NewerRules { seq: u64, rules_version: u32 },
    /// A decision is recorded where the rules decide nothing, at the start
    /// of the log.
    DecisionBeforeInput { seq: u64 },
    /// The decisions recomputed for an input differ from the recorded ones.
    Diverged {
        input_seq: u64,
        recorded: Vec<EventBody>,
        recomputed: Vec<EventBody>,
    },
    /// The pass of an input does not settle, so the log cannot be one this
    /// code recorded: it records `input.refused` in such an input's place.
    Unsettled {
        input_seq: u64,
        unsettled: Unsettled,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gap {
                expected_seq,
                found_seq,
            } => {
                write!(f, "expected event {expected_seq}, found {found_seq}")
            }
            Self::NewerRules { seq, rules_version } => {
                write!(
                    f,
                    "event {seq} boots with version {rules_version} of the rules, which is newer than this code's"
                )
            }
            Self::DecisionBeforeInput { seq } => {
                write!(f, "event {seq} is a decision with no input before it")
            }
            Self::Diverged {
                input_seq,
                recorded,
                recomputed,
            } => {
                let names = |events: &[EventBody]| {
                    events
                        .iter()
                        .map(EventBody::type_name)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                write!(
                    f,
                    "the decisions after input {input_seq} diverge: recorded [{}], recomputed [{}]",
                    names(recorded),
                    names(recomputed)
                )
            }
            Self::Unsettled {
                input_seq,
                unsettled,
            } => write!(f, "input {input_seq}: {unsettled}"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// A log that replayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replayed {
    /// The state the log rebuilds.
    pub state: State,
    /// The last event that was folded as recorded and not checked, because
    /// older rules decided there. 0 when the whole log was recomputed.
    pub folded_to: u64,
    pub check: ReplayCheck,
}

/// What a replay that found no difference says about the current rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayCheck {
    /// They make the recorded decisions of this many inputs, at least one.
    Recomputed { inputs: u64 },
    /// Nothing: no input follows the last boot with older rules, or the log
    /// is empty. This is no pass.
    NotChecked,
}

/// What the current rules make of a whole log, whatever version decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    /// The inputs, from the start of the log, for which the current rules
    /// decide what was recorded.
    pub recomputed: u64,
    /// The first input for which they do not: `Diverged`, or `Unsettled`
    /// when their pass does not settle. The walk ends there, because every
    /// later id and sequence number follows from the recorded decisions.
    pub first: Option<ReplayError>,
}

/// Rebuilds the state from the log, checking that every decision recorded
/// by the current version of the rules is the one they make.
///
/// Everything before the first boot that follows the last boot with older
/// rules is folded as recorded. To check that part, run the release that
/// wrote it.
pub fn replay(events: &[Event]) -> Result<Replayed, ReplayError> {
    replay_at(RULES_VERSION, events)
}

/// Recomputes the whole log with the current rules, up to the first input
/// for which they decide something else. That difference is a result, not an
/// error: this is how a new version is tried on the events of a factory.
pub fn diff(events: &[Event]) -> Result<Diff, ReplayError> {
    let mut walk = Walk::default();
    let first = match walk.recompute(step, events) {
        Ok(()) => None,
        Err(difference @ (ReplayError::Diverged { .. } | ReplayError::Unsettled { .. })) => {
            Some(difference)
        }
        Err(broken_log) => return Err(broken_log),
    };
    Ok(Diff {
        recomputed: walk.inputs,
        first,
    })
}

fn replay_at(rules_version: u32, events: &[Event]) -> Result<Replayed, ReplayError> {
    let (older, current) = events.split_at(older_rules_end(rules_version, events)?);
    let mut walk = Walk::default();
    walk.fold(older)?;
    let folded_to = walk.state.last_seq;
    walk.recompute(step, current)?;
    Ok(Replayed {
        state: walk.state,
        folded_to,
        check: match walk.inputs {
            0 => ReplayCheck::NotChecked,
            inputs => ReplayCheck::Recomputed { inputs },
        },
    })
}

/// The number of events up to the first boot after the last boot with older
/// rules: 0 without such a boot, the whole log when no boot follows it.
fn older_rules_end(rules_version: u32, events: &[Event]) -> Result<usize, ReplayError> {
    let mut end = 0;
    for (index, event) in events.iter().enumerate() {
        let EventBody::CoreBooted(boot) = &event.body else {
            continue;
        };
        match boot.rules_version.cmp(&rules_version) {
            Ordering::Less => end = events.len(),
            Ordering::Equal => end = end.min(index),
            Ordering::Greater => {
                return Err(ReplayError::NewerRules {
                    seq: event.seq,
                    rules_version: boot.rules_version,
                });
            }
        }
    }
    Ok(end)
}

type Step = fn(&mut State, &EventBody) -> Result<Vec<EventBody>, Unsettled>;

/// The state after the events walked so far, and the inputs recomputed.
#[derive(Default)]
struct Walk {
    state: State,
    inputs: u64,
}

impl Walk {
    fn expect_next(&self, event: &Event) -> Result<(), ReplayError> {
        let expected_seq = self.state.last_seq + 1;
        if event.seq == expected_seq {
            return Ok(());
        }
        Err(ReplayError::Gap {
            expected_seq,
            found_seq: event.seq,
        })
    }

    fn fold(&mut self, events: &[Event]) -> Result<(), ReplayError> {
        for event in events {
            self.expect_next(event)?;
            self.state.apply(event);
        }
        Ok(())
    }

    fn recompute(&mut self, step: Step, events: &[Event]) -> Result<(), ReplayError> {
        let mut rest = events;
        while let Some((input, after)) = rest.split_first() {
            self.expect_next(input)?;
            if input.body.kind() == Kind::Decision {
                return Err(ReplayError::DecisionBeforeInput { seq: input.seq });
            }
            let decided = after
                .iter()
                .take_while(|e| e.body.kind() == Kind::Decision)
                .count();
            let (recorded, next) = after.split_at(decided);
            let recorded: Vec<EventBody> = recorded.iter().map(|e| e.body.clone()).collect();
            let recomputed =
                step(&mut self.state, &input.body).map_err(|unsettled| ReplayError::Unsettled {
                    input_seq: input.seq,
                    unsettled,
                })?;
            if recomputed != recorded {
                return Err(ReplayError::Diverged {
                    input_seq: input.seq,
                    recorded,
                    recomputed,
                });
            }
            self.inputs += 1;
            rest = next;
        }
        Ok(())
    }
}

/// Rebuilds the state by folding every event as recorded, decisions
/// included. This is how a projection is rebuilt; it checks nothing.
#[must_use]
pub fn fold(events: &[Event]) -> State {
    let mut state = State::default();
    for event in events {
        state.apply(event);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{Actor, TaskId, Timestamp};
    use crate::payload::{TickClock, TickTrigger};

    /// The first events are a boot, a repo, a host and the task T-1.
    const STORED: &str = include_str!("../tests/fixtures/skeleton-v1-log.jsonl");

    fn stored(seq: usize) -> EventBody {
        let line = STORED.lines().nth(seq - 1).unwrap();
        serde_json::from_str::<Event>(line).unwrap().body
    }

    /// Records `input` and what the rules decide for it after `log`.
    fn record(log: &mut Vec<Event>, input: EventBody) {
        let mut state = fold(log);
        let decisions = step(&mut state, &input).unwrap();
        for body in std::iter::once(input).chain(decisions) {
            log.push(Event {
                seq: log.len() as u64 + 1,
                recorded_at: Timestamp(0),
                actor: Actor::Core,
                idem_key: None,
                body,
            });
        }
    }

    fn boot(log: &mut Vec<Event>, rules_version: u32) {
        let mut body = stored(1);
        if let EventBody::CoreBooted(booted) = &mut body {
            booted.rules_version = rules_version;
        }
        record(log, body);
    }

    fn add_task(log: &mut Vec<Event>, id: u64) {
        let mut body = stored(12);
        if let EventBody::TaskCreated(task) = &mut body {
            task.task_id = TaskId(id);
        }
        record(log, body);
    }

    /// Events 1 to 13: a boot at version 1, a repo, a host, and T-1 launched
    /// by the decisions 8 to 13 after input 7.
    fn one_boot() -> Vec<Event> {
        let mut log = Vec::new();
        boot(&mut log, 1);
        for seq in [3, 5, 7, 9] {
            record(&mut log, stored(seq));
        }
        add_task(&mut log, 1);
        assert_eq!((log[6].body.type_name(), log.len()), ("task.created", 13));
        log
    }

    /// `one_boot` without its last decision: no rules decide so.
    fn older_decisions() -> Vec<Event> {
        let mut log = one_boot();
        assert_eq!(log.pop().unwrap().body.type_name(), "token.mint_ordered");
        log
    }

    /// Adds a boot at version 2, the host's new registration, which a core
    /// needs before it places a job there, and T-2 with its launch.
    fn then_current_decisions(mut log: Vec<Event>) -> Vec<Event> {
        boot(&mut log, 2);
        record(&mut log, stored(9));
        add_task(&mut log, 2);
        log
    }

    /// The input at which the replay diverged, if it did.
    fn diverged_at(replayed: &Result<Replayed, ReplayError>) -> Option<u64> {
        if let Err(ReplayError::Diverged { input_seq, .. }) = replayed {
            Some(*input_seq)
        } else {
            None
        }
    }

    #[test]
    fn a_log_of_the_current_rules_is_recomputed_whole() {
        let log = one_boot();

        assert_eq!(
            replay_at(1, &log),
            Ok(Replayed {
                state: fold(&log),
                folded_to: 0,
                check: ReplayCheck::Recomputed { inputs: 6 },
            })
        );
    }

    #[test]
    fn a_decision_the_current_rules_do_not_make_fails_the_replay() {
        assert_eq!(diverged_at(&replay_at(1, &older_decisions())), Some(7));
        assert_eq!(diverged_at(&replay_at(1, &one_boot())), None);
    }

    #[test]
    fn what_older_rules_decided_is_folded_and_the_rest_recomputed() {
        let log = then_current_decisions(older_decisions());

        assert_eq!(log[12].body.type_name(), "core.booted");
        assert_eq!(
            replay_at(2, &log),
            Ok(Replayed {
                state: fold(&log),
                folded_to: 12,
                check: ReplayCheck::Recomputed { inputs: 3 },
            })
        );
    }

    #[test]
    fn a_wrong_decision_after_the_boot_with_the_current_rules_fails_the_replay() {
        let mut log = then_current_decisions(older_decisions());
        let input_seq = log
            .iter()
            .rfind(|e| e.body.type_name() == "task.created")
            .unwrap()
            .seq;
        assert_eq!(log.pop().unwrap().body.type_name(), "token.mint_ordered");

        assert_eq!(diverged_at(&replay_at(2, &log)), Some(input_seq));
    }

    #[test]
    fn the_recomputed_part_starts_after_the_last_boot_with_older_rules() {
        let mut log = Vec::new();
        for rules_version in [1, 2, 1, 2, 2] {
            boot(&mut log, rules_version);
        }
        assert_eq!(log.len(), 5);

        let replayed = replay_at(2, &log).unwrap();

        assert_eq!(
            (replayed.folded_to, replayed.check),
            (3, ReplayCheck::Recomputed { inputs: 2 })
        );
    }

    #[test]
    fn a_log_of_newer_rules_is_refused() {
        let mut log = one_boot();
        boot(&mut log, 3);
        boot(&mut log, 2);

        let error = replay_at(2, &log).unwrap_err();

        assert_eq!(
            error,
            ReplayError::NewerRules {
                seq: 14,
                rules_version: 3
            }
        );
        assert_eq!(
            error.to_string(),
            "event 14 boots with version 3 of the rules, which is newer than this code's"
        );
    }

    #[test]
    fn a_log_with_only_older_boots_is_folded_whole_and_not_checked() {
        let log = older_decisions();

        assert_eq!(
            replay_at(2, &log),
            Ok(Replayed {
                state: fold(&log),
                folded_to: 12,
                check: ReplayCheck::NotChecked,
            })
        );
    }

    #[test]
    fn a_gap_in_the_folded_part_fails_the_replay() {
        let mut log = one_boot();
        log.remove(3);

        assert_eq!(
            replay_at(2, &log),
            Err(ReplayError::Gap {
                expected_seq: 4,
                found_seq: 5
            })
        );
    }

    #[test]
    fn the_diff_reports_the_first_difference_in_a_part_that_the_replay_folds() {
        let mut log = older_decisions();
        let recorded: Vec<EventBody> = log[7..].iter().map(|e| e.body.clone()).collect();
        let recomputed: Vec<EventBody> = one_boot()[7..].iter().map(|e| e.body.clone()).collect();
        boot(&mut log, 2);
        assert_eq!(replay_at(2, &log).unwrap().folded_to, 12);

        assert_eq!(
            diff(&log),
            Ok(Diff {
                recomputed: 5,
                first: Some(ReplayError::Diverged {
                    input_seq: 7,
                    recorded,
                    recomputed,
                }),
            })
        );
    }

    #[test]
    fn the_diff_of_a_log_the_current_rules_would_record_has_no_difference() {
        assert_eq!(
            diff(&one_boot()),
            Ok(Diff {
                recomputed: 6,
                first: None,
            })
        );
    }

    #[test]
    fn a_broken_log_has_no_diff() {
        let mut log = one_boot();
        log.remove(0);

        assert_eq!(
            diff(&log),
            Err(ReplayError::Gap {
                expected_seq: 1,
                found_seq: 2
            })
        );
    }

    fn never_settles(_: &mut State, _: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
        Err(Unsettled {
            firing: "alert.raised",
        })
    }

    #[test]
    fn a_log_with_an_input_whose_pass_does_not_settle_fails_the_replay() {
        let tick = Event {
            seq: 1,
            recorded_at: Timestamp(0),
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::TickClock(TickClock {
                tick_no: 1,
                now: Timestamp(0),
                trigger: TickTrigger::Periodic,
            }),
        };

        let error = Walk::default()
            .recompute(never_settles, &[tick])
            .unwrap_err();

        assert_eq!(
            error,
            ReplayError::Unsettled {
                input_seq: 1,
                unsettled: Unsettled {
                    firing: "alert.raised"
                },
            }
        );
        assert_eq!(
            error.to_string(),
            "input 1: the pass did not settle in 10000 decisions: alert.raised keeps firing"
        );
    }
}
