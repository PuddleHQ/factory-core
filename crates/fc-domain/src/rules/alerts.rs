//! Alerts for conditions that hold over time. Each is raised once per
//! instance of its condition: the alert's `detail` names the instance, and
//! an alert already in the state is not raised again. It is cleared once
//! its instance no longer holds.

use super::{Batch, fill, name, reviews};
use crate::event::EventBody;
use crate::knobs;
use crate::model::{Alert, AlertKind, LandingState, PoolState, Subject};
use crate::payload::Judged;
use crate::placement::Board;
use crate::state::{GivenUp, Repo, State};
use std::collections::BTreeSet;

pub(crate) fn raise(state: &State) -> Batch {
    let wanted = wanted(state);
    let holds: BTreeSet<&Alert> = wanted.iter().collect();
    let ended = state
        .alerts
        .iter()
        .filter(|alert| alert.kind.clears() && !holds.contains(alert))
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
    out.extend(unreadable_prs(state));
    out.extend(review_mismatches(state));
    out.extend(fill::alerts(state));

    let any_registered = state.hosts.values().any(|host| host.registration.is_some());
    let board = Board::of(state);
    for candidate in board.candidates() {
        if any_registered && !board.could_ever_fit(&candidate) {
            out.push(Alert {
                kind: AlertKind::Unfittable,
                subject: candidate.waiter().into(),
                detail: "no registered host has the tags and the capacity".to_owned(),
            });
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
