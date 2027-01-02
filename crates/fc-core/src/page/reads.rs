//! What the page shows, as JSON (flow 2 §12), and when to read it again.

use super::{Door, Id, Refused};
use crate::config::OperatorActor;
use crate::decisions;
use axum::extract::{Extension, State};
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use fc_domain::decision_view::{Card, Choice, Line, Listed};
use fc_proto::shown::escaped;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, watch};
use tokio_stream::wrappers::WatchStream;
use tokio_stream::{Stream, StreamExt as _};

/// The most streams of changes that a person can have open. Each keeps a connection, and a
/// browser opens 6 of them to one address, so two are left to read and to answer.
const STREAMS: usize = 4;

/// The places for the streams, of the user and of the driver.
#[derive(Clone)]
pub(super) struct Streams([Arc<Semaphore>; 2]);

impl Default for Streams {
    fn default() -> Self {
        Self([0, 1].map(|_| Arc::new(Semaphore::new(STREAMS))))
    }
}

/// Every question of a view, the most useful one first. The page shows one of them at
/// a time.
pub(super) async fn list(
    State(door): State<Door>,
    Extension(by): Extension<OperatorActor>,
    uri: Uri,
) -> Result<Response, Refused> {
    let asked = |name: &str| {
        let parts = uri.query().unwrap_or_default().split('&');
        let mut values = parts.filter_map(|part| part.strip_prefix(name)?.strip_prefix('='));
        values.next().unwrap_or_default()
    };
    let view = decisions::view(asked("for"), asked("sort"))?;
    let state = door.operator.state();
    let list = state.decisions_listed(view, decisions::reader(by));
    let decisions: Vec<Value> = list
        .decisions
        .iter()
        .map(|Listed { id, about }| json!({ "id": id, "about": lines(about) }))
        .collect();
    let body = json!({
        "at": state.last_seq, "head": lines(&list.head), "decisions": decisions,
        "left_out": lines(&list.left_out),
    });
    Ok(super::json(StatusCode::OK, &body))
}

pub(super) async fn show(
    State(door): State<Door>,
    Id(id): Id,
    Extension(by): Extension<OperatorActor>,
) -> Result<Response, Refused> {
    let id = decisions::id(&id)?;
    let state = door.operator.state();
    let card = state.decision_card(&id, decisions::reader(by));
    let card = card.map_err(|why| Refused(StatusCode::NOT_FOUND, why.0))?;
    Ok(super::json(StatusCode::OK, &shown(state.last_seq, &card)))
}

/// The number of the last event of the log, now and after each change, at most once a
/// second. The page then reads again what it shows.
pub(super) async fn changes(
    State(door): State<Door>,
    Extension(by): Extension<OperatorActor>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, Refused> {
    let Streams([user, driver]) = door.streams;
    let places = match by {
        OperatorActor::User => user,
        OperatorActor::Driver => driver,
    };
    let place = places.try_acquire_owned().map_err(|_| {
        let why = format!("{STREAMS} pages follow the changes already, so close one of them");
        Refused(StatusCode::TOO_MANY_REQUESTS, why)
    })?;
    let events = numbers(door.operator.watch()).map(move |number| {
        // It is free again when the browser closes the stream.
        let _kept = &place;
        Ok(Event::default().data(number.to_string()))
    });
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

/// The number of now comes at once, so a change between a read and this is not lost.
fn numbers(states: watch::Receiver<Arc<fc_domain::state::State>>) -> impl Stream<Item = u64> {
    let states = WatchStream::new(states).throttle(Duration::from_secs(1));
    states.map(|state| state.last_seq)
}

fn shown(at: u64, card: &Card) -> Value {
    let option = |choice: &Choice| {
        json!({
            "id": choice.id, "is_recommended": choice.is_recommended,
            "can_choose": choice.can_choose, "about": lines(&choice.about),
        })
    };
    json!({
        "at": at,
        "draft_no": card.draft_no,
        "question": lines(&card.question),
        "about": lines(&card.about),
        "options": card.options.iter().map(option).collect::<Vec<_>>(),
        "recommendation": lines(&card.recommendation),
        "undo": lines(&card.undo),
        "detail": lines(&card.detail),
        "unanswered": lines(&card.unanswered),
        "answering": lines(&card.answering),
        "history": lines(&card.history),
        "can": card.can,
    })
}

/// `quoted` lines are those of a run or a person, which have to look different from the
/// core's (F2-J112). What nobody would see in them is escaped here, so the page has no
/// rule for it.
fn lines(lines: &[Line]) -> Vec<Value> {
    let line = |line: &Line| match line {
        // The terminal sets some of these in, and the page has a place for each part.
        Line::Core(text) | Line::Command(text) | Line::Terminal(text) => {
            json!({ "text": escaped(text.trim_start()), "quoted": false })
        }
        Line::Quote(text) => json!({ "text": escaped(text), "quoted": true }),
    };
    lines.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fc_domain::state::State;

    #[tokio::test(start_paused = true)]
    async fn the_number_of_now_comes_at_once_and_a_later_one_at_most_once_a_second() {
        let at = |last_seq| {
            Arc::new(State {
                last_seq,
                ..State::default()
            })
        };
        let (changed, states) = watch::channel(at(7));
        let start = tokio::time::Instant::now();
        let mut numbers = std::pin::pin!(numbers(states));
        // The clock goes on by itself while nothing comes.
        let first = tokio::time::timeout(Duration::from_secs(1), numbers.next());
        assert_eq!(first.await, Ok(Some(7)));
        assert_eq!(start.elapsed(), Duration::ZERO);

        for seq in 8..=10 {
            changed.send(at(seq)).unwrap();
        }
        assert_eq!(numbers.next().await, Some(10));
        // The timer counts in milliseconds.
        assert!(start.elapsed().as_millis().abs_diff(1_000) <= 1);
    }
}
