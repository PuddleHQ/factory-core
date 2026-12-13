# STATUS

**Current phase: design.** No code yet. Implementation starts only after
`DESIGN.md` §1 (formal vocabulary) and §2 (flows) are fully drawn out and reviewed.

## Decided

- **2026-12-13** — The orchestrator fully goes away, replaced by a deterministic
  core in a new repo, `factory-core`.
- **2026-12-13** — The LLM's role is short judgment jobs (worker, fixer,
  investigator, decision-drafter, steward, retro), not a persistent orchestrator
  session.
- **2026-12-13** — Principles agreed (`DESIGN.md` §0): opinionated within limits;
  standing orders as app knobs; deterministic where it matters; resilient
  including power loss; decisions gate work but the loop never stalls.
- **2026-12-13** — Flow 5 (jobs/agents) is **not pinned to claude**: hybrid
  remote/local agent runtimes are wanted; the job runner talks to a runtime
  interface.
- **2026-12-13** — Design-first: no implementation until §1 and §2 are drawn and
  reviewed.

## Open

- **Fork 1 (state store)** — `DESIGN.md` §3. Rec: SQLite live + JSONL snapshots.
- **Fork 2 (action layer)** — `DESIGN.md` §4. Rec: reuse the proven scripts as
  the action layer.
- **Agent runtime abstraction** — `DESIGN.md` §6 (D-rt): which runtimes first,
  remote auth/model/budget handling, runtime-neutral job spec.

## Next steps

1. Draft `DESIGN.md` §1 — expand the formal-vocabulary table into one definition
   each (values, legal transitions, detection rules, write owner).
2. Review §1 with the user.
3. Draw the flows (`DESIGN.md` §2) one at a time, reviewing each before the next.
4. Settle forks 1 and 2 in §3/§4 as the state and action flows are drawn.

## Session log

- **2026-12-13 — design kickoff.** The puddle-workspace dark-factory experiment
  (ended 2026-12-12/13) was distilled into the PuddleDarkFactory artifacts. The
  user's next-evolution plan was captured and the principles, flow list and
  formalization inventory aligned in chat. This session is ephemeral; all state
  relevant to continuing is in this folder.