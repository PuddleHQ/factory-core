# Flow 1 — Task lifecycle (draft)

*Draft, 2026-12-13; **revised 2026-12-19**: the Q1–Q5 answers (2026-12-13) and
the 2026-12-19 answers (relaunch-cap classification, host tags, milestone rule)
applied. Not final: awaits the judgment audit and the user's review. Consistent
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
`paused`, `blocked` and `parked` as the held states in between. Every state word is
[§1.1](../05-glossary.md#11-taskstate)'s; stamps, PR citations and reasons are structured fields the core writes next
to the state, never prose in it.

## 1. Creation

**Row sources.** Rows enter through the ordered ladder of [§1.2](../05-glossary.md#12-launch_queue) (its mechanics are
flow 4's); flow 1 fixes what each source produces and what every row must carry.

| source | row produced | priority at creation ([§1.5](../05-glossary.md#15-priority)) |
|---|---|---|
| alerts, red PRs, flakes | red-develop fixer, red/conflict/queue-failed PR fixer, auto-fixer; a flake gets a root-cause row (a rerun only gathers evidence; a *shown* platform outage gets a plain rerun and the evidence, no row) | **P0** for red-develop, red-PR fixers and auto-fixers; the flake root-cause row takes the priority of the work it unblocks |
| decision answers ([§1.12](../05-glossary.md#112-carried_by)) | the rows the answer's `carried_by` names — created by the answer event, in the same tick | the priority of what they unblock; **never a launch of their own** ([§1.5](../05-glossary.md#15-priority), traps `decision-rows`: the experiment's failure was a decision row written `running` and spawned in the same step) |
| planner specs | the planner job proposes rows for the active milestone ([§1.18](../05-glossary.md#118-milestone)); drift claims (`spec-claims`-equivalent suspects) come first | P2 for MWE/core work, per what it unblocks |
| generators ([§1.17](../05-glossary.md#117-generator)) | config-driven rows, emitted when the eligible set runs dry; **must target a milestone** (default: the active one), refused otherwise (confirmed 2026-12-19) | **P3** unless the user raises them |
| user / steer (flow 7) | free text → steward job → typed proposals → user confirms → rows; a user may order a row started in words — the only exception to queued-only ([§1.5](../05-glossary.md#15-priority)) | whatever the user sets |
| follow-up harvest | loose ends ("not run", "not verified", "assumed", follow-ups) of recent briefs turned into rows; **must target a milestone** (default: the active one), refused otherwise (confirmed 2026-12-19) | the priority of what they unblock |
| relaunch-cap escalation ([§1.1](../05-glossary.md#11-taskstate)) | a follow-up task carrying the context of a task-caused relaunch-cap escalation, alongside a redesign decision (confirmed 2026-12-19) | **judgment**: the priority of the original row |
| held decision at finish (Q1) | a follow-up task carrying the context, with `needs` on the held decision (confirmed 2026-12-13) | **judgment**: the priority of the original row |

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
- `milestone` ([§1.18](../05-glossary.md#118-milestone)): declared, or the row is **immediate** (no milestone — sorts
  first after P0) — only for user, alert and decision sources; a generator or
  harvest row without a milestone is refused (confirmed 2026-12-19). At import,
  every existing task is assigned a milestone or kept explicitly as immediate;
  none stays un-milestoned by accident.
- `deps` / `needs` ([§1.9](../05-glossary.md#19-deps)): every named id must exist; a cycle anywhere in the graph
  is a refusal — no row in a cycle is eligible, and the cycle is reported with its
  members.
- For decision-driven rows: the `carried_by` linkage of the answering decision
  ([§1.12](../05-glossary.md#112-carried_by)) — the row exists *because* the answer named it.

**Creation refusals** (each leaves the board unchanged and names the binding fact):
duplicate id; priority outside P0–P3; dep or need naming an unknown id; a new row
in an area on the `focus` pause list ([§1.6](../05-glossary.md#16-knobs)); a decision-driven row created as
`running` or launched on its own; a generator or harvest row with no milestone
(confirmed 2026-12-19).

## 2. The state machine

[§1.1](../05-glossary.md#11-taskstate)'s transitions, drawn with the checks the core runs on apply. "Proposer" is who
may start the transition: a job's typed result only ever *proposes* — the core
applies it after its own checks, or refuses it ([§1.1](../05-glossary.md#11-taskstate) write owner). The core
initiates everything else.

| from → to | trigger | guard | checks the core runs on apply | proposer |
|---|---|---|---|---|
| queued → running | dispatch ([§1.2](../05-glossary.md#12-launch_queue)) | eligible; no STOP ([§1.6](../05-glossary.md#16-knobs)); a host with the required tags admits ([§1.3](../05-glossary.md#13-host_tags)); usage admits ([§1.14](../05-glossary.md#114-usage_state)) | row is `queued` (a second launch of one row is refused); row is on the computed `launch_queue`; host tags match, the reservation fits, same-file overlap and the area cap admit ([§1.4](../05-glossary.md#14-footprint)), usage pace and reserve admit — every refusal names its binding constraint | core only |
| queued → paused | focus list or user steer | area on `focus`, or the user event says so | event valid; the pause reason is a structured field | core (from events) |
| paused → queued | computed | its wait condition ended | re-read the world, never the row's prose: a dep reached `done`, a needed decision `answered`, a PR in `prs` merged | core only |
| running → queued | relaunch | dead ([§1.1](../05-glossary.md#11-taskstate)) or checkpointed ([§1.11](../05-glossary.md#111-turn_budget)) | liveness predicate evaluated (below); relaunch count < RELAUNCH_MAX (2) unless the death was a planned `checkpoint:`; stamp `relaunched <UTC>`; the brief is re-rendered into a fresh job | core only |
| running → blocked | relaunch cap reached, or hard blocker | relaunch count = RELAUNCH_MAX; or a user/irreversible hold | the cap check (count = 2) → reason `relaunch-cap` and an **investigator job dispatched to classify the deaths** (confirmed 2026-12-19); the hard blocker names its reason; a job may *propose* blocked with a reason — the core applies it only after its checks | core (cap); job proposes the hard-blocker case |
| blocked → queued | investigator typed result: `infrastructure` | the row is `blocked` with reason `relaunch-cap` | the classified deaths (network, host, usage limit) are removed from the relaunch count; requeue with backoff (backoff schedule **open**) (confirmed 2026-12-19) | investigator proposes; core applies |
| blocked → redesign | investigator typed result: `task` | the row is `blocked` with reason `relaunch-cap` | a redesign decision is drafted (flow 2) and a follow-up task carrying the context is created ([§1 creation table](#1-creation)) (confirmed 2026-12-19); the original row's end state is **open** ([§1.1](../05-glossary.md#11-taskstate)) | investigator proposes; core applies |
| running → done | worker's typed result, or computed | brief exists and validates ([§1.15](../05-glossary.md#115-brief)); or computed: every PR in `prs` merged and no land process | the brief validates against the schema; a fix row's done additionally requires the next run on develop green (a fix counts only then — the experiment's `ci-fix` trap); a fixer ends only after the PR head moved and says the sha in its brief (T-2072) | job proposes; core computes the merged case |
| queued/paused/blocked → dropped | user event | via the UI only | event valid; drop-only recovery for a user/irreversible `blocked` (confirmed 2026-12-13, Q3) | user only |
| parked → queued | user event | unpark — only if `parked` survives (**judgment**, [§1.1](../05-glossary.md#11-taskstate)) | event valid | user only |
| done/dropped → archived | archive step | automatic, same tick | the terminal state and its validating brief exist; the row moves off the active board; build output is scheduled for cleanup ([§6](#6-archive)) | core only |

The two transitions the 2026-12-13 draft flagged are now answered. **Into
`parked`**: a task whose finish needs a held decision yields a follow-up task
carrying the context (confirmed 2026-12-13, Q1); whether `parked` survives as a
state is a **judgment**. **Out of `blocked`**: drop-only for a user/irreversible
hold (confirmed Q3); for the relaunch cap, the investigator classification above
(confirmed 2026-12-19) supersedes drop-only.

## 3. Detection rules

Every rule is computed every tick, never stated in a row. Each names its knobs and
the transition it triggers.

| rule | predicate | knobs | triggers |
|---|---|---|---|
| `dead` | a `running` row with **no liveness evidence**: no `launched`/`relaunched` stamp under LIVE_STAMP_H (6 h), no live process for the task, no brief commit under BRIEF_COMMIT_MIN (60 min), no open/merged/unreadable PR in `prs`, no lander request — all five absent | LIVE_STAMP_H, BRIEF_COMMIT_MIN | running → queued (fresh relaunch) while relaunches < RELAUNCH_MAX; running → blocked + classification at the cap |
| `stale-running` | a `running` row whose brief `Updated` is older than STALE_BRIEF_H (3 h) | STALE_BRIEF_H | an **alert, never a relaunch ground** (confirmed 2026-12-13, Q2). Only `dead` relaunches |
| `waiting-on-pr` | the row's `prs` column holds an armed, queued or merged PR | — | holds no reservation ([§1.3](../05-glossary.md#13-host_tags)); **not dead, not launchable** — the row waits; the PR's state is read from GitHub, never from the row's prose |
| `checkpointed` | the core counts turns/tokens from the runtime stream ([§1.11](../05-glossary.md#111-turn_budget)), never worker-self-counted: at TURN_BUDGET (75) it issues the checkpoint directive; the job ends with a `checkpoint:` marker | TURN_BUDGET, TURN_CEILING (150), TOKEN_BUDGET per kind | the marker is a **planned death**: fresh relaunch from the brief, **not counted against RELAUNCH_MAX**. Past TURN_CEILING or the token budget: no more resumes — let the landing finish, then relaunch fresh. A job past budget that ends *without* the marker is `dead` and is relaunched fresh (that relaunch counts). A runtime that cannot count turns uniformly is budgeted on tokens only, and the directive rides the token budget ([§1.11](../05-glossary.md#111-turn_budget) fallback) |
| `red` (PR) | the newest completed run of a required check on the PR's head is red, unattended (no script process, no brief commit in 60 min, no running row whose `prs` holds the PR with a launch stamp in 90 min) | — | a P0 fixer row the same tick ([§1.5](../05-glossary.md#15-priority)); the fixer ladder below |
| `red` (develop) | develop's push run is red and no row is linked to its run id (a structured link, per Q2; which field carries it is open) | — | a P0 `red develop` fixer row at once, no waiting for the hourly dispatch |
| `red` (late) | a merged PR whose non-required check (mutants, CodeQL) failed after the merge | — | a P1 row linked to the PR through `prs` with a `late-red` reason (the link stops the sweep proposing it twice; the experiment used a `late red #<pr>` text marker, which the core does not scan) |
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
2. **Counting.** Rounds are counted from distinct `fix round` headings in the brief
   — the exact heading form, never loose text (the experiment's counter once counted
   one round's three headings as three, T-2278). The investigator's `## Investigation`
   heading restarts the count. **Judgment (not applied):** under Q2's "no
   string-scanning anywhere" (confirmed 2026-12-13), the round count is better the
   core's own counter of fixer launches per head than a heading scan of the brief.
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
   routes around (principle 5), never a hard stop. What triggers that escalation
   (e.g. investigator cycles without progress) is **open**.
4. **Re-arm and re-land limits.** A queue-removed PR whose head is green is re-armed;
   a head is re-landed at most once (one try per head); re-arming stops after **2
   identical queue removals** of one head (T-2870 — fix-unattended once re-armed a
   PR about ten times while the real failure sat in the merge-group run).
5. **What "done" means for a fix.** The fix counts only once the next run on develop
   is green (dispatch-only or scheduled workflows: start one yourself); the fixer
   ends only after the PR head is the commit it meant to push and says that sha in
   its brief; `done` requires a validating brief on disk.
6. **Capacity interaction.** Fixer rows are P0 and pre-empt everything. They are
   exempt from back-pressure (open PRs over OPEN_PR_BACKPRESSURE (25), lander exits
   and queue drops hold *launches* — fixers exempt, [§1.3](../05-glossary.md#13-host_tags)), from the desktop ramp,
   from the file-overlap hold and the area cap ([§1.4](../05-glossary.md#14-footprint)), and from usage pacing
   ([§1.14](../05-glossary.md#114-usage_state)) (verified, `fill-to-cap.py` at `816608f5f`). How fixers interact with
   host reservation is part of the [§1.3](../05-glossary.md#13-host_tags) open item. Under a named STOP,
   fixers continue — STOP blocks launching, not fixers or merge upkeep ([§1.6](../05-glossary.md#16-knobs)). Under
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
  the experiment's `find-dead.sh` prompt, now printed by the core as an `action`.
- **RELAUNCH_MAX (2).** Each relaunch stamps `relaunched <UTC>`. A checkpointed
  planned death is not counted. **At the cap** (confirmed 2026-12-19) the row goes
  `blocked` with reason `relaunch-cap` and an **investigator job classifies the
  deaths**: infrastructure causes (network, host, usage limit) requeue the row
  with backoff and do not count against the cap; task-caused deaths escalate to a
  **redesign decision plus a follow-up task carrying the context**. The experiment
  never classified its deaths (104 relaunches unclassified, validation §F), and
  most of its downtime was infrastructure (usage exhaustion, no restart after
  reset; validation §A.2).
- **Why resuming is forbidden.** Resuming carries the whole context over: the
  experiment's checkpointed workers, resumed with SendMessage, reached 480k and 640k
  tokens (T-757, T-860), and the worker's own turn count is unmeant — the 75-turn
  nudge fired at turn 262 and 165 because the worker counted itself with no meter
  (traps `resumed-checkpoint`; lessons §5.2). Turn cost grows 0.03 → 0.22 USD after
  turn 200. The only allowed continuation is a job that waits on **its own landing**
  ([§1.11](../05-glossary.md#111-turn_budget)) — and that is the lander finishing, not a resume of the worker. The core
  has no code path that resumes a job; the refusal is structural (refusal 9 below).
- The experiment's `find-dead` printed "a row already relaunched twice gets `set
  blocked` instead" and never set it automatically; the core applies the cap
  transition itself and routes it through the classification above, so the user
  sees a redesign decision only for task-caused deaths, never a bare blocked row.

## 6. Archive

- `done`/`dropped` rows leave the active board **in the same tick** ([§1.1](../05-glossary.md#11-taskstate)): the
  archive step moves the row to the archive store. The experiment's `archive-split.py`
  refused when its anchors were missing; the core's equivalent refusal is: no archive
  move without the terminal state and its validating brief.
- **What is kept:** the append-only event log — every write an event (who, what,
  sha), the audit trail ([§1.16](../03-context.md#dissolved-artifacts)); the brief, which stays on disk and is cited by the
  archived row (the experiment's board rows cite `work/briefs/...` paths; `board-set`
  refused `done` with no brief on disk, T-3029); the archived row itself as look-up
  material.
- **What leaves the active board:** the row, and its build output the same tick it
  becomes done/dropped/blocked (the experiment's T-1021 rule: `task-cleanup-paths`
  prints literal paths, `live: no` gates the delete); merged tasks' worktrees are
  reaped at tick end — never a running or queued row's dir, a dir in use, or a
  lander request ([§1.3](../05-glossary.md#13-host_tags) capacity counts these).

## 7. The UI view of this flow

Everything rendered from state, never hand-edited; every user action is an event
with a UTC stamp, effective next tick ([§1.6](../05-glossary.md#16-knobs), [§1.16](../03-context.md#dissolved-artifacts)).

| state | the user sees | the user can do |
|---|---|---|
| `queued` | its position in the computed `launch_queue` and the binding constraint; the report line "N running, M eligible, K created; binding: <constraint>" ([§1.3](../05-glossary.md#13-host_tags)) | drop; change priority; add deps/needs (park only if `parked` survives — judgment) |
| `running` | the liveness evidence (stamp age, live process, brief `Updated` — a stale brief shows as an alert), budget counters (turns/tokens vs TURN_BUDGET), relaunch count n of 2, fix-round count, the PRs in `prs` | nothing on the row itself — a running row is not paused by user event; started work carries to the end ([§1.14](../05-glossary.md#114-usage_state)). Read the brief and the PR |
| `paused` | the pause reason and its wait condition (which dep, decision or PR) | drop; wait for the computed release |
| `blocked` | the reason (relaunch cap with the investigator's classification and backoff, or hard blocker) and the relaunch/fix history; for a task-caused cap, links to the redesign decision and the follow-up task | drop (drop-only, confirmed Q3; no user-ordered relaunch) |
| `parked` | why it is parked — only if the state survives (**judgment**, [§1.1](../05-glossary.md#11-taskstate)) | unpark (event) |
| `done`/`dropped` | gone from the board the same tick; in the archive and the event log | read the archive; nothing to do |

The knobs panel shows every knob's current value and its effect on state ([§1.6](../05-glossary.md#16-knobs)
requirement). An `idle_reason` on the board is one of the four facts of [§1.2](../05-glossary.md#12-launch_queue), with
a UTC stamp, invalid after IDLE_REASON_STALE_H (2 h) — the UI renders it as a fact,
never as a mood. "Blocked on you" lists `open` decisions only (flow 2); a blocked
*task* is on the board with its reason, not in the user's decision list.

## 8. Refusals that make it deterministic

The fill-to-cap pattern generalized: every wrong turn is a refusal that names its
binding fact, and where a wrong turn has no code path at all, that is said.

1. **A second launch of one row** — refused; a row is launched once, a relaunch is
   a distinct stamped transition (the experiment's `launch.sh`).
2. **A launch of a row not on the computed `launch_queue`** (deps open, need
   unanswered, focused area) — refused; the eligibility predicate is the only gate.
3. **A launch under a STOP** — refused; and a STOP with no end is invalid at write
   time ([§1.6](../05-glossary.md#16-knobs)) — the stale "wind down" STOP that blocked a tick for two days cannot
   exist.
4. **A launch past a measured limit** — refused, naming the binding constraint with
   its number ([§1.3](../05-glossary.md#13-host_tags)); **a self-made cap has no code path** — `idle_reason` can only
   hold a STOP, the usage stop line, a measured limit, or a named shortage ([§1.2](../05-glossary.md#12-launch_queue);
   the 2026-10-26/27 idle night).
5. **Merge-queue depth as a throttle** — no code path; fixed in code ([§1.6](../05-glossary.md#16-knobs)
   fill-to-cap; the 2026-10-31 rule that drained slots overnight is gone).
6. **A priority outside P0–P3** — refused ([§1.5](../05-glossary.md#15-priority); the board's stray P4s).
7. *(Superseded 2026-12-19.)* The fixed slot-class set is gone ([§1.3](../05-glossary.md#13-host_tags), host tags);
   what the core refuses about a row's required tags is open with [§1.3](../05-glossary.md#13-host_tags).
8. **A dep or need naming an unknown id; a dep cycle** — refused at creation; a
   cycle makes every member ineligible and is reported with its members ([§1.9](../05-glossary.md#19-deps)).
9. **Resuming a job** — no code path: dead and checkpointed deaths are fresh
   relaunches from the brief; the only continuation is a job waiting on its own
   landing ([§1.11](../05-glossary.md#111-turn_budget)). SendMessage-style resumes are a runtime concern the adapter
   does not expose ([§2 flow 5 note](../decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)).
10. **Counting a checkpointed planned death against RELAUNCH_MAX** — refused ([§1.11](../05-glossary.md#111-turn_budget)).
11. **A worker's self-counted turn number as budget truth** — refused; the core
    counts from the runtime stream only ([§1.11](../05-glossary.md#111-turn_budget)).
12. **A decision logged without `carried_by`** — refused ([§1.12](../05-glossary.md#112-carried_by)); a decision-driven
    row created as `running`, or launched on its own — refused ([§1.5](../05-glossary.md#15-priority)).
13. **A new row in a focus-paused area** — refused ([§1.6](../05-glossary.md#16-knobs)).
14. **`done` without a validating brief on disk** — refused ([§1.15](../05-glossary.md#115-brief)); **a fix marked
    done before the next develop run is green** — refused (the `ci-fix` rule);
    **a fixer ending before the PR head moved** — refused (T-2072).
15. **Accepting a flake without a root-cause row** — refused; a rerun only gathers
    evidence, and the platform-outage exception requires shown evidence
    (lessons-learned §11.2).
16. **Re-arming a head after 2 identical queue removals; re-landing a head twice**
    — refused (T-2870, T-2134).
17. **Asking the user at a fix-round cap** — refused by the 2026-11-19 rule: the
    investigator goes first; only decisions the user owns reach "Blocked on you".
18. **A job writing state** — refused; a typed result proposes, the core applies
    after its checks ([§1.1](../05-glossary.md#11-taskstate)). **Hand-editing state** — impossible: there is no file
    to edit ([§1.16](../03-context.md#dissolved-artifacts)).
19. **Ending a tick with eligible work, free capacity and no stop** — a failed tick;
    the fill mandate ([§1.2](../05-glossary.md#12-launch_queue)) and generators ([§1.17](../05-glossary.md#117-generator)) are the only answers.
20. **Auto-launching a `user` class row** — refused ([§1.3](../05-glossary.md#13-host_tags)). **Judgment:** the
    `user` class is proposed for removal under permanent hands-off; if it goes,
    this refusal goes with it.
21. **A generator- or harvest-produced row with no milestone** — refused (confirmed
    2026-12-19; [§1.2](../05-glossary.md#12-launch_queue), [§1.17](../05-glossary.md#117-generator), [§1.18](../05-glossary.md#118-milestone)).
22. **String-scanning a free-text field for PR linkage or any other rule input** —
    no code path; PR linkage is the structured `prs` column (confirmed 2026-12-13,
    Q2).
23. **A relaunch past RELAUNCH_MAX without the investigator's classification** —
    refused; infrastructure deaths are removed from the count only by the
    classification's typed result (confirmed 2026-12-19).
24. **Relaunching on a stale brief alone** — refused; a stale brief is an alert
    (confirmed 2026-12-13, Q2).

## Questions

The answered questions (Q1–Q5) and what stays open are recorded in
[07-open-questions.md — Flow 1 questions](../07-open-questions.md#flow-1-questions--answered-and-what-stays-open);
the open items are in its [Known gaps](../07-open-questions.md#known-gaps) and
[Judgment register](../07-open-questions.md#judgment-register).
