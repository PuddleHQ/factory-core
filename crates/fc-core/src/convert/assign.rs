//! What an attempt works on, and the `Assign` that tells a daemon.

use super::prompt::render_prompt;
use super::schema::result_schema;
use super::{drafter, fixer, investigator, judge, red, research, review, wire_name};
use fc_domain::decision::{BoundedEntry, DraftSubject};
use fc_domain::model::{FixReason, JobKind, ReviewSubject, TaskKind, TasklessWork};
use fc_domain::payload::JudgmentRecorded;
use fc_domain::state::{Attempt, Job, Owner, State, Task, Wait};
use fc_domain::{AttemptRef, RepoName, knobs};
use fc_proto::hostlink::v1 as pb;

/// The daemon's scripted runtime (`fc-fake-runtime`).
pub const FAKE_RUNTIME: &str = "fake";

/// What an attempt works on, which its `Assign` is built from: the row of a
/// task's job, or the subject of a job without a task.
#[derive(Debug, Clone, Copy)]
pub enum Assigned<'a> {
    Task(&'a Task, &'a State),
    Fix(fixer::Round<'a>),
    /// The investigator of a red pull request.
    Red(fixer::Round<'a>),
    Research(research::Order<'a>),
    Review {
        state: &'a State,
        subject: &'a ReviewSubject,
        wait: &'a Wait,
        /// The row that the PR belongs to.
        row: Option<&'a Task>,
        last_verdict: Option<&'a JudgmentRecorded>,
    },
    Draft(drafter::Order<'a>),
    /// With the entry of the draft that it judges.
    Judge(drafter::Order<'a>, &'a BoundedEntry),
    Deaths(investigator::Order<'a>),
}

impl<'a> Assigned<'a> {
    /// `None` for the job of a task, a decision or deaths that the state does not
    /// hold.
    #[must_use]
    pub fn of(state: &'a State, job: &'a Job) -> Option<Self> {
        match &job.owner {
            Owner::Task { task_id, .. } => {
                let row = state.tasks.get(task_id)?;
                if row.kind == TaskKind::Research {
                    return Some(Self::Research(research::Order { row, state }));
                }
                let assigned = match row.kind {
                    TaskKind::Investigator => Self::Red,
                    TaskKind::Worker | TaskKind::Fixer | TaskKind::Research => Self::Fix,
                };
                let is_plain = row.kind == TaskKind::Worker;
                let fix = row.fix_of.as_ref().filter(|_| !is_plain);
                Some(fix.map_or(Self::Task(row, state), |fix| {
                    let judgment = match &fix.reason {
                        FixReason::Block { judgment_id } => state.judgments.get(judgment_id),
                        FixReason::Checks
                        | FixReason::Conflict
                        | FixReason::QueueRemoval { .. } => None,
                    };
                    assigned(fixer::Round {
                        row,
                        fix,
                        state,
                        owner: state.tasks.get(&fix.task_id),
                        judgment,
                    })
                }))
            }
            Owner::Own { job, wait, .. } => {
                let of_the_draft = |subject: &'a DraftSubject, repo| {
                    Some(drafter::Order {
                        state,
                        decision: state.decisions.get(&subject.decision_id)?,
                        draft: subject,
                        repo,
                        priority: state.priority_of(job),
                        wait,
                        defaults_apply: knobs::DEFAULTS_APPLY,
                    })
                };
                Some(match &job.work {
                    TasklessWork::Review { subject } => Self::Review {
                        state,
                        subject,
                        wait,
                        row: state.row_of(&subject.pr_ref()),
                        last_verdict: state.last_verdict(subject),
                    },
                    TasklessWork::DecisionDrafter { subject, repo } => {
                        Self::Draft(of_the_draft(subject, repo)?)
                    }
                    TasklessWork::Judge { subject, repo } => {
                        let order = of_the_draft(subject, repo)?;
                        let draft = order.decision.drafts.get(&subject.draft_no)?;
                        Self::Judge(order, &draft.entry)
                    }
                    TasklessWork::Investigator { subject, repo } => {
                        Self::Deaths(investigator::Order {
                            state,
                            deaths: subject,
                            row: state.tasks.get(&subject.task_id)?,
                            dead: state.jobs.get(&subject.job_id)?,
                            repo,
                            wait,
                        })
                    }
                })
            }
        }
    }

    /// The repo the attempt's checkout is of. `None` for work that reads
    /// no repo.
    #[must_use]
    pub fn repo(&self) -> Option<&'a RepoName> {
        match self {
            Self::Task(task, _) => Some(&task.repo),
            Self::Fix(round) | Self::Red(round) => Some(&round.fix.repo),
            Self::Research(order) => Some(&order.row.repo),
            Self::Review { subject, .. } => Some(&subject.repo),
            Self::Draft(order) | Self::Judge(order, _) => Some(order.repo),
            Self::Deaths(order) => Some(order.repo),
        }
    }
}

/// `remote` is where the daemon clones and pushes: the repo name, or the
/// path or URL the config maps it to. `base_branch` is the repo's
/// integration branch, whose head the daemon resolves on the remote (J127).
#[must_use]
pub fn assign(
    work: Assigned<'_>,
    at: AttemptRef,
    attempt: &Attempt,
    remote: String,
    base_branch: String,
    token: Option<pb::TokenGrant>,
) -> pb::Assign {
    let fake = attempt.runtime.0 == FAKE_RUNTIME;
    let (kind, rendered_prompt, worktree) = match work {
        Assigned::Task(task, state) => (
            JobKind::from(task.kind),
            // The test runtime's prompt is its script: the task text as given.
            if fake {
                task.text.clone()
            } else {
                render_prompt(state, task, &task.brief)
            },
            pb::Worktree {
                branch: task.branch(),
                start_from_sha: task.brief.state.head_sha.clone().unwrap_or_default(),
                task_id: task.task_id.to_string(),
                ..pb::Worktree::default()
            },
        ),
        Assigned::Fix(round) | Assigned::Red(round) => {
            let is_fix = matches!(work, Assigned::Fix(_));
            let (kind, run): (_, fixer::Run) = if is_fix {
                (JobKind::Fixer, fixer::run)
            } else {
                (JobKind::RedInvestigator, red::run)
            };
            let (prompt, files) = run(round, at.attempt, &base_branch);
            let prompt = if fake { round.row.text.clone() } else { prompt };
            let worktree = pb::Worktree {
                branch: round.row.branch(),
                start_from_sha: round.fix.head_sha.clone(),
                task_id: round.row.task_id.to_string(),
                files,
                ..pb::Worktree::default()
            };
            (kind, prompt, worktree)
        }
        Assigned::Research(order) => {
            let (prompt, worktree) = research::run(at.job_id, order, &base_branch);
            let prompt = if fake { order.row.text.clone() } else { prompt };
            (JobKind::Research, prompt, worktree)
        }
        Assigned::Review {
            state,
            subject,
            wait,
            row,
            last_verdict,
        } => {
            let (prompt, worktree) =
                review::run(at.job_id, state, subject, wait, row, last_verdict);
            (JobKind::Review, prompt, worktree)
        }
        Assigned::Draft(order) => {
            let (prompt, worktree) = drafter::run(at.job_id, order, &base_branch);
            (JobKind::DecisionDrafter, prompt, worktree)
        }
        Assigned::Judge(order, entry) => {
            let (prompt, worktree) = judge::run(at.job_id, order, entry, &base_branch);
            (JobKind::Judge, prompt, worktree)
        }
        Assigned::Deaths(order) => {
            let (prompt, worktree) = investigator::run(at.job_id, order, &base_branch);
            (JobKind::Investigator, prompt, worktree)
        }
    };
    // `judged_head` is one property of the kind, so that every kind that
    // judges a head gets the same checkout, tools and runtime settings.
    let worktree = pb::Worktree {
        repo: remote,
        base_branch,
        judged_head: kind.judges_a_head(),
        ..worktree
    };
    let limits = kind.limits();
    pb::Assign {
        job_id: at.job_id.to_string(),
        attempt: at.attempt,
        kind: wire_name(kind),
        runtime: attempt.runtime.0.clone(),
        model: attempt.model.clone(),
        rendered_prompt,
        result_schema_json: result_schema(kind),
        limits: Some(pb::Limits {
            turn_ceiling: limits.turn_ceiling,
            token_budget: limits.token_budget,
            token_ceiling: limits.token_ceiling,
            result_resume_max_tokens: limits.result_resume_max_tokens,
        }),
        worktree: Some(worktree),
        tools: Some(tool_profile(kind)),
        token,
    }
}

/// The tools of a job kind (flow 5 §4.1, F5-J18): the built-in tools that
/// exist in the run, the ones pre-approved under `dontAsk`, and the deny
/// patterns. No profile has `gh`: the core is the only GitHub client. MCP
/// tools are not in `--tools`; under `dontAsk` one that is not pre-approved
/// is denied, so only the daemon's `brief_update` is allowed and no `mcp__`
/// deny pattern is needed (a blanket `mcp__*` would deny it too).
///
/// Each kind is named here, so a new one gets no tools before somebody chose
/// them (F5-J130).
fn tool_profile(kind: JobKind) -> pb::ToolProfile {
    let list = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    match kind {
        JobKind::Worker | JobKind::Fixer | JobKind::RedInvestigator => {
            let files_and_shell = ["Read", "Edit", "Write", "Glob", "Grep", "Bash"];
            pb::ToolProfile {
                tools: list(&files_and_shell),
                allow: list(&[&files_and_shell[..], &["mcp__factory__brief_update"]].concat()),
                deny: list(&[
                    "WebFetch",
                    "WebSearch",
                    "Bash(git push --force*)",
                    "Bash(gh *)",
                    "Bash(curl *)",
                ]),
            }
        }
        // No shell: a prefix rule on a command is no boundary (`git log
        // --output=<file>` writes a file). Nothing is pre-approved either:
        // under `dontAsk` a read inside the working directory needs no
        // approval, and one outside it is denied. These runs get no server for
        // a brief either.
        //
        // No web, also for research: a page is text of a stranger, and the
        // address that a run asks for can carry the repo out (F5-J150).
        JobKind::Research
        | JobKind::Review
        | JobKind::DecisionDrafter
        | JobKind::Judge
        | JobKind::Investigator => pb::ToolProfile {
            tools: list(&["Read", "Glob", "Grep"]),
            allow: Vec::new(),
            deny: Vec::new(),
        },
    }
}
