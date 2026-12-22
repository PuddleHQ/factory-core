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

## Event store shape

*Added 2026-12-20 for the walking skeleton. **Judgment** (J85): a reversible
default, registered in [07-open-questions.md](../07-open-questions.md#judgment-register);
it extends J71.*

- **One append-only `events` table**: `seq` (a global, gap-free `bigint`
  sequence, the replay order), `type` (e.g. `task.created`), `version` (the
  type's schema version), `payload` (`jsonb`), `actor` (`core`,
  `daemon:<host>`, `user`, `driver`), `idempotency_key` (unique, nullable),
  `recorded_at` (the core's clock). Rows are never updated or deleted.
- **Projections** — tasks, jobs, attempts, reservations, hosts, briefs,
  landing records — are tables maintained **in the same transaction** as the
  events that change them, and can be dropped and **rebuilt from the events**
  at any time; a rebuild that differs from the maintained projection is a
  failed replay test ([02-constraints.md — Replayable core](../02-constraints.md#replayable-core)).
- **Versioning:** a changed event type gets a new `version`; an **upcaster**
  per step turns an older payload into the current shape when it is read, so
  the previous version stays readable (J45). Stored payloads are never
  rewritten.
- **Idempotency keys:** every CLI command and every daemon message carries
  one — a client-generated key for a command, `(host_id, boot_id, seq)` for a
  daemon message ([flow 5 §3.2](../flows/flow-05-jobs-and-runtimes.md#32-sequence-numbers-acks-and-the-spool)).
  A duplicate hits the unique index and returns the first result.
- Secrets are not events: they live encrypted in a separate table (confirmed
  2026-12-20, [06-building-blocks.md — State store](../06-building-blocks.md#state-store)).

## Consequences

Not drawn yet. Items that depend on this fork:

- `board.md` / `decisions.md` as generated views or the web UI
  ([03-context.md — What dissolves](../03-context.md#what-dissolves-and-why)).
- Briefs live in the core store (confirmed 2026-12-19, [§1.15](../05-glossary.md#115-brief)).
- Multi-writer git state must not recur ([known gap G11](../07-open-questions.md#known-gaps)).
- Boot reconciliation and state durability ([§2 flow 8](../flows/README.md)).
- **Tests and local development use embedded Postgres** (**judgment**, J104,
  2026-12-20): `postgresql_embedded` with bundled binaries, the same major
  version as the server, because Docker is not reachable on the work host
  (verified 2026-12-20). Production stays on the user's server (confirmed,
  G16); the embedded instance holds no state that matters
  ([04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification)).
