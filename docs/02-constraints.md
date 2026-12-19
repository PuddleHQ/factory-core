# Constraints

Hard constraints on the design, collected from the principles, the glossary and
the user's decisions. Each one links to where it is defined; nothing here is new.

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
