# D-rt — Agent runtime abstraction

## Status

**Partly decided 2026-12-19 (confirmed, user):** v1 includes `claude -p`, and a local-model runtime served natively on the Windows desktop is wanted; the survey is done (STATUS 2026-12-19, round 6): it is llama-server with Qwen4-35B-A3B on localhost, one slot, user-started. The harness is OpenCode, run headless by the desktop host daemon (confirmed). It is used only while the user has started the server, and the factory must survive a sudden drop (confirmed). Promotion to the `standard` tier is gated on comparison-mode evidence (G19). The mechanics are open (G18). The user runs a Qwen inference server there; its setup is being surveyed. Jobs run on work hosts through a **host agent daemon** (confirmed 2026-12-19). Still open: per-runtime budgets (G2), and the harness that drives the local model.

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
are counted uniformly across runtimes are open (this decision). The artifacts'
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
runtimes (**judgment**, J51; [G7](../07-open-questions.md#known-gaps)).

**Auth** (confirmed 2026-12-19, round 10): stay on the subscription, an
accepted risk ([D-seat](D-seat.md), [02-constraints.md](../02-constraints.md#auth-and-terms)).

## Options

No options with effort and reversibility recorded yet. Runtimes in scope: local
`claude -p` (the first validated local runtime) and hybrid remote/local
execution.

## Recommendation

None recorded.

## Consequences

- Usage pacing: the 5 h / 7 d windows are Anthropic-subscription specific
  ([§1.14](../05-glossary.md#114-usage_state), "Tension with D-rt"; [known gap G2](../07-open-questions.md#known-gaps)).
- The tier → model mapping is runtime config, not core vocabulary ([§1.10](../05-glossary.md#110-model_tier),
  [D-tier](D-tier-resolved.md)).
- A runtime that cannot count turns is budgeted on tokens only ([§1.11](../05-glossary.md#111-turn_budget)).
- SendMessage-style resumes are a runtime concern the adapter does not expose
  ([flow 1 refusal 9](../flows/flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic)).
