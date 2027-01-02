//! The texts of a STOP, in the commands and in the status: its scope, its end
//! and what it holds (flow 4 §4, §10).

use crate::convert::{proto_time, timestamp};
use crate::operator::task_kind;
use fc_domain::binding::{Binding, Waiter};
use fc_domain::model::{StopScope, TaskClass};
use fc_domain::payload::StopSet;
use fc_domain::placement::{Board, Held};
use fc_domain::state::Stop;
use fc_domain::{Span, State, Tags, TaskId, Timestamp};
use fc_proto::operator::v1 as pb;
use std::str::FromStr;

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

/// A text from outside, between quotes, without the rest of a long one.
pub(crate) fn echoed(text: &str) -> String {
    echoed_to(40, text)
}

/// As `echoed`, with the first `most` characters.
pub(crate) fn echoed_to(most: usize, text: &str) -> String {
    let start: String = text.chars().take(most).collect();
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
pub(crate) fn time(text: &str) -> Option<Timestamp> {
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
    let whole = Timestamp(at.0.saturating_sub(at.0.rem_euclid(1_000)));
    proto_time(whole).to_string()
}

/// Reads what `StopScope` displays. Spaces around a value are left out, as
/// `core task add` does with an area.
pub(crate) fn scope(text: &str) -> Result<StopScope, String> {
    let (name, value) = match text.split_once('=') {
        Some((name, value)) => (name, Some(value.trim())),
        None => (text, None),
    };
    match (name, value) {
        ("hard", None) => Ok(StopScope::Hard),
        ("landing", None) => Ok(StopScope::Landing),
        ("repairs", None) => Ok(StopScope::Repairs),
        ("host-tag", Some("")) => {
            Err("the scope host-tag= names no tag: write host-tag=<tag>".into())
        }
        ("host-tag", Some(tag)) => Ok(StopScope::HostTag(tag.to_owned())),
        ("area", Some("")) => Err("the scope area= names no area: write area=<area>".into()),
        ("area", Some(area)) => Ok(StopScope::Area(area.to_owned())),
        ("task-class", Some(class)) => task_class(class).map(StopScope::TaskClass),
        _ => Err(format!(
            "scope {} is not hard, landing, repairs, host-tag=<tag>, area=<area> or \
             task-class=<kind>:<area>:<tag,tag>",
            echoed(text)
        )),
    }
}

/// `<kind>:<area>:<tag,tag>`. The area can have a `:` of its own.
fn task_class(text: &str) -> Result<TaskClass, String> {
    let parts = text
        .split_once(':')
        .and_then(|(kind, rest)| Some((kind, rest.rsplit_once(':')?)));
    let Some((kind, (area, tags))) = parts else {
        return Err(format!(
            "{} is no class of tasks: write <kind>:<area>:<tag,tag>, as worker:ui:linux. A task \
             with no area or no tags has that part empty, as worker::",
            echoed(text)
        ));
    };
    let kind = task_kind(kind.trim())?.into();
    let tags: Tags = match tags.trim() {
        "" => Tags::new(),
        tags => tags.split(',').map(|tag| tag.trim().to_owned()).collect(),
    };
    if tags.contains("") {
        return Err(format!(
            "the class {} has an empty tag: write its tags as linux,gpu",
            echoed(text)
        ));
    }
    Ok(TaskClass {
        kind,
        area: area.trim().to_owned(),
        tags,
    })
}

/// A STOP as the reason of a wait.
pub(crate) fn named(scope: &StopScope, until: Timestamp) -> String {
    format!("{scope} STOP until {}", utc(until))
}

/// The STOP that holds the row back after its `unstick`, as the reason of a
/// wait, or nothing. A retried command can get its answer after the launch.
pub(crate) fn on_unstick(state: &State, task_id: TaskId) -> String {
    let waiter = Waiter::Task { task_id };
    let board = Board::of(state);
    let mut held = board.held();
    match held.find(|held| held.waiter() == waiter) {
        Some(Held {
            binding: Binding::Stop { scope, until },
            ..
        }) => named(&scope, until),
        _ => String::new(),
    }
}

/// What the STOP that `set` recorded holds now. A retried command can get its
/// answer after the end of its STOP.
pub(crate) fn effect(state: &State, set: &StopSet) -> String {
    let is_on = |stop: &Stop| stop.until == set.until && stop.reason == set.reason;
    if !state.stop(&set.scope).is_some_and(is_on) {
        return "it is not on any more, see `core status`".into();
    }
    let rows = |of: &str| {
        let none = if has_open_task(state, &set.scope) {
            ""
        } else {
            ". No open task is one of them now"
        };
        format!(
            "no task {of} is launched, and no `unstick` of one, in any repo. What is \
             assigned or running goes on, and the pull requests are repaired, reviewed and \
             merged{none}"
        )
    };
    match &set.scope {
        StopScope::Hard => format!(
            "nothing is launched: no task, no repair of a pull request, no review and no \
             `unstick`. Runs that are assigned or running go on until they end, {} now, and none \
             follows them, also not after a handover. Merging goes on. All of them have ended \
             when `core queue` starts with `0 running`, but a run on a lost host, or one that the \
             alert `kill-unanswered` names, may still live. What waits starts by itself after the \
             end of the STOP",
            state.live_attempts().count()
        ),
        StopScope::Repairs => {
            "the core starts no repair of a pull request by itself, and launches none that waits. \
             A repair that is assigned or running goes on, and what it pushes is reviewed and \
             merged. `core task unstick` of the task itself, in a surgery, still starts a run"
                .into()
        }
        StopScope::Landing => {
            "the core arms nothing, also no repaired pull request, and takes out the heads that it \
             armed, and those ready to land that somebody else queued before the STOP. Jobs go on. On a repo that does not require `review`, a head that GitHub is just \
             queueing can still merge: look at its merged pull requests in a few minutes"
                .into()
        }
        StopScope::HostTag(tag) => {
            let none = if has_host(state, tag) {
                ""
            } else {
                ". No registered host has the tag now"
            };
            format!(
                "no host with the tag {tag} gets a new job, also no review, and no task that \
                 requires the tag is launched. Only the repair of a pull request, with the review \
                 of what it pushes, goes there when no other host takes it. Jobs that are \
                 assigned or running go on, merging goes on{none}"
            )
        }
        StopScope::Area(area) => rows(&format!("of the area {area}")),
        StopScope::TaskClass(TaskClass { kind, area, tags }) => {
            let area = match area.as_str() {
                "" => "no area".to_owned(),
                area => format!("the area {area}"),
            };
            let tags = if tags.is_empty() {
                "no tags".to_owned()
            } else {
                let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
                format!("exactly the tags {}", tags.join(", "))
            };
            rows(&format!("of the kind {kind} with {area} and {tags}"))
        }
    }
}

fn has_open_task(state: &State, scope: &StopScope) -> bool {
    // A STOP holds no fix row, which repairs a pull request.
    let mut open = state
        .tasks
        .values()
        .filter(|task| !task.state.is_terminal() && task.fix_of.is_none());
    open.any(|task| scope.holds(&task.class()))
}

fn has_host(state: &State, tag: &str) -> bool {
    let hosts = state.hosts.values().filter(|host| !host.is_revoked());
    let mut registered = hosts.filter_map(|host| host.registration.as_ref());
    registered.any(|registration| registration.tags.contains(tag))
}

/// What a retried clear says of a STOP that came after it, or nothing.
pub(crate) fn newer(state: &State, scope: &StopScope) -> String {
    state.stop(scope).map_or_else(String::new, |stop| {
        format!(
            "a newer {} is on, see `core status`",
            named(scope, stop.until)
        )
    })
}

/// The STOPs that are on, in the order of the scopes.
pub(crate) fn on(state: &State) -> Vec<pb::StopStatus> {
    let mut stops: Vec<&Stop> = state.stops_on().collect();
    stops.sort_by_key(|stop| &stop.scope);
    stops
        .into_iter()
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
    use fc_domain::model::{
        FixOf, FixReason, Footprint, Priority, TaskKind, TaskSource, TaskState, TransitionCause,
    };
    use fc_domain::payload::{TaskCreated, TaskStateChanged};
    use fc_domain::{Actor, Event, EventBody};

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

    /// Its pull request can have merged, and then no other task is open.
    #[test]
    fn a_fix_row_is_no_task_that_a_stop_holds() {
        let row = |task_id, fix_of| {
            EventBody::TaskCreated(TaskCreated {
                task_id: TaskId(task_id),
                repo: "acme/widgets".into(),
                title: "a row".into(),
                text: String::new(),
                kind: TaskKind::Worker,
                goal: None,
                priority: Priority::P0,
                footprint: Footprint {
                    files: vec![],
                    area: "ui".into(),
                },
                required_tags: Tags::new(),
                deps: vec![],
                needs: vec![],
                source: TaskSource::Cli,
                fix_of,
                rulings: vec![],
                covers: vec![],
                fault_of: None,
            })
        };
        let fix_of = FixOf {
            task_id: TaskId(1),
            repo: "acme/widgets".into(),
            pr: 7,
            head_sha: String::new(),
            reason: FixReason::Conflict,
            checks: Vec::new(),
            plan: None,
        };
        let ended = EventBody::TaskStateChanged(TaskStateChanged {
            task_id: TaskId(1),
            from: TaskState::Queued { not_before: None },
            to: TaskState::Done { finished_by: None },
            cause: TransitionCause::PrsMerged,
        });
        let mut state = State::default();
        let mut answers = Vec::new();
        for body in [row(2, Some(fix_of)), row(1, None), ended] {
            state.apply(&Event {
                seq: state.last_seq + 1,
                recorded_at: Timestamp(0),
                actor: Actor::Core,
                idem_key: None,
                body,
            });
            answers.push(has_open_task(&state, &StopScope::Area("ui".into())));
        }

        assert_eq!(answers, [false, true, false]);
    }

    #[test]
    fn a_time_is_shown_in_whole_seconds_of_utc() {
        assert_eq!(utc(Timestamp(1_999)), "1970-01-01T00:00:01Z");
        // Issue 62: a daemon can name any time.
        assert_eq!(utc(Timestamp(i64::MIN)), "-292275055-05-16T16:47:04.192Z");
    }
}
