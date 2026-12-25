//! The judge of a draft (flow 2 §5): its result schema, its prompt and the files
//! beside its checkout.

use super::drafter::{CLASSES, GRADES, Order, about_the_question, entry_text};
use super::files::{what_is_beside, whose};
use super::schema::{object, text};
use super::wire_name;
use fc_domain::decision::{DraftSubject, Entry, Rating};
use fc_domain::payload::Agreement;
use fc_domain::{JobId, knobs};
use fc_proto::hostlink::v1 as pb;
use fc_proto::judged;
use serde_json::{Value, json};

const DRAFT: &str = "draft.txt";

/// Flow 2 §5.
pub(super) fn judge_payload_schema() -> Value {
    let verdicts = [Agreement::Agree, Agreement::Disagree, Agreement::Unsure].map(wire_name);
    let ratings = [
        Rating::Easy,
        Rating::Moderate,
        Rating::Fundamental,
        Rating::Irreversible,
    ];
    object(
        &[
            "verdict",
            "rated",
            "irreversible_options",
            "reason",
            "evidence",
        ],
        json!({
            "verdict": {"enum": verdicts,
                "description": "Whether the recommendation is sound."},
            "rated": {"enum": ratings.map(wire_name),
                "description": "How hard the recommended option is to undo."},
            "irreversible_options": {"type": "array", "items": text(),
                "description": "The `id` of each option of the draft, recommended or not, that does \
                    something that no later work can undo. Empty when there is none."},
            "reason": {"type": "string", "minLength": 1, "description": format!(
                "Why, in plain words. At most {} bytes as JSON.", knobs::DECISION_TEXT_MAX)},
            "evidence": {"type": "array", "items": text(), "description": format!(
                "What you looked at: files, tests, commits or ids of decisions. At most {} bytes as \
                 JSON.", knobs::DECISION_TEXT_MAX)},
        }),
    )
}

/// The prompt and the checkout of a judge. As for a drafter, all that somebody
/// else wrote is in the files (F2-J43). The draft is one of them, and nothing says
/// more of the run that wrote it.
pub(super) fn run(
    job_id: JobId,
    order: Order<'_>,
    entry: &Entry,
    base_branch: &str,
) -> (String, pb::Worktree) {
    let DraftSubject {
        decision_id: id,
        draft_no,
    } = order.draft;
    let mut files = about_the_question(order);
    let text = format!(
        "Draft {draft_no} of {id}. {}\n\n{}",
        whose("text of the run that wrote it"),
        entry_text(entry, *draft_no)
    );
    files.add_cut(DRAFT, "the draft that you judge", text);
    let last_failure = order.wait.last_failure.as_ref();
    let (list, worktree) = files.beside_the_branch(job_id, last_failure, base_branch);
    (render_prompt(order, &list), worktree)
}

fn render_prompt(order: Order<'_>, list: &str) -> String {
    let DraftSubject {
        decision_id: id,
        draft_no,
    } = order.draft;
    let waiting = if order.has_waiting_tasks() {
        " An option can have no `rows`, or few: the tasks that wait for the decision start by \
         themselves once an option is chosen, and are told which."
    } else {
        ""
    };
    let (nobody, agreed) = if order.defaults_apply {
        (
            "no person has to decide",
            "the factory can follow the option with nobody asked, and start work on it",
        )
    } else {
        (
            "the user does not have to decide",
            "the driver, who runs the factory for the user, chooses an option and reads your `reason`",
        )
    };
    format!(
        "# Judge draft {draft_no} of decision {id}\n\n\
         A run of the factory met a question that it could not settle by itself. Another run wrote \
         draft {draft_no} of {id} for it: two or more options, and the one that it recommends. It \
         says that this one takes some work to undo, and that {nobody}. You are \
         the only check on that. Judge the recommendation. That is the whole job. You write no \
         options of your own, and you change nothing.\n\n\
         ## What you read\n\n\
         The directory `{checkout}` holds the newest state of {repo}. Read it with Read, Glob \
         and Grep. You have no shell and no network.\n\n\
         {beside}\
         In `{DRAFT}`, `recommended` is the `id` of the option that you judge. The options come \
         first there, and after them the `rows` of each: the tasks that carry it out. A row of the `kind` \
         `worker` changes the repo. One of the kind `research` only reads it and writes down what it \
         found, for the rows that name it in `deps`. It changes nothing by itself. `undo_plan` \
         says how to undo the recommended one.{waiting}\n\n\
         ## What you judge\n\n\
         Look in the code for what the draft rests on, before you believe it. Then answer three \
         questions, each by itself.\n\n\
         1. `verdict`: is the recommendation sound? `agree`: the option answers the question, what \
         the draft says of it is true, and no other option of the draft is clearly better. \
         `disagree`: one of these is not so. `unsure`: you could not find out enough to say \
         either.\n\
         2. `rated`: how hard is the recommended option to undo, once other work was built on it? \
         Say what is true, whatever the draft says. {GRADES} `irreversible`: it does something \
         that no later work can undo. That is one of these. {CLASSES} When one of them is so, it \
         comes before the other three.\n\
         3. `irreversible_options`: which options of the draft do such a thing, `paid` included? \
         The draft says that none does. Check every option, also those that it does not recommend, \
         because a person can still choose one. Read what its `summary` and its `rows` do.\n\n\
         ## What happens with your answer\n\n\
         - `agree`, with `rated` `easy` or `moderate`: {agreed}.\n\
         - `disagree` or `unsure`: {id} waits until a person decides, who reads your `reason`.\n\
         - `rated` `fundamental` or `irreversible`, or any `id` in `irreversible_options`: only the \
         user decides, whatever your `verdict` is. No later draft takes that back.\n\n\
         So do not agree to get the decision through. When you doubt, the verdict is `unsure`. \
         When you doubt between two ratings, take the harder one. No other run judges this draft \
         after you.\n\n\
         ## How it ends\n\n\
         Return the structured result with these five fields. The factory refuses one in which a \
         field is missing, a value is not one of those listed, an `id` is not one of the draft, `reason` is empty or a \
         text is over its limit. Another run then judges anew.\n\n\
         - `verdict`: `agree`, `disagree` or `unsure`.\n\
         - `rated`: `easy`, `moderate`, `fundamental` or `irreversible`.\n\
         - `irreversible_options`: a list with the `id` of each such option, the recommended one \
         too. It is empty when there is none.\n\
         - `reason`: why, for all three. Name each option that you put in the list, and say what \
         it does. It is never empty and has at most {text_max} bytes as JSON. A \
         person reads it beside the draft, so use plain words and short sentences. When you do not \
         agree, say what is wrong or what you could not find out.\n\
         - `evidence`: what you looked at, each as a text: a file such as `src/a.rs:12`, a test, a \
         commit or the id of a decision. The list has at most {text_max} bytes as JSON. It is empty \
         only when nothing in the code bears on the question.\n",
        checkout = judged::CHECKOUT,
        repo = order.repo,
        beside = what_is_beside(list),
        text_max = knobs::DECISION_TEXT_MAX,
    )
}
