#!/usr/bin/env bash
# The quality gates in one place. CI, the git hooks and agents all run this
# script, so the gates cannot drift apart (docs/08-quality-gates.md).
#
#   scripts/check.sh                 every gate (the `all` set)
#   scripts/check.sh <gate|set>...   the named gates and sets, in order
#   scripts/check.sh --list [set]    print a set's gates, run nothing
#   scripts/check.sh --self-test     prove that a failing gate fails the run
#   scripts/check.sh --mutants-plan  print CI's mutants shard list (JSON)
#   scripts/check.sh --nightly-plan [part]  print the nightly mutants shards (JSON)
#
# Each gate runs in its own bash process with `set -euo pipefail`, after the
# gates before it whatever their verdict, and prints its own verdict. The run
# ends with one summary line per gate and fails when any gate failed. A gate
# passes only when its process exits 0 *and* reaches its last statement,
# `end_of_gate`: an `exit 0` or a `return 0` halfway through a gate is a
# failure, not a pass (in puddle such an exit skipped clippy and coverage for
# 16 days without anyone noticing).
#
# DIFF_BASE names the commit a change is measured from (CI sets it); else the
# merge base with origin/master. The diff gates (coverage of added lines,
# mutants, secrets, advisories on a lock-file change) use it.
# MUTANTS_SHARD=k/n runs one shard of the mutants gate (CI runs n of them);
# MUTANTS_FULL=1 tests every mutant, not only the changed lines (nightly).
# MUTANTS_PACKAGE keeps to the mutants of one crate. MUTANTS_PART=k/n keeps to
# a part of the nightly run, and MUTANTS_SHARD then deals that part.
# MUTANTS_OUT names the folder for its results, target/mutants without it.
# A local run builds in MUTANTS_JOBS copies of the tree, 2 without it.
# The copies go to TMPDIR, or to ~/.cache/factory-core-tmp when
# that is memory.
# Each process that its tests start may hold `mutants_memory_mib` of data
# memory; one that asks for more dies alone, and its test fails.
set -euo pipefail
# bash drops errexit inside $(...) unless told to keep it; without this a
# failing command in a function called as $(fn) is ignored.
shopt -s inherit_errexit

# A git hook runs this script with GIT_DIR, GIT_INDEX_FILE and their kin set;
# in a linked worktree GIT_DIR names the caller's repository. Every git below
# finds its repository from its own directory instead, or a fixture's
# `git init` and `git commit` write to the caller's branch.
#
# The gates therefore read the working tree and the repository's index, never
# the index of the commit a hook runs for. `git commit -a` and `git commit
# <path>` build that index apart: after a `chmod +x`, `git commit -a` fails
# `reasons` on a mode the commit would have fixed, and `git add` first passes.
# A gate that followed GIT_INDEX_FILE would let the caller choose the index
# the fixtures write to, which is the bug this block ended.
git_env=$(git rev-parse --local-env-vars)
mapfile -t git_env <<<"$git_env"
unset "${git_env[@]}"

cd "$(dirname "$0")/.."
root=$PWD
self=$root/scripts/check.sh

all_gates=(selftest fmt reasons links shellcheck secrets deny clippy rustdoc test coverage mutants)
fast_gates=(selftest fmt reasons links shellcheck)
# The CI `checks` job runs every gate but mutants, which runs in shard jobs
# beside it (.github/workflows/ci.yml); `gates` requires both. The selftest
# gate holds the workflow and the gates table of docs/08 to these sets
# (scripts/ci-workflow.py).
ci_gates=(selftest fmt reasons links shellcheck secrets deny clippy rustdoc test coverage)

# Coverage floors (percent). The baseline, which may only rise, is scripts/coverage-baseline.json.
cov_floor_lines=95
cov_floor_regions=92
# A total may measure this many points below its baseline (run-to-run wobble
# of timing-dependent paths); the floors are exact.
cov_wobble=0.05
# Caps on written-reason exclusions (docs/08-quality-gates.md, "Exclusions").
cov_exclusion_cap=40
mutants_exclusion_cap=40

# The data memory (RLIMIT_DATA) of one process under the mutants gate, in MiB.
# A mutant can make a loop that adds to a string without end, and one such
# process took a CI runner down with it (#150, #151, 2026-12-25). The highest
# use of today's tests is 161 MiB, by the core's own process. A CI runner has
# 16 GiB and runs 4 tests at once, so 4 such loops leave it 12.
mutants_memory_mib=1024

cov_target=$root/target/cov

die() {
    echo "check: $*" >&2
    exit 2
}

# Prints the commit the change is measured from, or nothing when there is none.
diff_base() {
    local base=${DIFF_BASE:-}
    if [ -z "$base" ]; then
        git rev-parse -q --verify origin/master >/dev/null || return 0
        base=origin/master
    fi
    git merge-base "$base" HEAD
}

# Fails unless the tool on PATH is the version mise.toml pins: $1 is the
# binary, $2 the end of its mise.toml key. A cargo-<sub> binary answers
# --version only as `cargo <sub> --version`.
require_tool() {
    local bin=$1 want got
    want=$(sed -n "s|^\"[^\"]*/${2}\" = \"\([^\"]*\)\"|\1|p" mise.toml)
    [ -n "$want" ] || die "mise.toml pins no $2"
    command -v "$bin" >/dev/null || die "$bin is not on PATH: run \`mise install\` in the repo"
    case $bin in
    cargo-*) got=$(cargo "${bin#cargo-}" --version 2>&1) || die "$bin --version failed: $got" ;;
    gitleaks) got=$(gitleaks version 2>&1) || die "gitleaks version failed: $got" ;;
    *) got=$("$bin" --version 2>&1) || die "$bin --version failed: $got" ;;
    esac
    grep -qE "(^|[ v])${want//./\\.}([ ]|$)" <<<"$got" || die "$bin is not version $want (mise.toml): $got"
}

# Names the tree a test run measured: HEAD, and a hash of the working
# directory's files (the tracked ones, the staged ones and those git does not
# ignore). The index is built from HEAD and holds no file times, so git hashes
# every file. A copy of the repository's index made git trust its recorded
# times, and an edit in the second of the file's last write, of the same size,
# went unseen once the copy was made in the next second.
tree_key() {
    local tmp tree
    tmp=$(mktemp -d)
    # An ignored file staged with `git add -f` is in no commit, and `git add -A`
    # passes it by: only the repository's index names it.
    git ls-files -z >"$tmp/staged"
    tree=$(
        export GIT_INDEX_FILE=$tmp/index
        git read-tree HEAD && git add -A . &&
            git update-index --add --remove -z --stdin <"$tmp/staged" && git write-tree
    )
    rm -rf "$tmp"
    echo "$(git rev-parse HEAD) $tree"
}

# Fails unless the last passing instrumented test run measured this tree.
require_test_run() {
    [ -f "$cov_target/tests-passed" ] ||
        die "coverage: no passing instrumented test run in $cov_target; run \`scripts/check.sh test coverage\`"
    [ "$(cat "$cov_target/tests-passed")" = "$(tree_key)" ] ||
        die "coverage: the passing test run in $cov_target measured another tree (HEAD or a file changed since); run \`scripts/check.sh test coverage\`"
}

# Fails unless HEAD holds what the tests ran. The added lines are counted from
# the base to HEAD, so a line that is not committed would go uncounted, and the
# line numbers of a changed file would name other lines.
require_committed() {
    local files
    files=$(git diff --name-only HEAD -- && git ls-files --others --exclude-standard -- '*.rs')
    [ -z "$files" ] ||
        die "coverage: the added lines are counted up to HEAD, and these files are not as HEAD has them; commit them, then run \`scripts/check.sh test coverage\`:"$'\n'"$files"
}

gate_selftest() {
    bash "$self" --self-test
    python3 -I scripts/follow.py --self-test
    python3 -I scripts/reasons.py --self-test
    python3 -I scripts/built-first.py --self-test
    python3 -I scripts/built-first.py "$root"
    python3 -I scripts/diff-coverage.py --self-test
    python3 -I scripts/mutants-exclusions.py --self-test
    python3 -I scripts/mutants-verdict.py --self-test
    python3 -I scripts/nightly-mutants.py --self-test
    python3 -I scripts/coverage-totals.py --self-test
    python3 -I scripts/ci-workflow.py --self-test
    bash scripts/post-review-status.sh --self-test
    python3 -I scripts/ci-workflow.py --root "$root" --doc docs/08-quality-gates.md \
        --all "${all_gates[*]}" --ci "${ci_gates[*]}"
    local result
    for result in failure skipped cancelled; do
        RESULTS="{\"checks\": {\"result\": \"success\"}, \"mutants\": {\"result\": \"$result\"}}" \
            python3 -I .github/gates-verdict.py >/dev/null 2>&1 && die "gates-verdict passed a job that ended as $result"
    done
    RESULTS='{}' python3 -I .github/gates-verdict.py >/dev/null 2>&1 && die "gates-verdict passed no jobs"
    RESULTS='{"checks": {"result": "success"}}' python3 -I .github/gates-verdict.py >/dev/null
    echo "gates-verdict self-test: ok"
    end_of_gate
}

gate_fmt() {
    cargo fmt --all --check
    end_of_gate
}

gate_reasons() {
    python3 -I scripts/reasons.py "$root" --cov-cap "$cov_exclusion_cap" --mutants-cap "$mutants_exclusion_cap"
    end_of_gate
}

gate_links() {
    python3 -I tools/check-links.py "$root"
    end_of_gate
}

gate_shellcheck() {
    require_tool shellcheck shellcheck
    git ls-files -z '*.sh' | xargs -0 shellcheck --severity=style
    end_of_gate
}

gate_secrets() {
    require_tool gitleaks gitleaks
    local base fixture rc=0
    # The scan must catch a planted key first, so a broken config or tool
    # cannot pass vacuously.
    fixture=$(mktemp -d)
    git -C "$fixture" init -q
    # Built at run time so this file itself holds no token-shaped string.
    printf 'github_token = "ghp_%s"\n' "8mAw2xYQkZr4Pv1LcT9sNbE5hJdU3fGi7oWq" >"$fixture/creds.toml"
    git -C "$fixture" add . && git -C "$fixture" -c user.name=t -c user.email=t@t commit -qm fixture
    gitleaks git --no-banner --redact "$fixture" >/dev/null 2>&1 || rc=$?
    rm -rf "$fixture"
    [ "$rc" -eq 1 ] || die "secrets: gitleaks did not flag the planted key (exit $rc)"
    base=$(diff_base)
    if [ -n "$base" ]; then
        gitleaks git --no-banner --redact --log-opts="$base..HEAD" .
    else
        gitleaks git --no-banner --redact .
    fi
    end_of_gate
}

gate_deny() {
    require_tool cargo-deny cargo-deny
    cargo deny --locked check bans licenses sources
    # Advisories block only the change that touches the lock file, where the
    # change brought the dependency in. A new advisory against a dependency
    # already on master is the nightly run's to report (an issue), so it does
    # not fail every open pull request at once (puddle ci.yml, research a7).
    local base
    base=$(diff_base)
    if [ -z "$base" ] || ! git diff --quiet "$base" HEAD -- Cargo.lock; then
        cargo deny --locked check advisories
    else
        echo "deny: Cargo.lock is unchanged since $base; advisories run nightly"
    fi
    end_of_gate
}

gate_advisories() {
    require_tool cargo-deny cargo-deny
    cargo deny --locked check advisories
    end_of_gate
}

gate_clippy() {
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
    end_of_gate
}

gate_rustdoc() {
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked
    cargo test --doc --workspace --locked
    end_of_gate
}

# The tests, instrumented for coverage. LLVM's continuous mode (`%c` and
# counter relocation) writes each counter as it changes, so a core or daemon
# process that a test kills, or that aborts at a kill point, still records
# what it ran.
gate_test() {
    require_tool cargo-nextest cargo-nextest
    require_tool cargo-llvm-cov cargo-llvm-cov
    local tree
    tree=$(tree_key)
    export CARGO_TARGET_DIR=$cov_target
    eval "$(cargo llvm-cov show-env --sh 2>/dev/null)"
    export LLVM_PROFILE_FILE="$cov_target/fc-%p-%16m%c.profraw"
    export RUSTFLAGS="${RUSTFLAGS:-} -Cllvm-args=-runtime-counter-relocation"
    rm -f "$cov_target/tests-passed"
    cargo llvm-cov clean --workspace
    cargo nextest run --workspace --locked --profile ci
    # A test that leaves a process of ours running (a runtime that outlived
    # its daemon) leaks it on every run: fail, and name the process.
    local leaked
    leaked=$(pgrep -af "^$cov_target/" || true)
    if [ -n "$leaked" ]; then
        echo "test: processes the tests left running:" >&2
        echo "$leaked" >&2
        return 1
    fi
    echo "$tree" >"$cov_target/tests-passed"
    end_of_gate
}

gate_coverage() {
    require_tool cargo-llvm-cov cargo-llvm-cov
    export CARGO_TARGET_DIR=$cov_target
    require_committed
    require_test_run
    eval "$(cargo llvm-cov show-env --sh 2>/dev/null)"
    cargo llvm-cov report --lcov --output-path "$cov_target/lcov.info"
    cargo llvm-cov report --json --summary-only --output-path "$cov_target/summary.json"
    local rc=0 base
    python3 -I scripts/coverage-totals.py "$cov_target/summary.json" scripts/coverage-baseline.json \
        --floor-lines "$cov_floor_lines" --floor-regions "$cov_floor_regions" --wobble "$cov_wobble" \
        --base "$(diff_base)" || rc=1
    base=$(diff_base)
    if [ -n "$base" ]; then
        python3 -I scripts/diff-coverage.py --base "$base" --lcov "$cov_target/lcov.info" \
            --exclusions scripts/coverage-exclusions.tsv || rc=1
    else
        echo "coverage: no base commit; every line is measured by the totals only"
    fi
    [ "$rc" -eq 0 ] || return 1
    end_of_gate
}

# Writes the change's Rust diff to $1 and prints the cargo-mutants arguments
# that restrict a run to it; prints `none` when no Rust line changed. Fails
# when git cannot produce the diff: an unknown scope is not an empty one.
mutants_scope() {
    local base
    if [ "${MUTANTS_FULL:-}" = 1 ]; then
        echo "mutants: MUTANTS_FULL=1; every mutant is in scope" >&2
        return 0
    fi
    base=$(diff_base)
    if [ -z "$base" ]; then
        echo "mutants: no base commit; every mutant is in scope" >&2
        return 0
    fi
    if ! git diff "$base" HEAD -- '*.rs' >"$1.new"; then
        echo "mutants: git diff $base HEAD failed; the scope is unknown" >&2
        return 1
    fi
    mv "$1.new" "$1"
    if [ -s "$1" ]; then
        echo "--in-diff $1"
    else
        echo none
    fi
}

# Moves TMPDIR to a disk when it is memory. cargo-mutants copies the tree there
# and builds in the copies, which filled 15 GB (#33).
tmpdir_on_disk() {
    [ "$(stat -f -c %T "${TMPDIR:-/tmp}")" = tmpfs ] || return 0
    export TMPDIR=${XDG_CACHE_HOME:-$HOME/.cache}/factory-core-tmp
    mkdir -p "$TMPDIR"
}

# Fails when the disk of TMPDIR has too little room for $1 copies. A copy with its
# build took 8 GB without debug information and 33 GB with it (2026-12-26). The
# numbers here leave some room for the rest of the machine.
room_for_copies() {
    local each=10 need free where=${TMPDIR:-/tmp}
    [ "$CARGO_PROFILE_DEV_DEBUG" = 0 ] || each=40
    need=$(($1 * each))
    free=$(($(df --output=avail -k "$where" | tail -n 1) / 1024 / 1024))
    [ "$free" -ge "$need" ] ||
        die "mutants: $1 copies of the tree need $need GB in $where, and $free GB are free. Make room, lower MUTANTS_JOBS, or set TMPDIR to a folder on another disk"
}

# Has cargo, nextest and cargo-mutants start each test under the memory limit,
# through cargo's target runner. The compiler and the linker are no tests and
# need more (rustc took 1.5 GiB). RLIMIT_DATA counts the memory a process can
# write; `ulimit -v` would also count what it only reserves, 1.3 GiB in tests
# that use under 0.2.
limit_test_memory() {
    local host
    host=$(rustc -vV | sed -n 's/^host: //p')
    [ -n "$host" ] || die "rustc -vV names no host"
    host=${host//-/_}
    command -v prlimit >/dev/null || die "prlimit is not on PATH: install util-linux"
    export "CARGO_TARGET_${host^^}_RUNNER=prlimit --data=$((mutants_memory_mib * 1024 * 1024)):"
}

# Names the logs in the folder $1 of a test process that the memory limit
# ended. $2 is the exit code of cargo mutants, which is 4 when the unmutated
# tree failed.
report_memory() {
    local logs limit="the memory limit of $mutants_memory_mib MiB for each test process (mutants_memory_mib in scripts/check.sh)"
    logs=$(cd "$1" && grep -rlE --include='*.log' 'memory allocation of [0-9]+ bytes failed' . | sort) || [ -z "$logs" ]
    if [ -n "$logs" ]; then
        echo "mutants: a test process died at $limit. The logs in $1:"
        echo "$logs"
    fi
    if [ "$2" -eq 4 ]; then
        echo "mutants: the unmutated tree failed. If a test failed and not the build: tests run under $limit"
    fi
}

gate_mutants() {
    require_tool cargo-mutants cargo-mutants
    require_tool cargo-nextest cargo-nextest
    local out scope
    out=${MUTANTS_OUT:-$root/target/mutants}
    mkdir -p "$out"
    scope=$(mutants_scope "$out/change.diff")
    if [ "$scope" = none ]; then
        echo "mutants: no Rust line changed since the base"
    else
        python3 -I scripts/mutants-exclusions.py --check-stale
        # Round-robin spreads the mutants of a file, which can all be slow, over
        # every shard.
        local -a args=(--output "$out")
        local -a common=(--no-shuffle)
        if [ -n "${MUTANTS_PACKAGE:-}" ]; then
            common+=(--package "$MUTANTS_PACKAGE")
        else
            common+=(--workspace)
        fi
        local listed
        listed=$(CARGO_TERM_COLOR=never cargo mutants --list "${common[@]}")
        # cargo-mutants only warns of a crate that it does not find.
        [ -n "$listed" ] || die "no mutant is in ${MUTANTS_PACKAGE:-the workspace}: is that the name of a crate?"
        if [ -n "${MUTANTS_PART:-}" ]; then
            # No option selects a list of mutants. `--iterate` leaves out those
            # that an earlier run caught, so the others are written as caught.
            # It reads caught, unviable and previously_caught (27.1.0), and
            # what another run left there would leave out mutants of this shard.
            mkdir -p "$out/mutants.out"
            local result
            for result in missed timeout unviable previously_caught; do : >"$out/mutants.out/$result.txt"; done
            python3 -I scripts/nightly-mutants.py --others "$MUTANTS_PART" "${MUTANTS_SHARD:-0/1}" \
                <<<"$listed" >"$out/mutants.out/caught.txt"
            args+=(--iterate)
        else
            args+=(--shard "${MUTANTS_SHARD:-0/1}" --sharding round-robin)
        fi
        # CI checks out a throwaway tree, so it mutates in place and reuses the
        # cached build; a local run builds copies, MUTANTS_JOBS at a time.
        if [ "${MUTANTS_IN_PLACE:-}" = 1 ]; then
            common+=(--in-place)
        else
            local jobs=${MUTANTS_JOBS:-2}
            args+=(--jobs "$jobs")
            # No verdict reads the debug information, and it takes most of the
            # room. The CI jobs set this too.
            export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0}
        fi
        # Without a mutant in scope cargo-mutants writes nothing, and the verdict
        # below must not read the run before this one.
        rm -f "$out/mutants.out/outcomes.json"
        tmpdir_on_disk
        [ "${MUTANTS_IN_PLACE:-}" = 1 ] || room_for_copies "$jobs"
        limit_test_memory
        local rc=0
        # shellcheck disable=SC2086 # scope is two words on purpose
        cargo mutants "${common[@]}" "${args[@]}" $scope || rc=$?
        [ ! -f "$out/mutants.out/outcomes.json" ] || report_memory "$out/mutants.out" "$rc"
        [ "$rc" -eq 0 ] || return "$rc"
        # A test that ran out of time on a busy machine counts as a catch above.
        # shellcheck disable=SC2086 # scope is two words on purpose
        python3 -I scripts/mutants-verdict.py "$out/mutants.out" -- "${common[@]}" $scope
    fi
    end_of_gate
}

# Prints the shards of the change for CI's mutants matrix (scripts/nightly-mutants.py).
mutants_plan() {
    local scope listed=""
    mkdir -p "$root/target/mutants"
    scope=$(mutants_scope "$root/target/mutants/change.diff")
    if [ "$scope" != none ]; then
        # shellcheck disable=SC2086 # scope is two words on purpose
        listed=$(CARGO_TERM_COLOR=never cargo mutants --list --workspace $scope)
    fi
    echo "mutants: $(grep -c . <<<"$listed" || true) in scope" >&2
    python3 -I scripts/nightly-mutants.py --change <<<"$listed"
}

# Prints the shards of a part of the nightly mutants run (scripts/nightly-mutants.py).
nightly_plan() {
    CARGO_TERM_COLOR=never cargo mutants --list --workspace | python3 -I scripts/nightly-mutants.py "$@"
}

# Fixture gates of the self-test; they exist only while it runs.
gate_fixture_pass() {
    end_of_gate
}
gate_fixture_fail() {
    echo "fixture-fail: the reason it failed" >&2
    false
    end_of_gate
}
gate_fixture_errexit() {
    false
    true
    end_of_gate
}
gate_fixture_exit0() {
    exit 0
    # shellcheck disable=SC2317 # unreachable on purpose: the gate must not pass
    end_of_gate
}
gate_fixture_return0() {
    return 0
    # shellcheck disable=SC2317 # unreachable on purpose: the gate must not pass
    end_of_gate
}
gate_fixture_subst() {
    local out
    out=$(
        false
        echo reached
    )
    echo "$out"
    end_of_gate
}
gate_fixture_pipefail() {
    false | cat
    end_of_gate
}
# Leaves a process running that holds the gate's output open, as a daemon that
# outlives its test does. The self-test kills it; it ends by itself otherwise.
gate_fixture_leak() {
    sleep 20 &
    echo "fixture-leak: left process $! running"
    end_of_gate
}
# Writes until it is killed, as a gate that waits for cargo does: `bash -c` is
# the gate's child, as cargo is, and it holds what the gate holds.
gate_fixture_slow() {
    bash -c 'echo "fixture-slow: process $$ runs"; while sleep 0.1; do echo "fixture-slow: still runs"; done'
    end_of_gate
}
# Ignores SIGTERM, as every process it starts then does.
gate_fixture_stubborn() {
    trap '' TERM
    bash -c 'echo "fixture-stubborn: process $$ runs"; while sleep 0.1; do echo "fixture-stubborn: still runs"; done'
    end_of_gate
}
# Sends itself the signal of Ctrl-C. bash starts a `&` command with that
# signal ignored, and a gate started that way lives on and passes.
gate_fixture_interrupt() {
    kill -INT $$
    end_of_gate
}
# The coverage gate reads a test run only of the tree it stands on: a commit,
# an edit, a new file or an edit of a staged ignored file since the run makes
# the run stale.
gate_fixture_tree_key() {
    local fixture out
    fixture=$(mktemp -d)
    out=$(
        cd "$fixture"
        cov_target=$fixture/cov
        mkdir cov
        stale() { ! (require_test_run) 2>/dev/null; }
        git init -q
        printf 'cov\nc\n' >.gitignore
        echo 1 >a
        touch -d @1 a
        git add . && git -c user.name=t -c user.email=t@t commit -qm one
        stale || echo "no test run passed"
        tree_key >cov/tests-passed
        (require_test_run) || echo "an unchanged tree is stale"
        echo 2 >a
        touch -d @1 a
        stale || echo "an edit that kept the file's size and time passed"
        tree_key >cov/tests-passed
        echo 3 >b
        stale || echo "a new file passed"
        tree_key >cov/tests-passed
        git add . && git -c user.name=t -c user.email=t@t commit -qm two
        stale || echo "a new commit passed"
        echo 1 >c
        git add -f c
        tree_key >cov/tests-passed
        (require_test_run) || echo "an unchanged tree with a staged ignored file is stale"
        echo 2 >c
        stale || echo "an edit of an ignored file that \`git add -f\` staged passed"
    ) || die "the tree key fixture failed: $out"
    rm -rf "$fixture"
    [ -z "$out" ] || die "the test run's tree key: $out"
    end_of_gate
}

# The coverage gate counts the added lines of commits: an edit, staged or not,
# a deleted file and a new source file are refused by name, and a new file of
# another kind is not.
gate_fixture_committed() {
    local fixture out
    fixture=$(mktemp -d)
    out=$(
        cd "$fixture"
        # Prints what require_committed names, one file after the other.
        refused() {
            local said
            said=$( (require_committed) 2>&1) && return 0
            tail -n +2 <<<"$said" | tr '\n' ' '
        }
        expect() {
            local got
            got=$(refused)
            [ "$got" = "$2" ] || echo "$1: refused '$got', not '$2'"
        }
        git init -q
        echo ignored.rs >.gitignore
        echo 1 >a.rs
        echo 1 >b.toml
        git add . && git -c user.name=t -c user.email=t@t commit -qm one
        touch ignored.rs notes.md
        expect "a committed tree" ""
        echo 2 >b.toml
        expect "an edit" "b.toml "
        git add b.toml
        expect "a staged edit" "b.toml "
        echo 1 >c.rs
        expect "an edit and a new source file" "b.toml c.rs "
        git checkout -q HEAD -- b.toml
        expect "a new source file" "c.rs "
        rm a.rs c.rs
        expect "a deleted file" "a.rs "
    ) || die "the committed tree fixture failed: $out"
    rm -rf "$fixture"
    [ -z "$out" ] || die "the tree that coverage counts: $out"
    end_of_gate
}

# The mutants gate changes TMPDIR only where the copies would go to memory, so
# not on a CI runner, whose /tmp is a disk. No test can choose what the /tmp of
# its machine is, so this one has a `stat` of its own.
gate_fixture_tmpdir() {
    local out cache
    cache=$(mktemp -d)
    stat() {
        case "${*: -1}" in /memory | "$tmp_is_memory") echo tmpfs ;; *) echo ext2/ext3 ;; esac
    }
    expect() {
        local got
        got=$(
            export XDG_CACHE_HOME=$cache
            if [ "$2" = unset ]; then unset TMPDIR; else export TMPDIR=$2; fi
            tmpdir_on_disk
            echo "${TMPDIR-unset}"
        )
        [ "$got" = "$3" ] || echo "$1: TMPDIR is '$got', not '$3'"
    }
    out=$(
        tmp_is_memory=
        expect "a folder on disk" /disk /disk
        expect "a folder in memory" /memory "$cache/factory-core-tmp"
        expect "no TMPDIR, and /tmp on disk" unset unset
        tmp_is_memory=/tmp
        expect "no TMPDIR, and /tmp in memory" unset "$cache/factory-core-tmp"
    )
    rm -rf "$cache"
    [ -z "$out" ] || die "$out"
    end_of_gate
}

# A test that asks for more memory than the mutants gate allows dies and is
# named, and one that asks for half of it passes. The memory is asked for and
# never written, so a limit that does not hold costs the machine nothing.
gate_fixture_memory() {
    local fixture out rc=0
    fixture=$(mktemp -d)
    mkdir -p "$fixture/tests" "$fixture/out"
    printf '[package]\nname = "memory"\nedition = "2024"\n[lib]\npath = "lib.rs"\n[workspace]\n' >"$fixture/Cargo.toml"
    : >"$fixture/lib.rs"
    cat >"$fixture/tests/memory.rs" <<RUST
const LIMIT: usize = $mutants_memory_mib << 20;
#[test]
fn half() { std::hint::black_box(Vec::<u8>::with_capacity(LIMIT / 2)); }
#[test]
fn whole() { std::hint::black_box(Vec::<u8>::with_capacity(LIMIT)); }
RUST
    limit_test_memory
    export CARGO_TARGET_DIR=$fixture/target
    cargo test -q --offline --manifest-path "$fixture/Cargo.toml" half >"$fixture/half" 2>&1 ||
        die "a test that asks for half the memory limit failed: $(cat "$fixture/half")"
    cargo test -q --offline --manifest-path "$fixture/Cargo.toml" whole >"$fixture/out/whole.log" 2>&1 || rc=$?
    [ "$rc" -ne 0 ] || die "a test that asks for more than the memory limit passed: $(cat "$fixture/out/whole.log")"
    out=$(report_memory "$fixture/out" 4)
    { grep -q "died at the memory limit of $mutants_memory_mib MiB" <<<"$out" && grep -qx './whole.log' <<<"$out" &&
        grep -q "the unmutated tree failed. If a test failed and not the build: tests run under the memory limit of $mutants_memory_mib MiB" <<<"$out"; } ||
        die "the report does not name the memory limit: $out; the test: $(cat "$fixture/out/whole.log")"
    rm "$fixture/out/whole.log"
    out=$(report_memory "$fixture/out" 0)
    [ -z "$out" ] || die "the report names a memory limit that no test met: $out"
    rm -rf "$fixture"
    end_of_gate
}

# A run of some packages builds the workspace before a test's time starts. Of the
# mutants gate, only the first in a target folder and one with MUTANTS_ALONE do. The
# package `other` stands for the ones that cargo-mutants does not build: its build
# script says that it was built.
gate_fixture_workspace_build() {
    local fixture
    fixture=$(mktemp -d)
    mkdir -p "$fixture/core/tests" "$fixture/other"
    printf '[workspace]\nmembers = ["core", "other"]\nresolver = "3"\n' >"$fixture/Cargo.toml"
    printf '[package]\nname = "fc-core"\nedition = "2024"\n[lib]\npath = "lib.rs"\n' >"$fixture/core/Cargo.toml"
    printf '[package]\nname = "other"\nedition = "2024"\n[lib]\npath = "lib.rs"\n' >"$fixture/other/Cargo.toml"
    : >"$fixture/core/lib.rs"
    : >"$fixture/other/lib.rs"
    printf 'fn main() { std::fs::write("../built", "").unwrap(); }\n' >"$fixture/other/build.rs"
    # Every test binary that the build filter names. nextest refuses a filter that
    # names a package or a binary which is not there, and those of the overrides do.
    local binary binaries
    binaries=$(python3 -I scripts/built-first.py --names "$root")
    [ -n "$binaries" ] || die "no test binary has the workspace built before it"
    for binary in $binaries; do
        printf '#[test]\nfn built() { assert!(std::path::Path::new("../built").exists()); }\n' \
            >"$fixture/core/tests/$binary.rs"
    done
    awk '/^\[/ { overrides = /^\[\[profile\..*\.overrides\]\]/ } !overrides' "$root/.config/nextest.toml" \
        >"$fixture/nextest.toml"
    unset CARGO_TARGET_DIR MUTANTS_ALONE
    # From this folder: on CI only a folder with the mise.toml of the project has a nextest.
    run() {
        cargo nextest run --offline --manifest-path "$fixture/Cargo.toml" \
            --config-file "$fixture/nextest.toml" --profile "$1" -p fc-core >"$fixture/log" 2>&1
    }
    run mutants || die "the first run did not build the workspace before its tests: $(cat "$fixture/log")"
    rm "$fixture/built"
    touch "$fixture/other/build.rs"
    ! run mutants || die "a later run built the workspace, which each mutant would pay for: $(cat "$fixture/log")"
    MUTANTS_ALONE=1 run mutants || die "a run with MUTANTS_ALONE did not build the workspace first: $(cat "$fixture/log")"
    rm "$fixture/built"
    touch "$fixture/other/build.rs"
    run ci || die "a run of the ci profile did not build the workspace before its tests: $(cat "$fixture/log")"
    rm -rf "$fixture"
    end_of_gate
}

# A gate passes only when it reaches its last statement, which is this call:
# an early `return 0` or `exit 0` leaves no marker, and the run fails the gate.
end_of_gate() {
    : >"$gate_marker"
}

run_one() {
    gate_marker=$2
    "gate_${1//-/_}"
}

# Prints each gate function of the script $1 whose body does not end with its
# one call of end_of_gate.
gates_without_end() {
    awk '
        /^gate_[a-z0-9_]+\(\) \{$/ { name = $1; calls = 0; last = ""; next }
        name != "" && /^}$/ { if (calls != 1 || last != "    end_of_gate") print name; name = ""; next }
        name != "" { if ($0 ~ /^ *end_of_gate$/) calls++; last = $0 }
    ' "$1"
}

expand() {
    local name
    for name in "$@"; do
        case $name in
        all) printf '%s\n' "${all_gates[@]}" ;;
        fast) printf '%s\n' "${fast_gates[@]}" ;;
        ci) printf '%s\n' "${ci_gates[@]}" ;;
        fixture-*)
            [ "${CHECK_SELF_TEST:-}" = 1 ] || die "unknown gate: $name"
            echo "$name"
            ;;
        *)
            declare -F "gate_${name//-/_}" >/dev/null || die "unknown gate or set: $name (see --list)"
            echo "$name"
            ;;
        esac
    done
}

# Ends the process group $1 of the gate $2. A process that ignores SIGTERM gets
# SIGKILL after 3 s, and in the mutants gate after 120 s: cargo-mutants deletes
# its copies of the tree when it ends, and a kill leaves gigabytes behind.
end_group() {
    local end=$((SECONDS + 3))
    [ "$2" != mutants ] || end=$((SECONDS + 120))
    kill -- "-$1" 2>/dev/null || return 0
    while [ "$SECONDS" -lt "$end" ]; do
        kill -0 -- "-$1" 2>/dev/null || return 0
        sleep 0.1
    done
    kill -KILL -- "-$1" 2>/dev/null || true
}

run_gates() {
    local gates=() gate status verdict start secs marker list pid
    local -a failed=()
    list=$(expand "$@") || exit 2
    mapfile -t gates <<<"$list"
    tmp=$(mktemp -d)
    local -a summary=()
    # A run can end before its gate: its output is a pipe that closed
    # (`check.sh clippy | head`), or a signal ends it. The gate would run on and
    # hold the cargo lock, so the run takes the gate's process group with it.
    # `tmp`, `running` and `running_gate` are not local: the trap reads them after
    # this function.
    running=
    trap '[ -z "$running" ] || end_group "$running" "$running_gate"; rm -rf "$tmp"' EXIT
    for gate in "${gates[@]}"; do
        echo "==> $gate"
        marker=$tmp/$gate.done
        start=$SECONDS
        status=0
        # The gate writes to a file, and follow.py copies the file to the output
        # until the gate ends. A pipe to `tee` stayed open while a process that
        # the gate left running held it, and the run waited for that process.
        # `setsid` gives the gate a process group of its own, which is what
        # the trap above kills. bash starts a `&` command with SIGINT and
        # SIGQUIT ignored, and every process of the gate would start that way:
        # a test that interrupts its daemon would wait for ever. `env` gives
        # them back.
        : >"$tmp/$gate.log"
        setsid env --default-signal=INT,QUIT bash "$self" --one "$gate" "$marker" >>"$tmp/$gate.log" 2>&1 &
        pid=$!
        running_gate=$gate
        running=$pid
        # It fails when the run's own reader has gone: the wait below would last
        # as long as the gate, which nobody reads any more.
        python3 -I "$root/scripts/follow.py" "$pid" "$tmp/$gate.log" || exit
        wait "$pid" || status=$?
        running=
        secs=$((SECONDS - start))
        if [ "$status" -eq 0 ] && [ -f "$marker" ]; then
            verdict=pass
        elif [ "$status" -eq 0 ]; then
            verdict="FAIL (exited 0 before the gate's end)"
            failed+=("$gate")
        else
            verdict="FAIL (exit $status)"
            failed+=("$gate")
        fi
        echo "<== $gate: $verdict (${secs}s)"
        summary+=("$(printf '%-12s %-40s %5ss' "$gate" "$verdict" "$secs")")
    done
    echo
    echo "check summary:"
    printf '  %s\n' "${summary[@]}"
    if [ "${#failed[@]}" -ne 0 ]; then
        echo "check: FAILED"
        # The reason again, last: a failed gate's output can be far above the
        # summary, and a reader may keep only the end of the run.
        for gate in "${failed[@]}"; do
            echo "$gate ended with:"
            tail -n 3 "$tmp/$gate.log" | sed 's/^/  /'
        done
        return 1
    fi
    echo "check: all ${#gates[@]} gates passed"
}

# Puts a `df` in the folder $1 that finds $2 GB free. The self-tests of the mutants
# gate make no copies, and a full disk must not end them.
disk_with() {
    printf '#!/bin/sh\necho Avail\necho %s\n' $(($2 * 1024 * 1024)) >"$1/df"
    chmod +x "$1/df"
}

self_test() {
    local out rc fixture shim decoy left leaked
    fail() {
        echo "check self-test: $*" >&2
        # The message can end with a run's whole output; the case is named last.
        echo "check self-test: FAILED: ${1%%:*}" >&2
        exit 1
    }
    # CI runs the `ci` set in one job and mutants in shard jobs beside it. A
    # gate in `all` and in neither would run nowhere on a pull request.
    [ "${ci_gates[*]} mutants" = "${all_gates[*]}" ] ||
        fail "the ci set plus mutants is not the all set: ci is '${ci_gates[*]}', all is '${all_gates[*]}'"
    export CHECK_SELF_TEST=1
    out=$(bash "$self" fixture-pass 2>&1) || fail "a passing gate failed the run: $out"
    # `grep -q <<<`, never `echo | grep -q`: grep leaves at its first match,
    # echo writes a line at a time, and under pipefail a line it could not
    # write failed the case (7 of 3000 times on a busy machine).
    grep -q '^  fixture-pass  *pass' <<<"$out" || fail "the summary lacks the passing gate: $out"
    for bad in fail errexit exit0 return0 subst pipefail; do
        rc=0
        out=$(bash "$self" fixture-$bad fixture-pass 2>&1) || rc=$?
        [ "$rc" -eq 1 ] || fail "fixture-$bad: the run exited $rc, not 1: $out"
        grep -q "^  fixture-$bad  *FAIL" <<<"$out" || fail "fixture-$bad: the summary lacks its FAIL: $out"
        grep -q '^  fixture-pass  *pass' <<<"$out" || fail "fixture-$bad: the gate after it did not run: $out"
    done
    # A reader that keeps only the end of a run still learns why a gate failed.
    out=$(bash "$self" fixture-fail fixture-pass 2>&1 | tail -n 3) || true
    [ "$out" = $'check: FAILED\nfixture-fail ended with:\n  fixture-fail: the reason it failed' ] ||
        fail "a failed run does not end with the failed gate's last lines: $out"
    # A gate's output is whole, and in its place, before its verdict.
    out=$(bash "$self" fixture-fail 2>&1) || true
    out=$(head -n 3 <<<"$out")
    [[ $out == $'==> fixture-fail\nfixture-fail: the reason it failed\n<== fixture-fail: FAIL (exit 1) ('* ]] ||
        fail "a gate's output does not stand between its two marks: $out"
    # A process that a gate left running holds the gate's output open. The run
    # ends with the gate, not with that process.
    rc=0
    out=$(timeout 10 bash "$self" fixture-leak 2>&1) || rc=$?
    leaked=$(sed -n 's/^fixture-leak: left process \([0-9]*\) running$/\1/p' <<<"$out")
    # The run ends the group of a gate that still runs, and this one has ended:
    # another process group can have its number by then.
    left=ended
    [ -z "$leaked" ] || ! kill "$leaked" 2>/dev/null || left=running
    { [ "$rc" -eq 0 ] && [ "$left" = running ] && grep -q '^  fixture-leak  *pass' <<<"$out"; } ||
        fail "fixture-leak: the run waited for the process that the gate left, or ended it (exit $rc, the process: $left): $out"
    # A run whose output closes ends, and takes the gate and its child along,
    # also when they ignore SIGTERM.
    for bad in slow stubborn; do
        out=$(timeout 10 bash "$self" fixture-$bad 2>&1 | head -n 2
            echo "exit ${PIPESTATUS[0]}") || true
        grep -qx 'exit 141' <<<"$out" || fail "fixture-$bad: the run did not end with its reader: $out"
        leaked=$(sed -n "2s/^fixture-$bad: process \([0-9]*\) runs\$/\1/p" <<<"$out")
        [ -n "$leaked" ] || fail "fixture-$bad: the run did not print the gate's process: $out"
        for _ in {1..50}; do
            kill -0 "$leaked" 2>/dev/null || break
            sleep 0.1
        done
        ! kill -KILL "$leaked" 2>/dev/null || fail "fixture-$bad: the run ended and left the gate's process $leaked running"
    done
    # cargo-mutants takes longer than another gate to end: it deletes its copies
    # of the tree first. This one needs 5 s.
    shim=$(mktemp -d)
    cat >"$shim/cargo" <<SHIM
#!/usr/bin/env bash
case " \$* " in
" mutants "*" --output "*)
    trap 'sleep 5; touch "$shim/deleted"; exit 1' TERM
    echo "the copies are made"
    for _ in {1..600}; do echo "a mutant is tested"; sleep 0.1; done
    exit 1
    ;;
esac
exec $(command -v cargo) "\$@"
SHIM
    chmod +x "$shim/cargo"
    disk_with "$shim" 999
    out=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_OUT=$shim/out PATH=$shim:$PATH \
        bash "$self" mutants 2>&1 | sed '/the copies are made/q') || true
    left=there
    [ ! -f "$shim/deleted" ] || left=deleted
    rm -rf "$shim"
    grep -q 'the copies are made' <<<"$out" || fail "the ended mutants gate did not start: $out"
    [ "$left" = deleted ] || fail "the run ended cargo-mutants before it had deleted its copies"
    # A gate starts with the signals of a foreground command, not those of `&`.
    out=$(bash "$self" fixture-interrupt 2>&1) || true
    grep -q '^  fixture-interrupt  *FAIL (exit 130)' <<<"$out" ||
        fail "fixture-interrupt: the gate did not die of the SIGINT it sent itself: $out"
    for bad in exit0 return0; do
        out=$(bash "$self" fixture-$bad 2>&1) || true
        grep -q "^  fixture-$bad  *FAIL (exited 0 before the gate's end)" <<<"$out" ||
            fail "fixture-$bad: the summary does not name the early end: $out"
    done
    # The marker is each gate's last statement: a gate that calls end_of_gate
    # early, twice or never is refused before it can run.
    out=$(gates_without_end "$self")
    [ -z "$out" ] || fail "gates that do not end with their one end_of_gate: $out"
    fixture=$(mktemp)
    printf '%s\n' 'gate_early() {' '    end_of_gate' '    cargo test' '}' 'gate_never() {' '    cargo test' '}' \
        'gate_twice() {' '    end_of_gate' '    end_of_gate' '}' 'gate_good() {' '    cargo test' '    end_of_gate' '}' >"$fixture"
    out=$(gates_without_end "$fixture" | tr '\n' ' ')
    rm -f "$fixture"
    [ "$out" = "gate_early() gate_never() gate_twice() " ] || fail "gates_without_end found '$out' in its fixture"
    # A git that cannot diff leaves the mutants scope unknown: the plan and the
    # gate fail, and neither reads the failure as "no Rust line changed".
    shim=$(mktemp -d)
    cat >"$shim/git" <<SHIM
#!/usr/bin/env bash
if [ "\${1:-}" = diff ]; then
    echo "fatal: bad object" >&2
    exit 128
fi
exec $(command -v git) "\$@"
SHIM
    chmod +x "$shim/git"
    rc=0
    out=$(MUTANTS_FULL='' DIFF_BASE=HEAD PATH=$shim:$PATH bash "$self" --mutants-plan 2>&1) || rc=$?
    { [ "$rc" -ne 0 ] && grep -q 'the scope is unknown' <<<"$out"; } ||
        { rm -rf "$shim"; fail "--mutants-plan passed a git diff that failed (exit $rc): $out"; }
    rc=0
    out=$(CHECK_SELF_TEST=0 MUTANTS_FULL='' DIFF_BASE=HEAD PATH=$shim:$PATH bash "$self" mutants 2>&1) || rc=$?
    rm -rf "$shim"
    { [ "$rc" -eq 1 ] && grep -q 'the scope is unknown' <<<"$out" && grep -q '^  mutants  *FAIL' <<<"$out"; } ||
        fail "the mutants gate passed a git diff that failed (exit $rc): $out"
    # The mutants gate hands its run to the verdict. This cargo tests no mutant,
    # though many are in scope, and only the verdict can tell. It refuses a run
    # without the memory limit, which the verdict would not reach. It prints
    # where the copies of the tree go: to a disk, though TMPDIR is memory. The
    # disk has just enough room for the two copies of a run that sets nothing.
    shim=$(mktemp -d)
    cat >"$shim/cargo" <<SHIM
#!/usr/bin/env bash
case " \$* " in
" mutants "*" --output "*) env | grep -q '^CARGO_TARGET_.*_RUNNER=prlimit --data=' || exit 9; echo "copies go to \$TMPDIR"; echo "asked:\$*"; echo "debug:\$CARGO_PROFILE_DEV_DEBUG"; echo "left out:\$(cat "$shim"/out/mutants.out/{caught,unviable,previously_caught}.txt | wc -l)"; exit 0 ;;
esac
exec $(command -v cargo) "\$@"
SHIM
    chmod +x "$shim/cargo"
    disk_with "$shim" 20
    rc=0
    n=$(cargo mutants --list --package fc-proto | wc -l)
    # What an earlier run left in the folder must not leave out a mutant.
    mkdir -p "$shim/out/mutants.out"
    cargo mutants --list --package fc-proto | tee "$shim"/out/mutants.out/{caught,unviable,previously_caught}.txt >/dev/null
    out=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_PACKAGE=fc-proto MUTANTS_PART=1/1 MUTANTS_SHARD="0/$n" \
        MUTANTS_IN_PLACE='' MUTANTS_JOBS='' CARGO_PROFILE_DEV_DEBUG='' MUTANTS_OUT=$shim/out PATH=$shim:$PATH \
        TMPDIR=/dev/shm XDG_CACHE_HOME=$shim/cache bash "$self" mutants 2>&1) || rc=$?
    { [ -d "$shim/cache/factory-core-tmp" ] && grep -qxF "copies go to $shim/cache/factory-core-tmp" <<<"$out"; } ||
        { rm -rf "$shim"; fail "the mutants gate copies the tree into memory: $out"; }
    # A disk that lacks room is refused before a copy is made: 19 GB for the same
    # run, and 39 GB for one copy with debug information.
    local full=""
    disk_with "$shim" 19
    full+=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_PACKAGE=fc-proto MUTANTS_IN_PLACE='' MUTANTS_JOBS='' \
        CARGO_PROFILE_DEV_DEBUG='' MUTANTS_OUT=$shim/out PATH=$shim:$PATH TMPDIR=$shim bash "$self" mutants 2>&1) || true
    disk_with "$shim" 39
    full+=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_PACKAGE=fc-proto MUTANTS_IN_PLACE='' MUTANTS_JOBS=1 \
        CARGO_PROFILE_DEV_DEBUG=2 MUTANTS_OUT=$shim/out PATH=$shim:$PATH TMPDIR=$shim bash "$self" mutants 2>&1) || true
    rm -rf "$shim"
    { grep -q '2 copies of the tree need 20 GB in .*, and 19 GB are free' <<<"$full" &&
        grep -q '1 copies of the tree need 40 GB in .*, and 39 GB are free' <<<"$full" && ! grep -q '^asked:' <<<"$full"; } ||
        fail "the mutants gate does not refuse a disk without room for its copies: $full"
    { grep -q '^asked:.* --jobs 2' <<<"$out" && grep -qx 'debug:0' <<<"$out"; } ||
        fail "a local mutants gate does not build in two copies without debug information: $out"
    { [ "$rc" -eq 1 ] && grep -q 'mutants-verdict: cargo-mutants tested nothing' <<<"$out"; } ||
        fail "the mutants gate passed a run that its verdict refuses (exit $rc): $out"
    { grep -q '^asked:.* --package fc-proto ' <<<"$out" && ! grep -q '^asked:.* --workspace' <<<"$out"; } ||
        fail "the mutants gate does not keep to the crate that MUTANTS_PACKAGE names: $out"
    { grep -q '^asked:.* --iterate' <<<"$out" && grep -qx "left out:$((n - 1))" <<<"$out"; } ||
        fail "the mutants gate does not keep to the one mutant of its shard of a part: $out"
    rc=0
    out=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_PACKAGE=fc-nope bash "$self" mutants 2>&1) || rc=$?
    { [ "$rc" -eq 1 ] && grep -q 'no mutant is in fc-nope' <<<"$out"; } ||
        fail "the mutants gate passed a crate that is not there (exit $rc): $out"
    # A shard of a change tests its own mutants: the gate hands its number on.
    shim=$(mktemp -d)
    cat >"$shim/cargo" <<SHIM
#!/usr/bin/env bash
case " \$* " in " mutants "*" --output "*) echo "asked:\$*"; exit 0 ;; esac
exec $(command -v cargo) "\$@"
SHIM
    chmod +x "$shim/cargo"
    disk_with "$shim" 999
    out=$(CHECK_SELF_TEST=0 MUTANTS_FULL=1 MUTANTS_PART='' MUTANTS_PACKAGE=fc-proto MUTANTS_SHARD=3/7 \
        MUTANTS_OUT=$shim/out PATH=$shim:$PATH bash "$self" mutants 2>&1) || true
    rm -rf "$shim"
    { grep -q '^asked:.* --package fc-proto .*--shard 3/7 ' <<<"$out" && ! grep -q '^asked:.* --iterate' <<<"$out"; } ||
        fail "the mutants gate does not test the shard that MUTANTS_SHARD names: $out"
    # A list of the mutants that broke off plans no night and no change, and the
    # plan of a change asks for the changed lines of every crate.
    shim=$(mktemp -d)
    cat >"$shim/git" <<SHIM
#!/usr/bin/env bash
if [ "\${1:-}" = diff ]; then
    echo "a changed line"
    exit
fi
exec $(command -v git) "\$@"
SHIM
    cat >"$shim/cargo" <<SHIM
#!/usr/bin/env bash
echo "\$*" >"$shim/asked"
echo "crates/fc-proto/src/lib.rs:1:1: replace f with ()"
exit "\$STATUS"
SHIM
    chmod +x "$shim/cargo" "$shim/git"
    rc=0
    out=$(STATUS=1 PATH=$shim:$PATH bash "$self" --nightly-plan 2>&1) || rc=$?
    { [ "$rc" -ne 0 ] && grep -q '1 mutants; part 1/1' <<<"$out"; } ||
        { rm -rf "$shim"; fail "--nightly-plan passed a list that broke off (exit $rc): $out"; }
    rc=0
    out=$(STATUS=1 MUTANTS_FULL='' DIFF_BASE=HEAD PATH=$shim:$PATH bash "$self" --mutants-plan 2>&1) || rc=$?
    [ "$rc" -ne 0 ] ||
        { rm -rf "$shim"; fail "--mutants-plan passed a list that broke off: $out"; }
    out=$(STATUS=0 MUTANTS_FULL='' DIFF_BASE=HEAD PATH=$shim:$PATH bash "$self" --mutants-plan 2>/dev/null) || true
    n=$(cat "$shim/asked")
    rm -rf "$shim"
    [ "$out" = '[{"package": "fc-proto", "shard": "0/1", "id": "fc-proto-0"}]' ] ||
        fail "--mutants-plan does not deal the one mutant in its list: $out"
    [ "$n" = "mutants --list --workspace --in-diff $root/target/mutants/change.diff" ] ||
        fail "--mutants-plan does not ask for the changed lines of every crate: $n"
    out=$(bash "$self" fixture-committed 2>&1) || fail "the committed tree fixture failed: $out"
    # The coverage gate itself asks it, before it looks for a test run.
    shim=$(mktemp -d)
    cat >"$shim/git" <<SHIM
#!/usr/bin/env bash
if [ "\${1:-} \${2:-}" = "diff --name-only" ]; then
    echo not/committed.rs
    exit
fi
exec $(command -v git) "\$@"
SHIM
    chmod +x "$shim/git"
    rc=0
    out=$(PATH=$shim:$PATH bash "$self" coverage 2>&1) || rc=$?
    rm -rf "$shim"
    { [ "$rc" -eq 1 ] && grep -qx 'not/committed.rs' <<<"$out" && grep -q '^  coverage  *FAIL' <<<"$out"; } ||
        fail "the coverage gate passed a tree that is not committed (exit $rc): $out"
    out=$(bash "$self" fixture-tmpdir 2>&1) || fail "fixture-tmpdir: $out"
    out=$(bash "$self" fixture-memory 2>&1) || fail "fixture-memory: $out"
    out=$(bash "$self" fixture-workspace-build 2>&1) || fail "fixture-workspace-build: $out"
    # A git hook in a linked worktree runs this script with GIT_DIR and
    # GIT_INDEX_FILE set. A fixture's git must not follow them, or its commits
    # land on the caller's branch.
    decoy=$(mktemp -d)
    git init -q "$decoy"
    git -C "$decoy" -c user.name=t -c user.email=t@t commit -q --allow-empty -m decoy
    rc=0
    out=$(GIT_DIR=$decoy/.git GIT_INDEX_FILE=$decoy/.git/index bash "$self" fixture-tree-key 2>&1) || rc=$?
    left="$(git -C "$decoy" log --all --format=%s | tr '\n' ' ')/ $(git -C "$decoy" ls-files | tr '\n' ' ')"
    rm -rf "$decoy"
    [ "$rc" -eq 0 ] || fail "the tree key fixture failed: $out"
    [ "$left" = "decoy / " ] ||
        fail "the caller's GIT_DIR reached a fixture's git: its repository now holds the commits and files '$left'"
    rc=0
    bash "$self" no-such-gate >/dev/null 2>&1 || rc=$?
    [ "$rc" -ne 0 ] || fail "an unknown gate passed"
    rc=0
    CHECK_SELF_TEST=0 bash "$self" fixture-pass >/dev/null 2>&1 || rc=$?
    [ "$rc" -ne 0 ] || fail "a fixture gate ran outside the self-test"
    echo "check self-test: ok"
}

case "${1:-}" in
--one)
    [ $# -eq 3 ] || die "--one <gate> <marker>"
    run_one "$2" "$3"
    ;;
--list)
    shift
    list=$(expand "${@:-all}") || exit 2
    echo "$list"
    ;;
--self-test)
    self_test
    ;;
--mutants-plan)
    mutants_plan
    ;;
--nightly-plan)
    shift
    nightly_plan "$@"
    ;;
"")
    run_gates all
    ;;
*)
    run_gates "$@"
    ;;
esac
