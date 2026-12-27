//! Deterministic fault injection: `FC_KILL_AT=<point>` makes the core abort
//! at that point, as `kill -9` would, so a test can restart it and check that
//! the core converges (flow 5 §2.3, flow 6 §2 step 5). The daemon has the same
//! mechanism, with points of its own.

use fc_domain::JobId;
use fc_domain::model::JobKind;
use fc_domain::state::State;
use std::sync::OnceLock;

pub const ENV: &str = "FC_KILL_AT";

/// The points in the life of a job. `FC_KILL_AT` names the kind of the job
/// too, as in `review:assign-before-send`: a task has a worker's run before its
/// review, and a point without the kind would hit that one (F6-J150).
const JOB_POINTS: &[&str] = &[
    // flow 5 §2.3
    "dispatch-before-commit",
    "assign-before-send",
    "assign-after-send",
    "accept-after-commit",
    "turn-after-commit",
    "result-before-commit",
    "result-before-ack",
    "kill-before-send",
];

/// The points in the landing of a pull request.
const PR_POINTS: &[&str] = &[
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

/// The points in a boot.
const BOOT_POINTS: &[&str] = &[
    // flow 8 §2, step 3b
    "crash-loop-before-rename",
];

/// Every value of `FC_KILL_AT`, so a typo in a test is caught.
#[must_use]
pub fn known() -> Vec<String> {
    let kinds = [
        JobKind::Worker,
        JobKind::Fixer,
        JobKind::Research,
        JobKind::Review,
        JobKind::DecisionDrafter,
        JobKind::Judge,
        JobKind::Investigator,
        JobKind::RedInvestigator,
    ];
    let of_jobs = kinds.into_iter().flat_map(|kind| {
        JOB_POINTS
            .iter()
            .map(move |point| format!("{kind}:{point}"))
    });
    let others = PR_POINTS.iter().chain(BOOT_POINTS);
    of_jobs.chain(others.map(ToString::to_string)).collect()
}

fn armed_point() -> Option<&'static str> {
    static POINT: OnceLock<Option<String>> = OnceLock::new();
    POINT
        .get_or_init(|| std::env::var(ENV).ok().filter(|p| !p.is_empty()))
        .as_deref()
}

fn die() -> ! {
    let point = armed_point().unwrap_or_default();
    crate::diag(format_args!("kill point {point}"));
    std::process::abort();
}

/// Aborts the process if `point`, one of a pull request or a boot, is the armed one.
pub fn at(point: &str) {
    let is_known = PR_POINTS.contains(&point) || BOOT_POINTS.contains(&point);
    debug_assert!(is_known, "unknown kill point {point}");
    if armed_point() == Some(point) {
        die();
    }
}

/// Whether `point` is armed for the kind of the job `job_id`.
#[must_use]
pub fn armed_in_job(point: &str, state: &State, job_id: JobId) -> bool {
    debug_assert!(JOB_POINTS.contains(&point), "unknown kill point {point}");
    armed_point().is_some_and(|armed| {
        let job = state.jobs.get(&job_id);
        job.is_some_and(|job| armed == format!("{}:{point}", job.kind()))
    })
}

/// Aborts the process if `point` is armed for the kind of the job `job_id`.
pub fn in_job(point: &str, state: &State, job_id: JobId) {
    if armed_in_job(point, state, job_id) {
        die();
    }
}

/// Fails at startup on a kill point that does not exist.
pub fn check_env() -> Result<(), String> {
    match armed_point() {
        Some(point) if !known().iter().any(|known| known == point) => Err(format!(
            "{ENV}={point} is not a kill point; known: {}",
            known().join(", ")
        )),
        _ => Ok(()),
    }
}
