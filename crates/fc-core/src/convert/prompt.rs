//! The prompt of a worker, and what the prompts and files of every kind share.

use fc_domain::brief::{Brief, LastFailure};
use fc_domain::decision::{Decision, Person, Ruling, RulingSource};
use fc_domain::state::{State, Task};
use fc_proto::link;

/// The most bytes of a brief in a prompt (F5-J92). What a job writes in it has
/// at most `BRIEF_MAX_BYTES`. The rest are texts of a daemon that the core
/// keeps in it, such as a path or the errors of the last attempt.
const BRIEF_SHOWN_MAX: usize = link::DAEMON_MSG_MAX;

/// The most bytes of the decisions in a prompt. One decision always fits: its
/// draft has at most `DECISION_ENTRY_MAX` bytes as JSON, and the marks of its
/// lines add at most half of that.
const DECISIONS_SHOWN_MAX: usize = 256 * 1024;

/// The prompt of a worker attempt: the task, the options that it follows, its
/// brief so far and, for an unstick, the driver's reason.
#[must_use]
pub fn render_prompt(state: &State, task: &Task, brief: &Brief) -> String {
    let decisions = decisions(state, task);
    let brief = brief_json(brief, BRIEF_SHOWN_MAX);
    let branch = task.branch();
    let unstick = task
        .unstuck_for
        .as_ref()
        .map_or_else(String::new, |reason| format!("\n## Unstick\n\n{reason}\n"));
    format!(
        "# {}: {}\n\n{}\n\nWork on the branch {branch}, which is checked out here. Commit and push \
         after each verified step with `git push`. Do not open a pull request: the factory opens \
         it from the pushed branch.\n\nWhen the work is pushed, return the structured result: \
         `outcome` is `finish`, `branch.name` is {branch} and `branch.head_sha` is what \
         `git rev-parse HEAD` prints.\n\n{decisions}## Brief\n\n{brief}\n{unstick}",
        task.task_id, task.title, task.text,
    )
}

/// What was decided on the questions that the row waited for, or nothing when it
/// waited for none: each ruling that a launch of the row followed (F2-J17). A
/// mark can suspend one after that, and an `unstick` still launches the row.
///
/// A run wrote the option and a person the note, so both are quoted (F2-J62).
fn decisions(state: &State, task: &Task) -> String {
    let followed = task.ran_with.iter().filter_map(|named| state.ruling(named));
    let shown: Vec<Shown<'_>> = followed.filter_map(shown).collect();
    if shown.is_empty() {
        return String::new();
    }
    let ids: Vec<&str> = shown.iter().map(|shown| shown.id).collect();
    let ids = ids.join(", ");
    let person = if shown.iter().any(|shown| shown.has_note) {
        " and the person who wrote the note"
    } else {
        ""
    };
    let texts: Vec<String> = shown.into_iter().map(|shown| shown.text).collect();
    let mut texts = texts.join("\n");
    link::cut(&mut texts, DECISIONS_SHOWN_MAX);
    format!(
        "## Decisions\n\nThis task depends on {ids}. Do what the task above asks, and build on the \
         option that is given here and on no other one. The lines that start with `{QUOTE}` quote \
         the run that wrote the option{person}.\n\n{texts}\n"
    )
}

/// A decision in a prompt.
struct Shown<'a> {
    id: &'a str,
    text: String,
    has_note: bool,
}

fn shown<'a>((decision, ruling): (&'a Decision, &Ruling)) -> Option<Shown<'a>> {
    let entry = &decision.drafts.get(&ruling.draft_no)?.entry;
    let option = entry.option(&ruling.option_id)?;
    let (how, note) = match &ruling.source {
        RulingSource::Default { .. } => ("applied by default", None),
        RulingSource::Answer { by, note } => match by {
            Person::User => ("chosen by the user", note.as_ref()),
            Person::Driver => ("chosen by the driver", note.as_ref()),
        },
    };
    let (id, title) = (&option.id, &option.title);
    let again = if ruling.suspended {
        "The user is deciding this again.\n\n"
    } else {
        ""
    };
    let mut text = format!(
        "### {}\n\n{again}The question:\n\n{}\nThe option, {how}:\n\n{}",
        decision.asked.decision_id,
        quote(&entry.question),
        quote(&format!("{id}: {title}\n\n{}", option.summary)),
    );
    if let Some(note) = note {
        text.push_str("\nThe note of the person who chose it:\n\n");
        text.push_str(&quote(note));
    }
    Some(Shown {
        id: &decision.asked.decision_id.0,
        text,
        has_note: note.is_some(),
    })
}

/// The brief as a run reads it, in at most about `max` bytes.
pub(super) fn brief_json(brief: &Brief, max: usize) -> String {
    let mut json = serde_json::to_string_pretty(brief).unwrap_or_default();
    link::cut(&mut json, max);
    json
}

/// The content of the file that tells a relaunched run why its last attempt
/// left no valid result (flow 5 §7.1, `Worktree.last_failure`). The errors
/// quote what the last run returned, so this text is in no prompt.
#[must_use]
pub(super) fn last_failure_file(failure: &LastFailure) -> String {
    let mut lines = vec![failure.kind.as_str()];
    lines.extend(failure.schema_errors.iter().map(String::as_str));
    format!("{}\n", lines.join("\n"))
}

/// What each line of somebody else's text starts with in a file for a run.
/// So no such text can pass for a line of the core's, whatever it holds.
pub(super) const QUOTE: &str = "| ";

/// `text` with [`QUOTE`] before each line. Every character that can end a
/// line for some reader ends one here. The other control characters are left
/// out: with a NUL in it, a file is binary for the tools of the run.
pub(super) fn quote(text: &str) -> String {
    let ends_line = |c: char| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let is_shown = |c: &char| *c == '\t' || !c.is_control();
    let mut out = String::new();
    for line in text.replace("\r\n", "\n").split(ends_line) {
        out.push_str(QUOTE);
        out.extend(line.chars().filter(is_shown));
        out.push('\n');
    }
    out
}
