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
- **2026-12-13** — §1 review round 2 (user): generators are **config, not code**
  (the config shape is settled when §2 flow 11 is drawn); milestones are a
  **linear sequence** with optional cosmetic grouping and auto-proceed conditions
  (`release` / `hard-stop` / `continue`), tasks declaring no milestone form the
  **immediate tier** sorting first after P0, with a migration rule at import;
  tier → model mapping is **user-managed runtime config** that can evolve (Fable
  is an Anthropic model tier above Opus). **§1 is final** — no open questions
  remain.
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
- **Flow 1 open questions** (Q1–Q5 at the end of `DESIGN.md` §2 flow 1): the way
  into `parked`; `stale-running` vs `waiting-on-pr` precedence; recovery from
  `blocked` (drop-only vs user-ordered relaunch); the end of the fixer ladder
  (hard stop after a second failed investigator cycle?); new fixer rows under
  usage `stop`. Each carries a proposal in the flow; none blocks the rest.

Nothing else: all §1 open questions are resolved; §1 is final.

## Next steps

1. Review flow 1 (task lifecycle — drafted in `DESIGN.md` §2) with the user,
   including its five open questions; then draw flow 2 (decision). Flow 11
   (generators and milestones) settles the generator config shape and the
   milestone auto-proceed mechanics.
2. Settle forks 1 and 2 in §3/§4 as the state and action flows are drawn.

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
- **2026-12-13 — §1 review round 2 applied; §1 final.** The user closed the last
  three open questions: generators become config (shape deferred to flow 11);
  milestones become a linear sequence with an immediate tier (un-milestoned tasks
  sort first after P0), cosmetic grouping, auto-proceed conditions and an import
  migration rule (order reconciled in §1.2/§1.5/§1.18); tier → model mapping is
  user-managed runtime config, Fable recorded as an Anthropic tier above Opus
  (§1.10; D-tier resolved in §6). §1 marked final; no open questions remain.
  Next: draw the §2 flows, starting with flow 1.
- **2026-12-13 — Flow 1 (task lifecycle) drafted.** `DESIGN.md` §2 now carries
  `### Flow 1 — Task lifecycle (draft)` after the flows table and the flow-5 note;
  the flow-1 row of the table is marked drafted. It covers, end to end: creation
  (row sources and their priorities, what a row must carry per §1.3/§1.4/§1.5/
  §1.9/§1.12/§1.18, creation refusals); the §1.1 state machine with the trigger/
  guard/checks per transition and the proposer split (job typed results propose,
  core initiates everything else); detection rules with predicates and knobs
  (`dead` five-evidence liveness test, `stale-running`, `waiting-on-pr`,
  `checkpointed` planned death, `red` PR/develop/late, `conflict`); the fixer
  round ladder (fresh fixer per round, distinct-heading counting, 3 rounds →
  investigator and not the user, re-arm/re-land limits, done gates, capacity
  exemptions); relaunch-not-resume (fresh from the brief, RELAUNCH_MAX 2 then
  blocked, planned deaths not counted, resume has no code path); archive (event
  log kept, build output cleaned the same tick); the UI view per state; and 20
  refusal rules generalizing the fill-to-cap binding-constraint pattern. Grounded
  in lessons-learned §5/§10.2/§14, core-loop.md, traps.md, work/README.md and the
  frozen board-archive/decisions-log (T-757/T-860, T-499/T-506/T-507, T-2870,
  T-2072, T-3029, T-1021). Five open questions recorded at the end of the flow
  and above (Q1–Q5). Flow 1 is a draft awaiting user review — not final.