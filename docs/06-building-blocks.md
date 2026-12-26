# Building blocks

The parts of the core, derived from the glossary, the flows and the decisions.
Each block names where its behaviour is defined; nothing here is new design,
except the round-7 spec-status mechanics, labelled confirmed 2026-12-19 (defaults review; J34), the
factory-factory and release path (rounds 8b–8d), and the gap-closing decisions of
2026-12-19 (batches 1–7: the daemon protocol, result handling, exit checks,
upstream, the factory-feedback path, the driver's bounds), and the
walking-skeleton design points of 2026-12-19 (GitHub App tokens, the minimal
lander, the core CLI), and the flow 5/6 cross-check of 2026-12-20 (decisions
A–F, secrets, the skeleton holes as judgments J79–J94), and the usage probe
and the final-review fixes of 2026-12-20 (J97–J99), and the user's flow
review of 2026-12-20 (J100–J105), and the MWE flows
[2](flows/flow-02-decisions.md), [4](flows/flow-04-scheduling.md),
[8](flows/flow-08-recovery.md) and [11](flows/flow-11-generators-goals.md) of
2026-12-22 (signed off the same day), labelled per item.

## Scheduler

Computes `launch_queue` every tick from state: the eligibility predicate and the
total order ([§1.2](05-glossary.md#12-launch_queue), [§1.5](05-glossary.md#15-priority)), host admission by tags and reservation ([§1.3](05-glossary.md#13-host_tags)), file
overlap and the area cap ([§1.4](05-glossary.md#14-footprint)), usage pace and reserve per runtime pool ([§1.14](05-glossary.md#114-usage_state)).
Reservations are a lease ledger tied to each job's attempt — and through the
job's task link to the task that spawned it — built into the MWE
(confirmed 2026-12-19, gap closing batch 1, G3; shape confirmed 2026-12-19 (defaults review), J56; keyed by
(job_id, attempt), **judgment**, J69). The order puts P0
first, then the outranking set inside the maintenance lane (failing signals,
`high`/`critical` security findings, small work that is not generated), then the
milestone band with the rest of the maintenance lane alongside goal work and started
goals first within a priority (confirmed 2026-12-19, rounds 7b, 8b and 9). Generated work
goes by its priority (confirmed 2026-12-22). Waiting filters
decide which rows and jobs are candidates, and gates decide which candidates
launch. A held candidate names its `binding`, and a pass that stops filling names
its `idle_reason`. The generators are consulted when there are no candidates
([§1.2](05-glossary.md#12-launch_queue), [§1.17](05-glossary.md#117-generator)). Flow:
[flow 4](flows/flow-04-scheduling.md).

## Decisions

A job that cannot answer a question puts it in its typed result. The core raises a
decision, a `decision-drafter` job writes the options, and the default gate
decides: `easy` applies at once, `moderate` after a separate judging pass agrees,
`fundamental` and irreversible wait for the user, and the driver answers the rest
(confirmed 2026-12-22; that every `fundamental` one is the user's is **judgment**,
F2-J18). A ruling creates its rows in the same transaction. The core keeps
every factory judgment with its verdict and reason, so the driver can flag it. Flow:
[flow 2](flows/flow-02-decisions.md).

## Job runner

Dispatches every `job` line to an agent runtime through the runtime interface
([§1.13](05-glossary.md#113-dispatch), [§2 flow 5 note](decisions/D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)); renders the brief into the job prompt ([§1.15](05-glossary.md#115-brief)); counts
turns and tokens from the runtime stream and issues the checkpoint directive
([§1.11](05-glossary.md#111-turn_budget)); receives typed results, which only propose transitions ([§1.1](05-glossary.md#11-taskstate)). Dead and
checkpointed jobs are relaunched fresh, never resumed, except the one bounded
result resume below
([flow 1 §5](flows/flow-01-task-lifecycle.md#5-relaunch-not-resume)). Jobs reach
hosts only through the host agent daemon (below). Every job has a `job_id` and
an optional task link (**judgment**, J69). **Result handling**
(confirmed 2026-12-19, gap closing batch 2, G7): a result is repaired inside the
live run — `claude -p` through `--json-schema`, whose native in-run retries
return it as `structured_output`, and OpenCode through the daemon MCP tool
`submit_result`, which returns validation errors for the agent to resubmit; the
daemon normalises both into one result message ([§1.13](05-glossary.md#113-dispatch)). A run that
still ends without a valid result is resumed once, briefly,
if its session is small (RESULT_RESUME_MAX_TOKENS, 3 turns), otherwise it is a
death `invalid-result` and the task relaunches fresh with the errors as a hint
([§1.11](05-glossary.md#111-turn_budget)). Every requeue after an infrastructure death backs off by
cause ([§1.1](05-glossary.md#11-taskstate); G12).

**GitHub access per job** (confirmed 2026-12-19, walking-skeleton design
points). A **GitHub App owned by the user** is installed on the factory's repos.
For each job the core mints a **short-lived installation token**, limited to
that one repo with contents:write, and passes it to the run only to push its
branch. The token gets `workflows` too only when the task's declared footprint
includes `.github/workflows`; the core's own token, which no host sees, has
pull_requests:write, administration (rulesets), actions:write and checks:read
(confirmed 2026-12-20, decision D), plus contents:write for enabling auto-merge and the fallback direct API merge (**judgment**, J95: verify at setup). A token lasts 1 h and is scoped to one
repository (verified, GitHub docs). It is minted for the job's current attempt
and revoked when that attempt ends, as a best effort: the head-sha fence
below is the guarantee (**judgment**, J83, F5-J13). **The core opens and updates the PR** from the daemon's branch report
and sets `prs` ([§1.1](05-glossary.md#11-taskstate)). Hosts hold no long-lived GitHub credentials
([02-constraints.md — GitHub credentials](02-constraints.md#github-credentials)). Flow:
[§2 flow 5](flows/README.md); runtimes: [D-rt](decisions/D-rt-agent-runtime.md).

## Host agent daemon

Runs on every work host (confirmed 2026-12-19). It registers with the core,
reporting its tags and resources, then claims jobs (an exit check's
`repo_check` runs as a job too). It starts each
runtime in its own process group and streams runtime events and resource
samples (peak cores, RAM and disk per job; these feed the reservation ledger in
[§1.3](05-glossary.md#13-host_tags)) back to the core. It reports deaths with their cause. Hosts need
no inbound ports, and a host may come and go.

**Protocol** (confirmed 2026-12-19, gap closing batch 2, G17; the user rejected
a long-poll draft as "very janky"):

- **Transport: one gRPC bidirectional stream per daemon** (tonic), an outbound
  HTTP/2 stream with **protobuf messages as the typed, versioned contract**.
  Kill commands reach the daemon at once. **The stream is TLS end to end**:
  traefik terminates TLS with h2 on the route, or passes TLS through; never
  plaintext h2c, since the messages carry bearer tokens (**judgment**, J91).
- **Any connection can drop**, so messages carry **sequence numbers and acks**;
  the daemon keeps **one local disk spool**, with one sequence per `boot_id`
  across all its jobs, until the core acks each message, and **reconnects**
  with backoff (**judgment**, J83).
- **Enrolment:** a per-host token. **Registration** reports tags, resources and
  the jobs still running.
- **Claim at most once per (job, attempt).** The tick has already placed and
  reserved the job, so placement stays deterministic and replayable; only the
  core creates a new attempt, after the old one is declared dead.
- **A daemon-local MCP server** offers `brief_update` to every runtime (briefs
  in the core store, [§1.15](05-glossary.md#115-brief)) and `submit_result` to OpenCode. `claude -p`
  returns its result as `structured_output` through `--json-schema` instead.
  The daemon **normalises both into one result message** to the core, so the
  core sees one surface (review fix 2026-12-19; [§1.13](05-glossary.md#113-dispatch)).
- **GitHub:** the daemon receives the job's short-lived installation token with
  the claim, lets the run push its branch with it, and reports the branch and
  head sha; it holds no long-lived GitHub credential (confirmed 2026-12-19,
  walking-skeleton design points).
- **Re-attach after a core restart is in the protocol from the start; the MWE
  kills and relaunches** (confirmed 2026-12-19, batch 7, MWE conflict 2): on
  re-register the MWE kills the running jobs and relaunches them fresh from the
  brief. Such a kill is an infrastructure death (cause `core-restart`) and is
  not counted (**judgment**, J78). Adoption is switched on later without
  changing the protocol.
- **A host silent for 10 min (HOST_LOST_MIN) is lost**: its jobs die as
  infrastructure deaths that do not count, their reservations are released then
  (not at the 30 s lease below), and the rows relaunch on any host with the
  required tags.

**Details** (confirmed 2026-12-19 (defaults review), J57): the enrolment command (`core
host add <name>`) mints the token and stores only its hash, and enrolment and
revocation are events; mTLS can come later. Registration carries
`daemon_version`, a `boot_id` that is new on every daemon start, and optional
host properties (`load_ceiling_pct`, `max_jobs`, J56); the reply sets a session
epoch, a 10 s heartbeat and a 30 s lease. A heartbeat renews every lease on the
host and carries resource and runtime-availability samples; it carries no
usage (the usage probe below is the only usage feed). After the lease with no heartbeat the host is `suspect`:
nothing new is placed there, and it keeps its reservations until it is declared
lost after HOST_LOST_MIN (**judgment**, J69); HOST_LOST_MIN counts only the
core's uptime since its current boot (J88, F5-J6). Every message is recorded as an event before the core uses it (J47). **A
zombie push is fenced:** the lander lands only a head sha that the current
attempt reported, so a daemon that returns after its host was declared lost
cannot land stale work; the core tells it to kill those jobs. Each of these is a
fault-injection case (J50).

**Usage probe** (confirmed 2026-12-20, "probe only, hard fail"; the details
**judgment**, J97). There is no headless usage command, and `rate_limits`
reach only an interactive session's status line, on Pro, Max and Ultra plans,
after its first API response (verified, docs, 2026-12-20). Job runs report
their windows once per run in a `rate_limit_event`, a second source the
daemon ships beside the probe (confirmed 2026-12-20; details **judgment**,
J102), but an idle pool has no runs. So the
daemon of one host per subscription pool (enrolled with `--usage-probe`)
supervises an interactive `claude` session in tmux whose status line writes
`~/.claude/usage.json`. Every USAGE_PROBE_MIN (10 min) it clears the context
and sends a cheap prompt, and when the file is rewritten after the response it
ships the sample as a `usage.sampled` event. It restarts a dead probe itself
and reports `usage.probe_down` and `usage.probe_restarted`. With no fresh
sample within USAGE_FRESH_MIN (20 min) the core marks the subscription pool
`stale`: no new launches in that pool, P0 included; running jobs continue; the
user is alerted; local pools are unaffected; no estimation
([§1.14](05-glossary.md#114-usage_state);
[flow 5 §1.6](flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime)).

**Local runtime** (confirmed 2026-12-19, batch 2, G18). Every heartbeat the
daemon probes llama-server's `/health` and reports the local runtime available
or not; it may start OpenCode's server, **never the model server**. The host
registers one runtime slot, which the ledger reserves. On a drop — a failed
probe or an OpenCode session error during a job — the daemon **pushes the work
in progress to the job's PR branch** and records the sha in the brief before
reporting the death, which is infrastructure and does not count. Availability
is the budget ([§1.14](05-glossary.md#114-usage_state)).

**Error capture** (G33 closed as a skeleton measure, confirmed round 11). The
daemon stores every run's exit code and the tail of stderr and the stream; the
walking skeleton's deliberate usage-limit hit confirms the documented
`system/api_retry` `usage_limit` shape (Claude Code pinned at 2.1.348 or
newer, confirmed 2026-12-20). **A
death of unknown cause counts toward RELAUNCH_MAX**; only an attested
infrastructure cause — usage limit, host lost, runtime dropped or network —
does not (confirmed 2026-12-19, walking-skeleton design points; this supersedes
the part of J58 that counted an unrecognised exit as infrastructure). Until the
shape is known, an unrecognised exit is first checked against the usage feed,
and counts only if the feed shows no limit (confirmed, same points). The cause
comes from these structured signals, never from scanning the stored tail
(Q2; the signal set is **judgment**, J78). A daemon `Reject` before the runtime
starts is not a death: the job is placed again and an alert is raised
(**judgment**, J81). A run with no runtime event for RUN_IDLE_MIN (20 min),
not counting time while a tool call is open (confirmed 2026-12-20), or past
its kind's wall-clock cap (3 h for a worker) is killed as hung, cause
`unknown` (**judgment**, J89;
[flow 5 §7.5](flows/flow-05-jobs-and-runtimes.md#75-hung-runs)).

## Action layer

Executes every `action` line — a deterministic command (a script, a git call, a
state write), no judgment, no model ([§1.13](05-glossary.md#113-dispatch)). Everything is reimplemented
in the core's codebase (confirmed 2026-12-19); the experiment's scripts are the
reference and their tests become regression tests ([D-f2](decisions/D-f2-action-layer.md)).

**Core CLI** (confirmed 2026-12-19, walking-skeleton design points). Tasks are
inserted with `core task add …`, which sends a command to the core; the core
records it as an event and applies it like a UI event. User: "The agent running
the factory-factory will do it so a core cli will be easiest": the driver uses
it to feed tasks, as does the user. The CLI is a second front end to the same
event API as the web UI, not a way around it. It talks to the core's API with
an operator token; every command is recorded as an event with an idempotency
key. The skeleton's commands — `core repo add`, `core host add`, `core task
add`, and the driver's `core task unstick`, which needs an open surgery — are specified in
[04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification)
(**judgment**, J86). The same table has `core task drop`,
`core task remove-dep`, `core task set-priority`, `core decision answer`, `withdraw`,
`mark-fundamental`, `mark-irreversible`, `redraft`, `list`, `next` and `show`, and
`core judgment flag` of the MWE.

## Lander

Pre-check → arm (auto-merge pinned to the attested head) → the required GitHub
checks and the merge queue → merge, read back from GitHub → cleanup → archive;
red-develop fixer; no force-push
([flow 6](flows/flow-06-landing.md)). The core has no check lane of its own:
the required GitHub checks are the gate. A red PR with no live attempt on it
gets a P0 fixer row linked by `fix_of` (MWE; confirmed 2026-12-20, decisions A
and E); in the MWE a conflict is a fixer round, and **[v1]** the lander first
re-lands a conflict PR it landed itself, one try per head (confirmed
2026-12-20, decision F;
[flow 1 §3](flows/flow-01-task-lifecycle.md#3-detection-rules)). A landing hold
is a STOP with scope `landing`, which pauses arming and merging while jobs keep
running (confirmed 2026-12-20, decision C; [§1.6](05-glossary.md#16-knobs)).
It holds all arming and merging, P0 fixer PRs included: fixer jobs keep running, their PRs wait (**judgment**, J96, reversible default).
**Merge-queue eligibility** is checked at repo enrolment (the factory-core repo
is public in a user-owned organization, confirmed 2026-12-20); on a repo
without a queue the core merges a green, up-to-date head through the API,
pinned to the attested sha (**judgment**, J84). A minimal lander is part of the walking
skeleton (build step 1, [04-strategy.md](04-strategy.md#steps)): **it merges through the GitHub
merge queue**, enabling auto-merge once the PR is green, and **reads merges back
from GitHub as the truth** (confirmed 2026-12-19, walking-skeleton design
points; G9). Every PR of a factory job lands through the lander. **The driver's
own PRs go straight into the same merge queue**, behind the same required checks
(**judgment**, F8-J10; [flow 8 §7.3](flows/flow-08-recovery.md#73-a-code-fix-while-the-core-runs)).
They belong to no task, so the lander's pre-check would refuse them, and a code fix
must be able to land while the core is broken. The pre-check refuses a PR that
deletes a spec id that a goal cites, `withdrawn` goals not counted (confirmed
2026-12-19, G31; [Spec status](#spec-status)),
and lands only a head sha the current attempt reported (J57).

**CI policy** (confirmed 2026-12-19, gap closing batch 7, G6). Light CI is the
product repo's own CI policy, not a core knob. The core offers a **per-repo
full-CI dispatch schedule** as an action, and its reds become fixer tasks.
Whether puddle keeps light CI is a separate puddle decision; 7+ failures slipped
through since it was switched on.

## State store

Task and decision state plus the append-only event log — every write an event
(who, what, sha), the audit trail ([§1.16](03-context.md#dissolved-artifacts)). Crash-consistent, with idempotent
replay and boot reconciliation ([principle 4](01-introduction.md#principles),
[§2 flow 8](flows/README.md)). The store is Postgres, with the core as its only writer and no state in git
([D-f1](decisions/D-f1-state-store.md), confirmed 2026-12-19). Postgres runs on the user's NAS or
existing server, and the core VM stays stateless (confirmed 2026-12-19, gap
closing batch 5, G16). For now it runs on this machine beside the core, with a
nightly dump (confirmed 2026-12-22;
[flow 8 §9](flows/flow-08-recovery.md#9-backup-and-restore-mwe)). **While Postgres is down, the core waits** (confirmed
2026-12-19, defaults review, J64): no launches and no state changes; the
daemons spool; boot reconciliation catches up when the server returns; the user
gets an alert. The event log is an append-only table and the board, queue and
decision views are projections of it ([D-f1](decisions/D-f1-state-store.md); **judgment**, J71;
the table shape, versioning and idempotency keys **judgment**, J85).
**Secrets are stored encrypted in Postgres** (confirmed 2026-12-20): the GitHub
App private key and the host enrolment secrets, in a secrets table outside the
event log. The encryption key is a systemd credential on the core VM, so the
database alone does not reveal them. Rotations are events that record the
fact and a fingerprint, never the secret.
Briefs live in the core store (confirmed 2026-12-19, [§1.15](05-glossary.md#115-brief)).
Every git branch has one writer (G11 closed, confirmed): a PR branch is written
only by the attempt that holds it, the repo's configured integration branch and
release branch change only through GitHub merges, by the merge queue where the repo
has one (J84), the driver's PRs included; and each job has its own worktree.

## External watchdog

Restarts the core and notifies after a crash or power loss; adoption of running
jobs (after the MWE, which kills and relaunches them; G17) and automatic resume at the usage reset belong to recovery
([principle 4](01-introduction.md#principles), [§2 flow 8](flows/README.md), [§1.14](05-glossary.md#114-usage_state)).
The skeleton's restart order — projections, then daemon re-registrations, then
GitHub intents, then host-lost timers — is in
[04-strategy.md — Skeleton specification](04-strategy.md#skeleton-specification)
(**judgment**, J88).

In the MWE, systemd restarts the core and stops after 5 starts in 10 min
(**judgment**, F8-J4). The driver repairs a core that crash-loops. An outside
check and a push service are designed and not set up: no push service exists yet
(confirmed 2026-12-22). Flow: [flow 8](flows/flow-08-recovery.md).

## Web UI

The only human surface: blocked-on-you, one-by-one decisions, approvals, feed,
Pause, knobs with value and effect visible, milestone and goal progress, and a
separate **upstream tab** (below); everything rendered from state, never
hand-edited; every user action is an event ([§2 flow 10](flows/README.md),
[§1.6](05-glossary.md#16-knobs), [flow 1 §7](flows/flow-01-task-lifecycle.md#7-the-ui-view-of-this-flow)). **Svelte** (confirmed 2026-12-19, the user's
own note), delivered as **SvelteKit with the static adapter in SPA mode**
(confirmed 2026-12-19, gap closing batch 6, G37): the Rust core serves the build
output, a **typed JSON API** and **server-sent events**; there is **no Node at
runtime**; login is handled at the traefik layer. This supersedes J49 (a page
rendered on the server by the Rust core). The MWE ships only a minimal decision
page ([04-strategy.md](04-strategy.md#steps), step 2); flow 10 is drafted by
the self-hosting factory, and the user signs it off.

## Generators

Config items, not code: the core runs each configured generator on its own
cadence and when the queue runs dry, and creates the rows they emit (confirmed
2026-12-19, defaults review, J4). Each emitted row links the goal it
concerns (and so that goal's milestone) or no goal, as maintenance. Its priority decides
its place beside goal work (confirmed 2026-12-22;
[flow 4 §3](flows/flow-04-scheduling.md#3-the-total-order))
(confirmed 2026-12-19, round 7, revising "each targets a milestone";
[§1.17](05-glossary.md#117-generator), [§1.18](05-glossary.md#118-milestone), [§1.19](05-glossary.md#119-goal)). Enabled by default: planner, quality review, security review,
e2e-test growth. The MWE has the planner and a daily quality review (confirmed
2026-12-22, F11-Q1). A generator has no limit on open rows; exact duplicates are
dropped by a structured key, and near matches get a judging pass
([flow 11 §4](flows/flow-11-generators-goals.md#4-duplicates)). Follow-ups are not a generator: the core creates them from a
job's typed result ([§1.17](05-glossary.md#117-generator)). Config shape:
[flow 11 §1.2](flows/flow-11-generators-goals.md#12-generator).

**Planner.** Decomposes the active milestone's goals into tasks and may add tasks
to an open goal (confirmed 2026-12-19 (defaults review), J28); proposes goals of its own (confirmed
2026-12-19, round 7). **Ingest** is a separate job kind, not a
generator: it reads an input document (e.g. the user's feedback documents) and
its typed result proposes goals (confirmed 2026-12-19, round 7; tier `complex`,
confirmed 2026-12-19 (defaults review), J29; [§1.10](05-glossary.md#110-model_tier)). Both follow the **ingest flow** (confirmed
2026-12-19, rounds 7b and 8b): clear input becomes a goal straight away; unclear
input becomes a research task, which may end in a decision under the normal
default rules; items paused by the user, or waiting on held decisions, are
never proposed; there is no approval step (G22 resolved;
[§1.19](05-glossary.md#119-goal); clarity as a typed-result field and the core-side
refusal are confirmed 2026-12-19 (defaults review), J48). The planner also **re-plans a goal whose exit
check failed** (confirmed, round 7b). Evidence that most proposals will be
unclear (verified, workspace `cf1f06efc`): the spec has only 6 real designed
sections and 27 `Not built yet` claims (31 ids), mostly from the 2026-10-08
backfill; planners T-3634, T-3667 and T-3691 found "the spec yields almost
nothing buildable now" ([§1.19](05-glossary.md#119-goal)).

## Goals and exit checks

The core links tasks to goals, enters a goal's `closing` state when its last
open task finishes, and runs its exit check: a static check as an `action`, or an
agent exit check as a job with a typed pass/fail result (confirmed 2026-12-19,
round 7; [§1.19](05-glossary.md#119-goal)). A pass closes the goal and writes spec status (below);
a fail sends the goal back to `open` and dispatches the planner to re-plan it
(confirmed 2026-12-19, round 7b; no task proposed → a redesign decision,
confirmed 2026-12-19 (defaults review), J43). A **regression** of a closed goal creates a P0/P1 fix row in
the maintenance lane linked by `regression_of` — one row, also carrying
`late_red_of` when a late red caused it (**judgment**, J68); the goal stays closed unless the fix
fails to restore the exit check (confirmed, round 7b; link and "fails" rule
**judgment**, J42). Every goal has an exit check (confirmed 2026-12-19, gap
closing batch 3, G21); static checks come from a closed predicate set plus
`repo_check(name)`, which runs a script from the repo's `checks/` on a work host
with no secrets, never on the core — a goal names a check and never contains
one; agent checks run at `complex` and must give evidence per cited spec id;
each check has a `rerun` field, `on_merge` or `nightly`, plus a rerun on a late
red; agent-checked goals are not re-judged (confirmed, batch 3, G23, G25;
[§1.19](05-glossary.md#119-goal)). A goal has spec ids, acceptance criteria or both,
and may close below the release bar with its known faults as tracked tasks
(confirmed 2026-12-22). When every goal of a milestone is closed or withdrawn, the
core starts the target repo's release run, and the next milestone starts only when
that run passes (confirmed 2026-12-22). Flow:
[flow 11](flows/flow-11-generators-goals.md).

## Spec status

When a goal closes, the core marks its cited spec ids built (confirmed
2026-12-19, round 7): **judged built** when an agent exit check closed it, with
the judge's evidence, and **verified built** when a static check did; a later
static check can upgrade judged to verified (confirmed 2026-12-19, round 8). A
regression's fix that fails to restore the check reverts the status with the
goal (confirmed, round 7b). The status of each spec id is core data, generated from
goal closes, never hand-edited; spec drift is a computed check (confirmed, same
round). Mechanics (confirmed 2026-12-19 (defaults review), J34): the core stores the status per spec id;
the spec pages' `Status:` lines (`docs/arch/spec/*.md`) become a generated view
that a core action writes into the product repo as a normal PR the lander merges;
a spec line that disagrees with the generated status is reported as drift, not
silently overwritten. A goal may cite only ids that exist once in the spec.
The spec never used its `(withdrawn: …)` marker — dropped ids were deleted
(verified, workspace `cf1f06efc`) — so a goal can end up citing an id that no
longer exists. **The lander's pre-check refuses a PR that deletes a spec id a
goal cites**, and the fixer marks such an id `(withdrawn: …)` instead
(confirmed 2026-12-19, gap closing batch 4, G31; J44 confirmed).

**The `spec-claims.py` checker** (T-3004; verified, it lists a page's "not built"
/ "designed" / "pending" claims and marks one *suspect* when a done board row
cites one of its ids in prose, with a 30-day review file, T-3030) is reference
material, not a component: its suspect rule string-scans row prose, which the
core does not do (confirmed 2026-12-13, Q2). Its job — "does the spec text match
what was built?" — becomes the drift check above, computed from goal closes.
It remains useful as a one-off comparison during the import of open state before
the cutover (confirmed 2026-12-19 (defaults review), J34; shadow mode was dropped, G32).

## Factory-factory and the release path

**What it is** (the user's idea, round 8b; shape confirmed 2026-12-19, round
8c). The factory-factory is a factory whose product is factory-core, and the
puddle factory can give it input. It is **a second instance of the core on a
pinned released version, with its own state DB**, working on the factory-core
repo. It **never runs the code it changes**: it builds the next version while
running a released one. New versions reach the running factories through the
**release gate** (confirmed 2026-12-19, round 8c), defined once below.

### Release gate

The one definition of the term; every other doc links here.

- **For every factory, a version must pass the regression suite** — the
  experiment's incidents as tests ([D-f2](decisions/D-f2-action-layer.md)) —
  before any running factory deploys it (confirmed 2026-12-19, rounds 8c, 8d and
  12).
- **For a version to reach the puddle factory, it also needs the GitHub
  release-environment approval** on the factory-core repo, given by the user
  (confirmed 2026-12-19, rounds 10 and 12). This approval is the only go: the
  factory prepares a release whenever the release conditions hold, and there
  is no `release_go` knob (confirmed 2026-12-20, J70;
  [§1.6](05-glossary.md#16-knobs)).
- **The factory-factory self-deploys** a version that passed the regression
  suite, with no approval, **under probation**: it stays on probation until N
  job results have been applied and one PR has landed, and any health failure
  or failed reconciliation in that time rolls it back (confirmed 2026-12-19,
  round 10 and gap closing batch 7; N = 3, below).

**Rollout** (confirmed 2026-12-19, round 10). The factory-factory
**auto-deploys its own versions, with automatic rollback**. A version reaches
the **puddle factory only through the [release gate](#release-gate) with the user's approval**.
This supersedes round 8c's "its own upgrade is a deliberate step the user
approves" for the factory-factory itself.

**Rollback: probation until N jobs succeed** (confirmed 2026-12-19, gap closing
batch 7; it replaces round 12's "health checks fail within N ticks"). A new
factory-factory version stays on probation until **N job results have been
applied and one PR has landed** (N = 3, a confirmed default, batch 7). **Any health
failure or failed reconciliation during probation rolls it back.** There is no
time limit, so a factory that runs no jobs never counts as trusted.

**Release builds** (closed 2026-12-19 by confirmed decisions, G28): **a GitHub
Actions workflow on factory-core builds the release artifacts**; a version is a
GitHub release, and the **puddle gate is the GitHub release-environment
approval** (confirmed, round 12). Mechanics (confirmed 2026-12-19 (defaults review), J62): the factory-factory creates the tag and the release (within the round-3
allow-list); it deploys itself from the workflow's artifact; the puddle deploy is
a job in the same workflow, gated on that environment.

**Before it exists** (confirmed 2026-12-19, rounds 8 and 11): the user builds
the walking skeleton and the cut-down MWE with interactive agent sessions in
this repo, outside the puddle factory. The MWE then runs as the factory-factory
and builds the rest; the one-time import of puddle's open state and the single
puddle cutover come last (confirmed 2026-12-19, gap closing batch 5, G32, which
dropped shadow mode; [04-strategy.md — Build order](04-strategy.md#build-order)).

**Canary v1** (confirmed 2026-12-19, round 8d: "replayable, build
the diff later"). v1 ships three things: **regression tests** (the experiment's
incidents as tests, [D-f2](decisions/D-f2-action-layer.md)), the
[release gate](#release-gate) (a version that fails them does not reach a
running factory), and **one-step rollback** to the previous pinned version. The core must be a **pure function of
recorded events** ([02-constraints.md](02-constraints.md#replayable-core)) so that a
replay diff — the new version replayed over a factory's recorded events, its
outputs diffed against what the old version did — can be added later as the
canary (G29 resolved apart from that later tool). Mechanics (confirmed 2026-12-19 (defaults review), J45): an instance switches version at a tick boundary, by a
restart that goes through the same boot reconciliation as a crash
([§2 flow 8](flows/README.md)); a version may not write an event or schema the
previous pinned version cannot read, or the rollback would not be one step.

**Usage across instances** (confirmed 2026-12-19, round 8d). Both instances
draw on one account's 5 h / 7 d windows. Each paces on the **account-wide**
usage and is **unaware of the other** (user: the two factories "should be unaware
of each other"). Accepted risk: overshoot or oscillation, because both react to
the same numbers. Mitigation (confirmed 2026-12-19 (defaults review), J46): conservative, damped pacing
per instance ([§1.14](05-glossary.md#114-usage_state)). Each instance reads usage from its own daemons'
heartbeats and limit errors (G30 closed 2026-12-19 by confirmed decisions; a
usage broker was offered and declined). Each instance has its own database and
role on the shared Postgres server (confirmed 2026-12-19 (defaults review), J64).

**Why it is expected to be small** (evidence and inference). In the experiment,
the factory improved itself: about **676 of 3,669 board rows** were work on the
factory rather than the product (verified, PuddleDarkFactory survey of the
workspace board, 2026-12-19). Most of them were patches for failure modes of the
LLM orchestrator (inference, **judgment**; not counted row by row): the
failure classes the deterministic core removes by design. The
count is therefore an upper bound on the factory-factory's load, not a forecast.

**Input from the puddle factory: GitHub issues on factory-core** (confirmed
2026-12-19, gap closing batches 4 and 5, G28). The repo is the interface, so the
two instances stay unaware of each other with no human relay:

- The puddle factory opens a feedback issue on factory-core **only from a closed
  retro or incident finding that cites events and metrics**. It needs a
  reproduction or a measured effect and a proposed acceptance check. It is
  checked against open issues first; a duplicate only adds evidence to the
  existing issue. The user: "opening an issue is not just fire and forget".
  **There is no daily cap**: the quality bar is the only limit (confirmed
  2026-12-19, defaults review, J61 changed; batch 5's cap of N per day is
  removed).
- **Boundary:** autonomous issue posting goes **only to repos explicitly
  configured as own**; the core refuses any post elsewhere, so no automatic
  post reaches another public repo ([§1.6](05-glossary.md#16-knobs) allow-list).
- A **generator in the factory-factory** reads those issues and turns them into
  work through the ingest flow ([§1.19](05-glossary.md#119-goal)), **in one batch job per day**,
  so that related issues become one goal (confirmed 2026-12-19, defaults review,
  J61 changed).

Mechanics (confirmed 2026-12-19 (defaults review), J61): the issues carry the
label `factory-feedback`; once a day the generator dispatches one `ingest` job
over the new and updated issues.

## Upstream / dependency-fork tracking

A first-class subsystem (confirmed 2026-12-19, round 3, the user's idea): a part
of the factory that tracks forks of dependencies, links upstream issues to local
patches, and monitors upstream for updates.

**Its own UI tab and flow** (confirmed 2026-12-19, gap closing batch 4, G13).
User: "Upstream filings are a separate tab from the decisions (as they have
their own flow and semantics). This will allow us to keep it separate, while
still allowing us to keep track of the changes we apply in our forks". The tab
links each filing to the fork patch it concerns.

**Autonomy** (confirmed 2026-12-19, batch 5, G13): **the user approves each
upstream filing** (an issue or PR on a project we do not own) in the upstream
tab. **Fork patches and rebases proceed without approval.** [§1.8](05-glossary.md#18-reversibility) keeps
filing upstream irreversible.

History (verified, `PuddleDarkFactory/02-protocol/lessons-learned.md` and
`05-steering/decisions-and-steering.md`): in the experiment, **D-110**
(standing policy, 2026-10-08: "standing policy of no filing issues stands,
always local only for now") kept every filing local. Drafts were prepared in
`upstream-issues/<project>-<slug>/` (analysis, repro, issue and PR text,
patches), never filed without the user's go per issue, and parked on the D-45
list rather than raised as new decisions: 20 issues prepared, 0 filed, and the
fixes carried in forks. The loop never stalled on them. The upstream tab is
that list made first-class, with approval per filing instead of a blanket
"local only".

**Scope** (confirmed 2026-12-19 (defaults review), J60): none of this is in the
walking skeleton or the MWE; the factory-factory drafts the upstream flow and
the fork-tracking design in step 3 through research → decisions, under the normal
default rules (round 10 split; its review-first rule was dropped 2026-12-22).

## Driver (bootstrap operator)

The driver is a dedicated local Claude Code session that builds the walking
skeleton and the first MWE, then operates the MWE until the factory-factory
handover (confirmed 2026-12-19, round 13). **It is the factory's user** (confirmed
2026-12-22): the user steers the driver, and the driver uses the factory as a user
would ([two loops](01-introduction.md#two-loops)).

**What it does:**
- feeds goals, documents and tasks with the core CLI (`core goal add`, `core ingest
  add`, `core task add`, [Action layer](#action-layer));
- **answers the factory's open decisions that are `easy` or `moderate` to undo**, steers
  decisions, overrides defaults, and marks a decision `fundamental` or `irreversible` that
  the factory graded too low (confirmed 2026-12-22; this widens J75;
  [flow 2 §8](flows/flow-02-decisions.md#8-what-the-driver-can-do));
- evaluates the factory's judgments and flags wrong ones (confirmed 2026-12-22);
- brings `fundamental` and irreversible decisions to the user, who answers them. The
  driver "really focusses on making sure the factory keeps running and working towards its
  goal, while fundamental sets the direction" (confirmed 2026-12-22; that this covers
  every `fundamental` decision is **judgment**, F2-J18);
- watches the MWE and diagnoses stuck work. The factory clears stuck tasks
  itself, with no user in the loop (confirmed principle 2026-12-20, decision
  B); in the skeleton, which has no fixer and no investigator, the driver
  clears a red, conflicting, queue-failed, refused or unqueued PR, one that somebody merged into
  another branch than the integration branch (F6-J186), or a `blocked: relaunch-cap`
  row, with a logged `unstick`, which creates a new worker job (attempt reason
  `unstick`, not counted) (**judgment**, J80, J98;
  [flow 6 §9](flows/flow-06-landing.md#9-red-conflict-and-late-red));
- **does surgery when ordinary actions do not solve it** (confirmed 2026-12-22).
  State changes go through recorded core commands and never through database edits,
  code fixes pass the merge gates, irreversible actions stay with the user, and each
  surgery files a factory bug. In the MWE `unstick`, `core attempt kill` and `core host revoke` are these commands. A core
  too broken to take commands is repaired directly and the repair recorded
  afterwards ([flow 8 §7 and §8](flows/flow-08-recovery.md#7-the-drivers-path-when-something-is-stuck));
- fixes the core through PRs, which need no human approval. It puts them **straight
  into the GitHub merge queue**, where the required checks decide, so the
  integration branch keeps one writer (**judgment**, F8-J10; this replaces the
  2026-12-19 review fix that sent them through the lander);
- checks `core status` every 15 min while its session runs (**judgment**, F8-J8);
- tunes knobs and threshold config within its bounds table, each change logged
  as an event;
- prepares design questions for the user.

**What it never does:**
- tick or dispatch: the MWE's loop never depends on it;
- answer or withdraw a `fundamental` or irreversible decision (withdrawing **judgment**,
  F2-J19), or take an irreversible action;
- set a STOP or change `usage` (user-only, G36; for STOP kept 2026-12-22, **judgment**,
  F4-J21);
- edit the database of a core that still takes commands;
- sign off flows 2, 4, 5, 6, 8 or 11. The user does.

Until 2026-12-22 the list also forbade it to settle design decisions and to apply
agent-drafted design before the user's review. Both are dropped (confirmed).

**State:** kept in the factory-core repo (`STATUS.md` handoff), so a fresh
session can take over after a context reset or death.

**End: the handover** (confirmed 2026-12-19, gap closing batch 6, G35). The
driver steps back after **a 7-day unattended run**: over 7 consecutive days,

- at least 10 factory-core PRs merged with no human action;
- at least one goal closed by its exit check;
- at least one usage stop with an automatic resume at the reset;
- zero driver `unstick` actions. An opened surgery counts as one (**judgment**,
  F8-J9).

Driver bug-fix PRs do not reset the count. After the handover the driver is
summoned only for incidents. The user still answers `fundamental` and irreversible
decisions, and the driver keeps answering the others. No answer to a decision, by either
of them, resets the count (**judgment**, F2-J18).

**Bounds and identity** (confirmed 2026-12-19, batch 6, G36). A **bounds table**
in config gives the driver a min and max per value it may tune; it is the one
list of what the driver may change, covering §1.6 knobs and threshold config
alike. `stop`, `usage` and the reserve are **user-only**
(confirmed, G36), and so is `focus` (**judgment**, J75: it steers what the
factory works on). The driver has **its own
token**, so every event it causes carries `actor=driver` and a class: `tune`,
`unstick`, `feed`, `fix` or `decide` (the last **judgment**, F2-J13, for answers,
steers, marks and flags); the handover count reads these classes. The bounds:

| value | kind | bounds | label |
|---|---|---|---|
| `goal_wip` | §1.6 knob | 1–unlimited | confirmed 2026-12-19 (defaults review), J65 |
| `small_task_min` | §1.6 knob | 10–60 min | confirmed 2026-12-19 (defaults review), J65 |
| `decay_flag_n` | §1.6 knob | 3–15 | confirmed 2026-12-19 (defaults review), J65 |
| STALE_BLOCKED_H, each reason | threshold config ([§1.1](05-glossary.md#11-taskstate)) | 24 h–14 d | confirmed 2026-12-19 (defaults review), J65 |
| TURN_BUDGET | threshold config ([§1.11](05-glossary.md#111-turn_budget)) | 50–100 turns, always below TURN_CEILING | **judgment**, J75 |
| RESULT_RESUME_MAX_TOKENS | threshold config ([§1.11](05-glossary.md#111-turn_budget)) | 50k–200k tokens | **judgment**, J75 |
| `focus`, `stop`, `usage` (with the reserve) | §1.6 knobs | user-only | confirmed (G36); `focus` **judgment**, J75 (`release_go` removed 2026-12-20, J70) |

There is no daily issue cap to bound: it was removed in the defaults review
(J61). `unstick` = a manual state change, kill or relaunch (confirmed
2026-12-19 (defaults review), J65).

**Usage** (confirmed 2026-12-19, batch 6, G36): the driver's usage **counts as
the user's own, inside the reserve** ([§1.14](05-glossary.md#114-usage_state)); the core cannot pace
an outside session. It defers heavy work while the subscription pool is in
`stop` (confirmed 2026-12-19 (defaults review), J54).
