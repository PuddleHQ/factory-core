//! `factory-daemon`: the host agent of flow 5 §3. It registers with the core,
//! keeps one TLS `Link` stream, runs each assigned attempt at most once in its
//! own worktree and process group, and spools every message until acked.

use std::io::Write;

pub mod attempt;
pub mod beside;
mod command;
pub mod config;
pub mod cred;
pub mod git;
pub mod host;
pub mod kill;
pub mod ledger;
pub mod link;
pub mod mcp;
pub mod probe;
pub mod reaper;
pub mod runtime;
pub mod sample;
pub mod spool;
pub mod stream;
pub mod wire;

/// One line on stderr, which is the daemon's log, with a UTC timestamp. A line
/// that cannot be written, as on a full disk, is lost and stops nothing.
pub fn log(msg: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (secs, millis) = (now.as_secs(), now.subsec_millis());
    writeln!(std::io::stderr(), "[{secs}.{millis:03}] {msg}").ok();
}
