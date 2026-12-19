# Building blocks

The parts of the core, derived from the glossary, the flows and the decisions.
Each block names where its behaviour is defined; nothing here is new design.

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
Pause, knobs with value and effect visible, milestone progress; everything
rendered from state, never hand-edited; every user action is an event ([§2 flow 10](flows/README.md),
[§1.6](05-glossary.md#16-knobs), [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow)).

## Generators

Config items, not code: the core runs the configured generators when the queue
runs dry and creates the rows they emit, each targeting a milestone ([§1.17](05-glossary.md#117-generator),
[§1.18](05-glossary.md#118-milestone)). Enabled by default: planner, quality review, security review,
e2e-test growth. Follow-ups are not a generator: the core creates them from a
job's typed result ([§1.17](05-glossary.md#117-generator)). Config shape: [§2 flow 11](flows/README.md).

## Upstream / dependency-fork tracking (not designed)

A first-class subsystem (confirmed 2026-12-19, user idea, not designed): a part of
the factory that tracks forks of dependencies, links upstream issues to local
patches, and monitors upstream for updates. Whether filing upstream issues/PRs is
autonomous is not yet settled ([known gap G13](07-open-questions.md#known-gaps)).
