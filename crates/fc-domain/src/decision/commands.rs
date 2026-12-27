//! What the core checks before it records a command on a decision (flow 2 §8.1
//! and §11). The writer asks before the tick of the command, and again after it
//! in the transaction that records it, so nothing comes between. A refusal says
//! whose the decision is, and names only commands that this core has.

use super::{
    ClosedAs, Decision, DecisionState, DecisionSubject, Entry, Grade, Mark, MarkedBy, NoOption,
    Person, Ruling, Whose, is_word,
};
use crate::edges::EdgeState;
use crate::goal::Behind;
use crate::ids::{DecisionId, OptionId, TaskId};
use crate::model::{TaskSource, TaskState, Until};
use crate::needs::Awaited;
use crate::payload::{
    DecisionAnswered, DecisionDeferred, DecisionMarked, DecisionRedraft, DecisionSteered,
    DecisionWithdrawn, JudgmentFlagged,
};
use crate::rules::drafts;
use crate::state::{Refused, State};
use std::fmt::Display;

/// The most ids that a refusal lists.
const LISTED: usize = 10;

impl State {
    pub(crate) fn can_answer(&self, e: &DecisionAnswered) -> Result<(), Refused> {
        let decision = self.undecided(&e.decision_id)?;
        let id = &e.decision_id;
        let whose = self.whose_in_words(decision);
        let has_failed = drafts::has_failed(self, id);
        let Some((newest, entry)) = decision.newest_draft() else {
            let wait = if has_failed {
                decision.to_get_a_draft()
            } else {
                "Wait for the draft".to_owned()
            };
            let withdraw = if self.rows_that_need(id).next().is_none() {
                format!(" To end the question, {}.", decision.to_withdraw(e.by))
            } else {
                String::new()
            };
            return refuse(format!(
                "{id} has no draft yet, so there is no option to choose. {whose}. {wait}.{withdraw}"
            ));
        };
        if e.draft_no != newest {
            return refuse(format!(
                "the answer names draft {} of {id}, and the newest is draft {newest}: an answer \
                 counts only for the newest. {whose}. Read draft {newest}. Then {}",
                e.draft_no,
                decision.to_answer(e.by, None)
            ));
        }
        if entry.option(&e.option_id).is_none() {
            let options = entry.options.iter().map(|option| quoted(&option.id));
            return refuse(format!(
                "draft {newest} of {id} has no option {}: it has {}. {whose}. To answer it, {}",
                quoted(&e.option_id),
                listed(options),
                decision.to_answer(e.by, None)
            ));
        }
        if let Some(ruling) = &decision.ruling
            && ruling.option_id != e.option_id
        {
            return refuse(format!(
                "replacing a ruling is not built yet: {}. {whose}. To keep it, {}. To choose \
                 another option later, leave {id} open",
                ruling.in_words(id),
                decision.to_answer(e.by, None)
            ));
        }
        if decision.takes_answer(e.by, Some(&e.option_id)) {
            return Ok(());
        }
        let ask = decision.to_answer(e.by, Some(&e.option_id));
        let only_the_user = format!(
            "a draft of {id} graded option {} fundamental, so only the user can choose it, \
             whatever a later draft says. {whose}",
            quoted(&e.option_id)
        );
        refuse(match decision.whose() {
            Whose::User => format!("{whose}, so the driver cannot answer it. To go on, {ask}"),
            Whose::Driver => {
                format!("{only_the_user} for every other option. Choose another one, or {ask}")
            }
            Whose::Unrated(_) if decision.is_fundamental(&e.option_id) => {
                format!("{only_the_user}. To choose it, {ask}")
            }
            Whose::Unrated(_) => format!(
                "{whose}. Until then only the user can answer it. {}, or {ask}",
                decision.to_get_a_rating(has_failed)
            ),
        })
    }

    pub(crate) fn can_withdraw(&self, e: &DecisionWithdrawn) -> Result<(), Refused> {
        let decision = self.undecided(&e.decision_id)?;
        let id = &e.decision_id;
        let whose = self.whose_in_words(decision);
        let has_failed = drafts::has_failed(self, id);
        if let Some(ruling) = &decision.ruling {
            return refuse(format!(
                "{id} cannot be withdrawn: {}. {whose}. To keep that option, {}",
                ruling.in_words(id),
                decision.to_answer(e.by, None)
            ));
        }
        let rows: Vec<TaskId> = self.rows_that_need(id).map(|row| row.task_id).collect();
        if let Some(first) = rows.first() {
            let answer = if !decision.drafts.is_empty() {
                format!("To answer it, {}", decision.to_answer(e.by, None))
            } else if has_failed {
                decision.to_get_a_draft()
            } else {
                "Wait for its draft".to_owned()
            };
            let withdraw = if decision.is_settled_by(e.by) {
                format!(
                    "To withdraw it, end each of those tasks first, as with `core task drop \
                     {first} --reason <why>`"
                )
            } else {
                "Only the user can withdraw it, after those tasks have ended".to_owned()
            };
            return refuse(format!(
                "{id} cannot be withdrawn while a task that has not ended needs its answer: {}. \
                 {whose}. {answer}. {withdraw}",
                listed(rows.iter())
            ));
        }
        if decision.is_settled_by(e.by) {
            return Ok(());
        }
        let ask = decision.to_withdraw(e.by);
        refuse(if decision.whose() == Whose::User {
            format!("{whose}, so the driver cannot withdraw it. To go on, {ask}")
        } else {
            format!(
                "{whose}. Until then only the user can withdraw it. {}, or {ask}",
                decision.to_get_a_rating(has_failed)
            )
        })
    }

    pub(crate) fn can_mark_fundamental(&self, e: &DecisionMarked) -> Result<(), Refused> {
        self.can_mark(e, "fundamental", |decision| decision.fundamental.as_ref())
    }

    pub(crate) fn can_mark_irreversible(&self, e: &DecisionMarked) -> Result<(), Refused> {
        self.can_mark(e, "irreversible", |decision| decision.irreversible.as_ref())
    }

    /// A mark only ever takes a decision from the driver to the user, so
    /// everybody may give one (F2-J80).
    fn can_mark(
        &self,
        e: &DecisionMarked,
        what: &str,
        mark_of: impl Fn(&Decision) -> Option<&Mark>,
    ) -> Result<(), Refused> {
        let decision = self.undecided(&e.decision_id)?;
        let Some(mark) = mark_of(decision) else {
            return Ok(());
        };
        refuse(format!(
            "{} made {} {what} already, and a second mark changes nothing. {}",
            mark.by.in_words(),
            e.decision_id,
            self.standing(&e.decision_id, e.by)
        ))
    }

    /// Everybody may order a draft: neither field is ever cleared (§8.1). But each
    /// order cancels the drafter before it, so the driver could keep the first draft
    /// away for ever, or one that the user ordered (F2-J87).
    pub(crate) fn can_redraft(&self, e: &DecisionRedraft) -> Result<(), Refused> {
        let decision = self.undecided(&e.decision_id)?;
        let id = &e.decision_id;
        let whose = self.whose_in_words(decision);
        let answer = decision.to_answer(e.by, None);
        let draft_no = decision.drafts_ordered;
        let is_the_first = decision.newest_draft().is_none();
        let is_the_users = decision.awaited_draft().is_some()
            && decision.ordered_by.get(&draft_no) == Some(&Person::User);
        match (&decision.state, &decision.ruling) {
            (DecisionState::Held { until }, _) => refuse(format!(
                "{id} waits for {until}, so no new draft can be ordered. {whose}. {}. To answer it \
                 before that, {answer}",
                decision.to_get_a_draft()
            )),
            (DecisionState::Defaulted, Some(ruling)) => refuse(format!(
                "no new draft of {id} can be ordered while its default applies: {}. {whose}. To \
                 keep it, {answer}. To stop it and give the decision to the user, run `core \
                 decision mark-fundamental {id} --reason <why>`",
                ruling.in_words(id)
            )),
            _ if e.by == Person::Driver
                && (is_the_first || is_the_users)
                && !drafts::has_failed(self, id) =>
            {
                let what = if is_the_first {
                    format!("{id} has no draft yet")
                } else {
                    format!("the user ordered draft {draft_no} of {id}")
                };
                refuse(format!(
                    "{what}, and the drafter of draft {draft_no} has not finished, so the driver \
                     cannot order another one. {whose}. Wait for the draft, or {}",
                    run_or_ask(false, &format!("core decision redraft {id}"))
                ))
            }
            _ => Ok(()),
        }
    }

    /// Everybody may propose something else, whoever's the decision is: it stays that
    /// person's (§8.1). That the task for it could never start is told first, as for a
    /// deferral.
    pub(crate) fn can_steer(&self, e: &DecisionSteered) -> Result<(), Refused> {
        let id = &e.decision_id;
        if let Some(why) = self.why_no_research(self.undecided(id)?) {
            return refuse(format!("{why}. {}", self.standing(id, e.by)));
        }
        let command = format!("core decision steer {id} \"<proposal>\"");
        self.can_hold(id, e.by, &command)
    }

    /// The task has not ended and does not wait for the decision (§2, F2-J9). That is
    /// told first: with another task than this one, the command never works.
    pub(crate) fn can_defer(&self, e: &DecisionDeferred) -> Result<(), Refused> {
        let (id, until) = (&e.decision_id, e.until);
        self.undecided(id)?;
        if let Some(why) = self.why_not_until(id, until) {
            return refuse(format!("{why}. {}", self.standing(id, e.by)));
        }
        let command = format!("core decision defer {id} --until {until}");
        self.can_hold(id, e.by, &command)
    }

    /// Why the decision cannot wait for the task. `None` when it can.
    fn why_not_until(&self, id: &DecisionId, until: TaskId) -> Option<String> {
        if !self.tasks.contains_key(&until) {
            return Some(format!("{until} is not a task, so {id} cannot wait for it"));
        }
        let Some(last) = self.last_successor(until) else {
            return Some(format!(
                "{until} {}, and no single task has its work now, so {id} cannot wait for it",
                self.gone_with_an_option(until)
            ));
        };
        let (last, it) = match self.edge_state(until, Until::Done) {
            EdgeState::Moves { .. } => (last, format!("{until} handed its work to {last}, which")),
            EdgeState::Met | EdgeState::Lost | EdgeState::Waiting => (until, until.to_string()),
        };
        match self.edge_state(last, Until::Done) {
            EdgeState::Met => Some(format!(
                "{it} is done already, so {id} has nothing to wait for"
            )),
            EdgeState::Lost => Some(format!(
                "{it} has ended, and no task does its work, so {id} cannot wait for it"
            )),
            EdgeState::Moves { .. } | EdgeState::Waiting => match self.behind(last, id) {
                Some(Behind::Itself) => Some(format!(
                    "{it} waits for {id} itself, by its own needs or through other tasks, so \
                     neither would ever go on. Name another task"
                )),
                Some(Behind::Milestone(never)) => Some(format!(
                    "{it} waits for {}, by its own goal or through other tasks. {}, so neither \
                     would ever go on. Name another task",
                    never.milestone.milestone_id,
                    never.in_words(id)
                )),
                None => (last != until)
                    .then(|| format!("{last} goes on with the work of {until}. Name that one")),
            },
        }
    }

    /// Why no task can look into a proposal for the decision: it would be of the goal of the
    /// task that asked, and wait for a milestone that waits for the decision.
    pub(crate) fn why_no_research(&self, decision: &Decision) -> Option<String> {
        let id = &decision.asked.decision_id;
        let DecisionSubject::Task { task_id } = decision.asked.subject.as_ref()?;
        let subject = self.tasks.get(task_id)?;
        let goal = self.open_goal(subject)?;
        let (place, _) = self.awaited_by_goal(goal)?;
        let never = self.never_reached(place, id)?;
        Some(format!(
            "a task that looks into the proposal would be of {goal}, as {task_id} is, and wait \
             for {}. {}, so neither would ever go on",
            never.milestone.milestone_id,
            never.in_words(id)
        ))
    }

    /// Whether a person can hold the decision now. The end of a hold orders a draft,
    /// which cancels the drafter before it. So the driver cannot hold one while a draft
    /// that the user ordered is still to come (F2-J87, F2-J146).
    fn can_hold(&self, id: &DecisionId, by: Person, command: &str) -> Result<(), Refused> {
        let decision = self.undecided(id)?;
        let whose = self.whose_in_words(decision);
        let answer = decision.to_answer(by, None);
        let draft_no = decision.drafts_ordered;
        let has_failed = drafts::has_failed(self, id);
        let is_the_users = decision.awaited_draft().is_some()
            && decision.ordered_by.get(&draft_no) == Some(&Person::User);
        match (&decision.state, &decision.ruling) {
            (DecisionState::Held { until }, _) => refuse(format!(
                "{id} waits for {until} already, and it can wait for one task at a time. {whose}. \
                 {}. To answer it before that, {answer}",
                decision.to_get_a_draft()
            )),
            (DecisionState::Raised, _) => refuse(format!(
                "{id} has no draft yet, so there is nothing to hold. {whose}. {}",
                if has_failed {
                    decision.to_get_a_draft()
                } else {
                    "Wait for the draft".to_owned()
                }
            )),
            (DecisionState::Defaulted, Some(ruling)) => refuse(format!(
                "{id} cannot wait for a task while its default applies: {}. {whose}. To keep it, \
                 {answer}. To stop it and give the decision to the user, run `core decision \
                 mark-fundamental {id} --reason <why>`",
                ruling.in_words(id)
            )),
            (_, Some(ruling)) => refuse(format!(
                "{id} cannot wait for a task: {}. {whose}. Only that option can be chosen now, so \
                 a new draft would change nothing. To choose it, {answer}",
                ruling.in_words(id)
            )),
            _ if by == Person::Driver && is_the_users && !has_failed => refuse(format!(
                "the user ordered draft {draft_no} of {id}, and its drafter has not finished, so \
                 the driver cannot hold {id}. {whose}. Wait for the draft, or {}",
                run_or_ask(false, command)
            )),
            _ => Ok(()),
        }
    }

    /// The tasks that looked into a proposal for the decision and have not ended. They
    /// go on after its answer (§8), so a person has to hear of them.
    #[must_use]
    pub fn still_looking_into(&self, id: &DecisionId) -> Option<String> {
        let is_for_it = |source: &TaskSource| matches!(source, TaskSource::Steer { decision_id } if decision_id == id);
        let mut rows = self.tasks.values();
        let row = rows.find(|row| is_for_it(&row.source) && !row.state.is_terminal())?;
        let task_id = row.task_id;
        let others = self.others_that_wait_for(task_id, id);
        if !others.is_empty() {
            return Some(format!(
                "{task_id} still looks into the proposal for {id}. Other work waits for {task_id}: {}",
                listed(others.iter())
            ));
        }
        let end = if row.state == TaskState::Running {
            "It ends by itself".to_owned()
        } else {
            format!("To end it, run `core task drop {task_id} --reason <why>`")
        };
        Some(format!(
            "{task_id} still looks into the proposal for {id}, and nobody waits for that any more. {end}"
        ))
    }

    /// The other decisions that are held on the task, or will be with their first draft,
    /// and the tasks that wait for it. A drop of the task would open the ones with
    /// nothing found, and stop the others.
    pub(crate) fn others_that_wait_for(&self, task_id: TaskId, but: &DecisionId) -> Vec<String> {
        let is_on_it = |it: &&Decision| match it.state {
            DecisionState::Held { until } => until == task_id,
            DecisionState::Raised => {
                let named = it.asked.held_until;
                named.is_some_and(|named| self.last_successor(named) == Some(task_id))
            }
            DecisionState::Open | DecisionState::Defaulted | DecisionState::Answered { .. } => {
                false
            }
        };
        let decisions = self.decisions.values().filter(is_on_it);
        let ids = decisions.map(|it| &it.asked.decision_id);
        let held = ids.filter(|id| *id != but).map(ToString::to_string);
        let rows = self.tasks.values().filter(|row| !row.state.is_terminal());
        let rows = rows.filter(|row| row.deps.contains_key(&task_id));
        held.chain(rows.map(|row| row.task_id.to_string()))
            .collect()
    }

    pub(crate) fn can_flag(&self, e: &JudgmentFlagged) -> Result<(), Refused> {
        let id = e.judgment_id;
        if !self.judgments.contains_key(&id) {
            return refuse(format!(
                "unknown judgment {id}: the core has no judgment with this id"
            ));
        }
        let Some(flag) = self.judgment_flags.get(&id) else {
            return Ok(());
        };
        refuse(format!(
            "the {} flagged {id} already, and the first flag stands. `core judgment show {id}` \
             prints it",
            flag.by.name()
        ))
    }

    /// Where a decision stands after a mark or a redraft: whose it is, what
    /// waits for it, what runs on, and what the person can do now.
    #[must_use]
    pub fn standing(&self, id: &DecisionId, by: Person) -> String {
        let decision = match self.undecided(id) {
            Ok(decision) => decision,
            Err(Refused(why)) => return why,
        };
        let mut out = vec![self.whose_in_words(decision)];
        if let Some(ruling) = &decision.ruling {
            out.push(ruling.in_words(id).replacen("option", "Option", 1));
        }
        out.push(decision.state_in_words());
        if decision.in_force().is_none() {
            let (running, waiting): (Vec<_>, Vec<_>) = self
                .rows_that_need(id)
                .partition(|row| row.state == TaskState::Running);
            if !waiting.is_empty() {
                let rows = listed(waiting.iter().map(|row| row.task_id));
                out.push(format!("Not started before the answer: {rows}"));
            }
            if !running.is_empty() {
                let rows = listed(running.iter().map(|row| row.task_id));
                out.push(format!("Running already, and not stopped: {rows}"));
            }
        }
        out.push(self.how_to_go_on(decision, by));
        out.join(". ")
    }

    /// What the person can do now about a decision that is not closed.
    pub(crate) fn how_to_go_on(&self, decision: &Decision, by: Person) -> String {
        let id = &decision.asked.decision_id;
        let answer = decision.to_answer(by, None);
        if let Some(ruling) = &decision.ruling {
            format!(
                "To keep option {}, {answer}. To choose another one later, leave {id} open",
                quoted(&ruling.option_id)
            )
        } else if decision.newest_draft().is_some() {
            format!("To answer it, {answer}")
        } else if drafts::has_failed(self, id) {
            decision.to_get_a_draft()
        } else {
            "It can be answered once its draft is written".to_owned()
        }
    }

    /// The decision that a command names, unless it is closed.
    fn undecided(&self, id: &DecisionId) -> Result<&Decision, Refused> {
        let Some(named) = self.decisions.get(id) else {
            return Err(Refused(format!(
                "unknown decision {id}: the core has no decision with this id"
            )));
        };
        if !named.is_closed() {
            return Ok(named);
        }
        let last = self.needed_decision(id).unwrap_or(named);
        let by = &last.asked.decision_id;
        if !last.is_closed() {
            return Err(Refused(format!(
                "{id} is closed: {by} asks the same and replaced it. Give the command for {by}"
            )));
        }
        let replaced = if by == id {
            String::new()
        } else {
            format!("{by} asks the same and replaced it, and is closed too: ")
        };
        Err(Refused(format!(
            "{id} is closed: {replaced}{}. {}. A closed decision never changes. If the work must \
             go another way, add a task for it with `core task add`",
            last.how_it_closed(),
            self.whose_in_words(last)
        )))
    }

    pub(crate) fn whose_in_words(&self, decision: &Decision) -> String {
        let id = &decision.asked.decision_id;
        let unrated = |why: String| {
            format!(
                "{id} is not rated yet: {why}, and what it finds can still make this the user's \
                 decision"
            )
        };
        match (decision.whose(), self.awaited(decision)) {
            (Whose::User, _) if decision.fundamental.is_some() => {
                format!("{id} is the user's decision, because it sets the direction (fundamental)")
            }
            (Whose::User, _) => format!(
                "{id} is the user's decision, because it can lead to something that cannot be \
                 undone (irreversible)"
            ),
            (_, Awaited::NewDraft { failed }) => format!(
                "{id} is not rated yet: the drafter of draft {failed} failed, and only a new draft \
                 can rate it"
            ),
            (_, Awaited::Draft(draft_no)) => {
                unrated(format!("the drafter of draft {draft_no} has not finished"))
            }
            (_, Awaited::Verdict(draft_no)) => {
                unrated(format!("the judge of draft {draft_no} has not finished"))
            }
            (_, Awaited::Answer) => format!("{id} is the driver's decision"),
        }
    }
}

impl Decision {
    /// The posted draft with the highest number, which an answer must name
    /// (F2-J29).
    #[must_use]
    pub fn newest_draft(&self) -> Option<(u32, &Entry)> {
        let (&draft_no, draft) = self.drafts.last_key_value()?;
        Some((draft_no, &draft.entry))
    }

    /// Whether the person may close it now (refusals 4 and 10).
    fn is_settled_by(&self, by: Person) -> bool {
        by == Person::User || self.whose() == Whose::Driver
    }

    /// Whether any draft graded the option `fundamental`. The option is one of
    /// the newest draft.
    pub(crate) fn is_fundamental(&self, option_id: &OptionId) -> bool {
        let newest = self.newest_draft();
        let grade = newest.and_then(|(draft_no, _)| self.grade(draft_no, option_id));
        grade == Some(Grade::Fundamental)
    }

    /// Whether the person may answer it now, with `option_id` if one is named
    /// (refusal 4).
    pub(crate) fn takes_answer(&self, by: Person, option_id: Option<&OptionId>) -> bool {
        let is_fundamental = option_id.is_some_and(|option_id| self.is_fundamental(option_id));
        self.is_settled_by(by) && (by == Person::User || !is_fundamental)
    }

    /// The answer that the user or the driver can give now, as a command. Only
    /// the option of the ruling can be chosen when there is one.
    pub(crate) fn to_answer(&self, by: Person, option_id: Option<&OptionId>) -> String {
        let ruling = self.ruling.as_ref().map(|ruling| &ruling.option_id);
        let option_id = ruling.or(option_id);
        run_or_ask(
            self.takes_answer(by, option_id),
            &self.answer_command(option_id),
        )
    }

    /// The command that answers with the option, for the newest draft.
    pub(crate) fn answer_command(&self, option_id: Option<&OptionId>) -> String {
        let id = &self.asked.decision_id;
        let draft = self.newest_draft().map_or(1, |(draft_no, _)| draft_no);
        let option = option_id.and_then(word).unwrap_or("<option>");
        format!("core decision answer {id} --draft {draft} --option {option}")
    }

    pub(crate) fn state_in_words(&self) -> String {
        match &self.state {
            DecisionState::Held { until } => format!("It is held until {until} has ended"),
            DecisionState::Raised => "It is raised, with no draft yet".to_owned(),
            DecisionState::Defaulted => "It is defaulted".to_owned(),
            DecisionState::Open | DecisionState::Answered { .. } => "It is open".to_owned(),
        }
    }

    fn to_withdraw(&self, by: Person) -> String {
        let id = &self.asked.decision_id;
        let command = format!("core decision withdraw {id} --reason <why>");
        run_or_ask(self.is_settled_by(by), &command)
    }

    /// How a decision whose drafter failed gets its draft.
    pub(crate) fn to_get_a_draft(&self) -> String {
        if let DecisionState::Held { until } = &self.state {
            return format!("A new draft is ordered when {until} is done");
        }
        let id = &self.asked.decision_id;
        format!("To order a new draft, run `core decision redraft {id}`")
    }

    /// A drafter that failed at its cap rates nothing, so nobody waits for it.
    fn to_get_a_rating(&self, has_failed: bool) -> String {
        if has_failed {
            self.to_get_a_draft()
        } else {
            "Wait for that job".to_owned()
        }
    }

    /// How a closed decision closed.
    pub(crate) fn how_it_closed(&self) -> String {
        let DecisionState::Answered {
            no_option: Some(how),
        } = &self.state
        else {
            let answer = self.ruling.as_ref().map(|ruling| quoted(&ruling.option_id));
            return format!("option {} is its answer", answer.unwrap_or_default());
        };
        match how {
            NoOption::Withdrawn { by, .. } => {
                format!("the {} withdrew it, and no task waits for it", by.name())
            }
            NoOption::Closed(ClosedAs::Superseded { by }) => format!("{by} replaced it"),
            NoOption::Closed(ClosedAs::OriginalDropped) => {
                "the task that it was about was dropped".to_owned()
            }
            NoOption::Closed(ClosedAs::OriginalDone) => {
                "the task that it was about is done".to_owned()
            }
            NoOption::Closed(ClosedAs::RulingReplaced) => {
                "the work that it was about was replaced".to_owned()
            }
        }
    }
}

impl MarkedBy {
    pub(crate) fn in_words(&self) -> String {
        match self {
            Self::Drafter { draft_no } => format!("draft {draft_no}"),
            Self::Judge { draft_no, .. } => format!("the judge of draft {draft_no}"),
            Self::Driver => "the driver".to_owned(),
            Self::User => "the user".to_owned(),
        }
    }
}

impl Ruling {
    pub(crate) fn in_words(&self, id: &DecisionId) -> String {
        let option = quoted(&self.option_id);
        if self.suspended {
            format!("option {option} was the default of {id}, and it waits for the user's answer")
        } else {
            format!("option {option} is the default of {id} and applies now")
        }
    }
}

impl Person {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Driver => "driver",
        }
    }
}

fn refuse(why: String) -> Result<(), Refused> {
    Err(Refused(why))
}

fn run_or_ask(may: bool, command: &str) -> String {
    if may {
        format!("run `{command}`")
    } else {
        format!("ask the user to run `{command}` with the user's own token")
    }
}

/// The id as a word of a command that a person can paste into a shell. The check
/// of a draft refuses an id that is no word, but the fold posts any draft.
pub(crate) fn word(id: &OptionId) -> Option<&str> {
    Some(id.0.as_str()).filter(|id| is_word(id))
}

/// The id between quotes, without the rest of a long one. A refusal has its
/// commands between backticks, so an id shows none.
pub(crate) fn quoted(id: &OptionId) -> String {
    let start: String = id.0.chars().take(40).collect();
    let rest = if start == id.0 { "" } else { "..." };
    let start = format!("{start:?}").replace('`', "\\u{60}");
    format!("{start}{rest}")
}

pub(crate) fn listed<T: Display>(ids: impl ExactSizeIterator<Item = T>) -> String {
    let more = ids.len().saturating_sub(LISTED);
    let shown: Vec<String> = ids.take(LISTED).map(|id| id.to_string()).collect();
    let shown = shown.join(", ");
    if more == 0 {
        shown
    } else {
        format!("{shown} and {more} more")
    }
}
