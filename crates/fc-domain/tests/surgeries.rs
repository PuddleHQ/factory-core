//! The record of a surgery on the running factory, and the bug that it files
//! (flow 8 §7.1, F8-J9).

mod common;
use common::deaths::{death_verdict, reach_the_cap, start_investigator};
use common::decisions::*;
use common::drafts::*;
use common::replaced::{answer_b, copies, default_a, finish, goes_on_with};
use common::*;
use fc_domain::decision::{DecisionSubject, Person};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::Refused;
use fc_domain::surgery::{Closed, Surgery};
use fc_domain::*;
use serde_json::{Value, json};

const FAULT: &str = "nothing is launched\nsince noon";
const TRIED: &str = "core effect retry";

/// `core surgery open`, with the ids that the store gives it.
fn opened(sim: &Sim, same_as: Option<u64>) -> SurgeryOpened {
    let same_as = same_as.map(TaskId);
    SurgeryOpened {
        surgery_id: sim.state.next_surgery_id(),
        reason: FAULT.into(),
        tried: TRIED.into(),
        same_as,
        bug_task: same_as.unwrap_or_else(|| sim.state.next_task_id()),
        repo: REPO.into(),
        crash_loop: None,
        other_crash_loops: vec![],
        mode: SurgeryMode::Commands,
        repair: None,
    }
}

fn open(sim: &mut Sim, same_as: Option<u64>) -> Vec<EventBody> {
    let opened = opened(sim, same_as);
    sim.input(EventBody::SurgeryOpened(opened))
}

fn closed(n: u64, detail: &str) -> EventBody {
    EventBody::SurgeryClosed(SurgeryClosed {
        surgery_id: SurgeryId(n),
        outcome: SurgeryOutcome::Failed,
        detail: detail.into(),
    })
}

fn refusal(sim: &Sim, command: &EventBody) -> String {
    let Err(Refused(why)) = sim.state.admit(command) else {
        return "admitted".into();
    };
    why
}

fn bug(n: u64, surgery: u64) -> EventBody {
    bug_after(n, surgery, "")
}

fn bug_after(n: u64, surgery: u64, before: &str) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(n),
        repo: REPO.into(),
        title: format!("The factory needed surgery S-{surgery}: nothing is launched"),
        text: format!(
            "The factory did not get over this fault by itself, and the surgery S-{surgery} was \
             opened for it. Find the cause in this repository and fix it, so that the fault needs \
             no surgery again.{before} The lines that start with `| ` quote who opened it.\n\n\
             The fault:\n\n| nothing is launched\n| since noon\n\nWhat was tried before the \
             surgery:\n\n| core effect retry"
        ),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint::default(),
        required_tags: Tags::new(),
        deps: vec![],
        needs: vec![],
        source: TaskSource::Surgery {
            surgery_id: SurgeryId(surgery),
        },
        fix_of: None,
        rulings: vec![],
        covers: vec![],
        fault_of: None,
    })
}

#[test]
fn a_surgery_files_its_bug_in_the_same_pass_and_the_bug_is_launched_as_any_task() {
    let mut sim = Sim::ready();

    let decisions = open(&mut sim, None);

    assert_eq!(decisions[0], bug(1, 1));
    let is_bug = |e: &&EventBody| matches!(e, EventBody::TaskCreated(_));
    assert_eq!(decisions.iter().filter(is_bug).count(), 1);
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(sim.input(ack_nothing()), []);
    // The next surgery has numbers of its own.
    assert_eq!(open(&mut sim, None)[0], bug(2, 2));
}

/// An input that changes nothing.
fn ack_nothing() -> EventBody {
    EventBody::HostCmdAcked(HostCmdAcked {
        host_id: "h1".into(),
        cmd_seq: 1,
        kill_of: None,
    })
}

#[test]
fn a_long_reason_is_cut_in_the_title_of_the_bug_and_whole_in_its_text() {
    let mut sim = Sim::ready();
    let reason = "é".repeat(200);
    let mut opened = opened(&sim, None);
    opened.reason = format!("\n {reason}");

    sim.input(EventBody::SurgeryOpened(opened));

    let task = &sim.state.tasks[&TaskId(1)];
    let title = format!("The factory needed surgery S-1: {}", "é".repeat(80));
    assert_eq!(task.title, title);
    assert!(task.text.contains(&reason));
}

#[test]
fn a_second_surgery_for_the_same_fault_is_evidence_on_the_first_bug() {
    let mut sim = Sim::ready();
    open(&mut sim, None);

    let decisions = open(&mut sim, Some(1));

    let from = EvidenceFrom::Surgery {
        surgery_id: SurgeryId(2),
    };
    let added = EventBody::TaskEvidenceAdded(TaskEvidenceAdded {
        task_id: TaskId(1),
        from,
        evidence: vec![FAULT.into(), TRIED.into()],
    });
    assert_eq!(decisions, [added]);
    assert_eq!(sim.state.tasks[&TaskId(1)].evidence, [from]);
    assert_eq!(sim.state.tasks.len(), 1);
    assert_eq!(sim.state.next_task_id(), TaskId(2));
    let task = &sim.state.tasks[&TaskId(1)];
    let known = sim.state.surgeries_for(task);
    let known: Vec<_> = known.map(|s| (s.surgery_id.0, s.is_same_fault)).collect();
    assert_eq!(known, [(1, false), (2, true)]);
}

#[test]
fn a_surgery_is_open_until_it_is_closed_once() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let opened_at = sim.state.now;
    assert_eq!(refusal(&sim, &closed(1, "")), "admitted");
    assert_eq!(refusal(&sim, &closed(2, "")), "S-2 is not a surgery");

    assert_eq!(sim.input(closed(1, "it is back")), []);

    assert_eq!(
        sim.state.surgeries[&SurgeryId(1)],
        Surgery {
            surgery_id: SurgeryId(1),
            opened_at,
            reason: FAULT.into(),
            tried: TRIED.into(),
            repair: None,
            bug_task: TaskId(1),
            repo: REPO.into(),
            is_same_fault: false,
            added_after: None,
            is_filed_again: false,
            closed: Some(Closed {
                at: sim.state.now,
                outcome: SurgeryOutcome::Failed,
                detail: "it is back".into(),
            }),
        }
    );
    assert_eq!(refusal(&sim, &closed(1, "")), "S-1 is closed already");
}

#[test]
fn evidence_goes_only_to_the_open_bug_of_a_surgery() {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(task(1, Priority::P2)));
    open(&mut sim, None);
    let verdict = |sim: &Sim, same_as| {
        let command = EventBody::SurgeryOpened(opened(sim, same_as));
        refusal(sim, &command)
    };
    let own = "Leave out --same-as, and the surgery gets a bug of its own";

    assert_eq!(verdict(&sim, None), "admitted");
    assert_eq!(verdict(&sim, Some(2)), "admitted");
    assert_eq!(
        verdict(&sim, Some(1)),
        format!("T-1 did not come from a surgery. {own}")
    );
    assert_eq!(verdict(&sim, Some(9)), format!("T-9 is not a task. {own}"));

    // It ends while it has no run.
    let at = sim.current(2);
    sim.start(at);
    for _ in 0..2 {
        sim.input(death(sim.current(2), Cause::InvalidResult));
        let at = sim.current(2);
        sim.start(at);
    }
    sim.input(death(sim.current(2), Cause::InvalidResult));
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "known".into(),
    }));
    assert_eq!(
        verdict(&sim, Some(2)),
        format!("T-2 has ended, so nobody would read this. {own}")
    );
}

#[test]
fn a_surgery_needs_an_enrolled_repository_for_its_bug() {
    let sim = Sim::ready();
    let mut elsewhere = opened(&sim, None);
    elsewhere.repo = "acme/other".into();
    assert_eq!(
        refusal(&sim, &EventBody::SurgeryOpened(elsewhere)),
        "acme/other is not an enrolled repo"
    );
}

/// The shapes that a log of this version holds. A later version that adds a field
/// has to read them as they are: change no line of this test for that.
#[test]
fn the_stored_shapes_of_a_surgery_are_read_for_ever() {
    let stored = [
        json!({"type": "surgery.opened", "version": 1, "payload": {
            "surgery_id": "S-1", "reason": "r", "tried": "t", "bug_task": "T-4",
            "repo": "acme/widgets",
        }}),
        json!({"type": "surgery.opened", "version": 1, "payload": {
            "surgery_id": "S-2", "reason": "r", "tried": "t", "same_as": "T-4",
            "bug_task": "T-4", "repo": "acme/widgets",
        }}),
        json!({"type": "surgery.closed", "version": 1, "payload": {
            "surgery_id": "S-1", "outcome": "resolved", "detail": "",
        }}),
        json!({"type": "task.evidence_added", "version": 1, "payload": {
            "task_id": "T-4", "from": {"kind": "surgery", "surgery_id": "S-2"},
            "evidence": ["r", "t"],
        }}),
    ];
    let read: Vec<EventBody> = stored
        .iter()
        .map(|event| serde_json::from_value(event.clone()).unwrap())
        .collect();

    let written: Vec<Value> = read
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .collect();
    assert_eq!(written, stored);
    let mut sim = Sim::ready();
    for n in 1..=3 {
        sim.input(EventBody::TaskCreated(task(n, Priority::P2)));
    }
    let (first, second, end) = (read[0].clone(), read[1].clone(), read[2].clone());
    let created = sim.input(first);
    assert!(matches!(&created[0], EventBody::TaskCreated(e) if e.task_id == TaskId(4)));
    assert_eq!(sim.input(second), [read[3].clone()]);
    sim.input(end);
    let state = &sim.state.surgeries;
    assert!(state[&SurgeryId(1)].closed.is_some() && state[&SurgeryId(2)].closed.is_none());
}

/// Another rule of the same pass can create a task before the bug is there.
#[test]
fn the_number_of_the_bug_is_taken_as_soon_as_the_surgery_is_open() {
    let mut sim = Sim::ready();
    let mut state = sim.state.clone();
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Driver,
        idem_key: None,
        body: EventBody::SurgeryOpened(opened(&sim, None)),
    });

    assert!(state.tasks.is_empty());
    assert_eq!(state.next_task_id(), TaskId(2));
    open(&mut sim, None);
    assert_eq!(sim.state.next_task_id(), TaskId(2));
}

fn added(task: u64, surgery: u64) -> EventBody {
    EventBody::TaskEvidenceAdded(TaskEvidenceAdded {
        task_id: TaskId(task),
        from: EvidenceFrom::Surgery {
            surgery_id: SurgeryId(surgery),
        },
        evidence: vec![FAULT.into(), TRIED.into()],
    })
}

fn merge(sim: &mut Sim) -> Vec<EventBody> {
    sim.input(observed(PrObserved {
        state: PrState::Merged,
        merge_commit_sha: Some("m7".into()),
        ..observation(HEAD, STOPPED)
    }))
}

fn of_surgeries(decisions: Vec<EventBody>) -> Vec<EventBody> {
    let is_one = |e: &EventBody| {
        matches!(
            e,
            EventBody::TaskCreated(_) | EventBody::TaskEvidenceAdded(_)
        )
    };
    decisions.into_iter().filter(is_one).collect()
}

/// The task of each surgery that has its fault.
fn bugs(sim: &Sim) -> Vec<u64> {
    let surgeries = sim.state.surgeries.values();
    surgeries.map(|s| s.bug_task.0).collect()
}

/// The run of the bug T-1 is over, and its pull request 7 waits. No later run reads
/// what a person adds now.
#[test]
fn surgeries_that_no_run_of_the_named_bug_read_get_one_bug_when_it_ends() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let run = sim.current(1);
    sim.start(run);
    sim.input(finish_with_branch(run, HEAD));
    sim.input(pr_opened(7, HEAD));
    open(&mut sim, Some(1));
    open(&mut sim, Some(1));
    assert_eq!(bugs(&sim), [1, 1, 1]);

    let ended = of_surgeries(merge(&mut sim));

    let before = " T-1 was about the same fault. It ended before a run of it could read of this \
                  surgery, so look at what it did first.";
    assert_eq!(ended, [bug_after(2, 2, before), added(2, 3)]);
    assert_eq!(bugs(&sim), [1, 2, 2]);

    // Somebody drops the new bug, and that drops both.
    sim.input(death(sim.current(2), Cause::Network));
    let dropped = sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "known".into(),
    }));
    assert!(sim.task_state(2).is_terminal());
    assert_eq!(of_surgeries(dropped), []);
    assert_eq!(fold(&sim.log), sim.state);
}

/// `finish` of a run that pushed nothing.
fn finish_with(at: AttemptRef) -> EventBody {
    result(at, worker_payload(&json!({"outcome": "finish"})), None)
}

#[test]
fn a_surgery_that_a_later_run_of_the_named_bug_read_gets_no_other_bug() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let first = sim.current(1);
    sim.start(first);
    open(&mut sim, Some(1));

    // The next run reads it, and dies too.
    sim.input(death(first, Cause::InvalidResult));
    let second = sim.current(1);
    sim.start(second);
    sim.input(death(second, Cause::InvalidResult));
    let third = sim.current(1);
    sim.start(third);
    let ended = sim.input(finish_with(third));

    assert_eq!(of_surgeries(ended), []);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(bugs(&sim), [1, 1]);
}

/// The attempt after the evidence never started, so it read nothing.
#[test]
fn an_attempt_that_never_started_read_no_surgery() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let first = sim.current(1);
    sim.start(first);
    open(&mut sim, Some(1));
    sim.input(death(first, Cause::InvalidResult));
    let second = sim.current(1);
    assert_ne!(second, first);
    sim.input(death(second, Cause::Network));
    assert!(matches!(sim.task_state(1), TaskState::Queued { .. }));

    let dropped = sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "known".into(),
    }));

    assert!(matches!(&of_surgeries(dropped)[..],
        [EventBody::TaskCreated(e)] if e.task_id == TaskId(2)));
    assert_eq!(bugs(&sim), [1, 2]);
}

/// T-2 takes over the text of T-1, and reads every surgery of T-1.
#[test]
fn the_row_that_goes_on_with_a_bug_takes_over_its_surgeries() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let run = sim.current(1);
    sim.start(run);
    open(&mut sim, Some(1));
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    let ended = sim.input(result(run, asking(&asks, &[asked("q1")]), None));

    let goes_on = TaskId(2);
    let done = TaskState::Done {
        finished_by: Some(goes_on),
    };
    assert_eq!(sim.task_state(1), done);
    assert_eq!(of_surgeries(ended).len(), 1);
    assert_eq!(bugs(&sim), [1, 1]);
    let verdict = |same_as| {
        let command = EventBody::SurgeryOpened(opened(&sim, Some(same_as)));
        refusal(&sim, &command)
    };
    assert_eq!(verdict(2), "admitted");
    assert_eq!(
        verdict(1),
        "T-1 has ended, and T-2 goes on with it: write --same-as T-2. Leave out --same-as, and the \
         surgery gets a bug of its own"
    );

    // Nobody answers, and T-2 ends without a run.
    let dropped = sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: goes_on,
        reason: "known".into(),
    }));
    assert_eq!(of_surgeries(dropped).len(), 1);
    assert_eq!(bugs(&sim), [1, 3]);
}

/// T-2 went on with the bug T-1 under option A of D-1. Option B replaces A, and the copy T-4 of
/// T-2 is about the same fault.
#[test]
fn the_copy_of_a_bug_goes_on_with_it() {
    let mut sim = Sim::ready();
    default_a(&mut sim, "D-1", &[], &json!({}), &[]);
    open(&mut sim, None);
    assert_eq!(goes_on_with(&mut sim, 1, "D-1"), 2);
    finish(&mut sim, 2);
    assert_eq!(copies(&answer_b(&mut sim, "D-1")), [(4, 2)]);

    let verdict = |same_as| {
        let command = EventBody::SurgeryOpened(opened(&sim, Some(same_as)));
        refusal(&sim, &command)
    };
    assert_eq!(verdict(4), "admitted");
    assert_eq!(
        verdict(2),
        "T-2 has ended, and T-4 goes on with it: write --same-as T-4. Leave out --same-as, and the \
         surgery gets a bug of its own"
    );
}

/// T-1 handed over to T-2, and each of them got a surgery that no run read. The fault
/// is one, and so is the new bug.
#[test]
fn surgeries_on_a_bug_and_on_the_row_that_took_it_over_get_one_bug() {
    let mut sim = Sim::ready();
    open(&mut sim, None);
    let run = sim.current(1);
    sim.start(run);
    open(&mut sim, Some(1));
    let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
    sim.input(result(run, asking(&asks, &[asked("q1")]), None));
    open(&mut sim, Some(2));
    // One for another bug is not taken along.
    open(&mut sim, None);
    assert_eq!(bugs(&sim), [1, 1, 2, 3]);

    let dropped = sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "known".into(),
    }));

    let before = " T-1 was about the same fault. It ended before a run of it could read of this \
                  surgery, so look at what it did first. Its work went to T-2. Look at that too, \
                  and do nothing twice.";
    assert_eq!(
        of_surgeries(dropped),
        [bug_after(4, 2, before), added(4, 3)]
    );
    assert_eq!(bugs(&sim), [1, 4, 4, 3]);
    sim.assert_replays();
}

/// One pass ends both bugs, and no run read the surgery that was added to each.
#[test]
fn surgeries_on_two_bugs_get_one_bug_each() {
    let mut sim = Sim::ready();
    for same_as in [None, None, Some(1), Some(2)] {
        open(&mut sim, same_as);
    }
    // A row with a live run cannot be dropped.
    for bug in [1, 2] {
        sim.input(death(sim.current(bug), Cause::Network));
    }

    for bug in [1, 2] {
        sim.state.apply(&Event {
            seq: sim.state.last_seq + 1,
            recorded_at: sim.state.now,
            actor: Actor::Driver,
            idem_key: None,
            body: EventBody::TaskDropRequested(TaskDropRequested {
                task_id: TaskId(bug),
                reason: "known".into(),
            }),
        });
    }
    let ended = sim.tick();

    let before = |bug: u64| {
        format!(
            " T-{bug} was about the same fault. It ended before a run of it could read of this \
             surgery, so look at what it did first."
        )
    };
    let new = [bug_after(3, 3, &before(1)), bug_after(4, 4, &before(2))];
    assert_eq!(of_surgeries(ended), new);
    assert_eq!(bugs(&sim), [1, 2, 3, 4]);
}

/// The rows of an option go on with a bug under a text of their own, so their runs read
/// no surgery of it. The new bug and the refusal name them.
#[test]
fn a_bug_that_a_redesign_replaced_names_the_rows_that_have_its_work() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.defaults_apply = false;
    open(&mut sim, None);
    let job = sim.current(1).job_id.0;
    reach_the_cap(&mut sim, 1);
    let at = start_investigator(&mut sim);
    let verdict = death_verdict(&sim, job, 2);
    sim.input(result(at, verdict, None));
    open(&mut sim, Some(1));
    let rows = [row_of("r1", &[]), row_of("r2", &["r1"])];
    let b = full_option("B", "easy", &[row_of("b1", &[])]);
    let entry = json!({"entry": entry_of(&[full_option("A", "easy", &rows), b])});
    draft(&mut sim, "D-1", 1, &entry);

    let replaced = sim.input(answered("D-1", 1, "A", Person::Driver));

    let before = " T-1 was about the same fault. It ended before a run of it could read of this \
                  surgery, so look at what it did first. Its work went to T-2, T-3. Look at that \
                  too, and do nothing twice.";
    assert_eq!(
        of_surgeries(replaced).last(),
        Some(&bug_after(4, 2, before))
    );
    let row = |n| &sim.state.tasks[&TaskId(n)];
    let read = [1, 2, 3, 4].map(|n| sim.state.surgeries_for(row(n)).count());
    assert_eq!(read, [1, 0, 0, 1], "T-4 has S-2 now");
    let began = [1, 2, 3, 4].map(|n| sim.state.began_with_a_surgery(row(n)));
    assert_eq!(began, [true; 4]);
    let command = EventBody::SurgeryOpened(opened(&sim, Some(1)));
    assert_eq!(
        refusal(&sim, &command),
        "T-1 has ended, and its work went to T-2, T-3, which would not read this. Leave out \
         --same-as, and the surgery gets a bug of its own"
    );
    sim.assert_replays();
}

/// No text of a person can pass for a line of the core's, whatever ends its lines.
#[test]
fn the_bug_quotes_each_line_and_leaves_out_what_no_reader_shows() {
    let mut sim = Sim::ready();
    let mut opened = opened(&sim, None);
    opened.reason = "a\u{1b}[31m\rb\u{2028}c\u{85}d\0\te".into();
    opened.tried = "x\r\ny\n".into();

    sim.input(EventBody::SurgeryOpened(opened));

    let bug = &sim.state.tasks[&TaskId(1)];
    assert_eq!(bug.title, "The factory needed surgery S-1: a[31m");
    let quoted = "The fault:\n\n| a[31m\n| b\n| c\n| d\te\n\nWhat was tried before the \
                  surgery:\n\n| x\n| y";
    assert!(bug.text.ends_with(quoted), "{:?}", bug.text);
}

/// `core surgery open` takes 1,000 characters of a reason and 20,000 bytes of what was
/// tried. The files of a fixer have room for a text as long as this one gets.
#[test]
fn the_text_of_the_longest_bug_stays_short() {
    let mut sim = Sim::ready();
    let mut opened = opened(&sim, None);
    opened.reason = format!("{}x", "🦀\n".repeat(499));
    opened.tried = format!("{}x", "\n".repeat(19_999));

    sim.input(EventBody::SurgeryOpened(opened));

    assert_eq!(sim.state.tasks[&TaskId(1)].text.len(), 63_777);
}

/// The prompt of a row that began with one has a ban that other work does not need.
#[test]
fn a_follow_up_of_the_bug_began_with_the_surgery_and_ordinary_work_did_not() {
    let mut sim = Sim::ready();
    let after = |n, parent| {
        EventBody::TaskCreated(TaskCreated {
            source: TaskSource::FollowUp {
                parent: TaskId(parent),
            },
            ..task(n, Priority::P2)
        })
    };
    sim.input(EventBody::TaskCreated(task(1, Priority::P2)));
    open(&mut sim, None);
    for (n, parent) in [(3, 1), (4, 2), (5, 4)] {
        sim.input(after(n, parent));
    }

    let began = [1, 2, 3, 4, 5].map(|n| {
        let row = &sim.state.tasks[&TaskId(n)];
        sim.state.began_with_a_surgery(row)
    });

    assert_eq!(began, [false, true, false, true, true]);
}

fn with_an_ordinary_task() -> Sim {
    let mut sim = Sim::ready();
    sim.input(EventBody::TaskCreated(task(1, Priority::P2)));
    sim
}

/// An ordinary row can get the work of a surgery, when its bug ends as a duplicate of
/// the row.
#[test]
fn a_row_whose_duplicate_was_the_bug_began_with_the_surgery() {
    let began = |sim: &Sim, n| sim.state.began_with_a_surgery(&sim.state.tasks[&TaskId(n)]);
    let dropped = |sim: &mut Sim, n, reason| {
        let from = sim.task_state(n);
        let to = TaskState::Dropped { reason };
        sim.input(changed(n, from, to, TransitionCause::Hold));
    };
    let duplicate_of = |n| DropReason::DuplicateOf { task_id: TaskId(n) };
    for (reason, expected) in [
        (duplicate_of(1), true),
        (duplicate_of(3), false),
        (DropReason::User, false),
        (DropReason::PrClosed, false),
    ] {
        let mut sim = with_an_ordinary_task();
        open(&mut sim, None);
        sim.input(EventBody::TaskCreated(task(3, Priority::P2)));
        assert!(!began(&sim, 1));
        dropped(&mut sim, 2, reason.clone());
        assert_eq!(began(&sim, 1), expected, "{reason:?}");
    }

    // A log can have a ring of two. The walk ends, and finds no surgery in it.
    let mut sim = with_an_ordinary_task();
    sim.input(EventBody::TaskCreated(task(2, Priority::P2)));
    dropped(&mut sim, 2, duplicate_of(1));
    dropped(&mut sim, 1, duplicate_of(2));
    assert!(!began(&sim, 1));
}

/// The same when a question of the bug closes as a duplicate of the one that a row came
/// from, over any number of steps.
#[test]
fn a_row_of_an_answer_that_the_bug_waited_for_too_began_with_the_surgery() {
    let began = |sim: &Sim, n| sim.state.began_with_a_surgery(&sim.state.tasks[&TaskId(n)]);
    let mut sim = with_an_ordinary_task();
    open(&mut sim, None);
    for (id, about) in [("D-1", 1), ("D-2", 1), ("D-3", 2)] {
        let subject = DecisionSubject::Task {
            task_id: TaskId(about),
        };
        sim.input(EventBody::DecisionRaised(DecisionRaised {
            subject: Some(subject),
            ..question(id)
        }));
    }
    let of_the_option = TaskSource::Decision {
        decision_id: "D-1".into(),
        option_id: "A".into(),
    };
    let of_a_steer = TaskSource::Steer {
        decision_id: "D-1".into(),
    };
    for (n, source) in [(3, of_the_option), (4, of_a_steer)] {
        sim.input(EventBody::TaskCreated(TaskCreated {
            source,
            ..task(n, Priority::P2)
        }));
    }

    sim.input(superseded("D-3", "D-2"));
    let before = [3, 4].map(|n| began(&sim, n));
    sim.input(superseded("D-2", "D-1"));

    assert_eq!(before, [false, false]);
    assert_eq!([3, 4].map(|n| began(&sim, n)), [true, true]);
    assert!(!began(&sim, 1), "it asked, and gets none of the work");
}

fn crash_looped(failed_at: i64) -> EventBody {
    EventBody::CoreCrashLooped(CoreCrashLooped {
        failed_at: Timestamp(failed_at),
        core_version: "0.1.0".into(),
        exit_status: "70".into(),
        journal_tail: "the event store failed".into(),
    })
}

fn unrecorded(failed_at: i64) -> Alert {
    Alert {
        kind: AlertKind::RepairUnrecorded,
        subject: Subject::Core,
        detail: format!(
            "the core of version 0.1.0 ended again and again, the last time with exit status 70, \
             and was given up at {failed_at}. Record how it was repaired: `core surgery open \
             --crash-loop {failed_at} --reason <what was wrong> --tried <what was done>`"
        ),
    }
}

#[test]
fn each_crash_loop_has_an_alert_until_a_surgery_names_it() {
    let mut sim = Sim::ready();
    // The clock went back between the two, and the second is after the boot.
    assert_eq!(
        sim.input(crash_looped(i64::MAX)),
        [EventBody::AlertRaised(unrecorded(i64::MAX))]
    );
    assert_eq!(
        sim.input(crash_looped(5)),
        [EventBody::AlertRaised(unrecorded(5))]
    );
    open(&mut sim, None);
    let of_both = [unrecorded(i64::MAX), unrecorded(5)];
    assert!(of_both.iter().all(|alert| sim.state.alerts.contains(alert)));

    for expected in [vec![unrecorded(5)], vec![]] {
        let repaired = SurgeryOpened {
            crash_loop: Some(Timestamp(5)),
            ..opened(&sim, Some(1))
        };
        let decisions = sim.input(EventBody::SurgeryOpened(repaired));
        let cleared = decisions.into_iter().filter_map(|decision| {
            let EventBody::AlertCleared(alert) = decision else {
                return None;
            };
            Some(alert)
        });
        assert_eq!(cleared.collect::<Vec<_>>(), expected);
    }
    assert!(sim.state.alerts.contains(&unrecorded(i64::MAX)));
    let named = &sim.state.crash_loops[&Timestamp(5)];
    assert_eq!(named.surgery, Some(SurgeryId(2)), "the first that named it");
}

#[test]
fn a_surgery_names_only_a_crash_loop_that_is_recorded() {
    let mut sim = Sim::ready();
    sim.input(crash_looped(5));
    let verdict = |at| {
        let command = SurgeryOpened {
            crash_loop: Some(Timestamp(at)),
            ..opened(&sim, None)
        };
        refusal(&sim, &EventBody::SurgeryOpened(command))
    };
    assert_eq!(verdict(5), "admitted");
    assert_eq!(
        verdict(6),
        "no crash loop of the core is recorded for 6. The alert `repair-unrecorded` in `core \
         status` has the number to give"
    );
}

/// One repair can end several.
#[test]
fn a_surgery_that_names_several_crash_loops_ends_the_alert_of_each() {
    let mut sim = Sim::ready();
    for at in [5, 6, 7, 8] {
        sim.input(crash_looped(at));
    }
    let of = |sim: &Sim, others: &[i64]| {
        EventBody::SurgeryOpened(SurgeryOpened {
            crash_loop: Some(Timestamp(5)),
            other_crash_loops: others.iter().copied().map(Timestamp).collect(),
            ..opened(sim, None)
        })
    };

    let unknown = refusal(&sim, &of(&sim, &[6, 9]));
    let command = of(&sim, &[6, 7]);
    let admitted = refusal(&sim, &command);
    let decisions = sim.input(command);

    let why = "no crash loop of the core is recorded for 9. ";
    assert!(unknown.starts_with(why), "{unknown}");
    assert_eq!(admitted, "admitted");
    let cleared = [5, 6, 7].map(|at| EventBody::AlertCleared(unrecorded(at)));
    let is_cleared = |e: &&EventBody| matches!(e, EventBody::AlertCleared(_));
    let mut found: Vec<&EventBody> = decisions.iter().filter(is_cleared).collect();
    found.sort_by_key(|e| format!("{e:?}"));
    assert_eq!(found, cleared.iter().collect::<Vec<_>>());
    let named = |at| sim.state.crash_loops[&Timestamp(at)].surgery;
    let first = Some(SurgeryId(1));
    assert_eq!([5, 6, 7, 8].map(named), [first, first, first, None]);
}

fn by_hand(sim: &Sim, same_as: Option<u64>) -> SurgeryOpened {
    SurgeryOpened {
        tried: String::new(),
        mode: SurgeryMode::Direct,
        repair: Some(DirectRepair {
            started_at: Timestamp(10),
            ended_at: Timestamp(20),
            steps: vec!["stopped it".into(), "a new disk\n# and more".into()],
            from_version: "aec7608".into(),
            to_version: "7567e34".into(),
            store_change: StoreChange::ProjectionRebuilt,
            dump_ref: "/mnt/of/a/person.dump".into(),
        }),
        ..opened(sim, same_as)
    }
}

const DONE: &str = "1. stopped it\n2. a new disk\n# and more\nversion before: aec7608\n\
    version after: 7567e34\nthe stored state was deleted, and the core made it again from the log";

/// Flow 8 §8. The path of the dump can have the name of a person in it, and no run has
/// to open the dump.
#[test]
fn the_bug_of_a_direct_repair_says_what_was_done_and_not_where_the_dump_is() {
    let mut sim = Sim::ready();
    let command = EventBody::SurgeryOpened(by_hand(&sim, None));
    assert_eq!(refusal(&sim, &command), "admitted");

    sim.input(command);
    let evidence = sim.input(EventBody::SurgeryOpened(by_hand(&sim, Some(1))));

    let text = "The factory did not get over this fault by itself, and the surgery S-1 was opened \
                for it. Find the cause in this repository and fix it, so that the fault needs no \
                surgery again. The lines that start with `| ` quote who opened it.\n\nThe fault:\n\n\
                | nothing is launched\n| since noon\n\nThe core took no commands, so somebody \
                repaired it by hand. What was done:\n\n| 1. stopped it\n| 2. a new disk\n| # and \
                more\n| version before: aec7608\n| version after: 7567e34\n| the stored state was \
                deleted, and the core made it again from the log";
    assert_eq!(sim.state.tasks[&TaskId(1)].text, text);
    let added = EventBody::TaskEvidenceAdded(TaskEvidenceAdded {
        task_id: TaskId(1),
        from: EvidenceFrom::Surgery {
            surgery_id: SurgeryId(2),
        },
        evidence: vec![FAULT.into(), DONE.into()],
    });
    assert_eq!(evidence, [added]);
}

#[test]
fn each_change_of_the_store_has_its_words() {
    let sim = Sim::ready();
    let repair = by_hand(&sim, None).repair.unwrap();
    let last_line = |store_change| {
        let told = DirectRepair {
            store_change,
            ..repair.clone()
        }
        .told();
        told.lines().last().map(str::to_owned)
    };
    assert_eq!(repair.told(), DONE);
    for (change, words) in [
        (StoreChange::None, "nothing was changed in the store"),
        (StoreChange::Restored, "a dump was restored"),
    ] {
        assert_eq!(last_line(change).as_deref(), Some(words));
    }
}

#[test]
fn a_surgery_has_a_repair_when_it_was_done_by_hand_and_only_then() {
    let sim = Sim::ready();
    let without = SurgeryOpened {
        repair: None,
        ..by_hand(&sim, None)
    };
    let with_commands = SurgeryOpened {
        mode: SurgeryMode::Commands,
        ..by_hand(&sim, None)
    };
    for command in [without, with_commands] {
        assert_eq!(
            refusal(&sim, &EventBody::SurgeryOpened(command)),
            "a surgery has a repair when its mode is `direct`, and only then"
        );
    }
}

/// As `the_stored_shapes_of_a_surgery_are_read_for_ever`.
#[test]
fn the_stored_shape_of_a_direct_repair_is_read_for_ever() {
    let changes = ["none", "projection-rebuilt", "restored"];
    for change in changes {
        let event = json!({"type": "surgery.opened", "version": 1, "payload": {
            "surgery_id": "S-1", "reason": "r", "tried": "", "bug_task": "T-4",
            "repo": "acme/widgets", "crash_loop": 5, "other_crash_loops": [6, 7],
            "mode": "direct", "repair": {
                "started_at": 10, "ended_at": 20, "steps": ["a", "b"], "from_version": "x",
                "to_version": "y", "store_change": change, "dump_ref": "z",
            },
        }});
        let read: EventBody = serde_json::from_value(event.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), event);
    }
}

/// As `the_stored_shapes_of_a_surgery_are_read_for_ever`.
#[test]
fn the_stored_shapes_of_a_crash_loop_are_read_for_ever() {
    let stored = [
        json!({"type": "core.crash_looped", "version": 1, "payload": {
            "failed_at": 1_797_000_000_500_i64, "core_version": "0.1.0", "exit_status": "70",
            "journal_tail": "a\nb",
        }}),
        json!({"type": "surgery.opened", "version": 1, "payload": {
            "surgery_id": "S-1", "reason": "r", "tried": "t", "bug_task": "T-4",
            "repo": "acme/widgets", "crash_loop": 1_797_000_000_500_i64,
        }}),
    ];
    for event in stored {
        let read: EventBody = serde_json::from_value(event.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), event);
    }
}
