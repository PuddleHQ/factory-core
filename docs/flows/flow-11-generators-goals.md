# Flow 11 — Generators, milestones and goals (minimal)

*Drafted 2026-12-22, minimal scope for the cut-down MWE
([04-strategy.md — Steps](../04-strategy.md#steps), step 2). v1-only parts are
marked. Sources: `STATUS.md` "Answers to the flow 2, 4, 8 and 11 questions"
(2026-12-22) with its follow-ups, the
[question file](questions-flows-02-04-08-11.md#flow-11-generators-milestones-and-goals-minimal),
[§1.17](../05-glossary.md#117-generator), [§1.18](../05-glossary.md#118-milestone)
and [§1.19](../05-glossary.md#119-goal),
[flow 1](flow-01-task-lifecycle.md), [flow 5](flow-05-jobs-and-runtimes.md) and
[flow 6](flow-06-landing.md). **Signed off by the user on 2026-12-22.***

**Labels** as in [flow 5](flow-05-jobs-and-runtimes.md): `verified`,
`confirmed`, `judgment`. "Confirmed (Q*n*)" means the user's answer to F11-Q*n*
on 2026-12-22. New judgments are numbered F11-J*n* and listed in
[§14](#14-judgments-introduced-by-this-flow). **Scope tags:** **[MWE]**,
**[v1]**. Nothing here is in the skeleton. A part without a tag is [MWE]. A paragraph
that starts with **Built** says what the code has by now. LL, M
and E3 are the experiment's research files, named in the
[question file](questions-flows-02-04-08-11.md).

**"The driver"** is the agent session that uses the factory. Inside the factory
it has the role that older docs call "the user" (confirmed 2026-12-22, two
loops).

## 0. The flow in one paragraph

The driver adds milestones and goals, and submits documents and comments to the
ingest. An `ingest` job turns each item of the input into a goal when it is
clear, and into a research task when it is not. The planner breaks each open
goal of the active milestone into tasks. When the last task of a goal finishes,
the core runs the goal's exit check. A pass closes the goal, and the defects
the check found become tracked tasks. A fail sends the goal back to the
planner. When every goal of the milestone is closed, the core starts the target
repo's release run. The next milestone starts only when that run passes. Beside
this, two generators make work on their own: the planner proposes goals, and a
daily quality review turns findings into maintenance tasks. The core drops
exact duplicates by a structured key and sends near matches to a judging pass.

## 1. Objects

### 1.1 Ids

Goals are `GL-<n>`, milestones `M-<n>`, ingested documents `I-<n>` and their
items `I-<n>.<k>`. Each is allocated from state, as task ids are. `GL-` avoids
confusion with the known gaps G*n* (**judgment**, F11-J1; it settles J72).

### 1.2 Generator

A generator is a config item, not code (confirmed, J4). It carries these fields
(confirmed, Q2 and Q3; there is no `max_open`):

| field | meaning |
|---|---|
| `id` | the name shown everywhere |
| `kind` | a built-in job kind: `planner` or `quality-review` in the MWE |
| `enabled` | on or off |
| `cadence` | `{every?: <interval>, triggers: [on_dry, milestone_without_open_goal]}` |
| `priority` | the priority of the job of each of its runs, and of the rows it emits. P1 to P3, P3 when absent. It decides their place beside goal work (confirmed 2026-12-22, "Priority decides"), except that a failing signal and a `high` or `critical` security finding outrank goal work at any priority ([flow 4 §3](flow-04-scheduling.md#3-the-total-order)) |
| `goal_rule` | `goal` (each row links a goal) or `maintenance` (no row does) |

The two generators of the MWE (confirmed, Q1 B; the values **judgment**,
F11-J2):

| id | every | triggers | priority | goal_rule |
|---|---|---|---|---|
| `planner` | none | `milestone_without_open_goal`, `on_dry` | P2 (J14) | `goal` |
| `quality-review` | 24 h | `on_dry` | P3 | `maintenance` |

**Why quality findings link no goal.** A goal closes only when all its tasks
have finished, and a P3 row sorts after the P1 and P2 work. A finding linked to a goal
would therefore hold that goal open until the queue reached it (F11-J2).

A run covers one repo, and the run state is kept per (generator, repo)
(F11-J2). The MWE has one repo.

### 1.3 Proposal

A **proposal** is one task that a planner or quality-review result proposes. It
is not a row yet, and it is not flow 4's *candidate*, which is a row that could
launch. Its states (**judgment**, F11-J3):

| state | meaning |
|---|---|
| `judging` | it has near matches, and a judging pass is running. The other states are final |
| `created` | the core created its row |
| `duplicate` | it matches an existing row. The core adds its evidence to that row. A planner proposal gets this state only for a row of its own goal ([§4](#4-duplicates)) |
| `refused` | the goal it links is no longer `open` |

### 1.4 Goal

The fields of [§1.19](../05-glossary.md#119-goal) hold: name, `milestone`,
`spec_ids`, `exit_check`, and tasks computed from the links. This flow adds:

- **`repo`**: the one target repo of the goal's tasks (**judgment**, F11-J4).
- **`acceptance[]`**: criteria `{id, text}` that the exit check must show are
  met. A goal needs at least one spec id or one criterion (**judgment**,
  F11-J4). The confirmed evidence rule (G25) counts evidence per cited spec id.
  The factory-core repo has no spec ids (verified, search of `docs/` on
  2026-12-22). Without criteria, a pass on a factory-core goal would need no
  evidence at all.
- **`source`**: `driver`, `planner` (with the run) or `ingest` (with the item).
- **`from`**, on each criterion and each spec id: the driver, or the item that added
  it (**judgment**, F11-J24). One goal can hold criteria of several items.
- **Its decisions**, computed: the rulings behind the items that its criteria and
  spec ids came from. An item stores the rulings it was read with
  ([§5.5](#55-item-states)).

**A row of a goal is tied to the goal's decisions** (**judgment**, F11-J24). When the
core creates a row that links a goal, it takes the criteria and spec ids that the row
covers, or all of the goal's when the row names none. For each one that rests on a
decision, the row gets `needs` on that decision, unless the decision was closed with no
option ([flow 2 §1.1](flow-02-decisions.md#11-decision)). A planner row also gets the
ruling in its `rulings[]`; a row that the driver added does not, since no ruling caused
it. So the decay count, a suspended default and the undo plan of
[flow 2 §7](flow-02-decisions.md#7-replacing-a-ruling) work for a goal as they do for
the rows of any other ruling. Follow-ups inherit both fields.

A goal that cites spec ids needs a repo enrolled with `spec_paths`. Each id must
exist once in the spec (confirmed, J34).

**Built** (2026-12-26), in `goal.rs` and `apply/goals.rs`: the event `goal.created` with its checks,
and the goal in the state, with a name, a repo, a milestone, its criteria and its exit check. A goal
starts `open`. [§6.1](#61-states) says what can change it. The core computes which decisions are about it
from its rows ([§6.3](#63-every-way-a-row-of-a-goal-is-made)). The rulings behind its items, and the ties of
its rows to those, are not built. No command records these events yet, so no log has a goal, and
`core task add --goal` is refused for each one. The checks are for the commands to come:

- The repo is enrolled, and the milestone is `pending` or `active`.
- A goal has 1 to 50 criteria with a text of at most 2,000 characters, and a name of one line
  with at most 200 characters (**judgment**, F11-J38). Criteria are counted `a1`, `a2` and so on
  (**judgment**, F11-J36).
- A spec id is refused, because nothing in the core reads a spec yet (**judgment**, F11-J37).
- A task links a goal that exists and has the same `repo` (J32, F11-J4).
- A task `covers` items of its own goal only. One with `fault_of` links no goal, and names one that exists
  ([§7.1](#71-closing-below-the-release-bar)).

### 1.5 Milestone

`{id, name, position, proceed}`. Milestones are a linear sequence, and exactly
one is current at a time. `proceed` is `release(release_run_passes)` for every
milestone of the MWE (confirmed 2026-12-22: "The milestones for this work have
as gate that the release run passes"). `hard-stop` and `continue`
([§1.18](../05-glossary.md#118-milestone)) are built in v1, and the MWE refuses
them (**judgment**, F11-J5).

The `position` is computed: the state has the milestones in their order. A new one goes to the
end, or directly behind the one that `--after` names. That is refused when the next one has
started, because the new one would then stand before the current one (**judgment**, F11-J35).
**Built** (2026-12-26), as the check of `milestone.created`. No command records it yet.

### 1.6 Release gate of a repo

Merge gates and release gates are separate, and each target repo has its own. This is
a **judgment** (F11-J6), read from two confirmed answers of 2026-12-22: a goal "can
be done without meeting the release gate bar", and the milestones "have as gate that
the release run passes". The user did not say it in these words.

- **Merge gates** are the required checks of the repo's ruleset. The core reads
  them from GitHub and keeps no list
  ([flow 6 §3](flow-06-landing.md#3-required-checks-and-the-merge-queue-s)).
- **The release gate** is `release_gate {workflow, job}` on the enrolled repo:
  one workflow, and one job in it that needs every release check, as the
  `gates` job does in `ci.yml` (**judgment**, F11-J6). What the job covers is
  the repo's own workflow file and changes only through a PR.

The core reads the job, not the whole run. The confirmed release workflow also
holds a deploy job that waits for a person's approval (J62). A run with that job
stays unfinished, and the milestone would wait for the approval.

For factory-core the release run should cover the user's three points (Q6:
"good coverage, mutants run and a merge to dev/main") and the
[release gate's](../06-building-blocks.md#release-gate) regression suite.
The jobs are every gate of `scripts/check.sh`, the full mutants sweep, the regression and
replay tests, and the release build (confirmed 2026-12-22, "seems good to me").
No such workflow exists yet (verified: `.github/workflows` holds `ci.yml` and
`nightly.yml`).

## 2. When a generator runs

A run is **due** when the generator is enabled, it has no live run for the
repo, and one of these holds:

1. **Interval.** `every` has passed since its last run started. After an outage
   it runs once, not once per missed interval (**judgment**, F11-J7).
2. **`on_dry`.** Flow 4's `queue_is_dry` holds: there are no candidates at all
   ([flow 4 §6](flow-04-scheduling.md#6-the-pass-the-fill-mandate-and-dry-queues)).
   A queue whose candidates are all held by a gate, such as a STOP or a usage
   stop, is not dry (F4-J2). If several generators are due, the planner goes first, because its rows are
   goal work. Its job ends the dry state, so one generator starts per pass.
3. **`milestone_without_open_goal`** (planner). The target milestone of
   [§5.4](#54-where-a-new-goal-goes) has no goal, withdrawn ones not counted.

Rules 2 and 3 also need DRY_MIN_INTERVAL (6 h) since the generator's last
triggered run started (confirmed for dry runs, Q4; the same limit for rule 3
**judgment**, F11-J7). While they wait, the `idle_reason` is `shortage`.

**The next possible run** of a generator is computed, and flow 4's `shortage`
cites it. With `every` it is the last start plus `every`. With a trigger it is the
last triggered start plus DRY_MIN_INTERVAL. The earlier one counts.

**Nothing to review.** A `quality-review` run whose repo has no commit since the
last reviewed head starts no job. The core records `generator.run_skipped`
(**judgment**, F11-J7).

**The job.** The core records `generator.run_started` and `job.created` in one
transaction. The job has no task. It carries a `subject`
([flow 5 §1.1](flow-05-jobs-and-runtimes.md#11-job-and-job-kinds)) and gets a read-only
worktree at the integration branch's head.

**Its place in the queue** is flow 4's
([flow 4 §3](flow-04-scheduling.md#3-the-total-order)): the job of a generator run
sorts with goal work at its generator's priority, so the quality review at P3 and the
planner's `survey` at P2. This flow's other jobs sort at P1, `decompose` and `replan`
included.
STOP, pacing and the reservation ledger apply to all of them. See
[open question 1](#open-questions) for the quality review.

**When the job fails.** A taskless job at its relaunch cap, or at the cap on its
rejects (F5-J42) or missed starts (F5-J62), raises an alert and fails (F5-J1). The core starts a new job for the
same subject after TASKLESS_RETRY_H (6 h) while the need for it still holds. A failed
`judge` job is not retried ([§4](#4-duplicates)) (**judgment**, F11-J9). A `review` that
failed at its relaunch cap is retried once per head
([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), F6-J34).

## 3. Results that make tasks

All payloads use the envelope of
[flow 5 §5.1](flow-05-jobs-and-runtimes.md#51-shared-envelope). The shapes are
**judgment** (F11-J10). A *task shape* is `{key, name, text, footprint,
required_tags, deps[]}`, as in a worker's `follow_ups`. `deps` names task ids or
keys in the same result.

### 3.1 `planner`, tier `complex`

```json
{
  "mode": "decompose | replan | survey",
  "tasks": [{"goal": "GL-4", "covers": ["a1"], "...": "task shape"}],
  "already_met": [{"item": "a2", "evidence": [{"kind": "file", "ref": "..."}]}],
  "items": ["survey only: proposed goals, as the ingest items of §5.2"],
  "none_reason": "required when tasks and items are both empty"
}
```

| mode | dispatched | input |
|---|---|---|
| `decompose` | per goal, by the goal rule of §6.2 | the goal, the items to plan, and the decisions about the goal ([§6.3](#63-every-way-a-row-of-a-goal-is-made)), each with the option that applies |
| `replan` | per goal, by the goal rule of §6.2 | the same, with the goal's finished and dropped tasks and the failed check. An answered decision whose rows a replacement dropped is in the list, so the planner can plan that work again |
| `survey` | as a generator run (§2) | the open goals of the active milestone, all goals of the repo, user-paused rows, and every decision that is not `answered`, with its state and whose it is |

`tasks[]` belongs to `decompose` and `replan`. A `survey` proposes goals and makes no row,
so the core refuses a `survey` result that has `tasks[]`
([§6.3](#63-every-way-a-row-of-a-goal-is-made)).
`covers` is required and not empty in every task. In `decompose`, every spec id and
criterion that the job was given must appear in a task's
`covers` or in `already_met`. The core refuses a result that leaves one out.
That makes a forgotten criterion a schema error instead of a failed exit check
days later. Planner rows link their goal and sort as goal work (confirmed, J40).

### 3.2 `quality-review`, tier `standard`

```json
{
  "reviewed": {"base_sha": "...", "head_sha": "..."},
  "findings": [{
    "file": "crates/fc-domain/src/state.rs",
    "symbol": "State::pool",
    "category": "correctness",
    "severity": "low | medium | high | critical",
    "claim": "...",
    "evidence": [{"kind": "file | test | command", "ref": "..."}],
    "fix": "task shape"
  }],
  "more": false
}
```

- **Scope.** The run reviews the commits from the last reviewed head to the
  current one. The first run reviews the whole tree.
- **`category`** is a closed list: `correctness`, `security`, `concurrency`,
  `error-handling`, `test-gap`, `performance`, `duplication`, `dead-code`,
  `docs`.
- **`symbol`** is the item's path inside the file, or null for the whole file.
  A line number is not accepted, because it moves with every edit above it.
- **Evidence is required** for each finding. In the experiment 58 % of the
  Haiku sweeps' findings were false (verified, LL §5.3), so the tier is never
  `mechanical`.
- **At most 100 findings per result**, a parse limit like MAX_FOLLOW_UPS (J123).
  With `more: true` the core does not advance the reviewed head. The next run
  covers the same commits, and the exact key removes what is already on the
  board.

No limit exists on the open rows a generator may have. A growing backlog of
distinct findings is intended (confirmed, Q2 follow-up).

## 4. Duplicates

The user wants no duplicates and no other limit (confirmed, Q5 and the Q2
follow-up). The mechanism is a settled **judgment** reading of 2026-12-22; the
details are F11-J11.

1. **Exact key.** A finding's `dedupe_key` is `(repo, file, symbol, category)`.
   The core builds it from the structured fields, never from wording. If a
   non-terminal row holds the key, the proposal is a `duplicate`, and the core
   adds its evidence to that row (`task.evidence_added`). Two findings with one
   key in the same result become one proposal.
2. **Near match.** A proposal without an exact match is compared with these
   rows of the repo:
   - non-terminal rows whose footprint names the same file;
   - `done` or `dropped` rows with the same exact key;
   - for a planner proposal, every row of the same goal. In `replan` this
     covers non-terminal rows only. The finished tasks are the ones that did
     not satisfy the check, so a new task may resemble them.
3. **No near match:** the core creates the row at once.
4. **Judging pass.** Otherwise the core dispatches one `judge` job in mode
   `duplicate` for all such proposals of the run, tier `standard`. It is a
   fresh job, never the one that wrote the proposals. Each proposal goes with
   its 30 newest near matches.
5. **Verdict.** The payload is `verdicts[{proposal, verdict: duplicate |
   distinct | unsure, of?, reason}]`. `duplicate` must name in `of` one of the
   rows or goals it was given.
6. **Unsure means create.** `distinct`, `unsure`, a missing verdict, a
   `duplicate` that names something else, and a failed judge job all create the
   row. A duplicate row costs one task. A dropped finding is lost.

**A planner proposal that matches a row outside its goal is still created**
(**judgment**, F11-J27). Dropped, it would leave the goal without a row, while the real
work waited at a lower priority. So the core records the verdict and creates the row. If
the match can finish on its own, the new row gets an `ended` edge on it
([flow 4 §2](flow-04-scheduling.md#2-waiting-filters)), and the match is raised to the
proposal's priority if its own is lower. A match
can finish on its own while it is `running`, or `queued` with no goal or with a goal
whose milestone is reached. In every other case there is no edge, and the new row
launches without waiting: a `paused` or `blocked` match may wait for a person, and the
row of a later milestone waits for the very milestone that the new row belongs to. If a
match stops fitting later, for example because the user pauses it, the core removes the
edge (`match-held`). The prompt of the new row names the match, so its worker first
checks what is left to do. The price is one short run.

The proposals of one planner result are created together, after the verdict. A
dependency on a proposal that turned out to be a duplicate points at the
existing row instead.

**Goals too.** A goal proposed by the planner or the ingest gets the same
judging pass against every goal of the repo that is not `withdrawn`
(F11-J11). The planner looks at the same spec every few hours and would
otherwise propose the same goal again. While the judge runs, the item is in the state
`judging`, and a goal judged a duplicate ends it in `duplicate`
([§5.5](#55-item-states)).

**Verdicts are kept.** Each duplicate verdict is stored with its reason in the shared
[judgment record](flow-02-decisions.md#14-judgment-record) of flow 2, with the
kind `duplicate`. The driver can flag it, and flags feed the retro (confirmed
2026-12-22; the retro is v1). A flag changes no state. If a verdict suppressed a
real finding, the driver adds the task as usual.

## 5. Ingest

Ingest is part of the factory and in the MWE. The driver uses it as a user
would (confirmed, Q7 and its follow-up). Goals can also be typed in directly.

### 5.1 Submitting

`core ingest add --repo <repo> --file <path> [--milestone <M-n>]` records
`ingest.submitted` with the full text. A document holds one comment or a long
feedback list. The text is limited to 256 KB. The core then dispatches one
`ingest` job (tier `complex`, J29) for the document.

### 5.2 Items

The job splits the document into items. Each has one verdict (**judgment**,
F11-J12, on the confirmed ingest flow of rounds 7b and 8b):

| verdict | carries | the core does |
|---|---|---|
| `clear-goal` | name, `acceptance[]` or `spec_ids[]`, `covers[]` | creates the goal |
| `join-goal` | goal id, new `acceptance[]`, `covers[]` | adds the criteria to the `open` goal. The goal rule of §6.2 then sends it to the planner. If the goal is no longer `open`, the item is `refused` |
| `maintenance` | a task shape, `covers[]` | creates a maintenance row, P2. It gets `needs` and `rulings[]` from the item's rulings, as a goal's row does |
| `unclear` | the question and its context | creates a research task |
| `none` | the reason | records it. The driver sees which parts led to nothing |

`covers[]` names the rows and decisions an item is about. The core refuses a
goal that covers a user-paused row or a `held` decision, or that cites a spec id
of a goal with a user-paused row (confirmed rule, J48; the structured fields
F11-J12). There is no approval step (confirmed, G22).

**An item that covers a decision which is still the user's to make waits for it**
(**judgment**, F11-J29). The job gets the ids and questions of all decisions that are not
`answered`. One test says whether a decision *holds* an item:

- the decision is not `answered`, and it is the user's or unrated
  ([flow 2 §1.2](flow-02-decisions.md#12-entry)), in whatever state it is; or
- the item's research raised the decision, and it has no ruling in force.

If `covers[]` of any of the three verdicts names a decision that holds the item, the core
creates nothing. The item goes to `deciding`, and leaves it by the same test
([§5.5](#55-item-states)). Otherwise a new text that contains its own choice would go
around the user. The refusal above comes first for a goal that covers a `held` decision.
A `maintenance` row that covers a `held` decision of the user's waits here. The planner's
proposals follow the same rule, so the `survey` gets the same list of decisions
([§3.1](#31-planner-tier-complex)).

A planner proposal is the same item with the verdict `clear-goal` or `unclear`,
and it follows the same path (confirmed, round 8b).

### 5.3 The unclear path

1. The core creates a row of kind `research` (tier `frontier`, read-only) with
   `source: ingest I-n.k`. It links no goal, because none exists yet. It is in
   the maintenance lane at P2, also when the planner proposed the item
   (**judgment**, F11-J13).
2. Its result is `{findings, verdict}` with one of three verdicts. A `research` row
   that serves a steer ([flow 2 §8](flow-02-decisions.md#8-what-the-driver-can-do))
   returns `{findings}` only, since the decision already exists.
   - `clear-goal`: one good solution. The core creates the goal.
   - `question`: several solutions are possible. The result carries them in
     flow 2's `questions[]`, and the `decision-drafter` writes the decision.
   - `none`: the item should not be built. The reason is recorded.
3. The decision follows flow 2's normal rules, its defaults included. Its options
   carry no rows, because the goal that would hold them does not exist yet, so the
   ruling is carried as `work-only`. Once no decision holds the item
   ([§5.2](#52-items)), the core dispatches the `ingest` job again for that one item,
   with the answers added. The item records these rulings, and the goal or row it leads to
   rests on them ([§1.4](#14-goal)). What happens when the driver later replaces one
   is in [§5.6](#56-when-a-ruling-behind-an-item-is-replaced) (**judgment**,
   F11-J13).
4. After 2 research rounds an item that is still `unclear` goes back to its
   author: the state is `returned`, with an alert to the driver. The driver
   submits a clearer text (**judgment**, F11-J13).

### 5.4 Where a new goal goes

A goal joins the current or the next milestone (confirmed, round 9). The driver
may name either. Without a name (**judgment**, F11-J14):

- **from the ingest:** the active milestone, or the next `pending` one when the
  current milestone is `releasing`;
- **from the planner:** the active milestone only while every goal it had is
  `withdrawn` or it never had one, and otherwise the next `pending` one. A planner that kept adding goals to the
  active milestone would move its end away each time it ran.

When no milestone can take the goal, the core refuses `ingest.submitted`, starts no
survey for proposals, and raises the alert `no-next-milestone`. An item that is read
again and finds no milestone is `returned`.

### 5.5 Item states

(**judgment**, F11-J24.) Every state that waits has an exit for each way its subject
can end.

| state | it waits for | leaves to |
|---|---|---|
| `reading` | the `ingest` job for this item, after an answer. The first reading is the document's own job | by the verdict of [§5.2](#52-items): `judging`, `goal-created`, `joined`, `task-created`, `researching`, `none` or `refused`. `deciding` if it covers a decision that holds it. `returned` if it is still `unclear` after 2 research rounds. A job that fails at its cap starts again after 6 h, with an alert ([§2](#2-when-a-generator-runs)) |
| `researching` | its research row | by the result: `judging`, `goal-created`, `deciding` or `none`. If the work of the row moved to another row, the item stays and follows it as the hold of a decision follows its trigger ([flow 2 §2](flow-02-decisions.md#2-states-and-transitions), F2-J21): to the row that `finished_by` names, which is a `research` row too ([flow 2 §4](flow-02-decisions.md#4-drafting)), or to the one successor under a replaced ruling. If it cannot follow, or the row was dropped with no row for its work: `returned` |
| `deciding` | every decision that the research raised or that its verdict covers, while it holds the item ([§5.2](#52-items)) | none holds it: `reading`. The test that lets the item in is the test that lets it out, so a decision that is unrated with a default still in force cannot send it back and forth. One superseded by D-m: the item follows D-m, and the same test says whether D-m holds it. One closed with no option: `returned`, and the subject of the item's other decisions has ended. Those that have no ruling and are the driver's close (`item-returned`). The user's stay open ([flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision)) |
| `judging` | the duplicate pass on its proposed goal | `duplicate` when the verdict names a goal; in every other case, a failed judge included, `goal-created` |

The final states are `goal-created`, `joined`, `task-created`, `duplicate`, `none`,
`refused` and `returned`. The record names the goal, task or decision, and the
reason. **Input never disappears in silence**: `returned`, and `refused` for an item
that the driver submitted, raise the alert `ingest-returned` with the reason. A
final item leaves its state only by
[§5.6](#56-when-a-ruling-behind-an-item-is-replaced).

### 5.6 When a ruling behind an item is replaced

(**judgment**, F11-J25.) An item is *stale* when it was read with a ruling that has
been replaced since. [Flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row) has then
dropped the unstarted rows of that ruling and created the revert rows. For a stale
item, in any state, the core does the rest:

1. **It ends what is under way.** A live `ingest` or `judge` job of the item is
   cancelled. Its research row is dropped, or if it is running, finishes with a result
   that nothing uses. Decisions that the item raised after the replaced one, and that are
   not `answered`, are closed (`item-reread`) if they are the driver's. The user's stay open,
   and the new reading waits for one that it covers ([§5.2](#52-items)). If one of them has
   a ruling, that ruling ends by the same tables of flow 2 whether the decision closes or
   stays, so **its own undo plan runs too**. This happens in the
   pass of the replacement, before anything launches. The revert rows of the replaced
   decision, and the rows that need it, get an `ended` edge on these later revert rows, so
   the later work is undone first. A later decision that is `answered` stays. The rows
   built on it also need the replaced decision, so its revert rows list them.
2. **It takes back what the item added to a goal**, by the goal's state:

   | goal | what the core does |
   |---|---|
   | `open` | removes the criteria and spec ids that came from this item. If the goal has none left, the core withdraws it. Otherwise the goal goes on without them. So a goal that the driver or another item also uses is never withdrawn |
   | `closing` | waits for the check's result, or for the way out of [§6.1](#61-states), and then acts by the new state. This comes before a re-plan |
   | `closed` | leaves it closed, since a milestone may have ended on it. The merged work is undone by the revert rows, in the maintenance lane. The item's spec ids go from built to `not-built` |
   | `withdrawn` | nothing |

3. **It reads the item again** with the new answer and with the item's other answers that
   still stand, in the state `reading`, and the
   count of research rounds starts at zero. A new goal takes the old goal's milestone
   while that one is `active` or `pending`, and otherwise follows
   [§5.4](#54-where-a-new-goal-goes). The duplicate pass leaves out goals that this
   item created before. The rows of the new ruling wait for the revert rows, by flow
   2's `ended` edges.

Staleness is computed from the ruling numbers, so a crash between two steps loses
nothing.

## 6. Goals

### 6.1 States

`open`, `closing` and `closed` (confirmed, J26), plus **`withdrawn`**: the
driver gives the goal up (**judgment**, F11-J15). Without it, a goal that turns
out to be wrong would keep its milestone open forever.

| from → to | trigger | guard | action | label |
|---|---|---|---|---|
| (new) → `open` | the driver's command, or an ingest or planner item | §1.4, §5.2; the milestone is `pending` or `active` | — | confirmed (rounds 7, 7b, 8b) |
| `open` → `closing` | the last open task finishes | every linked task is `done` or `dropped`; at least one became `done` since the last failed check; no planner job or proposal of the goal is live, and the goal waits for no decision ([§6.3](#63-every-way-a-row-of-a-goal-is-made)) | the exit check starts | confirmed (J26); "since the last failed check" and the last two conditions **judgment** (F11-J15) |
| `closing` → `closed` | the check passes | §7; the goal waits for no decision ([§6.3](#63-every-way-a-row-of-a-goal-is-made)) | spec status written; a task per known fault | confirmed (round 7); the guard on decisions **judgment** (F11-J32) |
| `closing` → `open` | the check fails | — | §6.2 dispatches `replan` | confirmed (round 7b, J43) |
| `closing` → `open` | computed: the goal comes to wait for a decision (§6.3) | none | a live check job is cancelled, with the kill reason `superseded`, and no result of this check is applied. §6.2 does nothing while the goal waits. `goal.state_changed` has the reason `waits-for-decision` | judgment (F11-J32) |
| `open` → `withdrawn` | the driver's command, or the core when its last criterion is taken back ([§5.6](#56-when-a-ruling-behind-an-item-is-replaced)) | a reason is given | the goal's `queued`, `paused` and `blocked` rows are dropped (`goal-withdrawn`), and the decisions whose subject is the goal and that have no ruling are closed if they are the driver's. The user's stay open ([flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision)). Running rows finish (below) | judgment (F11-J15, F11-J25) |
| `closing` → `closing` | the driver changes `exit_check` | no check job is live | the new check starts, with the next `check_no` | judgment (F11-J26) |
| `closing` → `withdrawn` | the driver's command | no check job is live | as from `open` | judgment (F11-J26) |
| `closed` → `open` | a failed regression fix | — | — | [v1] (§9) |

"Since the last failed check" is needed because a goal returns to `open` with
all its tasks finished. By J26 alone it would enter `closing` again in the same
pass, and the check would repeat without end.

The guard on decisions is the rule of [§6.3](#63-every-way-a-row-of-a-goal-is-made). A
ruling can create rows for the goal, and a row on a `closed` goal is refused (J32). So a
goal does not close on a suspended default.

**The guard holds on the way in and on the way out** (**judgment**, F11-J32). A goal can
come to wait after it entered `closing`: a mark suspends a default about it, a replacement
ends one, or the check's own result carries a question, which is a decision with the goal
as its subject ([flow 2 §3](flow-02-decisions.md#3-raising-a-question)). The goal then goes
back to `open` in the same pass, before a result is applied, also a passing one. It does
not count as a failed check. So the rows of the answer link the goal, and when the last of
them finishes, the goal enters `closing` again and a new check starts with the next
`check_no`. If the ruling makes no row, the goal enters `closing` as soon as it waits no
more. The price is one check that runs twice.

A `closing` goal accepts no task and no edit of its criteria. While an agent check
runs, it accepts nothing from the driver, who waits for the result. **While no check job is
live, `exit_check` can be changed and the goal can be withdrawn** (F11-J26). That is
the case for a static check that waits for a CI run, and for an agent check whose job
failed and waits for its next start. Without this a check that never reports would
hold the goal and its milestone for ever.

**Running rows of a withdrawn goal** finish and merge (**judgment**, F11-J28). Their
follow-ups go to the maintenance lane, since J32 refuses a row on this goal, as
[flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out) does for carried rows. A
follow-up of a replaced ruling is dropped instead. A running row that would return to
`queued` or become `blocked` is dropped (`goal-withdrawn`).

**Built** (2026-12-26): the events `goal.changed` and `goal.withdrawn` with their checks, and what a
withdrawal does. No command records either yet. Nothing makes a goal `closing` or `closed`.

- **An edit** (**judgment**, F11-J41) can rename an `open` goal, move it to a milestone that is `pending` or
  `active`, and add and remove criteria. An edit that changes nothing is refused. So is the removal of the
  last criterion, and the refusal names the withdrawal. `goal.changed` has whole lists.
  `State::edited` makes it of an edit by criterion and of the goal as it is when the event is recorded, so
  two edits at once both count.
- **A move** is refused when a row that keeps a milestone would then wait for a later one (F4-J22,
  F11-J42). A running row of the goal goes on, and the others wait for the new milestone.
- **A withdrawal** (**judgment**, F11-J40) needs a reason of at most 1,000 characters. The rows end by the rule that
  also ends those of a replaced ruling (`rules/old_rulings.rs`), with their jobs and pull requests. A hard
  STOP does not hold that. The pull request of a *running* row goes on: one that is armed or in the merge queue merges,
  and its reviews and repairs go on. That of a row that does not run is closed with the row, also when a person armed it.
  GitHub can merge it before the core closes it, and `dep-dropped` then names the merge to what waits for the row.
- **A follow-up that goes with the goal** can report something that has nothing to do with the goal, such as a bug. The
  alert `follow-ups-dropped` names it with its title, as for a replaced option ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row)).
- **A replaced option** is undone also when the goal of its work is withdrawn, and work of the goal that was done comes back as maintenance
  ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row), F2-J179).
- **What waits for a dropped row** over a `done` edge raises `dep-dropped`, which names the goal, until a
  person removes the edge. An `ended` edge is met.
- **A row of no goal or of another one that ended as a duplicate** of a dropped row is named by `duplicates-dropped`
  (F4-J107).
- **A question about a dropped row** follows [flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision):
  the redesign of the driver closes as `original-dropped`, and that of the user stays open.

### 6.2 The goal rule: a goal is never idle

An `open` goal of the **active** milestone is *idle* when it has no non-terminal task
and it cannot enter `closing`. An item of the goal, a spec id or a criterion, is
*uncovered* when no row of the goal has covered it and no planner result has named it in
`already_met`. A row that was dropped as `ruling-replaced` does not count. The core acts
in the same pass (**judgment**, F11-J16):

1. the goal has uncovered items: a planner job in mode `decompose` for those items, idle
   or not. This covers a new goal, an item that was added after the goal was planned, and
   an item whose rows went with a replaced ruling;
2. otherwise, if the goal is idle: a planner job in mode `replan`, with the reason
   `check-failed` or `all-dropped`;
3. instead of either, a **redesign decision** in two cases. The planner's last
   result since the goal's last decision made no row (confirmed, J43). Or
   GOAL_REPLAN_MAX (2) re-plans since the goal's creation or its last decision
   have not closed it.

**The core does none of the three** while a planner job or a proposal of the goal is live,
or while the goal waits for a decision ([§6.3](#63-every-way-a-row-of-a-goal-is-made)).

Item 3's limit copies the fixer ladder's backstop of 2 investigator cycles
(G14). It is not a stop. The decision has flow 2's source `goal-redesign` and is
rated and judged like any other (confirmed 2026-12-22, "Rate and judge them").
Its ruling creates tasks that link the goal, so the goal is no longer idle, and
the count starts again. The driver can also withdraw the goal.

This is one rule computed from state. It covers a new goal, a failed check, a
goal whose tasks were all dropped, and a crash between any two steps.

Goals of a `pending` milestone are not decomposed. Their tasks could not launch,
and the plan would be old by the time they could.

### 6.3 Every way a row of a goal is made

Three reviews each found work that was created around a decision which the user had not
answered, each time by another path. A guard per path does not end that. So one rule
covers every path, and the table below is the list of them (**judgment**, F11-J31). A new
job or rule that makes a row for a goal needs a line in it.

**A decision is *about a goal*** when one of these holds:

- the goal is its subject, or its subject is a row that links the goal;
- a row that links the goal names it in `needs`;
- a spec id or a criterion of the goal rests on it ([§1.4](#14-goal)).

The state of the row does not matter. A row that is `done` or was dropped still counts
(F11-J30). A decision that was superseded hands all three to the decision that replaced
it, as a need follows it ([flow 2 §1.1](flow-02-decisions.md#11-decision)).

**A goal *waits for a decision*** while a decision about it is not closed and has no
ruling in force: it has no ruling yet, or its default is suspended.

**The rule.** *The core plans nothing for a goal that waits for a decision. A row that
it makes for the goal without planning takes the `needs` of the ruling or the row that
it comes from.* To plan is to read the goal's items and propose rows for them, or to
judge them done.

| path | what it makes | what the rule says |
|---|---|---|
| **Planned** | | |
| `decompose` ([§6.2](#62-the-goal-rule-a-goal-is-never-idle), item 1): a new goal, an item added by `join-goal` or `core goal edit`, an item whose rows went with a replaced ruling | planner rows | not while the goal waits. Each row gets `needs` on every decision about the goal that is not `answered`, and the fields of [§1.4](#14-goal) for the decisions behind its items |
| `replan` (§6.2, item 2) | planner rows | the same |
| a goal redesign (§6.2, item 3) | a decision. Its rows are carried rows | not raised while the goal waits. Its rows are planned for the whole goal, so they get the `needs` of a planned row too, and they cover the items that the goal had when the draft was ordered ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)) |
| the exit check ([§6.1](#61-states), [§7](#7-exit-check)) | the close, and fault rows, which link no goal | does not start while the goal waits. A goal that comes to wait while it is `closing` goes back to `open`, and no result is applied (§6.1) |
| `survey` ([§3.1](#31-planner-tier-complex)) | proposed goals, as items. No row | the core refuses `tasks[]` in its result. Its items follow [§5.2](#52-items), so one that covers a decision waits |
| **Not planned** | | |
| a ruling ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)), also of a redesign | the option's rows | `needs` on the decision, the `needs` of its subject row and, but for a `research` row, its `covers`, and the fields of §1.4. So an item whose row was redesigned stays covered, and no `decompose` starts for it |
| `follow_ups[]` and `finished_by` | a follow-up | the `needs` and the rulings of the row it comes from |
| a copy ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row)) | one row | the `needs` and the `covers` of its original. It is `paused` if the original was. It is `blocked` only for a redesign decision about the original that is still open, and `queued` otherwise |
| a revert row (flow 2 §7.1) | work that undoes | none. It builds nothing new, and it must not wait for the ruling that it undoes |
| the research row of a steer ([flow 2 §8](flow-02-decisions.md#8-what-the-driver-can-do)) | a read-only row | none. It writes no code |
| **Typed in** | | |
| `core task add` with a goal | the driver's row | the `needs` of §1.4. The core reads no text, so it cannot see more. This is left to the driver's instructions ([flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision)) |
| **Adds an item and no row** | | |
| `join-goal`, `core goal edit`, a second reading ([§5.6](#56-when-a-ruling-behind-an-item-is-replaced)) | a spec id or a criterion | the item is uncovered and waits for its `decompose`. An ingest item that covers the decision waits before that ([§5.2](#52-items)) |

**A planned row needs every decision about its goal that can still change.** By the rule
each of them is in force when the row is made. If one is suspended later, the row waits
with the others, and if its ruling is replaced,
[flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row) finds the row. Without
this a re-plan made under a default would go on building after a mark had handed that
default to the user.

**The price** has two parts. An item that is added while the goal waits is planned only
after the ruling, also when it has nothing to do with the question. The core cannot tell,
because it reads no text. Rows that exist keep running, so the goal does not stop. The user
or the driver ends the wait with an answer or a withdrawal.

The second part comes from the `needs` of a planned row. A planned row needs every decision
about its goal that is not `answered`, so it launches with the default of each one, and
`ran_with[]` records that. When the driver later overrides one such default, however small,
[flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row) treats every planned row of
the goal that ran since as a row of the replaced ruling. The revert rows list its work,
and a copy does it again. The core cannot tell which of those rows used the option. Answering a
default before the goal is planned further ends this, because a planned row does not need
an `answered` decision.

**Built** (2026-12-27), in `goal/decisions.rs`. No command makes a goal yet, so no log has a row of one:

- **The decisions about a goal** by the subject and the `needs` of its rows, whether the goal waits for one of them,
  what a planned row needs, and which items nobody covers. The planner, the goal rule and the exit check are to
  ask these functions.
- **Each line of the table that is not planned.** The rows of a ruling go to the goal that the entry names, and they
  cover the items of the subject when they are in the same goal. One of the kind `research` covers nothing, because it
  delivers no code (**judgment**, F11-J43). A copy covers what its
  original covers. A row that a run leaves behind, a fix row and the research row of a steer are of the goal and cover nothing,
  because the row that they come from still does. An undo has no goal (F2-J179).
- **`fault_of`** goes with the work, as `needs` do (**judgment**, F11-J44).

Not built: every planned line, a goal or an item as what a decision is about, and the rows that `core task add`
makes for a goal.

## 7. Exit check

Every goal has one (confirmed, G21). It asks one question: does the integration
branch deliver this goal's spec ids and criteria? It does not ask whether the
repo meets its release bar. That is the release run's question (§8).

**Agent check, the default** (tier `complex`, confirmed, G25). The core
dispatches an `exit-check` job at the integration branch's head. The daemon
attests the commit it checked. The payload of
[flow 5 §5.4](flow-05-jobs-and-runtimes.md#54-exit-check-payload-mwe-flow-11)
gains two fields (**judgment**, F11-J17). The job is told the decisions about the goal, as
`decompose` and `replan` are, so that it does not ask an answered question again
(**judgment**, F11-J32):

- `per_criterion[]`, with the shape of `per_spec_id[]`: `{criterion_id, met,
  evidence[]}`;
- `known_faults[]`, at most 20 task shapes with evidence.

The core refuses, as an `invalid-result`:

- a pass that lacks evidence for any spec id or criterion (confirmed for spec
  ids, G25);
- a pass with an item that is not `met`;
- a fail that names no unmet item.

**Static check.** The MWE builds one predicate of the closed set (G25):
`ci_job_green(workflow, job)`. It reads the job in the newest completed run on
the integration branch at or after the goal's last merge, and it waits while no
such run exists. A cancelled or skipped job is no result. Two rules keep a wrong name
from holding the goal (**judgment**, F11-J26):

- **At creation**, and when `exit_check` is edited, the core looks for the workflow
  and the job in the runs of the integration branch, and records in the event whether
  it found them. If it did not, it refuses the command. `--new-job` accepts a job that
  does not exist yet, because a goal may be the one that adds it.
- **While it waits** for more than CHECK_WAIT_H (48 h, two rounds of a daily
  workflow), the alert `exit-check-waiting` names the goal, the workflow and the
  job. The driver starts the workflow, changes `exit_check` or withdraws the goal
  ([§6.1](#61-states)).

The other predicates and `repo_check` are [v1] (**judgment**, F11-J18). A static check
finds no faults. A goal closed by one has its spec ids marked *verified built*,
and a goal closed by the agent check *judged built* (confirmed, round 8).

### 7.1 Closing below the release bar

A goal may close below the release bar, with its known faults as tracked tasks
(confirmed 2026-12-22: "a goal can be done without meeting the release gate
bar"). In detail (**judgment**, F11-J19):

- **What never drops:** the merge gates, which every PR of the goal passed, and
  the goal's own items. An unmet item is a fail, not a fault. To close without
  it, the driver removes the item from the goal.
- **What may be open:** any other defect the check found, such as a thin test, a
  surviving mutant or a slow path.
- **Each fault becomes a row in the transaction that closes the goal.** So a
  goal never closes with a fault that nobody tracks. The row carries `fault_of:
  GL-n` for traceability, as `regression_of` does (J42). It links no `goal`,
  because the goal is closed. It is in the maintenance lane at P2, beside goal
  work.
- Fault rows skip the judging pass. Closing would otherwise wait for a judge,
  and a wrong verdict would lose the fault.
- The driver can record a fault itself: `core task add --maintenance --fault-of
  GL-n`.

## 8. Milestones and the release gate

### 8.1 States

**Judgment**, F11-J20, on the confirmed linear sequence and the confirmed
release condition:

| state | meaning |
|---|---|
| `pending` | after the current milestone. It takes goals, and none of their tasks launches |
| `active` | its goals are worked on |
| `releasing` | every goal is `closed` or `withdrawn`; the release run decides. It takes no goals |
| `done` | the release run passed. It never reopens |

| from → to | trigger | guard |
|---|---|---|
| `pending` → `active` | the milestone before it is `done`, or it is the first | — |
| `active` → `releasing` | computed | at least one goal is `closed`; every other is `closed` or `withdrawn`; and nothing can still add a goal to it: no live ingest or planner job for it, and no item aimed at it in `reading`, `researching`, `deciding` or `judging` ([§5.5](#55-item-states)), or stale |
| `releasing` → `done` | the release run passed for every repo of its `closed` goals | the run's commit is at or after the head at which the milestone entered `releasing` |

**A pending milestone's tasks wait**, with flow 4's binding `milestone`. For that
filter a milestone is *reached* once it is `active`. The user said that moving
on "is going to be impossible by design". Without this filter the scheduler
would fill free capacity from the next milestone, because the fill mandate asks
for it. While a milestone is `releasing`, the maintenance lane keeps running, and
the planner proposes goals for the next milestone.

When the last milestone is `done`, the alert `no-next-milestone` asks the driver
for the next one. The factory keeps doing maintenance work.

**Built** (2026-12-26): the first milestone that is not `done` becomes `active` in the pass that
makes it so (`rules/milestones.rs`), and the rows of a later one wait. **`releasing` comes with the release run** (**judgment**,
F11-J34). Until then a milestone stays `active` when its goals are closed, and takes new ones.
Nothing could end `releasing` before the release run exists, so the first milestone would
take no goals and let no later one start. The user's guard holds either way: no milestone ends
without a release run that passed. **The price:** until unit 15 builds the release run, only the first
milestone is ever worked on. A goal of a later one waits, also when nothing else is left to do.

**A decision *holds a milestone*** while the milestone cannot become `done` before the
decision is settled (**judgment**, F11-J33). The guards above give three ways, and this
list is the only statement of them:

| what keeps the milestone | the decision holds it when |
|---|---|
| a goal of the milestone that is `open` or `closing` | the goal waits for the decision ([§6.3](#63-every-way-a-row-of-a-goal-is-made)), or an unfinished row of the goal waits for it |
| an ingest item aimed at the milestone | the item is `deciding` and the decision holds it ([§5.2](#52-items)), or it is `researching` and its research row waits for the decision |
| a release row of the milestone, or one of its follow-ups or named duplicates ([§8.2](#82-the-release-run), step 5) | that row is unfinished and waits for the decision |

"Waits for the decision" is the test of
[flow 2 §2](flow-02-decisions.md#2-states-and-transitions). Three rules read this list. A
hold on a row of a later milestone is refused while its decision holds an earlier one
(flow 2 §2), because the row could never launch. And the list "Most blocking" puts first
the decisions that hold the current milestone
([flow 2 §9](flow-02-decisions.md#9-blocked-on-you-two-views)). The third reads its first
column: a row that keeps a milestone never waits in silence for a row of a later one
([flow 4 §2](flow-04-scheduling.md#2-waiting-filters), F4-J22). A new guard on a milestone
state needs a line here.

**Built** (2026-12-27): the first line, for the hold ([flow 2 §2](flow-02-decisions.md#2-states-and-transitions)).
Milestones can hold each other in a circle: D-1 holds M-2, a row of M-3 waits for that, and a row of M-1 waits for
the row of M-3. So D-1 holds M-1 too. `State::first_milestone_held_by` finds the first one of all, and a row that
waits for any later one never starts before the answer. The other two lines come with ingest and with the release run.

### 8.2 The release run

While a milestone is `releasing`, the core does this per repo (**judgment**,
F11-J21):

1. **Start.** When the integration branch is green and no release row (step 4)
   is open, the core records `release.run_requested`. It then dispatches the
   workflow on the integration branch. As with every GitHub write, it reads
   first: a dispatched run of this workflow that was created after the request
   is adopted, not repeated (F6-J3).
2. **Read.** The GitHub reader records `gh.release_run_observed` on change, at
   the cadence of [flow 6 §6](flow-06-landing.md#6-reading-github-the-truth-the-cadence-the-rate-limit-s).
   The run's head can be newer than the head at the request. It still contains
   every merged goal, because the branch only moves forward.
3. **Pass.** The gate job succeeded. The repo's part is done.
4. **Red.** The core creates **one** release row per red run: maintenance lane,
   P1, a failing signal for the outranking set, with `release_red_of:
   {milestone, repo, run_id}`. It lists the failed jobs and the open `fault_of` rows, since one of those may
   be the cause. A worker that finds that ends with `hold: duplicate`, and the
   wait moves to the named row. The worker splits larger work into follow-ups,
   which carry the same link.
5. **Again.** When that row, its follow-ups and any named duplicate are
   terminal, step 1 runs again.
6. **A cancelled run, or one without a gate job result,** is started again
   once per head. A second one raises the alert `release-run-stuck`.
7. **Three red runs in a row** raise the alert `release-red-repeat`. The loop
   continues, and the driver sees that it does not converge.

A repo without a `release_gate` raises the alert `release-gate-missing`, and the
milestone waits. The core does not refuse the milestone earlier, because the
first milestone of a repo may be the one that builds its release workflow.

**The run publishes nothing.** Tag, release and deploy come after a pass and
belong to the
[release path](../06-building-blocks.md#factory-factory-and-the-release-path)
of step 3. The experiment lost the tag v0.2.0 to a migration race found only
after tagging (E3 12-10). The release-environment approval stays the only go
for a deploy (confirmed, J70) and is no part of the milestone's condition.

**J70's preconditions do not apply to this run.** They ask for no open task PR,
and the maintenance lane always has some. The run is tied to one commit, so open
PRs do not affect it. J70 still governs the release itself (F11-J21).

**No override.** No command marks a milestone `done`. If the gate itself is
wrong, the driver changes the workflow through a PR, which passes the merge
gates.

## 9. What waits for v1

- The generators `security-review` and `e2e-growth`, generators the user
  defines, and a UI with dropdowns for the cadence (confirmed, Q1 and Q3).
- `hard-stop` and `continue`; the remaining static predicates; `repo_check`.
- **Regressions of a closed goal** (`regression_of`, `rerun`, `closed` →
  `open`; J42, J68). They start from a late red, which is [v1] in
  [flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red), or from a
  scheduled static re-check. In the MWE a red integration branch raises flow 6's
  alert, and the release run catches the rest.
- The drift report and the generated spec pages (J34). The MWE stores the status
  per spec id.
- The retro that reads the flags and reviews generator output (flow 9).

## 10. What this flow uses from other flows

All of these were settled when the four flows were made to agree (2026-12-22).

| flow | defines |
|---|---|
| 2 | `rulings[]` on a row, its inheritance, and the replacement of a ruling ([§6](flow-02-decisions.md#6-carrying-a-ruling-out), [§7](flow-02-decisions.md#7-replacing-a-ruling)). The source `goal-redesign` for both cases of §6.2 item 3 ([§3](flow-02-decisions.md#3-raising-a-question)). Entries without `rows[]` for an ingest item ([§4](flow-02-decisions.md#4-drafting)). The judgment record with its kinds, and the `judge` modes ([§1.4](flow-02-decisions.md#14-judgment-record)) |
| 4 | The order: `release-red` is a failing signal, and generated rows sort by priority and are never small work ([§3](flow-04-scheduling.md#3-the-total-order)). `ended` edges, and what happens to a dep whose task is dropped ([§2](flow-04-scheduling.md#2-waiting-filters)) |
| 5 | The job kinds, their tiers, the optional `subject`, and TOKEN_BUDGET 400k for these read-only jobs ([§1.1](flow-05-jobs-and-runtimes.md#11-job-and-job-kinds), [§8.1](flow-05-jobs-and-runtimes.md#81-counting); values F11-J10) |
| 6 | The one GitHub reader, which also reads the release run and `gh.job_observed` ([§6](flow-06-landing.md#6-reading-github-the-truth-the-cadence-the-rate-limit-s)). P3 protects the spec ids of every goal that is not `withdrawn` ([§4](flow-06-landing.md#4-lander-pre-check)) |
| 8 | The surgery bug. It has no dedupe key, and the driver names an existing bug itself ([§7.1](flow-08-recovery.md#71-the-surgery-record-mwe)) |

## 11. Event catalogue

Inputs and decisions as in
[flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue) (**judgment**,
F11-J22). `goal.created` is an input when the driver's command makes it and a
decision otherwise, as `task.created` already is.

| event | type | producer | fields |
|---|---|---|---|
| `generator.configured` | input | driver / user | `generator_id`, `kind`, `enabled`, `cadence`, `priority`, `goal_rule` |
| `generator.run_started` | decision | core | `generator_id`, `repo`, `run_no`, `cause` (`interval` \| `on_dry` \| `milestone_without_open_goal`), `job_id` |
| `generator.run_skipped` | decision | core | `generator_id`, `repo`, `run_no`, `reason` (`no-change`) |
| `generator.run_finished` | decision | core | `generator_id`, `repo`, `run_no`, `outcome` (`applied` \| `job-failed`), `proposals`, `reviewed_head?` |
| `proposal.recorded` | decision | core | `proposal_id`, `job_id`, `dedupe_key?`, `near[]`, `goal?`, `task` (the task shape) |
| `proposal.resolved` | decision | core | `proposal_id`, `state` (`created` \| `duplicate` \| `refused`), `task_id?`, `by` (`exact-key` \| `no-match` \| `judge` \| `judge-failed`) |
| `task.evidence_added` | decision | core | `task_id`, `from` (a proposal or a surgery), `evidence[]` |
| `judgment.recorded` / `judgment.flagged` | decision / input | core / driver | flow 2's events, kinds `duplicate`, `ingest` and `exit-check` |
| `ingest.submitted` | input | driver / user | `ingest_id`, `repo`, `text`, `milestone?` |
| `ingest.item_state_changed` | decision | core | `item_id`, `state` ([§5.5](#55-item-states)), `title`, `verdict?`, `goal_id?`, `task_id?`, `decision_ids[]`, `rulings[]`, `reason?` |
| `goal.created` | input / decision | driver / core | `goal_id`, `name`, `repo`, `milestone`, `spec_ids[]`, `acceptance[]`, each with `from`, `exit_check` with `job_found?`, `source` |
| `goal.changed` | input / decision | driver / core (`join-goal`, or criteria taken back, §5.6) | `goal_id`, the changed fields: `name`, `milestone`, `spec_ids`, `acceptance`, `exit_check`, and `source` |
| `goal.withdrawn` | input / decision | driver / core (§5.6) | `goal_id`, `reason`, `source` |
| `goal.state_changed` | decision | core | `goal_id`, `from`, `to`, `reason`. From `closing` to `open` the reason is `check-failed` or `waits-for-decision` ([§6.1](#61-states)) |
| `goal.check_started` | decision | core | `goal_id`, `check_no`, `check`, `job_id?` |
| `goal.check_recorded` | decision | core | `goal_id`, `check_no`, `pass`, `checked_sha`, `items[]`, `fault_tasks[]` |
| `gh.job_observed` | input | GitHub via core | `repo`, `workflow`, `job`, `head_sha`, `conclusion`, `run_id` (for `ci_job_green`) |
| `spec.status_set` | decision | core | `repo`, `spec_id`, `status` (`judged-built` \| `verified-built` \| `not-built`, §5.6), `goal_id`, `check_no` |
| `milestone.created` | input | driver / user | `milestone_id`, `name`, `after?`, `proceed` |
| `milestone.state_changed` | decision | core | `milestone_id`, `from`, `to`, `heads{repo: sha}?` |
| `repo.release_gate_set` | input | driver / user | `repo`, `workflow`, `job` |
| `release.run_requested` | decision | core | `milestone_id`, `repo`, `workflow`, `ref`, `request_no`, `head_sha` |
| `gh.release_run_observed` | input | GitHub via core | `repo`, `workflow`, `run_id`, `head_sha`, `status`, `gate_conclusion?`, `failed_jobs[]` |
| `alert.raised` | decision | core | new kinds: `no-next-milestone`, `release-gate-missing`, `release-run-stuck`, `release-red-repeat`, `ingest-returned`, `subject-job-failed`, `exit-check-waiting` |

`task.created` v4 has `covers[]` and `fault_of` (built, 2026-12-27). A stored v3 reads with neither. It
gains sources: `generator {generator_id, run_no}`, `planner
{job_id}`, `ingest {item_id}`, `fault {goal_id}` and `release-red {milestone,
repo, run_id}`. Only `generator` rows, and the follow-ups of such rows, count as generated in flow 4's order. The row of a
quality finding also carries `dedupe_key`, `category` and `severity`. Flow 4
reads the last two: a `security` finding of `high` or `critical` severity
outranks goal work (confirmed, round 9). No source is built yet. Each comes with the rule that makes its rows.

## 12. Refusals

1. **A generator config with an unknown kind, priority P0, an unknown trigger,
   no cadence at all, or free code or a free prompt** — refused (confirmed, no
   free code in config; the rest judgment, F11-J2).
2. **A second live run of one generator on one repo** — no code path
   (judgment, F11-J7).
3. **A limit on the open rows of a generator** — no code path (confirmed, Q2
   follow-up).
4. **A dedupe key built from a title, a claim or any other wording** — no code
   path (confirmed, no string-scanning, Q2 of 2026-12-13).
5. **A proposal dropped as a duplicate without an exact key match or a
   `duplicate` verdict that names a row** — no code path (settled reading,
   2026-12-22).
6. **A judging pass by the job that wrote the proposals** — no code path
   (settled reading, 2026-12-22).
7. **A task that links a goal that is not `open`** — refused (confirmed, J32).
8. **A goal without a spec id and without a criterion** — refused (judgment,
   F11-J4). **A spec id that does not exist exactly once** — refused (confirmed,
   J34).
9. **A proposed goal that covers a user-paused row or a `held` decision** —
   refused (confirmed, J48).
10. **A pass without evidence for every spec id and criterion** — refused
    (confirmed, G25; criteria judgment, F11-J17).
11. **A goal closed with a fault that has no row** — no code path (judgment,
    F11-J19).
12. **Launching a task of a `pending` milestone** — refused, binding reason
    `milestone` (judgment, F11-J20).
13. **A milestone set `done` by a command, or without a passed release run** —
    no code path (confirmed, "impossible by design").
14. **A goal added to a `releasing` or `done` milestone** — refused (judgment,
    F11-J20).
15. **A planner or ingest job that creates a goal, a row or a milestone state
    itself** — no code path. Results propose, the core applies (confirmed).
16. **A goal row without `needs` on the decisions it rests on** — no code path, except
    for a decision closed with no option (judgment, F11-J24).
17. **Withdrawing a goal for a replaced ruling while it holds a criterion from
    elsewhere** — no code path (judgment, F11-J25).
18. **A static check on a job that no run shows, without `--new-job`** — refused
    (judgment, F11-J26).
19. **An item that ends with no goal, task, reason or alert** — no code path
    (judgment, F11-J24).
20. **A goal, a criterion or a row from an item that covers an unanswered decision of the
    user's, in any state of that decision** — no code path. The item waits (judgment,
    F11-J29).
21. **A `decompose`, a `replan`, a goal redesign or an exit check for a goal that waits
    for a decision**: no code path. No kind of `decompose` is exempt (judgment, F11-J31;
    F11-J30). **Closing a goal that waits for a decision** has no code path either. The
    goal goes back to `open` (judgment, F11-J32).
22. **A planner row without `needs` on a decision about its goal that is not `answered`**:
    no code path (judgment, F11-J31). A planner row has no `needs` on an `answered`
    decision by this rule. A carried row names its own decision
    ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)).
23. **A `survey` result with `tasks[]`**: refused (judgment, F11-J31).

## 13. Commands and views

The MWE's web page shows decisions only
([04-strategy.md](../04-strategy.md#steps), step 2). The driver uses the CLI.
The layout is **judgment** (F11-J23), and flow 10 draws the v1 pages.

| command | records |
|---|---|
| `core milestone add <name> [--after M-n]` | `milestone.created` |
| `core goal add --repo … --milestone … --name … (--accept <text>… \| --spec-ids …) [--check ci-job:<workflow>/<job> [--new-job]]` | `goal.created` |
| `core goal edit GL-n …`, `core goal withdraw GL-n --reason …` | `goal.changed`, `goal.withdrawn` |
| `core ingest add --repo … --file … [--milestone M-n]` | `ingest.submitted` |
| `core generator set <id> [--enabled …] [--every …] [--triggers …] [--priority …]` | `generator.configured` |
| `core repo release-gate <repo> --workflow … --job …` | `repo.release_gate_set` |
| `core judgment flag <id> --reason …` | `judgment.flagged` |

| view (`core status`) | shows |
|---|---|
| Milestones | the sequence with states; goals closed, closing and open (J31); for `releasing`, the last release run with its failed jobs, the open release row, and the open fault rows |
| Goal | items with met or unmet and their evidence, tasks by state, faults, checks run, re-plans since the last decision, and what it waits for |
| Ingest | each document's items with state, reason and the goal, task or decision they led to |
| Generators | config, last run, next due time, and per run: proposals created, duplicates and refused |
| Judgments | [flow 2's view](flow-02-decisions.md#12-ui-view), filtered on this flow's kinds |

## 14. Judgments introduced by this flow

- **F11-J1** — id prefixes `GL-`, `M-`, `I-`.
- **F11-J2** — the two generators' values; quality findings are maintenance;
  runs per (generator, repo); config checks.
- **F11-J3** — proposals and their states.
- **F11-J4** — `repo` and `acceptance[]` on a goal; at least one item.
- **F11-J5** — the MWE builds only the `release` condition.
- **F11-J6** — a release gate per repo, apart from its merge gates;
  `release_gate {workflow, job}`; the core reads the job. The jobs for factory-core
  were confirmed on 2026-12-22.
- **F11-J7** — due rules: no catch-up, the 6 h limit for both triggers, a skip
  without new commits, one live run.
- **F11-J8** — when several generators are due on a dry queue, the planner goes
  first.
- **F11-J9** — a failed taskless job is started again after 6 h. F6-J34 limits it for a
  `review`.
- **F11-J10** — payload shapes, tiers and limits; the coverage check in
  `decompose`.
- **F11-J11** — the exact key's fields, the near-match sets, one judge job per
  run with at most 30 near matches, and the judging pass for goals.
- **F11-J12** — the ingest verdicts and `covers[]`.
- **F11-J13** — the research row, the second `ingest` job after an answer, and
  the return after 2 rounds.
- **F11-J14** — the default milestone of a new goal.
- **F11-J15** — `withdrawn`; the three added guards on `closing`. The way back when
  the goal comes to wait later is F11-J32.
- **F11-J16** — the idle-goal rule and GOAL_REPLAN_MAX (2). One `decompose` case for
  every uncovered item.
- **F11-J17** — `per_criterion[]`, `known_faults[]` and the result checks.
- **F11-J18** — `ci_job_green` as the MWE's one static predicate.
- **F11-J19** — what a fault may be; `fault_of` rows, P2, maintenance.
- **F11-J20** — milestone states; a milestone is reached once it is `active`.
- **F11-J21** — the release run loop: start, one row per red run, repeat, alerts.
- **F11-J22** — event names and fields.
- **F11-J23** — commands and views.
- **F11-J24** — the item states with their exits; where a criterion came from; a
  goal's rows get `needs` and `rulings[]` from the decisions behind it.
- **F11-J25** — what a replaced ruling takes back from a goal, by the goal's state,
  before the item is read again. A later default of the item ends with it, and its own
  undo plan runs first.
- **F11-J26** — a static check is looked up at creation, alerts after 48 h, and can be
  changed while no check job is live.
- **F11-J27** — a planner proposal that matches a row outside its goal is created, and
  waits for that row only while it can finish on its own.
- **F11-J28** — running rows of a withdrawn goal finish, and their follow-ups are
  maintenance.
- **F11-J29** — an ingest item that covers a decision which is still the user's to make
  waits for it, in every state of that decision. One test says whether a decision holds
  an item, and `deciding` is entered and left by it. `covers[]` is on every verdict that
  makes work.
- **F11-J30**: a decision about a row of a goal is about the goal, also after the row
  ended. The `survey` gets every decision that is not `answered`.
- **F11-J31**: one rule for every row of a goal. A decision is about a goal through its
  subject, through the `needs` of a row of the goal or through an item, and a superseded
  decision hands that on. Nothing is planned for a goal that waits for a decision, also
  not for a new item. A planned row needs every decision about its goal that is not
  `answered`. The table of [§6.3](#63-every-way-a-row-of-a-goal-is-made) lists every
  path. `decompose`, `replan` and the exit check are told the decisions about the goal. A `survey` makes
  no row. The price: an unrelated new item waits, and overriding a default redoes every
  planned row of the goal that ran since.
- **F11-J32**: a goal closes only while it waits for no decision. A `closing` goal that
  comes to wait goes back to `open`, its live check is cancelled, and no result of that
  check is applied.
- **F11-J33**: one list of what lets a decision hold a milestone: a goal, an ingest item
  and a release row. The refusal of a hold across a milestone and the sort of "Most
  blocking" read it.
- **F11-J34** (2026-12-26): a milestone enters `releasing` only once the release run is built. Until
  then it stays `active` and takes goals. The price is that only the first milestone is ever worked on until
  unit 15. Rejected: the state without the run, because it would stop all goal work after the first milestone.
- **F11-J35** (2026-12-26): a new milestone goes to the end, or directly behind the one that it names. It
  never goes before the current one. Rejected: a number for the place, because an event would then have to
  renumber the others.
- **F11-J36** (2026-12-26): `from`, `source` and `exit_check` are stored as an object with a `kind`, so that
  the item, the planner and the static check can come with their own fields and old events still read. A
  criterion has the id `a<n>`, counted in its goal. An id is never given again, also not after its criterion is
  removed, so that a task that covered the old text does not count for a new one.
- **F11-J37** (2026-12-26): a goal takes no spec id until something in the core reads the spec. J34 asks that each id exists
  once, and nobody can check that yet. The event has the field. Rejected: to take the ids unchecked, because a wrong
  one would keep its goal open for ever.
- **F11-J38** (2026-12-26): the limits of a goal: 50 criteria, 2,000 characters for each, 200 for a name. The planner
  and the exit check read all criteria in one page and answer each. A goal with more is several goals.
- **F11-J39** (2026-12-26): the goal that a drafter names in a row of an option stays a text in the event. Drafts
  that were posted before goals had ids can hold any words there. A goal that nobody made means the maintenance
  lane ([flow 2 §6](flow-02-decisions.md#6-carrying-a-ruling-out)) and refuses no draft. Until the rows of an option
  take goals (part G4 of unit 12), the core ignores the name of a goal that exists too, and the row is maintenance.
  That part is built: F11-J43.
- **F11-J40** (2026-12-26, builds F11-J28): one rule ends the rows of a withdrawn goal and those of a replaced
  ruling, and a row of both ends for its ruling. No `core task unstick` starts such a row again. Two kinds of rows
  do not end by it. A fix row follows its pull request, which can still merge. A row that names a duplicate ends as
  one, so what waits for it goes on with the original. A row that ends for its question with
  `finish-needs-decision` hands its work to a follow-up, and that one is maintenance too. So the work goes on after
  the answer although the goal is gone, and a person who does not want it drops the row. A question from a result
  stays open when its row is dropped, as after `core task drop`, because it can be about more than that row.
  **Waits for the answer of the user:** a run that ends for its question *after* the withdrawal hands its work on as
  maintenance, while the row that such a run made just *before* it is dropped with the goal. So the same work goes on or
  ends by the moment of the withdrawal. Until the user answers, that is what the core does.
- **F11-J41** (2026-12-26, adds to F11-J36): the core makes `goal.changed` of an edit by criterion and of the goal
  as it is when the event is recorded. A criterion that stays keeps its text and its place, and each new one takes the number
  after the highest that the goal ever had. Rejected: a whole list from the person, because one made of an older
  goal would take back what another person added since. A reason for a withdrawal has at most 1,000 characters.
- **F11-J42** (2026-12-26, builds F4-J22): the move of a goal is refused for a row that waits for a later milestone after
  the move and did not before. A row that did already refuses no move. Otherwise no goal could move while one row is stuck,
  and a move is one of the ways out. The refusal names the goal that has to move first. When that one is refused in its
  turn for a goal before it, no order works, and the refusal names the commands that end the wait. `core task remove-dep` loses
  the edge, so one command that moves several goals at once is in the plan.
- **F11-J43** (2026-12-27, ends the interim of F11-J39): a row of a ruling links the goal that its entry names, if that goal is
  `open` and of the repo of the decision. Any other name means maintenance, and refuses nothing. The rows of a redesign stay
  in the goal of the original, whatever the entry says (J10). A row covers the items of the subject only when it is in the
  same goal, because the ids of criteria are counted in each goal. A `research` row covers nothing. It only finds something
  out, and an item that nobody builds has to come back to the planner. The page of a draft prints the goal that each row gets,
  and not the name that the drafter wrote.
- **F11-J44** (2026-12-27): `fault_of` goes on to a copy, to the rows of a redesign, to a follow-up and to the row that waits for an
  answer, because these go on with the repair. The rows of another question do not get it. Rejected: `fault_of` on the first
  row alone, because nobody could then see that the fault is still open in another row.
- **F11-J45** (2026-12-27, builds F11-J33 for a hold): `core decision defer` and `core decision steer` are refused when the task would
  wait for a milestone that the decision holds back. A question with such a `held_until` is taken, and its hold ends with
  `cycle` as it begins. The run that asked cannot see the milestones, and a refused result would cost it an attempt.
- **F11-J46** (2026-12-27): a task that *runs* can be waited for, whatever the milestone of its goal is. It goes on also when its
  goal has moved to a later milestone. If it has to start again, it waits for that milestone, and the hold ends with `cycle` then.
- **F11-J47** (2026-12-27): a goal also waits for a decision about it that is `held`, and with that for all that the hold waits for. So a
  decision that such a hold waits for keeps the milestone of the goal, although no row of the goal waits for it. Without this
  D-2, about a goal of M-1, could wait for a row that needs D-1, and D-1 for a row of M-2, and nothing would ever go on.

## Open questions

Each has a reversible default, which this draft uses.

1. **Should the daily quality review run on time while other work fills every host?**
   Its job has its generator's priority, P3. While P1 and P2 work fills every host, a due
   review waits with no limit. The schedule is then in code, but the review can still stop
   running. Default: priority decides, as for its findings, so it waits. Raising the
   generator's priority starts it earlier, but raises its findings too.
2. **May a goal close when the planner finds it already built?** J26 needs at
   least one `done` task, so such a goal goes to a decision (J43). A direct exit
   check would be cheaper. Default: keep J26 and J43.
3. **Should a milestone also wait for its known faults?** The user named one
   gate, the release run. Default: faults that do not make the run red do not
   hold the milestone.

The user answered two others on 2026-12-22. Small generated rows do not outrank goal work,
since their priority decides ([flow 4 §3](flow-04-scheduling.md#3-the-total-order)). The
release run has the jobs of [§1.6](#16-release-gate-of-a-repo). Its workflow must exist
before the first milestone can end.
