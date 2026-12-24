//! The texts of a STOP, in the commands and in the status: its scope, its end
//! and what it holds (flow 4 §4, §10).

use crate::convert::{proto_time, timestamp};
use fc_domain::model::StopScope;
use fc_domain::payload::StopSet;
use fc_domain::state::Stop;
use fc_domain::{Span, State, Timestamp};
use fc_proto::operator::v1 as pb;
use std::str::FromStr;

const SCOPES: [StopScope; 2] = [StopScope::Hard, StopScope::Landing];

/// The end of a STOP as the user writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    At(Timestamp),
    In(Span),
}

impl End {
    pub(crate) fn after(self, now: Timestamp) -> Timestamp {
        match self {
            Self::At(end) => end,
            Self::In(span) => now + span,
        }
    }

    /// Whether this end gave `until` in an event of `recorded_at`. The core
    /// counts a span from just before that time. Two spans differ by a minute
    /// at least, so half of one tells them apart.
    pub(crate) fn gave(self, until: Timestamp, recorded_at: Timestamp) -> bool {
        match self {
            Self::At(end) => end == until,
            Self::In(span) => ((recorded_at + span) - until).0.abs() < Span::secs(30).0,
        }
    }
}

/// The longest time from now, in days: a STOP has an end that somebody meant.
const MAX_DAYS: i64 = 90;

impl FromStr for End {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if let Some(end) = span(text)
            .map(Self::In)
            .or_else(|| time(text).map(Self::At))
        {
            return Ok(end);
        }
        let shown = echoed(text);
        Err(if time(&format!("{text}Z")).is_some() {
            format!(
                "{shown} has no offset from UTC: write that of your zone behind it, as +01:00, or \
                 Z for UTC"
            )
        } else {
            format!(
                "{shown} is no end of a STOP: write a time from now as 45m, 2h or 3d, of at most \
                 {MAX_DAYS} days, or a time with its offset as 2026-12-24T18:00+01:00"
            )
        })
    }
}

/// What the user typed, between quotes, without the rest of a long text.
fn echoed(text: &str) -> String {
    let start: String = text.chars().take(40).collect();
    let rest = if start == text { "" } else { "..." };
    format!("{start:?}{rest}")
}

fn span(text: &str) -> Option<Span> {
    let unit = |suffix, spans: fn(i64) -> Span| {
        let count: u32 = text.strip_suffix(suffix)?.parse().ok()?;
        Some(spans(count.into()))
    };
    unit('m', Span::mins)
        .or_else(|| unit('h', Span::hours))
        .or_else(|| unit('d', |days| Span::hours(24 * days)))
        .filter(|span| *span <= Span::hours(24 * MAX_DAYS))
}

/// A time with its offset, and with or without seconds. The parser takes a time
/// with no offset as UTC, which is not what a person means by it. It also takes
/// a year of any length, which would overflow a `Timestamp`.
fn time(text: &str) -> Option<Timestamp> {
    let (date, time_of_day) = text.split_once('T')?;
    let (clock, offset) = time_of_day.split_at(time_of_day.find(['Z', '+', '-'])?);
    if date.len() != 10 {
        return None;
    }
    let seconds = if clock.len() == 5 { ":00" } else { "" };
    let whole = format!("{date}T{clock}{seconds}{offset}");
    timestamp(whole.parse().ok().as_ref())
}

/// Whole seconds in UTC, as `2026-12-24T17:00:00Z`.
pub(crate) fn utc(at: Timestamp) -> String {
    let whole = Timestamp(at.0 - at.0.rem_euclid(1_000));
    proto_time(whole).to_string()
}

pub(crate) fn scope(text: &str) -> Result<StopScope, String> {
    SCOPES
        .into_iter()
        .find(|scope| scope.to_string() == text)
        .ok_or_else(|| format!("scope {} is not hard or landing", echoed(text)))
}

/// A STOP as the reason of a wait.
pub(crate) fn named(scope: StopScope, until: Timestamp) -> String {
    format!("{scope} STOP until {}", utc(until))
}

/// What the STOP that `set` recorded holds now. A retried command can get its
/// answer after the end of its STOP.
pub(crate) fn effect(state: &State, set: &StopSet) -> &'static str {
    let is_on = |stop: &Stop| stop.until == set.until && stop.reason == set.reason;
    if !state.stop(set.scope).is_some_and(is_on) {
        return "it is not on any more, see `core status`";
    }
    match set.scope {
        StopScope::Hard => {
            "nothing new is launched, jobs that are assigned or running go on, merging goes on"
        }
        StopScope::Landing => {
            "the core arms nothing and takes out the heads that it armed, jobs go on. On a repo that \
             does not require `review`, a head that GitHub is just queueing can still merge: look \
             at its merged pull requests in a few minutes"
        }
    }
}

/// What a retried clear says of a STOP that came after it, or nothing.
pub(crate) fn newer(state: &State, scope: StopScope) -> String {
    state.stop(scope).map_or_else(String::new, |stop| {
        format!(
            "a newer {} is on, see `core status`",
            named(scope, stop.until)
        )
    })
}

/// The STOPs that are on.
pub(crate) fn on(state: &State) -> Vec<pb::StopStatus> {
    SCOPES
        .into_iter()
        .filter_map(|scope| state.stop(scope))
        .map(|stop| pb::StopStatus {
            scope: stop.scope.to_string(),
            until: utc(stop.until),
            reason: stop.reason.clone(),
            since: utc(stop.since),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A retry an hour later still finds the end that its key gave, and
    /// another end does not pass for it.
    #[test]
    fn an_end_gave_the_time_that_an_event_recorded_just_after_it() {
        let recorded_at = Timestamp(1_000_000_000);
        let gave =
            |end: End, off: i64| end.gave(Timestamp(recorded_at.0 + 7_200_000 + off), recorded_at);
        let two_hours = End::In(Span::hours(2));

        assert_eq!(
            [-30_000, -29_999, 0, 29_999, 30_000].map(|off| gave(two_hours, off)),
            [false, true, true, true, false]
        );
        let at = End::At(Timestamp(1_007_200_000));
        assert_eq!([-1, 0, 1].map(|off| gave(at, off)), [false, true, false]);
    }

    #[test]
    fn a_time_is_shown_in_whole_seconds_of_utc() {
        assert_eq!(utc(Timestamp(1_999)), "1970-01-01T00:00:01Z");
    }
}
