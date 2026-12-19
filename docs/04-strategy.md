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
| [D-rt](decisions/D-rt-agent-runtime.md) | Agent runtime abstraction: which runtimes first, remote auth/model/budget handling, runtime-neutral job spec ([flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)); per-runtime usage budgets vs the Anthropic-specific 5 h / 7 d windows of [§1.14](05-glossary.md#114-usage_state) | Decided for v1, 2026-12-19 — `claude -p` and local Qwen via OpenCode on the Windows desktop; jobs via host agent daemons over a gRPC stream; one usage pool per runtime; result repair with one bounded resume (gap closing: G2, G7, G12, G17, G18) |
| [D-tier](decisions/D-tier-resolved.md) | Tier → concrete model mapping; four tiers fixed ([§1.10](05-glossary.md#110-model_tier)) | Resolved (2026-12-13) — mapping is user-managed runtime config that evolves over the factory's life; Fable is an Anthropic tier above Opus |
| [D-seat](decisions/D-seat.md) | The Team-seat question (U-1 in the old proposal) | Subscription kept, accepted risk (confirmed 2026-12-19, round 10) |

Everything else that is open — the judgment register and the known gaps — is in
[07-open-questions.md](07-open-questions.md).

## Build order

*Confirmed 2026-12-19 (round 11, user via cards): "MWE first, shadow last";
step 4 revised in gap closing batch 5 (shadow mode dropped, G32). Each
step ends in a state that can be checked. Labels as elsewhere: `confirmed`
(the user decided), `verified` (evidence), `judgment` (a proposal, registered in
[07-open-questions.md](07-open-questions.md#judgment-register)).*

**Implementation language: Rust** (confirmed 2026-12-19, round 11;
[02-constraints.md](02-constraints.md#implementation-language)).

**Who builds it** (confirmed 2026-12-19, rounds 8, 9 and 11): the user builds
steps 1 and 2 with interactive agent sessions in this repo, outside the puddle
factory. From step 3 the **factory-factory** — a second core instance on a
pinned released version — builds the rest
([06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).
The puddle factory is not touched until steps 4 and 5.

### Steps

1. **Walking skeleton** — the first milestone (confirmed 2026-12-19, round 11).
   One hand-inserted task goes host daemon → `claude -p` with a typed result →
   PR → green CI → merge. The task is inserted with the core CLI, `core task add
   …`, a command the core records as an event; the core mints a short-lived
   GitHub App installation token for the job's push, opens the PR from the
   daemon's branch report, and lands it through the GitHub merge queue with
   auto-merge (confirmed 2026-12-19, walking-skeleton design points;
   [02-constraints.md — GitHub credentials](02-constraints.md#github-credentials)). Its measures:
   - every input is recorded as an event
     ([02-constraints.md — Replayable core](02-constraints.md#replayable-core));
   - a `kill -9` mid-job causes no duplicate dispatch and no duplicate merge;
   - replay of the recorded events reproduces the state;
   - one deliberate usage-limit hit captures the real error shape (G33).

   Needs: the event store ([D-f1](decisions/D-f1-state-store.md); the skeleton
   setup checks the Postgres server's backups, J64), flow 5 (job / agent), flow
   6 (landing) in a minimal form, and the host agent daemon protocol (decided
   2026-12-19, G17:
   [06-building-blocks.md](06-building-blocks.md#host-agent-daemon)). The replayable-core constraint and the regression tests of
   the [release gate](06-building-blocks.md#release-gate) bind from this step on.
2. **Cut-down MWE** (confirmed 2026-12-19, round 11): the smallest factory-core
   that can run the factory-factory on itself. Needs: flows 1, 2 (minimal), 4
   (minimal), 5, 6, 8 (minimal), 11 (minimal) and a minimal decision page in
   SvelteKit ([02-constraints.md](02-constraints.md#implementation-language);
   G37). Settled for the MWE (confirmed 2026-12-19, gap closing batches 1 and
   7):
   - **the reservation ledger is built in** ([§1.3](05-glossary.md#13-host_tags); G3) — this overrides
     J52's proposed cut to fixed concurrency, which ran against J3;
   - **re-attach is in the daemon protocol from the start, and the MWE kills
     and relaunches**: on re-register, running jobs are killed and relaunched
     fresh from the brief; adoption is switched on later with no protocol
     change ([06-building-blocks.md](06-building-blocks.md#host-agent-daemon)).

   **Remaining proposed cuts** (**judgment**, Fable, 2026-12-19, J52 —
   proposals to confirm with the user when the MWE is scoped, not applied):
   - goals typed in by the user rather than ingested ([§1.19](05-glossary.md#119-goal));
   - the host daemon on the core host at first;
   - a single fixer round ([flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
3. **Self-hosting factory-factory builds the rest** (confirmed 2026-12-19,
   rounds 9 and 11). The MWE runs as the factory-factory on the factory-core
   repo and builds v1. It auto-deploys its own versions with automatic
   rollback (confirmed, round 10): a new version is on probation until 3 job
   results are applied and one PR has landed, and any health failure or failed
   reconciliation in that time rolls it back (confirmed, gap closing batch 7).
   The driver hands over after a 7-day unattended run (G35,
   [06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).
4. **Import puddle's open state** (confirmed 2026-12-19, gap closing batch 5,
   G32; supersedes round 11's shadow mode). A **one-time import** maps puddle's
   open tasks, decisions and spec status by the confirmed rules — milestone and
   goal migration ([§1.18](05-glossary.md#118-milestone), J6, J30) and spec status
   ([§1.19](05-glossary.md#119-goal)); anything ambiguous goes to the **unassigned list**, which is
   emptied before the core acts. The core is validated by **its own regression
   and replay tests** ([02-constraints.md — Replayable core](02-constraints.md#replayable-core)),
   not by a diff against the orchestrator. The experiment's history stays a
   **read-only archive**. Why (the user): shadow mode "it'd require us to make a
   full interpreter for the orchestrator notes and take into account all the
   faults that slipped in"; board rows are prose and the trail is partial, so a
   replay of the history would need the same interpreter.
5. **A single puddle cutover through the release gate** (confirmed 2026-12-19,
   rounds 10 and 11; single cutover, batch 5). A version reaches the puddle
   factory only through the [release gate](06-building-blocks.md#release-gate) — the GitHub release-environment
   approval (round 12)
   ([06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).

### Which flows are drawn with the user

Per the confirmed design split "mix" (2026-12-19, round 10): flows **2, 4, 5,
6, 8 (minimal) and 11** are drawn with the user. Flows **3, 7, 9 and 10** are
drafted by the self-hosting factory (step 3) through research → decisions, and
no agent-drafted design is applied before the user reviews it. Evidence cited
for the split: architecture and process recommendations were taken 6 % of the
time in the experiment and 45 % in this design's rounds (STATUS, round 10).
Flow 1 is drafted and awaits review ([flows/README.md](flows/README.md)).

Driver (confirmed 2026-12-19, round 13): a dedicated local agent session builds
steps 1–2 and then operates the MWE until the factory-factory handover (step 3).
It is never part of the loop
([06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).

Code gate (**confirmed 2026-12-19, round 12**; was J53): "implementation starts only after the glossary and
the flows are drawn" now applies per step — a step's code starts once the
user-drawn flows that step needs are drawn and reviewed; flows 3, 7, 9 and 10
do not block steps 1 and 2.

### Complexity and risks

**Judgment (Fable, 2026-12-19; estimates, not measurements):**

| | MWE (step 2) | v1 |
|---|---|---|
| Size, incl. tests | about 15–20k lines | about 55–75k lines |
| PR-sized units | 30–45 | 120–200 |
| User time | about 6–12 h design, 10–20 h review, 4–8 h setup | — |

Top risks, ranked:

1. unattended `claude -p` on a subscription (accepted risk, round 10;
   [D-seat](decisions/D-seat.md));
2. crash consistency between the core, the daemon and GitHub — needs
   fault-injection tests ([02-constraints.md](02-constraints.md#resilience), J50);
3. flows not yet drawn;
4. the build-order contradiction — resolved by round 11's confirmed order above.

### Superseded: stages A–D

History: until 2026-12-19 the build order was stages A (state + vocabulary in
shadow mode against the live workspace), B (scheduler, job runner, gates), C
(landing and cleanup) and D (judgment jobs, UI, retro), with shadow mode
first. Round 11 (confirmed) superseded it with the steps above; shadow mode
moved to step 4. Gap closing batch 5 (confirmed 2026-12-19, G32) then dropped
shadow mode altogether: step 4 is the one-time import, followed by the single
cutover.
