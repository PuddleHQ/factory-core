# Building blocks

The parts of the core, derived from the glossary, the flows and the decisions.
Each block names where its behaviour is defined; nothing here is new design,
except the round-7 spec-status mechanics, labelled **judgment** (J34), the
factory-factory and release path (rounds 8b–8d), and the gap-closing decisions of
2026-12-19 (batches 1–7: the daemon protocol, result handling, exit checks,
upstream, the factory-feedback path, the driver's bounds), labelled per item.

## Scheduler

Computes `launch_queue` every tick from state: the eligibility predicate and the
total order ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)), host admission by tags and reservation ([§1.3](05-glossary.md#13-host_tags)), file
overlap and the area cap ([§1.4](05-glossary.md#14-footprint)), usage pace and reserve per runtime pool ([§1.14](05-glossary.md#114-usage_state)).
Reservations are a lease ledger tied to each task's attempt, built into the MWE
(confirmed 2026-12-19, gap closing batch 1, G3; shape **judgment**, J56). The order puts P0
first, then the outranking set (failing signals, security findings, small work),
then the milestone band with other upkeep alongside goal work and started goals
first within a priority (confirmed 2026-12-19, rounds 7b and 8b). Enforces the
fill mandate: every stop names its binding constraint as an `idle_reason`, and
the generators are consulted when the eligible set runs dry ([§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator)). Flow:
[§2 flow 4](flows/README.md).

## Job runner

Dispatches every `job` line to an agent runtime through the runtime interface
([§1.13](05-glossary.md#113-dispatch), [§2 flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)); renders the brief into the job prompt ([§1.15](05-glossary.md#115-brief)); counts
turns and tokens from the runtime stream and issues the checkpoint directive
([§1.11](05-glossary.md#111-turn_budget)); receives typed results, which only propose transitions ([§1.1](05-glossary.md#11-taskstate)). Dead and
checkpointed jobs are relaunched fresh, never resumed
([flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume)). Jobs reach
hosts only through the host agent daemon (below). **Result handling**
(confirmed 2026-12-19, gap closing batch 2, G7): a result is repaired inside the
live run; a run that still ends without a valid result is resumed once, briefly,
if its session is small (RESULT_RESUME_MAX_TOKENS, 3 turns), otherwise it is a
death `invalid-result` and the task relaunches fresh with the errors as a hint
([§1.11](05-glossary.md#111-turn_budget)). Requeues back off by cause ([§1.1](05-glossary.md#11-taskstate); G12). Flow:
[§2 flow 5](flows/README.md); runtimes: [D-rt](decisions/D-rt-agent-runtime.md).

## Host agent daemon

Runs on every work host (confirmed 2026-12-19). It registers with the core,
reporting its tags and resources, then claims jobs and checks. It starts each
runtime in its own process group and streams runtime events and resource
samples (peak cores, RAM and disk per job; these feed the reservation ledger in
[§1.3](05-glossary.md#13-host_tags)) back to the core. It reports deaths with their cause. Hosts need
no inbound ports, and a host may come and go.

**Protocol** (confirmed 2026-12-19, gap closing batch 2, G17; the user rejected
a long-poll draft as "very janky"):

- **Transport: one gRPC bidirectional stream per daemon** (tonic), an outbound
  HTTP/2 stream with **protobuf messages as the typed, versioned contract**.
  Kill commands reach the daemon at once. The internal traefik needs h2c on the
  route.
- **Any connection can drop**, so messages carry **sequence numbers and acks**;
  the daemon keeps a **local disk spool** per job until the core acks it, and
  **reconnects** with backoff.
- **Enrolment:** a per-host token. **Registration** reports tags, resources and
  the jobs still running.
- **Claim at most once per (job, attempt).** The tick has already placed and
  reserved the job, so placement stays deterministic and replayable; only the
  core creates a new attempt, after the old one is declared dead.
- **A daemon-local MCP server** offers `brief_update` and `submit_result` and
  proxies them to the core, so `claude -p` and OpenCode share one surface
  (briefs in the core store, [§1.15](05-glossary.md#115-brief)).
- **Re-attach after a core restart is in the protocol from the start; the MWE
  kills and relaunches** (confirmed 2026-12-19, batch 7, MWE conflict 2): on
  re-register the MWE kills the running jobs and relaunches them fresh from the
  brief. Adoption is switched on later without changing the protocol.
- **A host silent for 10 min (HOST_LOST_MIN) is lost**: its jobs die as
  infrastructure deaths that do not count, their reservations are released, and
  the rows relaunch on any host with the required tags.

**Details (judgment**, reversible defaults, J57): the enrolment command (`core
host add <name>`) mints the token and stores only its hash, and enrolment and
revocation are events; mTLS can come later. Registration carries
`daemon_version`, a `boot_id` that is new on every daemon start, and optional
host properties (`load_ceiling`, `max_jobs`, J56); the reply sets a session
epoch, a 10 s heartbeat and a 30 s lease. A heartbeat renews every lease on the
host and carries resource and runtime-availability samples and the usage sample
([§1.14](05-glossary.md#114-usage_state)). After the lease with no heartbeat the host is `suspect` and
nothing new is placed there; HOST_LOST_MIN counts only while the core itself is
up. Every message is recorded as an event before the core uses it (J47). **A
zombie push is fenced:** the lander lands only a head sha that the current
attempt reported, so a daemon that returns after its host was declared lost
cannot land stale work; the core tells it to kill those jobs. Each of these is a
fault-injection case (J50).

**Local runtime** (confirmed 2026-12-19, batch 2, G18). Every heartbeat the
daemon probes llama-server's `/health` and reports the local runtime available
or not; it may start OpenCode's server, **never the model server**. The host
registers one runtime slot, which the ledger reserves. On a drop — a failed
probe or an OpenCode session error during a job — the daemon **pushes the work
in progress to the job's PR branch** and records the sha in the brief before
reporting the death, which is infrastructure and does not count. Availability
is the budget ([§1.14](05-glossary.md#114-usage_state)).

**Error capture** (G33 closed as a skeleton measure, confirmed round 11). The
daemon stores every run's exit code and the tail of stderr and the stream; the
walking skeleton's deliberate usage-limit hit captures the real shape. Until it
is known, an unrecognised exit counts as an infrastructure death (**judgment**,
J58).

## Action layer

Executes every `action` line — a deterministic command (a script, a git call, a
state write), no judgment, no model ([§1.13](05-glossary.md#113-dispatch)). Everything is reimplemented
in the core's codebase (confirmed 2026-12-19); the experiment's scripts are the
reference and their tests become regression tests ([D-f2](decisions/D-f2-action-layer.md)).

## Lander

Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop
fixer; merge-queue awareness; no force-push ([§2 flow 6](flows/README.md)). Re-lands a conflict PR
it landed itself, one try per head
([flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules)). A landing hold
is the lander's off-switch ([§1.6](05-glossary.md#16-knobs)). A minimal lander is part of the walking
skeleton (build step 1, [04-strategy.md](04-strategy.md#steps)). The pre-check refuses a PR that
deletes a spec id a goal cites (confirmed 2026-12-19, G31; [Spec status](#spec-status)),
and lands only a head sha the current attempt reported (J57).

**CI policy** (confirmed 2026-12-19, gap closing batch 7, G6). Light CI is the
product repo's own CI policy, not a core knob. The core offers a **per-repo
full-CI dispatch schedule** as an action, and its reds become fixer tasks.
Whether puddle keeps light CI is a separate puddle decision; 7+ failures slipped
through since it was switched on.

## State store

Task and decision state plus the append-only event log — every write an event
(who, what, sha), the audit trail ([§1.16](03-context.md#dissolved-artifacts)). Crash-consistent, with idempotent
replay and boot reconciliation ([principle 4](01-introduction.md#principles),
[§2 flow 8](flows/README.md)). The store is Postgres, with the core as its only writer and no state in git
([D-f1](decisions/D-f1-state-store.md), confirmed 2026-12-19). Postgres runs on the user's NAS or
existing server, and the core VM stays stateless (confirmed 2026-12-19, gap
closing batch 5, G16). Briefs live in the core store (confirmed 2026-12-19, [§1.15](05-glossary.md#115-brief)).
Every git branch has one writer (G11 closed, confirmed): a PR branch is written
only by the attempt that holds it, develop and main change only through GitHub
merges by the lander, and each job has its own worktree.

## External watchdog

Restarts the core and notifies after a crash or power loss; adoption of running
jobs (after the MWE, which kills and relaunches them; G17) and automatic resume at the usage reset belong to recovery
([principle 4](01-introduction.md#principles), [§2 flow 8](flows/README.md), [§1.14](05-glossary.md#114-usage_state)).

## Web UI

The only human surface: blocked-on-you, one-by-one decisions, approvals, feed,
Pause, knobs with value and effect visible, milestone and goal progress, and a
separate **upstream tab** (below); everything rendered from state, never
hand-edited; every user action is an event ([§2 flow 10](flows/README.md),
[§1.6](05-glossary.md#16-knobs), [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow)). **Svelte** (confirmed 2026-12-19, the user's
own note), delivered as **SvelteKit with the static adapter in SPA mode**
(confirmed 2026-12-19, gap closing batch 6, G37): the Rust core serves the build
output, a **typed JSON API** and **server-sent events**; there is **no Node at
runtime**; login is handled at the traefik layer. This supersedes J49 (a page
rendered on the server by the Rust core). The MWE ships only a minimal decision
page ([04-strategy.md](04-strategy.md#steps), step 2); flow 10 is drafted by
the self-hosting factory and reviewed by the user.

## Generators

Config items, not code: the core runs the configured generators when the queue
runs dry and creates the rows they emit. Each emitted row links the goal it
concerns (and so that goal's milestone) or no goal, as upkeep in the filler band
(confirmed 2026-12-19, round 7, revising "each targets a milestone";
[§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone), [§1.19](05-glossary.md#119-goal)). Enabled by default: planner, quality review, security review,
e2e-test growth. Follow-ups are not a generator: the core creates them from a
job's typed result ([§1.17](05-glossary.md#117-generator)). Config shape: [§2 flow 11](flows/README.md).

**Planner.** Decomposes the active milestone's goals into tasks and may add tasks
to an open goal (**judgment**, J28); proposes goals of its own (confirmed
2026-12-19, round 7). **Ingest** is a separate job kind, not a
generator: it reads an input document (e.g. the user's feedback documents) and
its typed result proposes goals (confirmed 2026-12-19, round 7; tier `complex`,
**judgment**, J29; [§1.10](05-glossary.md#110-model_tier)). Both follow the **ingest flow** (confirmed
2026-12-19, rounds 7b and 8b): clear input becomes a goal straight away; unclear
input becomes a research task, which may end in a decision under the normal
reversibility rules; items paused by the user, or waiting on held decisions, are
never proposed; there is no approval step (G22 resolved;
[§1.19](05-glossary.md#119-goal); clarity as a typed-result field and the core-side
refusal are **judgment**, J48). The planner also **re-plans a goal whose exit
check failed** (confirmed, round 7b). Evidence that most proposals will be
unclear (verified, workspace `cf1f06efc`): the spec has only 6 real designed
sections and 27 `Not built yet` claims (31 ids), mostly from the 2026-10-08
backfill; planners T-3634, T-3667 and T-3691 found "the spec yields almost
nothing buildable now" ([§1.19](05-glossary.md#119-goal)).

## Goals and exit checks

The core links tasks to goals, enters a goal's `closing` state when its last
open task finishes, and runs its exit check: a static check as an `action`, or an
agent exit check as a job with a typed pass/fail result (confirmed 2026-12-19,
round 7; [§1.19](05-glossary.md#119-goal)). A pass closes the goal and writes spec status (below);
a fail sends the goal back to `open` and dispatches the planner to re-plan it
(confirmed 2026-12-19, round 7b; no task proposed → a redesign decision,
**judgment**, J43). A **regression** of a closed goal creates a P0/P1 fix row in
the upkeep lane linked by `regression_of`; the goal stays closed unless the fix
fails to restore the exit check (confirmed, round 7b; link and "fails" rule
**judgment**, J42). Every goal has an exit check (confirmed 2026-12-19, gap
closing batch 3, G21); static checks come from a closed predicate set plus
`repo_check(name)`, which runs a script from the repo's `checks/` on a work host
with no secrets, never on the core — a goal names a check and never contains
one; agent checks run at `complex` and must give evidence per cited spec id;
each check has a `rerun` field, `on_merge` or `nightly`, plus a rerun on a late
red; agent-checked goals are not re-judged (confirmed, batch 3, G23, G25;
[§1.19](05-glossary.md#119-goal)). Flow: [§2 flow 11](flows/README.md).

## Spec status

When a goal closes, the core marks its cited spec ids built (confirmed
2026-12-19, round 7): **judged built** when an agent exit check closed it, with
the judge's evidence, and **verified built** when a static check did; a later
static check can upgrade judged to verified (confirmed 2026-12-19, round 8). A
regression's fix that fails to restore the check reverts the status with the
goal (confirmed, round 7b). The status of each spec id is core data, generated from
goal closes, never hand-edited; spec drift is a computed check (confirmed, same
round). Mechanics (**judgment**, J34): the core stores the status per spec id;
the spec pages' `Status:` lines (`docs/arch/spec/*.md`) become a generated view
that a core action writes into the product repo as a normal PR the lander merges;
a spec line that disagrees with the generated status is reported as drift, not
silently overwritten. A goal may cite only ids that exist once in the spec.
The spec never used its `(withdrawn: …)` marker — dropped ids were deleted
(verified, workspace `cf1f06efc`) — so a goal can end up citing an id that no
longer exists. **The lander's pre-check refuses a PR that deletes a spec id a
goal cites**, and the fixer marks such an id `(withdrawn: …)` instead
(confirmed 2026-12-19, gap closing batch 4, G31; J44 confirmed).

**The `spec-claims.py` checker** (T-3004; verified, it lists a page's "not built"
/ "designed" / "pending" claims and marks one *suspect* when a done board row
cites one of its ids in prose, with a 30-day review file, T-3030) is reference
material, not a component: its suspect rule string-scans row prose, which the
core does not do (confirmed 2026-12-13, Q2). Its job — "does the spec text match
what was built?" — becomes the drift check above, computed from goal closes.
It remains useful as a one-off comparison during the import of open state before
the cutover (**judgment**, J34; shadow mode was dropped, G32).

## Factory-factory and the release path

**What it is** (the user's idea, round 8b; shape confirmed 2026-12-19, round
8c). The factory-factory is a factory whose product is factory-core, and the
puddle factory can give it input. It is **a second instance of the core on a
pinned released version, with its own state DB**, working on the factory-core
repo. It **never runs the code it changes**: it builds the next version while
running a released one. New versions reach the running factories through a
**release gate** (confirmed 2026-12-19, round 8c).

**Rollout** (confirmed 2026-12-19, round 10). The factory-factory
**auto-deploys its own versions, with automatic rollback**. A version reaches
the **puddle factory only through the release gate with the user's approval**.
This supersedes round 8c's "its own upgrade is a deliberate step the user
approves" for the factory-factory itself.

**Rollback: probation until N jobs succeed** (confirmed 2026-12-19, gap closing
batch 7; it replaces round 12's "health checks fail within N ticks"). A new
factory-factory version stays on probation until **N job results have been
applied and one PR has landed** (N = 3, a reversible default). **Any health
failure or failed reconciliation during probation rolls it back.** There is no
time limit, so a factory that runs no jobs never counts as trusted.

**Release builds** (closed 2026-12-19 by confirmed decisions, G28): **a GitHub
Actions workflow on factory-core builds the release artifacts**; a version is a
GitHub release, and the **puddle gate is the GitHub release-environment
approval** (confirmed, round 12). Mechanics (**judgment**, reversible default,
J62): the factory-factory creates the tag and the release (within the round-3
allow-list); it deploys itself from the workflow's artifact; the puddle deploy is
a job in the same workflow, gated on that environment.

**Before it exists** (confirmed 2026-12-19, rounds 8 and 11): the user builds
the walking skeleton and the cut-down MWE with interactive agent sessions in
this repo, outside the puddle factory. The MWE then runs as the factory-factory
and builds the rest; the one-time import of puddle's open state and the single
puddle cutover come last (confirmed 2026-12-19, gap closing batch 5, G32, which
dropped shadow mode; [04-strategy.md — Build order](04-strategy.md#build-order)).

**Release gate, canary v1** (confirmed 2026-12-19, round 8d: "replayable, build
the diff later"). v1 ships three things: **regression tests** (the experiment's
incidents as tests, [D-f2](decisions/D-f2-action-layer.md)), the **release gate**
(a version that fails them does not reach a running factory), and **one-step
rollback** to the previous pinned version. The core must be a **pure function of
recorded events** ([02-constraints.md](02-constraints.md#replayable-core)) so that a
replay diff — the new version replayed over a factory's recorded events, its
outputs diffed against what the old version did — can be added later as the
canary (G29 resolved apart from that later tool). Mechanics (**judgment**,
reversible default, J45): an instance switches version at a tick boundary, by a
restart that goes through the same boot reconciliation as a crash
([§2 flow 8](flows/README.md)); a version may not write an event or schema the
previous pinned version cannot read, or the rollback would not be one step.

**Usage across instances** (confirmed 2026-12-19, round 8d). Both instances
draw on one account's 5 h / 7 d windows. Each paces on the **account-wide**
usage and is **unaware of the other** (user: the two factories "should be unaware
of each other"). Accepted risk: overshoot or oscillation, because both react to
the same numbers. Mitigation (**judgment**, J46): conservative, damped pacing
per instance ([§1.14](05-glossary.md#114-usage_state)). Each instance reads usage from its own daemons'
heartbeats and limit errors (G30 closed 2026-12-19 by confirmed decisions; a
usage broker was offered and declined). Each instance has its own database and
role on the shared Postgres server (**judgment**, J64).

**Why it is expected to be small** (evidence and inference). In the experiment,
the factory improved itself: about **676 of 3,669 board rows** were work on the
factory rather than the product (verified, PuddleDarkFactory survey of the
workspace board, 2026-12-19). Most of them were patches for failure modes of the
LLM orchestrator (inference, **judgment**; not counted row by row): the
failure classes the deterministic core removes by design. The
count is therefore an upper bound on the factory-factory's load, not a forecast.

**Input from the puddle factory: GitHub issues on factory-core** (confirmed
2026-12-19, gap closing batches 4 and 5, G28). The repo is the interface, so the
two instances stay unaware of each other with no human relay:

- The puddle factory opens a feedback issue on factory-core **only from a closed
  retro or incident finding that cites events and metrics**. It needs a
  reproduction or a measured effect and a proposed acceptance check. It is
  checked against open issues first; a duplicate only adds evidence to the
  existing issue. **At most N issues per day** (a knob). The user: "opening an
  issue is not just fire and forget".
- **Boundary:** autonomous issue posting goes **only to repos explicitly
  configured as own**; the core refuses any post elsewhere, so no automatic
  post reaches another public repo ([§1.6](05-glossary.md#16-knobs) allow-list).
- A **generator in the factory-factory** reads those issues and turns them into
  work through the ingest flow ([§1.19](05-glossary.md#119-goal)).

Mechanics (**judgment**, reversible defaults, J61): the issues carry the label
`factory-feedback`; the generator dispatches an `ingest` job per new or updated
issue; the daily cap defaults to 3.

## Upstream / dependency-fork tracking

A first-class subsystem (confirmed 2026-12-19, round 3, the user's idea): a part
of the factory that tracks forks of dependencies, links upstream issues to local
patches, and monitors upstream for updates.

**Its own UI tab and flow** (confirmed 2026-12-19, gap closing batch 4, G13).
User: "Upstream filings are a separate tab from the decisions (as they have
their own flow and semantics). This will allow us to keep it separate, while
still allowing us to keep track of the changes we apply in our forks". The tab
links each filing to the fork patch it concerns.

**Autonomy** (confirmed 2026-12-19, batch 5, G13): **the user approves each
upstream filing** (an issue or PR on a project we do not own) in the upstream
tab. **Fork patches and rebases proceed without approval.** [§1.8](05-glossary.md#18-reversibility) keeps
filing upstream irreversible.

History (verified, `PuddleDarkFactory/02-protocol/lessons-learned.md` and
`05-steering/decisions-and-steering.md`): in the experiment, **D-110**
(standing policy, 2026-10-08: "standing policy of no filing issues stands,
always local only for now") kept every filing local. Drafts were prepared in
`upstream-issues/<project>-<slug>/` (analysis, repro, issue and PR text,
patches), never filed without the user's go per issue, and parked on the D-45
list rather than raised as new decisions: 20 issues prepared, 0 filed, and the
fixes carried in forks. The loop never stalled on them. The upstream tab is
that list made first-class, with approval per filing instead of a blanket
"local only".

**Scope** (**judgment**, reversible default, J60): none of this is in the
walking skeleton or the MWE; the factory-factory drafts the upstream flow and
the fork-tracking design in step 3 through research → decisions, and the user
reviews it before it is applied (round 10 split).

## Driver (bootstrap operator)

The driver is a dedicated local Claude Code session that builds the walking
skeleton and the first MWE, then operates the MWE until the factory-factory
handover (confirmed 2026-12-19, round 13).

**What it does:**
- feeds goals and tasks from reviewed design docs;
- watches the MWE and diagnoses stuck work;
- fixes the core through PRs, which it may merge after CI and the regression
  suite;
- answers the MWE's reversible technical decisions;
- tunes knobs within bounds, each change logged as an event;
- prepares design questions for the user.

**What it never does:**
- tick or dispatch: the MWE's loop never depends on it;
- settle design decisions, or draw flows 2, 4, 5, 6, 8 or 11;
- apply agent-drafted design before the user has reviewed it.

**State:** kept in the factory-core repo (`STATUS.md` handoff), so a fresh
session can take over after a context reset or death.

**End: the handover** (confirmed 2026-12-19, gap closing batch 6, G35). The
driver steps back after **a 7-day unattended run**: over 7 consecutive days,

- at least 10 factory-core PRs merged with no human action;
- at least one goal closed by its exit check;
- at least one usage stop with an automatic resume at the reset;
- zero driver `unstick` actions.

Driver bug-fix PRs do not reset the count. After the handover the driver is
summoned only for incidents.

**Bounds and identity** (confirmed 2026-12-19, batch 6, G36). A **bounds table**
in config gives the driver a min and max per knob it may tune. `stop`, `usage`,
the reserve and `release_go` are **user-only**. The driver has **its own
token**, so every event it causes carries `actor=driver` and a class: `tune`,
`unstick`, `feed` or `fix`; the handover count reads these classes. The bounds
(**judgment**, reversible defaults, J65): `goal_wip` 1–unlimited,
`small_task_min` 10–60 min, `decay_flag_n` 3–15, each STALE_BLOCKED_H value
24 h–14 d; `unstick` = a manual state change, kill or relaunch.

**Usage** (confirmed 2026-12-19, batch 6, G36): the driver's usage **counts as
the user's own, inside the reserve** ([§1.14](05-glossary.md#114-usage_state)); the core cannot pace
an outside session. It defers heavy work while the subscription pool is in
`stop` (**judgment**, reversible default, J54).
