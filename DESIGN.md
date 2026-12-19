# factory-core — design

**Status: design phase. No implementation yet.** This document is the single
reference the build starts from. It is a living document; §6 lists what is open.
Implementation starts only after §1 (formal vocabulary) and §2 (flows) are fully
drawn out and reviewed.

Origin: the puddle-workspace dark-factory experiment (2026-08-18 → still running
at 2026-12-18: a weekly-limit stop on 12-12, restarted by the user 12-16, v0.3.0
published 12-18 — `PuddleDarkFactory/07-validation-2026-12-19.md` §E), distilled
into the `PuddleDarkFactory` research artifacts. The workspace is **not frozen**;
evidence cited here names the commit it was read at. The orchestrator — a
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
   back from a dead machine needs no human step. **The core runs on a separate
   small always-on VM / cloud box, not on the user's desktop or WSL** (confirmed
   2026-12-19). Evidence: 2026-12-01 the WSL user slice closed and systemd
   SIGKILLed `user@1000.service`, taking the lander, pr-watch, heartbeat and the
   agents with it; the user's PC was powered off on 12-13 and on 12-18 (~18:40Z,
   with uncommitted briefs and 2,045 unpushed trail lines); and after every
   weekly-limit stop nothing restarted the loop when the window reset (12-05: reset
   6.75 h before anyone restarted) (validation §A.2, §A.8, §E; the 12-13 power-off
   is from the user's 2026-12-19 answer, not re-checked in the trail).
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

**Autonomy boundary** (verified, workspace
`work/memory/feedback_orchestrator_merges_every_pr.md` at `816608f5f`, user
2026-12-17: "Owner merges is the anti-thesis of this whole dark factory"): the
factory merges every PR, including product PRs into `main`. The user is asked
only for decisions that cannot be derived; the only owner-gated step of a
release is the final publish approval in the GitHub release environment.
**Hands-off is permanent** (confirmed 2026-12-19): there is no present/away
switch; reversible decisions always default and log, and the user corrects
afterwards.

## 1. Objects and formal vocabulary

*Final 2026-12-13 after two review rounds; **reopened and revised 2026-12-19**
after the validation pass (`PuddleDarkFactory/07-validation-2026-12-19.md`)
found that several §1.3/§1.4/§1.6/§1.14 values were copied from stale docs, not
from code. Changed on 2026-12-19: §1.1 (relaunch-cap classification, structured
`prs` column, stale brief = alert, `parked`), §1.2 (who may create immediate-tier
rows), §1.3 (host tags + measured reservation replace slot classes; live values),
§1.4 (file overlap + area cap replace the radius budget), §1.5 (creation sources
and milestones), §1.6 (`weekly_ignore` dropped, `release_go`, hands-off
permanent), §1.14 (pace + reserve, reset from the limit error), §1.15 (stale
brief), §1.17 and §1.18 (generated and harvest rows must target a milestone).
Each changed decision is labelled inline: **verified** (evidence, with file and
commit), **confirmed** (the user, with date) or **judgment** (a proposal, not
settled). Every flow in §2 references these.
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
| Resource classes | build / laptop / none, plus host lanes | Hosts registered with tags; tasks declare required tags; admission by a measured resource reservation (§1.3) |
| Overlap groups / blast radius | Rows tagged by area, inferred from task text | Declared files and area on the row; same-file hard hold plus a per-area cap; the core reads it, never infers it (§1.4) |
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
list, a user steer, a lifted order's deferral.) **`parked`** — whether it survives
as a row state at all is a **judgment** (open). Confirmed 2026-12-13 (Q1): a task
whose finish needs a held decision results in a **follow-up task carrying the
context**, not a silently parked row; the experiment's `parked` meant exactly
this (verified, board-archive / `decisions.md` `## Parked`, see STATUS Q1).

**PR linkage is a structured column** (confirmed 2026-12-13, Q2): every row
carries `prs` — the PR numbers the core links to it. Every rule below that needs
"the row's PR" reads `prs` and the PR's state on GitHub. The core string-scans no
free-text field anywhere.

**Transitions:**

| from → to | trigger | guard |
|---|---|---|
| queued → running | dispatch | eligible (§1.2), no STOP (§1.6), host admits (§1.3), usage admits (§1.14) |
| queued → paused | focus list or user steer | the area is on `focus` (§1.6) or the user event says so |
| paused → queued | computed | its wait condition ended — a dep `done`, a decision answered, a PR in `prs` merged; read the PR, never the row's prose |
| running → queued | relaunch | worker dead (§1.1) and relaunches < RELAUNCH_MAX (2); stamps `relaunched <UTC>`. A planned `checkpoint:` death (§1.11) does not count |
| running → blocked | relaunch cap reached, or hard blocker | relaunch count = RELAUNCH_MAX → reason `relaunch-cap`, and an **investigator job is dispatched to classify the deaths** (confirmed 2026-12-19); or a user/irreversible hold |
| blocked → queued | investigator result: infrastructure | the deaths were infrastructure (network, host, usage limit): requeue with backoff; these deaths do not count against RELAUNCH_MAX (confirmed 2026-12-19). This is the only way out of `blocked` besides drop |
| blocked → (redesign) | investigator result: task-caused | escalate: a **redesign decision** (flow 2) plus a **follow-up task carrying the context** (confirmed 2026-12-19). What happens to the original row — dropped as superseded by the follow-up, or kept `blocked` — is **open** |
| running → done | worker's typed result | brief exists and validates (§1.15); or computed: every PR in `prs` merged and no land process |
| queued/paused/blocked → dropped | user event | via the UI only. Recovery from a user/irreversible `blocked` is drop-only (confirmed 2026-12-13, Q3; superseded for the relaunch-cap case by the two rows above) |
| parked → queued | user event | unpark — only if `parked` survives (judgment above) |
| done/dropped → archived | archive step | automatic, same tick |

**Detection (computed, never stated):**

- `dead`: a `running` row with no liveness evidence — no `launched`/`relaunched`
  stamp under LIVE_STAMP_H (6 h), no live process for the task, no brief commit
  under BRIEF_COMMIT_MIN (60 min), no open/merged/unreadable PR in `prs`, no
  lander request. Dead → fresh relaunch from the brief; at the cap → `blocked` +
  classification (above).
- `stale-running`: a `running` row whose brief `Updated` is older than
  STALE_BRIEF_H (3 h) raises an **alert, never a relaunch** (confirmed
  2026-12-13, Q2). Only `dead` (no liveness evidence at all) relaunches.
- `waiting-on-pr`: a row whose `prs` holds an armed, queued or merged PR holds no
  reservation (§1.3 capacity); it is not dead and not launchable.

**Write owner:** the core only. A worker's typed result *proposes* a transition;
the core applies it after its own checks. A job never writes state.

### 1.2 `launch_queue` — the computed "Next to launch"

Not a list anyone writes; the scheduler computes it every tick from state.

**Eligibility predicate.** A row is *eligible* iff: state = `queued` ∧ every dep
is `done` (§1.9) ∧ every needed decision is `answered` (§1.7) ∧ its area is not on
the `focus` pause list (§1.6) ∧ `stop` is off (§1.6) ∧ usage admits the row
(§1.14). Host admission (§1.3) is a second, separate filter: eligible rows are
ordered, then admitted while a matching host admits them.

**Ordering (total and deterministic):** (1) P0 emergency response first,
pre-empting everything (§1.5). (2) Immediate tier: tasks declaring no milestone
first (§1.18). Only user, alert and decision sources can create an immediate
row; generator- and harvest-produced rows must target a milestone and the core
refuses them otherwise (confirmed 2026-12-19), so generated work never sorts
ahead of milestone work. (3) Milestone band: linear order, nearest active
milestone next (§1.18). (4) Priority P1 → P3 (§1.5); when the cap is tight, product and alert
work launches before same-priority backlog. (5) No row alongside a same-file
overlap, and at most FILL_AREA_CAP rows per area (§1.4). (6) Oldest first (creation time). (7) Task id ascending.
Rows enter the queue through the ordered row-source ladder
— alerts/red PRs/flakes → queued rows whose wait ended → loose ends of the last
day's briefs → planner specs → quality work → CI measurements — which is flow 4's
business, not this definition's.

**Fill mandate.** The queue may not end with eligible work, free capacity and no
stop: that is a failed tick. Every stop names one of exactly four facts — a
STOP, the usage stop line, a measured host/runner limit (citing the number), or
a named shortage of useful work after the ladder was tried and the generators
were consulted (§1.17) — as an `idle_reason` with a UTC stamp, invalid after
IDLE_REASON_STALE_H (2 h). A self-made cap is not a value this field can hold;
there is no code path that produces one.

**Write owner:** the core computes; there is nothing to write. The dashboard
(§1.16) renders it.

### 1.3 `host_tags` and admission

*Revised 2026-12-19. The fixed slot classes of the 2026-12-13 draft (`build`,
`linux-host`, `windows-host`, `windows-host-perf`, `none`, `user`) are replaced.*

**Hosts and tags** (confirmed 2026-12-19). A host — a build box, a Windows host,
a remote workspace — **registers with the core carrying tags**. Connections to
remote workspaces and hosts are configurable and dynamic: a host can join or
leave without a code change. A task **declares the tags it requires**; it may
run on any registered host whose tags cover them. How the experiment's
exclusivity rules map onto tags (windows-host at most 3 at once and never
alongside a perf run; a perf run exclusive on its host) is **open** — part of the
reservation item below; a tag set is not yet a design for exclusivity.

**Admission by resource reservation** (confirmed 2026-12-19, direction; mechanics
open). A task is admitted to a host only if the host can reserve the task's
expected resources. The reservation size is **measured, never estimated by an
LLM**: the core records each run's peak cores, RAM and disk on its host;
a task's reservation is the **p90 of those peaks for its task class / tag set**,
with a conservative default until about 5 samples exist. **Open item** — the user
said it "needs a good hard look", since the core now owns the resources:
reservation expiry, accounting (what is charged when, released when), what a
task waits on when no host can reserve, and what defines a "task class". The
experiment's post-12-12 answer to self-inflicted host overload is precedent, not
design: `sandbox-disk-gate.sh` reservations with TTL and flock, per-owner lane
cap 2, 3 GB/row disk accounting (validation §A.11).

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
| nominal cap | CAP 100 — no hard cap since 2026-11-16 | `fill-to-cap.py` |
| desktop ceiling | 0.75 × cores (`LOCAL_CEILING_X`; standing order 10, 2026-12-10), PSI 80, free RAM 10 % | `fill-to-cap.py` |
| desktop ramp | a launch counts 2 cores (`FILL_LOCAL_RAMP_CORES`) for 15 min (`RAMP_MIN`); fixers exempt | `fill-to-cap.py` |
| build-output cap | 300 GB WARN / 450 GB FAIL (`HEALTH_SCRATCH_WARN_GB` / `_FAIL_GB`, `52d3a8dac`, 2026-11-18) — not 150 | `health.sh` |
| desktop disk (C:) | 25 GB FAIL / 60 GB WARN | `health.sh` |
| sandbox disk | floor 25 GB (`HEALTH_HOST_FAIL_GB`), plus 3 GB per launched row (`FILL_DISK_PER_ROW_GB`, T-3606) | `fill-to-cap.py` |

Back-pressure is not a host property: open task PRs over 25 (`BP_OPEN_PRS`),
conflicts + queue drops + lander exits over 5 in the window (`BP_CONFLICTS`) hold
*launches*; fixer rows are exempt (verified, `fill-to-cap.py` at `816608f5f`). A
red develop holds no build row (`FILL_DEVELOP_RED` default `ignore`; verified) —
whether the core keeps that is a **judgment**, not re-decided here.

**The `user` class** (needs the user present, never auto-launched) — **judgment**:
under permanent hands-off (confirmed 2026-12-19) there is no presence switch, so
a "needs the user" row is better expressed as a decision the task `needs`
(§1.9) than as a host property. Proposed: drop the class. Not settled.

**Capacity detection.** A running row counts as live iff it has liveness
evidence (§1.1); a row waiting on a PR or sitting in the lander holds no
reservation until a fixer is stamped for it. The report copies the numbers from
the same computation: "N running, M eligible, K created; binding: <constraint>".

**Write owner:** the core. Required tags are row data written at creation;
hosts register through configuration; reservations are core data computed from
recorded peaks; limits are config knobs (§1.6 covers how knobs change).

### 1.4 `footprint` — file overlap and area cap

*Revised 2026-12-19.* Row metadata, declared and never inferred from task text:
the **files** the row will change and its **area** tag.

**Admission rule** (verified, `work/scripts/fill-to-cap.py` at `816608f5f`;
per wave, in `launch_queue` order):

- **Hard hold on same-file overlap.** A row is held while it names, or its open
  PR changes, the same *file* as a running row or an open PR (`FILL_OVERLAP`
  default `file`, introduced 2026-12-01, `44b8ac66f`). Crates, area tags and
  keywords no longer hold; any other collision is resolved by the land step's
  merge of develop and by the fixers.
- **Per-area cap.** A row tagged with an area is held while FILL_AREA_CAP (2)
  rows of that area are already running or chosen earlier in the pass (T-3628,
  `dd33402d6`, 2026-12-17: seven concurrent `ui` landings held 3 remote-check
  lanes for over 4 h).
- Fixer rows and read-only rows are exempt from both. A row that overlaps
  nothing costs nothing; independent rows launch in any number.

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
§1.18) → priority → overlap admission (§1.4) → age → id. Tie-break inside
a priority when the cap is tight: product and alert work first.
Priority is a row field, never status-cell prose.

**Write owner:** the core at creation, by the row's source (red-develop, red-PR
fixers and auto-fixers → P0; alerts → P1; decision-driven rows → queued with the
priority of what they unblock, never a launch of their own). The user may change
it through the UI; the change is an event, effective next tick.

**Sources and the immediate tier** (confirmed 2026-12-19). Only user, alert and
decision sources may create a row with no milestone (the immediate tier, §1.18).
Generator- and harvest-produced rows must target a milestone (default: the
active one); the core refuses them otherwise. This is what keeps §1.17's
"generated work never pre-empts real work" true: a P3 generated row sits in the
milestone band, never in the immediate tier ahead of it.

### 1.6 `knobs` — the single-purpose controls

The old "standing orders" is **not** a settings section; it is dissolved. Each
order was absorbed into a default mode, a single-purpose knob here, a generator
(§1.17) or a milestone (§1.18). What remains are the genuine single-purpose
knobs. The gates read them every tick; changing one is an event, effective next
tick. Every knob has exactly one purpose and no interaction with the others.

| knob | was | semantics |
|---|---|---|
| `stop` | order 0 | `off` \| `on(reason, end)`. `end` is `checkable(<command or file condition>)` — the core lifts it on the first tick the condition holds — or `user(<why it cannot be checked>)`. A STOP with no end is refused. Blocks launching only: queueing, reconciling, fixers and merge upkeep continue. |
| `usage` | order 1 | thresholds of §1.14 and the reserve share (size **open**). No `weekly_ignore`: dropped (confirmed 2026-12-19); it inherited a stale default — weekly pacing has been on in the experiment since D-418 (verified, `fill-to-cap.py` `FILL_USAGE_7D` default `enforce`, `fe3ea9421`, 2026-12-17) |
| `cap` | order 3 | nominal CAP (100); the real limits are §1.3's reservation and measured limits |
| `desktop_load_pct` | order 10 | 75 (§1.3; verified live as `LOCAL_CEILING_X` 0.75 at `816608f5f`). It protects the user's desktop *as a host*; the core itself no longer runs there (§0 principle 4). Whether a per-host load ceiling survives next to reservation admission is part of the §1.3 open item. |
| `focus` | order 13 | list of paused areas: new rows in a paused area are refused; row sources come from the named focus |
| `release_go` | order 11 | durable go per version, with patch-retry, and its condition list (feedback rows done/dropped/held-with-reason, develop green, no open task PR). The factory merges every PR, including into `main`; the **only owner-gated step is the GitHub release-environment approval**, which the loop never waits on (verified, workspace `work/memory/feedback_orchestrator_merges_every_pr.md` and `feedback_release_go_given.md` at `816608f5f`, user 2026-12-17) |

**Default modes, not knobs.** Two old orders are permanent operating modes and
are not tunable:

- **Hands-off is the default mode — permanently** (confirmed 2026-12-19: no
  present/away switch). The factory always runs; it never waits on the user and
  only slows for operational limits (usage burn, host reservation, disk,
  back-pressure). Reversible decisions always default and log; the user corrects
  afterwards. Its desktop performance concern is the `desktop_load_pct` band
  above.
- **Fill-to-cap is the default mode.** The scheduler always fills to capacity
  (§2 flow 4); merge-queue depth is *not* a throttle — fixed in code. An empty
  queue is met by generators (§1.17), not by idling.

Orders 2 (landing hold), 4 (short tasks only), 7 (no Windows interop) and 9 (the
v0.1 night) were session-scoped and lifted; they do not become knobs. A landing
hold is the lander's off-switch; an interop limit lives in host tags (§1.3); a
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

### 1.14 `usage_state` — stop, soft landing, judge, pace + reserve

*Revised 2026-12-19.* One state machine, all code. Samples: the account's 5 h and
7 d usage feed, every tick and every heartbeat poll — and the runtime's limit
errors, which outrank the feed (below).

**States:** `ok` (both windows under 70 %) · `judge` (5 h ≥ 70 %, below 90 %) ·
`stop` (either window ≥ 90 %, or a limit error) · `stale` (data missing — no
verdict; the UI says so). Thresholds are the knobs USAGE_STOP_PCT (90) and
USAGE_JUDGE_PCT (70) (confirmed 2026-12-13, round 1); 70 % is never a cap on the
week — the state machine has no other input, so a self-made threshold is
impossible (the 2026-10-26/27 idle night).

**Pace across the window** (confirmed 2026-12-19). Burn rate per window: used ÷
elapsed share of the window. Projected over 100 % ⇒ launch nothing; over
BURN_HALF (85 %) of the pacing line ⇒ at most PACE_SLOW_ROWS (2) rows per pass
(verified, `fill-to-cap.py` `USAGE_SLOW_PCT` 85 / `PACE_SLOW_ROWS` 2 at
`816608f5f`; the 2026-12-13 draft's "half a batch" assumed a batch that does not
exist). Both windows pace; the 7 d window gates like the 5 h one — there is no
`weekly_ignore` (§1.6). These gate *within* a state; fixer rows for a red PR or
red develop are exempt (verified, same file).

**Reserve** (confirmed 2026-12-19). A fixed share of each window is held back
for the user's own interactive use and for P0 fixers; other work paces against
the window minus the reserve. **Reserve size: open.** How the reserve relates to
the `stop` line and to Q5 (a new P0 fixer under `stop` is queued, launched on
reset) is part of the same open item.

**Effects:** `ok` — full launch. `judge` — small and standard work may start;
`frontier`-tier and long work waits for the window. `stop` — launch no new task,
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
about 6 h behind the real limit (confirmed 2026-12-19).

**Tension with D-rt (open).** The 5 h / 7 d windows are specific to the
Anthropic subscription; the core is not pinned to one runtime (§2 flow 5 note).
How usage budgets are defined per runtime is open (§6, D-rt and known gaps).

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
STALE_BRIEF_H (3 h) = alert, never a relaunch ground (confirmed 2026-12-13, Q2;
§1.1); a brief running over BRIEF_COMMIT_MIN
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
class. **Every generated or harvested task targets a milestone** — default: the
active one — and the core refuses one that does not (confirmed 2026-12-19).

**Firing rule:** a generator is consulted when the launch queue is empty after
the normal eligible set is computed, and again whenever capacity frees up and the
queue is still empty. Generated tasks fill spare capacity — they do not preempt
real work: they sit at P3 inside the milestone band, never in the immediate tier
(§1.2, §1.5), unless the user raises them.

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
Ad-hoc tasks never need to define a milestone. **Only user, alert and decision
sources reach the immediate tier**; generator- and harvest-produced tasks must
target a milestone (default: the active one) and the core refuses them otherwise
(confirmed 2026-12-19). **Migration:** at import, every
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

Details deliberately deferred to the flows: generator config shape (flow 11),
job-kind → tier map reconfirmation (flow 5), tier → model mapping as runtime
config (D-rt).

**Reopened 2026-12-19** after the validation pass (header above). Confirmed that
day: usage pace + reserve, `weekly_ignore` dropped, reset from the limit error
(§1.14); hands-off permanent (§1.6); host tags + reservation measured per task
class (§1.3); relaunch-cap classification (§1.1); generated/harvest rows must
target a milestone (§1.2, §1.5, §1.17, §1.18). Verified the same day against
the workspace code: §1.3 live limits, §1.4 file overlap + area cap, §1.6
`release_go` autonomy boundary. **Open again in §1:** reservation mechanics
(§1.3), reserve size and per-runtime budgets (§1.14), the fate of the original
row after a task-caused relaunch-cap escalation (§1.1), and the judgments on
`parked` survival (§1.1), the `user` class (§1.3) and red-develop not holding
builds (§1.3). See §6 known gaps.

## 2. Flows

*Each flow to be drawn end to end: states, guards, events, UI, and the refusals
that make it deterministic. Reviewed one at a time.*

| # | Flow | Must cover |
|---|---|---|
| 1 | Task lifecycle | Creation → archive: every state, legal transition, guard and detection rule (dead, checkpointed, red, conflict); the fixer round ladder; relaunch-not-resume; relaunch-cap classification — **drafted below; Q1–Q5 and the 2026-12-19 answers applied, not final** |
| 2 | Decision | Draft → Held/Open → answered → carried → logged; what blocks what (waits_on); defaults for easily reversible decisions; one-by-one presentation |
| 3 | Knobs and defaults | The single-purpose knob set (§1.6); hands-off and fill-to-cap as default modes; gates read knobs every tick; change is an event, effective next tick; the UI surfaces each knob's value and its effect on state |
| 4 | Scheduling and fill | Eligible set (unblocked ∧ deps done ∧ no open blocking decision), the gate table, host tags + reservation (§1.3), dispatch N jobs, one binding constraint printed per refusal; never idle with eligible work; when the eligible set runs dry, consult generators (§1.17) |
| 5 | Job / agent | Dispatch a job to an **agent runtime through a runtime interface — not pinned to claude**; progress and budgets from the runtime's stream; typed result → transition; death → fresh relaunch; brief as the only durable state. **Hybrid remote/local runtimes wanted**; `claude -p` is the first validated local runtime |
| 6 | Landing | Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop fixer; merge-queue awareness; no force-push |
| 7 | Steering | Free text → steward job → typed proposals → user confirms → rows/decisions; every applied steer undoable |
| 8 | Recovery and resilience | The core runs on a **separate small always-on VM / cloud box**, not the user's desktop/WSL (confirmed 2026-12-19; evidence §0 principle 4: WSL user-slice SIGKILL 12-01, PC power-off 12-13 and 12-18, no restart after usage reset); boot reconciliation after crash or power loss; state durability; job adoption; external watchdog restart + notify; automatic resume at the usage reset time read from the limit error (§1.14); no human step |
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

### Flow 1 — Task lifecycle (draft)

*Draft, 2026-12-13; **revised 2026-12-19**: the Q1–Q5 answers (2026-12-13) and
the 2026-12-19 answers (relaunch-cap classification, host tags, milestone rule)
applied. Not final: awaits the judgment audit and the user's review. Consistent
with §1 (revised 2026-12-19): the state
set and transition table are §1.1's, the ordering is §1.2's, the gates are §1.3's and §1.4's,
the budget rules are §1.11's. Grounded in the experiment: README steps 2/4/4a/4b/4c/7
and the scripts they name (`launch.sh`, `find-dead.sh`, `fix-unattended.sh`,
`close-merged.sh`, `archive-split.py`, the lander re-land), traps `checkpoints`,
`fresh-fixer`, `resumed-checkpoint`, `decision-rows`, `under-launching`,
`orchestrator-idle`, and lessons-learned §5, §10.2, §14. Where the core deliberately
differs — a deterministic program replaces the LLM session that worked the ACTIONS
list — it is marked. Answered questions and what stays open are at the end.*

A row's life: **created → queued → running → (done | dropped) → archived**, with
`paused`, `blocked` and `parked` as the held states in between. Every state word is
§1.1's; stamps, PR citations and reasons are structured fields the core writes next
to the state, never prose in it.

#### 1. Creation

**Row sources.** Rows enter through the ordered ladder of §1.2 (its mechanics are
flow 4's); flow 1 fixes what each source produces and what every row must carry.

| source | row produced | priority at creation (§1.5) |
|---|---|---|
| alerts, red PRs, flakes | red-develop fixer, red/conflict/queue-failed PR fixer, auto-fixer; a flake gets a root-cause row (a rerun only gathers evidence; a *shown* platform outage gets a plain rerun and the evidence, no row) | **P0** for red-develop, red-PR fixers and auto-fixers; the flake root-cause row takes the priority of the work it unblocks |
| decision answers (§1.12) | the rows the answer's `carried_by` names — created by the answer event, in the same tick | the priority of what they unblock; **never a launch of their own** (§1.5, traps `decision-rows`: the experiment's failure was a decision row written `running` and spawned in the same step) |
| planner specs | the planner job proposes rows for the active milestone (§1.18); drift claims (`spec-claims`-equivalent suspects) come first | P2 for MWE/core work, per what it unblocks |
| generators (§1.17) | config-driven rows, emitted when the eligible set runs dry; **must target a milestone** (default: the active one), refused otherwise (confirmed 2026-12-19) | **P3** unless the user raises them |
| user / steer (flow 7) | free text → steward job → typed proposals → user confirms → rows; a user may order a row started in words — the only exception to queued-only (§1.5) | whatever the user sets |
| follow-up harvest | loose ends ("not run", "not verified", "assumed", follow-ups) of recent briefs turned into rows; **must target a milestone** (default: the active one), refused otherwise (confirmed 2026-12-19) | the priority of what they unblock |
| relaunch-cap escalation (§1.1) | a follow-up task carrying the context of a task-caused relaunch-cap escalation, alongside a redesign decision (confirmed 2026-12-19) | **judgment**: the priority of the original row |
| held decision at finish (Q1) | a follow-up task carrying the context, with `needs` on the held decision (confirmed 2026-12-13) | **judgment**: the priority of the original row |

**What a row must carry at creation** — the core validates every field and refuses
the row otherwise:

- `id` (unused across the active board and the archive), task text, name (IDs with
  names everywhere, user contract).
- `priority` ∈ {P0, P1, P2, P3} (§1.5). The core sets it from the source (table
  above); the user may change it through the UI — an event, effective next tick.
  P4 and any other value are refused.
- required host tags (§1.3; confirmed 2026-12-19, replacing the fixed slot
  class). What the core refuses about a tag set (an unknown tag, an empty set) is
  open with §1.3.
- `footprint` (§1.4): declared files and area tag. Never inferred from task text.
  A row declaring no files holds nothing on file overlap (verified: the radius
  budget and UNKNOWN_RADIUS are off in the experiment since 2026-12-01).
- `prs` (§1.1): the structured PR column, empty at creation; the core fills it
  when a PR is linked (confirmed 2026-12-13, Q2).
- `milestone` (§1.18): declared, or the row is **immediate** (no milestone — sorts
  first after P0) — only for user, alert and decision sources; a generator or
  harvest row without a milestone is refused (confirmed 2026-12-19). At import,
  every existing task is assigned a milestone or kept explicitly as immediate;
  none stays un-milestoned by accident.
- `deps` / `needs` (§1.9): every named id must exist; a cycle anywhere in the graph
  is a refusal — no row in a cycle is eligible, and the cycle is reported with its
  members.
- For decision-driven rows: the `carried_by` linkage of the answering decision
  (§1.12) — the row exists *because* the answer named it.

**Creation refusals** (each leaves the board unchanged and names the binding fact):
duplicate id; priority outside P0–P3; dep or need naming an unknown id; a new row
in an area on the `focus` pause list (§1.6); a decision-driven row created as
`running` or launched on its own; a generator or harvest row with no milestone
(confirmed 2026-12-19).

#### 2. The state machine

§1.1's transitions, drawn with the checks the core runs on apply. "Proposer" is who
may start the transition: a job's typed result only ever *proposes* — the core
applies it after its own checks, or refuses it (§1.1 write owner). The core
initiates everything else.

| from → to | trigger | guard | checks the core runs on apply | proposer |
|---|---|---|---|---|
| queued → running | dispatch (§1.2) | eligible; no STOP (§1.6); a host with the required tags admits (§1.3); usage admits (§1.14) | row is `queued` (a second launch of one row is refused); row is on the computed `launch_queue`; host tags match, the reservation fits, same-file overlap and the area cap admit (§1.4), usage pace and reserve admit — every refusal names its binding constraint | core only |
| queued → paused | focus list or user steer | area on `focus`, or the user event says so | event valid; the pause reason is a structured field | core (from events) |
| paused → queued | computed | its wait condition ended | re-read the world, never the row's prose: a dep reached `done`, a needed decision `answered`, a PR in `prs` merged | core only |
| running → queued | relaunch | dead (§1.1) or checkpointed (§1.11) | liveness predicate evaluated (below); relaunch count < RELAUNCH_MAX (2) unless the death was a planned `checkpoint:`; stamp `relaunched <UTC>`; the brief is re-rendered into a fresh job | core only |
| running → blocked | relaunch cap reached, or hard blocker | relaunch count = RELAUNCH_MAX; or a user/irreversible hold | the cap check (count = 2) → reason `relaunch-cap` and an **investigator job dispatched to classify the deaths** (confirmed 2026-12-19); the hard blocker names its reason; a job may *propose* blocked with a reason — the core applies it only after its checks | core (cap); job proposes the hard-blocker case |
| blocked → queued | investigator typed result: `infrastructure` | the row is `blocked` with reason `relaunch-cap` | the classified deaths (network, host, usage limit) are removed from the relaunch count; requeue with backoff (backoff schedule **open**) (confirmed 2026-12-19) | investigator proposes; core applies |
| blocked → redesign | investigator typed result: `task` | the row is `blocked` with reason `relaunch-cap` | a redesign decision is drafted (flow 2) and a follow-up task carrying the context is created (§1 creation table) (confirmed 2026-12-19); the original row's end state is **open** (§1.1) | investigator proposes; core applies |
| running → done | worker's typed result, or computed | brief exists and validates (§1.15); or computed: every PR in `prs` merged and no land process | the brief validates against the schema; a fix row's done additionally requires the next run on develop green (a fix counts only then — the experiment's `ci-fix` trap); a fixer ends only after the PR head moved and says the sha in its brief (T-2072) | job proposes; core computes the merged case |
| queued/paused/blocked → dropped | user event | via the UI only | event valid; drop-only recovery for a user/irreversible `blocked` (confirmed 2026-12-13, Q3) | user only |
| parked → queued | user event | unpark — only if `parked` survives (**judgment**, §1.1) | event valid | user only |
| done/dropped → archived | archive step | automatic, same tick | the terminal state and its validating brief exist; the row moves off the active board; build output is scheduled for cleanup (§6) | core only |

The two transitions the 2026-12-13 draft flagged are now answered. **Into
`parked`**: a task whose finish needs a held decision yields a follow-up task
carrying the context (confirmed 2026-12-13, Q1); whether `parked` survives as a
state is a **judgment**. **Out of `blocked`**: drop-only for a user/irreversible
hold (confirmed Q3); for the relaunch cap, the investigator classification above
(confirmed 2026-12-19) supersedes drop-only.

#### 3. Detection rules

Every rule is computed every tick, never stated in a row. Each names its knobs and
the transition it triggers.

| rule | predicate | knobs | triggers |
|---|---|---|---|
| `dead` | a `running` row with **no liveness evidence**: no `launched`/`relaunched` stamp under LIVE_STAMP_H (6 h), no live process for the task, no brief commit under BRIEF_COMMIT_MIN (60 min), no open/merged/unreadable PR in `prs`, no lander request — all five absent | LIVE_STAMP_H, BRIEF_COMMIT_MIN | running → queued (fresh relaunch) while relaunches < RELAUNCH_MAX; running → blocked + classification at the cap |
| `stale-running` | a `running` row whose brief `Updated` is older than STALE_BRIEF_H (3 h) | STALE_BRIEF_H | an **alert, never a relaunch ground** (confirmed 2026-12-13, Q2). Only `dead` relaunches |
| `waiting-on-pr` | the row's `prs` column holds an armed, queued or merged PR | — | holds no reservation (§1.3); **not dead, not launchable** — the row waits; the PR's state is read from GitHub, never from the row's prose |
| `checkpointed` | the core counts turns/tokens from the runtime stream (§1.11), never worker-self-counted: at TURN_BUDGET (75) it issues the checkpoint directive; the job ends with a `checkpoint:` marker | TURN_BUDGET, TURN_CEILING (150), TOKEN_BUDGET per kind | the marker is a **planned death**: fresh relaunch from the brief, **not counted against RELAUNCH_MAX**. Past TURN_CEILING or the token budget: no more resumes — let the landing finish, then relaunch fresh. A job past budget that ends *without* the marker is `dead` and is relaunched fresh (that relaunch counts). A runtime that cannot count turns uniformly is budgeted on tokens only, and the directive rides the token budget (§1.11 fallback) |
| `red` (PR) | the newest completed run of a required check on the PR's head is red, unattended (no script process, no brief commit in 60 min, no running row whose `prs` holds the PR with a launch stamp in 90 min) | — | a P0 fixer row the same tick (§1.5); the fixer ladder below |
| `red` (develop) | develop's push run is red and no row is linked to its run id (a structured link, per Q2; which field carries it is open) | — | a P0 `red develop` fixer row at once, no waiting for the hourly dispatch |
| `red` (late) | a merged PR whose non-required check (mutants, CodeQL) failed after the merge | — | a P1 row linked to the PR through `prs` with a `late-red` reason (the link stops the sweep proposing it twice; the experiment used a `late red #<pr>` text marker, which the core does not scan) |
| `conflict` | the PR's merge state with develop is `conflict` | — | the lander re-lands a conflict PR it landed itself, unattended, **one try per head**; otherwise a fixer round (a conflict counts as a round). A conflict after a guard wait is landing order, not a fix round |

The experiment's `find-dead.sh` printed relaunch prompts for the orchestrator to
send; the core *is* the sender — the detection is the same predicate, the relaunch
is an `action`, not a `do:`.

#### 4. The fixer round ladder

When a landing or a task goes red, the factory reacts before anything else (P0,
§1.5):

1. **The round.** A fresh fixer (standard tier, §1.10) is stamped on the red/conflict/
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
   and queue drops hold *launches* — fixers exempt, §1.3), from the desktop ramp,
   from the file-overlap hold and the area cap (§1.4), and from usage pacing
   (§1.14) (verified, `fill-to-cap.py` at `816608f5f`). How fixers interact with
   host reservation is part of the §1.3 open item. Under a named STOP,
   fixers continue — STOP blocks launching, not fixers or merge upkeep (§1.6). Under
   usage `stop`, no new task launches, but every started task carries to the end,
   **including fix rounds, relaunches and closers** (§1.14); ticks only reconcile,
   merge and close. A brand-new P0 fixer row created under usage `stop` is created
   and queued, and launched on the window reset (confirmed 2026-12-13, Q5); the
   reset time is read from the limit error (§1.14).

#### 5. Relaunch-not-resume

- A dead `running` row is relaunched **fresh from the brief**: the brief (§1.15) is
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
  (§1.11) — and that is the lander finishing, not a resume of the worker. The core
  has no code path that resumes a job; the refusal is structural (refusal 9 below).
- The experiment's `find-dead` printed "a row already relaunched twice gets `set
  blocked` instead" and never set it automatically; the core applies the cap
  transition itself and routes it through the classification above, so the user
  sees a redesign decision only for task-caused deaths, never a bare blocked row.

#### 6. Archive

- `done`/`dropped` rows leave the active board **in the same tick** (§1.1): the
  archive step moves the row to the archive store. The experiment's `archive-split.py`
  refused when its anchors were missing; the core's equivalent refusal is: no archive
  move without the terminal state and its validating brief.
- **What is kept:** the append-only event log — every write an event (who, what,
  sha), the audit trail (§1.16); the brief, which stays on disk and is cited by the
  archived row (the experiment's board rows cite `work/briefs/...` paths; `board-set`
  refused `done` with no brief on disk, T-3029); the archived row itself as look-up
  material.
- **What leaves the active board:** the row, and its build output the same tick it
  becomes done/dropped/blocked (the experiment's T-1021 rule: `task-cleanup-paths`
  prints literal paths, `live: no` gates the delete); merged tasks' worktrees are
  reaped at tick end — never a running or queued row's dir, a dir in use, or a
  lander request (§1.3 capacity counts these).

#### 7. The UI view of this flow

Everything rendered from state, never hand-edited; every user action is an event
with a UTC stamp, effective next tick (§1.6, §1.16).

| state | the user sees | the user can do |
|---|---|---|
| `queued` | its position in the computed `launch_queue` and the binding constraint; the report line "N running, M eligible, K created; binding: <constraint>" (§1.3) | drop; change priority; add deps/needs (park only if `parked` survives — judgment) |
| `running` | the liveness evidence (stamp age, live process, brief `Updated` — a stale brief shows as an alert), budget counters (turns/tokens vs TURN_BUDGET), relaunch count n of 2, fix-round count, the PRs in `prs` | nothing on the row itself — a running row is not paused by user event; started work carries to the end (§1.14). Read the brief and the PR |
| `paused` | the pause reason and its wait condition (which dep, decision or PR) | drop; wait for the computed release |
| `blocked` | the reason (relaunch cap with the investigator's classification and backoff, or hard blocker) and the relaunch/fix history; for a task-caused cap, links to the redesign decision and the follow-up task | drop (drop-only, confirmed Q3; no user-ordered relaunch) |
| `parked` | why it is parked — only if the state survives (**judgment**, §1.1) | unpark (event) |
| `done`/`dropped` | gone from the board the same tick; in the archive and the event log | read the archive; nothing to do |

The knobs panel shows every knob's current value and its effect on state (§1.6
requirement). An `idle_reason` on the board is one of the four facts of §1.2, with
a UTC stamp, invalid after IDLE_REASON_STALE_H (2 h) — the UI renders it as a fact,
never as a mood. "Blocked on you" lists `open` decisions only (flow 2); a blocked
*task* is on the board with its reason, not in the user's decision list.

#### 8. Refusals that make it deterministic

The fill-to-cap pattern generalized: every wrong turn is a refusal that names its
binding fact, and where a wrong turn has no code path at all, that is said.

1. **A second launch of one row** — refused; a row is launched once, a relaunch is
   a distinct stamped transition (the experiment's `launch.sh`).
2. **A launch of a row not on the computed `launch_queue`** (deps open, need
   unanswered, focused area) — refused; the eligibility predicate is the only gate.
3. **A launch under a STOP** — refused; and a STOP with no end is invalid at write
   time (§1.6) — the stale "wind down" STOP that blocked a tick for two days cannot
   exist.
4. **A launch past a measured limit** — refused, naming the binding constraint with
   its number (§1.3); **a self-made cap has no code path** — `idle_reason` can only
   hold a STOP, the usage stop line, a measured limit, or a named shortage (§1.2;
   the 2026-10-26/27 idle night).
5. **Merge-queue depth as a throttle** — no code path; fixed in code (§1.6
   fill-to-cap; the 2026-10-31 rule that drained slots overnight is gone).
6. **A priority outside P0–P3** — refused (§1.5; the board's stray P4s).
7. *(Superseded 2026-12-19.)* The fixed slot-class set is gone (§1.3, host tags);
   what the core refuses about a row's required tags is open with §1.3.
8. **A dep or need naming an unknown id; a dep cycle** — refused at creation; a
   cycle makes every member ineligible and is reported with its members (§1.9).
9. **Resuming a job** — no code path: dead and checkpointed deaths are fresh
   relaunches from the brief; the only continuation is a job waiting on its own
   landing (§1.11). SendMessage-style resumes are a runtime concern the adapter
   does not expose (§2 flow 5 note).
10. **Counting a checkpointed planned death against RELAUNCH_MAX** — refused (§1.11).
11. **A worker's self-counted turn number as budget truth** — refused; the core
    counts from the runtime stream only (§1.11).
12. **A decision logged without `carried_by`** — refused (§1.12); a decision-driven
    row created as `running`, or launched on its own — refused (§1.5).
13. **A new row in a focus-paused area** — refused (§1.6).
14. **`done` without a validating brief on disk** — refused (§1.15); **a fix marked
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
    after its checks (§1.1). **Hand-editing state** — impossible: there is no file
    to edit (§1.16).
19. **Ending a tick with eligible work, free capacity and no stop** — a failed tick;
    the fill mandate (§1.2) and generators (§1.17) are the only answers.
20. **Auto-launching a `user` class row** — refused (§1.3). **Judgment:** the
    `user` class is proposed for removal under permanent hands-off; if it goes,
    this refusal goes with it.
21. **A generator- or harvest-produced row with no milestone** — refused (confirmed
    2026-12-19; §1.2, §1.17, §1.18).
22. **String-scanning a free-text field for PR linkage or any other rule input** —
    no code path; PR linkage is the structured `prs` column (confirmed 2026-12-13,
    Q2).
23. **A relaunch past RELAUNCH_MAX without the investigator's classification** —
    refused; infrastructure deaths are removed from the count only by the
    classification's typed result (confirmed 2026-12-19).
24. **Relaunching on a stale brief alone** — refused; a stale brief is an alert
    (confirmed 2026-12-13, Q2).

#### Flow 1 questions — answered, and what stays open

Answered by the user 2026-12-13 (full wording in `STATUS.md`) and applied here
on 2026-12-19:

- **Q1 — into `parked`** (confirmed): a task whose finish needs a held decision
  results in a follow-up task carrying the context. Applied: §1.1, creation
  table, §2 note. **Open (judgment):** whether `parked` survives as a state.
- **Q2 — `stale-running` vs `waiting-on-pr`** (confirmed): PR linkage is a
  structured `prs` column; no string-scanning anywhere; a stale brief is an
  alert, never a relaunch ground. Applied: §1.1, §1.15, detection table,
  refusals 22 and 24. **Judgment (not applied):** fix-round counting by the
  core's own counter instead of brief headings (§4.2).
- **Q3 — recovery from `blocked`** (confirmed): drop-only, except as superseded
  by the 2026-12-19 relaunch-cap answer (investigator classification). Applied:
  §1.1, state machine, UI. **Open:** the historical check of blocked-row
  outcomes in `board-archive.md` before any "drop and recreate as universal
  recovery" proposal (STATUS pending work).
- **Q4 — end of the fixer ladder** (confirmed): no hard stop; escalation is a
  redesign decision. Applied: §4.3. **Open:** what triggers the escalation.
- **Q5 — new P0 fixer under usage `stop`** (confirmed): created and queued,
  launched on reset. Applied: §1.14, §4.6.

Also open from 2026-12-19: the investigator's backoff schedule and the original
row's end state after a task-caused escalation (§1.1); the priority of follow-up
tasks (judgment, creation table).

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
| D-rt | Agent runtime abstraction: which runtimes first, remote auth/model/budget handling, runtime-neutral job spec (§2 note); per-runtime usage budgets vs the Anthropic-specific 5 h / 7 d windows of §1.14 | Open — user wants hybrid remote/local, not pinned to claude |
| D-tier | Tier → concrete model mapping; four tiers fixed (§1.10) | Resolved (2026-12-13) — mapping is user-managed runtime config that evolves over the factory's life; Fable is an Anthropic tier above Opus |
| D-seat | The Team-seat question (U-1 in the old proposal) | Deferred — less binding if not pinned to claude/subscription |

### Known gaps (from the 2026-12-19 validation)

Open items, recorded and not resolved here (`PuddleDarkFactory/07-validation-2026-12-19.md`):

1. **Reserve share size** for the user's interactive use and P0 fixers (§1.14),
   and how the reserve relates to the `stop` line.
2. **Per-runtime usage budgets.** The 5 h / 7 d windows are Anthropic-subscription
   specific; how other runtimes are paced is open (D-rt).
3. **Host reservation mechanics** — expiry, accounting, waiting, task-class
   definition, exclusivity via tags (§1.3; the user: "needs a good hard look").
4. **Outward-action allow-list owned by the user**: which outward actions the
   factory may take on its own (merging to `main` is verified as allowed; the
   release-environment approval is the user's).
5. **Time-boxed STOP** — `after(duration)` as a STOP end, and a wind-down bounded
   by the maximum task duration (most experiment STOPs were "wind down N mins",
   validation §B); and **class-scoped usage exemptions** (e.g. which classes may
   spend past the pacing line).
6. **`light_ci` toggle** — the experiment's light-CI mode changed several gates at
   once (host load, red develop); whether it is one knob or several is open.
7. **Malformed typed-result handling** — what the core does with a job result that
   fails its schema.
8. **Briefs: core store vs git** — where briefs live; in the experiment, workers
   pushed briefs to git themselves (`push-brief.sh`).
9. **GitHub is the source of truth for merges.** The trail missed 16 % of merges
   overall and ~74 % after 12-16 (1,590 merged on develop vs 1,342 logged;
   validation §C); the core reconciles merges from GitHub, not from its own log.
10. **The orchestrator's LLM `do:` surface** (`core-loop.md` §6, now corrected:
    health-FAIL interpretation, row creation from README 4b sources, late-red rows,
    harvest/planner refill, folding decision answers, free-text steers, reconciling
    finished workers, STOP lifting, state commit/push, reapers, Dependabot
    backstop) — each item must map to a core `action` or a job kind (§1.13).
11. **Multi-writer git state must not recur.** The experiment's "single writer"
    was not true at the git level: workers pushed briefs, the orchestrator pushed
    state, and plain push became always-rejected → `push-state.sh` (T-3596,
    12-17) (validation §A.9).
12. **Relaunch-cap follow-through** — the investigator's backoff schedule and the
    original row's end state after a task-caused escalation (§1.1).

**Resolved 2026-12-19, round 3 (confirmed by the user; to be applied into §1 at the split):**

- Gap 1: the reserve is a **fixed % per window** knob, usable only by P0 fixers
  and the user's own use; the value is still open.
- Gap 4: autonomous outward actions = tag + build releases up to the
  release-environment approval (incl. patch retries); repo settings on own repos;
  creating new repos; scaling **free** resources. Paid resources and every other
  outward action are decisions.
- Gap 5: STOP forms are **hard** and **scoped** (host tag, area or task class).
  Time-boxed wind-down is dropped — it was a desktop-host artefact.
- Gap 8: briefs live in the **core store**; workers write them through a core
  API; workers push only PR branches.
- New area (not designed): **upstream / dependency-fork tracking** as a
  first-class subsystem — forks of dependencies, upstream issues linked to local
  patches, monitoring upstream for updates. Autonomy of upstream filing is open.

## 7. Build order

*Implementation starts only after §1 and §2 are fully drawn and reviewed. Stages,
each useful alone, with a measure:*

- **A. State + vocabulary, in shadow mode** (confirmed 2026-12-19). Event log /
  projection / rendered state. The core reads the **live** workspace (board,
  trail, GitHub) — it is not frozen (restarted 12-16, v0.3.0 on 12-18) — and each
  tick computes what it would launch, merge and flag, **without acting**, diffed
  against what the orchestrator actually did. Cut over once the differences are
  explained. Measure: every diff explained; it survives a `kill -9` + reboot.
- **B. Scheduler + job runner + gates.** Dispatch jobs to a runtime; gates (STOP,
  usage pace + reserve, host tags + reservation, disk, file overlap, area cap). Dry-run, then live on a small queue. Measure:
  no idle with eligible work; no wrong stop.
- **C. Landing + cleanup.** Pre-check → merge → cleanup → archive; red fixers.
  Measure: zero hand PR actions for a week.
- **D. Judgment jobs + UI + retrospective.** Decision drafting, steering,
  approvals, the web surface, the daily retro. Measure: the user stops opening
  files and sessions.