#!/usr/bin/env python3
"""Fail every line a change adds that no test runs.

Usage:
  python3 -I scripts/diff-coverage.py --base <commit> --lcov <lcov.info> --exclusions <tsv>
  python3 -I scripts/diff-coverage.py --self-test

The added lines are those of `git diff <base> HEAD` in `*.rs` files. A line is uncovered when the
lcov report has it with a hit count of 0; a line the report does not list (a blank, a comment, a
type) is not code and passes.

An uncovered line passes only when the exclusions file names it: one row per line,
`file<TAB>trimmed line text<TAB>reason`, or `file<TAB>*<TAB>reason` for a whole file. A row is
keyed by text, not by line number, so it survives edits above it. A row that matches no uncovered
line of the report any more is stale and fails, so the list shrinks as tests grow
(scripts/reasons.py checks each row's reason and the cap). The one exception is a row whose reason
starts with `racy: `: a line that runs or not depending on a race at process exit, so a run may
cover it; such a row is never stale.
"""
import os
import re
import subprocess
import sys
import tempfile


def added_lines(base, cwd="."):
    diff = subprocess.run(
        ["git", "diff", "--unified=0", "--no-color", "--no-renames", base, "HEAD", "--", "*.rs"],
        capture_output=True, text=True, check=True, cwd=cwd,
    ).stdout
    added, path = {}, None
    for line in diff.split("\n"):
        if line.startswith("+++ "):
            path = None if line[4:] == "/dev/null" else line[6:]
        elif line.startswith("@@") and path:
            m = re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line)
            start, count = int(m.group(1)), int(m.group(2) or 1)
            added.setdefault(path, set()).update(range(start, start + count))
    return added


def lcov_hits(lcov_path, root):
    """Maps a repo-relative path to {line: hits}."""
    hits, path = {}, None
    root = os.path.abspath(root) + os.sep
    with open(lcov_path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("SF:"):
                p = line[3:]
                path = p[len(root):] if p.startswith(root) else p
                hits.setdefault(path, {})
            elif line.startswith("DA:") and path:
                n, count = line[3:].split(",")[:2]
                hits[path][int(n)] = max(hits[path].get(int(n), 0), int(count))
    return hits


def load_exclusions(path):
    rows = []
    if os.path.exists(path):
        with open(path, encoding="utf-8") as f:
            for ln, line in enumerate(f, 1):
                line = line.rstrip("\n")
                if line.strip() and not line.startswith("#"):
                    cols = line.split("\t")
                    reason = cols[2].strip() if len(cols) > 2 else ""
                    rows.append((ln, cols[0], cols[1].strip() if len(cols) > 1 else "", reason.startswith("racy: ")))
    return rows


def check(base, lcov_path, exclusions_path, root="."):
    added = added_lines(base, root)
    hits = lcov_hits(lcov_path, root)
    rows = load_exclusions(exclusions_path)
    texts = {}

    def text(path, n):
        if path not in texts:
            texts[path] = open(os.path.join(root, path), encoding="utf-8").read().split("\n")
        lines = texts[path]
        return lines[n - 1].strip() if 0 < n <= len(lines) else ""

    def excluded(path, n):
        return [r for r in rows if r[1] == path and (r[2] == "*" or r[2] == text(path, n))]

    used = set()
    for path, counts in hits.items():
        if not os.path.exists(os.path.join(root, path)):
            continue
        for n, c in counts.items():
            if c == 0:
                used.update(r[0] for r in excluded(path, n))
    uncovered, total, measured = [], 0, 0
    for path in sorted(added):
        counts = hits.get(path, {})
        for n in sorted(added[path]):
            total += 1
            if n not in counts:
                continue
            measured += 1
            if counts[n] == 0 and not excluded(path, n):
                uncovered.append(f"{path}:{n}: {text(path, n)}")
    stale = [f"{exclusions_path}:{ln}: {p}\t{t}" for ln, p, t, racy in rows if ln not in used and not racy]
    return uncovered, stale, total, measured


def main(argv):
    args = dict(zip(argv[::2], argv[1::2]))
    uncovered, stale, total, measured = check(args["--base"], args["--lcov"], args["--exclusions"])
    for line in uncovered:
        print(f"uncovered: {line}")
    for line in stale:
        print(f"stale exclusion (no uncovered line matches it; delete the row): {line}")
    print(f"diff-coverage: {total} added lines, {measured} of them code, {len(uncovered)} uncovered, "
          f"{len(stale)} stale exclusion(s)")
    return 1 if uncovered or stale else 0


def self_test():
    failures = []
    with tempfile.TemporaryDirectory() as root:
        def git(*a):
            subprocess.run(["git", "-C", root, *a], check=True, capture_output=True)
        git("init", "-q")
        git("config", "user.email", "t@t")
        git("config", "user.name", "t")
        os.makedirs(os.path.join(root, "src"))
        a = os.path.join(root, "src/a.rs")
        open(a, "w").write("fn old() {}\n")
        git("add", ".")
        git("commit", "-qm", "base")
        base = subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        open(a, "w").write("fn old() {}\n// a comment\nfn run() {\n    covered();\n    missed();\n    glue();\n}\n")
        git("commit", "-qam", "change")
        lcov = os.path.join(root, "lcov.info")
        open(lcov, "w").write(f"SF:{a}\nDA:1,1\nDA:3,1\nDA:4,3\nDA:5,0\nDA:6,0\nend_of_record\n")
        exc = os.path.join(root, "exc.tsv")
        open(exc, "w").write("src/a.rs\tglue();\tthe binary's main glue\n")
        uncovered, stale, total, measured = check(base, lcov, exc, root)
        if uncovered != ["src/a.rs:5: missed();"] or stale or (total, measured) != (6, 4):
            failures.append(f"one uncovered line: got {uncovered} {stale} {total} {measured}")
        open(exc, "w").write("src/a.rs\tglue();\tthe binary's main glue\nsrc/a.rs\tcovered();\tnot needed\n")
        uncovered, stale, _, _ = check(base, lcov, exc, root)
        if len(stale) != 1 or "covered();" not in stale[0]:
            failures.append(f"a row for a covered line was not stale: {stale}")
        open(exc, "w").write("src/a.rs\tglue();\tthe binary's main glue\nsrc/a.rs\tcovered();\tracy: runs at exit\n")
        uncovered, stale, _, _ = check(base, lcov, exc, root)
        if uncovered != ["src/a.rs:5: missed();"] or stale:
            failures.append(f"a racy row for a covered line was stale: {stale}")
        open(exc, "w").write("src/a.rs\t*\tall of it\n")
        uncovered, stale, _, _ = check(base, lcov, exc, root)
        if uncovered or stale:
            failures.append(f"a whole-file row did not cover the file: {uncovered} {stale}")
    for f in failures:
        print(f"diff-coverage self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("diff-coverage self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
