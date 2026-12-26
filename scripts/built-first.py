#!/usr/bin/env python3
"""Hold .config/nextest.toml to the tests that run the binaries of other packages.

Usage:
  python3 -I scripts/built-first.py [ROOT]          every test on the rig of fc-core is in the filters
  python3 -I scripts/built-first.py --names [ROOT]  the test binaries that the build filter names
  python3 -I scripts/built-first.py --self-test

A test on `common::rig` builds the workspace (crates/fc-core/tests/common/rig.rs). Its binary needs the
setup script `workspace`, so that the first build is not in the time of a test, and with the `mutants`
profile a limit of LIMIT_S, because the build for a mutant is. Four tests ended at that limit on the
unmutated tree before the setup script did the first build (CI run 51871424760, 2026-12-26).
"""
import os
import re
import sys
import tempfile
import tomllib

LIMIT_S = 300
TESTS = "crates/fc-core/tests"
RIG = re.compile(r"\brig\s*::|\bcommon::rig\b")


def named(filters):
    return {name for f in filters for name in re.findall(r"\bbinary\((\w+)\)", f)}


def built_first(config):
    rules = config["profile"]["default"].get("scripts", [])
    return named(r["filter"] for r in rules if r.get("setup") == "workspace")


def limited(config):
    def seconds(rule):
        limit = rule.get("slow-timeout", {})
        return int(limit.get("period", "0s").removesuffix("s")) * limit.get("terminate-after", 0)

    rules = config["profile"]["mutants"].get("overrides", [])
    return named(r["filter"] for r in rules if seconds(r) >= LIMIT_S)


def on_the_rig(root):
    """The test binaries that use the rig, from tests/<binary>.rs and tests/<binary>/*.rs."""
    found = set()
    for folder, _, files in os.walk(f"{root}/{TESTS}"):
        for file in files:
            path = os.path.relpath(f"{folder}/{file}", f"{root}/{TESTS}")
            binary = path.split(os.sep)[0].removesuffix(".rs")
            if file.endswith(".rs") and binary != "common":
                with open(f"{folder}/{file}", encoding="utf-8") as f:
                    if RIG.search(f.read()):
                        found.add(binary)
    return found


def load(root):
    with open(f"{root}/.config/nextest.toml", "rb") as f:
        return tomllib.load(f)


def problems(root):
    config, rig = load(root), on_the_rig(root)
    if not rig:
        return [f"no test in {TESTS} uses common::rig: this check looks for the wrong name"]
    return [f"{TESTS}/{binary} uses common::rig: add binary({binary}) to {where} in .config/nextest.toml"
            for where, names in (("the filter of the setup script `workspace`", built_first(config)),
                                 (f"the {LIMIT_S} s override of the `mutants` profile", limited(config)))
            for binary in sorted(rig - names)]


def self_test():
    with tempfile.TemporaryDirectory() as root:
        for path, text in {
            f"{TESTS}/a.rs": "use common::rig::*;\n",
            f"{TESTS}/b.rs": "use common::{Harness, rig::Rig};\n",
            f"{TESTS}/c/main.rs": "use super::common::rig;\n",
            f"{TESTS}/d.rs": "use common::*; // the original::rights\n",
            f"{TESTS}/common/mod.rs": "pub mod rig;\nuse rig::Rig;\n",
            ".config/nextest.toml": '''
[[profile.default.scripts]]
filter = "binary(a) | (package(fc-core) & binary(b))"
setup = "workspace"
[[profile.default.scripts]]
filter = "binary(c)"
setup = "another"
[[profile.mutants.overrides]]
filter = "binary(a) | binary(c)"
slow-timeout = { period = "60s", terminate-after = 5 }
[[profile.mutants.overrides]]
filter = "binary(b)"
slow-timeout = { period = "60s", terminate-after = 4 }
[[profile.mutants.overrides]]
filter = "binary(b)"
priority = -50
''',
        }.items():
            os.makedirs(os.path.dirname(f"{root}/{path}"), exist_ok=True)
            with open(f"{root}/{path}", "w", encoding="utf-8") as f:
                f.write(text)
        got = problems(root)
        want = [("c", "setup script"), ("b", "300 s override")]
        if len(got) != 2 or not all(f"binary({b})" in g and where in g for g, (b, where) in zip(got, want)):
            sys.exit(f"built-first self-test: got {got}")
        os.remove(f"{root}/{TESTS}/a.rs")
        os.remove(f"{root}/{TESTS}/b.rs")
        os.remove(f"{root}/{TESTS}/c/main.rs")
        if len(problems(root)) != 1 or "wrong name" not in problems(root)[0]:
            sys.exit("built-first self-test: a tree without a test on the rig passed")
    print("built-first self-test: ok")


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    names = "--names" in argv
    roots = [a for a in argv if a != "--names"]
    root = roots[0] if roots else "."
    if names:
        print("\n".join(sorted(built_first(load(root)))))
        return None
    found = problems(root)
    for problem in found:
        print(f"built-first: {problem}")
    return 1 if found else None


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
