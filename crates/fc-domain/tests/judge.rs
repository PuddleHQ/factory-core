//! Flow 2 §5: the job that judges a draft, and what its verdict and its rating do
//! to the decision. Which default applies is in `gate.rs`.

#![expect(
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::{
    POOL, REPO, Sim, T0, alert, assign_pending, at, attempt_created, classified,
    config_with_complex, death, job_finished, minted, names, registration, released, result,
    revoke_ordered, sample, step_with_defaults, without_area,
};
use fc_domain::binding::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::replay::{Outcome, replay};
use fc_domain::state::Owner;
use fc_domain::*;
use serde_json::{Value, json};

fn asked() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(raised("D-1"));
    sim
}

/// A draft that recommends A of this grade, with one row, beside an easy B.
fn of_grade(grade: &str) -> Value {
    json!({"entry": entry_of(&[
        full_option("A", grade, &[row_of("r1", &[])]),
        full_option("B", "easy", &[]),
    ])})
}

/// D-1 with a moderate draft, whose judge has an attempt. V-1 is the word of the
/// drafter.
fn drafted_moderate() -> Sim {
    let mut sim = asked();
    draft(&mut sim, "D-1", 1, &of_grade("moderate"));
    sim
}

/// The judges in the state: the job, the draft and how it ended.
fn judges(sim: &Sim) -> Vec<(u64, u32, JobState)> {
    let jobs = sim.state.jobs.values();
    jobs.filter_map(|job| {
        let Owner::Own { job: taskless, .. } = &job.owner else {
            return None;
        };
        let draft = taskless.work.judged_draft()?;
        Some((job.job_id.0, draft.draft_no, job.state))
    })
    .collect()
}

/// The drafts that have a judge, and how each ended.
fn judged_drafts(sim: &Sim) -> Vec<(u32, JobState)> {
    let judges = judges(sim).into_iter();
    judges
        .map(|(_, draft_no, state)| (draft_no, state))
        .collect()
}

fn d1(sim: &Sim) -> &Decision {
    &sim.state.decisions[&"D-1".into()]
}

fn verdicts(sim: &Sim) -> Vec<(Agreement, Option<Rating>)> {
    let judgments = sim.state.judgments.values();
    judgments
        .filter_map(|judgment| {
            let Judged::DecisionDefault { verdict, rated, .. } = &judgment.judged else {
                return None;
            };
            Some((*verdict, *rated))
        })
        .collect()
}

fn alerts_of(sim: &Sim, kind: AlertKind) -> Vec<&str> {
    let alerts = sim.state.alerts.iter().filter(|alert| alert.kind == kind);
    alerts.map(|alert| alert.detail.as_str()).collect()
}

/// Lets the runs of the judge `job` end without a result until it fails.
fn fail(sim: &mut Sim, job: u64) {
    for no in 1..=3 {
        sim.start(at(job, no));
        sim.input(death(at(job, no), Cause::InvalidResult));
    }
    assert_eq!(sim.state.jobs[&JobId(job)].state, JobState::Failed);
}

fn mark(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "x", Person::Driver))
}

/// The whole pass, from the job on, as the log holds it.
#[test]
fn a_moderate_draft_gets_one_judge_that_starts_in_the_pass_of_the_draft() {
    let mut sim = asked();

    let decisions = draft(&mut sim, "D-1", 1, &of_grade("moderate"));

    let first = names(&decisions)
        .iter()
        .position(|name| *name == "job.created");
    let decisions = &decisions[first.expect("a job")..];
    let judge = at(judges(&sim)[0].0, 1);
    let EventBody::JobCreated(job) = &decisions[0] else {
        panic!("{:?}", names(decisions));
    };
    assert_eq!(
        serde_json::to_value(job).ok(),
        Some(json!({
            "job_id": judge.job_id,
            "kind": "judge",
            "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": 1},
            "repo": "acme/widgets",
            "priority": "P2",
            "tier": "complex",
            "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
                "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
            "schema": "judge/1",
        }))
    );
    assert_eq!(
        decisions[1..],
        [
            attempt_created(judge, "h1", AttemptReason::First),
            EventBody::ReservationCharged(ReservationCharged {
                at: judge,
                task_id: None,
                host_id: "h1".into(),
                class: TaskClass {
                    kind: JobKind::Judge,
                    area: String::new(),
                    tags: Tags::new(),
                },
                size: Size {
                    cores_milli: 4_000,
                    ram_mb: 8_192,
                    disk_mb: 20_480,
                },
            }),
            assign_pending(judge, "h1"),
            EventBody::TokenMintOrdered(TokenMintOrdered {
                at: judge,
                repo: REPO.into(),
                permissions: vec!["contents:read".into()],
            }),
        ]
    );
    assert_eq!(judges(&sim).len(), 1);
}

/// An easy recommendation needs no judge, and the user needs none.
#[test]
fn only_a_moderate_draft_that_the_user_need_not_answer_gets_a_judge() {
    let of_class = |grade| {
        let class = "/entry/options/0/irreversible_class";
        with(of_grade(grade), class, json!("paid"))
    };
    let table = [
        (of_grade("easy"), 0),
        (of_grade("moderate"), 1),
        (of_grade("fundamental"), 0),
        (of_class("easy"), 0),
        (of_class("moderate"), 0),
    ];
    for (entry, count) in table {
        let mut sim = asked();
        draft(&mut sim, "D-1", 1, &entry);
        assert_eq!(judges(&sim).len(), count, "{entry}");
    }

    let mut of_the_user = asked();
    of_the_user.input(mark("D-1"));
    draft(&mut of_the_user, "D-1", 1, &of_grade("moderate"));
    assert_eq!(judges(&of_the_user), []);
}

#[test]
fn a_stored_judge_reads_back_as_it_was() {
    let sim = drafted_moderate();

    let stored = serde_json::to_string(&sim.state).expect("a state is JSON");

    let read: State = serde_json::from_str(&stored).expect("the state reads back");
    assert_eq!(read, sim.state);
}

/// Every answer that a judge can give, with what is recorded of it. The rating beats
/// the verdict, and only the two lowest leave the decision the driver's.
#[test]
fn the_rating_makes_a_decision_the_users_and_never_gives_one_back() {
    use Agreement::{Agree, Disagree, Unsure};
    let ratings = [
        ("easy", Rating::Easy, Whose::Driver),
        ("moderate", Rating::Moderate, Whose::Driver),
        ("fundamental", Rating::Fundamental, Whose::User),
        ("irreversible", Rating::Irreversible, Whose::User),
    ];
    for (said, meant) in [("agree", Agree), ("disagree", Disagree), ("unsure", Unsure)] {
        for (named, rating, whose) in ratings {
            let recorded = match (meant, whose) {
                (Agree, Whose::User) => Disagree,
                _ => meant,
            };
            for is_marked in [false, true] {
                let mut sim = drafted_moderate();
                if is_marked {
                    sim.input(mark("D-1"));
                }

                judge_draft(&mut sim, "D-1", 1, &verdict(said, named));

                assert_eq!(verdicts(&sim), [(recorded, Some(rating))]);
                let expected = if is_marked { Whose::User } else { whose };
                assert_eq!(d1(&sim).whose(), expected, "{said} {named} {is_marked}");
            }
        }
    }
}

fn cleanup(judge: AttemptRef) -> EventBody {
    EventBody::CleanupRequested(CleanupRequested {
        of: CleanupOf::Job(judge.job_id),
        host_id: "h1".into(),
        paths: vec![],
    })
}

#[test]
fn a_verdict_is_recorded_in_the_pass_of_its_result() {
    let mut sim = drafted_moderate();
    let judge = start_judge(&mut sim, "D-1", 1);

    let decisions = sim.input(judge_result(judge, &verdict("unsure", "moderate")));

    assert_eq!(
        decisions[..5],
        [
            EventBody::ResultApplied(ResultApplied {
                at: judge,
                outcome: Applied::Judge {
                    verdict: Agreement::Unsure
                },
            }),
            EventBody::JudgmentRecorded(JudgmentRecorded {
                judgment_id: JudgmentId(2),
                job_id: judge.job_id,
                judged: Judged::DecisionDefault {
                    subject: DraftSubject {
                        decision_id: "D-1".into(),
                        draft_no: 1,
                    },
                    verdict: Agreement::Unsure,
                    rated: Some(Rating::Moderate),
                    irreversible_options: [].into(),
                    evidence: bounded(vec!["src/a.rs".to_owned()]),
                    reason: words("read the store"),
                },
            }),
            released(judge, ReleaseCause::Ended),
            job_finished(judge.job_id.0, JobOutcome::Succeeded),
            cleanup(judge),
        ]
    );
    assert!(decisions.contains(&revoke_ordered(judge)));
    assert_eq!(d1(&sim).state, DecisionState::Open);
    assert_eq!(d1(&sim).drafts[&1].verdict, Some(JudgmentId(2)));
}

/// Neither a verdict, nor time, nor a boot, nor the failure of the job makes a second
/// judge for the draft.
#[test]
fn a_draft_never_gets_a_second_judge() {
    let after = |sim: &mut Sim| {
        sim.wait(Span::hours(7));
        sim.boot(config_with_complex(None));
        sim.tick();
        judged_drafts(sim)
    };
    let mut running = drafted_moderate();
    start_judge(&mut running, "D-1", 1);
    running.wait(Span::mins(1));
    running.boot(config_with_complex(None));
    running.tick();
    assert_eq!(judged_drafts(&running), [(1, JobState::Active)]);

    for said in ["disagree", "unsure"] {
        let mut sim = drafted_moderate();
        judge_draft(&mut sim, "D-1", 1, &verdict(said, "moderate"));
        assert_eq!(after(&mut sim), [(1, JobState::Succeeded)], "{said}");
    }

    let mut failed = drafted_moderate();
    let judge = judges(&failed)[0].0;
    fail(&mut failed, judge);
    assert_eq!(after(&mut failed), [(1, JobState::Failed)]);
    assert_eq!(verdicts(&failed), [(Agreement::Failed, None)]);
}

/// J40: the end of a run by the machine is no word on the draft.
#[test]
fn a_judge_whose_host_failed_runs_again_as_the_same_job() {
    let mut sim = drafted_moderate();
    let judge = judges(&sim)[0].0;
    for no in 1..=5 {
        sim.wait(Span::mins(30));
        sim.start(at(judge, no));
        sim.input(death(at(judge, no), Cause::Network));
    }
    sim.wait(Span::mins(30));

    assert_eq!(judges(&sim), [(judge, 1, JobState::Active)]);
    assert!(sim.state.jobs[&JobId(judge)].attempts.len() > 5);
    assert_eq!(verdicts(&sim), []);
    assert_eq!(
        d1(&sim).whose(),
        Whose::Unrated(RatingJob::Judge { draft_no: 1 })
    );
}

/// What is wrong with an answer is told as a whole, and the next run gets it.
#[test]
fn a_result_that_is_not_one_of_a_judge_is_refused_and_counts() {
    let of_kind = |kind: &str, schema: &str| {
        let mut answer = judge_answer(&verdict("agree", "moderate"));
        answer["kind"] = json!(kind);
        answer["schema"] = json!(schema);
        answer
    };
    let cases = [
        (
            of_kind("worker", "worker/1"),
            "kind \"worker\", expected \"judge\"",
        ),
        (
            of_kind("judge", "judge/2"),
            "schema \"judge/2\", expected \"judge/1\"",
        ),
        (
            judge_answer(&json!({"verdict": "yes", "rated": 1, "reason": " "})),
            "`verdict` \"yes\" is no verdict; `rated` is not a text; `irreversible_options` is \
             missing; `reason` is empty; `evidence` is missing",
        ),
    ];
    for (payload, reason) in cases {
        let mut sim = drafted_moderate();
        let judge = start_judge(&mut sim, "D-1", 1);

        let decisions = sim.input(result(judge, payload, None));

        assert_eq!(
            decisions[..2],
            [
                EventBody::ResultRefused(ResultRefused {
                    at: judge,
                    refusal: ResultRefusal::Schema,
                    reason: reason.to_owned(),
                }),
                classified(judge, Cause::InvalidResult, AttestedBy::Core, true),
            ]
        );
        assert!(names(&decisions).contains(&"attempt.created"));
        assert_eq!(verdicts(&sim), []);
    }
}

/// F2-J66 for a judge: at the cap the draft has the verdict `failed`, one alert says
/// whose the decision is by now, and it ends when nobody waits for that draft.
#[test]
fn a_judge_that_fails_at_its_cap_leaves_the_draft_to_the_driver_with_one_alert() {
    let mut sim = drafted_moderate();
    let judge = judges(&sim)[0].0;
    for no in 1..=2 {
        sim.start(at(judge, no));
        sim.input(death(at(judge, no), Cause::InvalidResult));
    }
    sim.start(at(judge, 3));
    let empty = with(verdict("agree", "easy"), "/reason", json!(""));

    let decisions = sim.input(judge_result(at(judge, 3), &empty));

    let kind = AlertKind::DecisionJudgeFailed;
    let subject = Subject::Decision {
        decision_id: "D-1".into(),
    };
    let detail = format!(
        "draft 1 of D-1 has no verdict, and no other judge comes for it, so the option that it \
         recommends does not apply by itself. D-1 is the driver's decision. To answer it, run \
         `core decision answer D-1 --draft 1 --option <option>`. J-{judge} failed after 3 counted \
         deaths, the last one: `reason` is empty"
    );
    let raised: Vec<_> = decisions
        .iter()
        .filter(|decision| decision.type_name() == "alert.raised")
        .collect();
    assert_eq!(raised, [&alert(kind, subject, &detail)]);
    assert!(
        decisions.contains(&EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id: JudgmentId(2),
            job_id: JobId(judge),
            judged: Judged::DecisionDefault {
                subject: DraftSubject {
                    decision_id: "D-1".into(),
                    draft_no: 1,
                },
                verdict: Agreement::Failed,
                rated: None,
                irreversible_options: [].into(),
                evidence: bounded(vec![]),
                reason: words(&format!("J-{judge} failed after 3 counted deaths")),
            },
        }))
    );
    assert_eq!(d1(&sim).whose(), Whose::Driver);
    assert_eq!(d1(&sim).state, DecisionState::Open);

    sim.wait(Span::hours(7));
    sim.boot(config_with_complex(None));
    assert_eq!(alerts_of(&sim, kind), [detail.as_str()]);

    let failed = || {
        let mut sim = drafted_moderate();
        fail(&mut sim, judge);
        assert_eq!(alerts_of(&sim, kind).len(), 1);
        sim
    };
    let mut by_the_user = failed();
    by_the_user.input(mark("D-1"));
    let told = alerts_of(&by_the_user, kind);
    assert_eq!(told.len(), 1);
    assert!(
        told[0].contains(
            "D-1 is the user's decision, because it sets the direction (fundamental). To answer \
             it, ask the user to run `core decision answer D-1 --draft 1 --option <option>` with \
             the user's own token."
        ),
        "{told:?}"
    );

    for ends in [
        answered("D-1", 1, "B", Person::Driver),
        withdrawn("D-1"),
        closed("D-1", ClosedAs::OriginalDropped),
        redraft("D-1"),
    ] {
        let mut sim = failed();
        sim.input(ends);
        assert_eq!(alerts_of(&sim, kind), Vec::<&str>::new());
    }
}

/// The hint of an earlier run is no reason for the end of the last one.
#[test]
fn the_alert_names_no_refused_result_when_the_last_run_died_in_another_way() {
    let mut sim = drafted_moderate();
    let judge = judges(&sim)[0].0;
    let empty = with(verdict("agree", "easy"), "/reason", json!(""));
    for no in 1..=2 {
        sim.start(at(judge, no));
        sim.input(judge_result(at(judge, no), &empty));
    }
    sim.start(at(judge, 3));

    sim.input(death(at(judge, 3), Cause::Unknown));

    assert_eq!(
        alerts_of(&sim, AlertKind::DecisionJudgeFailed),
        [format!(
            "draft 1 of D-1 has no verdict, and no other judge comes for it, so the option that \
             it recommends does not apply by itself. D-1 is the driver's decision. To answer it, \
             run `core decision answer D-1 --draft 1 --option <option>`. J-{judge} failed after 3 \
             counted deaths"
        )]
    );
}

/// F2-J92: `superseded` in place of a failure, for a run and for one that waits.
#[test]
fn a_judge_whose_decision_closes_is_cancelled_and_its_word_is_not_recorded() {
    for ends in [
        answered("D-1", 1, "B", Person::User),
        withdrawn("D-1"),
        superseded("D-1", "D-2"),
        closed("D-1", ClosedAs::OriginalDropped),
    ] {
        let drafted_beside_another = || {
            let mut sim = drafted_moderate();
            sim.input(raised("D-2"));
            sim
        };
        let mut live = drafted_beside_another();
        let judge = start_judge(&mut live, "D-1", 1);

        let decisions = live.input(ends.clone());

        let order = EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: judge,
            host_id: "h1".into(),
            reason: KillReason::Superseded,
        });
        assert!(decisions.contains(&order), "{:?}", names(&decisions));
        let killed = live.input(death(judge, Cause::Cancelled));
        let ended = classified(judge, Cause::Cancelled, AttestedBy::Core, false);
        assert!(killed.contains(&ended), "{killed:?}");
        assert_eq!(judged_drafts(&live), [(1, JobState::Cancelled)]);
        assert_eq!(verdicts(&live), []);
        assert!(!names(&killed).contains(&"alert.raised"));

        // The run can have finished before the order reached it.
        let mut late = drafted_beside_another();
        let judge = start_judge(&mut late, "D-1", 1);
        late.input(ends.clone());
        late.input(judge_result(judge, &verdict("agree", "irreversible")));
        assert_eq!(judged_drafts(&late), [(1, JobState::Succeeded)]);
        assert_eq!(verdicts(&late), []);
        assert_eq!(d1(&late).irreversible, None);

        let mut waits = asked();
        waits.input(raised("D-2"));
        waits.input(EventBody::StopSet(StopSet {
            scope: StopScope::Hard,
            until: T0 + Span::hours(9),
            reason: "maintenance".into(),
        }));
        draft(&mut waits, "D-1", 1, &of_grade("moderate"));
        assert_eq!(judged_drafts(&waits), [(1, JobState::Active)]);
        waits.input(ends);
        assert_eq!(judged_drafts(&waits), [(1, JobState::Cancelled)]);
        assert_eq!(verdicts(&waits), []);
    }
}

/// F2-J92: as for a drafter, no run writes a bad result again when nobody waits for it.
#[test]
fn a_bad_result_of_a_judge_whose_decision_closed_ends_its_job() {
    let mut sim = drafted_moderate();
    let judge = start_judge(&mut sim, "D-1", 1);
    sim.input(answered("D-1", 1, "B", Person::User));

    let decisions = sim.input(judge_result(judge, &json!({})));

    let ended = classified(judge, Cause::Cancelled, AttestedBy::Core, false);
    assert_eq!(names(&decisions)[0], "result.refused");
    assert_eq!(decisions[1], ended);
    assert!(decisions.contains(&job_finished(judge.job_id.0, JobOutcome::Cancelled)));
    assert_eq!(judged_drafts(&sim), [(1, JobState::Cancelled)]);
    assert_eq!(verdicts(&sim), []);
}

/// F2-J97: the judge looks at each option, and one that no later work can undo makes
/// the decision the user's, though the judge agrees with the recommendation.
#[test]
fn a_judge_can_find_that_another_option_is_irreversible() {
    let mut sim = drafted_moderate();
    let word = with(
        verdict("agree", "moderate"),
        "/irreversible_options",
        json!(["B"]),
    );

    let decisions = judge_draft(&mut sim, "D-1", 1, &word);

    assert!(!names(&decisions).contains(&"decision.defaulted"));
    assert_eq!(verdicts(&sim), [(Agreement::Agree, Some(Rating::Moderate))]);
    assert_eq!(d1(&sim).state, DecisionState::Open);
    assert_eq!(d1(&sim).whose(), Whose::User);
    let judgment = &sim.state.judgments[&JudgmentId(2)].judged;
    let stored = serde_json::to_value(judgment).expect("JSON");
    assert_eq!(stored["irreversible_options"], json!(["B"]));
}

/// The draft is the one that the run judged, and not the newest.
#[test]
fn a_judge_can_name_only_the_options_of_its_own_draft() {
    let mut sim = drafted_moderate();
    let judge = start_judge(&mut sim, "D-1", 1);
    sim.input(redraft("D-1"));
    let other = with(of_grade("easy"), "/entry/options/1/id", json!("C"));
    draft(&mut sim, "D-1", 2, &other);
    let word = with(
        verdict("agree", "moderate"),
        "/irreversible_options",
        json!(["B", "C"]),
    );

    let decisions = sim.input(judge_result(judge, &word));

    assert_eq!(
        refused(&decisions),
        Some("`irreversible_options` has \"C\", and the draft has no option with such an `id`")
    );
}

/// Something that happens while a judge is at work.
type Change = (&'static str, fn(&mut Sim));

/// F2-J19: after the driver ordered another draft, marked the decision or a hold
/// began, the judge goes on, and its rating counts.
#[test]
fn nothing_but_the_end_of_the_decision_ends_a_judge() {
    let hold = |sim: &mut Sim| {
        let decision = sim.state.decisions.get_mut(&"D-1".into());
        decision.expect("D-1").state = DecisionState::Held { until: TaskId(9) };
    };
    let redrafted = |sim: &mut Sim| drop(sim.input(redraft("D-1")));
    let marked = |sim: &mut Sim| drop(sim.input(mark("D-1")));
    let changes: [Change; 3] = [("redraft", redrafted), ("mark", marked), ("hold", hold)];
    for (name, change) in changes {
        let mut sim = drafted_moderate();
        let judge = start_judge(&mut sim, "D-1", 1);
        change(&mut sim);
        sim.tick();
        assert_eq!(judged_drafts(&sim), [(1, JobState::Active)], "{name}");

        sim.input(judge_result(judge, &verdict("agree", "irreversible")));

        assert_eq!(judged_drafts(&sim), [(1, JobState::Succeeded)], "{name}");
        let by = MarkedBy::Judge {
            draft_no: 1,
            judgment_id: JudgmentId(2),
        };
        let reason = "read the store".into();
        assert_eq!(d1(&sim).irreversible, Some(Mark { by, reason }), "{name}");
        assert_eq!(d1(&sim).whose(), Whose::User);
        assert_eq!(d1(&sim).ruling, None, "{name}");
    }
}

/// F2-J19: each draft gets a judge of its own, one that comes late too, and none of
/// them lowers what another one found.
#[test]
fn each_moderate_draft_gets_a_judge_of_its_own() {
    let mut sim = asked();
    let first = start_drafter(&mut sim, "D-1", 1);
    sim.input(redraft("D-1"));
    draft(&mut sim, "D-1", 2, &of_grade("moderate"));
    assert_eq!(judged_drafts(&sim), [(2, JobState::Active)]);

    sim.input(drafter_result(first, &of_grade("moderate")));

    assert_eq!(
        judged_drafts(&sim),
        [(2, JobState::Active), (1, JobState::Active)]
    );
    judge_draft(&mut sim, "D-1", 1, &verdict("disagree", "irreversible"));
    judge_draft(&mut sim, "D-1", 2, &verdict("agree", "easy"));
    assert_eq!(d1(&sim).whose(), Whose::User);
    assert_eq!(d1(&sim).ruling, None);
}

/// The user answers while the judge works, so its result comes to a closed decision
/// in the same pass as nothing else.
#[test]
fn a_result_on_a_closed_decision_marks_nothing() {
    let mut sim = drafted_moderate();
    let judge = start_judge(&mut sim, "D-1", 1);
    let answer = Event {
        seq: sim.state.last_seq + 1,
        recorded_at: sim.state.now,
        actor: Actor::User,
        idem_key: None,
        body: answered("D-1", 1, "B", Person::User),
    };
    sim.state.apply(&answer);
    let before = d1(&sim).clone();

    let decisions = step_with_defaults(
        &mut sim.state,
        &judge_result(judge, &verdict("disagree", "fundamental")),
    );

    let decisions = decisions.expect("the pass settles");
    assert_eq!(names(&decisions)[0], "result.applied");
    assert!(decisions.contains(&job_finished(judge.job_id.0, JobOutcome::Succeeded)));
    assert!(!names(&decisions).contains(&"judgment.recorded"));
    let after = d1(&sim);
    assert_eq!((&after.fundamental, &after.drafts), (&None, &before.drafts));
}

/// D-1 with a moderate draft that came in by itself, in a core where a drafter and
/// a judge may have to wait.
fn posted(sim: &mut Sim) -> JobId {
    sim.input(raised("D-1"));
    let options = [option("A", "moderate"), option("B", "easy")];
    sim.input(drafted("D-1", 1, &options));
    JobId(judges(sim)[0].0)
}

/// What holds the judge of D-1 in a core that `prepare` changed.
fn binding(config: CoreConfig, prepare: impl FnOnce(&mut Sim)) -> Option<Binding> {
    let mut sim = Sim::ready_with(config);
    prepare(&mut sim);
    let job_id = posted(&mut sim);
    let board = Board::of(&sim.state);
    let mut held = board.held();
    let held = held.find(|held| held.waiter() == Waiter::Job { job_id });
    held.map(|held| held.binding)
}

/// Flow 4 §4: as a drafter, it has no area and no class of a row.
#[test]
fn a_stop_the_usage_and_the_pace_hold_a_judge() {
    let stop = |scope| {
        move |sim: &mut Sim| {
            drop(sim.input(EventBody::StopSet(StopSet {
                scope,
                until: T0 + Span::hours(9),
                reason: "maintenance".into(),
            })));
        }
    };
    let plain = || config_with_complex(None);
    let metered = || config_with_complex(Some(POOL));
    let used = |pct| move |sim: &mut Sim| drop(sim.input(sample(pct, 10, T0)));

    assert_eq!(binding(plain(), |_| ()), None);
    for scope in [StopScope::Hard, StopScope::HostTag("linux".into())] {
        let until = T0 + Span::hours(9);
        assert_eq!(
            binding(plain(), stop(scope.clone())),
            Some(Binding::Stop { scope, until })
        );
    }
    for scope in [StopScope::Area("ui".into()), StopScope::Landing] {
        assert_eq!(binding(plain(), stop(scope)), None);
    }
    let kinds = [10, 85, 95].map(|pct| binding(metered(), used(pct)).map(|held| held.kind()));
    assert_eq!(
        kinds,
        [None, Some(BindingKind::Pace), Some(BindingKind::Usage)]
    );
}

/// F5-J111: an older daemon rejects the head of a branch.
#[test]
fn a_judge_waits_for_a_daemon_that_places_a_branch_to_read() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    let mut older = registration("h1", 16, &[]);
    older.protocol.minor = 2;
    sim.input(EventBody::HostRegistered(older));

    let judge = posted(&mut sim);

    assert_eq!(sim.state.jobs[&judge].attempts, []);
    let subject = Subject::Job { job_id: judge };
    let told = sim
        .state
        .alerts
        .iter()
        .find(|alert| alert.subject == subject);
    assert_eq!(told.map(|alert| alert.kind), Some(AlertKind::Unfittable));
}

/// As its drafter (F2-J44): the priority of the rows that wait for the answer.
#[test]
fn a_judge_goes_before_p2_work_while_a_row_needs_its_decision() {
    let queue = |needs: Vec<DecisionId>| {
        let mut sim = asked();
        let drafter = start_drafter(&mut sim, "D-1", 1);
        sim.input(sample(100, 10, T0));
        sim.input(EventBody::StopSet(StopSet {
            scope: StopScope::Hard,
            until: T0 + Span::hours(9),
            reason: "maintenance".into(),
        }));
        sim.input(EventBody::TaskCreated(without_area(1)));
        sim.input(EventBody::TaskCreated(TaskCreated {
            needs,
            ..without_area(2)
        }));
        sim.input(drafter_result(drafter, &of_grade("moderate")));
        let judge = Waiter::Job {
            job_id: JobId(judges(&sim)[0].0),
        };
        let board = Board::of(&sim.state);
        let waiting = board.queue().into_iter().map(|row| row.waiter());
        let waiting: Vec<Waiter> = waiting.collect();
        waiting.iter().position(|waiter| *waiter == judge)
    };

    assert_eq!(queue(vec!["D-1".into()]), Some(0));
    assert_eq!(queue(vec![]), Some(2));
}

/// The priority is that of now, and not the one that the job was made with.
#[test]
fn a_waiting_judge_changes_its_place_with_the_rows_that_need_its_decision() {
    let mut sim = asked();
    let drafter = start_drafter(&mut sim, "D-1", 1);
    sim.input(sample(100, 10, T0));
    sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    }));
    sim.input(EventBody::TaskCreated(without_area(1)));
    sim.input(drafter_result(drafter, &of_grade("moderate")));
    let judge = Waiter::Job {
        job_id: JobId(judges(&sim)[0].0),
    };
    let place = |sim: &Sim| {
        let board = Board::of(&sim.state);
        let mut waiting = board.queue().into_iter().map(|row| row.waiter());
        waiting.position(|waiter| waiter == judge)
    };

    let unneeded = place(&sim);
    sim.input(EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..without_area(2)
    }));
    let needed = place(&sim);
    sim.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(2),
        reason: "not needed".into(),
    }));

    assert_eq!((unneeded, needed, place(&sim)), (Some(1), Some(0), Some(1)));
}

/// What is told of a host because of a judge ends when nobody waits for the judge.
#[test]
fn the_alerts_on_a_judge_end_with_its_decision() {
    let mut rejected = drafted_moderate();
    let judge = at(judges(&rejected)[0].0, 1);
    rejected.input(minted(judge));
    rejected.input(EventBody::AttemptRejected(AttemptRejected {
        host_id: "h1".into(),
        at: judge,
        reason: RejectReason::WorktreeFailed,
        detail: "no such branch".into(),
    }));
    let mut requeued = drafted_moderate();
    for no in 1..=5 {
        requeued.wait(Span::mins(30));
        requeued.start(at(judge.job_id.0, no));
        requeued.input(death(at(judge.job_id.0, no), Cause::Network));
    }

    for (sim, kind) in [
        (&mut rejected, AlertKind::HostRejected),
        (&mut requeued, AlertKind::InfraRequeues),
    ] {
        assert_eq!(alerts_of(sim, kind).len(), 1);

        sim.input(withdrawn("D-1"));

        assert_eq!(alerts_of(sim, kind), Vec::<&str>::new(), "{kind:?}");
    }
}

/// F2-J92: the order to cancel stands, also when the run dies in its own way and that
/// death is the last one of three.
#[test]
fn a_judge_whose_decision_closed_is_cancelled_and_does_not_fail() {
    let mut sim = drafted_moderate();
    let judge = judges(&sim)[0].0;
    for no in 1..=2 {
        sim.start(at(judge, no));
        sim.input(death(at(judge, no), Cause::InvalidResult));
    }
    sim.start(at(judge, 3));
    sim.input(withdrawn("D-1"));

    let decisions = sim.input(death(at(judge, 3), Cause::Unknown));

    let died = classified(at(judge, 3), Cause::Unknown, AttestedBy::Daemon, true);
    assert!(decisions.contains(&died), "{decisions:?}");
    assert_eq!(judged_drafts(&sim), [(1, JobState::Cancelled)]);
    assert_eq!(verdicts(&sim), []);
    assert!(!names(&decisions).contains(&"alert.raised"));
}

/// A new draft was ordered while the judge failed for the last time, so nobody waits
/// for its word.
#[test]
fn a_judge_that_nobody_waits_for_fails_without_an_alert() {
    let mut sim = drafted_moderate();
    let judge = judges(&sim)[0].0;
    sim.input(redraft("D-1"));

    fail(&mut sim, judge);

    assert_eq!(verdicts(&sim), [(Agreement::Failed, None)]);
    let of_judges = [AlertKind::DecisionJudgeFailed, AlertKind::SubjectJobFailed];
    for kind in of_judges {
        assert_eq!(alerts_of(&sim, kind), Vec::<&str>::new());
    }
}

/// As for a drafter: a boot of this version makes the judge that another version of
/// the rules did not, and a replay decides all of it again.
#[test]
fn a_replay_makes_the_same_judges_and_verdicts() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.defaults_apply = knobs::DEFAULTS_APPLY;
    let before = sim.log.len();
    sim.input(raised("D-1"));
    sim.log.truncate(before + 2);
    let EventBody::CoreBooted(booted) = &mut sim.log[0].body else {
        panic!("a log starts with a boot");
    };
    booted.rules_version = RULES_VERSION + 1;
    sim.state = State::default();
    for event in &sim.log {
        sim.state.apply(event);
    }

    sim.boot(config_with_complex(None));
    sim.input(common::register("h1", 16, &[]));
    draft(&mut sim, "D-1", 1, &of_grade("moderate"));
    judge_draft(&mut sim, "D-1", 1, &verdict("disagree", "moderate"));
    sim.input(redraft("D-1"));
    draft(&mut sim, "D-1", 2, &of_grade("moderate"));
    judge_draft(&mut sim, "D-1", 2, &verdict("agree", "moderate"));

    assert_eq!(
        judged_drafts(&sim),
        [(1, JobState::Succeeded), (2, JobState::Succeeded)]
    );
    let applies = d1(&sim).state == DecisionState::Defaulted;
    assert_eq!(applies, knobs::DEFAULTS_APPLY);
    let replayed = replay(&sim.log);
    assert_eq!(replayed.outcome, Outcome::Passed);
    assert_eq!(replayed.state, sim.state);
}
