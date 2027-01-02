# Flow 2 — Decisions

*Drafted 2026-12-22 for the cut-down MWE
([04-strategy.md, Steps](../04-strategy.md#steps), step 2). Sources:
`STATUS.md`, the entry "Answers to the flow 2, 4, 8 and 11 questions"
(2026-12-22), the entry "Answers to the eight open questions" of the same day, and
the [question list](questions-flows-02-04-08-11.md); glossary [§1.7](../05-glossary.md#17-decisionhold),
[§1.8](../05-glossary.md#18-reversibility),
[§1.12](../05-glossary.md#112-carried_by); [flow 1](flow-01-task-lifecycle.md)
and [flow 5](flow-05-jobs-and-runtimes.md). Where a 2026-12-22 answer differs
from an older doc, this flow follows the answer. **Signed off by the user on 2026-12-22.***

**Labels** are those of [flow 5](flow-05-jobs-and-runtimes.md): `verified`,
`confirmed`, `judgment`. New judgments are numbered F2-J*n* and listed in
[§13](#13-judgments-introduced-by-this-flow). **Scope tags:** the skeleton has no
decisions, so everything here is **[MWE]** unless it is marked **[v1]**.

**Who "you" is** (confirmed 2026-12-22, two loops). The driver is the factory's
user. It keeps the factory running towards its goal, and it works the decision list.
The user sets the direction. So the driver brings two kinds of decision to the user,
`fundamental` and irreversible ones, and only the user answers them (F2-J18). The user
does not see the rest of the list.

"Decision" here means a question with options. The event log's *decision events*
(flow 5 §9) are a different thing: the type column of
[§10](#10-event-catalogue) uses that sense.

## 0. The flow in one paragraph

A job that meets a question it cannot answer puts the question in its typed result.
The core raises a decision, and a `decision-drafter` job writes the options, a
recommendation, the reversibility grades and an undo plan. The core posts that
entry. If the recommended option is `easy` to undo, it applies at once. If it is
`moderate`, a separate judging pass must agree first. A `fundamental` or irreversible
decision stays open until the user answers it, whoever found that it is one. A default or an answer creates queued
rows in the same transaction, and rows that waited on the decision become eligible.
Everything else keeps running meanwhile. The driver answers the other decisions, and
can redirect, override or flag at any time, through recorded commands.

## 1. Objects

### 1.1 Decision

| field | meaning | label |
|---|---|---|
| `decision_id` | `D-<n>`, the next free number in the state, allocated when the question is raised | judgment (F2-J1) |
| `state` | [§2](#2-states-and-transitions) | confirmed (J17), plus `raised` (F2-J1) |
| `source` | who raised it ([§3](#3-raising-a-question)) | judgment (F2-J2) |
| `subject` | the task (`T-n`), goal (`GL-n`) or ingest item (`I-n.k`) it is about, if any. A redesign decision always has one | J67, J43; the ingest item F2-J2 |
| `question`, `context` | the raiser's text. Display and prompt input only; no rule reads it (Q2) | confirmed (F2-Q1 B) |
| `repo` | the repo of the row that raised it, or of the goal. The drafter and the judge read it | judgment (F2-J27) |
| `drafts[]` | the entries the drafter wrote, numbered by `draft_no`: the number of the order. The highest number is current | judgment (F2-J3, F2-J29) |
| `held_until` | the one trigger task, only in `held` | confirmed (J17, F2-Q7 A) |
| `fundamental` | `{by: drafter, judge, driver or user, reason, draft_no?, judgment_id?}`, set by the first of the three ways in [§1.2](#12-entry), never cleared | the driver's mark confirmed 2026-12-22; the field judgment (F2-J18) |
| `irreversible` | `{by: drafter, judge, driver or user, reason, draft_no?, judgment_id?}`, set by the first of the three ways in [§1.2](#12-entry), never cleared | judgment (F2-J15) |
| `ruling` | the option that applies: `{ruling_no, option_id, draft_no, source: default or answer, carried_by, suspended}`. `ruling_no` goes up when another option replaces it ([§7](#7-replacing-a-ruling)). An answer also has who gave it and the note | judgment (F2-J1, F2-J16, F2-J27, F2-J31) |

**One rule says whether a need is met** (**judgment**, F2-J1). A decision is *in
force* when it has a ruling that is not suspended. A row's `needs` entry is met
when that decision is in force. A `defaulted` decision and one `answered` with an
option are always in force, so this agrees with
[§1.2](../05-glossary.md#12-launch_queue). The rule is needed because a steered
default stays in force while the decision is `held` (F2-Q3 A), and the state word
alone would stop the work. A need on a superseded decision follows the decision
that replaced it. When a decision closes with no option in any other way, the core
removes the needs on it, and no later row gets one (**judgment**, F2-J10). Otherwise
such a row would wait for a ruling that can never come. Built: the filter `needs` of
[flow 4 §2](flow-04-scheduling.md#2-waiting-filters) asks this rule and has none of its own, and
what says why a row waits also says whose turn the decision is (F4-J91).

### 1.2 Entry

The entry is the drafter's typed payload ([§4](#4-drafting)). Each option states:

- `effort_days`, the time that the runs of the factory need for it, in days of 24 hours
  (**judgment**, F2-J143). A page shows less than a day in hours, and less than an hour in minutes;
- a reversibility grade, `easy`, `moderate` or `fundamental`,
  with a reason (verified and confirmed, [§1.8](../05-glossary.md#18-reversibility));
- `irreversible_class`, set when the option does something on the irreversible
  list;
- `rows[]`, the tasks that carry the option out.

**Two different questions, two different fields.** The grade says how much work
it is to undo an option. The class says that it cannot be undone.

**Irreversible** (list confirmed, §1.8; the rule **judgment**, F2-J4 and F2-J15).
The classes are `outward`, `paid`, `user-data`, `security-model` and `credentials`.
For `paid`, the runs and builds that carry the option out do not count. A dearer model, a larger
machine, a higher limit on spending or a new paid service for the factory does count (**judgment**, F2-J44).
A decision becomes irreversible in one of three ways:

- **any** option of a posted draft has a class. This also stops defaults such as
  "do not spend the money", which costs some waiting. In return, a wrong
  recommendation cannot skip the user;
- the judging pass returns `rated: irreversible`, whatever its verdict
  ([§5](#the-judging-pass));
- the driver marks it ([§8](#8-what-the-driver-can-do)).

The core stores the first of these in the decision's `irreversible` field and
never clears it. Every rule reads that field and not the entry. So a new draft
that leaves the class out does not hand the decision back to the driver.

**Fundamental** (**judgment**, F2-J18). A `fundamental` decision sets the direction, so
only the user answers it. A decision becomes fundamental in one of three ways:

- the **recommended** option of a posted draft is graded `fundamental`, in that draft or
  in an earlier one;
- the judging pass returns `rated: fundamental`, whatever its verdict
  ([§5](#the-judging-pass));
- the driver marks it ([§8](#8-what-the-driver-can-do)).

The `fundamental` field works as the `irreversible` one does. A later draft with a
lower grade does not hand the decision back. A `fundamental` option that is not
recommended leaves the decision as it is, but the driver cannot choose that option
([§8](#8-what-the-driver-can-do)). **The grade `fundamental` stays with the option id**:
an option that any draft graded so counts as `fundamental` in every later draft.

**Whose decision it is** (**judgment**, F2-J19). One test decides it, and the rules below
use these three words:

| the decision is | when |
|---|---|
| *the user's* | its `fundamental` or `irreversible` field is set, in any state |
| *unrated* | neither field is set, and one of these holds: the newest draft that was ordered is not in, that draft recommends a `moderate` option and its judging pass has not ended, or a pass on an older draft still runs |
| *the driver's* | neither field is set, and nothing is left that could still set one by a rating |

Only the driver's own decisions can default, or be answered or withdrawn with the
driver's token. [§8.1](#81-every-path-that-could-settle-a-decision) lists every path and
what it does to the other two. A decision that closes as a duplicate hands both fields to
the decision that replaces it.

**Setting either field suspends a default that is in force**, whichever way set it
(**judgment**, F2-J15 and F2-J18), and a `defaulted` decision becomes `open`, so that
it is in the user's list (F2-J19). A steered default is the usual case: it stays in
force while a new draft is written, and that draft or its judge can find the decision
fundamental or irreversible. The rule applies also when the class or the grade is on
another option than the one in force. Rows that have not started wait for the user's
answer. A row that is running finishes the attempt that is live. If that attempt hands over
(`checkpoint`) or dies, the next one waits for the answer like any row that has not started.
Otherwise it would build further on an option that the user may refuse. `core task unstick`
passes this wait ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J33). For an irreversible decision the alert
`irreversible-in-force` names them, so that the driver can stop one
([§8](#8-what-the-driver-can-do)).

Upstream filings are not decisions; they have their own tab [v1].

### 1.3 Undo plan

An entry is refused without one (confirmed, J15), unless the option that it
recommends has an `irreversible_class` (**judgment**, F2-J71). It covers the
recommended option: `{files[], config[], knobs[], prs[], rows[]}`, where `rows[]`
are the tasks that would undo it. An entry about an ingest item has them too,
although its options have no rows. PRs that do not exist yet cannot be listed at
drafting time, so the core adds them when a revert happens
([§7](#7-replacing-a-ruling)).

### 1.4 Judgment record

The factory makes the judgments, and the driver evaluates them and flags wrong
ones (confirmed 2026-12-22). So each one is stored with its verdict and reason,
in one shape for all flows (**judgment**, F2-J7):

`{judgment_id: V-<n>, kind, job_id, subject, verdict, rated?, irreversible_options[]?, reason,
evidence[], flag?}`

`rated` is the judging pass's own rating of the recommended option, and `irreversible_options[]` has the ids
of the options that it found impossible to undo ([§5](#the-judging-pass)).

The `subject` of `decision-draft` and `decision-default` is `{kind: decision, decision_id,
draft_no}`. That of `investigation` is `{kind: deaths, task_id, job_id}` or `{kind: red,
task_id, repo, pr, head_sha}`, by the investigator's mode (**judgment**, F2-J32). Their
`evidence[]` is a list of short texts, and a `decision-draft` has none. The core keeps the
flag beside the record, and the first one stands (**judgment**, F2-J33). An `investigation` with the verdict `plan`
also has a `handoff`, `fixer` or `self` (flow 5 §5.3).

| `kind` | verdicts | owner |
|---|---|---|
| `decision-draft` | the grade of the recommended option, or `irreversible` | this flow |
| `decision-default` | `agree`, `disagree`, `unsure`, `failed` | this flow |
| `duplicate` | `duplicate`, `distinct`, `unsure`, `failed` | [flow 11 §4](flow-11-generators-goals.md#4-duplicates) |
| `ingest` | the item's verdict | [flow 11 §5.2](flow-11-generators-goals.md#52-items) |
| `exit-check` | `pass`, `fail` | [flow 11 §7](flow-11-generators-goals.md#7-exit-check), agent checks only |
| `investigation` | the investigator's verdict | [flow 5 §5.3](flow-05-jobs-and-runtimes.md#53-investigator-payload-mwe) |
| `review` | `pass`, `notes`, `block` | [flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe) |

This table is the only list of kinds. A flow that adds a judgment adds a row
here. `failed` means that the job reached its relaunch cap without a verdict.

**The record of a `review`** (added 2026-12-23, not reviewed by the user). The core appends
`judgment.recorded` in the transaction of the `result.applied` that it comes from, so one
result gives at most one record. `V-<n>` is the highest number in the state plus one.

- `subject` is `{repo, pr, head_sha}`, with the `kind` that the subject has in `job.created`
  (**judgment**, F2-J26). It comes from the job and never from the result. What the record binds
  to, and which rules look it up, is
  [flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe). `reason` is the result's `summary`.
- **`evidence[]` holds the findings** of the result, in its order, with every field of
  [flow 5 §5.6](flow-05-jobs-and-runtimes.md#56-review-payload-mwe) (**judgment**, F2-J22).
  The next review and the fixer read them there. One field can differ from the result:
  `repeats` with an id that the last verdict does not have is stored as `repeats_unknown`,
  escaped and cut as §5.6 says.
- **`previous[]` holds what the review said of the last verdict**: `{finding, fixed, why}`, one
  entry for each finding of that verdict that the result answers, in the order of that verdict.
  Of several answers to one finding it is the first that says "not fixed", or else the first. An
  answer to anything else is ignored (flow 5 §5.6) and not kept.
- The event is version 2 since `repeats` and `previous`. A version 1 has neither, and is read
  with an empty `previous`.
- **A finding's id is `V-<n>.<k>`**, where `k` is its place in `evidence[]`, from 1
  (**judgment**, F2-J23). It is computed and not stored, so the order of the list never
  changes.
- **A head that has a verdict gets no second record** (**judgment**, F2-J25). The later review
  ends as usual, and the first verdict stands. The rules of flow 6 §3.1 create no such review.
- **A review that fails leaves no record** (**judgment**, F2-J24). The `failed` job and its
  alert say it. A record would be a verdict on the head, and the head would then get no other
  review.

`core judgment show V-<n>` prints the verdict, the reason, each finding with its id and what it
repeats, and each answer to the last verdict. Of a judge it also prints the rating, the options that
cannot be undone and what it looked at. It changes nothing, and works for every kind.

**The `judge` job kind** has these modes, and this table is their only
definition (**judgment**, F2-J6):

| mode | tier | asks | payload |
|---|---|---|---|
| `decision-default` [MWE] | `complex` | may this `moderate` recommendation apply? | [§5](#the-judging-pass) |
| `duplicate` [MWE] | `standard` | is this proposal already on the board? | [flow 11 §4](flow-11-generators-goals.md#4-duplicates) |
| `comparison` [v1] | one above the higher runner | which of two candidate results wins? | [flow 5 §5.5](flow-05-jobs-and-runtimes.md#55-judge-payloads-mwe) |

Every mode is a fresh job that did not write what it judges, has no task link,
and reads the repo without writing. The first two store their verdicts as
judgment records under the mode's name. `decision-default` is built. Its job holds no mode, because
the subject says it (**judgment**, F2-J91).

## 2. States and transitions

| state | meaning |
|---|---|
| `raised` | the question exists and its first entry is being drafted |
| `open` | posted, and it can be answered now |
| `held` | posted, and it waits for exactly one trigger task |
| `defaulted` | the recommendation applies; a revisit list, never a block |
| `answered` | closed. By an answer, or with no option (superseded or withdrawn) |

`raised` is new (**judgment**, F2-J1). A redesign row needs a decision id in its
`needs` at once (J67), before any entry exists. The four confirmed states
describe posted decisions and keep their meaning. There is no `parked`
(confirmed, J17). The diagram shows the main paths, and the table has all of
them.

```mermaid
stateDiagram-v2
    [*] --> raised
    raised --> open: entry posted
    raised --> held: entry posted with a trigger
    open --> defaulted: easy, or moderate and agreed
    open --> answered: answer
    open --> held: steer or defer
    held --> open: trigger done or dropped
    held --> answered: answer
    defaulted --> held: steer
    defaulted --> open: becomes fundamental or irreversible
    defaulted --> answered: keep or override
    answered --> [*]
```

| from → to | trigger | guard and action | label |
|---|---|---|---|
| (new) → `raised` | a source of [§3](#3-raising-a-question) | the core allocates the id and creates a drafter job | confirmed (F2-Q1 B) |
| `raised` → `open` | the drafter's entry is accepted | `decision.posted`. The default gate ([§5](#5-the-default-gate)) runs in the same pass | confirmed (§1.7) |
| `raised` → `held` | the same, and the question named a `held_until` task | posted and held in one transaction. If that task has ended by then, the hold ends in the same pass, as for any other trigger | confirmed (README, flow 2 row); the task that has ended judgment (F2-J144) |
| `open` → `defaulted` | the default gate passes | the recommended option becomes the ruling; [§6](#6-carrying-a-ruling-out) | confirmed 2026-12-22 |
| `open`, `held` → `answered` | the driver or the user answers; only the user if the decision is fundamental or irreversible, or still unrated | [§8](#8-what-the-driver-can-do) | confirmed 2026-12-22 for irreversible decisions and `fundamental` design decisions; every other `fundamental` one judgment (F2-J18); unrated judgment (F2-J19); from `held` judgment (F2-J9) |
| `open` → `held` | the driver defers it, naming the trigger task | the trigger is not finished and does not wait for this decision (below) | confirmed (J17); the cycle rule judgment (F2-J9) |
| `open` → `held` | a steer, "could we do X instead?" | the core creates the research row and the hold in one transaction | confirmed (§1.7) |
| `defaulted` → `held` | a steer | the same. The default stays in force | confirmed (F2-Q3 A) |
| `defaulted` → `open` | its `fundamental` or `irreversible` field is set: the driver marks it, or a duplicate hands the field over ([§8.1](#81-every-path-that-could-settle-a-decision)) | the ruling is suspended ([§8](#8-what-the-driver-can-do)), and the decision waits for the user | judgment (F2-J8, F2-J15, F2-J19) |
| `open` or `held`, unchanged | a steered default is still in force, and a new draft, the judge or a mark makes the decision fundamental or irreversible | the ruling is suspended ([§1.2](#12-entry)). The state stays | judgment (F2-J8, F2-J15, F2-J18) |
| `defaulted` → `answered` | the driver keeps the default or picks another option | keep: nothing changes but the state. Another option: [§7](#7-replacing-a-ruling) | confirmed (§1.8, J75); the state change judgment (F2-J8) |
| `held` → `open` | the trigger is `done` and did its work: it has no `finished_by` and belongs to no replaced ruling | a new draft is made from the trigger's brief ([§4](#4-drafting)). Outcome `done` | confirmed (§1.7) for a trigger that did its work. The condition narrows §1.7, which releases on every `done`, and is judgment (F2-J9) |
| `held` → `open` | the hold cannot follow the trigger's work (below): the trigger was dropped and no row has its work, or it belongs to a replaced ruling in any state, also `running` or `done`, and has no successor or more than one | no new draft. The gate runs on the current entry. Outcome `dropped`, or `ruling-replaced` for a trigger of a replaced ruling | confirmed (J20) for a dropped trigger that nothing replaces. Following narrows J20 and is judgment (F2-J9) |
| `held` → `open` | the trigger has come to wait for this decision (below) | the same, with the outcome `cycle` | judgment (F2-J9) |
| `held`, unchanged | the hold can follow the trigger's work (below): the trigger closed `done` with `finished_by`, also when a redesign made several rows; it was dropped as a duplicate; or it belongs to a replaced ruling and has one successor. The row that the hold follows to does not wait for this decision | the hold moves to that row, `decision.held` with the cause `trigger-moved` | judgment (F2-J9, F2-J21) |
| `raised` → `answered` | the drafter found the same question under another id | closed as superseded; needs follow the other decision, and so do the `fundamental` and `irreversible` fields | judgment (F2-J10, F2-J19) |
| `raised`, `open`, `held` → `answered` | withdrawn, by the driver only if the decision is the driver's | only while it has no ruling and no unfinished row needs it. Closed with no option. An ingest item that waited on it is `returned` ([flow 11 §5.5](flow-11-generators-goals.md#55-item-states)) | judgment (F2-J10, F2-J19) |
| `raised`, `open`, `held` → `answered` | its subject ended: the redesigned row was dropped or a person merged its pull request, its row belongs to a replaced ruling, the goal was withdrawn, or the ingest item was returned. A redesign decision that moved to the copy of its row ([§7.1](#71-what-happens-to-each-row)) still counts: its question came up in work for the old option | only while it has no ruling, and **only if the decision is the driver's**. A redesign also stays while another row that has not ended needs it (F2-J154). Closed with no option, and the needs on it are removed ([§1.1](#11-decision)). An unrated one closes when its rating makes it the driver's, and a copy that was `blocked` for it is then `queued` (test 10 of [§7.4](#74-tests-that-the-code-must-have)). The user's stays as it is and waits for the user ([§8.1](#81-every-path-that-could-settle-a-decision)) | judgment (F2-J10, F2-J19; a row of a replaced ruling F2-J20; the copy F2-J21) |
| `raised`, `open`, `held`, `defaulted` → `answered` | the ruling that its subject rests on was replaced: its row belongs to that ruling, or its ingest item is read again | as in the row above, but also with a default. That default ends at once and its undo plan runs ([§7](#7-replacing-a-ruling)), whether the decision closes or stays. A `defaulted` decision that stays is `open` | judgment (F2-J20, F11-J25, F2-J19) |

No other event closes a decision.

**A `held` decision never defaults** (confirmed, F2-Q2 A). After a trigger that
finished, the default also waits for the new draft (**judgment**, F2-J9): the old
recommendation is the one the hold was meant to improve. So the decision is
`open` on the trigger's tick, as §1.7 says, and the gate runs when the new
entry is posted.

**What points at a row follows the row's work** (**judgment**, F2-J21; for a hold
F2-J9). The work of a row can move to another row in three ways, and the table of
[flow 4 §2](flow-04-scheduling.md#2-waiting-filters) lists them: a close with
`finished_by`, a drop as a duplicate, and a replaced ruling, where the work goes to the
successor ([§7.2](#72-who-waits-for-whom)). Four things point at a row. Each follows by
that one table, so no path has a rule of its own. This table is the only statement of how
far each one follows, and the state table above, [§4](#4-drafting),
[§7.2](#72-who-waits-for-whom) and
[flow 11 §5.5](flow-11-generators-goals.md#55-item-states) refer to it:

| what points at the row | it follows | when it cannot follow |
|---|---|---|
| a `done` edge | to every row that the table names | it stays and is not met, with the alert `dep-dropped` |
| the hold of a decision | to one row. After `finished_by` that is the row which `finished_by` names, also when a redesign made several rows: it is the first of them ([§6](#6-carrying-a-ruling-out)). After a duplicate it is the row that the drop names. Under a replaced ruling it is the successor, and only if there is exactly one. In each case the row must not wait for this decision | the decision opens, with no new draft. If the row waits for this decision, the outcome is `cycle` |
| the research row of an ingest item in `researching` | as a hold does | the item is `returned` ([flow 11 §5.5](flow-11-generators-goals.md#55-item-states)) |
| the subject of a redesign decision that stays open | to the copy of its row, which is `blocked` for the redesign ([§7.1](#71-what-happens-to-each-row)) | the subject has ended (table above) |

What a row itself waits for goes with it: a copy has the `needs` and the pause of its
original, and the block of an open redesign about it. Without the second line a decision
would open on a dropped trigger while the copy still had the work to do. It would also
open, with no new draft, when the research row of a steer was redesigned into two rows,
and an `easy` recommendation would then apply without the findings that the steer asked
for. Without the last line the user's answer to a redesign would build the work beside the
copy, twice.

**The limit of "exactly one"** applies only under a replaced ruling, where the successor
can be all rows of another option. Then no single row has the trigger's work, and the
decision opens with the outcome `ruling-replaced`.

**A hold never stands on a trigger that waits for its own decision** (**judgment**,
F2-J9). A row *waits for a decision* in four ways: it names the decision in `needs`; it
has an edge to a row that waits for it; it needs a decision that is `held` on a row that
waits for it; or it links a goal of a milestone that is not reached, while the decision
*holds* an earlier milestone
([flow 11 §8.1](flow-11-generators-goals.md#81-states)). That milestone cannot end before
the decision is settled, so the row cannot launch. Flow 11 lists what can hold a
milestone: a goal, an ingest item and a release row. The core
refuses a command that would make such a hold. It tests every hold again on every pass,
because a duplicate, a moved edge or a new `needs` can close the circle later, and it
then opens the decision.

**What is built** (2026-12-25), in `rules/holds.rs`, for a decision that has no ruling:

- A hold begins with `core decision steer`, `core decision defer` or the `held_until` of a question
  ([§3](#3-raising-a-question)).
- It ends with the outcome `done`, `dropped`, `ruling-replaced` or `cycle`, or moves after `finished_by`, after a duplicate and to the
  one row of a new option. A chain of such rows costs one step, because the hold goes to the last one (**judgment**, F2-J145).
- **Two holds never close a circle.** D-1 waits for T-2, which needs D-2. D-2 waits for T-4, which hands its work to T-3,
  and T-3 needs D-1. The hold of D-2 ends with `cycle`, because it would move to a row that waits for D-2. The hold
  of D-1 goes on.
- **What a person reads.** `core decision show` prints what the decision waits for, since when, who asked for it, and the
  state of that task. For the row of a steer it prints the command that ends the wait, or the other work that waits for that row too. `core decision list` says `held until T-9 ends`. When the wait has
  ended the page prints the outcome, whether the new draft is written, and what the task found. It prints that also when the task
  was done only after the answer.

Not built: a hold of a decision with a ruling (F2-J151), which comes with [§7](#7-replacing-a-ruling), and the wait through a
milestone. So `core decision defer` and `core decision steer` are not refused for it yet: a row of the active milestone that needs D-1
waits without an alert when D-1 is held until a row of a later milestone ends. The refusal comes with the rows of a goal (part G4 of
unit 12). No command makes a goal before that. When a redesign makes several rows, `finished_by` names the first of them, and the hold follows that one.

## 3. Raising a question

Every decision starts as a question in a typed result, or from a core rule.
Nobody writes an entry directly (confirmed, F2-Q1 B).

| source | when | subject |
|---|---|---|
| `result` | any job's result carries a question. This includes the research rows of the ingest ([flow 11 §5.3](flow-11-generators-goals.md#53-the-unclear-path)) | the job's task, its goal, or the ingest item it researched |
| `redesign` | the investigator returns `needs-redesign`; 2 investigator cycles pass with no merge; a relaunch cap is task-caused (J67, G14) | the blocked task |
| `goal-redesign` | the two cases of [flow 11 §6.2](flow-11-generators-goals.md#62-the-goal-rule-a-goal-is-never-idle), item 3: the planner's last result made no row for the goal (J43), or GOAL_REPLAN_MAX (2) re-plans did not close it (F11-J16) | the goal |
| `steward` [v1] | a free-text steer becomes a question (flow 7) | per flow 7 |

**The result field** (**judgment**, F2-J2). The shared envelope of
[flow 5 §5.1](flow-05-jobs-and-runtimes.md#51-shared-envelope) gains `questions[]`,
at most `MAX_QUESTIONS` = 5:

```json
{"key": "q1", "question": "...", "context": "...",
 "options_seen": ["..."], "held_until": "T-12"}
```

`options_seen` and `held_until` are optional. `key` is local to the result. The
result may use it wherever a decision id is allowed:

- `needs_decision`, for a job that cannot finish without the answer. Q1's shape
  applies: a follow-up row with `needs` on the decision, and the original closes
  `done` with `finished_by`.
- `follow_ups[].needs`, a new optional field, for the piece of the work that
  waits while the rest finishes.

The core replaces each key with the new id when it applies the result. An
unknown key, or an unknown or withdrawn decision id, refuses the result.

**Built** (2026-12-25) for the result of a worker. The switch is in that result: a core that no run asks
anything makes no decision.

- **In one pass** the core records `decision.raised` for each question, creates the follow-ups with the new ids in
  their `needs`, and orders the drafters.
- **The page tells a worker when to ask** (**judgment**, F2-J134): when it cannot find the answer, and a wrong choice costs
  much, because other work will build on it or it cannot be undone. What can be undone while no other work builds on it, it
  chooses itself, also when it takes several changes to undo. It writes what it chose and what it rejected in
  `brief_final.decisions`. The page lists what the same work asked before, where each question stands, and the answer with
  the note of the person.
- **How a run ends that asks.** It pushes all that stands without the answer and returns `finish`, with the rest as a
  follow-up that has the key in `needs`. Only when nothing is of use without the answer it returns
  `finish-needs-decision`.
- **The work of one task asks at most `QUESTIONS_OF_WORK_MAX` = 10 questions** (**judgment**, F2-J132). The work is the
  task that a person added and every row that came from it: follow-ups, hand-overs, repairs and the rows of options. A
  result that asks more is refused. At 10 the alert `question-cap` names the questions, and the page of
  each later run says that it cannot ask. A run that asked no more than its page allowed does not pay for the questions that
  other runs asked since its launch: its refusal does not count for the cap of relaunches (**judgment**, F2-J140).
- **A name that stands for nothing is refused** (**judgment**, F2-J131): an id that no decision has, a key that no question
  has, and a decision that closed with no option. One that closed as a duplicate gives the id of the other.
  `needs_decision` cannot name a decision whose option the run was told (F2-J138).
- **A refusal names all faults of its step.** First the core reads the result: one refusal has every fault of the questions and
  every field that nobody would read. Then it looks the names up: one refusal has every name that stands for nothing, and
  the bound.
- **A question in the wrong place is refused** (**judgment**, F2-J141): `questions` inside `payload`, `questions` of a
  run that is no worker, and a `needs_decision` beside another outcome than `finish-needs-decision`.
- **The runs that review or repair the pull request know what waits** (**judgment**, F2-J142). Their `task.txt` has, below the
  text of the task, five parts ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)):
  - the options that hold for it, each with the note of the person. An answer to a question of the task is
    there also when no task waited for it, so that no run was told it;
  - the options that answered the questions of other tasks of the same work. Such an option holds for this task only where it meets
    the same question;
  - its questions without an answer, those that a person closed included;
  - the parts that other tasks have, and the rows of those options;
  - the surgeries on the running factory for its fault
    ([flow 8 §7.1](flow-08-recovery.md#71-the-surgery-record-mwe)). None is the work of the pull request.

  The pages of both have one rule. A part that the head leaves out is no finding when the file names it. A fault in what
  the head does is a finding, and so is a test that it lacks, also when another task is to do that. What an option asks for
  is decided, so its risk is a finding that does not block. The repair
  repairs it there. When a finding asks only for a part that the repair must not build, or for what an option rules
  out, the repair says in a comment what the code does not do, and pushes that. A repair that pushes nothing is refused. A check that only such a part can
  turn green stays red. The repair names both in its brief, and after the last round a person gets the
  alert `pr-red` or `relaunch-cap`. The page of a
  worker lists the parts of other tasks too.
- **`held_until` names a task that has to end first** (**judgment**, F2-J144). The drafter starts at once, and the hold begins with
  the first draft. The id of no task is refused.
- **It needs a model for `tiers.complex`** in the config, because the drafter and the judge have that tier. Without one the
  question waits, and the alert `unfittable` says why (F5-J153).
- **Not built:** the questions of any other kind of run. A repair does what it can, and its pull request goes
  to a person after the last round
  ([flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)).

**A redesign question** takes its text from the investigator's
`redesign_question`. For the 2-cycle backstop and the relaunch cap, the core
writes a fixed sentence and points the drafter to the briefs and deaths.
**Built** (2026-12-25), in `rules/redesign.rs`:

- **When.** In the pass in which the last repair has failed, or in which an investigator puts a death down to the
  task. That pass raises the decision, blocks the task with the reason `redesign`, and drops its fix rows. Each of these
  is read from the state. So a task that waited for a person before the core knew this rule gets its decision
  once GitHub answered for its pull requests after a start of the core.
- **About whom.** The task that owns the pull request, also when the runs of a fix row died. The task gets the decision in
  its `needs`.
- **When not yet.** While a person has to say first what becomes of the pull request: a head that no run vouches for, a head
  that a person took out of the merge queue, or checks that were stopped. The alert of the
  pull request then says `it needs a redesign`, and why the core does not ask now
  ([flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red), **judgment**, F6-J195). When a person dropped a fix row,
  the alert says that, and no redesign is raised either: that person goes on with it (F6-J171).
- **After deaths a push does not hold the question back.** The runs die whatever the head is, and one that died can have
  pushed it. So the question comes also when a person pushed, and `pr-pushed` says what becomes of that head. When the
  runs of the task itself died, nothing else about its pull request holds the question back either.
- **Under a STOP.** The question is raised under every STOP, because it starts no run. A `hard` one holds its drafter.
- **The cap of 10 questions** for the work of one task does not count it (**judgment**, F2-J153).

## 4. Drafting

One `decision-drafter` job per draft writes the entry and the detail doc
(confirmed, F2-Q1 B, J66). The rest of this section is **judgment** (F2-J3).

- **Job.** Tier `complex` ([§1.10](../05-glossary.md#110-model_tier)). It has no
  task link and read-only repo access. Flow 4 places it. Its priority is P1 if an
  unfinished row needs the decision, otherwise P2.
- **Input.** The question and context, the raising job's brief, and the ids and
  questions of all other decisions. A new draft also gets the previous entry and
  the brief of the trigger row.
- **Output.** `entry` or `duplicate_of`:

```json
{
  "entry": {
    "question": "...",
    "options": [{
      "id": "A", "title": "...", "summary": "...",
      "effort_days": 0.5,
      "reversibility": "easy | moderate | fundamental", "why": "...",
      "irreversible_class": null,
      "rows": [{"key": "r1", "kind": "worker | research",
                "name": "...", "text": "...", "footprint": {},
                "required_tags": [], "deps": [], "goal": "GL-3 | maintenance"}]
    }],
    "recommended": "A", "recommendation_why": "...",
    "undo_plan": {"files": [], "config": [], "knobs": [], "prs": [], "rows": []},
    "priority": "P1 | P2 | P3",
    "detail_md": "..."
  }
}
```

The core refuses an entry with fewer than two options, an unknown `recommended`
id, an option without effort, grade or reason, or an entry without an undo plan
whose recommended option has no `irreversible_class` (F2-J71). For the sources
`redesign` and `goal-redesign` it also refuses an option
with no rows. The original task closes `finished_by` one of them, and a goal
without new tasks would raise the same decision again. A driver who wants to
abandon the work drops the row or withdraws the goal. A decision that is the user's stays
open then ([§8.1](#81-every-path-that-could-settle-a-decision)). A refused entry is a death
`invalid-result`, as in flow 5.

**A redesign of a `research` row stays research** (**judgment**, F2-J3). `kind` is
`worker` when it is absent. If the original row is of kind `research`, the first row
of every option must be too, and the core refuses an entry where it is not. So the
row that `finished_by` names is a `research` row, and an ingest item or a held decision
that waited for the findings follows to it ([§2](#2-states-and-transitions), F2-J21).

**An entry about an ingest item has no `rows[]`** in any option, and the core
refuses one that has them (**judgment**, F2-J3). Its undo plan does have rows. The
goal that would hold the rows does not exist yet. The ruling is carried as
`work-only`, and [flow 11 §5.3](flow-11-generators-goals.md#53-the-unclear-path)
reads the item again with the answer.

**A new draft keeps option ids.** An option that is still the same keeps its id.
The option of the ruling must stay in the list, also while the ruling is suspended
(**judgment**, F2-J78), and so must each option that any draft graded
`fundamental` (**judgment**, F2-J19). Otherwise a new draft could offer such an option
again under a new id and a lower grade. The core compares ids to see
whether the recommendation changed. The option of the ruling also keeps its title, its summary
and its rows, as they are in the draft of the ruling, and the core refuses a draft that changes
one of them. A new draft can give it an `irreversible_class` (**judgment**, F2-J88). The words of another kept option may change, because an answer
names the draft it was read from.

**Detail docs live in the core store**, like briefs, since the drafter writes no
branch. If an answer needs a change to a doc in the repo, a carried worker task
makes it (confirmed, J66).

**A failed drafter.** Its deaths follow flow 5. At the cap the job fails, the
decision keeps its state and cannot default, and a `decision-draft-failed` alert
names it. The driver orders a new draft with `core decision redraft`.

**What is built** (2026-12-24). A decision that waits for a draft gets one `decision-drafter` job, in the
pass that raises it or orders the draft.

- **One job for each draft number.** Any job of the draft counts, also one that failed or finished. So no
  tick, restart or replay makes a second one (**judgment**, F2-J40).
- **Priority.** The rule above holds at every moment, and not only when the job is made. A row that needs
  the decision later moves its drafter to P1 (F2-J40).
- **Its files.** The run reads the head of the integration branch of the decision's repo
  ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)). Beside it lie the texts that others wrote, with the
  mark of F5-J66 on each line (**judgment**, F2-J43):

| file | holds | when |
|---|---|---|
| `question.txt` | the question, its context and the options that were seen | always |
| `task.txt` | title, text, area, tags and goal of the task the question is about, else of the task whose job raised it | there is such a task |
| `task-brief.txt` | the brief of that task | it has one |
| `tried.txt` | what was tried on the task of a redesign: why its runs died, the redesigns before this one, its last 40 runs, and each of its pull requests with every repair, the newest first. At most 256 KiB (**judgment**, F2-J157) | the decision is a redesign |
| `waiting-tasks.txt` | id, title and text of each task that waits for the decision, and id and title of each that needs it and runs already. The task of a redesign is not in it, because it closes | there is one |
| `findings.txt` | what the decision waited for since it was asked, the newest first: the proposal of each steer, what its row found, and the title and the brief of each trigger that did its work (**judgment**, F2-J149) | a hold ended and left something to read |
| `earlier-draft.txt` | the newest draft before this one: the options to keep, the option of the ruling as its own draft has it, the judge's verdict, the marks, the entry. At the end the id, title and summary of each option that only older drafts have | a draft was posted |
| `other-decisions.txt` | the id, the standing and the question of each other decision, with its repo when that is another one, the open ones first and then the newest | there is one |

  A file has at most 512 KiB, and the core cuts what is longer. A list leaves out whole
  entries at its end, and says how many. A draft is written with its options first, without their `rows`, and
  with `recommended`. Then come the `rows` of each option, the undo plan and `detail_md`. So a cut
  takes what stands last, and never an option (**judgment**, F2-J98).
- **Its result** is checked and posted in one pass. A good entry gives `decision.posted` and the
  `decision-draft` record of [§1.4](#14-judgment-record), and ends the job. The verdict of the record is the
  grade of the recommended option, or `irreversible` when that option has a class (**judgment**, F2-J74). A good
  `duplicate_of` closes the decision in favour of the other one, and makes no record (F2-J76).
- **A bad result** is refused, and one refusal names all that is wrong (**judgment**, F2-J70). The next run of
  the job reads it. A list that is too long is told as one fault, and what is wrong inside it only comes with the
  next refusal. Besides the refusals above, the core checks this:

| what | rule | judgment |
|---|---|---|
| fields | each is there, and only a list, `area` and `detail_md` can be empty. `kind` can be left out | F2-J72 |
| size | the entry as JSON has at most DECISION_ENTRY_MAX bytes, and each `why` at most DECISION_TEXT_MAX | F2-J28, F2-J72 |
| `id` of an option, `key` of a row | one word of at most 40 letters, digits, `.`, `_` and `-`. No two in a list are equal, and a `key` is no task id | F2-J72 |
| `effort_days` | 0 to 365 | F2-J72 |
| `priority` | not P0 | F2-J72 |
| `rows` | at most 20 for each option, and for the undo plan | F2-J72 |
| `kind` | `worker` or `research`. In the redesign of a `research` row the first row of each option is `research` | F2-J72, F2-J3 |
| `name` | one line of at most 200 characters, with one that a person can see | F2-J72 |
| `area`, `goal`, each tag | one line, and a tag begins and ends with a character that a person can see. At most 20 tags for each row | F2-J72, F2-J98 |
| `files` | at most 100 for each row. Paths as git writes them, each on one line, as for `core task add` | F2-J72, F2-J98 |
| `deps` | at most 10. Each is a `key` of the same list or a task. No circle, no task whose work is lost, and in a redesign no task that waits for the one it replaces. For a task that handed its work on, the last one of the chain counts | F2-J72, F2-J77 |

- **A draft that nobody waits for** (**judgment**, F2-J75). When the decision is closed or has this draft
  already, the job ends and nothing changes. An older draft than the newest one ordered is posted when it is
  good, and refused without another run when it is not.
- **At the cap** the alert `decision-draft-failed` comes in place of `subject-job-failed`. It names
  `core decision redraft`, or the task that a held decision waits for (F2-J42). It is told again when a hold begins, moves
  or ends, because the way to a new draft is another one then (**judgment**, F2-J148). Once the task of a redesign has ended and no
  other row needs the answer, it names `core decision withdraw` instead, which is only the user's while no draft was rated. While
  a stopped default stands it names the redraft, because nobody can withdraw such a decision.
- **A draft that nobody waits for** (2026-12-25). When a newer draft is ordered or the decision closes,
  the core cancels the drafter: a waiting job ends at once, and a live run gets a `Kill` with the reason
  `superseded` (**judgment**, F2-J83). However the run ends, the job ends as `cancelled`, starts no
  other run and raises no alert, unless its result comes first. Then the rule above holds.

**The page of a redesign** says first that the factory could not finish the task by itself, and has a section "What was
tried". Each option is another way to what the task is for. To go on as before is an option too, and has one row of the
kind `worker`. The text of that row says that the work goes on from the branch `task/T-1`, which its run fetches and merges
into its own. An option can use a part of the work in the same way (**judgment**, F2-J156). For a `research` task that row is of
the kind `research`, and its text says what is still to be found out, because such a run leaves no branch. To give the work up is no option,
because each one needs a row. A person drops the task for that.

Not built: the
checks for a `goal-redesign` and for an ingest item. Each check comes with what it is about.

## 5. The default gate

A draft that recommends a `moderate` option gets its judging pass when it is posted, also
when the decision is `held`, unless the decision is the user's already (**judgment**,
F2-J19). The core computes the gate on every pass, for each `open` decision that is not
*unrated* ([§1.2](#12-entry)). **The gate is shut for now** (F2-J135): each decision waits for a
person, and nothing below applies by itself. The first matching row decides (confirmed 2026-12-22, from "a straight
pass for easy and a judgement pass on moderate", and "Fundamental decisions should come
to the user if they concern design"; that every `fundamental` one goes to the user is
F2-J18):

| current entry | result |
|---|---|
| the decision is irreversible or fundamental, in any of the ways of [§1.2](#12-entry). A recommended option graded `fundamental` is one of them | stays `open`, for the user |
| recommended option graded `moderate` | the verdict of its one judging pass. `agree` → `defaulted`. Anything else → stays `open`, for the driver, or for the user if the judge rated it `fundamental` or `irreversible` |
| recommended option graded `easy` | `defaulted` at once |

- **There are no special cases** (confirmed 2026-12-22). Redesign decisions, second
  redesigns and design decisions for flows are rated and judged like any other.
  There is no lineage limit and no `review_required` field.
- **The gate reads the grade of the recommended option**, since that is the one
  that would apply (**judgment**, F2-J5). Nobody checks an `easy` grade before it
  applies. The checks on it come later: the driver's mark, its flags and the
  decay guard.
- If a steered default is still in force and the new entry stays `open`, the old
  default stays in force until the answer (**judgment**, F2-J5). This does not hold for
  a fundamental or irreversible decision: there the default is suspended
  ([§1.2](#12-entry)).
- A decision that stays `open` blocks only the rows that need it, however long the user
  takes. The scheduler routes around them (principle 5).

**Built** (2026-12-25), as one pure function over the state, `default_of` in `rules/gate.rs`. It stands
directly before the rule that carries a ruling out, and records only `decision.defaulted`. A
default has every one of these reasons, and what the core cannot tell is no reason
(**judgment**, F2-J95):

| the default needs | so there is none |
|---|---|
| the state `open` | while the decision is `raised` or `held`, and once it is `defaulted` or closed |
| the driver's decision ([§1.2](#12-entry)) | after a mark, a class on any option of any draft, a recommended option that was ever graded `fundamental`, or a judge that rated a recommended option `fundamental` or `irreversible` or found any option impossible to undo |
| every rating | while a drafter still writes the newest draft, or an older `moderate` draft has no verdict |
| the grade `easy` and no verdict on the draft, or the grade `moderate` and a verdict that names this draft, says `agree`, rates it `easy` or `moderate` and has no `irreversible_options` | on `disagree`, `unsure` and `failed`, on the word about another draft, and when the record is not there |
| an undo plan ([§1.3](#13-undo-plan)) | when the entry has none. The check of a draft refuses such an entry, and the gate does not count on that |
| no ruling with another option | until [§7](#7-replacing-a-ruling) is built |
| for a redesign, a row that has not ended | when that row was dropped or is done ([§8.1](#81-every-path-that-could-settle-a-decision)) |
| for a redesign, open pull requests with a head that a run of the task or of its repairs reported | when a person can have pushed the head or opened the pull request again, or GitHub has not shown the head yet (**judgment**, F2-J155) |

- **One place holds every default**: the constant `DEFAULTS_APPLY` in `knobs.rs` (**judgment**, F2-J93). It is `false`
  now (**judgment**, F2-J135), so each decision waits for a person. Drafters and judges go on. `core decision show` and
  `next` say that nothing is chosen, and the pages of the drafter and the judge say who chooses.
- **To open the gate**, set the constant to `true`, raise `RULES_VERSION` and record the log of the rules again. The texts
  follow the constant. The user has not said yet whether the core may act on a recommendation that is easily undone
  before [§7](#7-replacing-a-ruling) can replace it.
- **A default never costs a pass** (**judgment**, F2-J94). A pass that makes more than 10,000 decisions is
  refused whole. When it holds a default, the core takes the last one back, with all that came after it, and goes on
  without it. It takes each default back at most once in a pass. The decision stays `open`, and the alert `decision-default-too-large` says why, which event came
  last, and how to answer it.
- **An unrated redesign whose task ended** goes on to its rating. It closes when that makes it the driver's, and else stays
  open for the user (F2-J154).

### The judging pass

A `judge` job with mode `decision-default` (**judgment** unless labelled, F2-J6).

- **It is never the drafter** (from "a separate judging pass"). It is a new job
  with a fresh session. It sees the entry, the question and the raiser's brief,
  and it can read the repo. It does not see the drafter's brief.
- **Tier `complex` and the same priority rule** as the drafter. If the driver often flags its
  verdicts, the retro has the numbers to move it to `frontier`.
- **It answers three questions:** is the recommendation sound, is it really no
  harder to undo than `moderate`, and does any option of the draft do something that no
  later work can undo (**judgment**, F2-J97)?

```json
{"verdict": "agree | disagree | unsure",
 "rated": "easy | moderate | fundamental | irreversible",
 "irreversible_options": ["id of an option"],
 "reason": "...", "evidence": ["file, test, commit or decision id"]}
```

- **The rating beats the verdict.** The core accepts `agree` together with a `rated` of
  `fundamental` or `irreversible`, and records the verdict as `disagree`. Refusing the
  result would relaunch the judge, and at the cap the rating would be lost. The core
  refuses a verdict without a reason.
- **An option in `irreversible_options` makes the decision irreversible**, also one that is not
  recommended (**judgment**, F2-J97). An `agree` stays as it is then, because it is about the
  recommended option. The decision is the user's all the same.
- **One verdict per draft.** The core never asks again for the same draft, so it
  cannot repeat the question until a judge agrees. An infrastructure death
  relaunches the job as usual. If the job fails at its relaunch cap, the core
  records the verdict `failed`.
- `disagree`, `unsure` and `failed` leave the decision open. The driver sees the
  verdict and its reason beside the entry.
- **`rated: irreversible` makes the decision irreversible, and `rated: fundamental` makes
  it fundamental** (**judgment**, F2-J15 and F2-J18). From then on only the user can
  answer it.
- **Nothing that the driver does ends a pass early** (**judgment**, F2-J19). The core
  refuses the driver's answer and withdrawal until the pass has ended. After a steer, a
  deferral or a redraft the pass runs on. Its rating then still counts for the decision,
  and its verdict only for its own draft. If the user answers or withdraws first, the core
  cancels the judge (kill reason `superseded`) and applies no verdict.

**Built** (2026-12-25):

- **What the judge gets** (**judgment**, F2-J90): the question, its task with the brief, the tasks that wait
  for the decision, and the draft, each as a file beside its checkout and marked as text of others. It
  gets nothing of the run that wrote the draft but the draft. Its tools are Read, Glob and Grep.
- **The core refuses an answer** that has a field missing, a value that is not in the list, an id that is no
  option of the draft, an empty `reason`, or a text over DECISION_TEXT_MAX (8,000 bytes as JSON). One refusal names every fault. The
  page and the schema say the same, and a test holds the three together.
- **At the cap** the alert `decision-judge-failed` comes in place of `subject-job-failed`
  (**judgment**, F2-J96). It says whose the decision is and how to answer it, and it ends when the
  decision closes or a new draft is ordered.
- **A close cancels the judge**, also a close as a duplicate (**judgment**, F2-J92). A result that was on its way
  is taken, and its verdict is not recorded. A bad one starts no other run, and the job ends as `cancelled`.
  The same holds for a drafter.

## 6. Carrying a ruling out

A default and an answer have the same effect, in one transaction:

1. The option becomes the ruling.
2. The core creates the option's `rows[]` as `queued` tasks, never launched
   directly (confirmed, §1.5).
3. The core logs `decision.carried` with `carried_by`. A ruling without it is
   refused (confirmed, J13).
4. Rows that need the decision become eligible in the same pass.

`carried_by` is one of `tasks [T-…]`, `doc <path>`, `superseded by D-m`,
`work-only` or `withdrawn`. The first four are §1.12's. `work-only` means that the
option creates no rows, and the rows that need the decision or the ingest item carry it.
`withdrawn` is new
(**judgment**, F2-J10). A decision closed with no option gets `superseded by D-m`
or `withdrawn` from its closing event, with no `decision.carried`.

**What a carried row gets** (**judgment**, F2-J11, except as labelled):

- `needs` on the decision. The need is met at once. It makes the built-on count of
  the decay guard see the row (J41), and makes the row wait again if the ruling is
  suspended.
- The priority of what it unblocks (confirmed, §1.5): the highest priority among
  the waiting rows, else the raising task's, else P2.
- The goal, or `maintenance`, that the entry names. If that goal is no longer
  `open` when the ruling applies, the row goes to the maintenance lane, because
  J32 refuses a row on a closed goal. Rows of a redesign take the original's
  priority, goal and milestone (confirmed, J10).
- **`covers`, from its subject.** If the decision is about a task, a row that links the
  task's goal takes that task's `covers`. If it is a goal redesign, the row covers every
  item that the goal had when the draft that is applied was ordered, except one that a
  planner result named in `already_met`. An item that was added after that is not covered,
  because the option never saw it, and it gets its own `decompose`. Every other carried
  row covers nothing. So a
  goal's item stays covered when its row was redesigned, also when that row was dropped
  for a replaced ruling before the answer, and
  [flow 11 §6.2](flow-11-generators-goals.md#62-the-goal-rule-a-goal-is-never-idle) starts
  no `decompose` for work that the answer's rows already have. Without it the item would
  be built twice.
- The chosen option and the answer's note in its prompt. Every row that needs the
  decision gets these, also one that was waiting for it.
- `rulings[]`, a list of `{decision_id, ruling_no}`: the rulings that the row
  exists for (**judgment**, F2-J16). A carried row names its own decision. If the
  decision is about a task, the row also gets that task's `needs`, and those of its
  rulings that are current when this ruling applies. A ruling that was replaced earlier is
  left out (**judgment**, F2-J20). Whoever answers after that replacement sees in the list
  that the subject ended ([§9](#9-blocked-on-you-two-views)), and the rows of the answer
  would otherwise be dropped at once.

**Built** (2026-12-24): the four steps, `ran_with[]`, the prompt, and each point of the list above
but `covers[]`. How the parts work:

- **One rule carries every ruling** (**judgment**, F2-J60): the first one in force that has no
  `carried_by`, whether a default or an answer made it. Its rows and `decision.carried` are one
  batch, before anything launches, so the new rows compete in the same pass.
- **A ruling that is suspended** holds its rows that have not started, through their `needs`. A
  `running` one goes on. An answer that keeps the option makes no new row (F2-J31).
- **A bad dep or kind stops nothing** (**judgment**, F2-J61). The check of the entry
  ([§4](#4-drafting)) refuses such a row. If one is in the log all the same, the core leaves out a dep that
  names no task and no `key`, and a dep that leads back to its own row, so that no circle stays. A
  `key` goes before a task id. A row of kind `fixer` becomes a `worker`.
- **Too many deps would stop a ruling.** A dep moves once for each task of a chain that handed its work
  on, and a pass that makes more than 10,000 decisions is refused whole. So the check of the entry
  allows 20 rows with 10 deps each (F2-J72). Such an option settles on chains of 49 tasks. On longer ones an
  answer that chooses it is refused each time, with an `input-refused` alert. The decision stays open for an
  answer with another option, and the rest of the board goes on. This holds only for a ruling that is an input. A
  default is made by a rule and has no input of its own. The core takes one that is too large back, and raises
  the alert `decision-default-too-large` ([§5](#5-the-default-gate), F2-J94).
- **The prompt quotes the question, the option and the note** (**judgment**, F2-J62), under the
  heading "Decisions" before the brief. It holds each ruling in `ran_with[]` that no other option
  replaced, and says whether it was applied by default or chosen by the user or the driver. When a
  mark has suspended the ruling, also for a row that an `unstick` launches again, the prompt says
  "The user is deciding this again." directly under the id. A row that ran with no ruling has no such heading.
- **The prompt quotes what was found out** (**judgment**, F2-J130). A row whose `deps` name a `research` row
  has its findings under the heading "Findings", after the decisions. So an option can first find
  something out and then build on it.
- **Not built:** what replaces a ruling ([§7](#7-replacing-a-ruling)), and `covers[]`.

**Every launch records its rulings** (**judgment**, F2-J17). When a row launches, the
core adds to its `ran_with[]` the ruling in force of each decision that it needs, in
the shape of `rulings[]`. So `rulings[]` says why a row exists, and `ran_with[]` says
which options its work followed. A row that waited for a decision has only the second. A need on
a duplicate gives the ruling of the decision that replaced it. An `unstick` can pass a decision
whose ruling is suspended. It adds nothing for it, and what an earlier launch added stays.

**Follow-ups inherit** (**judgment**, F2-J16 and F2-J17). A row that comes from another
row's `follow_ups[]` or `finished_by` gets that row's `needs`. Its `rulings[]` are the
`rulings[]` and the `ran_with[]` of that row, because it exists as a result of that run.
Without them, work split off from a row would go on building an option that was
replaced. The rows of a goal that came from a decided ingest item get them from the item
([flow 11 §1.4](flow-11-generators-goals.md#14-goal)). **Built** (2026-12-25) for the rows of a result, and for a fix round,
which gets the `needs` of the row whose pull request it repairs (**judgment**, F2-J136). So no repair
starts on an option that is suspended.

**Redesign** (confirmed, J67). The original row is `blocked` with reason
`redesign` and `needs` on the decision, from `raised` on. The ruling creates the
follow-ups, and the original closes `done` with `finished_by` the first of them.
The stale-blocked alert stays off while the decision is `raised`, `open` or `held`.
If the original was copied for a replaced ruling and the decision stayed open, the copy
is `blocked` in its place and is the original from then on
([§7.1](#71-what-happens-to-each-row)). It closes on the brief of the row it copies. If
the decision closes with no option after all, the copy is `queued`.

**Built** (2026-12-25), without the copies. In the pass of the answer:

- The rows of the option are `queued` with the priority of the original. The original is `done`, and
  `finished_by` names the first row.
- The core closes each open pull request of the original
  ([flow 6 §7](flow-06-landing.md#7-done-semantics)). It never deletes the branch, so a row can go on from it.
- A task that waited for the original waits for **all** rows of the option, and not only for the first
  ([flow 4 §2](flow-04-scheduling.md#2-waiting-filters), F4-J101). A hold follows the first one alone ([§2](#2-states-and-transitions)).

Meanwhile, and after:

| what happens | what the core does |
|---|---|
| the pull request turns green while the decision waits | it gets no review and does not land (P4, [flow 6 §4](flow-06-landing.md#4-lander-pre-check)). The tasks of the option replace it. A person can merge it on GitHub, and needs the right to pass the ruleset when the repo requires `review` |
| a person turns on auto-merge for it | the core turns it off, as for every pull request that it does not land (F6-J70) |
| a person puts it into the merge queue | it stays there, and its merge ends the task as in the next row |
| a person merges it | the task is `done`, and the decision closes with `original-done` when it is the driver's. The user's stays open, and so does one that another row needs, until that row has ended too (F2-J154) |
| a person merges it into another branch | the task still waits for the answer. That pull request needs no close |
| a person closes it | the task still waits for the answer, and is not started again |
| a person opens it again after that | it counts as before, also though the task lost it at the close. The page of the decision and the alert `pr-pushed` say so (F6-J196), an answer closes it, and no default follows (F2-J155). When it was linked last and a person merges it, the task is `done` |
| a person pushes to it | the alert `pr-pushed` says what becomes of that head, and no default follows (F2-J155). An answer closes the pull request, and the branch stays |
| it merges as the option takes effect | the core reads GitHub back, records the merge and closes nothing. The rows of the option go on, and read the merged work on the integration branch. **Gap:** no alert says that these rows may not be needed any more (F6-J143). `core status` alone says `merged before the core could close it`. A repo that requires `review` raises `review-mismatch` when the core had not passed that head. A person drops the rows that nobody needs with `core task drop` |
| `core task unstick` on the task | refused. The text names the decision |
| `core task drop` on the task | the decision closes with `original-dropped` when it is the driver's. The user's stays open, and so does one that another row needs, as after a merge. The drop is refused while a pull request that the task lost is open again: close it on GitHub first (F4-J45) |
| `core decision withdraw` | refused while the task waits for it |
| `core decision defer` until the task itself, or a task that waits for it | refused as a circle |
| steer, a mark, a new draft | as for any decision |
| a row of the option fails in the same way | it gets a redesign of its own. `tried.txt` tells its drafter of the ones before |

**The uncarried-answer alert has nothing to catch here.** ANSWER_STALE_MIN (J7)
covered answers that nobody carried. Steps 1 to 3 are one transaction, so that
state cannot occur.

## 7. Replacing a ruling

A ruling is replaced when the driver or the user overrides a default, or when a
new draft leads to a different default (F2-Q3 A). An answer closes the decision, so
only a default can be replaced. If the option is the same, nothing is created and work
goes on. A ruling *ends* without a successor when the ruling that its decision rests on
is replaced: the subject is a row of that ruling ([§7.1](#71-what-happens-to-each-row)),
or an ingest item that is read again.

Otherwise `ruling_no` goes up, and the core applies this section in one transaction
(**judgment**, F2-J12, F2-J16 and F2-J17, except as labelled). The aim fixes every
case: **afterwards the board holds the work it would hold if the new option had been
the first ruling, and the undo of the old option comes first.**

**What is built** (2026-12-26). Nothing can replace a ruling yet: `core decision answer` takes only the option of the default
(F2-J50), and the gate follows no draft that leads to another one (F2-J78). What a replacement does to the rows of the old
option is there for the change that lifts both:

- The decision keeps each replaced ruling, so a `ruling_no` never comes twice (F2-J160).
- The rows of the old option never start again ([§7.1](#71-what-happens-to-each-row), `rules/old_rulings.rs`, F2-J161), also not by
  `core task unstick` (F2-J164). No task ends as a duplicate of one (F2-J165). The alert `follow-ups-dropped` tells of a follow-up that
  ended so (F2-J162), and `pr-closed` of a PR that a person can want (F2-J166).
- An edge to such a row moves to the rows of the option that applies now, which is step 3 of [§7.2](#72-who-waits-for-whom)
  (F4-J102). A hold moves to the one row, or ends with `ruling-replaced` (F2-J163).
- The batch that carries the new option out has the revert rows first, then the rows of the option, then the copies
  (`rules/replace.rs`, F2-J167, F2-J168). An edge to a row that was copied goes to the copy (F4-J103).
- One function says who waits for whom, and reads it from the board on every pass ([§7.2](#72-who-waits-for-whom), `waits.rs`, F2-J177).
- A person can end each wait for the undo, and an alert or a refusal says how. An alert names what stays of an old option
  (`rules/undo.rs`, F2-J172, F2-J178).

Not built: the end of a decision about an old row that has a default or that no redesign raised, the redesign that goes on with a copy, the
replacement of a steered default, what the prompts of a revert row and of a copy say about the old option, the list of the dropped follow-ups
on the page of the decision, and the decay guard.

### 7.1 What happens to each row

The first relation that fits a row applies. "The ruling" is the one being replaced.

| relation to the ruling | test | example |
|---|---|---|
| *made* | `rulings[]` names it | a row of the option, a planner row of a goal that rests on it, a follow-up of either |
| *ran* | only `ran_with[]` names it | a Q1 follow-up or a driver's goal row that was launched under it |
| *waits* | the row needs the decision, and neither field names the ruling | the same row before its first launch |
| *revert* | it undoes an earlier ruling of this decision | — |
| *built on* | none of the above, and a `done` edge leads to a *made* or *ran* row | a task that uses the result of a carried row |
| *none* | all other rows | unrelated work, and `fix_of` rows, which follow their PR ([flow 6 §7](flow-06-landing.md#7-done-semantics)) |

| relation | unstarted: `queued`, `paused`, `blocked` | `running`, also while it waits on its PR | `done` | `dropped` before |
|---|---|---|---|---|
| *made* | dropped, `ruling-replaced` | carries to the end. If it would become unstarted, it is dropped instead | stays, and the revert rows undo its work | nothing |
| *ran* | dropped, and **copied** | as *made*, and **copied** now | as *made*, and **copied** | nothing |
| *waits* | stays, follows the new option, and waits for the revert rows | carries on. It belongs to an earlier ruling of this decision, and that replacement has provided for its work: a copy if the row *ran*, the option's rows if it was *made* | nothing. It closed without a run, or it ran with an earlier ruling | nothing |
| *revert* | stays | carries on | nothing | nothing |
| *built on* | stays. Its edge moves to the successor ([§7.2](#72-who-waits-for-whom)) | carries on. If it becomes unstarted, its edge moves then | stays. The prompt of the revert rows lists it | nothing |
| *none* | nothing | nothing | nothing | nothing |

**The core then creates three kinds of row**, all `queued` but a copy that stands where
its original stood:

1. **Revert rows**, from the undo plan of the replaced ruling's draft (confirmed, J15),
   if the `ran_with[]` of any row but a repair names the ruling. Otherwise there is nothing to undo.
   A plan without `rows[]` gives one row that carries its other lists. The prompt lists
   every task built on the old ruling with its PRs, computed from the graph when the row
   launches. A revert row has no `rulings[]` and no `needs` on the decision: it stays
   needed if the ruling is replaced once more, and it must not wait for itself. It has the
   priority of the rows of the new option, which wait for it. It has no goal and is in the maintenance lane (**judgment**, F2-J179). A `dep` of the
   plan on a row of the plan stays, and any other one is left out (**judgment**, F2-J167).
   The text of each row ends with a paragraph of the core: if the undo brings back work for an option that was replaced before, it takes that back
   too, until nothing of a replaced option is left. It names the options that the rows of the replaced ruling had to undo. The rows of a redesign of
   such a row get the same paragraph (F2-J171).
2. **The rows of the new option**, as in [§6](#6-carrying-a-ruling-out). There are none
   when the ruling ended.
3. **One copy of each *ran* row** that the table marks. That row was not created by the
   option, so no option creates it again, and its work is about to be undone. Without the
   copy a `work-only` option would have nobody to build it. The copy has the original's
   source, text, kind, priority, goal, `covers`, footprint, tags, `needs`, `rulings[]` and
   `done` edges. **The copy stands where its original stood** (F2-J21). The copy of a
   `paused` row is `paused`, with the same reason and wait condition, so a replacement
   does not end the user's pause. The copy of the row that a redesign decision is about
   is `blocked` for that redesign, if the decision is still open after this transaction,
   and the decision is about the copy from then on. This holds whether the original was
   still `blocked`, or was `done` by a default of that decision which ends now. So the
   answer redesigns the copy and closes it `done` with `finished_by`, and the work is
   built once. The copy has `copy_of`, and
   no PR, brief or attempts of its own. Its prompt
   names the brief of the original and says which option that one followed. If the goal is no longer
   `open`, the copy goes to the maintenance lane, also when it was `withdrawn` (F2-J179). A row that has a copy gets no second one, since that replacement has provided for its work.

**The copy is for work, and not for a row** (**judgment**, F2-J168). The work of a row can have gone on elsewhere: in the row that
continued it after a question, or in the one that it ended as a duplicate of. The core follows it from row to row. When the last one
stays, the work stays with it, and there is no copy. When the last one is *made* or *ran*, the undo takes the work back, and the core copies
the last row on the way that no old option made. So a row that a person added is copied when it ended as a duplicate of a row of the
option, and two rows that ended in the same one have one copy, if the later of them was copied. When the last row was `dropped`,
somebody gave up what was left to do. What had merged by then, of that row or of one before it, was in the product all the same. So it is
copied when this undo takes it back, and nothing else of a dropped row is (**judgment**, F2-J187). That is a copy of the row whose work merged,
or of the last copy of that row when a person dropped that one. A row that the core dropped with `ruling-replaced` is not the last one when it or a row before it has a copy: the work went to that copy. The copy needs the decision, also when its original did not. The copy of a bug is about the same surgeries ([flow 8 §7.1](flow-08-recovery.md#71-the-surgery-record-mwe)).

A row that a redesign ended left its work to the option of that decision. The rows of the option that applies now have it, so the row
gets no copy, whichever decision is replaced. One case is different: the row itself is *made*. Its option rows are then old like the row,
and the core looks further back for the work. The core judges each of these option rows by itself. One that the undo takes back is copied, one
that stays is not, and neither is one that a person dropped before work of it merged. When an old option made these rows, the row before them is copied, and that is the whole work. The copy of a row that waits for its redesign starts afresh, and does not need that decision.

**The rows of an old ruling.** A row belongs to an old ruling when its `rulings[]` or
`ran_with[]` names a `ruling_no` that is no longer the current one. **Such a row never
starts again.** This holds on every later pass: when it dies, checkpoints, loses its PR
or becomes `blocked`, the core drops it instead, and raises no redesign decision for it:
its copy or the new option has the work. A follow-up that it still creates is dropped in
the same pass. `core task unstick` refuses it while it waits on its PR, and an `unstick` that still waits for a launch
is cancelled. The way out is a close of the PR on GitHub, after which the core drops the row (**judgment**, F2-J164).
When there is no PR to close, `core task drop` ends the row: the core gave up opening it, somebody merged it into another branch, or
GitHub no longer shows any that was open.
The drop closes each open PR of the row, also one that somebody closed before and opened again, and one that turns up later. When
no run reported the head of such a PR, or somebody opened it again, the alert `pr-closed` names it (**judgment**, F2-J166).

**No task ends as a duplicate of such a row**, or of a task that left its work to one (**judgment**, F2-J165). The
work of the old row is undone, so nobody would do that of the duplicate. The core refuses the result, and the next run
reads why.

**A row that undoes an option is no duplicate of any task** (**judgment**, F2-J171). The core refuses its result in the same way, also
for a row to which a revert row left its work. The reason says to take back what is left, and to finish also when nothing is left. The work
of the other task could be undone by a later replacement. The work for the old option would then be there again, with nobody to undo it.

**Dropped follow-ups are shown to the driver.** A follow-up may report something that
has nothing to do with the option, such as a bug. The core cannot tell, because it reads
no text. So the alert `follow-ups-dropped` names the decision and the row from
`follow_ups[]` that was dropped this way with its title, one alert for each row (F2-J162), and the decision page
lists them with their texts. The driver adds the ones that still matter with `core task add`.

**A decision about a row of the replaced ruling loses its subject** (**judgment**,
F2-J20). Its question came up in work for the old option, and by the aim above it would
not exist. Its option rows inherited the replaced ruling, so the table drops them. This
holds for a subject that is *made* or *ran*, whether the replacement drops it, lets it
run on or finds it `done`. The core settles each such decision in the same transaction:

| the decision | what the core does |
|---|---|
| has no ruling | as for every subject that ended ([§2](#2-states-and-transitions)): the driver's closes with the reason `ruling-replaced`, an unrated one closes when its rating makes it the driver's, and the user's stays open. A redesign decision that stays open, and whose row is copied, is about the copy, which is `blocked` for it. If it closes later, the copy is `queued` |
| has a default, in force or suspended | the default ends by this section, as a replacement with no new option. Its revert rows come first, and the revert rows of the replaced ruling wait for them. Then as in the row above. A user's decision that stays is `open` and has no ruling |
| is `answered` with an option | stays as it is. A person chose the option, and the core does not ask again. Its rows are rows of the replaced ruling, and the table decides for each |

A default that ends this way is replaced in turn, so the rule applies again to the
decisions about its rows. The core does not create the option's rows again: they would
build the old option's work under the new one. The needs on a decision that closes are
removed ([§1.1](#11-decision)), also for a row that came to need it through
`duplicate_of`. The alert `decision-rows-dropped` names each decision that this rule
touched, the decision that was replaced, the rows of its option that were dropped or will
be undone, and the rows elsewhere that needed it. The driver adds what still matters with
`core task add`, or submits the question again.

### 7.2 Who waits for whom

**The undo of an option** is every task that has to take its work back: the revert rows, and each row that went on with the work of one
of them, after a question, in a redesign or as a copy. What a run of one of them leaves in `follow_ups[]` is a part of the undo too, with or without a
`needs` of its own (**judgment**, F2-J188). The worker lands what stands and leaves the part that waits for an answer there, and nothing tells the core that an entry is
about something else. The decision keeps all these rows with the replaced ruling. A task has the undo of one option at
most. Of two undos the one whose revert rows came later is the newer one. Two rows have none: what goes on from a row that was dropped with its own option,
because that replacement has provided for its work, also when a person answers an older question about such a row. And a follow-up of a
repair: a repair asks nothing, and its page tells it to leave each fault there that it sees beside its own. A row that is `done` can have a copy, and the
user can still answer a question about how that row goes on. Then the rows of the answer take the old work back too, so they have the undo beside the copy.

**The waits** (**judgment**, F2-J177). On every pass the core reads from the board which tasks a row waits for:

1. **Its deps.** A row waits for each task of `deps[]` whose edge is not met ([flow 4 §2](flow-04-scheduling.md#2-waiting-filters)).
2. **The undo, before the new option.** A row that needs a decision waits for each unfinished task with the undo of a replaced option of that
   decision. Two rows do not: a repair, and a row with the same undo.
3. **The old work, before its undo.** A task with the undo of an option waits for each *made* or *ran* row of that option that is at work. Such a
   row has not ended, or a PR of it is open, also one that it lost by a close and that somebody opened again. A PR that no poll can read
   does not count, because no poll would show its close.
4. **A ring opens at its newest undo.** Where these waits lead from a task with an undo back to that task, and no newer undo is on the way, it does
   not wait for the next task of the ring. A wait that an older undo lost in this way closes no other ring.

**So no ring is left, whatever its length.** Deps alone make none, because the core removes an edge that would close one. A row that rule 3 waits
for runs or has ended, because the core ends each unstarted row of a replaced option first. So it waits for nothing. Its repair waits for no undo either. Each ring therefore passes through a task with an undo by rule 2, and
one of the undos in it is the newest. That one leaves the ring somewhere, because the rows of one undo wait for each other only by deps. Rule 4 takes away that wait.

**The newest undo goes first**, and the other tasks of the ring follow in turn. Two undos wait for each other when a row of each needs what the other
one undoes. Three can do so in a ring, and a plain task can stand between two of them. In each case one has to start while work of an old
option is still there. The rows of an option can have undone only what was replaced before them. So the newest undo can bring back what an older
one took away, and the older one can bring back nothing of the newer one. The older one comes after it and finds everything. Nobody is told,
because nobody has to act. A task with no undo never starts on work of an old option.

**It can go before one of its deps.** Then it starts without work that somebody said it builds on. In each ring some row waits by rule 2 for this undo. The
other way to open the ring takes that wait away. That row can be a task with no undo, and it would start on the work of the old option. The
dep could not have ended before the undo in any other way. The prompt of the run names each task that it did not wait for, and says that what
this one builds is not there yet, and that what it takes back can still be there.

`core task unstick` passes these waits, as it passes every filter (F4-J33). Then a task can start on old work, and a person asked for that.

Not built: a replacement that also ends the defaults about its rows ([§7.1](#71-what-happens-to-each-row)) makes several undos at once. Rule 3 then
says too that a task with an undo waits for each unfinished task of an undo that the same replacement made before it. Such a wait leads to an older
undo, so rule 4 opens each ring that it closes.

Two more things follow the work to its new place on every pass:

| what | goes to | event |
|---|---|---|
| a `done` edge of an unstarted row to a row of an old ruling | that row's successor | `task.dep_changed` |
| a hold whose trigger is a row of an old ruling | that row's successor, if it is one row ([§2](#2-states-and-transitions)) | `decision.held` |

A redesign decision that stays open, and whose row is copied, is about the copy ([§2](#2-states-and-transitions)). The replacement sets that.

**The successor** of a row is found in this order (**judgment**, F2-J12):

1. its copy;
2. the successor of the row that it was split off from, through `follow_ups[]` or
   `finished_by`, as far up as that chain goes. Only a copy of such a row counts;
3. for each replaced ruling that the row names in `rulings[]` or `ran_with[]`: all rows
   of the option that is current now for that ruling's decision, if that decision still
   has a ruling. A row that names replaced rulings of two decisions gets the rows of
   both.

Beside the rows of step 2 or 3 the edge also goes to the copy of each row whose work went to the old one. An edge to that row was moved
here when it ended, and its work is in the copy now (**judgment**, F4-J103).

The rule is applied again to each row of its result that belongs to an old ruling itself,
so an edge ends on the newest copy and on the newest option. The walk ends: a row of step
3 was created at or after the replacement that led to it, so it can only name a ruling
that was replaced later, and each further step uses a later replacement. If there is
nothing at all, the edge stays and the alert `dep-dropped`
names it. **Such an edge is not met**, also when the old row is `done`: its work is being
undone, so nothing may build on it
([flow 4 §2](flow-04-scheduling.md#2-waiting-filters)).

**How a person ends such a wait** (**judgment**, F2-J170, F2-J177).

| what holds the wait up | what ends it | what names it |
|---|---|---|
| the open PR of an old row that ended, which somebody opened again | a merge or a close on GitHub. When no poll can read the PR any more, the wait ends by itself | the alert `pr-still-open`, and the refusal of `core task remove-dep` |
| a `running` old row, also when its repair waits or can start no more | its own way out ([§7.1](#71-what-happens-to-each-row), F2-J164) | the alerts on its PR, and the refusal of `core task remove-dep` |
| a `running` row with the undo, whose PR was deleted | `core task drop`, which gives the undo up | the alert `pr-unreadable`, and the refusal of `core task remove-dep` |
| any other unfinished row with the undo | `core task drop`, once the row takes it | the refusal of `core task remove-dep`, with what stands in the way |

**What stays of an old option** (**judgment**, F2-J172, F2-J178). The alert `option-not-undone` comes when nobody takes work of an old option back
any more. It stays, and names the option and what a person can do. There is one for each of these:

- **A dropped task with an undo**, whoever dropped it. When other tasks have or did a part of that undo, the alert names them. It
  names a PR of the task that merged before the drop, because only a run that finishes says that nothing of the option is left. It also names
  the rows that ended as a duplicate of the task, so `duplicates-dropped` does not come as well. No alert comes when another task has the undo of the
  dropped one: a copy, or the rows of another option of its redesign. When such a task comes after the drop, the alert ends (F2-J187).
- **A PR of an old row that merges too late.** Somebody opened it again, or no poll could read it for a while. The undo that
  finds its work has to start after the merge. So the core looks at the tasks with the undo when it sees the merge. If one of them has started or is
  done, or none is left, the alert comes. One that is blocked with a pull request of its own counts as started, also after a close, because it is `done`
  when somebody opens that again and merges it. So does one whose pull request the core is still to open, because `core effect retry` can open
  it long after GitHub refused it. Until the merge `pr-still-open` says what a person can do, and whether the undo takes back what merges now. A row can have worked for two replaced options. Then
  the merge can be too late for one of them, while the undo of the other still finds the work. The alert comes all the same, because a task that needs the
  first decision does not wait for that undo. It names the tasks that need the decision and have started, and those with the undo that is to come, which a
  person waits for first.

**Whether work stays in the product** (**judgment**, F2-J187) is read from the merges, and not from how a row ended. `State::merge_that_stays` answers
for the copies, for both alerts and for the edges. The work of a merged PR stays, unless the undo of a replaced option of its row takes it back. That undo
misses what merged too late for it. It takes nothing back any more when each task with it was dropped and nothing of them merged.

**A decision about an ingest item** has no rows of its own to carry out. The goal that
rests on it has rows, and the tables apply to them. The core then takes back what the
item added to the goal and reads the item again
([flow 11 §5.6](flow-11-generators-goals.md#56-when-a-ruling-behind-an-item-is-replaced)).
That can end the ruling of a later decision about the same item. The revert rows of the
later decision then come first, and those of this decision wait for them. The later ones
never wait for this decision, so this adds no cycle. The same holds for a decision about
a row of the replaced ruling ([§7.1](#71-what-happens-to-each-row)).

### 7.3 The decay guard

(Confirmed, round 8b, G27, J41.) For each `defaulted` decision the core counts the
`done` rows whose `needs` names it, plus their `done` dependents through `deps`, each
once. At `decay_flag_n` (5) it moves to the top of the list as "getting expensive to
undo". Nothing pauses. Keeping or overriding the default clears the flag. The count is
computed, so it has no event.

### 7.4 Tests that the code must have

Each test drives the core with recorded inputs and asserts the rows, edges and alerts by
their literal values. Three rounds of fixes to this section each opened a new hole, so
the fold also gets a property test: random walks over these tables with up to three
replacements, holds, paused rows, drops and ingest items, which check that nothing
deadlocks, no work is lost or built twice, no row has two live copies, no row launches on
a decision that is the user's or suspended, no row is planned for a goal that waits for a
decision, no goal closes while it waits for one, no `decompose` starts for an item that the
rows of an answer cover, no hold stands on a row that cannot launch before its decision is
settled, and no edge is both met and waiting.

1. **Two replacements under a running row.** A row that waits on D-1 launches under
   ruling 1. Ruling 1 is replaced, then ruling 2, while the row still runs. The row
   carries on, it has exactly one copy, and the copy follows ruling 3.
2. **A nested decision.** A row of D-1's option raises D-2, and D-2 defaults. D-1 is
   replaced. D-2 is closed with `ruling-replaced`, its revert rows come before D-1's, and
   `decision-rows-dropped` names it. The same with D-2 answered: it stays, and the alert
   names its rows.
3. **An answer after the subject ended.** D-2 is the user's and about a row of D-1's
   option. D-1 is replaced, then the user answers D-2. The rows of the answer are `queued`
   and wait for D-1's revert rows.
4. **An edge three levels down.** A row has a `done` edge to a follow-up of a follow-up of
   a row that ran with the replaced ruling. The edge moves to the copy of that row. With no
   copy and no current option, the edge is not met and `dep-dropped` names it, also when
   the old row is `done`.
5. **A hold on a copied trigger.** D-2 is `held` on a row that ran with D-1's ruling.
   D-1 is replaced. D-2 stays `held`, now on the copy.
6. **A paused row.** A `paused` row that ran with the ruling is copied. The copy is
   `paused` with the same reason, and does not launch.
7. **A field from a duplicate.** A `raised` decision that is marked `fundamental` closes
   as a duplicate of a `defaulted` one. That one is `open`, its default is suspended, and
   `core decision next --for user` shows it.
8. **A new item beside a waiting decision.** A goal has a typed criterion a2 and a
   criterion a1 that rests on D-1. A row that covers both is `blocked` for redesign with
   D-2, the user's. D-1 is overridden, so the row is dropped and a1 is taken back. No
   planner job starts for a2. The driver adds a criterion a3, and no planner job starts
   for it. The user answers D-2. The rows of the answer have the `covers` of the dropped
   row and name D-1 and D-2 in `needs`. No `decompose` starts for a2. One starts for a3,
   and its rows do not name D-2, which is `answered`. The same holds when D-2 is a goal
   redesign and a3 is added after its draft was ordered: the rows of the answer do not
   cover a3.
9. **A duplicate of a decision elsewhere.** A row of a goal raises D-2 with a follow-up
   that needs it. D-2 closes as a duplicate of D-7, the user's, whose subject is in no
   goal. The driver drops the follow-up. The goal is not planned again until D-7 has a
   ruling.
10. **A redesign across a replacement.** A row needs D-1, ran with its ruling, and is
    `blocked` for redesign with D-2, the user's. D-1 is replaced. The copy is `blocked`
    with the reason `redesign`, and D-2 is about it. The user answers D-2. The copy is
    `done` with `finished_by`, the option's rows are `queued`, and no other row has the
    work. The same with D-2 unrated and then rated the driver's: D-2 closes, and the copy
    is `queued`. The same with a default of D-2 that was suspended by a mark: the default
    ends, the copy of the `done` row is `blocked`, and the answer builds the work once.
11. **A hold across a milestone.** D-2 is about a finished row of a goal of the active
    milestone and has no ruling. Deferring it until a row of a pending milestone is
    refused. A hold that a later duplicate turns into such a circle is opened with the
    outcome `cycle`.
12. **A re-plan under a default that is marked later.** D-2 is about a row of a goal and
    `defaulted`. A re-plan makes a row, which names D-2 in `needs`. The driver marks D-2
    `fundamental`. The row does not launch.
13. **A hold on a trigger that is redesigned into two rows.** D-1 is `defaulted` and
    steered, so it is `held` on the research row R. R is redesigned, and the ruling makes
    r1 and r2. D-1 stays `held`, now on r1, with `decision.held` and the cause
    `trigger-moved`. When r1 is `done`, D-1 is `open` with the outcome `done`, and it does
    not default before the new draft. The same with a default of the redesign that is then
    replaced by an option of two rows: D-1 is `open` with the outcome `ruling-replaced`.
14. **A goal that comes to wait while it closes.** A goal is `closing` and its agent check
    runs. The driver marks a `defaulted` decision about the goal `fundamental`. The goal is
    `open`, the check job is cancelled, no spec status is written, and no planner job
    starts. After the user's answer and its rows, the goal is `closing` again with the next
    `check_no`. The same when the check's own result carries a question: the result is not
    applied, and the goal is `open`.
15. **A hold across a milestone that an item or a release row holds.** An ingest item
    aimed at the active milestone is `deciding` on D-2, the user's. Deferring D-2 until a
    row of the pending milestone is refused. The same while the milestone is `releasing`
    and a follow-up of its release row names D-2 in `needs`.

## 8. What the driver can do

The driver acts as a user would, first (confirmed 2026-12-22). Each action is a
core CLI command or a button on the decision page, and one recorded event with
`actor=driver`.

| action | command | allowed in | effect |
|---|---|---|---|
| approve or choose | `core decision answer D-n --option B --draft 2 [--note …]` | `open`, `held`, `defaulted`; only on a decision that is the driver's ([§1.2](#12-entry)) | `answered`. In `defaulted`, the same option keeps it and another overrides it |
| have it modified | `core decision steer D-n "could we do X instead?"` | `open`, `defaulted` | a research row, and `held` on it |
| defer | `core decision defer D-n --until T-m` | `open` | `held` on T-m |
| mark fundamental | `core decision mark-fundamental D-n --reason …` | all but `answered` | it can no longer default, and only the user can answer it |
| mark irreversible | `core decision mark-irreversible D-n --reason …` | all but `answered` | it can no longer default, and only the user can answer it |
| withdraw | `core decision withdraw D-n --reason …` | `raised`, `open`, `held`; only on a decision that is the driver's. The user can withdraw any | closed; refused while an unfinished row needs it, or when it has a ruling. A ruling is kept or replaced by an answer |
| draft again | `core decision redraft D-n` | `raised`, `open` | a new drafter job |
| flag a judgment | `core judgment flag V-n --reason …` | any judgment | recorded for the retro; changes no state |

- **A steer and a deferral** are taken from the user and from the driver, whoever's the decision is, in the state
  `open` and without a ruling. On a `held` decision they are refused, and the refusal names the task that it waits for. The driver
  cannot give one while a draft that the user ordered is still to come and its drafter has not failed
  (**judgment**, F2-J146). With a ruling they are refused, also with a suspended one (**judgment**, F2-J151). A drafter or a judge that is at work goes on.
- **Nothing limits the number of steers** (**judgment**, F2-J152). Each one needs a command, and one lasts at a time.
- **No command ends a hold early.** The ways out are an answer, a withdrawal, and `core task drop` on the trigger, after which the
  decision is open with the draft that it has.
- **An answer names the draft it was read from.** If a newer one was posted
  meanwhile, the core refuses the answer (**judgment**, F2-J9). The `--note` goes
  into the carried rows' prompts and no rule reads it. If the note would change what
  gets built, use a steer. Answering a `held` decision does not stop its trigger
  row. The driver drops that row if it is no longer useful. The reply to an answer and to a withdrawal names a row
  that still looks into a proposal, and how it ends: a running one by itself, any other by `core task drop`. When a decision is held on that row, or
  a task waits for it, the reply names those and no command (**judgment**, F2-J150).
- **A mark is given once** (**judgment**, F2-J81). The user and the driver can each give both
  marks, in every state but `answered` (**judgment**, F2-J80). A second mark of the same kind is
  refused, and the refusal says who gave the first. The answer to a mark says whose the decision
  is, what waits for it, which tasks run on, and how to answer it.
- **A redraft** is taken from the user and from the driver (F2-J80), also with a suspended default and
  while an older drafter writes. Each order makes one drafter job. On a `held` decision it is
  refused, and the refusal names the task that the decision waits for. On a `defaulted` one the
  refusal names the answer that keeps the default, and `core decision mark-fundamental`, which stops
  it (**judgment**, F2-J84). The driver cannot order one while the first draft, or one that the user
  ordered, is still to come and its drafter has not failed (F2-J87).
- **What a new draft has to keep.** When the decision is the user's and the driver ordered the draft,
  it keeps every option of the draft before it. A draft that the user ordered can leave options out,
  but for those that every draft keeps (F2-J19, F2-J78) (**judgment**, F2-J86). A draft after a hold follows the order of the
  person who asked for the hold. When the question itself asked for it, nobody ordered the draft, and it keeps every option
  too (**judgment**, F2-J147).
- **Until [§7](#7-replacing-a-ruling) is built, an answer replaces no default.** The core refuses
  an answer that picks another option than the ruling, also a suspended one, and names the
  answer that keeps it (**judgment**, F2-J50).
- **Every refusal says whose the decision is and what the person can do now** (**judgment**,
  F2-J51). When only the user may do it, it names the command that the user runs. It names no
  command that the core does not have, or that the core would refuse on the state as it is.
- **The token decides who gives a command, and no request names it** (**judgment**, F2-J52).
  The check runs twice: when the command comes in, and again after the tick that precedes it, in
  the transaction that records it. So a default or a mark that the tick makes counts. A key gives
  its first answer to the same person for the same command, and is refused for anything else.
- **Fundamental and irreversible decisions take only the user's answer** (confirmed
  2026-12-22 for irreversible ones and for `fundamental` design decisions; all other
  `fundamental` ones **judgment**, F2-J18). The core refuses an answer whose actor is
  `driver` when the decision's `fundamental` or `irreversible` field is set, whoever set
  it. It also refuses the driver's answer when any draft graded the chosen option
  `fundamental`. The driver then marks the decision and brings it to the user. The same
  test covers `core decision withdraw`, because a withdrawal settles the question too
  (**judgment**, F2-J19).
- **An unrated decision waits for its rating** (**judgment**, F2-J19). Until then the core
  refuses the driver's answer and withdrawal, and the refusal names the job it waits for.
  The price is one drafter or judge run. If the drafter fails at its cap, the driver orders
  a new draft, or the user answers or withdraws.
- **How the user answers.** The driver presents the decision and prepares the `core
  decision answer` command, and the user runs it with the user's own token. Once the
  decision page of [§12](#12-ui-view) works, the user can answer there instead. `core page`
  signs them in with the same token, and the page itself never gets it. That the driver asks the user is confirmed. The two ways are **judgment**
  (F2-J18), from the user's "if a UI is funtional then maybe the user could also drive the
  factory-factory UI to answer?". The token already decides the actor (verified,
  `crates/fc-core/src/operator.rs`; the check **judgment**, F2-J4). On one machine this
  makes the record honest; it does not stop a driver that reads the user's token.
- **The marks** are for a decision that the factory graded too low (confirmed 2026-12-22
  for `fundamental`; `irreversible` **judgment**, F2-J15). Either one hands the decision
  to the user. On a decision whose default
  is in force, a mark suspends the default (**judgment**, F2-J8), as the other two ways
  of [§1.2](#12-entry) do. Live attempts finish, and queued rows and relaunches wait for the answer. The
  answer then continues or replaces the ruling by [§7](#7-replacing-a-ruling). If a
  running row is about to do something that cannot be undone, the driver ends its run
  with `core attempt kill` in a surgery
  ([flow 8 §7.2](flow-08-recovery.md#72-the-surgical-commands-for-recovery-mwe)). The
  row then waits for the answer like every other queued row. If the answer picks another
  option, [§7.1](#71-what-happens-to-each-row) drops it.
- **A flag is not a correction.** A judgment has one flag, and `core judgment show` prints it. A
  second one is refused (**judgment**, F2-J85). To change the outcome, the driver also answers,
  steers or marks. The daily retro reads flags, marks and overrides per judgment
  kind and tier [v1]. Until flow 9 exists they are recorded and listed.
- **The research row of a steer** is a `research` task (tier `frontier`, §1.10)
  with the `{findings}` payload of
  [flow 11 §5.3](flow-11-generators-goals.md#53-the-unclear-path). It never needs
  the decision it serves. It links the goal of the decision's subject while that
  goal is `open`, and is in the maintenance lane otherwise. The new draft reads its
  brief, which every finished row has. The run gets the newest draft in `draft.txt`, so that it knows what the
  proposal is compared with. Without a model for `tiers.frontier` the row waits, and the alert `unfittable` says why.
- **Surgery** comes only after these actions fail (confirmed 2026-12-22). It uses
  recorded core commands, never a database edit, and files a factory bug.
  [Flow 8 §7](flow-08-recovery.md#7-the-drivers-path-when-something-is-stuck) owns
  it: the commands `core surgery open` and `core surgery close`, and the events
  `surgery.opened` and `surgery.closed` with driver class `unstick`. This flow adds
  no surgical command. A decision has nothing to unstick that §8 cannot do.
- **Event class.** These events carry a new driver class, `decide`
  (**judgment**, F2-J13). They are ordinary use, so they are not `unstick` and do
  not count against the handover.

### 8.1 Every path that could settle a decision

(**judgment**, F2-J19, except where another rule is named.) This table lists every command
and every core rule that can close, replace or regrade a decision, or go around it. It
says what each one does when the decision is the user's or still unrated
([§1.2](#12-entry)). A new command or rule that touches decisions needs a row here. "Driver"
means the driver's token.

| path | the user's decision | an unrated decision |
|---|---|---|
| **Commands on the decision** | | |
| `core decision answer` | refused for the driver | refused for the driver until it is rated |
| `core decision answer` with an option that any draft graded `fundamental` | refused for the driver | refused for the driver, also after the rating |
| `core decision withdraw` | refused for the driver | refused for the driver until it is rated |
| `core decision steer`, `defer` | allowed. The decision is `held`, stays the user's and stays in the user's list. The user can answer it meanwhile. The driver cannot give one while a draft that the user ordered is still to come (F2-J146) | allowed from `open`, with the same limit for the driver. A pass that runs goes on, and its rating counts |
| `core decision redraft` | allowed, but for the driver while the first draft, or one that the user ordered, is still to come (F2-J87). Neither field is cleared, and an option keeps the grade `fundamental`. A draft that the driver ordered keeps every option (F2-J86) | allowed, with the same limit for the driver. The decision stays unrated until the new draft is rated |
| `core decision mark-fundamental`, `mark-irreversible` | can set the second field too. No command clears either | the decision becomes the user's |
| `core judgment flag` | changes no state, also on the judgment that set the field | the same |
| **Other commands** | | |
| `core task drop` on the redesigned row, the merge of its pull request on GitHub, `core goal withdraw` on the goal | the decision stays open. The user's list shows who ended its subject, and why. The goal of a dropped row is not planned and does not close until the ruling ([flow 11 §6.3](flow-11-generators-goals.md#63-every-way-a-row-of-a-goal-is-made)) | the rating goes on. The decision then closes if it is the driver's and no other row needs it, and otherwise stays open |
| `core task drop` on a row that needs it | the row ends. The decision stays open | the same |
| `core decision answer` or `withdraw` on another decision about the same ingest item, after which the item is `returned` or read again | the decision stays open. A suspended default that it had ends and is undone | as for a dropped row. A default that it had ends and is undone |
| `core ingest add` with a text that assumes an answer | the item waits for the decision if the `ingest` job names it in `covers[]`, in every state of the decision ([flow 11 §5.2](flow-11-generators-goals.md#52-items)) | the same |
| `core task add`, `core goal add`, `core goal edit` with work that assumes an answer | the decision stays open, and every row that needs it still waits. **The core cannot see that the new work goes around it**, because it reads no text | the same |
| `core task remove-dep` | takes a task only. No command removes a `needs` | the same |
| `core task unstick` | refused: it takes a row that is `blocked` for `relaunch-cap`, and this one is `blocked` for `redesign` | the same |
| `core attempt kill`, `core host revoke` on the drafter or the judge | the job starts again and the death is not counted | the same, so neither can end a rating |
| **Core rules** | | |
| the default gate ([§5](#5-the-default-gate)) | no default. One that is in force is suspended | waits for the rating |
| the judge's `agree` with a `rated` of `fundamental` or `irreversible` | recorded as `disagree` | the decision becomes the user's |
| a judge that fails at its cap | nothing | the pass has ended with `failed`. The decision becomes the driver's, on the drafter's grade `moderate`, and cannot default on this draft |
| a new draft with a lower grade or without the class | the fields stay | an option that was graded `fundamental` keeps that grade. If the draft recommends it, the decision becomes the user's |
| the trigger of a hold is `done` or dropped | the decision opens for the user | the gate waits for the rating |
| the drafter returns `duplicate_of` D-m | D-m gets the fields, so D-m becomes the user's and its default is suspended. A `defaulted` D-m becomes `open` ([§2](#2-states-and-transitions)). Refused if D-m was answered with the driver's token | closed. The needs follow D-m, and D-m's own rating applies |
| the core ends the subject: it drops the row for a replaced ruling or a withdrawn goal, withdraws a goal with no criterion left, returns the item or reads it again | as for the commands above: the decision stays open | as for the commands above |
| the replacement of a ruling ([§7](#7-replacing-a-ruling)) | only the user's answer replaces its suspended default | a steered default stays in force until the decision is rated |
| the replacement of the ruling that its subject row belongs to ([§7.1](#71-what-happens-to-each-row)) | the decision stays open. A suspended default that it had ends and is undone. The rows of a later answer stay ([§6](#6-carrying-a-ruling-out)). If the decision is a redesign and its row is copied, the copy is `blocked` and is the subject, so the answer builds the work once | closes when its rating makes it the driver's, and a `blocked` copy is then `queued`. A steered default that it had ends and is undone |
| every job or rule that makes a row for a goal ([flow 11 §6.3](flow-11-generators-goals.md#63-every-way-a-row-of-a-goal-is-made)) | nothing is planned for a goal and it does not close while a decision about it has no ruling in force. A goal that is `closing` goes back to `open` ([flow 11 §6.1](flow-11-generators-goals.md#61-states)). That table lists every path. A planned row needs every decision about its goal that is not `answered`. The survey gets every decision that is not `answered`, and a proposal that covers this one waits | the same |
| a hold on a trigger that waits for the decision ([§2](#2-states-and-transitions)) | refused, and opened if it becomes one later | the same |
| the decay guard | flags only | flags only |
| **Outside the core** | | |
| a restored dump ([flow 8 §9](flow-08-recovery.md#9-backup-and-restore-mwe)) | the decision has its state in the dump. A field or an answer recorded since is lost. The driver tells the user which period was lost, marks the decision again, and the user answers again | the lost draft or pass runs again |

**A user's decision whose subject ended** stays in its state, and its hold, if it has one,
ends as usual. So the direction is still the user's to set, and rows elsewhere that need the
decision do not start without an answer. The user has two ways to end it:

- **An answer.** The option's rows are created as in [§6](#6-carrying-a-ruling-out), and go
  to the maintenance lane if their goal is no longer `open`. They are not rows of a ruling
  that was replaced before the answer, so they stay (F2-J20). A row or goal that ended
  stays ended.
- **A withdrawal**, when no unfinished row needs it.

An unrated decision whose subject ended closes as soon as its rating makes it the
driver's. This comes before the default gate, so it creates no rows.

If the subject was an ingest item, and an item comes to wait on the decision again, the
decision has a subject again.

**Two paths are left to the driver's instructions**, since no structured field shows them:
typed-in work that assumes an answer, and a restore. For the first one the decision itself
stays open and in the user's list.

## 9. "Blocked on you": two views

One list, two sort orders, and the first is the default (confirmed 2026-12-22,
F2-Q6). It holds every `open` decision, plus the `defaulted` ones that the decay
guard flagged. Both views put flagged defaults first, by built-on count. The first sort
key of "Most blocking" is not in the answer that the user confirmed, which went from the
flags straight to the count. It is a **judgment** (F2-J14) that the user has not seen.

| view | then sorted by | good for |
|---|---|---|
| **Most blocking** (default) | first the decisions that hold the current milestone ([flow 11 §8.1](flow-11-generators-goals.md#81-states)); then the number of unfinished rows that wait on the decision, with their dependents through `deps`, highest first; then the oldest; then the id | unblocking the most work now. The core computes it, so it is never out of date |
| **By priority** | the drafter's `priority`; then the oldest; then the id | judging importance. P1 unblocks work, P2 is MWE work, P3 blocks nothing |

- The count covers `queued`, `paused` and `blocked` rows (**judgment**, F2-J14).
  F2-Q6 A says "queued rows", but a redesign decision holds a `blocked` row and
  would otherwise count as zero.
- **What a decision holds is shown with it**, in both views (**judgment**, F2-J14): each
  goal, ingest item and release row through which it holds the milestone. Such a decision
  can have no waiting row at all, because its row was dropped or it holds only an ingest
  item, and still hold the milestone and every milestone after it. So it sorts before the
  count.
- **One at a time** (confirmed). `core decision next [--sort blocking|priority]`
  prints the top decision in full, and the page shows one decision per screen.
  There is no command that answers several.
- Each decision shows whose it is ([§1.2](#12-entry)): `user`, `driver` or `unrated`. The
  driver takes the `user` ones to the user. No push service exists yet, so the user hears
  of them only from the driver. **Nothing tells the driver either.** `core status` has a line with the number of
  questions that somebody can answer now, when there is one.
- **`--for driver|user`** limits either view (**judgment**, F2-J18 and F2-J19). Without it,
  a decision that waits for the user could stay at the top of `core decision next` and
  hide the ones that the driver can answer. `--for driver` leaves out the unrated ones,
  because the driver cannot answer them yet. `--for user` also holds the user's decisions
  that are `held`, each with its trigger, so that a deferral hides nothing. It shows when
  the subject of a decision has ended or was copied, by whom and why.
- The chosen sort is a request parameter, not stored state.

**Built**: `core decision list` and `core decision next`, with `--for` and `--sort`,
`core decision list --all`, and `core decision show D-n`. They record nothing, and both tokens can read them. Not built are the
sort by the current milestone, which needs milestones, and the flagged defaults, which need the
decay guard ([§7](#7-replacing-a-ruling)). While no question waits, `list` and `next` print one sentence that says so.

- `list` prints the start of each question, how many tasks it holds up, its priority, when it was
  asked and whose it is. It ends with the ids of the decisions that are not closed and not in the
  list, each with what it waits for (F2-J110). `list --all` prints every one of them (F2-J117).
- `next` prints the question, whose the decision is and why, the tasks that wait for it, what the run
  that asked says about it, the options, the recommendation with its reason, the judge's verdict if
  there is one, what happens if nobody answers, and one command for each option (F2-J111).
- When a ruling exists, both pages say before the command that only its option can be chosen now
  (F2-J118).
- `show` prints the same, and the question as the run asked it if the draft words it differently, the
  undo plan, `detail_md`, what happened and when, and each older draft. `show D-n --draft 2` prints
  that draft with nothing left out, also the text, files, tags and deps of each task.
- A line that a run or a person wrote starts with `  | ` (F2-J112).

## 10. Event catalogue

Inputs and decision events as in
[flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue) (names **judgment**,
F2-J1). `job.created`, `task.created` and `task.state_changed` are the existing
events, appended in the same transaction.

| event | type | producer | fields |
|---|---|---|---|
| `decision.raised` | decision | core | `decision_id`, `source`, `subject?`, `repo`, `question`, `context`, `options_seen[]`, `raised_by {job_id, attempt}?`, `held_until?` |
| `decision.redraft_requested` | input | driver / user | `decision_id`, `by`: `user` or `driver` |
| `decision.posted` | decision | core | `decision_id`, `draft_no`, `job_id`, `entry` |
| `decision.defaulted` | decision | core | `decision_id`, `draft_no`, `option_id`, `judgment_id?` (the pass that agreed) |
| `decision.answered` | input | driver / user | `decision_id`, `draft_no`, `option_id`, `note?`, `by`: `user` or `driver` |
| `decision.carried` (v2) | decision | core | `decision_id`, `ruling_no`, `option_id`, `carried_by`, `revert_tasks[]`, `copies[]` of `{task_id, copy_of, state}`. Not built: `ended[]` of `{decision_id, ruling_no}`, the defaults that ended with the replaced ruling ([§7.1](#71-what-happens-to-each-row)) |
| `decision.steered` | input | driver / user | `decision_id`, `proposal`, `by`: `user` or `driver` |
| `decision.deferred` | input | driver / user | `decision_id`, `until`, `by`: `user` or `driver` |
| `decision.held` | decision | core | `decision_id`, `until`, `cause`: `posted`, `steered`, `deferred` or `trigger-moved` |
| `decision.released` | decision | core | `decision_id`, `trigger`, `outcome`: `done`, `dropped`, `ruling-replaced` or `cycle`. Only `done` orders a new draft ([§2](#2-states-and-transitions)) |
| `decision.marked_fundamental` | input | driver / user | `decision_id`, `reason`, `by`: `user` or `driver` |
| `decision.marked_irreversible` | input | driver / user | `decision_id`, `reason`, `by`: `user` or `driver` |
| `decision.withdrawn` | input | driver / user | `decision_id`, `reason`, `by`: `user` or `driver` |
| `decision.closed` | decision | core | `decision_id`, `reason`: `superseded`, `original-dropped`, `original-done` (F2-J154), `ruling-replaced`, `goal-withdrawn`, `item-returned` or `item-reread`, `by?`. For a ruling that ended also `revert_tasks[]`, `dropped_tasks[]`, `copies[]` and `ended[]` |
| `judgment.recorded` (v2) | decision | core | the record of [§1.4](#14-judgment-record), in the transaction of its `result.applied` |
| `judgment.flagged` | input | driver / user | `judgment_id`, `reason`, `by`: `user` or `driver` |
| `alert.raised` / `alert.cleared` | decision | core | new kinds. `decision-draft-failed`: cleared by the next `decision.posted`, by a close, or by the order of a new draft (F2-J42). Cleared and raised in one step when a hold changes what it says (F2-J148). `decision-judge-failed`: the newest draft has the verdict `failed`. Cleared by a close or by the order of a new draft (F2-J96). `decision-default-too-large`: a default was taken back. Cleared when it would apply no more (F2-J94). `irreversible-in-force`: a row is running that ran with a suspended default of an irreversible decision. One alert for each row, cleared when the row runs no more, or by the answer (F2-J82). `question-cap`: the work of a task has asked all its questions. It names the first task and the ids, and is cleared when no row of that work is left to run (F2-J132). `pr-still-open`: a PR of an ended row of a replaced option is open again. It names the undo that waits for it, or says that none does. Cleared when it is closed or merged (F2-J177). `follow-ups-dropped`, `pr-closed` (F2-J166), `option-not-undone` (F2-J172, F2-J178) and `decision-rows-dropped`: one occurrence each, stay until acknowledged (J109) |

`decision.carried` is v2 since 2026-12-26. A v1 event replaced nothing, so it reads as one with no `revert_tasks[]` and no
`copies[]`. The event has no `dropped_tasks[]`: each drop is a `task.state_changed` with the reason `ruling-replaced` and the decision.
`decision.closed` has no `revert_tasks[]`, `copies[]` and `ended[]` until a default can end without a new option ([§7](#7-replacing-a-ruling)).
The state keeps each ruling that another one replaced (F2-J160). A ruling that ends with no other in its place still leaves the state.

**Built so far**: the sources `result` and `redesign`, a task as the subject, the reasons
`superseded`, `original-dropped`, `original-done` and `ruling-replaced` of a close, and `tasks` and `work-only`
in `carried_by`. Goals, ingest items and a `doc` come with the change that uses them, and need no
new version of an event.

`core decision answer` and `core decision withdraw` are built, with the refusals 4, 5 and 10 of
[§11](#11-refusals). An answer makes the tasks of the chosen option in the same transaction
([§6](#6-carrying-a-ruling-out)). `core decision mark-fundamental`, `mark-irreversible` and `redraft`
are built too, with the alert `irreversible-in-force`, and so are `core decision steer` and `core decision defer`, with the
refusals 7, 8 and 9. `core judgment flag` is built, and works on every judgment.

When a decision closes, its drafter ([§4](#4-drafting)) and its judge ([§5](#the-judging-pass)) are
cancelled if they still run.

**Limits** (**judgment**, F2-J28). An entry has at most DECISION_ENTRY_MAX (128,000) bytes as
JSON. Each other text or list of a decision, and the reason of a flag and of each judgment
that is no `review`, has at most DECISION_TEXT_MAX (8,000). A longer one is refused where it
comes in, and never cut. The log is read without a check.

**An event that does not fit the decision changes nothing** (**judgment**, F2-J30): a second
answer, a mark on a closed decision, a default while the decision is not the driver's, a draft
that nobody ordered, an option that the named draft does not have, or an id that no decision
has. Two events change a closed decision: `decision.carried` of its answer, and the close of a
duplicate, which hands its fields over also to an answered decision and leaves the answer in
force.

New values of existing types:

- job kinds `decision-drafter` and `judge`, with the modes of
  [§1.4](#14-judgment-record);
- task sources `decision {decision_id, option_id}`, `revert {decision_id, ruling_no}`
  and `steer {decision_id}`. A copy keeps the source of its original;
- drop reason `ruling-replaced {decision_id}`, the one drop that the core makes for
  a decision;
- task fields `rulings[]` and `ran_with[]` ([§6](#6-carrying-a-ruling-out)), `copy_of`
  ([§7.1](#71-what-happens-to-each-row)) and `kind`, `worker` or `research`. The fold sets
  `ran_with[]` from the launch, so it needs no event. `task.created` v3 has `rulings[]` and
  flow 1's `fix_of`. A stored v2 reads with no ruling and no `fix_of`.

The drafter's and the judge's ways of making a decision fundamental or irreversible
need no event of their own. The fold reads them from `decision.posted` and `judgment.recorded`, and
suspends the default in the same step. From `decision.closed` with the reason `superseded`
it copies both fields to the decision in `by`, and a `defaulted` decision that gets one
is `open`. That the subject of a decision ended is computed from the state of the row,
goal or item. A default that ends while its decision stays open is read from `ended[]`.
That a redesign decision is about a copy is read from `copies[]`.

**Crashes and repeats.** Each input and what it causes commit together, so a
`kill -9` leaves either all of a ruling or none of it. A repeated command returns
its first event (J85). A second answer to an `answered` decision is refused.

## 11. Refusals

1. **Defaulting an irreversible, a `fundamental` or a `held` decision** has no code
   path (confirmed).
2. **Defaulting a `moderate` decision without an `agree` for its current draft** is
   refused (confirmed). A second judging pass on one draft has no code path
   (F2-J6).
3. **An entry without an undo plan whose recommended option has no class, or an option
   without effort and reversibility**, is refused (confirmed, J15, §1.8; the class F2-J71).
4. **An answer by the driver to a `fundamental` or irreversible decision, or one that
   picks an option that any draft graded `fundamental`**, is refused, whether the drafter,
   the judge or the driver found it so (the rule confirmed 2026-12-22, for `fundamental` as
   F2-J18 reads it; the token check F2-J4; the three ways F2-J15 and F2-J18). So is the
   driver's answer to an unrated decision (F2-J19).
5. **An answer to a draft that is no longer the newest**, or to an `answered`
   decision, is refused (F2-J9). A changed mind is new input for the ingest flow.
6. **A ruling without `carried_by`, or a carried row created as `running`**, is
   refused (confirmed, J13; verified, trap `decision-rows`).
7. **A hold without a trigger, with more than one, or on a finished task**, is
   refused (confirmed, J17, F2-Q7 A). To hold a group, hold each decision on the
   same task. A question can name a task that has ended: the hold then ends in the pass that begins it (F2-J144).
8. **A hold on a task that waits for this decision**, through `needs`, `deps`, another
   hold or its milestone ([§2](#2-states-and-transitions)), is refused. Neither could ever finish. A hold that becomes one
   later is opened on that pass (F2-J9; extends J73).
9. **A steer on a `held` decision** is refused and names the trigger it waits for.
10. **Withdrawing a decision that an unfinished row needs, or that has a ruling**, is
    refused (F2-J10). **A withdrawal by the driver of a decision that is the user's or
    unrated** is refused too (F2-J19).
11. **`duplicate_of` for a redesign decision, or naming the decision itself, an unknown one or
    a closed one without a ruling**, is refused. A redesign must create its own follow-ups (F2-J10). It is also
    refused in any draft but the first, and from a user's decision to one that was answered
    with the driver's token (F2-J19).
12. **Lowering the grade `fundamental` of an option, by a new draft too, or clearing the
    `fundamental` or `irreversible` field**, has no command and no code path. The user
    answers instead.
13. **A rule that reads the question, the note or the detail doc** has no code path
    (confirmed, Q2).
14. **Launching a row of a replaced ruling** has no code path. The core drops it
    (F2-J16, F2-J17), and `core task unstick` refuses it (F2-J164).
15. **Launching a row on a default of a `fundamental` or irreversible decision** has no
    code path. The default is suspended (F2-J15, F2-J18).
16. **Replacing a ruling without a copy of each *ran* row** that
    [§7.1](#71-what-happens-to-each-row) marks has no code path (F2-J17).
17. **Closing a decision that is the user's or unrated because its subject ended** has no
    code path (F2-J19).
18. **A decision that is `defaulted` while its `fundamental` or `irreversible` field is
    set** has no code path. It is `open` (F2-J19).
19. **Dropping the option rows of another decision for a replaced ruling, without ending
    that decision's default or naming it in `decision-rows-dropped`**, has no code path
    (F2-J20).
20. **Dropping the rows of an answer for a ruling that was replaced before the answer** has
    no code path (F2-J20).
21. **Opening a `held` decision whose trigger handed its work to one row that does not
    wait for the decision** has no code path. The hold moves. "One row" is the row that
    `finished_by` or a duplicate names, or the only successor under a replaced ruling
    ([§2](#2-states-and-transitions); F2-J9, F2-J21).
22. **A `queued` copy of a `paused` row** has no code path (F2-J17).
23. **A `queued` copy of the row that an open redesign decision is about** has no code
    path. The copy is `blocked`, and the decision is about it (F2-J21). A copy is `blocked`
    for no other reason.
24. **A row made for a goal by a path that is not in the table of
    [flow 11 §6.3](flow-11-generators-goals.md#63-every-way-a-row-of-a-goal-is-made)**
    has no code path (F11-J31).
25. **A carried row without the `covers` of [§6](#6-carrying-a-ruling-out)** has no code
    path (F2-J11): of a task that covers something, on a row of the same goal, or of a
    goal redesign.
26. **A result that asks more questions than its work has left, or that names a decision which nothing can
    wait for**, is refused with the kinds `question-cap` and `unusable-decision` of
    [flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload) (F2-J131, F2-J132).

### The proof

`decision_faults.rs` of `fc-core` runs four flows from end to end, with a real core, a real daemon, a
scripted runtime and a GitHub in a file:

| flow | from | to |
|---|---|---|
| a question | a run asks, a drafter and a judge look at it, the driver answers | the task that waited runs with the answer and merges |
| a steer | the user proposes something else, a research run looks into it | the new draft |
| a redesign | three repairs leave a pull request red, an investigator says `needs-redesign`, the user answers | the old pull request is closed and its branch is still there, both new rows merge, and only then the task that waited for the old one runs |
| a repair | a review blocks a pull request | a repair, a second review, and the merge |

Each flow runs without a fault, with a core that dies at each point of a list, and with a daemon and a core that die at a
run while a hard STOP holds what comes next until the user clears it. A path that is the same in two flows has its deaths in
one of them, so not every run has one:

- The daemon dies at each run of the question and of the repair, at the research and the second draft of the steer, and at the
  investigator, the draft and the first new row of the redesign. In the question it also dies twice while it places a worker,
  and twice while it places a drafter.
- The core dies at the points of its `kill.rs`: before and after the commit of a launch, a result and an ack, and before and
  after each effect on GitHub. No flow uses `turn-after-commit`, `kill-before-send` and the two `queue-status` points.

Whatever died, the rows, the decisions, the jobs and what GitHub has are the same, and so is the count of each event outside
`OF_A_FAULT`. That list names the 16 families which a death, a new attempt or a poll adds to. No attempt has two processes,
none runs beside an earlier one of its job, and the replay matches.

`refusals_walk.rs` of `fc-domain` lets the user and the driver answer, withdraw, mark, redraft, steer and defer decisions, and
drop and unstick tasks, in any order, while the user sets and clears a hard STOP. After each step it holds refusals 1, 2, 4 and
18 and the STOP, with `DEFAULTS_APPLY` on and off. It has no redesign, and no `judgment flag`, `task remove-dep` or
`task set-priority`. The second model that says what may happen is `common/gate_model.rs`, which `gate.rs` uses too.

## 12. UI view

The MWE ships a minimal decision page (step 2, G37). The CLI shows the same data.
Everything is rendered from state (confirmed); the layout is **judgment** (F2-J14). The
user can open the same page to answer the decisions that wait for them.

| where | the driver sees | it can do |
|---|---|---|
| Blocked on you | one decision at a time: question, options with effort and reversibility, recommendation and why, undo plan, detail doc, the judge's verdict and reason, the rows and the goals that wait, whose decision it is, whether its subject ended or was copied, and the view switch | every action of §8 |
| In progress | `raised` decisions with their drafter job; `open` ones being judged or redrafted; `held` ones with their trigger | either mark; answer or withdraw once rated |
| Defaulted | the ruling, its rows, the built-on count against `decay_flag_n`, the undo plan, and the follow-ups and the other decisions' rows that a replacement dropped | keep, override, steer, either mark |
| Judgments | newest first, with filters on kind, verdict and flagged. `core judgment show V-<n>` prints one, with its findings | flag |
| Task row | each decision it needs, and that decision's state | open the decision |

**Built: the door of the page, its login, its reads and its commands, and no page yet.** With `[page]` in `core.toml` the core listens on a second port
(`crates/fc-core/src/page.rs`):

```toml
[page]
dir = "web/build"
```

- **It is off by default.** Without `[page]` the core opens no second port.
- **Its address is another one at each start** (**judgment**, F2-J186): `http://p<32 hex digits>.localhost:<port>`, with a random name. `core page`
  prints it. The system picks the port, or `port = 7444` in `[page]` fixes it, for an SSH tunnel for example, but not in WSL (below). The core listens at that port on
  `127.0.0.1` and on `[::1]`. No other machine reaches those, and the page speaks plain HTTP.
- It serves the files in `dir`, which it reads once, at its start. So a new build shows after a restart of the core. A page
  that cannot be served does not stop the factory: the core says why on stderr and works on (**judgment**, F2-J180).
- The folder has only what a build puts there: files of five types with plain names, and 32 MiB in all. A link, a pipe or a hidden
  file, such as `.env.json`, leaves the core without a page. The core looks at each file after it opened it, so a swap in between changes
  nothing.
- `GET /api/me` says whose session the request has. Nothing under `/api` but the login answers without a session, not even
  that an address is not there.
- **Any page that is open in the same browser can send requests to it**, and an answer steers the factory. So the core
  refuses each of these (**judgment**, F2-J181):

| a request | gets | because |
|---|---|---|
| whose `Host` is not the name of the page with its port, is missing or is there twice, or whose first line names another server | 421 | the name of somebody else can point to this machine (DNS rebinding). `127.0.0.1` and `localhost` are refused too: another program can have had them before (F2-J186) |
| to `/api` with an `Origin` that is not the page's own, or with none when it is no read | 403 | another page sent it (CSRF) |
| to `/api` with a `Sec-Fetch-Site` other than `same-origin` | 403 | the same, in the words of the browser |

- No answer has a CORS header, so no other page can read one.
- Every answer has a policy (`Content-Security-Policy`). The page loads and connects to its own address alone, stands in no frame, and runs
  only its own script files and the scripts in `index.html`. The core computes the hashes of those itself. So a text of a
  worker that got into the page as HTML could run no script and load nothing from elsewhere (tried with Chromium 159; **judgment**, F2-J185).
  It could still take the tab to another address, with `<meta http-equiv=refresh>`, because no policy forbids that. The other
  server then learns that the page was open and at most its address, which holds no secret (tried with Chromium 159).
- The core serves HTTP/1.1, 64 connections at once. More connections wait, so the page cannot take the open files that the other door needs.
  The core ends a connection that sends no request for 10 seconds, one whose answer nobody reads for 10 seconds, and one on which it refused a
  request by the table above or for its token. An answer that goes on, but has nothing to send for a while, may stay open.
- **A program on this machine can still make the page slow.** With 600 idle connections that came back each time, an answer took 40 to 54 seconds. The
  other door answered in 0.07 seconds, so the factory works on.
- There is no cookie. A browser sends a cookie to every port of a name, so another program that serves a page on this machine could get it.

**The login** (`page/sessions.rs`, **judgment**, F2-J184). The browser never gets the token of the user, because that can also set a
STOP and revoke a host.

1. `core page` prints `http://p<name>.localhost:<port>/login#code=<code>`. The link stands for the person whose token the command used. What
   stands after the `#` is sent to no server and is in no log.
2. The page sends the code to `POST /api/session`, once, and gets a session. The link works for 2 minutes, and the session for 12
   hours. The page sends the session in a header.
3. The page then changes its address to `/`, so the code is not in it any more. The history of the browser keeps the used code. Other tabs keep the session of an earlier login, which works no
   more. Nothing that another page of the browser opens or loads signs the person out.
4. The core keeps the hash of both, in memory only. A restart of the core ends every session. A login is no event. The core's own log (stderr) has a line for
   each, with the person and without the code.

`/api` takes no token of an operator. A person has one link and one session: a new link ends the last ones.

**Another program can read the link before the person opens it:**

| where | which program | when |
|---|---|---|
| in the scrollback of the terminal | one of the same OS user | as soon as `core page` has printed it |
| in the arguments of a Linux program that gets the link, such as `xdg-open` and the browser that it starts (`/proc/<pid>/cmdline`) | **one of any OS user of the machine**. In a trial it opened the link first 3 times of 3 | as soon as that program starts. A click in a terminal on Linux can start one too. A click in a terminal on Windows starts none on Linux |

**So paste the link into the address bar of the browser, and do not pass it to a command.** `core page` says the same.

If the program opens the link first, it has the session, and the core takes its answers for those of the person. This is what the person sees:

| what the person does | what happens |
|---|---|
| opens the link after the program did | the link does not sign in. The core ends the session of the program at once. The page says that the link was used before and that another program could act in the name of the person. It says so at each later use too, so the program cannot use the warning up. The next `core page` says when the link was used, both times |
| makes a new link | the core ends the session of the program. `core page` says when the session began that it ended, so the person can see that it was not their own |
| neither | only the line in the core's log shows it. The session ends after 12 hours |

A program that opens the link after the person gets no session. The person is signed out, and the page says so at the next click.

- An answer that the program gave in between stays: it is final, and `core decision show` prints when it was given.
- A person who opens the same link twice is signed out too, and needs a new link. The core cannot tell the two cases apart. The history of the browser
  offers the used link again, and to open it there is such a second use: the person is signed out, with a false alarm.
- After a restart of the core, `core page` says nothing of the last link. The core's log still has the line of each login.
- **The link gives a program of the same OS user nothing new.** That one can read `user.token` itself, and act as the user without any of these signs.
- **For a program of another OS user the arguments are a way that it does not have otherwise.** An OS user of their own for the runs of the factory keeps
  `user.token` from them, and does not close this way.

**Why the name is another one at each start** (**judgment**, F2-J186). A browser keeps a service worker for an address, and the worker then answers
in the place of whoever listens there. A program that had the address of the page while the core was down, also one of another OS user, could
leave one. The worker would answer the first visit, take the code of the link and show a page that looks right, and none of
the signs above would show it. Another port at each start is not enough: one page of a hostile program planted workers on 300 of 300 ports in 5 seconds.
Nobody can plant one for a name that does not exist yet. Tried with the core and Chromium 159 on Linux: workers waited on the port of the page at `127.0.0.1`, `[::1]`,
`localhost` and another name under it, and the link of `core page` showed the page of the core, with no worker.

- **The name is no secret, and nothing depends on it as one.** It has to be new. Once the core listens, no other program on the same system gets the port at either
  address, so whoever learns the name cannot answer for it there. After the core has ended, the name is not used again. The session alone says who a person is. The
  log of the core has the port and not the name, because only the person needs it.
- **A browser on Windows with the core in WSL does not have that protection.** Windows has ports of its own. If a program on Windows has the port first, the browser
  reaches that program and not the core. It can show a page that looks right, and it gets the code of the link (tried with a fixed `port`).
  - Do not set `port` in WSL. Nobody knows a port that the system picks before the core starts. That makes it harder and does not exclude it, because one program can hold many ports.
  - A browser inside WSL reaches the core itself, so it is the way around. What the page does about this on Windows is open.
- **The core needs both addresses.** Chromium takes each name under `localhost` for this machine without asking DNS, and tries `[::1]` before `127.0.0.1`. If
  another program has the port at one of them, or the machine has no IPv6, there is no page, and the core says why and works on.
- **What it costs:** a bookmark and an open tab do not outlive a restart of the core, and neither does the session. After a restart, `core page` gives a new link.
  The core also restarts after the machine slept for more than 2 minutes (F8-J3), so a session seldom lasts its 12 hours on a PC that sleeps.
- **A tab that is still open after the core has ended** can get its answers from another program that takes the port. Such a program gets a session that is
  dead, and what a person answers there reaches no core.
- **What is not known:** Firefox and Safari. A browser that asks DNS for a name under `localhost` does not find the page, or finds what the
  DNS server says. A browser on Windows with the core in WSL needs the forwarding of WSL. In the network mode `nat`, `curl.exe` reaches the page at both addresses by its name.
  No browser on Windows has tried it.

The reads (`page/reads.rs`):

| address | what it gets |
|---|---|
| `/api/decisions` | the questions of a view, in its order, how many there are, and which decisions the view leaves out. `for` and `sort` are the flags of `core decision list` |
| `/api/decisions/D-<n>` | one decision, in the parts of a screen |
| `/api/changes` | a stream of server-sent events: the number of the last event of the log, now and after each change, at most one a second, until the session ends. A session can have 4 open, and one more gets 429 |

- **The parts of a decision** (`decision_view/card.rs`, **judgment**, F2-J183) are the question, what it is about, each option, the
  recommendation with the verdict of the judge, the undo plan, the detail, what happens if nobody answers, what a person
  has to know before they answer, and the history. Each part is a list of lines, and they are the lines that `core decision show`
  prints. `quoted` marks a line that a run or a person wrote.
- **Three things differ from the terminal.** The page does not get the commands that answer, nor the words that lead to them, because it has a button for
  each. No text and no list of tasks is cut, because a screen can fold it. The older drafts are missing: the history names them, and `core decision show` prints them.
- A list has the lines of `core decision list`, and cuts a long question as that does. So a view with no question says that nobody has to answer one. It names
  at most ten of the decisions that it leaves out, and of the defaults that apply, and gives the number of the rest (F2-J110, F2-J117).
- `can` names the commands that the core would take from this person now, and `can_choose` says it of an answer with this
  option. So the page has no rule of its own. It is a view: the core checks the command again.
- The core escapes what a person would not see, as the CLI does. A line can name a command of the CLI.
- Each stream keeps one of the 64 connections, and one of the 6 that a browser opens to one address. So a fifth page of a person works, and shows what
  is new when the person loads it again. A page that was closed can keep its place for a moment, so one that gets 429 tries again.
- The files in `web/test/fixtures/` are what the core answers in one of its tests. The tests of the page will read the same files.

The commands of §8 (`page/commands.rs`). Each one is a `POST` with a JSON object:

| address | fields besides `key` | reply besides `event_seq` and `duplicate` |
|---|---|---|
| `/api/decisions/D-<n>/answer` | `draft_no`, `option_id`, and `note` if there is one | `option`, `goes_on` |
| `/api/decisions/D-<n>/withdraw` | `reason` | `goes_on` |
| `/api/decisions/D-<n>/steer` | `proposal` | `task_id` |
| `/api/decisions/D-<n>/defer` | `until`, a task | |
| `/api/decisions/D-<n>/mark-fundamental`, `/mark-irreversible` | `reason` | |
| `/api/decisions/D-<n>/redraft` | | `draft_no`, `job_id` |
| `/api/judgments/V-<n>/flag` | `reason` | |

- **Both doors call the same function**, so a rule and its refusal are the same in the page and in the CLI. That also holds for
  `key`, the idempotency key: a command that was sent at both doors with one key is recorded once. A refusal and
  `goes_on` can name a command of the CLI.
- The person is the one of the session, and never a field of the command. A field that the core does not know refuses the
  command (**judgment**, F2-J182).
- A command that is not whole, or not there within 10 seconds, gets 400, no session 401, and one that the state of the core
  refuses 409. Each has the reason as `error`.

## 13. Judgments introduced by this flow

- **F2-J1**: `D-<n>` ids at raising, the `raised` state, the `ruling` field, "in
  force" as the one test for a need, and the event names.
- **F2-J2**: `questions[]` in the shared envelope, with local keys and a cap of 5;
  the source list; an ingest item as a subject.
- **F2-J3**: the drafter job: one per draft, no task link, `complex`, P1 or P2;
  the entry's schema, with no rows for an ingest item; stable option ids; detail
  docs in the core store; failure raises an alert and the driver orders a redraft.
- **F2-J4**: irreversible if any option is; five classes; only the user's token
  answers.
- **F2-J5**: the gate reads the recommended option's grade; an old default stays in
  force until it is replaced.
- **F2-J6**: the job kind `judge` and its modes; the judging pass: mode
  `decision-default`, tier `complex`, one verdict per draft, its own rating of the
  grade, which beats an `agree`. When a pass starts and what can end it is F2-J19.
- **F2-J7**: one judgment record for all flows, with one list of kinds; a flag
  changes no state.
- **F2-J8**: a mark suspends a default in force; keeping a default makes it
  `answered`.
- **F2-J9**: a release waits for the new draft before it can default; a hold follows
  its trigger to one row, through `finished_by`, a duplicate and the one successor
  under a new ruling, which narrows J20; a trigger that is `done` releases with a new
  draft only when it did its work, which narrows §1.7; no circular holds, tested on every
  pass and also through a milestone that the decision holds; `held` can be answered;
  answers name their draft.
- **F2-J10**: closing without an option: duplicates, withdrawals, dropped
  originals, withdrawn goals. The needs on it are removed. A decision with a ruling
  cannot be withdrawn. Which decisions may close this way is F2-J19.
- **F2-J11**: what a carried row gets, above all `needs` on its decision and the
  `covers` of its subject; the maintenance lane when its goal is no longer `open`.
- **F2-J12**: how a ruling is replaced: the tables of [§7](#7-replacing-a-ruling). Drop
  unstarted rows, let running ones finish, revert only if something ran, then build the
  new option. The `ended` edges of a revert row are gone since F2-J177. The
  successor of a row is its copy, else that of the row it was split off from, else the
  current option's rows for each replaced ruling that it names, and an edge with no
  successor is not met.
- **F2-J13**: the driver event class `decide`.
- **F2-J14**: `paused` and `blocked` rows count as waiting; a decision that holds the
  current milestone sorts first and names what it holds, which changes the order that the
  user confirmed in F2-Q6; the page layout.
- **F2-J15**: irreversible is a field of the decision, set by a class in any draft, by
  the judge's rating or by the driver's `mark-irreversible`, and never cleared. Each of
  the three suspends a default in force, with an alert while a row still runs on it.
- **F2-J16**: rulings are numbered, and a row names the rulings it exists for.
  Follow-ups inherit `needs` and `rulings[]`. A row of a replaced ruling never
  starts again. Follow-ups dropped for that reason are shown to the driver.
- **F2-J17**: `ran_with[]` records the rulings that a row was launched with, and a row
  that ran with a replaced ruling belongs to it. If the ruling did not create the row,
  the core makes one copy of it for the new option. The copy of a paused row is paused.
  A row that still runs with an earlier ruling carries on at the next replacement.
- **F2-J18**: every `fundamental` decision goes to the user, although the user named
  design decisions. `fundamental` is a field like `irreversible`: set by the grade of the
  recommended option, the judge's rating or the driver's mark, never cleared, and it
  suspends a default in force. The driver cannot choose an option graded `fundamental`.
  The user answers with the user's token, by the CLI or on the decision page. The filter
  `--for`. After the handover the driver keeps the decisions that are not the user's, and
  no answer to a decision resets the 7-day run.
- **F2-J19**: a decision is the user's, unrated or the driver's, and only the driver's own
  can default, or be answered or withdrawn by the driver. An unrated one waits for its
  draft and its judging pass, which also runs for a `held` decision and which the driver
  cannot end. The user's decision stays open when its subject ends. The grade
  `fundamental` stays with an option id. A duplicate hands its fields over. A `defaulted`
  decision that gets a field is `open`, whichever way set it. The table of
  [§8.1](#81-every-path-that-could-settle-a-decision) is the list of all paths.
- **F2-J20**: a decision about a row of a replaced ruling loses its subject. Its default
  ends and is undone first, an answer stays, and the alert `decision-rows-dropped` names
  both. The core does not create the option's rows again. A carried row inherits only
  the rulings of its subject that are current, so the rows of a later answer stay.

- **F2-J21**: what points at a row follows the row's work by one table: a `done` edge, a
  hold, the research row of an ingest item, and the subject of a redesign decision that
  stays open. A hold follows to one row: the row that `finished_by` or a duplicate names,
  or the only successor under a replaced ruling. A copy stands where its
  original stood, so the copy of the row that such a redesign is about is `blocked` and
  is the decision's subject, and the answer closes it `done` with `finished_by`. If the
  decision closes with no option, the copy is `queued`.

The next five are of 2026-12-23, for the `review` job, and came after the signoff.

- **F2-J22** (hard to reverse: it is stored, and six more kinds follow the shape): the
  findings of a review are the `evidence[]` of its record. Rejected: a field `findings[]`
  beside it, which one kind would fill while its `evidence` stays empty. Rejected: reading them
  from the stored result, because every reader would parse a payload again.
- **F2-J23** (hard to reverse: results and prompts name the ids): a finding is
  `V-<n>.<k>`. Rejected: an id that the reviewer writes, because two reviews could use one.
- **F2-J24**: a review that reaches its cap leaves no record. Rejected: the verdict `failed`,
  because one head gets one verdict (F6-J25).
- **F2-J25**: the first verdict on a head stands, and a second review of it leaves no record.
  This is [refusal 16 of flow 6](flow-06-landing.md#12-refusals), held where the verdict is
  written. The core creates no second review of a judged head (flow 6 §3.1), so this guards the
  record and not a case that the rules reach.
  Rejected: to record both, because each rule that reads a verdict would have to choose, and a
  later `pass` could overrule a `block`.
- **F2-J26** (hard to reverse: it is stored): the `subject` of the record has the shape of the
  subject in `job.created`, so it repeats `kind: review`. Rejected: a second type without that
  field, because the two would have to be kept equal by hand.

The next seven are of 2026-12-24, for the shapes of decisions, and came after the signoff.

- **F2-J27** (hard to reverse: it is stored): `decision.raised` names the `repo` of the raising
  row, or of the goal, and each input of a person names `by`: the order of a redraft, the answer,
  both marks, the withdrawal and the flag. Rejected: to take the repo from the subject, because a
  question can have none. Rejected: to read who answered from the actor of the event, because the
  fold reads no envelope, and [refusal 11](#11-refusals) depends on it. Rejected: `by: driver` for
  every mark, because the user can mark too.
- **F2-J28**: what a run or a person writes is measured once, when the result or the command
  comes in, and refused when it is too long. Rejected: to measure it again when the log is read.
  A new field with a default makes an old entry longer, and a log with one at the limit could
  then not be read. Rejected: to cut it, as the core does with a text of GitHub. A cut question
  or a cut task text would have another meaning, and here somebody can write it shorter.
  Rejected: a limit for each field and each list. One limit on the whole entry also covers its
  paths, tags and ids.
- **F2-J29** (hard to reverse: job subjects and answers name the number): `draft_no` counts the
  orders. Raising the question orders draft 1, and each redraft and each release with `done`
  orders the next. A draft that never came leaves a gap. The highest number is current,
  whichever came last. Rejected: to number the drafts as they are posted. Two drafter jobs can
  run at once, and then a job would not know its own number. That happens when a redraft is
  ordered while the older drafter still writes. The core then cancels the older drafter
  (F2-J83). A draft of it that was already on its way still counts for the
  two fields.
- **F2-J30**: a decision that closed with no option has no ruling, its state says how it closed,
  and the fold of that event moves or removes the `needs` on it. A row that is created later asks
  `State::needed_decision` which decision replaced it. The fold itself guards only against a
  default of a decision that is not the driver's. Refusals 4, 10 and 17 of [§11](#11-refusals)
  are up to the check of the command and to the rules that close a decision. If neither field is
  set it is the driver's, also when its first draft never came. Rejected: an event for each row
  whose needs change, because the close already says it. Rejected: a `carried_by` of `withdrawn`
  on a ruling that does not exist.
- **F2-J31**: a default or an answer that picks the option of the ruling keeps its number, its
  draft and what carries it. Only its source changes, and it is no longer suspended. Rejected: to
  move the ruling to the newest draft. Its rows came from the old one, and the undo plan of that
  draft names them.
- **F2-J32** (hard to reverse: it is stored): the subjects of the three new kinds of record. That
  of a draft is the subject of its job (F2-J26). An investigator of a red pull request
  links a task and has no subject, so the record names what it looked into. Rejected: the task alone, because a task can
  reach its cap twice, and a pull request has many heads.
- **F2-J33**: the first flag of a judgment stays, as the first mark of a decision does, and the
  record itself is never changed. Rejected: a field in `judgment.recorded`, which would be empty
  in every event.
- **F2-J40** (2026-12-24): a draft number gets one job, whatever became of that job, and only the draft that
  the decision waits for gets one (§4). After a failure somebody orders the next draft, which has a number of
  its own. The priority is computed on each pass. The one in `job.created` is what held then, for the
  record. Rejected: a new job when the last one failed, because the cap would then end nothing.
  Rejected: the stored priority alone. A row that needs the decision later would wait behind P2 work
  for its drafter.
- **F2-J41** (2026-12-24, ended by F2-J70): until the core can read a draft, a result with a good envelope ends the job and changes
  no decision (§4). Rejected: to refuse each result, because that pays for three runs and raises an
  alert about a drafter that did its work. Rejected: to read the draft here without its checks,
  because an entry that no rule has checked could then be stored.
- **F2-J42** (2026-12-24, narrows §10): the alert `decision-draft-failed` is about the decision, and ends
  when the decision no longer waits for that draft: a draft came, the decision closed, or a new
  draft was ordered. It replaces `subject-job-failed`, so one failure is told once. Rejected: to keep it until
  the next draft is posted. The person who ordered that draft has done what the alert asks, and its drafter raises
  the alert again when it fails too.
- **F2-J43** (2026-12-24): the prompt of a drafter holds the core's own words, ids, numbers and the name of the repo.
  The branch is not in it, because a name such as `@path` makes the runtime read a file (F5-J33). What a run or a person wrote is in files, quoted (§4). A text there cannot pass for an order, as in
  a review (F5-J66). The prompt also tells the run when `duplicate_of` is possible: in the first
  draft, not for a redesign, and only when there is another decision. Rejected: the question in the
  prompt, because the run that raised it chose its words.
- **F2-J44** (2026-12-24, clarifies the list of [§1.8](../05-glossary.md#18-reversibility); the user has been told of
  it and has not confirmed it): an option is `paid` when it spends money or uses something that costs money
  ([§1.2](#12-entry)). The runs and builds that carry the option out do not count. A dearer model, a larger
  machine, a higher limit on spending or a new paid service for the factory does count. Every option that
  needs work takes runs, so each decision would else be the user's. Rejected: to leave out all that the factory
  uses itself. An option such as "run every worker on a dearer model" would then have no class, and could
  apply with nobody asked. Rejected: to leave it to the drafter, because two runs would class the same
  option differently.

The next four are of 2026-12-24, for `core decision answer` and `core decision withdraw`, and came
after the signoff.

- **F2-J50**: until [§7](#7-replacing-a-ruling) is built, an answer with another option than the
  ruling is refused, for the user too. Rejected: to record it and leave the old tasks as they are,
  because the board would then hold the work of two options.
- **F2-J51**: each command in a refusal works on the state as it is, with the token that the
  refusal names. A test runs each `core decision` and `core task drop` that a refusal names. The id
  of an option comes from a run, and the user pastes the command with the user's own token. So an id
  that a shell could read as more than one word is written as `<option>`. The check of a draft
  refuses such an id by the same test (F2-J72). Rejected: to quote the id
  for the shell, because shells differ. Rejected: to send the driver to
  `core decision mark-fundamental` for an option that is graded `fundamental`, because the user can
  answer without the mark. The texts are not recorded, so they can change.
- **F2-J52**: who gives a command comes from its token, and the request has no field for it. The
  user and the driver need tokens of their own: the core does not start when both have the same
  one, because it would take the driver for the user. The user then gets a new token and the driver
  keeps the old one. With a new one for the driver, the old one would be the user's alone, and the
  driver still knows it. The check is `State::admit`. The writer asks
  it when the command comes in, and `Store::command` asks it again after the tick, on the state that
  the command is folded on. This holds for every command of a person. A command that the second
  check refuses records nothing, not even its tick, and the next tick decides the same again. A
  task that a person adds gets its id after the tick, which can create a task itself.
  Rejected: one check before the tick, because a default that the tick applies would then be
  replaced. Rejected: a check in the fold, which would ignore an answer that the core has confirmed.
- **F2-J53**: a decision is needed by a row that names it, and by one that names a duplicate that it
  replaced (F2-J30). Both stop a withdrawal. Rejected: to look only for the id itself in `needs`,
  because a row that is created after the duplicate closed would then wait for ever.

The next nine are of 2026-12-25, for the marks, `core decision redraft` and `core judgment flag`, and
came after the signoff.

- **F2-J80**: the user and the driver can both give a mark, order a draft and flag a judgment. Each
  of them can only take a decision from the driver to the user, or change nothing about whose it is.
  Rejected: to take a mark from the user alone, because the driver is the one who finds a decision
  that was graded too low. Rejected: to refuse the driver a redraft of the user's decision, because
  §8.1 allows it, and neither field ends by it.
- **F2-J81**: a second mark of the same kind is refused, whoever or whatever gave the first. The
  other mark can still be given. Rejected: to record it and change nothing. The person would read
  that the mark was taken, with a reason that no page shows. `core task set-priority` refuses the
  priority that a row has in the same way.
- **F2-J82** (narrows §10): the alert `irreversible-in-force` is one for each running row. An alert
  is known by its text, so one that names three rows would end and come back when the first of them
  ends. It names no command that stops the run, because none is built. To keep the work from
  landing it names the landing STOP, which the user sets. Rejected: `core task drop`, because it is
  refused for a running row.
- **F2-J83** (corrects F6-J30 for this case): a drafter is cancelled with the kill reason `superseded`,
  as §5 says for the judge. The core already used that reason for a stray, which is a run that it does
  not track, and left no kill order. An order with this reason now counts for the live run, if there
  is one. The host link tells the two apart by the list of strays, because the ack of a
  daemon settles the `Kill` of a stray, and only the end of the run settles that of a live one. The
  reviews keep `cancelled`. Rejected: `cancelled` here too, because a dropped task has that reason,
  and the log would not say that a newer draft was ordered.
- **F2-J84**: a redraft while the drafter of the newest order still writes is taken. It orders the
  next number and cancels that drafter. Rejected: to refuse it until the draft is there, because the
  person may know that the question changed. With a default that applies it is refused, because the
  new draft would come under a ruling that is being carried out. A mark stops the default first.
- **F2-J85**: a judgment has one flag, and the first one stands. Rejected: to let a later one replace
  it, because the driver could then replace the reason that the user gave. Rejected: a list of flags,
  because no rule reads them and each would need a limit.
- **F2-J86** (narrows F2-J80): a draft that the driver ordered of the user's decision keeps every option
  of the draft before it, by id. The question is whose the decision is when the draft comes in, before
  that draft counts itself. So a mark or a rating that comes after the order still holds for it. The
  run may have started without knowing, and then costs one refusal. A rating that comes after the
  draft is too late: the option is gone from the newest draft. The user can order another draft, and
  `earlier-draft.txt` gives its drafter the lost option, which may come back under its id. A late
  draft that the driver ordered has to keep them too, or two orders in a row would drop one. The
  state keeps who ordered each draft. The list cannot outgrow an entry: all that is kept stood in one
  entry, and only the ids are fixed, and the texts of one option at most (F2-J88), so the
  texts can be shorter. A late draft can add an option graded `fundamental` on top. If no entry
  fits then, the drafter fails at its cap, and the user answers the newest draft or orders one.
  Rejected: to hold the user to it too, because then no list could ever become shorter. Rejected: to look at whose it was
  at the order, because a rating often comes later.
- **F2-J87** (narrows F2-J80 and F2-J84): the driver cannot order a draft while the drafter of the
  newest order can still bring one, if no draft is in yet or the user ordered that one. The drafter
  can bring it while it waits, runs or is to run again. Each order cancels the drafter before it, so
  the driver could else keep the first draft, or the one that the user asked for, away for ever.
  After it failed at its cap the driver may. The user may at any time. Rejected: a limit on the
  number of orders, because the last one would then decide. Once a draft is in, the driver
  can replace an order of its own at any time, because the user can answer the draft that is there.
- **F2-J88** (extends F2-J31 and F2-J78): a new draft repeats the option of the ruling, also a suspended
  one, with the title, summary and rows of the ruling's draft. An answer with that option
  keeps the ruling, so the core carries out the old rows. With a new text under the same id the user
  would read "delete the files" and get "keep the files". The grade, its reason and the days may
  change, and the draft may give the option an `irreversible_class`. The drafter can be the first to find
  that the default cannot be undone. The mark `irreversible` and the alert `irreversible-in-force`
  then follow. No draft can take a class away: an option that has one makes the decision the user's, so it
  never becomes a default. The page tells the drafter to put a danger into the class, the grade,
  `why` and `recommendation_why`, because the summary stays. The rows are only compared and not checked again, because a dep of one can have ended
  since, and then no draft could pass. The answer to `core decision answer` shows the title from the
  ruling's draft. Rejected: to move the ruling to the newest draft (F2-J31). Rejected: to hold
  the class too, because the drafter could then tell of the danger only in words. Rejected: to hold every
  kept option to its words, because an answer with another one takes the rows of the draft that it names.

The next eleven are of 2026-12-25, for `core decision list`, `next` and `show`, and came after the signoff.

- **F2-J110**: without `--for`, the list has every `open` decision with a draft. The decisions that are
  not closed and not in the list are named below it with what each waits for, and so are the defaults
  that apply. Rejected: to list the held ones without `--for` too, because the first question of `next`
  could then be one that has to wait. Rejected: to say nothing about the others, because a filter
  would hide a question, and an empty list would read as if nothing was asked.
- **F2-J111**: `next` leaves out the undo plan, `detail_md`, the history and the older drafts, and names
  the command that prints them. No answer needs them, and `detail_md` alone can fill many screens. The
  page has one command for each option, with the number of the newest draft. It is written for the
  person of the token: an option that only the user can choose is named as such to the driver.
  Rejected: one command with `<option>` in it, because the person would have to put it together.
- **F2-J112**: the reply is a list of lines, and each says whether the core or somebody else wrote it.
  The CLI puts `  | ` before each line of somebody else, and breaks it before column 80, so that a
  terminal does not carry the rest to its left edge. Titles of tasks and options are such lines too.
  Only an option's id stands in a line of the core, between quotes unless it is a plain word.
  Rejected: a reply with a field for each fact, because the CLI would then choose the words, and
  §9 and the refusals would each have their own. Rejected: quotes around a text within a
  sentence, because a long one wraps to the left edge.
- **F2-J113**: a text is cut after 8,000 bytes, and in the list after 300. The page says how many
  bytes it left out and which command prints them. `show --draft` cuts nothing. A page ends after 2 MiB, half of
  what a message can hold, with the oldest drafts last. The list has 50 questions, and names the
  command for the next 50. Rejected: a higher limit for messages, because a person cannot read that much either.
- **F2-J114** (fills in §9): the count has each waiting row once, also when it needs the decision
  through a duplicate, or depends on two rows that wait. A row that runs is named and not counted. A
  decision with a ruling in force counts zero, because no row waits for it. Rejected: to count only
  the direct dependents, because a chain of ten rows would weigh as much as one of two.
- **F2-J115**: the state of a decision has the time at which it was raised, and at which each order,
  draft, verdict, mark, default and close came. `show` prints them, and no rule reads them. A time is
  that of the last tick, as every time in the state. What sets a part takes its time, so no part can
  come without one. It needs no new STATE_VERSION, because no stored state has a decision. Rejected: to
  read the log for each `show`, because the page would then need the store and could not be a function
  of the state. Rejected: to look after each event for a part with no date, because that walks every
  decision each time.
- **F2-J116** (adds to F4-J91): one function says what a decision waits for now: a draft, the order of
  a new one after its drafter failed, the verdict on a draft, or an answer. The words of a wait, whose
  the decision is, what happens if nobody answers and who gives the command are all made from it. So a
  decision that nobody has rated tells the driver what to wait for or to order, and not that only the
  user can choose. Rejected: that each of the four looks at the state itself, because they then
  contradicted each other after a failed drafter and while an old draft was judged.
- **F2-J117**: `list --all` has every decision that is not closed, also one with no draft and a default
  that applies. The other lists name ten of those that they leave out, the newest defaults first, and
  then this flag. Rejected: to name all of them each time, because a factory collects defaults, and they
  would hide the questions. `--skip` counts from the start of the list of now, so the page says that an
  answer in between moves the others up. Rejected: a position that stays the same, because the order
  changes with each task.
- **F2-J118** (F2-J31): when a ruling exists, the page says before the command that only its option can
  be chosen now, that the newest draft recommends another one if it does, and to leave the decision
  open to choose that one later. The option shows the tasks that it started, not those that it would
  start. An answer is final, so a person who reads the recommendation and copies the only command would
  close the decision with the other option. Rejected: to print no command, because to keep the option is
  an answer too.
- **F2-J119** (adds to F2-J19): with `--for user`, a held decision comes after every other one, however
  many tasks wait for it. Its page says directly below the question that it is held. Rejected: to sort it
  as the others, because `next` would then start with one that waits for a task.
- **F2-J120** (adds to F2-J88): if an earlier draft or its judge found that an option cannot be undone, and the draft
  on the page does not say so, the page says both, and not how easy it is to undo. It has one line for
  each thing that an earlier draft found and this one does not say, and one for each judge, also the judge of
  this draft when it found the option harder to undo than the draft says. A page that calls it
  easy to undo next to a final command would lead to an answer that nobody can take back. Rejected: to
  carry the class over to the later draft, because the text of a draft would then not be what its run
  wrote.
- **F2-J130** (2026-12-25): the findings of a `research` row go to each row that names it in `deps`, when that
  one launches. They stay in the brief of the row that found them, so there is one copy, and the row that waits
  names where its words come from. All findings together get 256 KiB, as the decisions do. No command shows them to a person yet. Rejected: a copy in the
  brief of each row that waits, because a run adds to its brief and the words of two runs would mix. Rejected:
  the findings of every row further back, because a worker in between has used them already. Of more than 256 KiB,
  each row gets an equal share, and a cut stands with the row whose text it took. A redesign (not built) moves an
  edge to all rows of the option, and the row that waits then gets the findings of each `research` row among them. A row
  whose `research` row was dropped starts without findings, once its edge is met or taken away. When an option that
  redesigns a `worker` row begins with a `research` row, the gate `judge` can hold that first row until the 5 h window
  resets, also at P0, and the rows that name it in `deps` wait as long (F4-J100).

The next five are of 2026-12-24, for the rule that carries a ruling out, and came after the signoff.

- **F2-J60**: one rule carries each ruling in force that has no `carried_by`. It stands after the
  rules that end a row and before the launch. So the default gate and the answer make no rows
  themselves, and a ruling that a core left without its rows gets them on the next pass. It also
  stands before the rule that starts a drafter, because the priority of a drafter depends on the
  rows that wait, and a new row can wait for a second decision. Rejected: that the gate and the
  answer each make the rows, because two places would have to agree. Rejected: to carry a suspended
  ruling, because the user can still choose another option.
- **F2-J61**: what a row gets when its entry should have been refused. Rejected: to stop the
  ruling, because the rows that wait for the decision would then wait for ever, and nobody can
  change a posted draft. Rejected: to keep a dep on an id that no task has, because the core could
  give that id to other work later. Rejected: to leave a circle in, because no row of it would ever
  start. Row by row, a dep that leads back to its own row is left out, and every other dep stays.
  The check of a draft refuses all of these (F2-J72, F2-J77). It also caps the rows and the deps, because too many
  of them would make too many decisions for one pass.
- **F2-J62**: the prompt itself quotes the question as the draft puts it, the title and the summary
  of the option, and the note, each line marked as a quote. All decisions together get 256 KiB, and one
  always fits. Their ids stand before the texts, so a cut hides none. Rejected: a file beside the
  worktree, as a fixer has. A daemon below protocol minor 4 ignores such files, so each row with a
  need would wait for a newer daemon, and the prompt of a worker holds the words of others already
  (F5-J33). Rejected: the option in force when the `Assign`
  goes out, because a mark or another answer can come between the launch and the `Assign`. Rejected:
  `detail_md`, because it argues for every option and can be 128,000 bytes long.
- **F2-J63**: a row *waits* for the priority while it is `queued`, `paused` or `blocked`, as in
  F2-J14. "The raising task" is the subject, else the task of the job that raised the question. The
  rows of a redesign take the original's priority also when a row elsewhere waits with a higher one
  (J10). The priority is set once. Rejected: to raise it when a more important row comes to wait,
  because `core task set-priority` does that.
- **F2-J64**: until goals are built no goal is `open`, so a carried row is in the maintenance lane
  whatever its entry names. The rows of a redesign take the original's goal as it is. Rejected: to
  keep the id that the entry names, because no rule could tell that it is no goal.

The next nine are of 2026-12-24, for the check of a draft, and came after the signoff.

- **F2-J70**: one refusal of a draft names every fault in it, up to 20, and counts the others (§4). A
  job gets three runs in all. An entry over the size limit is told only that, because nothing else in it is read. More than 20 rows or 10 deps are one fault too, and the faults
  inside that list stay hidden until it is short enough, because an entry can hold thousands. The refusal says so.
  One fault is cut at 400 characters. So what is wrong stands before a list of names, and before a path with a control
  character, whose escapes are long. Any other text of a run can stand before what is wrong with it, and only its
  first 80 characters are quoted.
  Rejected: the first fault only, because an entry with four faults would then fail its job. Rejected: the
  texts of the JSON reader. They list the values that a field can have, which changes with the code, and a
  refusal in the log must stay as it is.
- **F2-J71** (corrects "a reversible entry" in §1.3, §4 and §11): the undo plan can be left out only when the
  recommended option has a class. Rejected: when any option has one. The recommended option can then be
  undone, and nobody would have said how.
- **F2-J72**: the forms and limits in the table of §4. An `id` is typed in a command and stands in
  tables, so it is one word. The limits of 20 rows and of 10 deps hold the pass that carries an option out: each
  dep can move along a chain of tasks that handed their work on, and a pass that makes more than 10,000
  decisions is refused. The largest option settles on chains of 49 tasks (§6). `why` becomes the reason of a record, which has a limit
  of its own. The name of a row becomes the title of a pull request. A line has no control character, no other line ender
  such as U+2028, and nothing that changes the direction of text, because the core writes these texts in lines of
  its own. A path has none of these either, and a refusal quotes it, because the next run reads the refusal. Characters that
  nobody sees are allowed beside others, since emoji are built with them. Rejected: to mend a path or a name in
  silence, because the draft would then say something that its run did not. Rejected: a limit on options, and to count the words that
  the page asks for. Neither does harm.
- **F2-J73**: what the core takes as the draft says it. P1 while no task waits, because one can start to wait
  while the run writes. Any goal id, because goals are not built. A tag that no host has, because the alert for a task that fits
  nowhere tells it. An option that was `fundamental` with a lower grade, because the earlier grade stays (F2-J19).
  Rejected: to refuse them. Each would cost a run and prevent nothing.
- **F2-J74**: the `decision-draft` record holds what this draft says of the option that it recommends, and the
  `why` of that option. Rejected: `irreversible` when another option has a class. That sets the field of the decision
  already, and the record is there to compare the drafter with the judge. Rejected: the grade of an earlier
  draft, because this run did not give it.
- **F2-J75**: a draft that nobody waits for is never written again (§4). A good older one is posted, because
  its classes and grades count (F2-J29). It need not have the options to keep once a later draft is in, because nobody can
  answer it. Rejected: to refuse and write it again, because that pays for runs whose draft nobody reads.
- **F2-J76**: `duplicate_of` works only while no second draft was ordered, also for a late result of the first
  drafter. Whoever ordered the second one wants an entry. No ring can form: once D-1 closed as a duplicate of D-2,
  it has no ruling, so D-2 cannot name it. Rejected: a record for a duplicate, because it grades no option.
- **F2-J77**: a dep on a task that ended without its work, when no other task does that work, is refused, and
  so is one that waits for the task that a redesign replaces. That task closes when the option is carried out, so
  the row and the task would wait for each other or for nothing. Both look at the last task of a chain that handed
  its work on, because the dep of the new row moves there. A dep on an open task that itself waits for lost work
  is taken: that task has its `dep-dropped` alert, and goes on once a person has dealt with it. The board can also change
  between the draft and the ruling. A row whose dep has lost its work by then gets that alert. In a redesign of T-1
  a dep T-2 can hand its work on to T-3, which waits for T-1: when T-1 closes, the edge of T-3 is then removed as a `cycle`
  with no alert, and T-3 can start before the new row. Rejected: to drop the dep, because only a run or a
  person knows whether the row needs that work.
- **F2-J78** (extends F2-J19): a new draft keeps the option of a suspended ruling. The ruling cannot be replaced yet, so
  the user can only answer with that option, and in the newest draft. Without it nobody could answer. Rejected: only the
  option in force.

The next nine are of 2026-12-25, for the judge and the default gate, and came after the signoff.

- **F2-J90** (adds to F2-J6): the judge also reads the tasks that wait for the decision. An option with no
  rows would look empty without them, though the waiting tasks do its work. It is not told of the other decisions,
  because it cannot name a duplicate. Rejected: the verdict on an earlier draft, because the judge would
  follow it or argue with it, and the question is whether this draft is sound. Rejected: a shell for the
  tests, because no pattern makes one read-only (F5-J33).
- **F2-J91**: a judge is stored with its subject and no mode. The subject of `decision-default` is a draft, and
  that of `duplicate` will be a proposal, so the mode would say the same twice. Rejected: a field `mode`,
  because it could disagree with the subject.
- **F2-J92**: the core cancels a judge with the reason `superseded` when its decision closes, however it
  closes. Rejected: to let it run, because it pays for a word that nobody reads. Rejected: a cancel when a
  new draft is ordered, because the rating of the older draft can still make the decision the user's
  (F2-J19).
- **F2-J93**: one constant holds the gate as a whole. The pass of the core reads it, and so do the pages of a
  decision, and both hand it on as an argument. So the tests of what a default does stay as they are when it changes. A judge still runs and
  its verdict is recorded, so nothing is lost when defaults are allowed again. A change of it needs another
  `RULES_VERSION`. Rejected: a setting in the config or a command, because nobody has asked to
  switch it while the core runs, and each would need an event, a view and a refusal. Rejected: a STOP, because
  one ends by itself.
- **F2-J94**: a default that makes its pass too large is taken back, and an alert keeps the decision for a
  person. It names the event that came last, because that says what there was too much of. The alert is also the record that the gate reads, so the core does not try the same default
  on every pass. It stays when the board changes, since the driver can answer with the same option. A new
  draft is tried again. Defaults apply one at a time: the next one waits until the rows of the last are made and their
  deps have moved. So the last one is the one that did not fit. When two fit only one by one, the second
  waits for a person. The bound of this work: with n decisions in the state, a pass is filled at most n + 1 times,
  because what was taken back does not apply again in it. When an earlier default is taken back too, the alerts on
  the later ones stay for that reason. These alerts come on top of the 10,000, so a pass that fits without its
  defaults never fails for them. Rejected: to drop those alerts with all else that came after the earlier default, because n
  defaults would then fill the pass 2^n times. Rejected: to let the pass fail, because the result of
  the drafter or the judge would be refused with it, and on a tick the core would end and start again without end
  (J131). Rejected: to count the decisions beforehand, because the count would have to repeat what the rules
  do. Rejected: one default for each pass, because the pass would then end with work left, and a replay
  counts on a state in which nothing is left to decide.
- **F2-J95**: the gate asks for a reason and not for an objection. A draft with the grade `easy` and a verdict has
  none, because no rule asks a judge about it. A redesign whose row ended has none, because its option would
  build work that nobody asks for (§8.1). A question that came with a hold has none, because
  nothing ends a hold yet. What builds the holds has to replace that check. An entry with no undo plan
  has none, because an event in the log is read without a check. Rejected: to trust the verdict number that the draft holds, without a
  look at the record that it names.
- **F2-J96**: the alert on a judge that failed says what is so now. It is made anew on each pass, so
  after a mark it names the user. Rejected: the text of `subject-job-failed`, because it says that nothing starts the job again, and the
  person would not learn that an answer is wanted. Rejected: no alert, because a decision that no task needs
  would then wait and nobody would know.
- **F2-J97** (extends F2-J6 and F2-J44): the judge also names each option of the draft that no later work
  can undo, a paid one included. The drafter says that none is, because the decision would else be the user's
  already, and nobody checked that for the options that it does not recommend. The driver could then choose one with
  its own token. The field is a list of ids, so the page can say which option it is. Rejected: `rated: irreversible`
  for any option, because the page would then say of the recommended one that it cannot be undone.
  Rejected: a rating for each option, because no rule would read the others. Rejected: to ask a judge also about an
  `easy` draft, because it applies with no check ("a straight pass for easy").
- **F2-J98** (extends F2-J72): a row has at most 100 `files` and 20 tags. In the file of a judge each of them is
  a line of its own, so 30,000 names of one letter fit the limit of an entry, and pushed the
  second option out of the file. The judge would then have agreed to a draft that it saw half of. A directory
  can stand as `src/**`, so no row needs more. The options and `recommended` also come first in the
  file, because a cut takes the end. Rejected: a larger file, because the limit belongs to
  all files beside a checkout. Rejected: JSON on one line, because a run reads a file by its lines.
- **F2-J131**: `questions` stands on the envelope, as [flow 5 §5.1](flow-05-jobs-and-runtimes.md#51-shared-envelope) has it, and
  one in `payload` is refused, because the core would else lose it without a word. One refusal names all faults,
  because each refusal costs a run. A key that looks like `D-7` is refused, because the same word would stand for two
  things. Rejected: to create the row all the same and let it wait for a name that stands for nothing, because
  no person would ever be asked.
- **F2-J132**: the bound on questions counts all work that began with one task, also the questions that have an answer.
  Rejected: a bound for each line of follow-ups, because it grows with the number of lines. Rejected: to count only
  open questions, because each answer would allow the next one without end. Rejected: only an alert, because
  the questions would go on until somebody reads it. A person who wants more adds a task with the answer in
  its text.
- **F2-J133** (extends F2-J2): ids compare by their number, so D-10 comes after D-9 on every page. A new id is above
  every number that the state holds, the `needs` of rows included, because an old core stored any word there.
- **F2-J134**: the page of a worker weighs two costs. A question costs a person time and lets work wait, and a wrong guess
  costs all that is built on it. So it asks only when both the answer cannot be found and the choice is costly.
  When in doubt about finding it, the run looks further. When in doubt about undoing it, the run asks. Rejected: to ask
  whenever a choice exists, because each run makes many. Rejected: to leave it to the run with no rule, because
  F2-J5 checks only the grade of what was asked, and nobody sees what was not asked.
- **F2-J135** (narrows F2-J93): the gate is shut from the first question on. The core could act on a recommendation that is
  easily undone, but a wrong one cannot be replaced yet. So the driver chooses, which costs one command for each question. Rejected: to
  open it now, because that is the user's call.
- **F2-J136**: a fix round has the `needs` of the row that it repairs. A mark then holds the repair as it holds the row.
  It gets no `rulings`, because it exists for the pull request.
- **F2-J137** (until holds were built; F2-J144 replaces it): `held_until` is refused and not ignored. The core would otherwise ask at once, and the run had said that it is too
  early.
- **F2-J138**: a run cannot wait again for a decision whose option it was told. The new row would start at once with
  the same option and could do the same without end. When the option came while the run was at work, the
  result is taken, because the run did not know it.
- **F2-J139**: the fold and the text of a pull request read of a stored result only the fields that they use, each by itself. The parser of
  today refuses more than the core that took the result, and a rebuild of the state would then lose the
  brief and the head of a task. Rejected: a parser for each version of the core, because each new check would need one more.
- **F2-J140**: the runs of one work share its 10 questions, and one that is at work cannot know what the others ask. So a
  refusal for that does not count. It makes no loop: each one takes a question that came after the launch, and there are at most 10. A
  run that asks more than its page allowed, or names something wrong as well, pays as for any refusal. Rejected: to
  keep a share for each run, because most runs ask nothing.
- **F2-J141**: a question that the core would not read is refused and not ignored, because the run ended in the belief that somebody
  answers it. An empty list and a blank name are taken, because nothing is lost with them. Rejected: to raise the question of
  a repair. Its pull request would then wait with no rule for what happens to the round.
- **F2-J142**: what the reviewer and the repair need is in `task.txt`, below the text of the task, and not in a file of its own. A daemon refuses a
  list of files for a head that is reviewed, so one more file needs a new protocol minor and an update of
  every host. A reviewer that knew only the text of the task called each part that waits a finding, and a repair would have built it
  without the answer, or against it. Rejected: to leave out the review until the answer is there, because the rest of the work can
  land. Rejected: a repair that leaves every such part and every test of it to the other task. The review asks for a
  fault in what the head does, so that repair would push nothing and end at its cap.
- **F2-J143**: `effort_days` is the time of runs and not of a person. Runs do the work, and a small change takes one about half an
  hour. A drafter that was not told whose days are meant gave 0.02 and 0.01, and a person read "about 0.02 days of work". Rejected:
  a field in hours, because the schemas that the real `claude` took would change.
- **F2-J144** (2026-12-25, replaces F2-J137): the hold that a question asks for begins with the first draft, also when its task
  has ended by then. The same pass then ends it: after work that was done a new draft gets what the task left, and after a drop the gate
  runs. So the state says in each case what the decision waited for. Rejected: to open such a decision at once, because
  the first draft was written without the findings that the run asked to wait for. Rejected: to start the drafter only
  after the hold, because a person could not read or answer the question meanwhile.
- **F2-J145**: a hold goes to the last row of a chain in one step. Rejected: one step for each row, because each one gives an
  event and an entry on the page that tells a person nothing. `core decision defer` on a task that handed its work on is refused, and names the
  one that goes on. Rejected: to follow in silence, because the person named another task.
- **F2-J146** (extends F2-J87): the driver cannot steer or defer while a draft that the user ordered is still to come. The end of the
  hold orders a draft of the driver, which cancels the one of the user. The first draft needs no such rule,
  because a `raised` decision takes no hold.
- **F2-J147** (extends F2-J86): only a draft that follows an order of the user can leave out an option of the user's decision. So a hold
  that the driver or a question asked for is no way around F2-J86. Rejected: to let the draft after the wait of a question leave options out,
  because no person asked for that.
- **F2-J148**: the alert `decision-draft-failed` is cleared and raised again when the way to a new draft changes. Its text
  is fixed when it is raised, and it would name a redraft that the core refuses. Rejected: a text with both ways, because one of them is always
  wrong. An alert that a person acknowledged comes back, because it says something new.
- **F2-J149**: a draft after a hold gets what every hold of the decision brought, and not only the last one. The proposal of a
  steer whose row was dropped is there too, with the word that nobody looked into it. The text of the drafter's page says that a
  proposal that can be done is an option, or that the draft says why not. The judge gets the same file. Rejected: the findings in the prompt,
  for the reason of F2-J43.
- **F2-J150**: an answer does not drop the row of a steer, and its reply names the row and the command. Rejected: to drop it, because
  the findings can still be useful, and [§8](#8-what-the-driver-can-do) leaves that to the driver. The page of the closed decision prints them. Rejected: to
  name the command always, because a drop would open another decision that is held on the row with nothing found.
- **F2-J151** (until [§7](#7-replacing-a-ruling)): a steer and a deferral are refused while the decision has a ruling. For a default in force the refusal names
  the answer that keeps it and `core decision mark-fundamental`, which stops it. For a suspended one it names the answer with the option of the ruling, the only one that
  can be chosen. The new draft could recommend another option, and nothing can replace the ruling yet. So the steer would promise what the core cannot do.
- **F2-J152**: no cap on the steers of a decision. A person gives each one, and the draft that is there can always be answered. So a driver who steers
  again and again costs runs and never takes the answer away from the user. Rejected: a cap as for the questions of a work (F2-J132), because those come from
  runs and nobody sees them come.

Five of 2026-12-25, for the redesign of a task. All are reversible defaults.

- **F2-J153** (extends F2-J132): a redesign does not count to the 10 questions of a work, and is raised also after them. The cap
  limits what runs ask, and this question comes from the core. Without it a task would stand still with nobody asked.
- **F2-J154**: a redesign whose task is `done` by a merge closes with `original-done`, a reason of its own. The rule is that
  of a dropped task: the driver's closes, an unrated one waits for its rating, and the user's stays open. One that another row
  needs stays open until that row has ended as well: its own question closed as a duplicate of this one, and it would start without an
  answer. Withdraw has the same condition. The page then says that the task has ended, that an option starts its tasks all the
  same, and whom the answer is for. Rejected:
  `original-dropped` for both, because the page of the decision would say that the work was given up.
- **F2-J155**: no default closes a pull request with a head that a person can have pushed. A run vouches for the head that its
  result names. Every other one can be the work of a person, and only a person decides against that. The same holds for a
  pull request that somebody opened again after a close, whatever its head is, because that person wants it. The answer of a
  person closes both, and the page of the decision says so before. Rejected: to refuse the answer too, because the branch
  stays, and the pull request can be opened again. Rejected: to leave one open that was opened again, because the core does not see
  a close and a reopening between two polls, and the outcome would depend on when it looked.
- **F2-J156**: to go on as before is an option with a row, and has no form of its own. The row is a `worker`, and its text says
  that it goes on from the branch of the old task. For a `research` task it is a `research` row, because each option begins with one
  (F2-J3), and there is no branch. So a redesign has one way out, and each option starts work. Rejected: an
  option without rows that starts the old task again, because each option of a redesign needs a row (§4), and because the count of
  rounds and investigators of that pull request is used up.
- **F2-J157**: the drafter and the judge of a redesign get one more file, `tried.txt`. It uses the texts that the investigators
  get. What a limit keeps short stands first, so a cut takes the oldest repairs. Rejected: `rounds.txt`
  and the files of the deaths as they are, because a task can have several pull requests, and a checkout takes 16
  files of 4 MiB in all.

Fourteen of 2026-12-26, for the rows of a replaced ruling ([§7](#7-replacing-a-ruling)). All are reversible defaults.

- **F2-J160**: a decision keeps each ruling that another one replaced, with its draft and its option, and the next number follows from the
  last of them. A row is one of an old ruling only once the ruling after it is carried out, in the same pass. Before that the rows
  that the work goes to are not there, and an edge would be lost for the length of a step. The rows of the rulings before that one stay
  old in that step. Otherwise the replacement copies work that nobody asks for. Rejected: only a counter, because the undo
  plan and the pages need the old option, and only the log would have it.
- **F2-J161**: one rule drops every unstarted row of an old ruling, on each pass, and not the event of the replacement. So a run that
  dies later meets the same rule as a row that waited. The rule stands before those that launch a row, move an edge or ask a question. A
  row that names a duplicate after the replacement is dropped as `ruling-replaced` for that reason, and its edges go to the new option.
  A running row whose pull request no repair can save is dropped where the redesign would be raised. A redesign of the driver's that was open
  before closes with `ruling-replaced`, not with `original-dropped`, by the rule of F2-J154. Rejected: to end the pull requests of
  a running row at once, because §7.1 lets it finish, and what it merges is undone like the rest.
- **F2-J162**: `follow-ups-dropped` is one alert for each row, on that row, and it names the option, the decision and the task that asked for it.
  It has the title of the row, because no command prints the text of a dropped row until the page of the decision does.
  A follow-up that only ran with the option gets none: other work asked for it, and its copy has the work (§7.1).
  Rejected: one alert on the decision that names them all, because rows end on later passes too, and each would then clear the alert
  and raise a longer one. The core also ends the alerts on a decision by itself, and this one has to stay.
- **F2-J163** (adds to F2-J145): a hold ends with `ruling-replaced` also when its trigger handed its work to a row of an old ruling that
  has no successor or several. It says that no single task has the work, whichever row of the chain lost it. The same test
  refuses `core decision defer`. Rejected: `dropped`, because the work goes on under the new option.
- **F2-J164** (adds to F2-J161, narrows F6-J71): `core task unstick` refuses a running row of an old ruling, and one that waited when the
  option was replaced is cancelled. A new run would go on with the old option, or be told the new one while its branch has the old work.
  Each alert that names the command for a pull request says for such a row that a close on GitHub ends it. For a pull request that was merged into another
  branch it names `core task drop`. So does the alert for one that the core gave up opening: `core task drop` takes the row of an old ruling then,
  without a `core effect retry` before it, because GitHub can refuse that pull request for good and nobody needs it (narrows F6-J145). While the core still
  opens it, the refusal says to wait. The same holds when no poll can read any open pull request of the row (`pr-unreadable`), because nobody can close one
  that was deleted. The drop still asks for the close, for one that is only out of sight of the token. No alert names the drop while a run works on
  the branch, because the command is refused until that ends. A fixer row of that pull request still takes the command, because the repairs go on (§7.1).
  Rejected: that `unstick` drops the row, because a person who gives it wants a run. Also rejected: that the core closes the pull request at once,
  because the work can still land and is then undone like the rest.
- **F2-J165** (extends F4-J70): a result that names a duplicate is refused when the named task, or one that its work went to, belongs to an
  old ruling. Rejected: to take it and move what waits for the duplicate to the new option, because nobody knows whether that option holds
  the work of a task that a person asked for. Not built: a duplicate that was accepted before the replacement, whose work goes with the old row.
- **F2-J166** (adds to F2-J164): the end of a row of an old ruling closes also a pull request that a person can want: no run reported its head, or
  somebody opened it again after a close. The core raises the alert `pr-closed` on that pull request, with the task, the option and the branch, which
  stays. It is one report, which nothing clears. Whoever wants the pull request opens it again, and the core leaves it open. Rejected: `pr-pushed` (F6-J196), because it stands only while
  a question or the tasks of an answer are there. Also rejected: to leave the pull request open, because the core would neither review nor land it.
- **F2-J167** (builds J15 and F2-J12): the revert rows come in the batch of `decision.carried`, before the rows of the new option, with the
  source `revert` that names the decision and the ruling. What they wait for is F2-J177. A `dep` of the plan on a
  task outside of the plan is left out. That task could need the decision, and then neither would ever start. A revert row has the
  priority that a row of the new option gets, because those rows wait for it. It had the goal of these rows too, which F2-J179 replaces.
- **F2-J168** (changes F2-J17, narrowed by F2-J187): a copy is for work that the undo takes back and that no option asked for, wherever that work ended (§7.1). F2-J17 copied
  each *ran* row. So a task that a person asked for was lost when it had ended as a duplicate of a row of the option, and one that had gone on in
  another *ran* row was built twice. A copy of a `blocked` row is `queued` until a redesign can go on with a copy, and does not need that
  decision: it would wait for an answer about its original, whose option would then do the same work. A row that a redesign ended gets no copy while the option rows of that
  decision stand, or the work would come twice. Rejected: to copy every row on the way, because their work is the same.
- **F2-J169** (replaced by F2-J177): the wait for the revert rows is no edge, and the core computes it from `needs` on every pass. That stays. A row that
  a revert row waited for did not wait for that revert row. That is gone: a plain task then started on the work of the old option, and of two undos
  that waited for each other both started. The reason for repairs stays too. A repair has the needs of the row that it repairs (F2-J136), and the undo can wait
  for the pull request of that row. A repair that ran with a ruling is also no reason to undo it, because it works on the pull request of another row.
- **F2-J170** (narrowed by F2-J177): `core task drop` takes a `running` row with the undo when no poll can read any PR that it has open. Such a PR was
  most often deleted. No poll shows its close, and everything that needs the decision would wait for ever. Before, a row with the undo that ended held
  the wait as long as a PR of it was open. It ends the wait now, because a merge of that PR only takes more of the old option back.
- **F2-J171** (adds to F2-J165): the core refuses every result by which a row with the undo of an option ends as a duplicate. The next run reads the reason in
  its brief, as after each refused result (flow 5 §7.1). A first version refused only some of them: a named task that waits for the row, one that a person
  dropped, and a repair. The undo then came again when the option of the named task was replaced, and it had to wait until that option was undone. Each review found one
  more chain of duplicates, redesigns and replacements that left an old option in the integration branch, with no alert. The cost: a run does an undo that
  another task does too, or finds nothing left to do. A later undo can still bring back work that such a run found gone. So the core ends the text of each revert
  row, also of one from the undo plan, with the paragraph of §7.1. A redesign writes a new text for the same work, so its rows get the paragraph again. Rejected: to follow
  each chain, because a row can also find the undo done without a word about who did it.
- **F2-J172** (widened with F2-J177): `option-not-undone` tells of every dropped task that had to undo an option, whoever dropped it. Before, the
  drop of a revert row raised none, because its title says what it undoes. The title of a row from an undo plan is the drafter's, and can say anything. Nor did a
  row that something else than `core task drop` ended. No alert comes for a row whose undo a copy or a later option has. A person who
  followed it would add the same undo twice. For a row whose pull request had merged there was none either, until F2-J187. When other rows have or did a part of that work, the alert names them, so that a person adds only what is missing.
- **F2-J173** (replaced by F2-J177): the waits for the end of a row read all PRs of the row, by the row that the core recorded for the PR. That stays. The edges of
  a revert row were fixed when it came, so a PR that somebody opened again before the undo started was not waited for. Now it is. The rest stays too: the core does not
  close such a PR, because whoever opened it wants it. The undo does not wait for a pull request that GitHub made for a row that has ended and that no
  read-back has shown yet. The core orders no other one for such a row, so a wait for it could last for ever. The core closes the pull request when it turns up.
- **F2-J177** (2026-12-26, replaces F2-J169, F2-J173 and F4-J104, narrows F2-J170): one statement says who a row waits for (§7.2), and the core reads it from
  the board on every pass. Before there were `ended` edges fixed at the replacement, a wait by `needs`, and an exemption for a task that the undo waited for. Three
  reviews found nine cases in which two of these did not fit together. The decision keeps every task with the undo, because each later
  row takes the work over from exactly one before it. A walk over successors also met rows that only had other work of the same task.
  In a ring the newest undo can lose a wait for one of its deps. In the same ring some row waits for the undo because it needs the decision. Rejected: to take that wait away
  and to keep the dep, because the row can be a task with no undo, which would then start on the work of the old option. An older undo that lost a wait closes no other ring with
  it. Otherwise a newer undo would go before a task for which nothing waits any more.
  Rejected: to order two undos by a rule for each pair, because a ring of three passes every pair. Rejected: that every task of a ring is
  let through, because then each of them starts on old work and not only one. Rejected: that the oldest undo goes first, because a newer one can bring the work of
  the older option back when nobody looks for it any more. Two undos of one decision do not wait for each other unless a row of one needs the decision. The second option
  has rows that ran only after a person passed a wait or a ring opened there, and neither undo can bring back work of the other's option.
- **F2-J178** (2026-12-26): the core judges at a merge whether the work of an old row comes too late, and keeps that with the pull request. The alert has to come
  once, and later the undo has started in each case. It can come for work that the undo found all the same, when the undo started between the merge and the poll
  that showed it. So it says what can be there, and asks a person to look. Rejected: a new undo by the core, because it does not know what the first one took back.
  Rejected: that a task waits for the undo of an option of another decision when late work is of both. The tasks that started before the merge did not wait either, and the work goes away in both cases. The alert names both, so a person can stop a run or look at what it built.
  It comes also when the first option applies again (A, then B, then A): the rows of A are made anew, so the late work would be there twice.
  **What stays open:** a poll reads the open pull requests, and those that the core last saw open. When somebody opens a closed pull request again and
  merges it between two polls, the core never sees that. This holds for every closed pull request and not only for those of an old option.
- **F2-J179** (2026-12-26, changes F2-J167 and a sentence of §7.1): what a withdrawn goal does to a replacement. A row that undoes an option has no goal, and so
  has each one that goes on with its work. The work of the old option is in the product, whatever becomes of the goal. With the goal of a redesigned row, the revert
  row was dropped with it (F11-J40) and the old option stayed. Rejected: an alert at that drop, because a person would then add the same task by hand. The copy of
  a row whose goal was withdrawn is maintenance. §7.1 had no copy there. But that work was done before the withdrawal, or by a run that the withdrawal left alone, and it
  stays in the product (F11-J28). Without a copy the undo would take it away, and nobody would be told. A row that was dropped with its goal gets no copy, as
  after `core task drop`, except for work that had merged (F2-J187). **For the part that closes goals:** the revert rows do not keep a goal or a milestone open, so an exit check can read a branch that still has the old option.

Seven of 2026-12-27, for the page ([§12](#12-ui-view)). All are reversible defaults.

- **F2-J180**: the page is off until the config has `[page]`, and a page that cannot be served leaves the factory at work. Its files
  come from a build of their own, so a removed folder would otherwise keep the core down. Rejected: to end the start.
- **F2-J181**: the page speaks plain HTTP on a loopback address, and checks `Host`, `Origin` and `Sec-Fetch-Site`. A browser treats that
  address as safe. Rejected: TLS with the development CA, because the user's browser would have to trust that CA, and whoever
  has its key could then imitate any site. Rejected: `SameSite` cookies, because a browser takes two ports of one address for the same site.
- **F2-J182**: a command of the page is a JSON object of its own, with only the fields that a person fills in, and it is
  `application/json`, which no form of another page can send. An unknown field refuses it, because a misspelt `note` would
  otherwise be lost without a word. Rejected: gRPC-web, which needs a generated client and one more layer in the browser.
- **F2-J183**: the page gets the sentences of the terminal in parts, and beside them only what it needs to act: ids, the number of the
  draft, and what this person can do. Rejected: the facts one by one, because the page would then need its own sentences for
  whose a decision is, what a hold waits for and how hard an option is to undo. The two texts would drift apart.
  A line that helps only at a terminal has a kind of its own (`Line::Terminal`), and the page gets every other one. The tests that read the text of a decision or a
  list all check that. Rejected: to choose for each part what the page gets, because a sentence that nobody chose is then missing without a word: that a drafter
  failed, for example.
- **F2-J184**: the login with a link that works once, and one session for each person. The second use of a link ends the session of the
  first, as OAuth advises for its codes (RFC 6749, §4.1.2), so a stolen link cannot stay unseen once the person opens it. The other form is possible and not
  built: `core page` prints the code on a line of its own, and the person pastes it into the page. Then no program gets the code as an argument, also not after
  a click. It costs one more step at each login. Rejected: the token
  in the browser, which can do more than the page needs. Rejected: no login, which lets every program that reaches the port
  answer, also one of another OS user. Rejected: many sessions for one person, because a stolen one would stay among them.
- **F2-J185**: the core gives the policy of the page itself, with the hashes of the scripts in `index.html`. Rejected: to refuse an `index.html`
  that has no policy, because the core would then have to judge whether that policy is good enough. What the core takes for a
  script and the browser does not, such as one in a comment, only lets a text run that the build itself wrote. One that it misses does not run.
- **F2-J186**: the page has a random name under `localhost`, another one at each start, and the core listens at both loopback addresses. So no service
  worker can wait for the login. Rejected: a new port at each start, because all ports together are few enough to plant a worker on each. Rejected: a
  random address of `127.0.0.0/8`, which needs one listener and no name, because a browser on Windows does not reach it in WSL (tried with `curl.exe`
  in the mode `nat`). Rejected: `Clear-Site-Data` for the script of a worker, because the browser asks for that script only after the first visit.

Two more of 2026-12-26 and 2026-12-27, for the undo of a replaced option (§7.2):

- **F2-J187** (2026-12-26, changes F2-J168, F2-J172, F2-J178 and F4-J107): what became of the work of a row is read from the merges, and not from how the row
  ended (§7.2). A person can drop a row after a pull request of it merged: somebody opened a closed one again and merged it, and the row was to run once more.
  Such a row counted as given up. The undo of its option took the merged work away, with no copy and no alert, also for the rows that had ended as a duplicate
  of it. In the same way a merge for a replaced option counted as lost when nobody undid that option any more.
  Or the person drops the copy of a row, because its work is in the product: that work came for two options, and only one was replaced.
  The copies are made at the replacement. When a person dropped a row before that, and its pull request merges after it, the undo takes the work back and
  no copy comes. So `pr-still-open` says that before anybody merges. Rejected: a copy at such a merge, because the person who dropped the row can want either.
  A pull request of the original can also merge after a person dropped the copy. When a later undo takes that back, the work is copied again.
  Two things stay as they are. A row that merged a part and then went on in a redesign has no copy of that part, because the rows of the redesign have the
  whole task. And the same holds for one that ended as a duplicate of a row that stays.
  The alert on a dropped task with an undo comes also when work of the task had merged. Something for the old option can merge after that and before the drop, and the next run
  of the task would have found it. Rejected: to compare the times of these merges, because they do not say what a run looked at.
  The cost: a person who drops a task whose undo was complete reads an alert with nothing to do.
  The alert asks who has the undo now, and not whether the ruling of the dropped task is old. A person can drop a task that left a part of its undo to a
  follow-up, and that part can then end with its own option. No option and no copy has it. `follow-ups-dropped` comes for it as well, because the
  core cannot tell what a follow-up is about.
- **F2-J188** (2026-12-27, widens F2-J177): each follow-up of a task with an undo has the undo too (§7.2). A worker leaves the part that waits for an answer
  to a follow-up. That part had no undo, so the new option started on the old work, and a drop of it told nobody. Rejected: only a follow-up with a need that
  its task lacks, because a run can split its work for another reason, and the new option would then start too early. The cost: one that is about something else
  holds up the tasks of the new option until it ends or a person drops it.

## 14. Open questions

One, for the user:

- **May a default apply to the redesign of a task that itself came from a redesign?** Today it may, by the rule that a
  second redesign is judged like any other and that there is no lineage limit ([§5](#5-the-default-gate), confirmed
  2026-12-22). Then the core can replace a task, see the new one fail as well, and replace that one too, with
  nobody asked. Each time costs up to 7 rounds and 2 investigators for each pull request, and closes what was
  built. The recommendation is no default for such a redesign: it waits for a person. The first redesign of a task keeps its
  default. This narrows the confirmed rule, so the user decides. Until then nothing depends on it, because
  `DEFAULTS_APPLY` is `false` and every redesign waits for a person. The code belongs to the change that turns it on.

The user answered the two others on 2026-12-22 (`STATUS.md`, "Answers to the eight open
questions"):

- the answer to an irreversible decision reaches the factory with the user's own token,
  and the same holds for a `fundamental` one ([§8](#8-what-the-driver-can-do));
- `fundamental` decisions are the user's, before and after the handover (F2-J18).
