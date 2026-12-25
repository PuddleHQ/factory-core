//! What a worker is told of questions to a person (flow 2 §3): when to ask one,
//! when not to, and how to end its run so that the rest of its work goes on. And
//! the schema of its `questions`.

use super::prompt::quote;
use super::schema::{object, text};
use fc_domain::State;
use fc_domain::decision::{Decision, DecisionState, RulingSource};
use fc_domain::knobs::{DECISION_TEXT_MAX, MAX_QUESTIONS, OPTION_ID_MAX, QUESTIONS_OF_WORK_MAX};
use fc_domain::model::TaskKind;
use fc_domain::state::Task;
use fc_proto::link;
use serde_json::{Value, json};

/// The most bytes of one answer in the list of what was asked already, and of its
/// note. A run that needs the answer gets the whole of it under "Decisions". The list
/// itself has at most `QUESTIONS_OF_WORK_MAX` entries.
const ANSWER_SHOWN_MAX: usize = 4_000;

pub(super) fn questions_schema() -> Value {
    let limit =
        format!("At most {DECISION_TEXT_MAX} bytes as JSON. A result with more is refused.");
    let question = object(
        &["key", "question", "context"],
        json!({
            "key": {"type": "string", "maxLength": OPTION_ID_MAX,
                "description": "A name for it in this result: one word, such as q1."},
            "question": {"type": "string",
                "description": format!("One question, in plain words, for a person who knows the \
                    product and not the code. {limit}")},
            "context": {"type": "string",
                "description": format!("What you found out, what depends on the answer, and why you \
                    cannot settle it. {limit}")},
            "options_seen": {"type": "array", "items": text(),
                "description": format!("The answers that you see, one text for each. {limit}")},
            "held_until": {"type": "string",
                "description": "The id of a task, such as T-12, when the question makes no sense \
                    before that task has ended. Leave it out otherwise."},
        }),
    );
    json!({"type": "array", "items": question, "maxItems": MAX_QUESTIONS,
        "description": "Questions that only a person can settle. Most results have none. The task \
            says when to ask one."})
}

/// The part of the page about questions. Only the result of a worker has a place for
/// one.
pub(super) fn questions(state: &State, task: &Task) -> String {
    if task.kind != TaskKind::Worker {
        return String::new();
    }
    let (task_id, origin) = (task.task_id, state.origin_of(task));
    let left = state.questions_left(task);
    let how = if left == 0 {
        format!(
            "You cannot ask a person anything here: the work that began with {origin} has asked \
             {QUESTIONS_OF_WORK_MAX} questions, and that is the most. What can be undone, choose \
             yourself, and write in `brief_final.decisions` what you chose and what you \
             rejected. What needs an answer all the same, leave out, and write in `pr.body_md` what \
             you left out and what the question is.\n"
        )
    } else {
        let most = left.min(MAX_QUESTIONS);
        format!(
            "You can ask a person a question, in `questions` beside `payload`. It costs that person \
             time, and the work that needs the answer can wait for days. A wrong guess can cost more. \
             So ask when both of these are so:\n\n\
             - You cannot find the answer. It is not in this task, the code, its docs or its history, \
             and to try it out does not show it.\n\
             - A wrong choice costs much. Other work will build on it, or it cannot be undone: it \
             reaches people outside, spends money, deletes data of users, changes who may do or see \
             what, or touches a password, a key or a token. What this task asks for in so many words \
             is chosen already.\n\n\
             In every other case go on without a question. Choose yourself what can be undone while no \
             other work builds on it, such as a name, a text or the place of a file, also when it takes \
             several changes to undo. Write in `brief_final.decisions` what you chose and what you \
             rejected. Do not ask whether your work is good: others review it. When you doubt \
             whether you can find something out, look further first. When you doubt whether it can be \
             undone, or whether other work will build on it, ask.\n\n\
             No answer comes in this run. So finish and push all that stands without it, and end like \
             this:\n\n\
             - A part of the work needs the answer: `outcome` is `finish`, with your branch, which then \
             lands. That part is an entry of `follow_ups`, with the `key` of the question in its \
             `needs`. A new run does it once the answer is there, and is told the answer. It knows \
             nothing else of this run, so put all that it needs into `text`. When it builds on what you \
             pushed, `deps` has {task_id}.\n\
             - Nothing is of use without the answer: `outcome` is `finish-needs-decision`, and \
             `needs_decision` is the `key`. A new run then takes this task up again with the answer, \
             and is told of your branch, which does not land before that.\n\n\
             Sometimes the answer depends on what another task finds out or builds first. Then \
             `held_until` of the question is the id of that task. The question waits for its end, and \
             the options are then written with what it left. A task that waits for the question \
             itself cannot be the one.\n\n\
             Ask one thing in one question. This result can ask {most} at most. All the work that began \
             with {origin} can ask {left} more.\n"
        )
    };
    format!("## Questions\n\n{how}{}\n", asked_already(state, task))
}

/// What the runs of the same work asked before, but for what this page says under
/// "Decisions". So a run asks nothing a second time.
fn asked_already(state: &State, task: &Task) -> String {
    let is_told = |decision: &Decision| {
        let id = &decision.asked.decision_id;
        task.ran_with.iter().any(|ruling| ruling.decision_id == *id)
    };
    let asked = state.questions_of_work(task).filter(|it| !is_told(it));
    let asked: Vec<String> = asked.map(|decision| one(state, decision)).collect();
    if asked.is_empty() {
        return String::new();
    }
    format!(
        "\nThese were asked already, so ask none of them again. Work that needs the answer to one has \
         its id in `needs` or `needs_decision`. The lines that start with `| ` quote the runs that \
         asked and answered, and a person who wrote a note.\n\n{}",
        asked.concat()
    )
}

fn one(state: &State, decision: &Decision) -> String {
    let id = &decision.asked.decision_id;
    let stands_for = state.needed_decision(id).unwrap_or(decision);
    let chosen = stands_for.in_force().and_then(|ruling| {
        let entry = &stands_for.drafts.get(&ruling.draft_no)?.entry;
        let option = entry.option(&ruling.option_id)?;
        let answer = shortened(&format!("{}\n\n{}", option.title, option.summary));
        // A run wrote the option, and it must not write the note too.
        let note = match &ruling.source {
            RulingSource::Answer { note, .. } => note.as_ref(),
            RulingSource::Default { .. } => None,
        };
        let note = note.map_or_else(String::new, |note| {
            let note = shortened(note);
            format!("\n  The note of the person who chose it:\n\n{note}")
        });
        Some(format!("{answer}{note}"))
    });
    let question = quote(&decision.asked.question);
    match (chosen, &stands_for.state) {
        (Some(answer), _) => {
            format!("- {id} is answered:\n\n{question}\n  The answer:\n\n{answer}\n")
        }
        (None, DecisionState::Answered { .. }) => {
            format!("- {id} was closed, and no answer to it comes:\n\n{question}\n")
        }
        (
            None,
            DecisionState::Raised
            | DecisionState::Open
            | DecisionState::Held { .. }
            | DecisionState::Defaulted,
        ) => format!("- {id} waits for its answer:\n\n{question}\n"),
    }
}

fn shortened(text: &str) -> String {
    let mut text = text.to_owned();
    link::cut(&mut text, ANSWER_SHOWN_MAX);
    quote(&text)
}
