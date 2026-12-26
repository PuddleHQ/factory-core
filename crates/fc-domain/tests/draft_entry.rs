//! Flow 2 §4: the draft that a drafter returns is checked and posted in the pass
//! of its result, or refused. The text of each refusal is in `refusal_texts.rs`.

#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{Outcome, replay};
use fc_domain::state::Owner;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The first job of a `ready` core whose first event is `decision.raised`.
const J: u64 = 13;

fn ready() -> Sim {
    Sim::ready_with(config_with_complex(None))
}

/// A core with the question D-1.
fn asked() -> Sim {
    let mut sim = ready();
    sim.input(raised("D-1"));
    sim
}

/// A core with T-1, and the question D-1 about its redesign.
fn redesign() -> Sim {
    let mut sim = ready();
    sim.input(EventBody::TaskCreated(without_area(1)));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        ..question("D-1")
    }));
    sim
}

fn of_entry(entry: &Value) -> Value {
    json!({"entry": entry})
}

fn good() -> Value {
    of_entry(&good_entry())
}

fn duplicate_of(id: &str) -> Value {
    json!({"duplicate_of": id})
}

fn d<'s>(sim: &'s Sim, id: &str) -> &'s Decision {
    &sim.state.decisions[&DecisionId::from(id)]
}

fn needing(n: u64, decision: &str) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        needs: vec![decision.into()],
        ..without_area(n)
    })
}

/// Only the events of `sim` about decisions and judgments that came of `decisions`.
fn told(decisions: &[EventBody]) -> Vec<&EventBody> {
    let is_told = |name: &str| name.starts_with("decision.") || name.starts_with("judgment.");
    let mut told: Vec<_> = decisions.iter().collect();
    told.retain(|decision| is_told(decision.type_name()));
    told
}

fn drafter_mark(draft_no: u32, reason: &str) -> Mark {
    Mark {
        by: MarkedBy::Drafter { draft_no },
        reason: reason.to_owned(),
    }
}

/// The whole pass, as the log holds it.
#[test]
fn a_good_draft_is_posted_and_recorded_in_the_pass_of_its_result() {
    let mut sim = asked();
    sim.input(needing(1, "D-1"));
    sim.input(judged(4, "D-9", 1, Agreement::Agree, None));
    let at = start_drafter(&mut sim, "D-1", 1);

    let decisions = sim.input(drafter_result(at, &good()));

    let entry: Entry = serde_json::from_value(good_entry()).expect("an entry");
    assert_eq!(
        decisions[..8],
        [
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::DecisionDrafter,
            }),
            EventBody::DecisionPosted(DecisionPosted {
                decision_id: "D-1".into(),
                draft_no: 1,
                job_id: JobId(J),
                entry: bounded(entry),
            }),
            EventBody::JudgmentRecorded(JudgmentRecorded {
                judgment_id: JudgmentId(5),
                job_id: JobId(J),
                judged: Judged::DecisionDraft {
                    subject: DraftSubject {
                        decision_id: "D-1".into(),
                        draft_no: 1,
                    },
                    verdict: Rating::Easy,
                    reason: words("A is easy"),
                },
            }),
            released(at, ReleaseCause::Ended),
            job_finished(J, JobOutcome::Succeeded),
            EventBody::CleanupRequested(CleanupRequested {
                of: CleanupOf::Job(JobId(J)),
                host_id: "h1".into(),
                paths: vec![],
            }),
            revoke_ordered(at),
            defaulted("D-1", 1, "A"),
        ]
    );
    assert_eq!(d(&sim, "D-1").state, DecisionState::Defaulted);
    assert_eq!(d(&sim, "D-1").whose(), Whose::Driver);
}

/// F2-J74: the record says what the draft says of the option that it recommends.
/// F2-J15, F2-J18: the fields go by the class of any option, and by that grade.
#[test]
fn the_grade_and_the_class_of_a_draft_say_whose_the_decision_is() {
    let of_class = |id: &str, grade: &str| {
        with(
            full_option(id, grade, &[]),
            "/irreversible_class",
            json!("paid"),
        )
    };
    let plain = |id: &str, grade: &str| full_option(id, grade, &[]);
    let judge = Whose::Unrated(RatingJob::Judge { draft_no: 1 });
    let table = [
        (
            [plain("A", "easy"), plain("B", "fundamental")],
            Rating::Easy,
            Whose::Driver,
            None,
            None,
        ),
        (
            [plain("A", "moderate"), plain("B", "easy")],
            Rating::Moderate,
            judge,
            None,
            None,
        ),
        (
            [plain("A", "fundamental"), plain("B", "easy")],
            Rating::Fundamental,
            Whose::User,
            Some(drafter_mark(1, "A is fundamental")),
            None,
        ),
        (
            [plain("A", "easy"), of_class("B", "moderate")],
            Rating::Easy,
            Whose::User,
            None,
            Some(drafter_mark(1, "B is moderate")),
        ),
        (
            [of_class("A", "easy"), plain("B", "easy")],
            Rating::Irreversible,
            Whose::User,
            None,
            Some(drafter_mark(1, "A is easy")),
        ),
    ];
    for (options, verdict, whose, fundamental, irreversible) in table {
        let mut sim = asked();

        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry_of(&options)));

        let recorded = decisions.iter().find_map(|decision| {
            let EventBody::JudgmentRecorded(recorded) = decision else {
                return None;
            };
            Some(&recorded.judged)
        });
        let Some(Judged::DecisionDraft { verdict: said, .. }) = recorded else {
            panic!("{:?}", names(&decisions));
        };
        assert_eq!(*said, verdict);
        let decision = d(&sim, "D-1");
        assert_eq!(decision.whose(), whose);
        assert_eq!(decision.fundamental, fundamental);
        assert_eq!(decision.irreversible, irreversible);
    }
}

/// F2-J19: a second draft that leaves the class out and lowers the grade takes
/// nothing back.
#[test]
fn no_later_draft_lowers_what_an_earlier_one_set() {
    let mut sim = asked();
    let first = [
        full_option("A", "fundamental", &[]),
        with(
            full_option("B", "easy", &[]),
            "/irreversible_class",
            json!("outward"),
        ),
    ];
    draft(&mut sim, "D-1", 1, &of_entry(&entry_of(&first)));
    let before = d(&sim, "D-1").clone();
    sim.input(redraft("D-1"));

    let second = [full_option("A", "easy", &[]), full_option("B", "easy", &[])];
    let decisions = draft(&mut sim, "D-1", 2, &of_entry(&entry_of(&second)));

    assert_eq!(
        names(&told(&decisions).into_iter().cloned().collect::<Vec<_>>()),
        ["decision.posted", "judgment.recorded"]
    );
    let after = d(&sim, "D-1");
    assert_eq!(after.fundamental, before.fundamental);
    assert_eq!(after.irreversible, before.irreversible);
    assert_eq!(after.whose(), Whose::User);
    assert_eq!(after.grade(2, &"A".into()), Some(Grade::Fundamental));
}

/// F2-J70: a job gets three runs, so one refusal names all that is wrong, and the
/// next run reads it.
#[test]
fn a_bad_draft_is_told_every_fault_at_once_and_the_next_run_can_mend_it() {
    let mut sim = asked();
    let entry = json!({
        "question": " ",
        "options": [
            {"id": "A", "title": "t", "summary": 3, "effort_days": -1, "reversibility": "hard",
                "why": "w", "irreversible_class": null, "rows": [row_of("T-5", &["r9"])]},
        ],
        "recommended": "B", "recommendation_why": "w", "undo_plan": null, "priority": "P0",
        "detail_md": "",
    });

    let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));

    let reason = "`question` is empty; \
                  `options` has 1, and needs at least 2; \
                  option A: `summary` is not a text; \
                  option A: `effort_days` is -1, and goes from 0 to 365; \
                  option A: `reversibility` \"hard\" is no grade; \
                  option A, row T-5: `key` \"T-5\" is the id of a task; \
                  option A, row T-5: the dep \"r9\" is neither the `key` of a row in the same list \
                  nor the id of a task; \
                  `recommended` \"B\" is no `id` of an option; \
                  `priority` P0 is not for a decision";
    assert_eq!(
        decisions[..2],
        [
            EventBody::ResultRefused(ResultRefused {
                at: at(J, 1),
                refusal: ResultRefusal::Schema,
                reason: reason.to_owned(),
            }),
            classified(at(J, 1), Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    assert_eq!(told(&decisions), Vec::<&EventBody>::new());
    assert_eq!(d(&sim, "D-1").state, DecisionState::Raised);
    let Owner::Own { wait, .. } = &sim.state.jobs[&JobId(J)].owner else {
        panic!("a drafter has no task");
    };
    let failure = wait.last_failure.as_ref().expect("a failure");
    assert_eq!(failure.schema_errors, [reason]);

    let decisions = draft(&mut sim, "D-1", 1, &good());

    assert_eq!(refused(&decisions), None);
    assert_eq!(d(&sim, "D-1").drafts[&1].job_id, JobId(J));
}

#[test]
fn a_refusal_names_twenty_faults_and_counts_the_others() {
    let refusal_of = |count: usize| {
        let ids = (0..count).map(|n| format!("O{n}"));
        let options: Vec<Value> = ids
            .map(|id| with(full_option(&id, "easy", &[]), "/title", json!("")))
            .collect();
        let mut sim = asked();
        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry_of(&options)));
        refused(&decisions).expect("a refusal").to_owned()
    };
    let named = |count: usize| {
        let faults = (0..count).map(|n| format!("option O{n}: `title` is empty"));
        faults.collect::<Vec<_>>().join("; ")
    };

    assert_eq!(refusal_of(20), named(20));
    assert_eq!(refusal_of(21), format!("{}; and 1 more", named(20)));
    assert_eq!(refusal_of(300), format!("{}; and 280 more", named(20)));
}

/// A fault can name twenty rows, and no log has to hold all of a long one. What is
/// wrong stands before the names.
#[test]
fn a_fault_is_cut_after_400_characters() {
    let key = |n: usize| format!("{:é<90}", n + 10);
    let rows: Vec<Value> = (0..20)
        .map(|n| row_of(&key(n), &[&key((n + 1) % 20)]))
        .collect();
    let entry = with(good_entry(), "/options/0/rows", json!(rows));
    let mut sim = asked();

    let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));

    let names = (0..20).map(|n| format!("\"{}{}...\"", n + 10, "é".repeat(78)));
    let told = format!(
        "option A: the `deps` go in a circle in the rows {}",
        names.collect::<Vec<_>>().join(", ")
    );
    let cut: String = told.chars().take(400).collect();
    let first = refused(&decisions).and_then(|refusal| refusal.split("; ").next());
    assert_eq!(first, Some(cut.as_str()));
}

/// A path is cut, and neither what is wrong with it nor the right path, also behind
/// the longest names of an option and a row.
#[test]
fn a_long_path_leaves_room_for_what_is_wrong_with_it() {
    let (option, row) = ("o".repeat(40), "r".repeat(40));
    let refusal_of = |path: String| {
        let mut rows = [row_of(&row, &[])];
        rows[0]["footprint"]["files"] = json!([path]);
        let options = [
            full_option(&option, "easy", &rows),
            full_option("B", "easy", &[]),
        ];
        let decisions = draft(&mut asked(), "D-1", 1, &of_entry(&entry_of(&options)));
        refused(&decisions).map(str::to_owned)
    };
    let told = |shown: &str, instead: &str| {
        Some(format!(
            "option {option}, row {row}: the footprint file `/{shown}...` starts with /, and a path \
             begins at the root of the repo. {instead}"
        ))
    };
    let shown = "é".repeat(79);

    let longest = "é".repeat(120);
    assert_eq!(
        refusal_of(format!("/{longest}")),
        told(&shown, &format!("Write `{longest}`"))
    );
    for length in [121, 1_000] {
        let path = format!("/{}", "é".repeat(length));
        assert_eq!(refusal_of(path), told(&shown, "Write it as git does"));
    }
    // What is wrong stands before a text whose escapes are longer than a fault.
    let path = "\u{202e}".repeat(80);
    let told = format!(
        "option {option}, row {row}: a footprint file has a line break or another control \
         character: {path:?}"
    );
    let cut: String = told.chars().take(400).collect();
    assert_eq!(refusal_of(path), Some(cut));
}

/// A name of a run stands in lines that the core writes, on a page and in a list.
#[test]
fn a_name_is_one_line_that_a_person_can_see() {
    let refusal_of = |field: &str, value: Value| {
        let mut sim = asked();
        let entry = with(good_entry(), &format!("/options/0/rows/0/{field}"), value);
        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));
        let refusal = refused(&decisions).map(str::to_owned);
        refusal.map(|refusal| refusal.replace("option A, row r1: ", ""))
    };
    let in_lines = ["\n", "\r", "\t", "\0", "\u{85}", "\u{2028}", "\u{2029}"];
    let directions = [
        "\u{61c}", "\u{200e}", "\u{200f}", "\u{202a}", "\u{202e}", "\u{2066}", "\u{2069}",
    ];
    for control in in_lines.into_iter().chain(directions) {
        let text = format!("a{control}b");
        for (field, name) in [
            ("name", "name"),
            ("goal", "goal"),
            ("footprint/area", "area"),
        ] {
            let told = format!("`{name}` has a line break or another control character");
            assert_eq!(refusal_of(field, json!(text)), Some(told), "{text:?}");
        }
        let told = format!("`required_tags` has {text:?}, which is no tag");
        assert_eq!(refusal_of("required_tags", json!([text])), Some(told));
        let told =
            format!("a footprint file has a line break or another control character: {text:?}");
        assert_eq!(refusal_of("footprint/files", json!([text])), Some(told));
    }
    let unseen = [
        "\u{200b}",
        "\u{a0}",
        "\u{3000}",
        "\u{ad}",
        "\u{3164}",
        "\u{2060}",
        "\u{feff}",
        "\u{e0041}",
        " \u{200d}\u{fe0f}",
    ];
    for text in unseen {
        let told = "`name` is empty".to_owned();
        assert_eq!(refusal_of("name", json!(text)), Some(told), "{text:?}");
        let told = format!("`required_tags` has {text:?}, which is no tag");
        assert_eq!(refusal_of("required_tags", json!([text])), Some(told));
    }
    // An emoji of several parts, a script without spaces, and a tag of two words.
    for text in ["👩\u{200d}💻 ✔\u{fe0f}", "日本語", "e\u{301}"] {
        assert_eq!(refusal_of("name", json!(text)), None, "{text:?}");
    }
    assert_eq!(refusal_of("required_tags", json!(["big disk"])), None);
}

/// F2-J28: the entry is measured as JSON before it is stored, and never cut.
#[test]
fn an_entry_over_the_limit_is_refused_and_one_at_the_limit_is_posted() {
    let of_size = |entry: Value, bytes: usize| {
        let rest = bytes - entry.to_string().len();
        with(entry, "/detail_md", json!("x".repeat(rest)))
    };
    let refusal_of = |entry: Value| {
        let mut sim = asked();
        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));
        refused(&decisions).map(str::to_owned)
    };

    assert_eq!(refusal_of(of_size(good_entry(), 128_000)), None);
    assert_eq!(
        refusal_of(of_size(good_entry(), 128_001)).as_deref(),
        Some("`entry` is too long: 128001 bytes as JSON, at most 128000")
    );
    // What is stored has the `kind` that the run left out.
    let no_kind = without(good_entry(), "/options/0/rows/0", "kind");
    assert_eq!(
        refusal_of(of_size(no_kind.clone(), 128_000)).as_deref(),
        Some("`entry` is too long: 128016 bytes as JSON, at most 128000")
    );
    assert_eq!(refusal_of(of_size(no_kind, 127_984)), None);
}

/// Its size is all that a run hears of a huge entry, whatever else is wrong in it.
#[test]
fn an_entry_over_the_limit_is_not_read() {
    let mut sim = asked();
    let entry = json!({"question": "x".repeat(128_000)});
    let bytes = entry.to_string().len();

    let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));

    let told = format!("`entry` is too long: {bytes} bytes as JSON, at most 128000");
    assert_eq!(refused(&decisions), Some(told.as_str()));
}

/// F2-J72: what the page of the drafter allows at its limits.
#[test]
fn an_entry_at_every_limit_is_posted() {
    let rows: Vec<Value> = (1..=20)
        .map(|n| {
            let before = format!("r{}", n - 1);
            let deps = if n == 1 {
                vec![]
            } else {
                vec![before.as_str(), "T-1"]
            };
            row_of(&format!("r{n}"), &deps)
        })
        .collect();
    let id = format!("0{}abc", "x_.-".repeat(9));
    assert_eq!(id.len(), 40);
    let mut longest = full_option(&id, "easy", &rows);
    longest["effort_days"] = json!(365);
    longest["why"] = json!("y".repeat(7_998));
    longest["rows"][0]["footprint"] = json!({"files": [], "area": ""});
    longest["rows"][0]["required_tags"] = json!([]);
    longest["rows"][0]["goal"] = json!("GL-3");
    longest["rows"][0]["name"] = json!("é".repeat(200));
    let ten: Vec<String> = (1..=10).map(|n| format!("r{n}")).collect();
    longest["rows"][19]["deps"] = json!(ten);
    longest["rows"][1]["footprint"]["files"] = json!(["src/**", "a b/[c].rs"]);
    let hundred: Vec<String> = (0..100).map(|n| format!("src/{n}.rs")).collect();
    longest["rows"][2]["footprint"]["files"] = json!(hundred);
    let twenty: Vec<String> = (10..30).map(|n| format!("tag-{n}")).collect();
    longest["rows"][2]["required_tags"] = json!(twenty);
    let nothing = with(full_option("B", "easy", &[]), "/effort_days", json!(0));
    let mut entry = entry_of(&[longest, nothing]);
    entry["undo_plan"]["rows"] = json!(rows);
    entry["priority"] = json!("P1");
    let mut sim = asked();
    sim.input(EventBody::TaskCreated(without_area(1)));

    let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry.clone()));

    assert_eq!(refused(&decisions), None);
    let posted: &Entry = &d(&sim, "D-1").drafts[&1].entry;
    assert_eq!(serde_json::to_value(posted).ok(), Some(entry));
}

/// F2-J71.
#[test]
fn only_a_recommended_option_with_a_class_does_without_an_undo_plan() {
    let paid = |id: &str| {
        with(
            full_option(id, "easy", &[]),
            "/irreversible_class",
            json!("paid"),
        )
    };
    let plain = |id: &str| full_option(id, "easy", &[]);
    let refusal_of = |options: [Value; 2]| {
        let entry = with(entry_of(&options), "/undo_plan", Value::Null);
        let mut sim = asked();
        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));
        refused(&decisions).map(str::to_owned)
    };
    let missing = "`undo_plan` is missing, and the recommended option has no `irreversible_class`";

    assert_eq!(refusal_of([paid("A"), plain("B")]), None);
    assert_eq!(
        refusal_of([plain("A"), paid("B")]).as_deref(),
        Some(missing)
    );
    assert_eq!(
        refusal_of([plain("A"), plain("B")]).as_deref(),
        Some(missing)
    );
}

/// Flow 2 §4: the task of a redesign closes in favour of a row of the option.
#[test]
fn a_redesign_needs_a_row_in_each_option_and_none_that_waits_for_its_task() {
    let with_deps = |deps: &[&str]| {
        of_entry(&entry_of(&[
            full_option("A", "easy", &[row_of("r1", deps)]),
            full_option("B", "easy", &[row_of("r1", &[])]),
        ]))
    };
    let replaced = "is the task that this redesign replaces, or waits for it: that task closes once \
                    an option is chosen, and its work goes to the rows of the option";
    let refusal_of = |payload: Value| {
        let mut sim = redesign();
        // T-2 waits for T-1, T-3 for T-2, and T-4 for nothing.
        for (n, dep) in [(2, Some(1)), (3, Some(2)), (4, None)] {
            sim.input(EventBody::TaskCreated(TaskCreated {
                deps: dep.map(|dep| Edge::done(TaskId(dep))).into_iter().collect(),
                ..without_area(n)
            }));
        }
        let decisions = draft(&mut sim, "D-1", 1, &payload);
        refused(&decisions).map(str::to_owned)
    };

    assert_eq!(refusal_of(with_deps(&["T-4"])), None);
    for dep in ["T-1", "T-2", "T-3"] {
        assert_eq!(
            refusal_of(with_deps(&[dep])),
            Some(format!("option A, row r1: the dep \"{dep}\" {replaced}"))
        );
    }
    assert_eq!(
        refusal_of(good()).as_deref(),
        Some("option B: `rows` is empty, and a redesign needs a task")
    );
}

const LOST: &str = "has ended without its work, and no other task does it";
const REPLACED: &str = "is the task that this redesign replaces, or waits for it: that task closes \
                        once an option is chosen, and its work goes to the rows of the option";

fn ends(sim: &mut Sim, n: u64, to: TaskState) {
    let from = sim.task_state(n);
    sim.input(changed(n, from, to, TransitionCause::Hold));
}

fn handed_to(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

/// What the core says of a draft whose row r1 waits for T-`dep`.
fn refusal_of_dep(sim: &mut Sim, dep: u64) -> Option<String> {
    let dep = format!("T-{dep}");
    let options = [
        full_option("A", "easy", &[row_of("r1", &[&dep])]),
        full_option("B", "easy", &[row_of("r1", &[])]),
    ];
    let decisions = draft(sim, "D-1", 1, &of_entry(&entry_of(&options)));
    refused(&decisions).map(str::to_owned)
}

/// T-1 handed its work to T-2, that one to T-3, and the user dropped T-3.
#[test]
fn a_row_cannot_wait_for_work_that_was_lost_further_on() {
    let mut sim = asked();
    for n in [1, 2, 3] {
        sim.input(needing(n, "D-9"));
    }
    ends(&mut sim, 1, handed_to(2));
    ends(&mut sim, 2, handed_to(3));
    let reason = DropReason::User;
    ends(&mut sim, 3, TaskState::Dropped { reason });

    let refusal = refusal_of_dep(&mut sim, 1);

    let told = format!("option A, row r1: the dep \"T-1\" {LOST}");
    assert_eq!(refusal, Some(told));
}

/// T-1 is redesigned, T-2 waits for it, and T-3 handed its work to T-2.
#[test]
fn a_row_of_a_redesign_cannot_wait_for_a_task_whose_work_waits_for_the_old_one() {
    let mut sim = redesign();
    sim.input(EventBody::TaskCreated(TaskCreated {
        deps: vec![Edge::done(TaskId(1))],
        ..without_area(2)
    }));
    sim.input(needing(3, "D-9"));
    ends(&mut sim, 3, handed_to(2));

    let refusal = refusal_of_dep(&mut sim, 3);

    let told = format!("option A, row r1: the dep \"T-3\" {REPLACED}");
    assert_eq!(refusal, Some(told));
}

/// Six tasks, some with deps on each other, of which some have ended in any way.
/// None can launch.
fn any_board(dice: &mut Dice, sim: &mut Sim) {
    let tasks = 2..=7_u64;
    for n in tasks.clone() {
        let deps: BTreeSet<TaskId> = (0..dice.below(3))
            .map(|_| TaskId(1 + dice.below(n - 1)))
            .collect();
        sim.input(EventBody::TaskCreated(TaskCreated {
            needs: vec!["D-9".into()],
            deps: deps.into_iter().map(Edge::done).collect(),
            ..without_area(n)
        }));
    }
    for n in tasks {
        let other = 1 + dice.below(7);
        let task_id = TaskId(other);
        let to = match dice.below(6) {
            0 | 1 if other != n => handed_to(other),
            2 if other != n => TaskState::Dropped {
                reason: DropReason::DuplicateOf { task_id },
            },
            3 => TaskState::Dropped {
                reason: DropReason::User,
            },
            4 => TaskState::Done { finished_by: None },
            _ => continue,
        };
        ends(sim, n, to);
    }
}

/// F2-J77 on any board. The check refuses a dep exactly when the row of the option
/// would wait for lost work, or in a circle with the task that a redesign replaces.
/// The same draft without the check shows which.
#[test]
fn a_draft_is_accepted_only_when_its_row_can_start_one_day() {
    let mut seen = BTreeMap::new();
    for seed in 1..=60 {
        for is_redesign in [false, true] {
            let mut sim = if is_redesign { redesign() } else { asked() };
            if !is_redesign {
                sim.input(needing(1, "D-9"));
            }
            any_board(&mut Dice(seed), &mut sim);
            for dep in 1..=7 {
                let board = || Sim {
                    defaults_apply: true,
                    state: sim.state.clone(),
                    clock: sim.clock,
                    log: Vec::new(),
                };
                let mut unchecked = board();
                let name = format!("T-{dep}");
                let rows = [row_of("r1", &[&name])];
                let options = [full_option("A", "easy", &rows), option("B", "easy")];
                unchecked.input(drafted("D-1", 1, &options));
                unchecked.input(answered("D-1", 1, "A", Person::User));
                let row = TaskId(8);
                assert!(unchecked.state.tasks.contains_key(&row));
                let subject = Subject::Task { task_id: row };
                let mut alerts = unchecked.state.alerts.iter();
                let is_lost = alerts
                    .any(|alert| alert.kind == AlertKind::DepDropped && alert.subject == subject);
                let is_circle = is_redesign && {
                    let from = unchecked.task_state(1);
                    let decisions =
                        unchecked.input(changed(1, from, handed_to(8), TransitionCause::Hold));
                    decisions.iter().any(|decision| {
                        matches!(decision, EventBody::TaskDepChanged(change)
                            if change.cause == DepCause::Cycle)
                    })
                };

                let refusal = refusal_of_dep(&mut board(), dep);

                let why = match (is_circle, is_lost) {
                    (true, _) => Some(REPLACED),
                    (false, true) => Some(LOST),
                    (false, false) => None,
                };
                let told = why.map(|why| format!("option A, row r1: the dep \"{name}\" {why}"));
                assert_eq!(refusal, told, "seed {seed}, redesign {is_redesign}");
                *seen.entry(why).or_insert(0) += 1;
            }
        }
    }
    assert!(
        seen.len() == 3 && seen.values().all(|count| *count > 50),
        "{seen:?}"
    );
}

/// A question that came up in T-1 replaces nothing, so a row can wait for T-1.
#[test]
fn a_row_can_wait_for_a_task_that_is_open_or_done_and_for_no_dropped_one() {
    let refusal_of = |prepare: fn(&mut Sim)| {
        let mut sim = asked();
        prepare(&mut sim);
        let entry = with(
            good_entry(),
            "/options/0/rows/0/deps",
            json!(["T-1", "T-1"]),
        );
        let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry));
        refused(&decisions).map(str::to_owned)
    };

    let open = |sim: &mut Sim| drop(sim.input(needing(1, "D-9")));
    assert_eq!(refusal_of(open), None);
    let finish = |sim: &mut Sim| {
        let at = sim.start_row(without_area(1));
        sim.input(result(
            at,
            worker_payload(&json!({"outcome": "finish"})),
            None,
        ));
        assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    };
    assert_eq!(refusal_of(finish), None);
    let dropped = |sim: &mut Sim| {
        sim.input(needing(1, "D-9"));
        sim.input(EventBody::TaskDropRequested(TaskDropRequested {
            task_id: TaskId(1),
            reason: "not needed".into(),
        }));
        assert!(matches!(sim.task_state(1), TaskState::Dropped { .. }));
    };
    assert_eq!(
        refusal_of(dropped).as_deref(),
        Some(
            "option A, row r1: the dep \"T-1\" has ended without its work, and no other task does it"
        )
    );
    // T-1 did the work of option A of D-9, and option B replaced that.
    let undone = |sim: &mut Sim| {
        does_the_work_of_an_old_option(sim, 1);
        assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    };
    assert_eq!(
        refusal_of(undone).as_deref(),
        Some(
            "option A, row r1: the dep \"T-1\" worked for an option that another one replaced, and \
             no task does its work now"
        )
    );
    // T-2 did, and T-1 had left its work to T-2.
    let left_to_it = |sim: &mut Sim| {
        sim.start_row(without_area(1));
        does_the_work_of_an_old_option(sim, 2);
        let reason = DropReason::DuplicateOf { task_id: TaskId(2) };
        let to = TaskState::Dropped { reason };
        sim.input(changed(1, TaskState::Running, to, TransitionCause::Hold));
    };
    assert_eq!(
        refusal_of(left_to_it).as_deref(),
        Some(
            "option A, row r1: the dep \"T-1\" left its work to a task of an option that another \
             one replaced, and no task does it now"
        )
    );
}

/// T-`n` is done for the default A of D-9, and option B, which has no rows, replaced that.
fn does_the_work_of_an_old_option(sim: &mut Sim, n: u64) {
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        subject: None,
        ..question("D-9")
    }));
    let options = [option("A", "easy"), option("B", "easy")];
    sim.input(drafted("D-9", 1, &options));
    sim.input(defaulted("D-9", 1, "A"));
    let of_a = TaskCreated {
        rulings: vec![RulingRef {
            decision_id: "D-9".into(),
            ruling_no: 1,
        }],
        ..without_area(n)
    };
    let at = sim.start_row(of_a);
    let payload = worker_payload(&json!({"outcome": "finish"}));
    sim.input(result(at, payload, None));
    sim.input(answered("D-9", 1, "B", Person::User));
}

/// F2-J19 and F2-J78. A mark took the default A back, so only the user can answer,
/// and until a ruling can be replaced only with A, in the newest draft.
#[test]
fn a_new_draft_that_leaves_out_an_option_to_keep_is_refused() {
    let entry = |ids: &[&str]| {
        let options: Vec<Value> = ids.iter().map(|id| full_option(id, "easy", &[])).collect();
        of_entry(&entry_of(&options))
    };
    let first = [
        full_option("A", "easy", &[]),
        full_option("B", "fundamental", &[]),
    ];
    let mut sim = asked();
    draft(&mut sim, "D-1", 1, &of_entry(&entry_of(&first)));
    let mark = marked("D-1", "it sets the direction", Person::Driver);
    sim.input(EventBody::DecisionMarkedFundamental(mark));
    sim.input(redraft("D-1"));
    assert_eq!(d(&sim, "D-1").in_force(), None);

    let decisions = draft(&mut sim, "D-1", 2, &entry(&["C", "D"]));

    assert_eq!(
        refused(&decisions),
        Some(
            "there is no option \"A\", which a new draft has to keep under this `id`; \
             there is no option \"B\", which a new draft has to keep under this `id`"
        )
    );
    let decisions = draft(&mut sim, "D-1", 2, &entry(&["C", "B", "A"]));
    assert_eq!(refused(&decisions), None);

    sim.input(answered("D-1", 2, "A", Person::User));

    let ruling = d(&sim, "D-1").in_force().expect("a ruling");
    assert_eq!((ruling.ruling_no, &ruling.option_id), (1, &"A".into()));
}

/// D-1 with a draft whose option A has `rows_on_chains`. Its judge disagreed, so an
/// answer decides.
fn at_the_caps(chain: u64) -> Sim {
    let mut sim = asked();
    let rows = rows_on_chains(&mut sim, chain);
    let options = [
        full_option("A", "moderate", &rows),
        full_option("B", "easy", &[]),
    ];
    let decisions = draft(&mut sim, "D-1", 1, &of_entry(&entry_of(&options)));
    assert_eq!(refused(&decisions), None);
    judge_draft(&mut sim, "D-1", 1, &verdict("disagree", "moderate"));
    sim
}

/// F2-J72: 20 rows with 10 deps each, and a chain of 49 for each dep, make 9,800
/// moves. That leaves room for the rest of the pass, and one more link does not.
#[test]
fn the_largest_option_settles_on_chains_of_49_tasks_that_handed_their_work_on() {
    let mut sim = at_the_caps(49);

    let decisions =
        step_with_defaults(&mut sim.state, &answered("D-1", 1, "A", Person::User)).unwrap();

    let count = |name| names(&decisions).iter().filter(|n| **n == name).count();
    assert_eq!(count("task.created"), 20);
    assert_eq!(count("task.dep_changed"), 9_800);
    let ends: Vec<TaskId> = (1..=10).map(|n| TaskId(n * 50)).collect();
    for row in 501..=520 {
        let deps = &sim.state.tasks[&TaskId(row)].deps;
        assert!(deps.keys().eq(&ends), "T-{row}");
    }
}

/// The same with longer chains: the answer is refused, and nothing else. The user can
/// choose an option with less in it, and the board goes on. `gate.rs` has the same
/// of a default.
#[test]
fn longer_chains_refuse_the_answer_and_leave_the_rest_of_the_board_as_it_is() {
    let mut sim = at_the_caps(50);
    let answer = answered("D-1", 1, "A", Person::User);
    let refused = step_with_defaults(&mut sim.state.clone(), &answer);
    assert_eq!(refused.unwrap_err().firing, "task.dep_changed");

    sim.wait(Span::hours(1));
    assert_eq!(d(&sim, "D-1").state, DecisionState::Open);
    let row = sim.start_row(without_area(511));
    assert_eq!(sim.attempt_state(row), state::AttemptState::Running);
    sim.input(answered("D-1", 1, "B", Person::User));

    let ruling = d(&sim, "D-1").in_force().expect("a ruling");
    assert_eq!(ruling.carried_by, Some(CarriedBy::WorkOnly));
}

/// Refusal 11 of §11 and F2-J10: what needed D-1 needs D-2, and D-2 gets both
/// fields.
#[test]
fn a_duplicate_closes_in_favour_of_the_other_in_the_pass_of_the_result() {
    let mut sim = asked();
    sim.input(raised("D-2"));
    draft(&mut sim, "D-2", 1, &good());
    sim.input(needing(1, "D-1"));
    sim.input(EventBody::DecisionMarkedFundamental(marked(
        "D-1",
        "it sets the direction",
        Person::User,
    )));
    let at = start_drafter(&mut sim, "D-1", 1);

    let decisions = sim.input(drafter_result(at, &duplicate_of("D-2")));

    assert_eq!(
        decisions[..4],
        [
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::DecisionDrafter,
            }),
            superseded("D-1", "D-2"),
            released(at, ReleaseCause::Ended),
            job_finished(J, JobOutcome::Succeeded),
        ]
    );
    let by = "D-2".into();
    let no_option = Some(NoOption::Closed(ClosedAs::Superseded { by }));
    assert_eq!(d(&sim, "D-1").state, DecisionState::Answered { no_option });
    assert_eq!(sim.state.tasks[&TaskId(1)].needs, ["D-2".into()]);
    let other = d(&sim, "D-2");
    assert_eq!(
        other.fundamental,
        Some(Mark {
            by: MarkedBy::User,
            reason: "it sets the direction".into(),
        })
    );
    assert_eq!(other.state, DecisionState::Open);
    assert_eq!(other.in_force(), None);
}

/// Two drafters that each name the other's decision close one, and never both.
#[test]
fn no_ring_of_duplicates_can_form() {
    let mut sim = asked();
    sim.input(raised("D-2"));
    sim.input(needing(1, "D-1"));
    draft(&mut sim, "D-1", 1, &duplicate_of("D-2"));

    let decisions = draft(&mut sim, "D-2", 1, &duplicate_of("D-1"));

    assert_eq!(
        refused(&decisions),
        Some("`duplicate_of` names D-1, which is closed with no answer")
    );
    assert!(!d(&sim, "D-2").is_closed());
    let decisions = draft(&mut sim, "D-2", 1, &good());
    assert_eq!(refused(&decisions), None);
    assert_eq!(sim.state.tasks[&TaskId(1)].needs, ["D-2".into()]);
}

/// F2-J19: an answer of the user settles a user's decision, one of the driver
/// does not, and either settles one that is not the user's.
#[test]
fn an_answer_of_the_driver_settles_no_decision_of_the_user() {
    let refusal_of = |by: Person, is_the_users: bool| {
        let mut sim = asked();
        sim.input(raised("D-2"));
        draft(&mut sim, "D-2", 1, &good());
        sim.input(answered("D-2", 1, "A", by));
        if is_the_users {
            let mark = marked("D-1", "it costs money", Person::Driver);
            sim.input(EventBody::DecisionMarkedIrreversible(mark));
        }
        let decisions = draft(&mut sim, "D-1", 1, &duplicate_of("D-2"));
        assert_eq!(d(&sim, "D-1").is_closed(), refused(&decisions).is_none());
        refused(&decisions).map(str::to_owned)
    };

    assert_eq!(refusal_of(Person::User, true), None);
    assert_eq!(refusal_of(Person::User, false), None);
    assert_eq!(refusal_of(Person::Driver, false), None);
    assert_eq!(
        refusal_of(Person::Driver, true).as_deref(),
        Some("`duplicate_of` names D-2, which the driver answered, and D-1 is the user's")
    );
}

/// F2-J75: nobody waits for a draft of a closed decision, so it changes nothing,
/// and no run writes a bad one again.
#[test]
fn the_result_of_a_closed_decision_ends_its_job_and_changes_nothing() {
    let bad = json!({"entry": {"question": ""}, "duplicate_of": "D-1"});
    for payload in [good(), duplicate_of("D-2"), bad] {
        let mut sim = asked();
        sim.input(raised("D-2"));
        let at = start_drafter(&mut sim, "D-1", 1);
        sim.input(withdrawn("D-1"));
        let before = sim.state.decisions.clone();

        let decisions = sim.input(drafter_result(at, &payload));

        assert_eq!(told(&decisions), Vec::<&EventBody>::new());
        assert!(decisions.contains(&job_finished(J, JobOutcome::Succeeded)));
        assert_eq!(sim.state.decisions, before);
        assert_eq!(sim.state.judgments.len(), 0);
    }
}

/// F2-J29: a draft that was on its way when the next one was ordered counts for
/// the two fields, and is never the newest.
#[test]
fn an_older_draft_that_comes_late_is_posted_under_its_own_number() {
    let mut sim = asked();
    let first = start_drafter(&mut sim, "D-1", 1);
    sim.input(redraft("D-1"));
    let options = [
        full_option("X", "easy", &[]),
        full_option("B", "fundamental", &[]),
    ];
    draft(&mut sim, "D-1", 2, &of_entry(&entry_of(&options)));
    assert_eq!(d(&sim, "D-1").whose(), Whose::Driver);
    let paid = with(good_entry(), "/options/1/irreversible_class", json!("paid"));
    // It was written before draft 2, and cannot know that B is one to keep.
    let paid = with(paid, "/options/1/id", json!("C"));

    let decisions = sim.input(drafter_result(first, &of_entry(&paid)));

    assert_eq!(refused(&decisions), None);
    let decision = d(&sim, "D-1");
    assert_eq!(decision.drafts.keys().collect::<Vec<_>>(), [&1, &2]);
    assert_eq!(
        decision.irreversible,
        Some(drafter_mark(1, "B is moderate"))
    );
    assert_eq!(decision.whose(), Whose::User);
}

/// F2-J75: a late draft that is bad is refused, and its job ends there. A late
/// `duplicate_of` closes nothing, because somebody ordered an entry.
#[test]
fn an_older_draft_that_is_bad_is_refused_and_not_written_again() {
    for (payload, reason) in [
        (
            json!({}),
            "the result has neither `entry` nor `duplicate_of`",
        ),
        (
            duplicate_of("D-2"),
            "`duplicate_of` is only for the first draft of a decision",
        ),
    ] {
        let mut sim = asked();
        sim.input(raised("D-2"));
        let first = start_drafter(&mut sim, "D-1", 1);
        sim.input(redraft("D-1"));
        let before = sim.state.decisions.clone();

        let decisions = sim.input(drafter_result(first, &payload));

        assert_eq!(
            decisions[..4],
            [
                EventBody::ResultRefused(ResultRefused {
                    at: first,
                    refusal: ResultRefusal::Schema,
                    reason: reason.to_owned(),
                }),
                classified(first, Cause::Cancelled, AttestedBy::Core, false),
                released(first, ReleaseCause::Dead),
                job_finished(J, JobOutcome::Cancelled),
            ]
        );
        assert!(!names(&decisions).contains(&"attempt.created"));
        assert_eq!(sim.state.decisions, before);
    }
}

/// A draft number that has its draft takes no other one.
#[test]
fn a_draft_that_is_in_stays_as_it_is() {
    let mut sim = asked();
    let at = start_drafter(&mut sim, "D-1", 1);
    sim.input(drafted(
        "D-1",
        1,
        &[option("X", "easy"), option("Y", "easy")],
    ));
    let before = sim.state.decisions.clone();

    let decisions = sim.input(drafter_result(at, &good()));

    assert_eq!(told(&decisions), Vec::<&EventBody>::new());
    assert!(decisions.contains(&job_finished(J, JobOutcome::Succeeded)));
    assert_eq!(sim.state.decisions, before);
}

#[test]
fn the_same_result_twice_posts_one_draft() {
    for payload in [good(), duplicate_of("D-2")] {
        let mut sim = asked();
        sim.input(raised("D-2"));
        let at = start_drafter(&mut sim, "D-1", 1);
        sim.input(drafter_result(at, &payload));
        let (decided, judgments) = (sim.state.decisions.clone(), sim.state.judgments.clone());

        let again = sim.input(drafter_result(at, &payload));

        assert_eq!(told(&again), Vec::<&EventBody>::new());
        assert!(!names(&again).contains(&"result.applied"));
        assert_eq!(sim.state.decisions, decided);
        assert_eq!(sim.state.judgments, judgments);
    }
}

/// A refusal, a good draft, a duplicate and a late bad draft decide the same when
/// the log is replayed. The questions have no result that asked them, so another
/// version of the rules left them in this log.
#[test]
fn a_replay_decides_the_same_about_each_draft() {
    let mut sim = ready();
    let before = sim.log.len();
    for id in ["D-1", "D-2"] {
        sim.input(raised(id));
    }
    sim.log
        .retain(|event| event.seq <= before as u64 || event.body.type_name() == "decision.raised");
    for (event, seq) in sim.log.iter_mut().zip(1..) {
        event.seq = seq;
    }
    let EventBody::CoreBooted(booted) = &mut sim.log[0].body else {
        panic!("a log starts with a boot");
    };
    booted.rules_version = RULES_VERSION + 1;
    sim.state = State::default();
    for event in &sim.log {
        sim.state.apply(event);
    }
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));

    draft(&mut sim, "D-1", 1, &of_entry(&json!({})));
    let open = with(good_entry(), "/options/0/reversibility", json!("moderate"));
    draft(&mut sim, "D-1", 1, &of_entry(&open));
    let late = start_drafter(&mut sim, "D-2", 1);
    sim.input(redraft("D-1"));
    draft(&mut sim, "D-1", 2, &duplicate_of("D-2"));
    sim.input(drafter_result(late, &duplicate_of("D-1")));

    assert_eq!(d(&sim, "D-1").drafts.len(), 1);
    assert_eq!(d(&sim, "D-2").superseded_by(), Some(&"D-1".into()));
    let replayed = replay(&sim.log);
    assert_eq!(replayed.outcome, Outcome::Passed);
    assert_eq!(replayed.state, sim.state);
}
