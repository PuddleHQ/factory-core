//! Test support for the core: an embedded Postgres and the replay checker.
//!
//! The Postgres binaries are bundled into the build (`postgresql_embedded`,
//! J104), so tests need neither Docker nor a system Postgres. Unix only.

mod postgres;
mod replay;

pub use postgres::{TestDb, test_db};
pub use replay::{ReplayCheckError, assert_replays, replay_check, replay_check_store};
