//! The effect runner: drives every GitHub intent in the outbox (repo
//! settings, token mint and revoke, PR open, arm) and records each outcome
//! as a read-back input. Every effect reads first and writes only when the
//! read shows the write did not happen (flow 6 §2 step 5), so re-driving
//! the outbox after a restart is safe (J88 step 3).

use crate::kill;
use crate::writer::Writer;
use fc_domain::payload::{
    LanderArm, LanderDisarm, PrObserved, PrReadBack, RepoSettingsApplied, TokenMinted, TokenRevoked,
};
use fc_domain::result::parse_worker_result;
use fc_domain::state::State;
use fc_domain::{Actor, EventBody, Intent, PrRef, TaskId, Timestamp};
use fc_github::{GitHub, GitHubError, NewPr};
use fc_store::NewEvent;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long a failed intent waits before its next try: `first`, doubling
/// to `max`.
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(1),
            max: Duration::from_secs(300),
        }
    }
}

/// A failed intent that waits for its next try.
struct Waiting {
    until: Instant,
    wait: Duration,
    /// For an arm or a disarm that failed because GitHub could not read its
    /// PR: the PR, and the time of the observation the core then held of it.
    /// A newer one says the PR reads again, and ends the wait (F6-J20).
    unread: Option<(PrRef, Option<Timestamp>)>,
}

/// The PR an arm or a disarm is about.
fn landing_pr(intent: &Intent) -> Option<&PrRef> {
    match intent {
        Intent::Arm { pr, .. } | Intent::Disarm { pr, .. } => Some(pr),
        Intent::ApplyRepoSettings { .. }
        | Intent::MintToken { .. }
        | Intent::RevokeToken { .. }
        | Intent::OpenPr { .. }
        | Intent::Assign { .. }
        | Intent::Kill { .. }
        | Intent::Cleanup { .. } => None,
    }
}

/// When the core last recorded an observation of `pr`.
fn observed_at(state: &State, pr: &PrRef) -> Option<Timestamp> {
    let seen = state.landing(pr)?.observation.as_ref()?;
    Some(seen.observed_at)
}

/// The outbox entries this runner owns; Assign, Kill and Cleanup travel on
/// the host's stream instead.
fn is_github(intent: &Intent) -> bool {
    matches!(
        intent,
        Intent::ApplyRepoSettings { .. }
            | Intent::MintToken { .. }
            | Intent::RevokeToken { .. }
            | Intent::OpenPr { .. }
            | Intent::Arm { .. }
            | Intent::Disarm { .. }
    )
}

pub async fn run<G: GitHub>(
    gh: Arc<G>,
    writer: Writer,
    required_checks: Vec<String>,
    backoff: Backoff,
) {
    let mut watch = writer.watch();
    let mut retry: HashMap<String, Waiting> = HashMap::new();
    loop {
        let state = watch.borrow_and_update().clone();
        let now = Instant::now();
        let next = state.outbox().into_iter().filter(is_github).find(|intent| {
            retry.get(&format!("{intent:?}")).is_none_or(|waiting| {
                let reads_again =
                    |(pr, seen): &(PrRef, Option<Timestamp>)| observed_at(&state, pr) != *seen;
                waiting.until <= now || waiting.unread.as_ref().is_some_and(reads_again)
            })
        });
        if let Some(intent) = next {
            let id = format!("{intent:?}");
            let pr = landing_pr(&intent).cloned();
            match execute(&*gh, &state, intent, &required_checks).await {
                Ok(read_back) => {
                    retry.remove(&id);
                    // submit fails only when the writer stopped, which ends the process.
                    writer
                        .submit(NewEvent::new(Actor::Core, read_back))
                        .await
                        .ok();
                }
                Err(error) => {
                    crate::diag(format_args!("effect {id} failed: {error}"));
                    let wait = retry
                        .get(&id)
                        .map_or(backoff.first, |last| (last.wait * 2).min(backoff.max));
                    let wait = match &error {
                        GitHubError::RateLimited { until, .. } => {
                            let ms = u64::try_from(until.0 - crate::writer::now().0).unwrap_or(0);
                            wait.max(Duration::from_millis(ms))
                        }
                        GitHubError::Api { .. }
                        | GitHubError::PrUnreadable { .. }
                        | GitHubError::Transport(_)
                        | GitHubError::Unsupported(_)
                        | GitHubError::Fake(_) => wait,
                    };
                    // The runner's own read is no observation: only the
                    // poller records one. So the wait ends early when the
                    // poller reads the PR again, and never on this failure.
                    let unread = pr
                        .filter(|_| matches!(error, GitHubError::PrUnreadable { .. }))
                        .map(|pr| {
                            let seen = observed_at(&state, &pr);
                            (pr, seen)
                        });
                    let until = Instant::now() + wait;
                    retry.insert(
                        id,
                        Waiting {
                            until,
                            wait,
                            unread,
                        },
                    );
                }
            }
            continue;
        }
        let wake = retry
            .values()
            .map(|waiting| waiting.until)
            .min()
            .unwrap_or_else(|| Instant::now() + backoff.max);
        tokio::select! {
            changed = watch.changed() => if changed.is_err() { return },
            () = tokio::time::sleep_until(wake) => {}
        }
        retry.retain(|id, _| state.outbox().iter().any(|i| format!("{i:?}") == *id));
    }
} // the writer stopped

/// One intent, read first; returns the read-back to record.
async fn execute<G: GitHub>(
    gh: &G,
    state: &State,
    intent: Intent,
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
        Intent::OpenPr {
            task_id,
            repo,
            branch,
            ..
        } => {
            kill::at("pr-before-create");
            let (title, body) = pr_text(state, task_id);
            let read_back = |handle: fc_github::PrHandle| PrReadBack {
                task_id,
                repo: repo.clone(),
                number: handle.number,
                head_sha: handle.head_sha,
            };
            // The lookup finds a PR a crashed run created (F6-J3).
            if let Some(open) = gh.find_open_pr(&repo, &branch).await? {
                let updated = gh.update_pr(&repo, open.number, &title, &body).await?;
                return Ok(EventBody::PrUpdated(read_back(updated)));
            }
            let new = NewPr {
                repo: repo.clone(),
                head: branch,
                base: integration_branch(state, &repo),
                title,
                body,
            };
            let created = gh.create_pr(&new).await?;
            kill::at("pr-after-create");
            Ok(EventBody::PrOpened(read_back(created)))
        }
        Intent::Arm { pr, head_sha } => {
            if !armed_on_github(gh, state, &pr, &head_sha).await? {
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
            // The queue may hold the head already: auto-merge puts a green
            // head there with no further call.
            let seen = read_pr(gh, state, &pr).await?;
            if seen.queue_entry.is_some() {
                gh.dequeue(&pr).await?;
            }
            if seen.auto_merge {
                gh.disable_auto_merge(&pr).await?;
            }
            Ok(EventBody::LanderDisarmed(LanderDisarm {
                pr,
                head_sha,
                reason,
            }))
        }
        Intent::Assign { .. } | Intent::Kill { .. } | Intent::Cleanup { .. } => {
            unreachable!("filtered by is_github")
        }
    }
}

/// Whether GitHub already has auto-merge on for this head, or is past it.
async fn armed_on_github<G: GitHub>(
    gh: &G,
    state: &State,
    pr: &PrRef,
    head_sha: &str,
) -> Result<bool, GitHubError> {
    let seen = read_pr(gh, state, pr).await?;
    Ok(seen.head_sha == head_sha
        && (seen.auto_merge || seen.queue_entry.is_some() || seen.merge_commit_sha.is_some()))
}

/// The PR as GitHub has it now. A PR GitHub cannot read is an error, so the
/// intent stays in the outbox and is tried again: an effect records only
/// what it read or did, and an unread PR may still have auto-merge on.
async fn read_pr<G: GitHub>(gh: &G, state: &State, pr: &PrRef) -> Result<PrObserved, GitHubError> {
    let branch = integration_branch(state, &pr.repo);
    let snapshot = gh.observe(&pr.repo, &branch, &[pr.number]).await?;
    snapshot.tracked(pr)
}

fn integration_branch(state: &State, repo: &fc_domain::RepoName) -> String {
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
