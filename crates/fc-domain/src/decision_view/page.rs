//! A page: its lines, how long it can be, and the list of questions.

use super::parts::state_in_words;
use super::{Line, Question, Reader, Sort, TASKS_NAMED, View, Which};
use crate::decision::{Decision, DecisionState, listed};
use crate::ids::{DecisionId, TaskId, Timestamp};
use crate::knobs;
use crate::state::State;
use std::cmp::Reverse;

/// The most bytes of a question in a list, and of the title of a task.
pub(super) const TITLE_MAX: usize = 300;
/// The most bytes of a text. Only a text of a draft can have more, and
/// `--draft` prints it whole.
pub(super) const TEXT_MAX: usize = knobs::DECISION_TEXT_MAX;
/// Which command prints the rest of what somebody wrote of a task. No other text
/// can be cut before a decision has a draft.
pub(super) const IN_STATUS: &str = "`core status` prints the whole text";
/// The most bytes of a page: half of the 4 MiB that a gRPC client takes.
const PAGE_MAX: usize = 2 * 1024 * 1024;
/// The most bytes that a line needs in the message beside its text.
const LINE_FRAME: usize = 16;
const LISTS_ALL: &str = "`core decision list --all` prints every one";

pub(super) struct Page<'a> {
    pub(super) state: &'a State,
    pub(super) reader: Reader,
    /// Leaves nothing of a text or of a list out.
    pub(super) whole: bool,
    /// Shows a draft as it was posted: each new task with all of its fields, and nothing of
    /// what became of an option since.
    pub(super) as_posted: bool,
    /// How a person gets what is left out of a text.
    pub(super) rest: String,
    lines: Vec<Line>,
}

impl<'a> Page<'a> {
    pub(super) fn new(state: &'a State, reader: Reader) -> Self {
        Self {
            state,
            reader,
            whole: false,
            as_posted: false,
            rest: IN_STATUS.to_owned(),
            lines: Vec::new(),
        }
    }

    /// The page, with its last lines left out when it is too large to send.
    pub(super) fn done(mut self) -> Vec<Line> {
        let size = |line: &Line| line.text().len() + LINE_FRAME;
        let mut room = PAGE_MAX;
        let fits = self.lines.iter().take_while(|line| {
            let left = room.checked_sub(size(line));
            room = left.unwrap_or_default();
            left.is_some()
        });
        let left_out = self.lines.split_off(fits.count());
        if !left_out.is_empty() {
            let bytes: usize = left_out.iter().map(|line| line.text().len()).sum();
            self.say(format!(
                "{} more lines with {bytes} bytes are left out. `core decision show <id> --draft \
                 <number>` prints one draft.",
                left_out.len()
            ));
        }
        self.lines
    }

    pub(super) fn say(&mut self, line: impl Into<String>) {
        self.lines.push(Line::Core(line.into()));
    }

    pub(super) fn at_terminal(&mut self, line: impl Into<String>) {
        self.lines.push(Line::Terminal(line.into()));
    }

    pub(super) fn command(&mut self, command: &str) {
        self.lines.push(Line::Command(format!("    {command}")));
    }

    pub(super) fn blank(&mut self) {
        self.say("");
    }

    pub(super) fn quote(&mut self, text: &str) {
        let rest = self.rest.clone();
        self.quote_up_to(TEXT_MAX, text, &rest);
    }

    /// `rest` says where a person reads what is left out. It is empty when no command
    /// prints that.
    pub(super) fn quote_up_to(&mut self, most: usize, text: &str, rest: &str) {
        let most = if self.whole { text.len() } else { most };
        let (shown, left_out) = text.split_at(text.floor_char_boundary(most));
        let lines = shown.trim_end().split('\n');
        let lines = lines.map(|line| Line::Quote(line.trim_end_matches('\r').to_owned()));
        self.lines.extend(lines);
        if !left_out.is_empty() {
            let bytes = match left_out.len() {
                1 => "1 more byte is".to_owned(),
                n => format!("{n} more bytes are"),
            };
            let rest = if rest.is_empty() {
                String::new()
            } else {
                format!(" {rest}.")
            };
            self.say(format!("  {bytes} left out.{rest}"));
        }
    }

    pub(super) fn task(&mut self, task_id: TaskId) {
        let Some(task) = self.state.tasks.get(&task_id) else {
            self.say(format!("  {task_id}"));
            return;
        };
        self.say(format!(
            "  {task_id} ({}):",
            state_in_words(self.state, task)
        ));
        self.quote_up_to(TITLE_MAX, &task.title, IN_STATUS);
    }

    /// How many of a list are named one by one.
    pub(super) fn named_at_most(&self) -> usize {
        if self.whole { usize::MAX } else { TASKS_NAMED }
    }

    pub(super) fn and_more(&mut self, count: usize) {
        let named = self.named_at_most();
        if count > named {
            self.say(format!("  and {} more.", count - named));
        }
    }

    pub(super) fn time(&self, at: Timestamp) -> String {
        (self.reader.time)(at)
    }

    // ---------- the list ----------

    pub(super) fn list_head(&mut self, view: View, count: usize) {
        let first = match view.sort {
            Sort::Blocking => "The one that holds up the most work is first",
            Sort::Priority => "The one with the highest priority is first",
        };
        let awaited = view.awaited();
        self.say(match (view.which, count) {
            (Which::All, 0) => "No decision is open.".to_owned(),
            (Which::All, 1) => "1 decision is not closed.".to_owned(),
            (Which::All, n) => format!("{n} decisions are not closed. {first}."),
            (Which::Open | Which::For(_), 0) => format!("No question waits for {awaited}."),
            (Which::Open | Which::For(_), 1) => format!("1 question waits for {awaited}."),
            (Which::Open | Which::For(_), n) => {
                format!("{n} questions wait for {awaited}. {first}.")
            }
        });
    }

    pub(super) fn listed_question(&mut self, number: usize, question: &Question<'_>) {
        self.blank();
        self.at_terminal(format!(
            "{number}. Decision {}",
            question.decision.asked.decision_id
        ));
        self.summary(question);
    }

    /// What a list says of a question under its number.
    pub(super) fn summary(&mut self, question: &Question<'_>) {
        let decision = question.decision;
        let id = &decision.asked.decision_id;
        let rest = format!("`core decision show {id}` prints the whole text");
        let asked = question.entry.map(|entry| &entry.question);
        self.quote_up_to(TITLE_MAX, asked.unwrap_or(&decision.asked.question), &rest);
        let whose = self.state.whose_in_words(decision);
        self.say(format!("   {whose}."));
        if let Some(ruling) = decision.in_force() {
            self.say(format!("   {}.", capital(&ruling.in_words(id))));
        }
        if matches!(decision.state, DecisionState::Held { .. }) {
            self.say(format!("   {}.", decision.state_in_words()));
        }
        let held = match question.held_up.count() {
            0 => "It holds up no task".to_owned(),
            1 => "It holds up 1 task".to_owned(),
            n => format!("It holds up {n} tasks"),
        };
        let raised = self.time(decision.dates.raised);
        let priority = question.entry.map(|entry| entry.priority);
        let priority = priority.map(|priority| format!(" Its priority is {priority:?}."));
        self.say(format!(
            "   {held}.{} It was asked at {raised}.",
            priority.unwrap_or_default()
        ));
    }

    /// Names the decisions that are not closed and not in the view, so that a
    /// filter hides none.
    pub(super) fn left_out_of(&mut self, view: View) {
        let decisions = self.state.decisions.values();
        let mut others: Vec<&Decision> = decisions
            .filter(|decision| !decision.is_closed() && !view.has(decision))
            .collect();
        others.sort_by_key(|decision| decision.raised_seq);
        let (mut applied, waiting): (Vec<&Decision>, Vec<&Decision>) = others
            .into_iter()
            .partition(|decision| decision.state == DecisionState::Defaulted);
        let ids = |of: &[&'a Decision]| -> Vec<&'a DecisionId> {
            of.iter()
                .map(|decision| &decision.asked.decision_id)
                .collect()
        };
        if !waiting.is_empty() {
            let named = ids(&waiting);
            let more = match named.len().saturating_sub(TASKS_NAMED) {
                0 => String::new(),
                n => format!(" and {n} more. {LISTS_ALL}"),
            };
            let named = named.into_iter().take(TASKS_NAMED);
            let named = self.state.decisions_in_words(named);
            self.say(format!("Not in this list: {named}{more}."));
        }
        if !applied.is_empty() {
            applied
                .sort_by_key(|decision| Reverse((decision.dates.defaulted, decision.raised_seq)));
            let more = if applied.len() > TASKS_NAMED {
                format!(" {LISTS_ALL}.")
            } else {
                String::new()
            };
            self.say(format!(
                "The recommended option applies already, and nobody has to answer: {}.{more}",
                listed(ids(&applied).into_iter())
            ));
        }
    }
}

/// A sentence that starts with this.
fn capital(words: &str) -> String {
    let mut chars = words.chars();
    let first = chars.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}
