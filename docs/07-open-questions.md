# Open questions

Everything open in the design, in one place: the judgment register, the open
forks and the known gaps, followed by the record of what was resolved. Flow 1 is
not final until the user has reviewed it together with the judgment register.

## Judgment register

Per the working agreement (2026-12-13, `STATUS.md`), every substantive decision is
labelled `verified` (evidence settles it), `confirmed` (the user decided it) or
`judgment` (an inference, not settled — a proposal, not a decision). The items
below are suspected judgments to classify; status `unclassified` until the audit
pass labels each one and the list goes to the user.

| # | Item | Where | Status |
|---|---|---|---|
| J1 | `parked` row-state survival (Q1 sub-question): does `parked` survive, or does a task needing a held decision go `blocked` + follow-up task? | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine) | `unclassified` |
| J2 | P0 membership (red-develop / red-PR fixers / auto-fixers) — the user confirmed the tier exists; the membership is ours | [§1.5](05-glossary.md#15-priority) | `unclassified` |
| J3 | The six surviving knobs — the user said orders "should all be absorbed"; the final six are our consolidation | [§1.6](05-glossary.md#16-knobs) | `unclassified` |
| J4 | Generator default set (esp. the follow-up-harvest addition), firing rule, P3 default — deferred to flow 11 | [§1.17](05-glossary.md#117-generator) | `unclassified` |
| J5 | Job-kind → tier map — already flagged provisional | [§1.10](05-glossary.md#110-model_tier) | `unclassified` |
| J6 | Milestone migration mechanism (planner proposes + user confirms) — the user only said "needs to be migrated" | [§1.18](05-glossary.md#118-milestone) | `unclassified` |
| J7 | Thresholds not in the user-confirmed defaults: STALE_BRIEF_H (3 h), IDLE_REASON_STALE_H (2 h), ANSWER_STALE_MIN (60) — verify against the evidence or mark judgment | [§1.1](05-glossary.md#11-taskstate), [§1.2](05-glossary.md#12-launch_queue), [§1.7](05-glossary.md#17-decisionhold) | `unclassified` |
| J8 | Dropping the `user` class under permanent hands-off | [§1.3](05-glossary.md#13-host_tags), [flow 1 refusal 20](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `unclassified` |
| J9 | Keeping red-develop-does-not-hold-builds | [§1.3](05-glossary.md#13-host_tags) | `unclassified` |
| J10 | Follow-up task priority (the priority of the original row) | [flow 1 creation table](flows/flow-01-task-lifecycle.md#1-creation) | `unclassified` |
| J11 | Fix-round counting by the core's own counter instead of brief headings | [flow 1 §4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `unclassified` |
| J12 | Flow 1: the UI view per state | [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow) | `unclassified` |
| J13 | Flow 1: several refusal rules | [flow 1 §8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `unclassified` |
| J14 | Flow 1: creation-ladder priority details | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `unclassified` |
| J15 | Reversibility's three-value scale (easy/moderate/fundamental) | [§1.8](05-glossary.md#18-reversibility) | `unclassified` |

## Open forks

| # | Decision | Status |
|---|---|---|
| [D-f1](decisions/D-f1-state-store.md) | State store | Open — rec (a) SQLite live + JSONL snapshots |
| [D-f2](decisions/D-f2-action-layer.md) | Action layer | Open — rec (a) reuse the proven scripts |
| [D-rt](decisions/D-rt-agent-runtime.md) | Agent runtime abstraction | Open — user wants hybrid remote/local, not pinned to claude |

Deferred: [D-seat](decisions/D-seat.md). Resolved: [D-tier](decisions/D-tier-resolved.md).

## Known gaps

Open items, recorded and not resolved here (`PuddleDarkFactory/07-validation-2026-12-19.md`):

Numbers G1–G12 are kept from the pre-split list; G4 and G8 and half of G5 were
resolved in round 3 ([below](#round-3-answers-2026-12-19)); G13–G15 are added from
the round-3 answers and `STATUS.md`.

- **G1.** **Reserve share size** for the user's interactive use and P0 fixers ([§1.14](05-glossary.md#114-usage_state)),
   and how the reserve relates to the `stop` line.
   Its form is settled — a fixed % per window knob (confirmed 2026-12-19, [§1.14](05-glossary.md#114-usage_state));
   its **value** is open.
- **G2.** **Per-runtime usage budgets.** The 5 h / 7 d windows are Anthropic-subscription
   specific; how other runtimes are paced is open ([D-rt](decisions/D-rt-agent-runtime.md)).
- **G3.** **Host reservation mechanics** — expiry, accounting, waiting, task-class
   definition, exclusivity via tags ([§1.3](05-glossary.md#13-host_tags); the user: "needs a good hard look").
- **G5.** **Class-scoped usage exemptions** (e.g. which classes may
   spend past the pacing line). The time-boxed STOP half of this gap is resolved:
   STOP forms are hard and scoped (confirmed 2026-12-19, [§1.6](05-glossary.md#16-knobs) `stop`).
- **G6.** **`light_ci` toggle** — the experiment's light-CI mode changed several gates at
   once (host load, red develop); whether it is one knob or several is open.
- **G7.** **Malformed typed-result handling** — what the core does with a job result that
   fails its schema.
- **G9.** **GitHub is the source of truth for merges.** The trail missed 16 % of merges
   overall and ~74 % after 12-16 (1,590 merged on develop vs 1,342 logged;
   validation §C); the core reconciles merges from GitHub, not from its own log.
- **G10.** **The orchestrator's LLM `do:` surface** (`core-loop.md` §6, now corrected:
    health-FAIL interpretation, row creation from README 4b sources, late-red rows,
    harvest/planner refill, folding decision answers, free-text steers, reconciling
    finished workers, STOP lifting, state commit/push, reapers, Dependabot
    backstop) — each item must map to a core `action` or a job kind ([§1.13](05-glossary.md#113-dispatch)).
- **G11.** **Multi-writer git state must not recur.** The experiment's "single writer"
    was not true at the git level: workers pushed briefs, the orchestrator pushed
    state, and plain push became always-rejected → `push-state.sh` (T-3596,
    12-17) (validation §A.9).
- **G12.** **Relaunch-cap follow-through** — the investigator's backoff schedule and the
    original row's end state after a task-caused escalation ([§1.1](05-glossary.md#11-taskstate)).
- **G13.** **Upstream autonomy** — whether filing upstream issues/PRs is
   autonomous is not yet settled. The upstream / dependency-fork tracking
   subsystem is confirmed (2026-12-19) but not designed
   ([06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking-not-designed)).
- **G14.** **Fixer-ladder escalation trigger** — what triggers the escalation to a
   redesign decision (e.g. investigator cycles without progress; Q4,
   [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
- **G15.** **Q3 historical check** — what happened to `blocked` rows in the
   experiment (dropped? steered? recreated?), from `board-archive.md`, before any
   "drop and recreate as universal recovery" proposal (`STATUS.md` pending work).

## Resolved history

### Glossary (§1) open questions

Resolved in review round 1 (2026-12-13): priority gains a P0 emergency tier
([§1.5](05-glossary.md#15-priority)); the standing-order knob set is dissolved into single-purpose knobs plus
default modes ([§1.6](05-glossary.md#16-knobs)); model tiers are mechanical/standard/complex/frontier
([§1.10](05-glossary.md#110-model_tier)); a runtime that cannot count turns is budgeted on tokens only ([§1.11](05-glossary.md#111-turn_budget));
the [§1.3](05-glossary.md#13-host_tags)/[§1.14](05-glossary.md#114-usage_state) defaults are confirmed, with a new requirement that the UI make
every knob's value and effect visible ([§1.6](05-glossary.md#16-knobs), [§2 flow 10](flows/README.md)).

Resolved in review round 2 (2026-12-13): generators are **config, not code** —
the exact config shape is settled when [§2 flow 11](flows/README.md) is drawn ([§1.17](05-glossary.md#117-generator)); milestones
are a **linear sequence** with optional cosmetic grouping and auto-proceed
conditions (`release` / `hard-stop` / `continue`), and tasks declaring no
milestone form the **immediate tier** that sorts first after P0, with a
migration rule at import ([§1.18](05-glossary.md#118-milestone), [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)); the tier → model mapping is
**user-managed runtime config** that evolves over the factory's life, and Fable
is an Anthropic model tier above Opus ([§1.10](05-glossary.md#110-model_tier)).

Details deliberately deferred to the flows: generator config shape (flow 11),
job-kind → tier map reconfirmation (flow 5), tier → model mapping as runtime
config (D-rt).

**Reopened 2026-12-19** after the validation pass ([glossary header](05-glossary.md)). Confirmed that
day: usage pace + reserve, `weekly_ignore` dropped, reset from the limit error
([§1.14](05-glossary.md#114-usage_state)); hands-off permanent ([§1.6](05-glossary.md#16-knobs)); host tags + reservation measured per task
class ([§1.3](05-glossary.md#13-host_tags)); relaunch-cap classification ([§1.1](05-glossary.md#11-taskstate)); generated/harvest rows must
target a milestone ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone)). Verified the same day against
the workspace code: [§1.3](05-glossary.md#13-host_tags) live limits, [§1.4](05-glossary.md#14-footprint) file overlap + area cap, [§1.6](05-glossary.md#16-knobs)
`release_go` autonomy boundary. **Open again in §1:** reservation mechanics
([§1.3](05-glossary.md#13-host_tags)), reserve size and per-runtime budgets ([§1.14](05-glossary.md#114-usage_state)), the fate of the original
row after a task-caused relaunch-cap escalation ([§1.1](05-glossary.md#11-taskstate)), and the judgments on
`parked` survival ([§1.1](05-glossary.md#11-taskstate)), the `user` class ([§1.3](05-glossary.md#13-host_tags)) and red-develop not holding
builds ([§1.3](05-glossary.md#13-host_tags)). See [known gaps](#known-gaps).

### Flow 1 questions — answered, and what stays open

Answered by the user 2026-12-13 (full wording in `STATUS.md`) and applied in
[flow 1](flows/flow-01-task-lifecycle.md) on 2026-12-19:

- **Q1 — into `parked`** (confirmed): a task whose finish needs a held decision
  results in a follow-up task carrying the context. Applied: [§1.1](05-glossary.md#11-taskstate), creation
  table, [§2 note](flows/flow-01-task-lifecycle.md#2-the-state-machine). **Open (judgment):** whether `parked` survives as a state.
- **Q2 — `stale-running` vs `waiting-on-pr`** (confirmed): PR linkage is a
  structured `prs` column; no string-scanning anywhere; a stale brief is an
  alert, never a relaunch ground. Applied: [§1.1](05-glossary.md#11-taskstate), [§1.15](05-glossary.md#115-brief), detection table,
  [refusals 22 and 24](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic). **Judgment (not applied):** fix-round counting by the
  core's own counter instead of brief headings ([§4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
- **Q3 — recovery from `blocked`** (confirmed): drop-only, except as superseded
  by the 2026-12-19 relaunch-cap answer (investigator classification). Applied:
  [§1.1](05-glossary.md#11-taskstate), state machine, UI. **Open:** the historical check of blocked-row
  outcomes in `board-archive.md` before any "drop and recreate as universal
  recovery" proposal (STATUS pending work).
- **Q4 — end of the fixer ladder** (confirmed): no hard stop; escalation is a
  redesign decision. Applied: [§4.3](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder). **Open:** what triggers the escalation.
- **Q5 — new P0 fixer under usage `stop`** (confirmed): created and queued,
  launched on reset. Applied: [§1.14](05-glossary.md#114-usage_state), [§4.6](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder).

Also open from 2026-12-19: the investigator's backoff schedule and the original
row's end state after a task-caused escalation ([§1.1](05-glossary.md#11-taskstate)); the priority of follow-up
tasks (judgment, creation table).

### Round 3 answers, 2026-12-19

Confirmed by the user; applied into the glossary at the split (2026-12-19):
reserve → [§1.14](05-glossary.md#114-usage_state) and [§1.6](05-glossary.md#16-knobs) `usage`; outward actions → [§1.6](05-glossary.md#16-knobs)
([allow-list](05-glossary.md#16-knobs)) and the
[user contract](01-introduction.md#user-contract); STOP forms → [§1.6](05-glossary.md#16-knobs) `stop`;
briefs → [§1.15](05-glossary.md#115-brief); upstream tracking →
[06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking-not-designed)
and gap G13.

- Gap 1: the reserve is a **fixed % per window** knob, usable only by P0 fixers
  and the user's own use; the value is still open.
- Gap 4: autonomous outward actions = tag + build releases up to the
  release-environment approval (incl. patch retries); repo settings on own repos;
  creating new repos; scaling **free** resources. Paid resources and every other
  outward action are decisions.
- Gap 5: STOP forms are **hard** and **scoped** (host tag, area or task class).
  Time-boxed wind-down is dropped — it was a desktop-host artefact.
- Gap 8: briefs live in the **core store**; workers write them through a core
  API; workers push only PR branches.
- New area (not designed): **upstream / dependency-fork tracking** as a
  first-class subsystem — forks of dependencies, upstream issues linked to local
  patches, monitoring upstream for updates. Autonomy of upstream filing is open.

The gaps these closed, as recorded before the split:

- **Gap 4** (as recorded): **Outward-action allow-list owned by the user**: which outward actions the
   factory may take on its own (merging to `main` is verified as allowed; the
   release-environment approval is the user's).
- **Gap 5** (as recorded): **Time-boxed STOP** — `after(duration)` as a STOP end, and a wind-down bounded
   by the maximum task duration (most experiment STOPs were "wind down N mins",
   validation §B); and **class-scoped usage exemptions** (e.g. which classes may
   spend past the pacing line).
- **Gap 8** (as recorded): **Briefs: core store vs git** — where briefs live; in the experiment, workers
   pushed briefs to git themselves (`push-brief.sh`).
