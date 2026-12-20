//! Host sessions and liveness (flow 5 §1.4, §3.3–3.6).

use super::{Batch, at, death};
use crate::event::EventBody;
use crate::knobs;
use crate::model::*;
use crate::payload::*;
use crate::state::{Host, State};

/// Answers a `Register`: a new session epoch and a disposition per running
/// attempt. The skeleton's policy is kill and relaunch: every attempt the
/// daemon reports running dies `core-restart`, not counted (§3.5, J78).
pub(crate) fn sessions(state: &State) -> Batch {
    let Some((host, running)) = state
        .hosts
        .values()
        .find_map(|h| h.pending_register.as_ref().map(|r| (h, r)))
    else {
        return Vec::new();
    };
    let mut out = vec![EventBody::HostSessionOpened(HostSessionOpened {
        host_id: host.host_id.clone(),
        session_epoch: host.session_epoch + 1,
        dispositions: running
            .iter()
            .map(|r| Disposition {
                at: r.at,
                action: DispositionAction::Kill,
            })
            .collect(),
    })];
    for (job, attempt) in state
        .live_attempts()
        .filter(|(_, a)| a.host_id == host.host_id)
    {
        if running.iter().any(|r| r.at == at(job, attempt)) {
            out.extend(death(
                state,
                job,
                attempt,
                Cause::CoreRestart,
                AttestedBy::Core,
                None,
            ));
        }
    }
    out
}

/// Refusal 2: an `Accept` or `Started` for an attempt that is not current,
/// or from a host it was not placed on, is answered with `Kill`.
pub(crate) fn strays(state: &State) -> Batch {
    state
        .strays
        .first()
        .map(|stray| {
            EventBody::AttemptKillOrdered(AttemptKillOrdered {
                at: stray.at,
                host_id: stray.host_id.clone(),
                reason: KillReason::Superseded,
            })
        })
        .into_iter()
        .collect()
}

fn spoke_within_lease(state: &State, host: &Host) -> bool {
    host.last_seen
        .is_some_and(|seen| state.now - seen < knobs::LEASE_TTL)
}

/// `suspect` after the lease with no message, `lost` after HOST_LOST_MIN,
/// `online` again when a suspect host speaks.
pub(crate) fn liveness(state: &State) -> Batch {
    for host in state.hosts.values() {
        let silence = state.silence(host);
        let event = |variant: fn(HostSilence) -> EventBody| {
            variant(HostSilence {
                host_id: host.host_id.clone(),
                silence_s: silence.as_secs(),
            })
        };
        match host.state {
            HostState::Online if silence >= knobs::LEASE_TTL => {
                return vec![event(EventBody::HostSuspect)];
            }
            // Only a message recovers a host: a core boot restarts the
            // silence count, and that alone is not a sign of life.
            HostState::Suspect if spoke_within_lease(state, host) => {
                return vec![event(EventBody::HostRecovered)];
            }
            HostState::Suspect if silence >= knobs::HOST_LOST => {
                // One transaction: the host, then each of its attempts (§3.6).
                let mut out = vec![event(EventBody::HostLost)];
                for (job, attempt) in state
                    .live_attempts()
                    .filter(|(_, a)| a.host_id == host.host_id)
                {
                    out.extend(death(
                        state,
                        job,
                        attempt,
                        Cause::HostLost,
                        AttestedBy::Core,
                        None,
                    ));
                }
                return out;
            }
            _ => {}
        }
    }
    Vec::new()
}
