# Constraints

Hard constraints on the design, collected from the principles, the glossary and
the user's decisions. Each one links to where it is defined; nothing here is new,
except the replayable-core constraint (confirmed 2026-12-19, round 8d), the
implementation language and the auth terms (confirmed 2026-12-19, rounds 10 and
11), which are defined here.

## Implementation language

- **Rust** (confirmed 2026-12-19, round 11).
- The minimal decision page of the MWE ([04-strategy.md](04-strategy.md#steps),
  step 2) is server-rendered HTML from the Rust core, so there is no second UI
  language (**judgment**, reversible default, J49 — a proposal for the user,
  not settled).

## Auth and terms

- **Auth stays on the Claude subscription** (confirmed 2026-12-19, round 10),
  as an **accepted risk**. The terms (verified, Claude Code docs:
  legal-and-compliance, 2026-12-19): subscription OAuth is "designed to support
  ordinary use of Claude Code"; services built on it "should use API key
  authentication". The 5 h / 7 d pacing design stays
  ([§1.14](05-glossary.md#114-usage_state)).
- Not documented (verified absent, Claude Code docs: headless, cli-reference,
  errors, 2026-12-19): the exit code of `claude -p` on a usage stop, and any
  headless usage API. The skeleton captures the real error shape with one
  deliberate limit hit (G33); where an instance reads account usage stays open
  (G30).

## Runtime-agnostic

- The core is **not pinned to claude** (decided 2026-12-13): the job runner talks
  to a runtime interface, and hybrid remote/local runtimes are wanted
  ([D-rt](decisions/D-rt-agent-runtime.md)).
- The vocabulary names capability tiers, not model names; the tier → model
  mapping is user-managed runtime config, never hardcoded in the core ([§1.10](05-glossary.md#110-model_tier),
  [D-tier](decisions/D-tier-resolved.md)).
- A runtime that cannot report a uniform turn count is budgeted on tokens only
  ([§1.11](05-glossary.md#111-turn_budget)).
- Open: how usage budgets are defined per runtime ([§1.14](05-glossary.md#114-usage_state);
  [known gap G2](07-open-questions.md#known-gaps)).

## Resilience

- The loop survives power loss and crashes: crash-consistent state, idempotent
  transitions, boot reconciliation, jobs in separate process groups, an external
  watchdog; coming back from a dead machine needs no human step
  ([principle 4](01-introduction.md#principles)).
- The core runs on a separate small always-on VM / cloud box, not on the user's
  desktop or WSL (confirmed 2026-12-19, [§0 principle 4](01-introduction.md#principles)).
- On a usage-limit hit the core reads the reset time from the runtime's limit
  error and resumes automatically (confirmed 2026-12-19, [§1.14](05-glossary.md#114-usage_state)).
- Resilience constrains every state-store option
  ([D-f1](decisions/D-f1-state-store.md)).
- **Crash consistency between the core, the host daemon and GitHub is proven
  by fault-injection tests** (for example `kill -9` at each step of dispatch and
  merge), not argued (**judgment**, J50, from the Fable risk ranking of
  2026-12-19, [04-strategy.md](04-strategy.md#complexity-and-risks)). The
  walking skeleton's `kill -9` measure is the first such test.

## Replayable core

- **The core must be a pure function of recorded events** (confirmed 2026-12-19,
  round 8d): given the same recorded event log, a version of the core produces
  the same actions, jobs and state. This is what lets a replay diff — a new
  version replayed over a factory's recorded events, its outputs diffed against
  the old version's — be added later as the canary
  ([06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path); G29).
- Consequence (**judgment**, reversible default, J47): every input the core acts
  on is recorded as an event before it is used — GitHub state, usage samples and
  limit errors, host registrations and resource samples, job results, user
  events, and the tick's clock reading. Nothing is read live inside a decision.
  The shadow-mode diff of build step 4 ([04-strategy.md](04-strategy.md#steps))
  is the same idea applied to the experiment.

## Separate builder and pinned versions

- The user builds the walking skeleton and the cut-down MWE with interactive
  agent sessions in this repo, outside the puddle factory; the MWE then runs as
  the factory-factory and builds the rest; the puddle factory is untouched
  until shadow mode and cutover (confirmed 2026-12-19, rounds 8 and 11;
  [04-strategy.md](04-strategy.md#build-order)).
- A factory never runs the code it changes: the factory-factory runs a pinned
  released version and new versions reach the puddle factory only through the
  release gate with the user's approval, with one-step rollback (confirmed
  2026-12-19, rounds 8c, 8d and 10). The factory-factory **auto-deploys its own
  versions with automatic rollback** (confirmed, round 10; this supersedes
  round 8c's user-approved upgrade step;
  [06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).

## No hand-edits

- The core owns every write: nothing is hand-edited. The user writes only through
  the web UI, which emits events the core applies; a job writes only its own
  brief ([§1.15](05-glossary.md#115-brief)) and changes state only by a typed result the core checks ([§1.1](05-glossary.md#11-taskstate),
  [§1.13](05-glossary.md#113-dispatch)).
- Hand edits are impossible because there is no file to edit; every write is an
  append-only event ([§1.16](03-context.md#dissolved-artifacts)).
- No free-text field is string-scanned for any rule input: PR linkage is the
  structured `prs` column (confirmed 2026-12-13, Q2; [§1.1](05-glossary.md#11-taskstate)).

## Knob discipline

- Every knob has exactly one clear purpose and no vague interactions with the
  others ([principle 7](01-introduction.md#principles)); "standing orders" is
  dissolved into default modes, single-purpose knobs, generators and milestones
  ([§1.6](05-glossary.md#16-knobs)).
- The gates read knobs every tick; changing one is an event, effective next tick;
  the user is the only writer, through the UI ([§1.6](05-glossary.md#16-knobs)).
- The UI must make every knob's current value and its effect on state visible
  ([§1.6](05-glossary.md#16-knobs)).
- Structural axes (flows, state machines) are code, changed by PR; only the axes
  that genuinely changed during the experiment are knobs
  ([principle 1](01-introduction.md#principles)).
