//! The knobs of the skeleton, at their defaults. Flow 3 makes them config;
//! until then they are constants, so a replay reads the same values.

use crate::ids::{Bp, Size, Span};
use crate::model::Limits;

/// Counted deaths a job relaunches after; the next one blocks the task (§7.3).
pub const RELAUNCH_MAX: u32 = 2;

/// How long an effect on GitHub fails before it raises an alert, and at
/// least before it is given up (F6-J36).
pub const EFFECT_ALERT: Span = Span::mins(15);
/// How many refusals in a row give an effect up.
pub const EFFECT_REFUSALS: u32 = 10;
/// How long a disarm fails before its alert (F6-J37).
pub const DISARM_ALERT: Span = Span::mins(2);

/// How long GitHub may leave a head out of its merge queue that the core armed
/// and that GitHub could merge, before the core arms it again (F6-J91). On
/// this repo an entry came 4 to 31 s after the last check.
pub const QUEUE_WAIT: Span = Span::mins(2);
/// How long the poller looks for an entry that GitHub made of an arm that
/// ended, more often than it reads a landing (F6-J113).
pub const LATE_ENTRY: Span = Span::mins(1);
/// How many arms of one head without an entry in the queue raise an alert.
pub const UNQUEUED_ARMS_ALERT: u32 = 3;
/// The wait from then on (F6-J92).
pub const QUEUE_WAIT_SLOW: Span = Span::mins(30);
/// How long GitHub may refuse to merge an armed head whose required checks all
/// pass, before the alert (F6-J94). A slow scan fits in it: on this repo the
/// longest one kept such a head out of the queue for 158 s.
pub const BLOCKED_WAIT: Span = Span::mins(15);

/// How long the poller reads a PR fast for a head that an attempt attested and
/// GitHub does not show, from the last event of the run (F6-J96).
pub const HEAD_WAIT: Span = Span::mins(10);

pub const HEARTBEAT: Span = Span::secs(10);
/// No message for this long: the host is `suspect` (J57).
pub const LEASE_TTL: Span = Span::secs(30);
/// Silent for this long, in the core's uptime: the host is `lost` (G17).
pub const HOST_LOST: Span = Span::mins(10);

/// `TICK_S`, the periodic backstop (J87).
pub const TICK: Span = Span::secs(15);
/// `CLOCK_GAP`: with no pass for longer than this, the process was not running,
/// and the core starts again before it records anything (F8-J3).
pub const CLOCK_GAP: Span = Span::mins(2);

/// `RUN_IDLE_MIN`: no runtime event, with no tool call open (J89).
pub const RUN_IDLE: Span = Span::mins(20);
/// The wall-clock cap of a worker run, from `Started` (J89).
pub const WALL_CAP_WORKER: Span = Span::hours(3);
pub const KILL_GRACE: Span = Span::secs(30);
/// An attempt its online host has not started this long after its `Accept`,
/// or after its dispatch before that, ends uncounted (J111).
pub const START_DEADLINE: Span = Span::mins(10);

/// How many registrations of a host within `RECONNECTS_SPAN`, with no heartbeat
/// from it in between, raise an alert (F5-J91). A daemon whose sessions end at
/// once registers about every second, and it sends its first heartbeat
/// `HEARTBEAT` after the session opened.
pub const RECONNECTS_ALERT: usize = 10;
pub const RECONNECTS_SPAN: Span = Span::mins(10);

/// How many alerts the refusals of one input raise: each reason raises one, and
/// a reason can quote what a host sent (F5-J90).
pub const REFUSALS_ALERTED: usize = 10;

/// How long an online host has to report the end of a run that the core told
/// it to kill. The daemon needs about a minute: the grace, then its looks for
/// what is left (§7.6). After this the core classifies the death itself
/// (F5-J55).
pub const KILL_DEADLINE: Span = Span::mins(5);

/// `USAGE_FRESH_MIN`: 2 × `USAGE_PROBE_MIN`.
pub const USAGE_FRESH: Span = Span::mins(20);
pub const USAGE_STOP: Bp = Bp::pct(90);
/// Where the pacing line ends (flow 4 §5): the 10 % from here to the stop are
/// for P0 work alone.
pub const PACE_CEILING: Bp = Bp::pct(80);
/// Where the line starts, which is how much of a fresh window the factory may
/// spend at once. The user has not chosen these two (open question 1).
pub const PACE_BURST_5H: Bp = Bp::pct(40);
pub const PACE_BURST_7D: Bp = Bp::pct(20);
/// Slow mode starts at this share of the line, in percent.
pub const PACE_SLOW_PCT: u32 = 85;
/// How many attempts that are not P0 a pool starts in slow mode in any
/// `PACE_SLOW_SPAN`.
pub const PACE_SLOW_STARTS: usize = 2;
pub const PACE_SLOW_SPAN: Span = Span::mins(30);
/// How long a pool stops after a limit signal that named no reset time,
/// counted from the death of the run the core killed for it (J132).
pub const LIMIT_RESET_DEFAULT: Span = Span::hours(1);
pub const USAGE_JUDGE: Bp = Bp::pct(70);

/// The network schedule (G12): 5, 15, 45, then 120 min, capped at 6 h.
pub const BACKOFF: [Span; 5] = [
    Span::mins(5),
    Span::mins(15),
    Span::mins(45),
    Span::mins(120),
    Span::hours(6),
];

/// The wait at `step` of the network schedule, from 0. The jitter is the
/// number of the task's or the job's id, so a replay gives the same time (G12).
pub(crate) fn backoff(step: u32, id_no: u64) -> Span {
    let [.., longest] = BACKOFF;
    let wait = usize::try_from(step)
        .ok()
        .and_then(|step| BACKOFF.get(step).copied())
        .unwrap_or(longest);
    wait + Span::secs((id_no % 60).cast_signed())
}

/// Rejects in a row that count, and end a job without a task (F5-J42). The
/// waits before the fifth are 3 h 5 min, so a shorter outage fails no job.
/// Also how many starts in a row that the hosts miss end such a job, with the
/// same waits (F5-J62).
pub const REJECTS_MAX: u32 = 5;

/// `TASKLESS_RETRY_H`: how long after a review of a head failed the next one
/// of the same head starts (F6-J34).
pub const TASKLESS_RETRY: Span = Span::hours(6);
/// How many counted deaths the failed reviews of one head may have in all
/// before it gets no more (F6-J34): two reviews at the relaunch cap.
pub const REVIEW_DEATHS_MAX: u32 = 2 * (RELAUNCH_MAX + 1);
/// The `protocol_minor` from which a daemon fetches a judged head from GitHub
/// and writes the last verdict and the task beside it (flow 5 §3.10, F5-J44).
pub const JUDGED_HEAD_MINOR: u32 = 2;
/// The `protocol_minor` from which a daemon places the head of a branch for a
/// run that reads it, with files beside it (flow 5 §3.10, F5-J111).
pub const READ_BRANCH_MINOR: u32 = 3;
/// The `protocol_minor` from which a daemon writes files beside a worktree
/// (flow 5 §3.10, F5-J122).
pub const BESIDE_FILES_MINOR: u32 = 4;

/// `REPAIR_CHECKS_WAIT_H`: how long a repair waits for checks that run again,
/// its own or those of the pull request before it (F6-J174, F6-J176).
pub const REPAIR_CHECKS_WAIT: Span = Span::hours(2);

/// `IDLE_REASON_STALE_H`: nothing has run, and one idle reason has stood, for
/// this long (flow 4 §6).
pub const IDLE_REASON_STALE: Span = Span::hours(2);
/// How many decisions the alert `idle` names. It counts the others (F4-J92).
pub const IDLE_DECISIONS_NAMED: usize = 10;
/// `RESERVATION_WAIT_ALERT_H`: a wait for room this long outlasts every run
/// that was live when it began (flow 4 §6).
pub const RESERVATION_WAIT_ALERT: Span = WALL_CAP_WORKER;

/// `FILL_AREA_CAP`: how many `running` rows of one area a repo may have
/// (flow 4 §4).
pub const FILL_AREA_CAP: usize = 2;

/// How long the files of a pull request may stay unknown while a row waits for
/// them (flow 4 §6). A few polls that fail are no reason to call a person.
pub const FILES_UNKNOWN_ALERT: Span = Span::secs(15 * 60);

/// Infrastructure requeues in a row that raise an alert (G12).
pub const INFRA_REQUEUE_ALERT: u32 = 5;

/// The handover of a job that raises an alert (F5-J105).
pub const HANDOVER_ALERT: usize = 5;

/// `core status` lists the boots of this time (flow 8 §13). The state keeps at most
/// `BOOTS_KEPT` of them, because a crash loop makes hundreds.
pub const BOOTS_SHOWN: Span = Span::hours(24);
pub const BOOTS_KEPT: usize = 50;

/// A class is sized by the `CLASS_SIZE_PCT` percentile of its last
/// `CLASS_PEAKS_KEPT` measured peaks once it has `CLASS_PEAKS_MIN` of them, and
/// by its kind's default before that (§1.3, J56).
pub const CLASS_PEAKS_KEPT: usize = 20;
pub const CLASS_PEAKS_MIN: usize = 5;
pub const CLASS_SIZE_PCT: usize = 90;

/// A class is small work when the median of its last `CLASS_RUNS_KEPT` runs is
/// under `SMALL_TASK`, and it has `CLASS_RUNS_MIN` of them (flow 4 §3).
pub const CLASS_RUNS_KEPT: usize = 20;
pub const CLASS_RUNS_MIN: usize = 5;
/// `small_task_min`.
pub const SMALL_TASK: Span = Span::mins(30);

/// The per-kind default reservation until a class has `CLASS_PEAKS_MIN` peaks.
pub const WORKER_SIZE: Size = Size {
    cores_milli: 4_000,
    ram_mb: 8 * 1_024,
    disk_mb: 20 * 1_024,
};

pub const WORKER_LIMITS: Limits = Limits {
    turn_budget: 75,
    turn_ceiling: 150,
    token_budget: 250_000,
    token_ceiling: 375_000,
    result_resume_max_tokens: 100_000,
};

/// The most bytes that a job may write in its brief, counted as its prompt
/// shows them (F5-J92). It is the limit of the text of a task (F5-J65).
pub const BRIEF_MAX_BYTES: usize = 256_000;

/// The most bytes of each of `finished`, `next_step` and the open questions of
/// a `brief_final` that is over `BRIEF_MAX_BYTES`.
pub const BRIEF_FINAL_TEXT_MAX: usize = 32_000;

/// The result schema id and version of a worker job (flow 5 §5).
pub const WORKER_SCHEMA: &str = "worker/1";
pub const FIXER_SCHEMA: &str = "fixer/1";
pub const RESEARCH_SCHEMA: &str = "research/1";

/// The most characters (Unicode code points, as JSON Schema counts them) of the
/// findings of a `research` row (F5-J151). They go into the prompt of each row that
/// waits for it, and `ROW_DEPS_MAX` of them at the limit are 200,000.
pub const FINDINGS_MAX: usize = 20_000;

/// The default reservation of a job that only reads. It has a checkout of the repo
/// and runs nothing, since it has no shell. It takes the worker's until its class is
/// measured.
pub const REVIEW_SIZE: Size = WORKER_SIZE;

/// §8.1: the budgets of a kind that writes no branch, and of the investigator of a
/// red pull request, which reads as much as they do.
pub const READER_LIMITS: Limits = Limits {
    turn_budget: 75,
    turn_ceiling: 150,
    token_budget: 400_000,
    token_ceiling: 600_000,
    result_resume_max_tokens: 100_000,
};

pub const REVIEW_SCHEMA: &str = "review/1";
pub const DRAFTER_SCHEMA: &str = "decision-drafter/1";
pub const JUDGE_SCHEMA: &str = "judge/1";

/// Whether the core follows a recommendation that no person chose (flow 2 §5).
/// With `false` every decision waits for an answer, and drafters and judges go on
/// as before. Every pass and every page follows it (F2-J93). It stays `false` until
/// the user says that the core may act before a ruling can be replaced (F2-J135).
/// To change it, raise `RULES_VERSION` and record the log of the rules again.
pub const DEFAULTS_APPLY: bool = false;
pub const INVESTIGATOR_SCHEMA: &str = "investigator/1";

/// `INVESTIGATORS_MAX`: how many investigators one job of a task gets, one each
/// time it reaches its relaunch cap (F5-J143). So a job has at most
/// `(INVESTIGATORS_MAX + 1) * (RELAUNCH_MAX + 1)` deaths that counted. With 0
/// the core starts none, and each task at its cap waits for a person.
pub const INVESTIGATORS_MAX: usize = 2;

/// The most characters of what an investigator says of all deaths together, or
/// of why a pull request stays red, which an alert can repeat, and of what it says
/// of each death (F5-J142). The question for a redesign has as many as the first.
pub const ROOT_CAUSE_MAX: usize = 1_000;
pub const DEATH_EVIDENCE_MAX: usize = 2_000;

/// The most steps of the plan for a red pull request, and the most characters of
/// each one. All of them together have at most [`DECISION_TEXT_MAX`] bytes.
pub const PLAN_STEPS_MAX: usize = 20;
pub const PLAN_STEP_MAX: usize = 1_000;

/// The most findings one review may have. The list is stored in the log and
/// goes into the `Assign` of the PR's next review (F5-J43).
pub const REVIEW_FINDINGS_MAX: usize = 50;

/// The most characters (Unicode code points, as JSON Schema counts them) of
/// a path or an id in a review, and of each of its other texts (F5-J50).
/// 50 findings at the limit are 1.3 MB of 4-byte characters, and 2 MB of
/// control characters escaped in JSON. A gRPC message may have 4 MiB.
pub const REVIEW_NAME_MAX: usize = 500;
pub const REVIEW_TEXT_MAX: usize = 2_000;

/// `FIX_ROUNDS_MAX`: how many fix rounds the core starts by itself for one pull
/// request, over all of its heads, before an investigator looks into it, and again
/// after that (flow 1 §4, J11).
pub const FIX_ROUNDS_MAX: usize = 3;

/// `PR_INVESTIGATORS_MAX`: how many investigators one pull request gets, each
/// after [`FIX_ROUNDS_MAX`] rounds since the one before it (flow 1 §4, G14). So a
/// pull request has at most 3 + 1 + 3 + 1 + 1 rows before it needs a redesign.
pub const PR_INVESTIGATORS_MAX: usize = 2;

/// How often the core arms one head again that the merge queue took out, over all
/// of GitHub's words for it (flow 6 §5, F6-J180). A word that comes a second time
/// ends it before that.
pub const QUEUE_REARMS_MAX: usize = 2;

/// The most failed checks that the reason of a fix round names, and the most
/// characters of each text of GitHub in it (J79). They are stored with the row.
pub const FIX_CHECKS_MAX: usize = 50;
pub const FIX_TEXT_MAX: usize = 500;

/// The most bytes, as JSON, of a draft's entry and of each other text and list
/// of a decision (F2-J28). They are checked where the text comes in.
pub const DECISION_ENTRY_MAX: usize = 128_000;
pub const DECISION_TEXT_MAX: usize = 8_000;
/// The most days of work that an option can say it takes (F2-J72). One that
/// takes longer than a year is no single option.
pub const EFFORT_DAYS_MAX: u32 = 365;
/// The most characters of the id of an option, and of the key of a row (F2-J72).
pub const OPTION_ID_MAX: usize = 40;
/// The most characters of the name of a row (F2-J72). It becomes the title of a
/// pull request, for which GitHub takes 256 characters.
pub const ROW_NAME_MAX: usize = 200;
/// The most deps of a row of a draft (F2-J72). Each can move along a chain of
/// tasks that handed their work on, one decision for each step. With
/// `MAX_FOLLOW_UPS` rows a pass has room for chains of 49 steps.
pub const ROW_DEPS_MAX: usize = 10;
/// The most files and the most tags of a row of a draft (F2-J98). A row that changes
/// more can name a directory. An option of `MAX_FOLLOW_UPS` rows then always fits
/// into the file that a judge reads.
pub const ROW_FILES_MAX: usize = 100;
pub const ROW_TAGS_MAX: usize = 20;

/// What a job that writes no branch may do with its GitHub token (§3.9).
pub const READ_PERMISSION: &str = "contents:read";

/// The most `follow_ups` one result may carry, and the most rows of an option or
/// an undo plan of a draft. Each entry becomes a task row in the same pass, so
/// the list is bounded where it is parsed (J123, F2-J72).
pub const MAX_FOLLOW_UPS: usize = 20;

/// The most `questions` of one result (flow 2 §3).
pub const MAX_QUESTIONS: usize = 5;
/// The most questions that the runs of one task ask, together with the runs of all
/// that came from it (F2-J132). Each costs a person's attention, and nothing else
/// ends a chain of tasks that ask and ask again.
pub const QUESTIONS_OF_WORK_MAX: usize = 10;

/// The most characters of the name of a goal or a milestone, which stands in a
/// line of its own in every view.
pub const GOAL_NAME_MAX: usize = 200;
/// The most criteria of a goal, and the most characters of each. The planner and
/// the exit check get all of them in one page, and answer for each one. A goal
/// with more is several goals.
pub const CRITERIA_MAX: usize = 50;
pub const CRITERION_TEXT_MAX: usize = 2_000;
/// The most characters of the reason why a goal is withdrawn.
pub const WITHDRAWAL_REASON_MAX: usize = 1_000;
