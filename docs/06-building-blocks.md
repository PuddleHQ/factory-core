# Building blocks

The parts of the core, derived from the glossary, the flows and the decisions.
Each block names where its behaviour is defined; nothing here is new design,
except the round-7 spec-status mechanics, labelled **judgment** (J34), and the
factory-factory and release path (rounds 8b–8d), labelled per item.

## Scheduler

Computes `launch_queue` every tick from state: the eligibility predicate and the
total order ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)), host admission by tags and reservation ([§1.3](05-glossary.md#13-host_tags)), file
overlap and the area cap ([§1.4](05-glossary.md#14-footprint)), usage pace and reserve ([§1.14](05-glossary.md#114-usage_state)). The order puts P0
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
([flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume)). Flow:
[§2 flow 5](flows/README.md); open: [D-rt](decisions/D-rt-agent-runtime.md).

## Host agent daemon

Runs on every work host (confirmed 2026-12-19). It registers with the core,
reporting its tags and resources, then pulls jobs and checks. It starts each
runtime in its own process group and streams runtime events and resource
samples (peak cores, RAM and disk per job; these feed the reservation measure in
[§1.3](05-glossary.md#13-host_tags)) back to the core. It reports deaths with
their cause. Hosts need no inbound ports, a host may come and go, and running
jobs survive a core restart: the daemon re-attaches and the core adopts them at
boot reconciliation ([§2 flow 8](flows/README.md)). The protocol and auth are
open (G17).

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
skeleton (build step 1, [04-strategy.md](04-strategy.md#steps)).

## State store

Task and decision state plus the append-only event log — every write an event
(who, what, sha), the audit trail ([§1.16](03-context.md#dissolved-artifacts)). Crash-consistent, with idempotent
replay and boot reconciliation ([principle 4](01-introduction.md#principles),
[§2 flow 8](flows/README.md)). The store is Postgres, with the core as its only writer and no state in git
([D-f1](decisions/D-f1-state-store.md), confirmed 2026-12-19). Briefs live in the core store (confirmed 2026-12-19, [§1.15](05-glossary.md#115-brief)).

## External watchdog

Restarts the core and notifies after a crash or power loss; adoption of running
jobs and automatic resume at the usage reset belong to recovery
([principle 4](01-introduction.md#principles), [§2 flow 8](flows/README.md), [§1.14](05-glossary.md#114-usage_state)).

## Web UI

The only human surface: blocked-on-you, one-by-one decisions, approvals, feed,
Pause, knobs with value and effect visible, milestone and goal progress; everything
rendered from state, never hand-edited; every user action is an event ([§2 flow 10](flows/README.md),
[§1.6](05-glossary.md#16-knobs), [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow)). The MWE ships only a minimal decision page
([04-strategy.md](04-strategy.md#steps), step 2), server-rendered from the Rust
core (**judgment**, J49, [02-constraints.md](02-constraints.md#implementation-language)); flow 10 is drafted by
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
**judgment**, J42; detection schedule open, G23). Flow: [§2 flow 11](flows/README.md).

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
longer exists. Proposal (**judgment**, J44, **not applied**; G31): the lander's
pre-check refuses a product PR that deletes a spec id a goal cites, and the spec
marks such an id `(withdrawn: …)` instead.

**The `spec-claims.py` checker** (T-3004; verified, it lists a page's "not built"
/ "designed" / "pending" claims and marks one *suspect* when a done board row
cites one of its ids in prose, with a 30-day review file, T-3030) is reference
material, not a component: its suspect rule string-scans row prose, which the
core does not do (confirmed 2026-12-13, Q2). Its job — "does the spec text match
what was built?" — becomes the drift check above, computed from goal closes.
During shadow mode it remains useful as a one-off comparison for the import
(**judgment**, J34).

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
approves" for the factory-factory itself. What triggers the automatic rollback
is open (G29).

**Before it exists** (confirmed 2026-12-19, rounds 8 and 11): the user builds
the walking skeleton and the cut-down MWE with interactive agent sessions in
this repo, outside the puddle factory. The MWE then runs as the factory-factory
and builds the rest; shadow mode against puddle and the puddle cutover come
last ([04-strategy.md — Build order](04-strategy.md#build-order)).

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
per instance ([§1.14](05-glossary.md#114-usage_state)). Open: where each instance reads
account usage when it runs on a separate VM; a usage broker was offered and
declined (G30).

**Why it is expected to be small** (evidence and inference). In the experiment,
the factory improved itself: about **676 of 3,669 board rows** were work on the
factory rather than the product (verified, PuddleDarkFactory survey of the
workspace board, 2026-12-19). Most of them were patches for failure modes of the
LLM orchestrator (inference, **judgment**; not counted row by row): the
failure classes the deterministic core removes by design. The
count is therefore an upper bound on the factory-factory's load, not a forecast.

What stays open — which repo and instance own release builds, and how the
puddle factory's input reaches it — is G28 ([07-open-questions.md](07-open-questions.md#known-gaps)).

## Upstream / dependency-fork tracking (not designed)

A first-class subsystem (confirmed 2026-12-19, user idea, not designed): a part of
the factory that tracks forks of dependencies, links upstream issues to local
patches, and monitors upstream for updates. Whether filing upstream issues/PRs is
autonomous is not yet settled ([known gap G13](07-open-questions.md#known-gaps)).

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

**End:** at the factory-factory handover (criterion open, G35). After that it
is summoned only for incidents.

**Usage (judgment, J54; reversible default):** the driver's tokens come from
the same subscription as the MWE's jobs. It defers heavy work while the core's
usage state is `stop`.
