# Flows

*Each flow to be drawn end to end: states, guards, events, UI, and the refusals
that make it deterministic. Reviewed one at a time.*

| # | Flow | Must cover |
|---|---|---|
| 1 | Task lifecycle | Creation → archive: every state, legal transition, guard and detection rule (dead, checkpointed, red, conflict); the fixer round ladder; relaunch-not-resume; relaunch-cap classification — **drafted in [flow-01-task-lifecycle.md](flow-01-task-lifecycle.md); Q1–Q5, the 2026-12-19 answers and the judgment audit (round 4) applied; awaits the user's review, not final** |
| 2 | Decision | States `open`, `held`, `answered`, `defaulted` ([§1.7](../05-glossary.md#17-decisionhold)); steps: draft → post as `open` or `held` → answer or default → carry (`carried_by`, [§1.12](../05-glossary.md#112-carried_by)) → log; what waits on what (`needs`, `held_until`); when a reversible decision defaults (DEFAULT_AFTER_H, J21); a held decision whose trigger row is dropped returns to `open` (J20); one-by-one presentation |
| 3 | Knobs and defaults | The single-purpose knob set ([§1.6](../05-glossary.md#16-knobs)); hands-off and fill-to-cap as default modes; gates read knobs every tick; change is an event, effective next tick; the UI surfaces each knob's value and its effect on state |
| 4 | Scheduling and fill | Eligible set ([§1.2](../05-glossary.md#12-launch_queue): `queued` ∧ not in backoff ∧ deps done ∧ needed decisions `answered` or `defaulted` ∧ not focused away ∧ no STOP applies to the row ∧ usage admits ∧ milestone assigned), the total order with the generator filler band last, the gate table, host tags + reservation ([§1.3](../05-glossary.md#13-host_tags)), dispatch N jobs, one binding constraint printed per refusal; never idle with eligible work; when the eligible set runs dry, consult generators ([§1.17](../05-glossary.md#117-generator)) |
| 5 | Job / agent | Dispatch a job to an **agent runtime through a runtime interface — not pinned to claude**; progress and budgets from the runtime's stream; typed result → transition; death → fresh relaunch; brief as the only durable state. **Hybrid remote/local runtimes wanted**; `claude -p` is the first validated local runtime |
| 6 | Landing | Pre-check → lander queue → remote check → merge → cleanup → archive; red-develop fixer; merge-queue awareness; no force-push |
| 7 | Steering | Free text → steward job → typed proposals → user confirms → rows/decisions; every applied steer undoable |
| 8 | Recovery and resilience | The core runs on a **separate small always-on VM / cloud box**, not the user's desktop/WSL (confirmed 2026-12-19; evidence [§0 principle 4](../01-introduction.md#principles): WSL user-slice SIGKILL 12-01, PC power-off 12-13 and 12-18, no restart after usage reset); boot reconciliation after crash or power loss; state durability; job adoption; external watchdog restart + notify; automatic resume at the usage reset time read from the limit error ([§1.14](../05-glossary.md#114-usage_state)); no human step |
| 9 | Retrospective | Daily deterministic metrics → judgment job → findings → changes as PRs → apply → next retro checks the predicted effect |
| 10 | User surface | Blocked-on-you, one-by-one decisions, approvals, feed, Pause, knobs with value and effect visible ([§1.6](../05-glossary.md#16-knobs)), milestone progress ([§1.18](../05-glossary.md#118-milestone)); everything rendered from state, never hand-edited |
| 11 | Generators and milestones | Generator **config shape** and firing when the queue runs dry ([§1.17](../05-glossary.md#117-generator)); emitted-task lifecycle; milestone linear sequence, immediate tier, auto-proceed conditions, planner and generator targeting ([§1.18](../05-glossary.md#118-milestone)); milestone progress computation |

One file per flow: `flow-NN-<name>.md`. Only flow 1 is drawn so far:
[flow-01-task-lifecycle.md](flow-01-task-lifecycle.md). The flow 5 note lives with
its decision: [D-rt — Note on flow 5](../decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes).
