//! Each surgery on the factory files a bug (flow 8 §7.1).

use super::Batch;
use crate::decision::listed;
use crate::event::EventBody;
use crate::ids::{Tags, TaskId};
use crate::line::{quote, shown_lines};
use crate::model::{DirectRepair, EvidenceFrom, Footprint, Priority, TaskKind, TaskSource};
use crate::payload::{TaskCreated, TaskEvidenceAdded};
use crate::state::State;
use crate::surgery::Surgery;

/// The most characters of the reason in the title of a bug.
const TITLE_MAX: usize = 80;

/// The bug of each surgery that has none yet, in the pass that opened it. One that a
/// person added to a bug that ended before a run knew of it gets a bug too, in the
/// pass of that end.
pub(crate) fn bugs(state: &State) -> Batch {
    let file = |surgery: &Surgery| {
        if surgery.is_same_fault {
            evidence(surgery, surgery.bug_task)
        } else {
            EventBody::TaskCreated(bug(surgery, surgery.bug_task, ""))
        }
    };
    let new: Batch = state.unfiled_surgeries().map(file).collect();
    if new.is_empty() { again(state) } else { new }
}

/// One bug for all the surgeries that were added to the same one, or to a row that took
/// over its text.
fn again(state: &State) -> Batch {
    let mut unread = state.unread_surgeries();
    let Some(first) = unread.next() else {
        return Batch::new();
    };
    let (ended, bug_task) = (first.bug_task, state.next_task_id());
    let went_to = state.followed_by(ended).split_off(1);
    let went_to = if went_to.is_empty() {
        String::new()
    } else {
        format!(
            " Its work went to {}. Look at that too, and do nothing twice.",
            listed(went_to.iter())
        )
    };
    let before = format!(
        " {ended} was about the same fault. It ended before a run of it could read of this surgery, \
         so look at what it did first.{went_to}"
    );
    let others = unread.filter(|surgery| state.is_one_bug(surgery.bug_task, ended));
    std::iter::once(EventBody::TaskCreated(bug(first, bug_task, &before)))
        .chain(others.map(|surgery| evidence(surgery, bug_task)))
        .collect()
}

fn evidence(surgery: &Surgery, bug_task: TaskId) -> EventBody {
    EventBody::TaskEvidenceAdded(TaskEvidenceAdded {
        task_id: bug_task,
        from: EvidenceFrom::Surgery {
            surgery_id: surgery.surgery_id,
        },
        evidence: [surgery.reason.clone(), surgery.tried.clone()]
            .into_iter()
            .chain(surgery.repair.as_ref().map(DirectRepair::told))
            .filter(|text| !text.is_empty())
            .collect(),
    })
}

/// A part of the text of a bug, or nothing when the person said nothing.
fn section(heading: &str, text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    format!("\n\n{heading}:\n\n{}", quoted(text))
}

/// What a person typed, as the files of a run quote it.
fn quoted(text: &str) -> String {
    let quoted = quote(text.trim_end());
    quoted.trim_end_matches('\n').to_owned()
}

fn bug(surgery: &Surgery, task_id: TaskId, before: &str) -> TaskCreated {
    let id = surgery.surgery_id;
    let first_line = shown_lines(surgery.reason.trim()).into_iter().next();
    let cut: String = first_line
        .iter()
        .flat_map(|line| line.chars())
        .take(TITLE_MAX)
        .collect();
    TaskCreated {
        task_id,
        repo: surgery.repo.clone(),
        title: format!("The factory needed surgery {id}: {cut}"),
        text: format!(
            "The factory did not get over this fault by itself, and the surgery {id} was opened for \
             it. Find the cause in this repository and fix it, so that the fault needs no surgery \
             again.{before} The lines that start with `| ` quote who opened it.{}{}{}",
            section("The fault", &surgery.reason),
            section("What was tried before the surgery", &surgery.tried),
            section(
                "The core took no commands, so somebody repaired it by hand. What was done",
                &surgery
                    .repair
                    .as_ref()
                    .map_or_else(String::new, DirectRepair::told)
            )
        ),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint::default(),
        required_tags: Tags::new(),
        deps: Vec::new(),
        needs: Vec::new(),
        source: TaskSource::Surgery { surgery_id: id },
        fix_of: None,
        rulings: Vec::new(),
        covers: Vec::new(),
        fault_of: None,
    }
}
