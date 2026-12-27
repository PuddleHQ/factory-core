# Flow 4 — Scheduling and fill (minimal)

*Drafted 2026-12-22, minimal scope for the cut-down MWE
([04-strategy.md, Steps](../04-strategy.md#steps)). It replaces the skeleton's
minimal flow 4 (J87). Sources: `STATUS.md` 2026-12-22 (the user's answers, F4-Q1
to F4-Q7 all A, with a note on Q5), the
[questions file](questions-flows-02-04-08-11.md#flow-4-scheduling-and-fill-minimal-for-the-mwe),
the glossary ([§1.2](../05-glossary.md#12-launch_queue) to
[§1.6](../05-glossary.md#16-knobs), [§1.14](../05-glossary.md#114-usage_state)),
[flow 1](flow-01-task-lifecycle.md), [flow 5](flow-05-jobs-and-runtimes.md),
and the experiment's `fill-to-cap.py` at `dd33402d6`. **Signed off by the user on 2026-12-22**, the end of
the filler band included. F4-J22 to F4-J69 and open questions 2 to 4 were added after that,
and the user has not seen them.*

**Labels** as in [flow 5](flow-05-jobs-and-runtimes.md): `verified`,
`confirmed`, `judgment`. New judgments are numbered F4-J*n* and listed in
[§11](#11-judgments-introduced-by-this-flow). **Scope tags:** **[S]** built in
the walking skeleton, **[MWE]**, **[v1]**. An item without a tag is [MWE].

**"The user" in this flow is the factory's user, which is the driver**
(confirmed 2026-12-22, two loops), except where a rule says user-only.

## 0. The flow in one paragraph

On every recorded input, and every 15 s, the core computes the launch queue from
its state. Waiting filters decide which rows and jobs are candidates. One total
order sorts them. The core walks the order, and each candidate either passes
every gate and launches, or is held by one named binding constraint. A held
candidate does not block a smaller one behind it. The pass repeats until nothing
more launches, then records why it stopped. If there are no candidates at all,
the queue is dry and flow 11 consults the generators.

## 1. Objects

**Candidate**: something the core could launch now if the gates admit it
(**judgment**, F4-J1). There are two kinds:

- a `queued` task row that passes the waiting filters (§2);
- an `active` job with no live attempt that no row launches: a job without a task
  (planner, ingest, exit check, decision drafter, judging pass, quality review, PR
  review, or the investigator of the deaths of a task that is `blocked`). The flow
  that wants such a job appends `job.created`. The job then waits here for its first
  attempt, and again for the next one after a death or a `Reject`, with the backoff
  of [flow 5 §7.1](flow-05-jobs-and-runtimes.md#71-causes) as for a row. At the
  relaunch cap, at the cap on its rejects (F5-J42), or at the fifth start in a row that
  its hosts missed (F5-J62), it is `failed` and leaves the queue. Rowless jobs reserve and
  claim like task jobs (**judgment**, J69).

**Binding**: the one constraint that holds a row or job, the first that fails
in the order of §2 and then §4. The code has the bindings of the filters and gates that
it has: `backoff`, `deps`, `needs`, `milestone`, `repair`, `stop`, `usage`, `pace`, `overlap`, `area-cap`,
`runtime` and `reservation` (`crates/fc-domain/src/binding.rs`). Each other one comes with its gate.

| binding | set by | carries |
|---|---|---|
| `backoff` | §2 | the time it ends |
| `deps`, `needs` | §2 | the unfinished tasks, the unsettled decisions |
| `milestone` | §2 | the goal of the row, and its milestone, which is not reached yet |
| `repair` | §2 | the PR that the row repairs, and why a run would not help it now (F6-J174) |
| `stop` | §4 | the scope and the end |
| `usage` | §4 | the pool, and `stop` (with its reset time, if one is known), `stale`, or `judge` with the reset of the 5 h window. Only a `frontier` job has the last one |
| `pace` | §4, §5 | the pool, the window, used %, the line %, `hold` or `slow`, and when the next start can come, if that is known |
| `overlap` | §4 | the file and the task that holds it |
| `area-cap` | §4 | the area and its running count |
| `runtime` | §4 | the runtime and tags that no online host offers with a free slot. No runtime when the config names none for the tier |
| `reservation` | §4 | the size and the tags |

**Idle reason**: why a pass stopped filling (§6). The glossary uses
`idle_reason` for this and also for a row's binding wait
([§1.3](../05-glossary.md#13-host_tags)). This flow keeps the two names apart
(**judgment**, F4-J15).

## 2. Waiting filters

A row or job that fails a filter is *waiting*. It is not a candidate.

| filter | passes when | label |
|---|---|---|
| state | the row is `queued`, or the job is one of §1's rowless jobs, `active` with no live attempt | confirmed ([§1.2](../05-glossary.md#12-launch_queue)) |
| backoff | now is at or past `next_attempt_at` of the row or the job | confirmed (G12); for jobs **judgment** (F4-J1) |
| `deps` | every edge is met: its task is `done` and is not a row of a replaced ruling, or has *ended* for an `ended` edge (below) | confirmed ([§1.9](../05-glossary.md#19-deps)); the rest **judgment** (F4-J19) |
| `needs` | every needed decision is in force, which `defaulted` and `answered` with an option always are. A decision closed with no option leaves no need behind | confirmed (F4-Q1 A); "in force" is [flow 2 §1.1](flow-02-decisions.md#11-decision) (F2-J1). A need on an id that no decision has is never met, and no result can make one ([flow 2 §3](flow-02-decisions.md#3-raising-a-question), F2-J131). A need on a duplicate waits for the decision that replaced it (**judgment**, F4-J90). Built |
| milestone | the row links no goal, or its goal's milestone has been reached, or it is a fix row (F4-J105) | **judgment** (F4-J3). Built |
| repair | the row repairs no PR, or its PR needs a run now ([flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red)) | **judgment** (F6-J174, F6-J176) |

**When the task behind a dep does not finish the work** (**judgment**, F4-J19). An
edge in `deps` is `{task_id, until}`, and `until` is `done` unless the core sets it
to `ended`. An `ended` edge is met when the task is terminal and none of its PRs is
open, whatever the outcome. Only the core makes them, for a planner row
that matches a row outside its goal ([flow 11 §4](flow-11-generators-goals.md#4-duplicates)). No code makes one yet.

A task can become terminal without doing what the waiting row needs, or its work can be
undone with the ruling that it followed. The core then acts on the edge in the same pass.
The first line that fits applies, and again if it fits the new task too:

| the task | a `done` edge | an `ended` edge |
|---|---|---|
| was copied when a ruling was replaced ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row)) | moves to the copy | the next lines say it |
| closed `done` with `finished_by` | moves to the follow-up, or to all rows of the ruling after a redesign | the same, but stays for a row of a replaced ruling |
| dropped as `duplicate of T-n` | moves to T-n | the same, but stays for a row of a replaced ruling |
| belongs to a replaced ruling, whether it was dropped for that, is `running` or is `done` | moves to its successor ([flow 2 §7.2](flow-02-decisions.md#72-who-waits-for-whom)). With no successor it stays and is **not met**, also when the task is `done`, with the alert `dep-dropped` | stays, and is met when the task ends |
| dropped for any other reason | stays. The alert `dep-dropped` names the row and the dropped task | is met |

- ***Unstarted*** means `queued`, `paused` or `blocked` in this flow, as in
  [flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row).
- **The way out of `dep-dropped`** is the driver's:
  `core task remove-dep <task> <dep>` when the work is not needed, or dropping the
  waiting row. The core does not guess, because only the one who dropped the task
  knows whether it is still needed. Both commands are built. GitHub can merge the pull request of a dropped task before the
  core closes it. The alert then names the merge in place of "no task does its work". It does the same for a row of a replaced option
  whose work merged and that nobody undoes any more (F2-J187).
  A row behind a follow-up that has `needs` has the same way out until the commands that answer a
  decision are built. That row gets no alert while other work runs (F4-J43).
- **The rows that ended as a duplicate of a dropped task** (**judgment**, F4-J107). They have ended, so no edge and no status
  shows that nobody does their work. The drop raises `duplicates-dropped` on the task, with the id and the title of each. A
  row that ends as a duplicate of a task that was dropped before raises it on itself, with the rows that had ended as a
  duplicate of that row. A pull request of a dropped task that merged has the work, so there is no alert then, and one that
  stands ends. That of a replaced option counts only when nobody takes its work back
  ([flow 2 §7.2](flow-02-decisions.md#72-who-waits-for-whom), F2-J187). When the task had to undo an option, `option-not-undone` names these rows in place of this alert. The work of a repair is that of the
  row whose pull request it repairs: when the repair is dropped, nothing is lost until that row is dropped too.
- **Successors that go round** (**judgment**, F4-J40). A result that names a duplicate is refused when
  the successors of that task lead back to the row (**judgment**, F4-J70). A log from before that rule
  can hold two tasks that were each dropped as a duplicate of the other, or a follow-up that was
  dropped as a duplicate of the task that it finishes. Then no
  task does the work, and an edge would move round for ever. An edge whose task leads into such
  a circle stays where it is. A `done` edge is not met and raises `dep-dropped`. An `ended` edge
  is met as in the last line of the table, because the task has ended.
- **An edge to several tasks** (built 2026-12-25, **judgment**, F4-J101). After a redesign the edge goes to every task of the
  option, in one `task.dep_changed`. The row waits until each of them is done. It gets no edge to one that waits for the row
  itself, and keeps those to the others. When one of them has lost its work, `dep-dropped` names that one. An edge to any other
  task whose work went to one of them, as a repair or a duplicate, follows that one alone.
- **An edge to a row of a replaced ruling** (built 2026-12-26, **judgment**, F4-J102). The `done` edge moves to every row of the option that
  applies now, whatever the state of the old row. A row that names replaced rulings of two decisions gives the rows of both.
  The copy of the row comes before that, and so does the copy of the row that it was split off from (**judgment**, F4-J103,
  [flow 2 §7.2](flow-02-decisions.md#72-who-waits-for-whom)). A fix row belongs to no ruling, because it follows its pull request.
- **The waits around the undo of an option** (built 2026-12-26, **judgment**, F2-J177). A row that needs a decision waits until the tasks that undo
  an older option of it have ended, and those wait until the work for that option has ended. No edge says so. `State::waits_on` computes these waits with the
  unmet deps ([flow 2 §7.2](flow-02-decisions.md#72-who-waits-for-whom)), and `core status` names them together. `core task remove-dep`
  refuses such a wait, and says how a person ends it.
- **A move that would close a cycle** removes the edge instead. The other task
  already waits for this row, so this row cannot wait for it.
  - Only a move can close a cycle. A new row cannot, because no row waits for it yet
    ([flow 1 §1](flow-01-task-lifecycle.md#1-creation) refuses a dep on an unknown task).
    The rows of an option can name each other, and the core leaves out a dep that leads back to
    its own row (F2-J61).
  - The search follows the edges of every row that has not ended, a `running` one included
    (**judgment**, F4-J41). That row can return to `queued`, and no move would then look for the
    cycle.
- **When an edge moves** (**judgment**, F4-J41). Only the edges of unstarted rows move, one task
  at a time, after every rule that ends a row and before anything launches. Each move is one
  `task.dep_changed`, so a chain of two follow-ups gives two. A `running` row keeps its edges. If
  it returns to `queued`, they move then.
- **An open PR of the row that ended** keeps an `ended` edge waiting (**judgment**, F4-J42). A PR
  that the core had yet to open does not: the core owes a row that ended none (F6-J140).
- **A row behind a row that waits** has no alert of its own (**judgment**, F4-J43). `core status`
  shows for each row what holds it, so the reader follows the names: T-2 waits for T-3, and T-3
  waits for decision D-1 (the user's). What needs a person is at the end of that line: a decision, a blocked
  row, or an edge with `dep-dropped`. If nothing else runs, `idle` comes after 2 h (§6).
- **One edge per task** (**judgment**, F4-J23). A moved edge keeps its `until`. If the row
  already has an edge to the new task, one edge stays. `done` wins over `ended`, because
  it is the stricter one.
- **The core's `ended` edges stay** (**judgment**, F4-J23). `core task remove-dep` takes a
  `done` edge of an unstarted row. It refuses an `ended` edge, because without
  it a row could launch before the undo that it waits for. The dep need not be a lost one: the
  driver may also remove a dep on a task that still runs.
- **`core task drop <task> --reason …`** (**judgment**, F4-J24) drops an unstarted
  row, and its active jobs end as `cancelled`. The core closes each open PR of the row and
  deletes no branch ([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J14). The answer names
  those PRs. The command is refused for a `running` or ended row, and without a reason. One
  `running` row is taken: a row with no live attempt whose PR had a failed review of its current
  head and no verdict on it ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), F6-J34). A
  `running` fixer row with no live attempt is taken too (F6-J164), and so is a `running` row whose PR
  somebody merged into another branch than the integration branch (F6-J186), and one of a replaced ruling whose
  PR the core gave up opening or can no longer read (F2-J164), and one with the undo of an option whose PR the core can no
  longer read (F2-J170). Who may use it is
  [open question 2](#open-questions). Built.
- **What a drop meets on its way** (**judgment**, F4-J44).
  - A row whose PR the core still opens is refused until `core status` shows that PR. Then the
    answer can name what it closes (F6-J145). When the core gave up opening it, the refusal names
    `core effect retry`. Once a new job of the row started, that request holds the row no more (F6-J189).
    A row of a replaced ruling is taken as soon as the core gave up, without a retry, and when no open PR of it can be read (F2-J164). A PR that turns up later is closed.
  - Another `running` row that waits on its PR is refused, because the PR can still land.
    A close on GitHub does not help: the row then launches in the same pass when a host has
    room.
  - A close does help for a `running` row of a replaced ruling. The core then drops it, and the refusal
    says so ([flow 2 §7.1](flow-02-decisions.md#71-what-happens-to-each-row), F2-J164).
  - A PR that somebody closed and opened again holds the row too (**judgment**, F4-J45). The
    close took it from the row, so `core status` does not show it, and the refusal names it.
    One that is opened again after the drop stays open. The core does not review or arm it.
  - A row with a live attempt is refused in every state.
  - The tick of the command itself can launch the row, when its backoff has just ended. The core
    checks the drop again after that tick, and refuses it because the row has a live attempt. It
    records nothing, and the next tick launches the row. The driver waits for the end of the run
    and gives the command again, also under the same key. Nothing else can come between the check
    and the drop, because the core has one writer.
  - Before 2026-12-25 the core recorded such a request, which then did nothing, also later when the
    row was `queued` again. Its key still answers that it dropped nothing, and that the driver
    drops the row again under a new key.
  - A key that was first used with another command or other arguments is refused, for a drop and
    for `core task remove-dep`. The other commands answer with the first record of the key.
    After that answer the row would still wait, or still run, and the driver would not know it.
  - The reason has at most 1000 characters. `core status` shows it on the line of the row, and no
    prompt holds it. The reason of an `unstick` may be longer (F6-J57), because a worker reads it.
  - A drop is final. No command brings the row back. The driver adds the work again as a new
    task.
- **A wait for a later milestone never ends** (**judgment**, F4-J22, issue 27). A row
  *keeps* a milestone when [flow 11 §8.1](flow-11-generators-goals.md#81-states) lists it
  as what keeps it: an unfinished row of one of its goals, the research row of an item
  aimed at it, or a release row with its follow-ups and named duplicates. An unstarted row
  that keeps a milestone must not depend on an unstarted row whose goal is in a later
  milestone of the sequence. The later row launches only after the earlier milestone is
  `done`, and that milestone waits for the first row.
  - A row *depends* on another in three ways, also through other unstarted rows:
    - over an edge that is not met, of either kind;
    - over a file, when the other row holds it in the overlap gate against this one
      ([§4](#4-the-gates)). A row that died with an open PR does that when its goal then
      moves to a later milestone;
    - with nothing between them, when the row that keeps the milestone links a goal of the
      later one itself. That happens when a release row or a research row is dropped as a
      duplicate of such a row.
  - A `running` row of the later milestone is no fault, since it can finish. If it returns
    to `queued`, the next pass finds it.
  - Two commands are refused when they would make such a wait, except over a file:
    `core task add`, and `core goal edit` when it moves a goal. The refusal names the edge,
    if there is one, and both milestones. That of `core task add` also names each dep to leave out, as it was typed, and
    the milestone whose goal the task could have instead. That of `core goal edit` names the other goal, which has to move first. When the moves go round, because rows of two goals wait for each other's, it names `core task remove-dep` and `core task drop` with the tasks (F11-J42). Over a file they are accepted, and the alert
    below follows. The PR that holds the file is paid work, and it may still merge.
  - The core tests every unstarted row again on every pass, because the wait can
    arise without those commands. A planner result, a follow-up or the rows of an answer can
    bring the edge. The core can move an edge to a follow-up, to the original of a duplicate
    or to the successor under a new ruling (the table above). Each such row raises the alert
    `dep-later-milestone`, with the row, the edge or the file if there is one, the later row
    and both milestones. It clears when the wait ends.
  - The ways out are `core task remove-dep`, a goal moved to the other milestone, or a drop
    of one of the rows. For an `ended` edge or a wait with no edge, a drop can be the only
    one. The core does not remove the edge, because only the one who set it knows whether the work is needed. It does not refuse a job's result
    for it, since that would count as a death of a run that did its work.
  - A maintenance row that keeps no milestone may wait for a later one. It only waits, and
    its binding says for what.
  - **Built** (2026-12-26, `later_milestone.rs`) for the rows of a goal, with both refusals and the alert.
    No command can make a goal yet, so none of them can happen. The
    research row of an item and the release rows come with units 13 and 15.
    - The refusal looks at the state that the command would leave. So a dep on a task that handed its work on counts as
      one on the task that has the work now.
    - Every row that holds a file counts, and not only the one that `overlap` names. A `running` row can hold the
      same file, and it would hide the other one until it ends.
    - The alert names the later row that is the fewest steps away. It names `core task remove-dep` only for an edge that the
      command takes.
    - One pass goes over each edge once for each milestone that is kept, however long the chains are. Measured on
      2026-12-26 with a release build, for a whole pass in which nothing changes (the median of 15): 1,000 rows in one chain take 1.3 ms
      with goals and 1.0 ms without. With 10 deps each they take 4.7 ms and 4.0 ms. When 999 of those have the alert, it is
      5.1 ms. 2,000 rows take twice as long.
- [v1] The wait condition of a `paused` row on a dep follows the same table. Nothing in the
  MWE pauses a row, because the pause is a UI action
  ([flow 1 §2](flow-01-task-lifecycle.md#2-the-state-machine)) and the MWE's page shows
  decisions only (**judgment**, F4-J23).
- The hold of a decision on its trigger, an ingest item on its research row and the subject
  of a redesign decision follow the table too, each with its own limit. A hold follows to
  one row, so after a redesign it takes the row that `finished_by` names and not all rows
  of the ruling. The hold is built
  ([flow 2 §2](flow-02-decisions.md#2-states-and-transitions) has the one table of these
  limits).
- **Each edge has one reading.** The filter and this table are one rule: an edge that the
  table moves or keeps for a replaced ruling is waiting, never met. The work of such a row
  is being undone, so a row that builds on it would build on nothing.

**`needs` during a second look.** A steer on a defaulted decision moves it to `held`
while the default stays in force (confirmed, F2-Q3 A). Such a decision still counts as
settled here, or the steer would stop work that the answer says keeps moving. If the
decision turns out `fundamental` or irreversible, the default is suspended and the row
waits again, for the user's answer. This flow reads flow 2's rule and adds none (**judgment**,
F4-J4). A steer on a default is refused until a ruling can be replaced (F2-J151). An attempt that is live when the default is suspended finishes. A handover or a relaunch of
its row waits for the answer. `core task unstick` passes, because no filter holds it (F4-J33).

**Whose turn it is** (**judgment**, F4-J91). `core queue`, `core status` and the answer to
`core task set-priority` name each decision that the row waits for, and after it who or what that
decision waits for:

| in brackets | the decision |
|---|---|
| `the user's`, `the driver's` | waits for the answer of that person |
| `the user's, once draft 1 is written` | is marked fundamental or irreversible, and has no draft to answer yet |
| `draft 2 is not written yet` | waits for its drafter |
| `draft 2 failed, and a new one has to be ordered` | waits until somebody runs `core decision redraft`. One of the user's with no draft to answer has `the user's, ` before it. With an older draft it says only `the user's`, because that draft can be answered now |
| `draft 2 failed, held until T-9 ends` | the core orders the next draft when T-9 is done. Until then `core decision redraft` is refused, and the user can still answer the older draft |
| `draft 1 is not judged yet` | waits for the judging pass |
| `…, held until T-9 ends` | is `held`. The words before it say whose it is |
| `closed with no option` | can never come into force. A result with such a need is refused (F2-J131), and a decision that a row needs cannot be withdrawn |
| `no decision has this id` | does not exist. Only a row from before 2026-12-25 can name one, because a result that does is refused since then (F2-J131) |

A row that also waits for a dep names the dep first, and one that is also under a STOP names the
decision first. That is the order of §2 and §4.

**Milestone.** The milestones for this work end with a gate on the release run,
"so moving on is going to be impossible by design" (user, 2026-12-22). So a row
of a later milestone waits until the sequence has proceeded to it. A milestone is
*reached* in the states `active`, `releasing` and `done` of
[flow 11 §8.1](flow-11-generators-goals.md#81-states), and not in `pending`.
Maintenance rows never wait on a milestone.

A fix row waits for none either, whatever its priority (**judgment**, F4-J105). Its goal can move to a later
milestone while the pull request of its owner is open. That pull request is paid work and can still merge, so its repair
goes on, and so do its reviews. The owner itself waits when it is `queued` again.

**Not in the MWE** (confirmed, F4-Q1 A): `focus`, `goal_wip` and the import's
unassigned list are [v1].

**Dry** means there are no candidates (**judgment**, F4-J2). The glossary puts
STOP and usage inside the eligibility predicate. Read literally, a usage stop
would empty the eligible set and make the generators add work that cannot launch
either. Here STOP and usage are gates (§4), so a queue held by them is not dry.
What may launch is the same under both readings.

## 3. The total order

The full order applies (confirmed, F4-Q2 A). It is one sort key, compared left
to right:

`(band, milestone position, priority, goal not started, created_seq, id)`

| band | who | label |
|---|---|---|
| 0 | priority P0, and the begun work that a P0 row waits for (§4) | confirmed (round 8b); the begun work **judgment** (F4-J64) |
| 1 | the outranking set: no goal, and a failing signal, a `high` or `critical` security finding, or small work that is not generated | confirmed (rounds 8b and 9, J77; "not generated" 2026-12-22) |
| 2 | goal work, and the rest of the maintenance lane, generated rows included | confirmed (J36); generated rows **judgment** (F4-J20) |

**Priority decides for generated work** (confirmed 2026-12-22). The user: "Things like
fixes taking prio over goal work is intended, the priority for generated tasks will
decide the prio". Asked whether a minor P3 finding under 30 min should wait behind P1
goal work: "Priority decides". Two rules follow:

- A generated row is never in band 1 for being small (confirmed). A failing signal and a `high` or
  `critical` security finding still outrank, whoever found them. Fixes that are not
  generated keep their rules.
- There is no filler band (confirmed 2026-12-22, with the signoff; F4-J20). It sorted every generated row last, so a P1 finding would have
  waited behind P3 goal work, and the origin would have decided instead of the priority.
  This replaces J19 and J33. A generator emits P3 unless its config says otherwise, so by
  default its rows still come after P1 and P2 work.

*Generated* means that the row has the source `generator`, or was split off from a
generated row (**judgment**, F4-J20). Without the second part, a follow-up of a small
finding would outrank goal work.

- **Milestone position** is the goal's place in the sequence. In band 2 a
  maintenance row takes the active milestone's position (confirmed, J36). Once every milestone is
  `done`, that is the place behind the last one. Bands 0 and 1 ignore this key.
- **Goal not started** is true when no task of the row's goal was ever launched,
  so work on a goal that is under way sorts first. A launch counts whatever became of it. It is false for a row with no
  goal (confirmed, J38). A generated row with no goal is the exception: for it the key is
  true (**judgment**, F4-J20). Such a row then competes by age with goals of its priority
  that have not started. Otherwise the daily findings at P3 would all go ahead of a P3 goal
  that has not started, and could keep it waiting without limit.
- **Which sources are what** (settled with
  [flow 11 §11](flow-11-generators-goals.md#11-event-catalogue)). Of the
  sources, only `generator` makes a row generated. The sources `planner`, `ingest`, `fault`,
  `surgery`, `decision`, `revert` and `steer` do not. A `release-red` row is a
  failing signal, so it is in band 1.
- **`created_seq`** is the sequence number of the event that created the row or
  job, so a relaunched row keeps its age (**judgment**, F4-J5).
- **`id`** decides only between candidates with one `created_seq`: a row and the jobs that
  take its position (below). The row comes first, then the jobs by number (**judgment**,
  F4-J26).
- **Overlap and the area cap** are key 6 of §1.2. They are gates (§4), not sort
  keys, because they compare a row with running work.
- **The tie-break "product and alert work first"** (§1.2, key 4) is not applied.
  No structured field says which row is product work, and the core does not read
  text to find out (**judgment**, F4-J5).

**Outranking.** The core computes membership when it sorts, from the row's
source, area, severity and class. It stores no separate mark, so a changed class
median takes effect at once (**judgment**, F4-J5). *Small* means a one-area row
that is not generated and whose class has at least 5 runs with a median under
`small_task_min`, 30 min (confirmed). A run counts when its result was applied, and the class keeps its
last 20. A run that died early says nothing about size (**judgment**, F4-J5). Neither do the runs
of an `unstick`, which mend work that another run did (**judgment**, F4-J66). A checkpoint
is not a run of its own: its time is added to the run that finishes the job (**judgment**,
F4-J25). Without that time a class of long tasks could look small, since the last run after
a checkpoint can be short. The median of an even number of runs is the lower of the two in the
middle, and one of exactly 30 min is not small (**judgment**, F4-J66).

**A stream of small work can keep the rest waiting** (**judgment**, F4-J68). Band 1 goes before
band 2 whatever the priorities, so a P3 row of small work goes before a P1 row of the rest. While
such rows keep coming, a P1 row of band 2 gets only what they leave. The order has no rule against
it, and adds none. Two gates limit it:

- The area cap leaves one area at most 2 running rows in a repo. A stream in one area cannot fill
  hosts with more slots than that. Streams in several areas can.
- Slow mode has 2 starts in 30 min for each pool, and small work can take both.

A person can do this:

- Raise the row that waits to P0 with `core task set-priority`. It then goes before all small work,
  and the pace does not hold it either. When it waits for the files or the place of a row that has
  begun, that row and its review go as P0 work too (F4-J64). P1 is not enough.
- Hold the small work with `core stop set --scope task-class=<kind>:<area>:<tag,tag>` or
  `--scope area=<area>`. Only the user may.
- Drop the small rows that nobody needs.

To lower the small rows to P3 changes only their order among themselves.

**Jobs without a row** (**judgment**, F4-J1). An investigator in `deaths` mode takes
its task's sort position, and the exemptions of a repair when its task is a fix row (**judgment**, F5-J140). A `review` job takes that of the row whose attempt pushed
the head: the band, the priority and the age. It has that row's exemptions too (§4). For a head that a
fixer row pushed, that is the fixer row, also when it has ended (**judgment**, F4-J81). `core status`
shows that priority. Such a job never stands behind the position of the active milestone, also when the goal of its row
moved to a later one: it finishes work that is there, and other rows can wait for the files of its row (**judgment**, F4-J106). A fix row does not either. A review whose row has ended or lost the PR has its own priority, P1 when it has
none, and its own age (**judgment**, F4-J69). Every other one sorts in band 2 at the active
milestone's position, with the priority that its own flow sets: a decision drafter is P1
or P2 (F2-J3), and the job of a generator run has its generator's priority. That is P3 for
the quality review and P2 for the planner's `survey`. A job for which no flow sets a priority
is P1, because goal work or a decision waits on its result. The planner's `decompose` and
`replan` jobs are P1 too: the goal rule starts them, not a generator run.

**Raising a row.** `core task set-priority <task> <P0–P3>` records
`task.priority_changed`, and the row sorts by its new priority in the next pass
(the command **judgment**, F4-J6). It lowers a row too. The driver and the user may use it, and it
takes every row that has not ended (**judgment**, F4-J65):

| the row | what the new priority does |
|---|---|
| `queued` | it takes the new place in this pass. Raised to P0 it passes the pacing line, and lowered from P0 it waits for the line again |
| `running`, with a live attempt | the run goes on. The reviews of its PR and the next launch go by the new priority. So do the follow-ups that its result makes |
| `running`, at its PR | a review that waits takes the new place in this pass, unless a fixer row pushed the head: that one goes by the priority of the fixer row (F4-J81). One that runs goes on |
| `paused` or `blocked` | a review that waits takes the new place in this pass. The next launch of the row goes by the new priority |

A start that slow mode has counted stays counted. Follow-ups that exist keep their priority.

**The experiment's row-source ladder is gone** (confirmed, F4-Q7 A). Rows are
created when their events arrive, and this order alone decides launches.

## 4. The gates

The core checks each candidate in queue order. The first gate that refuses is
the binding.

| # | gate | refuses when | P0 fixer | label |
|---|---|---|---|---|
| 1 | STOP | a hard STOP is on, or a scoped STOP names one of the row's required tags, its area or its task class | **not exempt** from a hard one (F4-J86) and one with the scope `repairs` (F4-J84), exempt from each other scope | hard: confirmed 2026-12-25; scoped: confirmed (round 3) |
| 2 | usage | the pool is in `stop` or `stale` | **not exempt** | confirmed (Q5; the hard fail of 2026-12-20) |
| 3 | judge | the pool is in `judge` and the job's tier is `frontier` | no fixer is `frontier` | verified effect; scope **judgment** (F4-J12) |
| 4 | pace | the candidate is not P0 and the pool is over its line (§5) | exempt | confirmed (F4-Q5 A); the line **judgment** (F4-J9) |
| 5 | overlap | a holder in the same repo has the same file | exempt | verified (`44b8ac66f`), confirmed (F4-Q6 A) |
| 6 | area cap | FILL_AREA_CAP (2) rows of the area are running in the repo | exempt | verified (T-3628), confirmed (F4-Q6 A) |
| 7 | host | no host qualifies (`runtime`), or none has room (`reservation`) | **not exempt** | confirmed (J56); rule in [flow 5 §2.1](flow-05-jobs-and-runtimes.md#21-placement) |

**P0 fixer** means a row with `fix_of`, which includes a `red`-mode investigator
(**judgment**, F4-J7). The review of a head that such a row pushed has the same exemptions (§3), and
the two are the *repairs*. They go by `fix_of` and not by the priority: a fixer row that a person
lowers takes a later place in the order and keeps them (**judgment**, F4-J83). So only these hold a
repair: a waiting filter, a hard STOP, a STOP with the scope `repairs`, the pool in `stop` or `stale`, a
host with no free slot, and a host with no room. Any other P0 row sorts first and may use the reserve, but
STOP, overlap and the area cap apply to it. So nobody can pass a STOP by marking
a task P0. Whether every P0 row should have the reserve is
[open question 4](#open-questions).

**A hard STOP holds every launch** (confirmed 2026-12-25, F4-J86). Nothing passes it: no row, no
repair, no review, no other job without a row, and no `unstick`. A run that is live goes on until it
ends. No run follows it: its relaunch, and the next run after a handover, wait as every launch does. The
STOP holds launches and nothing else, so tasks, fixer rows and reviews are still created under it, and
they wait. After its end they go on by themselves. A fixer row reads its PR again before each launch, so
it starts only when the PR still needs it ([flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red)).

**STOP** (**judgment** for the mechanics, F4-J8). A STOP on a host tag also
takes every host with that tag out of placement, even for a row that does not
require the tag, because its purpose is to free that host. A repair goes to such a host only when no
other host can take it now (**judgment**, F4-J80). So the only host with a tag still takes the repair
that requires the tag, and the other repairs leave the host alone while they can. A STOP blocks new
attempts only. Running attempts, merges and closes continue, and new rows are
still accepted (confirmed). Only the user sets or clears one, and the core refuses it from
the driver's token (confirmed, G36). Asked whether the driver may, the user said on
2026-12-22: "I mean, it could... but its goal is to build it not destroy it so stopping it
would go against the core objective". This flow reads that as "keep the refusal"
(**judgment**, F4-J21). A driver that wants a STOP asks the user.

**The commands** (**judgment**, F4-J46 and F4-J47). `core stop set` and `core stop clear`
([§10](#10-ui-view)) take one scope each.

- **The scopes** (**judgment**, F4-J54):

  | scope | holds |
  |---|---|
  | `hard` | every launch, repairs included (F4-J86) |
  | `landing` | arming and merging, repaired pull requests included (J96, [flow 6 §5](flow-06-landing.md#5-arming-and-the-merge-queue)). It holds no launch |
  | `repairs` | the repairs alone, while other work goes on (F4-J84): the core starts no fix round, and launches no fixer row and no `unstick` of one. The review of a head that a fixer row pushed goes on, and so does the `unstick` of any other row |
  | `host-tag=<tag>` | every host with the tag, for every launch, and the rows that require the tag. A repair goes there when no other host takes it (F4-J80) |
  | `area=<area>` | the rows of the area, in every repo, but no repair |
  | `task-class=<kind>:<area>:<tag,tag>` | the rows with this kind, this area and exactly these tags, but no repair. `worker::` is a worker with no area and no tags |

  - Spaces around a value are left out, as `core task add` does with an area. Upper and lower case
    differ.
  - The core refuses a scope with no value, a class without its two `:`, an empty tag, and a kind
    that `core task add` does not take. A class can have a `:` in its area, and none in a tag.
  - A tag or an area that nothing has is taken, because a host or a task with it can come. The
    answer then says that nothing has it now, so a typing error shows.
  - Each value is a scope of its own: `area=ui` and `area=core` are two STOPs.
- **Who may** is decided by the token. The config of the core gives each operator token an
  actor, `user` or `driver`, and the event records it. On a local instance both tokens are
  files that the same OS user can read, so the refusal stops a driver that follows its rules
  and is no wall (as in [flow 6 §3.2](flow-06-landing.md#32-who-can-post-the-review-status-mwe)).
  A core with no token of the user takes no STOP from anybody.
- **The end** is a time from now (`45m`, `2h`, `3d`) of at most 90 days, or a time with its offset
  (`2026-12-24T18:00+01:00`, also with seconds). The limit keeps a typing error from making a STOP
  with no real end. A date that the user writes out has none. A time without an offset is refused, because it would be read
  as UTC. A time from now counts from the first call of the key, by the core's clock, so a retry
  does not move it. The event holds the end as a time.
- **A second `set`** on a scope that is on replaces its end and its reason. The scope counts as
  stopped since the first of them.
- **A `clear`** of a scope with no STOP on is refused, and records nothing. A STOP whose end has
  passed is not on.
- **A retry** under the same key records nothing and returns the first answer, also after the
  end of the STOP. It then says that the STOP is not on any more. A retried `clear` names a newer
  STOP of the scope that is on.

**Two STOPs on one row** (**judgment**, F4-J55). The binding names the one that ends last, because
the row waits until then. Of two with one end it is the first in the order of the table above. So the
end of the other one changes nothing and records nothing. When the named one is cleared, or gets an
earlier end, the binding goes to the next, with one `queue.held`.

**A STOP on a host tag at the host gate** (**judgment**, F4-J27). If a host would qualify
but for such a STOP, and no other host qualifies, the binding is `stop` with that tag and
not `runtime`. `runtime` would send the reader to the wrong cause.

- **The same holds when other hosts qualify and none has room, and the stopped one has room**
  (**judgment**, F4-J56). `reservation` would say that no host has the room, and one has. When the
  stopped host has no room either, the binding is `reservation`: the row would wait without the STOP too.
- A host is out until the last of the STOPs on its tags ends, and one host is enough for the row. So
  of several stopped hosts the binding names the STOP whose end frees the first. Hosts without room
  do not count for that while a stopped one has room.

**A review** (**judgment**, F4-J58) has no area, requires no tag and is no task. So a STOP on an area
or a class never holds one, and the finished work of the area lands. A STOP on a host tag keeps
reviews off the host as it keeps workers off it, because its purpose is to free the host
([flow 5 §2.1](flow-05-jobs-and-runtimes.md#21-placement)). The review goes to another host, or waits
with the binding `stop`. A head whose row has an `unstick` that a STOP holds gets no review meanwhile,
as under a hard STOP ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe)).

**A drafter** ([flow 2 §4](flow-02-decisions.md#4-drafting)) is held in the same way: by a hard STOP and a
STOP on a host tag, and by no STOP on an area, a class or the landing. It repairs nothing, so usage and pace
hold it too. It is a candidate with the priority of its decision, P1 while a row that has not ended needs it, else P2.
The judge of a draft ([flow 2 §5](flow-02-decisions.md#the-judging-pass)) is held in the same way and has the
same priority.

**The pace holds a review as it holds its row** (**judgment**, F4-J59). A review is a candidate
(§1), and over the line nothing launches that is not P0 (§5, confirmed). So the review of a P0 row
passes, by the exemptions of its row (§3), and any other one waits, unless a P0 row waits for it
(F4-J64, below). It is also one of the 2 starts of slow mode. A finished head can therefore wait for
its review until the line has risen.

**What a P0 row waits for goes as P0 work** (**judgment**, F4-J64). P0 runs up to the stop at 90 %
(§5, confirmed). A finished P2 row keeps its files and its place while the pace holds its review, and in
the week that can last for days. So the pace treats a review, a relaunch and an `unstick` of a row as
P0 work when both hold:

- a P0 row in the queue has the binding `overlap`, `area-cap` or `deps`, and that binding names the row;
- the row has begun: a run of it has started, now or before. So a row with an open PR has begun, and so
  has a row that lost its run and is back in the queue. A rejected attempt ran nothing.

- **A row that has not begun stays paced**, also when a P0 row has a dep on it. It would be new work
  that is not P0 over the line, which is what the user ruled out.
- **The binding decides.** A P0 row that waits for a STOP, a backoff or a decision first lets nothing
  pass, because the end of the other row would not start it. Nor does a P0 row whose milestone has not started, though
  `deps` is named before `milestone` (F4-J106).
- **It goes on through rows that have begun.** When the named row waits itself for a file or a place,
  the rows with those pass too.
- **It ends with the wait.** The core reads it from the board in each pass. A run that has started goes
  on, and its next attempt is paced again.
- **It can start more than the P0 row needs.** In a full area every holder that has begun passes, and
  one of them would free a place. The reviews of finished work pass also when no host fits the P0 row:
  its binding is still the wait for the row before it, and `unfittable` stands beside it.
- **It can be missing with two pools for a tier** (known gap). When the stop of the first pool holds the
  P0 row, its binding names that pool and no row, also when a file or a place is all that keeps it from
  the second pool. Then the pace holds that other row until its line has risen.
- **It has the place of P0 in the order too.** The review and the relaunch sort in band 0 (§3), behind
  the P0 rows, because the priority and the age of their row stay. In band 2 a stream of new P2 rows
  could keep the review of a P3 row waiting, and the P0 row behind it, without end and without an
  alert. `core status` still shows the priority of the row.
- **It changes nothing else.** Such a start takes no start of slow mode, and `attempt.created` records
  that. The stop of the pool, a STOP and the host hold it as before.

**What a held row keeps.** A STOP blocks launches only. A row that it holds after a death keeps the
files of its open PR and, while it is `running`, its place in the area. So a row that the STOP does not
name can wait behind it (gates 5 and 6), and `core status` names the holder, whose own line names the
STOP. A row that the pace holds keeps the same, but it holds no P0 row back for long: the pace then lets
it finish (F4-J64).

**`core task unstick` passes the gates of a launch** (**judgment**, F4-J33). It is outside
the queue (J98), so no filter, no order, no overlap and no area cap applies to it, and the
core tries it before the queue. Gates 1 to 4 and 7 hold it as they hold a launch of its row:
every STOP that applies to the row, the pool, pacing for a row that is not P0, and the host.
The exemptions of a P0 fixer are the same: the pace does not hold the `unstick` of a fixer row, and of the
STOPs only a hard one and one with the scope `repairs` do. The `unstick` of the row that owns the pull request is no repair, and it ends the fixer row
([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J161). So under a STOP the pull request then
waits for its end.

- **A held `unstick` waits, and nothing is lost.** The recorded request stays with the row,
  also over a restart of the core. The core tries it again on every pass, so the driver
  gives the command once.
- **The driver sees why.** The core records `queue.held` for the row, with the gate's
  binding, for example `stop` with its scope and end. `core queue` lists held `unstick`
  requests above the rows, with the binding and since when. When a STOP holds it, the answer to the
  command says so: `unstuck T-3 as event 10: the area=ui STOP until <time> holds it back`. It does not
  say that the row waits until then, because another host can get room first (F4-J56).
- The wait ends with the launch. It also ends without one, and the core then records
  `task.unstick_cancelled` with the reason:
  - the row no longer needs the command, for example because its PR merged [S];
  - another option replaced the one that the row was for (F2-J164);
  - the surgery that the request names was closed, with any outcome (`surgery-closed`). That
    is also how the driver takes a request back
    ([flow 8 §7.1](flow-08-recovery.md#71-the-surgery-record-mwe)).
- It is not a candidate, so it counts neither for a dry queue nor for the idle reason. It
  does count for the alert `reservation-wait` (§6).

**Usage with several runtimes.** Gates 2 to 4 are read per (runtime, model)
choice of the job's tier. They bind only if no choice passes them. If every choice is
refused, the binding is that of the first choice in the user's order (**judgment**,
F4-J30). The MWE has one pool.

**`judge`** holds the jobs of the tier `frontier`. The one kind with that tier is
`research` ([flow 5 §1.1](flow-05-jobs-and-runtimes.md#11-job-and-job-kinds)). The gate was built
with it (**judgment**, F4-J29). It holds P0 rows and an `unstick` too, and it ends when the 5 h window
resets or a sample is under the line. Its binding is `usage` with the state `judge` (**judgment**,
F4-J100).

**Overlap** (**judgment** for the details, F4-J13):

- A holder is a row that is not terminal, and that is `running` or has an open PR.
  It holds the literal file paths of its footprint and the files its open PR
  touches, the old path of a renamed file included. When the PR's files are unknown
  ([flow 6 §1](flow-06-landing.md#1-objects), F6-J22), it holds every file of its repo,
  because the PR may change any of them. A `done` or `dropped` row holds nothing.
  Without that limit, the PR of a redesigned task would hold the follow-ups
  that replace it. The core closes such a
  PR ([flow 6 §7](flow-06-landing.md#7-done-semantics)).
- A glob such as `src/**` holds nothing and is held by nothing. Matching globs
  would bring back the coarse groups that the user rejected on 2026-12-01, when
  one big row held 85 rows behind 3 launches (verified). A glob row is covered
  once its PR shows its real files.
- **A PR that the core still opens counts as open** (**judgment**, F4-J49), and nobody
  knows its files yet. So it holds every file of the repo, and so does
  one that no poll has shown.
  - The pass that takes the result of a run also frees its slot. Without this rule the next row
    launches in that pass, and the files of the PR come too late for it.
  - The hold ends with the first poll that lists the files. Until then each row of the repo that
    names a file waits, and records one `queue.held` for the hold and one for its end.
  - A push to a PR that is open keeps the files that the PR showed last, until the next poll.
  - When the core gives up opening the PR, the row holds only the files that it names. The PR
    cannot appear before somebody retries, and one PR would stop its repo until then.
- **A row whose PR somebody merged into another branch** holds no file and no place in its area while it
  waits for a person ([flow 6 §7](flow-06-landing.md#7-done-semantics), F6-J186). Nothing of it is on its way to the
  integration branch, and nobody knows when he decides. The run of his `unstick` holds both again. An `unstick` waits
  at neither gate (J98), so that run can work beside a row that took the file meanwhile.
- **A PR whose files stay unknown** holds its repo until it merges or is closed. GitHub never
  lists the files of a PR that changes more than 3,000, and reads can keep failing. After 15 min
  the alert `pr-files-unknown` says so, while a row waits for it (§6, F4-J52).
- **A PR that somebody closed and opened again holds nothing.** The row lost it at the close, and
  no rule links it again (F4-J45).
- A row that has an open PR of its own is never held by overlap. Two such rows
  could otherwise wait on each other for ever.
- **No circle** (**judgment**, F4-J50). A row that waits for a file holds none: it is not
  `running` and has no open PR. So its holder never waits for a file, and the area cap counts only
  `running` rows. While no row is `running`, a row waits at these two gates only for a file of a
  row that is in backoff, that another gate or filter holds, or that is `blocked` or `paused`
  with an open PR.
  - The end of a backoff needs nobody. A blocked row needs the driver. The row behind it
    has no alert of its own, as behind a row that waits (F4-J43): `core status` names the
    holder. If nothing runs, `idle` comes after 2 h, also when other open rows have an end
    ahead, such as that of a STOP on their area (§6).
- Jobs that write no branch neither hold nor are held (verified: read-only rows
  are exempt).
- Files are compared within one repo, since one path in two repos is two files
  (**judgment**, F4-J28). A path is literal when it has none of `*`, `?`, `[` and `{`. With
  several shared files the binding names the first path in sort order, and of its holders
  the lowest task id. A holder with unknown files shares every literal path of the waiting
  row, so the same rule names the path. A row with globs only is held by nothing, and by such
  a holder neither. Paths are compared as text, and
  upper and lower case differ, as in git.
- **A path is written as git writes it** (**judgment**, F4-J53), because another spelling would
  hold nobody and wait for nobody. `core task add` refuses a path that is empty, has spaces around
  it, a drive letter, a `\`, a `/` at its start or end, or a part that is empty, `.` or `..`. The
  same holds for a line break or another control character, and the refusal quotes that path. The
  refusal gives the right path, and `src/**` for `src/`. It gives none for a path outside the repo,
  and none for one with a drive letter or with a `\` before a bracket, which can be an escape. In a
  follow-up of a result the core writes the path right itself, because the worker is gone. It leaves
  out one that is empty or outside the repo, and one with a drive letter or with a `\` before a
  bracket. It keeps one with a control character. A refusal shows 80 characters of a path. It gives a
  right path of at most 120 characters, and for a longer one it only says to write it as git does.
- **Known gap:** a real file name with brackets, such as `app/[id]/page.tsx`, counts as a glob. It
  holds nothing before the PR shows it, and a row that names it waits for nobody.
- `core status` says `waits for T-1, which may change src/a.rs` when T-1 names the file or its PR
  changes it. When only the unknown files of the PR hold the row, it says `waits until GitHub
  shows which files the pull request of T-1 changes`. The binding stores which of the two it is
  (`files_unknown`), and one is another reason than the other.

**Area cap** (**judgment** for the count, F4-J14). The count takes every
`running` row of the area, including one that waits on its PR, because the cap
was made for concurrent landings (T-3628). A fixer row is not counted: the row
it fixes already is. The binding names the rows that run, and `core status` shows them. Which
ones they are is a number in the sense of F4-J34. The count is per repo, because each repo lands on its own, and a row
without an area is exempt (**judgment**, F4-J28). A STOP on an area holds that area in every
repo.

**Not in the MWE:** PR back-pressure, 25 open PRs or 5 conflicts, is [v1]
(confirmed, F4-Q6 A). Merge-queue depth is never a gate, a red integration
branch holds no other work, and there is no count cap or batch cap (verified,
[flow 1 §8](flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic)).

**Relaunches** are launches (**judgment**, F4-J11). An attempt that is running
when a pool stops is carried to its end. If it dies, its relaunch is a new
attempt and passes the same gates. This is what the skeleton does.

## 5. Usage pacing

**What is confirmed.** Non-P0 work paces against 80 % on both windows, and P0
runs to the stop at 90 % (G1). Over the line nothing non-P0 launches. Over 85 %
of the line, launches are slow (§1.14). The MWE applies both (F4-Q5 A).

**What the user added** (2026-12-22): "burn rate pacing does not mean a 5h window
has 20% per hour, just that starvation should be avoided". The glossary's rule,
used % divided by the elapsed share of the window, is an even hourly quota: 30 %
used after one hour projects to 150 % and stops everything. So this flow keeps
the effects and changes the line (**judgment**, F4-J9):

`line = burst + (80 − burst) × elapsed share of the window`

| window | `burst` | line at the start | at half the window | at the end |
|---|---|---|---|---|
| 5 h | 40 % | 40 % | 60 % | 80 % |
| 7 d | 20 % | 20 % | 50 % | 80 % |

- `used ≥ line` in either window: mode `hold`. No non-P0 attempt starts.
- `used ≥ 85 % of the line` in either window: mode `slow`.
- Otherwise there is no limit from pacing.
- If both windows are over, the stricter mode applies and its window is named. With equal
  modes that is the window that leaves the mode last, because its end is the one that counts, as for
  two STOPs (F4-J55). A window with no known reset comes last of all, and at the same end the 5 h window
  is named (**judgment**, F4-J31).

The factory may spend a large part of a fresh window at once, and it cannot
spend the whole window early. The 80 % ceiling needs no rule of its own, since it
is the end of the line. The week gets the smaller burst because running dry there
costs days: the three weekly blackouts lasted 78.5 h, 80.1 h and 103 h
(verified, §1.14).

**Check against the incidents** (verified numbers). On 2026-11-17 the 5 h window
was 66 % used at 40 % elapsed. The line there is 56 %, so launches hold. On
2026-12-05 the weekly limit hit at 56 % of the week. The line there is 53.6 %,
so launches would have held well before.

**Slow mode** allows 2 non-P0 attempts per pool in any 30 min (**judgment**,
F4-J10). The experiment allowed 2 rows a pass (`PACE_SLOW_ROWS`), and a pass came
about every 30 min (verified). The core passes on every input, so "2 a pass"
would limit nothing. The start of a non-P0 `unstick` is one of the 2. An attempt that the
daemon rejected does not count, because it ran nothing (**judgment**, F4-J31).

- **Which starts count** (**judgment**, F4-J63). Every start on the pool in the last 30 min, also
  one from before the mode was `slow`. A start counts from its dispatch, and `attempt.created` says in
  `paced` whether it does: not for P0 work, and not for work that a P0 row waited for at that moment
  (F4-J64). The fold keeps them from that event and from `attempt.rejected`, so a
  restart of the core and a replay count the same ones.

**When the next start can come** (**judgment**, F4-J60). The line rises with time, so a wait ends
without a new sample. The binding names that time, `core status` shows it, and the core wakes up at
it. It is the first moment at which the pool admits a start if nothing more is used:

- at the line, when the line is over the use, in both windows, or when the window resets;
- in slow mode, when the older of the last 2 starts is 30 min ago, or when 85 % of the line is over
  the use, whichever is first.

Another sample moves it. It has no time when a window at its line has no known reset. The line is
rounded down to 0.01 %.

**Edges.** The elapsed share comes from `resets_at` and `tick.clock`. With no
`resets_at` the share is 0, the strictest line. A window whose reset has passed
holds nothing: not in pacing, and not as `stop` or `judge` (for `judge` **judgment**,
F4-J29). A reset that is further away than the window is long gives the share 0 too: the core
takes it as a whole window from the sample on (**judgment**, F5-J93). The clock of
the core never goes back (J47), so neither does a line. A pool with no fresh sample is `stale`, and
gate 2 holds the row before the pace does.

**What pacing cannot see.** A sample is up to 20 min old, and a launch costs
usage only later. Many launches on one sample can overshoot the line. The host
reservations bound how many, and the 10 % between 80 % and 90 % absorbs the rest.

The burst values are part of the `usage` knob, so they are user-only (confirmed
for `usage`, G36). Whether they are right is [open question 1](#open-questions).

## 6. The pass, the fill mandate and dry queues

1. The input and `tick.clock` are folded (J47). Every rule that frees capacity
   or settles a row runs before the launch rule ([S], `RULES` order).
2. The core walks the queue and launches the first candidate that passes every
   gate, with the transaction of
   [flow 5 §2.2](flow-05-jobs-and-runtimes.md#22-the-dispatch-transaction). It
   then recomputes the queue and walks again until nothing launches ([S],
   `settle`). A job created earlier needs no second `job.created`.
3. For every waiting or held row and job, and every held `unstick` (§4), the core
   records `queue.held` if its binding changed.
4. The core computes the idle reason and records `fill.stopped` if it changed.
5. The alert rules run.

**Recorded on change** (**judgment**, F4-J15; the user chose to record the
binding, F4-Q3 A). A pass runs on every heartbeat, so an event per pass would
bury the log. A binding has changed when its kind or its subject differs, such
as another pool, holder or decision. A changed number is not a change. The event
keeps the numbers of its moment, and the UI computes the current ones. The state of a pool,
the window and the mode of pacing belong to the subject. An end, a reset time, a size and a
percentage are numbers (**judgment**, F4-J34).

- The runtime and the tags of `runtime`, and the tags of `reservation`, belong to the subject
  (**judgment**, F4-J35). Another runtime in the config is another reason.
- A pool in `stop` opens at the last of its resets. That one is the reset time of the
  binding. If a window at the stop line has no reset time, the binding has none (**judgment**,
  F4-J35).
- A held `unstick` and the row in the queue are two waits (**judgment**, F4-J35). A row whose
  `unstick` is cancelled and that then waits in the queue gets a new `queue.held`, also for
  the same reason.

**How many events that is** (**judgment**, F4-J36). A pass records at most one `queue.held`
for each waiting row or job, and none when nothing changed. A gate that every row meets, such
as a pool or a full host, changes the reason of all of them at once. With 1,000 rows at that
gate, one change is 1,000 events in one batch. A row that a filter holds does not see the
gate. What bounds the number of changes is the facts behind the gate: a pool changes with a
usage sample, a reset or 20 min without a sample, and a host changes when an attempt starts
or ends, with a heartbeat, or after 30 s of silence. A slot that frees up and is filled in the
same pass changes nothing, because the core records after the walk.

- **A row that waits on the pace for hours** records one event when the wait starts, and one when the
  mode or the window that is named changes. A sample that only changes the percentages records
  nothing, and neither does the line as it rises within one mode. Between two samples the mode can
  only fall from `hold` to `slow`. So the pace gives a waiting row at most two events for each sample,
  one with the sample and one when the line passes the use.
- **A restart of the core repeats nothing.** The binding is in the state, and the state comes
  back with it. No host is registered until its daemon connects again. A row that waited for
  room (`reservation`) is therefore bound by `runtime` in between, and both changes are
  recorded.
- **The first pass of a core that records bindings** records one event for each row that
  waits.
- **Two cases that unit 18 has to weigh.** With 1,000 rows that wait for room, a host that
  goes silent gives 1,000 events, and its return gives 1,000 more. With large rows that wait
  for room (`reservation`), a small job that takes the last slot changes them all to
  `runtime`, and the end of that job changes them all back.
- **The limit.** A pass may make 10,000 decisions, and every decision of the pass counts, not
  only `queue.held`. Only the alert on a default that the pass took back comes on top (F2-J94). So fewer than 10,000 waiting rows can reach it:
  - *An alert per row.* When a host registers with too little room for the rows, each row gets
    `queue.held` and the alert `unfittable`. About 5,000 rows reach the limit. An alert
    `reservation-wait` on each row does the same: when a shared fact then takes those rows to
    another gate, each one gets `queue.held` and an `alert.cleared`.
  - *Edges that move.* Each row gets one `task.dep_changed` for each step of the chain, and one
    `queue.held`. Measured with 1,700 rows behind one task that ends as a duplicate: 3,407
    decisions when the original has no successor, and 8,507 when three more follow it. With four
    more the pass does not settle.
  - *Edges that are lost.* Each lost edge is one alert `dep-dropped`. Measured with 1,700 rows
    that lose their edges in one pass: four edges a row give 8,500 decisions, and five do not
    settle.
- **What happens over the limit.** A tick over it stops the core (J131). An input over it is
  refused (J124): `input.refused` takes its place, and the core runs on without what the input
  said. A refused result leaves its task `running`, and the same result sent again is a duplicate
  and not a second try. A refused `core.booted` leaves the core without the config of that boot
  (read from the code, not run). When the pass of the refusal is over the limit too, the core
  stops. The first boot of this version with more than 10,000 waiting rows does that, because the
  refusal has to record the same reasons. Unit 18 of the build plan has the limit in its scope.

**The idle reason** is one of the four facts of
[§1.2](../05-glossary.md#12-launch_queue) (verified, T-3316):

| `idle_reason` | from | cites |
|---|---|---|
| `stop` | binding `stop` | the scope and the end |
| `usage` | binding `usage` | the pool, its state, the reset time |
| `limit` | binding `usage` with `judge`, and the bindings `pace`, `overlap`, `area-cap`, `runtime`, `reservation` | the binding and its number |
| `shortage` | a dry queue | how many rows wait and on what; which generator runs, or when each may run next |

If candidates are held by different bindings, the reason is the kind of binding that
holds the most, and ties go to the earlier gate. The event cites it as it binds the first
candidate of that kind in the total order (**judgment**, F4-J67). The event carries
all the counts. No
value exists for a cap the factory invents (verified, the idle night of
2026-10-26). The core computes the reason afresh on every pass, so it cannot go
stale as the prose line of 11-24 did.

**When the pass records another one** (**judgment**, F4-J37). It does when the kind or the subject of
the cited binding differs, as for a row (F4-J15, F4-J34), or when a shortage begins or ends.
The counts are numbers.

- **The start is a shortage.** A factory that never recorded a reason has nothing to launch.
  So the first boot of an empty factory records nothing.
- **How many events that is.** A pass records at most one `fill.stopped`, whatever the number of
  rows. The reason follows from the bindings of the candidates. So it can change only in a pass
  in which a row or job begins to wait, launches, ends, or changes its binding. A gate that
  flips gives one event for each flip.
- **A restart of the core repeats nothing**, because the reason is in the state. Where the
  restart changes the binding of a row (F4-J36), it can change the reason too.

**Seven alerts** (F4-Q3 A and F4-Q4 A, confirmed; the conditions **judgment**, F4-J16,
F4-J17 and F4-J32; `dep-dropped` **judgment**, F4-J19; `dep-later-milestone` **judgment**,
F4-J22; `pr-files-unknown` **judgment**, F4-J52; `duplicates-dropped` **judgment**, F4-J107). Each but the last
clears when its condition ends (J109), and the last one when a pull request with the work merges.

| alert | condition | meaning |
|---|---|---|
| `fill-violation` | after a settled pass, a candidate has no binding | a defect in the core. The check is written apart from the launch walk, so it can catch the walk |
| `idle` | for IDLE_REASON_STALE_H (2 h) no attempt has been live and the factory has not gone on by itself, whatever the `idle_reason` was. It goes on by itself while the core knows an end: something waits for the end of a hard STOP or for the known reset of its pool, or every open row has an end ahead (F4-J32, F4-J57, below) | the factory needs input, for example goals or an answer |
| `reservation-wait` | a candidate or a held `unstick` is bound by `reservation`, and first was RESERVATION_WAIT_ALERT_H (3 h) ago in the same wait at the host gate (F4-J38) | smaller rows keep taking its room |
| `dep-dropped` | an unstarted row waits on a `done` edge to a dropped task or to a row of a replaced ruling with no successor, or to a task whose successors go round (§2) | the driver removes the edge or drops the row |
| `dep-later-milestone` | an unstarted row keeps a milestone and depends on an unstarted row of a later one (§2) | neither can launch: the ways out are in §2 |
| `duplicates-dropped` | a task is dropped to which the work of rows went that ended as duplicates, or a row ends as a duplicate of a task that was dropped (§2) | the driver adds the task again with `core task add` when it still matters, and the alert has the whole command. One occurrence, so the alert stays until a pull request of a task that had the work merges |
| `pr-files-unknown` | nobody has known the files of an open PR for 15 min, and a candidate of the repo names a file (F4-J52) | the overlap gate holds the repo. The driver drops the row, which closes the PR, or waits until it merges. A `running` row takes no drop, and there only a close on GitHub helps |

The 3 h is the wall-clock cap of a worker (J89). Every run that was live when the
wait began has ended by then, so a longer wait shows that later launches took
the room. The core does nothing else about it: backfill stays pure (confirmed,
F4-Q4 A). A row that no host could ever fit has its own alert, `unfittable` [S].

**From when the two spans count** (**judgment**, F4-J38). `queue.held` and `fill.stopped` carry
no time. The state takes it from the `tick.clock` of their pass, so it is there for every log that
has the events.

*The 2 h of `idle`*:

- **They start when the factory last went on by itself** (**judgment**, F4-J57), or when the last run
  ended. Each `tick.clock` and each `core.booted` that finds nothing live and an end ahead moves the
  start to its time. So the end of a STOP, the reset of a pool, the end of a backoff and the next start
  that the pace allows (F4-J62) each give 2 h: after a reset the probe has that time to bring a sample.
- **Another `idle_reason` or binding does not start them again.** Otherwise a host that misses its lease
  every 100 min could keep the alert away for ever, because the reason goes from `stop` to `limit` and
  back. The alert names the reason, so while it stands another reason clears it and raises it anew. The
  time in it stays. Another binding with the same reason changes nothing.
- **An empty factory does not go on by itself.** A row that comes after 1 h and finds no host brings
  `idle` 1 h later.
- **The end ahead is the current one**, not the one of the event. An end that becomes known later
  clears the alert. It can also be the end of what holds an `unstick`.
- **Every open row needs an end ahead** (**judgment**, F4-J57). Nothing runs when the core asks, so
  an open row that waits for nothing that the core knows waits for somebody. The binding of the pass
  does not show it, and a row that is blocked or at its pull request is in no queue. So `idle` stays
  away only when each open row, and each job of no row, has an end ahead:
  - **A `queued` row, or one whose `unstick` waits**, has the end of what holds it:
    - a STOP, a backoff, or a usage hold with a known reset ends by itself. So does a hold of the pace
      when the next start that it allows is known (F4-J62);
    - `overlap` ends with the wait of the row that holds the file, and `area-cap` with that of one row that
      is `running` in the area at that moment. The binding on record can name rows that left it;
    - `deps` ends when each open task that it names has an end ahead. A task that ended without the work
      gives none;
    - `repair` ends by itself while the checks of the PR run again, because the row ends after 2 h. Behind
      another repair it ends with the wait of that row. The other cases have none (F6-J174, F6-J176);
    - `milestone` ends after the last row of the current milestone, so it has an end ahead while that milestone has open rows
      and each of them has one (F4-J106). Without an open row the milestone waits for a person or for its release run,
      and nobody knows when that passes;
    - `needs`, `runtime` and `reservation` have none. A row that needs a decision which is not in force
      has none under any binding, because `deps` and a backoff come first and hide it (F4-J93).
  - **A row at its pull request** has one when a landing STOP alone keeps the green head from its merge.
    A head that the STOP still takes out of the queue has none until GitHub shows that it is out.
    It also has one when a review is all that the pull request still needs, and what holds the review
    ends by itself. A red or conflicting pull request, a check that never ends or a draft has none, unless
    a round starts for it once a STOP on the repairs ends (F4-J85).
  - **A `blocked` or `paused` row** has none.
  - Rows that wait for each other in a circle have none.
- **A hard STOP and a known reset of a pool are a wait of the whole factory** (F4-J57). One row or job
  that waits for such an end keeps `idle` away, whichever binding the pass cites and whichever STOP
  the row names (F4-J55). A hard STOP that no row waits for does not: when each row waits for something
  before it, its end starts nothing.
- **A factory whose open rows all wait for a STOP on a host tag, an area or a class is silent**
  (F4-J57): the user set that wait and its end. One other open row that waits for a person brings `idle`
  after 2 h. The alert names the `idle_reason`, which can be `stop`, and `core status` shows what holds
  each row.
- The time without a live attempt counts from the end of the last one, and from the first boot of
  a factory that never ran one. A time that the core was down counts, since nothing ran then
  either. It does not count when an end was ahead as the core went down: a STOP, a reset or a pace
  that ended meanwhile gives 2 h from the boot.

*The decisions in `idle`* (**judgment**, F4-J92). When tasks that have not started wait for decisions, the
alert names them with whose turn it is, after the `idle_reason`. It names the 10 oldest and counts the rest:
`nothing runs since 1797000000000: shortage; tasks wait for decision D-1 (the user's)`. It names also a
decision that a dep or a backoff still hides, and one that a blocked row needs. It leaves out an id that no
decision has, and what a `running` row needs. While other work
runs, no alert names a decision (F4-J43), and the row is no `fill-violation`, because it has its binding.

*The 3 h of `reservation-wait`*:

- **They start when the row first is bound by `reservation`.** A time at `runtime` before that does
  not count. A row that waits long for a slot in a busy factory gives no alert.
- **They go on while the row is bound by `runtime`**, for example while its host is `suspect`, or
  after a restart of the core until a host registers.
- **They go on while it is bound by `overlap` or `area-cap`** (**judgment**, F4-J51). Every PR that
  opens holds the files of its repo for a moment (F4-J49), and a place in an area comes and goes
  with each run. In a busy repo that would keep the alert away for ever. The alert can then
  come early for a row that waited long for a file.
  The detail of the alert says that this time counts.
- **They go on while it is bound by `pace` in slow mode** (**judgment**, F4-J61). Two smaller rows
  start in every 30 min then and can take the room each time. Over the line nothing starts that
  could take it, except P0 work, so a `hold` ends them.
- They end when the row launches, or when a filter or another gate binds it. So the time under a
  STOP never counts as time in which smaller rows took the room.
- **The alert is raised only while the row is bound by `reservation`.** Once raised, it stands
  through a time at those gates.
- A row that no host could ever fit can have both `unfittable` and `reservation-wait`.

*The 15 min of `pr-files-unknown`* (**judgment**, F4-J52):

- **They start when the row gets the PR, or with the first poll that loses a known list.** A new
  head and a poll that shows no files again do not start them again.
- **The alert is on the PR and names the time**, so it is raised once. Which rows wait is no part of
  it. It ends when a poll shows the files, when the PR merges or is closed, or when no candidate of
  the repo names a file.
- **A fixer row does not count**, because no file holds it (§4).
- **A candidate counts whichever gate binds it.** A STOP or a full pool that comes and goes would
  otherwise clear and raise the alert each time. A row that a filter holds does not count, and
  neither does one with an open PR of its own.
- **What it says to do.** A close on GitHub ends the hold, because the poll that finds the PR closed
  needs no list. A `running` task then runs again, and a `blocked` or `paused` one stays so. The
  task is often older than the rows that waited, so it can launch before them, and a new PR of the
  same size holds the repo again. After failed reads the core tries again by itself. A restart
  reads the list at once, but not while GitHub's rate limit is on: the new core then reads nothing
  before the reset
  ([flow 6 §6](flow-06-landing.md#6-reading-github-the-truth-the-cadence-the-rate-limit-s)). When the PR itself cannot be read, `pr-unreadable`
  stands beside it and says why.
- A PR that the core still opens has no such alert. `effect-failing` tells of that one.

**Known gap.** A row that is bound by `runtime` all the time, because other rows take every free
slot, gets no alert while something runs.

**What `fill-violation` reads** (**judgment**, F4-J39). It reads the state and not the queue of
the walk. Every `queued` row, every `unstick` and every active job with no task and no live
attempt must have a binding on record. If that binding is a filter, its fact must still
hold: the backoff has not ended, and the row still has an edge that is not met (§2) to one of
the tasks that it names. It does not test whether a gate still holds, because only the walk can
say that.

**Dry queue.** Flow 4 gives flow 11 one predicate, `queue_is_dry`, on the state
after step 2. Flow 11 decides which generator runs, with its interval between
dry runs, and appends that generator's `job.created`. The job is then a
candidate, so the queue is no longer dry and no second generator fires on the
same pass.

## 7. Transitions

| from → to | trigger | guard | label |
|---|---|---|---|
| waiting → candidate | a filter's condition ends (§2) | all filters pass | confirmed |
| waiting → waiting or candidate | the task behind a dep ends without finishing the work | the edge moves, is met or is removed (§2) | judgment (F4-J19) |
| candidate → launched | the walk (§6) | all gates pass | confirmed; the row goes `queued → running` ([flow 1 §2](flow-01-task-lifecycle.md#2-the-state-machine)) |
| candidate → held | a gate refuses | — | confirmed; the row stays `queued` |
| held → launched | a later pass | all gates pass | confirmed |
| candidate or held → waiting | a filter fails again, for example a suspended default | — | judgment (F4-J2) |

Waiting, candidate and held are computed. They are not task states.

## 8. Event catalogue

Inputs and decisions as in [flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue).

| event | type | producer | fields |
|---|---|---|---|
| `queue.held` | decision | core | `subject` (task or job without a task), `binding` with its fields (§1). A launch, a terminal state or `task.unstick_cancelled` ends it in the fold |
| `task.unstick_cancelled` | decision | core | `task_id`, `reason`: the condition that no longer holds, as text [S], or `surgery-closed` [MWE] (§4) |
| `fill.stopped` | decision | core | `idle_reason`, `binding` (what it cites, null for a `shortage`), `held` (count per gate), `waiting` (count per filter), `live_attempts` |
| `task.priority_changed` | input / decision | user, driver / core, for [flow 11 §4](flow-11-generators-goals.md#4-duplicates) | `task_id`, `from`, `to` |
| `task.dep_changed` | decision, or input for `remove-dep` | core / driver | `task_id`, `dep`, `to[]` (empty when the edge is removed), `cause`: `finished-by`, `duplicate`, `ruling-replaced`, `cycle`, `match-held` ([flow 11 §4](flow-11-generators-goals.md#4-duplicates)) or `removed` |
| `task.drop_requested` | input | user, driver ([open question 2](#open-questions)) | `task_id`, `reason`. The core answers with `task.state_changed` to `dropped`, and `job.finished` with `cancelled` for each active job of the row |
| `stop.set` / `stop.cleared` | input | user | `scope`, `until`, `reason` / `scope`. v1 has `scope` as `"hard"` or `"landing"`. v2 gains the scopes `host-tag`, `area` and `task-class`, each with its value, as `{"host-tag": "gpu"}`, and leaves the two old ones as they are. v3 gains `"repairs"` (F4-J84) |
| `alert.raised` / `alert.cleared` | decision | core | new kinds `fill-violation`, `idle`, `reservation-wait`, `dep-dropped`, `dep-later-milestone`, `duplicates-dropped`, `pr-files-unknown` |

`task.created` v2 has edges `{task_id, until}` in `deps[]` (§2). A stored v1 dep reads as a
`done` edge. The code has the causes `finished-by`, `duplicate`, `cycle` and `removed` of
`task.dep_changed`. Each other cause comes with the unit that needs it.

**Needed from other flows:**

- Flow 2: whether a decision is in force, also while it is `held`
  ([flow 2 §1.1](flow-02-decisions.md#11-decision)).
- Flow 5: `job.created` for a job without a task, before its first attempt, with
  an optional `subject` and `priority`
  ([flow 5 §1.1](flow-05-jobs-and-runtimes.md#11-job-and-job-kinds)). Built: `Work` in
  `fc-domain`.
- Flow 6: `changed_files` in `gh.pr_observed`, every path the PR touches or unknown, for the
  overlap gate ([flow 6 §1](flow-06-landing.md#1-objects)). Built.
- Flow 11: the milestone states
  ([§8.1](flow-11-generators-goals.md#81-states)), a row's source
  ([§11](flow-11-generators-goals.md#11-event-catalogue)), and the time at which
  each generator may next run
  ([§2](flow-11-generators-goals.md#2-when-a-generator-runs)). Whether a goal has
  started is computed from its tasks' attempts.

## 9. Refusals

1. **Launching a row or job that is not a candidate** — no code path except
   `unstick` (confirmed, flow 1 refusal 2; J98).
2. **Launching past a STOP that applies** — refused (confirmed). A hard one applies to every launch
   (F4-J86). A STOP on a host tag, an area or a class exempts P0 fixers, with the reviews of the heads
   that they pushed (F4-J7). An `unstick` is no exception (F4-J33).
3. **Launching on a pool in `stop` or `stale`, P0 included** — refused
   (confirmed, Q5 and 2026-12-20).
4. **Non-P0 work above the line, or any use of the reserve by it** — refused
   (confirmed, G1 and G5). An `unstick` is no exception (F4-J33).
5. **A P0 row that skips the reservation** — refused (confirmed, J56).
6. **Killing running work to make room for P0** — no code path (confirmed, J56).
7. **A held row that blocks the rows behind it** — no code path (confirmed,
   F4-Q4 A).
8. **A hold without a binding** — raises `fill-violation` (confirmed, F4-Q3 A).
9. **A count cap, a batch cap, or merge-queue depth as a gate** — no code path
   (verified, LL §1.2 and §1.4).
10. **Reading task text to order or hold a row** — no code path (confirmed, Q2).
11. **A row that waits on a dropped task with no alert** — no code path (F4-J19).
    **A `done` edge that is met by a row of a replaced ruling** has no code path either
    (F4-J19).
12. **A generated row that outranks goal work because it is small** — no code path
    (confirmed 2026-12-22; F4-J20).
13. **A STOP set or cleared with the driver's token** — refused (confirmed, G36;
    F4-J21).
14. **A `core task add` or `core goal edit` that makes a row wait for a later milestone than
    the one it keeps**: refused, except over a file. When the wait arises in another way, it raises
    `dep-later-milestone` (F4-J22). Both checks are built, and `core goal edit` is not.
15. **Removing an `ended` edge by command, or any edge of a row that is not unstarted**:
    refused (F4-J23).
16. **Dropping a row that is not unstarted by command, or any row without a reason**: refused. A
    row whose PR the core still opens is refused until that PR is there, and one whose lost PR is open
    again until that is closed (F4-J24, F4-J44, F4-J45). The one exception is a
    `running` row with no live attempt whose PR had a failed review of its current head and no verdict on it
    ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe), F6-J34).
17. **A STOP whose end has passed, or with a time from now of more than 90 days, or with no
    reason, or with a reason of more than 1000 characters, and the clear of a scope that is not
    stopped**: refused, and nothing is recorded (F4-J47).
18. **A STOP with an unknown scope, a scope without its value, a class that is not
    `<kind>:<area>:<tag,tag>`, a kind that no task has, or an empty tag**: refused with the way to
    write it (F4-J54).
19. **`core task set-priority` on an unknown or ended row, with the priority that the row has, or
    with anything but P0, P1, P2 or P3**: refused, and nothing is recorded (F4-J65).

## 10. UI view

Rendered from state (confirmed 2026-12-13). The layout is **judgment** (F4-J18).

| where | the user sees | the user can do |
|---|---|---|
| Queue (`core queue` in the MWE) | every waiting and queued row and job in order, with its band, its binding with current numbers, and how long it has been bound; above them the held `unstick` requests (F4-J33) | change a priority; remove a dep; drop a row |
| Header line | "N running, M ready but held, K not ready yet, 1 unstick held; held most often by <idle reason>" | — |
| Pool | used % against the line for both windows, the mode, and when the pool lets work that is not P0 start | — |
| Alerts | the five alerts of §6 | acknowledge |

**`core queue`** (F4-J71 to F4-J75) is a read for the driver and the user, and it records nothing.
Every fact comes from the function that a launch goes by (`State::queue_view`), at the clock of the last
pass. An example at 12:00Z, with a STOP on the area `core` and a pool over its line:

```
0 running, 3 ready but held, 1 not ready yet, 1 unstick held; held most often by stop: "area=core STOP until 2026-12-24T14:00:38Z"
pool sub hold | 5 h: 70 % used, line 56 % | 7 d: 0 % used, line 20 % | the pool lets work that is not P0 start: 2026-12-24T13:45:43Z
unstick T-1 [P2] | since 2026-12-24T12:00:38Z: "area=core STOP until 2026-12-24T14:00:38Z" | "add a health endpoint"
1. T-3 [P0] P0 | since 2026-12-24T12:00:39Z: "no online host with gpu has a free slot for claude-cli" | "train the model"
- T-4 [P1] normal | since 2026-12-24T12:00:39Z: "waits for T-2" | "publish the manual"
2. T-5 [P1] normal | since 2026-12-24T12:00:39Z: "area=core STOP until 2026-12-24T14:00:38Z" | "fix the parser"
3. T-2 [P2] normal | since 2026-12-24T12:00:39Z: "the use of the 5 h window of sub is 70 % and has reached the pacing line of 56 %; the next start can come at 2026-12-24T13:45:43Z if no more is used" | "write the manual"
```

- **The header.** *Running* counts the live attempts. A row at its pull request is not one of them.
  *Ready but held* are the candidates, which only a gate holds, and *not ready yet* is what a filter
  holds (§1). The reason is that of §6, with the numbers of now. It is the one that holds the most of what
  is ready, and in a tie the earlier gate of §4. Without one the header ends after the counts. The held
  `unstick` requests are counted apart, and only when there are any.
- **A pool.** The mode is `free`, `slow` or `hold` for work that is not P0. `stop` and `stale` take its
  place when the usage gate holds P0 work too. The start is `now`, a time, or `not known`. This is the view of the
  pool alone: a STOP or a full host can still hold everything. A window whose reset has passed shows its
  last use and no line.
- **The list** is in the total order (§3). A candidate has its number, the one that the answer to
  `core task set-priority` names. A row or job that a filter holds has `-` at the place that it takes
  once it is a candidate. The band is `P0`, `goes as P0, because a P0 task waits for it`
  (F4-J64), `small work` or `normal`. A review shows the priority and the band of its task.
- **What launches next** is the first line whose reason ends and that no later gate holds. With several
  choices in a tier, the line shows the reason of the first choice, and another choice can free the row
  earlier.
- **Since** is when the present reason began to hold it. Another number of the same reason does not
  move it (F4-J34).
- **Not in the list:** a `paused` or `blocked` row. The review that such a row waits for is.
- **At most 500 lines**, the `unstick` lines included. Behind them stands `12 more wait behind these`. A
  title and the name of a pool are cut after 200 characters, and a reason after 1,000.

`core stop set --scope <scope> --until <end> --reason <text>` and
`core stop clear --scope <scope>` are the commands of a STOP, with the scopes of §4. `--until` takes a time
and no condition ([open question 3](#open-questions)). The answer to `set` names the end and what
happens now:

| scope | the answer after `<scope> STOP until <time> as event <n>:` |
|---|---|
| `hard` | nothing is launched: no task, no repair of a pull request, no review and no `unstick`. Runs that are assigned or running go on until they end, 2 now, and none follows them, also not after a handover. Merging goes on. All of them have ended when `core queue` starts with `0 running`, but a run on a lost host, or one that the alert `kill-unanswered` names, may still live. What waits starts by itself after the end of the STOP |
| `landing` | the core arms nothing, also no repaired pull request, and takes out the heads that it armed, and those ready to land that somebody else queued before the STOP. Jobs go on. On a repo that does not require `review`, a head that GitHub is just queueing can still merge: look at its merged pull requests in a few minutes |
| `repairs` | the core starts no repair of a pull request by itself, and launches none that waits. A repair that is assigned or running goes on, and what it pushes is reviewed and merged. `core task unstick` of the task itself, in a surgery, still starts a run |
| `host-tag=gpu` | no host with the tag gpu gets a new job, also no review, and no task that requires the tag is launched. Only the repair of a pull request, with the review of what it pushes, goes there when no other host takes it. Jobs that are assigned or running go on, merging goes on |
| `area=ui` | no task of the area ui is launched, and no `unstick` of one, in any repo. What is assigned or running goes on, and the pull requests are repaired, reviewed and merged |
| `task-class=worker:ui:linux` | no task of the kind worker with the area ui and exactly the tags linux is launched, and so on as for an area |

When nothing has the value, the answer ends with `No registered host has the tag now` or
`No open task is one of them now`.

The answer to `core task set-priority` names the old and the new priority, and where the row stands
after the pass (**judgment**, F4-J65):

- `set T-2 from P3 to P1 as event 41: it is number 1 of 3 in the queue: no online host with linux has a free slot for claude-cli`
- `set T-4 from P2 to P0 as event 42: it is no candidate yet: waits for T-1`
- `set T-1 from P2 to P1 as event 43: it is running: its next launch goes by the new priority, and so do its reviews, unless a fix row pushed the head`
- `set T-1 from P2 to P1 as event 43: it is running: its next launch goes by the new priority. Its review J-41 goes by the priority of T-3, which pushed the head`
- `set T-1 from P1 to P3 as event 44: its review J-40 is number 2 of 2 in the queue: hard STOP until 2026-12-24T17:00:00Z`

`core status` prints one line for each STOP that is on, before the tasks: its scope, since when,
until when and its reason. A row, an `unstick` or a review that a STOP holds names it as its wait,
for example `area=ui STOP until 2026-12-24T17:00:00Z`. A PR names the
landing STOP while that takes its head out, or holds the arm of a head that would be armed
without it (**judgment**, F4-J48). With no STOP on, the output has nothing about one.

A row, an `unstick` or a review that the pace holds shows what is used, the line and the next start
(F4-J60). At 17:00Z, with 40 % of the 5 h window gone, or with no reset time:

- `the use of the 5 h window of sub is 70 % and has reached the pacing line of 56 %; the next start can come at 2026-12-24T18:45:04Z if no more is used`
- `the use of the 5 h window of sub is 50 % and is close to the pacing line of 56 %, so only 2 jobs start in 30 min; the next start can come at 2026-12-24T17:21:13Z if no more is used`
- `the use of the 5 h window of sub is 45 % and has reached the pacing line of 40 %; no reset time is known, so the next start is not known either`

## 11. Judgments introduced by this flow

- **F4-J1**: candidates include jobs without a row, for their first attempt and every
  later one, with the same backoff; their sort positions. The job of a generator run has
  its generator's priority.
- **F4-J2**: STOP and usage are gates, not filters; a queue is dry when it has
  no candidates. A queue held only by overlap or the area cap is not dry.
- **F4-J3**: a row waits until its goal's milestone is reached, which means
  `active` or later.
- **F4-J4**: a need is met by flow 2's "in force" rule, not by the state word.
- **F4-J5**: age by creation event; the product tie-break is not applied;
  outranking is computed at sort time; the runs that measure "small".
- **F4-J6**: `core task set-priority` and `task.priority_changed`.
- **F4-J7**: the P0 exemptions belong to rows with `fix_of`. A hard STOP has none (F4-J86).
- **F4-J8**: the mechanics of a scoped STOP.
- **F4-J9**: the pacing line with a burst, 40 % for 5 h and 20 % for 7 d.
- **F4-J10**: slow mode is 2 attempts per 30 min per pool.
- **F4-J11**: a relaunch passes the same gates as a first launch.
- **F4-J12**: `judge` holds only `frontier` jobs. "Long work" (§1.14) has no
  structured definition and is not applied.
- **F4-J13**: overlap on literal paths and PR files; a PR whose files are unknown holds every
  file of its repo; globs hold nothing; a terminal row holds nothing.
- **F4-J14**: the area cap counts rows that wait on a PR, not fixers.
- **F4-J15**: `queue.held` and `fill.stopped` on change; binding and idle reason
  are two names; overlap, the area cap and `judge` count as limits, and `stale`
  counts as a usage fact.
- **F4-J16**: the conditions of `fill-violation` and `idle`.
- **F4-J17**: `reservation-wait` after 3 h.
- **F4-J18**: the UI layout and `core queue`. Built 2026-12-24 as §10 shows it.
- **F4-J19**: an edge is met by `done` or, for the core's own chains, by the end of
  the task; edges follow `finished_by`, duplicates and the successor under a new ruling,
  also when the old task is `done`, and an edge to a row of a replaced ruling is never
  met by that row; any other
  dropped dep raises `dep-dropped`, and `core task remove-dep` clears it.
- **F4-J20** (the end of the filler band confirmed 2026-12-22): generated rows sort by
  priority in band 2, with no filler band, and are
  never small work. A follow-up of a generated row counts as generated. A generated row
  with no goal sorts with the goals that have not started.
- **F4-J21**: the driver sets no STOP. The user's answer allows the other reading.
- **F4-J22** (2026-12-22, issue 27): a row that keeps a milestone never waits in silence for a
  later one. `core task add` and `core goal edit` are refused. A result, an answer, a moved
  edge or a file held by the later row raises `dep-later-milestone`.
- **F4-J23** (2026-12-22): one edge per task, where `done` wins; the driver removes no `ended`
  edge; the wait condition of a paused row is [v1].
- **F4-J24** (2026-12-22): `core task drop`, what it takes and what it refuses. F6-J34
  (2026-12-23) adds the one `running` row that it takes. Since F6-J140 (2026-12-24) it takes a row
  with an open PR, and the core closes that PR.
- **F4-J25** (2026-12-22): the time of a checkpoint counts with the run that finishes the job.
- **F4-J26** (2026-12-22): `id` orders a row before the jobs that take its position.
- **F4-J27** (2026-12-22): a STOP on a host tag that leaves no host binds as `stop`.
- **F4-J28** (2026-12-22): overlap and the area cap are per repo; a row without an area has no
  cap; which file and holder the binding names, also when a PR's files are unknown (F6-J22).
- **F4-J29** (2026-12-22): `judge` ends at the reset of its window, and its gate is built with
  the first `frontier` kind. Built 2026-12-25.
- **F4-J30** (2026-12-22): when every choice of a tier is refused, the first choice's binding
  is shown.
- **F4-J31** (2026-12-22): slow mode counts an `unstick` and no rejected attempt; the stricter
  window is named. Corrected 2026-12-24: of two windows in one mode it is the last to end. It was the
  5 h one, and the time beside it could be that of the week.
- **F4-J32** (2026-12-22): `idle` needs 2 h without a live attempt and 2 h of one reason, and
  waits for the end of a backoff too. Since F4-J57 that is the end of its own row only.
- **F4-J33** (2026-12-22): the STOP, usage, `judge`, pacing and host gates hold
  `core task unstick` as they hold a launch. It waits with its binding and is tried on every
  pass, until it launches, the row no longer needs it or its surgery is closed. This changes J98, by which only a hard STOP, the pool's admission and the host held it.
- **F4-J34** (2026-12-22, adds to F4-J15): what is the subject of a binding and what is a
  number.
- **F4-J35** (2026-12-23, adds to F4-J34): the runtime and the tags are part of the subject. A
  stopped pool names the last of its resets. An `unstick` and the row in the queue are two
  waits. A tier for which the config names no runtime binds as `runtime` with no name.
- **F4-J36** (2026-12-23): one event per waiting row and change of its reason, with no limit
  below that. The other choice was one event for a gate and its number of rows. It is
  smaller, but then the log no longer says for a row what held it.
- **F4-J37** (2026-12-23, adds to F4-J15): when the idle reason has changed, and which binding it
  cites. A factory starts with a `shortage`.
- **F4-J38** (2026-12-23, adds to F4-J32, changes F4-J17): the 2 h follow the `idle_reason`, and
  the 3 h go on through a time at `runtime`. F4-J17 said "without a break". One missed lease or one
  restart of the core was a break then, and could keep the alert away for ever.
- **F4-J39** (2026-12-23, adds to F4-J16): `fill-violation` tests what is on record, also for an
  `unstick`.
- **F4-J40** (2026-12-23, adds to F4-J19): a `done` edge into successors that go round stays,
  is never met, and raises `dep-dropped`. An `ended` edge into them is met.
- **F4-J41** (2026-12-23, adds to F4-J19): when edges move, and which edges the search for a
  cycle follows.
- **F4-J42** (2026-12-23, adds to F4-J19): a PR that the core still opens keeps an `ended` edge
  waiting. Since F6-J140 (2026-12-24) the core owes none to a row that ended, so only an open PR does.
- **F4-J43** (2026-12-23): a row behind a row that waits is no alert. `core status` shows the
  line.
- **F4-J44** (2026-12-23, adds to F4-J24): a drop is refused while the core still opens the
  row's PR, and for a row with a live attempt. A launch in the tick of the command wins over the
  drop. Since 2026-12-25 the core refuses such a drop and does not record it (F2-J52). A key that
  was first used for something else is refused. The reason has a limit, and only `core status`
  shows it.
- **F4-J45** (2026-12-23, adds to F4-J24): a drop is refused while a PR that the row lost at a
  close is open again. The core knows the PR by its landing record, which keeps the row's id.
  Before, the drop left an open PR that belonged to nobody, and nothing told the driver.
- **F4-J46** (2026-12-24, adds to F4-J21): the token decides who sets a STOP, and it is no wall on
  a local instance, where the driver can read the token of the user. No other system of roles is
  built. The scope is text in the API and has one spelling in the event, so a new scope breaks no
  client and no log.
- **F4-J47** (2026-12-24): what `core stop` takes and refuses (§4). The core reads the end, and
  not the CLI, so the clocks of two machines do not matter. A time from now is at most 90 days, and
  a date that the user writes out has no limit. The 90 days are chosen, not measured. Rejected: a time without an offset as
  local time, because the core does not know the zone of the user. Rejected: an answer without an
  error to the clear of a scope that is not stopped, because `core effect retry` refuses what has
  nothing to do as well.
- **F4-J48** (2026-12-24): what `core status` shows of a STOP. A head that is red, a draft or still
  without its review waits for that and does not name the STOP. A STOP that replaces one keeps its
  start, because the question is how long the scope has been stopped.
- **F4-J49** (2026-12-24, adds to F4-J13): a PR that the core still opens, or that no poll has
  shown, holds every file of its repo, until the core gives up opening it. Rejected: only the
  files that the row names, because a slot frees up in the very pass that ends the run.
- **F4-J50** (2026-12-24, adds to F4-J13 and F4-J14): a row that holds a file never waits for one,
  so no two rows wait for each other. A row behind a blocked holder has no alert of its own.
- **F4-J51** (2026-12-24, changes F4-J38): the 3 h of `reservation-wait` go on through a time at
  `overlap` or `area-cap`. The alert says so. Rejected: to stop the clock there, because the
  alert names its start, and a start that moves would raise it again.
- **F4-J52** (2026-12-24, adds to F4-J13): the alert `pr-files-unknown`, after 15 min.
- **F4-J53** (2026-12-24, adds to F4-J13): `core task add` refuses a path that git writes in another
  way, and the core corrects it in a follow-up. A trailing `/` becomes `/**`.
- **F4-J54** (2026-12-24, adds to F4-J8): how the scopes with a value are written, stored and refused.
  A value that nothing has is taken with a note. Rejected: to refuse it, because the user can stop an
  area before its first task. Rejected: the kind `review` in a class, because a review is no task and
  finished work has to land. A STOP on all reviews can come when somebody needs it.
- **F4-J55** (2026-12-24, adds to F4-J8): of two STOPs on one row the binding names the one that ends
  last. Rejected: the widest one, because its end would record a `queue.held` for each row that still
  waits, and the time that `core status` shows would be too early.
- **F4-J56** (2026-12-24, adds to F4-J27): a STOP on a host tag also binds a row when the stopped host
  alone has room for it. Otherwise `reservation-wait` would blame smaller rows for the STOP.
- **F4-J57** (2026-12-24, adds to F4-J32): `idle` stays away only while something waits for the end of a
  hard STOP or the known reset of a pool, or while every open row has an end ahead. A row behind another
  one, over `deps`, a file or a place, has the end of that one. A row at its pull request has one only
  when a landing STOP or a held review is all that it waits for. A blocked row has none. Rejected: the end of the cited binding
  alone, because one row under a STOP on its area then silenced `idle` for the whole factory. Rejected:
  only the rows that wait in the queue, because a blocked row or a check that never ends then stayed
  hidden behind one stopped row. Rejected: no end for a row behind another one, because with a STOP on
  one area, or with the pace, such rows are an ordinary night. A review that failed and is tried again
  after 6 h is no end: `idle` can then come too early, but it hides nothing. The 2 h start when the
  factory last went on by itself (changes F4-J32 and F4-J38). Rejected: a new start with each new
  `idle_reason`, because a host that comes and goes under a STOP on its tag then kept `idle` away for ever.
- **F4-J58** (2026-12-24, adds to F4-J8): a STOP on an area or a class holds no review, and one on a
  host tag keeps reviews off that host.
- **F4-J59** (2026-12-24, adds to F4-J9): the pace holds a review unless its row is P0 or a P0 row
  waits for it (F4-J64). Rejected: to let every review pass so that finished work lands, because the
  user confirmed that over the line nothing launches that is not P0 (G1). F4-J58 is no precedent, since
  no confirmed rule names a review under a STOP on an area.
- **F4-J60** (2026-12-24, adds to F4-J9 and F4-J34): the binding `pace` names the next start that is
  possible, counted with the use of the last sample. It is a number and no part of the subject.
- **F4-J61** (2026-12-24, adds to F4-J38 and F4-J51): the 3 h of `reservation-wait` go on in slow
  mode and end at the line. The alert says that this time counts.
- **F4-J62** (2026-12-24, adds to F4-J32 and F4-J38): no `idle` while the next start that the pace
  allows is known, for the rows that the pace holds, those behind them, and those at their pull request
  whose review it holds. By F4-J57 any other open row needs its own end, and the 2 h start when such a
  wait ends.
- **F4-J63** (2026-12-24, adds to F4-J10 and F4-J31): slow mode counts the starts of the last 30 min
  from their dispatch, also those from before it began.
- **F4-J64** (2026-12-24, corrects F4-J59): the pace lets pass the work of a row that has begun and
  that a waiting P0 row waits for. A row has begun when a run of it has started. Without this rule, two
  finished P2 rows of an area kept a P0 row waiting for 60 h, until the week's line had risen. The same
  work takes band 0 in the order, by the same rule. Without that, a stream of P2 rows kept a P0 row
  waiting for the review of a P3 row for as long as it came. It can
  start more than needed: every holder of a full area, and work before a P0 row that no host fits. Known
  gap: with two pools for a tier it can be missing, because the P0 row then names the stop of the first
  pool. Rejected: to let a row pass that has not begun, because that is new work that is not P0 over the
  line. Rejected: to let every review pass (F4-J59).
- **F4-J65** (2026-12-24, adds to F4-J6): `core task set-priority` takes every row that has not ended,
  from the driver and from the user, as `core task add` lets both make a P0 row (open question 4). It
  ends no run. The priority that the row has is refused, because a command that changes nothing would
  look like one that did. The answer says where the row stands after the pass. A retry with the same
  key gives the first event and the place of now, and names a later change. Rejected: only `queued`
  rows, because the reviews of a row at its PR go by its priority.
- **F4-J66** (2026-12-24, adds to F4-J5 and F4-J25): what a run measures. Every applied result that
  ends the job of a row counts, also `hold` and `finish-needs-decision`. A review never counts, and
  neither does the job of an `unstick`: short fixes would make a class of long work small. The class is
  the one that the reservation of the run was charged to. The median is the nearest rank, as for the
  size of a class (J107). The time that a result waits for GitHub (F5-J83) counts as time of the run, so
  after a long outage a class can look larger than it is, never smaller.
- **F4-J67** (2026-12-24, changes F4-J37): `fill.stopped` names the most common reason, and the first task
  in the total order among those that this reason holds, not the one with the lowest number. The first
  one is the row that a person waits for. A new priority can so give a new `fill.stopped`.
- **F4-J68** (2026-12-24): small work can keep band 2 waiting for as long as it comes. That follows
  from the confirmed bands, so it is written down with its ways out and gets no rule. Rejected: a share
  of the starts for band 2, or a row that rises with its age, because nobody asked for either and the
  first weeks of the MWE show whether it happens.
- **F4-J69** (2026-12-24, adds to F4-J1, ends F5-J34): a review takes the whole place of its row. So
  the review of a P3 row can wait behind new P2 work, while the row keeps its files and its place in
  the area. When a P0 row waits for that, the review goes as P0 work (F4-J64). In every other case, to
  raise the row lands it sooner. A review whose row has ended or lost the PR keeps P1.
- **F4-J70** (2026-12-24, adds to F4-J40): a `duplicate` result is refused when the named task ended because
  this row, or a row that leads to it, does its work. Accepted, both rows would be gone and nobody would do
  the work. The refusal is the one for an unknown task, and the next attempt reads why.
- **F4-J71** (2026-12-24, adds to F4-J18): `core queue` is one list in the total order, and a row that
  a filter holds has `-` in place of a number. Rejected: two lists, because the place that a waiting row
  will take is then not to be seen. Rejected: to number it too, because the numbers would differ from
  those of `core task set-priority`.
- **F4-J72** (2026-12-24, adds to F4-J18): a pool that the usage gate holds shows `stop` or `stale` in
  place of the pacing mode, because P0 work waits too. The next start is the later end of the limit and
  of the pace.
- **F4-J73** (2026-12-24, adds to F4-J15): the state keeps when the reason on record began, from the
  `tick.clock` of its pass, and no rule reads it. Rejected: the time of the event in the log, because the
  view is a function of the state. Rejected: the start of the whole wait, because the question is how
  long this reason holds.
- **F4-J74** (2026-12-24): the limits of the answer, 500 lines, 200 characters of a title and 1,000 of a
  reason. A gRPC client takes 4 MiB, and one title can have 256 KB. The 500 longest lines have about
  2.5 MB. Each pool adds at most 1 KB, and only the config and `core host add` add pools (F4-J75).
- **F4-J75** (2026-12-24, adds to J124): the core refuses a usage sample or a probe report for a pool that
  no config of this core and no `core host add` has named, and acks it. The state keeps every pool, so one
  daemon could make `core status` and `core queue` too large to read. A pool that a later config leaves
  out stays known, because an attempt that started on it still reports its use. The rule holds for what
  comes in. A log that has such a sample still starts. Rejected: only the pools of the config in force,
  because the probe of a host can be for a pool that no tier uses.
- **F4-J80** (2026-12-24, narrows F4-J8 for repairs): a repair takes a host with a stopped tag only when
  no other host can take it now, and then no STOP is its binding. That goes for the first choice of the
  tier that a host can take: a later choice with a free host does not come before it. The confirmed rule exempts a fixer from
  a STOP on one of its tags, and the purpose of the STOP is to free the host. Rejected: the host stays
  closed to repairs, because a fixer that requires the tag would then have no exemption at all. Rejected:
  a stopped host like any other, because the one with the most free cores is often the one that the user
  just freed.
- **F4-J81** (2026-12-24, adds to F4-J1, F4-J7 and F4-J69): the review of a head takes the place and the
  exemptions of the fixer row that attested exactly this head, also after that row has ended. While the
  row of the PR has not ended, that is a repair that is not finished. The review of any other head goes
  with the row of the PR. Rejected: the review falls back to the row of the PR when the fixer row ends,
  because a STOP would then hold half of a repair.
- **F4-J82** (2026-12-24, withdrawn 2026-12-25): a repair was no part of the wait for a hard STOP, because
  the STOP did not hold it. With F4-J86 it does, and F4-J57 holds for repairs too.
- **F4-J83** (2026-12-24, adds to F4-J7 and F4-J65): a new priority changes the place of a fixer row and
  none of its exemptions. A fixer row that a person lowers takes the review of its head with it. Rejected:
  a lowered one waits for the pace again, because the table of §4 and
  the refusals go by `fix_of`.
- **F4-J84** (2026-12-24, adds to F4-J7, F4-J8 and F4-J81, changes the alert of F5-J126): the scope
  `repairs`, the brake for the fix rounds of
  [flow 6 §9](flow-06-landing.md#9-red-conflict-and-late-red) while other work goes on. No other scoped
  STOP holds a repair, and a hard one holds all work with it. It creates no round and launches no fixer
  row. A run that lives goes on, as for every scope. The review of a repaired head goes on too, so that
  the finished work lands, as under a STOP on an area (F4-J58). Rejected: that the scope holds the review,
  because a repair that is paid for would then not land.
- **F4-J85** (2026-12-24, adds to F4-J57 and F6-J170): a PR that gets no round because of that STOP keeps its
  `pr-red` or `pr-conflict`, which says that the next round starts after the end of the STOP. It is no
  `idle` factory, because the core knows the end. A fixer row that waits already raises no alert, and
  `core status` names the STOP as its wait. Rejected: no alert, because no line of the status would then say
  why nobody repairs the PR.
- **F4-J86** (confirmed 2026-12-25, replaces F4-Q1 A and the "fixers continue" of 2026-12-13 for the hard
  STOP): a hard STOP holds every launch, with repairs, the reviews of the heads that they pushed and each
  `unstick`. The user: "the hard stop not holding them is a bit troublesome, a hard stop is hard for a
  reason (like winding down for a reboot)". Live runs go on until they end, and merging goes on. The
  other scopes and the pace keep their exemptions (F4-J7). **Judgment**: a fix round gets its row
  under the STOP, and the row waits like every other one. It counts as a round only from its first run,
  and it reads its PR again before that. So `core queue` names the STOP, and the PR needs no alert.
  Rejected: no row before the end of the STOP, as with the scope `repairs`, because that takes a second
  rule for the same wait.
- **F4-J90** (2026-12-24, adds to F4-J4): the filter follows a need to the decision that replaced a
  duplicate, and the binding names that one. The close already moves the needs of the rows that exist
  (F2-J30), so this is for a row that comes later. Rejected: the id as the row has it, because the row would
  wait for a closed decision for ever. A relaunch asks the filter too, so after a mark a handover waits for the
  user. Rejected: to let the row go on until it ends, because each new run would build further on an option
  that the user may refuse. Rejected: to let a need on an unknown id pass, because rows in old
  logs have such needs, and each would launch with its question open.
- **F4-J91** (2026-12-24, adds to F4-J15 and F4-J71): the words of a wait say whose turn each decision is.
  They come from the state of now. Rejected: to keep it in the binding, because each draft and each
  verdict would then record a new `queue.held` for each row. Rejected: the id alone, because the reader
  would have to look up each decision to learn whether the user, the driver or a job is next.
- **F4-J92** (2026-12-24, adds to F4-J32 and F4-J43): `idle` names the decisions that tasks wait for. A
  change of whose turn it is clears the alert and raises it anew, and the time in it stays. An `idle` with no
  such decision has the text that it had. Of more than 10 it names the oldest 10, because the text of an
  alert is stored each time and 1,000 decisions would make 36 KB. Rejected: an alert of its own for a decision of the user, because
  the decision list of [flow 2 §9](flow-02-decisions.md#9-blocked-on-you-two-views) is the place for those, and
  other work goes on. Rejected: a new `idle_reason`, because it is `shortage` by
  [§6](#6-the-pass-the-fill-mandate-and-dry-queues) and can also be `stop` for the rest of the queue.
- **F4-J93** (2026-12-24, adds to F4-J57): a decision that is not in force has no end ahead, whoever is
  next. Known gap: while its drafter or its judge only waits for a backoff or the pace, `idle` can come
  too early. It hides nothing. Both jobs are built, and neither has added the end yet.
  Rejected: an end ahead for a decision that is not rated yet, because a drafter that failed never ends it.
- **F4-J100** (2026-12-25, builds F4-J12 and F4-J29): the gate `judge` binds as `usage` with the state
  `judge`, because the pool is what holds the row, as for `stop` and `stale`. The idle reason stays `limit`
  (F4-J15), because the pool goes on with the other tiers. For `idle`, a wait with a known reset has an end ahead,
  and no other row is hidden behind it (F4-J57). A `research` row names files that it reads, so it holds none
  and waits for none. It does count for the cap of its area, as every `running` row does (F4-J28). Rejected: a
  binding of its own, because a reader of `usage` would then miss one of the three states that hold.
  **Open:** `fill.stopped` counts the three states as one binding and takes the reason of the first row. So with two pools, one
  in `judge` and one in `stop`, the reason can be `limit` while most of the work waits for `usage`, or the other way round. It
  is only what a person reads, because whether `idle` is raised depends on each row by itself.
- **F4-J101** (2026-12-25, builds the first line of the table of §2 for a redesign): an edge moves to every task of the option,
  except those that already wait for the row. When all of them do, the edge is removed, as before. Only the edge to the task that
  the redesign replaced does so. Rejected: to
  remove the edge when one of them closes a circle, because the row would then start before the other work is there. A circle of
  successors is looked for along every task of an option. One task that leads out of it is not enough,
  because the edges to the others would go round for ever.
- **F4-J102** (2026-12-26, builds the third line of the table of §2): the line of a replaced ruling comes after `finished_by` and
  after a duplicate, as the table has it. So an edge first goes to the row that went on with the work, and from there to the new
  option. The alert `dep-dropped` names the old option, because the row can still run or be `done`, and "it ended" would
  then be wrong. Rejected: to leave an edge to a `done` row met, because its work is undone (F4-J19).
- **F4-J103** (2026-12-26, extends F4-J102): the copy of a row comes first, also before a `finished_by` or a duplicate that the row names, because the copy
  has the work once the old place of it is undone. A row of a replaced ruling whose work went on in no copy of its own hands the edge to the copy of
  the row that it was split off from, or to the rows of the option. It hands it also to the copy of each row whose work it had. An `ended` edge
  never goes to a copy, because it waits for the end of a row and not for its work. So it follows a duplicate to the task that the duplicate names,
  and stays on a row of a replaced ruling, whose pull request can still be open.
  Rejected: to move an edge to all copies of the option, because most have nothing to do with what the row waited for.
- **F4-J104** (2026-12-26, replaced by F2-J177): `core task remove-dep` took an `ended` edge to a task that ended, when no poll could read any open PR of that
  task. Only the undo of an option had such edges. It does not wait for such a PR now, so F4-J23 holds without an exception.
- **F4-J105** (2026-12-26, builds F4-J3 and F4-J22): a fix row waits for no milestone. A row with a fix row in front of it
  waits for work that can start, so it raises no `dep-later-milestone`. The milestone waits for the owner of the pull request,
  which is a row of the same goal. The refusal of a command follows an edge to where the core would move it, and the
  alert reads every holder of a file. Rejected: to hold the repair with its owner, because the pull request would stay red
  until the milestone starts, and its branch would fall behind.
- **F4-J106** (2026-12-26, from the review of F4-J3 and F4-J22): three places where a later milestone got in the way of other
  work. A fix row and a job of a row sort at the position of the milestone of the row or at that of the active one, whichever is first. A P0 row
  of a milestone that has not started lifts nothing that it waits for. A wait for a milestone has an end ahead while each open row of
  the current one has, so it raises no `idle` beside them.
- **F4-J107** (2026-12-26, from the review of F11-J40): one alert at the drop of a task names the rows that ended as its
  duplicate, over any number of steps. The task can be dropped by `core task drop`, with its goal, for a replaced ruling that
  has no new rows, or as a repair with its pull request when the row that it repaired for was dropped before. A row that nobody
  wants itself is not named, as one of the same withdrawn goal or one that a replaced option made, unless it
  went on after a question from a row that somebody still wants. Nor is a row named when the dropped task is its copy, or went on
  with it after a question: whoever drops that task knows the work. The alert is a report: a new task with
  the same work does not end it, because the core cannot tell that it is the same. Only the merge of a pull request that had
  the work does. Any such merge ends it, also when a redesign split the work and only a part merged: with T-7 merged and T-8
  dropped, nothing says that the part of T-8 is missing. A repair that ended has left its work to the row whose pull request it
  repaired, also when it ended `done` because nothing was left to repair. Rejected: to refuse the result that names a dropped task, as for a
  replaced ruling (F2-J165). A person can have dropped that work because nobody wants it, and the next run would do it. Also
  rejected: to start the rows again, for the same reason, and to raise the alert at the drop of a repair whose row goes on,
  because that row does the work.

All are reversible defaults.

## Open questions

Each question is the user's. The default is what the code does until the user answers. It
is not a decision.

1. **How much of a fresh usage window may the factory spend at once?** The pacing line
   starts at 40 % for the 5 h window and at 20 % for the week ([§5](#5-usage-pacing)). Both
   values are chosen, not measured.
   **Default:** keep them, and compare `pace` holds with unused window at each
   reset during the first weeks of the MWE.
2. **May the driver drop a task, or only the user?** The documents do not agree.
   - [Flow 1 §2](flow-01-task-lifecycle.md#2-the-state-machine) and
     [the glossary, §1.1](../05-glossary.md#11-taskstate), say the user, in the UI only
     (confirmed 2026-12-19).
   - The header of flow 1 says that "the user" in it is the factory's user, which is the
     driver (confirmed 2026-12-22).
   - [Flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision), which the
     user signed off, lists `core task drop` among the commands. This flow names a drop as one
     of the driver's ways out ([§2](#2-waiting-filters)), and
     [flow 8 §7](flow-08-recovery.md#7-the-drivers-path-when-something-is-stuck) names it among
     the driver's ordinary actions.

   The MWE has no page to drop a task.
   **Default:** `core task drop` accepts the driver's token and the user's. If the answer is
   "only the user", it accepts the user's token alone. Some `dep-later-milestone` alerts then
   need the user, because for a wait over an `ended` edge or with no edge a drop can be the
   only way out.
3. **Must a STOP be able to end on a condition?** By the glossary a STOP ends when a command
   or a file condition holds, or when the user lifts it
   ([§1.6](../05-glossary.md#16-knobs)). Both forms are confirmed
   ([03-context.md](../03-context.md), "lifting a STOP"), so the default below narrows them. A
   condition needs a place to run the command and an
   event for its result.
   **Default:** a STOP ends at a time, and the user can clear it earlier. A user who does not
   know the end sets a late one.
4. **May a task that the driver marks P0 use the last 10 % of usage before the stop?** The
   confirmed answers do not agree. [§1.6](../05-glossary.md#16-knobs) gives that reserve to
   P0 fixers and to the user's own use (2026-12-19). G5 gives it to P0 work and names no
   fixers (2026-12-19), and F4-Q5 A sets one ceiling per priority, 80 % and 90 %
   (2026-12-22). This flow follows the last two and gives it to every P0 row
   ([§4](#4-the-gates)). The driver can make a row P0, also one that waits, with
   `core task set-priority`. So it can spend usage up to the stop at 90 %.
   **Default:** every P0 row may use it. If the answer is "only fixers", any other P0 row
   waits at the pacing line.

The user answered two others on 2026-12-22: generated work goes by its priority
([§3](#3-the-total-order), F4-J20), and the driver sets no STOP
([§4](#4-the-gates), F4-J21).
