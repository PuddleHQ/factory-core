//! The deterministic core of the factory: a pure function from input events
//! to decision events (ARCHITECTURE.md, "The one rule").
//!
//! No IO, no async, no clock and no randomness live here.

pub mod brief;
pub mod event;
pub mod ids;
pub mod knobs;
pub mod model;
pub mod payload;
pub mod result;

pub use event::{DecodeError, Envelope, Event, EventBody, Kind};
pub use ids::*;
