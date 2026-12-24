# STATUS

**Current phase: build step 2, the cut-down MWE** (started 2026-12-22). The user
signed off flows 2, 4, 8 and 11 that day ("All good"), which opened its code gate.
Build step 1, the walking skeleton, is on `master` and ran live on 2026-12-20
(`docs/skeleton-run-2026-12-20.md`). What it left open is item 2 of "Pending work".

**To take over:** read this section, "Open", "The MWE build plan" and "Pending work", then
`DESIGN.md`, `ARCHITECTURE.md` and the Driver section of `docs/06-building-blocks.md`.
`DESIGN.md` is the index of the design. A code gate opens per build step, once the flows
that the step needs are signed off (round 12, 2026-12-19). The driver's working notes
(who is building what, notes for the next report) are in
`~/.claude/orchestrate/factory-core-mwe/progress.md` on this machine, and the decision trail
is `.audit/mwe.tsv`.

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
- **2026-12-13** — Flow 1 review answers (Q1–Q5). Full detail with the user's
  words in "Pending work" below; summary: `parked` arises when finishing needs a
  held decision, and the design should create a **follow-up task carrying the
  context** instead; **PR linkage must be a structured column, never string-scanned
  prose**; recovery from `blocked` stays **drop-only** (drop-and-recreate as
  universal recovery is a proposal needing design + historical verification);
  **no hard stop at the end of the fixer ladder** — escalation is a decision
  (redesign step), never a hard stop; a brand-new P0 fixer under usage `stop` is
  **created and queued, launched on window reset** (confirmed). (Drop-only was
  superseded 2026-12-19 by round 2's relaunch-cap classification and round 4's
  typed exits; `parked` removed in round 4.)
- **2026-12-13** — **Split the design docs now** (user chose "Split now"), before
  flow 2 is drawn. Agreed structure (Arc42-inspired, lean; formal Arc42 pass at
  formalisation):

  ```
  docs/
    01-introduction.md      principles (§0), user contract, goals
    02-constraints.md       runtime-agnostic, resilience, no hand-edits, knob discipline
    03-context.md           system boundary, external systems, what dissolves (§5)
    04-strategy.md          deterministic core + typed jobs; the key forks; build order
    05-glossary.md          §1 vocabulary, one definition per term
    06-building-blocks.md   scheduler, job runner, lander, state store, UI, generators
    flows/                  one file per flow: flow-01-task-lifecycle.md ... flow-11-...
    decisions/              ADRs: D-f1, D-f2, D-rt, D-seat (+ resolved D-tier)
    07-open-questions.md    the judgment register + open forks
  ```

  `DESIGN.md` becomes the index. README's "how to continue" must be updated to
  match.
- **2026-12-13** — **Judgment audit folded into the split** (user chose "Fold
  into the split"): label every substantive decision in §1 and flow 1 as
  verified / confirmed / judgment; the register lives in `docs/07-open-questions.md`;
  the judgment list goes to the user for review; nothing stays silently decided;
  flow 1 is not marked final until the user has reviewed it.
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
  - **Applied to `docs/` the same day** (see the session log); the daemon-side
    details are judgment J97.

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
- **2026-12-20 — Hand-back of the build run** (driver session). Build step 1,
  the walking skeleton, is built, ran live and met its measures except the two
  this run excluded (record: `docs/skeleton-run-2026-12-20.md`). Branch
  `skeleton` (pushed; draft PR to `master`) holds the Rust workspace
  (`fc-domain`, `fc-store`, `fc-proto`, `fc-github`, `fc-core`, `fc-daemon`,
  `fc-cli`, `fc-testkit`; contract `ARCHITECTURE.md`), 244 tests passing,
  clippy clean, 1108 doc links 0 broken. Live: PR #2 and #3 landed through
  the merge queue (ruleset `factory`, applied by `core repo add`), one across
  a `kill -9` of the core; replay verified on 542 live events. Independent
  review of the foundation: 6 findings, all fixed with regression tests.
  MWE prep done: admission on measured peaks (J107, J108), alert clearing
  (J109), no ancestor `CLAUDE.md` (J110), start deadline (J111),
  `factory-mcp` `brief_update` (J112, J113); J106 keeps a spooled result
  across a re-register. Decision trail: `.audit/skeleton.tsv`.
  **Not verified yet:** the GitHub App token path (dev mode only); the
  deliberate usage-limit hit (J90); J110 and J112 in a real `claude -p` run;
  setup items 4 (backups), 5 (traefik TLS route), 9 (token expiry).
  **Next for the user:** review and merge `skeleton` (through the merge queue:
  `master` now has the `factory` ruleset); create the GitHub App (setup item
  3); answer the flow 2/4/8/11 batches in
  `docs/flows/questions-flows-02-04-08-11.md` (the MWE needs those flows);
  pick a time for the limit hit.

- **2026-12-20 — Quality gates in place of a code review** (user, 2026-12-20:
  "I dont review the code. Take inspiration from the quality gates of puddle
  to find out how quality was kept under control there"). Nobody reviews
  factory-core's code, so the gates carry all of it:
  `docs/08-quality-gates.md`, from `docs/research-puddle-quality-gates.md`.
  `scripts/check.sh` is the one entry point for hooks, agents and CI. Each
  gate runs in its own process and passes only by reaching its end, and a
  self-test proves that a failing gate fails the run. The gates are fmt,
  clippy (pedantic plus a restriction set, `#[expect(reason)]` only),
  cargo-deny, gitleaks, rustdoc, nextest with `retries = 0`, coverage
  (floors, a baseline that may only rise, every added line covered) and
  cargo-mutants on the changed lines, plus a reasons scanner and the
  doc-link check. CI has one required job, `gates`, on `pull_request` and
  `merge_group`, with the mutants spread over up to 40 shards. A nightly
  workflow opens an issue for each red job. The ruleset that `apply_settings`
  writes requires the configured checks (default `gates` and `review`) and
  blocks on CodeQL alerts of high severity or above. For pull request 4
  (the whole codebase), the test count grew from 244 to 602. Six flaky
  tests and two product races were root-caused and fixed. Coverage rose
  from 82.4 % lines and 78.8 % regions (50.9 % before continuous mode let
  killed subprocesses count) to 98.3 % and 95.6 %. 19 coverage exclusions
  and 9 mutant regexes remain, each with its reason (caps 40 and 40). On
  CI, 1,851 mutants in 62 shards: 1,534 caught, 287 unviable, none missed,
  in 22 minutes.
  Judgments J114–J122. **Proposals for the user:** J116 (a `review` job kind
  in the core) and J117 (pin who may post `gates` and `review`). Decision
  trail: `.audit/quality-gates.tsv`.

- **2026-12-21 — The review of pull request 4 and its fixes.** Three
  independent agent reviews returned `block`. Fixed on `skeleton`, each with a
  test that failed first: a pushed head could merge unattested, because the
  adapter took GitHub's auto-merge as pinned to the observed head (J125: the
  landing record keeps the armed head, and the core disarms); 10,000
  `follow_ups` in one result crashed the core on every restart (J123: at most
  20; J124: a pass that does not settle is recorded as `input.refused`, never
  a panic); the daemon signalled a stale process group id after a restart (it
  now signals a group only while a member carries the attempt's marker).
  Also fixed: a death waiting for the feed check ended uncounted on a
  re-register; a daemon message the core could not read stalled its host
  (J126); an `Assign` with an empty base (J127: the daemon resolves it); the
  TLS key's mode; a result resume that ran out of turns; two ways a failed
  spool write lost data; and three holes in the gates (J128). Notes not fixed
  are issues 6 to 13, labelled `review-pr-4`. `STATE_VERSION` is 9, so a
  stored projection is rebuilt from the events on the next boot.

- **2026-12-21 — The re-review of pull request 4 and its fixes.** Two
  independent agent re-reviews of the fix round returned notes. All thirteen
  were fixed on `skeleton`, each with a test or self-test case that failed
  first. In the core: a rule that faults on the clock no longer makes the
  store refuse every later input under its key (J131: the input is not
  recorded and the core stops, so the daemon replays it after the fix); a
  refused `brief_update` is answered `ok: false`; the core attests the death
  of its own `usage-limit` kill and stops the pool for 1 h when no reset time
  is known (J132); `core repo add` and the daemon hold a branch name to one
  rule, git's own (J133), so `release+1` is no longer a `Reject` on every
  `Assign`; a head the core's pending disarm took out of the queue is not
  `queue-failed`; an existing TLS key that others can read is set to 0600
  at start; one daemon test that lowers its file size limit has its own
  binary. In the gates: a racy coverage exclusion excuses the one line it
  names (J129); a gate that returns 0 early fails; a failing `git diff` no
  longer empties the mutants scope; `scripts/ci-workflow.py` holds the
  workflow, `check.sh` and the gates table of docs/08 together (J130); the
  coverage gate reads only a test run of its own tree. `STATE_VERSION` is
  10, because the fold of a PR observation changed, so a stored projection is
  rebuilt from the events on the next boot.

- **2026-12-22 — Answers to the flow 2, 4, 8 and 11 questions** (confirmed,
  user; `docs/flows/questions-flows-02-04-08-11.md`). Applied the same day to
  drafts of the four flows and to the shared docs (session log, 2026-12-22).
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
    for now, with the deploy handled later. Alternatively the
    `ssh root@claude-sandbox` host is also available for proper separation".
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

## Open

**The current list is `docs/07-open-questions.md`** (judgment register J1–J133 and
the flows' own judgments;
known gaps G1–G37, all resolved 2026-12-19; the forks, all decided). Only what
is truly open is listed here; everything resolved is in the "Decided" section
above and in that file's history.

- **Code gate passed (2026-12-20).** The user reviewed flows 1, 5 and 6 with
  J79–J99 and the flows' own judgments (F5-J1–J29, F6-J1–J13) and opened the
  gate. The review decisions are applied to `docs/`: J89 revised (the idle
  clock pauses during tool calls), the `claude -p` adapter corrected and
  F5-J18 revised, J97 revised (job streams as a second usage source), and
  new judgments J100–J105. The skeleton was built against
  `ARCHITECTURE.md`.
- **Flows 2, 4, 8 and 11 are signed off** (2026-12-22). The signoff names the end of the
  filler band (F4-J20). Two other readings of the user's answers are in the approved flows
  and stay judgments, because the user did not name them: F2-J18 (every `fundamental`
  decision is the user's) and F4-J21 (no STOP by the driver).
- **The MWE extensions of flows 1, 5 and 6** (2026-12-22) follow from the four approved flows.
  The signoff did not name them. Their headers list the places, and they are built as
  reversible judgments.
- **The twelve notes of issue 19** on those flows are settled in the docs, after the signoff,
  as reversible judgments (`docs/07-open-questions.md`, "The twelve notes of issue 19" and
  "The review of pull request 23" and "The second review of pull request 23"). Five of
  them change something that the user confirmed, and wait for the user's yes: a hold
  follows its dropped trigger where it can (F2-J9 on J20); a `done` trigger releases its
  hold with a new draft only when it did its work (F2-J9 on §1.7); "Most blocking" puts
  the decisions that hold the current milestone before the count of waiting rows (F2-J14 on
  F2-Q6); a goal whose exit check passes does not close while it waits for a decision
  (F11-J32 on round 7); and a dep on a `done` row of a replaced ruling is not met (F4-J19
  on §1.9). A random-walk model of flows 2 and 11 checked the rules about rulings, holds, goal
  rows, the exit check and the release run.
- **Four questions on scheduling wait for the user** (2026-12-22): the size of the first usage
  burst, who may drop a task, whether a STOP can end on a condition, and who may use the usage
  reserve. They are the
  [open questions of flow 4](docs/flows/flow-04-scheduling.md#open-questions), and none blocks
  the build.
- **The live run is done** (2026-12-23, allowed by the user that day). The core reviewed and landed
  three tasks in the public scratch repo `PuddleHQ/factory-trial`. Two needed a hand, for the gaps
  of issue 96, and the third the `unstick` that a `block` asks for. The record is
  `docs/trial-run-2026-12-23.md`. Its issues 96, 97, 99 and 100 are fixed on `master` (the email
  address of the login stays in the context of a run, flow 5 says why), and no live run has tried the
  fixes yet. The instance is stopped, and its data is in `.local/live` of the worktree
  `live-trial`. The same answer of the user covers workers that
  run as the OS user of the core, on the user's own repositories only.
- **Three questions on the review job wait for the user** (2026-12-23): which model reviews,
  whether anybody may overrule a wrong `block`, and how the user tells the core that a repo no longer
  requires `review`. They are questions 3 to 5 of
  [flow 6](docs/flows/flow-06-landing.md#open-questions), and their defaults hold until then.
- **One question on handovers waits for the user** (2026-12-24): whether a task stops by itself
  after many of them. Until then an alert comes at the fifth. It is in
  [flow 5](docs/flows/flow-05-jobs-and-runtimes.md#12-open-questions).
- **J52 is closed** (2026-12-22): the ingest is in the MWE, everything runs on
  this machine for now, and the full fixer ladder stays.
- **Reversible judgments still unconfirmed** (applied as defaults; for the
  user's information, not blocking): J42, J68, J69, J71–J76, J78, J79–J94,
  J95–J99 and J100–J105 (2026-12-20). J80 holds the stuck-task rules that STATUS recorded as
  proposed under decision B.
- **Skeleton setup verifications** (the checklist in `docs/04-strategy.md`
  "Skeleton specification", J92). Results, with the live run of 2026-12-20
  recorded in `docs/skeleton-run-2026-12-20.md`:
  - **Item 1, done 2026-12-20.** The org and the public repo:
    `PuddleHQ/factory-core`, integration branch `master`.
  - **Item 2, done 2026-12-20** (verified, live run). `core repo add` created
    the ruleset `factory` (id 30055378) on `master` with the merge queue and
    the required check `checks`, and turned on auto-merge and the deletion of
    merged branches. `ci.yml` runs on `pull_request` and on `merge_group`.
    Pull requests 2 and 3 merged through the queue. The fallback merge of J84
    did not run.
  - **Item 3, dev mode only, 2026-12-20.** No GitHub App exists. The live run
    used the `dev` credential mode (J105) with the user's `gh` token (scopes
    `repo` and `workflow`). That token sufficed to create the ruleset, set the
    repo settings, open pull requests and enable auto-merge. Whether the
    App's permissions suffice (J95) is still unverified.
  - **Item 4, skipped for the local run, 2026-12-20.** The run's Postgres was
    the bundled 19.0.0 with its data in `.local/live/pg`, without a snapshot
    or a dump. The check (J64) waits for the user's server.
  - **Item 5, local TLS only, 2026-12-20.** The daemon and the CLI reached the
    core on `127.0.0.1:7443` over TLS with the development CA that the core
    generates. No traefik route exists, and no gRPC health call ran from
    another host.
  - **Item 6, verified 2026-12-20** for the user's account. The daemon
    reported `claude-cli` 2.1.353 as available, and three `claude -p`
    attempts ran on the subscription login.
  - **Item 7, verified 2026-12-20**, except whether an idle refresh sees usage
    spent elsewhere. The live run adds one condition: the probe's directory
    must be outside a git repository.
  - **Item 8, verified 2026-12-20** (the stream-json mid-run input).
  - **Item 9, not applicable in the dev mode, 2026-12-20.** The dev token has
    no expiry (`token.minted {expires_at: null}`). The request for a fresh
    token before a push ran twice. The 1 h expiry and the refresh when under
    10 min remain are App mode only.
  - **Item 10, not done.** The deliberate usage-limit hit (G33, J90).

## Pending work (the resume plan, in order)

Done (details in the session log): the docs split and the judgment audit;
the Q1–Q5 answers; the Q3 historical check (G15); closing every known gap
(G1–G37); the review of the reversible defaults; applying round 9, the review
fixes and the walking-skeleton points (2026-12-19); drafting flows 5 and 6
(2026-12-19); the flow 5/6 cross-check and the skeleton specification
(2026-12-20); applying the 2026-12-20 "Conflicts" answers and J32 (2026-12-20);
the usage probe and the final-review fixes (2026-12-20); the user's review of
flows 1, 5 and 6, which passed the code gate, and applying its decisions
(2026-12-20).

1. **Build the MWE** by the plan below.
2. **Skeleton leftovers** (J92): setup items 3 (GitHub App), 4 (backup), 5 (remote TLS), 9
   (token expiry) and 10 (the usage-limit hit, J90, which needs the user's yes first), and the
   open items of the [run record](docs/skeleton-run-2026-12-20.md#open-items). Item 4, a job
   that reads the user's `~/.claude/CLAUDE.md` and the identity on commits belong to unit 16.
3. **Operate the MWE** as its user until the handover
   ([Driver](docs/06-building-blocks.md#driver-bootstrap-operator)).

### The MWE build plan

Each unit is one or a few small pull requests, and each leaves `master` working. A unit
starts when the units it needs have merged. Agents build in worktrees under
`~/repos/factory-core-wt/`, one branch `mwe/<unit>` each. An agent that did not write the
change reviews it. The driver posts the verdict and puts the pull request in the merge
queue. The state of a unit is the state of its pull request, so this table names no states.
A unit is done when its pull requests have merged and none of its issues is open. Merged on
2026-12-22 and 23: 1 (#22), 2 (#23), 3 (#26), 4 (#24), 5 (#31), 6 (#54), 21 (#39), 22 (#28,
#65), 24 (#78), and parts of 7 (#37, #38, #46, #50, #52, #60, #87) and 8 (#44, #45, #53, #61, #63,
#67, #73, #76, #81, #84, #95). After #84 came fixes in landing and reviewing: #90, #91
and #94, which the live run waited for, and #93. Fixed since 2026-12-24, from the live run and from
the reviews of the landing changes: an armed head that GitHub does not queue (#102), a repaired pull request that
waited for its next read (#106), pull requests that waited in silence (#108), the user's memory
notes in a run and a usage probe that outlived its daemon (#103), and the trust dialog of the
probe (#107). Since #110 a landing STOP takes out the heads that the core armed. A head that
the queue fails between two polls counts as failed (#114). The daemon limits its read of the
pushed head and cleans up after a host that was lost (#117), and it ends a leftover process that
hides its environment (#118). A `finish` that names no branch
no longer closes a row whose branch holds work that is not merged (#123; F5-J83 names the gaps).
Three weaker reads of GitHub stay open as issue 121. The gates hold on a busy machine (#119): when
only a late test catches a mutant, that test runs again alone, without and with the mutant. A new
test should take less than 15 s.
#68 is outside the units: no message of a daemon is too large to pass (issue 56). When two pull
requests are to land together, build and test their merge first. On 2026-12-23 the queue threw
one out, because a new test of the other called a helper with its old arguments.

**Unit 7, in order:** the docs (#37), replay by rules version (#38), the board (#46),
`changed_files[]` (#50), `Binding` with `queue.held` (#52), `fill.stopped` with its alerts (#60), edges,
`core task remove-dep` and `core task drop` (#87), the commands `core stop set` and `core stop clear`
for a hard and a landing STOP (#111), overlap and the area cap (#115), the scopes of a STOP for a host
tag, an area and a class of tasks (#120, F4-J54 to F4-J58), pacing (#122, F4-J59 to F4-J64), and the
total order with `core task set-priority` (F4-J65 to F4-J69) and `core queue` (F4-J71 to F4-J75) are
built. That was the last part of the unit. The alert `idle` asks each open row whether its wait ends by
itself (F4-J57). Every STOP on a launch holds `core task unstick` too, and so does pacing (F4-J33).
From `fill.stopped` on, the parts are separate modules.

**Versions.** `STATE_VERSION` and `RULES_VERSION` are taken in the order of landing: a branch
takes the next free number when it is rebased. After the first raise of `RULES_VERSION`, run
`tools/dev-live.sh replay-check` again on the log of 2026-12-20. On 2026-12-23 it differed at
event 77: clearing an alert came after that log, and the log still counts as version 1. After
the raise the check says NOT CHECKED (exit 2) there, which is expected and is no pass.

The rules for every agent are in `.audit/mwe-standing-orders.md`, and the reviewers' brief is
`.audit/mwe-review-brief.md`. What the code lacks is listed in
[ARCHITECTURE.md](ARCHITECTURE.md#what-the-mwe-flows-change). A pull request that builds a row
of that list removes the row.

| # | unit | builds | needs |
|---|---|---|---|
| 1 | `gate-scripts` | issues 15, 16 and 18: the review status on the queue commit, a self-test that cannot touch the real repo, a stricter workflow check | — |
| 2 | `flow-notes` | issue 19: the twelve notes, and the findings of their review, in the docs | — |
| 3 | `daemon-runs` | issues 5 and 11: every run can be killed, and cleanup works after a commit | — |
| 4 | `github-adapter` | issues 7, 12, 14 and 17 | — |
| 5 | `taskless-jobs` | jobs without a task, with a subject, a priority and a result per kind (flow 5 §1.1, flow 4 §1) | — |
| 6 | `failed-effects` | issues 6 and 8: an effect that fails for good is recorded and raises an alert; a superseded kill is owed until answered | 4, 5 |
| 7 | `scheduling` | flow 4, with `changed_files[]` in the GitHub reader (flow 6 §1): edges, the total order, the gates, pacing, `queue.held`, `fill.stopped`, its alerts and commands, `core task drop`, and the STOP and pacing gates on `core task unstick` (F4-J33). Before any rule changes: replay by rules version (F5-J38). What needs facts of a later unit is in that unit's row | 2, 4, 5 |
| 8 | `review-job` | flow 6 §3: the `review` job, the judgment record (flow 2 §1.4), its status, green on the core's own verdict, closing the PR of an ended row; issues 13 and 36. In the order [below](#unit-8-in-order) | 2, 4, 5, 21; of 7 the rules version (F5-J38), `gh.pr_observed` v3, the held `unstick` (F4-J33) and `core task drop` (F4-J24) |
| 9 | `fixer-ladder` | flow 1 §4 and flow 5 §5.3: `fix_of` rows, the rounds, the investigator, the redesign decision it raises; the fixer exemptions of flow 4 §4 and failing signals in its order; the first wait of issue 32 | 7, 8, 10 |
| 10 | `decisions` | flow 2 §1 to §6, §8 and §9: `questions[]` and `follow_ups[].needs` in results, what a follow-up inherits, raise, draft, gate, judge, carry, the driver's commands, the two views; in flow 4 the filter on decisions in force and the `judge` gate | 2, 5, 7, 8 |
| 11 | `replace-ruling` | flow 2 §7: replacing a ruling, with a random-walk test, and its edges in flow 4 §2 | 10 |
| 12 | `goals` | flow 11 §6 to §8: goals, milestones, the planner, the exit check; in flow 4 the milestone filter, the milestone and goal keys of the order, and the refusal and the alert of F4-J22 | 7, 10 |
| 13 | `ingest` | flow 11 §5, and its research rows in the test of F4-J22 | 11, 12 |
| 14 | `generators` | flow 11 §2 to §4: the planner's survey, the quality review, duplicates; in flow 4 generated rows and security severity in the order, `match-held`, and the generator facts of a shortage | 12, 13 |
| 15 | `release-run` | flow 11 §8, and the release workflow of factory-core; its release rows in the order of flow 4 and in the test of F4-J22; the second wait of issue 32 | 12 |
| 16 | `recovery` | flow 8: the wait for Postgres, the clock gap, the crash-loop guard, service units, surgery, backup and restore. The service units need root, and the boot task, `.wslconfig` and the power setting are on the Windows side: the user runs those steps | 2, 6 |
| 17 | `decision-page` | the minimal decision page in SvelteKit (flow 2 §12) | 10 |
| 18 | `state-size` | issue 10: the cost of a pass and of a write | 7 |
| 19 | `direct-merge` | issue 9: a repo without a merge queue. Factory-core has one, so this comes last | 8 |
| 21 | `landing-gaps` | issues 29 and 30, before unit 8: what the core believes about auto-merge, and GitHub answers of the wrong shape | 4 |
| 22 | `run-end` | issues 25 and 35: a run ends when its runtime exits, also when another process holds its stdout | 3 |
| 23 | `gate-leftovers` | issue 33 | 1 |
| 24 | `kill-deadline` | issue 64: a kill that an online host never answers ends at KILL_DEADLINE, with the reservation kept and the alert `kill-unanswered` until the daemon says that the run is over (flow 5 §7.7). Open for the user: whether the core gives the room up without that word | 3, 6 |
| 20 | `directives` | flow 5 §8.2: the checkpoint directive at TURN_BUDGET, so that a long run hands over instead of dying. Built (F5-J100 to J105), but for the resume-readiness check, which needs `mechanical` jobs. No live run has tried it | 3 |

#### Unit 8, in order

Each row is one pull request. The rules are in the flows, and the tests of each are the group
with its number in
[flow 6 §3.5](docs/flows/flow-06-landing.md#35-tests-that-the-code-must-have-mwe). The rows are
in build order, and the numbers are only names. **Row 10 comes before row 9.** From row 9 on the
core reviews by itself, and a task goes from `core task add` to its merge with no human
review. In the other order, the core would arm on GitHub's `review` status between the two,
and a forged status would then land a PR that nobody read. In this order it arms nothing
between the two on a repo that requires `review`, except after a verdict that a test asked
for. The two do not land as one pull request, because each is large and can be tested without
the other.

| PR | builds | rules | needs |
|---|---|---|---|
| 1 | the judged commit from GitHub, no empty diff, the time limit (issue 36), and `protocol_minor` 1. Merged as #45 | [flow 5 §3.10](docs/flows/flow-05-jobs-and-runtimes.md#310-worktrees), F5-J39 to J41 | — |
| 2 | the rejects that count. Merged as #73 | [flow 5 §7.1](docs/flows/flow-05-jobs-and-runtimes.md#71-causes), F5-J42 | the rules version |
| 3 | the cancel. Merged as #73 | [flow 6 §3.1](docs/flows/flow-06-landing.md#31-the-review-job-mwe), F6-J30 | 2 |
| 4 | the cleanup of a judged directory, with `cleanup.requested` and `cleanup.done` v2. Merged as #63 | [flow 6 §8](docs/flows/flow-06-landing.md#8-cleanup), F6-J31 | 1 |
| 5 | jobs without a task in `core status`, the review of each PR, and `core judgment show`. Merged as #76 | [flow 5 §11](docs/flows/flow-05-jobs-and-runtimes.md#11-ui-view), [flow 6 §14](docs/flows/flow-06-landing.md#14-ui-view), [flow 2 §1.4](docs/flows/flow-02-decisions.md#14-judgment-record) | 6 for the verdicts |
| 6 | `judgment.recorded`, the cap on findings and the limit of each text. Merged as #53 | [flow 2 §1.4](docs/flows/flow-02-decisions.md#14-judgment-record), [flow 5 §5.6](docs/flows/flow-05-jobs-and-runtimes.md#56-review-payload-mwe), F2-J22 to J26, F5-J43, F5-J49, F5-J50 | the rules version |
| 7 | the GitHub calls: read and post a status, close a PR. Merged as #61 | [flow 6 §3.3](docs/flows/flow-06-landing.md#33-the-posted-status-mwe), [§7](docs/flows/flow-06-landing.md#7-done-semantics) | `gh.pr_observed` v3 |
| 8 | the posted status. Merged as #67 | [flow 6 §3.3](docs/flows/flow-06-landing.md#33-the-posted-status-mwe), [§6.1](docs/flows/flow-06-landing.md#61-effects-that-keep-failing-s), F6-J28, F6-J29, F6-J42 to J45 | 6, 7 |
| 10 | green, red and P8 from the core's own verdict, and `review-mismatch` (issue 13). Merged as #81 | [flow 6 §1](docs/flows/flow-06-landing.md#1-objects), [§3.2](docs/flows/flow-06-landing.md#32-who-can-post-the-review-status-mwe), F6-J16, F6-J27, F6-J32, F6-J60 to J63 | 6, 8 |
| 9 | the rule that creates the job, the end of `job.requested`, and `protocol_minor` 1 for a judged head. The subject comes from the observation, 40 lower-case hex digits. Merged as #84 | [flow 6 §3.1](docs/flows/flow-06-landing.md#31-the-review-job-mwe), F6-J24 to J26, F6-J34, F6-J35, F6-J54 to J58, F5-J44 | 1 to 4, 8, 10; the held `unstick` of unit 7 (F4-J33), for test 9.14 |
| 11 | the last verdict and the task as files, the checks of `previous`, `maxItems` on `previous`, a limit on the task text that the `Assign` carries, and `protocol_minor` 2. Merged as #95 | [flow 5 §3.10](docs/flows/flow-05-jobs-and-runtimes.md#310-worktrees), [§5.6](docs/flows/flow-05-jobs-and-runtimes.md#56-review-payload-mwe), F5-J44 to J46, F5-J65 to J67 | 9 |
| 12 | closing the PR of a row that ended, which `core task drop` needs for a PR that no review can judge. Built, but for the `fix_of` rule of unit 9 | [flow 6 §7](docs/flows/flow-06-landing.md#7-done-semantics), F6-J14, F6-J140 to J146 | 7, 9; `core task drop` of unit 7, for test 12.7 |
| 13 | the proof: the fault suite and one live run. Both built. The fault suite found that two runs of one review could overlap, and that is fixed | [flow 6 §3.5](docs/flows/flow-06-landing.md#35-tests-that-the-code-must-have-mwe), group 13, F6-J150, F6-J151 | 9, 11 for the fault suite. The live run is done ([record](docs/trial-run-2026-12-23.md)); issues 96, 97, 99 and 100 came out of it, and are fixed |

A pull request that adds an event, changes the stored state or changes a rule raises the
version that belongs to it, and takes the next free number when it is rebased. The findings of a
`block` reach the fixer with unit 9, and `core judgment flag` comes with unit 10.

**Milestones for the user's reports:** a task that the factory reviews and lands by itself
(8), a question that it answers or brings to the driver (10), a red pull request that it
repairs by itself (9), a goal that it plans, builds and closes (12).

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

## Session log

- **2026-12-13 — design kickoff.** The puddle-workspace dark-factory experiment
  (ended 2026-12-12/13) was distilled into the PuddleDarkFactory artifacts. The
  user's next-evolution plan was captured and the principles, flow list and
  formalization inventory aligned in chat. This session is ephemeral; all state
  relevant to continuing is in this folder.
- **2026-12-13 — §1 drafted.** `DESIGN.md` §1 expanded from the summary table
  into one full definition per term (§1.1–§1.16): enumerated values, legal
  transitions, detection rules with named knobs (LIVE_STAMP_H, BRIEF_COMMIT_MIN,
  STALE_BRIEF_H, RELAUNCH_MAX, TURN_BUDGET/CEILING, RADIUS_BUDGET, usage 90/70,
  load bands, disk floors, …) and a write owner for each. Grounded in
  lessons-learned §14, core-loop.md, traps.md, work/README.md and the frozen
  board/decisions-log. Five open questions recorded at the end of §1 and above.
  §1 is a draft awaiting user review, not final.
- **2026-12-13 — §1 review applied.** The user answered the five open questions,
  with a significant redesign in the answer to the knob set: standing orders
  dissolved into single-purpose knobs + default modes (hands-off, fill-to-cap),
  generators and milestones introduced, P0 tier added, four model tiers, tokens-only
  turn-budget fallback, defaults confirmed with a UI-visibility requirement.
  `DESIGN.md` updated accordingly: §0 principles 1/2/6/7, §1.2 ordering and fill
  mandate, §1.3 knob reference, §1.5 P0 + total order, §1.6 rewritten (`knobs`),
  §1.10 four tiers, §1.11 fallback, new §1.17/§1.18, §1 open questions rewritten,
  §2 flows table (3, 4, 10 updated; flow 11 added), §6 D-tier added. §1.17/§1.18
  are new drafts; §1 still awaiting final review.
- **2026-12-13 — §1 review round 2 applied; §1 final.** The user closed the last
  three open questions: generators become config (shape deferred to flow 11);
  milestones become a linear sequence with an immediate tier (un-milestoned tasks
  sort first after P0), cosmetic grouping, auto-proceed conditions and an import
  migration rule (order reconciled in §1.2/§1.5/§1.18); tier → model mapping is
  user-managed runtime config, Fable recorded as an Anthropic tier above Opus
  (§1.10; D-tier resolved in §6). §1 marked final; no open questions remain.
  Next: draw the §2 flows, starting with flow 1.
- **2026-12-13 — Flow 1 (task lifecycle) drafted.** `DESIGN.md` §2 now carries
  `### Flow 1 — Task lifecycle (draft)` after the flows table and the flow-5 note;
  the flow-1 row of the table is marked drafted. It covers, end to end: creation
  (row sources and their priorities, what a row must carry per §1.3/§1.4/§1.5/
  §1.9/§1.12/§1.18, creation refusals); the §1.1 state machine with the trigger/
  guard/checks per transition and the proposer split (job typed results propose,
  core initiates everything else); detection rules with predicates and knobs
  (`dead` five-evidence liveness test, `stale-running`, `waiting-on-pr`,
  `checkpointed` planned death, `red` PR/develop/late, `conflict`); the fixer
  round ladder (fresh fixer per round, distinct-heading counting, 3 rounds →
  investigator and not the user, re-arm/re-land limits, done gates, capacity
  exemptions); relaunch-not-resume (fresh from the brief, RELAUNCH_MAX 2 then
  blocked, planned deaths not counted, resume has no code path); archive (event
  log kept, build output cleaned the same tick); the UI view per state; and 20
  refusal rules generalizing the fill-to-cap binding-constraint pattern. Grounded
  in lessons-learned §5/§10.2/§14, core-loop.md, traps.md, work/README.md and the
  frozen board-archive/decisions-log (T-757/T-860, T-499/T-506/T-507, T-2870,
  T-2072, T-3029, T-1021). Five open questions recorded at the end of the flow
  and above (Q1–Q5). Flow 1 is a draft awaiting user review — not final.
- **2026-12-13 — Flow 1 review answered; session wound down.** The user answered
  Q1–Q5 (full detail above) and gave two structural directives: (1) a confidence
  critique — steering nearly every question undermines trust in silently-decided
  items, so the three-label working agreement was adopted; (2) one big doc is not
  the way — split into per-topic docs now, Arc42 as inspiration at formalisation.
  The user chose "Split now" and "Fold the audit into the split". The `parked`
  history was verified (user's memory confirmed). No document changes were made
  after `f35fde6` — the split, the audit and the Q1–Q5 application are all still
  pending; the resume plan is "Pending work" above. Last commit: `f35fde6`.
- **2026-12-19 — `DESIGN.md` corrected after validation (no split yet).** Applied
  the 2026-12-19 validation findings and user answers, and the 2026-12-13 Q1–Q5
  answers, in place. Verified against puddle-workspace at `816608f5f` (read-only;
  `git show`, the checkout itself had moved on to `27b7887b1`, with no change to
  `fill-to-cap.py`/`health.sh`): radius budget off since 12-01 (`44b8ac66f`),
  `FILL_AREA_CAP` 2 (`dd33402d6`, T-3628), `FILL_HOST_LOAD=ignore` (`1b4bb55ed`),
  `FILL_BATCH` 1000, scratch 300/450 GB (`52d3a8dac`), weekly pacing on
  (`fe3ea9421`), autonomy boundary (`work/memory/feedback_orchestrator_merges_every_pr.md`).
  Changed: Origin line and every "frozen" (the workspace is live); §0 principle 4
  (core on a separate always-on VM, with evidence); user contract (autonomy
  boundary, hands-off permanent); §1 header (reopened 2026-12-19, list of changed
  subsections); §1.1 (structured `prs`, stale brief = alert, relaunch-cap
  investigator classification, `parked` judgment); §1.2/§1.5/§1.17/§1.18
  (generator/harvest rows must target a milestone; immediate tier only from
  user/alert/decision sources; fixes the §1.17 "never preempt" contradiction);
  §1.3 rewritten (host tags, measured p90 reservation, live limits table, `user`
  class judgment); §1.4 rewritten (file overlap + area cap; radius budget as
  rejected history); §1.6 (`weekly_ignore` dropped, `release_go` boundary,
  hands-off permanent); §1.14 (pace + reserve, reset from the limit error, feed
  never trusted over an error, D-rt tension); §1.15; §2 flows table (flows 1, 4,
  8); flow 1 throughout (creation, state machine, detection, ladder Q4/Q5,
  relaunch cap, UI, refusals 7/20 revised and 21–24 added, questions section
  rewritten as answered/open); §6 D-rt + new "Known gaps" list; §7 stage A
  shadow mode. Left open: everything under "Open" above. Not verified in the
  trail: the 12-13 PC power-off (taken from the user's answer). `README.md`
  still says the workspace is "frozen" (not touched — out of scope). No commit.
- **2026-12-19 — design docs split (pending item 1 done).** `DESIGN.md` split into
  the `docs/` tree as a pure restructure (built by a script from `DESIGN.md` at
  `513f199`): `01-introduction.md` (status/origin, goals, principles, user
  contract), `02-constraints.md` and `06-building-blocks.md` (new, derived only
  from existing content), `03-context.md` (system boundary, external systems, §5
  + the §1.16 dissolved-artifacts table — one place only; the glossary links to
  it), `04-strategy.md` (core + typed jobs, the §6 forks table, §7 build order),
  `05-glossary.md` (§1.1–§1.18, one H2 per term with stable anchors such as
  `#114-usage_state`), `flows/README.md` + `flows/flow-01-task-lifecycle.md`,
  `decisions/` (D-f1, D-f2, D-rt with the flow-5 note, D-seat, D-tier-resolved),
  `07-open-questions.md` (judgment register seeded J1–J15 `unclassified`, open
  forks, known gaps G1–G15, resolved history: §1 open questions, flow 1 Q1–Q5,
  round 3). Round-3 answers folded into the glossary, each `confirmed
  2026-12-19`: reserve → §1.14 + §1.6 `usage`; outward-action allow-list → §1.6
  (after `release_go`) + user contract; STOP forms hard + scoped → §1.6 `stop`;
  briefs in core store → §1.15; upstream tracking → `06-building-blocks.md`
  (not designed) + G13. Removed from known gaps: G4, G8 and the time-boxed half
  of G5. Every cross-reference is a relative link; a link checker found all
  resolve. A lost-line check against `git show HEAD:DESIGN.md` found every
  non-blank line in `docs/` except 39 reworded headings, 16 rewritten
  pointers/links and the two §1.6 knob rows extended with round-3 answers.
  `DESIGN.md` is now a ~40-line index; README "How to continue" and "Layout"
  updated. Noted, not changed: §1.8 still lists "new public repos" as
  irreversible, while round 3 lets the factory create new repos alone.
- **2026-12-19 — judgment audit done (pending items 2 and 4).** Applied the
  round-4 answers (A–E under "Decided") and the evidence classifications for
  every register item, inline next to each decision with its label and citation
  (workspace HEAD `27b7887b1`). Glossary: §1.1 (`parked` removed; `blocked` =
  typed reasons `relaunch-cap` / `not-reproducible` / `duplicate` with exits;
  stale-blocked alert, STALE_BLOCKED_H 72 h judgment; threshold labels), §1.2
  (ladder order verified; harvest step replaced by typed-result follow-ups;
  unassigned rows ineligible), §1.3 (`user` class removed; red develop verified;
  one back-pressure name OPEN_PR_BACKPRESSURE; load ceiling as a host property),
  §1.5 (P0 membership verified as precedence), §1.6 (`cap` and
  `desktop_load_pct` removed as knobs; labels per knob), §1.7 (decision
  `open → parked` replaced by `open → held`, judgment J17; ANSWER_STALE_MIN
  labels), §1.8 (scale verified; new repos out, paid resources in, credentials
  judgment), §1.10 (map verified; user's full never-mechanical rule restored;
  rotation lapsed), §1.11 (TURN_BUDGET/CEILING verified; engine counting
  judgment), §1.15 (BRIEF_MAX_LINES → warning), §1.17 (default generators;
  follow-ups not a generator), §1.18 (migration by deterministic rules +
  unassigned list). Flow 1: creation table, milestone bullet, state machine,
  detection (stale-blocked row), §4.2 core counter, §4.6, UI (no `parked`,
  unassigned list), §8 refusals labelled, 20 removed, 25–26 added. Register
  J1–J17 with status/resolution/evidence, a "Reversible judgments applied as
  defaults" subsection, G12 narrowed, G15 closed, round-4 history. Also updated
  `06-building-blocks.md`, `flows/README.md`, `DESIGN.md`. Link checker: all
  links resolve. No commit.
- **2026-12-19 — round-5 review fixes.** A consistency review of the glossary and
  flow 1, applied inline with labels. Needs are met by `answered` or `defaulted`
  (§1.2, §1.9, flows README flow 4); one STOP predicate wording (§1.1, §1.2, §1.6,
  flow 1 state machine, §4.6, refusal 3); `focus` = eligibility filter, focus
  pause transition and creation refusal 13 removed (J18); `dropped` archives
  without a brief; `late_red_of` (J25); §1.11 resume wording = flow 1 §5; tier
  map and turn counting owned by the core, adapter maps tier → model (D-rt,
  D-tier, J5); build output cleaned only at `done`/`dropped`; immediate tier
  includes follow-ups of immediate parents; generator filler band (J19);
  `idle_reason` measured limits enumerated with numbers; usage states made
  exhaustive (verified, `usage.sh:14`); "waiting", never "blocked", for computed
  waits; experiment leftovers removed ("UI or chat", "cockpit answers", "hands-off
  posture", "lifted order's deferral", the "row started in words" exception);
  creation table in ladder order with "queued rows whose wait ended" and "CI
  measurements"; held decision → `open` when its trigger row drops (J20),
  DEFAULT_AFTER_H 24 h (J21); `finished_by` closes for Q1 and task-caused
  relaunch-cap originals (verified precedent T-1432→T-1794, T-1522→T-1790; G12
  narrowed to the backoff schedule); user pause reason + resume (J22); backoff in
  the eligibility predicate; `waiting-on-pr` rows are `running`; `redesign`
  blocked reason (J23); flows README flow 2 uses §1.7's state names; labels added
  (UNATTENDED_BRIEF_MIN/UNATTENDED_STAMP_MIN, §1.2 steps 4–7, §1.7 one trigger,
  §1.14 judge effects, flow 1 §5 cause rule, §6 archive rules, §1.9/§1.12
  refusals, STALE_BLOCKED_H as threshold config); task-id last key (J24). Next
  steps made explicit (Pending work 5). Old `parked`-survival and drop-only
  items marked superseded. Link checker: all links resolve. No commit.
- **2026-12-19 — round 7: goals.** Added the user's goal concept as a
  first-class object. Glossary: new §1.19 `goal` (fields id + name, milestone,
  `spec_ids`, exit check static/agent, computed tasks; states `open` /
  `closing` / `closed`, J26; transitions with the failed-check and reopen paths
  left open; who creates goals; upkeep lane; generated spec status); §1.18
  (a milestone consists of goals, task milestone derived from its goal,
  progress from goal states J31, import maps phases/roadmap rows to goals J30);
  §1.2/§1.5/§1.17 (generated rows link a goal or none — revises "must target a
  milestone"; upkeep generator rows first in the filler band J33; planner
  decomposes goals J28; follow-ups inherit the goal, J10 extended); §1.10
  (`ingest` → `complex`, J29); header and summary table. Flow 1: optional
  `goal` field, derived milestone, goal event row, refusals revised (21) and
  added (28), J32. `06-building-blocks.md`: planner/ingest, "Goals and exit
  checks", "Spec status" (J34, `spec-claims.py` as reference only).
  `03-context.md`: ingest in the boundary, product spec as an external system.
  `01-introduction.md`: goals in the user contract. `07-open-questions.md`:
  J26–J34, G20–G25, round-7 history. `flows/README.md`: flow 11 row extended to
  goals (chosen over a new flow 12 as the smaller change). `DESIGN.md` index.
  Link checker run. No commit.
- **2026-12-19 — rounds 7b–8d applied to `docs/`.** The "Decided" entries for
  rounds 7b, 8, 8b, 8c and 8d were recorded here but not yet in the docs; now
  applied inline with labels. Glossary: header; summary table; §1.2 order
  rewritten — P0 → **outranking set** (failing signals, security findings, small
  work; J35, J37) → milestone band with other upkeep alongside goal work (J36) →
  priority → **started goals first** (J38) → overlap → age → id, then the filler
  band, narrowed so outranking rows and the planner's rows are not filler (J19,
  J40); `goal_wip` eligibility filter; the **immediate tier** loses its place in
  the order and is put to the user as a judgment, not deleted (J39); §1.5 order,
  sources, regression fix row priority (J42); §1.6 knobs `goal_wip`,
  `small_task_min`, `decay_flag_n`; §1.7/§1.8 reversible defaults straight away
  (J21 withdrawn) and the decay guard (J41); §1.14 two instances on one account
  (J46); §1.17 exceptions to the filler band, planner goals via the ingest flow,
  re-plan; §1.18 no-milestone rows and the former immediate tier; §1.19 failed
  check → planner re-plan (J27 superseded, J43), regression of a closed goal
  (`regression_of`, J42), ingest flow in the user's words and the never-propose
  rule (J48; "paused or parked" read as user-paused rows and held decisions),
  designed-spec evidence (`cf1f06efc`), *judged built* vs *verified built*,
  spec-id deletion proposal (J44, not applied), started goals. New
  `02-constraints.md` sections "Replayable core" (pure function of recorded
  events, confirmed 8d; J47) and "Separate builder and pinned versions";
  `03-context.md` factory-factory in the boundary, releases and account-wide
  usage as external systems; `04-strategy.md` who builds it and the release
  path; `06-building-blocks.md` scheduler order, planner/ingest flow, goals
  (re-plan, regression), spec status, new block "Factory-factory and the release
  path" (J45, J46; ~676 of 3,669 rows self-improvement, PuddleDarkFactory survey
  2026-12-19 — the number is not yet in a PuddleDarkFactory file; "mostly
  orchestrator failure-mode patches" labelled inference); `01-introduction.md`
  user contract; flow 1 creation (outranking reasons, regression row, ingest
  flow, no-milestone bullet, refusal 28 note); `flows/README.md` flows 2, 4, 11;
  `07-open-questions.md` J19/J21/J26/J27/J29/J34 updated, J35–J48 added,
  reversible-defaults list, G20/G22/G24 resolved, G23 narrowed, G26/G27/G29
  added as resolved apart from a value or tool, G28/G30/G31 added, history
  "Rounds 7b to 8d". The usage-feed question STATUS filed under G5 is recorded
  as G30 (G5 is class-scoped exemptions). The "Open" section above still lists
  G20–G24 as open; `docs/07-open-questions.md` is current. Link checker: 685
  links, 0 broken. No commit.
- **2026-12-19 — rounds 10 and 11 applied to `docs/`.** `04-strategy.md`:
  build order rewritten to the confirmed steps (walking skeleton → cut-down MWE
  → self-hosting factory-factory → shadow mode → puddle cutover), the flows each
  step needs, the "mix" design split, the Fable complexity judgment and risk
  ranking (judgment), the proposed MWE cuts (J52, proposal, not applied);
  stages A–D kept as a superseded history line; forks table D-rt/D-seat.
  `02-constraints.md`: new "Implementation language" (Rust; decision page
  server-rendered, J49) and "Auth and terms" (subscription, accepted risk,
  terms text, undocumented usage-stop exit code and usage API); fault-injection
  tests (J50); builder/rollout text. D-rt: round-10 research section (cited as
  Claude Code docs and opencode.ai docs, no URLs in STATUS); J51. D-seat:
  subscription kept. `06-building-blocks.md`: rollout (auto-deploy with
  automatic rollback; puddle only through the release gate with approval),
  lander and web UI step references. `03-context.md`, glossary §1.18 import
  reference (stage A → step 4), `01-introduction.md`, `flows/README.md`,
  `DESIGN.md`, `README.md`. `07-open-questions.md`: J49–J53; G32, G33; the
  proposed G34 merged into G7 (same gap); G17, G18, G28 (narrowed), G29
  (rollback trigger open), G30 updated; history "Rounds 10 and 11".
  Contradictions recorded: round 10's auto-deploy supersedes round 8c's
  user-approved factory-factory upgrade; the 2026-12-13 "implementation only
  after all flows are drawn" rule conflicts with the confirmed order and split
  (read per step, J53); the MWE cuts (fixed concurrency, no job adoption)
  run against J3 (no hard cap) and the confirmed daemon re-attach. Link
  checker: 725 links, 0 broken. No commit.
- **2026-12-19 — gap closing applied to `docs/`.** Applied the "Gap closing"
  entry (batches 1–7), the "Web UI framework: Svelte" entry and the rollback
  entry, with labels; option texts from `.drafts/gap-options-2026-12-19.md`
  used only where STATUS confirms them, everything beyond labelled judgment.
  Glossary: §1.1 backoff by cause, infrastructure and `invalid-result` deaths,
  STALE_BLOCKED_H per reason; §1.2 `small_task_min`; §1.3 the lease ledger
  (J56); §1.6 reserve value, knob defaults, user-only knobs, issues on own repos
  in the allow-list; §1.8 upstream filings in their own tab; §1.10 agent check
  at `complex`, comparison mode (J59); §1.11 the one bounded result resume
  (J58); §1.13 how a job reaches a host; §1.14 reserve 10 % below the stop, one
  pool per runtime, samples from the daemons, stale-feed rule (J55); §1.18
  import instead of shadow; §1.19 exit checks (predicates + `repo_check`,
  `rerun`, evidence per spec id, J63), G31 refusal. Flow 1: escalation trigger,
  backoff, refusal 9 narrowed, refusal 7, fixers not exempt from reservation.
  `06-building-blocks.md`: daemon protocol (J57), local runtime, error capture,
  CI policy, state store on the NAS, SvelteKit UI, probation rollback, release
  workflow (J62), factory-feedback issues (J61), upstream tab with D-110 history
  (J60), driver handover, bounds (J65) and usage. `04-strategy.md`: step 4 is
  the one-time import, step 5 the single cutover; MWE cuts updated (J52 partly
  overridden). `02-constraints.md`: SvelteKit, per-runtime pools, Postgres
  placement (J64), new "No free code in config". `03-context.md`: external
  systems updated and the G10 mapping table (J66). D-rt decided for v1; D-f1
  placement; `01-introduction.md`, `flows/README.md`, `DESIGN.md`,
  `README.md`. `07-open-questions.md`: every gap G1–G37 marked resolved with
  its batch; J44 confirmed, J16 and J49 superseded, J52 partly overridden, J54
  updated, new J55–J66 in the register and the reversible-defaults list;
  history "Gap closing, 2026-12-19". Shadow mode removed everywhere except as
  marked history. Link checker: 798 links, 0 broken. No commit.
- **2026-12-19 — round 9, the defaults review, the review fixes and the
  walking-skeleton points applied to `docs/`.** Round 9 had been recorded but
  not applied. Changes:
  - **Round 9.** The **maintenance lane** replaces the "upkeep lane", which
    is kept as a historical alias. There is no immediate tier. Non-maintenance
    work, including the user's own requests, becomes or joins a goal.
    Security findings outrank by severity.
    Docs: glossary §1.2, §1.5, §1.17, §1.18, §1.19; flow 1 creation table,
    fields and refusals 21 and 28; `01-introduction.md` user contract;
    `flows/README.md`. J32 revised, J37 replaced, J39 resolved.
  - **Defaults review.** The accepted judgments are marked `confirmed
    2026-12-19 (defaults review)` in the register and inline. J15: a structured
    undo plan replaces the rollback command (§1.8). J64: the core waits while
    Postgres is down. J4: a cadence per generator. J61: no daily cap, and one
    batch ingest per day.
  - **Walking-skeleton points.** New section "GitHub credentials" in
    `02-constraints.md`: a user-owned GitHub App and per-job tokens. In
    `06-building-blocks.md`: the core opens the PRs, the minimal lander uses
    the merge queue, and tasks go in through `core task add`. Also applied in
    D-rt, `04-strategy.md` step 1 and the `03-context.md` rows.
  - **Review fixes 1–21**, all applied:
    - Knob writers are the user and the driver.
    - Driver PRs go through the lander.
    - Reservations are released on host loss (J69).
    - Unknown-cause deaths count, and the cause comes from structured signals
      (J78).
    - The daemon normalises `structured_output` and `submit_result` into one
      result message.
    - `decay_flag_n` is 5.
    - The introduction states the code gate per build step.
    - The release gate is defined once (`06-building-blocks.md#release-gate`).
    - Briefs are updated in the store, and BRIEF_COMMIT_MIN becomes
      BRIEF_UPDATE_MIN.
    - "heartbeat poll" becomes "heartbeat", and J49's text now reads
      superseded.
    - STATUS "Open" and "Pending work" are rewritten to list only open items.
    - A core-restart kill counts as an infrastructure death.
    - One redesign shape (J67).
    - One row for a late red on a closed goal's PR (J68).
    - Jobs are keyed by `job_id` (J69).
    - Pacing is separated from the per-pool stop line.
    - Backoff applies on every infrastructure requeue.
    - Driver bounds and its override right (J75).
    - A proposal to fold `release_go` into the environment approval (J70, not
      applied).
    - Unnumbered judgments are registered (J71–J74), and the J3 and J10
      resolution texts are fixed.
    - The bounded result resume is named wherever "never resumed" appears.
  - **Register.** New judgments J67–J78. "Reversible judgments applied as
    defaults" now lists only J42 and J67–J78 (J70 is a proposal). New history
    section "Round 9, the defaults review, the review fixes and the skeleton
    points".
  - **Contradictions** are listed under "Open": J32, J67 and J77.
  - **Not touched:** `docs/flows/flow-05-*` and `flow-06-*`, which another
    session is writing.
  - **Checks.** Link checker: 927 links, 0 broken before this entry. Grep for
    "immediate tier", "upkeep lane", "rollback command", "brief commit",
    "brief on disk" and "heartbeat poll": only history, alias and negation
    mentions remain. No commit.
- **2026-12-20 — flow 5/6 cross-check and the skeleton specification
  applied to `docs/`.** Inputs: the 2026-12-20 entries "Conflicts from the
  12-19 pass" and "Flow 5/6 cross-check decisions" and the 2026-12-19
  "Walking-skeleton design points". Changes:
  - **Mechanical fixes.** Flow 5's "STATUS wins" notes removed. Death causes
    use J78's names (`usage`, `host-lost`, `runtime-dropped`, `network`,
    `core-restart`, `invalid-result`, `unknown`); `host-rejected` and
    `runtime-parse` are gone, and a daemon `Reject` re-places the attempt and
    alerts (J81). The relaunch cap is the third counted death in the glossary
    and flows 1 and 5. The core stamps a brief's system fields (§1.15,
    02-constraints, flow 5 §6; J82). The checkpoint is the typed `outcome:
    checkpoint` (§1.11, flow 1). `waiting-on-pr` holds for any PR in `prs`
    (J94). The landing hold is a STOP with scope `landing` (§1.6, flow 6 P5).
    The unattended red PR is "no live attempt holds the PR" (flow 1, flow 6),
    and the UNATTENDED_* knobs are kept only as history. The conflict re-land
    is [v1] in flow 1 and the building blocks; in the MWE a conflict is a
    fixer round. "Remote check" removed from the lander (building blocks,
    flows README). Token scopes per decision D (flow 5 §3.9, now "per job",
    02-constraints, building blocks, §1.13). `attempt.died` replaced by
    `death.classified`; `task.pr_linked` is the one event that adds to `prs`;
    `pr.head_attested` records a fixer's new head (J93). `load_ceiling_pct`
    everywhere. One spool per daemon, sequenced per `boot_id`; one token per
    job, minted per attempt (J83). No assumed `develop`: the integration
    branch comes from `core repo add --integration-branch` (J93).
  - **Decisions applied.** A: fixers are `fix_of` rows in flows 1, 5, 6 and
    the glossary (J79). B: stuck tasks per J80 (a judgment, since STATUS
    records the rules as proposed). C, D, E, F as above. Secrets encrypted in
    Postgres with the key as a systemd credential (building blocks, D-f1,
    02-constraints). The public repo in a user-owned org; merge-queue
    eligibility checked at setup, fallback a direct API merge of an
    up-to-date head (J84). F5-J22: per-job briefs in comparison mode, the
    winner adopted (J82); the `red`-mode investigator writes the PR branch
    when it fixes itself (J79).
  - **Skeleton holes as judgments.** `docs/04-strategy.md` gains "Skeleton
    specification": the CLI (J86), the tick and minimal flow 4 (J87), the
    restart order as minimal flow 8 (J88), hung runs (J89, flow 5 §7.5), the
    limit-hit procedure (J90), TLS on the daemon stream (J91; replaces "h2c on
    the route" in the building blocks, flow 5 and D-rt), and the setup
    checklist (J92). D-f1 gains "Event store shape" (J85).
  - **Register.** J79–J94 added to `docs/07-open-questions.md` with a history
    section. `DESIGN.md` and `docs/flows/README.md` list flows 5 and 6.
  - **Checks.** `python3 tools/check-links.py .`: 0 broken. Grep for
    `core-kill`, `usage-limit`, `runtime-unavailable`, `runtime-parse`,
    `attempt.died`, `checkpoint:`, "STATUS wins", "remote check" and "h2c on
    the route": only history and negation mentions remain. No commit.
- **2026-12-20 — "Conflicts" answers, J32 and follow-ups applied to `docs/`.**
  J67, J77 labelled confirmed; J70 applied (`release_go` removed from §1.6,
  the bounds table, the user contract and the release gate; the environment
  approval is the only go; the condition list kept); J32 resolved (round 9
  governs); feed lag "~5.5 h" cited in the glossary, strategy, flow 5 and 07;
  J11 reworded; new judgments J95 (core token contents:write) and J96
  (landing STOP holds fixer PRs). `python3 tools/check-links.py .`: 0 broken.
  No commit.
- **2026-12-20 — usage probe and the final-review fixes applied to `docs/`.**
  Inputs: the 2026-12-20 entry "Usage feed: probe only, hard fail" and the
  final review of flows 1, 5 and 6. Changes:
  - **Usage probe (confirmed).** §1.14: the feed comes only from the probe; a
    stale feed (no fresh sample within USAGE_FRESH_MIN = 2 × USAGE_PROBE_MIN)
    stops the subscription pool, P0 included; running jobs continue; alert;
    local pools unaffected; no estimation. J55 superseded everywhere (register,
    G30 entry, 03-context). Flow 5 §1.6 gains the probe's daemon
    responsibilities; §3.1 adds `UsageProbe` and `RegisterReply.usage_probe_pool`;
    §9 adds `usage.probe_down` / `usage.probe_restarted`; the §7.2 feed check
    waits for the next probe sample. Building blocks: a "Usage probe" block in
    the host daemon; heartbeats carry no usage. 04-strategy: a probe paragraph,
    `core host add --usage-probe`, and setup checklist item 7 (plan Pro/Max/Ultra,
    tmux, the status-line file and `refreshInterval`, a refresh after the
    probe's prompt). 02-constraints, D-rt and D-f2 no longer say job hosts
    produce `usage.json`. Daemon-side details: **J97**.
  - **Final-review contradictions.** `dead` = the current attempt's structured
    death signal; LIVE_STAMP_H and BRIEF_UPDATE_MIN kept only as history; the
    stale-brief alert stays (§1.1, §1.3 capacity, flow 1 §3, §7; **J99**).
    `unstick` creates a new worker job, attempt reason `unstick`, outside the
    launch-queue check, not counted; the skeleton at the relaunch cap blocks
    and alerts and the driver's `unstick` clears it (flow 1 §2, refusal 23;
    flow 5 §1.1, §7.3, §9; flow 6 §9; 04 CLI; building blocks driver; **J98**,
    J80 updated). The core stamps the attested head sha in the brief (flow 1
    §2, §4). Unassigned import rows are cleared by a goal or the maintenance
    mark (flow 1 §7, refusal 26; §1.18). The `pr-closed` alert is dropped (flow 6
    §11, §14). Token refresh "before each push, and whenever under 10 min
    remain" in 02-constraints, flow 5 and 04. Host-lost silence counts only
    the core's uptime since its current boot (flow 5 §1.4, §3.3; building
    blocks). Revocation is best effort; the head-sha fence is the guarantee
    (flow 5 §3.6, §3.7, §3.9). `tick.clock` carries `trigger`; `repo.enrolled`
    carries `installation_id`; J85–J92 everywhere.
  - **Dropped concepts.** STATUS annotated: shadow mode (three entries),
    Postgres location (G16), h2c (J91), `release_go` (J70). Building blocks:
    "claims jobs"; the integration and release branches by configuration.
    Glossary §1.2: "other upkeep" reworded to the maintenance lane.
  - **Register.** J97–J99 added with a history section; J55 superseded; J80,
    J86, J92 updated. "Open" and "Pending work" now say flows 1, 5 and 6 are
    ready for the user's review and list the remaining setup verifications.
  - **Checks.** `python3 tools/check-links.py .`: 1037 links, 0 broken. No
    commit.
- **2026-12-20 — the flow review decisions applied to `docs/`.** Inputs: the
  2026-12-20 entries from "Build kickoff answers" to "Code gate opened", and
  `ARCHITECTURE.md`. Changes:
  - **J89 revised** (confirmed): the idle clock pauses while a tool call is
    open; the daemon reports `runtime.tool_result` (flow 5 §3.1, §7.5, §9;
    04-strategy; building blocks).
  - **The `claude -p` adapter** (verified by the setup checks): `--tools`,
    MCP deny patterns, `--setting-sources project,local`, the resolved
    binary, the stdin line with `parent_tool_use_id: null`, stdin closed
    after `result`, a missing `structured_output` is no valid result, usage
    deduped per `message.id`, the read-only `Bash` consequence; **F5-J18
    revised** (flow 5 §4.1, §8.2).
  - **Usage** (confirmed): job-stream `rate_limit_event` windows are a second
    `usage.sampled` source with `source`; J97 revised (flow 5 §1.6, §3.1,
    §4.1, §7.1, §9; §1.14; building blocks; 04-strategy; D-rt; 03-context).
  - **Claude Code 2.1.348 or newer** (confirmed): `system/api_retry`
    `usage_limit` is G33's shape; setup checklist item 1 done, items 7 and 8
    verified, item 6 verified for the user's account (flow 5 §4.1, §7.2;
    04-strategy; building blocks; J90, J92).
  - **The `dev` credential mode** (confirmed): 02-constraints, flow 5 §3.9,
    `core repo add` without an installation id.
  - **Code gate passed** in "Open", "Pending work", the phase line,
    `DESIGN.md`, the flows README and the flow headers.
  - **Register.** New judgments J100 (token mint and revoke are intents,
    `token.minted` and `token.revoked` read-backs), J101
    (`task.current_job`), J102 (job-stream usage samples), J103 (the version
    floor; a run waiting on a limit is killed as `usage`), J104 (embedded
    Postgres for tests and local development), J105 (`dev` mode details),
    with a history section.
  - **Checks.** `python3 tools/check-links.py`: 1057 links, 0 broken.
- **2026-12-20 — the first live run of the walking skeleton.** Record:
  `docs/skeleton-run-2026-12-20.md`. A local instance (`tools/dev-live.sh`:
  bundled Postgres, `factory-core` in the `dev` credential mode,
  `factory-daemon` with `claude -p` on sonnet) ran against
  `PuddleHQ/factory-core`.
  - **Landed.** T-1 as pull request 2 (merge commit `425c1e4`) and T-2 as
    pull request 3 (merge commit `f29b616`), both through the merge queue.
  - **Fault run.** `kill -9` of the core 19 s after T-2's attempt started.
    After the restart the attempt was killed and relaunched as `core-restart`,
    not counted. One job, one process per attempt, one pull request, one
    merge.
  - **Replay.** `replay_check_store` passed on the live database, 542 events
    over 5 boots.
  - **Defects fixed** (7, each with its commit in the record): the worker's
    empty tool profile, the loose result schema, the probe's repository trust
    dialog, the twice-minted token that made `decide` loop, the core that
    kept running without its writer, the slow first poll of a new pull
    request, and the alternating branch runs.
  - **Setup checklist.** Items 2 and 6 verified; items 3, 5 and 9 recorded
    for the dev mode and local TLS; item 4 skipped; item 10 not done ("Open").
  - **Not measured.** The GitHub App token and the deliberate usage-limit
    hit.
- **2026-12-22 — flows 2, 4, 8 and 11 drafted, and the docs made to agree.** Four
  drafts were written in parallel from the user's answers of the same day
  ("Decided"). A single pass then settled their conflicts and updated the shared
  docs. No code changed, and nothing is reviewed by the user yet.
  - **Changed.** The four drafts, flows 1, 5 and 6, the flows README, `docs/01` to
    `docs/07`, and `ARCHITECTURE.md` (a new section on what the code lacks). Flows
    1, 5 and 6 were reviewed on 2026-12-20. Their headers name the places changed
    since, which that review did not cover.
  - **Rules replaced by the answers.** The default gate by grade, the driver as the
    factory's user, the review-first rule for flows 3, 7, 9 and 10, the row-source
    ladder, and the open cuts of J52. The core on this WSL machine is recorded as a
    temporary override of principle 4.
  - **Conflicts settled as judgment.** Among them `GL-<n>` goal ids, one definition
    of judgment records and `judge` modes (flow 2), a surgery's own bug task, and
    driver PRs straight into the merge queue. The full table and the new judgment
    ranges (F2-J1 to J14, F4-J1 to J18, F8-J1 to J13, F11-J1 to J23) are in
    `docs/07-open-questions.md`, "Flows 2, 4, 8 and 11, 2026-12-22".
  - **For the user.** The review of the four flows, and six ranked questions in the
    same section. Each question has a default in force.
  - **Checks.** `scripts/check.sh fast`: all 5 gates passed (selftest, fmt,
    reasons, links, shellcheck). `python3 tools/check-links.py`: 1405 links, 0
    broken.
- **2026-12-22 — the independent review of the four drafts, `block (8)`, 16 findings,
  all fixed.** New judgments F2-J15, F2-J16, F4-J19, F6-J14, F6-J15, F8-J14 and F11-J24
  to J28, and one new question (the `review` job in the MWE), all in
  `docs/07-open-questions.md`, "Flows 2, 4, 8 and 11, 2026-12-22". Docs only.
- **2026-12-22 — the second independent review, `block (4)` with 7 notes, all fixed.**
  Three of the four blockers were about replacing a ruling, which the first round had
  patched already. Flow 2 §7 is now one table over every relation and row state, and the
  rules follow from it. New judgments F2-J17 and F6-J16. Revised: F2-J6, F2-J10, F2-J12,
  F2-J15, F2-J16, F4-J19, F6-J15, F8-J14, F11-J25 and F11-J27. J117 is settled for the MWE:
  `review` stays unpinned, and the core counts only its own verdict. One new question for
  the user, on that risk. The table is in `docs/07-open-questions.md`, "Flows 2, 4, 8 and
  11, 2026-12-22". Docs only. This round has had no independent review yet.
- **2026-12-22 — the eight open questions answered and applied.** The user's words and
  their readings are under "Decided". New judgments F2-J18, F4-J20 and F4-J21. Superseded:
  J19 and J33 (the filler band). Confirmed: J116 and J117 for the MWE, Postgres on this
  machine, and the jobs of the release run. Changed: flows 1, 2, 4, 6, 8 and 11, the flows
  README, and `docs/01` to `docs/08`. Docs only.
- **2026-12-22 — the independent review of those changes, `block (1)` with 6 notes, all
  fixed.** The driver could withdraw a `fundamental` decision. Flow 2 §8.1 is now one table
  of every path that could settle a decision, with its effect on the user's decisions and on
  unrated ones. New judgments F2-J19 and F11-J29. Revised: F2-J6, F2-J10, F4-J1 and F4-J20.
  The findings are in `docs/07-open-questions.md`, "The user's answers to the eight
  questions". Docs only, and these fixes have had no independent review yet.
- **2026-12-22 — the MWE build started.** The signoff is recorded in the flows, `DESIGN.md`,
  `ARCHITECTURE.md` and `docs/01` to `docs/07`. The plan is under "Pending work". Units 1 to 5
  started in parallel. Decision trail: `.audit/mwe.tsv`.
- **2026-12-23 — the `review` job settled before the code (unit 8).** Flows 2, 5 and 6 now hold
  the verdict record, its binding to a head, when a review is created, cancelled and posted, the
  rejects that count, the cleanup, the tests and the table of what stops an attack and what does
  not. New judgments F2-J22 to J24, F5-J39 to J46 and F6-J24 to J35. Corrected: the kill reason
  of a cancelled review, the previous verdict in the prompt, and the two errors of issue 36
  about `last-failure.txt`. Four questions for the user. Docs only. After the independent review:
  a head gets at most two reviews that fail at the relaunch cap and then waits for the driver
  (`pr-unjudged`), no slip in `previous` costs a paid review, no status goes on a queue commit
  under a landing STOP, an old daemon gets no review, and row 10 comes before row 9.
