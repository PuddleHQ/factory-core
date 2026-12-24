//! The prompt of a worker, and what the prompts and files of every kind share.

use fc_domain::brief::{Brief, LastFailure};
use fc_domain::state::Task;
use fc_proto::link;

/// The most bytes of a brief in a prompt (F5-J92). What a job writes in it has
/// at most `BRIEF_MAX_BYTES`. The rest are texts of a daemon that the core
/// keeps in it, such as a path or the errors of the last attempt.
const BRIEF_SHOWN_MAX: usize = link::DAEMON_MSG_MAX;

/// The prompt of a worker attempt: the task, its brief so far and, for an
/// unstick, the driver's reason.
#[must_use]
pub fn render_prompt(task: &Task, brief: &Brief) -> String {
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
         `git rev-parse HEAD` prints.\n\n## Brief\n\n{brief}\n{unstick}",
        task.task_id, task.title, task.text,
    )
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
