# D-f1 — State store

*Fork 1. Formerly `DESIGN.md` §3, "State and durability".*

## Status

Open — rec (a).

## Context

Where state lives, and how it survives power loss.

Resilience ([principle 4](../01-introduction.md#principles)) constrains all three: crash-consistent writes, fsync/WAL,
idempotent replay, boot reconciliation. To be settled by drawing the state and
recovery flows.

## Options

Effort and reversibility per option: not yet recorded.

- **(a, rec) SQLite live + JSONL snapshots.** SQLite as the live store (append-only
  events + task/decision state); periodic JSONL committed to git for history; the
  web UI is the only human surface. No markdown state.
- **(b) Event log in git as source of truth.** The old stage-2 design: event log in
  git is the truth, SQLite a rebuildable projection, `board.md`/`decisions.md`
  rendered with a do-not-edit header.
- **(c) Keep markdown state files.** Closest to the experiment, but keeps the
  error-prone surface a web UI would replace.

## Recommendation

(a) SQLite live + JSONL snapshots.

## Consequences

Not drawn yet. Items that depend on this fork:

- `board.md` / `decisions.md` as generated views or the web UI
  ([03-context.md — What dissolves](../03-context.md#what-dissolves-and-why)).
- Briefs live in the core store (confirmed 2026-12-19, [§1.15](../05-glossary.md#115-brief)).
- Multi-writer git state must not recur ([known gap G11](../07-open-questions.md#known-gaps)).
- Boot reconciliation and state durability ([§2 flow 8](../flows/README.md)).
