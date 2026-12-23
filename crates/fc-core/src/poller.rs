//! The GitHub poller (flow 6 §6, F6-J8, F6-J9): one observation per repo per
//! poll, fast while a PR of the repo is landing or an attested head of one is
//! not seen yet (F6-J96), and slow otherwise or when the rate budget runs low.
//! Only what is news to the core is recorded; a poll with no news records one
//! `gh.poll`.

use crate::writer::{Writer, now};
use fc_domain::model::LandingState;
use fc_domain::payload::{GhPoll, GhRateLimited, PrObserved, RulesObserved};
use fc_domain::state::{AutoMerge, BranchRun, LandingRecord, Repo, State};
use fc_domain::{Actor, EventBody, PrRef, RepoName, Timestamp};
use fc_github::{GitHub, GitHubError, RepoSnapshot};
use fc_store::NewEvent;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// Under this share of the hourly budget the cadence drops to slow.
const LOW_BUDGET: u32 = 1_000;

pub struct Cadence {
    pub fast: Duration,
    pub slow: Duration,
}

pub async fn run<G: GitHub>(gh: Arc<G>, writer: Writer, cadence: Cadence) {
    let mut watch = writer.watch();
    let mut due: HashMap<RepoName, Instant> = HashMap::new();
    // Repos whose last poll left nothing to read fast. The first landing of
    // such a repo, and a new head that an attempt attested, is polled at once
    // and not when the slow wait ends.
    let mut idle: HashSet<RepoName> = HashSet::new();
    loop {
        let state = watch.borrow_and_update().clone();
        for (repo, record) in &state.repos {
            let waiting = due.get(repo).is_some_and(|at| Instant::now() < *at);
            let woken = idle.contains(repo) && reads_fast(&state, repo);
            if waiting && !woken {
                continue;
            }
            let wait = poll(&*gh, &writer, &state, repo, record, &cadence).await;
            due.insert(repo.clone(), Instant::now() + wait);
            if reads_fast(&writer.state(), repo) {
                idle.remove(repo);
            } else {
                idle.insert(repo.clone());
            }
        }
        let wake = due
            .values()
            .min()
            .copied()
            .unwrap_or_else(|| Instant::now() + cadence.slow);
        tokio::select! {
            // A new repo and an idle repo with something to read fast are
            // polled at once; other changes wait for the cadence.
            changed = watch.changed() => if changed.is_err() { return },
            () = tokio::time::sleep_until(wake) => {}
        }
    }
} // the writer stopped

fn reads_fast(state: &State, repo: &RepoName) -> bool {
    let mut landings = state.landings.iter().filter(|l| l.pr.repo == *repo);
    landings.any(|l| match l.state {
        LandingState::Open | LandingState::Green | LandingState::Armed | LandingState::Queued => {
            true
        }
        LandingState::Red
        | LandingState::Conflict
        | LandingState::QueueFailed
        | LandingState::Refused => state.awaits_head(l, now()),
        LandingState::Merged | LandingState::Closed => false,
    })
}

/// Polls one repo and records what changed. Returns the wait until its next poll.
async fn poll<G: GitHub>(
    gh: &G,
    writer: &Writer,
    state: &State,
    repo: &RepoName,
    record: &Repo,
    cadence: &Cadence,
) -> Duration {
    let branch = record.integration_branch.clone();
    let tracked: Vec<u64> = state
        .landings
        .iter()
        .filter(|l| l.pr.repo == *repo)
        .filter(|l| !matches!(l.state, LandingState::Merged | LandingState::Closed))
        .map(|l| l.pr.number)
        .collect();
    let asked_at = now();
    let snapshot = match gh.observe(repo, &branch, &tracked).await {
        Ok(snapshot) => snapshot,
        Err(GitHubError::RateLimited {
            status,
            retry_after_s,
            until,
        }) => {
            let limited = EventBody::GhRateLimited(GhRateLimited {
                repo: repo.clone(),
                status: u32::from(status),
                retry_after_s,
                until,
            });
            // submit fails only when the writer stopped, which ends the process.
            writer
                .submit(NewEvent::new(Actor::Core, limited))
                .await
                .ok();
            let ms = u64::try_from(until.0 - now().0).unwrap_or(0);
            return Duration::from_millis(ms).max(cadence.fast);
        }
        Err(error) => {
            crate::diag(format_args!("polling {repo}: {error}"));
            return cadence.fast;
        }
    };
    for (pr, reason) in &snapshot.unlisted {
        crate::diag(format_args!("the changed files of {repo}#{pr}: {reason}"));
    }
    let changes = changes(state, record, &snapshot, asked_at);
    let quiet = changes.is_empty();
    for change in changes {
        // submit fails only when the writer stopped, which ends the process.
        writer.submit(NewEvent::new(Actor::Core, change)).await.ok();
    }
    if quiet {
        let poll = EventBody::GhPoll(GhPoll {
            repo: repo.clone(),
            polled_at: now(),
            rate_remaining: snapshot.rate_remaining,
        });
        // submit fails only when the writer stopped, which ends the process.
        writer.submit(NewEvent::new(Actor::Core, poll)).await.ok();
    }
    let state = writer.state();
    if reads_fast(&state, repo) && snapshot.rate_remaining >= LOW_BUDGET {
        cadence.fast
    } else {
        cadence.slow
    }
}

/// The observations that are news to the core (F6-J9): first other required
/// checks of the rules in force, then a PR the core tracks, read or not, and
/// the newest run per workflow on the integration branch. `state` must be
/// older than the snapshot, so that the snapshot is the later word wherever
/// the two differ. `asked_at` is when GitHub was asked for it.
fn changes(
    state: &State,
    record: &Repo,
    snapshot: &RepoSnapshot,
    asked_at: Timestamp,
) -> Vec<EventBody> {
    let mut out = Vec::new();
    // Before the settings are read back there is nothing to compare with
    // (F6-J18). GitHub promises no order of the rules.
    let seen: HashSet<&String> = snapshot.required_checks.iter().collect();
    if let Some(held) = &record.settings
        && held.in_force().collect::<HashSet<_>>() != seen
    {
        out.push(EventBody::GhRulesObserved(RulesObserved {
            repo: record.repo.clone(),
            required_checks: snapshot.required_checks.clone(),
        }));
        // The core takes its arms back at once. An observation of this poll,
        // asked before that, would show the auto-merge that the core just
        // turned off as somebody else's (F6-J64).
        if held.gains_review(&snapshot.required_checks) {
            return out;
        }
    }
    for seen in &snapshot.prs {
        let Some(record) = state.landing(&seen.pr_ref()) else {
            continue;
        };
        let same = record.observation.as_ref().is_some_and(|last| {
            *last
                == PrObserved {
                    observed_at: last.observed_at,
                    ..seen.clone()
                }
        });
        // The core's own read-backs move what it believes of auto-merge with
        // no observation: after `lander.disarmed` it holds auto-merge off,
        // whatever the last observation said. GitHub can leave that belief
        // with an answer equal to the last recorded one, when someone turns
        // auto-merge on again before the next poll.
        let believed_on = record.auto_merge != AutoMerge::Off;
        // A PR that reads again is recorded even when nothing else changed:
        // the observation is what ends its `pr-unreadable` alert (F6-J17). So
        // is an entry that only an answer from before the last disarm showed:
        // that answer does not count for the queue (F6-J93).
        let news = !same
            || seen.auto_merge != believed_on
            || record.unreadable.is_some()
            || record.awaits_answer(asked_at)
            || (seen.queue_entry.is_some() && !record.was_queued)
            || state.review_unconfirmed(&record.pr);
        if news {
            out.push(EventBody::GhPrObserved(PrObserved {
                observed_at: asked_at,
                ..seen.clone()
            }));
        }
    }
    for failed in &snapshot.unreadable {
        let pr = PrRef {
            repo: failed.repo.clone(),
            number: failed.pr,
        };
        // The first reason stands until the PR reads again. GitHub's message
        // may differ from poll to poll, and each new one would end the alert
        // and raise it again.
        let readable = |record: &LandingRecord| record.unreadable.is_none();
        if state.landing(&pr).is_some_and(readable) {
            out.push(EventBody::GhPrUnreadable(failed.clone()));
        }
    }
    let known = &record.branch_runs;
    for run in &snapshot.branch_runs {
        let recorded = BranchRun {
            head_sha: run.head_sha.clone(),
            conclusion: run.conclusion,
            run_id: run.run_id,
        };
        if known.get(&run.workflow) != Some(&recorded) {
            out.push(EventBody::GhBranchRunObserved(run.clone()));
        }
    }
    out
}
