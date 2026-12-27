# STATUS

This is the handoff file. A fresh session with no other context takes over the driver's work from it.

**Written 2026-12-26, 07:30 (UTC+1), at `master` 8fbe18e with the proof of unit 10 on it.** Every "now" below means that moment. Pull
requests land by the hour, so ask GitHub and `git log` first:

```
git fetch && git log --oneline 8fbe18e..origin/master
gh pr list && gh issue list
git worktree list
```

**Current phase: build step 2, the cut-down MWE.** It started 2026-12-22, when the user signed off
flows 2, 4, 8 and 11. Build step 1, the walking skeleton, ran live on 2026-12-20
([record](docs/skeleton-run-2026-12-20.md)). The MWE has 24 units:

- **done, 15:** 1 to 10 and 20 to 24;
- **in work, 3:** 11, 12 and 16;
- **open, 6:** 13 to 15 and 17 to 19.

**To take over:**

1. Read this file up to "Working agreement". The rest is the record of what the user decided.
2. Read `DESIGN.md` (the index), `ARCHITECTURE.md` (the code contract) and the
   [Driver section](docs/06-building-blocks.md#driver-bootstrap-operator) of the building blocks.
3. Read [how the driver works](#how-the-driver-works) before you start an agent or land anything.
4. Go on with [what is in work](#in-work), in [this order](#the-order).

The driver's own notes are on the machine of the user and not in the repo, in
`~/.claude/orchestrate/factory-core-mwe/`:

- `progress.md`, a log by the minute. Its last lines are newer than this file;
- `plan-replace.md` (unit 11), `plan-goals.md` (unit 12), `plan-recovery.md` (unit 16) and `plan-decisions.md` (units 9
  and 10), with the tests of each part;
- `standing-orders.md` and `review-brief.md`, for the agents;
- the scripts `land.sh`, `restack.sh`, `end-leftovers.sh`, `openpr.sh` and `waitq.sh`.

## Where the work stands

### Done

A unit is done when its pull requests have merged. "Done" says nothing about a live run: see
[the live checks](#live-checks-that-nobody-made).

| unit | what it means | pull requests |
|---|---|---|
| 1 `gate-scripts` | the `review` status reaches the commit of the merge queue, the self-test of the gates cannot touch the real repo, and a strict check holds the CI workflow | #22 |
| 2 `flow-notes` | the twelve notes of issue 19 are settled in the flows | #23 |
| 3 `daemon-runs` | every run can be killed, and the cleanup works after a commit | #26 |
| 4 `github-adapter` | one bad answer of GitHub no longer spoils the read of a whole repo | #24 |
| 5 `taskless-jobs` | a job can exist without a task, with a subject and a priority of its own | #31 |
| 6 `failed-effects` | a call to GitHub that fails for good is recorded and raises an alert | #54 |
| 7 `scheduling` | the whole of flow 4 that needs no later unit: edges, drop, every STOP, overlap, the area cap, pacing, the total order, `core task set-priority` and `core queue` | #37, #38, #46, #50, #52, #60, #87, #111, #115, #120, #122, #125, #130 |
| 8 `review-job` | the core reviews each head by itself, lands on its own verdict, and closes the pull requests of a task that ended. A fault suite proves it. Issue 13 stays open for a repo that does not require `review` | [the list](#unit-8-in-order) |
| 9 `fixer-ladder` | the core repairs a pull request that is blocked, red, in conflict or taken out by the merge queue: up to 3 rounds, then an investigator, then a question to a person how the work goes on. Another investigator looks into the deaths of a task at its relaunch cap | #131, #135 to #138, #147, #151, #155, #161, #168 |
| 10 `decisions` | a worker can ask a question. It is drafted, judged and shown to a person, or to the driver, and the answer starts its tasks. A person can mark, steer or defer it. A proof with deaths of the core and the daemon goes with it. Its [live run](#live-checks-that-nobody-made) needs the user's yes | #139 to #141, #144 to #146, #149, #150, #154, #158, #160, #164 and the proof |
| 20 `directives` | a worker at its budget (75 turns or 250,000 context tokens) is told once to hand over, instead of dying at its ceiling. The resume-readiness check is not built, because it needs `mechanical` jobs | #134 |
| 21 `landing-gaps` | the core knows whether auto-merge is on | #39 |
| 22 `run-end` | a run ends when its runtime exits | #28, #65 |
| 23 `gate-leftovers` | a gate that ignores SIGTERM ends with its run, the mutants gate copies the tree to a disk, a slow reader fails no run, and the CI check refuses tabs | #166 |
| 24 `kill-deadline` | a kill that an online host never answers ends at a deadline, with an alert | #78 |

Outside the units, the live trial and the reviews led to fixes in landing (#90, #91, #93, #94, #102,
#106, #108, #110, #114, #123, #159, #163, #165), in the daemon and the usage probe (#68, #103, #107, #117,
#118, #133), in the core (#128, #152) and in the gates (#119, #127, #156).

### The pull requests from #147 to #175

The numbers 148, 157 and 162 are issues. #153 and #171 were this file.

| PR | what it did |
|---|---|
| #147 | **the switch of unit 9:** a pull request that is blocked, red or in conflict repairs itself, at most 3 times. A hard STOP holds repairs too |
| #149 | a person can mark a decision, order a new draft, and flag a judgment |
| #150 | `core decision list`, `next` and `show`: which questions wait for a person |
| #151 | a pull request that the merge queue takes out goes back once, and is repaired when that does not help |
| #152 | a tick that is due goes before the requests that wait |
| #154 | a judge rates a `moderate` draft, and one gate says which recommendation applies by itself |
| #155 | an investigator looks into the deaths of a task at its relaunch cap |
| #156 | the mutants gate limits the memory of each test process |
| #158 | the kind `research`, a task that only finds something out, and the gate `judge` |
| #159 | a merge into another branch does not end a task, and four more gaps of landing |
| #160 | **the switch of unit 10:** a worker can ask a person a question, and the rest of its work goes on |
| #161 | an investigator looks into a pull request that three rounds left red |
| #163 | an old removal from the merge queue is not taken for the newest one |
| #164 | `core decision steer` and `core decision defer`: a decision waits for a task, and its next draft is written from what that task left |
| #165 | a task at its relaunch cap is not done while its last pull request did not land |
| #166 | unit 23 |
| #167 | the boot waits for Postgres, and a gap in the clock of over 2 min restarts the core. The first part of unit 16 |
| #168 | a task that no repair can save becomes a decision, and the rows of the chosen option take its place. Unit 9 is complete |
| #169 | `factory-core dump` makes a dump, checks it, and removes only old dumps that the new one contains |
| #170 | only one core runs on a database, and a core refuses a schema that is newer than its own |
| #172 | the nightly run tests one part of the mutants each night. Issue 71 stays open until such a run is green |
| #173 | the workspace is built before the time of a daemon test starts. Four of them had stood still on master for that |
| #174 | a shard of a pull request's mutants has one crate, and fits in 35 min. The slowest of #175 took 22 |
| #175 | the first part of unit 11: a task of a replaced option never starts again |

### In work

`master` has `RULES_VERSION` 40, `STATE_VERSION` 66 and `PROTOCOL_MINOR` 4. The worktrees are in
`~/repos/factory-core-wt/`. The branches below exist on this machine alone.

Heads and verdicts change by the hour. `git log -1 <branch>` gives the head, and the last lines of `progress.md` that name
the part give the verdict.

| part | worktree and branch | next step |
|---|---|---|
| U2 of unit 11: the undo of the old option, the copies of its rows, and the random walk. It takes the next free STATE | `replace-ruling`, `mwe/replace-u2-next` | review |
| U3a of unit 11 | `replace-ruling`, `mwe/replace-u3a` | the build goes on |
| R5 of unit 16: the commands that need a surgery | `recovery`, `mwe/recovery-r5` | review |
| G3 of unit 12: a goal can be changed and withdrawn | `goals`, `mwe/goals-3b` | review |

A worktree with `review` in its name belongs to a reviewer. `live-trial` holds the data of the trial of 2026-12-23.

### The order

1. U2.
2. Then the rest of unit 11 and the rest of unit 16, side by side. Parts that raise `STATE_VERSION` land one after the other.
3. The live run of unit 10, with the user's yes. Unit 17 is in work. Unit 13 needs 11 and 12. Units 18 and 19
   need nothing that is still open, so they can fill a free slot.
4. When U2 has landed: put the 88 test binaries of `fc-domain` into 5 groups. The build of a mutant then costs less than half.

**Unit 11, `replace-ruling`** (`plan-replace.md`). Today nobody can swap an answer for another one. After it a person can. U1 has merged (#175). The way
to the end is U2, U3a, U3b, U5, U8. U4, U6 and U7 fit beside it.

| part | what it builds |
|---|---|
| U3a | a default about a row of the old option ends too. It must also keep a default that ends without a successor on record, else its rows are never undone |
| U3b | a redesign question moves to the copy of its row. The only part that raises `RULES_VERSION` |
| U4 | `core decision steer` on a default, and `defer` on a decision whose ruling is suspended |
| U5 | lifts the two locks, so that a person or a new draft can replace an option. Needs U2, U3a, U3b, U4 and U6 |
| U6 | tells a run which option it follows and that another one replaced it |
| U7 | the flag "getting expensive to undo" |
| U8 | the proof, with a crash at each commit |

**`DEFAULTS_APPLY` in `knobs.rs` is `false`, and stays so until the user says yes.** While it is `false`, no recommendation applies by itself. The
driver recommends to ask for that yes only after U5, U6 and U8. The change is one small pull request: the constant, a raise of
`RULES_VERSION`, and a new recording of the replay log. On the first pass after it, each open decision of the driver that qualifies applies its
recommendation at once. So show the user the list of those first.

**Unit 16, `recovery`** (`plan-recovery.md`). R1, R2, R2a and R2b have merged (#167, #169, #170), and R3 and R3b are built. After them:

| part | what it builds |
|---|---|
| R4 | the record of a surgery: `core surgery open`, `close` and `list`. **It needs `factory_repo = "<owner>/<repo>"` at the top of `core.toml`**, and that repo enrolled. The boot and `core status` say so until then. An older binary refuses a config with that line |
| R5 | the commands that need an open surgery: `core task unstick`, `core attempt kill` and `core host revoke`. **`core task unstick` without `--surgery` is refused from here on**, and the refusal says what to type. `RULES_VERSION` rises, because the alerts name the new form |
| R6 | the marker of a crash loop: `factory-core crash-marker`, and the boot that records it. **It needs `state_dir = "<folder>"` at the top of `core.toml`**, and each boot says so until then. An older binary refuses a config with that line. No unit runs the command before R10 |
| R7 | the direct repair: `factory-core forget-projection`, `core surgery open --direct`, and the boots of the last 24 h in `core status`. **[docs/direct-repair.md](docs/direct-repair.md) has the steps for a core that takes no commands** |
| R8 | the first boot of a restored store. **A restored store cannot boot before R8**, and R8 holds every launch and all that was still to be sent to GitHub, except a `disarm` |
| R9 | the alerts `core-was-down` and `backup-stale`. It raises `RULES_VERSION` too |
| R10, R11 | the files of the services, which it does not install, and the proof |

### Questions in a running instance

- **Nothing notifies anybody.** `core status` has a line such as "2 questions wait for a person". `core decision
  next` prints the first one with its options, and `core decision answer` answers it. Look at it at each check.
- **The config needs `[[tiers.complex]]`** for reviews, drafters, judges and investigators, **and `[[tiers.frontier]]`** for a
  research row. Without one the work waits, and the alert `unfittable` names the tier. `tools/dev-live.sh postgres` writes
  both into a new `core.toml`, and prints them for an old one. The `core.toml` of the trial has no `frontier`.
- **A schema that the real `claude` refuses ends every run at its start.** Version 2.1.355 took the schemas of the worker,
  the drafter and the judge on 2026-12-25, `held_until` included. Do it again when one of them gets a new word or pattern. The
  way out is to drop the patterns `LINE`, `NAME` and `TRIMMED` in `convert/drafter.rs`, because the core checks the same things. This
  writes the schemas and the pages to `target/tmp/claude-start/`:

```sh
cargo nextest run -p fc-core --test drafter --run-ignored only --no-capture
```

### Live checks that nobody made

The [live trial of 2026-12-23](docs/trial-run-2026-12-23.md) is done: the core reviewed and landed three tasks in
the public scratch repo `PuddleHQ/factory-trial`. Its instance is stopped. The data is in `.local/live` of the
worktree `live-trial`. **It ran the code of #94. Nothing that merged after that has run in a live instance**, so repairs,
investigators, questions and the redesign have only their tests as proof. What a next run has to look at:

- **A question from end to end**, the five points of D13: a real worker asks one; a steer; a kill of the core while the
  drafter runs and of the daemon while the research runs; a STOP before the answer; and from the answer to the merge.
- **Repairs:** a real `block`, a red check, a conflict and a queue removal, each repaired by the real `claude`.
- **The two investigators and the redesign.** Nobody has started the real `claude` with the schema `investigator/1`.
- **`research` rows**, and a decision that waits for one.
- **The boot:** a start with Postgres down, and a real sleep of the machine (`recovery.rs` in `fc-core` has an ignored test
  that suspends a core).
- **The fixes of the trial's own findings** (#102, #103, #106, #107, #108). A head that is armed before code
  scanning ends gets queued. A repaired head is read at once. A run has no memory notes of the user (the e-mail
  address of the login stays in its context, flow 5 says why). The probe ends with its daemon.
- **Reviews:** the previous verdict as files (#95), and the read block (#141). In the first review, look for "Reads outside
  the working directories are blocked".
- **The handover** (#134): a message that is unread at the end of a turn starts a new turn, SIGTERM ends
  the run with code 143, and 75 turns are enough to hand over
  ([flow 5 §8.2](docs/flows/flow-05-jobs-and-runtimes.md#82-the-checkpoint-directive-mwe)).
- **The STOPs** (#110, #111, #120, #147): a landing STOP takes armed heads out, a hard one holds every launch.
- **Pacing, the order and `core queue`** (#120 to #130) with real usage, and the close of a dropped task's
  pull request (#126).
- **J110 and J112**: a run reads no `CLAUDE.md` from above its worktree, and `brief_update` works from a real run.
- **More than one slot, and a host that is lost.**
- The leftovers of the [skeleton setup](#leftovers-of-the-skeleton-setup). The usage-limit hit (J90) needs the user's yes.

**Ask the user before each live run.** It uses the user's subscription, and the yes of 2026-12-23 was for that one trial.

To run one: `tools/dev-live.sh` starts a local instance, and starts its core again when that ends. Give each its own worktree, and set `FC_PORT`,
`FC_PG_PORT` and `XDG_STATE_HOME`. Never enrol factory-core in a trial.

### Open issues

| issue | what is open |
|---|---|
| 9 | the direct merge for a repo without a merge queue. Unit 19 |
| 10 | a pass costs time for every task, and the state is written whole twice for each input and only grows. Unit 18 |
| 13 | on a repo that does not require `review`, a pushed head whose checks pass before the next poll can merge unattested |
| 32 | two waits hold a milestone and are not in flow 11's list. For units 12 and 15 |
| 40 | when something outside keeps turning auto-merge on, the core turns it off at every poll and raises no alert |
| 41 | a task that every host rejects is placed again every 15 s, with no cap and no alert |
| 42 | keep the `gh` login and the credential helper out of a worker's easy reach |
| 47 | a verdict goes stale when a commit of the head lands by itself. Not where every merge is a squash, as here |
| 49 | after a restart with no REST budget left, a repo is not polled until the reset |
| 51 | a refusal quotes what a run wrote, at any length |
| 55 | two edge cases of the clocks of `idle` and `reservation-wait` |
| 71 | the nightly mutants are too many (about 6,500) for their limit of 90 min. The last run, 51854138918, was cancelled by it. Since #172 each night tests one of five parts. Close the issue when each part has had a green night |
| 129 | the size of a class with two runtimes in a tier, and with a lost host that has the only disk |
| 157 | two leftovers of a pull request that the core gave up opening. #166 settled the third |

### Known gaps

These have no issue yet.

- **1,173 mutants were not tested** by the last full run (2026-12-25). The parts of the next five nights reach them. GitHub started the
  scheduled run about seven hours late on two days in a row.
- **Coverage of regions has little room:** 98.21 % at the last count, and the floor is 98.2 %.
- **There is no backup** until somebody runs `factory-core dump` on a schedule.
- A fix round does not wait for checks that still run (`to_repair` in `rules/repair_holds.rs`).
- No alert names a required check that never reports.
- Repairs that end `blocked` with an unmoved head do not slow the others down. 20 red pull requests can cost 60 runs.

## How the driver works

- **Nobody reads the diffs.** The user said on 2026-12-22 that work lands through the gates. So quality
  comes from `scripts/check.sh` and from an independent agent review
  ([docs/08](docs/08-quality-gates.md#the-review-gate)).
- **What goes to the user:** irreversible actions, `fundamental` and design decisions, and things that only
  the user can do. One question at a time.
- **Agents** build in worktrees under `~/repos/factory-core-wt/`, one branch `mwe/<unit>` each, and commit
  locally. At most 3 worktrees build at once on this machine. The rules for every agent are in
  `.audit/mwe-standing-orders.md`, and the reviewers' brief is `.audit/mwe-review-brief.md`. Only the driver
  pushes, opens pull requests, posts statuses and merges.
- **Models.** Every new agent runs on Opus, and no Fable agent is resumed (user, 2026-12-23). Only the effort varies:
  `xhigh` for bug fixes and reviews, `high` for the rest.
- **To land a pull request:**
  1. An agent that did not write the change reviews the head. The verdict is `pass`, `notes only (N)` or `block (N)`.
     After a `block`, the author repairs it and the same reviewer reads the new head.
  2. Post the verdict as the status `review` on that head with `scripts/post-review-status.sh`.
  3. Wait for the check `gates`. Then run `gh pr merge <n> --auto --match-head-commit <sha>`.
  4. The queue tests a commit of its own. Post the verdict there too, with `--queue`. The script does it only when the
     tree is the reviewed one. `land.sh <pr> <sha> <verdict>` does steps 2 to 4. If `land.sh` has ended without a merge,
     start it again with the same head and verdict.
- **To land a stacked branch:** a branch that stands on another part goes onto that part's queue commit. `waitq.sh <pr>`
  prints the commit. Then `openpr.sh <queue commit> <approved parent> <approved head> <new branch>` pushes the branch and opens the
  pull request. The scripts are in `~/.claude/orchestrate/factory-core-mwe/`.
- **Versions.** Take the next free `RULES_VERSION` and `STATE_VERSION` when the branch is rebased to land. Raise
  `RULES_VERSION` only when an input that a log can already hold gives another decision. The comments at both
  constants have the full rule. A raise needs a new recording of the replay log. `tools/dev-live.sh replay-check` on a log of
  older rules says `NOT CHECKED` (exit 2). That is expected, and it is no pass.
- **Flows are the specification.** A new choice is a `judgment` with a number `F<n>-J<n>` in the list of its flow. A
  pull request that builds a row of the
  [list of what the code lacks](ARCHITECTURE.md#what-the-mwe-flows-change) removes that row.
- **Record each answer of the user** under "Decided", with its date and the user's words.

### Lessons

- **"The runner has received a shutdown signal" can be your own mutant.** A mutant that loops without end took all
  the memory of a CI runner, and four jobs of #150 and #151 died that way on 2026-12-25. It looked like a fault of GitHub.
  Bound the loop, so that no changed operator makes it endless.
  Since then each test process of the gate has a memory limit (`mutants_memory_mib` in `scripts/check.sh`).
- **The mutants gate runs only the tests of the changed crate** (`test_workspace = false`). A test in `fc-core` does not
  catch a mutant in `fc-domain`. #147 lost a round to that.
- **Push only a head whose local checks have finished.** #141 went red on clippy, because the push came before the local
  clippy had ended.
- **A local mutants run on a busy machine proves less than CI.** A timeout can look like a catch. CI decides.
- **When two pull requests are to land together, build and test their merge first.** On 2026-12-23 the queue threw one out,
  because a new test of the other called a helper with its old arguments.
- **Count coverage on the commit.** The gate compares the base with HEAD, so a run before the commit measures the parent.
- **Build the workspace before the `daemon_e2e` tests** (`cargo test --workspace --no-run`). With a cold build they time out.
- **`/tmp` is memory here.** Set `TMPDIR=~/.cache/factory-core-tmp` for mutants, and keep clones and build trees out of `/tmp`.
- **A new test takes less than 15 s**, else the mutants gate cannot prove its catches.
- **One large push at a time while something is in the merge queue.** GitHub gives between 20 and 60 runners at once. On 2026-12-25 #151
  left the queue with `checks_timed_out`, because the shards of other pull requests had them all.
- **Start a nightly run by hand with `gh workflow run nightly.yml`.** A rerun of an old run tests its old commit.
- **Build output fills the disk.** One worktree reached 113 GB, and the disk was 87 % full on 2026-12-26. Remove the `target`
  of a worktree when its part has landed.

## Open

### Questions for the user

Each has a default that is in use until the user answers. Only 23 blocks a part of the build. Where the last column
says "keep", the driver recommends the default. Ask 1 to 7 and 23 first.

| # | question | the default in use | recommendation |
|---|---|---|---|
| 1 | May the factory act on its own recommendations that are easy to undo, and from when? | no. `DEFAULTS_APPLY` is `false`, and each decision waits for a person | **yes, after U5, U6 and U8 of unit 11.** Then each one can be taken back with one command |
| 2 | May it also do so for a task that was redesigned once already? ([flow 2 §14](docs/flows/flow-02-decisions.md#14-open-questions)) The rule that the user confirmed says yes | nothing applies by itself, by question 1 | **no.** Two plans failed, so a person looks at it. Settle this before the yes to question 1 is built |
| 3 | May a new recommendation of the factory close a pull request that has a person's own commit? | nothing applies by itself, by question 1 | **no.** The decision then waits for a person. A person's own answer still closes it |
| 4 | Does a STOP on one machine (a host tag) also hold repairs? A hard one does since 2026-12-25 | a repair avoids a stopped host while another can take it, and else runs there (F4-J80) | **yes, hold them.** The purpose of that STOP is to free the machine |
| 5 | After a restore, may the factory start work by itself? | not built. A restored store cannot boot before R8 | **no.** It holds every launch until the user confirms, because a STOP that was set after the dump is lost with it |
| 6 | Where do the dumps go? | no folder is set. The command of #169 refuses to run without one | **a folder of its own inside the user's Windows profile that OneDrive does not sync.** Other folders on that drive can be read by every account of the machine |
| 7 | May a `research` task read the web? | no (F5-J150) | keep. The other choice is a list of domains that only the user sets |
| 8 | May the factory repair a rejected pull request by itself, at most 3 times, ahead of other work and past the pacing? Asked on 2026-12-24. The driver's log has no answer | yes, since #147. `core stop set --scope repairs` stops it | keep |
| 9 | Does a task stop by itself after many handovers? ([flow 5](docs/flows/flow-05-jobs-and-runtimes.md#12-open-questions)) | no. An alert comes at the fifth | keep |
| 10 | May a brief over 256,000 bytes be refused? J13, which the user confirmed, says that an over-long brief is no refusal | it is refused, since #128 | keep. A daemon cannot read such a prompt |
| 11 | How much of a fresh usage window may be spent at once? ([flow 4](docs/flows/flow-04-scheduling.md#open-questions), as are 12 to 14) | the pacing line starts at 40 % for 5 h and 20 % for the week | keep, and measure |
| 12 | May the driver drop a task? | yes, and the user too | keep |
| 13 | Must a STOP be able to end on a condition? | no, it ends at a time or when the user clears it | keep |
| 14 | May a task that the driver marks P0 use the usage reserve? | yes | keep |
| 15 | Which model reviews? ([flow 6](docs/flows/flow-06-landing.md#open-questions), as are 16 and 17) | `opus` | keep |
| 16 | May anybody overrule a wrong `block`? | no | keep |
| 17 | How does the user tell the core that a repo no longer requires `review`? | no command does it, and the core goes on asking for its verdict | keep |
| 18 | After a kill that an online host never answers, does the core give the room up without the host's word? ([flow 5 §7.7](docs/flows/flow-05-jobs-and-runtimes.md#77-a-kill-that-no-host-answers)) | no | keep |
| 19 | Which push service and which outside check tell the user that the machine is off? ([flow 8](docs/flows/flow-08-recovery.md#open-questions), as is 20) | none. The user is looking into it | needs the user |
| 20 | Who starts the driver when its session has ended? | the user | keep |
| 21 | Three smaller ones in [flow 11](docs/flows/flow-11-generators-goals.md#open-questions): the time of the quality review, a goal that is built already, and known faults at the end of a milestone | as written there | keep |
| 22 | Is the release run (unit 15) built directly after goals? Until it exists no milestone can end, so only the first one is ever worked on ([flow 11 §8.1](docs/flows/flow-11-generators-goals.md#81-states)) | yes | **yes** |
| 23 | May the build of the page use a package with the licence MPL-2.0? `vite` needs `lightningcss`, which has it. It runs at build time, and no line of it reaches the page. `deny.toml` leaves a new licence to the operator | **no. The page itself is not built before the yes**, only the core's side of it | **yes, for that package alone** |
| 24 | How does the user log in on the page, where no traefik is? | not built. Planned: `core page` prints a link that works once, and the browser never gets the user's token | keep. The other ways are to paste the token into the page, or no login |
| 25 | Does the page show the Markdown of a worker as plain text? | not built. Planned: yes. No link can be clicked and no picture is loaded | keep |
| 26 | Does the build of the page do without ESLint, which brings 104 packages? | not built. Planned: yes, with a strict type check and a small check of our own that refuses `{@html}` | keep |
| 27 | Does the page show a task with its decisions, but no queue and no status? | not built. Planned: yes. The rest stays in the CLI | keep |

**Decided:** a hard STOP holds every launch, repairs too (2026-12-25, under [Decided](#decided)).

**Two choices of `plan-recovery.md` come later,** with the parts that need them: a copy of `core.toml` beside the dump, without the
database URL and without any key (recommended: yes), and a surgery while factory-core is not an enrolled repo (recommended: refuse it.
Built so in R4, in one place, `surgeries::bug_repo`).

**Five readings change something that the user confirmed, and wait for a yes** (2026-12-22,
`docs/07-open-questions.md`, "The second review of pull request 23"):

- a hold follows its dropped trigger where it can (F2-J9 on J20);
- a `done` trigger releases its hold with a new draft only when it did its work (F2-J9 on §1.7);
- "Most blocking" puts the decisions that hold the current milestone before the count of waiting rows (F2-J14 on F2-Q6);
- a goal whose exit check passes does not close while it waits for a decision (F11-J32 on round 7);
- a dep on a `done` row of a replaced ruling is not met (F4-J19 on §1.9).

**Only the user can do these:** create the GitHub App ("Tell me when you need the GitHub App, and give me the exact
steps"), allow the usage-limit run J90 ("Ask me before running it"), set or clear a STOP, and take the root and
Windows steps of unit 16.

### Other open points

- **The register of judgments** is [docs/07-open-questions.md](docs/07-open-questions.md) (J1 to J133) and the list at the
  end of each flow. A judgment is a default, not a decision. Not confirmed yet: J42, J68, J69, J71 to J76, J78 to J115,
  J118 to J133, and most of the numbered judgments of the flows.
- **Two readings of the user's answers stay judgments:** every `fundamental` decision is the user's (F2-J18), and the driver sets
  no STOP (F4-J21).
- **The additions of the MWE to flows 1, 5 and 6** follow from the four approved flows. The signoff did not name them.

### Leftovers of the skeleton setup

The checklist is in [docs/04-strategy.md](docs/04-strategy.md#skeleton-specification) (J92). Items 1, 2, 6 and 8 were
verified on 2026-12-20. The rest:

| item | state |
|---|---|
| 3 GitHub App | not created. The runs use the `dev` credential mode (J105) with the user's `gh` token. Whether the App's permissions suffice (J95) is not verified |
| 4 Postgres backup | partly done. `factory-core dump` makes a dump and removes its own old ones ([flow 8 §9](docs/flows/flow-08-recovery.md#9-backup-and-restore-mwe)). `factory-core restore` makes a new database of one, and no core boots on that yet. No timer runs the dump, and the user has not chosen the folder. The local runs have no dump (J64). Part of unit 16 |
| 5 TLS route | only TLS on `127.0.0.1` with the development CA. No traefik route |
| 7 usage probe | verified, but for one question: whether an idle refresh sees usage that was spent elsewhere. The probe's folder must be outside a git repository |
| 9 token expiry | not tested. The `dev` token does not expire, and the 1 h limit is for the App |
| 10 usage-limit hit | not done (G33, J90). Needs the user's yes |

The [run record](docs/skeleton-run-2026-12-20.md#open-items) has a few smaller items. That commits carry the user's git
identity belongs to unit 16.

## Pending work

1. **Build the MWE** by the plan below, in [this order](#the-order).
2. **Take the leftovers of the skeleton setup**, above.
3. **Operate the MWE** as its user until the handover
   ([Driver](docs/06-building-blocks.md#driver-bootstrap-operator)).

### The MWE build plan

Each unit is one or a few small pull requests, and each leaves `master` working. A unit starts when the units that it
needs have merged. The units that are done are in the table [above](#done).

| # | unit | builds | needs |
|---|---|---|---|
| 11 | `replace-ruling` | flow 2 §7: replacing a ruling, with a random-walk test, and its edges in flow 4 §2. What becomes of the tasks, edges and holds of an old option is built, with its undo and the copies of its work. Nothing can replace a ruling yet | in work |
| 12 | `goals` | flow 11 §6 to §8: goals, milestones, the planner, the exit check; in flow 4 the milestone filter, the milestone and goal keys of the order, and the refusal and the alert of F4-J22. An exit check that asks a question on every run needs a cap. The state has goals, and no command makes one yet | in work |
| 13 | `ingest` | flow 11 §5, and its research rows in the test of F4-J22 | 11, 12 |
| 14 | `generators` | flow 11 §2 to §4: the planner's survey, the quality review, duplicates; in flow 4 generated rows and security severity in the order, `match-held`, and the generator facts of a shortage | 12, 13 |
| 15 | `release-run` | flow 11 §8, and the release workflow of factory-core; its release rows in the order of flow 4 and in the test of F4-J22; the second wait of issue 32 | 12 |
| 16 | `recovery` | flow 8: the crash-loop guard, service units, surgery, backup and restore. The wait for Postgres, the clock gap, `factory-core dump`, the refusal of a newer schema, the lock of one core for one database, `factory-core restore`, the record of a surgery, the commands that need one, and the marker of a crash loop are built. The boot on a restored database is not. The service units need root, and the boot task, `.wslconfig` and the power setting are on the Windows side: the user runs those steps | in work |
| 17 | `decision-page` | the minimal decision page in SvelteKit (flow 2 §12). The door in the core and the commands as JSON are built. After them: the reads as JSON, the login, and then the page, which waits for question 23 | in work |
| 18 | `state-size` | issue 10: the cost of a pass and of a write | 7 |
| 19 | `direct-merge` | issue 9: a repo without a merge queue. Factory-core has one, so this comes last | 8 |

Units 18 and 19 need nothing that is still open, so they can fill a free slot. The first work after the MWE is a
separate OS user for the workers (the user's answer to question 1 of
[flow 6](docs/flows/flow-06-landing.md#open-questions)).

**Milestones for the user's reports:** a task that the factory reviews and lands by itself (unit 8, done), a red pull
request that it repairs by itself (9, done and not seen live), a question that it answers or brings to the
driver (10, on `master` and not seen live), a goal that it plans, builds and closes (12).

#### Unit 8, in order

The test groups of [flow 6 §3.5](docs/flows/flow-06-landing.md#35-tests-that-the-code-must-have-mwe) go by the numbers of
this list. The rows are in build order: 10 came before 9, so that the core never armed on a forged status. All have
merged.

| number | what it built | merged as |
|---|---|---|
| 1 | the judged commit comes from GitHub, no empty diff, a time limit | #45 |
| 2, 3 | the rejects that count, and the cancel | #73 |
| 4 | the cleanup of a judged directory | #63 |
| 6 | `judgment.recorded`, with limits on findings and texts | #53 |
| 5 | reviews in `core status`, and `core judgment show` | #76 |
| 7 | the GitHub calls: read and post a status, close a pull request | #61 |
| 8 | the posted status | #67 |
| 10 | green and red from the core's own verdict, and `review-mismatch` | #81 |
| 9 | the rule that creates the job | #84 |
| 11 | the last verdict and the task as files for the next review | #95 |
| 12 | closing the pull request of a row that ended | #126 |
| 13 | the proof: the live run and the fault suite | #98 has the record, #132 the suite |

## Working agreement (2026-12-13, after user feedback)

The user flagged that design proposals kept needing their steer ("having to steer
nearly every question does not give me a lot of confidence for the things you
decided you were sure about"). Rules adopted as a result:

- **Three labels for every decision.** `verified` (the evidence settles it — cite
  the trap / T-id / lessons section), `confirmed` (the user decided it — cite the
  card/date), `judgment` (my inference, not settled by evidence or by the user —
  flagged inline, collected in a register, brought to the user in batches; never
  presented as settled). A judgment is a proposal, not a decision.
- **Verify before asking.** Questions the evidence can settle (like what `parked`
  meant in the experiment), verify against the artifacts; don't ask.
- **One huge doc is not the way** (user): the design must split into per-topic
  docs so each can carry proper detail. Arc42 is the inspiration for the formal
  pass later ("Arc42 could be an inspiration when we formalise the design later").

## Decided

- **2026-12-13** — The orchestrator fully goes away, replaced by a deterministic
  core in a new repo, `factory-core`.
- **2026-12-13** — The LLM's role is short judgment jobs (worker, fixer,
  investigator, decision-drafter, steward, retro), not a persistent orchestrator
  session.
- **2026-12-13** — Principles agreed (`DESIGN.md` §0): opinionated within limits;
  deterministic where it matters; resilient including power loss; decisions gate
  work but the loop never stalls.
- **2026-12-13** — §1 review outcomes (user): priority gains a **P0 emergency
  tier** (§1.5); "standing orders" is **dissolved** into single-purpose knobs plus
  two default modes — **hands-off** and **fill-to-cap** — with the new principle
  that every knob has exactly one purpose (§1.6, §0.7); **generators** (§1.17) and
  **milestones** (§1.18) are first-class: as long as nothing blocks the run, the
  factory never stops, and an empty queue produces work instead of idling; model
  tiers are **mechanical / standard / complex / frontier** (top is Fable, not
  Opus) (§1.10); a runtime that cannot count turns is budgeted on tokens only
  (§1.11); §1.3/§1.14 defaults confirmed, with a requirement that the UI make
  every knob's value and its effect on state visible (§1.6).
- **2026-12-13** — §1 review round 2 (user): generators are **config, not code**
  (the config shape is settled when §2 flow 11 is drawn); milestones are a
  **linear sequence** with optional cosmetic grouping and auto-proceed conditions
  (`release` / `hard-stop` / `continue`), tasks declaring no milestone form the
  **immediate tier** sorting first after P0, with a migration rule at import;
  tier → model mapping is **user-managed runtime config** that can evolve (Fable
  is an Anthropic model tier above Opus). **§1 is final** — no open questions
  remain.
- **2026-12-13** — Flow 5 (jobs/agents) is **not pinned to claude**: hybrid
  remote/local agent runtimes are wanted; the job runner talks to a runtime
  interface.
- **2026-12-13** — Design-first: no implementation until §1 and §2 are drawn and
  reviewed.
- **2026-12-19** — **Validation of the research artifacts** (see
  `PuddleDarkFactory/07-validation-2026-12-19.md`): the experiment did not end
  12-12 (weekly-limit stop, restarted 12-16, v0.3.0 on 12-18); dominant downtime
  cause is usage exhaustion + no restart after reset, not session death;
  RADIUS_BUDGET 12, LOAD_BAND 70–85, BATCH 6, SCRATCH_CAP_GB 150 and
  `weekly_ignore` in §1.3/§1.4/§1.6 were copied from stale docs and are wrong
  vs. the code at HEAD (verified: file-level overlap + per-area cap 2; host load
  ignored since 11-25; scratch 300/450 GB; weekly pacing on since D-418).
  User answers (confirmed, via cards):
  - **Usage: pace + reserve.** Pace across the window from burn rate, and hold
    back a fixed share for the user's own interactive use and P0 fixers. Limit
    hit → read the reset time, resume automatically. `weekly_ignore` dropped.
  - **Hands-off stays permanent.** No present/away switch; reversible decisions
    always default and log; the user corrects afterwards.
  - **Core host: a separate small always-on VM/cloud box.** Connections to
    remote workspaces/hosts are configurable and **tag-based, dynamic** — hosts
    register with tags, tasks declare the tags they need (this replaces the
    hard-coded slot classes of §1.3).
  - **Host admission: resource reservation is the direction, not settled.**
    User: per-task load is hard to estimate; reservations sound best but need a
    hard look, since the core now owns resources. Open design item.
  Second round (same day):
  - **Reservation size: measured per task class.** The core records each run's
    peak cores/RAM/disk on its host; reservation = p90 per task class/tag set,
    conservative default until ~5 samples. No LLM estimates in admission.
  - **Relaunch cap: classify, then route.** At RELAUNCH_MAX an investigator job
    classifies the deaths: infrastructure causes (network, host, usage limit)
    requeue with backoff and don't count; task-caused deaths escalate to a
    redesign decision + follow-up task carrying context. Replaces
    blocked/drop-only for this case.
  - **Generated and harvest tasks must target a milestone** (default: the
    active one); the core refuses them otherwise. "Immediate" is therefore only
    reachable by user, alert and decision sources, and by follow-ups of
    immediate parents. (Round 4: harvest is not a generator; follow-ups come from
    typed results and inherit the parent's milestone, judgment J10. **Round 7
    revises this:** a generated row links a goal — and so its milestone — or is
    upkeep with no goal, sorting in the generator filler band.)
  - **Cutover: shadow mode first.** The core reads the live workspace (board,
    trail, GitHub) and computes launch/merge/flag outputs each tick without
    acting, diffed against what the orchestrator did; cut over once the
    differences are explained. Replaces build stage A's "import frozen state".
    *Superseded 2026-12-19 (gap closing batch 5, G32): shadow mode dropped;
    import the open state, then cut over once.*
  Third round (same day):
  - **Reserve = fixed % per window** (a knob, e.g. 15 % of each 5 h and 7 d
    window) usable only by P0 fixers and the user's own use. Exact value open.
  - **Outward actions the factory may take alone:** tag + build releases up to
    the release-environment approval (incl. patch retries); repo settings
    (rulesets, variables, workflow permissions) on its own repos; **creating new
    repos**; scaling up **free** resources (open-source free tiers). **Paid
    resources are never autonomous**; any other outward action is a decision.
  - **Upstream work becomes a first-class subsystem** (user idea, not designed):
    a part of the factory that tracks forks of dependencies, links upstream
    issues to local patches, and monitors upstream for updates. Whether filing
    upstream issues/PRs is autonomous is not yet settled.
  - **Briefs live in the core store.** Workers update their brief through a
    core API/tool; git holds only code; workers push only PR branches.
  - **STOP forms: hard STOP and scoped STOP** (one host tag, area or task class,
    e.g. the Windows host when the user wants to use it). Time-boxed wind-downs
    are dropped: they existed because the factory ran on the user's desktop;
    on a server with the web UI behind the user's internal traefik that need
    disappears.
- **2026-12-19 — Round 4 (judgment audit), user answers, confirmed:**
  - **A. `blocked` = typed exits.** Dependency and decision waits are not
    `blocked`; they are computed waits (§1.9) that release automatically.
    `blocked` exists only for holds carrying a reason type, each with a defined
    exit: relaunch cap → investigator route; not reproducible → reopens on the
    next failure; duplicate → closed as duplicate (terminal). A stale-blocked
    check surfaces rows whose exit has not fired (threshold = judgment, proposed
    STALE_BLOCKED_H 72 h). User drop stays available. Supersedes 12-13 Q3
    "drop-only". Evidence: 123 ever-blocked rows — ~65 % dep/decision waits
    resumed in place, ~21 % worker deaths finished by a follow-up row (original
    closed done), 2 at the relaunch cap (T-2632, T-3620), 33 zombies at HEAD, no
    script ever unblocked a row (`find-dead.sh:138`). Closes G15.
  - **B. `parked` removed** (J1): folded into `paused` + the follow-up-task rule
    (8 rows ever parked, 5 still parked, T-157 since 10-07).
  - **C. Generators** (J4): enabled by default = planner, quality review,
    security review, e2e-test growth. **Follow-up harvest is not a generator**
    ("Tasks being created from followups in task results is one of the normal
    ways tasks are created"): follow-ups come from a structured field in a job's
    typed result. The must-target-a-milestone rule applies to generator output;
    a follow-up inherits its parent's milestone (judgment, reversible default).
  - **D. Milestone migration at import** (J6): deterministic rules (markers,
    `cockpit/roadmap.py` plan tables, decision-driven labels), then an
    unassigned list in the UI for bulk assignment; unassigned tasks are not
    launched. Replaces "planner proposes + user confirms".
  - **E. §1.8 irreversible list:** "new public repos" removed (round 3 lets the
    factory create repos); "paid resources" added; "credentials" kept as
    judgment.
  - Classified from the evidence (no question needed): J2, J5, J7, J8, J9, J13
    (verified, in part), J15 (verified scale); J10–J14, J16, J17 are reversible
    judgments applied as defaults (`docs/07-open-questions.md`).

- **2026-12-19** — **Forks decided (round 5, user via cards):**
  - **D-f1 state store: Postgres** (on the core VM or managed), not SQLite.
    *Location superseded 2026-12-19 (batch 5, G16): Postgres on the user's NAS
    or existing server; the core VM stays stateless.*
    The core is its only writer; no state in git follows from the multi-writer
    evidence (judgment, consistent with G11).
  - **D-f2 action layer: reimplement everything** in the core's codebase. The
    experiment's scripts are reference material; their tests and the incidents
    behind them become the core's regression tests. The script-coupling evidence
    stays in `docs/decisions/D-f2-action-layer.md` as the porting map.
  - **Host link: a host agent daemon** on each work host: registers with the
    core (tags, resources), pulls jobs, runs the runtime in its own process
    group, streams events and resource samples, reports deaths; no inbound
    ports on hosts; survives core restarts.
  - **D-rt v1 runtimes: `claude -p`; plus a local-model runtime on the Windows
    desktop** (the user runs a Qwen inference server natively on Windows). How
    that runtime is shaped is **not decided**: it waits on the setup survey
    (G18); no harness, pairing or job-kind mapping is concluded. Mistral Vibe
    and remote managed agents are not in v1.

- **2026-12-19** — **Local-model runtime (round 6, user via cards, after the setup
  survey).** Survey facts (verified, read-only, `C:\Github\localai-ui`): llama.cpp
  `llama-server` (CUDA, native Windows) serving Qwen4-35B-A3B (UD-IQ4_XS, ~32 GB,
  experts in RAM), `127.0.0.1:8080`, OpenAI-compatible with tool calling
  (`--jinja`), 256k context in **one slot** (one request at a time), ~60–87 tok/s,
  no API key, started by hand (`start-workbench.cmd`), RTX 4070 Ti SUPER 16 GB
  shared with desktop use; OpenCode already drives it.
  - **Harness: OpenCode**, run headless by the desktop's host agent daemon against
    the local server (confirmed). The server stays bound to localhost.
  - **Tier:** the user wants it to handle `standard` too, **but only after
    testing**. User idea: a **comparison mode** that runs one task on two
    runners at the same time, with a higher-tier judge comparing the results
    (confirmed concept; mechanics open, G19). No default tier mapping to the
    local model is concluded yet.
  - **Availability:** used **only when the user has started the server**; the
    factory never starts it. The factory must handle a **sudden drop** (the user
    stops the server mid-job) without damage (confirmed). Mechanism open (G18).
  Round 6b (same day):
  - **Comparison outcome:** the judge's pick lands, **or the judge blocks both**
    (confirmed). What follows a double block is open (G19).
  - **Comparison sampling: opt-in per job kind.** The user enables comparison
    for a job kind plus a candidate model in the UI. A configurable share of
    those jobs is compared until the rotation rule has enough samples (5 per
    cell), then the factory reports (confirmed).
  - **Sudden drop of the local server:** an infrastructure death that does not
    count against the relaunch cap. The job is relaunched fresh from its brief
    on the next available runner of the same tier, with the worktree state
    recorded in the brief (confirmed).

- **2026-12-19** — **Goals (round 7, user via cards; the user's idea:
  "goals/features").** A new first-class concept, `docs/05-glossary.md` §1.19:
  a milestone consists of goals; a task links to a goal; the goal closes when
  its last task finishes and its exit check passes. Confirmed:
  1. **Close rule**, in the user's words: "Last task -> static exit check (can be
     quite complex like a lookup on git or codecoverage) OR agent exit check".
     A static check is deterministic; an agent exit check is a judgment job with
     a typed pass/fail result. **Not decided:** what a failed check does (G20;
     proposal J27, not applied) and whether a goal may have no check (G21).
  2. **Goal is optional for a task.** Feature work links a goal and derives its
     milestone from it; operations work (CI, flakes, red develop, fixers,
     Dependabot, factory upkeep) links no goal and lives in P0 / the immediate
     tier ("upkeep lane"). Generator output links the goal it concerns, or none.
     This **revises** the round-2/round-4 rule "generated tasks must target a
     milestone": a generated row links a goal (→ milestone) or is upkeep with no
     goal in the generator filler band (J19).
  3. **Goals cite spec requirement ids** (`docs/arch/spec/*.md` in
     puddle-workspace, 768 ids such as `PX-12`); when a goal closes the core
     marks them built — a generated status, never hand-edited; spec drift
     becomes a computed check.
  4. **Who creates goals**, in the user's words: "Both, with an option for
     ingesting new input that gets put as a goal" — the user and the planner,
     plus an **ingest** path (new input such as the user's feedback documents →
     goals). The answer was given against an option labelled "Both, with
     approval"; whether planner/ingested goals need approval is **not**
     restated and stays open (G22).
  Evidence (verified, workspace HEAD `27b7887b1`, survey 2026-12-19): no goal or
  feature unit existed — nearest were MWE phases W1–W10, roadmap rows without
  ids, and spec sections with hand-edited `Status:` (162 built / 15 designed /
  23 partly built); rows cited spec ids only in prose (265 of 3,669 rows; 300 of
  768 ids ever cited, up to 8 rows per id); done drifted (~6 spec-drift sweeps,
  `spec-claims.py` T-3004, phases "built, exit check pending" for weeks,
  duplicate ids UI-145 ×3); ~29 rows rebuilt merged work; operations work
  ≈ 44 % of rows. New judgments J26–J34 (J27 a proposal only); new gaps G20–G25.

- **2026-12-19** — **Goals, round 7b (user via cards):**
  - **Failed exit check → the planner re-plans the goal** (confirmed). The goal
    goes back to the planner, which reads the failure and proposes the missing
    tasks. This supersedes the J27 proposal.
  - **Regression of a closed goal → a fix task; the goal stays closed**
    (confirmed). A regression (a late red on one of its PRs, or its static check
    failing again on develop) is operations work: a P0/P1 fix task in the upkeep
    lane, linked to the goal for traceability. The goal and its spec ids' built
    status reopen only if the fix fails to restore the exit check.
  - **Prefer started goals** (confirmed). Within the milestone band, tasks of
    goals already in progress sort before tasks of goals not yet started. A knob
    caps how many goals may be in progress at once; it defaults to unlimited
    until measured.
  - **Ingest flow** (confirmed, user's words): "if its 100% clear just do it
    (most items do NOT fall into this category), if its not clear, research and
    if multiple solutions are possible make a decision (this is where most ingest
    flows should end up, with the decisions following the normal reversibility
    rules)". So ingested input becomes a goal directly only when it is clear;
    otherwise it goes to a research task, and that task may create a decision
    under the normal reversibility rules (§1.8).
  - **Approval of planner-proposed goals: still open.** The user first wants to
    know what a "designed" spec item actually is; that is being researched (G22).

- **2026-12-19** — **Round 8 (challenges to earlier answers, user via cards):**
  - **Builder:** factory-core is built by the user with interactive agent
    sessions in its own repo, outside the puddle factory; the puddle factory
    keeps running unchanged until shadow mode proves the core (confirmed).
    *The shadow-mode part is superseded 2026-12-19 (batch 5, G32): a single
    cutover after importing the open state.*
  - **Upkeep vs features:** user: "if its broken... that has priority over new
    feature work" (confirmed principle). Open: "broken" is not the same as
    operations work. Improvements, Dependabot bumps and review findings are
    not broken. A deterministic definition is needed (G26).
  - **Agent exit checks:** a goal closed by an agent check marks its spec ids
    **judged built**, recorded with the judge's evidence and kept distinct from
    **verified built** (static check). A later static check can upgrade the status
    (confirmed).
  - **Defaults on reversible decisions:** user's first thought: "The proposed
    default for tasks that are somewhat easy to undo should just be implemented
    straight away, no waiting 24 hours". This contradicts J21 (DEFAULT_AFTER_H
    24 h, a judgment added 2026-12-19), which itself contradicted §1.8, where
    the default applies with no wait. J21 is withdrawn. The user flagged a
    deeper problem as needing careful thought: a decision that blocks much work
    is higher priority, but once work builds on its default it becomes harder
    to undo. Reversibility decays as dependents accumulate (G27, open).
  - **Evidence (verified, workspace `cf1f06efc`):** what a "designed" spec item
    is. README: "decided, not built", written as if built. Only 6 real
    designed sections, 1 `(designed)` id (AT-57), and 27 `Not built yet` claims
    naming 31 ids. Most come from the 2026-10-08 backfill, in which Sonnet
    workers turned D-entries (often "rec" answers) into spec text. Some are
    buildable as written (AT-57, CD-104); others are thin or undecided (R-48:
    "flow, model and placement are undecided"; periodic trim, whose thresholds
    planner T-3634 had to invent). Most unbuilt items are paused or parked by
    the user. Planners T-3634, T-3667 and T-3691: "the spec yields almost
    nothing buildable now". The user's feedback (`work/Q&A/2026-12-08-v0.1-feedback.md`,
    `notesPuddle.txt`) went directly to rows plus decisions, never into the spec.
    `(withdrawn: …)` was never used; dropped ids were deleted.

- **2026-12-19** — **Round 8b (user via cards):**
  - **"Broken" and small work outrank goal work** (confirmed). The tasks that
    outrank goal work are:
    - failing signals: red develop, red or conflicting PRs, flaky tests, a
      regressed exit check, a failing health probe;
    - security findings;
    - **small work**: a Dependabot patch or minor bump, or a task whose class
      has a measured median run time under a knob and touches one area.
      Major-version bumps are not small.
    Other upkeep sorts by priority together with goal work (resolves G26 apart
    from the knob value).
  - **Planner-proposed goals follow the ingest flow** (confirmed): clear and not
    paused or parked by the user → goal; unclear → research → decision.
  - **Reversibility decay guard: flag at threshold** (confirmed). The core counts
    the merged tasks built on each defaulted decision. Once an unreviewed
    default passes N (a knob), it moves to the top of the user's list as
    "getting expensive to undo". Nothing pauses (G27 resolved apart from N).
  - **Self-improvement: the user's idea is a "factory-factory"**, a factory whose
    product is factory-core, which the puddle factory can give input to. It is
    under analysis (G28) and not decided.
  - **Factory-factory (round 8c):** **two core instances on pinned versions**
    (confirmed). The factory-factory is a separate instance with its own state
    DB that works on the factory-core repo and never runs the code it changes.
    Its own upgrade is a deliberate step the user approves. New versions
    reach the running factories through a **release gate** (confirmed). The
    canary mechanism is unclear to the user and open (G29). **Usage: the two
    factories "should be unaware of each other"** (user). Open conflict: they
    share one account's windows (G30).
  - **Round 8d:**
    - **Canary v1: "replayable, build the diff later"** (confirmed). v1 ships
      regression tests (incidents as tests), the release gate and one-step
      rollback. The core must be a **pure function of recorded events**, so a
      replay diff can be added later (G29 resolved apart from the later tool).
    - **Usage across instances: account-level pacing** (confirmed). Each
      factory paces on the account-wide usage and is unaware of the other.
      Accepted risk: overshoot or oscillation, because both react to the same
      numbers. Mitigation (judgment): conservative, damped pacing per instance.
      Still open: where each instance gets account usage on a separate VM
      (G5; a usage broker was offered and declined).

- **2026-12-19** — **Round 9 (user via cards):**
  - **No ad-hoc tier.** User: "There was talk about a maintenance lane for
    those unlinked tasks? Non-maintenance tasks that pop up and should be fixed
    before the next milestone should be a goal i think". Tasks without a goal
    go in the maintenance lane (the former upkeep lane). Inside it, broken work,
    high-severity security findings and small work outrank goal work, and the
    rest sorts by priority alongside goal work. Any non-maintenance work,
    including the user's own requests, becomes a goal, or joins one, in the
    current or next milestone. This resolves J39: the immediate tier is removed
    (confirmed, user hedged "i think").
  - **Security: severity decides** (confirmed). A finding with a failing signal
    or high/critical severity outranks goal work; low and medium generated
    findings stay in the filler band.
  - **Handover idea (user, not decided):** "It would be fun if we can have a MWE
    working on the full fleshing out of the factory instead... but idk if thats
    realistic". That is a self-hosting minimal factory-core, built by the user,
    which then builds the rest of itself as the factory-factory. Under analysis
    (G28).

- **2026-12-19** — **Round 10 (user via cards, after research).**
  - **Research results** (verified, docs cited in the session): **`claude -p`**
    supports the job contract natively:
    - `--json-schema` gives a typed result in `structured_output`;
    - `--output-format stream-json` carries `num_turns`, `usage` and
      `total_cost_usd` (the cost is a client estimate);
    - `--max-turns` and `--max-budget-usd` cap a run;
    - `--mcp-config --strict-mcp-config` and `--permission-mode dontAsk` let
      it run unattended;
    - usage-limit messages carry the reset time;
    - SIGTERM exits 143.

    Not documented: the exit code for a usage stop, and any headless usage API.
    **OpenCode** is driven through its server API (session prompt, wait,
    message read, interrupt). A typed result goes through an MCP `submit_result`
    tool. The local Qwen model has known tool-call parsing failures in
    llama.cpp, so a run with no typed result counts as a failure.
    **Terms:** subscription OAuth is "designed to support ordinary use of Claude
    Code"; services built on it "should use API key authentication".
  - **Auth: stay on subscription** (confirmed, user). This is an accepted risk:
    the terms point to API keys for services. The 5 h / 7 d pacing design stays.
  - **Design split: mix** (confirmed). Flows 2, 4, 5, 6, 8 (minimal) and 11
    (goals and ingest) are drawn with the user. The self-hosting factory drafts
    flows 3, 7, 9 and 10 through research and decisions, and no agent-drafted
    design is applied before the user reviews it. Evidence: architecture and
    process recommendations were taken 6 % of the time in the experiment and
    45 % in this session's rounds.
  - **Rollout:** the factory-factory **auto-deploys its own versions** with
    automatic rollback. A version reaches the puddle factory only through the
    **release gate with the user's approval** (confirmed).
  - **MWE vs v1 judgment (Fable, 2026-12-19, judgment).** The MWE is about
    15–20k lines including tests (30–45 PR-sized units). v1 is about 55–75k lines
    (120–200 units). User time for the MWE: about 6–12 h of design, 10–20 h of
    review and 4–8 h of setup. Top risks:
    1. unattended `claude -p` on a subscription;
    2. crash consistency between core, daemon and GitHub (needs fault-injection
       tests);
    3. undrawn flows;
    4. the build-order contradiction.
    Proposed MWE cuts: fixed concurrency instead of reservations; no job
    adoption (kill and relaunch fresh); goals typed in rather than ingested;
    daemon on the core host at first; a single fixer round.
  - **Round 11 (user via cards):**
    - **First milestone: walking skeleton** (confirmed). One hand-inserted task
      goes host daemon → `claude -p` with a typed result → PR → green CI →
      merge. Every input is recorded as an event. A `kill -9` mid-job causes
      no duplicate dispatch or merge. Replay reproduces the state. One
      deliberate usage-limit hit captures the real error shape. After that:
      the cut-down MWE, then self-hosting.
    - **Build order: MWE first, shadow last** (confirmed). Skeleton → MWE →
      self-hosting factory-factory builds the rest → shadow mode against
      puddle → puddle cutover through the release gate. This supersedes stage A
      of `04-strategy.md`. *The shadow step is superseded 2026-12-19 (batch 5,
      G32): import the open state, then cut over once.*
    - **Implementation language: Rust** (confirmed).
    - **Quota during the build:** user: "Puddle development is not even running
      right now (just a one off security review today)". There is no contention
      with the puddle factory now. Open follow-up: shadow mode needs puddle
      activity to compare against, so it needs either a running puddle factory
      or a replay of the experiment's recorded trail and git history (G32).

- **2026-12-19** — **Round 12 (user via cards):**
  - **The factory-factory upgrades itself automatically** after the regression
    suite, with automatic rollback when health checks fail within N ticks of a
    deploy. Round 10 overrides round 8c (confirmed). The value of N is open
    (G29).
  - **Code gate per build step** (confirmed). This replaces the 12-13 "no
    implementation until all flows are drawn" rule. Each step starts only once
    the flows it needs are drawn and reviewed:
    - the skeleton needs flow 5, a minimal flow 6, the event store and the
      daemon protocol (G17);
    - the MWE needs flows 1, 2, 4, 5, 6, 8 and 11 at minimal scope.
    J53 is now confirmed.
  - **The puddle release gate is the GitHub release-environment approval** on
    the factory-core repo (confirmed). A version is a GitHub release, and
    deploying it to the puddle factory waits on that environment approval
    (G28 narrowed).

- **2026-12-19** — **Round 13: a driver agent for the bootstrap (user's idea,
  user via cards).**
  - **Role: operator** (confirmed). The driver builds the walking skeleton and
    the first MWE in sessions. Once the MWE runs, the driver:
    - feeds goals from the drawn design;
    - watches the MWE and diagnoses stuck work;
    - fixes the core through PRs;
    - prepares design questions for the user.

    **The MWE's loop never depends on it**, and it is never the heartbeat. This
    is the line between it and the experiment's LLM orchestrator.
  - **Rights without asking** (confirmed): merge its own PRs to factory-core
    after CI and the regression suite (auto-deploy and rollback still apply);
    create goals and tasks from reviewed design docs; answer the MWE's
    reversible technical decisions under the normal reversibility rules; tune
    knobs within bounds, logged as events. Design decisions and flows 2, 4, 5,
    6, 8 and 11 stay with the user. No agent-drafted design is applied before
    the user reviews it.
  - **Where: a dedicated local Claude Code session** on the core VM or the
    user's machine, with host access, self-paced (`/loop`). It keeps its state
    in the factory-core repo (STATUS.md handoff), so a fresh session can take
    over after a context reset or death (confirmed).
  - **End: at the factory-factory handover** (confirmed). Once the MWE
    self-hosts reliably, the driver steps back and the factory-factory builds
    the rest to v1. The driver can be summoned again for incidents. The
    handover criterion is open (G35).

- **2026-12-19** — **Web UI framework: Svelte** (confirmed, the user's own note).
  This supersedes J49 (a decision page rendered on the server by the Rust core).
  The UI is therefore a second language (TypeScript or JavaScript) next to the
  Rust core. Open: plain Svelte built to static files and served by the Rust core
  over a JSON API, versus SvelteKit with its own Node server (G37).

- **2026-12-19** — **Gap closing.** The options draft is
  `.drafts/gap-options-2026-12-19.md`; the evidence pack is summarised in
  session.
  - **Closed by confirmed decisions, so no user question was needed:**
    - G5: only P0 may use the reserve (R3).
    - G10: every LLM do-surface item maps to a core action, a job kind, a
      generator or the daemon, or dissolves. The table is in the draft.
    - G11: the core is the only writer, and every git branch has one writer.
    - G30: each instance reads usage from its own daemons.
    - G33: the error shape is captured in the skeleton.
    - `goal_wip`: unlimited (R7b).
    - G28 release builds: a GitHub Actions workflow on factory-core.
  - **Batch 1 (user via cards):**
    - **G1 reserve: 10 % below the stop**, on both windows (confirmed). Non-P0
      work paces up to 80 %, P0 up to 90 %, and the top 10 % is the user's.
    - **G2: one usage pool per runtime** (confirmed). A subscription stop blocks
      only subscription jobs; local Qwen jobs continue. This narrows §1.14's
      global stop.
    - **G3: lease ledger**, with the user's addition: "more explicitly integrated
      with the tasks that spawn the run" (confirmed). Proposed shape, labelled
      judgment: the reservation is part of the task's attempt, keyed by
      (task, attempt). A task shows its expected reservation from creation
      onward, taken from its task class, and shows its binding wait
      ("waiting for 4 cores / 8 GB on tags X"). Measured peaks are recorded on
      the attempt, and the ledger is the set of active attempts' reservations.
    - **MWE: the ledger is built into the MWE** (confirmed). This overrides the
      proposed cut to fixed concurrency (J52 item).

  - **Batch 2 (user via cards):**
    - **G17 transport: a gRPC bidirectional stream** (tonic), one outbound HTTP/2
      stream per daemon, with protobuf messages as the typed, versioned contract
      (confirmed). The user challenged the long-poll draft as "very janky".
      Sequence numbers, acks, a local disk spool and reconnect still apply,
      because any connection can drop. Kill commands arrive instantly. traefik
      needs h2c on the route. *Superseded 2026-12-20 (J91): TLS end to end,
      never plaintext h2c.* The rest of the draft protocol carries over:
      per-host token enrolment, registration with tags, resources and running
      jobs, claim at most once per (job, attempt), daemon-local MCP for
      brief_update and submit_result, re-attach after a core restart, and a
      host silent for 10 min → infrastructure death.
    - **G7: results are repaired inside the live run** (confirmed, refined from
      the user's challenge). Refusal 9 was about resuming long checkpointed
      sessions; fixing a result in the same live run is different. Inside the
      run, `claude -p --json-schema` retries on its own, and OpenCode's
      `submit_result` tool returns the validation errors to the agent, which
      resubmits. If a run still ENDS without a valid result: when the session is
      under a token-threshold knob, the daemon resumes it once with only "submit
      your result: <errors>" and a 3-turn cap. Otherwise, or if that fails, it is
      a death (`invalid-result`) and the task relaunches fresh with the errors as
      a hint. Refusal 9 is narrowed to allow this one bounded resume.
    - **G12 backoff: by cause** (confirmed): usage → the reset time; network →
      5/15/45/120 min, capped at 6 h; lost host or runtime → no timer, eligible
      once one is available again; unknown → the network schedule. Jitter comes
      from the task id. After 5 infrastructure requeues in a row → an alert.
    - **G18: probe every heartbeat** (confirmed). The daemon probes llama-server
      `/health` and may start OpenCode's server, never the model server. One
      runtime slot is in the ledger. On a drop, the work in progress is pushed to
      the PR branch and its sha recorded in the brief; the death is
      infrastructure and does not count. Availability is the budget.

  - **Batch 3 (user via cards):**
    - **G14: escalate on the investigator's verdict, with a count backstop**
      (confirmed). The investigator's typed result is `plan` or `needs-redesign`;
      `needs-redesign` escalates to a redesign decision immediately. Otherwise
      the task escalates after 2 investigator cycles on one task with no merge.
    - **G21: every goal has an exit check** (confirmed). A goal created without
      one gets the default agent check, so its spec ids become "judged built".
    - **G23: a per-check rerun field** (confirmed): `on_merge` or `nightly`
      (default `nightly`), plus an immediate rerun on a late red of the goal's
      PRs. Agent-checked goals are not re-judged on a schedule.
    - **G25: predicates plus repo checks** (confirmed, after the user raised the
      remote-code-execution risk of free command checks). Exit checks use a
      closed set of core predicates: `ci_job_green` on the develop commit,
      `commit_in_branch`, `pr_merged` and `coverage_at_least` from a CI
      artifact, plus `repo_check(name)`. `repo_check` runs a script committed
      under `checks/` in the target repo, which only arrives through a normal PR
      with CI. It runs on a work host in a throwaway develop worktree with no
      secrets, never on the core. A goal can only name a check, never contain
      one. Agent checks run at the complex tier and return evidence for each
      spec id; the core refuses a pass that lacks evidence for any cited id.

  - **Batch 4 (user via cards):**
    - **G31: the lander pre-check refuses a PR that deletes a spec id a goal
      cites** (confirmed). The fixer then marks the id `(withdrawn: …)` instead.
    - **G13: upstream filings get their own UI tab, separate from decisions**
      (confirmed). User: "Upstream filings are a separate tab from the decisions
      (as they have their own flow and semantics). This will allow us to keep it
      separate, while still allowing us to keep track of the changes we apply in
      our forks". The tab links filings to the patches carried in our forks.
      Whether each filing needs the user's approval in that tab is still open.
    - **G28 input path: GitHub issues on factory-core**, read by a generator in
      the factory-factory (confirmed). User conditions:
      - "Quality before opening one needs to be taken into consideration
        though, opening an issue is not just fire and forget". The quality bar
        is still open.
      - "this needs boundary considerations to make sure no auto posts are made
        to other public repos". Autonomous issue posting is limited to repos
        explicitly configured as own. The core refuses any post elsewhere.
    - **G32 / shadow mode: in question** (user). User: "it'd require us to make a
      full interpreter for the orchestrator notes and take into account all the
      faults that slipped in... I'm starting to feel a single cutover with a
      replay of the recorded history would be for the best". Still open:
      replaying the recorded history needs the same interpreter, because board
      rows are prose and the trail is partial.

  - **Batch 5 (user via cards):**
    - **G32 cutover: import the open state, then cut over once** (confirmed).
      Shadow mode and the replay of history are dropped. Open tasks, decisions
      and spec status are mapped by the confirmed rules; anything ambiguous goes
      to the unassigned list. The core is validated by its own regression and
      replay tests. The experiment's history stays a read-only archive. This
      supersedes step 4 (shadow) of `04-strategy.md`.
    - **G13: the user approves each upstream filing** in the upstream tab
      (confirmed). Drafts are linked to the fork patch they concern. Fork
      patches and rebases proceed without approval.
    - **G28 issue bar: evidence + dedupe + cap** (confirmed). A feedback issue
      is opened only from a closed retro or incident finding that cites events
      and metrics. It needs a reproduction or a measured effect and a proposed
      acceptance check. It is checked against open issues first; a duplicate
      only adds evidence to the existing issue. At most N issues per day (knob).
    - **G16: Postgres on the user's NAS or existing server** (confirmed). The
      core VM stays stateless. Open: backups and availability of that server
      against "recovery needs no human step", and whether the factory-factory's
      database lives there too.

  - **Batch 6 (user via cards):**
    - **G16 follow-up: the server's existing backups** (confirmed).
      Verification item, judgment: a snapshot of a running Postgres is
      crash-consistent only if it is atomic (ZFS or btrfs). Otherwise a nightly
      `pg_dump` is needed. The skeleton setup must check this. Both instances use
      separate databases and roles on that server (judgment, reversible default).
    - **G35 handover: a 7-day unattended run** (confirmed). Over 7 consecutive
      days: at least 10 factory-core PRs merged with no human action, at least
      one goal closed by its exit check, at least one usage stop with an
      automatic resume at the reset, and zero driver `unstick` actions. Driver
      bug-fix PRs do not reset the count.
    - **G36: a driver bounds table, and the driver counts as the user**
      (confirmed). Stop, usage, reserve and `release_go` are user-only.
      *`release_go` superseded 2026-12-20 (J70 confirmed): the knob is
      removed; the GitHub environment approval is the only go.* The
      driver has its own token, so its events carry `actor=driver` and a class
      (`tune`, `unstick`, `feed` or `fix`). Its usage counts as the user's own,
      inside the reserve.
    - **G37: SvelteKit with the static adapter in SPA mode** (confirmed). The
      Rust core serves the build output, a typed JSON API and server-sent
      events. No Node at runtime. Login is handled at the traefik layer.

  - **Batch 7 (user via cards):**
    - **G19: a double block goes straight to an investigator** (confirmed). The
      user picked the option that named only the double-block path. The rest of
      the comparison bundle stays as judgments (reversible defaults), not
      confirmed:
      - a run with red CI or an invalid result loses without a judge;
      - the judge runs blind, one tier above the higher runner;
      - the rubric covers correctness, scope, tests and the brief;
      - comparison runs only while the subscription pool is `ok`;
      - the pair is admitted as a unit, and neither PR is armed until the
        pick.
    - **G6: light CI is the product repo's own CI policy, not a core knob**
      (confirmed). The core offers a per-repo full-CI dispatch schedule as an
      action, and its reds become fixer tasks. Whether puddle keeps light CI is
      a separate puddle decision; 7+ failures slipped through since it was
      switched on.
    - **MWE conflict 2: re-attach is in the protocol from the start; the MWE
      kills and relaunches** (confirmed). On re-register, the MWE kills running
      jobs and relaunches them fresh from the brief. Adoption is switched on
      later without changing the protocol.
    - **Defaults accepted** (confirmed, runtime config): `small_task_min` 30 min
      (needs 5 runs first); `decay_flag_n` 5; STALE_BLOCKED_H per reason
      (`relaunch-cap` 24 h, `not-reproducible` 14 d, `redesign` exempt while its
      decision is open). **Rollback window: the user unticked it**, so it is
      under discussion.
    - **Rollback: probation until N jobs succeed** (confirmed). A new
      factory-factory version stays on probation until N job results have been
      applied and one PR has landed (N default 3, a reversible default). Any
      health failure or failed reconciliation during probation rolls it back.
      There is no time limit, so a factory that runs no jobs never counts as
      trusted.

- **2026-12-19** — **Review of the reversible defaults (user via cards).**
  - **Accepted as-is (now confirmed 2026-12-19):**
    - task lifecycle: J10–J14, J17–J20, J22–J25, J33, J35, J36, J38, J40;
    - goals: J26, J28–J31, J34, J43, J48, J63;
    - infrastructure: J7, J46, J51, J55–J59;
    - driver and knobs: J3, J54, J65, J66;
    - the parts of the discussed groups the user did not tick: J41, the
      credentials part of J15, J32, J45, J47, J50, J60, J62.
  - **Changed after discussion:**
    - **J15: a structured undo plan replaces the "rollback command".** The
      drafter records the PRs, config and knobs a revert touches, plus the
      tasks that would undo it. If the user later overrides the default, the
      core creates those revert tasks.
    - **J64: the core waits while Postgres is down** (confirmed as drafted). No
      launches or state changes; daemons spool; boot reconciliation catches up;
      the user gets an alert.
    - **J4: each generator has its own cadence and priority** (e.g. security
      weekly, quality daily, planner whenever a milestone has no open goal), and
      also runs when the queue is dry. Its output sorts in the filler band unless
      the outranking set or the user raises it.
    - **J61: no daily issue cap; ingest runs as a daily batch.** The quality bar
      is the only limit. The factory-factory ingests new feedback issues in one
      batch job per day, so that related issues become one goal.
  - **Still to apply to docs/:** round 9 (the maintenance lane, no immediate
    tier, security by severity; J37 and J39). It was recorded but never applied.
    Also the consistency review's fixes (same day).

- **2026-12-19** — **Walking-skeleton design points (user via cards):**
  - **The core opens PRs; hosts get short-lived tokens** (confirmed). A GitHub
    App owned by the user is installed on the factory's repos. For each job the
    core mints a short-lived installation token, limited to that repo with
    contents:write, which the run uses only to push its branch. The core opens
    and updates the PR from the daemon's branch report. Hosts hold no long-lived
    GitHub credentials.
  - **The minimal lander merges through the GitHub merge queue** (confirmed).
    The core enables auto-merge once the PR is green. Merges are read back from
    GitHub as the truth (G9).
  - **Tasks are inserted with a core CLI** (confirmed). User: "The agent running
    the factory-factory will do it so a core cli will be easiest". `core task
    add …` sends a command to the core, which records it as an event.
  - **Unknown-cause deaths count toward the relaunch cap** (confirmed). Only an
    attested infrastructure cause does not count: usage limit, host lost,
    runtime dropped or network. Until G33 is captured, an unrecognised exit is
    first checked against the usage feed.

- **2026-12-20** — **Conflicts from the 12-19 pass (user via cards):**
  - **Redesign: follow-ups are created when the decision is answered**
    (confirmed). This supersedes round 2's "follow-up at once" and confirms J67.
  - **Only maintenance-lane tasks outrank goal work** (confirmed J77). A small
    task that is linked to a goal sorts by the normal order inside its goal.
  - **`release_go` is folded into the GitHub environment approval** (confirmed
    J70). The knob is dropped. The factory prepares releases whenever the
    release conditions hold.
  - **J32 resolved: round 9 governs** (confirmed). No user or imported row may
    declare a milestone without a goal; non-maintenance work must link a goal.
    The defaults-review acceptance covered only the refusal list shown
    (unknown or closed goal, mismatched milestone, generator row with a
    milestone and no goal), which is compatible.
  - **Follow-ups (applied 2026-12-20):** the core's own token also gets
    contents:write, for enabling auto-merge and the fallback direct API merge
    (judgment J95, verify at setup); the landing STOP holds all arming and
    merging, P0 fixer PRs included, while fixer jobs keep running (judgment
    J96, reversible default); J11 reworded (rounds counted per PR across all
    its heads, from the core's own store); the 12-12 feed lag is ~5.5 h, cited
    to puddle-workspace `.scratch/watchdog/log` and `headless.log` (verified
    in the 2026-12-19 survey).

- **2026-12-20** — **Flow 5/6 cross-check decisions (user via cards):**
  - **A: each fixer is a separate P0 task row** linked by `fix_of` (confirmed).
  - **B: the factory clears stuck tasks itself.** User: "A user is not part the
    factory loop, not for day to day work at least" (confirmed principle).
    Proposed rules (judgment):
    - a red PR gets a P0 fixer row (MWE onward);
    - a PR closed unmerged by an actor other than the core requeues the task
      fresh with a new PR, and this does not count toward the cap;
    - in the skeleton, which has no fixer, the driver clears it as a logged
      `unstick`, which counts against the handover.
  - **D: GitHub App permissions** (confirmed). A job token gets contents:write
    only, plus `workflows` only when the task's declared footprint includes
    `.github/workflows`. The core's own token gets pull_requests:write,
    administration (rulesets), actions:write and checks:read. Installation
    tokens last 1 h and are scoped to one repository (verified, GitHub docs).
  - **E: the unattended-red-PR test is structural**: no live attempt holds the
    PR (confirmed). This replaces the experiment's verified 60/90-minute
    time-window heuristic.
  - **C: landing hold = a scoped STOP with scope `landing`** (confirmed). It
    pauses arming and merging while jobs keep running. No new knob.
  - **F: automatic conflict re-land is v1** (confirmed). In the MWE a conflict is
    a fixer round.
  - **Secrets are stored encrypted in Postgres** (confirmed): the GitHub App
    private key and the host enrolment secrets. The encryption key is a systemd
    credential on the core VM. Rotations are events.
  - **The factory-core repo lives in an organization the user owns, as a public
    repo** (confirmed), so the merge queue is available. Merge-queue
    eligibility is unverified and must be checked at setup.

- **2026-12-20** — **Usage feed: probe only, hard fail** (user via cards).
  User: "How about probe only, hard fail if it dies and doesnt update the status
  limits anymore?"
  - **Verified (docs, 2026-12-20):** `rate_limits.five_hour` and
    `rate_limits.seven_day` (`used_percentage`, `resets_at`) reach the status
    line only for Pro, Max and Ultra plans, and "only after the first API
    response in the session". `refreshInterval` re-runs the script, but the docs
    do not say whether the numbers refresh without a new response. `claude -p`
    has no per-response usage field and no headless usage command. The user's
    plan does deliver the data: `~/.claude/usage.json` was written by
    `statusline.sh` on 2026-12-20.
  - **Design (confirmed; interpretation noted):** a host daemon supervises an
    interactive `claude` session in tmux whose status line writes
    `usage.json`. Every N minutes (default 10) it clears the context and sends a
    cheap prompt so the numbers stay fresh, and it ships each sample to the
    core as an event. The daemon restarts a dead probe automatically.
  - **Hard fail:** if no fresh sample arrives within the freshness window
    (default 2 × N), the subscription pool goes `stale` and launches no new
    jobs, P0 included. Running jobs continue, and the user is alerted. Local
    runtime pools are unaffected. No estimation fallback. This replaces J55
    ("pace on the last sample 30 min, then P0 only"). Excluding P0 too is this
    record's reading of "hard fail".
  - The daemon-side details are judgment J97.

- **2026-12-20 — Build kickoff answers** (user, via cards, before a hands-off
  build run):
  - **Code gate: "Review first, then build".** The review of flows 1, 5 and 6
    with J79–J99 and the flows' own judgments happens in the kickoff session,
    before any skeleton code.
  - **Setup: "local + gh cli to make a repo in the PuddleHQ org".** The run
    builds locally (Postgres in Docker) and may create the factory-core repo in
    the PuddleHQ org with the gh CLI. Verified 2026-12-20: the user is `admin`
    of PuddleHQ, plan `team`; the merge queue on a Team-plan org needs a public
    repo, which matches the confirmed public repo (setup item 1).
  - **Stop point: "Skeleton + MWE prep".** Build and verify the skeleton; then
    build MWE pieces that do not depend on undrawn flows (2, 4, 8, 11) and draft
    question batches for those flows. The driver still does not draw them.
  - **Git: "Feature branch, small commits".** One branch off `master`, small
    commits that each pass the tests; the user merges after review.
    *Superseded 2026-12-22: work lands through the gates, and the user reviews no diffs.*
- **2026-12-20 — Flow review, first cards** (user, via cards, kickoff session):
  - **Verdict: "I have some questions or tweaks we should go over in this
    session interactively".** The code gate stays closed until they are
    settled.
  - **Hung runs: "Pause idle clock in tool calls".** While a tool call is open
    (`tool_use` seen, no result yet) the RUN_IDLE_MIN clock does not run; only
    the wall cap applies. Revises J89.
  - **Target repo: "Public PuddleHQ/factory-core".** Create it public, push
    `master` and the skeleton branch; the skeleton's task lands on this repo.
  - **GitHub credentials: "gh token stand-in, App later".** A credential trait
    with an `app` mode (per the design) and a `dev` mode (the user's gh OAuth
    token for the core and, through the credential helper, the local daemon);
    the run uses `dev` until the user creates the App.
  - Review findings offered as mechanical fixes (to apply as judgments):
    `token.minted` is a read-back input, not a decision (replay cannot
    recompute a random token's fingerprint); a `task.current_job` pointer,
    since after `unstick` a task has several jobs.
- **2026-12-20 — Setup, kickoff session** (user): tmux installed on the work
  host (verified: tmux 3.5a). "you can run claude -p tests (have a subagent do
  that)": real `claude -p` runs are allowed for the setup checks, run by a
  subagent. The deliberate usage-limit hit (J90) is not part of this.
- **2026-12-20 — `claude -p` setup checks** (verified, subagent run on
  claude 2.1.326, haiku, 12 `-p` runs + one tmux probe session; raw fixtures in
  `.local/claude-p-checks/`, gitignored until scrubbed for the public repo):
  - **Item 8 (mid-run input): PASS.** A stream-json user message
    `{"type":"user","message":{"role":"user","content":"…"}}` written mid-run
    is applied at the next tool-result boundary in the same run. **With stdin
    open the process never exits after `result`**; a message after `result`
    starts a new turn (`result_index` 1). The adapter must close stdin once the
    wanted `result` arrives.
  - **`--json-schema`: PASS with a trap.** The result carries
    `structured_output`; but after 3 failed schema attempts the run ends
    `subtype: success`, `is_error: false`, exit 0, with **no
    `structured_output`**. The adapter treats a missing `structured_output` as
    no valid result (§7.4), whatever the subtype.
  - **Exits:** SIGTERM to the group → 143, no `result` line;
    `--max-turns` hit → exit 1, `subtype: error_max_turns`.
  - **Per-turn usage: PARTIAL.** `message.usage` repeats across events of one
    `message.id` (dedupe by id); per-event `output_tokens` is an early snapshot
    (26 vs 447 in `result`). Input/cache fields after dedupe match the totals,
    so context-token counting (F5-J26) works; output totals come from `result`.
  - **Tool profiles** (corrected after the docs check below): `--allowedTools`
    only pre-approves; the available set is set with `--tools` (built-in tools;
    `""` disables all), MCP tools with `--disallowedTools "mcp__*"` patterns.
    Read-only Bash (`ls`, `cat`, `echo`, …) runs without approval even under
    `dontAsk` (documented). Revises F5-J18's profile shape.
  - **User settings leak into `-p`:** the user's hooks, plugins and skills load.
    `--setting-sources project,local` removes them and keeps the subscription
    login; `--bare` needs an API key. Exec the resolved binary, not the mise
    shim.
  - **Item 7 (usage probe): PASS.** The status-line JSON has
    `rate_limits.five_hour` / `seven_day` (`used_percentage` integer,
    `resets_at` epoch s), present before the first prompt; the script reruns
    about 1 s after each response and every `refreshInterval` (setting exists,
    seconds); `/clear` triggers a call. Open: whether an idle refresh sees usage
    spent elsewhere (1 % resolution too coarse to tell).
  - **New fact against flow 5 §1.6:** the `-p` stream emits
    `rate_limit_event` with `unifiedWindows.five_hour` / `seven_day`
    (`utilization` fraction, `resetsAt`, `status: allowed`). "Job runs carry no
    usage" (verified from docs 2026-12-20) is wrong for this version. Put to
    the user; not applied.
- **2026-12-20 — The `claude -p` findings checked** (user: "some of these
  findings are a bit suspect and need to be checked against the docs"; docs as
  served 2026-12-20, plus a re-read of the raw fixtures):
  - **Confound:** the test runs were started from inside a Claude Code session;
    their tool lists carry that session's tools (`ScheduleWakeup`,
    `ShareOnboardingGuide`, `Workflow`), and the invocation flags were not
    recorded. Tool-set claims must be re-run from a clean shell.
  - **Documented and matching the fixtures:** SIGTERM → 143 with no result;
    `--max-turns` (print mode) → `error_max_turns`; stdin kept open keeps the
    session open; a mid-run message is read once the running tool calls
    finish; user hooks, skills and MCP load into `-p` unless excluded;
    `--setting-sources`; `--bare` refuses the subscription login; status-line
    `rate_limits` and `refreshInterval` (whether the status line runs under
    `-p` is not documented — the probe is interactive anyway).
  - **Docs vs fixture differ:** on repeated schema failure the docs name
    subtype `error_max_structured_output_retries`; the fixture (`fx2`) ended
    `success` with no `structured_output` after 5 turns. The adapter treats
    both as no valid result.
  - **Stdin line:** the documented SDK message also carries
    `parent_tool_use_id: null`; the adapter sends it.
  - **`rate_limit_event`:** documented in the Agent SDK types with
    `rate_limit_info {status, resetsAt?, utilization?, …}`; the
    `unifiedWindows.five_hour/seven_day` fields seen in the fixtures are **not
    documented**. Also documented: `system/api_retry` with a `usage_limit
    {resets_at, rate_limit_type?}` while a run waits on a limit, from v2.1.348
    with `CLAUDE_CODE_RETRY_WATCHDOG` (installed: 2.1.326).
- **2026-12-20 — Job streams feed the usage pool** (user: "if the runs
  actually returned the windows we should just use them imo"; confirmed). The
  `rate_limit_event` of a `claude -p` stream is a second source of
  `usage.sampled` beside the probe. Evidence (verified, fixtures): every run
  carried `rate_limit_info.unifiedWindows.five_hour/seven_day {utilization,
  resetsAt, status}`, **once per run** even with 5 API messages, so it is a
  per-run sample, not a per-turn one. Details (**judgment**, to register):
  - the adapter parses the event at the boundary into a typed sample
    (`source: job-stream`, `job_id`, `attempt`); the fields are undocumented
    (only `status`, `resetsAt?`, `utilization?` are in the SDK types), so the
    parser is pinned by fixtures per CLI version, and an event without the
    windows yields no sample, never an estimate;
  - a job-stream sample renews the pool's freshness like a probe sample; the
    probe stays, since an idle pool has no job streams and the fields may go;
  - a window `status` other than `allowed` is an attested `usage` signal with
    its `resetsAt`, the same as a typed `LimitError`.
  Revises flow 5 §1.6 "job runs carry no usage" and J97's single source.
- **2026-12-20 — Code gate opened** (user: "yes, pin 2.1.348 or newer, flows
  are review so proceed"). Flows 1, 5 and 6 with J79–J99 are **reviewed** for
  the skeleton; the build starts. **Claude Code is pinned at 2.1.348 or
  newer** on work hosts (the documented `system/api_retry` `usage_limit`
  event; G33's shape is read from it, and the deliberate limit hit confirms
  it). Verified: the work host runs 2.1.353 (user updated it).
  Docker is not reachable in the WSL distro (Docker Desktop integration off),
  so local Postgres comes from downloaded binaries (judgment, below).
- **2026-12-20 — Quality gates in place of a code review** (user, 2026-12-20:
  "I dont review the code. Take inspiration from the quality gates of puddle
  to find out how quality was kept under control there"). The gates are in
  `docs/08-quality-gates.md`.

- **2026-12-22 — Answers to the flow 2, 4, 8 and 11 questions** (confirmed,
  user; `docs/flows/questions-flows-02-04-08-11.md`). Applied the same day to
  drafts of the four flows and to the shared docs.
  - Flow 2: Q1 B, Q2 A, Q3 A, Q7 A, Q8 B. Q4: "B, if a feature needs to be
    redesigned multiple times it will go over the complexity threshold of the
    defaulting anyways". Q5: "I dont get how they would default anyways? These
    clearly would be examples above the threshold no?" Q6: "A and B both have
    merits... how about two views with a different sort order? default to A".
  - Flow 4: Q1 to Q7 all A. Q5 note: "burn rate pacing does not mean a 5h
    window has 20% per hour, just that starvation should be avoided".
  - Flow 8: Q1 A, Q3 A, Q5 A. Q2: "A sounds good, except I dont have any push
    service set up... I'll be looking into it though so keep A". Q4: "A, with C
    planned for the update path (not immediately for the normal keepalive)".
  - Core runner: "I think it might be best to just have it run on this machine
    for now, with the deploy handled later. Alternatively
    [a second host of the user] is also available for proper separation".
  - Flow 11: Q1: "B (the daily review will test the periodic add too)". Q2:
    "A/B... Idk about max_open honestly, what does it do exactly?" Q3: "Errr a
    nice UI with dropdowns etc in the full version... for now, interval and
    triggers will do though". Q4 A, Q5 A. Q6: "B, with the continue condition
    being good coverage, mutants run and a merge to dev/main (idk the exact
    structure, the merge implies the tests if everything is set up right)". Q7:
    "B, with the ingest flow being driven by the driver".
  - Follow-up, default threshold: "how about a straight pass for easy and a
    judgement pass on moderate for reversibility before automatic allow?"
    Reading (judgment): `easy` defaults at once, `moderate` defaults only after
    a separate judging pass, `fundamental` waits for the user.
  - Follow-up, F11-Q2: "as long as they arent duplicates, your 'fault' is just
    the system working as intended". So B, no `max_open`; `dedupe_key` (Q5)
    covers duplicates.
  - Follow-up, F11-Q6: "if each goal has the full gates (similar to the old
    'full' ci mode) then thats fine... except for puddle we made the choice to
    accept some faults to go faster and fix them after. In that case a goal can
    be done without meeting the release gate bar". So a goal can close below
    the release bar.
  - Follow-up, F11-Q7: "no: the driver just drives the application as a user
    would. Giving goals and comments in the ingest, and approving decisions if
    they're good or having the factory modify them". So ingest is part of the
    factory, and the driver is one of its users (reading, judgment: J52-Q1 is
    B, ingest is in the MWE).
  - Follow-up (given under "F11-Q2", after the proposal of an exact key plus a
    judging pass for near duplicates): "decisions are created by the factory,
    and thus the factory judges them. The driver then evaluates them. If the
    choice made by the factory is wrong according to the driver, thats
    something to flag". Reading (judgment): judging passes run inside the
    factory; their verdicts are visible, and the driver flags wrong ones.
  - Follow-up, driver disagreement: "When the drivers disagrees, it is allowed
    to interject by at first just driving as the user would. If the problem
    resolves that way its almost as intended... if that doesnt work it should do
    deeper surgery to get the factory unstuck".
  - Driver surgery limits, confirmed ("Thats ok yes"): state changes go through
    recorded core commands, never database edits; code fixes pass the factory's
    merge gates; irreversible actions stay with the user; each surgery files a
    factory bug. Exception: a factory too broken to accept commands is repaired
    directly and the repair recorded afterwards.
  - Big designs and second redesigns: "Rate and judge them" (no forced
    `fundamental`).
  - Round 10's review of the drafted flows 3, 7, 9 and 10: "Drop the old rule,
    though if the factory doesnt flag them as fundamental by itself, the driver
    can interject hard to make sure they're marked fundamental. Actually I think
    we've been mixing two flows together. I drive the driver and do a final
    signoff on flows... the driver drives the application so I dont see it".
  - Two loops confirmed: the driver is the factory's user and approves what the
    factory holds for "the user", `fundamental` decisions included (widens
    J75). **Replaced the same day for `fundamental` decisions**, by the next entry. Irreversible actions go from the driver to the user: "Ofcourse it is
    expected that the driver brings those to me, thats why it exists".
  - `held` in the MWE: include it (F2-Q8 changes from B to A).
  - Milestone end: "The milestones for this work have as gate that the release
    run passes, so moving on is going to be impossible by design". So these
    milestones use `release(<release run passes>)`; goals inside them may still
    close with tracked faults.
  - J52-Q3: keep the full fixer ladder. No question of this round is open.

- **2026-12-22 — Answers to the eight open questions** (confirmed, user, in the
  user's exact words; the questions and the result are in
  `docs/07-open-questions.md`, "The user's answers to the eight questions").

  > "1. Things like fixes taking prio over goal work is intended, the priority for generated tasks will decide the prio
  > 2. Fundamental decisions should come to the user if they concern design, the driver really focusses on making sure the factory keeps running and working towards its goal, while fundamental sets the direction. In an earlier answer I said the driver asks the user (and lets the decision stand until answered), if a UI is funtional then maybe the user could also drive the factory-factory UI to answer?
  > 3. Yes
  > 4. Yes
  > 5. This machine is good
  > 6. see Q2
  > 7. seems good to me
  > 8. I mean, it could... but its goal is to build it not destroy it so stopping it would go against the core objective"

  Follow-up, asked whether a minor P3 generated finding under 30 min should wait
  behind P1 goal work: "Priority decides".

  Readings:
  - Q1: a generated row never outranks goal work for being small, and sorts by its
    priority. Failing signals and `high`/`critical` security findings still outrank,
    and fixes that are not generated keep their rules. **Judgment** (F4-J20): the
    filler band (J19, J33) is dropped, because it sorted a generated P1 behind P3
    goal work.
  - Q2 and Q6: `fundamental` decisions are answered by the user only. This replaces
    "`fundamental` decisions included" in the entry above. Confirmed for design
    decisions; that every `fundamental` decision sets the direction is **judgment**
    (F2-J18). The decision stays open until answered, and the scheduler routes around
    it. The driver presents it, and the user answers with the user's own token, by the
    CLI, or on the MWE's decision page once that works. The driver still answers the
    `easy` and `moderate` ones that wait for it, and may mark one `fundamental`.
  - Q3, Q4, Q5 and Q7: the defaults are confirmed.
  - Q8: the default stays, so the core refuses a STOP from the driver (G36).
    **Judgment** (F4-J21), since "it could" allows the other reading.

- **2026-12-22 — Flows 2, 4, 8 and 11 signed off** (confirmed, user: "All good"),
  including the removal of the generator filler band. The code gate of the MWE is open.
  In the same message the user set how the driver works: the user does not review diffs,
  and work lands through the gates, which are an independent agent review posted as the
  `review` status and then the merge queue. The driver brings the user only irreversible
  actions, `fundamental` or design decisions, and things only the user can do, one question
  at a time. The core runs on this WSL machine for now. On the
  GitHub App: "Tell me when you need the GitHub App, and give me the exact steps. Until then
  use the dev credential mode." On the usage-limit hit (J90): "Ask me before running it."

- **2026-12-23 — A live run, and workers as the user's own OS user** (confirmed, user): "Ok for the trail once
  things are in place, the things you ask for were explicitly allowed for this driver session". Read as a yes to
  both questions of the driver: one live run in a public scratch repo, and, for the MWE, workers that run as the
  OS user of the core, on the user's own repositories only. The limits are in
  [flow 6, questions 1 and 2](docs/flows/flow-06-landing.md#open-questions).

- **2026-12-25 — A hard STOP holds every launch, repairs and their reviews included** (confirmed, user): "the hard
  stop not holding them is a bit troublesome, a hard stop is hard for a reason (like winding down for a reboot)".
  For the hard STOP this replaces the exemption of P0 fixers (2026-12-13, and F4-Q1 A of 2026-12-22). Live runs go on
  until they end, and merging goes on. Built in #147 ([flow 4 §4](docs/flows/flow-04-scheduling.md#4-the-gates),
  F4-J86). The other scopes keep their exemptions.

### Q1–Q5 answers in full (user, via UI cards, 2026-12-13)

- **Q1 — the way into `parked`**: "Other entry — note it." User's note: "I think
  the current flow is that a task is parked when it needs a decision to be made
  to finish, but that decision is on hold. Could be mistaken. In any case that
  really should just result in a new task being created to follow up on this,
  while making sure contextual information is passed on."
  - **Verified (done 2026-12-13)**: the user's memory is right. A row parked when
    finishing needed a decision/user input: board-archive (~line 4479) — a worker
    "parks that piece and raises a question for the user"; `decisions.md` carries
    its own `## Parked` section (T-309 health check) with the D-45 upstream-draft
    pattern, D-68 (macOS), D-93; rows park pending decisions ("parked with T-157
    (D-68)", "Defender diagnosis stays parked until a block happens again",
    T-3468 "park it with a reason"). Don't redo this grep.
  - **Direction (confirmed)**: task needs a held decision → create a follow-up
    task carrying the context. Whether `parked` survives as a row state was the
    open judgment above — *superseded 2026-12-19 (round 4): `parked` removed, J1*.
- **Q2 — `stale-running` vs `waiting-on-pr`**: "Adjust — note it." User's note:
  "Citing as a whole is a problematic concept, remember we're making a
  deterministic core, a linked PR should just be a column we can check on. We do
  not want to be string scanning free text fields."
  - **Principle (confirmed)**: PR linkage is a structured column the core reads;
    string-scanning free-text fields does not exist in the core. Applies to §1.1
    detection wording and flow 1's detection section.
- **Q3 — recovery from `blocked`**: "Keep drop-only." User's note: "This very
  much depends on what blocked a task in the first place, it could either end up
  as a dependency on a decision intermediately or be something else entirely.
  This needs historic research too, a user steer in the envisioned app takes very
  few forms, a free text input (call it 'feedback'?) and a decision being made (I
  could be missing some, but the gist is that its a lot less freeform). Theres no
  terminal chatting." Plus: "In either case, dropping and creating a new task as
  with Q2 might be good in all cases (but need verification in terms of design
  and historically)."
  - **Confirmed** then: drop-only (no `blocked → queued` transition) —
    *superseded 2026-12-19 (round 4): `blocked` = typed holds with exits*.
  - **Confirmed constraint**: user steering takes few forms — a free-text input
    (tentatively called "feedback") and answering decisions; no terminal chatting;
    much less freeform. Affects flow 7 (steering) and flow 10 (user surface).
  - **Proposal needing verification**: drop + recreate-with-context as universal
    recovery — *superseded 2026-12-19 (round 4): the historical check (G15) found
    typed exits instead; originals finished by a follow-up close `done` with
    `finished_by` (round 5)*.
- **Q4 — the end of the fixer ladder**: "Keep cycling until I steer." User's
  note: "There is no hard stop, except for a decision. If the agent cant figure
  something out it needs to be escalated out of implementing to a redesign step...
  never a hard stop. Ofcourse if a decision needs to be made that is somewhat of
  a hard stop too, but that is ofcourse fine."
  - **Confirmed**: no hard stop; the ladder cycles; escalation out of
    implementation to a redesign step is a decision (a soft stop — the loop routes
    around it, principle 5).
- **Q5 — new P0 fixer rows under usage `stop`**: **confirmed** as proposed —
  created and queued, launched on window reset; ticks meanwhile only reconcile,
  merge and close.

## History

Until 2026-12-25 this file also had a session log: what each session of 2026-12-13 to 2026-12-23 changed in
`docs/`. `git show f9c3ee4:STATUS.md` has it. The decision trails of the build are in `.audit/`.
