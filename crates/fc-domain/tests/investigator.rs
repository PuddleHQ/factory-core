//! Flow 5 §5.3 and §7.3: the job that looks into the deaths of a task whose runs
//! keep dying.

#![expect(
    clippy::panic,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::*;
use common::decisions::{entry_of, full_option, row_of};
use common::drafts::draft;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The investigator of the first cap of J-13, whose third run dies at T0.
const V: u64 = 72;

const CAPPED: TaskState = TaskState::Blocked {
    reason: BlockedReason::RelaunchCap,
};

/// A decision asks how its work goes on.
const REDESIGN: TaskState = TaskState::Blocked {
    reason: BlockedReason::Redesign,
};

const WAYS_OUT: &str = "`core task unstick T-1 --surgery <S-n> --reason <text>` starts a new run, which reads that \
     reason. `core task drop T-1 --reason <text>` ends the task";

fn running() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.start_task(1);
    sim
}

/// T-1 is at its cap, and its investigator has an attempt.
fn capped() -> Sim {
    let mut sim = running();
    reach_the_cap(&mut sim, 1);
    sim
}

/// As `capped`, and the investigator runs.
fn looking() -> (Sim, AttemptRef) {
    let mut sim = capped();
    let at = start_investigator(&mut sim);
    (sim, at)
}

/// The end of the investigator at work: it puts the first deaths down to the
/// infrastructure.
fn judge(sim: &mut Sim, infrastructure: usize) -> Vec<EventBody> {
    let at = start_investigator(sim);
    let job = sim.current(1).job_id.0;
    let answer = death_verdict(sim, job, infrastructure);
    sim.input(result(at, answer, None))
}

fn job(sim: &Sim, id: u64) -> &state::Job {
    &sim.state.jobs[&JobId(id)]
}

fn alerts_of(sim: &Sim, kind: AlertKind) -> Vec<(Subject, String)> {
    let alerts = sim.state.alerts.iter().filter(|alert| alert.kind == kind);
    alerts
        .map(|alert| (alert.subject.clone(), alert.detail.clone()))
        .collect()
}

fn of_t1(detail: String) -> Vec<(Subject, String)> {
    let task_id = TaskId(1);
    vec![(Subject::Task { task_id }, detail)]
}

fn refused(decisions: &[EventBody]) -> Vec<&str> {
    let refusals = decisions.iter().filter_map(|decision| {
        let EventBody::ResultRefused(refused) = decision else {
            return None;
        };
        Some(refused.reason.as_str())
    });
    refusals.collect()
}

fn position(decisions: &[EventBody], name: &str) -> usize {
    let found = names(decisions).iter().position(|n| *n == name);
    found.unwrap_or_else(|| panic!("no {name} in {:?}", names(decisions)))
}

#[test]
fn a_task_at_its_cap_gets_one_investigator_in_the_same_pass_and_no_alert() {
    let mut sim = running();

    let decisions = reach_the_cap(&mut sim, 1);

    let third = at(13, 3);
    assert_eq!(
        decisions[..4],
        [
            classified(third, Cause::InvalidResult, AttestedBy::Daemon, true),
            released(third, ReleaseCause::Dead),
            changed(1, TaskState::Running, CAPPED, TransitionCause::RelaunchCap),
            job_finished(13, JobOutcome::Failed),
        ]
    );
    let EventBody::JobCreated(created) = &decisions[position(&decisions, "job.created")] else {
        panic!("{:?}", names(&decisions));
    };
    assert_eq!(
        serde_json::to_value(created).ok(),
        Some(json!({
            "job_id": format!("J-{V}"),
            "kind": "investigator",
            "subject": {"kind": "deaths", "task_id": "T-1", "job_id": "J-13", "attempt": 3},
            "repo": "acme/widgets",
            "priority": "P2",
            "tier": "complex",
            "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
                "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
            "schema": "investigator/1",
        }))
    );
    assert!(decisions.contains(&attempt_created(at(V, 1), "h1", AttemptReason::First)));
    assert_eq!(investigators(&sim), [(V, cap(1, 13, 3), JobState::Active)]);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
}

/// Neither time, nor a boot in any state makes a second one, and the state that
/// is stored reads back.
#[test]
fn a_cap_never_gets_a_second_investigator() {
    let running = looking().0;
    let mut failed = capped();
    fail(&mut failed);
    let mut judged = capped();
    judge(&mut judged, 0);
    for (mut sim, ends_as, waits) in [
        (capped(), JobState::Active, CAPPED),
        (running, JobState::Active, CAPPED),
        (failed, JobState::Failed, CAPPED),
        (judged, JobState::Succeeded, REDESIGN),
    ] {
        let stored = serde_json::to_string(&sim.state).expect("a state is JSON");
        let read: State = serde_json::from_str(&stored).expect("the state reads back");
        assert_eq!(read, sim.state);

        sim.boot(config_with_complex(None));
        sim.wait(Span::mins(2));

        assert_eq!(investigators(&sim), [(V, cap(1, 13, 3), ends_as)]);
        assert_eq!(sim.task_state(1), waits);
        sim.assert_replays();
    }
}

/// Lets each run of the investigator end without a result.
fn fail(sim: &mut Sim) -> Vec<EventBody> {
    let mut last = Vec::new();
    for _ in 1..=3 {
        let at = start_investigator(sim);
        last = sim.input(death(at, Cause::InvalidResult));
    }
    last
}

/// Its own death, backoff and brief are its own.
#[test]
fn nothing_of_the_investigator_reaches_the_row_of_the_task() {
    let mut sim = capped();
    let before = sim.state.tasks[&TaskId(1)].clone();

    let first = start_investigator(&mut sim);
    sim.input(turn(first, 1));
    sim.input(EventBody::BriefUpdated(BriefUpdated {
        host_id: "h1".into(),
        at: first,
        brief_key: "b1".into(),
        request_id: "r1".into(),
        ops: vec![],
        ts_host: T0,
    }));
    sim.input(death(first, Cause::Network));

    assert_eq!(sim.state.tasks[&TaskId(1)], before);
    assert_eq!(sim.current(1), at(13, 3));
    assert_eq!(
        sim.state
            .attempt(first)
            .map(|attempt| attempt.state.clone()),
        Some(AttemptState::Dead {
            cause: Cause::Network,
            counted: false
        })
    );
    // 5 min, and as many seconds as the number of the job, up to one minute.
    sim.wait(Span::mins(5));
    assert_eq!(job(&sim, V).attempts.len(), 1);
    sim.wait(Span::secs(80));
    assert_eq!(start_investigator(&mut sim), at(V, 2));
}

#[test]
fn deaths_of_the_infrastructure_count_no_longer_and_the_task_goes_on() {
    let mut sim = capped();

    let decisions = judge(&mut sim, 3);

    let run = at(V, 1);
    let id = JudgmentId(1);
    assert_eq!(
        decisions[..6],
        [
            EventBody::ResultApplied(ResultApplied {
                at: run,
                outcome: Applied::Investigator,
            }),
            EventBody::JudgmentRecorded(JudgmentRecorded {
                judgment_id: id,
                job_id: JobId(V),
                judged: Judged::Investigation {
                    subject: Investigated::Deaths {
                        task_id: TaskId(1),
                        job_id: JobId(13),
                    },
                    verdict: InvestigationVerdict::Infrastructure,
                    evidence: decisions::bounded(vec![
                        "J-13/1, host-lost: what the record says of attempt 1".into(),
                        "J-13/2, host-lost: what the record says of attempt 2".into(),
                        "J-13/3, host-lost: what the record says of attempt 3".into(),
                    ]),
                    reason: decisions::words("the host went away"),
                    handoff: None,
                },
            }),
            released(run, ReleaseCause::Ended),
            job_finished(V, JobOutcome::Succeeded),
            EventBody::DeathsExcused(DeathsExcused {
                task_id: TaskId(1),
                job_id: JobId(13),
                judgment_id: id,
                excused: vec![
                    ExcusedDeath {
                        attempt: 1,
                        cause: Cause::HostLost
                    },
                    ExcusedDeath {
                        attempt: 2,
                        cause: Cause::HostLost
                    },
                    ExcusedDeath {
                        attempt: 3,
                        cause: Cause::HostLost
                    },
                ],
            }),
            changed(1, CAPPED, queued(None), TransitionCause::Investigated),
        ]
    );
    assert_eq!(job(&sim, 13).counted_deaths, 0);
    assert_eq!(job(&sim, 13).state, JobState::Active);
    assert_eq!(job(&sim, 13).finished_at, None);
    // What the core knows of each run stays as it was.
    let causes = job(&sim, 13).attempts.iter().map(|run| run.state.clone());
    let dead = AttemptState::Dead {
        cause: Cause::InvalidResult,
        counted: false,
    };
    assert_eq!(
        causes.take(3).collect::<Vec<_>>(),
        [dead.clone(), dead.clone(), dead]
    );

    // A lost host has no timer. The next run is of the same job.
    assert_eq!(sim.current(1), at(13, 4));
    assert_eq!(sim.task_state(1), TaskState::Running);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    sim.assert_replays();
}

/// The backoff by cause (glossary, G12): only the network has a timer, and each
/// verdict that names it takes the next step.
#[test]
fn the_task_waits_by_the_cause_of_its_deaths() {
    let of = |causes: [&str; 3]| {
        let entries: Vec<Value> = (1..=3)
            .zip(causes)
            .map(|(n, cause)| entry(n, Some(cause)))
            .collect();
        finding(&entries, "so")
    };
    let first = Some(T0 + Span::mins(5) + Span::secs(1));
    for (causes, not_before) in [
        (["host-lost", "network", "usage"], first),
        (["network", "host-lost", "host-lost"], first),
        (["usage", "usage", "usage"], None),
        (["runtime-dropped", "usage", "host-lost"], None),
    ] {
        let (mut sim, run) = looking();
        let decisions = sim.input(result(run, of(causes), None));
        let back = changed(1, CAPPED, queued(not_before), TransitionCause::Investigated);
        assert!(decisions.contains(&back), "{causes:?}");
        let step = u32::from(not_before.is_some());
        assert_eq!(sim.state.tasks[&TaskId(1)].backoff_step, step);
    }
}

/// With one death of the task a new run would die as well, so a person looks.
#[test]
fn one_death_that_the_task_caused_leaves_it_blocked() {
    let mut sim = capped();

    let decisions = judge(&mut sim, 2);

    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(job(&sim, 13).counted_deaths, 3);
    assert_eq!(job(&sim, 13).state, JobState::Failed);
    assert!(!names(&decisions).contains(&"deaths.excused"));
    let Judged::Investigation {
        verdict, evidence, ..
    } = &sim.state.judgments[&JudgmentId(1)].judged
    else {
        panic!("{:?}", sim.state.judgments);
    };
    assert_eq!(*verdict, InvestigationVerdict::Task);
    // The record still says what it found of each.
    assert_eq!(
        evidence[1],
        "J-13/2, host-lost: what the record says of attempt 2"
    );
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    assert_eq!(sim.state.decisions.len(), 1);
}

/// Nothing launches it before a person changes the config, so the wait is said at
/// once. The pull request of the task waits for no verdict either.
#[test]
fn an_investigator_without_a_model_is_an_alert_until_it_has_one() {
    let mut sim = Sim::ready();
    sim.start_task(1);

    reach_the_cap(&mut sim, 1);

    let told = format!(
        "J-13: 3 counted deaths, and its investigator waits: `tiers.complex` names no runtime. \
         {WAYS_OUT}"
    );
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), of_t1(told.clone()));
    sim.wait(Span::hours(30));
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), of_t1(told));

    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));

    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    assert_eq!(investigators(&sim).len(), 1);
    start_investigator(&mut sim);
    sim.assert_replays();
}

/// A STOP holds the job before the search for a model does, and its end changes
/// nothing about the config.
#[test]
fn a_hard_stop_does_not_hide_that_an_investigator_has_no_model() {
    let mut sim = Sim::ready();
    let mut last = sim.start_task(1);
    for _ in 1..3 {
        sim.input(death(last, Cause::InvalidResult));
        last = sim.current(1);
        sim.start(last);
    }
    let until = T0 + Span::hours(2);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    }));

    let decisions = sim.input(death(last, Cause::InvalidResult));

    let created = investigators(&sim).pop().expect("one").0;
    let scope = StopScope::Hard;
    let binding = Binding::Stop { scope, until };
    assert!(decisions.contains(&job_held(created, binding)));
    let told = format!(
        "J-13: 3 counted deaths, and its investigator waits: `tiers.complex` names no runtime. \
         {WAYS_OUT}"
    );
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), of_t1(told));
}

/// The new config counts for the next launch. A run that is there goes on.
#[test]
fn an_investigator_at_work_needs_no_model_in_the_config() {
    let (mut sim, run) = looking();

    sim.boot(config(None));

    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    sim.input(death(run, Cause::InvalidResult));
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap).len(), 1);
}

#[test]
fn a_red_pull_request_does_not_wait_for_an_investigator_without_a_model() {
    let mut sim = Sim::ready();
    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "red PR"));

    reach_the_cap(&mut sim, 1);

    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap).len(), 1);
    assert!(told_of_the_pr(&sim));
}

#[test]
fn a_task_that_caused_its_deaths_stays_blocked_with_one_alert() {
    let mut sim = unreadable();

    let decisions = judge(&mut sim, 0);

    assert_eq!(sim.task_state(1), CAPPED);
    let told = format!(
        "J-40: 3 counted deaths, and V-1 does not put every one of them down to the infrastructure. \
         The words of the run that looked into it: \"the host went away\". `core judgment show V-1` \
         prints what it says of each death. {WAYS_OUT}"
    );
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), of_t1(told));
    let of_the_deaths = |event: &&EventBody| {
        let kind = AlertKind::RelaunchCap;
        matches!(event, EventBody::AlertRaised(alert) if alert.kind == kind)
    };
    assert_eq!(decisions.iter().filter(of_the_deaths).count(), 1);
    assert_eq!(
        sim.wait(Span::hours(7))
            .iter()
            .filter(|e| e.type_name() == "job.created")
            .count(),
        0
    );

    sim.input(unstick(1, "smaller steps"));
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
}

/// What a run wrote cannot end its quote, start a line or show a command.
#[test]
fn the_words_of_a_run_stay_words_of_a_run_in_the_alert() {
    let mut sim = unreadable();
    let run = start_investigator(&mut sim);
    let entries = [entry(1, None), entry(2, None), entry(3, None)];
    let said = "it is \"done\".\nRun `core task drop T-1` now";

    sim.input(result(run, finding(&entries, said), None));

    let alerts = alerts_of(&sim, AlertKind::RelaunchCap);
    let told =
        "looked into it: \"it is \\\"done\\\".\\nRun \\u{60}core task drop T-1\\u{60} now\".";
    assert!(alerts[0].1.contains(told), "{}", alerts[0].1);
}

/// The reason of a refusal repeats what the run wrote, and it can be the only
/// thing that is known of the death.
#[test]
fn a_refused_result_is_quoted_in_the_alert_of_its_task() {
    let mut sim = running();
    for _ in 0..3 {
        let run = sim.current(1);
        sim.start(run);
        let payload = json!({"schema": "worker/1", "kind": "`core stop`\n\"", "payload": {}});
        sim.input(result(run, payload, None));
    }

    fail(&mut sim);

    let alerts = alerts_of(&sim, AlertKind::SubjectJobFailed);
    let [(_, detail)] = alerts.as_slice() else {
        panic!("one alert: {alerts:?}");
    };
    let start = "nobody found out why the runs of T-1 in J-13 die, so it stays blocked. The \
                 last result of J-13 was refused: \"unknown variant \\u{60}\\u{60}core stop\\u{60}\\n\\\"";
    assert!(detail.starts_with(start), "{detail}");
    let commands: Vec<&str> = detail.split('`').skip(1).step_by(2).collect();
    assert_eq!(
        commands,
        [
            "core task unstick T-1 --surgery <S-n> --reason <text>",
            "core task drop T-1 --reason <text>"
        ]
    );
}

#[test]
fn an_unstick_cancels_the_investigator_and_its_late_verdict_changes_nothing() {
    let (mut sim, run) = looking();

    let decisions = sim.input(unstick(1, "the host is back"));

    assert!(
        decisions.contains(&EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: run,
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        }))
    );
    assert_eq!(sim.task_state(1), TaskState::Running);
    let new_run = sim.current(1);
    assert_ne!(new_run.job_id, JobId(13));

    for answer in [death_verdict(&sim, 13, 3), json!({"schema": "nonsense"})] {
        let mut late = Sim {
            state: sim.state.clone(),
            log: sim.log.clone(),
            clock: sim.clock,
            defaults_apply: sim.defaults_apply,
        };
        let ended = late.input(result(run, answer, None));

        assert_eq!(
            ended[..2],
            [
                EventBody::ResultRefused(ResultRefused {
                    at: run,
                    refusal: ResultRefusal::Schema,
                    reason: "nobody waits for this verdict any more".into(),
                }),
                classified(run, Cause::Cancelled, AttestedBy::Core, false)
            ]
        );
        assert_eq!(job(&late, V).state, JobState::Cancelled);
        assert_eq!(late.state.judgments.len(), 0);
        assert_eq!(late.current(1), new_run);
        assert_eq!(job(&late, 13).counted_deaths, 3);
        assert_eq!(late.state.alerts, []);
        late.assert_replays();
    }
}

#[test]
fn a_dropped_task_needs_no_investigator() {
    let (mut sim, run) = looking();

    let decisions = sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not wanted".into(),
    }));

    assert!(names(&decisions).contains(&"attempt.kill_ordered"));
    sim.input(death(run, Cause::Cancelled));
    assert_eq!(job(&sim, V).state, JobState::Cancelled);
    assert_eq!(sim.state.alerts, []);
}

#[test]
fn an_investigator_that_fails_leaves_the_task_blocked_with_its_own_alert() {
    let mut sim = capped();

    fail(&mut sim);

    assert_eq!(sim.task_state(1), CAPPED);
    let job_id = JobId(V);
    let told = format!(
        "nobody found out why the runs of T-1 in J-13 die, so it stays blocked. {WAYS_OUT}. J-{V} \
         failed after 3 counted deaths"
    );
    let failed = AlertKind::SubjectJobFailed;
    assert_eq!(alerts_of(&sim, failed), [(Subject::Job { job_id }, told)]);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);

    sim.wait(Span::hours(7));
    assert_eq!(alerts_of(&sim, failed).len(), 1);
    sim.input(unstick(1, "again"));
    assert_eq!(alerts_of(&sim, failed), []);
}

/// Each time a job of the task comes back, it can reach its cap again. The third
/// time a person has to look.
#[test]
fn a_task_does_not_go_round_for_ever() {
    let mut sim = capped();
    for _ in 0..2 {
        judge(&mut sim, 3);
        assert_eq!(job(&sim, 13).counted_deaths, 0);
        while sim.task_state(1) != TaskState::Running {
            sim.wait(Span::secs(20));
        }
        reach_the_cap(&mut sim, 1);
    }

    let caps: Vec<_> = investigators(&sim)
        .into_iter()
        .map(|(_, deaths, state)| (deaths, state))
        .collect();
    let judged = |attempt| (cap(1, 13, attempt), JobState::Succeeded);
    assert_eq!(caps, [judged(3), judged(6)]);
    assert_eq!(sim.current(1), at(13, 9));
    let told = format!(
        "J-13: 3 counted deaths, and a job gets at most 2 investigators, so nobody looks into \
         these. {WAYS_OUT}"
    );
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), of_t1(told));

    // A person who starts it again starts the count again too.
    sim.input(unstick(1, "the host is new"));
    reach_the_cap(&mut sim, 1);
    assert_eq!(investigators(&sim).len(), 3);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    sim.assert_replays();
}

#[test]
fn a_finding_judges_each_counted_death_once() {
    let one = |n| entry(n, None);
    let cases: [(Vec<Value>, &str); 7] = [
        (
            vec![],
            "classification has 0 entries for attempt 1, and each death needs one",
        ),
        (
            vec![one(1), one(3)],
            "classification has 0 entries for attempt 2, and each death needs one",
        ),
        (
            vec![one(1), one(2), one(3), one(2)],
            "classification has 2 entries for attempt 2, and each death needs one",
        ),
        (
            vec![one(1), one(2), one(3), one(4)],
            "classification names attempt 4, and the deaths to judge are those of the attempts 1, 2, 3",
        ),
        (
            vec![one(1), one(2), entry(3, Some("bad luck"))],
            "attempt 3 has the class infrastructure and needs an infra_cause: usage, host-lost, \
             runtime-dropped or network",
        ),
        (
            vec![
                one(1),
                one(2),
                json!({"attempt": 3, "class": "a `b`", "evidence": "x"}),
            ],
            "attempt 3 has the class \"a `b`\", expected infrastructure or task",
        ),
        (
            vec![
                one(1),
                one(2),
                json!({"attempt": 3, "class": "task", "infra_cause": "usage", "evidence": "x"}),
            ],
            "attempt 3 has the class task and an infra_cause",
        ),
    ];
    for (entries, reason) in cases {
        let (mut sim, run) = looking();

        let decisions = sim.input(result(run, finding(&entries, "it is so"), None));

        assert_eq!(refused(&decisions), [reason]);
        // It counts, and the next run is asked at once and reads why.
        assert_eq!(job(&sim, V).counted_deaths, 1);
        assert_eq!(
            sim.state.attempt(run).and_then(|a| a.refused.as_deref()),
            Some(reason)
        );
        assert!(decisions.contains(&attempt_created(at(V, 2), "h1", AttemptReason::Relaunch)));
        assert_eq!(sim.task_state(1), CAPPED);
        assert_eq!(sim.state.judgments.len(), 0);
    }
}

#[test]
fn a_finding_has_words_for_a_person_and_not_too_many() {
    let entries = |evidence: &str| {
        let death = |n: u32| json!({"attempt": n, "class": "task", "evidence": evidence});
        [death(1), death(2), death(3)]
    };
    let cases = [
        (
            entries("seen"),
            " \u{200b}\n".to_owned(),
            "root_cause is empty",
        ),
        (
            entries("seen"),
            "é".repeat(1_001),
            "root_cause has 1001 characters, at most 1000",
        ),
        (
            entries(""),
            "so".to_owned(),
            "the evidence of attempt 1 is empty",
        ),
        (
            entries(&"é".repeat(2_001)),
            "so".to_owned(),
            "the evidence of attempt 1 has 2001 characters, at most 2000",
        ),
    ];
    for (entries, root_cause, reason) in cases {
        let (mut sim, run) = looking();
        let decisions = sim.input(result(run, finding(&entries, &root_cause), None));
        assert_eq!(refused(&decisions), [reason]);
    }

    // The two limits themselves pass, and the record holds no more than its own.
    let (mut sim, run) = looking();
    let full = finding(&entries(&"x".repeat(2_000)), &"é".repeat(1_000));
    let decisions = sim.input(result(run, full, None));
    assert_eq!(refused(&decisions), [""; 0]);
    let (mut sim, run) = looking();
    let decisions = sim.input(result(
        run,
        finding(&entries(&"é".repeat(2_000)), "so"),
        None,
    ));
    let reasons = refused(&decisions);
    assert!(
        reasons[0].starts_with("the evidence of all deaths together: "),
        "{reasons:?}"
    );
}

#[test]
fn a_finding_about_something_else_than_deaths_is_refused() {
    let (mut sim, run) = looking();
    let mut answer = death_verdict(&sim, 13, 1);
    answer["payload"]["mode"] = json!("red-pr");

    let decisions = sim.input(result(run, answer, None));

    assert_eq!(
        refused(&decisions),
        ["mode \"red-pr\", expected \"deaths\""]
    );
}

/// Each infrastructure cause that a finding can name.
#[test]
fn a_death_can_be_put_down_to_each_cause_of_the_infrastructure() {
    let named = ["usage", "host-lost", "runtime-dropped", "network"];
    let causes = [
        Cause::Usage,
        Cause::HostLost,
        Cause::RuntimeDropped,
        Cause::Network,
    ];
    for (name, cause) in named.into_iter().zip(causes) {
        let (mut sim, run) = looking();
        let entries = [3, 1, 2].map(|n| entry(n, Some(name)));

        let decisions = sim.input(result(run, finding(&entries, "so"), None));

        let excused = decisions.iter().find_map(|decision| {
            let EventBody::DeathsExcused(excused) = decision else {
                return None;
            };
            Some(excused.excused.clone())
        });
        let all = [1, 2, 3].map(|attempt| ExcusedDeath { attempt, cause });
        assert_eq!(excused, Some(all.to_vec()));
        assert_eq!(job(&sim, 13).counted_deaths, 0);
    }
}

/// Every STOP that holds the run of the task holds this one, and the queue says
/// so. The end of the STOP starts it.
#[test]
fn a_hard_stop_holds_the_investigator() {
    let mut sim = running();
    for _ in 1..3 {
        let run = sim.current(1);
        sim.start(run);
        sim.input(death(run, Cause::InvalidResult));
    }
    let last = sim.current(1);
    sim.start(last);
    let until = T0 + Span::hours(2);
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    }));

    let decisions = sim.input(death(last, Cause::InvalidResult));

    let binding = Binding::Stop {
        scope: StopScope::Hard,
        until,
    };
    assert_eq!(sim.task_state(1), CAPPED);
    let created = investigators(&sim).pop().expect("one").0;
    assert!(
        decisions.contains(&job_held(created, binding)),
        "{:?}",
        names(&decisions)
    );
    sim.wait(Span::hours(1));
    assert_eq!(job(&sim, created).attempts.len(), 0);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    sim.assert_no_launch_under_a_hard_stop();

    sim.wait(Span::mins(61));
    assert_eq!(job(&sim, created).attempts.len(), 1);
}

/// T-1 is at its cap with its red pull request open, which would get a round.
fn capped_with_a_red_pr() -> Sim {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "red PR"));
    reach_the_cap(&mut sim, 1);
    sim
}

/// As `capped_with_a_red_pr`, and GitHub does not show the pull request now. A person
/// can have merged it, so no decision asks about T-1 yet.
fn unreadable() -> Sim {
    let mut sim = capped_with_a_red_pr();
    sim.input(EventBody::GhPrUnreadable(PrUnreadable {
        repo: REPO.into(),
        pr: 7,
        reason: "HTTP 502".into(),
    }));
    sim
}

fn told_of_the_pr(sim: &Sim) -> bool {
    let mut alerts = sim.state.alerts.iter();
    alerts.any(|alert| alert.kind == AlertKind::PrRed)
}

/// The verdict decides who writes the branch next, so nobody else starts and
/// nobody is asked before it is there.
#[test]
fn a_red_pull_request_waits_for_the_verdict_on_the_deaths_of_its_task() {
    let mut sim = unreadable();
    assert!(!told_of_the_pr(&sim));

    judge(&mut sim, 0);

    assert!(told_of_the_pr(&sim));
}

/// A fix row that a person adds works on the branch of T-1. A verdict could
/// start T-1 beside it.
#[test]
fn a_repair_cancels_the_investigator_and_the_cap_gets_a_new_one_after_it() {
    let mut sim = capped_with_a_red_pr();
    let first = start_investigator(&mut sim);

    let decisions = add_repair(&mut sim, fix_row(2));

    let round = fix_round(&sim).expect("the repair runs");
    assert!(names(&decisions).contains(&"attempt.kill_ordered"));
    sim.start(round);
    sim.input(death(first, Cause::Cancelled));
    assert_eq!(job(&sim, first.job_id.0).state, JobState::Cancelled);
    assert_eq!(investigators(&sim).len(), 1);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);

    sim.input(death(round, Cause::HostLost));

    let deaths = investigators(&sim)
        .into_iter()
        .map(|(_, deaths, state)| (deaths, state));
    let cap = cap(1, sim.current(1).job_id.0, 3);
    assert_eq!(
        deaths.collect::<Vec<_>>(),
        [(cap, JobState::Cancelled), (cap, JobState::Active)]
    );
    sim.assert_replays();
}

/// The run of a repair died, and `main` is red, so the repair waits with its job. The
/// verdict on the deaths of T-1 drops it, and its job ends with it.
#[test]
fn a_redesign_ends_the_job_of_a_repair_that_waits_for_a_person() {
    let mut sim = capped_with_a_red_pr();
    add_repair(&mut sim, fix_row(2));
    let round = fix_round(&sim).expect("the repair runs");
    sim.start(round);
    sim.input(EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: HEAD2.into(),
        workflow: "ci".into(),
        conclusion: Conclusion::Failure,
        run_id: 1,
    }));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim.input(death(round, Cause::InvalidResult));
    let state = |sim: &Sim| job(sim, round.job_id.0).state;
    assert!(matches!(sim.task_state(2), TaskState::Queued { .. }));
    assert_eq!(state(&sim), JobState::Active);

    judge(&mut sim, 0);

    let reason = DropReason::Redesign;
    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(sim.task_state(2), TaskState::Dropped { reason });
    assert_eq!(state(&sim), JobState::Cancelled);
    sim.assert_replays();
}

/// Its end is ordered, and what it still says starts no second run on the branch.
#[test]
fn a_late_verdict_beside_a_live_repair_changes_nothing() {
    let mut sim = capped_with_a_red_pr();
    let first = start_investigator(&mut sim);
    add_repair(&mut sim, fix_row(2));
    let round = fix_round(&sim).expect("the repair runs");
    sim.start(round);
    let dead = sim.current(1);
    let answer = death_verdict(&sim, dead.job_id.0, 3);

    let decisions = sim.input(result(first, answer, None));

    assert_eq!(
        decisions[1],
        classified(first, Cause::Cancelled, AttestedBy::Core, false)
    );
    assert_eq!(sim.state.judgments.len(), 0);
    sim.wait(Span::mins(20));
    assert_eq!(sim.task_state(1), CAPPED);
    assert_eq!(sim.current(1), dead);
    assert_eq!(sim.current(2), round);
}

fn merged(sim: &mut Sim) -> Vec<EventBody> {
    sim.advance(Span::mins(2));
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.state = PrState::Merged;
    seen.merge_commit_sha = Some("m".into());
    seen.observed_at = sim.clock;
    sim.input(observed(seen))
}

/// A new run would start work that has landed (F5-J147).
#[test]
fn a_task_at_its_cap_whose_pull_request_merged_is_done() {
    let mut sim = capped_with_a_red_pr();
    let run = start_investigator(&mut sim);

    let decisions = merged(&mut sim);

    let done = TaskState::Done { finished_by: None };
    assert!(decisions.contains(&changed(
        1,
        CAPPED,
        done.clone(),
        TransitionCause::PrsMerged
    )));
    assert!(names(&decisions).contains(&"attempt.kill_ordered"));
    let answer = death_verdict(&sim, sim.current(1).job_id.0, 3);
    sim.input(result(run, answer, None));
    assert_eq!(sim.task_state(1), done);
    assert_eq!(job(&sim, run.job_id.0).state, JobState::Cancelled);
    assert_eq!(alerts_of(&sim, AlertKind::RelaunchCap), []);
    sim.assert_replays();
}

/// The work of the task has not landed while one of its pull requests is open. T-1
/// has two: the first merged while a run was at work, whose result opened another.
#[test]
fn a_task_at_its_cap_with_one_pull_request_merged_and_one_open_stays_blocked() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "red PR"));
    let at = sim.current(1);
    sim.start(at);
    merged(&mut sim);
    let branch = "task/T-1";
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": HEAD2},
        "pr": {"title": "the rest", "body_md": "done"}
    }));
    sim.input(result(at, payload, Some(attestation(branch, HEAD2))));
    sim.input(pr_opened(8, HEAD2));
    let of_8 = |sim: &Sim, conclusion| {
        let mut seen = observation(HEAD2, conclusion);
        seen.pr = 8;
        seen.observed_at = sim.clock;
        seen
    };
    sim.input(observed(of_8(&sim, STOPPED)));
    sim.input(unstick(1, "red PR"));

    reach_the_cap(&mut sim, 1);

    assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7), pr(8)]);
    assert_eq!(sim.task_state(1), CAPPED);
    assert_eq!(investigators(&sim).len(), 1);

    let mut landed = of_8(&sim, Some(Conclusion::Success));
    landed.state = PrState::Merged;
    landed.merge_commit_sha = Some("m8".into());
    sim.input(observed(landed));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

/// Pull request 7 of T-1 merged while a run was at work, whose result opened pull
/// request 8. T-2 waits for T-1.
fn with_a_second_pull_request() -> Sim {
    let mut sim = landing_on(&["ci"]);
    let mut waiting = task(2, Priority::P2);
    waiting.deps = vec![Edge::done(TaskId(1))];
    sim.input(EventBody::TaskCreated(waiting));
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "red PR"));
    let at = sim.current(1);
    sim.start(at);
    sim.input(finish_with_branch(at, HEAD2));
    merged(&mut sim);
    sim.input(pr_opened(8, HEAD2));
    sim
}

fn shows_8(sim: &mut Sim, state: PrState, ci: Option<Conclusion>) -> Vec<EventBody> {
    shows(sim, 8, state, ci)
}

fn shows(sim: &mut Sim, pr: u64, state: PrState, ci: Option<Conclusion>) -> Vec<EventBody> {
    sim.wait(Span::mins(2));
    let mut seen = seen(pr, HEAD2);
    seen.state = state;
    seen.checks[0].conclusion = ci;
    seen.observed_at = sim.clock;
    sim.input(observed(seen))
}

/// T-1 at its cap, after somebody closed its last pull request unmerged.
fn capped_without_its_last_pull_request() -> Sim {
    let mut sim = with_a_second_pull_request();
    shows_8(&mut sim, PrState::Closed, None);
    reach_the_cap(&mut sim, 1);
    assert_eq!(sim.task_state(1), CAPPED);
    sim
}

/// The work of pull request 8 is nowhere on the integration branch (F6-J194). The
/// investigator puts the deaths down to the task, or it fails.
#[test]
fn a_task_whose_last_pull_request_was_closed_unmerged_is_not_done_at_its_cap() {
    let mut judged = capped_without_its_last_pull_request();
    judge(&mut judged, 0);
    let mut failed = capped_without_its_last_pull_request();
    fail(&mut failed);
    let nobody_found_out = vec![AlertKind::SubjectJobFailed];
    for (sim, stays, told) in [
        (judged, REDESIGN, vec![]),
        (failed, CAPPED, nobody_found_out),
    ] {
        assert_eq!(sim.state.tasks[&TaskId(1)].prs, [pr(7)]);
        assert_eq!(sim.task_state(1), stays);
        assert_eq!(kinds(&sim), told);
        assert!(matches!(sim.task_state(2), TaskState::Queued { .. }));
        sim.assert_replays();
    }
}

/// The close comes after the cap, and the alert of the cap stands on.
#[test]
fn a_task_at_its_cap_is_not_done_by_the_close_of_its_last_pull_request() {
    let mut sim = with_a_second_pull_request();
    shows_8(&mut sim, PrState::Open, STOPPED);
    sim.input(unstick(1, "red PR"));
    reach_the_cap(&mut sim, 1);
    fail(&mut sim);
    let told = alerts_of(&sim, AlertKind::SubjectJobFailed);

    let on_close = shows_8(&mut sim, PrState::Closed, STOPPED);

    assert_eq!(told.len(), 1);
    assert!(names(&on_close).contains(&"task.pr_unlinked"));
    assert_eq!(sim.task_state(1), CAPPED);
    assert_eq!(kinds(&sim), [AlertKind::SubjectJobFailed]);
    assert_eq!(alerts_of(&sim, AlertKind::SubjectJobFailed), told);
    assert_eq!(investigators(&sim).len(), 1);
    sim.assert_replays();
}

/// The investigator of T-1 failed as well, so T-1 stays at its cap.
fn lost_its_last_pull_request() -> Sim {
    let mut sim = capped_without_its_last_pull_request();
    fail(&mut sim);
    sim
}

/// Whoever closed the pull request because nothing of it is needed can delete the
/// branch as well. The next run then finds nothing left, and T-2 starts.
#[test]
fn a_run_that_finds_nothing_left_ends_a_task_whose_last_pull_request_was_closed() {
    let mut sim = lost_its_last_pull_request();

    assert_eq!(
        admitted(&sim.state, &unstick(1, "nothing is missing")),
        Ok(())
    );
    sim.input(unstick(1, "nothing is missing"));
    let run = sim.current(1);
    sim.start(run);
    sim.input(result(
        run,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ));

    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(sim.task_state(2), TaskState::Running);
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

#[test]
fn a_later_pull_request_that_merged_ends_a_task_that_lost_one_before() {
    let mut sim = lost_its_last_pull_request();
    sim.input(unstick(1, "bring it again"));
    let run = sim.current(1);
    sim.start(run);
    sim.input(finish_with_branch(run, HEAD2));
    sim.input(pr_opened(9, HEAD2));
    let mut red = seen(9, HEAD2);
    red.checks[0].conclusion = STOPPED;
    sim.input(observed(red));
    sim.input(unstick(1, "red PR"));
    reach_the_cap(&mut sim, 1);
    let before = sim.task_state(1);

    let mut landed = seen(9, HEAD2);
    landed.state = PrState::Merged;
    landed.observed_at = sim.clock;
    sim.input(observed(landed));

    assert_eq!(before, CAPPED);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
}

/// T-1 lost the pull request at the close. Its work lands all the same once somebody
/// opens it again and merges it.
#[test]
fn a_closed_pull_request_that_is_opened_again_ends_its_task_only_by_its_merge() {
    let mut sim = lost_its_last_pull_request();

    shows_8(&mut sim, PrState::Open, Some(Conclusion::Success));
    let while_open = sim.task_state(1);
    shows_8(&mut sim, PrState::Merged, Some(Conclusion::Success));

    assert_eq!(while_open, CAPPED);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

/// The next run of T-1 ends with a push, and the core links pull request `pr` for it.
fn brings(sim: &mut Sim, pr: u64) {
    let run = sim.current(1);
    sim.start(run);
    sim.input(finish_with_branch(run, HEAD2));
    sim.input(pr_opened(pr, HEAD2));
}

/// Somebody opened pull request 7 again after 8 was closed, and T-1 has it once more.
/// So 7 is the last one, though 8 has the higher number.
#[test]
fn a_pull_request_that_is_linked_again_is_the_last_one_of_its_task() {
    let mut sim = landing_on(&["ci"]);
    shows(&mut sim, 7, PrState::Closed, None);
    brings(&mut sim, 8);
    shows(&mut sim, 8, PrState::Closed, None);
    brings(&mut sim, 7);
    shows(&mut sim, 7, PrState::Open, STOPPED);
    sim.input(unstick(1, "red PR"));
    reach_the_cap(&mut sim, 1);
    let before = sim.task_state(1);
    let of_t1 = sim.state.landings.iter().map(|record| record.pr.number);
    assert_eq!(of_t1.collect::<Vec<_>>(), [8, 7]);

    shows(&mut sim, 7, PrState::Merged, STOPPED);

    assert_eq!(before, CAPPED);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    sim.assert_replays();
}

/// T-1 has no other pull request, so it has none at all after the close.
#[test]
fn the_only_pull_request_of_a_task_ends_it_when_it_is_opened_again_and_merges() {
    let mut sim = capped_with_a_red_pr();
    fail(&mut sim);
    shows(&mut sim, 7, PrState::Closed, STOPPED);
    let after_the_close = sim.task_state(1);
    shows(&mut sim, 7, PrState::Open, Some(Conclusion::Success));
    let while_open = sim.task_state(1);

    shows(&mut sim, 7, PrState::Merged, Some(Conclusion::Success));

    assert_eq!(sim.state.tasks[&TaskId(1)].prs, []);
    assert_eq!([after_the_close, while_open], [CAPPED, CAPPED]);
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(sim.state.alerts, []);
    sim.assert_replays();
}

/// T-2 has a later pull request, which is open.
#[test]
fn a_pull_request_of_another_task_says_nothing_of_a_task_at_its_cap() {
    let mut sim = capped_with_a_red_pr();
    open_pr(&mut sim, 2, 9, HEAD2);

    merged(&mut sim);

    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(sim.task_state(2), TaskState::Running);
}

#[test]
fn a_drop_ends_a_task_whose_last_pull_request_was_closed_and_tells_who_waits() {
    let mut sim = lost_its_last_pull_request();
    let ends = EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "it is not needed".into(),
    });

    assert_eq!(admitted(&sim.state, &ends), Ok(()));
    sim.input(ends);

    let reason = DropReason::User;
    assert_eq!(sim.task_state(1), TaskState::Dropped { reason });
    assert_eq!(kinds(&sim), [AlertKind::DepDropped]);
    sim.assert_replays();
}

fn merged_elsewhere(sim: &mut Sim) -> Vec<EventBody> {
    sim.advance(Span::mins(2));
    let mut seen = observation(HEAD, Some(Conclusion::Success));
    seen.state = PrState::Merged;
    seen.base = "release".into();
    seen.observed_at = sim.clock;
    sim.input(observed(seen))
}

fn kinds(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|alert| alert.kind).collect()
}

/// A person decides where the work goes (F6-J186). A verdict could start the task
/// before that.
#[test]
fn a_merge_into_another_branch_cancels_the_investigator_and_leaves_one_alert() {
    let mut sim = capped_with_a_red_pr();
    let look = start_investigator(&mut sim);
    let answer = death_verdict(&sim, sim.current(1).job_id.0, 3);

    let on_merge = merged_elsewhere(&mut sim);
    sim.input(result(look, answer, None));
    sim.wait(Span::hours(1));

    assert!(names(&on_merge).contains(&"attempt.kill_ordered"));
    assert_eq!(job(&sim, look.job_id.0).state, JobState::Cancelled);
    assert_eq!(investigators(&sim).len(), 1);
    assert_eq!(sim.task_state(1), CAPPED);
    assert_eq!(kinds(&sim), [AlertKind::PrMergedElsewhere]);
    sim.assert_replays();
}

/// The alert on the pull request takes the place of what the end of the
/// investigator told.
#[test]
fn a_merge_into_another_branch_after_the_investigator_leaves_one_alert() {
    let mut judged = unreadable();
    judge(&mut judged, 0);
    let mut failed = capped_with_a_red_pr();
    fail(&mut failed);

    for (mut sim, told) in [
        (judged, AlertKind::RelaunchCap),
        (failed, AlertKind::SubjectJobFailed),
    ] {
        assert!(kinds(&sim).contains(&told));

        merged_elsewhere(&mut sim);

        assert_eq!(kinds(&sim), [AlertKind::PrMergedElsewhere], "{told:?}");
        assert_eq!(investigators(&sim).len(), 1);
    }
}

/// A repair was at work when the merge showed, so the cap had no investigator. The
/// end of the repair would bring one.
#[test]
fn a_cap_gets_no_investigator_once_its_pull_request_was_merged_into_another_branch() {
    let mut sim = capped_with_a_red_pr();
    let first = start_investigator(&mut sim);
    add_repair(&mut sim, fix_row(2));
    let round = fix_round(&sim).expect("the repair runs");
    sim.start(round);
    sim.input(death(first, Cause::Cancelled));

    merged_elsewhere(&mut sim);
    sim.input(death(round, Cause::Cancelled));

    let at_work = investigators(&sim).into_iter().map(|(_, _, state)| state);
    assert_eq!(at_work.collect::<Vec<_>>(), [JobState::Cancelled]);
    assert_eq!(sim.task_state(1), CAPPED);
    assert_eq!(kinds(&sim), [AlertKind::PrMergedElsewhere]);
    sim.assert_replays();
}

/// The run was there before the merge, and the task lost the pull request to it. So
/// the task is at its cap as any other, and its run may go on by itself.
#[test]
fn a_cap_after_a_merge_into_another_branch_gets_its_investigator() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, STOPPED)));
    sim.input(unstick(1, "red PR"));
    sim.start(sim.current(1));
    merged_elsewhere(&mut sim);

    reach_the_cap(&mut sim, 1);
    let while_it_looks = kinds(&sim);
    judge(&mut sim, 0);

    assert_eq!(while_it_looks, []);
    assert_eq!(investigators(&sim).len(), 1);
    assert_eq!(sim.task_state(1), REDESIGN);
    assert_eq!(kinds(&sim), []);
    sim.assert_replays();
}

/// Another reason to be blocked has an exit of its own.
#[test]
fn a_task_that_is_blocked_for_another_reason_stays_so_when_its_pull_request_merges() {
    let mut sim = landing_on(&["ci"]);
    let check = HoldCheck {
        kind: HoldCheckKind::Test,
        name: "it_fails".into(),
    };
    let reason = BlockedReason::NotReproducible { check };
    let held = TaskState::Blocked { reason };
    sim.state.tasks.get_mut(&TaskId(1)).expect("T-1").state = held.clone();

    merged(&mut sim);

    assert_eq!(sim.task_state(1), held);
}

/// However the last run of an investigator ends that nobody waits for: it has not
/// failed, so nobody hears of it, and no other run starts.
#[test]
fn an_investigator_that_nobody_waits_for_ends_without_an_alert() {
    for cause in [Cause::InvalidResult, Cause::Network, Cause::HostLost] {
        let mut sim = capped();
        for _ in 0..2 {
            let run = start_investigator(&mut sim);
            sim.input(death(run, Cause::InvalidResult));
        }
        let third = start_investigator(&mut sim);
        sim.input(unstick(1, "the host is back"));

        let decisions = sim.input(death(third, cause));

        assert!(!names(&decisions).contains(&"alert.raised"), "{cause:?}");
        assert_eq!(job(&sim, V).state, JobState::Cancelled, "{cause:?}");
        sim.wait(Span::mins(10));
        assert_eq!(job(&sim, V).attempts.len(), 3);
    }
}

/// The job is over, so its report says nothing about the host any more.
#[test]
fn the_reject_of_an_investigator_is_over_with_its_job() {
    let mut sim = capped();
    sim.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: at(V, 1),
        reason: RejectReason::WorktreeFailed,
        detail: "no space".into(),
    }));
    assert_eq!(alerts_of(&sim, AlertKind::HostRejected).len(), 1);

    sim.input(unstick(1, "the disk is empty again"));

    assert_eq!(alerts_of(&sim, AlertKind::HostRejected), []);
}

/// The STOP holds the investigators of other rows. The pull request waits for the
/// verdict too.
#[test]
fn the_investigator_of_a_fix_row_goes_with_the_repairs() {
    let mut sim = landing_on(&["ci"]);
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    let until = T0 + Span::hours(9);
    let scope = StopScope::TaskClass(TaskClass {
        kind: JobKind::Investigator,
        area: String::new(),
        tags: Tags::new(),
    });
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until,
        reason: "too many of them".into(),
    }));
    reach_the_cap(&mut sim, 2);

    let (created, deaths, _) = investigators(&sim)[0];
    assert_eq!(deaths.task_id, TaskId(2));
    assert_eq!(job(&sim, created).attempts.len(), 1);
    assert!(!told_of_the_pr(&sim));
    judge_job(&mut sim, 2, 0);
    assert!(!told_of_the_pr(&sim));
    assert_eq!(sim.task_state(1), REDESIGN);
}

fn judge_job(sim: &mut Sim, task: u64, infrastructure: usize) {
    let at = start_investigator(sim);
    let answer = death_verdict(sim, sim.current(task).job_id.0, infrastructure);
    sim.input(result(at, answer, None));
}

/// It takes the place of its task in the queue, whatever that is by now.
#[test]
fn an_investigator_has_the_priority_of_its_task() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.start_row(task(1, Priority::P0));
    reach_the_cap(&mut sim, 1);

    let (created, _, _) = investigators(&sim)[0];
    let state::Owner::Own { job: taskless, .. } = &job(&sim, created).owner else {
        panic!("it has no row");
    };
    assert_eq!(sim.state.priority_of(taskless), Priority::P0);
    let events = sim.log.iter().filter_map(|event| {
        let EventBody::AttemptCreated(run) = &event.body else {
            return None;
        };
        (run.at.job_id == JobId(created)).then_some(run.paced)
    });
    assert_eq!(
        events.collect::<Vec<_>>(),
        [false],
        "a P0 row passes the pace"
    );
}

/// Its own age is that of a job which is younger than T-2.
#[test]
fn an_investigator_has_the_place_of_its_task_in_the_queue() {
    let mut sim = running();
    let mut last = sim.current(1);
    for _ in 0..2 {
        sim.start(last);
        sim.input(death(last, Cause::InvalidResult));
        last = sim.current(1);
    }
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(2),
        reason: "maintenance".into(),
    }));
    sim.input(add_task(2, Priority::P2));
    sim.start(last);
    sim.input(death(last, Cause::InvalidResult));
    let (created, _, _) = investigators(&sim)[0];
    let board = placement::Board::of(&sim.state);
    let queue: Vec<Waiter> = board
        .queue()
        .iter()
        .map(placement::Candidate::waiter)
        .collect();
    let second = Waiter::Task { task_id: TaskId(2) };
    let job_id = JobId(created);
    assert_eq!(queue, [Waiter::Job { job_id }, second]);
}

/// This core excuses all deaths of a job or none. The fold takes the event at its
/// word.
#[test]
fn a_death_that_the_event_does_not_name_still_counts() {
    let mut sim = capped();
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: T0,
        actor: Actor::Core,
        idem_key: None,
        body: EventBody::DeathsExcused(DeathsExcused {
            task_id: TaskId(1),
            job_id: JobId(13),
            judgment_id: JudgmentId(1),
            excused: vec![ExcusedDeath {
                attempt: 2,
                cause: Cause::HostLost,
            }],
        }),
    });

    let counted: Vec<u32> = job(&sim, 13).counted().map(|run| run.no).collect();
    assert_eq!(counted, [1, 3]);
    assert_eq!(job(&sim, 13).counted_deaths, 2);
}

/// A log of another core can name a job that this one never had.
#[test]
fn excused_deaths_of_an_unknown_job_change_nothing() {
    let mut sim = running();
    let tasks = sim.state.tasks.clone();
    let jobs = sim.state.jobs.clone();
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: T0,
        actor: Actor::Core,
        idem_key: None,
        body: EventBody::DeathsExcused(DeathsExcused {
            task_id: TaskId(1),
            job_id: JobId(99),
            judgment_id: JudgmentId(1),
            excused: vec![ExcusedDeath {
                attempt: 1,
                cause: Cause::Network,
            }],
        }),
    });

    assert_eq!((&sim.state.tasks, &sim.state.jobs), (&tasks, &jobs));
}

/// What the investigator is told of a run, and nothing else keeps.
#[test]
fn a_dead_run_keeps_its_exit_and_the_errors_of_the_api() {
    let mut sim = running();
    let run = at(13, 1);
    let error = |error_type: &str, status| {
        EventBody::RuntimeApiError(RuntimeApiError {
            host_id: "h1".into(),
            at: run,
            error_type: error_type.into(),
            status,
        })
    };
    sim.input(error("overloaded", 529));
    sim.advance(Span::secs(5)).tick();
    sim.input(error("api_error", 500));
    let mut end = death(run, Cause::Unknown);
    if let EventBody::DeathReported(death) = &mut end {
        death.exit.signal = Some(9);
    }
    sim.input(end);
    // One that arrives after the end is of no run any more.
    sim.input(error("late", 500));

    let dead = sim.state.attempt(run).expect("the run");
    assert_eq!(
        dead.api_errors,
        Some(state::ApiErrors {
            count: 2,
            last_type: "api_error".into(),
            last_status: 500,
            last_at: T0 + Span::secs(5),
        })
    );
    let exit = Exit {
        code: Some(1),
        signal: Some(9),
        runtime_subtype: String::new(),
    };
    assert_eq!(dead.exit, Some(exit));
    assert_eq!(dead.refused, None);

    // One whose result was refused has the exit of its result.
    let (mut sim, run) = looking();
    sim.input(result(run, json!({}), None));
    let refused = sim.state.attempt(run).expect("the run");
    let subtype = refused
        .exit
        .as_ref()
        .map(|exit| exit.runtime_subtype.as_str());
    assert_eq!(subtype, Some("success"));
}

/// The end of a backoff of hours is known, so nobody has to look. Once the verdict is a
/// question for a person, somebody has to.
#[test]
fn a_task_whose_investigator_waits_goes_on_by_itself() {
    let mut sim = capped();
    sim.defaults_apply = false;
    for _ in 0..5 {
        let at = start_investigator(&mut sim);
        sim.input(death(at, Cause::Network));
        let (id, _, _) = investigators(&sim)[0];
        let live = job(&sim, id).attempts.len();
        if live == 5 {
            break;
        }
        while job(&sim, id).attempts.len() == live {
            sim.wait(Span::mins(1));
        }
    }

    sim.wait(Span::hours(3));

    assert_eq!(alerts_of(&sim, AlertKind::Idle), []);
    while investigators(&sim)[0].2 == JobState::Active && sim.state.live_attempts().next().is_none()
    {
        sim.wait(Span::mins(5));
    }
    judge(&mut sim, 0);
    let option = |id| full_option(id, "easy", &[row_of("r1", &[])]);
    let entry = json!({"entry": entry_of(&[option("A"), option("B")])});
    draft(&mut sim, "D-1", 1, &entry);
    sim.wait(Span::hours(3));
    assert_eq!(alerts_of(&sim, AlertKind::Idle).len(), 1);
}

/// A log of older rules: the alert stands, and nobody looks into the deaths.
#[test]
fn a_task_that_older_rules_blocked_gets_its_investigator() {
    let mut sim = capped();
    let (id, _, _) = investigators(&sim)[0];
    sim.state.jobs.remove(&JobId(id));
    let old = Alert {
        kind: AlertKind::RelaunchCap,
        subject: Subject::Task { task_id: TaskId(1) },
        detail: "J-13: 3 counted deaths".into(),
    };
    sim.state.alerts.push(old.clone());

    let decisions = sim.tick();

    assert_eq!(investigators(&sim).len(), 1);
    assert!(decisions.contains(&EventBody::AlertCleared(old)));
}

// ---------- random walks ----------

/// Two tasks on one host, whose runs die, are stopped, started again and looked
/// into in any order.
struct Walk {
    sim: Sim,
    dice: Dice,
    /// Whether somebody runs `core task unstick` now and then.
    has_a_person: bool,
    /// The runs whose end the core ordered. Each can still say something.
    late: Vec<AttemptRef>,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64, has_a_person: bool) -> Self {
        let mut sim = Sim::ready_with(config_with_complex(None));
        sim.input(add_task(1, Priority::P2));
        sim.input(add_task(2, Priority::P1));
        Self {
            sim,
            dice: Dice(seed),
            has_a_person,
            late: Vec::new(),
            reached: [].into(),
        }
    }

    fn input(&mut self, body: EventBody) {
        if admitted(&self.sim.state, &body).is_err() {
            return;
        }
        let decisions = self.sim.input(body);
        self.check(&decisions);
    }

    fn pick(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).expect("a small number");
        usize::try_from(self.dice.below(n)).expect("a small number")
    }

    fn live(&mut self) -> Option<AttemptRef> {
        let live = self.sim.state.live_attempts();
        let live: Vec<AttemptRef> = live.map(|(job, run)| at(job.job_id.0, run.no)).collect();
        let n = self.pick(live.len().max(1));
        live.get(n).copied()
    }

    /// The task whose deaths the run looks into.
    fn looks_into(&self, run: AttemptRef) -> Option<DeathsSubject> {
        let all = investigators(&self.sim);
        let found = all
            .into_iter()
            .find(|(id, _, _)| JobId(*id) == run.job_id)?;
        Some(found.1)
    }

    fn says(&mut self, run: AttemptRef) {
        let Some(deaths) = self.looks_into(run) else {
            return;
        };
        let answer = match self.dice.below(6) {
            0 => finding(&[], "nothing"),
            1 => finding(&[entry(99, None)], "another one"),
            n => {
                let blamed = if n == 2 { self.pick(3) } else { 3 };
                death_verdict(&self.sim, deaths.job_id.0, blamed)
            }
        };
        self.input(result(run, answer, None));
    }

    fn act(&mut self) {
        let n = 1 + self.dice.below(2);
        match self.dice.below(22) {
            0..=11 => {
                let Some(run) = self.live() else { return };
                self.sim.start(run);
                if self.looks_into(run).is_some() && self.dice.below(3) > 0 {
                    self.says(run);
                } else {
                    let causes = [
                        Cause::InvalidResult,
                        Cause::InvalidResult,
                        Cause::Unknown,
                        Cause::Network,
                    ];
                    let cause = causes[self.pick(4)];
                    self.input(death(run, cause));
                }
            }
            12 => {
                if let Some(run) = self.late.pop() {
                    self.says(run);
                }
            }
            // Over the run of an investigator, when one goes on.
            13 if self.has_a_person => {
                self.live().into_iter().for_each(|run| self.sim.start(run));
                self.input(unstick(n, "again"));
            }
            14 => {
                let until = self.sim.clock + Span::hours(1);
                let reason = "maintenance".into();
                self.input(EventBody::StopSet(StopSet {
                    scope: StopScope::Hard,
                    until,
                    reason,
                }));
            }
            15 => self.input(EventBody::StopCleared(StopCleared {
                scope: StopScope::Hard,
            })),
            16 => {
                let decisions = self.sim.boot(config_with_complex(None));
                self.check(&decisions);
            }
            // It goes on when nothing ends it in this step.
            17 => {
                if let Some(run) = self.live() {
                    self.sim.start(run);
                }
            }
            _ => {
                let minutes = i64::try_from(1 + self.dice.below(20)).expect("a small number");
                let decisions = self.sim.wait(Span::mins(minutes));
                self.check(&decisions);
            }
        }
    }

    fn check_redesigns(&mut self) {
        let state = &self.sim.state;
        let open = |id| !state.decisions[id].is_closed();
        for row in state.tasks.values().filter(|row| row.state == REDESIGN) {
            assert!(row.needs.iter().any(open), "{} asks nobody", row.task_id);
            self.reached.insert("a task that waits for a redesign");
        }
    }

    fn check(&mut self, decisions: &[EventBody]) {
        for decision in decisions {
            if let EventBody::AttemptKillOrdered(order) = decision
                && order.reason == KillReason::Superseded
            {
                self.late.push(order.at);
                self.reached.insert("an investigator that nobody waits for");
            }
            if let EventBody::DeathsExcused(excused) = decision {
                let job = &self.sim.state.jobs[&excused.job_id];
                assert_eq!(job.state, JobState::Active);
                self.reached.insert("deaths of the infrastructure");
            }
        }
        let all = investigators(&self.sim);
        let goes = |state: &JobState| *state != JobState::Cancelled;
        for (_, deaths, _) in &all {
            let of_the_task = all
                .iter()
                .filter(|(_, other, _)| other.task_id == deaths.task_id);
            let active = of_the_task.filter(|(_, _, state)| *state == JobState::Active);
            assert!(
                active.count() <= 1,
                "two investigators of {}",
                deaths.task_id
            );
            let kept = || all.iter().filter(|(_, _, state)| goes(state));
            let same_cap = kept().filter(|(_, other, _)| other == deaths);
            assert!(same_cap.count() <= 1, "two investigators of one cap");
            let same_job = kept().filter(|(_, other, _)| other.job_id == deaths.job_id);
            assert!(
                same_job.count() <= 2,
                "{} goes round for ever",
                deaths.job_id
            );
            let runs = job(&self.sim, deaths.job_id.0).attempts.iter();
            let counts = |run: &&state::Attempt| {
                matches!(
                    run.state,
                    AttemptState::Dead {
                        cause: Cause::InvalidResult | Cause::Unknown,
                        ..
                    }
                )
            };
            assert!(
                runs.filter(counts).count() <= 9,
                "too many runs in {}",
                deaths.job_id
            );
        }
        self.check_redesigns();
        for row in self.sim.state.tasks.values() {
            if row.state != CAPPED || row.unstick.is_some() {
                continue;
            }
            let of_the_row = all
                .iter()
                .filter(|(_, deaths, _)| deaths.task_id == row.task_id);
            let mut active = of_the_row
                .clone()
                .filter(|(_, _, state)| *state == JobState::Active);
            if active.next().is_some() {
                self.reached.insert("a task whose investigator is at work");
                continue;
            }
            let told: Vec<AlertKind> = self
                .sim
                .state
                .alerts
                .iter()
                .filter(|alert| {
                    let task_id = row.task_id;
                    let of_the_job = |id: u64| {
                        let job_id = JobId(id);
                        alert.kind == AlertKind::SubjectJobFailed
                            && alert.subject == Subject::Job { job_id }
                    };
                    alert.kind == AlertKind::RelaunchCap
                        && alert.subject == Subject::Task { task_id }
                        || of_the_row.clone().any(|(id, _, _)| of_the_job(*id))
                })
                .map(|alert| alert.kind)
                .collect();
            assert_eq!(told.len(), 1, "{} waits in silence: {told:?}", row.task_id);
            self.reached.insert(if told == [AlertKind::RelaunchCap] {
                "a task that a person has to look at"
            } else {
                "an investigator that failed"
            });
            if of_the_row
                .filter(|(_, deaths, state)| goes(state) && Some(deaths.job_id) == row.current_job)
                .count()
                == 2
            {
                self.reached
                    .insert("a job that had each of its investigators");
            }
        }
    }
}

fn walks(has_a_person: bool) -> BTreeSet<&'static str> {
    let mut reached = BTreeSet::new();
    for seed in 0..30 {
        let mut walk = Walk::new(seed, has_a_person);
        for _ in 0..80 {
            walk.act();
        }
        walk.sim.assert_replays();
        walk.sim.assert_no_launch_under_a_hard_stop();
        reached.append(&mut walk.reached);
    }
    reached
}

/// The checks of [`Walk::check`] hold after each input.
#[test]
fn tasks_that_nobody_starts_again_come_to_rest_with_an_alert_on_random_walks() {
    let all = [
        "a job that had each of its investigators",
        "a task that a person has to look at",
        "a task that waits for a redesign",
        "a task whose investigator is at work",
        "an investigator that failed",
        "deaths of the infrastructure",
    ];
    assert_eq!(walks(false), all.into());
}

#[test]
fn a_person_who_starts_tasks_again_meets_no_second_investigator_on_random_walks() {
    let all = [
        "a job that had each of its investigators",
        "a task that a person has to look at",
        "a task that waits for a redesign",
        "a task whose investigator is at work",
        "an investigator that nobody waits for",
        "deaths of the infrastructure",
    ];
    assert_eq!(walks(true), all.into());
}
