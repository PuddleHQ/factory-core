//! Flow 1 §4 and flow 5 §5.3: the investigator of a pull request that three fix
//! rounds left red, what comes after its result, and when the core stops.

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::investigators;
use common::red::*;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::decision::Bounded;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;
use serde_json::{Value, json};

const FAILED: Option<Conclusion> = Some(Conclusion::Failure);
const ROOT_CAUSE: &str = "the parser reads the length before it is written";

/// The head that the `n`th push brought. `sha(1)` is [`HEAD`].
fn sha(n: usize) -> String {
    n.to_string().repeat(40)
}

fn show(sim: &mut Sim, sha: &str, change: impl FnOnce(&mut PrObserved)) -> Vec<EventBody> {
    let mut shown = seen(7, sha);
    shown.observed_at = sim.clock;
    change(&mut shown);
    sim.input(observed(shown))
}

fn show_red(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    show(sim, sha, |shown| shown.checks[0].conclusion = FAILED)
}

/// The run of the round pushes `sha`, and `ci` fails there too.
fn next_red_head(sim: &mut Sim, sha: &str) -> Vec<EventBody> {
    repair(sim, sha);
    show_red(sim, sha)
}

/// `ci` failed on the first head and on those of two rounds. The third round, T-4,
/// has pushed the fourth head, which no answer of GitHub shows yet.
fn pushed_three_times() -> Sim {
    let mut sim = landing_on(&["ci", "review"]);
    show_red(&mut sim, HEAD);
    for n in [2, 3] {
        next_red_head(&mut sim, &sha(n));
    }
    repair(&mut sim, &sha(4));
    sim
}

/// The investigator T-5 has a run for the fourth head.
fn looks_into() -> Sim {
    let mut sim = pushed_three_times();
    show_red(&mut sim, &sha(4));
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));
    sim
}

/// The merge queue took the head of the third round out twice, so T-5 looks into it.
fn taken_out_twice() -> Sim {
    let mut sim = landing_on(&["ci"]);
    show_red(&mut sim, HEAD);
    for n in [2, 3] {
        next_red_head(&mut sim, &sha(n));
    }
    repair(&mut sim, &sha(4));
    show(&mut sim, &sha(4), |_| {});
    for removal in 1..=2 {
        sim.input(EventBody::LanderArmed(LanderArm {
            pr: pr(7),
            head_sha: sha(4),
        }));
        show(&mut sim, &sha(4), |shown| {
            shown.queue_entry = Some(QueueEntry {
                state: "QUEUED".into(),
                enqueued_at: None,
                commit_sha: None,
            });
        });
        show(&mut sim, &sha(4), |shown| {
            shown.last_removal = LastRemoval::Removed {
                at: format!("{removal}"),
                reason: "failed_checks".into(),
                failed: vec![],
            };
        });
    }
    sim
}

/// The kind, the head and the plan of each row that the core made for the pull
/// request.
fn rows(sim: &Sim) -> Vec<(u64, TaskKind, String, Option<u64>)> {
    let rows = sim.state.tasks.values();
    rows.filter_map(|row| {
        let fix = row.fix_of.as_ref()?;
        let plan = fix.plan.map(|id| id.0);
        Some((row.task_id.0, row.kind, fix.head_sha.clone(), plan))
    })
    .collect()
}

fn last_row(sim: &Sim) -> (u64, TaskKind, String, Option<u64>) {
    rows(sim).pop().unwrap()
}

fn alerts(sim: &Sim) -> Vec<(AlertKind, &str)> {
    let alerts = sim.state.alerts.iter();
    alerts
        .map(|alert| (alert.kind, alert.detail.as_str()))
        .collect()
}

fn alert_on_the_pr(sim: &Sim) -> Option<&str> {
    let subject = Subject::Pr { pr: pr(7) };
    let mut alerts = sim.state.alerts.iter();
    Some(
        alerts
            .find(|alert| alert.subject == subject)?
            .detail
            .as_str(),
    )
}

/// What a person can do, at the end of each alert on the pull request.
fn way_out(why: &str) -> String {
    format!("{why}. `core task unstick T-1 --reason <text>` starts a run of T-1")
}

fn slots(sim: &mut Sim, slots: u32) -> Vec<EventBody> {
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host))
}

fn stop(scope: StopScope) -> EventBody {
    EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    })
}

fn drop_row(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "I do it".into(),
    })
}

fn finished_by(n: u64) -> TaskState {
    TaskState::Done {
        finished_by: Some(TaskId(n)),
    }
}

/// The run of T-5 dies until its row is blocked.
fn reaches_its_cap(sim: &mut Sim) {
    while let Some((_, at)) = red_investigator(sim) {
        sim.start(at);
        sim.input(death(at, Cause::InvalidResult));
    }
}

/// Each run after the investigator pushes a red head, for as long as the core
/// starts one: the numbers of the rows. Every investigator plans for a fixer.
fn to_the_end(sim: &mut Sim) {
    for n in 5..20 {
        let next = format!("{n:040}");
        if red_investigator(sim).is_some() {
            let head = sim.state.landing(&pr(7)).unwrap().head_sha.clone();
            investigated(sim, &plan("fixer"), &head);
        }
        if fix_round(sim).is_none() {
            return;
        }
        next_red_head(sim, &next);
    }
    panic!("an endless repair");
}

// ---------- what starts one ----------

#[test]
fn a_red_head_after_three_rounds_starts_an_investigator_in_its_own_pass_and_raises_nothing() {
    let mut sim = pushed_three_times();

    let decisions = show_red(&mut sim, &sha(4));

    let made: Vec<_> = decisions
        .iter()
        .filter(|event| event.type_name() == "task.created")
        .collect();
    let expected = EventBody::TaskCreated(TaskCreated {
        task_id: TaskId(5),
        title: "investigator 1 of acme/widgets#7".into(),
        text: format!(
            "Find out why 3 fix rounds did not repair acme/widgets#7, the pull request of T-1: \
             required checks failed on {}",
            sha(4)
        ),
        kind: TaskKind::Investigator,
        source: TaskSource::Fix,
        fix_of: Some(FixOf {
            task_id: TaskId(1),
            repo: REPO.into(),
            pr: 7,
            head_sha: sha(4),
            reason: FixReason::Checks,
            checks: vec![FailedCheck {
                name: GithubText::new("ci"),
                run_id: Some(900),
            }],
            plan: None,
        }),
        ..task(5, Priority::P0)
    });
    assert_eq!(made, [&expected]);
    let created = decisions.iter().find_map(|event| {
        let EventBody::JobCreated(job) = event else {
            return None;
        };
        Some(job)
    });
    let created = created.unwrap();
    assert_eq!(created.tier, Tier::Complex);
    assert_eq!(created.schema, "investigator/1");
    assert_eq!(created.limits, knobs::READER_LIMITS);
    let names = names(&decisions);
    assert!(names.contains(&"attempt.created"), "{names:?}");
    assert!(!names.contains(&"alert.raised"), "{names:?}");
    assert_eq!(sim.task_state(4), finished_by(5));
    assert_eq!(alerts(&sim), []);
    assert_eq!(investigators(&sim), []);
    sim.assert_replays();
}

/// It pushes, so it gets what a fixer gets, and not what the investigator of
/// deaths gets.
#[test]
fn the_investigator_of_a_red_pull_request_writes_its_branch() {
    let kind = JobKind::from(TaskKind::Investigator);

    assert_eq!(kind, JobKind::RedInvestigator);
    assert_eq!(kind.to_string(), "red-investigator");
    assert_eq!(serde_json::to_value(kind).unwrap(), "red-investigator");
    assert_eq!(kind.checkout(), Checkout::WorktreeWithFiles);
    assert!(kind.writes_a_branch() && !kind.judges_a_head() && !kind.hands_over());
    assert!(!JobKind::Investigator.writes_a_branch());
    assert_eq!(kind.result_kind(), JobKind::Investigator);
    assert_eq!(JobKind::Fixer.result_kind(), JobKind::Fixer);

    let sim = looks_into();
    assert_eq!(sim.state.tasks[&TaskId(5)].branch(), "task/T-1");
    let minted = sim.log.iter().rev().find_map(|event| {
        let EventBody::TokenMintOrdered(order) = &event.body else {
            return None;
        };
        Some(order.permissions.clone())
    });
    assert_eq!(minted, Some(vec!["contents:write".to_owned()]));
}

#[test]
fn each_fault_after_the_third_round_starts_one() {
    let blocked = |sim: &mut Sim| {
        show(sim, &sha(4), |_| {});
        block(sim, head(7, &sha(4)));
    };
    let conflicting = |sim: &mut Sim| {
        show(sim, &sha(4), |shown| {
            shown.mergeable = Mergeable::Conflicting;
        });
    };
    let started = |fault: &dyn Fn(&mut Sim)| {
        let mut sim = pushed_three_times();
        fault(&mut sim);
        assert_eq!(alerts(&sim), []);
        assert_eq!(last_row(&sim), (5, TaskKind::Investigator, sha(4), None));
        sim.state.tasks[&TaskId(5)]
            .fix_of
            .as_ref()
            .unwrap()
            .reason
            .clone()
    };

    let judgment_id = JudgmentId(1);
    assert_eq!(started(&blocked), FixReason::Block { judgment_id });
    assert_eq!(started(&conflicting), FixReason::Conflict);
}

/// GitHub queues the head of the third round, and takes it out for good.
#[test]
fn a_head_that_the_merge_queue_takes_out_after_the_third_round_starts_one() {
    let sim = taken_out_twice();

    assert_eq!(last_row(&sim), (5, TaskKind::Investigator, sha(4), None));
    let reason = &sim.state.tasks[&TaskId(5)].fix_of.as_ref().unwrap().reason;
    assert_eq!(
        *reason,
        FixReason::QueueRemoval {
            reason: GithubText::new("failed_checks"),
            checks: vec![],
        }
    );
    assert_eq!(alerts(&sim), []);
}

/// The check fails now and then. The third round had a run, and ended when the check
/// passed. No other round starts for that head, and an investigator does.
#[test]
fn a_head_that_had_the_third_round_can_be_looked_into() {
    let mut sim = landing_on(&["ci", "review"]);
    show_red(&mut sim, HEAD);
    for n in [2, 3] {
        next_red_head(&mut sim, &sha(n));
    }
    let at = sim.current(4);
    sim.start(at);
    let scope = StopScope::Hard;
    sim.input(stop(scope.clone()));
    sim.input(death(at, Cause::RuntimeDropped));
    show(&mut sim, &sha(3), |_| {});
    let nobody = TaskState::Done { finished_by: None };
    assert_eq!(sim.task_state(4), nobody);
    sim.input(EventBody::StopCleared(StopCleared { scope }));

    show_red(&mut sim, &sha(3));

    assert_eq!(last_row(&sim), (5, TaskKind::Investigator, sha(3), None));
    assert_eq!(alerts(&sim), []);

    investigated(&mut sim, &plan("fixer"), &sha(3));

    assert_eq!(last_row(&sim), (6, TaskKind::Fixer, sha(3), Some(1)));
}

/// The core before this version left the pull request to a person after its third
/// round. This one starts an investigator once GitHub answered after the start.
#[test]
fn a_pull_request_with_three_rounds_in_an_old_log_gets_one_at_the_first_answer() {
    let mut sim = looks_into();
    let is_made = |event: &Event| matches!(&event.body, EventBody::TaskCreated(row) if row.kind == TaskKind::Investigator);
    let cut = sim.log.iter().position(is_made).unwrap();
    sim.log.truncate(cut);
    sim.state = fold(&sim.log);
    let old = Alert {
        kind: AlertKind::PrRed,
        subject: Subject::Pr { pr: pr(7) },
        detail: left(&sha(4), 3, "no other one starts by itself"),
    };
    sim.state.alerts.push(old);

    sim.advance(Span::secs(1));
    sim.boot(config_with_complex(None));
    sim.tick();
    let before_the_answer = rows(&sim).len();
    show_red(&mut sim, &sha(4));

    assert_eq!(before_the_answer, 3);
    assert_eq!(last_row(&sim), (5, TaskKind::Investigator, sha(4), None));
    assert_eq!(alerts(&sim), []);
}

#[test]
fn a_restart_starts_no_second_one() {
    let mut sim = looks_into();
    let before = rows(&sim);
    sim.state = fold(&sim.log);

    sim.boot(config_with_complex(None));
    sim.wait(Span::mins(20));
    show_red(&mut sim, &sha(4));

    assert_eq!(rows(&sim), before);
    sim.assert_replays();
}

// ---------- a plan ----------

#[test]
fn a_plan_for_a_fixer_starts_one_round_that_names_the_judgment() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();

    let decisions = investigated(&mut sim, &plan("fixer"), &sha(4));

    let judged = JudgmentRecorded {
        judgment_id: JudgmentId(1),
        job_id: at.job_id,
        judged: Judged::Investigation {
            subject: Investigated::Red {
                task_id: TaskId(1),
                repo: REPO.into(),
                pr: 7,
                head_sha: sha(4),
            },
            verdict: InvestigationVerdict::Plan,
            handoff: Some(Handoff::Fixer),
            evidence: Bounded::new(vec![STEP.to_owned()]).unwrap(),
            reason: Bounded::new(ROOT_CAUSE.to_owned()).unwrap(),
        },
    };
    let round = TaskCreated {
        task_id: TaskId(6),
        title: "fix round 4 of acme/widgets#7".into(),
        text: format!(
            "Repair acme/widgets#7, the pull request of T-1, by the plan of V-1: required checks \
             failed on {}",
            sha(4)
        ),
        kind: TaskKind::Fixer,
        source: TaskSource::Fix,
        fix_of: Some(FixOf {
            task_id: TaskId(1),
            repo: REPO.into(),
            pr: 7,
            head_sha: sha(4),
            reason: FixReason::Checks,
            checks: vec![FailedCheck {
                name: GithubText::new("ci"),
                run_id: Some(900),
            }],
            plan: Some(JudgmentId(1)),
        }),
        ..task(6, Priority::P0)
    };
    assert_eq!(
        decisions[..7],
        [
            EventBody::ResultApplied(ResultApplied {
                at,
                outcome: Applied::RedInvestigator,
            }),
            EventBody::JudgmentRecorded(judged.clone()),
            released(at, ReleaseCause::Ended),
            job_finished(at.job_id.0, JobOutcome::Succeeded),
            head_attested(7, &sha(4), at),
            revoke_ordered(at),
            EventBody::TaskCreated(round),
        ],
        "{:?}",
        names(&decisions)
    );
    let row = &sim.state.tasks[&TaskId(5)];
    assert_eq!(row.state, finished_by(6));
    assert_eq!(row.brief.next_step, "none");
    assert_eq!(vouched(&sim), Some(sha(4).as_str()));
    assert_eq!(sim.state.found_of_red(row), Some(&judged));
    assert_eq!(sim.state.found_of_red(&sim.state.tasks[&TaskId(6)]), None);
    assert_eq!(alerts(&sim), []);
    assert!(fix_round(&sim).is_some());
    sim.assert_replays();
}

#[test]
fn a_plan_that_the_investigator_carried_out_attests_its_head_and_starts_no_round() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();

    let decisions = investigated(&mut sim, &plan("self"), &sha(5));
    sim.wait(Span::mins(5));

    assert!(decisions.contains(&head_attested(7, &sha(5), at)));
    assert_eq!(vouched(&sim), Some(sha(5).as_str()));
    assert_eq!(rows(&sim).len(), 4);
    assert_eq!(alerts(&sim), []);

    show(&mut sim, &sha(5), |_| {});
    let decisions = pass(&mut sim, head(7, &sha(5)));
    let arm = EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha(5),
    });
    assert!(decisions.contains(&arm), "{decisions:?}");
}

/// Its push is the head of the pull request, and `ci` fails there.
#[test]
fn after_a_plan_the_count_starts_again_with_three_rounds() {
    for (handoff, plans) in [("fixer", Some(1)), ("self", None)] {
        let mut sim = looks_into();
        let first = if handoff == "self" {
            investigated(&mut sim, &plan(handoff), &sha(5));
            show_red(&mut sim, &sha(5));
            sha(5)
        } else {
            investigated(&mut sim, &plan(handoff), &sha(4));
            sha(4)
        };
        for n in [6, 7, 8] {
            next_red_head(&mut sim, &sha(n));
        }

        let since = &rows(&sim)[4..];
        assert_eq!(
            since,
            [
                (6, TaskKind::Fixer, first, plans),
                (7, TaskKind::Fixer, sha(6), None),
                (8, TaskKind::Fixer, sha(7), None),
                (9, TaskKind::Investigator, sha(8), None),
            ],
            "{handoff}"
        );
        assert_eq!(
            sim.state.tasks[&TaskId(9)].title,
            "investigator 2 of acme/widgets#7"
        );
        assert_eq!(alerts(&sim), []);
    }
}

/// The pull request turned green before the round of the plan had a run, and red
/// again. So the plan is still to be carried out.
#[test]
fn a_round_that_ended_before_its_run_leaves_the_plan_to_the_next_one() {
    let mut sim = looks_into();
    let scope = StopScope::Hard;
    sim.input(stop(scope.clone()));
    investigated(&mut sim, &plan("fixer"), &sha(4));
    assert_eq!(sim.task_state(6), queued(None));
    show(&mut sim, &sha(4), |_| {});
    let nobody = TaskState::Done { finished_by: None };
    assert_eq!(sim.task_state(6), nobody);
    sim.input(EventBody::StopCleared(StopCleared { scope }));

    show_red(&mut sim, &sha(4));

    assert_eq!(last_row(&sim), (7, TaskKind::Fixer, sha(4), Some(1)));
}

// ---------- the end ----------

#[test]
fn the_round_after_the_second_plan_is_the_last_one() {
    let mut sim = looks_into();

    to_the_end(&mut sim);
    let made = rows(&sim).len();
    sim.wait(Span::mins(30));

    let kinds: Vec<TaskKind> = rows(&sim).iter().map(|row| row.1).collect();
    let (fix, look) = (TaskKind::Fixer, TaskKind::Investigator);
    assert_eq!(kinds, [fix, fix, fix, look, fix, fix, fix, look, fix]);
    assert_eq!(made, 9);
    let head = &sim.state.landing(&pr(7)).unwrap().head_sha;
    let detail = way_out(&format!(
        "{head} after 7 fix rounds and 2 of 2 investigators: it needs a redesign, because what 2 \
         investigators found did not repair it, and no other repair starts by itself. `core \
         judgment show V-2` prints what the last investigator found"
    ));
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, detail.as_str())]);
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
    sim.assert_replays();
}

/// The run of the second one ends without a word, because the check passed for a while.
/// What the first one found was tried, and is no answer to what is wrong now.
#[test]
fn a_second_investigator_without_a_verdict_leaves_none_of_the_first() {
    let mut sim = looks_into();
    investigated(&mut sim, &plan("fixer"), &sha(4));
    for n in [5, 6, 7] {
        next_red_head(&mut sim, &sha(n));
    }
    let (row, at) = red_investigator(&sim).unwrap();
    assert_eq!(row, 9);
    sim.start(at);
    let scope = StopScope::Hard;
    sim.input(stop(scope.clone()));
    sim.input(death(at, Cause::RuntimeDropped));
    show(&mut sim, &sha(7), |_| {});
    sim.input(EventBody::StopCleared(StopCleared { scope }));

    show_red(&mut sim, &sha(7));

    assert_eq!(rows(&sim).len(), 8);
    let why = way_out(&format!(
        "{} after 6 fix rounds and 2 of 2 investigators: it needs a redesign, because what 2 \
         investigators found did not repair it, and no other repair starts by itself",
        sha(7)
    ));
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, why.as_str())]);
}

/// It carried its own plan out, so there is nothing left for a round.
#[test]
fn a_red_head_of_the_second_investigator_gets_no_round() {
    let mut sim = looks_into();
    investigated(&mut sim, &plan("self"), &sha(5));
    show_red(&mut sim, &sha(5));
    for n in [6, 7, 8] {
        next_red_head(&mut sim, &sha(n));
    }

    investigated(&mut sim, &plan("self"), &sha(9));
    show(&mut sim, &sha(9), |shown| {
        shown.mergeable = Mergeable::Conflicting;
    });

    assert_eq!(last_row(&sim), (9, TaskKind::Investigator, sha(8), None));
    let detail = way_out(&format!(
        "{} after 6 fix rounds and 2 of 2 investigators: it needs a redesign, because what 2 \
         investigators found did not repair it, and no other repair starts by itself. `core \
         judgment show V-2` prints what the last investigator found",
        sha(9)
    ));
    assert_eq!(alerts(&sim), [(AlertKind::PrConflict, detail.as_str())]);
}

#[test]
fn needs_redesign_ends_the_repairs_at_once_and_asks_the_question() {
    let mut sim = looks_into();

    let decisions = investigated(&mut sim, &redesign(), &sha(4));
    sim.wait(Span::mins(30));

    let judged = decisions.iter().find_map(|event| {
        let EventBody::JudgmentRecorded(judgment) = event else {
            return None;
        };
        Some(&judgment.judged)
    });
    let Some(Judged::Investigation {
        verdict,
        handoff,
        evidence,
        ..
    }) = judged
    else {
        panic!("{decisions:?}");
    };
    assert_eq!(*verdict, InvestigationVerdict::NeedsRedesign);
    assert_eq!(
        (*handoff, &evidence[..]),
        (None, &[QUESTION.to_owned()][..])
    );
    assert_eq!(rows(&sim).len(), 4);
    let told = |sha: &str| {
        way_out(&format!(
            "{sha} after 3 fix rounds and 1 of 2 investigators: it needs a redesign, says V-1, and \
             no other repair starts by itself. The question to decide, in the words of the run: \
             \"{QUESTION}\". `core judgment show V-1` prints why"
        ))
    };
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, told(&sha(4)).as_str())]);

    // The run of a person makes a new head, and that is the last word of the core.
    next_red_head(&mut sim, &sha(5));
    assert_eq!(rows(&sim).len(), 4);
    assert_eq!(alert_on_the_pr(&sim), Some(told(&sha(5)).as_str()));
}

// ---------- results that are refused ----------

fn refusals(sim: &Sim) -> Vec<(ResultRefusal, String)> {
    let events = sim.log.iter();
    events
        .filter_map(|event| {
            let EventBody::ResultRefused(refused) = &event.body else {
                return None;
            };
            Some((refused.refusal, refused.reason.clone()))
        })
        .collect()
}

#[test]
fn a_plan_that_says_self_without_a_new_head_is_refused_and_counts() {
    let mut sim = looks_into();

    investigated(&mut sim, &plan("self"), &sha(4));

    let reason = "the hand-off is self, and the head of task/T-1 did not move".to_owned();
    assert_eq!(refusals(&sim), [(ResultRefusal::UnmovedHead, reason)]);
    let (row, at) = red_investigator(&sim).unwrap();
    assert_eq!((row, at.attempt), (5, 2));
    assert_eq!(sim.state.jobs[&at.job_id].counted_deaths, 1);
    assert_eq!(sim.state.judgments.len(), 0);
    assert_eq!(rows(&sim).len(), 4);
}

#[test]
fn a_head_that_the_daemon_did_not_read_is_refused() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();
    sim.start(at);
    let read = Some(attestation("task/T-1", &sha(4)));

    sim.input(result(at, red_finding(&plan("self"), &sha(5)), read));

    let reason = format!(
        "result names task/T-1 at {}, the daemon attested task/T-1 at {}",
        sha(5),
        sha(4)
    );
    assert_eq!(refusals(&sim), [(ResultRefusal::UnattestedHead, reason)]);
}

#[test]
fn a_plan_without_a_step_or_too_long_for_the_record_is_refused() {
    let refused = |steps: Vec<String>| {
        let mut sim = looks_into();
        let payload = json!({"verdict": "plan", "plan": {"steps": steps, "handoff": "fixer"}});
        investigated(&mut sim, &payload, &sha(4));
        assert_eq!(rows(&sim).len(), 4);
        refusals(&sim)
    };
    let schema = |reason: &str| [(ResultRefusal::Schema, reason.to_owned())];

    assert_eq!(refused(vec![]), schema("the plan has no step"));
    let long = vec!["x".repeat(1_000); 8];
    assert_eq!(
        refused(long),
        schema("the plan: 8025 bytes as JSON, at most 8000")
    );
}

/// Each mode of `investigator/1` reaches only the job that it is of.
#[test]
fn neither_investigator_takes_the_result_of_the_other() {
    let mut of_the_pr = looks_into();
    let (_, at) = red_investigator(&of_the_pr).unwrap();
    of_the_pr.start(at);
    let of_deaths = deaths::finding(&[deaths::entry(1, None)], "the task");
    let read = Some(attestation("task/T-1", &sha(4)));
    of_the_pr.input(result(at, of_deaths, read));
    let mut dead = Sim::ready_with(config_with_complex(None));
    dead.start_task(1);
    deaths::reach_the_cap(&mut dead, 1);
    let at = deaths::start_investigator(&mut dead);
    dead.input(result(at, red_finding(&plan("fixer"), HEAD), None));

    let schema = |reason: &str| (ResultRefusal::Schema, reason.to_owned());
    assert_eq!(
        refusals(&of_the_pr),
        [schema("mode \"deaths\", expected \"red\"")]
    );
    assert_eq!(refusals(&dead), [schema("missing field `classification`")]);
}

// ---------- a run that dies ----------

/// The rule for a task at its cap starts no investigator for an investigator.
#[test]
fn an_investigator_at_its_own_cap_waits_for_a_person() {
    let mut sim = looks_into();
    reaches_its_cap(&mut sim);
    sim.wait(Span::mins(30));

    assert_eq!(investigators(&sim), []);
    assert_eq!(rows(&sim).len(), 4);
    let (_, job) = (5, sim.state.tasks[&TaskId(5)].current_job.unwrap());
    let of_the_row = format!(
        "{job}: 3 counted deaths, and it looks into a red pull request itself, so nobody looks \
         into these. `core task unstick T-5 --reason <text>` starts a new run, which reads that \
         reason. `core task drop T-5 --reason <text>` ends the task and every repair of \
         acme/widgets#7 by the core"
    );
    let of_the_pr = way_out(&format!(
        "{} after 3 fix rounds and 1 of 2 investigators: T-5 looks into it, and does not go on by \
         itself",
        sha(4)
    ));
    assert_eq!(
        alerts(&sim),
        [
            (AlertKind::PrRed, of_the_pr.as_str()),
            (AlertKind::RelaunchCap, of_the_row.as_str()),
        ]
    );
}

#[test]
fn a_person_starts_a_blocked_investigator_again_or_ends_the_repairs() {
    let mut again = looks_into();
    reaches_its_cap(&mut again);
    let mut dropped = looks_into();
    reaches_its_cap(&mut dropped);

    again.input(unstick(5, "look at the lexer"));
    assert_eq!(alerts(&again), []);
    investigated(&mut again, &plan("fixer"), &sha(4));
    assert_eq!(dropped.state.admit(&drop_row(5)), Ok(()));
    dropped.input(drop_row(5));
    dropped.wait(Span::mins(30));

    assert_eq!(last_row(&again), (6, TaskKind::Fixer, sha(4), Some(1)));
    assert_eq!(rows(&dropped).len(), 4);
    let why = way_out(&format!(
        "{} after 3 fix rounds and 1 of 2 investigators: T-5 was dropped, so no other one starts",
        sha(4)
    ));
    assert_eq!(alerts(&dropped), [(AlertKind::PrRed, why.as_str())]);
}

/// A death that does not count starts the next run by itself, on the same row.
#[test]
fn a_lost_host_starts_the_investigator_again() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();
    sim.start(at);

    sim.input(death(at, Cause::RuntimeDropped));
    sim.wait(Span::mins(1));

    let (row, next) = red_investigator(&sim).unwrap();
    assert_eq!((row, next.job_id, next.attempt), (5, at.job_id, 2));
    assert_eq!(rows(&sim).len(), 4);
    assert_eq!(alerts(&sim), []);
}

/// A person starts T-1 between two runs of the investigator, which ends it. It
/// found nothing, and the count starts again all the same.
#[test]
fn a_run_of_the_owner_ends_an_investigator_that_waits() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();
    sim.start(at);
    slots(&mut sim, 0);
    sim.input(death(at, Cause::RuntimeDropped));
    assert!(matches!(sim.task_state(5), TaskState::Queued { .. }));

    sim.input(unstick(1, "I know why"));
    assert_eq!(sim.task_state(5), finished_by(1));
    slots(&mut sim, 1);
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, &sha(5)));
    show_red(&mut sim, &sha(5));

    assert_eq!(last_row(&sim), (6, TaskKind::Fixer, sha(5), None));
}

// ---------- what goes on beside it ----------

/// It has no run yet, because no slot is free.
fn waits_for_a_slot() -> Sim {
    let mut sim = pushed_three_times();
    slots(&mut sim, 0);
    show_red(&mut sim, &sha(4));
    assert_eq!(sim.task_state(5), queued(None));
    assert_eq!(alerts(&sim), []);
    sim
}

#[test]
fn an_investigator_that_waits_ends_with_what_it_is_for() {
    let nobody = TaskState::Done { finished_by: None };
    let reason = DropReason::PrClosed;
    let closed = TaskState::Dropped { reason };
    let after = |change: fn(&mut PrObserved)| {
        let mut sim = waits_for_a_slot();
        show(&mut sim, &sha(4), change);
        assert_eq!(red_investigator(&sim), None);
        sim.task_state(5)
    };

    assert_eq!(after(|_| {}), nobody);
    assert_eq!(after(|shown| shown.state = PrState::Merged), nobody);
    assert_eq!(after(|shown| shown.state = PrState::Closed), closed);
    let elsewhere: fn(&mut PrObserved) = |shown| {
        shown.state = PrState::Merged;
        shown.base = "release".into();
    };
    assert_eq!(after(elsewhere), closed);
}

/// One without a run does not count, so the next one is the first again.
#[test]
fn an_investigator_that_nobody_needs_any_more_uses_none_up() {
    let mut sim = waits_for_a_slot();
    show(&mut sim, &sha(4), |_| {});

    show_red(&mut sim, &sha(4));

    assert_eq!(last_row(&sim), (6, TaskKind::Investigator, sha(4), None));
    assert_eq!(
        sim.state.tasks[&TaskId(6)].title,
        "investigator 1 of acme/widgets#7"
    );
}

/// The host is told to stop the run, and the row ends with it.
#[test]
fn the_end_of_the_pull_request_stops_an_investigator_that_runs() {
    let ends = |change: fn(&mut PrObserved)| {
        let mut sim = looks_into();
        let (_, at) = red_investigator(&sim).unwrap();
        sim.start(at);
        let decisions = show(&mut sim, &sha(4), change);
        assert!(names(&decisions).contains(&"attempt.kill_ordered"));
        sim.input(death(at, Cause::Cancelled));
        assert_eq!(red_investigator(&sim), None);
        assert_eq!(investigators(&sim), []);
        let row = &sim.state.tasks[&TaskId(5)];
        let waits = sim.state.fix_waits_for(row).map(|wait| wait.to_string());
        (row.state.clone(), waits)
    };

    let reason = DropReason::PrClosed;
    assert_eq!(
        ends(|shown| shown.state = PrState::Closed),
        (TaskState::Dropped { reason }, None)
    );
    let until_main_is_green = "waits for the first new run on main".to_owned();
    assert_eq!(
        ends(|shown| shown.state = PrState::Merged),
        (TaskState::Running, Some(until_main_is_green))
    );
}

/// What T-1 can get now: the head that the lander armed, and the alert on the pull
/// request.
fn armed_or_told(sim: &mut Sim, sha: &str) -> (bool, Option<String>) {
    let is_arm = |event: &EventBody| event.type_name() == "lander.arm_requested";
    let from = sim.log.len();
    let shown = show(sim, sha, |_| {});
    if names(&shown).contains(&"job.created") {
        pass(sim, head(7, sha));
    }
    sim.wait(Span::mins(30));
    let armed = sim.log[from..].iter().any(|event| is_arm(&event.body));
    (armed, alert_on_the_pr(sim).map(str::to_owned))
}

/// The head that the run of T-5 vouches for.
fn vouched(sim: &Sim) -> Option<&str> {
    let job = &sim.state.jobs[&sim.state.tasks[&TaskId(5)].jobs[0]];
    job.attempts.last()?.reported_head_sha.as_deref()
}

/// The way out of an alert on a head that the lander refuses.
fn goes_on_from(why: &str) -> String {
    format!("{}, which goes on from that head", way_out(why))
}

/// A person pushes while the investigator works, and the run names that head, as it is
/// told to. Nobody vouches for it, so it lands only by a person, who hears of the
/// finding.
#[test]
fn a_head_that_a_person_pushed_beside_the_investigator_lands_by_no_finding() {
    for payload in [plan("fixer"), redesign()] {
        let mut red = looks_into();
        show_red(&mut red, &sha(9));
        let mut green = looks_into();

        let decisions = investigated(&mut red, &payload, &sha(9));
        investigated(&mut green, &payload, &sha(9));

        assert!(!names(&decisions).contains(&"pr.head_attested"));
        assert_eq!((rows(&red).len(), vouched(&red)), (4, None));
        let refused = goes_on_from(&format!(
            "P1 refuses {}: the last fix row, T-5, attested no head. `core judgment show V-1` \
             prints what the last investigator found",
            sha(9)
        ));
        assert_eq!(armed_or_told(&mut green, &sha(9)), (false, Some(refused)));
        assert_eq!(rows(&green).len(), 4);
        show_red(&mut red, &sha(9));
        let told = alert_on_the_pr(&red).unwrap();
        assert!(told.contains("`core judgment show V-1` prints"), "{told}");
        red.assert_replays();
    }
}

/// The round of the plan pushed a head, and a person another one after it. What the
/// investigator found was acted on, so the alert does not send the person there.
#[test]
fn an_alert_names_no_finding_that_a_round_came_after() {
    let mut sim = looks_into();
    investigated(&mut sim, &plan("fixer"), &sha(4));
    repair(&mut sim, &sha(5));

    let refused = goes_on_from(&format!(
        "P1 refuses {}: the last fix row, T-6, attested {}",
        sha(9),
        sha(5)
    ));
    assert_eq!(armed_or_told(&mut sim, &sha(9)), (false, Some(refused)));
}

/// Nothing puts a head that the merge queue took out twice back into it, so the alert
/// says how a person does.
#[test]
fn a_redesign_of_a_head_that_the_queue_took_out_says_how_it_goes_back() {
    let mut sim = taken_out_twice();

    investigated(&mut sim, &redesign(), &sha(4));

    let why = way_out(&format!(
        "{} after 3 fix rounds and 1 of 2 investigators: it needs a redesign, says V-1, and no \
         other repair starts by itself. The question to decide, in the words of the run: \
         \"{QUESTION}\". `core judgment show V-1` prints why. When the head needs no change, add \
         it to the merge queue on GitHub: the core does not do it again",
        sha(4)
    ));
    assert_eq!(alerts(&sim), [(AlertKind::PrQueueFailed, why.as_str())]);
}

/// A red head of a person gets no round, also when there is a plan.
#[test]
fn a_plan_is_not_carried_out_over_a_push_of_a_person() {
    for (named, attested) in [(sha(4), sha(4)), (sha(9), "no head".to_owned())] {
        let mut sim = looks_into();
        show_red(&mut sim, &sha(9));

        investigated(&mut sim, &plan("fixer"), &named);

        sim.wait(Span::mins(30));
        show_red(&mut sim, &sha(9));
        assert_eq!(rows(&sim).len(), 4);
        let why = way_out(&format!(
            "{} after 3 fix rounds and 1 of 2 investigators: none starts, because the last fix \
             row, T-5, attested {attested}. `core judgment show V-1` prints what the last \
             investigator found",
            sha(9)
        ));
        assert_eq!(alert_on_the_pr(&sim), Some(why.as_str()));
    }
}

/// Somebody pushed on top of the head that the run carried its plan out on. The run
/// names its own one, so its result is refused, and the next run looks at the rest.
#[test]
fn a_push_on_top_of_the_plan_that_was_carried_out_is_no_part_of_it() {
    let mut sim = looks_into();
    let (_, at) = red_investigator(&sim).unwrap();
    sim.start(at);
    let on_top = Some(attestation("task/T-1", &sha(9)));

    sim.input(result(at, red_finding(&plan("self"), &sha(5)), on_top));

    let refused = format!(
        "result names task/T-1 at {}, the daemon attested task/T-1 at {}",
        sha(5),
        sha(9)
    );
    assert_eq!(refusals(&sim), [(ResultRefusal::UnattestedHead, refused)]);
    assert_eq!(armed_or_told(&mut sim, &sha(9)), (false, None));
}

/// With the hand-off `self` a run vouches for the head that it names, also for what
/// it merged into it, as a fixer does.
#[test]
fn a_run_that_took_the_push_of_a_person_into_its_own_vouches_for_both() {
    let mut sim = looks_into();
    show_red(&mut sim, &sha(9));

    investigated(&mut sim, &plan("self"), &sha(5));

    assert_eq!(vouched(&sim), Some(sha(5).as_str()));
    assert_eq!(armed_or_told(&mut sim, &sha(5)), (true, None));
}

/// Nothing starts under it (user, 2026-12-25).
#[test]
fn a_hard_stop_holds_the_investigator() {
    let mut sim = pushed_three_times();
    sim.input(stop(StopScope::Hard));

    show_red(&mut sim, &sha(4));
    sim.wait(Span::mins(30));
    let held = sim.state.tasks[&TaskId(5)].held.clone();
    let under_it = red_investigator(&sim);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Hard,
    }));

    assert!(
        matches!(
            held.map(|held| held.binding),
            Some(Binding::Stop {
                scope: StopScope::Hard,
                ..
            })
        ),
        "the row says what holds it"
    );
    assert_eq!(under_it, None);
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));
    sim.assert_no_launch_under_a_hard_stop();
}

#[test]
fn a_stop_on_the_repairs_holds_the_investigator_back_and_says_so() {
    let mut sim = pushed_three_times();
    sim.input(stop(StopScope::Repairs));

    show_red(&mut sim, &sha(4));
    let under_it = (rows(&sim).len(), alerts(&sim).len());
    let why = way_out(&left(
        &sha(4),
        3,
        "an investigator starts after the end of the `repairs` STOP",
    ))
    .replacen(
        ". `core task unstick T-1 --reason <text>` starts a run of T-1",
        "",
        1,
    );
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, why.as_str())]);
    sim.input(EventBody::StopCleared(StopCleared {
        scope: StopScope::Repairs,
    }));

    assert_eq!(under_it, (3, 1));
    assert_eq!(last_row(&sim), (5, TaskKind::Investigator, sha(4), None));
    assert_eq!(alerts(&sim), []);
}

#[test]
fn a_stop_on_the_repairs_holds_the_round_of_a_plan_back_and_names_the_plan() {
    let mut sim = looks_into();
    sim.input(stop(StopScope::Repairs));

    investigated(&mut sim, &plan("fixer"), &sha(4));

    assert_eq!(rows(&sim).len(), 4);
    let why = way_out(&format!(
        "{} after 3 fix rounds and 1 of 2 investigators: a fix round for the plan of V-1 starts \
         after the end of the `repairs` STOP",
        sha(4)
    ));
    assert_eq!(alerts(&sim), [(AlertKind::PrRed, why.as_str())]);
}

/// An older config names no runtime for `tiers.complex`.
#[test]
fn an_investigator_without_a_runtime_for_its_tier_says_so() {
    let mut sim = pushed_three_times();
    sim.boot(config(None));

    show_red(&mut sim, &sha(4));

    let task_id = TaskId(5);
    let row = Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Task { task_id },
        detail: "`tiers.complex` names no runtime".into(),
    };
    assert_eq!(sim.task_state(5), queued(None));
    assert!(sim.state.alerts.contains(&row), "{:?}", sim.state.alerts);

    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    show_red(&mut sim, &sha(4));

    assert!(!sim.state.alerts.contains(&row));
    assert_eq!(red_investigator(&sim).map(|(row, _)| row), Some(5));
}

/// A result of a red one counts for the size of its own class.
#[test]
fn the_two_investigators_have_classes_of_their_own() {
    let sim = looks_into();
    let class = sim.state.tasks[&TaskId(5)].class();

    assert_eq!(class.kind, JobKind::RedInvestigator);
    assert_ne!(class.kind, JobKind::Investigator);
}

/// The text of a refusal is stored, so it never changes for a payload.
#[test]
fn each_fault_of_a_red_result_has_its_text() {
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut payload = red_finding(&plan("fixer"), HEAD);
        change(&mut payload);
        result::parse_red_investigation(&payload).unwrap_err()
    };
    let with = |name: &'static str, value: Value| {
        refused(&move |whole: &mut Value| whole["payload"][name] = value.clone())
    };
    let step = |steps: Value| with("plan", json!({"steps": steps, "handoff": "fixer"}));

    assert_eq!(
        refused(&|whole| whole["kind"] = json!("fixer")),
        "kind \"fixer\", expected \"investigator\""
    );
    assert_eq!(
        refused(&|whole| whole["schema"] = json!("investigator/2")),
        "schema \"investigator/2\", expected \"investigator/1\""
    );
    assert_eq!(with("mode", Value::Null), "`mode` is missing");
    assert_eq!(
        with("mode", json!("deaths")),
        "mode \"deaths\", expected \"red\""
    );
    assert_eq!(
        with("verdict", json!("task")),
        "`verdict` \"task\", expected plan or needs-redesign"
    );
    assert_eq!(
        with("verdict", json!("needs-redesign")),
        "`redesign_question` is missing"
    );
    assert_eq!(with("plan", Value::Null), "`plan` is missing");
    assert_eq!(step(json!([])), "the plan has no step");
    assert_eq!(step(json!("do it")), "`steps` is not a list of texts");
    assert_eq!(step(json!(["a", " \n"])), "step 2 of the plan is empty");
    assert_eq!(
        step(json!(vec!["a"; 21])),
        "the plan has 21 steps, at most 20"
    );
    assert_eq!(
        step(json!(["é".repeat(1_001)])),
        "step 1 of the plan has 1001 characters, at most 1000"
    );
    assert_eq!(
        with("plan", json!({"steps": ["a"], "handoff": "me"})),
        "`handoff` \"me\", expected fixer or self"
    );
    assert_eq!(with("root_cause", json!("")), "root_cause is empty");
    assert_eq!(with("branch", Value::Null), "`branch` is missing");
    assert_eq!(
        with("branch", json!({"name": "task/T-1"})),
        "`head_sha` is missing"
    );
    let largest = json!({"steps": vec!["é".repeat(1_000); 20], "handoff": "self"});
    let mut payload = red_finding(&json!({"verdict": "plan"}), HEAD);
    payload["payload"]["plan"] = largest;
    let read = result::parse_red_investigation(&payload).unwrap();
    let result::RedVerdict::Plan { steps, handoff } = read.verdict else {
        panic!("{:?}", read.verdict);
    };
    assert_eq!((steps.len(), handoff), (20, Handoff::Itself));
}

/// The core makes no such row, and a log could hold one all the same.
#[test]
fn a_result_of_a_row_that_names_no_pull_request_is_refused() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut row = task(1, Priority::P0);
    row.kind = TaskKind::Investigator;
    sim.input(EventBody::TaskCreated(row));
    let at = sim.current(1);
    sim.start(at);

    let read = Some(attestation("task/T-1", HEAD));
    sim.input(result(at, red_finding(&redesign(), HEAD), read));

    let reason = "T-1 looks into no pull request".to_owned();
    assert_eq!(refusals(&sim), [(ResultRefusal::Schema, reason)]);
}
