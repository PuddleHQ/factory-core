# Open questions

Everything open in the design, in one place: the judgment register, the open
forks and the known gaps, followed by the record of what was resolved. The user
reviewed flows 1, 5 and 6 with the register on 2026-12-20 (the code gate
passed). The user signed off flows 2, 4, 8 and 11 on 2026-12-22
([below](#flows-2-4-8-and-11-2026-12-22)).

## Judgment register

Per the working agreement (2026-12-13, `STATUS.md`), every substantive decision is
labelled `verified` (evidence settles it), `confirmed` (the user decided it) or
`judgment` (an inference, not settled — a proposal, not a decision). The audit
pass was completed 2026-12-19 (round 4): every item below carries its final
status, and the change is applied inline next to the decision. Citations are at
workspace HEAD `27b7887b1` unless a commit is named. Items still `judgment` are
reversible and apply as defaults ([below](#reversible-judgments-applied-as-defaults)),
except those withdrawn or superseded (J16, J21, J27, J49) and J52, which the user's
answers of 2026-12-22 closed. The gap closing of 2026-12-19 confirmed J44, overrode part of
J52, superseded J16 and J49, updated J54, and added J55–J66
([below](#gap-closing-2026-12-19)). **The defaults review of 2026-12-19
confirmed most reversible defaults** (status `confirmed` 2026-12-19 (defaults
review)) and changed J4, J15, J61 and J64; **round 9** confirmed J37 (replaced by
the severity rule) and resolved J39; the review fixes and the round-9
application added J67–J78
([below](#round-9-the-defaults-review-the-review-fixes-and-the-skeleton-points-2026-12-19)).
**The flow 5/6 cross-check of 2026-12-20** added J79–J94: the rules around the
confirmed decisions A–F and the walking skeleton's remaining holes
([below](#flow-56-cross-check-and-the-skeleton-specification-2026-12-20)).
On the same day J67, J70 and J77 were confirmed, J32's contradiction was
resolved, and J95–J96 were added
([below](#conflicts-from-the-12-19-pass-and-the-follow-ups-2026-12-20)).
Later that day the usage probe replaced J55, and the final review of flows 1,
5 and 6 added J97–J99
([below](#usage-probe-and-the-final-review-of-flows-1-5-and-6-2026-12-20)).
The user's review of flows 1, 5 and 6 (2026-12-20) revised J89, revised the
`claude -p` adapter after the setup checks, and added J100 onward
([below](#flow-review-and-the-code-gate-2026-12-20)). The MWE prep after the
first live run adds J107 onward ([below](#mwe-prep-2026-12-20)).
Each flow drawn since 2026-12-19 also keeps its own numbered judgments, as reversible
defaults that come up with the flow review:

| flow | list |
|---|---|
| 2 | [§13](flows/flow-02-decisions.md#13-judgments-introduced-by-this-flow) |
| 4 | [§11](flows/flow-04-scheduling.md#11-judgments-introduced-by-this-flow) |
| 5 | [§13](flows/flow-05-jobs-and-runtimes.md#13-judgments-introduced-by-this-flow) |
| 6 | [§13](flows/flow-06-landing.md#13-judgments-introduced-by-this-flow) |
| 8 | [§12](flows/flow-08-recovery.md#12-judgments-introduced-by-this-flow) |
| 11 | [§14](flows/flow-11-generators-goals.md#14-judgments-introduced-by-this-flow) |

The lists are the register: this file names no ranges. **The user has seen** F5-J1 to F5-J29
and F6-J1 to F6-J13 (reviewed as they stood on 2026-12-20), and the judgments that flows 2,
4, 8 and 11 held when they were signed off on 2026-12-22: F2-J1 to F2-J19, F4-J1 to F4-J21,
F8-J1 to F8-J14 and F11-J1 to F11-J29. Of those the user named one, the end of the filler
band (F4-J20), which is `confirmed`. The others stay judgments. **The user has not seen**
any other number as a numbered judgment (F6-J14 to F6-J16 were not part of that signoff),
nor the revisions that the MWE extensions of flows 5 and 6 made on 2026-12-22, nor those
that the twelve notes and the reviews of pull request 23 made after the signoff (below).

| # | Item | Where | Status | Resolution | Evidence |
|---|---|---|---|---|---|
| J1 | `parked` row-state survival | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine) | `confirmed` 2026-12-19 (round 4) | Removed: folded into `paused` (explicit wait condition) + the follow-up-task rule for held decisions; state enum, transitions, UI view and refusals updated | Only 8 rows ever parked, 5 still parked (T-157 since 10-07); overlapped `paused` (68) |
| J2 | P0 membership (red-develop / red-PR fixers / auto-fixers) | [§1.5](05-glossary.md#15-priority) | `verified` (as precedence) + `confirmed` (tier, 2026-12-13) | Kept; the experiment labelled red-develop P1 — the P0 label is new | `fix-unattended.sh:279-288`; `tick-report.py:339`; `fill-to-cap.py:88,98,112-114,163` |
| J3 | The surviving knobs | [§1.6](05-glossary.md#16-knobs), [§1.3](05-glossary.md#13-host_tags) | `confirmed` 2026-12-19 (defaults review) (`stop`, `usage` and the outward-action allow-list confirmed earlier; the release boundary `verified`; `release_go` removed 2026-12-20, J70) | Knobs now `stop`, `usage`, `focus` (an eligibility filter, J18), plus `goal_wip`, `small_task_min` and `decay_flag_n` (rounds 7b and 8b); `cap` removed (measured reservations instead); load ceiling is an optional per-host registration property. Writers: the user, and the driver within its bounds table (G36; `focus` user-only, J75). `release_go` was folded into the environment approval on 2026-12-20 (confirmed, J70) | User moved the cap 8 times then asked for load-based only (`PuddleDarkFactory/05-steering`, `feedback_no_hard_worker_cap.md` 2026-11-16) |
| J4 | Generator default set, firing rule, P3 default | [§1.17](05-glossary.md#117-generator) | `confirmed` 2026-12-19 (defaults review), **changed** (the set `confirmed` round 4) | Default enabled: planner, quality review, security review, e2e growth. Follow-ups are **not** a generator: a structured `follow_ups` field in the typed result. **Changed in the defaults review:** each generator has its own cadence and default priority (e.g. security weekly, quality daily, the planner whenever a milestone has no open goal) and also runs when the queue is dry; its output sorts in the filler band unless the outranking set or the user raises it. **Changed 2026-12-22:** no filler band, the priority decides (F4-J20) | Harvest ran 29× (`work/README.md:77`, T-3316); quality review 7 runs then faded (`quality-review.tsv` last 11-12); security/e2e never recurring; planner reported spec drying up (T-3634) |
| J5 | Job-kind → tier map | [§1.10](05-glossary.md#110-model_tier) | `verified` (+ tier abstraction `confirmed` 2026-12-13) | Map kept; never-mechanical list restored to the user's full rule; harvest removed as a job kind; rotation rule verified but lapsed | `work/memory/feedback_worker_model.md` (user 2026-10-06/08); `work/README.md:268,77-79`; `fix-unattended.sh:228`; `model-runs.tsv` last row 11-12 |
| J6 | Milestone migration at import | [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (round 4) | Deterministic rules (markers, plan tables, decision-driven labels), then an unassigned list for bulk assignment; unassigned tasks not launched | `cockpit/roadmap.py` (T-1697); D-48, D-345, D-398/D-416; ties to the import before the cutover (shadow mode dropped 2026-12-19, G32) |
| J7 | Thresholds outside round 1's confirmed list | [§1.1](05-glossary.md#11-taskstate), [§1.2](05-glossary.md#12-launch_queue), [§1.3](05-glossary.md#13-host_tags), [§1.7](05-glossary.md#17-decisionhold), [§1.11](05-glossary.md#111-turn_budget), [§1.14](05-glossary.md#114-usage_state) | `verified` values; ANSWER_STALE_MIN as an alert and engine-side turn counting `confirmed` 2026-12-19 (defaults review) | All are defaults to re-measure on the core's runtime/hosts. STALE_BRIEF_H alert-only (confirmed 12-13) reverses the experiment's FAIL → relaunch. Back-pressure renamed to one knob, OPEN_PR_BACKPRESSURE. Since 2026-12-22: ANSWER_STALE_MIN has nothing left to catch (flow 2 §6), and the pacing line with a burst replaces BURN_HALF and PACE_SLOW_ROWS (F4-J9, F4-J10) | STALE_BRIEF_H 3 h `health.sh:71` (T-259), `:707`; LIVE_STAMP_H 6 h / BRIEF_COMMIT_MIN 60 `find-dead.sh:7,9` (T-901); RELAUNCH_MAX 2 + D-150; IDLE_REASON_STALE_H 2 h `health.sh:1446` (T-3316); ANSWER_STALE_MIN 60 `health.sh:991-1008` (T-1586); back-pressure `fill-to-cap.py:100-103,660-665`; BURN_HALF/PACE_SLOW_ROWS `:104-122`; TURN_BUDGET 75 D-180; TURN_CEILING 150 `work/README.md:266` |
| J8 | The `user` class | [§1.3](05-glossary.md#13-host_tags), [flow 1 refusal 20](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `verified` + `confirmed` (hands-off permanent, 2026-12-19) | Removed; refusal 20 removed; "user wants the Windows host" = scoped STOP | ~15 rows, nearly all October, ended dropped / superseded by CI / done as "formality, settled by CI" (T-1825) |
| J9 | Red develop does not hold builds | [§1.3](05-glossary.md#13-host_tags) | `verified` (user 2026-11-25) | Kept | `fill-to-cap.py:124-126`, `9a5bce59a` |
| J10 | Follow-up task priority (and milestone, and goal) | [flow 1 creation table](flows/flow-01-task-lifecycle.md#1-creation), [§1.17](05-glossary.md#117-generator) | `confirmed` 2026-12-19 (defaults review) | Inherits the parent's priority and goal, and so the goal's milestone (the milestone is derived from the goal, never inherited on its own; a maintenance parent's follow-up is maintenance). The goal was added in round 7, so a `finished_by` close never closes a goal early | No precedent; reversible |
| J11 | Fix-round counting | [flow 1 §4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `confirmed` 2026-12-19 (defaults review) | The core counts fix rounds per PR — across all heads of that PR — from its own store: one `fix_of` row per round (since 2026-12-20, J79); a dispatched investigator restarts the count; wording clarified 2026-12-20; a row that ended before its first run is no round (**judgment** 2026-12-24, F6-J175); an investigator restarts the count once a run of it started (**judgment** 2026-12-25, F6-J191) | The heading counter (T-2278) was a workaround for prose briefs |
| J12 | Flow 1 UI view per state | [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow) | `confirmed` 2026-12-19 (defaults review) | Updated: `parked` row gone; `blocked` shows its typed exit and stale-blocked alert; unassigned list added | — |
| J13 | Flow 1 refusal rules | [flow 1 §8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.15](05-glossary.md#115-brief) | `verified` where a trap / T-id is cited; the rest `confirmed` 2026-12-19 (defaults review); BRIEF_MAX_LINES a warning, `confirmed` 2026-12-19 (defaults review); a brief over 256,000 bytes is refused as a technical exception, `judgment` F5-J92 (2026-12-24), which the user may change | Each refusal labelled inline; refusals 25 (`blocked` without a typed reason) and 26 (unassigned launch) added; round 5: refusal 13 removed (J18), 27 (pause without a reason) added (J22) | README "about 40 lines", never enforced; brief-check prompt "under ~200 lines" (`work/README.md:808`) |
| J14 | Creation-ladder priority details | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | ladder order `verified`; per-source priorities `confirmed` 2026-12-19 (defaults review) | Harvest step replaced by follow-ups from typed results | `work/README.md:74-82` |
| J15 | Reversibility's three-value scale | [§1.8](05-glossary.md#18-reversibility) | `verified` scale; `confirmed` 2026-12-19 (defaults review), **changed**: a structured undo plan replaces the rollback command; credentials on the irreversible list confirmed | Kept; irreversible list corrected (new repos out, paid resources in, credentials in). **A structured undo plan** replaces the "rollback command": the drafter records the PRs, config and knobs a revert touches, plus the tasks that would undo it; if the user overrides the default, the core creates those revert tasks | `work/README.md:88`; `work/memory/feedback_decision_steering.md` (user 2026-10-07); credentials rule `work/README.md:185-190` |
| J16 | STALE_BLOCKED_H threshold (new, round 4) | [§1.1](05-glossary.md#11-taskstate) | **superseded** 2026-12-19 (gap closing batch 7) | Was 72 h for every reason; now per reason, confirmed: `relaunch-cap` 24 h, `not-reproducible` 14 d, `redesign` exempt while its decision is open | No precedent: the experiment had 33 zombie `blocked` rows at HEAD |
| J17 | Decision deferral without a `parked` decision state (new, round 4) | [§1.7](05-glossary.md#17-decisionhold) | `confirmed` 2026-12-19 (defaults review); settled with flow 2 | `open → held` (user event naming the trigger task) replaces `open → parked` | `decisions.md` had a `## Parked` section; J1 removed the row state |
| J18 | `focus` meaning (new, round 5) | [§1.6](05-glossary.md#16-knobs), [§1.2](05-glossary.md#12-launch_queue), [flow 1 refusal 13](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `confirmed` 2026-12-19 (defaults review) | An eligibility filter only: rows in a focused-away area stay `queued`, ineligible, binding reason `focus`; new rows there are accepted; no queued → paused by focus; refusal 13 removed | The experiment's order 13 refused new rows in a paused area |
| J19 | Generator filler band (new, round 5) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | **superseded** 2026-12-22 by the user's "Priority decides" (F4-J20, confirmed with the signoff of flow 4); was `confirmed` 2026-12-19 (defaults review) | Generator-origin rows sort after every other eligible row, ordered among themselves by milestone band, priority, started goals, overlap, age, id. Narrowed in round 8b: outranking rows (J37) and the planner's rows (J40) are not filler | Carries out the confirmed (2026-12-19) intent that generated work never pre-empts real work |
| J20 | Held decision whose trigger row is dropped (new, round 5) | [§1.7](05-glossary.md#17-decisionhold) | `confirmed` 2026-12-19 (defaults review); settled with flow 2. **Narrowed 2026-12-22** by a judgment (F2-J9), which the user has not confirmed: the hold first follows the trigger's work to one row, and the decision returns to `open` only when it cannot | Returns to `open` | No precedent |
| J21 | DEFAULT_AFTER_H (new, round 5) | [§1.7](05-glossary.md#17-decisionhold), [§1.8](05-glossary.md#18-reversibility) | **withdrawn** 2026-12-19 (round 8) | Withdrawn: a reversible decision defaults **straight away** (confirmed, round 8: "The proposed default for tasks that are somewhat easy to undo should just be implemented straight away, no waiting 24 hours"). J21 had contradicted §1.8, where the default applied with no wait. The decay it ignored is handled by the decay guard (J41, G27) | Experiment answers in its UI: median ~7 h; all answers: median ~27 h (`PuddleDarkFactory/05-steering/decisions-and-steering.md`) |
| J22 | User pause and resume (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine), refusal 27 | `confirmed` 2026-12-19 (defaults review) | A user pause carries a free-text reason (refused without one); a user `resume` event moves paused → queued | No precedent in the core's UI |
| J23 | `redesign` blocked reason (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `confirmed` 2026-12-19 (defaults review) (the escalation itself `confirmed` 2026-12-13, Q4) | A fixer-ladder escalation holds the row `blocked`/`redesign`; exit = the decision's answer or default → follow-ups, original `done` with `finished_by`; stale-blocked does not fire while the decision is `open`/`held`; J67 gives a task-caused relaunch cap the same shape | Trigger confirmed 2026-12-19 (G14): investigator verdict `needs-redesign`, or 2 investigator cycles with no merge |
| J24 | Last ordering key: task id ascending (new, round 5) | [§1.2](05-glossary.md#12-launch_queue) | `confirmed` 2026-12-19 (defaults review) | Kept as the final key so the order is total | `fill-to-cap.py:508` sorts by (priority, table order) only |
| J25 | `late_red_of` link (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules) | `confirmed` 2026-12-19 (defaults review) | A late-red row links its merged PR through `late_red_of`, not `prs`, so `waiting-on-pr` does not hold it | The experiment used a `late red #<pr>` text marker |
| J26 | Goal states and the close trigger (new, round 7) | [§1.19](05-glossary.md#119-goal) | `confirmed` 2026-12-19 (defaults review) (the close rule itself `confirmed` 2026-12-19, round 7) | States `open` / `closing` (exit check running) / `closed`; `closing` is entered when the goal has ≥ 1 task and every linked task is `done` or `dropped` with at least one `done`; round 7b added `closing → open` (failed check, re-plan) and `closed → open` (failed regression fix), both confirmed; no state before `open` (G22 resolved) | Phases sat at "built, exit check pending" for weeks (`phases.md:3`; v0.1 checklist 10/26 gates on 12-03) |
| J27 | Failed exit check (new, round 7) | [§1.19](05-glossary.md#119-goal) | **superseded** 2026-12-19 (round 7b) | The proposal (goal returns to `open`, the core creates a task from the failure) was never applied; the user chose instead: the planner re-plans the goal (confirmed, round 7b; mechanics J43) | — |
| J28 | Planner decomposes goals and may add tasks to an open goal (new, round 7) | [§1.17](05-glossary.md#117-generator), [§1.19](05-glossary.md#119-goal), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `confirmed` 2026-12-19 (defaults review) | The planner breaks goals into tasks; its rows always link a goal; it may add tasks to an `open` goal | Taken from the recommended option of a different round-7 choice, not the user's own wording |
| J29 | `ingest` job kind (new, round 7) | [§1.10](05-glossary.md#110-model_tier), [§1.19](05-glossary.md#119-goal), [03-context.md](03-context.md#system-boundary) | `confirmed` 2026-12-19 (defaults review) (the ingest path itself `confirmed` 2026-12-19, round 7; the ingest flow `confirmed`, round 7b) | An input document → proposed goals (when clear) or a research task (when not); tier `complex`; ingest is the document-sized form of the confirmed "feedback" steering form (12-13, Q3) | The user's feedback documents were fed to the orchestrator by hand; no job kind existed |
| J30 | Import maps phases and roadmap rows to goals (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (defaults review) | MWE phases W1–W10 and `roadmap.md` rows become goals where the source names a feature unit; plan-table tasks link them; prose spec-id citations are not mapped (Q2) | `phases.md` (Status text, exit check, board tasks); `roadmap.md` rows have no ids; `roadmap.py` plan tables (447 T-ids) |
| J31 | Milestone progress from goal states (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (defaults review) | Progress = goals `closed` / `closing` / `open`, and within open goals what is done, open or waiting | Follows from the confirmed "a milestone consists of goals" |
| J32 | Goal-link refusals at creation (new, round 7) | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation), [refusals 21, 28](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (defaults review), then **revised** by round 9 (confirmed 2026-12-19); contradiction **resolved** 2026-12-20: round 9 governs; the defaults-review acceptance covered only the refusals it showed (an unknown or closed goal, a mismatched milestone, a generator row with a milestone and no goal), which round 9 keeps | Refused: an unknown or non-`open` goal; a milestone different from the goal's; **any row declaring a milestone without a goal** — since round 9 a user or imported row with a milestone and no goal is no longer allowed, because non-maintenance work must link a goal | ~29 rows rebuilt already-merged work; spec ids cited only in prose (265 of 3,669 rows) |
| J33 | Upkeep generator rows in the filler band (new, round 7) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | **superseded** 2026-12-22 with J19 (F4-J20); was `confirmed` 2026-12-19 (defaults review) | A generated row with no goal sorts in the filler band (J19), first within it (no milestone sorts first, as in the main order) | Operations work ≈ 44 % of the experiment's rows by keyword union |
| J34 | Spec-status mechanics and the `spec-claims.py` checker (new, round 7) | [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status), [§1.19](05-glossary.md#119-goal) | `confirmed` 2026-12-19 (defaults review) (generated status and computed drift `confirmed`, round 7; *judged built* vs *verified built* `confirmed`, round 8) | Status per spec id is core data; spec `Status:` lines become a generated view written by a core PR; disagreement = drift report; a goal cites only existing, unique ids; `spec-claims.py` (T-3004) is reference only — its prose-scanning suspect rule is not ported | ~6 drift sweeps (T-817/T-819, T-849, T-1038/T-1062, T-3003, T-3027, T-3175); duplicate ids (UI-145 ×3, T-3499 → `next-spec-id.sh`); D-329 bar text never updated |
| J35 | Outranking-set membership computed at creation (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `confirmed` 2026-12-19 (defaults review) (the set itself `confirmed` 2026-12-19, round 8b) | An `outranks` reason (`failing-signal` / `security` / `small`) set from structured fields: source, task class, footprint, Dependabot's semver level; a task class with < 5 measured runs is not small. **Changed by F4-J5** (2026-12-22, judgment): the core computes the reason each time it sorts and stores no mark, so a changed class median counts at once | No string-scanning (Q2); the 5-sample floor is §1.3's reservation floor |
| J36 | No-milestone rows outside the outranking set sort in the nearest active milestone's band (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority) | `confirmed` 2026-12-19 (defaults review) | Carries out "other upkeep sorts by priority together with goal work" (confirmed, round 8b), which names no milestone band | — |
| J37 | The outranking set applies whatever the row's origin (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator) | **`confirmed`** 2026-12-19 (round 9), **replaced** | Replaced by the severity rule: a security finding with a failing signal or `high`/`critical` severity outranks goal work whatever its origin; `low` and `medium` generated findings stay in the filler band ("severity decides"), and since 2026-12-22 sort by priority instead (F4-J20) | Round 8b lists security findings without naming a source; the security-review generator is their main source (round 4) |
| J38 | Started-goal key and the `goal_wip` filter (new, round 7b) | [§1.2](05-glossary.md#12-launch_queue), [§1.6](05-glossary.md#16-knobs), [§1.19](05-glossary.md#119-goal) | `confirmed` 2026-12-19 (defaults review) (preference and knob `confirmed` 2026-12-19, round 7b, default unlimited) | Key placed after priority; no-goal rows rank with started goals (**changed 2026-12-22** for a generated row with no goal, which ranks with the goals not started: `judgment`, F4-J20); *in progress* = `open` with ≥ 1 linked task launched at least once; the cap is an eligibility filter, binding reason `goal_wip` | — |
| J39 | The immediate tier (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.18](05-glossary.md#118-milestone) | **resolved**, `confirmed` 2026-12-19 (round 9) | The immediate tier is removed (the user hedged "i think"). Rows with no goal form the maintenance lane; non-maintenance work, including the user's own requests, becomes or joins a goal in the current or next milestone. The term "immediate" is retired | Round 2 (2026-12-13) confirmed no-milestone rows first after P0 |
| J40 | The planner's rows are not filler (new, round 8b) | [§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator) | `confirmed` 2026-12-19 (defaults review) | The planner's rows sort in the milestone band as goal work, not in the filler band | With J19 as it stood, nearly all goal work sat behind every non-generator upkeep row, against round 8b |
| J41 | Decay guard's built-on count (new, round 8b) | [§1.8](05-glossary.md#18-reversibility) | `confirmed` 2026-12-19 (defaults review) (the guard `confirmed` 2026-12-19, round 8b) | Built on = `done` rows whose `needs` names the decision plus their `done` dependents through `deps`, each counted once; a user review (keep or reverse) clears the flag | — |
| J42 | Regression fix row mechanics (new, round 7b) | [§1.19](05-glossary.md#119-goal), [§1.5](05-glossary.md#15-priority), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied (the fix row, the goal staying closed and the reopen-on-failed-fix rule `confirmed`, round 7b) | Linked through `regression_of`, not `goal` (no milestone; J32 not tripped); P0 if develop is red, else P1; at `done` the exit check re-runs; "fix fails" = that re-run fails or the fix row is dropped | Same pattern as `late_red_of` (J25) |
| J43 | Re-plan mechanics (new, round 7b) | [§1.19](05-glossary.md#119-goal) | `confirmed` 2026-12-19 (defaults review) (re-plan `confirmed`, round 7b) | `closing → open`; a planner job for the goal with the check's output; if it proposes no task, a redesign decision — never a hard stop | Q4 (2026-12-13) |
| J44 | Spec-id deletion (new, round 8) | [§1.19](05-glossary.md#119-goal), [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status) | **`confirmed`** 2026-12-19 (gap closing batch 4, G31); applied | The lander's pre-check refuses a product PR that deletes a spec id a goal cites; the spec marks it `(withdrawn: …)` instead | `(withdrawn: …)` never used; dropped ids were deleted (workspace `cf1f06efc`) |
| J45 | Release-path mechanics (new, round 8d) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `confirmed` 2026-12-19 (defaults review) | A version switch happens at a tick boundary through boot reconciliation; no version writes an event or schema the previous pinned version cannot read, so rollback stays one step | — |
| J46 | Damped pacing per instance (new, round 8d) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path), [§1.14](05-glossary.md#114-usage_state) | `confirmed` 2026-12-19 (defaults review) (account-level pacing and the accepted risk `confirmed`, round 8d) | Each instance paces conservatively and damps its reaction to the shared account numbers | Named as the mitigation in round 8d |
| J47 | Every input recorded as an event before use (new, round 8d) | [02-constraints.md](02-constraints.md#replayable-core) | `confirmed` 2026-12-19 (defaults review) (the pure-function constraint `confirmed`, round 8d) | GitHub state, usage, host samples, job results, user events and the tick's clock are recorded first; nothing is read live inside a decision | Follows from the constraint |
| J49 | MWE decision page server-rendered from the Rust core (new, round 11) | [02-constraints.md](02-constraints.md#implementation-language), [06-building-blocks.md — Web UI](06-building-blocks.md#web-ui) | **superseded** 2026-12-19: Svelte (confirmed, the user's note), delivered as a SvelteKit static SPA served by the Rust core (confirmed, gap closing batch 6, G37) | Superseded: the UI is Svelte, a SvelteKit static SPA served by the Rust core over a typed JSON API and SSE (G37). The proposal was a decision page rendered by the core in Rust, with no second UI language | Keeps the MWE to one language; flow 10 is drafted later by the self-hosting factory |
| J50 | Crash consistency proven by fault-injection tests (new, round 10) | [02-constraints.md — Resilience](02-constraints.md#resilience) | `confirmed` 2026-12-19 (defaults review) | `kill -9` and similar faults injected at each step of dispatch and merge across core, daemon and GitHub; the skeleton's `kill -9` measure is the first test | Fable risk ranking 2026-12-19, risk 2 ([04-strategy.md](04-strategy.md#complexity-and-risks)) |
| J51 | A run without a valid typed result is a failed run (new, round 10) | [D-rt](decisions/D-rt-agent-runtime.md#research-round-10-2026-12-19), G7 | `confirmed` 2026-12-19 (defaults review) (the Qwen failure mode `verified`) | Both runtimes: no `structured_output` (`claude -p`) or no valid `submit_result` call (OpenCode) → the run failed; no partial result is applied | llama.cpp tool-call parsing failures with Qwen (round 10 research) |
| J52 | MWE cuts (new, round 10) | [04-strategy.md — Steps](04-strategy.md#steps) | **closed**: partly overridden 2026-12-19 (gap closing), the rest answered 2026-12-22 (`confirmed`; the ingest answer is a `judgment` reading of F11-Q7) | Fixed concurrency: **overridden** — the reservation ledger is built into the MWE (confirmed, batch 1, G3). No job adoption: **replaced** — re-attach is in the protocol and the MWE kills and relaunches (confirmed, batch 7). Answered 2026-12-22: the ingest is in the MWE, and goals can also be typed in; the core and the daemon run on the user's machine for now; the full fixer ladder stays | Fable complexity judgment, round 10 |
| J53 | "Implementation after the flows are drawn" applies per build step (new, round 11) | [04-strategy.md — Which flows](04-strategy.md#which-flows-are-drawn-with-the-user) | `confirmed` 2026-12-19 (round 12) | A step's code starts once the user-drawn flows it needs are drawn and reviewed; flows 3, 7, 9, 10 (drafted by the factory) do not block steps 1–2 | Reconciles the 2026-12-13 rule with the confirmed build order and design split |
| J54 | Driver usage (new, round 13) | [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator) | `confirmed` 2026-12-19 (defaults review); **updated** 2026-12-19 | The driver's usage counts as the user's own, inside the reserve (now `confirmed`, gap closing batch 6, G36); still judgment: it defers heavy work while the subscription pool is in `stop` | The core cannot pace an outside session |
| J55 | Stale usage feed (new, gap closing) | [§1.14](05-glossary.md#114-usage_state) | **superseded 2026-12-20** (`confirmed`, "probe only, hard fail": a stale feed launches nothing in the subscription pool, P0 included; running jobs continue; the user is alerted; local pools unaffected; no estimation). Was `confirmed` 2026-12-19 (defaults review) | Was: while the feed is `stale`, pace on the last sample for up to 30 min, then admit P0 only | The 12-12 feed lagged ~5.5 h behind the real limit (§1.14; puddle-workspace `.scratch/watchdog/log` and `headless.log`: the headless attempt hit the weekly limit at 16:04Z on 2026-12-12 and `usage.sh` first reported the stop line at 21:29Z; verified in the 2026-12-19 survey); G30's draft text |
| J56 | Reservation-ledger shape (new, gap closing) | [§1.3](05-glossary.md#13-host_tags), [flow 1 §4.6](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `confirmed` 2026-12-19 (defaults review) (the lease ledger tied to the task and built into the MWE `confirmed`, batch 1, G3) | Reservation keyed (task, attempt) — re-keyed (job_id, attempt) with an optional task link by J69; expected size shown from creation with the binding wait; peaks on the attempt; charged at dispatch in the job's transaction; released on end, kill confirmation or lease expiry — since J69, on host loss (HOST_LOST_MIN), not the 30 s lease; task class = (job kind, area, sorted tags); p90 of the last 20 peaks after 5 samples, else a per-kind default (worker 4 cores / 8 GB / 20 GB); `exclusive_host` flag; host `max_jobs` property; load ceiling kept as a capacity factor; smaller rows may pass; an unfittable row → alert; **P0 not exempt** | `sandbox-disk-gate.sh` precedent (TTL, flock, 3 GB/row); the 12-17/18 overload wave was a fixer loop (`06-turning-points.md` §3, 18) |
| J57 | Daemon protocol details (new, gap closing) | [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `confirmed` 2026-12-19 (defaults review) (transport, enrolment, registration, claim, MCP, re-attach and the 10 min host loss `confirmed`, batch 2, G17) | `core host add` mints a token stored as a hash; `boot_id`, session epoch, 10 s heartbeat, 30 s lease; `suspect` after the lease; HOST_LOST_MIN counts only while the core is up; the head-sha fence against zombie pushes | Draft G17 sketch; each item a fault-injection case (J50) |
| J58 | Result and exit handling details (new, gap closing) | [§1.11](05-glossary.md#111-turn_budget), [flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume) | `confirmed` 2026-12-19 (defaults review); the unrecognised-exit part **superseded** 2026-12-19 (walking-skeleton design points, confirmed) | RESULT_RESUME_MAX_TOKENS default 100k; the hint as `last_failure {kind, schema_errors}`; the raw tail (≤ 64 KB) kept for the investigator, which may classify a parse failure as infrastructure. **Superseded part:** an unrecognised exit no longer counts as infrastructure — a death of unknown cause counts; only attested infrastructure causes do not; until G33's shape is known, an unrecognised exit is checked against the usage feed first | Resumed sessions reached 480k and 640k tokens (T-757, T-860) |
| J59 | Comparison-mode bundle (new, gap closing) | [§1.10](05-glossary.md#110-model_tier) | `confirmed` 2026-12-19 (defaults review) (double block → investigator `confirmed`, batch 7, G19) | Red CI or invalid result loses without a judge; blind judge one tier above the higher runner; rubric: correctness, scope, tests, brief; runs only while the subscription pool is `ok`; the pair admitted as a unit, neither PR armed until the pick | The user picked the option naming only the double-block path |
| J60 | Upstream scope (new, gap closing) | [06-building-blocks.md — Upstream](06-building-blocks.md#upstream--dependency-fork-tracking) | `confirmed` 2026-12-19 (defaults review) (the tab, per-filing approval and free fork patches `confirmed`, batches 4–5, G13) | Not in the skeleton or the MWE; the factory-factory drafts the upstream flow and fork-tracking design in step 3, reviewed by the user before it applies | Round 10 split |
| J61 | Factory-feedback mechanics (new, gap closing) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `confirmed` 2026-12-19 (defaults review), **changed** | Label `factory-feedback`. **Changed:** no daily cap (the quality bar is the only limit); the factory-factory ingests new feedback issues in one batch job per day, so related issues become one goal | No precedent |
| J62 | Release-workflow mechanics (new, gap closing) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path) | `confirmed` 2026-12-19 (defaults review) (GitHub Actions builds and the environment gate `confirmed`) | The factory-factory creates the tag and release; it deploys itself from the workflow's artifact; the puddle deploy is a job in the same workflow gated on the environment | Draft G28 text |
| J63 | Exit-check execution details (new, gap closing) | [§1.19](05-glossary.md#119-goal) | `confirmed` 2026-12-19 (defaults review) (the predicate set, `repo_check` and the agent check's evidence rule `confirmed`, batch 3, G25) | Predicates run as core actions (lookups); a `repo_check` passes on exit 0, its output kept as an event attachment | — |
| J64 | Postgres verification and layout (new, gap closing) | [D-f1](decisions/D-f1-state-store.md), [02-constraints.md — Resilience](02-constraints.md#resilience) | `confirmed` 2026-12-19 (defaults review) (the core waits as drafted; NAS placement and existing backups `confirmed`, batches 5–6, G16) | Atomic snapshot (ZFS/btrfs) or else a nightly `pg_dump`, checked at skeleton setup; separate databases and roles per instance; while the server is down the core waits and resumes through boot reconciliation | A non-atomic snapshot of a running Postgres is not crash-consistent |
| J65 | Driver bounds values (new, gap closing) | [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator) | `confirmed` 2026-12-19 (defaults review); extended by J75 | `goal_wip` 1–unlimited, `small_task_min` 10–60 min, `decay_flag_n` 3–15, each STALE_BLOCKED_H value 24 h–14 d; `unstick` = a manual state change, kill or relaunch | Draft G36 table |
| J66 | Do-surface mapping rows (new, gap closing) | [03-context.md — LLM surface](03-context.md#the-orchestrators-llm-surface-mapped) | `confirmed` 2026-12-19 (defaults review) for the rows labelled so (the closure `confirmed`, G10; source rows `verified`, core-loop §6) | Probe timeouts → `unknown`; remedy routing; daemon-side cleanup and reaping; doc edits as carried worker tasks; decision ordering as an action | `PuddleDarkFactory/03-machinery/core-loop.md` §6 |
| J48 | Ingest-flow checks (new, round 8b) | [§1.19](05-glossary.md#119-goal), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `confirmed` 2026-12-19 (defaults review) (the ingest flow and the never-propose rule `confirmed`, rounds 7b and 8b) | "Clear" is a field of the job's typed result; the core refuses a proposed goal covered by a user-paused row or a `held` decision | `parked` no longer exists (J1); the user's "paused or parked" is read as user-paused rows and held decisions |
| J67 | One redesign shape (new, review fixes 2026-12-19) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2, §4, §5](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `confirmed` 2026-12-20 (conflicts from the 12-19 pass; it supersedes round 2's "follow-up at once"; both escalations to a redesign decision `confirmed`: Q4, round 2, G14) | On a task-caused relaunch-cap escalation and on a fixer-ladder escalation alike: the core creates the redesign decision; the original row goes `blocked` with reason `redesign` and `needs` on it; when the decision is answered or defaulted, follow-up rows are created per the answer and the original closes `done` with `finished_by`. In the fixer-ladder case the row blocked is the task row whose `prs` holds the PR; no new fixer is stamped on that PR meanwhile. Until now a task-caused cap created the follow-up at once | The two shapes disagreed (flow 1 §2 vs §4) |
| J68 | One row for a late red on a closed goal's PR (new, review fixes) | [§1.19](05-glossary.md#119-goal), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules) | `judgment` — default applied | The `regression_of` fix row also carries `late_red_of`; no separate late-red row. Dedupe: no new row while a non-terminal row holds `late_red_of` for that PR or `regression_of` for that goal; the new failure is added to that row's evidence | J25 and J42 would otherwise both fire on one event |
| J69 | Jobs keyed by (job_id, attempt); reservations released on host loss (new, review fixes) | [§1.3](05-glossary.md#13-host_tags), [§1.13](05-glossary.md#113-dispatch), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `judgment` — default applied (the ledger tied to the spawning task `confirmed`, G3; claim once per (job, attempt) `confirmed`, G17) | Every job has a `job_id` and an optional task link, so rowless jobs (investigator, exit check, planner, ingest, judge, generators) reserve and claim like task jobs. A reservation is released on the attempt's end, a kill confirmation or the host declared lost after HOST_LOST_MIN — not on the 30 s lease; a `suspect` host keeps its reservations and gets no new placements | The lease-expiry release would double-book a host after a short network gap |
| J70 | Fold `release_go` into the environment approval (new, review fixes) | [§1.6](05-glossary.md#16-knobs) | `confirmed` 2026-12-20 (conflicts from the 12-19 pass; proposed 2026-12-19) | The knob is removed. The GitHub release-environment approval is the only go; the factory prepares releases (tag, build, patch retries) whenever the release conditions hold — feedback rows done/dropped/held-with-reason, the integration branch green, no open task PR — as a fixed precondition of the release action; patch retries stay on the allow-list | The environment approval is already the only owner-gated release step (verified, user 2026-12-17) |
| J71 | Event table and projections (registered 2026-12-19) | [D-f1](decisions/D-f1-state-store.md), [06-building-blocks.md — State store](06-building-blocks.md#state-store) | `judgment` — default applied | The event log is an append-only Postgres table; the board, queue and decision views are projections rebuilt from it or kept current in the same transaction | Was an unnumbered judgment in D-f1 |
| J72 | Goal-id prefix (registered 2026-12-19) | [§1.19](05-glossary.md#119-goal) | `judgment` — settled by F11-J1 (2026-12-22) | Goals get their own id prefix, distinct from T-, D- and G*n*: `GL-<n>` | Was an unnumbered judgment in §1.19 |
| J73 | Dependency-cycle refusal (registered 2026-12-19) | [§1.9](05-glossary.md#19-deps), [flow 1 refusal 8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `judgment` — default applied | A cycle in `deps`/`needs` is refused at creation; every member is ineligible and the cycle is reported with its members | Follows from §1.9; was unnumbered |
| J74 | The reserve covers the user's interactive build sessions (registered 2026-12-19) | [§1.14](05-glossary.md#114-usage_state) | `judgment` — default applied (the driver's usage inside the reserve `confirmed`, G36) | The user's own factory-core build sessions on the same account draw on the reserve's top 10 % | Was labelled "inference" in §1.14 |
| J75 | Driver bounds additions and its decision right (new, review fixes) | [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator), [§1.6](05-glossary.md#16-knobs), [§1.8](05-glossary.md#18-reversibility) | `judgment` — default applied (the bounds table `confirmed`, G36; values of J65 `confirmed`, defaults review); the decision right **widened 2026-12-22** (`confirmed`) | `focus` is user-only; TURN_BUDGET 50–100 turns (below TURN_CEILING); RESULT_RESUME_MAX_TOKENS 50k–200k; the bounds table is the one list of what the driver may change (§1.6 knobs and threshold config); the daily issue cap is gone (J61). The driver answers open decisions and overrides defaults; `fundamental` and irreversible ones go to the user (confirmed 2026-12-22; every `fundamental` one, not only design, is F2-J18). Until then its right was only to override a reversible default | Round 13's "answer the MWE's reversible technical decisions" conflicted with reversible decisions defaulting straight away |
| J76 | How a row is placed in a goal or the maintenance lane (new, round 9 applied) | [§1.5](05-glossary.md#15-priority), [§1.18](05-glossary.md#118-milestone), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied (the lane and "non-maintenance work becomes or joins a goal" `confirmed`, round 9) | The source declares it as a structured field: the user picks a goal (existing or new) or "maintenance" in the UI or the core CLI; a job's typed result names a goal or `maintenance`. At import, a task mapped to a milestone but no goal goes to the unassigned list, where the user puts it in a goal or marks it maintenance | No string-scanning (Q2) |
| J77 | The outranking set lies inside the maintenance lane; severity is a structured field (new, round 9 applied) | [§1.2](05-glossary.md#12-launch_queue), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `confirmed` 2026-12-20 (conflicts from the 12-19 pass: only maintenance-lane tasks outrank goal work; a small task linked to a goal sorts by the normal order inside its goal; the severity rule `confirmed`, round 9) | A row that links a goal is never in the outranking set (round 9: "Inside it, broken work, high-severity security findings and small work outrank goal work"); a finding's severity comes from the scanner or the reviewing job's typed result, never from prose | Reading of the round-9 wording |
| J78 | Attested death causes (new, review fixes) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `judgment` — default applied (unknown counts and the four attested causes `confirmed`, walking-skeleton design points) | `usage` = a limit error in the runtime stream; `host-lost` = no heartbeat past HOST_LOST_MIN; `runtime-dropped` = the daemon's probe or an OpenCode session error; `network` = a structured transport error from the runtime or the daemon's connectivity check; `core-restart` = the MWE's kill-and-relaunch on re-register, an infrastructure death not counted. No log string-scanning (Q2): `find-dead.sh`'s `network` from a log line is not ported | `find-dead.sh:15-16,60-63` set `network` from log text |
| J79 | `fix_of` rows (new, flow 5/6 cross-check 2026-12-20) | [flow 1 §1, §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder), [flow 5 §1.1](flows/flow-05-jobs-and-runtimes.md#11-job-and-job-kinds), [flow 6 §2](flows/flow-06-landing.md#2-pr-creation-from-the-branch-report-s) | `judgment` — default applied (a fixer as a separate P0 row with `fix_of`: `confirmed` 2026-12-20, decision A) | `fix_of = {task_id, repo, pr, head_sha, reason}`, where `head_sha` is the head that the round started on and `reason` says why it started: `block`, `checks`, `conflict` or `queue-removal`, with the names and words of GitHub cut to a limit (both added 2026-12-24); the fixer's job pushes the original task's PR branch, and the PR stays in the original's `prs`; a `red`-mode investigator is a `fix_of` row too and may push when its plan hands the fix to itself; rounds are counted as `fix_of` rows per PR; no new fixer row while a non-terminal one exists for the same PR head; a `fix_of` row's brief is seeded from the original's handoff section | Decision A names the row and the link only |
| J80 | Stuck-task rules (new, 2026-12-20) | [flow 6 §7, §9](flows/flow-06-landing.md#9-red-conflict-and-late-red), [flow 1 §2–§3](flows/flow-01-task-lifecycle.md#3-detection-rules), [§1.1](05-glossary.md#11-taskstate), [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator) | `judgment` — default applied (the principle "the factory clears stuck tasks itself; the user is not in the loop" `confirmed` 2026-12-20, decision B; the rules were proposed in STATUS) | A red PR gets a P0 fixer row (MWE onward); a PR closed unmerged by an actor other than the core is unlinked (`task.pr_unlinked`) and the task requeues fresh with a new PR, not counted, no backoff; in the skeleton the driver clears a red, conflicting or queue-failed PR with `core task unstick`, which creates a new worker job on the PR branch (J98), logged with class `unstick` and counted against the handover. A closed-unmerged PR raises no alert: the requeue is its handling | STATUS 2026-12-20 B |
| J81 | A daemon `Reject` is not a death (new, 2026-12-20) | [flow 5 §1.2, §7.1](flows/flow-05-jobs-and-runtimes.md#71-causes), [flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume) | `judgment` — default applied | A `Reject` arrives before the runtime starts: the attempt becomes `rejected`, the reservation is released, a `host-rejected` alert is raised and the job is placed again; nothing counts. A `RUNTIME_UNAVAILABLE` reject marks the runtime unavailable on the host until the next heartbeat. `host-rejected` and `runtime-parse` are no longer death causes; a runtime parse failure the investigator calls infrastructure (J58) is classified `runtime-dropped` | The cause set is J78's |
| J82 | Brief stamping and per-job briefs (new, 2026-12-20) | [§1.15](05-glossary.md#115-brief), [flow 5 §6](flows/flow-05-jobs-and-runtimes.md#6-the-brief-api), [02-constraints.md — No hand-edits](02-constraints.md#no-hand-edits) | `judgment` — default applied | The core stamps the system fields (`Started`, `Updated`, `Worktree/branch`, the head sha in `State`, `last_failure`); the job writes the rest. A brief is keyed by task; in comparison mode [v1] each runner job has its own brief seeded from the task's, and `brief.adopted` makes the judged winner's the task's brief | Comparison mode runs two jobs on one task (J59), so one task brief would have two writers |
| J83 | One spool per daemon; one GitHub token per job (new, 2026-12-20) | [flow 5 §3.2, §3.9](flows/flow-05-jobs-and-runtimes.md#39-github-tokens-per-job), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `judgment` — default applied | The daemon keeps one spool with one `seq` series per `boot_id` across all its jobs (not a spool per job). The token is per job (repo, permissions), minted for the current attempt and revoked when that attempt ends; a relaunch gets a fresh token | Per-`boot_id` acks and the zombie fence need both |
| J84 | The merge path: queue fallback and the landing STOP (new, 2026-12-20) | [flow 6 §3, §5](flows/flow-06-landing.md#5-arming-and-the-merge-queue), [06-building-blocks.md — Lander](06-building-blocks.md#lander) | `judgment` — default applied (the merge queue, the public repo in a user-owned org and the landing STOP `confirmed` 2026-12-19/2026-12-20) | Merge-queue eligibility is checked at repo enrolment; without a queue the ruleset requires up-to-date branches and the core merges a green, pre-checked head through the API, pinned to the attested sha. When a STOP scoped to `landing` starts, the core disarms armed PRs and dequeues queued ones; when it ends, it pre-checks and re-arms; these removals do not count toward the re-arm limit | Merge-queue availability is unverified until setup |
| J85 | Event store shape (new, skeleton, 2026-12-20) | [D-f1 — Event store shape](decisions/D-f1-state-store.md#event-store-shape) | `judgment` — default applied; extends J71 | One append-only `events` table (global `seq`, `type`, `version`, `payload` jsonb, `actor`, unique `idempotency_key`, `recorded_at`); projections maintained in the same transaction and rebuildable from the events; versioned event types with upcasters so the previous version stays readable (J45); idempotency keys for CLI commands and daemon messages | Skeleton hole a |
| J86 | Core CLI commands (new, skeleton) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification), [06-building-blocks.md — Action layer](06-building-blocks.md#action-layer) | `judgment` — default applied (the CLI `confirmed` 2026-12-19) | The CLI calls the core's API with an operator token; `core repo add <owner/repo> --integration-branch <b> --installation-id <id>`, `core host add <name> --tags … [--usage-probe <pool>]` (J97), `core task add --repo --title --kind --goal\|--maintenance --priority --footprint-… ` (→ `task.created`), `core task unstick`; every command is an event with an idempotency key | Skeleton hole b |
| J87 | Tick and minimal flow 4 (new, skeleton) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied; the minimal flow 4 is replaced for the MWE by [flow 4](flows/flow-04-scheduling.md) (2026-12-22) | Reconcile on every recorded input event, plus a periodic tick every 15 s as the backstop; each pass records `tick.clock`; placement reads the launch queue; minimal flow 4 = eligible rows by priority, then FIFO, with reservation admission and no head-of-line blocking | Skeleton hole c |
| J88 | Core restart order, minimal flow 8 (new, skeleton) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification), [06-building-blocks.md — External watchdog](06-building-blocks.md#external-watchdog) | `judgment` — default applied (kill-and-relaunch `confirmed`, batch 7); extended for the MWE by [flow 8](flows/flow-08-recovery.md) (2026-12-22) | Load projections → accept daemon re-registrations (kill and relaunch, cause `core-restart`, not counted) → resume GitHub intents idempotently, reading back first → tick; host-lost timers start only after the core has been up HOST_LOST_MIN | Skeleton hole d |
| J89 | Hung runs (new, skeleton) | [flow 5 §7.5](flows/flow-05-jobs-and-runtimes.md#75-hung-runs) | `judgment` — default applied; **revised 2026-12-20** (the tool-call pause `confirmed`, "Pause idle clock in tool calls") | Kill an attempt with no runtime event for RUN_IDLE_MIN (20 min) or past a wall-clock cap per kind (3 h for a worker); cause `unknown` (counts) unless a usage signal makes it `usage`. The idle clock does not run while a tool call is open: from `runtime.tool_use` to the `runtime.tool_result` with the same `tool_use_id` (the pairing **judgment**); then only the wall clock applies | Skeleton hole e. Revised in the flow review: a long test run or build is one silent tool call |
| J90 | The deliberate usage-limit hit procedure (new, skeleton) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification), [flow 5 §7.2](flows/flow-05-jobs-and-runtimes.md#72-an-unrecognised-exit-before-g33-is-captured) | `judgment` — default applied (the measure `confirmed`, round 11, G33) | At a user-chosen time, cheap jobs run until the 5 h limit hits; the hit confirms the documented `system/api_retry` `usage_limit` shape (Claude Code 2.1.348 or newer, `confirmed` 2026-12-20); exit code, stderr and stream tails, and timing against the usage samples are recorded and stored as an adapter test fixture. Until then the usage-feed check applies, and it only turns `unknown` into `usage`, because the feed can lag by hours (about 5.5 h on 12-12; puddle-workspace `.scratch/watchdog/log` and `headless.log`: the headless attempt hit the weekly limit at 16:04Z on 2026-12-12 and `usage.sh` first reported the stop line at 21:29Z; verified in the 2026-12-19 survey) | Skeleton hole f |
| J91 | Transport security (new, skeleton) | [flow 5 §3](flows/flow-05-jobs-and-runtimes.md#3-the-daemon-protocol), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon), [D-rt](decisions/D-rt-agent-runtime.md) | `judgment` — default applied | The daemon's gRPC stream is TLS end to end (traefik with TLS + h2, or TLS passthrough); never plaintext h2c with bearer tokens. Replaces "traefik needs h2c on the route" | Skeleton hole g |
| J92 | Skeleton setup checklist (new, skeleton) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied (items 1 and 3 `confirmed` 2026-12-20; item 1 done, items 7 and 8 `verified` 2026-12-20, item 6 verified for the user's account) | Org + public repo; merge queue with a `merge_group` CI trigger; the GitHub App with decision D's permissions; the Postgres snapshot check; the TLS route; `claude` logged in on the host; the usage probe checks (plan, tmux, status-line file, `refreshInterval`, a refresh after the probe's prompt; J97); the stream-json mid-run input check; the 1 h token expiry with refresh before each push and whenever under 10 min remain; the deliberate limit hit | Skeleton hole h |
| J93 | Event and branch naming (new, 2026-12-20) | [flow 6 §2, §11](flows/flow-06-landing.md#11-event-catalogue), [flow 5 §3.10, §9](flows/flow-05-jobs-and-runtimes.md#9-event-catalogue) | `judgment` — default applied | `death.classified` is the one event that ends an attempt as dead (the old `attempt.died` is gone); `task.pr_linked` is the one event that adds a PR to `prs`; `pr.head_attested` records a fixer's new head; the integration branch comes from the repo's config (`core repo add --integration-branch`), never an assumed `develop`; the run observation is `gh.branch_run_observed` | Cross-check of the flow 5/6 catalogues |
| J94 | `waiting-on-pr` for any PR in `prs` (new, 2026-12-20) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules), [flow 6 §1](flows/flow-06-landing.md#1-objects) | `judgment` — default applied | A `running` row waits on a PR whenever its `prs` holds any PR, whatever the PR's state; a red or conflicting PR is handed to a `fix_of` row, so the owner row still waits and is neither dead nor launchable | The experiment's step 4b named only armed, queued or merged PRs (verified) |
| J95 | The core token's `contents:write` (new, 2026-12-20) | [02-constraints.md](02-constraints.md#github-credentials), [flow 5 §3.9](flows/flow-05-jobs-and-runtimes.md#3-the-daemon-protocol), [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied; verify at setup | The core's own token gets `contents:write` besides decision D's list, because enabling auto-merge and the fallback direct API merge need it | Decision D's list had no permission that covers a merge |
| J96 | The landing STOP holds fixer PRs (new, 2026-12-20) | [§1.6](05-glossary.md#16-knobs), [flow 6 §4 P5, §5](flows/flow-06-landing.md#5-arming-and-the-merge-queue) | `judgment` — reversible default applied | A STOP scoped to `landing` holds all arming and merging, P0 fixer PRs included; fixer jobs keep running and their PRs wait. Like a hard STOP (F4-J86) and unlike a STOP on a host tag, an area or a class, there is no P0 exemption | Decision C named no exemption |
| J97 | The usage probe's daemon side (new, 2026-12-20) | [§1.14](05-glossary.md#114-usage_state), [flow 5 §1.6, §7.2](flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon), [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied (the probe, its 10 min interval, the 2 × N freshness window, the automatic restart and the hard fail `confirmed` 2026-12-20; **revised 2026-12-20**: the probe is no longer the only source, job streams are a second one, `confirmed`, J102) | One probe per subscription pool, on the host enrolled with `core host add … --usage-probe <pool>`, told by `RegisterReply.usage_probe_pool`; `/clear` then a cheap prompt with no tools and no repo; a sample is shipped only when `usage.json` was rewritten after the prompt's response, with `sampled_at` = the write time; a probe gone, or two prompts with no refresh, is `usage.probe_down`, then a restart with backoff 1, 2, 4 … 10 min and `usage.probe_restarted`; the core alerts `usage-stale`; the setup checks (plan, tmux, the status-line file, `refreshInterval`, a refresh after the prompt); the §7.2 feed check waits up to USAGE_FRESH_MIN for the next sample (F5-J24 revised) | The record names the probe and the hard fail; the docs do not say whether `refreshInterval` refreshes `rate_limits` without a new response (verified, 2026-12-20) |
| J98 | The `unstick` job and the skeleton's relaunch cap (new, 2026-12-20) | [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine), [flow 5 §7.3, §9](flows/flow-05-jobs-and-runtimes.md#73-counting-rules), [flow 6 §9](flows/flow-06-landing.md#9-red-conflict-and-late-red), [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied | `core task unstick` creates a **new worker job** on the task's branch (its PR branch when it has one) whose first attempt has reason `unstick`; it is placed outside the launch-queue check (host placement and pool admission still apply) and is not counted; an investigator looks into the deaths of a task at its relaunch cap (F5-J140; the skeleton had none), and the driver's `unstick` clears `blocked: relaunch-cap` (`blocked → running`), the new job starting with no counted deaths. **Changed by F4-J33** (2026-12-22, judgment): every STOP that applies to the row and pacing hold it too | The final review: J80's "fresh attempt of the task's worker job" would have inherited the job's death count, and the skeleton had no exit from the cap |
| J99 | `dead` is read from the structured death signal (new, 2026-12-20) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules), [flow 5 §7](flows/flow-05-jobs-and-runtimes.md#7-deaths) | `judgment` — default applied | A `running` row is `dead` when its current attempt ended dead by a `death.classified` event; LIVE_STAMP_H and BRIEF_UPDATE_MIN are no death inputs (they existed because the experiment's orchestrator could not see its workers); the stale-brief alert stays; capacity counts a row live while its current attempt is `assigned`, `accepted` or `running` | The final review: flow 1's five-evidence test contradicted flow 5's death model |
| J100 | Token mint and revoke are intents with read-backs (new, 2026-12-20) | [flow 5 §2.2, §3.6, §3.9, §9](flows/flow-05-jobs-and-runtimes.md#39-github-tokens-per-job) | `judgment` — default applied | The core decides `token.mint_ordered` and `token.revoke_ordered`; the effect runner calls GitHub and records `token.minted` (fingerprint, expiry) and `token.revoked` (`outcome: revoked \| failed`) as **input** read-backs. `token.mint_ordered` is the sixth event of the dispatch transaction; `Assign` goes out once `token.minted` is recorded; a refresh is a new mint intent | The flow review: a random token's fingerprint and expiry cannot be recomputed by a replay, so `token.minted` as a decision would fail the replay test |
| J101 | The task's current job (new, 2026-12-20) | [flow 5 §1.1, §7.3, §10](flows/flow-05-jobs-and-runtimes.md#11-job-and-job-kinds), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules), [§1.1](05-glossary.md#11-taskstate) | `judgment` — default applied | The folded state keeps `task.current_job`, set by every `job.created` linked to the task except a `deaths`-mode investigator; "the task's current attempt" (the `dead` rule J99, capacity, the head-sha fence, the task view) means the current attempt of that job; an attempt of a job the pointer has left is not current, so its result or death is recorded, never applied | The flow review: after `unstick` (J98) a task has several jobs, and "the task's current attempt" had no single meaning |
| J102 | Job-stream usage samples (new, 2026-12-20) | [flow 5 §1.6, §3.1, §4.1, §7.1, §9](flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime), [§1.14](05-glossary.md#114-usage_state) | `judgment` — default applied (job streams as a second source `confirmed` 2026-12-20) | The adapter parses a `rate_limit_event` at the boundary into `UsageSample {source: JOB_STREAM, job_id, attempt}`; fixtures pin the parser per CLI version, since the `unifiedWindows` fields are undocumented; an event without both windows yields no sample, never an estimate; a job-stream sample renews freshness like a probe sample, and the probe stays; a window `status` other than `allowed` is an attested `usage` signal with its `resetsAt`, reported as a `LimitError` | Fixtures 2026-12-20 (claude 2.1.326): one `rate_limit_event` per run with both windows; the SDK types document only `status`, `resetsAt?`, `utilization?` |
| J103 | The CLI version floor and a run that waits on a limit (new, 2026-12-20) | [flow 5 §3.8, §4.1, §7.2, §9](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s), [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification) | `judgment` — default applied (the pin `confirmed` 2026-12-20) | The daemon reports `claude-cli` unavailable below 2.1.348; the adapter sets `CLAUDE_CODE_RETRY_WATCHDOG` and parses `system/api_retry` `usage_limit` into a `LimitError`; on the first `LimitError` the core records `usage.limit_hit` and kills the attempt (`attempt.kill_ordered {reason: usage-limit}`), cause `usage`, not counted, next attempt after the reset | A run waiting on a limit would hold its slot for up to a weekly window, and its `api_retry` events would keep the idle clock (J89) from firing |
| J104 | Embedded Postgres for tests and local development (new, 2026-12-20) | [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification), [D-f1 — Consequences](decisions/D-f1-state-store.md#consequences) | `judgment` — default applied | Tests and local development run Postgres from `postgresql_embedded` with bundled binaries, the server's major version, started by the test kit; production stays on the user's server (`confirmed`, G16) | Docker is not reachable in the WSL distro (Docker Desktop integration off; verified 2026-12-20), so the kickoff's "Postgres in Docker" cannot run |
| J105 | The `dev` credential mode (new, 2026-12-20) | [02-constraints.md — GitHub credentials](02-constraints.md#github-credentials), [flow 5 §3.9](flows/flow-05-jobs-and-runtimes.md#39-github-tokens-per-job) | `judgment` — default applied (the `dev` mode itself `confirmed` 2026-12-20, "gh token stand-in, App later") | In `dev` every mint records the user's `gh` token fingerprint, no expiry, permissions `dev`; the daemon serves it through the credential helper as in `app`; revocation reads back `skipped`; `core repo add` takes no installation id; the switch to `app` is an event. The per-job scope and 1 h expiry do not hold; the head-sha fence and the protected integration branch still apply | The confirmed answer names the two modes and the token's users; how mint, revoke and enrolment behave in `dev` follows from the token being the user's own |
| J106 | An attempt that ended while the stream was down (new, 2026-12-20) | [flow 5 §3.1, §3.4, §3.5, §9](flows/flow-05-jobs-and-runtimes.md#35-re-attach-protocol-vs-kill-and-relaunch-mwe-policy) | `judgment` — default applied (kill and relaunch for `running` attempts stays `confirmed`, batch 7) | `Register.finished` names each attempt whose process has ended and whose `Result` or `Death` is in the daemon's spool, unacked, with the `boot_id` and `seq` of that message; the core does not end such an attempt at the `Register` and applies the terminal message when the `Link` replay delivers it; the wait ends `core-restart`, not counted, when the next `Register` no longer names the attempt, or when the spool of that `boot_id` is committed through the named `seq` with no terminal message for it (input `host.spool_acked`); a `Register` that names the attempt again keeps waiting; an attempt in both `running` and `finished` gets its `KILL` and waits | The skeleton build review: with every `accepted` or `running` attempt ended at a `Register`, each drop of the stream threw away the jobs that ended during it, since the replayed `Result` reached an attempt that was no longer current; `crates/fc-domain/tests/hosts.rs` and `crates/fc-daemon/tests/daemon.rs` reproduce the loss and the fix |
| J107 | Which peaks size a class (new, 2026-12-20) | [flow 5 §1.3](flows/flow-05-jobs-and-runtimes.md#13-reservation), [§1.3](05-glossary.md#13-host_tags) | `judgment` — default applied (admission on the p90 of the last 20 peaks after 5 `confirmed`, J56) | A released reservation adds a peak to its class only when its attempt sent at least one `ResourceSample` (a `Reject` or a kill before the first sample adds none); the class keeps its last 20 peaks in release order (`State.class_peaks`); the size is the nearest-rank 90th percentile of each dimension on its own (5 peaks: the largest; 20: the 18th smallest); `could_ever_fit` uses the same size | J56 names the p90 and the window but not what counts as a sample; a zero peak from a run that never sampled would pull the size down; `crates/fc-domain/tests/admission.rs` |
| J108 | How the daemon samples an attempt (new, 2026-12-20) | [flow 5 §1.3, §3.1](flows/flow-05-jobs-and-runtimes.md#13-reservation), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) | `judgment` — default applied | Every `resource_sample_ms` (default 10 s, first sample one interval after the spawn) the daemon sums `/proc/<pid>/stat` over the attempt's process group: cores = (utime + stime + cutime + cstime) over the interval, RAM = resident pages; disk = the allocated blocks under the worktree, symlinks not followed; a `ResourceSample` is sent only when a dimension, in the core's units (milli-cores, MiB), passes the peak sent so far; the run and its result resume share one peak | Flow 5 names the message and its fields, not the method; sending every sample would add an event per attempt every 10 s for a value the core reduces to a maximum; `crates/fc-daemon/tests/sample.rs` (a spinning shell reads 0.7 to 1.3 cores), `crates/fc-core/tests/daemon_e2e.rs` (the scripted run's peak reaches `class_peaks`) |
| J109 | Clearing an alert (new, 2026-12-20) | [flow 5 §9](flows/flow-05-jobs-and-runtimes.md#9-event-catalogue), [flow 6 §11](flows/flow-06-landing.md#11-event-catalogue) | `judgment` — default applied | A decision `alert.cleared` carries the alert it ends and removes it from the state. The alert rule clears an alert whose kind stands for a condition (`usage-stale`, `unfittable`, `pr-red`, `pr-conflict`, `pr-queue-failed`, `pr-unreadable`, `integration-red`, `cleanup-kept`, `github-stale`) once the rule no longer wants that exact alert, the instance its `detail` names included; a new instance of the condition is raised again. `relaunch-cap` stands for a condition too since the investigator of deaths (F5-J145). `infra-requeues` and `host-rejected` report one occurrence and are never cleared by the core, but for those on a job without a task, and those on a host once it shows that they are over (narrowed by F6-J58). `AlertKind::clears` is an exhaustive match, so a new kind must choose | The live run of 2026-12-20: `usage-stale` "no sample" stayed in `core status` after 17 samples; the skeleton had `alert.raised` only. The smallest shape reuses the raise rule's own list of wanted alerts; `crates/fc-domain/tests/usage.rs`, `deaths.rs`, `unstick.rs`, `crates/fc-testkit/tests/skeleton.rs` |
| J110 | Instruction files above the worktree (new, 2026-12-20) | [flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s) | `judgment` — default applied (the loading behaviour is `verified`, docs and the live run) | `claude_args` passes `--settings {"claudeMdExcludes": [...]}` naming `CLAUDE.md`, `CLAUDE.local.md`, `.claude/CLAUDE.md`, `.claude/rules/**`, `AGENTS.md` and `.claude/AGENTS.md` in every ancestor of the worktree but the root; the usage probe's `settings.json` carries the same list for its folder. A work root outside `$HOME` was not taken as the fix: any ancestor can hold such a file, and the excludes hold wherever the work root is | Claude Code docs, memory page ("loads CLAUDE.md … from your current working directory and the directories above it"; `claudeMdExcludes` "at any settings layer"); settings page (`--settings` sits above user, project and local); the live run's probe dialog "Allow external CLAUDE.md file imports?", shown only for project-level files. Not yet observed in a live run: no `claude -p` run was spent on it |
| J111 | The start deadline of an attempt (new, 2026-12-20) | [flow 5 §7.5](flows/flow-05-jobs-and-runtimes.md#75-hung-runs), [flow 5 §9](flows/flow-05-jobs-and-runtimes.md#9-event-catalogue) | `judgment` — default applied | START_DEADLINE = 10 min after the `Accept`, or after the dispatch while there is none, counted from no earlier than the opening of the host's session of this core boot, which counts as at most 10 min after the `Accept`, the dispatch or that boot (F5-J91, issue 59, 2026-12-24), and only while the host is `online`; at the deadline the core records `death.classified {cause: runtime-dropped, attested_by: core, counted: false}`, releases and relaunches as for any infrastructure death (the next attempt may land on the same host), and raises the one-occurrence alert `start-deadline` on the host, once per job and host while it stands (F6-J58); five in a row raise `infra-requeues`; the fifth missed start in a row ends a job without a task as `failed` (F5-J62, issue 85, 2026-12-23), and an attempt without a token raises an alert on the token and not on the host (F5-J63); no `Kill` is sent, since a late `Started` is a stray and is killed (refusal 2). `Attempt.accepted_at` and `Host.session_opened_at` are new; `STATE_VERSION` 6 | The skeleton review (`.audit/skeleton.tsv`, 2026-12-20T15:35:58Z, open): an attempt whose daemon heartbeats but never starts it held its slot and reservation for ever; flow 5 §7.5 covered running attempts only. The Accept to Started gap is one spawn; the Assign to Accept gap includes the worktree fetch, hence 10 min. `crates/fc-domain/tests/start_deadline.rs` |
| J112 | The daemon-local MCP server as built (new, 2026-12-20) | [flow 5 §3.11](flows/flow-05-jobs-and-runtimes.md#311-the-daemon-local-mcp-server), [flow 5 §6](flows/flow-05-jobs-and-runtimes.md#6-the-brief-api) | `judgment` — default applied (the server `confirmed`, G17; local validation and `accepted, pending` F5-J17) | `factory-daemon mcp --socket <state>/mcp.sock --job <id> --attempt <n>` (a mode of the daemon binary, not a separate `factory-mcp` binary), named `factory` in the attempt's `mcp.json`; MCP over newline-delimited JSON-RPC with `initialize`, `ping`, `tools/list`, `tools/call`; the daemon checks the shape of `ops` and that it runs the attempt, spools a `BriefUpdate` with `request_id` `<boot_id>-<n>`, and waits up to 10 s for the core's `BriefUpdateReply`; no reply is `accepted, pending`, a late reply is dropped; the field and value checks stay in the core only (the daemon does not depend on `fc-domain`); `submit_result` is not built | The core side (`brief.updated`, `brief.update_refused`, the reply) existed in the skeleton; `crates/fc-daemon/tests/mcp.rs` (protocol, shape checks, pending, refused and accepted through a real daemon), `crates/fc-core/tests/daemon_e2e.rs` (a scripted runtime's `replace target_dirs` reaches the task's brief in the real core) |
| J113 | No MCP deny pattern in the worker profile (new, 2026-12-20) | [flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s) | `judgment` — default applied (the precedence and `dontAsk` behaviour `verified`, docs) | The worker profile pre-approves `mcp__factory__brief_update` and adds no `mcp__` deny pattern: under `dontAsk` with `--strict-mcp-config` every other MCP tool, claude.ai connectors included, is denied because it is not pre-approved; a blanket `mcp__*` deny would remove `brief_update` too | Claude Code docs, permissions page (2026-12-20): "Rules are evaluated in order: deny, then ask, then allow", "An allow rule can't carve an exception out of a deny rule", `dontAsk` "auto-denies every call that would otherwise prompt"; `crates/fc-core/tests/e2e.rs` pins the profile; not observed in a live `claude -p` run |
| J114 | The merge gate of factory-core (new, 2026-12-20) | [08-quality-gates.md](08-quality-gates.md) | `judgment` — default applied (the failures it answers `verified`, research F1–F3) | One required aggregate check, `gates`, on `pull_request` and `merge_group`, over every gate of `scripts/check.sh` (no light mode, no path filter); each gate runs in its own process and passes only by reaching its end | [research-puddle-quality-gates.md](research-puddle-quality-gates.md) F1 (light CI: ~657 of ~820 develop runs red), F2 (an `exit 0` skipped the other gates for 16 days), F3 (non-required mutants: 18 late reds) |
| J115 | Coverage and exclusion limits (new, 2026-12-20) | [08-quality-gates.md — Exclusions](08-quality-gates.md#exclusions) | `judgment` — default applied | Every added line covered; floors and a baseline that may only rise (`scripts/coverage-baseline.json`, 0.05-point wobble); at most 40 coverage exclusions and 40 mutant exclusions, each with a written reason, keyed by text or function, failing when stale | Research a10, a11, F5 (puddle's 1,036 exclusion rows, 185 of them reachable error paths) |
| J116 | The `review` job kind (new, 2026-12-20; built, #84) | [08-quality-gates.md — The review gate](08-quality-gates.md#the-review-gate) | **`confirmed`** for the MWE 2026-12-22 (the job; its details are `judgment`, F6-J15) | The core dispatches a read-only `review` job when a PR head changes; its typed result (`pass`, `notes`, `block` with findings) becomes the required `review` status on the head, and on the merge-queue commit when the queued head is the reviewed one. For the driver's own pull requests the coordinating session runs the review and posts the status with `scripts/post-review-status.sh` | Research b1, b2, F6 (both prose-only reviews faded; the one deep review found a high-severity bypass every mechanical gate passed) |
| J117 | Who may post a required status (new, 2026-12-20; settled for the MWE 2026-12-22) | [08-quality-gates.md — The review gate](08-quality-gates.md#the-review-gate), [flow 6 §3.2](flows/flow-06-landing.md#32-who-can-post-the-review-status-mwe) | **`confirmed`** 2026-12-22: the MWE leaves `review` unpinned, and the user accepted the risk (F6-J16) | **For the MWE:** `review` stays unpinned, so that the driver can post it for its own PRs while the core is down. The core arms a factory PR only on its own recorded verdict. **Remaining risk:** GitHub accepts a forged `review`, so a PR that is queued by something other than the core can merge without a review. **The proposal, for after the MWE:** pin `gates` to GitHub Actions (`integration_id` 15368, as puddle's ruleset does) and `review` to the factory's GitHub App once the App posts it, so a workflow a PR edits cannot post a passing `review` | Puddle's develop ruleset pins `linux (all gates)` to 15368 (`gh api`, 2026-12-20); a PR can change the workflow that its own `GITHUB_TOKEN` runs |
| J118 | Advisories on a pull request (new, 2026-12-20) | [08-quality-gates.md — The gates](08-quality-gates.md#the-gates) | `judgment` — default applied | `deny` checks advisories only when `Cargo.lock` changed since the base; the nightly job checks every dependency and opens an issue | Research a7: puddle kept advisories off develop PRs because "a new advisory fails every pull request at once", and they escaped three times before lock-file PRs ran them |
| J119 | How mutants are judged (new, 2026-12-20) | [08-quality-gates.md — mutants](08-quality-gates.md#mutants) | `judgment` — default applied | Every mutant on a changed line, in the PR and in the merge queue, judged by the mutated package's own tests (`test_workspace = false`); a survivor or a timeout fails; nextest kills a runaway test at 60 s so an endless loop counts as caught | Research a12, F3; the 2026-12-20 timeout of `delete ! in settle` |
| J120 | The lint policy (new, 2026-12-20) | [08-quality-gates.md — clippy](08-quality-gates.md#clippy) | `judgment` — default applied | `pedantic` plus puddle's restriction set and `wildcard_enum_match_arm`, at `-D warnings`; `unwrap` and `expect` only in tests; `missing_errors_doc` and `missing_panics_doc` off; suppression only by `#[expect(lint, reason)]`; `fc-proto` (generated) keeps its own lints | Research a4, b3; the 2026-12-20 census: 0 `unwrap` and about 25 `expect` in production code |
| J121 | The ruleset the core applies (new, 2026-12-20) | [flow 6 §3](flows/flow-06-landing.md#3-required-checks-and-the-merge-queue-s), [08-quality-gates.md](08-quality-gates.md#the-required-checks) | `judgment` — default applied | `apply_settings` converges the `factory` ruleset: it adds each missing rule (code scanning with CodeQL at `high_or_higher` among them) and each configured check, and keeps the rules and checks already there; `required_checks` defaults to `gates` and `review`. The read-back does not yet record the code-scanning rule | Puddle's develop ruleset (research, live facts); `crates/fc-github/tests/http.rs` pins the create, merge and no-op paths |
| J122 | The nightly coverage baseline (new, 2026-12-20) | [08-quality-gates.md — Scheduled gates](08-quality-gates.md#scheduled-gates) | `judgment` — default applied | The nightly run names a baseline that can rise in its summary, and stays green (until 2026-12-26 the job was red). It does not open a pull request: a pull request opened with `GITHUB_TOKEN` runs no workflow, so its `gates` would never report | GitHub Actions docs (events triggered by `GITHUB_TOKEN` start no new workflow run); puddle used a GitHub App for its bot PRs (research a10) |
| J123 | The cap on a result's `follow_ups` (new, 2026-12-21) | [flow 5 §5.2](flows/flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload) | `judgment` — default applied | `MAX_FOLLOW_UPS` = 20. A result with more entries is refused (`result.refused`, refusal `schema`), which is an `invalid-result` death; the result schema says `maxItems: 20`, so the runtime's own check refuses it first | Review of pull request 4, finding B2: 10,000 entries made one pass of 10,001 decisions, the fixpoint assert panicked the writer and the daemon's replay of the same `Result` crashed every restart. No worker of puddle filed more than a handful of follow-ups in one result; 20 leaves room |
| J124 | An input the core cannot apply is recorded as refused (new, 2026-12-21) | [flow 5 §9](flows/flow-05-jobs-and-runtimes.md#9-event-catalogue), [ARCHITECTURE.md](../ARCHITECTURE.md) | `judgment` — default applied | A pass that makes more than 10,000 decisions ends as `Unsettled` and never panics, once the defaults that made it too large are taken back (F2-J94). When that pass is the input's own, the store rolls it back and records `input.refused` under the input's actor and idempotency key, so a daemon's replay of the message is a duplicate. One `input-refused` alert names the input and the reason. A refused periodic tick is tried again after `TICK_S`. A daemon message that cannot become an input is recorded the same way. If the refusal's own pass does not settle, the core stops as before: the state settles on no input, which is a rule defect. An input whose preceding tick is the pass that does not settle is not refused: see J131 | Review of pull request 4, findings B2 and S2. The alternative, a panic, loops: the unacked message is replayed after every restart |
| J125 | Auto-merge is not pinned to a head (new, 2026-12-21) | [flow 6 §5](flows/flow-06-landing.md#5-arming-and-the-merge-queue) | `judgment` — default applied | The landing record keeps the head of `lander.armed`; a PR is `armed` only while that is its head. The observation carries only whether auto-merge is on (`gh.pr_observed` v2). The core disarms (`lander.disarm_requested` → dequeue and disable → `lander.disarmed`) when the head moved, when a live attempt holds the PR, or when auto-merge is on without the core's arm, and arms no head while auto-merge is still on. The file fake keeps auto-merge on across a push | Review of pull request 4, finding B1. GitHub docs, "Automatically merging a pull request": auto-merge is disabled only when someone without write access pushes. The adapter inferred a pin from the observed head, so a new head became `armed` with no pre-check. Residual: a pushed head whose checks pass before the core's next observation can merge ([issue 13](https://github.com/PuddleHQ/factory-core/issues/13)) |
| J126 | A limit signal with no reset time (new, 2026-12-21) | [flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s) | `judgment` — default applied | `runtime.limit_error` v2 has an optional `reset_at`. Without one the core orders the `usage-limit` kill and records no `usage.limit_hit` at the signal. How that kill's death is classified was the feed check of §7.2 and is now J132 | Review of pull request 4, finding S2: the conversion refused the message, the session ended with no ack, and the daemon replayed it for ever. Killing matches J103's reason (the run waits on the limit); the pool is left alone because a `stop` needs an end time |
| J127 | Who resolves an attempt's base (new, 2026-12-21) | [flow 5 §3.10](flows/flow-05-jobs-and-runtimes.md#310-worktrees) | `judgment` — default applied | `Assign.worktree` names the integration branch (`base_branch`); the daemon resolves its remote head at the fetch for the worktree and reports it in `Started.base_sha`, which is recorded. The core no longer reads the branch head from GitHub when it sends an `Assign` | Review of pull request 4, finding S3: the read was not recorded, and when it failed (rate-limit backoff) the `Assign` went out with `base_sha` "" and the daemon rejected it `worktree-failed`. The other way out, a recorded read that the `Assign` waits for, needs a new event, a new intent and an effect for a value the daemon already has. `GitHub::branch_head` has no caller left in the product ([issue 12](https://github.com/PuddleHQ/factory-core/issues/12)) |
| J128 | What a coverage exclusion row excuses (new, 2026-12-21) | [08-quality-gates.md — Exclusions](08-quality-gates.md#exclusions) | `judgment` — default applied | A row is `file`, enclosing `fn`, line text, reason, and excuses one uncovered line. An added `crates/*/src/` file that defines a function and has no coverage record fails. The self-test of `check.sh` requires the `ci` set plus `mutants` to equal the `all` set | Review of pull request 4, finding S7: a row keyed on `}` or `return false;` excused every uncovered line of that text in its file, and a file no test binary compiled had 0 measured lines and passed. The 19 rows became 26, under the cap of 40 |
| J129 | What a racy coverage exclusion excuses (new, 2026-12-21) | [08-quality-gates.md — Exclusions](08-quality-gates.md#exclusions) | `judgment` — default applied | A row whose reason starts with `racy: ` passes whether its line is covered or not, so it must match exactly one line of the source by function and text, and it excuses only that line. A racy row that matches two lines fails, one that matches none is stale, and a second row for one line is stale. A racy line that shares its text with another line of its function carries a trailing comment | Re-review of pull request 4, G1: a racy row was never stale, so in a run where the race covered its line the row was spare, and a new uncovered line with the same function and text passed on it. Eight of the eleven racy lines got a comment. A key on the lines before and after was the other way; it cannot tell the closing `}` of `run` from an inner one |
| J130 | What ties CI to the gate set (new, 2026-12-21) | [08-quality-gates.md — The required checks](08-quality-gates.md#the-required-checks) | `judgment` — default applied | `scripts/ci-workflow.py`, in the `selftest` gate, fails unless every YAML file under `.github` equals the pinned structure in `scripts/ci-expected.json`, `gates` needs every other job, and the gates that the table of docs/08 marks `CI` are the `all` set of `check.sh`. The table is the pinned list of gates. A gate passes only by reaching `end_of_gate`, its last statement. The coverage gate reads only a test run that recorded the HEAD and tree hash it stands on | Re-review of pull request 4, G2 to G4 and G6: a `return 0` halfway through a gate passed; a failing `git diff` emptied the mutants scope; nothing tied the workflow to the script; a stale test run fed the coverage gate. Not covered: a change that removes a gate from the script and from the table at once, which shows in the diff of docs/08 for the review gate |
| J131 | An input behind a tick that does not settle (new, 2026-12-21) | [ARCHITECTURE.md](../ARCHITECTURE.md), [flow 5 §9](flows/flow-05-jobs-and-runtimes.md#9-event-catalogue) | `judgment` — default applied | The writer records a `tick.clock` in front of every input. When that tick's pass does not settle, the fault is the state's at that time (a time-triggered rule), not the input's. The store records nothing, leaves the input's key free and returns `TickUnsettled`; the writer stops the core with exit 70, as it does when a refusal's own pass does not settle. The daemon's message stays unacked in its spool and an operator's key stays unused, so both are recorded after the rule is fixed. A periodic tick that does not settle is still recorded as a refused `tick.clock` with its alert (J124) | Re-review of pull request 4, R1: with a rule fault on the tick, every later input was recorded as `input.refused` under its key and acked; results, deaths and operator commands were gone for good. The other way out, answering each caller "not recorded" while the core stays up, needs every submitter (host link, operator API, effect runner, poller) to tell that answer from a stopped writer; stopping is the path J88 already has |
| J132 | The death of a `usage-limit` kill with no reset time (new, 2026-12-21) | [flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s), [flow 5 §7.1](flows/flow-05-jobs-and-runtimes.md#71-causes) | `judgment` — default applied | When the core ordered the `usage-limit` kill and the daemon's `Death` says `usage` with no reset time, the core attests the death like its other kills (`core-restart`, `cancelled`, `budget-exceeded`): cause `usage`, `attested_by: core`, not counted. `usage.limit_hit` stops the pool until the death plus `LIMIT_RESET_DEFAULT` = 1 h, and the task waits as long. A `usage` death the core did not order stays unattested and counts | Re-review of pull request 4, R4: the death fell into the feed check, and a sample under the stop line made it `unknown` and counted, though the core itself had killed the run on the runtime's limit signal. 1 h is a middle: the feed takes over when it shows a window at the line, a limit the feed cannot see costs one launch an hour, and a pool held for the whole 5 h window would idle the factory when the feed already shows room. A recorded `limit_hit` outranks a fresh sample, so the default is also the longest wrong stop |
| J133 | What a branch name may be (new, 2026-12-21) | [flow 6 §1](flows/flow-06-landing.md#1-objects) | `judgment` — default applied | One rule, `fc_proto::branch::check`, at both ends: `core repo add` refuses an integration branch that breaks it, and the daemon refuses a command whose `branch` or `base_branch` breaks it. The rule is `git check-ref-format --branch`, plus three refusals of names git takes: longer than 255 bytes (a ref is a file name), `@` (git reads it as HEAD), and any of the characters a shell reads wherever they stand (``| & ; < > ( ) $ ` " '``). Job and task ids keep the narrow alphabet, because they become path segments and part of the credential helper's shell command | Re-review of pull request 4, R5: the daemon took only letters, digits, `-`, `_`, `.` and `/`, the core checked nothing, so a repo enrolled on `release+1` got a `Reject` for every `Assign`. The daemon passes a branch to git as an argument and to no shell today; the shell characters are refused so that a later use in a command line is not an injection. `crates/fc-proto/tests/branch.rs` holds the rule against the real `git check-ref-format` |

### Reversible judgments applied as defaults

Per the user's own principle — reversible choices in this design proceed on a default
and are corrected afterwards; the factory's own default gate is stricter since
2026-12-22 (hands-off permanent, confirmed 2026-12-19; [§1.8](05-glossary.md#18-reversibility)) — these
judgments are **applied now as defaults**. They are shown to the user for review;
they do not block flow 1 or flow 2. Each can be reversed by editing the cited
section.

Since the defaults review (2026-12-19) every earlier item on this list is
confirmed except J42; J67 and J77 were confirmed on 2026-12-20. The list is now:

- **J42** — a regression fix row links its goal through `regression_of`; P0 if develop is red, else P1; "fix fails" = the exit check re-run fails or the row is dropped.
- **J68** — a late red on a closed goal's PR makes one `regression_of` row that also carries `late_red_of`; dedupe on both links.
- **J69** — every job has a `job_id` and optional task link; reservations and claims keyed (job_id, attempt); released on host loss, not on the lease; `suspect` hosts get no placements.
- **J71** — the event log is an append-only table; the board, queue and decision views are projections.
- **J72** — goals get their own id prefix, `GL-<n>` (F11-J1).
- **J73** — a dependency cycle is refused; its members are ineligible and reported.
- **J74** — the reserve also covers the user's interactive build sessions on the same account.
- **J75** — `focus` user-only; TURN_BUDGET 50–100 and RESULT_RESUME_MAX_TOKENS 50k–200k in the driver's bounds table; the driver's decision right was widened and confirmed 2026-12-22, `fundamental` and irreversible decisions excepted.
- **J76** — the source declares goal or maintenance as a structured field; at import a milestone without a goal goes to the unassigned list.
- **J78** — attested death causes come from structured signals (`usage`, `host-lost`, `runtime-dropped`, `network`, `core-restart`); no log scanning.
- **J79** — fixers and `red`-mode investigators are `fix_of` rows on the original task's PR branch; rounds counted per PR across all its heads (J11); one non-terminal fixer row per PR head.
- **J80** — stuck tasks: red PR → fixer row; a PR closed unmerged by a non-core actor → fresh requeue, not counted; skeleton → the driver's logged `unstick`.
- **J81** — a daemon `Reject` is not a death: re-place and alert.
- **J82** — the core stamps a brief's system fields; per-job briefs in comparison mode.
- **J83** — one spool per daemon, sequenced per `boot_id`; one token per job, minted per attempt.
- **J84** — merge-queue fallback (direct API merge of an up-to-date head); the landing STOP disarms and re-arms.
- **J85** — event store shape: one `events` table, same-transaction projections, upcasters, idempotency keys.
- **J86** — the skeleton's CLI commands.
- **J87** — event-driven reconcile plus a 15 s tick; minimal flow 4 (the skeleton's; flow 4 replaces it in the MWE).
- **J88** — core restart order (minimal flow 8; flow 8 extends it in the MWE).
- **J89** — hung runs: RUN_IDLE_MIN 20 min, paused while a tool call is open (confirmed 2026-12-20), 3 h worker wall clock, cause `unknown`.
- **J90** — the deliberate usage-limit hit procedure; the feed check only ever turns `unknown` into `usage`.
- **J91** — TLS end to end on the daemon stream.
- **J92** — the skeleton setup checklist.
- **J93** — event and branch naming (`death.classified`, `task.pr_linked`, `pr.head_attested`, the configured integration branch).
- **J94** — `waiting-on-pr` for any PR in `prs`.
- **J95** — the core's own token also has `contents:write` (enabling auto-merge, the fallback direct API merge); verified at setup.
- **J96** — the landing STOP holds all arming and merging, P0 fixer PRs included; fixer jobs keep running.
- **J97** — the usage probe's daemon side: the probe host, the refresh and ship rules, restart with backoff, the setup checks, the feed check's wait.
- **J98** — `unstick` creates a new worker job (attempt reason `unstick`, outside the launch-queue check, not counted); in the skeleton it also clears `blocked: relaunch-cap`.
- **J99** — `dead` is read from the attempt's structured death signal; no stamp or brief-age death inputs.
- **J100** — token mint and revoke are decision intents; `token.minted` and `token.revoked` are input read-backs.
- **J101** — `task.current_job` points at the task's newest job (not a `deaths`-mode investigator); the task's current attempt is that job's current attempt.
- **J102** — job-stream `rate_limit_event` windows become `usage.sampled` (source `job-stream`), renew freshness, and a window not `allowed` is a `LimitError`.
- **J103** — `claude-cli` is unavailable below 2.1.348; a run that waits on a limit is killed with cause `usage`.
- **J104** — embedded Postgres (`postgresql_embedded`, bundled) for tests and local development; production on the user's server.
- **J105** — the `dev` credential mode: the user's `gh` token for every mint, no expiry, revocation skipped, no installation id; the head-sha fence still applies.
- **J106** — a `Register` names the attempts that ended with their `Result` or `Death` still spooled; the core waits for that message instead of relaunching, until the next `Register` drops the attempt or the spool is acked past the named `seq`.
- **J107** — a peak counts only with a resource sample; the last 20 releases per class; nearest-rank p90 per dimension.
- **J108** — the daemon samples the process group from `/proc` and the worktree's disk every 10 s and sends a sample only when it raises the peak.
- **J109** — `alert.cleared` ends a condition alert once the alert rule no longer wants it; one-occurrence alerts stay.
- **J110** — the daemon excludes every instruction file above the worktree (and above the probe folder) with `claudeMdExcludes` through `--settings`.
- **J111** — an `assigned` or `accepted` attempt its online host has not started 10 min after its Accept (or dispatch) dies `runtime-dropped`, uncounted, with one `start-deadline` alert per job and host; the fifth in a row fails a job without a task (F5-J62); a host that registers without end holds it off by at most 10 min (F5-J91).
- **J112** — `brief_update` through `factory-daemon mcp`: shape and attempt checked by the daemon, fields by the core, whose verdict the call waits 10 s for, else `accepted, pending`.
- **J113** — the worker profile allows `mcp__factory__brief_update` and denies no MCP pattern; `dontAsk` denies every other MCP tool.
- **J114** — one required `gates` check over every gate, on `pull_request` and `merge_group`; no light mode.
- **J115** — every added line covered; floors and a baseline that may only rise; 40 coverage and 40 mutant exclusions at most, each with a reason.
- **J118** — advisories block a PR only when it changes `Cargo.lock`; the nightly run checks the rest.
- **J119** — mutants on changed lines in the PR and the queue, judged by the mutated package's tests; survivors and timeouts fail.
- **J120** — pedantic plus a restriction set at `-D warnings`; `#[expect(lint, reason)]` only.
- **J121** — `apply_settings` converges the ruleset (code scanning included); `required_checks` defaults to `gates` and `review`.
- **J122** — a coverage baseline that can rise is in the summary of the nightly run, which stays green.
- **J123** — a result carries at most 20 `follow_ups`; more is a `schema` refusal.
- **J128** — a coverage exclusion row names its function and excuses one line; a source file with functions and no coverage record fails.
- **J129** — a racy coverage exclusion matches exactly one source line and excuses only that line.
- **J130** — `ci-workflow.py` holds `ci.yml`, `check.sh` and the gates table of docs/08 together; a gate passes only by reaching `end_of_gate`; coverage reads only a test run of its own tree.
- **J127** — the daemon resolves the integration branch's head for a new worktree and reports it in `Started`; the core reads no base from GitHub.
- **J126** — a limit signal with no reset time kills the run.
- **J132** — the core attests the death of its own `usage-limit` kill: `usage`, not counted, and the pool stops for 1 h when no reset time is known.
- **J133** — a branch name is what `git check-ref-format --branch` takes, at most 255 bytes, not `@`, with no character a shell reads; `core repo add` and the daemon apply the same check.
- **J125** — GitHub pins auto-merge to no head: the record keeps the armed head, and the core disarms on a new head, on a live attempt, or on an auto-merge it did not arm.
- **J124** — an input whose pass does not settle, or a daemon message that cannot be read, is recorded as `input.refused` under its key and alerts once; the core does not panic on an input.
- **J131** — an input whose preceding tick does not settle is not recorded and its key stays free; the core stops, and the input is recorded after the rule is fixed.

Withdrawn or superseded, not applied: **J21** (DEFAULT_AFTER_H 24 h — withdrawn,
round 8: no waiting period before a default), **J27** (superseded,
round 7b: the planner re-plans a failed goal), **J16** (superseded 2026-12-19:
STALE_BLOCKED_H per reason, confirmed) and **J49** (superseded 2026-12-19: the
SvelteKit static SPA, confirmed). **J44** is now confirmed (G31) and **J53**
confirmed (round 12), so neither is listed above. **J67**, **J70** and **J77** were
confirmed 2026-12-20. **J52** (the MWE cuts) is closed: its fixed-concurrency cut
was overridden and its no-adoption cut replaced by confirmed decisions (gap closing
batches 1 and 7), and the user's answers of 2026-12-22 settled the other three
([04-strategy.md](04-strategy.md#steps), step 2).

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
remaining unconfirmed parts are the judgments listed
[above](#reversible-judgments-applied-as-defaults) and the proposal J52. The list keeps every number and states, in one line, how it was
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
  input as feedback issues on factory-core (evidence + dedupe; the batch-5 daily
  cap was removed in the defaults review, J61) ingested once a day in one batch by a
  factory-factory generator; autonomous posts only to repos configured as
  own; rollback by probation until N (3) job results and one landed PR, any
  health failure or failed reconciliation rolls back, no time limit; mechanics
  J61, J62 ([06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).
- ~~**G29. Canary mechanism**~~ — **resolved 2026-12-19** (round 8d and batch 7,
  confirmed): v1 = regression tests, the release gate and one-step rollback; the
  automatic-rollback signal is probation (G28). The replay-diff tool is planned
  later work by the round-8d decision ("build the diff later"), not a gap.
- ~~**G30. Usage coupling between instances**~~ — **resolved 2026-12-19**
  (closed by confirmed decisions): each instance reads usage from its own
  daemons; accepted risk with damped pacing (J46); the stale-feed rule was J55,
  replaced 2026-12-20 by the usage probe's hard fail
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
  then an unrecognised exit is checked against the usage feed and otherwise
  counts as an unknown-cause death (confirmed 2026-12-19, walking-skeleton
  design points; it supersedes J58's "infrastructure until known").
- ~~**G35. Driver handover criterion**~~ — **resolved 2026-12-19** (batch 6,
  confirmed): a 7-day unattended run — ≥ 10 factory-core PRs merged with no human
  action, ≥ 1 goal closed by its exit check, ≥ 1 usage stop resumed
  automatically, zero driver `unstick` actions; driver bug-fix PRs do not reset
  the count ([06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).
- ~~**G36. Driver bounds**~~ — **resolved 2026-12-19** (batch 6, confirmed): a
  bounds table; `stop`, `usage`, the reserve and `release_go` (removed
  2026-12-20, J70) user-only; own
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

### Round 9, the defaults review, the review fixes and the skeleton points, 2026-12-19

Confirmed by the user (full wording in `STATUS.md`) and applied inline with
labels in the glossary, flow 1, the building blocks, the constraints, the
context, the strategy, D-rt and D-f1:

- **Round 9** (recorded 2026-12-19, applied in this pass). No immediate tier;
  tasks without a goal form the **maintenance lane** (the name replaces
  "upkeep lane"); inside it broken work, `high`/`critical` security findings and
  small work outrank goal work, and the rest sorts by priority alongside goal
  work; non-maintenance work, including the user's own requests, becomes or
  joins a goal in the current or next milestone. Security: severity decides.
  J37 replaced, J39 resolved, J32 revised.
- **Defaults review.** Accepted as-is and now `confirmed` 2026-12-19 (defaults
  review): J10–J14, J17–J20, J22–J25, J33, J35, J36, J38, J40; J26, J28–J31, J34,
  J43, J48, J63; J7, J46, J51, J55–J59; J3, J54, J65, J66; J41, the credentials
  part of J15, J32, J45, J47, J50, J60, J62. Changed: J15 (a structured undo plan
  replaces the rollback command), J64 (the core waits while Postgres is down),
  J4 (each generator has its own cadence and priority, plus a dry-queue run;
  output in the filler band unless the outranking set or the user raises it),
  J61 (no daily issue cap; one batch ingest per day). J42 stays a judgment.
- **Walking-skeleton design points.** A GitHub App owned by the user; per-job
  short-lived installation tokens, only to push the job's branch; the core opens
  and updates PRs from the daemon's branch report; no long-lived GitHub
  credentials on hosts ([02-constraints.md](02-constraints.md#github-credentials)). The
  minimal lander uses the GitHub merge queue with auto-merge and reads merges
  back from GitHub. Tasks are inserted with `core task add`, recorded as an
  event. Unknown-cause deaths count toward RELAUNCH_MAX; only attested
  infrastructure causes do not; until G33's shape is known an unrecognised exit
  is checked against the usage feed first (J58 partly superseded).
- **Review fixes** (consistency review, 2026-12-19). Knob writers are the user
  and the driver within its bounds table; driver PRs land through the lander
  (superseded 2026-12-22 by F8-J10: straight into the merge queue);
  reservations released on host loss, not on the lease (J69); death causes from
  structured signals, never a log scan (J78); `claude -p` results as
  `structured_output`, OpenCode's through `submit_result`, normalised by the
  daemon; `decay_flag_n` 5 confirmed at §1.8; the code gate per build step in
  the introduction; the [release gate](06-building-blocks.md#release-gate)
  defined once; briefs updated in the store, not committed; one redesign shape
  (J67); one row for a late red on a closed goal (J68); rowless jobs keyed by
  job id (J69); pacing versus the per-pool stop line; backoff on every
  infrastructure requeue; driver bounds and override right (J75); `release_go`
  folding proposed (J70, not applied); unnumbered judgments registered (J71–J74).

New judgments J67–J78 (J70 a proposal, not applied).

### Flow 5/6 cross-check and the skeleton specification, 2026-12-20

Decisions confirmed by the user on 2026-12-20 (full wording in `STATUS.md`,
"Flow 5/6 cross-check decisions") and applied inline with labels in flows 1,
5 and 6, the glossary, the building blocks, the constraints, the strategy,
D-rt and D-f1:

- **A:** each fixer is a separate P0 task row linked by `fix_of`; flow 5's
  "fixer jobs of the same task" is gone (details J79).
- **B:** the factory clears stuck tasks itself; the user is not in the loop
  (the rules J80, proposed in STATUS, stay a judgment).
- **C:** a landing hold is a STOP with scope `landing` (§1.6; flow 6 P5).
- **D:** job tokens `contents:write`, plus `workflows` only for a footprint
  that declares `.github/workflows`; the core's token `pull_requests:write`,
  `administration`, `actions:write`, `checks:read`; 1 h, one repo (verified).
- **E:** the unattended-red-PR test is "no live attempt holds the PR"; the
  UNATTENDED_* time windows are dropped.
- **F:** the automatic conflict re-land is v1; in the MWE a conflict is a fixer
  round.
- Secrets encrypted in Postgres, the key a systemd credential; the factory-core
  repo public in a user-owned organization (merge-queue eligibility checked at
  setup, fallback J84).

Cross-check fixes applied as consistency edits: flow 5's "STATUS wins" notes
removed (the docs now agree); death causes renamed to J78's (`usage`,
`runtime-dropped`, `core-restart`; `host-rejected` and `runtime-parse` removed,
J81); the relaunch cap is the third counted death everywhere; the checkpoint is
the typed `outcome: checkpoint` everywhere; `waiting-on-pr` for any PR (J94);
the lander described without a "remote check" lane; `load_ceiling_pct` as the
one host-property name; one spool per daemon and one token per job (J83); the
integration branch from repo config (J93). The skeleton holes a–h are closed as
J85–J92 in [04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification)
and [D-f1](decisions/D-f1-state-store.md#event-store-shape).

New judgments J79–J94.

### Conflicts from the 12-19 pass and the follow-ups, 2026-12-20

Confirmed by the user on 2026-12-20 (full wording in `STATUS.md`, "Conflicts
from the 12-19 pass") and applied inline with labels:

- **J67 confirmed:** follow-ups of a redesign are created when the decision is
  answered; this supersedes round 2's "follow-up at once".
- **J77 confirmed:** only maintenance-lane tasks outrank goal work; a small task
  linked to a goal sorts by the normal order inside its goal.
- **J70 confirmed:** the `release_go` knob is removed from §1.6, the driver's
  bounds table, the user contract and the release gate. The GitHub
  release-environment approval is the only go; the factory prepares releases
  whenever the release conditions hold (the condition list is kept as a fixed
  precondition of the release action).
- **J32 resolved:** round 9 governs (no user or imported row declares a
  milestone without a goal). The defaults review accepted only the refusals it
  showed, which round 9 keeps.

Follow-up edits: the 12-12 usage-feed lag is now "about 5.5 h" with its source
cited (puddle-workspace `.scratch/watchdog/log` and `headless.log`; verified
in the 2026-12-19 survey); J11's wording now says rounds are counted per PR
across all its heads. New judgments **J95** (the core's token also gets
`contents:write`, verified at setup) and **J96** (the landing STOP holds P0
fixer PRs too; fixer jobs keep running).

### Usage probe and the final review of flows 1, 5 and 6, 2026-12-20

**Usage feed: probe only, hard fail** (confirmed by the user, `STATUS.md`
2026-12-20). The feed comes only from a usage probe: a host daemon supervises
an interactive `claude` session in tmux whose status line writes
`~/.claude/usage.json`, prompts it every 10 min, ships each sample as
`usage.sampled`, and restarts a dead probe. No fresh sample within 2 × N makes
the subscription pool `stale`: no new launches there, P0 included; running
jobs continue; the user is alerted; local pools are unaffected; no
estimation. **J55 is superseded.** Applied to §1.14, flow 5 §1.6/§3.1/§7.2/§9,
the building blocks, the skeleton specification and setup checklist, 03-context
and D-rt. The daemon-side details are **J97**.

**Final-review fixes** (applied with labels):

- `dead` is the current attempt's structured death signal; LIVE_STAMP_H and
  BRIEF_UPDATE_MIN are history (**J99**).
- `unstick` creates a new worker job with attempt reason `unstick`, and clears
  the skeleton's relaunch cap (**J98**; J80 updated).
- The core stamps the attested head sha in the brief (flow 1 §2, §4; J82).
- Import rows leave the unassigned list by a goal or the maintenance mark
  (flow 1 §7, refusal 26; §1.18).
- A closed-unmerged PR raises no alert (flow 6 §11, §14; J80).
- Token refresh "before each push, and whenever under 10 min remain"
  everywhere (F5-J15); revocation is best effort and the head-sha fence is the
  guarantee (F5-J13).
- Host-lost silence counts only the core's uptime since its current boot
  (F5-J6, as J88).
- `tick.clock` carries `trigger`; `repo.enrolled` carries `installation_id`;
  the skeleton holes are J85–J92 everywhere.

New judgments J97–J99.

### Flow review and the code gate, 2026-12-20

The user reviewed flows 1, 5 and 6 with J79–J99 in the build kickoff session
and opened the code gate ("yes, pin 2.1.348 or newer, flows are review so
proceed"; `STATUS.md` 2026-12-20, "Flow review, first cards" to "Code gate
opened"). Applied with labels:

- **J89 revised** (confirmed, "Pause idle clock in tool calls"): the idle
  clock does not run while a tool call is open; only the wall clock applies.
  The daemon reports `runtime.tool_result` so the core can pair calls by
  `tool_use_id`.
- **J100:** token mint and revoke are decision intents; `token.minted` and
  `token.revoked` are input read-backs, since a replay cannot recompute a
  random token's fingerprint.
- **J101:** `task.current_job` points at the task's newest job, so "the
  task's current attempt" in flow 1's `dead` rule (J99) and in flow 5 means
  that job's current attempt.
- **The `claude -p` adapter, corrected by the setup checks** (verified
  2026-12-20, `STATUS.md` "`claude -p` setup checks" and "findings checked";
  flow 5 §4.1, §8.2): the resolved binary is exec'd;
  `--setting-sources project,local` keeps the user's hooks, plugins and
  skills out; stdin lines carry `parent_tool_use_id: null`, and stdin is
  closed after the wanted `result`; a missing `structured_output` is no
  valid result whatever the subtype; usage is counted once per `message.id`.
  **F5-J18 revised:** `--tools` sets the built-in tool set, `--allowedTools`
  only pre-approves, unwanted MCP tools are denied by pattern, and read-only
  `Bash` always runs, so a tool profile is no read boundary.
- **Job streams feed the usage pool** (confirmed, "if the runs actually
  returned the windows we should just use them"): a run's `rate_limit_event`
  windows are a second `usage.sampled` source beside the probe;
  `usage.sampled` gets `source`. This revises flow 5 §1.6 ("job runs carry no
  usage") and J97's single source. The details are **J102**.
- **Claude Code pinned at 2.1.348 or newer** on work hosts (confirmed; the
  work host runs 2.1.353, verified). The documented `system/api_retry`
  `usage_limit {resets_at, rate_limit_type?}` event, emitted with
  `CLAUDE_CODE_RETRY_WATCHDOG`, is G33's limit shape; the deliberate limit
  hit confirms it. Setup checklist: item 1 done (`PuddleHQ/factory-core`,
  public, integration branch `master`), items 7 and 8 verified. **J103:** the
  version floor, and a run that waits on a limit is killed with cause
  `usage`.
- **J104:** Docker is not reachable on the work host, so tests and local
  development run embedded Postgres; production stays on the user's server.
- **The `dev` credential mode** (confirmed, "gh token stand-in, App later"):
  the user's `gh` token for the core and, through the credential helper, the
  local daemon, only until the App exists. How mint, revoke and enrolment
  behave in `dev` is **J105**.

### MWE prep, 2026-12-20

Pieces of the MWE that need none of the undrawn flows 2, 4, 8 and 11,
built on branch `skeleton` after the first live run
([skeleton-run-2026-12-20.md](skeleton-run-2026-12-20.md)). Applied with labels:

- **J107:** a release with no resource sample adds no peak; the last 20 releases of a class are kept in the state; the size is the nearest-rank p90 per dimension. `STATE_VERSION` 5.
- **J108:** the daemon samples the attempt's process group and worktree every 10 s and sends only a new peak; the walking skeleton had the message and its fold but no sender.
- **J109:** `alert.cleared` removes a condition alert once its instance ends, so `usage-stale` goes away after a fresh sample (the live run's open item); one-occurrence alerts stay.
- **J110:** jobs and the probe pass `claudeMdExcludes` for the files of every ancestor directory, so a worktree under `$HOME` no longer reads `~/.claude/CLAUDE.md` (the live run's open item); not yet observed live.
- **J111:** an attempt a heartbeating daemon never starts ends `runtime-dropped`, not counted, 10 min after its Accept or dispatch, with a `start-deadline` alert (the open judgment of the skeleton review).
- **J112:** the daemon serves `brief_update` to the runtime over MCP, spools it, and returns the core's verdict or `accepted, pending`; a scripted run's update reaches the task's brief.
- **J113:** the deny-pattern judgment of flow 5 §4.1 re-checked against the docs: allow `mcp__factory__brief_update`, no `mcp__` deny; this supersedes the skeleton's choice to leave the tool out while no server existed.

### Quality gates, 2026-12-20

The user does not review code ("I dont review the code. Take inspiration from
the quality gates of puddle to find out how quality was kept under control
there"), so the gates carry all of it
([08-quality-gates.md](08-quality-gates.md), from
[research-puddle-quality-gates.md](research-puddle-quality-gates.md)). Applied
with labels: J114, J115, J118, J119, J120, J121 and J122. **Proposals for the
user, not applied:** J116 (the `review` job kind) and J117 (pinning who may
post `gates` and `review`).

### Review of pull request 4, 2026-12-21

Three independent agent reviews of pull request 4 returned `block`. Their
findings were fixed on the branch, each with a test that failed before its
fix. Applied with labels: J123 (the cap on `follow_ups`), J124 (a refused
input is recorded, and no input panics a pass), J125 (auto-merge is pinned to
no head; the core disarms), J126 (a limit signal with no reset time), J127
(the daemon resolves a worktree's base) and J128 (what a coverage exclusion
excuses). Notes not fixed there are issues 6 to 13 of the repository, labelled
`review-pr-4`. Decision trail: `.audit/quality-gates.tsv`.

### Re-review of pull request 4, 2026-12-21

Two independent agent re-reviews of the fix round returned notes, seven on the
Rust code and six on the gates. All were fixed on the branch, each with a
test or a self-test case that failed before its fix. Applied with labels:
J129 (a racy coverage exclusion excuses one named line), J130 (what ties CI
to the gate set), J131 (an input behind a tick that does not settle), J132
(the death of a `usage-limit` kill with no reset time) and J133 (what a branch
name may be). J124 and J126 were reworded where J131 and J132 change them.
Decision trail: `.audit/quality-gates.tsv`.

### Flows 2, 4, 8 and 11, 2026-12-22

The user answered the [question file](flows/questions-flows-02-04-08-11.md) and its
follow-ups (`STATUS.md`, 2026-12-22). Four drafts were written from the answers, and
then made to agree with each other and with the older docs. The user
signed them off the same day ([below](#signoff-of-flows-2-4-8-and-11-2026-12-22)). No code changed. What the
code lacks is listed in
[ARCHITECTURE.md](../ARCHITECTURE.md#what-the-mwe-flows-change).

**Confirmed answers that changed an older rule:**

- The grade of the recommended option decides whether a decision defaults
  ([§1.8](05-glossary.md#18-reversibility)). This narrows round 8.
- The driver is the factory's user and answers open decisions. This widens J75. The first
  answer included `fundamental` decisions. The later one gives them to the user
  ([below](#the-users-answers-to-the-eight-questions-2026-12-22)).
- Drafted flows 3, 7, 9 and 10 are no longer held for the user's review before they
  are applied. This drops part of round 10. The user still signs off flows.
- The core, the daemon and the usage probe run on the user's WSL machine for now. This
  is a temporary override of principle 4, and that rule stays the target.
- The three open MWE cuts of J52 are settled ([above](#judgment-register)).
- The row-source ladder is gone (F4-Q7 A).

**Conflicts between the drafts, and how each was settled** (all **judgment**):

| conflict | settled as | where |
|---|---|---|
| goal ids: G- or GL- | `GL-<n>` | F11-J1 |
| when a goal goes to redesign | flow 11's two cases: a planner result that made no row, or 2 re-plans that did not close the goal | F11-J16, F2 §3 |
| an entry about an ingest item has no goal to put rows on | such an entry has no `rows[]`, and its ruling is `work-only` | F2-J3, F11-J13 |
| judgment records and judge modes defined twice | flow 2 §1.4 is the one definition, with the kinds `duplicate`, `ingest`, `exit-check` and `investigation` added | F2-J6, F2-J7 |
| a surgery has no file, symbol or category for the duplicate key | each surgery makes its own bug task, unless the driver names an open surgery bug with `--same-as` | F8-J9 |
| driver PRs: merge queue, lander or refused by P4 | straight into the merge queue with the same required checks, and outside the lander. This replaces a review fix of 2026-12-19 | F8-J10, flow 6 §4 |
| "dry" with candidates that are held by a gate | not dry | F4-J2 |
| "milestone reached" | the states `active`, `releasing` and `done` | F4-J3, F11-J20 |
| a ruling could create rows on a goal that just closed | a goal does not enter `closing` while a decision about it waits; a late row goes to the maintenance lane | F11-J15, F2-J11 |
| outranking stored at creation or computed | computed when the queue is sorted. This changes a detail of J35 | F4-J5 |

**The independent review of the drafts** (2026-12-22) returned `block (8)` with 16
findings. All were fixed in the drafts. The fixes are new or revised judgments, each
a reversible default:

| finding | settled as | number |
|---|---|---|
| 1. Undo did nothing for a goal that came from a decision | the goal's rows get `needs` and `rulings[]` from the decisions behind its criteria | F11-J24, F2-J16 |
| 2. The driver could answer a decision that the judge rated irreversible | irreversible is a field of the decision, set by the drafter, the judge or `mark-irreversible`, never cleared | F2-J15 |
| 3. The clock-gap rule restarted the core for ever after an outage | the gap counts from the later of the last tick and this boot's `core.booted` | F8-J3 (revised) |
| 4. A dropped dep held a row for ever | edges move or raise `dep-dropped`; the undo chain uses edges that any end meets | F4-J19, F2-J12 (revised) |
| 5. The PR of a redesigned row held its follow-ups | a terminal row holds no file, and the core closes its PR | F4-J13 (revised), F6-J14 |
| 6. Replacing a ruling could withdraw the driver's goal | the core takes back only what the item added, and withdraws a goal only when nothing is left | F11-J25 |
| 7. An ingest item could be lost | a state table with an exit for every end, and an alert | F11-J24, F2-J3 (revised) |
| 8. A static check could hold a goal in `closing` for ever | a lookup at creation, an alert after 48 h, and a way out while no check job is live | F11-J26 |
| 9. Nothing produced the `review` status | the core runs a `review` job in the MWE (confirmed since, question 3 below) | F6-J15 |
| 10. A milestone could end while a goal was being judged | the item states `judging` and `duplicate`, and the guard reads them | F11-J24, F11-J20 |
| 11. A rowless job was a candidate only before its first attempt | also after a death, with backoff | F4-J1 (revised) |
| 12. Follow-ups of a replaced ruling still launched | follow-ups inherit `rulings[]`, and a row of a replaced ruling never starts | F2-J16 |
| 13. A restored core could reuse an attempt number | every active job of the dump is replaced above the floor | F8-J14 |
| 14. A goal could lose its row to a duplicate outside it | the row is created and waits for the match, which is raised | F11-J27 |
| 15. Follow-ups of a withdrawn goal were refused | they go to the maintenance lane | F11-J28 |
| 16. A release gate per repo was labelled confirmed | relabelled, and the citation in flow 6 §9 corrected | F11-J6 |

**The second independent review** (2026-12-22) returned `block (4)` with 7 notes, all
fixed. The replacement of a ruling had needed two rounds of fixes, so it is now one table
over every relation and every row state
([flow 2 §7.1](flows/flow-02-decisions.md#71-what-happens-to-each-row)), and the rules
follow from it. A throwaway model of the table ran 40,000 random walks over two decisions
with no deadlock, no lost work and no double copy. The same model of the earlier text
found both blockers 2 and 4.

| finding | settled as | number |
|---|---|---|
| Blocker 1. A steered default kept running after the decision turned out irreversible | whichever way sets `irreversible` also suspends the default, and an alert names the rows still running on it | F2-J15 (revised) |
| Blocker 2. The undo chain could deadlock on a requeued row | each launch records its rulings in `ran_with[]`. A row that ran with a replaced ruling belongs to it and never starts again, so no revert row can wait for an unstarted row | F2-J17, F2-J12 (revised) |
| Blocker 3. The `review` status can be forged | for a PR with a landing record, `green` and the pre-check P8 need the core's own verdict on that head. The check stays unpinned in the MWE, with the risk stated | F6-J16, J117 |
| Blocker 4. Overriding a default lost the work of the row that waited on it | the core makes one copy of each row that ran with the old ruling and was not created by it | F2-J17 |
| Note 1. `agree` with `rated: irreversible` was refused, and the rating lost | accepted, and recorded as `disagree` | F2-J6 (revised) |
| Note 2. A new row could wait for a match that cannot launch | the edge exists only while the match can finish on its own | F11-J27 (revised) |
| Note 3. A row could need a decision that was closed with no option | every such close removes the needs on it, and a decision with a ruling cannot be withdrawn | F2-J10 (revised) |
| Note 4. The undo plan of a later default never ran | its ruling ends by the same table, and its revert rows come first | F11-J25 (revised) |
| Note 5. Follow-ups about something else were dropped in silence | the alert `follow-ups-dropped`, and a list on the decision page | F2-J16 (revised) |
| Note 6. Reviews of new heads might not converge | the prompt carries the previous verdict, and the result answers each blocking finding | F6-J15 (revised) |
| Note 7. A restore relaunched a task whose PR had merged | the core looks up merged PRs by branch before its first tick | F8-J14 (revised) |

### The user's answers to the eight questions, 2026-12-22

The eight ranked questions of this round are closed. The user's exact words are in
`STATUS.md`, "Answers to the eight open questions". The signoff of the four
flows followed the same day.

| question | answer | label | where |
|---|---|---|---|
| 1. May small generated rows outrank goal work? | No, their priority decides. Fixes that are not generated still outrank. The filler band is gone, because it let the origin decide | confirmed, with the end of the filler band | [flow 4 §3](flows/flow-04-scheduling.md#3-the-total-order), F4-J20 |
| 2. Who answers `fundamental` decisions? | Only the user, before and after the handover. This replaces the earlier reading that the driver approves them | confirmed for design decisions; for every `fundamental` one **judgment** | [flow 2 §1.2, §8](flows/flow-02-decisions.md#8-what-the-driver-can-do), F2-J18 |
| 3. Does the core run the `review` job in the MWE? | Yes | confirmed | [flow 6 §3.1](flows/flow-06-landing.md#31-the-review-job-mwe), J116 |
| 4. Is the risk of an unpinned `review` check acceptable for the MWE? | Yes | confirmed | [flow 6 §3.2](flows/flow-06-landing.md#32-who-can-post-the-review-status-mwe), J117 |
| 5. Where do Postgres and its dump live for now? | On this machine, with no second copy | confirmed | [flow 8 §9](flows/flow-08-recovery.md#9-backup-and-restore-mwe) |
| 6. How does the user's answer reach the core? | With the user's own token, by the CLI, or on the decision page once it works | the driver asks the user confirmed; the two ways **judgment** | [flow 2 §8](flows/flow-02-decisions.md#8-what-the-driver-can-do), F2-J18 |
| 7. What is in factory-core's release run? | The proposed jobs | confirmed | [flow 11 §1.6](flows/flow-11-generators-goals.md#16-release-gate-of-a-repo) |
| 8. May the driver set a STOP? | No, G36 stands. The user's words allow the other reading | **judgment** | [flow 4 §4](flows/flow-04-scheduling.md#4-the-gates), F4-J21 |

The flows keep a few smaller open questions of their own, each with a default in force:
flow 4 one, flow 8 two and flow 11 three.

**The independent review of these changes** (2026-12-22) returned `block (1)` with 6
notes, all fixed. For the blocker, flow 2 now has one table of every command and core rule
that can close, replace, regrade or go around a decision
([flow 2 §8.1](flows/flow-02-decisions.md#81-every-path-that-could-settle-a-decision)).
All fixes are **judgment**.

| finding | settled as | number |
|---|---|---|
| Blocker. The driver could withdraw a `fundamental` decision, and so close it without the user | a decision is the user's, unrated or the driver's. The driver can answer and withdraw only its own. The user's stays open when its task, goal or ingest item ends. An ingest item that covers one waits for the answer | F2-J19, F11-J29, F2-J10 (revised) |
| Note 1. The driver could answer while the judge was still rating | refused until the pass has ended. `--for driver` leaves such a decision out, and nothing that the driver does ends a pass | F2-J19, F2-J6 (revised) |
| Note 2. A redraft could lower an option's `fundamental` grade | the grade stays with the option id in every later draft, and the option stays in the list | F2-J19 |
| Note 3. P3 findings could keep a P3 goal waiting without limit | a generated row with no goal sorts with the goals that have not started, so age decides | F4-J20 (revised) |
| Note 4. The priority of the planner's survey job was unclear | the job of a generator run has its generator's priority, so the survey is P2. `decompose` and `replan` are P1 | F4-J1 (revised) |
| Note 5. Two docs did not count a follow-up of a generated row as generated | added to the glossary and flow 1 | F4-J20 |
| Note 6. Three places called the user's right over every `fundamental` decision confirmed | confirmed for design decisions, and F2-J18 for the others | F2-J18 |

Two paths stay outside the core's reach, and the table says so. The core cannot see that a
typed-in task or goal assumes an answer, since it reads no text. A restored dump loses the
marks and answers recorded after it.

### Signoff of flows 2, 4, 8 and 11, 2026-12-22

The user approved the four flows ("All good"), including the removal of the generator
filler band (F4-J20). That opened the code gate of the MWE. The other judgments of these
flows keep their label. They are reversible defaults that the user has seen as part of the
flows and did not name one by one. The notes of issue 19 are settled in the flows before
the code that they touch.

### The twelve notes of issue 19, 2026-12-22

The third review left seven notes, and the review after it five more (issue 19). All
twelve are fixed in the flows. Each fix is a **judgment** and a reversible default. One of
them narrows a confirmed rule: J20 returns a held decision to `open` when its trigger is
dropped, and F2-J9 (note 4) first lets the hold follow the trigger's work to its copy.
The user has not confirmed that. It is one of five confirmed things that these rounds
changed, and [the second review](#the-second-review-of-pull-request-23-2026-12-22) lists
all five. Two of the notes could launch work before the user had answered
(notes 8 and 10 below), so they were settled first.

Three earlier rounds had patched the replacement of a ruling by reading the text, and each
patch opened a hole. So this round used a throwaway model again, of
[flow 2 §7](flows/flow-02-decisions.md#7-replacing-a-ruling) and
[§8.1](flows/flow-02-decisions.md#81-every-path-that-could-settle-a-decision), the holds,
the goal rule and the ingest item states. It random-walks up to four decisions with up to
three replacements, holds, paused rows, drops, redesigned rows, duplicates and ingest
items, then lets every actor finish, and checks five things: no deadlock, no lost work, no
double copy, no row made or launched on a decision that is the user's or suspended, and no
edge both met and waiting. The numbers are in `.audit/mwe-flow-notes.tsv`:

| text | walks | failing walks |
|---|---|---|
| at `044e0be` | 40,000 | 9,291. Each of the ten notes on these tables was reproduced |
| with the fixes below | 40,000 | 0 |
| with one fix left out, for each fix in turn | 20,000 each | 12 to 2,327. The hole of that note returns each time. Notes 9 and 10 share one test and were left out together |

About four walks in ten had no replacement and a quarter had three. The model has no PRs, no
withdrawn goals and no second reading of an ingest item
([flow 11 §5.6](flows/flow-11-generators-goals.md#56-when-a-ruling-behind-an-item-is-replaced)),
so it says nothing about those. Notes 6 and 7 are not about these tables and were fixed by
reading.

| note | settled as | number |
|---|---|---|
| 1. Replacing an earlier decision could drop every option row of a decision still in force | a decision about a row of the replaced ruling loses its subject. Its default ends and is undone first. An answer stays. The alert `decision-rows-dropped` names both, and the core does not create the rows again | F2-J20 |
| 2. "Waits and running: cannot occur" was false after two replacements | the row carries on. It ran with an earlier ruling, which made its copy. Test 1 of [flow 2 §7.4](flows/flow-02-decisions.md#74-tests-that-the-code-must-have) | F2-J17 (revised) |
| 3. An edge to a `done` row of an old ruling with no successor was both met and waiting, and the successor lookup went one level up | a `done` edge is never met by a row of a replaced ruling. The successor is the copy, else that of the row it was split off from, as far up as the chain goes, else the current option's rows | F4-J19 (revised), F2-J12 (revised) |
| 4. A hold did not move to the copy of its trigger | a hold follows its trigger as a `done` edge follows its task, and opens only when it cannot | F2-J9 (revised) |
| 5. Copying a paused row removed the pause | the copy of a paused row is paused, with the same reason and wait condition | F2-J17 (revised) |
| 6. After a restore, a task that was queued at the dump had no brief and could not close `done` | the core writes a restore brief from the merged PR. Test 10 of [flow 8 §14](flows/flow-08-recovery.md#14-tests-that-finish-this-flow) | F8-J15 |
| 7. Flow 1's red rule read any `review` check | it reads the core's own verdict on that head, as flow 6 does | F6-J16 (revised) |
| 8. After a redesigned row with the user's decision was dropped, a re-plan could add rows with no need on that decision | a decision about a row of a goal is about the goal, also after the row ended. The goal is not planned again and does not close before the ruling. The survey gets every decision that is not `answered` | F11-J30 |
| 9. An ingest item could loop between `deciding` and `reading` | one test says whether a decision holds an item, and the item enters and leaves `deciding` by it | F11-J29 (revised) |
| 10. A maintenance row could cover a `held` decision of the user's and launch | the same test has no list of states, so it covers `held` | F11-J29 (revised) |
| 11. A duplicate could hand `fundamental` or `irreversible` to a `defaulted` decision that nothing reopened | a `defaulted` decision that gets either field is `open`, whichever way set it | F2-J19 (revised) |
| 12. Answering a decision whose task was dropped as `ruling-replaced` made rows that were dropped at once | a carried row inherits only the rulings of its subject that are current, so the rows of a later answer stay | F2-J20 |

Notes 1 to 7 are the issue's own, and notes 8 to 12 are the five of its comment, in
order. The tests that the code must have are in
[flow 2 §7.4](flows/flow-02-decisions.md#74-tests-that-the-code-must-have) and
[flow 8 §14](flows/flow-08-recovery.md#14-tests-that-finish-this-flow).

### The review of pull request 23, 2026-12-22

The independent review of the twelve notes found three blockers and eight notes. Two of the
blockers were work created around a decision that the user had not answered. That was the
third review to find this hole, each time by another path: a re-plan after a dropped row
(note 8 above), a `decompose` for a new item, and a duplicate that moved the question to
another decision. The earlier fixes shared one premise: *a path is safe when it has its own
guard.* So this round added no guard. It replaced the premise with two rules that every
path derives from, and each has one table:

- **every way a row of a goal is made**
  ([flow 11 §6.3](flows/flow-11-generators-goals.md#63-every-way-a-row-of-a-goal-is-made),
  F11-J31). Nothing is planned for a goal that waits for a decision, and a row that is made
  without planning takes the `needs` of what it comes from;
- **what points at a row follows the row's work**
  ([flow 2 §2](flows/flow-02-decisions.md#2-states-and-transitions), F2-J21): a `done` edge,
  a hold, and the subject of a redesign decision.

The model of the last round could not see these holes, because its check used the same
definition of "about the goal" as the rule it tested. The new model gives each decision a
hidden topic: the criteria that its question is really about, taken from the row that
raised it, from a duplicate that closed into it, and from a need that a job put on it.
No rule reads the topic. The checks ask whether a row that was made after a question came
up launched before the user answered it, whether a goal closed over it, whether a row and
its redesign both ran, and whether a hold can never end. The model now has goals with
criteria, every `decompose` trigger, two milestones, duplicates with a subject, redesigns
of copied rows, withdrawn goals and a second reading of an ingest item. The numbers are in
`.audit/mwe-flow-notes.tsv`:

| text | walks | failing walks |
|---|---|---|
| at `5e15df0`, the head that was reviewed | 60,000 | 6,675. Work was planned around a user's decision in 4,632 walks and launched in 3,779, a goal closed over one in 498, work was built twice in 55, and a hold could not end in 673 |
| with the rules of this round | 60,000 | 0 |
| with one rule left out, for each of five in turn | 20,000 each | 15 to 1,331. The hole of that rule returns each time |

Seven scripted states, one per blocker and per circular wait, fail at `5e15df0` and pass
with the new rules. The model also found three things in the first wording of the new
rules. Two are fixed: a hold across a milestone also counts a row that waits through
`deps`, and a row of an old ruling that is dropped instead of `blocked` raises no redesign
decision. The third was open then, and F4-J22 has settled it since: a `done` edge
from a row of the active milestone to a row of
a pending milestone holds the milestone, and no rule refused it. It is the shape of note
6 through `deps`. It was not patched by reading.

The copy that is `blocked` for an open redesign was reached in 116 of 60,000 walks, so its
zero rests mostly on two scripted states. The model has no PRs, no `closing` state, no
live planner, drafter or judge job, no release run, no fault rows and no research rows of
an item, and it gates a whole goal, so it cannot say whether an unrelated new item could
be planned safely. Notes 4, 5, 8, 9, 10 and 11 are about wording and were fixed by reading.

| finding | settled as | number |
|---|---|---|
| Blocker 1. A `decompose` for a new item, or for an item whose rows went with a replaced ruling, ran "idle or not", so its rows launched before the user answered a decision about the goal | every planner dispatch, the goal redesign and the exit check have one condition: the goal waits for no decision. No kind of `decompose` is exempt, so an unrelated new item waits too. Test 8 of [flow 2 §7.4](flows/flow-02-decisions.md#74-tests-that-the-code-must-have) | F11-J31; F11-J16 (revised) |
| Blocker 2. "About the goal" read only the decision's own subject, so a duplicate moved the question out of the goal's sight | a decision is about a goal through its subject, through the `needs` of any row of the goal, or through an item. A superseded decision hands that on, as a need follows it. Test 9 | F11-J31; F11-J30 (revised) |
| Blocker 3. A row that was `blocked` for a redesign was copied as `queued`, and the user's answer built the work a second time | a copy stands where its original stood. The copy of the row that an open redesign decision is about is `blocked`, the decision is about it, and the answer closes it `done` with `finished_by`. This also covers a row that was `done` by a default which ends with the replacement. If the decision closes with no option, the copy is `queued`. Test 10 | F2-J21; flow 1 gains the exit `blocked` → `queued` |
| Note 4. Step 3 of the successor did not say which decision, and could loop | for each replaced ruling that the row names, the rows of that decision's current option. Each further step uses a later replacement, so the walk ends | F2-J12 (revised) |
| Note 5. A decision that holds a whole goal had no waiting row and sorted last | it sorts before the count in "Most blocking", and both views name the goals that wait | F2-J14 (revised) |
| Note 6. A decision could be held until a row of a pending milestone, while the goal of the active milestone waited for the decision | a row waits for a decision also through its milestone. Such a hold is refused. Test 11 | F2-J9 (revised) |
| Note 7. A duplicate could close a circle of holds after the hold was made | the core tests every hold again on every pass and opens the decision with the outcome `cycle` | F2-J9 (revised) |
| Note 8. Refusal 21 was absolute, the row for a `done` trigger lacked the condition, and no row covered a running trigger of a replaced ruling | four rows in [flow 2 §2](flows/flow-02-decisions.md#2-states-and-transitions): the trigger did its work, the hold cannot follow, the trigger waits for the decision, the hold moves. Refusal 21 names the exception | F2-J9 (revised) |
| Note 9. A superseded decision used the old second test for an ingest item | the one test says whether D-m holds the item | F11-J29 (revised) |
| Note 10. The restore brief took a PR title that the recorded observation does not have | the title is left out | F8-J15 (revised) |
| Note 11. "That replacement made its copy" was false for a *made* row | the cell says that the earlier replacement provided for the work: a copy for a *ran* row, the option's rows for a *made* one | F2-J17 (revised) |
| Also. A later re-plan did not see an answered decision whose rows were dropped | `decompose` and `replan` get the decisions about the goal, each with the option that applies | F11-J31 |
| Also. "No confirmed rule changed" was false | F2-J9 narrows J20. The register and the section above say so. The second review found two more, listed below | J20 (narrowed, unconfirmed) |
| Found with the new rule. A row planned under a default kept building after a mark had handed that default to the user | a planned row needs every decision about its goal that is not `answered`. Test 12 | F11-J31 |
| Found with the new rule. A follow-up could need an existing decision of the user's, be dropped, and leave the goal free to be planned | the `needs` of any row of the goal, in any state, make the decision about the goal | F11-J31 |

**Left to the user.** Three choices are reversible defaults that the user has not seen:

1. J20 is a confirmed rule, and F2-J9 narrows it (above).
2. An item that is added to a goal while the goal waits for a decision is planned only
   after the ruling, also when it has nothing to do with the question. The alternative
   ties a decision to the criteria that its subject row covers and plans the others. It
   lets more work start, and it has more cases.
3. A redesign that the user answers after a replacement redesigns the copy. The alternative
   drops the question with the old option and lets the copy start the work over, as it
   does for the driver's decisions.

### The second review of pull request 23, 2026-12-22

The review of the head `9c96974` judged the two shared rules sound and found four blockers
and nine notes in the text around them. Each blocker was one fact that several places
stated differently: a section, a table, a refusal, a test. So this round changed neither
rule. It gave each fact one statement and made the other places refer to it:

| fact | its one statement | places that now refer to it |
|---|---|---|
| how far a hold follows its trigger | the table under F2-J21 in [flow 2 §2](flows/flow-02-decisions.md#2-states-and-transitions) | the state table of §2, §4, §7.2, refusal 21, test 13, [flow 4 §2](flows/flow-04-scheduling.md#2-waiting-filters), [flow 11 §5.5](flows/flow-11-generators-goals.md#55-item-states) |
| what a carried row gets | [flow 2 §6](flows/flow-02-decisions.md#6-carrying-a-ruling-out) | the table of [flow 11 §6.3](flows/flow-11-generators-goals.md#63-every-way-a-row-of-a-goal-is-made), refusals 22 of flow 11 and 25 of flow 2, test 8 |
| when a goal may close | the state table of [flow 11 §6.1](flows/flow-11-generators-goals.md#61-states) | the table of flow 11 §6.3, refusal 21 of flow 11, the table of flow 2 §8.1, test 14 |
| when a decision holds a milestone | the list in [flow 11 §8.1](flows/flow-11-generators-goals.md#81-states) | the fourth way of flow 2 §2, refusal 8, the sort of flow 2 §9, tests 11 and 15 |

The reviewer had extended the model with a live exit check and with ingest items that hold
their milestone. Both are merged into the model, with the release run and its red rows.
They are on in every mode, so the numbers below are not those of the table above. Four
switches stand for the guards of this round. The numbers are in `.audit/mwe-flow-notes.tsv`:

| text | walks | failing walks |
|---|---|---|
| at `5e15df0` | 60,000 | 9,418 |
| at `9c96974`, the head that was reviewed | 60,000 | 3,616. A hold opened with no new draft in 3,416 walks, a hold could not end in 139, a goal closed over a user's decision in 65, and a `decompose` started for work that the rows of an answer had in 1 |
| with the guards of this round | 60,000 | 0 |
| with one guard left out, for each of four in turn | 20,000 each; 60,000 for the first | 1, 1,173, 23 and 48. The hole of that guard returns each time |

Five scripted states, one per blocker and two for blocker 4, fail at `9c96974` and pass
with the guards. The guard of blocker 1 rests on its scripted state: random walks reach
that state once in 60,000. One walk in 60,000 ends in a `done` edge from the active
milestone into a pending one, in every mode. That is the open point of the section above
(issue 27, settled later as F4-J22), reached here by an edge that moved to a successor. The model counts it apart
and does not judge it. The model still has no PRs, no live planner, drafter or judge job,
no fault rows and no research rows of an item, and it gates a whole goal.

| finding | settled as | number |
|---|---|---|
| Blocker 1. Test 8 gave planner rows a `needs` on an answered decision, and nothing said what the rows of an answer cover. Without `covers` an item was built twice, and with it no `decompose` starts | a carried row takes the `covers` of its subject row, and the rows of a goal redesign cover the items that the goal had when the draft was ordered. An item added later is uncovered (third review). Test 8 is corrected: the rows of the answer cover the item, no `decompose` starts for it, and a planner row never needs an `answered` decision | F2-J11 (revised) |
| Blocker 2. A hold whose trigger was redesigned into two rows followed `finished_by` by §4 and opened by F2-J21, with no line in the state table and no outcome. An `easy` recommendation then applied without the findings of the steer | a hold follows `finished_by` to the one row that it names. "Exactly one" is the limit only under a replaced ruling. The state table has the line, and `decision.released` gains the outcome `ruling-replaced`. Test 13 | F2-J21 (revised), F2-J9 (revised) |
| Blocker 3. A goal that came to wait for a decision while `closing` could not close by the text, but had no guard on the close and no exit | the close has the guard, and a `closing` goal that comes to wait goes back to `open`. Its live check is cancelled and no result is applied, also a passing one. Test 14 | F11-J32 |
| Blocker 4. "Waits for a decision in four ways" missed an ingest item in `deciding` and a release row, so a hold on a row of the next milestone could stand for ever with no alert | the fourth way is: the decision holds an earlier milestone. One list says what holds a milestone: a goal, an ingest item, a release row. Test 15 | F11-J33; F2-J9 (revised) |
| Note 1. The label `confirmed (§1.7)` stood on a narrowed condition, the confirmed sort of F2-Q6 had changed, and the register named only J20 | the label and the glossary say what is confirmed and what is judgment. All the changes are listed below | F2-J9, F2-J14 |
| Note 2. A decision that holds only an ingest item sorted last | "Most blocking" puts first the decisions that hold the current milestone, by the same list | F2-J14 (revised), F11-J33 |
| Note 3. The table of flow 11 §6.3 said that a copy is `blocked` as its original was | it is `blocked` only for a redesign decision about the original that is still open | F2-J21 |
| Note 4. The row for a subject that ended excluded a decision that moved to the copy, against §7.1, §8.1 and test 10 | such a decision still counts. An unrated one closes when its rating makes it the driver's, and the copy is then `queued` | F2-J21, F2-J19 |
| Note 5. The planner's `survey` had no line in the table of flow 11 §6.3 | it has one. The core refuses `tasks[]` in a `survey` result. Refusal 23 of flow 11 | F11-J31 (revised) |
| Note 6. An ingest item whose research row belonged to a replaced ruling had no rule | the item follows its research row as a hold follows its trigger, and is `returned` where it cannot | F2-J21 (revised) |
| Note 7. The price of F11-J31 was not stated in full | flow 11 §6.3 states both parts. The second is below | F11-J31 |
| Note 8. The glossary's transition table lacked `blocked` → `queued` for a redesign that closes with no option | added | F2-J21 |
| Note 9. This file names F6-J17, which pull request 24 adds | kept. The two land in either order | none |

**Left to the user.** These are reversible defaults that the user has not seen, beside the
three of the section above:

1. **Five things that the user confirmed are changed by a judgment.** J20: a hold follows
   its dropped trigger where it can, and opens only when it cannot (F2-J9). §1.7: a trigger
   that is `done` releases the hold with a new draft only when it did its work, and hands
   the hold on when it closed with `finished_by` or belongs to a replaced ruling (F2-J9).
   F2-Q6: "Most blocking" puts the decisions that hold the current milestone before the
   count of waiting rows (F2-J14). Round 7: a goal whose exit check passes does not close
   while it waits for a decision (F11-J32, item 3 below). §1.9: a dep on a `done` row is
   not met when the row belongs to a replaced ruling (F4-J19).
2. **The price of F11-J31.** A planned row needs every decision about its goal that is not
   `answered`. So overriding one small default copies and redoes every planned row of the
   goal that ran since. The alternative ties a planned row only to the decisions behind
   the items that it covers. It redoes less, and it brings back the hole of test 12.
3. **A passing exit check can be thrown away** (F11-J32). The goal went back to `open`
   because it came to wait, and the check runs again after the ruling. The alternative
   keeps the goal `closing` and holds the result until the ruling. It saves one check, and
   the rows of the answer then go to the maintenance lane and can outlive the goal.
4. **A hold whose trigger has several successors under a replaced ruling opens with no new
   draft** (F2-J21). This is the case of blocker 2 one step further: the research row of a
   steer was redesigned, and the default of that redesign was then replaced by an option
   of two rows. The findings of the steer are not waited for. The alternative follows to
   the first row of the new option.
5. **An exit check that asks a question on every run** sends its goal back to `open` each
   time, and each question is a new decision. The check is told the decisions about its
   goal, so it should not repeat an answered question. No rule limits new ones.

### Scheduling, before the code, 2026-12-22

Flow 4 was read against the code before unit 7 of the
[build plan](../STATUS.md#the-mwe-build-plan). Issue 27 and the points that the text left
open are settled as new judgments in the lists of flows 4, 5 and 6. The user has seen none of
them. Five of them narrow something that is confirmed:

- **F5-J38, on round 8d** (the replayable core). The diff of a new version over the recorded
  events reports only up to the first difference. The replay check recomputes only the parts
  of the log that its own version of the rules decided.
- **F4-J24, on round 4** (a user drop, in the UI only and always available). Both halves
  change. The MWE drops a task with a command, and whether the driver may give it is a
  question for the user. The command is refused without a reason, and for a row whose PR the
  core still opens.
- **F4-J28, on F4-Q6 A** (the area cap of 2). The cap counts per repo and leaves out a row
  without an area, so with several repos more than 2 rows of an area can run.
- **F4-J22, on round 9** (a goal joins the current or the next milestone, and the driver may
  name either). A `core goal edit` that moves a goal to the next milestone is refused while a
  row that keeps the current one depends on a row of that goal over an edge.
- **F4-J23, on J22** (the user's pause and its wait condition). Nothing in the MWE pauses a
  row. The pause comes with the v1 pages.

F4-J33 goes the other way. It removes the exceptions that `core task unstick` had from the
STOP rule and from pacing.

Four questions are the user's. They are the
[open questions of flow 4](flows/flow-04-scheduling.md#open-questions), each with what the
code does until the answer.

### Goals, with the code, 2026-12-26

Unit 12 settled F11-J34 to F11-J42 and F4-J105 to F4-J107 while it was built. The user has seen none of them. One narrows
something that is confirmed:

- **F11-J37, on J34 and round 7** (goals cite spec requirement ids, and each id exists once in the spec). A goal with a
  spec id is refused until a unit reads the spec. The event has the field already.

### The review job, before the code, 2026-12-23

The `review` job of unit 8 of the [build plan](../STATUS.md#unit-8-in-order) was planned
against the code. The points that the text left open are settled as F2-J22 to J24, F5-J39 to
J46 and F6-J24 to J35, in the lists of those flows. The user has seen none of them. Four
points narrow something that is confirmed. F5-J62 came later, with issue 85:

- **F5-J42, on round 2 and G12** (an infrastructure cause does not count, and requeues in a
  row raise "an alert, never a stop"). A review that its host rejects five times in a row for
  a reason that can come from the job ends `failed`. An outage of GitHub over about 3 h can do
  that. A new review starts 6 h later while the head still needs one, so it is a pause and no
  stop.
- **F5-J62, on G12 too.** A review that its online hosts do not start five times in a row ends
  `failed` in the same way, about 4 h after its first launch, and with the same new review 6 h
  later.
- **F6-J34, on decision B** (the factory clears stuck tasks itself). A PR on which two reviews
  failed at the relaunch cap waits for the driver, who uses `core task unstick` or
  `core task drop`. For this one case the drop also takes a `running` row. The confirmed list
  of round 4 has only `queued`, `paused` and `blocked`.
- **Flow 6 refusal 9, on the walking-skeleton points** (a worker's token can only push its
  branch, so the core is the only GitHub client). The flow said that a worker has "no code
  path" to another GitHub write. It now says that the factory gives it none, because a worker
  that runs as the daemon's OS user can take another login
  ([flow 6 §3.4](flows/flow-06-landing.md#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)).
  The aim stays confirmed. Its proof on one machine is what
  [question 1](flows/flow-06-landing.md#open-questions) is about.

F5-J62 leaves G12 as it is for tasks. A task that no host starts is relaunched without end, with
the alerts `start-deadline` and `infra-requeues`. To end a task this way too, `blocked` until
the driver's `unstick`, would be a stop, and so the user's decision.

Four questions went to the user. They are the
[questions of flow 6](flows/flow-06-landing.md#open-questions). The first two were answered on
2026-12-23, and the other two are open. The first asked again about
the risk that was accepted on 2026-12-22 (J117), because a worker on the core's machine can do
more than that answer named.
