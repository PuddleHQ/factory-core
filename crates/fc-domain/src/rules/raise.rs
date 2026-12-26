//! What a result asks for (flow 2 §3): a decision for each of its questions, and
//! an id for each name in it that stands for a decision.

use super::Batch;
use crate::decision::{Decision, DecisionSource, DecisionSubject};
use crate::event::EventBody;
use crate::ids::{AttemptRef, DecisionId};
use crate::knobs::QUESTIONS_OF_WORK_MAX;
use crate::model::{Alert, AlertKind, ResultRefusal, Subject};
use crate::payload::DecisionRaised;
use crate::questions::Question;
use crate::result::{FollowUp, quoted};
use crate::state::{Attempt, State, Task};
use std::collections::{BTreeMap, BTreeSet};

/// The most names that one refusal quotes. It counts the others.
const NAMES_QUOTED: usize = 20;

/// What a result asks for, and names.
pub(super) struct Asked<'r> {
    pub questions: &'r [Question],
    /// The decision that the work waits for. Like a name in `needs`, it is the key
    /// of a question or the id of a decision.
    pub needs_decision: Option<&'r str>,
    pub follow_ups: &'r [FollowUp],
}

/// The same with ids.
#[derive(Default)]
pub(super) struct Raised {
    pub events: Batch,
    pub needs_decision: Option<DecisionId>,
    /// Those of each follow-up, in their order.
    pub needs: Vec<Vec<DecisionId>>,
}

/// Why a result is refused for what it asks or names.
pub(super) struct Unasked {
    pub refusal: ResultRefusal,
    pub reason: String,
    /// Whether the death counts for the cap of relaunches.
    pub counts: bool,
}

impl Asked<'_> {
    pub(super) fn raise(
        &self,
        state: &State,
        task: &Task,
        attempt: &Attempt,
        at: AttemptRef,
    ) -> Result<Raised, Unasked> {
        let keys = self.questions.iter().map(|question| question.key.as_str());
        let ids: BTreeMap<&str, DecisionId> = keys.zip(new_ids(state)).collect();
        let mut faults = Vec::new();
        let mut id_of = |place: &str, name: &str| {
            let found = match ids.get(name) {
                Some(new) => Ok(new.clone()),
                None => usable(state, name),
            };
            let fault = |why| faults.push(format!("{place} names \"{}\", {why}", quoted(name)));
            found.map_err(fault).ok()
        };
        let needs_decision = self
            .needs_decision
            .and_then(|name| id_of("`needs_decision`", name));
        let needs = self.follow_ups.iter().zip(1..).map(|(entry, n)| {
            let place = format!("`needs` of follow-up {n}");
            let ids = entry.needs.iter().filter_map(|name| id_of(&place, name));
            ids.collect()
        });
        let needs = needs.collect();
        if let Some(id) = &needs_decision
            && follows(state, task, id)
        {
            faults.push(format!(
                "`needs_decision` names {id}, which is decided, and this run was told its option: \
                 finish the work with that option, or ask a new question"
            ));
        }
        for (question, n) in self.questions.iter().zip(1..) {
            let unknown = question
                .held_until
                .filter(|id| !state.tasks.contains_key(id));
            faults.extend(unknown.map(|id| {
                format!("`held_until` of question {n} names {id}, and no task has this id")
            }));
        }
        let over = over_the_cap(state, task, self.questions.len());
        if over.is_some() || !faults.is_empty() {
            return Err(Unasked {
                refusal: match over {
                    Some(_) => ResultRefusal::QuestionCap,
                    None => ResultRefusal::UnusableDecision,
                },
                counts: !faults.is_empty()
                    || self.questions.len() > told_left(state, task, attempt),
                reason: in_one_text(&faults, over),
            });
        }
        let events = self.questions.iter().filter_map(|asked| {
            Some(EventBody::DecisionRaised(DecisionRaised {
                decision_id: ids.get(asked.key.as_str())?.clone(),
                source: DecisionSource::Result,
                subject: Some(DecisionSubject::Task {
                    task_id: task.task_id,
                }),
                repo: task.repo.clone(),
                question: asked.question.clone(),
                context: asked.context.clone(),
                options_seen: asked.options_seen.clone(),
                raised_by: Some(at),
                held_until: asked.held_until,
            }))
        });
        Ok(Raised {
            events: events.collect(),
            needs_decision,
            needs,
        })
    }
}

fn in_one_text(faults: &[String], over: Option<String>) -> String {
    let mut said: Vec<String> = faults.iter().take(NAMES_QUOTED).cloned().collect();
    let more = faults.len().saturating_sub(NAMES_QUOTED);
    if more > 0 {
        said.push(format!("and {more} more"));
    }
    said.extend(over);
    said.join("; ")
}

/// F2-J132.
fn over_the_cap(state: &State, task: &Task, questions: usize) -> Option<String> {
    let left = state.questions_left(task);
    let origin = state.origin_of(task);
    (questions > left).then(|| {
        format!(
            "the result asks {questions} questions, and the work that began with {origin} can ask \
             {left} more of its {QUESTIONS_OF_WORK_MAX}. Choose yourself what can be undone, and leave \
             out what needs an answer all the same"
        )
    })
}

/// How many questions the page of the run said that the work had left. Other runs of
/// the same work can ask while this one is at work, and it cannot know that. So a
/// refusal for their questions does not count. Each such refusal takes a question
/// that came after the launch, and there are at most [`QUESTIONS_OF_WORK_MAX`]
/// (F2-J140).
fn told_left(state: &State, task: &Task, attempt: &Attempt) -> usize {
    let asked = state.questions_of_work(task);
    let known = asked.filter(|decision| decision.dates.raised <= attempt.created_at);
    QUESTIONS_OF_WORK_MAX.saturating_sub(known.count())
}

/// The ids of new decisions: above the number of every id in the state, the needs
/// of rows included. A run of an old core could write any number in a need. When
/// it wrote the last one there is, the free numbers below it follow.
pub(super) fn new_ids(state: &State) -> impl Iterator<Item = DecisionId> {
    let needed = state.tasks.values().flat_map(|row| &row.needs);
    let taken: BTreeSet<u64> = state
        .decisions
        .keys()
        .chain(needed)
        .filter_map(DecisionId::number)
        .collect();
    let highest = taken.last().copied().unwrap_or(0);
    let above = (highest..=u64::MAX).skip(1);
    let free = (1..highest).filter(move |number| !taken.contains(number));
    above.chain(free).map(DecisionId::numbered)
}

/// The id of the decision that a row needs when it needs `name`. The reason, when
/// no row can.
fn usable(state: &State, name: &str) -> Result<DecisionId, String> {
    let Some(decision) = state.needed_decision(&name.into()) else {
        return Err("and no question has this key and no decision this id".to_owned());
    };
    if decision.is_closed() && decision.ruling.is_none() {
        return Err(
            "which closed with no option, so no answer to it can come: go on without it, or ask a \
             new question"
                .to_owned(),
        );
    }
    Ok(decision.asked.decision_id.clone())
}

/// Whether the runs of the row were told the option of the decision that is in
/// force. A row that waits for it again would start at once, and could ask the
/// same for ever (F2-J138).
fn follows(state: &State, task: &Task, id: &DecisionId) -> bool {
    let in_force = state.decisions.get(id).and_then(Decision::in_force);
    in_force.is_some_and(|ruling| {
        let mut followed = task.ran_with.iter();
        followed.any(|named| named.decision_id == *id && named.ruling_no == ruling.ruling_no)
    })
}

/// The work that can ask no more, while a row of it has not ended.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    let mut asked: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for (decision, origin) in state.asked_by_runs() {
        let ids = asked.entry(origin).or_default();
        ids.push(decision.asked.decision_id.to_string());
    }
    let spent = asked.into_iter().filter(move |(origin, ids)| {
        let mut rows = state.tasks.values();
        ids.len() >= QUESTIONS_OF_WORK_MAX
            && rows.any(|row| !row.state.is_terminal() && state.origin_of(row) == *origin)
    });
    spent.map(|(origin, ids)| Alert {
        kind: AlertKind::QuestionCap,
        subject: Subject::Task { task_id: origin },
        detail: format!(
            "the work that began with {origin} has asked {} questions, and it can ask no more: {}. Its \
             runs leave out what needs an answer, and the text of the pull request says what that is. To \
             let such work go on, add a new task for it, with your answer in its text. That task can ask \
             again",
            ids.len(),
            ids.join(", ")
        ),
    })
}
