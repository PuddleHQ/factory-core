//! A `research` row (flow 5 §5.7): it finds something out, changes no code, and
//! ends with findings for the rows that wait for it. And the gate that holds its
//! tier once the pool is in `judge` (flow 4 §4). No command makes such a row yet,
//! so each test records one itself.

#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::*;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::binding::*;
use fc_domain::brief::{Brief, LastFailure};
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};

/// The first job of a `ready` core whose first event is a task.
const J: u64 = 13;
const FOUND: &str = "The store is SQLite: src/store.rs, line 12.";

/// A core that has a model for each tier that a row or a job can run on.
fn config_with_frontier(pool: Option<&str>) -> CoreConfig {
    let mut config = config_with_complex(pool);
    let frontier = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "opus".into(),
        pool: pool.map(PoolId::from),
    };
    config.tiers.insert(Tier::Frontier, vec![frontier]);
    config
}

fn ready() -> Sim {
    Sim::ready_with(config_with_frontier(None))
}

/// The row T-`n`, without an area.
fn research(n: u64) -> TaskCreated {
    TaskCreated {
        kind: TaskKind::Research,
        ..without_area(n)
    }
}

fn waiting_for(n: u64, dep: u64) -> TaskCreated {
    TaskCreated {
        deps: vec![Edge::done(TaskId(dep))],
        ..without_area(n)
    }
}

fn add(sim: &mut Sim, row: TaskCreated) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row))
}

fn answer(payload: &Value) -> Value {
    json!({"schema": "research/1", "kind": "research", "payload": payload,
        "brief_final": brief_final()})
}

fn found(at: AttemptRef, findings: &str) -> EventBody {
    result(at, answer(&json!({"findings": findings})), None)
}

fn brief(sim: &Sim, n: u64) -> &Brief {
    &sim.state.tasks[&TaskId(n)].brief
}

fn has_run(sim: &Sim, n: u64) -> bool {
    !sim.state.tasks[&TaskId(n)].jobs.is_empty()
}

fn cleanups(decisions: &[EventBody]) -> Vec<CleanupRequested> {
    let asked = decisions.iter().filter_map(|decision| {
        let EventBody::CleanupRequested(cleanup) = decision else {
            return None;
        };
        Some(cleanup.clone())
    });
    asked.collect()
}

fn cleanup_of(job: u64) -> CleanupRequested {
    CleanupRequested {
        of: CleanupOf::Job(JobId(job)),
        host_id: "h1".into(),
        paths: vec![],
    }
}

/// The whole pass, as the log holds it.
#[test]
fn a_research_row_starts_on_the_frontier_tier_and_can_only_read() {
    let mut sim = ready();

    let decisions = add(&mut sim, research(1));

    let first = at(J, 1);
    let EventBody::JobCreated(job) = &decisions[0] else {
        panic!("{:?}", names(&decisions));
    };
    assert_eq!(
        serde_json::to_value(job).ok(),
        Some(json!({
            "job_id": "J-13",
            "kind": "research",
            "task_id": "T-1",
            "tier": "frontier",
            "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
                "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
            "schema": "research/1",
        }))
    );
    assert_eq!(
        decisions[1..],
        [
            EventBody::AttemptCreated(AttemptCreated {
                at: first,
                host_id: "h1".into(),
                runtime: "claude-cli".into(),
                model: "opus".into(),
                reason: AttemptReason::First,
                paced: true,
            }),
            EventBody::ReservationCharged(ReservationCharged {
                at: first,
                task_id: Some(TaskId(1)),
                host_id: "h1".into(),
                class: TaskClass {
                    kind: JobKind::Research,
                    area: String::new(),
                    tags: ["linux".to_owned()].into(),
                },
                size: WORKER_SIZE,
            }),
            changed(
                1,
                queued(None),
                TaskState::Running,
                TransitionCause::Dispatch
            ),
            assign_pending(first, "h1"),
            EventBody::TokenMintOrdered(TokenMintOrdered {
                at: first,
                repo: REPO.into(),
                permissions: vec!["contents:read".into()],
            }),
        ]
    );
    sim.assert_replays();
}

/// The files that a row names to read give it no right to change a workflow.
#[test]
fn the_token_of_a_research_row_only_reads_whatever_files_it_names() {
    let mut sim = ready();
    let mut row = research(1);
    row.footprint.files = vec![".github/workflows/ci.yml".into()];

    let decisions = add(&mut sim, row);

    let minted = decisions.iter().find_map(|decision| {
        let EventBody::TokenMintOrdered(order) = decision else {
            return None;
        };
        Some(order.permissions.clone())
    });
    assert_eq!(minted, Some(vec!["contents:read".to_owned()]));
}

#[test]
fn a_config_with_no_frontier_model_holds_a_research_row_and_an_alert_says_so() {
    let mut sim = Sim::ready();

    let decisions = add(&mut sim, research(1));

    let no_model = Binding::Runtime {
        runtime: None,
        tags: ["linux".to_owned()].into(),
    };
    assert_eq!(decisions[0], row_held(1, no_model));
    let alert = Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Task { task_id: TaskId(1) },
        detail: "`tiers.frontier` names no runtime".into(),
    };
    assert!(decisions.contains(&EventBody::AlertRaised(alert.clone())));
    assert!(!has_run(&sim, 1));

    let with_a_model = sim.boot(config_with_frontier(None));

    assert!(with_a_model.contains(&EventBody::AlertCleared(alert)));
    sim.input(register("h1", 16, &[]));
    assert!(has_run(&sim, 1));
}

/// A standard row does not need the tier.
#[test]
fn no_alert_names_the_tier_before_a_row_needs_it() {
    let mut sim = Sim::ready();

    add(&mut sim, task(2, Priority::P2));
    add(&mut sim, waiting_for(3, 2));
    add(
        &mut sim,
        TaskCreated {
            deps: vec![Edge::done(TaskId(2))],
            ..research(1)
        },
    );

    let mut alerts = sim.state.alerts.iter();
    assert!(alerts.all(|alert| alert.kind != AlertKind::Unfittable));
}

/// It has no brief that a next run could go on from (F5-J151).
#[test]
fn a_research_run_at_its_turn_budget_is_not_told_to_hand_over() {
    let mut sim = ready();
    add(&mut sim, research(1));
    let run = at(J, 1);
    sim.start(run);

    let told: Vec<EventBody> = (1..=75).flat_map(|no| sim.input(turn(run, no))).collect();

    assert_eq!(told, vec![]);
}

#[test]
fn the_findings_go_into_the_brief_of_the_row_and_it_is_done() {
    let mut sim = ready();
    let run = sim.start_row(research(1));

    let decisions = sim.input(found(run, FOUND));

    assert_eq!(
        decisions,
        vec![
            EventBody::ResultApplied(ResultApplied {
                at: run,
                outcome: Applied::Research,
            }),
            released(run, ReleaseCause::Ended),
            job_finished(J, JobOutcome::Succeeded),
            changed(
                1,
                TaskState::Running,
                TaskState::Done { finished_by: None },
                TransitionCause::Finish,
            ),
            EventBody::CleanupRequested(cleanup_of(J)),
            revoke_ordered(run),
        ]
    );
    assert_eq!(brief(&sim, 1).findings.as_deref(), Some(FOUND));
    assert_eq!(
        brief(&sim, 1).finished.as_deref(),
        Some("implemented the thing")
    );
    assert_eq!(
        sim.state.attempt(run).map(|a| &a.reported_head_sha),
        Some(&None)
    );
    sim.assert_replays();
}

/// The daemon knows the directories of such a run by its job.
#[test]
fn a_research_row_has_its_cleanup_with_its_job_and_a_worker_with_its_task() {
    let mut sim = ready();
    let run = sim.start_row(research(1));
    sim.input(found(run, FOUND));
    let done = |kept: &[&str]| {
        EventBody::CleanupDone(CleanupDone {
            of: CleanupOf::Job(JobId(J)),
            host_id: "h1".into(),
            removed: vec![],
            kept: kept
                .iter()
                .map(|path| KeptPath {
                    path: (*path).into(),
                    reason: "live process".into(),
                })
                .collect(),
        })
    };

    let kept = sim.input(done(&["/work/J-13/a1"]));
    let asked: Vec<CleanupOf> = sim.state.cleanups().map(|(of, _)| of).collect();
    let job = &sim.state.jobs[&JobId(J)];
    let of_job = job.cleanups().map(<[_]>::len);

    assert_eq!(
        kept,
        vec![alert(
            AlertKind::CleanupKept,
            Subject::Job { job_id: JobId(J) },
            "h1: /work/J-13/a1",
        )]
    );
    assert_eq!(asked, vec![CleanupOf::Job(JobId(J))]);
    assert_eq!(of_job, Some(1));

    let worker = sim.start_row(without_area(2));
    let finish = json!({"outcome": "finish"});
    let ended = sim.input(result(worker, worker_payload(&finish), None));
    let asked: Vec<CleanupOf> = cleanups(&ended).iter().map(|asked| asked.of).collect();
    assert_eq!(asked, vec![CleanupOf::Task(TaskId(2))]);
    assert_eq!(sim.state.jobs[&worker.job_id].cleanups(), None);
    sim.assert_replays();
}

/// The row is blocked, and its job has ended all the same.
#[test]
fn the_directories_of_a_research_job_that_failed_are_asked_for_by_its_job() {
    let mut sim = ready();
    let run = sim.start_row(research(1));
    for attempt in 1..=3 {
        let run = at(J, attempt);
        if attempt > 1 {
            sim.start(run);
        }
        sim.input(death(run, Cause::InvalidResult));
    }

    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };
    assert_eq!(sim.task_state(1), blocked);
    let log: Vec<EventBody> = sim.log.iter().map(|event| event.body.clone()).collect();
    assert_eq!(cleanups(&log), vec![cleanup_of(run.job_id.0)]);
}

/// The verdict of an investigator makes the same job go on, and its next run makes
/// a new directory on the host that has removed the old ones. The answer of that
/// host can also come once the job goes on.
#[test]
fn a_research_job_that_goes_on_from_its_deaths_is_cleaned_up_again() {
    let removed = || {
        EventBody::CleanupDone(CleanupDone {
            of: CleanupOf::Job(JobId(J)),
            host_id: "h1".into(),
            removed: vec!["/work/J-13/a1".into()],
            kept: vec![],
        })
    };
    for is_late in [false, true] {
        let mut sim = ready();
        add(&mut sim, research(1));
        let capped = reach_the_cap(&mut sim, 1);
        assert_eq!(cleanups(&capped), vec![cleanup_of(J)]);
        if !is_late {
            sim.input(removed());
        }
        let investigator = start_investigator(&mut sim);
        let excused = death_verdict(&sim, J, 3);
        sim.input(result(investigator, excused, None));
        let run = at(J, 4);
        assert_eq!(sim.current(1), run);
        sim.start(run);
        if is_late {
            assert_eq!(cleanups(&sim.input(removed())), vec![]);
        }

        let ended = sim.input(found(run, FOUND));

        assert_eq!(cleanups(&ended), vec![cleanup_of(J)], "late: {is_late}");
        let owed = Intent::Cleanup {
            of: CleanupOf::Job(JobId(J)),
            host_id: "h1".into(),
            paths: vec![],
        };
        assert!(sim.state.outbox().contains(&owed));
        assert_eq!(cleanups(&sim.input(removed())), vec![]);
        assert!(!sim.state.outbox().contains(&owed));
        sim.assert_replays();
    }
}

// ---------- refusals ----------

const PUSHED: &str = "research changes no code, and the result comes with a branch";

fn refusal(decisions: &[EventBody]) -> Option<(ResultRefusal, &str)> {
    decisions.iter().find_map(|decision| {
        let EventBody::ResultRefused(refused) = decision else {
            return None;
        };
        Some((refused.refusal, refused.reason.as_str()))
    })
}

#[test]
fn a_result_with_a_pushed_head_is_refused_and_counts() {
    let branch = json!({"name": "task/T-1", "head_sha": HEAD});
    let named = answer(&json!({"findings": FOUND, "branch": branch}));
    let plain = answer(&json!({"findings": FOUND}));
    let attested = || Some(attestation("task/T-1", HEAD));

    for (payload, read) in [
        (named.clone(), None),
        (plain, attested()),
        (named, attested()),
    ] {
        let mut sim = ready();
        let run = sim.start_row(research(1));

        let decisions = sim.input(result(run, payload, read));

        assert_eq!(
            refusal(&decisions),
            Some((ResultRefusal::PushedHead, PUSHED))
        );
        assert!(decisions.contains(&classified(
            run,
            Cause::InvalidResult,
            AttestedBy::Core,
            true
        )));
        assert_eq!(brief(&sim, 1).findings, None);
        assert_eq!(
            brief(&sim, 1).last_failure,
            Some(LastFailure {
                kind: "invalid-result".into(),
                schema_errors: vec![PUSHED.into()],
            })
        );
        assert_eq!(sim.current(1), at(J, 2));
        sim.assert_replays();
    }
}

#[test]
fn a_branch_that_is_null_is_no_branch() {
    let mut sim = ready();
    let run = sim.start_row(research(1));

    sim.input(result(
        run,
        answer(&json!({"findings": FOUND, "branch": null})),
        None,
    ));

    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
}

#[test]
fn a_result_without_findings_is_refused_with_these_texts() {
    let of = |payload: Value| {
        let mut sim = ready();
        let run = sim.start_row(research(1));
        let decisions = sim.input(result(run, payload, None));
        let refused = refusal(&decisions);
        refused.map(|(refusal, reason)| (refusal, reason.to_owned()))
    };
    let schema = |reason: &str| Some((ResultRefusal::Schema, reason.to_owned()));
    let long = |n: usize| answer(&json!({"findings": "é".repeat(n)}));

    assert_eq!(of(answer(&json!({}))), schema("missing field `findings`"));
    assert_eq!(
        of(answer(&json!({"findings": ""}))),
        schema("findings is empty")
    );
    assert_eq!(
        of(answer(&json!({"findings": " \n\u{200b}"}))),
        schema("findings is empty")
    );
    assert_eq!(of(long(20_000)), None);
    assert_eq!(
        of(long(20_001)),
        schema("findings has 20001 characters, at most 20000")
    );
    assert_eq!(
        of(worker_payload(&json!({"outcome": "finish"}))),
        schema("kind \"worker\", expected \"research\"")
    );
    let other = with(
        answer(&json!({"findings": FOUND})),
        "/schema",
        json!("research/2"),
    );
    assert_eq!(
        of(other),
        schema("schema \"research/2\", expected \"research/1\"")
    );
}

// ---------- what waits for it ----------

#[test]
fn a_row_that_waits_for_research_starts_with_its_findings() {
    let mut sim = ready();
    let first = sim.start_row(research(1));
    let second = sim.start_row(research(2));
    let worker = sim.start_row(without_area(3));
    let mut waits = waiting_for(4, 1);
    waits.deps.extend([2, 3].map(|dep| Edge::done(TaskId(dep))));
    add(&mut sim, waits);
    sim.input(found(second, "two"));
    sim.input(result(
        worker,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));
    let findings = |sim: &Sim| -> Vec<(u64, String)> {
        let row = &sim.state.tasks[&TaskId(4)];
        let found = sim.state.findings_for(row);
        found
            .map(|(of, text)| (of.task_id.0, text.to_owned()))
            .collect()
    };
    assert_eq!(findings(&sim), vec![(2, "two".to_owned())]);
    assert!(!has_run(&sim, 4));

    sim.input(found(first, "one"));

    assert_eq!(
        findings(&sim),
        vec![(1, "one".to_owned()), (2, "two".to_owned())]
    );
    assert_eq!(sim.task_state(4), TaskState::Running);
}

/// An option that first finds something out. Its row is of the kind that the draft
/// asked for, and the row that waits for it gets what it found.
#[test]
fn a_chosen_option_makes_a_research_row() {
    let mut sim = ready();
    let mut first = row_of("r1", &[]);
    first["kind"] = json!("research");
    let rows = [first, row_of("r2", &["r1"])];
    let options = [
        full_option("A", "easy", &rows),
        full_option("B", "easy", &[]),
    ];
    sim.input(raised("D-1"));
    let posted = draft(&mut sim, "D-1", 1, &json!({"entry": entry_of(&options)}));
    assert_eq!(refused(&posted), None);

    sim.input(defaulted("D-1", 1, "A"));

    let kinds: Vec<TaskKind> = sim.state.tasks.values().map(|row| row.kind).collect();
    assert_eq!(kinds, vec![TaskKind::Research, TaskKind::Worker]);
    let run = sim.current(1);
    sim.start(run);
    sim.input(found(run, FOUND));
    assert_eq!(sim.task_state(2), TaskState::Running);
    let row = &sim.state.tasks[&TaskId(2)];
    let found: Vec<&str> = sim.state.findings_for(row).map(|(_, text)| text).collect();
    assert_eq!(found, vec![FOUND]);
}

/// F2-J3: what waits for the research waits for the first row of the option.
#[test]
fn the_redesign_of_a_research_row_begins_with_research() {
    let refusal_of = |replaced: TaskCreated, kinds: &[&str]| {
        let mut sim = ready();
        add(&mut sim, replaced);
        sim.input(EventBody::DecisionRaised(DecisionRaised {
            source: DecisionSource::Redesign,
            ..question("D-1")
        }));
        let rows: Vec<Value> = kinds
            .iter()
            .zip(1..)
            .map(|(kind, n)| with(row_of(&format!("r{n}"), &[]), "/kind", json!(kind)))
            .collect();
        let good = with(row_of("r1", &[]), "/kind", json!("research"));
        let options = [
            full_option("A", "easy", &rows),
            full_option("B", "easy", &[good]),
        ];
        let decisions = draft(&mut sim, "D-1", 1, &json!({"entry": entry_of(&options)}));
        refused(&decisions).map(str::to_owned)
    };
    let not_first = "option A: the first of `rows` is not of the kind `research`, and this redesign \
                     replaces a `research` task";

    assert_eq!(refusal_of(research(1), &["research", "worker"]), None);
    assert_eq!(
        refusal_of(research(1), &["worker", "research"]).as_deref(),
        Some(not_first)
    );
    assert_eq!(refusal_of(without_area(1), &["worker", "research"]), None);
    // One fault of a row, and none for what follows from it.
    assert_eq!(
        refusal_of(research(1), &["fixer"]).as_deref(),
        Some("option A, row r1: `kind` \"fixer\" is no kind that a draft can ask for")
    );
    assert_eq!(
        refusal_of(research(1), &[]).as_deref(),
        Some("option A: `rows` is empty, and a redesign needs a task")
    );
}

/// The core carries the option of a ruling out as it is, so nobody can put it right.
#[test]
fn the_option_of_a_ruling_is_not_held_to_the_kind_of_its_first_row() {
    let mut sim = ready();
    add(&mut sim, research(1));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source: DecisionSource::Redesign,
        ..question("D-1")
    }));
    let options = [
        full_option("A", "easy", &[row_of("r1", &[])]),
        full_option("B", "easy", &[row_of("r1", &[])]),
    ];
    sim.input(drafted("D-1", 1, &options));
    sim.input(defaulted("D-1", 1, "A"));
    let doubt = marked("D-1", "it sets the store", Person::Driver);
    sim.input(EventBody::DecisionMarkedFundamental(doubt));
    sim.input(redraft("D-1"));
    let research = with(row_of("r1", &[]), "/kind", json!("research"));
    let again = [options[0].clone(), full_option("B", "easy", &[research])];

    let decisions = draft(&mut sim, "D-1", 2, &json!({"entry": entry_of(&again)}));

    assert_eq!(refused(&decisions), None);
}

// ---------- the files and the area ----------

fn on_file(row: TaskCreated) -> TaskCreated {
    TaskCreated {
        footprint: Footprint {
            files: vec!["src/a.rs".into()],
            area: String::new(),
        },
        ..row
    }
}

#[test]
fn a_research_row_holds_no_file_and_waits_for_none() {
    let mut sim = ready();

    add(&mut sim, on_file(research(1)));
    add(&mut sim, on_file(without_area(2)));
    add(&mut sim, on_file(research(3)));
    let held = add(&mut sim, on_file(without_area(4)));

    assert_eq!([1, 2, 3].map(|n| has_run(&sim, n)), [true; 3]);
    let overlap = Binding::Overlap {
        file: "src/a.rs".into(),
        task_id: TaskId(2),
        files_unknown: false,
    };
    assert_eq!(held[0], row_held(4, overlap));
}

/// F4-J28 counts every row of the area.
#[test]
fn a_research_row_has_a_place_in_its_area() {
    let mut sim = ready();
    for n in 1..=2 {
        let row = TaskCreated {
            kind: TaskKind::Research,
            ..task(n, Priority::P2)
        };
        add(&mut sim, row);
    }

    let held = add(&mut sim, task(3, Priority::P2));

    let full = Binding::AreaCap {
        area: "core".into(),
        running: [TaskId(1), TaskId(2)].into(),
    };
    assert_eq!(held[0], row_held(3, full));
}

// ---------- the `judge` gate ----------

fn judged(reset_at: Option<Timestamp>) -> Binding {
    usage(UsageHold::Judge { reset_at })
}

const RESET: Timestamp = Timestamp(T0.0 + 5 * 3_600_000);

/// A core whose pool has used `pct` % of its 5 h window, 4.5 h into it, so that
/// the pace holds nothing.
fn at_use(pct: u32) -> Sim {
    let mut sim = Sim::ready_with(config_with_frontier(Some(POOL)));
    sim.wait(Span::mins(270));
    sim.input(sample(pct, 10, sim.clock));
    sim
}

#[test]
fn a_pool_in_judge_holds_a_frontier_row_and_launches_a_standard_one() {
    let mut sim = at_use(70);

    let held = add(&mut sim, research(1));
    add(&mut sim, without_area(2));

    assert_eq!(
        held[..2],
        [
            row_held(1, judged(Some(RESET))),
            fill_stopped(IdleReason::Limit, judged(Some(RESET)), 0),
        ]
    );
    assert_eq!([1, 2].map(|n| has_run(&sim, n)), [false, true]);
    sim.assert_replays();
}

#[test]
fn a_pool_under_the_judge_line_launches_a_frontier_row() {
    let mut sim = at_use(69);

    add(&mut sim, research(1));

    assert!(has_run(&sim, 1));
}

/// F4-J29: the pool judges until its 5 h window resets.
#[test]
fn a_frontier_row_starts_once_the_window_resets() {
    let mut sim = at_use(70);
    add(&mut sim, research(1));
    sim.wait(Span::mins(20));
    sim.input(sample(70, 10, sim.clock));

    sim.wait(Span::mins(10) + Span(-1));
    let before = has_run(&sim, 1);
    sim.wait(Span(1));

    assert_eq!((before, has_run(&sim, 1)), (false, true));
}

/// F4-J12 and F4-J33: neither the priority nor a person passes the gate.
#[test]
fn a_pool_in_judge_holds_p0_research_and_the_unstick_of_a_research_row() {
    let mut sim = at_use(10);
    let run = sim.start_row(research(1));
    sim.input(death(run, Cause::InvalidResult));
    for attempt in 2..=3 {
        let run = at(run.job_id.0, attempt);
        sim.start(run);
        sim.input(death(run, Cause::InvalidResult));
    }
    sim.input(sample(70, 10, sim.clock));

    let urgent = TaskCreated {
        priority: Priority::P0,
        ..research(2)
    };
    let held = add(&mut sim, urgent);
    let stuck = sim.input(unstick(1, "look in the other file"));

    assert_eq!(held[0], row_held(2, judged(Some(RESET))));
    // The `unstick` cancels the investigator of the deaths first.
    assert!(stuck.contains(&row_held(1, judged(Some(RESET)))));
    assert_eq!(sim.state.tasks[&TaskId(1)].jobs.len(), 1);
}

/// The user's decision of 2026-12-25: a hard STOP holds every launch.
#[test]
fn a_hard_stop_holds_a_research_row() {
    let mut sim = ready();
    let until = sim.clock + Span::hours(1);
    let hard = StopScope::Hard;
    sim.input(EventBody::StopSet(StopSet {
        scope: hard.clone(),
        until,
        reason: "the user is away".into(),
    }));

    let held = add(&mut sim, research(1));

    assert_eq!(held[0], row_held(1, Binding::Stop { scope: hard, until }));
    sim.assert_no_launch_under_a_hard_stop();
    sim.wait(Span::hours(1));
    assert!(has_run(&sim, 1));
}

/// F4-J30: the choices are tried in the order of the user.
#[test]
fn a_frontier_row_takes_its_next_choice_when_the_pool_of_the_first_judges() {
    let mut config = config_with_frontier(Some(POOL));
    let other = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "other".into(),
        pool: None,
    };
    let frontier = config.tiers.get_mut(&Tier::Frontier);
    frontier.expect("a choice").push(other);
    let mut sim = Sim::ready_with(config);
    sim.input(sample(70, 10, sim.clock));

    add(&mut sim, research(1));

    let run = sim.state.attempt(sim.current(1));
    assert_eq!(run.map(|run| run.model.as_str()), Some("other"));
}

/// A stop and a pool without a fresh sample hold everything, so they come first.
#[test]
fn a_pool_that_stops_or_is_stale_does_not_say_judge() {
    let mut sim = at_use(90);
    let stopped = add(&mut sim, research(1));
    let mut sim = at_use(70);
    sim.wait(Span::mins(20));
    let stale = add(&mut sim, research(1));

    let stop = UsageHold::Stop {
        reset_at: Some(RESET),
    };
    assert_eq!(stopped[0], row_held(1, usage(stop)));
    assert_eq!(stale[0], row_held(1, usage(UsageHold::Stale)));
}

fn idle_alerts(sim: &Sim) -> Vec<&str> {
    let alerts = sim.state.alerts.iter();
    let idle = alerts.filter(|alert| alert.kind == AlertKind::Idle);
    idle.map(|alert| alert.detail.as_str()).collect()
}

/// F4-J57: a wait with an end that the core knows needs nobody.
#[test]
fn a_factory_that_only_waits_for_the_judge_line_is_idle_while_its_end_is_not_known() {
    let waited = |resets_at: Option<Timestamp>| {
        let mut sim = Sim::ready_with(config_with_frontier(Some(POOL)));
        let sampled = |sim: &mut Sim| {
            let mut body = sample(70, 10, sim.clock);
            if let EventBody::UsageSampled(sample) = &mut body {
                sample.five_h.resets_at = resets_at;
            }
            sim.input(body);
        };
        sampled(&mut sim);
        add(
            &mut sim,
            TaskCreated {
                priority: Priority::P0,
                ..research(1)
            },
        );
        for _ in 0..13 {
            sim.wait(Span::mins(10));
            sampled(&mut sim);
        }
        idle_alerts(&sim).join("; ")
    };

    assert_eq!(waited(Some(RESET)), "");
    assert_eq!(waited(None), format!("nothing runs since {}: limit", T0.0));
}

/// A row with no other open one behind it: the pool still launches standard work,
/// so a standard row that waits for a person makes the factory idle.
#[test]
fn the_judge_line_does_not_hide_a_row_that_waits_for_a_person() {
    let mut sim = Sim::ready_with(config_with_frontier(Some(POOL)));
    sim.input(sample(70, 10, sim.clock));
    let row = TaskCreated {
        priority: Priority::P0,
        ..research(1)
    };
    add(&mut sim, row);
    let mut needs = without_area(2);
    needs.needs = vec!["D-1".into()];
    add(&mut sim, needs);
    for _ in 0..13 {
        sim.wait(Span::mins(10));
        sim.input(sample(70, 10, sim.clock));
    }

    assert_eq!(idle_alerts(&sim).len(), 1);
}

// ---------- the unit is dark ----------

/// What a state of before this kind stores is what it stores now.
#[test]
fn a_state_without_research_stores_neither_findings_nor_cleanups_of_a_tasks_job() {
    let mut sim = ready();
    let run = sim.start_task(1);
    sim.input(finish_with_branch(run, HEAD));

    let row = serde_json::to_value(&sim.state.tasks[&TaskId(1)]).unwrap_or_default();
    let job = serde_json::to_value(&sim.state.jobs[&run.job_id]).unwrap_or_default();

    assert_eq!(row["brief"].get("findings"), None);
    assert_eq!(row["brief"]["next_step"], json!("none"));
    assert_eq!(
        job["owner"],
        json!({"task": {"kind": "worker", "task_id": "T-1"}})
    );
}

/// The kinds that a run can ask for in a follow-up have no `research` either.
#[test]
fn a_follow_up_of_a_run_is_a_worker_whatever_it_says_of_its_kind() {
    let mut sim = ready();
    let run = sim.start_row(without_area(1));
    let follow_up = json!({
        "name": "look", "text": "Look.", "kind": "research",
        "footprint": {"files": [], "area": ""}, "required_tags": [], "deps": [],
    });
    let payload = json!({"outcome": "finish", "follow_ups": [follow_up]});

    sim.input(result(run, worker_payload(&payload), None));

    assert_eq!(sim.state.tasks[&TaskId(2)].kind, TaskKind::Worker);
}
