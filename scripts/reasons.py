#!/usr/bin/env python3
"""Fail every risky site that does not carry its reason in place, and cap the exclusion lists.

Usage:
  python3 -I scripts/reasons.py [ROOT] [--cov-cap N] [--mutants-cap N]
  python3 -I scripts/reasons.py --self-test

A port of puddle's scripts/quality-gate.py, for Rust only (docs/08-quality-gates.md, gate
`reasons`). A site needs its reason where it is:

- no `#[allow]` or `#![allow]`: write `#[expect(lint, reason = "...")]`, which also fails once the
  lint no longer fires (clippy's allow_attributes misses the inner form). The one exception is an
  inner `#![allow(..., reason = "...")]` in a test module shared by several test binaries
  (`crates/*/tests/common/`), where an expect would fail in the binary that uses all of it;
- `#[expect(...)]` names a non-empty `reason`;
- `#[ignore = "..."]`, never a bare `#[ignore]`;
- `unsafe` has a `// SAFETY:` comment on its line or within three lines above;
- a sleep in test code is inside a polling loop (for, while, loop) or has a comment on its line or
  within three lines above that says why a fixed wait is right;
- a TODO, FIXME, XXX or HACK names where it is tracked: `TODO(#12)`, `TODO(name)` or a URL;
- a `# shellcheck disable=...` in a shell script says why after a second `#`;
- every row of scripts/coverage-exclusions.tsv has a reason, and the rows stay under the cap;
- every `exclude_re` entry in .cargo/mutants.toml has a comment above it, and the entries stay
  under the cap;
- every advisory ignore in deny.toml has a `reason`, and every .gitleaksignore fingerprint has a
  comment above it;
- a tracked script with a shebang is executable in git (mode 100755);
- nextest never retries a test (`retries = 0` in every profile of .config/nextest.toml).

It checks that a reason is there, not what it says: the reason is for the review to read.
"""
import os
import re
import subprocess
import sys
import tempfile
import tomllib

TEST_SUPPORT = ("crates/fc-testkit/", "crates/fc-daemon/src/bin/fc-fake-runtime.rs")
# A module that several test binaries include: each uses part of it, so an `expect(dead_code)`
# would fail in a binary that uses all of it. Only here may an inner `allow` stand, with a reason.
SHARED_TEST_MODULE = re.compile(r"^crates/[^/]+/tests/common/")
TRACKED = re.compile(r"\b(TODO|FIXME|XXX|HACK)\b(\((#\d+|[A-Za-z][\w.-]*)\)|.*https?://)")
MARKER = re.compile(r"\b(TODO|FIXME|XXX|HACK)\b")


def blank(text):
    """Returns (code, comments): code has comment text removed and string contents replaced by
    'x' (quotes kept, newlines kept); comments maps a 1-based line to its comment text."""
    out = []
    comments = {}
    i, n, line = 0, len(text), 1

    def note(ln, s):
        comments[ln] = comments.get(ln, "") + s

    while i < n:
        c = text[i]
        if c == "\n":
            out.append(c)
            line += 1
            i += 1
        elif text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j == -1 else j
            note(line, text[i:j])
            out.append(" " * (j - i))
            i = j
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            chunk = text[i:j]
            for k, part in enumerate(chunk.split("\n")):
                note(line + k, part)
            out.append("".join("\n" if ch == "\n" else " " for ch in chunk))
            line += chunk.count("\n")
            i = j
        elif c == "r" and re.match(r'r#*"', text[i:]) and not (i and (text[i - 1].isalnum() or text[i - 1] == "_")):
            m = re.match(r'r(#*)"', text[i:])
            close = '"' + m.group(1)
            start = i + len(m.group(0))
            j = text.find(close, start)
            j = n if j == -1 else j
            body = text[start:j]
            out.append(m.group(0) + "".join("\n" if ch == "\n" else "x" for ch in body) + close)
            line += body.count("\n")
            i = j + len(close)
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            body = text[i + 1 : j]
            out.append('"' + "".join("\n" if ch == "\n" else "x" for ch in body) + '"')
            line += body.count("\n")
            i = j + 1
        elif c == "'":
            if text.startswith("\\", i + 1):
                j = text.find("'", i + 2)
                j = n if j == -1 else j
                out.append("'" + "x" * (j - i - 1) + "'")
                i = j + 1
            elif i + 2 < n and text[i + 2] == "'":
                out.append("'x'")
                i += 3
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out), comments


def has_comment(comments, line, above=3):
    return any(comments.get(k, "").strip("/*! \t") for k in range(line - above, line + 1))


def test_lines(path, code_lines):
    """1-based line numbers that are test code: the whole file for tests/ and test support, else
    the bodies of `#[cfg(test)]` items."""
    if "/tests/" in path or "/benches/" in path or path.startswith(TEST_SUPPORT):
        return set(range(1, len(code_lines) + 1))
    lines, depth, armed, region_depth = set(), 0, False, None
    for ln, text in enumerate(code_lines, 1):
        if region_depth is not None:
            lines.add(ln)
        if re.search(r"#\[cfg\((test|any\(test\b)", text):
            armed = True
        for ch in text:
            if ch == "{":
                depth += 1
                if armed and region_depth is None:
                    region_depth, armed = depth, False
                    lines.add(ln)
            elif ch == "}":
                if region_depth is not None and depth == region_depth:
                    region_depth = None
                depth -= 1
            elif ch == ";" and armed and region_depth is None:
                armed = False
    return lines


def loop_lines(code_lines):
    """1-based line numbers inside the body of a for, while or loop block."""
    lines, stack, stmt = set(), [], ""
    for ln, text in enumerate(code_lines, 1):
        if any(stack):
            lines.add(ln)
        for ch in text:
            if ch == "{":
                stack.append(bool(re.search(r"(^|[^\w])(for|while|loop)\b", stmt)))
                stmt = ""
            elif ch == "}":
                if stack:
                    stack.pop()
                stmt = ""
            elif ch == ";":
                stmt = ""
            else:
                stmt += ch
        if any(stack):
            lines.add(ln)
        stmt += " "
    return lines


def scan_rust(path, text):
    code, comments = blank(text)
    code_lines = code.split("\n")
    tests = test_lines(path, code_lines)
    loops = loop_lines(code_lines)
    hits = []

    def hit(ln, kind, detail):
        hits.append((kind, f"{path}:{ln}", detail))

    for m in re.finditer(r"#!?\[\s*(allow|expect)\s*\(", code):
        ln = code.count("\n", 0, m.start()) + 1
        depth, j = 1, m.end()
        while j < len(code) and depth:
            depth += {"(": 1, ")": -1}.get(code[j], 0)
            j += 1
        reasoned = re.search(r'\breason\s*=\s*"x', code[m.end() : j])
        if m.group(1) == "allow":
            if not (SHARED_TEST_MODULE.search(path) and code[m.start() + 1] == "!" and reasoned):
                hit(ln, "allow", 'write #[expect(lint, reason = "...")]: it fails once the lint stops firing')
            continue
        if not reasoned:
            hit(ln, "expect-reason", 'add reason = "..." saying why the lint is wrong here')
    for m in re.finditer(r"#\[\s*ignore\s*\]", code):
        hit(code.count("\n", 0, m.start()) + 1, "ignore-reason", 'write #[ignore = "why it does not run by default"]')
    for m in re.finditer(r"\bunsafe\b", code):
        ln = code.count("\n", 0, m.start()) + 1
        if not any("SAFETY:" in comments.get(k, "") for k in range(ln - 3, ln + 1)):
            hit(ln, "unsafe-safety", "add a // SAFETY: comment that argues why it is sound")
    for m in re.finditer(r"\bsleep(_until)?\s*\(", code):
        ln = code.count("\n", 0, m.start()) + 1
        if ln in tests and ln not in loops and not has_comment(comments, ln):
            hit(ln, "test-sleep", "poll for the condition with a bound, or say in a comment why a fixed wait is right")
    for ln, comment in comments.items():
        if MARKER.search(comment) and not TRACKED.search(comment):
            hit(ln, "todo-untracked", "name where it is tracked: TODO(#12), TODO(name) or a URL")
    return hits


def scan_shell(path, text):
    hits = []
    for ln, line in enumerate(text.split("\n"), 1):
        m = re.search(r"#\s*shellcheck\s+disable=\S+(.*)", line)
        if m and not re.search(r"#\s*\S", m.group(1)):
            hits.append(("shellcheck-reason", f"{path}:{ln}", "say why after a second #"))
    return hits


def check_cov_exclusions(root, cap):
    path = os.path.join(root, "scripts/coverage-exclusions.tsv")
    hits, rows = [], 0
    if not os.path.exists(path):
        return hits, rows
    with open(path, encoding="utf-8") as f:
        for ln, line in enumerate(f, 1):
            line = line.rstrip("\n")
            if not line.strip() or line.startswith("#"):
                continue
            rows += 1
            cols = line.split("\t")
            if len(cols) != 4 or not cols[1].strip() or len(cols[3].strip()) < 10:
                hits.append(("coverage-exclusion-reason", f"scripts/coverage-exclusions.tsv:{ln}",
                             "a row is: file<TAB>enclosing fn<TAB>line text<TAB>reason "
                             "(the reason at least 10 characters)"))
    if rows > cap:
        hits.append(("coverage-exclusion-cap", "scripts/coverage-exclusions.tsv",
                     f"{rows} rows, over the cap of {cap}: cover the lines instead"))
    return hits, rows


def check_mutants_exclusions(root, cap):
    path = os.path.join(root, ".cargo/mutants.toml")
    hits, entries = [], 0
    if not os.path.exists(path):
        return hits, entries
    lines = open(path, encoding="utf-8").read().split("\n")
    in_list = False
    for ln, line in enumerate(lines, 1):
        s = line.strip()
        if re.match(r"(exclude_re|exclude_globs)\s*=\s*\[", s):
            in_list = not s.endswith("]")
            if s.endswith("]") and re.search(r"\[\s*\S", s):
                hits.append(("mutants-exclusion-reason", f".cargo/mutants.toml:{ln}",
                             "put one entry per line, each under a comment that says why"))
            continue
        if in_list:
            if s.startswith("]"):
                in_list = False
            elif s and not s.startswith("#"):
                entries += 1
                if not lines[ln - 2].strip().startswith("#"):
                    hits.append(("mutants-exclusion-reason", f".cargo/mutants.toml:{ln}",
                                 "add a comment above the entry: why no test can tell this mutant from the code"))
    if entries > cap:
        hits.append(("mutants-exclusion-cap", ".cargo/mutants.toml",
                     f"{entries} entries, over the cap of {cap}: kill the mutants with tests instead"))
    return hits, entries


def check_gitleaksignore(root):
    path = os.path.join(root, ".gitleaksignore")
    if not os.path.exists(path):
        return []
    lines = open(path, encoding="utf-8").read().split("\n")
    return [("gitleaks-reason", f".gitleaksignore:{ln}", "put a comment above the fingerprint: why it is no secret")
            for ln, line in enumerate(lines, 1)
            if line.strip() and not line.startswith("#") and (ln < 2 or not lines[ln - 2].startswith("#"))]


def check_deny(root):
    path = os.path.join(root, "deny.toml")
    if not os.path.exists(path):
        return []
    cfg = tomllib.load(open(path, "rb"))
    hits = []
    for entry in cfg.get("advisories", {}).get("ignore", []):
        if not isinstance(entry, dict) or not str(entry.get("reason", "")).strip():
            hits.append(("deny-reason", "deny.toml", f"advisory ignore {entry!r}: write {{ id = ..., reason = \"...\" }}"))
    return hits


def check_nextest(root):
    path = os.path.join(root, ".config/nextest.toml")
    if not os.path.exists(path):
        return [("nextest-retries", ".config/nextest.toml", "missing: the gates need retries = 0")]
    cfg = tomllib.load(open(path, "rb"))
    hits = []
    for name, profile in cfg.get("profile", {}).items():
        retries = profile.get("retries", 0 if name != "default" else None)
        if retries != 0:
            hits.append(("nextest-retries", ".config/nextest.toml",
                         f"profile {name}: retries must be 0 (a retried test hides a flake)"))
    return hits


def check_modes(root):
    """A tracked script with a shebang must be executable in git: with core.fileMode off (WSL), a
    working tree can run a script that a CI checkout cannot."""
    staged = subprocess.run(["git", "-C", root, "ls-files", "-s", "-z"], capture_output=True, check=True).stdout
    hits = []
    for entry in staged.decode().split("\0"):
        if not entry:
            continue
        meta, path = entry.split("\t", 1)
        full = os.path.join(root, path)
        if meta.startswith("100644") and os.path.isfile(full):
            with open(full, "rb") as f:
                if f.read(2) == b"#!":
                    hits.append(("script-mode", path, "a script with a shebang is 644 in git: git update-index --chmod=+x"))
    return hits


def scan(root, cov_cap, mutants_cap):
    files = subprocess.run(["git", "-C", root, "ls-files", "-z"], capture_output=True, check=True).stdout
    hits = check_modes(root)
    for path in files.decode().split("\0"):
        full = os.path.join(root, path)
        if not path or not os.path.isfile(full):
            continue
        if path.endswith(".rs"):
            hits += scan_rust(path, open(full, encoding="utf-8").read())
        elif path.endswith(".sh"):
            hits += scan_shell(path, open(full, encoding="utf-8").read())
    cov_hits, cov_rows = check_cov_exclusions(root, cov_cap)
    mut_hits, mut_entries = check_mutants_exclusions(root, mutants_cap)
    hits += cov_hits + mut_hits + check_deny(root) + check_nextest(root) + check_gitleaksignore(root)
    return hits, cov_rows, mut_entries


def main(argv):
    args = list(argv)
    cov_cap = mutants_cap = 0
    if "--cov-cap" in args:
        k = args.index("--cov-cap")
        cov_cap = int(args[k + 1])
        del args[k : k + 2]
    if "--mutants-cap" in args:
        k = args.index("--mutants-cap")
        mutants_cap = int(args[k + 1])
        del args[k : k + 2]
    root = args[0] if args else "."
    hits, cov_rows, mut_entries = scan(root, cov_cap, mutants_cap)
    for kind, where, detail in hits:
        print(f"{kind}\t{where}\t{detail}")
    print(f"reasons: coverage exclusions {cov_rows}/{cov_cap}, mutants exclusions {mut_entries}/{mutants_cap}, "
          f"{len(hits)} site(s) without a reason")
    return 1 if hits else 0


BAD_RUST = {
    "allow": "#[allow(dead_code)]\nfn a() {}\n",
    "allow-inner": "#![allow(clippy::pedantic)]\n",
    "expect-reason": "#[expect(dead_code)]\nfn a() {}\n",
    "expect-empty-reason": '#[expect(dead_code, reason = "")]\nfn a() {}\n',
    "ignore": "#[test]\n#[ignore]\nfn t() {}\n",
    "unsafe": "fn a() {\n    unsafe { b() }\n}\n",
    "todo": "// TODO make this faster\nfn a() {}\n",
    "sleep-cfg-test": "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        std::thread::sleep(D);\n    }\n}\n",
}
GOOD_RUST = {
    "expect": '#[expect(dead_code, reason = "kept for the next flow")]\nfn a() {}\n',
    "expect-multiline": '#[expect(\n    clippy::too_many_lines,\n    reason = "one match over every event"\n)]\nfn a() {}\n',
    "ignore": '#[test]\n#[ignore = "spends usage"]\nfn t() {}\n',
    "allow-in-string": 'fn a() { let s = "#[allow(x)]"; let t = r#"#[ignore]"#; }\n',
    "allow-in-comment": "// #[allow(dead_code)] is banned\nfn a() {}\n",
    "unsafe-safety": "fn a() {\n    // SAFETY: b has no preconditions\n    unsafe { b() }\n}\n",
    "todo": "// TODO(#12): make this faster\n// FIXME(tijs) later\n// HACK see https://example.org/x\n",
    "sleep-prod": "fn a() {\n    std::thread::sleep(D);\n}\n",
    "sleep-in-loop": "#[cfg(test)]\nmod tests {\n    fn t() {\n        for _ in 0..9 {\n            if ok() { return; }\n            sleep(D).await;\n        }\n    }\n}\n",
    "sleep-commented": "#[cfg(test)]\nmod tests {\n    fn t() {\n        // the sampler reads once a second\n        sleep(D);\n    }\n}\n",
    "lifetime-and-char": "fn a<'a>(x: &'a str) -> char { let _ = '\"'; '\\'' }\n#[allow(x)]\n",
}
SHARED_ALLOW = ('#![allow(dead_code, reason = "each test binary uses part of it")]\n', "#![allow(dead_code)]\n")
BAD_TEST_FILE = ("crates/x/tests/t.rs", "#[test]\nfn t() {\n    std::thread::sleep(D);\n}\n")


def self_test():
    failures = []
    for name, text in BAD_RUST.items():
        if not scan_rust("crates/x/src/lib.rs", text):
            failures.append(f"bad fixture {name} was not flagged")
    for name, text in GOOD_RUST.items():
        kinds = [h[0] for h in scan_rust("crates/x/src/lib.rs", text)]
        want = ["allow"] if name == "lifetime-and-char" else []
        if kinds != want:
            failures.append(f"good fixture {name} gave {kinds}, wanted {want}")
    if [h[0] for h in scan_rust(*BAD_TEST_FILE)] != ["test-sleep"]:
        failures.append("a sleep in a tests/ file was not flagged")
    if scan_rust("crates/x/tests/common/mod.rs", SHARED_ALLOW[0]):
        failures.append("a reasoned inner allow in a shared test module was flagged")
    if not scan_rust("crates/x/tests/common/mod.rs", SHARED_ALLOW[1]) or not scan_rust("crates/x/src/lib.rs", SHARED_ALLOW[0]):
        failures.append("an unreasoned shared allow, or a reasoned allow outside tests/common, was not flagged")
    if not scan_shell("a.sh", "# shellcheck disable=SC2086\n"):
        failures.append("a shellcheck disable without a reason was not flagged")
    if scan_shell("a.sh", "# shellcheck disable=SC2086 # word splitting is wanted\n"):
        failures.append("a shellcheck disable with a reason was flagged")
    with tempfile.TemporaryDirectory() as root:
        os.makedirs(os.path.join(root, "scripts"))
        os.makedirs(os.path.join(root, ".cargo"))
        os.makedirs(os.path.join(root, ".config"))
        with open(os.path.join(root, "scripts/coverage-exclusions.tsv"), "w") as f:
            f.write("# file\tfn\tline\treason\na.rs\tmain\tx();\tthe main glue of the binary\n"
                    "b.rs\tmain\ty();\t\nc.rs\tz();\ta row of the old shape, with no fn\n")
        hits, rows = check_cov_exclusions(root, 1)
        if rows != 3 or sorted(h[0] for h in hits) != [
                "coverage-exclusion-cap", "coverage-exclusion-reason", "coverage-exclusion-reason"]:
            failures.append(f"coverage exclusions: rows {rows}, hits {hits}")
        with open(os.path.join(root, ".cargo/mutants.toml"), "w") as f:
            f.write('exclude_re = [\n    # a log line only\n    "a::log",\n    "b::c",\n]\n')
        hits, entries = check_mutants_exclusions(root, 1)
        if entries != 2 or sorted(h[0] for h in hits) != ["mutants-exclusion-cap", "mutants-exclusion-reason"]:
            failures.append(f"mutants exclusions: entries {entries}, hits {hits}")
        with open(os.path.join(root, "deny.toml"), "w") as f:
            f.write('[advisories]\nignore = ["RUSTSEC-0000-0000", { id = "RUSTSEC-0000-0001", reason = "x" }]\n')
        if len(check_deny(root)) != 1:
            failures.append("a deny ignore without a reason was not flagged once")
        with open(os.path.join(root, ".config/nextest.toml"), "w") as f:
            f.write("[profile.default]\nretries = 0\n[profile.ci]\nretries = 2\n")
        with open(os.path.join(root, ".gitleaksignore"), "w") as f:
            f.write("# a test fixture, not a key\nabc:a.rs:private-key:1\n\ndef:b.rs:private-key:2\n")
        if [h[1] for h in check_gitleaksignore(root)] != [".gitleaksignore:4"]:
            failures.append(f"gitleaksignore: got {check_gitleaksignore(root)}")
        if [h[2].split(":")[0] for h in check_nextest(root)] != ["profile ci"]:
            failures.append("a nextest profile with retries was not flagged")
    with tempfile.TemporaryDirectory() as root:
        subprocess.run(["git", "-C", root, "init", "-q"], check=True)
        for name in ("a.sh", "b.sh"):
            open(os.path.join(root, name), "w").write("#!/bin/sh\n")
        subprocess.run(["git", "-C", root, "add", "a.sh", "b.sh"], check=True)
        subprocess.run(["git", "-C", root, "update-index", "--chmod=+x", "b.sh"], check=True)
        if [h[1] for h in check_modes(root)] != ["a.sh"]:
            failures.append(f"script modes: got {check_modes(root)}")
    for f in failures:
        print(f"reasons self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("reasons self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
