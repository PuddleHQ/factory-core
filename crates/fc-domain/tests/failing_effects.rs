//! F6-J36 and F6-J37: an effect on GitHub that keeps failing raises an
//! alert, and one that GitHub refuses for good is not tried until something
//! changes. A disarm is tried for ever.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;

const NOT_FOUND: &str = "GitHub answered 404: Not Found";

fn failed(effect: &Effect, refusals: u32, failing_s: u32) -> EventBody {
    EventBody::EffectFailed(EffectFailed {
        effect: effect.clone(),
        refusals,
        failing_s,
        reason: NOT_FOUND.into(),
    })
}

fn given_up(effect: &Effect) -> EventBody {
    EventBody::EffectGivenUp(EffectGivenUp {
        effect: effect.clone(),
    })
}

fn retried() -> EventBody {
    EventBody::EffectRetried(EffectRetried {
        reason: "the token has the scope now".into(),
    })
}

fn alert(kind: AlertKind, subject: Subject, detail: &str) -> Alert {
    Alert {
        kind,
        subject,
        detail: format!("{detail}: {NOT_FOUND}"),
    }
}

/// `what`, given up at the time of the test's clock.
fn given_up_text(what: &str) -> String {
    format!(
        "{what} (given up at {}; `core effect retry --reason <text>` tries it again)",
        T0.0
    )
}

fn settings() -> Effect {
    Effect::RepoSettings { repo: REPO.into() }
}

fn settings_alert() -> Alert {
    alert(
        AlertKind::EffectFailing,
        Subject::Repo { repo: REPO.into() },
        "apply the repo settings",
    )
}

fn settings_given_up_alert() -> Alert {
    alert(
        AlertKind::EffectFailing,
        Subject::Repo { repo: REPO.into() },
        &given_up_text("apply the repo settings"),
    )
}

fn owed_settings() -> Vec<Intent> {
    vec![Intent::ApplyRepoSettings { repo: REPO.into() }]
}

/// A core with one repo whose settings are not applied yet.
fn enrolled() -> Sim {
    let mut sim = Sim::new();
    sim.boot(config(None));
    sim.input(enrol_repo());
    sim
}

/// `enrolled`, with its settings given up.
fn settings_given_up() -> Sim {
    let mut sim = enrolled();
    assert_eq!(
        sim.input(failed(&settings(), 12, 1_111)),
        vec![
            given_up(&settings()),
            EventBody::AlertRaised(settings_given_up_alert())
        ]
    );
    sim
}

/// Issue 43: the settings of a repo that never apply name the repo and the
/// reason. Only refusals give them up, by count and by time.
#[test]
fn an_effect_alerts_after_fifteen_minutes_and_is_given_up_after_ten_refusals() {
    let raised = || EventBody::AlertRaised(settings_alert());
    let rows = [
        ((10, 899), vec![], owed_settings()),
        ((9, 900), vec![raised()], owed_settings()),
        ((0, 36_000), vec![raised()], owed_settings()),
        (
            (10, 900),
            vec![
                given_up(&settings()),
                EventBody::AlertRaised(settings_given_up_alert()),
            ],
            vec![],
        ),
    ];
    for ((refusals, failing_s), decided, owed) in rows {
        let mut sim = enrolled();

        let decisions = sim.input(failed(&settings(), refusals, failing_s));

        assert_eq!(decisions, decided, "{refusals} refusals, {failing_s} s");
        assert_eq!(sim.state.outbox(), owed);
        sim.assert_replays();
    }
}

#[test]
fn the_success_of_an_effect_clears_its_alert_and_forgets_its_failures() {
    let mut sim = enrolled();
    sim.input(failed(&settings(), 0, 900));

    let on_success = sim.input(settings_applied());

    assert_eq!(on_success, vec![EventBody::AlertCleared(settings_alert())]);
    assert_eq!(sim.state.failing_effects, vec![]);
}

#[test]
fn a_restarted_core_tries_a_given_up_effect_again_and_its_alert_stands() {
    let mut sim = settings_given_up();

    let on_boot = sim.boot(config(None));
    let owed = fold(&sim.log).outbox();
    let on_first = sim.input(failed(&settings(), 1, 1_111));
    let on_ninth = sim.input(failed(&settings(), 9, 1_366));
    let still_owed = sim.state.outbox();
    let first_alert = sim.state.alerts.clone();
    sim.advance(Span::hours(1));
    let on_tenth = sim.input(failed(&settings(), 10, 1_622));
    let second_alert = alert(
        AlertKind::EffectFailing,
        Subject::Repo { repo: REPO.into() },
        &format!(
            "apply the repo settings (given up at {}; `core effect retry --reason <text>` tries it again)",
            T0.0 + 3_600_000
        ),
    );

    assert_eq!((on_boot, owed), (vec![], owed_settings()));
    assert_eq!((on_first, on_ninth), (vec![], vec![]));
    assert_eq!(still_owed, owed_settings());
    assert_eq!(first_alert, vec![settings_given_up_alert()]);
    assert_eq!(
        on_tenth,
        vec![
            given_up(&settings()),
            EventBody::AlertCleared(settings_given_up_alert()),
            EventBody::AlertRaised(second_alert),
        ]
    );
    assert_eq!(sim.state.outbox(), vec![]);
    sim.assert_replays();
}

#[test]
fn an_operator_has_the_given_up_effects_tried_again() {
    let refused = Err(state::Refused(
        "no effect was given up: one that is still owed is tried by itself".into(),
    ));
    let mut failing = enrolled();
    failing.input(failed(&settings(), 9, 900));
    let mut sim = settings_given_up();
    let admitted = sim.state.admit(&retried());

    let on_retry = sim.input(retried());

    assert_eq!(failing.state.admit(&retried()), refused);
    assert_eq!(admitted, Ok(()));
    assert_eq!(on_retry, vec![]);
    assert_eq!(sim.state.outbox(), owed_settings());
    assert_eq!(sim.state.alerts, vec![settings_given_up_alert()]);
    assert_eq!(sim.state.admit(&retried()), refused);
}

/// The alert follows the newest reason, so it says what is wrong now.
#[test]
fn a_new_reason_replaces_the_alert() {
    let mut sim = enrolled();
    sim.input(failed(&settings(), 0, 900));
    let forbidden = "GitHub answered 403: Forbidden";

    let decisions = sim.input(EventBody::EffectFailed(EffectFailed {
        effect: settings(),
        refusals: 1,
        failing_s: 1_200,
        reason: forbidden.into(),
    }));

    assert_eq!(
        decisions,
        vec![
            EventBody::AlertCleared(settings_alert()),
            EventBody::AlertRaised(Alert {
                detail: format!("apply the repo settings: {forbidden}"),
                ..settings_alert()
            }),
        ]
    );
}

#[test]
fn the_failure_of_an_effect_that_is_not_owed_changes_nothing() {
    let mut sim = Sim::ready();

    let decisions = sim.input(failed(&settings(), 12, 1_111));

    assert_eq!(decisions, vec![]);
    assert_eq!(sim.state.failing_effects, vec![]);
}

/// T-1 finished on its branch, so its pull request is owed.
fn finished() -> (Sim, AttemptRef) {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    (sim, at)
}

fn arm(head_sha: &str) -> Effect {
    Effect::Arm {
        pr: pr(7),
        head_sha: head_sha.into(),
    }
}

fn is_owed(sim: &Sim, effect: &Effect) -> bool {
    sim.state
        .outbox()
        .iter()
        .any(|intent| intent.effect().as_ref() == Some(effect))
}

#[test]
fn an_arm_given_up_leaves_the_arm_of_a_new_head_owed() {
    let (mut sim, _) = finished();
    sim.input(pr_opened(7, HEAD));
    sim.input(green(HEAD));
    let of_head = alert(
        AlertKind::EffectFailing,
        Subject::Pr { pr: pr(7) },
        &given_up_text(&format!("turn auto-merge on for {HEAD}")),
    );
    let on_failure = sim.input(failed(&arm(HEAD), 12, 1_111));
    let owed = is_owed(&sim, &arm(HEAD));

    let on_push = sim.input(observed(observation(HEAD2, None)));

    assert_eq!(
        on_failure,
        vec![
            given_up(&arm(HEAD)),
            EventBody::AlertRaised(of_head.clone())
        ]
    );
    assert!(!owed);
    assert_eq!(on_push, vec![EventBody::AlertCleared(of_head)]);
    assert_eq!(sim.state.failing_effects, vec![]);
}

/// The STOP takes the arm back. Its alert ends in the same pass, and not at
/// the next event.
#[test]
fn the_alert_of_a_failing_arm_ends_with_the_landing_stop_that_takes_the_arm_back() {
    let (mut sim, _) = finished();
    sim.input(pr_opened(7, HEAD));
    sim.input(green(HEAD));
    sim.input(failed(&arm(HEAD), 0, 900));

    let on_stop = sim.input(EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(1),
        reason: "release freeze".into(),
    }));

    assert_eq!(
        on_stop,
        [EventBody::AlertCleared(alert(
            AlertKind::EffectFailing,
            Subject::Pr { pr: pr(7) },
            &format!("turn auto-merge on for {HEAD}"),
        ))]
    );
    assert_eq!(sim.state.failing_effects, []);
}

/// The task of a pull request that cannot be opened is `running` with no
/// attempt. A new worker job is a way out when the branch is at fault.
#[test]
fn an_unstick_takes_a_task_whose_pull_request_cannot_be_opened() {
    let (mut sim, at) = finished();
    let open = Effect::OpenPr {
        task_id: TaskId(1),
        at,
    };
    let refused = Err(state::Refused(
        "T-1 is Running: unstick needs blocked relaunch-cap, or running or blocked with a red, \
         conflicting, queue-failed, refused or unqueued PR"
            .into(),
    ));

    let at_first = sim.state.can_unstick(TaskId(1));
    sim.input(failed(&open, 10, 899));
    let before_the_alert = sim.state.can_unstick(TaskId(1));
    let decisions = sim.input(failed(&open, 12, 1_111));

    assert_eq!(at_first, refused);
    assert_eq!(before_the_alert, refused);
    assert_eq!(
        decisions,
        vec![
            given_up(&open),
            EventBody::AlertRaised(alert(
                AlertKind::EffectFailing,
                Subject::Task { task_id: TaskId(1) },
                &given_up_text(&format!("open the pull request of {at}")),
            )),
        ]
    );
    assert_eq!(sim.state.can_unstick(TaskId(1)), Ok(()));
    let on_unstick = sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "the branch has no commit".into(),
    }));
    assert_eq!(on_unstick[0].type_name(), "job.created");
}

#[test]
fn an_unstick_does_not_take_a_task_for_the_pull_request_of_another() {
    let (mut sim, first) = finished();
    let second = sim.start_task(2);
    let payload = worker_payload(&serde_json::json!({
        "outcome": "finish",
        "branch": {"name": "task/T-2", "head_sha": HEAD2}
    }));
    sim.input(result(
        second,
        payload,
        Some(attestation("task/T-2", HEAD2)),
    ));
    let open = Effect::OpenPr {
        task_id: TaskId(2),
        at: second,
    };

    sim.input(failed(&open, 12, 1_111));

    assert_ne!(first, second);
    assert_eq!(sim.state.can_unstick(TaskId(2)), Ok(()));
    assert!(sim.state.can_unstick(TaskId(1)).is_err());
}

#[test]
fn a_tokens_effects_are_about_its_job() {
    let (mut sim, at) = finished();
    sim.input(pr_opened(7, HEAD));
    let fingerprint = format!("fp-{at}");
    let revoke = Effect::RevokeToken {
        at,
        fingerprint: fingerprint.clone(),
    };
    let on_revoke = sim.input(failed(&revoke, 12, 1_111));
    let mut waiting = Sim::ready();
    waiting.input(add_task(1, Priority::P2));
    let new = waiting.current(1);
    let on_mint = waiting.input(failed(&Effect::MintToken { at: new }, 0, 900));
    let job = |at: AttemptRef| Subject::Job { job_id: at.job_id };

    assert_eq!(
        on_revoke,
        vec![
            given_up(&revoke),
            EventBody::AlertRaised(alert(
                AlertKind::EffectFailing,
                job(at),
                &given_up_text(&format!("revoke token {fingerprint} of {at}")),
            )),
        ]
    );
    assert_eq!(
        on_mint,
        vec![EventBody::AlertRaised(alert(
            AlertKind::EffectFailing,
            job(new),
            &format!("mint the token of {new}"),
        ))]
    );
}

/// T-1's armed PR with a pushed head nobody attested: its disarm is owed.
fn disarm_owed() -> (Sim, Effect) {
    let (mut sim, _) = finished();
    sim.input(pr_opened(7, HEAD));
    sim.input(green(HEAD));
    sim.input(EventBody::LanderArmed(LanderArm {
        pr: pr(7),
        head_sha: HEAD.into(),
    }));
    let mut pushed = observation(HEAD2, Some(Conclusion::Success));
    pushed.auto_merge = true;
    sim.input(observed(pushed));
    (sim, Effect::Disarm { pr: pr(7) })
}

/// F6-J37: while a disarm fails, GitHub may merge a head nobody attested.
#[test]
fn a_failing_disarm_raises_its_own_alert_after_two_minutes_and_is_never_given_up() {
    let (mut sim, disarm) = disarm_owed();
    let raised = alert(
        AlertKind::DisarmFailing,
        Subject::Pr { pr: pr(7) },
        "turn auto-merge off and take the head out of the merge queue, and until then GitHub can merge \
         the head",
    );

    let early = sim.input(failed(&disarm, 7, 119));
    let on_time = sim.input(failed(&disarm, 8, 120));
    let much_later = sim.input(failed(&disarm, 5_000, 150_000));
    let on_boot = sim.boot(config(None));
    let owed = is_owed(&sim, &disarm);
    let alerts = sim.state.alerts.clone();
    let on_disarmed = sim.input(EventBody::LanderDisarmed(LanderDisarm {
        pr: pr(7),
        head_sha: HEAD2.into(),
        reason: DisarmReason::HeadMoved,
    }));

    assert_eq!(early, vec![]);
    assert_eq!(on_time, vec![EventBody::AlertRaised(raised.clone())]);
    assert_eq!((much_later, on_boot), (vec![], vec![]));
    assert!(owed);
    assert_eq!(alerts, vec![raised.clone()]);
    assert!(on_disarmed.contains(&EventBody::AlertCleared(raised)));
    assert_eq!(sim.state.failing_effects, vec![]);
}
