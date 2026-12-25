//! The GitHub poller (flow 6 §6, F6-J8, F6-J9): one observation per repo per
//! poll, fast while a PR of the repo is landing, an attested head of one is not
//! seen yet (F6-J96) or an arm just ended (F6-J102), and slow otherwise or when
//! the rate budget runs low. It is faster still for a minute after an arm ended
//! that no other one follows (F6-J113). Only what is news to the core is
//! recorded; a poll with no news records one `gh.poll`.

use crate::writer::{Writer, now};
use fc_domain::model::{LandingState, PrState};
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
    /// Between two reads while GitHub can still queue a head that the core
    /// just took out (F6-J113).
    pub late: Duration,
}

struct Read {
    asked: Instant,
    due: Instant,
    has_budget: bool,
}

pub async fn run<G: GitHub>(gh: Arc<G>, writer: Writer, cadence: Cadence) {
    let mut watch = writer.watch();
    let mut reads: HashMap<RepoName, Read> = HashMap::new();
    // Repos whose last poll left nothing to read fast. The first landing of
    // such a repo, and a new head that an attempt attested, is polled at once
    // and not when the slow wait ends.
    let mut idle: HashSet<RepoName> = HashSet::new();
    loop {
        let state = watch.borrow_and_update().clone();
        for (repo, record) in &state.repos {
            let waiting = reads
                .get(repo)
                .is_some_and(|read| Instant::now() < read.due);
            let woken = idle.contains(repo) && reads_fast(&state, repo);
            if waiting && !woken {
                continue;
            }
            let read = poll(&*gh, &writer, &state, repo, record, &cadence).await;
            reads.insert(repo.clone(), read);
            if reads_fast(&writer.state(), repo) {
                idle.remove(repo);
            } else {
                idle.insert(repo.clone());
            }
        }
        let state = writer.state();
        for (repo, read) in &mut reads {
            if read.has_budget && state.expects_a_late_entry(repo, now()) {
                read.due = read.due.min(read.asked + cadence.late);
            }
        }
        let wake = reads
            .values()
            .map(|read| read.due)
            .min()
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
        | LandingState::Refused => l.arm_ended.is_some() || state.awaits_head(l, now()),
        LandingState::Merged | LandingState::Closed => false,
    })
}

/// Polls one repo and records what changed.
async fn poll<G: GitHub>(
    gh: &G,
    writer: &Writer,
    state: &State,
    repo: &RepoName,
    record: &Repo,
    cadence: &Cadence,
) -> Read {
    let asked = Instant::now();
    let read = |wait, has_budget| Read {
        asked,
        due: Instant::now() + wait,
        has_budget,
    };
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
            return read(Duration::from_millis(ms).max(cadence.fast), true);
        }
        Err(error) => {
            crate::diag(format_args!("polling {repo}: {error}"));
            return read(cadence.fast, true);
        }
    };
    for (pr, reason) in &snapshot.unlisted {
        crate::diag(format_args!("the changed files of {repo}#{pr}: {reason}"));
    }
    for change in changes(state, record, &snapshot, asked_at) {
        // submit fails only when the writer stopped, which ends the process.
        writer.submit(NewEvent::new(Actor::Core, change)).await.ok();
    }
    let has_budget = snapshot.rate_remaining >= LOW_BUDGET;
    let wait = if has_budget && reads_fast(&writer.state(), repo) {
        cadence.fast
    } else {
        cadence.slow
    };
    read(wait, has_budget)
}

/// The observations that are news to the core (F6-J9): first other required
/// checks of the rules in force, then a PR the core tracks that merged, the
/// newest run per workflow on the integration branch, and every other PR the
/// core tracks, read or not. What follows a merge waits for a run on that branch
/// that is newer (F6-J165). A red PR gets no repair while the branch is red
/// itself (F6-J172). `gh.poll` stands for a poll without news. `state` must be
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
    let news_of = |seen: &PrObserved| {
        let record = state.landing(&seen.pr_ref())?;
        let last = record.observation.as_ref();
        let same = last.is_some_and(|last| seen.repeats(last));
        // The core's own read-backs move what it believes of auto-merge with
        // no observation: after `lander.disarmed` it holds auto-merge off,
        // whatever the last observation said. GitHub can leave that belief
        // with an answer equal to the last recorded one, when someone turns
        // auto-merge on again before the next poll.
        let believed_on = record.auto_merge != AutoMerge::Off;
        // A PR that reads again is recorded even when nothing else changed:
        // the observation is what ends its `pr-unreadable` alert (F6-J17).
        let news = !same
            || seen.auto_merge != believed_on
            || record.unreadable.is_some()
            || record.awaits_answer(asked_at)
            || state.review_unconfirmed(&record.pr);
        news.then(|| {
            EventBody::GhPrObserved(PrObserved {
                observed_at: asked_at,
                ..seen.clone()
            })
        })
    };
    let prs = snapshot.prs.iter();
    let (merged, others): (Vec<_>, Vec<_>) = prs.partition(|seen| seen.state == PrState::Merged);
    out.extend(merged.into_iter().filter_map(news_of));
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
    out.extend(others.into_iter().filter_map(news_of));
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
    // The first poll after a start records it beside news too: a PR without news
    // is up to date from then on, and its repair waits for that (F6-J174).
    let polled = record.last_poll.as_ref().map(|poll| poll.polled_at);
    if out.is_empty() || !state.is_since_start(polled) {
        out.push(EventBody::GhPoll(GhPoll {
            repo: record.repo.clone(),
            polled_at: now(),
            rate_remaining: snapshot.rate_remaining,
        }));
    }
    out
}
