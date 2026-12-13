# STATUS

**Current phase: design.** No code yet. Implementation starts only after
`DESIGN.md` §1 (formal vocabulary) and §2 (flows) are fully drawn out and reviewed.
§1 is final. Flow 1 is drafted and its review answers are captured below but
**not yet applied** — see "Pending work".

## Working agreement (2026-12-13, after user feedback)

The user flagged that design proposals kept needing their steer ("having to steer
nearly every question does not give me a lot of confidence for the things you
decided you were sure about"). Rules adopted as a result:

- **Three labels for every decision.** `verified` (the evidence settles it — cite
  the trap / T-id / lessons section), `confirmed` (the user decided it — cite the
  card/date), `judgment` (my inference, not settled by evidence or by the user —
  flagged inline, collected in a register, brought to the user in batches; never
  presented as settled). A judgment is a proposal, not a decision.
- **Verify before asking.** Questions the evidence can settle (like what `parked`
  meant in the experiment), verify against the artifacts; don't ask.
- **One huge doc is not the way** (user): the design must split into per-topic
  docs so each can carry proper detail. Arc42 is the inspiration for the formal
  pass later ("Arc42 could be an inspiration when we formalise the design later").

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
- **2026-12-13** — Flow 1 review answers (Q1–Q5). Full detail with the user's
  words in "Pending work" below; summary: `parked` arises when finishing needs a
  held decision, and the design should create a **follow-up task carrying the
  context** instead; **PR linkage must be a structured column, never string-scanned
  prose**; recovery from `blocked` stays **drop-only** (drop-and-recreate as
  universal recovery is a proposal needing design + historical verification);
  **no hard stop at the end of the fixer ladder** — escalation is a decision
  (redesign step), never a hard stop; a brand-new P0 fixer under usage `stop` is
  **created and queued, launched on window reset** (confirmed).
- **2026-12-13** — **Split the design docs now** (user chose "Split now"), before
  flow 2 is drawn. Agreed structure (Arc42-inspired, lean; formal Arc42 pass at
  formalisation):

  ```
  docs/
    01-introduction.md      principles (§0), user contract, goals
    02-constraints.md       runtime-agnostic, resilience, no hand-edits, knob discipline
    03-context.md           system boundary, external systems, what dissolves (§5)
    04-strategy.md          deterministic core + typed jobs; the key forks; build order
    05-glossary.md          §1 vocabulary, one definition per term
    06-building-blocks.md   scheduler, job runner, lander, state store, UI, generators
    flows/                  one file per flow: flow-01-task-lifecycle.md ... flow-11-...
    decisions/              ADRs: D-f1, D-f2, D-rt, D-seat (+ resolved D-tier)
    07-open-questions.md    the judgment register + open forks
  ```

  `DESIGN.md` becomes the index. README's "how to continue" must be updated to
  match.
- **2026-12-13** — **Judgment audit folded into the split** (user chose "Fold
  into the split"): label every substantive decision in §1 and flow 1 as
  verified / confirmed / judgment; the register lives in `docs/07-open-questions.md`;
  the judgment list goes to the user for review; nothing stays silently decided;
  flow 1 is not marked final until the user has reviewed it.

## Open

- **Fork 1 (state store)** — `DESIGN.md` §3 (moves to `docs/decisions/`). Rec:
  SQLite live + JSONL snapshots.
- **Fork 2 (action layer)** — `DESIGN.md` §4 (moves to `docs/decisions/`). Rec:
  reuse the proven scripts as the action layer.
- **Agent runtime abstraction** — D-rt (moves to `docs/decisions/`): which
  runtimes first, remote auth/model/budget handling, runtime-neutral job spec.
- **Flow 1 is not final**: review answers are captured below but not yet applied;
  the judgment audit is not yet done; flow 1 awaits the user's review of the
  revised doc + the judgment list.
- **Q3 verification pending**: what happened to `blocked` rows in the experiment
  (dropped? steered? recreated?) — grep `puddle-workspace\work\board-archive.md`
  before settling "drop + recreate as universal recovery".
- **`parked` survival** (sub-question of Q1): does the `parked` row state survive
  at all, or does a task needing a held decision just go `blocked` + follow-up
  task? Judgment — goes in the audit register, not decided silently.

Nothing else: all §1 open questions are resolved; §1 is final.

## Pending work (the resume plan, in order)

1. **Split `DESIGN.md` into the `docs/` tree above.** Content mapping: §0 →
   `01-introduction.md` (plus goals/user contract); §1 → `05-glossary.md` (keep
   §1.16 dissolved-artifacts table or move to `03-context.md` with §5 — pick one,
   don't duplicate); §2 flows table + flow-5 note → `docs/flows/README.md` (index)
   + the flow-5 note into `04-strategy.md` or `decisions/D-rt`; §3/§4/§6 →
   `docs/decisions/` ADR files (D-f1, D-f2, D-rt, D-seat, D-tier-resolved); §7
   build order → `04-strategy.md`; §5 → `03-context.md`; §1 open-questions
   section (all resolved) → `07-open-questions.md` as resolved history.
   `02-constraints.md` and `06-building-blocks.md` are new short docs derived
   from existing content — no invention. `DESIGN.md` becomes a ~40-line index.
   Update `README.md` "how to continue".
2. **Fold the judgment audit into the split**: label every substantive decision
   in §1 + flow 1 (verified/confirmed/judgment). Register in
   `docs/07-open-questions.md`. Seeds of suspected judgments to classify:
   - `parked` row-state survival (Q1 sub-question, above);
   - P0 membership (red-develop / red-PR fixers / auto-fixers) — user confirmed
     the tier exists, the membership is ours;
   - the six surviving knobs in §1.6 — user said orders "should all be absorbed";
     the final six are our consolidation;
   - generator default set (esp. the follow-up-harvest addition), firing rule,
     P3 default — deferred to flow 11 anyway;
   - job-kind → tier map (§1.10) — already flagged provisional;
   - milestone migration mechanism (planner proposes + user confirms) — our
     mechanism, user only said "needs to be migrated";
   - thresholds NOT in the user-confirmed defaults list (round 1 confirmed only:
     CAP 100, RADIUS_BUDGET 12, desktop 75 %, disk 25/60 GB, usage 90/70):
     STALE_BRIEF_H (3 h), IDLE_REASON_STALE_H (2 h), UNKNOWN_RADIUS (3),
     ANSWER_STALE_MIN (60), sandbox LOAD_BAND (70–85), SCRATCH_CAP_GB (150),
     BATCH (6), OPEN_PR_BACKPRESSURE (25), BURN_HALF (85) — verify each against
     the evidence or mark judgment;
   - flow 1: the UI view per state, several refusal rules, creation-ladder
     priority details;
   - reversibility's three-value scale (easy/moderate/fundamental).
3. **Apply the Q1–Q5 answers** (detail below) to the flow-1 doc after the split
   (`docs/flows/flow-01-task-lifecycle.md`). Q2 also rewords §1.1's detection
   bullets (glossary): `waiting-on-pr` reads the row's structured `prs` field; a
   stale brief is an alert, never a relaunch ground; no string-scanning anywhere.
4. **Q3 historical verification**: grep `board-archive.md` for blocked-row
   outcomes before settling the drop-and-recreate proposal.
5. **Bring the judgment list + revised flow 1 to the user** for review; do NOT
   mark flow 1 final until they have reviewed it. Then draw flow 2 (decision).

### Q1–Q5 answers in full (user, via UI cards, 2026-12-13)

- **Q1 — the way into `parked`**: "Other entry — note it." User's note: "I think
  the current flow is that a task is parked when it needs a decision to be made
  to finish, but that decision is on hold. Could be mistaken. In any case that
  really should just result in a new task being created to follow up on this,
  while making sure contextual information is passed on."
  - **Verified (done 2026-12-13)**: the user's memory is right. A row parked when
    finishing needed a decision/user input: board-archive (~line 4479) — a worker
    "parks that piece and raises a question for the user"; `decisions.md` carries
    its own `## Parked` section (T-309 health check) with the D-45 upstream-draft
    pattern, D-68 (macOS), D-93; rows park pending decisions ("parked with T-157
    (D-68)", "Defender diagnosis stays parked until a block happens again",
    T-3468 "park it with a reason"). Don't redo this grep.
  - **Direction (confirmed)**: task needs a held decision → create a follow-up
    task carrying the context. Whether `parked` survives as a row state is the
    open judgment above.
- **Q2 — `stale-running` vs `waiting-on-pr`**: "Adjust — note it." User's note:
  "Citing as a whole is a problematic concept, remember we're making a
  deterministic core, a linked PR should just be a column we can check on. We do
  not want to be string scanning free text fields."
  - **Principle (confirmed)**: PR linkage is a structured column the core reads;
    string-scanning free-text fields does not exist in the core. Applies to §1.1
    detection wording and flow 1's detection section.
- **Q3 — recovery from `blocked`**: "Keep drop-only." User's note: "This very
  much depends on what blocked a task in the first place, it could either end up
  as a dependency on a decision intermediately or be something else entirely.
  This needs historic research too, a user steer in the envisioned app takes very
  few forms, a free text input (call it 'feedback'?) and a decision being made (I
  could be missing some, but the gist is that its a lot less freeform). Theres no
  terminal chatting." Plus: "In either case, dropping and creating a new task as
  with Q2 might be good in all cases (but need verification in terms of design
  and historically)."
  - **Confirmed**: drop-only (no `blocked → queued` transition).
  - **Confirmed constraint**: user steering takes few forms — a free-text input
    (tentatively called "feedback") and answering decisions; no terminal chatting;
    much less freeform. Affects flow 7 (steering) and flow 10 (user surface).
  - **Proposal needing verification**: drop + recreate-with-context as universal
    recovery (see Q3 verification in the resume plan).
- **Q4 — the end of the fixer ladder**: "Keep cycling until I steer." User's
  note: "There is no hard stop, except for a decision. If the agent cant figure
  something out it needs to be escalated out of implementing to a redesign step...
  never a hard stop. Ofcourse if a decision needs to be made that is somewhat of
  a hard stop too, but that is ofcourse fine."
  - **Confirmed**: no hard stop; the ladder cycles; escalation out of
    implementation to a redesign step is a decision (a soft stop — the loop routes
    around it, principle 5).
- **Q5 — new P0 fixer rows under usage `stop`**: **confirmed** as proposed —
  created and queued, launched on window reset; ticks meanwhile only reconcile,
  merge and close.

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
- **2026-12-13 — Flow 1 review answered; session wound down.** The user answered
  Q1–Q5 (full detail above) and gave two structural directives: (1) a confidence
  critique — steering nearly every question undermines trust in silently-decided
  items, so the three-label working agreement was adopted; (2) one big doc is not
  the way — split into per-topic docs now, Arc42 as inspiration at formalisation.
  The user chose "Split now" and "Fold the audit into the split". The `parked`
  history was verified (user's memory confirmed). No document changes were made
  after `f35fde6` — the split, the audit and the Q1–Q5 application are all still
  pending; the resume plan is "Pending work" above. Last commit: `f35fde6`.