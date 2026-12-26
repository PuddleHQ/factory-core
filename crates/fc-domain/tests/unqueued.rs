//! Flow 6 §5: a head that the core armed and that GitHub does not queue
//! (F6-J90 to J95).

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{LandingRecord, Refused};
use fc_domain::*;

const GREEN: Option<Conclusion> = Some(Conclusion::Success);

/// What GitHub shows of PR 7 at `sha`, with auto-merge on and no queue entry.
fn waiting(sha: &str, says: MergeState) -> PrObserved {
    PrObserved {
        auto_merge: true,
        merge_state: says,
        ..observation(sha, GREEN)
    }
}

fn clean() -> PrObserved {
    waiting(HEAD, MergeState::Clean)
}

fn queued() -> PrObserved {
    PrObserved {
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: None,
            commit_sha: None,
        }),
        ..clean()
    }
}

/// Records what a poll at the clock of `sim` shows.
fn poll(sim: &mut Sim, seen: PrObserved) -> Vec<EventBody> {
    let observed_at = sim.clock;
    sim.input(observed(PrObserved {
        observed_at,
        ..seen
    }))
}

/// `poll`, after `span` in which nothing came.
fn poll_after(sim: &mut Sim, span: Span, seen: PrObserved) -> Vec<EventBody> {
    let mut decisions = sim.wait(span);
    decisions.extend(poll(sim, seen));
    decisions
}

fn the_arm(sha: &str) -> LanderArm {
    LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    }
}

fn arm_requested(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(the_arm(sha))
}

fn disarm(reason: DisarmReason) -> LanderDisarm {
    LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason,
    }
}

fn disarm_requested(reason: DisarmReason) -> EventBody {
    EventBody::LanderDisarmRequested(disarm(reason))
}

fn disarmed(reason: DisarmReason) -> EventBody {
    took_out(disarm(reason))
}

fn left_out() -> Vec<EventBody> {
    vec![disarm_requested(DisarmReason::NotQueued)]
}

/// PR 7 at `HEAD`, which the core armed with its required checks green. No
/// poll came since.
fn armed_pr() -> Sim {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let mut seen = clean();
    seen.auto_merge = false;
    seen.merge_state = MergeState::Unknown;
    assert_eq!(poll(&mut sim, seen), [arm_requested(HEAD)]);
    sim.input(armed(HEAD));
    sim
}

/// `armed_pr`, and a poll shows that GitHub could merge the head now.
fn passed_over() -> Sim {
    let mut sim = armed_pr();
    assert_eq!(poll(&mut sim, clean()), []);
    sim
}

/// GitHub does what the core asked for, off and on.
fn arm_again(sim: &mut Sim) {
    assert_eq!(
        sim.input(disarmed(DisarmReason::NotQueued)),
        [arm_requested(HEAD)]
    );
    sim.input(armed(HEAD));
}

/// `passed_over`, armed `arms` times in vain. The last disarm is not read back.
fn given_up_after(arms: usize) -> (Sim, Vec<EventBody>) {
    let mut sim = passed_over();
    let mut last = poll_after(&mut sim, Span::mins(2), clean());
    for _ in 1..arms {
        arm_again(&mut sim);
        poll(&mut sim, clean());
        last = poll_after(&mut sim, Span::mins(2), clean());
    }
    (sim, last)
}

fn record(sim: &Sim) -> &LandingRecord {
    sim.state.landing(&pr(7)).expect("PR 7 has a record")
}

fn not_queued(detail: &str) -> Alert {
    Alert {
        kind: AlertKind::PrNotQueued,
        subject: Subject::Pr { pr: pr(7) },
        detail: detail.into(),
    }
}

const AFTER_ARMS: &str = "1111111111111111111111111111111111111111: GitHub could merge it and did \
     not queue it after 3 arms. The core arms it again each time GitHub could merge it for 30 \
     min. Add it to the merge queue on GitHub, or get a new head with `core task unstick T-1 --surgery <S-n> --reason <text>`";

const HELD: &str = "1111111111111111111111111111111111111111: it is armed, its required checks \
     pass, and after 15 min GitHub said `blocked`. Look on GitHub for the rule that holds it, \
     such as a missing code scanning result, or get a new head with `core task unstick T-1 --surgery <S-n> --reason <text>`";

const SCANNING: &str = "1111111111111111111111111111111111111111: it is armed, its required \
     checks pass, and after 15 min GitHub said `unstable`, while these checks still ran: Analyze, \
     CodeQL. Look on GitHub for the rule that holds it, such as a missing code scanning result, \
     or get a new head with `core task unstick T-1 --surgery <S-n> --reason <text>`";

const NOT_STUCK: &str = "T-1 is Running: unstick needs blocked relaunch-cap, or running or blocked with a \
     red, conflicting, queue-failed, refused or unqueued PR, or one that was merged into another branch";

fn landing_stop() -> EventBody {
    EventBody::StopSet(StopSet {
        scope: StopScope::Landing,
        until: T0 + Span::hours(9),
        reason: "release freeze".into(),
    })
}

fn landing_stop_ends() -> EventBody {
    EventBody::StopCleared(StopCleared {
        scope: StopScope::Landing,
    })
}

#[test]
fn a_head_that_github_could_merge_and_does_not_queue_is_armed_again_after_two_minutes() {
    let mut sim = passed_over();

    let before = poll_after(&mut sim, Span::secs(119), clean());
    let after = poll_after(&mut sim, Span::secs(1), clean());
    let off = sim.input(disarmed(DisarmReason::NotQueued));
    let on = sim.input(armed(HEAD));
    let entry = poll(&mut sim, queued());

    assert_eq!(before, []);
    assert_eq!(after, left_out());
    assert_eq!(off, [arm_requested(HEAD)]);
    assert_eq!((on, entry), (vec![], vec![]));
    assert_eq!(record(&sim).state, LandingState::Queued);
    sim.assert_replays();
}

/// Each state in which GitHub merges, and each check that is not required has
/// ended.
#[test]
fn every_state_in_which_github_merges_starts_the_wait() {
    for says in [
        MergeState::Clean,
        MergeState::HasHooks,
        MergeState::Unstable,
    ] {
        let mut sim = armed_pr();
        poll(&mut sim, waiting(HEAD, says));

        let after = poll_after(&mut sim, Span::mins(2), waiting(HEAD, says));

        assert_eq!(after, left_out(), "{says:?}");
    }
}

/// Without news no poll is recorded, so the old answer does not tell.
#[test]
fn time_alone_arms_nothing_again() {
    let mut sim = passed_over();

    assert_eq!(sim.wait(Span::hours(1)), []);
}

#[test]
fn github_working_out_the_merge_state_neither_starts_nor_ends_the_wait() {
    let unknown = || waiting(HEAD, MergeState::Unknown);
    let mut never = armed_pr();
    let mut between = passed_over();

    let not_started = poll_after(&mut never, Span::hours(1), unknown());
    let started_late = poll(&mut never, clean());
    let no_answer = poll_after(&mut between, Span::mins(2), unknown());
    let answer = poll_after(&mut between, Span::secs(1), clean());

    assert_eq!((not_started, started_late), (vec![], vec![]));
    assert_eq!((no_answer, answer), (vec![], left_out()));
}

#[test]
fn a_repo_without_a_merge_queue_keeps_its_arm() {
    let mut sim = armed_pr();
    let EventBody::RepoSettingsApplied(settings) = settings_applied() else {
        unreachable!("the helper makes this event")
    };
    sim.input(EventBody::RepoSettingsApplied(RepoSettingsApplied {
        merge_queue: false,
        ..settings
    }));
    poll(&mut sim, clean());

    assert_eq!(poll_after(&mut sim, Span::hours(1), clean()), []);
    assert_eq!(record(&sim).unqueued, None);
}

#[test]
fn an_entry_starts_the_count_again_and_a_block_only_the_wait() {
    let mut entered = queued();
    entered.merge_state = MergeState::Unknown;
    let (mut sim, _) = given_up_after(1);
    arm_again(&mut sim);
    poll(&mut sim, held());
    let blocked = record(&sim).unqueued_arms;
    poll_after(&mut sim, Span::mins(2), entered);

    assert_eq!((blocked, record(&sim).unqueued_arms), (1, 0));

    let mut sim = passed_over();
    sim.wait(Span::secs(110));
    poll(&mut sim, waiting(HEAD, MergeState::Blocked));
    poll(&mut sim, clean());
    assert_eq!(poll_after(&mut sim, Span::secs(119), clean()), []);
    assert_eq!(poll_after(&mut sim, Span::secs(1), clean()), left_out());
}

/// GitHub passes over every other arm, and the queue fails the arms between
/// before their entry counts (F6-J111). A person has to look at that too.
#[test]
fn arms_that_github_passes_over_are_counted_across_entries_that_the_queue_fails_at_once() {
    let (mut sim, mut last) = given_up_after(1);
    let mut out = clean();
    out.auto_merge = false;

    for _ in 1..3 {
        arm_again(&mut sim);
        assert_eq!(poll_after(&mut sim, Span::secs(30), queued()), []);
        let failed = poll_after(&mut sim, Span::secs(60), out.clone());
        assert_eq!(failed, [arm_requested(HEAD)]);
        sim.input(armed(HEAD));
        poll(&mut sim, clean());
        last = poll_after(&mut sim, Span::mins(2), clean());
    }

    assert_eq!(
        last,
        [
            disarm_requested(DisarmReason::NotQueued),
            EventBody::AlertRaised(not_queued(AFTER_ARMS)),
        ]
    );
}

#[test]
fn a_new_head_between_off_and_on_is_not_armed_and_its_count_starts_at_zero() {
    let (mut sim, last) = given_up_after(3);
    assert_eq!(last.len(), 2);

    let pushed = poll(&mut sim, waiting(HEAD2, MergeState::Blocked));
    let off = sim.input(disarmed(DisarmReason::NotQueued));

    let fact = format!("the current attempt attested {HEAD}");
    assert_eq!(pushed, [EventBody::AlertCleared(not_queued(AFTER_ARMS))]);
    assert_eq!(
        off,
        [
            EventBody::LanderPrecheckRefused(LanderPrecheckRefused {
                pr: pr(7),
                head_sha: HEAD2.into(),
                rule: PrecheckRule::P1,
                binding_fact: fact.clone(),
            }),
            alert(
                AlertKind::PrRefused,
                Subject::Pr { pr: pr(7) },
                &unattested(HEAD2, &fact),
            ),
        ]
    );
    assert_eq!(record(&sim).unqueued_arms, 0);
}

/// A STOP never holds a disarm. The head stays off until the STOP ends, and
/// the pre-check answers anew.
#[test]
fn a_landing_stop_between_off_and_on_holds_the_arm_until_it_ends() {
    let (mut sim, _) = given_up_after(1);

    let stopped = sim.input(landing_stop());
    let off = sim.input(disarmed(DisarmReason::NotQueued));
    let released = sim.input(landing_stop_ends());

    assert_eq!((stopped, off), (vec![], vec![]));
    assert_eq!(released, [arm_requested(HEAD)]);
    assert_eq!(record(&sim).unqueued_arms, 1);
    sim.assert_replays();
}

/// Auto-merge that a person turned on is not the core's to repeat: it goes off
/// for its own reason, and a second time no sooner than before.
#[test]
fn auto_merge_of_a_person_is_taken_off_as_before() {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let theirs = PrObserved {
        checks: vec![check(None)],
        ..clean()
    };

    let taken_off = poll(&mut sim, theirs.clone());
    let later = poll_after(&mut sim, Span::hours(1), theirs);

    assert_eq!(taken_off, [disarm_requested(DisarmReason::NotArmed)]);
    assert!(!later.contains(&disarm_requested(DisarmReason::NotQueued)));
    assert_eq!(record(&sim).unqueued, None);
}

#[test]
fn three_arms_in_vain_raise_an_alert_and_the_core_goes_on_every_half_hour() {
    let (_, second) = given_up_after(2);
    let (mut sim, third) = given_up_after(3);
    assert_eq!(second, left_out());
    assert_eq!(
        third,
        [
            disarm_requested(DisarmReason::NotQueued),
            EventBody::AlertRaised(not_queued(AFTER_ARMS)),
        ]
    );

    arm_again(&mut sim);
    poll(&mut sim, clean());
    let before = poll_after(&mut sim, Span::secs(30 * 60 - 1), clean());
    let fourth = poll_after(&mut sim, Span::secs(1), clean());
    arm_again(&mut sim);
    let entry = poll(&mut sim, queued());

    assert_eq!(before, []);
    assert_eq!(fourth, left_out());
    assert_eq!(entry, [EventBody::AlertCleared(not_queued(AFTER_ARMS))]);
    sim.assert_replays();
}

/// GitHub says yes for 130 s and no for 20 s, in turn. That is one alert, and
/// no arm every few minutes for ever.
#[test]
fn a_block_between_the_arms_ends_neither_the_count_nor_the_alert() {
    let mut sim = armed_pr();
    let mut decisions = Vec::new();
    for _ in 0..24 {
        poll(&mut sim, clean());
        let after = poll_after(&mut sim, Span::secs(130), clean());
        if after.contains(&disarm_requested(DisarmReason::NotQueued)) {
            arm_again(&mut sim);
        }
        decisions.extend(after);
        decisions.extend(poll(&mut sim, held()));
        sim.wait(Span::secs(20));
    }

    assert_eq!(
        decisions,
        [
            disarm_requested(DisarmReason::NotQueued),
            disarm_requested(DisarmReason::NotQueued),
            disarm_requested(DisarmReason::NotQueued),
            EventBody::AlertRaised(not_queued(AFTER_ARMS)),
        ]
    );
}

// ---------- the alert after three arms ends when its text is not true ----------

/// `given_up_after(3)`, and the core armed the head once more.
fn three_arms() -> Sim {
    let (mut sim, _) = given_up_after(3);
    arm_again(&mut sim);
    assert_eq!(sim.state.alerts, [not_queued(AFTER_ARMS)]);
    sim
}

/// The core does not arm beside a worker. A person who puts the old head in
/// the queue then would merge it while the worker makes a new one.
#[test]
fn unstick_ends_the_alert_after_three_arms() {
    let mut sim = three_arms();

    let decisions = sim.input(unstick());
    let worker = sim.current(1);
    sim.input(disarmed(DisarmReason::LiveAttempt));
    sim.start(worker);
    let mut off = clean();
    off.auto_merge = false;
    let meanwhile = poll_after(&mut sim, Span::mins(5), off);

    assert!(decisions.contains(&attempt_created(worker, "h1", AttemptReason::Unstick)));
    assert!(decisions.contains(&EventBody::AlertCleared(not_queued(AFTER_ARMS))));
    assert_eq!(meanwhile, []);
    assert_eq!(sim.state.alerts, []);
}

/// The arm ends, and the pre-check then refuses the head (P2, F6-J186).
#[test]
fn another_base_ends_the_alert_after_three_arms() {
    let mut sim = three_arms();
    let mut moved = clean();
    moved.base = "other".into();

    let decisions = poll(&mut sim, moved);

    assert_eq!(
        decisions,
        [
            disarm_requested(DisarmReason::NotArmed),
            EventBody::AlertCleared(not_queued(AFTER_ARMS))
        ]
    );
}

#[test]
fn a_newly_required_review_ends_the_alert_after_three_arms() {
    let mut sim = three_arms();

    let decisions = sim.input(requiring(&["ci", "review"]));

    assert!(decisions.contains(&disarm_requested(DisarmReason::Unreviewed)));
    assert!(decisions.contains(&EventBody::AlertCleared(not_queued(AFTER_ARMS))));
    assert_eq!(record(&sim).unqueued_arms, 3);
}

#[test]
fn a_conflict_ends_the_alert_after_three_arms() {
    let mut sim = three_arms();
    let mut conflicting = waiting(HEAD, MergeState::Unknown);
    conflicting.mergeable = Mergeable::Conflicting;

    let decisions = poll(&mut sim, conflicting);

    assert!(decisions.contains(&EventBody::AlertCleared(not_queued(AFTER_ARMS))));
    assert_eq!(record(&sim).state, LandingState::Conflict);
}

/// The core arms nothing during the STOP, and the STOP says that nothing is to
/// land. A new head is still the driver's to ask for.
#[test]
fn a_landing_stop_ends_the_alert_after_three_arms_until_it_is_over() {
    let mut sim = three_arms();

    let stopped = sim.input(landing_stop());
    let can_unstick = sim.state.can_unstick(TaskId(1));
    sim.input(disarmed(DisarmReason::LandingStop));
    let released = sim.input(landing_stop_ends());

    assert_eq!(
        stopped,
        [
            disarm_requested(DisarmReason::LandingStop),
            EventBody::AlertCleared(not_queued(AFTER_ARMS)),
        ]
    );
    assert_eq!(can_unstick, Ok(()));
    assert_eq!(
        released,
        [
            arm_requested(HEAD),
            EventBody::AlertRaised(not_queued(AFTER_ARMS)),
        ]
    );
}

/// The STOP takes the head out, and that is no arm in vain.
#[test]
fn a_landing_stop_does_not_count_as_an_arm_that_github_passed_over() {
    let mut sim = passed_over();
    let mut off = clean();
    off.auto_merge = false;

    let stopped = sim.input(landing_stop());
    sim.input(disarmed(DisarmReason::LandingStop));
    let later = poll_after(&mut sim, Span::mins(5), off);
    let released = sim.input(landing_stop_ends());

    assert_eq!(stopped, [disarm_requested(DisarmReason::LandingStop)]);
    assert_eq!(later, []);
    assert_eq!(released, [arm_requested(HEAD)]);
    assert_eq!(record(&sim).unqueued_arms, 0);
}

/// The core holds the head itself now, so the rule on GitHub is no question.
#[test]
fn a_landing_stop_ends_the_alert_of_a_head_that_github_blocks() {
    let mut sim = armed_pr();
    poll(&mut sim, held());
    poll_after(&mut sim, Span::mins(15), held());

    let stopped = sim.input(landing_stop());

    assert_eq!(
        stopped,
        [
            disarm_requested(DisarmReason::LandingStop),
            EventBody::AlertCleared(not_queued(HELD)),
        ]
    );
    assert_eq!(
        sim.state.can_unstick(TaskId(1)),
        Err(Refused(NOT_STUCK.into()))
    );
}

/// The disarm is no failure of the queue and no fault of the task.
#[test]
fn the_disarms_leave_no_other_trace() {
    let (mut sim, _) = given_up_after(3);
    arm_again(&mut sim);

    let failed = sim
        .state
        .alerts
        .iter()
        .filter(|alert| alert.kind != AlertKind::PrNotQueued)
        .count();

    assert_eq!(failed, 0);
    assert_eq!(sim.state.jobs.len(), 1);
    assert_eq!(record(&sim).state, LandingState::Armed);
    assert!(!record(&sim).was_queued);
}

// ---------- a head that GitHub says it could not merge (F6-J94) ----------

fn held() -> PrObserved {
    waiting(HEAD, MergeState::Blocked)
}

#[test]
fn an_armed_head_that_github_blocks_for_a_quarter_raises_an_alert_and_keeps_its_arm() {
    let mut sim = passed_over();
    poll(&mut sim, held());

    let before = poll_after(&mut sim, Span::secs(15 * 60 - 1), held());
    let after = poll_after(&mut sim, Span::secs(1), held());
    let unknown = poll(&mut sim, waiting(HEAD, MergeState::Unknown));
    let freed = poll(&mut sim, clean());

    assert_eq!(before, []);
    assert_eq!(after, [EventBody::AlertRaised(not_queued(HELD))]);
    assert_eq!(unknown, []);
    assert_eq!(freed, [EventBody::AlertCleared(not_queued(HELD))]);
    assert_eq!(record(&sim).state, LandingState::Armed);
    sim.assert_replays();
}

/// Before the end of the wait GitHub said no, and after it nothing yet.
#[test]
fn a_block_that_github_does_not_repeat_after_the_wait_raises_no_alert() {
    let unknown = || waiting(HEAD, MergeState::Unknown);
    let mut sim = armed_pr();
    poll(&mut sim, held());
    poll_after(&mut sim, Span::mins(2), held());

    let after = poll_after(&mut sim, Span::mins(14), unknown());
    let later = poll_after(&mut sim, Span::mins(1), unknown());
    let blocked = poll_after(&mut sim, Span::mins(1), held());

    assert_eq!((after, later), (vec![], vec![]));
    assert_eq!(blocked, [EventBody::AlertRaised(not_queued(HELD))]);
}

/// What GitHub shows of a head whose code scanning still runs.
fn scanning() -> PrObserved {
    let running = |name: &str| Check {
        name: name.into(),
        required: false,
        conclusion: None,
        run_id: None,
    };
    let mut seen = waiting(HEAD, MergeState::Unstable);
    seen.checks.extend([running("CodeQL"), running("Analyze")]);
    seen
}

#[test]
fn the_alert_names_the_checks_that_still_run() {
    let mut sim = armed_pr();
    poll(&mut sim, scanning());

    let after = poll_after(&mut sim, Span::mins(15), scanning());

    assert_eq!(after, [EventBody::AlertRaised(not_queued(SCANNING))]);
}

/// The text says which checks ran when the alert came. It ended and came back
/// for each check that ended (issue 105).
#[test]
fn a_check_that_ends_does_not_raise_the_alert_again() {
    let mut sim = armed_pr();
    poll(&mut sim, scanning());
    let raised = poll_after(&mut sim, Span::mins(15), scanning());

    let mut seen = scanning();
    let ended = seen.checks.iter().position(|check| check.name == "CodeQL");
    seen.checks[ended.expect("CodeQL runs")].conclusion = Some(Conclusion::Success);
    let one_ends = poll(&mut sim, seen);
    let blocked = poll(&mut sim, held());

    assert_eq!(raised, [EventBody::AlertRaised(not_queued(SCANNING))]);
    assert_eq!(one_ends, []);
    assert_eq!(
        blocked,
        [
            EventBody::AlertCleared(not_queued(SCANNING)),
            EventBody::AlertRaised(not_queued(HELD)),
        ],
        "another word of GitHub is another alert"
    );
}

/// `UNSTABLE` with a scan that still runs is what the live trial showed. The
/// scan is no reason to arm again, and none for an alert within the wait.
#[test]
fn a_slow_check_that_is_not_required_is_waited_for() {
    let mut sim = armed_pr();
    poll(&mut sim, scanning());

    let running = poll_after(&mut sim, Span::mins(14), scanning());
    let ended = poll(&mut sim, clean());
    let after = poll_after(&mut sim, Span::mins(2), clean());

    assert_eq!((running, ended), (vec![], vec![]));
    assert_eq!(after, left_out());
}

/// A required check that runs again explains the block, so the wait starts
/// when it passes.
#[test]
fn a_head_that_waits_for_a_required_check_is_not_held() {
    let pending = PrObserved {
        auto_merge: true,
        merge_state: MergeState::Blocked,
        ..observation(HEAD, None)
    };
    let mut sim = armed_pr();
    poll(&mut sim, pending.clone());

    let alone = poll_after(&mut sim, Span::hours(1), pending);
    let passed = poll(&mut sim, held());
    let after = poll_after(&mut sim, Span::mins(15), held());

    assert_eq!((alone, passed), (vec![], vec![]));
    assert_eq!(after, [EventBody::AlertRaised(not_queued(HELD))]);
}

fn unstick() -> EventBody {
    EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(1),
        reason: "GitHub scans only a new head".into(),
        surgery_id: None,
    })
}

/// Nothing but a new head frees a head that lacks a scan, and only a worker
/// makes one.
#[test]
fn unstick_takes_the_row_while_the_alert_stands_and_its_worker_ends_the_arm() {
    let mut sim = armed_pr();
    poll(&mut sim, held());
    let early = sim.state.can_unstick(TaskId(1));
    poll_after(&mut sim, Span::mins(15), held());

    let decisions = sim.input(unstick());

    assert_eq!(early, Err(Refused(NOT_STUCK.into())));
    let attempt = sim.current(1);
    assert_ne!(attempt.job_id, JobId(13));
    assert!(decisions.contains(&attempt_created(attempt, "h1", AttemptReason::Unstick)));
    assert!(decisions.contains(&disarm_requested(DisarmReason::LiveAttempt)));
    assert!(decisions.contains(&EventBody::AlertCleared(not_queued(HELD))));
}

/// No host is free, and meanwhile GitHub queues the head: it needs no worker.
#[test]
fn an_unstick_that_waits_ends_when_github_queues_the_head() {
    let mut sim = armed_pr();
    poll(&mut sim, held());
    poll_after(&mut sim, Span::mins(15), held());
    sim.advance(Span::secs(30)).tick();
    sim.input(unstick());

    let decisions = poll(&mut sim, queued());

    assert_eq!(
        decisions,
        [
            EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
                task_id: TaskId(1),
                reason: NOT_STUCK.into(),
            }),
            EventBody::AlertCleared(not_queued(HELD)),
        ]
    );
    assert_eq!(sim.state.tasks[&TaskId(1)].jobs, [JobId(13)]);
}

#[test]
fn unstick_takes_the_row_between_two_arms_too() {
    let (mut two, _) = given_up_after(2);
    let (mut three, _) = given_up_after(3);
    two.input(disarmed(DisarmReason::NotQueued));
    three.input(disarmed(DisarmReason::NotQueued));

    assert!(two.state.can_unstick(TaskId(1)).is_err());
    assert_eq!(three.state.can_unstick(TaskId(1)), Ok(()));
}

// ---------- the poller's news ----------

#[test]
fn the_first_answer_from_after_the_wait_is_news_and_no_other() {
    let mut sim = passed_over();
    let polled_at = sim.clock;
    let due = polled_at + Span::mins(2);

    assert!(!record(&sim).awaits_answer(polled_at + Span::secs(119)));
    assert!(record(&sim).awaits_answer(due));
    assert!(record(&sim).awaits_answer(due + Span::secs(1)));

    let blocked = held();
    poll(&mut sim, blocked.clone());
    poll_after(&mut sim, Span::mins(15), blocked);
    assert!(!record(&sim).awaits_answer(sim.clock + Span::mins(1)));
}

// ---------- what GitHub queues at that moment (F6-J93) ----------

/// The queue takes the head right after the arm, and a poll shows that before
/// the core reads its arm back.
#[test]
fn a_head_that_is_queued_before_its_arm_is_read_back_still_gets_the_read_back() {
    let (mut sim, _) = given_up_after(1);
    sim.input(disarmed(DisarmReason::NotQueued));
    let mut entry = queued();
    entry.auto_merge = false;
    poll(&mut sim, entry.clone());

    let arms = |sim: &Sim| {
        let is_arm = |intent: &Intent| matches!(intent, Intent::Arm { .. });
        sim.state.outbox().iter().filter(|i| is_arm(i)).count()
    };
    let owed = arms(&sim);
    sim.input(armed(HEAD));
    poll(&mut sim, entry);

    assert_eq!((owed, arms(&sim)), (1, 0));
    assert_eq!(record(&sim).state, LandingState::Queued);
    assert!(record(&sim).was_armed);
}

/// The answer to a poll from before the disarm comes after it, and shows the
/// entry that the disarm took out.
#[test]
fn an_entry_that_the_disarm_took_out_is_no_failure_of_the_queue() {
    let (mut sim, _) = given_up_after(1);
    let asked_at = sim.clock;
    sim.advance(Span::secs(2));
    sim.input(disarmed(DisarmReason::NotQueued));
    let old = PrObserved {
        observed_at: asked_at,
        ..queued()
    };
    let mut gone = clean();
    gone.auto_merge = false;

    sim.input(observed(old));
    let after_old = record(&sim).was_queued;
    sim.input(observed(PrObserved {
        observed_at: sim.clock,
        ..gone
    }));

    assert!(!after_old);
    assert_eq!(record(&sim).state, LandingState::Green);
}

/// Before that it can be the one that the disarm took out, in an answer that
/// GitHub gives late.
#[test]
fn an_entry_counts_from_two_minutes_after_the_disarm_on() {
    let (mut sim, _) = given_up_after(1);
    sim.input(disarmed(DisarmReason::NotQueued));

    poll_after(&mut sim, Span(119_999), queued());
    let before = record(&sim).was_queued;
    poll_after(&mut sim, Span(1), queued());

    assert!(!before);
    assert!(record(&sim).was_queued);
}

/// A log from before v4 has no answer to the question, so nothing is armed
/// again by it.
#[test]
fn an_observation_without_a_merge_state_waits_for_nothing() {
    let mut sim = armed_pr();
    poll(&mut sim, waiting(HEAD, MergeState::Unknown));

    assert_eq!(record(&sim).unqueued, None);
    assert_eq!(sim.wait(Span::hours(1)), []);
}
