#!/usr/bin/env python3
"""Fail when the CI workflow, scripts/check.sh and the gates table of docs/08 disagree.

Usage:
  python3 -I scripts/ci-workflow.py --workflow <ci.yml> --doc <08-quality-gates.md> --all "<gates>" --ci "<gates>"
  python3 -I scripts/ci-workflow.py --self-test

`--all` and `--ci` are the `all` and `ci` sets of scripts/check.sh, space-separated. The checks:

- the workflow runs on `pull_request` and `merge_group`, with no branch or path filter on them;
- one step's whole script is `scripts/check.sh ci`, and one's is `scripts/check.sh mutants`; neither
  step nor its job has an `if` or a `continue-on-error`;
- the `gates` job needs every other job, runs `if: always()`, and its step runs
  `.github/gates-verdict.py` on `toJSON(needs)`;
- nothing in the workflow sets `continue-on-error`, `shell` or `defaults`;
- the workflow's `env` sets `DIFF_BASE`, and every `env` that sets `DIFF_BASE` or a `MUTANTS_*`
  variable gives it the one value EXPECTED_ENV names;
- the reader read every line: a line in YAML it does not know (a quoted key, a folded scalar) fails
  the check, and is not skipped with all the lines after it;
- the gates the table of docs/08 marks `CI` are the `all` set, each blocks, and the `ci` set is the
  `all` set without `mutants`. The table is the pinned list: a gate taken out of both sets of
  check.sh is still in the table, and fails here.
"""
import re
import sys

KEY = re.compile(r"^([A-Za-z0-9_.-]+):(?:\s+(.*))?$")

# The settings of scripts/check.sh that decide what a gate measures. Another value can pass a
# change unmeasured: DIFF_BASE: HEAD leaves no changed line, MUTANTS_SHARD: 0/1000 leaves 999 of
# every 1000 mutants untested.
EXPECTED_ENV = {
    "DIFF_BASE": "${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}",
    "MUTANTS_SHARD": "${{ matrix.shard }}/${{ needs.mutants-plan.outputs.count }}",
    "MUTANTS_IN_PLACE": "1",
}


class Unread(Exception):
    """A line of the workflow that the reader did not read."""


def scalar(text):
    text = text.strip()
    if text.startswith("[") and text.endswith("]"):
        return [scalar(part) for part in text[1:-1].split(",") if part.strip()]
    if len(text) >= 2 and text[0] == text[-1] and text[0] in "'\"":
        return text[1:-1]
    return text


def parse(text):
    """The YAML a workflow here uses: mappings, lists, inline `[a, b]` lists and `|` block scalars."""
    lines = text.split("\n")

    def indent_of(line):
        return len(line) - len(line.lstrip(" "))

    def code(i):
        """The line without its comment, or '' for a blank or comment line."""
        return re.sub(r"(^|\s)#.*$", "", lines[i]).rstrip()

    def skip(i):
        while i < len(lines) and not code(i).strip():
            i += 1
        return i

    def block_scalar(i, parent):
        out = []
        while i < len(lines) and (not lines[i].strip() or indent_of(lines[i]) > parent):
            out.append(lines[i].strip())
            i += 1
        return "\n".join(out).strip(), i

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
                    item, i = scalar(rest), skip(i + 1)
                items.append(item)
                first = None
            return items, i
        out = {}
        while i < len(lines) and col(i) == indent and KEY.match(text_at(i)):
            key, rest = KEY.match(text_at(i)).groups()
            first = None
            if rest == "|":
                out[key], i = block_scalar(i + 1, indent)
            elif rest:
                out[key], i = scalar(rest), i + 1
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
        raise Unread(f"line {end + 1} is not read: `{lines[end].strip()}`; the reader knows mappings, lists, "
                     f"`[a, b]` and `|` blocks, and a line it skipped could hold anything")
    return parsed


def read_problems(text):
    try:
        return workflow_problems(parse(text))
    except Unread as unread:
        return [str(unread)]


def values_named(node, name):
    """The value of every key `name`, at any depth."""
    if isinstance(node, dict):
        return sum((values_named(v, name) for v in node.values()), [node[name]] if name in node else [])
    if isinstance(node, list):
        return sum((values_named(v, name) for v in node), [])
    return []


def as_list(node):
    if node is None:
        return []
    return node if isinstance(node, list) else [node]


def script_of(step):
    return [line.strip() for line in str(step.get("run") or "").split("\n") if line.strip()]


def workflow_problems(workflow):
    problems = []
    on = workflow.get("on")
    on = on if isinstance(on, dict) else {}
    for event in ("pull_request", "merge_group"):
        if event not in on:
            problems.append(f"the workflow does not run on {event}")
        elif on[event]:
            problems.append(f"{event} carries a filter ({', '.join(on[event])}): every gate runs on every change")
    jobs = workflow.get("jobs")
    jobs = jobs if isinstance(jobs, dict) else {}
    if values_named(workflow, "continue-on-error"):
        problems.append("a job or step sets continue-on-error: a failing gate would not fail its job")
    for name in ("shell", "defaults"):
        if values_named(workflow, name):
            problems.append(f"the workflow sets `{name}`: it can replace the shell that runs a gate's script, and "
                            f"`shell: true {{0}}` runs nothing and passes")
    top = workflow.get("env")
    if not isinstance(top, dict) or "DIFF_BASE" not in top:
        problems.append("the workflow's env does not set DIFF_BASE: the diff gates would pick their own base")
    for env in values_named(workflow, "env"):
        if not isinstance(env, dict):
            problems.append(f"an env is `{env}`, not a mapping: it could set DIFF_BASE or MUTANTS_* unseen")
            continue
        for key, val in env.items():
            if (key == "DIFF_BASE" or key.startswith("MUTANTS_")) and EXPECTED_ENV.get(key) != val:
                problems.append(f"env sets {key} to `{val}`; the gates measure the whole change only with "
                                f"`{EXPECTED_ENV.get(key, 'no value at all')}`")

    for command in ("scripts/check.sh ci", "scripts/check.sh mutants"):
        found = [(name, job, step) for name, job in jobs.items() if isinstance(job, dict)
                 for step in as_list(job.get("steps")) if isinstance(step, dict) and script_of(step) == [command]]
        if len(found) != 1:
            problems.append(f"{len(found)} steps run exactly `{command}`; one must, as its whole script")
        for name, job, step in found:
            if "if" in step or "if" in job:
                problems.append(f"`{command}` in job {name} runs under an `if`: a skipped gate is not a passed gate")

    gates = jobs.get("gates")
    if not isinstance(gates, dict):
        return problems + ["the workflow has no `gates` job"]
    others = sorted(name for name in jobs if name != "gates")
    if sorted(as_list(gates.get("needs"))) != others:
        problems.append(f"gates.needs is {sorted(as_list(gates.get('needs')))}, and the other jobs are {others}")
    if gates.get("if") != "always()":
        problems.append("the gates job is not `if: always()`: it would be skipped, not red, when a job it needs fails")
    verdicts = [step for step in as_list(gates.get("steps")) if isinstance(step, dict)
                and script_of(step) == ["python3 -I .github/gates-verdict.py"]]
    if len(verdicts) != 1 or "if" in verdicts[0] \
            or (verdicts[0].get("env") or {}).get("RESULTS") != "${{ toJSON(needs) }}":
        problems.append("the gates job does not run `python3 -I .github/gates-verdict.py` on RESULTS: "
                        "${{ toJSON(needs) }} as one unconditional step")
    return problems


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
    with open(args["--workflow"], encoding="utf-8") as f:
        problems = read_problems(f.read())
    with open(args["--doc"], encoding="utf-8") as f:
        problems += set_problems(f.read(), args["--all"].split(), args["--ci"].split())
    for problem in problems:
        print(f"ci-workflow: {problem}")
    if problems:
        return 1
    print(f"ci-workflow: {args['--workflow']} runs the {len(args['--all'].split())} gates of docs/08; "
          f"gates needs every job")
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
  DIFF_BASE: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}
jobs:
  checks:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e # v7
        with:
          fetch-depth: 0
      - name: scripts/check.sh ci
        env:
          GITHUB_TOKEN: ${{ github.token }}
        run: scripts/check.sh ci
      - name: Coverage report
        if: always()
        uses: actions/upload-artifact@cf430e0
  mutants-plan:
    runs-on: ubuntu-latest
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
          MUTANTS_IN_PLACE: "1"
        run: scripts/check.sh mutants

  gates:
    needs: [checks, mutants-plan, mutants]
    if: always()
    steps:
      - name: Every gate job succeeded
        env:
          RESULTS: ${{ toJSON(needs) }}
        run: python3 -I .github/gates-verdict.py
"""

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

    def expect(name, text, *wanted):
        got = read_problems(text)
        if len(got) != len(wanted) or any(w not in g for w, g in zip(wanted, got)):
            failures.append(f"{name}: wanted {list(wanted)}, got {got}")

    def swap(old, new):
        if old not in GOOD:
            failures.append(f"the fixture has no {old!r}")
        return GOOD.replace(old, new)

    parsed = parse(GOOD)
    if parsed["jobs"]["gates"]["needs"] != ["checks", "mutants-plan", "mutants"] \
            or parsed["jobs"]["mutants"]["needs"] != "mutants-plan" \
            or parsed["on"] != {"pull_request": None, "merge_group": None, "push": {"branches": ["master"]}} \
            or len(parsed["jobs"]["checks"]["steps"]) != 3 \
            or "echo" not in parsed["jobs"]["mutants-plan"]["steps"][0]["run"]:
        failures.append(f"the fixture does not parse: {parsed}")
    expect("the good workflow", GOOD)
    expect("another gate set", swap("run: scripts/check.sh ci", "run: scripts/check.sh fast"),
           "0 steps run exactly `scripts/check.sh ci`")
    expect("a failure that is ignored", swap("run: scripts/check.sh ci", "run: scripts/check.sh ci || true"),
           "0 steps run exactly `scripts/check.sh ci`")
    expect("a script around the gates", swap("run: scripts/check.sh mutants",
                                             "run: |\n          set +e\n          scripts/check.sh mutants"),
           "0 steps run exactly `scripts/check.sh mutants`")
    expect("a conditional gate step", swap("        run: scripts/check.sh mutants",
                                           "        if: github.event_name == 'push'\n        run: scripts/check.sh mutants"),
           "`scripts/check.sh mutants` in job mutants runs under an `if`")
    expect("a conditional gate job", swap("  checks:\n", "  checks:\n    if: github.actor != 'bot'\n"),
           "`scripts/check.sh ci` in job checks runs under an `if`")
    expect("continue-on-error", swap("      - name: scripts/check.sh ci\n",
                                     "      - name: scripts/check.sh ci\n        continue-on-error: true\n"),
           "continue-on-error")
    expect("a job the gates do not need", swap("needs: [checks, mutants-plan, mutants]", "needs: [checks, mutants-plan]"),
           "gates.needs is ['checks', 'mutants-plan']")
    expect("gates that can be skipped", swap("    if: always()\n    steps:", "    steps:"), "is not `if: always()`")
    expect("no verdict", swap("run: python3 -I .github/gates-verdict.py", "run: echo green"), "gates-verdict.py")
    expect("a verdict on other input", swap("RESULTS: ${{ toJSON(needs) }}", "RESULTS: '{\"checks\": {\"result\": \"success\"}}'"),
           "gates-verdict.py")
    expect("no gates job", GOOD.split("\n  gates:")[0] + "\n", "no `gates` job")
    expect("no merge queue run", swap("  merge_group:\n", ""), "does not run on merge_group")
    expect("a path filter", swap("  pull_request:\n", "  pull_request:\n    paths-ignore: [docs/**]\n"),
           "pull_request carries a filter (paths-ignore)")
    expect("a quoted key", swap("      - name: scripts/check.sh ci\n",
                                "      - name: scripts/check.sh ci\n        \"continue-on-error\": true\n"),
           "line 18 is not read: `\"continue-on-error\": true`")
    expect("a folded script", swap("run: scripts/check.sh ci", "run: >-\n          scripts/check.sh ci\n          || true"),
           "line 21 is not read: `scripts/check.sh ci`")
    expect("a line after the jobs", GOOD + "  extra\n", "line 51 is not read: `extra`")
    expect("another shell", swap("        run: scripts/check.sh ci\n",
                                 "        run: scripts/check.sh ci\n        shell: bash +e {0}\n"),
           "sets `shell`")
    expect("job defaults", swap("  checks:\n", "  checks:\n    defaults:\n      run:\n        working-directory: docs\n"),
           "sets `defaults`")
    expect("no diff base", swap("  DIFF_BASE: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha "
                                "|| github.event.before }}\n", "  CARGO_TERM_COLOR: always\n"),
           "the workflow's env does not set DIFF_BASE")
    expect("a diff base that hides the change", swap("github.event.pull_request.base.sha || github.event.merge_group.base_sha "
                                                     "|| github.event.before", "github.sha"),
           "env sets DIFF_BASE to `${{ github.sha }}`")
    expect("a diff base on the gate step", swap("          GITHUB_TOKEN: ${{ github.token }}\n",
                                                "          GITHUB_TOKEN: ${{ github.token }}\n          DIFF_BASE: HEAD\n"),
           "env sets DIFF_BASE to `HEAD`")
    expect("a shard that is never dealt", swap("MUTANTS_SHARD: ${{ matrix.shard }}/", "MUTANTS_SHARD: 0/"),
           "env sets MUTANTS_SHARD to `0/${{ needs.mutants-plan.outputs.count }}`")
    expect("a mutants setting the gates do not expect", swap("    needs: mutants-plan\n",
                                                             "    needs: mutants-plan\n    env:\n      MUTANTS_PER_SHARD: 100000\n"),
           "env sets MUTANTS_PER_SHARD to `100000`")
    expect("an env the check cannot read", swap("    needs: mutants-plan\n",
                                                "    needs: mutants-plan\n    env: ${{ fromJSON(vars.GATE_ENV) }}\n"),
           "an env is `${{ fromJSON(vars.GATE_ENV) }}`, not a mapping")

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
