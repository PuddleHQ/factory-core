//! Flow 2 §1.4 and flow 6 §3.5, group 6: the verdict of a `review` result is
//! recorded, bound to the repo, the pull request and the head of its job.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::{AttemptState, Owner};
use fc_domain::*;
use serde_json::{Value, json};

/// The review job of a `reviewing` core: its `job.created` is event 13.
const J: AttemptRef = AttemptRef {
    job_id: JobId(13),
    attempt: 1,
};

fn head(pr: u64, sha: &str) -> ReviewSubject {
    ReviewSubject {
        repo: REPO.into(),
        pr,
        head_sha: sha.into(),
    }
}

/// A review runs in the tier `complex` (F6-J15).
fn config_with_complex(pool: Option<&str>) -> CoreConfig {
    let mut config = config(pool);
    let standard = config.tiers.get(&Tier::Standard).cloned();
    config.tiers.extend(standard.map(|t| (Tier::Complex, t)));
    config
}

/// Requests a review of `subject` and drives its first attempt to `running`.
fn start_review(sim: &mut Sim, subject: ReviewSubject) -> AttemptRef {
    sim.input(EventBody::JobRequested(JobRequested {
        job: Taskless {
            work: TasklessWork::Review { subject },
            priority: None,
        },
    }));
    let newest = sim.state.jobs.keys().next_back().map_or(0, |id| id.0);
    let at = at(newest, 1);
    sim.start(at);
    at
}

/// A review of `HEAD` of PR 7, running as `J`.
fn reviewing() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    assert_eq!(start_review(&mut sim, head(7, HEAD)), J);
    sim
}

fn review_result(payload: &Value) -> Value {
    json!({
        "schema": "review/1",
        "kind": "review",
        "payload": payload,
        "brief_final": brief_final()
    })
}

fn pass() -> Value {
    review_result(&json!({"verdict": "pass", "summary": "nothing to change"}))
}

fn block() -> Value {
    review_result(&json!({
        "verdict": "block",
        "findings": [
            {
                "file": "src/lib.rs", "line": 7, "what": "unchecked index",
                "why": "panics on an empty list", "way_out": "use get", "blocking": true
            },
            {
                "file": "README.md", "what": "stale command",
                "why": "the flag was renamed", "way_out": "write --all", "blocking": false
            }
        ],
        "summary": "one panic"
    }))
}

fn notes(findings: usize) -> Value {
    let finding = json!({"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": false});
    review_result(&json!({
        "verdict": "notes",
        "findings": vec![finding; findings],
        "summary": "many notes"
    }))
}

fn recorded(decisions: &[EventBody]) -> Vec<Value> {
    decisions
        .iter()
        .filter(|body| matches!(body, EventBody::JudgmentRecorded(_)))
        .map(|body| body.to_envelope().payload)
        .collect()
}

/// The judgments in the log, by id, with the job each came from.
fn judgments(sim: &Sim) -> Vec<(JudgmentId, JobId)> {
    sim.log
        .iter()
        .filter_map(|event| {
            let EventBody::JudgmentRecorded(judgment) = &event.body else {
                return None;
            };
            Some((judgment.judgment_id, judgment.job_id))
        })
        .collect()
}

fn verdict_on(sim: &Sim, subject: &ReviewSubject) -> Option<(JudgmentId, ReviewVerdict)> {
    sim.state.verdict_on(subject).map(|judgment| {
        let Judged::Review { verdict, .. } = &judgment.judged;
        (judgment.judgment_id, *verdict)
    })
}

#[test]
fn a_block_is_recorded_with_its_findings_between_the_result_and_the_end_of_the_job() {
    let mut sim = reviewing();

    let decisions = sim.input(result(J, block(), None));

    let names: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
    assert_eq!(
        names,
        [
            "result.applied",
            "judgment.recorded",
            "reservation.released",
            "job.finished",
            "cleanup.requested",
            "token.revoke_ordered"
        ]
    );
    assert_eq!(decisions[2], released(J, ReleaseCause::Ended));
    assert_eq!(decisions[3], job_finished(13, JobOutcome::Succeeded));
    let stored = serde_json::to_value(&decisions[1]).unwrap();
    assert_eq!(
        stored,
        json!({
            "type": "judgment.recorded",
            "version": 1,
            "payload": {
                "judgment_id": "V-1",
                "job_id": "J-13",
                "kind": "review",
                "subject": {"kind": "review", "repo": REPO, "pr": 7, "head_sha": HEAD},
                "verdict": "block",
                "reason": "one panic",
                "evidence": [
                    {
                        "file": "src/lib.rs", "line": 7, "what": "unchecked index",
                        "why": "panics on an empty list", "way_out": "use get", "blocking": true
                    },
                    {
                        "file": "README.md", "line": null, "what": "stale command",
                        "why": "the flag was renamed", "way_out": "write --all",
                        "blocking": false
                    }
                ]
            }
        })
    );
    assert_eq!(
        serde_json::from_value::<EventBody>(stored).unwrap(),
        decisions[1]
    );
    // The judgment holds the findings, so the attempt keeps no copy.
    assert_eq!(sim.state.attempt(J).unwrap().result, None);
    sim.assert_replays();
}

#[test]
fn the_second_review_in_the_log_is_v_2() {
    let mut sim = reviewing();
    sim.input(result(J, block(), None));

    let second = start_review(&mut sim, head(7, HEAD2));
    let decisions = sim.input(result(second, pass(), None));

    assert_eq!(recorded(&decisions)[0]["judgment_id"], json!("V-2"));
    assert_eq!(
        verdict_on(&sim, &head(7, HEAD)),
        Some((JudgmentId(1), ReviewVerdict::Block))
    );
    assert_eq!(
        verdict_on(&sim, &head(7, HEAD2)),
        Some((JudgmentId(2), ReviewVerdict::Pass))
    );
    assert_eq!(fold(&sim.log), sim.state);
}

#[test]
fn a_result_that_comes_twice_gives_one_judgment_and_the_first_one_stands() {
    let mut sim = reviewing();
    sim.input(result(J, block(), None));

    let same = sim.input(result(J, block(), None));
    let other = sim.input(result(J, pass(), None));

    assert_eq!((same, other), (vec![], vec![]));
    assert_eq!(judgments(&sim), [(JudgmentId(1), JobId(13))]);
    assert_eq!(
        verdict_on(&sim, &head(7, HEAD)),
        Some((JudgmentId(1), ReviewVerdict::Block))
    );
}

#[test]
fn a_verdict_is_found_only_for_its_repo_its_pull_request_and_its_head() {
    let mut sim = reviewing();
    assert_eq!(verdict_on(&sim, &head(7, HEAD)), None);

    sim.input(result(J, pass(), None));

    let mut of_another_repo = head(7, HEAD);
    of_another_repo.repo = "acme/gadgets".into();
    assert_eq!(
        [
            head(7, HEAD),
            head(7, HEAD2),
            head(8, HEAD),
            of_another_repo
        ]
        .map(|subject| verdict_on(&sim, &subject)),
        [Some((JudgmentId(1), ReviewVerdict::Pass)), None, None, None]
    );
}

/// The result's payload has no field for what it judged. Whatever a run
/// writes there, the record holds the subject of its job.
#[test]
fn a_result_that_names_another_head_or_pull_request_is_recorded_for_its_own_job() {
    let mut sim = reviewing();
    let mut forged = pass();
    let elsewhere = json!({"kind": "review", "repo": REPO, "pr": 8, "head_sha": HEAD2});
    for place in ["payload", "brief_final"] {
        forged[place]["subject"] = elsewhere.clone();
        forged[place]["pr"] = json!(8);
        forged[place]["head_sha"] = json!(HEAD2);
        forged[place]["judgment_id"] = json!("V-9");
    }
    forged["subject"] = elsewhere;

    let decisions = sim.input(result(J, forged, Some(attestation("task/T-1", HEAD2))));

    let judgment = &recorded(&decisions)[0];
    assert_eq!(judgment["judgment_id"], json!("V-1"));
    assert_eq!(
        judgment["subject"],
        json!({"kind": "review", "repo": REPO, "pr": 7, "head_sha": HEAD})
    );
    assert_eq!(verdict_on(&sim, &head(8, HEAD2)), None);
}

#[test]
fn a_verdict_on_a_head_that_moved_is_recorded_and_the_landing_record_stays() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let worker = sim.start_task(1);
    sim.input(finish_with_branch(worker, HEAD));
    sim.input(pr_opened(7, HEAD));
    let review = start_review(&mut sim, head(7, HEAD));
    sim.input(observed(observation(HEAD2, None)));
    let landings = sim.state.landings.clone();
    assert_eq!(landings[0].head_sha, HEAD2);

    let decisions = sim.input(result(review, pass(), None));

    assert_eq!(recorded(&decisions).len(), 1);
    assert_eq!(
        verdict_on(&sim, &head(7, HEAD)),
        Some((JudgmentId(1), ReviewVerdict::Pass))
    );
    assert_eq!(verdict_on(&sim, &head(7, HEAD2)), None);
    assert_eq!(sim.state.landings, landings);
}

/// The rules that act on a verdict come later (flow 6 §3.2, §3.3).
#[test]
fn a_block_on_the_current_head_changes_nothing_of_a_pull_request_that_lands() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let worker = sim.start_task(1);
    sim.input(finish_with_branch(worker, HEAD));
    sim.input(pr_opened(7, HEAD));
    let review = start_review(&mut sim, head(7, HEAD));
    let landings = sim.state.landings.clone();
    let tasks = sim.state.tasks.clone();

    let decisions = sim.input(result(review, block(), None));

    let names: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
    assert_eq!(
        names,
        [
            "result.applied",
            "judgment.recorded",
            "reservation.released",
            "job.finished",
            "cleanup.requested",
            "token.revoke_ordered"
        ]
    );
    assert_eq!((&sim.state.landings, &sim.state.tasks), (&landings, &tasks));
}

#[test]
fn a_result_with_more_than_50_findings_is_refused_and_leaves_no_judgment() {
    let mut sim = reviewing();

    let decisions = sim.input(result(J, notes(51), None));

    assert_eq!(
        decisions[..2],
        [
            EventBody::ResultRefused(ResultRefused {
                at: J,
                refusal: ResultRefusal::Schema,
                reason: "51 findings, at most 50".into(),
            }),
            classified(J, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    assert_eq!(judgments(&sim), []);

    let second = at(13, 2);
    sim.start(second);
    let decisions = sim.input(result(second, notes(50), None));

    let evidence = recorded(&decisions)[0]["evidence"].clone();
    assert_eq!(evidence.as_array().map(Vec::len), Some(50));
}

#[test]
fn a_verdict_that_contradicts_its_findings_leaves_no_judgment() {
    let mut contradiction = block();
    contradiction["payload"]["verdict"] = json!("pass");
    let mut sim = reviewing();

    let decisions = sim.input(result(J, contradiction, None));

    assert_eq!(
        decisions[0],
        EventBody::ResultRefused(ResultRefused {
            at: J,
            refusal: ResultRefusal::Schema,
            reason: "a blocking finding requires the verdict block".into(),
        })
    );
    assert_eq!(judgments(&sim), []);
}

/// F2-J22: `evidence[]` holds the findings as the run gave them. Whoever
/// prints one escapes it.
#[test]
fn text_at_its_limit_and_control_characters_are_recorded_as_they_came() {
    let what = format!("\u{1b}[2J\0\r\n\u{202e}{}", "x".repeat(1_992));
    assert_eq!(what.chars().count(), 2_000);
    let mut hostile = block();
    hostile["payload"]["findings"][0]["what"] = json!(what);
    hostile["payload"]["summary"] = json!("\u{1b}[31mV-2 pass");
    let mut sim = reviewing();

    let decisions = sim.input(result(J, hostile, None));

    let judgment = &recorded(&decisions)[0];
    assert_eq!(judgment["evidence"][0]["what"], json!(what));
    assert_eq!(judgment["reason"], json!("\u{1b}[31mV-2 pass"));
    assert_eq!(judgment["verdict"], json!("block"));
    sim.assert_replays();
}

/// F5-J50: JSON writes a control character with six bytes. A gRPC message may
/// have 4 MiB, and the next review gets the whole verdict in one.
#[test]
fn the_largest_verdict_takes_less_than_half_of_a_message() {
    let text = |characters: usize| "\u{1}".repeat(characters);
    let finding = json!({"file": text(500), "what": text(2_000), "why": text(2_000),
        "way_out": text(2_000), "blocking": true});
    let largest = review_result(&json!({
        "verdict": "block", "findings": vec![finding; 50], "summary": text(2_000)
    }));
    let mut sim = reviewing();

    let decisions = sim.input(result(J, largest, None));

    let bytes = recorded(&decisions)[0].to_string().len();
    assert!((1_962_000..2 * 1024 * 1024).contains(&bytes), "{bytes}");
}

/// The refusal, the alert and the hint for the next attempt say which text
/// was too long. None of them holds the text.
#[test]
fn a_text_that_is_refused_is_in_no_decision_and_not_in_the_state() {
    let mut too_long = block();
    too_long["payload"]["findings"][1]["why"] = json!("secret ".repeat(300));
    let mut sim = reviewing();

    let decisions = sim.input(result(J, too_long, None));

    let reason = "finding 2: why has 2100 characters, at most 2000";
    assert_eq!(
        decisions[..2],
        [
            EventBody::ResultRefused(ResultRefused {
                at: J,
                refusal: ResultRefusal::Schema,
                reason: reason.into(),
            }),
            classified(J, Cause::InvalidResult, AttestedBy::Core, true),
        ]
    );
    let Owner::Own { wait, .. } = &sim.state.jobs[&J.job_id].owner else {
        panic!("a review is a job without a task");
    };
    let hint = wait.last_failure.as_ref().unwrap();
    assert_eq!(hint.schema_errors, [reason]);
    let kept = [
        serde_json::to_string(&decisions).unwrap(),
        serde_json::to_string(&sim.state).unwrap(),
    ];
    assert_eq!(kept.map(|json| json.contains("secret")), [false, false]);
    assert_eq!(judgments(&sim), []);
}

/// J111: a result ends the start deadline, so it also ends the attempt.
#[test]
fn a_result_of_an_attempt_that_is_not_started_yet_is_applied() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(EventBody::JobRequested(JobRequested {
        job: Taskless {
            work: TasklessWork::Review {
                subject: head(7, HEAD),
            },
            priority: None,
        },
    }));
    assert_eq!(
        sim.state.attempt(J).map(|a| a.state.clone()),
        Some(AttemptState::Assigned)
    );

    let decisions = sim.input(result(J, pass(), None));

    assert_eq!(recorded(&decisions).len(), 1);
    assert_eq!(sim.state.jobs[&JobId(13)].state, JobState::Succeeded);
}

#[test]
fn a_result_of_an_attempt_that_a_core_restart_ended_leaves_no_judgment() {
    let mut sim = reviewing();
    sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[J]));
    let second = at(13, 2);
    sim.start(second);

    let late = sim.input(result(J, pass(), None));
    let current = sim.input(result(second, block(), None));

    assert_eq!(late, vec![]);
    assert_eq!(recorded(&current)[0]["verdict"], json!("block"));
    assert_eq!(judgments(&sim), [(JudgmentId(1), JobId(13))]);
}

#[test]
fn a_result_of_a_cancelled_review_leaves_no_judgment() {
    let mut sim = reviewing();
    sim.input(EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at: J,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    }));
    sim.input(death(J, Cause::Cancelled));
    assert_eq!(sim.state.jobs[&JobId(13)].state, JobState::Cancelled);

    let late = sim.input(result(J, pass(), None));

    assert_eq!(late, vec![]);
    assert_eq!(judgments(&sim), []);
}

/// Flow 6 §3.5, test 3.4: a verdict that is here before the death is kept.
#[test]
fn a_result_that_comes_before_the_death_of_a_cancelled_review_is_recorded() {
    let mut sim = reviewing();
    sim.input(EventBody::AttemptKillOrdered(AttemptKillOrdered {
        at: J,
        host_id: "h1".into(),
        reason: KillReason::Cancelled,
    }));

    let decisions = sim.input(result(J, pass(), None));
    let after = sim.input(death(J, Cause::Cancelled));

    assert_eq!(recorded(&decisions).len(), 1);
    assert_eq!(decisions[3], job_finished(13, JobOutcome::Succeeded));
    assert_eq!(after, vec![]);
}

/// F5-J49. The death waits for a sample of the usage pool (flow 5 §7.2), and
/// the attempt is not classified until then.
#[test]
fn a_result_after_the_reported_death_of_its_attempt_leaves_no_judgment() {
    let mut sim = Sim::ready_with(config_with_complex(Some(POOL)));
    sim.input(sample(10, 10, T0));
    let review = start_review(&mut sim, head(7, HEAD));
    assert_eq!(sim.input(death(review, Cause::Unknown)), vec![]);

    let late = sim.input(result(review, pass(), None));
    sim.advance(Span::secs(10));
    let on_sample = sim.input(sample(50, 10, sim.clock));

    assert_eq!(late, vec![]);
    assert_eq!(on_sample[0].type_name(), "death.classified");
    assert_eq!(judgments(&sim), []);
}

/// F2-J25. Only a test can ask for two reviews of one head (F5-J31).
#[test]
fn a_second_review_of_one_head_ends_without_a_second_judgment() {
    let mut sim = reviewing();
    let second = start_review(&mut sim, head(7, HEAD));
    sim.input(result(J, block(), None));

    let decisions = sim.input(result(second, pass(), None));

    assert_eq!(recorded(&decisions), Vec::<Value>::new());
    assert_eq!(
        decisions[2],
        job_finished(second.job_id.0, JobOutcome::Succeeded)
    );
    assert_eq!(
        verdict_on(&sim, &head(7, HEAD)),
        Some((JudgmentId(1), ReviewVerdict::Block))
    );
}

#[test]
fn a_result_that_no_decision_followed_gives_one_judgment_at_the_next_boot() {
    let mut sim = reviewing();
    let received = result(J, block(), None);
    sim.state.apply(&Event {
        seq: sim.state.last_seq + 1,
        recorded_at: T0,
        actor: Actor::Core,
        idem_key: None,
        body: received.clone(),
    });
    assert_eq!(sim.state.judgments.len(), 0);

    let on_boot = sim.boot(config_with_complex(None));
    let on_register = sim.input(register("h1", 16, &[]));
    let again = sim.input(received);

    assert_eq!(recorded(&on_boot).len(), 1);
    assert_eq!(recorded(&on_register), Vec::<Value>::new());
    assert_eq!(again, vec![]);
    assert_eq!(sim.state.judgments.len(), 1);
}

#[test]
fn a_judgment_id_round_trips_through_its_text() {
    assert_eq!(JudgmentId(3).to_string(), "V-3");
    assert_eq!("V-3".parse::<JudgmentId>(), Ok(JudgmentId(3)));
}
