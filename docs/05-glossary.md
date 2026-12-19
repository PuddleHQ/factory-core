# Glossary — objects and formal vocabulary

*Final 2026-12-13 after two review rounds; **reopened and revised 2026-12-19**
after the validation pass (`PuddleDarkFactory/07-validation-2026-12-19.md`)
found that several [§1.3](#13-host_tags)/[§1.4](#14-footprint)/[§1.6](#16-knobs)/[§1.14](#114-usage_state) values were copied from stale docs, not
from code. Changed on 2026-12-19: [§1.1](#11-taskstate) (relaunch-cap classification, structured
`prs` column, stale brief = alert, `parked`), [§1.2](#12-launch_queue) (who may create immediate-tier
rows), [§1.3](#13-host_tags) (host tags + measured reservation replace slot classes; live values),
[§1.4](#14-footprint) (file overlap + area cap replace the radius budget), [§1.5](#15-priority) (creation sources
and milestones), [§1.6](#16-knobs) (`weekly_ignore` dropped, `release_go`, hands-off
permanent), [§1.14](#114-usage_state) (pace + reserve, reset from the limit error), [§1.15](#115-brief) (stale
brief), [§1.17](#117-generator) and [§1.18](#118-milestone) (generated and harvest rows must target a milestone).
Each changed decision is labelled inline: **verified** (evidence, with file and
commit), **confirmed** (the user, with date) or **judgment** (a proposal, not
settled). Every flow in [§2](flows/README.md) references these.
Each definition gives the name, the enumerated values, the legal transitions or
computation rule, the detection rule with its named knob, and the write owner.
The core owns every write: nothing is hand-edited. The user writes only through
the web UI, which emits events the core applies; a job writes only its own brief
([§1.15](#115-brief)). Details deferred to the flows are noted inline.*

## Summary index

The table below is a summary index; the subsections are the definitions.

| Loose thing | What it meant in the experiment | Formal target |
|---|---|---|
| Row status cells | Free text ('queued', 'next: launch', 'paused: usage') written by hand or board-set | Enumerated task states + legal transitions + detection rules; no free text |
| 'Next to launch' | An ordered list the orchestrator read and worked | An eligibility predicate + ordering rule the scheduler computes every tick |
| Resource classes | build / laptop / none, plus host lanes | Hosts registered with tags; tasks declare required tags; admission by a measured resource reservation ([§1.3](#13-host_tags)) |
| Overlap groups / blast radius | Rows tagged by area, inferred from task text | Declared files and area on the row; same-file hard hold plus a per-area cap; the core reads it, never infers it ([§1.4](#14-footprint)) |
| Priority | P1–P3 with stray P4s and loose tie-breaks | A P0 emergency tier; a total order: P0 pre-empts, milestone band, priority, overlap fairness, age; tie-breaks defined |
| Standing orders 0–13 | Prose constraints quoted on the board | Dissolved: single-purpose knobs ([§1.6](#16-knobs)), default modes (hands-off, fill-to-cap), generators ([§1.17](#117-generator)) and milestones ([§1.18](#118-milestone)) |
| Roadmap | `docs/plan/roadmap.md` — prose the loop could not pin down | A first-class milestone object ([§1.18](#118-milestone)); planner and generators target the active milestone; progress computed, not stated |
| Empty queue | The orchestrator idled or invented work | Generators produce real work when the queue runs dry ([§1.17](#117-generator)) |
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

## 1.1 `task.state`

*The row's status.*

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
| queued → running | dispatch | eligible ([§1.2](#12-launch_queue)), no STOP ([§1.6](#16-knobs)), host admits ([§1.3](#13-host_tags)), usage admits ([§1.14](#114-usage_state)) |
| queued → paused | focus list or user steer | the area is on `focus` ([§1.6](#16-knobs)) or the user event says so |
| paused → queued | computed | its wait condition ended — a dep `done`, a decision answered, a PR in `prs` merged; read the PR, never the row's prose |
| running → queued | relaunch | worker dead ([§1.1](#11-taskstate)) and relaunches < RELAUNCH_MAX (2); stamps `relaunched <UTC>`. A planned `checkpoint:` death ([§1.11](#111-turn_budget)) does not count |
| running → blocked | relaunch cap reached, or hard blocker | relaunch count = RELAUNCH_MAX → reason `relaunch-cap`, and an **investigator job is dispatched to classify the deaths** (confirmed 2026-12-19); or a user/irreversible hold |
| blocked → queued | investigator result: infrastructure | the deaths were infrastructure (network, host, usage limit): requeue with backoff; these deaths do not count against RELAUNCH_MAX (confirmed 2026-12-19). This is the only way out of `blocked` besides drop |
| blocked → (redesign) | investigator result: task-caused | escalate: a **redesign decision** (flow 2) plus a **follow-up task carrying the context** (confirmed 2026-12-19). What happens to the original row — dropped as superseded by the follow-up, or kept `blocked` — is **open** |
| running → done | worker's typed result | brief exists and validates ([§1.15](#115-brief)); or computed: every PR in `prs` merged and no land process |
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
  reservation ([§1.3](#13-host_tags) capacity); it is not dead and not launchable.

**Write owner:** the core only. A worker's typed result *proposes* a transition;
the core applies it after its own checks. A job never writes state.

## 1.2 `launch_queue`

*The computed "Next to launch".*

Not a list anyone writes; the scheduler computes it every tick from state.

**Eligibility predicate.** A row is *eligible* iff: state = `queued` ∧ every dep
is `done` ([§1.9](#19-deps)) ∧ every needed decision is `answered` ([§1.7](#17-decisionhold)) ∧ its area is not on
the `focus` pause list ([§1.6](#16-knobs)) ∧ `stop` is off ([§1.6](#16-knobs)) ∧ usage admits the row
([§1.14](#114-usage_state)). Host admission ([§1.3](#13-host_tags)) is a second, separate filter: eligible rows are
ordered, then admitted while a matching host admits them.

**Ordering (total and deterministic):** (1) P0 emergency response first,
pre-empting everything ([§1.5](#15-priority)). (2) Immediate tier: tasks declaring no milestone
first ([§1.18](#118-milestone)). Only user, alert and decision sources can create an immediate
row; generator- and harvest-produced rows must target a milestone and the core
refuses them otherwise (confirmed 2026-12-19), so generated work never sorts
ahead of milestone work. (3) Milestone band: linear order, nearest active
milestone next ([§1.18](#118-milestone)). (4) Priority P1 → P3 ([§1.5](#15-priority)); when the cap is tight, product and alert
work launches before same-priority backlog. (5) No row alongside a same-file
overlap, and at most FILL_AREA_CAP rows per area ([§1.4](#14-footprint)). (6) Oldest first (creation time). (7) Task id ascending.
Rows enter the queue through the ordered row-source ladder
— alerts/red PRs/flakes → queued rows whose wait ended → loose ends of the last
day's briefs → planner specs → quality work → CI measurements — which is flow 4's
business, not this definition's.

**Fill mandate.** The queue may not end with eligible work, free capacity and no
stop: that is a failed tick. Every stop names one of exactly four facts — a
STOP, the usage stop line, a measured host/runner limit (citing the number), or
a named shortage of useful work after the ladder was tried and the generators
were consulted ([§1.17](#117-generator)) — as an `idle_reason` with a UTC stamp, invalid after
IDLE_REASON_STALE_H (2 h). A self-made cap is not a value this field can hold;
there is no code path that produces one.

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
([§1.9](#19-deps)) than as a host property. Proposed: drop the class. Not settled.

**Capacity detection.** A running row counts as live iff it has liveness
evidence ([§1.1](#11-taskstate)); a row waiting on a PR or sitting in the lander holds no
reservation until a fixer is stamped for it. The report copies the numbers from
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

## 1.5 `priority`

*Priority and the total order.*

**Values:** P0, P1, P2, P3 — only these. P0 = emergency response: red-develop,
red-PR fixers and auto-fixers, which the factory reacts to before anything else;
P1 = finishing or answering it unblocks queued work or another P1 (most blocked
tasks first, counting what follows); P2 = adds or changes core (MWE) work, nothing
queued waits; P3 = nothing waits, including generator-produced filler. The board
saw three stray P4s; the core refuses the value.

**The order is total:** P0 emergency response first, pre-empting everything;
otherwise immediate tier (tasks declaring no milestone — ad-hoc work — first),
then the milestone band in linear order (nearest active milestone first,
[§1.18](#118-milestone)) → priority → overlap admission ([§1.4](#14-footprint)) → age → id. Tie-break inside
a priority when the cap is tight: product and alert work first.
Priority is a row field, never status-cell prose.

**Write owner:** the core at creation, by the row's source (red-develop, red-PR
fixers and auto-fixers → P0; alerts → P1; decision-driven rows → queued with the
priority of what they unblock, never a launch of their own). The user may change
it through the UI; the change is an event, effective next tick.

**Sources and the immediate tier** (confirmed 2026-12-19). Only user, alert and
decision sources may create a row with no milestone (the immediate tier, [§1.18](#118-milestone)).
Generator- and harvest-produced rows must target a milestone (default: the
active one); the core refuses them otherwise. This is what keeps [§1.17](#117-generator)'s
"generated work never pre-empts real work" true: a P3 generated row sits in the
milestone band, never in the immediate tier ahead of it.

## 1.6 `knobs`

*The single-purpose controls.*

The old "standing orders" is **not** a settings section; it is dissolved. Each
order was absorbed into a default mode, a single-purpose knob here, a generator
([§1.17](#117-generator)) or a milestone ([§1.18](#118-milestone)). What remains are the genuine single-purpose
knobs. The gates read them every tick; changing one is an event, effective next
tick. Every knob has exactly one purpose and no interaction with the others.

| knob | was | semantics |
|---|---|---|
| `stop` | order 0 | `off` \| `on(reason, end)`. `end` is `checkable(<command or file condition>)` — the core lifts it on the first tick the condition holds — or `user(<why it cannot be checked>)`. A STOP with no end is refused. Blocks launching only: queueing, reconciling, fixers and merge upkeep continue. **Two forms** (confirmed 2026-12-19): a **hard STOP** and a **scoped STOP** — one host tag, area or task class (e.g. the Windows host when the user wants to use it). Time-boxed wind-downs are dropped: they existed because the factory ran on the user's desktop; on a server with the web UI behind the user's internal traefik that need disappears. |
| `usage` | order 1 | thresholds of [§1.14](#114-usage_state) and the reserve share — a **fixed % per window** (e.g. 15 % of each 5 h and 7 d window), usable only by P0 fixers and the user's own use (confirmed 2026-12-19); the value is **open**. No `weekly_ignore`: dropped (confirmed 2026-12-19); it inherited a stale default — weekly pacing has been on in the experiment since D-418 (verified, `fill-to-cap.py` `FILL_USAGE_7D` default `enforce`, `fe3ea9421`, 2026-12-17) |
| `cap` | order 3 | nominal CAP (100); the real limits are [§1.3](#13-host_tags)'s reservation and measured limits |
| `desktop_load_pct` | order 10 | 75 ([§1.3](#13-host_tags); verified live as `LOCAL_CEILING_X` 0.75 at `816608f5f`). It protects the user's desktop *as a host*; the core itself no longer runs there ([§0 principle 4](01-introduction.md#principles)). Whether a per-host load ceiling survives next to reservation admission is part of the [§1.3](#13-host_tags) open item. |
| `focus` | order 13 | list of paused areas: new rows in a paused area are refused; row sources come from the named focus |
| `release_go` | order 11 | durable go per version, with patch-retry, and its condition list (feedback rows done/dropped/held-with-reason, develop green, no open task PR). The factory merges every PR, including into `main`; the **only owner-gated step is the GitHub release-environment approval**, which the loop never waits on (verified, workspace `work/memory/feedback_orchestrator_merges_every_pr.md` and `feedback_release_go_given.md` at `816608f5f`, user 2026-12-17) |

**Outward actions the factory may take alone** — the `release_go` boundary,
extended (confirmed 2026-12-19): tag + build releases
up to the release-environment approval (incl. patch retries); repo settings
(rulesets, variables, workflow permissions) on its own repos; **creating new
repos**; scaling up **free** resources (open-source free tiers). **Paid resources
are never autonomous**; any other outward action is a decision ([§1.8](#18-reversibility)).

**Default modes, not knobs.** Two old orders are permanent operating modes and
are not tunable:

- **Hands-off is the default mode — permanently** (confirmed 2026-12-19: no
  present/away switch). The factory always runs; it never waits on the user and
  only slows for operational limits (usage burn, host reservation, disk,
  back-pressure). Reversible decisions always default and log; the user corrects
  afterwards. Its desktop performance concern is the `desktop_load_pct` band
  above.
- **Fill-to-cap is the default mode.** The scheduler always fills to capacity
  ([§2 flow 4](flows/README.md)); merge-queue depth is *not* a throttle — fixed in code. An empty
  queue is met by generators ([§1.17](#117-generator)), not by idling.

Orders 2 (landing hold), 4 (short tasks only), 7 (no Windows interop) and 9 (the
v0.1 night) were session-scoped and lifted; they do not become knobs. A landing
hold is the lander's off-switch; an interop limit lives in host tags ([§1.3](#13-host_tags)); a
scope push is a retro proposal ([§2 flow 9](flows/README.md)).

**The UI must make every knob's current value and its effect on state visible**,
so the user can tune parameters with full information (a design requirement,
[§2 flow 10](flows/README.md)).

**Write owner:** the user via the UI only. Every change is an event with a UTC
stamp; the core applies it at the next tick. No other writer exists.

## 1.7 `decision.hold`

*Held until T-N.*

A decision in `held` names exactly one trigger task: `held_until: T-N`. Open
holds only what the user can answer right now; held holds the rest — there is no
"Waiting" tier inside Open.

**Transitions:** `open → answered` (a user answer, one at a time, with effort and
reversibility per option); `held → open` (computed: the trigger row reaches
`done` — a release *event* on the same tick, the entry refreshed from the result);
`open|held → defaulted` ([§1.8](#18-reversibility)); `open → parked` (user event); a steer of the form
"could we do X instead?" moves the decision to `held` in the same event that
queues the research row.

**Detection:** release is the trigger row's `done` transition, never a re-read of
prose. "Blocked on you" lists `open` only. An answer that sits uncarried past
ANSWER_STALE_MIN (60 min) is a UI alert, not a state change.

**Write owner:** the core. The drafter job proposes the entry; the answer arrives
as a user event (UI or chat); the core applies and logs it.

## 1.8 `reversibility`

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

## 1.9 `deps`

*The dependency graph.*

Every wait is an edge, stated once as data: rows carry `deps` (task → task) and
`needs` (task → decision); decisions carry `held_until` ([§1.7](#17-decisionhold)). Blocking is
computed, never stated: for scheduling, a row is *blocked* iff any dep is not
`done` or any needed decision is not `answered`. There is no "blocked on D-x"
prose; a wait named in prose without an edge is a defect the core flags.

The graph is checked every tick: a cycle is a refusal — no row in a cycle is
eligible, and the cycle is reported with its members.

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

## 1.11 `turn_budget`

*Turn budget and checkpoint.*

Engine-counted, never worker-self-counted: the experiment's nudge fired at turn
262 and 165 because the worker counted its own turns with no meter. The runtime
stream is the source of truth; the core counts turns and tokens per job.

**Knobs:** TURN_BUDGET (75), TURN_CEILING (150), TOKEN_BUDGET per kind
(runtime-reported). **Fallback:** a runtime that cannot report a uniform turn
count is budgeted on tokens only (TOKEN_BUDGET), and the checkpoint directive is
issued on the token budget instead — the core stays runtime-agnostic ([§2 flow 5](flows/README.md)).

**Rules:** at TURN_BUDGET the core issues the checkpoint directive — finish the
step in hand, write the brief, run the resume-readiness check (a `mechanical` job
reading only the brief), end with a `checkpoint:` marker. The core treats
`checkpoint:` as a *planned death*: a fresh relaunch from the brief, not counted
against RELAUNCH_MAX. Past TURN_CEILING or the token budget: no more resumes —
let its landing finish, then relaunch fresh. A running job is resumed only when
it waits on its own landing.

**Detection:** the core counts from the runtime stream; a job past its budget
that ends without a `checkpoint:` marker is dead ([§1.1](#11-taskstate)) and is relaunched fresh.

**Write owner:** the core.

## 1.12 `carried_by`

Every answered decision's log entry carries `carried_by`: the thing that
implements the answer — a task id, a doc path, `none (superseded by D-N)`, or
`work only`. A decision cannot be logged without it: the log write is refused
otherwise. Carrying is part of the answer event: answer → log entry with
`carried_by` → the named rows are queued (a decision creates queued rows, never
launches — [§1.5](#15-priority)).

**Detection:** the core checks the field at log time; uncarried cockpit answers
past ANSWER_STALE_MIN surface in the UI ([§1.7](#17-decisionhold)).

**Write owner:** the core; the answer arrives as a user event.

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
report is rendered from state, never written from a session's memory.

**Write owner:** the core.

## 1.14 `usage_state`

*Stop, soft landing, judge, pace + reserve.*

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
`weekly_ignore` ([§1.6](#16-knobs)). These gate *within* a state; fixer rows for a red PR or
red develop are exempt (verified, same file).

**Reserve** (confirmed 2026-12-19). A fixed share of each window is held back
for the user's own interactive use and for P0 fixers; other work paces against
the window minus the reserve. **Reserve size: open.** How the reserve relates to
the `stop` line and to Q5 (a new P0 fixer under `stop` is queued, launched on
reset) is part of the same open item.

**The reserve is a fixed % per window** (confirmed 2026-12-19): a knob (`usage`,
[§1.6](#16-knobs)) — e.g. 15 % of each 5 h and 7 d window — usable only by P0 fixers and the
user's own use. Its value is open ([known gap G1](07-open-questions.md#known-gaps)).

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
Anthropic subscription; the core is not pinned to one runtime ([§2 flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)).
How usage budgets are defined per runtime is open ([D-rt](decisions/D-rt-agent-runtime.md)
and [known gaps](07-open-questions.md#known-gaps)).

**Write owner:** the core.

## 1.15 `brief`

*The job's only durable state.*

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
[§1.1](#11-taskstate)); a brief running over BRIEF_COMMIT_MIN
(60 min) missing the resume fields (`Decisions`, `Dead ends`, `State`,
`Verified`, `Assumed`, `Open questions`, `Next step`) = alert; the resume-
readiness check ([§1.11](#111-turn_budget)) judges truth, the field check judges labels.

**Where briefs live** (confirmed 2026-12-19): in the **core store**. Workers write
their brief through a core API/tool; git holds only code; workers push only PR
branches. (In the experiment, workers pushed briefs to git themselves,
`push-brief.sh`.)

**Write owner:** the job writes its own brief; the core reads and validates it;
nobody else writes it.

## 1.16 dissolved artifacts

The LLM-session artifacts and their mechanical replacements are defined in one
place: [03-context.md — Dissolved artifacts](03-context.md#dissolved-artifacts).

## 1.17 `generator`

*The factory makes its own work.*

The factory never idles with an empty queue. When the eligible set runs dry
([§1.2](#12-launch_queue)), **generators** produce new work instead of stopping. A generator is a
**config item, not code**: the user configures which generators run through the
UI. (The exact config shape — the fields a generator carries, how a
user-defined generator describes its work — is settled when [§2 flow 11](flows/README.md) is drawn;
the concept is fixed now.)

**Default set (ships with the core):** grow the e2e test suite; quality review
(the daily review's findings turned into fix rows); security review (a scan's
findings turned into fix rows); follow-up harvest (open questions and dead ends
in recent briefs turned into rows). The user enables, disables and adds
generators through the UI. Each generator emits real tasks with the normal
lifecycle ([§1.1](#11-taskstate)), footprint ([§1.4](#14-footprint)) and gates ([§1.3](#13-host_tags)); they are not a special
class. **Every generated or harvested task targets a milestone** — default: the
active one — and the core refuses one that does not (confirmed 2026-12-19).

**Firing rule:** a generator is consulted when the launch queue is empty after
the normal eligible set is computed, and again whenever capacity frees up and the
queue is still empty. Generated tasks fill spare capacity — they do not preempt
real work: they sit at P3 inside the milestone band, never in the immediate tier
([§1.2](#12-launch_queue), [§1.5](#15-priority)), unless the user raises them.

**Restraint:** a generator emits only work that is genuinely useful and bounded;
the retro ([§2 flow 9](flows/README.md)) reviews generator output and can propose retiring or tuning
a generator. Default or user-configured, a generator's config shape is flow 11's
business.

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
is *immediate*: ad-hoc work that sorts ahead of every milestone ([§1.2](#12-launch_queue), [§1.5](#15-priority)).
Ad-hoc tasks never need to define a milestone. **Only user, alert and decision
sources reach the immediate tier**; generator- and harvest-produced tasks must
target a milestone (default: the active one) and the core refuses them otherwise
(confirmed 2026-12-19). **Migration:** at import, every
existing task is assigned a milestone — proposed by the planner, confirmed by the
user through the UI — or explicitly kept as immediate; no task stays
un-milestoned by accident.

**How the factory uses it:** work is ordered so the nearest milestone advances —
after P0 emergency response and the immediate tier, the milestone band follows
the linear sequence ([§1.5](#15-priority)). The planner job and the generators propose tasks for
the active milestone. Milestone progress (what is done, what is open, what is
blocked on a decision) is rendered in the UI ([§2 flow 10](flows/README.md)). A milestone the user
marks done, or whose auto-proceed condition holds, stops pulling new tasks
toward it.

**Write owner:** the user creates, orders, groups and sets auto-proceed
conditions for milestones through the UI (events); the core stores them, sets
each task's milestone from its declaration, and computes progress. The planner
job proposes tasks and migration assignments but never sets a milestone's state.
