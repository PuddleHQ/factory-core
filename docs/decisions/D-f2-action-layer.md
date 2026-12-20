# D-f2 — Action layer

*Fork 2. Formerly `DESIGN.md` §4, "The action layer".*

## Status

**Decided 2026-12-19 (confirmed, user): reimplement everything** (option b).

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

- **(d) Split by class (evidence-based, 2026-12-19).** Reuse the PURE host-side
  scripts as-is; wrap the COUPLED ones through their existing seams; reimplement
  the POLICY scripts in the core. See the evidence below.

To be settled by drawing the landing and action flows.

## Evidence: script coupling (verified, workspace HEAD `27b7887b1`, 2026-12-19)

35 scripts, 13,222 lines (bash, plus `fill-to-cap.py` and `land-merge.py`); each
has a flat `test-*.sh` in `work/scripts/`. Every script derives its root from its
own location (`ws=${X_WORKSPACE:-…}`), and trail writes go through
`lib-events.sh`, which is best-effort and off with `EVENTS_FILE=/dev/null`.

- **PURE: callable from the core as-is** (own root, events off, host via env):
  `pr-status.sh`, `full-ci-dispatch.sh`, `gh-cached.sh`, `land-merge.py`,
  `remote-check.sh` + `remote-check-host.sh` (1,394 lines, 1,631-line test) +
  `remote-check-supersede.sh`, `vm-test-linux*.sh`, `sandbox-slot.sh`,
  `sandbox-disk-gate.sh`, `remote-check-prune.sh`. Limits: they tar a local git
  worktree and send it over ssh, so they must run where the worktree lives;
  `sandbox-slot.sh` and `remote-check.sh` must share one root (client lock).
  Policy constants inside them (lane count, mutants line cap, `SLOT_MAX`,
  `REMOTE_CHECK_MAX_MIN`, disk-gate ramp) become arguments set by the core.
- **COUPLED: a thin wrapper through existing seams.**
  - `land.sh` (1,200 lines): the tier is passed in (`LAND_TIER`) and the hold
    state is a flag; it is called with the experiment's lander off.
  - `preflight.sh`: runs on the worker host, in the worker's own tree.
  - `sandbox-reap.sh`, `local-reap.sh`, `task-cleanup-*`, `red-develop.sh`: they
    read the board only to answer "is task X done or running"; they take a
    task→status list instead (their test variables `REAP_BOARD` and
    `LOCAL_REAP_BOARD` are that seam).
  - `usage.sh`: needs `~/.claude/usage.json` delivered from the runtime host.
    *Superseded 2026-12-20:* job hosts do not produce it; the usage probe a host
    daemon supervises does ([§1.14](../05-glossary.md#114-usage_state)).
- **POLICY: reimplement in the core.** `fill-to-cap.*` (1,557 lines), `launch.sh`
  (build cap parsed from standing-order prose), `find-dead.sh`,
  `fix-unattended.sh` (writes board rows), `lander.sh` (its own queue daemon),
  `health.sh` (3,596 lines; keep its probes, reimplement its verdicts).
- **Not applicable to a core with its own store:** `push-brief.sh`,
  `push-state.sh`, `sync-checkout.sh`. They exist only for the shared-checkout
  layout.

## Recommendation

Reimplement everything in the core's codebase (confirmed 2026-12-19). The experiment's scripts are reference material, and the coupling evidence above is the porting map: the PURE host-side scripts port first and most directly. Each script's `test-*.sh` cases and the incidents behind its refusals become the core's regression tests (§1.16: incidents become tests). No script is called at runtime.

## Consequences

Not drawn yet. Items that depend on this fork:

- The `action` half of the dispatch rule ([§1.13](../05-glossary.md#113-dispatch)).
- Mapping the orchestrator's LLM `do:` surface to core actions or job kinds
  ([known gap G10](../07-open-questions.md#known-gaps)).
- The landing flow ([§2 flow 6](../flows/README.md)) and the lander and action-layer blocks
  ([06-building-blocks.md](../06-building-blocks.md#action-layer)).
