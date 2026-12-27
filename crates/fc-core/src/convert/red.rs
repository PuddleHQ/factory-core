//! The investigator of a pull request that its fix rounds left red (flow 1 §4,
//! flow 5 §5.3): its prompt and the files beside its worktree. It has the worktree,
//! the tools and most files of a fixer, and the story of the rounds before it.

use super::files::{FILE_MAX, Files, brief_text, whose};
use super::fixer::{
    Round, TASK, add_the_task, before, below_the_text, found_file, hands_off, last_attempt,
    may_change, runs_of, started_again, the_files, what_is_wrong,
};
use super::investigator::{ended_as, name_of};
use super::prompt::quote;
use fc_domain::knobs;
use fc_domain::model::{FailedCheck, FixOf, FixReason, TaskKind};
use fc_domain::payload::JudgmentRecorded;
use fc_domain::state::{State, Task};
use fc_proto::hostlink::v1 as pb;
use fc_proto::{beside, link};

const ROUNDS: &str = "rounds.txt";

/// The most bytes of the parts of one round in the file, before their lines are
/// marked, which can add half as many. A pull request has at most seven rounds and
/// investigators before its last one, so all of them fit into [`FILE_MAX`].
const FINDINGS_SHOWN: usize = 14 * 1024;
const CHECKS_SHOWN: usize = 4 * 1024;
const BRIEF_SHOWN: usize = 20 * 1024;
const RUNS_SHOWN: usize = 4 * 1024;

/// The prompt and the files. As in that of a fixer, the prompt's words are the
/// core's own, and all that somebody else chose is in the files.
pub(super) fn run(
    round: Round<'_>,
    attempt: u32,
    base_branch: &str,
) -> (String, Vec<pb::TextFile>) {
    let Round {
        row, fix, state, ..
    } = round;
    let (branch, head) = (row.branch(), &fix.head_sha);
    let dir = beside::from_worktree(attempt);
    let mut files = Files::default();

    let before = before(state, row, fix);
    files.add(
        ROUNDS,
        "each round and each investigator before you, oldest first",
        rounds_file(state, fix, &before),
    );
    let wrong = what_is_wrong(round, base_branch, &dir, &mut files);
    add_the_task(round, &mut files);
    let relaunch = last_attempt(round, &dir, &mut files);
    let unstick = started_again(row);
    let may_change = may_change(
        &branch,
        head,
        "- Push only when you carry out your own plan. Work that you only try out stays on this \
         machine. A pushed head that you do not hand off as `self` waits for a person, and no repair \
         goes on from it by itself.\n",
    );
    // A cut of the task would take what stands below its text. The others leave it room.
    let others = files.files.iter_mut().filter(|file| file.name != TASK);
    for file in others {
        link::cut(&mut file.text, FILE_MAX);
    }
    let can_say = what_it_can_say(round, base_branch, &dir, &before);

    let prompt = format!(
        "# Find out why pull request #{pr} of {repo} stays red\n\n\
         The pull request is for the task {owner}, and other runs wrote it. {count} fix rounds \
         tried to repair it, and its head {head} still cannot merge. Find out why they failed. \
         Then say what has to change so that the pull request can merge.\n\n\
         Do not begin with a repair. A run that repairs what it sees first does what the rounds \
         before you did.\n\n\
         ## What was tried\n\n\
         Read `{dir}/{ROUNDS}` first. For each round it says what the round had to repair, how its \
         runs ended, what its brief says that they did, which head it pushed, and what was wrong \
         after that. Then answer these questions for yourself:\n\n\
         - Does the same finding or the same check come back? Then the rounds repaired a sign of \
         the fault, and the cause is somewhere else.\n\
         - Did each round break something else? Then the design of the change is wrong, and no \
         small repair is enough.\n\
         - Do two demands exclude each other, such as a finding and the task, or two findings? \
         Then no code can meet both.\n\
         - Does the fault come from outside this pull request, such as the integration branch \
         {base_branch}, a test that fails now and then, or the machine that runs the checks?\n\n\
         Prove the cause before you plan. Let the fault happen here with the commands of the \
         repo, and show that it goes away when the cause does. Do not plan again what a round tried \
         in vain, unless you can say what was wrong with the way it did it.\n\n\
         ## What is wrong now\n\n\
         A fix round of this head would be told this:\n\n{wrong}\n\n\
         {files}\
         {relaunch}\
         ## What you can say\n\n{can_say}\n\
         ## What you may change\n\n{may_change}\n\
         ## How it ends\n\n\
         Write what you find into the brief with the tool `brief_update` while you work. When you \
         end before you are done, the next run goes on from there.\n\n\
         Return the structured result. `mode` is `red`. `root_cause` says in plain words why the \
         rounds failed, in at most {words_max} characters: the next run and a person read it. \
         All steps together have at most {all_max} bytes.\n\n\
         `branch.name` is {branch}. With the hand-off `self`, `branch.head_sha` is what \
         `git rev-parse HEAD` prints after your last push. You vouch for that head, so read first what \
         somebody else pushed below it. In every other case it is the head of the branch on the \
         remote, whoever pushed it: run `git fetch origin` and then `git rev-parse \
         origin/{branch}`. The factory reads the branch on the remote itself, and refuses a result that \
         names another branch or another head. It also refuses the hand-off `self` while the branch is \
         still at {head}, and a plan with no step or an empty one.\n{unstick}",
        pr = fix.pr,
        repo = fix.repo,
        owner = fix.task_id,
        count = before
            .iter()
            .filter(|(row, _)| row.kind == TaskKind::Fixer)
            .count(),
        files = the_files(&dir, &files.list.concat(), ""),
        words_max = knobs::ROOT_CAUSE_MAX,
        all_max = knobs::DECISION_TEXT_MAX,
    );
    (prompt, files.files)
}

/// The section on the verdicts, and on what comes after the run.
fn what_it_can_say(
    round: Round<'_>,
    base_branch: &str,
    dir: &str,
    before: &[(&Task, &FixOf)],
) -> String {
    let beyond = beyond_the_task(round, dir);
    let looked = before
        .iter()
        .filter(|(row, _)| row.kind == TaskKind::Investigator);
    let follows = if looked.count() + 1 < knobs::PR_INVESTIGATORS_MAX {
        format!(
            "After you, at most {} fix rounds start by themselves, that of your plan included. Then \
             the last investigator looks into the pull request.",
            knobs::FIX_ROUNDS_MAX
        )
    } else {
        "You are the last investigator of this pull request. After you, one fix round starts by \
         itself at most, the one that carries out your plan, and with the hand-off `self` none does. \
         When that does not repair the pull request, the factory asks how the work goes on without it. \
         So one run has to be able to do the whole plan."
            .to_owned()
    };
    format!(
        "{follows}\n\n\
         - `verdict` `plan`: a change of the code repairs the pull request. `plan.steps` has 1 to \
         {steps_max} steps in their order. Each one says what to change, in which file, and how a \
         run sees that the step is done. The run that carries them out knows nothing of what you \
         saw, so write down each fact that it needs. \"Repair the findings\" is no step. Say also \
         what must not be tried again.\n  \
         - `plan.handoff` `fixer`: the next fix round carries the plan out. Take this one when \
         the change is large, or when you are not sure that it works.\n  \
         - `plan.handoff` `self`: you carried the plan out and pushed it. Take this one when the \
         change is small and you saw it work.\n\
         - `verdict` `needs-redesign`: no change of the code within this task is enough. The task \
         asks for something that cannot be, or its approach is wrong. `redesign_question` is the \
         question that somebody has to decide, with the ways that you see, in at most \
         {words_max} characters. The factory keeps it as a decision, and no other repair of this pull \
         request starts. Another run writes the options with what you found. The tasks of the option \
         that is chosen take the place of {owner}, and this pull request is closed.\n\
         - The fault is outside this pull request: that is `needs-redesign` too, unless the repair \
         is on {base_branch} already and a plan can merge it in. `redesign_question` then says where \
         the fault is and what has to change there. Do not bend this pull request around a fault of \
         something else. Its head stays as it is, so that a person can still merge it once the fault \
         is gone, or an option can go on from its branch.\n\
         {beyond}",
        owner = round.fix.task_id,
        steps_max = knobs::PLAN_STEPS_MAX,
        words_max = knobs::ROOT_CAUSE_MAX,
    )
}

/// What the plan does with the parts of `task.txt` below the text of the task.
fn beyond_the_task(round: Round<'_>, dir: &str) -> String {
    let hands_off = hands_off(round);
    let Some(below) = below_the_text(round, dir) else {
        return hands_off;
    };
    format!(
        "- {below} An option that was chosen for the task goes before its text. Plan nothing against \
         such an option, and no step that builds a part which another task has or which waits for an \
         answer. What the head does has to be right by itself: a fault in it, or a test that it \
         lacks, belongs into the plan, also when the file leaves it to another task. When a finding \
         asks only for such a part, or for what an option rules out, the finding is wrong, and the \
         step is a comment in the code, at the place that it names, on what the code does not do. \
         When an option itself is the cause, or only such a part can turn a check green, take \
         `needs-redesign` and name the option or the part in the question.\n{hands_off}"
    )
}

fn rounds_file(state: &State, now: &FixOf, before: &[(&Task, &FixOf)]) -> String {
    let after = before.iter().skip(1).map(|(_, fix)| *fix).chain([now]);
    let told = before
        .iter()
        .zip(after)
        .map(|((row, fix), after)| told_of(state, row, fix, Some(after)));
    let told: Vec<String> = told.collect();
    format!(
        "What was tried on {} so far, oldest first. {}\n\n{}",
        now.pr_ref(),
        whose("text of a run or of GitHub"),
        told.join("\n")
    )
}

/// One entry: what the row was asked, what it did, and what was wrong `after` it.
/// `None` when no other row followed.
pub(super) fn told_of(state: &State, row: &Task, fix: &FixOf, after: Option<&FixOf>) -> String {
    let what = match row.kind {
        TaskKind::Investigator => "an investigator",
        TaskKind::Worker | TaskKind::Fixer | TaskKind::Research => "a fix round",
    };
    let mut out = vec![format!(
        "== {}, {what} on the head {} ==\n\nwhat was wrong: {}\n",
        row.task_id,
        fix.head_sha,
        in_words(&fix.reason)
    )];
    if let FixReason::Block { judgment_id } = &fix.reason {
        let review = state.judgments.get(judgment_id);
        let findings = review.into_iter().flat_map(JudgmentRecorded::findings);
        let blocking = findings.filter(|(_, finding)| finding.blocking);
        let texts: Vec<String> = blocking
            .map(|(id, finding)| {
                let line = finding
                    .line
                    .map_or_else(String::new, |line| format!(":{line}"));
                format!(
                    "{id} {}{line}\n{}\nwhy: {}",
                    finding.file, finding.what, finding.why
                )
            })
            .collect();
        report(&mut out, "its findings that block", &texts, FINDINGS_SHOWN);
    }
    let names = |checks: &[FailedCheck]| -> Vec<String> {
        let names = checks.iter().map(|check| check.name.as_str().to_owned());
        names.collect()
    };
    if let FixReason::QueueRemoval { reason, checks } = &fix.reason {
        let mut words = vec![reason.as_str().to_owned()];
        words.extend(names(checks));
        report(
            &mut out,
            "GitHub's word for it, and the checks that failed in the queue",
            &words,
            CHECKS_SHOWN,
        );
    }
    report(
        &mut out,
        "the required checks that failed on the head",
        &names(&fix.checks),
        CHECKS_SHOWN,
    );
    if let Some(plan) = fix.plan {
        out.push(format!("it had to carry out the plan of {plan}\n"));
    }
    let runs = runs_of(state, row);
    let runs = runs.map(|(job, run)| format!("{}: {}\n", name_of(job, run), ended_as(run)));
    let mut runs = runs.collect::<Vec<String>>().concat();
    link::cut(&mut runs, RUNS_SHOWN);
    out.push(format!("its runs:\n{}\n", runs.trim_end()));
    let found = state.found_of_red(row);
    if let Some(found) = found.and_then(|it| found_file(it, &whose("text of the investigator"))) {
        out.push(format!("what it found: {found}"));
    }
    out.push(format!(
        "what the brief of its runs says that they did:\n{}",
        quote(&brief_text(&row.brief, BRIEF_SHOWN))
    ));
    let heads = runs_of(state, row).filter_map(|(_, run)| {
        let started_at = &run.run.as_ref()?.base_sha;
        Some((run.reported_head_sha.as_deref()?, started_at))
    });
    let left = match heads.last() {
        Some((head, _)) if head == fix.head_sha => "it left the head as it was".to_owned(),
        Some((head, started_at)) if head == started_at => {
            format!("its last run found the branch at {head} and left it there")
        }
        Some((head, _)) => format!("it pushed the head {head}"),
        None => "no run of it vouched for a head".to_owned(),
    };
    out.push(format!("{left}\n"));
    if let Some(after) = after {
        out.push(format!(
            "what was wrong after it, on the head {}: {}\n",
            after.head_sha,
            in_words(&after.reason)
        ));
    }
    out.concat()
}

/// Adds `texts` as lines that quote somebody, in at most about `max` bytes.
fn report(out: &mut Vec<String>, what: &str, texts: &[String], max: usize) {
    if texts.is_empty() {
        return;
    }
    let mut text = texts.join("\n");
    link::cut(&mut text, max);
    out.push(format!("{what}:\n{}", quote(&text)));
}

fn in_words(reason: &FixReason) -> String {
    match reason {
        FixReason::Block { judgment_id } => format!("the review {judgment_id} blocks it"),
        FixReason::Checks => "required checks failed".to_owned(),
        FixReason::Conflict => "it conflicts with the integration branch".to_owned(),
        FixReason::QueueRemoval { .. } => {
            "it is green by itself, and the merge queue took it out".to_owned()
        }
    }
}
