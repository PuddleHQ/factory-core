#!/usr/bin/env python3
"""Keep the mutants exclusions honest: each `exclude_re` in .cargo/mutants.toml matches a mutant,
and none is keyed to a line number.

Usage:
  python3 -I scripts/mutants-exclusions.py --check-stale   (runs `cargo mutants --list`)
  python3 -I scripts/mutants-exclusions.py --self-test

A regex that matches no mutant any more hides nothing and rots; delete it. One that matches
mutants in several files hides more than the one function its comment argues for. A regex that names a
line number breaks on the next edit above it and then excludes a different mutant; key it by the
function and the replacement instead. scripts/reasons.py checks each entry's comment and the cap.
"""
import os
import re
import subprocess
import sys
import tomllib


def problems(patterns, names):
    out = []
    for p in patterns:
        if re.search(r":\d+(:\d+)?:", p) or re.search(r"\\d|\[0-9\]", p) and ":" in p:
            out.append(f"{p!r} names a line number: key it by the function and the replacement")
        else:
            hits = [n for n in names if re.search(p, n)]
            files = {n.split(":", 1)[0] for n in hits}
            if not hits:
                out.append(f"{p!r} matches no mutant: delete it")
            elif len(files) > 1:
                out.append(f"{p!r} matches mutants in {len(files)} files: narrow it to the one function")
    return out


def main():
    patterns = tomllib.load(open(".cargo/mutants.toml", "rb")).get("exclude_re", [])
    if not patterns:
        print("mutants-exclusions: none")
        return 0
    # CI sets CARGO_TERM_COLOR=always, and cargo-mutants then colours the names it lists.
    env = {**os.environ, "CARGO_TERM_COLOR": "never", "NO_COLOR": "1"}
    listed = subprocess.run(["cargo", "mutants", "--list", "--workspace", "--no-config"],
                            capture_output=True, text=True, check=True, env=env).stdout.split("\n")
    if not any(listed) or any("\x1b" in n for n in listed):
        print("mutants-exclusions: cargo mutants --list gave no plain names to match against")
        return 1
    errors = problems(patterns, [n for n in listed if n])
    for e in errors:
        print(f"mutants-exclusions: {e}")
    print(f"mutants-exclusions: {len(patterns)} pattern(s), {len(errors)} problem(s)")
    return 1 if errors else 0


def self_test():
    names = [
        "crates/a/src/x.rs:10:5: replace Foo::log -> () with ()",
        "crates/a/src/x.rs:20:9: replace < with <= in Foo::tick",
        "crates/a/src/y.rs:3:1: replace Bar::go -> bool with true",
    ]
    cases = [
        (["Foo::log -> \\(\\) with \\(\\)"], 0),
        (["replace < with <= in Foo::tick"], 0),
        (["Bar::gone"], 1),
        (["x.rs:20:9: replace"], 1),
        (["replace"], 1),
    ]
    failures = [f"{p}: wanted {want} problem(s)" for p, want in cases if len(problems(p, names)) != want]
    for f in failures:
        print(f"mutants-exclusions self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("mutants-exclusions self-test: ok")
    return 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        sys.exit(self_test())
    if sys.argv[1:] == ["--check-stale"]:
        sys.exit(main())
    sys.exit(__doc__)
