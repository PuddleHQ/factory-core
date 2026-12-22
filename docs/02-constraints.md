# Constraints

Hard constraints on the design, collected from the principles, the glossary and
the user's decisions. Each one links to where it is defined; nothing here is new,
except the replayable-core constraint (confirmed 2026-12-19, round 8d), the
implementation language and the auth terms (confirmed 2026-12-19, rounds 10 and
11), the UI delivery, the state-store placement and the code-execution boundary
(confirmed 2026-12-19, gap closing), and the GitHub credentials (confirmed
2026-12-19, walking-skeleton design points), which are defined here. The temporary
placement on the user's machine (confirmed 2026-12-22) is noted under
[Resilience](#resilience).

## Implementation language

- **Rust** (confirmed 2026-12-19, round 11).
- **Web UI: Svelte** (confirmed 2026-12-19, the user's own note), so the UI is
  a second language (TypeScript or JavaScript) next to the Rust core. Delivery
  (confirmed 2026-12-19, gap closing batch 6, G37): **SvelteKit with the static
  adapter in SPA mode**; the Rust core serves the build output, a typed JSON API
  and server-sent events; **no Node at runtime**; login is handled at the
  traefik layer. This supersedes J49, which proposed a decision page rendered on
  the server by the Rust core.

## Auth and terms

- **Auth stays on the Claude subscription** (confirmed 2026-12-19, round 10),
  as an **accepted risk**. The terms (verified, Claude Code docs:
  legal-and-compliance, 2026-12-19): subscription OAuth is "designed to support
  ordinary use of Claude Code"; services built on it "should use API key
  authentication". The 5 h / 7 d pacing design stays
  ([§1.14](05-glossary.md#114-usage_state)).
- Not documented (verified absent, Claude Code docs: headless, cli-reference,
  errors, 2026-12-19): the exit code of `claude -p` on a usage stop, and any
  headless usage API. The skeleton captures the real error shape with one
  deliberate limit hit (G33); each instance reads account usage from its own
  usage probe, an interactive `claude` session a host daemon supervises, whose
  status line receives `rate_limits` (G30 closed; the probe confirmed
  2026-12-20; [§1.14](05-glossary.md#114-usage_state)).

## GitHub credentials

- **A GitHub App owned by the user** is installed on the factory's repos
  (confirmed 2026-12-19, walking-skeleton design points).
- **The core mints a short-lived installation token per job**, limited to the
  job's one repo with contents:write, and passes it to the run only to push its
  branch. It gets `workflows` too only when the task's declared footprint
  includes `.github/workflows`. The core's own token has pull_requests:write,
  administration (rulesets), actions:write and checks:read (confirmed
  2026-12-20, decision D), plus contents:write for enabling auto-merge and the fallback direct API merge (**judgment**, J95: verify at setup). Installation tokens last 1 h and are scoped to one
  repository (verified, GitHub docs); the daemon asks for a fresh one before
  each push, and whenever under 10 min remain (**judgment**, F5-J15). **The core opens and updates the PR** from the daemon's branch report
  (confirmed, same points;
  [06-building-blocks.md — Job runner](06-building-blocks.md#job-runner)).
- **A `dev` credential mode until the App exists** (confirmed 2026-12-20,
  "gh token stand-in, App later"). The core's credentials have two modes:
  `app`, the design above, and `dev`, which uses the user's `gh` OAuth token
  for the core's own calls and, through the daemon's credential helper, for
  the local daemon's pushes. The skeleton runs in `dev` until the user
  creates the App, then switches to `app`. In `dev` the token is neither
  scoped to one repo nor short-lived, so the next bullet does not hold for
  the work host while `dev` lasts (**judgment**, J105:
  [flow 5 §3.9](flows/flow-05-jobs-and-runtimes.md#39-github-tokens-per-job)).
- **Hosts hold no long-lived GitHub credentials** (confirmed, same points). A
  lost or compromised host can write only to the repos of the jobs it held, and
  only until those tokens expire (inference: contents:write covers the whole
  repo, so protected develop and main, changed only through the merge queue,
  are what keep such a push off them).
- The minimal lander merges through the GitHub merge queue with auto-merge and
  reads merges back from GitHub as the truth (confirmed, same points; G9).
- **The factory-core repo lives in an organization the user owns, as a public
  repo**, so the merge queue is available (confirmed 2026-12-20). Eligibility
  is checked at setup; on a repo without a queue the core merges a green,
  up-to-date head through the API (**judgment**, J84).
- **Secrets** (confirmed 2026-12-20): the GitHub App private key and the host
  enrolment secrets are stored encrypted in Postgres, outside the event log;
  the key is a systemd credential on the core VM; rotations are events.
- **Transport:** the daemon's gRPC stream is TLS end to end, never plaintext
  h2c with bearer tokens (**judgment**, J91).

## Runtime-agnostic

- The core is **not pinned to claude** (decided 2026-12-13): the job runner talks
  to a runtime interface, and hybrid remote/local runtimes are wanted
  ([D-rt](decisions/D-rt-agent-runtime.md)).
- The vocabulary names capability tiers, not model names; the tier → model
  mapping is user-managed runtime config, never hardcoded in the core ([§1.10](05-glossary.md#110-model_tier),
  [D-tier](decisions/D-tier-resolved.md)).
- A runtime that cannot report a uniform turn count is budgeted on tokens only
  ([§1.11](05-glossary.md#111-turn_budget)).
- **One usage pool per runtime** (confirmed 2026-12-19, gap closing batch 1,
  G2): the subscription pool is windowed (5 h / 7 d), the local Qwen pool is
  availability; a subscription `stop` does not stop local jobs
  ([§1.14](05-glossary.md#114-usage_state)).

## Resilience

- The loop survives power loss and crashes: crash-consistent state, idempotent
  transitions, boot reconciliation, jobs in separate process groups, an external
  watchdog; coming back from a dead machine needs no human step
  ([principle 4](01-introduction.md#principles)).
- The core runs on a separate small always-on VM / cloud box, not on the user's
  desktop or WSL (confirmed 2026-12-19, [§0 principle 4](01-introduction.md#principles)).
  **Temporarily overridden** (confirmed 2026-12-22: "just have it run on this machine
  for now, with the deploy handled later"): the core, the daemon and the usage probe
  run on the user's WSL machine. The rule is the target again once the factory is
  deployed, and `claude-sandbox` is available for that. Until then the factory is
  down whenever the PC is off, and nobody is told
  ([flow 8 §1 and §6](flows/flow-08-recovery.md#1-where-the-parts-run-mwe)).
- On a usage-limit hit the core reads the reset time from the runtime's limit
  error and resumes automatically (confirmed 2026-12-19, [§1.14](05-glossary.md#114-usage_state)).
- Resilience constrains every state-store option
  ([D-f1](decisions/D-f1-state-store.md)).
- **Postgres runs on the user's NAS or existing server; the core VM is
  stateless** (confirmed 2026-12-19, gap closing batch 5, G16), and durability
  rests on **that server's existing backups** (confirmed, batch 6). Verification
  item (confirmed 2026-12-19 (defaults review), J64): a snapshot of a running Postgres is crash-consistent
  only if it is atomic (ZFS or btrfs); otherwise a nightly `pg_dump` is needed.
  The skeleton setup checks which applies. **While the database server is down,
  the core waits** (confirmed 2026-12-19, defaults review, J64): no launches and
  no state changes; the daemons spool; boot reconciliation catches up when the
  server returns, with no human step on the core's side; the user gets an
  alert. **For now Postgres also runs on this machine**, with a nightly `pg_dump`
  (**judgment**, F8-J13; the 2026-12-22 answer names only the core, so this is
  [flow 8's open question 1](flows/flow-08-recovery.md#open-questions)). The alert
  needs a channel outside the core, and no push service exists yet (confirmed
  2026-12-22). Until one does, the driver's check finds the outage.
- **Crash consistency between the core, the host daemon and GitHub is proven
  by fault-injection tests** (for example `kill -9` at each step of dispatch and
  merge), not argued (confirmed 2026-12-19 (defaults review), J50, from the Fable risk ranking of
  2026-12-19, [04-strategy.md](04-strategy.md#complexity-and-risks)). The
  walking skeleton's `kill -9` measure is the first such test.

## Replayable core

- **The core must be a pure function of recorded events** (confirmed 2026-12-19,
  round 8d): given the same recorded event log, a version of the core produces
  the same actions, jobs and state. This is what lets a replay diff — a new
  version replayed over a factory's recorded events, its outputs diffed against
  the old version's — be added later as the canary
  ([06-building-blocks.md — Factory-factory](06-building-blocks.md#factory-factory-and-the-release-path); G29).
- Consequence (confirmed 2026-12-19 (defaults review), J47): every input the core acts
  on is recorded as an event before it is used — GitHub state, usage samples and
  limit errors, host registrations and resource samples, job results, user
  events, and the tick's clock reading. Nothing is read live inside a decision.
  The core's own regression and replay tests validate it before the puddle
  cutover ([04-strategy.md](04-strategy.md#steps), step 4; confirmed 2026-12-19,
  gap closing batch 5). History: until that batch, build step 4 was a
  shadow-mode diff against the experiment, the same idea applied to the
  orchestrator; it was dropped (G32).

## Separate builder and pinned versions

- The user builds the walking skeleton and the cut-down MWE with interactive
  agent sessions in this repo, outside the puddle factory; the MWE then runs as
  the factory-factory and builds the rest; the puddle factory is untouched
  until the import of its open state and the cutover (confirmed 2026-12-19, rounds 8 and 11;
  [04-strategy.md](04-strategy.md#build-order)).
- A factory never runs the code it changes: the factory-factory runs a pinned
  released version and new versions reach the puddle factory only through the
  [release gate](06-building-blocks.md#release-gate) with the user's approval, with one-step rollback (confirmed
  2026-12-19, rounds 8c, 8d and 10). The factory-factory **auto-deploys its own
  versions with automatic rollback** (confirmed, round 10; this supersedes
  round 8c's user-approved upgrade step;
  [06-building-blocks.md](06-building-blocks.md#factory-factory-and-the-release-path)).

## No hand-edits

- The core owns every write: nothing is hand-edited. The user and the driver write only through
  the web UI or the core CLI (`core task add …`; confirmed 2026-12-19,
  walking-skeleton design points), both of which emit events the core applies; a job writes only the
  content fields of its own brief, and the core stamps its system fields ([§1.15](05-glossary.md#115-brief); J82) and changes state only by a typed result the core checks ([§1.1](05-glossary.md#11-taskstate),
  [§1.13](05-glossary.md#113-dispatch)).
- Hand edits are impossible because there is no file to edit; every write is an
  append-only event ([§1.16](03-context.md#dissolved-artifacts)).
- **One exception** (confirmed 2026-12-22): the driver repairs a core that is too
  broken to take commands directly, and records the repair afterwards. It never
  changes a row of `events` ([flow 8 §8](flows/flow-08-recovery.md#8-a-core-that-cannot-take-commands)).
- No free-text field is string-scanned for any rule input: PR linkage is the
  structured `prs` column (confirmed 2026-12-13, Q2; [§1.1](05-glossary.md#11-taskstate)).

## Knob discipline

- Every knob has exactly one clear purpose and no vague interactions with the
  others ([principle 7](01-introduction.md#principles)); "standing orders" is
  dissolved into default modes, single-purpose knobs, generators and milestones
  ([§1.6](05-glossary.md#16-knobs)).
- The gates read knobs every tick; changing one is an event, effective next tick;
  the writers are **the user, and the driver within its bounds table**
  (confirmed 2026-12-19, G36;
  [06-building-blocks.md — Driver](06-building-blocks.md#driver-bootstrap-operator)),
  through the UI or the core CLI ([§1.6](05-glossary.md#16-knobs)).
- The UI must make every knob's current value and its effect on state visible
  ([§1.6](05-glossary.md#16-knobs)).
- Structural axes (flows, state machines) are code, changed by PR; only the axes
  that genuinely changed during the experiment are knobs
  ([principle 1](01-introduction.md#principles)).

## No free code in config

- **A goal names an exit check; it never contains one** (confirmed 2026-12-19,
  gap closing batch 3, G25, after the user raised the remote-code-execution
  risk of free command checks). Exit checks are a closed set of core predicates
  plus `repo_check(name)`, which runs a script committed under `checks/` in the
  target repo through a normal PR with CI, on a work host in a throwaway develop
  worktree with no secrets, **never on the core** ([§1.19](05-glossary.md#119-goal)).
- **Autonomous outward posts go only to repos configured as own** (confirmed
  2026-12-19, batch 4, G28): the core refuses an automatic issue or post on any
  other repo; an upstream filing waits for the user's approval in the upstream
  tab ([§1.6](05-glossary.md#16-knobs), [§1.8](05-glossary.md#18-reversibility)).
