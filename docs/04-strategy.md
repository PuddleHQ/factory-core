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
   - one deliberate usage-limit hit confirms the limit shape (G33): the
     documented `system/api_retry` event with `usage_limit {resets_at,
     rate_limit_type?}`, emitted from Claude Code 2.1.348 with
     `CLAUDE_CODE_RETRY_WATCHDOG` set (verified, docs, 2026-12-20; Claude
     Code pinned at 2.1.348 or newer on work hosts, confirmed 2026-12-20).

   Needs: the event store ([D-f1](decisions/D-f1-state-store.md); the skeleton
   setup checks the Postgres server's backups, J64), flow 5 (job / agent), flow
   6 (landing) in a minimal form, and the host agent daemon protocol (decided
   2026-12-19, G17:
   [06-building-blocks.md](06-building-blocks.md#host-agent-daemon)). Flows 5
   and 6 are drafted ([flow 5](flows/flow-05-jobs-and-runtimes.md),
   [flow 6](flows/flow-06-landing.md)); the remaining holes are closed as
   reversible defaults in the [skeleton specification](#skeleton-specification)
   below. The user reviewed flows 1, 5 and 6 on 2026-12-20, which passed the
   code gate (round 12). The replayable-core constraint and the regression tests of
   the [release gate](06-building-blocks.md#release-gate) bind from this step on.
2. **Cut-down MWE** (confirmed 2026-12-19, round 11): the smallest factory-core
   that can run the factory-factory on itself. Needs: flows 1, 2 (minimal), 4
   (minimal), 5, 6, 8 (minimal), 11 (minimal) and a minimal decision page in
   SvelteKit ([02-constraints.md](02-constraints.md#implementation-language);
   G37). Settled for the MWE (confirmed 2026-12-19, gap closing batches 1 and
   7):
   - **the reservation ledger is built in** ([§1.3](05-glossary.md#13-host_tags); G3) — this overrides
     J52's cut to fixed concurrency, which ran against J3;
   - **re-attach is in the daemon protocol from the start, and the MWE kills
     and relaunches**: on re-register, running jobs are killed and relaunched
     fresh from the brief; adoption is switched on later with no protocol
     change ([06-building-blocks.md](06-building-blocks.md#host-agent-daemon)).

      **Scope settled 2026-12-22** (confirmed, the answers to the questions for flows
   2, 4, 8 and 11, unless labelled). This closes J52:
   - the ingest is in the MWE, and the driver uses it. Goals can also be typed in
     ([flow 11 §5](flows/flow-11-generators-goals.md#5-ingest); J52-Q1, a
     **judgment** reading of the answer to F11-Q7);
   - the core and the daemon run on the user's WSL machine for now, with the
     deployment later (J52-Q2;
     [flow 8 §1](flows/flow-08-recovery.md#1-where-the-parts-run-mwe));
   - the full fixer ladder, with the investigator and the redesign escalation. The
     cut to a single round is dropped (J52-Q3);
   - `held` decisions ([flow 2](flows/flow-02-decisions.md));
   - two generators, the planner and a daily quality review, with no limit on open
     rows ([flow 11 §1.2](flows/flow-11-generators-goals.md#12-generator));
   - milestones that end only when the target repo's release run passes. A goal may
     close below that bar with its faults tracked
     ([flow 11 §7 and §8](flows/flow-11-generators-goals.md#7-exit-check)).

   The user signed off the four flows on 2026-12-22, which opened this step's code gate.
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

### Skeleton specification

*Added 2026-12-20. The holes that stood between the drafted flows and skeleton
code, each closed as a **judgment** — a reversible default, registered in
[07-open-questions.md](07-open-questions.md#judgment-register) (J85–J92) and
shown to the user with the flow review. Confirmed items are labelled. **This section
describes the skeleton as built.** For the MWE, [flow 4](flows/flow-04-scheduling.md)
replaces the minimal flow 4 below (J87), and [flow 8](flows/flow-08-recovery.md)
replaces the minimal flow 8 (J88).*

**Event store** — one append-only `events` table, projections maintained in
the same transaction, versioned event types with upcasters, idempotency keys:
[D-f1 — Event store shape](decisions/D-f1-state-store.md#event-store-shape)
(**judgment**, J85).

**Local Postgres** (**judgment**, J104). Tests and local development run
Postgres from embedded binaries (`postgresql_embedded`, with the binaries
bundled into the build), started and stopped by the test kit. Docker is not
reachable on the work host (verified 2026-12-20: Docker Desktop's WSL
integration is off), so the kickoff's "Postgres in Docker" is replaced. The
embedded major version matches the server's. Production stays on the user's
server ([D-f1](decisions/D-f1-state-store.md#recommendation); confirmed, G16).

**Core CLI** (**judgment**, J86; the CLI itself confirmed 2026-12-19,
walking-skeleton design points). The `core` binary talks to the core's API
over TLS with an **operator token** (the user's or the driver's; the token
decides the event's `actor`). Every command that changes something
carries an idempotency key and is recorded as an event before it takes effect; a
retried command with the same key returns the first result. `core task drop`,
`core task remove-dep`, `core task set-priority`, `core stop`, `core surgery` and `core decision` refuse a key that was first used for something else (F4-J44). The skeleton needs:

| command | records | notes |
|---|---|---|
| `core repo add <owner/repo> --integration-branch <branch> [--installation-id <id>]` | `repo.enrolled {repo, integration_branch, installation_id?, spec_paths[], own: true}` | the GitHub App installation id, absent in the `dev` credential mode (J105); the core then applies the repo settings and checks merge-queue eligibility ([flow 6 §3](flows/flow-06-landing.md#3-required-checks-and-the-merge-queue-s)); no branch name is assumed (J93) |
| `core host add <name> --tags <t,…> [--load-ceiling-pct <n>] [--max-jobs <n>] [--usage-probe <pool>]` | `host.enrolled {host_id, name, tags, token_hash, usage_probe_pool?}` | prints the enrolment token once; the core keeps only its hash (J57); `--usage-probe` makes this host's daemon run that pool's usage probe (below; J97) |
| `core task add --repo <owner/repo> --title <text> --kind worker (--goal <id> \| --maintenance) --priority <P0–P3> --footprint-files <glob,…> --footprint-area <area> [--tags <t,…>] [--deps <id,…>] [--text-file <path>]` | `task.created {task_id, repo, title, text, kind, goal \| maintenance: true, priority, footprint {files[], area}, required_tags[], deps[], source: cli, actor}` | flow 1's creation checks and refusals apply; the skeleton has no goals, so its tasks are `--maintenance` |
| `core task unstick <task> --surgery <S-n> --reason <text>` | `task.unstuck {task_id, reason, actor: driver, class: unstick}`, then `job.created` and `attempt.created {reason: unstick}` | the skeleton's way to clear a red, conflicting, queue-failed or refused PR (F6-J71), an armed PR that GitHub does not queue, once the alert `pr-not-queued` stands for it (F6-J95), a `running` task whose PR cannot be opened, once the alert `effect-failing` stands for it (F6-J36), a `running` or `blocked: not-reproducible` row whose PR somebody merged into another branch than the integration branch (F6-J186), a `blocked: not-reproducible` row with a stuck PR (F6-J103), or a `blocked: relaunch-cap` row (also while an investigator looks into the deaths, which is then cancelled). It creates a **new worker job** on the task's branch (its PR branch when it has one), placed outside the launch-queue check (the gates of [flow 4 §4](flows/flow-04-scheduling.md#4-the-gates) that hold it still apply, F4-J33), not counted toward any relaunch cap. A row of a replaced ruling is refused (F2-J164). In the MWE the fix rounds come first (built; the investigator of a red PR is not), and the command needs an open surgery ([flow 8 §7.2](flows/flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)) (J80, J98; [flow 6 §9](flows/flow-06-landing.md#9-red-conflict-and-late-red), [flow 1 §2](flows/flow-01-task-lifecycle.md#2-the-state-machine)) |
| `core task drop <task> --reason <text>` [MWE] | `task.drop_requested {task_id, reason}`, then `task.state_changed` to `dropped`, `job.finished {cancelled}` for each active job and `pr.close_requested` for each open PR | ends a `queued`, `paused` or `blocked` row for good, and a `running` one whose PR had a failed review of its current head and no verdict on it, or whose PR somebody merged into another branch than the integration branch (F6-J186), or one of a replaced ruling whose PR the core gave up opening or can no longer read (F2-J164). Refused for any other `running` row, for an ended one, for a row whose PR the core still opens, and for one whose PR was closed and opened again. The core closes the open PRs of the row, and the answer names them. The drop of a fix row closes none. It ends the automatic repairs of its PR for good, and the answer says so (F6-J171). ([flow 4 §2](flows/flow-04-scheduling.md#2-waiting-filters), F4-J24, F4-J44, F4-J45) |
| `core task remove-dep <task> <dep>` [MWE] | `task.dep_changed {task_id, dep, to: [], cause: removed}` | the row no longer waits for that task. Refused for a row that has started, and for an edge that the core set itself (F4-J23) |
| `core task set-priority <task> <P0–P3>` [MWE] | `task.priority_changed {task_id, from, to}` | the row and the reviews of its PR take the new place in the launch queue, unless a fixer row pushed the head (F4-J81). A run goes on. The answer says where the row stands now. Refused for an ended row, and for the priority that the row has ([flow 4 §3](flows/flow-04-scheduling.md#3-the-total-order), F4-J65) |
| `core effect retry --reason <text>` | `effect.retried {reason}` | the core tries again every effect on GitHub that it gave up, for example after the token got a missing permission. Refused when no effect is given up. A restart of the core does the same ([flow 6 §6.1](flows/flow-06-landing.md#61-effects-that-keep-failing-s), F6-J36) |
| `core stop set --scope hard\|landing\|repairs\|host-tag=<tag>\|area=<area>\|task-class=<kind>:<area>:<t,…> --until <end> --reason <text>` [MWE] | `stop.set {scope, until, reason}` | with the user's token alone. `hard`: nothing is launched, repairs included. Live runs go on until they end, and merging goes on. `landing`: the core arms nothing and takes out what it armed, and what is ready to land and somebody else queued before the STOP. `repairs`: the core starts and launches no repair of a pull request. `host-tag`: no host with the tag gets a new job. `area` and `task-class`: no such task is launched, and reviews and landings go on. Under each scope but `hard` and `repairs` the repairs of pull requests run, with the reviews of what they push, and under `landing` they do not merge. The end is `45m`, `2h`, `3d` (at most 90 days) or a time with its offset ([flow 4 §4, §10](flows/flow-04-scheduling.md#10-ui-view), F4-J46, F4-J47, F4-J54, F4-J84, F4-J86) |
| `core stop clear --scope <scope>` [MWE] | `stop.cleared {scope}` | with the user's token alone. Refused when no STOP of the scope is on |
| `core decision answer <decision> --draft <n> --option <option> [--note <text>]` [MWE] | `decision.answered {decision_id, draft_no, option_id, note?, by}` | closes the decision with that option. The user's token can do it for every decision. The driver's can only for one that is the driver's, and never with an option that a draft graded `fundamental`. Refused for a draft that is not the newest, for a closed decision, and for another option than the default that applies ([flow 2 §8](flows/flow-02-decisions.md#8-what-the-driver-can-do), F2-J50 to F2-J52) |
| `core decision withdraw <decision> --reason <text>` [MWE] | `decision.withdrawn {decision_id, reason, by}` | closes the decision with no answer. The user's token can do it for every decision, and the driver's only for one that is the driver's. Refused while a task that has not ended needs the decision, and when it has a default |
| `core decision mark-fundamental <decision> --reason <text>`, `core decision mark-irreversible <decision> --reason <text>` [MWE] | `decision.marked_fundamental` or `decision.marked_irreversible {decision_id, reason, by}` | only the user can answer the decision from then on, and no command takes a mark back. A default that applies is suspended: tasks that have not started wait for the answer, and running ones go on. Both tokens can do it. Refused for a closed decision, and for a mark that it has ([flow 2 §8](flows/flow-02-decisions.md#8-what-the-driver-can-do), F2-J80 to F2-J82) |
| `core decision redraft <decision>` [MWE] | `decision.redraft_requested {decision_id, by}`, then `job.created` | one new drafter job writes new options, and an older drafter that still writes is cancelled. Both tokens can do it. Refused for a decision that is closed, that waits for a task, or whose default applies, and for the driver while the first draft, or one that the user ordered, is still being written. What the driver orders for the user's decision keeps every option (F2-J83, F2-J84, F2-J86, F2-J87). A new draft keeps the title, summary and rows of a default's option, and can give it a class (F2-J88) |
| `core decision list [--for user\|driver \| --all] [--sort blocking\|priority] [--skip <n>]`, `core decision next [--for …] [--sort …]`, `core decision show <decision> [--draft <n>]` [MWE] | nothing | reads, with no idempotency key: the questions that wait, the first one of them in full with the command that answers it, and one decision with all its drafts and what happened ([flow 2 §9](flows/flow-02-decisions.md#9-blocked-on-you-two-views)). Both tokens can read |
| `core surgery open --reason <text> --tried <text> [--same-as <task>] [--crash-loop <failed_at> ...]`, and with `--direct` how a core that took no commands was repaired by hand [MWE] | `surgery.opened {surgery_id, reason, tried, same_as?, bug_task, repo, crash_loop?, other_crash_loops[], mode?, repair?}`, then `task.created {source: surgery}` or, with `--same-as`, `task.evidence_added` | the record of a repair of the running factory, which files a bug on the `factory_repo` of `core.toml` ([flow 8 §7.1](flows/flow-08-recovery.md#71-the-surgery-record-mwe)). Both tokens can do it. Refused without `--tried` or `--direct`, and without an enrolled `factory_repo` when it needs a new bug |
| `core surgery close <surgery> --outcome resolved\|failed\|escalated [--detail <text>]` [MWE] | `surgery.closed {surgery_id, outcome, detail}` | once for each surgery. Both tokens can do it |
| `core surgery list` [MWE] | nothing | a read, with no idempotency key: every surgery, the open ones first |
| `core status` | nothing | a read, with no idempotency key: the STOPs that are on, the open surgeries, whether one can be opened, the tasks with their PRs and each PR's review, the jobs without a task, hosts, pools and alerts, and how many questions wait for a person ([flow 5 §11](flows/flow-05-jobs-and-runtimes.md#11-ui-view), [flow 6 §14](flows/flow-06-landing.md#14-ui-view)) |
| `core queue` [MWE] | nothing | a read, with no idempotency key: the usage pools against their pacing line, the held `unstick` requests, and every waiting task and review in launch order with what holds it and since when ([flow 4 §10](flows/flow-04-scheduling.md#10-ui-view), F4-J71) |
| `core page` [MWE] | nothing | prints a link to the page of the decisions that works once, for the person of the token, and ends the last session of this person there. It says when that session began, and whether the last link was used twice. It is no event and has no idempotency key ([flow 2 §12](flows/flow-02-decisions.md#12-ui-view), F2-J184) |
| `core judgment show V-<n>` | nothing | a read, with no idempotency key: a verdict of the factory, its reason, each finding with its id and each answer to the last verdict, the rating of a judge with what it looked at, and its flag ([flow 2 §1.4](flows/flow-02-decisions.md#14-judgment-record)) |
| `core judgment flag V-<n> --reason <text>` [MWE] | `judgment.flagged {judgment_id, reason, by}` | records that the judgment is wrong, and changes nothing else. Both tokens can do it. Refused for a judgment that has a flag (F2-J85) |

The CLI escapes what a person at a terminal would not see: control characters, line
separators, spaces other than the ASCII one, and the characters that Unicode shows as nothing,
such as zero-width ones and those that change the direction of text. The usage errors of the
argument parser are not escaped. They repeat only what the person typed. Titles and waits are
printed in quotes. So a text from outside cannot start a line of the output, move the cursor
or close its quotes. It can start a row of the screen when the terminal wraps a long line. To
see the lines as they are, pipe the output to `less -S`.

**Tick** (**judgment**, J87). The core reconciles **on every recorded input
event** (a daemon message, a CLI command, a GitHub observation) and on a
**periodic tick every 15 s** (TICK_S) as the backstop. Each pass first appends
`tick.clock {tick_no, now, trigger}`, so decisions read only recorded time.
Placement walks the computed launch queue ([flow 5 §2.1](flows/flow-05-jobs-and-runtimes.md#21-placement)).
**Minimal flow 4 for the skeleton:** the eligible set is `queued` rows with
their deps `done`, not in backoff and with no STOP applying; the order is
priority, then creation order (FIFO); admission is the reservation fit of
[§1.3](05-glossary.md#13-host_tags); a row that does not fit does not block a smaller row behind it.

**Core restart order — minimal flow 8** (**judgment**, J88):

1. Load the projections (rebuild one from the events when its stored version
   is behind the code's), and append `core.booted`.
2. Accept daemon re-registrations. Skeleton and MWE policy: every running
   attempt a daemon reports is killed and relaunched fresh, cause
   `core-restart`, not counted (confirmed, batch 7; J78).
3. Resume open GitHub intents idempotently: for each intent with no read-back,
   **read GitHub first** (does the PR exist, is auto-merge on, is it merged),
   record the read-back, and repeat the call only if the read shows it did not
   happen ([flow 6 §2](flows/flow-06-landing.md#2-pr-creation-from-the-branch-report-s)).
4. Start ticking. Hosts that have not re-registered are not placed on.
   **Host-lost timers start only after the core has been up HOST_LOST_MIN**
   (10 min), which is the core-up counting of
   [flow 5 §1.4](flows/flow-05-jobs-and-runtimes.md#14-host).

**Hung runs** (**judgment**, J89): an attempt with no runtime event for
RUN_IDLE_MIN (default 20 min), or past a wall-clock cap per kind (default 3 h
for a worker), is killed; the cause is `unknown`, which counts, unless a usage
signal explains it. The idle clock does not run while a tool call is open
(a `tool_use` with no result yet); then only the wall clock applies
(confirmed 2026-12-20, "Pause idle clock in tool calls")
([flow 5 §7.5](flows/flow-05-jobs-and-runtimes.md#75-hung-runs)).

**The deliberate usage-limit hit** (the measure confirmed, round 11, G33; the
procedure **judgment**, J90). At a time the user chooses, the skeleton runs
cheap jobs back to back on the subscription until the 5 h window's limit hits.
The daemon records the exit code and signal, the stderr tail, the stream-json
tail with the last `result` or error event, and the timing against the
`usage.sampled` events around it (when the feed showed the limit versus when
the run stopped). The run should emit the documented `system/api_retry`
`usage_limit` event; the hit confirms that shape, and the captured stream is
stored as a test fixture for the adapter's limit parser
([flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s)). Until it is
captured, and for any exit without that event, an unrecognised exit is checked against the usage feed
([flow 5 §7.2](flows/flow-05-jobs-and-runtimes.md#72-an-unrecognised-exit-before-g33-is-captured)),
keeping in mind that the feed can lag the real limit by hours (on 12-12 by
about 5.5 h; puddle-workspace `.scratch/watchdog/log` and `headless.log`: the headless attempt hit the weekly limit at 16:04Z on 2026-12-12 and `usage.sh` first reported the stop line at 21:29Z; verified in the 2026-12-19 survey).

**The usage probe** (confirmed 2026-12-20, "probe only, hard fail"; the
daemon side **judgment**, J97; job streams as a second source confirmed
2026-12-20, details **judgment**, J102). The usage feed comes from a probe: the
daemon of the host enrolled with `--usage-probe` supervises an interactive
`claude` session in tmux whose status line writes `~/.claude/usage.json`.
Every USAGE_PROBE_MIN (10 min) it clears the context, sends a cheap prompt,
and ships the refreshed sample as `usage.sampled`; it restarts a dead probe and
reports `usage.probe_down` / `usage.probe_restarted`. Each `claude -p` run
also ships its `rate_limit_event` windows as `usage.sampled` with source
`job-stream`. No fresh sample from either source within
USAGE_FRESH_MIN (20 min) makes the subscription pool `stale`: no new launches
in that pool, P0 included; running jobs continue; the user is alerted; local
pools are unaffected; nothing is estimated
([§1.14](05-glossary.md#114-usage_state),
[flow 5 §1.6](flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime)).

**Transport security** (**judgment**, J91). The daemon's gRPC stream is TLS
end to end: traefik terminates TLS and speaks h2 on the route, or passes TLS
through to the core. Never plaintext h2c with bearer tokens.

**Setup checklist** (**judgment**, J92: the list; items confirmed where
labelled). Each item is done once and its result recorded in `STATUS.md`:

1. An organization the user owns, with the factory-core repo in it as a
   public repo (confirmed 2026-12-20). **Done 2026-12-20:**
   `PuddleHQ/factory-core` is public, integration branch `master` (verified,
   `gh repo view`; the user is `admin` of PuddleHQ, plan `team`).
2. The merge queue enabled on the integration branch's ruleset, and every
   required workflow triggered on `merge_group` as well as `pull_request`
   (F6-J4). If the queue cannot be enabled, the fallback merge applies (J84).
3. The GitHub App created by the user and installed on the repo, with the
   permissions of decision D (confirmed 2026-12-20): job tokens
   `contents:write`, plus `workflows` for a footprint that declares
   `.github/workflows`; the core's token `pull_requests:write`,
   `administration`, `actions:write`, `checks:read`, plus `contents:write`
   for enabling auto-merge and the fallback merge (**judgment**, J95: verify
   here that these suffice). Its private key stored
   encrypted in Postgres, the key a systemd credential on the core VM
   (confirmed 2026-12-20).
4. The Postgres snapshot atomicity check (ZFS or btrfs), else a nightly
   `pg_dump` (J64); a separate database and role for this instance.
5. The TLS route for the daemon's gRPC stream on traefik, checked with a gRPC
   health call from the host.
6. `claude` logged in on the work host under the daemon's user, and
   `claude --version` answering **2.1.348 or newer** (confirmed 2026-12-20;
   J103). Verified 2026-12-20 for the user's account: the work host runs
   2.1.353, and the `-p` checks ran on the subscription login. Check again if
   the daemon runs under another user.
7. The usage probe (confirmed 2026-12-20; the checks **judgment**, J97).
   **Verified 2026-12-20** (`STATUS.md`, "`claude -p` setup checks"): tmux
   3.5a is installed; the status-line JSON carries `rate_limits.five_hour` and
   `seven_day` (`used_percentage` an integer, `resets_at` in epoch seconds),
   present before the first prompt, so the plan delivers them; the script
   reruns about 1 s after each response and every `refreshInterval`, and
   `/clear` triggers a run. Still open: whether an idle refresh sees usage
   spent elsewhere, since 1 % steps are too coarse to tell. The checks:
   - the account's plan is Pro, Max or Ultra, since only those plans deliver
     `rate_limits` to the status line (verified, docs, 2026-12-20);
   - tmux installed on the probe host, and the daemon able to start and
     supervise the probe's tmux session under its user;
   - the status-line script writes `~/.claude/usage.json` with
     `rate_limits.five_hour` and `rate_limits.seven_day` (`used_percentage`,
     `resets_at`), and the probe's settings set `refreshInterval`;
   - **the status line refreshes `rate_limits` after the probe's prompt**: send
     a prompt, spend some usage elsewhere, send another, and check that the
     numbers and the write time move. The docs do not say whether
     `refreshInterval` alone refreshes them without a new response; the design
     assumes it does not and prompts every USAGE_PROBE_MIN. If the numbers do
     not move after a prompt, the probe cannot work and the pool stays `stale`.
8. The stream-json mid-run input check: `claude -p --input-format
   stream-json` accepts a user message mid-run
   ([flow 5 §8.2](flows/flow-05-jobs-and-runtimes.md#82-the-checkpoint-directive-mwe)).
   **Verified 2026-12-20:** a message written mid-run is applied at the next
   tool-result boundary of the same run. With stdin open the process does not
   exit after `result`, so the adapter closes stdin then
   ([flow 5 §4.1](flows/flow-05-jobs-and-runtimes.md#41-claude--p-s)).
9. Token expiry: installation tokens last 1 h (verified, GitHub docs); a job
   that runs past an hour still pushes, because the daemon asks for a fresh
   token before each push, and whenever under 10 min remain (F5-J15).
10. The deliberate usage-limit hit (above).

### Which flows are drawn with the user

Per the confirmed design split "mix" (2026-12-19, round 10): flows **2, 4, 5,
6, 8 (minimal) and 11** are drawn with the user. Flows **3, 7, 9 and 10** are
drafted by the self-hosting factory (step 3) through research → decisions. Those
decisions follow the normal default rules. A `fundamental` one goes to the user, and the
driver may mark one so (confirmed 2026-12-22). This replaces round 10's rule that no
agent-drafted design is applied before the user reviews it. The user still does "a
final signoff on flows". Evidence cited
for the split: architecture and process recommendations were taken 6 % of the
time in the experiment and 45 % in this design's rounds (STATUS, round 10).
Flows 1, 5 and 6 are drafted and were reviewed by the user on 2026-12-20. Flows
2, 4, 8 and 11 were drafted on 2026-12-22 from the user's answers and signed off by
the user the same day ([flows/README.md](flows/README.md)).

Driver (confirmed 2026-12-19, round 13): a dedicated local agent session builds
steps 1–2 and then operates the MWE until the factory-factory handover (step 3).
It is never part of the loop
([06-building-blocks.md](06-building-blocks.md#driver-bootstrap-operator)).

Code gate (**confirmed 2026-12-19, round 12**; was J53): "implementation starts only after the glossary and
the flows are drawn" now applies per step — a step's code starts once the
user-drawn flows that step needs are drawn and reviewed; flows 3, 7, 9 and 10
do not block steps 1 and 2. The gate of step 2 opened on
2026-12-22, when the user signed off flows 2, 4, 8 and 11.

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
3. flows not yet drawn (3, 7, 9 and 10);
4. the build-order contradiction — resolved by round 11's confirmed order above.

### Superseded: stages A–D

History: until 2026-12-19 the build order was stages A (state + vocabulary in
shadow mode against the live workspace), B (scheduler, job runner, gates), C
(landing and cleanup) and D (judgment jobs, UI, retro), with shadow mode
first. Round 11 (confirmed) superseded it with the steps above; shadow mode
moved to step 4. Gap closing batch 5 (confirmed 2026-12-19, G32) then dropped
shadow mode altogether: step 4 is the one-time import, followed by the single
cutover.
