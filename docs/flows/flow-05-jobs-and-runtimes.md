# Flow 5 — Jobs and runtimes (draft)

*Draft, 2026-12-19; **revised 2026-12-20** (the flow 5/6 cross-check: decisions
A–F and the cross-check fixes, `STATUS.md` 2026-12-20; the skeleton holes as
judgments J79–J94; the usage probe and the final-review fixes, J97–J99, later
the same day). Drawn for the walking skeleton and the cut-down MWE first
([04-strategy.md — Steps](../04-strategy.md#steps), build steps 1 and 2); v1-only
parts are marked. Sources: `STATUS.md` "Decided" (rounds 2, 3, 5, 6/6b, 10–13,
gap closing batches 1–7, the rollback entry, the review of the reversible
defaults, the walking-skeleton design points), [flow 1](flow-01-task-lifecycle.md),
the glossary ([§1.1](../05-glossary.md#11-taskstate), [§1.3](../05-glossary.md#13-host_tags),
[§1.10](../05-glossary.md#110-model_tier), [§1.11](../05-glossary.md#111-turn_budget),
[§1.13](../05-glossary.md#113-dispatch), [§1.14](../05-glossary.md#114-usage_state),
[§1.15](../05-glossary.md#115-brief)), [06-building-blocks.md — Host agent
daemon](../06-building-blocks.md#host-agent-daemon) and
[D-rt](../decisions/D-rt-agent-runtime.md). The G17 protocol sketch, the G3
ledger and G7 in `.drafts/gap-options-2026-12-19.md` are used only where STATUS
confirms them; everything beyond is labelled **judgment**. **Reviewed by the
user 2026-12-20** (flow 5 is drawn with the user, round 10; the code gate
passed); the review's decisions are applied: J89 revised, the `claude -p`
adapter corrected (F5-J18 revised), job-stream usage samples, and J100–J105.
**Extended 2026-12-22** for flows [2](flow-02-decisions.md),
[4](flow-04-scheduling.md), [8](flow-08-recovery.md) and
[11](flow-11-generators-goals.md), and not yet reviewed in these places: jobs
without a task and the new job kinds (§1.1), `questions[]` and
`follow_ups[].needs` (§5.1, §5.2), the redesign shape of J67 (§5.3), the
exit-check, judge and review payloads (§5.4 to §5.6), and what a follow-up row inherits
(§5.2).
None of this is built.*

*Extended 2026-12-23, before the `review` job of flow 6 is built, and not reviewed by the
user: the placement of a judged head (§3.10), the rules of the `review` payload (§5.6) and the
rejects that count (§7.1).*

**Labels** (working agreement, 2026-12-13): `verified` (evidence settles it,
cited), `confirmed` (the user decided it, dated), `judgment` (a proposal and a
reversible default; new ones are numbered F5-J*n* and listed in
[§13](#13-judgments-introduced-by-this-flow)). **Scope tags:** **[S]** walking
skeleton, **[MWE]** cut-down MWE, **[v1]** later. An item tagged [S] is also in
the MWE and v1.

The glossary, the building blocks and STATUS now agree with this flow on the
reservation key (§1.3), the result channel of `claude -p` (§4.1) and the
handling of an unrecognised exit (§7.2) (cross-check, 2026-12-20).

## 0. The flow in one paragraph

The tick places a job on a host and, **in one transaction**, records the job,
its attempt, the reservation and the task's `queued → running` transition. The
core then sends an `Assign` down the host's gRPC stream. The daemon records the
assignment durably, starts the runtime in its own process group, and streams
back `Started`, normalised runtime events, resource samples and brief updates,
all sequence-numbered and spooled until the core acks them. The run ends in one
of two ways: a `Result` carrying a typed payload that validates against the
job kind's schema, or a `Death` with a cause from a closed set. The core applies
a valid result as a **proposal** ([§1.1](../05-glossary.md#11-taskstate) write
owner) and classifies a death as counted or not, with a backoff by cause. A dead
attempt is never resumed: the next attempt starts fresh from the brief. The only
exception is the bounded result resume of §7.4. Every input is an event before
it is used, so replaying the log reproduces the state.

## 1. Objects

### 1.1 Job and job kinds

A **job** is one unit of judgment work dispatched to a runtime: brief in, typed
result out ([§1.13](../05-glossary.md#113-dispatch); confirmed 2026-12-13). A job
links to at most one task. A task can own several jobs over its life: its
worker job (a relaunch is a new attempt of the same job), a new worker job
for each driver `unstick` in the skeleton (§7.3; **judgment**, J98), an
investigator in `deaths` mode at the relaunch cap, and in comparison mode [v1] two runner jobs
and a judge. **A fixer is not a job of the task whose PR it fixes:** each fix
round is a separate P0 task row linked to that task and PR by `fix_of`, and
that row's own job writes the PR's branch (confirmed 2026-12-20, decision A;
details **judgment**, J79).

**The task's current job** (**judgment**, J101). Because a task can own
several jobs, the state keeps a pointer, `task.current_job`. The fold sets it
from every `job.created` linked to the task, except an investigator in
`deaths` mode, which runs beside the blocked task and does not replace its
work. So the pointer moves on the task's first job and on each `unstick`
(J98). It is a field of the folded state, not an event of its own; comparison
mode [v1] sets it when its flow is drawn. A job's **current attempt** is its
newest attempt (`attempt`). **The task's current attempt**, wherever the
design says it (flow 1's `dead` rule, J99; capacity; the head-sha fence,
§3.7; the task view, §11), is the current attempt of `task.current_job`. An
attempt of a job the pointer has left is not current: its result or death is
recorded, never applied (refusal 5).

| field | meaning | label |
|---|---|---|
| `job_id` | `J-<n>`, allocated from the event log's sequence, so replay allocates the same ids | judgment (F5-J1) |
| `kind` | the closed set below | confirmed (job kinds, 2026-12-13; per-kind tier map J5, [§1.10](../05-glossary.md#110-model_tier)) |
| `tier` | from the fixed kind → tier map in code ([§1.10](../05-glossary.md#110-model_tier)) | verified (J5) |
| `runtime`, `model` | chosen at placement from the user's tier → (runtime, model) config ([§1.10](../05-glossary.md#110-model_tier)); recorded on the attempt, since a relaunch may land on another runtime of the same tier | confirmed (tier map is user runtime config, 2026-12-13); per-attempt recording judgment (F5-J2) |
| `task_id` | optional link to a task. Planner, quality-review, ingest, exit-check, decision-drafter, judge and review jobs have none. An investigator of deaths has none either: its subject names the task (F5-J140) | judgment (F5-J1) |
| `subject` | [MWE] what a job without a task works on: `decision {decision_id, draft_no}`, `deaths {task_id, job_id, attempt}`, `goal {goal_id}`, `generator-run {generator_id, repo, run_no}`, `ingest {ingest_id}`, `ingest-item {item_id}`, `proposals {job_id}` or `review {repo, pr, head_sha}`. A job has a `task_id` or a `subject`, never both | judgment (F11-J10) |
| `priority` | [MWE] optional, for a job without a task: its place in the queue ([flow 4 §3](flow-04-scheduling.md#3-the-total-order)). Absent means P1 | judgment (F4-J1) |
| `pr` | the PR a `fix_of` row's job works on, copied from the row's `fix_of` (one PR head per fix round, [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)) | confirmed (decision A, 2026-12-20); field judgment (J79) |
| `mode` | sub-mode of a kind: an investigator runs as `deaths` (a job of the capped task) or `red` (the job of a `fix_of` row, fixer ladder) | judgment (F5-J9, J79) |
| `attempt` | the current attempt number, from 1 | confirmed (claim per (job, attempt), G17) |
| `counted_deaths` | deaths that count toward RELAUNCH_MAX (2): a counted death relaunches while the relaunches so far are below 2; the third counted death blocks the task (§7.3) | verified (`find-dead.sh`: "relaunched twice: set blocked") + confirmed (D-150; flow 1 §5) |
| `limits` | `turn_budget`, `turn_ceiling`, `token_budget`, `result_resume_max_tokens` (§8) | verified/judgment per knob (§8) |
| `schema` | the result schema id and version for the kind (§5) | judgment (F5-J9) |
| `state` | `active` → `succeeded` \| `failed` \| `cancelled` | judgment (F5-J1) |

**Job kinds in this flow's scope**:

| kind | tier | writes a branch | result payload | scope |
|---|---|---|---|---|
| `worker` | standard | yes, the task's PR branch | `worker` (§5.2) | **[S]** |
| `fixer` | standard | yes, the PR's branch (the branch of the task in `fix_of`) | `fixer` (§5.2) | [MWE] |
| `investigator` | complex | `deaths` mode: no; `red` mode: the PR's branch, pushed only when it carries out its own plan (J79). Its job has the kind `red-investigator` in the store and on the wire (F5-J154) | `investigator` (§5.3) | [MWE] |
| `exit-check` (agent) | complex (confirmed, G25) | no | `exit_check` (§5.4) | [MWE] (flow 11) |
| `decision-drafter` | complex | no | [flow 2 §4](flow-02-decisions.md#4-drafting) | [MWE] |
| `judge` | per mode ([flow 2 §1.4](flow-02-decisions.md#14-judgment-record)): `decision-default` complex, `duplicate` standard, `comparison` one tier above the higher runner (J59) | no | §5.5 | [MWE]; `comparison` [v1] |
| `planner` | complex | no | [flow 11 §3.1](flow-11-generators-goals.md#31-planner-tier-complex) | [MWE] |
| `quality-review` | standard | no | [flow 11 §3.2](flow-11-generators-goals.md#32-quality-review-tier-standard) | [MWE] |
| `ingest` | complex (J29) | no | [flow 11 §5.2](flow-11-generators-goals.md#52-items) | [MWE] |
| `research` | frontier ([§1.10](../05-glossary.md#110-model_tier)) | no. It is a task row's job | §5.7 | [MWE] |
| `review` | complex | no | §5.6 | [MWE] ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe); **judgment**, F6-J15) |
| steward, retro, resume-check | per [§1.10](../05-glossary.md#110-model_tier) | no | defined in flows 7 and 9 on the shared envelope (§5.1) | [v1] |

**A job may exist before its first attempt** [MWE] (**judgment**, F4-J1). The
flow that wants a job without a task appends `job.created`, and the job waits in
the launch queue for a host like a row does. It waits there again after a death or a
`Reject`, until the next attempt. An investigator of deaths waits the same way
(F5-J140).

### 1.2 Attempt

An **attempt** is one run of a job on one host. Only the core creates an
attempt, and only after the previous one is declared dead or ended, so a crash
cannot cause a duplicate dispatch (confirmed 2026-12-19, G17).

| attempt state | entered by | label |
|---|---|---|
| `assigned` | the dispatch transaction (§2) | confirmed (G17: the tick places and reserves) |
| `accepted` | the daemon's `Accept` (durably recorded on the host before the runtime starts) | judgment (F5-J3) |
| `running` | the daemon's `Started{pgid}` | confirmed (own process group, round 5) |
| `rejected` | the daemon's `Reject` before the runtime starts: **not a death**, no cause and no count; the reservation is released, an alert is raised, and the job is placed again as a new attempt (§7.1) | **judgment** (J81) |
| `ended` | a `Result` the core applied or refused (§5, §7.4) | judgment (F5-J3) |
| `dead` | a `Death`, a host loss, or a core kill; carries a `cause` (§7) | confirmed (causes and counting, G12, G17, walking-skeleton points) |

An attempt records `host_id`, `runtime`, `model`, `worktree_path`, `branch`,
`session_ref` (the runtime's session id, used only by §7.4), the turn and token
counters (§8), the measured peaks, and its `reported_head_sha` — the remote head
the daemon attested at the end of the run. The lander lands only that sha
([flow 6 §4](flow-06-landing.md#4-lander-pre-check); J57).

### 1.3 Reservation

**Keyed by (job_id, attempt)**, carrying `task_id` when the job links one, so
the task view aggregates it: `{job_id, attempt, task_id?, host_id, class, cores,
ram_gb, disk_gb, runtime_slots{}, charged_at, released_at?, release_cause?,
peaks{cores, ram_gb, disk_gb}}`. The ledger is the set of unreleased
reservations; nothing else holds capacity (confirmed 2026-12-19, G3, "more
explicitly integrated with the tasks that spawn the run"; built into the MWE,
batch 1; shape **judgment**, J56). The key is (job_id, attempt), as in the
glossary ([§1.3](../05-glossary.md#13-host_tags); **judgment**, J69, F5-J4).

- **Charged** in the dispatch transaction (§2). **Released** on the attempt's
  `ended` or `dead` event, on a kill confirmation, or at host loss (J56).
- **Peaks** come from the daemon's `ResourceSample`s and are written to the
  reservation on release. The class size is the p90 of the class's last 20 peaks
  once 5 samples exist, else the per-kind default (worker: 4 cores, 8 GB RAM,
  20 GB disk) (J56). [S] records peaks; [MWE] admits on them (confirmed, batch 1;
  built 2026-12-20). A measured size is at most the whole of a host as it is now:
  the host that serves the class and holds the most of it, by its disk first, then
  its RAM, then its cores. Else the class would fit no host again. A host without
  room for the default size, or for the measured one when that is smaller, does
  not count. When none counts, the size stays and `unfittable` is raised. A host
  that is `lost`, or that offers no runtime of the tier with a slot, sets the size
  only when no other host counts (**judgment**, F5-J93). A
  peak counts only when the attempt sent at least one
  `ResourceSample`; the p90 is the nearest rank, taken per dimension; the last
  20 are the class's last 20 releases (**judgment**, J107).
- **Sampling** (daemon): every `resource_sample_ms` (default 10 s) the daemon
  reads the attempt's process group from `/proc` (CPU as utime + stime of each
  process plus its reaped children's, over the interval; resident memory) and
  the allocated size of its worktree. It sends a `ResourceSample` only when a
  dimension passes the peak sent so far, since the core keeps only the peak
  (**judgment**, J108).
- **Task view** (J56): from creation the task shows its expected size from its
  class; while it waits, the binding wait ("waiting for 4 cores / 8 GB on tags
  X"); while it runs, the attempt's reservation next to the measured peaks.
- A host lease does **not** shorten a reservation: a reservation on a `suspect`
  host stays charged until the host is `lost` (**judgment**, F5-J5), so a host
  that returns within HOST_LOST_MIN is not over-committed.

### 1.4 Host

| field | source | label |
|---|---|---|
| `host_id`, enrolment token hash | `core host add <name>` | judgment (J57) |
| `tags[]`, `resources{cores, ram_gb, disk_gb}`, `properties{load_ceiling_pct?, max_jobs?}` | `Register` | confirmed (tags, resources, round 5 / 2026-12-19); properties judgment (J3, J56) |
| `runtimes[]` | `Register`, updated by `Heartbeat` | confirmed (G18) |
| `boot_id`, `daemon_version`, `protocol_version` | `Register` | judgment (J57) |
| `session_epoch` | the core, on each accepted `Register` (previous + 1) | judgment (J57) |
| `state` | below | confirmed (lost after 10 min, G17); `suspect` judgment (J57) |

| host state | enter when | effect |
|---|---|---|
| `online` | an accepted `Register` | placement allowed |
| `suspect` | no message for `lease_ttl` (30 s) | nothing new placed; reservations stay charged (J57, F5-J5) |
| `lost` | silent for HOST_LOST_MIN (10 min), **counted only in the core's uptime since its current boot** | its attempts die with cause `host-lost` (not counted), reservations released, tokens revoked, rows relaunch on any host with the tags (confirmed, G17; core-up counting J57) |
| `revoked` | `core host revoke` (the user, or the driver with an open surgery) | stream closed; attempts die `host-lost`; registration refused (judgment, F5-J6) |

"Counted only in the core's uptime since its current boot" is computed from the
recorded `core.booted` and `tick.clock` events: silence runs from the later of
the latest `core.booted` and the host's last recorded message, so after a core
restart every host gets a full HOST_LOST_MIN to re-register, and a replay gives
the same verdict. Uptime before an earlier boot never counts (**judgment**,
F5-J6; the same rule as the restart order,
[04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification), J88).

### 1.5 Runtime availability

Per host and runtime: `{runtime, version, available, slots, probe}`.
`claude-cli` is available when the binary answered `claude --version`; the daemon
does not probe auth, since a probe spends usage (**judgment**, F5-J7). It asks at its
start. While the runtime is not available it asks again at each new session and every
5 min, so a `claude` that was slow once needs no restart of the daemon. The next
heartbeat tells the core, and `core status` shows the reason beside the host. `opencode-local` [v1] is available while llama-server's
`/health` answers on every heartbeat, and has one slot (confirmed, G18). The
daemon may start OpenCode's server, never the model server (confirmed, round 6).

### 1.6 Usage pool per runtime

One pool per runtime (confirmed 2026-12-19, G2): `subscription:<account>` is
windowed (5 h / 7 d, [§1.14](../05-glossary.md#114-usage_state)), and
`opencode-local:<host>` [v1] is availability with no window. Flow 5 feeds the
pools: `UsageSample`s from two sources, the **usage probe** and the **job
streams** (both below), and limit errors from job streams (§7.2). Heartbeats
carry no usage. The pool *state machine* is §1.14's; admission against it
is flow 4's. A subscription `stop` or `stale` blocks only subscription jobs.

**Job-stream samples [S]** (confirmed 2026-12-20: "if the runs actually
returned the windows we should just use them"; the details **judgment**,
J102). A `claude -p` stream carries a `rate_limit_event` whose
`rate_limit_info.unifiedWindows.five_hour` and `seven_day` hold
`utilization` (a fraction), `resetsAt` and `status` (verified, fixtures,
claude 2.1.326, 2026-12-20: once per run, even with 5 API messages, so it is
a per-run sample, not a per-turn one). This replaces the earlier reading that
job runs carry no usage (verified from the docs the same day, wrong for this
version).

- **Parse at the boundary.** The adapter turns the event into a typed
  `UsageSample {source: JOB_STREAM, job_id, attempt}` (§4.1). The SDK types
  document only `status`, `resetsAt?` and `utilization?`; the
  `unifiedWindows` fields are undocumented, so fixtures pin the parser per
  CLI version. An event without both windows yields no sample, never an
  estimate (**judgment**, J102).
- **Freshness.** A job-stream sample renews the pool's freshness like a probe
  sample (**judgment**, J102). The probe stays: an idle pool has no job
  streams, and the undocumented fields may go.
- **A limit signal.** A window whose `status` is not `allowed` is an attested
  `usage` signal with that window's `resetsAt`, the same as a typed
  `LimitError`: the adapter also reports `LimitError` (**judgment**, J102).

**The usage probe [S]** (confirmed 2026-12-20, "probe only, hard fail"; the
daemon-side details **judgment**, J97). The status line of an interactive
`claude` session receives `rate_limits.five_hour` and `rate_limits.seven_day`
(`used_percentage`, `resets_at`) on Pro, Max and Ultra plans, after the
session's first API response (verified, docs, 2026-12-20). So one daemon per
subscription pool runs the probe:

- **Which daemon.** The host enrolled with `core host add … --usage-probe
  <pool>` (one per pool; in the skeleton, the one work host), logged in to
  that account; `RegisterReply.usage_probe_pool` tells its daemon to run the
  probe (**judgment**, J97).
- **Supervise.** The daemon starts and supervises an interactive `claude`
  session in a tmux session it owns, under its own user, with a status-line
  script that writes `~/.claude/usage.json` and a `refreshInterval` set
  (confirmed: the probe in tmux; the files and setting per the setup
  checklist).
- **Refresh.** Every USAGE_PROBE_MIN (default 10 min, confirmed) the daemon
  clears the probe's context (`/clear`) and sends one cheap prompt, so a new
  API response refreshes the numbers. The probe has no tools, no MCP servers,
  no auto-memory (F5-J75) and no
  repository; its prompts count as the user's own use, inside the reserve
  ([§1.14](../05-glossary.md#114-usage_state)).
- **Ship.** When `usage.json` is rewritten after that prompt's response, the
  daemon sends `UsageSample` with `sampled_at` = the time the status line wrote
  it. A file not rewritten since the prompt is not a sample: the daemon ships
  nothing and reports `UsageProbe{state: NO_REFRESH}` (**judgment**, J97). It
  waits half the interval for the rewrite, and 2 min at most, or the time
  that the daemon's setting `probe.refresh_wait_s` names (1 s to 1 h).
- **Restart.** If the tmux session or the `claude` process is gone, or two
  prompts in a row bring no refresh, the daemon reports
  `UsageProbe{state: DOWN}`, kills what is left of the probe and starts a new
  one, then reports `UsageProbe{state: RESTARTED}`; restarts back off 1, 2, 4 …
  up to 10 min (confirmed: the daemon restarts a dead probe; the schedule
  **judgment**, J97). A session that tmux does not start is tried 5 times, 200 ms
  apart, and is then `DOWN` with the error of tmux (**judgment**, F5-J106). A call of tmux
  that has no answer in 10 s is ended and counts as an error.
- **Start.** `claude` asks once whether to trust the probe's own folder, with
  "No, exit" selected. The daemon sends the arrow key, and Enter only once the
  pane has the mark of the selection (`❯` or `>`) before "Yes" and not before
  "No". A key without an effect is sent again after 3 s. A dialog that does
  not show which one answer is selected gets no key. The daemon goes on once
  the pane shows the probe's own status line, which `claude` has only below
  its prompt. A screen with neither that line nor the dialog gets no key. A
  `claude` that shows no prompt within 30 s, or within the time that the
  daemon's setting `probe.start_wait_s` names (1 s to 10 min), is a failed
  start: `DOWN`, and a restart with the backoff above. If the daemon does not
  know the screen, the report says so (**judgment**, F5-J78, F5-J79 and F5-J82).
- **Stop.** A daemon that gets SIGTERM or SIGINT ends its probe's session and
  exits with 0. It waits 5 s for tmux, and a tmux that is stuck leaves a line
  in the log and not a daemon that runs on. A daemon that crashes leaves the
  session. The next start of the same daemon replaces it: it kills what is
  left and starts a new one, as after a lost session. The tmux server listens
  on `tmux.sock` in the daemon's `state_dir`, so two daemons with the same
  host name do not meet (**judgment**, F5-J77).
- **Hard fail in the core.** The core marks the pool `stale` when its newest
  `usage.sampled` is older than USAGE_FRESH_MIN (default 2 × USAGE_PROBE_MIN =
  20 min) by `tick.clock`, or none exists. A `stale` pool launches no new job,
  P0 included; running jobs continue; the core raises a `usage-stale` alert.
  Local pools are unaffected. There is no estimation fallback: the pool leaves
  `stale` only on a fresh sample (confirmed 2026-12-20; replaces J55; P0's
  exclusion is the record's reading of "hard fail").

## 2. Dispatch

### 2.1 Placement

Placement is a **pure function of recorded events** (confirmed, round 8d;
[02-constraints.md — Replayable core](../02-constraints.md#replayable-core)).
The tick reads its clock as an event (`tick.clock`, J47) and walks the computed
`launch_queue` in order ([§1.2](../05-glossary.md#12-launch_queue); flow 4). For
each job it picks a host by this deterministic rule (**judgment**, F5-J8):

1. candidates: hosts `online`, tags ⊇ the task's required tags, no scoped STOP
   on the host's tags ([§1.6](../05-glossary.md#16-knobs); a repair takes a
   stopped host when no other candidate has room, F4-J80), the runtime of the
   tier's mapping available with a free slot, the runtime's pool admitting the
   row's priority ([§1.14](../05-glossary.md#114-usage_state)), `max_jobs` not
   reached;
2. fit: Σ unreleased reservations on the host + the class size ≤ resources ×
   `load_ceiling_pct` (J56);
3. choose: the candidate with the most free cores after placement; ties by
   `host_id`;
4. if the tier maps to several (runtime, model) pairs, try them in the user's
   configured order.

A job with no candidate stays eligible with binding reason `reservation`,
`runtime`, `usage` or `stop` ([flow 4 §4](flow-04-scheduling.md#4-the-gates)), and smaller rows behind it may pass (fill mandate; J56).
A row no registered host could ever fit raises an alert (J56; flow 1 refusal 7).

### 2.2 The dispatch transaction

One Postgres transaction appends, in this order, and commits or appends nothing
(confirmed: "charged at dispatch, in the same transaction as the job and attempt
records", G3; the transaction's content **judgment**, F5-J8):

1. `job.created` (only for a new job; a relaunch reuses the job, and a job that
   was created earlier and waited in the queue has its event already);
2. `attempt.created {job_id, attempt, host_id, runtime, model, reason, paced}`;
3. `reservation.charged {job_id, attempt, task_id?, host_id, class, size}`;
4. the task's `task.state_changed {queued → running}` (flow 1's event), when the
   job links a task and the task is `queued`;
5. `job.assign_pending {job_id, attempt, host_id}` — the outbox entry;
6. `token.mint_ordered {job_id, attempt, repo, permissions}` — the intent to
   mint the job's GitHub token (§3.9; **judgment**, J100).

After the commit, the effect runner mints the token and records
`token.minted` (§3.9), and the core sends `Assign` on the host's stream. Sending is not an event: on reconnect or core restart, the
core re-sends `Assign` for every attempt that is `assigned` and not `accepted`.
The daemon dedupes (§2.3).

### 2.3 At most once per (job, attempt)

(Confirmed 2026-12-19, G17: "claim at most once per (job, attempt)".)

- The core places an attempt on **one** host and never moves it: a different
  host means a new attempt, created only after the old one is dead (confirmed).
- The daemon writes `(job_id, attempt)` to its local spool and fsyncs **before**
  it spawns the runtime. An `Assign` for a pair it already holds is answered with
  that pair's current status and never spawns again (**judgment**, F5-J3).
- The core records the first `Accept` for a pair. A duplicate `Accept` from the
  same host and `boot_id` is a no-op; an `Accept` from any other host, or for an
  attempt that is not current, is refused and answered with `Kill` (refusal 2).
- So a `kill -9` of the core, the daemon or the runtime at any step yields at
  most one running process per (job, attempt) — the skeleton's first
  fault-injection measure ([04-strategy.md — Steps](../04-strategy.md#steps);
  J50). The kill points to test: before the commit; after the commit and before
  `Assign`; after `Assign` and before `Accept`; after `Accept` and before
  `Started`; mid-run; after `Result` and before its ack.

## 3. The daemon protocol

**Transport:** one gRPC bidirectional stream per daemon (tonic), outbound HTTP/2
through the internal traefik; protobuf messages are the typed, versioned
contract (confirmed 2026-12-19, batch 2, G17). **The stream is TLS end to end**:
traefik terminates TLS with h2 (ALPN) on the route, or passes TLS through to the
core; never plaintext h2c, since every message carries a bearer host token and
`Assign` carries a GitHub token (**judgment**, J91). Sequence
numbers, acks, a local disk spool and reconnect apply because any connection
can drop (confirmed). The message set below is **judgment** (F5-J10) except
where a line cites a confirmed item.

### 3.1 Service definition

```proto
syntax = "proto3";
package factory.hostlink.v1;

// Auth on both RPCs: gRPC metadata "authorization: Bearer <host token>".
// The core stores only the token's hash (J57).
service HostLink {
  // Unary. Must succeed before Link; returns the session epoch.
  rpc Register(RegisterRequest) returns (RegisterReply);
  // One long-lived bidirectional stream per daemon session.
  // Metadata "x-session-epoch" must equal the epoch Register returned.
  rpc Link(stream DaemonMsg) returns (stream CoreMsg);
}

message RegisterRequest {
  string host_id = 1;
  string daemon_version = 2;
  uint32 protocol_major = 3;           // core refuses an unknown major
  uint32 protocol_minor = 4;
  string boot_id = 5;                  // new on every daemon start (J57)
  repeated string tags = 6;
  Resources resources = 7;             // cores, ram_mb, disk_gb (free + total)
  HostProperties properties = 8;       // load_ceiling_pct?, max_jobs? (J3, J56)
  repeated RuntimeInfo runtimes = 9;
  repeated RunningAttempt running = 10;    // jobs still alive on this host
  repeated SpoolCursor spool = 11;         // per boot_id: highest seq spooled
  uint64 last_cmd_seq_applied = 12;        // core→daemon commands applied
  repeated FinishedAttempt finished = 13;  // ended; Result or Death spooled, unacked (J106)
}

message RuntimeInfo   { string runtime = 1; string version = 2; bool available = 3;
                        uint32 slots = 4; string probe_detail = 5; }
message RunningAttempt{ string job_id = 1; uint32 attempt = 2; int32 pgid = 3;
                        Timestamp started_at = 4; }
message SpoolCursor   { string boot_id = 1; uint64 last_seq = 2; }
message FinishedAttempt { string job_id = 1; uint32 attempt = 2;
                        string boot_id = 3; uint64 seq = 4; }  // the spooled terminal message

message RegisterReply {
  uint64 session_epoch = 1;
  uint32 heartbeat_s = 2;              // 10 (J57)
  uint32 lease_ttl_s = 3;              // 30 (J57)
  repeated SpoolCursor acked = 4;      // replay the spool after these
  uint64 resend_cmds_from = 5;         // core re-sends commands > this
  repeated Disposition dispositions = 6;  // one per RunningAttempt
  string usage_probe_pool = 7;         // set: this daemon runs that pool's probe (§1.6)
}
message Disposition {
  string job_id = 1; uint32 attempt = 2;
  enum Action { KILL = 0; ADOPT = 1; }  // [S]/[MWE]: always KILL (batch 7)
  Action action = 3;
}

// ---------- daemon → core ----------
message DaemonMsg {
  string boot_id = 1;
  uint64 seq = 2;                      // per boot_id, gap-free, spooled
  Timestamp ts_host = 3;
  oneof body {
    Accept accept = 10;
    Reject reject = 11;
    Started started = 12;
    RuntimeEvent runtime_event = 13;
    ResourceSample resource_sample = 14;
    BriefUpdate brief_update = 15;
    Result result = 16;
    Death death = 17;
    Heartbeat heartbeat = 18;
    UsageSample usage_sample = 19;
    TokenRequest token_request = 20;
    Attachment attachment = 21;
    CleanupDone cleanup_done = 22;     // flow 6
    CmdAck cmd_ack = 23;               // acks core cmd_seq
    UsageProbe usage_probe = 24;       // probe health (§1.6)
  }
}

message Accept   { string job_id = 1; uint32 attempt = 2; }
message Reject   { string job_id = 1; uint32 attempt = 2;
                   enum Reason { RUNTIME_UNAVAILABLE = 0; DISK_FULL = 1;
                                 CAPACITY = 2; WORKTREE_FAILED = 3; OTHER = 4; }
                   Reason reason = 3; string detail = 4; }
message Started  { string job_id = 1; uint32 attempt = 2; int32 pgid = 3;
                   int32 pid = 4; string worktree_path = 5; string branch = 6;
                   string base_sha = 7; }
message RuntimeEvent {
  string job_id = 1; uint32 attempt = 2;
  uint64 job_seq = 3;                  // index in the runtime's own stream
  oneof kind {
    SessionInit init = 10;             // session_ref, model, tools
    Turn turn = 11;                    // turn_no, tokens (§8)
    ToolUse tool_use = 12;             // tool name and tool_use_id, no arguments
    LimitError limit_error = 13;       // window, reset_at (§7.2)
    ApiError api_error = 14;           // structured type/status only
    DirectiveDelivered directive_delivered = 15;
    ResultResume result_resume = 16;   // §7.4
    ToolResult tool_result = 17;       // tool_use_id only, no content (§7.5)
  }
}
message Turn { uint32 turn_no = 1; uint64 input_tokens = 2; uint64 output_tokens = 3;
               uint64 cache_read_tokens = 4; uint64 cache_write_tokens = 5;
               uint64 context_tokens = 6; }   // §8
message ResourceSample { string job_id = 1; uint32 attempt = 2;
                         float cores = 3; float rss_gb = 4; float disk_gb = 5; }
message BriefUpdate { string job_id = 1; uint32 attempt = 2; string request_id = 3;
                      repeated BriefOp ops = 4; }          // §6
message Result {
  string job_id = 1; uint32 attempt = 2;
  bytes payload_json = 3;              // the typed result (§5), validated locally
  Exit exit = 4;                       // code, signal, runtime_subtype
  Totals totals = 5;                   // turns, tokens, cost estimate
  BranchAttestation branch = 6;        // remote head read with git ls-remote
  bool result_resumed = 7;             // §7.4
  string raw_tail_ref = 8;             // Attachment id (≤ 64 KB, J58)
}
message BranchAttestation { string repo = 1; string branch = 2;
                            string remote_head_sha = 3; Timestamp read_at = 4;
                            bool absent = 5; }  // the read worked, no such branch (F5-J83)
message Death {
  string job_id = 1; uint32 attempt = 2;
  Cause cause = 3;                     // closed set, §7.1 (J78 names)
  Exit exit = 4;
  Timestamp limit_reset_at = 5;        // cause USAGE only
  string schema_errors_json = 6;       // cause INVALID_RESULT only
  BranchAttestation wip_push = 7;      // cause RUNTIME_DROPPED (G18)
  string raw_tail_ref = 8;
}
message Heartbeat { HostLoad load = 1; repeated RuntimeInfo runtimes = 2; }
message UsageSample { string pool = 1; float five_h_pct = 2; float seven_d_pct = 3;
                      Timestamp five_h_resets_at = 4; Timestamp seven_d_resets_at = 5;
                      Timestamp sampled_at = 6;
                      enum Source { PROBE = 0; JOB_STREAM = 1; }
                      Source source = 7;     // the probe's usage.json, or a
                      string job_id = 8;     // job stream's rate_limit_event (§1.6);
                      uint32 attempt = 9; }  // job_id and attempt for JOB_STREAM only
message UsageProbe  { string pool = 1;
                      enum State { DOWN = 0; RESTARTED = 1; NO_REFRESH = 2; }
                      State state = 2; string detail = 3; }
message TokenRequest { string job_id = 1; uint32 attempt = 2; }
message Attachment { string id = 1; string job_id = 2; uint32 attempt = 3;
                     string kind = 4; uint32 chunk = 5; bool last = 6; bytes data = 7; }
message CmdAck { uint64 cmd_seq = 1; }

// ---------- core → daemon ----------
message CoreMsg {
  uint64 cmd_seq = 1;                  // per host, gap-free; daemon acks
  oneof body {
    Assign assign = 10;
    Kill kill = 11;
    Interrupt interrupt = 12;          // [v1] OpenCode only
    Directive directive = 13;
    TokenGrant token_grant = 14;
    Cleanup cleanup = 15;              // flow 6
    Ack ack = 16;                      // acks daemon seq (per boot_id)
    BriefUpdateReply brief_reply = 17;
  }
}

message Assign {
  string job_id = 1; uint32 attempt = 2; string kind = 3;
  string runtime = 4; string model = 5;
  string rendered_prompt = 6;          // brief + task + template version
  string result_schema_json = 7;       // §5
  Limits limits = 8;                   // turn_ceiling, token_budget,
                                       // token_ceiling, result_resume_max_tokens
  Worktree worktree = 9;               // repo, base_branch, branch, start_from_sha;
                                       // judged_head and last_failure for a kind
                                       // that judges a head (§3.10, F5-J33);
                                       // previous_verdict, task_text (F5-J44, J45);
                                       // read_branch (§3.10, F5-J111);
                                       // files (§3.10, F5-J111, F5-J122)
  ToolProfile tools = 10;              // per kind, in code (§4.1)
  TokenGrant token = 11;               // never written to the spool
}
message Kill      { string job_id = 1; uint32 attempt = 2; string reason = 3;
                    uint32 grace_s = 4; }        // SIGTERM, grace, SIGKILL
message Interrupt { string job_id = 1; uint32 attempt = 2; }
message Directive { string job_id = 1; uint32 attempt = 2;
                    enum Kind { CHECKPOINT = 0; } Kind kind = 3; string text = 4; }
message TokenGrant{ string job_id = 1; uint32 attempt = 2; string token = 3;
                    Timestamp expires_at = 4; }
message Ack       { string boot_id = 1; uint64 seq = 2; }  // highest contiguous
message BriefUpdateReply { string request_id = 1; bool ok = 2;
                           repeated string errors = 3;
                           repeated string directives = 4; }   // §8.2
```

### 3.2 Sequence numbers, acks and the spool

- **Daemon → core.** Every `DaemonMsg` gets the next `seq` for its `boot_id` and
  is appended to the local spool (fsynced at once for `Accept`, `Started`,
  `Result`, `Death`, `CleanupDone`; batched every 100 ms otherwise). The core
  commits the message as an event, with a unique key on (host_id, boot_id, seq),
  and only then acks the highest contiguous `seq`. The daemon drops acked
  entries. A replayed duplicate hits the unique key and is a no-op (confirmed:
  seq, acks, spool, G17; durability order **judgment**, F5-J10, from J47).
  A message the core cannot read is recorded as `input.refused` under the same
  key and acked like any other; the session goes on. Ending the session on it
  would leave it unacked, and the daemon would replay it, with everything
  behind it in the spool, on every reconnect (**judgment**, J124). A
  `brief_update` recorded as refused changed no brief, so its
  `BriefUpdateReply` is `ok: false` with the refusal's reason.
- **No message is too large to pass** (**judgment**, F5-J53). gRPC ends a
  stream on a message over the limit of its reader. The reader gets a status
  with the two sizes and no message, so the core cannot name the message in an
  ack, and the daemon sees its stream close without a reason. The daemon would
  send the same message first in the next session, and nothing behind it in
  the spool would arrive. The limits are constants of `fc-proto` (`link`):
  - DAEMON_MSG_MAX (1 MiB): the most bytes of one `DaemonMsg`, counted as it
    is sent. The spool takes nothing larger, and it applies the rule below to
    every entry it loads, so an entry from before the rule fits too.
  - MESSAGE_MAX (16 MiB): the most bytes that either end reads in one message.
    gRPC's default is 4 MiB. The core reads 16 times what a daemon may send,
    and applies the rule below itself to a `DaemonMsg` over DAEMON_MSG_MAX.
    Such a message comes from a daemon without the rule, and its record does
    not depend on the daemon's version.
  - RESULT_PAYLOAD_MAX (DAEMON_MSG_MAX less 64 KiB): the most bytes of the
    JSON of a result (§7.4).

  The rule for a `DaemonMsg` over DAEMON_MSG_MAX:
  - A `Result` becomes a `Death` with the cause `invalid-result`, the exit of
    the run, and one error that names the bytes of the message and the limit.
    A result that is cut is no result. The daemon refuses a result to its run
    before that (§7.4), so only a `Result` of a daemon without the rule ends
    this way.
  - A `BriefUpdate` that a run sends now is refused to the run by the daemon,
    with the bytes of its message and the limit (§3.11). It gets no `seq`.
  - In every other message, and in a `BriefUpdate` from a spool, the texts
    share equally what the rest of the message leaves of DAEMON_MSG_MAX. A
    text over its share is cut at a character boundary and ends with
    `… [<n> of <m> bytes cut]`. A text that held JSON holds none after that,
    because the note is outside any string. The core reads a
    `Death.schema_errors_json` that is no JSON as one error, which is the cut
    text. It refuses a `BriefUpdate` whose `value_json` is no JSON as
    `input.refused`, and the brief does not change.
  - A message whose texts would each get less than 128 bytes, or whose bytes
    are in no text, keeps its `boot_id` and its `seq` and loses its body. The
    core records it as `input.refused`, with the bytes it had when the core
    made it fit, and acks it.

  A `boot_id` is no text of a body and is not cut. It is a segment of the key
  `<host_id>/<boot_id>/<seq>`, and a segment has at most 128 bytes: the store
  indexes the key, and Postgres takes no index entry over 2,704 bytes. A longer
  one is refused like one with a `/`, without a key, and neither the refusal
  nor the log quotes it. Before this limit the insert failed, and a failed
  store ends the core (J88). The key is the only text of a daemon that the
  store indexes.

  A call of `HostLink` is refused before the core reads its body, on its
  headers, unless its bearer token is that of an enrolled host. So only an
  enrolled host makes the core read a message of up to MESSAGE_MAX.

- **No message of a daemon ends the core** (**judgment**, F5-J90; issue 62). A bad one is recorded
  as refused and acked, so the spool of its daemon goes on, and the log that it leaves can be read:
  - **JSON of a run has at most 64 levels** of arrays and objects (JSON_DEPTH_MAX): the value of a
    `brief_update` and the result. The parser reads 127, and the event adds levels of its own. The
    store could not read such an event back, which ended the core, and then each start on that log.
    The daemon refuses a deeper one to its run (§3.11, §7.4). From a daemon without the rule, a
    `BriefUpdate` becomes `input.refused`, with `BriefUpdateReply` `ok: false`, and a `Result`
    becomes the `invalid-result` death that says so.
  - **A number that the core counts on from is at most 2^63 - 1**: `seq`, the `cmd_seq` of a
    `CmdAck` and `last_cmd_seq_applied`. A `seq` over it makes no key, so the refusal has none. A
    `Register` with such a `last_cmd_seq_applied` is refused. The reason does not repeat the
    number, because each reason is an alert of its own.
  - **A time or a quantity outside its range is recorded as the nearest one that fits.**
  - **A number in the JSON of a run is recorded in the form in which the store returns it**: `1e16`
    as an integer, and -0.0 as 0.0. Else a replay would see another value than the rules saw.
  - **A list has at most 1,000 entries** (LIST_MAX). An entry can take one byte in a message and 90
    in the store. A longer list of runtimes or brief ops is refused. A longer list of errors or
    paths is cut, so that the end of a run or of a cleanup is not lost.
  - **A `Register` has at most DAEMON_MSG_MAX bytes**, and lists as above. Another one is refused
    with `invalid_argument`. The spool holds no `Register`, so nothing waits behind it.
  - **A refusal is short, and one host raises at most 10 alerts with them.** A reason can quote what
    the daemon sent. It is cut at 512 bytes. Further refusals are in the log only, and the tenth
    alert says so.
  - **The key of an operator command and the name of a host have at most 128 bytes.** Each becomes a
    part of an event's key, and the index of the store refuses a long one. They are refused with
    `invalid_argument`. No other input of an operator becomes a part of a key.
  - **An ack of a message without a key ends no wait.** Its `seq` is no place in the spool, so a
    result that a `Register` named as finished is still awaited.
  - **An older log stays readable.** The store reads JSON of any depth, and doubles in all their
    digits. The last `seq` of a series is its highest one in range.

  Two ends stay open. The message stays where it is, and the host raises `host-reconnects`:
  - A daemon without the rule that holds a message over MESSAGE_MAX, and any
    daemon whose message does not decode, such as a string that is no UTF-8.
    gRPC gives the core a status and no message. The core ends that session
    with the status, which says what was wrong, and writes the same line to
    its own log. A connection that broke also ends on a status. That one has
    the transport's error as its source, and the core logs nothing for it. A
    daemon with the rule makes a message over the limit fit when it opens its
    spool.
  - A command over MESSAGE_MAX. The daemon reads a command of up to
    MESSAGE_MAX and ends its session on a longer one. The core sends an
    `Assign` again in every session while no `Accept` is recorded, and writes
    a line to its log that names the attempt and both sizes.

  In both the host registers again every second and stays `online`, because a
  `Register` is a sign of life.
- **A host that registers without end raises an alert** (**judgment**, F5-J91; issue 59).
  `host-reconnects`, on the host: 10 registrations within 10 min (RECONNECTS_ALERT,
  RECONNECTS_SPAN) and no `Heartbeat` in between. A daemon sends its first heartbeat 10 s after its
  session opened, so none of those sessions lasted 10 s. The text names the likely cause. If each
  registration has another `boot_id` than the one before, the daemon ends soon after its start, or
  two daemons use the token of this host. Otherwise one end cannot read a message, and the log of
  the core or of the daemon names it. The alert clears at the next heartbeat, or when the
  registrations are further apart. A start of the core empties the count. An update of the daemon, a
  laptop that wakes now and then, and a network that drops but lets heartbeats through stay silent.
  The start deadline ends the attempt meanwhile (§7.5).
- **Core → daemon.** Every command carries the next per-host `cmd_seq`; the
  daemon applies commands in order, records the last applied `cmd_seq` on disk,
  and returns `CmdAck`. On `Register` it reports `last_cmd_seq_applied`, and
  the core re-sends everything after it. Every command is idempotent per (job,
  attempt) (**judgment**, F5-J10).
- **The `Kill` of a stray is owed until the daemon answers it** (**judgment**,
  F5-J47). A stray is an attempt that a host reports and may not run (refusal 2).
  It stays in the state, and the outbox owes its `Kill`, until one of these:
  - the `CmdAck` of that `Kill`. The daemon acks a command after it applied it.
    A daemon that stops after the ack still has the attempt in its ledger, and its
    next `Register` reports the attempt running, which is answered with KILL (§3.5);
  - a `Death`, a `Result` or a `Reject` of the attempt from that host: it runs no
    more;
  - the loss of the host. A host that is `lost` and still silent has no stream. If
    it returns, it registers, and each attempt it runs is answered with KILL
    (§3.6). A lost host that still speaks on an old stream is owed the `Kill`
    until it has been silent for HOST_LOST_MIN again.

  So nothing is owed for ever: a live daemon acks, and a silent one is lost. A
  new session is sent the `Kill` again, which is safe because a `Kill` is
  idempotent. A stray that the host reports again after its ack is owed another.
- **Secrets never reach the spool**: an `Assign` is spooled without its token,
  and a `TokenGrant` is held in memory only (**judgment**, F5-J11).
- **The spool survives a daemon restart.** There is one spool per daemon,
  holding the messages of all its jobs in one `seq` series per `boot_id`. A new
  `boot_id` starts a new series; the old series is replayed first, under its own
  `boot_id` (**judgment**, J83).

### 3.3 Heartbeat, lease and host loss

Heartbeat every 10 s; lease 30 s; `suspect` after the lease with no message;
`lost` after HOST_LOST_MIN (10 min) of silence, counted only in the core's
uptime since its current boot (§1.4) (confirmed 10 min, G17; the rest J57,
F5-J6). Any `DaemonMsg` counts as a sign of life,
not only `Heartbeat` (**judgment**, F5-J6). Every heartbeat is recorded as an
event, since lease verdicts depend on it; compaction is a store concern
(**judgment**, F5-J10).

### 3.4 Reconnect

The daemon reconnects with backoff 1, 2, 4 … up to 30 s (J57). On reconnect it
calls `Register` again with the same `boot_id` (or a new one after its own
restart), its `running` attempts, its `finished` attempts (§3.5, J106), its
spool cursors and `last_cmd_seq_applied`.
The core replies with a new `session_epoch`, the acked cursors, the command
resend point and a disposition per running attempt. Messages carrying an old
epoch are refused (refusal 4).

A connection that is not there with its TLS after 30 s is a failed try. The daemon also gives up
a session in which the core says nothing for 10 min (**judgment**, F5-J160). The core acks each heartbeat,
so a core that stands still or a connection that was lost without a word shows. 10 min is
`HOST_LOST` (§3.6): by then the core has given up the runs of the host. An earlier `Register` would
kill runs that the core still wants (§3.5), because of a short fault in the network.

### 3.5 Re-attach (protocol) vs kill-and-relaunch (MWE policy)

- **The protocol carries re-attach from the start** (confirmed 2026-12-19, batch
  7): `Register.running` + `Disposition{ADOPT|KILL}`.
- **[S]/[MWE] policy: kill and relaunch** (confirmed, batch 7). On every
  `Register` that reports running attempts, the core answers `KILL` for each,
  records `death.classified {cause: core-restart, counted: false}`, releases the
  reservation, and the task relaunches fresh from the brief as a new attempt. A
  `core-restart` death does **not** count (§7.3; **judgment**, J78, F5-J12) and
  has no backoff. The daemon places the new attempt when the old run has ended, or
  after 40 s (**judgment**, F6-J151). A run that has not ended by then still holds its
  worktree, so an attempt on its branch is rejected (§3.10, F5-J110).
- **An attempt that ended while the stream was down is not relaunched**
  (**judgment**, J106). At a `Register` the skeleton also ends every
  `accepted` or `running` attempt of the host that the daemon does not
  report, since no process is left to end it; an `assigned` attempt stays and
  its `Assign` is sent again (§2.2; **judgment**, `.audit/skeleton.tsv`,
  2026-12-20), unless the daemon cannot place it (§3.10, F5-J67). `Register.finished` is the exception. It names every attempt
  whose process has ended and whose `Result` or `Death` is still in the
  daemon's spool, with the `boot_id` and `seq` of that message. The daemon
  takes the list from the unacked terminal messages of its spool, across the
  series of earlier boots.
  The core does not end such an attempt at the `Register`. The `Link` replays
  the spool after the `Register` (§3.2), and the core applies the terminal
  message as any other: a `finish` opens its PR, and a death is classified
  with its own cause. A new daemon `boot_id` changes nothing in this.
  Before J106 every drop of the stream threw away each job that ended during
  it: the attempt died `core-restart`, and the replayed `Result` reached an
  attempt that was no longer current, so it was recorded and never applied.
  - **The wait ends without the message in two cases**, both
    `death.classified {cause: core-restart, counted: false}`. Either the next
    `Register` does not name the attempt again. Or the core has committed the
    spool of that `boot_id` through the named `seq` and no `Result` or `Death`
    came for the attempt: the writer records `host.spool_acked` (§9) at the
    `Register` or before the ack that reaches the `seq`, and the attempt dies
    in the same transaction.
  - **A `Register` that names the attempt again keeps waiting**, so a lost
    `RegisterReply` or a second drop before the replay costs nothing.
  - **`running` is unchanged**: an attempt reported `running` is killed and
    relaunched. An attempt in both lists gets its `KILL` and waits for its
    message. The daemon reads its ledger before its spool, so an attempt that
    ends while the `Register` is built is in one list or both, never in
    neither.
- **[v1] adoption.** The core answers `ADOPT` for an attempt that is current, on
  a host that is not `lost`, and whose `boot_id` matches the one that accepted
  it. It answers `KILL` for anything superseded or unknown. A daemon restart
  (new `boot_id`) with a runtime still alive in its process group may be
  adopted too, since the process group outlives the daemon (confirmed: own
  process group, round 5; adoption rule **judgment**, F5-J12). No protocol
  change is needed to switch adoption on (confirmed, batch 7).

### 3.6 Host suspect and lost

- `suspect`: nothing new is placed on the host; its attempts keep running and
  keep their reservations (J57, F5-J5).
- `lost`: the core appends, in one transaction, `host.lost`, then for each
  attempt `death.classified {cause: host-lost, counted: false}` (confirmed G17),
  `reservation.released`, and `token.revoke_ordered` (revocation is best
  effort, §3.9); the task
  requeues with no timer,
  eligible once a fitting host is available (confirmed, G12).
- **A zombie returns.** If a lost host's daemon reconnects, the core answers
  `KILL` for every attempt it declared dead (J57).

### 3.7 The head-sha fence

The lander lands only a head sha the **current** attempt attested (J57; [flow
6 §4](flow-06-landing.md#4-lander-pre-check)). [MWE] After a fix round that is the head that
the fixer's attempt attested (F6-J160). The attestation is the daemon's
`git ls-remote` read of the branch after the run, in `Result.branch` — never the
agent's own claim (**judgment**, F5-J13). **The fence is the guarantee**: a
returning zombie's push, if it gets one in, is never the attested head of a
current attempt, so it never lands. Token revocation on death (§3.9) is best
effort on top: it narrows the window in which a zombie can push at all, but
the design does not rely on it (**judgment**, F5-J13).

**A remote that does not answer** (**judgment**, F5-J80; issue 75). The daemon asks up to three
times, 2 s apart. Each try has the daemon's setting `remote_head_try_s` (30 s, at most 60). At
that limit the daemon kills the git processes of the try. After the third failure the `Result`
goes out without a remote head, and the daemon's log says why. The core then has no attested
head, so it refuses a result that names a branch as `unattested-head` (§5.2). For a result that
names none, it reads the branch itself (§5.2). Only a read that worked and found no branch sets
`absent`, so the core can tell it from a read that failed (F5-J83). A `Kill` that comes
during the read gives it `grace_s`. After that the `Result` goes out as above: the run was over
before the kill, so its result stands.

**Which head an attempt speaks for** (**judgment**, F5-J60). The daemon reads the
remote head after every valid worker result, whether the result names a branch or
not. That read alone is not the attempt's word, because another process may have
pushed. An attempt speaks for one of two heads:

- the head that its result names, when the daemon read the same one (§5.2);
- the head that its worktree was made from (`Started.base_sha`), when its `finish`
  names no branch and that same head was read after the run, by the daemon or by the
  core (§5.2).

Only such a head becomes the attempt's `reported_head_sha`. So a push by a run
that outlived its attempt (§3.6, §7.7) does not land by the word of a later attempt
that never saw it.

### 3.8 Kill and interrupt

- `Kill`: the daemon sends SIGTERM to the process group, waits `grace_s`
  (default 30 s, **judgment**, F5-J14), then SIGKILL, and reports a `Death` with
  the cause the core named in `reason` (`core-restart`, `cancelled`,
  `budget-exceeded`, `unknown` for a hung run, §7.5). `claude -p` exits 143 on SIGTERM (verified, round 10
  research). The exit of the runtime's process ends the run, whoever still
  holds its stdout (§7.6), so a `Kill` always ends it.
- A `Kill` that comes after a valid `result` ends the run and not that result: the daemon
  reports the `Result`, whatever the kill is for (**judgment**, F5-J103). The work is done
  and paid for. After an invalid one the kill is a `Death`, and the daemon does not ask for
  another `result`.
- A `Kill` that comes while the daemon places the attempt (§3.10) waits until the
  placement is over. Then the daemon sends the `Accept` and the `Death`, and starts no
  runtime. A placement that fails ends in its `Reject`. For a judged head the wait is at
  most about `judged_placement_s` (300 s). A worker's placement has no limit on its time, and
  a git in it that does nothing for 4 min is ended (§3.10). Before the
  placement the daemon can wait for an earlier attempt of the job (F6-J151). A `Kill` ends that
  wait at once: the daemon sends the `Death` alone, and places nothing.
- `Interrupt` [v1]: OpenCode only — abort the current generation and keep the
  session, used to deliver a directive (§8.2). `claude -p` has no equivalent;
  the adapter reports it unsupported.
- The core kills an attempt when: the task is dropped (user, flow 1); the core
  restarts or the daemon re-registers ([S]/[MWE] policy, §3.5); the attempt
  passes the token ceiling (§8); the attempt is superseded (refusal 2); nobody waits for the
  draft of a `decision-drafter` any more ([flow 2 §4](flow-02-decisions.md#4-drafting), reason
  `superseded`); a `review` is
  obsolete ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), reason
  `cancelled`); the run
  hangs (§7.5); the run waits on a usage limit (§4.1, J103). A STOP never kills: started work carries to the end (confirmed,
  2026-12-13).

### 3.9 GitHub tokens per job

(Confirmed 2026-12-19, walking-skeleton design points: a GitHub App owned by the
user; per job, a short-lived installation token limited to that repo with
`contents:write`, used only to push the branch; hosts hold no long-lived GitHub
credentials. Permissions confirmed 2026-12-20, decision D.)

- **One token per job**, scoped to the job's repo and permissions. The core
  mints it for the job's current attempt after the dispatch commit and sends it
  in `Assign`; a relaunch gets a fresh token, and the old attempt's token is
  revoked (**judgment**, J83).
- **Permissions** (confirmed 2026-12-20, decision D): a job token has
  `contents:write` only, plus `workflows` only when the task's declared
  footprint includes `.github/workflows` ([§1.4](../05-glossary.md#14-footprint));
  otherwise such a push fails. A `fix_of` row's job (fixer, `red`-mode
  investigator) pushes the PR's branch with the same rule. `deaths`-mode
  investigator, exit-check, judge and review jobs push nothing: they get
  `contents:read`, or no token if the repo is public (**judgment**, F5-J15).
  The core's own token, which no host sees, has `pull_requests:write`,
  `administration` (rulesets), `actions:write` and `checks:read` (confirmed,
  decision D), plus `contents:write`, which enabling auto-merge and the
  fallback merge of
  [flow 6 §5](flow-06-landing.md#5-arming-and-the-merge-queue) need
  (**judgment**, J95: verify at setup). Posting the `review` status needs
  `statuses:write` too [MWE] (**judgment**, F6-J15: verify at setup).
- **Expiry** (verified, GitHub docs, decision D): an installation token lasts
  1 h and can be scoped to one repository. The daemon sends `TokenRequest`
  **before each push, and whenever under 10 min remain**; the core mints a
  fresh one only for a current attempt (refusal 13) (**judgment**, F5-J15).
- **The `dev` mode** (confirmed 2026-12-20, "gh token stand-in, App later";
  the details **judgment**, J105). Until the user creates the App, the core
  runs with the user's `gh` OAuth token. Every `token.mint_ordered` then
  reads back a `token.minted` with that token's fingerprint, no
  `expires_at` and permissions `dev`. The daemon serves it through the same
  credential helper, so it still never lands in the worktree, the agent's
  environment or the spool (F5-J11). The helper answers every process of the
  daemon's OS user, so a worker can ask it for that token
  ([flow 6 §3.4](flow-06-landing.md#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)). `token.revoke_ordered` reads back `outcome: skipped`, since
  revoking would log the user out. The per-job scoping and the 1 h expiry do
  not hold in `dev`; the head-sha fence (§3.7) and the protected integration
  branch still keep a stray push from landing. `core repo add` takes no
  `--installation-id` in `dev`. Switching to `app` is a config change
  recorded as an event; tokens minted after it are App tokens.
- On the attempt's end or death the core revokes the token. **Revocation is
  best effort**: the revoke call can fail or come after a push, and a token the
  core could not revoke still expires within the hour. The head-sha fence
  (§3.7) is what keeps a zombie's push from landing (**judgment**, F5-J13).
- The daemon serves the token to git through a credential helper on its local
  socket; it never lands in the worktree, the environment of the agent's shell,
  or the spool (**judgment**, F5-J11).
- **Minting and revoking are intents with read-backs** (**judgment**, J100).
  The core decides `token.mint_ordered` or `token.revoke_ordered`; the effect
  runner calls GitHub and records the outcome as an input:
  `token.minted {job_id, attempt, repo, permissions, expires_at, fingerprint}`
  or `token.revoked {job_id, attempt, fingerprint, outcome: revoked | failed
  | skipped}` (`skipped` in the `dev` mode, J105).
  `token.minted` cannot be a decision: the token is random, so a replay cannot
  recompute its fingerprint or expiry. It records a fingerprint, never the
  token (**judgment**, F5-J11). A refresh after a `TokenRequest` is a new
  `token.mint_ordered` for the same attempt.

### 3.10 Worktrees

The daemon keeps a mirror clone per repo and creates one worktree per attempt at
`<root>/<task_id>/a<attempt>` on the branch `task/<task_id>`, starting from the
branch's remote head when it exists, else from the remote head of
`base_branch`: the integration branch configured for the repo (`core repo add …
--integration-branch`; no branch name such as `develop` is assumed)
(**judgment**, F5-J16, J93). The daemon resolves that head from the fetch it
makes for the worktree and reports it as `Started.base_sha`, which the core
records. The core sends the branch by name and reads no sha from GitHub for
the `Assign`: a read it does not record is an input it must not use, and a
failed read sent an empty base that the daemon could only reject
(**judgment**, J127). A `fix_of` row works on the branch of the task in
its `fix_of`, not on a branch of its own (J79). Each job has its own
worktree, and a PR branch is written only by the attempt that holds it
(confirmed, G11). Uncommitted work of a dead attempt is lost unless the death is
a runtime drop (§7.1); the rendered prompt tells the worker to commit and push
after each verified step, and the brief's `State` names the pushed sha
([§1.15](../05-glossary.md#115-brief)). The daemon sets `maintenance.auto =
false` in each worktree's own config. A commit there would otherwise start a
detached `git maintenance run --auto` with its cwd in the worktree, and
cleanup keeps a worktree that has a live process. The mirror keeps automatic
maintenance on, so the fetch for each new worktree maintains the object store
that the worktrees share (**judgment**, F5-J30). Removal is flow 6's cleanup ([flow 6
§8](flow-06-landing.md#8-cleanup)).

**Two rows on one branch** (**judgment**, F5-J110). Git lets only one worktree of a mirror have a
branch. A `fix_of` row and the row it repairs can be on one host, so before the daemon checks out a
branch, every other worktree of the mirror that holds it lets go of it, whichever row it is of:

- Its `HEAD` is detached at the commit it was on. No file and no index entry changes. A merge, a
  rebase or a bisect that nobody finished stays, and can still be finished. It goes on as one that was
  started from a commit: a rebase moves no branch at its end, and `git bisect reset` goes back
  to the last commit of the branch. A rebase of another branch that would move this one too
  (`--update-refs`) moves only the others: the branch goes from the list of refs and from the steps that are
  left. A worktree whose branch was deleted is detached at the commit that the new attempt starts from.
- The daemon does this in the worktree's entry in the mirror, and never through the `.git` in the worktree. A
  run can write that file, and a repository that it names or puts there is not touched. A
  worktree whose directory is gone has only its entry, and that lets go too. The daemon knows the entry in
  git's `files` format of refs only, so it makes every mirror in that one, whatever the default of git is.
- **Commits that origin does not have get a ref in the mirror first** (**judgment**, F5-J113):
  `refs/left/<task>/<commit>`, where the task is that of the branch. That goes for the last commit of the
  branch, which is about to move, and for the `HEAD` of a worktree whose directory the new attempt gets.
  `git -C <mirror> for-each-ref refs/left` lists them, and the daemon's log names each with the command
  that shows it. A ref goes at the first placement in the mirror after 30 days. Its reflog has the date, and
  the mirror's config has git keep that. Files that were never committed in a directory that is replaced
  are gone. So are the unpushed commits of a detached worktree whose directory somebody deleted: git
  forgets its `HEAD` at `git worktree prune`.
- **An attempt that still runs there is an error.** The placement is a `Reject` with
  `WORKTREE_FAILED` that names the worktree, the job and the attempt, and no worktree is detached.
  The daemon asks its ledger, so an attempt counts from its `Assign` to its terminal message. The
  directory of the new attempt counts too: attempts are counted per job, so the first attempts of
  two jobs of one row have the same directory.
- Of two attempts that are placed on one branch at once, the first gets it and the second is
  rejected.
- A cleanup that comes meanwhile waits for the end of the placement. It deletes a branch that no worktree
  holds, and between the detach and the checkout none does.
- A daemon that dies between the two leaves a detached worktree. The next placement does the same
  again.

The same branch in another repo is in another mirror, and stays where it is.

**A git that stands still is ended** (**judgment**, F5-J159). A clone of a big repo over a slow line can take
long, so the placement of a worker has no limit on its time. The daemon looks every 10 s at what the
process group of each git did, in `/proc`: the bytes that its processes read and wrote, also those of
the disk, and their CPU time. A group with a process that waits for a disk at that moment counts as busy:
an `fsync` of a big pack moves no byte. After 4 min in which no byte moved, and the group used less than
a hundredth of a CPU, it ends the group: SIGTERM, and SIGKILL for what is left after 5 s. A git that gets
SIGTERM removes its lock files. One that is only killed leaves them, and then every later placement in the
mirror fails. The attempt is then a `Reject` with `WORKTREE_FAILED` that names the command. Without that, a
silent clone would keep the mirror, and with it every later attempt of the repo on this host. The
same goes for a hook or a filter that a run wrote into the config of the mirror, and for the git of
a cleanup.

- **The files of a worktree are deleted under another name**, and not by git. The deletion of files moves no
  byte and needs next to no CPU, so on a slow disk it looks like a git that stands still. A removal that is cut
  off can leave a worktree without its `.git`, and nobody can tell that one from a worktree with work in it. So
  `git worktree move` first gives `a1` the name `a1.gone`. Git refuses that for a worktree that somebody
  locked, or that has submodules. Then git's record and the branch go, and the files last, for as long as that
  takes. No other git of the mirror waits for them. When the daemon stops meanwhile, the core sends the cleanup
  again, and the next daemon finishes it.
- **A removal asks the keep rules again** once no other git of the mirror runs. Its wait for one can take long,
  and `git worktree move` takes a changed file along, where `git worktree remove` refused. It also keeps the
  worktree of an attempt that still runs: one can have been placed there meanwhile.
- **A placement that fails after `git worktree add` began** removes the worktree again, half or whole. The
  core learns a path from `Started` only, so no cleanup would come for it.
- **A clone gets the name of the mirror once it is whole**, so one that was ended leaves none. A mirror
  without `HEAD` or without the refspec of origin is not whole, and the next placement replaces it. It does
  so only when the folder holds nothing but what a clone makes. Else the placement fails and names what is
  in the way, because `worktrees` or `logs` can belong to work that is nowhere else. When only the refspec is
  missing, it names the command that puts it back.
- **A mirror is of one remote** (**judgment**, F5-J162). Its folder has the name of the repo, with a `_` for each
  character that is no letter, digit, `-` or `.`. So `a_b/c` and `a/b_c` give one folder. Before its fetch, a placement
  compares the URL of the mirror's origin with that of its repo. When they differ it fails, and names both and the
  command that sets the new URL. That command is for one repo at a new URL, such as after a change of
  `repo_url_template`. A run that goes on pushes to the new URL from then on, because its worktree has the config of
  the mirror. Of two repos, one gets a URL in `[remotes]` that is written in another way, such as with `file://` in
  front. Only a placement compares. A kill needs no mirror, and a cleanup finds it by the same name as before.
- **The daemon sets back an origin that a run changed** (**judgment**, F5-J164), such as with `git remote set-url`.
  It keeps the URL in a key of its own in the config of the mirror, `factory.remote`. It writes that key at the clone,
  and after a comparison that finds the right URL. When the key has the URL of the repo and origin has another one, or
  none, a run changed origin. The placement then sets the URL back, says so in the log and goes on. When the key is
  missing or has another URL, the placement fails as above.
- **`repo_url_template` is a URL or a path from the root.** The daemon refuses a relative path at its start, and drops
  a space at either end. Git writes neither into the mirror as it stands in the config, so no comparison could pass.
- **A placement that waits for the mirror is named in the log** after 10 s. Another git has the mirror, and a
  git that waits for a disk is not ended (flow 8 §3).
- **No URL of a remote has a login** (**judgment**, F5-J161). It goes into the log, into the name of the mirror and
  to the core, which records it for good. So the core refuses at its start a URL in `[remotes]` that has one, and
  the daemon one in `repo_url_template`: over HTTP any user, with every scheme a password, and also a query or a
  fragment. The user name alone in `ssh://git@host/path` and `git@host:path` is no secret. An `@` in the path of
  an HTTP URL looks like the end of a login, and is written `%40`. The rule also refuses a few URLs without a login,
  such as `ssh://h:22/a@b.git`, `file:///srv/a:b@c.git` and `file:///srv/a?b.git`: write `%40` for the `@` and `%3F`
  for the `?`, or use a plain path.
- **What git needs instead.** Over HTTP it gets the token of the attempt from the daemon's credential helper (§3.9),
  and the daemon has it ask no other helper. A server that does not take that token needs `ssh` with a key.
- **A login that git adds itself** is cut from what git says before that goes into the log or to the core. A
  person's own git config can put one into a URL (`url.<base>.insteadOf`).
- **Only the user of the daemon can read `mirror_root`** and `state_dir` (mode 0700). A mirror has all of a private
  repo.

Git also gets no program that asks for a password (`GIT_ASKPASS` is empty), because its
window would wait for a person.

**The mirror is written to by the daemon and by the runs** (**judgment**, F5-J158). Its worktrees share
one config and the refs of origin. A `git push -u` of a run writes both, and git fails when another
git has the config file, or when a ref is not what it read before.

- **A placement and a cleanup take turns** (**judgment**, F5-J163). The cleanup waits for the fetch of the
  placement too. At the end of a fetch git reads every worktree and every local branch of the mirror, and it
  fails when one goes meanwhile. Other cleanups in that mirror wait behind that one. Those of other repos, and of
  jobs that only read, do not. No placement does either: the cleanup has no turn yet. A fetch that stands still is
  ended after 4 min (F5-J159), and one that moves has no limit. The files of the worktree are deleted after the turn.
- **Open:** a run that deletes a local branch or prunes worktrees in the mirror during a fetch can still make that
  fetch fail.
- No lock of the daemon holds back a run. So a placement tries its write to the config, or its fetch,
  again when git says that the config is locked, or that a ref of origin was moved or made meanwhile.
  It does so up to 5 times, with 0.5 s between them, and the daemon's log has each.
- Any other error is a `Reject` with `WORKTREE_FAILED` at once. The daemon's log has the reason of each
  attempt that it could not place.
- Nothing else in the daemon writes to the mirror. The head of a branch after a run (§3.7) is read from the
  remote, and a judged head has a repository of its own.

A kind that judges a head somebody else wrote gets no worktree (**judgment**,
F5-J33). Its `Assign` sets `Worktree.judged_head`, names the commit in
`start_from_sha` and names no branch. The daemon makes `<root>/<job_id>/a<attempt>`
a plain directory, and the runtime starts in it. The directory holds:

- `head`: the commit, checked out detached in a repository of its own;
- `base.diff`: the diff of the commit against its merge base with the
  integration branch;
- `last-failure.txt`, which says why the last result or the last attempt was not
  valid. The daemon writes it at the placement of a relaunch, from
  `Worktree.last_failure` (§7.1, F5-J36). It writes it again, over that text,
  before the resume of a run whose result was not valid (§7.4). A first attempt
  has no such file until then;
- `previous-verdict.txt`, for a `review` of a PR that has an earlier
  verdict: `Worktree.previous_verdict`. It holds the head that was judged, the
  verdict, and each finding with its id (**judgment**, F5-J44);
- `task.txt`, for a `review`: `Worktree.task_text`. It holds the title and
  the text of the row that owns the PR, between words of the core that say what
  they are (**judgment**, F5-J45). When there is more to know, five parts follow the text: the options that
  hold for the task, those of other tasks of the same work, its questions with no answer, the parts that other tasks have
  (**judgment**, F2-J142), and the surgeries for its fault ([flow 8 §7.1](flow-08-recovery.md#71-the-surgery-record-mwe)).
  Each has at most 30 KiB. When options or surgeries are longer than that together, each of
  them is cut, and none is left out. Without the file the reviewer cannot say that a
  change does the wrong thing well. The text is not always the operator's: a
  follow-up's comes from a worker's result, and a planned row's from the
  planner. So it is a file for the same reason as the others.

The prompt names each file that is there and holds no word of it (F5-J33).

**Whose words are whose** (**judgment**, F5-J66). In `previous-verdict.txt` and `task.txt`
each line of somebody else's text starts with `| `, and a line without that mark is the core's.
So no text can pass for a finding, an id or the end of the file. Every character that some reader
takes for the end of a line starts a new marked line. The other control characters are left out,
except the tab, because a file with a NUL byte is binary for the tools of the run. The core
renders both files from its state for each `Assign`. The daemon writes them outside `head`, so a
file of the head with the same name does not take their place. A process of the same OS user can
still change them ([flow 6 §3.4](flow-06-landing.md#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)).

**How long the texts are.** The findings have the limits of §5.6. The title and the text of a
task have at most 256,000 bytes together (**judgment**, F5-J65), and `core task add` refuses more
with both numbers. A follow-up comes from a result, which has at most RESULT_PAYLOAD_MAX (§3.2),
so its text needs no second refusal. The largest verdict beside the longest task is far below
MESSAGE_MAX (tested). A very long single line in one of the files may be unreadable for the Read
tool of the run (not tested).

**Where the commit comes from** [MWE] (**judgment**, F5-J39). Both the commit and
the base come from GitHub, into the run's own repository. Nothing comes from the
mirror: no object, no ref and no config. The daemon runs one fetch there, with the
attempt's credential helper and the git config of F5-J33:

`git fetch --quiet --no-tags --no-write-fetch-head --no-auto-maintenance <url> <head_sha>
+refs/heads/<base_branch>:refs/judged/base`

The daemon refuses an `Assign` whose judged commit is not a whole id of 40 hex digits,
because git reads a shorter one as the name of a ref. `<url>` comes from the daemon's
config. The repository has no remote configured, so
no config can point the fetch elsewhere. The merge base, the checkout and the diff
follow from the commit and `refs/judged/base`. A deleted branch does not stop a
placement: GitHub gave the head of a merged PR by its id after its branch was deleted
(verified 2026-12-23, pull request 20 of factory-core). GitHub also gave a head that a
force-push had replaced and that no ref held (verified the same day, pull request 15335
of cli/cli). Its documentation promises neither. If it does not give a commit, the
placement is rejected as below, and a new head gets its own review.
The placement does not take the mirror's lock, so it holds up no worker, and no worker
holds it up.

**What ends such a placement** [MWE]. Each of these is a `Reject` with
`WORKTREE_FAILED`. The daemon removes the directory first, because the core never
learns its path.

- GitHub does not have the commit, or it has no common commit with the integration
  branch.
- The commit has more than one merge base with the integration branch (**judgment**,
  F5-J48). The text says what to do: merge the integration branch into the head, which
  makes the base unique (verified by a test).
- The diff is empty: "the head changes nothing against <base_branch>"
  (**judgment**, F5-J40). A review of nothing would pass.
- A file of the commit or the diff was not written whole, for example because the disk
  was full. Git exits 0 for a file that a checkout cuts short, and for a diff that
  `--output=<file>` cuts short (both verified 2026-12-23 with git 2.47.3). So the daemon
  compares the checkout with git's index, and makes `base.diff` the standard output of
  git, whose writes git checks. The comparison is of the content: a file that something
  only touched is accepted.
- The placement takes longer than the daemon's setting `judged_placement_s` (300 s), from
  the first git command to the diff (**judgment**, F5-J41). The daemon kills its git processes and
  the text names the limit. The setting is at most 500 s, 100 s under
  START_DEADLINE (10 min), so the daemon's own reason arrives first. The size of the diff has no limit.

A `Kill` does not stop a placement. It waits for the end of it (§3.8).

**When the daemon dies during a placement**, its git processes run on, and a fetch from a
remote that never answers has no limit of its own. So they carry the attempt's `FC_ATTEMPT`
(§7.6), as the runtime's processes do (**judgment**, F5-J51). The next daemon kills them when
the core has told it to kill the attempt.

**An older daemon** is kept out by its `protocol_minor` (**judgment**, F5-J44). The core
places a judged head only on a host whose daemon registered with the minor that the
job needs, or a later one:

| minor | the daemon |
|---|---|
| 0 | takes the head, the base and the diff from the mirror, which a worker can write |
| 1 | fetches them from GitHub (F5-J39) |
| 2 | also writes `previous-verdict.txt` and `task.txt`. Minor 1 ignores the two fields, and its run cannot answer (§5.6) |
| 3 | also places the head of a branch to read, with files (F5-J111, below) |
| 4 | also writes files beside a worktree (F5-J122, below). Minor 3 rejects them, and an older one ignores them |

The core asks for minor 2 for a judged head, 3 for a drafter and a judge, and 4 for a fixer and the investigator of a red
pull request. A job with no such
host waits with the binding `runtime` and raises `unfittable`, which names the minor. `core status` shows both, and the review of the PR as
the waiting job. In the other direction nothing waits: a daemon of minor 2 under an older core
gets two empty fields and writes no file.

The minor is read at the placement, and again at each `Register`. An `assigned` review whose host
registers with a daemon below the minor ends as `core-restart`, uncounted, and waits for another
daemon (**judgment**, F5-J67). That end is no missed start (§7.5): it adds nothing to a row of them,
does not end the row and clears no alert on the host. While every daemon is below the minor, the
review has no attempt. Without this rule its `Assign` would go out again, with a prompt that names
files which nobody writes. A run that an older core started can still deliver its result to this one. If
the PR had a `block`, that result is refused once, and the next attempt has the files.

Flow 6 §8 removes the directory once the job has finished
([flow 6 §8](flow-06-landing.md#8-cleanup), F6-J31).

**A job that judges no head** reads the head of the integration branch, or of the row's branch
[MWE] (**judgment**, F5-J111). The drafter and the judge of a decision, the investigator of
deaths and a `research` row are such jobs, and nobody has a commit id for them. The drafter
([flow 2 §4](flow-02-decisions.md#4-drafting)), the judge ([flow 2 §5](flow-02-decisions.md#the-judging-pass)),
the investigator (§5.3) and `research` (§5.7) are built. The `Assign` names the branch in `Worktree.read_branch`, and leaves `branch`,
`start_from_sha`, `previous_verdict` and `task_text` empty. The directory is made as for a judged head,
with these differences:

- `head` holds the head of the branch on the remote at the fetch, without its history
  (`--depth=1`). `Started.base_sha` says which commit that was. `Started.branch` is empty.
- There is no `base.diff`.
- `Worktree.files` is a list of names and texts. The daemon writes each beside `head`, in the order of the list,
  also when a text is empty, so the prompt can name every file of the list. A directory has no order:
  what the order means to the run is for the prompt to say.
- A branch that the remote does not have is a `Reject` with `WORKTREE_FAILED` and git's words, which
  name it. The daemon reads no other branch in its place, because the prompt names the one that
  the core asked for.

All else holds as above: no remote, no push URL and no credential helper in the repository, nothing of the
mirror, no settings or instructions of the checkout, no MCP server, `last-failure.txt`, the time limit, and
the cleanup. The job's id names the directory, and the daemon refuses another `task_id`: a
placement deletes what is in its directory, and that of a task can hold the uncommitted work of a run.

**What the files may be** (**judgment**, F5-J112). Names and texts come from the core and can hold the words of
a run. A name is letters, digits, `-` and `_`, starts with a letter or a digit, and ends with `.txt`,
in at most 100 bytes. So it is one path segment, and never `head`, `CLAUDE.md` or a settings file. A
name is used once, and `last-failure.txt` is the daemon's own. There are at most 16 files, and their
names and texts have at most 4 MiB together, a quarter of MESSAGE_MAX (§3.2). The daemon refuses the
`Assign` otherwise, with `OTHER`, and the text gives the number of the file and not its name. The
rule is one function in `fc-proto`, so that a test in the core can hold its files to it.
It holds for the files beside a worktree too. Today only the daemon checks an `Assign`, and the core
keeps each text small enough: the largest set of a fixer is just below the limit (tested).

The core offers such a job only to a daemon of `protocol_minor` 3 or later. An older one sees an
`Assign` that names no branch, and rejects it.

**The files beside a worktree** [MWE] (**judgment**, F5-J122). A fixer works in a worktree, and
its prompt names texts that others chose. An `Assign` carries them as `Worktree.files` too, under the
rule of F5-J112. The daemon writes them in the directory `<root>/<task_id>/a<attempt>-files`, next to
the worktree `a<attempt>`, before the run starts. The prompt names them from the worktree, as
`../a<attempt>-files/<name>`. They are not in the worktree, so no commit can hold one, and the keep
rules of cleanup do not take them for work. If a file cannot be written, the daemon removes the
worktree and answers with a `Reject` with `WORKTREE_FAILED`. No run was in it, so the keep rules
are not asked. The directory goes when the worktree is removed, and also when cleanup finds the
worktree gone already. The worktree itself can take the branch from the owner's on the same host
(F5-J110, above).

| file | holds | when |
|---|---|---|
| `findings.txt` | the review that blocks the head, as in `previous-verdict.txt` | the reason is `block` |
| `queue-removal.txt` | GitHub's word for the removal | the reason is `queue-removal` and GitHub gave one |
| `queue-checks.txt` | the name and the run id of each check that did not pass on the commit of the queue | the reason is `queue-removal` and GitHub named one |
| `checks.txt` | the name and the run id of each required check that fails on the head when the run starts | a check failed, whatever the reason |
| `task.txt` | the title and the text of the row in `fix_of`, and the same five parts as for a `review` | always |
| `task-brief.txt` | the brief of that row | always |
| `own-brief.txt` | the brief of the fix row, with its `last_failure` | an attempt before this one left one |

A brief is cut to 384 KiB in its file, so that all files stay under the limit of F5-J112. Jobs keep it to
256,000 bytes, but the `brief_final` of a result can take it past that (F5-J92). So `next_step`,
`finished` and `last_failure` stand first in the file, and a cut takes the end of the rest.

Each line of somebody else's text has the mark of F5-J66.

### 3.11 The daemon-local MCP server

A per-attempt stdio MCP server, `factory-mcp --job <id> --attempt <n>`, talks to
the daemon over its local socket and offers `brief_update` (every runtime) and
`submit_result` (runtimes without native schema output). The daemon validates
locally against the schemas from `Assign` and returns the errors to the agent at
once; the core validates again on receipt, and its verdict is authoritative
(confirmed: a daemon-local MCP for `brief_update` and `submit_result`, G17;
local validation **judgment**, F5-J17). While the stream is down, a valid
`brief_update` is spooled and the tool answers `accepted, pending`, so the agent
is never blocked by a core restart (**judgment**, F5-J17).

As built (2026-12-20; **judgment**, J112): the server is a mode of the daemon
binary, `factory-daemon mcp --socket <state>/mcp.sock --job <id> --attempt <n>`,
like the git credential helper, so a host installs one binary. The attempt's
`mcp.json` names it as the stdio server `factory`, so the tool is
`mcp__factory__brief_update`. The daemon's local check is the call's shape
(a non-empty `ops` list of `{op, field, value}` with `op` one of `set`,
`append`, `replace`) and that the attempt runs on this host; the field and
value checks of §6 stay in the core, whose `BriefUpdateReply` the call waits
for up to 10 s and returns (`accepted`, with any directives, or `refused:`
and the errors). With no reply by then the call answers `accepted, pending`.
An update whose message would be over DAEMON_MSG_MAX is answered `refused:`
with the bytes of that message and the limit, and is not spooled
(**judgment**, F5-J53; §3.2). So is an op whose value has more than 64 levels. A
request that cannot be read at all is answered with an error and its `id`:
without a reply the run would wait until its wall clock (**judgment**, F5-J90).
`submit_result` is not built: `claude -p`, the only runtime, returns its
result as `structured_output`.

## 4. Runtime adapters

An adapter turns `Assign` into a process and the process's output into the
normalised `RuntimeEvent`, `Result` and `Death` messages. Policy stays in the
core: the adapter only reports the stream and maps the tier to a model from the
user's config (confirmed 2026-12-13; [D-rt](../decisions/D-rt-agent-runtime.md)).

### 4.1 `claude -p` [S]

Flags (verified, round 10 research, Claude Code docs: headless, cli-reference;
corrected by the setup checks of 2026-12-20, `STATUS.md` "`claude -p` setup
checks" and "findings checked"; the profile values are **judgment**, F5-J18):

```sh
"$CLAUDE_BIN" -p \
  --input-format stream-json \          # prompt and directives on stdin (§8.2)
  --output-format stream-json --verbose \
  --model "$MODEL" \                    # from the user's tier map
  --json-schema "$RESULT_SCHEMA_JSON" \ # typed result in structured_output
  --max-turns "$TURN_CEILING" \         # 150, the hard ceiling (§8)
  --setting-sources project,local \     # no user hooks, plugins or skills
  --settings '{"claudeMdExcludes":[…],"env":{"CLAUDE_CODE_DISABLE_AUTO_MEMORY":"1"}}' \
                                        # no instruction files above the worktree, no auto-memory
  --mcp-config "$ATTEMPT_DIR/mcp.json" --strict-mcp-config \
  --permission-mode dontAsk \           # anything not pre-approved is denied
  --tools "$PROFILE_TOOLS" \            # the built-in tools that exist at all
  --allowedTools "$PROFILE_ALLOW" \     # pre-approval only
  --disallowedTools "$PROFILE_DENY"     # deny patterns, MCP tools included
# cwd = the attempt's worktree; the process runs below `factory-daemon exec`, in a
# process group whose id is the pid of that `exec` (§7.6)
```

- **The binary.** `$CLAUDE_BIN` is the resolved path of the `claude` binary,
  not a version-manager shim such as mise's (verified, setup checks
  2026-12-20). The daemon resolves it once at start, so the version it reports
  at register (F5-J7) is the version that runs (**judgment**, F5-J18).
- **Settings.** Without `--setting-sources`, the user's hooks, plugins and
  skills load into a `-p` run (verified, fixtures and docs, 2026-12-20).
  `--setting-sources project,local` leaves them out and keeps the
  subscription login. `--bare` would leave them out too, but it refuses the
  subscription login and needs an API key (verified, docs, 2026-12-20). The
  target repo's own project settings still apply.
- **Instruction files above the worktree.** `claude` loads `CLAUDE.md`,
  `CLAUDE.local.md`, `.claude/CLAUDE.md`, `.claude/rules/` and `AGENTS.md`
  from the working directory and every directory above it but the root, and
  `--setting-sources` does not stop that (verified: Claude Code docs,
  "How CLAUDE.md files load", 2026-12-20; the live run of 2026-12-20, where
  the probe under `$HOME` asked to approve the external imports of
  `~/.claude/CLAUDE.md`, a dialog the docs show only for a project-level
  file). The daemon passes `--settings` with `claudeMdExcludes`, the
  documented setting that skips files by absolute glob, naming those files in
  each ancestor of the worktree; the usage probe's `settings.json` does the
  same for its folder. The repo's own files, in the worktree, still load
  (**judgment**, J110). `--bare` and `--safe-mode` were rejected: the first
  refuses the subscription login, the second drops the repo's own
  `CLAUDE.md` too.
- **Reads outside the directory.** A run that only reads (`judged_head` or `read_branch`) also gets
  `permissions.blockReadsOutsideWorkingDirectories: true` in `--settings` (**judgment**, F5-J131).
- **Auto-memory.** The notes that `claude` keeps for the user per repository
  (`MEMORY.md`) are off in every run and in the usage probe. The switch is
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` in the `env` block of `--settings`
  (verified: Claude Code docs, "Environment variables" and "Settings
  reference, `autoMemoryEnabled`", 2026-12-23; **judgment**, F5-J75). With
  auto-memory off, `claude` neither reads nor writes the notes. Verified on
  2.1.355 with two real runs that judge a head, 2026-12-23. A memory was
  planted for the project of each run. With the switch, the transcript holds
  no memory file. Without it, it holds the planted one.
- **The email address of the login** is in the context of every run and of
  the probe, and `claude` documents no switch for it (docs, 2026-12-23). The
  factory accepts that for now (**judgment**, F5-J76).
- **What else the user's machine could add.** A run is a worker or a review
  here.

  | source | in a run | in the probe | why |
  |---|---|---|---|
  | user instructions and rules (`~/.claude/CLAUDE.md`, `~/.claude/rules/`) | no | no | `--setting-sources` without `user`, and `claudeMdExcludes` |
  | user hooks, output style, plugins and skills | no | no | `--setting-sources` without `user` |
  | plugins and skills of the claude.ai account | no | no | they load only in a session that reads the user's settings (docs, "Sign-in requirements for terminal sync" and "Where synced skills load") |
  | MCP servers of the user and of the claude.ai account | no | no, since F5-J75 | `--strict-mcp-config` |
  | git status: branch, git user name, changed files, last commits | a worker: yes. A review: no, unless its folder is inside some repository | no, as the probe trusts only a folder outside a repository | it describes the worktree |

  The rows were checked against the transcripts of the live trial and of the
  runs above (2.1.355, 2026-12-23).
- **Stdin.** Each message the daemon writes is one stream-json line,
  `{"type":"user","message":{"role":"user","content":"…"},"parent_tool_use_id":null}`
  (verified, docs, 2026-12-20: the SDK user message carries
  `parent_tool_use_id`). The first line is the rendered prompt; later lines
  are directives (§8.2). **The daemon closes stdin once the wanted `result`
  event arrives.** With stdin open the process never exits after `result`,
  and a line written after it starts a new turn (verified, fixtures `fx3`,
  `fx3b`, and docs, 2026-12-20).
  When the close cuts a directive in half, `claude` exits 1 after its valid `result`
  (verified, 2.1.355 against a mock API, 2026-12-22). The daemon judges the `result`,
  not the exit code, so the attempt still ends as a `Result`. The same holds for a run
  that the daemon ends after its `result`, because it had a directive (§8.2).

- **`--max-budget-usd` is not set.** Its cost is a client estimate and the
  subscription is not billed per dollar; the core budgets on turns and tokens
  (§8) (**judgment**, F5-J18).
- **How the flags restrict tools** (verified, docs, 2026-12-20). `--tools`
  sets which built-in tools exist in the run (`""` disables all of them).
  `--allowedTools` only pre-approves tools and patterns; it removes nothing.
  Under `dontAsk`, a call that is not pre-approved is denied. MCP tools are
  not in the `--tools` set: an MCP tool a kind must not use is denied by a
  `--disallowedTools` pattern (`mcp__<server>__<tool>`, or `mcp__<server>`
  for a whole server). A blanket `mcp__*` would also deny
  `mcp__factory__brief_update`, because a deny rule takes precedence over an
  allow rule (**judgment**, F5-J18: re-checked with the tool set). Re-checked
  against the docs on 2026-12-20 (verified, permissions page): rules are
  evaluated deny, then ask, then allow, and "an allow rule can't carve an
  exception out of a deny rule"; `dontAsk` denies every call that would
  otherwise prompt, and an MCP tool prompts unless pre-approved. So the
  worker profile allows `mcp__factory__brief_update` and needs no `mcp__`
  deny pattern: with `--strict-mcp-config` and `dontAsk`, any other MCP tool,
  a claude.ai connector (`mcp__claude_ai_<server>__<tool>`) included, is
  denied (**judgment**, J113). Read-only `Bash`
  commands (`ls`, `cat`, `echo` and the like) run without approval even under
  `dontAsk` (documented). The 2026-12-20 fixtures do not settle the tool set,
  because they ran inside a Claude Code session and their flags were not
  recorded; the skeleton re-checks it from a clean shell.
- **Tool profiles, per kind, in code** (**judgment**, F5-J18, revised
  2026-12-20). `worker`/`fixer`, and the `investigator` of a red pull request: `--tools "Read Edit Write Glob Grep Bash"`;
  pre-approved: those tools and `mcp__factory__brief_update`; denied:
  `WebFetch WebSearch` and the `Bash` patterns `git push --force*`, `gh *`,
  `curl *`. `exit-check`: `--tools "Read Glob Grep
  Bash"`, pre-approved `Bash` patterns for the repo's test and inspection
  commands, and `brief_update`. `decision-drafter`, `judge` and the `investigator` of deaths:
  `--tools "Read Glob Grep"`, with nothing
  pre-approved, as for `review`. `research`: the same, and so no web (**judgment**, F5-J150). The code names every kind, so a new one has no tools until somebody
  chooses them (**judgment**, F5-J130). A kind that judges a head somebody else wrote
  runs no shell (F5-J33); `review` is built that way, and `exit-check` will be. The `investigator` of a
  red pull request judges why the rounds failed, and writes the branch as a fixer does (**judgment**, F5-J155). **Consequence of the read-only `Bash`
  auto-approval:** a profile cannot forbid `cat` or `ls` by leaving them out
  of the allow list, so no profile is a read boundary. A job can read
  whatever the daemon's user can read; the boundary is the host account and
  the absence of secrets in the worktree and the agent's environment (F5-J11).
  A kind that must run no shell at all leaves `Bash` out of `--tools`. There
  is no `gh` in any profile: the core is the only GitHub client (flow 6). A
  fixer therefore has the names and the run ids of the failed checks, and no log of them.
  The log is text of others, so it comes as a file beside the worktree (§3.10) and never
  in the prompt. The core does not fetch it yet.
- **The typed result comes from the stream's final `result` event,
  `structured_output`** (verified, round 10). With `--json-schema`, `claude -p`
  retries schema mismatches inside the run on its own (confirmed, G7).
  **A `result` without `structured_output` is no valid result, whatever its
  `subtype`, `is_error` or exit code** (verified 2026-12-20: after failed
  schema attempts the fixture `fx2` ended `subtype: success`, `is_error:
  false`, exit 0, with no `structured_output`; the docs name the subtype
  `error_max_structured_output_retries`). Both shapes go to §7.4.
  As in [§1.13](../05-glossary.md#113-dispatch), the result channel of
  `claude -p` is `structured_output` (round 10, G7), and `submit_result` is left
  out of its MCP config so that there is one result source per run.
  `brief_update` is the shared surface (**judgment**, F5-J17).
- **Usage windows.** The adapter parses each `rate_limit_event` into a
  `UsageSample` with source `JOB_STREAM`, and into a `LimitError` when a
  window's `status` is not `allowed` (§1.6; **judgment**, J102).
- **Turns and tokens** come from the stream: each assistant message is a
  `Turn` with its usage; the `result` event's `num_turns` and `usage` are the
  totals, and `total_cost_usd` is recorded as an estimate only (verified, round
  10). One message's `usage` repeats on every stream event of its
  `message.id`, so the adapter counts each id once, and an event's
  `output_tokens` is an early snapshot; the input and cache fields are exact,
  so context tokens (F5-J26) come from the stream, and output totals come from
  `result` (verified, fixtures, 2026-12-20). The adapter normalises; the core
  counts (§8).
- **SIGTERM** exits 143 (verified, round 10); the daemon maps a kill it ordered
  to the `reason` it was given, never to the exit code.
- **The CLI version.** Work hosts run Claude Code **2.1.348 or newer**
  (confirmed 2026-12-20, "pin 2.1.348 or newer"; verified the same day: the
  work host runs 2.1.353). The daemon reports `claude-cli` unavailable when
  `claude --version` is older (**judgment**, J103; F5-J7).
- **Usage-limit detection** (G33): the exit code of a usage stop is
  undocumented, and there is no headless usage API (verified absent, round 10).
  The 12-12 shape was an HTTP 429 with "You've hit your weekly limit · resets
  Dec 15, 5pm" (verified, validation §A.1). **The limit shape is the
  documented `system/api_retry` stream event with `usage_limit {resets_at,
  rate_limit_type?}`**, which a run emits while it waits on a limit, from
  v2.1.348 with `CLAUDE_CODE_RETRY_WATCHDOG` set (verified, docs, 2026-12-20).
  The adapter sets that variable and parses the event into a `LimitError`
  with the window from `rate_limit_type` and the reset time from
  `resets_at`. A `rate_limit_event` window that is not `allowed` is a
  `LimitError` too (J102). Any other shape is not a limit, and §7.2 applies.
  The skeleton's deliberate limit hit confirms the documented shape and stores
  it as a fixture (confirmed, round 11; G33 closed as a skeleton measure; the
  shape chosen 2026-12-20 with the pin; the procedure is in
  [04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification),
  **judgment**, J90).
- **A run that waits on a limit is killed** (**judgment**, J103). On the
  first `LimitError` of an attempt the core records `usage.limit_hit` (the
  pool enters `stop` until the reset time) and appends `attempt.kill_ordered
  {reason: usage-limit}`; the death's cause is `usage`, not counted, and the
  next attempt waits for the reset (§7.1). A run left waiting would hold its
  reservation and slot for up to a weekly window, and each `api_retry` event
  would also keep the idle clock of §7.5 from firing. A `LimitError` that
  names no reset time is recorded too and kills the run the same way
  (**judgment**, J126). The core attests the death of that kill itself: the
  cause is `usage`, not counted, and `usage.limit_hit` puts the pool in
  `stop` for LIMIT_RESET_DEFAULT (1 h) from the death, which is also how long
  the next attempt waits (**judgment**, J132). Parsing a runtime's protocol message at
  the boundary into a typed `LimitError` is not string-scanning a rule input
  (confirmed 2026-12-13, Q2, which forbids scanning free-text fields); a shape
  outside the fixtures parses to nothing (**judgment**, F5-J19).

### 4.2 OpenCode [v1]

(Confirmed: OpenCode headless, driven by the desktop daemon against the local
llama-server, round 6; driven through its server API — session prompt, wait,
message read, interrupt — with a typed result through an MCP `submit_result`,
round 10. Not in the skeleton or the MWE: the local runtime is not needed for
them; the draft's G18 note, consistent with build order.)

- The daemon starts `opencode serve` bound to localhost if it is not running,
  never llama-server (confirmed, round 6 / G18).
- Per attempt: create a session in the worktree, send the rendered prompt,
  wait for the session to go idle, read its messages, `abort` for `Interrupt`.
  The exact endpoint paths are pinned in the adapter's fixture tests against
  the OpenCode version in use (**judgment**, F5-J20).
- MCP: the attempt's `factory-mcp` is a local MCP server in the OpenCode
  config, with `brief_update` and `submit_result`. `submit_result` returns the
  validation errors to the agent, which resubmits (confirmed, G7). The first
  valid `submit_result` is the result; a later call is refused by the tool
  (**judgment**, F5-J20).
- **Steps cap:** the agent's step limit in the OpenCode agent config is set to
  TURN_CEILING. Turns come from the session's assistant messages when the
  server reports them uniformly; otherwise the job is budgeted on tokens only
  ([§1.11](../05-glossary.md#111-turn_budget) fallback) (confirmed fallback,
  2026-12-13; the mapping **judgment**, F5-J20).
- Permissions: edit allowed in the worktree; web fetch denied; the same Bash
  denials as §4.1 (**judgment**, F5-J20).
- Qwen's tool-call parsing failures in llama.cpp can lose or garble a
  `submit_result` (verified, round 10), so a run with no valid result is a
  failed run (J51) and follows §7.4.
- **Runtime drop** (confirmed, round 6b / G18): a failed `/health` probe or an
  OpenCode session error during a job → the daemon commits the worktree, pushes
  it to the job's PR branch, and reports `Death{RUNTIME_DROPPED, wip_push}`.
  The core records the sha in the brief's `State`. The death does not count; the
  task relaunches fresh on the next runner of the same tier.

## 5. Typed results

A typed result is the only way a job changes state, and it only **proposes**:
the core applies it after its own checks or refuses it
([§1.1](../05-glossary.md#11-taskstate), [§1.13](../05-glossary.md#113-dispatch);
confirmed 2026-12-13). No partial result is applied (J51). The schemas below are
sketches (**judgment**, F5-J9); they are versioned, and the version is part of
`Assign`.

### 5.1 Shared envelope

```json
{
  "$id": "factory/result/envelope/1",
  "type": "object",
  "required": ["schema", "kind", "payload", "brief_final"],
  "properties": {
    "schema":  {"const": "<kind>/<version>"},
    "kind":    {"enum": ["worker", "fixer", "investigator", "exit-check", "judge",
                         "decision-drafter", "planner", "quality-review",
                         "ingest", "research", "review"]},
    "payload": {"$ref": "<per-kind schema>"},
    "brief_final": {
      "type": "object",
      "required": ["finished", "done", "verified", "decisions", "dead_ends", "next_step"],
      "properties": {
        "finished":  {"type": "string", "maxLength": 400},
        "done":      {"type": "array", "items": {"type": "string"}},
        "verified":  {"type": "array", "items": {"$ref": "#/$defs/claim_with_command"}},
        "assumed":   {"type": "array", "items": {"$ref": "#/$defs/claim_with_command"}},
        "decisions": {"type": "array", "items": {"$ref": "#/$defs/decision"}},
        "dead_ends": {"type": "array", "items": {"$ref": "#/$defs/dead_end"}},
                "open_questions": {"type": "array", "items": {"type": "string"}},
        "next_step": {"type": "string"}
      }
    },
    "questions": {"type": "array", "maxItems": 5, "items": {
      "required": ["key", "question", "context"],
      "properties": {
        "key": {"type": "string"}, "question": {"type": "string"},
        "context": {"type": "string"},
        "options_seen": {"type": "array", "items": {"type": "string"}},
        "held_until": {"type": "string", "description": "a task id"}}}}
  },
  "$defs": {
    "claim_with_command": {"required": ["claim", "command"]},
    "decision": {"required": ["chose", "rejected", "why"]},
    "dead_end": {"required": ["tried", "evidence"]}
  }
}
```

The envelope carries no job id, attempt or sha: the daemon adds those, and the
branch sha comes from its attestation (§3.7), never from the payload's word
alone. `brief_final` maps onto the brief's fields
([§1.15](../05-glossary.md#115-brief)) and is merged into the core-store brief
as the last update (§6).

**`questions[]`** [MWE] raises decisions
([flow 2 §3](flow-02-decisions.md#3-raising-a-question); **judgment**, F2-J2). It
differs from `brief_final.open_questions`, which is display text that no rule
reads. Built for the kind `worker`: only its schema has the field, and a result of another kind with a
question is refused (F2-J141). So is a `questions` inside `payload`, and a `held_until` that names no task
(F2-J144).

### 5.2 `worker` and `fixer` payload

```json
{
  "required": ["outcome"],
  "properties": {
    "outcome": {"enum": ["finish", "checkpoint", "hold", "finish-needs-decision"]},
    "branch":  {"type": ["object", "null"],
                "required": ["name", "head_sha"],
                "properties": {"name": {"type": "string"}, "head_sha": {"type": "string"}}},
    "pr":      {"type": ["object", "null"],
                "properties": {"title": {"type": "string"}, "body_md": {"type": "string"}}},
    "follow_ups": {"type": "array", "maxItems": 20, "items": {
       "required": ["name", "text", "footprint", "required_tags"],
       "properties": {
         "name": {"type": "string"}, "text": {"type": "string"},
         "footprint": {"required": ["files", "area"], "properties": {
           "files": {"type": "array", "items": {"type": "string",
             "description": "paths from the root of the repo, as git writes them"}}}},
         "required_tags": {"type": "array"},
         "deps": {"type": "array", "items": {"type": "string"}},
         "needs": {"type": "array", "items": {"type": "string"},
                   "description": "[MWE] decision ids or keys of questions[]"}}}},
    "hold": {"type": "object", "oneOf": [
       {"properties": {"reason": {"const": "not-reproducible"},
                       "check": {"required": ["kind", "name"],
                                 "properties": {"kind": {"enum": ["ci_job", "test"]}}}}},
       {"properties": {"reason": {"const": "duplicate"},
                       "of_task": {"type": "string"}}}]},
    "needs_decision": {"type": "string",
                       "description": "a decision id, or a key of questions[] [MWE]"}
  },
  "allOf": [
    {"if": {"properties": {"outcome": {"const": "hold"}}}, "then": {"required": ["hold"]}},
    {"if": {"properties": {"outcome": {"const": "finish-needs-decision"}}},
     "then": {"required": ["needs_decision"]}}
  ]
}
```

The payload of a `fixer` (schema `fixer/1`) has fewer fields (**judgment**, F5-J120). `branch` and
`follow_ups` are the ones of a worker, but the follow-ups have no `needs`, because a fixer cannot ask:

```json
{
  "required": ["outcome", "branch"],
  "properties": {
    "outcome":    {"enum": ["finish", "checkpoint"]},
    "branch":     {"required": ["name", "head_sha"]},
    "follow_ups": {"type": "array", "maxItems": 20}
  }
}
```

How the core applies each `outcome` (rules are flow 1's; this flow adds only the
typed field):

| outcome | core applies | label |
|---|---|---|
| `finish` | if `branch` is set and the attested remote head equals `branch.head_sha`: open or update the PR (flow 6); `task.pr_linked` adds it to `prs`; the task stays `running` (`waiting-on-pr`) and closes `done` by the computed path when its PRs merge. With no branch: `done` if the brief validates, the row has no PR and no PR intent, and its branch holds no work that is not merged. A row with an open PR stays `running`. Both by the rules below the table | confirmed (flow 1 transitions; core opens PRs, walking-skeleton points); the sha match **judgment** (F5-J13); the `finish` with no branch **judgment** (F5-J60, F5-J83) |
| `checkpoint` | a planned death: fresh relaunch from the brief, not counted ([§1.11](../05-glossary.md#111-turn_budget)). The typed `outcome: checkpoint` is the only checkpoint signal; there is no text marker | verified + confirmed (D-180); the typed field **judgment** (F5-J21) |
| `hold` | `running → blocked` with `not-reproducible` (the check recorded as a structured field) or `duplicate` (the original must exist) | confirmed (round 4) |
| `finish-needs-decision` | follow-up carrying the context with `needs` on the decision, and where the pushed work is; original `done` with `finished_by`. A name that stands for no decision, or for one that closed with no option, is refused as `unusable-decision` | confirmed (Q1, 2026-12-13); the refusal **judgment** (F2-J131) |
| `questions[]` | one decision per entry, and its id in place of the key. A result that asks more than the work of its task has left is refused as `question-cap`, which does not count when only the questions of other runs since the launch used them up (F2-J140) | **judgment** (F2-J2, F2-J132) |
| `follow_ups[]` | one row per entry, inheriting the parent's priority, goal and milestone, and its `needs` and `rulings[]`, with the rulings that the parent ran with added [MWE] ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)), and the undo of an option that the parent has ([flow 2 §7.2](flow-02-decisions.md#72-who-waits-for-whom)). If the parent's goal is no longer `open`, the row goes to the maintenance lane instead of being refused ([flow 11 §6.1](flow-11-generators-goals.md#61-states)). At most `MAX_FOLLOW_UPS` = 20 entries: a result with more is refused as a `schema` refusal and creates no row | confirmed (round 4) for the source; inheritance J10; `needs` and `rulings[]` **judgment** (F2-J16, F2-J17); the maintenance lane **judgment** (F11-J28); the cap **judgment** (J123) |
| fixer | `finish` and `checkpoint` only. The attested branch must be the one of the task in `fix_of`, at `branch.head_sha`, or the result is refused as `unattested-head`. The head must differ from `fix_of.head_sha`, the head the round started on (T-2072), or it is refused as `unmoved-head` (F5-J121). Both refusals count. The row stays `running`, and no PR is opened. The core records `pr.head_attested` for the PR; `done` of the fixer row waits for the next run on the integration branch to be green ([flow 6 §7](flow-06-landing.md#7-done-semantics)) | verified (T-2072, `ci-fix` trap); the event **judgment** (J93) |

**What a fixer is told** [MWE]. The prompt says what is wrong for each reason in `fix_of`, which files
hold the words of others (§3.10), what the run may change and how it ends. It holds the ids of the
blocking findings, the run ids of the failed checks, the PR, the branch and the head, and no word
that somebody else chose (F5-J33). An `unstick` reason is the driver's and stands in it. A conflict
is solved with a merge of the integration branch, because the push after a rebase needs force. The run
changes only what the repair needs, on that branch, weakens no test or check, and opens no PR. The
reason for a corrected test stands at the test, where the next review reads it. The branch can have
commits after the head of the round. When they repair all of it, the run finishes with the head as it
is. When there are none and it finds nothing to change, it writes what it tried with `brief_update` and finishes. That
result is refused and counts, so a round that nobody can repair reaches the driver
(**judgment**, F5-J125).

**A finding that the fixer disputes** [MWE] (**judgment**, F5-J123). The fixer has no field for it,
and `previous` stays the reviewer's (§5.6). The fixer shows in the head why the finding is wrong, with
a test or, when no test can show it, with a comment at the place, which states a fact about the code
and does not mention the review. The next review reads that head,
its diff, the task and the old findings, and sets `fixed` when the finding does not block any more, also
when it was wrong (F5-J46). It never sees the result or the brief of the fixer.

**The follow-ups of a fixer** take the priority and the goal of the row in `fix_of`, not the `P0`
of the repair (**judgment**, F5-J124).

The PR title and body are display text only; no rule reads them (confirmed, Q2).

**A `finish` that names no branch, on a row with an open PR or a PR intent** (**judgment**,
F5-J60). It never closes the row (flow 6 refusal 6). What it means for the PR
depends on the daemon's read of the branch after the run:

- **The read is the head that the attempt started from.** The attempt speaks for
  that head (§3.7), and the PR is where a `finish` that names that head would
  leave it. A green head is armed. A red one raises `pr-red`.
- **The read is another head, or there is none.** The branch holds a push that the
  result does not name, the attempt's own or another run's, or nobody knows
  where the branch is. The result is refused as `unattested-head` with the
  reason `result names no branch, the attempt started from <sha>, the daemon
  attested <branch> at <sha>`. The attempt dies `invalid-result`, which counts,
  and the row relaunches at once. The next attempt starts from the head that is
  on the branch by then. It can speak for that head, or push and name its own.
  At the relaunch cap the row is `blocked`, and its investigator reads the reason (§5.3).

So such a result never leaves a PR at a head that no attempt speaks for with
nobody told. Before this rule the daemon's read alone was taken as the attempt's
word, and a head that another run had pushed could land.

**The same `finish` on a row with no open PR** closes the row, and nobody looks at its
branch after that. A row has no open PR when it never had one, or when every PR of it has
merged. So the core first makes sure that nothing is left on the branch (**judgment**,
F5-J83). It does not take the word of the run for it: the run may not know that an earlier
attempt pushed.

1. **The daemon says that the branch is not there** (`absent`). The row closes at once.
   This is the finish of a task that needed no change. If somebody merged a PR of the row into another
   branch, GitHub can have deleted the branch with that merge, so such a result waits as in point 3
   (F6-J186).
2. **The daemon read a head that the attempt did not start from.** The result is refused as
   on a row with an open PR (F5-J60). Work was pushed moments ago, and GitHub may not show it
   to the core yet. One case closes the row instead: the core has a PR of the row on record as
   merged into the integration branch at exactly that head.
3. **Every other result waits.** The daemon read the head that the attempt started from, or
   its read failed, or it is an older daemon that does not say. The core records
   `branch.read_ordered` and reads the branch at GitHub with its own login, as an effect
   ([flow 6 §6.1](flow-06-landing.md#61-effects-that-keep-failing-s)). The answer comes back
   as `branch.read`, and it replaces what the daemon read.

What the core then does:

| on the branch | the core |
|---|---|
| nothing: no such branch, or no commit that the integration branch lacks, or a head that a PR of this repo into the integration branch merged (a squash leaves the commits off that branch) | applies the result. A row that had no PR closes `done`. One whose PRs all merged closes by the computed path ([flow 6 §7](flow-06-landing.md#7-done-semantics)) |
| work, and the head is the one that the attempt started from | applies the result and asks for a pull request at that head (`pr.open_requested`). The attempt had that head in its worktree and speaks for it (§3.7). The work of the earlier attempt gets its CI and its review like any other |
| work, at another head | refuses the result as `unattested-head`, with the reason `result names no branch, the attempt started from <sha>, GitHub has <branch> at <sha>`. The next attempt starts from that head |
| no work, but somebody merged a PR of the row into another branch, no later PR of the row is linked, and the integration branch has neither the merge commit nor the merged head (`lacks_merged`, F6-J186) | refuses the result as `unattested-head`, with the reason `result names no branch, and <integration branch> does not have what was merged into another branch: <pr> into <base>`. The third counted death brings the row to `relaunch-cap`, and its investigator reads the reason |
| nobody knows: GitHub refused the read until the core gave it up | refuses the result as `unattested-head`, with the reason `result names no branch, and GitHub does not say what is on <branch>: <GitHub's text>`. The next attempt can end in the same question. The third counted death brings the row to `relaunch-cap`. Its investigator reads the reason, and the alert of a task that stays there names it when nobody found out more. `core task unstick` and `core task drop` take the row |

**While the result waits**, the run is over and the attempt still counts as live. It keeps
its host slot and its reservation, and the row takes no `unstick` and no `drop`. No deadline,
kill or host loss ends it: the host may be lost, and the daemon or the core may restart. The
question stands in the state of the core and is asked again after each failure. After 15 min
of failures the alert `effect-failing` names the task and the result that waits. While GitHub
gives no answer at all, the result waits as long as that lasts. Results of other attempts do
not wait for it.

**Versions.** The daemon needs nothing new for this, so `protocol_minor` stays. An older
daemon never sets `absent`, so the core asks GitHub for each such result of it. An older core
ignores the field and closes the row as before.

No result that flow 1 or this section names is lost by this. A worker that needed no
change has no branch on the remote, or finds nothing left on it, and its row closes. A
worker that pushed is told by its prompt and by the schema to name the branch. One that
pushed and names none costs one counted attempt, and the next one decides.

**The follow-up of a `finish-needs-decision`** works on a branch of its own. Its text is the
text of the row before it, and says where the work so far is (**judgment**, F5-J83): `The work
of T-1 so far is on the branch task/T-1`, with the `git merge` that brings it in. The core says
`may be` when nobody read the branch, and nothing when the daemon found no branch. It does not
ask GitHub for this.

### 5.3 `investigator` payload [MWE]

```json
{
  "required": ["mode"],
  "properties": {
    "mode": {"enum": ["deaths", "red"]},
    "classification": {
      "description": "mode=deaths: one entry per counted death of the job",
      "type": "array", "items": {
        "required": ["attempt", "class", "evidence"],
        "properties": {
          "attempt": {"type": "integer"},
          "class": {"enum": ["infrastructure", "task"]},
          "infra_cause": {"enum": ["usage", "host-lost", "runtime-dropped", "network"]},
          "evidence": {"type": "string", "description": "which facts show the class"}}}},
    "verdict": {"enum": ["plan", "needs-redesign"], "description": "mode=red"},
    "root_cause": {"type": "string"},
    "plan": {"type": "object", "description": "mode=red, with the verdict plan", "properties": {
       "steps": {"type": "array", "items": {"type": "string"}}, "handoff": {"enum": ["fixer", "self"]}}},
    "redesign_question": {"type": "string", "description": "with the verdict needs-redesign"},
    "branch": {"description": "mode=red, always: the name and the head_sha of the PR's branch"}
  }
}
```

- `deaths` mode (confirmed, round 2): every death classified `infrastructure` is
  removed from the job's count and the row requeues with the backoff for its
  cause. Any `task` death raises a redesign decision. The row stays `blocked`,
  now with reason `redesign` and `needs` on that decision. Once the decision is in
  force, the core creates the follow-ups that its ruling names, and the original
  closes `done` with `finished_by` (confirmed 2026-12-20, J67;
  [flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)). The `infra_cause` is one of J78's attested causes; a runtime parse failure that
  J58 lets the investigator call infrastructure is classified `runtime-dropped`
  (**judgment**, J81). An entry without evidence is refused (**judgment**, F5-J9), and the
  evidence is a text (F5-J142).
- **The `deaths` mode is built** (**judgment**, F5-J140, F5-J142, F5-J143, F5-J145 to F5-J147, F5-J157), and so are the `red`
  mode and the redesign decision. How it goes, and what a person can do meanwhile:

  | state of the task at its cap | what the core does | what a person can do |
  |---|---|---|
  | its investigator waits for a launch or runs | nothing to the task: its brief, its backoff and its `current_job` stay. `core status` and `core queue` show the job as `investigator the deaths of T-1 in J-5`, with what holds it. There is no alert `relaunch-cap`. When no registered host fits the job, `unfittable` names it | wait, or `core task unstick <task> --surgery <S-n> --reason <text>`, which cancels the investigator with `superseded` and starts a new run. `core task drop` cancels it too. A `hard` STOP holds its launch |
  | its investigator waits, and the config names no runtime for `tiers.complex` | nothing launches it before the config changes. So the alert `relaunch-cap` says that at once, also while a STOP or a backoff holds it, and a red pull request of the task does not wait for the verdict | name a runtime there and start the core again, which launches the investigator, or `unstick` or `drop` |
  | verdict `infrastructure`: that is the class of every death | `deaths.excused` takes them from the count, the job is `active` again, and the task is `queued` with the backoff for the cause: that of `network` when one of the deaths has that cause, and else none. No reset time is known for a death of the cause `usage`, because the core counts no death that has one, and the gate `usage` holds the launch while a limit is on. The next run is the next attempt of the same job | nothing is needed. `core judgment show <V-n>` prints what was said of each death |
  | verdict `task`: that is the class of one death or more | no death leaves the count. In the same pass the core raises a redesign decision with the reason of the verdict, and the task is `blocked` with the reason `redesign` ([flow 2 §3](flow-02-decisions.md#3-raising-a-question), F5-J157). No alert `relaunch-cap` stands. When the runs of a fix row died, the decision is about the task that it repairs, and the fix row is dropped | answer the decision, or `drop` the task |
  | the investigator failed at a cap of its own | the task stays `blocked`, with the alert `subject-job-failed`, which names the task | the same |
  | the job had 2 investigators (`INVESTIGATORS_MAX`), and is at its cap again | no other one starts. The alert `relaunch-cap` says so at once, with the reason when the last result was refused | the same. The job of an `unstick` starts the count again |
  | every pull request of the task merged | the task is `done`, and its investigator is cancelled (F5-J147) | nothing is needed |
  | somebody closed its last pull request unmerged, and an earlier one merged | as at any cap: the task stays `blocked`, and its investigator decides between a new run, the question and the alert ([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J194) | as in the row of its verdict |
  | somebody merged its pull request into another branch, and the task did not run again since | no investigator starts, and one at work is cancelled. The alert `pr-merged-elsewhere` stands alone ([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J186) | `unstick` or `drop` |
  | a fix row repairs its pull request | no investigator starts, and one at work is cancelled: a verdict could start a second run on that branch. After that run the cap gets a new one | nothing is needed |

  While an investigator can still send the task back, its red pull request gets no fix round and no
  `pr-red`, as while the task waits for a launch.
- **What it reads.** It has the profile of a run that only reads: `Read Glob Grep`, no shell, the head of
  the integration branch. The prompt has the core's own words, numbers and ids. Beside the checkout
  are `deaths.txt` (each run of the job, with the facts that the core recorded of its end),
  `other-runs.txt` (the machines, and the runs of other jobs that ended within an hour of a death to
  judge), `earlier-verdicts.txt`, `task.txt` and `task-brief.txt`. Every text of a run, a daemon or a person
  stands there behind `| ` on each line, so that none can pass for the core's (as F2-J43).
- **The check.** `classification` has exactly one entry for each death that counts. A result that leaves
  one out, names one twice, names another attempt, has no evidence or an unknown cause is refused as
  `invalid-result`. That counts for the investigator, whose next attempt reads why. A result that nobody
  waits for any more is refused whatever it says, and its job ends `cancelled`. A drafter and a judge
  differ: their late result is refused only when it is bad (F2-J75).
- `red` mode (confirmed, G14): `needs-redesign` → a redesign decision at once
  (`blocked` with reason `redesign`); `plan` → the plan goes into the brief (built: in its judgment, named by `fix_of.plan`, F6-J190) and
  the next fixer round, or the investigator fixes it itself: it runs as a
  `fix_of` row with a write token on the PR's branch, and a `self` hand-off
  result carries `branch` and follows the fixer rules of §5.2 (**judgment**,
  J79). The 2-cycle backstop is flow 1's. Built:
  - **Each result carries `branch`** (**judgment**, F5-J156), also one that pushed nothing. The daemon reads the
    branch on the remote. The run vouches for that head, and the core records it as `pr.head_attested`, with the
    hand-off `self`, or when it is the head that the row began with. No round starts and nothing is armed on another
    one (P1, [flow 6 §4](flow-06-landing.md#4-lander-pre-check)): somebody else pushed it, or the run did and does not
    stand for it. The alert on the PR then names the judgment.
  - **The check.** A result is refused as `invalid-result` when a plan has no step, an empty one, more than 20
    (`PLAN_STEPS_MAX`) or one of more than 1,000 characters (`PLAN_STEP_MAX`), when all steps have more than 8,000 bytes,
    and when `needs-redesign` has no question. One that names another branch or head than the daemon read is refused as
    `unattested-head`, and `self` on the head that the row began with as `unmoved-head`. Each counts, and
    the next attempt reads why. A result of the other mode is refused.
  - **What it reads.** The page and the files of a fixer (§5.2), and `rounds.txt`: for each round and each
    investigator before it what was wrong, how its runs ended, its brief, the head that it left and what was wrong after
    that. Every file but `task.txt` ends at 512 KiB, and each part of an entry has a limit of its own, so the last round is
    always in it. The page says what comes after the run, and what holds for the parts of `task.txt` below the text of
    the task (F2-J142): a plan goes against no chosen option, and builds no part of another task.
  - **A fault outside the PR** has no verdict of its own. It is `needs-redesign`, and the question says where the
    fault is. The head stays as it is. The core neither reviews nor lands it while the decision waits. A person can
    still merge it on GitHub, which ends the task.
  - **What the rounds after it read.** The fixer of a plan gets `plan.txt` with the root cause and the steps, and follows it.
    The later rounds of that cycle get the same file as a report on what did not work. It ends at 10,000 bytes.
  - **Its own cap.** An investigator whose row reaches the relaunch cap gets no investigator of its deaths. The
    alerts `relaunch-cap` on its row and `pr-red` on the PR ask for a person at once: `core task unstick` on the row starts a
    new run, and `core task drop` ends the repairs of the PR.
  - A config that names no runtime for `tiers.complex` raises `unfittable` for the row, as for all work (F5-J153).
- **The verdict is a judgment** (**judgment**, F2-J7). The core stores it as a
  [judgment record](flow-02-decisions.md#14-judgment-record) of kind
  `investigation`, so the driver can see and flag it. In `deaths` mode the verdict
  is `task` or `infrastructure`. In `red` mode it is `plan`, with the hand-off, or `needs-redesign`. `evidence` then
  holds the steps, or the question.

### 5.4 `exit-check` payload [MWE] (flow 11)

```json
{
  "required": ["pass", "per_spec_id"],
  "properties": {
    "pass": {"type": "boolean"},
    "per_spec_id": {"type": "array", "items": {
      "required": ["spec_id", "met", "evidence"],
      "properties": {
        "spec_id": {"type": "string"}, "met": {"type": "boolean"},
        "evidence": {"type": "array", "minItems": 1, "items": {
          "required": ["kind", "ref"],
          "properties": {"kind": {"enum": ["file", "test", "commit", "ci_run"]},
                         "ref": {"type": "string"}}}}}}},
        "per_criterion": {"type": "array", "description": "as per_spec_id, with criterion_id"},
    "known_faults": {"type": "array", "maxItems": 20,
                     "description": "task shapes with evidence"},
    "failures": {"type": "array", "items": {"type": "string"}}
  }
}
```

The core refuses a pass that lacks evidence for any spec id or criterion of the
goal (confirmed for spec ids, G25; criteria **judgment**, F11-J17). It also
refuses a pass with an unmet item and a fail that names none. A refused result is
a death `invalid-result` (§7). What the check asks, and what may be a fault, is
[flow 11 §7](flow-11-generators-goals.md#7-exit-check).

### 5.5 `judge` payloads [MWE]

The modes are defined in
[flow 2 §1.4](flow-02-decisions.md#14-judgment-record). `decision-default` is built, with the
payload of [flow 2 §5](flow-02-decisions.md#the-judging-pass), and `duplicate` has that
of [flow 11 §4](flow-11-generators-goals.md#4-duplicates). `comparison` [v1] is
the one defined here:

`{pick: "A" | "B" | "none", scores: {correctness, scope, tests, brief}, reason}`
— the rubric and blind judging are judgments (J59); a double block (`none`) goes
straight to an investigator (confirmed, G19).

### 5.6 `review` payload [MWE]

(**judgment**, F6-J15, with the verdicts of
[08-quality-gates.md](../08-quality-gates.md#the-review-gate).)

`{verdict: "pass" | "notes" | "block", findings: [{file, line?, what, why, way_out,
blocking, repeats?}], previous: [{finding, fixed, why}], summary}`

- **`findings`** has at most REVIEW_FINDINGS_MAX (50) entries (**judgment**, F5-J43). The
  list goes into the log and into the `Assign` of the next review. The schema that the run gets
  says `maxItems: 50`, so the runtime can hold the run to it. The core's refusal is the
  backstop.
- **Every text has a limit** (**judgment**, F5-J50): REVIEW_NAME_MAX (500) characters for `file`
  and for `finding` in `previous`, and REVIEW_TEXT_MAX (2,000) for `what`, `why`, `way_out` and
  `summary`. The schema that the run gets says the same as `maxLength`. A character is a Unicode
  code point in both, which is how JSON Schema counts. `brief_final` has no limit here: the
  record of the review does not hold it.
- **`previous`** answers the last verdict of the PR, which the run reads in
  `previous-verdict.txt` (§3.10). `finding` is the id of a finding of that verdict, such as
  `V-1.1` ([flow 2 §1.4](flow-02-decisions.md#14-judgment-record)). Each *blocking* finding of
  it needs an entry. Two entries for one finding count as not fixed if either says so. The record
  keeps the answers ([flow 2 §1.4](flow-02-decisions.md#14-judgment-record)). The core
  ignores an entry for a finding that did not block, for an id that the verdict does not have,
  and every entry when the PR has no earlier verdict. The schema that the run gets says
  `maxItems: 50`, since no verdict has more findings. The core refuses no longer list, because
  what is over is ignored. The schema also requires `previous`, so that the runtime asks for a
  missing one within the run. The core reads a result without it as one with an empty list.
- **An id** in `finding` and in `repeats` has the form `V-<n>.<k>`, and the schema holds the run
  to it with a `pattern`. The core leaves out white space around an id and refuses no form.
- **The last verdict** is the one with the highest `V-<n>` among those on other heads of the same
  PR. A review that failed or was cancelled left none. The verdict on the same commit in another
  PR is not one, and it stays the last one when another row takes the PR over. The core reads it
  from its state for the `Assign` and again for the result, and it is the same one both times
  ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), F6-J25).
- **`fixed`** means "it does not block any more" (**judgment**, F5-J46). A finding that was
  wrong is `fixed: true`, with the reason in `why`. Otherwise a wrong finding could never end.
- **`repeats`** is the id of an old finding that this one brings back (**judgment**, F5-J46). A
  blocking finding that is not `fixed` must be repeated by a blocking finding of the new list.
  The next review reads only the newest verdict, so a finding that nobody repeats would be
  lost while it still blocks. A finding repeats one id, so two old findings that still block
  take two new ones. An id that the last verdict does not have is dropped, and the
  record says so: the finding in `evidence[]` then has `repeats_unknown` with that id in place
  of `repeats` ([flow 2 §1.4](flow-02-decisions.md#14-judgment-record)).

**A paid review is not thrown away for a slip that changes nothing.** The core refuses only what
leaves the verdict unclear, or is too large to store.

**What the core refuses.** The first line that applies gives the text. The texts are
stored, so they never change under one version of the rules (F5-J35, F5-J38):

| the result | the text |
|---|---|
| has more than 50 findings (built) | `51 findings, at most 50` |
| has a text over its limit (built) | `finding 3: why has 2001 characters, at most 2000` |
| is a `block` without a blocking finding (built) | `verdict block requires a blocking finding` |
| is a `pass` or `notes` with one (built) | `a blocking finding requires the verdict block` |
| has no entry for a blocking finding of the last verdict (built) | `previous names no answer to V-1.1` |
| has a blocking old finding that is not fixed and not repeated (built) | `V-1.1 is not fixed, and no blocking finding repeats it` |

In the second line, the texts are read in the order of the payload above, with `summary` last. The
first one over its limit is named: `finding 3: <field>` for the third finding, `previous 2: <field>`
for the second answer, or `summary`. The text itself is not repeated.

The fourth line and the last together give the rule that an open finding forces the verdict
`block`. The ids in the last two lines are the core's own, so no line above quotes the result.

**A quoted string** (**judgment**, F5-J46). Where the core puts a string of a `review` result into
a text or a field of its own, as in `repeats_unknown`, it first cuts the string to its first 80
characters and adds `...` if it cut. Then it escapes the control characters, quotes and
backslashes as Rust's `{:?}` does, without the outer quotes. The built texts
`schema "..", expected ".."` and `kind "..", expected ".."` escape in the same way and do not
cut. Those two stay as they are.

**The schema id stays `review/1`** (**judgment**, F5-J46). `repeats` is optional, so every result
that was valid stays readable. Logs can hold results of real reviews from before the answers were
checked, with no `previous`. Such a log folds, because the fold takes what the core
decided and does not judge the result again (tested). `maxItems` and `maxLength` say to the run what the core
refuses. `pattern` and the required `previous` ask the run for more than the core does. A later
change that makes an old result unreadable takes `review/2`.

A refused result is an `invalid-result` death (§7.1), and `last-failure.txt` gives the
next attempt the text. What the core does with the verdict is
[flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe).

### 5.7 `research` payload [MWE]

```json
{ "findings": "string (at most FINDINGS_MAX = 20,000 characters, never empty)" }
```

A `research` row finds something out and changes no code. Its run reads the head of the
integration branch (§3.10), with the read-only tools of §4.1, and ends with what it found, in
words. A row that serves an ingest item has a `verdict` too
([flow 11 §5.3](flow-11-generators-goals.md#53-the-unclear-path)). That part is not built.

- **What the core does with it.** The result closes the row `done`, and the findings go into the
  row's brief as `findings`. No `brief_update` writes that field. Each row that named the row in its
  `deps` gets the findings when it launches: a worker in its prompt, under the heading "Findings",
  and a `research` run in a file. Every line is quoted (§3.10, F5-J66). A row that waits for a `research`
  row only through another row does not get them (**judgment**, F2-J130).
- **What the core refuses** (**judgment**, F5-J151), each as `invalid-result`, which counts: findings
  that are missing, empty or too long, and a result that comes with a pushed head. That is one whose
  payload names a `branch`, or for which the daemon read a branch. Its `refusal` is `pushed-head`.
- **What the run is told.** The prompt holds the core's words alone, as for a drafter. The task, the
  question of the steer that it serves with its newest draft (`draft.txt`), the options that it follows, the findings that it
  waited for and the reason of an `unstick` are files beside the checkout (F2-J43).
- **It cannot reach the web** (**judgment**, F5-J150). The prompt asks it to name the page that would
  answer what the repo does not.
- **It needs a model for `tiers.frontier`** in the config. A config from before this kind names none. Such a row then waits
  with the binding `runtime`, and the alert `unfittable` says "`tiers.frontier` names no runtime"
  (**judgment**, F5-J153). The same holds for the work of any other tier.
- **Its directories** are named after its job, so they are cleaned up when the job finishes, as those of a job
  without a task ([flow 6 §8](flow-06-landing.md#8-cleanup), **judgment**, F5-J152). The token only reads
  (§3.9).
- **Who makes such a row.** An option of a decision can have one ([flow 2 §4](flow-02-decisions.md#4-drafting)), and
  `core decision steer` makes one ([flow 2 §8](flow-02-decisions.md#8-what-the-driver-can-do)).
  `core task add` refuses the kind, and a follow-up is always a `worker`.

## 6. The brief API

Briefs live in the core store; workers write them through a core API/tool; git
holds only code (confirmed 2026-12-19, round 3). The job writes the content
fields of its own brief; the core stamps the system fields (`started_at`,
`updated_at`, `worktree`/`branch`, `state.head_sha`, `last_failure`); nobody else
writes it ([§1.15](../05-glossary.md#115-brief); **judgment**, J82).

- **Keying** (**judgment**, F5-J22, J82). A brief belongs to the task, so a
  relaunch reads and continues the same brief; a job without a task has a brief
  keyed by `job_id`. **Comparison mode [v1]** runs two jobs on one task, so each
  runner gets its own brief keyed by `job_id`, seeded from the task's brief at
  dispatch; when the judge picks a runner, `brief.adopted {task_id, job_id}`
  makes the winner's brief the task's brief, and the loser's brief stays with
  its job for the record. A `fix_of` row has its own task brief, which
  starts empty. Its run reads the brief of the task in `fix_of` as `task-brief.txt`
  (§3.10, F5-J122).
- **Tool.** `brief_update(ops[])`, where an op is `set` (scalar fields),
  `append` (list fields) or `replace` (whole field). Only the current attempt
  may write (refusal 6) (**judgment**, F5-J22).

| §1.15 field | store column | op | written by |
|---|---|---|---|
| `Started` | `started_at` | — | the core, at the first `Started` of the task |
| `Updated` | `updated_at` | — | the core: the `ts_host` of the latest accepted update (UTC from the host, never a placeholder) |
| `Worktree/branch` | `worktree`, `branch` | — | the core, from `Started` |
| `Target dirs` | `target_dirs[]` | `replace` | job |
| `Done` | `done[]` | `append` | job; `brief_final.done` |
| `Decisions` | `decisions[] {chose, rejected, why}` | `append` | job |
| `Dead ends` | `dead_ends[] {tried, evidence}` | `append` | job |
| `State` | `state {head_sha, pr, notes}` | `set` | job (`notes`); the core stamps `head_sha` from attestations and WIP pushes, and `pr` from `prs` |
| `Verified` | `verified[] {claim, command}` | `append` | job |
| `Assumed` | `assumed[] {claim, command}` | `append` | job |
| `Open questions` | `open_questions[]` | `replace` | job |
| `Next step` | `next_step` | `set` | job |
| `Finished` | `finished` | `set` | `brief_final` only |
| — | `last_failure {kind, schema_errors}` | — | the core, on an `invalid-result` death (J58) |

- **Validation.** The core validates every op against the field types; a
  refused op returns its errors to the agent (`BriefUpdateReply`). A call that
  makes the brief longer than BRIEF_MAX_BYTES (256,000) is refused whole, with
  both numbers and the fields that a job can replace (**judgment**, F5-J92). The
  bytes are those of the JSON in the prompt, without the fields that the core
  stamps. A brief that is too long already may get shorter. A result whose
  `brief_final` makes it longer stands. The lists that it adds to are left out,
  and `finished`, `next_step` and the open questions are kept, each cut at
  32,000 bytes. `finished` says what is left out, and how many open questions. Over
  BRIEF_MAX_LINES (40) is a warning, not a refusal (J13). The resume fields
  check and the staleness alert are §1.15's.
- **Events.** Each accepted call is one `brief.updated {brief_key, job_id,
  attempt, ops, ts_host}` event; the brief is the fold of these events.
- **Rendering.** The prompt of every attempt is rendered from the brief as it
  stands at dispatch plus the task, the options that its launch followed
  ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)) and a versioned template; the render is a
  pure function, so a replay renders the same prompt (**judgment**, F5-J22).

## 7. Deaths

### 7.1 Causes

A death's cause comes from a closed set, attested by a structured signal from
the core, the daemon or the runtime adapter — never by scanning a log or prose
(confirmed 2026-12-13, Q2; causes and counting: walking-skeleton points and
G12).

| cause | attested by | counts toward RELAUNCH_MAX | backoff | label |
|---|---|---|---|---|
| `usage` | the adapter's typed `LimitError` (§4.1; a `rate_limit_event` window not `allowed` is one, J102), or the usage-feed check of §7.2 | no | until the reset time | confirmed (walking-skeleton points; G12) |
| `host-lost` | the core: HOST_LOST_MIN of silence (§3.6) | no | none: eligible once a fitting host is online | confirmed (G12, G17) |
| `runtime-dropped` | the daemon's probe or an OpenCode session error during the run [v1] | no | none: eligible once the runtime is available | confirmed (G18) |
| `network` | the adapter's structured API-error event of a connection class, or the daemon's own failed reachability check of the runtime's endpoint at the time of death | no | 5, 15, 45, then 120 min, capped at 6 h | confirmed (cause and schedule, G12); the attestation rule **judgment** (F5-J23) |
| `core-restart` | the core: kill-and-relaunch on re-register (§3.5) | no | none | **judgment** (J78, F5-J12) |
| `cancelled` | the core: the task was dropped, the job superseded (F2-J83), or the `review` obsolete ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe)) | — (no relaunch) | — | judgment (F5-J23) |
| `surgery` [MWE] | the core: the driver ended the run with `core attempt kill` during an open surgery ([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)) | no | none; relaunched fresh | **judgment** (F8-J10) |
| `checkpoint` | the typed result's `outcome: checkpoint` | no (planned) | none | verified + confirmed ([§1.11](../05-glossary.md#111-turn_budget)) |
| `invalid-result` | the daemon: the run ended without a valid result after §7.4 | **yes** | none; the relaunch carries `last_failure` | confirmed (G7); hint J58 |
| `budget-exceeded` | the core: past the ceiling with no checkpoint result (§8) | **yes** | none | verified (flow 1 §3 `checkpointed`) |
| `unknown` | anything else: a nonzero exit or signal the adapter does not map; a hung run the core killed (§7.5) | **yes** | the network schedule | confirmed (walking-skeleton points: unknown-cause deaths count; G12); hung runs **judgment** (J89) |

The infrastructure causes are J78's: `usage`, `host-lost`, `runtime-dropped`,
`network` and `core-restart`; with `invalid-result` and `unknown` they are the
causes a crash or a failed run can have. `checkpoint`, `budget-exceeded` and
`cancelled` are ends the core itself decides, and `surgery` is one the driver
orders.

**A daemon `Reject` is not a death** (**judgment**, J81). A `Reject`, whatever
its reason (`RUNTIME_UNAVAILABLE`, `DISK_FULL`, `CAPACITY`, `WORKTREE_FAILED`,
`OTHER`), arrives before the runtime starts: the attempt becomes `rejected` (§1.2), its reservation is released, the
core raises a `host-rejected` alert, and the job is placed again as a new
attempt on the next tick. Nothing is counted and no cause is recorded. A
`RUNTIME_UNAVAILABLE` reject also marks that runtime unavailable on the host
until the next heartbeat reports it available, so placement does not pick the
same host again at once.

**Some rejects of a job without a task count** [MWE] (**judgment**, F5-J42). A
`WORKTREE_FAILED` or an `OTHER` can come from what the job asks for, and then every
attempt gets it. Without a limit such a job would be placed every 15 s for ever.

- A counted reject waits by the network schedule, 5, 15, 45 and 120 min, with the
  jitter of the job. **The fifth in a row** ends the job: `job.finished {failed}` and
  the alert `subject-job-failed`. So an outage of GitHub that is shorter than about 3 h
  fails no review.
- An `attempt.accepted` sets the count back to 0. Nothing else does: a reject that does not
  count, or a death before the accept, leaves it as it is (F5-J54). The count is not a count
  of deaths, and it does not touch the backoff of those.
- `CAPACITY`, `DISK_FULL` and `RUNTIME_UNAVAILABLE` say something about the host and not
  about the job. They count nothing and wait one tick, as above.
- The rule does not look for another host. A broken host can therefore fail a job that
  another host would run.
- A task's row keeps the rule above it: no count and one tick.
- **What the operator sees.** Each reject raises `host-rejected` with the attempt and the
  reason, and the job is held by `backoff` until its next attempt. That wait has an end, so
  it raises no `idle`. The fifth raises `subject-job-failed`, "5 rejects in a row that count,
  the last worktree-failed". `subject-job-failed` stays until the next job of the same subject
  exists. `host-rejected` stays until that host starts an attempt of the subject, until it
  rejects or misses an attempt of a later job of the subject, or until nobody needs the
  subject any more (J109, F6-J58). The daemon's own words are in `attempt.rejected`.
- **How the work is asked for again.** No command does it. For a review the core creates a
  new job 6 h after the failure, if the head still needs one, or at once for a new head
  ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), condition 7).

After 5 infrastructure requeues in a row for one task, the core raises an alert,
never a stop (confirmed, G12). Jitter comes from the task id, so replay gives
the same time (confirmed, G12).

### 7.2 An unrecognised exit before G33 is captured

**Unknown-cause deaths count; only an attested infrastructure cause does not;
until G33 is captured, an unrecognised exit is first checked against the usage
feed** (confirmed 2026-12-19, walking-skeleton design points; this supersedes
the part of J58 that counted an unrecognised exit as infrastructure).

The check (**judgment**, F5-J24, revised for the probe, J97): on an `unknown`
death of a subscription job, the core waits for the first `UsageSample` of
that pool recorded after the death, at most USAGE_FRESH_MIN (20 min; the probe
samples every USAGE_PROBE_MIN). If that sample shows either window at or
above USAGE_STOP_PCT (90), the cause becomes `usage` with the window's
reset time from the sample, the pool enters `stop`, and the death does not
count. Otherwise, or if no sample arrives in time (the pool is then `stale`
and launches nothing anyway), it stays `unknown` and counts. Both outcomes are recorded as
`death.classified`, and the raw tail is kept (J58), so the investigator can
reclassify at the cap.

**The feed can lag.** On 12-12 the usage feed trailed the real limit by about
5.5 h (puddle-workspace `.scratch/watchdog/log` and `headless.log`: the headless attempt hit the weekly limit at 16:04Z on 2026-12-12 and `usage.sh` first reported the stop line at 21:29Z; verified in the 2026-12-19 survey), so a sample under the line does not prove there was no limit. The check
therefore only ever turns `unknown` into `usage`, never the other way; a
missed limit costs one counted death, which the investigator removes at the
cap from the later samples (**judgment**, J90). From Claude Code 2.1.348 a
limit arrives as the documented `system/api_retry` `usage_limit` event
(§4.1), so this check is the fallback for an exit without it. The deliberate
limit hit (G33) confirms that shape as a fixture.

### 7.3 Counting rules

- The count lives on the job (`counted_deaths`); the task view shows the
  count of its current job, `task.current_job` (§1.1; "relaunch n of 2",
  flow 1 §7) (**judgment**, F5-J1, J101).
- Counted: `invalid-result`, `budget-exceeded`, `unknown`. Not counted: every
  attested infrastructure cause, including `core-restart`, `checkpoint` and `surgery`
  (confirmed for infrastructure and checkpoint; `core-restart` **judgment**,
  J78, F5-J12; `surgery` F8-J10). No daemon knows the kill reason `surgery`. It reports such a
  death as `unknown`, and the core attests the cause. A `Reject` is not a death and is not counted (J81).
- A counted death relaunches while the job's relaunches so far are below
  RELAUNCH_MAX (2). **The third counted death** sets the task `blocked` with
  reason `relaunch-cap`, and an investigator in `deaths` mode is dispatched
  (verified, `find-dead.sh`: "relaunched twice: set blocked"; confirmed, round
  2; flow 1 §5). The investigator is built, and §5.3 says what a person sees in each
  state. The driver's `unstick` clears the block at any time, also while the investigator
  works, by creating a new worker job (attempt reason `unstick`) that starts with no
  counted deaths (**judgment**, J98). It needs an open surgery
  ([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)). A job with no task at that point raises an alert and ends
  `failed` (**judgment**, F5-J1).
- Only the investigator's typed classification removes a counted death from the
  count (confirmed; flow 1 refusal 23). A job gets at most INVESTIGATORS_MAX (2) of them, so at
  most 9 of its deaths ever counted (**judgment**, F5-J143).

### 7.4 The bounded result resume and relaunch-not-resume

- **Relaunch, never resume** (verified, traps `resumed-checkpoint`, T-757/T-860;
  flow 1 §5): every new attempt is a fresh process with a prompt rendered from
  the brief. No adapter exposes a session resume to the core.
- **The one exception** (confirmed 2026-12-19, G7): a run that ends without a
  valid result, whose session is under RESULT_RESUME_MAX_TOKENS (100k context
  tokens, J58), is resumed **once by the daemon** with only one line that asks
  for the result, and a 3-turn cap. For a worker the line is "submit your
  result: <errors>". For a run that judges a head it holds no error, because an
  error quotes the run's own result: it names the file `last-failure.txt`, to
  which the daemon has written the errors (§3.10, F5-J33). For `claude -p`:
  `claude -p --resume <session_ref> --max-turns 3` with the same `--json-schema`,
  MCP config and tool profile; for OpenCode: one more prompt in the same session
  with a 3-step cap. The daemon decides from the `Assign` limits and the recorded
  counters, and reports `RuntimeEvent{result_resume}`, so the decision is
  replayable (**judgment**, F5-J25).
- A run that ended because it hit TURN_CEILING (`--max-turns`, the steps cap)
  or was killed at TOKEN_CEILING is not resumed: it dies `budget-exceeded`
  (§8.2) (**judgment**, F5-J25).
- **A result of more than RESULT_PAYLOAD_MAX bytes of JSON is not valid**
  (**judgment**, F5-J53; §3.2). The error names its bytes and the limit, and
  the run is resumed with it like a run whose result breaks its schema. A
  second result over the limit is the death `invalid-result` with that error,
  so the run is asked once and the next attempt reads the error as
  `last_failure`. The same holds for a result of more than 64 levels (F5-J90).
- If the resume also fails, or the session was too large, the attempt dies with
  `invalid-result`, which counts. The relaunch carries `last_failure {kind,
  schema_errors}` in the brief (J58).
- The PR and the brief survive either way: a row whose `prs` all merged still
  closes `done` through the computed path (confirmed, G7).

### 7.5 Hung runs

A run that stops producing events but never exits would hold its reservation
and slot for ever, so the core kills it (**judgment**, J89, revised
2026-12-20: the tool-call pause is confirmed, the pairing by `tool_use_id` is
judgment):

- **Inactivity:** no `RuntimeEvent` for the attempt for RUN_IDLE_MIN (default
  20 min) while the host is `online` and **no tool call is open**. A tool call
  is open from its `runtime.tool_use` until the `runtime.tool_result` with the
  same `tool_use_id`. While any tool call is open, the idle clock does not run
  and only the wall clock applies; it starts again from the last tool result
  (confirmed 2026-12-20, "Pause idle clock in tool calls"; revises J89). So a
  long test suite or build is never killed as idle. Heartbeats and resource
  samples do not count as activity: they show the host is alive, not the run.
- **Wall clock:** a cap per job kind from `Started` (default 3 h for a worker
  or fixer; the other kinds take the worker's value until measured). It runs
  during tool calls, so a tool call that never returns ends at this cap.
- The core appends `attempt.kill_ordered {reason: hung-idle | hung-wall}` and
  sends `Kill` (§3.8). The death's cause is `unknown`, which counts, unless a
  usage signal explains it: a `LimitError` in the stream, or the §7.2 feed check
  showing the pool at the line, makes it `usage`.
- Both clocks read `tick.clock` events and the recorded runtime events, so a
  replay reaches the same kill.
- **Start deadline:** an `assigned` or `accepted` attempt whose host is `online` in a session of
  this core boot, but which has no `Started`, `Result` or `Death`, ends START_DEADLINE (default
  10 min) after its `Accept`, or after its dispatch while it has none. The clock runs from no
  earlier than the opening of the host's current session, since a new session sends the `Assign`
  again. That opening counts as no later than HOST_LOST_MIN (10 min) after the `Accept`, the
  dispatch or the start of the core, so a host that registers without end does not hold the
  deadline off: the attempt ends at most 20 min after it (**judgment**, F5-J91). The core
  records `death.classified {cause: runtime-dropped, attested_by: core, counted: false}` with
  the usual release and relaunch, and the alert `start-deadline` on the host, once per job and
  host while it stands. It ends when that host starts an attempt on the same runtime, of
  whichever job (F6-J58). The core sends no `Kill`: a `Started` that comes later is a stray and
  is killed (refusal 2). A silent host is left to host loss (§3.6) (**judgment**, J111).
- **The fifth missed start in a row fails a job without a task** (**judgment**,
  F5-J62; issue 85). A missed start is an attempt that ended at its start deadline
  after the core had a token for it, so its `Assign` was owed to the host. An attempt
  that its daemon reports as `runtime-dropped` was answered, so it is none. Only an
  attempt that starts sets the count back. A death of another cause before a start,
  or a reject, leaves it as it is. The waits between them are those of the counted
  rejects (§7.1): 5, 15, 45 and 120 min. So the fifth is about 4 h after the first
  dispatch, and a host that is stuck for less fails no review. The job raises
  `subject-job-failed`, "5 missed starts in a row". A `review` is created again
  6 h later while the head needs one
  ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), condition 7), for as
  long as that lasts. `counted_deaths` stays as it is, because no run was paid for.
- **A job with a task goes on** after every missed start, at once, as after every
  infrastructure death (G12, §7.1). The fifth requeue in a row raises
  `infra-requeues`.
- **A token that does not come** is not the host's fault (**judgment**, F5-J63). An attempt
  without one still ends at its start deadline. It is no missed start and raises no
  `start-deadline`, also when the token comes after that end. The alert `effect-failing` names
  the job and the token, and clears when an attempt of the job has its token or the job ends.
- **Kill deadline:** a `running` attempt whose kill the core ordered, on a host that
  is `online` in a session of this core boot, ends KILL_DEADLINE (default 5 min)
  after the order when the daemon has reported no `Result` and no `Death`
  (**judgment**, F5-J55; issue 64). The daemon needs about a minute for a kill
  (§7.6). The rules are below, in [§7.7](#77-a-kill-that-no-host-answers).

### 7.6 The end of a run's stream

A run ends when the runtime's own process exits, by itself or by a signal.
At that exit every process below the runtime is killed (`factory-daemon exec`, below).
The daemon then kills the process group, takes what the stdout pipe
holds at that moment, and reads nothing after it. It then kills every process
that it finds with the attempt's marker in its environment. The marker is the
variable `FC_ATTEMPT`, which the daemon gives the runtime (and the git processes
that place a judged head, §3.10) and every child inherits. Then it reports the `Result` or the `Death` (**judgment**, F5-J37;
issue 25).

- All that the runtime wrote before its exit is in the pipe by then. So none
  of its output is lost, and a `result` in it counts.
- A line that is not UTF-8 is treated as a line that is not JSON: it takes its
  `job_seq` and gives no event. The lines after it are read, before the exit
  and in what the pipe holds at the exit.
- A process that left the group (a child that called `setsid`) still carries
  the marker. The daemon kills it at the exit. It looks three times, because one
  look misses a child that is forked during it. It waits 10 s for the looks, because
  a process that is stuck in the kernel can block one.
- Looks that are still going on after the 10 s go on beside the daemon's other work, and
  kill what they find when the read comes free (**judgment**, F5-J52; issue 35). So do the
  looks for an attempt from before a restart of the daemon. Only those reach the git
  processes of a judged head that outlived their daemon (§3.10).
- The daemon stops such looks in one case: before it starts the result resume (§7.4). The
  resume carries the marker of the run before it, and a kill that lands after the resume
  began would end the attempt as a death that counts. The looks at the end of the resume
  find what the stopped looks had not reached. When the resume cannot be started, the daemon
  looks once more itself.
- While the read hangs, a marked process outside the group lives on, and for good when the
  daemon ends before the read comes free. Nothing looks for it again: the attempt's record
  is ended, so no later `Kill` and no new start of the daemon finds the attempt. The
  daemon's log has one line for it, with `FC_ATTEMPT=<marker>` and the pid whose read
  hangs. The core learns of the process only when it sits in the attempt's worktree: the
  cleanup then keeps the worktree, and the alert `cleanup-kept` follows
  ([flow 6 §8](flow-06-landing.md#8-cleanup)). An operator finds it with the line below. It
  compares the whole entry, so `a1` does not find `a10`, and it gives each process 1 s, so
  the process whose read hangs does not stop it.
  `for p in /proc/[0-9]*; do timeout -s KILL 1 grep -qzxF 'FC_ATTEMPT=<marker>' $p/environ && echo $p; done`
- **A process that hides or changed its environment** is found by its place below the runtime
  (**judgment**, F5-J81; issue 66). `ssh-agent` hides it, and `env -i` empties it. The daemon
  starts each runtime through its own `factory-daemon exec <marker> <program> <arg>...`. That
  process stays between the daemon and the runtime for as long as the run lasts:
  - It is a child subreaper: a process below it stays below it, also after `setsid` and after the
    end of its parent. It waits for each process that it is given, so none stays a zombie.
    `claude` does not do that, and a zombie still answers `kill -0`.
  - At the runtime's exit it kills its children, and those that they leave to it, until it has
    none. The kernel gives the pid of a child to no other process before its parent has waited
    for it, so each kill lands on a process of the run. The attempt's `stderr.log` names each pid,
    with the result of the kill.
  - It stops trying after 10 s, and the run then ends. That happens with a process that is stuck in
    the kernel, and with one of another user, such as a command that the run started through
    `sudo`: the kill fails with `EPERM`. Such a process lives on.
  - It then ends as the runtime did, with the same exit code or by the same signal. That is the
    exit that the daemon sees. Two ends read otherwise: SIGPIPE as exit code 141, and a real-time
    signal as exit code 1.
  - The daemon starts it as the leader of a new process group. It leaves that group to the runtime
    and moves to the daemon's. So the pid and the group in the attempt's record are its pid, and a
    signal to the group reaches the runtime and not it. It takes no signal itself, so Ctrl-C in the
    daemon's terminal does not end it.
  - It does not carry the marker, so the looks for the marker do not end it.
  - It goes on when the daemon ends. The next daemon signals the group in the record as before,
    and what is left ends with the runtime, also when no daemon runs at that moment. A cleanup
    does not remove the worktree under it, because it runs in there.
  - A runtime that a daemon from before this rule started has no such process. It leads the group
    in its record, and it ends as before: by its group and its marker.
  - **What is still missed**: a process that hides, and that a program outside the run started for
    it, such as `systemd-run` or a container service. Also one of a run whose `exec` got a SIGKILL.
    The run then ends at once, and only its group and its marker find what it left.
- For an attempt from before a restart the daemon first asks whether the group in its
  record still holds a marked process, and signals the group only then. Each such look has
  the same 10 s. A look that is held up is no answer, and the group gets no signal on it:
  no SIGTERM before the grace, and no SIGKILL after it. During the grace the group counts
  as still there, so the grace runs to its end. The looks for the marker follow in every
  case. They end the runtime, and what is below it then ends too. With the kill's grace of 30 s such a kill takes about a minute.
- A shared server that an attempt starts, such as a build cache for the whole
  user, carries that attempt's marker and dies with it, also when another attempt
  uses it by then.
- A daemon that runs inside an attempt gives its own runtimes its own marker. They are below
  the outer runtime, so the end of the outer attempt ends the inner daemon and them.
- A process that is missed can hold stdout open after the exit. The daemon does not wait for
  it, and does not read what it writes after the exit. Without this rule a
  process outside the group kept the attempt `running`, with its reservation,
  for as long as it lived: the core orders one kill per attempt (§7.5), and
  that kill found an empty group.
- A process of the group that writes after the runtime's exit is not read
  either. At the exit of a run it is killed with the group, with or without the
  marker. For an attempt from before a restart it is killed with the group when
  the looks at the group answered, and only by its marker when they did not.
- stderr goes to a file that the daemon never reads, so no process holds a run
  open through it.

### 7.7 A kill that no host answers

The core orders a kill once (§7.5) and the daemon answers with a `Death`. A daemon
that stays online and reports nothing left the attempt `running` for ever, with its
reservation, and no alert said so (issue 64). A review in that state also held up
the review of every later head of its pull request.

- **The deadline** (**judgment**, F5-J55). KILL_DEADLINE (5 min) after
  `attempt.kill_ordered` the core records the `death.classified` itself, for a
  `running` attempt that has no `Result` and no `Death` on record. The job goes on
  as after any death: the row relaunches or blocks, a cancelled review ends, and
  the tokens are revoked. An attempt that has not started is left to the start
  deadline (§7.5).
- **The cause is the one the daemon would have reported** (**judgment**, F5-J59). A
  daemon reports the cause that the kill's reason names (§3.8), so the core
  classifies that same report, with `attested_by: core` where the daemon would
  have been named. The report counts as made at the order. A `usage-limit` kill
  with no reset time therefore stops the pool for the default span from the
  order (J132), and a hung kill of a subscription job waits for the first usage
  sample after the order, at most USAGE_FRESH_MIN from the order (§7.2). So such
  a run can end up to 20 min after its order, and every other one after 5 min.
  The core's timer is set for both times.
- **The reservation stays charged** (**judgment**, F5-J55). No `reservation.released`
  follows the death. The run may still live on the host, and the ledger is the only
  thing that keeps the core from placing more work there than the host has room
  for. The dead attempt also still counts against the slots of its runtime and
  against `max_jobs`. The relaunch may start on the same host beside it when the
  host has room for both.
- **What keeps a run that still lives from doing harm** (**judgment**, F5-J56):
  - It works in the worktree of its own attempt (§3.10). The relaunch gets
    another one.
  - Its token is revoked at the death, and the core mints no new one for an
    attempt that is not current (refusal 13). Revocation is best effort, and in
    the `dev` mode there is none (§3.9).
  - It can therefore still push the task's branch for a while. The lander
    arms only a head that the current attempt speaks for (§3.7). A push after
    that arm takes the arm back at the poll that shows it. On a repo that does
    not require `review`, GitHub can merge the push before that poll.
    - A push before the new run starts is the head that the new run starts
      from. The new run has it in its worktree and answers for what it finishes.
    - A push while the new run works moves the branch under it. A `finish` of
      the new run that names no branch is then refused (§5.2). One that names a
      head must name the head that the daemon reads, as always.
    - A push after the new run's result gives the pull request a head that no
      current attempt speaks for.

    A row with no pull request yet is held to the same rule. A push while the
    new run works makes its `finish` with no branch a refusal, so the row does
    not close `done` over work that nobody named (§5.2). A push after the row
    closed stays on the branch unheard, as the push of any process with a valid
    token would.

    This is what holds for the zombie of a lost host too (§3.6).
  - A run that judges a head pushes nothing, and its `Result` is not applied.
- **The alert** `kill-unanswered`, on the host: "J-13/1: no end reported 300 s
  after its kill (hung-idle); the run may still live, and its reservation is
  kept". It is raised once, at the death, and stays while the reservation is
  charged.
- **What ends it** (**judgment**, F5-J58). The core releases the reservation, with
  cause `dead`, and clears the alert, on the daemon's word that the run is over:
  - a `Death` or a `Result` for the attempt from that host. Neither is classified,
    counted or applied: the attempt is dead already;
  - a `Register` of the host that does not report the attempt `running`. One that
    does report it is answered with KILL (§3.5), and the reservation waits for
    the `Death`.

  The loss of the host ends neither the reservation nor the alert. A lost host
  takes no placement, and its next `Register` decides. A daemon that never says
  either keeps the reservation charged until an operator restarts it. The
  restarted daemon registers. Either it does not report the run, or it reports
  it, is answered with KILL and reports the `Death` after its kill (§3.5, §7.6).

  The release does not move the idle clock of the factory ([flow 4
  §6](flow-04-scheduling.md#6-the-pass-the-fill-mandate-and-dry-queues)): for that
  clock the run ended at its death.
- **Cleanup waits for the same word** (**judgment**, F5-J61). While the reservation
  is charged, the core requests no cleanup from that host for the attempt's task
  or job ([flow 6 §8](flow-06-landing.md#8-cleanup)). The daemon would find a live
  process in the directory and keep it, and a task's cleanup is requested once.
  The release makes the cleanup due, in the same pass. Other hosts of the task
  are cleaned up at once.
- **The core sends no second `Kill`** (**judgment**, F5-J58). The outbox owes the
  `Kill` while the attempt is live, and each new session of the host is sent it
  again (§3.2). Within a session the stream delivers it once. A daemon ignores a
  second `Kill` for a run that it supervises, and does nothing with a `Kill` for an
  attempt that it does not know. After the deadline the `Kill` is not owed any more.
- **The clock** (**judgment**, F5-J57) runs from the order, and from no earlier
  than the core's boot and the time since when the host is `online` without a
  break.
  - A host that is `suspect` has no deadline. It gets the whole time again when it
    speaks, so a `Death` or a `Result` that waits in its spool arrives first. A
    host that stays silent is lost (§3.6), and the death is `host-lost` with its
    release.
  - A new session of a host that stayed online does not move the clock. Every
    `Register` ends the attempts that it reports running and those that it does
    not report (§3.5). Only an attempt that the daemon reports finished waits on,
    and a daemon that registers again and again without delivering its spool
    (issue 59) does not move that deadline.
  - After a restart of the core the clock starts at the boot, and only for a host
    that has registered since.
  - A host that falls silent and speaks again, over and over, is never lost.
    Without a bound every return would give it the whole time again. So a
    return counts as no later than HOST_LOST_MIN (10 min) after the order or the
    boot, whichever is later. That is when the host would have been lost had it
    stayed silent. Such a run ends at most 15 min after its order, at the first
    moment from then on at which the host is `online`.
  - A STOP does not hold the clock. It holds the relaunch, as it holds every launch.
- **Nothing changes for a kill that is answered in time.** The `Death` is
  classified as before, with its release, and no alert is raised.

## 8. Budgets

### 8.1 Counting

The core counts turns and tokens from the runtime stream, never from the
worker's own count (verified, traps `resumed-checkpoint`: nudges at turns 262
and 165; engine-side counting **judgment**,
[§1.11](../05-glossary.md#111-turn_budget)).

- **Turns:** one per `RuntimeEvent{turn}`.
- **Context tokens:** the latest turn's input, cache-read and cache-write
  tokens together: the size of the session, which is what made long sessions
  expensive (480k and 640k, T-757, T-860). TOKEN_BUDGET and
  RESULT_RESUME_MAX_TOKENS compare against it (**judgment**, F5-J26).
- **Total tokens:** the sum over turns, recorded per pool for the rotation and
  retro records.

| knob | default | label |
|---|---|---|
| TURN_BUDGET | 75 | verified + confirmed (D-180) |
| TURN_CEILING | 150, passed as `--max-turns` / the steps cap | verified (`work/README.md:266`) |
| TOKEN_BUDGET (per kind) | worker, fixer: 250k context tokens; investigator, exit-check and the other kinds that write no branch: 400k | knob confirmed ([§1.11](../05-glossary.md#111-turn_budget)); values **judgment** (F5-J26) |
| TOKEN_CEILING (per kind) | 1.5 × TOKEN_BUDGET | **judgment** (F5-J26) |
| RESULT_RESUME_MAX_TOKENS | 100k | judgment (J58) |

### 8.2 The checkpoint directive [MWE]

At TURN_BUDGET turns or TOKEN_BUDGET context tokens, whichever comes first, the
core appends `directive.issued` and sends `Directive{CHECKPOINT}`: finish the
step in hand, commit and push it, update the brief, end with
`outcome: checkpoint` ([§1.11](../05-glossary.md#111-turn_budget)). A runtime that
cannot count turns uniformly gets the directive on the token budget alone
(confirmed fallback). The resume-readiness check, a `mechanical` job on the brief,
is not built: the MWE has no jobs of that kind.

A run gets one directive. The turns between the budget and the ceiling are its room
to hand over. The checkpoint result is a planned death: a new run starts at once from
the brief and the pushed branch, and nothing is counted (flow 1 §3).

**Handovers have no cap** (**judgment**, F5-J105). A task that is too large for its runs hands
over again and again, and none of those runs fails. So the fifth handover of a job raises the
alert `handovers` on its task, once for the job. It says whether the branch has moved since the
first of them, and what a person can do: set a STOP on the class of the task and wait until its
run ends. No scope names one task, so that STOP holds the other tasks of the class too. Then the
person pushes help to the branch of the task, because the next run starts from its remote head, or
drops the task, which is final. The last step is to clear the STOP.

A fixer hands over in the same way. No STOP on a class holds its row, and one with the scope `repairs` does
([flow 4 §4](flow-04-scheduling.md#4-the-gates)), so its alert names that one (**judgment**, F5-J126, F4-J84).

**Who gets it** (**judgment**, F5-J100, F5-J101):

- A job whose result has `outcome: checkpoint`. A `review` has no such outcome and no
  brief, so it is told nothing. Its ceilings hold.
- Not a run that is ending: its kill is ordered, or its end is recorded.
- Not a run of an earlier boot of the core, or on a host that is not online. The first
  one ends when its daemon registers (§3.5). The second one is told once the host is
  back, if it still runs then.

Delivery has two channels, both used (**judgment**, F5-J27):

1. **Input channel:** for `claude -p`, a user message written to stdin
   (`--input-format stream-json`, the line shape of §4.1); the run reads it
   once the running tool calls finish (verified, fixture `fx3`, 2026-12-20).
   For OpenCode [v1], `Interrupt` then a session prompt. The daemon reports
   `directive_delivered` when the whole line is written.
2. **Piggyback:** every `BriefUpdateReply` carries the directive until
   `directive.delivered` is recorded.

Channel 2 helps only while the line is not written: the runtime does not empty its stdin, or
the report of the daemon is still under way. `directive.delivered` says that the line is in the
pipe, and not that the run has read it. From then on no reply carries the directive, also when
the run never reads its stdin. Its ceilings end such a run.

**It can come late or twice** (**judgment**, F5-J102, F5-J103):

- The core owes the directive until `directive.delivered`, and sends it once in each
  session of the host. The daemon writes the first one to stdin and passes over any
  other. A run can still read it once on each channel. The text says that both are one
  request.
- A directive that comes after the `result` is not written, and one that comes during
  the result resume (§7.4) is passed over.
- A directive can cross the `result`: it is written, and the run ends its turn before it
  reads it. `claude -p` then starts a new turn for the message, and counts the turns of
  that one from zero, also when the turn before it ended at `--max-turns` (docs, "Turns and
  budget" of the agent loop, read 2026-12-24). So the daemon ends a run that was told
  with SIGTERM once its `result` is in, and with SIGKILL 30 s later. No output after that
  `result` replaces one that it has.
- A run that was not told goes on after its `result` while a command works in its background, and
  returns another one (docs, "Read answers when background work starts another turn", read
  2026-12-24). There the last `result` with an output counts. A run that was told loses that
  turn, so the directive asks it to wait for its push.

Backstops: `--max-turns` / the steps cap end the run at TURN_CEILING, and the core
kills at TOKEN_CEILING (`attempt.kill_ordered{budget-exceeded}`), a review too. Both are
the death `budget-exceeded`, which counts (flow 1 §3). A run past its budget that
returns another valid outcome, such as `finish`, is taken at its word (**judgment**,
F5-J104). No job is resumed (flow 1 §5).

A daemon that does not know the rules above goes on as before. `Directive` is as old as
the protocol, so each daemon writes it to stdin. An older one can write it twice, and
does not end a run that it crosses.

**Skeleton verification item, done** (verified 2026-12-20, setup checklist
item 8): `claude -p` with `--input-format stream-json` accepts a user message
mid-run and applies it at the next tool-result boundary of the same run.
Channel 2 stays as the second channel, with the limit above.

**Not checked against the real `claude`**, and built on its documentation (read
2026-12-24):

- A message that is unread when the turn ends starts a new turn, also after stdin is
  closed ("Send messages to a running agent" and "Turns and budget" of the Agent SDK; for
  a message written after the `result`, fixture `fx3b`).
- SIGTERM ends `claude -p` with code 143, and it starts no tool call and no model request
  after the signal ("Stop a run with SIGTERM" of the page on programmatic use).
- That a worker told at turn 75 hands over well within the 75 turns that are left.

## 9. Event catalogue

The state of jobs, attempts, reservations, hosts, pools and briefs is a fold
over these events, and the core's decisions are a pure function of the input
events (confirmed, round 8d; J47). **Input** events record something from
outside (daemon, user, clock, GitHub); **decision** events record what the core
decided. A replay recomputes the decisions from the inputs and must reproduce
the recorded ones; a mismatch is a failed replay test (**judgment**, F5-J28).
Every event carries `event_seq`, `recorded_at` (core clock) and `actor`
(`core`, `daemon:<host>`, `user`, `driver`) (J47, G36).

**Replay across a change of the rules** (**judgment**, F5-J38). A changed rule can decide
something else for an input that is already in the log, and then every later sequence number
and `job_id` moves. So `core.booted` records `rules_version`, the version of the rules that
decide from that boot to the next. A boot from before the field counts as version 1. A change
after which a recorded input gives other decisions raises the version.

- **A part** of the log runs from one boot to the next. One version decided all of it: a core
  whose state is behind the log cannot append, so no core writes on after the boot of
  another. Events before the first boot count as version 1.
- **The check** recomputes every part whose boot has the version of the code that runs the
  check. It folds every other part, older or newer, as it was recorded. This is sound because
  a core starts from the fold of the log before its boot, whichever version recorded that log.
  So a release can check what it decided for as long as it can read the log, also after a boot
  with newer rules, and one start of a stale binary takes no other part out of the check.
- The check has one of three outcomes: `passed`, `failed`, or `not checked` when it recomputed
  no input, or when a cut leaves its last input without a verdict (below). The exit status of `not checked` is not that of a pass. With each outcome it
  reports how many inputs it recomputed and how many events it folded, and it names the folded
  parts. To check a folded part, run a release that has its version.
- **An older release cannot read an event type that came later.** The error names the
  sequence number of the first such event. `--to <seq>` checks the log up to an event and
  leaves out what follows. The stored projection stands at the end of the log, so the check
  does not compare it then, and says so. A part that an older core wrote after events that it
  cannot decode may be checked by no release.
- **A cut excuses nothing.** When the last input before the cut has only the first of its
  decisions, or none, either the cut or the log lost the others. The outcome is then
  `not checked`, never `passed`. The check names the input. It also names the two cuts that
  decide it: before the input, and at the end of its pass. When the log ends before that, the
  check without `--to` decides it. Any other difference is a failure.
- **The diff** is a separate mode. It recomputes the whole log with the current rules and
  reports the first decision that differs. A difference is its result and not a failure. It
  stops there, because the later ids no longer match. So the replay of a new version over a
  factory's recorded events, which [02-constraints.md](../02-constraints.md#replayable-core)
  keeps possible (confirmed), shows its outputs only up to the first difference.

| event | type | producer | fields | effect |
|---|---|---|---|---|
| `core.booted` | input | core | `core_version`, `boot_id`, `at`, `config`, `rules_version` (v2, F5-J38) | starts a core-up interval (§1.4), and the part of the log that these rules decide |
| `tick.clock` | input | core | `tick_no`, `now`, `trigger` (the input event or the periodic tick, J87) | the only clock decisions read |
| `input.refused` | input | the refused input's producer | `input` (its event type or daemon message name), `reason` | recorded in the input's place, under its idempotency key, when the input's own pass does not settle or a daemon message cannot be read; raises one `input-refused` alert (J124). An input whose preceding tick does not settle is not recorded at all (J131) |
| `host.enrolled` | input | user (`core host add`) | `host_id`, `name`, `tags`, `token_hash`, `usage_probe_pool?` | host known; the probe host of that pool (§1.6, J97) |
| `host.revoked` | input | user; driver with an open surgery [MWE] | `host_id`, `surgery_id?`, `reason` | host `revoked`, its attempts dead with `host-lost` ([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)) |
| `host.registered` | input | daemon | `host_id`, `boot_id`, `daemon_version`, `protocol`, `tags`, `resources`, `properties`, `runtimes`, `running[]`, `finished[]`, `spool[]` | host `online`; a `finished` attempt waits for its spooled `Result` or `Death` (§3.5, J106) |
| `host.session_opened` | decision | core | `host_id`, `session_epoch`, `dispositions[]` | epoch; adopt or kill per attempt |
| `host.spool_acked` | input | core (the writer, at a `Register` or before an ack) | `host_id`, `boot_id`, `seq` | recorded only when a `finished` attempt named at or below `seq` has no `Result` or `Death`: it dies `core-restart` (§3.5, J106) |
| `host.heartbeat` | input | daemon | `host_id`, `load`, `runtimes[]` | lease renewed; availability |
| `host.cmd_acked` | input | daemon | `host_id`, `cmd_seq`, `kill_of?` (v2: the attempt, when the command was the `Kill` of a stray; the session that sent it fills it in) | the highest `cmd_seq` applied; with `kill_of`, that `Kill` is no longer owed (§3.2, F5-J47) |
| `host.suspect` / `host.lost` / `host.recovered` | decision | core | `host_id`, `silence_s` | host state (§1.4) |
| `usage.sampled` | input | daemon (the usage probe or a job stream, §1.6) | `pool`, `source` (`probe` \| `job-stream`), `job_id?`, `attempt?`, `five_h_pct`, `seven_d_pct`, resets, `sampled_at` | pool input ([§1.14](../05-glossary.md#114-usage_state)); renews the pool's freshness, whatever the source (J102). Refused for a pool that neither the config nor `core host add` names (F4-J75) |
| `usage.probe_down` | input | daemon | `pool`, `reason` (`gone`, `no-refresh`), `detail` | UI; the pool goes `stale` only by age (§1.6) |
| `usage.probe_restarted` | input | daemon | `pool`, `detail` | UI |
| `usage.limit_hit` | decision | core | `pool`, `reset_at`, `source` (`runtime` \| `feed-check`), `job_id`, `attempt` | pool `stop` until `reset_at` |
| `job.created` | decision | core | `job_id`, `kind`, `mode?`, `tier`, `task_id?`, `subject?`, `priority?`, `pr?`, `limits`, `schema` | job `active`; without an attempt it is a candidate in the launch queue [MWE] |
| `attempt.created` | decision | core | `job_id`, `attempt`, `host_id`, `runtime`, `model`, `reason` (`first` \| `relaunch` \| `checkpoint` \| `core-restart` \| `infra` \| `rejected` \| `unstick`), `paced` | attempt `assigned`; `paced` makes it a start that slow mode counts ([flow 4 §5](flow-04-scheduling.md#5-usage-pacing)); `unstick` is the first attempt of a new job made by the driver's `unstick` [S], placed outside the launch-queue check and not counted (J98) |
| `reservation.charged` | decision | core | `job_id`, `attempt`, `task_id?`, `host_id`, `class`, `size` | ledger |
| `job.assign_pending` | decision | core | `job_id`, `attempt`, `host_id` | outbox |
| `token.mint_ordered` / `token.revoke_ordered` | decision | core | `job_id`, `attempt`, `repo`, `permissions` (mint); `fingerprint` (revoke) | outbox: the effect runner calls GitHub (§3.9, J100) |
| `token.minted` | input | core (effect runner read-back) | `job_id`, `attempt`, `repo`, `permissions`, `expires_at`, `fingerprint` | the attempt's current token; `Assign` can go out (§2.2, J100) |
| `token.revoked` | input | core (effect runner read-back) | `job_id`, `attempt`, `fingerprint`, `outcome` (`revoked` \| `failed` \| `skipped`) | — (best effort, F5-J13; J100) |
| `attempt.accepted` | input | daemon | `job_id`, `attempt`, `boot_id` | attempt `accepted` |
| `attempt.rejected` | input | daemon | `job_id`, `attempt`, `reason`, `detail` | attempt `rejected` (not a death, J81); reservation released; `host-rejected` alert; the job is placed again, or `failed` at the fifth counted reject [MWE] (§7.1, F5-J42) |
| `attempt.started` | input | daemon | `job_id`, `attempt`, `pgid`, `pid`, `worktree_path`, `branch`, `base_sha` | attempt `running` |
| `runtime.session_init` | input | daemon | `job_id`, `attempt`, `session_ref`, `model` | — |
| `runtime.turn` | input | daemon | `job_id`, `attempt`, `job_seq`, `turn_no`, token counts | counters (§8) |
| `runtime.tool_use` | input | daemon | `job_id`, `attempt`, `tool`, `tool_use_id` | activity; opens a tool call, which pauses the idle clock (§7.5, J89) |
| `runtime.tool_result` | input | daemon | `job_id`, `attempt`, `tool_use_id` | activity; closes that tool call (§7.5, J89) |
| `runtime.api_error` / `runtime.limit_error` | input | daemon | `job_id`, `attempt`, `type`, `status`, `reset_at?` | §7 |
| `resource.sampled` | input | daemon | `job_id`, `attempt`, `cores`, `rss_gb`, `disk_gb` | peaks |
| `brief.updated` | input | daemon (MCP) | `brief_key`, `job_id`, `attempt`, `ops`, `ts_host` | brief |
| `brief.update_refused` | decision | core | same + `errors` | — |
| `directive.issued` | decision | core | `job_id`, `attempt`, `kind`, `at_turn`, `at_context_tokens` | the directive is owed: `Directive` sent, and the text on each `BriefUpdateReply` (§8.2) |
| `directive.delivered` | input | daemon | `job_id`, `attempt`, `channel` | the directive is no longer owed |
| `attempt.result_resumed` | input | daemon | `job_id`, `attempt`, `errors`, `context_tokens` | — |
| `attachment.stored` | input | daemon | `id`, `job_id`, `attempt`, `kind`, `size`, `sha256` | raw tail (J58) |
| `result.received` | input | daemon | `job_id`, `attempt`, `payload`, `exit`, `totals`, `branch_attestation`, `branch_absent`, `raw_tail_ref`. v2 added `branch_absent`, and a stored v1 reads as `false` (F5-J83) | — |
| `branch.read_ordered` | decision | core | `task_id`, `job_id`, `attempt`, `repo`, `branch` | the result waits, and the core reads the branch at GitHub (§5.2) |
| `branch.read` | input (read-back) | GitHub via core | `job_id`, `attempt`, `repo`, `branch`, `head?` (`sha`, `unmerged`); no `head` when there is no such branch. v2 added `lacks_merged` (F6-J186), and a stored v1 reads as `false` | the result is decided |
| `result.applied` | decision | core | `job_id`, `attempt`, `transitions[]` (flow 1 events it caused) | attempt `ended`; job `succeeded` |
| `result.refused` | decision | core | `job_id`, `attempt`, `refusal`, `reason` | death `invalid-result` |
| `death.reported` | input | daemon | `job_id`, `attempt`, `cause`, `exit`, `limit_reset_at?`, `schema_errors?`, `wip_push?`, `raw_tail_ref` | — |
| `attempt.kill_ordered` | decision | core | `job_id`, `attempt`, `reason` (`core-restart`, `cancelled`, `budget-exceeded`, `hung-idle`, `hung-wall`, `superseded`, `usage-limit`, `surgery` [MWE]) | `Kill` sent; `usage-limit` ends a run that waits on a limit (§4.1, J103) |
| `death.classified` | decision | core | `job_id`, `attempt`, `cause`, `attested_by`, `counted`, `next_attempt_at?` | attempt `dead`; count; backoff. The one event that ends an attempt as dead, whatever reported it (a daemon `Death`, a host loss, a core restart) |
| `brief.adopted` | decision | core | `task_id`, `job_id` | [v1] comparison mode: the judged winner's brief becomes the task's (J82) |
| `reservation.released` | decision | core | `job_id`, `attempt`, `cause`, `peaks` | ledger; class samples. It follows the end of its attempt at once, except after a death at the kill deadline: then it waits for the daemon's word that the run is over (§7.7, F5-J55) |
| `job.finished` | decision | core | `job_id`, `outcome` (`succeeded` \| `failed` \| `cancelled`) | job terminal. The fold keeps the time of the event, from which TASKLESS_RETRY_H runs ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe)) |
| `deaths.excused` | decision | core | `task_id`, `job_id`, `judgment_id`, `excused[{attempt, cause}]` | these deaths of the job count no longer, and the job is `active` again. The cause in `death.classified` stays, and `cause` here is what the investigator said (§5.3) |
| `alert.raised` | decision | core | `kind` (`infra-requeues`, `unfittable`, `host-rejected`, `usage-stale`, `relaunch-cap` [S], `start-deadline`, `kill-unanswered`, `host-reconnects`, `handovers`, …), `subject` | UI alert. The MWE's new kinds are listed in the event catalogues of flows [2](flow-02-decisions.md#10-event-catalogue), [4](flow-04-scheduling.md#8-event-catalogue), [8](flow-08-recovery.md#10-event-catalogue) and [11](flow-11-generators-goals.md#11-event-catalogue) |
| `alert.cleared` | decision | core | the `alert.raised` payload it ends. Only an alert that stands for a condition over time is cleared, once its instance no longer holds (`usage-stale`, `unfittable`, `kill-unanswered`, `host-reconnects`, `relaunch-cap` (F5-J145), the PR and repo alerts of flow 6); `infra-requeues`, `handovers`, `host-rejected` and `start-deadline` report one occurrence and stay (**judgment**, J109), with two exceptions (F6-J58): `subject-job-failed` and `infra-requeues` of a job without a task end once a later job of its subject exists, and `host-rejected` and `start-deadline` end when that host shows that they are over. `duplicates-dropped` ends when the work merges after all (F4-J107), and `option-not-undone` on a task ends when a copy of the task has the undo (F2-J187) | UI alert removed |

Task transitions caused by this flow (`task.state_changed`, `task.created` for
follow-ups) are flow 1's events, appended in the same transaction as the
`result.applied` or `death.classified` that caused them (**judgment**, F5-J28).

## 10. Refusals

Labels as in flow 1 (J13): a refusal citing a trap, incident or user rule is
verified or confirmed; one that only follows from a definition is judgment.

1. **An attempt without its job, reservation and task transition in the same
   transaction** — no code path (confirmed, G3).
2. **An `Accept` or `Started` for an attempt that is not current, or from a host
   it was not placed on** — refused and answered with `Kill` (confirmed, G17),
   which is owed until the daemon answers it (§3.2; judgment, F5-J47).
3. **A second start of one (job, attempt)** — no code path: the daemon's
   durable dedupe (§2.3) (confirmed, G17).
4. **A message with a stale `session_epoch`, an unknown `boot_id` series, or an
   unsupported protocol major** — refused; the stream is closed and the daemon
   re-registers (judgment, F5-J10).
5. **A result or death for a non-current attempt** — recorded, never applied
   (judgment, F5-J3). An attempt of a job that `task.current_job` has left is
   not current (judgment, J101). A result that comes after the `Death` of its own
   attempt is recorded and not applied either (judgment, F5-J49).
6. **A `brief_update` from a non-current attempt, or for another task's
   brief** — refused (confirmed: the job writes only its own brief, §1.15).
7. **A result that fails its schema** — refused; the run goes to §7.4
   (confirmed, G7; J51).
8. **A result that writes state** — no code path; it proposes, the core applies
   (confirmed, flow 1 refusal 18).
9. **Placing a job on a host that is `suspect`, `lost` or `revoked`, lacks the
   tags, the runtime or a free slot, or whose pool does not admit it** —
   refused, naming the binding constraint (confirmed: §1.3, §1.14; `suspect`
   J57).
10. **A death without a cause from the closed set, or a cause inferred from
    log or prose text** — no code path; an unmapped exit is `unknown`
    (confirmed, Q2 and walking-skeleton points).
11. **Not counting a death whose infrastructure cause is not attested** —
    refused (confirmed, walking-skeleton points).
12. **Any resume other than §7.4's one bounded result resume** — no code path
    (verified, `resumed-checkpoint`; confirmed, G7; flow 1 refusal 9).
13. **A GitHub token for a non-current attempt, for a repo other than the
    job's, or wider than `contents:write`** (plus `workflows` when the
    footprint declares it) — refused (confirmed: walking-skeleton points;
    decision D, 2026-12-20).
14. **Registration with an unknown or revoked token** — refused (confirmed:
    per-host token enrolment, G17).
15. **The daemon starting the model server** — no code path (confirmed, round
    6).
16. **A worker's own turn count as budget truth** — refused (verified, flow 1
    refusal 11).
17. **A pass from an agent exit check missing evidence for a cited spec id or a
    criterion** — refused (confirmed, G25; criteria judgment, F11-J17).
18. **A token, or any secret, written to the spool or an event** — no code path
    (judgment, F5-J11).
19. **Kill on STOP** — no code path: a STOP blocks launches only (confirmed,
    2026-12-13).
20. **A pass from a replay check that recomputed nothing, or whose last input lacks decisions**:
    the outcome is `not checked`, with an exit status of its own, or a failure (judgment,
    F5-J38).
21. **A judged head, its base or its diff taken from the mirror**: no code path (judgment,
    F5-J39).
22. **A judged head whose diff is empty, that has more than one merge base, or whose placement
    takes over 5 min**: rejected (judgment, F5-J40, F5-J41, F5-J48).
23. **A sixth attempt after five counted rejects in a row, for a job without a task**: no code
    path (judgment, F5-J42).
24. **A `review` result that §5.6 lists**: refused with the text of its row (judgment, F5-J43,
    F5-J46, F5-J50). An entry or an id that §5.6 ignores is no refusal.
25. **A `review` placed on a daemon that reads the mirror, or that would not write its files**:
    refused as `runtime` (judgment, F5-J44).
26. **A task whose title and text have more than 256,000 bytes together**: `core task add`
    refuses it with both numbers (judgment, F5-J65).
27. **JSON of a run with more than 64 levels, or a `seq`, a `cmd_seq` or a `last_cmd_seq_applied`
    over 2^63 - 1**: refused and acked, or refused at `Register` (judgment, F5-J90). So is a
    message with more than 1,000 runtimes or brief ops, and a `Register` over DAEMON_MSG_MAX.
28. **A `brief_update` that makes the brief longer than 256,000 bytes**: refused whole, with both
    numbers (judgment, F5-J92).
29. **An attempt on a branch that the worktree of a running attempt of the host has**: rejected, and
    no worktree is detached (judgment, F5-J110).
30. **A file beside a checkout whose name is not one plain `.txt` name, a second one of a name, more
    than 16 of them, or more than 4 MiB**: refused by the daemon (judgment, F5-J112). So is a
    checkout to read whose directory is not that of its job (judgment, F5-J111).

## 11. UI view

Rendered from state; every user action is an event (confirmed 2026-12-13). The
layout is **judgment** (F5-J29).

| view | the user sees | the user can do |
|---|---|---|
| Task row (flow 1's `running`) | the current job's kind, tier → model, runtime and host; attempt n and "relaunch n of 2"; turns vs TURN_BUDGET, context tokens vs TOKEN_BUDGET; reservation vs measured peaks; time since the last runtime event; each past attempt with its death cause and whether it counted | drop the task (kills its jobs); read the brief and the raw tail |
| Task row (`queued`) | expected reservation from its class; the binding wait ("waiting for 4 cores / 8 GB on tags X", "runtime", "usage: subscription stop until 17:00") | flow 1's actions |
| Jobs | every active job with the same counters; taskless jobs (planner, generators). [MWE] `core status` prints one line for each active job without a task, and for one that failed in the last 24 h: its id, kind and subject, the running attempt and its host or the wait with its end, the counted deaths and the counted rejects | — |
| Hosts | state (`online`, `suspect` with seconds silent, `lost`, `revoked`), tags, capacity vs reserved, runtimes and availability, daemon version, last heartbeat age | `core host add` / revoke (CLI); a scoped STOP on a host tag (flow 3) |
| Pools | per runtime pool: state, the windows, the reset time, the source of the last stop (runtime error or feed check); for the subscription pool, the age of the last probe sample and the probe's state (running, down, restarted) | — (usage knobs are user-only, flow 3) |
| Alerts | 5 infrastructure requeues in a row, an unfittable row, `host-rejected`, stale brief, a `stale` usage feed, a relaunch cap in the skeleton | acknowledge |

## 12. Open questions

1. **Should a task stop by itself after many handovers?** (2026-12-24) Until the answer it goes on
   without end, and the alert `handovers` comes once, at the fifth (F5-J105). A cap would
   block the row, as the third counted death does, and would narrow J13, which the user confirmed.

Nothing else is open for the skeleton and the MWE. The **skeleton verifications** — the
usage-stop shape (G33, closed as a skeleton measure), mid-run stdin delivery
for `claude -p` (§8.2), the 1 h token expiry, the TLS route and the usage
probe (the status line refreshes `rate_limits` after the probe's prompt; the
plan is Pro, Max or Ultra; §1.6) — are in the setup checklist of
[04-strategy.md — Skeleton
specification](../04-strategy.md#skeleton-specification). Each has a defined
fallback in this flow, except the probe: without a refreshing probe the
subscription pool stays `stale` and launches nothing (confirmed 2026-12-20).
The skeleton holes closed as judgments on 2026-12-20 (the event store, the
CLI, the tick, the restart order, hung runs, the limit hit, transport
security, the setup checklist) are J85–J92 in the
[register](../07-open-questions.md#judgment-register).

## 13. Judgments introduced by this flow

Reversible defaults, for the register in
[07-open-questions.md](../07-open-questions.md#judgment-register):

- **F5-J1** — job object: `J-<n>` ids from the event sequence; optional task
  link; job states; the death count lives on the job; a taskless job at the cap
  alerts and fails.
- **F5-J2** — runtime and model recorded per attempt.
- **F5-J3** — attempt states `assigned → accepted → running → ended | dead`;
  the daemon fsyncs (job, attempt) before it spawns; results for a non-current
  attempt are recorded, never applied.
- **F5-J4** — the reservation is keyed by (job, attempt) and carries the task
  id (as the glossary, J69).
- **F5-J5** — a reservation on a `suspect` host stays charged until `lost`.
- **F5-J6** — any daemon message is a sign of life; host-loss silence counts
  only the core's uptime since its current boot (as J88); `revoked` host
  state.
- **F5-J7** — `claude-cli` availability = `claude --version` at the start of the
  daemon, and again while it is not available (§1.5), 2.1.348 or newer (J103); no
  auth probe.
- **F5-J8** — placement rule (most free cores, ties by host id; tier mapping
  order) and the content of the dispatch transaction with an outbox entry.
- **F5-J9** — result schemas: envelope, per-kind payloads, investigator modes,
  evidence required per classification.
- **F5-J10** — the message set; per-`boot_id` seq; commit before ack; per-host
  `cmd_seq`; every heartbeat recorded; stale epoch refused.
- **F5-J11** — secrets never in the spool or events; credential helper on the
  daemon socket.
- **F5-J12** — `core-restart` deaths do not count (J78); v1 adoption rule.
- **F5-J13** — the head-sha fence uses the daemon's `git ls-remote`
  attestation and is the guarantee; token revocation on attempt end is best
  effort.
- **F5-J14** — kill grace 30 s.
- **F5-J15** — read-only jobs get `contents:read`; token refresh before each
  push, and whenever under 10 min remain (the permissions themselves are confirmed,
  decision D).
- **F5-J16** — one worktree per attempt on `task/<task_id>`, starting from the
  branch's remote head.
- **F5-J17** — `claude -p` results come from `structured_output`, with
  `submit_result` left out of its MCP config; local validation in the daemon;
  `brief_update` answers `accepted, pending` while the stream is down.
- **F5-J18** — `claude -p` tool profiles, **revised 2026-12-20** after the
  setup checks: `--tools` sets the built-in set, `--allowedTools` only
  pre-approves, unwanted MCP tools are denied by pattern, and read-only `Bash`
  always runs, so a profile is no read boundary; the resolved binary is
  exec'd; no `--max-budget-usd`.
- **F5-J19** — usage limits recognised only from captured fixture shapes.
- **F5-J20** — OpenCode adapter details (endpoint pinning, first valid
  `submit_result` wins, steps cap = TURN_CEILING, permissions).
- **F5-J21** — `outcome: checkpoint` is the only checkpoint signal; there is
  no text marker.
- **F5-J22** — brief keyed by task (else by job; per job in comparison mode,
  J82); `set`/`append`/`replace` ops; prompt rendering is a pure function.
- **F5-J23** — `network` attestation rule; the `cancelled` end. (A daemon
  `Reject` is not a death: J81.)
- **F5-J24** — the usage-feed check of an unrecognised exit: the first probe
  sample after the death, within USAGE_FRESH_MIN, at or above USAGE_STOP_PCT
  (revised for the probe, J97).
- **F5-J25** — the daemon decides the bounded result resume from `Assign`
  limits and reports it.
- **F5-J26** — context tokens as the token measure; TOKEN_BUDGET 250k
  (worker/fixer) and 400k (every kind that writes no branch); TOKEN_CEILING 1.5×.
- **F5-J27** — two-channel checkpoint delivery (input channel + MCP reply
  piggyback).
- **F5-J28** — input vs decision events; the replay test compares recomputed
  decisions; flow 1 events in the same transaction.
- **F5-J29** — the UI layout.
- **F5-J30** (2026-12-22): git's automatic maintenance is off in each worktree and on in
  the mirror, where the fetch runs it.
- **F5-J31** (ended 2026-12-23) — each kind without a task has a rule that appends its
  `job.created` (flow 6 §3.1 for `review`), and no input asks for a job. The event
  `job.requested`, which was the test path until then, is gone from the catalogue. No log of a
  core that ran can hold one, because no command, daemon message or rule ever recorded it: only
  tests did, each in a database of its own. A log with one would not load.
- **F5-J32** — the backoff of a job without a task. Its `death.classified`
  carries `next_attempt_at`; the job of a task leaves the field null, because
  its row's `queued.not_before` holds the time. After a `Reject` (J81) the job
  is a candidate again one tick later. No event carries that time: the fold
  of `attempt.rejected` sets it. A counted reject waits longer (F5-J42).
- **F5-J33** (2026-12-22, replaces the first read-only profile; revised the same
  day after its second review) — a kind that judges a head somebody else wrote
  runs under one rule, `JobKind::judges_a_head`. `review` is the first such kind.
  `exit-check` takes the same property when it is built. The `investigator` of a red pull request does
  not (amended 2026-12-25, F5-J155). The `judge` of a draft and the `investigator` of deaths judge
  no head (F5-J111), and have the same tools.
  - **Tools.** `Read`, `Glob` and `Grep`. No shell, and nothing pre-approved. A
    prefix rule on a shell command is no boundary: `git log --output=<file>` passed
    the first profile and wrote files. Under `dontAsk` a read inside the working
    directory needs no approval and a read outside it is denied.
  - **The commit, not a branch.** The `Assign` names the commit and no branch
    (`Worktree.judged_head`), so no branch on the remote can stand in for the head.
  - **The directory.** The daemon makes `<job_id>/a<n>` a plain directory (§3.10).
    `head` in it holds the commit, checked out detached. `base.diff` is the diff
    of the commit against its merge base with the integration branch. The runtime
    starts in `<job_id>/a<n>`, which is no repository. The run cannot ask git for
    the diff, so the daemon supplies it.
  - **A repository of its own.** A run with a shell shares the mirror, and can
    leave a replace ref, an `info/attributes` file, a filter or a hook in it. A
    worktree of the mirror obeys all four. The run can also write the mirror's objects
    and move the mirror's integration branch to the head, which empties the diff.
    So `head` is no worktree of the mirror and takes nothing from it. It is a new
    repository, and one fetch by URL brings the commit and the integration branch
    from the remote (F5-J39). The command line names the URL and the credential
    helper, so the repository keeps neither. A placement without a diff is refused
    (F5-J40).
  - **The daemon's git**, for the fetch, the checkout, the merge base and the diff,
    reads one config: that repository's own, which holds what `git init` writes. It
    reads no config of the user or of the system (`GIT_CONFIG_GLOBAL` and
    `GIT_CONFIG_SYSTEM` are `/dev/null`), no template directory, no attributes of
    the commit (`--attr-source` names the empty tree) and no attributes file of
    the user. So no filter, hook, file monitor, external diff or text conversion
    runs, and no attribute changes a checked-out file or hides the diff of a
    file. A test fails when any one of these five is removed. A URL that the user's
    config rewrites, and a proxy or a CA that it names, do not act on the fetch
    either. Git gets no home directory, so no login of the user's `~/.netrc` goes to the
    remote. The head's `.gitmodules` cannot leave the change of a submodule out of
    the diff (`--ignore-submodules=none`).
  - **The prompt.** The CLI reads the file that an `@path` in a prompt names. It
    does so without a tool call, and for a path outside the run's directory, which
    the `Read` tool refuses. So no prompt of such a run holds text that somebody
    else wrote. The core's prompt holds the core's own words, the PR number, the
    name the operator enrolled the repo under, and the commit id, which the daemon
    holds to hex digits. It does not name the integration branch, whose name may
    start with `@`. Why the last attempt failed (F5-J36) is the file
    `last-failure.txt` beside `base.diff`, and the prompt names that file. The
    daemon's resume line (§7.4) names the same file, which then holds the errors
    of the run's result. The CLI reads nothing for a path that stands in a file.
    A worker's prompt still holds such text (the task's text, its brief, an
    unstick reason, and the errors of §7.4). A worker has a shell, so its prompt
    is no boundary.
  - **What the reviewer is told.** `Grep` skips every file that an ignore file of
    the head names. `Glob` lists such a file and `Read` reads it. The diff has no
    content of a file that git takes for binary, and one NUL byte makes a file
    binary. The prompt says both, and asks for a finding when the diff hides the
    change of a text file.
  - **The runtime** loads no settings file (`--setting-sources ""`), so no hook,
    skill or MCP server of the head. It excludes the head's instruction files at
    every depth and gets no MCP server. It has no `brief_update` tool, since a job
    without a task has no brief (F5-J22 keys a brief by job; that is not built).
  - **Credentials.** The config of `head` names no credential helper. The
    attempt's token serves the daemon's fetch only, and the run has no tool that
    could ask for it.
  - **Checked** with `claude` 2.1.355 on 2026-12-22: a `SessionStart` hook, an MCP
    server, a skill and instruction files in the head, a shell command, and a read
    outside the directory all came to nothing. A path after an `@` in the prompt
    was read, and the same text in `last-failure.txt` was not. `Grep` did not list
    a file that the head's `.gitignore` names, and `Glob` did
    (`fc-daemon/tests/claude_smoke.rs`, ignored by default).
  - **Not covered.** The reviewer still reads the author's text, so the head it
    judges can argue for a `pass`. For a file that git takes for binary the
    reviewer has the new content in `head` and not the old one, so it cannot see
    what changed. The daemon's own environment variables and the files that only
    root writes (`/etc/gitattributes`) still act on the daemon's git: they are the
    operator's. Nothing limits the size of the checkout or of the diff. F5-J41
    limits the time. In the `dev` credential mode the token the daemon
    fetches with has full rights. A kind that must run the head's tests
    (`exit-check`) needs a sandbox, which this rule does not give, and §4.1 still
    lists a read-only `Bash` for `investigator` and `exit-check`. The unit
    that builds each of them settles that. What an attack on a review can still do is
    listed in one place,
    [flow 6 §3.4](flow-06-landing.md#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe).
  - The reservation default is the worker's until the class has measured peaks.
- **F5-J34** — until a `review` job takes the position of its row (F4-J1), it
  sorts by its own `priority` (P1 when it has none) and then by `created_seq`. The
  core creates it with no priority. *Ended 2026-12-24: it takes the place of its row
  (F4-J69), and this holds only for a review without one.*
- **F5-J35** (2026-12-22) — the text of `result.refused.reason` is a recorded
  decision, and replay recomputes it. So the text for a payload never changes. A
  worker result of another kind keeps the skeleton's text, `` unknown variant
  `<kind>`, expected `worker` ``, whatever kinds exist. A result of a later kind is
  refused as `kind "<got>", expected "<kind>"`, then for its schema, then for its
  payload. `tests/refusal_texts.rs` holds the texts, and `tests/stored_v1.rs`
  folds logs that the code of 044e0be recorded (version 1 of the rules, F5-J38). Other stored texts still come
  from serde or from `Debug`: the other fields of a result (`outcome`,
  `hold.reason`, `check.kind`, `verdict`, and the type names `RawEnvelope`,
  `RawPayload`, `RawReview` and `BriefFinal`), `brief.update_refused.errors`, and
  `task.unstick_cancelled.reason`, which holds the `Debug` form of the task's
  state. Tests pin them. A new variant of one of those enums, a new name for one of
  those types or a serde upgrade can change such a text, and the pinning test then
  fails.
- **F5-J36** (2026-12-22) — the relaunch of a job without a task carries
  `last_failure` (§7.1). A task's brief holds the hint. A job without a task has
  no brief, so the job holds it beside its backoff. The `Assign` carries it as
  `Worktree.last_failure`, the daemon writes it to the file `last-failure.txt`,
  and the prompt names that file and holds no word of it (F5-J33).
- **F5-J37** (2026-12-22): the exit of the runtime's own process ends the run's
  stream. The daemon takes what the stdout pipe holds at the exit and reads
  nothing after it (§7.6). The other choice was to read on for a fixed time
  after the exit. That time holds the reservation on every such run, and on a
  slow host it can end before a `result` that is already in the pipe is read.
  What the pipe holds at the exit needs no clock.
  At the exit the daemon also kills the group and every process that carries the
  attempt's marker, so that little of the attempt can run on without a reservation (§7.6 names what can).
- **F5-J38** (2026-12-22, revised 2026-12-23): `core.booted` records the version of the rules.
  The replay check recomputes every part of the log that its own version decided, and folds
  every other part, older or newer (§9). A check that recomputed nothing is `not checked` and
  no pass. So is a check with `--to` whose last input lacks decisions. A separate diff recomputes the log up to the first difference. The other choices
  were to keep every old rule in the code for ever, or to drop the old logs. The first form of
  this judgment recomputed only what followed the last older boot, and refused a log with a
  newer one. Then one start of a stale binary took everything before it out of the check for
  good, and no release could check its own part after an upgrade.
  A rollback to an older release is legitimate, so the core does not refuse at boot a log that
  newer rules decided in part. It does stop when it has to read an event that it does not know.
  It narrows two judgments. The replay test of F5-J28 recomputes only the parts of its own
  version. A stored text that F5-J35 fixes may change when the version is raised.

The next eight are of 2026-12-23, for the `review` job.

- **F5-J39** (revises F5-J33): a judged commit and its base are fetched from GitHub by URL,
  into the run's own repository. A worker can write the mirror's refs, config and objects, and
  a review of a changed mirror read an empty diff (issue 36). Rejected: the mirror's objects
  with a base from `git ls-remote`, because a worker can write the objects too, the mirror's
  lock stays, and a head without a branch still fails. The price is a full fetch for each
  attempt: 1.0 s and 1.6 MB for factory-core (measured 2026-12-23).
- **F5-J40**: an empty diff is rejected. Rejected: a review that says so, because a `pass` on
  nothing looks like a review.
- **F5-J41**: a placement of a judged head may take 5 min. Rejected: START_DEADLINE alone,
  because it ends the attempt as `runtime-dropped`, which is not counted, and leaves the git
  processes running. `judged_placement_s` is from 1 to 500, and the daemon does not start with
  another value. Of the 100 s up to START_DEADLINE (600 s), 40 s are for the wait for an earlier attempt,
  which comes before the placement (F6-J151). The other 60 s are for the 10 s that the daemon waits
  for the git processes it killed, for the removal of the directory and for the way to the
  core. Rejected: a limit on the size, because a large diff can be right.
- **F5-J42** (narrows J81; [07-open-questions.md](../07-open-questions.md#the-review-job-before-the-code-2026-12-23)
  names the confirmed rule it touches): the rejects of a job without a task that count, and the
  end at the fifth. Rejected: a reject reason that ends the job at once, because the daemon
  cannot tell a head that is gone from an outage. Rejected: the same for a task's row, which
  has other exits and is a change of its own.
- **F5-J43** (the refusal text is hard to reverse once a log holds it): at most 50 findings.
  Rejected: no limit, because the list goes into every later `Assign`. Rejected: the refusal
  alone, without `maxItems` in the schema, because the run would learn the limit by a death.
- **F5-J50** (2026-12-23; the refusal text is hard to reverse once a log holds it): each text of a
  review payload has a limit, 500 characters for a path or an id and 2,000 for the rest. The last
  verdict goes into the `Assign` of the next review, and a gRPC message may have 4 MiB. 50
  findings at the limit are 325,000 characters. That is 1.3 MB if each takes 4 bytes, 2 MB if each
  is a control character that JSON escapes, and 3.3 MB in the worst escaping of a quoted string
  (§5.6). The limit is set while no log holds the result of a review, because a lower one later
  would make an old result unreadable. Rejected: to cut a long text, because the record would then
  hold something that the reviewer did not write. Rejected: a limit on the whole result, because
  the run could not learn it from the schema.
- **F5-J44** (corrects §5.6 and flow 6 §3.1, which put the verdict in the prompt): the last
  verdict reaches the reviewer as a file. Only a daemon whose `protocol_minor` says that it
  fetches from GitHub and writes the files gets the job.
  Rejected: the prompt, because the CLI reads the file that an `@path` in a prompt names
  (F5-J33). Rejected: an older daemon with the file left out, because every result of that run
  would be refused, and each refusal counts.
- **F5-J45**: the reviewer gets the task's title and text, as a file. Rejected: the diff alone,
  which cannot show that the change is not what was asked for.
- **F5-J46** (the refusal texts, `repeats_unknown`, the cut at 80 and the schema id are hard
  to reverse once a log holds them): what `fixed` means, `repeats`, and which slips are
  ignored. Rejected: a refusal for an unknown id, for a double entry or for an answer to no
  verdict, because each costs a paid review and three of them end the job. Rejected: the new
  id `review/2`, because no old result becomes unreadable. Rejected: "must be in `findings`
  again" as it stood, because nothing can match two free texts. Rejected: to ask only for the
  verdict `block` when an old finding is open. A review that blocks on something new and
  forgets the old finding would pass that check, and the review after it would never hear of
  the old one.

- **F5-J47** (2026-12-23): the `Kill` of a stray is owed in the outbox until its `CmdAck`,
  the end of the attempt, or the loss of the host (§3.2). It was sent once, when its
  decision was recorded, so a session that ended in between never sent it. The `CmdAck` names
  only a number, and commands are not events, so `host.cmd_acked` v2 carries the attempt.
  The other choice was to record each command with its `cmd_seq`. That is an event for every
  command, for the sake of one. Every report of a stray still has its own
  `attempt.kill_ordered`, so a log recorded before this replays as it was.
- **F5-J48** (2026-12-23, after the review of the pull request that built F5-J39): a head with
  more than one merge base with the integration branch is not reviewed. Two merges of the same
  two commits give two bases. `git merge-base` then names one of them, and the diff from it
  can leave out that landing the head reverts code of the integration branch. The author picks
  the history, so the author picks what is left out. It needs a merge commit with two parents
  on the integration branch. Rejected: a diff from each base, because the reviewer would have
  to work out which part of which diff lands. Rejected: a diff against the tip of the
  integration branch, because it shows as reverted all that landed since the head began.
  Rejected: the merge that git makes of the two, because it can have conflicts.
  **What happens to the job:** each refusal is a counted reject with its own `host-rejected`
  alert. The alert names the job and `worktree-failed`; the daemon's text is in
  `attempt.rejected`. After the fifth, about 3 h after the first, the job is `failed` and
  `subject-job-failed` names it (§7.1, F5-J42). No run is started or paid for. While the head
  stays and still needs a review, a new job follows 6 h later
  ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), condition 7), so the alert comes
  again about every 9 h. A new head ends that.
- **F5-J49** (2026-12-23): the first end that a daemon reports for an attempt counts. A `Death`
  can wait up to 20 min for the usage feed (§7.2), and the attempt is live until then. A
  `Result` in that time is recorded and changes nothing. It does not end the job, and a
  `review` leaves no verdict. A `Result` that comes before the `Death` is applied, also when
  the core has ordered the kill ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe)). This
  holds for every kind of job: a `finish` that comes too late opens no PR, and the task relaunches.
  Rejected: to apply the later result, because a run that was reported dead would then give a
  verdict.
- **F5-J51** (2026-12-23): the git processes that place a judged head carry `FC_ATTEMPT`.
  Rejected: their process groups in the ledger, because a group id can belong to a stranger
  after a restart of the machine, and each git command would write the ledger. The placement of
  a worktree keeps its git processes unmarked: they write the mirror, which all attempts share.
- **F5-J52** (2026-12-23, issue 35): the 10 s end the daemon's wait for the looks, not the
  looks: a read of `/proc` that hangs cannot be stopped. The looks go on and kill what they
  find, except that the daemon stops those of a run before it starts the run's result
  resume. The looks hold one lock over each kill, and the stop takes the same lock, so no
  kill lands after it. Rejected: a stop at the end of every wait, because after the last run
  and for an attempt from before a restart nothing has to live, and a marked process would
  live on that the looks can still end. Rejected: a flag that a look reads before each kill,
  because the resume can start between the read and the kill. Rejected: a marker of its own
  for each run, because the kill of an attempt from before a restart has to find them all.
- **F5-J53** (2026-12-23; issue 56): the size of a message of the link (§3.2, §7.4). A `Result`
  of 5.4 MB ended every session of its host, and the attempts of that host ended as lost. The
  daemon's spool is where a message is made to fit, because only the daemon can name the
  message: it does so when it takes a message and when it loads one, which covers a spool from
  before the rule under any core. The core reads 16 MiB and applies the same rule, which
  covers a daemon from before the rule under a new core. A result is refused to its run and
  not cut, a `BriefUpdate` likewise while its run waits, and any other text is cut with a note.
  No event, rule or state changes: the core records a message that was made to fit as the
  event it now is. Rejected: a higher limit alone, because any limit can be passed and the
  message then blocks again. Rejected: the core guessing the stuck message from the cursors
  of the `Register` and acking it, because a wrong guess drops a message that nobody read.
  Rejected: to cut a result or the value of a brief update into shorter JSON, because the
  record would hold something that the run did not write (as F5-J50). Rejected: a new message
  kind for what was left out, because a core without it reads a message without a body in
  the same way. Rejected: no limit on what the core reads, because gRPC reserves the bytes a
  frame announces before they arrive. A `boot_id` has at most 128 bytes, because the store
  indexes the key that holds it. Open, and without an alert: a command over MESSAGE_MAX, a
  daemon without the rule that holds a message over MESSAGE_MAX, and a message that does not
  decode.
- **F5-J54** (2026-12-23): only an `attempt.accepted` ends a row of counted rejects. Rejected:
  a reject that does not count ends it too, because a host that is full between two failed
  placements would then keep a job alive that no host can run. Rejected: a death ends it,
  because an attempt that dies before its accept has shown nothing about the placement.
- **F5-J55** (2026-12-23, issue 64): KILL_DEADLINE (5 min) after the order of a kill, the core
  classifies the death of a `running` attempt on an online host itself, and keeps the
  reservation charged until the daemon says that the run is over (§7.7). The alert
  `kill-unanswered` names the host for as long. 5 min is five times what a daemon needs
  (§7.6) and half of HOST_LOST_MIN. Rejected: the death with its release at the deadline,
  which issue 64 proposed. The run may still live, and the reservation is all that keeps the
  core from placing more on the host than it has room for. Whether to give the room up after
  some longer time is the operator's call and is open. Rejected: the alert alone, with the
  attempt left `running`. The row, and every later head of a review's pull request, would
  wait for a person, while what protects the branch holds without the daemon's answer
  (F5-J56). Rejected: ending the host's session at the deadline so that its `Register`
  decides. A `Register` that reports the run releases its reservation at once (§3.5), which
  is the first rejected design by another road.
- **F5-J56** (2026-12-23): after a death at the kill deadline the job goes on, also on the same
  host. What a run that still lives can do is bounded by its own worktree, by the revoked
  token with no refresh, and by the head-sha fence (F5-J13), which is the guarantee. No lease
  guards the push itself: the old run can move the branch until its token ends. This is the
  position of the zombie of a lost host (§3.6), and the design accepted it there. The fence
  holds only because an attempt speaks for no head but its own (F5-J60). It guards the arm. What is
  pushed after the arm can land before the next poll on a repo that does not require `review`.
- **F5-J57** (2026-12-23): the kill deadline counts from the order, from no earlier than the
  core's boot and the time since when the host is online without a break
  (`Host.online_since`). Rejected: from the opening of the session, as START_DEADLINE
  counts. A host that registers every second moves that for ever (issue 59), and a `Register`
  already ends every attempt but one that the daemon reports finished. Rejected: no new
  time for a host that was `suspect`. A `Result` in its spool would then arrive after the
  death and be lost. A return of the host counts as no later than HOST_LOST_MIN after the
  order or the boot. Rejected: no bound. A host with one heartbeat every 45 s is `suspect`
  and `online` in turns, is never lost, and would hold the deadline off for ever.
- **F5-J58** (2026-12-23): the core sends no second `Kill` before it gives up, because the
  outbox and the session already send the one that is owed to every new session (§3.2,
  F5-J10), and a second one in the same session changes nothing at the daemon. The
  reservation of a death at the kill deadline is released on a `Death` or `Result` from the
  host, or on a `Register` that does not report the run. Rejected: a release on any
  `Register`. One that still reports the run says that it lives.
- **F5-J59** (2026-12-23): the core classifies a death at the kill deadline as the report that
  the daemon makes for the kill's reason, timed at the order, through the same rule as a
  reported death. Rejected: `unknown` for every such death, because the reason is the core's
  own and a `cancelled` or a `usage-limit` kill would then count against its job. Rejected:
  `runtime-dropped`, as the start deadline has it. That run never started. This one ran, and
  a hung or over-budget run counts (§7.3).
- **F5-J60** (2026-12-23): an attempt speaks for the head that its result names, or for the
  head that it started from when its `finish` names no branch and the daemon reads that same
  head after the run (§3.7). No other read of the daemon becomes its `reported_head_sha`. A
  `finish` with no branch on a row with a PR, whose branch moved or was not read, is refused
  as `unattested-head` (§5.2). F5-J83 decides the same `finish` on a row with no open PR. Before, the daemon's read after any `finish`
  was the attempt's word. A run that outlived its attempt (§7.7, §3.6) could push while the relaunch worked,
  the relaunch could end with `{"outcome": "finish"}`, and the core armed the pushed head when
  it was green. Rejected: recording no head and applying the result. The PR would then wait
  at a head that nobody speaks for, with no alert. Rejected: an alert for such a head. The
  refusal already ends in a relaunch that looks at the head, or in `relaunch-cap`. Rejected:
  taking the head that the PR had before the attempt. The worktree is made from the remote
  branch, and `Started.base_sha` is what the daemon made it from.
- **F5-J61** (2026-12-23): while the reservation of a death at the kill deadline is charged,
  no cleanup is requested from that host for the attempt's task or job (§7.7). Rejected:
  requesting it at the end of the task or job as always. The daemon keeps a directory with
  a live process, a task's cleanup is requested once, and `cleanup-kept` would then stand
  after the run is long over.
- **F5-J62** (2026-12-23, issue 85; extends J111): a host that is online and never starts a job
  gets one `start-deadline` alert for it, and the fifth missed start in a row ends a job without
  a task as `failed` (§7.5). Before, each attempt raised an alert, one every 10 min, and such a
  job never ended. The limit and the waits are those of the counted rejects (REJECTS_MAX,
  F5-J42), because both say that no host would start the job. Rejected: a relaunch at once,
  because a host that is stuck for 50 min would then cost a review 6 h. A missed start is no
  counted death: no run was paid for, and six counted deaths would end the reviews of a head
  whose only fault is its host. So nothing ends the reviews of such a head for good. Each costs
  50 min of a reservation and no usage, and they come 6 h apart. A person hears of it all the
  time: `start-deadline` names the host until it starts that runtime again (F6-J58), and
  `subject-job-failed` stands between two of them. Rejected: the same end for a task, whose row
  would then wait `blocked` for the driver. G12 is confirmed and says "an alert, never a stop",
  so that is a question for the user
  ([07-open-questions.md](../07-open-questions.md#the-review-job-before-the-code-2026-12-23)).
  Rejected: a limit per head, because the head would stay without a verdict when the host is
  well again. Rejected: another host after a missed start, because the placement would need a
  memory of hosts, and with one host it changes nothing.
- **F5-J63** (2026-12-23): an attempt that waits for its token is no missed start, and its alert
  names the token. No `Assign` goes out before the token, so the core asked the host nothing. An
  outage of GitHub of an hour would otherwise fail every review that is launched in it. The alert
  is `effect-failing` on the job, from the first start deadline without a token until the next
  token. The rule of 15 min ([flow 6 §6.1](flow-06-landing.md#61-effects-that-keep-failing-s))
  cannot raise it: each attempt is another mint, and it ends after 10 min. A token can come
  after its attempt has ended, when GitHub answers late. The state then keeps that mint as
  pending for good, which says that no host was asked. Rejected: `start-deadline`, which blames
  the host.
- **F5-J65** (2026-12-23): the title and the text of a task have at most 256,000 bytes together,
  the number of F6-J57, and `core task add` refuses more. Rejected: to cut the text in `task.txt`,
  because the reviewer would then miss what was asked for and call it left out. Rejected: to
  refuse a result for a long follow-up, because that throws a paid run away and the limit on the
  result holds it already. A task that a log already holds keeps its text: gRPC read at most
  4 MiB from the CLI, so its `Assign` fits too.
- **F5-J66** (2026-12-23): a mark before each line of somebody else's text in the two files of a
  review. Rejected: JSON, because it puts a text of 2,000 characters and its escapes on one line,
  and the end of a long line may not be shown to the run. Rejected: a line of the core after the
  text, because the text can hold the same line. `last-failure.txt` has no mark: it is one report,
  and nothing of the core follows in it.
- **F5-J67** (2026-12-23): an `assigned` review ends uncounted when its host registers with a
  daemon that cannot place it. An older core placed it, or the daemon was replaced by an older
  one. Rejected: to send the `Assign` again, because the run would be paid for and its result
  refused.
- **F5-J75** (2026-12-23, issue 99; extends J110): every run and the usage probe start without
  the user's auto-memory, and the probe without the MCP servers of the user and of the account.
  A note in the memory could steer a worker or a verdict, the log would not show it, and the
  same task could end differently on another machine. The switch is an environment variable
  that stands in the `env` block of `--settings`. There it wins over the settings of the target
  repo and over a variable that the probe inherits from the daemon, and one text serves the
  runs and the probe. Rejected: `autoMemoryEnabled: false`, because the variable in a repo's
  own `env` block would win over it. Rejected: the variable in the process environment only,
  because an `env` block replaces it. The probe held the tools of the account's MCP servers in
  the live trial, because `--tools ""` removes only the built-in tools. It now has
  `--strict-mcp-config`, as the runs do.
- **F5-J76** (2026-12-23, issue 99): the email address of the login stays in the context of a
  run. `claude` adds it by itself, and the docs name no setting, variable or flag that leaves it
  out. `IS_DEMO` hides it from the header and from `/status`, and the docs say nothing of the
  context. Why it is accepted: a worker runs as the user, so it can read the address from the
  user's files and from git anyway. A review has no tool that sends anything, and the status
  that the core posts for it holds the core's own words (F6-J28). What stays possible is a
  worker that writes the address into a commit or into the text of its PR. The live trial had no
  such case (checked: commits, diffs and descriptions, issue 99). Rejected: an API key in place
  of the login, because the factory runs on the subscription. An ignored test names the sources
  of a real run and fails when `claude` adds one or drops this one.
- **F5-J77** (2026-12-23, issue 100; extends J97): the probe's session ends with a daemon that
  stops on purpose, and its tmux socket is in `state_dir`. The flow said that the daemon owns
  the session, and nothing about its end. Under systemd the stop of the unit ends the session
  anyway ([flow 8 §1](flow-08-recovery.md#1-where-the-parts-run-mwe)), but a daemon that was started by hand left a
  logged-in `claude` behind. The socket was named after the host, so the second daemon with that
  name killed the probe of the first. Rejected: to take over a session that a crash left,
  because its settings and its `claude` can be those of an older daemon. Rejected: a `stop` of
  `tools/dev-live.sh` that ends the session, because every other way to stop the daemon would
  still leave it. A run in progress is not ended by the stop. The next start reports it, and
  the core has it killed (§3.5).
  A signal that comes before the daemon links ends the process at once, because no probe runs
  yet and the start can hang. The config refuses a `state_dir` that makes the path of a socket
  longer than the 107 bytes that Linux takes. **At the upgrade** from a daemon without this
  rule, end its session once by hand: `tmux -L fc-probe-<host> kill-server`. The new daemon
  looks only in its `state_dir` and does not find it.
- **F5-J78** (2026-12-23; extends J97): the keys for the trust dialog wait for what the pane
  shows. Before, Enter followed the arrow after 300 ms. On a real `claude`, an Enter at
  "No, exit" ended the session within 200 ms, and the probe reported only at its next interval
  that the session was gone. A `claude` that has painted the dialog and does not read its keys
  yet can miss the arrow. Rejected: a longer fixed wait, because a loaded machine outlasts it.
  Rejected: to write the trust into `~/.claude.json`, because that file is the user's.
- **F5-J79** (2026-12-24, issue 104; extends F5-J78): the sign of the prompt is the probe's own
  status line. Before, any text without the title of the trust dialog counted as the prompt, so
  the probe typed `/clear` and Enter into a dialog with another title. The text of the line comes
  from the daemon, so an update of `claude` does not change it. Without a status line there is no
  `usage.json` and no sample, so a prompt that lacks it is of no use to the probe. `claude`
  2.1.355 painted it 0.1 s after the prompt and not with the trust dialog (recorded, 2026-12-24).
  Rejected: the `❯` of the prompt, because the dialogs mark the selected answer with it.
  Rejected: the header or the line with the mode, because their words are those of `claude` and
  change with it. Rejected: the text of the unknown screen in the report, because it can name the
  account; the report says how to look at the session instead.
  Open: an unknown dialog that shows together with the status line, or that appears later in a
  running session, still gets the keys. Neither was seen with 2.1.355.
- **F5-J80** (2026-12-24, issue 75): the read of the remote head after a run has three tries with a
  limit on each, and then the result goes out without a head (§3.7). Before, a remote that hung
  held the run and its reservation for ever, and the daemon answered no `Kill` for it. The git
  processes of the read carry `FC_ATTEMPT` (§7.6), so the next daemon ends those that outlive this
  one. The limit is longer than the 20 s for which the credential helper waits for a token. Three
  tries of 60 s end before KILL_DEADLINE. Rejected: a death `network` after the last try, because
  it would throw away a result that was paid for. Rejected: a death
  with the kill's cause when a `Kill` comes during the read, for the same reason. F5-J83 is
  the rule for a read that failed when the result names no branch.
  Open: the git calls that place a worker's worktree have no limit. A fetch that hangs also holds
  the lock of the mirror, so no other worker of that repo is placed until the daemon restarts.
  The git calls of a task's cleanup have none either, and one that hangs holds up every later
  cleanup of the daemon.
- **F5-J81** (2026-12-24, issue 66): a leftover process without a readable marker is found by its
  place below the runtime (§7.6), which a process cannot hide or change. A process between the
  daemon and the runtime is the child subreaper. It waits for what it is given, and at the end of
  the run it kills its children until it has none. It kills no other process, so never one that the
  user or another daemon started elsewhere. The price is one more process per run. The behaviour
  that changes: a process that a run started with a cleaned environment, and a runtime of a daemon
  that a run started, used to live on, and now end with the run. Checked with `claude mcp serve`
  2.1.355 below `exec`: the self-test of `scripts/check.sh` passed 6 times of 6, and orphans were
  waited for. Not checked with a full run of `claude`.
  Rejected: the runtime itself as the subreaper. `claude` 2.1.355 never waits for a process that it was
  given (seen with `claude mcp serve`), so each stayed a zombie, and a shell in the run that asked with `kill -0` was told that it
  lived (the self-test of `scripts/check.sh` failed on that).
  Rejected: a cgroup per run. It would miss nothing, but the daemon may make one only where its
  unit has `Delegate=`, and a daemon that was started by hand may not (checked in WSL). Rejected:
  the session or the process group, because `setsid` changes both. Rejected: every unmarked
  process that started during the run, because the user starts processes too. Rejected: the daemon
  itself as the subreaper. With two runs at a time it could not tell whose process it was given.
- **F5-J82** (2026-12-24; extends F5-J78): the wait for the prompt of the probe's `claude` is a
  setting, `probe.start_wait_s`. The default stays 30 s. The tests of a failed start use 5 s. A test
  that sits out 30 s fails as late as a test that ran out of time, and the mutants gate cannot tell
  the two apart. The limit of 10 min is half the time after which the core takes the usage numbers
  for too old.
- **F5-J83** (2026-12-24, issues 79 and 116; extends F5-J60 and F5-J80): a `finish` that names no
  branch closes a row with no open PR only when nothing is left on the row's branch. The core reads
  that at GitHub itself, unless the daemon said that the branch is not there, or saw a push during
  the run (§5.2). Before, two results closed the row with its work on a branch, with no pull
  request and no alert. In the first,
  an earlier attempt had pushed the work, and the last one added nothing and so named no branch. In
  the second, the read of the daemon failed three times, and the core took that for "nothing was
  pushed". Both came from one cause: the core closed the row on the word of the run, and asked
  nobody who knows. GitHub that is away for some minutes costs those minutes and no person.
  Rejected: the core asks the daemon to read again. The host may be gone, it needs a new message and
  a `protocol_minor`, and the daemon would ask the same GitHub. Rejected: the daemon compares the
  branch with its base. An older daemon would not, and the read can fail in the same way. Rejected:
  a field that says that the read failed. An older daemon would not set it, and its silence would
  read as "nothing was pushed". Rejected: refuse the result when the branch holds the work of an
  earlier attempt. The next run finds the same branch and gives the same answer, up to
  `relaunch-cap`. Rejected: an alert or a question at once, because most such outages end by
  themselves. Rejected: a result whose read was given up waits for `core effect retry`. It would
  keep its slot, and neither `unstick` nor `drop` would take the row.
  A `finish-needs-decision` closes its row too, and its follow-up is told where the work is. Before,
  it got the same text and no word of the branch, and began again.
  Open: `hold` does not look at the branch. `not-reproducible` leaves the row `blocked` and
  `duplicate` leaves it `dropped`, with pushed work on the branch and no alert that says so.
  Open: when the read of the daemon failed, GitHub may not show the push of that run to the core
  yet, and the row then closes as before. The tries of the daemon take some seconds, which makes it
  unlikely; how long GitHub can take was not measured. The daemon could report
  `refs/remotes/origin/<branch>` with a failed read: a push from the worktree moves that ref, so it
  is the last head that the daemon knows, and the core could refuse on it as on a head that was read.
  Open: a result that names a branch, or that ends a row with an open PR, is still refused when the
  read of the daemon failed. That loses nothing, and costs a counted relaunch. Open: a result that
  waits keeps its host slot and its reservation. Open: commits that undo each other are work too,
  so they get a pull request with an empty diff.
- **F5-J90** (2026-12-24, issue 62): one bad message of a daemon is refused and acked, and never
  ends the core or stops a start from the log (§3.2). Before, a value of 127 levels was recorded and
  could not be read back, a `seq` over 2^63 - 1 made a key that the next `Register` could not count,
  and an extreme `ts_host` overflowed. The limit is 64 levels, far over any schema of §5 and half of
  what the parser reads. A `Result` over it is a death and no refusal, as in F5-J53: the attempt has
  its end, and the next one reads why. A log from before the limit is read as it is.
  The review of the fix found two more such inputs. The largest double came back from the store with
  309 digits, which the parser took for out of range. A `Register` of 6 MB with 3,000,000 empty
  runtimes passed a limit of the store. A heartbeat with 500,000 made each commit take 25 s and more.
  Rejected: to refuse a double outside a range of our own, because a log can hold one already.
  Rejected: a limit on the bytes alone, because an empty entry takes 90 times as many in the store.
  Rejected: a repair of the log, because it is append-only. Rejected: to skip an event that cannot be read,
  because a replay would then reach another state. Rejected: to refuse a `Register` whose spool or
  finished attempts name a `seq` over the range. The core only compares those, and the host would
  never come back.
  Open: a refused `Register` is told to the daemon and is not in the log of the core.
  Open: the alerts of refusals have no end of their own, and after the tenth of a host a new kind
  of refusal is in the log only.
- **F5-J91** (2026-12-24, issue 59; narrows J111): registrations without a heartbeat between them
  are the sign of sessions that do not last (§3.2), and the opening of a session holds the start
  deadline off by at most HOST_LOST_MIN (§7.5). Before, 41 registrations in 45 s raised nothing, and
  each one moved the deadline. The clamp is the one of F5-J57. Rejected: a count of registrations
  alone, because a poor network would raise it. Rejected: progress of the acked `seq`, because an
  idle host has none to make. Rejected: the deadline from the `Accept` or the dispatch alone, because
  a daemon that restarts for an update would lose the time that its new session needs.
  Rejected: to make such a host `suspect`, because its other runs may be healthy.
- **F5-J92** (2026-12-24, issue 59): a brief has at most 256,000 bytes of what jobs write (§6), the
  limit of the text of a task (F5-J65). Before, 17 updates of 1 MiB made an `Assign` over MESSAGE_MAX,
  which no daemon reads. Texts of a daemon that the core keeps in a brief, such as a path or the
  errors of a result, have only the limit of a message. So the prompt cuts the whole brief at 1 MiB
  as well, and the longest prompt of a worker is about 1.8 MB. Rejected: to refuse a result
  whose `brief_final` is too long, because the run is paid for. Rejected: to leave out the whole
  `brief_final`, because the next run would go on from the `next_step` before it. Rejected: to cut
  the oldest entries, because a dead end that is gone is tried again, and nobody is told. The limit
  holds from rules version 27. An update that an older core accepted stays when its log is rebuilt.
  J13 says that an over-long brief is a warning and no refusal, and the user confirmed that. This
  limit is a technical exception to it, far over the 40 lines that J13 is about. The user may change it.
- **F5-J93** (2026-12-24, issue 62): what a daemon measures is held to what can be. The size
  of a class is at most the whole of a host under its load ceiling (§1.3), and a reset of a usage
  window at most the length of that window from now (flow 4 §5). The reset of a limit counts for at most
  7 days. Before, one sample without a bound sized a class so that it fit no host, and one reset
  centuries ahead stopped a pool until then. No operator command ends either. A real reset is never
  further away. Rejected: to cut the sample when it comes. The free
  disk of a host goes down as it works, so a class that filled one would not fit it after the next
  `Register`. Rejected: to cut the size to any host, because a run would then start on a full disk.
  Too little disk fails a run, and too few cores only slow it, so the disk goes first. A lost host may
  never come back, and the class would wait for it beside an empty one. It still counts when it is
  the only one with room, or a short loss would raise `unfittable`. A host under a STOP counts as
  before: the row waits for the end of the STOP, which it names.
  Rejected: to take such a reset as not known. The pool would then open only after
  a new sample. Rejected: to refuse the message, because the rest of it is good.
- **F5-J100** (2026-12-24): only a job whose result has `outcome: checkpoint` is told to hand
  over (§8.2). In the MWE that is the worker. A `review` keeps its turn ceiling, and is killed at
  its token ceiling. Rejected: to tell a review to give its verdict now, because that asks for a
  verdict on a head that it has not read. Rejected: a checkpoint in `review/1`, because a review
  has no brief, and the next one would start from nothing.
- **F5-J101** (2026-12-24): the core tells only a run that it can reach in this boot and that is
  not ending (§8.2). A restart of the core ends its runs anyway (§3.5). Rejected: to decide it for
  every live attempt, because a directive to a run that ends would stand in the log for nothing.
- **F5-J102** (2026-12-24): the core owes the directive until `directive.delivered`, and the daemon
  writes one per run (§8.2). Rejected: to send it once and forget it, because it can be lost with the
  stream. Rejected: a delivery report for channel 2, because the daemon does not know whether the
  run read the reply. One text that names both is enough.
- **F5-J103** (2026-12-24): the daemon ends a run that had a directive once a `result` is in, and
  no output after that one counts (§8.2). A new turn could push a commit after the `finish`, and
  it could have 150 more turns. For a run that was not told, the last `result` with an output
  counts, as before: its background command can end after the first one, and it then
  pushes and returns the new head. A kill that comes after a valid `result` does not
  undo it (§3.8). One case still loses a `finish`: a run that was not told returns it, pushes in a
  background turn, and the usage limit then kills it before the next `result`. The head has moved
  since the `finish`, so the core refuses that `result`, and the death counts. Rejected: to trust
  the text alone, which says that nothing changes then. Rejected: to end every run at its first
  `result`, and to keep the first one of every run, because both lose the work of that background
  turn: the branch then has another head than the `result`, and the core refuses it. Rejected: a
  kill that wins over a `result`, because the next run would do the work again.
- **F5-J104** (2026-12-24): a run past its budget that returns a valid `finish` has finished (§8.2).
  §8.2 said that a run which ends past budget without `outcome: checkpoint` dies. It means a run
  that a ceiling ends. Rejected: to count that `finish` as a death, because the work is done and
  the next run would do it again.
- **F5-J105** (2026-12-24): the fifth handover of a job raises the alert `handovers`, and nothing
  stops the job (§8.2). The number is that of `infra-requeues` (§7.1). It counts the handovers of the
  job, in a row or not. The alert reports one occurrence and stays, as `infra-requeues` does. It
  names the STOP on the class of the task and help on its branch before `core task drop`, because
  only the drop is final. The scope is one single-quoted word of a shell, because a run can choose
  the area and a person pastes the command. It does not name `core task unstick`, which refuses a
  row that is queued or runs without a stuck pull request (J98). Rejected: a cap that blocks the row,
  because a handover does not count (flow 1 refusal 10, confirmed as J13). Whether there should be
  one is a [question for the user](#12-open-questions). Rejected: an alert at each handover from
  the fifth on, because they all say the same. Rejected: an alert only when the branch
  does not move, because a task can push without end and never finish.
- **F5-J106** (2026-12-24): a `new-session` that tmux refuses is tried 5 times, 200 ms apart, and the
  last error is reported (§1.6). A tmux server exits with its last session. The probe kills the old
  session and starts the new one right after it, so that call can reach the server while it exits,
  and fails with "server exited unexpectedly". The daemon dropped that error, and the host had no
  probe until the next look, 10 min later. Rejected: to wait for the end of the server, because tmux
  gives no sign of it, and a server that stays for another session has no end. Rejected: to leave
  the old session until the new one runs, because both have the same name and the same folder.
- **F5-J110** (2026-12-24): every worktree of the mirror that holds a branch lets go of it before a new
  attempt gets it, and a running attempt there is an error (§3.10). Before, the daemon looked only
  in the directory of the attempt's own row, so a fix row (J79) was rejected on the host that had
  the worktree of the row it repairs. A detach that failed was ignored. It now rejects the placement
  with git's own words. This narrows F6-J151: a worker's attempt no longer
  starts beside an earlier one that outlasted its 40 s. It is rejected and tried again, because two
  runs on one branch overwrite each other's push. Rejected: `git checkout --detach`, which refuses a
  worktree with an unfinished merge. Rejected: `git rebase --quit` and `git bisect reset HEAD`, because
  they lose where the work was, and the second fails on a conflict. Rejected: `git worktree add --force`, because git still refuses
  to move the branch. Rejected: a wait for the attempt that runs there, because the core sends no
  second attempt to a branch that a live one holds, and only a run that it has given up can be
  there. Rejected: a look for processes in the worktree in place of the ledger, because an attempt
  has none before its runtime starts.
- **F5-J111** (2026-12-24, extends F5-J39): a job that judges no head names a branch, and the daemon
  checks out its head on the remote and says which commit that was (§3.10). It takes `protocol_minor`
  3. Rejected: the core asks GitHub for the commit first, because a read it does not record is an
  input it must not use (J127). Rejected: a worktree of the mirror, because a run with a shell can
  change what the mirror holds (F5-J39). Rejected: the integration branch when the named one is gone,
  because the prompt would name a branch that the run did not read, and nobody would be told.
  Rejected: the whole history, because a run without a shell cannot read it.
- **F5-J112** (2026-12-24): the files beside such a checkout are a list, held to one rule for names
  and sizes (§3.10). Rejected: a field for each text, as a review has, because every new kind would
  take a new `protocol_minor`. Rejected: any name that is one path segment, because the runtime
  takes instructions from `CLAUDE.md` in its working directory. Rejected: a limit for each file,
  because the sum is what a message and a disk have to hold.
- **F5-J113** (2026-12-24): commits that origin does not have get a ref before a placement moves their
  branch or replaces their worktree, for 30 days (§3.10). In a rebase or a bisect the branch alone
  names them, and git deletes a commit that nothing names. The daemon asks only whether origin has them, also
  when a worktree still names them, because the `HEAD` of that one can move on. Rejected: a ref under
  `refs/worktree/`, because git's maintenance does not see those of another worktree. Rejected: a push to
  origin, because nobody asked for that branch there. Rejected: no end, because every repair would add
  refs for ever.
- **F5-J120** (2026-12-24, [MWE]): the result of a fixer has the outcomes `finish` and `checkpoint`,
  and a `finish` names its branch (§5.2). Its row works on the PR of another row, so it has nothing to
  hold and no decision to wait for. A run that cannot repair the PR leaves that to the ladder
  ([flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)). `pr` is gone because the PR is
  open, and `fixed_run_id` because `fix_of.checks` has the run ids. Rejected: the payload of a worker
  with rules for a fixer. The run would then read of outcomes that the core refuses.
- **F5-J121** (2026-12-24, [MWE]; narrows J79): a fix has to move the head in `fix_of.head_sha`, and not
  the head that its attempt started from. An attempt can push the repair and die, and the next one
  finds nothing left to do. A person can push it too, before the first attempt starts. The refusal is
  `unmoved-head`, an `invalid-result` death that counts.
  Rejected: to compare with the attempt's own start, which would refuse that finished repair. Rejected:
  to call it `unattested-head`, because the daemon did attest that head.
- **F5-J122** (2026-12-24, [MWE]; extends F5-J33, F5-J66 and F5-J112): the words of others reach a fixer as files
  beside its worktree, from `protocol_minor` 4 (§3.10). They are the list of F5-J112 and obey its rule.
  Rejected: files in the worktree, which `git add` would commit and cleanup would keep. Rejected:
  the texts in the prompt, as for a worker, whose text the driver chose or accepted. A finding and the name of a check are chosen by whoever wrote the head.
- **F5-J123** (2026-12-24, [MWE]): a fixer answers a finding that it disputes in the head (§5.2). The
  head then moves, so the round ends in a new review. Rejected: a list `disputed[]` in the result, which
  the next review would read. It gives the author of the change a way to talk to the reviewer
  that the diff does not show.
- **F5-J124** (2026-12-24, [MWE]; narrows J10): a follow-up of a fixer inherits from the row in
  `fix_of` (§5.2). Its `source` still names the fix row. Rejected: the fix row as for every other
  parent, because each fault that a fixer sees beside its repair would then be `P0`.
- **F5-J125** (2026-12-24, [MWE]): a fixer that finds nothing to change finishes with an unmoved head
  and is refused (§5.2). Rejected: an outcome for it. A red check that passes again is for the core
  to see, and the word of the run would end a round that repaired nothing. Rejected: an
  empty commit, which passes the check of the head and says nothing.
- **F5-J126** (2026-12-24, extends F5-J105): a fixer gets the directive at its budget and raises
  `handovers` at its fifth handover, as a worker does (§8.2). Its alert names a push to the branch and
  the close of the pull request, because no STOP held a repair (F4-J7). Rejected: the text of a
  worker, whose first step would hold nothing back. Since F4-J84 one holds the repairs, and the alert
  has the text of a worker with that scope.
- **F5-J130** (2026-12-24): the tool profile is chosen for each kind by name (§4.1). A kind that is not
  named does not compile, and a test over all kinds fails until it says which tools the new one has. A
  drafter gets the tools of a review: it reads a repo and texts of others, and it has nothing to run.
  A judge of a draft gets the same (2026-12-25).
  Rejected: worker tools for each kind that judges no head, as before, because the drafter
  would then have a shell. Rejected: `Bash` with patterns for a drafter, because a pattern
  is no boundary (F5-J33).
- **F5-J131** (2026-12-24): a run that only reads gets `permissions.blockReadsOutsideWorkingDirectories: true`
  in its `--settings` (§4.1). The file tools then refuse a path outside the working directory in every
  permission mode, but for files that `claude` itself needs (docs, "Settings reference", 2026-12-24; from
  2.1.257, below the floor of 2.1.348). It is a second wall behind `dontAsk`. **Open:** `claude` can save a large
  tool result outside the directory, and the docs do not say whether the run can still read that file. The first
  live review shows it. Rejected: the same for a worker, whose shell reads outside anyway.
- **F5-J140** (2026-12-25; hard to reverse: it is stored; amends F5-J1 and J101): an investigator of
  deaths is a job without a task whose subject is `deaths {task_id, job_id, attempt}`. So its
  deaths, its backoff, its brief and its launch are its own, by the rules that every such job has, and
  nothing of it can write the task. `attempt` is the one that reached the cap: a job that goes on
  can reach it again. Rejected: a third shape of job, with a `task_id` and a wait of its own. Each rule
  would treat it as the job without a task, and each place that finds the task of a job would have to
  leave it out.
- **F5-J142** (2026-12-25, amends F5-J9): the evidence of an entry is a text of at most 2,000
  characters, and `root_cause` one of at most 1,000. The run sees no ids of events, and a person
  reads both. `core judgment show` prints them. Rejected: ids of events, which nobody could
  check without the log.
- **F5-J143** (2026-12-25): a job gets at most 2 investigators (`INVESTIGATORS_MAX`), one each time it
  reaches its cap. One that was cancelled is not counted, because it gave no verdict. So no task goes
  round for ever: after the third cap a person has to look. The job of an `unstick` has a count of its
  own, since a person asked for it. With 0 the core starts none. Rejected: one, because a bad day of the
  network can kill a second row of runs. Rejected: a count per task, which one `unstick` a month
  would use up.
- **F5-J145** (2026-12-25, amends J98 and J109): `relaunch-cap` stands for a task that stays at its cap with
  nobody at work on it. It is not raised when the cap is reached, and it ends once the task
  leaves the cap, waits for a person after a merge into another branch (F6-J186), or an `unstick` waits. An investigator that fails raises `subject-job-failed` in its place,
  so that a task has one alert. A log of older rules that has the alert loses it at the first pass, and the task gets its
  investigator then. An investigator that waits for a runtime that the config does not name counts as
  nobody at work, because only a person ends that wait. The config says so, and not the hold, which a
  STOP or a backoff can take first. Rejected: an alert at each cap, which asks for a person when nobody is needed.
- **F5-J146** (2026-12-25): the words of the investigator stand in the alert between quotes, with
  line ends, quotes and backticks escaped, so that they end no sentence of the core and show no command.
  The reason of a refused result stands there in the same way, because it can repeat what the run wrote.
  The core keeps the exit, the refusal and the errors of the API for each attempt, for the
  file of the deaths. **Open:** the raw tail of a dead run is not stored, so the investigator does not
  see its last output.
- **F5-J147** (2026-12-25): a task at its relaunch cap whose pull requests all merged is `done` by the
  computed path (flow 6 §7), and its investigator is cancelled. A verdict or an `unstick` would start a
  run for work that has landed. The last pull request counts also when the task lost it (F6-J194). Rejected: every
  `blocked` row, because the other reasons have an exit of their own.
- **F5-J150** (2026-12-25): a `research` run has the tools of a review and a drafter, `Read Glob Grep`, and
  no web. No flow says that it may reach it. A page is text of a stranger, and the address of a page that a run
  asks for can carry the repo out. The findings go into prompts of workers, which can push. Rejected:
  `WebFetch` for the domains that the text of the row names, because a run can write that text, and no
  rule reads free text. Rejected: `WebSearch`, because the words of a search go out too, and its results are text
  of strangers. Rejected: the tools of a worker, whose shell writes and reaches the network. **What the
  user could want instead:** `WebFetch(domain:...)` for a list of domains that only the user sets, in the
  config or in a field of the row that no run can write.
- **F5-J151** (2026-12-25): the payload of `research` is `findings` alone, with at most 20,000 characters. The
  ten deps that a row of a draft can have then bring at most 200,000 characters. A pushed head is refused with a
  `refusal` of its own, because the shape of the result is right and what it says is not. It counts, so a run
  that goes on to do so ends at the relaunch cap. Rejected: to drop the branch and keep the findings, because a run
  with no tool that pushes cannot have pushed, so its other words are in doubt too. Rejected: an
  `outcome` with `checkpoint`, because a run that only reads has no brief to hand over (F5-J100).
- **F5-J152** (2026-12-25, extends F6-J31): the cleanup of a row that writes no branch is that of its
  jobs. The daemon keys such a directory by the job (F5-J111), so a cleanup of the task would find
  nothing. The answers are stored with the job. When the verdict of an investigator makes the job go on (§5.3), the
  core forgets them, and asks each host again once the job has ended. Rejected: the id of the task as the key, because a placement
  deletes what is in its directory, and that of a task can hold uncommitted work.
- **F5-J153** (2026-12-25): a candidate raises `unfittable` while the config names no runtime for its tier, as a
  repo without a reviewer does (F6-J35). It was first for `frontier` alone. A question waited for ever with no word
  when `complex` had no runtime, so it holds for each tier. A tier that nothing waits for raises
  nothing. An investigator raises nothing here, because the alert `relaunch-cap` says it (§5.3). Nor does a review
  of a repo that requires one, because the alert of the repo says it. Rejected: a refusal to start, because the
  factory can do all other work. Rejected: to run it on `complex`, because the tier is the user's choice of
  model.
- **F5-J154** (2026-12-25; hard to reverse: it is stored): the investigator of a red pull request has a kind of job of its
  own, `red-investigator`, and its row the kind `investigator`. Both investigators share the schema `investigator/1` and the
  `kind` of the envelope, and `mode` tells them apart. The tools, the checkout, the token and the class of sizes follow the kind of
  a job, and here they differ. Rejected: one kind whose tools follow the subject, because each rule that asks for the kind would
  have to ask for the subject too, and one that forgets it gives a shell to a run that only reads.
- **F5-J155** (2026-12-25, amends F5-J33): that investigator has the tools and the worktree of a fixer. It has to let the
  fault happen, and its plan can hand the repair to itself (J79). The harm that F5-J33 prevents, a verdict that
  the head itself wrote, is not there: its verdict lands nothing, and each head that it pushes is checked and reviewed as any
  other. It has 400k tokens of context, and no `checkpoint`: a run that ends early leaves its brief, and the next attempt goes on from there.
- **F5-J156** (2026-12-25, extends J79): `branch` is in every result of `red` mode, and not only with the hand-off `self`.
  Only a read of the remote says that a run with a shell and a token pushed nothing. The run vouches for the head that
  it names in two cases: it hands off as `self`, or the head is the one that its row began with. Any other head can be the push of
  a person beside it, or a try that the run does not stand for, so nothing lands or repairs it before a person looked
  (F5-J60). With `self` the run names its own `git rev-parse HEAD`. A push on top of that is another head, and the result is
  refused. The next run then starts from the head of that person, has read it, and can hand it off with `self`. What a run
  merged into its own head it vouches for, as a fixer does. Rejected: to attest each head that a result
  names, because that armed the push of a person, and an alert on it was lost with the question of a `needs-redesign`.
  Rejected: to refuse a result that names another head without `self`, because the finding is paid for and still true.
- **F5-J157** (2026-12-25, narrows F5-J145): the verdict `task` raises the redesign in the pass of the result, once GitHub answered
  for each open pull request of the task since the core started. One of them can have merged meanwhile, and then nobody needs the
  question. An investigator that failed at its own cap, and the third time that a job reaches its cap, still raise an alert and no
  decision: nobody found out there that the task is the cause.
- **F5-J158** (2026-12-26): a placement that meets a write of a run in the mirror tries again, up to 5 times
  with 0.5 s between them (§3.10). It was a `Reject` before. That counts nothing for a task (J81), but it
  costs it the attempt, a wait of one tick and an alert. Only two faults are tried again, a config file that
  another git has and a ref of origin that changed under the fetch, because the next try can find neither.
  Rejected: a lock that a run takes too, because the run calls git itself. Rejected: a mirror for each
  attempt, because each would fetch the whole repo.
- **F5-J159** (2026-12-26): the daemon ends a git for a worker or a cleanup once it has done nothing for 4 min
  (§3.10). That is less than the core's 10 min for a start and its 5 min for a kill, so the daemon says why first.
  Rejected: git's own `http.lowSpeedLimit` and `http.lowSpeedTime`. A server that prepares a pack sends 5 bytes
  every 5 s to say that it is there, and git ended such a clone at the lowest limit, 1 byte a second. Measured
  with git 2.47 and a server that was busy for 400 s: with a time of 30 s the clone ended after 57 s, with 60 s
  after 137 s, and with 120 s after 178 s. The watch, set to 20 s, let a clone from a server that was busy for
  150 s come to its end.
  The settings also miss a TLS that does not begin, a remote over `ssh` and a hook.
  Rejected: `git worktree remove`, with this limit or without one. Measured with 5 ms added to each
  call on a file, in a tree of 20,000: it seemed to stand still for up to 90 s at a time in 272 s. Without the
  limit, a daemon that stops can still cut it off half-way. `git status`
  took 17 s, because it looks at the files in several threads, and a checkout wrote bytes all the time.
- **F5-J160** (2026-12-26): the daemon ends a session in which the core said nothing for `HOST_LOST`, and connects
  again (§3.4). A core that is only slow ends itself after 2 min
  ([flow 8 §3](flow-08-recovery.md#3-what-fails-and-what-recovers-it)). Rejected: pings with a short limit, because
  each new `Register` costs the host its runs.
- **F5-J161** (2026-12-27): a login in the URL of a remote is refused at the start (§3.10). Rejected: to cut it
  wherever the URL shows. Three reviews each found one more such place. Without the login two repos could also
  have one mirror, and the work of one could be pushed to the other.
- **F5-J162** (2026-12-27): a placement compares the URL of the mirror's origin with that of its repo, and fails when
  they differ (§3.10). Rejected: a name that no two repos share. Every mirror of today would get a new name. A cleanup
  would not find the worktrees of the old one, and its commits that origin does not have would stay where nobody looks.
- **F5-J163** (2026-12-27): a cleanup waits for a fetch in the same mirror (§3.10). It did not before, so that a
  long fetch would hold up no cleanup. Now it holds up those of its own repo only. The fetch failed in 6 of 5,126
  placements beside cleanups, with git 2.56.1.
  Rejected: to try such a fetch again. Git has at least three texts for it, `failed to read .../commondir`,
  `Invalid path` and `bad object refs/heads/...`, and the next git can have others.
- **F5-J164** (2027-01-02, narrows F5-J162): the daemon sets origin back when its own key in the mirror has the URL of the
  repo (§3.10). Before, one `git remote set-url` of a run made every placement of the repo on that host fail until a
  person came. Rejected: to set it back always. Of two repos with one folder, a run of the first can go on there, and
  its next push would go to the second. A run can write the key too, and only one that means harm does.

Registered globally on 2026-12-20 (the cross-check and the skeleton holes):
J79 (`fix_of` rows), J81 (`Reject` is not a death), J82 (brief stamping and
comparison-mode briefs), J83 (one spool per daemon; one token per job), J85–J92
(the skeleton holes), J93 (event and branch naming); later the same day J97
(the usage probe's daemon side), J98 (the `unstick` job and the skeleton's
relaunch cap) and J99 (`dead` from the structured death signal); in the flow
review J100 (token mint and revoke as intents with read-backs), J101 (the
`task.current_job` pointer), J102 (job-stream usage samples), J103 (the
CLI version floor and killing a run that waits on a limit) and J105 (the
`dev` credential mode); from the skeleton build J106 (an attempt that ended
while the stream was down waits for its spooled `Result`); see
[07-open-questions.md](../07-open-questions.md#judgment-register).
