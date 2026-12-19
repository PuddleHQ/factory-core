# factory-core

The deterministic core that replaces the dark-factory orchestrator: a single
opinionated harness for one workflow — tasks → agent jobs → PRs → decisions —
owned by a deterministic service and steered through a web UI. There is no
persistent LLM orchestrator session; the orchestrator is replaced by the core.

**Current phase: design.** No implementation yet. See `DESIGN.md` and `STATUS.md`.

## How to continue this work

This session is ephemeral; everything a new agent needs is in this folder.

1. Read `STATUS.md` — current phase, what is decided, what is open, and the next steps.
2. Read `DESIGN.md` — the design; §6 lists the open decisions.
3. Continue from the next steps in `STATUS.md`. Commit often. Keep every piece of
   information a new agent needs **in this folder, not in chat context**.

## Layout

- `DESIGN.md` — the design: principles, formal vocabulary, flows, state, action
  layer, dissolutions, open decisions, build order.
- `STATUS.md` — living state, decided/open items, session log.

## Where the evidence lives

- **puddle-workspace** (the experiment; still running — restarted 2026-12-16, v0.3.0 on 12-18; treat it as a live baseline):
  `\\wsl.localhost\DebianRecovered\home\Tijs\repos\puddle-workspace`.
  Key files: `docs/research/2026-11-orchestrator-application.md` (the old proposal
  this design supersedes), `work/README.md`, `work/decisions-log.md`,
  `work/board-archive.md`, `work/traps.md`, `work/memory/`.
- **PuddleDarkFactory** (research artifacts on the experiment):
  `\\wsl.localhost\DebianRecovered\home\Tijs\repos\PuddleDarkFactory`.
  Start at `06-turning-points.md`; the survival inventory is in
  `02-protocol/lessons-learned.md` §14.