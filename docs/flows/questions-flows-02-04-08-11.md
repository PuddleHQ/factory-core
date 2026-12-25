# Questions for drawing flows 2, 4, 8 and 11

*Prepared 2026-12-20 for the drawing sessions with the user (design split
"mix", round 10). This file draws nothing and settles no design decision. It
lists what each flow must honour, what the skeleton code does today, the
questions only the user can answer, and the facts settled from evidence instead
of asked.*

Each question can be answered in one sentence. The option marked
**recommended** is a proposal, not a decision. Labels follow the working
agreement in `STATUS.md`: `verified` (evidence settles it), `confirmed` (the
user decided it), `judgment` (an inference).

Short names for the experiment's research, read-only in the
`PuddleDarkFactory` repo:

- **DS** is `05-steering/decisions-and-steering.md`.
- **LL** is `02-protocol/lessons-learned.md`.
- **E1**, **E2** and **E3** are the history files under `01-history/` (eras 1, 2 and 3).
- **CL** is `03-machinery/core-loop.md`.
- **M** is `04-audit/metrics.md`.
- **V** is `07-validation-2026-12-19.md`.

## Flow 2: decisions

### What flow 2 must honour

- The states are `open`, `held`, `answered` and `defaulted`. There is no `parked` state (confirmed, J17; [§1.7](../05-glossary.md#17-decisionhold)).
- A reversible decision defaults on the tick it is posted, with no waiting period (confirmed, round 8; J21 withdrawn). An irreversible decision never defaults, and the scheduler routes around the rows that need it ([§1.8](../05-glossary.md#18-reversibility)).
- Every defaulted decision has a structured undo plan. If the user overrides the default, the core creates the revert tasks as queued rows (confirmed, J15).
- The decay guard flags an unreviewed default once `decay_flag_n` (5) merged tasks build on it. It never pauses work (confirmed, round 8b, G27, J41).
- A `held` decision names exactly one trigger task. It returns to `open` when that row is `done` or `dropped` (confirmed, J17, J20). A "could we do X instead?" steer moves an `open` decision to `held` in the same event that queues the research row ([§1.7](../05-glossary.md#17-decisionhold)).
- Every answer carries `carried_by`, and an answer creates queued rows, never launches (confirmed, J13; [§1.12](../05-glossary.md#112-carried_by)).
- "Blocked on you" lists `open` decisions only, presented one by one (confirmed; `feedback_decision_steering.md`, quoted in DS §6).
- In the redesign shape, the row goes `blocked` with reason `redesign` and `needs` on the decision. When the decision is answered or defaulted, the follow-up rows are created and the original closes `done` with `finished_by` (confirmed 2026-12-20, J67; [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)). The trigger is the investigator's `needs-redesign` verdict, or 2 investigator cycles with no merge (confirmed, G14).
- Detail docs are written by the `decision-drafter` job (confirmed, J66). The driver may override a reversible default but does not answer open decisions (judgment, J75).
- A worker's `finish-needs-decision` outcome must name an existing decision id ([flow 5 §5.2](flow-05-jobs-and-runtimes.md#52-worker-and-fixer-payload)).
- Flows 3, 7, 9 and 10 are drafted by the factory through research and decisions, and none is applied before the user reviews it (confirmed, round 10; [04-strategy.md](../04-strategy.md#which-flows-are-drawn-with-the-user)).

### What the skeleton code does today

There is no decision entity. `is_eligible` in `crates/fc-domain/src/placement.rs`
admits a row only when `task.needs` is empty, so a row that needs a decision
waits forever. The `FinishNeedsDecision` outcome creates the follow-up with
`needs` set (`crates/fc-domain/src/rules/attempts.rs`). Nothing can post or
answer a decision yet.

### Questions

**F2-Q1. Who may raise a new decision, and through which path?** A worker that
meets a question it cannot answer has no way to raise one today, because
`finish-needs-decision` names an existing decision.

- A. The job's typed result carries the full entry (question, options with effort and reversibility, recommendation, undo plan). The core validates it and posts it.
- B (**recommended**). The job's typed result carries the question and its context. The core dispatches a `decision-drafter` job, which writes the entry and the detail doc. Why: J66 already gives detail docs to the drafter, so one job kind writes every entry, at the `complex` tier.
- C. Workers cannot raise decisions. Only the core (redesign), the steward, and the planner or ingest jobs (unclear input) create them.

Evidence: workers "park that piece and raise a question for the user" (verified, `STATUS.md` Q1 answers); the log has 356 D-entries from October to December (DS §1); the effort and reversibility rule was only partly enforced while decisions were prose (LL §4.3).

**F2-Q2. Can a `held` decision default while it is held?** A reversible
decision defaults on its posting tick, so `held` arises only when the user
defers an irreversible decision, when a source posts it as held, or through a
"could we do X instead?" steer.

- A (**recommended**). No. It defaults on the tick its trigger releases it to `open`, if it is reversible. Why: the hold exists to wait for the trigger's output, and a default taken earlier uses the recommendation the hold was meant to improve.
- B. Yes. A reversible held decision defaults at once, and the hold only schedules a review when the trigger finishes.
- C. Yes, after a timeout.

Evidence: D-397 to D-400 were held until research rows T-3193 to T-3196 landed, and three were answered on 12-16 (E3 §1, §6); T-3539 resumed on D-435's default while D-435 was still open (E3 §2); a timed default (J21) was withdrawn in round 8.

**F2-Q3. What does a "could we do X instead?" steer do to a decision that has
already defaulted?** §1.7 defines the steer only for an `open` decision.

- A (**recommended**). The default stays in force. The decision goes to `held` on the research row. When it reopens, a reversible decision defaults to the new recommendation, and the revert tasks are created only if that differs from the old default. Why: work keeps moving, and the undo plan runs once, on a real change.
- B. The default is suspended. Rows that need the decision and have not launched wait for the research.
- C. The steer counts as an override. The revert tasks are created now and the decision returns to `open`.

Evidence: 9 of the 20 answers after 12-12 ratified a default already built ("B as built") (DS §5a, §9); the Defaulted section was byte-identical from 12-12 to 12-18 (DS §4).

**F2-Q4. Does a redesign decision default like any other decision?** J67 fixes
what happens after the answer. It does not fix whether the answer can be a
default.

- A (**recommended**). Normal rules apply, so a reversible redesign defaults at once to the recommended plan. A second redesign decision on the same task lineage waits for the user. Why: the loop keeps moving, and complex-tier spend on a design that keeps failing stays bounded.
- B. Normal rules apply, with no lineage limit.
- C. A redesign decision always waits for the user.

Evidence: "no hard stop at the end of the ladder; escalation is a decision" (confirmed, Q4, 2026-12-13); "No round limit asks the user" (user, 2026-11-19, [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder)); the G14 backstop exists "against endless complex-tier spending"; no file measures the rework cost of a changed design (verified absence, DS and M).

**F2-Q5. How do the design decisions for the factory-drafted flows (3, 7, 9
and 10) avoid defaulting?** Round 10 says no such design is applied before the
user reviews it, and a reversible decision defaults at once.

- A (**recommended**). A `review_required` field, set from the source (design research for a flow or a decision record), means the decision never defaults, as if it were irreversible. Why: this carries round 10 literally and keeps "reversible" meaning "cheap to undo".
- B. Classify these decisions as `irreversible`.
- C. Let them default. The user's later keep or override, with the decay guard, counts as the review.

Evidence: architecture and process recommendations were taken 6 % of the time in the experiment and 45 % in this design's rounds (`STATUS.md` round 10; [04-strategy.md](../04-strategy.md#which-flows-are-drawn-with-the-user)); D-418's default kept weekly usage ignored through the third weekly blackout (E3 §1; V A3).

**F2-Q6. In what order does "Blocked on you" present open decisions?** The
decay-flagged defaults go to the top (confirmed). The user said a decision that
blocks much work is higher priority (round 8).

- A (**recommended**). Decay flags first, then the number of queued rows that need the decision (counting their dependents through `deps`), then age. Why: it is computed from the graph and follows the round 8 wording.
- B. A P1 to P3 field set by the drafter, as in the experiment (P1 unblocks work, P2 is MWE work, P3 blocks nothing).
- C. Age only.

Evidence: the experiment re-sorted Open every tick by that P1 to P3 scheme (LL §4.4); the user answers in bursts, 20 decisions in 87 minutes on 12-16 (DS §9), so the order decides what a burst covers.

**F2-Q7. Can one hold cover a group of decisions or a frozen area?**

- A (**recommended**). No new state. The UI holds several decisions on one trigger task as several events. Why: the state model keeps one trigger per decision.
- B. Add a second trigger kind, held until a named scoped STOP lifts.
- C. Allow a hold with no trigger ("until I say"). This brings `parked` back.

Evidence: holds were applied to groups, D-117 with D-309, and D-381, D-382 and D-367 together when order 13 froze remote serving (DS §2.1, §4, §8).

**F2-Q8. Which parts of flow 2 does the MWE need?**

- A. All four states, the undo plan, `carried_by`, the decay guard and one-by-one presentation.
- B (**recommended**). All of A except `held`, which moves to v1. Why: in the MWE the sources of `held` are cut (ingest, J52) or v1 (the steward, flow 7), and holds were rare: 0 on 12-12 and 3 on 12-18 against 54 and 32 open.
- C. Only `open` and `answered`. No defaults in the MWE.

Evidence: DS §4 (the live file's section counts on 12-12 and 12-18); 83 standalone defaults were never revisited (DS §4), so the decay guard is the only revisit mechanism.

### Settled from evidence instead of asked

- One-by-one presentation stays. The user said "I like answering questions one by one ... otherwise this project would be fully vibecoded slop", and batched decisions (retro action H2) were dropped (verified, DS §6, E1 §3.6).
- Any rule that waits for the user waits days, so defaults must carry the loop. The posted-to-answered median was about 27 h, about 7 h through the cockpit and about 91 h for chat answers, and 38 of 115 posted decisions were never answered (verified, DS §5a). M §12 reports a 7.1 h median from the same trail with an inconsistent `by` field. Neither figure changes the conclusion.
- Defaults are not revisited by hand. The Defaulted section did not change from 12-12 to 12-18, including the 12-16 answering burst (verified, DS §4). This supports the decay guard as the revisit path.
- A held decision returning to `open` when its row finishes has a precedent: `work decision-move` (T-3199, 12-09) (verified, E3 §1; LL §4.6).
- `flow-05-jobs-and-runtimes.md` §5.3 still describes the pre-J67 shape for a task-caused death ("a redesign decision plus a follow-up ... and the original closes `done`"). [Flow 1](flow-01-task-lifecycle.md#2-the-state-machine) has the J67 shape, which is confirmed and governs (verified by reading both). Flow 5's wording is fixed when flow 2 is drawn.

## Flow 4: scheduling and fill (minimal for the MWE)

### What flow 4 must honour

- The eligibility predicate and the total order of [§1.2](../05-glossary.md#12-launch_queue): P0, the outranking set inside the maintenance lane, the milestone band, priority, started goals, overlap and area cap, age and id, then the generator filler band (confirmed, rounds 7b, 8b and 9; J24, J35 to J40, J77). There is no immediate tier (confirmed, J39).
- The fill mandate holds. A pass may not end with eligible work, free capacity and no stop. Every stop names one of four facts as an `idle_reason`, which goes stale after IDLE_REASON_STALE_H (2 h) (verified, T-3316; [§1.2](../05-glossary.md#12-launch_queue)).
- There are no self-made caps. The user dropped the count cap (2026-11-16) and rejected `BATCH=6` (2026-11-25) (verified, LL §1.4). The reservation ledger is built into the MWE (confirmed, G3, J56).
- P0 fixers are exempt from STOP (since 2026-12-25 not from a hard one, F4-J86), back-pressure, overlap, the area cap and pacing, but they wait for a reservation like any row (confirmed, J56; [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder) item 6).
- Non-P0 work paces against 80 %, P0 runs to the 90 % stop (confirmed, G1). Burn-rate pacing stops launches over 100 % projected and allows 2 rows a pass over 85 % (verified, LL §2.2; [§1.14](../05-glossary.md#114-usage_state)).
- Placement is a pure function of recorded events, by the rule in [flow 5 §2.1](flow-05-jobs-and-runtimes.md#21-placement) (judgment, F5-J8). Generators are consulted when the eligible set runs dry ([§1.17](../05-glossary.md#117-generator)).

### What the skeleton code does today (J87)

- The core reconciles on every recorded input and on a 15 s tick (`knobs::TICK`).
- `is_eligible` admits `queued` rows out of backoff, with every dep `done` and no `needs`. `launch_queue` sorts by `(priority, task_id)`.
- `launch` places the first row that fits. A row that does not fit does not block a smaller one. `settle` in `decide.rs` repeats the rules to a fixpoint, so one pass dispatches every row that fits (verified, code).
- A hard STOP stops every launch, P0 included. There is no scoped STOP, no `idle_reason`, no outranking set and no filler band. The pool states `stop` and `stale` block placement (`Binding::Usage`).

### Questions

**F4-Q1. Which eligibility filters does the MWE add to J87?**

- A (**recommended**). Decisions `answered` or `defaulted`, scoped STOP with the P0 exemption, per-priority usage admission, and the goal link. `focus`, `goal_wip` and the unassigned list wait for v1. Why: `focus` and `goal_wip` start inert (`goal_wip` defaults to unlimited), and the unassigned list exists only with the import (step 4).
- B. The full §1.2 predicate.
- C. J87 plus decisions only.

Evidence: filters misread as stops idled the experiment: five ticks skipped fill on 12-01 when "focus on the red" was read as "stop launching" (E3 §1), and an invented 70 % weekly hold idled it about 6 h with about 30 eligible rows on 10-26/27 (E2).

**F4-Q2. Which ordering keys does the MWE use?**

- A (**recommended**). The full total order, with the filler band. Why: once the MWE has goals and a generator, the filler band keeps generated work from pre-empting real work, and the outranking set puts failing signals ahead of goal work. Each key is a pure sort key.
- B. P0, priority, age and id, plus the filler band.
- C. J87 as it is: priority, then creation order.

Evidence: a PR sat red about 3 h before red develop became a fixer row at once (T-3231, E3 §1 12-09); QA rows "launch last (P3), only if time is left" (order 9a, DS §3).

**F4-Q3. Does the MWE enforce the fill mandate with an alert?**

- A (**recommended**). Yes. Every pass that leaves eligible rows unlaunched records the binding constraint, and a pass with no valid reason raises an alert. Why: idling with eligible work was the experiment's most repeated scheduling failure.
- B. Record `idle_reason` only, with no alert.
- C. Leave it to v1.

Evidence: about 60 eligible rows with load at 21 of 40 on 11-17 (E2); a stale `Idle reason:` from 11-24 hid an empty pipeline until 12-10 (T-3316, E3).

**F4-Q4. How is a large row kept from starving behind smaller rows?** J87
lets smaller rows pass a row that does not fit, and nothing guarantees the
large row ever fits.

- A (**recommended**). Keep pure backfill and alert when a row has waited past a threshold with binding reason `reservation`. Why: the rule stays simple, and measured sizes are new, so the alert shows whether starvation happens.
- B. After a wait limit the row at the head reserves the next freed capacity on its best host, and smaller rows may not take it.
- C. Strict order, where a row that does not fit blocks the rows behind it.

Evidence: strict blocking failed when one big row held 85 queued rows behind 3 launches under the radius budget (LL §1.5); 129 of 1,806 added rows never launched, for mixed causes (M §12).

**F4-Q5. Which usage pacing does the MWE apply beyond the stop line?** The
code stops at 90 % and computes `judge` at 70 %, but `judge` does not change
placement.

- A (**recommended**). The per-priority ceiling (80 % and 90 %) and burn-rate pacing. Why: burn-rate pacing exists because a rate limit killed 15 workers on 11-17.
- B. The per-priority ceiling only. Burn-rate pacing in v1.
- C. The stop line only, as the code does now.

Evidence: LL §5.4 (11-17); usage limits caused 158.8 h of the 339.9 h lost to gaps of 12 h or more (M §1).

**F4-Q6. Which overlap and back-pressure limits does the MWE apply?**

- A (**recommended**). Same-file overlap and FILL_AREA_CAP (2). PR back-pressure (25 open PRs, 5 conflicts) waits for v1. Why: the MWE runs one repo, and conflicts on shared files were frequent, while 25 open PRs is out of reach at MWE scale.
- B. All three.
- C. None. The merge queue sorts conflicts out.

Evidence: six workers on a moving base produced six conflicting PRs (E2 10-15); hot shared files conflicted three to four times a day (LL §1.5); seven concurrent `ui` landings held 3 lanes for 4 h, which led to FILL_AREA_CAP=2 on 12-17 (LL §1.5).

**F4-Q7. Does the experiment's row-source ladder survive?** The ladder was the
order in which a tick created rows: alerts, ended waits, planner, quality work,
CI measurements ([§1.2](../05-glossary.md#12-launch_queue)).

- A (**recommended**). No. The core creates rows when their events arrive, and the total order decides launches. The order in which generators are consulted when the queue is dry is flow 11's. Why: a creation order adds nothing when creation is event-driven.
- B. Keep it as the consult order of the generators when the queue is dry.

Evidence: the ladder was a prose step (`do: create N queued rows ... then rerun`) with no check that it ran (CL §2).

### Settled from evidence instead of asked

- A focus or filter changes order, never whether slots fill (verified, `feedback_loop_never_idles.md`, LL §2.3).
- Merge-queue depth does not throttle launches. That rule was reversed because it drained slots overnight (verified, LL §1.2).
- Fixed launch caps fail and ignoring load fails too. The user rejected `BATCH=6`, the radius budget of 12 and the host-load hold (LL §1.4), and the 12-17 overload (load 106 on 40 cores) followed (V A11). Measured reservations answer both (confirmed, G3, J56).
- P0 does not kill running work to make room. It sorts first and waits for a reservation, because the 12-17 overload was a fixer loop (confirmed, J56).
- The code's hard STOP blocks P0 too, unlike §1.2. The skeleton has no fixers, so this is harmless now, but the MWE must add the exemption (verified, `crates/fc-domain/src/rules/dispatch.rs`).

## Flow 8: recovery and resilience (minimal)

### What flow 8 must honour

- The core runs on a separate small always-on VM, not the user's desktop or WSL (confirmed 2026-12-19). Postgres runs on the user's server and the core VM is stateless (confirmed, G16).
- While Postgres is down the core waits, the daemons spool, and the user gets an alert (confirmed, J64; [02-constraints.md](../02-constraints.md#resilience)).
- Coming back from a dead machine needs no human step (principle 4). The external watchdog restarts the core and notifies ([06-building-blocks.md](../06-building-blocks.md#external-watchdog)).
- Re-attach is in the daemon protocol. The MWE kills and relaunches every running attempt on re-register, cause `core-restart`, not counted (confirmed, G17, batch 7; J78).
- On a usage-limit hit the core reads the reset time from the limit error and resumes automatically (confirmed 2026-12-19). A stale usage feed is a hard fail (confirmed 2026-12-20).
- Crash consistency is proven by fault-injection tests (confirmed, J50). Every input is recorded before use (confirmed, J47).

### What the skeleton code does today (J88)

- The restart order is: load projections and append `core.booted`, accept re-registrations, resume GitHub intents by reading back first, then tick ([04-strategy.md](../04-strategy.md#skeleton-specification)).
- A host from an earlier boot is not placed on until it re-registers (`accepts_placements`). Host silence counts from the later of the boot and the host's last message.
- A limit holds its pool in `stop` until `reset_at`. After the reset, a sample older than USAGE_FRESH (20 min) makes the pool `stale`, so launches resume at the first fresh probe sample after the reset (verified, `Pool::state` in `crates/fc-domain/src/state.rs`).
- There is no watchdog and no notification yet.

### Questions

**F8-Q1. What restarts the core, and what reports the core VM itself down?**

- A (**recommended**). A system-level systemd service (`Restart=always`, not a user unit) on the VM, plus an off-VM dead-man's switch. The core pings an outside check every minute, and the outside service notifies when the pings stop. Why: a machine cannot report its own death.
- B. systemd only. The core sends a notice when it boots ("restarted after X h").
- C. A work host's daemon watches the core and notifies.

Evidence: the experiment's watchdog was a systemd user timer and died with the WSL slice (V A8); on 12-09 a silent death lasted 17.9 h while 24 "still unattended" wakes fired with nobody listening (E3; M §1).

**F8-Q2. Which channel should reach you when a human step is needed?**

- A (**recommended**). A push service you already use on your phone. Why: the experiment's restarts waited hours to days for someone to notice.
- B. Email.
- C. A GitHub issue in the factory-core repo.
- D. The UI only. This cannot report a core that is down.

Evidence: the 12-05 limit reset 6.75 h before anyone restarted (M §1); the 12-12 stop lasted 103.2 h (M §11).

**F8-Q3. Must a work host recover from a power-off with no human step in the
MWE?**

- A (**recommended**). Yes. The daemon is a system service that starts at boot (WSL started by a Windows boot task, systemd enabled in WSL), and the core relaunches killed attempts when it re-registers. Why: the 12-13 and 12-18 power-offs each needed the user to restart work.
- B. No. Only the core VM recovers unaided. A powered-off desktop waits for the user.
- C. Run the MWE's work on the core VM so the desktop does not matter (see J52-Q2).

Evidence: after the 12-12 stop the user restarted 12-16 and relaunched by hand 7 workers dead since 12-12 (E3 §6; V E); `systemctl --user` units die when the WSL login closes (12-01, E3).

**F8-Q4. What happens when the core crashes again right after each restart?**

- A (**recommended**). systemd restarts it with backoff. After N restarts in M minutes it stops and notifies. Why: a crash loop on a bad version or a poison event repeats forever and hides the cause.
- B. Restart forever and notify each time.
- C. Roll back to the previous version. This is step 3's probation rollback (confirmed), which the MWE does not have yet.

Evidence: the v0.2.0 tag was burned by a migration race and v0.2.1 shipped 19.25 h later (E3 12-10), so a version can fail at startup.

**F8-Q5. Which host runs the usage probe in the MWE?** Launches resume at the
first fresh probe sample after a reset, so the probe's host decides whether
resume needs anyone.

- A (**recommended**). A daemon on the always-on core VM, which needs Claude Code and the subscription login there. Why: resume then does not depend on the desktop being on.
- B. The desktop work host. Resume waits until the desktop is up.
- C. Both. The first fresh sample wins.

Evidence: usage limits were the largest downtime cause, 158.8 h against 17.9 h for session deaths (M §1; V A2); on 12-12 the watchdog's one headless attempt hit the limit and never retried after the reset (E3 §2; CL §4).

### Settled from evidence instead of asked

- Usage exhaustion, not session death, is the downtime to design for (verified, M §1: usage 158.8 h, STOP 114.1 h, unknown 49.1 h, session death 17.9 h).
- Every reset and power loss in the experiment needed a human restart, including 11-10's "The weekly limit should have reset, lets start again" (verified, DS §3 STOP #12; E3 §6). Resume must be a rule re-evaluated every pass, not a one-shot attempt. The code already does this, because `Pool::state` is recomputed on every pass (verified, code).
- A crash relaunches fresh, never resumes. The 10-31 WSL crash recovery relaunched workers fresh (verified, E2 10-31), which matches the confirmed kill-and-relaunch.
- GitHub changes missed while the core is down are caught by the next poll. There are no webhooks, and one query per repo reads every open factory PR ([flow 6 §6](flow-06-landing.md#6-reading-github-the-truth-the-cadence-the-rate-limit-s)).
- Local-file state was lost at power-off (uncommitted briefs and 2,045 unpushed trail lines on 12-18, E3 §6; `decisions.md` found empty on 11-14, LL §3.2). The store on Postgres with the core as its only writer removes that class (confirmed, D-f1).

## Flow 11: generators, milestones and goals (minimal)

### What flow 11 must honour

- A generator is a config item, not code. Each has its own cadence and default priority and also runs when the queue is dry (confirmed, J4). With no priority it defaults to P3 (judgment, [§1.17](../05-glossary.md#117-generator)).
- Generated rows sort in the filler band unless the outranking set or the user raises them. The planner's rows are goal work, not filler (confirmed, J19, J40). Follow-ups come from typed results and are not a generator (confirmed, round 4).
- Milestones are a linear sequence of goals, with an optional auto-proceed condition: `release(...)`, `hard-stop` or `continue` ([§1.18](../05-glossary.md#118-milestone)). Non-maintenance work, the user's requests included, becomes or joins a goal (confirmed, round 9).
- Goal states are `open`, `closing` and `closed` (confirmed, J26). Every goal has an exit check, the agent check by default (confirmed, G21). Static checks come from a closed predicate set plus `repo_check` (confirmed, G25). A failed check sends the goal to the planner for a re-plan, and a redesign decision if the planner proposes nothing (confirmed, J43).
- Proposed goals follow the ingest flow. Clear input becomes a goal, unclear input becomes research and then a decision (confirmed, rounds 7b and 8b; J48). No config carries free code ([02-constraints.md](../02-constraints.md#no-free-code-in-config)).

### What the skeleton code does today

Nothing. The skeleton has no goals, so every task is created with
`--maintenance`. The `exit-check` payload is defined for the MWE in
[flow 5 §5.4](flow-05-jobs-and-runtimes.md#54-exit-check-payload-mwe-flow-11).

### Questions

**F11-Q1. Which generators run in the MWE?**

- A (**recommended**). The planner only. It decomposes the goals you type in. Quality review, security review and e2e growth wait for v1. Why: the MWE's job is goal work, and only the planner's output is goal work.
- B. The planner, plus a daily quality review.
- C. None. You type goals and tasks.

Evidence: the quality review ran 7 times from 10-27 to 11-12 and then stopped, and its 11-12 run alone made 27 rows (M §4); Haiku sweeps had 58 % false positives (LL §5.3).

**F11-Q2. Which fields does a generator's config carry in the MWE?**

- A (**recommended**). `id`, `kind` (a built-in job kind), `enabled`, `cadence`, `priority`, `goal_rule` (link a goal, or maintenance) and `max_open`, the most non-terminal rows it may have emitted at once. Why: restraint becomes a field, not prose. `max_open` limits row creation, not launches.
- B. The same fields without `max_open`.
- C. `kind` and `enabled` only. Cadence and priority stay fixed in code for the MWE.

Evidence: 34 of 158 open rows were already done at the road-to-MWE re-estimate (DS §7), so generated rows go stale.

**F11-Q3. In what form is a cadence written?**

- A (**recommended**). An interval (`every: 24h`) plus named triggers (`on_dry`, `milestone_without_open_goal`). Why: this covers every confirmed example: security weekly, quality daily, the planner whenever a milestone has no open goal.
- B. A cron expression plus `on_dry`.
- C. `on_dry` only, for the MWE.

Evidence: J4's examples ([§1.17](../05-glossary.md#117-generator)).

**F11-Q4. How soon may a generator run again when the queue is dry and its last
run produced nothing?**

- A (**recommended**). Each generator has a minimum interval between dry runs, 6 h by default. While it waits, the `idle_reason` is "shortage of useful work". Why: the experiment's 6 h held, and a planner run is a complex-tier job.
- B. Exponential backoff after each empty result.
- C. On every pass while the queue is dry.

Evidence: harvest and planner ran at most once per 6 h when fewer than 4 rows were eligible (T-3316, E3); planners T-3634, T-3667 and T-3691 each found "the spec yields almost nothing buildable now" ([§1.19](../05-glossary.md#119-goal)).

**F11-Q5. How are repeated generator findings kept from becoming duplicate
rows?**

- A (**recommended**). Each emitted item carries a structured `dedupe_key` (a finding fingerprint or a spec id). The core refuses a row whose key matches a non-terminal row and adds the new evidence to that row. Why: this is the rule `late_red_of` and `regression_of` already follow.
- B. No dedupe in the MWE.
- C. The generating job reads the open rows and avoids duplicates itself.

Evidence: about 29 rows rebuilt work that was already merged ([§1.19](../05-glossary.md#119-goal)); UI-145 was claimed 3 times in 3 h (E3 12-11).

**F11-Q6. Does the MWE have milestones, and what ends the first one?**

- A (**recommended**). One milestone with `hard-stop`: when its goals close, nothing pulls new goal work until you proceed it. Why: you review before the factory picks the next scope.
- B. A sequence of milestones with `continue`.
- C. No milestones in the MWE. All goals sort in one band.

Evidence: v0.1 bars that failed were accepted by decision with numbers, not waived (D-395, E3 12-04/05); order 11 set an automatic release start on 12-09 (DS §3).

**F11-Q7. May the planner propose goals in the MWE?** Proposing goals is
confirmed (round 7), and proposals follow the ingest flow.

- A (**recommended**). Not in the MWE. It decomposes your goals and adds tasks to open goals. Why: unclear proposals need research rows and decisions, and the spec yields little that is buildable.
- B. Yes, through the ingest flow.

Evidence: the spec has 6 real designed sections and 27 "Not built yet" claims ([§1.19](../05-glossary.md#119-goal), verified survey 2026-12-19).

### Settled from evidence instead of asked

- A generator scheduled by prose fades and one scheduled by code does not. The quality review stopped after 11-12 because it was "only prose" (verified, M §4; `06-turning-points.md` TP4).
- Generator output is mixed in value. Playbook 11 found a CRITICAL bug, the exit-check audit retired 7 rows, and Haiku sweeps had 58 % false positives (verified, M §5; DS §7; LL §5.3). This supports the confirmed filler band and the retro's review of generators.
- The exit check in the MWE is the agent check unless a static predicate fits. G21 confirmed the default, and flow 5 §5.4 defines the payload for the MWE.

## J52: the remaining MWE cuts

Proposed by Fable on 2026-12-19, not applied ([04-strategy.md](../04-strategy.md#steps); J52).

**J52-Q1. Are goals typed in by you, not ingested, in the MWE?**

- A (**recommended**). Yes. Why: ingest's unclear path needs research rows and `held` decisions, and most input is expected to be unclear.
- B. No. Ingest is in the MWE.

Evidence: your v0.1 feedback went straight to rows and decisions, never into the spec ([§1.19](../05-glossary.md#119-goal)).

**J52-Q2. Where does the MWE's daemon run?**

- A. On the core VM only.
- B. On the desktop work host only.
- C (**recommended**). Both. The core VM's daemon runs the usage probe and light jobs, and the desktop runs builds. Why: the probe on the always-on host keeps resume unaided (F8-Q5), and Rust builds need the desktop's cores.

Evidence: Claude Code 2.1.353 is verified on the work host (`STATUS.md`); the core VM is "small" (confirmed); the experiment's sandbox allowed at most 6 concurrent cargo builds (`sandbox-slot.sh`, T-3007, E3).

**J52-Q3. Does the MWE cut the fixer ladder to a single round?**

- A. Yes. After one failed round the task escalates to a redesign decision.
- B (**recommended**). No. Keep the ladder from [flow 1 §4](flow-01-task-lifecycle.md#4-the-fixer-round-ladder). Why: the investigator is already in the MWE ([flow 5 §5.3](flow-05-jobs-and-runtimes.md#53-investigator-payload-mwe)), so the cut saves little, and a single round would turn most red PRs into decisions for you.
- C. Yes, and the driver clears what remains with `core task unstick`.

Evidence: red PRs got a fresh Opus investigator after about 3 fix rounds, never a question to the user (user, 2026-11-19; `fix-unattended.sh`, T-2131; LL §5.4); the earlier two-round "set blocked and ask" rule was replaced by the ladder (user, 2026-11-19).
