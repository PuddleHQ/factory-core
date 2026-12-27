//! What `core decision list`, `next` and `show` print (flow 2 §9). It adds no
//! rule. Whose a decision is, who may answer it and with which command comes from
//! `decision/commands.rs`, in the words of the refusals.

use crate::decision::{Decision, DecisionState, Entry, Person, Whose, listed};
use crate::ids::{DecisionId, TaskId, Timestamp};
use crate::state::{Refused, State, Task};
pub use card::{Action, Card, Choice, List, Listed};
use page::Page;
use parts::asker;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

mod card;
mod held;
mod page;
mod parts;

/// One line of a page. Whoever prints it has to show which kind it is, or a run
/// could write a line that reads as the core's (F2-J112).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The core's words, with no text of others but the id of an option.
    Core(String),
    /// A command of the core to copy, which nobody may break.
    Command(String),
    /// The core's words that help only at a terminal, such as the lead of a command. The
    /// page in the browser has a button or a field in their place, and gets every other line.
    Terminal(String),
    /// A line of a text that a run or a person wrote.
    Quote(String),
}

impl Line {
    fn text(&self) -> &str {
        match self {
            Self::Core(text) | Self::Command(text) | Self::Terminal(text) | Self::Quote(text) => {
                text
            }
        }
    }
}

/// The two views of §9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Blocking,
    Priority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// Those that somebody can answer now.
    Open,
    /// Those that this person has to answer.
    For(Person),
    /// Every decision that is not closed (F2-J117).
    All,
}

/// Which questions, and in which order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub which: Which,
    pub sort: Sort,
}

/// Who reads the page, and how a time is written for them. The caller also says
/// whether the default gate is open, which is `knobs::DEFAULTS_APPLY` in the core.
#[derive(Debug, Clone, Copy)]
pub struct Reader {
    pub person: Person,
    pub time: fn(Timestamp) -> String,
    pub defaults_apply: bool,
}

/// The most questions in one list.
const LIST_MAX: usize = 50;
/// The most tasks that a page names one by one.
const TASKS_NAMED: usize = 10;

impl View {
    /// What the questions wait for, after "waits for".
    fn awaited(self) -> &'static str {
        match self.which {
            Which::Open | Which::All => "an answer",
            Which::For(Person::User) => "the user",
            Which::For(Person::Driver) => "the driver",
        }
    }

    /// The flags of the command that asks for this view.
    fn flags(self) -> String {
        let which = match self.which {
            Which::Open => String::new(),
            Which::For(person) => format!(" --for {}", person.name()),
            Which::All => " --all".to_owned(),
        };
        let sort = match self.sort {
            Sort::Blocking => "",
            Sort::Priority => " --sort priority",
        };
        format!("{which}{sort}")
    }

    /// Whether the decision is in this view. That of the user has the held ones
    /// too, so that a deferral hides nothing (§9).
    fn has(self, decision: &Decision) -> bool {
        let is_open = decision.state == DecisionState::Open;
        let is_held = matches!(decision.state, DecisionState::Held { .. });
        match self.which {
            Which::Open => is_open,
            Which::For(Person::Driver) => is_open && decision.whose() == Whose::Driver,
            Which::For(Person::User) => (is_open || is_held) && decision.whose() == Whose::User,
            Which::All => !decision.is_closed(),
        }
    }
}

/// The tasks that a decision holds up until it is answered (F2-J14).
#[derive(Default)]
struct HeldUp<'a> {
    /// They need the decision, and have not started.
    waiting: Vec<&'a Task>,
    /// They wait for one of those, over any number of deps.
    behind: BTreeSet<TaskId>,
    /// They need it too, and started before it was asked again.
    running: Vec<TaskId>,
}

impl HeldUp<'_> {
    fn count(&self) -> usize {
        self.waiting.len() + self.behind.len()
    }
}

struct Question<'a> {
    decision: &'a Decision,
    /// The newest draft, if it has one.
    entry: Option<&'a Entry>,
    held_up: HeldUp<'a>,
}

/// What each decision holds up. It is built once for a page, because to ask it
/// walks every task.
#[derive(Default)]
struct Holds<'a> {
    /// The tasks that have not ended, by the decision that they need. A need on a
    /// duplicate counts for the one that replaced it.
    needing: BTreeMap<&'a DecisionId, Vec<&'a Task>>,
    /// The tasks that have not started, by each task that they wait for.
    dependents: BTreeMap<TaskId, Vec<TaskId>>,
}

impl State {
    /// The questions of the view, `skip` of them left out.
    #[must_use]
    pub fn decision_list(&self, view: View, skip: usize, reader: Reader) -> Vec<Line> {
        let questions = self.questions(view);
        let mut page = Page::new(self, reader);
        page.list_head(view, questions.len());
        if skip > 0 && !questions.is_empty() {
            page.at_terminal(format!(
                "The first {skip} are left out. Each answer moves the others up, so a question can \
                 be missing here. To see every one, start again without `--skip`."
            ));
        }
        let shown = questions.iter().enumerate().skip(skip).take(LIST_MAX);
        for (index, question) in shown {
            page.listed_question(index + 1, question);
        }
        if !questions.is_empty() {
            page.blank();
        }
        let flags = view.flags();
        let last = skip.saturating_add(LIST_MAX);
        if questions.len() > last {
            page.at_terminal(format!(
                "{} more come after these: `core decision list{flags} --skip {last}`.",
                questions.len() - last
            ));
        }
        if !questions.is_empty() && view.which != Which::All {
            page.at_terminal(format!(
                "`core decision next{flags}` prints the first one in full, with the command that \
                 answers it. `core decision show <id>` prints any other."
            ));
        }
        page.left_out_of(view);
        page.done()
    }

    /// The first question of the view, with all that it takes to answer it.
    #[must_use]
    pub fn next_decision(&self, view: View, reader: Reader) -> Vec<Line> {
        let questions = self.questions(view);
        let mut page = Page::new(self, reader);
        let Some(first) = questions.first() else {
            page.list_head(view, 0);
            page.left_out_of(view);
            return page.done();
        };
        let id = &first.decision.asked.decision_id;
        let awaited = view.awaited();
        page.say(match questions.len() {
            1 => format!("Decision {id} asks, as the only question that waits for {awaited}:"),
            n => format!(
                "Decision {id} asks, as the first of {n} questions that wait for {awaited}:"
            ),
        });
        page.body(first.decision, false);
        page.say(format!(
            "`core decision show {id}` also prints how the recommended option would be undone, the \
             details for a programmer, and what happened so far."
        ));
        page.done()
    }

    /// All that the core has of a decision.
    pub fn decision_page(&self, id: &DecisionId, reader: Reader) -> Result<Vec<Line>, Refused> {
        let decision = self.known(id)?;
        let mut page = Page::new(self, reader);
        page.at_terminal(format!("Decision {id} asks:"));
        page.body(decision, true);
        page.looked_into(decision);
        page.history(decision);
        let mut newer = None;
        for (&draft_no, draft) in decision.drafts.iter().rev() {
            if let Some(newer) = newer {
                page.blank();
                page.say(format!("Draft {draft_no}. Draft {newer} replaced it."));
                page.draft(decision, draft_no, draft, true);
            }
            newer = Some(draft_no);
        }
        Ok(page.done())
    }

    /// One draft of a decision with nothing left out.
    pub fn draft_page(
        &self,
        id: &DecisionId,
        draft_no: u32,
        reader: Reader,
    ) -> Result<Vec<Line>, Refused> {
        let decision = self.known(id)?;
        let Some(draft) = decision.drafts.get(&draft_no) else {
            let has = match decision.drafts.len() {
                0 => "it has none yet".to_owned(),
                _ => format!("it has {}", listed(decision.drafts.keys())),
            };
            return Err(Refused(format!("{id} has no draft {draft_no}: {has}")));
        };
        let mut page = Page::new(self, reader);
        page.whole = true;
        page.as_posted = true;
        let mut newer = decision.drafts.keys().filter(|no| **no > draft_no);
        if let Some(newer) = newer.next() {
            page.say(format!(
                "Draft {draft_no} of {id}. Draft {newer} replaced it."
            ));
            page.say("It puts the question so:");
        } else {
            page.say(format!("Draft {draft_no} of {id} puts the question so:"));
        }
        page.quote(&draft.entry.question);
        page.blank();
        page.say(format!("{} put it so:", asker(decision)));
        page.quote(&decision.asked.question);
        page.context(decision);
        page.blank();
        page.say(format!("Its priority is {:?}.", draft.entry.priority));
        page.draft(decision, draft_no, draft, true);
        Ok(page.done())
    }

    fn known(&self, id: &DecisionId) -> Result<&Decision, Refused> {
        let unknown = || {
            Refused(format!(
                "unknown decision {id}: the core has no decision with this id"
            ))
        };
        self.decisions.get(id).ok_or_else(unknown)
    }

    /// How many questions somebody can answer now.
    #[must_use]
    pub fn questions_to_answer(&self) -> usize {
        let sort = Sort::Blocking;
        let which = Which::Open;
        self.questions(View { which, sort }).len()
    }

    fn questions(&self, view: View) -> Vec<Question<'_>> {
        let holds = self.holds();
        let decisions = self.decisions.values();
        let mut questions: Vec<Question<'_>> = decisions
            .filter(|decision| view.has(decision))
            .map(|decision| Question {
                decision,
                entry: decision.newest_draft().map(|(_, entry)| entry),
                held_up: holds.of(decision),
            })
            .collect();
        questions.sort_by_key(|question| {
            let priority = question.entry.map(|entry| entry.priority);
            let first = match view.sort {
                Sort::Blocking => (Reverse(question.held_up.count()), None),
                Sort::Priority => (Reverse(0), Some((priority.is_none(), priority))),
            };
            // Nobody can use the answer of a held one before its task has ended.
            let is_held = matches!(question.decision.state, DecisionState::Held { .. });
            (is_held, first, question.decision.raised_seq)
        });
        questions
    }

    fn holds(&self) -> Holds<'_> {
        let mut holds = Holds::default();
        for row in self.tasks.values().filter(|row| !row.state.is_terminal()) {
            let needed = row
                .needs
                .iter()
                .filter_map(|need| self.needed_decision(need));
            let needed: BTreeSet<_> = needed.map(|needed| &needed.asked.decision_id).collect();
            for id in needed {
                holds.needing.entry(id).or_default().push(row);
            }
            if row.state.is_unstarted() {
                for dep in self.waits_on(row) {
                    holds.dependents.entry(dep).or_default().push(row.task_id);
                }
            }
        }
        holds
    }
}

impl<'a> Holds<'a> {
    fn of(&self, decision: &Decision) -> HeldUp<'a> {
        let needing = self.needing.get(&decision.asked.decision_id);
        let Some(needing) = needing.filter(|_| decision.in_force().is_none()) else {
            return HeldUp::default();
        };
        let (waiting, running): (Vec<&Task>, Vec<&Task>) =
            needing.iter().partition(|row| row.state.is_unstarted());
        let direct: BTreeSet<TaskId> = waiting.iter().map(|row| row.task_id).collect();
        let mut found = direct.clone();
        let mut open: Vec<TaskId> = waiting.iter().map(|row| row.task_id).collect();
        while let Some(at) = open.pop() {
            for row in self.dependents.get(&at).into_iter().flatten() {
                if found.insert(*row) {
                    open.push(*row);
                }
            }
        }
        HeldUp {
            waiting,
            behind: &found - &direct,
            running: running.iter().map(|row| row.task_id).collect(),
        }
    }
}
