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
from reservation (J56). Not final: awaits the user's review. Consistent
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

**Row sources.** Rows enter through the ordered ladder of [§1.2](../05-glossary.md#12-launch_queue) (its mechanics are
flow 4's); flow 1 fixes what each source produces and what every row must carry.

| ladder | source | row produced | priority at creation ([§1.5](../05-glossary.md#15-priority)) |
|---|---|---|---|
| 1 | alerts, red PRs, flakes | red-develop fixer, red/conflict/queue-failed PR fixer, auto-fixer; a flake gets a root-cause row (a rerun only gathers evidence; a *shown* platform outage gets a plain rerun and the evidence, no row) | **P0** for red-develop, red-PR fixers and auto-fixers (verified as precedence, [§1.5](../05-glossary.md#15-priority); J2); the flake root-cause row takes the priority of the work it unblocks |
| 2 | queued rows whose wait ended | no new row: an existing `queued` row becomes eligible when its deps reach `done`, its needed decisions are `answered` or `defaulted`, or its backoff ends; a `paused` row whose wait condition ended returns to `queued` ([§2](#2-the-state-machine)) | unchanged |
| 3 | planner generator ([§1.17](../05-glossary.md#117-generator)) | the planner decomposes the active milestone's goals ([§1.19](../05-glossary.md#119-goal), [§1.18](../05-glossary.md#118-milestone)) into rows, and may add rows to an open goal (**judgment**, J28); when a goal's exit check fails it re-plans that goal and proposes the missing rows (confirmed 2026-12-19, round 7b); every planner row **links a goal** and takes its milestone (confirmed 2026-12-19, round 7); spec drift is a computed check, not a planner pass ([§1.19](../05-glossary.md#119-goal); J34) | P2 for MWE/core work, per what it unblocks (**judgment**, J14) |
| 4 | quality work: other generators ([§1.17](../05-glossary.md#117-generator)) | quality review, security review, e2e-test growth: config-driven rows, emitted when the eligible set runs dry; each **links the goal it concerns, or no goal** (upkeep, filler band) (confirmed 2026-12-19, round 7; revises "must target a milestone"); a security-review finding is in the outranking set (confirmed 2026-12-19, round 8b) and sorts ahead of goal work despite its generator origin (**judgment**, J37) | **P3** unless the user raises them (**judgment**, J4/J14) |
| 5 | CI measurements | a measurement row (queue and CI timings; the experiment's step 6, "the daily quality review, queue and CI measurements"); whether it becomes a generator is flow 11's business | **P3** (**judgment**, J14) |
| event | decision answers ([§1.12](../05-glossary.md#112-carried_by)) | the rows the answer's `carried_by` names — created by the answer event, in the same tick | the priority of what they unblock; **never a launch of their own** ([§1.5](../05-glossary.md#15-priority), traps `decision-rows`: the experiment's failure was a decision row written `running` and spawned in the same step) |
| event | follow-ups in a job's typed result ([§1.17](../05-glossary.md#117-generator)) | one row per entry of the result's structured `follow_ups` field, created when the core applies the result, carrying the parent's id and context — a normal row source, not a generator and not a harvest of briefs (confirmed 2026-12-19, round 4) | the parent's priority and the parent's **goal and milestone** (**judgment**, reversible default; J10) |
| event | user feedback (flow 7) | free text ("feedback") → steward job → typed proposals → user confirms → rows; steering takes two forms, feedback and decisions, with no terminal chatting (confirmed 2026-12-13, Q3) — a user row is queued like any other | whatever the user sets |
| event | goals: user, planner, ingest ([§1.19](../05-glossary.md#119-goal)) | no row directly: a new goal (user via the UI; proposed by the planner or by an `ingest` job reading an input document — confirmed 2026-12-19, round 7) is decomposed by the planner into rows (ladder 3). Proposed goals follow the ingest flow, with no approval step: clear → goal; unclear → a research row, which may end in a decision under the normal reversibility rules; items paused by the user or waiting on held decisions are never proposed (confirmed 2026-12-19, rounds 7b and 8b; G22 resolved; checks **judgment**, J48) | per ladder 3 |
| event | regression of a closed goal ([§1.19](../05-glossary.md#119-goal)) | a fix row in the upkeep lane, linked to the goal for traceability (confirmed 2026-12-19, round 7b) through `regression_of`, not `goal`, so it has no milestone (**judgment**, J42); the goal stays closed unless the fix fails to restore the exit check | P0 when develop is red, otherwise P1 ("a P0/P1 fix task", confirmed round 7b; the split **judgment**, J42); in the outranking set as a regressed exit check |
| event | relaunch-cap escalation ([§1.1](../05-glossary.md#11-taskstate)) | a follow-up task carrying the context of a task-caused relaunch-cap escalation, alongside a redesign decision (confirmed 2026-12-19); the original closes `done` with `finished_by` | the original row's priority, goal and milestone (**judgment**, reversible default; J10) |
| event | held decision at finish (Q1) | a follow-up task carrying the context, with `needs` on the held decision (confirmed 2026-12-13); the original closes `done` with `finished_by` (verified precedent, T-1432→T-1794, T-1522→T-1790); this replaces the `parked` state | the original row's priority, goal and milestone (**judgment**, reversible default; J10) |

Ladder rows 1–5 are in the experiment's ladder order (verified,
`work/README.md:74-82`: alerts → rows whose wait ended → planner specs → quality
work → queue and CI measurements), minus its harvest step (the old step 3). The
`event` rows are not ladder steps: the core creates them when it applies the
event. The priority each source assigns is **judgment** (reversible default;
J14).

**Outranking set at creation** (confirmed 2026-12-19, round 8b; [§1.2](../05-glossary.md#12-launch_queue)).
The core sets a row's `outranks` reason when it is created, from structured
fields only (**judgment**, J35): `failing-signal` (red develop, a red or
conflicting PR, a flaky test, a regressed exit check, a failing health probe —
ladder 1 rows and regression fix rows), `security` (a security finding), or
`small` (a Dependabot patch or minor bump, read from the PR's semver metadata —
not a major bump — or a one-area row of a task class whose measured median run
time is under `small_task_min`). The `small` reason is re-computed when the
class's median changes. Any other row has no `outranks` reason and sorts by
priority with goal work.

**What a row must carry at creation** — the core validates every field and refuses
the row otherwise:

- `id` (unused across the active board and the archive), task text, name (IDs with
  names everywhere, user contract).
- `priority` ∈ {P0, P1, P2, P3} ([§1.5](../05-glossary.md#15-priority)). The core sets it from the source (table
  above); the user may change it through the UI — an event, effective next tick.
  P4 and any other value are refused.
- required host tags ([§1.3](../05-glossary.md#13-host_tags); confirmed 2026-12-19, replacing the fixed slot
  class). What the core refuses about a tag set (an unknown tag, an empty set) is
  open with [§1.3](../05-glossary.md#13-host_tags).
- `footprint` ([§1.4](../05-glossary.md#14-footprint)): declared files and area tag. Never inferred from task text.
  A row declaring no files holds nothing on file overlap (verified: the radius
  budget and UNKNOWN_RADIUS are off in the experiment since 2026-12-01).
- `prs` ([§1.1](../05-glossary.md#11-taskstate)): the structured PR column, empty at creation; the core fills it
  when a PR is linked (confirmed 2026-12-13, Q2).
- `goal` ([§1.19](../05-glossary.md#119-goal)): optional (confirmed 2026-12-19, round 7). Feature work
  links a goal; operations work (CI, flakes, red develop, fixers, Dependabot,
  factory upkeep) links none — the upkeep lane. The named goal must exist and be
  `open` (**judgment**, J32). A follow-up row inherits its parent's goal
  (judgment, J10).
- `milestone` ([§1.18](../05-glossary.md#118-milestone)): **derived from the goal** when the row links one
  (confirmed 2026-12-19, round 7); a row may not declare a milestone different
  from its goal's (**judgment**, J32). With no goal: declared (user or import
  rows; judgment, J32), or the row has **no milestone** — user, alert and
  decision sources, follow-ups of such rows, and upkeep. Until round 8b a
  no-milestone row was *immediate* and sorted first after P0; since round 8b it
  sorts first only if it is in the outranking set, and otherwise by priority in
  the nearest active milestone's band (confirmed 2026-12-19, round 8b; J36, J39
  — the immediate tier's fate is a question for the user). A generator row links a goal or is upkeep with no goal and
  no milestone, sorting in the filler band (confirmed 2026-12-19, round 7; J19,
  J33); a generator row declaring a milestone without a goal is refused
  (judgment, J32); a follow-up row inherits its parent's (judgment). At import, deterministic rules assign milestones and
  every remaining task lands on the UI's **unassigned** list, not launchable
  until the user assigns it (confirmed 2026-12-19, round 4; [§1.18](../05-glossary.md#118-milestone)).
- `deps` / `needs` ([§1.9](../05-glossary.md#19-deps)): every named id must exist; a cycle anywhere in the graph
  is a refusal — no row in a cycle is eligible, and the cycle is reported with its
  members.
- For decision-driven rows: the `carried_by` linkage of the answering decision
  ([§1.12](../05-glossary.md#112-carried_by)) — the row exists *because* the answer named it.

**Creation refusals** (each leaves the board unchanged and names the binding fact):
duplicate id; priority outside P0–P3; dep or need naming an unknown id; a
decision-driven row created as `running` or launched on its own; a `goal` naming
an unknown goal or one that is not `open`; a milestone different from the
linked goal's; a generator row declaring a milestone without a goal (each
**judgment**, J32, following from the round-7 rule, confirmed 2026-12-19). A
generator row with no goal and no milestone is **accepted** as upkeep (confirmed
2026-12-19, round 7; this replaces the earlier refusal of a generator row with
no milestone). A new row in a focused-away area is
**accepted** and waits as `queued` — `focus` is an eligibility filter only
([§1.6](../05-glossary.md#16-knobs); judgment, J18).

## 2. The state machine

[§1.1](../05-glossary.md#11-taskstate)'s transitions, drawn with the checks the core runs on apply. "Proposer" is who
may start the transition: a job's typed result only ever *proposes* — the core
applies it after its own checks, or refuses it ([§1.1](../05-glossary.md#11-taskstate) write owner). The core
initiates everything else.

| from → to | trigger | guard | checks the core runs on apply | proposer |
|---|---|---|---|---|
| queued → running | dispatch ([§1.2](../05-glossary.md#12-launch_queue)) | eligible (not in backoff, needs `answered` or `defaulted`, not focused away); no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt, and reconciling, merging and closing continue ([§1.6](../05-glossary.md#16-knobs); confirmed: 2026-12-13 "blocks launching only … fixers continue"; scoped STOP 2026-12-19, round 3); a host with the required tags admits ([§1.3](../05-glossary.md#13-host_tags)); usage admits ([§1.14](../05-glossary.md#114-usage_state)) | row is `queued` (a second launch of one row is refused); row is on the computed `launch_queue`; host tags match, the reservation fits, same-file overlap and the area cap admit ([§1.4](../05-glossary.md#14-footprint)), usage pace and reserve admit — every refusal names its binding constraint | core only |
| queued → paused | user event (pause) | via the UI, with a free-text reason and optionally a wait condition (**judgment**, reversible default, J22) | event valid; a pause without a reason is refused (refusal 27); reason and wait condition are structured fields. `focus` never pauses a row (J18) | user only |
| paused → queued | computed | its wait condition ended | re-read the world, never the row's prose: a dep reached `done`, a needed decision `answered` or `defaulted`, a PR in `prs` merged | core only |
| paused → queued | user event (`resume`) | via the UI (**judgment**, reversible default, J22) | event valid; the row is `paused` | user only |
| running → queued | relaunch | dead ([§1.1](../05-glossary.md#11-taskstate)) or checkpointed ([§1.11](../05-glossary.md#111-turn_budget)) | liveness predicate evaluated (below); relaunch count < RELAUNCH_MAX (2) unless the death was a planned `checkpoint:`; stamp `relaunched <UTC>`; the brief is re-rendered into a fresh job | core only |
| running → blocked | relaunch cap reached, a typed hold, or a redesign escalation | relaunch count = RELAUNCH_MAX; or a typed result proposing `not-reproducible` / `duplicate`; or the fixer ladder escalates ([§4](#4-the-fixer-round-ladder); reason `redesign`, J23) | the cap check (count = 2) → reason `relaunch-cap` and an **investigator job dispatched to classify the deaths** (confirmed 2026-12-19); every `blocked` carries a `blocked_reason` from the closed set with a defined exit, or is refused (confirmed 2026-12-19, round 4); a dependency or decision wait is never `blocked` — it is a computed wait ([§1.9](../05-glossary.md#19-deps)) | core (cap); job proposes the typed holds |
| blocked → queued | investigator typed result: `infrastructure` | the row is `blocked` with reason `relaunch-cap` | the classified deaths (network, host, usage limit) are removed from the relaunch count; requeue with the backoff for the cause (confirmed 2026-12-19; schedule by cause confirmed in gap closing batch 2, G12, [§1.1](../05-glossary.md#11-taskstate)) | investigator proposes; core applies |
| blocked → done | investigator typed result: `task` | the row is `blocked` with reason `relaunch-cap` | a redesign decision is drafted (flow 2) and a follow-up task carrying the context is created ([§1 creation table](#1-creation)) (confirmed 2026-12-19); the original closes `done` with `finished_by` the follow-up — its brief must exist (verified precedent: the experiment closed such originals "finished by T-x", e.g. T-1432→T-1794, T-1522→T-1790; G12 narrowed) | investigator proposes; core applies |
| blocked → done | the redesign decision `answered` or `defaulted` | the row is `blocked` with reason `redesign` | the answer's `carried_by` rows are created as follow-ups; the original closes `done` with `finished_by`, its brief must exist (J23) | core only |
| blocked → queued | the next failure | the row is `blocked` with reason `not-reproducible` | the check/test the row records in a structured field failed again (confirmed 2026-12-19, round 4) | core only |
| blocked → dropped | duplicate | the row is `blocked` with reason `duplicate` | the named original exists; the drop reason is `duplicate of T-N` (confirmed 2026-12-19, round 4) | core only |
| running → done | typed result: the finish needs a held decision | the row is `running` | the core creates the follow-up carrying the context, with `needs` on the decision, and closes the original `done` with `finished_by` the follow-up; the original's brief must exist — it is the context handed over (confirmed 2026-12-13, Q1; verified precedent, T-1432→T-1794, T-1522→T-1790) | job proposes; core applies |
| running → done | worker's typed result, or computed | brief exists and validates ([§1.15](../05-glossary.md#115-brief)); or computed: every PR in `prs` merged and no land process | the brief validates against the schema; a fix row's done additionally requires the next run on develop green (a fix counts only then — the experiment's `ci-fix` trap); a fixer ends only after the PR head moved and says the sha in its brief (T-2072) | job proposes; core computes the merged case |
| queued/paused/blocked → dropped | user event | via the UI only | event valid; always available (confirmed 2026-12-19, round 4) | user only |
| done/dropped → archived | archive step | automatic, same tick | the terminal state exists; a `done` row's brief exists (validating, or the handed-over brief of a `finished_by` close); a `dropped` row archives without a brief (verified: `board-set` refused only `done` with no brief, T-3029); the row moves off the active board; build output is scheduled for cleanup ([§6](#6-archive)) | core only |

The two transitions the 2026-12-13 draft flagged are now answered. **`parked`
is gone** (confirmed 2026-12-19, round 4): a task whose finish needs a held
decision yields a follow-up task carrying the context (confirmed 2026-12-13, Q1)
and the original closes `done` with `finished_by`; a user hold is `paused` with a
reason. **Out of `blocked`**: every `blocked` row has a typed exit (relaunch cap →
investigator; not reproducible → reopens on the next failure; duplicate →
dropped; redesign → the decision's answer), user drop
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
| `dead` | a `running` row with **no liveness evidence**: no `launched`/`relaunched` stamp under LIVE_STAMP_H (6 h), no live process for the task, no brief commit under BRIEF_COMMIT_MIN (60 min), no open/merged/unreadable PR in `prs`, no lander request — all five absent | LIVE_STAMP_H, BRIEF_COMMIT_MIN (verified, `find-dead.sh:7,9`, T-901) | running → queued (fresh relaunch) while relaunches < RELAUNCH_MAX (verified + confirmed, D-150); running → blocked + classification at the cap |
| `stale-running` | a `running` row whose brief `Updated` is older than STALE_BRIEF_H (3 h) | STALE_BRIEF_H (verified, `health.sh:71`, T-259) | an **alert, never a relaunch ground** (confirmed 2026-12-13, Q2) — this reverses the experiment, where it was a FAIL leading to a relaunch (`health.sh:707`). Only `dead` relaunches |
| `stale-blocked` | a `blocked` row whose typed exit has not fired within STALE_BLOCKED_H; not a `redesign` row while its decision is `open` or `held` (J23) | STALE_BLOCKED_H per reason: `relaunch-cap` 24 h, `not-reproducible` 14 d, `redesign` exempt while its decision is open (confirmed 2026-12-19, gap closing batch 7; supersedes J16's 72 h) | a UI alert, so no `blocked` row becomes a zombie (confirmed 2026-12-19, round 4: 33 zombies at HEAD) |
| `waiting-on-pr` | a `running` row whose `prs` column holds an armed, queued or merged PR | — | the row stays `running` and holds no reservation ([§1.3](../05-glossary.md#13-host_tags)); **not dead, not launchable** — the row waits; the PR's state is read from GitHub, never from the row's prose (verified, `work/README.md` step 4b). A late-red row is not held: its link is `late_red_of`, not `prs` |
| `checkpointed` | the core counts turns/tokens from the runtime stream ([§1.11](../05-glossary.md#111-turn_budget)), never worker-self-counted: at TURN_BUDGET (75) it issues the checkpoint directive; the job ends with a `checkpoint:` marker | TURN_BUDGET (verified + confirmed, D-180), TURN_CEILING (150; verified, `work/README.md:266`), TOKEN_BUDGET per kind; engine-side counting is **judgment** | the marker is a **planned death**: fresh relaunch from the brief, **not counted against RELAUNCH_MAX**. Past TURN_CEILING or the token budget, the lander finishes the landing; no job is ever resumed. A job past budget that ends *without* the marker is `dead` and is relaunched fresh (that relaunch counts). A runtime that cannot count turns uniformly is budgeted on tokens only, and the directive rides the token budget ([§1.11](../05-glossary.md#111-turn_budget) fallback) |
| `red` (PR) | the newest completed run of a required check on the PR's head is red, unattended (no script process, no brief commit within UNATTENDED_BRIEF_MIN, no running row whose `prs` holds the PR with a launch stamp within UNATTENDED_STAMP_MIN) | UNATTENDED_BRIEF_MIN (60 min), UNATTENDED_STAMP_MIN (90 min) (verified, `lib-attended.sh`, `ATT_LAUNCH_MIN` 90) | a P0 fixer row the same tick ([§1.5](../05-glossary.md#15-priority)); the fixer ladder below |
| `red` (develop) | develop's push run is red and no row is linked to its run id (a structured link, per Q2; which field carries it is open) | — | a P0 `red develop` fixer row at once, no waiting for the hourly dispatch |
| `red` (late) | a merged PR whose non-required check (mutants, CodeQL) failed after the merge | — | a P1 row linked to the merged PR through a separate field, `late_red_of` — not `prs`, so `waiting-on-pr` does not hold it (**judgment**, reversible default, J25). The link stops the sweep proposing it twice; the experiment used a `late red #<pr>` text marker, which the core does not scan |
| `conflict` | the PR's merge state with develop is `conflict` | — | the lander re-lands a conflict PR it landed itself, unattended, **one try per head**; otherwise a fixer round (a conflict counts as a round). A conflict after a guard wait is landing order, not a fix round |

The experiment's `find-dead.sh` printed relaunch prompts for the orchestrator to
send; the core *is* the sender — the detection is the same predicate, the relaunch
is an `action`, not a `do:`.

## 4. The fixer round ladder

When a landing or a task goes red, the factory reacts before anything else (P0,
[§1.5](../05-glossary.md#15-priority)):

1. **The round.** A fresh fixer (standard tier, [§1.10](../05-glossary.md#110-model_tier)) is stamped on the red/conflict/
   queue-failed/merge-failed PR — fresh per round, the old worker stopped first
   (traps `fresh-fixer`: resumed agents drop directives). The fixer's prompt names
   the brief's handoff section, the PR, the failing run and every later directive.
2. **Counting** (**judgment**, reversible default; J11). The core counts the
   fixer jobs it dispatched per PR head, from its own store; a dispatched
   investigator restarts the count. It never scans the brief (Q2's "no
   string-scanning anywhere", confirmed 2026-12-13). The experiment counted
   distinct `fix round` headings in the brief — a workaround for prose briefs,
   which once counted one round's three headings as three (T-2278).
3. **The cap: an investigator, not the user.** After **3 fix rounds** since the last
   investigation, a fresh investigator (complex tier) goes first: it reads every
   earlier round's brief and failing run, finds the root cause, writes the unblock
   plan in its brief, then fixes or hands a precise fix to the next fixer. The count
   restarts after it. **No round limit asks the user** (user, 2026-11-19): only a
   decision that is the user's to make goes under "Blocked on you". (The experiment's
   earlier two-round limit — "set blocked and ask" — was replaced by this ladder;
   the archive's T-499/T-506/T-507 rows show the old rule in action.)
   **No hard stop at the end of the ladder** (confirmed 2026-12-13, Q4): the ladder
   keeps cycling; when the agents cannot figure it out, the work is escalated out
   of implementation to a **redesign decision** (flow 2) — a soft stop the loop
   routes around (principle 5), never a hard stop. The row goes `blocked` with
   reason `redesign` until the decision is answered or defaulted; then the
   answer's rows are created and the original closes `done` with `finished_by`
   (J23). **The trigger** (confirmed 2026-12-19, gap closing batch 3, G14): the
   investigator's typed result carries a verdict, `plan` or `needs-redesign`;
   `needs-redesign` escalates to the redesign decision at once. Otherwise the
   row escalates after **2 investigator cycles on it with no merge** (about 8
   jobs) — a backstop against endless complex-tier spending, never a hard stop.
   The judgment stays with the agent; the core only reads the verdict.
4. **Re-arm and re-land limits.** A queue-removed PR whose head is green is re-armed;
   a head is re-landed at most once (one try per head); re-arming stops after **2
   identical queue removals** of one head (T-2870 — fix-unattended once re-armed a
   PR about ten times while the real failure sat in the merge-group run).
5. **What "done" means for a fix.** The fix counts only once the next run on develop
   is green (dispatch-only or scheduled workflows: start one yourself); the fixer
   ends only after the PR head is the commit it meant to push and says that sha in
   its brief; `done` requires a validating brief on disk.
6. **Capacity interaction.** Fixer rows are P0 and pre-empt everything. They are
   exempt from back-pressure (open PRs at or over OPEN_PR_BACKPRESSURE (25) — one
   name for the experiment's `OPEN_PR_BACKPRESSURE`/`BP_OPEN_PRS` — lander exits
   and queue drops hold *launches* — fixers exempt, [§1.3](../05-glossary.md#13-host_tags)), from the desktop ramp,
   from the file-overlap hold and the area cap ([§1.4](../05-glossary.md#14-footprint)), and from usage pacing
   ([§1.14](../05-glossary.md#114-usage_state)) (verified, `fill-to-cap.py:88,98,112-114,163` and `:100-103`); only P0 may use
   the usage reserve (confirmed 2026-12-19, G5). Fixers are **not** exempt from
   host reservation: they sort first but wait for a reservation like any row,
   because the 12-17 overload wave was a fixer loop (**judgment**, reversible
   default, J56; [§1.3](../05-glossary.md#13-host_tags)). A row launches only if
   no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt, and reconciling, merging and closing continue ([§1.6](../05-glossary.md#16-knobs)). Under
   usage `stop`, no new task launches, but every started task carries to the end,
   **including fix rounds, relaunches and closers** ([§1.14](../05-glossary.md#114-usage_state)); ticks only reconcile,
   merge and close. A brand-new P0 fixer row created under usage `stop` is created
   and queued, and launched on the window reset (confirmed 2026-12-13, Q5); the
   reset time is read from the limit error ([§1.14](../05-glossary.md#114-usage_state)).

## 5. Relaunch-not-resume

- A dead `running` row is relaunched **fresh from the brief**: the brief ([§1.15](../05-glossary.md#115-brief)) is
  re-rendered into a fresh job; nothing of the old job's context carries over. The
  relaunch prompt carries the brief, the worktree, the original model/tier, and the
  cause (`network` when a recent log holds a connection failure, else `unknown`) —
  the experiment's `find-dead.sh` prompt, now printed by the core as an `action`
  (verified, `find-dead.sh:15-16,60-63`).
- **RELAUNCH_MAX (2).** Each relaunch stamps `relaunched <UTC>`. A checkpointed
  planned death is not counted. **At the cap** (confirmed 2026-12-19) the row goes
  `blocked` with reason `relaunch-cap` and an **investigator job classifies the
  deaths**: infrastructure causes (network, host, usage limit) requeue the row
  with backoff and do not count against the cap; task-caused deaths escalate to a
  **redesign decision plus a follow-up task carrying the context**, and the
  original closes `done` with `finished_by` the follow-up (verified precedent,
  T-1432→T-1794, T-1522→T-1790). The experiment
  never classified its deaths (104 relaunches unclassified, validation §F), and
  most of its downtime was infrastructure (usage exhaustion, no restart after
  reset; validation §A.2).
- **Why resuming is forbidden.** Resuming carries the whole context over: the
  experiment's checkpointed workers, resumed with SendMessage, reached 480k and 640k
  tokens (T-757, T-860), and the worker's own turn count is unmeant — the 75-turn
  nudge fired at turn 262 and 165 because the worker counted itself with no meter
  (traps `resumed-checkpoint`; lessons §5.2). Turn cost grows 0.03 → 0.22 USD after
  turn 200. Past TURN_CEILING or the token budget, the lander finishes the
  landing; no job is ever resumed ([§1.11](../05-glossary.md#111-turn_budget)). The core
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
  merged still closes `done` through the computed path. **Judgment** (J58): the
  knob's default (100k tokens); the hint as a structured `last_failure {kind,
  schema_errors}` in the relaunch brief; the raw tail of the run (up to 64 KB)
  kept as an event attachment for the investigator, which may classify a
  runtime parse failure as infrastructure at the cap.
- **Infrastructure deaths** — a host lost (silent for HOST_LOST_MIN, 10 min),
  the local runtime dropped, a usage limit — do not count and requeue with the
  backoff for their cause (confirmed 2026-12-19, batch 2, G12, G17, G18;
  [§1.1](../05-glossary.md#11-taskstate)). On a local-runtime drop the daemon first pushes the work in progress to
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
  sha), the audit trail ([§1.16](../03-context.md#dissolved-artifacts)); the brief, which stays on disk and is cited by the
  archived row (the experiment's board rows cite `work/briefs/...` paths; `board-set`
  refused `done` with no brief on disk, T-3029); the archived row itself as look-up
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
below is **judgment** (reversible default; J12); the render-from-state rule is
confirmed (2026-12-13).

| state | the user sees | the user can do |
|---|---|---|
| `queued` | its position in the computed `launch_queue` and the binding constraint — a dependency or decision it waits on shows here as the binding fact, not as `blocked`; the report line "N running, M eligible, K created; binding: <constraint>" ([§1.3](../05-glossary.md#13-host_tags)) | drop; change priority; add deps/needs; pause (free-text reason required, optional wait condition; J22). A row in a focused-away area shows `focus` as its binding reason (J18) |
| `running` | the liveness evidence (stamp age, live process, brief `Updated` — a stale brief shows as an alert), budget counters (turns/tokens vs TURN_BUDGET), relaunch count n of 2, fix-round count, the PRs in `prs`; a `waiting-on-pr` row shows here, `running` with no slot held | nothing on the row itself — a running row is not paused by user event; started work carries to the end ([§1.14](../05-glossary.md#114-usage_state)). Read the brief and the PR |
| `paused` | the pause reason and its wait condition (which dep, decision or PR) | drop; resume (J22); or wait for the computed release |
| `blocked` | the typed reason and its exit (relaunch cap with the investigator's classification and backoff; not reproducible with the check/test that reopens it; duplicate with the original's id; redesign with its decision), how long it has been blocked, a `stale-blocked` alert past STALE_BLOCKED_H, and the relaunch/fix history; for a task-caused cap, links to the redesign decision and the follow-up task | drop (always available; no user-ordered relaunch) |
| `done`/`dropped` | gone from the board the same tick; in the archive and the event log | read the archive; nothing to do |

The knobs panel shows every knob's current value and its effect on state ([§1.6](../05-glossary.md#16-knobs)
requirement). An `idle_reason` on the board is one of the four facts of [§1.2](../05-glossary.md#12-launch_queue), with
a UTC stamp, invalid after IDLE_REASON_STALE_H (2 h; verified, `health.sh:1446`,
T-3316) — the UI renders it as a fact,
never as a mood. "Blocked on you" lists `open` decisions only (flow 2); a blocked
*task* is on the board with its reason, not in the user's decision list.

**Unassigned** (confirmed 2026-12-19, round 4): after the import's migration
rules ([§1.18](../05-glossary.md#118-milestone)), every task no rule assigned is listed here for bulk
milestone assignment; none launches until assigned.

## 8. Refusals that make it deterministic

The fill-to-cap pattern generalized: every wrong turn is a refusal that names its
binding fact, and where a wrong turn has no code path at all, that is said.
Labels (J13): a refusal that cites a trap, T-id, dated incident or user rule is
**verified** or **confirmed** by that citation; one that only follows from a
glossary definition is **judgment** (reversible default).

1. **A second launch of one row** — refused; a row is launched once, a relaunch is
   a distinct stamped transition (verified, the experiment's `launch.sh`).
2. **A launch of a row not on the computed `launch_queue`** (deps open, a need
   neither answered nor defaulted, in backoff, focused away, unassigned at import) — refused; the eligibility
   predicate is the only gate (judgment, follows from [§1.2](../05-glossary.md#12-launch_queue)).
3. **A launch while a STOP applies to the row** — refused. The launch predicate is
   the one wording used everywhere: no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt, and reconciling, merging and closing continue (confirmed: 2026-12-13 "blocks launching only … fixers continue"; scoped STOP 2026-12-19, round 3). And a STOP with no end is invalid at write
   time ([§1.6](../05-glossary.md#16-knobs)) — the stale "wind down" STOP that blocked a tick for two days cannot
   exist (verified, that incident).
4. **A launch past a measured limit** — refused, naming the binding constraint with
   its number ([§1.3](../05-glossary.md#13-host_tags)); **a self-made cap has no code path** — `idle_reason` can only
   hold a STOP, the usage stop line, a measured limit, or a named shortage ([§1.2](../05-glossary.md#12-launch_queue);
   verified, the 2026-10-26/27 idle night).
5. **Merge-queue depth as a throttle** — no code path; fixed in code ([§1.6](../05-glossary.md#16-knobs)
   fill-to-cap; verified, the 2026-10-31 rule that drained slots overnight is gone).
6. **A priority outside P0–P3** — refused ([§1.5](../05-glossary.md#15-priority); verified, the board's stray P4s).
7. *(Superseded 2026-12-19.)* The fixed slot-class set is gone ([§1.3](../05-glossary.md#13-host_tags), host tags).
   A row whose required tags or reservation no registered host could ever fit
   is not refused: it raises an alert (**judgment**, J56).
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
    ([§1.11](../05-glossary.md#111-turn_budget); judgment).
11. **A worker's self-counted turn number as budget truth** — refused; the core
    counts from the runtime stream only ([§1.11](../05-glossary.md#111-turn_budget); verified, the nudge at turns 262 and
    165, traps `resumed-checkpoint`).
12. **A decision logged without `carried_by`** — refused ([§1.12](../05-glossary.md#112-carried_by); judgment); a
    decision-driven row created as `running`, or launched on its own — refused
    ([§1.5](../05-glossary.md#15-priority); verified, traps `decision-rows`).
13. *(Removed 2026-12-19, round 5.)* A new row in a focused-away area is accepted
    and waits as `queued`; `focus` is an eligibility filter only ([§1.6](../05-glossary.md#16-knobs);
    judgment, J18). The experiment's order 13 refused such rows.
14. **`done` without a validating brief on disk** — refused ([§1.15](../05-glossary.md#115-brief); verified,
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
19. **Ending a tick with eligible work, free capacity and no stop** — a failed tick;
    the fill mandate ([§1.2](../05-glossary.md#12-launch_queue)) and generators ([§1.17](../05-glossary.md#117-generator)) are the only answers
    (confirmed 2026-12-13; verified, the 10-26/27 idle night).
20. *(Removed 2026-12-19, round 4.)* There is no `user` class ([§1.3](../05-glossary.md#13-host_tags); J8), so
    there is nothing to refuse; "the user wants this host" is a scoped STOP.
21. *(Revised 2026-12-19, round 7.)* **A generator-produced row that declares a
    milestone without a goal** — refused (**judgment**, J32). A generated row
    links the goal it concerns (and takes its milestone) or no goal, as upkeep in
    the filler band (confirmed 2026-12-19, round 7; [§1.2](../05-glossary.md#12-launch_queue), [§1.17](../05-glossary.md#117-generator),
    [§1.19](../05-glossary.md#119-goal)). This replaces the 2026-12-19 rounds 2/4 refusal of a generator
    row with no milestone. A follow-up row is not refused: it inherits its
    parent's goal and milestone (judgment, J10).
22. **String-scanning a free-text field for PR linkage or any other rule input** —
    no code path; PR linkage is the structured `prs` column (confirmed 2026-12-13,
    Q2).
23. **A relaunch past RELAUNCH_MAX without the investigator's classification** —
    refused; infrastructure deaths are removed from the count only by the
    classification's typed result (confirmed 2026-12-19).
24. **Relaunching on a stale brief alone** — refused; a stale brief is an alert
    (confirmed 2026-12-13, Q2).
25. **A `blocked` row without a `blocked_reason` from the closed set**
    (`relaunch-cap`, `not-reproducible`, `duplicate`, `redesign`) — refused; a dependency or
    decision wait proposed as `blocked` is refused too: it is a computed wait
    (confirmed 2026-12-19, round 4).
26. **Launching a task on the import's unassigned list** — refused until the user
    assigns it a milestone (confirmed 2026-12-19, round 4; [§1.18](../05-glossary.md#118-milestone)).
27. **A user pause without a free-text reason** — refused (judgment, reversible
    default, J22).
28. **A row linking an unknown goal, or a goal that is not `open`; a row
    declaring a milestone different from its goal's** — refused (**judgment**,
    J32; the derivation itself is confirmed 2026-12-19, round 7, [§1.19](../05-glossary.md#119-goal)). A
    regression fix row names a `closed` goal through `regression_of`, not
    `goal`, and is not refused (judgment, J42).

An over-long brief is **not** a refusal: BRIEF_MAX_LINES (40) raises a warning
([§1.15](../05-glossary.md#115-brief); judgment — the experiment never enforced a cap).

## Questions

The answered questions (Q1–Q5) and what stays open are recorded in
[07-open-questions.md — Flow 1 questions](../07-open-questions.md#flow-1-questions--answered-and-what-stays-open);
the open items are in its [Known gaps](../07-open-questions.md#known-gaps) and
[Judgment register](../07-open-questions.md#judgment-register).
