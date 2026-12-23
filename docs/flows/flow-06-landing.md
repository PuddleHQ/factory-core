# Flow 6 — Landing (draft, minimal)

*Draft, 2026-12-19, **revised 2026-12-20** (the flow 5/6 cross-check: decisions A–F, the
landing STOP, the merge path, stuck PRs; `STATUS.md` 2026-12-20), minimal scope for the
walking skeleton and the cut-down MWE
([04-strategy.md — Steps](../04-strategy.md#steps): the skeleton needs "flow 6 (landing)
in a minimal form", round 12). v1-only parts are marked. Sources: `STATUS.md` "Decided"
(rounds 3, 11, 12; gap closing batches 3, 4, 7; the walking-skeleton design points),
[flow 1](flow-01-task-lifecycle.md) (detection rules, the fixer ladder, done),
[flow 5](flow-05-jobs-and-runtimes.md) (the branch attestation, tokens, cleanup
messages), [06-building-blocks.md — Lander](../06-building-blocks.md#lander) and
[Spec status](../06-building-blocks.md#spec-status), and the experiment's machinery
inventory (`PuddleDarkFactory/03-machinery/inventory.md`). **Reviewed by the user
2026-12-20** (flow 6 is drawn with the user, round 10; the code gate passed). **Extended
2026-12-22** for the MWE flows, and not yet reviewed in these places: `changed_files`
(§1), the driver's own PRs (§4), the release gate (§3), the review job (§3.1), whose
verdict counts and who can post it (§3, §3.2, P8 in §4), the release run in the reader
(§6), the PRs that the core closes itself (§7), and the full fixer ladder in the MWE
(§9). Of this, only `changed_files` and the commit of the queue entry (§1) are built, and
no rule reads them yet.*

**Labels** as in [flow 5](flow-05-jobs-and-runtimes.md): `verified`,
`confirmed`, `judgment`; new judgments are numbered F6-J*n* and listed in
[§13](#13-judgments-introduced-by-this-flow). **Scope tags:** **[S]** walking
skeleton, **[MWE]**, **[v1]**.

## 0. The flow in one paragraph

A worker's applied result names a branch whose remote head the daemon attested.
The core, through its GitHub App, opens (or updates) the PR against the
integration branch and links it in the task's `prs` column. The task stays
`running` (`waiting-on-pr`). The core reads the PR's state from GitHub on a
cadence, through one cached and rate-aware reader, and records every
observation as an event. When every required check is green on the attested
head and the pre-check passes, the core enables auto-merge for that head,
and the GitHub merge queue merges it. The merge, read back from GitHub, is the
truth: the task closes `done` by flow 1's computed path, and the core asks the
daemons to remove the task's worktrees. A red or conflicting PR becomes a P0
fixer row (`fix_of`) per flow 1's ladder [MWE]; in the skeleton, which has
no fixer, the driver clears it (§9).

## 1. Objects

**PR link** — the task's structured `prs` column holds `{repo, number}`; never
prose (confirmed 2026-12-13, Q2). A PR is linked only by the core, from the
attested branch of the task's own attempt (§2).

**Landing record** — one per linked PR, the core's view of where the PR is.
Its state is computed from the latest recorded GitHub observation plus the
core's own arm events (**judgment**, F6-J1):

| landing state | meaning |
|---|---|
| `open` | PR exists; required checks pending on the head |
| `green` | every required check passed on the head, with `review` read from the core's own verdict (§3) |
| `refused` | the pre-check refused the head (§4); holds until the head changes |
| `armed` | auto-merge enabled by the core's `lander.armed` for this head (the record keeps that head; GitHub pins none, J125) |
| `queued` | in the merge queue |
| `merged` | GitHub reports it merged, with the merge commit |
| `red` | a required check failed on the head, or the core's own review verdict on it is `block` [MWE] |
| `queue-failed` | removed from the merge queue |
| `conflict` | GitHub reports a merge conflict with the base |
| `closed` | closed without merging |

**GitHub observation** — `{repo, pr, head_sha, base, state, mergeable, checks[{name,
required, conclusion, run_id}], auto_merge (on or off; GitHub names no head for it),
queue_entry{state, commit_sha? [MWE]}, merge_commit_sha?, changed_files? [MWE],
observed_at}`, recorded as an event before any rule reads it (confirmed: merges
reconciled from GitHub as recorded events, G9; J47).

`queue_entry.commit_sha` is the head commit that GitHub names for the PR's entry in the
merge queue (GraphQL `mergeQueueEntry.headCommit`), or null while GitHub names none. The
review job is to post its status there (§3.1). It is the commit of the queue's ref (verified,
2026-12-23: for PR 34 of this repo in the state `AWAITING_CHECKS` it was the commit of
`gh-readonly-queue/master/pr-34-<base sha>`, and `baseCommit` was the sha in that name).
A new commit is news, also when nothing else about the PR changed.

`changed_files` is the complete list of the paths that the PR touches, sorted, or **unknown**
(null) (**judgment**, F6-J22):

- The list is complete when it holds every path that the PR touches. A renamed file has two: its
  new path and its old one. A row that edits the old path overlaps with the PR too.
- The reader knows that it has them all when it read every page, the number of different files
  equals the changed-file count that GitHub gives for the PR, and each renamed file came with its
  old path. GitHub counts a renamed file once, so the list can hold more paths than that count.
  GitHub also counts a file that changed its type once, and lists it twice (verified, 2026-12-23,
  `SAP/open-ux-tools` PR 5528: 7 files, 9 entries).
- It is unknown for any other reason: a page failed, the numbers differ, a renamed file came
  without its old path, the head moved during the read, the poll had no more time, or the PR
  changes more files than GitHub lists. An event stored as v1 or v2 did not record the files, so
  it reads as unknown too.
- An unknown list never makes the PR unreadable. The poll records every other fact of the PR,
  so the core sees a push, and the disarm follows (J125).
- **For a rule that reads it:** unknown means that the PR may change any file of its repo. It
  never means that the PR changes no file. The overlap gate of
  [flow 4 §4](flow-04-scheduling.md#4-the-gates) is to read it so (F4-J13, F4-J28).
- The next poll asks for an unknown list again. A list that stays unknown is asked for ever less
  often (§6, F6-J23). GitHub lists at most 3,000 files of a PR, so for a PR that changes more the
  reader does not ask.
- A list that becomes known is news and is recorded. A list that stays unknown is not news. A
  known list that turns unknown is recorded.

The reader uses the REST list
([List pull requests files](https://docs.github.com/en/rest/pulls/pulls#list-pull-requests-files)),
because it gives the old path of a renamed file as `previous_filename`. The GraphQL list says
`changeType: RENAMED` and gives the new path only (verified, 2026-12-23, `cli/cli` PR 7923: 3
changed files, 2 of them renamed, 5 paths). The limit is in the documentation: "Responses
include a maximum of 3000 files". For a PR that changes 3,017 files, page 30 was full and page 31
was empty (verified, 2026-12-23).

**Integration-branch run observation** — the newest completed run of each
required workflow on the head of the repo's integration branch, the branch
configured for the repo at `core repo add … --integration-branch`; the core
assumes no branch name such as `develop` (**judgment**, J93): `{repo, branch,
head_sha, workflow, conclusion, run_id}`. Flow 1's "red develop" means a red
run on this branch. `core repo add` refuses a name that
`git check-ref-format --branch` refuses, one longer than 255 bytes, `@`, and
one with a character a shell reads (``| & ; < > ( ) $ ` " '``). The daemon
holds the branches of every `Assign` to the same rule, so a name the core
enrolled is never one the daemon rejects (**judgment**, J133). The command
also refuses a repo that GitHub could not name: the owner is ASCII letters,
digits, `-` and `_`, at most 39 bytes, and the name is those and `.`, at most
100 bytes, not `.` or `..`, and not ending in `.git`. No call could reach
another name, and `.` and `..` change the path of a URL. Only the command holds a name to this rule, so
a log that enrolled another name replays as it was recorded (**judgment**,
F6-J21).

## 2. PR creation from the branch report [S]

(Confirmed 2026-12-19, walking-skeleton design points: the core opens and
updates the PR from the daemon's branch report; hosts hold no long-lived GitHub
credentials.)

1. **Trigger:** flow 5 applies a worker result with `outcome: finish` and a
   `branch` whose `head_sha` equals the daemon's attested remote head
   ([flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload)).
2. **Intent:** the core appends `pr.open_requested {task_id, job_id, attempt,
   repo, branch, head_sha}`.
3. **Idempotent call:** the core first looks up an open PR whose head is
   `branch`. If one exists, it updates title and body; otherwise it creates one
   with base = the repo's configured integration branch, title `T-<id>: <task
   name>`, and a body rendered from the result's `pr` text, the brief's
   `Verified` list and the task id. The core uses its own installation token
   with the permissions this call needs (**judgment**, F6-J2).
4. **Read-back:** the response is recorded as `pr.opened` or `pr.updated
   {task_id, repo, number, head_sha}`. Then `task.pr_linked {task_id, repo,
   number}` adds the PR to `prs`; it is the one event that does (**judgment**,
   J93).
5. **Crash between 3 and 4:** on restart the core finds the open intent with no
   read-back, repeats step 3 (the lookup finds the PR), and records it. Every
   GitHub write follows this pattern — recorded intent, idempotent call,
   recorded read-back — so a `kill -9` at any point gives one PR, never two
   (**judgment**, F6-J3; the skeleton's no-duplicate measure, round 11).

A fixer [MWE] is a separate P0 task row linked by `fix_of` to the task and PR
it fixes (confirmed 2026-12-20, decision A). Its job pushes to the existing PR
branch; no new PR is opened, and the PR stays in the `prs` of the task that
owns it. The core records the new head from the fixer's attestation as
`pr.head_attested {repo, number, head_sha, job_id, attempt}` (**judgment**,
J93) and re-evaluates the landing record. The fence of §4 P1 then accepts the
head the fixer's current attempt attested (J79).

## 3. Required checks and the merge queue [S]

- **The merge queue lands; the core arms** (confirmed 2026-12-19,
  walking-skeleton points: the minimal lander merges through the GitHub merge
  queue, and the core enables auto-merge once the PR is green).
- **Repo setup** (**judgment**, F6-J4): the integration branch has a ruleset
  with the merge queue on, the required status checks listed, and no direct
  pushes; the required workflows run on both `pull_request` and `merge_group`,
  since the queue runs them again on the merge group commit; the repo deletes
  head branches automatically after merge. The factory may set rulesets,
  variables and workflow permissions on its own repos without asking (confirmed
  2026-12-19, round 3), so this setup is a core action at repo enrolment, with
  a recorded read-back.
- **Which checks are required** is read from GitHub's ruleset and recorded; the
  core keeps no list of its own (**judgment**, F6-J4).
- **The release gate is separate** [MWE] (**judgment**, F11-J6: each target repo has
  its own merge gates and its own release gate). The required checks above are the
  merge gates. The release gate is `release_gate {workflow, job}` on the enrolled
  repo, and it never holds a merge
  ([flow 11 §1.6](flow-11-generators-goals.md#16-release-gate-of-a-repo)).
- **Green** = every required check on the head has a passing conclusion
  (success; skipped and neutral count as passing, following GitHub's own rule
  for required checks) (**judgment**, F6-J4).
- **No required check, no green head** (**judgment**, F6-J18). When the
  ruleset requires no check, "every required check passed" holds for a head
  with no check at all. The required checks are the only gate, so such a head
  is not `green`: the PRs of that repo stay `open` and are never armed. Two
  refusals keep a repo from getting there without a sign. The core does not
  start with a config whose `required_checks` is empty or names an empty
  check. And the settings of a repo are not recorded as applied when the rules
  in force on its integration branch lack a check that the config asked for:
  the effect fails with that check in its message and is tried again, and no
  head of the repo is green before the settings are read back.
- **`review` counts only as the core's own verdict** [MWE] (**judgment**, F6-J16). On a
  repo whose required checks include `review`, a head with a landing record is green only
  if the core holds a judgment record of kind `review` for exactly that head, with the
  verdict `pass` or `notes`. The core does not read the `review` status on GitHub for this,
  because anyone with write access to statuses can post it
  ([§3.2](#32-who-can-post-the-review-status-mwe)).
- Light CI is the product repo's own policy, not a core knob; the core offers a
  per-repo full-CI dispatch schedule as an action, whose reds become fixer rows
  [v1] (confirmed, G6).
- The experiment ran its gates on GitHub first and kept only the pre-flight
  locally (verified, `land.sh` "GitHub-first (T-2142): pre-flight only, no host
  lane"). The core has no check lane of its own: the required GitHub checks are
  the gate.
- **Merge-queue eligibility** (confirmed 2026-12-20: the factory-core repo
  lives in an organization the user owns, as a public repo, so the merge queue
  is available). Whether the queue can be enabled on each enrolled repo is
  checked at repo enrolment and recorded in `repo.settings_applied`; it is
  unverified until the skeleton setup does it. **Fallback** (**judgment**,
  J84): on a repo without a merge queue, the ruleset requires branches to be
  up to date before merging, and the core merges a green, pre-checked head
  through the API (`PUT /repos/{repo}/pulls/{n}/merge` with `sha` = the attested
  head). A stale branch is updated through the API and re-checked first; the
  update makes a new head, which is pre-checked again (§4).

### 3.1 The review job [MWE]

`review` is a required check on factory-core
([08-quality-gates.md](../08-quality-gates.md#the-review-gate)), and no workflow
produces it, because it is an agent's verdict. The MWE's loop must not depend on the
driver, so the core runs the review itself (confirmed 2026-12-22). This takes J116
into the MWE. The details below are **judgment** (F6-J15).

- **Which PRs.** Every PR with a landing record, on a repo whose required checks
  include `review`.
- **When.** Every other required check is green on the attested head, and that head
  has no verdict and no active `review` job. J116 reviews on every new head. Waiting
  for the other checks saves the review of a head that must change anyway.
- **The job** has the kind `review`, tier `complex`, no branch, and the subject
  `review {repo, pr, head_sha}`. It is always a new job, so it never wrote what it
  judges. Its payload is
  [flow 5 §5.6](flow-05-jobs-and-runtimes.md#56-review-payload-mwe).
- **It sees the previous verdict.** If an earlier head of the PR has one, the prompt
  carries that head, the verdict and its findings. The reviewer first says for each
  blocking finding whether it is fixed, and then reviews the whole diff. Without this,
  each new head would meet a reviewer that starts from nothing. The rounds might then
  not converge, and the fixer ladder would send a sound PR to a redesign.
- **The verdict** is stored as a
  [judgment record](flow-02-decisions.md#14-judgment-record) of kind `review`, and
  the core posts the status `review` on the head: success for `pass` and `notes`,
  failure for `block`. Like every GitHub write it is an intent with a read-back
  (F6-J3).
- **In the merge queue** the status must also be on the queue's own commit. When the
  queued head is the reviewed one, the core posts the same verdict there.
- **A `block` makes the PR `red`.** The fixer round of §9 follows, with the findings
  in its prompt. The fixer's new head gets a new review.
- **When the head moves** or the PR closes, the core cancels a running review
  (`superseded`).
- **When the job fails** at its relaunch cap, the alert `subject-job-failed` is
  raised, and a new job starts after TASKLESS_RETRY_H (6 h) while the head still has
  no verdict (F11-J9).
- **The driver's own PRs** (§4) have no landing record. For those the driver starts
  an independent reviewer and posts its verdict with
  `scripts/post-review-status.sh`, as today. That also works while the core is down.

### 3.2 Who can post the `review` status [MWE]

The ruleset does not say who must post `review`, and the MWE leaves it so. The user
accepted the risk below on 2026-12-22 (confirmed; F6-J16, which settles J117 for the MWE). Pinning the check to the factory's App would
refuse the status that the driver posts for its own PRs. No driver PR could then merge,
and that includes the fix for a broken core
([flow 8 §8](flow-08-recovery.md#8-a-core-that-cannot-take-commands)).

- **What this closes.** A PR can edit a workflow and post `review: success` with its own
  `GITHUB_TOKEN`, or overwrite the core's `failure`. The core does not read that status, so
  it does not arm the PR.
- **What stays open.** GitHub itself accepts the forged status. If something other than the
  core puts such a PR in the merge queue, or turns on its auto-merge, GitHub can merge it
  with no review. That something can be a workflow of the PR, if its token may write to
  pull requests and contents (inferred, not tested). The core disarms auto-merge that it
  did not turn on (§5), but only at its next observation, up to 60 s later. In the same
  way, a head pushed to an armed PR can merge before the core sees it, if that push also
  forges the status. A driver PR has no landing record, so only the unpinned status
  guards it.
- **How it shows.** When the status on a head differs from the core's verdict after the
  core posted it, the alert `review-mismatch` names the PR. The core does not post again,
  since a workflow could answer each post with another. A PR that merged without a passing
  verdict of the core on the merged head raises the same alert.
- **What would close it.** Pin `review` to the App, and give the driver a way to post as the
  App that works while the core is down. The MWE does not do that.

## 4. Lander pre-check

Run by the core on the PR's head **before arming**, from recorded observations
only (no live read inside the decision, J47). Each refusal names its binding
fact and leaves the PR unarmed (**judgment** unless labelled, F6-J5):

| # | check | refuses when | label |
|---|---|---|---|
| P1 | head-sha fence | the PR head ≠ the `reported_head_sha` of the **current** attempt of the job that owns the branch | J57 ([flow 5 §3.7](flow-05-jobs-and-runtimes.md#37-the-head-sha-fence)) |
| P2 | base | the base is not the repo's integration branch | judgment |
| P3 | spec-id deletion | the diff deletes a spec requirement id that any goal cites | confirmed (G31, batch 4) |
| P4 | ownership | the PR is not in the `prs` of a `running` task, or the task is dropped | confirmed (structured linkage, Q2) |
| P5 | landing hold | a STOP with scope `landing` is on ([§1.6](../05-glossary.md#16-knobs)), for every PR including a P0 fixer's | confirmed 2026-12-20 (decision C: a landing hold is a scoped STOP, scope `landing`; no new knob); no fixer exemption **judgment**, J96 |
| P6 | draft | the PR is a draft | judgment |
| P7 | own repo | the repo is not configured as own | confirmed (G28: autonomous posts only to own repos) |
| P8 | review verdict [MWE] | the repo's required checks include `review`, and the core has no `review` judgment of `pass` or `notes` for this head | judgment (F6-J16) |

**P3 in detail** (confirmed 2026-12-19, gap closing batch 4, G31; mechanics
**judgment**, F6-J6). The ids present in the repo's spec files at the merge
base and absent at the head, intersected with the ids cited by any goal that is
not `withdrawn`, must be empty. Ids are parsed with the spec-status parser
([06-building-blocks.md — Spec status](../06-building-blocks.md#spec-status),
J34), which reads the spec's id syntax, never row prose. On a refusal the core
creates a P0 fixer row on the PR with the refused ids as a structured field;
the fixer marks each id `(withdrawn: …)` instead of deleting it (confirmed,
G31). In the skeleton there are no goals, so P3 passes trivially; it is built
in the MWE.

A refused head stays `refused` until the PR's head changes; a new head is
pre-checked again. P8 repeats a condition of `green`, so it never refuses a head that is
only waiting for its review. It stands at the point of arming, so that no other way to
`green` can pass it.

**The driver's own PRs are not landed here** [MWE] (**judgment**, F8-J10). A PR
that the driver writes belongs to no task, so it has no landing record. The core
never arms, disarms or alerts on it, and P1 to P8 do not run. The driver puts it
in GitHub's merge queue itself, and the same required checks decide
([flow 8 §7.3](flow-08-recovery.md#73-a-code-fix-while-the-core-runs)). This way a
code fix can land while the core is broken. P4 stays as it is: it refuses a PR
that has a landing record but no running task.

## 5. Arming and the merge queue

- **[S] Arm.** When the landing record is `green` and the pre-check passes, the
  core appends `lander.arm_requested`, enables auto-merge for the head
  (GraphQL `enablePullRequestAutoMerge` with `expectedHeadOid`), and records the
  read-back as `lander.armed {pr, armed_head_sha}`. `expectedHeadOid` checks the
  head once, at the call (verified: `land.sh` armed with `gh pr merge --auto
  --squash --match-head-commit`); the merge method is the queue's configured
  one. GitHub then queues the PR and merges it after the merge-group checks
  pass.
- **GitHub pins auto-merge to no head** (**judgment**, J125). Once on, it
  merges whichever head turns green, and it stays on when someone with write
  access pushes; every push of the factory has write access. So the landing
  record keeps the head of `lander.armed`, and a PR is `armed` only while that
  is its head. The observation says only whether auto-merge is on.
- **The core disarms** (**judgment**, J125). It appends
  `lander.disarm_requested`, removes the PR from the queue if it is there,
  disables auto-merge, and records the read-back as `lander.disarmed`, in three
  cases: the head is no longer the armed one (`head-moved`); a live attempt
  holds the PR and could push a head nobody attested (`live-attempt`);
  auto-merge is on with no arm of the core behind it (`not-armed`). No head is
  armed while auto-merge is still on from before. After the read-back the new
  head is pre-checked like any other and armed when it is green
  (**judgment**, F6-J7). A head the core took out of the queue this way is not
  a queue failure, from the `lander.disarm_requested` on: an observation that
  comes between the dequeue and the `lander.disarmed` read-back finds the
  queue empty and is not read as `queue-failed`.
- **What the disarm cannot close.** Between a push and the core's next
  observation, GitHub may merge the pushed head if its required checks pass
  first. The `live-attempt` disarm closes this for the factory's own workers:
  auto-merge is off before their first push. A required check that is a status
  on the commit, such as `review`, also blocks a head nobody reviewed, unless the push
  forges that status ([§3.2](#32-who-can-post-the-review-status-mwe)).
  **A PR the core cannot read is not a PR GitHub cannot merge.** While a PR is
  unreadable (§6, F6-J17), or no call to GitHub succeeds at all, the disarm
  waits and auto-merge stays on at GitHub. If the checks of the head pass in
  that time, GitHub merges it, and the core learns of the merge only when it
  reads the PR again. The core cannot close this: it turns auto-merge off only
  after a read, because a write without a read could not be recorded as a
  fact. The alert `pr-unreadable` names the PR while the PR alone cannot be
  read. What the core does bound is the time after GitHub answers again: the
  next try of the disarm is then at most 30 s away (§6, F6-J20), or as far as
  a rate limit says. The effect runner makes one call at a time. A disarm that
  was not tried yet goes before every other due effect, so its first try waits
  only for the effect that is already running and for other disarms that were
  not tried yet, and each call of an effect ends within 30 s. A disarm that failed shares the runner from then on: after
  a failed disarm one other due effect has its turn, and of the disarms that
  failed, the one that has been due the longest goes first. So the next try of
  a failed disarm comes after at most one try of each other failing disarm,
  with one other effect before each try, and after the disarms that were not
  tried yet. A head whose checks pass in that time
  still merges.
- **No other merge path.** Where the merge queue is enabled, the core never
  calls a direct merge; the direct API merge is only the fallback of §3 for a
  repo without a queue (J84). The core never force-pushes (verified: no
  force-push, D-229; confirmed: merges through the queue).
- **A landing STOP** (confirmed 2026-12-20, decision C) pauses arming and
  merging while jobs keep running. It holds every PR, P0 fixer PRs included:
  fixer jobs keep running and their PRs wait (**judgment**, J96, reversible
  default). When it starts, the core disables auto-merge
  on every armed PR and removes queued PRs from the queue, each as a recorded
  intent with a read-back; when it ends, the pre-check runs again and green
  heads are re-armed. These removals are not queue failures and do not count
  toward the re-arm limit (**judgment**, J84). **Built so far:** while the
  STOP is on, no head is pre-checked or armed. When the STOP starts, every arm
  that has no read-back yet is taken back, so nothing arms a head during the
  STOP, and when it ends the lander pre-checks each green head again before it
  requests the arm anew. Auto-merge that turns on during the STOP has then no
  request of the core behind it, and is turned off as `not-armed`. A disarm is
  never held. **Not built:** the disarm of the PRs that are armed or queued
  when the STOP starts. One case of it is an arm that the effect runner was
  carrying out at that moment: its call to GitHub may still succeed, and the
  PR is then armed during the STOP like one armed before it.
- **Queue depth is no throttle** (verified, flow 1 refusal 5).
- **[MWE] Queue removal.** A `queue-failed` PR whose head is still green is
  re-armed; a head is re-armed at most after 2 identical queue removals, then
  it is a fixer round (verified, T-2870; flow 1 §4 step 4). A red head after
  removal is a fixer round.

## 6. Reading GitHub: the truth, the cadence, the rate limit [S]

**GitHub is the truth for merges** (confirmed and verified, G9: the
experiment's trail missed 16 % of merges, about 74 % after 12-16). The core
never infers a merge from a worker's word, a brief or its own arm call; it
records what GitHub reports (J47).

**One reader, cached, rate-aware.** The evidence (verified,
`PuddleDarkFactory/03-machinery/inventory.md`, `gh-cached.sh`, T-2078,
2026-11-18): "every worker and tick phase shares one answer (2026-11-18: 14 bare
pollers took the API budget to 0)"; the fix was a shared answer cache with a
60 s TTL and per-call flock and a 120 s backoff on 403/429, and it refused every
write. `pr-status.sh` read all open task PRs with one GraphQL call plus one
rules call (verified, same inventory, T-419). The core makes this structural:

- **The core is the only GitHub client.** Workers have no `gh` and a token that
  can only push their branch ([flow 5 §3.9](flow-05-jobs-and-runtimes.md#39-github-tokens-per-job)),
  so there are no bare pollers to add up (confirmed: hosts hold no long-lived
  credentials; the single reader **judgment**, F6-J8).
- **One query per repo per poll** reads every open factory PR (head, checks
  with their required flag, mergeability, auto-merge, queue entry, merge
  commit), plus the integration branch's head runs (**judgment**, F6-J8). In the MWE
  the reader also reads the paths each PR changes (below), the jobs that a goal's static
  check names, and the release run of a `releasing` milestone
  ([flow 11 §8.2](flow-11-generators-goals.md#82-the-release-run)).
- **One PR that cannot be read** (**judgment**, F6-J17). GitHub answers a query
  in which one tracked PR does not resolve (it was deleted, or the token cannot
  see it) with the data of the other PRs and an error whose `path` names that
  PR's alias. The reader keeps the others and records `gh.pr_unreadable` for
  that PR once, with the reason of the first poll that failed. A later poll
  that fails for another reason records nothing, so the alert does not end and
  start again. The landing record keeps its last observation, and the alert
  `pr-unreadable` names the PR until an observation of it is recorded again. An
  error with no path, or with a path that names no tracked PR, fails the whole
  poll.
  - **No read is no fact.** A PR that an answer does not hold was not read. The
    arm and the disarm read the PR first (§2 step 5); while it is unreadable
    they fail, write nothing and record nothing. The intent stays in the outbox
    and is tried again, with the wait of any failed effect. So `lander.disarmed`
    is recorded only after GitHub showed auto-merge off or accepted the call
    that turns it off (J125).
  - **A disarm never waits longer than 30 s** (**judgment**, F6-J20). The wait
    of a failed effect doubles from 1 s to 5 min. A disarm is what keeps GitHub
    from merging a head nobody attested, and auto-merge stays on for as long
    as it waits, so its wait doubles to 30 s only. This holds whatever made it
    fail: an unreadable PR, a 5xx, a lost connection or an answer of the wrong
    shape. A rate limit is the one exception, and the disarm waits it out. A
    used-up REST budget is none, because a disarm is GraphQL.
    No recorded event ends the wait early. A new observation of the PR could,
    but after an outage the first good poll may have nothing new to record,
    so only the cap is sure. An arm keeps the 5 min cap: a late arm lands a PR
    later and merges nothing unattested. The effect runner makes one call at a
    time, so three more rules share it out. A disarm that was not tried yet
    goes before every other due effect, whatever its place in the outbox.
    After a disarm fails, one other due effect has its turn before a disarm
    that failed before, and of those disarms the one that has been due the
    longest goes first: two disarms that each took 30 s to fail were otherwise
    due again in turn, and no other effect ran at all. And every call to GitHub
    ends after 30 s, with 10 s for the connect: a call that never ended held
    back every effect behind it.
  - **An answer of the wrong shape is no read either** (**judgment**, F6-J19).
    A PR whose answer lacks a field the core acts on (its state, draft flag,
    auto-merge request, queue entry, merge commit or status rollup), or holds
    a state the core does not know, a check with no kind, or a check run or
    status with no name, is unreadable, with the reason "the answer's pull
    request is not of the shape the core reads". The core takes no default for
    such a field: a default would be a fact that GitHub never stated, such as
    "auto-merge is off". Two shapes without checks are GitHub's own and read
    as a PR with no check: a null status rollup, for a commit that no check
    reported on, and an empty list of commits. A null in the list of checks
    and a check of a kind the core does not know are left out, and the PR is
    read. Such a check has no name, so it passes nothing: a required check
    passes only by its own name. As a wrong shape it made the PR unreadable for
    as long as the check was there, and a push to it was not seen. For the same
    reason an answer that is not the list the core asked for fails its call and
    is tried again: the branch rules, the open PRs, the rulesets, a ruleset's rules, and the `errors` of a GraphQL
    answer. Read as an empty list, each would say "no check is required", "no
    PR is open" or "no error". A mutation counts as done only when its answer
    holds its own payload.
  - **A PR deleted for good** never reads again. Its alert stays, and the core
    does not clear it. Its task stays `running`. `unstick` refuses the task
    unless the PR was last seen red, conflicting or queue-failed (J98): the
    record keeps the state of its last observation.
- **The changed files are read apart** (**judgment**, F6-J23). The poll's query asks only
  for the number of changed files. The list has calls of its own: one REST call per 100 files,
  and one read of the PR's head after the last page.
  - A call that fails leaves only the list of its own PR incomplete. In the poll's query, an
    error below the list of open PRs would fail the whole poll. So would a list that takes
    GitHub longer than the [10 s it gives a request](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api#timeouts).
    A page is a REST read, so a used-up REST budget holds back no disarm: that is GraphQL. Every
    other rate-limit answer to a page holds back every call of the core, a disarm too, because it
    is a limit on the token and not on the list (see the rate limit below).
  - The reader keeps the list per PR, in memory. It starts from the first page again when the
    head, the base branch or the number of files changed, and after a restart of the core.
  - The first complete list at a head is used at once, and the next poll reads it once more. The
    second list replaces the first one and stays. The reason is a guess about GitHub: it could
    move the head of a PR before the PR's list of files. If the old and the new head change
    equally many files, the old list then looks complete. Nobody saw this happen. While the
    second read fails, the first list stands.
  - All lists of one poll together take 30 s at most, because the poll's other facts wait for
    them, and one of those can be a push that needs a disarm. A list that did not fit is
    unknown. The reader keeps the pages it has, and the next poll goes on from there.
  - The PR that waited longest for its list goes first. So a list that did not end goes after the
    others in the next poll, and a list that never comes does not stop the others. It still makes
    each poll 30 s longer. A list that the end of the poll cut off keeps its place in the order,
    unless it went first: the time that was left can be too short for any list.
  - A list that the reader asked for in vain is asked for by the next poll, then by the second
    poll after that, the fourth, and so on, up to one poll in 32. This bounds what a list that
    never completes costs: at most 30 pages and one read of the head in 32 polls, about half an
    hour at 60 s. A new head, base branch or number of files starts from the first try, and so does
    a restart of the core. A call that a backoff refused does not count, and neither does a list
    that kept its place in the order.
  - The reader keeps nothing of a PR that is closed or merged.
  - The pages do not say which head they are of. So the reader reads the PR's head after the last
    page, and drops the pages if it is not the head that the poll saw. The next poll starts from
    the first page.
  - The last page is the first one with fewer than 100 entries, or page 30. Pages that do not
    make one list are dropped too. If the diff changes between two pages, a file can come twice
    in place of another one. That is why the reader counts different files.
  - The read before an arm or a disarm (§2 step 5) does not ask for the files, because no
    rule of an arm reads them. So an arm and a disarm do not wait for a list.
  - The cost (measured 2026-12-23, `rateLimit { cost }`, public repos with 5 and with 20
    tracked PRs): the poll's query costs 2 points with and without the number of files. Each
    page of files is 1 request of the REST budget, and the read of the head is one GraphQL call.
    A page holds the text of the diff too: 0.1 to 1 MB, and about 2 s for a page of 1 MB. The
    reader keeps the paths only.
- **Cadence** (**judgment**, F6-J8): every 60 s per repo while any of its PRs is
  `open`, `green`, `armed` or `queued`, or a fix row waits on an integration-branch run
  (§7); every 5 min otherwise. 60 s is the experiment's TTL (verified). There
  are no webhooks: the core sits behind the internal traefik with no inbound
  route from GitHub.
- **Rate limit** (**judgment**, F6-J8): the reader tracks the remaining budget
  from the response headers. On a 403 or 429 it honours `Retry-After` or the
  reset header; without one it backs off 120 s (verified, `gh-cached.sh`),
  doubling to a 15 min cap. Under 20 % of the hourly budget left, the cadence
  drops to every 5 min for all repos. REST reads use conditional requests
  (`If-None-Match`).
  - REST and GraphQL have an hourly budget each, and GitHub names the one it speaks of in
    `x-ratelimit-resource` (`core` or `graphql`). When an answer says that the budget of its own
    call is used up (`x-ratelimit-remaining: 0`, no `Retry-After`), only the calls on that budget
    wait for the reset. Every other limit holds back every call: a `Retry-After`, a secondary
    limit, and an answer that does not name the budget.
  - So a used-up REST budget does not hold back a disarm or a dequeue, which are GraphQL. It does
    hold back the opening of a PR, the repo settings and the lists of changed files.
  - A poll goes on too, and sees a push. Its one REST read before the query is the branch rules,
    and the last rules that the reader read stand while the budget is used up. After a restart of
    the core there are none, and the poll takes no default for them. Then each poll of that repo
    is rate limited until the reset, and the core sees no push in that time (open).
  - `rate_remaining` is the GraphQL number, because the polls are paid from that budget. No event
    records what is left for REST.
- **While backing off,** rules use the last recorded observation, and the UI
  shows "GitHub stale since <UTC>". Arming is safe on a stale observation
  because the arm call fails unless the head is the pre-checked one; a merge
  is never assumed from a stale one (**judgment**, F6-J8).
- **Recorded when it is news to the core.** An observation is recorded as
  `gh.pr_observed` when it differs from the last recorded one for that PR, or
  when its auto-merge differs from what the core believes. The second case is
  there because the core's own read-backs move that belief with no
  observation: after `lander.disarmed` the core holds auto-merge off, and
  after `lander.armed` on, whatever the last observation said. If someone
  turns auto-merge on again before the next poll, or GitHub drops it, that
  poll's answer can equal the last recorded one. Skipped, it would leave the
  core at "off" while GitHub merges the head, or at `armed` for good. The
  poller compares the answer with a state that is older than the answer, so
  the answer is the later word. A poll with no news records one `gh.poll`
  event per repo with the time and the rate budget. Rules read only recorded
  observations, so a replay reaches the same verdicts (**judgment**, F6-J9,
  revised 2026-12-22; J47).

## 7. Done semantics

- **A task's PR work is done when GitHub says merged.** A `running` row whose
  every PR in `prs` is `merged` and with no landing in progress closes `done` by
  the computed path, provided its brief validates (confirmed, flow 1 §2:
  "computed: every PR in `prs` merged and no land process"; brief, T-3029). A
  worker's `finish` result alone never closes a row that has a PR (refusal 6).
- **[MWE] A fix counts only when the integration branch is green.** A fix row closes `done`
  only when the first completed run of each required workflow on an
  integration-branch commit that contains the fix's merge commit is green. If
  the workflow only runs on dispatch or schedule, the core dispatches it
  (verified, the `ci-fix` trap; flow 1 §4 step 5). Until then the row stays
  `running`, holding no reservation (**judgment** for "first run containing the
  merge commit", F6-J10).
- **A PR closed unmerged by an actor other than the core** (confirmed
  principle 2026-12-20, decision B: the factory clears stuck tasks itself;
  the rule **judgment**, J80): `task.pr_unlinked` removes it from `prs`, and the
  task requeues fresh from its brief, so its next attempt opens a new PR. The
  requeue does not count toward RELAUNCH_MAX and has no backoff. A close is this
  case unless the core requested it (next item).
- **[MWE] The core closes the PRs of a row that ends without merging them**
  (**judgment**, F6-J14). A row can end with an open PR in two ways: it closes
  `done` with `finished_by`, for example after a redesign, or it is dropped. Its
  follow-ups or its new option replace that PR, and nobody else would close it. In
  the transaction that ends the row, the core appends `pr.close_requested`. The
  effect runner takes the PR out of the merge queue, disables auto-merge and closes
  it, and the read-back is `pr.closed`. If GitHub merged the PR first, the read-back
  is that merge, and the core does nothing more. The branch stays, so that a
  follow-up can read its commits. Nothing deletes it in the MWE.
- **[MWE] A `fix_of` row whose PR is closed, by anyone, is dropped** with reason
  `pr-closed`, also while it is `running`. The core cancels its attempt
  (**judgment**, F6-J14). A fix counts only after its PR has merged, so the row
  could never be `done`.

## 8. Cleanup

(Flow 1 §6: build output leaves the same tick a row becomes `done` or
`dropped`, never at `blocked`; merged tasks' worktrees are reaped, never a
running or queued row's directory, a directory in use, or a landing in
progress.)

- **[S]** On a task's `done` or `dropped`, the core appends `cleanup.requested
  {task_id, host_id, paths[]}` for every host that held one of the task's
  attempts, with the worktree paths from the attempts' `Started` events, and
  sends `Cleanup` on that host's stream ([flow 5 §3.1](flow-05-jobs-and-runtimes.md#31-service-definition))
  (**judgment**, F6-J11).
- The daemon removes a worktree only if no process has its cwd under it and no
  attempt of the task is running on the host; it removes the local branch and
  prunes the worktree list, then reports `CleanupDone {task_id, removed[],
  kept[{path, reason}]}` (the experiment's `task-cleanup-merged.sh` keep rules,
  verified: unpushed commits, dirty tree, live process, running row). A kept
  path raises an alert, never a forced delete (**judgment**, F6-J11).
- A host that is offline gets the request when it re-registers (commands are
  re-sent from `last_cmd_seq_applied`, flow 5 §3.2).
- The remote branch is deleted by the repo's automatic head-branch deletion
  (§3) when its PR merges. The branch of a closed PR stays (§7).

## 9. Red, conflict and late red

| signal | [S] | [MWE] | [v1] |
|---|---|---|---|
| `red` PR (a required check failed on the head, with `review` read from the core's own verdict as in §1, and no live attempt on the PR) | an alert; the driver clears it with a logged `unstick` (J80) | a P0 fixer row (`fix_of`), fresh per round, per [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder); the full ladder, with the investigator and the redesign escalation (confirmed 2026-12-22, J52-Q3: J52's single-round cut is dropped) | same |
| `conflict` | an alert; the driver's `unstick` (J80) | a fixer round: a `fix_of` row (a conflict counts as a round, flow 1 §3; confirmed 2026-12-20, decision F) | the lander re-lands a conflict PR it landed itself, one try per head (verified, T-2134; v1 confirmed 2026-12-20, decision F), as a mechanical daemon action job with no runtime (**judgment**, F6-J12) |
| `queue-failed` | an alert; the driver's `unstick` (J80) | §5 | — |
| `closed` unmerged by a non-core actor | requeue fresh, not counted (§7; J80) | same; its open `fix_of` rows are dropped (F6-J14) | same |
| precheck `refused` (P3) | — | a P0 fixer row (§4) | — |
| red develop | an alert | an alert | a P0 red-develop fixer row at once (flow 1 §3) |
| late red (a non-required check fails after merge) | — | — | a P1 row linked by `late_red_of` (J25) |

"No live attempt on the PR" replaces the experiment's attended predicate
(`lib-attended.sh`: a process, a brief commit, a launch stamp, with 60/90-minute
windows) with a structured fact: no attempt of a job whose `pr` or task `prs`
holds the PR is `assigned`, `accepted` or `running` (confirmed 2026-12-20,
decision E; F6-J13). The time windows and their knobs are not ported. A new
fixer row is not created while a non-terminal `fix_of` row for the same PR head
exists (**judgment**, J79).

**The skeleton's `unstick`** (**judgment**, J80, J98, from decision B). The
skeleton has no fixer, so the driver clears a red, conflicting or queue-failed
PR with `core task unstick <task> --reason …`: the core creates a **new worker
job** for the task, working on the task's PR branch, whose first attempt has
reason `unstick` and carries the brief and the failing run in its prompt. The
job is placed outside the launch-queue check (the task is `running`, not
`queued`), though the gates of
[flow 4 §4](flow-04-scheduling.md#4-the-gates) for it still apply (F4-J33); the
unstick is not a death and counts toward no relaunch cap. It is an event with
`actor=driver`, class `unstick`, and so counts against the handover
([06-building-blocks.md — Driver](../06-building-blocks.md#driver-bootstrap-operator)).
In the MWE the fixer ladder clears these PRs, and `unstick` stays as a surgical
command that needs an open surgery
([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)).

## 10. Transitions of the landing record

| from → to | trigger | guard | action | label |
|---|---|---|---|---|
| — → `open` | `pr.opened` | attested head (§2) | `task.pr_linked`; task `waiting-on-pr` | confirmed |
| `open` → `green` | observation, or the core's review verdict [MWE] | all required checks pass on the head; for `review`, the core's own verdict is `pass` or `notes` | pre-check | judgment (F6-J1, F6-J16) |
| `open`/`green` → `red` | observation, or the core's review verdict [MWE] | a required check failed on the head; for `review`, the core's own verdict is `block` | §9 | verified (flow 1 §3) |
| `green` → `refused` | pre-check | a P-rule fails | §4 | per row of §4 |
| `green` → `armed` | `lander.armed` | pre-check passed; no hold; auto-merge off before | auto-merge on, the armed head recorded | confirmed |
| `armed` → `green` | `lander.disarmed` | the head moved, a live attempt holds the PR, or the core did not arm it (§5) | auto-merge off; pre-check again | judgment (J125) |
| `armed` → `queued` | observation | queue entry present | — | judgment |
| `queued` → `merged` | observation | `merged` with a merge commit | flow 1 computed `done`; cleanup | confirmed (G9) |
| `queued` → `queue-failed` | observation | removed from the queue | §5 | verified (T-2870) |
| any open state → `conflict` | observation | mergeability `conflicting` | §9 | verified (flow 1 §3) |
| any non-merged → `open` | observation | the head changed | re-run checks and pre-check | judgment (F6-J7) |
| any → `closed` | observation | closed unmerged by a non-core actor | `task.pr_unlinked`; the task requeues fresh, not counted (§7) | judgment (J80) |
| any non-merged → `closed` | `pr.closed` | the core requested it, so the row is already terminal | the PR's open `fix_of` rows are dropped (§7) | judgment (F6-J14) |

## 11. Event catalogue

Inputs and decisions as in [flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue)
(**judgment**, F6-J9).

| event | type | producer | fields |
|---|---|---|---|
| `repo.enrolled` | input | user / driver | `repo`, `integration_branch`, `installation_id` (the GitHub App installation), `spec_paths[]`, `own: true` ([04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification), J86) |
| `repo.settings_applied` | decision + read-back | core | `repo`, `ruleset`, `required_checks[]`, `auto_delete_branches` |
| `pr.open_requested` | decision | core | `task_id`, `job_id`, `attempt`, `repo`, `branch`, `head_sha` |
| `pr.opened` / `pr.updated` | input (read-back) | GitHub via core | `task_id`, `repo`, `number`, `head_sha` |
| `task.pr_linked` | decision | core | `task_id`, `repo`, `number` — the one event that adds a PR to `prs` (J93) |
| `task.pr_unlinked` | decision | core | `task_id`, `repo`, `number`, `reason` (`closed-unmerged`) (J80) |
| `pr.head_attested` | decision | core | `repo`, `number`, `head_sha`, `job_id`, `attempt` — a fixer's (or `red`-mode investigator's) new head (J93) |
| `pr.close_requested` / `pr.closed` | decision / read-back | core | `task_id`, `repo`, `number`, `head_sha`, `reason`: `finished-by` or `dropped` (F6-J14) [MWE] |
| `review.status_requested` / `review.status_posted` | decision / read-back | core | `repo`, `pr`, `sha` (the head or the queue commit), `head_sha`, `state`, `judgment_id` (F6-J15) [MWE] |
| `gh.pr_observed` | input | GitHub via core | the observation of §1. v3 added `changed_files` and the queue entry's `commit_sha`. A stored v1 or v2 reads with unknown files and no commit |
| `gh.pr_unreadable` | input | GitHub via core | `repo`, `pr`, `reason` (at the first poll that failed: GitHub's message, or the core's own words when the answer held no such PR or one of a shape the core does not read, F6-J19): a tracked PR that a poll could not read, recorded once until the PR reads again (F6-J17) |
| `gh.branch_run_observed` | input | GitHub via core | `repo`, `branch` (the integration branch), `head_sha`, `workflow`, `conclusion`, `run_id` |
| `gh.poll` | input | core | `repo`, `polled_at`, `rate_remaining` (of the GraphQL budget), `changed: false` |
| `gh.rate_limited` | input | core | `repo`, `status`, `retry_after_s`, `until`. A poll of the repo failed on a rate limit, and the next one waits until `until`. A used-up REST budget that a poll could do without records nothing |
| `lander.precheck_refused` | decision | core | `pr`, `head_sha`, `rule` (P1–P8), `binding_fact` (e.g. the deleted ids) |
| `lander.arm_requested` / `lander.armed` | decision / read-back | core | `pr`, `head_sha` |
| `lander.rearmed` | decision | core | `pr`, `head_sha`, `removal_count` |
| `lander.disarm_requested` / `lander.disarmed` | decision / read-back | core | `pr`, `head_sha`, `reason`: `head-moved`, `live-attempt` or `not-armed` (J125, built); `landing-stop` (J84, not built) |
| `lander.merge_requested` / `lander.merged` | decision / read-back | core | `pr`, `head_sha` — the fallback direct merge on a repo without a queue (J84) |
| `ci.dispatch_requested` | decision | core | `repo`, `workflow`, `ref` (fix-done check) |
| `cleanup.requested` | decision | core | `task_id`, `host_id`, `paths[]` |
| `cleanup.done` | input | daemon | `task_id`, `host_id`, `removed[]`, `kept[]` |
| `alert.raised` | decision | core | `kind` (`pr-red`, `pr-conflict`, `pr-unreadable`, `cleanup-kept`, `github-stale`, and `review-mismatch` [MWE]), `subject`. A PR closed unmerged raises no alert: the requeue is its handling (§7; J80) |

Task transitions (`task.state_changed` to `done`, `task.created` for fixer rows)
are flow 1's events, appended in the same transaction as the observation that
caused them.

The release run's events, `release.run_requested`, `gh.release_run_observed` and
`gh.job_observed`, are in
[flow 11 §11](flow-11-generators-goals.md#11-event-catalogue).

## 12. Refusals

1. **Opening a PR from an unattested head** — refused (confirmed: the core
   opens PRs from the daemon's branch report; the attestation judgment, F5-J13).
2. **Arming a head that the current attempt did not attest** — refused, P1
   (J57).
3. **A PR deleting a spec id that a goal cites, `withdrawn` goals not counted** —
   refused, P3 (confirmed, G31; the exception judgment, F11-J15).
4. **Arming with a required check not passing, under a STOP scoped to
   `landing`, on a draft, or on a repo not configured as own** — refused (P2,
   P5–P7).
5. **A direct merge on a repo with the merge queue, or any force-push** — no
   code path (verified, D-229; confirmed, merge queue; the fallback merge of §3
   only where the queue is not available, J84).
6. **`done` for a row with a PR before GitHub reports the PR merged** — refused;
   done is computed from recorded observations (confirmed, G9; flow 1 §2). A
   `finished_by` close is the exception, and the core then closes the PR (F6-J14).
7. **A fix row `done` before the next integration-branch run is green** — refused
   (verified, `ci-fix` trap; flow 1 refusal 14).
8. **Re-arming a head after 2 identical queue removals; re-landing a head
   twice** — refused (verified, T-2870, T-2134; flow 1 refusal 16).
9. **A GitHub write by a worker** — no code path: its token can only push its
   branch (confirmed, walking-skeleton points).
10. **A rule reading GitHub live inside a decision** — no code path; only
    recorded observations are read (J47).
11. **Deleting a worktree with a live process, of a running or queued row, or
    of a `blocked` row** — refused (verified, T-1021, T-1161 keep rules; flow 1
    §6).
12. **Merge-queue depth as a launch throttle** — no code path (verified, flow 1
    refusal 5).
13. **Closing the PR of a row that is not terminal** — no code path (F6-J14).
14. **The core posting a `review` status from a job that worked on the PR, or for a head
    that the job did not read** — no code path (F6-J15). Others can post one
    ([§3.2](#32-who-can-post-the-review-status-mwe)).
15. **Arming a PR on a `review` status that is not the core's own verdict on that head** —
    refused, P8 (F6-J16).

## 13. Judgments introduced by this flow

- **F6-J1** — the landing record and its states.
- **F6-J2** — PR title, body and the core's own token per call.
- **F6-J3** — every GitHub write as recorded intent → idempotent call →
  recorded read-back.
- **F6-J4** — repo setup (ruleset, `merge_group` triggers, automatic branch
  deletion) as a core action; required checks read from GitHub; the green
  rule.
- **F6-J5** — pre-check rules P2, P4, P6 and the refusal holding until the head
  changes.
- **F6-J6** — spec-id deletion check against base, cited by any goal that is not
  `withdrawn`; refusal
  → P0 fixer row with the ids.
- **F6-J7** — a new head is pre-checked and re-armed.
- **F6-J8** — the single GitHub reader: one query per repo, 60 s / 5 min
  cadence, 120 s → 15 min backoff, 20 % budget floor, conditional REST reads,
  stale-observation rules; a used-up budget (REST or GraphQL) holds back its own calls only.
- **F6-J9** — observations recorded on change, plus a `gh.poll` heartbeat.
  Revised 2026-12-22: "change" is measured against the last recorded
  observation and against what the core believes of auto-merge.
- **F6-J10** — "first run containing the merge commit" for fix-done. (A
  closed-unmerged PR requeues the task fresh: J80, replacing this flow's
  earlier alert.)
- **F6-J11** — cleanup per host from the attempts' worktree paths, keep rules,
  kept → alert.
- **F6-J12** — [v1] conflict re-land as a mechanical daemon action job (the
  v1 placement is confirmed, decision F).
- **F6-J13** — "no live attempt on the PR" as the unattended predicate
  (confirmed 2026-12-20, decision E).
- **F6-J14** — the core closes the open PRs of a row that ended by `finished_by` or
  a drop, and drops the `fix_of` rows of any closed PR.
- **F6-J15** — the `review` job in the MWE (the job itself confirmed 2026-12-22): once
  per head, after the other required checks; its payload, the previous verdict in its prompt, its status on the head and on
  the queue commit, and the `statuses:write` permission.
- **F6-J16** — for a PR with a landing record, `green`, `red` and P8 read the core's own
  review verdict on that head, and so does flow 1's `red` rule. The check `review` stays unpinned in the MWE, with the risk of §3.2
  (accepted by the user 2026-12-22) and the alert `review-mismatch`.
- **F6-J17** — a tracked PR that one poll cannot read is recorded as
  `gh.pr_unreadable` and raises `pr-unreadable` for that PR alone; the rest of
  the poll is recorded as usual. The first reason stands until the PR reads
  again. An arm or a disarm of an unreadable PR waits and records nothing. A
  PR deleted for good keeps its alert, its task stays `running`, and `unstick`
  refuses it unless the PR was last seen red, conflicting or queue-failed.
- **F6-J18** — a ruleset that requires no check makes no head `green`. A
  config that names no required check is refused, and so is a settings
  read-back that lacks a check the config asked for.
- **F6-J19** — an answer of the wrong shape is never read with a default: a PR
  that lacks a field the core acts on is unreadable, and a list or an `errors`
  value of another shape fails its call. A null check and a check of an
  unknown kind are left out.
- **F6-J20** — a failed disarm waits at most 30 s, where another effect waits
  up to 5 min; a disarm not tried yet goes before every other due effect, and
  after a failed disarm one other effect has its turn; and every call to
  GitHub ends after 30 s.
- **F6-J21** — `core repo add` refuses a repo name that GitHub does not allow;
  the rule is not applied to a replayed log.
- **F6-J22** (2026-12-22, revised 2026-12-23): `changed_files` is complete, with every path
  that the PR touches and so the old path of a renamed file, or unknown. Unknown never makes the PR unreadable. A rule reads
  unknown as "the PR may change any file of its repo".
- **F6-J23** (2026-12-23): the changed files are read by calls of their own, until two polls had
  the whole list of a head, base branch and number of files. The second read rests on a guess
  about GitHub. A read that a poll did not end goes on in the next one. A list that fails is
  asked for ever less often, up to one poll in 32. The read before an arm or a disarm
  does not ask for them.

Registered globally on 2026-12-20: J79 (`fix_of` rows), J80 (stuck PRs and the
skeleton's `unstick`), J98 (the `unstick` job and the skeleton's relaunch
cap), J84 (the merge path: queue fallback and the landing
STOP's disarm), J93 (event and branch naming); J96 (the landing STOP holds P0
fixer PRs too).

## 14. UI view

Rendered from state (confirmed 2026-12-13); layout **judgment** (F6-J1).

| where | the user sees | the user can do |
|---|---|---|
| Task row (`running`, `waiting-on-pr`) | each PR in `prs` with its landing state, the head sha and whether it is the attested one, required checks with conclusions, armed/queued since, the last pre-check refusal with its binding fact | read the PR; drop the task |
| Landing panel | every open factory PR by landing state; the GitHub reader's last poll, rate budget and "stale since" | a STOP scoped to `landing` (flow 3) |
| Alerts | red and conflicting PRs (skeleton), cleanup kept paths, GitHub stale | acknowledge |

## Open questions

None for the MWE. The user confirmed both defaults on 2026-12-22: the core runs the
`review` job ([§3.1](#31-the-review-job-mwe)), and the risk of the unpinned check is
accepted ([§3.2](#32-who-can-post-the-review-status-mwe)).

None for the skeleton. The red-develop fixer, late red and conflict
re-land are [v1] and follow flow 1's rules, marked in §9. The installation
token's 1 h expiry is verified (GitHub docs, decision D;
[flow 5 §3.9](flow-05-jobs-and-runtimes.md#39-github-tokens-per-job)); the
skeleton setup checks the refresh per push and the merge-queue eligibility
([04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification)).
