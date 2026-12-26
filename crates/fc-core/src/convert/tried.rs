//! What was tried on the task that a redesign replaces, for the runs that write and
//! judge its options (flow 2 §4, flow 5 §5.3).

use super::drafter::{LISTED_QUESTION_MAX, Order};
use super::files::whose;
use super::fixer::runs_of;
use super::investigator::{ended_as, name_of, verdicts_on};
use super::prompt::quote;
use super::{red, wire_name};
use fc_domain::JobId;
use fc_domain::decision::Decision;
use fc_domain::model::{FixOf, TaskSource};
use fc_domain::state::{LandingRecord, State, Task};
use fc_proto::link;
use std::collections::BTreeSet;

/// The most bytes of the file. A drafter has seven other files of at most
/// [`super::files::FILE_MAX`], so all of them stay below
/// `fc_proto::checkout::FILES_BYTES_MAX`.
const TRIED_MAX: usize = 256 * 1024;

/// The runs of the task that are listed. A person can start a task again for ever.
const RUNS_MAX: usize = 40;

/// The verdicts on deaths that are told, and the redesigns before this one.
const TOLD_MAX: usize = 10;

/// The parts that a limit keeps short come first, and the newest entry of each. So a cut
/// takes the oldest repairs. `None` for a decision that is no redesign.
pub(super) fn tried_file(order: Order<'_>) -> Option<String> {
    let task = order.replaced()?;
    let state = order.state;
    let mut text = format!(
        "What was tried on {}. {}\n\n{}{}{}{}",
        task.task_id,
        whose("text of a run, of a person or of GitHub"),
        looked_into(state, task),
        earlier_redesigns(state, task),
        own_runs(state, task),
        pull_requests(state, order.decision, task),
    );
    link::cut(&mut text, TRIED_MAX);
    Some(text)
}

fn pull_requests(state: &State, decision: &Decision, task: &Task) -> String {
    let own = state.landings.iter().rev();
    let own = own.filter(|record| record.task_id == task.task_id);
    let told: Vec<String> = own
        .map(|record| told_of(state, decision, task, record))
        .collect();
    if told.is_empty() {
        format!("{} has no pull request.\n\n", task.task_id)
    } else {
        told.concat()
    }
}

fn told_of(state: &State, decision: &Decision, task: &Task, record: &LandingRecord) -> String {
    let (pr, branch, head) = (&record.pr, task.branch(), &record.head_sha);
    let mut open = state.closed_by_an_answer(decision);
    let to_close = open.find(|it| it.record.pr == *pr);
    let at = if head.is_empty() {
        "a head that GitHub has not shown yet"
    } else {
        &format!("the head {head}")
    };
    let then = to_close.map_or_else(String::new, |to_close| {
        let push = if to_close.is_a_push {
            " No run of the factory reported that head, so it can be the work of a person."
        } else {
            ""
        };
        let again = if to_close.is_reopened {
            " Somebody closed it before, and opened it again."
        } else {
            ""
        };
        format!(" Any option closes it, and the branch stays.{again}{push}")
    });
    let rows: Vec<(&Task, &FixOf)> = state
        .tasks
        .values()
        .filter_map(|row| Some((row, row.fix_of.as_ref()?)))
        .filter(|(row, fix)| fix.pr_ref() == *pr && runs_of(state, row).next().is_some())
        .collect();
    let after = rows.iter().skip(1).map(|(_, fix)| Some(*fix));
    let after = after.chain([None]);
    let told = rows.iter().zip(after);
    let told =
        told.map(|((row, fix), after)| format!("{}\n", red::told_of(state, row, fix, after)));
    let mut told: Vec<String> = told.collect();
    told.reverse();
    let rounds = if told.is_empty() {
        "No repair of it ran.\n\n".to_owned()
    } else {
        format!("Each repair of it, newest first:\n\n{}", told.concat())
    };
    format!(
        "==== {pr}, from the branch {branch} ====\n\nIt is {} at {at}.{then}\n{rounds}",
        wire_name(record.state)
    )
}

/// The verdicts on the runs that died, those of its repairs included.
fn looked_into(state: &State, task: &Task) -> String {
    let repairs = state.tasks.values().filter(|row| {
        let of = row.fix_of.as_ref().map(|fix| fix.task_id);
        of == Some(task.task_id)
    });
    let jobs = repairs.chain([task]).flat_map(|row| &row.jobs);
    let jobs: BTreeSet<JobId> = jobs.copied().collect();
    let mut told = verdicts_on(state, |job_id| jobs.contains(&job_id));
    told.truncate(TOLD_MAX);
    if told.is_empty() {
        return String::new();
    }
    format!(
        "==== Why its runs died, by the runs that looked into it, newest first ====\n\n{}\n",
        told.join("\n")
    )
}

/// The decisions that led to this task, each a redesign of the task before.
fn earlier_redesigns(state: &State, task: &Task) -> String {
    let mut told = String::new();
    let mut row = Some(task);
    for _ in 0..TOLD_MAX {
        let Some((entry, before)) = row.and_then(|row| came_from(state, row)) else {
            break;
        };
        told.push_str(&entry);
        row = before;
    }
    if told.is_empty() {
        return told;
    }
    format!("==== The redesigns before this one, newest first ====\n\n{told}")
}

/// The redesign that made the row, and the task that it replaced.
fn came_from<'s>(state: &'s State, row: &Task) -> Option<(String, Option<&'s Task>)> {
    let TaskSource::Decision { decision_id, .. } = &row.source else {
        return None;
    };
    let decision = state.decisions.get(decision_id)?;
    let before = decision.redesign_of()?;
    let short = |text: &str| {
        let mut text = text.to_owned();
        link::cut(&mut text, LISTED_QUESTION_MAX);
        quote(&text)
    };
    let chosen = decision.ruled_option().map_or_else(String::new, |(_, it)| {
        format!(
            "the option that was chosen:\n{}{}",
            short(&it.title),
            short(&it.summary)
        )
    });
    let entry = format!(
        "{decision_id} replaced {before}, and {} is of the option that was chosen. It asked:\n{}{chosen}\n",
        row.task_id,
        short(&decision.asked.question),
    );
    Some((entry, state.tasks.get(&before)))
}

fn own_runs(state: &State, task: &Task) -> String {
    let runs: Vec<String> = runs_of(state, task)
        .map(|(job, run)| format!("{}: {}\n", name_of(job, run), ended_as(run)))
        .collect();
    let left_out = match runs.len().saturating_sub(RUNS_MAX) {
        0 => String::new(),
        n => format!("{n} older ones are left out.\n"),
    };
    let listed: String = runs.into_iter().rev().take(RUNS_MAX).collect();
    format!(
        "==== The runs of {}, newest first ====\n\n{listed}{left_out}\n",
        task.task_id
    )
}
