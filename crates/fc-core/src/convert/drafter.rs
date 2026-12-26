//! A drafter (flow 2 §4): its result schema, its prompt and the files beside its
//! checkout.

use super::files::{FILE_MAX, Files, brief_file, brief_text, what_is_beside, whose};
use super::prompt::quote;
use super::schema::{list, object, text};
use super::tried::tried_file;
use super::wire_name;
use fc_domain::brief::Brief;
use fc_domain::decision::{
    Decision, DecisionOption, DecisionSource, DecisionState, DecisionSubject, DraftSubject, Entry,
    Grade, HeldFor, Hold, IrreversibleClass, Mark, MarkedBy, NoDuplicate, Whose,
};
use fc_domain::model::{Priority, TaskKind, TaskState};
use fc_domain::state::{State, Task, Wait};
use fc_domain::{DecisionId, JobId, OptionId, RepoName, knobs};
use fc_proto::hostlink::v1 as pb;
use fc_proto::{judged, link};
use serde_json::{Map, Value, json};
use std::cmp::Reverse;
use std::collections::BTreeSet;

const QUESTION: &str = "question.txt";
const TASK: &str = "task.txt";
const TASK_BRIEF: &str = "task-brief.txt";
const WAITING_TASKS: &str = "waiting-tasks.txt";
const FINDINGS: &str = "findings.txt";
const EARLIER_DRAFT: &str = "earlier-draft.txt";
const OTHER_DECISIONS: &str = "other-decisions.txt";
const TRIED: &str = "tried.txt";

/// The most bytes of a question or of the text of a task in a list, so that the
/// list has room for many.
pub(super) const LISTED_QUESTION_MAX: usize = 1_000;
const LISTED_TASK_MAX: usize = 8_000;
/// The most bytes of the brief of a task that the decision waited for. With what the
/// task found and what a person proposed, the newest one always has room in the file.
const FOUND_BRIEF_MAX: usize = 128 * 1024;
/// What the head of a list can take.
const LIST_HEAD_MAX: usize = 1_000;

/// What each grade means, for the run that gives one and the run that checks it.
pub(super) const GRADES: &str = "`easy`: one small change takes it back, and nothing is lost. \
     `moderate`: it takes several changes, or work that was built on it has to be done again. \
     `fundamental`: it sets the direction of the product or of its design, so to undo it is to \
     start that part over. This holds also when the change itself is small.";
/// The same of the classes that no later work can undo.
pub(super) const CLASSES: &str = "`outward`: it sends or publishes something to people outside \
     the factory. `paid`: it spends money, or uses something that costs money. The runs and \
     builds that carry the option out do not count. A dearer model, a larger machine, a higher \
     limit on spending or a new paid service for the factory does count. `user-data`: it deletes \
     data of users. `security-model`: it changes who may do or see what, or how that is guarded. \
     `credentials`: it makes, changes or hands out a password, a key or a token.";

/// What the id of an option and the key of a row look like (F2-J72).
const WORD: &str = "^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$";

/// The characters that no line of the core takes from a run (F2-J72), as a set of a
/// JSON Schema pattern has them: controls, line enders and changes of direction.
macro_rules! control {
    () => {
        r"\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069"
    };
}

/// Those, and what nobody sees. A pattern has only characters of four digits, so
/// the core refuses a few more.
macro_rules! unseen {
    () => {
        concat!(
            control!(),
            r"\s\u00ad\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200d\u2060-\u206f",
            r"\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufff8"
        )
    };
}

/// One line, which can be empty.
const LINE: &str = concat!("^[^", control!(), "]*$");

/// One line with something to see in it.
const NAME: &str = concat!(
    "^[^",
    control!(),
    "]*[^",
    unseen!(),
    "][^",
    control!(),
    "]*$"
);

/// One line with no space around it. The name of a file can end in a character that
/// nobody sees, as one with an emoji does.
const PATH: &str = concat!(
    "^[^",
    control!(),
    r"\s]([^",
    control!(),
    "]*[^",
    control!(),
    r"\s])?$"
);

/// One line that begins and ends with something to see.
const TRIMMED: &str = concat!(
    "^[^",
    unseen!(),
    "]([^",
    control!(),
    "]*[^",
    unseen!(),
    "])?$"
);

/// Flow 2 §4. The run is held to the shape, and to what a schema can say of the
/// checks of the core: a run that hears of a fault at once can still mend it. The
/// prompt has the rest.
pub(super) fn drafter_payload_schema() -> Value {
    let undo_plan = json!({
        "type": ["object", "null"],
        "description": "How to undo the recommended option.",
        "required": ["files", "config", "knobs", "prs", "rows"],
        "properties": {
            "files": list(text()), "config": list(text()), "knobs": list(text()),
            "prs": list(text()), "rows": rows("The tasks that would undo it."),
        },
    });
    let entry = json!({
        "type": "object",
        "description": format!("The draft. At most {} bytes as JSON.", knobs::DECISION_ENTRY_MAX),
        "required": ["question", "options", "recommended", "recommendation_why", "undo_plan",
            "priority", "detail_md"],
        "properties": {
            "question": written("What has to be decided, in plain words."),
            "options": {"type": "array", "items": option(), "minItems": 2},
            "recommended": told("The id of the option you recommend."),
            "recommendation_why": written("Why this option, in plain words."),
            "undo_plan": undo_plan,
            "priority": {"enum": [Priority::P1, Priority::P2, Priority::P3]},
            "detail_md": told("The technical part, as Markdown."),
        },
    });
    object(
        &[],
        json!({
            "entry": entry,
            "duplicate_of": told("In place of `entry`: the id of the decision that asks the same."),
        }),
    )
}

/// A text. The entry as a whole has a limit, and none of its texts has one of its
/// own (F2-J28).
fn told(what: &str) -> Value {
    json!({"type": "string", "description": what})
}

/// As `told`, and never empty.
fn written(what: &str) -> Value {
    json!({"type": "string", "minLength": 1, "description": what})
}

fn word(what: &str) -> Value {
    line(WORD, what)
}

fn line(pattern: &str, what: &str) -> Value {
    json!({"type": "string", "pattern": pattern, "description": what})
}

fn option() -> Value {
    let grades = [Grade::Easy, Grade::Moderate, Grade::Fundamental].map(wire_name);
    let classes = [
        IrreversibleClass::Outward,
        IrreversibleClass::Paid,
        IrreversibleClass::UserData,
        IrreversibleClass::SecurityModel,
        IrreversibleClass::Credentials,
    ];
    let classes = classes.map(|class| Value::from(wire_name(class)));
    let classes: Vec<Value> = classes.into_iter().chain([Value::Null]).collect();
    object(
        &[
            "id",
            "title",
            "summary",
            "effort_days",
            "reversibility",
            "why",
            "irreversible_class",
            "rows",
        ],
        json!({
            "id": word("A short name, such as A."),
            "title": written("The option in a few plain words."),
            "summary": written("What is done, and what follows from it for the user."),
            "effort_days": {"type": "number", "minimum": 0, "maximum": knobs::EFFORT_DAYS_MAX,
                "description": "Days of work to carry it out."},
            "reversibility": {"enum": grades},
            "why": written("The reason of the grade."),
            "irreversible_class": {"enum": classes,
                "description": "What the option does that nothing can undo. null when there is no such thing."},
            "rows": rows("The tasks that carry the option out. Empty when the answer is enough."),
        }),
    )
}

fn at_most(max: usize, item: &Value) -> Value {
    json!({"type": "array", "maxItems": max, "items": item})
}

fn rows(what: &str) -> Value {
    let row = object(
        &[
            "key",
            "kind",
            "name",
            "text",
            "footprint",
            "required_tags",
            "deps",
            "goal",
        ],
        json!({
            "key": word("A name for the row in this list, such as r1."),
            "kind": {"enum": [TaskKind::Worker, TaskKind::Research], "description":
                "worker: it changes the repo. research: it finds something out and changes nothing."},
            "name": {"type": "string", "pattern": NAME, "maxLength": knobs::ROW_NAME_MAX,
                "description": "The title of the task."},
            "text": written("All that its worker has to know: it does not see this entry."),
            "footprint": object(&["files", "area"], json!({
                "files": at_most(knobs::ROW_FILES_MAX,
                    &line(PATH, "A path from the root of the repo, as git writes it.")),
                "area": line(LINE, "The part of the product that the task belongs to.")})),
            "required_tags": at_most(knobs::ROW_TAGS_MAX,
                &line(TRIMMED, "What a machine needs to have, such as linux.")),
            "deps": at_most(knobs::ROW_DEPS_MAX,
                &told("A task id, T-<n>, or the `key` of another row of this list.")),
            "goal": line(NAME, "The id of the goal, or `maintenance`."),
        }),
    );
    json!({"type": "array", "items": row, "maxItems": knobs::MAX_FOLLOW_UPS, "description": what})
}

/// The draft that a run writes or judges, and the state that it is told of.
#[derive(Debug, Clone, Copy)]
pub struct Order<'a> {
    pub state: &'a State,
    pub decision: &'a Decision,
    pub draft: &'a DraftSubject,
    pub repo: &'a RepoName,
    /// That of the job: P1 while a task waits for the decision (F2-J3).
    pub priority: Priority,
    pub wait: &'a Wait,
    /// Whether the core can follow a recommendation that no person chose
    /// ([`knobs::DEFAULTS_APPLY`]).
    pub defaults_apply: bool,
}

impl<'a> Order<'a> {
    /// The task that the question is about, or else the one whose job raised it.
    fn task(&self) -> Option<&'a Task> {
        let asked = &self.decision.asked;
        let raiser = || {
            let job = self.state.jobs.get(&asked.raised_by?.job_id)?;
            job.task_id()
        };
        let task_id = match asked.subject {
            Some(DecisionSubject::Task { task_id }) => Some(task_id),
            None => raiser(),
        };
        self.state.tasks.get(&task_id?)
    }

    /// The task that a redesign replaces: it closes, and does not start again.
    pub(super) fn replaced(&self) -> Option<&'a Task> {
        let is_redesign = self.decision.asked.source == DecisionSource::Redesign;
        self.task().filter(|_| is_redesign)
    }

    /// The first words of the page, on where the question comes from.
    pub(super) fn who_asks(&self) -> String {
        self.replaced().map_or_else(
            || "A run of the factory met a question that it could not settle by itself.".to_owned(),
            |task| {
                format!(
                    "The factory could not finish the task {} by itself, and asks how its work goes on.",
                    task.task_id
                )
            },
        )
    }

    /// The tasks that need the decision: the ones that start once an option is
    /// chosen, and then the ones at work.
    fn needed_by(&self) -> Vec<&'a Task> {
        let replaced = self.replaced().map(|task| task.task_id);
        let rows = self.state.rows_that_need(&self.draft.decision_id);
        let mut rows: Vec<&Task> = rows.filter(|row| Some(row.task_id) != replaced).collect();
        rows.sort_by_key(|row| row.state == TaskState::Running);
        rows
    }

    pub(super) fn has_waiting_tasks(&self) -> bool {
        !self.needed_by().is_empty()
    }

    /// The newest draft before the one that is ordered.
    fn earlier_draft(&self) -> Option<u32> {
        let mut before = self.decision.drafts.range(..self.draft.draft_no);
        before.next_back().map(|(&draft_no, _)| draft_no)
    }
}

/// The prompt and the checkout of a drafter. The prompt's words are the core's
/// own, beside numbers, ids that the core gave out and the name the operator
/// enrolled the repo under. The name of a branch is not in it (F5-J33).
///
/// All that somebody else wrote is in the files, for the reason that
/// `render_review_prompt` gives (F2-J43).
pub(super) fn run(job_id: JobId, order: Order<'_>, base_branch: &str) -> (String, pb::Worktree) {
    let mut files = about_the_question(order);
    let earlier = order.earlier_draft();
    if let Some((no, text)) = earlier.and_then(|no| Some((no, earlier_draft_file(order, no)?))) {
        let holds = format!("draft {no} of this decision, and what became of it");
        files.add_cut(EARLIER_DRAFT, &holds, text);
    }
    let others = other_decisions_file(order);
    let has_others = others.is_some();
    if let Some(text) = others {
        files.add_cut(
            OTHER_DECISIONS,
            "the other decisions, each with its id, where it stands and its question",
            text,
        );
    }
    let last_failure = order.wait.last_failure.as_ref();
    let (list, worktree) = files.beside_the_branch(job_id, last_failure, base_branch);
    (render_prompt(order, &list, has_others), worktree)
}

/// The files that say what is asked: the question, the task that it came up in and
/// the tasks that need the answer.
pub(super) fn about_the_question(order: Order<'_>) -> Files {
    let mut files = Files::default();
    files.add_cut(
        QUESTION,
        "the question as it was raised, what was said about it, and options that were seen",
        question_file(order.decision),
    );
    if let Some(task) = order.task() {
        let what = if order.replaced().is_some() {
            "the task that the chosen option replaces"
        } else {
            "the task in which the question came up"
        };
        files.add_cut(
            TASK,
            &format!("{what}, with its area, its tags and its goal"),
            task_file(task, what),
        );
        if task.brief != Brief::default() {
            files.add_cut(
                TASK_BRIEF,
                "the brief of that task: what its runs did, verified, decided and tried in vain",
                brief_file(&format!("The brief of {}", task.task_id), &task.brief),
            );
        }
    }
    if let Some(text) = tried_file(order) {
        files.add(
            TRIED,
            "what was tried on that task: its pull requests with each repair, what was found of the \
             runs that died, and the redesigns before this one",
            text,
        );
    }
    let needed_by = order.needed_by();
    if !needed_by.is_empty() {
        files.add_cut(
            WAITING_TASKS,
            "the tasks that need this decision: the ones that wait for it, and the ones at work on it already",
            waiting_file(&order.draft.decision_id, &needed_by),
        );
    }
    if let Some(text) = findings_file(order) {
        files.add_cut(
            FINDINGS,
            "what this decision waited for since it was asked: what a person proposed, and what \
             the runs of other tasks found or did",
            text,
        );
    }
    files
}

/// Each task that the decision waited for with what it left, and each proposal, the
/// newest first. `None` when no wait brought anything to read.
fn findings_file(order: Order<'_>) -> Option<String> {
    let id = &order.draft.decision_id;
    let ended = order.decision.holds.iter().rev();
    let entries: Vec<String> = ended
        .filter_map(|hold| found(order.state, id, hold))
        .collect();
    (!entries.is_empty()).then(|| {
        list_file(
            &format!("What {id} waited for."),
            "text of a person or of a run",
            entries,
        )
    })
}

/// `None` for a wait that lasts, and for one that brought nothing to read.
fn found(state: &State, id: &DecisionId, hold: &Hold) -> Option<String> {
    hold.released.as_ref()?;
    let task_id = hold.trigger()?;
    let proposal = match &hold.why {
        HeldFor::Steer { by, proposal } => {
            Some(format!("the {} proposed:\n{}", by.name(), quote(proposal)))
        }
        HeldFor::Question | HeldFor::Defer { .. } => None,
    };
    let Some((task, _)) = state.tasks.get(&task_id).zip(hold.done()) else {
        let proposal = proposal?;
        return Some(format!(
            "\n{proposal}{task_id} ended without its work, or waited for {id} itself. So nobody \
             looked into this.\n"
        ));
    };
    let findings = task
        .brief
        .findings
        .as_ref()
        .map(|findings| format!("what the run of {task_id} found:\n{}", quote(findings)));
    let mut title = task.title.clone();
    link::cut(&mut title, LISTED_QUESTION_MAX);
    // They stand above in words, and not once more as JSON.
    let brief = Brief {
        findings: None,
        ..task.brief.clone()
    };
    Some(format!(
        "\n{}{task_id} is done. Its title:\n{}{}the brief of {task_id}:\n{}",
        proposal.unwrap_or_default(),
        quote(&title),
        findings.unwrap_or_default(),
        quote(&brief_text(&brief, FOUND_BRIEF_MAX)),
    ))
}

fn render_prompt(order: Order<'_>, list: &str, has_others: bool) -> String {
    let DraftSubject {
        decision_id: id,
        draft_no,
    } = order.draft;
    let duplicates = if order.decision.can_be_a_duplicate() && has_others {
        format!(
            "## When the question is there already\n\n\
             Look through `{OTHER_DECISIONS}` before you write. When a decision in it asks the \
             same, so that its answer settles this question too, return `duplicate_of` with its id \
             and no `entry`. The file names the repo of a decision when it is not {repo}. Take none that the \
             file marks as not for `duplicate_of`. A question about the same part that needs an \
             answer of its own is no duplicate. When you doubt, write the entry.\n\n",
            repo = order.repo,
        )
    } else {
        String::new()
    };
    let ruled = order.decision.ruled_option().map_or("", |_| {
        " The file also gives the option that the core carries out. Copy its `title`, `summary` and \
         `rows` from there without a change. What the rest of this page asks of `rows` does not hold \
         for it. Its `irreversible_class` can change: when the option does something that no later \
         work can undo, give the class, also when the file has `null`. Its `summary` cannot tell of a \
         danger that you find. So put that into the class, the grade, `why` and \
         `recommendation_why`."
    });
    let earlier = order.earlier_draft().map_or_else(String::new, |no| {
        format!(
            "## The earlier draft\n\n\
             A new draft was ordered after draft {no}, and yours replaces it. Look at the question \
             anew. `{EARLIER_DRAFT}` says what the judge and people found in draft {no}. \
             An option that is still the same keeps its id, and a new option gets an id that \
             the file does not use. The options that the file names as the ones to keep must be in \
             your list, each under its id, or the entry is refused. One that was graded \
             `fundamental` stays `fundamental`.{ruled} The file can end with options of older drafts \
             that draft {no} does not have. Each of them may come back, under the id that it had.\n\n"
        )
    });
    let found = if findings_file(order).is_some() {
        format!(
            "## What {id} waited for\n\n\
             `{FINDINGS}` says what a person proposed after an earlier draft, and what other tasks \
             found or did since. Rest your draft on it, and check it against the code. A proposal \
             that can be done is an option of your list, unless one of the options is the same \
             already. When you leave a proposal out, say in `recommendation_why` why it cannot be \
             done.\n\n"
        )
    } else {
        String::new()
    };
    let duplicate_or_not = if duplicates.is_empty() {
        "Return the structured result with `entry`. `duplicate_of` is not possible here."
    } else {
        "Return the structured result with `entry` or `duplicate_of`, and never with both."
    };
    format!(
        "# Write draft {draft_no} of decision {id}\n\n\
         {who_asks} The factory keeps \
         such a question as a decision: the question, two or more options, and the option that is \
         recommended. Write that entry for {id}. That is the whole job. You decide nothing: you \
         propose, and the rules below say who decides.\n\n\
         ## What you read\n\n\
         The directory `{checkout}` holds the newest state of {repo}. Read it with Read, \
         Glob and Grep. You have no shell and no network.\n\n\
         {beside}\
         {duplicates}{tried}{earlier}{found}{happens}\
         ## Write for a person\n\n\
         A person reads `question`, each `title`, `summary` and `why`, and `recommendation_why`, and \
         often nothing else. That person knows what the product is for. They have not read the \
         code, the task or these files. Use plain words and short sentences. Name no file, function, \
         tool or id of the factory there, and no term that only a programmer of this repo knows: say what \
         it does for them. Say what each option gives them and what it costs them. A `title` has at \
         most ten words. A `summary` has at most three sentences, and `why` and \
         `recommendation_why` at most two. What a \
         programmer needs to know goes into `detail_md`.\n\n\
         {entry}\
         ## How it ends\n\n\
         {duplicate_or_not} When you cannot find out something that matters, say so in `detail_md`, \
         and still recommend the option that is best with what you know.\n",
        checkout = judged::CHECKOUT,
        repo = order.repo,
        beside = what_is_beside(list),
        who_asks = order.who_asks(),
        tried = what_was_tried(order),
        happens = what_happens(order),
        entry = the_entry(order),
    )
}

/// The section of a redesign. An option without a row is refused, so it says how one
/// goes on as before.
fn what_was_tried(order: Order<'_>) -> String {
    let Some(task) = order.replaced() else {
        return String::new();
    };
    let task_id = task.task_id;
    format!(
        "## What was tried\n\n\
         Read `{TASK}` and `{TRIED}` first. They say what {task_id} is for, what was tried on it, and \
         what the runs found that looked into it. Find out why that was not enough, and check it \
         against the code. Each option is another way to what {task_id} is for, or to the part of it \
         that matters most. No option repeats what was tried in vain, unless it says what its runs do \
         in another way.\n\n\
         {as_before}\
         - To give the work up is no option here. A person can drop {task_id} without one.\n\n",
        as_before = going_on_as_before(task),
    )
}

fn going_on_as_before(task: &Task) -> String {
    let (task_id, branch) = (task.task_id, task.branch());
    if task.kind == TaskKind::Research {
        return format!(
            "- To go on as before is an option too, when somebody could want that. It has one row of \
             the kind `research`. The `text` of that row says what {task_id} has to find out, and what \
             the run does in another way than the runs before it.\n\
             - A run of {task_id} changes nothing in the repo, so it left no branch. A new row knows of \
             those runs only what its `text` says.\n"
        );
    }
    format!(
        "- To go on as before is an option too, when somebody could want that. It has one row of the \
         kind `worker`. The `text` of that row says that its work goes on from the branch `{branch}`: \
         its run fetches that branch from `origin` and merges it into its own. It also says \
         what is still wrong there, and what the run does in another way than the runs before it.\n\
         - An option can use a part of that work in the same way. The branch stays, and a row that \
         does not name it starts from the integration branch, without the work of {task_id}. When \
         `{TRIED}` says that the head of a pull request can be the work of a person, each option says \
         in its `summary` whether it uses that work.\n"
    )
}

fn what_happens(order: Order<'_>) -> String {
    let id = &order.draft.decision_id;
    let is_the_users = if order.decision.whose() == Whose::User {
        format!(
            " {id} is marked already as one that only the user answers. Grade its options all the same."
        )
    } else {
        String::new()
    };
    if !order.defaults_apply {
        return format!(
            "## What happens with your draft\n\n\
             The factory checks the entry. Then somebody chooses one of its options, and no work \
             starts before that. The grade of the option that you recommend says who that is:\n\n\
             - `easy`: the driver, who runs the factory for the user.\n\
             - `moderate`: the driver too, once another run has judged the draft.\n\
             - `fundamental`: only the user. The user also decides when any option, recommended or \
             not, has an `irreversible_class`.\n\n\
             So grade what is true. A wrong `easy` keeps a choice from the user that is the user's to \
             make. When you doubt between two grades, take the harder one.{is_the_users}\n\n"
        );
    }
    format!(
        "## What happens with your draft\n\n\
         The factory checks the entry. The grade of the option that you recommend then says who \
         decides:\n\n\
         - `easy`: nobody has to. The factory can follow your recommendation with nobody asked, \
         and start work on it.\n\
         - `moderate`: another run judges it. If that run agrees, the factory can follow it in \
         the same way. If not, it waits until somebody decides.\n\
         - `fundamental`: the user decides. The user also decides when any option, recommended or \
         not, has an `irreversible_class`.\n\n\
         So grade what is true, and not what gets the decision through. A wrong `easy` can start \
         work that nobody has looked at. When you doubt between two grades, take the harder one.{is_the_users}\n\n"
    )
}

fn the_entry(order: Order<'_>) -> String {
    let id = &order.draft.decision_id;
    let is_redesign = order.decision.asked.source == DecisionSource::Redesign;
    let nothing = if is_redesign {
        "Each option has at least one row, and an option with none is refused."
    } else {
        "To leave things as they are is an option too, when somebody could want that. `rows` is \
         empty when the answer itself is enough."
    };
    let replaced = order.replaced().map_or_else(String::new, |task| {
        let task_id = task.task_id;
        format!(
            " `{task_id}` does not start again: it closes once an option is chosen. So the rows of \
             each option hold all of its work that is still to do, and no `deps` names `{task_id}` or \
             a task that waits for it."
        )
    });
    let replaces_research = order
        .replaced()
        .filter(|task| task.kind == TaskKind::Research);
    let of_research = replaces_research.map_or_else(String::new, |task| {
        format!(
            " `{}` is a `research` task, and other tasks can wait for what it finds. So the first row \
             of each option is of the kind `research` too.",
            task.task_id
        )
    });
    let waiting = if order.has_waiting_tasks() {
        format!(
            " `{WAITING_TASKS}` holds the tasks that need {id}. One that waits starts by itself \
             once an option is chosen, and is told which. So no row repeats the work of a task in that \
             file."
        )
    } else if is_redesign {
        String::new()
    } else {
        format!(" No task waits for {id}. So an option that needs work has a row for it.")
    };
    let priority = if order.priority == Priority::P1 {
        "`P1`, because work waits for it"
    } else {
        "`P2` when it changes how the product itself works, and `P3` otherwise. No task waits for it \
         now, so it is not `P1`"
    };
    let from_the_task = if order.task().is_some() {
        format!(
            "Take `area`, `required_tags` and `goal` from `{TASK}`, unless the work differs in one of \
             them. When it has no goal, `goal` is `maintenance`."
        )
    } else {
        "`goal` is `maintenance`.".to_owned()
    };
    format!(
        "## The entry\n\n\
         The factory refuses an entry that breaks a rule of this section, and another run then \
         writes it anew. The whole entry has at most {entry_max} bytes as JSON. A longer one is \
         refused, and not cut. Fill in every field: only a list, `area` and `detail_md` can be empty. An \
         `id` or a `key` is one word of at most {word_max} letters, digits, `.`, `_` and `-`, and begins with a \
         letter or a digit. No two options have the same `id`, and no two rows of a list the same \
         `key`.\n\n\
         - `question`: what has to be decided, in one or two sentences, so that a choice of one option \
         answers it. You may put it better than `{QUESTION}` does, but ask the same.\n\
         - `options`: at least two that somebody could really choose. {nothing} Each option has:\n  \
         - `id`: a short name, such as `A`.\n  \
         - `title`: the option in a few words.\n  \
         - `summary`: what is done, and what follows from it for the user.\n  \
         - `effort_days`: how long the runs of the factory need to carry it out, and not a person, in days \
         of 24 hours. A run works without a break. So a small change of one file with its test is about \
         0.02, which is half an hour. It goes from 0 to {effort_max}.\n  \
         - `reversibility`: how much work it is to undo the option later, once other work was built \
         on it. {GRADES}\n  \
         - `why`: the reason of that grade, in at most {text_max} bytes as JSON.\n  \
         - `irreversible_class`: what the option does that no later work can undo. {CLASSES} `null`: none of these. A new repo of the factory is none of them. This is another \
         question than the grade, so fill in both.\n  \
         - `rows`: the tasks that carry the option out, at most {rows_max}.{replaced}{waiting} Each \
         row has a `key` such as `r1` that is not the id of a task, a `kind`, a `name` of at \
         most {name_max} characters, and a `text` with all that its run has to know, \
         because the run does not see this entry. The `kind` is `worker` for a task that changes the \
         repo. It is `research` for one that only finds something out: its run reads the repo, has no \
         shell and no network, and changes nothing. A row that needs the answer names the `research` \
         row in its `deps`, and its run then gets what was found. Take `research` only for what an \
         option cannot do without and what takes more reading of the repo than you have room for. No run can \
         look at a page of the web or at the output of a command, so do not ask it for one.{of_research} `footprint` has the `files` that it will change, at most {files_max} and none for `research`, and the `area` that it belongs to. \
         A file is a path from the root of the repo as git writes it, such as `src/a.rs`, or `src/**` for all \
         that a directory holds. \
         `required_tags` say which machine it needs, at most {tags_max}. \
         `deps` names what has to be done before it, at most {deps_max}: a `key` of the same list or \
         the id of a task. A task that was dropped cannot be named, and no row waits for itself, also not \
         through other rows. The `name`, the `area`, the `goal`, each file and each tag are one line, \
         with no tab and no other control character. A file or a tag has no space before or after it. {from_the_task}\n\
         - `recommended`: the `id` of the option that you would choose.\n\
         - `recommendation_why`: why that one, and why not the others.\n\
         - `undo_plan`: how to undo the option that you recommend. `files`, `config` and `knobs` name \
         what has to be set back, `prs` the pull requests that exist already, and `rows` the tasks \
         that would undo it, at most {rows_max} and in the form above. It is `null` only when the option that you recommend has \
         an `irreversible_class`. When there is nothing to undo, give the plan with empty lists.\n\
         - `priority`: how much {id} matters to the person who works through the open decisions. \
         {priority}.\n\
         - `detail_md`: the technical part, as Markdown. Say what you found in the code and where, \
         how each option would be built, and what you could not find out.\n\n",
        entry_max = knobs::DECISION_ENTRY_MAX,
        word_max = knobs::OPTION_ID_MAX,
        effort_max = knobs::EFFORT_DAYS_MAX,
        text_max = knobs::DECISION_TEXT_MAX,
        rows_max = knobs::MAX_FOLLOW_UPS,
        name_max = knobs::ROW_NAME_MAX,
        deps_max = knobs::ROW_DEPS_MAX,
        files_max = knobs::ROW_FILES_MAX,
        tags_max = knobs::ROW_TAGS_MAX,
    )
}

pub(super) fn quoted_list<'t>(items: impl IntoIterator<Item = &'t str>) -> String {
    let items: String = items.into_iter().map(quote).collect();
    if items.is_empty() {
        "none\n".to_owned()
    } else {
        items
    }
}

pub(super) fn question_file(decision: &Decision) -> String {
    let asked = &decision.asked;
    let text = if asked.source == DecisionSource::Redesign {
        "text of the factory, or of a run that looked into the task"
    } else {
        "text of the run that raised it"
    };
    format!(
        "The question of {}, as it was raised. {}\n\nquestion:\n{}what was said about it:\n{}\
         options that were seen:\n{}",
        asked.decision_id,
        whose(text),
        quote(&asked.question),
        quote(&asked.context),
        quoted_list(asked.options_seen.iter().map(String::as_str)),
    )
}

/// `what` says what the task is to the reader.
pub(super) fn task_file(task: &Task, what: &str) -> String {
    let goal = task.goal.map(|goal| goal.to_string());
    format!(
        "{}, {what}. {}\n\narea:\n{}tags:\n{}goal:\n{}title:\n{}\
         text:\n{}",
        task.task_id,
        whose("text of the task"),
        quote(&task.footprint.area),
        quoted_list(task.required_tags.iter().map(String::as_str)),
        quoted_list(goal.as_deref()),
        quote(&task.title),
        quote(&task.text),
    )
}

/// What the run has to keep stands before the entry, so that a cut takes the end
/// of the entry.
fn earlier_draft_file(order: Order<'_>, draft_no: u32) -> Option<String> {
    let decision = order.decision;
    let id = &order.draft.decision_id;
    let draft = decision.drafts.get(&draft_no)?;
    let entry: &Entry = &draft.entry;
    let keep = decision.options_to_keep(order.draft.draft_no);
    // A draft can come in after the one that was ordered later, so its options
    // are missing there.
    let lost = keep.iter().filter(|id| entry.option(id).is_none());
    let lost = lost.filter_map(|id| {
        let mut drafts = decision.drafts.values().rev();
        drafts.find_map(|draft| draft.entry.option(id))
    });
    let lost: Vec<String> = lost.map(as_json).collect();
    let marks = [
        ("fundamental", &decision.fundamental),
        ("irreversible", &decision.irreversible),
    ];
    let marks = marks.into_iter().filter_map(|(what, mark)| {
        let Mark { by, reason } = mark.as_ref()?;
        let by = match by {
            MarkedBy::Drafter { draft_no } => format!("draft {draft_no}"),
            MarkedBy::Judge { judgment_id, .. } => format!("the judge ({judgment_id})"),
            MarkedBy::Driver => "the driver".to_owned(),
            MarkedBy::User => "the user".to_owned(),
        };
        Some(format!("{id} is {what}, by {by}:\n{}", quote(reason)))
    });
    let verdict = draft.verdict.and_then(|judgment_id| {
        let judgment = order.state.judgments.get(&judgment_id)?;
        Some(format!(
            "The judge of draft {draft_no} ({judgment_id}):\n{}",
            quote(&as_json(&judgment.judged))
        ))
    });
    let lost = if lost.is_empty() {
        String::new()
    } else {
        format!(
            "options to keep that draft {draft_no} does not have:\n{}",
            quoted_list(lost.iter().map(String::as_str))
        )
    };
    let ruled = decision
        .ruled_option()
        .map_or_else(String::new, |(ruled_in, option)| {
            format!(
                "the option that the core carries out, as draft {ruled_in} has it:\n{}",
                quote(&as_json(option))
            )
        });
    let file = format!(
        "Draft {draft_no} of {id}. {}\n\noptions to keep, by their id:\n{}{ruled}{}{}{lost}{}",
        whose("text of the runs and the people before you"),
        quoted_list(keep.iter().map(|id| id.0.as_str())),
        verdict.unwrap_or_default(),
        marks.collect::<String>(),
        entry_text(entry, draft_no),
    );
    let gone = only_in_older(decision, draft_no, entry, keep);
    if gone.is_empty() {
        return Some(file);
    }
    let room = FILE_MAX.saturating_sub(file.len() + LIST_HEAD_MAX);
    let (listed, left_out) = fitting(gone, room);
    Some(format!(
        "{file}options of older drafts that draft {draft_no} does not have, the newest first.\
         {left_out}\n{listed}"
    ))
}

/// The fields of a part of an entry, but for these.
fn without(part: &impl serde::Serialize, names: &[&str]) -> Map<String, Value> {
    let part = json!(part);
    let fields = part.as_object().into_iter().flatten();
    let kept = fields.filter(|(name, _)| !names.contains(&name.as_str()));
    kept.map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// The entry of a draft as a file holds it. A cut takes the end, so all options and
/// the recommendation come first: without their lists, an entry of the largest size
/// always fits (F2-J98). Then come the rows, first those of the recommended option,
/// the undo plan and the technical part.
pub(super) fn entry_text(entry: &Entry, draft_no: u32) -> String {
    let options = entry.options.iter();
    let options: Vec<_> = options.map(|option| without(option, &["rows"])).collect();
    let mut shown = without(entry, &["undo_plan", "detail_md"]);
    shown.insert("options".to_owned(), json!(options));
    let mut options: Vec<&DecisionOption> = entry.options.iter().collect();
    options.sort_by_key(|option| option.id != entry.recommended);
    let rows = options.into_iter().map(|option| {
        let (id, rows) = (&option.id, quote(&as_json(&option.rows)));
        format!("the `rows` of option {id}:\n{rows}")
    });
    format!(
        "the entry of draft {draft_no}, but for its `rows`, `undo_plan` and `detail_md`:\n{}{}its \
         `undo_plan`:\n{}its `detail_md`:\n{}",
        quote(&as_json(&shown)),
        rows.collect::<String>(),
        quote(&as_json(&entry.undo_plan)),
        quoted_list(Some(entry.detail_md.as_str()).filter(|text| !text.is_empty())),
    )
}

/// The newest version of each option that neither the newest draft nor the list of
/// options to keep has.
fn only_in_older(
    decision: &Decision,
    newest: u32,
    entry: &Entry,
    keep: BTreeSet<&OptionId>,
) -> Vec<String> {
    let mut known = keep;
    known.extend(entry.options.iter().map(|option| &option.id));
    let before = decision.drafts.range(..newest).rev();
    let options = before.flat_map(|(_, draft)| &draft.entry.options);
    let gone = options.filter(|option| known.insert(&option.id));
    gone.map(|option| {
        let shown = json!({"id": option.id, "title": option.title, "summary": option.summary});
        quote(&as_json(&shown))
    })
    .collect()
}

/// A run copies what it reads here. So each character that `quote` would drop, or
/// break a line at, is written as an escape.
fn as_json(value: &impl serde::Serialize) -> String {
    let json = serde_json::to_string_pretty(value).unwrap_or_default();
    let shown = json.chars().map(|c| {
        let is_lost = c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        // A line break is of the layout: `serde_json` escapes one in a text.
        if is_lost && c != '\n' {
            format!("\\u{:04x}", u32::from(c))
        } else {
            c.to_string()
        }
    });
    shown.collect()
}

/// A task that is at work has no text here: it does not start again.
fn waiting_file(id: &DecisionId, needed_by: &[&Task]) -> String {
    let entry = |task: &&Task| {
        let (task_id, title) = (task.task_id, quote(&task.title));
        if task.state == TaskState::Running {
            return format!("\n{task_id}, at work on it already\ntitle:\n{title}");
        }
        let mut text = task.text.clone();
        link::cut(&mut text, LISTED_TASK_MAX);
        format!("\n{task_id}, waits\ntitle:\n{title}text:\n{}", quote(&text))
    };
    list_file(
        &format!("The tasks that need {id}."),
        "text of a task",
        needed_by.iter().map(entry).collect(),
    )
}

/// The other decisions: first the ones that are not closed, and of each kind the
/// newest first. `None` when there is none.
fn other_decisions_file(order: Order<'_>) -> Option<String> {
    let others = order.state.decisions.values();
    let id = &order.draft.decision_id;
    let mut others: Vec<&Decision> = others.filter(|d| d.asked.decision_id != *id).collect();
    others.sort_by_key(|other| (other.is_closed(), Reverse(other.raised_seq)));
    let entry = |other: &Decision| {
        let mut question = other.asked.question.to_string();
        link::cut(&mut question, LISTED_QUESTION_MAX);
        let repo = &other.asked.repo;
        let elsewhere = if repo == order.repo {
            String::new()
        } else {
            format!(", in {repo}")
        };
        format!(
            "\n{}{elsewhere}, {}\n{}",
            other.asked.decision_id,
            standing(order.decision, other),
            quote(&question)
        )
    };
    let entries: Vec<String> = others.into_iter().map(entry).collect();
    (!entries.is_empty()).then(|| {
        list_file(
            "The other decisions.",
            "a question that a run raised",
            entries,
        )
    })
}

/// A list of whole entries, as many as a file has room for. The others are
/// counted.
fn list_file(what: &str, text: &str, entries: Vec<String>) -> String {
    let (listed, left_out) = fitting(entries, FILE_MAX - LIST_HEAD_MAX);
    format!("{what}{left_out} {}\n{listed}", whose(text))
}

/// The entries that fit into `room` bytes, and how many do not.
fn fitting(entries: Vec<String>, mut room: usize) -> (String, String) {
    let all = entries.len();
    let fits = |entry: &String| {
        let left = room.checked_sub(entry.len());
        room = left.unwrap_or_default();
        left.is_some()
    };
    let listed: Vec<String> = entries.into_iter().take_while(fits).collect();
    let note = match all - listed.len() {
        0 => String::new(),
        left_out => format!(" {left_out} more are left out."),
    };
    (listed.concat(), note)
}

/// Where another decision stands, and whether `decision` cannot close as a
/// duplicate of it (flow 2 §11, refusal 11).
fn standing(decision: &Decision, other: &Decision) -> &'static str {
    match decision.check_duplicate_of(other) {
        Err(NoDuplicate::NoAnswer) => return "closed with no answer, not for `duplicate_of`",
        Err(NoDuplicate::AnsweredByTheDriver) => {
            return "answered by the driver, not for `duplicate_of`";
        }
        // The decision itself is not in the list.
        Err(NoDuplicate::Itself) | Ok(()) => {}
    }
    match &other.state {
        DecisionState::Raised | DecisionState::Open | DecisionState::Held { .. } => {
            "not answered yet"
        }
        DecisionState::Defaulted => "the recommendation applies",
        DecisionState::Answered { .. } => "answered",
    }
}
