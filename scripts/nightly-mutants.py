#!/usr/bin/env python3
"""Plan the mutants runs: the shards of a change, and which part of all mutants tonight.

Usage:
  cargo mutants --list --workspace | python3 -I scripts/nightly-mutants.py [<part>]
  cargo mutants --list --workspace --in-diff <diff> | python3 -I scripts/nightly-mutants.py --change
  cargo mutants --list --package <crate> | python3 -I scripts/nightly-mutants.py --others <part> <shard>
  python3 -I scripts/nightly-mutants.py --self-test

A shard has the mutants of one crate, because it first runs the unmutated tests of every crate that it
has a mutant of. `--change` prints the shards of a change, each of about CHANGE_MIN minutes. Without a
mutant that is one shard of no crate, in which the gate says so.

The whole sweep is more than one night can hold, so the mutants are dealt to parts, and a night takes
one. What a mutant is decides its part: its file, its function and its change, and not its line or its
place in the list. So a change elsewhere does not move it to another part, and the part that found a
missed mutant finds it again. More mutants make more parts, and never a longer night. Only then are
the mutants dealt anew. <part> is one of:

- nothing: the part of today. The days take the parts in turn;
- `2/5`: the second of five parts, as an earlier run named it;
- `all`: every mutant.

Prints `{"part": "2/5", "shards": [{"package": "fc-domain", "shard": "3/21", "id": "fc-domain-3"}]}`.
A shard takes about SHARD_MIN minutes. `--others` prints the mutants of the crate that are not in the
shard, for scripts/check.sh to leave out.
"""
import collections
import datetime
import hashlib
import json
import math
import pathlib
import re
import sys
import tomllib

# What a shard spends on its mutants. It also needs up to 15 minutes for its setup, its build, the
# tests of the unmutated tree and the mutants that scripts/mutants-verdict.py runs again.
SHARD_MIN = 30
# The same for a shard of a change. Its pull request waits for the last one, and the merge queue drops an
# entry after 60 minutes, the wait for a runner included. A shard of 12 minutes should be done in 35, and
# in 42 at worst (docs/08-quality-gates.md). A shorter one spends more on its setup than on its mutants.
CHANGE_MIN = 12
# A larger change gets longer shards, not more.
CHANGE_MAX_SHARDS = 80
# The shards that a night aims at. Each crate rounds up, so a part has a few more. The account has 60
# runners, and pull requests need the others.
NIGHT_SHARDS = 36
# GitHub refuses a matrix with more jobs.
MATRIX_MAX = 256
# Seconds of one mutant on a CI runner, its build and its tests, with those that do not build. Computed
# from the run of 2026-12-25, where one of fc-domain took 77 s, for a build without debug information
# and with the slow tests last. When shards end late, measure again: outcomes.json has both times.
COST_S = {"fc-cli": 15, "fc-core": 70, "fc-daemon": 35, "fc-domain": 50, "fc-github": 10, "fc-proto": 10, "fc-store": 20}
# A crate that nobody measured yet.
COST_NEW_S = 60


def package_of(mutant):
    return mutant.split("/")[1]


def minutes(package, count):
    return count * COST_S.get(package, COST_NEW_S) / 60


def named(text, first):
    """`2/5` as (2, 5). A text that names no part, or no shard, is a ValueError."""
    match = re.fullmatch(r"([0-9]+)/([0-9]+)", text)
    k, n = (int(match[1]), int(match[2])) if match else (0, 0)
    if not first <= k < n + first:
        raise ValueError(f"`{text}` does not say which of how many")
    return k, n


def in_part(mutants, k, n):
    """The mutants, lines of `cargo mutants --list`, that part k of n has."""
    def part_of(mutant):
        what = re.sub(r":[0-9]+:[0-9]+: ", ": ", mutant, count=1)
        return int(hashlib.sha256(what.encode()).hexdigest(), 16) % n + 1

    return [mutant for mutant in mutants if part_of(mutant) == k]


def deal(mutants, shard_min):
    """Shards of one crate each, that take about `shard_min` minutes."""
    dealt = []
    for package, count in sorted(collections.Counter(map(package_of, mutants)).items()):
        of = math.ceil(minutes(package, count) / shard_min)
        dealt += [{"package": package, "shard": f"{i}/{of}", "id": f"{package}-{i}"} for i in range(of)]
    return dealt


def change(mutants):
    shard_min = CHANGE_MIN
    while len(dealt := deal(mutants, shard_min)) > CHANGE_MAX_SHARDS:
        shard_min += 1
    return dealt or [{"package": "", "shard": "0/1", "id": "none"}]


def plan(mutants, part, day):
    """`day` is the number of a day. An argument that names no part is a ValueError."""
    if part == "all":
        k, n = 1, 1
    elif part:
        k, n = named(part, 1)
    else:
        whole = sum(minutes(package_of(mutant), 1) for mutant in mutants)
        n = max(1, math.ceil(whole / (SHARD_MIN * NIGHT_SHARDS)))
        k = day % n + 1
    dealt = deal(in_part(mutants, k, n), SHARD_MIN)
    if not dealt:
        raise ValueError(f"part {k}/{n} has no mutant")
    if len(dealt) > MATRIX_MAX:
        raise ValueError(f"part {k}/{n} has {len(dealt)} shards, and GitHub starts at most {MATRIX_MAX}: ask for a smaller part")
    return {"part": f"{k}/{n}", "shards": dealt}


def others(mutants, part, shard):
    """The mutants of one crate that the shard of the part leaves to others."""
    i, of = named(shard, 0)
    mine = set(in_part(mutants, *named(part, 1))[i::of])
    if not mine:
        raise ValueError(f"shard {shard} of part {part} has no mutant")
    return [mutant for mutant in mutants if mutant not in mine]


def self_test():
    failures = []

    def check(what, got, want):
        if got != want:
            failures.append(f"{what}: got {got!r}, wanted {want!r}")

    def listed(package, count):
        return [f"crates/{package}/src/lib.rs:{i}:1: replace f{i} with ()" for i in range(count)]

    def refused(what, call, *args):
        try:
            return f"{what} gave {call(*args)}"
        except ValueError as e:
            return str(e)

    a_shard = SHARD_MIN * 60 // COST_NEW_S
    small = listed("new", a_shard + 1) + listed("other", 1)
    three = [{"package": "new", "shard": "0/2", "id": "new-0"}, {"package": "new", "shard": "1/2", "id": "new-1"},
             {"package": "other", "shard": "0/1", "id": "other-0"}]
    check("a sweep that one night holds", plan(small, "", 7), {"part": "1/1", "shards": three})
    check("a full shard", len(plan(listed("new", a_shard), "", 7)["shards"]), 1)
    check("all", plan(small, "all", 7), {"part": "1/1", "shards": three})

    large = listed("new", a_shard * NIGHT_SHARDS * 2 + 1)
    nights = [plan(large, "", day) for day in range(10, 13)]
    check("the parts of three nights", [night["part"] for night in nights], ["2/3", "3/3", "1/3"])
    check("a named part", plan(large, "3/3", 10), nights[1])
    check("every mutant runs in one shard of one night",
          sorted(m for night in nights for s in night["shards"]
                 for m in set(large) - set(others(large, night["part"], s["shard"]))), sorted(large))

    # Another place in the file and another list, and still the part it was in.
    moved = [re.sub(r":([0-9]+):1:", lambda at: f":{int(at[1]) + 9}:5:", m) for m in large]
    now = in_part(moved[:50] + listed("other", 9) + moved[50:], 2, 3)
    check("the part of a mutant that moved", [m for m in now if m in moved], [moved[large.index(m)] for m in in_part(large, 2, 3)])

    short = CHANGE_MIN * 60 // COST_NEW_S
    check("a change", change(listed("new", short + 1) + listed("other", 1)), three)
    check("a change without a mutant", change([]), [{"package": "", "shard": "0/1", "id": "none"}])
    vast = change(listed("new", short * CHANGE_MAX_SHARDS + 1) + listed("other", 1))
    check("the crates of a vast change", {s["package"] for s in vast}, {"new", "other"})
    check("the shards of a vast change", CHANGE_MAX_SHARDS // 2 < len(vast) <= CHANGE_MAX_SHARDS, True)

    check("GitHub starts the shards of a vast change", CHANGE_MAX_SHARDS <= MATRIX_MAX, True)

    # A shard names its crate by the folder, and cargo-mutants wants the name of the package.
    crates = pathlib.Path(__file__).resolve().parent.parent / "crates"
    manifests = sorted(crates.glob("*/Cargo.toml"))
    check("the crates are found", len(manifests) > 1, True)
    for manifest in manifests:
        with manifest.open("rb") as f:
            check(f"the package in crates/{manifest.parent.name}", tomllib.load(f)["package"]["name"], manifest.parent.name)

    for part in ("0/2", "3/2", "2", "1/2/3", "-1/2", "1/0", "x"):
        check(f"the part {part}", refused(part, plan, small, part, 7), f"`{part}` does not say which of how many")
    check("the shard past the last", refused("2/2", others, small, "1/1", "2/2"), "`2/2` does not say which of how many")
    check("a shard without a mutant", refused("1/2", others, small[:1], "1/1", "1/2"), "shard 1/2 of part 1/1 has no mutant")
    check("no mutants", refused("nothing", plan, [], "", 7), "part 1/1 has no mutant")
    huge = listed("new", a_shard * (MATRIX_MAX + 1))
    check("more than GitHub starts", refused("all", plan, huge, "all", 7),
          f"part 1/1 has {MATRIX_MAX + 1} shards, and GitHub starts at most {MATRIX_MAX}: ask for a smaller part")

    for f in failures:
        print(f"nightly-mutants self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("nightly-mutants self-test: ok")
    return 0


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if argv == ["--change"]:
        print(json.dumps(change([line for line in sys.stdin.read().splitlines() if line])))
        return 0
    skip = argv[:1] == ["--others"]
    if len(argv) != 3 if skip else len(argv) > 1:
        sys.exit(__doc__)
    mutants = [line for line in sys.stdin.read().splitlines() if line]
    try:
        if skip:
            for mutant in others(mutants, *argv[1:]):
                print(mutant)
            return 0
        tonight = plan(mutants, argv[0] if argv else "", datetime.datetime.now(datetime.timezone.utc).toordinal())
    except ValueError as e:
        sys.exit(f"nightly-mutants: {e}")
    print(f"nightly-mutants: {len(mutants)} mutants; part {tonight['part']} has {len(tonight['shards'])} shards", file=sys.stderr)
    print(json.dumps(tonight))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
