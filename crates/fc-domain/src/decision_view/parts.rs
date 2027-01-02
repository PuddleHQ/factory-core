//! The parts of the page of one decision, and the words for people in them.

use super::held::{drafts_after_holds, holds_in_words};
use super::page::{IN_STATUS, Page, TEXT_MAX, TITLE_MAX};
use crate::decision::{
    CarriedBy, Decision, DecisionOption, DecisionSource, DecisionState, DecisionSubject, Draft,
    Entry, Grade, IrreversibleClass, Mark, NoOption, OptionRow, Person, Rating, RulingSource,
    UndoPlan, Whose, listed, quoted, word,
};
use crate::ids::{GoalId, JudgmentId, OptionId, Timestamp};
use crate::model::{BlockedReason, DepCause, DropReason, TaskState};
use crate::needs::Awaited;
use crate::payload::{Agreement, Judged};
use crate::rules::{carry, gate, redesign};
use crate::state::{Job, State, Task};
use serde_json::Number;
use std::collections::BTreeSet;

impl Page<'_> {
    /// The question and all that a person needs to answer it, the command last.
    pub(super) fn body(&mut self, decision: &Decision, in_full: bool) {
        self.question(decision);
        self.about(decision, in_full);
        if let Some((&draft_no, draft)) = decision.drafts.last_key_value() {
            self.draft(decision, draft_no, draft, in_full);
        }
        if !decision.is_closed() {
            self.without_an_answer(decision);
            self.how_to_answer(decision);
        }
    }

    pub(super) fn question(&mut self, decision: &Decision) {
        let newest = decision.newest_draft();
        if let Some((draft_no, _)) = newest {
            self.rest = to_print_whole(decision, draft_no);
        }
        self.quote(newest.map_or(&decision.asked.question, |(_, entry)| &entry.question));
    }

    /// Whose it is, what it is about, and what waits for it.
    pub(super) fn about(&mut self, decision: &Decision, in_full: bool) {
        self.whose(decision);
        self.blank();
        if decision.is_closed() {
            self.how_it_closed(decision);
        }
        self.subject(decision);
        if !decision.is_closed() {
            self.holds_up(decision);
        }
        let is_reworded = decision
            .newest_draft()
            .is_some_and(|(_, entry)| entry.question.trim() != decision.asked.question.trim());
        if in_full && is_reworded {
            self.blank();
            self.say(format!("{} put the question so:", asker(decision)));
            self.quote(&decision.asked.question);
        }
        self.context(decision);
        self.last_hold(decision, in_full);
    }

    fn subject(&mut self, decision: &Decision) {
        let Some(DecisionSubject::Task { task_id }) = decision.asked.subject else {
            return;
        };
        self.say(match decision.asked.source {
            DecisionSource::Result => "The question came up in this task:",
            DecisionSource::Redesign => {
                "The factory could not finish this task as it was planned, and asks how to go on:"
            }
        });
        self.task(task_id);
        let task = self.state.tasks.get(&task_id);
        if let Some(reason) = task.and_then(|task| task.drop.as_ref()) {
            self.say("Whoever dropped the task gave this reason:");
            self.quote_up_to(TEXT_MAX, reason, IN_STATUS);
        }
        if let Some(TaskState::Dropped {
            reason: DropReason::GoalWithdrawn { goal_id },
        }) = task.map(|task| &task.state)
            && let Some(goal) = self.state.goals.get(goal_id)
            && let Some(reason) = &goal.withdrawal
        {
            self.say(format!("Whoever withdrew {goal_id} gave this reason:"));
            self.quote(reason);
        }
        if let Some((_, rows)) = self.state.outlived(decision) {
            let id = &decision.asked.decision_id;
            let who = if rows.is_empty() {
                redesign::needed_by_nobody(id)
            } else {
                let rows = listed(rows.iter());
                format!("An option starts its tasks all the same. The answer is for {rows} alone")
            };
            self.say(format!("{task_id} has ended. {who}."));
        }
        self.closes(decision);
    }

    /// The pull requests that the answer to a redesign closes.
    fn closes(&mut self, decision: &Decision) {
        for to_close in self.state.closed_by_an_answer(decision) {
            let record = to_close.record;
            let (pr, owner) = (&record.pr, record.task_id);
            self.say(format!(
                "Any option closes its pull request {pr} and starts other tasks in the place of \
                 {owner}. The branch of {owner} stays."
            ));
            if to_close.is_reopened {
                self.say(format!("Somebody closed {pr} before, and opened it again."));
            }
            if !to_close.is_a_push {
                continue;
            }
            self.say(if record.head_sha.is_empty() {
                "GitHub has not shown its head yet, so it can be the work of a person.".to_owned()
            } else {
                format!(
                    "No run of the factory reported its head {}, so it can be the work of a person.",
                    record.head_sha
                )
            });
        }
    }

    fn holds_up(&mut self, decision: &Decision) {
        if let Some(ruling) = decision.in_force() {
            let applies = ruling.in_words(&decision.asked.decision_id);
            self.say(format!("No task waits for an answer: {applies}."));
            return;
        }
        let held_up = self.state.holds().of(decision);
        let them = if held_up.waiting.len() == 1 {
            "it"
        } else {
            "them"
        };
        let behind = match held_up.behind.len() {
            0 => String::new(),
            1 => format!(", and 1 more waits for {them}"),
            n => format!(", and {n} more wait for {them}"),
        };
        match held_up.waiting.len() {
            0 => self.say("No task waits for the answer."),
            1 => self.say(format!("1 task waits for the answer{behind}:")),
            n => self.say(format!("{n} tasks wait for the answer{behind}:")),
        }
        for task in held_up.waiting.iter().take(self.named_at_most()) {
            self.task(task.task_id);
        }
        self.and_more(held_up.waiting.len());
        if !held_up.running.is_empty() {
            let running = listed(held_up.running.iter());
            self.say(format!("Running already, and not stopped: {running}."));
        }
    }

    pub(super) fn context(&mut self, decision: &Decision) {
        if !decision.asked.context.trim().is_empty() {
            self.blank();
            self.say(match decision.asked.source {
                DecisionSource::Result => "What the run that asked says about it:",
                DecisionSource::Redesign => "What the factory knows of it:",
            });
            self.quote(&decision.asked.context);
        }
    }

    pub(super) fn draft(
        &mut self,
        decision: &Decision,
        draft_no: u32,
        draft: &Draft,
        in_full: bool,
    ) {
        let entry: &Entry = &draft.entry;
        self.rest = to_print_whole(decision, draft_no);
        for option in &entry.options {
            self.option(decision, draft_no, option, option.id == entry.recommended);
        }
        self.recommendation(draft_no, draft, in_full);
        if !in_full {
            return;
        }
        if let Some(plan) = &entry.undo_plan {
            self.undo_plan(&entry.recommended, plan);
        }
        self.detail(entry);
    }

    pub(super) fn detail(&mut self, entry: &Entry) {
        if !entry.detail_md.trim().is_empty() {
            self.blank();
            self.say("Details for a programmer:");
            self.quote(&entry.detail_md);
        }
    }

    /// Why the draft recommends its option, and what the judge says of that.
    pub(super) fn recommendation(&mut self, draft_no: u32, draft: &Draft, in_full: bool) {
        self.blank();
        self.say(format!(
            "Why draft {draft_no} recommends option {}:",
            named(&draft.entry.recommended)
        ));
        self.quote(&draft.entry.recommendation_why);
        if let Some(judgment_id) = draft.verdict {
            self.verdict(judgment_id, in_full);
        }
    }

    pub(super) fn option(
        &mut self,
        decision: &Decision,
        draft_no: u32,
        option: &DecisionOption,
        is_recommended: bool,
    ) {
        let id = named(&option.id);
        // Each later draft repeats the title, the summary and the rows of this option
        // (F2-J88), so they are the ones that were applied.
        let ruling = decision.ruling.as_ref();
        let ruling = ruling.filter(|ruling| ruling.option_id == option.id && !self.as_posted);
        let applied = match ruling {
            Some(_) if decision.is_closed() => Some("is the answer"),
            Some(ruling) if ruling.suspended => Some("was applied before"),
            Some(_) => Some("applies now"),
            None => None,
        };
        let what = [is_recommended.then_some("is recommended"), applied];
        let what: Vec<&str> = what.into_iter().flatten().collect();
        self.blank();
        self.say(if what.is_empty() {
            format!("Option {id}:")
        } else {
            format!("Option {id}, which {}:", what.join(" and "))
        });
        self.quote(&option.title);
        self.quote(&option.summary);
        self.say(format!("  {}.", effort_in_words(&option.effort_days)));
        match ruling.and_then(|ruling| ruling.carried_by.as_ref()) {
            Some(CarriedBy::Tasks { tasks }) => {
                self.say("  Tasks that it started already:");
                for task_id in tasks.iter().take(self.named_at_most()) {
                    self.task(*task_id);
                }
                self.and_more(tasks.len());
            }
            Some(CarriedBy::WorkOnly) => self.say("  It started no new task."),
            None => self.new_tasks(decision, option),
        }
        let is_contradicted = self.how_to_undo(decision, draft_no, option);
        self.say(if is_contradicted {
            "  What this draft says about it:"
        } else {
            "  The reason:"
        });
        self.quote(&option.why);
    }

    /// Whether and how the option can be undone, by the hardest that anybody found of
    /// it up to this draft. Returns whether that is more than the draft says (F2-J120).
    fn how_to_undo(&mut self, decision: &Decision, draft_no: u32, option: &DecisionOption) -> bool {
        let earlier = decision.classes_before(draft_no, &option.id);
        let judges = self.judges_on(decision, draft_no, &option.id);
        let by_judge = |rating| judges.iter().find(|(_, found)| *found == rating);
        let own = option.irreversible_class;
        if let Some(class) = own {
            self.say(format!(
                "  It cannot be undone, because {}.",
                class_in_words(class)
            ));
        }
        for (no, class) in &earlier {
            let why = class_in_words(*class);
            self.say(if own.is_some() {
                format!("  Draft {no} also found that {why}.")
            } else {
                format!(
                    "  Draft {no} found that it cannot be undone, because {why}. This draft does \
                     not say so."
                )
            });
        }
        let irreversible = by_judge(Rating::Irreversible).filter(|_| own.is_none());
        if let Some((no, _)) = irreversible {
            self.say(format!(
                "  The judge of draft {no} found that it cannot be undone. This draft does not say so."
            ));
        }
        let grade = decision.grade(draft_no, &option.id);
        let grade = grade.unwrap_or(option.reversibility);
        let is_regraded = grade != option.reversibility;
        let fundamental = by_judge(Rating::Fundamental).filter(|_| grade != Grade::Fundamental);
        if let Some((no, _)) = fundamental {
            self.say(format!(
                "  The judge of draft {no} found that it is {}. This draft does not say so.",
                grade_in_words(Grade::Fundamental)
            ));
        }
        let is_contradicted =
            !earlier.is_empty() || irreversible.is_some() || fundamental.is_some();
        let has_harder = own.is_some() || is_contradicted;
        if !has_harder || grade == Grade::Fundamental {
            self.say(format!("  It is {}.", grade_in_words(grade)));
        }
        if is_regraded {
            self.say("  An earlier draft found that, and no later one can take it back.");
        }
        is_contradicted || is_regraded
    }

    /// What the judges of this draft and of the ones before it found of the option,
    /// with the draft of each, the oldest first.
    fn judges_on(
        &self,
        decision: &Decision,
        draft_no: u32,
        option_id: &OptionId,
    ) -> Vec<(u32, Rating)> {
        let found = |(&no, draft): (&u32, &Draft)| {
            let judgment = draft.verdict.and_then(|id| self.state.judgments.get(&id));
            let Some(Judged::DecisionDefault {
                rated,
                irreversible_options,
                ..
            }) = judgment.map(|judgment| &judgment.judged)
            else {
                return None;
            };
            if irreversible_options.contains(option_id) {
                return Some((no, Rating::Irreversible));
            }
            let rated = rated.filter(|_| draft.entry.recommended == *option_id);
            Some((no, rated?))
        };
        let drafts = decision.drafts.range(..=draft_no);
        drafts.filter_map(found).collect()
    }

    fn new_tasks(&mut self, decision: &Decision, option: &DecisionOption) {
        let rows = &option.rows;
        if rows.is_empty() {
            self.say("  It starts no new task.");
            return;
        }
        self.say("  New tasks that it starts:");
        if self.as_posted {
            self.rows_in_full(rows, &carry::goals(self.state, decision, option));
            return;
        }
        let rest = self.rest.clone();
        for row in rows.iter().take(self.named_at_most()) {
            self.quote_up_to(TITLE_MAX, &row.name, &rest);
        }
        self.and_more(rows.len());
    }

    /// `goals` has the goal that each row gets, which can be another one than the draft names.
    fn rows_in_full(&mut self, rows: &[OptionRow], goals: &[Option<GoalId>]) {
        for (row, goal) in rows.iter().zip(goals) {
            self.quote(&row.name);
            let goal = goal.map_or_else(|| "maintenance".to_owned(), |goal| goal.to_string());
            let tags = row.required_tags.iter().map(ToString::to_string).collect();
            for (what, list) in [
                ("Its key in this draft", vec![row.key.clone()]),
                ("What it does", vec![row.text.clone()]),
                ("Files that it changes", row.footprint.files.clone()),
                ("Its area", vec![row.footprint.area.clone()]),
                ("What its host needs", tags),
                ("Tasks and keys that it waits for", row.deps.clone()),
                ("Its goal", vec![goal]),
            ] {
                self.quoted_list(&format!("    {what}"), &list);
            }
        }
    }

    /// Nothing when the list has no text.
    fn quoted_list(&mut self, what: &str, list: &[String]) {
        if list.iter().any(|item| !item.trim().is_empty()) {
            self.say(format!("{what}:"));
            for item in list {
                self.quote(item);
            }
        }
    }

    /// The judging pass of a draft, if the core has its record.
    fn verdict(&mut self, judgment_id: JudgmentId, in_full: bool) {
        let judgment = self.state.judgments.get(&judgment_id);
        let Some(Judged::DecisionDefault {
            subject,
            verdict,
            rated,
            evidence,
            reason,
            ..
        }) = judgment.map(|judgment| &judgment.judged)
        else {
            return;
        };
        let found = match verdict {
            Agreement::Agree => "agrees with the recommendation",
            Agreement::Disagree => "does not agree with the recommendation",
            Agreement::Unsure => "is not sure about the recommendation",
            Agreement::Failed => "did not finish, so nobody checked the recommendation",
        };
        self.blank();
        self.say(format!(
            "The judge of draft {} {found} (judgment {judgment_id}). The reason:",
            subject.draft_no
        ));
        self.quote(reason);
        if let Some(rated) = rated {
            self.say(format!(
                "  It rates the recommended option as {}.",
                rating_in_words(*rated)
            ));
        }
        if in_full && !evidence.is_empty() {
            self.say("  What it looked at:");
            for item in evidence.iter() {
                self.quote(item);
            }
        }
        if let Some(flag) = self.state.judgment_flags.get(&judgment_id) {
            self.say(format!(
                "  The {} flagged this judgment as wrong. The reason:",
                flag.by.name()
            ));
            self.quote(&flag.reason);
        }
    }

    pub(super) fn undo_plan(&mut self, recommended: &OptionId, plan: &UndoPlan) {
        self.blank();
        self.say(format!(
            "How option {} would be undone:",
            named(recommended)
        ));
        for (what, list) in [
            ("files to change back", &plan.files),
            ("configuration to change back", &plan.config),
            ("settings of the factory to change back", &plan.knobs),
            ("pull requests to revert", &plan.prs),
        ] {
            self.quoted_list(&format!("  {what}"), list);
        }
        if self.as_posted && !plan.rows.is_empty() {
            self.say("  tasks that do it:");
            // An undo has no goal (F2-J179).
            self.rows_in_full(&plan.rows, &vec![None; plan.rows.len()]);
        } else {
            let names: Vec<String> = plan.rows.iter().map(|row| row.name.clone()).collect();
            self.quoted_list("  tasks that do it", &names);
        }
    }

    /// Nothing for a duplicate: the one that replaced it is somebody's now.
    fn whose(&mut self, decision: &Decision) {
        if decision.superseded_by().is_some() {
            return;
        }
        self.blank();
        self.say(format!("{}.", self.state.whose_in_words(decision)));
        if matches!(decision.state, DecisionState::Held { .. }) {
            self.say(format!("{}.", decision.state_in_words()));
        }
        for (what, Mark { by, reason }, at) in marks(decision) {
            self.say(format!(
                "The mark `{what}` comes from {}, at {}. The reason:",
                by.in_words(),
                self.time(at)
            ));
            self.quote(reason);
        }
        if decision.whose() == Whose::Driver && !decision.is_closed() {
            self.say(
                "Nobody found that it sets the direction or that it cannot be undone. So the \
                 driver can answer it, and the user can too.",
            );
        }
    }

    pub(super) fn without_an_answer(&mut self, decision: &Decision) {
        let nothing = self.if_nobody_answers(decision);
        self.blank();
        self.say(format!("If nobody answers: {nothing}."));
        if let DecisionState::Held { until } = decision.state {
            self.held_on(decision, until);
        }
    }

    fn if_nobody_answers(&self, decision: &Decision) -> String {
        let id = &decision.asked.decision_id;
        if let Some(ruling) = &decision.ruling {
            let applies = ruling.in_words(id);
            return if ruling.suspended {
                format!(
                    "{applies}. Tasks that have not started stand still, and running ones go on"
                )
            } else {
                format!("{applies}. It goes on applying")
            };
        }
        if let DecisionState::Held { until } = decision.state {
            return format!(
                "it is held until {until} has ended. {}. Nothing is chosen before that",
                decision.to_get_a_draft()
            );
        }
        let newest = decision.newest_draft().map(|(draft_no, _)| draft_no);
        let is_the_users = decision.whose() == Whose::User && newest.is_some();
        let can_apply = gate::follows_if_judged(self.state, decision, self.reader.defaults_apply);
        match self.state.awaited(decision) {
            Awaited::Draft(draft_no) if !is_the_users => {
                format!("nothing is chosen before draft {draft_no} is written")
            }
            Awaited::NewDraft { .. } if !is_the_users => format!(
                "nothing happens until somebody orders a new draft: `core decision redraft {id}`"
            ),
            Awaited::Verdict(draft_no) if can_apply && newest == Some(draft_no) => format!(
                "the recommended option can apply by itself if the judge of draft {draft_no} agrees. \
                 Otherwise {id} stays open"
            ),
            Awaited::Verdict(draft_no) if can_apply => {
                format!("nothing is chosen before the judge of draft {draft_no} has finished")
            }
            Awaited::Draft(_)
            | Awaited::NewDraft { .. }
            | Awaited::Verdict(_)
            | Awaited::Answer => format!(
                "nothing is chosen, and {id} stays open for as long as it takes. Only the tasks \
                 that wait for it stand still"
            ),
        }
    }

    /// What a person has to know before they answer, and the command for each option on a
    /// line of its own to copy.
    pub(super) fn how_to_answer(&mut self, decision: &Decision) {
        let by = self.reader.person;
        let id = &decision.asked.decision_id;
        self.blank();
        let Some((newest, entry)) = decision.newest_draft() else {
            let failed = self.failed_draft(decision).unwrap_or_default();
            let go_on = self.state.how_to_go_on(decision, by);
            self.say(format!("{failed}{go_on}."));
            return;
        };
        let ruled = decision.ruling.as_ref().map(|ruling| &ruling.option_id);
        if let Some(ruling) = &decision.ruling {
            let ruled = &ruling.option_id;
            let applies = if ruling.suspended {
                "was applied before"
            } else {
                "applies already"
            };
            let ruled_id = named(ruled);
            let recommended = named(&entry.recommended);
            let later = if entry.recommended == *ruled {
                "To choose another one later, do not answer now".to_owned()
            } else {
                format!(
                    "Draft {newest} recommends option {recommended}: to choose {recommended} \
                     later, do not answer now"
                )
            };
            self.say(format!(
                "Only option {ruled_id} can be chosen now. It {applies}, and no other option can \
                 replace it yet. {later}."
            ));
        }
        let options = entry.options.iter().map(|option| &option.id);
        let options = options.filter(|id| ruled.is_none_or(|ruled| ruled == *id));
        let (own, others): (Vec<&OptionId>, Vec<&OptionId>) =
            options.partition(|id| decision.takes_answer(by, Some(id)));
        let is_unrated = matches!(decision.whose(), Whose::Unrated(_));
        let (of_the_user, unrated): (Vec<&OptionId>, Vec<&OptionId>) = others
            .into_iter()
            .partition(|id| !is_unrated || decision.is_fundamental(id));
        self.say("An answer is final.");
        self.commands(decision, &own, "To answer, run");
        if !unrated.is_empty() {
            let wait = self.until_it_is_rated(decision);
            self.say(format!("{wait}, only the user can answer."));
            self.commands(decision, &unrated, "With the user's own token, run");
        }
        if !of_the_user.is_empty() {
            let them = options_in_words(&of_the_user);
            self.say(format!("Only the user can choose {them}."));
            self.commands(decision, &of_the_user, "With the user's own token, run");
        }
        self.at_terminal("  Add `--note <text>` to tell something to the tasks that carry it out.");
        self.or_a_new_draft(decision, !unrated.is_empty());
        if decision.state == DecisionState::Defaulted {
            self.say(format!(
                "To stop it until the user answers, run `core decision mark-fundamental {id} \
                 --reason <why>`."
            ));
        }
    }

    /// What the driver does first about a decision that nobody has rated.
    fn until_it_is_rated(&self, decision: &Decision) -> String {
        match self.state.awaited(decision) {
            Awaited::Draft(draft_no) => {
                format!("Wait for the drafter of draft {draft_no}. Until it is rated")
            }
            Awaited::Verdict(draft_no) => {
                format!("Wait for the judge of draft {draft_no}. Until it has finished")
            }
            Awaited::NewDraft { .. } | Awaited::Answer => {
                format!("{}. Until it is rated", decision.to_get_a_draft())
            }
        }
    }

    fn commands(&mut self, decision: &Decision, options: &[&OptionId], lead: &str) {
        match options.len() {
            0 => return,
            1 => self.at_terminal(format!("{lead} this:")),
            _ => self.at_terminal(format!("{lead} one of these:")),
        }
        for id in options {
            self.command(&decision.answer_command(Some(id)));
            if word(id).is_none() {
                self.at_terminal(format!(
                    "  <option> is {} here: quote it as your shell needs.",
                    quoted(id)
                ));
            }
        }
    }

    /// A sentence when the drafter of the draft that the decision waits for failed.
    fn failed_draft(&self, decision: &Decision) -> Option<String> {
        match self.state.awaited(decision) {
            Awaited::NewDraft { failed } => Some(format!("Draft {failed} failed. ")),
            Awaited::Draft(_) | Awaited::Verdict(_) | Awaited::Answer => None,
        }
    }

    /// Whether a new draft is on its way or can be ordered. `is_said`: the lines
    /// above say already how to get one.
    fn or_a_new_draft(&mut self, decision: &Decision, is_said: bool) {
        let id = &decision.asked.decision_id;
        if let Awaited::Draft(draft_no) = self.state.awaited(decision) {
            self.say(format!("Draft {draft_no} is being written."));
            return;
        }
        let failed = self.failed_draft(decision);
        if is_said && failed.is_some() {
            return;
        }
        // A held decision gets no other draft before its task has ended. Every draft has
        // to offer the option of a ruling, and no other can be chosen yet.
        if decision.state != DecisionState::Open || decision.ruling.is_some() {
            if let Some(failed) = failed {
                self.say(format!("{failed}{}.", decision.to_get_a_draft()));
            }
            return;
        }
        let failed = failed.unwrap_or_default();
        let keeps = if self.reader.person == Person::Driver && decision.whose() == Whose::User {
            " It keeps every option of this draft."
        } else {
            ""
        };
        self.say(format!(
            "{failed}If no option fits, `core decision redraft {id}` orders a new draft.{keeps}"
        ));
        let steer = if self.state.why_no_research(decision).is_none() {
            format!(
                "To have another idea looked into first, run `core decision steer {id} \
                 \"<proposal>\"`. "
            )
        } else {
            String::new()
        };
        self.say(format!(
            "{steer}To let a task end first, run `core decision defer {id} --until <task>`. A new \
             draft is then made from what that task left."
        ));
    }

    // ---------- what happened ----------

    fn how_it_closed(&mut self, decision: &Decision) {
        self.say(format!(
            "{} is closed: {}.",
            decision.asked.decision_id,
            decision.how_it_closed()
        ));
        if let Some(by) = decision.superseded_by() {
            self.say(format!("`core decision show {by}` prints that one."));
        }
        if let DecisionState::Answered {
            no_option: Some(NoOption::Withdrawn { reason, .. }),
        } = &decision.state
        {
            self.say("The reason:");
            self.quote(reason);
        }
        if let Some(RulingSource::Answer {
            note: Some(note), ..
        }) = decision.ruling.as_ref().map(|ruling| &ruling.source)
        {
            self.say("The note with the answer:");
            self.quote(note);
        }
        if let Some(goes_on) = self.state.still_looking_into(&decision.asked.decision_id) {
            self.say(format!("{goes_on}."));
        }
    }

    pub(super) fn history(&mut self, decision: &Decision) {
        let dates = &decision.dates;
        let mut happened = vec![(dates.raised, raised(self.state, decision))];
        // The end of the hold says so in its own words.
        let after_a_hold: BTreeSet<u32> = drafts_after_holds(decision).collect();
        let ordered_by = decision.ordered_by.iter();
        for (draft_no, by) in ordered_by.filter(|(no, _)| !after_a_hold.contains(no)) {
            let at = dates.ordered.get(draft_no).copied();
            let ordered = format!("the {} ordered draft {draft_no}", by.name());
            happened.extend(at.map(|at| (at, ordered)));
        }
        for (draft_no, draft) in &decision.drafts {
            let written = format!("draft {draft_no} was written by job {}", draft.job_id);
            happened.push((draft.posted_at, written));
            let judged = format!("the judge of draft {draft_no} ended");
            happened.extend(draft.judged_at.map(|at| (at, judged)));
        }
        for (what, mark, at) in marks(decision) {
            happened.push((at, format!("{} marked it as {what}", mark.by.in_words())));
        }
        happened.extend(holds_in_words(self.state, decision));
        if let Some(at) = dates.defaulted {
            happened.push((at, "the recommended option applied by default".to_owned()));
        }
        if let Some(at) = dates.closed {
            let source = decision.ruling.as_ref().map(|ruling| &ruling.source);
            happened.push((
                at,
                match source {
                    Some(RulingSource::Answer { by, .. }) => {
                        format!(
                            "the {} answered, and {}",
                            by.name(),
                            decision.how_it_closed()
                        )
                    }
                    Some(RulingSource::Default { .. }) | None => {
                        format!("it was closed: {}", decision.how_it_closed())
                    }
                },
            ));
        }
        happened.sort_by_key(|(at, _)| *at);
        self.blank();
        self.say("What happened:");
        for (at, what) in happened {
            self.say(format!("  {} {what}", self.time(at)));
        }
    }
}

fn marks(decision: &Decision) -> impl Iterator<Item = (&'static str, &Mark, Timestamp)> {
    let dates = &decision.dates;
    let marks = [
        ("fundamental", &decision.fundamental, dates.fundamental),
        ("irreversible", &decision.irreversible, dates.irreversible),
    ];
    let marks = marks.into_iter();
    marks.filter_map(|(what, mark, at)| Some((what, mark.as_ref()?, at?)))
}

/// Who put the question first.
pub(super) fn asker(decision: &Decision) -> &'static str {
    match decision.asked.source {
        DecisionSource::Result => "The run that asked",
        DecisionSource::Redesign => "The factory",
    }
}

fn raised(state: &State, decision: &Decision) -> String {
    let Some(raised_by) = decision.asked.raised_by else {
        return "the core asked the question".to_owned();
    };
    let job = state.jobs.get(&raised_by.job_id);
    let of = job.and_then(Job::task_id);
    let of = of.map_or_else(String::new, |task_id| format!(" of {task_id}"));
    format!("a run{of} asked the question (job {})", raised_by.job_id)
}

pub(super) fn to_print_whole(decision: &Decision, draft_no: u32) -> String {
    let id = &decision.asked.decision_id;
    format!("`core decision show {id} --draft {draft_no}` prints the whole text")
}

/// An option in a sentence of the core. An id that is no plain word is a text of
/// a run.
fn named(id: &OptionId) -> String {
    word(id).map_or_else(|| quoted(id), str::to_owned)
}

/// "option A", or "options A, B".
fn options_in_words(ids: &[&OptionId]) -> String {
    let several = if ids.len() == 1 { "" } else { "s" };
    let ids: Vec<String> = ids.iter().map(|id| named(id)).collect();
    format!("option{several} {}", listed(ids.iter()))
}

pub(super) fn state_in_words(state: &State, task: &Task) -> String {
    let for_an_old_option = state.replaced_in_words(task.task_id);
    let for_an_old_option = for_an_old_option.map_or_else(String::new, |it| format!(" for {it}"));
    match &task.state {
        TaskState::Queued { .. } => "queued".to_owned(),
        TaskState::Running => format!("running{for_an_old_option}"),
        TaskState::Paused { .. } => "paused".to_owned(),
        TaskState::Blocked {
            reason: BlockedReason::Redesign,
        } => "blocked until it has a new plan".to_owned(),
        TaskState::Blocked {
            reason:
                BlockedReason::RelaunchCap
                | BlockedReason::NotReproducible { .. }
                | BlockedReason::Duplicate { .. },
        } => "blocked".to_owned(),
        TaskState::Done { .. } => match state.successors(task) {
            None | Some((_, DepCause::RulingReplaced)) => format!("done{for_an_old_option}"),
            Some((by, _)) => {
                let go = if by.len() == 1 { "goes" } else { "go" };
                format!("ended, and {} {go} on with its work", listed(by.iter()))
            }
        },
        TaskState::Dropped {
            reason: DropReason::User,
        } => "dropped by a person".to_owned(),
        TaskState::Dropped {
            reason: DropReason::DuplicateOf { task_id },
        } => format!("dropped, because {task_id} does the same"),
        TaskState::Dropped {
            reason: DropReason::PrClosed,
        } => "dropped, because its pull request was closed".to_owned(),
        TaskState::Dropped {
            reason: DropReason::Redesign,
        } => "dropped, because the task that it repaired has to have a new plan".to_owned(),
        TaskState::Dropped {
            reason: DropReason::RulingReplaced { decision_id },
        } => {
            format!("dropped, because another option of {decision_id} replaced the one it was for")
        }
        TaskState::Dropped {
            reason: DropReason::GoalWithdrawn { goal_id },
        } => format!("dropped, because its goal {goal_id} was withdrawn"),
    }
}

/// A day of a run of the factory has 24 hours (F2-J143).
fn effort_in_words(days: &Number) -> String {
    let days = days.as_f64().unwrap_or_default();
    if days <= 0.0 {
        return "It takes no work".to_owned();
    }
    let minutes = (days * 24.0 * 60.0).round();
    let hours = (minutes / 60.0).round();
    let (count, unit) = if minutes < 60.0 {
        (minutes.max(1.0), "minute")
    } else if hours < 24.0 {
        (hours, "hour")
    } else {
        (days.max(1.0), "day")
    };
    let count = count.to_string();
    let plural = if count == "1" { "" } else { "s" };
    format!("It takes the factory about {count} {unit}{plural}")
}

fn grade_in_words(grade: Grade) -> &'static str {
    match grade {
        Grade::Easy => "easy to undo later: one small change takes it back",
        Grade::Moderate => {
            "some work to undo later: it takes several changes, or work that was built on it \
             has to be done again"
        }
        Grade::Fundamental => {
            "hard to undo later: it sets the direction, so to undo it is to start that part \
             over"
        }
    }
}

fn rating_in_words(rating: Rating) -> &'static str {
    match rating {
        Rating::Easy => grade_in_words(Grade::Easy),
        Rating::Moderate => grade_in_words(Grade::Moderate),
        Rating::Fundamental => grade_in_words(Grade::Fundamental),
        Rating::Irreversible => "something that cannot be undone",
    }
}

fn class_in_words(class: IrreversibleClass) -> &'static str {
    match class {
        IrreversibleClass::Outward => "it reaches people outside the factory",
        IrreversibleClass::Paid => "it spends money",
        IrreversibleClass::UserData => "it can delete or change what users have stored",
        IrreversibleClass::SecurityModel => "it changes how the product is protected",
        IrreversibleClass::Credentials => "it uses or changes passwords, keys or other secrets",
    }
}
