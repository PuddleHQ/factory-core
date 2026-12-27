# Quality gates

No human reviews factory-core's code. The user said so on 2026-12-20: "I dont
review the code. Take inspiration from the quality gates of puddle to find out
how quality was kept under control there". Quality therefore comes only from
the gates on this page. The design follows the research in
[research-puddle-quality-gates.md](research-puddle-quality-gates.md), cited
below by its section labels (a1 to a21, b1 to b6, F1 to F9, and §g).

## Four rules the gate set keeps

Each rule comes from a puddle failure.

1. **Every gate runs on every change, in the merge queue too.** There is no
   light mode and no path filter. Puddle's light CI left the queue running the
   unit tier only, and develop's push runs were then red on about 657 of 820
   runs in three weeks (F1).
2. **One script runs the gates.** `scripts/check.sh` is what CI, the git hooks
   and agents run, so the gates cannot drift apart (§g principle 2).
   `scripts/ci-workflow.py` holds the workflow to that: see
   [The required checks](#the-required-checks).
3. **A gate that stops early fails.** In puddle, one gate's `exit 0` ended the
   run as a pass and skipped clippy and coverage on 152 pre-checks over 16 days
   (F2). Each gate here runs in its own `bash` process under
   `set -euo pipefail`. It passes only when it exits 0 and reaches its last
   statement, `end_of_gate`, which writes the marker the run looks for.
   `scripts/check.sh --self-test` proves that a failing command, an errexit, a
   pipefail, an early `exit 0` and an early `return 0` each fail the run, that
   every gate function ends with its one `end_of_gate`, and that the gates
   after a failure still run and print their verdicts.
4. **A rule that is only prose does not count.** Puddle's two agent reviews
   were prose rules and both faded (F6, b1, b2). The agent review here is a
   required commit status that a missing review fails (see
   [The review gate](#the-review-gate)).

## What the gates cost

Measured on 2026-12-21 for pull request 4, which adds the whole codebase, so
every line and every mutant is in scope:

| Where | Run | Time |
|---|---|---|
| Local, 16 cores, warm build | `scripts/check.sh ci` (every gate but mutants) | 73 s; `test` 65 s of it |
| CI, `checks` job | the same gates, cold build | about 6 minutes |
| CI, `mutants` | 1,851 mutants in 62 shards: 1,534 caught, 287 unviable, 0 missed, 0 timeouts | 22 minutes wall; the slowest shard 21 minutes; 830 runner-minutes in all |

A later pull request mutates only the lines it changes, so it starts one
shard per 30 of its mutants.

## Run the gates

```sh
scripts/check.sh              # every gate
scripts/check.sh fast         # the gates that take seconds
scripts/check.sh clippy test  # named gates, in that order
scripts/check.sh --list ci    # the gates of a set
```

The tools are pinned in `mise.toml` and the toolchain in `rust-toolchain.toml`.
Run `mise install` once. A gate refuses a tool whose version differs from the
pin. Each gate prints `==> <gate>` before its output and `<== <gate>: <verdict>`
after it, and the run ends with a summary line per gate. A failed run then
repeats the last three lines of each failed gate, so a reader who keeps only
the end of the output still sees the reason. A gate writes to a file, and the
run copies that file to its own output until the gate ends. A process that a
gate leaves running therefore does not keep the run waiting. A run that ends
before its gate kills the gate and the processes it started, so
`scripts/check.sh clippy | head` leaves no cargo behind that holds the build
lock. They get SIGTERM, and SIGKILL when one of them still runs after 3 s,
unless a second signal ends the run first. The `mutants` gate gets 120 s,
because cargo-mutants deletes its copies of the tree when it ends. A process
that moved to a process group of its own is not ended.

`DIFF_BASE` names the commit a change is measured from. CI sets it to the pull
request's base, the merge queue's base or the previous `master` head. Without
it, the gates use the merge base with `origin/master`.

The optional git hooks run the same script. To turn them on, run
`git config core.hooksPath .githooks`. The pre-commit hook runs `fast`. The
pre-push hook runs `ci`. Git gives a hook `GIT_DIR`, `GIT_INDEX_FILE` and
similar variables. `check.sh` unsets all that `git rev-parse --local-env-vars`
lists before it runs anything, so each `git` in a gate or a fixture finds its
repository from its own directory. Without that, a fixture's commits landed on
the branch of the worktree that ran the hook.

A hook's gates therefore read the working tree and the repository's index, not
the index of the commit the hook runs for. `git commit -a` and
`git commit <path>` build that index apart. After a `chmod +x`,
`git commit -a` fails `reasons` on a mode that the commit would have fixed.
Run `git add` first, and the hook passes. This is left as it is: a gate that
followed `GIT_INDEX_FILE` would let the caller choose the index that the
fixtures write to, and that was the fault above. CI judges the commit itself.

## The gates

The `Where` column uses these labels. L is a local run or a git hook. CI is the
`checks` job, or the `mutants` shards, on `pull_request`, `merge_group` and
pushes to `master`. N is the nightly workflow. Every CI gate blocks the merge
through the one required check, `gates`.

| Gate | What it checks | Why (research) | Where | Blocks |
|---|---|---|---|---|
| `selftest` | The self-tests of `check.sh`, of `follow.py` (copies a gate's output) and of every pattern script: `reasons.py`, `built-first.py`, `diff-coverage.py`, `coverage-totals.py`, `mutants-exclusions.py`, `mutants-verdict.py`, `ci-workflow.py`, `post-review-status.sh`; and `ci-workflow.py` over the YAML files of `.github`, this table and the gate sets | A pattern gate that passes on nothing is worse than none (F4, c12, §d check-gate-exit) | L, CI | yes |
| `fmt` | `cargo fmt --all --check` | a3 | L, CI | yes |
| `reasons` | Every risky site carries its reason where it is. See [Written reasons](#written-reasons). | Puddle's most-failed preflight gate, 180 failures (§d quality gate, f rank 3) | L, CI | yes |
| `links` | Every relative Markdown link and anchor resolves (`tools/check-links.py`) | The repository's design docs are its specification | L, CI | yes |
| `shellcheck` | Every tracked `*.sh` at style severity | a17 | L, CI | yes |
| `secrets` | gitleaks over the commits since the base, after it has flagged a planted token | a16; F4 for the planted token | L, CI | yes |
| `deny` | cargo-deny: licences, bans and sources always; advisories when `Cargo.lock` changed since the base | a6, a7 | L, CI | yes |
| `clippy` | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` over the workspace `[lints]` | a4, b3, f rank 4 | L, CI | yes |
| `rustdoc` | `cargo doc` at `-D warnings` with private items, and the doctests | a15 | L, CI | yes |
| `test` | `cargo nextest run --workspace --profile ci`, instrumented for coverage, with `retries = 0` | a8, c3 | L, CI | yes |
| `coverage` | Floors, a baseline that may only rise, and every added line covered | a10, a11, f rank 2 | L, CI | yes |
| `mutants` | cargo-mutants on the changed lines: no mutant survives | a12, F3, f rank 5 | L, CI (sharded) | yes |
| `advisories` | `cargo deny check advisories` over every dependency | a7 | N | no; opens an issue |

### clippy

The workspace `Cargo.toml` turns on `pedantic` and puddle's restriction set:
`unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`,
`unimplemented`, `dbg_macro`, `print_stdout`, `print_stderr`, `exit`,
`allow_attributes`, `allow_attributes_without_reason`,
`undocumented_unsafe_blocks`, `let_underscore_must_use`,
`significant_drop_in_scrutinee` and the T-1498 idiom lints (a4, b3). It adds
`wildcard_enum_match_arm`, which puddle never turned on although its audit
found 130 wildcard arms in decision code (b3). `unsafe_code` is `forbid`.

Tests may unwrap, expect, panic and index (`clippy.toml`). Production code may
not: the census of 2026-12-20 found no `unwrap` in production code and about
25 `expect` sites, which became error handling or an `#[expect]` with a
reason. `missing_errors_doc` and `missing_panics_doc` are off: the crates are
internal, their errors are typed enums, and panics are denied instead of
documented. `fc-proto` keeps its own lints because it is the code tonic
generates.

A lint is suppressed only by `#[expect(lint, reason = "...")]` on the smallest
item. An `expect` fails the build once the lint stops firing, so a stale
suppression cannot stay.

### test

nextest runs every test with `retries = 0` in every profile
(`.config/nextest.toml`). A test that passes only on a retry is a flake, and a
flake is a bug to root-cause (c3). `scripts/reasons.py` fails any profile with
retries. The tests need no service: Postgres is the bundled embedded server of
`fc-testkit` (J104), and the probe tests drive `tmux`, which the CI setup
installs when the runner lacks it.

The `test` gate fails when a process of the build outlives the suite, such as
a runtime that a test's daemon left running, and names it. The `test` gate
runs the tests instrumented, so the `coverage` gate reads the same run. The instrumentation uses LLVM's continuous mode: each counter is
written to its file as it changes. Most of `fc-core` and `fc-daemon` is tested
through `factory-core` and `factory-daemon` processes that a test kills, or
that abort at a kill point. Without continuous mode those processes record
nothing, and `fc-core` measured 0 % lines. With it, the processes count like
in-process code.

**One library is optimized.** The random walks of `fc-domain` spend their time in
the rules of the library `fc_domain`. So `scripts/rustc-workspace.sh`, which
`.cargo/config.toml` names, compiles that library with `opt-level = 1` in each dev
build. Overflow checks and debug assertions stay on. The 2,131 tests of the crate
then take 121 s of processor time and not 779 s, and the longest one 6 s and not
31 s (mean of 2 runs without coverage, 2026-12-27). So on a busy machine they
stay far from their limits. One build of the library takes 52 s of processor
time more, for each mutant of `fc-domain` too. The tests of a mutant save about as
much: 9 mutants took 2,219 s in all, and 2,189 s before. The setting of cargo,
`[profile.dev.package.fc-domain]`, holds for the whole package. It would optimize the
100 test binaries as well, and a build would take four times the processor time.

### coverage

`cargo llvm-cov report` over the `test` run, then three checks. The `test`
gate records the tree it measured: HEAD and a hash of the working directory's
files. The hash covers the tracked files, the staged files and the files that
git does not ignore. It reads every file's content and trusts no file time. An
ignored file that is not staged, such as a build output, is not in the hash. The
`coverage` gate refuses a run whose record is not the tree it stands on, so a
commit or an edit after the tests needs a new test run.

- **Floors.** Lines and regions stay at or above the floors in
  `scripts/check.sh`.
- **A baseline that may only rise.** `scripts/coverage-baseline.json` holds the
  last accepted totals. A run may measure up to 0.05 points below it, for
  timing-dependent paths. A change that lowers the file fails: nobody would
  review the lowering (c9).
- **Every added line covered.** `scripts/diff-coverage.py` reads the lines
  `git diff <base> HEAD` adds to `*.rs` files. Each one that the report lists
  with zero hits fails the gate, unless `scripts/coverage-exclusions.tsv`
  names it (a11). An added file under `crates/*/src/` that defines a function
  and has no record in the report also fails: no instrumented test binary
  compiled it, so nothing in it was measured. The diff ends at HEAD, so the gate
  first fails when a tracked file differs from HEAD or a `*.rs` file is not
  tracked, and names the files.

### mutants

cargo-mutants mutates every changed line (`--in-diff`) and runs the mutated
package's tests through nextest's `mutants` profile. A mutant no test catches
fails the gate. So does a mutant whose tests time out. The merge queue runs
the gate too, unlike puddle's `mutants.yml`, which had no `merge_group`
trigger, could not be required, and produced 18 late reds after merges (F3).

CI splits the mutants into shards. The `mutants-plan` job deals the mutants in
scope to shards of one crate each, by the measured time of a mutant of that crate
(`scripts/nightly-mutants.py --change`). A shard gets about 12 minutes of
mutants. Its setup, its build, its unmutated tests and the second look below come
on top, and it should be done in 35.

The merge queue drops an entry after 60 minutes, the wait for a runner included.
40 shards run at a time, so other pull requests find runners. From about 480
mutants the shards therefore run in two waves. A change of about 1,500 mutants
does not fit in the 60 minutes: split it.

Shards once had 15 mutants of any crate. The slowest of #168 took 58 of its 60
minutes: 12 for the unmutated tests of three crates, 15 to build its 15 mutants,
25 to test them and 6 for the second look. All 20 took 790 runner-minutes. Three
things take that away, and each mutant still meets every test of its crate:

- A shard has one crate, so it does not run the unmutated tests of the others.
- The slow tests run last (`priority` in `.config/nextest.toml`), and a failing
  quick test ends the run of its mutant before they start.
- The build has no debug information (`CARGO_PROFILE_DEV_DEBUG`).

Computed from the logs of #168, the same mutants take 25 shards. The longest
takes 27 minutes, or about 42 at worst with the second look. All take 410 to 615
runner-minutes (estimates, no run of CI has had it yet).

**A time limit alone is no proof.** cargo-mutants counts a mutant as caught
when any test fails. On a busy machine a test also fails because it ran out of
time, and the gate then passed mutants that CI missed (#57).
`scripts/mutants-verdict.py` therefore reads the failed tests of each catch
after the run. A test that failed within 10 s proves its catch. A mutant runs
again when nextest killed its test, when the test failed later than that, or
when the log names no failed test.

1. The tests that ran out of time run alone, one at a time, first on the
   unmutated tree and then under the mutant. The catch is proven when they pass
   on the first and fail on the second within 30 s, which is sooner than a test
   gives up a wait. A later failure proves it when the first took at most half
   that time. A mutant that makes a loop endless is proven this way. Both times
   leave out the build of the workspace, which `daemon_e2e`, `review_faults` and
   `decision_faults` of `fc-core` otherwise do in their own time. The first build in a target folder is never in a
   test's time (`.config/nextest.toml`): on a slow CI runner it ran past the 300 s of a test, on the
   unmutated tree (2026-12-26).
2. A mutant that passes them alone was caught by the load. It runs once more
   against every test. A test must then fail within 10 s, or the gate fails.

The gate fails and names each mutant that is not proven, with the reason and
what to do: write a test that catches it, make a slow test faster, split the
change, or run the gate again when the machine is not busy. The logs of the
runs again are in `alone-<package>` and `again`, inside `mutants.out`. Each
shard judges its own catches.

**What it costs.** Expect a few minutes in most runs. Each of five CI runs of
2026-12-24, from before this script, had a catch that it would have tried
again, for an estimated 3 minutes more. It was mostly `status -> Default` in
`operator.rs`: a `daemon_e2e` test catches it after its build, so later than 10
s. One such mutant took 155 s more in place and 210 s in a copy of the tree,
measured on a developer's machine. The runs again of one shard take 20 minutes
together at most (`AGAIN_MAX_S`). Past that the gate fails and names the
mutants that it did not settle. A shard has about 12 minutes of mutants: 10 of
`fc-core`, 14 of `fc-domain` or 72 of `fc-github`. So those that hang should fit
in that time, and this reason comes before the job's limit of 60 minutes, which
gives none. A change with too many that hang has to be split.

**The copies go to a disk.** A local run builds the mutants in copies of the
tree, in `TMPDIR`. When that is memory (a `tmpfs`), the gate uses
`~/.cache/factory-core-tmp` instead. The copies once filled 15 GB of memory (#33).

A local run makes 2 copies (`MUTANTS_JOBS`) and builds them without debug
information (`CARGO_PROFILE_DEV_DEBUG=0`), as the CI jobs do. That took 16 GB in
all, where 4 copies with it took 129 GB (2026-12-26). The gate starts only when
the disk has 10 GB free for each copy, or 40 GB for each with debug information.

**A test process has a memory limit.** A mutant can make a loop that adds to a
string without end. On 2026-12-25 such loops took all the memory of CI runners
(#150, #151). Each shard ended with "The runner has received a shutdown signal"
and named no mutant. The gate now starts each test through cargo's target
runner, `prlimit --data`, with `mutants_memory_mib` of `scripts/check.sh`.

- The limit is 1,024 MiB of writable memory (`RLIMIT_DATA`) for each process.
  The processes that a test starts inherit it. The highest use on 2026-12-25 was
  161 MiB, by the core's own process. A CI runner has 16 GiB and runs four tests at once.
- A process that asks for more aborts, its test fails, and the mutant counts as
  caught. The gate prints the logs, which carry the mutant's place in their name.
- The unmutated tree runs under the same limit. When it fails, the gate names
  the limit and `mutants_memory_mib`.
- `ulimit -v` does not fit. It counts reserved address space, of which the
  same tests take up to 1.3 GiB.
- The compiler is outside the limit, because it needs more (1.5 GiB for `rustc`).
  The build that `daemon_e2e`, `review_faults` and `decision_faults` start themselves lifts it.
- The limit holds for one process. It does not count files in a `/tmp` that is
  memory, and it does not stop a mutant that starts processes without end.
- A local run has more tests at once: one per core for each of `MUTANTS_JOBS`
  mutants. The first test that dies ends its mutant's run. Lower `MUTANTS_JOBS`
  on a machine with little memory.

**What a test must do.** The rule sees only failures that take time, and it can
only tell a slow failure from a time limit when the test itself is quick.

- A test takes less than 15 s on an idle machine. A longer one can fail after
  30 s or more, and that is then less than twice its normal time. The gate
  refuses such a catch, on an idle machine too. Three tests of the usage probe
  took 30 s, because they sat out its wait for a start. That wait is a setting
  now (`probe.start_wait_s`), and they take 5 s. A failure within 10 s also
  needs no run again.
- A test asserts no upper bound on real time below 30 s. One that fails such a
  bound within 10 s still counts as a catch. A test uses tokio's paused clock,
  counts polls, or makes the wrong wait longer than its own patience.
- A limit in the product of 10 s to 20 s stays a gap. When the load makes one
  run out (`REPLY_WAIT`, `KILLED_LIMIT`, `GRANT_WAIT` in `fc-daemon`), its test
  can fail before 30 s, alone too, and the failure counts as proof. No run has
  shown it yet.

### Written reasons

`scripts/reasons.py` is a Rust port of puddle's `quality-gate.py` (§d). It
checks that a reason is there, not what it says. The reason is for the next
reader, human or agent. It fails:

- any `#[allow]`; the one exception is an inner `#![allow(dead_code, reason)]`
  in a test module that several test binaries share;
- an `#[expect]` without a `reason`;
- a bare `#[ignore]`;
- `unsafe` without a `// SAFETY:` comment;
- a sleep in test code that is neither inside a polling loop nor explained by
  a comment;
- a TODO, FIXME, XXX or HACK that names no owner, issue or URL;
- a `# shellcheck disable` without a reason;
- a coverage or mutants exclusion without a reason, or more exclusions than
  the cap;
- a `deny.toml` advisory ignore without a reason, or a `.gitleaksignore`
  fingerprint without a comment above it;
- a nextest profile with retries;
- a tracked script that git stores without its executable bit.

### Exclusions

Puddle's diff-coverage exclusions grew to 1,036 rows, and its audit found 185
of them were error paths a test could reach (F5). Exclusions here are capped,
keyed so they cannot drift, and fail when stale.

- **Coverage.** `scripts/coverage-exclusions.tsv` has one row per line:
  `file<TAB>enclosing fn<TAB>line text<TAB>reason`, or `*` for the function
  and the text for a whole file. A row keyed by function and text survives
  edits above the line. A row excuses one uncovered line: two uncovered lines
  with the same function and text need two rows, so a new untested `}` or
  `return;` beside an excused one fails the gate (J128). A row that excuses no
  uncovered line any more fails the gate, so the list shrinks as tests
  grow. A row whose reason starts with `racy: ` is for a line that runs or
  not by a race at process exit, so the same commit can cover it in one run
  and not in the next. Such a row passes whether its line is covered or not.
  It must therefore name exactly one line of the source: its function and
  text match one line of the file, which a trailing comment on the line
  makes sure of. A racy row that matches two lines fails, and so does one
  that matches none, so a new untested line cannot pass on a racy row in a
  run where the race covered the row's own line (J129).
- **Mutants.** `.cargo/mutants.toml` `exclude_re` holds one regex per line,
  each under a comment that argues why no test can tell the mutant from the
  original. A regex keyed to a line number, or one that matches no mutant,
  fails (`scripts/mutants-exclusions.py`).
- **Caps.** `scripts/check.sh` caps each list at 40 entries. At 20,000 lines,
  40 is room for the process glue and the equivalent mutants this landing
  found, with space for a few more. Raising a cap is a change to
  `check.sh` that the review gate reads.

## The review gate

Every mechanical gate passed puddle's egress bypass; only a deep agent review
found it (b2). Puddle's reviews faded because nothing required them (F6). Here
the review is a required commit status, `review`, so a missing review blocks
the merge.

**The status.** `scripts/post-review-status.sh <sha> <state> <description>`
posts it with `gh`. `success` means the verdict was pass or notes only.
`failure` means block. `pending` means the review runs. `error` means it could
not run. The description is the verdict's one-line summary. `REVIEW_URL` links
the full report.

**The merge queue.** The queue tests a commit of its own, and a required
status must be on that commit too. The queue squashes: its commit for a pull
request has one parent, which is the head of `master` or the queue commit of
the entry in front. GitHub names the commit's ref
`gh-readonly-queue/<base>/pr-<n>-<sha>`, and the sha is that parent, not the
pull request's head. `scripts/post-review-status.sh --queue <pr> <state>
<description>` posts the verdict on the queue commit only when all of these
hold. Otherwise it posts nothing and names the one that failed.

- The pull request targets the default branch. The verdict is for a merge into
  that branch only (see "The reviewer" below).
- The newest `review` status on the pull request's head is the same verdict. A
  head that changed needs a new review first, and a later `failure` overrules
  an earlier `success`.
- Exactly one ref is named `pr-<n>-<sha>` for the pull request. `pr-2-` does
  not match `pr-20-`.
- The queue commit has one parent, and it is the commit that the ref names.
- The queue commit's tree is the tree of the reviewed head merged onto that
  parent. The script fetches both commits into a throwaway repository and
  compares the queue commit's tree with the result of `git merge-tree`, which
  needs git 2.38 or later. The test holds when `master` moved after the pull
  request branched and when another entry is queued in front, because it
  merges onto the queue commit's own parent. A queue commit built from an
  earlier head has another tree and gets no status.

`scripts/post-review-status.sh --self-test` runs these cases offline, with a
stub `gh` and throwaway repositories, in the `selftest` gate. When the queue
rebuilds an entry, the new queue commit needs the status again.

**The reviewer.** One read-only agent judges `git diff origin/master...<head>`
against `DESIGN.md`, `ARCHITECTURE.md` and the flow the change implements. The
diff is always against the default branch, whatever the pull request's base
is. A pull request that is stacked on another branch is reviewed together with
that branch's changes, so a later change of its base to `master` adds nothing
that the review did not read. The status carries the verdict and not the diff
it was given for, so no script checks which diff the reviewer read. It answers in
puddle's verdict format (b1): `pass`, `notes only (N)` or `block (N)`, each
finding as `file:line, what, why, way out`. The reviewer never wrote the
change. For a new head of a reviewed pull request, it also gets the previous verdict and
says which findings are fixed.

**In the factory.** The core runs the review as a job of a new kind, `review`,
dispatched when a pull request's head changes. Its typed result is the
verdict, and the core posts the status from it. J116 proposed this.
[Flow 6 §3.1](flows/flow-06-landing.md#31-the-review-job-mwe) now draws it for the MWE,
once per head and after the other required checks (the job confirmed 2026-12-22, its
details **judgment**, F6-J15). It is built (#84). For the driver's own pull
requests the session that coordinates the work still runs the review and posts the status.

**Forgery.** A workflow in the repository can post a status named `review` with
its own token, and a pull request can change the workflow. In the MWE the core
therefore arms a factory pull request only on its own recorded verdict for that head, and
ignores the status (**judgment**, F6-J16; built, #81). GitHub still accepts a forged status,
so a pull request that something else puts in the merge queue can merge without a review.
Pinning the required check to the factory's GitHub App (`integration_id` in the ruleset)
would close that hole (J117). It would not stop a worker that runs as the core's own OS user
([flow 6 §3.4](flows/flow-06-landing.md#34-what-stops-an-attack-on-a-review-and-what-does-not-mwe)). The MWE does not pin it, because the driver could then not
post for its own pull requests, and could not repair a core that is down.
[Flow 6 §3.2](flows/flow-06-landing.md#32-who-can-post-the-review-status-mwe) has the
remaining risk, which the user accepted for the MWE on 2026-12-22.

## The required checks

`.github/workflows/ci.yml` has four jobs: `checks` (every gate but mutants),
`mutants-plan`, the `mutants` shards, and `gates`. The `gates` job needs the
other three, runs whatever they ended with, and fails unless each succeeded.

`scripts/ci-workflow.py` ties the workflow, the script and this page together
(J130). It runs in the `selftest` gate and fails unless all of these hold:

- every YAML file under `.github` reads as the structure that
  `scripts/ci-expected.json` holds for it. The files are `ci.yml`,
  `nightly.yml` and the setup action, which runs before every gate. The
  structure is every key, every list item and every scalar as it is written:
  the triggers, each `env`, `permissions`, `needs`, `if`, `strategy`,
  `outputs` and `runs-on`, every step with every key, and the commit of every
  action. Any difference fails, and the check prints its place, what it
  expected and what it found. A YAML file that the expectation does not name
  fails, and so does a named file that is gone;
- the script read every line. It knows mappings, lists, inline `[a, b]`
  lists, plain and quoted scalars and `|` blocks. Any other YAML fails the
  check with its line number: a flow mapping, an anchor, a folded scalar, a
  quoted key, a key that is there twice. A character that is not printable
  ASCII or a line feed fails the same way, a tab too, because Python and GitHub's
  YAML reader disagree about which other characters are blanks and which end a
  line: after a no-break space GitHub runs `# || true` as part of the command,
  and Python reads it as a comment;
- `gates` needs every other job of `ci.yml`. A `ci.yml` that is gone, or that
  has no `jobs`, fails;
- the gates that [the table above](#the-gates) marks `CI` are exactly the
  `all` set of `check.sh`, each blocks, and the `ci` set is `all` without
  `mutants`.

Two earlier versions of the check listed the settings that skip a gate, such
as `continue-on-error`, an `if` or another `DIFF_BASE`. Each review found
settings that the list lacked: `shard: [0]` in the mutants matrix,
`SHELLOPTS: noexec`, a step that overwrites `check.sh`. The check now lists
nothing. A change of CI changes `scripts/ci-expected.json` in the same diff,
and the review gate reads there what changed.
`python3 -I scripts/ci-workflow.py --root . --write` writes the expectation
from `.github` as it stands. Comments, blank lines and the order of keys are
not pinned. The one rule that is kept is `gates` needs every job, because a
diff does not show the line that a new job should have added.

The check does not judge a change. These pass it, and the review gate is what
holds them:

- an edit of `.github` that comes with the same edit of the expectation;
- an edit of a file that the steps run: `scripts/check.sh` and the scripts it
  calls, `.github/gates-verdict.py`, `mise.toml`, `rust-toolchain.toml`. The
  number of mutants shards is one of these. The matrix, the plan job's outputs
  and the plan step are pinned, and the plan itself is
  `scripts/check.sh --mutants-plan`;
- an edit of a file that sets what a gate does: `.config/nextest.toml`, the
  files of `.cargo/`, `clippy.toml`, `deny.toml` and the `[lints]` of
  `Cargo.toml`;
- a change that takes a gate out of both sets of `check.sh` and out of the
  table. Out of the sets alone it fails, because the table is the pinned list
  of gates and still names it.

The check reads files only. It does not see what an action does at its pinned
commit, the runner image behind `ubuntu-latest`, or any setting of the
repository. It does not check the ruleset, which the next paragraph describes.
CI runs the workflow and the scripts as the pull request has them. A pull
request that takes the `selftest` gate out of both is not stopped by this
check. The review gate and the ruleset are what remain.

The ruleset requires `gates` and `review`, and a `code_scanning` rule blocks on
a CodeQL alert of high severity or above (a14). `crates/fc-github`
`apply_settings` writes those rules on an enrolled repository.

## Scheduled gates

`.github/workflows/nightly.yml` runs at 03:17 UTC. A red job opens an issue
titled `Nightly red: <job>`, or comments on the open one. A fix counts once
the next run of the job is green (c1), and for `mutants` once a run of the part
that found it is.

| Job | What it does |
|---|---|
| `advisories` | `cargo deny check advisories` over every dependency. A new advisory against a dependency already on `master` lands here, not in every open pull request (a7). |
| `mutants` | One part of all mutants, sharded; the nights take the parts in turn ([below](#the-nightly-mutants)). It catches a test that grew weaker after the lines it guarded were last changed. |
| `coverage-baseline` | Runs the tests and coverage on `master`. It is red when a test fails, or when the coverage is below its floors or its baseline. The baseline can rise when the new one, in steps of 0.1 points, leaves at least 0.1 points below the measured totals. That is no fault, so the job stays green. The summary of the run holds the new baseline for a person to commit, and so does each issue that the same run writes for a red job. |

### The nightly mutants

One night cannot test every mutant. On 2026-12-25 the sweep had 6,555 mutants in
80 shards, and 70 of them were cancelled at the limit of 90 minutes. It never
reached 1,173 mutants, always those at the end of the list. It held the runners
for three hours, 7,172 runner-minutes in all.
`scripts/nightly-mutants.py` therefore plans each night:

- The mutants are dealt to parts, and each night takes the next part. More
  mutants make more parts, not a longer night. A part aims at 36 shards. On
  2026-12-26 there were 5 parts of 37 to 40 shards.
- What a mutant is decides its part: its file, its function and its change, not
  its line. A merge moves no mutant to another part, unless it changes one of
  the three or the number of parts. In a replay over 40 commits, while the parts
  grew from 3 to 5, no mutant waited more than 7 nights for its next test.
- The mutants of a part and a crate are dealt to shards of about 30 minutes, by
  the measured time of one mutant of that crate (`COST_S`). A shard has one
  crate, so its unmutated run tests that crate and not all seven. Setup and
  unmutated run come on top, so a night is about 45 minutes (an estimate, no
  night has run yet). A shard is cancelled after 75.
- **A green part is not a green whole.** The name of each job, the summary of the
  run and the issue say which part ran, such as `2/5`. A shard that fails, is
  cancelled or runs out of time makes the job red.
- `gh workflow run nightly.yml -f part=2/5` tests one part again. It has the
  missed mutant as long as its file, its function and its change keep their
  names, also when the number of parts has changed since. `part=all` tests every
  mutant, 40 shards at a time.

Three things save time, and the same mutants meet the same tests:

- The build has no debug information (`CARGO_PROFILE_DEV_DEBUG`). A
  mutant of `fc-domain` builds and links about 80 test binaries. That took 273 s
  of processor time with debug information, and 162 s without.
- The slow tests run last (`priority` in `.config/nextest.toml`), for pull
  requests too. A failing quick test then ends the run of a mutant before the
  random walks start. A mutant of `fc-domain` waits 16 s for its failing test and
  not 30 s, computed from the logs of the run of 2026-12-25.
- Each crate has a build cache of its own, unless GitHub dropped it: the caches
  of the repository are at their limit of 10 GB. Before, the plan job saved the cache
  of all shards. It builds nothing, so the cache held 72 MB, and every shard
  built 278 crates.

The weekly deep review (b2) is designed but not built. One agent reviews every
commit of the week with sub-agents per crate, and each finding becomes an
issue. Like the per-PR review, it needs the `review` job kind (J116).

## Open items

- **Lines the coverage report does not list.** A line with no entry in the
  report passes as "not code". That is right for a comment or a type, and
  wrong for a generic function that no test instantiates. The check for a
  whole file with no record catches the larger case only.
- **The fsync and wall-clock mutants.** Six of the mutant exclusions are
  equivalent only because the code reads the wall clock or fsyncs directly.
  A clock and a sync point that tests can control would turn them into
  caught mutants.
- **Leaked processes under mutants.** A mutant that stops the daemon from
  killing its runtime leaves `fc-fake-runtime` processes behind on a local
  machine. CI's runners are thrown away after each job, so the gate is not
  affected, but a local `scripts/check.sh mutants` run can leave them.
- **The read-back of the ruleset** does not yet record the code-scanning rule
  (J121).

## What is not here, and why

- **CodeQL as a job.** The repository uses CodeQL default setup, and the ruleset's
  `code_scanning` rule is what blocks. Default setup has no queue run, so a
  late red after a merge is possible (F3). A late-red sweep is open work.
- **buf lint and breaking.** §g proposed them for the `.proto` contract. They
  are left out for now: the contract has no consumer outside this repository
  yet.
- **A stress run** (§g nightly). Left out until the suite's flakes are gone;
  the `test` gate with `retries = 0` is the first line.
