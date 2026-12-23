//! Replay: refold the inputs, recompute every decision, and compare with
//! what was recorded (F5-J28). A mismatch is a failed replay.
//!
//! The rules change, and a log keeps what other versions decided. A part of
//! a log runs from one boot to the next, and one version decided all of it.
//! [`replay`] recomputes every part of the current version and folds every
//! other part as recorded (F5-J38). That is sound because each boot starts
//! from the fold of the log before it, whoever recorded that log.
//! [`diff`] recomputes the whole log with the current rules and tells where
//! they first decide something else.

use crate::decide::{Unsettled, step};
use crate::event::{Event, EventBody, Kind};
use crate::rules::RULES_VERSION;
use crate::state::State;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    /// The log does not start at 1 or skips a number.
    Gap { expected_seq: u64, found_seq: u64 },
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

/// The version of the rules before `core.booted` recorded one. It also
/// decided what a log holds before its first boot.
const FIRST_RULES: u32 = 1;

/// What a replay found, and how far it looked.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replayed {
    pub outcome: Outcome,
    /// The state after the last event that was walked.
    pub state: State,
    /// The inputs whose recomputed decisions are the recorded ones.
    pub recomputed: u64,
    /// The parts that were folded as recorded and not checked, in log order.
    pub folded: Vec<Part>,
    /// The input whose decisions a cut log holds only in part. They were
    /// folded and not checked.
    pub cut_input: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The current rules make the recorded decisions in every part of their
    /// version, for at least one input.
    Passed,
    Failed(ReplayError),
    /// No input was recomputed. This is no pass.
    NotChecked,
}

/// A part of the log: a boot up to the next boot, or what precedes the
/// first boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub first_seq: u64,
    pub last_seq: u64,
    pub rules_version: u32,
}

impl Part {
    #[must_use]
    pub fn events(&self) -> u64 {
        self.last_seq - self.first_seq + 1
    }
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

/// Rebuilds the state from the whole log, checking that every decision
/// recorded by the current version of the rules is the one they make. To
/// check the parts of another version, run a release that has it.
pub fn replay(events: &[Event]) -> Replayed {
    replay_at(RULES_VERSION, events, End::Log)
}

/// As [`replay`], for a log whose later events were left out. The cut can
/// fall between an input and its decisions, so the last input may lack some
/// of them ([`Replayed::cut_input`]).
pub fn replay_cut(events: &[Event]) -> Replayed {
    replay_at(RULES_VERSION, events, End::Cut)
}

/// Whether the last event is the last of its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Log,
    Cut,
}

/// Recomputes the whole log with the current rules, up to the first input
/// for which they decide something else. That difference is a result, not an
/// error: this is how a new version is tried on the events of a factory.
pub fn diff(events: &[Event]) -> Result<Diff, ReplayError> {
    let mut walk = Walk::default();
    let first = match walk.recompute(step, events, End::Log) {
        Ok(()) => None,
        Err(difference @ (ReplayError::Diverged { .. } | ReplayError::Unsettled { .. })) => {
            Some(difference)
        }
        Err(broken_log) => return Err(broken_log),
    };
    Ok(Diff {
        recomputed: walk.recomputed,
        first,
    })
}

fn replay_at(rules_version: u32, events: &[Event], end: End) -> Replayed {
    let mut walk = Walk::default();
    let outcome = match walk.parts(rules_version, events, end) {
        Err(error) => Outcome::Failed(error),
        Ok(()) if walk.recomputed == 0 => Outcome::NotChecked,
        Ok(()) => Outcome::Passed,
    };
    Replayed {
        outcome,
        state: walk.state,
        recomputed: walk.recomputed,
        folded: walk.folded,
        cut_input: walk.cut_input,
    }
}

/// The version of the rules that decided a part.
fn decided_by(part: &[Event]) -> u32 {
    if let Some(EventBody::CoreBooted(boot)) = part.first().map(|event| &event.body) {
        boot.rules_version
    } else {
        FIRST_RULES
    }
}

type Step = fn(&mut State, &EventBody) -> Result<Vec<EventBody>, Unsettled>;

/// A walk over a log. The fields are those of [`Replayed`].
#[derive(Default)]
struct Walk {
    state: State,
    recomputed: u64,
    folded: Vec<Part>,
    cut_input: Option<u64>,
}

impl Walk {
    fn parts(&mut self, rules_version: u32, events: &[Event], end: End) -> Result<(), ReplayError> {
        let mut parts = events
            .chunk_by(|_, next| !matches!(next.body, EventBody::CoreBooted(_)))
            .peekable();
        while let Some(part) = parts.next() {
            let decided_by = decided_by(part);
            if decided_by == rules_version {
                // Only the last part can be cut: a boot follows any other.
                let end = if parts.peek().is_some() {
                    End::Log
                } else {
                    end
                };
                self.recompute(step, part, end)?;
            } else {
                self.fold(part, decided_by)?;
            }
        }
        Ok(())
    }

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

    fn fold(&mut self, part: &[Event], rules_version: u32) -> Result<(), ReplayError> {
        let first_seq = self.state.last_seq + 1;
        for event in part {
            self.expect_next(event)?;
            self.state.apply(event);
        }
        self.folded.push(Part {
            first_seq,
            last_seq: self.state.last_seq,
            rules_version,
        });
        Ok(())
    }

    fn recompute(&mut self, step: Step, events: &[Event], end: End) -> Result<(), ReplayError> {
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
            let before = (end == End::Cut && next.is_empty()).then(|| self.state.clone());
            let recomputed =
                step(&mut self.state, &input.body).map_err(|unsettled| ReplayError::Unsettled {
                    input_seq: input.seq,
                    unsettled,
                })?;
            if let Some(before) = before
                && recorded.len() < recomputed.len()
                && recomputed.starts_with(&recorded)
            {
                self.state = before;
                for event in rest {
                    self.state.apply(event);
                }
                self.cut_input = Some(input.seq);
                return Ok(());
            }
            if recomputed != recorded {
                return Err(ReplayError::Diverged {
                    input_seq: input.seq,
                    recorded,
                    recomputed,
                });
            }
            self.recomputed += 1;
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

    /// Adds a boot at `rules_version`, the host's new registration, which a
    /// core needs before it places a job there, and a task with its launch.
    fn add_part(log: &mut Vec<Event>, rules_version: u32, task: u64) {
        boot(log, rules_version);
        record(log, stored(9));
        add_task(log, task);
    }

    /// Four parts, decided by the versions 1, 2, 1 and 2.
    fn four_parts() -> Vec<Event> {
        let mut log = one_boot();
        add_part(&mut log, 2, 2);
        add_part(&mut log, 1, 3);
        add_part(&mut log, 2, 4);
        let boots: Vec<u64> = log
            .iter()
            .filter(|e| e.body.type_name() == "core.booted")
            .map(|e| e.seq)
            .collect();
        assert_eq!((boots, log.len()), (vec![1, 14, 24, 34], 43));
        log
    }

    fn part(first_seq: u64, last_seq: u64, rules_version: u32) -> Part {
        Part {
            first_seq,
            last_seq,
            rules_version,
        }
    }

    fn replay_whole(rules_version: u32, log: &[Event]) -> Replayed {
        replay_at(rules_version, log, End::Log)
    }

    /// The input at which the replay diverged, if it did.
    fn diverged_at(replayed: &Replayed) -> Option<u64> {
        if let Outcome::Failed(ReplayError::Diverged { input_seq, .. }) = &replayed.outcome {
            Some(*input_seq)
        } else {
            None
        }
    }

    #[test]
    fn a_log_of_the_current_rules_is_recomputed_whole() {
        let log = one_boot();

        assert_eq!(
            replay_whole(1, &log),
            Replayed {
                outcome: Outcome::Passed,
                state: fold(&log),
                recomputed: 6,
                folded: vec![],
                cut_input: None,
            }
        );
    }

    #[test]
    fn a_decision_the_current_rules_do_not_make_fails_the_replay() {
        let replayed = replay_whole(1, &older_decisions());

        assert_eq!(diverged_at(&replay_whole(1, &one_boot())), None);
        assert_eq!(diverged_at(&replayed), Some(7));
        assert_eq!((replayed.recomputed, replayed.folded), (5, vec![]));
    }

    #[test]
    fn a_log_with_no_part_of_the_current_rules_is_not_checked() {
        let log = older_decisions();

        assert_eq!(
            replay_whole(2, &log),
            Replayed {
                outcome: Outcome::NotChecked,
                state: fold(&log),
                recomputed: 0,
                folded: vec![part(1, 12, 1)],
                cut_input: None,
            }
        );
    }

    #[test]
    fn a_release_still_checks_its_part_after_a_boot_with_newer_rules() {
        let mut log = one_boot();
        boot(&mut log, 2);

        let replayed = replay_whole(1, &log);

        assert_eq!(
            (replayed.outcome, replayed.recomputed, replayed.folded),
            (Outcome::Passed, 6, vec![part(14, 14, 2)])
        );
        log.remove(12);
        log[12].seq = 13;
        assert_eq!(diverged_at(&replay_whole(1, &log)), Some(7));
    }

    #[test]
    fn a_boot_with_older_rules_leaves_the_parts_around_it_checked() {
        let mut log = Vec::new();
        for rules_version in [1, 0, 1] {
            boot(&mut log, rules_version);
        }

        let replayed = replay_whole(1, &log);

        assert_eq!(
            (replayed.outcome, replayed.recomputed, replayed.folded),
            (Outcome::Passed, 2, vec![part(2, 2, 0)])
        );
    }

    #[test]
    fn each_version_recomputes_its_own_parts_and_folds_the_others() {
        let log = four_parts();

        assert_eq!(
            replay_whole(1, &log),
            Replayed {
                outcome: Outcome::Passed,
                state: fold(&log),
                recomputed: 9,
                folded: vec![part(14, 23, 2), part(34, 43, 2)],
                cut_input: None,
            }
        );
        assert_eq!(
            replay_whole(2, &log),
            Replayed {
                outcome: Outcome::Passed,
                state: fold(&log),
                recomputed: 6,
                folded: vec![part(1, 13, 1), part(24, 33, 1)],
                cut_input: None,
            }
        );
        assert_eq!(part(14, 23, 2).events(), 10);
    }

    #[test]
    fn a_tampered_decision_fails_the_check_of_its_own_version_only() {
        for (rules_version, first_seq, last_seq) in
            [(1, 1, 13), (2, 14, 23), (1, 24, 33), (2, 34, 43)]
        {
            let mut log = four_parts();
            let tampered = log[first_seq - 1..last_seq]
                .iter_mut()
                .rfind(|e| e.body.type_name() == "job.assign_pending")
                .unwrap();
            if let EventBody::JobAssignPending(assign) = &mut tampered.body {
                assign.host_id = "h9".into();
            }
            let input_seq = log[first_seq - 1..last_seq]
                .iter()
                .rfind(|e| e.body.type_name() == "task.created")
                .unwrap()
                .seq;

            assert_eq!(
                diverged_at(&replay_whole(rules_version, &log)),
                Some(input_seq)
            );
            assert_eq!(
                replay_whole(3 - rules_version, &log).outcome,
                Outcome::Passed
            );
        }
    }

    #[test]
    fn events_before_the_first_boot_count_as_version_1() {
        let mut log = Vec::new();
        record(&mut log, stored(3));
        boot(&mut log, 2);

        assert_eq!(replay_whole(1, &log).folded, vec![part(2, 2, 2)]);
        assert_eq!(replay_whole(2, &log).folded, vec![part(1, 1, 1)]);
    }

    #[test]
    fn a_log_cut_at_any_event_passes_and_names_an_input_that_lost_decisions() {
        let log = one_boot();
        let cuts: Vec<(u64, Option<u64>)> = (1..=log.len())
            .map(|end| {
                let replayed = replay_at(1, &log[..end], End::Cut);
                assert_eq!(replayed.outcome, Outcome::Passed);
                assert_eq!(replayed.state, fold(&log[..end]));
                (replayed.recomputed, replayed.cut_input)
            })
            .collect();

        assert_eq!(
            cuts,
            [
                (1, None),
                (2, None),
                (3, None),
                (4, None),
                (4, Some(5)),
                (5, None),
                (5, Some(7)),
                (5, Some(7)),
                (5, Some(7)),
                (5, Some(7)),
                (5, Some(7)),
                (5, Some(7)),
                (6, None),
            ]
        );
    }

    #[test]
    fn a_cut_at_any_event_of_a_log_with_several_versions_fails_neither_check() {
        let log = four_parts();
        for rules_version in [1, 2] {
            for end in 1..=log.len() {
                let replayed = replay_at(rules_version, &log[..end], End::Cut);

                let expected = if rules_version == 2 && end < 14 {
                    Outcome::NotChecked
                } else {
                    Outcome::Passed
                };
                assert_eq!(replayed.outcome, expected, "version {rules_version}, {end}");
                assert_eq!(replayed.state, fold(&log[..end]));
            }
        }
    }

    #[test]
    fn a_cut_excuses_missing_decisions_at_the_end_only() {
        let whole_log = older_decisions();
        let mut boot_follows = older_decisions();
        boot(&mut boot_follows, 1);
        let mut wrong = older_decisions();
        wrong.truncate(8);
        wrong[7].body = wrong[5].body.clone();

        assert_eq!(diverged_at(&replay_whole(1, &whole_log)), Some(7));
        for log in [boot_follows, wrong] {
            assert_eq!(diverged_at(&replay_at(1, &log, End::Cut)), Some(7));
        }
    }

    #[test]
    fn the_public_replays_check_the_current_version() {
        let mut log = Vec::new();
        boot(&mut log, RULES_VERSION);
        record(&mut log, stored(3));
        record(&mut log, stored(5));
        record(&mut log, stored(7));
        record(&mut log, stored(9));
        log.pop();

        assert_eq!(diverged_at(&replay(&log)), Some(5));
        let cut = replay_cut(&log);
        assert_eq!(
            (cut.outcome, cut.recomputed, cut.cut_input),
            (Outcome::Passed, 4, Some(5))
        );
    }

    #[test]
    fn a_gap_in_a_folded_part_fails_the_replay() {
        let mut log = one_boot();
        log.remove(3);

        assert_eq!(
            replay_whole(2, &log).outcome,
            Outcome::Failed(ReplayError::Gap {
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
        assert_eq!(replay_whole(2, &log).folded, vec![part(1, 12, 1)]);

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
            .recompute(never_settles, &[tick], End::Log)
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
