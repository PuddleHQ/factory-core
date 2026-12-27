//! A decision for the page in the browser (flow 2 §12): the lines of `core decision
//! show`, in the parts of a screen, and what the reader can do now. The commands that
//! answer are left out, because the page has a button for each option.

use super::page::Page;
use super::parts::to_print_whole;
use super::{Line, Reader, View};
use crate::decision::{DecisionOption, Draft, Entry, Person, Words};
use crate::ids::{DecisionId, OptionId};
use crate::payload::{
    DecisionAnswered, DecisionMarked, DecisionRedraft, DecisionSteered, DecisionWithdrawn,
};
use crate::state::{Refused, State};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The draft that an answer names. A decision without one has no options.
    pub draft_no: Option<u32>,
    pub question: Vec<Line>,
    /// Whose it is, what it is about, and what waits for it.
    pub about: Vec<Line>,
    pub options: Vec<Choice>,
    /// Why the draft recommends its option, and what the judge says of that.
    pub recommendation: Vec<Line>,
    pub undo: Vec<Line>,
    pub detail: Vec<Line>,
    /// What happens if nobody answers. Empty once it is closed.
    pub unanswered: Vec<Line>,
    pub history: Vec<Line>,
    /// What the reader can do besides an answer.
    pub can: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: OptionId,
    pub is_recommended: bool,
    /// Whether the reader can answer with it now.
    pub can_choose: bool,
    pub about: Vec<Line>,
}

/// A command of §8 that takes no option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Steer,
    Defer,
    MarkFundamental,
    MarkIrreversible,
    Withdraw,
    Redraft,
}

/// A decision in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: DecisionId,
    pub about: Vec<Line>,
}

impl State {
    /// Every question of the view, in its order.
    #[must_use]
    pub fn decisions_listed(&self, view: View, reader: Reader) -> Vec<Listed> {
        let questions = self.questions(view);
        let questions = questions.iter().map(|question| Listed {
            id: question.decision.asked.decision_id.clone(),
            about: self.part(reader, |page| page.summary(question)),
        });
        questions.collect()
    }

    /// The decision in the parts of a screen.
    pub fn decision_card(&self, id: &DecisionId, reader: Reader) -> Result<Card, Refused> {
        let decision = self.known(id)?;
        let newest = decision.drafts.last_key_value();
        let part = |write: &dyn Fn(&mut Page<'_>)| {
            self.part(reader, |page| {
                if let Some((draft_no, _)) = newest {
                    page.rest = to_print_whole(decision, *draft_no);
                }
                write(page);
            })
        };
        // Nothing before the first draft.
        let of_draft = |write: &dyn Fn(&mut Page<'_>, u32, &Draft)| {
            newest.map_or_else(Vec::new, |(draft_no, draft)| {
                part(&|page| {
                    // A screen folds a long text, so nothing of these is left out.
                    page.whole = true;
                    write(page, *draft_no, draft);
                })
            })
        };
        let choice = |draft_no: u32, entry: &Entry, option: &DecisionOption| {
            let is_recommended = option.id == entry.recommended;
            let answer = DecisionAnswered {
                decision_id: id.clone(),
                draft_no,
                option_id: option.id.clone(),
                note: None,
                by: reader.person,
            };
            Choice {
                id: option.id.clone(),
                is_recommended,
                can_choose: self.can_answer(&answer).is_ok(),
                about: part(&|page| page.option(decision, draft_no, option, is_recommended)),
            }
        };
        let options = newest.map_or_else(Vec::new, |(draft_no, draft)| {
            let options = draft.entry.options.iter();
            options
                .map(|option| choice(*draft_no, &draft.entry, option))
                .collect()
        });
        Ok(Card {
            draft_no: newest.map(|(draft_no, _)| *draft_no),
            question: part(&|page| page.question(decision)),
            about: part(&|page| page.about(decision, true)),
            options,
            recommendation: of_draft(&|page, draft_no, draft| {
                page.recommendation(draft_no, draft, true);
            }),
            undo: of_draft(&|page, _, draft| {
                if let Some(plan) = &draft.entry.undo_plan {
                    page.undo_plan(&draft.entry.recommended, plan);
                }
            }),
            detail: of_draft(&|page, _, draft| page.quote(&draft.entry.detail_md)),
            unanswered: part(&|page| {
                if !decision.is_closed() {
                    page.without_an_answer(decision);
                }
            }),
            history: part(&|page| {
                page.looked_into(decision);
                page.history(decision);
            }),
            can: self.actions(id, reader.person),
        })
    }

    /// Each command that the core would take from this person now.
    fn actions(&self, id: &DecisionId, by: Person) -> Vec<Action> {
        let steer = DecisionSteered {
            decision_id: id.clone(),
            proposal: Words::default(),
            by,
        };
        let mark = DecisionMarked {
            decision_id: id.clone(),
            reason: Words::default(),
            by,
        };
        let withdraw = DecisionWithdrawn {
            decision_id: id.clone(),
            reason: Words::default(),
            by,
        };
        let redraft = DecisionRedraft {
            decision_id: id.clone(),
            by,
        };
        // A deferral also needs a task that can be waited for, which nobody has named yet.
        let can_hold = self.can_steer(&steer).is_ok();
        let actions = [
            (Action::Steer, can_hold),
            (Action::Defer, can_hold),
            (
                Action::MarkFundamental,
                self.can_mark_fundamental(&mark).is_ok(),
            ),
            (
                Action::MarkIrreversible,
                self.can_mark_irreversible(&mark).is_ok(),
            ),
            (Action::Withdraw, self.can_withdraw(&withdraw).is_ok()),
            (Action::Redraft, self.can_redraft(&redraft).is_ok()),
        ];
        let can = actions.into_iter().filter(|(_, can)| *can);
        can.map(|(action, _)| action).collect()
    }

    /// What `write` puts on a page of its own, without the empty lines around it.
    fn part(&self, reader: Reader, write: impl Fn(&mut Page<'_>)) -> Vec<Line> {
        let mut page = Page::new(self, reader);
        write(&mut page);
        let mut lines = page.done();
        let is_blank = |line: &Line| matches!(line, Line::Core(text) if text.is_empty());
        let end = lines.iter().rposition(|line| !is_blank(line));
        lines.truncate(end.map_or(0, |end| end + 1));
        let start = lines.iter().position(|line| !is_blank(line));
        lines.split_off(start.unwrap_or(0))
    }
}
