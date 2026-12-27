//! The closed sets and value objects of flows 1, 5 and 6. Events carry them
//! and the state keeps them, so each is defined once here.
//!
//! Enums hold the full closed set the flows name, also where the skeleton has
//! no rule that produces a variant: the daemon may report it, and the MWE adds
//! the rules.

use crate::decision::DraftSubject;
use crate::ids::{
    AttemptRef, Bp, DecisionId, GoalId, HostId, JobId, JudgmentId, OptionId, ParseIdError, PoolId,
    PrRef, RepoName, RuntimeName, Size, Span, SurgeryId, Tags, TaskId, Timestamp,
};
use crate::knobs;
use crate::line::is_control;
use crate::payload::Agreement;
use crate::result::{quoted, shortened};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

// ---------- tasks (flow 1) ----------

/// §1.1: one state per row, with its structured fields beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum TaskState {
    /// `not_before` is the backoff end (`next_attempt_at`): the row is not
    /// eligible before it.
    Queued {
        not_before: Option<Timestamp>,
    },
    Running,
    /// A user hold. No skeleton rule enters it.
    Paused {
        reason: String,
    },
    Blocked {
        reason: BlockedReason,
    },
    Done {
        finished_by: Option<TaskId>,
    },
    Dropped {
        reason: DropReason,
    },
}

impl TaskState {
    pub const QUEUED: Self = Self::Queued { not_before: None };

    #[must_use]
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Dropped { .. })
    }

    /// `queued`, `paused` or `blocked` (flow 4 §2, *unstarted*).
    #[must_use]
    pub fn is_unstarted(&self) -> bool {
        matches!(
            self,
            Self::Queued { .. } | Self::Paused { .. } | Self::Blocked { .. }
        )
    }
}

/// When an edge of `deps` is met (flow 4 §2). The stricter one is the greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Until {
    /// Once the task has ended, whatever its outcome, and none of its PRs is
    /// open. Only the core makes such an edge.
    Ended,
    /// Once the work of the task is done.
    Done,
}

/// One entry of `deps`: the row waits for `task_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub task_id: TaskId,
    pub until: Until,
}

impl Edge {
    #[must_use]
    pub fn done(task_id: TaskId) -> Self {
        Self {
            task_id,
            until: Until::Done,
        }
    }
}

/// Why an edge changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DepCause {
    /// The task closed `done`, and another one finishes its work.
    FinishedBy,
    /// The task was dropped as a duplicate of another one.
    Duplicate,
    /// The task belongs to an option that another one replaced.
    RulingReplaced,
    /// The task that the edge would move to already waits for the row.
    Cycle,
    /// `core task remove-dep`: the row does not need the work.
    Removed,
}

/// §1.1: every `blocked` carries a reason with a defined exit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BlockedReason {
    RelaunchCap,
    NotReproducible { check: HoldCheck },
    Duplicate { of: TaskId },
    Redesign,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DropReason {
    DuplicateOf {
        task_id: TaskId,
    },
    User,
    /// The pull request that a fix row repairs was closed and not merged
    /// (F6-J14). Its [`FixOf`] says which one.
    PrClosed,
    /// The task whose pull request a fix row repairs waits for a redesign.
    Redesign,
    /// Another option replaced the one that the row was made for or ran with (flow 2 §7).
    RulingReplaced {
        decision_id: DecisionId,
    },
    /// Somebody gave the goal of the row up (F11-J28).
    GoalWithdrawn {
        goal_id: GoalId,
    },
}

/// How the row ended whose open PR the core closes (F6-J14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloseReason {
    /// It is `done`, and another task finishes its work.
    FinishedBy,
    Dropped,
}

/// The check or test a `not-reproducible` hold records (flow 5 §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldCheck {
    pub kind: HoldCheckKind,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldCheckKind {
    CiJob,
    Test,
}

/// Why a task changed state: the row of flow 1 §2 that fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransitionCause {
    Dispatch,
    Relaunch,
    Rejected,
    PrClosed,
    RelaunchCap,
    Hold,
    Duplicate,
    Unstick,
    Finish,
    FinishedBy,
    PrsMerged,
    /// `core task drop`.
    Dropped,
    /// The pull request needs no repair any more (F6-J174).
    NotNeeded,
    /// An investigator put deaths of the task down to the infrastructure.
    Investigated,
    /// No repair can save the work as it was planned, so a decision asks how it
    /// goes on (flow 5 §5.3).
    Redesign,
    /// Another option replaced the one that the task was for (flow 2 §7).
    RulingReplaced,
    /// Somebody gave the goal of the task up (F11-J28).
    GoalWithdrawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Priority {
    P0,
    P1,
    P2,
    P3,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    pub files: Vec<String>,
    pub area: String,
}

impl Footprint {
    /// The footprint with every path as git writes it, which is how the
    /// overlap gate compares them (F4-J53). A path of which the core cannot
    /// tell that is left out.
    #[must_use]
    pub fn normalised(&self) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter_map(|file| git_path(file))
                .collect(),
            area: self.area.trim().to_owned(),
        }
    }

    /// Says what is wrong with the first path that git would write in another
    /// way: the overlap gate would find nobody that shares it.
    pub fn check(&self) -> Result<(), String> {
        self.faults().next().map_or(Ok(()), Err)
    }

    /// What [`Footprint::check`] says, for each such path.
    pub(crate) fn faults(&self) -> impl Iterator<Item = String> {
        self.files.iter().filter_map(|file| check_path(file).err())
    }
}

/// The path or glob as git writes it: from the root of the repo, with single
/// slashes. `None` when it names nothing in the repo, or when that is not
/// clear: a `\` before a bracket can be an escape as well as a separator.
fn git_path(file: &str) -> Option<String> {
    let file = file.trim();
    let mut after = file.split('\\').skip(1);
    if after.any(|rest| rest.starts_with(['[', ']', '{', '}'])) {
        return None;
    }
    let file = file.replace('\\', "/");
    let mut parts = Vec::new();
    for part in file.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return None;
    }
    if file.ends_with('/') {
        parts.push("**");
    }
    Some(parts.join("/")).filter(|path| !has_drive(path))
}

/// Whether it starts with a drive letter of Windows, as in `C:/`.
fn has_drive(file: &str) -> bool {
    matches!(file.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// The most characters of a right path that a refusal gives. The check of a draft
/// cuts a fault at 400, and this one fits also behind the longest names of an
/// option and a row.
const RIGHT_PATH_MAX: usize = 120;

fn check_path(file: &str) -> Result<(), String> {
    let why = if file.trim().is_empty() {
        return Err("a footprint file is empty: write a path of the repo, such as src/a.rs".into());
    } else if file.contains(is_control) {
        return Err(format!(
            "a footprint file has a line break or another control character: \"{}\"",
            quoted(file)
        ));
    } else if file.trim() != file {
        "has spaces around it"
    } else if has_drive(file) {
        "starts with a drive letter"
    } else if file.contains('\\') {
        "has a \\, and a path of git has only /"
    } else if file.starts_with('/') {
        "starts with /, and a path begins at the root of the repo"
    } else if file.ends_with('/') {
        "ends with /, which names no file"
    } else if file.split('/').any(str::is_empty) {
        "has an empty part between two /"
    } else if file.split('/').any(|part| matches!(part, "." | "..")) {
        "has the part . or .., and git writes a path without them"
    } else {
        return Ok(());
    };
    let instead = match git_path(file) {
        None => "Write the path from the root of the repo".to_owned(),
        Some(path) if path.chars().count() <= RIGHT_PATH_MAX => format!("Write `{path}`"),
        // Half a path would be a wrong one.
        Some(_) => "Write it as git does".to_owned(),
    };
    Err(format!(
        "the footprint file `{}` {why}. {instead}",
        shortened(file)
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TaskSource {
    /// `core task add`: an input.
    Cli,
    /// An entry of a result's `follow_ups`: a decision of the core.
    FollowUp { parent: TaskId },
    /// The follow-up of a `finish-needs-decision` result (Q1).
    NeedsDecision { parent: TaskId },
    /// A round of the fixer ladder (flow 1 §4). Its [`FixOf`] says of what.
    Fix,
    /// A row of the option that a decision was ruled for (flow 2 §6).
    Decision {
        decision_id: DecisionId,
        option_id: OptionId,
    },
    /// The research that a steer of a decision asked for (flow 2 §2).
    Steer { decision_id: DecisionId },
    /// The factory bug that a surgery files (flow 8 §7.1).
    Surgery { surgery_id: SurgeryId },
    /// It undoes a ruling that another option replaced (flow 2 §7.1).
    Revert {
        decision_id: DecisionId,
        ruling_no: u32,
    },
}

/// Where the evidence for a task came from (flow 11, `task.evidence_added`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EvidenceFrom {
    Surgery { surgery_id: SurgeryId },
}

/// How a surgery ended (flow 8 §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurgeryOutcome {
    Resolved,
    Failed,
    Escalated,
}

/// How the driver or the user did a surgery (flow 8 §7, §8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurgeryMode {
    /// With the commands of the core.
    #[default]
    Commands,
    /// By hand, on a core that took no commands. Recorded afterwards.
    Direct,
}

impl SurgeryMode {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde gives `skip_serializing_if` a reference"
    )]
    pub(crate) fn is_commands(&self) -> bool {
        *self == Self::Commands
    }
}

/// What a direct repair changed in the store. Nothing else may be (flow 8 §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreChange {
    None,
    /// `factory-core forget-projection`.
    ProjectionRebuilt,
    /// `factory-core restore`.
    Restored,
}

/// A direct repair, as the person who did it tells it afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectRepair {
    pub started_at: Timestamp,
    pub ended_at: Timestamp,
    pub steps: Vec<String>,
    pub from_version: String,
    pub to_version: String,
    pub store_change: StoreChange,
    /// The dump from before the repair, or why there is none. No run reads it: it can
    /// have a path of the machine in it.
    pub dump_ref: String,
}

/// The pull request of another row that a row repairs (flow 1 §1, J79).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixOf {
    /// The row that the pull request belongs to. The fix goes to its branch.
    pub task_id: TaskId,
    pub repo: RepoName,
    pub pr: u64,
    /// The head that the round started on, which the fix has to move (flow 5
    /// §5.2). The first head of an attempt does not say it: an attempt before
    /// it can have pushed.
    pub head_sha: String,
    pub reason: FixReason,
    /// The required checks that failed on that head, whatever the reason: a
    /// head can be in conflict and red at once.
    pub checks: Vec<FailedCheck>,
    /// On the first round after an investigator that hands its plan over: the
    /// judgment with the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<JudgmentId>,
}

impl FixOf {
    #[must_use]
    pub fn pr_ref(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.pr,
        }
    }
}

/// Why a round started (flow 1 §4), as the core knew it then. The record of the
/// pull request can move on before a later attempt of the row starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum FixReason {
    /// The core's own verdict on the head is `block`. The judgment has the
    /// findings.
    Block { judgment_id: JudgmentId },
    /// Required checks failed on the head, and nothing else is wrong with it.
    /// [`FixOf::checks`] names them.
    Checks,
    /// The head conflicts with the base branch.
    Conflict,
    /// The merge queue took the head out without a merge. `reason` is GitHub's
    /// word for it, and empty when GitHub names none. `checks` names what did not
    /// pass on the commit of the queue, as far as GitHub says it.
    QueueRemoval {
        reason: GithubText,
        checks: Vec<FailedCheck>,
    },
}

impl FixReason {
    /// Whether a run that was told of `self` was told of `other` too. The checks
    /// on a commit of the queue can end one after the other.
    pub(crate) fn is_same_fault(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::QueueRemoval { reason: one, .. }, Self::QueueRemoval { reason: two, .. }) => {
                one == two
            }
            _ => self == other,
        }
    }

    /// Whether something outside of the pull request can be the cause, so that
    /// every pull request of the repo has the same fault at once (F6-J176).
    pub(crate) fn can_be_of_the_repo(&self) -> bool {
        match self {
            Self::Checks => true,
            Self::QueueRemoval { reason, .. } => {
                TakenOutBy::of(reason.as_str()) != TakenOutBy::AConflict
            }
            Self::Block { .. } | Self::Conflict => false,
        }
    }
}

/// A required check that failed on the head of a fix round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedCheck {
    pub name: GithubText,
    pub run_id: Option<u64>,
}

impl FailedCheck {
    /// The first [`knobs::FIX_CHECKS_MAX`] of the `failed` checks.
    pub fn list<'c>(failed: impl IntoIterator<Item = &'c Check>) -> Vec<Self> {
        let failed = failed.into_iter().take(knobs::FIX_CHECKS_MAX);
        failed
            .map(|check| Self {
                name: GithubText::new(&check.name),
                run_id: check.run_id,
            })
            .collect()
    }
}

/// A text that GitHub wrote, cut to [`knobs::FIX_TEXT_MAX`] characters. Others
/// can choose it, so a run gets it in a file and never in its prompt (F5-J33).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GithubText(String);

impl GithubText {
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.chars().take(knobs::FIX_TEXT_MAX).collect())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One ruling of a decision (flow 2 §6). The number goes up when another
/// option replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulingRef {
    pub decision_id: DecisionId,
    pub ruling_no: u32,
}

// ---------- jobs and attempts (flow 5) ----------

/// The kinds of job a task row launches (flow 5 §1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    Worker,
    /// Repairs the pull request of another row, which [`FixOf`] names.
    Fixer,
    /// Finds something out and changes no code. What it found goes into its
    /// brief, for the rows that wait for it.
    Research,
    /// Finds out why the fix rounds of a pull request, which [`FixOf`] names,
    /// left it red. The investigator of deaths is the job of no row.
    Investigator,
}

impl TaskKind {
    /// §1.10: the tier a row of this kind runs on (J5).
    #[must_use]
    pub fn tier(self) -> Tier {
        match self {
            Self::Worker | Self::Fixer => Tier::Standard,
            Self::Investigator => Tier::Complex,
            Self::Research => Tier::Frontier,
        }
    }
}

/// Every job kind the code runs (flow 5 §1.1). A kind is added here, in
/// [`TaskKind`] or [`TasklessWork`], and in the matches the compiler then
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobKind {
    Worker,
    Fixer,
    Research,
    Review,
    DecisionDrafter,
    Judge,
    /// Of deaths. It only reads.
    Investigator,
    /// Of a red pull request. It is a kind of its own because the tools, the size
    /// and the checkout follow the work: it can push a repair (flow 5 §4.1).
    RedInvestigator,
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Worker => "worker",
            Self::Fixer => "fixer",
            Self::Research => "research",
            Self::Review => "review",
            Self::DecisionDrafter => "decision-drafter",
            Self::Judge => "judge",
            Self::Investigator => "investigator",
            Self::RedInvestigator => "red-investigator",
        })
    }
}

impl From<TaskKind> for JobKind {
    fn from(kind: TaskKind) -> Self {
        match kind {
            TaskKind::Worker => Self::Worker,
            TaskKind::Fixer => Self::Fixer,
            TaskKind::Research => Self::Research,
            TaskKind::Investigator => Self::RedInvestigator,
        }
    }
}

/// §1.10: capability tiers. The tier → (runtime, model) map is user config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    Mechanical,
    Standard,
    Complex,
    Frontier,
}

/// What the daemon places for a run (flow 5 §3.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkout {
    /// A worktree on a branch, which the run writes.
    Worktree,
    /// The same, with the words of others in files beside it.
    WorktreeWithFiles,
    /// A commit somebody else wrote, with its diff.
    JudgedHead,
    /// The head of a branch, to read.
    ReadBranch,
}

impl Checkout {
    /// The `protocol_minor` from which a daemon can place it. An older one
    /// takes a judged head from the mirror, which a worker can write, or
    /// leaves out files that the prompt names (F5-J44, F5-J122). It rejects
    /// the head of a branch.
    #[must_use]
    pub fn daemon_minor(self) -> u32 {
        match self {
            Self::Worktree => 0,
            Self::WorktreeWithFiles => knobs::BESIDE_FILES_MINOR,
            Self::JudgedHead => knobs::JUDGED_HEAD_MINOR,
            Self::ReadBranch => knobs::READ_BRANCH_MINOR,
        }
    }
}

impl JobKind {
    #[must_use]
    pub fn checkout(self) -> Checkout {
        match self {
            Self::Worker => Checkout::Worktree,
            Self::Fixer | Self::RedInvestigator => Checkout::WorktreeWithFiles,
            Self::Review => Checkout::JudgedHead,
            Self::Research | Self::DecisionDrafter | Self::Judge | Self::Investigator => {
                Checkout::ReadBranch
            }
        }
    }

    /// Whether a run of this kind pushes a branch, which a pull request can come
    /// from. The run of a row that writes none has a directory of its own job, as
    /// that of a job without a task has.
    #[must_use]
    pub fn writes_a_branch(self) -> bool {
        match self.checkout() {
            Checkout::Worktree | Checkout::WorktreeWithFiles => true,
            Checkout::JudgedHead | Checkout::ReadBranch => false,
        }
    }

    /// Whether a run of this kind judges a head somebody else wrote, as a review
    /// does. The author of that head must not reach
    /// anything through the run, so it gets a checkout of the commit, no shell, no
    /// settings, hooks or instructions from the checkout, and no credential helper
    /// (flow 5 §4.1, F5-J33).
    #[must_use]
    pub fn judges_a_head(self) -> bool {
        self.checkout() == Checkout::JudgedHead
    }

    /// Whether a run of this kind can stop half way and leave its brief to
    /// the next one: its result has an `outcome: checkpoint` (§8.2,
    /// F5-J100). A run that only reads has no brief and no such outcome.
    #[must_use]
    pub fn hands_over(self) -> bool {
        match self {
            Self::Worker | Self::Fixer => true,
            Self::Research
            | Self::Review
            | Self::DecisionDrafter
            | Self::Judge
            | Self::Investigator
            | Self::RedInvestigator => false,
        }
    }

    /// §8.1: the budgets of a run of this kind.
    #[must_use]
    pub fn limits(self) -> Limits {
        match self {
            Self::Worker | Self::Fixer => knobs::WORKER_LIMITS,
            Self::Research
            | Self::Review
            | Self::DecisionDrafter
            | Self::Judge
            | Self::Investigator
            | Self::RedInvestigator => knobs::READER_LIMITS,
        }
    }

    /// The id and version of the kind's result schema (§5.1).
    #[must_use]
    pub fn schema(self) -> &'static str {
        match self {
            Self::Worker => knobs::WORKER_SCHEMA,
            Self::Fixer => knobs::FIXER_SCHEMA,
            Self::Research => knobs::RESEARCH_SCHEMA,
            Self::Review => knobs::REVIEW_SCHEMA,
            Self::DecisionDrafter => knobs::DRAFTER_SCHEMA,
            Self::Judge => knobs::JUDGE_SCHEMA,
            Self::Investigator | Self::RedInvestigator => knobs::INVESTIGATOR_SCHEMA,
        }
    }

    /// The `kind` of a result (§5.1). The two investigators have one schema, and
    /// the `mode` in its payload says which of them wrote it.
    #[must_use]
    pub fn result_kind(self) -> Self {
        match self {
            Self::RedInvestigator => Self::Investigator,
            Self::Worker
            | Self::Fixer
            | Self::Research
            | Self::Review
            | Self::DecisionDrafter
            | Self::Judge
            | Self::Investigator => self,
        }
    }
}

/// The PR head a `review` job judges: the subject `review {repo, pr,
/// head_sha}` of flow 5 §1.1.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "review")]
pub struct ReviewSubject {
    pub repo: RepoName,
    pub pr: u64,
    pub head_sha: String,
}

impl ReviewSubject {
    #[must_use]
    pub fn pr_ref(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.pr,
        }
    }
}

/// The deaths that an investigator looks into (flow 5 §5.3): those of `job_id`,
/// a job of the task, which reached its relaunch cap with the death of
/// `attempt`. A job that goes on can reach its cap again, with a later one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "deaths")]
pub struct DeathsSubject {
    pub task_id: TaskId,
    pub job_id: JobId,
    pub attempt: u32,
}

/// What a job without a task works on: one variant per kind, each with the
/// subject its kind has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TasklessWork {
    Review {
        subject: ReviewSubject,
    },
    /// One draft of a decision (flow 2 §4). `repo` is that of the decision.
    DecisionDrafter {
        subject: DraftSubject,
        repo: RepoName,
    },
    /// The judging pass of one draft (flow 2 §5). Its subject says which mode of a
    /// judge this is (F2-J91).
    Judge {
        subject: DraftSubject,
        repo: RepoName,
    },
    /// The deaths of a task's job. That task's row does not wait for it, and
    /// nothing of it writes the row (F5-J140). `repo` is that of the task.
    Investigator {
        subject: DeathsSubject,
        repo: RepoName,
    },
}

impl TasklessWork {
    #[must_use]
    pub fn kind(&self) -> JobKind {
        match self {
            Self::Review { .. } => JobKind::Review,
            Self::DecisionDrafter { .. } => JobKind::DecisionDrafter,
            Self::Judge { .. } => JobKind::Judge,
            Self::Investigator { .. } => JobKind::Investigator,
        }
    }

    /// The head that a review judges. `None` for work of another kind.
    #[must_use]
    pub fn review(&self) -> Option<&ReviewSubject> {
        match self {
            Self::Review { subject } => Some(subject),
            Self::DecisionDrafter { .. } | Self::Judge { .. } | Self::Investigator { .. } => None,
        }
    }

    /// The draft that a drafter writes. `None` for work of another kind.
    #[must_use]
    pub fn draft(&self) -> Option<&DraftSubject> {
        match self {
            Self::DecisionDrafter { subject, .. } => Some(subject),
            Self::Review { .. } | Self::Judge { .. } | Self::Investigator { .. } => None,
        }
    }

    /// The draft that a judge judges. `None` for work of another kind.
    #[must_use]
    pub fn judged_draft(&self) -> Option<&DraftSubject> {
        match self {
            Self::Judge { subject, .. } => Some(subject),
            Self::Review { .. } | Self::DecisionDrafter { .. } | Self::Investigator { .. } => None,
        }
    }

    /// The deaths that an investigator looks into. `None` for work of another
    /// kind.
    #[must_use]
    pub fn deaths(&self) -> Option<&DeathsSubject> {
        match self {
            Self::Investigator { subject, .. } => Some(subject),
            Self::Review { .. } | Self::DecisionDrafter { .. } | Self::Judge { .. } => None,
        }
    }

    /// The repo the job reads, which its token is scoped to (§3.9). `None`
    /// for a subject that holds no repo (a goal, an ingest).
    #[must_use]
    pub fn repo(&self) -> Option<&RepoName> {
        match self {
            Self::Review { subject } => Some(&subject.repo),
            Self::DecisionDrafter { repo, .. }
            | Self::Judge { repo, .. }
            | Self::Investigator { repo, .. } => Some(repo),
        }
    }

    /// §1.10: the tier this work runs on (J5).
    #[must_use]
    pub fn tier(&self) -> Tier {
        match self {
            Self::Review { .. }
            | Self::DecisionDrafter { .. }
            | Self::Judge { .. }
            | Self::Investigator { .. } => Tier::Complex,
        }
    }
}

/// A job without a task (flow 5 §1.1): what it works on and its place in
/// the launch queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taskless {
    #[serde(flatten)]
    pub work: TasklessWork,
    /// `None` when no flow sets one, which sorts as P1 (flow 4 §3).
    pub priority: Option<Priority>,
}

impl Taskless {
    /// Flow 4 §3: a job for which no flow sets a priority is P1.
    #[must_use]
    pub fn priority(&self) -> Priority {
        self.priority.unwrap_or(Priority::P1)
    }
}

/// What a job is for (flow 5 §1.1): a task or a subject, never both. It
/// also fixes who waits in the launch queue for the job's attempts
/// (flow 4 §1): the task's row, or the job itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Work {
    Task { kind: TaskKind, task_id: TaskId },
    Taskless(Taskless),
}

impl Work {
    #[must_use]
    pub fn kind(&self) -> JobKind {
        match self {
            Self::Task { kind, .. } => (*kind).into(),
            Self::Taskless(job) => job.work.kind(),
        }
    }

    /// §1.10: the tier comes from the work, so that a later kind can run
    /// one subject on a higher tier than another.
    #[must_use]
    pub fn tier(&self) -> Tier {
        match self {
            Self::Task { kind, .. } => kind.tier(),
            Self::Taskless(job) => job.work.tier(),
        }
    }
}

/// Whose directories a cleanup removes (flow 6 §8): a task's worktrees, or
/// the directories of a job without a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "CleanupIds", into = "CleanupIds")]
pub enum CleanupOf {
    Task(TaskId),
    Job(JobId),
}

/// The stored fields of [`CleanupOf`].
#[derive(Serialize, Deserialize)]
struct CleanupIds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    job_id: Option<JobId>,
}

impl TryFrom<CleanupIds> for CleanupOf {
    type Error = &'static str;
    fn try_from(ids: CleanupIds) -> Result<Self, Self::Error> {
        match (ids.task_id, ids.job_id) {
            (Some(task_id), None) => Ok(Self::Task(task_id)),
            (None, Some(job_id)) => Ok(Self::Job(job_id)),
            (Some(_), Some(_)) | (None, None) => {
                Err("a cleanup has a task_id or a job_id, and not both")
            }
        }
    }
}

impl From<CleanupOf> for CleanupIds {
    fn from(of: CleanupOf) -> Self {
        let (task_id, job_id) = match of {
            CleanupOf::Task(task_id) => (Some(task_id), None),
            CleanupOf::Job(job_id) => (None, Some(job_id)),
        };
        Self { task_id, job_id }
    }
}

/// The id alone, as a daemon knows it: it names the directory under the
/// daemon's work root.
impl fmt::Display for CleanupOf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Task(task_id) => task_id.fmt(f),
            Self::Job(job_id) => job_id.fmt(f),
        }
    }
}

impl FromStr for CleanupOf {
    type Err = ParseIdError;
    fn from_str(id: &str) -> Result<Self, ParseIdError> {
        let job = id.parse().map(Self::Job);
        job.or_else(|_| id.parse().map(Self::Task))
    }
}

impl From<CleanupOf> for Subject {
    fn from(of: CleanupOf) -> Self {
        match of {
            CleanupOf::Task(task_id) => Self::Task { task_id },
            CleanupOf::Job(job_id) => Self::Job { job_id },
        }
    }
}

/// One (runtime, model) choice of a tier, and the usage pool its runs draw on.
/// `pool: None` is a runtime with no usage window, such as a test runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeChoice {
    pub runtime: RuntimeName,
    pub model: String,
    pub pool: Option<PoolId>,
}

/// The user's runtime config in force for a core boot. Recorded in
/// `core.booted`, so a replay places with the config the core had.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreConfig {
    /// Per tier, the choices in the user's order (flow 5 §2.1 step 4).
    pub tiers: BTreeMap<Tier, Vec<RuntimeChoice>>,
}

impl CoreConfig {
    /// The choices of the tier. With none, no job of it is ever placed.
    #[must_use]
    pub fn choices(&self, tier: Tier) -> &[RuntimeChoice] {
        self.tiers.get(&tier).map(Vec::as_slice).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub turn_budget: u32,
    pub turn_ceiling: u32,
    pub token_budget: u64,
    pub token_ceiling: u64,
    pub result_resume_max_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    Active,
    Succeeded,
    Failed,
    Cancelled,
}

/// Why an attempt was created (flow 5 §9, `attempt.created`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttemptReason {
    First,
    Relaunch,
    Checkpoint,
    CoreRestart,
    Infra,
    Rejected,
    Unstick,
}

/// §1.3: (job kind, area, sorted required tags). Peaks are sampled per class.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TaskClass {
    pub kind: JobKind,
    pub area: String,
    pub tags: Tags,
}

/// The closed set of death causes (flow 5 §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    Usage,
    HostLost,
    RuntimeDropped,
    Network,
    CoreRestart,
    Cancelled,
    Checkpoint,
    InvalidResult,
    BudgetExceeded,
    /// A person ended the run with `core attempt kill` (F8-J10).
    Surgery,
    Unknown,
}

impl Cause {
    /// §7.3: only these count toward `RELAUNCH_MAX`.
    #[must_use]
    pub fn counts(self) -> bool {
        matches!(
            self,
            Self::InvalidResult | Self::BudgetExceeded | Self::Unknown
        )
    }

    /// J78: the attested infrastructure causes.
    #[must_use]
    pub fn is_infrastructure(self) -> bool {
        matches!(
            self,
            Self::Usage | Self::HostLost | Self::RuntimeDropped | Self::Network | Self::CoreRestart
        )
    }
}

/// Which structured signal attests a death's cause (Q2: never a log scan).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttestedBy {
    Core,
    Daemon,
    /// A typed `LimitError` in the attempt's stream.
    Runtime,
    /// The typed result's `outcome: checkpoint`.
    Result,
    /// The usage-feed check of §7.2.
    FeedCheck,
}

/// What the core asks a run to do while it runs (flow 5 §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DirectiveKind {
    Checkpoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KillReason {
    CoreRestart,
    Cancelled,
    BudgetExceeded,
    HungIdle,
    HungWall,
    Superseded,
    UsageLimit,
    Surgery,
}

impl KillReason {
    /// The cause that the daemon reports for a run it killed for this reason
    /// (§3.8), but for `surgery`, which no daemon knows. The core takes the same
    /// one when the daemon reports none (F5-J55).
    #[must_use]
    pub fn cause(self) -> Cause {
        match self {
            Self::CoreRestart => Cause::CoreRestart,
            Self::Cancelled | Self::Superseded => Cause::Cancelled,
            Self::BudgetExceeded => Cause::BudgetExceeded,
            Self::UsageLimit => Cause::Usage,
            Self::HungIdle | Self::HungWall => Cause::Unknown,
            Self::Surgery => Cause::Surgery,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RejectReason {
    RuntimeUnavailable,
    DiskFull,
    Capacity,
    WorktreeFailed,
    Other,
}

impl RejectReason {
    /// F5-J42: what the job asks for can cause these, so every host may give
    /// them. The others say something about the host alone.
    #[must_use]
    pub fn counts(self) -> bool {
        matches!(self, Self::WorktreeFailed | Self::Other)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseCause {
    Ended,
    Dead,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerOutcome {
    Finish,
    Checkpoint,
    Hold,
    FinishNeedsDecision,
}

/// How a fixer ends (F5-J120). It repairs the pull request of another row, so
/// it holds no row and asks for no decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FixerOutcome {
    Finish,
    Checkpoint,
}

/// The verdict of a `review` result (flow 5 §5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewVerdict {
    Pass,
    Notes,
    Block,
}

/// What an applied result was, per job kind: the summary `result.applied`
/// records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Applied {
    Worker { outcome: WorkerOutcome },
    Fixer { outcome: FixerOutcome },
    Research,
    Review { verdict: ReviewVerdict },
    DecisionDrafter,
    Judge { verdict: Agreement },
    Investigator,
    RedInvestigator,
}

impl Applied {
    /// How the run of a row ended. `None` for a job without one.
    pub(crate) fn of_a_row(self) -> Option<WorkerOutcome> {
        match self {
            Self::Worker { outcome } => Some(outcome),
            Self::Fixer { outcome } => Some(match outcome {
                FixerOutcome::Finish => WorkerOutcome::Finish,
                FixerOutcome::Checkpoint => WorkerOutcome::Checkpoint,
            }),
            // It has no other end.
            Self::Research | Self::RedInvestigator => Some(WorkerOutcome::Finish),
            Self::Review { .. }
            | Self::DecisionDrafter
            | Self::Judge { .. }
            | Self::Investigator => None,
        }
    }
}

/// Why the core refused a result it received (refusals 7 and flow 6 refusal 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResultRefusal {
    Schema,
    UnattestedHead,
    /// A fixer finished, and the head that its round started on is still the
    /// head of the pull request (F5-J121).
    UnmovedHead,
    /// A run that changes no code names a branch, or the daemon read one for it.
    PushedHead,
    UnknownTask,
    /// A name in it stands for no decision that a row can wait for (F2-J131).
    UnusableDecision,
    /// It asks more questions than the work of its task has left (F2-J132).
    QuestionCap,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub runtime_subtype: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub turns: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// The runtime's own estimate, in millionths of a US dollar. No rule reads it.
    pub cost_usd_micros: u64,
}

/// The daemon's `git ls-remote` read of a branch after the run (F5-J13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchAttestation {
    pub repo: RepoName,
    pub branch: String,
    pub remote_head_sha: String,
    pub read_at: Timestamp,
}

/// The head of a task's branch, as the core read it at GitHub (F5-J83).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchHead {
    pub sha: String,
    /// It has commits that the integration branch lacks, and no pull request
    /// into that branch was merged at this head.
    pub unmerged: bool,
}

// ---------- hosts ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostState {
    /// Known from `core host add`; no daemon has registered yet.
    Enrolled,
    Online,
    Suspect,
    Lost,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub major: u32,
    pub minor: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources {
    pub cores: u32,
    pub ram_mb: u64,
    pub disk_gb_free: u64,
    pub disk_gb_total: u64,
}

impl Resources {
    /// What reservations are admitted against: all cores and RAM, and the
    /// disk that was free when the daemon registered.
    #[must_use]
    pub fn capacity(self) -> Size {
        Size {
            cores_milli: self.cores.saturating_mul(1_000),
            ram_mb: self.ram_mb,
            disk_mb: self.disk_gb_free.saturating_mul(1_024),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProperties {
    pub load_ceiling_pct: Option<u32>,
    pub max_jobs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub runtime: RuntimeName,
    pub version: String,
    pub available: bool,
    pub slots: u32,
    pub probe_detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAttempt {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub pgid: i32,
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpoolCursor {
    pub boot_id: String,
    pub last_seq: u64,
}

/// An attempt whose process has ended and whose `Result` or `Death` is in
/// the daemon's spool at `(boot_id, seq)`, not yet acked (J106).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishedAttempt {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub boot_id: String,
    pub seq: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLoad {
    pub cores_used_milli: u32,
    pub ram_used_mb: u64,
    pub disk_gb_free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DispositionAction {
    Kill,
    Adopt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disposition {
    #[serde(flatten)]
    pub at: AttemptRef,
    pub action: DispositionAction,
}

// ---------- usage ----------

/// One window of a usage sample: 5 h or 7 d (§1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageWindow {
    pub used: Bp,
    pub resets_at: Option<Timestamp>,
}

impl UsageWindow {
    /// The window with a reset at most `span`, its length, after `now`. One
    /// further away gives the share 0 (flow 4 §5), as this one does.
    #[must_use]
    pub(crate) fn within(self, span: Span, now: Timestamp) -> Self {
        let resets_at = self.resets_at.map(|at| at.min(now + span));
        Self { resets_at, ..self }
    }

    /// Its reset has passed, so the use on record is that of an older window.
    #[must_use]
    pub fn has_reset(&self, now: Timestamp) -> bool {
        self.resets_at.is_some_and(|at| at <= now)
    }
}

/// Where a usage sample came from (J102).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case")]
pub enum SampleSource {
    Probe,
    JobStream {
        #[serde(flatten)]
        at: AttemptRef,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeDownReason {
    Gone,
    NoRefresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitSource {
    Runtime,
    FeedCheck,
}

/// §1.14, evaluated in this order: `stop`, `stale`, `judge`, `ok`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PoolState {
    Stop,
    Stale,
    Judge,
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RevokeOutcome {
    Revoked,
    Failed,
    /// The `dev` credential mode: revoking would log the user out (J105).
    Skipped,
}

/// What the core's `review` status says of a commit. It posts no `pending`
/// and no `error` (F6-J28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatusState {
    Success,
    Failure,
}

// ---------- STOP ----------

/// The scopes of a STOP (§1.6). The log stores the first two as a word and
/// each other one with its value, as `{"host-tag": "gpu"}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StopScope {
    /// Holds every launch.
    Hard,
    /// Holds arming (flow 6 §4, P5).
    Landing,
    /// Holds the fix rows, which no narrower scope does (F4-J84).
    Repairs,
    /// Holds the rows that require the tag, and takes every host that has it
    /// out of placement.
    HostTag(String),
    /// Holds the rows of the area, in every repo.
    Area(String),
    /// Holds the rows of exactly this class.
    TaskClass(TaskClass),
}

impl StopScope {
    /// Whether it holds what `class` launches, on any host.
    #[must_use]
    pub fn holds(&self, class: &TaskClass) -> bool {
        match self {
            Self::Hard => true,
            // A repair is told by its row and not by its class.
            Self::Landing | Self::Repairs => false,
            Self::HostTag(tag) => class.tags.contains(tag),
            Self::Area(area) => class.area == *area,
            Self::TaskClass(held) => held == class,
        }
    }
}

/// The scope as `core stop --scope` takes it.
impl fmt::Display for StopScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hard => f.write_str("hard"),
            Self::Landing => f.write_str("landing"),
            Self::Repairs => f.write_str("repairs"),
            Self::HostTag(tag) => write!(f, "host-tag={tag}"),
            Self::Area(area) => write!(f, "area={area}"),
            Self::TaskClass(TaskClass { kind, area, tags }) => {
                let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
                write!(f, "task-class={kind}:{area}:{}", tags.join(","))
            }
        }
    }
}

// ---------- landing (flow 6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LandingState {
    Open,
    Green,
    Refused,
    Armed,
    Queued,
    Merged,
    /// Merged into a branch that is not the integration branch, so the work of
    /// its row has not landed (F6-J186).
    MergedElsewhere,
    Red,
    QueueFailed,
    Conflict,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    Unknown,
}

/// What GitHub says of a merge of the head now, its `mergeStateStatus`. The
/// words are GitHub's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeState {
    /// Mergeable, and every check passes.
    Clean,
    /// Mergeable, and a check that is not required does not pass.
    Unstable,
    /// Mergeable, with pre-receive hooks.
    HasHooks,
    Blocked,
    Behind,
    Dirty,
    Draft,
    /// GitHub has not worked it out, or the observation did not record it.
    Unknown,
}

/// The conclusion of a completed check run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conclusion {
    Success,
    Skipped,
    Neutral,
    Failure,
    Cancelled,
    TimedOut,
    ActionRequired,
    Stale,
    StartupFailure,
}

impl Conclusion {
    /// Success, skipped and neutral pass, following GitHub's rule for
    /// required checks (F6-J4).
    #[must_use]
    pub fn passes(self) -> bool {
        matches!(self, Self::Success | Self::Skipped | Self::Neutral)
    }

    /// Whether the check ran and says that something is wrong with the commit.
    /// The others that do not pass were stopped or never ran, so no change of
    /// the code ends them (F6-J172).
    #[must_use]
    pub fn faults_the_commit(self) -> bool {
        matches!(self, Self::Failure | Self::TimedOut)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub required: bool,
    /// `None` while the newest run of the check has not completed.
    pub conclusion: Option<Conclusion>,
    pub run_id: Option<u64>,
}

/// Why the core turns auto-merge off on a PR (flow 6 §5, J125).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisarmReason {
    /// The head is no longer the one the core armed.
    HeadMoved,
    /// A live attempt holds the PR and may push a head nobody attested.
    LiveAttempt,
    /// Auto-merge is on with no arm of the core behind it. One ends when its
    /// row does, and while the base is not the integration branch.
    NotArmed,
    /// The core armed the head, and its repo came to require `review` before
    /// the core had a passing verdict on it (F6-J61).
    Unreviewed,
    /// GitHub could merge the head that the core armed, and did not queue it.
    /// The head is armed again (F6-J90).
    NotQueued,
    /// A landing STOP is on, and the core armed the head. It is armed again
    /// when the STOP ends (F6-J110).
    LandingStop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub state: String,
    /// When GitHub put the head in the queue, as it wrote it. It is on the clock
    /// of [`LastRemoval::Removed`]. `None` in an observation stored before v7.
    pub enqueued_at: Option<String>,
    /// The head commit GitHub names for the entry, or `None` while it names
    /// none, and in an observation stored before v3.
    pub commit_sha: Option<String>,
}

/// The last time that the merge queue let go of a PR, by GitHub's word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LastRemoval {
    /// GitHub did not say, or the observation did not record it.
    Unknown,
    Never,
    Removed {
        /// As GitHub wrote it, such as `2026-12-24T01:19:03Z`. It is on GitHub's
        /// clock, so the core compares it with nothing but another one.
        at: String,
        /// Such as `merged`, `failed_checks` or `manual`, and empty when GitHub
        /// names none. Its documentation lists no words.
        reason: String,
        /// The checks that did not pass on the commit that the queue built for
        /// the head. Empty when it built none, when GitHub does not say, and in
        /// an observation stored before v6.
        failed: Vec<Check>,
    },
}

/// Who or what took a head out of the merge queue, by GitHub's word for it (flow
/// 6 §5, F6-J181).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TakenOutBy {
    /// Somebody took it out, or emptied the queue.
    APerson,
    /// GitHub could not merge it with what was before it in the queue.
    AConflict,
    /// Its checks, or a cause that the core has no word for.
    TheQueue,
}

impl TakenOutBy {
    pub(crate) fn of(reason: &str) -> Self {
        match reason {
            "manual" | "queue_cleared" => Self::APerson,
            "merge_conflict" | "invalid_merge_commit" => Self::AConflict,
            _ => Self::TheQueue,
        }
    }
}

impl LastRemoval {
    /// The time of the removal. GitHub writes each one in UTC and in the same
    /// form, so the later one is the greater text. `Never` is before them all.
    pub(crate) fn at(&self) -> Option<&str> {
        match self {
            Self::Unknown => None,
            Self::Never => Some(""),
            Self::Removed { at, .. } => Some(at),
        }
    }

    /// Takes over from `last` what this answer leaves out (F6-J121).
    pub(crate) fn fill_from(&mut self, last: &Self) {
        match (&mut *self, last) {
            (Self::Unknown, _) => self.clone_from(last),
            (
                Self::Removed { at, failed, .. },
                Self::Removed {
                    at: last_at,
                    failed: last_failed,
                    ..
                },
            ) if at == last_at && failed.is_empty() => failed.clone_from(last_failed),
            _ => {}
        }
    }

    /// Whether a person took the head out, or emptied the queue.
    pub(crate) fn is_by_a_person(&self) -> bool {
        matches!(self, Self::Removed { reason, .. }
            if TakenOutBy::of(reason) == TakenOutBy::APerson)
    }

    /// Whether the PR left the queue because the queue merged it.
    #[must_use]
    pub fn is_merge(&self) -> bool {
        matches!(self, Self::Removed { reason, .. } if reason == "merged")
    }
}

/// The pre-check rules of flow 6 §4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrecheckRule {
    P1,
    P2,
    P3,
    P4,
    P5,
    P6,
    P7,
    P8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnlinkReason {
    ClosedUnmerged,
    MergedElsewhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptPath {
    pub path: String,
    pub reason: String,
}

// ---------- alerts ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertKind {
    InfraRequeues,
    /// Run after run of a job hands over, and none finishes (F5-J105).
    Handovers,
    Unfittable,
    /// A row or job waits with no binding on record: a fault of the core
    /// (flow 4 §6).
    FillViolation,
    /// Nothing runs, for one reason, and no end of it is known.
    Idle,
    /// Later launches keep taking the room that a row or job waits for.
    ReservationWait,
    /// A row waits for a task that ended with its work undone.
    DepDropped,
    /// A row keeps a milestone, and waits for a row of a later one (F4-J22).
    DepLaterMilestone,
    HostRejected,
    /// A host registers again and again, and no session of it lasts (F5-J91).
    HostReconnects,
    UsageStale,
    /// A task stays blocked at its relaunch cap, and no investigator is at work
    /// on it or can still start (flow 5 §7.3).
    RelaunchCap,
    PrRed,
    PrConflict,
    PrQueueFailed,
    /// An armed head whose required checks pass does not get into the merge
    /// queue (F6-J92, F6-J94).
    PrNotQueued,
    /// The lander's pre-check refuses the head (F6-J71).
    PrRefused,
    /// The core closes the pull request for a redesign, and a person can want it: no run
    /// of the core reported its head, or somebody opened it again after a close.
    PrPushed,
    /// Somebody merged the PR into a branch that is not the integration branch,
    /// and its row waits for a person (F6-J186).
    PrMergedElsewhere,
    PrUnreadable,
    /// Rows wait because GitHub does not show which files the PR changes
    /// (F4-J52).
    PrFilesUnknown,
    /// No review can judge the head (F6-J34).
    PrUnjudged,
    /// GitHub shows the opposite of the core's verdict on a PR, or the PR
    /// merged without a passing one (F6-J32).
    ReviewMismatch,
    /// The rules in force no longer name a check that the core holds for
    /// required (F6-J65).
    RulesetMismatch,
    IntegrationRed,
    CleanupKept,
    GithubStale,
    StartDeadline,
    /// A host did not report the end of a run that it was told to kill. The
    /// run may still live there (F5-J55).
    KillUnanswered,
    InputRefused,
    /// A job without a task failed at its relaunch cap (flow 11 §2, F5-J1).
    SubjectJobFailed,
    /// The same of a drafter: its decision has no draft (flow 2 §4).
    DecisionDraftFailed,
    /// A task runs on with a default that cannot be undone and that waits for
    /// the user (flow 2 §1.2).
    IrreversibleInForce,
    /// The same of a judge: its draft does not apply by itself (flow 2 §8.1).
    DecisionJudgeFailed,
    /// The tasks of a default are more than one pass can decide (F2-J94).
    DecisionDefaultTooLarge,
    /// The work of a task asked all the questions that it can (F2-J132).
    QuestionCap,
    /// A follow-up was dropped with the option that its task was for. It can report
    /// something that has nothing to do with that option (flow 2 §7.1).
    FollowUpsDropped,
    /// A task was dropped, and others had ended as a duplicate of it (F4-J107).
    DuplicatesDropped,
    /// The core closed a pull request with a task of an option that another one replaced,
    /// and a person can want it (flow 2 §7.1).
    PrClosed,
    /// Work for such an option can stay, because the task that had to undo it was dropped or
    /// had started before that work came (flow 2 §7.2).
    OptionNotUndone,
    /// Somebody opened the pull request of an ended task of such an option again (flow 2
    /// §7.2).
    PrStillOpen,
    /// An effect on GitHub keeps failing (F6-J36).
    EffectFailing,
    /// The core ended again and again, and no surgery says how that was repaired
    /// (flow 8 §5).
    RepairUnrecorded,
    /// Auto-merge cannot be turned off, so GitHub may merge a head nobody
    /// attested. The most serious alert there is (F6-J37).
    DisarmFailing,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Subject {
    Task { task_id: TaskId },
    Job { job_id: JobId },
    Host { host_id: HostId },
    Pool { pool: PoolId },
    Pr { pr: PrRef },
    Repo { repo: RepoName },
    Decision { decision_id: DecisionId },
    Core,
}

impl AlertKind {
    /// Whether the alert stands for a condition that holds over time and is
    /// cleared when it ends (`rules/alerts.rs`). The others report one
    /// occurrence and stay, but for those on a host, on a job (F6-J58) and on a
    /// decision (F2-J42), and for `duplicates-dropped` (F4-J107).
    #[must_use]
    pub fn clears(self) -> bool {
        match self {
            Self::Unfittable
            | Self::FillViolation
            | Self::Idle
            | Self::ReservationWait
            | Self::DepDropped
            | Self::DepLaterMilestone
            | Self::UsageStale
            | Self::RelaunchCap
            | Self::PrRed
            | Self::PrConflict
            | Self::PrQueueFailed
            | Self::PrNotQueued
            | Self::PrRefused
            | Self::PrPushed
            | Self::PrMergedElsewhere
            | Self::PrUnreadable
            | Self::PrFilesUnknown
            | Self::PrStillOpen
            | Self::PrUnjudged
            | Self::ReviewMismatch
            | Self::RulesetMismatch
            | Self::IntegrationRed
            | Self::CleanupKept
            | Self::GithubStale
            | Self::KillUnanswered
            | Self::HostReconnects
            | Self::IrreversibleInForce
            | Self::DecisionJudgeFailed
            | Self::QuestionCap
            | Self::EffectFailing
            | Self::RepairUnrecorded
            | Self::DisarmFailing => true,
            Self::InfraRequeues
            | Self::Handovers
            | Self::HostRejected
            | Self::StartDeadline
            | Self::InputRefused
            | Self::SubjectJobFailed
            | Self::DecisionDraftFailed
            | Self::DecisionDefaultTooLarge
            | Self::FollowUpsDropped
            | Self::DuplicatesDropped
            | Self::OptionNotUndone
            | Self::PrClosed => false,
        }
    }
}

/// A UI alert. `detail` names the instance of the condition, such as a head
/// sha, so one condition raises one alert.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Alert {
    pub kind: AlertKind,
    pub subject: Subject,
    pub detail: String,
}

// ---------- briefs (§1.15, flow 5 §6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BriefOpKind {
    Set,
    Append,
    Replace,
}

/// One op of a `brief_update` call, as the daemon sent it. The core checks
/// the field and the value's shape when it folds the call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefOp {
    pub op: BriefOpKind,
    pub field: String,
    pub value: serde_json::Value,
}

// ---------- effects on GitHub (flow 6 §2 step 5) ----------

/// The identity of an effect on GitHub: another head, attempt or token is
/// another effect, so it starts with no failure behind it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Effect {
    RepoSettings {
        repo: RepoName,
    },
    MintToken {
        at: AttemptRef,
    },
    RevokeToken {
        at: AttemptRef,
        fingerprint: String,
    },
    /// What the run of `at` left on the branch of its task (F5-J83).
    ReadBranch {
        task_id: TaskId,
        at: AttemptRef,
    },
    OpenPr {
        task_id: TaskId,
        at: AttemptRef,
    },
    Arm {
        pr: PrRef,
        head_sha: String,
    },
    Disarm {
        pr: PrRef,
    },
    /// The close of an ended task's PR (F6-J14).
    ClosePr {
        task_id: TaskId,
        pr: PrRef,
    },
    /// The status `review` on commit `sha`.
    PostStatus {
        pr: PrRef,
        sha: String,
        judgment_id: JudgmentId,
    },
}

impl Effect {
    /// A disarm is never given up (F6-J37).
    #[must_use]
    pub fn is_disarm(&self) -> bool {
        matches!(self, Self::Disarm { .. })
    }

    #[must_use]
    pub fn subject(&self) -> Subject {
        match self {
            Self::RepoSettings { repo } => Subject::Repo { repo: repo.clone() },
            Self::MintToken { at } | Self::RevokeToken { at, .. } => {
                Subject::Job { job_id: at.job_id }
            }
            Self::ReadBranch { task_id, .. } | Self::OpenPr { task_id, .. } => {
                Subject::Task { task_id: *task_id }
            }
            Self::Arm { pr, .. }
            | Self::Disarm { pr }
            | Self::ClosePr { pr, .. }
            | Self::PostStatus { pr, .. } => Subject::Pr { pr: pr.clone() },
        }
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RepoSettings { .. } => f.write_str("apply the repo settings"),
            Self::MintToken { at } => write!(f, "mint the token of {at}"),
            Self::RevokeToken { at, fingerprint } => {
                write!(f, "revoke token {fingerprint} of {at}")
            }
            Self::ReadBranch { at, .. } => {
                write!(
                    f,
                    "read what is on the branch after {at}, whose result waits"
                )
            }
            Self::OpenPr { at, .. } => write!(f, "open the pull request of {at}"),
            Self::Arm { head_sha, .. } => write!(f, "turn auto-merge on for {head_sha}"),
            Self::Disarm { .. } => {
                f.write_str("turn auto-merge off and take the head out of the merge queue")
            }
            Self::ClosePr { task_id, .. } => {
                write!(f, "close the pull request of {task_id}, which has ended")
            }
            Self::PostStatus {
                sha, judgment_id, ..
            } => write!(f, "post the review status of {judgment_id} on {sha}"),
        }
    }
}
