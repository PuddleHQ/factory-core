# Building blocks

The parts of the core, derived from the glossary, the flows and the decisions.
Each block names where its behaviour is defined; nothing here is new design,
except the round-7 spec-status mechanics, labelled **judgment** (J34).

## Scheduler

Computes `launch_queue` every tick from state: the eligibility predicate and the
total order ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)), host admission by tags and reservation ([§1.3](05-glossary.md#13-host_tags)), file
overlap and the area cap ([§1.4](05-glossary.md#14-footprint)), usage pace and reserve ([§1.14](05-glossary.md#114-usage_state)). Enforces the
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
is the lander's off-switch ([§1.6](05-glossary.md#16-knobs)). Built in build stage C
([04-strategy.md](04-strategy.md#build-order)).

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
[§1.6](05-glossary.md#16-knobs), [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow)).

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
2026-12-19, round 7; approval open, G22). **Ingest** is a separate job kind, not a
generator: it reads an input document (e.g. the user's feedback documents) and
its typed result proposes goals (confirmed 2026-12-19, round 7; tier `complex`,
**judgment**, J29; [§1.10](05-glossary.md#110-model_tier)).

## Goals and exit checks

The core links tasks to goals, enters a goal's `closing` state when its last
open task finishes, and runs its exit check: a static check as an `action`, or an
agent exit check as a job with a typed pass/fail result (confirmed 2026-12-19,
round 7; [§1.19](05-glossary.md#119-goal)). A pass closes the goal and writes spec status (below);
a fail is open (G20). Flow: [§2 flow 11](flows/README.md).

## Spec status

When a goal closes, the core marks its cited spec ids built (confirmed
2026-12-19, round 7). The status of each spec id is core data, generated from
goal closes, never hand-edited; spec drift is a computed check (confirmed, same
round). Mechanics (**judgment**, J34): the core stores the status per spec id;
the spec pages' `Status:` lines (`docs/arch/spec/*.md`) become a generated view
that a core action writes into the product repo as a normal PR the lander merges;
a spec line that disagrees with the generated status is reported as drift, not
silently overwritten. A goal may cite only ids that exist once in the spec.

**The `spec-claims.py` checker** (T-3004; verified, it lists a page's "not built"
/ "designed" / "pending" claims and marks one *suspect* when a done board row
cites one of its ids in prose, with a 30-day review file, T-3030) is reference
material, not a component: its suspect rule string-scans row prose, which the
core does not do (confirmed 2026-12-13, Q2). Its job — "does the spec text match
what was built?" — becomes the drift check above, computed from goal closes.
During shadow mode it remains useful as a one-off comparison for the import
(**judgment**, J34).

## Upstream / dependency-fork tracking (not designed)

A first-class subsystem (confirmed 2026-12-19, user idea, not designed): a part of
the factory that tracks forks of dependencies, links upstream issues to local
patches, and monitors upstream for updates. Whether filing upstream issues/PRs is
autonomous is not yet settled ([known gap G13](07-open-questions.md#known-gaps)).
