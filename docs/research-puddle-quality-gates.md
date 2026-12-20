# Quality gates in the puddle dark-factory experiment, and the gate set for factory-core

Research date: 2026-12-20. This is read-only research. Nothing was modified, pushed or commented.

**Question.** No human reviewed code in the puddle experiment. How was code quality kept under control? Which gates
should a new Rust repository (factory-core) copy, given that its owner also never reviews code?

**Short answer.** No human ever approved a pull request. The develop ruleset requires 0 approvals and has no
CODEOWNERS file. Quality came from four layers:

1. A very strict mechanical gate suite. All of it runs from one script, `puddle/scripts/check.sh`, with about 40
   named gates.
2. A GitHub merge queue, behind one aggregate required check.
3. A fix-forward process that turns every red run into a fixer task.
4. Structural lints that encode past failures, so the same mistake fails a gate the next time.

Agent-based review existed, but only as prose rules. It faded once the loop scaled up: the last principles-review
section in a brief is dated 2026-11-25, and the last daily quality review 2026-11-12. The largest quality failure was
the factory's own choice to shrink the merge gates ("light CI", 2026-11-24). After that, develop's push runs were red
on most days for about three weeks.

## Sources and citation keys

| Key | Path |
|---|---|
| P | product repo `PuddleHQ/puddle`, local clone `/home/Tijs/repos/puddle-workspace/puddle` (develop, `bfa1da47f`; origin/develop `982a26736`, 2026-12-19) |
| W | workspace `/home/Tijs/repos/puddle-workspace/work/` |
| D | distillation `/home/Tijs/repos/PuddleDarkFactory/` |
| GH | `gh api` / `gh run list` against `PuddleHQ/puddle`, read 2026-12-20 |

Main files:
- P: `scripts/check.sh` (888 lines, the gate list), `docs/STANDARDS.md` §5, §8, §9 and §10, `.cargo/mutants.toml`,
  `.config/nextest.toml`, `Cargo.toml` `[workspace.lints]`, `clippy.toml`, `deny.toml`, `.githooks/*`, `.github/workflows/*`.
- W: `README.md`, `traps.md`, `principles-review.md`, `scripts/{preflight,land,remote-check,late-red-sweep,red-develop,fix-unattended,quality-review,full-ci-dispatch}.sh`,
  `briefs/T-1498-rust-idiom-audit.md`, `briefs/T-2144-github-first-local-side.md`, `briefs/quality-review-2026-11-12.md`,
  `Q&A/2026-12-10-why-are-we-slow.md`, `trail/quality-review.tsv`.
- D: `02-protocol/lessons-learned.md` §10–§11, `03-machinery/inventory.md`, `04-audit/metrics.md` §4 and §7,
  `06-turning-points.md`, `07-validation-2026-12-19.md`, `01-history/era3-maturity-2026-12.md`.

### Live ruleset facts (GH)

**develop ruleset (24566859).** Read with `gh api repos/PuddleHQ/puddle/rules/branches/develop`.

| Rule | Setting |
|---|---|
| deletion, non_fast_forward | on |
| pull_request | `required_approving_review_count: 0`, `allowed_merge_methods: [squash]` |
| required_status_checks | only `linux (all gates)` |
| merge_queue | SQUASH, ALLGREEN, build 5, merge 1–3, timeout 90 min |
| code_scanning | CodeQL, `security_alerts_threshold: high_or_higher`, `alerts_threshold: errors` |
| bypass_actors | none |

**main ruleset.** Requires four checks: `linux (all gates)`, `windows-msvc (build, clippy, tests)`,
`vm-linux (KVM, msb microVMs)` and `vm-windows (WHP, msb microVMs)`. Merge method is `merge`.

**Repository variables (GH).**

| Variable | Value | Set at |
|---|---|---|
| `PUDDLE_LIGHT_CI` | on | 2026-11-24T22:06Z |
| `PUDDLE_QUEUE` | on | — |
| `PUDDLE_QUEUE_SKIP_PUSH` | on | — |
| `PUDDLE_TIER` | on | — |

**Not present.** There is no CODEOWNERS file, no Bugbot and no review-bot configuration. "bugbot" does not appear
anywhere in the workspace or the distillation.

---

## (a) Mechanical CI gates

The "Where" column uses these labels:

| Label | Meaning |
|---|---|
| L | local: git hook, `preflight.sh` or the remote host lane |
| PR | pull_request CI |
| MQ | merge_group CI |
| push | push run on develop, after the merge |
| N | nightly or scheduled |

| # | Gate | What it checks | Where | Blocks merge? | Tool and config | Evidence of effect | Cost and flakiness |
|---|---|---|---|---|---|---|---|
| a1 | **`linux (all gates)` aggregate** | Waits for every ci.yml job. A skip counts only when the `scope` job said so. | PR, MQ, push | **Yes**, the only required check on develop | P `.github/workflows/ci.yml` (header l.2–22), `ci/scope.sh`, `ci/should-run.sh` | All merge protection depends on it. In light mode it is the verdict over only the light job and the two unit jobs (W README "Light CI mode"). | ~21 min p50 full mode (W `briefs/T-2144` l.18); merge queue ~23 min per PR (W `Q&A/2026-12-10…` l.65) |
| a2 | **Merge queue** | Tests the squashed group against develop's tip. | MQ | Yes | develop ruleset `merge_queue`; P `.github/workflows/merge-queue-sweep.yml` re-queues armed PRs that GitHub dropped | GH: ci.yml merge_group runs since 2026-11-27: **908 success, 1 failure, 91 cancelled**. In light mode the queue ran only the unit tier, so it almost never rejected anything. Heavy reds showed up after the merge (see §F1). | 59 groups in 5 days, up to 5 building at once (W Q&A 12-10 l.65) |
| a3 | **fmt** | `cargo fmt --all --check` | L (pre-commit), PR, MQ | Yes | P `rustfmt.toml` (edition 2024, stable options only); `check.sh` l.282 | Preflight's 3rd most-failed gate: 55 failures (D `04-audit/metrics.md` l.317) | seconds |
| a4 | **clippy, pedantic + restriction set, `-D warnings`** | `clippy --workspace --all-targets --all-features --locked -- -D warnings`, plus the separate `fuzz/` workspace | L, PR, MQ (light mode: `unit` job) | Yes | P `Cargo.toml` `[workspace.lints.clippy]`: `pedantic`, `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `print_*`, `allow_attributes`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks`, `redundant_clone`, `or_fun_call`, `use_self`, `significant_drop_in_scrutinee`, … and `disallowed_methods = "deny"`. `clippy.toml` allows unwrap, panic and indexing in tests. `check.sh` l.366. | T-1498 idiom audit: "the classic markers are near zero: no `unwrap` outside tests … every `println!` behind an `#[expect]`" (W `briefs/T-1498…` l.27). Preflight `clippy-changed` failed 39 times (D metrics l.317). | 15–25 s warm on changed crates (W README l.421–425) |
| a5 | **clippy-windows** | Cross-compile clippy for the msvc target (cargo-xwin) | L (host), PR (full mode) | develop: no (light). main: yes, via `windows-msvc` | `check.sh` l.408 | 2 of 14 GitHub-only red PR rounds in 12-05..12-10 (W Q&A l.60) | slow; xwin cache clashes (W `traps.md#mbx`) |
| a6 | **cargo-deny: bans, licences, sources** | `cargo deny --locked check bans licenses sources` | L, PR, MQ | Yes | P `deny.toml`. Each advisory ignore carries a `reason` and a removal condition (l.19–43). | — | seconds |
| a7 | **advisories (RustSec, npm)** | `cargo deny check advisories` | N, push, PR to main, and `ci-deferred.yml` on a lock-file PR | **No** on develop PRs, on purpose: "a new advisory fails every pull request at once" (ci.yml header) | P `ci.yml` jobs `advisories` / `advisories-npm`; `ci-deferred.yml`; `ci/advisories-issue.sh` | **Escaped 3 times** to a red develop before PRs ran advisories (#2207, 2026-12-10) (W Q&A l.59) | — |
| a8 | **Tests (nextest, `retries = 0`)** | Unit (L1) and integration without a VM (L2), per process | L (pre-push), PR, MQ (light: `--lib` only) | Yes | P `.config/nextest.toml` (retries 0, slow-timeout 30 s × 4, test-groups serialise contention-sensitive suites); STANDARDS §8 tiers | "Rust unit 4" GitHub-only reds in 5 days (W Q&A l.60). Light mode ran only `--lib`, so #2192 (Rust tests) escaped to develop (l.59). | `fake_host` etc. flake under load (see c3) |
| a9 | **VM e2e (L3 KVM, L4 WHP)** | Real microVM tests named `vm_*` | PR (full mode), N, `develop-nightly.yml` | main: yes. develop: no since light CI. | P `vm-linux.yml`, `vm-windows.yml`, nextest `profile.vm` | Retro CI red rates 2026-10-07: vm-linux 45 %, vm-windows 67 %, median ~12 h back to green (D `lessons-learned.md` §10.2) | 170–185 runner-minutes per run (P `develop-nightly.yml` header) |
| a10 | **Coverage: floors + ratchet + full-coverage crates** | `cargo llvm-cov nextest`. Floors: lines 92, regions 90. Ratchet: baseline `scripts/coverage-baseline.json` (now **lines 97.8, regions 95.4**), with a 0.05 wobble allowance. 8 crates in `full-coverage-crates.txt` must stay at 100 %. | L (host), PR, push | Yes in full mode. In light mode it ran only on push. | `check.sh` l.586ff (`coverage` gate); `scripts/coverage-run.sh` runs under `scripts/dead-resolver.sh`; nightly raise by P `coverage-baseline.yml` (a GitHub App opens the PR so that checks run) | The baseline only rises: 15 commits by `puddle-coverage-baseline[bot]` (D metrics l.86). Lowering it needs an `Owner-OK: coverage-baseline` trailer in the PR body. PR 817 shows the trailer was enforced in the queue. | Instrumented build ~19 of a lane's 25 GB (W README l.576) |
| a11 | **Diff coverage (added lines)** | Every added or changed line must be covered, or listed with a reason in `scripts/diff-coverage-exclusions/<crate>.txt` | L (`diff-coverage-fast`), PR (light: `unit (Rust diff coverage)`), push | Yes | `check.sh` l.637 (`diff-coverage-fast`) and the `coverage` gate; exclusion files (**1,036 rows today**) | **The single most effective host gate**: 32 of 36 failed host runs stopped at it (T-1783, W README l.411). 23 preflight failures (D metrics l.317). **Gamed** through exclusions: see §F5. | ~3 min first build per worker target dir |
| a12 | **Mutation testing (cargo-mutants)** | PR: mutants on changed lines (`--in-diff`) in the crates of `scripts/mutants-crates.txt` (30 lines). Nightly: the full sweep, sharded and cached, with Sunday's run ignoring the cache. | PR, N, L (host lane for Rust diffs) | **No.** mutants.yml has no `merge_group` trigger, so it cannot be a required check (W `briefs/T-2144` l.25). | P `.github/workflows/mutants.yml`, `scripts/mutants.sh`, `.cargo/mutants.toml` (77 `exclude_re` entries, each with an equivalence argument), nextest `profile.mutants` (4 threads, 1 GiB heap cap, 20 s × 3 timeout) | GH since 2026-11-25: PR runs **903 success / 53 failure / 44 cancelled**. Nightly since 11-01: **28 / 16 / 5**. 18 `late red #<pr>` rows were created after merges (W `board-archive.md`). v0.1 release PR: mutants was "cancelled at its 60-min limit, not required" and was ignored (D `era3` l.98). | PR p50 8.7 min, p95 24 min. Nightly 1,358 runner-min/day (T-2144 l.22–23). On the host, mutants took 39 of 98 min (W README l.375). A mutant filled a 32 GB machine, hence the heap cap (nextest.toml comments). |
| a13 | **mutants-exclusions** | An `exclude_re` entry that matches no mutant, names a line number, or matches more than one file fails | L (fast), PR | Yes | `scripts/check-mutants-exclusions.py`; `check.sh` l.332 | 14 preflight failures (D metrics l.319). Stops exclusions from rotting silently. | needs `cargo mutants --list` |
| a14 | **CodeQL (default setup) + `code_scanning` rule** | Rust, JS/TS, Python, Actions | PR (default setup), host lane (`codeql-gate.sh`) | **Only through the ruleset's code_scanning rule** (high or above blocks). The analysis job itself is not required, and default setup has no queue run. | GH default setup; W `scripts/codeql-gate.sh`, `lib-codeql.sh` | GH: **190 alerts fixed on develop**. Largest groups: `rust/hard-coded-cryptographic-value` 69, `js/incomplete-hostname-regexp` 59, `rust/cleartext-logging` 39, `rust/access-invalid-pointer` 16. Exactly 1 dismissed (#234 `rust/insecure-cookie`, with a written reason). The user's no-dismiss order came from CodeQL alerts in test code of PR #670 (D lessons §11.3). | 20–25 min per PR, ~480 runner-min/day (T-2144 l.21). On the host: 37 min, disk-write contention, needed a lock and RAM slots (W README l.524–535). |
| a15 | **rustdoc `-D warnings` + doctests** | Broken intra-doc links; `missing_docs` | L, PR (full mode) | Yes in full mode | `check.sh` l.550 and l.559 | — | — |
| a16 | **gitleaks (secrets)** | Commits not yet on the base | L, PR, MQ | Yes | `scripts/check-secrets.sh`, `.gitleaks.toml` | 2026-11-17: one finding blocked 14 of 18 PRs (D `06-turning-points` l.84). 23 of 26 red `ci` runs (11-16..18) were the gitleaks **download**, not code (T-2144 l.27). | A setup-flake source until downloads got retries (`git-pins` gate) |
| a17 | **Repository hygiene** | `typos`, SPDX headers, shellcheck, workflow YAML, `standalone` (no workspace IDs leak into the public repo), `git-pins` (no `branch =` deps, retries on CI downloads), `fuzz-lock`, `openapi` contract, `dormant` (feature-gated layers absent from the shipped build), `notices`/licences | L, PR, MQ | Yes | `check.sh` fast set (l.733ff) | `standalone`: 80 preflight failures (2nd most-failed). The workspace-ID leak ran ~35 h over 94 commits before the gate existed, and the user found it (D lessons §10.6). | seconds each |
| a18 | **silent-revert** | A PR whose net diff undoes a commit from the last 14 days without naming it | PR only | Yes | `scripts/check-silent-revert.sh` | Origin: #1241 silently reverted #1233. The installed-app walk was red for 5 days (script header). | — |
| a19 | **Nightly and scheduled signal** | `stress.yml` (nextest `--stress-count 20` on a starved CPU), `fake-host-starved.yml`, `fuzz.yml`, `webkit.yml`, `soak*.yml`, `full-test.yml` (real-registry radar), `develop-nightly.yml` (dispatches the VM/Windows/msi/release dry run on develop) | N | No. `nightly-signal.yml` opens or closes a "Nightly red: <wf>" issue. | P workflow headers | GH since 11-01: stress **22 success / 21 failure**, fuzz 53 / 3, nightly mutants 28 / 16. `ci/known-flakes.tsv` holds 10 flakes found and fixed this way. | stress up to 150 min per job (stress.yml header) |
| a20 | **Daily quality report** | Open code-scanning and Dependabot alerts, plus sites without a reason, as one standing issue | N | No ("never fails on a finding") | P `quality.yml`, `ci/quality-issue.sh` | Catches what reaches develop another way | — |
| a21 | **Dependabot** | Weekly grouped cargo, actions and npm updates, with a 3-day cooldown. Patch and minor updates are auto-armed and go through the same queue. | PR, MQ | Through a1 and a2 | P `.github/dependabot.yml`, `dependabot-auto-merge.yml` (`pull_request_target`, PR code never checked out) | Dependabot alerts: 47 fixed, 1 dismissed, 1 auto-dismissed (GH) | msi PR runs failed 8 of 14, mostly Dependabot actions PRs (W Q&A l.67) |

### Local pre-PR layer (L)

**Git hooks** (P `.githooks/`):

| Hook | Runs |
|---|---|
| pre-commit | `check.sh fast` |
| pre-push | `check.sh pre-push`, which is `all` minus `ui-e2e`, `advisories` and `ui-audit`, with `diff-coverage-fast` first |
| commit-msg | rejects workspace task and decision IDs |

The pre-push hook trusts a `<sha>.pass` marker from the build host (`PUDDLE_GATE_PASS_DIR`). In the hook's own
words, that marker is "the way `git push --no-verify` would" vouch for a commit.

**`work/scripts/preflight.sh`** (T-2020) runs the cheap gates in the worker's tree before the worker takes a lane.

- Why it exists: 80 of 99 failed host pre-checks had failed a gate that runs in seconds locally (script header l.5–9).
- Trail: 31,210 per-gate events, 98.0 % ok. Grouped into runs, ~1,207 runs, of which **28 % hit at least one failed
  gate** (D metrics l.307–310).
- Most-failed gates: quality 180, standalone 80, fmt 55, clippy-changed 39 (l.317).
- An escape rate (green locally, red on GitHub) could not be computed: the trail does not record the CI result
  (metrics l.537).

**`remote-check.sh`** runs the full product gates on a 40-core host lane.

- Tiers: core (~3 min), medium (~16 min) and full. A Rust diff also gets `mutants`.
- The lander refuses to enqueue without a `<head>.pass` marker (W README l.366–380).
- A full run costs 1–1.5 h on a loaded host (T-3482).
- It was bypassed 225 times with `LAND_PRECHECK=0` (`no_host_verdict` events, D metrics l.54).
- On 2026-11-19 it was demoted by "GitHub-first landing" (D-349). After that, only a branch whose earlier PR failed
  on GitHub runs the host check first.

---

## (b) Agent-based review gates

| # | Gate | What | Where and when | Blocks? | Config | Evidence | Cost and failure mode |
|---|---|---|---|---|---|---|---|
| b1 | **Principles review before landing** | One read-only reviewer agent (Sonnet; Haiku for docs-only diffs) judges `git diff origin/develop...HEAD` against `docs/principles.md` (each principle has "This means" and "This rules out" lines) and the architecture pages, for drift. Verdict in ≤25 lines: `pass / block (N) / notes only (N)`. Each finding: `P<n> — file:line — what — why — way out`. | L, after the gates and before `land.sh` | A `block` stops the landing. Prose rule only, not machine-checked. | W `principles-review.md`; README l.647–651; origin retro 2026-10-07, action H4 / T-261 (D lessons §11.6) | 322 of 3,519 briefs carry a "Principles review" section. In the ~103 parseable verdicts: **51 pass, ~50 notes, 2 block**. model-runs.tsv: pass 14, note 8, block 1, n/a 23, unknown 14 (D metrics l.204). **Last brief that adds the section: 2026-11-25.** None of the December briefs has one. | One Sonnet run per landing. It **faded silently** once landing moved to the lander and light CI, because nothing checked that the review had run. |
| b2 | **Daily quality review** | One Sonnet agent reviews every commit since the last review: open alerts, sites without a reason, and judgment of "what scanners cannot". Findings become board rows. | N (once per UTC day, via `quality-review.sh --due`) | No; produces fix rows | W `scripts/quality-review.sh`, `quality-review-prompt.md`, `trail/quality-review.tsv` | **7 reviews, 10-27 → 11-12, ~95 findings** (D metrics §4). The 11-12 run used a Fable lead with 20 sub-agents over 225 commits: **61 findings (5 high, 36 medium, 20 low), 27 rows**. High #1 was a security defect: a guest-controlled SSH hint skipped TLS termination in `crates/puddle-proxy/src/proxy.rs:936`, an egress-policy bypass that every mechanical gate had passed (W `briefs/quality-review-2026-11-12.md` l.38–50). | **Stopped after 11-12.** "The order faded once it was only prose" (D `06-turning-points` l.78–80; D `07-validation` l.60). |
| b3 | **Rust idiom audit (T-1498, one-off)** | A scripted inventory plus agent judgment over clippy JSON and 1,587 escape-hatch sites | one-off, 2026-11-13 | No | W `scripts/rust-idiom-audit.sh`, `briefs/T-1498-*` | Found 137 `Result<_, String>`, 130 wildcard enum arms in decision code (33 in security crates), 404 fixable escape hatches, 67 stale exclusions, and 14 files over 1,000 lines (`workspaces.rs` 4,561). Some of its "smaller items" are now workspace lints: `redundant_clone`, `or_fun_call`, `use_self`, `needless_raw_strings` and `significant_drop_in_scrutinee` are all on. `wildcard_enum_match_arm` is **still not enabled**. | ~20 min |
| b4 | **Optional `/interrogate` and Fable crate reviews** | Multi-model adversarial review for security-relevant landings (proxy, credentials, guest boundary). Per-crate and architecture reviews fed the v0.2 tickets (standing order 12). | by hand | No | W README l.653–655; D lessons §6.3 (l.604); W `Q&A/2026-11-27-architecture-review.md` | No counts recorded | Fable never spawns sub-agents (usage-window limit, D lessons §5.4) |
| b5 | **Arena blind judging** | Fable judges anonymised candidates against a rubric; "mechanical checks gate pass first" | model bake-off only | n/a | W `arena/rubric.md` (D metrics §6) | Not a landing gate | — |
| b6 | **Agent-walked QA playbooks** | An agent drives the shipped app and logs PASS, UX or BLOCKED per step | per release | No | W `qa-runs/` (D metrics §5) | Playbook 11 found a CRITICAL bug: an upgrade reset every workspace root disk. Playbook 06 found a MAJOR one: a memory setting never reached the VM. | 13 h wall for one walk |

**Absent.** There was no Bugbot, no GitHub review bot and no CODEOWNERS file. No reviewer agent ever posted a status
that the ruleset required.

---

## (c) Process rules

| # | Rule | Content | Enforcement | Evidence |
|---|---|---|---|---|
| c1 | **ci-fix: a fix counts only once the next develop run is green** | For dispatch-only or scheduled workflows, start a run yourself. Queue the fix row in the same tick the red run appears. | Half. `health.sh check_ci` FAILs when the newest red run has no row citing its run ID. "Counts once green" is prose (W `traps.md#ci-fix`; prose queue item 7). | Origin: retro 2026-10-07. T-213 and T-214 were marked "done" while develop's `windows` and `vm-windows` stayed red. Red rates then: ci 25 %, windows 40 %, vm-linux 45 %, vm-windows 67 % (D lessons §10.2). |
| c2 | **Fixer ladder** | (1) `ci-repro.sh <run-id>` maps the failed jobs to `check.sh` gates and reruns only those. (2) Reproduce locally before a round counts (T-508). (3) A fresh fixer per red PR, stamped `#<pr> launched <UTC>`, never the old implementer. (4) After 3 fix rounds, an Opus investigator writes the root-cause plan first. (5) A fix is done only when the PR head moved (T-2072, `unpushed-fixes.sh`). | `fix-unattended.sh` (T-2131) stamps fixers automatically. `health.sh` FAILs on a PR red for 30 min that nobody attends. | W README l.451–462. Origin: user 2026-11-19, "change your harness to do better next time" (D `06` l.86). In 12-05..12-10, 21 briefs had a fix-round heading (W Q&A l.60). |
| c3 | **No flakes** | A rerun only gathers evidence. Every flake gets a root-cause row before the PR is left to merge. The only exception is a *shown* platform outage. | Prose plus `nextest retries = 0`. The Windows nightly runs `--retries 1`, and `ci/flaky-report.py` fails the run on any test that passed only on retry. | User 2026-10-13 (D lessons §11.2). `ci/known-flakes.tsv` holds 10 fixed flakes, used by the stress yield report. 15 flake-shape rules in `scripts/flake-rules/`. |
| c4 | **Quarantine** | A test that fails without a code change is fixed or quarantined within a day. A quarantined test still runs, has a linked issue, and stays quarantined ≤14 days. Proxy, transparency and security tests cannot be quarantined. | Prose (P STANDARDS §8 "Flaky tests") | No quarantine counts found |
| c5 | **Never dismiss an alert; never `#[allow]`** | Use `#[expect(lint, reason)]`, so a stale suppression fails the build. Never `continue-on-error` or `--no-verify` on develop. | Lints `allow_attributes`, `allow_attributes_without_reason`; `quality-gate.py` | User 2026-11-06 on CodeQL alerts in tests (D lessons §11.3). 1 CodeQL dismissal, which has a reason. |
| c6 | **Late-red sweep** | A merged PR whose non-required mutants or CodeQL check later failed gets a P1 row marked `late red #<pr>` | `late-red-sweep.sh` (T-2188), tick phase `late` | **18 late-red rows** in `board-archive.md` |
| c7 | **Red develop becomes an instant fixer** | A red develop push run becomes a P1 row in the same tick | `red-develop.sh` (T-3231, 2026-12-09) | Origin: #2184 merged with red e2e specs and sat ~3 h (D `era3` l.143–147). ~45 red-develop mentions in `board-archive.md`. |
| c8 | **Full CI by hand ~hourly (light mode)** | Dispatch ci, windows, vm-linux, vm-windows, msi and webkit on develop's head. Reds become non-blocking P1 fixer rows. | `full-ci-dispatch.sh`, `full-ci-due.sh` (T-3247) | It **stopped after 2026-12-03** because nothing prompted it, until T-3247 added the prompt (W README l.710) |
| c9 | **Bars only grow** | Never lower a bar to pass (D-144). A bar is either met, or accepted with numbers and a follow-up row (D-395: soak T8 accepted for v0.1 with 2,122 KiB measured). | Coverage `Owner-OK` trailer; prose | D lessons §11.1; D `era3` l.99–104 |
| c10 | **Automate, not manual** | A manual check is a missing test or a bad test | Prose | User 2026-11-07 and 11-17 (D lessons §11.4) |
| c11 | **Landing mechanics** | Squash only. Deletion check: `land.sh` exits 3 if the diff deletes files. PR text is checked for leaks (exit 6). No host verdict means no PR (T-1815). | `land.sh`, `test-land.sh`, ruleset | Origin: a stale local squash deleted other tasks' files (2026-10-07, D lessons §10.1) |
| c12 | **Checks are safety nets; a pass is not proof** | Every pattern gate ships a `--self-test` with lines it must catch and lines it must pass | `--self-test` per gate script | The standalone regex `D-[0-9]{2,3}` missed `(D-1)` (D lessons §10.8) |

---

## (d) Structural guards

These are lints and scripts that each encode a specific past incident. Most run in `check.sh fast` or `all`.

| Guard | Lesson encoded | Path |
|---|---|---|
| **quality gate (reason in place)** | Every `unsafe` needs `// SAFETY:`. Every `#[expect]`/`#[allow]` needs a `reason`. `#[ignore = ".."]`. A product `unwrap` needs a comment. `.expect("msg")`. A shellcheck disable needs `# why`. A deny ignore needs a reason. A coverage exclusion needs a reason column. A fixed `sleep` in a test needs a comment. `#![forbid(unsafe_code)]` at each crate root. TODO must name an owner or issue. No baseline file: a new site with a reason passes. Also counts 15 flake-prone test shapes; when a rule flips to `status: failing`, an unreasoned site fails. | P `scripts/quality-gate.py`, `quality_gate_flakes.py`, `scripts/flake-rules/`, `scripts/flake-fixtures/` (replays the original flaky code) |
| **check-gate-exit** | A gate that `exit 0`s inside `run_gate` ended the whole run as a pass. `diff-coverage-fast` did this from 10-31 to 11-16: **152 host pre-checks of 122 PRs wrote a passing marker without running clippy, coverage and the rest.** | P `scripts/check-gate-exit.sh` header |
| **verdicts-on-red self-test** | Under `set -e`, a red coverage step hid the diff-coverage verdict, so a push run "accepted uncovered lines in light CI mode, 2026-12-04" | P `scripts/check-verdicts-on-red-test.sh` |
| **silent-skips** | A test that returns early passes without testing. `PUDDLE_REQUIRE_<X>` panics in CI. The gate fails a variable that no workflow sets. | P `scripts/check-silent-skips.sh`; STANDARDS §8 |
| **dead-resolver** | No test may wait on real DNS. The coverage run executes inside a namespace whose resolver never answers. (Origin: a dead LAN resolver, 2026-11-14.) | P `scripts/dead-resolver.sh` |
| **test-hooks** | A test-only feature must never reach a release build (checked with `cargo tree`) | P `scripts/check-test-hooks.sh` |
| **early-exit-pipes** | `cmd \| grep -q` under pipefail fails 0.11 % of the time under load (SIGPIPE 141) | P `scripts/check-early-exit-pipes.sh` |
| **disallowed_methods `std::env::temp_dir` (deny)** | Clock or pid names and a shared temp dir collide in parallel tests. `flake-lints-test.sh` proves the rule still flags the original code. | P `clippy.toml`, `Cargo.toml` |
| **layering** | Forbidden crate edges from `cargo metadata`. The architecture table is regenerated from them. | P `scripts/check-layering.py` |
| **spawn** | Every child process goes through `puddle_process::command` | P `scripts/check-spawn.py` |
| **git-env / hook env** | A leaked `GIT_DIR` in hooks turned a repository bare | P `scripts/check-test-git-env.sh`, `.githooks/*` |
| **vm-tags, target-names, no-target-dirs, platform-literals, workflow-split (≤1000 lines per workflow)** | One incident each (see `check.sh` comments) | P `scripts/`, `ci/workflow-split-test.sh` |
| **mutants-exclusions staleness / no line numbers** | An exclusion keyed to a line rots | P `scripts/check-mutants-exclusions.py` |
| **Claude Code PreToolUse hooks** | `deny-variable-delete`, `deny-name-kill`, `deny-shared-tree-reset`. These protect the harness, not code quality. | workspace `.claude/settings.json` |
| **Ruleset refusals** | No direct push to develop or main, no force push, squash only. `require_extra_approval_for_unattributed_changes`. | GH rulesets |

**Meta-lesson (D `06-turning-points` §5).** "A rule that is only prose will be broken; rules recurred until they
became a script, a check, a hook or a FAIL." Every surviving quality control in this inventory is a script or a
required check. Both agent reviews, which were prose-only, died.

---

## (e) Gates that failed or were gamed, and why

**F1. Light CI mode removed the heavy gates from the merge path, and develop went red for weeks.**

What changed on 2026-11-24 (T-2157): develop's required checks went from four to one aggregate over a light job and
a unit tier. The merge queue stopped running Rust tests with coverage, the UI e2e and the VM and Windows jobs. Push
runs and the hourly hand dispatch became the only heavy signal.

What happened to develop's ci.yml push runs (GH):

| Window | Runs | Red | Green |
|---|---|---|---|
| 11-18 → 11-23 (before light CI) | — | 4 | 61 |
| 11-24 → 11-28 | 376 | **360** | 16 |
| 12-02 | 139 | 131 | 8 |
| 11-24 → 12-12, total | ~820 | **~657** | ~163 |

- Sampled failed runs (11-25, 11-27, 12-02) were red across `Rust tests`, `Rust and repository gates`,
  `hooks self-tests`, `UI gates`, `WebKit e2e` and `windows clippy`, all at once.
- Meanwhile the merge queue reported **1 failure in 1,000 runs**.
- The workspace's own window (12-05 → 12-10): 19 of 44 push runs red, 28.7 h of red develop. The named escapes are
  advisories ×3, #2184 and #2185 (UI/e2e), #2192 (Rust tests) and #2193 (hooks self-tests): **7 escapes** (W Q&A
  l.58–59).
- PR side: 14 PR rounds went red only on GitHub (UI unit 6, Rust unit 4, light gates 4, Windows clippy 2).

Why it happened:
1. A green queue no longer meant a green develop.
2. The hourly full dispatch stopped after 12-03 because nothing prompted it.
3. A red develop held build launches.
4. Preflight almost never ran the unit tier that light PRs ran on GitHub: `diff-coverage-fast` once and `ui` three
   times in 109 preflights (W Q&A l.61).

Patches that followed: `red-develop.sh` (T-3231) and T-3317 (preflight runs the unit tier).

Caveat: not every red push run was classified as a code escape versus a setup or host break.

**F2. A broken gate skipped the other gates.** `diff-coverage-fast` called `exit 0` inside `check.sh`. For 16 days
(10-31 → 11-16), **152 host pre-checks of 122 PRs passed without clippy or coverage** having run. The fix was the
`check-gate-exit` meta-lint. A second case of the same class: `set -e` swallowed the diff-coverage verdict on red
runs (12-04).

**F3. Non-required gates produced late reds.** mutants.yml has no `merge_group` trigger, and CodeQL default setup has
no queue run, so neither could be required. A PR merges in ~25 min while CodeQL takes up to 25 min.

Results:
- 53 red mutants PR runs since 11-25.
- 18 late-red rows were created after merge.
- The v0.1 release PR merged with mutants cancelled at its 60-min limit.

**F4. Pattern gates passed vacuously.** The workspace-ID leak ran ~35 h and reached 94 commits before the standalone
gate existed. Then the gate's regex missed `(D-1)`. The fix was a `--self-test` for every pattern gate. The gates
still cannot see an ID spelled out in words (D lessons §10.6, §10.8).

**F5. Escape hatches as gaming.** The quality gate "checks that a comment is there, not what it says"
(quality-gate.py header). Diff-coverage exclusions have grown to **1,036 rows**. The T-1498 audit found:

| Finding | Count |
|---|---|
| Diff-coverage exclusions of error paths a fault-injecting fake would reach | 185 |
| Stale exclusions | 67 |
| Escape-hatch sites fixable now (of 1,603) | 404 |

The coverage numbers (97.8 % lines) partly measure what agents chose to exclude.

**F6. Agent reviews faded when they were only prose.** The principles review last appears in a brief on 11-25. The
daily quality review last ran on 11-12. No script, ruleset or health check required either one. Yet the one deep
review found a high-severity egress bypass that every mechanical gate had passed (§b2).

**F7. The host pre-check was bypassed.** There are 225 `no_host_verdict` landings with `LAND_PRECHECK=0`. Then
GitHub-first landing (D-349, 11-19) removed the host check for first landings. It was justified on speed: GitHub
answers in 21–25 min, against a host p50 of 42 min.

**F8. The factory's own load caused flakes.** Sandbox load reached 106 on 40 cores with 1–20 GB of disk free. That
produced flakes, which produced fixer rounds, which produced more load (D `07-validation` item 11). Each red was then
a host artefact that the no-flake rule still had to trace.

**F9. Setup breaks masqueraded as gate failures.** 23 of 26 red `ci` runs (11-16..18) were the gitleaks download.
The `git-pins` gate now requires retries on CI downloads.

---

## (f) Top 10 gates by evidence of value

| Rank | Gate | Evidence |
|---|---|---|
| 1 | **Merge queue + one aggregate required check + ruleset with no bypass and squash only** | The backbone. When it ran the full suite, develop stayed mostly green: 11-18 → 11-23, 61 green to 4 red. When it ran only the unit tier, develop went red (F1). |
| 2 | **Diff coverage of added lines** (+ ratchet, floors, nightly bot raise) | Stopped 32 of 36 failed host runs. Baseline climbed to 97.8 / 95.4. |
| 3 | **quality-gate.py, reason in place** | The most-failed preflight gate (180). It forces a written argument at every unsafe, expect, ignore, sleep or exclusion site, and carries the flake-shape rules. |
| 4 | **clippy pedantic + restriction lints at `-D warnings` with `#[expect(reason)]` only** | The idiom audit found the classic slop markers "near zero" |
| 5 | **Mutation testing on changed lines + nightly sweep** | 53 PR reds and 16 nightly reds. Exclusions require a written equivalence proof and a staleness check. |
| 6 | **CodeQL + `code_scanning` ruleset rule** | 190 alerts fixed. High alerts block the merge. |
| 7 | **Fix-forward loop** | ci-fix rule, `fix-unattended`, `red-develop`, `late-red-sweep`, the 3-round investigator. It turned every red into an owned row; without it, reds sat for 3 h to 5 days. |
| 8 | **No-flake regime** | `retries = 0`, the retry-means-red Windows nightly, `stress.yml` (21 red nights) and `known-flakes.tsv` |
| 9 | **Meta-gates that test the gates** | `--self-test` per pattern gate, `check-gate-exit`, verdicts-on-red, mutants-exclusions staleness, silent-skips. Each was born from a gate that passed while checking nothing (F2, F4). |
| 10 | **Independent deep agent review on a schedule** | Small n, but it found 5 high findings, including a security bypass, after all mechanical gates had passed. It is the only gate that judges design and intent. |

Honourable mention: **local preflight**. 80 of 99 failed host pre-checks were catchable in seconds locally. It is
cheap, but in light mode it did not mirror the PR tier.

---

## (g) Recommended minimal gate set for factory-core

Scope: a ~20k-line Rust workspace with Postgres integration tests and tonic gRPC. Changes land through a GitHub merge
queue, and no human reviews them.

Design principles taken from the evidence:
1. **Everything that matters runs in `merge_group`**, behind one required aggregate check. No light mode. At 20k lines
   the full suite fits in about 10–15 min, so there is no speed argument for a light mode, and F1 shows its cost.
2. **One gate script** (`tools/check.sh <gate>`). Hooks, CI and agents all call it, so the gates cannot drift apart.
3. **Every gate has a self-test, and each gate prints its own verdict.** A gate never ends the run with `exit 0`.
4. **No prose-only review.** An agent review either posts a required commit status from a script, or it does not
   exist.

**Ruleset for the default branch**
- PR required, 0 approvals, squash only, no bypass actors.
- Required check: `gates`.
- Merge queue: ALLGREEN, timeout ~45 min.
- `code_scanning` rule for CodeQL at high or above.
- No deletion, no force push.

**Required job `gates`** (on `pull_request` and `merge_group`, aggregating):

| Gate | Content |
|---|---|
| fmt | `cargo fmt --check` |
| clippy | `--workspace --all-targets --all-features --locked -D warnings`. Lints: pedantic + `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented`, `dbg_macro`, `print_stdout`/`stderr`, `allow_attributes`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks`, `significant_drop_in_scrutinee`, `let_underscore_must_use`, and **`wildcard_enum_match_arm`** (the gap T-1498 found in decision code). `clippy.toml` allows panics in tests. `disallowed_methods` for each lesson as it comes. `unsafe_code = "forbid"` (already set). |
| deny | cargo-deny: bans, licenses, sources. Each ignore needs a reason. |
| test | nextest, `retries = 0`, `fail-fast = false`, slow-timeout. Postgres is a service container, and each test gets its own database (`sqlx::test` or template DBs), so tests stay independent. tonic tests bind port 0 in-process. Set `FC_REQUIRE_PG=1` in CI so a missing database panics instead of skipping (the silent-skips lesson). |
| coverage | `cargo llvm-cov nextest`. **Diff coverage of added lines** (fail). A ratchet baseline that only a bot PR raises; lowering needs an `Owner-OK` trailer in the PR body. Exclusion file with a reason column, a staleness check, and a **row count tracked in the nightly report** (F5). |
| mutants | cargo-mutants `--in-diff` on the core crates, run **in merge_group too** so it can be required. Equivalent-mutant exclusions with a written argument, keyed by function name, with a staleness gate. Heap-capped nextest `mutants` profile. |
| docs | rustdoc `-D warnings` + doctests |
| proto | `buf lint` and `buf breaking` against the base (for the tonic `.proto` contract) |
| secrets | gitleaks with a pinned, retried download |
| reasons | A Rust-only port of `quality-gate.py`: `SAFETY:`, `reason=`, `#[ignore = ..]`, tracked TODOs, a comment on any test `sleep` |
| meta | Self-tests of all gate scripts. Fails an `exit 0` inside a gate. |

**Required agent check `review`.** It is a script that launches one read-only reviewer agent over
`git diff base...HEAD` against `DESIGN.md` and `ARCHITECTURE.md` principles, and posts a commit status.

- `pass` or `notes` → success. `block` → failure.
- The verdict format is the one in `principles-review.md`.
- A missing status blocks the merge, so this review cannot fade the way it did in puddle (F6).
- It can run on the PR head only; a status on the PR head is enough for the queue if it is listed as required. Note
  that GitHub requires checks to report in `merge_group` too, so post the same status for the queue's SHA, or keep it
  inside `gates`.

**Not required, but owned by the loop**
- CodeQL default setup (rust). There is no queue run, so add a **late-red sweep** that turns a red on a merged PR into
  a P1 row.
- Nightly runs, each red opening or updating an issue (the `nightly-signal` pattern):
  - cargo-deny advisories,
  - the full mutants sweep,
  - a stress run (`nextest --stress-count` under `taskset` with busy loops),
  - a coverage-baseline raise PR,
  - a weekly deep agent review (b2), which produces issues.

**Process rules, scripted from day one**
- A red default-branch run becomes a fixer task in the same tick. The fix counts only when the next run is green.
- No reruns as a fix. Every flake gets a root-cause task. Quarantine ≤14 days with an issue, never for security tests.
- 3 fix rounds trigger an investigator.
- `#[expect(reason)]` only, and no dismissed alerts without a written reason.

**Skip from puddle.** VM and Windows tiers, UI and e2e, SPDX, standalone and leak gates, openapi (replaced by buf),
the host-lane pre-check (GitHub is fast enough at this size), and fuzz (unless a parser faces untrusted input).
