# Solution strategy

## Deterministic core + typed jobs

- The orchestrator fully goes away, replaced by a deterministic core in this
  repo, `factory-core` (decided 2026-12-13, `STATUS.md`).
- The LLM's role is short judgment jobs (worker, fixer, investigator,
  decision-drafter, steward, retro), not a persistent orchestrator session
  (decided 2026-12-13).
- Every scheduler output is an `action` the core executes itself or a `job`
  dispatched to a runtime with a typed result; the core never judges ([§1.13](05-glossary.md#113-dispatch)).
- Jobs run on any runtime behind a runtime interface ([§2 flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)).

## The key forks

*One at a time, each with effort and reversibility, following the user's decision
contract.*

| # | Decision | Status |
|---|---|---|
| [D-f1](decisions/D-f1-state-store.md) | State store | Decided 2026-12-19 — Postgres |
| [D-f2](decisions/D-f2-action-layer.md) | Action layer | Decided 2026-12-19 — reimplement everything |
| [D-rt](decisions/D-rt-agent-runtime.md) | Agent runtime abstraction: which runtimes first, remote auth/model/budget handling, runtime-neutral job spec ([flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)); per-runtime usage budgets vs the Anthropic-specific 5 h / 7 d windows of [§1.14](05-glossary.md#114-usage_state) | Partly decided 2026-12-19 — v1 includes `claude -p`; a local-model runtime on the Windows desktop is wanted, its shape pending the setup survey (G18); jobs via host agent daemons |
| [D-tier](decisions/D-tier-resolved.md) | Tier → concrete model mapping; four tiers fixed ([§1.10](05-glossary.md#110-model_tier)) | Resolved (2026-12-13) — mapping is user-managed runtime config that evolves over the factory's life; Fable is an Anthropic tier above Opus |
| [D-seat](decisions/D-seat.md) | The Team-seat question (U-1 in the old proposal) | Deferred — less binding if not pinned to claude/subscription |

Everything else that is open — the judgment register and the known gaps — is in
[07-open-questions.md](07-open-questions.md).

## Build order

*Implementation starts only after [§1](05-glossary.md) and [§2](flows/README.md) are fully drawn and reviewed. Stages,
each useful alone, with a measure:*

**Who builds it** (confirmed 2026-12-19, round 8): factory-core is built by the
user with interactive agent sessions in its own repo, outside the puddle
factory. The puddle factory keeps running unchanged until shadow mode (stage A)
proves the core. Later, a second core instance — the **factory-factory** — works
on this repo on a pinned released version, and new versions reach running
factories through a release gate with one-step rollback (confirmed, rounds 8c
and 8d; [06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).
When the factory-factory takes over from the user's sessions is open (G28).

- **A. State + vocabulary, in shadow mode** (confirmed 2026-12-19). Event log /
  projection / rendered state. The core reads the **live** workspace (board,
  trail, GitHub) — it is not frozen (restarted 12-16, v0.3.0 on 12-18) — and each
  tick computes what it would launch, merge and flag, **without acting**, diffed
  against what the orchestrator actually did. Cut over once the differences are
  explained. Measure: every diff explained; it survives a `kill -9` + reboot.
- **B. Scheduler + job runner + gates.** Dispatch jobs to a runtime; gates (STOP,
  usage pace + reserve, host tags + reservation, disk, file overlap, area cap). Dry-run, then live on a small queue. Measure:
  no idle with eligible work; no wrong stop.
- **C. Landing + cleanup.** Pre-check → merge → cleanup → archive; red fixers.
  Measure: zero hand PR actions for a week.
- **Release path (rounds 8c/8d).** Regression tests from the incidents, the
  release gate and one-step rollback ship with v1; the core is a pure function
  of recorded events from stage A onward, so a replay diff can be added later
  ([02-constraints.md](02-constraints.md#replayable-core)). Where in A–D this lands
  is not decided; the replayable-core constraint binds from A.
- **D. Judgment jobs + UI + retrospective.** Decision drafting, steering,
  approvals, the web surface, the daily retro. Measure: the user stops opening
  files and sessions.
