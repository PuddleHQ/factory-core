#!/usr/bin/env python3
"""Hold the coverage totals at their floors and at the committed baseline, which may only rise.

Usage:
  python3 -I scripts/coverage-totals.py <summary.json> <baseline.json> --floor-lines N
      --floor-regions N --wobble W [--base <commit>]
  python3 -I scripts/coverage-totals.py <summary.json> <baseline.json> --rise
  python3 -I scripts/coverage-totals.py --self-test

summary.json is `cargo llvm-cov report --json --summary-only`. The gate fails when lines or regions
measure below a floor, or more than `wobble` points below the baseline, or when the baseline file
at HEAD is lower than at the base commit (nobody reviews a lowered baseline, so it is refused).
`--rise` prints one line when the baseline can rise, and nothing when it cannot. The new baseline
leaves ROOM points below the measured totals, so that it does not refuse the next changes. The
nightly job reports the line, and a person commits the new baseline.
"""
import json
import math
import subprocess
import sys

KEYS = ("lines", "regions")
ROOM = 0.1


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


def rise(measured, baseline):
    # Rounded first: 98.4 - 0.1 is a little more than 98.3, and other differences are a little less.
    new = {k: max(baseline[k], math.floor(round((measured[k] - ROOM) * 10, 6)) / 10) for k in KEYS}
    if new == baseline:
        return ""
    return (f"The coverage baseline can rise from {json.dumps(baseline)} to {json.dumps(new)}: "
            f"lines measure {measured['lines']:.2f}% and regions {measured['regions']:.2f}%. "
            "Commit it in scripts/coverage-baseline.json.")


def main(argv):
    summary, baseline_path = argv[0], argv[1]
    measured = totals(summary)
    baseline = json.load(open(baseline_path))
    if argv[2:] == ["--rise"]:
        line = rise(measured, baseline)
        if line:
            print(line)
        return 0
    opts = dict(zip(argv[2::2], argv[3::2]))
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
    # The totals of the night of 2026-12-26 are the first: a rise would have left 0.03 points.
    now = {"lines": 99.5, "regions": 98.2}
    for measured, want in [
        ({"lines": 99.55, "regions": 98.33}, None),
        ({"lines": 99.55, "regions": 98.39}, None),
        ({"lines": 99.55, "regions": 98.4}, {"lines": 99.5, "regions": 98.3}),
        ({"lines": 99.7, "regions": 98.33}, {"lines": 99.6, "regions": 98.2}),
        ({"lines": 99.0, "regions": 98.65}, {"lines": 99.5, "regions": 98.5}),
        ({"lines": 99.0, "regions": 97.0}, None),
    ]:
        line = rise(measured, now)
        if (f" to {json.dumps(want)}:" not in line) if want else line:
            failures.append(f"a rise from {now} at {measured}: {line!r}, wanted {want}")
    for f in failures:
        print(f"coverage-totals self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("coverage-totals self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
