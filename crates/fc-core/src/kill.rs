//! Deterministic fault injection: `FC_KILL_AT=<point>` makes the core abort
//! at that point, as `kill -9` would, so a test can restart it and check that
//! the core converges (flow 5 §2.3, flow 6 §2 step 5).

use std::sync::OnceLock;

pub const ENV: &str = "FC_KILL_AT";

/// Every kill point, so a typo in a test is caught.
pub const POINTS: &[&str] = &[
    // flow 5 §2.3
    "dispatch-before-commit",
    "assign-before-send",
    "assign-after-send",
    "accept-after-commit",
    "turn-after-commit",
    "result-before-commit",
    "result-before-ack",
    "kill-before-send",
    // flow 6 §2 and §5
    "pr-before-create",
    "pr-after-create",
    "arm-after-enable",
    // flow 6 §3.3
    "status-before-post",
    "status-after-post",
    "queue-status-before-post",
    "queue-status-after-post",
    // flow 6 §7
    "close-before",
    "close-after",
];

fn armed_point() -> Option<&'static str> {
    static POINT: OnceLock<Option<String>> = OnceLock::new();
    POINT
        .get_or_init(|| std::env::var(ENV).ok().filter(|p| !p.is_empty()))
        .as_deref()
}

#[must_use]
pub fn armed(point: &str) -> bool {
    debug_assert!(POINTS.contains(&point), "unknown kill point {point}");
    armed_point() == Some(point)
}

/// Aborts the process if `point` is the armed kill point.
pub fn at(point: &str) {
    if armed(point) {
        crate::diag(format_args!("kill point {point}"));
        std::process::abort();
    }
}

/// Fails at startup on a kill point that does not exist.
pub fn check_env() -> Result<(), String> {
    match armed_point() {
        Some(point) if !POINTS.contains(&point) => Err(format!(
            "{ENV}={point} is not a kill point; known: {}",
            POINTS.join(", ")
        )),
        _ => Ok(()),
    }
}
