# D-f1 — State store

*Fork 1. Formerly `DESIGN.md` §3, "State and durability".*

## Status

**Decided 2026-12-19 (confirmed, user): Postgres.** Supersedes the earlier recommendation (a).

## Context

Where state lives, and how it survives power loss.

Resilience ([principle 4](../01-introduction.md#principles)) constrains all three: crash-consistent writes, fsync/WAL,
idempotent replay, boot reconciliation. To be settled by drawing the state and
recovery flows.

## Options

*History: the options as recorded on 2026-12-13, before the user chose Postgres.
Neither SQLite option is the design.* Effort and reversibility per option were
never recorded.

- **(a, then rec) SQLite live + JSONL snapshots.** SQLite as the live store (append-only
  events + task/decision state); periodic JSONL committed to git for history; the
  web UI is the only human surface. No markdown state.
- **(b) Event log in git as source of truth.** The old stage-2 design: event log in
  git is the truth, SQLite a rebuildable projection, `board.md`/`decisions.md`
  rendered with a do-not-edit header.
- **(c) Keep markdown state files.** Closest to the experiment, but keeps the
  error-prone surface a web UI would replace.

## Recommendation

Postgres (confirmed 2026-12-19). The core is the only writer. No state lives in git (judgment at round 5, following the multi-writer evidence; G11 closed 2026-12-19 by the confirmed one-writer rule: every git branch has one writer).

**Placement and durability** (confirmed 2026-12-19, gap closing batches 5 and 6, G16): Postgres runs on **the user's NAS or existing server**, and **the core VM stays stateless**. Durability rests on **that server's existing backups**. Verification item (confirmed 2026-12-19 (defaults review), J64): a snapshot of a running Postgres is crash-consistent only if it is atomic (ZFS or btrfs); otherwise a nightly `pg_dump` is needed; the walking skeleton's setup checks which applies. Both core instances (the puddle factory and the factory-factory) use **separate databases and roles** on that server (confirmed 2026-12-19 (defaults review), J64). While the server is down the core cannot tick; it resumes through boot reconciliation when the server returns ([02-constraints.md — Resilience](../02-constraints.md#resilience)). The event log is an append-only table; projections such as the board, the queue and the decisions views are rebuilt from it or kept up to date in the same transaction (**judgment**, J71).

## Consequences

Not drawn yet. Items that depend on this fork:

- `board.md` / `decisions.md` as generated views or the web UI
  ([03-context.md — What dissolves](../03-context.md#what-dissolves-and-why)).
- Briefs live in the core store (confirmed 2026-12-19, [§1.15](../05-glossary.md#115-brief)).
- Multi-writer git state must not recur ([known gap G11](../07-open-questions.md#known-gaps)).
- Boot reconciliation and state durability ([§2 flow 8](../flows/README.md)).
