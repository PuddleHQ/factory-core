//! The file with the task of a pull request, for the runs that review it or repair
//! it. The text of a task can say more than its runs were to do: a person chose an
//! option, a question is open, or a part is the work of another task. The file says
//! that too, or those runs would work against a question or its answer (flow 2 §3,
//! F2-J142).

use super::files::whose;
use super::prompt::{QUOTE, options, quote};
use fc_domain::State;
use fc_domain::decision::Decision;
use fc_domain::ids::DecisionId;
use fc_domain::model::{DirectRepair, TaskSource};
use fc_domain::state::Task;
use fc_domain::surgery::Surgery;
use fc_proto::link;

/// The most bytes of each of the parts after the task. The largest set of files of a
/// fixer has room for four of them and no more (`fc_proto::checkout`). A fifth, the
/// surgeries, comes only with the text of a bug that the core wrote, which is short. A
/// longer part loses its end, and says how much. Of too long options or surgeries each
/// is cut.
const PART_MAX: usize = 30 * 1024;
/// The least of a surgery that is shown: its id, how far it is, and a note of the cut.
const SURGERY_MIN: usize = 300;
/// The most bytes of one question or one other task in those parts, before its lines
/// are marked.
const ENTRY_MAX: usize = 2_000;

/// The content of `task.txt` (flow 5 §3.10, F5-J45). `what` says what the task is to
/// the reader. The text can come from the result of another worker.
pub(super) fn task_file(state: &State, task: &Task, what: &str) -> String {
    format!(
        "{}, {what}. {}\n\ntitle:\n{}text:\n{}{}",
        task.task_id,
        whose("text of the task"),
        quote(&task.title),
        quote(&task.text),
        beyond_its_text(state, task).unwrap_or_default(),
    )
}

/// What the text of the task does not say.
pub(super) fn beyond_its_text(state: &State, task: &Task) -> Option<String> {
    let chosen = options(state.chosen_for(task), PART_MAX).map(|(_, texts)| {
        format!(
            "\n## Chosen for this task\n\nAn option here goes before the text of the task. {texts}"
        )
    });
    let of_others = options(state.chosen_for_others(task), PART_MAX).map(|(_, texts)| {
        format!(
            "\n## Chosen for other tasks\n\nOther tasks of the same work asked these questions, and \
             what an option here asks for is their work. Where this task meets the same question, \
             the option holds for it too. {texts}"
        )
    });
    let questions = part(state.unanswered_questions(task).map(question));
    let questions = questions.map(|texts| {
        format!(
            "\n## Questions without an answer\n\nThe runs of this task asked them. The lines that \
             start with `{QUOTE}` quote those runs.\n\n{texts}"
        )
    });
    let parts = [
        surgeries(state, task),
        chosen,
        of_others,
        questions,
        left_to_others(state, task),
    ];
    let parts: String = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then_some(parts)
}

/// What each run with a shell is told whose work began with the bug of a surgery.
pub(super) const HANDS_OFF: &str = "do not touch the running factory: not its processes, its \
    database, its files, or its `core` commands";

/// The surgeries for the fault of the task, the newest first: how far each is, and
/// what a later one adds to the text. `None` for a task that is no bug of a surgery.
pub(super) fn surgeries(state: &State, task: &Task) -> Option<String> {
    let mut known: Vec<String> = state.surgeries_for(task).map(surgery).collect();
    known.reverse();
    if known.is_empty() {
        return None;
    }
    // As for the options: a long one takes no other one out.
    if known.iter().map(String::len).sum::<usize>() > PART_MAX {
        let share = (PART_MAX / known.len()).max(SURGERY_MIN);
        for one in &mut known {
            // The note of a cut is shorter than the room that it gets, so a line end fits.
            link::cut(one, share);
            if !one.ends_with('\n') {
                one.push('\n');
            }
        }
    }
    let texts = part(known.into_iter())?;
    Some(format!(
        "\n## Surgery on the factory\n\nA person or the driver works on the running factory \
         itself to get over this fault. That is not the work of this task. Change this repository, \
         and {HANDS_OFF}. The lines that start with `{QUOTE}` quote who did it.\n\n{texts}"
    ))
}

/// What the worker of `task` reads of surgeries: those for its fault, or, when its work
/// only began with one, that this one is not its work (F8-J22).
pub(super) fn surgeries_for_a_worker(state: &State, task: &Task) -> Option<String> {
    surgeries(state, task).or_else(|| {
        state.began_with_a_surgery(task).then(|| {
            format!(
                "\n## Surgery on the factory\n\n{} comes from a fault that needed a surgery on the \
                 running factory. A person or the driver does that, and it is not the work of this \
                 task. Change this repository, and {HANDS_OFF}.\n",
                task.task_id
            )
        })
    })
}

/// What was tried and done comes last, because it can be the longest and loses its end
/// first.
fn surgery(surgery: &Surgery) -> String {
    let id = surgery.surgery_id;
    let stands = match &surgery.closed {
        None => "is still open".to_owned(),
        Some(closed) => format!("ended as `{}`", super::wire_name(closed.outcome)),
    };
    let detail = match &surgery.closed {
        Some(closed) if !closed.detail.is_empty() => {
            format!("  How it ended:\n{}", quote(&closed.detail))
        }
        _ => String::new(),
    };
    if !surgery.is_same_fault {
        return format!("- {id} {stands}. The task above has its reason.\n{detail}");
    }
    let part = |heading: &str, text: &str| match text {
        "" => String::new(),
        text => format!("  {heading}:\n{}", quote(text)),
    };
    let by_hand = surgery.repair.as_ref().map(DirectRepair::told);
    format!(
        "- {id} was opened later for the same fault, and {stands}. Its reason:\n{}{detail}{}{}",
        quote(&surgery.reason),
        part("What was tried before it", &surgery.tried),
        part("What was done by hand", &by_hand.unwrap_or_default())
    )
}

/// The tasks that got a part of this one.
pub(super) fn left_to_others(state: &State, task: &Task) -> Option<String> {
    let texts = part(state.left_to_others(task).map(|row| other(state, row)))?;
    Some(format!(
        "\n## Left to other tasks\n\nThese parts are the work of other tasks, and not of this one. \
         The lines that start with `{QUOTE}` quote the runs that wrote them.\n\n{texts}"
    ))
}

fn part(entries: impl Iterator<Item = String>) -> Option<String> {
    let mut texts: String = entries.collect();
    link::cut(&mut texts, PART_MAX);
    (!texts.is_empty()).then_some(texts)
}

fn question((decision, is_closed): (&Decision, bool)) -> String {
    let asked = &decision.asked;
    let stands = if is_closed {
        "was closed, and no answer comes"
    } else {
        "waits for its answer"
    };
    let text = entry(&asked.question);
    format!("- {} {stands}:\n{text}", asked.decision_id)
}

/// A row that waited for a decision has the whole text of the task, and it does what
/// this one leaves out. A reader must not take the whole text for that.
fn other(state: &State, row: &Task) -> String {
    let needs = state.unmet_needs(row);
    // An old log can hold any text of a run in the place of an id.
    let named = |need: &DecisionId| {
        let known = state.decisions.get(need);
        let unknown = "a decision that the core does not know";
        known.map_or(unknown, |it| it.asked.decision_id.0.as_str())
    };
    let needs: Vec<&str> = needs.iter().map(named).collect();
    let waits = if needs.is_empty() || row.state.is_terminal() {
        String::new()
    } else {
        format!(", which waits for the answer to {}", needs.join(", "))
    };
    let head = format!("- {} ({}){waits}", row.task_id, super::wire_tag(&row.state));
    if matches!(row.source, TaskSource::NeedsDecision { .. }) {
        return format!("{head}: it goes on with this task, and does what is not done yet.\n");
    }
    let text = entry(&format!("{}\n\n{}", row.title, row.text));
    format!("{head}:\n{text}")
}

fn entry(text: &str) -> String {
    let mut text = text.to_owned();
    link::cut(&mut text, ENTRY_MAX);
    quote(&text)
}
