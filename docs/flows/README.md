# Flows

*Each flow to be drawn end to end: states, guards, events, UI, and the refusals
that make it deterministic. Reviewed one at a time.*

| # | Flow | Must cover |
|---|---|---|
| 1 | Task lifecycle | Creation → archive: every state, legal transition, guard and detection rule (dead, checkpointed, red, conflict); the fixer round ladder; relaunch-not-resume; relaunch-cap classification — **drafted in [flow-01-task-lifecycle.md](flow-01-task-lifecycle.md); Q1–Q5, the 2026-12-19 answers and the judgment audit (round 4) applied; awaits the user's review, not final** |
| 2 | Decision | States `open`, `held`, `answered`, `defaulted` ([§1.7](../05-glossary.md#17-decisionhold)); steps: draft → post as `open` or `held` → answer or default → carry (`carried_by`, [§1.12](../05-glossary.md#112-carried_by)) → log; what waits on what (`needs`, `held_until`); a reversible decision defaults straight away (confirmed 2026-12-19, round 8; DEFAULT_AFTER_H, J21, withdrawn) and whether a `held` one can; the decay guard that flags a default once `decay_flag_n` merged tasks build on it (confirmed, round 8b; [§1.8](../05-glossary.md#18-reversibility)); a held decision whose trigger row is dropped returns to `open` (J20); one-by-one presentation |
| 3 | Knobs and defaults | The single-purpose knob set ([§1.6](../05-glossary.md#16-knobs)); hands-off and fill-to-cap as default modes; gates read knobs every tick; change is an event, effective next tick; the UI surfaces each knob's value and its effect on state |
| 4 | Scheduling and fill | Eligible set ([§1.2](../05-glossary.md#12-launch_queue): `queued` ∧ not in backoff ∧ deps done ∧ needed decisions `answered` or `defaulted` ∧ not focused away ∧ no STOP applies to the row ∧ usage admits ∧ milestone assigned ∧ `goal_wip` admits), the total order — P0, the outranking set (failing signals, security findings, small work), the milestone band with other upkeep alongside goal work, priority, started goals first — with the generator filler band last (rounds 7b and 8b), the gate table, host tags + reservation ([§1.3](../05-glossary.md#13-host_tags)), dispatch N jobs, one binding constraint printed per refusal; never idle with eligible work; when the eligible set runs dry, consult generators ([§1.17](../05-glossary.md#117-generator)) |
| 5 | Job / agent | Dispatch a job to an **agent runtime through a runtime interface — not pinned to claude**; progress and budgets from the runtime's stream; typed result → transition; death → fresh relaunch; brief as the only durable state. **Hybrid remote/local runtimes wanted**; `claude -p` is the first validated local runtime |
| 6 | Landing | Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop fixer; merge-queue awareness; no force-push |
| 7 | Steering | Free text → steward job → typed proposals → user confirms → rows/decisions; every applied steer undoable |
| 8 | Recovery and resilience | The core runs on a **separate small always-on VM / cloud box**, not the user's desktop/WSL (confirmed 2026-12-19; evidence [§0 principle 4](../01-introduction.md#principles): WSL user-slice SIGKILL 12-01, PC power-off 12-13 and 12-18, no restart after usage reset); boot reconciliation after crash or power loss; state durability; job adoption; external watchdog restart + notify; automatic resume at the usage reset time read from the limit error ([§1.14](../05-glossary.md#114-usage_state)); no human step |
| 9 | Retrospective | Daily deterministic metrics → judgment job → findings → changes as PRs → apply → next retro checks the predicted effect |
| 10 | User surface | Blocked-on-you, one-by-one decisions, approvals, feed, Pause, knobs with value and effect visible ([§1.6](../05-glossary.md#16-knobs)), milestone progress ([§1.18](../05-glossary.md#118-milestone)); everything rendered from state, never hand-edited |
| 11 | Generators, milestones and goals | Generator **config shape** and firing when the queue runs dry ([§1.17](../05-glossary.md#117-generator)); emitted-task lifecycle; milestone linear sequence, no-milestone rows (the former immediate tier, J39), auto-proceed conditions ([§1.18](../05-glossary.md#118-milestone)); **goals** ([§1.19](../05-glossary.md#119-goal), round 7): creation by the user, the planner and `ingest`, the planner's decomposition of goals into tasks, the upkeep lane and generator goal links, the ingest flow for planner and ingested goals (clear → goal, unclear → research → decision; rounds 7b/8b), the exit check (static or agent) and the `open → closing → closed` lifecycle, a failed check → planner re-plan and a regression → upkeep fix row (round 7b), spec status *judged built* / *verified built* (round 8) and the drift check, spec-id deletion (G31); milestone progress computed from goal states. Goals were folded into this row rather than a new flow 12, the smaller change (round 7) |

**Who draws which flow** (confirmed 2026-12-19, round 10, design split "mix"):
flows 2, 4, 5, 6, 8 (minimal) and 11 are drawn with the user; flows 3, 7, 9 and
10 are drafted by the self-hosting factory-factory through research → decisions
and never applied before the user reviews them. Which build step needs which
flow: [04-strategy.md — Steps](../04-strategy.md#steps).

One file per flow: `flow-NN-<name>.md`. Only flow 1 is drawn so far:
[flow-01-task-lifecycle.md](flow-01-task-lifecycle.md). The flow 5 note lives with
its decision: [D-rt — Note on flow 5](../decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes).
