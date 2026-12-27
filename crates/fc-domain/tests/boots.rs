//! The boots that `core status` lists (flow 8 §13).

use fc_domain::state::State;
use fc_domain::*;

const HOUR: i64 = 3_600_000;
const T0: i64 = 1_797_000_000_000;

fn folded(events: impl IntoIterator<Item = EventBody>) -> State {
    let mut state = State::default();
    for body in events {
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: Timestamp(0),
            actor: Actor::Core,
            idem_key: None,
            body,
        });
    }
    state
}

fn boot(at: i64) -> EventBody {
    EventBody::CoreBooted(payload::CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: at.to_string(),
        at: Timestamp(T0 + at),
        config: model::CoreConfig::default(),
        rules_version: RULES_VERSION,
    })
}

fn tick(at: i64) -> EventBody {
    EventBody::TickClock(payload::TickClock {
        now: Timestamp(T0 + at),
        tick_no: 1,
        trigger: payload::TickTrigger::Periodic,
    })
}

/// When each boot was, and for how long nothing was recorded before it.
fn listed(state: &State) -> Vec<(i64, Option<i64>)> {
    let boots = state.boots.iter();
    boots
        .map(|boot| (boot.at.0 - T0, boot.down_for.map(|span| span.0)))
        .collect()
}

#[test]
fn a_boot_is_listed_for_a_day_with_the_time_that_the_core_was_down() {
    let events = [boot(0), tick(HOUR), boot(3 * HOUR), boot(3 * HOUR + 5)];
    let second = (3 * HOUR, Some(2 * HOUR));
    let third = (3 * HOUR + 5, Some(5));

    let until = |last: i64| listed(&folded(events.iter().cloned().chain([tick(last)])));

    assert_eq!(until(24 * HOUR - 1), [(0, None), second, third]);
    assert_eq!(until(24 * HOUR), [second, third]);
    assert_eq!(until(27 * HOUR), [third]);
    let none = folded(events.iter().cloned().chain([tick(28 * HOUR)]));
    assert_eq!(listed(&none), []);
    assert_eq!(none.boot.unwrap().at, Timestamp(T0 + 3 * HOUR + 5));
}

/// A clock that went back does not move the time of the log.
#[test]
fn a_boot_with_an_earlier_clock_counts_from_the_last_pass() {
    let state = folded([boot(0), tick(HOUR), boot(HOUR / 2)]);
    assert_eq!(listed(&state), [(0, None), (HOUR, Some(0))]);
}

/// A crash loop makes hundreds, and the state is written whole at each pass.
#[test]
fn the_state_keeps_the_last_fifty_boots() {
    let state = folded((0..200).map(boot));
    let kept: Vec<i64> = listed(&state).into_iter().map(|(at, _)| at).collect();
    assert_eq!(kept, (150..200).collect::<Vec<_>>());
    assert_eq!(state.boot_count, 200);
}
