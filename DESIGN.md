# factory-core — design

**Status: design phase. No implementation yet.** This document is the single
reference the build starts from. It is a living document; §6 lists what is open.
Implementation starts only after §1 (formal vocabulary) and §2 (flows) are fully
drawn out and reviewed.

Origin: the puddle-workspace dark-factory experiment (2026-08-18 → 2026-12-12),
distilled into the `PuddleDarkFactory` research artifacts. The orchestrator — a
long-lived LLM chat session that ran ticks, judged, spawned workers and carried
state — is replaced entirely by this deterministic core. See `STATUS.md` for what
is decided and open, and `README.md` for where the evidence lives.

## 0. Principles

1. **One opinionated harness, for exactly this workflow.** No platform surface, no
   speculative generality — but the axes that genuinely changed during the
   experiment (thresholds, prompts, model tiers, priorities, standing orders) are
   knobs; the structural axes (flows, state machines) are code, changed by PR,
   which the retrospective workflow proposes. Opinionated means no bells and
   whistles we do not need, not inflexible.
2. **Same objects, owned by a program.** Tasks, decisions, queue, PRs and standing
   orders stay. Every rule that was prose becomes a check with an owning action.
   Standing orders are knobs in the app: a fixed set of data the gates read every
   tick; changing one is an event, effective next tick.
3. **Deterministic where it matters.** Transitions, scheduling, gates, stops and
   routing are code with refusals and tests. A wrong stop becomes impossible
   because the gate table is code, and every stop names its binding constraint
   (the fill-to-cap pattern, generalized).
4. **The loop is resilient, not just session-independent.** It survives power loss
   and crashes: crash-consistent state, idempotent transitions, boot
   reconciliation, jobs in separate process groups, an external watchdog. Coming
   back from a dead machine needs no human step.
5. **Decisions gate work; the loop never stalls.** Blocking is a real property of
   the task graph — a design decision gates the UI, and that is correct. What must
   never happen is the *loop* stalling: the scheduler routes around blocked items
   and fills everything unblocked, and easily reversible decisions proceed on a
   default with correction later. "Never block" becomes "never stall."

**User contract (preserved).** One-by-one decisions with effort and reversibility;
a priority-sorted Open list; async wherever possible; IDs with names everywhere;
standing orders as data. A deterministic program changes *who* ticks, not *what
the user owes or receives*.

## 1. Objects and formal vocabulary

*First cut; to be expanded into one definition each — enumerated values, legal
transitions, detection rules, and who owns the write. Every flow in §2 references
these.*

| Loose thing | What it meant in the experiment | Formal target |
|---|---|---|
| Row status cells | Free text ('queued', 'next: launch', 'paused: usage') written by hand or board-set | Enumerated task states + legal transitions + detection rules; no free text |
| 'Next to launch' | An ordered list the orchestrator read and worked | An eligibility predicate + ordering rule the scheduler computes every tick |
| Resource classes | build / laptop / none, plus host lanes | Fixed slot classes and lane definitions with load bands and ramp rules |
| Overlap groups / blast radius | Rows tagged by area, inferred from task text | Group metadata on the row; the budget algorithm reads it, never infers it |
| Priority | P0/P1/P2 with loose tie-breaks | A total order: priority, then overlap, then age; tie-breaks defined |
| Standing orders 0–13 | Prose constraints quoted on the board | A fixed knob set in the app with machine semantics (STOP + end, usage thresholds, windows, never-lists) |
| Decision 'Held until T-N' | Text a human or agent read to know when it releases | A held state with a named trigger task; release is an event |
| 'Easily reversible' | A judgment call about whether to default or wait | A reversibility classification on the decision; reversible ⇒ default applies, work proceeds, correction later |
| waits_on / depends_on | Implied by prose ('blocked on D-x') | An explicit dependency graph; blocking is computed, not stated |
| Model tiers | 'Sonnet for this kind of task', by convention | A fixed job-kind → model mapping with rotation rules, in code |
| 75-turn nudge / checkpoint | A habit the worker followed | An engine-counted turn budget; planned death + fresh relaunch, enforced |
| 'Carried by' lines | A convention linking a decision to its rows | A required linkage field; a decision cannot be answered without it |
| ACTIONS run: vs do: | run = script, do = LLM judgment | run = deterministic action; do = job dispatch; the split is the core's dispatch rule |
| Usage stop / soft landing / judge | Prose thresholds the session interpreted | One usage state machine: samples, thresholds, backoff, reset — all code |
| Briefs | ~40-line durable worker state, loosely structured | A required brief schema the job runner renders and the worker updates |
| memory/, traps.md, handoffs, ## Now, receipts | LLM-session artifacts: rules, incidents, restart notes, present state, write logs | Dissolve: rules become checks/config; incidents become tests; restart notes become boot reconciliation; ## Now becomes a UI view; receipts become the event log |

## 2. Flows

*Each flow to be drawn end to end: states, guards, events, UI, and the refusals
that make it deterministic. Reviewed one at a time.*

| # | Flow | Must cover |
|---|---|---|
| 1 | Task lifecycle | Creation → archive: every state, legal transition, guard and detection rule (dead, checkpointed, red, conflict); the fixer round ladder; relaunch-not-resume |
| 2 | Decision | Draft → Held/Open → answered → carried → logged; what blocks what (waits_on); defaults for easily reversible decisions; one-by-one presentation |
| 3 | Standing orders | The fixed knob set in the app; each knob's machine semantics; gates read them every tick; change is an event, effective next tick |
| 4 | Scheduling and fill | Eligible set (unblocked ∧ deps done ∧ no open blocking decision), the gate table, capacity, dispatch N jobs, one binding constraint printed per refusal; never idle with eligible work |
| 5 | Job / agent | Dispatch a job to an **agent runtime through a runtime interface — not pinned to claude**; progress and budgets from the runtime's stream; typed result → transition; death → fresh relaunch; brief as the only durable state. **Hybrid remote/local runtimes wanted**; `claude -p` is the first validated local runtime |
| 6 | Landing | Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop fixer; merge-queue awareness; no force-push |
| 7 | Steering | Free text → steward job → typed proposals → user confirms → rows/decisions; every applied steer undoable |
| 8 | Recovery and resilience | Boot reconciliation after crash or power loss; state durability; job adoption; external watchdog restart + notify; no human step |
| 9 | Retrospective | Daily deterministic metrics → judgment job → findings → changes as PRs → apply → next retro checks the predicted effect |
| 10 | User surface | Blocked-on-you, one-by-one decisions, approvals, feed, Pause, standing-order knobs; everything rendered from state, never hand-edited |

### Note on flow 5 — agent runtimes

The core is not pinned to claude. The job runner talks to a **runtime interface**;
a runtime is an adapter that takes a runtime-neutral job spec (brief in, typed
result out) and runs it. Runtimes in scope: local `claude -p` (validated on the
Team seat), and **hybrid remote/local** execution the user is actively interested
in. Which remote runtimes, their auth, model and budget handling, and how budgets
are counted uniformly across runtimes are open (§6, D-rt). The artifacts'
"agent-adapter layer" (lessons-learned §14.2) is this: brief-as-durable-state,
relaunch-not-resume, model tiers and turn budgets live in the adapter, not the
core's policy.

## 3. State and durability *(fork 1 — open)*

Where state lives, and how it survives power loss. Options:

- **(a, rec) SQLite live + JSONL snapshots.** SQLite as the live store (append-only
  events + task/decision state); periodic JSONL committed to git for history; the
  web UI is the only human surface. No markdown state.
- **(b) Event log in git as source of truth.** The old stage-2 design: event log in
  git is the truth, SQLite a rebuildable projection, `board.md`/`decisions.md`
  rendered with a do-not-edit header.
- **(c) Keep markdown state files.** Closest to the experiment, but keeps the
  error-prone surface a web UI would replace.

Resilience (principle 4) constrains all three: crash-consistent writes, fsync/WAL,
idempotent replay, boot reconciliation. To be settled by drawing the state and
recovery flows.

## 4. The action layer *(fork 2 — open)*

How the core performs real-world actions (PRs, landings, CI, host). Options:

- **(a, rec) Reuse the proven scripts as the action layer.** The core owns state,
  scheduling, gates and UI; deterministic scripts (`land.sh`, lander, reapers,
  `usage.sh`, checks) are called as subprocess actions and absorbed one by one
  later. Cheapest to a working loop; keeps the encoded lessons.
- **(b) Clean reimplementation in the core.** One language, one codebase; scripts
  retired as each duty is reimplemented and tested. Cleaner, but every refusal and
  cap must be re-earned.
- **(c) Freeze scripts, call only, never absorb.** Fastest, but two codebases and
  lessons split across them.

To be settled by drawing the landing and action flows.

## 5. What dissolves, and why

These were artifacts of an LLM orchestrator session; the core replaces them:

- `memory/` and `traps.md` → rules become checks, config and tests.
- `handoffs/` → the event log and boot reconciliation replace restart notes.
- `## Now` → a rendered UI view.
- Receipts and the `work` single-writer command family → the core owns all writes;
  the event log is the audit trail.
- `board.md` / `decisions.md` as hand-edited state → generated views or the web UI
  (pending fork 1).

## 6. Open decisions

*One at a time, each with effort and reversibility, following the user's decision
contract.*

| # | Decision | Status |
|---|---|---|
| D-f1 | State store (§3) | Open — rec (a) |
| D-f2 | Action layer (§4) | Open — rec (a) |
| D-rt | Agent runtime abstraction: which runtimes first, remote auth/model/budget handling, runtime-neutral job spec (§2 note) | Open — user wants hybrid remote/local, not pinned to claude |
| D-seat | The Team-seat question (U-1 in the old proposal) | Deferred — less binding if not pinned to claude/subscription |

## 7. Build order

*Implementation starts only after §1 and §2 are fully drawn and reviewed. Stages,
each useful alone, with a measure:*

- **A. State + vocabulary.** Event log / projection / rendered state + import of
  the frozen workspace state. Read-only core. Measure: it renders the frozen state
  correctly and survives a `kill -9` + reboot.
- **B. Scheduler + job runner + gates.** Dispatch jobs to a runtime; gates (STOP,
  usage, load, disk, blast radius). Dry-run, then live on a small queue. Measure:
  no idle with eligible work; no wrong stop.
- **C. Landing + cleanup.** Pre-check → merge → cleanup → archive; red fixers.
  Measure: zero hand PR actions for a week.
- **D. Judgment jobs + UI + retrospective.** Decision drafting, steering,
  approvals, the web surface, the daily retro. Measure: the user stops opening
  files and sessions.