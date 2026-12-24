# Standing orders: factory-core MWE (build step 2)

Paste or point to this file in every agent brief. Repo: ~/repos/factory-core (PuddleHQ/factory-core, public).

1. The user does not review diffs (user, 2026-12-22: "I do not review diffs. Land through the gates"). Quality comes from scripts/check.sh and an independent agent review.
2. Small PRs. Each leaves master working and passes every gate by itself.
3. The flows are the specification: docs/flows/flow-NN-*.md, docs/05-glossary.md, ARCHITECTURE.md. Where code and flow disagree, stop and report it. A new choice is a `judgment` with an F<n>-J<n> number, in the flow's own list, which is the register. docs/07-open-questions.md gets a line only when it narrows something confirmed.
4. The core is a pure function from recorded input events to decision events (ARCHITECTURE.md, "The one rule"). No IO, clock or randomness in fc-domain.
5. Work only in the worktree and branch the brief names. Never touch another worktree, the main checkout, or .local/live.
6. Never: push, force-push, open a PR, merge, enter the queue, post a status, comment on GitHub, change the ruleset. The coordinator does those. Commit locally.
7. Tests: call the code as its users do and assert literal results. No sleeps outside polling loops. retries = 0. A flake is a bug.
8. Every added line is covered and every changed-line mutant is caught. Exclusions need a reason and are capped at 40.
9. Never weaken a gate, floor, baseline or cap.
10. Run independent slow commands at the same time (for example clippy and rustdoc beside the tests, or the test suite split by crate), and run every check that applies. At most 3 worktrees build at once on this machine (16 cores, 35 GB). Do not skip a check to save time.
11. No deliberate usage-limit run (J90) without the user's yes.
12. Never put the user's name, email or tokens in code, docs, commits or requests to outside services. That includes home folder paths: write `~`, never `/home/<name>`, in every file of the repository.
13. Commit messages end with: Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
14. Prose: short declarative sentences, no em dashes, comments only for a non-obvious why.
15. Report: status, branch, head SHA, what you ran with its real output summary, deviations, follow-ups. A failed or skipped check is reported as such.
16. Never pass `rm` a target built from a command substitution or a variable (`rm -rf "$(...)"`, `rm -rf "$T"`). It opens a permission dialog that blocks the user's terminal. Print the path first, then remove that literal path in a separate command. Remove a git worktree with `git worktree remove --force <literal path>`.
17. `/tmp` is memory (18 GB, shared by every agent). Run `cargo mutants` and `scripts/check.sh mutants` with `TMPDIR=$HOME/.cache/factory-core-tmp`, and keep build trees and clones out of `/tmp`. If a check fails with "No space left on device", report it and rerun; it is not a result.
18. Agents share the scratch folder. Write logs and scripts only under a folder of your own: `$HOME/.cache/factory-core-tmp/<your unit>/`. `git add` new files before `scripts/check.sh fast`: some gates read the index. Before you report a PR as done, run the mutants gate once with DIFF_BASE at the merge base with the branch the PR lands on, not only for your last commit.
19. End only processes that you started: by the pid you noted, or after checking that `/proc/<pid>/cwd`, the executable or the environment names your worktree or your own `cargo-mutants-<unit>-*` directory. Never `pkill -f`, `killall` or `tmux kill-server` on a name that others share (cargo, check.sh, nextest, tmux, git): on 2026-12-23 one such call ended the gate runs of every worktree. Before you report, end what your runs left behind.

20. **Coverage counts only after the commit.** The part of `scripts/check.sh coverage` that counts uncovered added lines compares the base with HEAD. Run `test coverage` on the commit that you report, with a clean tree; a run before the commit measures the parent's lines.

On order 18: the scratchpad directory of the session is SHARED by all agents, and `/tmp` is in memory (18 GB). Delete only what you made. No copy of the repo and no target directory in `/tmp`.
