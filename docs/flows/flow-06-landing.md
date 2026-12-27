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
(§9). Of this, the review job (§3.1), the core's own verdict as the only one that counts (§3.2,
P8 in §4) and the posted status (§3.3) are built, with the commit of the queue entry (§1) that
it needs. `changed_files` (§1) is built, and the overlap gate of flow 4 reads it. The core closes
the PRs of a row that ended (§7), except by the rule for `fix_of` rows.*

*Extended 2026-12-23, before the `review` job was built, and not reviewed by the user: §3.1 to
§3.5, the landing state on a repo that requires `review` (§1), the cleanup of a job without a
task (§8), and four open questions.*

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
| `refused` | the pre-check refused the head (§4); holds until the head or the refused fact changes (F6-J71) |
| `armed` | auto-merge enabled by the core's `lander.armed` for this head (the record keeps that head; GitHub pins none, J125), and the core's own review verdict on it passes [MWE] |
| `queued` | in the merge queue, or just merged by it while GitHub still shows the PR as open (§5, F6-J120) |
| `merged` | GitHub reports it merged into the integration branch, with the merge commit |
| `merged-elsewhere` | GitHub reports it merged into another branch, so the work has not landed (§7, F6-J186) |
| `red` | a required check failed on the head, or the core's own review verdict on it is `block` [MWE] |
| `queue-failed` | removed from the merge queue without a merge, also when no poll saw the entry (§5, F6-J120) |
| `conflict` | GitHub reports a merge conflict with the base |
| `closed` | closed without merging |

**On a repo whose recorded ruleset requires `review`** [MWE] (**judgment**, F6-J27) the state
has a second input, the core's own verdict on the record's head (§3.1). Every check or
status named `review` in the observation is ignored, in any case (F6-J60), and the verdict
takes its place:
`block` is a failed check, `pass` and `notes` are a passed one, and no verdict is a check
that has not reported. One pure function computes the state from the record, the ruleset and
the verdict. Four folds call it, on every repo: `gh.pr_observed`, `judgment.recorded`, and for
every landing record of the repo `repo.settings_applied` and `gh.rules_observed`, which is
what a poll read of the ruleset (§6, F6-J64). So a verdict moves the PR in its
own pass, without a new observation. A PR that was seen before the ruleset was read back does
not stay `open` until its next change. And a ruleset that starts to require `review` takes
`green` and `armed` from a head without a verdict at once. Otherwise P8 would refuse that head, with an alert for one that only waits for its review (§4). An arm that was requested and not
read back is forgotten then, and one that was read back is taken back (§5, F6-J61).
When several states fit, the first of this order holds: `merged` or `merged-elsewhere`, `closed`, `conflict`,
`queued`, `queue-failed`, `red`, `refused`, `armed`, `green`, `open`.

**GitHub observation** — `{repo, pr, head_sha, base, state, mergeable, checks[{name,
required, conclusion, run_id}], merge_state, auto_merge (on or off; GitHub names no head for it),
queue_entry{state, enqueued_at?, commit_sha? [MWE]}, last_removal, merge_commit_sha?, changed_files? [MWE],
observed_at}`, where `observed_at` is the time at which the core asked (F6-J62), recorded as an event before any rule reads it (confirmed: merges
reconciled from GitHub as recorded events, G9; J47).

`merge_state` is what GitHub says of a merge of the head now, its `mergeStateStatus`
(**judgment**, F6-J90). An observation answers one question with it: **could GitHub merge the head
now?**

| `mergeStateStatus` | GitHub's words for it | could merge |
|---|---|---|
| `CLEAN` | "Mergeable and passing commit status" | yes |
| `HAS_HOOKS` | "Mergeable with passing commit status and pre-receive hooks" | yes |
| `UNSTABLE` | "Mergeable with non-passing commit status" | yes, or no while a check of the head still runs |
| `BLOCKED`, `BEHIND`, `DIRTY`, `DRAFT` | the merge is blocked, the head is out of date, it has a conflict, it is a draft | no |
| `UNKNOWN`, a new word, no answer, or an event stored before v4 | "The state cannot currently be determined" | not said |

- The words are of GitHub's GraphQL schema (read 2026-12-23). GitHub's own `gh pr merge` merges at
  once in the same first three states.
- `UNSTABLE` with a check that still runs is a no, because the trial of 2026-12-23 showed it on a
  head whose code scanning rule still waited for the scan (§5).
- An answer that says nothing never makes the PR unreadable, and no rule acts on it. The poll asks
  for the field under an alias of its own, because the schema has it as never null: an error on it
  takes the whole alias, and with it whatever else was asked for there.
- **What it costs.** As a rule no request: it is one more field of the poll. The query costs 2 points
  of the rate limit with it and without it (measured 2026-12-23 on three repositories with 77 to 100
  open PRs). It does cost GitHub time. In the list of open PRs it failed each of seven queries of
  rust-lang/cargo, which has 100 of them, with `RESOURCE_LIMITS_EXCEEDED` or a 502. Two of
  seven failed without it. So the poll asks for it only for the PRs that the core tracks. For three
  tracked PRs of that repository it made no difference: 2 of 15 queries failed with it, and 2 of 15
  without it. With 20 tracked PRs on two very large repositories 2 of 4 queries failed with it, each
  with a 502, and 0 of 4 without it.
- **A query that times out costs more.** GitHub ends it with a 502 or 504, or with status 200 and an
  error that has no type and no path ("This may be the result of a timeout"; reported, not measured
  here). For a timeout it takes additional points from the budget of the next hour
  ([its documentation](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api),
  read 2026-12-24). It does not say how many.
- **It never costs the poll.** If GitHub fails the field alone, the PR reads with "not said". If
  GitHub fails the whole query, with a 5xx or with an error in an answer of status 200, a poll with
  tracked PRs asks once more without the field and without `last_removal`, and each PR reads with
  "not said". A 401, a 403, a rate limit and a refusal would come again, so the poll asks once
  (**judgment**, F6-J122). Open: on a repository where every query with the field fails, no head is
  armed again after GitHub left it out of the queue, and no alert says so.

`last_removal` is the last time that the merge queue let go of the PR, by GitHub's timeline
(**judgment**, F6-J120): `never`, `{at, reason, failed[]}`, or `unknown` when GitHub does not say it or the
event was stored before v5. A queue can fail a head in seconds, and then no poll shows its entry (§5).

- **What GitHub says there** (measured 2026-12-24, 1,145 removals on 3,600 PRs of 12 public
  repositories). `merged` 1,024, `failed_checks` 78, `manual` 18, `merge_conflict` 15, `checks_timed_out` 6,
  `stack_invalidated` 2, `queue_cleared` 1, `invalid_merge_commit` 1. `reason` is free text without
  a documented list. A person did each `manual` and `queue_cleared`, and GitHub's own bot the rest.
  The webhook `pull_request.dequeued` has a list, in GitHub's REST description, with other words, such as
  `CI_FAILURE` and `BRANCH_PROTECTIONS`. No answer of the timeline had one of those.
- **`failed`** names the checks that did not pass on the commit of the queue (**judgment**, F6-J183). It is
  read from `beforeCommit`, which is that commit and not the head of the PR: on PR 137 of this repository it
  is the merge commit `495d70e`, and the head was `e619341` (read 2026-12-25). For the three
  `failed_checks` there it names the checks that failed, such as `mutants (4/5)` and `gates` on PR 50. After a
  `merge_conflict` there is no such commit. The list is empty then, when GitHub leaves it out, and in an event
  stored before v6. A later answer about the same removal can add checks and takes none away.
- **It names no head.** So the landing record holds
  the latest one that it knows of, and only a later one can be about the head (§5). "Later" compares
  two times of GitHub's clock. An answer can be older than the one before it, and then names an
  earlier removal or none.
- **What it costs.** No request: it is asked for the tracked PRs, under an alias of its own. The
  query costs 2 points with it and without it for up to 10 tracked PRs of this repository, 3 points
  and not 2 for 20, and 3 both ways for 40. It took 1.6 to 3.2 s without it and 1.6 to 2.8 s with it
  (medians of 6 each). Very large repositories fail such a query now and then anyway. With 3 tracked
  PRs of rust-lang/cargo 1 of 3 failed with it, and 1 of 3 without it. With 20 there and 20 of
  zed-industries/zed 2 of 6 failed with it, and 5 of 6 without it. These are too few to compare.
  With the checks of the queue's commit the query costs the same: 2 points for 1, 3 and 10 tracked PRs of
  this repository and 3 for 20, with them and without them (measured 2026-12-25, 3 tries each).
- **It never costs the poll.** It fails alone, or is left out of the second try, as `merge_state`.
- An answer that leaves out what the last recorded one said is no news for it (§6, F6-J121).

`queue_entry.commit_sha` is the head commit that GitHub names for the PR's entry in the
merge queue (GraphQL `mergeQueueEntry.headCommit`), or null while GitHub names none. The
core posts its verdict there too (§3.3). It is the commit of the queue's ref (verified,
2026-12-23: for PR 34 of this repo in the state `AWAITING_CHECKS` it was the commit of
`gh-readonly-queue/master/pr-34-<base sha>`, and `baseCommit` was the sha in that name).

`queue_entry.enqueued_at` is when GitHub put the head in the queue (GraphQL `mergeQueueEntry.enqueuedAt`, which
GitHub's schema never leaves null). The core compares it only with the time of a removal, which is on the same clock
(§5, F6-J193). On 4 PRs of `NixOS/nixpkgs` and this repository it was the time of the `AddedToMergeQueueEvent` in the
timeline 3 times, and one second before it once (read 2026-12-25). That second does no harm: a removal from before
the entry would have to fall in it to count. An event stored before v7 has none.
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
  [flow 4 §4](flow-04-scheduling.md#4-the-gates) reads it so (F4-J13, F4-J28). After
  15 min in which a row waits for the list, the alert `pr-files-unknown` names the PR (F4-J52).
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
   ([flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload)). A `finish`
   that names no branch does the same when the core finds the work of an earlier attempt
   on the task's branch (F5-J83).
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
6. **A write that keeps failing** raises an alert, and one that GitHub refuses
   for good is given up until something changes (§6.1).

A fixer [MWE] is a separate P0 task row linked by `fix_of` to the task and PR
it fixes (confirmed 2026-12-20, decision A). Its job pushes to the existing PR
branch; no new PR is opened, and the PR stays in the `prs` of the task that
owns it. The core records the new head from the fixer's attestation as
`pr.head_attested {repo, number, head_sha, job_id, attempt}` (**judgment**,
J93) in the batch of the `result.applied`, and re-evaluates the landing record. The
fence of §4 P1 then accepts the head that the fixer's attempt attested (J79), until
the owner attests a later one (F6-J160). A result without its attestation makes P1
refuse every head (F6-J167), so the old one is not armed in between.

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
  core keeps no list of its own (**judgment**, F6-J4). The enrolment reads it first, and
  every poll reads it again ([§6](#6-reading-github-the-truth-the-cadence-the-rate-limit-s),
  F6-J64).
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
  ([§3.2](#32-who-can-post-the-review-status-mwe)). §1 says how the state is computed.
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
into the MWE. The details below are **judgment**: F6-J15, and the numbers named with each.

**The job** has the kind `review`, tier `complex`, no branch, and the subject
`review {repo, pr, head_sha}`. It is always a new job, so it never wrote what it
judges. Its payload is
[flow 5 §5.6](flow-05-jobs-and-runtimes.md#56-review-payload-mwe), and what its run gets to
read is [flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees).

**When it is created** (F6-J26). The core appends `job.created` for the current head of a
landing record when all of these hold. "The current head" is the head of the last recorded
observation.

1. The repo's required checks, as read from its ruleset, include `review`. A later poll that no
   longer shows it is not believed, and the reviews go on (§6, F6-J65).
2. Every other required check passes on the head. If `review` is the only required check,
   this holds at once.
3. The landing state of the PR is `open` (§1). So it has no conflict, is not in the merge
   queue and did not fail there, and the core did not refuse the head. With condition 2 a
   `pass` then makes the head `green`, and the lander arms it. A refusal ends with its facts
   (§4, F6-J71). A head without a verdict is then `open`, and gets its review in that pass.
4. The head passes P1, P2, P4, P6 and P7 of [§4](#4-lander-pre-check), and no live attempt
   holds the PR and no `unstick` of its row waits, because either brings a new head. So a
   draft, or a head that no attempt speaks for (F5-J60), costs no review. P5 does not hold a
   review, and P8 is the verdict itself. This condition only reads the rules. The lander
   records the refusal of such a head, which is then `refused` and not `open` (§4, F6-J100).
   `core status` names what holds the review ([§14](#14-ui-view), F6-J54).
5. The core has no verdict on the head.
6. The PR has no active `review` job, for any head.
7. The failed `review` jobs of this head allow one more (F6-J34):
   - none of them failed less than TASKLESS_RETRY_H (6 h) ago, counted from its
     `job.finished`. The core wakes at that time by itself;
   - they have fewer than six counted deaths in all (REVIEW_DEATHS_MAX), whichever cap each
     job failed at. The state holds the counts, so no event names this limit.

**Why deaths count and rejects do not.** A job that fails at the cap on its rejects (F5-J42)
started no run for those rejects, and the fault is mostly the hosts'. It is tried again for as
long as the head needs a review. The same holds for a job that fails at its fifth missed start
(F5-J62). A counted death is a run that was paid for, and its cause is
often the PR, for example a diff that no run can read within its budget. Six are two jobs that
fail at the relaunch cap. They are also three jobs of two dead runs and five rejects each, which
no count of the caps would stop. One more job can start at five, so a head costs at most eight
such runs. The counts are per head, and an old head that comes back keeps its own.

A job that was cancelled is not a failed one, so condition 7 does not hold it back. J116
reviews on every new head. Waiting for the other checks saves the review of a head that must
change anyway.

**One function reads the seven conditions** (F6-J54), `State::review_due`. It gives the subject of
the review that is due, or the one reason why none is. The rule that creates the job, the timer
of condition 7 and `core status` all call it, so they cannot disagree. It is a function of the
state and stores nothing. A created job is active, a verdict ends condition 5 for ever, and a
failed job waits by condition 7. A job is cancelled only when its head is no longer the one to
review. So no tick without news creates a second job.

**A verdict belongs to `{repo, pr, head_sha}` for ever** (F6-J24, hard to reverse). Nothing
clears it: not a new head, and not a base that moved. The merge queue tests the merge with
the new base. The same commit in another PR is another subject, because its base can differ.
**One head gets one verdict, and one PR has at most one active review** (F6-J25). So the last
verdict of a PR cannot change while a review of it runs.

| situation | what happens |
|---|---|
| a new head is observed | a running review of the old head is cancelled. No new job starts until that one has finished, which takes the kill grace of 30 s, or up to HOST_LOST_MIN (10 min) when its host is silent. It takes up to USAGE_FRESH_MIN (20 min) when the run died by itself and its death waits for the usage feed. It takes up to START_DEADLINE (10 min) when the host never answers the `Assign`, and the alert `start-deadline` then names the host until it starts that runtime (F6-J58). It takes KILL_DEADLINE (5 min) when the host is online and never reports the death, and the alert `kill-unanswered` then names the host until it does ([flow 5 §7.7](flow-05-jobs-and-runtimes.md#77-a-kill-that-no-host-answers)). Then the seven conditions are read for the new head |
| an old head comes back by a force-push | its verdict counts again, and there is no second review. P1 still asks that the current attempt attested it. If that verdict is a `block`, the head is red by it, also when a newer verdict on another head answered its findings. The next head's review reads only the newest verdict of the PR, so it does not hear why the head that came back was red |
| a head comes back while its cancelled review still ends | the order is final (F6-J51), so the head waits for that end and then gets a job of its own. `core status` shows `none (J-41 is cancelled and has not ended)` |
| a verdict arrives for a head that is no longer current | it is recorded. It moves no landing state and posts no status. It is the last verdict that the next review reads |
| a hard STOP is on | the job may be created, and it is not launched, also when a fixer row pushed the head ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J86). A running review ends normally, and its verdict is recorded and posted |
| a STOP on an area or a class is on | reviews run and heads land. It holds no review (F4-J58) |
| a STOP on a host tag is on | the review goes to a host without the tag, or waits for one ([flow 4 §4](flow-04-scheduling.md#4-the-gates)), unless a fixer row pushed the head (F4-J80) |
| the pace holds the pool | the review waits until the line has risen, unless its row is P0 or a P0 row waits for its row ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J59, F4-J64). `core status` shows what it waits for |
| a landing STOP is on | reviews run, and the status on the head is posted. Each head that the core armed is taken out (§5), nothing is armed (P5), and no status goes on a queue commit until the STOP ends (§3.3) |
| the review dies | as every job without a task ([flow 5 §7.3](flow-05-jobs-and-runtimes.md#73-counting-rules)): `failed` at its relaunch cap |
| the host rejects it again and again | `failed` at the fifth counted reject ([flow 5 §7.1](flow-05-jobs-and-runtimes.md#71-causes), F5-J42) |
| the host is online and never starts it | `failed` at the fifth missed start in a row, about 4 h after the first launch, with one `start-deadline` alert on the host ([flow 5 §7.5](flow-05-jobs-and-runtimes.md#75-hung-runs), F5-J62) |
| the host never answers the `Kill` of a cancelled review | the job ends as `cancelled` at KILL_DEADLINE (5 min), and the new head gets its review then, although the old run may still live (F6-J56). Until then `core status` shows `none (J-41 of another head has not ended)` |
| the job is `failed` | the alert `subject-job-failed`, no judgment record (F2-J24), and a new job if condition 7 allows one (F11-J9). When that job is created, the alerts of the failed one end, but for those on a host: they end when that host shows that they are over (F6-J58). The end of the row ends the alert too (F6-J144) |
| the failed jobs of the head have six counted deaths in all | the standing alert `pr-unjudged`, and no further job for this head (F6-J34) |
| the PR merges or closes, or its row ends, while a review runs | the review is cancelled |

**The verdict** is stored as a
[judgment record](flow-02-decisions.md#14-judgment-record) of kind `review`, in the
transaction of `result.applied`. It moves the landing state (§1), and the core posts it
([§3.3](#33-the-posted-status-mwe)). A `block` makes the PR `red`, and the fixer round of §9
follows in the same pass, with the findings. The new head gets a new review. When no round starts,
the PR raises `pr-red`, and the driver's `unstick` clears it.

**It sees the last verdict.** If the core has a verdict on any earlier head of the PR, the
run gets the newest one as a file: that head, the verdict, and each finding with its id
(F5-J44). It is a file and not a part of the prompt, because no prompt of such a run holds
text that somebody else wrote (F5-J33). The reviewer first says for each blocking finding
whether it is fixed, and then reviews the whole diff. Without this, each new head would meet
a reviewer that starts from nothing. The rounds might then not converge, and the fixer
ladder would send a sound PR to a redesign.

**The cancel** (F6-J30). A review is *obsolete* when the landing record of its PR shows
another head, or shows the PR merged or closed, or when the PR's row is terminal or no longer
holds the PR. The other head must have been observed after the job was created (F6-J50). A PR
without a landing record makes no review obsolete. The rule runs after the results of the
pass are applied, so a verdict that is already here is kept.

- An obsolete job with a live attempt and no kill order gets `attempt.kill_ordered
  {cancelled}`. An attempt that has a kill order for another reason gets no second one.
- An obsolete job with no live attempt gets `job.finished {cancelled}`, at once and not at
  the end of its backoff.
- An attempt that has no token yet was never sent to its host. It is classified `cancelled`
  and its job ends in the same pass, without a kill order (F6-J52).
- An attempt whose death is reported and not yet classified gets no order, because nothing is
  left to kill. Its job ends when the death is classified, which can wait for the usage feed
  ([flow 5 §7.2](flow-05-jobs-and-runtimes.md#72-an-unrecognised-exit-before-g33-is-captured)).

The core reads this on every pass. So a cancelled run whose host is lost, or that ends on a
usage limit, also ends its job and does not go back to the queue. The order is final
(F6-J51): whatever ends the run then ends the job as `cancelled`, also a third counted death,
a fifth counted reject, or a head that has come back. Only a verdict that arrives before the
death makes it `succeeded`. No command cancels a job by hand.

The cancel comes after the rule that ends a row (§7), because the end of a row cancels its
reviews. It comes before the cleanup of finished jobs (§8), because it finishes them. Its
place beside the posted status (§3.3) does not matter: a status rests on the verdict and
never on the job.

**A PR that no review can judge** (F6-J34) has a head that kills each run, or that every host
rejects, such as one that changes nothing against its base. The PR stays `open`.

- **The alert.** When the failed jobs of the head have six counted deaths, the core raises
  `pr-unjudged` for the PR. It stands until the PR has a new head, merges or closes, or its row
  ends.
- **The first exit is `core task unstick`** (§9). The driver's reason says what must change,
  for example "split this", and it reaches the worker's prompt, also when a STOP or a backoff
  holds the attempt (F6-J55). It has at most 256 KB (F6-J57). The new head starts with no
  failed job.
- **The second exit is `core task drop`**, when the work is not worth another round. It ends the
  whole row, so the core closes every PR of the row that is still open (§7), also one that a
  review passed. A PR that has merged stays merged, and the drop reverts nothing. The row is
  `dropped` all the same, because its work is not complete. To keep a good open PR, use
  `unstick`.
- Both take a row when one of its open PRs is such a PR: its repo requires `review`, the newest
  `review` job of its current head is `failed`, at either cap, and the head has no verdict. The
  row must have no live attempt. So the driver need
  not wait for the second job, and a head that every host rejects has a way out too.
- The alert names both commands. To close the PR on GitHub is no exit. The row starts afresh
  (§7, J80), and the worker makes the same diff again.

**Notes** that do not block stay in the judgment record, and `core judgment show` prints
them (F6-J33). They make no follow-up row.

**Nobody overrules a `block`.** Only a new head gets a new review. That is a default, and
[open question 4](#open-questions) asks the user.

**A repo without a reviewer** (F6-J35). When the recorded ruleset of a repo requires `review`
and no runtime is mapped to the tier `complex`, the alert `unfittable` names the repo and
`tiers.complex`. The core reads this from its state on every pass, so the alert is there from
the first pass after a start, before any job waits. It clears when the tier has a runtime. The core
starts and runs as usual. Its reviews wait, and no PR
of that repo is armed, because a head without a verdict is not `green`.

**The driver's own PRs** (§4) have no landing record. For those the driver starts
an independent reviewer and posts its verdict with
`scripts/post-review-status.sh`, as today. That also works while the core is down.

### 3.2 Who can post the `review` status [MWE]

The ruleset does not say who must post `review`, and the MWE leaves it so. The user
accepted the risk of the unpinned check on 2026-12-22 (confirmed; F6-J16, which settles J117
for the MWE). Pinning the check to the factory's App would
refuse the status that the driver posts for its own PRs. No driver PR could then merge,
and that includes the fix for a broken core
([flow 8 §8](flow-08-recovery.md#8-a-core-that-cannot-take-commands)).

- **What this closes.** A PR can edit a workflow and post `review: success` with its own
  `GITHUB_TOKEN`, or overwrite the core's `failure`. The core does not read that status, so
  it does not arm the PR.
- **What stays open.** GitHub itself accepts the forged status. If something other than the
  core puts such a PR in the merge queue, or turns on its auto-merge, GitHub can merge it
  with no review. On a repo without a merge queue, that something can be a workflow of the PR,
  if its token may write to pull requests and contents (inferred, not tested). On a repo with a
  queue the workflow's built-in token cannot queue the PR, so it takes another login
  ([§3.4](#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)). The core disarms
  auto-merge that it did not turn on (§5), but only at its next observation, up to 60 s later.
  In the same
  way, a head pushed to an armed PR can merge before the core sees it, if that push also
  forges the status. A driver PR has no landing record, so only the unpinned status
  guards it.
- **How it shows** (**judgment**, F6-J32). The alert `review-mismatch` names the PR in two
  cases:
  - The PR is open, the core's status on the head was read back, and an observation that the
    core asked for after that (F6-J62) shows any check or status named `review` on that head,
    in any case (F6-J60), whose conclusion contradicts the verdict. One that is missing or has
    not concluded contradicts nothing. So a `pending` that somebody posts over the core's
    `success` leaves the PR `green` or `armed` with no alert, while GitHub holds it back. The
    alert clears when they agree again, the head changes, or the PR merges or closes. The PR keeps the
    landing state of the core's verdict.
  - The observation that shows the merge finds no `pass` or `notes` of the core on the merged
    head, on a repo that requires `review`. A merge into another branch is none (F6-J186). This is judged once, at that observation, so a
    repo that starts to require `review` later raises nothing for its old PRs. A PR that merged
    just before, and whose merge no poll had seen when one showed `review`, does get it. The alert
    does not clear, and the row is still `done`. Nobody can take this alert away in the MWE,
    because no command acknowledges an alert. It stays in `core status` and holds nothing up.
    Whoever sees it reads the merged change, and reverts it if it is wrong.

  The core repairs neither. It does not post again, since a workflow could answer each post
  with another.
- **What would close it.** Pin `review` to the App, and give the driver a way to post as the
  App that works while the core is down. The MWE does not do that.

A worker on the core's machine can do more than forge a status.
[§3.4](#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe) lists it, and
the answer to [question 1](#open-questions) allows it for the MWE.

### 3.3 The posted status [MWE]

The core posts its verdict as the commit status `review`, on a repo that requires it. Like
every GitHub write it is an intent with a read-back (F6-J3): `review.status_requested`, then
`review.status_posted`, with the same fields.

**What it says** (**judgment**, F6-J28).

- `pass` and `notes` give `success`, and `block` gives `failure`. The core posts no `pending`
  and no `error`. A required status that is missing already blocks the merge.
- The description is in the core's own words: `V-3 notes by J-41: 2 findings, 0 blocking`.
  No word of the reviewer is in it, because the reviewer read text of the author. There is
  no link, since no page exists to link to.

**Where it is posted** (**judgment**, F6-J29).

1. On the current head, once the core has a verdict on it.
2. On the merge queue's own commit, because the ruleset asks for `review` there too. All of
   these must hold in the last observation and the log:
   - the PR has a queue entry with a `commit_sha` (§1);
   - the observation that shows the entry shows the current head;
   - the core has the verdict `pass` or `notes` on that head. The arm does not say so by
     itself: the core may have armed the head before the ruleset required `review`;
   - a `lander.armed` of the core names that head, and no `lander.disarm_requested` came
     after it. The belief about auto-merge does not answer this, because it is `off` again
     as soon as an observation shows auto-merge off;
   - no STOP with scope `landing` is on. The status would complete a merge that the STOP
     holds. A request that was recorded before the STOP is not carried out while the STOP is on.
     The STOP takes the entry out (§5), and the next entry has a commit of its own.

A queue that rebuilds makes a new commit, and with it a new intent. Each commit gets one. So a
queue commit gets `success` or nothing.

**One rule says both what is requested and what is carried out** (**judgment**, F6-J42). It
gives the statuses that the core may post for a PR as things stand:

| commit | status | when |
|---|---|---|
| the current head | `failure` | the verdict on it is `block` |
| the current head | `success` | the verdict on it is `pass` or `notes`, and no other open PR of the repo with that head has the verdict `block` |
| the queue's commit | `success` | as for the head, and the four other conditions of point 2 |

All of it is for a PR that is open, on a repo whose recorded ruleset requires exactly `review`.
The recorded ruleset is what the last poll read of it (§6, F6-J64). A `review` that somebody
adds to the ruleset later counts from that poll on. One that a poll no longer shows stays
required for the core (F6-J65).

- A status is requested when the rule gives it and it was not requested before. The core
  keeps that per commit and verdict, also when the head changes and comes back, and across a
  restart. So the log holds one request and one read-back for each. The one exception is a
  status that the opposite one of another PR covered, in the last point but one.
- A request is carried out only while the rule still gives it. A new head, a merge and a close
  take every request of the PR out of the outbox. A disarm, a landing STOP and a new commit of
  the queue take out only the request for the queue commit: the one for the head stays. If the
  rule gives it again, the first request stands and no second one is recorded.
- "Armed by the core" is forgotten when the head changes, when an observation shows the PR
  closed or merged, and when the queue took the PR out. Whoever opens or queues it again is not
  the core, so its queue commit gets nothing until the core arms the head again.
- **A `block` holds the `success` of another PR back** (**judgment**, F6-J43), because GitHub
  keeps a status per commit and not per PR. `core status` names the PR and the verdict that hold
  it ([§14](#14-ui-view)). The `success` follows when the blocked PR has another head or is
  closed. When the blocked PR is back on that head, its `failure` is requested again, because
  the `success` covered it. In the outbox the status of a PR comes before its arm.
- A post that has begun is not called back. When a disarm is decided during it, the status is
  posted and the disarm is the next call.

**The core does not prove that the queue commit holds the reviewed head.**
`scripts/post-review-status.sh` proves it with `git merge-tree`, and the core has no git. It
relies on one answer of GitHub that shows both the head and the entry. GitHub's documentation
does not say what a push does to a queued entry. If the entry of an old head stays while the
PR shows a new one, the arm condition stops the post, because the core has not armed the
new head. That `commit_sha` is the commit of the queue's ref is verified (2026-12-23, pull
request 34 of factory-core in the state `AWAITING_CHECKS`), so the core reads no ref for it.

**The effect** reads the newest `review` status on the commit first. If its context is exactly
`review`, and its state and description are already right, it records the read-back and posts nothing. A crash between the
post and the read-back therefore gives at most one status more, equal to the first.
The read-back of a post is the success of the post itself, and no new read, because GitHub may
keep the spelling of an earlier context (not verified). After a read-back the core does not post
that verdict on that commit again, except when the opposite status of another PR covered it (the
first point above), or when the PR was closed and linked again (F6-J53). So it posts nothing when somebody else changes the status
([§3.2](#32-who-can-post-the-review-status-mwe)). A post that fails is tried again as every
effect is, after every due disarm, and can be given up
([§6.1](#61-effects-that-keep-failing-s)). GitHub has no call that deletes a status
(inferred from its documentation). A newer one covers it.

**What GitHub does with a status**
([commit statuses](https://docs.github.com/en/rest/commits/statuses), read 2026-12-23):

- The list of a commit's statuses has the newest first.
- A second status with the same context does not replace the first. GitHub takes 1,000 for each
  commit and context, and refuses the next one. That a required status is the newest one is
  inferred: the combined status of a commit holds the latest status of each context.
- "This field is case-insensitive" is said of the context. So a newer `Review` covers a `review`
  (inferred). The core compares a required name exactly, and takes a check that GitHub shows for
  `review` in any case (F6-J60). So the client reads the newest status in any case, and gives its context as it was
  posted. The effect posts unless that context is exactly `review` (**judgment**, F6-J40).
- For a branch name, a short id and a commit that it does not know, the list is empty and no error
  (seen in the review of this change, 2026-12-23). So the client takes only a full commit id, 40
  lower-case hex digits, and "no status" does not mean that the commit exists. That GitHub
  refuses a post on a commit it does not know is expected and not verified.
- The documentation gives no limit for the description. Other clients found 140 characters. The
  client refuses a longer one before the call, and does not cut it. It also refuses an empty
  text, space at an end, a control character and a GitHub token (**judgment**, F6-J39).
- The client reads 10 pages of 100 statuses at most. If all are full and none is `review`, the
  read fails and does not say "no status" (F6-J40). The statuses of other contexts have no limit
  together, and every other effect waits for this read. So the effect gives it 30 s in all,
  which is what one call may take, and then it has failed (**judgment**, F6-J45).

### 3.4 What stops an attack on a review, and what does not [MWE]

"A worker" is an agent with a shell, on the daemon's host, as the daemon's OS user. The two
tables describe the factory with §3.1 to §3.3. They are the whole claim: an attack
that neither table names has not been looked at.

**What stops it**

| attack | what stops it |
|---|---|
| a workflow in the PR posts `review: success` | the core does not read that status, so it arms nothing (F6-J16) |
| a push after the arm, with no forged status | the new head has no `review` status, so GitHub does not merge it, and the core disarms (§5) |
| another commit in place of the reviewed one | the run gets a commit id, and git checks the id of what it fetches (F5-J39) |
| an emptied or changed diff through the repo's mirror | nothing of a judged run comes from the mirror (F5-J39), and an empty diff is refused (F5-J40) |
| a disk that a worker fills while the head is placed | a checkout or a diff that was not written whole is refused ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)) |
| a history of the head with two merge bases, so that the diff leaves out code that the head reverts | the head is refused until the integration branch is merged into it (F5-J48) |
| hooks, filters, attributes, instruction files or settings in the head | the daemon's git and the runtime do not read them (F5-J33) |
| the reviewed text makes the reviewer run something | the run has `Read`, `Glob` and `Grep` only (F5-J33) |
| a verdict for another PR or head | the subject comes from the job, never from the result |
| the reviewer's words on GitHub or in a prompt | the status holds the core's words (F6-J28), and findings reach a run as a file (F5-J44) |
| a finding or a task text that forges a line of the core, such as one more finding or the end of the file | each line of such a text has a mark in front of it (F5-J66) |
| the job that wrote a change reviews it | a review is always a new job (F6-J15) |

**What does not stop it**

| hole | how | what would close it |
|---|---|---|
| a worker posts a status itself | the run gets `HOME`, so the user's `gh` login is in reach (verified). The worker's profile denies the patterns `gh *` and `curl *`, and a prefix rule is no boundary (F5-J33). GitHub lets anyone with write access set a status | a separate OS user, and a pinned App |
| a worker takes the daemon's GitHub token | the credential helper answers every process of the same OS user, for any job id that it names (verified). In the `dev` mode that token is the user's own (J105) | the App mode, and a separate OS user |
| a worker merges by itself | with either login it can call GitHub's merge or queue API after it posted the status. Neither P8 nor the core is in that path. `review-mismatch` tells it afterwards | the same |
| a worker forges the verdict | the operator token, the host token and the database URL of a local instance are files that the same OS user can read (verified, `tools/dev-live.sh`). With the host token it can send a `Result`. With the database it can write the log | a separate OS user |
| a worker changes what the reviewer reads | the review's directory belongs to the same OS user. A process that outlives its attempt can edit `head`, `base.diff`, `previous-verdict.txt` or `task.txt` between the placement and the read | a separate OS user, or a read-only mount for the run |
| the code argues with the reviewer | the reviewer reads the author's text. The prompt says that it is no instruction, which is advice and no wall | nothing fully. A second, independent review of risky changes would lower it |
| a diff that hides | one NUL byte makes a file binary in the diff, and an ignore file hides a file from `Grep`. The prompt tells the reviewer both (F5-J33). A very long line is whole in `base.diff` (verified, 300,016 bytes). Whether the tools of the run show the end of it was not tested, and the prompt does not name it | a check in the daemon that lists such files and lines |
| a workflow of the PR merges it | a PR of a branch in the repo can edit the `permissions` of its own workflow, and so what its `GITHUB_TOKEN` may do ([workflow syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)). **On a repo without a merge queue** it can then forge `review` and merge the PR (inferred, not tested). **On a repo with one** it cannot by itself: "If the target branch uses a merge queue, the built-in `GITHUB_TOKEN` cannot add pull requests to the queue" ([GitHub on Dependabot with Actions](https://docs.github.com/en/code-security/dependabot/working-with-dependabot/automating-dependabot-with-github-actions)). Someone else, or a workflow with another token, must queue it. The queue commit then still lacks `review`, because the core posts there only for a head that it passed and armed (§3.3). So the forgery needs a second status, on the queue commit. A workflow that runs on `merge_group` could post it (inferred, not tested) | a pinned App |
| one commit is the head of two PRs | GitHub keeps a status per commit ([commit statuses](https://docs.github.com/en/rest/commits/statuses)), so the `success` for one PR shows on every PR with that head, also one with another base. A `block` wins while its PR is open on that head: the core posts no `success` then, and its `failure` covers one that came first, also when the PR leaves the head and comes back (F6-J43). The core arms each PR only on its own verdict for that PR (F6-J24), so a blocked one that is back on the head is `red` at once. What stays open is the time until its `failure` is on GitHub. The PR is green there until then, and anything else that queues it meets no missing check on the head. On a repo with a merge queue the queue commit still lacks `review` | nothing in the MWE, because a status always belongs to a commit |
| a merge queue that tests a group by its last commit | with the grouping strategy `HEADGREEN`, GitHub merges a group when the commit of its last entry passes. The core posts on the commit of a PR that it passed and armed. A PR before it in the group, queued by something else, can then merge with no `review` on its own queue commit (inferred from the documentation, not tested). The core sets `ALLGREEN` where it adds the queue, and keeps the queue rule of a ruleset that has one | a settings step that refuses or corrects `HEADGREEN` |
| a diff too large to read | nothing limits the size of the diff, and nothing proves that the run read all of it. A run that dies on it gives no verdict (F6-J34). One that stops reading and says `pass` is believed | a limit on the diff of one review, or a list of the read files that the core checks |
| a verdict goes stale | the head holds a commit that is not on the integration branch yet, and a later commit of the head removes that code again. The diff of the head shows neither, so the review finds it harmless. Then the first commit lands by itself, by a merge commit or a direct push. The head now reverts it when it lands. The verdict still counts, because it belongs to the head for ever (F6-J24). This is not possible where every merge is a squash, as in factory-core: a squash makes a new commit, which the head does not hold (reasoned, not tested) | open (issue 47), before a repo that merges with merge commits is enrolled |
| the task text argues with the reviewer | `task.txt` can be the text of another worker, through a follow-up of its result (F5-J45). It can call a fault intended. The prompt and the file say that it is no instruction | nothing fully, as for the code |

**In short:** the core does not arm a head without a passing verdict in its log. That does not
stop a hostile worker on the same machine, which can write that log or go around the core.
The first five holes are wider than the risk that the user accepted on 2026-12-22. The user
allowed them for the MWE on 2026-12-23 ([question 1](#open-questions)).

### 3.5 Tests that the code must have [MWE]

The group names the pull request of [the build order](../../STATUS.md#unit-8-in-order), where 10
comes before 9. "Records" means the exact decisions of one input, as a literal list. Every
group also replays its own log. The current head is `h1` unless the test says otherwise.

**1. A judged commit comes from GitHub** ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)),
against a local bare repository:

1. The mirror has `remote.origin.fetch` pointed elsewhere and its base ref set to the head.
   `base.diff` equals the diff of an honest mirror, byte for byte.
2. A head whose branch was deleted on the remote is placed.
3. A head that never existed: `worktree-failed` with the commit id in the text, and no
   `<job_id>/a1`.
4. A head equal to the base tip: `worktree-failed`, "the head changes nothing against
   master".
5. A head with no common commit: `worktree-failed`, and the directory is gone.
6. A stopped placement of a worker holds the mirror's lock. The judged placement still ends.
7. A remote that never answers, with the limit at 1 s: `worktree-failed`, and no git process
   of that placement is left.
8. The protections of F5-J33 keep their tests, and `url.<x>.insteadOf` in the user's git
   config changes nothing.
9. A write of git that fails part-way, in the checkout and in the last bytes of the diff:
   `worktree-failed`, and the directory is gone.
10. A head with two merge bases: `worktree-failed` with the way out in the text. After a merge
    of the integration branch into the head it is placed, and the diff shows what it reverts.

**2. Counted rejects** ([flow 5 §7.1](flow-05-jobs-and-runtimes.md#71-causes)):

1. `worktree-failed` at T0: released, `host-rejected`, and a candidate at T0 + 5 min plus
   jitter, not before.
2. Five in a row: the fifth records the release, `host-rejected`, `job.finished {failed}` and
   `subject-job-failed`. There is no sixth attempt.
3. Four rejects, an accept, a `network` death, then a reject: the job waits 5 min, not 6 h.
4. `capacity` ten times: ten waits of one tick, and the job is still active.
5. A task's row that gets `worktree-failed` does what it does today.

**3. The cancel** (§3.1):

1. A running review, and a new head is observed: one `attempt.kill_ordered {cancelled}`. A
   second observation adds none. The death `cancelled` is not counted, and
   `job.finished {cancelled}` follows.
2. A review that waits in the queue, and the PR closes: `job.finished {cancelled}`, no launch.
3. As 1, and the host is lost instead: `job.finished {cancelled}`, no second attempt.
4. As 1, and the result comes before the death: `job.finished {succeeded}`.
5. A review in backoff whose head moved is finished at once.
6. The core is killed after the order and restarted, with one order in the log. A running
   attempt ends by the answer to the `Register`, as `core-restart`, and its job is
   `cancelled`. Only an `assigned` attempt gets its `Kill` again, after its `Assign`.
7. A head that was on record before the job, a PR that the core does not track, and a second
   review of the PR whose head is current: no order (F6-J50).
8. As 1, and the old head comes back, or the run ends on a third counted death or a fifth
   counted reject: `job.finished {cancelled}` and no `subject-job-failed` (F6-J51).
9. An attempt without a token: it ends without a kill order, and no `Assign` goes out
   (F6-J52).
10. A verdict that comes after the order and before the death: no status, until its head is
    the current one again. One that comes after the job has ended: no record and no status.
11. A second review of a head with a verdict is cancelled: the status of that verdict is
    neither lost nor requested twice.
12. A cancelled job: one cleanup per host on which an attempt was placed, unless the host
    rejected it (§8), and none for a job that never left the queue.
13. A PR that closes while it owes a status, and is linked again: one landing record, and the
    status is requested once more (F6-J53).

**4. The cleanup of a judged directory** (§8):

1. A finished review with attempts on two hosts: two `cleanup.requested`, one per host.
2. The daemon removes `<job_id>/a1` and `<job_id>/a2`. The mirror's worktree list does not
   change.
3. A process with its working directory in `head`: kept with "live process", and
   `cleanup-kept` names the job. The alert clears when a later cleanup succeeds, which the
   next start of the daemon brings (F6-J38).
4. A directory with changed files in `head` is removed.
5. A stored `cleanup.requested` v1 decodes as a task's, and writes back the same bytes.
6. A daemon from before this change answers "unreadable": kept, one alert, no loop.

**5. `core status` and `core judgment show`** ([§14](#14-ui-view)):

1. A running review is one line with its job, subject, attempt and host.
2. A review in backoff shows the time it ends, and one with rejects shows their number.
3. A finished review is not listed. One that failed in the last 24 h is.
4. `core judgment show V-9` without such a record: exit status 1, "no judgment V-9".
5. A finding with a terminal escape sequence is printed escaped.

**6. The verdict is recorded** ([flow 2 §1.4](flow-02-decisions.md#14-judgment-record)):

1. A `block` with one blocking finding records `result.applied`, `judgment.recorded` for
   `V-1`, the release and `job.finished {succeeded}`. The JSON of the event is a literal.
2. The second review in the log is `V-2`.
3. The same result sent twice gives one judgment.
4. The lookup finds nothing for the same PR with another head, and nothing for the same head
   in another PR.
5. A verdict on a head that moved is recorded, and the landing record does not change.
6. 51 findings: `result.refused`, "51 findings, at most 50". The schema in the `Assign` has
   `maxItems: 50`.
7. The core is killed between `result.received` and the decision. After the restart there is
   one judgment.
8. A result after the death of its attempt gives no judgment, also while that death waits to be
   classified (F5-J49). One that comes before the death of a cancelled run gives one.
9. A second review of one head gives no second judgment, and the first one stands (F2-J25).
10. A result that names another head or PR is recorded for the subject of its job.
11. A text one character over its limit is refused with the exact text of F5-J50, and one at the
    limit is recorded. The schema in the `Assign` has the same limits as `maxLength`.

**7. The GitHub client** (§1, §3.3, §7):

1. The posted body is the literal
   `{"state":"success","context":"review","description":"..."}`.
2. The newest of three `review` statuses is read, past one of another context, and from the
   second page when the first has none.
3. A queue entry with `headCommit: null` gives no `commit_sha`, and the PR still reads.
4. A stored observation of the version before decodes without a `commit_sha`.
5. The fake GitHub merges only when each required name passes on the queue commit too:
   without `review` on the head nothing is queued, and without it on the queue commit nothing
   is merged.
6. Closing a merged PR changes nothing, and the answer holds its merge commit.
7. A description of 141 characters is refused with no call to GitHub. So is an empty one, one
   with a control character or a token, and a commit that is no full commit id.
8. A used-up REST budget holds back all three calls, and none of them counts as refused.
9. The newest status has the context `Review`: the read says `Review`, not `review`.
10. The fake GitHub takes a PR out of the queue when a required name fails on the queue commit.

**8. The core posts the verdict** (§3.3):

1. `notes` on the head: one `review.status_requested` with `success`. The fake then holds one
   status, `V-1 notes by J-n: 1 finding, 0 blocking`.
2. `block`: `failure`.
3. A verdict on an old head: no request.
4. The queue entry has the commit `q1`: one request. The queue rebuilds as `q2`: one more.
   `q1` again: none.
5. A queue entry on a head that the core did not arm: no request. The same when the core armed
   it and `lander.disarm_requested` came after the arm.
6. The core armed the head, and an observation then shows the queue entry with auto-merge off:
   one request.
7. A repo that does not require `review`: a judgment and no status.
8. GitHub answers 500 three times: one status after the retries.
9. The head moves while a post fails: the intent is gone.
10. Killed before and after the post: one `review.status_posted` per commit.
11. The core armed `h1`, and the ruleset starts to require `review` before any verdict. The PR
    is in the queue as `q1`: no request.
12. A landing STOP is on, and `q1` appears: no request for `q1`, and a verdict on another PR's
    head is still posted. The entry is taken out, the STOP ends, and the head is armed and
    queued as `q2`: one request for `q2`. One for `q1` from before the STOP is not
    carried out while the STOP is on.
13. A posted status is not requested again: not after a restart, not when the head comes back,
    not when somebody posts over it.
14. A head comes back after a push: its queue commit gets nothing until the core arms it again.
15. Two PRs have one head. `block` on the first, then `pass` on the second: `failure` and no
    `success`, and `core status` names the `block`. The first gets another head: `success`. It
    comes back: `failure` again, and no arm. The other order: `failure` comes last, and
    `success` again once the first is away. Two passes: one `success` for each PR.
16. A verdict for the same PR number and head of another repo: no request.
17. A merged or closed PR: no request. It is open again: one for its head. Somebody else then
    queues it: none for the queue commit. The same after the queue took the PR out, until the
    core arms again. The read-back of an arm of an old head does not arm the new one.
18. The answer to a post is lost: the next try reads it back, and one status exists. A `Review`
    with the right state and text is there: `review` is posted beside it, once.
19. A disarm of one PR and a status of another are due: the disarm is the first call. A read of
    the statuses that hangs ends after 30 s.
20. GitHub refuses the post until it is given up: one alert on the PR. A restart, `core effect
    retry` and a new head each get it going, and `unstick` takes the task.

**9. The core creates the job** (§3.1):

1. The last other check passes on `h1`: that input records `job.created` and the launch.
2. The other check still runs: nothing. It fails: `pr-red` and no job.
3. `review` is the only required check: a job at the first observation.
4. The repo does not require `review`: no job, and the PR lands as before.
5. No job, nine cases: a draft (P6), a wrong base (P2), an unattested head (P1), a PR of no
   `running` row (P4), a repo that is not own (P7), a conflict, a PR in the merge queue, a live
   attempt, and an `unstick` that waits.
6. The head moves to `h2` while J-1 runs: J-1 is cancelled, and the job for `h2` is created in
   the pass that finishes J-1.
7. J-1 fails at the cap on its rejects at T: nothing at T + 6 h - 1 ms, and a new job at
   T + 6 h by the timer alone. After the fifth such job there is a sixth.
8. A verdict on `h1`, then `h2`, then `h1` again: no third job.
9. A hard STOP: created and not launched. The STOP ends: launched.
10. No `complex` tier exists. The ruleset of one of two repos is recorded with `review`:
    `unfittable` names that repo before any job exists. The core restarts: it starts, the alert
    stands once, and the PR of the other repo lands. The PR of the first stays `open`, unarmed. A start
    with the tier clears the alert, and the review runs.
11. End to end with the real daemon and the scripted runtime, from `core task add` to `done`:
    one judgment, one merge, two `review.status_posted`, and the review's directory is gone.
    While the review runs, somebody posts `review: success` on the head: nothing is armed.
12. Whatever GitHub shows of `ci`, `review` and `REVIEW`, a head that gets a review is `green`
    and armed on its `pass`, and by nothing before. A PR that is or failed in the merge queue
    gets none. A head that the core refused before its ruleset required `review` gets none
    while that refusal stands. When a draft is then made ready, or an `unstick` attests the
    head, it is `open` and gets its review in that pass.
    `core status` on a PR whose other checks pass: a draft shows `review: none (P6)`, one that a
    live attempt holds `none (live attempt)`, and one whose `unstick` waits
    `none (unstick waits)`.
13. J-1 dies three times `budget-exceeded` and fails: `subject-job-failed`, and J-2 for the same
    head 6 h later. J-2 fails in the same way: `pr-unjudged` names the PR, and there is no third
    job after 6 h or after 60 h. A new head clears the alert and gets J-3. Three jobs that each
    have two dead runs and then five rejects give the same: `pr-unjudged` with the third.
14. `unstick` with the reason "split this", after J-2 failed and also after J-1 failed: accepted,
    and the worker's prompt holds the reason. While J-2 runs: refused. While the `unstick`
    waits for a STOP: no review starts.
15. After the unstick of a `block`, the pushed head gets a new review.
16. Only a daemon from before PR 1 (`protocol_minor` 0) is there: the job waits as `runtime`, and
    `unfittable` names it.
17. The checks pass before the ruleset is read back: no job. The ruleset is read back and
    requires `review`: the job is created in that pass, without a new observation.
18. End to end with the real poller. A repo is enrolled with `ci` alone, and a landing STOP holds
    its green heads. The ruleset gains `review`, and the STOP ends: each ready pull request gets
    one review and lands after its pass, and a draft gets none. After a poll that no longer shows
    `review`, a head still gets its review.

**10. The core lands only on its own verdict** (§1, §3.2, §4):

1. Everything passes on GitHub, `review` too, and the core has no verdict: `open`, no arm.
2. A `pass` arrives with no new observation: `green` and `lander.arm_requested` in that pass.
3. A `block`: `red` and a fix round in that pass, also when GitHub shows `review: success`.
4. Somebody posts `failure` over the core's `success`: the PR stays `green`, and
   `review-mismatch` names it.
5. Somebody's `failure` is on the head. A poll fetches it, the core posts `success` and reads it
   back, and then the observation of that poll is recorded: no alert. Somebody posts `failure`
   again, and the next poll shows it: one alert.
6. A PR merged by hand on an unreviewed head: `done`, and `review-mismatch`.
7. A repo that starts to require `review` after a merge that the core saw: no alert for that PR.
8. Through inputs alone. The ruleset does not require `review`, every check passes, and a
   landing STOP keeps the head `green`. A poll then shows `review` in the ruleset
   (`gh.rules_observed`), and the STOP ends:
   `open`, no `lander.precheck_refused` and no arm. The verdict `pass` arrives: `green`, and the
   arm. In every order of these four inputs, `lander.arm_requested` comes after the verdict or
   while the ruleset does not require `review`.
9. Issue 13. With auto-merge on, a second head whose checks pass at once is not queued and not
   merged until the core has judged it. When the worker pushed that head and somebody posts
   `review: success` on it, the core does not arm it again.
10. `unstick` after a `block` is accepted.
11. GitHub shows `Review` or `REVIEW`, as a status or as a check run: the state is that of the
    core's verdict, and one that contradicts it raises `review-mismatch`. A ruleset that
    requires `Review` and not `review` reads that check from GitHub, as before.
12. The core armed the head, and a poll then shows `review` in the ruleset
    (`gh.rules_observed`): `open`, and `lander.disarm_requested {unreviewed}`. With two armed
    pull requests of the repo, one for each. The same when the queue holds the head, and when the
    queue took it out and auto-merge is still on.
13. A record that is forced to `green` without a verdict: refused, P8.
14. A blocked PR comes back to a head that another PR passed: `red`, and no arm of it. A PR that
    was closed and linked again has the state of its old verdict.
15. End to end: a status and a check run `review: success` are on the head and on the queue's
    commit, and the core has no verdict. Ten polls later nothing is armed or merged. The core
    passes the head: one merge.
16. Issue 80, end to end with the real poller. A repo is enrolled with `ci` alone. The ruleset
    gains `review`, and somebody posts `review: success`. Ten polls later nothing is armed, and
    the log holds one `gh.rules_observed`. With a head that the core armed before: the poll
    that shows `review` for the first time records nothing else and takes the arm back with one
    disarm, and the
    forged status does not bring it again.
17. A poll records `gh.rules_observed` when the required checks changed, for that repo alone,
    and a poll of an unchanged ruleset records `gh.poll`. Rules that change at each poll, or
    only in their order, hold back no news of a pull request.
18. A poll that no longer shows `review`: no arm without a verdict, `ruleset-mismatch` names
    `review`, and the alert clears when a poll shows it again. A poll that shows no required
    check: every check stands, and the alert names them all.
19. A check other than `review` that the ruleset gains or drops is required or not at once. A
    dropped check that failed on the head keeps it `red` until the next observation.
20. The rules of a second page are read. A rate limit on the read-back of the enrolment fails
    it, also when a poll read the rules before.

**11. The next review reads the last verdict and the task**
([flow 5 §5.6](flow-05-jobs-and-runtimes.md#56-review-payload-mwe)):

1. `V-1` blocks with two findings, one of them blocking. The next run's directory holds
   `previous-verdict.txt` with `V-1.1` and `V-1.2`.
2. A result without an entry for `V-1.1` is refused.
3. `V-1.1` is not fixed and no blocking finding repeats it: refused, also when another finding
   blocks.
4. `V-1.2` is left out: accepted, because it did not block.
5. An entry for `V-7.1` is ignored, and the result is accepted. Two entries for `V-1.1`, one
   fixed and one not: `V-1.1` counts as not fixed.
6. The first review of a PR has no such file and no word of it in the prompt. An entry in
   `previous` is ignored.
7. A finding, and a task text, with `@/etc/passwd` are in their files and not in the prompt.
8. Only a host from before this change (`protocol_minor` 1) is there: the job waits as `runtime`,
   and `unfittable` names it.
9. `repeats: "V-9.9"`: accepted. The finding in `evidence[]` has `repeats_unknown: "V-9.9"` and
   no `repeats`. An unknown id of 200 characters with an escape sequence is stored escaped and
   cut (flow 5 §5.6).
10. The record of the second review holds `fixed` and `why` for each finding of `V-1` that it
    answers, and `core judgment show V-2` prints them.
11. A review is `assigned`, and its host registers with `protocol_minor` 1: the attempt ends
    `core-restart`, uncounted. A daemon of minor 2 gets the next one.
12. A log whose `judgment.recorded` is version 1 folds, and the next review answers that verdict.

**12. The core closes the PR of a row that ended** (§7):

1. A dropped row with an open PR: `task.state_changed` and `pr.close_requested`. The fake then
   has the PR closed, not queued, auto-merge off, and its branch still there.
2. GitHub merged first: `pr.closed` with that merge, and no close call.
3. The observation of the closed PR: no `task.pr_unlinked` and no requeue.
4. Killed before and after the close: one `pr.closed`.
5. A running review of the PR is cancelled in the pass that ends the row.
6. A row that is not terminal gets no request.
7. `core task drop` on a `running` row after two reviews of its head failed at the relaunch cap:
   `dropped`, the PR is closed, and `pr-unjudged` clears. On a `running` row whose PR is only
   waiting for its review: refused.
8. A PR that another live row links too: no request until that row ends.
9. A PR that the core creates by a call that was under way when the row ended: linked and closed.
   One that such a call finds: neither. GitHub refuses the PR until the core gives up, the row ends,
   and a person opens one from the branch: no call on it after a retry, a restart, or a failure that
   an older core recorded after the end. A row that ended with a linked PR gets no second one.
10. A PR that somebody opens again after the close stays open, and the core arms nothing on it.
    A red one or one in conflict raises no alert. The answer to the close is lost, and somebody opens
    the PR again and queues it before the next try: it stays open and queued.
11. GitHub refuses the close: given up with `effect-failing`, and closed after `core effect retry`.
    `core status` says that the core gave up. When somebody closes one of two such PRs, only the close
    of that one is owed again.
12. The tick of the drop creates the next review: `dropped`, and that review is cancelled. With two
    open PRs, a failed review of either one lets the row be dropped.
13. The merge of a PR that no poll showed: `pr-unreadable` clears, `review-mismatch` names a head without
    a verdict, and a poll that asked before the close changes nothing.
14. A draft that the pre-check refuses, on a row that is dropped: no `pr-refused` while its close is owed.
15. The branch of a PR is in a fork of the same owner, or the PR has another base: the lookup of an open
    PR does not find it. A poll skips the PR of a fork. A PR that the row links already is found with
    another base too, and the row gets no second one.

**13. The proof.** A whole task with one review, with `kill -9` at each point. After the last death: one
judgment on the head, one status per commit, one merge, `done`, no process and no directory of a
run, and a log that replays.

| killed | at | attempts of the review |
|---|---|---|
| the core | before the dispatch commits, before the `Assign` is sent, before the result commits, before it is acked, and before and after each status | 1 |
| the core | after the `Assign` is sent, after the accept commits, after a turn commits | 2, and the first run is dead before the second starts |
| the core | before the `Kill` of a review whose head moved | the old job ends `cancelled`, and the new head gets one verdict |
| the core | before and after the close of a PR whose task was dropped | one closed PR |
| the daemon | in the placement, after the `Accept`, mid-run | 2, the first not counted, and no process of it is left |
| the daemon | with the result in its spool | 1 |
| the daemon | half way through a cleanup | 1, and the directory is gone |
| both | the core is stopped, the review ends, the daemon is killed, and both start | 1 |

And without a kill:

| fault | what holds |
|---|---|
| the head moves while its review runs | the old job ends `cancelled`. No run attested the new head, so it lands after an `unstick`, on its own verdict |
| GitHub answers 502 for ten minutes during the post | the core tries after 1, 2, 4 s and so on, up to 5 min apart. One status, and no alert |
| the host is silent for ten minutes and comes back with the run | the attempt ends `host-lost`, not counted. The run is killed, and what it says late is no verdict |
| two PRs wait for a review on one slot | one review after the other, one verdict each |

Where they are: `review_faults.rs` of `fc-core` holds the whole tasks, with a real core and a real
daemon. One task there takes several deaths, one after the other. `e2e.rs` has the
statuses and the close, and `daemon_e2e.rs` the two points of the result. `kill.rs` of `fc-daemon`
has what each death of a daemon leaves on the disk. The 502 is in `github.rs` of `fc-core`, and
the silent host and the one slot in `review_faults.rs` of `fc-domain`, all three on a clock that
the test moves.

`FC_KILL_AT` names the point. A point in the life of a job names the kind of the job too, as in
`review:turn-after-commit`, or it would hit the worker's run (**judgment**, F6-J150). An unknown
point fails the start of the core and of the daemon.

**14. Fix rows** (F6-J160 to F6-J167):

1. A head is armed at `aaa`, and a fix row starts: one disarm for `live-attempt`, and no arm while
   it runs. The same for a head that the queue holds, and for an arm that was not carried out.
   The run is lost: P1 refuses `aaa`, green as it is, until the host reports the end of the run.
2. The fix row attests `bbb`, and a review passes it: one arm of `bbb`. A person pushes `ccc`: P1
   refuses it. A fix row that dies vouches for no head. Another task finishes in between: `bbb` is
   armed all the same.
3. Two fix rows after each other, a second one while the first runs, an `unstick` of the owner, and
   an owner that waits for its relaunch: one row goes on, and no two attempts are live on the branch.
4. The PR is closed while the fix row is queued, has no token, runs, or was told to stop and the PR
   opens again: the row is `dropped`, also when its host rejects the run. After that the owner is
   requeued, or keeps the PR that is open again.
5. The PR merges while the fix row rests, runs, is blocked, or waits for a relaunch. Only a run that
   is news closes the one that rests, and a workflow that was red before the merge does not hold it.
6. Random runs of one PR with its owner, fix rows, reviews, a person, a landing STOP and a host that
   goes silent: every arm is of the last attested head, with a passing verdict where the repo
   requires one, and never beside a run that can still push. No PR gets more than 3 rounds or two for
   one head, no two of its fix rows are live, and a PR that nothing works on has an alert. An investigator starts the count
   again, and the round of its plan can be a second one for a head.

**15. Fix rounds** (§9, F6-J170 to F6-J177):

1. A `block` on the head: one fix row with the goal, the footprint and the tags of the owner, P0, one
   job, and no alert. A repeated pass, 100 ticks, a restart and an older poll add no second one.
2. The round pushes a head that fails: the next round starts, and the first row is `done` with
   `finished_by` the second. The third round ends red: an investigator, and no alert (18).
3. The core is killed between the verdict and the round: exactly one row.
4. No round for a PR whose owner runs, waits for its relaunch or has an `unstick` that waits, whose
   row is `blocked`, `paused` or ended, for a head that a person pushed, for a draft, and for a head
   that had its round.
5. A person drops a fix row, queued or at rest: no other round for that PR, also after a new head, and
   `pr-red` says why. A round that is `blocked` or `paused` does the same until it goes on. A host that
   rejects the run of a round, because the owner's run still ends there, uses no round up. Nor does a run
   that is lost before it starts.
6. A check that was cancelled: no round, and `pr-red` says to start it again. A check that never
   reports: the PR stays `open`. A review that fails without a verdict: `pr-unjudged`.
7. The integration branch fails: no round for a failed check until it passes again, but one for a
   `block` and one for a conflict. That holds also when the poll that shows the red PR is the first one to
   show the branch. A merge and a later run in one poll end the fix row that waited for that run. A nightly workflow that fails beside a `ci` that passes holds none.
8. A round starts under a landing STOP, which holds its arm. Under a STOP with the scope `repairs` none
   starts and no fix row launches, a run that lives goes on, and `pr-red` names the STOP. After its end the
   round starts. Under a hard STOP the row is created and waits, with no alert, and no run of any kind
   starts, also not after a handover, a death or an `unstick`. After its end the row that the PR then needs
   starts by itself. The rows that ended before it used up no round.
9. A failed check runs again while the fix row waits, before its first run and between two: no run starts
   until it fails again, and the row is `done` once it passes. The same for a conflict that somebody
   resolved, for a head that a person took out of the merge queue and for one that a person pushed over. A check that
   does not end within 2 h ends the row. `core queue` names each of these waits. A row that ended before
   its first run is no round. A row for failed checks whose PR comes into conflict, or gets a `block`, before
   the first run: it ends, and the next row has that reason and a run at once.
10. Three PRs fail their checks at once: one repair runs, and the others name it. They go on when its head
    passes, when it is `blocked`, after its last round, and in every case 2 h after its last run: when the
    checks do not end, when no host is left for the next run, and when a host does not say that a killed run is
    over. Launches that start no run hold them for 2 h in all. A `block` and a conflict on another PR wait for nobody, also when that PR was only red before.
11. A restart after a day: no repair starts before GitHub answered, and no alert comes twice. The first
    answer counts for a PR that did not change, also when something else did, and not for one that GitHub could
    not read.
12. End to end, with the scripted runtime: a `block`, a round, a second review that passes, and the
   merge. Both rows are `done`, with no command of a person.

**16. Queue removals** (§5, F6-J180 to F6-J185):

1. The queue takes a green head out with `failed_checks`: one new arm, and no answer from before the new entry
   changes anything. The same again: no arm, and one round with that reason, GitHub's word and the
   failed checks. Another word: one more arm. A third removal: a round.
2. The head is red or blocked after its removal: a round at once, for the check or the `block`.
3. A new head, and a PR that was closed: the count starts again. A queue that takes every head out: 8 arms
   and 3 rounds, and then an investigator.
4. A person takes the head out: no arm and no round, also with a red check, with a conflict and after hours.
   Somebody queues the head again: the core arms it, its queue commit gets `review`, and it merges. Under a landing
   STOP, with a check that still runs, or when the pre-check refuses the head, the core leaves such an entry alone.
5. A removal that the core sees only after a restart, two between two polls, one and a merge in one
   poll, an old answer that still shows the entry, one that GitHub names later: each counts once or not at all.
   GitHub names an older removal beside the next entry, or only after its end, and a person took that entry out: no arm
   and no round, also when a check turned red in the queue (F6-J193). One answer without the entry and without a
   removal, and then the merge: no alert.
6. Under a landing STOP the arm waits, and under one of the repairs the round. Under a hard one the arm goes on. The
   core's own disarm is no removal. A person took the head out before that disarm, during it, or right after it: no arm
   when the STOP ends. The core stopped or lost GitHub's answer in between: no arm, and an alert.
7. End to end: removed, armed again, removed, repaired, merged, with no word of a person.

**17. What the landing rules left open** (F6-J186 to F6-J188):

1. The PR of a `running` row merges into another branch: the row stays `running`, and one alert names both
   branches. `unstick` brings a second PR, and the row is `done` with the merge of that one. A drop ends the
   row. A run that finds the work on the integration branch ends it as `done`, and one that only says so does not.
2. The same with a live run of the row, with one of a fix row, and with a `blocked` row. The merge shows while the
   core opens the next PR, or after that: the row ends with the next one. An old log with both PRs in `prs` too.
   A row that waits for a person holds no file and no place in its area.
3. GitHub shows a conflict while the queue holds the head by the core's arm, and `unstick` starts a run: the
   head goes out of the queue in that pass, and is not armed while the run lives.
4. A required check of an armed head runs again, and a landing STOP starts and ends: no arm before the check passes.
5. The first PR of a row merges, and somebody closes the second one unmerged, before the row is at its relaunch cap or
   after (F6-J194): it stays `blocked`, with the alert of the cap or with the question of a redesign, and what depends on it
   waits. It is `done` by a run that
   finds nothing left on the branch, by the merge of a later PR, or by that of the closed one after somebody opened it again,
   also when it is the only one of the row. A drop ends it. A closed PR that is linked again is the last one. A PR of another
   row says nothing.

**18. The investigator of a red pull request** (§9, F6-J190 to F6-J192):

1. The PR is stuck after its third round, by a `block`, a check, a conflict or the merge queue: one investigator in that
   pass, no alert, and none for the deaths of a task. A restart and an older log get one as well, and no second one.
2. A plan for a fixer: one round that names the judgment. A plan that it carried out: its head is attested and lands. Red
   again after either: 3 rounds, a second investigator, the round of its plan, and then the redesign decision.
3. `needs-redesign`: the redesign decision with that question in the same pass, and no other row.
4. `self` on an unmoved head, a head that the daemon did not read, a plan with no step, and a result of the other mode: refused.
5. A person pushes while it runs: its result names that head with a plan or with `needs-redesign`, and nothing is armed or
   repaired; it carried its plan out below that push, and is refused; it took the push into its own head, and that lands.
6. It waits or runs while the PR turns green, merges, merges into another branch or is closed, a person pushes, starts the
   owner or drops the row, or its host is lost. At its own cap it gets no investigator, and two alerts stand.
7. A hard STOP holds its launch, and one on the repairs its row. A config with no `tiers.complex` raises `unfittable`.
8. Random runs of a PR whose checks fail nearly always: at most 7 rounds and 2 investigators, and never silence.
9. End to end, with the scripted runtime: three rounds, an investigator, a round with its plan, a review that passes, and the
   merge, with no command of a person.

**19. The redesign of a task** ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out), F6-J195 to F6-J197):

1. Each of the three triggers gives in one pass the decision, the task that waits for it, and the drop of its fix rows. No
   repair starts afterwards, also when the head is red again.
2. An answer closes every open PR of the task and no other one, and deletes no branch. A merge on GitHub before that close is
   found by the read-back.
3. A person pushes before the question, while it waits, and between the answer and the close: `pr-pushed` stands from the
   push until the tasks of the option have ended or somebody opens the PR again.
4. A person merges, closes or merges into another branch while the question waits. An earlier PR merged and the last one was
   closed: the task still waits. A person closes the only PR, opens it again and merges it: the task is `done`. One that is
   open again is on the page and in `pr-pushed`, gets no default, and closes with the answer.
5. A STOP of the scope `repairs`, a hard one, a restart, and an older log with the alert that a person has to go on.
6. Random runs with a second model that reads the events alone, with persons who also open closed PRs again: no task waits
   without a decision or an alert, or after its last PR merged. No work is lost, no row waits for ever or starts without the
   answer that it needs, and no task is replaced twice.

## 4. Lander pre-check

Run by the core on the PR's head **before arming**, and before its review where the repo
requires one (F6-J100), from recorded observations
only (no live read inside the decision, J47). Each refusal names its binding
fact and leaves the PR unarmed (**judgment** unless labelled, F6-J5):

| # | check | refuses when | label |
|---|---|---|---|
| P1 | head-sha fence | the PR head ≠ the `reported_head_sha` of the **current** attempt of the job that owns the branch. [MWE] Once a fixer row attested a head after it, that head counts. While a later run of a fixer row is lost, no head counts (F6-J167) | J57 ([flow 5 §3.7](flow-05-jobs-and-runtimes.md#37-the-head-sha-fence)), F6-J160 |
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

**A refusal ends with the facts that it was made on** (**judgment**, F6-J71). It holds while the
pre-check gives the same rule and the same binding fact. When one of them changes, the record
is no longer `refused`. If its head is green, it is pre-checked again, and the head is armed or
refused anew. If the repo requires `review` and the core has no verdict on the head, the record
is `open`, and the head gets its review (§3.1). So a draft that is made ready lands, and so
does a head that the current attempt attests later. A new head is pre-checked again too. The
same fact is recorded once, whatever number of polls show it. A head that stays refused raises
`pr-refused` with the rule and the fact, once no live attempt holds the PR. `unstick` takes its
task while that is `running`, or `blocked` as `not-reproducible` or at the relaunch cap (§9).

**A head is refused before its review too** [MWE] (**judgment**, F6-J100). On a repo that
requires `review`, the lander pre-checks a head as soon as it lacks only the core's verdict: it
is `open`, and every other required check passes. A head that P1 to P7 refuse gets no review
(§3.1), so it would never be `green`, and nobody would hear of it. P8 is no refusal here. The
head is then only waiting for its review.

**The lander waits for the first look at an attested head** (**judgment**, F6-J101). A result
arrives before the poll that shows its push, so the record still holds the head from before the
run. The lander does not judge that head until 10 min passed since the last runtime event of that
run. Only a changed answer to a question from after the end of the run ends the wait early. If it
shows a head that the run did not attest, the lander refuses that head at once. An answer that did
not change is normally not recorded, and then ends nothing. It is recorded, and ends the wait, when
the PR was unreadable before, when an ended arm or a wait for the queue still needs an answer, when
the core's status is not confirmed, and when auto-merge is not as the core holds it.

**What a refusal asks of a person, by the state of the row** (**judgment**, F6-J103):

| the row is | the alert `pr-refused` | the way out |
|---|---|---|
| `running` | the rule and the fact | `core task unstick`, or the end of the fact |
| `blocked`: `not-reproducible`, or at the relaunch cap | also names both ways out | `core task unstick`, or `core task drop`, which closes the PR (§7) |
| `done` or `dropped`, with a PR that somebody opened again, or that was open when a core from before the close (§7) ended the row | also says that no command takes the row, and that the core turns auto-merge off (F6-J70) | close the PR on GitHub, or merge it there when no landing STOP is on. On a repo that requires `review` the text names only the close, because nobody posts `review` on the queue commit of an ended row |
| `queued` | none | the row launches again, and the new attempt decides on the head |
| `paused` | none | the user resumes the row |

A live attempt on the PR ends the alert, because that attempt decides on the head. A landing STOP
does not end it, and each text stays true during one. A new base changes the fact, so the old
refusal ends and the head is refused with the new one. While a landing STOP is on no head is
pre-checked, so that second refusal waits for its end.

P8 repeats a condition of `green`, and every input that can change that
condition computes the state again (§1). So P8 never refuses a head that is only waiting for
its review. It stands at the point of arming, so that no other way to `green` can pass it.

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
  `lander.disarm_requested`, disables auto-merge, removes the PR from the queue
  if it is there, and records the read-back as `lander.disarmed`, which says whether
  it took an entry out (F6-J185), in four
  cases: the head is no longer the armed one (`head-moved`); a live attempt
  holds the PR and could push a head nobody attested (`live-attempt`), also when the queue holds
  the head by the core's arm (F6-J187);
  auto-merge is on with no arm of the core behind it, or the base of an armed PR is not the
  integration branch any more (`not-armed`, F6-J186); the core armed
  the head, and the repo requires `review` with no passing verdict of the core on
  it (`unreviewed`, [MWE], F6-J61). An arm is the core's only while a `running`
  task links the PR, and its read-back counts only while its request stands. Any
  other auto-merge is `not-armed` (F6-J70). `unreviewed` and an arm that outlived its
  `running` task or its base also take a head out that the queue holds by the core's arm. No head is
  armed while auto-merge is still on from before. After the read-back the
  head is pre-checked like any other and armed when it is green
  (**judgment**, F6-J7). A required check of the same head can run again by then. The head is `open`
  until it passes (F6-J188). A head the core took out of the queue this way is not
  a queue failure, from the `lander.disarm_requested` on: an observation that
  comes between the dequeue and the `lander.disarmed` read-back finds the
  queue empty and is not read as `queue-failed`. A fifth case is an arm that
  GitHub does not act on (`not-queued`, below), and a sixth is a landing STOP
  (`landing-stop`, below).
- **[MWE] A fixer row holds the PR like its owner** (**judgment**, F6-J160). While the owner or a
  fixer row of its PR has a live attempt, the core arms nothing on the branch, starts no review of
  its head, and calls the PR neither red nor refused in an alert. A run that starts, of either row, also
  takes a head out that the queue holds by the core's arm (F6-J187).
- **[MWE] A lost run of a fixer row holds the head too** (**judgment**, F6-J167). A run is lost when
  the core ended it and its host never said that it is over: nobody answered its kill, its host or
  the session of its host was lost, or it got its order to start and never did. It can still push. So
  P1 refuses every head that was attested before that run began, and the alert `pr-refused` names the
  fixer row. The refusal ends when a later run attests a head, and `core task unstick` of the owner
  starts one. After a kill it also ends when the host reports the end of the run or registers
  without it.
- **An arm that GitHub does not act on is made again** (**judgment**, F6-J90 to F6-J92). The core
  armed the head, GitHub could merge it now (§1), and no queue holds it. After 2 min of that the
  core disarms the head for `not-queued`. Once `lander.disarmed` is read back, the head is `green`
  and the lander arms it like any other, with a new pre-check. A landing STOP takes the head out
  for its own reason, and that is no arm in vain.
  - **The clock** starts at the first event after which all of this holds, and it is part of the
    landing record. A queue entry, a disarm, a new head, or an answer that GitHub could not merge
    the head ends it. "Not said" does not: GitHub answers `UNKNOWN` for a moment whenever the base
    moves. It also starts no clock, and no arm is made again on it.
  - **Only an answer from after the wait counts.** Time alone disarms nothing. An unchanged answer
    is not recorded otherwise, so the poller records the first one that it asked for after the
    wait, once. The new arm comes 2 to 3 min after the core saw that GitHub could merge.
  - **After three arms of one head without an entry** the alert `pr-not-queued` names the PR. The
    core goes on, with a wait of 30 min. The count starts again at an entry and at a new head. An
    answer that GitHub could not merge the head starts only the clock again. An entry from less than
    2 min after the last arm ended (F6-J111) does not start the count again. A queue can fail such an
    entry with no alert, and the arms that GitHub passes over then still bring one. A removal
    that counts (F6-J120) is an entry too, and starts the count again.
  - **That alert stands only while the core would arm the head again.** It tells a person to put the
    head in the queue, so it ends while a live attempt holds the PR, during a landing STOP, and when
    the pre-check would refuse the head, `review` is missing or the PR has a conflict.
  - **It is no failure of the queue** and counts as none. It touches no job. A review of the head
    is over by then, because only a judged head is armed.
  - **A landing STOP between off and on** holds the arm, not the disarm. When it ends, the head is
    pre-checked and armed.
  - **Auto-merge of somebody else** is `not-armed` as before, and no arm of the core.
  - **A repo without a merge queue** keeps its arm for good. GitHub merges such a head itself, and
    it refuses auto-merge on a head that it could merge now (reported by users, not tested), so off
    and on could leave the head with none.
  - One round takes 7 requests: 4 for the disarm and 3 for the arm.
- **An armed head that GitHub says it could not merge** (**judgment**, F6-J94). Every required
  check passes, the verdict too, and GitHub says `BLOCKED` or another no. After 15 min the
  same alert, `pr-not-queued`, names the PR, GitHub's word and each check that still runs. It needs
  such an answer from after the 15 min: "not said" raises nothing. The checks are those that ran when
  the alert came. One that ends or starts later does not change the text (F6-J123). The arm stays,
  because another arm
  frees nothing. A landing STOP ends the arm, and the alert with it. A slow check that is not
  required mostly fits in the 15 min. A required check that does not pass explains the block, so the
  clock then does not run.
- **While `pr-not-queued` stands, `core task unstick` takes the row** (**judgment**, F6-J95), and
  its worker brings a new head. The disarm for `live-attempt` ends the arm first. A landing STOP
  ends the alert after three arms and not this way out. For a head that GitHub said it could not
  merge, it ends both.
- **What the live trial showed** (observed 2026-12-23, issue 96;
  [the record](../trial-run-2026-12-23.md)).
  - *PR 1.* The core armed the head at 18:54:14Z, 1 s after its `review` status, the last required
    check. Code scanning passed 7 s after the arm. GitHub said `CLEAN` until 19:13Z, with auto-merge
    on and no queue entry. At 19:13:09Z the driver turned auto-merge off by hand. The core saw that
    and armed the head again, GitHub queued it at once, and it merged at 19:14:21Z.
  - *PR 2.* Armed at 19:15:33Z. The check `CodeQL` passed at 19:15:39Z and `Analyze` at 19:15:46Z.
    GitHub said `UNSTABLE`, then `CLEAN` from about 19:15:57Z, then `BLOCKED` from 19:16:09Z, with
    every check green, auto-merge on and no queue entry at any time. The 12 s of `CLEAN` are within
    what an entry takes, so they show nothing about PR 1. After the first merge the default setup of
    CodeQL had added the language `actions` by itself. `master` had results for two languages and
    the head for one. GitHub refused to run the scan of that head again. A worker brought a new
    head, and GitHub queued that one at once.
  - *This repository.* In 6 merged PRs (20, 23, 26, 34, 48 and 61) code scanning also ended after
    the arm and the last required check. GitHub queued each of them by itself, 36 to 158 s after
    the later of those two, and 2 to 8 s before the check `Analyze (rust)` ended. In 34 other merged
    PRs the entry came 4 to 31 s after the last check or the arm. Left out are PR 2, which was
    queued by hand, and PR 4, whose checks were from the day before its arm.
  - *Inferred.* On PR 1 GitHub looked at auto-merge before the scan was in and did not look again.
    The 6 PRs show that this is no rule, and why it happened is not known. So the core's rule asks
    only what GitHub could do now, and holds for any cause. That the missing language blocked PR 2
    is inferred from the two sets of results; GitHub names no reason.
- **The order of a disarm** (**judgment**, F6-J80). The core reads the PR. If auto-merge is on,
  the core turns it off and reads again. If the last read shows a queue entry, the core takes it
  out. While auto-merge is on, GitHub can queue the head at any moment, so only a read from after
  that moment says whether there is an entry. That read decides, and not the answer to the call:
  GitHub refuses the call when auto-merge is off already (observed once, 2026-12-23), and then nothing is wrong.
  Auto-merge can go off by itself in the queue: 12 queued PRs of ClickHouse and Kibana all showed
  it off, and 7 of them had it on before (observed 2026-12-23, not documented). While that read
  shows auto-merge on and no merge, the disarm has failed and is tried again (§6.1), also when
  GitHub accepted the call: the read is then older than the call, and it can miss an entry too. An
  entry that it does show is taken out all the same. A merge ends the disarm, whatever the read
  shows of auto-merge. A PR that is merged past the queue can show it on for good: rust-lang/cargo
  #17925 still does a week after its merge (observed 2026-12-23). That such a PR has nothing left
  to turn off is inferred. Whether GitHub refuses the call there is not tested, and the core makes
  none once a read shows the merge. Every try starts with a read and does only what is left, also
  after a restart. A disarm takes 4 requests, or 6 with an entry to take out. It takes 3 for an
  entry alone, and 1 when nothing is left to do.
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
  read, and `disarm-failing` names it after 2 min without a disarm (§6.1). What the core does bound is the time after GitHub answers again: the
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
- **An entry that outlives its arm is taken out** (**judgment**, F6-J102). GitHub can have begun
  to queue the head before auto-merge went off. Its answers can also lag behind its queue, and a
  first read can be older than an arm that the core just made. So an entry can show only after
  the last read of the disarm. The landing record holds the time at which the last arm of the PR
  ended. That is its `lander.disarmed`, or the moment at which the core took back a request that
  has no read-back yet, because GitHub can have carried that one out. An entry in an answer from
  after that time is taken for the entry of that arm, and the core takes it out as `not-armed`.
  The time is forgotten when an answer from at least 2 min after it shows no entry, and when GitHub names a
  removal of the head that is not the core's own. From then on
  an entry is somebody else's and stays (F6-J61, F6-J184).
  - An open PR is read every 60 s while the time stands, also when it is red or refused, and an
    unchanged answer that settles the question is recorded once.
  - A person who queues the PR in that time sees the entry taken out each time, until an answer
    from 2 min after the last take-out shows no entry. The core cannot tell the two apart, and each
    `lander.disarmed` starts the 2 min again. Where the `pr-refused` of an ended row names the merge
    on GitHub, it also says to wait 10 min: with a low budget the reads are
    5 min apart. Open: nothing says so for any other row.
  - A head that the core arms again at once keeps its entry. Its new request stands when the entry
    shows, and the read-back finds the entry and records it as the core's (F6-J93). If a landing
    STOP takes that request back, or starts between off and on, the entry is taken out.
  - An entry that GitHub shows more than 2 min after the arm ended, with an answer without one in
    between, stays. The time that GitHub needs is not documented.
  - An entry in an answer from less than 2 min after the arm ended is none that the queue can fail
    (F6-J111).
  - For the first minute the repo is read every 10 s, if no new arm follows (F6-J113).
- **A head that the queue fails between two polls** (**judgment**, F6-J120). GitHub takes auto-merge
  off when it queues a head. If the queue fails that head before the next poll, the poll shows a
  green head with auto-merge off and no entry, as before the arm. So the core reads the last removal
  from the queue (§1). A removal later than the one on record is an entry that came and went, and
  the head is `queue-failed` at that poll: about 60 s after the removal at most, or 5 min with a low
  budget. What follows is under "Queue removal" below.
  - **It counts for an arm of the core only**, one that stands or that was asked for and is not read
    back yet. A removal during a disarm waits for its read-back, which says whose it is, and the core's own does
    not count (F6-J185).
  - **Every reason counts but `merged`.** A removal by a person counts whoever made the entry (F6-J181).
  - **`merged` on a PR that still reads as open** is `queued`: GitHub shows the merge a moment later.
    An answer from 2 s after the merge of `NixOS/nixpkgs` PR 605825 said open and `merged`, and one from
    22 s after it said merged (observed 2026-12-24). As a removal that counts, it would be a false alert.
  - **An earlier head's removal** does not count. The first answer about a head says what was there
    before its arm. If that answer does not say it, or is older than the record, the first later one
    that GitHub names is only held. It counts if a poll showed an entry of the head and the removal is later than
    that (F6-J193).
  - **An old answer** counts for nothing, and the entry that it shows ended with the known removal. The record
    keeps the latest removal, also across heads.
  - **A removal from before the entry** says nothing of how that entry ended (**judgment**, F6-J193). GitHub can
    name it beside the entry, or only after the entry is gone. The core then waits for the removal of the entry itself.
  - **An answer that shows the entry and names its removal** counts once the entry is gone.
  - **While GitHub does not say it**, the core still arms such a head again at each poll with no alert,
    until an answer names a removal (open).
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
  toward the re-arm limit (**judgment**, J84).
  - **What it does not guarantee.** On a repo that does not require `review`, a head that GitHub was
    just queueing when the STOP started can still merge in the first minutes. No alert says so. If
    you rely on the STOP, look at the merged pull requests on GitHub a few minutes after it
    started. F6-J113 names the cases. On a repo that requires `review` this cannot happen: during a
    STOP the core posts no status on a queue commit (§3.3), and the queue does not merge without it.
  - **What it takes out** (**judgment**, F6-J110). Every head with an arm of the core, in the pass of
    the STOP, for the reason `landing-stop`: one with auto-merge on, and one that the queue holds by
    the core's arm. A head that is red or has a conflict is taken out too, because a check that runs
    again could merge it. The order is the one above (F6-J80), and while the STOP is on no head is
    pre-checked or armed.
  - **An arm that was on its way.** The STOP takes back an arm that has no read-back yet. If the
    effect runner was carrying it out, the read-back finds no request, and auto-merge is turned off
    as `not-armed` (F6-J70). An entry of it that shows later is taken out as well (F6-J102).
  - **What stays.** An entry that somebody else made during the STOP stays theirs, and it can
    merge during the STOP (F6-J61). One from before it is the core's by then, if the head was ready to
    be armed, and goes out (F6-J184). A person who queues the head within about 3 min after the STOP
    took it out loses the entry again (F6-J102, above). Auto-merge that somebody else turned on goes
    off as `not-armed`, with a STOP and without one, and an entry of the same head goes out with it.
  - **A head that GitHub merged first** is merged. The disarm reads the merge, does nothing more and
    is read back. The poll records the merge, and the row is `done` as after any other. That is no
    error and raises no alert. The log shows the `lander.disarm_requested` before the merge.
  - **While GitHub fails**, the disarm is tried again (§6.1), and after 2 min `disarm-failing` says
    that GitHub can merge the head until it succeeds. It can take the head out only once GitHub
    answers. Under a rate limit the alert comes only after the limit (§6.1).
  - **The end of the STOP.** Each head is pre-checked again, and a green one is armed anew. A disarm
    that is still under way is finished first. A head that the last poll showed in the queue waits
    for the poll that shows it outside. A STOP that is set again, or gets another end, takes nothing
    out a second time, and neither does a core that restarts.
  - **An old answer after a short STOP** (**judgment**, F6-J111). For a moment GitHub can still show
    the entry that the disarm took out. An entry counts for `queue-failed` only in an answer from at
    least 2 min after the last arm ended. The first disarm after a STOP can rest on such an answer
    too, and take out a head that has no entry any more. That is harmless: the disarm reads the PR
    first and does only what is left (F6-J80).
  - **What the driver sees.** `core status` shows the STOP, with its end and its reason. A head that
    was taken out is `green`, with `held by landing STOP until <time>` beside it (F4-J48). The user
    sets and ends the STOP with `core stop` ([flow 4 §10](flow-04-scheduling.md#10-ui-view)).
- **A hard STOP holds no landing** (confirmed 2026-12-13, [§1.6](../05-glossary.md#16-knobs): it blocks
  launching only, and "reconciling, merging and closing continue"). The core goes on arming, and
  takes no head out.
- **Queue depth is no throttle** (verified, flow 1 refusal 5).
- **[MWE] Queue removal** (verified, T-2870; flow 1 §4 step 4; **judgment**, F6-J180 to F6-J185). The core
  puts a head back once by itself, because the queue can fail a good head: the integration branch moved, a pull
  request before it was the fault, or a check is flaky. When the same comes again, a fix round starts (§9).

  | GitHub's word | who did it | the first time on a head | when an arm does not help |
  |---|---|---|---|
  | `failed_checks`, `checks_timed_out`, `stack_invalidated`, a new word, or none | the queue | the head is armed again | a round, one at a time for a repo, and not while the integration branch fails |
  | `merge_conflict`, `invalid_merge_commit` | the queue: the head does not merge with what is before it | the head is armed again | a round, which waits for no other one and for no branch |
  | `manual`, `queue_cleared` | a person | nothing. `pr-queue-failed` says so | nothing |
  | `merged` | the queue | no removal | — |
  | not said yet, or only one from before the entry | not known | nothing. `pr-queue-failed` says so from the second answer without the entry on, until GitHub says it | — |

  - **Green by itself.** Only a head that passes its required checks, its review and the pre-check is armed
    again. One that is red, blocked or in conflict gets its round at once, with that as the reason. While a
    check runs again, the alert says that the core goes on once it passes. It starts no review of a head that is
    out of the queue. So one whose repo starts to require `review` just then waits for a person. A waiting
    `core task unstick` also holds the arm, because its run pushes another head.
  - **How often.** A head goes back once for each of GitHub's words, and at most twice (`QUEUE_REARMS_MAX`).
    So one head has at most 3 arms that count. A pull request has at most 7 rounds and 2 investigators (§9), and so 10 heads:
    30 counted runs of the queue at most, and 20 when the word is always the same. An arm after a disarm of the
    core, and an entry that a person makes, come on top. An arm costs 3 requests to GitHub
    and one run of the checks on the commit of the queue. A new head starts the count again, and so does a pull
    request that was closed. A restart does not.
  - **An arm that is not counted.** What the core itself takes out is no removal (F6-J185), and the head is
    armed as after any disarm. Each needs a disarm before it, so this is no loop.
  - **Before GitHub names the removal** no round starts, also when the head is red, blocked or in conflict: a person can have
    taken it out. The alert comes with the second answer that shows no entry, and says to add the head to the queue on
    GitHub. After the first one the head can be merged, with GitHub about to show it. If GitHub never names the removal, the head stays out until somebody does that, a new head comes, or
    somebody runs `core task unstick` (F6-J193).
  - **A person's word is the last one** (F6-J181). The head stays out until somebody puts it in the queue on
    GitHub, a new head comes, or somebody runs `core task unstick`. No round starts meanwhile, also when the head
    is red or in conflict: its new head would go to the queue.
  - **An entry that a person makes becomes the core's** (F6-J184), once the head is green by itself, passes the
    pre-check, and no landing STOP is on. The core asks for the arm, finds the entry there and changes nothing on GitHub. From
    then on the commit of the queue gets its `review`, and a landing STOP or a fixer row takes the head out as any other.
  - **Checks that were only stopped.** If every required check that GitHub names on the queue's commit was
    cancelled, went stale or did not start, no change of the code helps. After the second removal the alert says
    to add the head to the queue again.
  - **STOPs.** A landing STOP delays the arm, and `core status` shows `held by landing STOP`. What the
    core takes out for it is no removal. A STOP with the scope `repairs` holds the round and not the arm. A
    hard STOP does not hold the arm. For the round it is as for every launch ([flow 4 §4](flow-04-scheduling.md#4-the-gates)).
  - **A head that P1 refuses**, because somebody else pushed it, is neither armed nor repaired. The alert says so.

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

- **The core is the only GitHub client.** The factory gives a worker no `gh` and, in the App
  mode, a token that can only push ([flow 5 §3.9](flow-05-jobs-and-runtimes.md#39-github-tokens-per-job);
  what a worker can take for itself is in
  [§3.4](#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)),
  so there are no bare pollers to add up (confirmed: hosts hold no long-lived
  credentials; the single reader **judgment**, F6-J8).
- **One query per repo per poll** reads every open factory PR (head, checks
  with their required flag, mergeability, auto-merge, queue entry, merge
  commit), plus the integration branch's head runs (**judgment**, F6-J8). In the MWE
  the reader also reads the paths each PR changes (below), the jobs that a goal's static
  check names, and the release run of a `releasing` milestone
  ([flow 11 §8.2](flow-11-generators-goals.md#82-the-release-run)).
- **The rules in force, with every poll** [MWE] (**judgment**, F6-J64). The rules call of a
  poll is the read that gives each check its required flag. Its answer is also compared with
  the last one that was recorded for the repo, the read-back of the enrolment at first. When
  the required checks differ, whatever their order, the poll records
  `gh.rules_observed {repo, required_checks}`, and after it the news of the pull requests,
  which the core judges by the new rules. So rules that change at every poll hold back no
  news.
  One change is recorded alone: the first read that shows `review`. The core takes its arms
  back on it at once. An observation of that poll was asked before, so it would show an
  auto-merge that the core just turned off as somebody else's. The next poll brings the news.
  This happens once for a repo, because the core does not believe that `review` is gone.
  An unchanged ruleset records nothing. Before the settings of a repo are read back there is
  nothing to compare with, and nothing is recorded (F6-J18). No call is added.
  - **What the core believes of it** (**judgment**, F6-J65). GitHub holds a pull request to
    its own rules, so the core follows them. A check that the read names is required at once,
    and a head that was `green` without it is `open`. A check other than `review` that the
    read leaves out is not required any more. One that GitHub already showed on a head counts
    until the next observation of that pull request, which holds the new required flag. If that read
    was wrong, the core arms early and
    GitHub still waits for the check. Two things are not believed of a poll: that `review` is
    gone, and that no check is required at all. A read that lost a rule looks the same as
    either, and a core that drops `review` on it arms a head on a status that anybody can
    forge. The core holds on to these checks. It still judges each head, and it lands only on
    its own verdict. The alert `ruleset-mismatch` names the repo and the checks, and clears
    when a poll shows them again. The core does not write the ruleset: that is the user's.
    Nothing lets the user tell the core that `review` is gone for good. A second
    `repo.settings_applied` would set the record whole, and nothing records one in the MWE.
  - **A read is whole or it is no read** (**judgment**, F6-J66). GitHub gives the rules in
    pages, and the reader follows a full page with the next one. A read that fails, or
    whose answer is no list of rules, fails the poll, and nothing is recorded. A `304` stands
    for the answer that the reader got for the same page before. While the REST budget is
    used up, a poll goes on with the pages that it read last. The read-back of the enrolment
    does not: it fails.
  - **What it does to a pull request.** The fold computes the state of every landing record of
    that repo again, and of no other repo. When the ruleset gains `review`, a head without a
    verdict goes from `green` or `armed` to `open`, and an arm of the core is taken back, also
    when the queue holds the head (§5, F6-J61). A head that is ready gets its review in the same
    pass (§3.1). A merged pull request stays as it is, and gets
    no alert (§3.2). If the poll that shows `review` is also the first after the merge, the next
    one records the merge, `review-mismatch` names the pull request, and no command clears it. When
    the ruleset gains another check, an armed head stays armed, and
    GitHub merges it when that check passes.
  - **What a poll cannot see.** A ruleset that changes after the rules call of a poll is news
    of the next poll of that repo. Until then the core decides on the old rules. A head that
    it arms in that time, on a ruleset that just gained `review`, waits on GitHub for a status
    that anybody can post. The rules call returns the rulesets alone. A `review` that classic
    branch protection requires is not in it, so the core does not see that it is required
    (GitHub's documentation, not tested). And while the REST budget is used up, a poll goes on
    with the rules that it read last. A change then waits until the budget is back.
- **One PR that cannot be read** (**judgment**, F6-J17). GitHub answers a query
  in which one tracked PR does not resolve (it was deleted, or the token cannot
  see it) with the data of the other PRs and an error whose `path` names that
  PR's alias. The reader keeps the others and records `gh.pr_unreadable` for
  that PR once, with the reason of the first poll that failed. A later poll
  that fails for another reason records nothing, so the alert does not end and
  start again. The landing record keeps its last observation, and the alert
  `pr-unreadable` names the PR until an observation of it is recorded again. For
  the row of a replaced ruling it says that `core task drop` ends the row (F2-J164), and the same for
  a row that undoes an option (F2-J170). An
  error with no path, or with a path that names no tracked PR, fails the whole
  poll.
  - **No read is no fact.** A PR that an answer does not hold was not read. The
    arm and the disarm read the PR first (§2 step 5); while it is unreadable
    they fail, write nothing and record nothing. The intent stays in the outbox
    and is tried again, with the wait of any failed effect. So `lander.disarmed`
    is recorded only after a read that showed auto-merge off, or the PR merged (J125,
    F6-J80).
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
    time, so four more rules share it out. A disarm that was not tried yet
    goes before every other due effect, whatever its place in the outbox.
    After a disarm fails, one other due effect has its turn before a disarm
    that failed before, and of those disarms the one that has been due the
    longest goes first: two disarms that each took 30 s to fail were otherwise
    due again in turn, and no other effect ran at all. The other effects take
    turns in the same way: one that was not tried yet goes first, then the one
    that has been due the longest. In the order of the outbox, eight calls that
    each hung for 30 s left the last ones without a try. And every call to GitHub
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
    unless the PR was last seen red, conflicting, queue-failed or refused
    (J98): the record keeps the state of its last observation.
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
    hour at 60 s. So after an outage a list can stay unknown for about as many polls as the outage
    lasted, and never for more than 32. At the 5-minute cadence that is up to 2 h 40. A new head, base branch or number of files starts from the first try, and so does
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
  - **A head that the core knows and did not see yet** (**judgment**, F6-J96). A red,
    conflicting, queue-failed or refused PR waits for a hand, so it is read every 5 min. Once
    the current attempt of its task attests another head than the one last observed, the hand has
    come. A repo that was read every 5 min is then read at once, and every 60 s until an
    observation shows that head. A repo that is already read every 60 s keeps its cadence, and a
    result that arrives during a read waits for the next one, 60 s later. The
    fast reads end 10 min after the last runtime event of the run, or when another attempt
    becomes the current one. A budget that runs low ends them too, as it does every fast read,
    but not the read at once.
  - **A PR whose arm just ended** (F6-J102) is read every 60 s too, until an answer from 2 min
    after that end shows no entry in the queue. For the first minute its repo is read every 10 s,
    while no new arm follows, no rate limit is on and the budget is not low (**judgment**, F6-J113).
- **Rate limit** (**judgment**, F6-J8): the reader tracks the remaining budget
  from the response headers. On a 403 or 429, or a GraphQL answer with status 200 whose errors or
  message name a rate limit (**judgment**, F6-J122), it honours `Retry-After` or the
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
  the answer is the later word. An answer that differs only in what it leaves out, `merge_state` or
  `last_removal`, is no news (**judgment**, F6-J121). The one answer that a wait of §5 needs is
  recorded all the same. A poll with no news records one `gh.poll`
  event per repo with the time and the rate budget. The first poll after a start of the core records it
  after its news too. Each poll records the PRs that merged, then the runs on the integration branch and then
  the other PRs (**judgment**, F6-J177). Rules read only recorded
  observations, so a replay reaches the same verdicts (**judgment**, F6-J9,
  revised 2026-12-22; J47).

### 6.1 Effects that keep failing [S]

The effects are the repo settings, the token mint and revoke, the read of a task's branch
(F6-J131), the pull request and its close, the arm, the disarm and the `review` status. A failed one is
tried again after 1 s, doubling to 5 min (a disarm to 30 s, F6-J20). What follows is
**judgment**, F6-J36, and F6-J37 for the disarm.

- **Each failure is recorded** as the input `effect.failed`, with the time since
  the first failure and the number of refusals in a row. The effect runner
  measures both. The rules decide on them, so a replay decides the same. The time goes
  on after a restart, from the last failure that the earlier core recorded. The count
  starts again. Once the alert stands, only a refusal of an effect that can still be
  given up is recorded, so the log does not grow with an outage or with a disarm.
- **A refusal is an answer that says no to the call itself:** status 401, 403,
  404, 410, 422 or 451; a GraphQL answer whose every error is `FORBIDDEN`,
  `INSUFFICIENT_SCOPES`, `NOT_FOUND` or `UNPROCESSABLE`; a settings read-back
  that lacks a required check the config asks for; and a call the credential
  mode cannot make. Everything else is no refusal: a rate limit, a 5xx, a lost
  connection, an answer of the wrong shape, an unreadable PR. A 403 is a rate
  limit when it has a `Retry-After`, an empty budget or the words "rate limit".
  A budget that is used up is a rate limit too, also for the calls that the core holds
  back until its reset (§6).
- **One refusal proves nothing.** GitHub answers 404 just after it created what the
  call names, and it can answer any of these while it fails. Time tells them
  apart. An effect is given up after **10 refusals in a row** and **15 min** of
  failures. Any other failure starts the count of refusals again. The time is read
  only when a try fails. With the waits above, the first try after 15 min is the
  12th, at about 18.5 min.
- **The alert `effect-failing`** is raised after 15 min of failures of any kind,
  so also when nothing is given up. That too is the try at about 18.5 min. The alert
  names the repo, the task, the job or the PR, the effect and the reason. It keeps its
  first reason while the later failures are not recorded. A recorded refusal with
  another reason replaces it. Once the effect is given up, the alert also says when, and
  names `core effect retry`. It clears when the effect succeeds or is not owed any more.
  The read of a task's branch is not owed any more once it is given up, so this alert never
  says that. The investigator of the task's deaths then reads why GitHub refused it (F5-J83, F5-J146).
  A job whose attempts get no token has one of its own, because each attempt is another
  mint (F5-J63). It is raised when an attempt of the job reaches its start deadline (10 min,
  J111) without a token. It clears when an attempt of the job has its token in time, or when the
  job ends.
- **`effect.given_up`** takes the effect out of the outbox. The core tries it again:

  | effect | tried again after |
  |---|---|
  | all but the last | a restart of the core, which is how a new token or a new config comes in; `core effect retry --reason <text>` |
  | the arm | a new head, or a head that turns green again: that is a new arm |
  | the pull request | `core task unstick`, whose worker job brings a new result: `unstick` takes a `running` task when this alert stands for its PR (extends J98). Once its job started, the request that was given up holds the row no more (**judgment**, F6-J189). The row of a replaced ruling gets no new run: `core task drop` ends it, and the alert says so (F2-J164) |
  | the `review` status of a head | a new head, when that has its own verdict. `core task unstick` brings one: it takes a `running` task when this alert stands for the head of its PR (**judgment**, F6-J44) |
  | the `review` status of a queue commit | a new queue commit. The queue takes an entry out whose required check does not come in time, and the PR is then `queue-failed` (§5), which `unstick` takes |
  | the close of a pull request | the end of that pull request on GitHub. When somebody closes it there, or it merges, the core only has to read it (F6-J142) |
  | the token mint | the next attempt of the job. An attempt that waits for its first token reaches its start deadline (J111) before the mint is given up. Another alert of this kind then stands on the job (F5-J63) |
  | the token revoke | nothing else. Until then the token lives to its own expiry |
  | the read of a task's branch | not at all: the result that waits for it is refused at once, and the next attempt asks its own question ([flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload)) |

  A PR whose status was given up has no `review` on GitHub, so nothing merges and the core
  does not arm it. For most refusals the operator ends the cause, such as a login without the
  scope, and runs `core effect retry --reason <text>`. A commit that has its 1,000 statuses takes
  no more, and there only a new head helps.

  The alert stands through a retry, and still says when the effect was given up, until
  the effect succeeds or is given up again.
- **A disarm is never given up** (F6-J37). While it fails, GitHub may merge a head
  that nobody attested. It is tried every 30 s for as long as it is owed. After
  2 min of failures of any kind it raises its own alert, `disarm-failing`. Its text says
  that GitHub can merge the head until the disarm succeeds (F6-J112). Under a rate limit
  the next try waits for the end of the limit, so the alert comes only then, if that try
  fails too. This is
  the most serious alert there is: `core status` lists it first, and it needs the
  user ([flow 8 §6](flow-08-recovery.md#6-telling-someone)), who can turn
  auto-merge off or close the PR on GitHub. Once the alert stands, its failures are
  not recorded any more, so it keeps its first reason.
- **The reason is GitHub's text.** It is recorded on one line, cut at 300
  characters, with every GitHub token in it replaced by `[token]`. A character that
  controls the terminal, ends a line or turns the direction of the text becomes a space.
  The reason of a call that got no answer names each cause down to the last, so a timeout, a name
  that does not resolve and a failed TLS handshake read differently. It holds no URL.

## 7. Done semantics

- **A task's PR work is done when GitHub says merged.** A `running` row whose
  every PR in `prs` is `merged`, into the integration branch (**judgment**, F6-J186), and with no landing in progress closes `done` by
  the computed path, provided its brief validates (confirmed, flow 1 §2:
  "computed: every PR in `prs` merged and no land process"; brief, T-3029). A
  worker's `finish` result alone never closes a row that has a PR (refusal 6).
  A row that is `blocked` at its relaunch cap closes the same way (F5-J147), and so does one that waits for its redesign
  (F6-J197).
  It stays `blocked` when its last PR is not merged there, also when the row lost that PR: somebody merged it into
  another branch (F6-J186), or closed it unmerged (**judgment**, F6-J194).
- **[MWE] A fix counts only when the integration branch is green.** After the merge a fix row
  closes `done` at the first completed run that is news on the integration branch, when no workflow
  with such a run fails (**judgment**, F6-J10, F6-J165). A run is news when its commit
  is not the one that the core knew for that workflow at the merge. A red one leaves the row
  `running`, with the alert `integration-red`. If the workflow only runs on dispatch or schedule,
  the core dispatches it (verified, the `ci-fix` trap; flow 1 §4 step 5). Until then the row stays
  `running`. It holds no reservation, no file and no place in its area (F6-J163).
  - A fix row that is `queued` or `blocked` at the merge is `done` at once, because it would launch
    for a branch that landed. A live attempt is cancelled first, and the owner is `done` after that.
- **A PR closed unmerged by an actor other than the core** (confirmed
  principle 2026-12-20, decision B: the factory clears stuck tasks itself;
  the rule **judgment**, J80): `task.pr_unlinked` removes it from `prs`, and the
  task requeues fresh from its brief, so its next attempt opens a new PR. The
  requeue does not count toward RELAUNCH_MAX and has no backoff. A row at its relaunch cap loses the PR too, and stays
  `blocked` (F6-J194). A close is this
  case unless the core requested it (next item). If somebody opens the PR again and
  the row links it again, a fresh landing record replaces the closed one (F6-J53).
  If no row links it again, the old record stands, and no task has the PR. The core
  then arms nothing on it, and turns off auto-merge that is on (F6-J70).
- **A PR that somebody merged into another branch** (**judgment**, F6-J186). The work is not on the
  integration branch, so the row is not `done`. It stays `running`. While it waits for a person, it holds no
  file and no place in its area ([flow 4 §4](flow-04-scheduling.md#4-the-gates)). The core leaves the merge as it is and starts nothing by itself. The alert `pr-merged-elsewhere` names
  both branches and the two ways on:
  - `core task unstick` starts a run, which brings the work to the integration branch with a new PR. The
    old PR leaves `prs` as the run starts (`task.pr_unlinked`, `merged-elsewhere`), because the row could never be `done` with
    it. It also leaves when the merge shows while the core opens the next PR of the row, or once that one is linked. An
    earlier PR of the row that landed does not bring the work of a later one, so the later one stays and waits.
  - The prompt of the run names the PR, both branches and the merged head. It says that GitHub can have deleted the
    branch of the row, and how to fetch that head.
  - If somebody merged the other branch into the integration branch meanwhile, the run finds nothing left to do and
    names no branch. The row is then `done` once GitHub shows that the integration branch has the merge commit or the
    merged head ([flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload)). Otherwise the result is refused, and the third refusal
    ends in `relaunch-cap`.
  - `core task drop` ends the row, when the work belongs on the other branch alone.
  - A row that is `blocked` as `not-reproducible` or at the relaunch cap gets the same alert. At the cap it gets no
    investigator, and one at work is cancelled: its verdict could start the row before the person decides. The alerts
    `relaunch-cap` and `subject-job-failed` of that cap end, so one alert stands. One that
    is `queued`, or has a live attempt, gets none, because its run brings a PR of its own. A `paused` row waits
    for the user anyway.
  - The fix rows of the PR end as after a close.
- **[MWE] The core closes the PRs of a row that ends without merging them**
  (**judgment**, F6-J14). A row can end with an open PR in two ways: it closes
  `done` with `finished_by`, for example after a redesign, or it is dropped. Its
  follow-ups or its new option replace that PR, and nobody else would close it. In
  the transaction that ends the row, the core appends `pr.close_requested` for each
  PR in its `prs` that is open and that no other live row links. For a row that
  ended it opens and updates no PR. Two other writes on a linked PR that is open go on. The core posts
  its own verdict as the status `review`, and it turns off auto-merge (F6-J70), which is the exception to
  the rule that the core leaves such a PR alone (F6-J140). The
  effect runner disables auto-merge, takes the PR out of the merge queue (in the order of
  F6-J80) and closes it, and the read-back is `pr.closed`. If GitHub merged the PR first, the
  read-back is that merge, and the core does nothing more. A PR that is already closed is recorded
  as such. The effect reads the PR again before the close. GitHub can still merge between the
  two. So the answer to the close says whether the PR was merged, and that is then the
  read-back (**judgment**, F6-J41). The row has ended, so the close
  records no `task.pr_unlinked` and requeues nothing. The branch stays, so that a
  follow-up can read its commits. Nothing deletes it in the MWE. So `core task drop` takes a row
  with an open PR (F4-J24), and its answer names each PR that the core closes.
  - *GitHub merged first.* The row stays `dropped` or `done`. `core status` shows the PR as
    `merged … , merged before the core could close it` (F6-J143).
  - *While the close is owed,* `core status` says `the core closes it` beside the PR, or that the core
    gave it up and that `core effect retry` tries it again. The row holds
    no file and no place in an area any more, and its review is cancelled. A row that waits for the
    *end* of this one waits for the close too (F4-J42).
  - *A STOP does not hold the close,* also not one scoped to `landing`, because a close is no merge
    (F6-J144).
  - *A PR that somebody opens again afterwards* stays open (F6-J141).
  - *A PR that a person opens from the branch* after the row ended is not the core's (F6-J140).
- **[MWE] A `fix_of` row whose PR is closed, by anyone, or merged into another branch, is dropped** with reason
  `pr-closed`, also while it is `running`. The core cancels its attempt
  (**judgment**, F6-J14). A fix counts only after its PR has merged, so the row
  could never be `done`. The owner is unlinked and goes back to the queue once that
  attempt has ended, because its next job writes the same branch (**judgment**, F6-J162).
- **[MWE] One row at a time writes the branch of a PR** (**judgment**, F6-J161). It is the fix row
  with a live attempt. Without one it is the owner, when that runs, is `queued` or has an `unstick`
  that waits. Else it is the newest fix row. Every other fix row of the PR closes `done` with
  `finished_by` that row. While a fix row has a live attempt, `core task unstick` and `core task
  drop` refuse the owner.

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
- **The daemon answers for a task once its runs there have ended** (**judgment**, F6-J130; issue
  88). A lost host can come back with a run of the task alive. It then gets the `Kill` and the
  `Cleanup` together. The daemon waits for the end of the run, however long that takes, and then
  up to 5 s for each worktree that a process still uses. After that the keep rules decide. Until
  the answer the core owes the request, so each new session of the host gets it again, also after
  a restart of the daemon or the core. The daemon's log says which cleanup waits.
- A host whose run died at the kill deadline and may still live is asked only once it
  says that the run is over ([flow 5 §7.7](flow-05-jobs-and-runtimes.md#77-a-kill-that-no-host-answers),
  F5-J61). This holds for a task and for a job without one.
- **[MWE] A job without a task is cleaned up when it finishes**, whatever its outcome
  (**judgment**, F6-J31), and so is that of a `research` row, which writes no branch (F5-J152). The core appends one `cleanup.requested {job_id, host_id, paths[]}`
  for every host that got one of its attempts and did not reject it. `paths[]` is empty,
  which means every directory that the daemon's ledger holds for that job. So the directory
  of an attempt that died before its `Started` goes too. A rejected attempt leaves none: the
  daemon removes it with the `Reject`.
- **[MWE] The directory of a judged head**, and that of a branch to read ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)),
  has other keep rules (F6-J31). The daemon knows it in its ledger: the attempt's directory is
  named after its own job, and its branch is empty. An attempt whose placement was cut off
  names no path and no branch, and counts too. The daemon keeps the directory only for a live
  process in it or a running attempt of the job. A dirty tree or an unpushed commit does not
  keep it, because the run writes no branch and there is nothing to save. The directory is no
  worktree, so the daemon deletes it and leaves the mirror alone. The job's own directory goes
  with the last attempt in it.
- **[MWE] The path to delete** is built by the daemon: its work root, the job id and the
  attempt number of its ledger. It reads no path from the command. The core's id must be one
  path segment. The daemon follows no link: not one in the place of the job's directory, not
  one in the place of the attempt's, and not one inside it. A placement deletes what is left of
  its own attempt in the same way, and a link in the place of the job's directory is a
  `worktree-failed`. The work root itself may be a link. A directory that is not there
  counts as removed, so a cleanup can run twice. A file system that is mounted inside the
  directory is emptied. Root can make such a mount, and so can the daemon's own user through
  FUSE. The rule about links covers deletions only. During a placement git and the diff are
  written by path. When another process of the same user puts a link there meanwhile, they can
  be written elsewhere, and nothing is deleted there.
- **[MWE] It waits before it keeps** (**judgment**, F6-J38). A host that was away can get the
  `Kill` of an attempt and the cleanup of its job together. The core sends the kill first when it
  owes both at the start of a stream. The daemon waits up to 40 s for the attempts of the job to
  end, and then up to 5 s for a process in a directory. A kill whose reads of `/proc` hang can
  take about a minute ([flow 5 §7.6](flow-05-jobs-and-runtimes.md#76-the-end-of-a-runs-stream)).
  The daemon then keeps the directory as below, and no limit is longer for that case.
- **[MWE] It asks again** (**judgment**, F6-J38). When a host kept a directory of such a job,
  the core appends a new `cleanup.requested` once the daemon of that host has started anew, and
  not before. The alert `cleanup-kept` stands until the answer. A daemon from before the
  cleanup of jobs keeps the directory. It finds no git repository there and answers
  "unreadable". With its work root inside a repository it can also answer "dirty tree" or
  "remove failed". The daemon that replaces it is asked again and removes it.
  One case is lost: for a placement that was cut off, such an old daemon knows no path and
  answers that it removed and kept nothing. The core reads that as done, and the directory
  stays.
- A host that is offline gets the request when it re-registers (commands are
  re-sent from `last_cmd_seq_applied`, flow 5 §3.2).
- The remote branch is deleted by the repo's automatic head-branch deletion
  (§3) when its PR merges. The branch of a closed PR stays (§7).

## 9. Red, conflict and late red

| signal | [S] | [MWE] | [v1] |
|---|---|---|---|
| `red` PR (a required check failed on the head, with `review` read from the core's own verdict as in §1, and no live attempt on the PR) | an alert; the driver clears it with a logged `unstick` (J80) | a P0 fixer row (`fix_of`), fresh per round, per [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder), and `pr-red` when none starts (below); the full ladder, with the investigator and the redesign escalation (confirmed 2026-12-22, J52-Q3: J52's single-round cut is dropped) | same |
| `conflict` | an alert; the driver's `unstick` (J80) | a fixer round: a `fix_of` row (a conflict counts as a round, flow 1 §3; confirmed 2026-12-20, decision F) | the lander re-lands a conflict PR it landed itself, one try per head (verified, T-2134; v1 confirmed 2026-12-20, decision F), as a mechanical daemon action job with no runtime (**judgment**, F6-J12) |
| `queue-failed` | an alert; the driver's `unstick` (J80) | the head is armed again, and then a fixer round. `pr-queue-failed` when neither starts (§5, F6-J180) | — |
| `armed`, and not in the merge queue for too long (§5) | an alert, `pr-not-queued`; it ends when GitHub queues the head, or with the driver's `unstick` (F6-J95). A landing STOP, a conflict, a refusal and a missing `review` end it too, because then no arm of the head stands or follows | same | same |
| `refused` by the pre-check (§4), and no live attempt on the PR | an alert, `pr-refused`; the driver's `unstick`, or the end of the fact, such as a draft made ready (F6-J71). For a row that rests or ended the alert says what is left (§4, F6-J103) | same, but for P3 | same |
| `merged-elsewhere`: merged into another branch than the integration branch | an alert, `pr-merged-elsewhere`; the driver's `unstick` or `core task drop` (§7, F6-J186) | same; its open `fix_of` rows are dropped | same |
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

**When a round starts** [MWE] (**judgment**, F6-J170 to F6-J185). The core starts one for a `block`, a
failed required check, a conflict, and a green head that the merge queue took out again after an arm (§5). A `block` goes first, because its findings are the most exact
word on the head. The row is P0 and has the goal, the footprint and the tags of the owner. Its
`checks` names what failed on the head, whatever the reason is. A row can wait for hours, so its run is told
of the checks that fail on that head when it starts.

- **How often.** A head gets one round. A pull request gets at most 3 (`FIX_ROUNDS_MAX`, one constant
  in the core), over all its heads and all reasons, before an investigator looks into it (below). The core counts the rows that it made and that had a
  run which started (F6-J175), so a restart, an `unstick` or a PR that somebody opens again does not start the count
  again. A new PR of the same task does.
- **Only when nobody has the PR in hand.** Its row is `running`. The owner has no live attempt and no
  `unstick` that waits, no fix row is `queued` or runs, and GitHub had its time to show the
  head of the last run. After a start of the core, GitHub has to answer first: what the core knows
  from before can be days old.
- **Only for a head that could land.** A head that P1, P2, P6 or P7 refuses gets none (§4). That is
  the push of a person, a PR into another branch, a draft, or a repo that is not the factory's own.
- **Not when a person said no.** A fix row that a person dropped ends the rounds of its PR for good. This
  is how to stop them for one PR: `core task drop T-2`, once no run of that row lives. A round that is
  `blocked` or `paused` holds the next one.
- **Reds that no change of the code can end.**

  | the red | what the core does |
  |---|---|
  | a required check never reports | nothing is red, so the PR stays `open`. No alert of its own comes, only `idle` once the whole factory has done nothing for 2 h (F4-J57) |
  | a check was cancelled, went stale, wants an action, or its workflow did not start | no round; `pr-red` says to start it again on GitHub |
  | the review failed and left no verdict | no round; `pr-unjudged` (§3.1) |
  | every workflow that ran on the newest commit of the integration branch failed | a failed check gets no round until one passes there, on the head and in the queue; the alert names the workflow. A `block` and a conflict get theirs |
  | each required check that failed in the merge queue was only stopped | no round; `pr-queue-failed` says to add the head to the queue again (§5) |

- **Not under a STOP with the scope `repairs`** ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J84). It
  stops the rounds of every PR: none starts, and no fix row launches. The alert of the PR says that the next
  round starts after its end. A landing STOP holds only the arm of the repaired head, and a STOP on a host
  tag, an area or a class holds no round. Closing the PR ends its repair, and its task then starts again
  (§7, J80).
- **Not launched under a hard STOP** ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J86). The round gets
  its row, which waits for the end of the STOP and then reads its PR again (below). So a long STOP uses up no
  round and no head, and nothing starts for a fault that is gone. The PR has no alert meanwhile, and
  `core queue` names the STOP.

**After the third round** [MWE] (**judgment**, F6-J190 to F6-J192, by [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).
When the PR is stuck again, for any of the four reasons, the core starts an investigator in the same pass, and no alert comes.
It is a `fix_of` row of the kind `investigator`, P0, with the goal, the footprint and the tags of the owner. All that this
section says of a round holds for its row too: when it starts, what holds it, the STOPs, its turn, its end, and that its
run keeps the head from an arm. It can look into a head that had its round. How it ends:

| the result ([flow 5 §5.3](flow-05-jobs-and-runtimes.md#53-investigator-payload-mwe)) | what the core does |
|---|---|
| `plan`, hand-off `fixer` | the next round carries the plan out. `fix_of` names the judgment as `plan`, and the head can be one that had its round. A round that ended before its first run leaves the plan to the next one. The later rounds of the cycle read the plan as what did not work |
| `plan`, hand-off `self` | the head that it pushed is attested, checked and reviewed. If it is stuck, a round follows |
| `needs-redesign` | no repair starts for this PR any more. The core raises the redesign decision with the question in the same pass ([flow 2 §3](flow-02-decisions.md#3-raising-a-question)), and the fix rows are dropped with the reason `redesign` |
| any but `self`, and the branch has another head than the row began with | that head is not attested (F5-J156). P1 refuses it: it is neither armed nor repaired, and the alert names the judgment |
| it had a run and ended with no verdict, because the owner ran in between | rounds follow, as after a plan |
| it reached its relaunch cap, or a person dropped it | nothing starts by itself, and the alert says so |

The count then starts again: up to 3 more rounds, and a second investigator (`PR_INVESTIGATORS_MAX` is 2). After that one only the
round of its plan follows, and then the redesign decision (F6-J195). So a PR has at most 7 rounds and 2 investigators. A PR that had its 3 rounds before the core knew this rule
gets its investigator once GitHub answered for the first time after the start of the core, and its alert ends then.

**When a fix row waits, and when nobody needs it any more** [MWE] (**judgment**, F6-J174 to F6-J176). A
row that is `queued` reads its PR again before each launch, the first one and each relaunch:

| the PR now | the fix row |
|---|---|
| is stuck by one of the reasons above | launches |
| is not `red`, in `conflict` or `queue-failed`, on the head of the round | waits. It is `done` when GitHub can merge the head and each required check but the core's review passes, and also after 2 h (REPAIR_CHECKS_WAIT_H) |
| was taken out of the merge queue by a person, its checks were stopped, or the integration branch fails | waits for a person or for that branch. The alert of the PR says so |
| has another head, and the row had no run | `done`. Somebody pushed over the round. If the new head is red, the rules above decide afresh |
| has another fault on the same head than the one of the row, and the row had no run | `done`. The prompt of a run comes from the reason of its row, so the next row names the new fault |
| has another head, and the row had a run | launches, unless that head has failed checks (below). The run can have pushed that head and died, and only the next one attests it |
| has failed checks on the head or in the merge queue, and no conflict, while another PR of the repo has a repair of failed checks | waits for that one (below) |
| was not read since the core started, or GitHub could not read it the last time | waits for an answer of GitHub |
| is any of these, under a hard STOP or one with the scope `repairs` | does not launch before the end of the STOP |

- **One repair of failed checks at a time.** When a service outside is down, every open PR of the repo is
  red at once, or fails in the merge queue, and the first repair is enough to find that out. The turn begins with the launch of the
  first run and lasts through the rounds of that PR. It ends when its checks pass, when a person has to go
  on, and when its row is `blocked`, `paused` or over. In every case it ends 2 h after the last run of that
  PR ended: its checks may not end, and its next run may find no host. Launches that start no run hold the others for
  2 h in all. A run that goes on keeps the turn. A PR with a `block` or a conflict waits for nobody, also when it only
  had failed checks before. A row that was made for a conflict, and had a run, waits too once only failed checks
  are left. A round for a `block` or a conflict holds nobody.
- **What that leaves of a check that fails now and then.** As soon as somebody starts it again on GitHub, no
  new run starts, and the row ends when it passes. When nobody does, the round goes on as for a real
  fault: up to 3 runs, and then an alert.

**What a person sees.** While a round waits or runs, the PR has no `pr-red`, no `pr-conflict` and no
`pr-refused`. The same holds while an `unstick` of its row waits. `core status` and `core queue` say what a
fix row waits for, for example `waits for T-9, which repairs failed checks of the same repo`. When none
starts, the alert says how many there were, why there is no other one, and the
way out:

```text
ccc after 1 of 3 fix rounds: T-2 was dropped, so no other one starts. `core task unstick T-1 --surgery <S-n> --reason <text>` starts a run of T-1
ccc after 3 fix rounds and 1 of 2 investigators: it needs a redesign, says V-4, and the core does not ask for one now: the last fix row, T-5, attested no head. `core judgment show V-4` prints what the last investigator found. `core task unstick T-1 --surgery <S-n> --reason <text>` starts a run of T-1
```

**While the task waits for its redesign** its PR has none of these alerts, because the decision is what a person
reads. `core status` says `waits for decision D-1`, and whose turn it is. The core lands nothing of the PR (P4), and turns off
auto-merge that a person turns on (F6-J70). A head that a person puts into the merge queue stays there, and its merge ends the task
(F6-J197). When GitHub shows a head that no run of the task or of its repairs reported, or a PR
that somebody opened again after a close, the alert `pr-pushed` says what becomes of it (F6-J196):

```text
no run of T-1 or of its repairs reported ddd, so it can be the work of a person. T-1 waits for decision D-1, which asks how its work goes on. The core lands nothing of this pull request before that, and closes it once an option is chosen. The branch task/T-1 stays. The tasks of the option read the note of the answer, so name this head there if they have to use it
no run of T-1 or of its repairs reported ddd, so it can be the work of a person. The core closed the pull request, because decision D-1 is answered and other tasks go on with the work of T-1: T-6. They know of this head only if that answer names it. The branch task/T-1 stays. Once the pull request is closed, you can open it again on GitHub, and the core leaves it open
somebody opened this pull request again after a close. T-1 waits for decision D-1, which asks how its work goes on. The core lands nothing of this pull request before that, and closes it once an option is chosen. The branch task/T-1 stays. The tasks of the option read the note of the answer, so name this head there if they have to use it
```

`core status` says what a fix row at rest waits for: `waits for the merge of repo#7`, `waits for the
first new run on main`, or `waits for ci to pass on main, where its run 42 failed`.

**The skeleton's `unstick`** (**judgment**, J80, J98, from decision B). The
skeleton has no fixer, so the driver clears a red, conflicting, queue-failed or
refused PR, or an armed one that does not get into the merge queue (F6-J95), with `core task unstick <task> --surgery <S-n> --reason …`: the core creates a **new worker
job** for the task, working on the task's PR branch, whose first attempt has
reason `unstick` and carries the brief and the failing run in its prompt. The
job is placed outside the launch-queue check (the task is `running`, not
`queued`), though the gates of
[flow 4 §4](flow-04-scheduling.md#4-the-gates) for it still apply (F4-J33). A row that is
`blocked` as `not-reproducible` is taken too while its PR is red, conflicting, queue-failed or
refused (**judgment**, F6-J103): it goes back to `running` with the new job. The
unstick is not a death and counts toward no relaunch cap. It is an event with
`actor=driver`, class `unstick`, and so counts against the handover
([06-building-blocks.md — Driver](../06-building-blocks.md#driver-bootstrap-operator)).
In the MWE the fix rounds come first, and `unstick` takes the PRs that they leave. It is refused while a
fix row runs (§7). It also takes a PR that no review
can judge ([§3.1](#31-the-review-job-mwe), **judgment**, F6-J34). No fixer round starts for that
one, because no check failed. The command stays surgical and needs an open surgery
([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)).

## 10. Transitions of the landing record

| from → to | trigger | guard | action | label |
|---|---|---|---|---|
| — → `open` | `pr.opened` | attested head (§2) | `task.pr_linked`; task `waiting-on-pr` | confirmed |
| `open` → `green` | observation, the core's review verdict [MWE], or the ruleset as `repo.settings_applied` or `gh.rules_observed` records it [MWE] | all required checks pass on the head; for `review`, the core's own verdict is `pass` or `notes` | pre-check | judgment (F6-J1, F6-J16) |
| `open`/`green` → `red` | observation, or the core's review verdict [MWE] | a required check failed on the head; for `review`, the core's own verdict is `block` | §9 | verified (flow 1 §3) |
| `green` → `refused` | pre-check | a P-rule fails | §4 | per row of §4 |
| `open` → `refused` [MWE] | pre-check | the head lacks only the core's verdict, and P1 to P7 refuse it | §4 | judgment (F6-J100) |
| `refused` → `green` or `open` | any event | the pre-check no longer gives this refusal | pre-check again if it is green (§4) | judgment (F6-J71) |
| `green` → `armed` | `lander.armed` | pre-check passed; no hold; auto-merge off before | auto-merge on, the armed head recorded | confirmed |
| `armed` → `green`, or `open` while a required check runs again (F6-J188) | `lander.disarmed` | the head moved, a live attempt holds the PR, the core did not arm it, no `running` task links it any more, its base is not the integration branch (F6-J186), GitHub did not queue it, or a landing STOP is on (§5) | auto-merge off; pre-check again | judgment (J125) |
| `green`/`armed` → `open` | `gh.rules_observed` [MWE] | the ruleset starts to require `review`, and the core has no verdict on the head | the arm is taken back (§5) | judgment (F6-J27, F6-J61) |
| `armed`/`queued` → `queue-failed` | `lander.disarmed` | the disarm took no entry out, and the head was in the queue or GitHub named a removal meanwhile | §5 | judgment (F6-J185) |
| `armed` → `queued` | observation | queue entry present | — | judgment |
| `queued` → `merged` | observation | `merged` with a merge commit, into the integration branch (**judgment**, F6-J186) | flow 1 computed `done`; cleanup | confirmed (G9) |
| any open state → `merged-elsewhere` | observation | `merged`, and the base is not the integration branch | the row waits for a person (§7) | judgment (F6-J186) |
| `queued` → `queue-failed` | observation | removed from the queue | §5 | verified (T-2870) |
| `green`/`armed` → `queue-failed` | observation | GitHub names a new removal, and an arm of the core stands or is asked for | §5 | judgment (F6-J120) |
| `queue-failed` → `green` | `lander.arm_requested` | green by itself, no person took it out, and no arm for that word yet (§5) | the word is kept, and the head is armed again | judgment (F6-J180) |
| `queued` → `queued` | `lander.arm_requested` | somebody else queued the head, it is green by itself, and the pre-check passes (§5) | the entry is the core's | judgment (F6-J184) |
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
| `task.pr_unlinked` | decision | core | `task_id`, `repo`, `number`, `reason`: `closed-unmerged` (J80) or `merged-elsewhere` (F6-J186) |
| `pr.head_attested` | decision | core | `repo`, `number`, `head_sha`, `job_id`, `attempt` — a fixer's (or `red`-mode investigator's) new head (J93). The landing record keeps the last one |
| `pr.close_requested` / `pr.closed` | decision / read-back | core | `task_id`, `repo`, `number`, `head_sha`, `reason`: `finished-by` or `dropped` (F6-J14). `pr.closed` has the head that GitHub closed or merged, and `merge_commit_sha`, which is set when GitHub merged first (F6-J143) [MWE] |
| `review.status_requested` / `review.status_posted` | decision / read-back | core | `repo`, `pr`, `sha` (where it is posted: the head or the queue commit), `head_sha` (the head that was judged), `state`: `success` or `failure`, `judgment_id` (§3.3; F6-J28) [MWE] |
| `gh.pr_observed` | input | GitHub via core | the observation of §1. v3 added `changed_files` and the queue entry's `commit_sha`. A stored v1 or v2 reads with unknown files and no commit. v4 added `merge_state`, and an older one reads as `unknown` (F6-J90). v5 added `last_removal`, and an older one reads as `unknown` (F6-J120). v6 added its `failed[]`, and an older one reads with none (F6-J183). v7 added the queue entry's `enqueued_at`, and an older one reads with none (F6-J193) |
| `gh.pr_unreadable` | input | GitHub via core | `repo`, `pr`, `reason` (at the first poll that failed: GitHub's message, or the core's own words when the answer held no such PR or one of a shape the core does not read, F6-J19): a tracked PR that a poll could not read, recorded once until the PR reads again (F6-J17) |
| `gh.branch_run_observed` | input | GitHub via core | `repo`, `branch` (the integration branch), `head_sha`, `workflow`, `conclusion`, `run_id` |
| `gh.rules_observed` | input | GitHub via core | `repo`, `required_checks[]`: the checks that the rules in force on the integration branch require, as one poll read them whole. Recorded when they differ from the last read (F6-J64) [MWE] |
| `gh.poll` | input | core | `repo`, `polled_at`, `rate_remaining` (of the GraphQL budget), `changed: false` |
| `gh.rate_limited` | input | core | `repo`, `status`, `retry_after_s`, `until`. A poll of the repo failed on a rate limit, and the next one waits until `until`. A used-up REST budget that a poll could do without records nothing |
| `lander.precheck_refused` | decision | core | `pr`, `head_sha`, `rule` (P1–P8), `binding_fact` (e.g. the deleted ids) |
| `lander.arm_requested` / `lander.armed` | decision / read-back | core | `pr`, `head_sha`. The first one also puts a head back that the merge queue took out (F6-J180), and takes over an entry of somebody else (F6-J184) |
| `lander.disarm_requested` / `lander.disarmed` | decision / read-back | core | `pr`, `head_sha`, `reason`: `head-moved`, `live-attempt` or `not-armed` (J125, built); `unreviewed` (F6-J61, built); `not-queued` (F6-J90, built); `landing-stop` (J84, F6-J110, built). `lander.disarmed` v2 adds `entry`: `taken-out`, `not-there` or `not-known`, and an older one reads as `taken-out` (F6-J185) |
| `lander.merge_requested` / `lander.merged` | decision / read-back | core | `pr`, `head_sha` — the fallback direct merge on a repo without a queue (J84) |
| `ci.dispatch_requested` | decision | core | `repo`, `workflow`, `ref` (fix-done check) |
| `cleanup.requested` | decision | core | `task_id`, `host_id`, `paths[]`. v2 [MWE] has `task_id` or `job_id`, never both. A stored v1 reads as a task's (§8; F6-J31) |
| `cleanup.done` | input | daemon | `task_id`, `host_id`, `removed[]`, `kept[]`. v2 [MWE] as above |
| `effect.failed` | input | core | `effect` (`repo-settings`, `mint-token`, `revoke-token`, `open-pr`, `arm`, `disarm` or `post-status`, with what it is about), `refusals` (in a row), `failing_s`, `reason` (§6.1) |
| `effect.given_up` | decision | core | `effect` — the outbox owes it no more (F6-J36) |
| `effect.retried` | input | user / driver | `reason` — every given-up effect is owed again (`core effect retry`, F6-J36) |
| `alert.raised` | decision | core | `kind` (`pr-red`, `pr-conflict`, `pr-refused` (F6-J71), `pr-not-queued` (F6-J92, F6-J94), `pr-merged-elsewhere` (F6-J186), `pr-pushed` (F6-J196), `pr-closed` (F2-J166), `pr-still-open` (F2-J177), `pr-unreadable`, `pr-files-unknown` (F4-J52), `effect-failing`, `disarm-failing`, `cleanup-kept`, `github-stale`, and [MWE] `review-mismatch`, §3.2, `ruleset-mismatch`, §6, and `pr-unjudged`, §3.1; flow 5's `unfittable` also takes a repo as its subject, F6-J35), `subject`. A PR closed unmerged raises no alert: the requeue is its handling (§7; J80) |

Task transitions (`task.state_changed` to `done`, `task.created` for fixer rows)
are flow 1's events, appended in the same transaction as the observation that
caused them.

The verdict is `judgment.recorded`
([flow 2 §10](flow-02-decisions.md#10-event-catalogue)), in the transaction of its
`result.applied`. The alert `subject-job-failed` is
[flow 11's](flow-11-generators-goals.md#11-event-catalogue).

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
   done is computed from recorded observations (confirmed, G9; flow 1 §2). A merge into
   another branch than the integration branch does not count (F6-J186), and neither does the merge of
   an earlier PR for a row at its relaunch cap (F6-J194). A
   `finished_by` close is the exception, and the core then closes the PR (F6-J14).
7. **A fix row `done` before the next integration-branch run is green** — refused
   (verified, `ci-fix` trap; flow 1 refusal 14).
8. **Re-arming a head after 2 identical queue removals; re-landing a head
   twice** — refused (verified, T-2870, T-2134; flow 1 refusal 16).
9. **A GitHub write by a worker, other than a push of its branch** — the factory gives it no
   way: in the App mode its token can only push (confirmed, walking-skeleton points). A
   worker that runs as the daemon's OS user can take another login
   ([§3.4](#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)).
10. **A rule reading GitHub live inside a decision** — no code path; only
    recorded observations are read (J47).
11. **Deleting a worktree with a live process, of a running or queued row, or
    of a `blocked` row** — refused (verified, T-1021, T-1161 keep rules; flow 1
    §6).
12. **Merge-queue depth as a launch throttle** — no code path (verified, flow 1
    refusal 5).
13. **Closing the PR of a row that is not terminal**, one that a live row links too, or one that the
    core neither had linked when the row ended nor created — no code path (F6-J14, F6-J140).
14. **The core posting a `review` status from a job that worked on the PR, or for a head
    that the job did not read** — no code path (F6-J15). Others can post one
    ([§3.2](#32-who-can-post-the-review-status-mwe)).
15. **Arming a PR on a `review` status that is not the core's own verdict on that head** —
    refused, P8 (F6-J16).
16. **A second verdict on one head, or a second active review of one PR**: no code path
    (F6-J25).
17. **Posting `review` on a queue commit of a head that the core did not arm or did not pass, or
    under a STOP scoped to `landing`**: no code path (F6-J29).
18. **A `review` status with a word of the reviewer, or with the state `pending` or `error`**:
    no code path (F6-J28).
19. **Arming a head without a verdict because no tier `complex` can review it**: no code path.
    The core still starts, with the alert `unfittable` (F6-J35).
20. **Keeping the directory of a judged head because its files changed**: no code path
    (F6-J31).
21. **Another review of a head whose failed reviews have six counted deaths**: no code path
    (F6-J34).

## 13. Judgments introduced by this flow

- **F6-J1** — the landing record and its states.
- **F6-J2** — PR title, body and the core's own token per call.
- **F6-J3** — every GitHub write as recorded intent → idempotent call →
  recorded read-back.
- **F6-J4** — repo setup (ruleset, `merge_group` triggers, automatic branch
  deletion) as a core action; required checks read from GitHub; the green
  rule.
- **F6-J5** — pre-check rules P2, P4, P6 and the refusal holding until the head
  changes. F6-J71 ends it earlier.
- **F6-J6** — spec-id deletion check against base, cited by any goal that is not
  `withdrawn`; refusal
  → P0 fixer row with the ids.
- **F6-J7** — a new head is pre-checked and re-armed.
- **F6-J8** — the single GitHub reader: one query per repo, 60 s / 5 min
  cadence (F6-J96 adds a case to the 60 s), 120 s → 15 min backoff, 20 % budget floor,
  conditional REST reads,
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
  per head, after the other required checks; its payload, the last verdict that it reads (as a
  file, F5-J44), its status on the head and on the queue commit, and the `statuses:write`
  permission. F6-J24 to F6-J35 settle the details.
- **F6-J16** — for a PR with a landing record, `green`, `red` and P8 read the core's own
  review verdict on that head, and so does flow 1's `red` rule. The check `review` stays unpinned in the MWE, with the risk of §3.2
  (accepted by the user 2026-12-22) and the alert `review-mismatch`.
- **F6-J17** — a tracked PR that one poll cannot read is recorded as
  `gh.pr_unreadable` and raises `pr-unreadable` for that PR alone; the rest of
  the poll is recorded as usual. The first reason stands until the PR reads
  again. An arm or a disarm of an unreadable PR waits and records nothing. A
  PR deleted for good keeps its alert, its task stays `running`, and `unstick`
  refuses it unless the PR was last seen red, conflicting, queue-failed or
  refused.
- **F6-J18** — a ruleset that requires no check makes no head `green`. A
  config that names no required check is refused, and so is a settings
  read-back that lacks a check the config asked for.
- **F6-J19** — an answer of the wrong shape is never read with a default: a PR
  that lacks a field the core acts on is unreadable, and a list or an `errors`
  value of another shape fails its call. A null check and a check of an
  unknown kind are left out.
- **F6-J20** — a failed disarm waits at most 30 s, where another effect waits
  up to 5 min; a disarm not tried yet goes before every other due effect, and
  after a failed disarm one other effect has its turn; the other effects take
  turns too; and every call to GitHub ends after 30 s.
- **F6-J21** — `core repo add` refuses a repo name that GitHub does not allow;
  the rule is not applied to a replayed log.
- **F6-J22** (2026-12-22, revised 2026-12-23): `changed_files` is complete, with every path
  that the PR touches and so the old path of a renamed file, or unknown. Unknown never makes the
  PR unreadable. A rule reads unknown as "the PR may change any file of its repo".
- **F6-J23** (2026-12-23): the changed files are read by calls of their own, until two polls had
  the whole list of a head, base branch and number of files. The second read rests on a guess
  about GitHub. A read that a poll did not end goes on in the next one. A list that fails is
  asked for ever less often, up to one poll in 32. The read before an arm or a disarm
  does not ask for them.

The next twelve are of 2026-12-23, for the `review` job. Each names the choice that was
rejected.

- **F6-J24** (hard to reverse: it is in the stored verdict): a verdict belongs to
  `{repo, pr, head_sha}` for ever. Rejected: the head with its merge base, because each merge
  to the integration branch would then review every open PR again. Rejected: a field on the
  landing record that a new head clears, because a late verdict would have no place and the
  last one would be lost.
- **F6-J25**: one active review per PR, not one per head. Rejected: one per head, which starts
  the new review without waiting for the old run to die. The last verdict could then change
  under a running review, and `job.created` would have to name it.
- **F6-J26**: the seven conditions of §3.1. Rejected: a review of every new head as soon as it
  is seen, which pays for heads that fail another check or that the lander refuses anyway.
- **F6-J27**: the core's verdict replaces every `review` check in the landing state, and a
  verdict or a new ruleset moves the state in its own pass. Rejected: waiting for the next
  observation, which adds up to 60 s and lets the state and the log disagree.
- **F6-J28** (the event fields are hard to reverse): the status has two states and the core's
  own words. Rejected: `pending` while a review runs, which blocks nothing more and costs two
  more events. Rejected: the reviewer's summary as the description.
- **F6-J29**: the status goes on the head, and on the queue commit of a head that the core
  passed and armed, with no landing STOP on. Rejected: any queue commit whose PR shows the
  reviewed head, because it is not known what a push does to a queued entry. Rejected: a git
  in the core to prove the content.
- **F6-J30**: a review is cancelled with the reason `cancelled`. This corrects §3.1, which said
  `superseded`. In the code that reason kills a stray run that the core no longer tracks, and
  it leaves no kill order on the attempt. Since 2026-12-25 an order with that reason counts for a live
  attempt too, and it cancels a drafter (F2-J83). A review keeps `cancelled`.
- **F6-J31** (`cleanup.requested` v2 and `cleanup.done` v2 are hard to reverse): the cleanup of
  a job without a task, with keep rules of its own. Rejected: new event names, which would
  copy the re-send and the alert of the old ones.
- **F6-J32**: the two cases of `review-mismatch`, and that the second never clears. Rejected:
  clearing it when the driver has looked, because no flow has a command to acknowledge an
  alert.
- **F6-J33**: notes stay in the record. Rejected: a follow-up row per note, because a review of
  every head would fill the queue with small work that nobody asked for.
- **F6-J34** (the count changed on 2026-12-23): one head gets no more review jobs once its failed
  ones have six counted deaths in all. Then `pr-unjudged` stands, and the driver uses `unstick` or
  `core task drop`. Rejected: to count the jobs that failed at the relaunch cap, because a job with
  two dead runs that then fails on its rejects is not one. A head got 18 such jobs and 36 paid
  runs in a simulated week. Rejected: a new job
  every 6 h, which pays three runs each time without end for a fault of the PR. Rejected: the
  same limit for the cap on rejects, because a long outage would then need the driver.
  Rejected: the driver closes the PR, because its row starts afresh (J80) and the worker makes
  the same diff. Rejected: the core closes it, because an outage would then throw away good
  work.
- **F6-J35**: a repo that requires `review` with no `complex` tier raises `unfittable`, and the
  core starts. One condition covers the configuration, a ruleset found at a restart and one
  that changes while the core runs. It is safe, because without a verdict nothing is armed.
  Rejected: a refusal to start. One repo's ruleset, which somebody can edit on GitHub, would
  then stop every repo at the next restart, also a restart after a crash. The core would also
  take no command while it is down. The price is that a wrong configuration shows as an alert
  and not as an exit. Rejected: the alert on the waiting job alone, which comes only after a
  worker has already run.

Two more of 2026-12-23, for the effects that fail (§6.1).

- **F6-J36** (2026-12-23): an effect on GitHub that fails for 15 min raises
  `effect-failing`. One that GitHub also refused 10 times in a row is given up until the
  core restarts, an operator asks, or the effect itself is another one (§6.1). A status
  alone does not say that a refusal is permanent, so count and time decide. The other
  choice was to give up at the first refusal; it would drop the work of every passing 404.
- **F6-J37** (2026-12-23): a disarm is never given up, and after 2 min of failures it raises
  `disarm-failing`, the most serious alert (§6.1).
- **F6-J38** (2026-12-23): the cleanup of a judged directory waits for a run or a process that
  is ending, and a kept directory is asked for again at each new start of its daemon. F6-J31
  says that the alert clears when a later cleanup succeeds, and names nothing that asks for
  one. Rejected: asking again on a timer, because a process that stays would put two events in
  the log each time without end. Rejected: a higher `protocol_minor` for the cleanup, because
  an old daemon already answers safely: it deletes nothing. Rejected: the same for a task's
  worktrees, which are kept for work that a restart does not save.

Three of 2026-12-23, for the calls of the `review` status and the close.

- **F6-J39**: the client refuses a status description that is over 140 characters or empty, has
  space at an end, or holds a control character or a token. Rejected: cutting or cleaning it,
  because the read before the next post would then never find the text that the core wants, and
  each try would post again. An empty text may read back as null, with the same end.
- **F6-J40**: the read of the `review` status finds it in any case and gives the context as it was
  posted, and it fails after 10 full pages without one. Only `review` itself is the core's own.
  Rejected: reading `Review` as `review`. The core would take another poster's status for its own
  and never post, while its rules see no `review`. Rejected: looking for `review` alone, which
  would miss the newer `Review` that covers it. Rejected: the combined status of a commit, which gives one status
  per context but no order that the documentation states. Rejected: "no status" after 10 pages,
  which would be a fact that GitHub never stated.
- **F6-J41**: closing a PR that is closed or merged is no failure, and the answer says which. A
  merge commit counts only when GitHub says `merged`, because an unmerged PR has a test merge in
  the same field. GitHub's documentation does not say how it answers the close of a merged PR. If
  it refuses, the next try of the effect reads the merge first.

Four of 2026-12-23, for the posted status.

- **F6-J42**: one rule gives the statuses that the core may post now. A status is requested once
  per commit and verdict, also when the head comes back, and carried out only while the rule gives it (§3.3). This
  narrows two sentences of §3.3: the core forgot a posted status with the head, and an intent
  left the outbox only when its commit was neither the head nor the queue commit. Rejected:
  requests that a new head clears, because a head that is pushed back and forth would post
  again each time, and GitHub takes 1,000. Rejected: a second check in the effect, because two
  copies of the rule can differ, and the looser one lets unreviewed code merge.
- **F6-J43**: a `block` on one of two open PRs with the same head holds back the `success` of the
  other, and a status that the opposite one of another PR covered is requested again when it is
  allowed again. Rejected: posting both, because the newest status wins, so the order of two
  reviews would decide whether blocked code can merge. Rejected: one request per commit and
  verdict without that exception. A PR with a `block` would come back to a head that shows
  `success`, and one with a `pass` would keep the `failure` of a PR that left. Each such request
  needs a push, a close or a reopening of one of the PRs, or a new verdict on it, so the 1,000
  statuses of a commit are far away.
- **F6-J44**: `unstick` takes a task when the status of its PR's head keeps failing, once the
  alert stands. This extends F6-J36. A commit that takes no more statuses has no other way out.
  Rejected: the same for a queue commit, because the queue ends that by itself.
- **F6-J45**: the read of the statuses has 30 s in all. The client reads up to ten pages of up to
  30 s each, and a disarm must not wait five minutes. Rejected: a limit of fewer pages, because
  the pages of other contexts are no fault of the PR.

Four more of 2026-12-23, for the cancel of a review (§3.1) and a PR that is linked again (§7).

- **F6-J50** (2026-12-23): another head makes a review obsolete only if GitHub first showed it
  after the job was created. The landing record keeps the event that first showed its head.
  The first observation of a PR counts as a first showing, also of the head that the link
  named, because a link is the worker's word and not GitHub's.
  Rejected: any other head, because a poll that is older than the push would then cancel the
  review of the newest head, and the next poll would show that the review was right. For a
  job that the core creates itself nothing changes, because its subject is the head on record.
- **F6-J51** (2026-12-23): an order to cancel is final. The job ends as `cancelled`, whatever
  ends its run, and raises no `subject-job-failed`. Rejected: taking the order back when the
  old head returns, because the `Kill` may already be with the host. The returned head gets a
  new job, since a cancelled job is not a failed one.
- **F6-J52** (2026-12-23): an attempt without a token ends without a kill order. Its `Assign`
  waits for the token, so a `Kill` would reach the host first. The host would ignore it, and
  the later `Assign` would start a run that nobody needs.
- **F6-J53** (2026-12-23): a PR has one landing record. A link of a PR that was closed and
  opened again replaces the old record, and the next observation fills the new one. Nothing
  of the old one is needed: GitHub's word brings back an auto-merge that is still on, and a
  `review` status is requested again. A disarm that was owed, and its alert, are gone until that
  observation. Rejected: a second record, because the rules then read
  the closed one, unlink the PR in the same pass and start another worker.

Five more of 2026-12-23, for the rule that creates the review (§3.1).

- **F6-J54** (2026-12-23): one function of the state says whether a head needs a review, or names
  the one reason why not. When several hold, the first of this order is the answer: no `review`
  required, ended, no row (P4), a verdict, six counted deaths, an active review, a
  live attempt, a waiting `unstick`, P1, P2, P6 or P7, the other checks or a landing state
  that is not `open`, and last a failed review younger than 6 h. Rejected: a mark on the
  landing record that a review was asked for, because the mark and the jobs could disagree, and
  each cancel would have to clear it. The landing state is asked for as it is, so what gets a review and what a pass
  makes `green` (F6-J27) cannot differ. P8 is not asked for: it refuses every head that has no
  verdict yet.
- **F6-J55** (2026-12-23): the reason of an `unstick` stays with the job that it started, until the
  row's next job. The `Assign` is written after the attempt exists, and an attempt that dies
  starts another one of the same job. Before, the reason was gone once the attempt existed, and
  no worker ever saw it. Rejected: the reason in `attempt.created`, which stores it twice.
- **F6-J56** (2026-12-23): the next review of a PR waits until the job of its cancelled one has
  ended, also when the host does not answer the `Kill`, because one PR has one active review
  (F6-J25). For a running review that takes KILL_DEADLINE at most on an online host, and
  `core status` says what the PR waits for ([flow 5 §7.7](flow-05-jobs-and-runtimes.md#77-a-kill-that-no-host-answers)).
  The next one then starts although the old run may still live. That run pushes nothing, and
  its result is not applied. Rejected: to wait for the word of the host, because a host that
  never gives it would leave each later head without a review.
- **F6-J57** (2026-12-23): the reason of an `unstick` has at most 256 KB (256,000 bytes), and a
  longer one is refused with both numbers. The worker's prompt holds all of it. The title and
  the text of a task have the same limit (F5-J65). The number is that of an ingested document
  ([flow 11 §5.1](flow-11-generators-goals.md#51-submitting)), the only limit of a flow on a text
  that an operator hands to a command. Rejected: the 2,000 characters of F5-J50, because that is
  one field of one finding, and a reason can quote every finding of a `block`.
- **F6-J58** (2026-12-23): the alerts on a job without a task, `subject-job-failed` and
  `infra-requeues`, end once a later job has the same subject, whether the job failed or was
  cancelled. An alert on a host ends by the rules below. This narrows J109, which keeps them all
  for good. The next job says by itself how it goes, and a head that
  every host rejects raised 108 alerts in a simulated week. The last failed job of a head keeps
  `subject-job-failed`, also when the PR gets a new head, because that head is another subject. It ends
  with the row of the PR (F6-J144).
  An alert on a host ends when that host shows that it is over, for a job with a task too:
  - `start-deadline`, and `host-rejected` with `runtime-unavailable`, when the host starts a later
    attempt on the same runtime, of whichever job. Another runtime proves nothing, because one can
    hang while another works;
  - `host-rejected` with another reason of the host (`capacity`, `disk-full`) when it starts any
    later attempt;
  - `host-rejected` with a reason that the job can cause (`worktree-failed`, `other`, F5-J42) when
    the host starts an attempt of the same task or subject, or when nobody needs that any more: the
    task has ended, or the pull request has another head, is closed or has merged. The start of
    another job proves nothing about it;
  - both when the host rejects or misses an attempt of a later job of the same subject. That raises
    the alert of the later job in the same pass, so a bad host is named all the time.

  An attempt that waited for its token shows nothing about the host (F5-J63). When the later job
  runs on another host, an alert that is about the host stays. Rejected: to end it when the later
  job is created, because nothing then names the bad host. Rejected: to end it at the accept,
  because a host that accepts and never starts is what `start-deadline` is about.

Four more of 2026-12-23, for landing on the core's own verdict (§1, §3.2).

- **F6-J60** (2026-12-23): on a repo whose ruleset requires exactly `review`, a check or status
  that GitHub shows as `Review` or `REVIEW` is one named `review`. It moves no landing state, and
  it raises `review-mismatch` when it contradicts the verdict. GitHub ignores the case of a
  context, so a newer `Review: failure` covers the core's `success` (inferred). Rejected: an
  exact comparison, because GitHub would then hold the PR back and nothing would say why. The
  price is an alert when a workflow has a job of that name that fails. The required name stays
  exact, as in §3.3: a ruleset that asks for `Review` and not for `review` asks for somebody's
  workflow. Rejected: the same rule there, because the core would then land nothing on a repo
  that never asked for its review.
- **F6-J61** (2026-12-23, the reason `unreviewed` is a stored word): an arm of the core on a head
  that needs a verdict and has none is taken back, also when the queue holds the head by now.
  This happens when a ruleset starts to require `review` (§6), and once for each PR that a core
  of before this rule armed on GitHub's status. Rejected: leaving it on, because GitHub would then
  wait for a status that anybody can forge, and merge on the core's arm. An entry in the queue
  that the core did not make stays. F6-J184 narrows that.
- **F6-J62** (2026-12-23): `observed_at` is the time at which the core asked GitHub, and an
  observation contradicts the core's status only if the core asked after the read-back. An
  answer from before is asked for again, and the next one is recorded even if it is the same.
  Otherwise the poller would take a second `failure` of somebody else for no news (F6-J9).
  Rejected: any observation recorded after the read-back, because a poll that began before the
  post would raise the alert. A clock that is set back delays the alert until it has caught up.
  Until then every poll that shows the contradiction records an observation.
  How soon GitHub shows a new status is not known. If a poll still gets the old one, the alert
  stands until the next poll.
- **F6-J63** (2026-12-23): only an open PR can contradict its status. This narrows F6-J32, which
  named no end for a PR that merges: nothing polls it afterwards, so its alert would stand for
  good, although the core passed the head. A merge without a pass is the second case, and that
  alert does stand for good. The core reads it from the log, so it also names a PR that merged
  under an earlier core, if the recorded ruleset required `review` by then. Rejected: a command to
  acknowledge it, which belongs to every alert that does not clear and to a change of its own.

Four more of 2026-12-23, for a ruleset that changes after the enrolment (§6, issue 80).

- **F6-J64** (2026-12-23, the event is hard to reverse): what a poll reads of the rules in force
  is recorded as `gh.rules_observed {repo, required_checks}` when it differs from the last
  read as a set, before the other news of that poll. The first read that shows `review` is the
  only news of its poll, because the core takes an arm back on it, and an observation of the
  same poll would then show that auto-merge as one that the core did not turn on (`not-armed`).
  No other change takes an arm back. Rejected: every change alone, because rules that change at
  each poll would hold back the news of the pull requests for good. Rejected: the observations
  before it, because the core would arm a head by the rules of the last poll. It costs no call,
  because each poll reads the rules already. Rejected: a second `repo.settings_applied`, which says
  that the core applied
  the settings and carries fields that no poll reads. Rejected: the required flag of the
  observed checks alone, because a required check that has not reported is in no observation,
  and the core would arm the head before somebody posts it. Rejected: the merge queue of the
  ruleset in the same event, because no rule reads it yet.
- **F6-J65** (2026-12-23): a poll is believed when it adds a required check, and when it drops
  one that is not `review`. It is not believed that `review` is gone or that nothing is
  required. The core keeps those checks, and `ruleset-mismatch` names them until a poll shows
  them again. The reason is what a wrong read costs. Without `ci` the core arms early, and
  GitHub still holds the merge. Without `review` the core arms on what GitHub shows, and
  anybody who may post a status decides. So no read of GitHub makes the core sure enough: a
  ruleset that lost `review` and a read that lost a rule look the same. Rejected: believing
  it after several equal reads, because a read that is cut off is cut off each time. Rejected:
  never dropping any check, because a check that the user renames would then hold every head
  of the repo for good. Rejected: an empty list as "no check is required", which F6-J18 turns
  into "no head is green": a repo would stop landing on one bad answer. Open: a way for the
  user to say that `review` is gone for good. Until there is one the core reviews on.
- **F6-J66** (2026-12-23): the rules are read whole or not at all. The reader asks for pages
  of 100 and reads on after a full one. Before, it read the first page alone, which holds 30
  rules by GitHub's documentation (not tested), and a check in a later rule was not required
  for the core. A failed read fails the poll, as before.
  Rejected: an added call that counts the rules, because a full page already says that more
  may follow.
- **F6-J67** (2026-12-23): at the enrolment the config is the least that the core accepts. It
  adds the checks of the config to the ruleset and reads the rules back. If they then lack
  one of those checks, the settings are not recorded and the effect is tried again, with the
  alert of a failing effect (F6-J18, §6.1). If they hold more, the rules in force are
  recorded. After the enrolment the rules in force win for every check but `review`
  (F6-J65), and the core never writes the ruleset again. Changing it is the user's. The core
  tells nobody that a check of the config other than `review` left the ruleset: the log
  holds the `gh.rules_observed`. Rejected: an alert for it, because the config is not in the
  log, and no rule reads what is not recorded.

One of 2026-12-23, for an arm whose facts are gone (§5, issue 82).

- **F6-J70** (2026-12-23): an arm is the core's only while the lander would ask for it. A
  `lander.arm_requested` stands while no landing STOP is on, no live attempt holds the PR, and
  P1 to P8 pass. The fold asks this after every event. So the request ends with the event that
  ends one of these facts: the task leaves `running`, the PR is unlinked, it becomes a draft, its
  base changes, or a STOP starts. New rules in the ruleset end it by P8 alone: when `review` is
  one of them and the head has no verdict. When a head lacks another new check, its request
  waits, and is carried out once the head is green (F6-J42, F6-J64).
  One function answers for the lander and for the fold. The review of a head asks for the
  same rules but P8 (F6-J26).
  The lander pre-checks the head again, and its refusal names the rule. Before, a request outlived
  the close of its PR. When somebody opened the PR again, the effect runner armed it for a task
  that no longer had it, with no pre-check.
  The read-back of a request that was taken back is no arm of the core. It shows auto-merge on
  with no request behind it, and the core turns that off as `not-armed`. The same holds when a
  row links the PR again before the old read-back comes: the fresh record has no request, so its
  head is pre-checked before any arm. An arm that was read back ends when no `running` task
  links the PR, and is turned off as `not-armed` too. That also takes the head out of the queue:
  the queue turns auto-merge off, so the core goes by the `lander.armed` of that head. An
  entry that the core did not make stays. A close also ends what the record holds
  of the merge queue, so a PR that somebody opens again is not `queue-failed`.
  Rejected: a check in the effect runner before the call, because the runner would then decide,
  on a state that the log does not show. Rejected: clearing the request only at the close,
  because a draft, a new base and a row that ends leave the same request. Rejected: a new
  reason for the arm that outlived its row, because `not-armed` says what holds then: no arm of
  the core stands behind that auto-merge.
  Not covered: an arm that was read back stands in the core when its PR becomes a draft or gets
  another base. For a draft, GitHub turned auto-merge off by itself (observed once, in the live run
  of 2026-12-23), so the core then refuses the head (P6). A new base after the arm is open.
  Not covered then, and closed by F6-J102: a read-back that is lost. The core stops after its call
  to GitHub and before `lander.armed`, the request is taken back, for example by a landing STOP,
  and GitHub queues the head before the next poll. The log then shows an entry in the queue and no
  arm behind it, like one that a person made. If only auto-merge is on, the core turns it off as
  `not-armed`.

One of 2026-12-23, for a refusal whose facts are gone (§4, a part of issue 77).

- **F6-J71** (2026-12-23): a refusal of the pre-check stands while the pre-check would give it
  again, with the same rule and the same binding fact. The fold asks this after every event, as
  it does for a request (F6-J70). This narrows F6-J5, by which a refusal held until the head
  changed. Then a green head stayed `refused` for ever, with no alert, and `unstick` refused its
  row. That happened to a head that the current attempt attested later (P1), a draft that was
  made ready (P6), a PR that got its base back (P2), and a head that turned green while its row
  waited for a relaunch (P4).
  A refusal is about P1 to P7, and those do not read the ruleset. So a poll that reads new
  rules ends none. P8 gives none either, because a head without a verdict is not `green`.
  A new attempt ends a P1, because it has attested nothing yet. The lander waits for its end,
  and then the head is armed or refused with a new fact. A landing STOP does not hold the end of
  a refusal. It holds the next pre-check. An earlier core's refusal ends in the same way, so a
  head that is stuck when the core is updated is armed at the start, if nothing else is wrong.
  What stays refused raises `pr-refused`: `P6 refuses <sha>: the PR is a draft`. It stands only
  while no attempt of the row is live and the row links the PR. For a row that is not `running`,
  F6-J103 says which one raises it. A `queued` row launches again, and the new attempt decides on the
  head. A PR that no row links is not the core's to land. Between a run's result and the next
  poll the record can hold the head from before that run. The alert then comes and goes, as
  `pr-red` does. In the live trial `pr-refused` stood for 9 s and `pr-red` for 4 min. That poll
  now comes at once (F6-J96), so `pr-red` normally stands for as long as one read takes.
  `pr-refused` waits for that read (F6-J101).
  The price is one record for each change of a fact, and none for a poll that shows the same one.
  Rejected: ending only P1, because the other rules leave the same silent state. Rejected: a new
  pre-check at every poll, because the log would get one refusal per poll. Rejected: the
  alert `pr-red`, because no check failed.
  Two cases were open here, and F6-J100 and F6-J103 close them: a head that is refused before it
  has a verdict, and a refusal on a row that rests.

Two more of 2026-12-23, for a head that GitHub queues while the core takes its arm back (§5,
issue 89).

- **F6-J80** (2026-12-23): a disarm turns auto-merge off, reads the PR again, and then takes the
  head out of the queue. Before, it acted on one read. GitHub could queue the head after that
  read, or again after the dequeue, and the entry stayed while the core recorded
  `lander.disarmed`. Rejected: no read before auto-merge goes off, which saves one request. It
  would write to a PR that the core cannot read (F6-J17), and a try with nothing left to do would
  be a refused call. Rejected: ending the disarm when GitHub accepted the call and the second read
  still shows auto-merge on, because that read is older than the call. The price is a failed try
  when GitHub answers late. A merge ends the disarm also while auto-merge still shows on.
  Rejected: waiting for it to show off, because after a merge past the queue it may never do so,
  and `disarm-failing` would then stand for good. The arm keeps its order, a read and then the
  call. If GitHub queues or merges the head between the two, the next read shows it. If auto-merge
  goes off after the read, the next poll shows that, and the head is armed again. Neither merges a
  head that the core wants out.
- **F6-J81** (2026-12-23): replaced by F6-J102. The core did not take out an entry that GitHub
  shows only after the disarm, because the landing record did not say that the core disarmed this
  head. Rejected, and still so: a wait before the second read, because nobody knows how long it
  must be, and every other effect would wait too.

Six more of 2026-12-23, for an armed head that GitHub does not queue (§5, issue 96).

- **F6-J90**: a head that the core armed, that GitHub could merge now, and that is in no queue is
  armed again: off and on, with the recorded events that both already have. `mergeStateStatus`
  stands for "GitHub could merge now". Rejected: the checks of the head as the core sees them,
  because a rule such as code scanning is not among the required names, and then the core would arm
  again while GitHub waits. Rejected: `CLEAN` alone, because a check that fails and is not required
  gives `UNSTABLE` for good, and GitHub merges such a head. Rejected: a second call to turn
  auto-merge on without turning it off. Only off and on is known to work.
- **F6-J91**: the wait is 2 min, and only an answer from after it counts. An entry took at most
  31 s after the last check here, so 2 min is about four times that and spans two polls. A wrong
  arm is cheap: an entry that shows at the last moment is taken out and made again. Rejected: 1 min,
  because one late poll would then be enough for a false one. Rejected: the slow poll of 5 min,
  because the task idles.
- **F6-J92**: three arms in vain raise `pr-not-queued`, 6 to 9 min after GitHub could first merge
  the head. The core goes on every 30 min and does not stop, because a cause such as an outage of
  GitHub ends by itself, and then no person has to come back. That costs 14 requests an hour. A
  person can put the PR in the queue on GitHub, or get a new head with `unstick`. The count is per
  head. Rejected: a new count each time GitHub could not merge the head. An answer that changes every
  two minutes then gave 24 rounds in an hour and no alert. Rejected: an alert that stands while the
  core arms nothing, because who follows it queues the old head beside the worker of `unstick`.
- **F6-J93**: the order of F6-J80 also covers this disarm: an entry that comes in between is taken
  out, and the arm that follows makes a new one. A merge in between is seen by the read-back or by
  the next poll. The head was judged before its arm, so none merges unjudged. Two more things keep
  the head from getting stuck. An arm that was requested is still owed when a poll already shows
  the entry, so that the read-back is recorded and the queue commit gets its `review` (§3.3).
  And an answer that the core asked for before the last disarm does not say that the queue held the
  head. If the next poll shows the same entry, it is recorded for that reason alone, or the core would
  miss that the queue then fails the head. A landing STOP that starts between off and on leaves no
  request, so an entry that GitHub shows only then is taken out (F6-J102). An answer that the core
  asked for after the disarm can also be old at GitHub, while the new request stands. F6-J111 covers
  it.
- **F6-J94**: an armed head that GitHub says it could not merge, with every required check green,
  raises the same alert after 15 min. It is one alert, because the question for the person is one:
  why is this head not in the queue? The two texts differ. Rejected: arming it again, which frees
  nothing. Rejected: a disarm, because GitHub queues the head itself when the cause ends. On this
  repository a scan kept a head with green required checks out of the queue for up to 158 s, so
  15 min is more than five times the longest one. A check that runs longer is named in the text.
  Rejected: a longer wait while one runs, because a check that never ends then hides the head.
- **F6-J95**: `unstick` takes the row while that alert stands, as F6-J71 does for `pr-refused`.
  GitHub refused to run the scan of the trial's head again, and a new head freed the PR. In the
  trial that took a detour: the PR was made a draft, so that the core refused it and `unstick` took
  the row. An `unstick` that waits for a host is cancelled when GitHub queues the head first.

One more of 2026-12-23, for a repaired head that the core read late (§6, issue 97).

- **F6-J96**: a PR is read fast while the current attempt of its task attested another head than
  the one last observed. In the live trial a worker repaired a red PR, and the core read it
  4 min 18 s after the result. The first read comes at once if the repo was read slowly. It is
  one request more for each result, and none for a PR at rest.
  The bound is 10 min from the last runtime event of the run. A push normally shows on GitHub in
  seconds, so a head that is not there after 10 min is taken for lost or pushed over, and that needs
  a hand. Such a head costs about ten polls instead of two. When 10 min or more pass between
  the last event and the result, because the machine of the core slept or its clock jumped, the
  head gets no fast read and waits up to 5 min, as before. A bound from the time of the result would
  close that and needs a new field in the state, which this rare case is not worth. The state holds that time already, and it is
  on the core's clock. Rejected: the time at which the daemon read the head. It is on the clock
  of the host, and it is old when a host comes back with a spooled result.
  The alerts keep their rules. `pr-red` can still be raised at the result and
  end with the read. `pr-refused` waits for it (F6-J101). `pr-red` stands longer when GitHub shows the head late, when the read fails, or
  when another PR of the repo already had it on the 60 s cadence.
  Left out: the same after `task.unstuck`. At that moment there is no new head to see. The new
  attempt holds the PR, no rule acts on it before the result, and the result now brings the read.
  An `unstick` that waits for a host is cancelled up to 5 min late when somebody repairs the PR by
  hand, as before.

Four more of 2026-12-23, for a pull request that waits in silence (§4, issue 77) and for an entry
that outlives its arm (§5, issue 92).

- **F6-J100**: the lander pre-checks a head that lacks only the core's verdict. So one record, the
  refusal, brings the state, the alert, `unstick` and the end with its facts that a green head
  already has. The condition is the one under which the head would get its review. Rejected: an
  alert of its own that reads why the head gets no review, because `unstick`, `core status` and
  the end of the alert would each need the same case again. Rejected: a pre-check of every open
  head, also while its checks run. It would name a wrong head some minutes sooner, and it would
  refuse most heads that somebody pushes while CI still runs, for a fact that often ends by
  itself. The price: such a head is `refused` and not `open`, so it is read every 5 min and not
  every 60 s (§6), and a draft made ready gets its review up to 5 min later. Open: a head that
  cannot land and whose required check never reports stays `open` with no alert, on every repo. An
  example is a draft for which a workflow does not start.
- **F6-J101**: the lander judges no head from before a run that attested another one, until the
  first changed answer from after that run. Without it F6-J100 would raise `pr-refused` after each
  repair of a reviewed PR, for as long as the read takes. The bound is the 10 min of F6-J96.
  Rejected: a delay of the alert, because the refusal would then be on record and wrong. An answer
  from after the run that changed and shows another head ends the wait: somebody pushed over the head, or
  changed the PR while GitHub lags. In the second case the alert ends with the poll that shows the
  head. An answer that did not change is normally no news and not recorded, so the wait then lasts
  the 10 min.
- **F6-J102**: the record holds when the last arm ended, and an entry is that arm's until an
  answer from 2 min later shows none. One time covers a disarm, a request that was taken back, and
  a STOP between off and on. The 2 min are those of F6-J91: an entry took at most 31 s here.
  Rejected: a window of 2 min alone, because a gap in the polls would end it unseen. Rejected: the
  time and the maker that GitHub shows for an entry. That needs two more stored fields and
  compares the clocks of GitHub and the core, and the core's login can be a person's own.
  Rejected: forgetting the time at a new head, because an entry can come from an arm that ended
  with the push. The price is one or two more records for each arm that ends, and an entry of a
  person that is taken out each time it falls in that time.
- **F6-J103**: a refusal on a row that rests raises `pr-refused` too, and its text says what a
  person can do (§4). `unstick` takes a row that is `blocked` as `not-reproducible` while its PR is
  stuck. Before, only the failure of the named check brought it back, and a green head has none.
  The new run can finish without a push, and then its attestation lets the head land (F5-J60).
  Rejected: letting such a row land by itself, because its worker said that the work is not done.
  For a row that ended no command can act: its PR is closed or merged on GitHub. Since F6-J140 the
  core closes the PR as the row ends, so this is left for one that somebody opened again. A row that is
  `blocked` for a redesign waits for its decision and
  raises none.

Four of 2026-12-24, for the heads that are armed when a landing STOP starts (§5). In a model of the
poller and the rules, 260 of 2,568 merges by the core came during a STOP, all of heads armed before
it.

- **F6-J110**: a landing STOP takes out every head with an arm of the core, whatever its landing
  state, for as long as such an arm is there. So one rule covers the start of the STOP, a restart and
  a core that is updated during one. Rejected: only heads that are `armed` or `queued`, because a red
  one with auto-merge on merges once its check passes again. Rejected: to take out every entry in
  the queue. The STOP holds what the core does, and a person who queues a head has decided on it.
  Rejected: to drop a disarm when the STOP ends before its read-back. Nobody knows then whether
  auto-merge is on, or whether the queue holds the head. The price is one round of off and on, 7 to 9
  requests, for each armed head of a STOP that ends at once.
  Open: an entry that shows only after the disarm can still merge during the STOP with no alert, in
  the cases that F6-J113 names. Open: on a repo without a merge queue, GitHub may refuse the arm
  after the STOP for a head that it could merge now, as it may refuse any first arm there.
- **F6-J111**: an entry counts for `queue-failed` only in an answer from at least 2 min after the last
  arm ended. This narrows F6-J93, by which every answer from after the disarm counted. A STOP of some
  seconds takes the head out and arms it again at once, and a late answer of GitHub then gave a head
  that the queue never failed the alert `pr-queue-failed`. The 2 min are those of F6-J102. The price:
  a queue that fails the head within those 2 min is not seen to do so. The head is armed once more,
  and the next failure counts. If GitHub also passes over arms in between, each disarm for that
  starts the 2 min again. So such an entry does not start the count of F6-J92 again, and
  `pr-not-queued` comes after three arms that GitHub passed over. Rejected: the commit of the entry
  as the sign of an old one, because GitHub names none for a new entry. F6-J185 replaces this for
  removals: one that GitHub names in those 2 min counts, unless the core made it.
- **F6-J112**: the text of `disarm-failing` names both steps, auto-merge off and the head out of the
  merge queue, and says that GitHub can merge the head until then. With auto-merge off, the head
  still merges from the queue. Before, the text named only the first step and the error, and not what
  is at stake. Rejected: to name the STOP in it, because the alert would end and come again when the
  STOP ends.
- **F6-J130** (2026-12-24, issue 88): the daemon gives no answer to a task's cleanup while a run of
  the task lives on the host. Before, it answered at once that it kept the worktree for a running
  attempt. Nothing asks a second time for a task (F6-J38), so the worktree and the alert
  `cleanup-kept` stayed for good. A task's cleanup is requested only when the row has ended, so
  the core has given up every run of it that still lives. The kill of such a run comes with the
  answer to the host's `Register`, or for a late `Started` behind it. The daemon and not the core
  waits, because the daemon also has to wait for the last process, and it knows when both are
  over. The rules and the state of the core stay as they are. Rejected: the 40 s of F6-J38, after
  which nothing would ask again. Rejected: the core holds the request back until the `Death`, as
  F5-J61 does. The process that was just killed could then still keep the worktree. Open: a run
  that no signal ends, because it is stuck in the kernel, leaves the request owed with no alert.
  Open: the core requests nothing from a host that it lost before the `Started` of the task's only
  attempt there arrived, so that worktree stays.
- **F6-J131** (2026-12-24, issues 79 and 116): how the core reads what a run left on the branch of
  its task (F5-J83). It is one GraphQL query: the head of the branch, the number of commits that the
  integration branch lacks, and the merged PRs of the branch. A head holds no work when that number
  is 0, or when a PR into the integration branch merged with exactly that head. The second case is
  a squash, which leaves the commits of the branch off the integration branch for good. A PR that
  merged into another branch does not count, and neither does one that merged at an earlier head.
  GitHub also lists the PRs that brought the branch into a fork, and anybody can merge one there. So
  a PR counts only when the id of its repository is the id of the repository that was asked (seen on a
  public repository: one merged PR, in a fork, with 2 commits that the base lacks).
  Checked on public repositories on 2026-12-24: GitHub answers a branch that is not there with
  `ref: null` and no error, and a repository or a base that it does not show with `NOT_FOUND`. So
  "no branch" and "no access" are two answers. Rejected: the REST read of the branch, because its
  404 means either one. Rejected: a poll of every branch. The question is rare, and only the result
  that waits needs the answer. The read is an effect like the others (§6.1), so it is tried again,
  survives a restart, raises `effect-failing` and can be given up. The query reads the newest merged
  PRs of the branch only, up to the page size of the query.
- **F6-J140** (2026-12-24): which PRs the core closes, and when. The request stands in the batch that
  ends the row and in no other. It names each PR in the row's `prs` that is open. A PR that another
  row links too, one that has not ended, is left out, so nobody's live work is thrown away. No rule
  makes two rows link one PR today. On a PR of an ended row the core writes the close, its own verdict as
  the status `review`, and, as the exception for a PR that somebody opened again, the end of auto-merge
  (F6-J70). A row can end before the core opened its PR, because another run
  ended it first. The core then owes that PR no more, also after a restart or a retry. Only a call
  that was under way can still create one, and `pr.opened` says so: that PR is linked and its close is
  requested in one batch. When the call found a PR (`pr.updated`), a person can have opened it, so it
  is neither linked nor closed. It can also be the core's own, from a create whose answer was lost, so
  `core status` goes on to say that a pull request may be open. Rejected: to look for the PR after the
  end, which closed the PR that a person opened by hand from the branch. Known gap: the answer to the create is lost, or the core dies
  before it records that answer, and the row ends before the next try. That PR stays open. `core
  status` says on the row that a pull request from its branch may be open, also when GitHub had refused
  the create. Known gap: a call that was under way when the row ended finds the PR of a person, and
  overwrites its title and body once. Known gap: `core status` goes on to say that a pull request may
  be open, also after the one that the call found is merged or closed, because the core does not follow it.
  Rejected: a rule that closes every open PR of every ended row. It would close a PR that a person
  opened again. It would also close, at the first start of this version, the PRs of rows that ended
  long ago, which a person may have taken over. Those stay open, and `pr-refused` names a green one.
- **F6-J141** (2026-12-24): a PR that somebody opens again after its row ended stays open, and the
  core arms nothing on it and turns off auto-merge (F6-J70). `pr-refused` says so, and `pr-still-open` says when
  the row worked for a replaced option, and which tasks wait for its close (F2-J177). It has no row, and whoever opened it
  wants it. A poll that asked before the close and answers after it does not count as such: an
  answer that is older than the close opens nothing. Nor does the core close it a second time when the
  answer to its own close was lost: the read before the close also gives the time at which the PR was
  last opened again, and one after the request ends the close. The core reads this first, so the PR keeps
  the place in the merge queue that a person gave it. That time is GitHub's, and the time of
  the request is the core's. With a core clock that is ahead, a PR opened again within that
  difference is closed once more. With one that is behind, a PR opened again just before the row ended
  stays open. `core task drop` still refuses a row that has not
  ended and whose lost PR is open again (F4-J45), because that PR is not in its `prs`.
  Known gap: after a lost answer to a close, a PR that somebody opens again and queues can merge
  before the next poll, and the record then stays `closed`.
- **F6-J142** (2026-12-24): the close as an effect. Unless the PR was opened again since the request
  (F6-J141), it takes the steps of a disarm first, whoever
  armed the head, because a close that left the queue entry could still merge. Then it reads the
  PR, and it writes only when the PR is open. So a restart in any step, a lost answer and a second
  request do no harm. It is given up as the other effects are (§6.1). When GitHub refuses
  the write and somebody closes the PR by hand, the core owes the effect again, and the read alone
  ends it. The disarm of an arm of the core stays an effect of its own, because that one is never
  given up (F6-J37). Rejected: one effect for both, which would give up the disarm with the close.
- **F6-J143** (2026-12-24): a PR that merged before the core could close it. The row stays as it
  ended, because a drop is final and a `finished_by` row has a successor. `pr.closed` records the
  merge commit, and the record of the PR says `merged`. `core status` says it on the row's line. On
  a repo that requires `review`, a merged head without a passing verdict of the core raises
  `review-mismatch`, as any such merge does. A row that waits for a dropped one to be `done` raises
  `dep-dropped`, as after any drop. Rejected: the row turns `done`, because somebody ended it.
  Rejected: an alert, because nothing would end it. Open: only `core status` tells of such a merge.
- **F6-J144** (2026-12-24): while a close is owed, the alert `pr-refused` of that PR ends, because nobody
  has to act on it. `pr-red`, `pr-conflict` and `pr-queue-failed` end with the row and do not come back
  when somebody opens the PR again, because no command takes the row. `subject-job-failed` on a review of
  the PR ends with the row too, which adds to F6-J58. When the close
  fails, `effect-failing` speaks. No STOP holds a close: a STOP scoped to `landing` holds what merges.
- **F6-J145** (2026-12-24): what `core task drop` still refuses about PRs. A `running` row is taken only
  when a review of the current head of one of its open PRs failed for good and none has given a verdict on it
  (F6-J34). The next review can wait or run by then, also when the tick of the drop created it, and
  the drop cancels it. Rejected: to refuse the drop then, because that review can fail as well. Another
  `running` row with an open PR can still land by itself. A row whose PR the core still opens is refused until
  `core status` shows it (F4-J44). Rejected: to take it, and to close the PR as soon as it is there
  (F6-J140). The person would drop work whose PR the answer cannot name.
- **F6-J146** (2026-12-24, adds to F6-J3): before the core creates a PR it takes over an open one from the
  branch only when the id of the head repository is that of the base repository, and its base is the
  integration branch. GitHub lists by the owner and the name of the branch, so a fork of the same owner
  with the same branch name matched too. A poll skips the PRs of forks for the same reason. A PR that the
  row links already is taken over whatever its base, and P2 then refuses it. Rejected: a second PR into
  the integration branch, because the row would have two and launch once more. With another open PR of the
  branch into another base, the core creates one of its own.
- **F6-J150** (2026-12-24): a kill point in the life of a job names the kind of the job, as `worker:` or
  `review:`. The points of a PR name none. The daemon has nine points of its own. Five are for a review
  only, because each of them is about a judged head or has a test for a worker already. Four are for a
  worker or a drafter that the daemon places (2026-12-26): its worktree is there and its record does not
  say so yet, or no process is there yet. Like those of the
  core they are compiled in and do nothing until `FC_KILL_AT` names one. Rejected: a point that counts its hits, as
  `turn-after-commit:2`, because the number changes with the script of the worker.
- **F6-J151** (2026-12-24): the daemon places no attempt while an earlier attempt of the same job still
  runs on it. At a `Register` the core gives up the run that the daemon reports and sends the next
  attempt at once ([flow 5 §3.5](flow-05-jobs-and-runtimes.md#35-re-attach-protocol-vs-kill-and-relaunch-mwe-policy)).
  The old run has the grace of its kill, up to 30 s, so the two ran side by side when a runtime was
  slow to end on its SIGTERM. The fault suite found it. The wait ends after 40 s at most, as that of a cleanup
  does, and the log of the daemon says so. A judged head is then placed beside the old run, and a
  worktree on its branch is refused (F5-J110). A `Kill` of the waiting attempt ends the wait at once, and
  a directive that comes meanwhile goes to its run. Rejected: that the core waits for the `Death`, because a
  daemon that lost its state never sends one.
- **F6-J160** (2026-12-24, narrows J57 and F6-J13 for `fix_of` rows): the owner and its fix rows push to
  one branch, so a live attempt of any of them holds the PR. The rule goes by the owner and not by
  the number of the PR. After a close the owner opens the next PR from the same branch, and an old
  fix row could still push to it. P1 takes the head of the last `pr.head_attested`, and a head that the
  owner attests after it takes its place. Rejected: the head of the younger job, because the number of a job
  says when it was created and not who pushed last. Rejected: P1 takes any head that some attempt
  attested, because an older head can come back with a force-push. A fix row that starts also takes a head
  out of the queue that the core armed. F6-J187 does the same for an attempt of the owner.
- **F6-J161** (2026-12-24): one row at a time writes the branch, in the order of §7. The run that
  lives goes first, so no run is ever stopped for a row that waits. The owner comes before a waiting
  fix row, because a person asked for that run or it began before the round. Rejected: the later fix row waits
  in the queue until the earlier one is over. It needs a reason to wait of its own, and it would then
  start from a head that nobody asked it to fix. Rejected: the earlier fix row stays open beside the later
  one, because then nothing says which of them the merge ends.
- **F6-J162** (2026-12-24, narrows J80): when a person closes a PR under repair, its owner is unlinked
  and requeued after the fix row's attempt has ended. The new job of the owner writes the same branch.
  Rejected: to requeue it at once, because two runs would then push to one branch. The order to stop
  is final, as for a review (F6-J51): the fix row is dropped also when somebody opens the PR again
  before the run has ended, and also when something else ends that run or its host rejects it. A kill
  that no host answers ends the wait at its deadline (F5-J55), as for any row, and the run can still
  push. The owner's next run then speaks for the branch, and until it does nothing is armed (F6-J167).
  Rejected: to wait for the host, because that can last until a person restarts its daemon.
- **F6-J163** (2026-12-24, with F4-J14): a fix row holds no file and no place in an area. Its owner
  holds the files of the PR, and the fix row rests until the integration branch is green, which can
  take long. Rejected: to hold them only while it runs, because a row that wants those files waits
  for the owner anyway.
- **F6-J164** (2026-12-24, widens F6-J145): `core task drop` takes a fix row that is `running` with no
  live attempt. It is the way out of a wait for a run that never comes. It closes no PR, and the
  head that the row attested can still land. Rejected: to refuse it like any `running` row, because
  no command would end it.
- **F6-J165** (2026-12-24, replaces the "first run containing the merge commit" of F6-J10): after the
  merge, one new completed run is enough, when no workflow with a new run fails. The core does not
  know which commits a run contains. A workflow whose newest run is still the one on record at the
  merge says nothing about the fix, green or red. Rejected: a new run of every workflow, because one that
  runs at night or only for some paths would hold the row for long. Rejected: the newest run of every
  workflow must pass, because one that was red before the merge would hold the row for as long as it
  stays red. Rejected: the first new run alone, because the branch is not green while another workflow is
  red since the merge. The price: with two workflows the row can close before the slower one fails.
  `integration-red` then says so. Open: on a repo without any run on the integration branch the row
  stays `running` until somebody drops it (F6-J164). `core status` says what it waits for (F6-J173). The
  dispatch of such a run is not built.
- **F6-J166** (2026-12-24, adds to F4-J57): for the alert `idle`, a fix row at rest goes on by itself when
  its owner does, and an owner whose PR waits for a fix row goes on when that row does. After the
  merge a fix row waits for a run that the core cannot see coming, so `idle` may name that wait.
- **F6-J167** (2026-12-24, extends F5-J56 to `fix_of` rows): no head is armed that was attested before
  a run of a fix row began, when that run can have pushed another one that the core does not know. That
  is a lost run, or one whose result is applied while its `pr.head_attested` is not on record. For the
  owner's own runs this holds already: a new attempt has attested nothing, so P1 refuses. Every lost
  run counts, and not only the newest, because the death of the next one says nothing of the one
  before. A row that ended counts as well, because its run lives on without it. The state does not keep whether
  a daemon that registered again still had the run, so a run that ended `core-restart` counts as lost,
  and the relaunch of its row ends that. Rejected: only a run that had started, because a host that was
  lost may have started it and not said so. Rejected: to hold the arm in silence, because nothing would
  then ask for a person when the row has ended. Rejected: P1 alone, because it reads the head before the arm, and
  on a repo without `review` GitHub then merges what is pushed after it. Open, as for every row (F5-J56): a
  lost run that still lives can push after the head of a later run is armed.
- **F6-J170** (2026-12-24, applies J11 and J79): the core starts the fix rounds by itself, one for each
  head and at most 3 for each PR. The number of rows is the count, so it needs no field in the state,
  and a replay gives the same one. One round for each head is stricter than J79, which forbids a second
  row only while the first has not ended. A round that ended and left the head where it was found
  nothing to do, and the next one would find the same. The cost of a PR is bounded by that: each row has
  at most 3 runs that die, so 9 of them, and one review for each head they push. Handovers at the budget
  come on top. They are not counted, and the fifth one raises `handovers` (F5-J126). Rejected: a count for each head,
  because each round makes a new head and nothing would then end the ladder. Rejected: an `unstick` that
  starts the count again, because a person who helps once did not ask for three more rounds. Rejected: an option in
  the configuration, because no flow asks for one, and the constant is one place to change.
- **F6-J171** (2026-12-24): a fix row that a person drops ends the rounds of that PR for good, and
  `pr-red` comes at once. Without this the drop of a row at rest on a red PR would start the next round
  in the same pass, and only a close of the PR would stop the ladder. A drop by the core (`pr-closed`) does
  not count. Rejected: only until the head changes, because the person would have to drop each round.
  Rejected: an `unstick` that allows them again, because it starts a run of the owner and says nothing of the
  rounds. The price: a drop by mistake cannot be taken back, and the PR then needs `unstick`.
- **F6-J172** (2026-12-24): the core starts no round for a red that no change of the code can end. Only
  `failure` and `timed_out` say that a check found a fault. The other reds say that it did not run to
  its end. For an integration branch that fails, only the rounds for a failed check wait. The branch
  counts as failing when each workflow that ran on its newest commit failed. Rejected: when any workflow fails, because one that
  runs at night would hold every round for a day. Rejected: no hold, because every open PR would then
  spend its rounds on one fault that none of them made. Rejected: to compare the names of the failed
  checks with those of the branch, because GitHub gives the core the workflows of the branch and the
  checks of the PR, and nothing says which belong together. Open: a required check that never reports
  is told of by `idle` alone, so it is silent while other work goes on. Open: a check that fails now and then
  costs a round, and a fault of a job that the branch does not run is taken for one of the PR.
- **F6-J173** (2026-12-24, adds to F6-J71 and F6-J165): each PR that the core leaves to a person says
  why. The rule that starts a round and the alert read one answer, so no PR gets neither. `pr-refused` for
  P1 names `core task unstick`, also when the fix row that pushed has ended. `core status` says what a fix row at rest waits for.
  Rejected: an alert for each round, because nobody has to act on it. Rejected: the reason only in the log,
  because a person who reads `pr-red` has to know if the core goes on.
- **F6-J174** (2026-12-24): a fix row launches only while its PR needs a run. Without this a check that a
  person started again cost up to 3 runs on a head with nothing wrong, and an alert at the end. A
  row for a conflict gets the same as one for a check, because a person can resolve it in the same way, and
  so can a base that moves. A row for a `block` waits only for the first poll and for a head that the queue
  took out, because the verdict on a head does not change. The row waits and does not end while the checks run, because they can fail
  again, and a new row would lose the brief of the first. It ends after 2 h, so that it does not wait for a check that
  never reports. That PR is then `open` with no alert, as before the round (F6-J172). The pre-check has no say in the end:
  a head that passes its checks and is refused raises `pr-refused`, and no repair changes that. Rejected: only the hold, because a row that waits
  beside a green PR says that something is wrong with it. A row that had no run ends too when its PR has another fault
  by now, because its run would be told of the old one. A row that had a run keeps its reason: its next run gets the brief of
  the last one. Rejected: only the end, because a relaunch can come
  before the check has ended. Rejected: to stop a run that lives, because it can have pushed.
- **F6-J175** (2026-12-24, narrows J11): a fix row that ended before its first run is no round. It uses up neither
  one of the 3 nor the one round of its head. A run that a host rejected, or that was lost before it started, is none. Nothing was
  spent, and the next red of the same head can be a real fault. A row that a person dropped still ends the rounds (F6-J171), with or
  without a run. A row that had a run counts, also when its check then passed: the next red of that head is
  for a person, who sees a check that fails now and then. Rejected: to count each row, because three checks that somebody started again would use up all rounds of a PR for
  nothing.
- **F6-J176** (2026-12-24): a repo has one repair of failed checks at a time. With 20 open PRs and a service that is down,
  60 runs would go ahead of all other work. The PR keeps its turn through all its rounds, so that a person hears of it after 3 of
  them and not after 60. Of two PRs, the one whose last run began later has the turn, so two never wait for each other.
  The turn ends 2 h after its last run, whatever the PR waits for then: a repair whose host is gone waits without
  end, and would hold the others without an alert. A repair that is launched again and again and never starts would do the same. What a PR needs now decides if it waits, and not what its row was made for,
  so one that comes into conflict goes on, and one whose conflict is gone waits for its turn. A row that only has to attest
  what its last run pushed goes on. A run that starts, dies without a count and starts again renews the turn. The alert
  `infra-requeues` comes at the fifth, and does not say that others wait.
  Rejected: a limit over the whole factory, because one repo says nothing about another. Rejected: to raise an alert for each PR that
  waits, because one cause would give 20. Rejected: a turn that begins once the run has started, because all others would be
  launched in the same pass. Open: two PRs with faults of their own are repaired one after the other. Open: a repair
  that waits for the checks, or for a host, holds the others for up to 2 h. Open: when a turn ends `blocked` and the head did not move,
  the others could wait until a check passes or a person acts. Now the next one starts a run for what can be the same cause.
- **F6-J177** (2026-12-24, extends F6-J9): a poll records the PRs that merged, then the runs on the integration branch and
  then the other PRs. The first poll after a start records `gh.poll` after its news. The core decides after each event. With a red PR
  before the branch, a repair started for a fault that the next event showed on the branch itself (F6-J172). With a merge after
  it, a run later than the merge counted as one from before, and the fix row waited for one more (F6-J165). The price: a run from
  before the merge that the same poll shows first counts as the first new one. When it is green, a fix row ends `done` on a
  run that did not test its merge. Without the `gh.poll`, a red PR that did not
  change waited for a poll with no news at all, and a busy repo has few of those. Rejected: to record each PR again after a start,
  because that is an event for each PR that says nothing new. Rejected: `gh.poll` after every poll, because no rule needs it.
- **F6-J180** (2026-12-25, applies T-2870 and flow 1 §4 step 4): a green head that the merge queue took out goes back
  once for each word of GitHub, at most twice, and then gets a fix round. The lander sends the ordinary
  `lander.arm_requested`. Its fold keeps the word and forgets the entry, so an answer from before the new entry is
  not read as the removal again. Both are in the state only, for the head: the log gives them back after a restart.
  "Identical" compares GitHub's word and nothing else. The price: a real fault costs a second run of the queue before its repair starts, and
  heads behind it in the queue are built again. Rejected: a round after the first removal, because the
  head can be good, and one more run of the queue costs less than a run of a fixer and a new review. Rejected: an arm for
  each new word without a cap, because the words are free text. Rejected: an event `lander.rearmed` with a count, as the catalogue
  had it. It says nothing that the request after a removal does not say. Rejected: no arm while the
  integration branch fails. The queue then fails the head once more, which costs one run, and a branch that
  passes again needs nobody.
- **F6-J181** (2026-12-25, narrows F6-J172): `manual` and `queue_cleared` are a person's, and the core does nothing to a head that a
  person took out. A person did each of the 19 that were measured. It holds a round for any other
  fault of that head too, because the core arms the new head of a round. It holds also when no poll saw the
  entry and when the core did not make it. Rejected: to end the rounds of the PR for good, as the drop of a fix
  row does (F6-J171). Somebody who puts the head back takes the word back. Rejected: an arm after some hours,
  because nobody would expect it. Open: the timeline's
  word for a removal by a changed rule was not seen. It counts as the queue's, so it costs two arms at
  most and one round.
- **F6-J182** (2026-12-25): the queue's own words fall in two groups. `merge_conflict` and
  `invalid_merge_commit` say that the head does not merge with what is before it. The round for that brings the
  integration branch in, waits for no other repair and for no branch, as one for a conflict does. Every other word can come
  from what all PRs share, so its round takes turns (F6-J176) and waits while the integration branch fails
  (F6-J172). A new word is in the second group, because that is the one that costs less. A queue run that was cancelled or timed
  out has no word of its own: PR 107 here was `checks_timed_out` with one job `CANCELLED`. So the checks decide.
  When each required one that did not pass was only stopped, a person is asked and no round starts. In this repository the
  required `gates` reports `FAILURE` for a cancelled job, so there a round starts.
- **F6-J183** (2026-12-25, extends F6-J120): the core reads which checks failed on the commit of the queue, for the
  prompt of the fixer. The head passes them all by itself, so nothing else names them. They are the checks of
  `beforeCommit`, at most 100, and go to the run as names and run ids, with no logs. When GitHub names none, the run is told so and
  repairs without them. Rejected: to ask for them once a round starts, because a rule reads recorded
  answers only (J47), and it would be one more effect. Rejected: to read the queue's commit while it is there, because an entry
  can come and go between two polls.
- **F6-J184** (2026-12-25, narrows F6-J61): a head that somebody else put in the queue becomes the core's, when the core would arm
  it itself: it is green by itself, passes every rule of the pre-check, and no landing STOP is on. `pr-queue-failed` asks a person to
  add the head to the queue. The commit of that entry then got no `review`, because the core posts it only for an arm of its own,
  and the queue gave the head up after an hour. The lander sends the ordinary `lander.arm_requested`. The effect
  finds the entry, makes no call, and the read-back makes the arm the core's. It is no arm that counts. Rejected: to post `review` on any
  queue commit of a passed head, because a STOP or a fixer row would then not take the head out. Rejected: to change
  the alert to a command, because GitHub has the button already. The price: an entry of a person goes out with the next
  landing STOP.
  An entry that is gone when the effect reads it is not made again: a person can have taken it out in the second after the poll.
  The effect then turns nothing on and tries again until a poll shows what happened, as `effect.failed` in the log. GitHub has no auto-merge and no entry, so
  the head stays open. If auto-merge is still on by an arm of the core when GitHub names a person's removal, the core turns it off, for the reason
  `not-armed`. Otherwise GitHub could queue the head again by itself.
- **F6-J185** (2026-12-25, narrows F6-J102, F6-J111 and F6-J120): `lander.disarmed` says whether the disarm took an
  entry out. Before, each removal in the 2 min after a disarm, and the first one after it, counted as the core's own. So a head
  that a person took out 20 s before a landing STOP was armed when the STOP ended. Now `taken-out` accounts for one removal, the next
  one that GitHub names. After `not-there` a removal is the head's: a person's keeps it out, and the queue's counts. `not-known` is for
  a disarm that found no entry after a call that GitHub did not answer, or that an earlier core began, or when the entry was there at
  its first read and gone at the next. Then the head stays out, and the
  alert says that the core does not know who did it. Rejected: to arm it then, because
  a person may have decided otherwise, and one click on GitHub puts it back. Rejected: to compare the time of the removal with the core's clock, because the
  two clocks differ. If the core armed the head again and GitHub then shows neither the entry nor auto-merge, the one
  removal that it names is not the core's alone, and counts. **What is left**, each within one poll: a person takes the entry out after the
  core asked for the arm again and before its read-back, when GitHub has not named the core's own removal by then. Or the person adds
  and removes the head between two polls, before GitHub named the core's own. Or the removal is in the first answer
  about a new head, because GitHub does not say which head it was of. The core then arms the head once.
  An event stored before v2 reads as `taken-out`, which is how the core took it then.
- **F6-J186** (2026-12-25, issue 121): a merge into another branch than the integration branch does not end the row, and
  the row waits for a person. Before, it was `done`, and nobody heard that the work was missing. Somebody with write
  access changed the base and merged, so it was a decision, and the core does not know whether the work is to go to
  the integration branch as well. Rejected: a new run at once, as after a close (J80). It could bring to the
  integration branch what a person kept from it, and its merge cannot be taken back. A wait costs one command. Rejected: `done` with an
  alert, because rows that wait for this one would launch without its work. Rejected: the state `closed`, because `core status`
  would then say what did not happen. Rejected: the PR leaves `prs` as soon as the row has any other one. If an
  earlier one had landed, the row would be `done` without the last work. Rejected: the word of a run that names no
  branch, when the daemon finds no branch. GitHub can delete the branch with the merge, and a run that starts from the
  integration branch then sees no work. Rejected: an investigator for a row at its relaunch cap whose merged PR is still
  in `prs`. A row whose run outlived the merge has lost that PR, and gets one at its cap as any other. `review-mismatch` stays away: the rules of the other branch asked for no
  `review`. A run that was live or due before the merge goes on, and its PR goes to the integration branch: the core
  does not stop work that was ordered before. A person can also change the base alone, with the arm of the core on. GitHub
  would then merge the PR into the other branch by that arm. So the core disarms it (`not-armed`), P2 refuses the head, and
  `pr-refused` names both branches. When the base is back, the head is
  pre-checked again, and armed if it is green. A head that was in the merge queue can be `queue-failed` by then, and what follows
  is that of a removal (F6-J180). Rejected: a reason of its own for that disarm,
  because the refusal after it says why. Open: a row whose log says `done` by such a merge stays `done`. Open: a
  squash or a cherry-pick that brings the work from the other branch makes other commits, so the core does not see that the
  work is there. Three runs then end in `relaunch-cap`, whose alert comes after the verdict of an investigator, and `core
  task drop` ends the row.
- **F6-J187** (2026-12-25, narrows F6-J160): a run of the owner that starts takes out a head that the queue holds
  by the core's arm, as a run of a fix row does. F6-J160 left it there, because an `unstick` needs a PR that is not in the
  queue. That is not so. GitHub can show a conflict while the entry is still there, and the `review` status of a queued head can
  be given up (F6-J44). `unstick` takes both. The queue could then merge the old head while the run works on the next one, and the
  run's push came too late. Whoever gave the `unstick` wants another head. An entry of somebody else stays only
  while the core has not taken it over. It takes over the entry of a head that is ready (F6-J184), and such an entry goes out as
  its own. An entry that shows within 2 min after an arm of the core ended counts as that of the arm, and goes out too.
- **F6-J189** (2026-12-25, extends F6-J36): a PR that the core gave up opening holds its row only until another job of the
  row starts. Before, a run that found its work on the integration branch was refused until the relaunch cap, and
  `drop` was refused too. The result of the new run says what is to be opened: commits that are still on the
  branch get a new request. Rejected: to forget the old request. A PR can be there when GitHub refused only its update, so
  `core status` still says on an ended row with no linked PR that one may be open (F6-J140). Such a row is `done` by its merged
  PRs only when the last run ended well and nothing was left on the branch. Without that check, a row whose earlier PR merged
  was `done` at its relaunch cap, with a head that was on no PR. A request that the core still tries holds the row,
  because its call can be under way. So does one that `core effect retry` or a restart has tried again.
- **F6-J190** (2026-12-25; hard to reverse: it is stored; extends J79): `fix_of.plan` names the judgment whose plan a round
  carries out. So the round gets the plan although the head had its round, and a round that ended before its first run
  leaves the plan open. Rejected: the plan in the brief of the owner, as flow 1 says, because the brief of a task is
  written by its own runs, and the judgment holds the plan already. Rejected: to find the plan by the order of the rows alone,
  because the store would not say which round carried it out.
- **F6-J191** (2026-12-25, reads J11): an investigator counts once a run of it started, with or without a verdict, and
  the count of rounds starts again after it. One that ended before that does not count, as a round (F6-J175). Rejected: to
  count only one with a verdict, because runs that end without one could follow each other with no limit.
- **F6-J192** (2026-12-25, reads G14): the second cycle ends with its investigator, or with the one round that this one hands
  its plan to. "2 cycles with no merge" can also mean 3 more rounds after the second investigator. Those would be plain rounds
  after a plan that failed, and the two before them had failed too. The alert keeps the kind of the state (`pr-red`, `pr-conflict` or
  `pr-queue-failed`), and its text says that the work needs a redesign. Rejected: `pr-red` for all, because an alert
  of that kind ends when the head is not `red`, and a conflict would have none.
- **F6-J193** (2026-12-25, narrows F6-J120, F6-J184 and F6-J185): a removal from the merge queue counts for an entry only if GitHub's
  time of it is later than GitHub's time of the entry. Before, a removal that GitHub first showed beside an entry was
  taken for the end of that entry. So when GitHub named an old `failed_checks` late, and then a person took the next
  entry out, the core armed that head again, or started a round when a check was red. Both times are GitHub's, so the
  core's clock plays no part. An equal time does not count, because GitHub writes whole seconds. The first removal that
  GitHub names about a head counts too, if a poll showed an entry of that head and the removal is later. The
  core does not take over an entry that the known removal ended, which an old answer can still show.
  **The core's own removal** is the first one that is later than the entry which the core took out. GitHub can name it
  beside the next entry. It is settled then, and what ends that next entry is not the core's.
  **While GitHub does not name the removal of the entry**, the core arms nothing and starts no round, from the first
  answer without the entry on. The alert comes with the second one, and the poll records that one although it says nothing new. The first
  one can be from the moment before a merge shows: PR 158 of this repository was open, with no entry and no removal, and
  merged 3 s later (seen 2026-12-25). The next poll comes after 60 s, or after 5 min with a low budget.
  Rejected: to arm the head after some minutes without a word, because it can have been a person.
  Rejected: the last `AddedToMergeQueueEvent` of the timeline. It would also date an entry that no poll saw, but it is one
  more list for each tracked PR.
  **What is left.** The core arms a head once that a person took out, or starts a round for it, in the three cases of
  F6-J185 and in six more:
  - No poll saw the entry, and GitHub has named nothing yet. The core then sees a head whose arm is gone, and arms it again. This
    was the most frequent case in random runs, and it is open (§5).
  - No poll saw the entry, and GitHub names an older removal by the queue late. Nothing says that the removal is
    older than that entry.
  - Within 2 min after an arm ended, the head is in the queue again, and a person takes it out. The entry can be from somebody
    or from the core's own next arm. In that time an entry is
    not counted (F6-J111). GitHub has not named the removal when the core arms the head again. Or it names only that one, and never
    showed the core's own before it, which it is then taken for.
  - The first removal that GitHub ever names about the pull request is the core's own. With nothing known before it, it can be of
    any time, so it does not settle. The next removal, by a person, is then taken for the core's.
  - The pull request is linked to its task again. Its record starts afresh, without the entry and without the removals that the core
    knew.
  - GitHub has not named the removal yet, and an old answer shows the entry again. If the head is in conflict, a round
    starts. If it is green, the core only asks for the arm: it finds no entry and changes nothing on GitHub (F6-J184).

  The other way round, a head can stay out that no person took out, and the alert asks somebody to add it again. That is so when the queue
  fails it in the second in which it was added, or GitHub never names the removal.
  **While a disarm of the core is open**, a removal that GitHub names starts no round. The read-back says whether it was the
  core's. If it was not, a person's holds the round (F6-J181), and one by the queue lets it start then.
  In that time the core also raises no alert about the removal. When the disarm itself fails, `disarm-failing` says so after 2 min
  (§6.1).
  **Old logs.** Without the time, a removal that shows beside the entry does not count, and one that GitHub first names
  after its end does. That one can be older than the entry. If GitHub had said nothing of removals before, neither counts.
- **F6-J194** (2026-12-25, issue 162, narrows F5-J147): a row at its relaunch cap is `done` only when its last PR
  merged into the integration branch. The last PR is the one that was linked last, also when the row lost it. Before, a row that had landed one PR and whose next one
  somebody closed unmerged was `done` at its cap, because the closed one had left `prs`. No alert said that the work was
  missing, and rows that depend on this one started without it. Now the row stays `blocked: relaunch-cap`. It gets its investigator and
  then the alert, as at any cap, and the two ways on are those of the alert. `core task unstick` starts a run, which
  brings the work with a new PR. `core task drop` ends the row, and a row that waits until it is `done` gets `dep-dropped`.
  A verdict that puts the deaths down to the row asks a question instead of the alert (F5-J157), and the answer brings the work.
  A person who closed the PR on purpose gets that alert as well, because a close does not say why. That person drops the row, or
  deletes its branch on GitHub and runs `unstick`: a run that finds nothing to do then ends the row as `done`. GitHub keeps the
  branch after a close. While it has commits that the integration branch lacks, a run that names no branch makes the core
  open a pull request at that head again (F5-J83). If somebody opens the closed PR again and merges it, the row is `done` too, also
  when it has no other PR. Rejected: an alert of its own for the close. A row below its cap runs again after a close (J80), and one at
  the cap has an alert already. Rejected: a new run at the cap, because three have just died. Open: a row whose log says `done` by the old rule
  stays `done`. Open: when an earlier PR merged and the branch is gone, a run that says that nothing is left still ends the row. It can have started
  after the close, or be at work at that moment. The core does not check that word against the closed PR.
- **F6-J195** (2026-12-25, builds Q4 and G14; replaces the last alert of F6-J192): the redesign is raised where the next round
  would have begun, and by the same conditions. So a head that a person pushed, took out of the queue or stopped keeps it away, and
  the alert says why. After deaths the question comes also when a person pushed, because a run that died can have pushed that head,
  and no next run would live longer on it. `pr-pushed` then says what becomes of it. A STOP on the repairs does not, because a question repairs nothing. The fix rows end as `dropped` with the
  reason `redesign`. Rejected: to raise it as soon as the verdict is there, whatever the head is, because each option closes the
  PR, and a person could have repaired it in between. Rejected: `done` for the fix rows, because their PR did not merge.
- **F6-J196** (2026-12-25): the alert `pr-pushed` stands while a redesign is about to close, or has closed, a PR with a head that no
  run reported. It ends when the tasks of the option have ended, when somebody opens the PR again after that close, or when a run
  reports the head. A PR that the task lost by a close and that somebody opened again while the question waits counts as well: the
  answer closes it (F2-J155), which is one more PR than those in `prs` (F6-J140). The alert stands for it also when nobody pushed,
  and says that somebody opened it again. The
  tasks of the option do not read that head by themselves. Rejected: to leave the PR open, because nobody would land it, and two
  versions of one work would stand side by side.
- **F6-J197** (2026-12-25, extends F5-J147 and F6-J194): a task that waits for its redesign is `done` by the same test as a row at
  its relaunch cap. The PR that was linked last merged into the integration branch, also when the task lost it before. When
  an earlier one merged and the last one was closed, work is missing, and the task still waits.
- **F6-J188** (2026-12-25, narrows F6-J7): after `lander.disarmed` the state is computed from the last observation, as after
  every other input. Before, an `armed` head became `green` without a look at its checks. When a required check ran again,
  the core armed the head at the end of a landing STOP, and `core status` called it `green`. GitHub waits for the check, so nothing merged too
  early.
- **F6-J113**: for a minute after an arm ended, the repo is read every 10 s and not every 60 s, while
  no new arm of the core follows. GitHub can begin to queue the head just as auto-merge goes off, and
  the entry then shows after the last read of the disarm. A fast queue merged it before the next
  poll. The rule holds for each disarm, not only for one of a STOP, because every head that stays
  unarmed has the same gap. The price is about 7 polls of 2 points for each disarm. A budget that runs
  low ends these reads, and a rate limit does too. Rejected: one read some seconds after the
  disarm, because an entry took up to 31 s to show here. Rejected: a longer disarm that waits for the
  entry, because the effect runner makes one call at a time. Open: an entry can still merge with no
  alert in three cases. The queue is done before a read shows the entry and the disarm takes it out.
  GitHub shows the entry later than a minute after the disarm, and the queue merges it within the
  next 60 s. GitHub answers no poll or limits the rate, or the budget is low. In a model all 103 such
  merges were on repos that do not require `review`: the queue commit of an entry that the core did
  not see gets no status. Open: a bot that turns auto-merge on after each disarm keeps the reads
  going. With the disarms that costs about 1,800 points an hour, until less than 1,000 are left.

- **F6-J120**: GitHub's own word on the last removal from the queue decides whether a head failed
  there, also when no poll saw its entry (issue 109). Before, the core armed such a head again at
  every poll without end, and no alert said so. Each arm costs 3 requests and a run of the queue.
  Rejected: a limit on arms that vanish. It needs three failures and minutes more. It cannot tell a
  failure from auto-merge that a person turned off, and its alert could not say what happened.
  Rejected: a list of the reasons that are failures. GitHub documents none, and none of the 78
  `failed_checks` came within 60 s of the entry. The two failures that did had other words,
  `merge_conflict` after 16 s and `invalid_merge_commit` after 4 s. A word outside the list would
  leave the loop. The price: a person who takes a head out between two polls causes the alert
  `pr-queue-failed`. If GitHub did not say it in the first answer about a head, or that answer is from
  a core before this rule, the first removal that it names is held and not counted, unless it is later than an entry that a poll showed (F6-J193). The head is
  then armed once more. Not seen: the word for a removal by the core's own login, and for a push to
  a queued head. Neither counts if GitHub names it in time: within 2 min of the disarm, and before
  the new head is armed.
  **What is bounded** is the number of failures that GitHub names and that do not count: all in the
  2 min after an arm ended, and after that one at most. A failure in the same second as the known
  removal does not count either; the head is armed once more. The time is not bounded: while GitHub leaves the
  removal out, or fails the polls, no alert comes. **Measured in a model**, 2,800 runs: the queue
  failed 30 of 100 heads after 5 to 45 s. Of the answers one in ten left the removal out and one in
  twenty was up to 15 min old, and one removal in five was named up to 30 s late. 369 such heads got
  the alert. From the first failure, or the first one after a STOP, an outage or another hold ended, it
  took 44 s in the median, 292 s for 99 of 100 and 335 s at most, with 4 failures at most. No head got
  it that the queue did not fail and no person took out. Without the rule 13 of 200 runs broke the
  bound. If any other removal counted, and not only a later one, 1 of 400 runs gave the alert to such
  an honest head.
- **F6-J121**: an answer that leaves out what the last recorded one said is no news. Before, each flip
  between "not said" and the old word was an event for each tracked PR, although no rule acts on
  "not said". The price: the record can show a word that GitHub did not repeat. The rules that need a
  fresh word ask for an answer from after their wait, and that one is recorded as it came.
- **F6-J122**: a limit is recognised by what the answer says, also with status 200, and the poll is
  asked twice only when GitHub failed at it. GitHub documents status 200 for a used-up GraphQL budget
  and for a secondary limit. Before, the core took it for a failure, sent the poll again at once and
  did not wait. Only the errors and the message of the answer are read for it, because the data holds
  names that people choose. It was tested with answers built from the documentation: no real one was
  seen. Rejected: a second try for a 401, a 403 or a refusal, which would only come again. Rejected:
  a second try with status 200 only for `RESOURCE_LIMITS_EXCEEDED`. GitHub also reports a timeout with
  status 200, with no type and no path. If the added fields cause it each time, every poll of the repo
  fails, and no PR of it is read again.
- **F6-J123**: the text of `pr-not-queued` for a blocked head keeps the checks of its raise. The
  names are part of the alert, and an alert whose text changes ends and comes again: eight checks that
  ended one after the other gave 8 raises and 8 clears. Another word of GitHub still gives a new
  alert. Rejected: no names in the text, because the check that runs is the first thing to look at.

Left out: a first arm that waits for the repository's own `code_scanning` rule. F6-J90 alone frees
the head of the live case. GitHub queued 6 of 6 heads by itself when the scan ended last, so the
wait would mostly buy nothing. It would cover one cause of many, and it needs one more rule of the
ruleset and a way from the rule to a check. A scan that never comes would then hold the head in
silence before the arm, where no alert looks. Waiting for `CLEAN` itself would cost each PR up to a
poll, and on a repo without a merge queue GitHub refuses auto-merge on a `CLEAN` head.

Open: an armed head that GitHub could merge and does not, on a repo without a merge queue. Nothing
arms it again and no alert names it.

Registered globally on 2026-12-20: J79 (`fix_of` rows), J80 (stuck PRs and the
skeleton's `unstick`), J98 (the `unstick` job and the skeleton's relaunch
cap), J84 (the merge path: queue fallback and the landing
STOP's disarm), J93 (event and branch naming); J96 (the landing STOP holds P0
fixer PRs too).

## 14. UI view

Rendered from state (confirmed 2026-12-13); layout **judgment** (F6-J1).

| where | the user sees | the user can do |
|---|---|---|
| Task row (`running`, `waiting-on-pr`) | each PR in `prs` with its landing state, the head sha and whether it is the attested one, required checks with conclusions, armed/queued since, the last pre-check refusal with its binding fact. `review`: the verdict on the head, `V-3 block`; `running J-41`; `J-41 waits: <what it waits for>`; or `none`, with what holds it: `(P6)`, `(live attempt)`, `(unstick waits)`, `(J-41 of another head has not ended)`, `(J-41 failed, the next not before <time>)`, `(J-41 is cancelled and has not ended)` or `(at least 6 counted deaths in the failed reviews of the head)`. `none` alone means that the other checks have not passed, that the PR has a conflict, is or failed in the merge queue or has ended, or that the repo does not require `review` (F6-J26, F6-J54). Built: `review held by` with the PR and the verdict whose `block` holds back the `success` of this one (F6-J43), and `held by landing STOP until <time>` (F4-J48) | read the PR; read the verdict with `core judgment show`; drop the task |
| Landing panel | every open factory PR by landing state; the GitHub reader's last poll, rate budget and "stale since" | `core stop set --scope landing`, by the user alone ([flow 4 §4](flow-04-scheduling.md#4-the-gates)) |
| Alerts | a disarm that fails, before all others; red, conflicting and refused PRs that no fix round repairs, armed PRs that GitHub does not queue, PRs that were merged into another branch, failing effects, cleanup kept paths, GitHub stale, `review-mismatch` and `pr-unjudged` [MWE] | acknowledge (no command does this yet, F6-J32); for `pr-unjudged`, `unstick` or drop the task; for `pr-not-queued`, `unstick`, or put the PR in the queue on GitHub |

The `review` of a PR is that of its current head. A job for another head is not shown there,
and has its own line under Jobs. `running J-41` names a job with a live attempt. Between two attempts
and before the first one it is `J-41 waits:` with the same words as the line of the job, whichever
filter or gate holds it.

## Open questions

Questions 3, 4 and 5 are open. Their default is what the code does until the user answers, and it is
not a decision. **Questions 1 and 2 were answered on 2026-12-23.** The driver asked for the live run
in a public scratch repository and named the default of question 1 as still open. The whole
answer was: "Ok for the trail once things are in place, the things you ask for were explicitly
allowed for this driver session". It is read as a yes to both, within the limits below. The
driver told the user so, and named workers in it; the user did not object. The question of that
morning on workers had named what they can reach ("your GitHub login, the tokens and the
database"), the limit to the user's own repositories, and a separate account as the first work
after the MWE.

1. **May the factory run its workers as the same OS user as the daemon and the core?** On one
   machine with one user, a worker can reach everything that the user can reach.
   - **What it can reach** (verified in the code and in `tools/dev-live.sh`): the user's `gh`
     login and every other file in the home folder, because the run gets `HOME`; the GitHub
     token that the daemon holds, which in the `dev` mode is the user's own; the operator
     token, the host token and the database URL of the local instance; and the directory of
     every other run, a review's too. So it can post a review, merge a PR, write a verdict
     into the log, and act on every repository that the user's login can write to.
   - **What the user accepted on 2026-12-22.** The question was "Is the risk of an unpinned
     `review` check acceptable for the MWE?", and the whole answer was "Yes"
     ([the eight questions](../07-open-questions.md#the-users-answers-to-the-eight-questions-2026-12-22)).
     The risk that §3.2 described that day was, in full: "**What stays open.** GitHub itself
     accepts the forged status. If something other than the core puts such a PR in the merge
     queue, or turns on its auto-merge, GitHub can merge it with no review. That something can
     be a workflow of the PR, if its token may write to pull requests and contents (inferred,
     not tested). The core disarms auto-merge that it did not turn on (§5), but only at its next
     observation, up to 60 s later. In the same way, a head pushed to an armed PR can merge
     before the core sees it, if that push also forges the status. A driver PR has no landing
     record, so only the unpinned status guards it."
   - **This is wider.** That answer is about a forged status on a PR. It does not name the
     user's login, the tokens, the database or other repositories. The user also chose the
     `dev` mode ("gh token stand-in, App later", 2026-12-20) and this machine for the database
     ("This machine is good", 2026-12-22). Neither question said what a worker can reach.

   **Answer:** yes for the MWE, on the user's own repositories only (confirmed 2026-12-23).
   A separate OS user for the workers is the first work after it.
2. **May the factory do one live run with a real review?** It runs a worker on this machine, so it
   needs the answer to question 1, or it runs under the default of question 1. It also needs four
   things from the user:
   - a public repository in an organization of the user, with a merge queue, a workflow with a
     job named `gates` that runs on `pull_request` and on `merge_group`, and CodeQL's default
     setup with a first finished analysis;
   - a yes that the core changes that repository: its ruleset, the automatic deletion of
     branches, one or more PRs, statuses and a merge, with the `gh` login of this machine;
   - a yes for the usage: one worker run and one review, and one more of each if the first
     review blocks. No run goes up to a usage limit;
   - the model of question 3.

   **Answer:** yes (confirmed 2026-12-23), once what it needs is on `master`. The driver told
   the user the plan: a new public repository in the organization of factory-core, three tasks
   with their reviews, and one forged status. The reviews use the default of question 3. The
   run up to a usage limit (J90) is not part of it.
3. **Which model reviews?** The tier `complex` has no model in the local setup. A review of
   every head that passes its other checks costs one run of that model.
   **Default:** `opus`, on the subscription.
4. **May anybody overrule a `block` that is wrong?** Without that, a wrong `block` costs a
   round: the driver writes the reason in `unstick`, the worker pushes a new head, and the next
   review can call the old finding fixed and say why (F5-J46). An overrule command is shorter.
   It would also let the driver put its own judgment in place of the review.
   **Default:** nobody can.
5. **How does the user tell the core that a repo no longer requires `review`?** Once a poll has
   shown `review` as required, the core asks for its own verdict there for good (F6-J65), so that
   nobody can take the review away by editing the ruleset. After a removal on purpose, the core
   still pays for a review of every head, and `ruleset-mismatch` stands.
   **Default:** no command takes it back.

The user confirmed two others on 2026-12-22: the core runs the
`review` job ([§3.1](#31-the-review-job-mwe)), and the risk of the unpinned check is
accepted ([§3.2](#32-who-can-post-the-review-status-mwe)).

None for the skeleton. The red-develop fixer, late red and conflict
re-land are [v1] and follow flow 1's rules, marked in §9. The installation
token's 1 h expiry is verified (GitHub docs, decision D;
[flow 5 §3.9](flow-05-jobs-and-runtimes.md#39-github-tokens-per-job)); the
skeleton setup checks the refresh per push and the merge-queue eligibility
([04-strategy.md — Skeleton specification](../04-strategy.md#skeleton-specification)).
