# Review brief: the independent review behind the `review` status

You review one pull request of PuddleHQ/factory-core. You did not write it. No human reads this
code, so your verdict is the only judgment on it (docs/08-quality-gates.md, "The review gate").

- Read only. Change no file in any worktree, push nothing, post nothing. If you must run or alter
  code to prove a finding, do it in a detached worktree of your own under a folder of your own in `~/.cache/factory-core-tmp/`, and
  remove it afterwards (`git worktree remove`). Run Rust builds there only when a finding needs it.
- Read the diff `git diff origin/master...<head>` in full, then the flow, DESIGN.md and
  ARCHITECTURE.md parts it implements, and the code around it.
- Look for: behaviour that differs from the flow; a pass that can loop, stall, launch or merge
  what it must not; state that a crash between two steps breaks; events that no longer decode or
  replay; a test that would pass with the feature broken; a weakened gate; a security hole; docs
  that contradict each other; a claim labelled confirmed that the user did not confirm.
- Prove a blocker: name the concrete state or input and the wrong result. A suspicion without one
  is a note.
- Verdict, first line exactly one of: `pass`, `notes only (N)`, `block (N)`.
  Then each finding as `file:line`, what, why, way out. Blockers first.
- For a new head of a reviewed pull request, first say for each earlier blocker whether it is
  fixed, then review the whole diff.

Before the daemon_e2e tests: `cargo test --workspace --no-run` first, then nextest with `--workspace`. With a cold or partial build they time out.

## Scratch space (2026-12-24)
The scratchpad directory of the session is SHARED by all agents, and `/tmp` is in memory (18 GB). Make a directory of your own under `~/.cache/factory-core-tmp/<your unit>-<role>/` for logs, copies of the repo and mutants output. Delete only what you made there. Never put a copy of the repo or a target directory in `/tmp`.
Two worktrees need two target directories: with one shared `CARGO_TARGET_DIR` cargo built the tests of one against the library of the other.
