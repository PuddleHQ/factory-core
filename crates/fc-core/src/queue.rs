//! The answer to `core queue` (flow 4 §10): the facts of
//! [`State::queue_view`] in words.

use crate::convert::wire_name;
use crate::operator::head_name;
use crate::stops::utc;
use fc_domain::binding::{IdleReason, UsageHold};
use fc_domain::model::TasklessWork;
use fc_domain::pace::{PaceMode, PaceWindow};
use fc_domain::placement::{Band, Candidate};
use fc_domain::queue_view::{PoolView, Waits};
use fc_domain::{PoolId, State};
use fc_proto::operator::v1 as pb;

/// The most lines in one answer, the `unstick` requests included. With
/// `MAX_NAME` and `MAX_WAIT` it keeps the answer under the 4 MiB that a gRPC
/// client takes, also when each character has four bytes.
const MAX_LINES: usize = 500;
/// The most characters of a title, which can have 256 KB, and of the name of a
/// pool.
const MAX_NAME: usize = 200;
/// The most characters of a reason, which can name hundreds of tasks or tags.
const MAX_WAIT: usize = 1_000;

pub(crate) fn reply(state: &State) -> pb::QueueReply {
    let view = state.queue_view();
    let line = |waits: &Waits<'_>| line(state, waits);
    let candidates = view.queue.iter().filter_map(|waits| waits.number).count();
    let unsticks: Vec<_> = view.unsticks.iter().take(MAX_LINES).map(line).collect();
    let room = MAX_LINES - unsticks.len();
    let queue: Vec<_> = view.queue.iter().take(room).map(line).collect();
    let lines = view.unsticks.len() + view.queue.len();
    pb::QueueReply {
        running: count(view.running),
        candidates: count(candidates),
        waiting: count(view.queue.len() - candidates),
        stopped_by: wire_name(IdleReason::of(view.stopped_by.as_ref())),
        stopped_wait: view
            .stopped_by
            .map_or_else(String::new, |binding| cut(&binding.words(utc), MAX_WAIT)),
        pools: view.pools.iter().map(|seen| pool(state, seen)).collect(),
        left_out: count(lines - unsticks.len() - queue.len()),
        unsticks,
        queue,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The first `max` characters of a text, and `...` when it has more.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

pub(crate) fn pool_name(pool: &PoolId) -> String {
    cut(&pool.0, MAX_NAME)
}

fn line(state: &State, waits: &Waits<'_>) -> pb::QueueLine {
    let held = &waits.held;
    let (id, priority, title) = match held.candidate {
        Candidate::Row(row) => (
            row.task_id.to_string(),
            row.priority,
            cut(&row.title, MAX_NAME),
        ),
        Candidate::Job(job, taskless) => {
            let TasklessWork::Review { subject } = &taskless.work;
            (
                job.job_id.to_string(),
                state.priority_of(taskless),
                format!("review {}", head_name(subject)),
            )
        }
    };
    let band = held.place.map(|place| band_words(place.band()));
    pb::QueueLine {
        number: waits.number.map(count),
        id,
        priority: format!("{priority:?}"),
        band: band.unwrap_or_default().to_owned(),
        wait: cut(&held.binding.words(utc), MAX_WAIT),
        since: utc(waits.since),
        title,
    }
}

fn band_words(band: Band) -> &'static str {
    match band {
        Band::P0 => "P0",
        Band::AsP0 => "goes as P0, because a P0 task waits for it",
        Band::Small => "small work",
        Band::Rest => "normal",
    }
}

fn pool(state: &State, pool: &PoolView<'_>) -> pb::QueuePool {
    let mode = match (pool.hold, pool.mode) {
        (Some(UsageHold::Stop { .. }), _) => "stop",
        (Some(UsageHold::Stale), _) => "stale",
        (None, None) => "free",
        (None, Some(PaceMode::Slow)) => "slow",
        (None, Some(PaceMode::Hold)) => "hold",
    };
    let window = |of: PaceWindow| {
        let seen = pool.windows.iter().find(|seen| seen.window == of)?;
        Some(pb::QueueWindow {
            used: seen.used.to_string(),
            line: seen.line.map(|line| line.to_string()),
        })
    };
    pb::QueuePool {
        pool: pool_name(pool.pool),
        mode: mode.to_owned(),
        five_h: window(PaceWindow::FiveH),
        seven_d: window(PaceWindow::SevenD),
        next_start: match pool.next_start {
            Some(at) if at == state.now => "now".to_owned(),
            Some(at) => utc(at),
            None => "not known".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_band_has_its_words() {
        assert_eq!(
            [Band::P0, Band::AsP0, Band::Small, Band::Rest].map(band_words),
            [
                "P0",
                "goes as P0, because a P0 task waits for it",
                "small work",
                "normal"
            ]
        );
    }
}
