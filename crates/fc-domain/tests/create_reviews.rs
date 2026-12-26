//! Flow 6 §3.1 and §3.5, group 9: the core creates the review of a pull
//! request by itself, once per head, and says why it does not.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::Binding;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::AttemptState;
use fc_domain::*;
use serde_json::json;

/// A core whose repo requires `ci` and `review`, with T-1 finished at `HEAD`
/// and its pull request 7 open. No poll has shown it yet.
fn opened() -> Sim {
    opened_on(Sim::ready_with(config_with_complex(None)))
}

fn opened_on(mut sim: Sim) -> Sim {
    sim.input(requiring(&["ci", "review"]));
    open_pr(&mut sim, 1, 7, HEAD);
    sim
}

/// As `opened`, with the core's review of `HEAD` placed. Returns its job.
fn reviewed() -> (Sim, u64) {
    let mut sim = opened();
    sim.input(green(HEAD));
    let job = review_of(&sim, HEAD);
    (sim, job)
}

/// The job of the active review, which is one of `sha`.
fn review_of(sim: &Sim, sha: &str) -> u64 {
    let (job, subject) = active_review(sim, 7).unwrap();
    assert_eq!(subject, head(7, sha));
    job
}

/// Another own repo, whose ruleset requires `checks`.
fn enrol_repo(sim: &mut Sim, repo: &RepoName, checks: &[&str]) {
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: repo.clone(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    }));
    sim.input(settings_read_back(repo, checks));
}

/// The read-back of the enrolment, on a ruleset that requires `checks`.
fn settings_read_back(repo: &RepoName, checks: &[&str]) -> EventBody {
    EventBody::RepoSettingsApplied(RepoSettingsApplied {
        repo: repo.clone(),
        ruleset: "factory".into(),
        required_checks: checks.iter().map(ToString::to_string).collect(),
        auto_delete_branches: true,
        merge_queue: true,
    })
}

/// T-`n` of `repo` finished at `sha`, and its pull request 7 is open.
fn open_pr_in(sim: &mut Sim, repo: &RepoName, n: u64, sha: &str) {
    let mut row = task(n, Priority::P2);
    row.repo = repo.clone();
    sim.input(EventBody::TaskCreated(row));
    let worker = sim.current(n);
    sim.start(worker);
    let branch = format!("task/T-{n}");
    let mut attested = attestation(&branch, sha);
    attested.repo = repo.clone();
    let finish = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": sha},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    sim.input(result(worker, finish, Some(attested)));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: repo.clone(),
        number: 7,
        head_sha: sha.into(),
    }));
}

fn due(sim: &Sim) -> Option<Result<ReviewSubject, NoReview>> {
    sim.state.review_due(&pr(7))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "what `due` gives for a PR that the core tracks"
)]
fn held(why: NoReview) -> Option<Result<ReviewSubject, NoReview>> {
    Some(Err(why))
}

/// Every review that the log created.
fn all_reviews(sim: &Sim) -> Vec<ReviewSubject> {
    let bodies: Vec<EventBody> = sim.log.iter().map(|event| event.body.clone()).collect();
    reviews_created(&bodies)
        .into_iter()
        .map(|(_, subject)| subject)
        .collect()
}

fn hard_stop(until: Timestamp) -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Hard,
        until,
        reason: "maintenance".into(),
    })
}

fn red(sha: &str) -> EventBody {
    observed(observation(sha, STOPPED))
}

fn closed(sha: &str) -> EventBody {
    let mut seen = observation(sha, Some(Conclusion::Success));
    seen.state = PrState::Closed;
    observed(seen)
}

/// Three runs of the review `job` go over their budget. Returns the decisions
/// on the last death.
fn runs_out_of_budget(sim: &mut Sim, job: u64) -> Vec<EventBody> {
    let mut last = vec![];
    for attempt in 1..=3 {
        sim.start(at(job, attempt));
        last = sim.input(death(at(job, attempt), Cause::BudgetExceeded));
    }
    last
}

/// The host rejects the review `job` five times. Returns the decisions on the
/// last reject.
fn rejected_five_times(sim: &mut Sim, job: u64) -> Vec<EventBody> {
    rejected_from(sim, job, 1)
}

/// As `rejected_five_times`, where the first reject is the one of `attempt`.
fn rejected_from(sim: &mut Sim, job: u64, first: u32) -> Vec<EventBody> {
    let mut last = vec![];
    for attempt in first..first + 5 {
        while sim.state.attempt(at(job, attempt)).is_none() {
            leap(sim, Span::mins(5));
        }
        last = sim.input(EventBody::AttemptRejected(AttemptRejected {
            host_id: "h1".into(),
            at: at(job, attempt),
            reason: RejectReason::WorktreeFailed,
            detail: "2 merge bases".into(),
        }));
    }
    last
}

fn failed_alert(job: u64, why: &str) -> EventBody {
    alert(
        AlertKind::SubjectJobFailed,
        Subject::Job { job_id: JobId(job) },
        why,
    )
}

fn unjudged(sha: &str) -> Alert {
    Alert {
        kind: AlertKind::PrUnjudged,
        subject: Subject::Pr { pr: pr(7) },
        detail: format!(
            "{sha}: at least 6 counted deaths in its failed reviews. Get a new head with `core task unstick T-1 --surgery <S-n> --reason <text>`, or end the task with `core task drop T-1 --reason <text>`, which closes the PR"
        ),
    }
}

/// Lets hours pass in few passes: the host is heard every 9 min.
fn leap(sim: &mut Sim, span: Span) -> Vec<EventBody> {
    let end = sim.clock + span;
    let mut decisions = vec![];
    while sim.clock < end {
        sim.clock = (sim.clock + Span::mins(9)).min(end);
        decisions.extend(sim.input(heartbeat("h1")));
    }
    decisions
}

/// What the core decides until one millisecond before `span` is over, and at
/// its end.
fn around_the_end(sim: &mut Sim, span: Span) -> (Vec<EventBody>, Vec<EventBody>) {
    let before = leap(sim, Span(span.0 - 1));
    (before, sim.advance(Span(1)).tick())
}

// ---------- the head that needs a review ----------

#[test]
fn the_last_other_check_that_passes_creates_and_launches_the_review() {
    let mut sim = opened();
    let while_it_runs = sim.input(observed(observation(HEAD, None)));

    let decisions = sim.input(green(HEAD));

    assert_eq!(while_it_runs, vec![]);
    let job = review_of(&sim, HEAD);
    let names: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
    assert_eq!(
        names,
        [
            "job.created",
            "attempt.created",
            "reservation.charged",
            "job.assign_pending",
            "token.mint_ordered"
        ]
    );
    assert_eq!(
        serde_json::to_value(&decisions[0]).ok(),
        Some(json!({
            "type": "job.created",
            "version": 2,
            "payload": {
                "job_id": format!("J-{job}"),
                "kind": "review",
                "subject": {"kind": "review", "repo": REPO, "pr": 7, "head_sha": HEAD},
                "priority": null,
                "tier": "complex",
                "limits": {
                    "turn_budget": 75, "turn_ceiling": 150,
                    "token_budget": 400_000, "token_ceiling": 600_000,
                    "result_resume_max_tokens": 100_000
                },
                "schema": "review/1"
            }
        }))
    );
    assert_eq!(due(&sim), held(NoReview::Active { job_id: JobId(job) }));
    sim.assert_replays();
}

#[test]
fn a_head_whose_other_check_fails_is_red_and_gets_no_review() {
    let mut sim = opened();

    let decisions = sim.input(red(HEAD));

    assert_eq!(
        decisions,
        vec![alert(
            AlertKind::PrRed,
            Subject::Pr { pr: pr(7) },
            &left(HEAD, 0, NO_FAULT)
        )]
    );
    assert_eq!(due(&sim), held(NoReview::NotReady));
}

/// The status `review` is the core's own word, so it neither stands for
/// another check nor waits for itself.
#[test]
fn only_the_other_required_checks_count() {
    let with = |name: &str, conclusion| Check {
        name: name.into(),
        ..check(conclusion)
    };
    let passed = Some(Conclusion::Success);
    for (required, checks, creates) in [
        (vec!["review"], vec![], true),
        (vec!["review"], vec![with("review", None)], true),
        (vec!["ci", "review"], vec![with("review", passed)], false),
        (
            vec!["ci", "review"],
            vec![with("ci", passed), with("review", STOPPED)],
            true,
        ),
        // GitHub requires `lint`, and the recorded ruleset does not name it.
        (
            vec!["ci", "review"],
            vec![with("ci", passed), with("lint", None)],
            false,
        ),
    ] {
        let mut sim = Sim::ready_with(config_with_complex(None));
        sim.input(requiring(&required));
        open_pr(&mut sim, 1, 7, HEAD);
        let mut seen = observation(HEAD, None);
        seen.checks.clone_from(&checks);

        let decisions = sim.input(observed(seen));

        assert_eq!(
            reviews_created(&decisions).len(),
            usize::from(creates),
            "{required:?} {checks:?}"
        );
    }
}

/// The settings can be read back after the first poll of the PR. The next poll
/// shows nothing new, so no observation would create the review.
#[test]
fn a_head_that_was_seen_before_the_ruleset_gets_its_review_when_the_ruleset_is_read_back() {
    let mut sim = Sim::new();
    sim.boot(config_with_complex(None));
    sim.input(common::enrol_repo());
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 16, &[]));
    open_pr(&mut sim, 1, 7, HEAD);

    let on_green = sim.input(green(HEAD));
    let before = due(&sim);
    let on_ruleset = sim.input(settings_read_back(&REPO.into(), &["ci", "review"]));

    assert_eq!(on_green, vec![]);
    assert_eq!(before, held(NoReview::NotRequired));
    let job = review_of(&sim, HEAD);
    assert_eq!(reviews_created(&on_ruleset), vec![(job, head(7, HEAD))]);
    assert!(sim.state.attempt(at(job, 1)).is_some());
    sim.assert_replays();
}

/// The core does not believe a poll that `review` is gone (F6-J65). A head
/// that it does not review would wait for good.
#[test]
fn a_head_still_gets_its_review_when_a_poll_no_longer_shows_review() {
    let mut sim = opened();
    sim.input(requiring(&["ci"]));

    let on_green = sim.input(green(HEAD));
    let job = review_of(&sim, HEAD);
    let on_pass = pass(&mut sim, head(7, HEAD));

    assert_eq!(reviews_created(&on_green), [(job, head(7, HEAD))]);
    assert_eq!(sim.state.landings[0].state, LandingState::Green);
    assert!(on_pass.contains(&EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into()
    })));
    sim.assert_replays();
}

#[test]
fn a_repo_that_does_not_require_review_lands_without_one() {
    let mut sim = Sim::ready_with(config_with_complex(None));
    open_pr(&mut sim, 1, 7, HEAD);

    let on_green = sim.input(green(HEAD));

    assert_eq!(
        on_green,
        vec![EventBody::LanderArmRequested(LanderArm {
            pr: pr(7),
            head_sha: HEAD.into()
        })]
    );
    assert_eq!(due(&sim), held(NoReview::NotRequired));
    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    merged.merge_commit_sha = Some(HEAD2.into());
    sim.input(observed(merged));
    assert_eq!(sim.task_state(1), TaskState::Done { finished_by: None });
    assert_eq!(all_reviews(&sim), vec![]);
}

// ---------- the head that does not ----------

/// Each case differs from the head that gets a review in one thing.
#[test]
fn a_pull_request_that_cannot_land_as_it_is_gets_no_review() {
    type Change = fn(&mut PrObserved);
    let cases: [(Change, NoReview); 4] = [
        (|_| {}, NoReview::NotRequired),
        (
            |seen| seen.draft = true,
            NoReview::Precheck(PrecheckRule::P6),
        ),
        (
            |seen| seen.base = "develop".into(),
            NoReview::Precheck(PrecheckRule::P2),
        ),
        (
            |seen| seen.head_sha = HEAD2.into(),
            NoReview::Precheck(PrecheckRule::P1),
        ),
    ];
    for (change, why) in cases {
        let mut sim = if why == NoReview::NotRequired {
            landing_on(&["ci"])
        } else {
            opened()
        };
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        change(&mut seen);

        sim.input(observed(seen));

        assert_eq!(due(&sim), held(why.clone()));
        assert_eq!(sim.wait(Span::mins(30)), vec![], "{why:?}");
        assert_eq!(all_reviews(&sim), vec![], "{why:?}");
        // The same pull request without the change.
        sim.input(requiring(&["ci", "review"]));
        sim.input(green(HEAD));
        assert_eq!(all_reviews(&sim), [head(7, HEAD)], "{why:?}");
        sim.assert_replays();
    }
}

/// A fix round repairs it, and the head that it pushes gets the review. When
/// the round comes to nothing, the old head has its conflict still.
#[test]
fn a_pull_request_in_conflict_gets_no_review_until_somebody_ends_that() {
    let mut sim = opened();
    let mut conflicting = observation(HEAD, Some(Conclusion::Success));
    conflicting.mergeable = Mergeable::Conflicting;

    sim.input(observed(conflicting));
    let while_it_is_repaired = due(&sim);
    block_round(&mut sim);
    let after_the_round = due(&sim);
    let before = all_reviews(&sim);
    sim.input(green(HEAD));

    assert_eq!(while_it_is_repaired, held(NoReview::LiveAttempt));
    assert_eq!(after_the_round, held(NoReview::NotReady));
    assert_eq!(before, []);
    assert_eq!(all_reviews(&sim), [head(7, HEAD)]);
    sim.assert_replays();
}

/// A pass would not land it: somebody queued it, and what the queue threw out
/// needs another head.
#[test]
fn a_pull_request_that_is_or_failed_in_the_queue_gets_no_review() {
    let mut sim = opened();
    let mut queued = observation(HEAD, Some(Conclusion::Success));
    queued.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        enqueued_at: None,
        commit_sha: None,
    });

    sim.input(observed(queued));
    let in_the_queue = due(&sim);
    for mins in [1, 2] {
        let mut gone = observation(HEAD, Some(Conclusion::Success));
        gone.observed_at = gone.observed_at + Span::mins(mins);
        sim.input(observed(gone));
    }

    assert_eq!(in_the_queue, held(NoReview::NotReady));
    assert_eq!(due(&sim), held(NoReview::NotReady));
    assert_eq!(sim.wait(Span::mins(30)), vec![]);
    assert_eq!(all_reviews(&sim), vec![]);
    let alerts = &sim.state.alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].kind, AlertKind::PrQueueFailed);
}

/// The refusal ends with its cause (F6-J71). The head is then `open` and not
/// `green`, because it has no verdict, so it gets its review and lands by it.
#[test]
fn a_head_that_was_refused_before_the_ruleset_required_review_gets_one_when_that_ends() {
    type Change = fn(&mut PrObserved);
    let refused: [(Change, PrecheckRule); 2] = [
        (|seen| seen.draft = true, PrecheckRule::P6),
        (|seen| seen.base = "develop".into(), PrecheckRule::P2),
    ];
    for (change, rule) in refused {
        let mut sim = landing_on(&["ci"]);
        let state = |sim: &Sim| sim.state.landing(&pr(7)).unwrap().state;
        let mut seen = observation(HEAD, Some(Conclusion::Success));
        change(&mut seen);

        let on_refusal = sim.input(observed(seen));
        let on_ruleset = sim.input(requiring(&["ci", "review"]));
        let while_refused = (state(&sim), due(&sim));
        let on_the_end = sim.input(green(HEAD));
        let ended = (state(&sim), sim.state.alerts.len());
        let on_pass = pass(&mut sim, head(7, HEAD));

        assert_eq!(
            names(&on_refusal),
            ["lander.precheck_refused", "alert.raised"]
        );
        assert_eq!(on_ruleset, []);
        let held = held(NoReview::Precheck(rule));
        assert_eq!(while_refused, (LandingState::Refused, held));
        assert_eq!(reviews_created(&on_the_end).len(), 1, "{on_the_end:?}");
        assert_eq!(ended, (LandingState::Open, 0));
        assert!(names(&on_pass).contains(&"lander.arm_requested"));
        assert_eq!(all_reviews(&sim), [head(7, HEAD)]);
        sim.assert_replays();
    }
}

/// Nobody attested the head, and the core refused it before its ruleset
/// required `review`. The way out is the same, and leads to a review.
#[test]
fn a_refused_head_that_an_unstick_attests_gets_its_review() {
    let mut sim = landing_on(&["ci"]);
    sim.input(green(HEAD2));
    sim.input(requiring(&["ci", "review"]));
    let before = due(&sim);

    repair(&mut sim, HEAD2);
    let attested = (sim.state.landing(&pr(7)).unwrap().state, due(&sim));

    assert_eq!(before, held(NoReview::Precheck(PrecheckRule::P1)));
    let job_id = JobId(review_of(&sim, HEAD2));
    assert_eq!(
        attested,
        (LandingState::Open, held(NoReview::Active { job_id }))
    );
    assert_eq!(all_reviews(&sim), [head(7, HEAD2)]);
}

/// The conditions of the review and those of `green` are one: whatever GitHub
/// shows, a head that gets a review is green and armed on its pass.
#[test]
fn a_head_that_gets_a_review_is_armed_by_its_pass_and_by_nothing_before() {
    const CONCLUSIONS: [Option<Conclusion>; 3] = [None, Some(Conclusion::Success), STOPPED];
    let of = |name: &str, required, conclusion| Check {
        name: name.into(),
        required,
        conclusion,
        run_id: None,
    };
    let mut created = 0;
    for required in [&["review"][..], &["ci", "review"], &["review", "Review"]] {
        for (ci, again, forged) in CONCLUSIONS
            .iter()
            .flat_map(|ci| CONCLUSIONS.iter().map(move |again| (*ci, *again)))
            .flat_map(|(ci, again)| CONCLUSIONS.map(|forged| (ci, again, forged)))
        {
            let mut sim = landing_on(required);
            let mut seen = observation(HEAD, None);
            seen.checks = vec![
                of("ci", true, ci),
                of("ci", false, again),
                of("review", true, forged),
                of("REVIEW", true, forged),
            ];
            let what = format!("{required:?} {seen:?}");

            let on_poll = sim.input(observed(seen));

            assert!(!names(&on_poll).contains(&"lander.arm_requested"), "{what}");
            if reviews_created(&on_poll).is_empty() {
                assert_eq!(due(&sim), held(NoReview::NotReady), "{what}");
                continue;
            }
            created += 1;
            let on_pass = pass(&mut sim, head(7, HEAD));
            assert!(names(&on_pass).contains(&"lander.arm_requested"), "{what}");
            assert_eq!(
                sim.state.landing(&pr(7)).unwrap().state,
                LandingState::Green
            );
        }
    }
    // `ci` passes, and its second run did not fail where the ruleset names it.
    assert_eq!(created, 24);
}

/// F6-J56: the head waits for the end of the job, and not for the word of a
/// host that never gives it.
#[test]
fn a_kill_that_the_host_never_answers_holds_the_next_review_up_to_its_deadline() {
    let (mut sim, job) = reviewed();
    sim.start(at(job, 1));
    sim.input(green(HEAD2));
    sim.input(green(HEAD));
    let waits = due(&sim);
    let before = sim.wait(Span::secs(280));

    let at_the_deadline = sim.wait(Span::secs(20));

    assert_eq!(waits, held(NoReview::Cancelled { job_id: JobId(job) }));
    assert_eq!(before, vec![]);
    assert_eq!(sim.state.jobs[&JobId(job)].state, JobState::Cancelled);
    let next: Vec<ReviewSubject> = reviews_created(&at_the_deadline)
        .into_iter()
        .map(|(_, subject)| subject)
        .collect();
    assert_eq!(next, [head(7, HEAD)]);
    // The old run may still live.
    assert_eq!(sim.state.unanswered().count(), 1);
    sim.assert_replays();
}

#[test]
fn a_pull_request_that_no_poll_has_shown_gets_no_review() {
    let sim = opened();

    assert_eq!(due(&sim), held(NoReview::NotReady));
    assert_eq!(sim.state.review_due(&pr(8)), None);
}

#[test]
fn a_pull_request_of_a_repo_that_is_not_our_own_gets_no_review() {
    let mut sim = Sim::new();
    sim.boot(config_with_complex(None));
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: REPO.into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: false,
    }));
    sim.input(settings_read_back(&REPO.into(), &["ci"]));
    sim.input(enrol_host("h1"));
    sim.input(register("h1", 16, &[]));
    let mut sim = opened_on(sim);

    sim.input(green(HEAD));

    assert_eq!(due(&sim), held(NoReview::Precheck(PrecheckRule::P7)));
    assert_eq!(all_reviews(&sim), vec![]);
}

/// The worker of the `unstick` may push another head, so nothing is reviewed
/// while it runs. When its row is blocked, nobody lands the head.
#[test]
fn a_pull_request_whose_row_has_a_live_attempt_or_does_not_run_gets_no_review() {
    let mut sim = opened();
    sim.input(red(HEAD));
    sim.input(unstick(1, "red PR"));
    let job = sim.current(1).job_id.0;

    sim.input(green(HEAD));
    let while_live = due(&sim);
    for attempt in 1..=3 {
        sim.start(at(job, attempt));
        sim.input(death(at(job, attempt), Cause::InvalidResult));
    }

    assert_eq!(while_live, held(NoReview::LiveAttempt));
    assert_eq!(
        sim.task_state(1),
        TaskState::Blocked {
            reason: BlockedReason::RelaunchCap
        }
    );
    assert_eq!(due(&sim), held(NoReview::Precheck(PrecheckRule::P4)));
    assert_eq!(all_reviews(&sim), vec![]);
}

/// The head is what it was, so it needs its review after all.
#[test]
fn an_unstick_that_is_cancelled_frees_the_head_in_the_same_pass() {
    let mut sim = opened();
    sim.input(red(HEAD));
    sim.input(hard_stop(T0 + Span::hours(1)));
    sim.input(unstick(1, "red PR"));

    let decisions = sim.input(green(HEAD));

    let names: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
    assert_eq!(names[..2], ["task.unstick_cancelled", "job.created"]);
    assert_eq!(all_reviews(&sim), [head(7, HEAD)]);
}

// ---------- one review per head ----------

/// The events are only folded, so no rule acts between the questions.
#[test]
fn a_created_review_holds_back_the_next_one_until_it_ends() {
    let mut state = opened().state;
    let mut fold = |body: EventBody| {
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: T0,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
        state.review_due(&pr(7)).unwrap()
    };

    assert_eq!(fold(green(HEAD)), Ok(head(7, HEAD)));
    assert_eq!(
        fold(review_created(900, head(7, HEAD))),
        Err(NoReview::Active { job_id: JobId(900) })
    );
    let cancelled = |job| job_finished(job, JobOutcome::Cancelled);
    assert_eq!(fold(cancelled(900)), Ok(head(7, HEAD)));
    assert_eq!(
        fold(review_created(901, head(7, HEAD2))),
        Err(NoReview::OtherHead { job_id: JobId(901) })
    );
    assert_eq!(fold(cancelled(901)), Ok(head(7, HEAD)));
}

#[test]
fn the_review_of_the_next_head_is_created_in_the_pass_that_ends_the_old_one() {
    let (mut sim, first) = reviewed();
    sim.start(at(first, 1));
    sim.input(red(HEAD));
    repair(&mut sim, HEAD2);

    let on_new_head = sim.input(green(HEAD2));
    let while_it_ends = due(&sim);
    let on_death = sim.input(death(at(first, 1), Cause::Cancelled));

    assert_eq!(reviews_created(&on_new_head), vec![]);
    assert_eq!(
        while_it_ends,
        held(NoReview::OtherHead {
            job_id: JobId(first)
        })
    );
    assert!(on_death.contains(&job_finished(first, JobOutcome::Cancelled)));
    let created = reviews_created(&on_death);
    assert_eq!(created, [(review_of(&sim, HEAD2), head(7, HEAD2))]);
    sim.assert_replays();
}

/// The order to cancel is final (F6-J51), so the head waits for the end of the
/// run and then gets a review of its own.
#[test]
fn a_head_that_comes_back_during_the_cancel_of_its_review_waits_for_the_end() {
    let (mut sim, first) = reviewed();
    sim.start(at(first, 1));
    sim.input(green(HEAD2));
    let while_away = due(&sim);

    sim.input(green(HEAD));
    let while_it_ends = due(&sim);
    let on_death = sim.input(death(at(first, 1), Cause::Cancelled));

    let job_id = JobId(first);
    assert_eq!(while_away, held(NoReview::OtherHead { job_id }));
    assert_eq!(while_it_ends, held(NoReview::Cancelled { job_id }));
    assert_eq!(
        reviews_created(&on_death),
        [(review_of(&sim, HEAD), head(7, HEAD))]
    );
    sim.assert_replays();
}

#[test]
fn a_head_with_a_verdict_gets_no_other_review_also_when_it_comes_back() {
    let mut sim = opened();
    judge(&mut sim, head(7, HEAD), "block", &[true]);
    sim.input(red(HEAD));
    // After a `block` the pushed head gets a new review.
    repair(&mut sim, HEAD2);
    judge(&mut sim, head(7, HEAD2), "notes", &[false]);

    for sha in [HEAD2, HEAD, HEAD2] {
        let decisions = sim.input(green(sha));

        assert_eq!(due(&sim), held(NoReview::Judged), "{sha}");
        assert_eq!(reviews_created(&decisions), vec![], "{sha}");
    }

    assert_eq!(all_reviews(&sim), [head(7, HEAD), head(7, HEAD2)]);
    assert_eq!(sim.wait(Span::mins(30)), vec![]);
    sim.assert_replays();
}

/// One pull request has one active review, and the others have their own: the
/// next number of the repo, and the same number of another repo.
#[test]
fn the_review_of_one_pull_request_holds_back_no_other() {
    let gadgets = RepoName::from("acme/gadgets");
    let mut sim = Sim::ready_with(config_with_complex(None));
    enrol_repo(&mut sim, &gadgets, &["ci", "review"]);
    let mut sim = opened_on(sim);
    open_pr(&mut sim, 2, 8, HEAD);
    open_pr_in(&mut sim, &gadgets, 3, HEAD);

    sim.input(green(HEAD));
    let mut next = observation(HEAD, Some(Conclusion::Success));
    next.pr = 8;
    sim.input(observed(next));
    let mut elsewhere = observation(HEAD, Some(Conclusion::Success));
    elsewhere.repo = gadgets.clone();
    sim.input(observed(elsewhere));

    let in_gadgets = ReviewSubject {
        repo: gadgets,
        ..head(7, HEAD)
    };
    assert_eq!(
        all_reviews(&sim),
        [head(7, HEAD), head(8, HEAD), in_gadgets]
    );
    sim.assert_replays();
}

/// T-1 is queued after the close, and its next run pushes the same head.
fn link_again(sim: &mut Sim) {
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, HEAD));
    sim.input(pr_opened(7, HEAD));
}

#[test]
fn a_judged_head_keeps_its_verdict_when_its_pull_request_is_closed_and_linked_again() {
    let mut sim = opened();
    judge(&mut sim, head(7, HEAD), "pass", &[]);

    sim.input(closed(HEAD));
    let while_closed = due(&sim);
    sim.input(green(HEAD));
    let reopened = due(&sim);
    link_again(&mut sim);
    sim.input(green(HEAD));

    assert_eq!(while_closed, held(NoReview::Ended));
    // Its row does not hold it until the link.
    assert_eq!(reopened, held(NoReview::Precheck(PrecheckRule::P4)));
    assert_eq!(due(&sim), held(NoReview::Judged));
    assert_eq!(all_reviews(&sim), [head(7, HEAD)]);
    sim.assert_replays();
}

/// The close cancels the review. The next one waits until that one has ended.
#[test]
fn a_pull_request_that_is_closed_during_its_review_has_one_active_review_after_the_link() {
    let (mut sim, first) = reviewed();
    sim.start(at(first, 1));
    sim.input(closed(HEAD));
    link_again(&mut sim);

    let shown = sim.input(green(HEAD));
    let on_death = sim.input(death(at(first, 1), Cause::Cancelled));

    assert_eq!(reviews_created(&shown), vec![]);
    let second = review_of(&sim, HEAD);
    assert_eq!(reviews_created(&on_death), [(second, head(7, HEAD))]);
    sim.start(at(second, 1));
    sim.input(verdict_of(at(second, 1), "pass", &[]));
    sim.input(closed(HEAD));
    link_again(&mut sim);
    sim.input(green(HEAD));
    assert_eq!(all_reviews(&sim).len(), 2);
    assert_eq!(sim.state.judgments.len(), 1);
    sim.assert_replays();
}

// ---------- a review that waits or fails ----------

#[test]
fn a_hard_stop_lets_the_review_be_created_and_holds_its_launch() {
    let mut sim = opened();
    sim.input(hard_stop(T0 + Span::hours(1)));

    let decisions = sim.input(green(HEAD));
    let job = review_of(&sim, HEAD);
    let during = sim.wait(Span::mins(30));
    let on_end = sim.wait(Span::mins(30));

    assert_eq!(decisions.len(), 3, "{decisions:?}");
    assert_eq!(
        decisions[1],
        job_held(
            job,
            Binding::Stop {
                scope: StopScope::Hard,
                until: T0 + Span::hours(1),
            }
        )
    );
    assert_eq!(during, vec![]);
    assert_eq!(on_end[0].type_name(), "attempt.created");
    assert_eq!(all_reviews(&sim).len(), 1);
    sim.assert_replays();
}

/// A head with two merge bases is refused by every host (F5-J48). The fault
/// can be the hosts' too, so it is tried for as long as it is the head.
#[test]
fn a_head_that_its_host_rejects_is_reviewed_again_every_6_hours() {
    let (mut sim, mut job) = reviewed();

    for round in 1..=5 {
        let on_fifth = rejected_five_times(&mut sim, job);
        let failed_at = sim.clock;
        let until = failed_at + Span::hours(6);

        assert_eq!(on_fifth[2], job_finished(job, JobOutcome::Failed));
        assert_eq!(
            on_fifth[3],
            failed_alert(
                job,
                "5 rejects in a row that count, the last worktree-failed"
            )
        );
        assert_eq!(
            due(&sim),
            held(NoReview::Failed {
                job_id: JobId(job),
                until
            })
        );
        assert_eq!(sim.wait(Span::mins(30)), vec![], "round {round}");
        let (before, at_the_end) = around_the_end(&mut sim, Span::mins(330));
        assert_eq!(reviews_created(&before), vec![], "round {round}");
        assert_eq!(reviews_created(&at_the_end).len(), 1, "round {round}");
        job = review_of(&sim, HEAD);
    }

    assert_eq!(all_reviews(&sim).len(), 6);
    let kinds: Vec<AlertKind> = sim.state.alerts.iter().map(|a| a.kind).collect();
    assert!(!kinds.contains(&AlertKind::PrUnjudged), "{kinds:?}");
    sim.assert_replays();
}

/// No run is paid for, so nothing ends the reviews of the head for good. The
/// host has an alert all the time from its first missed start.
#[test]
fn a_head_whose_review_its_host_never_starts_is_reviewed_again_every_6_hours() {
    let (mut sim, mut job) = reviewed();
    let on_host = |job: u64| Alert {
        kind: AlertKind::StartDeadline,
        subject: Subject::Host {
            host_id: "h1".into(),
        },
        detail: format!("J-{job}: an attempt was not started in 600 s"),
    };

    for round in 1..=5 {
        let mut on_fifth = vec![];
        for attempt in 1..=5 {
            while sim.state.attempt(at(job, attempt)).is_none() {
                leap(&mut sim, Span::mins(5));
            }
            sim.input(minted(at(job, attempt)));
            on_fifth = sim.wait(Span::mins(10));
        }
        let until = sim.clock + Span::hours(6);

        assert_eq!(
            on_fifth[..4],
            [
                EventBody::DeathClassified(DeathClassified {
                    at: at(job, 5),
                    cause: Cause::RuntimeDropped,
                    attested_by: AttestedBy::Core,
                    counted: false,
                    next_attempt_at: None,
                }),
                released(at(job, 5), ReleaseCause::Dead),
                job_finished(job, JobOutcome::Failed),
                failed_alert(job, "5 missed starts in a row"),
            ]
        );
        assert_eq!(
            alert_kinds(&sim),
            [AlertKind::StartDeadline, AlertKind::SubjectJobFailed],
            "round {round}"
        );
        assert_eq!(sim.state.alerts[0], on_host(job));
        assert_eq!(
            due(&sim),
            held(NoReview::Failed {
                job_id: JobId(job),
                until
            })
        );
        let (before, at_the_end) = around_the_end(&mut sim, Span::hours(6));
        assert_eq!(reviews_created(&before), vec![], "round {round}");
        assert_eq!(reviews_created(&at_the_end).len(), 1, "round {round}");
        assert_eq!(sim.state.alerts, [on_host(job)], "round {round}");
        job = review_of(&sim, HEAD);
    }

    assert_eq!(all_reviews(&sim).len(), 6);
    sim.assert_replays();
}

/// The core sets its timer to that time, so no poll and no host is needed.
#[test]
fn the_core_wakes_by_itself_for_the_next_review_of_a_head() {
    let (mut sim, job) = reviewed();
    runs_out_of_budget(&mut sim, job);
    let failed_at = sim.clock;
    // The host is lost, and the 2 h without a run are over.
    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::mins(10)).tick();
    sim.advance(Span::hours(2)).tick();

    assert_eq!(sim.state.next_due(), Some(failed_at + Span::hours(6)));
}

#[test]
fn the_next_head_after_a_failed_review_gets_its_own_at_once() {
    let (mut sim, job) = reviewed();
    rejected_five_times(&mut sim, job);
    repair(&mut sim, HEAD2);

    let decisions = sim.input(green(HEAD2));

    assert_eq!(
        reviews_created(&decisions),
        [(review_of(&sim, HEAD2), head(7, HEAD2))]
    );
}

#[test]
fn a_head_on_which_two_reviews_fail_at_the_relaunch_cap_gets_no_third() {
    let (mut sim, first) = reviewed();

    let on_first = runs_out_of_budget(&mut sim, first);
    let alerts_after_one = sim.state.alerts.len();
    let (before, at_the_end) = around_the_end(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);
    let on_second = runs_out_of_budget(&mut sim, second);
    let quiet = sim.wait(Span::mins(30));
    // The host is away, so that only the time says that a review is due.
    let later: Vec<EventBody> = (0..60)
        .flat_map(|_| sim.advance(Span::hours(1)).tick())
        .collect();
    sim.input(register("h1", 16, &[]));

    let failed = |job| failed_alert(job, "3 counted deaths");
    assert_eq!(on_first[3], failed(first));
    assert_eq!(alerts_after_one, 1);
    assert_eq!(reviews_created(&before), vec![]);
    assert_eq!(reviews_created(&at_the_end), [(second, head(7, HEAD))]);
    assert!(on_second.contains(&failed(second)), "{on_second:?}");
    assert!(
        on_second.contains(&EventBody::AlertRaised(unjudged(HEAD))),
        "{on_second:?}"
    );
    assert_eq!(quiet, vec![]);
    assert_eq!(due(&sim), held(NoReview::Spent));
    assert_eq!(reviews_created(&later), vec![]);
    assert_eq!(all_reviews(&sim).len(), 2);

    // The alert stands while the worker makes the next head.
    sim.input(unstick(1, "split this"));
    let worker = sim.current(1);
    sim.start(worker);
    sim.input(finish_with_branch(worker, HEAD2));
    let stands = sim.state.alerts.contains(&unjudged(HEAD));
    let on_new_head = sim.input(green(HEAD2));

    assert!(stands);
    assert!(on_new_head.contains(&EventBody::AlertCleared(unjudged(HEAD))));
    assert_eq!(
        reviews_created(&on_new_head),
        [(review_of(&sim, HEAD2), head(7, HEAD2))]
    );
    // The counts are per head: the old one is still spent.
    sim.input(green(HEAD));
    assert_eq!(due(&sim), held(NoReview::Spent));
    sim.assert_replays();
}

#[test]
fn the_alert_for_a_head_that_no_review_can_judge_ends_with_what_it_is_about() {
    let mut merged = observation(HEAD, Some(Conclusion::Success));
    merged.state = PrState::Merged;
    merged.merge_commit_sha = Some(HEAD2.into());
    for end in [closed(HEAD), observed(merged)] {
        let (mut sim, first) = reviewed();
        runs_out_of_budget(&mut sim, first);
        leap(&mut sim, Span::hours(6));
        let second = review_of(&sim, HEAD);
        runs_out_of_budget(&mut sim, second);

        // The core still requires `review` (F6-J65).
        let on_removal = sim.input(requiring(&["ci"]));
        let decisions = sim.input(end);

        assert_eq!(names(&on_removal), ["alert.raised"]);
        assert!(
            decisions.contains(&EventBody::AlertCleared(unjudged(HEAD))),
            "{decisions:?}"
        );
    }
}

/// One review at each cap: the rejects do not count towards the two.
#[test]
fn a_review_that_its_host_rejected_does_not_count_as_one_at_the_relaunch_cap() {
    let (mut sim, first) = reviewed();
    rejected_five_times(&mut sim, first);
    leap(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);
    runs_out_of_budget(&mut sim, second);
    leap(&mut sim, Span::hours(6));

    let third = review_of(&sim, HEAD);
    assert!(!sim.state.alerts.contains(&unjudged(HEAD)));
    runs_out_of_budget(&mut sim, third);
    assert!(sim.state.alerts.contains(&unjudged(HEAD)));
}

/// Two runs of each review died, and then its host rejected it. No review
/// failed at the relaunch cap, but the head has cost as many runs as two that
/// did.
#[test]
fn a_head_with_six_counted_deaths_in_rejected_reviews_gets_no_more() {
    let (mut sim, first) = reviewed();
    let mut job = first;
    let mut deaths = vec![];
    for round in 1..=3 {
        for attempt in 1..=2 {
            sim.start(at(job, attempt));
            sim.input(death(at(job, attempt), Cause::BudgetExceeded));
        }
        rejected_from(&mut sim, job, 3);
        deaths.push(sim.state.jobs[&JobId(job)].counted_deaths);
        assert_eq!(
            sim.state.alerts.contains(&unjudged(HEAD)),
            round == 3,
            "round {round}"
        );
        if round < 3 {
            leap(&mut sim, Span::hours(6));
            job = review_of(&sim, HEAD);
        }
    }

    assert_eq!(deaths, [2, 2, 2]);
    assert_eq!(due(&sim), held(NoReview::Spent));
    leap(&mut sim, Span::hours(60));
    assert_eq!(all_reviews(&sim).len(), 3);
    sim.assert_replays();
}

/// As the case above, where the runs that died are 2, 2 and 1. The limit is on
/// the deaths and not on the reviews.
#[test]
fn a_head_with_five_counted_deaths_gets_one_more_review_and_is_spent_after_it() {
    let (mut sim, first) = reviewed();
    let mut job = first;
    for deaths in [2, 2, 1] {
        for attempt in 1..=deaths {
            sim.start(at(job, attempt));
            sim.input(death(at(job, attempt), Cause::BudgetExceeded));
        }
        rejected_from(&mut sim, job, deaths + 1);
        assert_eq!(sim.state.jobs[&JobId(job)].counted_deaths, deaths);
        leap(&mut sim, Span::hours(6));
        job = review_of(&sim, HEAD);
    }

    let reviews_at_five = all_reviews(&sim).len();
    let unjudged_at_five = sim.state.alerts.contains(&unjudged(HEAD));
    let on_last = runs_out_of_budget(&mut sim, job);

    assert_eq!(reviews_at_five, 4);
    assert!(!unjudged_at_five);
    assert!(
        on_last.contains(&EventBody::AlertRaised(unjudged(HEAD))),
        "{on_last:?}"
    );
    assert_eq!(due(&sim), held(NoReview::Spent));
    sim.assert_replays();
}

// ---------- the alerts of a failed review (F6-J58) ----------

/// The alerts that `decisions` clear. The core was idle until the new review
/// ran.
fn cleared(decisions: &[EventBody]) -> Vec<Alert> {
    let alerts = decisions.iter().filter_map(|body| {
        let EventBody::AlertCleared(alert) = body else {
            return None;
        };
        Some(alert.clone())
    });
    alerts.filter(|a| a.kind != AlertKind::Idle).collect()
}

fn alert_kinds(sim: &Sim) -> Vec<AlertKind> {
    sim.state.alerts.iter().map(|a| a.kind).collect()
}

/// What the state holds after `rejected_five_times` of `job`.
fn five_rejects(job: u64) -> Vec<Alert> {
    let mut alerts: Vec<Alert> = (1..=5)
        .map(|attempt| Alert {
            kind: AlertKind::HostRejected,
            subject: Subject::Host {
                host_id: "h1".into(),
            },
            detail: format!("J-{job}/{attempt}: worktree-failed"),
        })
        .collect();
    alerts.push(Alert {
        kind: AlertKind::SubjectJobFailed,
        subject: Subject::Job { job_id: JobId(job) },
        detail: "5 rejects in a row that count, the last worktree-failed".into(),
    });
    alerts
}

#[test]
fn the_alerts_of_a_failed_review_on_a_host_end_when_it_starts_the_next_one() {
    let (mut sim, first) = reviewed();
    rejected_five_times(&mut sim, first);
    let of_first = five_rejects(first);
    assert_eq!(sim.state.alerts, of_first);

    let (before, on_create) = around_the_end(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);
    sim.input(minted(at(second, 1)));
    let on_accept = sim.input(accept("h1", at(second, 1)));
    let on_start = sim.input(started("h1", at(second, 1)));

    assert_eq!(cleared(&before), vec![]);
    assert_eq!(cleared(&on_create), of_first[5..]);
    assert_eq!(on_accept, vec![]);
    assert_eq!(cleared(&on_start), of_first[..5]);
    assert_eq!(sim.state.alerts, vec![]);
    sim.assert_replays();
}

/// Every retry raises alerts of its own, so those of the job before it end.
#[test]
fn a_host_that_rejects_the_next_review_too_has_the_alerts_of_that_one_only() {
    let (mut sim, first) = reviewed();
    rejected_five_times(&mut sim, first);
    leap(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);
    rejected_five_times(&mut sim, second);
    assert_eq!(sim.state.alerts, five_rejects(second));

    // The next head is another subject, so the failed review keeps its own
    // alert. What the host said about the old head is over.
    repair(&mut sim, HEAD2);
    sim.input(green(HEAD2));

    assert_eq!(sim.state.alerts, five_rejects(second)[5..]);
    sim.assert_replays();
}

/// The bad host is still bad when another one runs the review.
#[test]
fn the_alerts_on_a_host_stay_when_the_next_review_runs_on_another_one() {
    let (mut sim, first) = reviewed();
    rejected_five_times(&mut sim, first);
    // `h1` has no room any more, and `h2` has.
    sim.input(register("h1", 2, &[]));
    sim.input(enrol_host("h2"));
    let end = sim.clock + Span::hours(6);
    sim.wait(Span(end.0 - sim.clock.0 - 1));
    sim.input(register("h2", 16, &[]));
    sim.advance(Span(1)).tick();

    let second = review_of(&sim, HEAD);
    let placed_on = sim.state.attempt(at(second, 1)).unwrap().host_id.clone();
    sim.input(minted(at(second, 1)));
    sim.input(accept("h2", at(second, 1)));
    sim.input(started("h2", at(second, 1)));

    assert_eq!(placed_on, "h2".into());
    assert_eq!(sim.state.alerts, five_rejects(first)[..5]);
    sim.assert_replays();
}

/// A host that is lost before it answers has not shown that it is well.
#[test]
fn the_alerts_on_a_host_stay_when_it_is_lost_with_the_next_review() {
    let (mut sim, first) = reviewed();
    rejected_five_times(&mut sim, first);
    leap(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);

    sim.advance(Span::secs(30)).tick();
    sim.advance(Span::mins(10)).tick();

    assert_eq!(
        sim.attempt_state(at(second, 1)),
        AttemptState::Dead {
            cause: Cause::HostLost,
            counted: false
        }
    );
    assert_eq!(sim.state.alerts[..5], five_rejects(first)[..5]);
    sim.assert_replays();
}

/// `start-deadline` is about the host, and `infra-requeues` about the job.
#[test]
fn the_other_alerts_of_a_failed_review_end_too() {
    let (mut sim, first) = reviewed();
    for attempt in 1..=4 {
        sim.start(at(first, attempt));
        sim.input(register("h1", 16, &[at(first, attempt)]));
    }
    sim.input(minted(at(first, 5)));
    leap(&mut sim, Span::mins(10));
    rejected_from(&mut sim, first, 6);
    let mut of_first = alert_kinds(&sim);
    of_first.dedup();

    let on_create = leap(&mut sim, Span::hours(6));
    let second = review_of(&sim, HEAD);
    let mut while_it_waits = alert_kinds(&sim);
    while_it_waits.dedup();
    // The host misses this start too.
    sim.input(minted(at(second, 1)));
    leap(&mut sim, Span::mins(10));
    let on_h1: Vec<bool> = sim
        .state
        .alerts
        .iter()
        .map(|alert| alert.detail.starts_with(&format!("J-{second}")))
        .collect();

    assert_eq!(
        of_first,
        [
            AlertKind::InfraRequeues,
            AlertKind::StartDeadline,
            AlertKind::HostRejected,
            AlertKind::SubjectJobFailed
        ]
    );
    let kinds: Vec<AlertKind> = cleared(&on_create).iter().map(|a| a.kind).collect();
    assert_eq!(
        kinds,
        [AlertKind::InfraRequeues, AlertKind::SubjectJobFailed]
    );
    assert_eq!(
        while_it_waits,
        [AlertKind::StartDeadline, AlertKind::HostRejected]
    );
    assert_eq!(alert_kinds(&sim), [AlertKind::StartDeadline]);
    assert_eq!(on_h1, [true]);
    sim.assert_replays();
}

/// The head comes back by a force-push, so its next review is of the same
/// subject.
#[test]
fn the_alert_of_a_cancelled_review_ends_with_the_next_one_of_its_head() {
    let (mut sim, first) = reviewed();
    for attempt in 1..=5 {
        sim.start(at(first, attempt));
        sim.input(register("h1", 16, &[at(first, attempt)]));
    }
    sim.input(observed(observation(HEAD2, None)));
    let after_the_cancel = alert_kinds(&sim);

    let decisions = sim.input(green(HEAD));

    assert_eq!(sim.state.jobs[&JobId(first)].state, JobState::Cancelled);
    assert_eq!(after_the_cancel, [AlertKind::InfraRequeues]);
    assert_eq!(
        reviews_created(&decisions),
        [(review_of(&sim, HEAD), head(7, HEAD))]
    );
    assert_eq!(alert_kinds(&sim), []);
    sim.assert_replays();
}

// ---------- the way out: `unstick` (F6-J34) ----------

#[test]
fn an_unstick_takes_a_row_whose_heads_last_review_failed_and_holds_the_next_one() {
    for caps in 1..=2 {
        let (mut sim, first) = reviewed();
        let while_first_runs = sim.state.can_unstick(TaskId(1)).is_ok();
        runs_out_of_budget(&mut sim, first);
        if caps == 2 {
            assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
            leap(&mut sim, Span::hours(6));
            let while_second_runs = sim.state.can_unstick(TaskId(1)).is_ok();
            assert!(!while_second_runs);
            let second = review_of(&sim, HEAD);
            runs_out_of_budget(&mut sim, second);
        }
        let end = sim.clock + Span::hours(7);
        sim.input(hard_stop(end));

        let decisions = sim.input(unstick(1, "split this"));
        let while_it_waits = due(&sim);
        leap(&mut sim, Span(Span::hours(7).0 - 1));
        let before = all_reviews(&sim).len();
        sim.advance(Span(1)).tick();

        assert!(!while_first_runs);
        assert_eq!(decisions[0].type_name(), "queue.held");
        let expected = if caps == 1 {
            NoReview::UnstickWaits
        } else {
            NoReview::Spent
        };
        assert_eq!(while_it_waits, held(expected));
        assert_eq!(before, caps);
        // The STOP ended, and the worker has the reason.
        let worker = sim.current(1);
        assert_eq!(sim.attempt_state(worker), AttemptState::Assigned);
        let task = &sim.state.tasks[&TaskId(1)];
        assert_eq!(task.unstick, None);
        assert_eq!(task.unstuck_for.as_deref(), Some("split this"));
        assert_eq!(all_reviews(&sim).len(), caps);
        sim.assert_replays();
    }
}

#[test]
fn an_unstick_takes_no_row_for_a_failed_review_that_is_beside_the_point() {
    let failed = |sim: &mut Sim| {
        let job = review_of(sim, HEAD);
        rejected_five_times(sim, job);
    };
    // The repo asks for no review.
    let mut not_required = landing_on(&["ci"]);
    let (job, _) = place_review(&mut not_required, head(7, HEAD));
    rejected_five_times(&mut not_required, job);
    // GitHub shows another head.
    let (mut moved, _) = reviewed();
    failed(&mut moved);
    moved.input(observed(observation(HEAD2, None)));
    // An earlier review judged the head.
    let mut judged = opened();
    judge(&mut judged, head(7, HEAD), "pass", &[]);
    let (job, _) = place_review(&mut judged, head(7, HEAD));
    rejected_five_times(&mut judged, job);

    for sim in [not_required, moved, judged] {
        assert!(sim.state.can_unstick(TaskId(1)).is_err());
    }
}

/// The reason belongs to the job that the `unstick` started.
#[test]
fn the_next_job_of_the_row_does_not_have_the_reason_of_an_unstick() {
    let mut sim = opened();
    sim.input(red(HEAD));
    sim.input(unstick(1, "red PR"));
    let worker = sim.current(1);
    sim.start(worker);
    let reason = |sim: &Sim| sim.state.tasks[&TaskId(1)].unstuck_for.clone();
    assert_eq!(reason(&sim), Some("red PR".into()));
    sim.input(finish_with_branch(worker, HEAD));

    sim.input(closed(HEAD));

    assert_ne!(sim.current(1).job_id, worker.job_id);
    assert_eq!(reason(&sim), None);
}

// ---------- a review that no runtime or daemon can give ----------

fn no_reviewer() -> Alert {
    Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Repo { repo: REPO.into() },
        detail: "the ruleset requires `review`, and `tiers.complex` names no runtime".into(),
    }
}

/// The core starts, and the repo that needs no review goes on (F6-J35).
#[test]
fn a_repo_whose_reviews_no_runtime_can_give_raises_an_alert_and_the_others_land() {
    let gadgets = RepoName::from("acme/gadgets");
    let mut sim = Sim::ready();
    enrol_repo(&mut sim, &gadgets, &["ci"]);

    let on_ruleset = sim.input(requiring(&["ci", "review"]));
    let empty_tier = {
        let mut config = config(None);
        config.tiers.insert(Tier::Complex, vec![]);
        sim.boot(config)
    };
    sim.input(register("h1", 16, &[]));

    assert_eq!(on_ruleset, vec![EventBody::AlertRaised(no_reviewer())]);
    assert_eq!(empty_tier, vec![]);
    assert_eq!(sim.state.alerts, [no_reviewer()]);

    open_pr(&mut sim, 1, 7, HEAD);
    sim.input(green(HEAD));
    let job = review_of(&sim, HEAD);
    assert_eq!(sim.state.attempt(at(job, 1)), None);
    assert_eq!(sim.state.landings[0].state, LandingState::Open);
    assert_eq!(sim.wait(Span::mins(30)), vec![]);
    // The alert of the repo says it, and none of its reviews says it again.
    assert_eq!(sim.state.alerts, [no_reviewer()]);

    open_pr_in(&mut sim, &gadgets, 2, HEAD2);
    let mut seen = observation(HEAD2, Some(Conclusion::Success));
    seen.repo = gadgets;
    let on_green = sim.input(observed(seen.clone()));
    seen.state = PrState::Merged;
    seen.merge_commit_sha = Some(HEAD.into());
    sim.input(observed(seen));
    assert_eq!(on_green[0].type_name(), "lander.arm_requested");
    assert_eq!(sim.task_state(2), TaskState::Done { finished_by: None });
    assert_eq!(sim.state.landings[0].state, LandingState::Open);

    let with_tier = sim.boot(config_with_complex(None));
    sim.input(register("h1", 16, &[]));
    assert!(with_tier.contains(&EventBody::AlertCleared(no_reviewer())));
    assert!(sim.state.attempt(at(job, 1)).is_some());
    sim.assert_replays();
}

/// F5-J44: a daemon of minor 1 writes neither the last verdict nor the task, so
/// its run cannot answer.
#[test]
fn a_review_waits_for_a_daemon_that_writes_the_last_verdict_and_the_task() {
    let mut old = registration("h1", 16, &[]);
    old.protocol.minor = 1;
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(EventBody::HostRegistered(old));
    let mut sim = opened_on(sim);

    let decisions = sim.input(green(HEAD));
    let job = review_of(&sim, HEAD);
    let quiet = sim.wait(Span::mins(30));
    let on_new_daemon = sim.input(register("h1", 16, &[]));

    let unfittable = Alert {
        kind: AlertKind::Unfittable,
        subject: Subject::Job { job_id: JobId(job) },
        detail: "no registered host has the tags and the capacity, with a daemon of protocol \
                 minor 2 or later"
            .into(),
    };
    assert_eq!(decisions[1], job_held(job, no_slot(&[])));
    assert_eq!(
        decisions.last(),
        Some(&EventBody::AlertRaised(unfittable.clone()))
    );
    assert_eq!(quiet, vec![]);
    assert!(on_new_daemon.contains(&attempt_created(at(job, 1), "h1", AttemptReason::First)));
    assert!(on_new_daemon.contains(&EventBody::AlertCleared(unfittable)));
    sim.assert_replays();
}
