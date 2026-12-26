//! The limit on the wait for an answer from Postgres (F8-J21).

use crate::StoreError;
use fc_domain::knobs;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;
use tokio::sync::oneshot;

/// `CLOCK_GAP`: a pass that takes longer ends the core at the next pass anyway,
/// so this limit ends no core that would go on without it.
pub const ANSWER_WITHIN: Duration = Duration::from_millis(knobs::CLOCK_GAP.0 as u64);

/// The answer to `call`, or [`StoreError::NoAnswer`] after `limit` on the real
/// clock, which a test that pauses the one of tokio leaves running.
pub async fn within<T>(
    limit: Duration,
    call: &str,
    answer: impl Future<Output = Result<T, StoreError>>,
) -> Result<T, StoreError> {
    // Dropped with the answer, which ends the wait of the thread.
    let (_answered, wait) = channel::<()>();
    let (tell, late) = oneshot::channel();
    // No task of tokio: a paused clock stands still for as long as one blocks.
    std::thread::spawn(move || {
        if wait.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            tell.send(()).ok();
        }
    });
    tokio::select! {
        biased;
        answer = answer => answer,
        Ok(()) = late => Err(StoreError::NoAnswer {
            call: call.to_owned(),
            secs: limit.as_secs(),
        }),
    }
}
