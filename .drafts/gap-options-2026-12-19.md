# Gap options before the walking skeleton (draft, 2026-12-19)

Draft for the user. Nothing here is applied. Each gap gets 2–4 mutually exclusive
options, with **effort** (S/M/L) and **reversibility** (easy/moderate/fundamental,
§1.8 scale). Each gap has one **Rec** with its reason. "Rn" means confirmed round n
(`STATUS.md`). Gaps are tagged:

- **[closable]**: confirmed decisions already settle it. The doc only needs an edit.
- **[choice]**: the user must choose.
- **[conflict]**: the options run against an earlier answer, named in the gap.

---

## Usage and capacity

### G1 — Reserve value [choice]

Confirmed: the reserve is a fixed % per window (R3). Only P0 fixers and the user may
use it. USAGE_STOP_PCT 90 (R1). Q5: a new P0 created under `stop` waits for the
reset.

| | Meaning | Effort / rev | Interaction |
|---|---|---|---|
| A | **Stacked below stop.** Non-P0 work paces against `STOP − reserve`. P0 may run up to STOP. The user keeps everything above that. With a reserve of 10 %, other work stops at 80 %, P0 at 90 %, and the user has 20 % | S / easy | Fits Q5: P0 never runs past STOP |
| B | **Counted from 100 %.** Non-P0 paces to `100 − reserve`, and STOP stays at 90 for everyone. With 15 %, other work stops at 85 % and P0 gets only 85–90 % | S / easy | Leaves P0 a 5 % band. Q5 still holds |
| C | **Reserve replaces the stop line.** Non-P0 stops at `100 − reserve`, and P0 runs up to the real limit | S / moderate | **Conflicts with Q5** and with USAGE_STOP_PCT (R1) |

**Rec: A, 10 % per window, on both windows.** STOP already keeps back 10 % that no job
can use. Stacking adds a dedicated P0 band and leaves the user a combined 20 %. The
11–24 % the orchestrator itself spent (D-418) is gone in the core. That is the
headroom the user's build sessions and the driver now draw on (R8, J54).

### G2 — Per-runtime budgets [choice; option A is a conflict]

| | Meaning | Effort / rev | Interaction |
|---|---|---|---|
| A | **One usage pool per runtime and account.** Each pool has a kind: `windowed(5h,7d)` for the subscription, `slot` for local Qwen (G18), and `spend(USD/day)` reserved for later API-key runtimes. `usage_state` is computed per pool. A job is admitted if its runtime's pool admits it | M / moderate | An Anthropic `stop` no longer stops local jobs. That narrows §1.14's "stop: launch no new task", which reads as global (R1), so **the user must confirm** |
| B | **One global state, from Anthropic only.** Other runtimes are not budgeted and are only limited by their slot | S / easy | Literal §1.14. Under `stop`, local Qwen stays idle too |
| C | **Normalise every runtime to a token or USD budget.** | L / fundamental | The confirmed design paces on windows (R10), so C goes against it |

**Rec: A.** Keeping the local model working while the subscription is in `stop` is its
main value, since usage blackouts were the biggest loss in the experiment (06 §5.2).
Pools also key by account, which matches R8d's account-level pacing.

### G3 — Host reservation mechanics [choice]

| | Meaning | Effort / rev | Interaction |
|---|---|---|---|
| A | **A lease ledger.** One row per reservation: `{host, job, attempt, cores, ram_gb, disk_gb, runtime_slots, charged_at, lease_until}`. It is **charged at dispatch**, in the same transaction as the job record. It is **released** on the job's end event, on a kill confirmation, or when the lease expires: 3 missed heartbeats, then HOST_LOST_MIN (G17). **Admission:** the reservations on a host plus the new one must fit the host's capacity times its optional ceiling (J3). **Task class** = (job kind, area, sorted required tags). Size = p90 of the last 20 peaks once there are 5 samples, else a per-kind default (worker 4 cores, 8 GB RAM, 20 GB disk). **Waiting:** the row stays eligible with binding reason `reservation`, and smaller rows behind it may pass (fill mandate). A row that no registered host could ever fit gets an alert, not a silent wait. **Exclusivity:** a task class flag `exclusive_host` reserves the whole host (perf runs); per-tag limits such as "windows ≤ 3" become a host property `max_jobs` | M / moderate | P0 fixers are **not** exempt from reservation, though they sort first. The 12-17 overload wave was a fixer loop (06 §3.18). Flow 1 §4.6 left this open |
| B | **Admit on live load samples plus a ramp**, as the experiment's desktop rule did. There is no ledger | S / easy | That is the rule that was ignored in practice (`FILL_HOST_LOAD=ignore`) and led to the overload. It goes against R2 ("reservation measured per class") |
| C | **Fixed slots per host only.** | S / easy | This is J52's MWE cut. See the conflict section below |

**Rec: A for v1.** It is the confirmed direction (R2) with each sub-question given a
concrete default. The precedent is `sandbox-disk-gate.sh` (TTL, flock, 3 GB per row).

### G5 — Class-scoped usage exemptions [closable]

R3 says the reserve is usable only by P0 fixers and the user. It is verified that fixers
for a red PR or red develop are exempt from pacing (`fill-to-cap.py:88,98`). Soft
landing under `stop` already carries started work to the end (§1.14).

| | Meaning | Effort / rev |
|---|---|---|
| A | **Closed set.** Only P0 is exempt from pacing and may use the reserve. Nothing else | S / easy |
| B | A configurable list of exempt task classes (a new knob) | S / easy |

**Rec: A. Close G5.** R3 already says this. A knob for exemptions would weaken the
reserve. The class-scoped STOP covers the opposite need.

### G30 — Usage coupling between instances [closable]

The accepted risk (R8d) and its mitigation J46 are confirmed. What remained was where an
instance reads account usage. With no broker (declined) and no headless API (verified
absent), there is one answer: **each instance reads usage from its own daemons**. The
daemons send the `~/.claude/usage.json` samples in their heartbeat (the D-f2 `usage.sh`
seam) and report limit errors from job streams. **Close G30.** One addition is needed:
§1.14 must say whether `stale` admits launches. Rec: when the feed is stale, pace on the
last sample for up to 30 minutes, then admit P0 only.

---

## Jobs and runtimes

### G7 — Malformed or absent typed results [choice]

Confirmed: a run without a valid result is a failed run (J51). Refusal 9 forbids
resuming a job.

| | Meaning | Effort / rev | Interaction |
|---|---|---|---|
| A | **It counts as a death.** The run counts toward RELAUNCH_MAX with cause `invalid-result`. It is relaunched fresh, and the brief's relaunch prompt gets a structured `last_failure {kind, schema_errors}` as the repair hint. The raw tail (up to 64 KB) is kept as an event attachment for the investigator. At the cap, the investigator may classify it as infrastructure (a runtime parse failure), which requeues without counting | S / easy | Uses the confirmed relaunch-cap route (R2) as it stands |
| B | **It does not count**, because a parse failure is a runtime fault, but a separate INVALID_RESULT_MAX applies | S / easy | Adds a second cap next to RELAUNCH_MAX |
| C | **In-session repair:** ask the same session to submit again | M / fundamental | **Conflicts** with relaunch-not-resume (refusal 9, traps `resumed-checkpoint`) |

**Rec: A.** It needs no new cap or state, and the existing investigator separates Qwen
parser faults from task faults. The PR and the brief survive in either case: a row whose
`prs` all merged still closes as `done` through the computed path.

### G17 — Host daemon protocol [choice; sketch below is Rec]

| | Transport | Effort / rev |
|---|---|---|
| **A (Rec)** | Outbound HTTPS with JSON. Jobs come by long-poll, events are posted in batches with sequence numbers and acks, and the daemon spools to local disk | M / moderate |
| B | One persistent outbound WebSocket | M / moderate. Reconnection and acks are needed anyway, and fault injection is harder |
| C | gRPC bidirectional stream | M / moderate. Heavier tooling for no gain at this scale |
| D | The daemon talks to Postgres directly (LISTEN/NOTIFY) | S / fundamental. **Conflicts** with "the core is the only writer" (D-f1) |

**Recommended sketch (A).** All endpoints are under `/v1`, behind the internal traefik.
Every message is recorded as an event before the core uses it, stamped with the core's
receive time (J47).

1. **Enrolment and auth.** The user runs `core host add <name>`. That mints a per-host
   bearer token, stores only its hash, and writes the event `host.enrolled`. Revoking
   the token is an event. mTLS can come later.
2. **Register.** `POST /hosts/register {host_id, daemon_version, boot_id, tags[],
   resources{cores, ram_gb, disk_gb}, properties{load_ceiling?, max_jobs?},
   runtimes[{kind, available}], running_jobs[{job_id, attempt, pgid}]}`. The reply is
   `{session_epoch, heartbeat_s:10, lease_ttl_s:30, adopt[], kill[]}`. `boot_id` is new
   on every daemon start.
3. **Heartbeat.** `POST /hosts/{id}/heartbeat {session_epoch, samples, runtime
   availability, usage sample}` every 10 s. The heartbeat renews every lease on the
   host. Its reply carries `commands[]` (kill or interrupt by job and attempt). This is
   the only route from core to daemon, because hosts have no inbound ports.
4. **Job pull.** The tick has already placed and reserved the job, so placement stays
   deterministic and replayable. `POST /hosts/{id}/claim` is a long-poll of at most 30 s.
   It returns `{job_id, attempt, kind, runtime, model, rendered prompt, json_schema,
   limits{max_turns, token_budget}, worktree{repo, base_sha, branch}, mcp_config}`. The
   daemon sends `POST /jobs/{id}/ack {attempt, pgid}` once the process group has started.
   Claim and ack are idempotent per `(job_id, attempt)`. Only the core creates a new
   attempt, and only after the old one is declared dead. That is why `kill -9` cannot
   cause a duplicate dispatch.
5. **Stream.** `POST /jobs/{id}/events {attempt, events[{seq, ts_host, type}]}` carries
   runtime events, turns, tokens and resource peaks. The core acks the highest
   contiguous `seq`. The daemon keeps an append-only spool per job until it is acked.
   A daemon-local MCP server offers `brief_update` and `submit_result`, which proxy to
   the core. That gives `claude -p` and OpenCode one surface (R3 briefs-in-store, R10).
6. **Result.** `POST /jobs/{id}/result {attempt, exit{code, signal}, structured_output|null,
   raw_tail_ref, usage}` is idempotent per attempt.
7. **Re-attach after a core restart.** The daemon keeps its jobs running and keeps
   spooling, and retries with backoff (1, 2, 4 … up to 30 s). It re-registers with the
   same `boot_id` and its `running_jobs`. Boot reconciliation then **adopts** the jobs
   it knows, marks jobs it expected but that were not reported as dead, and kills
   attempts that are unknown or already superseded.
8. **Offline host.** After `lease_ttl` with no heartbeat the host is `suspect`, and
   nothing new is placed there. After HOST_LOST_MIN (10 min), measured only while the
   core itself is up, the host is `offline`. Its jobs then die with cause `host`, which
   counts as infrastructure and not against the cap, the same rule R6b set for a Qwen
   drop. Their reservations are released and the rows are relaunched on any host with
   the required tags. If the old daemon comes back, the core tells it to kill those
   jobs. A zombie push is fenced because the lander only lands a head sha that the
   current attempt reported. This is the case for a fault-injection test (J50).

### G18 — Local runtime mechanics [choice]

| | Meaning | Effort / rev | Interaction |
|---|---|---|---|
| A | **Probe every heartbeat and use one slot.** Each heartbeat (10 s) the daemon probes `GET 127.0.0.1:8080/health` (llama-server) and reports `opencode-local: available` or not. The daemon may start `opencode serve` itself, but never the model server (R6). The host registers `runtime_slots{opencode-local:1}` and the ledger reserves it (G3 A). **Drop:** a failed probe or an OpenCode session error during a job is a death with cause `runtime-unavailable`, not counted. Before reporting it, the daemon commits and pushes the work in progress to the job's own PR branch and writes the sha into the brief. The job is then relaunched on the next runner of the same tier (R6b). **Budget:** none. Availability is the budget. Each job is capped by TOKEN_BUDGET (§1.11 fallback) | M / easy | R6/R6b as written. A daemon-attested infrastructure death is the only case not counted |
| B | Probe at claim time only | S / easy | A drop is only found when the job dies, which leaves the worktree state unrecorded |
| C | A daily GPU-hours budget | S / easy | Adds a knob for something the user already controls by starting and stopping the server |

**Rec: A.** It carries out R6b's "worktree state recorded in the brief" literally,
without any new knob. The local runtime is not needed for the skeleton.

### G19 — Comparison mode [choice]

Confirmed (R6, R6b): the judge's pick lands or the judge blocks both; comparison is
opt-in per kind and model, with 5 samples per cell.

| | Double block → | Effort / rev |
|---|---|---|
| A | **One failed attempt.** Both PRs are closed. The row is relaunched once on the incumbent runner only, with the judge's notes in the brief. The attempt counts toward RELAUNCH_MAX, so a repeat goes the normal cap route | S / easy |
| B | Straight to an investigator | S / easy |
| C | Straight to a redesign decision | S / easy. Too early: Q4 places redesign at the end of the ladder |

**Rec: A**, which reuses the ladder. The remaining parts, as one Rec bundle:

- **Pre-filter in the core:** a run with red CI or no valid result loses without a judge.
- **Judge tier:** one tier above the higher of the two runners, capped at `frontier`.
  For Sonnet versus Qwen at `standard`, that is `complex`.
- **Rubric:** a typed `{pick: A|B|none, scores{correctness, scope (diff inside the
  declared footprint), test evidence, brief quality}, reason}`. The judge is not told
  which runner produced which run.
- **Cost:** each run and the judge charge their own pool (G2), and the rotation records
  hold a comparison line. Comparison runs only when the Anthropic pool is `ok`, and
  otherwise the task runs once.
- **Footprints:** the twin runs are exempt from overlapping each other. Each takes its
  own reservation. The pair is admitted as a unit or not at all, and falls back to a
  single run after 3 ticks. Neither PR is armed until the pick.

### G33 — Usage-stop error capture [closable]

R11 put this in the skeleton as "one deliberate usage-limit hit". **Close G33** as a
skeleton measure. Mechanics, not a choice: the daemon stores every run's exit code and
the tail of stderr and stream. The deliberate hit burns the **5 h** window with cheap
jobs at a time the user picks. Until the shape is known, an unrecognised exit counts as
an infrastructure death.

---

## Task lifecycle

### G10 — LLM do-surface mapped to core actions and job kinds [closable; full table]

The rows are from core-loop §6. **Action** means deterministic core code (§1.13).

| Source | Item | Becomes |
|---|---|---|
| a l.210 | health did not finish | **Action:** each probe runs with a timeout. A probe that does not finish records `unknown`, which raises an alert |
| a l.215 | ~100 health FAIL/WARN kinds | **Action:** each probe has a coded verdict and remedy (D-f2: "keep its probes, reimplement its verdicts"). A remedy that needs judgment becomes a P1 alert row (job kind worker or investigator). A FAIL kind with no remedy coded becomes an alert row and a porting defect |
| a l.276 | lander landed: put #PR in the row | **Action:** `prs` is set from the job result or the daemon's branch report when the PR is opened. Cleanup actions follow |
| a l.282 | lander failed: write a fixer prompt | **Action** creates a P0 row. **Job: fixer**, its prompt rendered by the core |
| a l.334 | accept or override a fix-unattended skip | **Action:** the coded re-arm and re-land limits (flow 1 §4.4). The user can drop the row |
| a l.339/342 | develop-fixer / develop-unread | **Action:** a P0 red-develop row. An unreadable run is retried through the API, and if it stays unreadable it is a failing health probe |
| a l.358 | relaunched twice: set blocked | **Action:** `blocked/relaunch-cap`. **Job: investigator** classifies the deaths |
| a l.393 | close-merged cleanup lines | **Action on the daemon:** remove the worktree, kill the process group (G17 commands) |
| a l.408 | late red: create a P1 row | **Action:** a row with `late_red_of` (J25). Ids come from a core sequence |
| a l.439–441 | harvest and planner when under 4 eligible | Harvest becomes the typed `follow_ups` field (R4). The planner is a **generator** (job: planner) fired by the firing rule |
| a l.443 | invent N rows from the 4b sources | **Action:** the row-source ladder (flow 4). The judgment parts are **generator jobs**: quality review, security review, e2e growth |
| b l.247 | fold a decision answer into board and docs | **Action:** answer → `carried_by` rows queued (§1.12). Doc edits are a carried **worker** task that opens a PR |
| b l.249 | interpret a free-text steer | **Job: steward** (flow 7). A document goes to **job: ingest** |
| b l.420 | file a fixer row per red CI | **Action:** a red result creates a row. Flaky tests go to the outranking set |
| b l.367… | spawn the printed Agent prompts | **Action:** dispatch is one transaction (job, attempt, reservation) followed by the daemon's claim. There is no gap between stamp and spawn |
| c | reconcile finished workers | **Action:** apply the typed result from the daemon's result event |
| c | sandbox-reap, local-reap | **Action on the daemon**, given the task→status list (D-f2 seam) |
| c | `pr-status --dependabot` | **Action:** Dependabot PRs become rows. Patch and minor bumps are small work (R8b) |
| c | archive-split | **Action:** the archive step (flow 1 §6) |
| c | `usage.sh` before launch, and judging exit 2 | **Action:** usage sample events, with the `stale` state (§1.14) |
| c | lifting a STOP | **Action:** a `checkable` end is evaluated each tick. A `user(...)` end is lifted by a user event |
| c | `## Now`, Idle reason, report prose | **Action:** views rendered from state. `idle_reason` is computed |
| c | decision hygiene 5–5c | Detail docs go to **job: decision-drafter**. Ordering and Open versus Held are an **action** |
| c | CronCreate, `wait-wake`, session start | **Dissolve:** the core daemon's own tick timer plus the watchdog (flow 8) |
| c | daily quality review | **Generator** (job: quality review) |
| c | Monday tier-report verdicts | **Action:** the rotation report (§1.10). The verdict is the user's config change |
| c | commit and push state files | **Dissolve:** Postgres (D-f1) |
| — | worker supervision by the session | **Host daemon:** process groups and death reports |

Every item maps to something. The only follow-on work is the per-kind remedy table for
the health FAILs, which is porting work under D-f2 and needs no user choice.

### G11 — Multi-writer git state [closable]

D-f1 makes the core the only writer to Postgres, with no state in git. R3 puts briefs
in the core store, and workers push only PR branches. The remaining git writes are each
held by one owner:

- each PR branch is written only by the attempt that holds it (an old fixer is stopped
  first, flow 1 §4.1; the head-sha fence in G17 §8);
- develop and main change only through GitHub merges done by the lander;
- core PRs (the spec view, J34) are ordinary PR branches.

There is no shared checkout, because each job has its own worktree. **Close G11** and
record that invariant.

### G12 — Backoff schedule [choice]

| | Meaning | Effort / rev |
|---|---|---|
| A | **Depends on the cause.** For a `usage` cause, `next_attempt_at` is the reset time from the limit error (already confirmed in §1.14). For `network`: 5, 15, 45, then 120 min, capped at 6 h. For `host` and `runtime-unavailable`: no timer, the row is eligible as soon as a matching host or runtime registers as available. For `unknown`: the network schedule. Any jitter comes from a hash of the task id, so a replay gives the same result. After 5 infrastructure requeues in a row there is an alert, never a stop | S / easy |
| B | One exponential schedule for every cause (15 min × 2^k, capped at 6 h) | S / easy |
| C | A fixed 30 min | S / easy |

**Rec: A.** Usage was the dominant cause of downtime, and its exact resume time is
already known. Waiting on a timer for a host that comes back early wastes capacity.

### G14 — Escalation trigger for a redesign [choice]

| | Meaning | Effort / rev |
|---|---|---|
| A | Count only: escalate after 2 investigator cycles on one row without a merge | S / easy |
| B | Investigator verdict only: the typed result has `verdict: plan \| needs-redesign` | S / easy |
| C | **Verdict plus a count backstop:** `needs-redesign` escalates at once, otherwise escalate at 2 investigator cycles without a merge (about 8 jobs) | S / easy |

**Rec: C.** Q4's wording ("if the agent can't figure something out") puts the judgment
with the agent. The core never judges, so it reads the verdict from the typed result.
The backstop stops endless complex-tier spending without ever being a hard stop.

---

## Goals

### G21 — Goals without an exit check [choice; tension with R7 wording]

| | Meaning | Effort / rev |
|---|---|---|
| A | **A check is always present.** A goal created without one gets the default agent check (G25), so its spec ids become *judged built* | S / easy |
| B | A goal without a check is allowed and closes with its last task. Its spec ids get a third status, "unchecked" | S / moderate (a new status value) |
| C | A goal without a check is allowed, but then may not cite any spec ids | S / easy |

**Rec: A.** The R7 close rule ("last task → static OR agent exit check") already
assumes a check. Phases that sat at "built, exit check pending" for weeks are the
failure this prevents. G21 is effectively closed by R7, but the user listed it as open,
so it needs confirmation.

### G23 — Regression detection, the rest [choice]

| | Static checks | Effort / rev |
|---|---|---|
| A | Re-run on every merge to develop | M / easy. Expensive for coverage-style checks |
| B | **A per-check `rerun` field, `on_merge` or `nightly` (default nightly)**, plus an immediate re-run on a late red of one of the goal's PRs | S / easy |
| C | Re-run only on a late red | S / easy. Misses regressions that come from other goals' PRs |

**Agent-checked goals:** they are not re-judged on a schedule. A regression is detected
through a late red on their PRs, or once a static check is added, which also upgrades
the status (R8).

**Rec: B, with agent goals not re-judged.** Each check's cost is in its own config.
Re-judging by agent costs money each time and can disagree with itself, which would
turn into flapping regressions.

### G25 — Exit-check mechanics [choice]

| | Static check shape | Effort / rev |
|---|---|---|
| A | **A command:** `{argv, runs_on: core \| tags[], timeout_min, sha: develop}`. Exit 0 is a pass, and the output is kept. It runs as an action, on the core for git and GitHub lookups, or on a host through the daemon in a develop worktree | S / easy |
| B | A closed set of declarative predicates in the core (`ci_job_green`, `coverage_at_least`, …) | M / easy. Cannot express "quite complex" checks (R7) |

**Agent check (Rec bundle):** tier `complex`, never mechanical (the user's rule,
§1.10). The rubric is a typed result `{verdict, per spec id {built, evidence[file:line
\| test \| PR#]}, missing[]}`. The core **refuses a pass** if any cited id lacks
evidence, which is a deterministic check on the result.

**Rec: A.** It matches the user's "a lookup on git or codecoverage" and needs no
predicate language.

### G31 — Deleted spec ids [choice]

| | Meaning | Effort / rev |
|---|---|---|
| A | **Apply J44.** The lander's pre-check refuses a product PR that deletes an id a goal cites. The fixer marks the id `(withdrawn: …)` instead | S / easy |
| B | Flag only: a cited id missing after a merge raises an alert and a reversible decision to drop it from the goal | S / easy |
| C | Ignore it: the UI shows the id as "deleted in #n" | S / easy |

**Rec: A.** The marker was never used because only prose required it (06 §5 meta-rule).
A pre-check refusal goes through the normal fixer path, so nothing stalls.

---

## Factory-factory, bootstrap, migration

### G13 — Upstream autonomy and fork tracking [conflict]

§1.8 already lists "filing upstream" as irreversible (verified), and R3 makes every
outward action not on the allow-list a decision. As things stand, filing upstream is
therefore a decision that waits for the user. R3 still called it "not settled".

| | Meaning | Effort / rev |
|---|---|---|
| A | **Keep it a decision.** The factory drafts the issue or PR text, and the user approves each filing. Local patches go ahead regardless | S / easy |
| B | Issues with a reproduction are autonomous; PRs remain decisions | S / moderate. It speaks under the user's name |
| C | Fully autonomous | S / fundamental |

**Fork-tracking scope:** none in the skeleton or the MWE. The factory-factory designs it
in step 3 as research leading to a decision, and the user reviews it before it is
applied (R10 split).

**Rec: A.** It is what §1.8 and R3 already say. The experiment's D-45 upstream drafts
did wait, but the loop never stalled on them.

### G28 — Release builds and the input path [mostly closable; the input path is a conflict]

**Release builds:** R3 lets the factory tag and build releases on its own, R12 makes a
version a GitHub release, and the gate is the environment approval. Together these point
to one answer:

- the factory-factory creates the tag and release;
- **a GitHub Actions workflow on factory-core builds the artifacts**;
- the factory-factory deploys itself from the artifact;
- the puddle deploy is a job gated on the environment in the same workflow.

That closes the ownership question.

**Rollback N:** see the knob section.

| Input path (puddle → factory-factory) | Effort / rev | Interaction |
|---|---|---|
| A | **The repo is the interface.** Puddle's retro and incident findings about the core become GitHub issues labelled `factory-feedback` on factory-core. The factory-factory ingests those issues (job: ingest). Neither instance calls the other | S / easy | Needs "issues on own repos" added to the R3 allow-list. **The user must confirm** |
| B | The user carries the input: puddle exports findings and the user hands them to ingest | S / easy | No allow-list change, but the user becomes a relay |
| C | The factory-factory reads puddle's event store read-only | M / moderate | Breaks "unaware of each other" (R8c) |

**Rec: A.** It keeps the two unaware of each other with no human relay, and issues are
inside the allow-list's own-repos spirit.

### G32 — Shadow-mode input [choice]

| | Meaning | Effort / rev |
|---|---|---|
| A | **Replay** the 12-16 → 12-18 trail plus git and GitHub history as recorded events. GitHub is the truth for merges, and the gaps are documented (the 17.6 h lost on 12-17) | M / easy |
| B | Restart the puddle orchestrator during step 4 | S / easy. Costs usage and contends with the factory-factory |
| C | Skip the diff against the orchestrator and do a gated dry-run cutover instead | S / moderate |

**Rec: A.** It costs no usage, and it builds the replay-diff tool that G29 needs anyway.

### G35 — Handover criterion [choice]

| | Meaning |
|---|---|
| A | **Over 7 consecutive days:** at least 10 factory-core PRs merged unattended; at least one goal closed by its exit check; at least one usage `stop` with automatic resume at the reset; zero driver interventions of class `unstick` (a manual state change, kill or relaunch) |
| B | N days without any driver PR |
| C | A checklist of MWE goals closed |

**Rec: A.** It tests the two failure classes that cost the experiment most: usage with
no restart, and needing a human to unstick the loop. Driver PRs that fix bugs do not
reset the count; `unstick` events do. Effort S, easy.

### G36 — Driver bounds [choice]

| | Meaning |
|---|---|
| A | **A bounds table in config,** with a per-knob min and max for the driver: `goal_wip` 1–∞, `small_task_min` 10–60, `decay_flag_n` 3–15, STALE_BLOCKED_H 24–168. `stop`, `usage`/reserve and `release_go` are user-only. The driver authenticates with its own token, so every event carries `actor=driver` and `class ∈ {tune, unstick, feed, fix}` |
| B | The driver may change any knob by ±50 % around its default |
| C | The driver may not tune knobs; it only proposes decisions |

**Driver pacing:** the driver counts as the user's own use for the reserve (R3: the
core cannot pace an outside session). It does incident work only while the core's state
is `judge` or `stop`, which extends J54. **Rec: A.** It is explicit, and the event
classes feed G35.

---

## Knob values

| Knob | Proposed | Reasoning |
|---|---|---|
| `small_task_min` | **30 min** median run time | Median launch→merge is 1.47 h (metrics §funnel), so 30 min picks out the fast part. The 5-run floor (J35) still applies |
| `decay_flag_n` | **5** | Decisions take a median of 7 h (UI) to 27 h (all) to be answered. At the experiment's merge rate, 5 dependents is less than a day of work, so the flag shows before the user's next sitting. It also matches the 5-sample convention |
| rollback N | **60 min** (expressed in ticks once the tick period is set), **extended until at least one job result has been applied**, max 4 h | A version that never completes a job has not been tested. Launch→merge medians are about 1.5 h |
| `goal_wip` | **unlimited** (already confirmed, R7b) | Closed. Measure it once 3 or more goals run in parallel |
| STALE_BLOCKED_H | **per reason:** `relaunch-cap` 24 h (an investigator should finish within hours), `not-reproducible` 14 d (its exit waits for a failure that may not come), `redesign` exempt while the decision is open (J23) | A single 72 h value (J16) is noisy for `not-reproducible` and slow for `relaunch-cap` |

---

## MWE-cut conflicts (J52)

**1. Fixed concurrency against "no hard cap" (J3; user 11-16).**

| | Meaning | Effort / rev |
|---|---|---|
| A | **A per-host `max_jobs` in registration** for the MWE, the same shape as J3's per-host ceiling. Daemons record peaks from the skeleton on, so the v1 ledger (G3 A) starts with samples | S / easy |
| B | Build the reservation ledger in the MWE with per-kind defaults | M / easy |
| C | A global concurrency number | S / easy. Contradicts the user's rule |

**Rec: A.** It is host-scoped, not a global cap, and the MWE runs on one host anyway.
The user still has to confirm it, because it is a count.

**2. No job adoption against the confirmed daemon re-attach.**

| | Meaning | Effort / rev |
|---|---|---|
| A | **The protocol carries re-attach (G17 §7); the MWE's policy is kill and relaunch.** On re-register, the core replies `kill[]` for every running job. Adoption is switched on later with no protocol change | S / easy |
| B | Full adoption in the MWE | M / easy |
| C | Drop re-attach from the design | S / moderate. Reverses a confirmed item |

**Rec: A.** The confirmed design stays intact. The skeleton's `kill -9` measure (no
duplicate dispatch) is met by kill-and-relaunch, and fresh relaunch from the brief is
already the confirmed recovery.
