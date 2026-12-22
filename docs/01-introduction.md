# Introduction

## Status and origin

**Status: the walking skeleton is built and ran live on 2026-12-20** ([the run
record](skeleton-run-2026-12-20.md)). The flows of the next step, the cut-down MWE,
were signed off by the user on 2026-12-22, and its build has started. This design (the `docs/` tree) is the single
reference the build starts from. It is a living document; [07-open-questions.md](07-open-questions.md) lists what is open.
**Code gate per build step** (confirmed 2026-12-19, round 12; it replaces the
2026-12-13 rule that every flow be drawn first): each build step's code starts
once the flows that step needs are drawn and reviewed
([04-strategy.md — Steps](04-strategy.md#steps)).

Origin: the puddle-workspace dark-factory experiment (2026-08-18 → still running
at 2026-12-18: a weekly-limit stop on 12-12, restarted by the user 12-16, v0.3.0
published 12-18 — `PuddleDarkFactory/07-validation-2026-12-19.md` §E), distilled
into the `PuddleDarkFactory` research artifacts. The workspace is **not frozen**;
evidence cited here names the commit it was read at. The orchestrator — a
long-lived LLM chat session that ran ticks, judged, spawned workers and carried
state — is replaced entirely by this deterministic core. See `STATUS.md` for what
is decided and open, and `README.md` for where the evidence lives.

## Goals

The deterministic core that replaces the dark-factory orchestrator: a single
opinionated harness for one workflow — tasks → agent jobs → PRs → decisions —
owned by a deterministic service and steered through a web UI. There is no
persistent LLM orchestrator session; the orchestrator is replaced by the core
(`README.md`). The build steps and the measure each one must meet are in
[04-strategy.md — Build order](04-strategy.md#build-order).

## Two loops

(Confirmed 2026-12-22.) The user steers the **driver**, an agent session. The driver
uses the **factory** as a user would: it submits goals and comments, and it answers
the decisions that are `easy` or `moderate` to undo. Inside the factory "the user" therefore
means the driver, except where a rule says user-only. The user does not see the
factory's queue. The user sets the direction: the user signs off the flows, and answers
the `fundamental` and irreversible decisions, which the driver brings to them
([06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator)).

## Principles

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
   2026-12-19). **Temporary override** (confirmed 2026-12-22): for now the core, the
   daemon and the usage probe run on the user's WSL machine, and deployment comes
   later. The rule stays the target
   ([flow 8 §1](flows/flow-08-recovery.md#1-where-the-parts-run-mwe)). Evidence: 2026-12-01 the WSL user slice closed and systemd
   SIGKILLed `user@1000.service`, taking the lander, pr-watch, heartbeat and the
   agents with it; the user's PC was powered off on 12-13 and on 12-18 (~18:40Z,
   with uncommitted briefs and 2,045 unpushed trail lines); and after every
   weekly-limit stop nothing restarted the loop when the window reset (12-05: reset
   6.75 h before anyone restarted) (validation §A.2, §A.8, §E; the 12-13 power-off
   is from the user's 2026-12-19 answer, not re-checked in the trail).
5. **Decisions gate work; the loop never stalls.** Blocking is a real property of
   the task graph — a design decision gates the UI, and that is correct. What must
   never happen is the *loop* stalling: the scheduler routes around waiting items
   and fills everything eligible, and decisions that are easy to undo proceed on a
   default with correction later. A moderate one does so only after a separate
   judging pass agrees (confirmed 2026-12-22, [§1.8](05-glossary.md#18-reversibility)). "Never block" becomes "never stall."
6. **The factory never stops.** As long as nothing blocks it, the run continues —
   hands-off is the default operating mode, not a knob. When the queue runs dry,
   generators ([§1.17](05-glossary.md#117-generator)) produce new work (in the MWE the planner and a daily
   quality review; later also security review and e2e tests) instead of idling, and milestones ([§1.18](05-glossary.md#118-milestone)) give the work a roadmap.
7. **Single-purpose knobs.** Every knob has exactly one clear purpose and no vague
   interactions with the others — the failure mode of non-deterministic
   orchestration was vague, overlapping rules. "Standing orders" is not a settings
   section: each one is absorbed into a default mode, a single-purpose knob, a
   generator, or a milestone.

## User contract

**User contract (preserved).** The driver holds this contract with the factory
(confirmed 2026-12-22, two loops). One-by-one decisions with effort and
reversibility; an Open list in two views, most blocking first and by priority; async wherever possible; IDs with names everywhere;
knobs as single-purpose data. A deterministic program changes *who* ticks, not
*what the user owes or receives*. **Goals** (confirmed 2026-12-19, round 7): the
user creates goals (features) and assigns them to milestones, and can hand in
new input documents to be ingested as goals; the planner proposes goals too.
Planner and ingested goals need no approval: they follow the ingest flow — clear
input becomes a goal, unclear input goes to research and then a decision under
the normal default rules, and items the user paused or that wait on held
decisions are never proposed (confirmed 2026-12-19, rounds 7b and 8b; see
[§1.19](05-glossary.md#119-goal)). **Broken and small work comes before new feature
work** (confirmed 2026-12-19, round 8b; [§1.2](05-glossary.md#12-launch_queue)). Tasks without a goal
form the **maintenance lane**; the user's own requests that are not maintenance
become a goal, or join one, in the current or next milestone; there is no
immediate tier (confirmed 2026-12-19, round 9; [§1.18](05-glossary.md#118-milestone)).

**Autonomy boundary** (verified, workspace
`work/memory/feedback_orchestrator_merges_every_pr.md` at `816608f5f`, user
2026-12-17: "Owner merges is the anti-thesis of this whole dark factory"): the
factory merges every PR, including product PRs into `main`. The driver puts the
PRs that it writes itself into the same merge queue, behind the same required
checks (**judgment**, F8-J10). The user is asked
only for decisions that cannot be derived; the only owner-gated step of a
release is the final publish approval in the GitHub release environment; it
is the only go (no `release_go` knob, confirmed 2026-12-20, J70).
**Hands-off is permanent** (confirmed 2026-12-19): there is no present/away
switch. How hard an option is to undo decides whether it defaults (confirmed
2026-12-22; it narrows round 8's rule that every reversible decision defaults
straight away). An `easy` one defaults at once, and a `moderate` one after a
separate judging pass agrees. A `fundamental` or irreversible one waits for the user.
A default that much merged work builds on is
flagged to the top of the driver's list, and nothing pauses (confirmed, round 8b;
[§1.8](05-glossary.md#18-reversibility)).

**Outward actions** (confirmed 2026-12-19): the factory may take a short, fixed
list of outward actions alone — releases up to the release-environment approval,
repo settings on its own repos, creating new repos, scaling up free resources,
and opening issues on repos explicitly configured as its own (confirmed
2026-12-19, gap closing batch 4, G28; the core refuses any other autonomous
post) —
recorded in
[05-glossary.md — 1.6 `knobs`](05-glossary.md#16-knobs). The
release-environment approval is the only go: the factory prepares a release
whenever the release conditions hold (confirmed 2026-12-20, J70).
**Paid resources are never autonomous**. Each **upstream filing** waits for the
user's approval in its own UI tab, while fork patches and rebases proceed
(confirmed 2026-12-19, batches 4 and 5, G13). Any other outward action is a
decision.
