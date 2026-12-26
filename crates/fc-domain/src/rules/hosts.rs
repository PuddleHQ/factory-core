//! Host sessions and liveness (flow 5 §1.4, §3.3–3.6).

use super::{Batch, at, death, release};
use crate::event::EventBody;
use crate::knobs;
use crate::model::{
    AttestedBy, Cause, Disposition, DispositionAction, HostState, KillReason, ReleaseCause,
};
use crate::payload::{AttemptKillOrdered, HostSessionOpened, HostSilence};
use crate::state::{AttemptState, FinishedClaim, Host, State};

/// Answers a `Register`: a new session epoch and a disposition per running
/// attempt. The skeleton's policy is kill and relaunch: every attempt the
/// daemon reports running dies `core-restart`, not counted (§3.5, J78).
///
/// An `accepted` or `running` attempt the daemon does not report has no
/// process left to end it, so it dies the same way. Only an `assigned`
/// attempt stays: its `Assign` is sent again (§2.2).
///
/// J106: an attempt the daemon reports finished ended on its own, and its
/// `Result` or `Death` comes with the spool replay. It stays until then.
///
/// An attempt whose `Result` or `Death` is recorded already has its end: the
/// rule that applies or classifies it decides, and until then (a death that
/// waits for the usage-feed check, §7.2) nothing here ends it uncounted.
///
/// An `assigned` attempt goes to this daemon again, unless the daemon cannot
/// place its kind (F5-J44): an older core placed it, or the daemon was
/// replaced by an older one. Its prompt would name files that nobody writes.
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
        .filter(|(_, a)| a.host_id == host.host_id && !a.end_received())
    {
        let at = at(job, attempt);
        if host.finished_claim(at) == Some(FinishedClaim::Awaited) {
            continue;
        }
        let reported = running.iter().any(|r| r.at == at);
        let registration = host.registration.as_ref();
        let is_placed = registration.is_some_and(|r| r.places(job.kind().checkout()));
        if reported || attempt.state != AttemptState::Assigned || !is_placed {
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
    // F5-J55: a daemon that does not report the run of an unanswered kill
    // has no such run, so the reservation is released. One that reports it
    // got its KILL above, and the reservation waits for the answer.
    for (job, attempt, _) in state
        .unanswered()
        .filter(|(_, a, _)| a.host_id == host.host_id)
    {
        if !running.iter().any(|r| r.at == at(job, attempt)) {
            out.extend(release(job, attempt, ReleaseCause::Dead));
        }
    }
    out
}

/// An `Accept` under a daemon boot other than the host's registered one is a
/// replay from the spool of a daemon that is gone (§3.2). Its successor did
/// not report the attempt running and never spawns a pair it holds (§2.3),
/// so the attempt would stay `accepted` for ever: it dies `core-restart`.
///
/// J106: unless the successor reports that the attempt ran to its end.
pub(crate) fn orphans(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let Some(host) = state.hosts.get(&attempt.host_id) else {
            continue;
        };
        let (Some(accepted_by), Some(registered)) = (&attempt.accepted_boot_id, &host.registration)
        else {
            continue;
        };
        let awaited = host.finished_claim(at(job, attempt)) == Some(FinishedClaim::Awaited);
        if *accepted_by != registered.boot_id && !awaited && !attempt.end_received() {
            return death(
                state,
                job,
                attempt,
                Cause::CoreRestart,
                AttestedBy::Core,
                None,
            );
        }
    }
    Vec::new()
}

/// J106: the daemon reported the attempt finished, and the spool is acked
/// past the seq it named with no `Result` or `Death` for the attempt.
/// Nothing is left to end it, so it dies `core-restart`.
pub(crate) fn undelivered(state: &State) -> Batch {
    for (job, attempt) in state.live_attempts() {
        let claim = state
            .hosts
            .get(&attempt.host_id)
            .and_then(|host| host.finished_claim(at(job, attempt)));
        if claim == Some(FinishedClaim::Overdue) && !attempt.end_received() {
            return death(
                state,
                job,
                attempt,
                Cause::CoreRestart,
                AttestedBy::Core,
                None,
            );
        }
    }
    Vec::new()
}

/// Refusal 2: an `Accept` or `Started` for an attempt that is not current,
/// or from a host it was not placed on, is answered with `Kill`. The outbox
/// owes the `Kill` until the daemon answers it (F5-J47).
pub(crate) fn strays(state: &State) -> Batch {
    state
        .strays
        .iter()
        .find(|stray| !stray.ordered)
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

/// The deaths of the attempts of `host` with no recorded end.
fn lost_with(state: &State, host: &Host) -> Batch {
    let on_it = state
        .live_attempts()
        .filter(|(_, a)| a.host_id == host.host_id && !a.end_received());
    let (cause, by) = (Cause::HostLost, AttestedBy::Core);
    on_it
        .flat_map(|(job, attempt)| death(state, job, attempt, cause, by, None))
        .collect()
}

/// `suspect` after the lease with no message, `lost` after `HOST_LOST_MIN`,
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
                // One transaction: the host, then each of its attempts with
                // no recorded end (§3.6).
                let mut out = vec![event(EventBody::HostLost)];
                out.extend(lost_with(state, host));
                return out;
            }
            // `core host revoke` changed the state already.
            HostState::Revoked => {
                let out = lost_with(state, host);
                if !out.is_empty() {
                    return out;
                }
            }
            HostState::Enrolled | HostState::Online | HostState::Suspect | HostState::Lost => {}
        }
    }
    Vec::new()
}
