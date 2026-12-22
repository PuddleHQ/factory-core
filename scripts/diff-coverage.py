#!/usr/bin/env python3
"""Fail every line a change adds that no test runs.

Usage:
  python3 -I scripts/diff-coverage.py --base <commit> --lcov <lcov.info> --exclusions <tsv>
  python3 -I scripts/diff-coverage.py --self-test

The added lines are those of `git diff <base> HEAD` in `*.rs` files. A line is uncovered when the
lcov report has it with a hit count of 0; a line the report does not list (a blank, a comment, a
type) is not code and passes.

An added file under `crates/*/src/` that defines a function and has no record in the report
fails: no instrumented test binary compiled it, so none of its lines was measured.

An uncovered line passes only when the exclusions file names it: one row per line,
`file<TAB>enclosing fn<TAB>trimmed line text<TAB>reason`, or `file<TAB>*<TAB>*<TAB>reason` for a
whole file. The enclosing fn is the nearest `fn` at or above the line (`-` when there is none).
A row is keyed by function and text, not by line number, so it survives edits above it, and it
excuses one line: two uncovered lines with the same function and text need two rows, so a new
uncovered `}` or `return;` beside an excused one fails. A row that excuses no uncovered line of
the report any more is stale and fails, so the list shrinks as tests grow (scripts/reasons.py
checks each row's reason and the cap).

A row whose reason starts with `racy: ` is for a line that runs or not depending on a race at
process exit, so one run covers it and the next does not. Such a row passes whether its line is
covered or not, and so it must name exactly one line of the source: its function and text match
one line of the file, covered or not. A row that names two lines fails, as does one that names
none. Give the line a text of its own, for example with a trailing comment. A new line beside
it then has another key, or makes the row fail.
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


FN = re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"[^"]*")\s+)*fn\s+(\w+)')
SRC = re.compile(r"^crates/[^/]+/src/.*\.rs$")


def enclosing_fn(lines, n):
    """The name of the nearest `fn` at or above line `n` (1-based), or `-`."""
    for line in reversed(lines[:n]):
        m = FN.match(line)
        if m:
            return m.group(1)
    return "-"


def load_exclusions(path):
    """Rows as (line number, (file, fn, text), racy)."""
    rows = []
    if os.path.exists(path):
        with open(path, encoding="utf-8") as f:
            for ln, line in enumerate(f, 1):
                line = line.rstrip("\n")
                if line.strip() and not line.startswith("#"):
                    cols = [c.strip() for c in line.split("\t")] + ["", "", ""]
                    rows.append((ln, (cols[0], cols[1], cols[2]), cols[3].startswith("racy: ")))
    return rows


def check(base, lcov_path, exclusions_path, root="."):
    added = added_lines(base, root)
    hits = lcov_hits(lcov_path, root)
    rows = load_exclusions(exclusions_path)
    files = {}

    def lines_of(path):
        if path not in files:
            files[path] = open(os.path.join(root, path), encoding="utf-8").read().split("\n")
        return files[path]

    def text(path, n):
        lines = lines_of(path)
        return lines[n - 1].strip() if 0 < n <= len(lines) else ""

    def key(path, n):
        return (path, enclosing_fn(lines_of(path), n), text(path, n))

    def named(k):
        """The lines of the source a row's key matches, covered or not."""
        if not os.path.exists(os.path.join(root, k[0])):
            return []
        return [n for n, line in enumerate(lines_of(k[0]), 1) if line.strip() == k[2] and key(k[0], n) == k]

    # Every uncovered line of the report, by the key a row would excuse it with.
    zero, zero_files = {}, set()
    for path, counts in hits.items():
        if not os.path.exists(os.path.join(root, path)):
            continue
        for n, c in sorted(counts.items()):
            if c == 0:
                zero.setdefault(key(path, n), []).append(n)
                zero_files.add(path)
    by_key = {}
    for ln, k, racy in rows:
        by_key.setdefault(k, []).append((ln, racy))
    racy_lines = {k: named(k) for k, of_key in by_key.items()
                  if k[1:] != ("*", "*") and any(racy for _, racy in of_key)}

    def excused(path, n):
        k = key(path, n)
        if (path, "*", "*") in by_key:
            return True
        if k in racy_lines:
            return racy_lines[k] == [n]
        return len(by_key.get(k, [])) >= len(zero[k])

    uncovered, total, measured = [], 0, 0
    for path in sorted(added):
        counts = hits.get(path)
        if counts is None:
            total += len(added[path])
            if SRC.match(path) and any(FN.match(line) for line in lines_of(path)):
                uncovered.append(f"{path}: no coverage record: it defines functions, and no "
                                 f"instrumented test binary compiled it")
            continue
        for n in sorted(added[path]):
            total += 1
            if n not in counts:
                continue
            measured += 1
            if counts[n] == 0 and not excused(path, n):
                k = key(path, n)
                rows_for = len(by_key.get(k, []))
                note = f" ({rows_for} row(s) excuse {len(zero[k])} such lines in {k[1]})" if rows_for else ""
                if k in racy_lines:
                    note = f" (the racy row for this text in {k[1]} excuses one line and names {len(racy_lines[k])})"
                uncovered.append(f"{path}:{n}: {text(path, n)}{note}")
    bad_rows = []
    for k, of_key in by_key.items():
        row = f"{k[0]}\t{k[1]}\t{k[2]}"
        if k in racy_lines:
            lines = racy_lines[k]
            if len(lines) > 1:
                at = ", ".join(str(n) for n in lines)
                why = (f"racy exclusion names {len(lines)} lines ({at}); it excuses one, so give that line a text "
                       f"of its own in {k[1]}, for example with a trailing comment")
                bad_rows += [f"{why}: {exclusions_path}:{ln}: {row}" for ln, _ in of_key]
            elif not lines:
                bad_rows += [f"stale exclusion (no line of the file matches it; delete the row): "
                             f"{exclusions_path}:{ln}: {row}" for ln, _ in of_key]
            else:
                bad_rows += [f"stale exclusion (another row excuses its one line; delete the row): "
                             f"{exclusions_path}:{ln}: {row}" for ln, _ in of_key[1:]]
            continue
        needed = len(zero.get(k, [])) if k[1:] != ("*", "*") else int(k[0] in zero_files)
        bad_rows += [f"stale exclusion (no uncovered line matches it; delete the row): "
                     f"{exclusions_path}:{ln}: {row}" for ln, _ in of_key[needed:]]
    return uncovered, sorted(bad_rows), total, measured


def main(argv):
    args = dict(zip(argv[::2], argv[1::2]))
    uncovered, bad_rows, total, measured = check(args["--base"], args["--lcov"], args["--exclusions"])
    for line in uncovered:
        print(f"uncovered: {line}")
    for line in bad_rows:
        print(line)
    print(f"diff-coverage: {total} added lines, {measured} of them code, {len(uncovered)} uncovered, "
          f"{len(bad_rows)} bad exclusion row(s)")
    return 1 if uncovered or bad_rows else 0


def self_test():
    failures = []
    with tempfile.TemporaryDirectory() as root:
        def git(*a):
            subprocess.run(["git", "-C", root, *a], check=True, capture_output=True)

        def write(rel, text):
            path = os.path.join(root, rel)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
            return path

        def run(rows):
            write("exc.tsv", "".join("\t".join(row) + "\n" for row in rows))
            return check(base, lcov, os.path.join(root, "exc.tsv"), root)

        git("init", "-q")
        git("config", "user.email", "t@t")
        git("config", "user.name", "t")
        a = write("src/a.rs", "fn old() {}\n")
        git("add", ".")
        git("commit", "-qm", "base")
        base = subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        write("src/a.rs", "fn old() {}\n// a comment\nfn run() {\n    covered();\n    missed();\n    glue();\n}\n"
                          "pub(crate) async fn stop() {\n    return;\n    return;\n}\nfn other() {\n    return;\n}\n")
        git("commit", "-qam", "change")
        lcov = write("lcov.info", f"SF:{a}\nDA:1,1\nDA:3,1\nDA:4,3\nDA:5,0\nDA:6,0\nDA:8,1\nDA:9,0\nDA:10,0\n"
                                  "DA:12,1\nDA:13,0\nend_of_record\n")
        glue = ("src/a.rs", "run", "glue();", "the binary's main glue")
        stop = ("src/a.rs", "stop", "return;", "the writer stopped")
        other = ("src/a.rs", "other", "return;", "the writer stopped")
        rest = [stop, stop, other]

        uncovered, stale, total, measured = run([glue, *rest])
        if uncovered != ["src/a.rs:5: missed();"] or stale or (total, measured) != (13, 9):
            failures.append(f"one uncovered line: got {uncovered} {stale} {total} {measured}")
        uncovered, stale, _, _ = run([glue, *rest, ("src/a.rs", "run", "covered();", "not needed")])
        if len(stale) != 1 or "covered();" not in stale[0]:
            failures.append(f"a row for a covered line was not stale: {stale}")
        uncovered, stale, _, _ = run([glue, *rest, ("src/a.rs", "run", "covered();", "racy: runs at exit")])
        if uncovered != ["src/a.rs:5: missed();"] or stale:
            failures.append(f"a racy row for a covered line was stale: {stale}")
        uncovered, stale, _, _ = run([("src/a.rs", "*", "*", "all of it")])
        if uncovered or stale:
            failures.append(f"a whole-file row did not cover the file: {uncovered} {stale}")
        # One row excuses one line: a second uncovered `return;` in the same fn needs its own row.
        uncovered, stale, _, _ = run([glue, stop, other])
        if [u.split(" (")[0] for u in uncovered] != ["src/a.rs:5: missed();", "src/a.rs:9: return;", "src/a.rs:10: return;"] \
                or "1 row(s) excuse 2 such lines in stop" not in uncovered[1] or stale:
            failures.append(f"one row excused two lines: {uncovered} {stale}")
        # A row names its function: the same text in another function is not excused by it.
        uncovered, stale, _, _ = run([glue, stop, stop])
        if uncovered != ["src/a.rs:5: missed();", "src/a.rs:13: return;"] or stale:
            failures.append(f"a row excused a line of another function: {uncovered} {stale}")
        uncovered, stale, _, _ = run([glue, stop, stop, stop, other])
        if len(stale) != 1 or "stop\treturn;" not in stale[0]:
            failures.append(f"a third row for two lines was not stale: {stale}")
        if enclosing_fn(["struct S;", "const N: u8 = 1;"], 2) != "-":
            failures.append("a line above every fn has an enclosing fn")

        # An added source file with functions and no record was never compiled into a test run.
        write("crates/x/src/unbuilt.rs", "pub fn never_compiled() {}\n")
        write("crates/x/src/consts.rs", "pub const N: u8 = 1;\n")
        write("crates/x/tests/t.rs", "fn helper() {}\n")
        git("add", ".")
        git("commit", "-qm", "files the report does not know")
        uncovered, stale, _, _ = run([glue, *rest])
        if [u for u in uncovered if "no coverage record" in u] != [
                "crates/x/src/unbuilt.rs: no coverage record: it defines functions, and no instrumented test binary "
                "compiled it"] or len(uncovered) != 2:
            failures.append(f"a source file with no coverage record: got {uncovered}")

        # A racy row names one line of the source. A second line with its function and text is
        # not excused by it, in the run where the race covered the first line or in any other.
        write("src/b.rs", "fn exit() {\n    flush();\n    if late() {\n        flush();\n    }\n"
                          "    drain(); // at exit\n}\n")
        git("add", ".")
        git("commit", "-qm", "a line beside a racy one")
        with open(lcov, "a", encoding="utf-8") as f:
            f.write(f"SF:{os.path.join(root, 'src/b.rs')}\nDA:1,1\nDA:2,1\nDA:3,1\nDA:4,0\nDA:6,0\nend_of_record\n")
        flush = ("src/b.rs", "exit", "flush();", "racy: runs or not at process exit")
        drain = ("src/b.rs", "exit", "drain(); // at exit", "racy: runs or not at process exit")

        def of_b(found):
            return [line for line in found if "src/b.rs" in line]

        uncovered, bad_rows, _, _ = run([glue, *rest, flush, drain])
        if [u.split(" (")[0] for u in of_b(uncovered)] != ["src/b.rs:4: flush();"] or len(of_b(bad_rows)) != 1 \
                or "names 2 lines (2, 4)" not in of_b(bad_rows)[0]:
            failures.append(f"a racy row excused a second line: {of_b(uncovered)} {of_b(bad_rows)}")
        uncovered, bad_rows, _, _ = run([glue, *rest, drain, flush[:3] + ("the late flush has no test",)])
        if of_b(uncovered) or of_b(bad_rows):
            failures.append(f"a racy row with one line, and an exact row: {of_b(uncovered)} {of_b(bad_rows)}")
        uncovered, bad_rows, _, _ = run([glue, *rest, drain, drain, ("src/b.rs", "exit", "gone();", "racy: was here")])
        if of_b(uncovered) != ["src/b.rs:4: flush();"] or len(of_b(bad_rows)) != 2 \
                or not any("gone();" in row and "no line of the file" in row for row in bad_rows) \
                or not any("drain();" in row and "another row" in row for row in bad_rows):
            failures.append(f"a racy row with no line, and two for one line: {of_b(uncovered)} {of_b(bad_rows)}")
    for f in failures:
        print(f"diff-coverage self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("diff-coverage self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
