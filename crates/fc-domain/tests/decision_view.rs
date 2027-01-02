//! Flow 2 §9: which questions a person sees, in which order, and what a page
//! says. The whole pages are in `fc-core`, `tests/decision_views.rs`.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::{Value, json};

const BLOCKING: View = View {
    which: Which::Open,
    sort: Sort::Blocking,
};

fn of(person: Person) -> View {
    View {
        which: Which::For(person),
        ..BLOCKING
    }
}

/// A reader who sees a time as minutes after the start.
fn reader(person: Person) -> Reader {
    Reader {
        person,
        defaults_apply: true,
        time: |at| format!("+{}m", (at.0 - T0.0) / 60_000),
    }
}

const USER: fn() -> Reader = || reader(Person::User);

/// The page as text, with a `|` before each line that somebody else wrote.
fn text(lines: &[Line]) -> String {
    let lines = lines.iter().map(|line| match line {
        Line::Core(text) | Line::Command(text) | Line::Terminal(text) => format!("{text}\n"),
        Line::Quote(text) => format!("| {text}\n"),
    });
    lines.collect()
}

/// The page in the browser has to get each line of a list too.
#[track_caller]
fn list(sim: &Sim, view: View) -> String {
    let printed = sim.state.decision_list(view, 0, USER());
    let List {
        head,
        decisions,
        left_out,
    } = sim.state.decisions_listed(view, USER());
    let decisions = decisions.iter().flat_map(|listed| &listed.about);
    let given = head.iter().chain(decisions).chain(&left_out);
    assert_reach_the_page(printed.iter(), given);
    text(&printed)
}

/// The ids of the list, in its order.
fn order(sim: &Sim, view: View) -> Vec<String> {
    let list = list(sim, view);
    let ids = list
        .lines()
        .filter_map(|line| line.split_once(". Decision "));
    ids.map(|(_, id)| id.to_owned()).collect()
}

#[track_caller]
fn page(sim: &Sim, id: &str, person: Person) -> String {
    text(&decision_shown(&sim.state, id, reader(person)))
}

#[track_caller]
fn assert_has(page: &str, part: &str) {
    assert!(page.contains(part), "no\n{part}\nin\n{page}");
}

fn row(n: u64, needs: &[&str], deps: &[u64]) -> EventBody {
    let edge = |dep: &u64| Edge {
        task_id: TaskId(*dep),
        until: Until::Done,
    };
    EventBody::TaskCreated(TaskCreated {
        needs: needs.iter().map(|id| (*id).into()).collect(),
        deps: deps.iter().map(edge).collect(),
        ..without_area(n)
    })
}

fn easy() -> [Value; 2] {
    [option("A", "easy"), option("B", "easy")]
}

fn moderate() -> [Value; 2] {
    [option("A", "moderate"), option("B", "easy")]
}

/// `drafted`, with fields of the entry replaced.
fn drafted_with(id: &str, draft_no: u32, options: &[Value], fields: &Value) -> EventBody {
    let EventBody::DecisionPosted(posted) = drafted(id, draft_no, options) else {
        panic!("a draft")
    };
    let mut entry = serde_json::to_value(&posted.entry).expect("an entry");
    for (name, value) in fields.as_object().expect("fields") {
        entry[name] = value.clone();
    }
    EventBody::DecisionPosted(DecisionPosted {
        entry: serde_json::from_value(entry).expect("an entry"),
        ..posted
    })
}

fn sim(events: impl IntoIterator<Item = EventBody>) -> Sim {
    let mut sim = Sim::new();
    for event in events {
        fold(&mut sim, event);
    }
    sim
}

/// Folds the event with no rule after it: a rule could launch or carry.
fn fold(sim: &mut Sim, body: EventBody) {
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: sim.clock,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
    sim.state.last_seq += 1;
}

fn wait_minutes(sim: &mut Sim, minutes: i64) {
    sim.advance(Span::mins(minutes));
    let now = tick(sim.state.tick_no + 1, sim.clock, TickTrigger::Input);
    fold(sim, now);
}

/// D-1, with draft 1 of these options.
fn with_draft(options: &[Value]) -> Sim {
    let mut sim = sim([tick(1, T0, TickTrigger::Input), raised("D-1")]);
    wait_minutes(&mut sim, 1);
    fold(&mut sim, drafted("D-1", 1, options));
    sim
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "it sets the direction", Person::Driver))
}

fn steered(by: Person) -> EventBody {
    EventBody::DecisionSteered(DecisionSteered {
        decision_id: "D-1".into(),
        proposal: words("why not a database?"),
        by,
    })
}

fn deferred(until: u64) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: "D-1".into(),
        until: TaskId(until),
        by: Person::Driver,
    })
}

fn held(until: u64, cause: HoldCause) -> EventBody {
    EventBody::DecisionHeld(DecisionHeld {
        decision_id: "D-1".into(),
        until: TaskId(until),
        cause,
    })
}

fn released(trigger: u64, outcome: ReleaseOutcome) -> EventBody {
    EventBody::DecisionReleased(DecisionReleased {
        decision_id: "D-1".into(),
        trigger: TaskId(trigger),
        outcome,
    })
}

// ---------- which ones, and in which order ----------

#[test]
fn the_question_that_holds_up_the_most_work_comes_first() {
    let sim = sim([
        raised("D-2"),
        raised("D-1"),
        raised("D-3"),
        drafted_with("D-3", 1, &easy(), &json!({"priority": "P1"})),
        drafted("D-2", 1, &easy()),
        drafted("D-1", 1, &easy()),
        row(1, &["D-1"], &[]),
        row(2, &["D-1"], &[]),
        row(3, &[], &[2]),
        row(4, &["D-2"], &[]),
    ]);
    let by_priority = View {
        sort: Sort::Priority,
        ..BLOCKING
    };

    assert_eq!(order(&sim, BLOCKING), ["D-1", "D-2", "D-3"]);
    assert_eq!(order(&sim, by_priority), ["D-3", "D-2", "D-1"]);
    let first = |view| text(&sim.state.next_decision(view, USER()));
    let of_three = |id| format!("Decision {id} asks, as the first of 3 questions that wait for");
    assert!(first(BLOCKING).starts_with(&of_three("D-1")));
    assert!(first(by_priority).starts_with(&of_three("D-3")));
    assert_has(
        &list(&sim, BLOCKING),
        "It holds up 3 tasks. Its priority is P2.",
    );
    assert_has(
        &list(&sim, BLOCKING),
        "It holds up 1 task. Its priority is P2.",
    );
    assert_has(
        &list(&sim, BLOCKING),
        "It holds up no task. Its priority is P1.",
    );
}

#[test]
fn of_two_equal_questions_the_older_one_comes_first() {
    let ids = ["D-2", "D-10", "D-1"];
    let raise = ids.map(raised);
    let post = ids.map(|id| drafted(id, 1, &easy()));
    let sim = sim(raise.into_iter().chain(post));

    for sort in [Sort::Blocking, Sort::Priority] {
        assert_eq!(
            order(
                &sim,
                View {
                    which: Which::Open,
                    sort
                }
            ),
            ids
        );
    }
}

/// F2-J14: a redesign holds a `blocked` task. A task that runs is not held up,
/// and one that waits for two of them counts once.
#[test]
fn a_task_counts_while_it_has_not_started_and_only_once() {
    let moved = |n, to| changed(n, TaskState::QUEUED, to, TransitionCause::Hold);
    let sim = sim([
        raised("D-1"),
        drafted("D-1", 1, &easy()),
        row(1, &["D-1"], &[]),
        row(2, &["D-1"], &[]),
        row(3, &["D-1"], &[]),
        row(4, &["D-1"], &[]),
        moved(
            1,
            TaskState::Blocked {
                reason: BlockedReason::Redesign,
            },
        ),
        moved(
            2,
            TaskState::Paused {
                reason: "later".into(),
            },
        ),
        moved(3, TaskState::Running),
        moved(4, TaskState::Done { finished_by: None }),
        row(5, &[], &[1, 2]),
        row(10, &[], &[1]),
        moved(
            10,
            TaskState::Dropped {
                reason: DropReason::User,
            },
        ),
        row(11, &[], &[1]),
        moved(11, TaskState::Done { finished_by: None }),
        row(13, &[], &[1]),
        moved(13, TaskState::Running),
        row(12, &["D-1"], &[]),
        moved(
            12,
            TaskState::Dropped {
                reason: DropReason::User,
            },
        ),
        row(6, &["D-1"], &[5]),
        row(7, &[], &[6]),
        row(8, &[], &[3]),
        row(9, &[], &[7]),
    ]);

    assert_has(&list(&sim, BLOCKING), "It holds up 6 tasks.");
    assert_has(
        &page(&sim, "D-1", Person::User),
        "3 tasks wait for the answer, and 3 more wait for them:\n  T-1 (blocked until it has a new \
         plan):\n| task 1\n  T-2 (paused):\n| task 2\n  T-6 (queued):\n| task 6\nRunning already, \
         and not stopped: T-3.\n",
    );
}

#[test]
fn a_need_on_a_duplicate_counts_for_the_last_decision_of_the_chain() {
    let sim = sim([
        raised("D-1"),
        raised("D-2"),
        raised("D-3"),
        drafted("D-3", 1, &easy()),
        row(1, &["D-1"], &[]),
        superseded("D-1", "D-2"),
        superseded("D-2", "D-3"),
        row(2, &["D-1"], &[]),
    ]);

    assert_eq!(order(&sim, BLOCKING), ["D-3"]);
    assert_has(&list(&sim, BLOCKING), "It holds up 2 tasks.");
}

/// D-1 is the user's, D-2 the driver's, D-3 not rated, D-4 the user's and held,
/// D-5 has no draft, D-6 applies by default, and D-7 is closed.
fn one_of_each() -> Sim {
    let ids = ["D-1", "D-2", "D-3", "D-4", "D-5", "D-6", "D-7"];
    let mut sim = sim(ids.map(raised));
    for id in ["D-1", "D-2", "D-4", "D-6", "D-7"] {
        fold(&mut sim, drafted(id, 1, &easy()));
    }
    for event in [
        drafted("D-3", 1, &moderate()),
        fundamental("D-1"),
        fundamental("D-4"),
        defaulted("D-6", 1, "A"),
        withdrawn("D-7"),
        row(9, &[], &[]),
    ] {
        fold(&mut sim, event);
    }
    let held = sim.state.decisions.get_mut(&"D-4".into()).expect("D-4");
    held.state = DecisionState::Held { until: TaskId(9) };
    sim
}

#[test]
fn each_person_gets_the_questions_that_are_theirs_and_hears_of_the_others() {
    let sim = one_of_each();
    let applies = "The recommended option applies already, and nobody has to answer: D-6.\n";

    assert_eq!(order(&sim, BLOCKING), ["D-1", "D-2", "D-3"]);
    assert_eq!(sim.state.questions_to_answer(), 3);
    assert_eq!(order(&sim, of(Person::Driver)), ["D-2"]);
    assert_eq!(order(&sim, of(Person::User)), ["D-1", "D-4"]);
    assert_has(
        &list(&sim, BLOCKING),
        &format!(
            "Not in this list: decision D-4 (the user's, held until T-9 ends), D-5 (draft 1 is not \
             written yet).\n{applies}"
        ),
    );
    assert_has(
        &list(&sim, of(Person::User)),
        "   D-4 is the user's decision, because it sets the direction (fundamental).\n   It is held \
         until T-9 has ended.\n",
    );
    assert_has(
        &list(&sim, of(Person::Driver)),
        &format!(
            "`core decision next --for driver` prints the first one in full, with the command that \
             answers it. `core decision show <id>` prints any other.\nNot in this list: decision \
             D-1 (the user's), D-3 (draft 1 is not judged yet), D-4 (the user's, held until T-9 \
             ends), D-5 (draft 1 is not written yet).\n{applies}"
        ),
    );
}

const ALL: View = View {
    which: Which::All,
    ..BLOCKING
};

/// F2-J117. The other lists name ten decisions that they leave out.
#[test]
fn a_flag_lists_every_decision_that_is_not_closed() {
    let sim = one_of_each();

    assert_eq!(order(&sim, ALL), ["D-1", "D-2", "D-3", "D-5", "D-6", "D-4"]);
    let all = list(&sim, ALL);
    assert!(
        all.starts_with(
            "6 decisions are not closed. The one that holds up the most work is first.\n"
        ),
        "{all}"
    );
    assert_has(
        &all,
        "Decision D-5\n| which store?\n   D-5 is not rated yet: the drafter of draft 1 has not \
         finished, and what it finds can still make this the user's decision.\n   It holds up no \
         task. It was asked at",
    );
    assert_has(
        &all,
        "\n   Option \"A\" is the default of D-6 and applies now.\n",
    );
    for absent in ["core decision next", "Not in this list", "applies already"] {
        assert!(!all.contains(absent), "{all}");
    }
    let one = crate::sim([raised("D-1")]);
    assert!(list(&one, ALL).starts_with("1 decision is not closed.\n"));
    assert_eq!(list(&Sim::new(), ALL), "No decision is open.\n");
}

#[test]
fn a_list_names_ten_of_the_others_the_newest_defaults_first_and_the_flag_for_all() {
    let list_of = |n: u64, is_default: bool| {
        let mut sim = Sim::new();
        for n in 1..=n {
            let id = format!("D-{n}");
            fold(&mut sim, raised(&id));
            if is_default {
                fold(&mut sim, drafted(&id, 1, &easy()));
                fold(&mut sim, defaulted(&id, 1, "A"));
            }
        }
        list(&sim, BLOCKING)
    };
    let applies = "The recommended option applies already, and nobody has to answer: ";
    let flag = "`core decision list --all` prints every one.\n";

    assert!(list_of(10, true).ends_with(&format!(
        "{applies}D-10, D-9, D-8, D-7, D-6, D-5, D-4, D-3, D-2, D-1.\n"
    )));
    assert!(list_of(11, true).ends_with(&format!(
        "{applies}D-11, D-10, D-9, D-8, D-7, D-6, D-5, D-4, D-3, D-2 and 1 more. {flag}"
    )));
    assert!(list_of(10, false).ends_with("D-10 (draft 1 is not written yet).\n"));
    assert!(list_of(11, false).ends_with(&format!(
        "D-10 (draft 1 is not written yet) and 1 more. {flag}"
    )));
}

/// Nobody can use the answer of a held one before its task has ended.
#[test]
fn a_held_question_comes_after_every_other_one() {
    let mut sim = one_of_each();
    fold(&mut sim, row(1, &["D-4"], &[]));

    assert_eq!(order(&sim, of(Person::User)), ["D-1", "D-4"]);
    fold(&mut sim, withdrawn("D-1"));
    assert!(
        text(&sim.state.next_decision(of(Person::User), USER())).starts_with(
            "Decision D-4 asks, as the only question that waits for the user:\n| which \
             store?\n\nD-4 is the user's decision, because it sets the direction \
             (fundamental).\nIt is held until T-9 has ended.\n"
        )
    );
}

#[test]
fn a_core_with_no_decision_says_so_in_one_sentence() {
    let empty = Sim::new();

    for (view, said) in [
        (BLOCKING, "No question waits for an answer.\n"),
        (of(Person::User), "No question waits for the user.\n"),
        (of(Person::Driver), "No question waits for the driver.\n"),
    ] {
        assert_eq!(list(&empty, view), said);
        assert_eq!(text(&empty.state.decision_list(view, 3, USER())), said);
        assert_eq!(text(&empty.state.next_decision(view, USER())), said);
    }
}

#[test]
fn with_no_question_to_answer_next_names_the_ones_that_are_not_ready() {
    let sim = sim([raised("D-1")]);

    assert_eq!(
        text(&sim.state.next_decision(BLOCKING, USER())),
        "No question waits for an answer.\nNot in this list: decision D-1 (draft 1 is not written \
         yet).\n"
    );
}

#[test]
fn a_long_list_comes_in_parts_and_each_names_the_command_for_the_next() {
    let ids: Vec<String> = (1..=101).map(|n| format!("D-{n}")).collect();
    let raise = ids.iter().map(|id| raised(id));
    let post = ids.iter().map(|id| drafted(id, 1, &easy()));
    let mark = ids.iter().map(|id| fundamental(id));
    let sim = sim(raise.chain(post).chain(mark));
    let view = View {
        which: Which::For(Person::User),
        sort: Sort::Priority,
    };
    let part = |skip| text(&sim.state.decision_list(view, skip, USER()));
    let next = "more come after these: `core decision list --for user --sort priority --skip";

    let [first, second, last] = [0, 50, 100].map(part);

    assert!(first.starts_with(
        "101 questions wait for the user. The one with the highest priority is first.\n\n1. \
         Decision D-1\n"
    ));
    assert_has(&first, &format!("\n51 {next} 50`.\n"));
    assert!(first.contains("\n50. Decision D-50\n") && !first.contains("51. Decision"));
    assert_has(
        &second,
        "The first 50 are left out. Each answer moves the others up, so a question can be missing here. To see every one, start again without `--skip`.\n\n51. Decision D-51\n",
    );
    assert_has(&second, &format!("\n1 {next} 100`.\n"));
    assert_has(&last, "\n101. Decision D-101\n");
    assert!(!last.contains("more come after"));
    let ends_at_the_last = part(51);
    assert_has(&ends_at_the_last, "\n101. Decision D-101\n");
    assert!(!ends_at_the_last.contains("more come after"));

    let others = list(&sim, of(Person::Driver));
    assert_has(
        &others,
        "D-10 (the user's) and 91 more. `core decision list --all` prints every one.\n",
    );
}

#[test]
fn the_list_shows_the_first_300_bytes_of_a_question() {
    for (bytes, note) in [
        (300, ""),
        (
            301,
            "  1 more byte is left out. `core decision show D-1` prints the whole text.\n",
        ),
    ] {
        let long = json!({"question": "x".repeat(bytes)});
        let sim = sim([raised("D-1"), drafted_with("D-1", 1, &easy(), &long)]);
        let shown = format!(
            "| {}\n{note}   D-1 is the driver's decision.\n   It holds up no task.",
            "x".repeat(300)
        );
        assert_has(&list(&sim, BLOCKING), &shown);
    }
}

// ---------- the page ----------

/// An id that is no plain word cannot be a word of the command.
#[test]
fn the_command_quotes_no_id_that_a_shell_could_read_as_more_than_a_word() {
    let sim = with_draft(&[option("A; rm", "easy"), option("B", "easy")]);

    let page = page(&sim, "D-1", Person::User);

    assert_has(&page, "Option \"A; rm\", which is recommended:\n");
    assert_has(
        &page,
        "An answer is final.\nTo answer, run one of these:\n    core decision answer D-1 --draft 1 \
         --option <option>\n  <option> is \"A; rm\" here: quote it as your shell needs.\n    core \
         decision answer D-1 --draft 1 --option B\n  Add `--note",
    );
}

/// Refusal 4: the driver cannot choose an option that a draft graded
/// `fundamental`, also when a later draft says less.
#[test]
fn the_driver_sees_which_options_only_the_user_can_choose() {
    let mut sim = with_draft(&[option("A", "easy"), option("B", "fundamental")]);
    fold(&mut sim, redraft("D-1"));
    fold(&mut sim, drafted("D-1", 2, &easy()));
    let answer = |option| format!("    core decision answer D-1 --draft 2 --option {option}\n");
    let [a, b] = ["A", "B"].map(answer);

    let for_the_driver = page(&sim, "D-1", Person::Driver);

    assert_has(
        &for_the_driver,
        &format!(
            "An answer is final.\nTo answer, run this:\n{a}Only the user can choose option B.\nWith \
             the user's own token, run this:\n{b}"
        ),
    );
    assert_has(
        &page(&sim, "D-1", Person::User),
        &format!("An answer is final.\nTo answer, run one of these:\n{a}{b}"),
    );
    assert_has(
        &for_the_driver,
        "  It is hard to undo later: it sets the direction, so to undo it is to start that part \
         over.\n  An earlier draft found that, and no later one can take it back.\n  What \
         this draft says about it:\n| B is easy\n",
    );
    assert_has(
        &for_the_driver,
        "\nDraft 1. Draft 2 replaced it.\n\nOption A, which is recommended:\n",
    );
    assert_eq!(
        for_the_driver
            .matches("An earlier draft found that")
            .count(),
        1
    );
}

#[test]
fn an_option_that_cannot_be_undone_says_what_it_does() {
    for (class, why) in [
        ("outward", "it reaches people outside the factory"),
        ("paid", "it spends money"),
        (
            "user-data",
            "it can delete or change what users have stored",
        ),
        ("security-model", "it changes how the product is protected"),
        (
            "credentials",
            "it uses or changes passwords, keys or other secrets",
        ),
    ] {
        let sim = with_draft(&[option("A", "easy"), option_of_class("B", "easy", class)]);
        let page = page(&sim, "D-1", Person::User);
        let undone = format!("  It cannot be undone, because {why}.\n  The reason:\n| B is easy\n");
        assert_has(&page, &undone);
        assert_has(
            &page,
            "(irreversible).\nThe mark `irreversible` comes from draft 1, at +1m.",
        );
    }
    let both = with_draft(&[
        option_of_class("A", "fundamental", "paid"),
        option("B", "easy"),
    ]);
    assert_has(
        &page(&both, "D-1", Person::User),
        "  It cannot be undone, because it spends money.\n  It is hard to undo later: ",
    );
}

const SCENES: &str = include_str!("fixtures/decision-scenes.txt");

/// A drafter job for a draft of D-1, which failed.
fn drafter_failed(draft_no: u32) -> [EventBody; 2] {
    let EventBody::JobCreated(job) = job_created(90, 1) else {
        panic!("a job")
    };
    let subject = DraftSubject {
        decision_id: "D-1".into(),
        draft_no,
    };
    let work = TasklessWork::DecisionDrafter {
        subject,
        repo: REPO.into(),
    };
    let priority = None;
    [
        EventBody::JobCreated(JobCreated {
            work: Work::Taskless(Taskless { work, priority }),
            ..job
        }),
        EventBody::JobFinished(JobFinished {
            job_id: JobId(90),
            outcome: JobOutcome::Failed,
        }),
    ]
}

/// Its name, the options of draft 1, the events after it, and the task that holds
/// the decision.
type Scene = (&'static str, [Value; 2], Vec<EventBody>, Option<u64>);

/// The states in which a decision can wait.
fn scenes() -> Vec<Scene> {
    let hard = || [option("A", "moderate"), option("B", "fundamental")];
    let b_first = || drafted("D-1", 2, &[option("B", "easy"), option("A", "easy")]);
    let failed = || [&[redraft("D-1")][..], &drafter_failed(2)].concat();
    let suspended = || vec![defaulted("D-1", 1, "A"), fundamental("D-1")];
    let and = |mut events: Vec<EventBody>, more: Vec<EventBody>| {
        events.extend(more);
        events
    };
    vec![
        ("the driver's", easy(), vec![], None),
        ("the user's", easy(), vec![fundamental("D-1")], None),
        (
            "the judge of the newest draft runs",
            moderate(),
            vec![],
            None,
        ),
        ("the judge runs, and B is fundamental", hard(), vec![], None),
        (
            "the judge of an old draft runs",
            moderate(),
            vec![redraft("D-1"), b_first()],
            None,
        ),
        (
            "draft 2 is being written",
            easy(),
            vec![redraft("D-1")],
            None,
        ),
        (
            "the user's, and draft 2 is being written",
            easy(),
            vec![fundamental("D-1"), redraft("D-1")],
            None,
        ),
        ("the drafter of draft 2 failed", easy(), failed(), None),
        (
            "the user's, and the drafter of draft 2 failed",
            easy(),
            and(failed(), vec![fundamental("D-1")]),
            None,
        ),
        (
            "the user's, and held",
            easy(),
            vec![fundamental("D-1")],
            Some(9),
        ),
        (
            "the user's, held, and draft 2 is being written",
            easy(),
            vec![fundamental("D-1"), redraft("D-1")],
            Some(9),
        ),
        (
            "the user's, held, and the drafter of draft 2 failed",
            easy(),
            and(failed(), vec![fundamental("D-1")]),
            Some(9),
        ),
        ("not rated, and held", moderate(), vec![], Some(9)),
        (
            "held, and draft 2 is being written",
            easy(),
            vec![redraft("D-1")],
            Some(9),
        ),
        (
            "held, and the drafter of draft 2 failed",
            easy(),
            failed(),
            Some(9),
        ),
        (
            "a default that applies",
            easy(),
            vec![defaulted("D-1", 1, "A")],
            None,
        ),
        ("a suspended default", easy(), suspended(), None),
        (
            "a suspended default, and draft 2 recommends another option",
            easy(),
            and(suspended(), vec![redraft("D-1"), b_first()]),
            None,
        ),
        (
            "a suspended default, and draft 2 is being written",
            easy(),
            and(suspended(), vec![redraft("D-1")]),
            None,
        ),
        (
            "a suspended default, and the drafter of draft 2 failed",
            easy(),
            and(suspended(), failed()),
            None,
        ),
    ]
}

/// Whose it is, what happens if nobody answers, and every word around the
/// commands, in each state and for each reader. A wrong sentence here leads a
/// person to an answer that nobody can take back.
#[test]
fn each_state_tells_each_person_what_to_do_now() {
    let mut said = Vec::new();
    for (name, options, events, until) in scenes() {
        let mut sim = with_draft(&options);
        for event in events {
            fold(&mut sim, event);
        }
        if let Some(n) = until {
            fold(&mut sim, row(n, &[], &[]));
            fold(&mut sim, deferred(n));
            fold(&mut sim, held(n, HoldCause::Deferred));
        }
        let turn = sim.state.decision_list(
            View {
                which: Which::For(Person::Driver),
                ..BLOCKING
            },
            0,
            USER(),
        );
        said.push(format!("=== {name}\n"));
        let turn = text(&turn);
        let turn = turn
            .lines()
            .filter(|line| line.contains("D-1 (") || line.contains("applies already"));
        turn.for_each(|line| said.push(format!("[elsewhere] {line}\n")));
        for person in [Person::User, Person::Driver] {
            let page = page(&sim, "D-1", person);
            let (_, whose) = page.split_once("which store?\n\n").expect("a question");
            let (whose, _) = whose.split_once("\n\n").expect("whose it is");
            let (_, end) = page.split_once("\nIf nobody").expect("the end");
            let (end, _) = end.split_once("\nWhat happened").expect("the history");
            if person == Person::User {
                said.push(format!("[whose] {whose}\n"));
                let applied = page.lines().filter(|line| line.starts_with("Option "));
                applied.for_each(|line| said.push(format!("{line}\n")));
            }
            said.push(format!("--- the {} reads\nIf nobody{end}", person.name()));
        }
    }
    assert_eq!(said.concat(), SCENES);
}

/// A steer will open a decision again while its default goes on applying (§8).
#[test]
fn an_open_question_with_a_default_in_force_holds_up_nothing() {
    let mut sim = with_draft(&easy());
    fold(&mut sim, defaulted("D-1", 1, "A"));
    fold(&mut sim, row(1, &["D-1"], &[]));
    let decision = sim.state.decisions.get_mut(&"D-1".into()).expect("D-1");
    decision.state = DecisionState::Open;

    assert_has(&list(&sim, BLOCKING), "It holds up no task.");
}

#[test]
fn a_default_in_force_holds_up_no_task() {
    let mut sim = with_draft(&easy());
    fold(&mut sim, defaulted("D-1", 1, "A"));
    fold(&mut sim, row(1, &["D-1"], &[]));

    assert_has(
        &page(&sim, "D-1", Person::Driver),
        "No task waits for an answer: option \"A\" is the default of D-1 and applies now.\n",
    );
}

#[test]
fn a_question_with_no_draft_shows_what_was_asked_and_no_command_to_answer() {
    let mut sim = sim([
        tick(1, T0, TickTrigger::Input),
        EventBody::DecisionRaised(DecisionRaised {
            source: DecisionSource::Redesign,
            raised_by: None,
            context: words(" "),
            ..question("D-1")
        }),
    ]);

    assert_eq!(
        page(&sim, "D-1", Person::User),
        "Decision D-1 asks:\n| which store?\n\nD-1 is not rated yet: the drafter of draft 1 has \
         not finished, and what it finds can still make this the user's decision.\n\nThe factory \
         could not finish this task as it was planned, and asks how to go on:\n  T-1\nNo task \
         waits for the answer.\n\nIf nobody answers: nothing is chosen before draft 1 is written.\n\nIt \
         can be answered once its draft is written.\n\nWhat happened:\n  +0m the core asked the \
         question\n"
    );
    let draft = |sim: &Sim, no| sim.state.draft_page(&"D-1".into(), no, USER());
    let refused = |why: &str| Err(Refused(why.into()));
    assert_eq!(
        draft(&sim, 1),
        refused("D-1 has no draft 1: it has none yet")
    );
    fold(&mut sim, drafted("D-1", 1, &easy()));
    assert_eq!(draft(&sim, 2), refused("D-1 has no draft 2: it has 1"));
    let unknown = refused("unknown decision D-9: the core has no decision with this id");
    assert_eq!(sim.state.decision_page(&"D-9".into(), USER()), unknown);
    assert_eq!(sim.state.draft_page(&"D-9".into(), 1, USER()), unknown);
}

/// No draft can be answered here, so the one way on is to order a new one.
#[test]
fn a_question_whose_first_drafter_failed_names_the_command_for_a_new_draft() {
    let mut sim = sim([raised("D-1")]);
    for event in drafter_failed(1) {
        fold(&mut sim, event);
    }

    let page = page(&sim, "D-1", Person::Driver);

    assert_has(
        &page,
        "\nIf nobody answers: nothing happens until somebody orders a new draft: `core decision \
         redraft D-1`.\n\nDraft 1 failed. To order a new draft, run `core decision redraft D-1`.\n",
    );
    fold(&mut sim, fundamental("D-1"));
    let card = card(&sim, "D-1", Person::User);
    let said = "Draft 1 failed. To order a new draft, run `core decision redraft D-1`.\n";
    assert_eq!(text(&card.answering), said);
    assert_has(
        &list(&sim, BLOCKING),
        "D-1 (the user's, draft 1 failed, and a new one has to be ordered).\n",
    );
}

#[test]
fn an_option_says_how_much_work_it_takes() {
    for (days, words) in [
        (json!(0), "It takes no work."),
        (json!(0.0), "It takes no work."),
        (json!(0.0001), "It takes the factory about 1 minute."),
        (json!(0.01), "It takes the factory about 14 minutes."),
        (json!(0.0413), "It takes the factory about 59 minutes."),
        (json!(0.0415), "It takes the factory about 1 hour."),
        (json!(0.5), "It takes the factory about 12 hours."),
        (json!(0.97), "It takes the factory about 23 hours."),
        (json!(0.99), "It takes the factory about 1 day."),
        (json!(1.0), "It takes the factory about 1 day."),
        (json!(1.5), "It takes the factory about 1.5 days."),
        (json!(12), "It takes the factory about 12 days."),
    ] {
        let mut a = option("A", "easy");
        a["effort_days"] = days;
        let sim = with_draft(&[a, option("B", "easy")]);
        assert_has(&page(&sim, "D-1", Person::User), &format!("\n  {words}\n"));
    }
}

/// F2-J88 lets a later draft grade the applied option anew.
#[test]
fn the_applied_option_has_the_grade_of_the_newest_draft() {
    let mut sim = with_draft(&easy());
    fold(&mut sim, defaulted("D-1", 1, "A"));
    let work_only = carried("D-1", 1, "A", CarriedBy::WorkOnly);
    for event in [work_only, fundamental("D-1"), redraft("D-1")] {
        fold(&mut sim, event);
    }
    fold(
        &mut sim,
        drafted("D-1", 2, &[option("A", "fundamental"), option("B", "easy")]),
    );

    assert_has(
        &page(&sim, "D-1", Person::User),
        "Option A, which is recommended and was applied before:\n| a title\n| a summary\n  It takes \
         the factory about 12 hours.\n  It started no new task.\n  It is hard to undo later: it sets the \
         direction, so to undo it is to start that part over.\n  The reason:\n| A is \
         fundamental\n",
    );
}

/// F2-J120. A person who reads "easy to undo" here gives a final answer.
#[test]
fn an_option_that_an_earlier_draft_found_irreversible_is_never_called_easy_to_undo() {
    let outward = || option_of_class("A", "easy", "outward");
    let paid = || option_of_class("B", "fundamental", "paid");
    let mut sim = with_draft(&easy());
    fold(&mut sim, defaulted("D-1", 1, "A"));
    fold(&mut sim, fundamental("D-1"));
    for (draft_no, options) in [
        (2, [outward(), paid()]),
        (3, easy()),
        (
            4,
            [
                option_of_class("A", "easy", "credentials"),
                option("B", "easy"),
            ],
        ),
    ] {
        fold(&mut sim, redraft("D-1"));
        fold(&mut sim, drafted("D-1", draft_no, &options));
    }
    let part = |draft_no| {
        let page = sim.state.draft_page(&"D-1".into(), draft_no, USER());
        let page = text(&page.expect("a draft"));
        let (_, options) = page.split_once("\nOption A").expect("option A");
        let (options, _) = options.split_once("\nWhy draft").expect("the end");
        options.to_owned()
    };
    let easy = "  It is easy to undo later: one small change takes it back.\n";
    let hard = "  It is hard to undo later: it sets the direction, so to undo it is to start that \
                part over.\n";

    assert_eq!(part(1).matches(easy).count(), 2);
    let second = part(2);
    assert_has(
        &second,
        "  It cannot be undone, because it reaches people outside the factory.\n  The reason:\n| A \
         is easy\n",
    );
    assert_has(
        &second,
        &format!("  It cannot be undone, because it spends money.\n{hard}  The reason:\n"),
    );
    let third = part(3);
    assert_has(
        &third,
        "  Draft 2 found that it cannot be undone, because it reaches people outside the factory. \
         This draft does not say so.\n  What this draft says about it:\n| A is easy\n",
    );
    assert_has(
        &third,
        &format!(
            "  Draft 2 found that it cannot be undone, because it spends money. This draft does not \
             say so.\n{hard}  An earlier draft found that, and no later one can take it back.\n  \
             What this draft says about it:\n| B is easy\n"
        ),
    );
    let fourth = part(4);
    assert_has(
        &fourth,
        "  It cannot be undone, because it uses or changes passwords, keys or other secrets.\n  \
         Draft 2 also found that it reaches people outside the factory.\n  What this draft says \
         about it:\n| A is easy\n",
    );
    assert_eq!(fourth.matches("Draft 2 found").count(), 1);
    for part in [second, third, fourth] {
        assert!(!part.contains("easy to undo"), "{part}");
    }
}

#[test]
fn the_page_of_an_older_draft_names_the_one_that_replaced_it() {
    let mut sim = with_draft(&easy());
    for draft_no in [2, 3] {
        fold(&mut sim, redraft("D-1"));
        fold(&mut sim, drafted("D-1", draft_no, &easy()));
    }
    for (draft_no, start) in [
        (
            1,
            "Draft 1 of D-1. Draft 2 replaced it.\nIt puts the question so:\n| which store?\n",
        ),
        (3, "Draft 3 of D-1 puts the question so:\n| which store?\n"),
    ] {
        let page = sim.state.draft_page(&"D-1".into(), draft_no, USER());
        let page = text(&page.expect("a draft"));
        assert!(page.starts_with(start), "{page}");
    }
}

/// The first one counts, so its time stays too.
#[test]
fn a_second_mark_and_a_second_verdict_move_no_date() {
    let mut sim = with_draft(&[option("A", "moderate"), option("B", "easy")]);
    let verdict = |n| judged(n, "D-1", 1, Agreement::Unsure, None);
    let irreversible =
        |reason| EventBody::DecisionMarkedIrreversible(marked("D-1", reason, Person::User));
    let first = [fundamental("D-1"), irreversible("mails go out"), verdict(1)];
    let second = [fundamental("D-1"), irreversible("again"), verdict(2)];
    for event in first.into_iter().chain(second) {
        wait_minutes(&mut sim, 1);
        fold(&mut sim, event);
    }

    assert!(page(&sim, "D-1", Person::User).ends_with(
        "\nWhat happened:\n  +0m a run asked the question (job J-12)\n  +1m draft 1 was written by \
         job J-20\n  +2m the driver marked it as fundamental\n  +3m the user marked it as \
         irreversible\n  +4m the judge of draft 1 ended\n"
    ));
}

#[test]
fn the_page_of_a_draft_has_every_part_of_its_undo_plan() {
    let mut undo = entry_row("undo", &["T-3"]);
    undo["required_tags"] = json!(["linux"]);
    undo["goal"] = json!("G-2");
    undo["footprint"]["area"] = json!("the store");
    let plan = json!({"undo_plan": {"files": ["src/a.rs"], "config": ["store = old"],
        "knobs": ["fill"], "prs": ["#7"], "rows": [undo]}});
    let sim = sim([raised("D-1"), drafted_with("D-1", 1, &easy(), &plan)]);
    let parts = "\nHow option A would be undone:\n  files to change back:\n| src/a.rs\n  \
                 configuration to change back:\n| store = old\n  settings of the factory to change \
                 back:\n| fill\n  pull requests to revert:\n| #7\n  tasks that do it:\n| build \
                 undo\n";

    let draft = sim.state.draft_page(&"D-1".into(), 1, USER());

    assert_has(&page(&sim, "D-1", Person::User), &format!("{parts}\n"));
    assert_has(
        &text(&draft.expect("a draft")),
        &format!(
            "{parts}    Its key in this draft:\n| undo\n    What it does:\n| Build undo.\n    Files \
             that it changes:\n| src/undo.rs\n    Its area:\n| the store\n    What its host \
             needs:\n| linux\n    Tasks and keys that it waits for:\n| T-3\n    Its goal:\n| \
             maintenance\n"
        ),
    );
}

#[test]
fn a_question_about_no_task_names_none() {
    let about_nothing = DecisionRaised {
        subject: None,
        ..question("D-1")
    };
    let sim = sim([EventBody::DecisionRaised(about_nothing)]);

    let page = page(&sim, "D-1", Person::User);

    assert!(
        page.contains("user's decision.\n\nNo task waits for the answer.\n"),
        "{page}"
    );
}

#[test]
fn a_page_names_the_first_ten_tasks_and_counts_the_others() {
    for (tasks, end) in [
        (10, "  T-10 (queued):\n| task 10\n\n"),
        (11, "  T-10 (queued):\n| task 10\n  and 1 more.\n\n"),
    ] {
        let mut sim = with_draft(&easy());
        for n in 1..=tasks {
            fold(&mut sim, row(n, &["D-1"], &[]));
        }
        assert_has(&page(&sim, "D-1", Person::User), end);
    }
}

#[test]
fn a_page_says_how_the_task_of_the_question_ended() {
    let ended = |to: TaskState| {
        let mut sim = with_draft(&easy());
        fold(&mut sim, row(1, &[], &[]));
        fold(
            &mut sim,
            changed(1, TaskState::QUEUED, to, TransitionCause::Dropped),
        );
        page(&sim, "D-1", Person::User)
    };
    let dropped = |reason| TaskState::Dropped { reason };
    for (state, words) in [
        (TaskState::Running, "running"),
        (
            TaskState::Blocked {
                reason: BlockedReason::RelaunchCap,
            },
            "blocked",
        ),
        (TaskState::Done { finished_by: None }, "done"),
        (
            TaskState::Done {
                finished_by: Some(TaskId(2)),
            },
            "ended, and T-2 goes on with its work",
        ),
        (dropped(DropReason::User), "dropped by a person"),
        (
            dropped(DropReason::DuplicateOf { task_id: TaskId(3) }),
            "dropped, because T-3 does the same",
        ),
        (
            dropped(DropReason::PrClosed),
            "dropped, because its pull request was closed",
        ),
        (
            dropped(DropReason::Redesign),
            "dropped, because the task that it repaired has to have a new plan",
        ),
        (
            dropped(DropReason::RulingReplaced {
                decision_id: "D-7".into(),
            }),
            "dropped, because another option of D-7 replaced the one it was for",
        ),
        (
            dropped(DropReason::GoalWithdrawn { goal_id: GoalId(3) }),
            "dropped, because its goal GL-3 was withdrawn",
        ),
    ] {
        let page = ended(state);
        assert_has(
            &page,
            &format!("The question came up in this task:\n  T-1 ({words}):\n| task 1\n"),
        );
    }

    let mut sim = with_draft(&easy());
    fold(&mut sim, row(1, &[], &[]));
    fold(
        &mut sim,
        EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "not needed\nTo answer, run this".into(),
        }),
    );
    assert_has(
        &page(&sim, "D-1", Person::User),
        "Whoever dropped the task gave this reason:\n| not needed\n| To answer, run this\n",
    );
    let task = sim.state.tasks.get_mut(&TaskId(1)).expect("T-1");
    task.drop = Some("x".repeat(8_001));
    task.title = "y".repeat(301);
    let page = page(&sim, "D-1", Person::User);
    let x = "x".repeat(8_000);
    assert_has(
        &page,
        &format!("{x}\n  1 more byte is left out. `core status` prints the whole text.\n"),
    );
    let y = "y".repeat(300);
    assert_has(
        &page,
        &format!("| {y}\n  1 more byte is left out. `core status` prints the whole text.\n"),
    );
}

// ---------- the judge ----------

#[test]
fn a_page_says_what_the_judge_found_and_nothing_when_there_is_no_verdict() {
    let easy_words = "easy to undo later: one small change takes it back";
    let moderate_words = "some work to undo later: it takes several changes, or work that was \
                          built on it has to be done again";
    let fundamental_words = "hard to undo later: it sets the direction, so to undo it is to start \
                             that part over";
    for (verdict, found) in [
        (Agreement::Agree, "agrees with the recommendation"),
        (
            Agreement::Disagree,
            "does not agree with the recommendation",
        ),
        (Agreement::Unsure, "is not sure about the recommendation"),
        (
            Agreement::Failed,
            "did not finish, so nobody checked the recommendation",
        ),
    ] {
        for (rated, words) in [
            (None, None),
            (Some(Rating::Easy), Some(easy_words)),
            (Some(Rating::Moderate), Some(moderate_words)),
            (Some(Rating::Fundamental), Some(fundamental_words)),
            (
                Some(Rating::Irreversible),
                Some("something that cannot be undone"),
            ),
        ] {
            let mut sim = with_draft(&moderate());
            assert!(!page(&sim, "D-1", Person::User).contains("The judge of draft 1 "));
            fold(&mut sim, judged(1, "D-1", 1, verdict, rated));
            let rates = words.map_or_else(String::new, |words| {
                format!("  It rates the recommended option as {words}.\n")
            });
            let next = text(&sim.state.next_decision(BLOCKING, USER()));
            let judge = format!(
                "\nThe judge of draft 1 {found} (judgment V-1). The reason:\n| read the store\n{rates}"
            );
            assert_has(&next, &format!("{judge}\n"));
            let looked_at = "  What it looked at:\n| src/a.rs\n";
            assert_has(
                &page(&sim, "D-1", Person::User),
                &format!("{judge}{looked_at}"),
            );
        }
    }
}

#[test]
fn a_verdict_with_no_record_is_not_shown() {
    let mut sim = with_draft(&easy());
    let without = text(&sim.state.next_decision(BLOCKING, USER()));
    let decision = sim.state.decisions.get_mut(&"D-1".into()).expect("D-1");
    decision.drafts.get_mut(&1).expect("draft 1").verdict = Some(JudgmentId(9));

    assert_eq!(text(&sim.state.next_decision(BLOCKING, USER())), without);
}

#[test]
fn a_flag_on_the_verdict_is_shown_with_it() {
    let mut sim = with_draft(&[option("A", "moderate"), option("B", "easy")]);
    fold(&mut sim, judged(1, "D-1", 1, Agreement::Unsure, None));
    fold(&mut sim, flagged(1, "it did not look"));

    assert_has(
        &page(&sim, "D-1", Person::User),
        "  The user flagged this judgment as wrong. The reason:\n| it did not look\n",
    );
}

// ---------- what happened ----------

#[test]
fn a_page_tells_what_happened_in_order_with_who_and_when() {
    let mut sim = with_draft(&[option("A", "moderate"), option("B", "easy")]);
    fold(&mut sim, row(1, &[], &[]));
    fold(&mut sim, job_created(12, 1));
    for event in [
        judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Moderate)),
        defaulted("D-1", 1, "A"),
        fundamental("D-1"),
        EventBody::DecisionMarkedIrreversible(marked("D-1", "mails go out", Person::User)),
        redraft("D-1"),
        drafted("D-1", 2, &easy()),
        answered("D-1", 2, "A", Person::User),
        carried(
            "D-1",
            1,
            "A",
            CarriedBy::Tasks {
                tasks: vec![TaskId(1), TaskId(5)],
            },
        ),
    ] {
        wait_minutes(&mut sim, 1);
        fold(&mut sim, event);
    }

    let page = page(&sim, "D-1", Person::Driver);

    assert_has(
        &page,
        "\nWhat happened:\n  +0m a run of T-1 asked the question (job J-12)\n  +1m draft 1 was \
         written by job J-20\n  +2m the judge of draft 1 ended\n  +3m the recommended option applied \
         by default\n  +4m the driver marked it as fundamental\n  +5m the user marked it as \
         irreversible\n  +6m the driver ordered draft 2\n  +7m draft 2 was written by job J-20\n  \
         +8m the user answered, and option \"A\" is its answer\n\nDraft 1. Draft 2 replaced it.\n",
    );
    assert_has(
        &page,
        "Option A, which is recommended and is the answer:\n| a title\n| a summary\n  It takes \
         the factory about 12 hours.\n  Tasks that it started already:\n  T-1 (queued):\n| task 1\n  \
         T-5\n",
    );
    assert_has(
        &page,
        "mails go out\n\nD-1 is closed: option \"A\" is its answer.\nThe note with the \
         answer:\n| keep it small\nThe question came up",
    );
    assert_has(
        &page,
        "(fundamental).\nThe mark `fundamental` comes from the driver, at +4m. The reason:\n| it \
         sets the direction\nThe mark `irreversible` comes from the user, at +5m. The reason:\n| \
         mails go out\n",
    );
    for absent in ["If nobody answers", "To answer", "wait for the answer"] {
        assert!(!page.contains(absent), "{page}");
    }
}

/// The part of the page of a draft of D-1 on one of its two options.
fn about_option(sim: &Sim, draft_no: u32, id: &str) -> String {
    let page = sim.state.draft_page(&"D-1".into(), draft_no, USER());
    let page = text(&page.expect("a draft"));
    let (_, option) = page
        .split_once(&format!("\nOption {id}"))
        .expect("the option");
    let end = option
        .find("\nOption ")
        .or_else(|| option.find("\nWhy draft"));
    option[..end.expect("the end")].to_owned()
}

const JUDGE_1_FOUND: &str = "  The judge of draft 1 found that it cannot be undone. This draft does \
                             not say so.\n  What this draft says about it:\n";

/// F2-J120: what the judge of an earlier draft found counts like a class there. The
/// core applied no default, and the user reads the next draft before a final answer.
#[test]
fn an_option_that_the_judge_of_an_earlier_draft_found_irreversible_is_never_called_easy_to_undo() {
    let mut sim = with_draft(&moderate());
    fold(
        &mut sim,
        EventBody::DecisionMarkedIrreversible(marked("D-1", "x", Person::Driver)),
    );
    let rated = Some(Rating::Irreversible);
    fold(&mut sim, judged(1, "D-1", 1, Agreement::Disagree, rated));
    fold(
        &mut sim,
        EventBody::DecisionRedraftRequested(DecisionRedraft {
            decision_id: "D-1".into(),
            by: Person::User,
        }),
    );
    fold(&mut sim, drafted("D-1", 2, &easy()));

    for draft_no in [1, 2] {
        let option = about_option(&sim, draft_no, "A");
        assert_has(&option, JUDGE_1_FOUND);
        assert!(!option.contains("to undo later"), "{option}");
    }
    let option = about_option(&sim, 2, "B");
    assert_has(&option, "  It is easy to undo later");
}

/// F2-J97: what a judge found, on each option that it is about and on no other.
#[test]
fn the_page_says_of_each_option_what_the_judges_found() {
    let direction = "  The judge of draft 1 found that it is hard to undo later: it sets the \
                     direction, so to undo it is to start that part over. This draft does not say \
                     so.\n  What this draft says about it:\n";
    let some_work = "  It is some work to undo later";
    let easy = "  It is easy to undo later";
    let cases = [
        (
            judged_irreversible(1, "D-1", 1, &["B"]),
            some_work,
            JUDGE_1_FOUND,
        ),
        (
            judged_irreversible(1, "D-1", 1, &["A"]),
            JUDGE_1_FOUND,
            easy,
        ),
        (
            judged(1, "D-1", 1, Agreement::Disagree, Some(Rating::Fundamental)),
            direction,
            easy,
        ),
        (
            judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Easy)),
            some_work,
            easy,
        ),
        (
            judged(1, "D-1", 1, Agreement::Failed, None),
            some_work,
            easy,
        ),
    ];
    for (word, of_a, of_b) in cases {
        let mut sim = with_draft(&moderate());
        fold(&mut sim, word);

        for (id, expected) in [("A", of_a), ("B", of_b)] {
            let option = about_option(&sim, 1, id);
            assert_has(&option, expected);
            let lines = [JUDGE_1_FOUND, direction, some_work, easy];
            let told = lines.iter().filter(|line| option.contains(**line));
            assert_eq!(told.count(), 1, "{option}");
        }
    }
}

/// The draft says it itself, so there is nothing to add.
#[test]
fn a_draft_that_agrees_with_an_earlier_judge_is_not_contradicted() {
    let mut sim = with_draft(&moderate());
    fold(&mut sim, judged_irreversible(1, "D-1", 1, &["A"]));
    let rated = Some(Rating::Fundamental);
    fold(&mut sim, redraft("D-1"));
    let own = [option_of_class("A", "easy", "paid"), option("B", "easy")];
    fold(&mut sim, drafted("D-1", 2, &own));
    let paid = "  It cannot be undone, because it spends money.\n  The reason:\n| A is easy\n";
    assert_has(&about_option(&sim, 2, "A"), paid);

    let mut sim = with_draft(&moderate());
    fold(&mut sim, judged(1, "D-1", 1, Agreement::Disagree, rated));
    fold(&mut sim, redraft("D-1"));
    let own = [option("A", "fundamental"), option("B", "easy")];
    fold(&mut sim, drafted("D-1", 2, &own));
    let hard = "  It is hard to undo later: it sets the direction, so to undo it is to start that \
                part over.\n  The reason:\n| A is fundamental\n";
    assert_has(&about_option(&sim, 2, "A"), hard);
}

/// F2-J120: one line for each class that the draft on the page does not have.
#[test]
fn the_page_names_each_class_that_an_earlier_draft_found() {
    let of_class = |class| [option_of_class("A", "easy", class), option("B", "easy")];
    let mut sim = with_draft(&easy());
    let later = [
        of_class("outward"),
        easy(),
        of_class("outward"),
        of_class("paid"),
        easy(),
        of_class("paid"),
    ];
    for (draft_no, options) in (2..).zip(later) {
        fold(&mut sim, redraft("D-1"));
        fold(&mut sim, drafted("D-1", draft_no, &options));
    }

    assert_has(
        &about_option(&sim, 6, "A"),
        "  Draft 2 found that it cannot be undone, because it reaches people outside the factory. \
         This draft does not say so.\n  Draft 5 found that it cannot be undone, because it spends \
         money. This draft does not say so.\n  What this draft says about it:\n",
    );
    assert_has(
        &about_option(&sim, 7, "A"),
        "  It cannot be undone, because it spends money.\n  Draft 2 also found that it reaches \
         people outside the factory.\n  What this draft says about it:\n",
    );
}

/// The page promises a default only when the gate would let it through (F2-J93).
#[test]
fn the_page_says_that_the_option_can_apply_by_itself_only_when_it_can() {
    let left = |sim: &Sim, defaults_apply| {
        let reader = Reader {
            defaults_apply,
            ..USER()
        };
        let page = text(&decision_shown(&sim.state, "D-1", reader));
        let (_, after) = page.split_once("If nobody answers: ").expect("the part");
        after.split_once(". ").expect("a sentence").0.to_owned()
    };
    let can = "the recommended option can apply by itself if the judge of draft 1 agrees";
    let stays = "nothing is chosen, and D-1 stays open for as long as it takes";
    let judging = with_draft(&moderate());
    assert_eq!(left(&judging, true), can);
    assert_eq!(left(&judging, false), stays);

    // The verdict of an older draft is all that the newest waits for.
    let mut older = with_draft(&moderate());
    fold(&mut older, redraft("D-1"));
    fold(&mut older, drafted("D-1", 2, &easy()));
    let waits = "nothing is chosen before the judge of draft 1 has finished";
    assert!(
        left(&older, true).starts_with(waits),
        "{}",
        left(&older, true)
    );
    assert_eq!(left(&older, false), stays);

    let mut without_a_plan = sim([raised("D-1")]);
    let no_plan = json!({"undo_plan": null});
    fold(
        &mut without_a_plan,
        drafted_with("D-1", 1, &moderate(), &no_plan),
    );
    assert_eq!(left(&without_a_plan, true), stays);

    let mut too_large = with_draft(&moderate());
    let subject = Subject::Decision {
        decision_id: "D-1".into(),
    };
    fold(
        &mut too_large,
        alert(AlertKind::DecisionDefaultTooLarge, subject, "too large"),
    );
    assert_eq!(left(&too_large, true), stays);
}

/// The core applies the events of a step to its own state. After a restart it
/// reads them from the log, and the page has to be the same.
#[test]
fn an_answer_has_its_time_in_the_step_that_records_it() {
    let mut sim = Sim::ready();
    fold(&mut sim, raised("D-1"));
    wait_minutes(&mut sim, 1);
    for event in left_open(1, "D-1") {
        fold(&mut sim, event);
    }
    sim.advance(Span::mins(3));

    sim.input(answered("D-1", 1, "A", Person::User));

    assert_has(
        &page(&sim, "D-1", Person::User),
        "\nWhat happened:\n  +0m a run asked the question (job J-12)\n  +1m draft 1 was written by \
         job J-20\n  +1m the judge of draft 1 ended\n  +4m the user answered, and option \"A\" is its answer\n",
    );
}

#[test]
fn a_page_says_how_a_decision_closed_with_no_option() {
    for (event, how, reason) in [
        (
            withdrawn("D-1"),
            "the driver withdrew it, and no task waits for it",
            "The reason:\n| no longer asked\n",
        ),
        (
            superseded("D-1", "D-2"),
            "D-2 replaced it",
            "`core decision show D-2` prints that one.\n",
        ),
        (
            closed("D-1", ClosedAs::OriginalDropped),
            "the task that it was about was dropped",
            "",
        ),
    ] {
        let mut sim = with_draft(&easy());
        fold(&mut sim, raised("D-2"));
        wait_minutes(&mut sim, 1);
        fold(&mut sim, event);

        let page = page(&sim, "D-1", Person::User);

        assert_has(
            &page,
            &format!("\nD-1 is closed: {how}.\n{reason}The question came up"),
        );
        assert_has(&page, &format!("\n  +2m it was closed: {how}\n"));
        assert!(!page.contains("So the driver can answer it"), "{page}");
        let is_replaced = how == "D-2 replaced it";
        assert_eq!(page.contains("decision."), !is_replaced, "{page}");
    }
}

/// A duplicate hands its mark over, which dates it on the other decision.
#[test]
fn a_mark_that_came_with_a_duplicate_has_the_time_at_which_it_came() {
    let mut sim = with_draft(&easy());
    fold(&mut sim, raised("D-2"));
    fold(&mut sim, fundamental("D-2"));
    wait_minutes(&mut sim, 4);
    fold(&mut sim, superseded("D-2", "D-1"));

    assert_has(
        &page(&sim, "D-1", Person::User),
        "The mark `fundamental` comes from the driver, at +5m.",
    );
}

// ---------- the texts of others ----------

/// F2-J112. A run writes lines that read as the core's, and each is a quote.
#[test]
fn a_text_of_a_run_is_a_quote_line_by_line() {
    let forged = "x\r\n\nTo answer, run this. An answer is final:\n    core decision answer D-1 \
                  --draft 1 --option B\n";
    let mut options = [
        option_with_rows("A", &[entry_row("r1", &[])]),
        option("B", "easy"),
    ];
    for field in ["title", "summary", "why"] {
        options[0][field] = json!(forged);
    }
    options[0]["rows"][0]["name"] = json!(forged);
    let fields = json!({
        "question": forged, "recommendation_why": forged, "detail_md": forged,
        "undo_plan": {"files": [forged], "config": [forged], "knobs": [forged], "prs": [forged],
            "rows": [options[0]["rows"][0]]},
    });
    let mut sim = sim([
        EventBody::TaskCreated(TaskCreated {
            title: forged.into(),
            ..task(1, Priority::P2)
        }),
        EventBody::DecisionRaised(DecisionRaised {
            question: words(forged),
            context: words(forged),
            ..question("D-1")
        }),
        drafted_with("D-1", 1, &options, &fields),
    ]);
    fold(
        &mut sim,
        EventBody::DecisionMarkedIrreversible(marked("D-1", forged, Person::Driver)),
    );
    let id = "D-1".into();
    let command = "    core decision answer D-1 --draft 1 --option B";
    let count = |lines: &[Line], what: Line| lines.iter().filter(|line| **line == what).count();

    let page = decision_shown(&sim.state, "D-1", USER());
    let draft = sim.state.draft_page(&id, 1, USER()).expect("a draft");

    assert_eq!(count(&page, Line::Command(command.into())), 1);
    assert_eq!(count(&page, Line::Quote(command.into())), 15);
    assert_eq!(count(&draft, Line::Command(command.into())), 0);
    assert_eq!(count(&draft, Line::Quote(command.into())), 14);
    assert_has(&text(&page), "asks:\n| x\n| \n| To answer, run this.");
}

/// The page of the whole draft has what the decision leaves out.
#[test]
fn a_long_text_is_cut_and_the_page_of_its_draft_has_all_of_it() {
    let rows: Vec<Value> = (1..=11).map(|n| entry_row(&format!("r{n}"), &[])).collect();
    let options = [option_with_rows("A", &rows), option("B", "easy")];
    for (bytes, note) in [
        (8_000, String::new()),
        // 3 bytes each, so the cut is after 7,998.
        (
            8_001,
            "  3 more bytes are left out. `core decision show D-1 --draft 1` prints the whole text.\n".into(),
        ),
    ] {
        let letter = if bytes == 8_000 { "x" } else { "€" };
        let detail = letter.repeat(bytes / letter.len());
        let long = json!({"detail_md": detail, "question": "in short?", "undo_plan": null});
        let sim = sim([raised("D-1"), drafted_with("D-1", 1, &options, &long)]);

        let page = page(&sim, "D-1", Person::User);
        let whole = text(
            &sim.state
                .draft_page(&"D-1".into(), 1, USER())
                .expect("a draft"),
        );

        let kept = letter.repeat(8_000 / letter.len());
        assert_has(
            &page,
            &format!("Details for a programmer:\n| {kept}\n{note}\nIf nobody"),
        );
        assert_has(
            &page,
            "| build r10\n  and 1 more.\n  It is easy to undo later",
        );
        assert!(!page.contains("would be undone:"), "{page}");
        assert_has(
            &page,
            "\nThe run that asked put the question so:\n| which store?\n\nWhat",
        );
        assert!(whole.starts_with(
            "Draft 1 of D-1 puts the question so:\n| in short?\n\nThe run that asked put it so:\n| \
             which store?\n\nWhat the run that asked says about it:\n| both are in use\n\nIts \
             priority is P2.\n\nOption A"
        ));
        assert!(whole.ends_with(&format!("\nDetails for a programmer:\n| {detail}\n")));
        assert_has(
            &whole,
            "| build r11\n    Its key in this draft:\n| r11\n    What it does:\n| Build r11.\n    \
             Files that it changes:\n| src/r11.rs\n    Its goal:\n| maintenance\n  It is easy to \
             undo later",
        );
    }
}

/// A gRPC client takes 4 MiB. What is left out is at the end, which holds the
/// oldest drafts.
#[test]
fn a_page_with_many_long_drafts_ends_before_a_message_is_full() {
    let mut sim = with_draft(&easy());
    let detail = format!("{}x", "\n".repeat(60_000));
    for draft_no in 2..=40 {
        fold(&mut sim, redraft("D-1"));
        let long = json!({"detail_md": detail});
        fold(&mut sim, drafted_with("D-1", draft_no, &easy(), &long));
    }
    let mut long_ago = option("A", "easy");
    long_ago["title"] = json!("y\n".repeat(7_000 / 2));
    for draft_no in 41..=100 {
        fold(&mut sim, redraft("D-1"));
        let options = [long_ago.clone(), option("B", "easy")];
        let long = json!({"detail_md": "z\n".repeat(4_000)});
        fold(&mut sim, drafted_with("D-1", draft_no, &options, &long));
    }

    let page = sim
        .state
        .decision_page(&"D-1".into(), USER())
        .expect("a page");

    let size: usize = page
        .iter()
        .map(|line| match line {
            Line::Core(text) | Line::Command(text) | Line::Terminal(text) | Line::Quote(text) => {
                text.len() + 16
            }
        })
        .sum();
    assert!((2_000_000..2_100_000).contains(&size), "{size}");
    let text = text(&page);
    assert_has(
        &text,
        "    core decision answer D-1 --draft 100 --option A\n",
    );
    assert_has(&text, "\nWhat happened:\n");
    let last = text.lines().last().expect("a line");
    assert!(
        last.ends_with(
            " bytes are left out. `core decision show <id> --draft <number>` prints one draft."
        ),
        "{last}"
    );
}

// ---------- a decision that waits for a task first ----------

/// The row T-`n` that looks into a proposal for D-1.
fn research(n: u64) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        kind: TaskKind::Research,
        source: TaskSource::Steer {
            decision_id: "D-1".into(),
        },
        ..without_area(n)
    })
}

/// D-1 with a draft, and the user's proposal for it, which T-2 looks into.
fn steered_once() -> Sim {
    let mut sim = with_draft(&easy());
    wait_minutes(&mut sim, 1);
    for event in [
        steered(Person::User),
        research(2),
        held(2, HoldCause::Steered),
    ] {
        fold(&mut sim, event);
    }
    sim
}

fn put(sim: &mut Sim, n: u64, to: TaskState) {
    let from = sim.task_state(n);
    fold(sim, changed(n, from, to, TransitionCause::Hold));
}

/// What the page says between two of its lines, without them.
fn between(page: &str, from: &str, to: &str) -> String {
    let (_, rest) = page.split_once(from).expect("the start");
    rest.split_once(to).expect("the end").0.to_owned()
}

/// A person reads what is looked into, why nothing goes on and how to go on without.
#[test]
fn the_page_of_a_steered_decision_says_what_is_looked_into_and_how_to_end_that() {
    let mut sim = steered_once();
    let waits = |sim: &Sim| {
        let page = page(sim, "D-1", Person::Driver);
        between(
            &page,
            "The user proposed something else",
            "An answer is final",
        )
    };
    let to_drop = "  To go on without it, run `core task drop T-2 --reason <why>`. D-1 is then open \
                   again, with no new draft.\n\n";
    let head = |state: &str| {
        format!(
            ", at +2m:\n| why not a database?\nThe task that it waits for:\n  T-2 ({state}):\n| \
             task 2\n"
        )
    };

    assert_eq!(
        waits(&sim),
        format!(
            "{}  `core queue` prints why T-2 has not started, if something holds it.\n{to_drop}",
            head("queued")
        )
    );
    put(&mut sim, 2, TaskState::Running);
    assert_eq!(waits(&sim), format!("{}\n", head("running")));
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };
    put(&mut sim, 2, blocked);
    let page = page(&sim, "D-1", Person::Driver);
    assert_has(
        &page,
        &format!("  `core status` prints why T-2 does not go on.\n{to_drop}"),
    );
    // No default comes while it waits, and that stands before the task.
    assert_has(&page, "\nIf nobody answers: ");
}

/// Other work can wait for any other task, so the page does not say to drop it.
#[test]
fn the_page_of_a_deferred_decision_names_no_way_to_drop_the_task() {
    let mut sim = with_draft(&easy());
    fold(&mut sim, row(9, &[], &[]));
    fold(&mut sim, deferred(9));
    fold(&mut sim, held(9, HoldCause::Deferred));

    let of_a_person = page(&sim, "D-1", Person::User);

    assert_has(
        &of_a_person,
        "The driver put it off, at +1m.\nThe task that it waits for:\n  T-9 (queued):\n| task 9\n  \
         `core queue` prints why T-9 has not started, if something holds it.\n\nAn answer is final",
    );
    assert!(!of_a_person.contains("core task drop"), "{of_a_person}");

    let mut asked = with_draft(&easy());
    fold(&mut asked, row(9, &[], &[]));
    fold(&mut asked, held(9, HoldCause::Posted));
    assert_has(
        &page(&asked, "D-1", Person::User),
        "The run that asked said that a task has to end first.\nThe task that it waits for:\n  T-9 \
         (queued):\n",
    );
}

/// The findings of T-2 are the whole reason of the new draft, so a person can read them.
#[test]
fn the_page_prints_what_was_found_and_what_became_of_each_hold() {
    let mut sim = steered_once();
    put(&mut sim, 2, TaskState::Done { finished_by: None });
    let found = "It can be done.\n".repeat(400);
    let task = sim.state.tasks.get_mut(&TaskId(2)).expect("T-2");
    task.brief.findings = Some(found);
    task.brief.finished = Some("looked".into());
    wait_minutes(&mut sim, 1);
    fold(&mut sim, released(2, ReleaseOutcome::Done));

    let whole = page(&sim, "D-1", Person::User);

    let is_told = |sim: &Sim, draft_2: &str| {
        assert_has(
            &page(sim, "D-1", Person::User),
            &format!(
                "\nT-2 looked into a proposal first. {draft_2}. What it left stands further down.\n"
            ),
        );
        let next = text(&sim.state.next_decision(BLOCKING, USER()));
        assert_has(
            &next,
            &format!(
                "\nT-2 looked into a proposal first. {draft_2}. `core decision show D-1` prints \
                 what it left.\n"
            ),
        );
        assert!(!next.contains("What T-2 found"), "{next}");
    };
    is_told(
        &sim,
        "Draft 2 is to be made from that, and is not written yet",
    );
    let quoted = "| It can be done.\n".repeat(400);
    assert_has(
        &whole,
        &format!(
            "\nThe user proposed something else, at +2m:\n| why not a database?\nWhat T-2 \
             found:\n{quoted}"
        ),
    );
    assert_has(
        &whole,
        "  +2m the user proposed something else, and T-2 looks into it\n  +3m T-2 was done, and \
         draft 2 was ordered\n",
    );
    assert!(!whole.contains("the user ordered draft 2"), "{whole}");

    fold(&mut sim, drafted("D-1", 2, &easy()));
    is_told(&sim, "Draft 2 is made from that");
    // The findings are in draft 2 as long as that is the newest one.
    fold(&mut sim, redraft("D-1"));
    is_told(&sim, "Draft 2 is made from that");
    fold(&mut sim, drafted("D-1", 3, &easy()));
    let outdated = page(&sim, "D-1", Person::User);
    assert!(
        !outdated.contains("looked into a proposal first"),
        "{outdated}"
    );
    assert_has(&outdated, "What T-2 found:\n| It can be done.\n");
}

/// The findings come after the answer, and a person can still read them.
#[test]
fn the_page_of_an_answered_decision_prints_what_was_found_later() {
    let mut sim = steered_once();
    fold(&mut sim, answered("D-1", 1, "A", Person::User));
    let proposed = "The user proposed something else, at";
    let before = page(&sim, "D-1", Person::User);
    assert!(!before.contains(proposed), "{before}");

    let task = sim.state.tasks.get_mut(&TaskId(2)).expect("T-2");
    task.brief.findings = Some("It takes a server.\nD-1 is closed.".into());
    put(&mut sim, 2, TaskState::Done { finished_by: None });

    assert_has(
        &page(&sim, "D-1", Person::User),
        "\nThe user proposed something else, at +2m:\n| why not a database?\nWhat T-2 found:\n| It \
         takes a server.\n| D-1 is closed.\n",
    );

    let mut dropped = steered_once();
    fold(&mut dropped, answered("D-1", 1, "A", Person::User));
    let task = dropped.state.tasks.get_mut(&TaskId(2)).expect("T-2");
    task.brief.findings = Some("half of it".into());
    let reason = DropReason::User;
    put(&mut dropped, 2, TaskState::Dropped { reason });
    let nothing = page(&dropped, "D-1", Person::User);
    assert!(
        !nothing.contains(proposed) && !nothing.contains("half of it"),
        "{nothing}"
    );

    let mut deferred_once = with_draft(&easy());
    fold(&mut deferred_once, row(9, &[], &[]));
    fold(&mut deferred_once, deferred(9));
    fold(&mut deferred_once, held(9, HoldCause::Deferred));
    fold(&mut deferred_once, answered("D-1", 1, "A", Person::User));
    let task = deferred_once.state.tasks.get_mut(&TaskId(9)).expect("T-9");
    task.brief.finished = Some("x".repeat(knobs::DECISION_TEXT_MAX + 1));
    put(&mut deferred_once, 9, TaskState::Done { finished_by: None });
    assert_has(
        &page(&deferred_once, "D-1", Person::User),
        "x\n  1 more byte is left out.\n",
    );
}

/// A task that is no research says in its brief what it did.
#[test]
fn the_page_prints_what_another_task_says_of_its_work() {
    let on_hold = |finished: Option<&str>| {
        let mut sim = with_draft(&easy());
        fold(&mut sim, row(8, &[], &[]));
        fold(&mut sim, row(9, &[], &[]));
        fold(&mut sim, deferred(8));
        fold(&mut sim, held(8, HoldCause::Deferred));
        wait_minutes(&mut sim, 1);
        fold(&mut sim, held(9, HoldCause::TriggerMoved));
        let task = sim.state.tasks.get_mut(&TaskId(9)).expect("T-9");
        task.brief.finished = finished.map(str::to_owned);
        wait_minutes(&mut sim, 1);
        fold(&mut sim, released(9, ReleaseOutcome::Done));
        page(&sim, "D-1", Person::Driver)
    };

    let page = on_hold(Some("the store is built"));
    assert_has(
        &page,
        "\nD-1 waited for T-9 first, and that is done. Draft 2 is to be made from that, and is not \
         written yet. What it left stands further down.\n",
    );
    assert_has(
        &page,
        "\nThe driver put it off, at +1m.\nWhat T-9 says of its work:\n| the store is built\n",
    );
    assert_has(
        &page,
        "  +1m the driver put it off until T-8 ends\n  +2m T-9 went on with that work, and it \
         was held until T-9 ends\n  +3m T-9 was done, and draft 2 was ordered\n",
    );
    assert_has(
        &on_hold(Some(&"x".repeat(knobs::DECISION_TEXT_MAX + 1))),
        "x\n  1 more byte is left out. The drafter got all of it.\n",
    );
    assert_has(&on_hold(None), "\nT-9 left nothing for D-1.\n");
}

#[test]
fn the_page_says_when_a_hold_ended_with_nothing() {
    let mut steer = steered_once();
    fold(&mut steer, released(2, ReleaseOutcome::Dropped));
    let ended = |outcome| {
        let mut sim = with_draft(&easy());
        fold(&mut sim, row(9, &[], &[]));
        fold(&mut sim, held(9, HoldCause::Posted));
        fold(&mut sim, released(9, outcome));
        page(&sim, "D-1", Person::User)
    };
    // Nobody reads the brief of a task that did not do its work.
    let task = steer.state.tasks.get_mut(&TaskId(2)).expect("T-2");
    task.brief.findings = Some("half of it".into());

    let steer = page(&steer, "D-1", Person::User);
    assert_has(
        &steer,
        "\nD-1 waited for T-2 first, which ended without its work. So D-1 is open again, with no new \
         draft. Nobody looked into the proposal.\n",
    );
    assert_has(&steer, "| why not a database?\nT-2 left nothing for D-1.\n");
    assert_has(
        &steer,
        "  +2m T-2 ended without its work, so the wait ended\n",
    );
    let cycle = ended(ReleaseOutcome::Cycle);
    assert_has(
        &cycle,
        "\nD-1 waited for T-9 first, and T-9 came to wait for D-1 itself. So D-1 is open again, with \
         no new draft.\n",
    );
    assert_has(
        &cycle,
        "  +1m it was held until T-9 ends, as the run that asked said\n  +1m T-9 came to wait \
         for this decision itself, so the wait ended\n",
    );
    assert_has(
        &ended(ReleaseOutcome::Dropped),
        "\nD-1 waited for T-9 first, which ended without its work. So D-1 is open again, with no new \
         draft.\n",
    );
}

/// "No new draft" is true until somebody orders one, and "open" until somebody answers.
#[test]
fn the_page_forgets_a_hold_that_brought_nothing_once_something_newer_happened() {
    let is_told = |sim: &Sim| page(sim, "D-1", Person::User).contains("is open again");
    let mut sim = steered_once();
    fold(&mut sim, released(2, ReleaseOutcome::Dropped));
    assert!(is_told(&sim));
    let mut closed = steered_once();
    fold(&mut closed, released(2, ReleaseOutcome::Dropped));
    fold(&mut closed, answered("D-1", 1, "A", Person::User));
    assert!(!is_told(&closed));

    wait_minutes(&mut sim, 1);
    fold(&mut sim, redraft("D-1"));
    assert!(!is_told(&sim));
    fold(&mut sim, drafted("D-1", 2, &easy()));
    assert!(!is_told(&sim));
    assert_has(
        &page(&sim, "D-1", Person::User),
        "T-2 left nothing for D-1.\n",
    );
}

/// A page names so many holds, the newest first.
#[test]
fn the_page_leaves_out_the_oldest_of_many_holds() {
    let mut sim = with_draft(&easy());
    for n in 1..=12 {
        fold(&mut sim, row(n, &[], &[]));
        fold(&mut sim, deferred(n));
        fold(&mut sim, held(n, HoldCause::Deferred));
        fold(&mut sim, released(n, ReleaseOutcome::Done));
    }

    let page = page(&sim, "D-1", Person::User);

    let left: Vec<&str> = page
        .lines()
        .filter_map(|line| line.strip_suffix(" left nothing for D-1."))
        .collect();
    assert_eq!(left.first(), Some(&"T-12"));
    assert_has(&page, "  and 2 more");
    assert_eq!(left.len(), 10);
}

/// The work of a steer goes on after the answer, and the page says how to end it.
#[test]
fn the_page_of_an_answered_decision_names_the_task_that_still_looks_into_it() {
    let mut sim = steered_once();
    fold(&mut sim, answered("D-1", 1, "A", Person::User));

    assert_has(
        &page(&sim, "D-1", Person::User),
        "T-2 still looks into the proposal for D-1, and nobody waits for that any more. To end it, \
         run `core task drop T-2 --reason <why>`.\n",
    );
}

fn card(sim: &Sim, id: &str, person: Person) -> Card {
    let card = sim.state.decision_card(&id.into(), reader(person));
    card.expect("a decision")
}

/// The options that the person can answer with.
fn choices(card: &Card) -> Vec<&str> {
    let options = card.options.iter().filter(|option| option.can_choose);
    options.map(|option| option.id.0.as_str()).collect()
}

#[test]
fn a_card_offers_each_person_what_the_core_takes_from_them_now() {
    use Action::{Defer, MarkFundamental, MarkIrreversible, Redraft, Steer, Withdraw};
    let open = [raised("D-1"), drafted("D-1", 1, &moderate())];
    let first_judge = judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Moderate));
    let with = |more: Vec<EventBody>| sim(open.iter().cloned().chain(more));
    let both = [Person::User, Person::Driver];

    let every = vec![
        Steer,
        Defer,
        MarkFundamental,
        MarkIrreversible,
        Withdraw,
        Redraft,
    ];
    let but = |left_out: &[Action]| {
        let mut rest = every.clone();
        rest.retain(|action| !left_out.contains(action));
        rest
    };

    // The judge can still find that it is the user's.
    let unrated = with(vec![]);
    let user = card(&unrated, "D-1", Person::User);
    assert_eq!((choices(&user), &user.can), (vec!["A", "B"], &every));
    let driver = card(&unrated, "D-1", Person::Driver);
    assert_eq!(
        (choices(&driver), driver.can.clone()),
        (vec![], but(&[Withdraw]))
    );

    let rated = with(vec![first_judge.clone()]);
    for person in both {
        let card = card(&rated, "D-1", person);
        assert_eq!((choices(&card), &card.can), (vec!["A", "B"], &every));
    }

    let marked = with(vec![first_judge.clone(), fundamental("D-1")]);
    let user = card(&marked, "D-1", Person::User);
    assert_eq!(
        (choices(&user), user.can.clone()),
        (vec!["A", "B"], but(&[MarkFundamental]))
    );
    let driver = card(&marked, "D-1", Person::Driver);
    assert_eq!(
        (choices(&driver), driver.can.clone()),
        (vec![], but(&[MarkFundamental, Withdraw]))
    );

    let held = [
        row(1, &[], &[]),
        first_judge.clone(),
        deferred(1),
        held(1, HoldCause::Deferred),
    ];
    let user = card(&with(held.to_vec()), "D-1", Person::User);
    assert_eq!(
        (choices(&user), user.can.clone()),
        (vec!["A", "B"], but(&[Steer, Defer, Redraft]))
    );

    let closed = with(vec![first_judge, answered("D-1", 1, "B", Person::User)]);
    for person in both {
        let card = card(&closed, "D-1", person);
        assert_eq!((choices(&card), &card.can), (vec![], &vec![]));
        assert_eq!([card.unanswered, card.answering], [vec![], vec![]]);
    }
}

#[test]
fn a_card_before_the_first_draft_has_the_question_and_no_option() {
    let card = card(&sim([raised("D-1")]), "D-1", Person::User);
    assert_eq!((card.draft_no, card.options), (None, vec![]));
    assert!(matches!(&card.question[..], [Line::Quote(_)]));
    let of_a_draft = [card.recommendation, card.undo, card.detail];
    assert_eq!(of_a_draft, [vec![], vec![], vec![]]);
    let unknown = sim([]).state.decision_card(&"D-7".into(), USER());
    let why = "unknown decision D-7: the core has no decision with this id";
    assert_eq!(unknown, Err(Refused(why.to_owned())));
}

/// What the person has to know before they press a button. Each command is gone, with the
/// words that lead to it.
#[test]
fn a_card_says_why_an_option_cannot_be_chosen_and_what_became_of_a_newer_draft() {
    let after = |events: Vec<EventBody>| {
        let mut sim = with_draft(&easy());
        for event in events {
            fold(&mut sim, event);
        }
        sim
    };
    let other_ways = "To have another idea looked into first, run `core decision steer D-1 \
                      \"<proposal>\"`. To let a task end first, run `core decision defer D-1 \
                      --until <task>`. A new draft is then made from what that task left.\n";
    let failed = || [&[redraft("D-1")][..], &drafter_failed(2)].concat();
    let suspended = [defaulted("D-1", 1, "A"), fundamental("D-1")];
    let only_a = |applies: &str| {
        format!(
            "Only option A can be chosen now. It {applies}, and no other option can replace it \
             yet. To choose another one later, do not answer now.\nAn answer is final.\n"
        )
    };
    let cases = [
        (
            [&[fundamental("D-1")][..], &failed()].concat(),
            Person::User,
            vec!["A", "B"],
            format!(
                "An answer is final.\nDraft 2 failed. If no option fits, `core decision redraft \
                 D-1` orders a new draft.\n{other_ways}"
            ),
        ),
        (
            vec![fundamental("D-1"), redraft("D-1")],
            Person::User,
            vec!["A", "B"],
            "An answer is final.\nDraft 2 is being written.\n".into(),
        ),
        (
            vec![redraft("D-1")],
            Person::Driver,
            vec![],
            "An answer is final.\nWait for the drafter of draft 2. Until it is rated, only the \
             user can answer.\nDraft 2 is being written.\n"
                .into(),
        ),
        (
            vec![defaulted("D-1", 1, "A")],
            Person::Driver,
            vec!["A"],
            format!(
                "{}To stop it until the user answers, run `core decision mark-fundamental D-1 \
                 --reason <why>`.\n",
                only_a("applies already")
            ),
        ),
        (
            [&suspended[..], &failed()].concat(),
            Person::Driver,
            vec![],
            format!(
                "{}Only the user can choose option A.\nDraft 2 failed. To order a new draft, run \
                 `core decision redraft D-1`.\n",
                only_a("was applied before")
            ),
        ),
    ];
    for (events, person, can_choose, said) in cases {
        let card = card(&after(events), "D-1", person);
        assert_eq!((choices(&card), text(&card.answering)), (can_choose, said));
    }
}

/// Its lines are those of the terminal, which `decision_shown` checks. Here each text is too long
/// for the terminal, and each list too.
#[test]
fn a_card_has_the_newest_draft_and_leaves_nothing_of_it_out() {
    let long = "x".repeat(9_000);
    let fields = json!({
        "question": long, "detail_md": long, "recommendation_why": long,
    });
    let rows: Vec<Value> = (1..=12).map(|n| entry_row(&format!("r{n}"), &[])).collect();
    let mut options = [option_with_rows("A", &rows), option("B", "easy")];
    options[0]["summary"] = json!(long);
    let tasks = (1..=12).map(|n| row(n, &["D-1"], &[]));
    let sim = sim([
        raised("D-1"),
        drafted("D-1", 1, &moderate()),
        redraft("D-1"),
    ]
    .into_iter()
    .chain(tasks)
    .chain([drafted_with("D-1", 2, &options, &fields)]));

    let card = card(&sim, "D-1", Person::User);

    assert_eq!(card.draft_no, Some(2));
    let whole = Line::Quote(long);
    assert_eq!(card.question, std::slice::from_ref(&whole));
    let heading = Line::Core("Details for a programmer:".into());
    assert_eq!(card.detail, [heading, whole.clone()]);
    assert!(card.recommendation.contains(&whole));
    let recommended = card.options.iter().filter(|option| option.is_recommended);
    let recommended: Vec<_> = recommended.collect();
    let [a] = &recommended[..] else {
        panic!("{recommended:?}")
    };
    assert_eq!(a.id, OptionId("A".into()));
    assert!(a.about.contains(&whole));
    assert_has(&text(&a.about), "| build r12\n  It is easy to undo later");
    assert_has(&text(&card.about), "12 tasks wait for the answer:\n");
    assert_has(&text(&card.about), "  T-12 (queued):\n| task 12\n");
}

#[test]
fn the_questions_of_a_list_stand_apart_in_the_order_of_the_view() {
    let sim = one_of_each();
    let List {
        head,
        decisions,
        left_out,
    } = sim.state.decisions_listed(of(Person::User), USER());
    let ids: Vec<String> = decisions.iter().map(|one| one.id.to_string()).collect();
    assert_eq!(ids, order(&sim, of(Person::User)));
    let printed = list(&sim, of(Person::User));
    for one in &decisions {
        assert_has(
            &printed,
            &format!("Decision {}\n{}", one.id, text(&one.about)),
        );
    }
    assert!(printed.starts_with(&text(&head)), "{printed}");
    assert!(printed.ends_with(&text(&left_out)), "{printed}");
    assert_has(&text(&left_out), "Not in this list: ");
    assert_has(&text(&left_out), "nobody has to answer: ");
}
