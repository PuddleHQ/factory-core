//! `factory-daemon`: the host agent of flow 5 §3. It registers with the core,
//! keeps one TLS `Link` stream, runs each assigned attempt at most once in its
//! own worktree and process group, and spools every message until acked.

pub mod attempt;
pub mod config;
pub mod cred;
pub mod git;
pub mod host;
pub mod ledger;
pub mod link;
pub mod mcp;
pub mod probe;
pub mod runtime;
pub mod sample;
pub mod spool;
pub mod stream;
pub mod wire;

/// One line on stderr with a UTC timestamp.
#[expect(clippy::print_stderr, reason = "the daemon's log is its stderr")]
pub fn log(msg: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    eprintln!("[{}.{:03}] {msg}", now.as_secs(), now.subsec_millis());
}
