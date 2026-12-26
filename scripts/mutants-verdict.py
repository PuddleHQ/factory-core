#!/usr/bin/env python3
"""Hold the mutants gate to proof: a catch that rests on a time limit alone is tried again.

Usage:
  python3 -I scripts/mutants-verdict.py <mutants.out> -- <cargo mutants scope arguments>
  python3 -I scripts/mutants-verdict.py --self-test

cargo-mutants counts a mutant as caught when any test fails. On a busy machine a test also fails
because it ran out of time, and then the gate passes a mutant that no test catches (issue 57). A
test that failed within SURE_S proves its catch. nextest's kill of a slow test, a failure after
SURE_S or a run that names no failed test proves nothing yet, and each such mutant runs again:

1. Alone: only the tests that ran out of time, one at a time, one mutant at a time. cargo-mutants
   first runs them on the unmutated tree, where they must pass. A failure within PATIENCE_S is then
   the mutant's. So is a later one when the unmutated tree took at most half that time: a real hang
   counts as caught.
2. A mutant that passes them alone was caught by the load. It runs once more against every test, and
   that run has to miss it or prove its catch.

A test that takes over half of PATIENCE_S on the unmutated tree can fail as late as a test that ran
out of time. The gate then refuses its catch, on an idle machine too, and names the test.

The runs again are written to <mutants.out>/alone-<package> and <mutants.out>/again. Together they
take AGAIN_MAX_S at most.
"""
import contextlib
import io
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time

# Most waits of the daemon that end by a limit of its own take 10 s or more, and those of the tests
# take longer. A failure within this time is an assertion's.
SURE_S = 10
# The shortest time that a test of ours waits before it gives up. A test that ran alone, passed on
# the unmutated tree and failed sooner than this did not give up a wait.
PATIENCE_S = 30
# A test that ran out of time proves a hang only when the unmutated tree ran it in this share of that
# time. Without it, a test that took 39 s of its 60 s on the unmutated tree "proved" a mutant that no
# test catches, on a machine with a load of 120 (2026-12-24).
CONTROL_SHARE = 0.5
# A CI shard has 60 minutes. Its mutants take about 12 by their cost (scripts/nightly-mutants.py), so
# that is about 10 of fc-core, 14 of fc-domain or 72 of fc-github, and those that hang should fit in
# here. Past the job's limit no line would say which mutants held it up.
AGAIN_MAX_S = 20 * 60

ANSI = re.compile(r"\x1b\[[0-9;]*m")
ENDED = re.compile(r"^ +([A-Z][A-Z+ -]*?) +\[ *([0-9.]+)s\] +(?:\( *\d+/\d+\) +)?(\S+ \S+)$", re.M)
# What a test ends as by its own doing. SIGTERM and SIGKILL come from nextest, or from a machine
# that is out of memory.
OWN_FAILURE = re.compile(r"FAIL|ABORT|SIG(SEGV|ABRT|BUS|ILL|FPE|TRAP)")


class OutOfTime(Exception):
    """The runs again reached their limit."""


class Run:
    """One cargo-mutants run: its caught mutants with their failed tests, and what the unmutated tree took."""

    def __init__(self, control, caught):
        self.control = control  # {test: seconds}, or None when the unmutated tree failed
        self.caught = caught  # {mutant: [(status, seconds, test)]}


def ended(log, wanted):
    return sorted({(s, float(t), name) for s, t, name in ENDED.findall(ANSI.sub("", log)) if wanted(s)})


def failed_tests(log):
    return ended(log, lambda s: s == "TIMEOUT" or OWN_FAILURE.match(s))


def is_sure(failures, within=SURE_S):
    return any(s != "TIMEOUT" and secs < within for s, secs, _ in failures)


def not_proven_alone(failures, control):
    """Why tests that ran alone, and passed on the unmutated tree, prove no catch. Empty when they do."""
    if not failures:
        return "it failed without a failed test: read its log in alone-*, and run the gate again"
    late = [(secs, control.get(test, secs), test) for _, secs, test in failures]
    if is_sure(failures, PATIENCE_S) or any(normal <= secs * CONTROL_SHARE for secs, normal, _ in late):
        return ""
    return "; ".join(f"{test} failed after {secs:.0f} s and takes {normal:.0f} s on the unmutated tree"
                     for secs, normal, test in late) + (
        f": make the test take under {PATIENCE_S * CONTROL_SHARE:.0f} s there, or run the gate again if only a busy "
        "machine made it slow")


# cargo-mutants reports a build that broke and a test that failed alike.
UNMUTATED_FAILED = ("the unmutated tree failed too: its build may have failed (a full disk does that) or a test ran out "
                    "of time. Read {}/mutants.out/log/baseline.log in mutants.out, and run the gate again when the "
                    "machine is not busy")


def judge(first, packages, rerun):
    """The mutants whose catch is not proven, each with the reason, and the count of those tried again.

    `rerun(package, mutants, tests)` runs the mutants again: against `tests` alone, or against every
    test of their packages when both `package` and `tests` are None.
    """
    doubted = {m: {t for _, _, t in f} for m, f in first.caught.items() if not is_sure(f)}
    verdict = {}  # {mutant: why its catch is not proven, or "" when it is}
    try:
        judge_again(doubted, packages, rerun, verdict)
    except OutOfTime:
        for m in doubted:
            verdict.setdefault(m, f"the runs again reached their limit of {AGAIN_MAX_S // 60} minutes before this one: "
                                  "split the change, make the tests that alone-* and again name faster, or run the "
                                  "gate again when the machine is not busy")
    return {m: why for m, why in verdict.items() if why}, len(doubted)


def judge_again(doubted, packages, rerun, verdict):
    loaded = [m for m, tests in doubted.items() if not tests]
    for package in sorted({packages[m] for m, tests in doubted.items() if tests}):
        mutants = [m for m, tests in doubted.items() if tests and packages[m] == package]
        alone = rerun(package, mutants, sorted(set().union(*(doubted[m] for m in mutants))))
        for m in mutants:
            if alone.control is None:
                verdict[m] = f"alone, {UNMUTATED_FAILED.format(f'alone-{package}')}"
            elif m not in alone.caught:
                loaded.append(m)
            else:
                verdict[m] = not_proven_alone(alone.caught[m], alone.control)
    if loaded:
        again = rerun(None, loaded, None)
        for m in loaded:
            if again.control is None:
                verdict[m] = f"only the load failed a test, and then {UNMUTATED_FAILED.format('again')}"
            elif m not in again.caught:
                verdict[m] = "no test catches it, only the load of the machine failed a test: write a test that does"
            elif is_sure(again.caught[m]):
                verdict[m] = ""
            else:
                verdict[m] = ("a time limit caught it, and not the same one alone: run the gate again when the machine is "
                              "not busy")


def read(out):
    """The run that cargo-mutants wrote to `out`, and the package of each mutant."""
    control, caught, packages = None, {}, {}
    with open(f"{out}/outcomes.json", encoding="utf-8") as f:
        run = json.load(f)
    for o in run["outcomes"]:
        with open(f"{out}/{o['log_path']}", encoding="utf-8", errors="replace") as f:
            log = f.read()
        if o["scenario"] == "Baseline":
            if o["summary"] == "Success":
                control = {name: secs for _, secs, name in ended(log, lambda s: s in ("PASS", "LEAK"))}
        elif o["summary"] in ("CaughtMutant", "Timeout"):
            mutant = o["scenario"]["Mutant"]
            caught[mutant["name"]], packages[mutant["name"]] = failed_tests(log), mutant["package"]
    # A summary that this script does not know would leave its mutants out of every check.
    if len(caught) != run["caught"] + run["timeout"]:
        sys.exit(f"mutants-verdict: {out} counts {run['caught']} caught, and {len(caught)} were read")
    return Run(control, caught), packages


def cargo_mutants(args, seconds=None, alone="", **kwargs):
    """The exit code and the output of cargo mutants, or OutOfTime after `seconds`."""
    # With CI's CARGO_TERM_COLOR=always the listed names carry colours.
    env = {**os.environ, "CARGO_TERM_COLOR": "never", "NO_COLOR": "1", "MUTANTS_ALONE": alone}
    with subprocess.Popen(["cargo", "mutants", *args], env=env, text=True, **kwargs) as run:
        try:
            output, _ = run.communicate(timeout=seconds)
        except subprocess.TimeoutExpired:
            # As Ctrl-C does it: cargo-mutants ends its tests and takes the mutant out of the tree.
            run.send_signal(signal.SIGINT)
            run.wait()
            raise OutOfTime from None
        return run.returncode, output


def in_scope(scope):
    code, listed = cargo_mutants(["--list", *(a for a in scope if a != "--in-place")], stdout=subprocess.PIPE)
    if code:
        sys.exit(f"mutants-verdict: cargo mutants --list exited {code}")
    return [n for n in listed.split("\n") if n]


def rerun_in(out, scope, seconds):
    names = in_scope(scope)
    end = time.monotonic() + seconds

    def rerun(package, mutants, tests):
        unknown = set(mutants) - set(names)
        if unknown:
            sys.exit(f"mutants-verdict: cargo mutants --list lacks {sorted(unknown)}")
        where = f"{out}/again" if package is None else f"{out}/alone-{package}"
        os.makedirs(f"{where}/mutants.out")
        # `--iterate` leaves out what an earlier run caught. `--re` does not select a mutant exactly:
        # cargo-mutants 27.1 passes every mutant of a struct's field, whatever the expression.
        for name in ("caught", "missed", "timeout", "unviable"):
            with open(f"{where}/mutants.out/{name}.txt", "w", encoding="utf-8") as f:
                f.writelines(f"{n}\n" for n in names if name == "caught" and n not in mutants)
        args = [*scope, "--iterate", "--output", where]
        if tests:
            only = " | ".join("(binary_id(={}) & test(={}))".format(*t.split(" ")) for t in tests)
            args += ["--", "-E", only, "--test-threads", "1"]
        print(f"mutants-verdict: {len(mutants)} mutant(s) again, against "
              + (f"{len(tests)} test(s) alone" if tests else "every test"), flush=True)
        # A missed mutant, a timeout and a failed baseline each have an exit code. The outcomes say which.
        # MUTANTS_ALONE has .config/nextest.toml build the workspace first, or it is in the time of the
        # daemon's end-to-end tests: 119 s in CI for one that takes 7 s (2026-12-24).
        code, _ = cargo_mutants(args, max(end - time.monotonic(), 0), alone="1" if tests else "")
        if code not in (0, 2, 3, 4):
            sys.exit(f"mutants-verdict: cargo mutants exited {code}")
        return read(f"{where}/mutants.out")[0]

    return rerun


def main(out, scope, seconds=AGAIN_MAX_S):
    if not os.path.exists(f"{out}/outcomes.json"):
        count = len(in_scope(scope))
        print(f"mutants-verdict: cargo-mutants tested nothing, with {count} mutant(s) in scope")
        return 1 if count else 0
    first, packages = read(out)
    start = time.monotonic()
    unproven, doubted = judge(first, packages, rerun_in(out, scope, seconds))
    print(f"mutants-verdict: {len(first.caught)} caught, {doubted} of them only by a test that failed late and tried again"
          f" ({time.monotonic() - start:.0f} s), {len(unproven)} not proven")
    for mutant, why in unproven.items():
        print(f"NOT PROVEN {mutant}\n    {why}")
    return 1 if unproven else 0


def write_run(out, control, logs):
    """What cargo-mutants writes to `out`. `logs` has each mutant's log, or None for a missed one."""
    outcomes = [("Baseline", "Success", control)]
    outcomes += [({"Mutant": {"name": m, "package": "c"}}, "CaughtMutant" if log else "MissedMutant", log or "")
                 for m, log in logs.items()]
    os.makedirs(f"{out}/log")
    for i, (_, _, log) in enumerate(outcomes):
        with open(f"{out}/log/{i}.log", "w", encoding="utf-8") as f:
            f.write(log)
    with open(f"{out}/outcomes.json", "w", encoding="utf-8") as f:
        json.dump({"outcomes": [{"scenario": scenario, "summary": summary, "log_path": f"log/{i}.log"}
                                for i, (scenario, summary, _) in enumerate(outcomes)],
                   "caught": sum(map(bool, logs.values())), "timeout": 0}, f)


# Stands in for `cargo`. As `--iterate` does, it leaves out the mutants that caught.txt names.
STUB_CARGO = """#!/usr/bin/env -S python3 -I
import importlib.util, json, os, signal, sys, time
signal.signal(signal.SIGINT, signal.SIG_DFL)
spec = importlib.util.spec_from_file_location("verdict", {script!r})
verdict = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verdict)
plan = json.load(open({plan!r}))
if "--list" in sys.argv:
    if plan["scope"] is None:
        sys.exit(1)
    print(*plan["scope"], sep="\\n")
    sys.exit()
out = sys.argv[sys.argv.index("--output") + 1]
run = plan["runs"][os.path.basename(out)]
time.sleep(run.get("sleep", 0))
skipped = open(out + "/mutants.out/caught.txt").read().splitlines() if "--iterate" in sys.argv else []
json.dump([sys.argv[sys.argv.index("--output") + 2:], skipped, os.environ["MUTANTS_ALONE"]], open(out + "/called.json", "w"))
logs = {{m: run["logs"].get(m) for m in plan["scope"] if m not in skipped}}
verdict.write_run(out + "/mutants.out", run["control"], logs)
sys.exit(run["code"])
"""


def self_test():
    failures = []

    def check(what, got, want):
        if got != want:
            failures.append(f"{what}: got {got!r}, wanted {want!r}")

    log = (
        "\x1b[32;1m        PASS\x1b[0m [   0.017s] ( 15/278) \x1b[35;1mfc-core::convert\x1b[0m \x1b[34;1ma_pass\x1b[0m\n"
        "        SLOW [> 30.000s] ( 16/278) fc-core::e2e a_hang\n"
        "     TIMEOUT [  60.007s] (  9/278) fc-core::e2e a_hang\n"
        "     SIGTERM [  61.000s] ( 10/278) fc-core::e2e a_bystander\n"
        "        FAIL [   2.500s] fc-domain rules::tests::an_assertion\n"
        "     SIGABRT [   0.100s] ( 11/278) fc-core::process an_abort\n"
        "     Summary [ 110.314s] 279 tests run: 279 passed, 1 skipped\n"
        "     TIMEOUT [  60.007s] (  9/278) fc-core::e2e a_hang\n"
    )
    check("the failed tests of a log", failed_tests(log), [
        ("FAIL", 2.5, "fc-domain rules::tests::an_assertion"),
        ("SIGABRT", 0.1, "fc-core::process an_abort"),
        ("TIMEOUT", 60.007, "fc-core::e2e a_hang"),
    ])
    check("the passed tests of a log", ended(log, lambda s: s == "PASS"), [("PASS", 0.017, "fc-core::convert a_pass")])

    quick, killed, late = ("FAIL", 2.0, "c::t quick"), ("TIMEOUT", 60.0, "c::t hang"), ("FAIL", 45.0, "c::t late")
    alone_ok = {"c::t hang": 3.0, "c::t late": 3.0}
    busy, load = "run the gate again when the machine is not busy", "no test catches it"

    def case(what, caught, alone, again, want, asked):
        calls = []

        def rerun(package, mutants, tests):
            calls.append((package, tests))
            return again if package is None else alone

        unproven, _ = judge(Run({}, {"m": caught}), {"m": "c"}, rerun)
        check(f"{what}: the reason", [w in unproven.get("m", "") for w in want] or list(unproven), [True] * len(want))
        check(f"{what}: the runs again", calls, asked)

    alone_run, every_test = ("c", ["c::t hang"]), (None, None)
    case("a failed assertion", [quick], None, None, [], [])
    case("a failure just within 10 s", [("FAIL", 9.9, "c::t quick")], None, None, [], [])
    case("a failure just after 10 s", [("FAIL", 10.1, "c::t late")], Run(alone_ok, {"m": [quick]}), None, [],
         [("c", ["c::t late"])])
    case("a failed assertion beside a time limit", [quick, killed], None, None, [], [])
    case("a hang", [killed], Run(alone_ok, {"m": [killed]}), None, [], [alone_run])
    case("a wait that never ends", [late], Run(alone_ok, {"m": [late]}), None, [], [("c", ["c::t late"])])
    case("a slow machine and a real catch", [late], Run(alone_ok, {"m": [quick]}), None, [], [("c", ["c::t late"])])
    case("a real catch on a machine that is slow still", [late], Run({"c::t late": 20.0}, {"m": [("FAIL", 19.0, "c::t late")]}),
         None, [], [("c", ["c::t late"])])
    case("a load failure of a mutant that no test catches", [killed], Run(alone_ok, {}), Run({}, {}), [load],
         [alone_run, every_test])
    case("a load failure of a mutant that a test catches", [killed], Run(alone_ok, {}), Run({}, {"m": [quick]}), [],
         [alone_run, every_test])
    case("a time limit in both full runs", [killed], Run(alone_ok, {}), Run({}, {"m": [killed]}), [busy],
         [alone_run, every_test])
    case("a wait that the unmutated tree just ended", [late], Run({"c::t late": 40.0}, {"m": [late]}), None,
         ["c::t late failed after 45 s and takes 40 s on the unmutated tree", "under 15 s"], [("c", ["c::t late"])])
    # An idle machine: three tests of the probe sat out a wait of 30 s, and then failed or passed.
    wait = ("FAIL", 30.1, "c::t late")
    case("an assertion after a wait of 30 s", [wait], Run({"c::t late": 30.1}, {"m": [wait]}), None,
         ["c::t late failed after 30 s and takes 30 s on the unmutated tree: make the test take under 15 s there"],
         [("c", ["c::t late"])])
    case("a test just short enough to tell", [wait], Run({"c::t late": 15.0}, {"m": [wait]}), None, [],
         [("c", ["c::t late"])])
    case("a machine too busy for the full run", [killed], Run(alone_ok, {}), Run(None, {}),
         [busy, "its build may have failed", "Read again/mutants.out/log/baseline.log"],
         [alone_run, every_test])
    case("a machine too busy for the unmutated tree", [killed], Run(None, {}), None,
         [busy, "its build may have failed", "Read alone-c/mutants.out/log/baseline.log"], [alone_run])
    case("an unmutated tree just within the limit", [killed], Run({"c::t hang": 50.0}, {"m": [killed]}), None,
         ["c::t hang failed after 60 s and takes 50 s on the unmutated tree"], [alone_run])
    case("a lone run that names no failed test", [killed], Run(alone_ok, {"m": []}), None,
         ["it failed without a failed test"], [alone_run])
    case("a run that names no failed test", [], None, Run({}, {}), [load], [every_test])

    def out_of_time(package, mutants, tests):
        if package is None:
            raise OutOfTime
        return Run(alone_ok, {"hangs": [killed]})

    unproven, _ = judge(Run({}, {"hangs": [killed], "loaded": [killed]}), {"hangs": "c", "loaded": "c"}, out_of_time)
    check("the limit keeps what was proven before it", list(unproven), ["loaded"])

    with tempfile.TemporaryDirectory() as tmp:
        self_test_runs(tmp, check)

    for f in failures:
        print(f"mutants-verdict self-test: {f}", file=sys.stderr)
    if failures:
        return 1
    print("mutants-verdict self-test: ok")
    return 0


def self_test_runs(tmp, check):
    """The script as the gate calls it, against a stub `cargo`."""
    def ends(status, secs, test):
        return f"  {status} [ {secs:7.3f}s] (1/9) c::t {test}\n"

    quick, hang = ends("FAIL", 2, "quick"), ends("TIMEOUT", 60, "hang")
    first = {"quick": quick, "hangs": hang, "loaded": hang, "missed": None}
    good = {"alone-c": {"control": ends("PASS", 3, "hang"), "logs": {"hangs": hang}, "code": 2},
            "again": {"control": ends("PASS", 3, "hang"), "logs": {"loaded": quick}, "code": 0}}
    os.mkdir(f"{tmp}/bin")
    env = {**os.environ, "PATH": f"{tmp}/bin:{os.environ['PATH']}"}

    def ready(what, runs, scope=tuple(first), logs=first):
        with open(f"{tmp}/plan.json", "w", encoding="utf-8") as f:
            json.dump({"scope": scope, "runs": runs}, f)
        out = f"{tmp}/{what.replace(' ', '-')}"
        os.mkdir(out)
        if logs:
            write_run(out, "", logs)
        return out

    def script(out):
        run = subprocess.run([sys.executable, "-I", os.path.abspath(__file__), out, "--", "--workspace"], env=env,
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return run.returncode, run.stdout

    with open(f"{tmp}/bin/cargo", "w", encoding="utf-8") as f:
        f.write(STUB_CARGO.format(script=os.path.abspath(__file__), plan=f"{tmp}/plan.json"))
    os.chmod(f"{tmp}/bin/cargo", 0o700)

    def verdict(what, want, words, *plan):
        out = ready(what, *plan)
        code, printed = script(out)
        check(f"{what}: the exit code", code, want)
        check(f"{what}: what it prints", [w for w in words if w not in printed] and printed, [])
        return out

    out = verdict("a pass", 0, ["3 caught, 2 of them only by a test that failed late", "0 not proven"], good)
    asked = []
    for run in ("alone-c", "again"):
        with open(f"{out}/{run}/called.json", encoding="utf-8") as f:
            asked.append(json.load(f))
    check("a pass: the runs again", asked, [
        [["--", "-E", "(binary_id(=c::t) & test(=hang))", "--test-threads", "1"], ["quick", "missed"], "1"],
        [[], ["quick", "hangs", "missed"], ""],
    ])
    missed = {**good, "again": {**good["again"], "logs": {}, "code": 2}}
    verdict("a refusal", 1, ["1 not proven", "NOT PROVEN loaded\n    no test catches it"], missed)
    verdict("a run again that broke", 1, ["cargo mutants exited 1"], {**good, "again": {**good["again"], "code": 1}})
    verdict("nothing tested", 1, ["tested nothing, with 4 mutant(s) in scope"], {}, list(first), None)
    verdict("nothing in scope", 0, ["tested nothing, with 0 mutant(s) in scope"], {}, [], None)
    verdict("a scope that is not known", 1, ["cargo mutants --list exited 1"], {}, None, None)
    verdict("a mutant that left the scope", 1, ["--list lacks ['hangs']"], good, ["quick", "loaded", "missed"])

    out = ready("a summary that is not known", good)
    with open(f"{out}/outcomes.json", encoding="utf-8") as f:
        text = f.read()
    with open(f"{out}/outcomes.json", "w", encoding="utf-8") as f:
        f.write(text.replace('"CaughtMutant"', '"Killed"', 1))
    code, printed = script(out)
    check("a summary that is not known", (code, "counts 3 caught, and 2 were read" in printed), (1, True))

    # The stub would sleep for a minute: the limit has to end it.
    out = ready("the limit", {"again": {**good["again"], "sleep": 60}}, ["killed"], {"killed": "no failed test\n"})
    path, os.environ["PATH"] = os.environ["PATH"], env["PATH"]
    start, printed = time.monotonic(), io.StringIO()
    with contextlib.redirect_stdout(printed):
        code = main(out, ["--workspace"], 1)
    os.environ["PATH"] = path
    check("the limit", (code, time.monotonic() - start < 50,
                        "NOT PROVEN killed\n    the runs again reached their limit" in printed.getvalue()),
          (1, True, True))


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        sys.exit(self_test())
    if len(sys.argv) > 3 and sys.argv[2] == "--":
        sys.exit(main(sys.argv[1], sys.argv[3:]))
    sys.exit(__doc__)
