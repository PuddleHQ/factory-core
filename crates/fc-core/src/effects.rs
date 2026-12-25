//! The effect runner: drives every GitHub intent in the outbox (repo
//! settings, token mint and revoke, the read of a branch, PR open and close,
//! arm, disarm, `review` status) and records each outcome as a read-back
//! input. Every effect reads first and writes only when the read shows the
//! write did not happen (flow 6 §2 step 5), so re-driving the outbox after a
//! restart is safe (J88 step 3).

use crate::kill;
use crate::stops::utc;
use crate::writer::Writer;
use fc_domain::model::{Effect, LandingState};
use fc_domain::payload::{
    BranchRead, EffectFailed, EntryAtDisarm, LanderArm, LanderDisarm, LanderDisarmed, PrClose,
    PrClosed, PrReadBack, RepoSettingsApplied, ReviewStatus, TokenMinted, TokenRevoked,
};
use fc_domain::result::parse_worker_result;
use fc_domain::state::{Close, FailingEffect, State};
use fc_domain::{Actor, AttemptRef, EventBody, Intent, PrRef, RepoName, TaskId};
use fc_github::{ArmState, ClosedPr, GitHub, GitHubError, NewPr};
use fc_store::NewEvent;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(300);
/// A disarm is what keeps GitHub from merging a head nobody attested, so it
/// never waits as long as another effect: once GitHub answers again, the
/// disarm is at most this far away (F6-J20).
const MAX_DISARM_RETRY: Duration = Duration::from_secs(30);

/// The read of a commit's statuses can take ten calls. A disarm that comes up
/// waits for them, so they end in the time that one call may take (F6-J45).
const MAX_STATUS_READ: Duration = Duration::from_secs(30);

/// What the runner remembers of an effect whose last try failed.
struct Failing {
    next: Instant,
    wait: Duration,
    since: Instant,
    /// How many of the last tries in a row GitHub refused.
    refusals: u32,
}

/// Runs the outbox entries that are effects on GitHub. Assign, Kill and
/// Cleanup travel on the host's stream instead.
pub async fn run<G: GitHub>(gh: Arc<G>, writer: Writer, required_checks: Vec<String>) {
    let mut watch = writer.watch();
    // A failed effect waits before its next try, doubling to its cap.
    let mut failing: HashMap<Effect, Failing> = HashMap::new();
    // What the tries of a disarm did so far. An earlier core can have begun one that
    // is owed now.
    let mut entries: HashMap<Effect, EntryAtDisarm> = owed(&watch.borrow())
        .map(|(effect, _)| (effect, EntryAtDisarm::NotKnown))
        .collect();
    // A disarm failed, and no other effect has had its turn since.
    let mut others_turn = false;
    loop {
        let state = watch.borrow_and_update().clone();
        let now = Instant::now();
        let owed: Vec<(Effect, Intent)> = owed(&state).collect();
        entries.retain(|effect, _| owed.iter().any(|(owed, _)| owed == effect));
        failing.retain(|effect, _| owed.iter().any(|(owed, _)| owed == effect));
        // The runner makes one call at a time, and a disarm is what stops a
        // merge: a due disarm goes before every other due effect (F6-J20).
        let (mut disarms, mut others): (Vec<_>, Vec<_>) = owed
            .into_iter()
            .filter(|(effect, _)| failing.get(effect).is_none_or(|f| f.next <= now))
            .partition(|(effect, _)| effect.is_disarm());
        // Of each kind, one that was never tried comes first, then the one
        // that has been due the longest, so that none starves another.
        let due_since = |(effect, _): &(Effect, Intent)| failing.get(effect).map(|f| f.next);
        disarms.sort_by_key(due_since);
        others.sort_by_key(due_since);
        let disarm = disarms.into_iter().next();
        let other = others.into_iter().next();
        // Disarms that fail slowly would otherwise take every turn: after a
        // failed disarm, one other effect goes before a disarm that failed
        // before.
        let yields = others_turn && disarm.as_ref().is_some_and(|d| due_since(d).is_some());
        let next = if yields {
            other.or(disarm)
        } else {
            disarm.or(other)
        };
        if let Some((effect, intent)) = next {
            let entry = entries
                .entry(effect.clone())
                .or_insert(EntryAtDisarm::NotThere);
            let done = execute(&*gh, &state, intent, entry, &required_checks).await;
            others_turn = effect.is_disarm() && (others_turn || done.is_err());
            match done {
                Ok(read_back) => {
                    failing.remove(&effect);
                    entries.remove(&effect);
                    // submit fails only when the writer stopped, which ends the process.
                    writer
                        .submit(NewEvent::new(Actor::Core, read_back))
                        .await
                        .ok();
                }
                Err(error) => {
                    crate::diag(format_args!("effect {effect:?} failed: {error}"));
                    let failed = failed_again(&state, failing.get(&effect), &effect, &error);
                    let event = EffectFailed {
                        effect: effect.clone(),
                        refusals: failed.refusals,
                        failing_s: u32::try_from(failed.since.elapsed().as_secs())
                            .unwrap_or(u32::MAX),
                        reason: error.event_text(),
                    };
                    failing.insert(effect, failed);
                    if worth_recording(&state, &event) {
                        writer
                            .submit(NewEvent::new(Actor::Core, EventBody::EffectFailed(event)))
                            .await
                            .ok();
                    }
                }
            }
            continue;
        }
        let wake = failing
            .values()
            .map(|f| f.next)
            .min()
            .unwrap_or_else(|| now + MAX_RETRY);
        tokio::select! {
            changed = watch.changed() => if changed.is_err() { return },
            () = tokio::time::sleep_until(wake) => {}
        }
    }
} // the writer stopped

fn owed(state: &State) -> impl Iterator<Item = (Effect, Intent)> + use<> {
    let intents = state.outbox().into_iter();
    intents.filter_map(|intent| Some((intent.effect()?, intent)))
}

fn failed_again(
    state: &State,
    before: Option<&Failing>,
    effect: &Effect,
    error: &GitHubError,
) -> Failing {
    let now = Instant::now();
    // The time to the alert goes on where an earlier core stopped, or a core
    // that restarts often would never raise it.
    let since = before.map(|f| f.since).or_else(|| {
        let earlier = state.failing(effect)?.failing_s;
        now.checked_sub(Duration::from_secs(earlier.into()))
    });
    let cap = if effect.is_disarm() {
        MAX_DISARM_RETRY
    } else {
        MAX_RETRY
    };
    let mut wait = before.map_or(FIRST_RETRY, |f| (f.wait * 2).min(cap));
    if let GitHubError::RateLimited { until, .. } = error {
        let ms = u64::try_from(until.0 - crate::writer::now().0).unwrap_or(0);
        wait = wait.max(Duration::from_millis(ms));
    }
    let refusals = before.map_or(0, |f| f.refusals);
    Failing {
        next: now + wait,
        wait,
        since: since.unwrap_or(now),
        refusals: if error.is_refusal() { refusals + 1 } else { 0 },
    }
}

/// Once the alert stands, only a refusal that can still give the effect up
/// says anything new. A disarm is tried every 30 s for as long as it fails,
/// and the log does not grow with it.
fn worth_recording(state: &State, event: &EffectFailed) -> bool {
    let alerted = state
        .failing(&event.effect)
        .is_some_and(FailingEffect::is_lasting);
    !alerted || (event.refusals > 0 && !event.effect.is_disarm())
}

/// One intent, read first; returns the read-back to record.
async fn execute<G: GitHub>(
    gh: &G,
    state: &State,
    intent: Intent,
    entry: &mut EntryAtDisarm,
    required_checks: &[String],
) -> Result<EventBody, GitHubError> {
    match intent {
        Intent::ApplyRepoSettings { repo } => {
            let branch = integration_branch(state, &repo);
            let applied = gh.apply_settings(&repo, &branch, required_checks).await?;
            Ok(EventBody::RepoSettingsApplied(RepoSettingsApplied {
                repo,
                ruleset: applied.ruleset,
                required_checks: applied.required_checks,
                auto_delete_branches: applied.auto_delete_branches,
                merge_queue: applied.merge_queue,
            }))
        }
        Intent::MintToken {
            at,
            repo,
            permissions,
        } => {
            let minted = gh.mint_token(&repo, &permissions).await?;
            Ok(EventBody::TokenMinted(TokenMinted {
                at,
                repo,
                permissions: minted.permissions,
                expires_at: minted.expires_at,
                fingerprint: minted.token.fingerprint(),
            }))
        }
        Intent::RevokeToken { at, fingerprint } => {
            let outcome = gh.revoke_token(&fingerprint).await?;
            Ok(EventBody::TokenRevoked(TokenRevoked {
                at,
                fingerprint,
                outcome,
            }))
        }
        Intent::ReadBranch {
            at, repo, branch, ..
        } => read_branch(gh, state, at, repo, branch).await,
        Intent::OpenPr {
            task_id,
            repo,
            branch,
            ..
        } => open_pr(gh, state, task_id, repo, branch).await,
        Intent::Arm { pr, head_sha } => {
            if !armed_on_github(gh, &pr, &head_sha).await? {
                // The core takes over an entry that GitHub showed. If it is gone by
                // now, a person can have taken it out (F6-J184). The next poll says it.
                let record = state.landing(&pr);
                if record.is_some_and(|record| record.state == LandingState::Queued) {
                    return Err(GitHubError::Api {
                        status: 200,
                        message: "the entry in the merge queue is gone".into(),
                    });
                }
                gh.enable_auto_merge(&pr, &head_sha).await?;
                kill::at("arm-after-enable");
            }
            Ok(EventBody::LanderArmed(LanderArm { pr, head_sha }))
        }
        Intent::Disarm {
            pr,
            head_sha,
            reason,
        } => {
            disarm(gh, &pr, entry).await?;
            Ok(EventBody::LanderDisarmed(LanderDisarmed {
                disarm: LanderDisarm {
                    pr,
                    head_sha,
                    reason,
                },
                entry: *entry,
            }))
        }
        Intent::ClosePr(asked) => close(gh, state, asked).await,
        Intent::PostStatus {
            status,
            description,
        } => {
            post_status(gh, &status, &description).await?;
            Ok(EventBody::ReviewStatusPosted(status))
        }
        Intent::Assign { .. }
        | Intent::Kill { .. }
        | Intent::Checkpoint { .. }
        | Intent::Cleanup { .. } => {
            unreachable!("an intent with no effect on GitHub")
        }
    }
}

/// Whether the integration branch lacks what a pull request of the task brought
/// to another branch (F6-J186). It has that work with the merge commit, or with
/// the head that was merged.
async fn lacks_merged<G: GitHub>(
    gh: &G,
    state: &State,
    at: AttemptRef,
    repo: &RepoName,
    base: &str,
) -> Result<bool, GitHubError> {
    let job = state.jobs.get(&at.job_id);
    let task = job.and_then(|job| state.task_of(job));
    for record in task
        .into_iter()
        .flat_map(|task| state.merged_elsewhere(task))
    {
        let seen = record.observation.as_ref();
        let merge = seen.and_then(|seen| seen.merge_commit_sha.as_deref());
        let mut has_it = false;
        for sha in merge.into_iter().chain([record.head_sha.as_str()]) {
            has_it = has_it || gh.has_commit(repo, base, sha).await?;
        }
        if !has_it {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn read_branch<G: GitHub>(
    gh: &G,
    state: &State,
    at: AttemptRef,
    repo: RepoName,
    branch: String,
) -> Result<EventBody, GitHubError> {
    let base = integration_branch(state, &repo);
    let head = gh.branch_head(&repo, &branch, &base).await?;
    let has_unmerged = head.as_ref().is_some_and(|head| head.unmerged);
    let lacks_merged = !has_unmerged && lacks_merged(gh, state, at, &repo, &base).await?;
    Ok(EventBody::BranchRead(BranchRead {
        lacks_merged,
        at,
        repo,
        branch,
        head,
    }))
}

/// While auto-merge is on, GitHub can put the head in the queue at any moment.
/// So auto-merge goes off first, and the read after that says whether there is
/// an entry to take out (F6-J80). A merged PR can show auto-merge on for good,
/// and nothing is left there to turn off.
async fn disarm<G: GitHub>(
    gh: &G,
    pr: &PrRef,
    entry: &mut EntryAtDisarm,
) -> Result<(), GitHubError> {
    let seen = gh.arm_state(pr).await?;
    disarm_seen(gh, pr, seen, entry).await
}

/// The disarm of a PR that was read as `seen` just now. `entry` keeps what it did,
/// also when it fails: a call without an answer can have taken the entry out.
async fn disarm_seen<G: GitHub>(
    gh: &G,
    pr: &PrRef,
    mut seen: ArmState,
    entry: &mut EntryAtDisarm,
) -> Result<(), GitHubError> {
    let mut off = Ok(());
    let had_entry = seen.queued;
    if seen.auto_merge && !seen.is_merged() {
        off = gh.disable_auto_merge(pr).await;
        seen = gh.arm_state(pr).await?;
        // The call, or a person, took it out.
        if had_entry && !seen.queued {
            *entry = EntryAtDisarm::NotKnown;
        }
    }
    if seen.queued {
        let out = gh.dequeue(pr).await;
        *entry = match &out {
            Ok(()) => EntryAtDisarm::TakenOut,
            Err(error) if error.is_refusal() => *entry,
            Err(_) => EntryAtDisarm::NotKnown,
        };
        out?;
    }
    // The read decides, not the answer to the call: the call has nothing to
    // turn off when the queue did it first, or when the PR merged.
    if seen.auto_merge && !seen.is_merged() {
        off?;
        // This read is older than the call, so it may miss an entry too.
        return Err(GitHubError::Api {
            status: 200,
            message: "auto-merge is still on after the call that turns it off".into(),
        });
    }
    Ok(())
}

/// Creates the PR of the task, or updates the one that its branch has.
async fn open_pr<G: GitHub>(
    gh: &G,
    state: &State,
    task_id: TaskId,
    repo: RepoName,
    branch: String,
) -> Result<EventBody, GitHubError> {
    kill::at("pr-before-create");
    let (title, body) = pr_text(state, task_id);
    let read_back = |handle: fc_github::PrHandle| PrReadBack {
        task_id,
        repo: repo.clone(),
        number: handle.number,
        head_sha: handle.head_sha,
    };
    let base = integration_branch(state, &repo);
    let linked = state.tasks.get(&task_id).into_iter().flat_map(|t| &t.prs);
    let linked: Vec<u64> = linked
        .filter(|pr| pr.repo == repo)
        .map(|pr| pr.number)
        .collect();
    // The lookup finds a PR a crashed run created (F6-J3).
    if let Some(open) = gh.find_open_pr(&repo, &branch, &base, &linked).await? {
        let updated = gh.update_pr(&repo, open.number, &title, &body).await?;
        return Ok(EventBody::PrUpdated(read_back(updated)));
    }
    let new = NewPr {
        repo: repo.clone(),
        head: branch,
        base,
        title,
        body,
    };
    let created = gh.create_pr(&new).await?;
    kill::at("pr-after-create");
    Ok(EventBody::PrOpened(read_back(created)))
}

/// Closes the PR of a row that ended (F6-J14). Nothing may merge it on the way,
/// so it is disarmed first, whoever armed it. The read after that finds a PR
/// that merged or that somebody closed, also after a restart, and GitHub's
/// answer to the close finds one that merged since (F6-J41). One that somebody
/// opened again after the request was closed in between, so the close is done,
/// and whoever opened it keeps it open, with its place in the queue (F6-J141).
async fn close<G: GitHub>(gh: &G, state: &State, asked: PrClose) -> Result<EventBody, GitHubError> {
    let pr = asked.pr_ref();
    let asked_for = state.landing(&pr).and_then(|record| record.close.as_ref());
    let is_reopened = |seen: &ArmState| {
        matches!(
            asked_for,
            Some(Close::Requested { at, .. }) if seen.reopened_at > Some(utc(*at))
        )
    };
    let mut seen = gh.arm_state(&pr).await?;
    if !is_reopened(&seen) {
        disarm_seen(gh, &pr, seen, &mut EntryAtDisarm::NotThere).await?;
        seen = gh.arm_state(&pr).await?;
    }
    let closed = if seen.closed || seen.is_merged() || is_reopened(&seen) {
        ClosedPr {
            head_sha: seen.head_sha,
            merge_commit: seen.merge_commit,
        }
    } else {
        kill::at("close-before");
        let closed = gh.close_pr(&pr).await?;
        kill::at("close-after");
        closed
    };
    Ok(EventBody::PrClosed(PrClosed {
        close: PrClose {
            head_sha: closed.head_sha,
            ..asked
        },
        merge_commit_sha: closed.merge_commit,
    }))
}

/// Posts the status unless the newest `review` status on the commit is
/// exactly it. The success of the post is the read-back: GitHub may keep an
/// earlier spelling of the context, and a new read would then never find
/// `review` (F6-J40).
async fn post_status<G: GitHub>(
    gh: &G,
    status: &ReviewStatus,
    description: &str,
) -> Result<(), GitHubError> {
    let seen = tokio::time::timeout(MAX_STATUS_READ, gh.review_status(&status.repo, &status.sha))
        .await
        .map_err(|_| GitHubError::Transport("the read of the statuses timed out".into()))??;
    if seen.is_some_and(|seen| seen.says(status.state, description)) {
        return Ok(());
    }
    let (before, after) = if status.sha == status.head_sha {
        ("status-before-post", "status-after-post")
    } else {
        ("queue-status-before-post", "queue-status-after-post")
    };
    kill::at(before);
    gh.post_status(&status.repo, &status.sha, status.state, description)
        .await?;
    kill::at(after);
    Ok(())
}

/// Whether GitHub already has auto-merge on for this head, or is past it. A
/// PR GitHub cannot read is an error here and in a disarm, so the intent stays
/// in the outbox and is tried again: an effect records only what it read or
/// did, and an unread PR may still have auto-merge on.
async fn armed_on_github<G: GitHub>(
    gh: &G,
    pr: &PrRef,
    head_sha: &str,
) -> Result<bool, GitHubError> {
    let seen = gh.arm_state(pr).await?;
    Ok(seen.head_sha == head_sha && (seen.auto_merge || seen.queued || seen.is_merged()))
}

fn integration_branch(state: &State, repo: &RepoName) -> String {
    state
        .repos
        .get(repo)
        .map(|r| r.integration_branch.clone())
        .unwrap_or_default()
}

/// Flow 6 §2 step 3: title `T-<id>: <name>`; the body from the result's
/// `pr` text, the brief's Verified list and the task id.
fn pr_text(state: &State, task_id: TaskId) -> (String, String) {
    let Some(task) = state.tasks.get(&task_id) else {
        return (task_id.to_string(), String::new());
    };
    let pr = state.current_attempt(task).and_then(|(_, attempt)| {
        let received = attempt.result.as_ref()?;
        parse_worker_result(&received.payload).ok()?.pr
    });
    let mut body = pr.map(|p| p.body_md).unwrap_or_default();
    let verified = serde_json::to_value(&task.brief)
        .ok()
        .and_then(|brief| brief.get("verified").cloned())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    if !verified.is_empty() {
        body.push_str("\n\n## Verified\n");
        for item in verified {
            let claim = item
                .get("claim")
                .and_then(|c| c.as_str())
                .unwrap_or_default();
            let command = item
                .get("command")
                .and_then(|c| c.as_str())
                .unwrap_or_default();
            body.extend(["\n- ", claim, " (`", command, "`)"]);
        }
    }
    (
        format!("{task_id}: {}", task.title),
        format!("{body}\n\nTask: {task_id}\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_after_the_alert_is_recorded_only_if_it_can_give_the_effect_up() {
        let settings = Effect::RepoSettings {
            repo: "acme/widgets".into(),
        };
        let disarm = Effect::Disarm {
            pr: PrRef {
                repo: "acme/widgets".into(),
                number: 1,
            },
        };
        let worth = |effect: &Effect, last_failing_s: Option<u32>, refusals| {
            let state = State {
                failing_effects: last_failing_s
                    .map(|failing_s| FailingEffect {
                        effect: effect.clone(),
                        refusals: 0,
                        failing_s,
                        reason: "GitHub answered 502".into(),
                        given_up: None,
                    })
                    .into_iter()
                    .collect(),
                ..State::default()
            };
            let event = EffectFailed {
                effect: effect.clone(),
                refusals,
                failing_s: 5_000,
                reason: "GitHub answered 502".into(),
            };
            worth_recording(&state, &event)
        };
        // An effect alerts at 900 s, and a disarm at 120 s (F6-J36, F6-J37).
        let of = |effect: &Effect, alerted_at: u32| {
            [None, Some(alerted_at - 1), Some(alerted_at)]
                .map(|last| [0, 1, 2].map(|refusals| worth(effect, last, refusals)))
        };

        assert_eq!(
            of(&settings, 900),
            [[true, true, true], [true, true, true], [false, true, true]]
        );
        assert_eq!(
            of(&disarm, 120),
            [
                [true, true, true],
                [true, true, true],
                [false, false, false]
            ]
        );
    }
}
