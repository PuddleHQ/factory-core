//! Test support for the core: an embedded Postgres and the replay checker.
//!
//! The Postgres binaries are bundled into the build (`postgresql_embedded`,
//! J104), so tests need neither Docker nor a system Postgres. Unix only.

mod cut;
mod postgres;
mod replay;

pub use cut::{Cut, Lost};
pub use postgres::{TestDb, TestServer, set_up, test_db, test_server};
pub use replay::{ProjectionError, assert_replays, check_projection};
