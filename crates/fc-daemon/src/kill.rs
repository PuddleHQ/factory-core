//! Deterministic fault injection, as in the core: `FC_KILL_AT=<kind>:<point>`
//! makes the daemon abort at that point of a job of that kind, as `kill -9`
//! would. A test then starts it again on the same state folder (flow 6 §3.5,
//! group 13).

use std::sync::OnceLock;

pub const ENV: &str = "FC_KILL_AT";

/// The kind of a job that judges a head, as `Assign.kind` names it.
pub const REVIEW: &str = "review";

/// Every value of `FC_KILL_AT`, so a typo in a test is caught. A run of another
/// kind passes the same places and is not hit.
pub const POINTS: &[&str] = &[
    "review:placement-after-fetch",
    "review:accept-before-spawn",
    "review:turn-after-spool",
    "review:result-after-spool",
    "review:cleanup-half-done",
    "worker:placed-before-accept",
    "worker:accept-before-spawn",
    "decision-drafter:placed-before-accept",
    "decision-drafter:accept-before-spawn",
];

fn armed_point() -> Option<&'static str> {
    static POINT: OnceLock<Option<String>> = OnceLock::new();
    POINT
        .get_or_init(|| std::env::var(ENV).ok().filter(|p| !p.is_empty()))
        .as_deref()
}

/// Aborts the process if `point` is armed for jobs of this kind.
pub fn at(kind: &str, point: &str) {
    if let Some(armed) = armed_point()
        && armed.split_once(':') == Some((kind, point))
    {
        crate::log(&format!("kill point {armed}"));
        std::process::abort();
    }
}

/// Fails the start on a kill point that does not exist.
pub fn check_env() -> anyhow::Result<()> {
    if let Some(armed) = armed_point()
        && !POINTS.contains(&armed)
    {
        anyhow::bail!(
            "{ENV}={armed} is not a kill point of the daemon; known: {}",
            POINTS.join(", ")
        );
    }
    Ok(())
}
