//! The deterministic core of the factory: a pure function from input events
//! to decision events (ARCHITECTURE.md, "The one rule").
//!
//! No IO, no async, no clock and no randomness live here. Every input is an
//! event before anything reads it; [`State::apply`] folds events into the
//! state and [`decide()`] returns the decisions for the state as it stands.
//! Effects happen outside: a decision that is an intent shows up in
//! [`State::outbox`], and its outcome comes back as a new input.
//!
//! The contract with the writer around this crate:
//!
//! - One pass per input: [`step`], then append the input and the decisions
//!   it returned in one transaction.
//! - `core.booted` is the first event of a boot and carries the boot time.
//!   A `tick.clock` is recorded before every other input, so `state.now` is
//!   the time of the pass.
//! - An operator command is checked with [`State::admit`] before it is
//!   recorded.

mod apply;
pub mod binding;
pub mod brief;
mod decide;
pub mod decision;
pub mod decision_view;
mod edges;
mod entry;
pub mod event;
pub mod goal;
pub mod ids;
pub mod knobs;
mod landing;
mod later_milestone;
pub mod line;
pub mod model;
mod needs;
pub mod pace;
pub mod payload;
pub mod placement;
pub mod questions;
pub mod queue_view;
pub mod replay;
pub mod result;
mod rules;
pub mod state;
pub mod surgery;
mod views;
mod waits;

pub use decide::{Unsettled, decide, decide_with, step, step_with};
pub use event::{DecodeError, Envelope, Event, EventBody, Kind};
pub use ids::*;
pub use rules::RULES_VERSION;
pub use rules::fixes::FixWait;
pub use rules::reviews::NoReview;
pub use state::State;
pub use views::Intent;
