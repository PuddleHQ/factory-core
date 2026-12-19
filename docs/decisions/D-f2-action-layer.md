# D-f2 — Action layer

*Fork 2. Formerly `DESIGN.md` §4, "The action layer".*

## Status

Open — rec (a).

## Context

How the core performs real-world actions (PRs, landings, CI, host).

## Options

Effort and reversibility per option: not yet recorded.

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

## Recommendation

(a) Reuse the proven scripts as the action layer.

## Consequences

Not drawn yet. Items that depend on this fork:

- The `action` half of the dispatch rule ([§1.13](../05-glossary.md#113-dispatch)).
- Mapping the orchestrator's LLM `do:` surface to core actions or job kinds
  ([known gap G10](../07-open-questions.md#known-gaps)).
- The landing flow ([§2 flow 6](../flows/README.md)) and the lander and action-layer blocks
  ([06-building-blocks.md](../06-building-blocks.md#action-layer)).
