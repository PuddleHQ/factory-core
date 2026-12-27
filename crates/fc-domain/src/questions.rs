//! The questions of a worker's result (flow 2 §3): their shape, and how many the
//! work of one task can ask. `rules/raise.rs` makes decisions of them.
//!
//! A refusal's text is stored and replayed, so it must never change for a
//! payload a log already holds (`tests/refusal_texts.rs`).

use crate::decision::{
    Decision, DecisionSource, DecisionSubject, Ruling, TooLong, WordList, Words, is_word,
};
use crate::ids::{DecisionId, TaskId};
use crate::knobs::{MAX_QUESTIONS, OPTION_ID_MAX, QUESTIONS_OF_WORK_MAX};
use crate::line::is_visible;
use crate::model::{DropReason, TaskSource, TaskState};
use crate::result::{field_of, quoted, text_of, texts_of};
use crate::state::{State, Task};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// One entry of `questions`. Its key names it in the rest of the result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub key: String,
    pub question: Words,
    pub context: Words,
    pub options_seen: WordList,
    /// The task that has to end before the question is worth an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_until: Option<TaskId>,
}

/// The entries, or every fault in them: each refusal costs a run (F2-J131).
pub(crate) fn read(questions: &Value) -> Result<Vec<Question>, String> {
    let entries = questions.as_array().ok_or("`questions` is not a list")?;
    if entries.len() > MAX_QUESTIONS {
        let count = entries.len();
        return Err(format!(
            "questions has {count} entries, at most {MAX_QUESTIONS}"
        ));
    }
    let mut read = Vec::new();
    let mut faults = Vec::new();
    for (entry, n) in entries.iter().zip(1..) {
        let is_repeated = |key: &str| read.iter().any(|before: &Question| before.key == key);
        match one(entry, is_repeated) {
            Ok(question) => read.push(question),
            Err(found) => faults.push(format!("question {n}: {}", found.join(", "))),
        }
    }
    if faults.is_empty() {
        Ok(read)
    } else {
        Err(faults.join("; "))
    }
}

fn one(entry: &Value, is_repeated: impl Fn(&str) -> bool) -> Result<Question, Vec<String>> {
    if !entry.is_object() {
        return Err(vec!["it is not an object".to_owned()]);
    }
    let key = text_of(entry, "key").and_then(|key| {
        let fault = if !is_word(key) {
            format!(
                "is not a word of at most {OPTION_ID_MAX} letters, digits, `.`, `_` and `-` that \
                 begins with a letter or a digit"
            )
        } else if DecisionId::from(key).number().is_some() {
            "is the id of a decision".to_owned()
        } else if is_repeated(key) {
            "is the key of another question".to_owned()
        } else {
            return Ok(key.to_owned());
        };
        Err(format!("`key` \"{}\" {fault}", quoted(key)))
    });
    let question = text_of(entry, "question").and_then(|text| {
        if text.contains(is_visible) {
            words("question", text)
        } else {
            Err("`question` is empty".to_owned())
        }
    });
    let context = text_of(entry, "context").and_then(|text| words("context", text));
    let options_seen = if field_of(entry, "options_seen").is_ok() {
        texts_of(entry, "options_seen")
    } else {
        Ok(Vec::new())
    };
    let options_seen = options_seen
        .and_then(|seen| WordList::new(seen).map_err(|long| too_long("options_seen", long)));
    let held_until = held_until(entry);
    match (key, question, context, options_seen, held_until) {
        (Ok(key), Ok(question), Ok(context), Ok(options_seen), Ok(held_until)) => Ok(Question {
            key,
            question,
            context,
            options_seen,
            held_until,
        }),
        (key, question, context, options_seen, held_until) => {
            let faults = [
                key.err(),
                question.err(),
                context.err(),
                options_seen.err(),
                held_until.err(),
            ];
            Err(faults.into_iter().flatten().collect())
        }
    }
}

/// Nothing is lost with a blank one (F2-J141).
fn held_until(entry: &Value) -> Result<Option<TaskId>, String> {
    if field_of(entry, "held_until").is_err() {
        return Ok(None);
    }
    let text = text_of(entry, "held_until")?;
    if !text.contains(is_visible) {
        return Ok(None);
    }
    let not_a_task = |_| {
        let named = quoted(text);
        format!("`held_until` \"{named}\" is not the id of a task, such as T-12")
    };
    text.trim().parse().map(Some).map_err(not_a_task)
}

fn words(name: &str, text: &str) -> Result<Words, String> {
    Words::new(text.to_owned()).map_err(|long| too_long(name, long))
}

fn too_long(name: &str, long: TooLong) -> String {
    format!("`{name}` is too long: {long}")
}

impl State {
    /// The first row of the work that `task` belongs to: the one that did not come
    /// from another row. What a decision made belongs to the work of the row that
    /// the decision is about.
    #[must_use]
    pub fn origin_of(&self, task: &Task) -> TaskId {
        let mut first = task;
        // Each step goes to an older row, so the walk ends.
        while let Some(before) = self.came_from(first)
            && before.task_id < first.task_id
        {
            first = before;
        }
        first.task_id
    }

    fn came_from(&self, row: &Task) -> Option<&Task> {
        let before = match &row.source {
            TaskSource::Cli | TaskSource::Surgery { .. } => return None,
            TaskSource::FollowUp { parent } | TaskSource::NeedsDecision { parent } => *parent,
            TaskSource::Fix => row.fix_of.as_ref()?.task_id,
            TaskSource::Decision { decision_id, .. }
            | TaskSource::Steer { decision_id }
            | TaskSource::Revert { decision_id, .. } => asked_in(self.decisions.get(decision_id)?)?,
        };
        self.tasks.get(&before)
    }

    /// Each row whose work goes on in `row`: the one that it came from or is a copy of,
    /// those that ended as its duplicate, and those whose question closed as a duplicate
    /// of the one that `row` came from. And each one whose work `row` takes back.
    pub(crate) fn rows_before<'a>(&'a self, row: &'a Task) -> impl Iterator<Item = &'a Task> {
        let duplicate = TaskState::Dropped {
            reason: DropReason::DuplicateOf {
                task_id: row.task_id,
            },
        };
        let duplicates = self.tasks.values().filter(move |it| it.state == duplicate);
        let answers = self.decisions.values().filter(|decision| {
            let (TaskSource::Decision { decision_id, .. } | TaskSource::Steer { decision_id }) =
                &row.source
            else {
                return false;
            };
            let stands_for = self.needed_decision(&decision.asked.decision_id);
            stands_for.is_some_and(|it| it.asked.decision_id == *decision_id)
        });
        let asked = answers.filter_map(|decision| self.tasks.get(&asked_in(decision)?));
        let original = row.copy_of.and_then(|of| self.tasks.get(&of));
        let undone = self.undoes(row.task_id).into_iter();
        let undone = undone.flat_map(|old| self.tasks.values().filter(|it| old.has(it)));
        self.came_from(row)
            .into_iter()
            .chain(original)
            .chain(undone)
            .chain(duplicates)
            .chain(asked)
    }

    /// The row, and those whose work it took over once a decision was there. All of
    /// them have one text.
    pub(crate) fn one_task(&self, task: &Task) -> BTreeSet<TaskId> {
        let mut rows = BTreeSet::from([task.task_id]);
        let mut row = Some(task);
        while let Some(TaskSource::NeedsDecision { parent }) = row.map(|row| &row.source)
            && rows.insert(*parent)
        {
            row = self.tasks.get(parent);
        }
        rows
    }

    /// The questions that the runs of this task asked, each with the decision that
    /// stands for it now.
    fn asked_by(&self, task: &Task) -> impl Iterator<Item = (&Decision, &Decision)> {
        let rows = self.one_task(task);
        self.decisions.values().filter_map(move |decision| {
            let asked = &decision.asked;
            let is_asked = asked.source == DecisionSource::Result
                && asked_in(decision).is_some_and(|row| rows.contains(&row));
            let stands_for = self.needed_decision(&asked.decision_id)?;
            is_asked.then_some((decision, stands_for))
        })
    }

    /// The questions of the runs of this task for which no option holds, and whether
    /// each is closed. Then no answer comes.
    pub fn unanswered_questions(&self, task: &Task) -> impl Iterator<Item = (&Decision, bool)> {
        self.asked_by(task)
            .filter(|(_, stands_for)| stands_for.in_force().is_none())
            .map(|(asked, stands_for)| (asked, stands_for.is_closed()))
    }

    /// The options that hold for the task: those that its runs were told, and the
    /// answers to its own questions. Nobody has to wait for an answer, so it can come
    /// after the last run of the task.
    #[must_use]
    pub fn chosen_for(&self, task: &Task) -> Vec<(&Decision, &Ruling)> {
        let told = task.ran_with.iter().filter_map(|named| self.ruling(named));
        let mut chosen: Vec<_> = told.collect();
        let asked = self.asked_by(task).map(|(_, stands_for)| stands_for);
        let answers = answers_beyond(&chosen, asked);
        chosen.extend(answers);
        chosen
    }

    /// The answers to what other tasks of the same work asked. An option that holds
    /// for this task is not among them.
    #[must_use]
    pub fn chosen_for_others(&self, task: &Task) -> Vec<(&Decision, &Ruling)> {
        let asked = self.questions_of_work(task);
        let asked = asked.filter_map(|asked| self.needed_decision(&asked.asked.decision_id));
        answers_beyond(&self.chosen_for(task), asked)
    }

    /// The other tasks that have a part of this one: from its runs, from those that
    /// repaired its pull request, or from an option that holds for it.
    pub fn left_to_others(&self, task: &Task) -> impl Iterator<Item = &Task> {
        let rows = self.one_task(task);
        let chosen = self.chosen_for(task).into_iter();
        let chosen: BTreeSet<&DecisionId> = chosen.map(|(it, _)| &it.asked.decision_id).collect();
        self.tasks.values().filter(move |row| {
            let has_a_part = match &row.source {
                TaskSource::FollowUp { parent } | TaskSource::NeedsDecision { parent } => {
                    let repairs = self.tasks.get(parent).and_then(|it| it.fix_of.as_ref());
                    rows.contains(&repairs.map_or(*parent, |fix| fix.task_id))
                }
                TaskSource::Decision { decision_id, .. } => chosen.contains(decision_id),
                TaskSource::Cli
                | TaskSource::Fix
                | TaskSource::Steer { .. }
                | TaskSource::Surgery { .. }
                | TaskSource::Revert { .. } => false,
            };
            has_a_part && !rows.contains(&row.task_id)
        })
    }

    /// The decisions that runs of the work of `task` asked for, oldest first.
    pub fn questions_of_work(&self, task: &Task) -> impl Iterator<Item = &Decision> {
        let origin = self.origin_of(task);
        let asked = self.asked_by_runs();
        asked.filter_map(move |(decision, of)| (of == origin).then_some(decision))
    }

    /// Each decision that a run asked for, with the first row of its work.
    pub(crate) fn asked_by_runs(&self) -> impl Iterator<Item = (&Decision, TaskId)> {
        self.decisions.values().filter_map(|decision| {
            let is_of_a_run = decision.asked.source == DecisionSource::Result;
            let task = self.tasks.get(&asked_in(decision)?)?;
            is_of_a_run.then(|| (decision, self.origin_of(task)))
        })
    }

    /// How many questions the work of `task` can still ask.
    #[must_use]
    pub fn questions_left(&self, task: &Task) -> usize {
        QUESTIONS_OF_WORK_MAX.saturating_sub(self.questions_of_work(task).count())
    }
}

/// The decisions of `asked` that have an option in force and are not in `known`, each
/// once.
fn answers_beyond<'s>(
    known: &[(&'s Decision, &'s Ruling)],
    asked: impl Iterator<Item = &'s Decision>,
) -> Vec<(&'s Decision, &'s Ruling)> {
    let known = known.iter().map(|(decision, _)| *decision);
    let mut seen: BTreeSet<&DecisionId> = known.map(|it| &it.asked.decision_id).collect();
    let answers = asked.filter_map(|decision| {
        let ruling = decision.in_force()?;
        let is_new = seen.insert(&decision.asked.decision_id);
        is_new.then_some((decision, ruling))
    });
    answers.collect()
}

/// The row that the decision is about.
fn asked_in(decision: &Decision) -> Option<TaskId> {
    let DecisionSubject::Task { task_id } = decision.asked.subject.as_ref()?;
    Some(*task_id)
}
