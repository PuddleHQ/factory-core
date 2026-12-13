# factory-core — design

**Status: design phase. No implementation yet.** This document is the single
reference the build starts from. It is a living document; §6 lists what is open.
Implementation starts only after §1 (formal vocabulary) and §2 (flows) are fully
drawn out and reviewed.

Origin: the puddle-workspace dark-factory experiment (2026-08-18 → 2026-12-12),
distilled into the `PuddleDarkFactory` research artifacts. The orchestrator — a
long-lived LLM chat session that ran ticks, judged, spawned workers and carried
state — is replaced entirely by this deterministic core. See `STATUS.md` for what
is decided and open, and `README.md` for where the evidence lives.

## 0. Principles

1. **One opinionated harness, for exactly this workflow.** No platform surface, no
   speculative generality — but the axes that genuinely changed during the
   experiment (thresholds, prompts, model tiers, priorities) are knobs; the
   structural axes (flows, state machines) are code, changed by PR, which the
   retrospective workflow proposes. Opinionated means no bells and whistles we do
   not need, not inflexible.
2. **Same objects, owned by a program.** Tasks, decisions, queue, PRs, generators
   and milestones stay. Every rule that was prose becomes a check with an owning
   action. The controls are single-purpose knobs the gates read every tick;
   changing one is an event, effective next tick.
3. **Deterministic where it matters.** Transitions, scheduling, gates, stops and
   routing are code with refusals and tests. A wrong stop becomes impossible
   because the gate table is code, and every stop names its binding constraint
   (the fill-to-cap pattern, generalized).
4. **The loop is resilient, not just session-independent.** It survives power loss
   and crashes: crash-consistent state, idempotent transitions, boot
   reconciliation, jobs in separate process groups, an external watchdog. Coming
   back from a dead machine needs no human step.
5. **Decisions gate work; the loop never stalls.** Blocking is a real property of
   the task graph — a design decision gates the UI, and that is correct. What must
   never happen is the *loop* stalling: the scheduler routes around blocked items
   and fills everything unblocked, and easily reversible decisions proceed on a
   default with correction later. "Never block" becomes "never stall."
6. **The factory never stops.** As long as nothing blocks it, the run continues —
   hands-off is the default operating mode, not a knob. When the queue runs dry,
   generators (§1.17) produce new work (more e2e tests, quality review, security
   review) instead of idling, and milestones (§1.18) give the work a roadmap.
7. **Single-purpose knobs.** Every knob has exactly one clear purpose and no vague
   interactions with the others — the failure mode of non-deterministic
   orchestration was vague, overlapping rules. "Standing orders" is not a settings
   section: each one is absorbed into a default mode, a single-purpose knob, a
   generator, or a milestone.

**User contract (preserved).** One-by-one decisions with effort and reversibility;
a priority-sorted Open list; async wherever possible; IDs with names everywhere;
knobs as single-purpose data. A deterministic program changes *who* ticks, not
*what the user owes or receives*.

## 1. Objects and formal vocabulary

*Final (2026-12-13, after two review rounds). Every flow in §2 references these.
Each definition gives the name, the enumerated values, the legal transitions or
computation rule, the detection rule with its named knob, and the write owner.
The core owns every write: nothing is hand-edited. The user writes only through
the web UI, which emits events the core applies; a job writes only its own brief
(§1.15). Details deferred to the flows are noted inline.*

The table below is a summary index; the subsections are the definitions.

| Loose thing | What it meant in the experiment | Formal target |
|---|---|---|
| Row status cells | Free text ('queued', 'next: launch', 'paused: usage') written by hand or board-set | Enumerated task states + legal transitions + detection rules; no free text |
| 'Next to launch' | An ordered list the orchestrator read and worked | An eligibility predicate + ordering rule the scheduler computes every tick |
| Resource classes | build / laptop / none, plus host lanes | Fixed slot classes and lane definitions with load bands and ramp rules |
| Overlap groups / blast radius | Rows tagged by area, inferred from task text | Group metadata on the row; the budget algorithm reads it, never infers it |
| Priority | P1–P3 with stray P4s and loose tie-breaks | A P0 emergency tier; a total order: P0 pre-empts, milestone band, priority, overlap fairness, age; tie-breaks defined |
| Standing orders 0–13 | Prose constraints quoted on the board | Dissolved: single-purpose knobs (§1.6), default modes (hands-off, fill-to-cap), generators (§1.17) and milestones (§1.18) |
| Roadmap | `docs/plan/roadmap.md` — prose the loop could not pin down | A first-class milestone object (§1.18); planner and generators target the active milestone; progress computed, not stated |
| Empty queue | The orchestrator idled or invented work | Generators produce real work when the queue runs dry (§1.17) |
| Decision 'Held until T-N' | Text a human or agent read to know when it releases | A held state with a named trigger task; release is an event |
| 'Easily reversible' | A judgment call about whether to default or wait | A reversibility classification on the decision; reversible ⇒ default applies, work proceeds, correction later |
| waits_on / depends_on | Implied by prose ('blocked on D-x') | An explicit dependency graph; blocking is computed, not stated |
| Model tiers | 'Sonnet for this kind of task', by convention | A fixed job-kind → capability-tier mapping (runtime-neutral), with rotation rules, in code |
| 75-turn nudge / checkpoint | A habit the worker followed | An engine-counted turn budget; planned death + fresh relaunch, enforced |
| 'Carried by' lines | A convention linking a decision to its rows | A required linkage field; a decision cannot be answered without it |
| ACTIONS run: vs do: | run = script, do = LLM judgment | run = deterministic action; do = job dispatch; the split is the core's dispatch rule |
| Usage stop / soft landing / judge | Prose thresholds the session interpreted | One usage state machine: samples, thresholds, backoff, reset — all code |
| Briefs | ~40-line durable worker state, loosely structured | A required brief schema the job runner renders and the worker updates |
| memory/, traps.md, handoffs, ## Now, receipts | LLM-session artifacts: rules, incidents, restart notes, present state, write logs | Dissolve: rules become checks/config; incidents become tests; restart notes become boot reconciliation; ## Now becomes a UI view; receipts become the event log |

### 1.1 `task.state` — the row's status

One enumerated state per row. No free text: the state is one word; stamps, PR
citations and reasons are separate structured fields the core writes next to it.

**Values:** `queued`, `running`, `paused`, `blocked`, `parked`, `done`, `dropped`.
`done` and `dropped` are terminal — the archive step moves them off the active
board in the same tick. (`paused` covers every held-for-a-reason wait: a focus
list, a user steer, a lifted order's deferral.)

**Transitions:**

| from → to | trigger | guard |
|---|---|---|
| queued → running | dispatch | eligible (§1.2), no STOP (§1.6), slot admits (§1.3), usage not `stop` (§1.14) |
| queued → paused | focus list or user steer | the area is on `focus` (§1.6) or the user event says so |
| paused → queued | computed | its wait condition ended — a dep merged, a decision answered, a PR merged; read the PR, never the row's prose |
| running → queued | relaunch | worker dead (§1.1) and relaunches < RELAUNCH_MAX (2); stamps `relaunched <UTC>` |
| running → blocked | relaunch exhausted, or hard blocker | relaunch count = RELAUNCH_MAX; or a user/irreversible hold |
| running → done | worker's typed result | brief exists and validates (§1.15); or computed: every cited PR merged and no land process |
| queued/paused/blocked → dropped | user event | via the UI only |
| parked → queued | user event | unpark |
| done/dropped → archived | archive step | automatic, same tick |

**Detection (computed, never stated):**

- `dead`: a `running` row with no liveness evidence — no `launched`/`relaunched`
  stamp under LIVE_STAMP_H (6 h), no live process for the task, no brief commit
  under BRIEF_COMMIT_MIN (60 min), no open/merged/unreadable cited PR, no lander
  request. Dead → fresh relaunch from the brief, then `blocked` at the cap.
- `stale-running`: `running` whose brief `Updated` is older than STALE_BRIEF_H
  (3 h) is treated as dead the same tick.
- `waiting-on-pr`: a row citing an armed, queued or merged PR holds no slot
  (§1.3 capacity); it is not dead and not launchable.

**Write owner:** the core only. A worker's typed result *proposes* a transition;
the core applies it after its own checks. A job never writes state.

### 1.2 `launch_queue` — the computed "Next to launch"

Not a list anyone writes; the scheduler computes it every tick from state.

**Eligibility predicate.** A row is *eligible* iff: state = `queued` ∧ every dep
is `done` (§1.9) ∧ every needed decision is `answered` (§1.7) ∧ its area is not on
the `focus` pause list (§1.6) ∧ `stop` is off (§1.6) ∧ usage state is not `stop`
(§1.14). Slot admission (§1.3) is a second, separate filter: eligible rows are
ordered, then admitted while capacity allows.

**Ordering (total and deterministic):** (1) P0 emergency response first,
pre-empting everything (§1.5). (2) Immediate tier: tasks declaring no milestone
first (§1.18). (3) Milestone band: linear order, nearest active milestone next
(§1.18). (4) Priority P1 → P3 (§1.5); when the cap is tight, product and alert
work launches before same-priority backlog. (5) At most one row per overlap
group per wave (§1.4). (6) Oldest first (creation time). (7) Task id ascending.
Rows enter the queue through the ordered row-source ladder
— alerts/red PRs/flakes → queued rows whose wait ended → loose ends of the last
day's briefs → planner specs → quality work → CI measurements — which is flow 4's
business, not this definition's.

**Fill mandate.** The queue may not end with eligible work, free slots and no
stop: that is a failed tick. Every stop names one of exactly four facts — a
STOP, the usage stop line, a measured host/runner limit (citing the number), or
a named shortage of useful work after the ladder was tried and the generators
were consulted (§1.17) — as an `idle_reason` with a UTC stamp, invalid after
IDLE_REASON_STALE_H (2 h). A self-made cap is not a value this field can hold;
there is no code path that produces one.

**Write owner:** the core computes; there is nothing to write. The dashboard
(§1.16) renders it.

### 1.3 `slot_class` and lanes

The resource column, cleaned to fixed values. The class is set at row creation
from the row's declared work kind; the core refuses anything else.

| class | meaning | admission |
|---|---|---|
| `build` | Rust builds/tests, no VMs, no Windows host | nominal CAP (100 — no hard cap since 2026-11-16); real limits are the load band, SCRATCH_CAP_GB (150), disk floors |
| `linux-host` | one task on the sandbox at a time | gate checks are *lanes*, not tasks: as many as fit, host at 100 % is intended |
| `windows-host` | VMs, Windows host, Rust builds | up to 3 at once; never alongside `windows-host-perf` |
| `windows-host-perf` | speed/memory/stall measurements | exclusive; nothing runs alongside |
| `none` | research, docs, read-only audits | never waits for a slot; counts only against STOP, usage and its batch |
| `user` | needs the user present | never auto-launched |

**Lanes and load bands (knobs).** Sandbox band LOAD_BAND = 70–85 % of its cores.
Desktop band DESKTOP_LOAD_PCT = 75 % of cores (knob `desktop_load_pct`, §1.6;
was standing order 10, limited 2026-12-10). Ramp: a launch counts as RAMP_CORES
(3) for RAMP_WINDOW_MIN (15
min); a pass is capped at (ceiling − 5-min load − ramped) / RAMP_SLACK (2) build
rows, at least 1 under the ceiling, fixers exempt. Batch: BATCH = 6 build rows
per pass (research rows count in their own batch). Disk: DISK_FAIL_GB (25) /
DISK_WARN_GB (60) on the host disk; VM-test rows at most two at once (each cold
build writes ~21 GB). Back-pressure is not a class property: open PRs over
OPEN_PR_BACKPRESSURE (25), lander exits and queue drops over 5 in 2 h, red
develop — these hold *launches*, and fixer rows are exempt.

**Capacity detection.** A running row counts as live iff it has liveness
evidence (§1.1); a row waiting on a PR or sitting in the lander holds no slot
until a fixer is stamped for it. The report copies the numbers from the same
computation: "N of cap running, M eligible, K created; binding: <constraint>".

**Write owner:** the core. Class is row data written at creation; bands, caps and
ramp are config knobs (§1.6 covers how knobs change).

### 1.4 `footprint` — overlap groups and blast radius

Row metadata, declared and never inferred from task text. A row carries its
overlap groups: named files, crates, UI areas and generated files.

**Radius cost:** 1 per named file, 2 per crate, 1 per named area, 2 per generated
file (`Cargo.lock`, `openapi.json`, …), `ceil(N/100)` for a `~N lines` tag. A row
declaring nothing takes its groups from its own brief (at most 6 groups); a row
with neither has an unknown footprint and takes UNKNOWN_RADIUS (3) — "names
nothing" no longer means "never conflicts".

**Admission rule** (per wave, in `launch_queue` order): named files and UI areas
of a running row or open PR hold a row *hard* — never launch alongside it. Soft
overlaps (a crate, a keyword area, unknown footprint) cost radius against
RADIUS_BUDGET (12; −1 = off): a row is held when exposed + its radius would pass
the budget; the first such row always launches when nothing is exposed. A row
that overlaps nothing costs nothing, so independent rows launch in any number,
limited by the ramp and the other constraints. Fixer, research and read-only rows
are exempt.

**Write owner:** the core, at row creation, from the row's declared footprint
fields. The steward job or the user proposes fields through the UI; the core
validates and writes. The budget algorithm reads metadata only.

### 1.5 `priority` and the total order

**Values:** P0, P1, P2, P3 — only these. P0 = emergency response: red-develop,
red-PR fixers and auto-fixers, which the factory reacts to before anything else;
P1 = finishing or answering it unblocks queued work or another P1 (most blocked
tasks first, counting what follows); P2 = adds or changes core (MWE) work, nothing
queued waits; P3 = nothing waits, including generator-produced filler. The board
saw three stray P4s; the core refuses the value.

**The order is total:** P0 emergency response first, pre-empting everything;
otherwise immediate tier (tasks declaring no milestone — ad-hoc work — first),
then the milestone band in linear order (nearest active milestone first,
§1.18) → priority → overlap-group fairness (§1.2) → age → id. Tie-break inside
a priority when the cap is tight: product and alert work first.
Priority is a row field, never status-cell prose.

**Write owner:** the core at creation, by the row's source (red-develop, red-PR
fixers and auto-fixers → P0; alerts → P1; decision-driven rows → queued with the
priority of what they unblock, never a launch of their own). The user may change
it through the UI; the change is an event, effective next tick.

### 1.6 `knobs` — the single-purpose controls

The old "standing orders" is **not** a settings section; it is dissolved. Each
order was absorbed into a default mode, a single-purpose knob here, a generator
(§1.17) or a milestone (§1.18). What remains are the genuine single-purpose
knobs. The gates read them every tick; changing one is an event, effective next
tick. Every knob has exactly one purpose and no interaction with the others.

| knob | was | semantics |
|---|---|---|
| `stop` | order 0 | `off` \| `on(reason, end)`. `end` is `checkable(<command or file condition>)` — the core lifts it on the first tick the condition holds — or `user(<why it cannot be checked>)`. A STOP with no end is refused. Blocks launching only: queueing, reconciling, fixers and merge upkeep continue. |
| `usage` | order 1 | thresholds of §1.14, plus `weekly_ignore: bool` (the 2026-11-15 user override; the 7 d line is shown but does not gate while it stands) |
| `cap` | order 3 | nominal CAP (100); the real limits are §1.3's measured ones |
| `desktop_load_pct` | order 10 | 75 (§1.3). This is where hands-off's performance concern lives: the desktop band slows launches so the user's machine stays usable — it is a band, not a mode. |
| `focus` | order 13 | list of paused areas: new rows in a paused area are refused; row sources come from the named focus |
| `release_go` | order 11 | durable go with its condition list (feedback rows done/dropped/held-with-reason, develop green, no open task PR); the final approval is the user's and is never waited on |

**Default modes, not knobs.** Two old orders are permanent operating modes and
are not tunable:

- **Hands-off is the default mode.** The factory always runs; it never waits on
  the user and only slows for operational limits (usage burn, load, disk,
  back-pressure). Its performance concern is the `desktop_load_pct` band above.
- **Fill-to-cap is the default mode.** The scheduler always fills to capacity
  (§2 flow 4); merge-queue depth is *not* a throttle — fixed in code. An empty
  queue is met by generators (§1.17), not by idling.

Orders 2 (landing hold), 4 (short tasks only), 7 (no Windows interop) and 9 (the
v0.1 night) were session-scoped and lifted; they do not become knobs. A landing
hold is the lander's off-switch; an interop limit lives in the slot classes; a
scope push is a retro proposal (§2 flow 9).

**The UI must make every knob's current value and its effect on state visible**,
so the user can tune parameters with full information (a design requirement,
§2 flow 10).

**Write owner:** the user via the UI only. Every change is an event with a UTC
stamp; the core applies it at the next tick. No other writer exists.

### 1.7 `decision.hold` — Held until T-N

A decision in `held` names exactly one trigger task: `held_until: T-N`. Open
holds only what the user can answer right now; held holds the rest — there is no
"Waiting" tier inside Open.

**Transitions:** `open → answered` (a user answer, one at a time, with effort and
reversibility per option); `held → open` (computed: the trigger row reaches
`done` — a release *event* on the same tick, the entry refreshed from the result);
`open|held → defaulted` (§1.8); `open → parked` (user event); a steer of the form
"could we do X instead?" moves the decision to `held` in the same event that
queues the research row.

**Detection:** release is the trigger row's `done` transition, never a re-read of
prose. "Blocked on you" lists `open` only. An answer that sits uncarried past
ANSWER_STALE_MIN (60 min) is a UI alert, not a state change.

**Write owner:** the core. The drafter job proposes the entry; the answer arrives
as a user event (UI or chat); the core applies and logs it.

### 1.8 `reversibility`

Two levels. Per option, every non-simple decision states effort and
`easy | moderate | fundamental` with a why — the detail doc is refused without
it. At decision level, one classification gates the loop:

- `reversible` — a rollback command is recorded. With no answer yet and a
  hands-off posture, the core applies the recommended default, logs the decision
  in `defaulted` with its rollback, and work proceeds; correction later. Defaulted
  is a revisit list, never a block.
- `irreversible` — outward-facing or hard to undo: filing upstream, new public
  repos, spending money, deleting user data, security-model changes, credentials.
  The decision waits for the user; the scheduler routes around it (principle 5 —
  the loop never stalls on it).

**Detection:** the classification is a field the drafter job writes; the core
refuses to log a `defaulted` entry without a rollback command, and refuses to
default anything classified `irreversible`.

**Write owner:** the drafter job proposes; the user may override through the UI;
the core owns the state and the gate.

### 1.9 `deps` — the dependency graph

Every wait is an edge, stated once as data: rows carry `deps` (task → task) and
`needs` (task → decision); decisions carry `held_until` (§1.7). Blocking is
computed, never stated: for scheduling, a row is *blocked* iff any dep is not
`done` or any needed decision is not `answered`. There is no "blocked on D-x"
prose; a wait named in prose without an edge is a defect the core flags.

The graph is checked every tick: a cycle is a refusal — no row in a cycle is
eligible, and the cycle is reported with its members.

**Write owner:** the core at row creation; user and steer events may add edges
through the UI.

### 1.10 `model_tier`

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

**Fixed job-kind → tier map, in code (provisional — to be reconfirmed for the
four-tier set):** resume-check and brief-check → `mechanical`; worker, fixer,
steward, retro, follow-up harvest, principles reviewer → `standard`;
investigator, planner, decision-drafter → `complex`; research, architecture,
decision-detail, measurement design → `frontier`. Never `mechanical` for landings,
diagnosis, design or research. Sweeps run as a `standard` lead verifying every
`mechanical` helper's findings (the experiment: 58 % of findings were false
positives on large units).

**Rotation rule:** for a kind with fewer than five recorded results per concrete
model, alternate models inside the tier policy; no model change on fewer than
five per cell; a model report goes to the user after ten closed workers per kind.
Polling and waiting are never a model of any tier — they are core code.

**Write owner:** the core (the map is code; rotation state is core data). The
tier → model mapping is runtime config, not core vocabulary.

### 1.11 `turn_budget` and checkpoint

Engine-counted, never worker-self-counted: the experiment's nudge fired at turn
262 and 165 because the worker counted its own turns with no meter. The runtime
stream is the source of truth; the core counts turns and tokens per job.

**Knobs:** TURN_BUDGET (75), TURN_CEILING (150), TOKEN_BUDGET per kind
(runtime-reported). **Fallback:** a runtime that cannot report a uniform turn
count is budgeted on tokens only (TOKEN_BUDGET), and the checkpoint directive is
issued on the token budget instead — the core stays runtime-agnostic (§2 flow 5).

**Rules:** at TURN_BUDGET the core issues the checkpoint directive — finish the
step in hand, write the brief, run the resume-readiness check (a `mechanical` job
reading only the brief), end with a `checkpoint:` marker. The core treats
`checkpoint:` as a *planned death*: a fresh relaunch from the brief, not counted
against RELAUNCH_MAX. Past TURN_CEILING or the token budget: no more resumes —
let its landing finish, then relaunch fresh. A running job is resumed only when
it waits on its own landing.

**Detection:** the core counts from the runtime stream; a job past its budget
that ends without a `checkpoint:` marker is dead (§1.1) and is relaunched fresh.

**Write owner:** the core.

### 1.12 `carried_by`

Every answered decision's log entry carries `carried_by`: the thing that
implements the answer — a task id, a doc path, `none (superseded by D-N)`, or
`work only`. A decision cannot be logged without it: the log write is refused
otherwise. Carrying is part of the answer event: answer → log entry with
`carried_by` → the named rows are queued (a decision creates queued rows, never
launches — §1.5).

**Detection:** the core checks the field at log time; uncarried cockpit answers
past ANSWER_STALE_MIN surface in the UI (§1.7).

**Write owner:** the core; the answer arrives as a user event.

### 1.13 dispatch — `run:` vs `do:`

Every scheduler output line is one of exactly two kinds:

- `action` — a deterministic command the core executes itself (a script, a git
  call, a state write). No judgment, no model.
- `job` — a dispatch to a runtime: brief in, typed result out.

The split *is* the core's dispatch rule: the core never judges; every judgment
is a job kind with a typed result schema (the fixer's verdict, the investigator's
root cause, the reviewer's pass/block/notes). A typed result is the only way a
job changes state (§1.1). This replaces the tick's ACTIONS list: the core
executes the `run:` lines itself and dispatches the `do:` lines as jobs; the
report is rendered from state, never written from a session's memory.

**Write owner:** the core.

### 1.14 `usage_state` — stop, soft landing, judge

One state machine, all code. Samples: the account's 5 h and 7 d usage feed, every
tick and every heartbeat poll.

**States:** `ok` (both windows under 70 %) · `judge` (5 h ≥ 70 %, below 90 %) ·
`stop` (either window ≥ 90 %) · `stale` (data missing — no verdict; the UI says
so). Thresholds are the knobs USAGE_STOP_PCT (90) and USAGE_JUDGE_PCT (70);
70 % is never a cap on the week — the state machine has no other input, so a
self-made threshold is impossible (the 2026-10-26/27 idle night).

**Burn rate** per window: used ÷ elapsed share of the window. Projected over 100 %
⇒ launch nothing; over BURN_HALF (85 %) ⇒ half a batch. These gate *within* a
state.

**Effects:** `ok` — full launch. `judge` — small and standard work may start;
`frontier`-tier and long work waits for the window. `stop` — launch no new task,
but a *soft landing*: every started task carries to the end, including fix rounds,
relaunches and closers; ticks only reconcile, merge and close. The 7 d window
does not gate while `weekly_ignore` stands (§1.6). Reset is by window roll —
automatic, time-based.

**Write owner:** the core.

### 1.15 `brief` — the job's only durable state

A required schema the job runner renders into the job prompt and the job updates
as it works. Fields: `Started`, `Updated` (UTC from the runtime, never a
placeholder), `Worktree/branch`, `Target dirs`, `Done`, `Decisions` (each with
the rejected option and why), `Dead ends` (each with evidence: command, log line,
file:line), `State` (head sha, pids, PR), `Verified` (each with the command that
showed it), `Assumed` (each with the one command that would check it), `Open
questions`, `Next step` (an exact command), `Finished` (at close). Cap
BRIEF_MAX_LINES (40): the core refuses an over-long brief — one line per item,
evidence is a command or a path, never a pasted log. A rejected option and a dead
end are required: they are the two facts a successor most often re-discovers at
full price.

**Detection:** brief missing on a running row = alert; `Updated` older than
STALE_BRIEF_H (3 h) = dead signal (§1.1); a brief running over BRIEF_COMMIT_MIN
(60 min) missing the resume fields (`Decisions`, `Dead ends`, `State`,
`Verified`, `Assumed`, `Open questions`, `Next step`) = alert; the resume-
readiness check (§1.11) judges truth, the field check judges labels.

**Write owner:** the job writes its own brief; the core reads and validates it;
nobody else writes it.

### 1.16 dissolved artifacts

The LLM-session artifacts and their mechanical replacements:

| was | becomes | rule |
|---|---|---|
| `memory/`, `traps.md` | gate-table entries and checks in code | every rule names its check; a rule with no check is a defect the retro proposes to fix (the experiment's prose-only queue, closed) |
| incidents | regression tests | each incident becomes a test or a self-test case, not a prose entry |
| `handoffs/` | boot reconciliation (§2 flow 8) | state is the store; a restart reads state, not notes |
| `## Now` | a rendered dashboard view | derived from state every tick, never hand-written, never stacked |
| receipts | the event log | every write is an append-only event (who, what, sha); the log is the audit trail |
| hand-edited `board.md`/`decisions.md` | the web UI (§2 flow 10) | hand edits are impossible because there is no file to edit |

**Write owner:** the core renders all views; the event log is append-only and
owned by the core.

### 1.17 `generator` — the factory makes its own work

The factory never idles with an empty queue. When the eligible set runs dry
(§1.2), **generators** produce new work instead of stopping. A generator is a
**config item, not code**: the user configures which generators run through the
UI. (The exact config shape — the fields a generator carries, how a
user-defined generator describes its work — is settled when §2 flow 11 is drawn;
the concept is fixed now.)

**Default set (ships with the core):** grow the e2e test suite; quality review
(the daily review's findings turned into fix rows); security review (a scan's
findings turned into fix rows); follow-up harvest (open questions and dead ends
in recent briefs turned into rows). The user enables, disables and adds
generators through the UI. Each generator emits real tasks with the normal
lifecycle (§1.1), footprint (§1.4) and gates (§1.3); they are not a special
class.

**Firing rule:** a generator is consulted when the launch queue is empty after
the normal eligible set is computed, and again whenever capacity frees up and the
queue is still empty. Generated tasks fill spare capacity — they do not preempt
real work (they sit at P3 unless a milestone or the user raises them).

**Restraint:** a generator emits only work that is genuinely useful and bounded;
the retro (§2 flow 9) reviews generator output and can propose retiring or tuning
a generator. Default or user-configured, a generator's config shape is flow 11's
business.

**Write owner:** the user configures generators through the UI (events); the core
runs the configured generators and creates the rows they emit.

### 1.18 `milestone` — the roadmap as a first-class object

A milestone is a named roadmap goal the user defines — for example "next release,"
"before v1," "after v1," or a version like "v0.3." The experiment had a roadmap
(`docs/plan/roadmap.md`) but could not pin it down in the agent loop; the core
makes the milestone a first-class field so roadmap work is computed, not prose.

**Shape:** milestones are a **linear sequence** — next release, before v1, after
v1, a version like "v0.3" — each with a name, an optional target (a checkable
condition or a date), and the tasks that serve it. A task declares the milestone
it serves (its `milestone` field); the planner job and the generators propose
tasks for the active milestone. Optionally a milestone carries:

- a **cosmetic group** (e.g. "pre-v1" / "post-v1") — grouping is visual in the
  UI, never structural; the sequence stays linear;
- an **auto-proceed condition** for what happens at its end:
  `release(<checkable condition>)` — the sequence proceeds when the condition
  holds (e.g. a release was made); `hard-stop` — the sequence pauses until the
  user proceeds it; `continue` — it proceeds with no release event.

**The immediate tier.** A task that declares no milestone is not unplanned — it
is *immediate*: ad-hoc work that sorts ahead of every milestone (§1.2, §1.5).
Ad-hoc tasks never need to define a milestone. **Migration:** at import, every
existing task is assigned a milestone — proposed by the planner, confirmed by the
user through the UI — or explicitly kept as immediate; no task stays
un-milestoned by accident.

**How the factory uses it:** work is ordered so the nearest milestone advances —
after P0 emergency response and the immediate tier, the milestone band follows
the linear sequence (§1.5). The planner job and the generators propose tasks for
the active milestone. Milestone progress (what is done, what is open, what is
blocked on a decision) is rendered in the UI (§2 flow 10). A milestone the user
marks done, or whose auto-proceed condition holds, stops pulling new tasks
toward it.

**Write owner:** the user creates, orders, groups and sets auto-proceed
conditions for milestones through the UI (events); the core stores them, sets
each task's milestone from its declaration, and computes progress. The planner
job proposes tasks and migration assignments but never sets a milestone's state.

### §1 open questions

Resolved in review round 1 (2026-12-13): priority gains a P0 emergency tier
(§1.5); the standing-order knob set is dissolved into single-purpose knobs plus
default modes (§1.6); model tiers are mechanical/standard/complex/frontier
(§1.10); a runtime that cannot count turns is budgeted on tokens only (§1.11);
the §1.3/§1.14 defaults are confirmed, with a new requirement that the UI make
every knob's value and effect visible (§1.6, §2 flow 10).

Resolved in review round 2 (2026-12-13): generators are **config, not code** —
the exact config shape is settled when §2 flow 11 is drawn (§1.17); milestones
are a **linear sequence** with optional cosmetic grouping and auto-proceed
conditions (`release` / `hard-stop` / `continue`), and tasks declaring no
milestone form the **immediate tier** that sorts first after P0, with a
migration rule at import (§1.18, §1.2, §1.5); the tier → model mapping is
**user-managed runtime config** that evolves over the factory's life, and Fable
is an Anthropic model tier above Opus (§1.10).

No §1 open questions remain. Details deliberately deferred to the flows:
generator config shape (flow 11), job-kind → tier map reconfirmation (flow 5),
tier → model mapping as runtime config (D-rt).

## 2. Flows

*Each flow to be drawn end to end: states, guards, events, UI, and the refusals
that make it deterministic. Reviewed one at a time.*

| # | Flow | Must cover |
|---|---|---|
| 1 | Task lifecycle | Creation → archive: every state, legal transition, guard and detection rule (dead, checkpointed, red, conflict); the fixer round ladder; relaunch-not-resume |
| 2 | Decision | Draft → Held/Open → answered → carried → logged; what blocks what (waits_on); defaults for easily reversible decisions; one-by-one presentation |
| 3 | Knobs and defaults | The single-purpose knob set (§1.6); hands-off and fill-to-cap as default modes; gates read knobs every tick; change is an event, effective next tick; the UI surfaces each knob's value and its effect on state |
| 4 | Scheduling and fill | Eligible set (unblocked ∧ deps done ∧ no open blocking decision), the gate table, capacity, dispatch N jobs, one binding constraint printed per refusal; never idle with eligible work; when the eligible set runs dry, consult generators (§1.17) |
| 5 | Job / agent | Dispatch a job to an **agent runtime through a runtime interface — not pinned to claude**; progress and budgets from the runtime's stream; typed result → transition; death → fresh relaunch; brief as the only durable state. **Hybrid remote/local runtimes wanted**; `claude -p` is the first validated local runtime |
| 6 | Landing | Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop fixer; merge-queue awareness; no force-push |
| 7 | Steering | Free text → steward job → typed proposals → user confirms → rows/decisions; every applied steer undoable |
| 8 | Recovery and resilience | Boot reconciliation after crash or power loss; state durability; job adoption; external watchdog restart + notify; no human step |
| 9 | Retrospective | Daily deterministic metrics → judgment job → findings → changes as PRs → apply → next retro checks the predicted effect |
| 10 | User surface | Blocked-on-you, one-by-one decisions, approvals, feed, Pause, knobs with value and effect visible (§1.6), milestone progress (§1.18); everything rendered from state, never hand-edited |
| 11 | Generators and milestones | Generator **config shape** and firing when the queue runs dry (§1.17); emitted-task lifecycle; milestone linear sequence, immediate tier, auto-proceed conditions, planner and generator targeting (§1.18); milestone progress computation |

### Note on flow 5 — agent runtimes

The core is not pinned to claude. The job runner talks to a **runtime interface**;
a runtime is an adapter that takes a runtime-neutral job spec (brief in, typed
result out) and runs it. Runtimes in scope: local `claude -p` (validated on the
Team seat), and **hybrid remote/local** execution the user is actively interested
in. Which remote runtimes, their auth, model and budget handling, and how budgets
are counted uniformly across runtimes are open (§6, D-rt). The artifacts'
"agent-adapter layer" (lessons-learned §14.2) is this: brief-as-durable-state,
relaunch-not-resume, model tiers and turn budgets live in the adapter, not the
core's policy.

## 3. State and durability *(fork 1 — open)*

Where state lives, and how it survives power loss. Options:

- **(a, rec) SQLite live + JSONL snapshots.** SQLite as the live store (append-only
  events + task/decision state); periodic JSONL committed to git for history; the
  web UI is the only human surface. No markdown state.
- **(b) Event log in git as source of truth.** The old stage-2 design: event log in
  git is the truth, SQLite a rebuildable projection, `board.md`/`decisions.md`
  rendered with a do-not-edit header.
- **(c) Keep markdown state files.** Closest to the experiment, but keeps the
  error-prone surface a web UI would replace.

Resilience (principle 4) constrains all three: crash-consistent writes, fsync/WAL,
idempotent replay, boot reconciliation. To be settled by drawing the state and
recovery flows.

## 4. The action layer *(fork 2 — open)*

How the core performs real-world actions (PRs, landings, CI, host). Options:

- **(a, rec) Reuse the proven scripts as the action layer.** The core owns state,
  scheduling, gates and UI; deterministic scripts (`land.sh`, lander, reapers,
  `usage.sh`, checks) are called as subprocess actions and absorbed one by one
  later. Cheapest to a working loop; keeps the encoded lessons.
- **(b) Clean reimplementation in the core.** One language, one codebase; scripts
  retired as each duty is reimplemented and tested. Cleaner, but every refusal and
  cap must be re-earned.
- **(c) Freeze scripts, call only, never absorb.** Fastest, but two codebases and
  lessons split across them.

To be settled by drawing the landing and action flows.

## 5. What dissolves, and why

These were artifacts of an LLM orchestrator session; the core replaces them:

- `memory/` and `traps.md` → rules become checks, config and tests.
- `handoffs/` → the event log and boot reconciliation replace restart notes.
- `## Now` → a rendered UI view.
- Receipts and the `work` single-writer command family → the core owns all writes;
  the event log is the audit trail.
- `board.md` / `decisions.md` as hand-edited state → generated views or the web UI
  (pending fork 1).

## 6. Open decisions

*One at a time, each with effort and reversibility, following the user's decision
contract.*

| # | Decision | Status |
|---|---|---|
| D-f1 | State store (§3) | Open — rec (a) |
| D-f2 | Action layer (§4) | Open — rec (a) |
| D-rt | Agent runtime abstraction: which runtimes first, remote auth/model/budget handling, runtime-neutral job spec (§2 note) | Open — user wants hybrid remote/local, not pinned to claude |
| D-tier | Tier → concrete model mapping; four tiers fixed (§1.10) | Resolved (2026-12-13) — mapping is user-managed runtime config that evolves over the factory's life; Fable is an Anthropic tier above Opus |
| D-seat | The Team-seat question (U-1 in the old proposal) | Deferred — less binding if not pinned to claude/subscription |

## 7. Build order

*Implementation starts only after §1 and §2 are fully drawn and reviewed. Stages,
each useful alone, with a measure:*

- **A. State + vocabulary.** Event log / projection / rendered state + import of
  the frozen workspace state. Read-only core. Measure: it renders the frozen state
  correctly and survives a `kill -9` + reboot.
- **B. Scheduler + job runner + gates.** Dispatch jobs to a runtime; gates (STOP,
  usage, load, disk, blast radius). Dry-run, then live on a small queue. Measure:
  no idle with eligible work; no wrong stop.
- **C. Landing + cleanup.** Pre-check → merge → cleanup → archive; red fixers.
  Measure: zero hand PR actions for a week.
- **D. Judgment jobs + UI + retrospective.** Decision drafting, steering,
  approvals, the web surface, the daily retro. Measure: the user stops opening
  files and sessions.