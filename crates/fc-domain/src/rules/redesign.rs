//! The redesign of a task that no repair can save (flow 5 §5.3, flow 2 §6). A
//! decision asks how the work goes on, and the task waits for it. The rows of the
//! option that is chosen take the place of the task.

use super::raise::new_ids;
use super::{Batch, cancelled_jobs, investigator, landing, old_rulings, repair_holds, rounds};
use crate::decision::{
    ClosedAs, Decision, DecisionSource, DecisionSubject, Whose, WordList, Words, listed,
};
use crate::event::EventBody;
use crate::ids::{DecisionId, PrRef, TaskId};
use crate::model::{
    Alert, AlertKind, BlockedReason, CloseReason, DepCause, DropReason, LandingState, Subject,
    TaskState, TransitionCause,
};
use crate::payload::{DecisionClosed, DecisionRaised, JudgmentRecorded};
use crate::state::{LandingRecord, State, Task};

pub(crate) const WAITS: TaskState = TaskState::Blocked {
    reason: BlockedReason::Redesign,
};

/// What says that no repair can save the work as it was planned.
pub(super) enum Why<'s> {
    /// An investigator of the pull request, and this is its question.
    Asked {
        found: &'s JudgmentRecorded,
        question: &'s str,
    },
    /// The pull request had as many investigators as it can get.
    Spent {
        investigators: usize,
        last: Option<&'s JudgmentRecorded>,
    },
    /// The runs of `row` die, and its investigator does not put every death down to
    /// the infrastructure.
    Deaths {
        row: &'s Task,
        found: &'s JudgmentRecorded,
    },
}

impl Why<'_> {
    /// For the alert on a pull request, while something keeps the decision away.
    pub(super) fn in_words(&self) -> String {
        match self {
            Self::Asked { found, .. } => {
                format!("it needs a redesign, says {}", found.judgment_id)
            }
            Self::Spent { investigators, .. } => format!(
                "it needs a redesign, because what {investigators} investigators found did not \
                 repair it"
            ),
            Self::Deaths { row, found } => format!(
                "it needs a redesign, because the runs of {} die and {} does not put every one of \
                 them down to the infrastructure",
                row.task_id, found.judgment_id
            ),
        }
    }

    pub(super) fn found(&self) -> Option<&JudgmentRecorded> {
        match self {
            Self::Asked { found, .. } | Self::Deaths { found, .. } => Some(found),
            Self::Spent { last, .. } => *last,
        }
    }
}

/// A task that needs a redesign now.
pub(super) struct Redesign<'s> {
    pub(super) owner: &'s Task,
    /// Its pull request that cannot land, and how much was tried on it. `None` when its
    /// own runs die.
    pub(super) pr: Option<(&'s PrRef, String)>,
    pub(super) why: Why<'s>,
}

impl Redesign<'_> {
    /// The question for a person, and what the core knows of it. A drafter writes both
    /// again, with the files of what was tried.
    fn asks(&self) -> (String, String) {
        let owner = self.owner.task_id;
        let how = format!("How does the work of {owner} go on?");
        let tried = self.pr.as_ref().map(|(pr, tried)| {
            format!("{pr}, the pull request of {owner}, is not ready to merge after {tried}. ")
        });
        let (question, why) = match &self.why {
            Why::Asked { found, question } => (
                (*question).to_owned(),
                format!(
                    "{} says that no repair of it helps, and that the task needs another plan.",
                    found.judgment_id
                ),
            ),
            Why::Spent { investigators, .. } => (
                format!("{how} Its pull request cannot merge, and no repair helped."),
                format!("What {investigators} investigators found did not repair it."),
            ),
            Why::Deaths { row, found } => (
                format!("{how} The runs that work on it end without a result, again and again."),
                format!(
                    "The runs of {} end without a result. {} does not put every one of those ends \
                     down to the infrastructure.",
                    row.task_id, found.judgment_id
                ),
            ),
        };
        let found = self.why.found().map(|found| {
            let (id, reason) = (found.judgment_id, found.judged.reason());
            format!(" What the last run found that looked into it ({id}):\n\n{reason}")
        });
        let context = [tried.unwrap_or_default(), why, found.unwrap_or_default()];
        (question, context.concat())
    }
}

/// Raises the decision about the first task that needs a redesign, and blocks the task.
/// The row that repairs its pull request ends: whatever is chosen, that pull request
/// does not land. A task of a replaced ruling is dropped instead, because the option that
/// applies now has its work (flow 2 §7.1), and so is one of a withdrawn goal (F11-J28).
pub(crate) fn raise(state: &State) -> Batch {
    let due = rounds::redesign(state).or_else(|| of_dead_runs(state));
    let dropped = due
        .as_ref()
        .and_then(|due| old_rulings::dropped(state, due.owner));
    if let Some(dropped) = dropped {
        return dropped;
    }
    let batch = due.zip(new_ids(state).next());
    batch.map_or_else(Batch::new, |(redesign, id)| raised(state, &redesign, id))
}

fn raised(state: &State, redesign: &Redesign<'_>, decision_id: DecisionId) -> Batch {
    let owner = redesign.owner;
    let (question, context) = redesign.asks();
    let cause = TransitionCause::Redesign;
    let mut out = vec![
        EventBody::DecisionRaised(DecisionRaised {
            decision_id,
            source: DecisionSource::Redesign,
            subject: Some(DecisionSubject::Task {
                task_id: owner.task_id,
            }),
            repo: owner.repo.clone(),
            question: Words::cut(&question),
            context: Words::cut(&context),
            options_seen: WordList::default(),
            raised_by: None,
            held_until: None,
        }),
        landing::transition(owner, WAITS, cause),
    ];
    for row in state.fixes_of(owner.task_id) {
        let reason = DropReason::Redesign;
        let dropped = TaskState::Dropped { reason };
        out.push(landing::transition(row, dropped, cause));
        out.extend(cancelled_jobs(state, row));
    }
    out
}

/// The first task whose own runs die because of the task. That of a fix row is for
/// `rounds::due`. A push of a person does not keep the question away, because the runs
/// die all the same. What the core knows of its pull requests can be days old after a
/// restart, and one of them can have merged since.
fn of_dead_runs(state: &State) -> Option<Redesign<'_>> {
    let mut owners = state.tasks.values().filter(|row| row.fix_of.is_none());
    owners.find_map(|row| {
        let found = investigator::found_of_the_task(state, row)?;
        let is_known = open_prs(state, row).all(|record| repair_holds::is_read(state, record));
        is_known.then_some(Redesign {
            owner: row,
            pr: None,
            why: Why::Deaths { row, found },
        })
    })
}

/// Each pull request of the row, also one that it lost by a close. Whether the core saw
/// that somebody closed it and opened it again depends on when it looked, so nothing else
/// may depend on that.
pub(super) fn prs<'s>(state: &'s State, row: &'s Task) -> impl Iterator<Item = &'s LandingRecord> {
    let records = state.landings.iter();
    records.filter(|record| record.task_id == row.task_id)
}

fn open_prs<'s>(state: &'s State, row: &'s Task) -> impl Iterator<Item = &'s LandingRecord> {
    prs(state, row).filter(|record| record.is_open())
}

/// The task that a redesign is about. `None` for a decision of another source.
fn subject<'s>(state: &'s State, decision: &Decision) -> Option<&'s Task> {
    state.tasks.get(&decision.redesign_of()?)
}

/// Closes a redesign whose task has ended: a person dropped it or merged its pull
/// request, or another option replaced the one that it was for. That of the user stays
/// open, and one with no rating yet can still become the user's (flow 2 §8.1). One that
/// another row needs stays, because that row would start without an answer.
pub(crate) fn close(state: &State) -> Batch {
    let closed = state.decisions.values().find_map(|decision| {
        let closed_as = match subject(state, decision)?.state {
            TaskState::Dropped {
                reason: DropReason::RulingReplaced { .. },
            } => ClosedAs::RulingReplaced,
            TaskState::Dropped { .. } => ClosedAs::OriginalDropped,
            TaskState::Done { .. } => ClosedAs::OriginalDone,
            TaskState::Queued { .. }
            | TaskState::Running
            | TaskState::Paused { .. }
            | TaskState::Blocked { .. } => return None,
        };
        let decision_id = &decision.asked.decision_id;
        let is_over = !decision.is_closed()
            && decision.ruling.is_none()
            && decision.whose() == Whose::Driver
            && state.rows_that_need(decision_id).next().is_none();
        is_over.then(|| {
            EventBody::DecisionClosed(DecisionClosed {
                decision_id: decision_id.clone(),
                closed_as,
            })
        })
    });
    closed.into_iter().collect()
}

/// The end of the task that the rows of an option replace, `first` the first of them,
/// and the close of its open pull requests. Nothing when the decision is about no
/// task, or when that task ended before.
pub(super) fn replaced(state: &State, decision: &Decision, first: TaskId) -> Batch {
    let Some(row) = subject(state, decision).filter(|row| row.state == WAITS) else {
        return Batch::new();
    };
    let finished_by = Some(first);
    let done = TaskState::Done { finished_by };
    let mut out = vec![landing::transition(row, done, TransitionCause::FinishedBy)];
    out.extend(landing::closes_these(
        state,
        row.task_id,
        open_prs(state, row),
        CloseReason::FinishedBy,
    ));
    out
}

/// Whether a run of the task, or of a repair of its pull request, says that it left the
/// branch at the head. Any other head can be the work of a person.
fn is_of_a_run(state: &State, row: &Task, record: &LandingRecord) -> bool {
    let jobs = row.jobs.iter().filter_map(|id| state.jobs.get(id));
    let own = jobs.flat_map(|job| &job.attempts);
    let of_repairs = state.fix_runs_of(row.task_id).map(|(.., run)| run);
    let mut runs = own.chain(of_repairs);
    runs.any(|run| run.reported_head_sha.as_ref() == Some(&record.head_sha))
}

/// What a person reads of a redesign whose task has ended while no other row needs the
/// answer. A question of the driver closes by itself then.
pub(crate) fn needed_by_nobody(id: &DecisionId) -> String {
    format!(
        "So no task needs an answer to {id}. Only the user can withdraw it: `core decision \
         withdraw {id} --reason <why>`"
    )
}

/// Why a person can want a pull request of the row that the core closes.
pub(super) fn why_wanted(state: &State, row: &Task, record: &LandingRecord) -> Option<String> {
    if record.head_sha.is_empty() {
        // Before GitHub shows a pull request that was linked, nobody knows its head.
        None
    } else if !is_of_a_run(state, row, record) {
        Some(format!(
            "no run of {} or of its repairs reported {}, so it can be the work of a person",
            row.task_id, record.head_sha
        ))
    } else {
        let again = "somebody opened this pull request again after a close";
        is_reopened(row, record).then(|| again.to_owned())
    }
}

/// Whether the row lost the pull request by a close. One that is open was then opened
/// again.
fn is_reopened(row: &Task, record: &LandingRecord) -> bool {
    !row.prs.contains(&record.pr)
}

/// A pull request that the answer to a redesign closes.
pub struct ToClose<'s> {
    pub record: &'s LandingRecord,
    /// Its head can be the work of a person, as one that GitHub has not shown can be.
    pub is_a_push: bool,
    /// The task lost it by a close, and somebody opened it again.
    pub is_reopened: bool,
}

impl State {
    /// What a task waits for while a decision asks how its work goes on. `None` for any
    /// other task.
    #[must_use]
    pub fn redesign_wait(&self, task: &Task) -> Option<String> {
        let decisions = || self.decisions_in_words(&self.unmet_needs(task));
        (task.state == WAITS).then(|| format!("waits for {}", decisions()))
    }

    /// The task of an open redesign that has ended, with the rows that still need the
    /// answer. `None` once an option was chosen, also when that default is suspended.
    pub(crate) fn outlived(&self, decision: &Decision) -> Option<(TaskId, Vec<TaskId>)> {
        let ended = subject(self, decision).filter(|row| row.state.is_terminal())?;
        let is_open = !decision.is_closed() && decision.ruling.is_none();
        let rows = self.rows_that_need(&decision.asked.decision_id);
        is_open.then(|| (ended.task_id, rows.map(|row| row.task_id).collect()))
    }

    /// The open pull requests of the task of a redesign, which an answer closes.
    pub fn closed_by_an_answer(&self, decision: &Decision) -> impl Iterator<Item = ToClose<'_>> {
        let row = subject(self, decision).filter(|row| row.state == WAITS);
        row.into_iter().flat_map(move |row| {
            open_prs(self, row).map(move |record| ToClose {
                record,
                is_a_push: !is_of_a_run(self, row, record),
                is_reopened: is_reopened(row, record),
            })
        })
    }
}

/// Whether an option would close a pull request with a head that can be the work of a
/// person, or one that a person opened again. Only a person chooses that.
pub(super) fn undoes_a_person(state: &State, decision: &Decision) -> bool {
    let mut closed = state.closed_by_an_answer(decision);
    closed.any(|it| it.is_a_push || it.is_reopened)
}

/// Each pull request that the core closes for a redesign although a person can want it:
/// no run of the core reported its head, or somebody opened it again after a close. It
/// stands until the answer, and then until the rows of the option have ended.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let about = state.decisions.values();
    let about = about.filter_map(|decision| Some((decision, subject(state, decision)?)));
    about.flat_map(move |(decision, row)| {
        prs(state, row).filter_map(move |record| {
            let why = why_wanted(state, row, record)?;
            let what = what_becomes_of(state, decision, row, record)?;
            Some(Alert {
                kind: AlertKind::PrPushed,
                subject: Subject::Pr {
                    pr: record.pr.clone(),
                },
                detail: format!("{why}. {what}"),
            })
        })
    })
}

fn what_becomes_of(
    state: &State,
    decision: &Decision,
    row: &Task,
    record: &LandingRecord,
) -> Option<String> {
    let (id, owner, branch) = (&decision.asked.decision_id, row.task_id, row.branch());
    if row.state == WAITS {
        return record.is_open().then(|| {
            format!(
                "{owner} waits for decision {id}, which asks how its work goes on. The core lands \
                 nothing of this pull request before that, and closes it once an option is chosen. \
                 The branch {branch} stays. The tasks of the option read the note of the answer, so \
                 name this head there if they have to use it"
            )
        });
    }
    let is_closed = record.state == LandingState::Closed && record.closed_at.is_some();
    let done = if is_closed { "closed" } else { "closes" };
    let (rows, cause) = state.successors(row)?;
    if cause == DepCause::RulingReplaced {
        return None;
    }
    let at_work = |id: &&TaskId| {
        let row = state.tasks.get(*id);
        row.is_some_and(|row| !row.state.is_terminal())
    };
    let rows: Vec<&TaskId> = rows.iter().filter(at_work).collect();
    let is_told = !rows.is_empty() && (is_closed || record.close_requested().is_some());
    is_told.then(|| {
        format!(
            "The core {done} the pull request, because decision {id} is answered and other tasks go \
             on with the work of {owner}: {}. They know of this head only if that answer names it. \
             The branch {branch} stays. Once the pull request is closed, you can open it again on \
             GitHub, and the core leaves it open",
            listed(rows.iter())
        )
    })
}
