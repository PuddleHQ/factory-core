# The first live run of the walking skeleton, 2026-12-20

This file records the first run of the walking skeleton against the real
GitHub and the real `claude -p`, and its result against the measures of build
step 1 ([04-strategy.md, "Steps"](04-strategy.md#steps)). Times are UTC.

## What ran

The run used branch `skeleton` and a local instance started with
`tools/dev-live.sh`. The instance kept its state in `.local/live/`, apart from
the daemon's state directory (see [Open items](#open-items)).

| part | value |
|---|---|
| Postgres | 19.0.0 from the bundled binaries, started with `fc-dev postgres start` |
| `factory-core` | `127.0.0.1:7443`, TLS with the development CA, the `dev` credential mode (the user's `gh` token, J105), `poll_fast_ms = 20000` |
| `factory-daemon` | host `work-1`, runtime `claude-cli` 2.1.353, one slot |
| tier map | `standard` is `claude-cli`, model `sonnet`, pool `subscription` |
| usage probe | enrolled with `--usage-probe subscription`, interval 120 s |
| repo | `PuddleHQ/factory-core`, integration branch `master` |

The run had four steps.

1. **`core repo add`.** The core created the ruleset `factory` (id 30055378)
   on `master` with the rules `deletion`, `non_fast_forward`, `pull_request`
   with zero approvals, `merge_queue` with the squash method, and
   `required_status_checks` with `checks`. It turned on auto-merge and the
   deletion of merged branches. GitHub accepted the merge queue, so the
   fallback merge of J84 did not run. The read-back is event 10,
   `repo.settings_applied {merge_queue: true, required_checks: ["checks"],
   auto_delete_branches: true}`.
2. **`core host add` and the daemon.** With defect 3 fixed, the first probe
   sample arrived 2 min after the daemon started and moved the pool from
   `stale` to `judge` (5 h window 72 %, 7 d window 70 %). The pool stayed in
   `judge` for the rest of the run.
3. **Task T-1**, "Add .editorconfig matching the repo's style". It landed as
   [pull request 2](https://github.com/PuddleHQ/factory-core/pull/2), merge
   commit `425c1e486e7920d87911542c6fcde296403063b2`.
4. **Task T-2**, "Add .gitattributes for LF line endings", the fault run. The
   core was killed with `kill -9` while the job ran. T-2 landed as
   [pull request 3](https://github.com/PuddleHQ/factory-core/pull/3), merge
   commit `f29b6166912efe7c05444f3767ee6d76254671ba`.

### Timeline of T-1

| time | event |
|---|---|
| 16:31:08.554 | `core task add` (event 87) |
| 16:31:10 | `attempt.started` for J-88 attempt 1 |
| 16:31:29 | The worker returned its result. The core's writer panicked on it (defect 4) and the core stopped recording. |
| 16:39:38 | The core started with defects 4 and 5 fixed. |
| 16:40:02 | `result.received` from the daemon's spool, `result.applied` |
| 16:40:03 | `pr.opened`, pull request 2 |
| 16:44:39 | The first `gh.pr_observed`, with `checks` green (defect 6 caused the wait), then `lander.arm_requested` |
| 16:44:41 | `lander.armed`. GitHub put the pull request in the merge queue. |
| 16:45:32 | GitHub merged pull request 2. |
| 16:45:42 | `gh.pr_observed` merged, the task `done`, `cleanup.done` |

From `task add` to the merge took 14 min 24 s. Of that, 8 min 33 s passed
while the core was down for defects 4 and 5, and 4 min 36 s passed in the wait
of defect 6. The worker's `claude -p` run took 20 s.

The attempt ended while the core was down. On the re-registration the daemon
reported the attempt as finished with its end in the spool, and the core
waited for the spooled `Result` instead of killing the attempt (J106).

### Timeline of T-2

| time | event |
|---|---|
| 16:50:03.286 | `core task add` (event 335) |
| 16:50:04.607 | `attempt.started` for J-336 attempt 1, process 1059049 |
| 16:50:24.031 | `kill -9` of `factory-core` |
| 16:50:34 | `factory-core` started again |
| 16:50:39.055 | `host.registered` reports J-336 attempt 1 as running. The core answers with the disposition `KILL` and records `death.classified {cause: core-restart, counted: false}` and `attempt.created {attempt: 2, reason: core-restart}`. |
| 16:50:39.479 | `death.reported` from the daemon, exit code 143 |
| 16:50:39.974 | `attempt.started` for J-336 attempt 2, process 1074811 |
| 16:52:28 | `result.received`, `result.applied` |
| 16:52:29 | `pr.opened`, pull request 3 |
| 16:52:30 | The first `gh.pr_observed` |
| 16:52:53 | `lander.armed` |
| 16:53:43 | GitHub merged pull request 3. |
| 16:53:54 | `gh.pr_observed` merged, the task `done`, `cleanup.done` for both worktrees |

From `task add` to the merge took 3 min 40 s. The task text told the worker to
run `sleep 100` first, so that the job was still running when the core came
back. The 3 min 40 s include the 35 s of attempt 1, 10 s of them without a
core, and that sleep in attempt 2. From the result to the merge took 75 s. That
time is GitHub's two runs of `checks`, on the pull request and on the merge
group, plus up to 20 s of poll interval after each.

## Measures

| measure | verdict | evidence |
|---|---|---|
| One task goes from `core task add` through the daemon and `claude -p` to a typed result, a pull request, green CI, the merge queue, the merge, task `done` and a removed worktree | VERIFIED | T-1 and T-2 above. `gh pr view` shows both pull requests `MERGED`. The `ci` workflow ran on `merge_group` for `gh-readonly-queue/master/pr-2-…` and succeeded. Events 262 and 505 are `task.state_changed` to `done` with cause `prs-merged`. Events 269 and 512 are `cleanup.done` with nothing kept, and the worktree directories are gone. |
| The core mints a short-lived GitHub App installation token for the job's push | NOT VERIFIED | The run used the `dev` credential mode. The job pushed with the user's token, and `token.revoked` has the outcome `skipped`. The App mode is not built. |
| Every input is recorded as an event | VERIFIED | The log holds 542 events: 4 commands of the driver, 192 daemon messages, and 346 events of the core (clock ticks, GitHub observations, read-backs and decisions). The replay below rebuilds the stored state from these events alone. An `Assign` and a token's secret are not events, by design. |
| A `kill -9` mid-job causes no duplicate dispatch and no duplicate merge | VERIFIED for a kill between `Started` and `Result` | T-2 has one `job.created`, and each of its two attempts has one `attempt.created`, one `attempt.accepted` and one `attempt.started`. A process log sampled each second shows process 1059049 for attempt 1 until 16:50:38 and process 1074811 for attempt 2 from 16:50:40, never both. The death is `core-restart`, not counted, and the task shows 0 counted deaths. T-2 has one pull request and one merge commit. The other kill points are covered by the tests in `crates/fc-core/tests/e2e.rs`, not by this run. |
| Replay of the recorded events reproduces the state | VERIFIED | `tools/dev-live.sh replay-check` at 16:56:18, with the core stopped: `replay_check_store` passed on 542 events that span 5 boots of the core. It also passed at 271 events, after T-1. |
| One deliberate usage-limit hit confirms the limit shape (G33) | NOT VERIFIED | Not part of this run (J90). |

### Event counts by type

`tools/dev-live.sh replay-check` prints this list.

| count | type | count | type | count | type |
|---|---|---|---|---|---|
| 1 | `alert.raised` | 6 | `host.registered` | 3 | `runtime.session_init` |
| 3 | `attempt.accepted` | 6 | `host.session_opened` | 8 | `runtime.tool_result` |
| 3 | `attempt.created` | 1 | `host.suspect` | 8 | `runtime.tool_use` |
| 3 | `attempt.started` | 3 | `job.assign_pending` | 8 | `runtime.turn` |
| 2 | `cleanup.done` | 2 | `job.created` | 2 | `task.created` |
| 2 | `cleanup.requested` | 2 | `job.finished` | 2 | `task.pr_linked` |
| 5 | `core.booted` | 2 | `lander.arm_requested` | 6 | `task.state_changed` |
| 1 | `death.classified` | 2 | `lander.armed` | 250 | `tick.clock` |
| 1 | `death.reported` | 2 | `pr.open_requested` | 5 | `token.mint_ordered` |
| 17 | `gh.branch_run_observed` | 2 | `pr.opened` | 5 | `token.minted` |
| 4 | `gh.poll` | 1 | `repo.enrolled` | 2 | `token.requested` |
| 8 | `gh.pr_observed` | 1 | `repo.settings_applied` | 3 | `token.revoke_ordered` |
| 7 | `host.cmd_acked` | 3 | `reservation.charged` | 3 | `token.revoked` |
| 1 | `host.enrolled` | 3 | `reservation.released` | 17 | `usage.sampled` |
| 122 | `host.heartbeat` | 2 | `result.applied` | | |
| | | 2 | `result.received` | | |

Of the 17 usage samples, 13 came from the probe and 4 from job streams.

### Deaths

The run had one death. J-336 attempt 1 died with cause `core-restart`,
attested by the core, not counted. The daemon reported exit code 143 for it.
J-88 attempt 1 and J-336 attempt 2 ended with a result.

## Defects found and fixed

Defects 1 and 2 were found before the live run. A new ignored test,
`one_task_lands_through_the_real_daemon_and_the_real_claude`, then ran the
real `claude -p` against the file GitHub and passed. Defects 3 to 7 appeared
only against the real GitHub or in the live instance.

| # | defect | cause | fix | regression test |
|---|---|---|---|---|
| 1 | A worker could not edit, commit or push. | `Assign` carried an empty tool profile, so `claude -p` ran with `--tools ""`. | The worker profile of flow 5 §4.1 (`aab5154`). | `a_worker_is_assigned_the_tools_and_the_result_schema_of_flow_5` |
| 2 | A result that passed the runtime's schema check could fail the core's parse. | The result schema required nothing inside `brief_final`. | The schema requires what `parse_worker_result` requires, and the prompt says how to finish (`aab5154`). | the same test |
| 3 | The usage probe never sampled, so the pool stayed `stale`. | The probe directory was inside a git repository. There `claude` 2.1.353 asks "Trust this repository?" for the whole repository, and the probe matched only "Trust this folder". | The probe ends the session and reports `probe down` with the question. It grants trust for its own folder only (`db56835`). | `the_probe_answers_no_trust_dialog_but_its_own_folders` |
| 4 | The first live result made `decide` loop on `token.revoke_ordered`, and the writer panicked. | The `dev` credential mode mints the same token for the dispatch and for each push request. The attempt held two tokens with one fingerprint, and a revoke marked only the first. | An attempt holds one token per fingerprint. A pass that does not settle panics in every build (`5c8c0e5`). | `a_token_minted_twice_for_an_attempt_is_revoked_once` |
| 5 | After the writer's panic, `factory-core` kept running and answered every call with "the core is stopping", for 5 min until it was killed by hand. | Nothing watched the writer task. | The process exits with code 70 when the writer task panics (`5c8c0e5`). | none, see the open items |
| 6 | The core first observed pull request 2 at 4 min 36 s after it opened it. | The poller chose the fast or the slow cadence when it polled, and nothing shortened a slow wait. | A repo whose last poll found nothing landing is polled when a landing of it appears (`f195822`). On T-2 the first observation came 1 s after `pr.opened`. | `a_pr_opened_between_two_idle_polls_is_observed_at_once` |
| 7 | `gh.branch_run_observed` alternated between two runs of one workflow on every poll. | A head that the merge queue merged has two completed runs of each workflow, and `observe` returned both. | `observe` returns the newest run of each workflow (`84e6eb8`). | `one_poll_reads_factory_prs_with_required_checks_and_the_branch_runs` |

`apply_settings`, which had not run against the real API before, worked
without a change.

## Open items

- **Defect 5 has no automated test.** The exit was verified in the live
  instance: the restarted core logged "the writer stopped, stopping" and
  exited.
- **Only one kill point ran live.** The kill hit between `Started` and
  `Result`. The others run only in the tests against the file GitHub.
- **`core status` lists an alert after its condition ends.** The alert
  `usage-stale` with the detail "no sample" stayed for the whole run. The
  skeleton has `alert.raised` and no event that clears an alert.
- **The daemon's state directory must be outside a git repository** while the
  usage probe runs. `tools/dev-live.sh` puts it in
  `~/.local/state/factory-core-live/daemon`, not in `.local/live/`.
- **A job under the user's home directory reads `~/.claude/CLAUDE.md`.**
  With `--setting-sources project,local`, `claude` still treats `.claude/` of
  an ancestor directory as a project directory. The probe got the dialog
  "Allow external CLAUDE.md file imports?", and the Enter of its first prompt
  chose "No". A daemon user with no `~/.claude/CLAUDE.md` avoids both.
- **The usage probe inherits the daemon's environment.** `tools/dev-live.sh`
  starts the services with `env -i` for that reason.
- **Commits and pull requests carry the daemon user's identity** in the `dev`
  credential mode: the worker commits with that user's git config, and the
  core opens the pull request with that user's token.
- **Small leftovers.** An empty directory `work/T-<n>` stays after the
  cleanup. The projection row of the old state version, `state@3`, stays
  after the version changed to 4.
- **The ruleset read-back shows a rule parameter the core did not send**,
  `require_extra_approval_for_unattributed_changes: true`. It did not block
  either merge.
- **Not done.** The GitHub App and its token expiry (setup items 3 and 9), the
  Postgres backups (item 4), the traefik route (item 5) and the deliberate
  usage-limit hit (item 10).

The live services are stopped. To start the instance again, run
`tools/dev-live.sh postgres`, `tools/dev-live.sh core` and
`tools/dev-live.sh daemon`.
