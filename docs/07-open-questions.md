# Open questions

Everything open in the design, in one place: the judgment register, the open
forks and the known gaps, followed by the record of what was resolved. Flow 1 is
not final until the user has reviewed it together with the judgment register.

## Judgment register

Per the working agreement (2026-12-13, `STATUS.md`), every substantive decision is
labelled `verified` (evidence settles it), `confirmed` (the user decided it) or
`judgment` (an inference, not settled — a proposal, not a decision). The audit
pass was completed 2026-12-19 (round 4): every item below carries its final
status, and the change is applied inline next to the decision. Citations are at
workspace HEAD `27b7887b1` unless a commit is named. Items still `judgment` are
reversible and apply as defaults ([below](#reversible-judgments-applied-as-defaults)),
except the remaining MWE cuts of J52 (a proposal, not applied) and those
withdrawn or superseded (J16, J21, J27, J49). The gap closing of 2026-12-19
confirmed J44, overrode part of J52, superseded J16 and J49, updated J54, and
added J55–J66 ([below](#gap-closing-2026-12-19)).

| # | Item | Where | Status | Resolution | Evidence |
|---|---|---|---|---|---|
| J1 | `parked` row-state survival | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine) | `confirmed` 2026-12-19 (round 4) | Removed: folded into `paused` (explicit wait condition) + the follow-up-task rule for held decisions; state enum, transitions, UI view and refusals updated | Only 8 rows ever parked, 5 still parked (T-157 since 10-07); overlapped `paused` (68) |
| J2 | P0 membership (red-develop / red-PR fixers / auto-fixers) | [§1.5](05-glossary.md#15-priority) | `verified` (as precedence) + `confirmed` (tier, 2026-12-13) | Kept; the experiment labelled red-develop P1 — the P0 label is new | `fix-unattended.sh:279-288`; `tick-report.py:339`; `fill-to-cap.py:88,98,112-114,163` |
| J3 | The surviving knobs | [§1.6](05-glossary.md#16-knobs), [§1.3](05-glossary.md#13-host_tags) | mixed: `stop`, `usage`, `release_go` allow-list `confirmed`; `release_go` boundary `verified`; `cap` removal, `desktop_load_pct` → host property, `focus` = `judgment` | Knobs now `stop`, `usage`, `focus` (an eligibility filter, J18), `release_go`; `cap` removed (measured reservations instead); load ceiling is an optional per-host registration property | User moved the cap 8 times then asked for load-based only (`PuddleDarkFactory/05-steering`, `feedback_no_hard_worker_cap.md` 2026-11-16) |
| J4 | Generator default set, firing rule, P3 default | [§1.17](05-glossary.md#117-generator) | `confirmed` 2026-12-19 (round 4) for the set; firing rule + P3 `judgment` (flow 11) | Default enabled: planner, quality review, security review, e2e growth. Follow-ups are **not** a generator: a structured `follow_ups` field in the typed result | Harvest ran 29× (`work/README.md:77`, T-3316); quality review 7 runs then faded (`quality-review.tsv` last 11-12); security/e2e never recurring; planner reported spec drying up (T-3634) |
| J5 | Job-kind → tier map | [§1.10](05-glossary.md#110-model_tier) | `verified` (+ tier abstraction `confirmed` 2026-12-13) | Map kept; never-mechanical list restored to the user's full rule; harvest removed as a job kind; rotation rule verified but lapsed | `work/memory/feedback_worker_model.md` (user 2026-10-06/08); `work/README.md:268,77-79`; `fix-unattended.sh:228`; `model-runs.tsv` last row 11-12 |
| J6 | Milestone migration at import | [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (round 4) | Deterministic rules (markers, plan tables, decision-driven labels), then an unassigned list for bulk assignment; unassigned tasks not launched | `cockpit/roadmap.py` (T-1697); D-48, D-345, D-398/D-416; ties to the import before the cutover (shadow mode dropped 2026-12-19, G32) |
| J7 | Thresholds outside round 1's confirmed list | [§1.1](05-glossary.md#11-taskstate), [§1.2](05-glossary.md#12-launch_queue), [§1.3](05-glossary.md#13-host_tags), [§1.7](05-glossary.md#17-decisionhold), [§1.11](05-glossary.md#111-turn_budget), [§1.14](05-glossary.md#114-usage_state) | `verified` values; `judgment` for ANSWER_STALE_MIN severity and engine-side turn counting | All are defaults to re-measure on the core's runtime/hosts. STALE_BRIEF_H alert-only (confirmed 12-13) reverses the experiment's FAIL → relaunch. Back-pressure renamed to one knob, OPEN_PR_BACKPRESSURE | STALE_BRIEF_H 3 h `health.sh:71` (T-259), `:707`; LIVE_STAMP_H 6 h / BRIEF_COMMIT_MIN 60 `find-dead.sh:7,9` (T-901); RELAUNCH_MAX 2 + D-150; IDLE_REASON_STALE_H 2 h `health.sh:1446` (T-3316); ANSWER_STALE_MIN 60 `health.sh:991-1008` (T-1586); back-pressure `fill-to-cap.py:100-103,660-665`; BURN_HALF/PACE_SLOW_ROWS `:104-122`; TURN_BUDGET 75 D-180; TURN_CEILING 150 `work/README.md:266` |
| J8 | The `user` class | [§1.3](05-glossary.md#13-host_tags), [flow 1 refusal 20](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `verified` + `confirmed` (hands-off permanent, 2026-12-19) | Removed; refusal 20 removed; "user wants the Windows host" = scoped STOP | ~15 rows, nearly all October, ended dropped / superseded by CI / done as "formality, settled by CI" (T-1825) |
| J9 | Red develop does not hold builds | [§1.3](05-glossary.md#13-host_tags) | `verified` (user 2026-11-25) | Kept | `fill-to-cap.py:124-126`, `9a5bce59a` |
| J10 | Follow-up task priority (and milestone, and goal) | [flow 1 creation table](flows/flow-01-task-lifecycle.md#1-creation), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | Inherits the parent's priority, goal and milestone (goal added in round 7, so a `finished_by` close never closes a goal early) | No precedent; reversible |
| J11 | Fix-round counting | [flow 1 §4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `judgment` — default applied | The core counts dispatched fixer jobs per PR head from its own store | The heading counter (T-2278) was a workaround for prose briefs |
| J12 | Flow 1 UI view per state | [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow) | `judgment` — default applied | Updated: `parked` row gone; `blocked` shows its typed exit and stale-blocked alert; unassigned list added | — |
| J13 | Flow 1 refusal rules | [flow 1 §8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.15](05-glossary.md#115-brief) | `verified` where a trap / T-id is cited; the rest `judgment`; BRIEF_MAX_LINES as a hard refusal → `judgment`, default changed to a warning | Each refusal labelled inline; refusals 25 (`blocked` without a typed reason) and 26 (unassigned launch) added; round 5: refusal 13 removed (J18), 27 (pause without a reason) added (J22) | README "about 40 lines", never enforced; brief-check prompt "under ~200 lines" (`work/README.md:808`) |
| J14 | Creation-ladder priority details | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | ladder order `verified`; per-source priorities `judgment` — default applied | Harvest step replaced by follow-ups from typed results | `work/README.md:74-82` |
| J15 | Reversibility's three-value scale | [§1.8](05-glossary.md#18-reversibility) | `verified`; rollback-command requirement `judgment` | Kept; irreversible list corrected (new repos out, paid resources in, credentials = judgment) | `work/README.md:88`; `work/memory/feedback_decision_steering.md` (user 2026-10-07); credentials rule `work/README.md:185-190` |
| J16 | STALE_BLOCKED_H threshold (new, round 4) | [§1.1](05-glossary.md#11-taskstate) | **superseded** 2026-12-19 (gap closing batch 7) | Was 72 h for every reason; now per reason, confirmed: `relaunch-cap` 24 h, `not-reproducible` 14 d, `redesign` exempt while its decision is open | No precedent: the experiment had 33 zombie `blocked` rows at HEAD |
| J17 | Decision deferral without a `parked` decision state (new, round 4) | [§1.7](05-glossary.md#17-decisionhold) | `judgment` — default applied; settled with flow 2 | `open → held` (user event naming the trigger task) replaces `open → parked` | `decisions.md` had a `## Parked` section; J1 removed the row state |
| J18 | `focus` meaning (new, round 5) | [§1.6](05-glossary.md#16-knobs), [§1.2](05-glossary.md#12-launch_queue), [flow 1 refusal 13](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `judgment` — default applied | An eligibility filter only: rows in a focused-away area stay `queued`, ineligible, binding reason `focus`; new rows there are accepted; no queued → paused by focus; refusal 13 removed | The experiment's order 13 refused new rows in a paused area |
| J19 | Generator filler band (new, round 5) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | Generator-origin rows sort after every other eligible row, ordered among themselves by milestone band, priority, started goals, overlap, age, id. Narrowed in round 8b: outranking rows (J37) and the planner's rows (J40) are not filler | Carries out the confirmed (2026-12-19) intent that generated work never pre-empts real work |
| J20 | Held decision whose trigger row is dropped (new, round 5) | [§1.7](05-glossary.md#17-decisionhold) | `judgment` — default applied; settled with flow 2 | Returns to `open` | No precedent |
| J21 | DEFAULT_AFTER_H (new, round 5) | [§1.7](05-glossary.md#17-decisionhold), [§1.8](05-glossary.md#18-reversibility) | **withdrawn** 2026-12-19 (round 8) | Withdrawn: a reversible decision defaults **straight away** (confirmed, round 8: "The proposed default for tasks that are somewhat easy to undo should just be implemented straight away, no waiting 24 hours"). J21 had contradicted §1.8, where the default applied with no wait. The decay it ignored is handled by the decay guard (J41, G27) | Experiment answers in its UI: median ~7 h; all answers: median ~27 h (`PuddleDarkFactory/05-steering/decisions-and-steering.md`) |
| J22 | User pause and resume (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine), refusal 27 | `judgment` — default applied | A user pause carries a free-text reason (refused without one); a user `resume` event moves paused → queued | No precedent in the core's UI |
| J23 | `redesign` blocked reason (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `judgment` — default applied (the escalation itself `confirmed` 2026-12-13, Q4) | A fixer-ladder escalation holds the row `blocked`/`redesign`; exit = the decision's answer or default → follow-ups, original `done` with `finished_by`; stale-blocked does not fire while the decision is `open`/`held` | Trigger confirmed 2026-12-19 (G14): investigator verdict `needs-redesign`, or 2 investigator cycles with no merge |
| J24 | Last ordering key: task id ascending (new, round 5) | [§1.2](05-glossary.md#12-launch_queue) | `judgment` — default applied | Kept as the final key so the order is total | `fill-to-cap.py:508` sorts by (priority, table order) only |
| J25 | `late_red_of` link (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules) | `judgment` — default applied | A late-red row links its merged PR through `late_red_of`, not `prs`, so `waiting-on-pr` does not hold it | The experiment used a `late red #<pr>` text marker |
| J26 | Goal states and the close trigger (new, round 7) | [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (the close rule itself `confirmed` 2026-12-19, round 7) | States `open` / `closing` (exit check running) / `closed`; `closing` is entered when the goal has ≥ 1 task and every linked task is `done` or `dropped` with at least one `done`; round 7b added `closing → open` (failed check, re-plan) and `closed → open` (failed regression fix), both confirmed; no state before `open` (G22 resolved) | Phases sat at "built, exit check pending" for weeks (`phases.md:3`; v0.1 checklist 10/26 gates on 12-03) |
| J27 | Failed exit check (new, round 7) | [§1.19](05-glossary.md#119-goal) | **superseded** 2026-12-19 (round 7b) | The proposal (goal returns to `open`, the core creates a task from the failure) was never applied; the user chose instead: the planner re-plans the goal (confirmed, round 7b; mechanics J43) | — |
| J28 | Planner decomposes goals and may add tasks to an open goal (new, round 7) | [§1.17](05-glossary.md#117-generator), [§1.19](05-glossary.md#119-goal), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied | The planner breaks goals into tasks; its rows always link a goal; it may add tasks to an `open` goal | Taken from the recommended option of a different round-7 choice, not the user's own wording |
| J29 | `ingest` job kind (new, round 7) | [§1.10](05-glossary.md#110-model_tier), [§1.19](05-glossary.md#119-goal), [03-context.md](03-context.md#system-boundary) | `judgment` — default applied (the ingest path itself `confirmed` 2026-12-19, round 7; the ingest flow `confirmed`, round 7b) | An input document → proposed goals (when clear) or a research task (when not); tier `complex`; ingest is the document-sized form of the confirmed "feedback" steering form (12-13, Q3) | The user's feedback documents were fed to the orchestrator by hand; no job kind existed |
| J30 | Import maps phases and roadmap rows to goals (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied | MWE phases W1–W10 and `roadmap.md` rows become goals where the source names a feature unit; plan-table tasks link them; prose spec-id citations are not mapped (Q2) | `phases.md` (Status text, exit check, board tasks); `roadmap.md` rows have no ids; `roadmap.py` plan tables (447 T-ids) |
| J31 | Milestone progress from goal states (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied | Progress = goals `closed` / `closing` / `open`, and within open goals what is done, open or waiting | Follows from the confirmed "a milestone consists of goals" |
| J32 | Goal-link refusals at creation (new, round 7) | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation), [refusals 21, 28](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied (the milestone derivation is `confirmed`, round 7) | Refused: an unknown or non-`open` goal; a milestone different from the goal's; a generator row declaring a milestone without a goal. Allowed: a user or imported row with a milestone and no goal | ~29 rows rebuilt already-merged work; spec ids cited only in prose (265 of 3,669 rows) |
| J33 | Upkeep generator rows in the filler band (new, round 7) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | A generated row with no goal sorts in the filler band (J19), first within it (no milestone sorts first, as in the main order) | Operations work ≈ 44 % of the experiment's rows by keyword union |
| J34 | Spec-status mechanics and the `spec-claims.py` checker (new, round 7) | [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status), [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (generated status and computed drift `confirmed`, round 7; *judged built* vs *verified built* `confirmed`, round 8) | Status per spec id is core data; spec `Status:` lines become a generated view written by a core PR; disagreement = drift report; a goal cites only existing, unique ids; `spec-claims.py` (T-3004) is reference only — its prose-scanning suspect rule is not ported | ~6 drift sweeps (T-817/T-819, T-849, T-1038/T-1062, T-3003, T-3027, T-3175); duplicate ids (UI-145 ×3, T-3499 → `next-spec-id.sh`); D-329 bar text never updated |
| J35 | Outranking-set membership computed at creation (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied (the set itself `confirmed` 2026-12-19, round 8b) | An `outranks` reason (`failing-signal` / `security` / `small`) set from structured fields: source, task class, footprint, Dependabot's semver level; a task class with < 5 measured runs is not small | No string-scanning (Q2); the 5-sample floor is §1.3's reservation floor |
| J36 | No-milestone rows outside the outranking set sort in the nearest active milestone's band (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority) | `judgment` — default applied | Carries out "other upkeep sorts by priority together with goal work" (confirmed, round 8b), which names no milestone band | — |
| J37 | The outranking set applies whatever the row's origin (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied; **needs the user's check** | A security-review generator's finding outranks goal work. This narrows the confirmed intent that generated work never pre-empts real work | Round 8b lists security findings without naming a source; the security-review generator is their main source (round 4) |
| J38 | Started-goal key and the `goal_wip` filter (new, round 7b) | [§1.2](05-glossary.md#12-launch_queue), [§1.6](05-glossary.md#16-knobs), [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (preference and knob `confirmed` 2026-12-19, round 7b, default unlimited) | Key placed after priority; no-goal rows rank with started goals; *in progress* = `open` with ≥ 1 linked task launched at least once; the cap is an eligibility filter, binding reason `goal_wip` | — |
| J39 | The immediate tier (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied; **question for the user** | The order has no immediate tier (follows from round 8b); "immediate" kept only as a historical name. For the user: retire the term outright? Should a user's own ad-hoc row still jump goal work, as round 2 promised? | Round 2 (2026-12-13) confirmed no-milestone rows first after P0 |
| J40 | The planner's rows are not filler (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | The planner's rows sort in the milestone band as goal work, not in the filler band | With J19 as it stood, nearly all goal work sat behind every non-generator upkeep row, against round 8b |
| J41 | Decay guard's built-on count (new, round 8b) | [§1.8](05-glossary.md#18-reversibility) | `judgment` — default applied (the guard `confirmed` 2026-12-19, round 8b) | Built on = `done` rows whose `needs` names the decision plus their `done` dependents through `deps`, each counted once; a user review (keep or reverse) clears the flag | — |
| J42 | Regression fix row mechanics (new, round 7b) | [§1.19](05-glossary.md#119-goal), [§1.5](05-glossary.md#15-priority), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied (the fix row, the goal staying closed and the reopen-on-failed-fix rule `confirmed`, round 7b) | Linked through `regression_of`, not `goal` (no milestone; J32 not tripped); P0 if develop is red, else P1; at `done` the exit check re-runs; "fix fails" = that re-run fails or the fix row is dropped | Same pattern as `late_red_of` (J25) |
| J43 | Re-plan mechanics (new, round 7b) | [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (re-plan `confirmed`, round 7b) | `closing → open`; a planner job for the goal with the check's output; if it proposes no task, a redesign decision — never a hard stop | Q4 (2026-12-13) |
| J44 | Spec-id deletion (new, round 8) | [§1.19](05-glossary.md#119-goal), [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status) | **`confirmed`** 2026-12-19 (gap closing batch 4, G31); applied | The lander's pre-check refuses a product PR that deletes a spec id a goal cites; the spec marks it `(withdrawn: …)` instead | `(withdrawn: …)` never used; dropped ids were deleted (workspace `cf1f06efc`) |
| J45 | Release-path mechanics (new, round 8d) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `judgment` — default applied | A version switch happens at a tick boundary through boot reconciliation; no version writes an event or schema the previous pinned version cannot read, so rollback stays one step | — |
| J46 | Damped pacing per instance (new, round 8d) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path), [§1.14](05-glossary.md#114-usage_state) | `judgment` — default applied (account-level pacing and the accepted risk `confirmed`, round 8d) | Each instance paces conservatively and damps its reaction to the shared account numbers | Named as the mitigation in round 8d |
| J47 | Every input recorded as an event before use (new, round 8d) | [02-constraints.md](02-constraints.md#replayable-core) | `judgment` — default applied (the pure-function constraint `confirmed`, round 8d) | GitHub state, usage, host samples, job results, user events and the tick's clock are recorded first; nothing is read live inside a decision | Follows from the constraint |
| J49 | MWE decision page server-rendered from the Rust core (new, round 11) | [02-constraints.md](02-constraints.md#implementation-language), [06-building-blocks.md — Web UI](06-building-blocks.md#web-ui) | **superseded** 2026-12-19: Svelte (confirmed, the user's note), delivered as a SvelteKit static SPA served by the Rust core (confirmed, gap closing batch 6, G37) | The MWE's minimal decision page is HTML rendered by the core; no second UI language | Keeps the MWE to one language; flow 10 is drafted later by the self-hosting factory |
| J50 | Crash consistency proven by fault-injection tests (new, round 10) | [02-constraints.md — Resilience](02-constraints.md#resilience) | `judgment` — default applied | `kill -9` and similar faults injected at each step of dispatch and merge across core, daemon and GitHub; the skeleton's `kill -9` measure is the first test | Fable risk ranking 2026-12-19, risk 2 ([04-strategy.md](04-strategy.md#complexity-and-risks)) |
| J51 | A run without a valid typed result is a failed run (new, round 10) | [D-rt](decisions/D-rt-agent-runtime.md#research-round-10-2026-12-19), G7 | `judgment` — default applied (the Qwen failure mode `verified`) | Both runtimes: no `structured_output` (`claude -p`) or no valid `submit_result` call (OpenCode) → the run failed; no partial result is applied | llama.cpp tool-call parsing failures with Qwen (round 10 research) |
| J52 | MWE cuts (new, round 10) | [04-strategy.md — Steps](04-strategy.md#steps) | partly **overridden** 2026-12-19 (gap closing); the rest `judgment` (Fable) — **proposal, not applied**; confirm when the MWE is scoped | Fixed concurrency: **overridden** — the reservation ledger is built into the MWE (confirmed, batch 1, G3). No job adoption: **replaced** — re-attach is in the protocol and the MWE kills and relaunches (confirmed, batch 7). Still proposed: goals typed in, not ingested; daemon on the core host at first; a single fixer round | Fable complexity judgment, round 10 |
| J53 | "Implementation after the flows are drawn" applies per build step (new, round 11) | [04-strategy.md — Which flows](04-strategy.md#which-flows-are-drawn-with-the-user) | `confirmed` 2026-12-19 (round 12) | A step's code starts once the user-drawn flows it needs are drawn and reviewed; flows 3, 7, 9, 10 (drafted by the factory) do not block steps 1–2 | Reconciles the 2026-12-13 rule with the confirmed build order and design split |
| J54 | Driver usage (new, round 13) | [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator) | `judgment` — default applied; **updated** 2026-12-19 | The driver's usage counts as the user's own, inside the reserve (now `confirmed`, gap closing batch 6, G36); still judgment: it defers heavy work while the subscription pool is in `stop` | The core cannot pace an outside session |
| J55 | Stale usage feed (new, gap closing) | [§1.14](05-glossary.md#114-usage_state) | `judgment` — default applied | While the feed is `stale`, pace on the last sample for up to 30 min, then admit P0 only | The 12-12 feed lagged ~6 h behind the real limit (§1.14); G30's draft text |
| J56 | Reservation-ledger shape (new, gap closing) | [§1.3](05-glossary.md#13-host_tags), [flow 1 §4.6](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `judgment` — default applied (the lease ledger tied to the task and built into the MWE `confirmed`, batch 1, G3) | Reservation keyed (task, attempt); expected size shown from creation with the binding wait; peaks on the attempt; charged at dispatch in the job's transaction; released on end, kill confirmation or lease expiry; task class = (job kind, area, sorted tags); p90 of the last 20 peaks after 5 samples, else a per-kind default (worker 4 cores / 8 GB / 20 GB); `exclusive_host` flag; host `max_jobs` property; load ceiling kept as a capacity factor; smaller rows may pass; an unfittable row → alert; **P0 not exempt** | `sandbox-disk-gate.sh` precedent (TTL, flock, 3 GB/row); the 12-17/18 overload wave was a fixer loop (`06-turning-points.md` §3, 18) |
| J57 | Daemon protocol details (new, gap closing) | [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `judgment` — default applied (transport, enrolment, registration, claim, MCP, re-attach and the 10 min host loss `confirmed`, batch 2, G17) | `core host add` mints a token stored as a hash; `boot_id`, session epoch, 10 s heartbeat, 30 s lease; `suspect` after the lease; HOST_LOST_MIN counts only while the core is up; the head-sha fence against zombie pushes | Draft G17 sketch; each item a fault-injection case (J50) |
| J58 | Result and exit handling details (new, gap closing) | [§1.11](05-glossary.md#111-turn_budget), [flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume) | `judgment` — default applied (the in-run repair, bounded resume and `invalid-result` death `confirmed`, batch 2, G7) | RESULT_RESUME_MAX_TOKENS default 100k; the hint as `last_failure {kind, schema_errors}`; the raw tail (≤ 64 KB) kept for the investigator, which may classify a parse failure as infrastructure; until the skeleton captures the usage-stop shape (G33), an unrecognised exit counts as an infrastructure death | Resumed sessions reached 480k and 640k tokens (T-757, T-860) |
| J59 | Comparison-mode bundle (new, gap closing) | [§1.10](05-glossary.md#110-model_tier) | `judgment` — default applied (double block → investigator `confirmed`, batch 7, G19) | Red CI or invalid result loses without a judge; blind judge one tier above the higher runner; rubric: correctness, scope, tests, brief; runs only while the subscription pool is `ok`; the pair admitted as a unit, neither PR armed until the pick | The user picked the option naming only the double-block path |
| J60 | Upstream scope (new, gap closing) | [06-building-blocks.md — Upstream](06-building-blocks.md#upstream--dependency-fork-tracking) | `judgment` — default applied (the tab, per-filing approval and free fork patches `confirmed`, batches 4–5, G13) | Not in the skeleton or the MWE; the factory-factory drafts the upstream flow and fork-tracking design in step 3, reviewed by the user before it applies | Round 10 split |
| J61 | Factory-feedback mechanics (new, gap closing) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `judgment` — default applied (issues on factory-core, the issue bar and the own-repos boundary `confirmed`, batches 4–5, G28) | Label `factory-feedback`; the generator dispatches an `ingest` job per new or updated issue; daily cap default 3 | No precedent |
| J62 | Release-workflow mechanics (new, gap closing) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `judgment` — default applied (GitHub Actions builds and the environment gate `confirmed`) | The factory-factory creates the tag and release; it deploys itself from the workflow's artifact; the puddle deploy is a job in the same workflow gated on the environment | Draft G28 text |
| J63 | Exit-check execution details (new, gap closing) | [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (the predicate set, `repo_check` and the agent check's evidence rule `confirmed`, batch 3, G25) | Predicates run as core actions (lookups); a `repo_check` passes on exit 0, its output kept as an event attachment | — |
| J64 | Postgres verification and layout (new, gap closing) | [D-f1](decisions/D-f1-state-store.md), [02-constraints.md — Resilience](02-constraints.md#resilience) | `judgment` — default applied (NAS placement and existing backups `confirmed`, batches 5–6, G16) | Atomic snapshot (ZFS/btrfs) or else a nightly `pg_dump`, checked at skeleton setup; separate databases and roles per instance; while the server is down the core waits and resumes through boot reconciliation | A non-atomic snapshot of a running Postgres is not crash-consistent |
| J65 | Driver bounds values (new, gap closing) | [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator) | `judgment` — default applied (the bounds table, user-only knobs, own token and event classes `confirmed`, batch 6, G36) | `goal_wip` 1–unlimited, `small_task_min` 10–60 min, `decay_flag_n` 3–15, each STALE_BLOCKED_H value 24 h–14 d; `unstick` = a manual state change, kill or relaunch | Draft G36 table |
| J66 | Do-surface mapping rows (new, gap closing) | [03-context.md — LLM surface](03-context.md#the-orchestrators-llm-surface-mapped) | `judgment` — default applied for the rows labelled so (the closure `confirmed`, G10; source rows `verified`, core-loop §6) | Probe timeouts → `unknown`; remedy routing; daemon-side cleanup and reaping; doc edits as carried worker tasks; decision ordering as an action | `PuddleDarkFactory/03-machinery/core-loop.md` §6 |
| J48 | Ingest-flow checks (new, round 8b) | [§1.19](05-glossary.md#119-goal), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied (the ingest flow and the never-propose rule `confirmed`, rounds 7b and 8b) | "Clear" is a field of the job's typed result; the core refuses a proposed goal covered by a user-paused row or a `held` decision | `parked` no longer exists (J1); the user's "paused or parked" is read as user-paused rows and held decisions |

### Reversible judgments applied as defaults

Per the user's own principle — reversible decisions proceed on a default and are
corrected afterwards (hands-off permanent, confirmed 2026-12-19; [§1.8](05-glossary.md#18-reversibility)) — these
judgments are **applied now as defaults**. They are shown to the user for review;
they do not block flow 1 or flow 2. Each can be reversed by editing the cited
section.

- **J3** — `cap` removed; `desktop_load_pct` becomes a per-host property; `focus` kept as a knob.
- **J4** — generator firing rule (consulted when the queue runs dry) and the P3 default for generated rows (shape settled in flow 11).
- **J7** — ANSWER_STALE_MIN is an alert, not a FAIL; turns are counted engine-side; every threshold value is a default to re-measure.
- **J10** — a follow-up inherits its parent's priority and milestone.
- **J11** — fix rounds counted by the core per PR head, from its own store.
- **J12** — the UI view per state (flow 1 §7).
- **J13** — refusals without a cited precedent; BRIEF_MAX_LINES is a warning.
- **J14** — the priority each row source assigns.
- **J15** — a defaulted decision must record a rollback command; "credentials" on the irreversible list.
- **J17** — a deferred decision goes `held` with exactly one trigger task.
- **J18** — `focus` is an eligibility filter only; new rows in a focused-away area are accepted (the experiment's order 13 refused them).
- **J19** — generator-origin rows sort last, in a filler band after every other eligible row (except J37, J40).
- **J20** — a held decision whose trigger row is dropped returns to `open`.
- **J22** — a user pause carries a free-text reason; a user `resume` event moves paused → queued.
- **J23** — a fixer-ladder escalation holds the row `blocked` with reason `redesign` until its decision is answered or defaulted.
- **J24** — task id ascending as the last ordering key.
- **J25** — a late-red row links its merged PR through `late_red_of`, not `prs`.
- **J26** — goal states `open` / `closing` / `closed`; `closing` when every linked task is `done` or `dropped`, at least one `done`.
- **J28** — the planner decomposes goals into tasks and may add tasks to an open goal.
- **J29** — `ingest` is a `complex`-tier job kind; it is the document-sized form of feedback.
- **J30** — the import maps MWE phases and roadmap rows to goals where possible.
- **J31** — milestone progress is computed from goal states.
- **J32** — goal-link creation refusals (unknown / non-open goal, mismatched milestone, generator row with a milestone and no goal).
- **J33** — a generated row with no goal sorts first within the filler band.
- **J34** — spec status as core data rendered into the spec pages by a core PR; `spec-claims.py` is reference only.
- **J35** — outranking-set membership is an `outranks` reason computed at creation from structured fields; a class with < 5 runs is not small.
- **J36** — a no-milestone row outside the outranking set sorts in the nearest active milestone's band.
- **J37** — the outranking set applies whatever the origin (a security-review finding outranks goal work) — needs the user's check.
- **J38** — started goals first is a key after priority; no-goal rows rank as started; `goal_wip` is an eligibility filter.
- **J39** — the order has no immediate tier; the term and the user's ad-hoc rows are a question for the user.
- **J40** — the planner's rows sort as goal work, not filler.
- **J41** — built-on count for the decay guard: `done` rows needing the decision plus their `done` dependents.
- **J42** — a regression fix row links its goal through `regression_of`; P0 if develop is red, else P1; "fix fails" = the exit check re-run fails or the row is dropped.
- **J43** — a failed exit check dispatches a planner job for the goal; no task proposed → a redesign decision.
- **J45** — version switch at a tick boundary via boot reconciliation; no version writes what the previous one cannot read.
- **J46** — conservative, damped usage pacing per core instance.
- **J47** — every input is recorded as an event before the core uses it.
- **J48** — "clear" is a typed-result field; the core refuses a proposed goal covered by a user-paused row or a held decision.
- **J50** — crash consistency is proven by fault-injection tests.
- **J51** — a run without a valid typed result is a failed run, on both runtimes.
- **J54** — the driver defers heavy work while the subscription pool is in `stop`; its usage counts as the user's own (confirmed, G36) ([06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).
- **J55** — a stale usage feed: pace on the last sample for up to 30 min, then P0 only.
- **J56** — the reservation ledger's shape: (task, attempt) key, class = (kind, area, tags), p90 of 20 peaks after 5 samples, per-kind defaults, `exclusive_host`, `max_jobs`, P0 not exempt.
- **J57** — the daemon protocol's details: hashed enrolment token, `boot_id`, 10 s heartbeat, 30 s lease, `suspect`, the head-sha fence.
- **J58** — RESULT_RESUME_MAX_TOKENS 100k; `last_failure` hint; raw tail kept; an unrecognised exit is infrastructure until G33's shape is known.
- **J59** — comparison mode: pre-filter, blind judge one tier up, rubric, subscription pool `ok` only, pair admitted as a unit.
- **J60** — upstream flow and fork-tracking design drafted by the factory-factory in step 3, not in the skeleton or MWE.
- **J61** — feedback issues labelled `factory-feedback`, one `ingest` job per issue, at most 3 a day.
- **J62** — the factory-factory tags and releases, deploys itself from the workflow artifact; the puddle deploy is a gated job in the same workflow.
- **J63** — predicates run as core lookups; `repo_check` passes on exit 0, output kept.
- **J64** — Postgres: atomic snapshot or nightly `pg_dump`, checked at skeleton setup; separate databases and roles per instance; the core waits while the server is down.
- **J65** — driver bounds: `goal_wip` 1–∞, `small_task_min` 10–60 min, `decay_flag_n` 3–15, STALE_BLOCKED_H 24 h–14 d.
- **J66** — the do-surface mapping rows labelled judgment in [03-context.md](03-context.md#the-orchestrators-llm-surface-mapped).

Withdrawn or superseded, not applied: **J21** (DEFAULT_AFTER_H 24 h — withdrawn,
round 8: reversible decisions default straight away), **J27** (superseded,
round 7b: the planner re-plans a failed goal), **J16** (superseded 2026-12-19:
STALE_BLOCKED_H per reason, confirmed) and **J49** (superseded 2026-12-19: the
SvelteKit static SPA, confirmed). **J44** is now confirmed (G31) and **J53**
confirmed (round 12), so neither is listed above. **J52** (the remaining MWE
cuts: goals typed in, daemon on the core host first, a single fixer round) is a
proposal and is **not** applied: it is confirmed with the user when the MWE is
scoped. Its fixed-concurrency cut was overridden and its no-adoption cut
replaced by confirmed decisions (gap closing batches 1 and 7).

## Open forks

| # | Decision | Status |
|---|---|---|
| [D-f1](decisions/D-f1-state-store.md) | State store | Decided 2026-12-19 — Postgres |
| [D-f2](decisions/D-f2-action-layer.md) | Action layer | Decided 2026-12-19 — reimplement everything |
| [D-rt](decisions/D-rt-agent-runtime.md) | Agent runtime abstraction | Decided for v1, 2026-12-19 — `claude -p` and local Qwen via OpenCode on the Windows desktop; jobs via host agent daemons over a gRPC stream; one usage pool per runtime; result repair with one bounded resume (gap closing: G2, G7, G12, G17, G18) |

[D-seat](decisions/D-seat.md): subscription kept as an accepted risk (confirmed 2026-12-19, round 10). Resolved: [D-tier](decisions/D-tier-resolved.md).

## Known gaps

**All gaps G1–G37 are resolved as of 2026-12-19** (gap closing, batches 1–7,
`STATUS.md`; history [below](#gap-closing-2026-12-19)). None is left open; the
remaining unconfirmed parts are reversible judgments (J52, J54–J66) that apply
as defaults. The list keeps every number and states, in one line, how it was
resolved. G4 and G8 were resolved in round 3, G15 in round 4, and the proposed
G34 was merged into G7. Source of G1–G12: `PuddleDarkFactory/07-validation-2026-12-19.md`.

- ~~**G1. Reserve value**~~ — **resolved 2026-12-19** (gap closing batch 1,
  confirmed): 10 % below the stop on both windows; non-P0 paces to 80 %, P0 to
  90 %, the top 10 % is the user's ([§1.14](05-glossary.md#114-usage_state)).
- ~~**G2. Per-runtime usage budgets**~~ — **resolved 2026-12-19** (batch 1,
  confirmed): one usage pool per runtime; the subscription is windowed, local
  Qwen is availability; a subscription `stop` blocks only subscription jobs
  ([§1.14](05-glossary.md#114-usage_state)).
- ~~**G3. Host reservation mechanics**~~ — **resolved 2026-12-19** (batch 1,
  confirmed): a lease ledger integrated with the task that spawns the run, built
  into the MWE (overrides J52's cut); the shape is judgment, J56
  ([§1.3](05-glossary.md#13-host_tags)).
- ~~**G5. Class-scoped usage exemptions**~~ — **resolved 2026-12-19** (closed by
  round 3, confirmed): only P0 uses the reserve; no exemption knob. The STOP half
  was resolved in round 3 ([§1.6](05-glossary.md#16-knobs) `stop`).
- ~~**G6. `light_ci` toggle**~~ — **resolved 2026-12-19** (batch 7, confirmed):
  light CI is the product repo's own CI policy, not a core knob; the core offers
  a per-repo full-CI dispatch schedule and its reds become fixer tasks
  ([06-building-blocks.md — Lander](06-building-blocks.md#lander)).
- ~~**G7. Malformed or absent typed results**~~ — **resolved 2026-12-19** (batch
  2, confirmed, refining J51): repaired inside the live run; one bounded resume
  under RESULT_RESUME_MAX_TOKENS with a 3-turn cap; otherwise a death
  `invalid-result` that counts, relaunched fresh with the errors as a hint;
  refusal 9 narrowed ([§1.11](05-glossary.md#111-turn_budget); details J58).
- ~~**G9. GitHub is the source of truth for merges**~~ — **resolved** (verified,
  validation §C: the trail missed 16 % of merges, ~74 % after 12-16): the core
  reconciles merges from GitHub as recorded events (J47); the lander merges only
  through GitHub ([03-context.md](03-context.md#external-systems)).
- ~~**G10. The orchestrator's LLM `do:` surface**~~ — **resolved 2026-12-19**
  (closed by confirmed decisions): every item maps to an action, a job kind, a
  generator or the daemon, or dissolves; the table is in
  [03-context.md](03-context.md#the-orchestrators-llm-surface-mapped) (rows not
  settled earlier are judgment, J66).
- ~~**G11. Multi-writer git state**~~ — **resolved 2026-12-19** (closed by
  confirmed decisions): the core is the only writer and every git branch has one
  writer; the head-sha fence is judgment, J57
  ([06-building-blocks.md — State store](06-building-blocks.md#state-store)).
- ~~**G12. Backoff schedule**~~ — **resolved 2026-12-19** (batch 2, confirmed):
  by cause — usage → reset time; network → 5/15/45/120 min, cap 6 h; lost host
  or runtime → when one is available; unknown → network; jitter from the task id;
  alert after 5 infrastructure requeues in a row ([§1.1](05-glossary.md#11-taskstate)).
- ~~**G13. Upstream autonomy**~~ — **resolved 2026-12-19** (batches 4 and 5,
  confirmed): a separate UI tab with its own flow, linked to the fork patches;
  the user approves each filing there; fork patches and rebases proceed; scope
  judgment, J60 ([06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking)).
- ~~**G14. Fixer-ladder escalation trigger**~~ — **resolved 2026-12-19** (batch
  3, confirmed): the investigator's verdict `needs-redesign` escalates at once;
  otherwise 2 investigator cycles with no merge
  ([flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
- ~~**G15. Q3 historical check**~~ — **done 2026-12-19** (round 4). Of 123
  ever-blocked rows: ~65 % were dependency/decision waits resumed in place; ~21 %
  were worker deaths finished by a new follow-up row; 2 hit the relaunch cap
  (T-2632, T-3620); 33 are still `blocked` at HEAD `27b7887b1` as zombies; no
  script ever unblocked a row (`find-dead.sh:138`) ([§1.1](05-glossary.md#11-taskstate)).
- ~~**G16. Postgres placement and durability**~~ — **resolved 2026-12-19**
  (batches 5 and 6, confirmed): on the user's NAS or existing server, the core
  VM stateless, the server's existing backups; the snapshot check, separate
  databases and roles, and waiting while the server is down are judgment, J64
  ([D-f1](decisions/D-f1-state-store.md)).
- ~~**G17. Host agent daemon protocol**~~ — **resolved 2026-12-19** (batches 2
  and 7, confirmed): a gRPC bidirectional stream (tonic, protobuf) with
  sequence numbers, acks, a spool and reconnect; token enrolment; registration;
  claim at most once per (job, attempt); daemon-local MCP; re-attach in the
  protocol, the MWE kills and relaunches; a host silent 10 min → infrastructure
  death; details judgment, J57
  ([06-building-blocks.md](06-building-blocks.md#host-agent-daemon)).
- ~~**G18. Local-model runtime mechanics**~~ — **resolved 2026-12-19** (batch 2,
  confirmed): a `/health` probe every heartbeat; the daemon may start OpenCode,
  never the model server; one slot in the ledger; on a drop, work pushed to the
  PR branch first and an uncounted infrastructure death; availability is the
  budget ([D-rt](decisions/D-rt-agent-runtime.md#decisions-gap-closing-2026-12-19)).
- ~~**G19. Comparison mode**~~ — **resolved 2026-12-19** (batch 7, confirmed): a
  double block goes straight to an investigator; the rest of the bundle is
  judgment, J59 ([§1.10](05-glossary.md#110-model_tier)).
- ~~**G20. Failed goal exit check**~~ — **resolved 2026-12-19** (round 7b,
  confirmed): the planner re-plans the goal; mechanics J43 ([§1.19](05-glossary.md#119-goal)).
- ~~**G21. Goals without an exit check**~~ — **resolved 2026-12-19** (batch 3,
  confirmed): every goal has one; the default is the agent check
  ([§1.19](05-glossary.md#119-goal)).
- ~~**G22. Approval of planner and ingested goals**~~ — **resolved 2026-12-19**
  (rounds 7b and 8b, confirmed): no approval step; the ingest flow; checks J48
  ([§1.19](05-glossary.md#119-goal)).
- ~~**G23. Regression of a closed goal**~~ — **resolved 2026-12-19** (round 7b
  and batch 3, confirmed): a per-check `rerun` field, `on_merge` or `nightly`
  (default), plus a rerun on a late red; agent-checked goals are not re-judged
  ([§1.19](05-glossary.md#119-goal)).
- ~~**G24. Goal WIP preference**~~ — **resolved 2026-12-19** (round 7b,
  confirmed): started goals first; `goal_wip` unlimited (R7b, re-confirmed in
  gap closing); mechanics J38 ([§1.2](05-glossary.md#12-launch_queue)).
- ~~**G25. Exit-check mechanics**~~ — **resolved 2026-12-19** (batch 3,
  confirmed, after the user raised the remote-code-execution risk): a closed
  predicate set plus `repo_check(name)` from `checks/`, on a work host without
  secrets, never on the core; a goal names a check and never contains one; agent
  checks at `complex` with evidence per spec id; details J63 ([§1.19](05-glossary.md#119-goal)).
- ~~**G26. What "broken" means**~~ — **resolved 2026-12-19** (round 8b and batch
  7, confirmed): the outranking set; `small_task_min` 30 min with a 5-run floor
  ([§1.2](05-glossary.md#12-launch_queue), [§1.6](05-glossary.md#16-knobs)).
- ~~**G27. Reversibility decays**~~ — **resolved 2026-12-19** (round 8b and batch
  7, confirmed): the decay guard flags at `decay_flag_n` 5; count J41
  ([§1.8](05-glossary.md#18-reversibility)).
- ~~**G28. Factory-factory — what remained**~~ — **resolved 2026-12-19** (rounds
  10–12 and batches 4, 5 and 7, confirmed): release builds by a GitHub Actions
  workflow on factory-core, the puddle gate is the environment approval;
  input as feedback issues on factory-core (evidence + dedupe + daily cap) read
  by a factory-factory generator; autonomous posts only to repos configured as
  own; rollback by probation until N (3) job results and one landed PR, any
  health failure or failed reconciliation rolls back, no time limit; mechanics
  J61, J62 ([06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).
- ~~**G29. Canary mechanism**~~ — **resolved 2026-12-19** (round 8d and batch 7,
  confirmed): v1 = regression tests, the release gate and one-step rollback; the
  automatic-rollback signal is probation (G28). The replay-diff tool is planned
  later work by the round-8d decision ("build the diff later"), not a gap.
- ~~**G30. Usage coupling between instances**~~ — **resolved 2026-12-19**
  (closed by confirmed decisions): each instance reads usage from its own
  daemons; accepted risk with damped pacing (J46); the stale-feed rule is J55
  ([§1.14](05-glossary.md#114-usage_state)).
- ~~**G31. Deleted spec ids**~~ — **resolved 2026-12-19** (batch 4, confirmed;
  J44 confirmed): the lander's pre-check refuses a PR that deletes a cited spec
  id; the fixer marks it `(withdrawn: …)` ([§1.19](05-glossary.md#119-goal)).
- ~~**G32. Shadow-mode input**~~ — **resolved 2026-12-19** (batches 4 and 5,
  confirmed): shadow mode and the history replay are dropped; build step 4 is a
  one-time import of open state, then a single cutover; the core is validated by
  its own regression and replay tests; the history stays a read-only archive
  ([04-strategy.md](04-strategy.md#steps)).
- ~~**G33. Usage-stop error shape**~~ — **resolved 2026-12-19** (closed by round
  11, confirmed): captured by the walking skeleton's deliberate limit hit; until
  then an unrecognised exit is infrastructure (J58).
- ~~**G35. Driver handover criterion**~~ — **resolved 2026-12-19** (batch 6,
  confirmed): a 7-day unattended run — ≥ 10 factory-core PRs merged with no human
  action, ≥ 1 goal closed by its exit check, ≥ 1 usage stop resumed
  automatically, zero driver `unstick` actions; driver bug-fix PRs do not reset
  the count ([06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).
- ~~**G36. Driver bounds**~~ — **resolved 2026-12-19** (batch 6, confirmed): a
  bounds table; `stop`, `usage`, the reserve and `release_go` user-only; own
  token, `actor=driver` with class `tune` / `unstick` / `feed` / `fix`; its
  usage counts as the user's own inside the reserve; values J65.
- ~~**G37. Svelte delivery**~~ — **resolved 2026-12-19** (batch 6, confirmed):
  SvelteKit, static adapter, SPA mode; the Rust core serves the build, a typed
  JSON API and SSE; no Node at runtime; login at traefik (J49 superseded)
  ([02-constraints.md](02-constraints.md#implementation-language)).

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
milestone form the **immediate tier** that sorts first after P0 (its place in
the order was replaced in round 8b by the outranking set; J39), with a
migration rule at import ([§1.18](05-glossary.md#118-milestone), [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)); the tier → model mapping is
**user-managed runtime config** that evolves over the factory's life, and Fable
is an Anthropic model tier above Opus ([§1.10](05-glossary.md#110-model_tier)).

Details deliberately deferred to the flows: generator config shape (flow 11),
job-kind → tier map values re-measured in flow 5 (the map itself is verified,
J5), tier → model mapping as runtime config (D-rt).

**Reopened 2026-12-19** after the validation pass ([glossary header](05-glossary.md)). Confirmed that
day: usage pace + reserve, `weekly_ignore` dropped, reset from the limit error
([§1.14](05-glossary.md#114-usage_state)); hands-off permanent ([§1.6](05-glossary.md#16-knobs)); host tags + reservation measured per task
class ([§1.3](05-glossary.md#13-host_tags)); relaunch-cap classification ([§1.1](05-glossary.md#11-taskstate)); generated/harvest rows must
target a milestone — narrowed in round 4 to generator rows, then **revised in round 7**: a generated row links a goal or is upkeep with no goal ([below](#round-7-answers-goals-2026-12-19)); follow-ups inherit the parent's ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone)). Verified the same day against
the workspace code: [§1.3](05-glossary.md#13-host_tags) live limits, [§1.4](05-glossary.md#14-footprint) file overlap + area cap, [§1.6](05-glossary.md#16-knobs)
`release_go` autonomy boundary. **Open again in §1:** reservation mechanics
([§1.3](05-glossary.md#13-host_tags)), reserve size and per-runtime budgets ([§1.14](05-glossary.md#114-usage_state)), and the fate of the original
row after a task-caused relaunch-cap escalation ([§1.1](05-glossary.md#11-taskstate); settled in round 5:
`finished_by`). The judgments on
`parked`, the `user` class and red-develop not holding builds were settled in
round 4 ([J1, J8, J9](#judgment-register)). See [known gaps](#known-gaps).

### Flow 1 questions — answered, and what stays open

Answered by the user 2026-12-13 (full wording in `STATUS.md`) and applied in
[flow 1](flows/flow-01-task-lifecycle.md) on 2026-12-19:

- **Q1 — into `parked`** (confirmed): a task whose finish needs a held decision
  results in a follow-up task carrying the context. Applied: [§1.1](05-glossary.md#11-taskstate), creation
  table, [§2 note](flows/flow-01-task-lifecycle.md#2-the-state-machine). `parked` is removed as a state (confirmed 2026-12-19, round 4; J1).
- **Q2 — `stale-running` vs `waiting-on-pr`** (confirmed): PR linkage is a
  structured `prs` column; no string-scanning anywhere; a stale brief is an
  alert, never a relaunch ground. Applied: [§1.1](05-glossary.md#11-taskstate), [§1.15](05-glossary.md#115-brief), detection table,
  [refusals 22 and 24](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic). Fix-round counting by the core's own counter is now
  applied as a reversible default ([§4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder); J11).
- **Q3 — recovery from `blocked`** (confirmed 2026-12-13): drop-only — **superseded
  2026-12-19** first by the relaunch-cap classification (round 2), then by round
  4: `blocked` = typed holds with defined exits, a stale-blocked alert, user drop
  always available. The historical check (G15) is done. Applied: [§1.1](05-glossary.md#11-taskstate), state
  machine, UI, refusal 25.
- **Q4 — end of the fixer ladder** (confirmed): no hard stop; escalation is a
  redesign decision. Applied: [§4.3](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder). The trigger was settled on 2026-12-19 (G14).
- **Q5 — new P0 fixer under usage `stop`** (confirmed): created and queued,
  launched on reset. Applied: [§1.14](05-glossary.md#114-usage_state), [§4.6](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder).

The investigator's backoff schedule, open from 2026-12-19, was settled the same
day: backoff by cause ([§1.1](05-glossary.md#11-taskstate), G12).
The original row's end state after a task-caused escalation was settled in round
5 (`finished_by`). The priority of follow-up tasks is applied as a default (J10).

### Round 3 answers, 2026-12-19

Confirmed by the user; applied into the glossary at the split (2026-12-19):
reserve → [§1.14](05-glossary.md#114-usage_state) and [§1.6](05-glossary.md#16-knobs) `usage`; outward actions → [§1.6](05-glossary.md#16-knobs)
([allow-list](05-glossary.md#16-knobs)) and the
[user contract](01-introduction.md#user-contract); STOP forms → [§1.6](05-glossary.md#16-knobs) `stop`;
briefs → [§1.15](05-glossary.md#115-brief); upstream tracking →
[06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking)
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

### Round 4 answers, 2026-12-19

Confirmed by the user (the judgment audit); applied inline and recorded in the
[register](#judgment-register):

- **A. `blocked` = typed exits.** Dependency and decision waits are computed
  waits, not `blocked`. `blocked` carries a reason from a closed set, each with
  its exit: relaunch cap → investigator route; not reproducible → reopens on the
  next failure; duplicate → closed as duplicate (terminal). A stale-blocked check
  surfaces rows whose exit has not fired (threshold: judgment, J16). User drop
  stays available. Supersedes Q3's "drop-only". Closes G15.
- **B. `parked` removed** (J1): folded into `paused` + the follow-up-task rule.
- **C. Generators** (J4): planner, quality review, security review, e2e growth
  enabled by default. Follow-ups are a normal row source from a job's typed
  result, not a generator; generator output must target a milestone (revised in
  round 7: a goal or none); a follow-up inherits its parent's milestone
  (judgment, J10).
- **D. Milestone migration** (J6): deterministic rules, then an unassigned list
  for bulk assignment; unassigned tasks do not launch.
- **E. Irreversible list** ([§1.8](05-glossary.md#18-reversibility)): "new public repos" removed (round 3
  lets the factory create repos); "paid resources" added; "credentials" kept as
  judgment.

### Round 5 review fixes, 2026-12-19

A consistency review of the glossary and flow 1; applied inline with labels.
Confirmed or verified by citation: a needed decision is met by `answered` or
`defaulted`; one STOP predicate wording everywhere; immediate tier = user, alert
and decision sources plus follow-ups of immediate parents; `finished_by` closes
(original's brief required); `dropped` archives without a brief; build output
cleaned only at `done`/`dropped`; `waiting-on-pr` rows are `running`; usage
states exhaustive (7 d below the stop line paced, never `judge`); the core owns
the job-kind → tier map and turn counting, the adapter only maps tier → model;
dependency and decision waits are *waiting*, never `blocked`; the "row started
in words" exception removed (steering is feedback + decisions, Q3). New
reversible judgments: J18–J25.

### Round 7 answers (goals), 2026-12-19

Confirmed by the user (user's idea: "goals/features"); applied in
[§1.19](05-glossary.md#119-goal) and inline:

1. **Close rule.** "Last task -> static exit check (can be quite complex like a
   lookup on git or codecoverage) OR agent exit check". A failed check (G20) and
   a goal without a check (G21) are open.
2. **Goal is optional for a task.** Feature work links a goal and derives its
   milestone from it; operations work (CI, flakes, red develop, fixers,
   Dependabot, factory upkeep) links no goal and lives in P0 / the immediate
   tier (the upkeep lane). Generator output links the goal it concerns, or none.
   This **revises** the round-2/round-4 rule "generated tasks must target a
   milestone": a generated row links a goal (→ milestone) or is upkeep with no
   goal in the filler band (J19, J33).
3. **Goals cite spec requirement ids**; a goal close marks them built — a
   generated status, never hand-edited; spec drift becomes a computed check.
4. **Who creates goals:** "Both, with an option for ingesting new input that
   gets put as a goal" — the user and the planner, plus an ingest path. Approval
   of planner/ingested goals is open (G22).

New judgments J26–J34 (J27 a proposal, not applied); new gaps G20–G25.

### Rounds 7b to 8d answers, 2026-12-19

Confirmed by the user (full wording in `STATUS.md`); applied inline with labels
in the glossary, flow 1, the building blocks, the constraints and the context:

- **7b.** A failed exit check sends the goal back to the planner, which
  re-plans it (G20 resolved; J27 superseded). A regression of a closed goal is a
  P0/P1 fix task in the upkeep lane linked to the goal; the goal stays closed
  unless the fix fails to restore the exit check (G23 narrowed). Started goals
  sort first within the milestone band; a `goal_wip` knob caps goals in
  progress, default unlimited (G24 resolved). The ingest flow: "if its 100%
  clear just do it (most items do NOT fall into this category), if its not
  clear, research and if multiple solutions are possible make a decision (this
  is where most ingest flows should end up, with the decisions following the
  normal reversibility rules)".
- **8.** factory-core is built by the user with interactive agent sessions,
  outside the puddle factory, which keeps running unchanged until shadow mode
  proves the core. "If its broken... that has priority over new feature work"
  (G26 opened). An agent exit check marks spec ids *judged built*; a static one
  *verified built*; a later static check can upgrade. Reversible defaults apply
  straight away: J21 withdrawn. Reversibility decays as work builds on a
  default (G27 opened). Evidence on "designed" spec items (workspace
  `cf1f06efc`) recorded in [§1.19](05-glossary.md#119-goal); `(withdrawn: …)` never used
  (G31).
- **8b.** The outranking set — failing signals, security findings, small work —
  sorts before goal work; other upkeep sorts by priority with goal work (G26
  resolved apart from `small_task_min`). Planner-proposed goals follow the
  ingest flow; items paused by the user or waiting on held decisions are never
  proposed (G22 resolved). The decay guard flags at `decay_flag_n`, nothing
  pauses (G27 resolved apart from N). The factory-factory idea (G28).
- **8c.** Two core instances on pinned versions; the factory-factory has its own
  DB, never runs the code it changes, and is upgraded by a user-approved step;
  new versions pass a release gate (G28 narrowed). The two factories "should be
  unaware of each other" (G30).
- **8d.** Canary v1 = regression tests + release gate + one-step rollback, and
  the core must be a pure function of recorded events (G29 resolved apart from
  the replay-diff tool; [02-constraints.md](02-constraints.md#replayable-core)).
  Usage across instances: account-level pacing, accepted risk of overshoot or
  oscillation (G30).

New judgments J35–J48 (J44 a proposal, not applied); J21 withdrawn; J27
superseded; new gaps G26–G31 (G26, G27, G29 closed apart from a value or a
later tool).

### Rounds 10 and 11 answers, 2026-12-19

Confirmed by the user (full wording in `STATUS.md`); applied in the strategy,
the constraints, D-rt, D-seat and the building blocks:

- **10.** Research on the `claude -p` and OpenCode contracts recorded as
  verified evidence in [D-rt](decisions/D-rt-agent-runtime.md#research-round-10-2026-12-19).
  Auth stays on the subscription, an accepted risk ([D-seat](decisions/D-seat.md)).
  Design split "mix": flows 2, 4, 5, 6, 8 (minimal) and 11 drawn with the user;
  flows 3, 7, 9, 10 drafted by the self-hosting factory through research →
  decisions, never applied before the user reviews them. Rollout: the
  factory-factory auto-deploys its own versions with automatic rollback; the
  puddle factory gets a version only through the release gate with the user's
  approval (G28 narrowed). The Fable complexity judgment and MWE cuts recorded
  as judgment ([04-strategy.md](04-strategy.md#complexity-and-risks), J52).
- **11.** First milestone: the walking skeleton. Build order: skeleton →
  cut-down MWE → self-hosting factory-factory builds the rest → shadow mode
  against puddle → puddle cutover through the release gate; stages A–D
  superseded. Implementation language: Rust. No usage contention with puddle
  during the build (G32 opened).

New judgments J49–J53 (J52 a proposal, not applied); new gaps G32, G33; the
proposed G34 merged into G7; G18, G28, G29, G30 updated.

### Gap closing, 2026-12-19

Confirmed by the user via cards in seven batches (full wording in `STATUS.md`,
"Gap closing"; option texts in `.drafts/gap-options-2026-12-19.md`); applied
inline with labels in the glossary, flow 1, the building blocks, the
constraints, the context, the strategy, D-rt and D-f1. Before the batches, G5,
G10, G11, G30, G33, the release-build half of G28 and `goal_wip` were closed by
earlier confirmed decisions.

- **Batch 1.** Reserve 10 % below the stop on both windows (G1); one usage pool
  per runtime (G2); a lease ledger tied to the task, built into the MWE (G3;
  overrides J52's fixed-concurrency cut).
- **Batch 2.** The daemon protocol over a gRPC bidirectional stream (G17; the
  long-poll draft was rejected as "very janky"); results repaired in the live
  run with one bounded resume, refusal 9 narrowed (G7); backoff by cause (G12);
  the local runtime probed every heartbeat (G18).
- **Batch 3.** Escalation on the investigator's verdict with a 2-cycle backstop
  (G14); every goal has an exit check (G21); a per-check `rerun` field (G23);
  closed predicates plus `repo_check`, never free commands (G25).
- **Batch 4.** The lander refuses deleting a cited spec id (G31, J44); upstream
  filings get their own tab (G13); feedback issues on factory-core with an
  own-repos boundary (G28); shadow mode put in question (G32).
- **Batch 5.** Import the open state, then cut over once — shadow mode dropped
  (G32); the user approves each upstream filing (G13); the issue bar: evidence,
  dedupe, daily cap (G28); Postgres on the user's NAS or existing server (G16).
- **Batch 6.** The server's existing backups (G16); the 7-day handover
  criterion (G35); the driver's bounds table, own token and usage inside the
  reserve (G36); SvelteKit static SPA (G37).
- **Batch 7.** A double block goes to an investigator (G19); light CI is repo
  policy with a full-CI dispatch schedule (G6); re-attach in the protocol, the
  MWE kills and relaunches; `small_task_min` 30 min, `decay_flag_n` 5,
  STALE_BLOCKED_H per reason (J16 superseded); rollback by probation until N
  job results (G28, G29; it replaces round 12's N-ticks window).

Register changes: J44 confirmed; J16 and J49 superseded; J52 partly overridden;
J54 updated; new judgments J55–J66. Every known gap is resolved.
