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
reversible and apply as defaults ([below](#reversible-judgments-applied-as-defaults)).

| # | Item | Where | Status | Resolution | Evidence |
|---|---|---|---|---|---|
| J1 | `parked` row-state survival | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine) | `confirmed` 2026-12-19 (round 4) | Removed: folded into `paused` (explicit wait condition) + the follow-up-task rule for held decisions; state enum, transitions, UI view and refusals updated | Only 8 rows ever parked, 5 still parked (T-157 since 10-07); overlapped `paused` (68) |
| J2 | P0 membership (red-develop / red-PR fixers / auto-fixers) | [§1.5](05-glossary.md#15-priority) | `verified` (as precedence) + `confirmed` (tier, 2026-12-13) | Kept; the experiment labelled red-develop P1 — the P0 label is new | `fix-unattended.sh:279-288`; `tick-report.py:339`; `fill-to-cap.py:88,98,112-114,163` |
| J3 | The surviving knobs | [§1.6](05-glossary.md#16-knobs), [§1.3](05-glossary.md#13-host_tags) | mixed: `stop`, `usage`, `release_go` allow-list `confirmed`; `release_go` boundary `verified`; `cap` removal, `desktop_load_pct` → host property, `focus` = `judgment` | Knobs now `stop`, `usage`, `focus` (an eligibility filter, J18), `release_go`; `cap` removed (measured reservations instead); load ceiling is an optional per-host registration property | User moved the cap 8 times then asked for load-based only (`PuddleDarkFactory/05-steering`, `feedback_no_hard_worker_cap.md` 2026-11-16) |
| J4 | Generator default set, firing rule, P3 default | [§1.17](05-glossary.md#117-generator) | `confirmed` 2026-12-19 (round 4) for the set; firing rule + P3 `judgment` (flow 11) | Default enabled: planner, quality review, security review, e2e growth. Follow-ups are **not** a generator: a structured `follow_ups` field in the typed result | Harvest ran 29× (`work/README.md:77`, T-3316); quality review 7 runs then faded (`quality-review.tsv` last 11-12); security/e2e never recurring; planner reported spec drying up (T-3634) |
| J5 | Job-kind → tier map | [§1.10](05-glossary.md#110-model_tier) | `verified` (+ tier abstraction `confirmed` 2026-12-13) | Map kept; never-mechanical list restored to the user's full rule; harvest removed as a job kind; rotation rule verified but lapsed | `work/memory/feedback_worker_model.md` (user 2026-10-06/08); `work/README.md:268,77-79`; `fix-unattended.sh:228`; `model-runs.tsv` last row 11-12 |
| J6 | Milestone migration at import | [§1.18](05-glossary.md#118-milestone) | `confirmed` 2026-12-19 (round 4) | Deterministic rules (markers, plan tables, decision-driven labels), then an unassigned list for bulk assignment; unassigned tasks not launched | `cockpit/roadmap.py` (T-1697); D-48, D-345, D-398/D-416; ties to shadow-mode cutover |
| J7 | Thresholds outside round 1's confirmed list | [§1.1](05-glossary.md#11-taskstate), [§1.2](05-glossary.md#12-launch_queue), [§1.3](05-glossary.md#13-host_tags), [§1.7](05-glossary.md#17-decisionhold), [§1.11](05-glossary.md#111-turn_budget), [§1.14](05-glossary.md#114-usage_state) | `verified` values; `judgment` for ANSWER_STALE_MIN severity and engine-side turn counting | All are defaults to re-measure on the core's runtime/hosts. STALE_BRIEF_H alert-only (confirmed 12-13) reverses the experiment's FAIL → relaunch. Back-pressure renamed to one knob, OPEN_PR_BACKPRESSURE | STALE_BRIEF_H 3 h `health.sh:71` (T-259), `:707`; LIVE_STAMP_H 6 h / BRIEF_COMMIT_MIN 60 `find-dead.sh:7,9` (T-901); RELAUNCH_MAX 2 + D-150; IDLE_REASON_STALE_H 2 h `health.sh:1446` (T-3316); ANSWER_STALE_MIN 60 `health.sh:991-1008` (T-1586); back-pressure `fill-to-cap.py:100-103,660-665`; BURN_HALF/PACE_SLOW_ROWS `:104-122`; TURN_BUDGET 75 D-180; TURN_CEILING 150 `work/README.md:266` |
| J8 | The `user` class | [§1.3](05-glossary.md#13-host_tags), [flow 1 refusal 20](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `verified` + `confirmed` (hands-off permanent, 2026-12-19) | Removed; refusal 20 removed; "user wants the Windows host" = scoped STOP | ~15 rows, nearly all October, ended dropped / superseded by CI / done as "formality, settled by CI" (T-1825) |
| J9 | Red develop does not hold builds | [§1.3](05-glossary.md#13-host_tags) | `verified` (user 2026-11-25) | Kept | `fill-to-cap.py:124-126`, `9a5bce59a` |
| J10 | Follow-up task priority (and milestone, and goal) | [flow 1 creation table](flows/flow-01-task-lifecycle.md#1-creation), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | Inherits the parent's priority, goal and milestone (goal added in round 7, so a `finished_by` close never closes a goal early) | No precedent; reversible |
| J11 | Fix-round counting | [flow 1 §4.2](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `judgment` — default applied | The core counts dispatched fixer jobs per PR head from its own store | The heading counter (T-2278) was a workaround for prose briefs |
| J12 | Flow 1 UI view per state | [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow) | `judgment` — default applied | Updated: `parked` row gone; `blocked` shows its typed exit and stale-blocked alert; unassigned list added | — |
| J13 | Flow 1 refusal rules | [flow 1 §8](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.15](05-glossary.md#115-brief) | `verified` where a trap / T-id is cited; the rest `judgment`; BRIEF_MAX_LINES as a hard refusal → `judgment`, default changed to a warning | Each refusal labelled inline; refusals 25 (`blocked` without a typed reason) and 26 (unassigned launch) added; round 5: refusal 13 removed (J18), 27 (pause without a reason) added (J22) | README "about 40 lines", never enforced; brief-check prompt "under ~200 lines" (`work/README.md:808`) |
| J14 | Creation-ladder priority details | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | ladder order `verified`; per-source priorities `judgment` — default applied | Harvest step replaced by follow-ups from typed results | `work/README.md:74-82` |
| J15 | Reversibility's three-value scale | [§1.8](05-glossary.md#18-reversibility) | `verified`; rollback-command requirement `judgment` | Kept; irreversible list corrected (new repos out, paid resources in, credentials = judgment) | `work/README.md:88`; `work/memory/feedback_decision_steering.md` (user 2026-10-07); credentials rule `work/README.md:185-190` |
| J16 | STALE_BLOCKED_H threshold (new, round 4) | [§1.1](05-glossary.md#11-taskstate) | `judgment` — default applied | 72 h, a threshold config; the check itself is confirmed | No precedent: the experiment had 33 zombie `blocked` rows at HEAD |
| J17 | Decision deferral without a `parked` decision state (new, round 4) | [§1.7](05-glossary.md#17-decisionhold) | `judgment` — default applied; settled with flow 2 | `open → held` (user event naming the trigger task) replaces `open → parked` | `decisions.md` had a `## Parked` section; J1 removed the row state |
| J18 | `focus` meaning (new, round 5) | [§1.6](05-glossary.md#16-knobs), [§1.2](05-glossary.md#12-launch_queue), [flow 1 refusal 13](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic) | `judgment` — default applied | An eligibility filter only: rows in a focused-away area stay `queued`, ineligible, binding reason `focus`; new rows there are accepted; no queued → paused by focus; refusal 13 removed | The experiment's order 13 refused new rows in a paused area |
| J19 | Generator filler band (new, round 5) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | Generator-origin rows sort after every non-generator eligible row, ordered among themselves by milestone band, priority, overlap, age, id | Carries out the confirmed (2026-12-19) intent that generated work never pre-empts real work |
| J20 | Held decision whose trigger row is dropped (new, round 5) | [§1.7](05-glossary.md#17-decisionhold) | `judgment` — default applied; settled with flow 2 | Returns to `open` | No precedent |
| J21 | DEFAULT_AFTER_H (new, round 5) | [§1.7](05-glossary.md#17-decisionhold), [§1.8](05-glossary.md#18-reversibility) | `judgment` — default applied; exact rule is flow 2's | A reversible `open` decision defaults after 24 h | Experiment answers in its UI: median ~7 h; all answers: median ~27 h (`PuddleDarkFactory/05-steering/decisions-and-steering.md`) |
| J22 | User pause and resume (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine), refusal 27 | `judgment` — default applied | A user pause carries a free-text reason (refused without one); a user `resume` event moves paused → queued | No precedent in the core's UI |
| J23 | `redesign` blocked reason (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder) | `judgment` — default applied (the escalation itself `confirmed` 2026-12-13, Q4) | A fixer-ladder escalation holds the row `blocked`/`redesign`; exit = the decision's answer or default → follow-ups, original `done` with `finished_by`; stale-blocked does not fire while the decision is `open`/`held` | Trigger still open (G14) |
| J24 | Last ordering key: task id ascending (new, round 5) | [§1.2](05-glossary.md#12-launch_queue) | `judgment` — default applied | Kept as the final key so the order is total | `fill-to-cap.py:508` sorts by (priority, table order) only |
| J25 | `late_red_of` link (new, round 5) | [§1.1](05-glossary.md#11-taskstate), [flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules) | `judgment` — default applied | A late-red row links its merged PR through `late_red_of`, not `prs`, so `waiting-on-pr` does not hold it | The experiment used a `late red #<pr>` text marker |
| J26 | Goal states and the close trigger (new, round 7) | [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (the close rule itself `confirmed` 2026-12-19, round 7) | States `open` / `closing` (exit check running) / `closed`; `closing` is entered when the goal has ≥ 1 task and every linked task is `done` or `dropped` with at least one `done`; reopen not included (G23) | Phases sat at "built, exit check pending" for weeks (`phases.md:3`; v0.1 checklist 10/26 gates on 12-03) |
| J27 | Failed exit check (new, round 7) | [§1.19](05-glossary.md#119-goal) | `judgment` — **proposal, not applied** (G20) | Proposal: the goal returns to `open` and the core creates a task from the failure, linked to the goal | The user did not decide this in round 7 |
| J28 | Planner decomposes goals and may add tasks to an open goal (new, round 7) | [§1.17](05-glossary.md#117-generator), [§1.19](05-glossary.md#119-goal), [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation) | `judgment` — default applied | The planner breaks goals into tasks; its rows always link a goal; it may add tasks to an `open` goal | Taken from the recommended option of a different round-7 choice, not the user's own wording |
| J29 | `ingest` job kind (new, round 7) | [§1.10](05-glossary.md#110-model_tier), [§1.19](05-glossary.md#119-goal), [03-context.md](03-context.md#system-boundary) | `judgment` — default applied (the ingest path itself `confirmed` 2026-12-19, round 7) | An input document → proposed goals; tier `complex`; ingest is the document-sized form of the confirmed "feedback" steering form (12-13, Q3) | The user's feedback documents were fed to the orchestrator by hand; no job kind existed |
| J30 | Import maps phases and roadmap rows to goals (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied | MWE phases W1–W10 and `roadmap.md` rows become goals where the source names a feature unit; plan-table tasks link them; prose spec-id citations are not mapped (Q2) | `phases.md` (Status text, exit check, board tasks); `roadmap.md` rows have no ids; `roadmap.py` plan tables (447 T-ids) |
| J31 | Milestone progress from goal states (new, round 7) | [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied | Progress = goals `closed` / `closing` / `open`, and within open goals what is done, open or waiting | Follows from the confirmed "a milestone consists of goals" |
| J32 | Goal-link refusals at creation (new, round 7) | [flow 1 §1](flows/flow-01-task-lifecycle.md#1-creation), [refusals 21, 28](flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), [§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone) | `judgment` — default applied (the milestone derivation is `confirmed`, round 7) | Refused: an unknown or non-`open` goal; a milestone different from the goal's; a generator row declaring a milestone without a goal. Allowed: a user or imported row with a milestone and no goal | ~29 rows rebuilt already-merged work; spec ids cited only in prose (265 of 3,669 rows) |
| J33 | Upkeep generator rows in the filler band (new, round 7) | [§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority), [§1.17](05-glossary.md#117-generator) | `judgment` — default applied | A generated row with no goal sorts in the filler band (J19), first within it (no milestone sorts first, as in the main order) | Operations work ≈ 44 % of the experiment's rows by keyword union |
| J34 | Spec-status mechanics and the `spec-claims.py` checker (new, round 7) | [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status), [§1.19](05-glossary.md#119-goal) | `judgment` — default applied (generated status and computed drift `confirmed`, round 7) | Status per spec id is core data; spec `Status:` lines become a generated view written by a core PR; disagreement = drift report; a goal cites only existing, unique ids; `spec-claims.py` (T-3004) is reference only — its prose-scanning suspect rule is not ported | ~6 drift sweeps (T-817/T-819, T-849, T-1038/T-1062, T-3003, T-3027, T-3175); duplicate ids (UI-145 ×3, T-3499 → `next-spec-id.sh`); D-329 bar text never updated |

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
- **J16** — STALE_BLOCKED_H = 72 h.
- **J17** — a deferred decision goes `held` with exactly one trigger task.
- **J18** — `focus` is an eligibility filter only; new rows in a focused-away area are accepted (the experiment's order 13 refused them).
- **J19** — generator-origin rows sort last, in a filler band after every non-generator eligible row.
- **J20** — a held decision whose trigger row is dropped returns to `open`.
- **J21** — DEFAULT_AFTER_H = 24 h for a reversible `open` decision (flow 2 finalises the rule).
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

J27 (failed exit check → goal reopens + task from the failure) is a proposal and
is **not** applied: it waits for the user (G20).

## Open forks

| # | Decision | Status |
|---|---|---|
| [D-f1](decisions/D-f1-state-store.md) | State store | Decided 2026-12-19 — Postgres |
| [D-f2](decisions/D-f2-action-layer.md) | Action layer | Decided 2026-12-19 — reimplement everything |
| [D-rt](decisions/D-rt-agent-runtime.md) | Agent runtime abstraction | Partly decided 2026-12-19 — v1 includes `claude -p`; a local-model runtime on the Windows desktop is wanted, its shape pending the setup survey (G18); jobs via host agent daemons |

Deferred: [D-seat](decisions/D-seat.md). Resolved: [D-tier](decisions/D-tier-resolved.md).

## Known gaps

Open items, recorded and not resolved here (`PuddleDarkFactory/07-validation-2026-12-19.md`):

Numbers G1–G12 are kept from the pre-split list; G4 and G8 and half of G5 were
resolved in round 3 ([below](#round-3-answers-2026-12-19)); G13–G15 are added from
the round-3 answers and `STATUS.md`; G15 was closed in round 4
([below](#round-4-answers-2026-12-19)); G20–G25 come from the round-7 goal answers
([below](#round-7-answers-goals-2026-12-19)).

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
    harvest/planner refill (harvest → typed-result follow-ups, round 4), folding decision answers, free-text steers, reconciling
    finished workers, STOP lifting, state commit/push, reapers, Dependabot
    backstop) — each item must map to a core `action` or a job kind ([§1.13](05-glossary.md#113-dispatch)).
- **G11.** **Multi-writer git state must not recur.** The experiment's "single writer"
    was not true at the git level: workers pushed briefs, the orchestrator pushed
    state, and plain push became always-rejected → `push-state.sh` (T-3596,
    12-17) (validation §A.9).
- **G12.** **Relaunch-cap backoff schedule** — the investigator's backoff schedule
    (`next_attempt_at`, [§1.2](05-glossary.md#12-launch_queue)) is open. Narrowed in round 5: the original
    row's end state after a task-caused escalation is settled — it closes `done`
    with `finished_by` the follow-up, its brief handed over (verified precedent:
    "finished by T-x", e.g. T-1432→T-1794, T-1522→T-1790; ~21 % of ever-blocked
    rows; [§1.1](05-glossary.md#11-taskstate)).
- **G13.** **Upstream autonomy** — whether filing upstream issues/PRs is
   autonomous is not yet settled. The upstream / dependency-fork tracking
   subsystem is confirmed (2026-12-19) but not designed
   ([06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking-not-designed)).
- **G14.** **Fixer-ladder escalation trigger** — what triggers the escalation to a
   redesign decision (e.g. investigator cycles without progress; Q4,
   [flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
- ~~**G15.** **Q3 historical check**~~ — **done 2026-12-19** (round 4). Of 123
   ever-blocked rows: ~65 % were dependency/decision waits resumed in place; ~21 %
   were worker deaths finished by a new follow-up row (original closed `done`,
   never dropped); 2 hit the relaunch cap (T-2632, T-3620); 33 are still
   `blocked` at HEAD `27b7887b1` as zombies; no script ever unblocked a row
   (`find-dead.sh:138`). Outcome: `blocked` = typed holds with exits, not
   "drop and recreate as universal recovery" ([§1.1](05-glossary.md#11-taskstate)).
- **G16.** **Postgres placement and durability.** Whether Postgres runs on the core
   VM or as a managed instance, and how backups / PITR work; the core must still
   survive power loss with no human step ([principle 4](01-introduction.md#principles); [D-f1](decisions/D-f1-state-store.md)).
- **G17.** **Host agent daemon protocol**: registration, auth, job pull, stream
   format, re-attach after a core restart, and how a desktop host going offline
   is handled ([06-building-blocks.md](06-building-blocks.md#host-agent-daemon)).
- **G18.** **Local-model runtime mechanics.** Harness = OpenCode (confirmed
   2026-12-19); the server is user-started only. Open: how the daemon detects
   availability (e.g. `/health` probe → capability present/absent), how a sudden drop is
   detected (confirmed handling: infrastructure death, not counted, fresh relaunch
   on any runner of the same tier with worktree state in the brief),
   how the single slot is reserved, and how its budget is counted (no
   subscription windows) ([D-rt](decisions/D-rt-agent-runtime.md)).
- **G19.** **Comparison mode** (user idea, confirmed concept 2026-12-19): run one
  task on two runners at once and have a higher-tier judge compare them, so that
  promoting a model to a tier is gated on evidence. Confirmed: the judge's pick
  lands or the judge blocks both; comparison is opt-in per job kind + candidate
  model with a configurable share until 5 samples per cell. Open: what follows a
  double block, the judge's tier and rubric, cost accounting, and how the two
  runs' footprints and reservations interact ([§1.10](05-glossary.md#110-model_tier)).
- **G20.** **Failed goal exit check** ([§1.19](05-glossary.md#119-goal)). What happens when a goal's exit
  check fails is not decided (round 7). Proposal (judgment, J27, not applied):
  the goal returns to `open` and the core creates a task from the failure,
  linked to the goal.
- **G21.** **Goals without an exit check** ([§1.19](05-glossary.md#119-goal)): whether a goal may have
  none (and then closes when its last task finishes) is open.
- **G22.** **Approval of planner and ingested goals** ([§1.19](05-glossary.md#119-goal)). The user answered
  "Both, with an option for ingesting new input that gets put as a goal" against
  an option labelled "Both, with approval" (planner goals need user approval);
  whether planner-proposed and ingested goals need approval was not restated.
  Open; if they do, a goal needs a state before `open`.
- **G23.** **Reopening a closed goal on regression** ([§1.19](05-glossary.md#119-goal)): e.g. a late red on
  one of the goal's PRs, or a drift check finding a built spec id broken. Whether
  a `closed` goal reopens, or a new goal or upkeep row is created instead, and
  what happens to its spec status, is open.
- **G24.** **Goal WIP preference in scheduling** ([§1.2](05-glossary.md#12-launch_queue), [§1.19](05-glossary.md#119-goal)): whether the
  scheduler prefers finishing started goals over starting new ones (and how,
  without breaking the fill mandate) is open. Until decided, a goal adds nothing
  to the order beyond its milestone.
- **G25.** **Exit-check mechanics** ([§1.19](05-glossary.md#119-goal), [§1.10](05-glossary.md#110-model_tier)): the agent exit check's
  tier and rubric; the config shape of a static check and where it runs (core
  or a host with tags).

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
  redesign decision. Applied: [§4.3](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder). **Open:** what triggers the escalation.
- **Q5 — new P0 fixer under usage `stop`** (confirmed): created and queued,
  launched on reset. Applied: [§1.14](05-glossary.md#114-usage_state), [§4.6](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder).

Also open from 2026-12-19: the investigator's backoff schedule ([§1.1](05-glossary.md#11-taskstate), G12).
The original row's end state after a task-caused escalation was settled in round
5 (`finished_by`). The priority of follow-up tasks is applied as a default (J10).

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
