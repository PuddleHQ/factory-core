# factory-core

The deterministic core that replaces the dark-factory orchestrator: a single
opinionated harness for one workflow — tasks → agent jobs → PRs → decisions —
owned by a deterministic service and steered through a web UI. There is no
persistent LLM orchestrator session; the orchestrator is replaced by the core.

**Current phase: build step 2, the cut-down MWE.** The walking skeleton is built and ran live.
See `STATUS.md` and `DESIGN.md`.

## How to continue this work

This session is ephemeral; everything a new agent needs is in this folder.

1. Read `STATUS.md` — current phase, what is decided, what is open, and the next steps.
2. Read `DESIGN.md` — the index of the design docs under `docs/`. Start with
   `docs/01-introduction.md` and `docs/05-glossary.md`; everything open is in
   `docs/07-open-questions.md`.
3. Continue from the next steps in `STATUS.md`. Commit often. Keep every piece of
   information a new agent needs **in this folder, not in chat context**.

## Layout

- `DESIGN.md` — index of the design docs.
- `docs/01-introduction.md` — principles, user contract, goals.
- `docs/02-constraints.md` — Rust, auth and terms, GitHub credentials, runtime-agnostic, resilience, replayable core, separate builder, no hand-edits, knob discipline.
- `docs/03-context.md` — system boundary, external systems, what dissolves, the orchestrator's LLM surface mapped (G10).
- `docs/04-strategy.md` — deterministic core + typed jobs, the key forks, build order (walking skeleton first; import and single cutover last).
- `docs/05-glossary.md` — formal vocabulary, one definition per term.
- `docs/06-building-blocks.md` — scheduler, job runner, lander, state store, UI, generators, goals, factory-factory and release path.
- `docs/flows/` — `README.md` (flow index) and one file per drawn flow.
- `docs/decisions/` — ADRs: D-f1, D-f2, D-rt, D-seat, D-tier (resolved).
- `docs/07-open-questions.md` — judgment register, open forks, known gaps, resolved history.
- `STATUS.md` — the handoff file: where the work stands, open questions, the build plan, what the user decided.

## Where the evidence lives

- **puddle-workspace** (the experiment; restarted 2026-12-16, v0.3.0 on 12-18; per the user on 2026-12-19 not running at present apart from a one-off security review; its open state is imported once before the single cutover and its history stays a read-only archive — G32, shadow mode dropped):
  `\\wsl.localhost\DebianRecovered\home\Tijs\repos\puddle-workspace`.
  Key files: `docs/research/2026-11-orchestrator-application.md` (the old proposal
  this design supersedes), `work/README.md`, `work/decisions-log.md`,
  `work/board-archive.md`, `work/traps.md`, `work/memory/`.
- **PuddleDarkFactory** (research artifacts on the experiment):
  `\\wsl.localhost\DebianRecovered\home\Tijs\repos\PuddleDarkFactory`.
  Start at `06-turning-points.md`; the survival inventory is in
  `02-protocol/lessons-learned.md` §14.