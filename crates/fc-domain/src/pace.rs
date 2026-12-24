//! Usage pacing (flow 4 §5): the line that the use of a window stays under, so
//! that work which is not P0 leaves something for the rest of the window. All
//! of it is integer arithmetic on the newest sample, the clock of the last tick
//! and the starts on record, so a replay gives the same answer.

use crate::binding::UsageHold;
use crate::ids::{AttemptRef, Bp, PoolId, Span, Timestamp};
use crate::knobs;
use crate::model::UsageWindow;
use crate::state::Pool;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaceWindow {
    FiveH,
    SevenD,
}

/// The stricter one is the greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaceMode {
    /// Close to the line: `PACE_SLOW_STARTS` starts in any `PACE_SLOW_SPAN`.
    Slow,
    /// At the line or over it: no start.
    Hold,
}

/// Why a pool admits no work that is not P0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaceHold {
    pub window: PaceWindow,
    pub used: Bp,
    pub line: Bp,
    pub mode: PaceMode,
    /// When the pool admits the next start if nothing more is used. `None`
    /// when a window at its line has no known reset.
    pub until: Option<Timestamp>,
}

/// A start of work that was not P0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacedStart {
    #[serde(flatten)]
    pub of: AttemptRef,
    pub started: Timestamp,
}

impl PacedStart {
    /// When it counts for slow mode no longer.
    pub(crate) fn counts_until(&self) -> Timestamp {
        self.started + knobs::PACE_SLOW_SPAN
    }
}

impl PaceWindow {
    pub(crate) fn span(self) -> Span {
        match self {
            Self::FiveH => Span::hours(5),
            Self::SevenD => Span::hours(7 * 24),
        }
    }

    fn burst(self) -> Bp {
        match self {
            Self::FiveH => knobs::PACE_BURST_5H,
            Self::SevenD => knobs::PACE_BURST_7D,
        }
    }

    /// How far the line rises from the start of the window to its end.
    fn rise(self) -> i64 {
        i64::from(knobs::PACE_CEILING.0) - i64::from(self.burst().0)
    }

    /// The line now, rounded down. With no known reset it is that of the start
    /// of the window. `None` once the reset has passed: the window holds
    /// nothing then.
    #[must_use]
    pub fn line(self, resets_at: Option<Timestamp>, now: Timestamp) -> Option<Bp> {
        let left = resets_at.map_or_else(|| self.span(), |reset| reset - now);
        if left <= Span(0) {
            return None;
        }
        let elapsed = (self.span().0 - left.0).max(0);
        let risen = self.rise() * elapsed / self.span().0;
        Some(Bp(self.burst().0 + u32::try_from(risen).unwrap_or_default()))
    }

    /// The first time at which the line is at `line` or the window has reset.
    fn reaches(self, line: i64, resets_at: Option<Timestamp>) -> Option<Timestamp> {
        let steps = (line - i64::from(self.burst().0)).clamp(0, self.rise());
        let elapsed = (steps * self.span().0 + self.rise() - 1) / self.rise();
        Some(resets_at? + Span(elapsed - self.span().0))
    }

    /// How the window paces now. `None` when it does not.
    fn pace(self, window: UsageWindow, now: Timestamp) -> Option<Pace> {
        let line = self.line(window.resets_at, now)?;
        let used = i64::from(window.used.0);
        let slow_pct = i64::from(knobs::PACE_SLOW_PCT);
        let mode = if window.used >= line {
            PaceMode::Hold
        } else if used * 100 >= i64::from(line.0) * slow_pct {
            PaceMode::Slow
        } else {
            return None;
        };
        Some(Pace {
            window: self,
            used: window.used,
            line,
            mode,
            holds_until: self.reaches(used + 1, window.resets_at),
            free_at: self.reaches(used * 100 / slow_pct + 1, window.resets_at),
        })
    }
}

/// The last of `ends` and `first`. `None` when one of the ends is not known.
fn last(mut ends: impl Iterator<Item = Option<Timestamp>>, first: Timestamp) -> Option<Timestamp> {
    ends.try_fold(first, |last, end| Some(last.max(end?)))
}

/// One window that is close to its line or over it, and the times at which its
/// line has risen far enough. A time is `None` when no reset is known.
struct Pace {
    window: PaceWindow,
    used: Bp,
    line: Bp,
    mode: PaceMode,
    holds_until: Option<Timestamp>,
    free_at: Option<Timestamp>,
}

impl Pace {
    /// When the window leaves its mode, if nothing more is used.
    fn end(&self) -> Option<Timestamp> {
        match self.mode {
            PaceMode::Hold => self.holds_until,
            PaceMode::Slow => self.free_at,
        }
    }
}

impl Pool {
    /// Why the pool admits no work that is not P0 now. Of two windows it names
    /// the stricter one, and of two that are equal the last to end (F4-J31). One
    /// with no known end ends last, and of two such ones it names the 5 h one.
    #[must_use]
    pub fn pace_hold(&self, now: Timestamp) -> Option<PaceHold> {
        let paces: Vec<Pace> = self.paces(now).collect();
        let named = paces.iter().min_by_key(|pace| {
            let end = pace.end();
            Reverse((pace.mode, end.is_none(), end))
        })?;
        let slot = self.next_slow_start(now);
        if named.mode == PaceMode::Slow && slot.is_none() {
            return None;
        }
        let holding = paces.iter().filter(|pace| pace.mode == PaceMode::Hold);
        let slowly = last(holding.map(|pace| pace.holds_until), slot.unwrap_or(now));
        let freely = last(paces.iter().map(|pace| pace.free_at), now);
        Some(PaceHold {
            window: named.window,
            used: named.used,
            line: named.line,
            mode: named.mode,
            until: slowly.into_iter().chain(freely).min(),
        })
    }

    /// The windows that are close to their line or over it.
    fn paces(&self, now: Timestamp) -> impl Iterator<Item = Pace> {
        let sample = self.last_sample.iter();
        sample.flat_map(move |sample| {
            let five_h = PaceWindow::FiveH.pace(sample.five_h, now);
            let seven_d = PaceWindow::SevenD.pace(sample.seven_d, now);
            five_h.into_iter().chain(seven_d)
        })
    }

    /// The mode of the pool. `None` is free: pacing limits nothing. In slow mode
    /// a start can be left, and `pace_hold` holds nothing then.
    #[must_use]
    pub fn pace_mode(&self, now: Timestamp) -> Option<PaceMode> {
        self.paces(now).map(|pace| pace.mode).max()
    }

    /// When work that is not P0 can next start on the pool, if no more is used:
    /// `now` when nothing holds it. `None` when no end is known.
    #[must_use]
    pub fn next_start(&self, now: Timestamp) -> Option<Timestamp> {
        let usage = self.hold(now).map(|hold| match hold {
            UsageHold::Stop { reset_at } => reset_at,
            UsageHold::Stale => None,
        });
        let pace = self.pace_hold(now).map(|hold| hold.until);
        last(usage.into_iter().chain(pace), now)
    }

    /// When slow mode allows the next start. `None` when it does now.
    fn next_slow_start(&self, now: Timestamp) -> Option<Timestamp> {
        let ends = self.paced_starts.iter().map(PacedStart::counts_until);
        ends.rev()
            .filter(|end| now < *end)
            .nth(knobs::PACE_SLOW_STARTS - 1)
    }

    /// Counts a start of work that is not P0.
    pub(crate) fn paced_start(&mut self, of: AttemptRef, now: Timestamp) {
        self.paced_starts.retain(|start| now < start.counts_until());
        self.paced_starts.push(PacedStart { of, started: now });
    }
}

impl PaceHold {
    /// Whether both are one reason: the window and the mode are part of it, and
    /// the percentages and the end are numbers (F4-J34).
    pub(crate) fn same_state(self, other: Self) -> bool {
        (self.window, self.mode) == (other.window, other.mode)
    }

    /// The reason in words, with a time as `time` writes it.
    #[must_use]
    pub fn words(&self, pool: &PoolId, time: impl Fn(Timestamp) -> String) -> String {
        let (window, used, line) = (self.window, self.used, self.line);
        let state = match self.mode {
            PaceMode::Hold => format!("has reached the pacing line of {line}"),
            PaceMode::Slow => format!(
                "is close to the pacing line of {line}, so only {} jobs start in {} min",
                knobs::PACE_SLOW_STARTS,
                knobs::PACE_SLOW_SPAN.as_secs() / 60
            ),
        };
        let next = self.until.map_or_else(
            || "no reset time is known, so the next start is not known either".to_owned(),
            |until| {
                format!(
                    "the next start can come at {} if no more is used",
                    time(until)
                )
            },
        );
        format!("the use of the {window} window of {pool} is {used} and {state}; {next}")
    }
}

impl fmt::Display for PaceWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FiveH => "5 h",
            Self::SevenD => "7 d",
        })
    }
}
