# factory-core — design

The design of the deterministic core that replaces the dark-factory orchestrator:
one opinionated harness for tasks → agent jobs → PRs → decisions, owned by a
deterministic service and steered through a web UI. Until 2026-12-19 this file
held the whole design; it is now split into per-topic docs under `docs/`
(Arc42-inspired, lean; decided 2026-12-13, see `STATUS.md`). This file is the
index.

**Status: build step 2 (the MWE) started 2026-12-22.** The
glossary was revised 2026-12-19. Flows 1, 5 and 6 (minimal) are drafted,
cross-checked and reviewed by the user (2026-12-20), which passed the
walking skeleton's code gate. The user signed off flows 2, 4, 8 and 11 on 2026-12-22,
which opened the gate of build step 2, the MWE. The code contract is
[ARCHITECTURE.md](ARCHITECTURE.md); D-f1, D-f2 and D-rt (for v1) are decided. Build order (confirmed 2026-12-19, round 11): walking skeleton →
cut-down MWE → self-hosting factory-factory builds the rest → one-time import
of puddle's open state → single puddle cutover, in Rust (shadow mode was dropped
in gap closing batch 5, 2026-12-19). Each step's code starts once the flows it
needs are drawn with the user (confirmed, round 12; was J53;
[docs/04-strategy.md](docs/04-strategy.md#build-order)). The known gaps G1–G37
were closed on 2026-12-19 ([docs/07-open-questions.md](docs/07-open-questions.md#known-gaps)).

| Doc | What it holds |
|---|---|
| [docs/01-introduction.md](docs/01-introduction.md) | Status and origin, goals, the seven principles, the user contract and autonomy boundary |
| [docs/02-constraints.md](docs/02-constraints.md) | Implementation language (Rust; SvelteKit UI), auth and terms (subscription, accepted risk), GitHub credentials (a user-owned GitHub App, per-job tokens), runtime-agnostic, resilience (fault-injection tests), replayable core (pure function of recorded events), separate builder and pinned versions, no hand-edits, knob discipline, no free code in config |
| [docs/03-context.md](docs/03-context.md) | System boundary (incl. the factory-factory instance), external systems, what dissolves (incl. the dissolved-artifacts table and the orchestrator's LLM surface mapped, G10) |
| [docs/04-strategy.md](docs/04-strategy.md) | Deterministic core + typed jobs, the key forks, build order (skeleton → MWE → self-hosting → import → cutover; stages A–D and shadow mode superseded), the skeleton specification (CLI, tick, restart order, limit hit, setup checklist), complexity and risks |
| [docs/05-glossary.md](docs/05-glossary.md) | Formal vocabulary 1.1–1.19 (1.19 `goal`, round 7; the outranking set in 1.2, rounds 7b–8d; the maintenance lane and no immediate tier, round 9), one definition per term |
| [docs/06-building-blocks.md](docs/06-building-blocks.md) | Scheduler, job runner, host agent daemon (gRPC protocol), action layer and core CLI, lander (GitHub merge queue) and CI policy, state store, watchdog, web UI, generators and planner, goals and exit checks, spec status (judged / verified built), the factory-factory and release path (the release gate defined once, probation rollback, feedback issues), upstream tracking (its own tab), the driver |
| [docs/flows/README.md](docs/flows/README.md) | The eleven flows and what each must cover |
| [docs/flows/flow-01-task-lifecycle.md](docs/flows/flow-01-task-lifecycle.md) | Flow 1, task lifecycle (draft, judgment audit applied; reviewed 2026-12-20) |
| [docs/flows/flow-02-decisions.md](docs/flows/flow-02-decisions.md) | Flow 2, decisions: the default gate, judging, holds, the two "Blocked on you" views (signed off 2026-12-22) |
| [docs/flows/flow-04-scheduling.md](docs/flows/flow-04-scheduling.md) | Flow 4, scheduling and fill, minimal (signed off 2026-12-22) |
| [docs/flows/flow-05-jobs-and-runtimes.md](docs/flows/flow-05-jobs-and-runtimes.md) | Flow 5, jobs and runtimes: dispatch, the daemon protocol, adapters, typed results, briefs, deaths, budgets (draft; reviewed 2026-12-20) |
| [docs/flows/flow-06-landing.md](docs/flows/flow-06-landing.md) | Flow 6, landing in minimal form: PR creation, the merge queue, reading GitHub, done, cleanup (draft; reviewed 2026-12-20) |
| [docs/flows/flow-08-recovery.md](docs/flows/flow-08-recovery.md) | Flow 8, recovery and resilience, minimal (signed off 2026-12-22) |
| [docs/flows/flow-11-generators-goals.md](docs/flows/flow-11-generators-goals.md) | Flow 11, generators, ingest, goals and milestones, minimal (signed off 2026-12-22) |
| [docs/decisions/](docs/decisions/) | ADRs: [D-f1](docs/decisions/D-f1-state-store.md), [D-f2](docs/decisions/D-f2-action-layer.md), [D-rt](docs/decisions/D-rt-agent-runtime.md), [D-seat](docs/decisions/D-seat.md), [D-tier (resolved)](docs/decisions/D-tier-resolved.md) |
| [docs/07-open-questions.md](docs/07-open-questions.md) | Judgment register, open forks, known gaps, resolved history |
| [docs/08-quality-gates.md](docs/08-quality-gates.md) | The quality gates that stand in for a human code review: each gate, why (from [the puddle research](docs/research-puddle-quality-gates.md)), where it runs, the required `gates` and `review` checks, the nightly jobs |
| [docs/direct-repair.md](docs/direct-repair.md) | The steps for a person when the core takes no commands (flow 8 §8) |
| [docs/skeleton-run-2026-12-20.md](docs/skeleton-run-2026-12-20.md) | The first live run of the walking skeleton: what ran, the measures with their verdicts, the defects found and fixed, open items |

## How to continue

- Start with `STATUS.md`: decided, open, and the resume plan ("Pending work").
- Every decision carries a label: `verified` (cite the evidence), `confirmed`
  (cite the user and date) or `judgment` (goes in the register in
  `docs/07-open-questions.md`, never presented as settled).
- A new flow goes in `docs/flows/flow-NN-<name>.md` and gets its row in
  `docs/flows/README.md` updated. A new fork gets an ADR in `docs/decisions/`.
- Cross-references are relative links to headings; glossary anchors are stable
  (for example `docs/05-glossary.md#114-usage_state`). Keep one definition per
  term, in one place.
