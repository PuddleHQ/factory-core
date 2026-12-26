# Glossary — objects and formal vocabulary

*Final 2026-12-13 after two review rounds; **reopened and revised 2026-12-19**
after the validation pass (`PuddleDarkFactory/07-validation-2026-12-19.md`)
found that several [§1.3](#13-host_tags)/[§1.4](#14-footprint)/[§1.6](#16-knobs)/[§1.14](#114-usage_state) values were copied from stale docs, not
from code. Changed on 2026-12-19: [§1.1](#11-taskstate) (relaunch-cap classification, structured
`prs` column, stale brief = alert), [§1.2](#12-launch_queue) (who may create immediate-tier
rows), [§1.3](#13-host_tags) (host tags + measured reservation replace slot classes; live values),
[§1.4](#14-footprint) (file overlap + area cap replace the radius budget), [§1.5](#15-priority) (creation sources
and milestones), [§1.6](#16-knobs) (`weekly_ignore` dropped, `release_go` (removed 2026-12-20, J70), hands-off
permanent), [§1.14](#114-usage_state) (pace + reserve, reset from the limit error), [§1.15](#115-brief) (stale
brief), [§1.17](#117-generator) and [§1.18](#118-milestone) (generated rows must target a milestone — revised in
round 7, below).
**Judgment audit, 2026-12-19 (round 4):** `parked` removed and `blocked`
redefined as typed holds with exits ([§1.1](#11-taskstate)); the `user` class removed ([§1.3](#13-host_tags));
`cap` removed and `desktop_load_pct` moved to a host property ([§1.6](#16-knobs)); the
irreversible list corrected ([§1.8](#18-reversibility)); the job-kind → tier map verified ([§1.10](#110-model_tier));
follow-ups come from typed results, not a harvest generator ([§1.17](#117-generator)); milestone
migration by deterministic rules ([§1.18](#118-milestone)); every threshold labelled.
**Review fixes, 2026-12-19 (round 5):** needs are met by `answered` or
`defaulted`; one STOP predicate everywhere; `focus` is an eligibility filter
only; a `finished_by` close for originals finished by a follow-up; a `redesign`
blocked reason; generator rows sort in a filler band last; usage states made
exhaustive; dependency and decision waits are *waiting*, never `blocked`
([§1.1](#11-taskstate), [§1.2](#12-launch_queue), [§1.6](#16-knobs), [§1.7](#17-decisionhold), [§1.9](#19-deps), [§1.14](#114-usage_state); new judgments J18–J25).
**Goals, 2026-12-19 (round 7):** a new first-class **goal** ([§1.19](#119-goal)); a
milestone consists of goals and a task's milestone derives from its goal
([§1.18](#118-milestone)); operations work links no goal (the upkeep lane); the rule that
generated rows must name a milestone is revised — a generated row links a goal
or is upkeep in the filler band ([§1.2](#12-launch_queue), [§1.5](#15-priority), [§1.17](#117-generator)); an `ingest` job kind
([§1.10](#110-model_tier)); new judgments J26–J34.
**Rounds 7b–8d, 2026-12-19:** a failed exit check sends the goal back to the
planner; a regression of a closed goal is an upkeep fix row and the goal stays
closed; started goals sort first, with a goal-WIP knob ([§1.19](#119-goal)); "broken"
and small work — the **outranking set** — sort before goal work, and other
upkeep sorts by priority with goal work; the immediate tier loses its place in
the order ([§1.2](#12-launch_queue), [§1.5](#15-priority), [§1.18](#118-milestone)); reversible decisions default straight
away (J21 withdrawn) with a decay guard ([§1.7](#17-decisionhold), [§1.8](#18-reversibility)); an agent exit check
marks spec ids *judged built*, a static one *verified built*; planner and
ingested goals follow the ingest flow ([§1.19](#119-goal)); new judgments J35–J48.
**Gap closing, 2026-12-19 (batches 1–7):** the reserve is 10 % below the stop
and usage is one pool per runtime ([§1.14](#114-usage_state)); host reservations are a lease
ledger tied to the task's attempt, built into the MWE ([§1.3](#13-host_tags)); jobs reach hosts
through the host daemon's gRPC stream, and a missing result is repaired inside
the live run with one bounded resume as the only exception to never-resume
([§1.11](#111-turn_budget), [§1.13](#113-dispatch)); the backoff schedule is by cause ([§1.1](#11-taskstate)); STALE_BLOCKED_H
is per reason; every goal has an exit check from a closed predicate set or a
`repo_check`, with a per-check rerun field ([§1.19](#119-goal)); `small_task_min` 30 min and
`decay_flag_n` 5 ([§1.6](#16-knobs)); issues on configured own repos join the outward
allow-list and upstream filings are approved in their own UI tab ([§1.6](#16-knobs),
[§1.8](#18-reversibility)); new judgments J55–J66.
**Round 9, the defaults review, the review fixes and the walking-skeleton
points, 2026-12-19:** the immediate tier is removed and rows with no goal form
the **maintenance lane** (the former "upkeep lane"); non-maintenance work,
including the user's own requests, becomes or joins a goal; security findings
outrank goal work by severity ([§1.2](#12-launch_queue), [§1.5](#15-priority), [§1.17](#117-generator), [§1.18](#118-milestone), [§1.19](#119-goal); round 9).
The accepted reversible defaults are marked *confirmed 2026-12-19 (defaults
review)*; a structured undo plan replaces the rollback command ([§1.8](#18-reversibility), J15);
each generator has its own cadence ([§1.17](#117-generator), J4). Unknown-cause deaths count
toward the relaunch cap and only attested infrastructure causes do not
([§1.1](#11-taskstate)); a redesign escalation has one shape ([§1.1](#11-taskstate), J67); reservations
are keyed by job and released on host loss ([§1.3](#13-host_tags), J69); `claude -p` returns
its result as structured output ([§1.13](#113-dispatch)); briefs are updated in the store,
not committed ([§1.1](#11-taskstate), [§1.15](#115-brief)). New judgments J67–J78.
**Flow 5/6 cross-check, 2026-12-20:** each fixer is a separate P0 row with
`fix_of` (decision A); `waiting-on-pr` holds for any PR in `prs` (J94); the cap
is the third counted death; the checkpoint is the typed `outcome: checkpoint`;
a PR closed unmerged by a non-core actor requeues the task (J80); a landing
hold is a STOP scoped to `landing` (decision C); the core stamps a brief's
system fields (J82); the host property is `load_ceiling_pct`
([§1.1](#11-taskstate), [§1.3](#13-host_tags), [§1.6](#16-knobs), [§1.11](#111-turn_budget), [§1.15](#115-brief)).
**2026-12-20, usage probe and the final review:** the usage feed comes only
from the usage probe, and a stale feed stops the subscription pool, P0
included (confirmed; [§1.14](#114-usage_state); replaces J55); `dead` is read from the
attempt's structured death signal, not from stamp or brief age ([§1.1](#11-taskstate),
J99); import rows leave the unassigned list by a goal or the maintenance
mark ([§1.18](#118-milestone)).
**MWE flows, 2026-12-22:** the user's answers to flows [2](flows/flow-02-decisions.md), [4](flows/flow-04-scheduling.md),
[8](flows/flow-08-recovery.md) and [11](flows/flow-11-generators-goals.md), and the drafts written from them. A default now depends
on how hard the option is to undo, and no longer applies to every reversible
decision ([§1.7](#17-decisionhold), [§1.8](#18-reversibility)). The driver answers
open decisions, except `fundamental` and irreversible ones, which the user answers.
Generated work goes by its priority, and the filler band is gone
([§1.2](#12-launch_queue), [§1.17](#117-generator)). A need is met when its decision is in force
([§1.9](#19-deps)). STOP and usage are gates and no longer part of eligibility
([§1.2](#12-launch_queue)). The pacing line has a burst
([§1.14](#114-usage_state)). Generators have a config shape and no limit on open
rows ([§1.17](#117-generator)). Milestones end on a passed release run
([§1.18](#118-milestone)), and goals gain acceptance criteria and the state
`withdrawn` ([§1.19](#119-goal)). The user signed off the four flows on
2026-12-22 and named only the end of the filler band, so their other F*n*-J items stay judgments. **"The user" as an actor inside
the factory is the driver** (confirmed 2026-12-22, two loops), except where a rule
says user-only.
Each decision is labelled inline: **verified** (evidence, with file and
commit), **confirmed** (the user, with date) or **judgment** (a proposal, not
settled; reversible judgments apply as defaults —
[07-open-questions.md](07-open-questions.md#reversible-judgments-applied-as-defaults)).
Citations without a commit are at workspace HEAD `27b7887b1`. Every threshold
below was measured on the experiment's runtime and hosts: it is a **default to
re-measure** on the core's, not a constant. Every flow in [§2](flows/README.md) references these.
Each definition gives the name, the enumerated values, the legal transitions or
computation rule, the detection rule with its named knob, and the write owner.
The core owns every write: nothing is hand-edited. The user writes only through
the web UI or the core CLI, both of which emit events the core applies; a job writes only its own brief
([§1.15](#115-brief)). Details deferred to the flows are noted inline.*

## Summary index

The table below is a summary index; the subsections are the definitions.

| Loose thing | What it meant in the experiment | Formal target |
|---|---|---|
| Row status cells | Free text ('queued', 'next: launch', 'paused: usage') written by hand or board-set | Enumerated task states + legal transitions + detection rules; no free text |
| 'Next to launch' | An ordered list the orchestrator read and worked | An eligibility predicate + ordering rule the scheduler computes every tick |
| Resource classes | build / laptop / none, plus host lanes | Hosts registered with tags; tasks declare required tags; admission by a measured resource reservation ([§1.3](#13-host_tags)) |
| Overlap groups / blast radius | Rows tagged by area, inferred from task text | Declared files and area on the row; same-file hard hold plus a per-area cap; the core reads it, never infers it ([§1.4](#14-footprint)) |
| Priority | P1–P3 with stray P4s and loose tie-breaks | A P0 emergency tier; a total order: P0 pre-empts, then the outranking set inside the maintenance lane (failing signals, high/critical security findings, small work that is not generated), then the milestone band with the rest of the maintenance lane alongside goal work, priority, started goals first, overlap fairness, age, id; tie-breaks defined |
| Standing orders 0–13 | Prose constraints quoted on the board | Dissolved: single-purpose knobs ([§1.6](#16-knobs)), default modes (hands-off, fill-to-cap), generators ([§1.17](#117-generator)) and milestones ([§1.18](#118-milestone)) |
| Roadmap | `docs/plan/roadmap.md` — prose the loop could not pin down | A first-class milestone object ([§1.18](#118-milestone)) made of goals; the planner decomposes the active milestone's goals into tasks; progress computed from goal states, not stated |
| Phases, features, spec `Status:` lines | MWE phases W1–W10 with free-text Status and an exit check; spec sections with hand-edited `built` / `designed`; spec ids cited only in prose | A first-class goal ([§1.19](#119-goal)): cites spec ids, links tasks, closes when its last task finishes and its exit check passes; spec status generated from goal closes |
| Empty queue | The orchestrator idled or invented work | Generators produce real work when the queue runs dry ([§1.17](#117-generator)) |
| Decision 'Held until T-N' | Text a human or agent read to know when it releases | A held state with a named trigger task; release is an event |
| 'Easily reversible' | A judgment call about whether to default or wait | A reversibility classification on the decision; an easy one ⇒ the default applies at once; a moderate one ⇒ after a separate judging pass agrees; a fundamental or irreversible one waits for the user; a decay guard flags defaults that much work builds on |
| waits_on / depends_on | Implied by prose ('blocked on D-x') | An explicit dependency graph; a wait is computed, not stated — the row is *waiting*, never `blocked` |
| Model tiers | 'Sonnet for this kind of task', by convention | A fixed job-kind → capability-tier mapping (runtime-neutral), with rotation rules, in code |
| 75-turn nudge / checkpoint | A habit the worker followed | An engine-counted turn budget; planned death + fresh relaunch, enforced |
| 'Carried by' lines | A convention linking a decision to its rows | A required linkage field; a decision cannot be answered without it |
| ACTIONS run: vs do: | run = script, do = LLM judgment | run = deterministic action; do = job dispatch; the split is the core's dispatch rule |
| Usage stop / soft landing / judge | Prose thresholds the session interpreted | One usage state machine: samples, thresholds, backoff, reset — all code |
| Briefs | ~40-line durable worker state, loosely structured | A required brief schema the job runner renders and the worker updates |
| memory/, traps.md, handoffs, ## Now, receipts | LLM-session artifacts: rules, incidents, restart notes, present state, write logs | Dissolve: rules become checks/config; incidents become tests; restart notes become boot reconciliation; ## Now becomes a UI view; receipts become the event log |

## 1.1 `task.state`

*The row's status.*

One enumerated state per row. No free text: the state is one word; stamps, PR
citations and reasons are separate structured fields the core writes next to it.

**Values:** `queued`, `running`, `paused`, `blocked`, `done`, `dropped`.
`done` and `dropped` are terminal — the archive step moves them off the active
board in the same tick. (`paused` is a hold the user places through the UI: it
carries a free-text reason and may name a wait condition — a dep, a decision or a
PR — whose end releases it; the user may also resume it. Confirmed 2026-12-19 (defaults review), J22.)

**No `parked` state** (confirmed 2026-12-19, round 4; J1). It folds into
`paused` with an explicit wait condition, plus the follow-up rule: a task whose
finish needs an undecided question results in a **follow-up task carrying the
context** (confirmed 2026-12-13, Q1); the experiment's `parked` meant exactly
this (verified, board-archive / `decisions.md` `## Parked`, see STATUS Q1).
Evidence for removal (verified, `work/board.md` + `board-archive.md`): only 8
rows were ever parked, 5 are still parked (T-157 since 10-07), and the state
overlapped `paused` (68 rows).

**`blocked` means a typed hold with a defined exit** (confirmed 2026-12-19, round
4; supersedes the 2026-12-13 Q3 "drop-only"). Dependency and decision waits are
**not** `blocked`: they are computed waits ([§1.9](#19-deps) `deps`/`needs`) — the row is
*waiting*: it stays
`queued` (ineligible, [§1.2](#12-launch_queue)) or `paused` with that wait as its condition, and
releases automatically. `blocked` carries a `blocked_reason` from a closed set,
each with its exit:

| `blocked_reason` | exit |
|---|---|
| `relaunch-cap` | the investigator route (classify the deaths; below; confirmed 2026-12-19, round 2) |
| `not-reproducible` | reopens (→ `queued`) on the next failure of the check or test the row records in a structured field — never matched from prose |
| `duplicate` | closed as duplicate (→ `dropped`, terminal), naming the original's id |
| `redesign` | entered when work escalates to a redesign decision, in either of two cases: the fixer ladder escalates (confirmed 2026-12-13, Q4; trigger confirmed 2026-12-19, G14: the investigator's verdict `needs-redesign`, or 2 investigator cycles with no merge — [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)); the row blocked is the task row whose `prs` holds the PR (confirmed 2026-12-20, J67); or the investigator classifies a relaunch cap as task-caused (confirmed 2026-12-19, round 2). **One shape for both** (confirmed 2026-12-20, J67): the core creates the redesign decision, the row goes `blocked` with reason `redesign` and `needs` on that decision; exit: the decision is in force ([§1.9](#19-deps)) — its `carried_by` rows are created as follow-ups per the answer, and the original closes `done` with `finished_by` (below). The copy of such a row under a replaced ruling is `blocked` for the same redesign while the decision stays open, and is `queued` if the decision closes with no option ([flow 2 §7.1](flows/flow-02-decisions.md#71-what-happens-to-each-row); **judgment**, F2-J21). While the decision is `raised`, `open` or `held`, the stale-blocked check does not fire on the row: the decision is what waits (confirmed 2026-12-19 (defaults review), J23) |

The user may drop any `blocked` row (UI event). **Stale-blocked check:** a
`blocked` row whose exit has not fired within STALE_BLOCKED_H is surfaced as a
UI alert, so no row becomes a zombie (a `redesign` row is exempt while its
decision is `raised`, `open` or `held`). **STALE_BLOCKED_H is per reason** (confirmed
2026-12-19, gap closing batch 7, runtime config; it supersedes J16's single
72 h): `relaunch-cap` 24 h (an investigator should finish within hours),
`not-reproducible` 14 d (its exit waits for a failure that may not come),
`redesign` exempt while its decision is open.
Evidence (verified, board + archive at
`27b7887b1`): of 123 ever-blocked rows, ~65 % were dependency/decision waits
resumed in place; ~21 % were worker deaths finished by a new follow-up row (the
original closed `done`, never dropped); only 2 hit the relaunch cap (T-2632,
T-3620); 33 are still `blocked` at HEAD as zombies; no script ever unblocked a
row (`find-dead.sh:138` only prints "set it blocked").

**PR linkage is a structured column** (confirmed 2026-12-13, Q2): every row
carries `prs` — the PR numbers the core links to it. Every rule below that needs
"the row's PR" reads `prs` and the PR's state on GitHub. The core string-scans no
free-text field anywhere. A **late-red** row (flow 1 §3) links the merged PR it
repairs through a separate field, `late_red_of`, never through `prs`, so
`waiting-on-pr` does not hold it (confirmed 2026-12-19 (defaults review), J25).

**`finished_by` close.** When the core creates a follow-up that carries an
original row's context — the original's finish needs an undecided question (Q1), or
the `redesign` decision of a fixer-ladder or task-caused relaunch-cap
escalation came into force (J67) — it closes the original `done` with `finished_by: T-x` (the follow-up's id). Such a
close requires the original's brief to exist ([§1.15](#115-brief)): it is the context handed
over, not a validated finish. Verified precedent: the experiment closed such
originals "finished by T-x" (e.g. T-1432→T-1794, T-1522→T-1790; ~21 % of
ever-blocked rows, round-4 board count), never dropped them.

**Transitions:**

| from → to | trigger | guard |
|---|---|---|
| queued → running | dispatch | eligible ([§1.2](#12-launch_queue)); no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue ([§1.6](#16-knobs); confirmed: 2026-12-13 "blocks launching only"; scoped STOP 2026-12-19, round 3; a hard one holds fixers 2026-12-25, F4-J86); host admits ([§1.3](#13-host_tags)); usage admits ([§1.14](#114-usage_state)) |
| queued → paused | user event | the user pauses the row through the UI with a free-text reason (refused without one) and optionally a wait condition (confirmed 2026-12-19 (defaults review), J22). `focus` never pauses a row: a focused-away row stays `queued`, not eligible ([§1.2](#12-launch_queue); J18) |
| paused → queued | computed | its wait condition ended — a dep `done`, a decision in force, a PR in `prs` merged; read the PR, never the row's prose |
| paused → queued | user `resume` event | via the UI (confirmed 2026-12-19 (defaults review), J22) |
| running → queued | relaunch | worker dead ([§1.1](#11-taskstate)) and relaunches < RELAUNCH_MAX (2); stamps `relaunched <UTC>`. A planned death by the typed result `outcome: checkpoint` ([§1.11](#111-turn_budget)) does not count. RELAUNCH_MAX 2: verified (`find-dead.sh:138`) and confirmed by the user (D-150, 2026-10-13). **Only an attested infrastructure death does not count** (confirmed 2026-12-19, walking-skeleton design points; gap closing batch 2, G17/G18): a usage limit, the host lost (silent past HOST_LOST_MIN, 10 min), the local runtime dropped, or a network failure, each attested by a structured daemon or runtime signal, never by scanning a log (Q2; the signals are **judgment**, J78); it requeues with the backoff for its cause (below). The MWE's kill-and-relaunch after a core restart is an infrastructure death too (**judgment**, J78). **A death of unknown cause counts** (confirmed, same points); until the skeleton captures the usage-stop shape (G33), an unrecognised exit is first checked against the usage feed, and counts only if the feed shows no limit (confirmed, same points). A run that ends without a valid typed result is a death with cause `invalid-result`, which counts ([§1.13](#113-dispatch); confirmed, G7) |
| running → queued | a PR closed unmerged by a non-core actor | `task.pr_unlinked` removes it from `prs`; the row requeues fresh from its brief and its next attempt opens a new PR; not counted, no backoff (confirmed principle 2026-12-20, decision B: the factory clears stuck tasks itself; the rule **judgment**, J80) |
| running → blocked | relaunch cap reached, a typed hold, or a redesign escalation | a counted death when the relaunch count already equals RELAUNCH_MAX, i.e. the third counted death (verified, `find-dead.sh`: "relaunched twice: set blocked") → reason `relaunch-cap`, and an **investigator job is dispatched to classify the deaths** (confirmed 2026-12-19); or a job's typed result proposes `not-reproducible` or `duplicate` (confirmed 2026-12-19, round 4); or the fixer ladder escalates → reason `redesign` (Q4; J23). A `blocked` with no reason from the closed set is refused |
| blocked → queued | investigator result: infrastructure | the deaths were infrastructure (network, host, usage limit): requeue with backoff; these deaths do not count against RELAUNCH_MAX (confirmed 2026-12-19). Every counted death has to be one, and a job gets at most 2 investigators (**judgment**, F5-J143) |
| blocked → blocked | investigator result: task-caused | escalate to a **redesign decision** (flow 2; confirmed 2026-12-19, round 2; built, F5-J157): the reason changes from `relaunch-cap` to `redesign` and the row gains `needs` on the decision; the follow-up task carrying the context is created when the decision is in force (confirmed 2026-12-20, J67: one shape with the fixer ladder; until this pass the follow-up was created at once and the original closed `done` immediately) |
| blocked → done | `redesign`: the decision is in force | the answer's `carried_by` rows are created as follow-ups, carrying the original's context; the original closes `done` with `finished_by` (verified precedent, above; J23, J67) |
| blocked → done | `redesign`: a person merged its pull request | the last PR of its branch merged into the integration branch. The decision closes with `original-done` when it is the driver's (**judgment**, F2-J154, F6-J197) |
| blocked → queued [MWE] | `redesign`: the decision closed with no option | only the copy of a row of a replaced ruling can meet this. The `needs` on the decision is removed, and the copy starts the work over (**judgment**, F2-J21; [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine), [flow 2 §7.1](flows/flow-02-decisions.md#71-what-happens-to-each-row)) |
| blocked → queued | `not-reproducible`: the next failure | the recorded check/test fails again (confirmed 2026-12-19, round 4) |
| blocked → dropped | `duplicate` | the named original exists; reason `duplicate of T-N` (confirmed 2026-12-19, round 4) |
| running → done | worker's typed result | brief exists and validates ([§1.15](#115-brief)); or computed: every PR in `prs` merged and no land process |
| running → done | typed result: the finish needs an undecided question | the core creates the follow-up carrying the context, with `needs` on the decision, and closes the original `done` with `finished_by` (confirmed 2026-12-13, Q1; verified precedent, above) |
| queued/paused/blocked → dropped | user event | via the UI only; always available (confirmed 2026-12-19, round 4). The MWE's command narrows both ([flow 4 §2](flows/flow-04-scheduling.md#2-waiting-filters), **judgment**, F4-J24), and also takes a `running` row whose PR no review can judge (**judgment**, F6-J34) |
| queued/paused/blocked → dropped [MWE] | computed | the row belongs to a replaced ruling, which created it or which it ran with (F2-J16, F2-J17), or a withdrawn goal (F11-J15, F11-J28). A `fix_of` row whose PR was closed is dropped from any state (F6-J14). When a row ends with an open PR, the core closes that PR (F6-J14). All **judgment**; [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine) |
| queued/paused/blocked → done [MWE] | computed, once after a restore | a PR of the row's branch merged after the dump (**judgment**, F8-J14; [flow 8 §9](flows/flow-08-recovery.md#9-backup-and-restore-mwe)) |
| done/dropped → archived | archive step | automatic, same tick; `done` needs its brief (validating, or existing for a `finished_by` close), `dropped` archives without one (verified: `board-set` refused only `done` with no brief, T-3029) |

**Backoff by cause** (confirmed 2026-12-19, gap closing batch 2; closes G12).
It applies on **every** requeue after an infrastructure death, not only on the
investigator route's (review fix, 2026-12-19). A requeue sets `next_attempt_at`
from the cause: `usage` → the reset time read
from the limit error ([§1.14](#114-usage_state)); `network` → 5, 15, 45, then 120 min, capped at
6 h; a lost host or runtime → no timer, the row is eligible again as soon as a
host or runtime that fits registers as available; `unknown` → the network
schedule (a death of unknown cause also counts toward RELAUNCH_MAX, above). Jitter comes from the task id, so a replay gives the same result.
After 5 infrastructure requeues in a row the core raises an alert, never a stop.

**Detection (computed, never stated):**

- `dead`: a `running` row whose current attempt (that of its current job,
  `task.current_job`; **judgment**, J101) ended dead by a **structured
  death signal** — a `death.classified` event with a cause from the closed set
  ([flow 5 §7](flows/flow-05-jobs-and-runtimes.md#7-deaths): a daemon `Death`, a
  host loss, a core kill, a hung-run kill, a refused result) (**judgment**,
  J99). Dead → fresh relaunch from the brief; at the
  cap → `blocked` + classification (above). *History:* the experiment inferred
  death from the absence of liveness evidence — no launch stamp under
  LIVE_STAMP_H (6 h), no brief commit under BRIEF_COMMIT_MIN (60 min), later
  BRIEF_UPDATE_MIN (verified, `find-dead.sh:7,9`, T-901) — because the
  orchestrator could not see its workers. The core sees every attempt through
  the daemon stream, so neither knob is a death input; stamp and brief age
  survive only as the `stale-running` alert below.
- `stale-running`: a `running` row whose brief `Updated` is older than
  STALE_BRIEF_H (3 h) raises an **alert, never a relaunch** (confirmed
  2026-12-13, Q2). Only `dead` (a structured death signal) relaunches.
  STALE_BRIEF_H 3 h: verified (`health.sh:71`, T-259). Alert-only **reverses** the
  experiment, where a stale brief was a FAIL that led to a relaunch
  (`health.sh:707`).
- `stale-blocked`: a `blocked` row whose exit has not fired within
  STALE_BLOCKED_H (per reason: `relaunch-cap` 24 h, `not-reproducible` 14 d;
  confirmed 2026-12-19, batch 7) raises a UI alert
  (above); not a `redesign` row while its decision is `raised`, `open` or `held`.
- `waiting-on-pr`: a row in state `running` whose `prs` holds **any** PR
  (**judgment**, J94; the experiment named armed, queued or merged PRs — a red
  or conflicting PR now gets a separate fixer row with `fix_of`, decision A, so
  its owner row waits as well). It stays `running` and holds no reservation ([§1.3](#13-host_tags) capacity); it is not
  dead and not launchable (verified, `work/README.md` step 4b: "a row that only
  waits on an armed, queued or merged PR holds no slot"). A late-red row is not
  held: its PR link is `late_red_of`, not `prs`.

**Write owner:** the core only. A worker's typed result *proposes* a transition;
the core applies it after its own checks. A job never writes state.

## 1.2 `launch_queue`

*The computed "Next to launch".*

Not a list anyone writes; the scheduler computes it every tick from state.
[Flow 4](flows/flow-04-scheduling.md) owns the mechanics since 2026-12-22. It splits the predicate below
in two (**judgment**, F4-J1, F4-J2). *Waiting filters* are state, backoff, `deps`,
`needs` and the milestone. A row that passes them is a **candidate**. *Gates* are
STOP, usage, pacing, overlap, the area cap and the host, and a candidate that a
gate refuses is *held*. The queue is **dry** when there are no candidates, so a STOP
or a usage stop does not make the generators run. What may launch is the same
under both readings. `focus`, `goal_wip` and the unassigned list are [v1]
(confirmed 2026-12-22, F4-Q1 A).

**Eligibility predicate.** A row is *eligible* iff: state = `queued` ∧ it is not
in backoff (now ≥ `next_attempt_at`, set by every requeue after an
infrastructure death and by the investigator route,
[§1.1](#11-taskstate); backoff confirmed 2026-12-19, schedule by cause confirmed in gap closing batch 2, G12) ∧ every dep is `done`
([§1.9](#19-deps)) ∧ every needed decision is in force ([§1.9](#19-deps); `answered` and
`defaulted` ones are) ∧ it links no goal, or the milestone of its goal has been
reached (**judgment**, F4-J3) ∧ its
area is not focused away by `focus` ([§1.6](#16-knobs); the row stays `queued` and its binding
reason is `focus`; confirmed 2026-12-19 (defaults review), J18) ∧ no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue ([§1.6](#16-knobs); confirmed: 2026-12-13 "blocks launching only"; scoped STOP 2026-12-19, round 3; a hard one holds fixers 2026-12-25, F4-J86) ∧ usage admits the row
([§1.14](#114-usage_state)) ∧ it is not on the import's unassigned list ([§1.18](#118-milestone); confirmed
2026-12-19, round 4) ∧ it links no goal, or its goal is already in progress, or
fewer goals than `goal_wip` are in progress ([§1.6](#16-knobs), [§1.19](#119-goal); the cap is
confirmed 2026-12-19, round 7b, default unlimited; applying it as an eligibility
filter with binding reason `goal_wip`, like `focus`, is confirmed 2026-12-19 (defaults review), J38). Host admission ([§1.3](#13-host_tags)) is a second, separate filter: eligible rows are
ordered, then admitted while a matching host admits them.

**Ordering (total and deterministic; revised 2026-12-19, round 8b):** (1) P0
emergency response first, pre-empting everything ([§1.5](#15-priority)).
(2) **The outranking set: "broken" and small work, before goal work**
(confirmed 2026-12-19, round 8b; user, round 8: "if its broken... that has
priority over new feature work"). The set sits **inside the maintenance lane**
(confirmed 2026-12-19, round 9: "Inside it, broken work, high-severity security
findings and small work outrank goal work"), so a row that links a goal is
never in it (confirmed 2026-12-20, J77: only maintenance-lane tasks outrank goal work; a small task linked to a goal sorts by the normal order inside its goal). A row is in the
outranking set iff it links no goal and is one of:
- a **failing signal** — red develop, a red or conflicting PR, a flaky test, a
  regressed exit check ([§1.19](#119-goal)), a failing health probe;
- a **security finding with a failing signal or `high`/`critical` severity**
  (confirmed 2026-12-19, round 9: "severity decides"); a `low` or `medium`
  finding sorts by priority in the maintenance lane, whatever its source;
- **small work** — a Dependabot patch or minor bump, or a row whose task class
  has a measured median run time under `small_task_min` ([§1.6](#16-knobs); 30 min,
  confirmed 2026-12-19, batch 7) and whose footprint names one area ([§1.4](#14-footprint)). A major-version bump is
  not small, and neither is a generated row (confirmed 2026-12-22), nor a row that was
  split off from a generated row (**judgment**, F4-J20).

Rows in the set are ordered among themselves by (4)–(8). Membership is computed
by the core each time it sorts, from structured fields — the row's source, its task
class and footprint, and the semver level of the bump in Dependabot's PR
metadata — and never read from task text (Q2). It is not stored on the row
(**judgment**, F4-J5; J35 as confirmed stored an `outranks` reason at creation); a task class with fewer than 5 measured runs is not small, the same
sample floor as [§1.3](#13-host_tags)'s reservations (confirmed 2026-12-19 (defaults review), J35).
For failing signals and security findings the set applies whatever the row's origin, and
for security findings **severity decides** (confirmed 2026-12-19, round 9; J37, replaced): a security-review
generator's `high` or `critical` finding outranks goal work although it is
generator output. Severity is a structured field the finding carries from the
scanner or the reviewing job's typed result, never read from prose (**judgment**,
J77). P0 rows are failing signals too; they sort in (1), not here.
(3) **Milestone band**: everything else, in the milestones' linear order, nearest
active milestone first ([§1.18](#118-milestone)). **The rest of the maintenance lane sorts by
priority alongside goal work** (confirmed 2026-12-19, rounds 8b and 9): a row
with no goal that is not in the outranking set sorts in the nearest active
milestone's band (confirmed 2026-12-19 (defaults review), J36: the answer says
"together with goal work" without naming a milestone band). There are no
ad-hoc rows outside the lane: the user's own requests become or join a goal
([§1.18](#118-milestone); round 9). **There is no immediate tier** (confirmed 2026-12-19, round
9; J39 resolved): until round 8b every row with no milestone sorted first after
P0 (confirmed 2026-12-13, round 2), and round 9 removed the tier.
(4) Priority P1 → P3 ([§1.5](#15-priority); verified, `fill-to-cap.py:508`
sorts by priority first); tie-break when capacity is tight: product and alert
work launches before same-priority backlog (verified, `work/README.md:85`, step
4c; not applied, since no structured field says which row is product work,
**judgment**, F4-J5). (5) **Started goals first** (confirmed 2026-12-19, round 7b): within a
priority, a row whose goal is already in progress sorts before a row whose goal
has not started; a row with no goal sorts with the started ones, except a generated row,
which sorts with the goals that have not started (**judgment**, F4-J20). Placing this
key after priority, so that "the rest of the maintenance lane sorts by priority
together with goal work" (round 8b's "other upkeep") holds literally, and the no-goal placement are confirmed 2026-12-19 (defaults review; J38). (6) No row alongside a same-file overlap, and at most
FILL_AREA_CAP rows per area ([§1.4](#14-footprint); verified there). (7) Oldest first, by
creation time (verified: `fill-to-cap.py:508`'s second key is board table
order, which is append order). (8) Task id ascending (confirmed 2026-12-19 (defaults review), J24: a last key so the order is total).
A follow-up row inherits its parent's goal and milestone (confirmed 2026-12-19 (defaults review), J10, [§1.17](#117-generator)); its own membership of the outranking set
is computed like any other row's.
**Generated work goes by its priority** (confirmed 2026-12-22: "the priority for
generated tasks will decide the prio"). A row's `origin`, the source that created it, is a
structured field. A row is *generated* when its origin is a generator other than the
planner, or when it was split off from a generated row (**judgment**, F4-J20). A
generated row outranks goal work only as a failing signal or a
`high` or `critical` security finding, never as small work. Otherwise it sorts in (3) by
its priority, P3 unless its generator's config says otherwise ([§1.17](#117-generator)).
**There is no filler band** (confirmed 2026-12-22, F4-J20). Until 2026-12-22 the rows of every
generator but the planner sorted after all other rows (J19, J33, J40), so their origin
decided and not their priority. The total order is therefore P0 → outranking set →
milestone band → priority → started goals → overlap → age → id.
The experiment's row-source ladder — alerts/red PRs/flakes → queued rows whose
wait ended → planner specs → quality work → CI measurements (verified,
`work/README.md:74-82`) — is gone (confirmed 2026-12-22, F4-Q7 A). A row is created
when its event arrives, and the order above alone decides launches. The experiment's third step, a
harvest of the last day's briefs for loose ends, is gone: **follow-ups are a
normal row source** declared in a job's typed result and created when the core
applies that result (confirmed 2026-12-19, round 4; [§1.17](#117-generator)).

**Fill mandate.** The queue may not end with eligible work, free capacity and no
stop: that is a failed tick. Every stop names one of exactly four facts — a
STOP, a pool's usage stop line (naming the pool, [§1.14](#114-usage_state)), a measured limit (citing its number), or
a named shortage of useful work after the generators
were consulted ([§1.17](#117-generator)) — as an `idle_reason`. The core computes it
on every pass, so it cannot go stale. The same reason for IDLE_REASON_STALE_H (2 h;
verified, `health.sh:1446`, T-3316), with no live attempt for as long, raises the alert
`idle` (its conditions are in
[flow 4 §6](flows/flow-04-scheduling.md#6-the-pass-the-fill-mandate-and-dry-queues)).
The `idle_reason` belongs to the pass. What holds one row is its **`binding`**
([flow 4 §1](flows/flow-04-scheduling.md#1-objects); **judgment**, F4-J15). A **measured
limit** is explicitly one of: a host/runner limit or a reservation wait (no
registered host can reserve the row's measured p90 size, [§1.3](#13-host_tags)); usage pacing
(non-P0 work at the pacing line, or slowed near it, [§1.14](#114-usage_state)); the
overlap hold or the area cap ([§1.4](#14-footprint)); or [v1] PR back-pressure (open task
PRs ≥ OPEN_PR_BACKPRESSURE 25, or conflicts + queue drops + lander exits over
BP_CONFLICTS 5, [§1.3](#13-host_tags)). A self-made cap is not a value this field can hold;
there is no code path that produces one. Rows held back by `focus` or `goal_wip`
are not eligible, so the mandate applies to the rest and the generators are
consulted when the rest runs dry; `goal_wip` is the user's knob, not a self-made
cap (J38). It still idles goal work by choice, close to the count cap the user
dropped on 2026-11-16 ("there is no hard cap anymore, just a load … based cap",
[§1.6](#16-knobs)); its default, unlimited, keeps it inert until measured.

**Write owner:** the core computes; there is nothing to write. The dashboard
([§1.16](03-context.md#dissolved-artifacts)) renders it.

## 1.3 `host_tags`

*Host tags and admission.*

*Revised 2026-12-19. The fixed slot classes of the 2026-12-13 draft (`build`,
`linux-host`, `windows-host`, `windows-host-perf`, `none`, `user`) are replaced.*

**Hosts and tags** (confirmed 2026-12-19). A host — a build box, a Windows host,
a remote workspace — **registers with the core carrying tags**. Connections to
remote workspaces and hosts are configurable and dynamic: a host can join or
leave without a code change. A task **declares the tags it requires**; it may
run on any registered host whose tags cover them. The experiment's exclusivity
rules (windows-host at most 3 at once and never alongside a perf run; a perf
run exclusive on its host) map onto the reservation ledger below: a task-class
flag `exclusive_host` reserves the whole host, and a per-tag limit such as
"windows ≤ 3" becomes a host property `max_jobs` in its registration
(confirmed 2026-12-19 (defaults review), J56).

**Admission by resource reservation** (confirmed 2026-12-19, direction). A task
is admitted to a host only if the host can reserve the task's expected
resources. The reservation size is **measured, never estimated by an LLM**: the
core records each run's peak cores, RAM and disk on its host; a task's
reservation is the **p90 of those peaks for its task class / tag set**, with a
conservative default until about 5 samples exist. The user said the mechanics
"need a good hard look" (G3); the experiment's post-12-12 answer to
self-inflicted host overload is precedent, not design: `sandbox-disk-gate.sh`
reservations with TTL and flock, per-owner lane cap 2, 3 GB/row disk accounting
(validation §A.11).

**The lease ledger, integrated with the task** (confirmed 2026-12-19, gap
closing batch 1, G3: a lease ledger, "more explicitly integrated with the tasks
that spawn the run"; **built into the MWE**, confirmed the same batch, which
overrides J52's fixed-concurrency cut). The shape below is
confirmed 2026-12-19 (defaults review; J56):

- **A reservation belongs to the job's attempt**, keyed by (job_id, attempt):
  `{host, cores, ram_gb, disk_gb, runtime_slots, charged_at}`. Every job has a
  `job_id` and an optional task link, so rowless jobs — investigator, exit
  check, planner, ingest, judge, generators — reserve and claim the same way
  (**judgment**, J69). A task's job shows its reservation on the task, which
  keeps the confirmed integration with "the tasks that spawn the run". The
  ledger is the set of active attempts' reservations; nothing else holds
  capacity.
- **The task shows its reservation from creation on**: its expected size, from
  its task class, and while it waits, its binding wait ("waiting for 4 cores /
  8 GB on tags X"), as the row's `binding` ([§1.2](#12-launch_queue)).
- **Charged at dispatch**, in the same transaction as the job and attempt
  records ([§1.13](#113-dispatch)); **released** on the attempt's end event, on a kill
  confirmation, or when the host is declared lost after HOST_LOST_MIN (10 min,
  [§1.13](#113-dispatch)) — never on the 30 s heartbeat lease alone. A host whose lease
  lapsed is `suspect`: it keeps its reservations, and nothing new is placed on
  it until a heartbeat returns (**judgment**, J69; review fix 2026-12-19, so a
  short network gap cannot double-book a host).
- **Measured peaks are recorded on the attempt** from the daemon's resource
  samples; the class size is computed from them.
- **Task class** = (job kind, area, sorted required tags). Size = p90 of the
  class's last 20 peaks once 5 samples exist, else a per-kind default (worker:
  4 cores, 8 GB RAM, 20 GB disk).
- **Admission:** the active reservations on a host plus the new one must fit the
  host's capacity times its optional load ceiling (below).
- **Waiting:** a row that does not fit stays eligible with binding reason
  `reservation`, and smaller rows behind it may pass (the fill mandate). A row
  that no registered host could ever fit raises an alert, not a silent wait.
- **P0 is not exempt** from reservation, though it sorts first: the 12-17
  overload wave was a fixer loop (verified, `PuddleDarkFactory/06-turning-points.md`
  §3, turning point 18).
- The local runtime's single slot is a `runtime_slots` entry
  (`opencode-local: 1`, confirmed 2026-12-19, batch 2, G18).

**Why not the experiment's load bands** (verified, `work/scripts/fill-to-cap.py`
at `816608f5f`): the sandbox load band (70–85 % of 40 cores), RAM floor and
pre-check lanes have held **no** build row since 2026-11-25 (`FILL_HOST_LOAD`
default `ignore`, `1b4bb55ed`, "light CI: remote sandbox is no bottleneck"), and
the per-pass batch is `FILL_BATCH` = 1000 — i.e. no batch (user 2026-11-25: "What
batch cap? There is no batch cap?"). The 2026-12-13 draft's LOAD_BAND 70–85 and
BATCH 6 were copied from stale docs; neither was the live rule at 12-12 or at `816608f5f`. Ignoring host
load produced the post-12-12 overload (load 106 on 40 cores, 1–20 GB free →
flakes → more fixer rounds; validation §A.11), which is why the core admits on a
measured reservation instead.

**Live experiment limits** (verified at `816608f5f`; history, kept as inputs to
the reservation design, not as core rules):

| limit | live value | where |
|---|---|---|
| nominal cap | CAP 100 — no hard cap since 2026-11-16; the core drops the knob ([§1.6](#16-knobs)) | `fill-to-cap.py` |
| desktop ceiling | 0.75 × cores (`LOCAL_CEILING_X`; standing order 10, 2026-12-10), PSI 80, free RAM 10 % | `fill-to-cap.py` |
| desktop ramp | a launch counts 2 cores (`FILL_LOCAL_RAMP_CORES`) for 15 min (`RAMP_MIN`); fixers exempt | `fill-to-cap.py` |
| build-output cap | 300 GB WARN / 450 GB FAIL (`HEALTH_SCRATCH_WARN_GB` / `_FAIL_GB`, `52d3a8dac`, 2026-11-18) — not 150 | `health.sh` |
| desktop disk (C:) | 25 GB FAIL / 60 GB WARN | `health.sh` |
| sandbox disk | floor 25 GB (`HEALTH_HOST_FAIL_GB`), plus 3 GB per launched row (`FILL_DISK_PER_ROW_GB`, T-3606) | `fill-to-cap.py` |

Back-pressure is not a host property: open task PRs at or over
OPEN_PR_BACKPRESSURE (25) and conflicts + queue drops + lander exits over
BP_CONFLICTS (5) in the window hold *launches*; fixer rows are exempt (verified,
`fill-to-cap.py:100-103,660-665`: holds at open ≥ 25). The values were chosen by
the orchestrator, not the user — verified as live, not as tuned. The core uses
one name, OPEN_PR_BACKPRESSURE, for what the experiment called both
`OPEN_PR_BACKPRESSURE` and `BP_OPEN_PRS`.

**A red develop holds no build row** — verified, user 2026-11-25
(`fill-to-cap.py:124-126`, `9a5bce59a`: `FILL_DEVELOP_RED` default `ignore`). The
core keeps it: the red-develop fixer is P0 ([§1.5](#15-priority)), other work keeps launching.

**No `user` class** (removed; J8). Verified by history: ~15 rows ever, nearly all
October 2026, which ended dropped, superseded by CI, or done as "formality,
settled by CI" (T-1825); and confirmed: hands-off is permanent (2026-12-19), so
there is no presence to wait for. A "needs the user" item is a decision the task
`needs` ([§1.9](#19-deps)); "the user wants the Windows host" is a scoped STOP on that host
tag ([§1.6](#16-knobs) `stop`).

**Host load ceiling — a host property** (confirmed 2026-12-19 (defaults review), J3).
The experiment's `desktop_load_pct` (75 %, `LOCAL_CEILING_X` 0.75) protected the
user's desktop while it was both the orchestrator's host and a build host. The
core runs on a server ([§0 principle 4](01-introduction.md#principles)) and hosts are tags, so a load
ceiling becomes an optional property in a host's registration (e.g. a desktop
host registers `load_ceiling_pct: 75`), not a global knob. The property's
name is `load_ceiling_pct` everywhere (registration, placement, the building
blocks). It survives next to the
reservation ledger as the factor on a host's capacity in admission (confirmed 2026-12-19 (defaults review), J56).

**Capacity detection.** A running row counts as live iff its current attempt
(that of `task.current_job`, J101) is `assigned`, `accepted` or `running`
([flow 5 §1.2](flows/flow-05-jobs-and-runtimes.md#12-attempt); J99); a row waiting on a PR or sitting in the lander holds no
reservation; a fixer for it is a row of its own (`fix_of`). The report copies the numbers from
the same computation: "N running, M eligible, K created; binding: <constraint>".

**Write owner:** the core. Required tags are row data written at creation;
hosts register through configuration; reservations are core data computed from
recorded peaks; limits are config knobs ([§1.6](#16-knobs) covers how knobs change).

## 1.4 `footprint`

*File overlap and area cap.*

*Revised 2026-12-19.* Row metadata, declared and never inferred from task text:
the **files** the row will change and its **area** tag.

**Admission rule** (verified, `work/scripts/fill-to-cap.py` at `816608f5f`;
per wave, in `launch_queue` order):

- **Hard hold on same-file overlap.** A row is held while it names, or its open
  PR changes, the same *file* as a running row or the open PR of a row that is not
  terminal (**judgment**, F4-J13) (`FILL_OVERLAP`
  default `file`, introduced 2026-12-01, `44b8ac66f`). Crates, area tags and
  keywords no longer hold; any other collision is resolved by the land step's
  merge of develop and by the fixers.
- **Per-area cap.** A row tagged with an area is held while FILL_AREA_CAP (2)
  rows of that area are already running or chosen earlier in the pass (T-3628,
  `dd33402d6`, 2026-12-17: seven concurrent `ui` landings held 3 remote-check
  lanes for over 4 h).
- Fixer rows and read-only rows are exempt from both. A row that overlaps
  nothing costs nothing; independent rows launch in any number.
- [Flow 4 §4](flows/flow-04-scheduling.md#4-the-gates) fixes the details (**judgment**, F4-J13,
  F4-J14, F4-J28): both rules compare rows of one repo, a row without an area has no cap,
  only literal paths hold, a glob holds nothing until the PR shows its files, a PR whose
  files are unknown holds every file of its repo, also while the core still opens it (F4-J49), and
  the area cap also counts rows that wait on their PR.

**Rejected history: the blast-radius budget.** The 2026-12-13 draft copied
RADIUS_BUDGET 12 with a radius cost table (1 per file, 2 per crate, 1 per area,
2 per generated file, `ceil(N/100)` per `~N lines`, UNKNOWN_RADIUS 3). In the
experiment it was **turned off on 2026-12-01** (`FILL_OVERLAP=file` ⇒
`RADIUS_BUDGET=-1`; user: "that whole blast radius thing seems like its not
working well, with arbitrary stop conditions" — one big row held 85 queued rows
behind 3 launches). Round 1's confirmation of RADIUS_BUDGET 12 (2026-12-13) was
given against that stale value and is superseded. The core has no radius budget.

**Write owner:** the core, at row creation, from the row's declared files and
area. The steward job or the user proposes fields through the UI; the core
validates and writes. Admission reads metadata only.

## 1.5 `priority`

*Priority and the total order.*

**Values:** P0, P1, P2, P3 — only these. P0 = emergency response: red-develop,
red-PR fixers and auto-fixers, which the factory reacts to before anything else
(each fixer a separate row linked by `fix_of` to the task and PR it fixes,
confirmed 2026-12-20, decision A);
P1 = finishing or answering it unblocks queued work or another P1 (most blocked
tasks first, counting what follows); P2 = adds or changes core (MWE) work, nothing
queued waits; P3 = nothing waits, the default for generated work. The board
saw three stray P4s; the core refuses the value.

**P0 membership** (J2): the tier is confirmed (user, 2026-12-13); its members are
**verified as precedence** — the experiment already treated them as
first-before-anything without the label: red-develop rows were created and
launched at once (`fix-unattended.sh:279-288`; `tick-report.py:339`), and fixers
were exempt from back-pressure, usage pacing, the overlap hold and the desktop
ramp (`fill-to-cap.py:88,98,112-114,163`). The experiment labelled red-develop
rows P1; the P0 label is new.

**The order is total** (revised 2026-12-19, rounds 8b and 9): P0 emergency
response first, pre-empting everything; then the **outranking set** inside the
maintenance lane — failing signals, security findings with a failing signal or
`high`/`critical` severity, and small work (confirmed 2026-12-19, rounds 8b and
9; defined in [§1.2](#12-launch_queue)); then the milestone band in linear order (nearest active
milestone first, [§1.18](#118-milestone)), where the rest of the maintenance lane sorts by
priority alongside goal work (confirmed, rounds 8b and 9; their place in the
nearest active band is confirmed 2026-12-19 (defaults review), J36) → priority → started goals first
(confirmed, round 7b; key placement confirmed 2026-12-19 (defaults review), J38) → overlap admission
([§1.4](#14-footprint)) → age → id. **There is no immediate tier** (confirmed 2026-12-19, round
9; J39 resolved; it was confirmed 2026-12-13, round 2, as no-milestone rows
first after P0).
The experiment's tie-break, product and alert work first, is not applied
(**judgment**, F4-J5). Generated rows sort by their priority like any other row and are
never small work (confirmed 2026-12-22). There is no filler band (confirmed
2026-12-22), and a row split off from a generated row counts as generated (**judgment**, F4-J20).
Each step's label is in [§1.2](#12-launch_queue).
Priority is a row field, never status-cell prose.

**Write owner:** the core at creation, by the row's source (red-develop, red-PR
fixers and auto-fixers → P0; alerts → P1; decision-driven rows → queued with the
priority of what they unblock, never a launch of their own; follow-up rows → the
parent's priority, confirmed 2026-12-19 (defaults review), J10). The per-source
priorities are confirmed 2026-12-19 (defaults review; J14). The MWE flows add
sources (**judgment**): known faults, ingest maintenance items and surgery bugs at
P2, and red release runs at P1 ([flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation)).
The driver and the user may change a priority with `core task set-priority` (F4-J65), and
the user also in the UI; the change is an event, effective in the next pass (F4-J6).

**Sources and the maintenance lane** (confirmed 2026-12-19, round 9). Every row
either links a goal or is in the **maintenance lane** (no goal, no milestone;
[§1.18](#118-milestone)). The lane holds operations work: alerts, fixers, red develop, flakes,
Dependabot, security findings and factory maintenance, follow-ups of such rows
(J10), and generator output with no goal. **Any non-maintenance work —
including the user's own requests — becomes a goal, or joins one, in the
current or next milestone** (confirmed 2026-12-19, round 9; the user hedged "i
think"). Which lane a new row is in is declared by its source as a structured
field — the user picks a goal or "maintenance" in the UI or the core CLI, a
job's typed result names a goal or `maintenance` — never inferred from task
text (**judgment**, J76). What sorts first after P0 is decided by the outranking
set, from the row's content ([§1.2](#12-launch_queue)).
A generator-produced row links the goal it concerns (and so that goal's
milestone) or no goal at all, as maintenance (confirmed 2026-12-19, round 7;
this revises the round-2/round-4 rule that generated rows must target a
milestone, [§1.19](#119-goal)). A follow-up row inherits its parent's goal and milestone (confirmed 2026-12-19 (defaults review), J10). Its priority decides its place beside goal work ([§1.2](#12-launch_queue);
confirmed 2026-12-22), except for a failing signal or a `high` or `critical` security
finding, which outranks (J37).
A **regression fix row** for a closed goal ([§1.19](#119-goal)) is P0 when develop is red
(the existing P0 membership) and P1 otherwise (confirmed 2026-12-19, round 7b:
"a P0/P1 fix task"; the split rule is **judgment**, reversible default, J42).

## 1.6 `knobs`

*The single-purpose controls.*

The old "standing orders" is **not** a settings section; it is dissolved. Each
order was absorbed into a default mode, a single-purpose knob here, a generator
([§1.17](#117-generator)) or a milestone ([§1.18](#118-milestone)). What remains are the genuine single-purpose
knobs. The gates read them every tick; changing one is an event, effective next
tick. Every knob has exactly one purpose and no interaction with the others.
The set below (J3) is our consolidation of "should all be absorbed" (user,
2026-12-13); each row carries its own label. Threshold knobs (RELAUNCH_MAX,
STALE_BRIEF_H, …) are config with defaults, labelled where they are defined.

| knob | was | semantics |
|---|---|---|
| `stop` | order 0 | `off` \| `on(reason, end)`. `end` is `checkable(<command or file condition>)` — the core lifts it on the first tick the condition holds — or `user(<why it cannot be checked>)`. Whether the MWE needs both is [open question 3 of flow 4](flows/flow-04-scheduling.md#open-questions). A STOP with no end is refused. It blocks launching only: a row may launch only if no STOP applies to this row (hard, or scoped to one of its host tags, its area or its task class); P0 fixers are exempt from the scoped ones and not from a hard one, and reconciling, merging and closing continue; queueing continues too (confirmed: 2026-12-13 "blocks launching only"; scoped STOP 2026-12-19, round 3; a hard one holds fixers 2026-12-25, F4-J86). **Two forms** (confirmed 2026-12-19): a **hard STOP** and a **scoped STOP** — one host tag, area or task class (e.g. the Windows host when the user wants to use it), or the scope **`landing`**, the landing hold: it pauses arming and merging while jobs keep running and launching (confirmed 2026-12-20, decision C; no new knob; [flow 6 §5](flows/flow-06-landing.md#5-arming-and-the-merge-queue)). It holds all arming and merging, P0 fixer PRs included: fixer jobs keep running, their PRs wait (**judgment**, J96, reversible default). A hard STOP holds every launch, P0 fixers, reviews and `unstick` included (confirmed 2026-12-25, F4-J86, [flow 4 §4](flows/flow-04-scheduling.md#4-the-gates)). The scope **`repairs`** holds the P0 fixers alone, which every other scoped STOP exempts (**judgment**, F4-J84). Time-boxed wind-downs are dropped: they existed because the factory ran on the user's desktop; on a server with the web UI behind the user's internal traefik that need disappears. |
| `usage` | order 1 | thresholds of [§1.14](#114-usage_state) and the reserve share — a **fixed % per window**, usable only by P0 fixers and the user's own use (confirmed 2026-12-19); the value is **10 % below the stop, on both windows** (confirmed 2026-12-19, gap closing batch 1, G1): non-P0 work paces to 80 %, P0 to 90 %. User-only: the driver may not change it (confirmed, batch 6, G36). It also holds the two `burst` values of the pacing line (**judgment**, F4-J9). No `weekly_ignore`: dropped (confirmed 2026-12-19); it inherited a stale default — weekly pacing has been on in the experiment since D-418 (verified, `fill-to-cap.py` `FILL_USAGE_7D` default `enforce`, `fe3ea9421`, 2026-12-17) |
| `focus` | order 13 | list of focused-away areas — an **eligibility filter** only ([§1.2](#12-launch_queue)): a row in a focused-away area stays `queued`, is not eligible, and shows `focus` as its binding reason; new rows in such an area are **accepted**, not refused, so ideas are not lost. Confirmed 2026-12-19 (defaults review; J3 keeps the knob, J18 fixes its meaning). The experiment's order 13 refused new rows in a paused area; the core does not |
| `goal_wip` | — (new, round 7b) | the maximum number of goals in progress at once ([§1.19](#119-goal)); a row of a goal not yet started is not eligible while the cap is reached, binding reason `goal_wip` ([§1.2](#12-launch_queue)). Default **unlimited** until measured (confirmed 2026-12-19, round 7b); the eligibility-filter mechanism is confirmed 2026-12-19 (defaults review; J38) |
| `small_task_min` | — (new, round 8b) | the median run time under which a one-area task class counts as **small work** in the outranking set ([§1.2](#12-launch_queue)); the knob is confirmed 2026-12-19 (round 8b), default **30 min**, applied only once the class has 5 runs (confirmed 2026-12-19, gap closing batch 7, runtime config) |
| `decay_flag_n` | — (new, round 8b) | the number of merged tasks built on an unreviewed defaulted decision at which it moves to the top of the driver's list as "getting expensive to undo" ([§1.8](#18-reversibility)); the guard is confirmed 2026-12-19 (round 8b), default **5** (confirmed 2026-12-19, gap closing batch 7, runtime config) |

Labels: `stop` (hard + scoped) and `usage` (pace + fixed-% reserve) confirmed
2026-12-19; the outward-action allow-list confirmed 2026-12-19 (round 3);
`release_go` removed 2026-12-20 (confirmed, J70; below); `goal_wip`, `small_task_min` and
`decay_flag_n` confirmed as knobs 2026-12-19 (rounds 7b and 8b), values as noted.
`stop` and `usage` (with the reserve) are **user-only** (confirmed
2026-12-19, batch 6, G36), and so is `focus` (**judgment**, J75: it steers what
the factory works on, which is the user's call, not tuning). The driver may tune
`goal_wip`, `small_task_min` and `decay_flag_n`, and the threshold config values
listed in its bounds table (STALE_BLOCKED_H, TURN_BUDGET,
RESULT_RESUME_MAX_TOKENS), each within that table's min and max
([06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator);
the table is confirmed, G36; the threshold rows are **judgment**, J75).
Threshold config is not a §1.6 knob; the bounds table is the one list of what
the driver may change.

**Removed knobs** (confirmed 2026-12-19 (defaults review), J3; `release_go`
confirmed 2026-12-20, J70):

- **`release_go`** (order 11: a durable go per version, with patch-retry, and a
  condition list). Removed 2026-12-20 (confirmed, J70): **the GitHub
  release-environment approval is the only go**. The factory merges every PR,
  including into `main`, and the environment approval was already the only
  owner-gated release step (verified, workspace
  `work/memory/feedback_orchestrator_merges_every_pr.md` and
  `feedback_release_go_given.md` at `816608f5f`, user 2026-12-17). **The
  factory prepares a release (tag, build, patch retries) whenever the release
  conditions hold**: every feedback row done, dropped or held with a reason;
  the integration branch green; no open task PR. The conditions are a fixed
  precondition of the release action, not a knob; the loop never waits on the
  approval.

- **`cap`** (order 3, nominal CAP 100). Verified dead: the user moved the cap 8
  times and then asked for load-based limits only (`PuddleDarkFactory/05-steering/decisions-and-steering.md`;
  `feedback_no_hard_worker_cap.md`, 2026-11-16: "there is no hard cap anymore, just a load (disk/cpu/ram/etc) based cap");
  the experiment has had no hard cap since 2026-11-16 ([§1.3](#13-host_tags)). The core admits on
  measured reservations; a count cap would be a second, overlapping limit.
- **`desktop_load_pct`** (order 10, 75 %). Becomes an optional per-host property
  in the host's registration ([§1.3](#13-host_tags)), since the core runs on a server and hosts
  are tags; it is no longer a global knob.

**Outward actions the factory may take alone** — the release boundary,
extended (confirmed 2026-12-19): tag + build releases
up to the release-environment approval (incl. patch retries), whenever the
release conditions hold (above; J70); repo settings
(rulesets, variables, workflow permissions) on its own repos; **creating new
repos**; scaling up **free** resources (open-source free tiers); and **opening
issues on repos explicitly configured as the factory's own** (confirmed
2026-12-19, gap closing batch 4, G28: the factory-feedback path,
[06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)) —
the core refuses an autonomous post to any other repo. **Paid resources are never
autonomous**; an **upstream filing** waits for the user's approval in the
upstream tab, not the decisions list (confirmed, batches 4 and 5, G13); any
other outward action is a decision ([§1.8](#18-reversibility)).

**Default modes, not knobs.** Two old orders are permanent operating modes and
are not tunable:

- **Hands-off is the default mode — permanently** (confirmed 2026-12-19: no
  present/away switch). The factory always runs; it never waits on the user and
  only slows for operational limits (usage burn, host reservation, disk,
  back-pressure). A decision that is easy to undo defaults at once, a moderate one
  after a judging pass agrees, and both are logged and can be corrected afterwards
  (confirmed 2026-12-22; [§1.8](#18-reversibility)). A decision that stays open holds
  only the rows that need it. Its desktop performance concern is a host's own load ceiling
  ([§1.3](#13-host_tags)) or a scoped STOP on that host.
- **Fill-to-cap is the default mode.** The scheduler always fills to capacity
  ([§2 flow 4](flows/README.md)); merge-queue depth is *not* a throttle — fixed in code. An empty
  queue is met by generators ([§1.17](#117-generator)), not by idling.

Orders 2 (landing hold), 4 (short tasks only), 7 (no Windows interop) and 9 (the
v0.1 night) were session-scoped and lifted; they do not become knobs. A landing
hold is a STOP with scope `landing` (confirmed 2026-12-20, decision C); an interop limit lives in host tags ([§1.3](#13-host_tags)); a
scope push is a retro proposal ([§2 flow 9](flows/README.md)).

**The UI must make every knob's current value and its effect on state visible**,
so the user can tune parameters with full information (a design requirement,
[§2 flow 10](flows/README.md)).

**Write owner:** the user, through the UI or the core CLI, and the driver within
its bounds table (confirmed 2026-12-19, batch 6, G36; its events carry
`actor=driver`, class `tune`). Every change is an event with a UTC stamp; the
core applies it at the next tick. No other writer exists.

## 1.7 `decision.hold`

*Held until T-N.*

[Flow 2](flows/flow-02-decisions.md) owns the decision states since 2026-12-22: `raised`, `open`,
`held`, `defaulted` and `answered`
([§2](flows/flow-02-decisions.md#2-states-and-transitions)). `raised` is new: the question exists and its
first entry is being drafted (**judgment**, F2-J1).

A decision in `held` names exactly one trigger task: `held_until: T-N`
(confirmed 2026-12-19 (defaults review), with J17). Open
holds only what can be answered right now; held holds the rest — there is no
"Waiting" tier inside Open.

**Transitions:** `open → answered` (an answer, one at a time, with effort and
reversibility per option; the driver answers, and only the user answers a
`fundamental` or irreversible one, confirmed 2026-12-22; for a `fundamental` one that does
not concern design **judgment**, F2-J18); `held → open` (computed: the trigger row reaches
`done` — a release *event* on the same tick, the entry refreshed from the result. A
judgment narrows this, and the user has not confirmed it: only a trigger that did its work
releases this way, and one that closed with `finished_by` or belongs to a replaced ruling
hands the hold on, [flow 2 §2](flows/flow-02-decisions.md#2-states-and-transitions), F2-J9);
`held → open` (computed: the trigger row is `dropped` — the decision returns to
`open` instead of waiting on a row that will never finish; confirmed 2026-12-19 (defaults review), J20. A trigger that left a follow-up, a duplicate or a copy hands the hold to that row, [flow 2 §2](flows/flow-02-decisions.md#2-states-and-transitions), **judgment**, F2-J9); `open → defaulted` (the gate of [§1.8](#18-reversibility): an `easy` option at once, a
`moderate` one after a separate judging pass agrees; confirmed 2026-12-22. This
narrows round 8's rule of 2026-12-19, by which every reversible default applied
straight away: "The proposed default for tasks that are somewhat
easy to undo should just be implemented straight away, no waiting 24 hours").
**J21 (DEFAULT_AFTER_H 24 h) is withdrawn**: it was a round-5 judgment that
contradicted §1.8, where the default already applied with no wait. A `held`
decision never defaults (confirmed 2026-12-22, F2-Q2 A); `open → held` (the driver defers it,
naming the trigger task — there is no `parked` decision state; confirmed 2026-12-19 (defaults review), J17, settled with flow 2); a steer of the form
"could we do X instead?" moves the decision to `held` in the same event that
queues the research row. A default that is steered stays in force meanwhile
(confirmed 2026-12-22, F2-Q3 A; not built, **judgment**, F2-J151). The commands are `core decision steer` and
`core decision defer`. A question can name its trigger itself, with `held_until` (**judgment**, F2-J144).

**Detection:** release is the trigger row's `done` transition, never a re-read of
prose. "Blocked on you" lists the `open` decisions and the defaults that the decay
guard flagged, for the driver, in two views: most blocking first (the default) and
by priority (confirmed 2026-12-22, F2-Q6;
[flow 2 §9](flows/flow-02-decisions.md#9-blocked-on-you-two-views)). In the first view the
decisions that hold the current milestone come before the count of waiting rows. That key
is a **judgment** (F2-J14) and changes the confirmed order. The alert for an uncarried answer,
ANSWER_STALE_MIN (60 min; verified, `health.sh:991-1008`, T-1586; J7), has nothing
left to catch, because an answer and its rows are one transaction.

**Write owner:** the core. The drafter job proposes the entry; the answer arrives
as an event from the driver or the user; the core applies and logs it.

## 1.8 `reversibility`

Two levels. Per option, every non-simple decision states effort and
`easy | moderate | fundamental` with a why — the entry is refused without
it.

**The grade of the recommended option gates the default** (confirmed 2026-12-22;
[flow 2 §5](flows/flow-02-decisions.md#5-the-default-gate)). **The gate is shut for now**: until the user
allows it, no default applies, and each decision below waits for a person
([F2-J135](flows/flow-02-decisions.md#13-judgments-introduced-by-this-flow)).

| recommended option | what happens |
|---|---|
| `easy` | the default applies at once |
| `moderate` | a separate judging pass, never by the drafter. If it agrees, the default applies. If it disagrees, is unsure or fails, the decision stays `open` for the driver, or for the user if the judge rated it `fundamental` or irreversible |
| `fundamental`; also when the judging pass rated the decision so, or the driver marked one so that the factory graded lower | stays `open` for the user, and the driver brings it to them. It sets the direction (confirmed 2026-12-22 for design decisions; for every `fundamental` one **judgment**, F2-J18) |
| the decision is irreversible: an option of any draft has a class, the judging pass rated it so, or the driver marked it so (**judgment**, F2-J15) | stays `open` for the user, and the driver brings it to them |

No kind of decision is an exception: redesigns, second redesigns and design
decisions are graded and judged like any other (confirmed 2026-12-22). At decision
level, one classification still separates what can be undone from what cannot:

The three-value scale and the earlier rule, reversible ⇒ default, are verified
(`work/README.md:88`; `work/memory/feedback_decision_steering.md`, user
2026-10-07). **A structured undo plan** is required for every defaulted
decision (confirmed 2026-12-19, defaults review, J15 changed: it replaces the
earlier "rollback command"): the drafter records the PRs, config and knobs that
reverting the default touches, plus the tasks that would undo it. If the user
later overrides the default, **the core creates those revert tasks** — queued
rows, never a launch of their own ([§1.5](#15-priority)).

- `reversible` — an undo plan is recorded. The core applies the
  recommended default as the table above says, with no waiting period (J21's 24 h
  wait withdrawn, [§1.7](#17-decisionhold)), logs the decision in `defaulted` with its undo plan, and
  work proceeds; correction later. Defaulted is a revisit list, never a block.
- `irreversible` — any option is outward-facing or cannot be undone (that one
  such option is enough is **judgment**, F2-J4), or the judging pass or the driver
  found the decision irreversible. That is never cleared, and it suspends a default that is
  in force (**judgment**, F2-J15).
  The list: filing upstream, spending
  money or using **paid resources** (never autonomous; confirmed 2026-12-19,
  round 3), deleting user data, security-model changes, and credentials
  (confirmed 2026-12-19 (defaults review; J15), drawn from the experiment's separate credentials rule,
  `work/README.md:185-190`, not from the 10-06 list in
  `work/memory/feedback_autonomy_overnight.md:15`). **Creating new repos is not
  on this list**: the factory may create repos alone (confirmed 2026-12-19,
  round 3; [§1.6](#16-knobs) allow-list). The decision waits for the user; the scheduler
  routes around it (principle 5 — the loop never stalls on it).
  **What counts as paid** (clarification of 2026-12-24; the user has been told of it and has not
  confirmed it; **judgment**, F2-J44): the runs and builds that carry an option out do not. A dearer
  model, a larger machine, a higher limit on spending or a new paid service for the factory does.
  **Filing upstream** stays irreversible, but it is not posted as a decision:
  each filing (an issue or PR on a project we do not own) is drafted, linked to
  the fork patch it concerns, and waits for the user's approval in a separate
  **upstream tab** of the UI, which has its own flow (confirmed 2026-12-19, gap
  closing batches 4 and 5, G13). Fork patches and rebases proceed without
  approval ([06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking)).

**Reversibility decays; the decay guard** (confirmed 2026-12-19, round 8b). The
user, round 8: a decision that blocks much work is higher priority, but once
work builds on its default it becomes harder to undo. The guard **flags, it
never pauses**: the core counts the merged tasks built on each defaulted
decision; once an unreviewed default's count passes `decay_flag_n` ([§1.6](#16-knobs);
**5**, confirmed 2026-12-19, gap closing batch 7, G27), it moves to the top of the driver's list as "getting expensive
to undo". Nothing pauses and nothing waits. *Built on* means a `done` row whose
`needs` names the decision, plus every `done` row that depends on such a row
through `deps` ([§1.9](#19-deps)), counted once each (confirmed 2026-12-19 (defaults review), J41). Keeping or reversing the default clears the flag.

**Detection:** the classification is a field the drafter job writes; the core
refuses to log a `defaulted` entry without an undo plan (J15), and refuses to
default anything `irreversible`, `fundamental` or `held`, and anything `moderate`
without the judge's `agree`. The built-on count is computed every
tick from the dependency graph; the flag is a UI ordering, not a state.

**Write owner:** the drafter job proposes. The driver answers open decisions that are not
`fundamental` or irreversible, and overrides defaults, as events with `actor=driver`
(confirmed 2026-12-22; this widens J75, which let it override defaults only).
**Only the user's token answers a `fundamental` or irreversible decision** (the rule
confirmed 2026-12-22; the token check **judgment**, F2-J4; its reach over every
`fundamental` one **judgment**, F2-J18). The driver cannot withdraw such a decision either,
nor answer or withdraw one that is still being rated, and it stays open when its task or
goal ends (**judgment**, F2-J19;
[flow 2 §8.1](flows/flow-02-decisions.md#81-every-path-that-could-settle-a-decision)). The core owns the state and the
gate. Every verdict of a judging pass is stored with its reason, and the driver can
flag it ([flow 2 §1.4](flows/flow-02-decisions.md#14-judgment-record)).

## 1.9 `deps`

*The dependency graph.*

Every wait is an edge, stated once as data: rows carry `deps` (task → task) and
`needs` (task → decision); decisions carry `held_until` ([§1.7](#17-decisionhold)). Waiting is
computed, never stated: for scheduling, a row is *waiting* — never `blocked`,
which is a typed hold ([§1.1](#11-taskstate)) — iff any dep is not `done`, any needed decision
is not in force, or the milestone of its goal is not reached
([flow 4 §2](flows/flow-04-scheduling.md#2-waiting-filters)). In the MWE an edge moves
when its task closes with `finished_by`, is a duplicate, or belongs to a replaced
ruling. Any other dropped dep raises the alert `dep-dropped`, and the edges that the core
makes to undo a ruling are met when the task ends, whatever the outcome (**judgment**,
F4-J19). A decision is **in force** when it has a ruling, from an answer
or a default, that is not suspended ([flow 2 §1.1](flows/flow-02-decisions.md#11-decision); **judgment**,
F2-J1). A `defaulted` decision is in force, and so is one `answered` with an option. So is
a `held` one whose default was steered. A default is suspended, and not in force until the
user's answer, once the decision turns out `fundamental` or irreversible (F2-J8, F2-J15,
F2-J18). When a decision closes with no option, the needs on it are removed
(F2-J10). There is no "blocked on D-x" prose; a wait named in prose without an edge is a defect the core flags.

The graph is checked every tick: a cycle is a refusal — no row in a cycle is
eligible, and the cycle is reported with its members (**judgment**, J73, follows from
this definition; as [flow 1 refusal 8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic)).

**Write owner:** the core at row creation; user and steer events may add edges
through the UI.

## 1.10 `model_tier`

The core is not pinned to a runtime, so the vocabulary names capability tiers,
not model names. **Tiers:** `mechanical` (bounded tasks with a mechanical success
check), `standard` (the default), `complex` (hard implementation and diagnosis),
`frontier` (research, measurement design, architecture, decision-detail). The
**tier → model mapping is user-managed runtime config**, never hardcoded in the
core: the user maps each tier to a concrete model per runtime, and may change the
mapping at any time during the factory's life (the tiers themselves can evolve
too). For orientation: **Fable is an Anthropic model tier above Opus** (2026-12);
the experiment's Haiku/Sonnet/Opus mapping was one such user configuration
(lessons §14.2), not a core assumption.

**Fixed job-kind → tier map, in code** (J5). The tier abstraction is confirmed
(user, 2026-12-13); the map is **verified** from the user's worker-model rule
(`work/memory/feedback_worker_model.md`, user 2026-10-06/08: Haiku = mechanical,
Sonnet = default, Opus = deep work) and per kind from the experiment:
resume-check and brief-check → `mechanical` (Haiku, `work/README.md:268`);
worker, fixer (Sonnet), steward, retro, principles reviewer → `standard`;
investigator (Opus, `fix-unattended.sh:228`), planner (Opus,
`work/README.md:77-79`), decision-drafter → `complex` (it writes the detail doc
too, F2-J3); **`ingest`** (an input
document → proposed goals, [§1.19](#119-goal)) → `complex` (confirmed 2026-12-19 (defaults review), J29: a new kind with no experiment precedent, placed with the planner it
feeds); the **agent exit check** → `complex` (confirmed 2026-12-19, gap closing
batch 3, G25); research, architecture,
measurement design → `frontier`. The MWE flows add, as **judgment**:
`quality-review` → `standard` (F11-J10), and `judge` by mode, `decision-default` →
`complex` and `duplicate` → `standard` ([flow 2 §1.4](flows/flow-02-decisions.md#14-judgment-record)). The experiment's follow-up
harvest (Sonnet) is no job kind here: follow-ups come from typed results
([§1.17](#117-generator)). **Never `mechanical` for product landings, diagnosis, measurement,
research, design, decision docs, or fork/upstream work** (verified, the user's
rule verbatim, same file). Sweeps run as a `standard` lead verifying every
`mechanical` helper's findings (the experiment: 58 % of findings were false
positives on large units; same file, T-352).

**Rotation rule** (verified but lapsed: the rule is the experiment's, but
`model-runs.tsv` has no row after 2026-11-12): for a kind with fewer than five
recorded results per concrete model, alternate models inside the tier policy; no
model change on fewer than five per cell; a model report goes to the user after
ten closed workers per kind. The core records every run, so the rule cannot
lapse silently. Polling and waiting are never a model of any tier — they are core
code.

**Comparison mode** (the user's idea, concept confirmed 2026-12-19, rounds 6 and
6b): one task runs on two runners at once and a higher-tier judge compares
them, so that promoting a model to a tier is gated on evidence. The judge's pick
lands, or the judge blocks both; comparison is opt-in per job kind and candidate
model, with a configurable share until 5 samples per cell (confirmed). **A
double block goes straight to an investigator** (confirmed 2026-12-19, gap
closing batch 7, G19). The rest is confirmed 2026-12-19 (defaults review; J59): a
run with red CI or an invalid result loses without a judge; the judge runs
blind, one tier above the higher runner (capped at `frontier`); the rubric is a
typed result covering correctness, scope (the diff inside the declared
footprint), test evidence and the brief; comparison runs only while the
subscription pool is `ok` ([§1.14](#114-usage_state)), and otherwise the task runs once; each
run takes its own reservation, the pair is admitted as a unit, and neither PR is
armed until the pick.

**Write owner:** the core owns the job-kind → tier map (code) and the rotation
state (core data). The runtime adapter only maps tier → concrete model from the
user's config; the mapping is runtime config, not core vocabulary
([D-rt](decisions/D-rt-agent-runtime.md)).

## 1.11 `turn_budget`

*Turn budget and checkpoint.*

Engine-counted, never worker-self-counted: the experiment's nudge fired at turn
262 and 165 because the worker counted its own turns with no meter. The runtime
stream is the source of truth; the core counts turns and tokens per job. Counting
on the engine side is confirmed 2026-12-19 (defaults review; J7) — the experiment never did it; the failure of
self-counting is the verified part.

**Knobs:** TURN_BUDGET (75; verified and confirmed, D-180, user 2026-10-23),
TURN_CEILING (150; verified, `work/README.md:266`), TOKEN_BUDGET per kind
(runtime-reported). **Fallback:** a runtime that cannot report a uniform turn
count is budgeted on tokens only (TOKEN_BUDGET), and the checkpoint directive is
issued on the token budget instead — the core stays runtime-agnostic ([§2 flow 5](flows/README.md)).

**Checkpoint directive:** the core's one message to a run that is past its budget. It asks
for a handover. **Handover:** the run pushes its step, writes the brief and ends with
`outcome: checkpoint`, and a new run goes on from there
([flow 5 §8.2](flows/flow-05-jobs-and-runtimes.md#82-the-checkpoint-directive-mwe)). Only a kind
of job with that outcome is asked, so a `review` is not (**judgment**, F5-J100).

**Rules:** at TURN_BUDGET the core issues the checkpoint directive — finish the
step in hand, write the brief, run the resume-readiness check (a `mechanical` job
reading only the brief; not built yet), and end with the typed result `outcome: checkpoint`;
there is no text marker (**judgment**, F5-J21). The core treats that result as
a *planned death*: a fresh relaunch from the brief, not counted
against RELAUNCH_MAX. Past TURN_CEILING or the token budget, the lander finishes
the landing; no job is ever resumed ([flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume); verified, traps
`resumed-checkpoint`), except the one bounded result resume below.

**Detection:** the core counts from the runtime stream, which the adapter only
reports ([D-rt](decisions/D-rt-agent-runtime.md)); a job past its budget
that a ceiling ends dies `budget-exceeded`, which counts
([§1.1](#11-taskstate)), and is relaunched fresh. A valid result past the budget, such as
a `finish`, stands (**judgment**, F5-J104).

**The one bounded resume: a missing result** (confirmed 2026-12-19, gap closing
batch 2, G7). The never-resume rule is about carrying a long, checkpointed
session over (refusal 9). A result is first repaired **inside the live run**:
`claude -p --json-schema` retries on its own (native in-run retries, confirmed
G7) and returns the result as `structured_output`, and OpenCode's `submit_result`
tool on the daemon's MCP server returns the validation errors to the agent,
which resubmits. If a run
still ends without a valid typed result and its session is under
RESULT_RESUME_MAX_TOKENS (a knob), the host daemon resumes that session **once**,
with only "submit your result: <errors>" and a cap of 3 turns. Otherwise, or if
that fails, the run is a death with cause `invalid-result` ([§1.1](#11-taskstate)), and the task
is relaunched fresh with the errors as a hint. The knob's default — 100k tokens,
well under the 480k and 640k sessions that made resuming costly (T-757, T-860)
— is confirmed 2026-12-19 (defaults review; J58).

**Write owner:** the core.

## 1.12 `carried_by`

The ruling of every decision, from an answer or a default, carries `carried_by`:
the thing that implements it — `tasks [T-…]`, `doc <path>`, `superseded by D-m`,
`work-only` (the option creates no rows), or `withdrawn` (closed with no option;
**judgment**, F2-J10) ([flow 2 §6](flows/flow-02-decisions.md#6-carrying-a-ruling-out)). A decision cannot be logged without it: the log write is refused
otherwise (confirmed 2026-12-19 (defaults review; J13), as [flow 1 refusal 12](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic)). Carrying is part of the answer event: answer → log entry with
`carried_by` → the named rows are queued (a decision creates queued rows, never
launches — [§1.5](#15-priority)).

**Detection:** the core checks the field at log time. An uncarried answer cannot
exist, since the ruling and its rows are one transaction ([§1.7](#17-decisionhold)).

**Write owner:** the core; the answer arrives as an event from the driver or the user.

## 1.13 dispatch

*`run:` vs `do:`.*

Every scheduler output line is one of exactly two kinds:

- `action` — a deterministic command the core executes itself (a script, a git
  call, a state write). No judgment, no model.
- `job` — a dispatch to a runtime: brief in, typed result out.

The split *is* the core's dispatch rule: the core never judges; every judgment
is a job kind with a typed result schema (the fixer's verdict, the investigator's
root cause, the reviewer's pass/block/notes). A typed result is the only way a
job changes state ([§1.1](#11-taskstate)). This replaces the tick's ACTIONS list: the core
executes the `run:` lines itself and dispatches the `do:` lines as jobs; the
report is rendered from state, never written from a session's memory. Every
item of the experiment's LLM `do:` surface maps to an action, a job kind, a
generator or the host daemon, or dissolves (G10 closed 2026-12-19; the table is
in [03-context.md](03-context.md#the-orchestrators-llm-surface-mapped)).

**How a job reaches a host** (confirmed 2026-12-19, gap closing batches 2 and 7,
G17). The tick places and reserves the job ([§1.3](#13-host_tags)); the host's agent daemon
claims it over its **gRPC bidirectional stream** to the core, **at most once per
(job, attempt)**. Only the core creates a new attempt, and only after the old
one is declared dead, so a crash cannot cause a duplicate dispatch. Every job
has a `job_id` and an optional task link, so jobs with no row — investigator,
exit check, planner, ingest, judge, generators — are claimed and reserved the
same way (**judgment**, J69). **Briefs** are written through the daemon-local
MCP tool `brief_update` on every runtime. **Results** arrive per runtime:
`claude -p` returns its result through `--json-schema` as `structured_output`
(native in-run retries, confirmed G7; verified, round 10); OpenCode calls the
daemon MCP tool `submit_result`. The daemon **normalises both into one result
message** to the core (review fix 2026-12-19, following the round-10 research),
so the core sees one surface. A host silent for 10 min (HOST_LOST_MIN) is
lost: its jobs die as infrastructure deaths ([§1.1](#11-taskstate)) and their reservations
are released then, not at the 30 s lease ([§1.3](#13-host_tags)). The job's GitHub access is a
short-lived installation token the core mints per job, limited to the one repo
with contents:write (plus `workflows` only when the task's declared footprint
includes `.github/workflows`; confirmed 2026-12-20, decision D), used only to
push the job's branch; the core opens and
updates the PR from the daemon's branch report (confirmed 2026-12-19,
walking-skeleton design points; [02-constraints.md](02-constraints.md#github-credentials)). The protocol is in
[06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon).

**Write owner:** the core.

## 1.14 `usage_state`

*Stop, soft landing, judge, pace + reserve.*

*Revised 2026-12-19; the feed source revised 2026-12-20 (the usage probe,
below).* One state machine, all code. Samples: the account's 5 h and 7 d usage
feed from the **usage probe**, one sample every USAGE_PROBE_MIN (below) — and
the runtime's limit errors, which outrank the feed (below).

**States** (exhaustive, evaluated in this order): `stop` if a limit error is in
force or either window ≥ USAGE_STOP_PCT; else `stale` if no fresh probe sample
exists — none recorded, or the newest older than USAGE_FRESH_MIN (no verdict;
the UI says so; confirmed 2026-12-20, below); else `judge` if the 5 h window ≥ USAGE_JUDGE_PCT;
else `ok`. The 7 d window below the stop line is governed by pacing (burn rate,
below), never by `judge` (verified: the experiment's rule — 70 % is a 5 h judge
level only, never a cap on the week; `usage.sh:14`, T-619; 02-protocol lessons). Thresholds are the knobs USAGE_STOP_PCT (90) and
USAGE_JUDGE_PCT (70) (confirmed 2026-12-13, round 1); 70 % is never a cap on the
week — the state machine has no other input, so a self-made threshold is
impossible (the 2026-10-26/27 idle night).

**Pace across the window** (confirmed 2026-12-19; the line **changed 2026-12-22**).
The user: "burn rate pacing does not mean a 5h window has 20% per hour, just that
starvation should be avoided". So the line starts at a burst and rises to the 80 %
ceiling: `line = burst + (80 − burst) × elapsed share`, with a burst of 40 % for the
5 h window and 20 % for the 7 d one. At the line no non-P0 work launches. Over 85 %
of the line, launches are slow: 2 non-P0 attempts per pool in any 30 min
([flow 4 §5](flows/flow-04-scheduling.md#5-usage-pacing); **judgment**, F4-J9, F4-J10).

*History, superseded:* the burn rate per window was used ÷
elapsed share of the window. Projected over 100 % ⇒ launch nothing; over
BURN_HALF (85 %) of the pacing line ⇒ at most PACE_SLOW_ROWS (2) rows per pass
(verified, `fill-to-cap.py:104-122` `USAGE_SLOW_PCT` 85 / `PACE_SLOW_ROWS` 2, at
`816608f5f` and `27b7887b1`; the 2026-12-13 draft's "half a batch" assumed a batch that does not
exist).

Both windows pace; the 7 d window gates like the 5 h one — there is no
`weekly_ignore` ([§1.6](#16-knobs)). These gate *within* a state; fixer rows for a red PR or
red develop are exempt (verified, same file).

**Reserve** (confirmed 2026-12-19). A fixed share of each window is held back
for the user's own interactive use and for P0 fixers; other work paces against
the window minus the reserve. The reserve is a **fixed % per window**, a knob
(`usage`, [§1.6](#16-knobs)), usable only by P0 fixers and the user's own use.

**Reserve value: 10 % below the stop, on both windows** (confirmed 2026-12-19,
gap closing batch 1, G1). Non-P0 work paces against USAGE_STOP_PCT − reserve =
**80 %**; P0 may run up to the stop, **90 %**; above the stop no job launches, so
the top 10 % is the user's. The 80 % line is **pacing**, not a state: between
80 % and 90 % the pool stays `ok` or `judge`, and pacing applies a per-priority
ceiling within that state — 80 % for non-P0 work, 90 % for P0 (review fix
2026-12-19; the values are confirmed, G1). "The usage stop line" always names
its pool: it is the pool's USAGE_STOP_PCT, or its limit error. This fits Q5: P0 never runs past the stop, and a P0
row created under `stop` waits for the reset. **Only P0 uses the reserve** —
there is no knob for other exempt classes (G5 closed: it follows from round 3).
The driver's usage counts as the user's own, inside the reserve: the core cannot
pace an outside session (confirmed, batch 6, G36).

**Effects:** `ok` — full launch. `stale` — the subscription pool launches no
new job, P0 included, and running jobs continue (confirmed 2026-12-20, below). `judge` — small and standard work may start;
`frontier`-tier work waits for the window (verified, the experiment's
usage rule: JUDGE = "small tasks only", `usage.sh:10,60`; "long work" has no
structured definition and is not applied, **judgment**, F4-J12). `stop` — launch no new job on
that pool (below: one pool per runtime),
but a *soft landing*: every started task carries to the end, including fix rounds,
relaunches and closers; ticks only reconcile, merge and close. A brand-new P0
fixer row created during `stop` is created and queued, and launched on reset
(confirmed 2026-12-13, Q5).

**Reset and resume** (confirmed 2026-12-19). On a limit hit the core reads the
**reset time from the runtime's limit error** and resumes automatically at that
time — no human step. In the experiment nothing restarted the loop after a
weekly reset: 78.5 h, 80.1 h and 103 h blackouts (11-28, 12-05, 12-12) were a
weekly limit followed by no restart (verified, validation §A.1–A.2: 12-12 HTTP
429 "You've hit your weekly limit · resets Dec 15, 5pm"). **A stale or lagging
usage feed is never trusted over a limit error**: on 2026-12-12 the feed lagged
about 5.5 h behind the real limit (confirmed 2026-12-19; puddle-workspace `.scratch/watchdog/log` and `headless.log`: the headless attempt hit the weekly limit at 16:04Z on 2026-12-12 and `usage.sh` first reported the stop line at 21:29Z; verified in the 2026-12-19 survey).

**One usage pool per runtime** (confirmed 2026-12-19, gap closing batch 1, G2;
this narrows the global "launch no new task" of `stop` above). Usage state is
computed **per pool**, and a job is admitted only if its runtime's pool admits
it. The subscription pool is **windowed** (5 h / 7 d, the states above); a
subscription `stop` blocks only subscription jobs. The local Qwen pool is
**availability**: it admits while the daemon's probe reports the runtime
available and its single slot is free, with no window and no budget beyond each
job's TOKEN_BUDGET (confirmed, batch 2, G18). So local jobs keep running while
the subscription is in `stop` — usage blackouts were the experiment's biggest
loss.

**Where the samples come from** (confirmed 2026-12-19, G30 closed: each core
instance reads usage **from its own daemons**; the sources **revised
2026-12-20**: the usage probe and the job streams, both confirmed). There is
no headless usage command (verified absent, round 10), and
`rate_limits.five_hour` / `rate_limits.seven_day` (`used_percentage`,
`resets_at`) reach only an interactive session's status line, only on Pro, Max
and Ultra plans, and only after the session's first API response (verified,
docs, 2026-12-20). So **one host daemon supervises the usage probe**: an
interactive `claude` session in tmux whose status line writes
`~/.claude/usage.json`. Every USAGE_PROBE_MIN (default 10 min) the daemon clears
the probe's context and sends it a cheap prompt so the numbers refresh, then
ships the new sample to the core as a `usage.sampled` event; it restarts a dead
probe itself (confirmed 2026-12-20). Which daemon runs the probe, the event
shapes and the restart rule are in [flow 5 §1.6](flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime)
(**judgment**, J97). **Job streams are the second source** (confirmed
2026-12-20, "if the runs actually returned the windows we should just use
them"): a `claude -p` run's `rate_limit_event` carries both windows once per
run (verified, fixtures, 2026-12-20), and the daemon ships it as a
`usage.sampled` with source `job-stream`, which renews freshness like a probe
sample; the fields are undocumented, so the probe stays (**judgment**, J102).
Limit errors come from the job streams too. There is no broker (declined).

**A stale feed is a hard fail** (confirmed 2026-12-20, "probe only, hard fail";
this replaces J55's "pace on the last sample for 30 min, then P0 only"). If no
fresh sample arrives within USAGE_FRESH_MIN (default 2 × USAGE_PROBE_MIN =
20 min), the subscription pool is `stale` and **launches no new job, P0
included** (excluding P0 is the record's reading of "hard fail"). Running jobs
continue, and the user is alerted. Local runtime pools are unaffected. There is
no estimation fallback: the pool leaves `stale` only on a fresh sample, or
moves to `stop` on a limit error.

**Two core instances on one account** (confirmed 2026-12-19, round 8d). The
factory-factory ([06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path))
and the puddle factory each pace on the **account-wide** usage and are unaware
of each other. Accepted risk: overshoot or oscillation, since both react to the
same numbers. Mitigation: conservative, damped pacing per instance
(confirmed 2026-12-19 (defaults review), J46). Each instance reads usage from its own daemons (above; G30
closed). The reserve for the user's
own use now also covers the user's interactive build sessions on factory-core
(round 8), if they run on the same account (**judgment**, J74: an inference; the
driver's usage inside the reserve is confirmed, G36).

**Write owner:** the core.

## 1.15 `brief`

*The job's only durable state.*

A required schema the job runner renders into the job prompt and the job updates
as it works. Fields: `Started`, `Updated` (UTC from the runtime, never a
placeholder), `Worktree/branch`, `Target dirs`, `Done`, `Decisions` (each with
the rejected option and why), `Dead ends` (each with evidence: command, log line,
file:line), `State` (head sha, pids, PR), `Verified` (each with the command that
showed it), `Assumed` (each with the one command that would check it), `Open
questions`, `Next step` (an exact command), `Finished` (at close). BRIEF_MAX_LINES (40): an over-long brief raises a
**warning**, not a refusal — one line per item, evidence is a command or a path,
never a pasted log. Confirmed 2026-12-19 (defaults review; J13): the experiment never
enforced a cap — README says "about 40 lines", while the brief-check prompt says
"under ~200 lines" (`work/README.md:808`); a hard refusal has no precedent. One technical exception
(**judgment**, F5-J92; the user may change it): a brief has at most 256,000 bytes. An update over
that is refused with a reason, a result never is, and what the next run goes on from is kept. A rejected option and a dead
end are required: they are the two facts a successor most often re-discovers at
full price.

**Detection:** brief missing on a running row = alert; `Updated` older than
STALE_BRIEF_H (3 h) = alert, never a relaunch ground (confirmed 2026-12-13, Q2;
[§1.1](#11-taskstate)); a brief running over BRIEF_UPDATE_MIN
(60 min) missing the resume fields (`Decisions`, `Dead ends`, `State`,
`Verified`, `Assumed`, `Open questions`, `Next step`) = alert; the resume-
readiness check ([§1.11](#111-turn_budget)) judges truth, the field check judges labels.

**Where briefs live** (confirmed 2026-12-19): in the **core store**. Workers write
their brief through a core API/tool — the daemon-local MCP tool `brief_update`,
on every runtime ([§1.13](#113-dispatch)); git holds only code; workers push only PR
branches. (In the experiment, workers pushed briefs to git themselves,
`push-brief.sh`.)

**Write owner:** the core stamps the system fields — `Started`, `Updated`,
`Worktree/branch`, the head sha in `State`, and `last_failure` — from recorded
events; the job writes every other field of its own brief through
`brief_update`; the core reads and validates it; nobody else writes it
(**judgment**, J82; [flow 5 §6](flows/flow-05-jobs-and-runtimes.md#6-the-brief-api)).
A brief is keyed by task; in comparison mode [v1] each runner job has its own
brief and the judged winner's becomes the task's (J82).

## 1.16 dissolved artifacts

The LLM-session artifacts and their mechanical replacements are defined in one
place: [03-context.md — Dissolved artifacts](03-context.md#dissolved-artifacts).

## 1.17 `generator`

*The factory makes its own work.*

The factory never idles with an empty queue. When the eligible set runs dry
([§1.2](#12-launch_queue)), **generators** produce new work instead of stopping. A generator is a
**config item, not code**: the user configures which generators run. Its fields are
`id`, `kind`, `enabled`, `cadence`, `priority` and `goal_rule`
([flow 11 §1.2](flows/flow-11-generators-goals.md#12-generator); confirmed 2026-12-22, F11-Q2 and Q3).

**The MWE has two generators** (confirmed 2026-12-22, F11-Q1 B): the planner and a
daily quality review. Security review, e2e growth and user-defined generators are
[v1]. **There is no limit on a generator's open rows** (confirmed, F11-Q2
follow-up). The user wants no duplicates instead: an exact key from structured
fields drops them, and near matches get a judging pass
([flow 11 §4](flows/flow-11-generators-goals.md#4-duplicates); the mechanism **judgment**, F11-J11).

**Default set, enabled (ships with the core)** (confirmed 2026-12-19, round 4;
J4): the **planner** (decomposes the active milestone's goals into tasks, and
may add tasks to an open goal — [§1.19](#119-goal); confirmed 2026-12-19 (defaults review), J28; it may also propose goals, confirmed 2026-12-19, round 7, through the ingest
flow, round 8b); **quality
review** (a review's findings turned into fix rows); **security review** (a scan's
findings turned into fix rows); **e2e-test growth**. The user enables, disables
and adds generators through the UI. Each generator emits real tasks with the
normal lifecycle ([§1.1](#11-taskstate)), footprint ([§1.4](#14-footprint)) and gates ([§1.3](#13-host_tags)); they are not a
special class. **A generated task links the goal it concerns, or no goal**
(confirmed 2026-12-19, round 7): with a goal it takes that goal's milestone;
without one it is in the maintenance lane and sorts by its priority
([§1.2](#12-launch_queue)).
The planner's rows always link a goal, since they decompose one (J28). This
**revises** the round-2/round-4 rule "every generated task targets a milestone —
default: the active one" (confirmed 2026-12-19, rounds 2 and 4), which is
superseded. A generated row that declares a milestone without a goal is refused
(confirmed 2026-12-19 (defaults review), J32): it is neither of the two allowed
shapes. Since round 9 the same refusal applies to every row, not only generated
ones ([§1.18](#118-milestone)).
Evidence (verified): the planner reported the spec drying up on 12-18 (T-3634),
which is what a generator config must handle; quality review ran 7 times as a
prose order and then faded (`quality-review.tsv`, last row 11-12) — as a
generator it is scheduled by code, so it cannot fade; security review and e2e
growth were never recurring sources in the experiment.

**Follow-ups are not a generator** (confirmed 2026-12-19, round 4: "Tasks being
created from followups in task results is one of the normal ways tasks are
created"). A job's typed result schema carries a structured `follow_ups` field;
when the core applies the result it creates one row per entry, carrying the
parent's id and context. Nothing scans briefs for loose ends. A follow-up row
**inherits its parent's goal, milestone and priority** (confirmed 2026-12-19 (defaults review), J10; the goal is added in round 7), and in the MWE its `needs`, its `rulings[]` and the rulings it ran with (**judgment**, F2-J16, F2-J17). The experiment instead ran a follow-up harvest job over recent
briefs — 29 times (`work/README.md:77`, T-3316) — the prose workaround this
field replaces.

**Firing rule: a cadence per generator, plus a dry queue** (confirmed
2026-12-19, defaults review, J4 changed; the config shape is flow 11's). Each
generator has **its own cadence and default priority** — for example security
review weekly, quality review daily, the planner whenever a milestone has no
open goal — and **also runs when the queue is dry**: it is consulted when the
launch queue is empty after the normal eligible set is computed, and again
whenever capacity frees up and the queue is still empty. A generator with no
priority in its config defaults to P3 (**judgment**, keeps the earlier P3 default
as the fallback). A dry-queue run waits at least DRY_MIN_INTERVAL (6 h) after the
last one (confirmed 2026-12-22, F11-Q4). **The priority
of a generated row decides its place beside goal work** (confirmed 2026-12-22, "Priority
decides"; [§1.2](#12-launch_queue)). At the default P3 it comes after P1 and P2 work. A
failing signal, or a security finding with a failing signal or `high`/`critical`
severity, outranks goal work (confirmed 2026-12-19, round 9: "severity decides"; J37
replaced). Small generated work does not. The user can raise a row's priority (J4). The
filler band is gone (confirmed 2026-12-22, F4-J20; it replaces J19 and J33). The planner's
rows take the priority of what they serve (P2 for MWE/core work; confirmed 2026-12-19 (defaults review), J14).

**Planner-proposed goals follow the ingest flow** (confirmed 2026-12-19, round
8b), [§1.19](#119-goal). When a goal's exit check fails, the planner **re-plans the goal**
(confirmed 2026-12-19, round 7b; [§1.19](#119-goal)).

**Restraint:** a generator emits only work that is genuinely useful and bounded;
the retro ([§2 flow 9](flows/README.md)) reviews generator output and can propose retiring or tuning
a generator.

**Write owner:** the user configures generators through the UI (events); the core
runs the configured generators and creates the rows they emit.

## 1.18 `milestone`

*The roadmap as a first-class object.*

A milestone is a named roadmap goal the user defines — for example "next release,"
"before v1," "after v1," or a version like "v0.3." The experiment had a roadmap
(`docs/plan/roadmap.md`) but could not pin it down in the agent loop; the core
makes the milestone a first-class field so roadmap work is computed, not prose.

**Shape:** milestones are a **linear sequence** — next release, before v1, after
v1, a version like "v0.3" — each with a name, an optional target (a checkable
condition or a date; [v1]), and the goals that make it up. **A milestone consists of
goals** ([§1.19](#119-goal); confirmed 2026-12-19, round 7). A task that links a goal
**derives its milestone from the goal** (confirmed 2026-12-19, round 7) and may
not declare a different one. A task with no goal is in the **maintenance lane**
(below) and has no milestone. **No row declares a milestone without a goal**
(round 9; J32 as confirmed 2026-12-19 (defaults review), revised by round 9): until
round 9 a user row, or a row the import assigned by marker or decision label,
could; now non-maintenance work must link a goal (resolved 2026-12-20: round 9
governs, J32). The planner decomposes the active milestone's goals into
tasks; the other generators link the goal their output concerns, or none
([§1.17](#117-generator)). Optionally a milestone carries:

- a **cosmetic group** (e.g. "pre-v1" / "post-v1") — grouping is visual in the
  UI, never structural; the sequence stays linear;
- an **auto-proceed condition** for what happens at its end:
  `release(<checkable condition>)` — the sequence proceeds when the condition
  holds (e.g. a release was made); `hard-stop` — the sequence pauses until the
  user proceeds it; `continue` — it proceeds with no release event.

**In the MWE every milestone ends on `release(release_run_passes)`** (confirmed
2026-12-22: "The milestones for this work have as gate that the release run
passes"). `hard-stop` and `continue` are [v1]. Its states are `pending`, `active`,
`releasing` and `done`. A row of a `pending` milestone waits
([flow 11 §8](flows/flow-11-generators-goals.md#8-milestones-and-the-release-gate); **judgment**, F11-J20). The
release gate belongs to the target repo and is separate from its merge gates
(**judgment**, F11-J6).

**The maintenance lane** (confirmed 2026-12-19, round 9; the name replaces the
round-7 "upkeep lane", which survives only as a historical alias). Tasks
without a goal go in the maintenance lane and have no milestone. It holds
operations work — CI, flakes, red develop, fixers, Dependabot, security
findings, factory maintenance (confirmed 2026-12-19, round 7) — plus the
follow-ups of such rows (J10) and generator output with no goal. **Inside the
lane, broken work, `high`/`critical` security findings and small work that is not
generated outrank goal work; the rest sorts by priority alongside goal work** (confirmed
2026-12-19, round 9; generated work 2026-12-22; the outranking set, [§1.2](#12-launch_queue)). **Any non-maintenance work,
including the user's own requests, becomes a goal, or joins one, in the current
or next milestone** (confirmed 2026-12-19, round 9; user: "Non-maintenance
tasks that pop up and should be fixed before the next milestone should be a
goal i think"). The source declares the lane as a structured field: the user
picks a goal (or a new goal) or "maintenance" in the UI or the core CLI
(**judgment**, J76). A generated row either links a goal (and so its milestone)
or is maintenance with no goal, and then sorts by its priority
([§1.2](#12-launch_queue)) (confirmed 2026-12-19, round 7; this **revises** the
round-2/round-4 rule that generated rows must name a milestone). A follow-up
task inherits its parent's goal and milestone (confirmed 2026-12-19 (defaults review), J10, [§1.17](#117-generator)).

**No immediate tier** (confirmed 2026-12-19, round 9; J39 resolved, the user
hedged "i think"). History: round 2 (confirmed 2026-12-13) made every
no-milestone task *immediate*, sorting ahead of every milestone, and said
ad-hoc tasks never need to define a milestone; round 8b replaced the sort
position with the outranking set; round 9 removed the tier and answered both
open points — the term is retired, and a user's own request does not jump goal
work: it becomes or joins a goal, unless it is maintenance in the outranking
set.

**Migration at import: deterministic rules, then review** (confirmed 2026-12-19,
round 4; J6; replaces "planner proposes + user confirms"). In order: (1) map the
existing `[milestone:]` markers on rows; (2) map the plan tables
(`cockpit/roadmap.py`, T-1697); (3) map decision-driven labels (D-48, D-345,
D-398/D-416). **Round 7 addition (confirmed 2026-12-19 (defaults review), J30):** where the
source names a feature unit, the import maps it to a goal instead of only a
milestone — each MWE phase W1–W10 (`docs/plan/phases.md`, its exit check text
becoming the goal's exit check to be confirmed) and each roadmap row
(`roadmap.md`) becomes a goal, and a task in a phase's or row's plan table links
that goal. Spec ids a row cites only in prose are not mapped (no string-scanning,
Q2); a goal's `spec_ids` are set when the goal is reviewed on the unassigned
list. Every task no rule assigns goes to an **unassigned** list in the
UI, where the user clears it in bulk by assigning each task a goal (which
gives it the goal's milestone) or marking it maintenance. Since round 9 a task needs a goal
to have a milestone, so a task the rules map to a milestone but to no goal also
goes to the unassigned list, where the user puts it in a goal of that milestone
or marks it maintenance (**judgment**, J76). An unassigned task is **not
launched** — it is ineligible until assigned. No task loses its milestone by
accident. This runs as part of the one-time import of open state before the
single cutover ([04-strategy.md](04-strategy.md#steps), step 4; confirmed
2026-12-19, gap closing batch 5, G32 — shadow mode was dropped): the unassigned
list is emptied before the core acts.

**How the factory uses it:** work is ordered so the nearest milestone advances —
after P0 emergency response and the outranking set, the milestone band follows
the linear sequence ([§1.5](#15-priority)), and within a priority, started goals go first
([§1.19](#119-goal)). Generated work sorts by its priority in the same order
([§1.2](#12-launch_queue)). The planner job decomposes the active
milestone's goals into tasks ([§1.19](#119-goal)). **Milestone progress is computed from
goal states** — goals `closed` / `closing` / `open`, and within open goals what
is done, open or waiting on a decision (confirmed 2026-12-19 (defaults review), J31) —
and rendered in the UI ([§2 flow 10](flows/README.md)). A milestone whose
auto-proceed condition holds stops pulling new tasks toward it. No command marks a
milestone done (confirmed 2026-12-22: moving on without the release run "is going to
be impossible by design").

**Write owner:** the user creates, orders, groups and sets auto-proceed
conditions for milestones through the UI (events) and assigns goals to them; the
core stores them, sets each task's milestone from its goal (a maintenance-lane
task has none; at import, the migration rules propose the goal), and
computes progress from goal states. The planner job proposes goals and tasks but
never sets a milestone's state.

## 1.19 `goal`

*A feature: the unit a milestone is made of.*

A goal is a named piece of product work — a feature — that a milestone consists
of (user's idea, **confirmed 2026-12-19, round 7**: "goals/features"). A
milestone ([§1.18](#118-milestone)) consists of goals; a task links to at most one goal; a
goal closes when its last task finishes and its **exit check** passes.

**Why** (verified, puddle-workspace HEAD `27b7887b1`, survey 2026-12-19). The
experiment had no explicit goal or feature unit. The nearest were the MWE phases
W1–W10 (`docs/plan/phases.md`: a free-text Status, an exit check, board tasks),
the roadmap rows (`roadmap.md`, no ids) and the spec sections with a
hand-edited `Status: built | designed | partly built` (162 / 15 / 23). Board rows
cite spec ids only in prose: 265 of 3,669 rows (~7 %); 300 of the 768 spec ids
were ever cited, by up to 8 rows per id (AT-29: T-1069, T-1055, T-1077, T-1079,
T-1081, T-3175). "Done" was set by hand and drifted: ~6 spec-drift sweeps
(T-817/T-819, T-849, T-1038/T-1062, T-3003, T-3027, T-3175) plus the
`spec-claims.py` checker (T-3004); phases sat at "built, exit check pending" for
weeks (the v0.1 checklist had 10 of 26 gates passing on 12-03, `phases.md:3`);
the D-329 bar text was never updated; spec ids were duplicated (UI-145 ×3;
T-3499 added `next-spec-id.sh`); ~29 rows rebuilt work that was already merged.
Milestone scope was set by user decisions (D-48, D-49a, D-178, D-331, D-345);
`roadmap.py` derived membership from `[milestone:]` markers (used once) and from
plan tables (447 T-ids).

**Fields:**

- `id` + name (IDs with names everywhere, user contract). The id has its own
  prefix, distinct from T-, D- and the known-gap numbers G*n* in
  [07-open-questions.md](07-open-questions.md#known-gaps): `GL-<n>` (**judgment**,
  F11-J1; it settles J72).
- `repo`: the one target repo of the goal's tasks (**judgment**, F11-J4).
- `acceptance[]`: criteria `{id, text}` that the exit check must show are met. A
  goal has at least one spec id or one criterion (**judgment**, F11-J4: the
  factory-core repo has no spec ids).
- `source`: `driver`, `planner` or `ingest`.
- `milestone` ([§1.18](#118-milestone)): the one milestone the goal belongs to. A task's
  milestone is derived from its goal (confirmed 2026-12-19, round 7).
- `spec_ids`: the product-spec requirement ids the goal delivers
  (`docs/arch/spec/*.md` in puddle-workspace, 768 ids such as `PX-12`)
  (confirmed 2026-12-19, round 7). A structured list, never prose. Each cited id
  must exist and be unique in the spec (confirmed 2026-12-19 (defaults review), J34; the experiment's
  duplicates show why).
- `exit_check`: **always present** (confirmed 2026-12-19, gap closing batch 3,
  G21): a goal created without one gets the default **agent** check, so its spec
  ids become *judged built*. One of two kinds (confirmed 2026-12-19, round 7):
  - **static** — a deterministic check from a **closed set of core
    predicates** (confirmed 2026-12-19, batch 3, G25): `ci_job_green` (a named
    CI job green on the develop commit), `commit_in_branch`, `pr_merged`,
    `coverage_at_least` (read from a CI artifact), and `repo_check(name)`.
    `repo_check` runs a script committed under `checks/` in the target repo,
    which only arrives there through a normal PR with CI; it runs **on a work
    host**, in a throwaway develop worktree **with no secrets, never on the
    core**. **A goal names a check; it never contains one.** Why (the user
    raised it): a free command in goal config would be a remote-code-execution
    path into the core and the hosts; with a closed predicate set and reviewed
    scripts, no goal can carry code. The predicates are lookups the core makes
    as `action`s ([§1.13](#113-dispatch)); a `repo_check` passes on exit 0 and its output is
    kept as an event attachment (confirmed 2026-12-19 (defaults review), J63);
  - **agent** — a judgment job at the `complex` tier ([§1.10](#110-model_tier)) with a typed
    result that gives **evidence for each cited spec id** and each criterion
    (F11-J17) (for example a file and line, a
    test or a PR); **the core refuses a pass that lacks evidence for any cited
    id** (confirmed, batch 3, G25). A pass marks the goal's spec ids *judged
    built*, not *verified built* (confirmed 2026-12-19, round 8; below).
  - `rerun`: per check, `on_merge` or `nightly` (default `nightly`), plus an
    immediate rerun on a late red of one of the goal's PRs (confirmed, batch 3,
    G23); see *Regression* below.
- `tasks`: computed — the rows whose `goal` field names this goal (a task
  carries the link, [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation)); never a list written on the goal.

**States** (confirmed 2026-12-19 (defaults review), J26):

| state | meaning |
|---|---|
| `open` | accepting tasks; work in progress or not yet started |
| `closing` | every linked task has finished; the exit check is running |
| `closed` | the exit check passed; reopens only if a regression fix fails to restore the exit check (confirmed 2026-12-19, round 7b; below; [v1]) |
| `withdrawn` | the driver gave the goal up, with a reason, or the core took back its last criterion after a ruling was replaced (F11-J25); its unstarted rows are dropped (**judgment**, F11-J15) |

No state before `open` is needed: planner- and ingest-proposed goals need no
approval step — they follow the ingest flow (confirmed 2026-12-19, round 8b;
below; G22 resolved).

**Transitions:**

| from → to | trigger | guard |
|---|---|---|
| (new) → `open` | the user creates a goal through the UI; or a planner or ingest job's typed result proposes one | a proposed goal is created only when the job's result marks the input clear, and it may not cover an item paused by the user or waiting on a held decision (confirmed 2026-12-19, rounds 7b and 8b; the checks are confirmed 2026-12-19 (defaults review), J48); otherwise the result creates a research task instead (below) |
| `open` → `closing` | computed: the goal's last open task finishes | the goal has at least one task, and every linked task is `done` or `dropped` with at least one `done` (confirmed 2026-12-19 (defaults review), J26). Flow 11 adds that one became `done` since the last failed check, and that no planner job, proposal or undecided decision of the goal is live (**judgment**, F11-J15) |
| `open` or `closing` → `withdrawn` | the driver's command, or the core ([flow 11 §5.6](flows/flow-11-generators-goals.md#56-when-a-ruling-behind-an-item-is-replaced)) | from `closing` only while no check job is live (**judgment**, F11-J26) |
| `closing` → `closed` | the exit check's result is pass | static: the check's deterministic result; agent: the job's typed result (confirmed 2026-12-19, round 7: "Last task -> static exit check (can be quite complex like a lookup on git or codecoverage) OR agent exit check"). Flow 11 adds a guard that the user has not confirmed: the goal waits for no decision. A `closing` goal that comes to wait goes back to `open`, and no result of its check is applied (**judgment**, F11-J32; [flow 11 §6.1](flows/flow-11-generators-goals.md#61-states)) |
| `closing` → `open` | the exit check's result is fail | **the planner re-plans the goal** (confirmed 2026-12-19, round 7b; supersedes the J27 proposal): the core dispatches a planner job for this goal with the failed check's output; its typed result proposes the missing tasks, linked to the goal. If the planner proposes no task, the core raises a redesign decision, as at the end of the fixer ladder — never a hard stop (Q4) (confirmed 2026-12-19 (defaults review), J43). The same happens after 2 re-plans that did not close the goal (GOAL_REPLAN_MAX; **judgment**, F11-J16) |
| `closed` → `open` | a regression fix row ([§1.5](#15-priority)) finished, and the exit check re-run after it still fails — or the fix row was dropped | the goal and its spec ids' built status reopen **only if the fix fails to restore the exit check** (confirmed 2026-12-19, round 7b); what counts as "the fix fails" is **judgment** (J42). On reopening, the failed-check path above applies |

**A goal may close below the release bar** (confirmed 2026-12-22: "a goal can be done
without meeting the release gate bar"). Every spec id and criterion must still be
met. Other defects that the check finds become tracked maintenance rows with
`fault_of`, in the transaction that closes the goal
([flow 11 §7.1](flows/flow-11-generators-goals.md#71-closing-below-the-release-bar); **judgment**, F11-J19).

A follow-up row ([§1.17](#117-generator)) inherits its parent's goal (confirmed 2026-12-19 (defaults review), J10), so a `finished_by` close ([§1.1](#11-taskstate)) never triggers the
exit check early: the follow-up is a new open task of the same goal.

**Regression of a closed goal** (confirmed 2026-12-19, round 7b). A regression —
a late red on one of the goal's PRs, or its static exit check failing again on
develop — is operations work: a **P0/P1 fix task in the maintenance lane (the
"upkeep lane" of round 7b), linked to the goal for traceability**. **The goal stays closed**; the goal and its spec
ids' built status reopen only if the fix fails to restore the exit check (the
`closed → open` row above). A regressed exit check is a failing signal, so the
fix row is in the outranking set ([§1.2](#12-launch_queue)). Mechanics (**judgment**,
reversible default, J42): the fix row links the goal through a `regression_of`
field, not `goal` — so it has no milestone, stays in the maintenance lane, and does
not trip the refusal of a row linking a non-`open` goal (J32), as `late_red_of`
does for `prs` (J25); it is P0 when develop is red, P1 otherwise ([§1.5](#15-priority)); when
it reaches `done` the core re-runs the goal's exit check, and "the fix fails"
means that re-run fails or the fix row is dropped. **A late red on a closed
goal's PR makes one row, not two** (**judgment**, J68): the `regression_of` fix
row also carries `late_red_of` naming the PR, and the late-red detection
([flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules)) creates no
separate row. Dedupe rule: the core creates no row for a late red while a
non-terminal row already carries `late_red_of` for that PR, and no regression
row for a goal while a non-terminal row already carries `regression_of` for it;
the new failure is added to that row's evidence instead. When a static check is re-run
on develop is the check's `rerun` field: `on_merge` or `nightly` (default), plus
an immediate rerun on a late red of one of the goal's PRs. **Agent-checked goals
are not re-judged on a schedule** — re-judging costs usage each time and can
disagree with itself; their regressions are found through a late red on their
PRs, or once a static check is added (confirmed 2026-12-19, gap closing batch 3,
G23).

**Who creates goals** (confirmed 2026-12-19, round 7: "Both, with an option for
ingesting new input that gets put as a goal"): the **user** through the UI, the
**planner** ([§1.17](#117-generator)), and an **ingest** path — new input, such as the user's
feedback documents that were fed to the orchestrator, is read by an `ingest`
job whose typed result proposes goals ([§1.10](#110-model_tier)). Ingest is the document-sized
form of the confirmed steering form "feedback" (free text → steward job → typed
proposals, confirmed 2026-12-13, Q3): ingest's typed proposals are goals instead
of rows (confirmed 2026-12-19 (defaults review), J29).

**The ingest is in the MWE** (confirmed 2026-12-22, F11-Q7). The driver submits
documents with `core ingest add`, and goals can also be typed in
([flow 11 §5](flows/flow-11-generators-goals.md#5-ingest)).

**The ingest flow** (confirmed 2026-12-19, round 7b; user's words): "if its 100%
clear just do it (most items do NOT fall into this category), if its not clear,
research and if multiple solutions are possible make a decision (this is where
most ingest flows should end up, with the decisions following the normal
reversibility rules)". So ingested input becomes a goal directly only when it is
clear; otherwise it becomes a **research task**, and that task may create a
decision under the normal default rules ([§1.8](#18-reversibility)). **Planner-proposed goals follow the same flow**
(confirmed 2026-12-19, round 8b): clear → goal; unclear → research → decision.
**Items paused by the user, or waiting on held decisions, are never proposed**
(confirmed, round 8b; the user's words were "paused or parked by the user" —
`parked` no longer exists as a task state, [§1.1](#11-taskstate), so the core reads this as a
row the user paused or a decision in `held`). There is no approval state: this
resolves G22. Mechanics (confirmed 2026-12-19 (defaults review), J48): "clear" is a
field of the ingest or planner job's typed result (`clear` with the goal, or
`unclear` with the research question); a proposed goal whose spec ids or source
items are covered by a user-paused row or a `held` decision is refused by the
core, not left to the job's care.

**What the planner finds in the spec** (verified, workspace `cf1f06efc`, survey
2026-12-19). A "designed" spec item is, per the spec README, "decided, not
built", written as if built. There are only 6 real designed sections, 1
`(designed)` id (AT-57), and 27 `Not built yet` claims naming 31 ids. Most come
from the 2026-10-08 backfill, in which Sonnet workers turned D-entries (often
"rec" answers) into spec text. Some are buildable as written (AT-57, CD-104);
others are thin or undecided (R-48: "flow, model and placement are undecided";
the periodic trim, whose thresholds planner T-3634 had to invent). Most unbuilt
items are paused or parked by the user. Planners T-3634, T-3667 and T-3691: "the
spec yields almost nothing buildable now". The user's feedback
(`work/Q&A/2026-12-08-v0.1-feedback.md`, `notesPuddle.txt`) went straight to rows
plus decisions, never into the spec. This is why most planner and ingest
proposals are expected to be *unclear* and route through research and decisions
(inference, **judgment**).

**Decomposition.** The planner breaks a goal into tasks and may add tasks to an
open goal (confirmed 2026-12-19 (defaults review), J28 — this was in the recommended
option of a different round-7 choice, not the user's own wording). A task may
link only an `open` goal ([flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation)).

**Goal is optional for a task — only for maintenance** (confirmed 2026-12-19,
rounds 7 and 9). Feature work links a goal and derives its milestone from it.
**Operations work** — CI, flakes, red develop, fixers, Dependabot, security
findings, factory maintenance — links no goal and has no milestone: the
**maintenance lane** ([§1.18](#118-milestone); round 9; the round-7 "upkeep lane"). Its failing
signals, `high`/`critical` security findings and small work sort in P0 or the
outranking set; the rest sorts by priority alongside goal work (confirmed
2026-12-19, rounds 8b and 9; [§1.2](#12-launch_queue)) (verified scale: operations work is ≈ 44 %
of the experiment's rows by keyword union). **Any other work, including the
user's own requests, becomes a goal or joins one** in the current or next
milestone (confirmed, round 9). Generator output (quality review, security
review, e2e-test growth) links the goal it concerns, or none; a generated row
with no goal is maintenance and sorts by its priority, unless it is a failing signal or
a severe security finding in the outranking set ([§1.2](#12-launch_queue); J37).

**Spec status is generated** (confirmed 2026-12-19, round 7). When a goal
closes, the core marks its `spec_ids` built. A spec id's status is a generated
value, never hand-edited, and spec drift becomes a computed check instead of a
sweep. **Two kinds of built** (confirmed 2026-12-19, round 8): a goal closed by
an **agent** exit check marks its spec ids **judged built**, recorded with the
judge's evidence; a goal closed by a **static** check marks them **verified
built**. The two are kept distinct, and a later static check can upgrade
*judged built* to *verified built*. How the status reaches the spec pages, and
what is left of the `spec-claims.py` checker, is in
[06-building-blocks.md — Spec status](06-building-blocks.md#spec-status) (confirmed 2026-12-19 (defaults review), J34).
**Spec ids that get deleted** (verified, workspace `cf1f06efc`: the spec's
`(withdrawn: …)` marker was never used; dropped ids were deleted). A goal citing
an id that later disappears from the spec would point at nothing. **The
lander's pre-check refuses a PR that deletes a spec id a goal cites**; the fixer
marks the id `(withdrawn: …)` instead (confirmed 2026-12-19, gap closing batch 4,
G31; J44 confirmed).

**Scheduling: started goals first** (confirmed 2026-12-19, round 7b). Within the
milestone band, tasks of goals already in progress sort before tasks of goals
not yet started ([§1.2](#12-launch_queue), key 5). A knob, `goal_wip`, caps how many goals may
be in progress at once; it **defaults to unlimited** until measured ([§1.6](#16-knobs)).
A goal is *in progress* when it is `open` and at least one of its linked tasks
has been launched at least once (confirmed 2026-12-19 (defaults review), J38, which also
places the key after priority and applies the cap as an eligibility filter).

**Detection (computed):** `closing` is entered by the tick that sees the last
linked task reach a terminal state; the exit check runs once per entry into
`closing`. Milestone progress is computed from goal states ([§1.18](#118-milestone)).

**Write owner:** the user creates, renames and assigns goals to milestones
through the UI (events); planner and ingest jobs only propose goals in typed
results; the core stores goals, links tasks, runs the exit check, applies its
result, and writes spec status. Nothing about a goal is hand-edited.
