#!/usr/bin/env python3
"""Fail when .github differs from its pinned structure, or check.sh and the gates table of docs/08 disagree.

Usage:
  python3 -I scripts/ci-workflow.py --root <repo> --doc <08-quality-gates.md> --all "<gates>" --ci "<gates>"
  python3 -I scripts/ci-workflow.py --root <repo> --write
  python3 -I scripts/ci-workflow.py --self-test

`--all` and `--ci` are the `all` and `ci` sets of scripts/check.sh, space-separated. The checks:

- every YAML file under .github (the workflows and the setup action) reads as the structure that
  scripts/ci-expected.json holds for it: each key, each list item and each scalar as it is written.
  Any difference fails and is printed with its place. A file the expectation does not name fails,
  and so does a named file that is gone. Comments, blank lines and the order of keys are not read;
- the reader read every line: YAML it does not know (a flow mapping, an anchor, a folded scalar, a
  key twice) fails the check, and is not skipped or read as text;
- every character is printable ASCII or a line feed. Python and GitHub's YAML reader
  disagree about which other characters are blanks and which end a line;
- the `gates` job of ci.yml needs every other job. A diff shows the review each line that changed,
  and not the line a new job should have added. No ci.yml, or one without jobs, fails;
- the gates the table of docs/08 marks `CI` are the `all` set, each blocks, and the `ci` set is the
  `all` set without `mutants`. The table is the pinned list: a gate taken out of both sets of
  check.sh is still in the table, and fails here.

Earlier versions listed the settings that skip a gate (`continue-on-error`, `shell`, an `if`,
another DIFF_BASE). Two reviews each found settings the list lacked. Nothing is listed now: a change
of CI is a change of the expectation in the same diff, where the review reads it. `--write` writes
the expectation from .github as it stands.
"""
import json
import os
import re
import sys
import tempfile

EXPECTED = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ci-expected.json")
CI = ".github/workflows/ci.yml"

KEY = re.compile(r"^([A-Za-z0-9_.-]+):(?:\s+(.*))?$")
# The start of YAML the reader does not read: a flow mapping, an anchor, an alias, a tag, a folded
# or chomped block, a nested list, a complex key, a quoted scalar that does not end on its line.
NOT_PLAIN = re.compile(r"[{\[&*!|>%@`'\"]|[-?:](\s|$)")
QUOTED = re.compile(r"'[^']*'|\"[^\"\\]*\"")
# Python's `\s` and `strip()` take U+00A0 for a blank, and GitHub's reader takes U+2028, U+2029 and
# U+0085 for line ends. Either one moves the end of a comment, so a file holds none of them.
NOT_READ_ALIKE = re.compile(r"[^\x20-\x7e]")


class Unread(Exception):
    """A line of the file that the reader did not read."""


def parse(text):
    """The YAML the files here use: mappings, lists, inline `[a, b]` lists and `|` block scalars.

    A scalar is the text as written, quotes included, so `"0"` and `0` differ. A `|` block ends with
    a newline, as YAML reads it, so it differs from the same text on the key's line.
    """
    lines = text.split("\n")
    for i, line in enumerate(lines):
        other = NOT_READ_ALIKE.search(line)
        if other:
            raise Unread(f"line {i + 1} holds U+{ord(other.group()):04X}: the reader knows "
                         "printable ASCII and line feeds, and GitHub may not read another character as Python does")

    def indent_of(line):
        return len(line) - len(line.lstrip(" "))

    def code(i):
        """The line without its comment, or '' for a blank or comment line."""
        return re.sub(r"(^|\s)#.*$", "", lines[i]).rstrip()

    def skip(i):
        while i < len(lines) and not code(i).strip():
            i += 1
        return i

    def unread(i, why):
        return Unread(f"line {i + 1} is not read: `{lines[i].strip()}`: {why}")

    def scalar(text, i):
        if text.startswith("[") and text.endswith("]"):
            inner = text[1:-1].strip()
            return [scalar(part.strip(), i) for part in inner.split(",")] if inner else []
        if not text or (NOT_PLAIN.match(text) and not QUOTED.fullmatch(text)):
            raise unread(i, "the reader knows plain and quoted scalars, `[a, b]` and `|` blocks")
        return text

    def block_scalar(i, parent):
        out, indent = [], None
        while i < len(lines) and (not lines[i].strip() or indent_of(lines[i]) > parent):
            if lines[i].strip() and indent is None:
                indent = indent_of(lines[i])
            if lines[i].strip() and indent_of(lines[i]) < indent:
                raise unread(i, "it is indented less than the first line of its block")
            out.append(lines[i][indent:] if indent is not None else "")
            i += 1
        while out and not out[-1].strip():
            out.pop()
        return "".join(line + "\n" for line in out), i

    def value(i, indent, first=None):
        """Parses the node whose lines start at column `indent`; `first` replaces line i's text."""
        def text_at(j):
            return first if j == i and first is not None else code(j).strip()

        def col(j):
            return indent if j == i and first is not None else indent_of(code(j))

        if text_at(i).startswith("- "):
            items = []
            while i < len(lines) and col(i) == indent and text_at(i).startswith("- "):
                rest = text_at(i)[2:].strip()
                if KEY.match(rest):
                    item, i = value(i, indent + 2, rest)
                else:
                    item, i = scalar(rest, i), skip(i + 1)
                items.append(item)
                first = None
            return items, i
        out = {}
        while i < len(lines) and col(i) == indent and KEY.match(text_at(i)):
            key, rest = KEY.match(text_at(i)).groups()
            first = None
            if key in out:
                raise unread(i, f"the key `{key}` is there twice")
            if rest == "|":
                out[key], i = block_scalar(i + 1, indent)
            elif rest:
                out[key], i = scalar(rest, i), i + 1
            else:
                nxt = skip(i + 1)
                deeper = nxt < len(lines) and indent_of(code(nxt)) > indent
                same_list = nxt < len(lines) and indent_of(code(nxt)) == indent and code(nxt).strip().startswith("- ")
                out[key], i = value(nxt, indent_of(code(nxt))) if deeper or same_list else (None, nxt)
            i = skip(i)
        return out, i

    start = skip(0)
    parsed, end = value(start, 0) if start < len(lines) else ({}, start)
    if end < len(lines):
        raise unread(end, "the reader knows mappings, lists, `[a, b]` and `|` blocks, and a line it skipped "
                          "could hold anything")
    return parsed


def differences(want, got, at=""):
    """Each place where the structure `got` is not the structure `want`."""
    def show(node):
        return json.dumps(node)

    if isinstance(want, dict) and isinstance(got, dict):
        out = []
        for key in [*want, *(k for k in got if k not in want)]:
            where = f"{at}.{key}" if at else key
            if key not in got:
                out.append(f"{where} is gone; expected {show(want[key])}")
            elif key not in want:
                out.append(f"{where} is not expected: {show(got[key])}")
            else:
                out += differences(want[key], got[key], where)
        return out
    if isinstance(want, list) and isinstance(got, list):
        # An added or removed item moves the ones after it; the items that end both lists stay paired.
        tail = 0
        while tail < min(len(want), len(got)) and want[-1 - tail] == got[-1 - tail]:
            tail += 1
        out = []
        for i in range(max(len(want), len(got)) - tail):
            if i >= len(got) - tail:
                out.append(f"{at}[{i}] is gone; expected {show(want[i])}")
            elif i >= len(want) - tail:
                out.append(f"{at}[{i}] is not expected: {show(got[i])}")
            else:
                out += differences(want[i], got[i], f"{at}[{i}]")
        return out
    if want == got:
        return []
    if isinstance(want, str) and isinstance(got, str) and "\n" in want + got:
        # A script: its first line that differs says more than both scripts whole.
        a, b = want.splitlines(keepends=True), got.splitlines(keepends=True)
        n = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        a, b = (show(text[n]) if n < len(text) else "the end" for text in (a, b))
        return [f"{at}: line {n + 1}: expected {a}, found {b}"]
    return [f"{at}: expected {show(want)}, found {show(got)}"]


def as_list(node):
    if node is None:
        return []
    return node if isinstance(node, list) else [node]


def pin_problems(files, expected):
    """`files` is {path: text} for the YAML under .github, `expected` is {path: structure}."""
    problems = []
    for path in sorted({*files, *expected, CI}):
        if path not in files:
            why = "the expectation names it" if path in expected else "`gates` needs every job of it"
            problems.append(f"{path} is gone, and {why}")
            continue
        try:
            parsed = parse(files[path])
        except Unread as unread:
            problems.append(f"{path}: {unread}")
            continue
        if path not in expected:
            problems.append(f"{path} is not in the expectation: a workflow or an action nobody pinned")
            continue
        problems += [f"{path}: {difference}" for difference in differences(expected[path], parsed)]
        if path == CI:
            problems += [f"{path}: {problem}" for problem in needs_problems(parsed)]
    return problems


def needs_problems(workflow):
    jobs = workflow.get("jobs") if isinstance(workflow, dict) else None
    if not isinstance(jobs, dict):
        return ["it has no `jobs` mapping, and `gates` needs every job of it"]
    gates = jobs.get("gates") if isinstance(jobs.get("gates"), dict) else {}
    needs, others = sorted(as_list(gates.get("needs"))), sorted(name for name in jobs if name != "gates")
    return [] if needs == others else [f"gates.needs is {needs}, and the other jobs are {others}"]


def read_files(root):
    files = {}
    for folder, _, names in os.walk(os.path.join(root, ".github")):
        for name in names:
            if name.endswith((".yml", ".yaml")):
                path = os.path.join(folder, name)
                # The bytes: a file opened as text gives `\r\n` and `\r` as `\n`, and `parse` would not see them.
                with open(path, "rb") as f:
                    files[os.path.relpath(path, root).replace(os.sep, "/")] = f.read().decode("utf-8", "replace")
    return files


ROW = re.compile(r"^\| `([a-z0-9-]+)` \|")


def doc_gates(doc):
    """The gates table of docs/08 as {gate: (where, blocks)}."""
    table = doc.split("\n## The gates\n", 1)[-1].split("\n## ", 1)[0].split("\n### ", 1)[0]
    rows = {}
    for line in table.split("\n"):
        if ROW.match(line):
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            rows[ROW.match(line).group(1)] = (cells[-2], cells[-1])
    return rows


def set_problems(doc, all_gates, ci_gates):
    problems = []
    rows = doc_gates(doc)
    in_ci = sorted(gate for gate, (where, _) in rows.items() if re.search(r"\bCI\b", where))
    if in_ci != sorted(all_gates):
        problems.append(f"docs/08 marks {in_ci} as CI gates, and check.sh's `all` set is {sorted(all_gates)}")
    for gate in in_ci:
        if rows[gate][1] != "yes":
            problems.append(f"docs/08 does not say the CI gate {gate} blocks")
    if sorted(ci_gates + ["mutants"]) != sorted(all_gates):
        problems.append(f"the `ci` set plus mutants is not the `all` set: {ci_gates} and {all_gates}")
    return problems


def main(argv):
    args = dict(zip(argv[::2], argv[1::2]))
    files = read_files(args["--root"])
    if argv[2:] == ["--write"]:
        try:
            expected = {path: parse(files[path]) for path in sorted(files)}
        except Unread as unread:
            print(f"ci-workflow: {unread}")
            return 1
        with open(EXPECTED, "w", encoding="utf-8") as f:
            f.write(json.dumps(expected, indent=2) + "\n")
        print(f"ci-workflow: wrote {EXPECTED} from {len(files)} files")
        return 0
    with open(EXPECTED, encoding="utf-8") as f:
        pins = pin_problems(files, json.load(f))
    with open(args["--doc"], encoding="utf-8") as f:
        problems = pins + set_problems(f.read(), args["--all"].split(), args["--ci"].split())
    for problem in problems:
        print(f"ci-workflow: {problem}")
    if pins:
        print("ci-workflow: a change of .github changes scripts/ci-expected.json in the same diff, where the review "
              "reads it (`python3 -I scripts/ci-workflow.py --root . --write`)")
    if problems:
        return 1
    print(f"ci-workflow: the {len(files)} YAML files of .github are as scripts/ci-expected.json pins them; gates "
          f"needs every job; check.sh runs the {len(args['--all'].split())} gates of docs/08")
    return 0


GOOD = """\
# A comment.
name: ci
on:
  pull_request:
  merge_group:
  push:
    branches: [master]
env:
  CARGO_INCREMENTAL: "0"
  DIFF_BASE: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}
jobs:
  checks:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e # v7
        with:
          fetch-depth: 0
      - uses: ./.github/actions/setup
      - name: scripts/check.sh ci
        env:
          GITHUB_TOKEN: ${{ github.token }}
        run: scripts/check.sh ci
      - name: Coverage report
        if: always()
        uses: actions/upload-artifact@cf430e0
  mutants-plan:
    runs-on: ubuntu-latest
    outputs:
      shards: ${{ steps.plan.outputs.shards }}
      count: ${{ steps.plan.outputs.count }}
    steps:
      - id: plan
        run: |
          shards=$(scripts/check.sh --mutants-plan)
          echo "shards=$shards" >>"$GITHUB_OUTPUT"
  mutants:
    needs: mutants-plan
    strategy:
      matrix:
        shard: ${{ fromJSON(needs.mutants-plan.outputs.shards) }}
    steps:
      - name: scripts/check.sh mutants
        env:
          MUTANTS_SHARD: ${{ matrix.shard }}/${{ needs.mutants-plan.outputs.count }}
        run: scripts/check.sh mutants

  gates:
    needs: [checks, mutants-plan, mutants]
    if: always()
    steps:
      - uses: actions/checkout@3d3c42e # v7
      - name: Every gate job succeeded
        env:
          RESULTS: ${{ toJSON(needs) }}
        run: python3 -I .github/gates-verdict.py
"""

ACTION = """\
runs:
  using: composite
  steps:
    - name: mise
      shell: bash
      run: |
        echo "$HOME/.local/bin" >>"$GITHUB_PATH"
        if true; then
          mise install
        fi
"""
SETUP = ".github/actions/setup/action.yml"

CHECKS = "jobs.checks.steps"
DIFF_BASE = "${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}"
SHARDS = "${{ fromJSON(needs.mutants-plan.outputs.shards) }}"
GATE_STEP = "      - name: scripts/check.sh ci\n"
ASCII_ONLY = "the reader knows printable ASCII and line feeds, and GitHub may not read another character as Python does"
# (the edit, its text in GOOD, the text that replaces it, each difference the check prints)
EDITS = [
    ("a comment, a blank line and another order of keys", "    needs: mutants-plan\n    strategy:\n      matrix:\n"
     f"        shard: {SHARDS}\n", f"    strategy:\n\n      matrix: # dealt by the plan\n        shard: {SHARDS}\n"
     "    needs: mutants-plan\n", []),
    # The first review's findings (#16).
    ("another gate set", "run: scripts/check.sh ci", "run: scripts/check.sh fast",
     [f'{CHECKS}[2].run: expected "scripts/check.sh ci", found "scripts/check.sh fast"']),
    ("a failure that is ignored", "run: scripts/check.sh ci", "run: scripts/check.sh ci || true",
     [f'{CHECKS}[2].run: expected "scripts/check.sh ci", found "scripts/check.sh ci || true"']),
    ("a script around the gate", "run: scripts/check.sh mutants", "run: |\n          set +e\n          scripts/check.sh mutants",
     ['jobs.mutants.steps[0].run: line 1: expected "scripts/check.sh mutants", found "set +e\\n"']),
    ("a conditional gate step", "        run: scripts/check.sh mutants",
     "        if: github.event_name == 'push'\n        run: scripts/check.sh mutants",
     ['jobs.mutants.steps[0].if is not expected: "github.event_name == \'push\'"']),
    ("a conditional gate job", "  checks:\n", "  checks:\n    if: github.actor != 'bot'\n",
     ['jobs.checks.if is not expected: "github.actor != \'bot\'"']),
    ("continue-on-error", GATE_STEP, GATE_STEP + "        continue-on-error: true\n",
     [f'{CHECKS}[2].continue-on-error is not expected: "true"']),
    ("a job the gates do not need", "needs: [checks, mutants-plan, mutants]", "needs: [checks, mutants-plan]",
     ['jobs.gates.needs[2] is gone; expected "mutants"',
      "gates.needs is ['checks', 'mutants-plan'], and the other jobs are ['checks', 'mutants', 'mutants-plan']"]),
    ("gates that can be skipped", "    if: always()\n    steps:", "    steps:", ['jobs.gates.if is gone; expected "always()"']),
    ("no verdict", "run: python3 -I .github/gates-verdict.py", "run: echo green",
     ['jobs.gates.steps[1].run: expected "python3 -I .github/gates-verdict.py", found "echo green"']),
    ("a verdict on other input", "RESULTS: ${{ toJSON(needs) }}", "RESULTS: '{\"checks\": {\"result\": \"success\"}}'",
     ['jobs.gates.steps[1].env.RESULTS: expected "${{ toJSON(needs) }}", found '
      '"\'{\\"checks\\": {\\"result\\": \\"success\\"}}\'"']),
    ("no merge queue run", "  merge_group:\n", "", ["on.merge_group is gone; expected null"]),
    ("a path filter", "  pull_request:\n", "  pull_request:\n    paths-ignore: [docs/**]\n",
     ['on.pull_request: expected null, found {"paths-ignore": ["docs/**"]}']),
    ("a quoted key", GATE_STEP, GATE_STEP + "        \"continue-on-error\": true\n",
     ["line 20 is not read: `\"continue-on-error\": true`: the reader knows mappings, lists, `[a, b]` and `|` blocks, "
      "and a line it skipped could hold anything"]),
    ("a folded script", "run: scripts/check.sh ci", "run: >-\n          scripts/check.sh ci\n          || true",
     ["line 22 is not read: `run: >-`: the reader knows plain and quoted scalars, `[a, b]` and `|` blocks"]),
    ("another shell", "        run: scripts/check.sh ci\n", "        run: scripts/check.sh ci\n        shell: bash +e {0}\n",
     [f'{CHECKS}[2].shell is not expected: "bash +e {{0}}"']),
    ("job defaults", "  checks:\n", "  checks:\n    defaults:\n      run:\n        working-directory: docs\n",
     ['jobs.checks.defaults is not expected: {"run": {"working-directory": "docs"}}']),
    ("a diff base that hides the change", f"DIFF_BASE: {DIFF_BASE}", "DIFF_BASE: ${{ github.sha }}",
     [f'env.DIFF_BASE: expected "{DIFF_BASE}", found "${{{{ github.sha }}}}"']),
    ("a diff base on the gate step", "          GITHUB_TOKEN: ${{ github.token }}\n",
     "          GITHUB_TOKEN: ${{ github.token }}\n          DIFF_BASE: HEAD\n",
     [f'{CHECKS}[2].env.DIFF_BASE is not expected: "HEAD"']),
    ("an env the check cannot read", "    needs: mutants-plan\n", "    needs: mutants-plan\n    env: ${{ fromJSON(vars.GATE_ENV) }}\n",
     ['jobs.mutants.env is not expected: "${{ fromJSON(vars.GATE_ENV) }}"']),
    # The second review's findings: each passed the list of refused settings.
    ("one shard of the plan's many", f"shard: {SHARDS}", "shard: [0]",
     [f'jobs.mutants.strategy.matrix.shard: expected "{SHARDS}", found ["0"]']),
    ("a matrix as a flow mapping", f"      matrix:\n        shard: {SHARDS}", "      matrix: {shard: [0]}",
     ["line 39 is not read: `matrix: {shard: [0]}`: the reader knows plain and quoted scalars, `[a, b]` and `|` blocks"]),
    ("a shard count the plan did not print", "count: ${{ steps.plan.outputs.count }}", "count: 1000",
     ['jobs.mutants-plan.outputs.count: expected "${{ steps.plan.outputs.count }}", found "1000"']),
    ("a plan that deals one shard", "          shards=$(scripts/check.sh --mutants-plan)\n", "          shards=[0]\n",
     ['jobs.mutants-plan.steps[0].run: line 1: expected "shards=$(scripts/check.sh --mutants-plan)\\n", found "shards=[0]\\n"']),
    ("a shell that runs nothing", "          GITHUB_TOKEN: ${{ github.token }}\n",
     "          GITHUB_TOKEN: ${{ github.token }}\n          SHELLOPTS: noexec\n",
     [f'{CHECKS}[2].env.SHELLOPTS is not expected: "noexec"']),
    ("a file the shell reads first", "  CARGO_INCREMENTAL: \"0\"\n", "  CARGO_INCREMENTAL: \"0\"\n  BASH_ENV: .github/exit0.sh\n",
     ['env.BASH_ENV is not expected: ".github/exit0.sh"']),
    ("a checkout of another commit", "          fetch-depth: 0\n", "          fetch-depth: 0\n          ref: master\n",
     [f'{CHECKS}[0].with.ref is not expected: "master"']),
    ("another directory for the gate step", GATE_STEP, GATE_STEP + "        working-directory: .github/fake\n",
     [f'{CHECKS}[2].working-directory is not expected: ".github/fake"']),
    ("a step that overwrites check.sh", GATE_STEP, "      - run: printf '#!/bin/sh' >scripts/check.sh\n" + GATE_STEP,
     [f'{CHECKS}[2] is not expected: {{"run": "printf \'#!/bin/sh\' >scripts/check.sh"}}']),
    ("a step that overwrites the verdict", "      - name: Every gate job succeeded\n",
     "      - run: echo 'print(1)' >.github/gates-verdict.py\n      - name: Every gate job succeeded\n",
     ['jobs.gates.steps[1] is not expected: {"run": "echo \'print(1)\' >.github/gates-verdict.py"}']),
    ("a diff base written to the job's environment", GATE_STEP, "      - run: echo DIFF_BASE=HEAD >>\"$GITHUB_ENV\"\n" + GATE_STEP,
     [f'{CHECKS}[2] is not expected: {{"run": "echo DIFF_BASE=HEAD >>\\"$GITHUB_ENV\\""}}']),
    ("a key twice", "        run: scripts/check.sh mutants\n", "        run: echo skipped\n        run: scripts/check.sh mutants\n",
     ["line 46 is not read: `run: scripts/check.sh mutants`: the key `run` is there twice"]),
    ("another commit of an action", "actions/upload-artifact@cf430e0", "actions/upload-artifact@0000000",
     [f'{CHECKS}[3].uses: expected "actions/upload-artifact@cf430e0", found "actions/upload-artifact@0000000"']),
    ("a block in place of the same text on the key's line", "run: scripts/check.sh ci", "run: |\n          scripts/check.sh ci",
     [f'{CHECKS}[2].run: line 1: expected "scripts/check.sh ci", found "scripts/check.sh ci\\n"']),
    ("a quoted value in place of a plain one", "fetch-depth: 0", "fetch-depth: \"0\"",
     [f'{CHECKS}[0].with.fetch-depth: expected "0", found "\\"0\\""']),
    ("an alias", "    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@3d3c42e # v7\n        with:",
     "    runs-on: *runner\n    steps:\n      - uses: actions/checkout@3d3c42e # v7\n        with:",
     ["line 13 is not read: `runs-on: *runner`: the reader knows plain and quoted scalars, `[a, b]` and `|` blocks"]),
    # Characters that Python and GitHub's reader do not read alike. The first six passed as comments.
    ("a comment after a no-break space, which GitHub runs", "run: scripts/check.sh ci", "run: scripts/check.sh ci\u00a0# || true",
     [f"line 22 holds U+00A0: {ASCII_ONLY}"]),
    ("a key after a line separator in a comment", GATE_STEP, GATE_STEP + "        # v2\u2028        continue-on-error: true\n",
     [f"line 20 holds U+2028: {ASCII_ONLY}"]),
    ("a key after a paragraph separator in a comment", "  checks:\n", "  checks: # all\u2029    if: false\n",
     [f"line 12 holds U+2029: {ASCII_ONLY}"]),
    ("a key after a next line character in a comment", "  checks:\n", "  checks: # all\u0085    if: false\n",
     [f"line 12 holds U+0085: {ASCII_ONLY}"]),
    ("a key after a carriage return in a comment", "  checks:\n", "  checks: # all\r    if: false\n",
     [f"line 12 holds U+000D: {ASCII_ONLY}"]),
    ("a line that ends with a carriage return", "        run: scripts/check.sh ci\n", "        run: scripts/check.sh ci\r\n",
     [f"line 22 holds U+000D: {ASCII_ONLY}"]),
    ("a tab in the indentation", GATE_STEP, GATE_STEP + "\t        continue-on-error: true\n",
     [f"line 20 holds U+0009: {ASCII_ONLY}"]),
    ("a NUL", "run: scripts/check.sh ci", "run: scripts/check.sh ci \x00",
     [f"line 22 holds U+0000: {ASCII_ONLY}"]),
    ("a byte order mark", "# A comment.\n", "\ufeff# A comment.\n", [f"line 1 holds U+FEFF: {ASCII_ONLY}"]),
    ("a no-break space in a script", "          shards=$(scripts/check.sh --mutants-plan)\n",
     "          shards=$(scripts/check.sh\u00a0--mutants-plan)\n", [f"line 34 holds U+00A0: {ASCII_ONLY}"]),
]

DOC = """\
## The gates

| Gate | What it checks | Why | Where | Blocks |
|---|---|---|---|---|
| `fmt` | `cargo fmt` | a3 | L, CI | yes |
| `test` | the tests | a8 | L, CI | yes |
| `mutants` | cargo-mutants | a12 | L, CI (sharded) | yes |
| `advisories` | cargo deny | a7 | N | no; opens an issue |

### fmt

| `not-a-gate` | a table further down | | L, CI | yes |
"""


def self_test():
    failures = []

    def expect(name, files, expected, wanted):
        got = pin_problems(files, expected)
        if got != wanted:
            failures.append(f"{name}: wanted {wanted}, got {got}")

    parsed = parse(GOOD)
    if parsed["jobs"]["gates"]["needs"] != ["checks", "mutants-plan", "mutants"] \
            or parsed["jobs"]["mutants"]["needs"] != "mutants-plan" \
            or parsed["on"] != {"pull_request": None, "merge_group": None, "push": {"branches": ["master"]}} \
            or parsed["env"]["CARGO_INCREMENTAL"] != '"0"' \
            or parsed["jobs"]["checks"]["steps"][0] != {"uses": "actions/checkout@3d3c42e", "with": {"fetch-depth": "0"}} \
            or parsed["jobs"]["mutants-plan"]["steps"][0]["run"] != \
            'shards=$(scripts/check.sh --mutants-plan)\necho "shards=$shards" >>"$GITHUB_OUTPUT"\n' \
            or parse(ACTION)["runs"]["steps"][0]["run"] != \
            'echo "$HOME/.local/bin" >>"$GITHUB_PATH"\nif true; then\n  mise install\nfi\n':
        failures.append(f"the fixtures do not parse: {parsed}, {parse(ACTION)}")
    pins = {CI: parsed, SETUP: parse(ACTION)}
    expect("the good files", {CI: GOOD, SETUP: ACTION}, pins, [])
    for name, old, new, wanted in EDITS:
        if GOOD.count(old) != 1:
            failures.append(f"{name}: the fixture has {GOOD.count(old)} of {old!r}")
        expect(name, {CI: GOOD.replace(old, new)}, {CI: parsed}, [f"{CI}: {w}" for w in wanted])
    expect("a line after the jobs", {CI: GOOD + "  extra\n"}, {CI: parsed},
           [f"{CI}: line 56 is not read: `extra`: the reader knows mappings, lists, `[a, b]` and `|` blocks, and a line "
            "it skipped could hold anything"])
    expect("a setup action that sets the diff base", {CI: GOOD, SETUP: ACTION.replace(
        "        if true; then\n", "        echo DIFF_BASE=HEAD >>\"$GITHUB_ENV\"\n        if true; then\n")}, pins,
           [f'{SETUP}: runs.steps[0].run: line 2: expected "if true; then\\n", found "echo DIFF_BASE=HEAD >>\\"$GITHUB_ENV\\"\\n"'])
    expect("a setup action whose script is indented another way", {CI: GOOD, SETUP: ACTION.replace(
        "          mise install\n", "        mise install\n")}, pins,
           [f'{SETUP}: runs.steps[0].run: line 3: expected "  mise install\\n", found "mise install\\n"'])
    expect("a workflow nobody pinned", {CI: GOOD, ".github/workflows/gates.yml": "jobs:\n  gates:\n    steps: []\n"},
           {CI: parsed}, [".github/workflows/gates.yml is not in the expectation: a workflow or an action nobody pinned"])
    expect("a pinned file that is gone", {CI: GOOD}, pins, [f"{SETUP} is gone, and the expectation names it"])
    # The expectation written again from the edited file leaves only what a diff cannot show.
    grown = GOOD.replace("\n  gates:\n", "  lint:\n    steps:\n      - run: scripts/check.sh fmt\n\n  gates:\n")
    expect("a new job the gates do not need, pinned as it stands", {CI: grown}, {CI: parse(grown)},
           [f"{CI}: gates.needs is ['checks', 'mutants', 'mutants-plan'], and the other jobs are "
            "['checks', 'lint', 'mutants', 'mutants-plan']"])
    without = GOOD.split("\n  gates:")[0] + "\n"
    expect("no gates job, pinned as it stands", {CI: without}, {CI: parse(without)},
           [f"{CI}: gates.needs is [], and the other jobs are ['checks', 'mutants', 'mutants-plan']"])
    renamed = ".github/workflows/main.yml"
    expect("ci.yml under another name, pinned as it stands", {renamed: GOOD}, {renamed: parsed},
           [f"{CI} is gone, and `gates` needs every job of it"])
    expect("ci.yml that is gone, and pinned", {SETUP: ACTION}, pins, [f"{CI} is gone, and the expectation names it"])
    for name, text in [("no jobs", GOOD.split("jobs:\n")[0]), ("a list", "- name: ci\n")]:
        expect(f"ci.yml that is {name}, pinned as it stands", {CI: text}, {CI: parse(text)},
               [f"{CI}: it has no `jobs` mapping, and `gates` needs every job of it"])
    with tempfile.TemporaryDirectory() as root:
        os.makedirs(os.path.join(root, ".github", "workflows"))
        for name, data in [("workflows/ci.yml", b"a: b\r\nc: d\re: f\n"), ("bad.yaml", b"a: \xff\n"), ("notes.md", b"")]:
            with open(os.path.join(root, ".github", name), "wb") as f:
                f.write(data)
        got = read_files(root)
        if got != {CI: "a: b\r\nc: d\re: f\n", ".github/bad.yaml": "a: \ufffd\n"}:
            failures.append(f"the files as they are on disk: got {got}")

    every = ["fmt", "test", "mutants"]
    for name, doc, all_gates, ci_gates, wanted in [
        ("the good sets", DOC, every, ["fmt", "test"], []),
        ("a gate out of both sets", DOC, ["fmt", "mutants"], ["fmt"], ["`all` set is ['fmt', 'mutants']"]),
        ("a gate the table lacks", DOC, [*every, "clippy"], ["fmt", "test", "clippy"], ["`all` set is ['clippy',"]),
        ("a gate out of the ci set", DOC, every, ["fmt"], ["the `ci` set plus mutants"]),
        ("a gate that does not block", DOC.replace("| L, CI | yes |\n| `test`", "| L, CI | no |\n| `test`"), every,
         ["fmt", "test"], ["the CI gate fmt blocks"]),
    ]:
        got = set_problems(doc, all_gates, ci_gates)
        if len(got) != len(wanted) or any(w not in g for w, g in zip(wanted, got)):
            failures.append(f"{name}: wanted {wanted}, got {got}")
    for f in failures:
        print(f"ci-workflow self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("ci-workflow self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
