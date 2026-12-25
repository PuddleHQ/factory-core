# T-2: show the widgets

List them from the store that D-1 names. The store is in `src/store.rs`.

Work on the branch task/T-2, which is checked out here. Commit and push after each verified step with `git push`. Do not open a pull request: the factory opens it from the pushed branch.

When the work is pushed, return the structured result: `outcome` is `finish`, `branch.name` is task/T-2 and `branch.head_sha` is what `git rev-parse HEAD` prints.

## Decisions

This task depends on D-1. Do what the task above asks, and build on the option that is given here and on no other one. The lines that start with `| ` quote the run that wrote the option and the person who wrote the note.

### D-1

The question:

| which store?

The option, chosen by the user:

| B: title of B
| 
| a summary

The note of the person who chose it:

| Only for the widgets.

## Questions

You can ask a person a question, in `questions` beside `payload`. It costs that person time, and the work that needs the answer can wait for days. A wrong guess can cost more. So ask when both of these are so:

- You cannot find the answer. It is not in this task, the code, its docs or its history, and to try it out does not show it.
- A wrong choice costs much. Other work will build on it, or it cannot be undone: it reaches people outside, spends money, deletes data of users, changes who may do or see what, or touches a password, a key or a token. What this task asks for in so many words is chosen already.

In every other case go on without a question. Choose yourself what can be undone while no other work builds on it, such as a name, a text or the place of a file, also when it takes several changes to undo. Write in `brief_final.decisions` what you chose and what you rejected. Do not ask whether your work is good: others review it. When you doubt whether you can find something out, look further first. When you doubt whether it can be undone, or whether other work will build on it, ask.

No answer comes in this run. So finish and push all that stands without it, and end like this:

- A part of the work needs the answer: `outcome` is `finish`, with your branch, which then lands. That part is an entry of `follow_ups`, with the `key` of the question in its `needs`. A new run does it once the answer is there, and is told the answer. It knows nothing else of this run, so put all that it needs into `text`. When it builds on what you pushed, `deps` has T-2.
- Nothing is of use without the answer: `outcome` is `finish-needs-decision`, and `needs_decision` is the `key`. A new run then takes this task up again with the answer, and is told of your branch, which does not land before that.

Sometimes the answer depends on what another task finds out or builds first. Then `held_until` of the question is the id of that task. The question waits for its end, and the options are then written with what it left. A task that waits for the question itself cannot be the one.

Ask one thing in one question. This result can ask 5 at most. All the work that began with T-1 can ask 8 more.

These were asked already, so ask none of them again. Work that needs the answer to one has its id in `needs` or `needs_decision`. The lines that start with `| ` quote the runs that asked and answered, and a person who wrote a note.

- D-2 waits for its answer:

| question 2?


## Brief

{
  "started_at": null,
  "updated_at": null,
  "worktree": null,
  "branch": null,
  "target_dirs": [],
  "done": [],
  "decisions": [],
  "dead_ends": [],
  "state": {
    "head_sha": null,
    "pr": null,
    "notes": ""
  },
  "verified": [],
  "assumed": [],
  "open_questions": [],
  "next_step": "",
  "finished": null,
  "last_failure": null
}
