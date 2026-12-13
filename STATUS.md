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
  deterministic where it matters; resilient including power loss; decisions gate
  work but the loop never stalls.
- **2026-12-13** — §1 review outcomes (user): priority gains a **P0 emergency
  tier** (§1.5); "standing orders" is **dissolved** into single-purpose knobs plus
  two default modes — **hands-off** and **fill-to-cap** — with the new principle
  that every knob has exactly one purpose (§1.6, §0.7); **generators** (§1.17) and
  **milestones** (§1.18) are first-class: as long as nothing blocks the run, the
  factory never stops, and an empty queue produces work instead of idling; model
  tiers are **mechanical / standard / complex / frontier** (top is Fable, not
  Opus) (§1.10); a runtime that cannot count turns is budgeted on tokens only
  (§1.11); §1.3/§1.14 defaults confirmed, with a requirement that the UI make
  every knob's value and its effect on state visible (§1.6).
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
- **§1 open questions** — three items remain at the end of `DESIGN.md` §1
  (generator mechanics and firing rule; milestone structure incl. confirming the
  milestone-first order; tier → concrete model mapping, incl. what "Fable" is —
  also tracked as D-tier in §6). The other two are resolved in the review above.
  Not blocking.

## Next steps

1. Review the revised §1 with the user: close the three open questions (generators,
   milestones, tier mapping) and mark §1 final.
2. Then draw the flows (`DESIGN.md` §2) one at a time, reviewing each before the
   next — note flow 11 (generators and milestones) was added after the review.
3. Settle forks 1 and 2 in §3/§4 as the state and action flows are drawn.

## Session log

- **2026-12-13 — design kickoff.** The puddle-workspace dark-factory experiment
  (ended 2026-12-12/13) was distilled into the PuddleDarkFactory artifacts. The
  user's next-evolution plan was captured and the principles, flow list and
  formalization inventory aligned in chat. This session is ephemeral; all state
  relevant to continuing is in this folder.
- **2026-12-13 — §1 drafted.** `DESIGN.md` §1 expanded from the summary table
  into one full definition per term (§1.1–§1.16): enumerated values, legal
  transitions, detection rules with named knobs (LIVE_STAMP_H, BRIEF_COMMIT_MIN,
  STALE_BRIEF_H, RELAUNCH_MAX, TURN_BUDGET/CEILING, RADIUS_BUDGET, usage 90/70,
  load bands, disk floors, …) and a write owner for each. Grounded in
  lessons-learned §14, core-loop.md, traps.md, work/README.md and the frozen
  board/decisions-log. Five open questions recorded at the end of §1 and above.
  §1 is a draft awaiting user review, not final.
- **2026-12-13 — §1 review applied.** The user answered the five open questions,
  with a significant redesign in the answer to the knob set: standing orders
  dissolved into single-purpose knobs + default modes (hands-off, fill-to-cap),
  generators and milestones introduced, P0 tier added, four model tiers, tokens-only
  turn-budget fallback, defaults confirmed with a UI-visibility requirement.
  `DESIGN.md` updated accordingly: §0 principles 1/2/6/7, §1.2 ordering and fill
  mandate, §1.3 knob reference, §1.5 P0 + total order, §1.6 rewritten (`knobs`),
  §1.10 four tiers, §1.11 fallback, new §1.17/§1.18, §1 open questions rewritten,
  §2 flows table (3, 4, 10 updated; flow 11 added), §6 D-tier added. §1.17/§1.18
  are new drafts; §1 still awaiting final review.