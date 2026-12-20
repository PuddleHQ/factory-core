# D-rt — Agent runtime abstraction

## Status

**Decided for v1, 2026-12-19 (confirmed, user; partly decided until gap closing the same day):** v1 includes `claude -p`, and a local-model runtime served natively on the Windows desktop is wanted; the survey is done (STATUS 2026-12-19, round 6): it is llama-server with Qwen4-35B-A3B on localhost, one slot, user-started. The harness is OpenCode, run headless by the desktop host daemon (confirmed). It is used only while the user has started the server, and the factory must survive a sudden drop (confirmed). Promotion to the `standard` tier is gated on comparison-mode evidence (G19). Jobs run on work hosts through a **host agent daemon** (confirmed 2026-12-19, round 5). **Gap closing, 2026-12-19 (confirmed, batches 1, 2 and 7):** one usage pool per runtime (G2), the daemon protocol over a gRPC bidirectional stream (G17), result handling inside the live run with one bounded resume (G7), backoff by cause (G12), and the local runtime probed every heartbeat (G18) — see [Decisions](#decisions-gap-closing-2026-12-19) below. Nothing in this ADR is open now; comparison mode's remaining parts are reversible judgments (J59).

## Context

Agent runtime abstraction: which runtimes first, remote auth/model/budget
handling, runtime-neutral job spec (flow 5 note below); per-runtime usage budgets
vs the Anthropic-specific 5 h / 7 d windows of [§1.14](../05-glossary.md#114-usage_state).

Decided 2026-12-13 (`STATUS.md`): flow 5 (jobs/agents) is not pinned to claude;
hybrid remote/local agent runtimes are wanted; the job runner talks to a runtime
interface.

### Note on flow 5 — agent runtimes

The core is not pinned to claude. The job runner talks to a **runtime interface**;
a runtime is an adapter that takes a runtime-neutral job spec (brief in, typed
result out) and runs it. Runtimes in scope: local `claude -p` (validated on the
Team seat), and **hybrid remote/local** execution the user is actively interested
in. Which remote runtimes, their auth, model and budget handling, and how budgets
are counted across runtimes were open here; they are settled for v1: no remote
managed runtime in v1 (confirmed, round 5), auth on the subscription (round 10),
and budgets as one usage pool per runtime rather than one uniform count
(confirmed, gap closing batch 1, G2). The artifacts'
"agent-adapter layer" (lessons-learned §14.2) is this interface, with the policy
kept in the core (verified, J5; [§1.10](../05-glossary.md#110-model_tier), [§1.11](../05-glossary.md#111-turn_budget)): brief-as-durable-state,
relaunch-not-resume, the job-kind → tier map and turn/token counting are core
policy — the core counts turns and tokens from the runtime stream. The adapter
only reports that stream and maps tier → concrete model from the user's config.

## Research, round 10 (2026-12-19)

Sources: Claude Code docs: headless, cli-reference, errors,
legal-and-compliance (2026-12-19); opencode.ai docs: cli, server, permissions,
agents, custom-tools. STATUS records the findings (round 10) without page URLs.

**`claude -p` supports the job contract natively** (verified):

- `--json-schema` returns a typed result in `structured_output`;
- `--output-format stream-json` carries `num_turns`, `usage` and
  `total_cost_usd` (the cost is a client-side estimate) — the stream the core
  counts turns and tokens from ([§1.11](../05-glossary.md#111-turn_budget));
- `--max-turns` and `--max-budget-usd` cap a run;
- `--mcp-config --strict-mcp-config` and `--permission-mode dontAsk` let it run
  unattended;
- usage-limit messages carry the reset time ([§1.14](../05-glossary.md#114-usage_state));
- SIGTERM exits 143.

Not documented (verified absent): the exit code for a usage stop, and any
headless usage API. The skeleton captures the real usage-stop shape (G33).

**OpenCode** (verified): driven through its server API — session prompt, wait,
message read, interrupt. A typed result goes through an MCP `submit_result`
tool the job calls.

**Local Qwen** (verified): the model has known tool-call parsing failures in
llama.cpp, so a `submit_result` call can be lost or malformed. Consequence: a
run that ends without a valid typed result counts as a **failed run**, for both
runtimes (confirmed 2026-12-19 (defaults review), J51; [G7](../07-open-questions.md#known-gaps)).

**Auth** (confirmed 2026-12-19, round 10): stay on the subscription, an
accepted risk ([D-seat](D-seat.md), [02-constraints.md](../02-constraints.md#auth-and-terms)).

## Decisions, gap closing (2026-12-19)

Confirmed by the user via cards (`STATUS.md`, gap closing batches 1, 2 and 7);
the option texts are in `.drafts/gap-options-2026-12-19.md`.

- **Usage: one pool per runtime** (G2). The subscription pool is windowed
  (5 h / 7 d); the local Qwen pool is availability. A subscription `stop` blocks
  only subscription jobs ([§1.14](../05-glossary.md#114-usage_state)). Its feed
  comes from the usage probe, an interactive `claude` session a host daemon
  supervises, and from the `rate_limit_event` windows of `claude -p` job
  streams; a stale feed stops the pool, P0 included (confirmed 2026-12-20; [flow 5 §1.6](../flows/flow-05-jobs-and-runtimes.md#16-usage-pool-per-runtime)).
- **Transport: a gRPC bidirectional stream** (tonic), one outbound HTTP/2
  stream per daemon, with protobuf messages as the typed, versioned contract
  (G17). The user rejected the long-poll draft ("very janky"). Sequence
  numbers, acks, a local disk spool and reconnect still apply; kill commands
  arrive at once; the stream is TLS end to end through traefik (h2 with TLS,
  or TLS passthrough), never plaintext h2c (**judgment**, J91, 2026-12-20).
  Per-host token enrolment;
  registration with tags, resources and running jobs; claim at most once per
  (job, attempt); a daemon-local MCP server for `brief_update` (every runtime)
  and `submit_result` (OpenCode); re-attach in the protocol (the MWE kills and relaunches,
  batch 7); a host silent for 10 min → infrastructure death. Details:
  [06-building-blocks.md — Host agent daemon](../06-building-blocks.md#host-agent-daemon)
  (the rest confirmed 2026-12-19 (defaults review), J57).
- **Results are repaired inside the live run** (G7, refined from the user's
  challenge; it builds on J51). `claude -p` returns its result through
  `--json-schema` as `structured_output`, with native in-run retries; OpenCode
  calls the daemon MCP tool `submit_result`, which returns the validation
  errors so the agent resubmits. **The daemon normalises both into one result
  message** to the core (review fix 2026-12-19). Briefs are written through
  the daemon MCP tool `brief_update` on both runtimes. A run that still ends without a valid result is resumed **once**
  by the daemon, with only the errors and a 3-turn cap, if its session is under
  RESULT_RESUME_MAX_TOKENS; otherwise it is a death `invalid-result` and the task
  relaunches fresh with the errors as a hint. [Flow 1 refusal 9](../flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic)
  is narrowed to allow this one resume ([§1.11](../05-glossary.md#111-turn_budget); knob default
  confirmed 2026-12-19 (defaults review), J58).
- **Backoff by cause** (G12): usage → the reset time; network → 5/15/45/120
  min, capped at 6 h; lost host or runtime → eligible again once one is
  available; unknown → the network schedule; jitter from the task id; an alert
  after 5 infrastructure requeues in a row ([§1.1](../05-glossary.md#11-taskstate)).
- **GitHub credentials** (confirmed 2026-12-19, walking-skeleton design
  points): the run gets a short-lived GitHub App installation token, minted by
  the core per job for one repo with contents:write, only to push its branch;
  the core opens and updates the PR from the daemon's branch report; hosts hold
  no long-lived GitHub credentials
  ([02-constraints.md](../02-constraints.md#github-credentials)).
- **Death causes** (confirmed 2026-12-19, walking-skeleton design points): a
  death of unknown cause counts toward RELAUNCH_MAX; only an attested usage
  limit, lost host, dropped runtime or network failure does not; until the
  usage-stop shape is captured (G33), an unrecognised exit is checked against
  the usage feed first. The cause comes from structured signals, never from a
  log scan (J78, [flow 1 §5](../flows/flow-01-task-lifecycle.md#5-relaunch-not-resume)).
- **Local runtime: probe every heartbeat** (G18). The daemon probes
  llama-server's `/health` and may start OpenCode's server, never the model
  server; one runtime slot is in the reservation ledger; on a drop the work in
  progress is pushed to the PR branch and its sha recorded in the brief, and the
  death is infrastructure and does not count. Availability is the budget.

Earlier text (history): "No options with effort and reversibility recorded yet"
and "Recommendation: none recorded" — superseded by the decisions above.

## Consequences

- Usage pacing: the 5 h / 7 d windows are Anthropic-subscription specific, so
  usage is one pool per runtime ([§1.14](../05-glossary.md#114-usage_state); G2 closed).
- The tier → model mapping is runtime config, not core vocabulary ([§1.10](../05-glossary.md#110-model_tier),
  [D-tier](D-tier-resolved.md)).
- A runtime that cannot count turns is budgeted on tokens only ([§1.11](../05-glossary.md#111-turn_budget)).
- SendMessage-style resumes are a runtime concern the adapter does not expose
  ([flow 1 refusal 9](../flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic));
  the only resume is the daemon's bounded result resume (G7).
