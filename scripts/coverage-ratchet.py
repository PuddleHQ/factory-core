#!/usr/bin/env python3
"""Hold the coverage totals at their floors and at the committed baseline, which may only rise.

Usage:
  python3 -I scripts/coverage-ratchet.py <summary.json> <baseline.json> --floor-lines N
      --floor-regions N --wobble W [--base <commit>] [--write]
  python3 -I scripts/coverage-ratchet.py --self-test

summary.json is `cargo llvm-cov report --json --summary-only`. The gate fails when lines or regions
measure below a floor, or more than `wobble` points below the baseline, or when the baseline file
at HEAD is lower than at the base commit (nobody reviews a lowered baseline, so it is refused).
`--write` raises the baseline to the measured totals (rounded down to 0.1); the nightly job runs it
and opens a pull request.
"""
import json
import math
import subprocess
import sys

KEYS = ("lines", "regions")


def totals(summary_path):
    data = json.load(open(summary_path))["data"][0]["totals"]
    return {k: data[k]["percent"] for k in KEYS}


def base_baseline(base, path):
    if not base:
        return None
    shown = subprocess.run(["git", "show", f"{base}:{path}"], capture_output=True, text=True)
    return json.loads(shown.stdout) if shown.returncode == 0 else None


def verdicts(measured, baseline, old, floors, wobble):
    errors = []
    for k in KEYS:
        if measured[k] < floors[k]:
            errors.append(f"{k} {measured[k]:.2f}% is below the floor of {floors[k]}%")
        if measured[k] < baseline[k] - wobble:
            errors.append(f"{k} {measured[k]:.2f}% is below the baseline {baseline[k]}% (wobble {wobble})")
        if old is not None and baseline[k] < old.get(k, 0):
            errors.append(f"the baseline for {k} went down from {old[k]} to {baseline[k]}: it may only rise")
    return errors


def main(argv):
    summary, baseline_path = argv[0], argv[1]
    opts = dict(zip(argv[2::2], argv[3::2]))
    write = "--write" in argv
    measured = totals(summary)
    if write:
        new = {k: math.floor(measured[k] * 10) / 10 for k in KEYS}
        old = json.load(open(baseline_path))
        raised = {k: max(new[k], old[k]) for k in KEYS}
        json.dump(raised, open(baseline_path, "w"), indent=2)
        open(baseline_path, "a").write("\n")
        print(f"coverage baseline: {old} -> {raised}")
        return 0
    baseline = json.load(open(baseline_path))
    floors = {"lines": float(opts["--floor-lines"]), "regions": float(opts["--floor-regions"])}
    old = base_baseline(opts.get("--base", ""), baseline_path)
    errors = verdicts(measured, baseline, old, floors, float(opts["--wobble"]))
    for e in errors:
        print(f"coverage: {e}")
    print(f"coverage: lines {measured['lines']:.2f}%, regions {measured['regions']:.2f}% "
          f"(baseline {baseline['lines']}/{baseline['regions']}, floors {floors['lines']}/{floors['regions']})")
    return 1 if errors else 0


def self_test():
    floors = {"lines": 90, "regions": 88}
    base = {"lines": 95.0, "regions": 93.0}
    cases = [
        ({"lines": 95.0, "regions": 93.0}, base, None, 0),
        ({"lines": 94.96, "regions": 93.0}, base, None, 0),
        ({"lines": 94.9, "regions": 93.0}, base, None, 1),
        ({"lines": 89.0, "regions": 93.0}, {"lines": 80, "regions": 80}, None, 1),
        ({"lines": 95.0, "regions": 93.0}, base, {"lines": 95.5, "regions": 93.0}, 1),
    ]
    failures = []
    for measured, baseline, old, want in cases:
        got = len(verdicts(measured, baseline, old, floors, 0.05))
        if got != want:
            failures.append(f"{measured} vs {baseline} (old {old}): {got} errors, wanted {want}")
    for f in failures:
        print(f"coverage-ratchet self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("coverage-ratchet self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
