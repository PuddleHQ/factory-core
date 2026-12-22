# Context

## System boundary

- **Inside:** the deterministic core — scheduler, job runner, lander, state
  store, web UI, generators ([06-building-blocks.md](06-building-blocks.md)). It
  runs on a separate small always-on VM / cloud box ([§0 principle 4](01-introduction.md#principles)).
  For now it runs on the user's WSL machine (confirmed 2026-12-22, a temporary
  override).
- **The driver** is the factory's user, and the user steers the driver (confirmed
  2026-12-22, [two loops](01-introduction.md#two-loops)). "The user" below means the
  driver, except for `fundamental` and irreversible decisions and user-only knobs.
- **The user** writes only through the web UI or the core CLI, which emit events the
  core applies ([glossary header](05-glossary.md)). Steering takes few forms: a
  free-text input (tentatively "feedback") and answering decisions; no terminal
  chatting (confirmed 2026-12-13, Q3; `STATUS.md`). The user also creates goals
  and can hand in input documents that an `ingest` job turns into proposed goals
  (confirmed 2026-12-19, round 7; [§1.19](05-glossary.md#119-goal)); ingest is the document-sized
  form of feedback (confirmed 2026-12-19 (defaults review), J29).
- **Jobs** run on agent runtimes behind a runtime interface ([§2 flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)). A
  job writes only its own brief ([§1.15](05-glossary.md#115-brief)) and changes state only through a typed
  result ([§1.13](05-glossary.md#113-dispatch)).
- **Other core instances.** A second instance of the core, the
  **factory-factory**, works on the factory-core repo on its own pinned version
  and state DB; the two instances share one account's usage windows and are
  unaware of each other (confirmed 2026-12-19, rounds 8c and 8d;
  [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path)).
  Until it exists, the user builds the walking skeleton and the cut-down MWE
  with interactive agent sessions outside the puddle factory (confirmed,
  rounds 8 and 11).

## External systems

| system | role | defined in |
|---|---|---|
| GitHub | PRs, checks, merge queue; the source of truth for merges (G9); a GitHub App owned by the user, whose short-lived per-job installation tokens are the only GitHub credential a host ever holds, while the core opens PRs and the minimal lander merges through the merge queue with auto-merge (confirmed 2026-12-19, walking-skeleton design points); the release-environment approval is the only owner-gated release step and the puddle release gate (round 12); a GitHub Actions workflow on factory-core builds releases; feedback issues on factory-core carry the puddle factory's input to the factory-factory (G28) | [§1.1](05-glossary.md#11-taskstate) (`prs`), [user contract](01-introduction.md#user-contract), [known gap G9](07-open-questions.md#known-gaps) |
| Agent runtimes | run jobs: `claude -p` first, local Qwen through OpenCode on the Windows desktop; one usage pool per runtime | [D-rt](decisions/D-rt-agent-runtime.md), [§1.14](05-glossary.md#114-usage_state) |
| Hosts | build boxes, a Windows host, remote workspaces — each runs a host agent daemon that enrols with a token and holds one outbound gRPC stream to the core | [§1.3](05-glossary.md#13-host_tags), [06-building-blocks.md — Host agent daemon](06-building-blocks.md#host-agent-daemon) |
| Postgres server | the user's NAS or existing server, and for now this machine (confirmed 2026-12-22); holds each core instance's database; its existing backups are the durability (confirmed, gap closing batches 5–6) | [D-f1](decisions/D-f1-state-store.md), [02-constraints.md — Resilience](02-constraints.md#resilience) |
| Usage feed and limit errors | 5 h / 7 d usage samples; a limit error outranks the feed | [§1.14](05-glossary.md#114-usage_state) |
| puddle-workspace | the experiment; its open tasks, decisions and spec status are imported once before the single cutover (build step 4), and its history stays a read-only archive (confirmed, gap closing batch 5, G32; shadow mode dropped) | [04-strategy.md — Build order](04-strategy.md#build-order) |
| Product spec | `docs/arch/spec/*.md` (in puddle-workspace), 768 requirement ids such as `PX-12`; goals cite them, and their status is generated from goal closes | [§1.19](05-glossary.md#119-goal), [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status) |
| factory-core releases | pinned released versions of this core; each running factory upgrades only through the [release gate](06-building-blocks.md#release-gate) (regression tests) with one-step rollback; the factory-factory auto-deploys its own versions, on probation until 3 job results are applied and one PR has landed (confirmed, round 10 and gap closing batch 7); the puddle factory gets a version only through the release gate with the user's approval (confirmed, rounds 10 and 12) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path), [02-constraints.md](02-constraints.md#separate-builder-and-pinned-versions), [known gap G28](07-open-questions.md#known-gaps) |
| Usage feed (account-wide) | both core instances pace on the same account's 5 h / 7 d usage; each reads it from its own usage probe, run by one of its daemons (G30 closed; the probe confirmed 2026-12-20) | [§1.14](05-glossary.md#114-usage_state) |
| Upstream projects | forks of dependencies, upstream issues; each filing waits for the user's approval in the upstream tab, fork patches proceed (confirmed, G13) | [06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking) |

## What dissolves, and why

These were artifacts of an LLM orchestrator session; the core replaces them:

- `memory/` and `traps.md` → rules become checks, config and tests.
- `handoffs/` → the event log and boot reconciliation replace restart notes.
- `## Now` → a rendered UI view.
- Receipts and the `work` single-writer command family → the core owns all writes;
  the event log is the audit trail.
- `board.md` / `decisions.md` as hand-edited state → generated views or the web UI
  ([D-f1](decisions/D-f1-state-store.md): Postgres, decided 2026-12-19).
- The orchestrator's LLM `do:` surface → actions, job kinds, generators and the
  host daemon ([below](#the-orchestrators-llm-surface-mapped)).

### Dissolved artifacts

*Glossary entry 1.16 — defined here only.*

The LLM-session artifacts and their mechanical replacements:

| was | becomes | rule |
|---|---|---|
| `memory/`, `traps.md` | gate-table entries and checks in code | every rule names its check; a rule with no check is a defect the retro proposes to fix (the experiment's prose-only queue, closed) |
| incidents | regression tests | each incident becomes a test or a self-test case, not a prose entry |
| `handoffs/` | boot reconciliation ([§2 flow 8](flows/README.md)) | state is the store; a restart reads state, not notes |
| `## Now` | a rendered dashboard view | derived from state every tick, never hand-written, never stacked |
| receipts | the event log | every write is an append-only event (who, what, sha); the log is the audit trail |
| hand-edited `board.md`/`decisions.md` | the web UI ([§2 flow 10](flows/README.md)) | hand edits are impossible because there is no file to edit |

**Write owner:** the core renders all views; the event log is append-only and
owned by the core.

## The orchestrator's LLM surface, mapped

*G10, closed 2026-12-19 by confirmed decisions (`STATUS.md`, gap closing): every
item of the experiment's LLM `do:` surface maps to a core action, a job kind, a
generator or the host daemon, or dissolves.*

The **Source** rows are **verified**: they are the three layers of
`PuddleDarkFactory/03-machinery/core-loop.md` §6 — (a) explicit `do:` lines
(`tick-report.py` line numbers, unchanged between `27a0be5d7` and `816608f5f`),
(b) judgments hidden inside `run:` lines, (c) README steps outside ACTIONS.
**Action** means deterministic core code ([§1.13](05-glossary.md#113-dispatch)). The **Becomes** column
is labelled per row: `confirmed` where an earlier decision already settles it,
otherwise judgment (J66), taken from the gap-options draft of 2026-12-19; the
J66 rows were accepted as-is and are confirmed 2026-12-19 (defaults review).

| Source | Item | Becomes | Label |
|---|---|---|---|
| a l.210 | health did not finish | **Action:** each probe runs with a timeout; a probe that does not finish records `unknown`, which raises an alert | J66, confirmed 2026-12-19 (defaults review) |
| a l.215 | ~100 health FAIL/WARN kinds | **Action:** each probe has a coded verdict and remedy (D-f2: keep the probes, reimplement the verdicts). A remedy that needs judgment becomes a P1 alert row (job kind worker or investigator). A FAIL kind with no coded remedy becomes an alert row and a porting defect | D-f2 confirmed; remedy routing J66, confirmed 2026-12-19 (defaults review) |
| a l.276 | lander landed: put #PR in the row | **Action:** the core opens or updates the PR from the daemon's branch report and sets `prs` in the same step; cleanup actions follow | `prs` column confirmed (Q2); the core opens PRs from the branch report, confirmed 2026-12-19 (walking-skeleton design points) |
| a l.282 | lander failed: write a fixer prompt | **Action** creates a P0 row; **job: fixer**, its prompt rendered by the core | confirmed (P0 fixers, [§1.5](05-glossary.md#15-priority); flow 1 §4) |
| a l.334 | accept or override a fix-unattended skip | **Action:** the coded re-arm and re-land limits ([flow 1 §4](flows/flow-01-task-lifecycle.md#4-the-fixer-round-ladder)); the user can drop the row | verified (T-2870) |
| a l.339 / l.342 | develop-fixer / develop-unread | **Action:** a P0 red-develop row; an unreadable run is retried through the API, and if it stays unreadable it is a failing health probe | P0 confirmed (J2); retry J66, confirmed 2026-12-19 (defaults review) |
| a l.358 | relaunched twice: set blocked | **Action:** `blocked` / `relaunch-cap`; **job: investigator** classifies the deaths | confirmed 2026-12-19 ([§1.1](05-glossary.md#11-taskstate)) |
| a l.393 | close-merged cleanup lines | **Action on the daemon:** remove the worktree, kill the process group (daemon commands, G17) | J66, confirmed 2026-12-19 (defaults review) |
| a l.408 | late red: create a P1 row | **Action:** a row with `late_red_of` (J25); ids from a core sequence | confirmed 2026-12-19 (defaults review; J25) |
| a l.439–441 | harvest and planner when under 4 eligible | Harvest becomes the typed `follow_ups` field; the planner is a **generator** (job: planner) fired by its own cadence and when the queue runs dry | confirmed (round 4, J4); cadence and firing rule confirmed 2026-12-19 (defaults review, J4 changed) |
| a l.443 | invent N rows from the 4b sources | **Action:** rows are created when their events arrive, and the total order of [flow 4 §3](flows/flow-04-scheduling.md#3-the-total-order) decides what runs (the ladder is gone); the judgment parts are **generator jobs**: quality review in the MWE, security review and e2e growth in v1 | generator set confirmed (round 4; MWE set 2026-12-22, F11-Q1); the ladder dropped, confirmed 2026-12-22 (F4-Q7) |
| b l.247 | fold a decision answer into board and docs | **Action:** answer → `carried_by` rows queued ([§1.12](05-glossary.md#112-carried_by)); doc edits are a carried **worker** task that opens a PR | J66, confirmed 2026-12-19 (defaults review) |
| b l.249 | interpret a free-text steer | **Job: steward** (flow 7); a document goes to **job: ingest** | steward confirmed (Q3); ingest confirmed 2026-12-19 (defaults review; J29) |
| b l.420 | file a fixer row per red CI | **Action:** a red result creates a row; flaky tests go to the outranking set | outranking set confirmed (round 8b); full-CI schedule confirmed (G6) |
| b l.367/374/436 | spawn the printed Agent prompts | **Action:** dispatch is one transaction (job, attempt, reservation) followed by the daemon's claim; no gap between stamp and spawn | claim once per (job, attempt) confirmed (G17); transaction confirmed 2026-12-19 (defaults review; J56) |
| c | reconcile finished workers | **Action:** apply the typed result from the daemon's result message | confirmed ([§1.13](05-glossary.md#113-dispatch)) |
| c | sandbox-reap, local-reap | **Action on the daemon**, given the task → status list (D-f2 seam) | J66, confirmed 2026-12-19 (defaults review) |
| c | `pr-status --dependabot` | **Action:** Dependabot PRs become rows; patch and minor bumps are small work | small work confirmed (round 8b) |
| c | archive-split | **Action:** the archive step ([flow 1 §6](flows/flow-01-task-lifecycle.md#6-archive)) | J66, confirmed 2026-12-19 (defaults review) |
| c | `usage.sh` before launch, judging exit 2 | **Action:** `usage.sampled` events from the usage probe a host daemon supervises and from the `claude -p` job streams, with the `stale` state ([§1.14](05-glossary.md#114-usage_state)) | confirmed (G30); the probe and the hard-fail stale rule confirmed 2026-12-20 (replaces J55); job streams as a second source confirmed 2026-12-20 (J102) |
| c | lifting a STOP | **Action:** a `checkable` end is evaluated each tick; a `user(...)` end is lifted by a user event | confirmed ([§1.6](05-glossary.md#16-knobs)) |
| c | `## Now`, idle reason, report prose | **Action:** views rendered from state; `idle_reason` is computed | confirmed ([§1.16](#dissolved-artifacts)) |
| c | decision hygiene 5–5c | Detail docs go to **job: decision-drafter**; ordering and Open versus Held are an **action** | J66, confirmed 2026-12-19 (defaults review) |
| c | CronCreate, `wait-wake`, session start | **Dissolve:** the core daemon's own tick timer plus the watchdog (flow 8) | confirmed (core on a VM, principle 4) |
| c | daily quality review | **Generator** (job: quality review) | confirmed (round 4) |
| c | Monday tier-report verdicts | **Action:** the rotation report ([§1.10](05-glossary.md#110-model_tier)); the verdict is the user's config change | tier map as user config confirmed (D-tier) |
| c | commit and push state files | **Dissolve:** Postgres ([D-f1](decisions/D-f1-state-store.md)) | confirmed |
| — | worker supervision by the session | **Host daemon:** process groups and death reports | confirmed (host daemon, round 5) |

Every item maps to something. The only follow-on work is the per-kind remedy
table for the health FAILs, which is porting work under D-f2 and needs no user
choice.
