//! Alerts for conditions that hold over time. Each is raised once per
//! instance of its condition: the alert's `detail` names the instance, and
//! an alert already in the state is not raised again. It is cleared once
//! its instance no longer holds. The alerts of a failed job without a task end
//! with the next job of its subject.

use super::reviews::{self, NoReview};
use super::{Batch, edges, fill, name};
use crate::event::EventBody;
use crate::ids::JobId;
use crate::knobs;
use crate::landing::{owns, requires_review};
use crate::model::{Alert, AlertKind, JobState, LandingState, PoolState, Subject, Tier};
use crate::payload::Judged;
use crate::placement::{Board, Candidate};
use crate::state::{GivenUp, LandingRecord, Owner, Repo, State};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn raise(state: &State) -> Batch {
    let wanted = wanted(state);
    let holds: BTreeSet<&Alert> = wanted.iter().collect();
    let replaced = replaced_jobs(state);
    let ended = state
        .alerts
        .iter()
        .filter(|alert| {
            if alert.kind.clears() {
                !holds.contains(alert)
            } else {
                job_of(alert).is_some_and(|job| replaced.contains(&job))
            }
        })
        .cloned()
        .map(EventBody::AlertCleared);
    let mut known: BTreeSet<&Alert> = state.alerts.iter().collect();
    let new = wanted
        .iter()
        .filter(|alert| known.insert(alert))
        .cloned()
        .map(EventBody::AlertRaised);
    ended.chain(new).collect()
}

/// The failed jobs without a task whose subject has a later job (F6-J58).
fn replaced_jobs(state: &State) -> BTreeSet<JobId> {
    let mut newest = BTreeMap::new();
    state
        .jobs
        .values()
        .filter_map(|job| {
            let Owner::Own { job: taskless, .. } = &job.owner else {
                return None;
            };
            newest.insert(&taskless.work, job)
        })
        .filter(|before| before.state == JobState::Failed)
        .map(|before| before.job_id)
        .collect()
}

/// The job that a report of one occurrence is about. The alert on a host names
/// the attempt first in its detail.
fn job_of(alert: &Alert) -> Option<JobId> {
    if let Subject::Job { job_id } = &alert.subject {
        return Some(*job_id);
    }
    let (job_id, _) = alert.detail.split_once('/')?;
    job_id.parse().ok()
}

/// J124: a refused input is recorded and raises one alert. A refusal with
/// the same input and reason as one already alerted raises nothing more.
pub(crate) fn refused_input(state: &State) -> Batch {
    state
        .refused_input
        .as_ref()
        .map(|refused| Alert {
            kind: AlertKind::InputRefused,
            subject: Subject::Core,
            detail: format!("{}: {}", refused.input, refused.reason),
        })
        .filter(|alert| !state.alerts.contains(alert))
        .map(EventBody::AlertRaised)
        .into_iter()
        .collect()
}

/// One PR a poll cannot read is that PR's alert alone, until it reads
/// again: the rest of the repo is observed and lands (F6-J17).
fn unreadable_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        Some(Alert {
            kind: AlertKind::PrUnreadable,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: record.unreadable.clone()?,
        })
    })
}

/// A head that the lander does not arm, though a running task links the PR and
/// no attempt works on it. `unstick` takes that task (F6-J71). For a row that
/// is not running, its own state says what it waits for.
fn refused_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let stuck = |record: &&LandingRecord| {
        let task = state.tasks.get(&record.task_id);
        record.state == LandingState::Refused
            && task.is_some_and(|task| owns(task, &record.pr) && !state.has_live_attempt(task))
    };
    state.landings.iter().filter(stuck).filter_map(|record| {
        let refusal = record.refusal.as_ref()?;
        Some(Alert {
            kind: AlertKind::PrRefused,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail: format!(
                "{} refuses {}: {}",
                name(refusal.rule),
                record.head_sha,
                refusal.binding_fact
            ),
        })
    })
}

/// A PR where GitHub and the core's own verdict disagree (F6-J32). The core
/// repairs neither: a workflow could answer each post with another.
fn review_mismatches(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.landings.iter().filter_map(|record| {
        let detail = if let Some(head) = &record.merged_unreviewed {
            format!("merged at {head} without a passing verdict of the core")
        } else {
            let shown = reviews::contradiction(state, record).filter(|shown| shown.is_later)?;
            let Judged::Review { verdict, .. } = &shown.judgment.judged;
            format!(
                "GitHub shows the opposite of {} {} on {}",
                shown.judgment.judgment_id,
                name(*verdict),
                record.head_sha
            )
        };
        Some(Alert {
            kind: AlertKind::ReviewMismatch,
            subject: Subject::Pr {
                pr: record.pr.clone(),
            },
            detail,
        })
    })
}

/// An effect that keeps failing, given up or not, until it succeeds or is
/// not owed any more (F6-J36, F6-J37).
fn failing_effects(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state
        .failing_effects
        .iter()
        .filter(|failing| failing.is_lasting())
        .map(|failing| Alert {
            kind: if failing.effect.is_disarm() {
                AlertKind::DisarmFailing
            } else {
                AlertKind::EffectFailing
            },
            subject: failing.effect.subject(),
            detail: match failing.given_up {
                Some(GivenUp { at, .. }) => format!(
                    "{} (given up at {}; `core effect retry` tries it again): {}",
                    failing.effect, at.0, failing.reason
                ),
                None => format!("{}: {}", failing.effect, failing.reason),
            },
        })
}

/// A head that gets no more reviews (F6-J34).
fn unjudged_prs(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let spent = |record: &&LandingRecord| reviews::due(state, record) == Err(NoReview::Spent);
    state.landings.iter().filter(spent).map(|record| Alert {
        kind: AlertKind::PrUnjudged,
        subject: Subject::Pr {
            pr: record.pr.clone(),
        },
        detail: format!(
            "{}: at least {} counted deaths in its failed reviews",
            record.head_sha,
            knobs::REVIEW_DEATHS_MAX
        ),
    })
}

/// A repo that requires `review` while no runtime can give one. It stands
/// before any review waits (F6-J35).
fn repos_without_a_reviewer(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let choices = state.config.tiers.get(&Tier::Complex);
    let no_reviewer = choices.is_none_or(Vec::is_empty);
    state
        .repos
        .values()
        .filter(move |repo| no_reviewer && requires_review(state, &repo.repo))
        .map(|repo| Alert {
            kind: AlertKind::Unfittable,
            subject: Subject::Repo {
                repo: repo.repo.clone(),
            },
            detail: "the ruleset requires `review`, and `tiers.complex` names no runtime"
                .to_owned(),
        })
}

fn unfittable(candidate: &Candidate<'_>) -> Alert {
    let daemon = if candidate.class().kind.judges_a_head() {
        let minor = knobs::JUDGED_HEAD_MINOR;
        format!(", with a daemon of protocol minor {minor} or later")
    } else {
        String::new()
    };
    Alert {
        kind: AlertKind::Unfittable,
        subject: candidate.waiter().into(),
        detail: format!("no registered host has the tags and the capacity{daemon}"),
    }
}

/// A host that did not report the end of a run it was told to kill, until it
/// says that the run is over (F5-J55).
fn unanswered_kills(state: &State) -> impl Iterator<Item = Alert> + '_ {
    state.unanswered().map(|(job, attempt, order)| Alert {
        kind: AlertKind::KillUnanswered,
        subject: Subject::Host {
            host_id: attempt.host_id.clone(),
        },
        detail: format!(
            "{}/{}: no end reported {} s after its kill ({}); the run may still live, \
             and its reservation is kept",
            job.job_id,
            attempt.no,
            knobs::KILL_DEADLINE.as_secs(),
            name(order.reason),
        ),
    })
}

/// A repo whose rules in force no longer name a check that the core holds
/// on to, until a poll shows it again (F6-J65).
fn ruleset_mismatch(repo: &Repo) -> Option<Alert> {
    let lapsed = &repo.settings.as_ref()?.lapsed;
    (!lapsed.is_empty()).then(|| Alert {
        kind: AlertKind::RulesetMismatch,
        subject: Subject::Repo {
            repo: repo.repo.clone(),
        },
        detail: format!(
            "the rules in force on {} no longer require {}, and the core still does",
            repo.integration_branch,
            lapsed.join(", ")
        ),
    })
}

fn wanted(state: &State) -> Vec<Alert> {
    let mut out: Vec<Alert> = failing_effects(state).collect();

    // The hard fail of the usage feed (§1.14): the user is alerted.
    for (pool_id, pool) in &state.pools {
        if pool.state(state.now) == PoolState::Stale {
            out.push(Alert {
                kind: AlertKind::UsageStale,
                subject: Subject::Pool {
                    pool: pool_id.clone(),
                },
                detail: match &pool.last_sample {
                    Some(sample) => format!("last sample at {}", sample.sampled_at.0),
                    None => "no sample".to_owned(),
                },
            });
        }
    }

    // Flow 6 §9: the skeleton has no fixer, so a stuck PR is an alert, once
    // no live attempt holds the PR (decision E).
    for record in &state.landings {
        let kind = match record.state {
            LandingState::Red => AlertKind::PrRed,
            LandingState::Conflict => AlertKind::PrConflict,
            LandingState::QueueFailed => AlertKind::PrQueueFailed,
            LandingState::Open
            | LandingState::Green
            | LandingState::Refused
            | LandingState::Armed
            | LandingState::Queued
            | LandingState::Merged
            | LandingState::Closed => continue,
        };
        let held = state
            .tasks
            .get(&record.task_id)
            .is_none_or(|task| !task.prs.contains(&record.pr) || state.has_live_attempt(task));
        if !held {
            out.push(Alert {
                kind,
                subject: Subject::Pr {
                    pr: record.pr.clone(),
                },
                detail: record.head_sha.clone(),
            });
        }
    }

    out.extend(unanswered_kills(state));
    out.extend(refused_prs(state));
    out.extend(unreadable_prs(state));
    out.extend(unjudged_prs(state));
    out.extend(repos_without_a_reviewer(state));
    out.extend(review_mismatches(state));
    out.extend(fill::alerts(state));
    out.extend(edges::alerts(state));

    let any_registered = state.hosts.values().any(|host| host.registration.is_some());
    let board = Board::of(state);
    for candidate in board.candidates() {
        if any_registered && !board.could_ever_fit(&candidate) {
            out.push(unfittable(&candidate));
        }
    }

    for (of, cleanup) in state.cleanups().filter(|(_, c)| !c.kept.is_empty()) {
        let paths: Vec<&str> = cleanup.kept.iter().map(|k| k.path.as_str()).collect();
        out.push(Alert {
            kind: AlertKind::CleanupKept,
            subject: of.into(),
            detail: format!("{}: {}", cleanup.host_id, paths.join(", ")),
        });
    }

    for repo in state.repos.values() {
        for (workflow, run) in &repo.branch_runs {
            if !run.conclusion.passes() {
                out.push(Alert {
                    kind: AlertKind::IntegrationRed,
                    subject: Subject::Repo {
                        repo: repo.repo.clone(),
                    },
                    detail: format!("{workflow} run {}", run.run_id),
                });
            }
        }
        out.extend(ruleset_mismatch(repo));
        if let Some(until) = repo.rate_limited_until.filter(|until| state.now < *until) {
            out.push(Alert {
                kind: AlertKind::GithubStale,
                subject: Subject::Repo {
                    repo: repo.repo.clone(),
                },
                detail: format!("rate limited until {}", until.0),
            });
        }
    }

    out
}
