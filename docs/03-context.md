# Context

## System boundary

- **Inside:** the deterministic core — scheduler, job runner, lander, state
  store, web UI, generators ([06-building-blocks.md](06-building-blocks.md)). It
  runs on a separate small always-on VM / cloud box ([§0 principle 4](01-introduction.md#principles)).
- **The user** writes only through the web UI, which emits events the core
  applies ([glossary header](05-glossary.md)). Steering takes few forms: a
  free-text input (tentatively "feedback") and answering decisions; no terminal
  chatting (confirmed 2026-12-13, Q3; `STATUS.md`). The user also creates goals
  and can hand in input documents that an `ingest` job turns into proposed goals
  (confirmed 2026-12-19, round 7; [§1.19](05-glossary.md#119-goal)); ingest is the document-sized
  form of feedback (**judgment**, J29).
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
| GitHub | PRs, checks, merge queue; the source of truth for merges; the release-environment approval is the only owner-gated release step | [§1.1](05-glossary.md#11-taskstate) (`prs`), [user contract](01-introduction.md#user-contract), [known gap G9](07-open-questions.md#known-gaps) |
| Agent runtimes | run jobs: local `claude -p` first, hybrid remote/local wanted | [D-rt](decisions/D-rt-agent-runtime.md) |
| Hosts | build boxes, a Windows host, remote workspaces — register with tags | [§1.3](05-glossary.md#13-host_tags) |
| Usage feed and limit errors | 5 h / 7 d usage samples; a limit error outranks the feed | [§1.14](05-glossary.md#114-usage_state) |
| puddle-workspace | the experiment; read in shadow mode (build step 4) before cutover; not running at present (user, round 11), so shadow mode may replay its recorded trail and git history (G32) | [04-strategy.md — Build order](04-strategy.md#build-order) |
| Product spec | `docs/arch/spec/*.md` (in puddle-workspace), 768 requirement ids such as `PX-12`; goals cite them, and their status is generated from goal closes | [§1.19](05-glossary.md#119-goal), [06-building-blocks.md — Spec status](06-building-blocks.md#spec-status) |
| factory-core releases | pinned released versions of this core; each running factory upgrades only through the release gate (regression tests) with one-step rollback; the factory-factory auto-deploys its own versions with automatic rollback; the puddle factory gets a version only through the release gate with the user's approval (confirmed, round 10) | [06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path), [02-constraints.md](02-constraints.md#separate-builder-and-pinned-versions), [known gap G28](07-open-questions.md#known-gaps) |
| Usage feed (account-wide) | both core instances pace on the same account's 5 h / 7 d usage; where a separate-VM instance reads it is open | [§1.14](05-glossary.md#114-usage_state), [known gap G30](07-open-questions.md#known-gaps) |
| Upstream projects | forks of dependencies, upstream issues — not designed | [06-building-blocks.md](06-building-blocks.md#upstream--dependency-fork-tracking-not-designed) |

## What dissolves, and why

These were artifacts of an LLM orchestrator session; the core replaces them:

- `memory/` and `traps.md` → rules become checks, config and tests.
- `handoffs/` → the event log and boot reconciliation replace restart notes.
- `## Now` → a rendered UI view.
- Receipts and the `work` single-writer command family → the core owns all writes;
  the event log is the audit trail.
- `board.md` / `decisions.md` as hand-edited state → generated views or the web UI
  (pending fork 1, [D-f1](decisions/D-f1-state-store.md)).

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
