# Flow 1 — Task lifecycle (draft)

*Draft, 2026-12-13; **revised 2026-12-19**: the Q1–Q5 answers (2026-12-13) and
the 2026-12-19 answers (relaunch-cap classification, host tags, milestone rule)
applied; **judgment audit applied 2026-12-19 (round 4)** — every decision labelled
verified / confirmed / judgment, citations at workspace HEAD `27b7887b1` unless a
commit is named; **review fixes applied 2026-12-19 (round 5)** — the creation
table in ladder order, one STOP predicate, `focus` as an eligibility filter,
`finished_by` closes, a `redesign` blocked reason, `late_red_of`, user
pause/resume, archive and cleanup rules (J18–J25); **goals applied 2026-12-19
(round 7)** — an optional `goal` link, the milestone derived from it, the upkeep
lane, and the revised generator rule ([§1.19](../05-glossary.md#119-goal); J26–J34); **rounds 7b–8b applied
2026-12-19** — the outranking set replaces the immediate tier in the order, a
regression fix row, the planner's re-plan of a failed goal, and the ingest flow
for proposed goals (J35–J48); **gap closing applied 2026-12-19** — the
escalation trigger (G14), backoff by cause (G12), the bounded result resume
that narrows refusal 9 (G7), STALE_BLOCKED_H per reason, and fixers not exempt
from reservation (J56); **round 9, the defaults review, the review fixes and the
walking-skeleton points applied 2026-12-19** — the maintenance lane replaces
the immediate tier and the "upkeep lane", user requests become or join goals,
security by severity, the accepted defaults marked confirmed, one redesign
shape (J67), one row for a late red on a closed goal (J68), unknown-cause deaths
counted and causes taken from structured signals (J78), per-pool usage stop,
briefs in the store, tasks inserted through the core CLI; **the flow 5/6
cross-check applied 2026-12-20** — each fixer a separate P0 row linked by
`fix_of` (decision A), the unattended test as "no live attempt holds the PR"
(decision E, the time-window knobs dropped), `waiting-on-pr` for any PR in
`prs` (J94), the typed `outcome: checkpoint`, the third counted death as the
cap, the conflict re-land in v1 (decision F), stuck PRs cleared by the factory
(decision B; J80). **"develop" in this flow means the repo's configured
integration branch** (`core repo add … --integration-branch`; no branch name
is assumed, J93). **Reviewed by the user 2026-12-20** (the code gate for the
walking skeleton passed; J101 added after the review). **Changed 2026-12-22** by
flows [2](flow-02-decisions.md), [4](flow-04-scheduling.md),
[8](flow-08-recovery.md) and [11](flow-11-generators-goals.md), and not yet
reviewed in these places: when a need is met, the row-source ladder, outranking
computed at sort time, generated work by its priority, waiting filters and gates, the new row sources, what a
follow-up inherits, a row of a replaced ruling, the PRs of a row that ends, and
`unstick` in the MWE. **"The user" in this flow is the factory's user, which is
the driver** (confirmed 2026-12-22, two loops). Consistent
with [§1](../05-glossary.md) (revised 2026-12-19): the state
set and transition table are [§1.1](../05-glossary.md#11-taskstate)'s, the ordering is [§1.2](../05-glossary.md#12-launch_queue)'s, the gates are [§1.3](../05-glossary.md#13-host_tags)'s and [§1.4](../05-glossary.md#14-footprint)'s,
the budget rules are [§1.11](../05-glossary.md#111-turn_budget)'s. Grounded in the experiment: README steps 2/4/4a/4b/4c/7
and the scripts they name (`launch.sh`, `find-dead.sh`, `fix-unattended.sh`,
`close-merged.sh`, `archive-split.py`, the lander re-land), traps `checkpoints`,
`fresh-fixer`, `resumed-checkpoint`, `decision-rows`, `under-launching`,
`orchestrator-idle`, and lessons-learned §5, §10.2, §14. Where the core deliberately
differs — a deterministic program replaces the LLM session that worked the ACTIONS
list — it is marked. Answered questions and what stays open are in
[07-open-questions.md](../07-open-questions.md#flow-1-questions--answered-and-what-stays-open).*

A row's life: **created → queued → running → (done | dropped) → archived**, with
`paused` and `blocked` as the held states in between (no `parked` — removed,
confirmed 2026-12-19, round 4). Every state word is
[§1.1](../05-glossary.md#11-taskstate)'s; stamps, PR citations and reasons are structured fields the core writes next
to the state, never prose in it.

## 1. Creation

**Row sources.** A row is created when its event arrives. The table keeps the
experiment's ladder numbers as history, but they no longer order anything: the
launch order of [flow 4 §3](flow-04-scheduling.md#3-the-total-order) alone decides
what runs (confirmed 2026-12-22, F4-Q7 A). Flow 1 fixes what each source produces
and what every row must carry.

| ladder | source | row produced | priority at creation ([§1.5](../05-glossary.md#15-priority)) |
|---|---|---|---|
| 1 | alerts, red PRs, flakes | red-develop fixer, red/conflict/queue-failed PR fixer, auto-fixer — each fixer a separate row linked by `fix_of` to the task and PR it fixes (confirmed 2026-12-20, decision A; details **judgment**, J79); a flake gets a root-cause row (a rerun only gathers evidence; a *shown* platform outage gets a plain rerun and the evidence, no row) | **P0** for red-develop, red-PR fixers and auto-fixers (verified as precedence, [§1.5](../05-glossary.md#15-priority); J2); the flake root-cause row takes the priority of the work it unblocks |
| 2 | queued rows whose wait ended | no new row: an existing `queued` row becomes eligible when its deps reach `done`, its needed decisions are in force ([flow 2 §1.1](flow-02-decisions.md#11-decision)), its goal's milestone is reached, or its backoff ends; a `paused` row whose wait condition ended returns to `queued` ([§2](#2-the-state-machine)) | unchanged |
| 3 | planner generator ([§1.17](../05-glossary.md#117-generator)) | the planner decomposes the active milestone's goals ([§1.19](../05-glossary.md#119-goal), [§1.18](../05-glossary.md#118-milestone)) into rows, and may add rows to an open goal (confirmed 2026-12-19 (defaults review), J28); when a goal's exit check fails it re-plans that goal and proposes the missing rows (confirmed 2026-12-19, round 7b); every planner row **links a goal** and takes its milestone (confirmed 2026-12-19, round 7); spec drift is a computed check, not a planner pass ([§1.19](../05-glossary.md#119-goal); J34) | P2 for MWE/core work, per what it unblocks (confirmed 2026-12-19 (defaults review), J14) |
| 4 | quality work: other generators ([§1.17](../05-glossary.md#117-generator)) | quality review [MWE, daily], security review and e2e-test growth [v1]: config-driven rows. Quality-review findings are maintenance rows with an exact duplicate key, and near matches get a judging pass ([flow 11 §4](flow-11-generators-goals.md#4-duplicates)); each generator runs on its own cadence and also when the eligible set runs dry (confirmed 2026-12-19, defaults review, J4) and **links the goal it concerns, or no goal** (maintenance lane) (confirmed 2026-12-19, round 7; revises "must target a milestone"); a security-review finding with a failing signal or `high`/`critical` severity is in the outranking set and sorts ahead of goal work despite its generator origin, while `low` and `medium` findings sort by priority beside goal work (confirmed 2026-12-19, round 9: severity decides; J37 replaced; no filler band since 2026-12-22, F4-J20) | the generator's default priority, **P3** unless its config sets another (confirmed 2026-12-19 (defaults review), J4/J14); this priority decides the row's place, and a generated row is never small work (confirmed 2026-12-22) |
| 5 | CI measurements | a measurement row (queue and CI timings; the experiment's step 6, "the daily quality review, queue and CI measurements"); whether it becomes a generator is flow 11's business | **P3** (confirmed 2026-12-19 (defaults review), J14) |
| event | decision answers and defaults ([§1.12](../05-glossary.md#112-carried_by)) | the rows the ruling's `carried_by` names — created in the same transaction ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)); a steer adds a research row, and a replaced ruling adds revert rows and copies of the rows that ran with it ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row)) | the priority of what they unblock; **never a launch of their own** ([§1.5](../05-glossary.md#15-priority), traps `decision-rows`: the experiment's failure was a decision row written `running` and spawned in the same step) |
| event | follow-ups in a job's typed result ([§1.17](../05-glossary.md#117-generator)) | one row per entry of the result's structured `follow_ups` field, created when the core applies the result, carrying the parent's id and context — a normal row source, not a generator and not a harvest of briefs (confirmed 2026-12-19, round 4) | the parent's priority and the parent's **goal and milestone** (confirmed 2026-12-19 (defaults review), J10). [MWE] It also inherits the parent's `needs` and `rulings[]`, and the rulings that the parent ran with (**judgment**, F2-J16, F2-J17), and goes to the maintenance lane when the goal is no longer `open` (**judgment**, F11-J28) |
| event | user feedback (flow 7) | free text ("feedback") → steward job → typed proposals → user confirms → rows; steering takes two forms, feedback and decisions, with no terminal chatting (confirmed 2026-12-13, Q3). A user row either links a goal — an existing one, or a new goal in the current or next milestone — or is maintenance (confirmed 2026-12-19, round 9: non-maintenance work, including the user's own requests, becomes or joins a goal); the user picks which (**judgment**, J76). The user and the driver can also insert a task with the core CLI, `core task add …`, a command the core records as an event (confirmed 2026-12-19, walking-skeleton design points) | whatever the user sets |
| event | goals: user, planner, ingest ([§1.19](../05-glossary.md#119-goal)) | no row directly: a new goal (user via the UI; proposed by the planner or by an `ingest` job reading an input document — confirmed 2026-12-19, round 7) is decomposed by the planner into rows (ladder 3). Proposed goals follow the ingest flow, with no approval step: clear → goal; unclear → a research row, which may end in a decision under the normal reversibility rules; items paused by the user or waiting on held decisions are never proposed (confirmed 2026-12-19, rounds 7b and 8b; G22 resolved; checks confirmed 2026-12-19 (defaults review), J48) | per ladder 3 |
| event | regression of a closed goal ([§1.19](../05-glossary.md#119-goal)) | a fix row in the maintenance lane, linked to the goal for traceability (confirmed 2026-12-19, round 7b) through `regression_of`, not `goal`, so it has no milestone (**judgment**, J42); the goal stays closed unless the fix fails to restore the exit check. A late red on one of the goal's PRs makes this one row, which also carries `late_red_of`; no separate late-red row is created, and an open row for the same PR or goal absorbs a new failure as evidence (**judgment**, J68) | P0 when develop is red, otherwise P1 ("a P0/P1 fix task", confirmed round 7b; the split **judgment**, J42); in the outranking set as a regressed exit check |
| event | known faults and red release runs [MWE] ([flow 11](flow-11-generators-goals.md)) | a goal that closes creates one maintenance row per known fault, with `fault_of`; a red release run creates one maintenance row, with `release_red_of`, that counts as a failing signal | P2 for a fault, P1 for a red release run (**judgment**, F11-J19, F11-J21) |
| event | driver surgery [MWE] ([flow 8 §7.1](flow-08-recovery.md#71-the-surgery-record-mwe)) | one maintenance row on the factory-core repo, the factory bug; none when the driver names an existing one | P2 (**judgment**, F8-J9) |
| event | redesign answered ([§1.1](../05-glossary.md#11-taskstate)) | after a task-caused relaunch-cap escalation (confirmed 2026-12-19, round 2) or a fixer-ladder escalation (Q4), the redesign decision is created and the original row waits `blocked` with reason `redesign` and `needs` on it; when the decision is in force, the follow-up rows its ruling names are created, carrying the original's context, and the original closes `done` with `finished_by` (one shape for both, confirmed 2026-12-20, J67) | the original row's priority, goal and milestone (confirmed 2026-12-19 (defaults review), J10) |
| event | undecided question at finish (Q1) | a follow-up task carrying the context, with `needs` on the decision (confirmed 2026-12-13); the original closes `done` with `finished_by` (verified precedent, T-1432→T-1794, T-1522→T-1790); this replaces the `parked` state | the original row's priority, goal and milestone (confirmed 2026-12-19 (defaults review), J10) |

Rows 1–5 are in the experiment's ladder order (verified,
`work/README.md:74-82`: alerts → rows whose wait ended → planner specs → quality
work → queue and CI measurements), minus its harvest step (the old step 3). Every other row is an `event` row, which the core creates when it applies the event. The priority each source assigns is confirmed 2026-12-19 (defaults review; J14).

**The outranking set** (confirmed 2026-12-19, round 8b; [§1.2](../05-glossary.md#12-launch_queue)).
The core computes a row's `outranks` reason when it sorts the queue, from structured
fields only, and stores no mark (**judgment**, F4-J5; this changes the confirmed
detail of J35, which set it at creation, and keeps its rule). It applies only to a row in
the maintenance lane — a row that links a goal is never in the set (round 9:
"inside it"; confirmed 2026-12-20, J77): `failing-signal` (red develop, a red or
conflicting PR, a flaky test, a regressed exit check, a failing health probe —
row 1's sources, regression fix rows and red release runs), `security` (a security finding with a
failing signal or a structured `high`/`critical` severity; confirmed
2026-12-19, round 9), or
`small` (a Dependabot patch or minor bump, read from the PR's semver metadata —
not a major bump — or a one-area row of a task class whose measured median run
time is under `small_task_min`). A generated row is never `small` (confirmed
2026-12-22, "Priority decides"), and neither is a row that was split off from a generated
row (**judgment**, F4-J20). Any other row has no `outranks` reason and sorts by
priority alongside goal work.

**What a row must carry at creation** — the core validates every field and refuses
the row otherwise:

- `id` (unused across the active board and the archive), task text, name (IDs with
  names everywhere, user contract).
- `priority` ∈ {P0, P1, P2, P3} ([§1.5](../05-glossary.md#15-priority)). The core sets it from the source (table
  above); the driver and the user may change it with `core task set-priority` (F4-J65), and the user
  also in the UI — the event
  `task.priority_changed`, effective in the next pass (F4-J6).
  P4 and any other value are refused.
- required host tags ([§1.3](../05-glossary.md#13-host_tags); confirmed 2026-12-19, replacing the fixed slot
  class). What the core refuses about a tag set (an unknown tag, an empty set) is
  open with [§1.3](../05-glossary.md#13-host_tags).
- `footprint` ([§1.4](../05-glossary.md#14-footprint)): declared files and area tag. Never inferred from task text.
  A row declaring no files holds nothing on file overlap (verified: the radius
  budget and UNKNOWN_RADIUS are off in the experiment since 2026-12-01).
- `prs` ([§1.1](../05-glossary.md#11-taskstate)): the structured PR column, empty at creation; the core fills it
  when a PR is linked, through the one event `task.pr_linked` (confirmed
  2026-12-13, Q2; the event **judgment**, J93).
- `fix_of` — on a fixer row only: `{task_id, repo, pr, head_sha, reason, checks}`, the task whose PR it
  fixes (confirmed 2026-12-20, decision A), the head that the round started on, why it started, and
  the required checks that failed on that head. A
  round can take several attempts, and the head that a later one starts from can be the
  push of an earlier one, so only the row can say which head the fix has to move
  (**judgment**, J79). The `reason` is `block` with the id of the judgment, `checks`,
  `conflict`, or `queue-removal` with GitHub's word for it and the checks that failed in the queue. The `checks` stand beside it and not in
  it, because a head can be in conflict and red at once. A check has its name and its
  run id. The row keeps the reason because the PR can move on before a later attempt
  starts. It names at most FIX_CHECKS_MAX (50) checks, and each text of GitHub is cut to
  FIX_TEXT_MAX (500) characters (**judgment**, J79). The run gets those texts in a file
  and never in its prompt (F5-J33). The fixer's job pushes to that
  task's PR branch; the PR stays in the original task's `prs`, and the original
  stays `running` (`waiting-on-pr`). A `red`-mode investigator on the ladder is
  a `fix_of` row too (**judgment**, J79). The round that carries out the plan of one names its
  judgment as `plan` in `fix_of` (**judgment**, F6-J190).
- `goal` ([§1.19](../05-glossary.md#119-goal)): optional only for maintenance (confirmed 2026-12-19,
  rounds 7 and 9). Feature work links a goal; operations work (CI, flakes, red
  develop, fixers, Dependabot, security findings, factory maintenance) links
  none — the **maintenance lane** (round 9; the round-7 "upkeep lane"). Any
  other row, including a user's own request, links a goal — an existing one, or
  a new goal created in the current or next milestone (confirmed 2026-12-19,
  round 9). The source declares the lane as a structured field (**judgment**,
  J76). The named goal must exist and be `open` (confirmed 2026-12-19 (defaults
  review), J32). A follow-up row inherits its parent's goal (confirmed
  2026-12-19 (defaults review), J10).
- `milestone` ([§1.18](../05-glossary.md#118-milestone)): **derived from the goal** when the row links one
  (confirmed 2026-12-19, round 7); a row may not declare a milestone different
  from its goal's (confirmed 2026-12-19 (defaults review), J32). A row with no
  goal is maintenance and has **no milestone**; **no row declares a milestone
  without a goal** (round 9; this revises J32, which allowed a user or imported
  row with a milestone and no goal; resolved 2026-12-20: round 9 governs, J32). There is **no immediate tier** (confirmed
  2026-12-19, round 9; J39 resolved): a maintenance row sorts first only if it
  is in the outranking set, and otherwise by priority alongside goal work in the
  nearest active milestone's band (confirmed 2026-12-19, rounds 8b and 9; J36).
  A generator row links a goal or is maintenance with no goal and no milestone,
  sorting by its priority (confirmed 2026-12-19, round 7, and 2026-12-22; F4-J20); a
  follow-up row inherits its parent's (confirmed 2026-12-19 (defaults review),
  J10). At import, deterministic rules assign milestones and goals, and every
  remaining task — including one mapped to a milestone but to no goal — lands
  on the UI's **unassigned** list, not launchable until the user assigns it a
  goal or marks it maintenance (confirmed 2026-12-19, round 4; the goal
  requirement **judgment**, J76; [§1.18](../05-glossary.md#118-milestone)).
- `rulings[]` [MWE]: the rulings the row exists for, set by the core only
  ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out); **judgment**, F2-J16).
  Each launch adds to a second list, `ran_with[]`, the rulings that it follows. A copy
  names its original in `copy_of` (**judgment**, F2-J17). A row that undoes an option has the source `revert`, with the decision
  and the ruling (F2-J167).
- `deps` / `needs` ([§1.9](../05-glossary.md#19-deps)): every named id must exist; a cycle anywhere in the graph
  is a refusal — no row in a cycle is eligible, and the cycle is reported with its
  members (**judgment**, J73).
- For decision-driven rows: the `carried_by` linkage of the answering decision
  ([§1.12](../05-glossary.md#112-carried_by)) — the row exists *because* the answer named it.

**Creation refusals** (each leaves the board unchanged and names the binding fact):
duplicate id; priority outside P0–P3; dep or need naming an unknown id; a
decision-driven row created as `running` or launched on its own; a `goal` naming
an unknown goal or one that is not `open`; a milestone different from the
linked goal's; any row declaring a milestone without a goal (each
confirmed 2026-12-19 (defaults review), J32, following from the round-7 rule,
confirmed 2026-12-19; widened from generator rows to every row by round 9). A
row with no goal and no milestone is **accepted** as maintenance (confirmed
2026-12-19, rounds 7 and 9; this replaces the earlier refusal of a generator row with
no milestone). A new row in a focused-away area is
**accepted** and waits as `queued` — `focus` is an eligibility filter only
([§1.6](../05-glossary.md#16-knobs); confirmed 2026-12-19 (defaults review), J18).

## 2. The state machine

[§1.1](../05-glossary.md#11-taskstate)'s transitions, drawn with the checks the core runs on apply. "Proposer" is who
may start the transition: a job's typed result only ever *proposes* — the core
applies it after its own checks, or refuses it ([§1.1](../05-glossary.md#11-taskstate) write owner). The core
initiates everything else.

| from → to | trigger | guard | checks the core runs on apply | proposer |
|---|---|---|---|---|
| queued → running | dispatch ([§1.2](../05-glossary.md#12-launch_queue)) | eligible (not in backoff, deps `done`, needs in force, milestone reached; [v1] not focused away; [flow 4 §2](flow-04-scheduling.md#2-waiting-filters)); no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue ([§1.6](../05-glossary.md#16-knobs); confirmed: 2026-12-13 "blocks launching only"; scoped STOP 2026-12-19, round 3; a hard one holds fixers 2026-12-25, F4-J86); a host with the required tags admits ([§1.3](../05-glossary.md#13-host_tags)); usage admits ([§1.14](../05-glossary.md#114-usage_state)) | row is `queued` (a second launch of one row is refused); row is on the computed `launch_queue`; host tags match, the reservation fits, same-file overlap and the area cap admit ([§1.4](../05-glossary.md#14-footprint)), usage pace and reserve admit — every refusal names its binding constraint | core only |
| queued → paused | user event (pause) | via the UI, with a free-text reason and optionally a wait condition (confirmed 2026-12-19 (defaults review), J22) | event valid; a pause without a reason is refused (refusal 27); reason and wait condition are structured fields. `focus` never pauses a row (J18) | user only |
| paused → queued | computed | its wait condition ended | re-read the world, never the row's prose: a dep reached `done`, a needed decision came into force, a PR in `prs` merged | core only |
| paused → queued | user event (`resume`) | via the UI (confirmed 2026-12-19 (defaults review), J22) | event valid; the row is `paused` | user only |
| running → queued | relaunch | dead ([§1.1](../05-glossary.md#11-taskstate)) or checkpointed ([§1.11](../05-glossary.md#111-turn_budget)) | the death signal read (`dead`, below); relaunch count < RELAUNCH_MAX (2) unless the death was a planned `outcome: checkpoint` or an attested infrastructure death; stamp `relaunched <UTC>`; the brief is re-rendered into a fresh attempt | core only |
| running → queued | requeue: a PR closed unmerged by a non-core actor | the PR is in the row's `prs` | `task.pr_unlinked`; fresh from the brief, so the next attempt opens a new PR; not counted, no backoff (confirmed principle 2026-12-20, decision B; the rule **judgment**, J80) | core only |
| running → blocked | relaunch cap reached, a typed hold, or a redesign escalation | a counted death when the relaunch count already equals RELAUNCH_MAX — the third counted death; or a typed result proposing `not-reproducible` / `duplicate`; or the fixer ladder escalates ([§4](#4-the-fixer-round-ladder); reason `redesign`, J23) | the cap check (a third counted death after 2 relaunches; verified, `find-dead.sh`: "relaunched twice: set blocked") → reason `relaunch-cap` and an **investigator job dispatched to classify the deaths** (confirmed 2026-12-19; built, [flow 5 §5.3](flow-05-jobs-and-runtimes.md#53-investigator-payload-mwe)); the driver's `unstick` clears the block at any time (**judgment**, J98); every `blocked` carries a `blocked_reason` from the closed set with a defined exit, or is refused (confirmed 2026-12-19, round 4); a dependency or decision wait is never `blocked` — it is a computed wait ([§1.9](../05-glossary.md#19-deps)) | core (cap); job proposes the typed holds |
| blocked → running | the driver's `unstick`; [MWE] only with an open surgery ([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)) | the row is `blocked` with reason `relaunch-cap` (an investigator at work on it is cancelled with `superseded`), or with reason `not-reproducible` while its PR is red, conflicting, queue-failed or refused ([flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red), **judgment**, F6-J103), or was merged into another branch (F6-J186) | a **new worker job** for the task, on its branch (its PR branch when it has one), first attempt with reason `unstick`; placed outside the launch-queue check, and held by the gates that [flow 4 §4](flow-04-scheduling.md#4-the-gates) names for it (F4-J33); not counted, and the new job starts with no counted deaths (**judgment**, J98) | driver (an operator event) |
| blocked → queued | investigator typed result: `infrastructure` | the row is `blocked` with reason `relaunch-cap` | the classified deaths (network, host, runtime, usage limit) are removed from the relaunch count; requeue with the backoff for their cause (confirmed 2026-12-19). Every counted death has to be one, and a job gets at most 2 investigators (**judgment**, F5-J143) | investigator proposes; core applies |
| blocked → blocked | investigator typed result: `task` | the row is `blocked` with reason `relaunch-cap` | one death or more is of the class `task`. A redesign decision is raised and drafted (flow 2; confirmed 2026-12-19, round 2; built, F5-J157); the reason becomes `redesign` and the row gains `needs` on the decision — the same shape as a fixer-ladder escalation (confirmed 2026-12-20, J67) | investigator proposes; core applies |
| blocked → done | the redesign decision is in force | the row is `blocked` with reason `redesign` | the answer's `carried_by` rows are created as follow-ups carrying the original's context ([§1 creation table](#1-creation)); the original closes `done` with `finished_by`, its brief must exist (verified precedent: the experiment closed such originals "finished by T-x", e.g. T-1432→T-1794, T-1522→T-1790; J23, J67) | core only |
| blocked → done | computed: a person merged its PR | the row is `blocked` with reason `redesign`, and the last PR of its branch merged into the integration branch | the row is `done` with no `finished_by`, and the redesign decision closes with `original-done` when it is the driver's (**judgment**, F2-J154, F6-J197) | core only |
| blocked → queued [MWE] | the redesign decision closed with no option | the row is `blocked` with reason `redesign`. Only the copy of a row of a replaced ruling can meet this ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row)) | the `needs` on the decision is removed, and the copy starts the work over (**judgment**, F2-J21) | core only |
| blocked → queued | the next failure | the row is `blocked` with reason `not-reproducible` | the check/test the row records in a structured field failed again (confirmed 2026-12-19, round 4) | core only |
| blocked → dropped | duplicate | the row is `blocked` with reason `duplicate` | the named original exists; the drop reason is `duplicate of T-N` (confirmed 2026-12-19, round 4) | core only |
| running → done | typed result: the finish needs an undecided question | the row is `running` | the core creates the follow-up carrying the context, with `needs` on the decision, and closes the original `done` with `finished_by` the follow-up; the original's brief must exist — it is the context handed over (confirmed 2026-12-13, Q1; verified precedent, T-1432→T-1794, T-1522→T-1790) | job proposes; core applies |
| running → done, and blocked with the reason `relaunch-cap` → done by the computed path (**judgment**, F5-J147) | worker's typed result, or computed | brief exists and validates ([§1.15](../05-glossary.md#115-brief)); or computed: every PR in `prs` merged into the integration branch, and at the cap the last one of the row too when it lost it ([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J186, F6-J194) and no land process | the brief validates against the schema; a fix row's done additionally requires the next run on develop green (a fix counts only then — the experiment's `ci-fix` trap); a fixer ends only after the PR head moved: the core stamps the daemon's attested head sha in the brief's `State` (T-2072; J82) | job proposes; core computes the merged case |
| queued/paused/blocked → dropped | user event | via the UI only. [MWE] `core task drop` ([flow 4 §2](flow-04-scheduling.md#2-waiting-filters), F4-J24); whether the driver may use it is [open question 2 of flow 4](flow-04-scheduling.md#open-questions) | event valid; always available (confirmed 2026-12-19, round 4), which F4-J24 narrows. [MWE] The core closes the row's open PRs (F6-J14). A row whose PR the core still opens is refused until that PR is there (F4-J44). It also takes a `running` row whose PR no review can judge (**judgment**, F6-J34), or whose PR somebody merged into another branch than the integration branch (F6-J186) | user only |
| queued/paused/blocked → dropped [MWE] | computed | the row's `rulings[]` or `ran_with[]` names a replaced ruling, or its goal was withdrawn | reason `ruling-replaced` or `goal-withdrawn`. The rule also catches a running row that would return to `queued` or become `blocked` (**judgment**, F2-J16, F2-J17, F11-J28; [flow 2 §7](flow-02-decisions.md#7-replacing-a-ruling)). Built for both (F2-J161, F11-J40) | core only |
| any non-terminal → dropped [MWE] | computed | a `fix_of` row whose PR was closed unmerged | reason `pr-closed`; a live attempt is cancelled (**judgment**, F6-J14) | core only |
| any non-terminal → dropped [MWE] | computed | a `fix_of` row whose owner becomes `blocked` with reason `redesign` | reason `redesign`; a live attempt is cancelled (**judgment**, F6-J195) | core only |
| any non-terminal → done with `finished_by` [MWE] | computed | a `fix_of` row with no live attempt, and another row writes the branch of its PR next: a later round, or the owner of the PR | — (**judgment**, F6-J161) | core only |
| any non-terminal → done [MWE] | computed | a `fix_of` row whose PR merged | a row at rest waits until the integration branch is green after the merge; a row that would launch again closes at once; a live attempt is cancelled first (**judgment**, F6-J165) | core only |
| any → done with `finished_by`, or → dropped [MWE] | the row still has an open PR | — | the core closes that PR in the same transaction's intent ([flow 6 §7](flow-06-landing.md#7-done-semantics); **judgment**, F6-J14) | core only |
| queued/paused/blocked → done [MWE] | computed, once after a restore | a PR of the row's branch merged after the dump | the core links the PR; the brief only has to exist, and the core writes a restore brief for a task that has none ([flow 8 §9](flow-08-recovery.md#9-backup-and-restore-mwe); **judgment**, F8-J14, F8-J15) | core only |
| done/dropped → archived | archive step | automatic, same tick | the terminal state exists; a `done` row's brief exists (validating, or the handed-over brief of a `finished_by` close); a `dropped` row archives without a brief (verified: `board-set` refused only `done` with no brief, T-3029); the row moves off the active board; build output is scheduled for cleanup ([§6](#6-archive)) | core only |

The two transitions the 2026-12-13 draft flagged are now answered. **`parked`
is gone** (confirmed 2026-12-19, round 4): a task whose finish needs a held
decision yields a follow-up task carrying the context (confirmed 2026-12-13, Q1)
and the original closes `done` with `finished_by`; a user hold is `paused` with a
reason. **Out of `blocked`**: every `blocked` row has a typed exit (relaunch cap →
investigator; not reproducible → reopens on the next failure; duplicate →
dropped; redesign → the decision's answer, or `queued` when the decision closes
with no option), user drop
stays available, and a `stale-blocked` alert catches a row whose exit never fires
(confirmed 2026-12-19, round 4; supersedes the 2026-12-13 Q3 "drop-only"). The
evidence — 123 ever-blocked rows, 33 zombies at HEAD, no script ever unblocking
one — is in [§1.1](../05-glossary.md#11-taskstate).

A `waiting-on-pr` row (below) is in state `running`: it holds no slot or
reservation, and it is neither dead nor launchable (verified, `work/README.md`
step 4b).

## 3. Detection rules

Every rule is computed every tick, never stated in a row. Each names its knobs and
the transition it triggers.

| rule | predicate | knobs | triggers |
|---|---|---|---|
| `dead` | a `running` row whose **current attempt ended dead by a structured death signal** (the current attempt of the task's current job, `task.current_job`, since after `unstick` a task has several jobs; [flow 5 §1.1](flow-05-jobs-and-runtimes.md#11-job-and-job-kinds), **judgment**, J101): a `death.classified` event with a cause from the closed set ([flow 5 §7](flow-05-jobs-and-runtimes.md#7-deaths)) — a daemon `Death`, a host loss, a core kill, a hung-run kill or a refused result (**judgment**, J99) | none. *History:* the experiment's five-evidence liveness test used LIVE_STAMP_H (6 h) and BRIEF_COMMIT_MIN (60 min; later BRIEF_UPDATE_MIN) (verified, `find-dead.sh:7,9`, T-901), because the orchestrator could not see its workers; the core sees every attempt through the daemon stream, so stamp and brief age are not death inputs. A stale brief stays an alert (`stale-running`) | running → queued (fresh relaunch) while relaunches < RELAUNCH_MAX (verified + confirmed, D-150); running → blocked + classification at the third counted death |
| `stale-running` | a `running` row whose brief `Updated` is older than STALE_BRIEF_H (3 h) | STALE_BRIEF_H (verified, `health.sh:71`, T-259) | an **alert, never a relaunch ground** (confirmed 2026-12-13, Q2) — this reverses the experiment, where it was a FAIL leading to a relaunch (`health.sh:707`). Only `dead` relaunches |
| `stale-blocked` | a `blocked` row whose typed exit has not fired within STALE_BLOCKED_H; not a `redesign` row while its decision is `raised`, `open` or `held` (J23, F2-J1) | STALE_BLOCKED_H per reason: `relaunch-cap` 24 h, `not-reproducible` 14 d, `redesign` exempt while its decision is undecided (confirmed 2026-12-19, gap closing batch 7; supersedes J16's 72 h) | a UI alert, so no `blocked` row becomes a zombie (confirmed 2026-12-19, round 4: 33 zombies at HEAD) |
| `waiting-on-pr` | a `running` row whose `prs` column holds **any** PR (**judgment**, J94: the experiment's step 4b named armed, queued or merged PRs; a red or conflicting PR is now handed to a `fix_of` row, so its owner row waits too) | — | the row stays `running` and holds no reservation ([§1.3](../05-glossary.md#13-host_tags)); **not dead, not launchable** — the row waits; the PR's state is read from GitHub, never from the row's prose (verified, `work/README.md` step 4b). A late-red row is not held: its link is `late_red_of`, not `prs` |
| `checkpointed` | the core counts turns/tokens from the runtime stream ([§1.11](../05-glossary.md#111-turn_budget)), never worker-self-counted: at TURN_BUDGET (75) it issues the checkpoint directive; the job ends with the typed result `outcome: checkpoint` (no text marker; **judgment**, F5-J21) | TURN_BUDGET (verified + confirmed, D-180), TURN_CEILING (150; verified, `work/README.md:266`), TOKEN_BUDGET per kind; engine-side counting is confirmed 2026-12-19 (defaults review; J7) | the checkpoint result is a **planned death**: fresh relaunch from the brief, **not counted against RELAUNCH_MAX**. Past TURN_CEILING or the token budget, the lander finishes the landing; no job is ever resumed, except the one bounded result resume ([§5](#5-relaunch-not-resume)). A job that a ceiling ends dies `budget-exceeded` and is relaunched fresh (that death counts); a valid `finish` past the budget stands (**judgment**, F5-J104). A runtime that cannot count turns uniformly is budgeted on tokens only, and the directive rides the token budget ([§1.11](../05-glossary.md#111-turn_budget) fallback) |
| `red` (PR) | the newest completed run of a required check on the PR's head is red, and **no live attempt holds the PR**. [MWE] The check `review` is read from the core's own verdict on that head, never from the status on GitHub: `block` is red, and a `review` status that somebody else posted is neither red nor green ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe); **judgment**, F6-J16). No live attempt means: no attempt of the owner task's job or of a `fix_of` row on that PR is `assigned`, `accepted` or `running` (confirmed 2026-12-20, decision E; [flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red)) | — (history: the experiment's attended test used time windows, UNATTENDED_BRIEF_MIN 60 min and UNATTENDED_STAMP_MIN 90 min, verified `lib-attended.sh`, `ATT_LAUNCH_MIN` 90; decision E replaces them, and the knobs are dropped) | [MWE] a P0 fixer row (`fix_of`) the same tick ([§1.5](../05-glossary.md#15-priority)), unless a non-terminal `fix_of` row for that PR head exists (J79); the fixer ladder below. [S] no fixer: an alert, and the driver's logged `unstick` — a new worker job on the PR branch, attempt reason `unstick`, not counted; the row stays `running` (J80, J98) |
| `red` (develop) | the integration branch's push run is red and no row is linked to its run id (a structured link, per Q2; which field carries it is open) | — | a P0 `red develop` fixer row at once, no waiting for the hourly dispatch |
| `red` (late) | a merged PR whose non-required check (mutants, CodeQL) failed after the merge | — | a P1 row linked to the merged PR through a separate field, `late_red_of` — not `prs`, so `waiting-on-pr` does not hold it (confirmed 2026-12-19 (defaults review), J25). The link stops the sweep proposing it twice; the experiment used a `late red #<pr>` text marker, which the core does not scan. If the PR belongs to a closed goal, the one row created is the goal's `regression_of` fix row, carrying `late_red_of` too; no second row is made while a non-terminal row holds either link (**judgment**, J68) |
| `conflict` | the PR's merge state with the integration branch is `conflict` | — | [MWE] a fixer round: a `fix_of` row (a conflict counts as a round). **[v1]** first the lander re-lands a conflict PR it landed itself, unattended, **one try per head**, and only then a fixer round (confirmed 2026-12-20, decision F). A conflict after a guard wait is landing order, not a fix round. [S] the driver's `unstick` (J80) |
| `closed` (PR) | a PR in `prs` closed unmerged by an actor other than the core | — | `task.pr_unlinked` and a fresh requeue that opens a new PR; not counted (decision B; **judgment**, J80) |

The experiment's `find-dead.sh` printed relaunch prompts for the orchestrator to
send; the core *is* the sender — the detection is the same predicate, the relaunch
is an `action`, not a `do:`.

## 4. The fixer round ladder

When a landing or a task goes red, the factory reacts before anything else (P0,
[§1.5](../05-glossary.md#15-priority)):

1. **The round.** A fresh fixer (standard tier, [§1.10](../05-glossary.md#110-model_tier)) — a separate P0 row with
   `fix_of` naming the task and PR (confirmed 2026-12-20, decision A) — is created for the red/conflict/
   queue-failed/merge-failed PR — fresh per round, the old worker stopped first
   (traps `fresh-fixer`: resumed agents drop directives). The fixer's prompt names
   the brief's handoff section, the PR, the failing run and every later directive.
   What the run reads, what it may change and how it ends is in
   [flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload).
   A new round closes the earlier fixer row `done` with `finished_by` the new one, and
   one row at a time writes the branch ([flow 6 §7](flow-06-landing.md#7-done-semantics),
   **judgment**, F6-J161).
   **Built** [MWE]: the core starts a round by itself for a `block`, a failed required check, a
   conflict, and a head that the merge queue took out again after an arm, in the pass that records it. A head gets one round, and a pull request at most 3
   (`FIX_ROUNDS_MAX`) before an investigator looks into it (item 3). When a round starts, and which reds get none, is
   in [flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red) (**judgment**, F6-J170 to F6-J183).
2. **Counting** (confirmed 2026-12-19 (defaults review), J11). The core counts the
   fixer rows it created for the PR (`fix_of`, J79) — per PR, across all of
   that PR's heads, not per head — from its own store; a dispatched
   investigator restarts the count. It never scans the brief (Q2's "no
   string-scanning anywhere", confirmed 2026-12-13). The experiment counted
   distinct `fix round` headings in the brief — a workaround for prose briefs,
   which once counted one round's three headings as three (T-2278). A row that ended before
   its first run is no round (**judgment**, F6-J175). An investigator that had a run restarts the
   count, also when it ended without a verdict (**judgment**, F6-J191).
3. **The cap: an investigator, not the user.** After **3 fix rounds** since the last
   investigation, a fresh investigator (complex tier) goes first, as a `fix_of` row
   that may push to the PR's branch (**judgment**, J79): it reads every
   earlier round's brief and failing run, finds the root cause, writes the unblock
   plan in its brief (built: in its judgment, named by `fix_of.plan`, F6-J190), then fixes or hands
   a precise fix to the next fixer. The count
   restarts after it. **No round limit asks the user** (user, 2026-11-19): only a
   decision goes under "Blocked on you". (The experiment's
   earlier two-round limit — "set blocked and ask" — was replaced by this ladder;
   the archive's T-499/T-506/T-507 rows show the old rule in action.)
   **No hard stop at the end of the ladder** (confirmed 2026-12-13, Q4): the ladder
   keeps cycling; when the agents cannot figure it out, the work is escalated out
   of implementation to a **redesign decision** (flow 2) — a soft stop the loop
   routes around (principle 5), never a hard stop. The row blocked is **the task
   row whose `prs` holds the PR** (confirmed 2026-12-20, J67; the fixer rows are not the
   ones blocked, and no new fixer row is created for that PR while its task row waits):
   it goes `blocked` with reason `redesign` and `needs` on the decision until the
   decision is in force; then the answer's rows are created and the
   original closes `done` with `finished_by` (J23). A task-caused relaunch cap
   ([§5](#5-relaunch-not-resume)) takes the same shape (J67). **The trigger** (confirmed 2026-12-19, gap closing batch 3, G14): the
   investigator's typed result carries a verdict, `plan` or `needs-redesign`;
   `needs-redesign` escalates to the redesign decision at once. Otherwise the
   row escalates after **2 investigator cycles on it with no merge** (about 8
   jobs) — a backstop against endless complex-tier spending, never a hard stop.
   The judgment stays with the agent; the core only reads the verdict. The second cycle ends when its
   investigator, and the one fix round that it hands its plan to, left the PR red (**judgment**, F6-J192).
   **Built** [MWE]: the investigator, its plan and the end of the second cycle
   ([flow 5 §5.3](flow-05-jobs-and-runtimes.md#53-investigator-payload-mwe),
   [flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red)), and the redesign decision with what follows from its
   answer ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)). The fix rows of the task are dropped with the
   reason `redesign` as the decision is raised.
4. **Re-arm and re-land limits.** A queue-removed PR whose head is green is re-armed;
   a head is re-landed at most once (one try per head); re-arming stops after **2
   identical queue removals** of one head (T-2870 — fix-unattended once re-armed a
   PR about ten times while the real failure sat in the merge-group run). What a removal is, and what a
   person's removal does, is in [flow 6 §5](flow-06-landing.md#5-arming-and-the-merge-queue) (F6-J180, F6-J181).
5. **What "done" means for a fix.** The fix counts only once the next run on develop
   is green (dispatch-only or scheduled workflows: start one yourself); the fixer
   ends only after the PR head is the commit it meant to push, attested by the
   daemon's read of the remote head and stamped by the core in the brief's
   `State` (J82); `done` requires a validating brief in the store.
6. **Capacity interaction.** Fixer rows are P0 and pre-empt everything. They are
   exempt from back-pressure (open PRs at or over OPEN_PR_BACKPRESSURE (25) — one
   name for the experiment's `OPEN_PR_BACKPRESSURE`/`BP_OPEN_PRS` — lander exits
   and queue drops hold *launches* — fixers exempt, [§1.3](../05-glossary.md#13-host_tags)), from the desktop ramp,
   from the file-overlap hold and the area cap ([§1.4](../05-glossary.md#14-footprint)), and from usage pacing
   ([§1.14](../05-glossary.md#114-usage_state)) (verified, `fill-to-cap.py:88,98,112-114,163` and `:100-103`); only P0 may use
   the usage reserve (confirmed 2026-12-19, G5). Fixers are **not** exempt from
   host reservation: they sort first but wait for a reservation like any row,
   because the 12-17 overload wave was a fixer loop (confirmed 2026-12-19 (defaults review), J56; [§1.3](../05-glossary.md#13-host_tags)). A row launches only if
   no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue ([§1.6](../05-glossary.md#16-knobs)). Under
   its pool's usage `stop` ([§1.14](../05-glossary.md#114-usage_state): one pool per runtime), no new job launches on that
   pool, but every started task carries to the end,
   **including fix rounds, relaunches and closers** ([§1.14](../05-glossary.md#114-usage_state)); ticks only reconcile,
   merge and close. A brand-new P0 fixer row created under its pool's `stop` is created
   and queued, and launched on the window reset (confirmed 2026-12-13, Q5); the
   reset time is read from the limit error ([§1.14](../05-glossary.md#114-usage_state)).

## 5. Relaunch-not-resume

- A dead `running` row is relaunched **fresh from the brief**: the brief ([§1.15](../05-glossary.md#115-brief)) is
  re-rendered into a fresh job; nothing of the old job's context carries over. The
  relaunch prompt carries the brief, the worktree, the original model/tier, and the
  cause — the experiment's `find-dead.sh` prompt, now printed by the core as an
  `action` (verified, `find-dead.sh:15-16,60-63`). **The cause comes from
  structured daemon and runtime signals, never from scanning a log** (Q2,
  confirmed 2026-12-13): `find-dead.sh` set `network` when a recent log held a
  connection failure; the core does not. Attested causes: `usage` (a limit error
  in the runtime stream), `host-lost` (no heartbeat past HOST_LOST_MIN),
  `runtime-dropped` (the daemon's probe or an OpenCode session error), `network`
  (a structured transport error from the runtime or the daemon's own
  connectivity check), `core-restart` (the MWE killed the job on re-register);
  `invalid-result` (no valid typed result, below); anything else is `unknown`
  (the signal set is **judgment**, J78). A daemon `Reject` before the runtime
  starts is not a death: the job is placed again and an alert is raised
  (**judgment**, J81).
- **RELAUNCH_MAX (2).** Each relaunch stamps `relaunched <UTC>`. A checkpointed
  planned death is not counted, and neither is an attested infrastructure death
  (below). **A death of unknown cause counts** (confirmed 2026-12-19,
  walking-skeleton design points); until the skeleton captures the usage-stop
  shape (G33), an unrecognised exit is first checked against the usage feed and
  counts only if the feed shows no limit (confirmed, same points). **At the cap**
  — the third counted death, after 2 relaunches (verified, `find-dead.sh`;
  confirmed 2026-12-19) — the row goes
  `blocked` with reason `relaunch-cap` and an **investigator job classifies the
  deaths**: deaths it finds were infrastructure (network, host, runtime, usage
  limit) are removed from the count and the row requeues with backoff;
  task-caused deaths escalate to a **redesign decision** — the row goes
  `blocked` with reason `redesign` and `needs` on it, and when the decision is
  in force the follow-up rows of the ruling are created, carrying
  the context, and the original closes `done` with `finished_by` (verified
  precedent, T-1432→T-1794, T-1522→T-1790; one shape with the fixer ladder,
  confirmed 2026-12-20, J67). The experiment
  never classified its deaths (104 relaunches unclassified, validation §F), and
  most of its downtime was infrastructure (usage exhaustion, no restart after
  reset; validation §A.2).
- **Why resuming is forbidden.** Resuming carries the whole context over: the
  experiment's checkpointed workers, resumed with SendMessage, reached 480k and 640k
  tokens (T-757, T-860), and the worker's own turn count is unmeant — the 75-turn
  nudge fired at turn 262 and 165 because the worker counted itself with no meter
  (traps `resumed-checkpoint`; lessons §5.2). Turn cost grows 0.03 → 0.22 USD after
  turn 200. Past TURN_CEILING or the token budget, the lander finishes the
  landing; no job is ever resumed ([§1.11](../05-glossary.md#111-turn_budget)), except the bounded result resume below. The core
  has no code path that resumes a job; the refusal is structural (refusal 9 below),
  with one bounded exception for a missing result (next item).
- **A run that ends without a valid typed result** (confirmed 2026-12-19, gap
  closing batch 2, G7; the user's refinement: repairing a result in the same
  live run is not resuming a long session). Inside the run, `claude -p
  --json-schema` retries on its own and OpenCode's `submit_result` returns the
  validation errors, so the agent resubmits. If the run still ends without a
  valid result and its session is under RESULT_RESUME_MAX_TOKENS, the daemon
  resumes it **once** with only "submit your result: <errors>" and a 3-turn cap.
  Otherwise, or if that fails, it is a death with cause `invalid-result` that
  counts toward RELAUNCH_MAX, and the relaunch is fresh with the errors as a
  hint ([§1.11](../05-glossary.md#111-turn_budget)). The PR and the brief survive either way: a row whose `prs` all
  merged still closes `done` through the computed path. Confirmed 2026-12-19 (defaults review; J58): the
  knob's default (100k tokens); the hint as a structured `last_failure {kind,
  schema_errors}` in the relaunch brief; the raw tail of the run (up to 64 KB)
  kept as an event attachment for the investigator, which may classify a
  runtime parse failure as infrastructure at the cap (as `runtime-dropped`,
  **judgment**, J81).
- **Infrastructure deaths** — a usage limit, a host lost (silent for
  HOST_LOST_MIN, 10 min), the local runtime dropped, or a network failure, each
  attested by a structured signal (confirmed 2026-12-19, walking-skeleton design
  points) — do not count and requeue with the backoff for their cause, on every
  such requeue (confirmed 2026-12-19, batch 2, G12, G17, G18;
  [§1.1](../05-glossary.md#11-taskstate)). The MWE's kill-and-relaunch of running jobs after a core
  restart is an infrastructure death too and is not counted (**judgment**, J78). On a local-runtime drop the daemon first pushes the work in progress to
  the job's PR branch and records its sha in the brief.
- The experiment's `find-dead` printed "a row already relaunched twice gets `set
  blocked` instead" and never set it automatically; the core applies the cap
  transition itself and routes it through the classification above, so the user
  sees a redesign decision only for task-caused deaths, never a bare blocked row.

## 6. Archive

- `done`/`dropped` rows leave the active board **in the same tick** ([§1.1](../05-glossary.md#11-taskstate)): the
  archive step moves the row to the archive store. The experiment's `archive-split.py`
  refused when its anchors were missing; the core's equivalent refusal is: no archive
  move without the terminal state, and for `done` its brief; a `dropped` row
  archives without a brief (verified: `archive-split.py` anchors; `board-set`
  refused only `done` with no brief, T-3029).
- **What is kept:** the append-only event log — every write an event (who, what,
  sha), the audit trail ([§1.16](../03-context.md#dissolved-artifacts)); the brief, which stays in the core store and is cited by the
  archived row (in the experiment, board rows cited `work/briefs/...` paths in git and
  `board-set` refused `done` with no brief on disk, T-3029); the archived row itself as look-up
  material.
- **What leaves the active board:** the row, and its build output the same tick it
  becomes `done` or `dropped` — never at `blocked`, since a blocked row can reopen
  (verified: the experiment's T-1021 rule, `task-cleanup-paths` prints literal
  paths, `live: no` gates the delete; `sandbox-reap.sh` deletes the folders of
  done and dropped rows, T-3007); merged tasks' worktrees are
  reaped at tick end — never a running or queued row's dir, a dir in use, or a
  lander request ([§1.3](../05-glossary.md#13-host_tags) capacity counts these).

## 7. The UI view of this flow

Everything rendered from state, never hand-edited; every user action is an event
with a UTC stamp, effective next tick ([§1.6](../05-glossary.md#16-knobs), [§1.16](../03-context.md#dissolved-artifacts)). The per-state view
below is confirmed 2026-12-19 (defaults review; J12); the render-from-state rule is
confirmed (2026-12-13).

| state | the user sees | the user can do |
|---|---|---|
| `queued` | its position in the computed `launch_queue` and the binding constraint — a dependency or decision it waits on shows here as the binding fact, not as `blocked`; the report line "N running, M eligible, K created; binding: <constraint>" ([§1.3](../05-glossary.md#13-host_tags)) | drop; change priority; add deps/needs; pause (free-text reason required, optional wait condition; J22). A row in a focused-away area shows `focus` as its binding reason (J18) |
| `running` | the current attempt's state and its host, time since the last runtime event, brief `Updated` (a stale brief shows as an alert), budget counters (turns/tokens vs TURN_BUDGET), relaunch count n of 2, fix-round count, the PRs in `prs`; a `waiting-on-pr` row shows here, `running` with no slot held | nothing on the row itself — a running row is not paused by user event; started work carries to the end ([§1.14](../05-glossary.md#114-usage_state)). Read the brief and the PR |
| `paused` | the pause reason and its wait condition (which dep, decision or PR) | drop; resume (J22); or wait for the computed release |
| `blocked` | the typed reason and its exit (relaunch cap with the investigator's classification and backoff; not reproducible with the check/test that reopens it; duplicate with the original's id; redesign with its decision), how long it has been blocked, a `stale-blocked` alert past STALE_BLOCKED_H, and the relaunch/fix history; for a `redesign` row (a task-caused cap or a fixer-ladder escalation), a link to the redesign decision it `needs` (J67) | drop (always available; no user-ordered relaunch) |
| `done`/`dropped` | gone from the board the same tick; in the archive and the event log | read the archive; nothing to do |

The knobs panel shows every knob's current value and its effect on state ([§1.6](../05-glossary.md#16-knobs)
requirement). The `idle_reason` belongs to the pass, and is one of the four facts of [§1.2](../05-glossary.md#12-launch_queue); what
holds one row is its **binding** ([flow 4 §1](flow-04-scheduling.md#1-objects)).
The core computes both on every pass, so neither can go stale. The same idle
reason for IDLE_REASON_STALE_H (2 h), with no live attempt for as long, raises the alert
`idle` (its conditions are in [flow 4 §6](flow-04-scheduling.md#6-the-pass-the-fill-mandate-and-dry-queues)).
"Blocked on you" lists the `open` decisions, plus the defaults
that the decay guard flagged ([flow 2 §9](flow-02-decisions.md#9-blocked-on-you-two-views)).
A blocked *task* is on the board with its reason, not in the decision list.

**Unassigned** (confirmed 2026-12-19, round 4): after the import's migration
rules ([§1.18](../05-glossary.md#118-milestone)), every task no rule assigned is listed here; the user
clears it in bulk by assigning each task a goal (which gives the milestone) or
marking it maintenance (the goal requirement **judgment**, J76); none launches
until cleared.

## 8. Refusals that make it deterministic

The fill-to-cap pattern generalized: every wrong turn is a refusal that names its
binding fact, and where a wrong turn has no code path at all, that is said.
Labels (J13): a refusal that cites a trap, T-id, dated incident or user rule is
**verified** or **confirmed** by that citation; one that only follows from a
glossary definition was **judgment** (reversible default) and is now confirmed
2026-12-19 (defaults review; J13).

1. **A second launch of one row** — refused; a row is launched once, a relaunch is
   a distinct stamped transition (verified, the experiment's `launch.sh`).
2. **A launch of a row not on the computed `launch_queue`** (deps open, a need
   not in force, a milestone not reached, in backoff, [v1] focused away or unassigned at import) — refused; the eligibility
   predicate is the only gate (confirmed 2026-12-19, defaults review, J13, follows from [§1.2](../05-glossary.md#12-launch_queue)).
3. **A launch while a STOP applies to the row** — refused. The launch predicate is
   the one wording used everywhere: no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue (confirmed: 2026-12-13 "blocks launching only"; scoped STOP 2026-12-19, round 3; a hard one holds fixers 2026-12-25, F4-J86). And a STOP with no end is invalid at write
   time ([§1.6](../05-glossary.md#16-knobs)) — the stale "wind down" STOP that blocked a tick for two days cannot
   exist (verified, that incident).
4. **A launch past a measured limit** — refused, naming the binding constraint with
   its number ([§1.3](../05-glossary.md#13-host_tags)); **a self-made cap has no code path** — `idle_reason` can only
   hold a STOP, a pool's usage stop line, a measured limit, or a named shortage ([§1.2](../05-glossary.md#12-launch_queue);
   verified, the 2026-10-26/27 idle night).
5. **Merge-queue depth as a throttle** — no code path; fixed in code ([§1.6](../05-glossary.md#16-knobs)
   fill-to-cap; verified, the 2026-10-31 rule that drained slots overnight is gone).
6. **A priority outside P0–P3** — refused ([§1.5](../05-glossary.md#15-priority); verified, the board's stray P4s).
7. *(Superseded 2026-12-19.)* The fixed slot-class set is gone ([§1.3](../05-glossary.md#13-host_tags), host tags).
   A row whose required tags or reservation no registered host could ever fit
   is not refused: it raises an alert (confirmed 2026-12-19 (defaults review), J56).
8. **A dep or need naming an unknown id; a dep cycle** — refused at creation; a
   cycle makes every member ineligible and is reported with its members ([§1.9](../05-glossary.md#19-deps);
   judgment).
9. **Resuming a job** — no code path: dead and checkpointed deaths are fresh
   relaunches from the brief; past TURN_CEILING or the token budget, the lander
   finishes the landing ([§1.11](../05-glossary.md#111-turn_budget)). **Narrowed 2026-12-19** (confirmed, gap closing
   batch 2, G7): the only resume is the daemon's one bounded resume of a run
   that ended without a valid result, under RESULT_RESUME_MAX_TOKENS, with only
   the result errors and a 3-turn cap ([§5](#5-relaunch-not-resume)); every other resume is refused. SendMessage-style resumes are a runtime concern the adapter
   does not expose ([§2 flow 5 note](../decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)) (verified, traps `resumed-checkpoint`, T-757/T-860).
10. **Counting a checkpointed planned death against RELAUNCH_MAX** — refused
    ([§1.11](../05-glossary.md#111-turn_budget); confirmed 2026-12-19, defaults review, J13).
11. **A worker's self-counted turn number as budget truth** — refused; the core
    counts from the runtime stream only ([§1.11](../05-glossary.md#111-turn_budget); verified, the nudge at turns 262 and
    165, traps `resumed-checkpoint`).
12. **A decision logged without `carried_by`** — refused ([§1.12](../05-glossary.md#112-carried_by); confirmed 2026-12-19, defaults review, J13); a
    decision-driven row created as `running`, or launched on its own — refused
    ([§1.5](../05-glossary.md#15-priority); verified, traps `decision-rows`).
13. *(Removed 2026-12-19, round 5.)* A new row in a focused-away area is accepted
    and waits as `queued`; `focus` is an eligibility filter only ([§1.6](../05-glossary.md#16-knobs);
    confirmed 2026-12-19 (defaults review), J18). The experiment's order 13 refused such rows.
14. **`done` without a validating brief in the store** — refused ([§1.15](../05-glossary.md#115-brief); verified,
    T-3029); a `finished_by` close needs the original's brief to exist, and a
    `dropped` row needs none; **a fix marked done before the next develop run is green** — refused
    (verified, the `ci-fix` trap); **a fixer ending before the PR head moved** —
    refused (verified, T-2072).
15. **Accepting a flake without a root-cause row** — refused; a rerun only gathers
    evidence, and the platform-outage exception requires shown evidence
    (verified, lessons-learned §11.2).
16. **Re-arming a head after 2 identical queue removals; re-landing a head twice**
    — refused (verified, T-2870, T-2134).
17. **Asking the user at a fix-round cap** — refused (confirmed, user 2026-11-19):
    the investigator goes first; only decisions the user owns reach "Blocked on you".
18. **A job writing state** — refused; a typed result proposes, the core applies
    after its checks ([§1.1](../05-glossary.md#11-taskstate)). **Hand-editing state** — impossible: there is no file
    to edit ([§1.16](../03-context.md#dissolved-artifacts)) (confirmed, principles 2026-12-13).
19. **Ending a pass with a candidate that no gate holds** — a core defect, alert
    `fill-violation` ([flow 4 §6](flow-04-scheduling.md#6-the-pass-the-fill-mandate-and-dry-queues));
    the fill mandate ([§1.2](../05-glossary.md#12-launch_queue)) and generators ([§1.17](../05-glossary.md#117-generator)) are the only answers
    (confirmed 2026-12-13; verified, the 10-26/27 idle night).
20. *(Removed 2026-12-19, round 4.)* There is no `user` class ([§1.3](../05-glossary.md#13-host_tags); J8), so
    there is nothing to refuse; "the user wants this host" is a scoped STOP.
21. *(Revised 2026-12-19, rounds 7 and 9.)* **A row that declares a milestone
    without a goal** — refused (confirmed 2026-12-19 (defaults review), J32; widened from
    generator rows to every row by round 9, since non-maintenance work must link
    a goal). A generated row
    links the goal it concerns (and takes its milestone) or no goal, as maintenance
    (confirmed 2026-12-19, round 7; [§1.2](../05-glossary.md#12-launch_queue), [§1.17](../05-glossary.md#117-generator),
    [§1.19](../05-glossary.md#119-goal)). This replaces the 2026-12-19 rounds 2/4 refusal of a generator
    row with no milestone. A follow-up row is not refused: it inherits its
    parent's goal and milestone (confirmed 2026-12-19 (defaults review), J10).
22. **String-scanning a free-text field for PR linkage or any other rule input** —
    no code path; PR linkage is the structured `prs` column (confirmed 2026-12-13,
    Q2).
23. **A relaunch past RELAUNCH_MAX without the investigator's classification** —
    refused. An attested infrastructure death never enters the count (confirmed
    2026-12-19, walking-skeleton design points); a counted death — unknown or
    task-caused — leaves the count only through the classification's typed
    result (confirmed 2026-12-19). The skeleton's driver `unstick` is not a
    relaunch: it creates a new job, an operator act logged against the
    handover (**judgment**, J98). In the MWE it needs an open surgery (F8-J10).
24. **Relaunching on a stale brief alone** — refused; a stale brief is an alert
    (confirmed 2026-12-13, Q2).
25. **A `blocked` row without a `blocked_reason` from the closed set**
    (`relaunch-cap`, `not-reproducible`, `duplicate`, `redesign`) — refused; a dependency or
    decision wait proposed as `blocked` is refused too: it is a computed wait
    (confirmed 2026-12-19, round 4).
26. **Launching a task on the import's unassigned list** — refused until the user
    assigns it a goal or marks it maintenance (confirmed 2026-12-19, round 4;
    the goal requirement **judgment**, J76; [§1.18](../05-glossary.md#118-milestone)).
27. **A user pause without a free-text reason** — refused (confirmed 2026-12-19 (defaults review), J22).
28. **A row linking an unknown goal, or a goal that is not `open`; a row
    declaring a milestone different from its goal's** — refused (confirmed 2026-12-19 (defaults review), J32; the derivation itself is confirmed 2026-12-19, round 7, [§1.19](../05-glossary.md#119-goal)). A
    regression fix row names a `closed` goal through `regression_of`, not
    `goal`, and is not refused (judgment, J42).

An over-long brief is **not** a refusal: BRIEF_MAX_LINES (40) raises a warning
([§1.15](../05-glossary.md#115-brief); confirmed 2026-12-19, defaults review, J13 — the experiment never enforced a cap).
One technical exception (**judgment**, F5-J92; the user may change it): an update that makes the brief longer than
256,000 bytes is refused, and the run reads why. No daemon could read the prompt of a brief without
a limit. A result is never refused for it, and what the next run goes on from is kept
([flow 5 §6](flow-05-jobs-and-runtimes.md#6-the-brief-api)).

## Questions

The answered questions (Q1–Q5) and what stays open are recorded in
[07-open-questions.md — Flow 1 questions](../07-open-questions.md#flow-1-questions--answered-and-what-stays-open);
the open items are in its [Known gaps](../07-open-questions.md#known-gaps) and
[Judgment register](../07-open-questions.md#judgment-register).
