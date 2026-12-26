//! Flow 6 §5: what follows once the merge queue let go of a head without a merge.
//! The core arms it again, starts a repair, or leaves it to a person (F6-J180 to
//! F6-J185).

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::RepairHold;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::LandingRecord;
use fc_domain::*;

const HEAD3: &str = "3333333333333333333333333333333333333333";
const CHECKS_FAILED: &str = "failed_checks";

/// Pull request 7 of T-1 on GitHub, and the core that polls it.
struct Rig {
    sim: Sim,
    shown: PrObserved,
    /// How many removals GitHub has named. Each is an hour after the one before.
    removals: usize,
}

impl Rig {
    /// The core armed `HEAD`.
    fn new() -> Self {
        Self::on(&["ci"])
    }

    fn on(checks: &[&str]) -> Self {
        let mut rig = Self {
            sim: landing_on(checks),
            shown: observation(HEAD, Some(Conclusion::Success)),
            removals: 0,
        };
        assert_eq!(rig.poll(), [arm(HEAD)]);
        rig.arms();
        rig
    }

    /// GitHub turned auto-merge on for the core.
    fn arms(&mut self) {
        let head = self.shown.head_sha.clone();
        self.shown.auto_merge = true;
        self.sim.input(armed(&head));
    }

    /// A minute later the core records what GitHub shows.
    fn poll(&mut self) -> Vec<EventBody> {
        let mut decisions = self.sim.wait(Span::mins(1));
        decisions.extend(self.reads());
        decisions
    }

    fn reads(&mut self) -> Vec<EventBody> {
        self.shown.observed_at = self.sim.clock;
        self.sim.input(observed(self.shown.clone()))
    }

    /// Half an hour after the last removal, by GitHub's clock.
    fn enters_the_queue(&mut self) -> Vec<EventBody> {
        self.shown.auto_merge = false;
        self.shown.queue_entry = Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some(format!("2026-12-24T{:02}:30:00Z", self.removals)),
            commit_sha: None,
        });
        self.poll()
    }

    /// The queue lets go of the head, and GitHub says why. No poll yet.
    fn leaves(&mut self, reason: &str, failed: &[(&str, Conclusion)]) {
        self.removals += 1;
        self.shown.auto_merge = false;
        self.shown.queue_entry = None;
        let failed = failed.iter().map(|(name, conclusion)| Check {
            name: (*name).into(),
            required: *name == "ci",
            conclusion: Some(*conclusion),
            run_id: Some(77),
        });
        self.shown.last_removal = LastRemoval::Removed {
            at: format!("2026-12-24T{:02}:00:00Z", self.removals),
            reason: reason.into(),
            failed: failed.collect(),
        };
    }

    /// The head was in the queue, and is out of it at the next poll.
    fn removed(&mut self, reason: &str) -> Vec<EventBody> {
        self.enters_the_queue();
        self.leaves(reason, &[("ci", Conclusion::Failure)]);
        self.poll()
    }

    /// The same, and the core armed the head again after it.
    fn goes_back_after(&mut self, reason: &str) {
        assert_eq!(self.removed(reason), [arm(&self.shown.head_sha)]);
        self.arms();
    }

    fn pushed(&mut self, sha: &str) {
        self.shown.head_sha = sha.into();
        self.shown.auto_merge = false;
        self.shown.queue_entry = None;
    }

    fn record(&self) -> &LandingRecord {
        self.sim.state.landing(&pr(7)).unwrap()
    }

    fn rearmed(&self) -> &[String] {
        &self.record().removals.rearmed
    }

    /// The reason and the title of each round.
    fn rounds(&self) -> Vec<(&FixReason, &str)> {
        let rows = self.sim.state.tasks.values();
        rows.filter_map(|row| Some((&row.fix_of.as_ref()?.reason, row.title.as_str())))
            .collect()
    }

    /// The alerts on the pull request.
    fn told(&self) -> Vec<(AlertKind, &str)> {
        let alerts = self.sim.state.alerts.iter();
        let of_the_pr = alerts.filter(|alert| alert.subject == Subject::Pr { pr: pr(7) });
        of_the_pr
            .map(|alert| (alert.kind, alert.detail.as_str()))
            .collect()
    }

    fn assert_only_a_person_is_asked(&self, kind: AlertKind, sha: &str, tried: usize, why: &str) {
        assert_eq!(self.told(), [(kind, left(sha, tried, why).as_str())]);
        assert!(!self.record().arm_requested);
    }
}

fn arm(sha: &str) -> EventBody {
    EventBody::LanderArmRequested(LanderArm {
        pr: pr(7),
        head_sha: sha.into(),
    })
}

fn arms(decisions: &[EventBody]) -> usize {
    let is_arm = |event: &&EventBody| matches!(event, EventBody::LanderArmRequested(_));
    decisions.iter().filter(is_arm).count()
}

/// The reason of a round for a head whose `ci` failed in the queue.
fn removal(reason: &str) -> FixReason {
    FixReason::QueueRemoval {
        reason: GithubText::new(reason),
        checks: vec![FailedCheck {
            name: GithubText::new("ci"),
            run_id: Some(77),
        }],
    }
}

fn stop(scope: StopScope) -> EventBody {
    EventBody::StopSet(StopSet {
        scope,
        until: T0 + Span::hours(9),
        reason: "maintenance".into(),
    })
}

fn on_main(workflow: &str, sha: &str, run_id: u64, conclusion: Conclusion) -> EventBody {
    EventBody::GhBranchRunObserved(BranchRunObserved {
        repo: REPO.into(),
        branch: "main".into(),
        head_sha: sha.into(),
        workflow: workflow.into(),
        conclusion,
        run_id,
    })
}

// ---------- the arm again, and its end ----------

#[test]
fn the_first_removal_of_a_green_head_arms_it_once_more_and_asks_nobody() {
    let mut rig = Rig::new();

    let first = rig.removed(CHECKS_FAILED);
    let before_the_entry = [rig.poll(), rig.poll()];
    let while_asked = rig.record().arm_requested;
    rig.arms();
    let after_the_arm = rig.poll();

    assert_eq!(first, [arm(HEAD)]);
    assert_eq!(before_the_entry, [vec![], vec![]]);
    assert!(while_asked);
    assert_eq!(after_the_arm, []);
    assert_eq!(rig.record().state, LandingState::Armed);
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
    assert_eq!((rig.rounds(), rig.told()), (vec![], vec![]));
    rig.sim.assert_replays();
}

#[test]
fn a_second_removal_for_the_same_reason_starts_one_round_and_no_arm() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);

    let second = rig.removed(CHECKS_FAILED);
    let later = rig.poll();

    assert_eq!(
        [arms(&second), arms(&later)],
        [0, 0],
        "{second:?} {later:?}"
    );
    let round = (&removal(CHECKS_FAILED), "fix round 1 of acme/widgets#7");
    assert_eq!(rig.rounds(), [round]);
    let row = &rig.sim.state.tasks[&TaskId(2)];
    let words = format!(
        "Repair acme/widgets#7, the pull request of T-1: the merge queue took {HEAD} out 2 times"
    );
    assert_eq!((&row.text, row.priority), (&words, Priority::P0));
    assert_eq!(row.fix_of.as_ref().unwrap().checks, []);
    assert!(fix_round(&rig.sim).is_some());
    assert_eq!(rig.told(), []);
    rig.sim.assert_replays();
}

/// GitHub's words are free text, so their number is no bound.
#[test]
fn another_reason_gives_one_more_arm_and_the_third_removal_none() {
    for third in ["checks_timed_out", CHECKS_FAILED, "a_new_word"] {
        let mut rig = Rig::new();
        rig.goes_back_after(CHECKS_FAILED);
        rig.goes_back_after("checks_timed_out");

        let last = rig.removed(third);

        assert_eq!(arms(&last), 0, "{third}");
        assert_eq!(rig.rounds()[0].0, &removal(third));
        assert_eq!(rig.rearmed(), [CHECKS_FAILED, "checks_timed_out"]);
    }
}

#[test]
fn a_new_head_and_a_pull_request_that_was_closed_start_the_count_again() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.removed(CHECKS_FAILED);
    repair(&mut rig.sim, HEAD2);
    rig.pushed(HEAD2);
    assert_eq!(arms(&rig.poll()), 1);
    rig.arms();
    let of_the_new_head = rig.rearmed().to_vec();

    rig.goes_back_after(CHECKS_FAILED);
    let once_more = rig.rearmed().to_vec();
    rig.shown.state = PrState::Closed;
    rig.poll();

    assert_eq!(of_the_new_head, [""; 0]);
    assert_eq!(once_more, [CHECKS_FAILED]);
    assert_eq!(rig.rearmed(), [""; 0]);
    rig.sim.assert_replays();
}

/// What one pull request can cost before an investigator looks into it: 3 rounds,
/// and 2 arms for each of its 4 heads when the queue always says the same.
#[test]
fn a_queue_that_takes_every_head_out_costs_three_rounds_and_then_an_investigator() {
    let mut rig = Rig::new();
    let mut asked = 1;
    for n in 0..4 {
        for _ in 0..2 {
            asked += arms(&rig.removed(CHECKS_FAILED));
            if rig.record().arm_requested {
                rig.arms();
            }
        }
        if n < 3 {
            let sha = format!("{n:040}");
            repair(&mut rig.sim, &sha);
            rig.pushed(&sha);
            asked += arms(&rig.poll());
            rig.arms();
        }
    }
    assert_eq!(rig.told(), []);
    let sha = format!("{:040}", 2);
    let found = red::investigated(&mut rig.sim, &red::redesign(), &sha);
    let after = [found, rig.poll(), rig.sim.wait(Span::hours(3))];

    assert_eq!((asked, rig.rounds().len()), (8, 4));
    assert_eq!(after.map(|decisions| arms(&decisions)), [0, 0, 0]);
    let reason = BlockedReason::Redesign;
    assert_eq!(rig.sim.task_state(1), TaskState::Blocked { reason });
    assert_eq!(rig.told(), []);
    assert!(!rig.record().arm_requested);
}

/// The queue switched auto-merge off for each head that was seen there. If it is
/// ever on after a removal, the core still counts what it asks for.
#[test]
fn auto_merge_that_outlives_the_entry_changes_nothing() {
    let mut unseen = Rig::new();
    let mut last = Vec::new();
    for _ in 0..2 {
        unseen.leaves(CHECKS_FAILED, &[]);
        unseen.shown.auto_merge = true;
        last.push(arms(&unseen.poll()));
        if last.len() == 1 {
            unseen.arms();
        }
    }
    let mut seen = Rig::new();
    let mut after_its_end = Vec::new();
    for _ in 0..2 {
        seen.enters_the_queue();
        seen.leaves(CHECKS_FAILED, &[]);
        seen.shown.auto_merge = true;
        assert_eq!(arms(&seen.poll()), 0);
        let off = seen.record().disarm_requested.clone().unwrap();
        after_its_end.push(arms(&seen.sim.input(took_out(off))));
        // From two minutes after that end on, an entry is one of the new arm.
        seen.shown.auto_merge = false;
        seen.arms();
        for _ in 0..3 {
            seen.poll();
        }
    }

    assert_eq!((last, after_its_end), (vec![1, 0], vec![1, 0]));
    assert_eq!((unseen.rounds().len(), seen.rounds().len()), (1, 1));
}

// ---------- a head that is not green by itself ----------

#[test]
fn a_head_that_is_red_after_its_removal_gets_a_round_at_once() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.shown.checks[0].conclusion = Some(Conclusion::Failure);

    let decisions = rig.poll();

    assert_eq!(arms(&decisions), 0);
    assert_eq!(rig.rounds()[0].0, &FixReason::Checks);
    let row = &rig.sim.state.tasks[&TaskId(2)];
    let named = &row.fix_of.as_ref().unwrap().checks;
    assert_eq!(named[0].name.as_str(), "ci");
}

/// The ruleset asks for a review while the queue holds the head.
#[test]
fn a_head_that_a_review_blocks_after_its_removal_gets_a_round_for_the_block() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.shown.checks[0].conclusion = None;
    rig.poll();
    let not_green = "the merge queue took the head out, and since then a required check or the \
        review of the head is missing. The core goes on once they pass, but it \
        starts no review of a head that the queue took out";
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, not_green);

    rig.sim.input(requiring(&["ci", "review"]));
    block_placed(&mut rig.sim, head(7, HEAD));

    let judgment_id = JudgmentId(1);
    assert_eq!(rig.rounds()[0].0, &FixReason::Block { judgment_id });
}

#[test]
fn a_head_whose_checks_run_again_goes_back_once_they_pass() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.shown.checks[0].conclusion = None;
    let while_they_run = arms(&rig.poll());

    rig.shown.checks[0].conclusion = Some(Conclusion::Success);
    let decisions = rig.poll();

    assert_eq!((while_they_run, arms(&decisions)), (0, 1));
    assert_eq!(rig.told(), []);
}

// ---------- a person ----------

#[test]
fn a_head_that_a_person_took_out_stays_out_until_somebody_puts_it_back() {
    for word in ["manual", "queue_cleared"] {
        let mut rig = Rig::new();
        rig.enters_the_queue();
        rig.leaves(word, &[]);

        rig.poll();
        let later = rig.sim.wait(Span::hours(5));
        rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
        assert_eq!((arms(&later), rig.rounds().len()), (0, 0), "{word}");
        assert_eq!(rig.sim.state.can_unstick(TaskId(1)), Ok(()));

        rig.enters_the_queue();
        assert_eq!(rig.told(), []);
        rig.leaves(CHECKS_FAILED, &[]);
        assert_eq!(rig.poll(), [arm(HEAD)]);
        rig.sim.assert_replays();
    }
}

/// A repair would bring a new head, and that one would go to the queue.
#[test]
fn no_other_fault_of_a_head_that_a_person_took_out_starts_a_repair() {
    let mut red = Rig::new();
    red.enters_the_queue();
    red.leaves("manual", &[]);
    red.shown.checks[0].conclusion = Some(Conclusion::Failure);
    red.poll();
    let mut conflict = Rig::new();
    conflict.enters_the_queue();
    conflict.leaves("manual", &[]);
    conflict.shown.mergeable = Mergeable::Conflicting;
    conflict.poll();

    red.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
    conflict.assert_only_a_person_is_asked(AlertKind::PrConflict, HEAD, 0, TAKEN_OUT);
    assert_eq!((red.rounds().len(), conflict.rounds().len()), (0, 0));
}

/// GitHub names the removal a poll after the entry is gone. The head is red, blocked
/// or in conflict by then, and a repair would arm the new head.
#[test]
fn a_repair_waits_until_github_says_who_took_the_head_out() {
    let red: fn(&mut Rig) = |rig| rig.shown.checks[0].conclusion = Some(Conclusion::Failure);
    let conflict: fn(&mut Rig) = |rig| rig.shown.mergeable = Mergeable::Conflicting;
    for (fault, kind) in [
        (red, AlertKind::PrQueueFailed),
        (conflict, AlertKind::PrConflict),
    ] {
        for (word, rounds) in [("manual", 0), (CHECKS_FAILED, 1)] {
            let mut rig = Rig::new();
            rig.enters_the_queue();
            rig.shown.queue_entry = None;
            fault(&mut rig);
            rig.poll();
            rig.poll();
            rig.assert_only_a_person_is_asked(kind, HEAD, 0, NOT_NAMED);
            assert_eq!(rig.rounds(), []);

            rig.leaves(word, &[]);
            rig.poll();

            assert_eq!(rig.rounds().len(), rounds, "{word}");
            if rounds == 0 {
                rig.assert_only_a_person_is_asked(kind, HEAD, 0, TAKEN_OUT);
            }
        }
    }
}

/// GitHub shows the entry of a head that cannot merge any more. Nobody took it out.
#[test]
fn a_head_in_the_queue_that_is_in_conflict_gets_its_repair_at_once() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.shown.mergeable = Mergeable::Conflicting;

    rig.poll();

    let round = (&FixReason::Conflict, "fix round 1 of acme/widgets#7");
    assert_eq!(rig.rounds(), [round]);
}

/// The core's own auto-merge would put the head back in the queue.
#[test]
fn the_core_turns_its_auto_merge_off_for_a_head_that_a_person_took_out() {
    for (word, asked) in [
        ("manual", vec![disarm(DisarmReason::NotArmed)]),
        (CHECKS_FAILED, vec![]),
    ] {
        let mut rig = Rig::new();
        rig.leaves(word, &[]);
        rig.shown.auto_merge = true;

        rig.poll();

        let pending = rig.record().disarm_requested.clone();
        assert_eq!(Vec::from_iter(pending), asked, "{word}");
    }
}

/// No poll shows the entry, and it was not the core's: a person queued the head
/// during a STOP, and took it out again.
#[test]
fn a_person_can_take_out_an_entry_that_the_core_never_saw() {
    let mut sim = landing_on(&["ci"]);
    sim.input(stop(StopScope::Landing));
    let shown = observation(HEAD, Some(Conclusion::Success));
    let mut rig = Rig {
        sim,
        shown,
        removals: 0,
    };
    rig.poll();
    rig.leaves("manual", &[]);
    rig.poll();

    let scope = StopScope::Landing;
    let on_end = rig.sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert_eq!(arms(&on_end), 0);
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// The answer to the core's own arm was lost, and comes after a person took the
/// head out. The core turns off what that call left on, and arms nothing.
#[test]
fn a_late_read_back_of_an_arm_does_not_put_the_head_back() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves("manual", &[]);
    rig.poll();

    let late = rig.sim.input(armed(HEAD));
    let disarm = LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason: DisarmReason::NotArmed,
    };
    let off = rig.sim.input(took_out(disarm.clone()));

    assert_eq!(late, [EventBody::LanderDisarmRequested(disarm)]);
    assert_eq!(arms(&off), 0);
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// P1 refuses the head, so the core takes it out itself, and neither an arm nor a
/// repair is for it.
#[test]
fn a_head_that_somebody_else_pushed_gets_an_alert_and_nothing_else() {
    let mut rig = Rig::new();
    rig.pushed(HEAD2);
    rig.poll();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);

    let mut made = arms(&rig.poll());
    let off = rig.record().disarm_requested.clone().unwrap();
    rig.sim.input(took_out(off));
    for _ in 0..4 {
        made += arms(&rig.poll());
    }

    assert_eq!((made, rig.rounds().len()), (0, 0));
    let kinds: Vec<AlertKind> = rig.told().iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [AlertKind::PrRefused]);
}

// ---------- an entry that somebody else made ----------

/// The queue builds `Q1` for the head.
fn queued_as(rig: &mut Rig) -> Vec<EventBody> {
    rig.shown.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: None,
        commit_sha: Some(HEAD3.into()),
    });
    rig.poll()
}

/// The alert asks for this. The commit of the queue waits for `review`, which only
/// the core posts, and only for an arm of its own.
#[test]
fn a_head_that_a_person_puts_back_gets_its_review_in_the_queue_and_merges() {
    let mut rig = Rig {
        sim: landing_on(&["ci", "review"]),
        shown: observation(HEAD, Some(Conclusion::Success)),
        removals: 0,
    };
    rig.poll();
    let on_verdict = pass(&mut rig.sim, head(7, HEAD));
    assert_eq!(arms(&on_verdict), 1);
    rig.arms();
    rig.enters_the_queue();
    rig.leaves("manual", &[]);
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);

    let put_back = queued_as(&mut rig);
    let calls = rig.sim.state.outbox();
    let adopted = rig.sim.input(armed(HEAD));

    assert_eq!(names(&put_back), ["lander.arm_requested", "alert.cleared"]);
    let (pr, head_sha) = (pr(7), HEAD.to_owned());
    assert!(calls.contains(&Intent::Arm { pr, head_sha }));
    let [EventBody::ReviewStatusRequested(status)] = &adopted[..] else {
        panic!("{adopted:?}");
    };
    assert_eq!(
        (status.sha.as_str(), status.state),
        (HEAD3, StatusState::Success)
    );
    assert_eq!(rig.rearmed(), [""; 0]);

    rig.leaves("merged", &[]);
    rig.shown.state = PrState::Merged;
    rig.shown.merge_commit_sha = Some(HEAD3.into());
    rig.poll();
    assert_eq!(rig.sim.task_state(1), TaskState::Done { finished_by: None });
    rig.sim.assert_replays();
}

/// It is the core's from then on, so a landing STOP takes it out as any other.
#[test]
fn a_head_that_a_person_queues_first_is_the_cores_and_a_stop_takes_it_out() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, None),
        removals: 0,
    };
    let while_ci_runs = rig.enters_the_queue();
    rig.shown.checks[0].conclusion = Some(Conclusion::Success);
    let once_it_passes = rig.poll();
    rig.sim.input(armed(HEAD));

    let on_stop = rig.sim.input(stop(StopScope::Landing));

    assert_eq!((while_ci_runs, once_it_passes), (vec![], vec![arm(HEAD)]));
    assert_eq!(names(&on_stop), ["lander.disarm_requested"]);
}

#[test]
fn an_entry_under_a_landing_stop_stays_a_persons_until_the_stop_ends() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, Some(Conclusion::Success)),
        removals: 0,
    };
    let scope = StopScope::Landing;
    rig.sim.input(stop(scope.clone()));

    let under_the_stop = [rig.enters_the_queue(), rig.poll()];
    let on_end = rig.sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert_eq!(under_the_stop, [vec![], vec![]]);
    assert_eq!(on_end, [arm(HEAD)]);
}

/// GitHub names the merge before it shows it. There is no entry to take over.
#[test]
fn a_head_that_merged_from_an_entry_of_a_person_is_not_armed() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, None),
        removals: 0,
    };
    rig.poll();
    rig.leaves("merged", &[]);
    rig.shown.checks[0].conclusion = Some(Conclusion::Success);

    assert_eq!(rig.poll(), []);
    assert_eq!(rig.record().state, LandingState::Queued);
}

/// The core would not arm it: nobody attested this head. Its entry is no fault of
/// the head either, so no refusal is recorded.
#[test]
fn a_queued_head_that_the_pre_check_refuses_stays_as_it_is() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD2, Some(Conclusion::Success)),
        removals: 0,
    };

    let decisions = rig.enters_the_queue();

    assert_eq!(decisions, []);
    assert_eq!(rig.record().state, LandingState::Queued);
}

// ---------- whose removal it is after a disarm ----------

fn disarm(reason: DisarmReason) -> LanderDisarm {
    LanderDisarm {
        pr: pr(7),
        head_sha: HEAD.into(),
        reason,
    }
}

fn not_known(disarm: LanderDisarm) -> EventBody {
    let entry = EntryAtDisarm::NotKnown;
    EventBody::LanderDisarmed(LanderDisarmed { disarm, entry })
}

impl Rig {
    fn stops(&mut self) {
        let asked = self.sim.input(stop(StopScope::Landing));
        assert_eq!(names(&asked), ["lander.disarm_requested"]);
    }

    fn goes_on(&mut self) -> usize {
        let scope = StopScope::Landing;
        let on_end = EventBody::StopCleared(StopCleared { scope });
        arms(&self.sim.input(on_end))
    }
}

/// The STOP starts before a poll showed that a person took the head out. A poll
/// names it before the STOP's disarm is over, right after it, or a while later.
#[test]
fn a_disarm_that_found_no_entry_leaves_a_head_out_that_a_person_took_out() {
    for was_seen in [true, false] {
        for polls_before in [0, 1] {
            let mut rig = Rig::new();
            if was_seen {
                rig.enters_the_queue();
            }
            rig.leaves("manual", &[]);
            rig.stops();
            let mut made = 0;
            for _ in 0..polls_before {
                made += arms(&rig.poll());
            }
            rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));
            // An answer that says nothing new is not recorded.
            if polls_before == 0 {
                made += arms(&rig.poll());
            }
            made += rig.goes_on();

            assert_eq!(made, 0, "{was_seen} {polls_before}");
            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
            rig.sim.assert_replays();
        }
    }
}

/// The queue fails the head just before the STOP's disarm, and GitHub says so before
/// that is over. No poll showed the entry, or one did.
#[test]
fn a_failure_in_the_queue_during_a_disarm_that_found_no_entry_counts() {
    for was_seen in [true, false] {
        let mut rig = Rig::new();
        if was_seen {
            rig.enters_the_queue();
        }
        rig.stops();
        rig.leaves(CHECKS_FAILED, &[]);
        rig.poll();
        rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));

        assert_eq!(rig.goes_on(), 1, "{was_seen}");
        assert_eq!(rig.rearmed(), [CHECKS_FAILED], "{was_seen}");
    }
}

/// Somebody else turned auto-merge on, so the core takes that back. Their entry
/// ends before the core gets there.
#[test]
fn the_end_of_an_entry_of_somebody_else_during_a_disarm_counts_if_it_was_theirs() {
    for (was_seen, word, state, rearmed) in [
        (
            true,
            CHECKS_FAILED,
            LandingState::Green,
            &[CHECKS_FAILED][..],
        ),
        (true, "manual", LandingState::QueueFailed, &[]),
        (false, "manual", LandingState::QueueFailed, &[]),
        // No arm of the core and no entry: it can be of any time.
        (false, CHECKS_FAILED, LandingState::Green, &[]),
    ] {
        let mut rig = Rig {
            sim: landing_on(&["ci"]),
            shown: observation(HEAD, None),
            removals: 0,
        };
        rig.poll();
        if was_seen {
            rig.enters_the_queue();
        }
        rig.shown.auto_merge = true;
        let asked = rig.poll();
        assert_eq!(names(&asked), ["lander.disarm_requested"]);
        rig.leaves(word, &[]);
        rig.shown.checks[0].conclusion = Some(Conclusion::Success);
        rig.poll();

        let off = rig.sim.input(found_none(disarm(DisarmReason::NotArmed)));

        assert_eq!(
            arms(&off),
            usize::from(word != "manual"),
            "{was_seen} {word}"
        );
        assert_eq!(rig.record().state, state, "{was_seen} {word}");
        assert_eq!(rig.rearmed(), rearmed, "{was_seen} {word}");
    }
}

/// GitHub names the removal some answers after the entry is gone.
#[test]
fn a_disarm_that_found_no_entry_waits_for_the_reason_of_the_removal() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));
    rig.shown.queue_entry = None;
    rig.poll();

    let on_end = rig.goes_on();
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
    rig.leaves(CHECKS_FAILED, &[]);
    let named = rig.poll();

    assert_eq!(on_end, 0);
    assert!(named.contains(&arm(HEAD)), "{named:?}");
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
}

/// The last removal that GitHub names is an old one, and nothing took the head out.
#[test]
fn a_disarm_that_found_no_entry_does_not_take_an_old_removal_for_a_new_one() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves("manual", &[]);
    rig.poll();
    repair(&mut rig.sim, HEAD2);
    rig.pushed(HEAD2);
    assert_eq!(arms(&rig.poll()), 1);
    rig.arms();
    rig.stops();
    let mut off = disarm(DisarmReason::LandingStop);
    off.head_sha = HEAD2.into();

    rig.sim.input(found_none(off));

    assert_eq!(rig.goes_on(), 1);
    assert_eq!(rig.told(), []);
}

/// A push takes the old head out of the queue. GitHub names that a poll later, and
/// it is no removal of the new head.
#[test]
fn a_removal_of_the_old_head_during_a_disarm_is_none_of_the_new_one() {
    let mut rig = Rig::new();
    rig.pushed(HEAD2);
    rig.shown.auto_merge = true;
    rig.poll();
    let off = rig.record().disarm_requested.clone().unwrap();
    rig.leaves("a_word_for_a_push", &[]);
    rig.poll();

    rig.sim.input(found_none(off));

    assert!(!rig.record().removals.is_named);
    assert_eq!(rig.record().state, LandingState::Refused);
}

/// The person who took the head out during the disarm adds it again within 2 min of
/// it. That entry is not one of the arm that ended.
#[test]
fn a_head_that_a_person_puts_back_right_after_a_disarm_stays_in_the_queue() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves("manual", &[]);
    rig.stops();
    rig.poll();
    rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));
    rig.goes_on();

    let put_back = rig.enters_the_queue();

    assert_eq!(names(&put_back), ["lander.arm_requested", "alert.cleared"]);
}

/// The core stopped, or lost GitHub's answer, between the call and its read-back.
#[test]
fn a_head_stays_out_when_the_core_does_not_know_who_took_it_out() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(not_known(disarm(DisarmReason::LandingStop)));
    rig.leaves("manual", &[]);
    rig.poll();

    let on_end = rig.goes_on();

    assert_eq!(on_end, 0);
    let why = "the head left the merge queue while the core was to take it out, and the core does \
        not know whether a person did it, so it does not put it back. Add it to the queue on \
        GitHub to land it";
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, why);

    // The next one is a person's for sure.
    let mut again = rig;
    again.sim.input(stop(StopScope::Landing));
    again.enters_the_queue();
    again.leaves("manual", &[]);
    again.poll();
    again.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// One poll shows that a person took the head out and added it again. What ends the
/// second entry is not named yet when that one is gone.
#[test]
fn the_word_for_the_entry_before_is_none_for_the_one_that_a_person_made_after_it() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, Some(Conclusion::Success)),
        removals: 0,
    };
    rig.sim.input(stop(StopScope::Landing));
    rig.enters_the_queue();
    rig.leaves("manual", &[]);
    rig.enters_the_queue();
    assert_eq!(rig.goes_on(), 1);
    rig.arms();
    rig.shown.auto_merge = false;
    rig.shown.queue_entry = None;

    rig.poll();

    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// The STOP was over within the minute. GitHub names the core's own removal, and a
/// person takes the new entry out before 2 min are over.
#[test]
fn after_the_cores_own_removal_the_next_one_is_a_persons() {
    let mut named_apart = Rig::new();
    let mut named_as_one = Rig::new();
    for (rig, is_apart) in [(&mut named_apart, true), (&mut named_as_one, false)] {
        rig.enters_the_queue();
        rig.stops();
        rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
        rig.shown.queue_entry = None;
        if is_apart {
            rig.leaves("manual", &[]);
        }
        rig.poll();
        assert_eq!(rig.goes_on(), 1);
        rig.sim.input(armed(HEAD));

        rig.leaves("manual", &[]);
        rig.poll();

        rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
    }
}

/// The answer is from before the new arm, or shows it: the removal is the core's.
#[test]
fn a_removal_by_the_core_that_github_names_after_the_next_arm_changes_nothing() {
    for shows_the_arm in [true, false] {
        let mut rig = Rig::new();
        rig.enters_the_queue();
        rig.stops();
        rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
        rig.shown.queue_entry = None;
        rig.poll();
        assert_eq!(rig.goes_on(), 1);
        rig.sim.input(armed(HEAD));
        rig.leaves("manual", &[]);

        let named = if shows_the_arm {
            rig.shown.auto_merge = true;
            rig.poll()
        } else {
            rig.reads()
        };

        assert!(!rig.record().removals.is_named, "{shows_the_arm}");
        assert!(!names(&named).contains(&"alert.raised"), "{named:?}");
    }
}

/// GitHub names the core's removal together with the entry of the next arm. It is no
/// word for the end of that one.
#[test]
fn a_removal_by_the_core_beside_the_next_entry_does_not_count_once_that_is_gone() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    rig.shown.queue_entry = None;
    for _ in 0..3 {
        rig.poll();
    }
    assert_eq!(rig.goes_on(), 1);
    rig.arms();
    rig.leaves("manual", &[]);
    rig.enters_the_queue();
    rig.shown.queue_entry = None;

    rig.poll();

    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// The core did not know, and then armed the head, because nothing had left the
/// queue. What a person takes out after that is a person's.
#[test]
fn a_doubt_ends_with_the_next_arm() {
    let mut rig = Rig::new();
    rig.stops();
    rig.sim.input(not_known(disarm(DisarmReason::LandingStop)));
    assert_eq!(rig.goes_on(), 1);
    rig.arms();
    rig.leaves("manual", &[]);

    rig.poll();

    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// What the core heard of the old head says nothing about the new one.
#[test]
fn a_new_head_starts_with_no_removal_and_no_doubt() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.leaves("manual", &[]);
    rig.poll();
    rig.pushed(HEAD2);
    rig.poll();
    rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));
    let named_during_the_disarm = rig.record().removals.is_named;

    let mut unsure = Rig::new();
    unsure.stops();
    unsure
        .sim
        .input(not_known(disarm(DisarmReason::LandingStop)));
    unsure.pushed(HEAD2);
    unsure.poll();
    let is_in_doubt = unsure.record().removals.is_in_doubt;

    // One answer named the end of an entry of the old head beside its next entry.
    let mut beside = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, Some(Conclusion::Success)),
        removals: 0,
    };
    beside.sim.input(stop(StopScope::Landing));
    beside.enters_the_queue();
    beside.leaves("manual", &[]);
    beside.enters_the_queue();
    beside.pushed(HEAD2);
    beside.enters_the_queue();
    beside.shown.queue_entry = None;
    beside.poll();

    assert!(!named_during_the_disarm);
    assert!(!is_in_doubt);
    assert!(!beside.record().removals.is_named);
}

/// The entry of an arm can show after the first disarm, so that a second one takes
/// it out. GitHub names the two one after the other.
#[test]
fn two_removals_by_the_core_are_both_its_own() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    // An answer from after the disarm still shows an entry.
    let left_over = rig.poll();
    assert_eq!(names(&left_over), ["lander.disarm_requested"]);
    rig.leaves("manual", &[]);
    rig.poll();
    rig.sim.input(took_out(disarm(DisarmReason::NotArmed)));
    rig.leaves("manual", &[]);
    rig.poll();

    let told = rig.told().len();
    let on_end = rig.goes_on();

    assert_eq!((told, on_end), (0, 1));

    // The first is the only one, when the second disarm found nothing.
    let mut one = Rig::new();
    one.enters_the_queue();
    one.stops();
    one.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    one.poll();
    one.sim.input(found_none(disarm(DisarmReason::NotArmed)));
    one.leaves("manual", &[]);
    one.poll();
    assert_eq!((one.told().len(), one.goes_on()), (0, 1));
}

/// The core takes the head out before it closes the pull request of a row that
/// ended, and GitHub names that only when somebody opens it again.
#[test]
fn a_removal_from_before_the_pull_request_was_closed_does_not_count() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.pushed(HEAD);
    rig.shown.state = PrState::Closed;
    rig.poll();
    rig.leaves("manual", &[]);
    rig.shown.state = PrState::Open;

    rig.poll();

    assert!(!rig.record().removals.is_named);
}

// ---------- what GitHub says, and when ----------

#[test]
fn nothing_starts_before_github_names_the_reason() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.shown.queue_entry = None;

    let unnamed = arms(&rig.poll());
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
    rig.leaves(CHECKS_FAILED, &[]);
    let named = arms(&rig.poll());

    assert_eq!((unnamed, named), (0, 1));
    assert_eq!(rig.told(), []);
}

/// The queue is done with the head, and GitHub shows the merge some seconds later (seen
/// 2026-12-25: open, no entry and no removal, and merged 3 s after that).
#[test]
fn the_moment_before_a_merge_shows_asks_nobody() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.shown.queue_entry = None;

    let in_between = rig.poll();
    let asked_at = rig.sim.clock;
    let awaits = [Span(0), Span(1)].map(|after| rig.record().awaits_answer(asked_at + after));
    rig.shown.state = PrState::Merged;
    rig.poll();

    assert_eq!(in_between, []);
    assert_eq!(awaits, [false, true]);
    assert_eq!(rig.told(), []);
    assert_eq!(rig.sim.task_state(1), TaskState::Done { finished_by: None });
}

/// The head is red as well. A time alone tells nobody, and the next answer does.
#[test]
fn the_second_answer_without_the_entry_asks_a_person() {
    for conclusion in [Conclusion::Success, Conclusion::Failure] {
        let mut rig = Rig::new();
        rig.enters_the_queue();
        rig.shown.queue_entry = None;
        rig.shown.checks[0].conclusion = Some(conclusion);

        let first = [rig.poll(), rig.sim.wait(Span::hours(1))];
        let second = rig.poll();
        let awaits = rig.record().awaits_answer(rig.sim.clock + Span::mins(1));

        assert_eq!(first, [[], []]);
        assert_eq!(names(&second), ["alert.raised"]);
        rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
        assert_eq!(rig.rounds(), []);
        assert!(!awaits);
    }
}

/// The head was in the queue and out of it, and GitHub did not say why. Somebody put
/// it back, and GitHub names `failed_checks` for the first entry from then on.
fn put_back_before_github_named_the_first_removal() -> Rig {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.shown.queue_entry = None;
    rig.poll();
    rig.leaves(CHECKS_FAILED, &[]);
    rig
}

/// A person takes the second entry out, and GitHub names that some answers later. The
/// removal of the first entry shows beside the second one, or only after its end.
#[test]
fn a_removal_from_before_the_entry_is_no_word_for_its_end() {
    let nothing: fn(&mut Rig) = |_| {};
    let red: fn(&mut Rig) = |rig| rig.shown.checks[0].conclusion = Some(Conclusion::Failure);
    for is_beside in [true, false] {
        for fault in [nothing, red] {
            let mut rig = put_back_before_github_named_the_first_removal();
            let first = rig.shown.last_removal.clone();
            if !is_beside {
                rig.shown.last_removal = LastRemoval::Unknown;
            }
            rig.enters_the_queue();
            rig.sim.input(armed(HEAD));
            fault(&mut rig);
            rig.poll();
            rig.shown.last_removal = first;
            rig.shown.queue_entry = None;

            let mut decisions = rig.poll();
            decisions.extend(rig.sim.wait(Span::hours(1)));
            rig.poll();
            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
            rig.leaves("manual", &[]);
            decisions.extend(rig.poll());

            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
            assert_eq!(
                (arms(&decisions), rig.rounds().len()),
                (0, 0),
                "{is_beside}"
            );
        }
    }
}

/// GitHub writes whole seconds. A removal in the second of the entry can be from
/// before it.
#[test]
fn a_removal_in_the_second_of_the_entry_is_no_word_for_its_end() {
    for is_beside in [true, false] {
        let mut rig = put_back_before_github_named_the_first_removal();
        let first = rig.shown.last_removal.clone();
        if !is_beside {
            rig.shown.last_removal = LastRemoval::Unknown;
        }
        rig.shown.queue_entry = Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some("2026-12-24T01:00:00Z".into()),
            commit_sha: None,
        });
        let put_back = rig.poll();
        rig.sim.input(armed(HEAD));
        rig.shown.last_removal = first;
        rig.shown.queue_entry = None;

        rig.poll();

        assert_eq!(names(&put_back), ["lander.arm_requested"]);
        rig.poll();
        rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
    }
}

/// A log from before v7 has no time of the entry. What GitHub names first after its
/// end counts, as it did then. What it named beside the entry can be older.
#[test]
fn without_the_time_of_the_entry_only_a_removal_named_after_its_end_counts() {
    for (is_beside, made) in [(true, 0), (false, 1)] {
        let mut rig = Rig::new();
        if is_beside {
            rig.leaves(CHECKS_FAILED, &[]);
        }
        rig.enters_the_queue();
        rig.shown.queue_entry.as_mut().unwrap().enqueued_at = None;
        rig.poll();
        if !is_beside {
            rig.leaves(CHECKS_FAILED, &[]);
        }
        rig.shown.queue_entry = None;

        assert_eq!(arms(&rig.poll()) + arms(&rig.poll()), made, "{is_beside}");
        assert_eq!(rig.told().len(), 1 - made, "{is_beside}");
    }
}

/// The core took the first entry out. GitHub names that only after the second entry
/// is gone, which a person took out.
#[test]
fn a_removal_by_the_core_from_before_the_entry_is_no_word_for_its_end() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    rig.shown.queue_entry = None;
    for _ in 0..3 {
        rig.poll();
    }
    assert_eq!(rig.goes_on(), 1);
    rig.arms();
    rig.leaves("manual", &[]);
    let by_the_core = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Unknown);
    rig.enters_the_queue();
    rig.shown.last_removal = by_the_core;
    rig.shown.queue_entry = None;

    rig.poll();

    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
    rig.leaves("manual", &[]);
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// GitHub names the core's own removal beside the next entry, and then the end of that
/// one a poll before the entry is gone.
#[test]
fn after_an_entry_that_followed_the_cores_removal_the_next_one_is_the_heads() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    rig.shown.queue_entry = None;
    for _ in 0..3 {
        rig.poll();
    }
    assert_eq!(rig.goes_on(), 1);
    rig.arms();
    rig.leaves("manual", &[]);
    rig.enters_the_queue();
    let entry = rig.shown.queue_entry.clone();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.shown.queue_entry = entry;
    rig.poll();
    rig.shown.queue_entry = None;

    let decisions = rig.poll();

    assert_eq!(arms(&decisions), 1);
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
}

/// A person puts the head back right after a STOP took it out, and takes it out again
/// before the core does. GitHub names the core's own removal beside that second entry,
/// or an answer later.
#[test]
fn a_person_who_is_faster_than_the_cores_second_disarm_keeps_the_head_out() {
    for is_beside in [true, false] {
        for is_named_first in [true, false] {
            let mut rig = Rig::new();
            rig.enters_the_queue();
            rig.stops();
            rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
            rig.leaves("manual", &[]);
            let by_the_core = rig.shown.last_removal.clone();
            if !is_beside {
                rig.shown.last_removal = LastRemoval::Never;
            }
            let on_the_entry = rig.enters_the_queue();
            if !is_beside {
                rig.shown.last_removal = by_the_core;
                rig.reads();
            }
            rig.leaves("manual", &[]);
            if is_named_first {
                rig.poll();
            }
            rig.sim.input(found_none(disarm(DisarmReason::NotArmed)));
            rig.poll();

            let on_end = rig.goes_on();

            assert_eq!(names(&on_the_entry), ["lander.disarm_requested"]);
            assert_eq!(on_end, 0, "{is_beside} {is_named_first}");
            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
        }
    }
}

/// The core's second disarm found nothing, because a person was faster. GitHub names the
/// core's own removal only after that, and then the person's.
#[test]
fn a_disarm_that_found_nothing_does_not_date_the_cores_own_removal() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    rig.leaves("manual", &[]);
    let by_the_core = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.enters_the_queue();
    rig.sim.input(found_none(disarm(DisarmReason::NotArmed)));
    rig.shown.queue_entry = None;
    rig.shown.last_removal = by_the_core;
    rig.poll();
    rig.leaves("manual", &[]);
    rig.poll();

    let on_end = rig.goes_on();

    assert_eq!(on_end, 0);
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// GitHub names an old removal after the core took the next entry out, and only then
/// the core's own.
#[test]
fn a_removal_from_before_the_entry_that_the_core_took_out_is_not_the_cores() {
    let mut rig = put_back_before_github_named_the_first_removal();
    let first = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.enters_the_queue();
    rig.sim.input(armed(HEAD));
    rig.stops();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));
    rig.shown.queue_entry = None;
    rig.shown.last_removal = first;
    rig.poll();
    rig.leaves("manual", &[]);
    rig.poll();

    let on_end = rig.goes_on();

    assert_eq!(on_end, 1);
    assert_eq!(rig.told(), []);
}

/// The head is red as well, and GitHub names its removal before the disarm of a STOP is
/// read back. Only that says whose the removal was. No poll showed the entry, or one did.
#[test]
fn a_removal_during_a_disarm_starts_no_round_before_the_read_back() {
    for was_seen in [true, false] {
        for (word, rounds) in [("manual", 0), (CHECKS_FAILED, 1)] {
            let mut rig = Rig::new();
            if was_seen {
                rig.enters_the_queue();
            }
            rig.stops();
            rig.leaves(word, &[]);
            rig.shown.checks[0].conclusion = Some(Conclusion::Failure);
            rig.poll();
            rig.poll();
            let before = (rig.rounds().len(), rig.told().len());

            rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));

            assert_eq!(before, (0, 0), "{was_seen} {word}");
            assert_eq!(rig.rounds().len(), rounds, "{was_seen} {word}");
            if rounds == 0 {
                rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
            }
        }
    }
}

/// GitHub names the old removal while the core is about to take the head out, and a
/// person was first.
#[test]
fn a_removal_from_before_the_entry_that_github_names_during_a_disarm_does_not_count() {
    let mut rig = put_back_before_github_named_the_first_removal();
    let first = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Unknown);
    rig.enters_the_queue();
    rig.sim.input(armed(HEAD));
    rig.stops();
    rig.shown.last_removal = first;
    rig.shown.queue_entry = None;
    rig.poll();
    rig.sim.input(found_none(disarm(DisarmReason::LandingStop)));

    let on_end = rig.goes_on();

    assert_eq!(on_end, 0);
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// The answer lags behind: it shows the entry that a person took out, with no word on
/// removals. The core takes over the entry of a person, and this one is gone.
#[test]
fn an_old_answer_does_not_put_a_head_back_that_a_person_took_out() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    let entry = rig.shown.queue_entry.clone();
    rig.leaves("manual", &[]);
    rig.poll();
    let now = rig.shown.clone();
    rig.shown.queue_entry = entry;
    rig.shown.last_removal = LastRemoval::Unknown;

    let behind = rig.poll();
    rig.shown = now;
    let after = rig.poll();

    assert_eq!((arms(&behind), arms(&after)), (0, 0));
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

/// An answer from before the second entry comes after it, and shows the first one again.
#[test]
fn an_old_answer_with_the_first_entry_does_not_set_the_time_back() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    let first = rig.shown.clone();
    rig.leaves(CHECKS_FAILED, &[]);
    let removal = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.enters_the_queue();
    rig.shown = first;
    rig.poll();
    rig.shown.last_removal = removal;
    rig.shown.queue_entry = None;

    let decisions = [rig.poll(), rig.poll()];

    assert_eq!(decisions.map(|made| arms(&made)), [0, 0]);
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// GitHub names a removal of the old head only after the core armed the new one. It is
/// from before the last entry of the old head.
#[test]
fn a_new_head_keeps_the_time_of_the_last_entry() {
    let mut rig = put_back_before_github_named_the_first_removal();
    let first = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.enters_the_queue();
    rig.shown.queue_entry = None;
    rig.poll();
    repair(&mut rig.sim, HEAD2);
    rig.pushed(HEAD2);
    assert_eq!(arms(&rig.poll()), 1);
    rig.arms();
    rig.shown.last_removal = first;

    let decisions = rig.poll();

    assert_eq!(decisions, []);
    assert_eq!(rig.record().state, LandingState::Armed);
}

/// No answer said anything of removals before the entry, so the first one that GitHub
/// names can be of any time. Its time says that it ended the entry.
#[test]
fn the_first_removal_that_github_names_counts_if_it_is_later_than_the_entry() {
    for (word, made) in [(CHECKS_FAILED, 1), ("manual", 0)] {
        let mut rig = Rig {
            sim: landing_on(&["ci"]),
            shown: observation(HEAD, Some(Conclusion::Success)),
            removals: 0,
        };
        rig.shown.last_removal = LastRemoval::Unknown;
        rig.poll();
        rig.arms();
        rig.enters_the_queue();
        rig.leaves(word, &[]);

        assert_eq!(arms(&rig.poll()), made, "{word}");
        if made == 0 {
            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
        }
    }
}

/// The same in a log from before v7. Without the time of the entry, the first removal
/// that GitHub names can be from before it.
#[test]
fn without_the_time_of_the_entry_the_first_removal_that_github_names_does_not_count() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, Some(Conclusion::Success)),
        removals: 0,
    };
    rig.shown.last_removal = LastRemoval::Unknown;
    rig.poll();
    rig.arms();
    queued_as(&mut rig);
    rig.leaves(CHECKS_FAILED, &[]);

    let decisions = [rig.poll(), rig.poll()];

    assert_eq!(decisions.map(|made| arms(&made)), [0, 0]);
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// The entry is a new one, though the list of removals beside it lags behind.
#[test]
fn an_entry_beside_an_old_list_of_removals_is_the_heads() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    let known = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.enters_the_queue();
    rig.shown.last_removal = known;
    rig.shown.queue_entry = None;

    let decisions = rig.poll();

    assert_eq!(arms(&decisions), 0);
    rig.poll();
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, NOT_NAMED);
}

/// An answer from a copy of GitHub's data that lags behind shows the entry that
/// ended. The next one names no later removal.
#[test]
fn an_old_answer_with_the_entry_that_ended_is_no_second_removal() {
    let mut rig = Rig::new();
    let in_queue = {
        rig.enters_the_queue();
        rig.shown.clone()
    };
    rig.leaves(CHECKS_FAILED, &[]);
    rig.poll();
    let now = std::mem::replace(&mut rig.shown, in_queue);
    rig.poll();
    rig.shown = now;

    let decisions = rig.poll();

    assert_eq!(decisions, []);
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
    assert_eq!(rig.told(), []);
}

/// One answer shows the entry and names its removal. The next one shows no entry
/// and names nothing later.
#[test]
fn a_removal_that_github_names_before_the_entry_is_gone_counts_once_it_is() {
    for (word, made) in [(CHECKS_FAILED, 1), ("manual", 0)] {
        let mut rig = Rig::new();
        rig.enters_the_queue();
        let entry = rig.shown.queue_entry.clone();
        rig.leaves(word, &[]);
        rig.shown.queue_entry = entry;
        let with_the_entry = [arms(&rig.poll()), arms(&rig.poll())];
        rig.shown.queue_entry = None;

        assert_eq!(arms(&rig.poll()), made, "{word}");
        assert_eq!(with_the_entry, [0, 0]);
        assert!(!rig.record().removals.is_named || made == 0);
    }
}

/// The core armed nothing and saw no entry when GitHub named that failure. The entry
/// of its own arm after it is another one.
#[test]
fn a_failure_of_an_entry_that_nobody_saw_is_none_of_the_next_arm() {
    let mut rig = Rig {
        sim: landing_on(&["ci"]),
        shown: observation(HEAD, None),
        removals: 0,
    };
    rig.poll();
    rig.leaves("ci_timeout", &[]);
    let on_the_word = rig.poll();
    rig.shown.checks[0].conclusion = Some(Conclusion::Success);
    let on_green = rig.poll();
    rig.arms();
    let once_armed = rig.poll();
    rig.leaves(CHECKS_FAILED, &[]);

    let on_the_next = rig.poll();

    assert_eq!((on_the_word, on_green), (vec![], vec![arm(HEAD)]));
    assert_eq!((once_armed, on_the_next), (vec![], vec![arm(HEAD)]));
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
}

/// The word is for the entry before the one that the core takes out. A poll shows
/// that entry gone before the disarm is over.
#[test]
fn a_word_beside_an_entry_that_the_core_then_takes_out_does_not_count() {
    let mut rig = Rig::new();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.enters_the_queue();
    rig.stops();
    rig.shown.queue_entry = None;
    rig.poll();
    rig.sim.input(took_out(disarm(DisarmReason::LandingStop)));

    assert_eq!(rig.goes_on(), 1);
    assert_eq!(rig.rearmed(), [""; 0]);
}

/// The run of the row pushes another head, so this one does not go back first.
#[test]
fn an_unstick_that_waits_holds_the_arm() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    let named = std::mem::replace(&mut rig.shown.last_removal, LastRemoval::Never);
    rig.poll();
    rig.sim.input(stop(StopScope::Hard));
    rig.sim.input(unstick(1, "it lacks a test"));
    rig.shown.last_removal = named;

    let decisions = rig.poll();

    assert_eq!((arms(&decisions), rig.rounds().len()), (0, 0));
    assert!(rig.sim.state.tasks[&TaskId(1)].unstick.is_some());
}

/// The checks that failed before are none of the last removal.
#[test]
fn a_removal_without_checks_does_not_take_over_those_of_the_one_before() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);

    rig.poll();

    let reason = GithubText::new(CHECKS_FAILED);
    let checks = vec![];
    assert_eq!(
        rig.rounds()[0].0,
        &FixReason::QueueRemoval { reason, checks }
    );
}

/// The arm ended with the entry, also when the head is in conflict and not
/// `queue-failed`. So a STOP has nothing to take out.
#[test]
fn a_landing_stop_asks_for_no_disarm_of_a_head_that_left_the_queue_for_a_conflict() {
    let mut rig = Rig::new();
    rig.sim.input(stop(StopScope::Repairs));
    rig.enters_the_queue();
    rig.leaves("merge_conflict", &[]);
    rig.shown.mergeable = Mergeable::Conflicting;
    rig.poll();

    let on_stop = rig.sim.input(stop(StopScope::Landing));

    assert_eq!(rig.record().state, LandingState::Conflict);
    assert!(
        !names(&on_stop).contains(&"lander.disarm_requested"),
        "{on_stop:?}"
    );
}

/// The core was away from before the removal until after it.
#[test]
fn a_removal_that_the_core_sees_only_after_a_restart_counts_once() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.sim.advance(Span::hours(2));
    let at_the_start = arms(&rig.sim.boot(config_with_complex(None)));
    let first = arms(&rig.poll());
    let again = arms(&rig.sim.boot(config_with_complex(None)));

    assert_eq!((at_the_start, first, again), (0, 1, 0));
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
    rig.sim.assert_replays();
}

/// GitHub names the last one only. The one before it ended an entry that a person
/// made after it.
#[test]
fn of_two_removals_between_two_polls_the_last_one_counts() {
    let mut failed_last = Rig::new();
    failed_last.leaves("manual", &[]);
    failed_last.leaves(CHECKS_FAILED, &[]);
    let mut person_last = Rig::new();
    person_last.leaves(CHECKS_FAILED, &[]);
    person_last.leaves("manual", &[]);

    let decisions = [failed_last.poll(), person_last.poll()];

    assert_eq!(decisions.map(|made| arms(&made)), [1, 0]);
    assert_eq!(failed_last.rearmed(), [CHECKS_FAILED]);
    person_last.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, TAKEN_OUT);
}

#[test]
fn a_head_that_failed_and_then_merged_between_two_polls_is_done() {
    let mut rig = Rig::new();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.leaves("merged", &[]);
    rig.shown.state = PrState::Merged;
    rig.shown.merge_commit_sha = Some(HEAD3.into());

    let decisions = rig.poll();

    assert_eq!(
        names(&decisions),
        ["task.state_changed", "cleanup.requested"]
    );
    assert_eq!(rig.sim.task_state(1), TaskState::Done { finished_by: None });
}

/// A check of the queue's commit ends after the first answer that named the
/// removal. That is news, and an answer that leaves the checks out takes none
/// away.
#[test]
fn the_checks_that_failed_in_the_queue_can_come_later_and_stay() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.sim.input(stop(StopScope::Repairs));
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    rig.poll();
    let bare = rig.shown.clone();
    rig.removals -= 1;
    rig.leaves(CHECKS_FAILED, &[("ci", Conclusion::Failure)]);
    let named = rig.shown.clone();
    rig.poll();
    rig.shown = bare.clone();
    rig.poll();

    let scope = StopScope::Repairs;
    rig.sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert!(!named.repeats(&bare));
    assert!(bare.repeats(&named));
    assert_eq!(rig.rounds()[0].0, &removal(CHECKS_FAILED));
}

// ---------- reds that no change of the code ends ----------

#[test]
fn checks_that_were_stopped_in_the_queue_cost_one_arm_and_no_round() {
    let mut rig = Rig::new();
    let mut made = Vec::new();
    for _ in 0..2 {
        rig.enters_the_queue();
        let failed = [
            ("ci", Conclusion::Cancelled),
            ("a part of ci", Conclusion::Failure),
        ];
        rig.leaves("checks_timed_out", &failed);
        made.push(arms(&rig.poll()));
        if made.len() == 1 {
            rig.arms();
        }
    }

    assert_eq!((made, rig.rounds().len()), (vec![1, 0], 0));
    let why = "the checks that did not pass in the merge queue were stopped or never ran, and no \
        change of the code helps against that. Add the head to the queue on GitHub again";
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, why);
}

/// The queue builds on the integration branch, so each head fails there while the
/// branch does.
#[test]
fn a_red_integration_branch_holds_the_round_but_not_that_for_a_conflict() {
    for (word, rounds) in [
        (CHECKS_FAILED, [0, 1]),
        ("merge_conflict", [1, 1]),
        ("invalid_merge_commit", [1, 1]),
    ] {
        let mut rig = Rig::new();
        rig.sim.input(on_main("ci", "b1", 41, Conclusion::Failure));
        rig.goes_back_after(word);
        rig.removed(word);
        let while_red = rig.rounds().len();
        if rounds[0] == 0 {
            let why = "ci fails on main as well, so the fault can be there. The core goes \
                on once it passes there";
            rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, why);
        }

        rig.sim.input(on_main("ci", "b2", 42, Conclusion::Success));

        assert_eq!([while_red, rig.rounds().len()], rounds, "{word}");
        assert_eq!(rig.told(), []);
    }
}

// ---------- STOPs ----------

/// The STOP takes the core's own entry out. The next one is a person's, so it stays.
#[test]
fn a_landing_stop_delays_the_arm_and_no_round() {
    let mut rig = Rig::new();
    let scope = StopScope::Landing;
    rig.enters_the_queue();
    rig.sim.input(stop(scope.clone()));
    let own = rig.record().disarm_requested.clone().unwrap();
    rig.leaves("manual", &[]);
    let during_the_disarm = arms(&rig.poll());
    rig.sim.input(took_out(own));
    for _ in 0..3 {
        rig.poll();
    }
    assert_eq!(rig.told(), []);

    rig.removed(CHECKS_FAILED);
    let held = rig.sim.state.landing_stop_of(rig.record()).is_some();
    let told = rig.told().len();
    let idle = rig.sim.wait(Span::hours(3));
    let on_end = rig.sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert_eq!((during_the_disarm, held, told), (0, true, 0));
    assert!(!names(&idle).contains(&"alert.raised"), "{idle:?}");
    assert_eq!(on_end, [arm(HEAD)]);
    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);

    rig.arms();
    rig.enters_the_queue();
    rig.leaves(CHECKS_FAILED, &[]);
    let mut stopped = rig;
    stopped.poll();
    assert_eq!(stopped.rounds().len(), 1);
}

#[test]
fn a_hard_stop_does_not_hold_the_arm() {
    let mut rig = Rig::new();
    rig.sim.input(stop(StopScope::Hard));

    rig.goes_back_after(CHECKS_FAILED);

    assert_eq!(rig.rearmed(), [CHECKS_FAILED]);
}

#[test]
fn a_stop_of_the_repairs_leaves_the_arm_and_holds_the_round() {
    let mut rig = Rig::new();
    let scope = StopScope::Repairs;
    rig.sim.input(stop(scope.clone()));
    rig.goes_back_after(CHECKS_FAILED);
    rig.removed(CHECKS_FAILED);

    let why = "the next fix round starts after the end of the `repairs` STOP";
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 0, why);
    rig.sim.input(EventBody::StopCleared(StopCleared { scope }));

    assert_eq!((rig.rounds().len(), rig.told().len()), (1, 0));
}

// ---------- the rules of the rounds ----------

/// Its head passes its checks all the time, so they say nothing of the need.
#[test]
fn a_round_for_a_removal_goes_on_while_its_head_is_green() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.removed(CHECKS_FAILED);
    let first = fix_round(&rig.sim).unwrap();
    rig.sim.start(first);

    rig.sim.input(death(first, Cause::InvalidResult));
    rig.poll();
    rig.sim.wait(Span::hours(3));

    let second = fix_round(&rig.sim).unwrap();
    assert_ne!(second, first);
    assert_eq!(second.job_id, first.job_id);
    assert_eq!(rig.rounds().len(), 1);
}

/// A row that had no run is not replaced because one more check failed.
#[test]
fn a_round_that_waits_for_a_host_stays_when_another_check_of_the_queue_ends() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.enters_the_queue();
    let mut host = registration("h1", 16, &[]);
    host.runtimes = vec![runtime(true, 0)];
    rig.sim.input(EventBody::HostRegistered(host));
    rig.leaves(CHECKS_FAILED, &[("ci", Conclusion::Failure)]);
    rig.reads();
    let before = rig.sim.task_state(2);
    rig.removals -= 1;
    rig.leaves(
        CHECKS_FAILED,
        &[("ci", Conclusion::Failure), ("lint", Conclusion::Failure)],
    );

    rig.reads();

    assert_eq!(rig.rounds().len(), 1);
    assert_eq!(
        [before, rig.sim.task_state(2)],
        [queued(None), queued(None)]
    );
}

/// The round found nothing, and somebody put the head back. One head gets one
/// round.
#[test]
fn a_head_that_had_its_round_and_leaves_the_queue_again_is_for_a_person() {
    let mut rig = Rig::new();
    rig.goes_back_after(CHECKS_FAILED);
    rig.removed(CHECKS_FAILED);
    let run = fix_round(&rig.sim).unwrap();
    rig.sim.start(run);
    rig.enters_the_queue();
    rig.sim.input(death(run, Cause::InvalidResult));
    rig.sim.wait(Span::hours(3));
    let ended = rig.sim.task_state(2);

    rig.leaves(CHECKS_FAILED, &[]);
    let decisions = rig.poll();

    assert_eq!(ended, TaskState::Done { finished_by: None });
    assert_eq!((arms(&decisions), rig.rounds().len()), (0, 1));
    let why = "T-2 was for this head already";
    rig.assert_only_a_person_is_asked(AlertKind::PrQueueFailed, HEAD, 1, why);
}

/// When a service outside fails, the queue takes every pull request out. Those
/// that conflict there wait for nobody.
#[test]
fn removals_of_two_pull_requests_are_repaired_one_at_a_time() {
    for (word, waits) in [(CHECKS_FAILED, true), ("merge_conflict", false)] {
        let mut rig = Rig::new();
        rig.sim.input(add_task(2, Priority::P2));
        let at = rig.sim.current(2);
        rig.sim.start(at);
        let mut second = rig.shown.clone();
        open_pr(&mut rig.sim, 2, 8, HEAD);
        second.pr = 8;
        second.auto_merge = false;
        second.last_removal = LastRemoval::Never;
        let mut show = |rig: &mut Rig, hour: Option<u32>| {
            if let Some(hour) = hour {
                second.last_removal = LastRemoval::Removed {
                    at: format!("2026-12-25T{hour:02}:00:00Z"),
                    reason: word.into(),
                    failed: vec![],
                };
            }
            second.observed_at = rig.sim.clock;
            rig.sim.input(observed(second.clone()))
        };
        show(&mut rig, None);
        rig.goes_back_after(word);
        rig.removed(word);
        let run = fix_round(&rig.sim).unwrap();
        rig.sim.start(run);
        assert_eq!(arms(&show(&mut rig, Some(1))), 1);

        show(&mut rig, Some(2));

        let row = &rig.sim.state.tasks[&TaskId(4)];
        let task_id = TaskId(3);
        let behind = binding::Binding::Repair {
            pr: pr(8),
            hold: RepairHold::Behind { task_id },
        };
        let held = row.held.as_ref().map(|held| held.binding.clone());
        assert_eq!(held, waits.then_some(behind), "{word}");
        assert_eq!(rig.sim.state.has_live_attempt(row), !waits);

        repair(&mut rig.sim, HEAD2);
        rig.pushed(HEAD2);
        rig.poll();
        let row = &rig.sim.state.tasks[&TaskId(4)];
        assert!(rig.sim.state.has_live_attempt(row), "{word}");
    }
}
