//! A decision (flow 2): a question with options, the drafts that a run wrote
//! for it, and the option that applies. `apply/decisions.rs` is the only
//! writer.

use crate::ids::{DecisionId, JobId, JudgmentId, OptionId, Tags, TaskId, Timestamp};
use crate::knobs;
use crate::model::{Footprint, Priority, TaskKind};
use crate::payload::DecisionRaised;
use serde::{Deserialize, Serialize};
use serde_json::Number;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Deref;

mod commands;
pub(crate) use commands::{listed, quoted, word};

/// What a run or a person wrote, of at most `MAX` bytes as JSON (F2-J28).
/// [`Bounded::new`] is the check, for a result or a command that comes in.
/// Reading does not measure: a log stays readable when a limit or a type
/// changes. So never read a result straight into this type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bounded<T, const MAX: usize>(T);

pub type Words = Bounded<String, { knobs::DECISION_TEXT_MAX }>;
pub type WordList = Bounded<Vec<String>, { knobs::DECISION_TEXT_MAX }>;
pub type BoundedEntry = Bounded<Entry, { knobs::DECISION_ENTRY_MAX }>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong {
    pub bytes: usize,
    pub max: usize,
}

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes as JSON, at most {}", self.bytes, self.max)
    }
}

impl std::error::Error for TooLong {}

impl<T: Serialize, const MAX: usize> Bounded<T, MAX> {
    pub fn new(value: T) -> Result<Self, TooLong> {
        let bytes = serde_json::to_string(&value).map_or(usize::MAX, |json| json.len());
        if bytes > MAX {
            return Err(TooLong { bytes, max: MAX });
        }
        Ok(Self(value))
    }
}

impl<const MAX: usize> Bounded<String, MAX> {
    /// A text of the core that quotes a run at its end. That end goes when the text is
    /// too long.
    pub(crate) fn cut(text: &str) -> Self {
        // JSON puts the text between two quotes, as it does each character here.
        let mut left = MAX.saturating_sub(2);
        let fits = |c: &char| {
            let bytes = serde_json::to_string(c).map_or(MAX, |json| json.len() - 2);
            let rest = left.checked_sub(bytes);
            left = rest.unwrap_or(0);
            rest.is_some()
        };
        Self(text.chars().take_while(fits).collect())
    }
}

impl<T, const MAX: usize> Deref for Bounded<T, MAX> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// Who raised the question (§3). The unit of goals adds `goal-redesign`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionSource {
    Result,
    Redesign,
}

/// What the question is about (§1.1). The unit of goals adds the goal and the
/// ingest item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DecisionSubject {
    Task { task_id: TaskId },
}

/// How much work it is to undo an option (§1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Grade {
    Easy,
    Moderate,
    Fundamental,
}

/// A [`Grade`], or that the option cannot be undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rating {
    Easy,
    Moderate,
    Fundamental,
    Irreversible,
}

/// What an option does that cannot be undone (§1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IrreversibleClass {
    Outward,
    Paid,
    UserData,
    SecurityModel,
    Credentials,
}

/// The drafter's typed payload (§4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub question: String,
    pub options: Vec<DecisionOption>,
    pub recommended: OptionId,
    pub recommendation_why: String,
    pub undo_plan: Option<UndoPlan>,
    pub priority: Priority,
    pub detail_md: String,
}

impl Entry {
    #[must_use]
    pub fn option(&self, id: &OptionId) -> Option<&DecisionOption> {
        self.options.iter().find(|option| option.id == *id)
    }

    fn recommends(&self, grade: Grade) -> bool {
        self.option(&self.recommended)
            .is_some_and(|option| option.reversibility == grade)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionOption {
    pub id: OptionId,
    pub title: String,
    pub summary: String,
    pub effort_days: Number,
    pub reversibility: Grade,
    /// The reason of the grade.
    pub why: String,
    pub irreversible_class: Option<IrreversibleClass>,
    #[serde(default)]
    pub rows: Vec<OptionRow>,
}

impl DecisionOption {
    #[must_use]
    pub fn rating(&self) -> Rating {
        match (self.irreversible_class, self.reversibility) {
            (Some(_), _) => Rating::Irreversible,
            (None, Grade::Easy) => Rating::Easy,
            (None, Grade::Moderate) => Rating::Moderate,
            (None, Grade::Fundamental) => Rating::Fundamental,
        }
    }
}

/// Whether a person can read, type and paste the id of an option or the key of a
/// row into a shell as one word (F2-J72).
pub(crate) fn is_word(text: &str) -> bool {
    text.len() <= knobs::OPTION_ID_MAX
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A task that carries an option out, or that undoes one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionRow {
    pub key: String,
    #[serde(default = "worker")]
    pub kind: TaskKind,
    pub name: String,
    pub text: String,
    pub footprint: Footprint,
    #[serde(default)]
    pub required_tags: Tags,
    /// Each names a task, or the `key` of another row of the list.
    #[serde(default)]
    pub deps: Vec<String>,
    pub goal: RowGoal,
}

fn worker() -> TaskKind {
    TaskKind::Worker
}

/// Written `maintenance`, or as the id of the goal. A draft can name a goal
/// that nobody made, in any words, and a log keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RowGoal {
    Maintenance,
    #[serde(untagged)]
    Goal(String),
}

/// How to undo the recommended option (§1.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UndoPlan {
    pub files: Vec<String>,
    pub config: Vec<String>,
    pub knobs: Vec<String>,
    pub prs: Vec<String>,
    pub rows: Vec<OptionRow>,
}

/// One draft of one decision: the subject of a drafter, a judge and their
/// judgments (flow 5 §1.1).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "decision")]
pub struct DraftSubject {
    pub decision_id: DecisionId,
    pub draft_no: u32,
}

/// Why a person called a judgment wrong (§8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub by: Person,
    pub reason: Words,
}

/// Which token gave a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Person {
    User,
    Driver,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    /// The question as it was raised.
    pub asked: DecisionRaised,
    /// The sequence number of its `decision.raised`: its age in the list (§9).
    pub raised_seq: u64,
    pub state: DecisionState,
    /// A draft has the number of its order, so one that never came leaves a
    /// gap in `drafts` (F2-J29).
    pub drafts_ordered: u32,
    /// The person whose order each of them follows: a redraft, or the steer or the
    /// deferral that the core ended with a new draft (F2-J86, F2-J87). The first one
    /// has nobody, and neither has one after a wait that the question asked for.
    pub ordered_by: BTreeMap<u32, Person>,
    pub drafts: BTreeMap<u32, Draft>,
    /// Set once and never cleared, as `irreversible` (F2-J18).
    pub fundamental: Option<Mark>,
    pub irreversible: Option<Mark>,
    pub ruling: Option<Ruling>,
    /// Each ruling that one with another option replaced, the oldest first (§7).
    pub replaced: Vec<Replaced>,
    /// Each time that it waited for a task, the oldest first.
    pub holds: Vec<Hold>,
    pub dates: Dates,
}

/// When each part of a decision came, for people to read. One rule asks when it was
/// raised (F2-J140). What sets a part takes its time, so none can be forgotten
/// (F2-J115).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dates {
    pub raised: Timestamp,
    /// By the number of the draft. It has the drafts of `ordered_by`.
    pub ordered: BTreeMap<u32, Timestamp>,
    pub fundamental: Option<Timestamp>,
    pub irreversible: Option<Timestamp>,
    pub defaulted: Option<Timestamp>,
    pub closed: Option<Timestamp>,
}

/// One time that a decision waits for a task first (§2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub why: HeldFor,
    /// When it was asked for. For a question that came with one, when its first
    /// draft was posted.
    pub at: Timestamp,
    /// Each task that it stood on, and since when: the one that was named or made for
    /// it, and then each one that went on with that work. Empty from the command to
    /// the `decision.held` of the same pass.
    pub on: Vec<(TaskId, Timestamp)>,
    /// `None` while it lasts, and for ever when the decision closed first.
    pub released: Option<Released>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum HeldFor {
    /// The run that asked said so.
    Question,
    /// A person proposed something else, and a `research` row looks into it.
    Steer {
        by: Person,
        proposal: Words,
    },
    Defer {
        by: Person,
        until: TaskId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Released {
    pub at: Timestamp,
    pub outcome: ReleaseOutcome,
    /// The draft that this ordered, which is written from what the task left. Only
    /// [`ReleaseOutcome::Done`] orders one.
    pub draft_no: Option<u32>,
}

/// Why a decision is held on this task (§10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HoldCause {
    Posted,
    Steered,
    Deferred,
    /// The task ended, and this one goes on with its work.
    TriggerMoved,
}

/// How a hold ended (§10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseOutcome {
    /// The only one that orders a new draft.
    Done,
    /// The task ended, and nobody does its work.
    Dropped,
    /// The task belongs to a replaced ruling, and no one task has its work.
    RulingReplaced,
    /// The task has come to wait for this decision.
    Cycle,
}

/// §2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum DecisionState {
    Raised,
    Open,
    Held {
        until: TaskId,
    },
    Defaulted,
    /// Closed. `no_option` says how, when no option was chosen.
    Answered {
        no_option: Option<NoOption>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoOption {
    Withdrawn { by: Person, reason: Words },
    Closed(ClosedAs),
}

/// Why the core closed a decision with no option (§10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum ClosedAs {
    /// It asks what `by` asks. The needs on it and both of its fields go there.
    Superseded {
        by: DecisionId,
    },
    OriginalDropped,
    /// The task that a redesign is about is done: its pull request merged.
    OriginalDone,
    RulingReplaced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub job_id: JobId,
    pub posted_at: Timestamp,
    pub entry: BoundedEntry,
    /// The judging pass of this draft, once it has ended.
    pub verdict: Option<JudgmentId>,
    pub judged_at: Option<Timestamp>,
}

/// What made a decision fundamental or irreversible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    #[serde(flatten)]
    pub by: MarkedBy,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "kebab-case")]
pub enum MarkedBy {
    Drafter {
        draft_no: u32,
    },
    Judge {
        draft_no: u32,
        judgment_id: JudgmentId,
    },
    Driver,
    User,
}

/// The option that applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruling {
    pub ruling_no: u32,
    pub option_id: OptionId,
    /// The draft that the option's rows and its undo plan come from.
    pub draft_no: u32,
    pub source: RulingSource,
    /// `None` until the `decision.carried` of the same pass.
    pub carried_by: Option<CarriedBy>,
    pub suspended: bool,
}

impl Ruling {
    /// The tasks that carry it out.
    pub(crate) fn tasks(&self) -> &[TaskId] {
        match &self.carried_by {
            Some(CarriedBy::Tasks { tasks }) => tasks,
            Some(CarriedBy::WorkOnly) | None => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RulingSource {
    Default { judgment_id: Option<JudgmentId> },
    Answer { by: Person, note: Option<Words> },
}

/// What carries a ruling out (§6). How a decision with no ruling closed is in
/// its [`NoOption`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum CarriedBy {
    Tasks { tasks: Vec<TaskId> },
    WorkOnly,
}

/// A ruling that another option replaced, with the tasks that undo it: those that the core
/// made for it, and then each one that went on with their work. There are none when nothing
/// ran with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced {
    pub decision_id: DecisionId,
    pub ruling: Ruling,
    pub undone_by: Vec<TaskId>,
}

/// Whose decision it is (F2-J19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    User,
    Driver,
    /// Nobody's yet: the job that it waits for can still make it the user's.
    Unrated(RatingJob),
}

/// The job that rates a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingJob {
    Drafter { draft_no: u32 },
    Judge { draft_no: u32 },
}

/// Why a decision cannot close as a duplicate of another one (§11, refusal 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoDuplicate {
    Itself,
    /// The other one is closed with no option, so it settles nothing. No ring can
    /// form: the first of two duplicates of each other is closed so.
    NoAnswer,
    /// The user's decision would close on the word of the driver (F2-J19).
    AnsweredByTheDriver,
}

impl Decision {
    /// The default that waits for the user's answer again, because the decision
    /// cannot be undone.
    pub(crate) fn irreversible_default(&self) -> Option<&Ruling> {
        self.irreversible.as_ref()?;
        self.ruling.as_ref().filter(|ruling| ruling.suspended)
    }

    /// F2-J1: the one test for a need.
    #[must_use]
    pub fn in_force(&self) -> Option<&Ruling> {
        self.ruling.as_ref().filter(|ruling| !ruling.suspended)
    }

    #[must_use]
    pub fn whose(&self) -> Whose {
        if self.fundamental.is_some() || self.irreversible.is_some() {
            return Whose::User;
        }
        // No draft and no rating counts any more (F2-J30).
        if self.is_closed() {
            return Whose::Driver;
        }
        if let Some(draft_no) = self.awaited_draft() {
            return Whose::Unrated(RatingJob::Drafter { draft_no });
        }
        self.unjudged_drafts()
            .next()
            .map_or(Whose::Driver, |draft_no| {
                Whose::Unrated(RatingJob::Judge { draft_no })
            })
    }

    /// The drafts that need the word of a judge and have none (§5). An older draft
    /// is one of them: its rating counts for the decision (F2-J19).
    pub(crate) fn unjudged_drafts(&self) -> impl Iterator<Item = u32> + '_ {
        let unjudged = self.drafts.iter().filter(|(_, draft)| {
            draft.verdict.is_none() && draft.entry.recommends(Grade::Moderate)
        });
        unjudged.map(|(&draft_no, _)| draft_no)
    }

    /// The decision as it is once each draft that needs a judge has a verdict.
    pub(crate) fn with_each_draft_judged(&self) -> Self {
        let mut judged = self.clone();
        let unjudged: Vec<u32> = self.unjudged_drafts().collect();
        for draft_no in unjudged {
            if let Some(draft) = judged.drafts.get_mut(&draft_no) {
                draft.verdict = Some(JudgmentId(0));
            }
        }
        judged
    }

    /// The number of the newest draft that was ordered, until it is in. A closed
    /// decision waits for none.
    #[must_use]
    pub fn awaited_draft(&self) -> Option<u32> {
        let newest = self.drafts_ordered;
        (!self.is_closed() && !self.drafts.contains_key(&newest)).then_some(newest)
    }

    /// The options that draft `draft_no` has to offer, under the same id: that of
    /// the ruling, and each that a draft graded `fundamental` (§4, F2-J19). A
    /// ruling that is suspended counts too. Until another option can replace it, the
    /// user can only answer with that one, in the newest draft (F2-J78). A draft of the
    /// user's decision offers all that the one before it offers, whoever's the decision
    /// was at the order, unless the draft follows an order of the user (F2-J86, F2-J147).
    #[must_use]
    pub fn options_to_keep(&self, draft_no: u32) -> BTreeSet<&OptionId> {
        let options = self.drafts.values().flat_map(|draft| &draft.entry.options);
        let fundamental = options.filter(|option| option.reversibility == Grade::Fundamental);
        let ruled = self.ruling.as_ref().map(|ruling| &ruling.option_id);
        let is_kept_whole =
            self.whose() == Whose::User && self.ordered_by.get(&draft_no) != Some(&Person::User);
        let before = self.drafts.range(..draft_no).next_back();
        let before = before.filter(|_| is_kept_whole);
        let offered = before
            .into_iter()
            .flat_map(|(_, draft)| &draft.entry.options);
        let kept = fundamental.chain(offered).map(|option| &option.id);
        kept.chain(ruled).collect()
    }

    /// The option of the ruling as it was when it became the ruling, and its draft.
    /// Its rows come from there, whatever a later draft says of the option (F2-J31).
    #[must_use]
    pub fn ruled_option(&self) -> Option<(u32, &DecisionOption)> {
        let ruling = self.ruling.as_ref()?;
        let draft = self.drafts.get(&ruling.draft_no)?;
        Some((ruling.draft_no, draft.entry.option(&ruling.option_id)?))
    }

    /// Whether it can still close as a duplicate. Only the first draft can say so:
    /// whoever orders a second one wants an entry. A redesign needs tasks of its own
    /// (refusal 11).
    #[must_use]
    pub fn can_be_a_duplicate(&self) -> bool {
        self.drafts_ordered == 1 && self.asked.source != DecisionSource::Redesign
    }

    /// Whether `other` can settle this decision in its place (refusal 11).
    pub fn check_duplicate_of(&self, other: &Self) -> Result<(), NoDuplicate> {
        if other.asked.decision_id == self.asked.decision_id {
            return Err(NoDuplicate::Itself);
        }
        let ruling = other.ruling.as_ref();
        match ruling.map(|ruling| &ruling.source) {
            None if other.is_closed() => Err(NoDuplicate::NoAnswer),
            Some(RulingSource::Answer {
                by: Person::Driver, ..
            }) if self.whose() == Whose::User => Err(NoDuplicate::AnsweredByTheDriver),
            None | Some(RulingSource::Answer { .. } | RulingSource::Default { .. }) => Ok(()),
        }
    }

    /// The decision that replaced this one, if it closed as a duplicate.
    #[must_use]
    pub fn superseded_by(&self) -> Option<&DecisionId> {
        let DecisionState::Answered {
            no_option: Some(NoOption::Closed(ClosedAs::Superseded { by })),
        } = &self.state
        else {
            return None;
        };
        Some(by)
    }

    /// The task that a redesign is about. It closes in favour of the rows of the option.
    #[must_use]
    pub fn redesign_of(&self) -> Option<TaskId> {
        let DecisionSubject::Task { task_id } = self.asked.subject.as_ref()?;
        (self.asked.source == DecisionSource::Redesign).then_some(*task_id)
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        matches!(self.state, DecisionState::Answered { .. })
    }

    /// The grade of an option in a draft: `fundamental` if that draft or an
    /// earlier one says so (§1.2), else what the draft says.
    #[must_use]
    pub fn grade(&self, draft_no: u32, option_id: &OptionId) -> Option<Grade> {
        let option = self.drafts.get(&draft_no)?.entry.option(option_id)?;
        let fundamental = self.graded_fundamental(draft_no, option_id);
        Some(fundamental.map_or(option.reversibility, |_| Grade::Fundamental))
    }

    /// The first draft up to `draft_no` that grades the option `fundamental`.
    fn graded_fundamental(&self, draft_no: u32, option_id: &OptionId) -> Option<Mark> {
        self.drafts
            .range(..=draft_no)
            .find_map(|(&draft_no, draft)| {
                let option = draft.entry.option(option_id)?;
                (option.reversibility == Grade::Fundamental)
                    .then(|| Mark::of_draft(draft_no, option))
            })
    }

    /// Each class that a draft before `draft_no` gave the option and `draft_no` does
    /// not, with the first draft that gave it.
    pub(crate) fn classes_before(
        &self,
        draft_no: u32,
        option_id: &OptionId,
    ) -> Vec<(u32, IrreversibleClass)> {
        let class_in = |draft: &Draft| draft.entry.option(option_id)?.irreversible_class;
        let mut seen = vec![self.drafts.get(&draft_no).and_then(class_in)];
        let before = self.drafts.range(..draft_no).filter_map(|(&no, draft)| {
            let class = class_in(draft);
            let is_new = !seen.contains(&class);
            seen.push(class);
            Some((no, class.filter(|_| is_new)?))
        });
        before.collect()
    }

    /// Sets the fields that the posted drafts ask for (§1.2). A draft can come
    /// after a later one, so all of them are read.
    pub(crate) fn mark_as_drafted(&mut self, now: Timestamp) {
        let mut drafts = self.drafts.iter();
        let fundamental =
            drafts.find_map(|(&no, draft)| self.graded_fundamental(no, &draft.entry.recommended));
        let irreversible = self.drafts.iter().find_map(|(&no, draft)| {
            let mut options = draft.entry.options.iter();
            let option = options.find(|option| option.irreversible_class.is_some())?;
            Some(Mark::of_draft(no, option))
        });
        self.mark(fundamental, irreversible, now);
    }

    /// The one way to set the two fields. The first mark of each stays. A
    /// default of the user's decision is suspended, and is never `defaulted`
    /// (F2-J15, F2-J18, F2-J19).
    pub(crate) fn mark(
        &mut self,
        fundamental: Option<Mark>,
        irreversible: Option<Mark>,
        now: Timestamp,
    ) {
        let dates = &mut self.dates;
        for (field, date, mark) in [
            (&mut self.fundamental, &mut dates.fundamental, fundamental),
            (
                &mut self.irreversible,
                &mut dates.irreversible,
                irreversible,
            ),
        ] {
            if field.is_none() && mark.is_some() {
                *field = mark;
                *date = Some(now);
            }
        }
        if self.whose() != Whose::User || self.is_closed() {
            return;
        }
        if let Some(default) = &mut self.ruling {
            default.suspended = true;
        }
        if self.state == DecisionState::Defaulted {
            self.state = DecisionState::Open;
        }
    }

    /// Makes an option of a posted draft the ruling. One that is the ruling
    /// already keeps its number and what carries it (F2-J31).
    pub(crate) fn rule(&mut self, draft_no: u32, option_id: &OptionId, source: RulingSource) {
        if let Some(same) = &mut self.ruling
            && same.option_id == *option_id
        {
            same.source = source;
            same.suspended = false;
            return;
        }
        let old = self.ruling.take().map(|ruling| Replaced {
            decision_id: self.asked.decision_id.clone(),
            ruling,
            undone_by: Vec::new(),
        });
        self.replaced.extend(old);
        let last = self.replaced.last();
        self.ruling = Some(Ruling {
            ruling_no: last.map_or(1, |old| old.ruling.ruling_no + 1),
            option_id: option_id.clone(),
            draft_no,
            source,
            carried_by: None,
            suspended: false,
        });
    }

    /// Ruling `ruling_no`, once the one that replaced it is carried out. Until then the
    /// pass has not made the rows that its work goes to. The rulings before it stay replaced
    /// meanwhile, so that nobody takes the work of one for wanted.
    pub(crate) fn replaced(&self, ruling_no: u32) -> Option<&Replaced> {
        let is_new = |next: &Ruling| next.carried_by.is_none();
        let mut replaced = self.replaced.iter();
        if self.ruling.as_ref().is_some_and(is_new) {
            replaced.next_back();
        }
        replaced.find(|old| old.ruling.ruling_no == ruling_no)
    }

    /// Orders the next draft, which follows an order of `by`. Returns its number.
    pub(crate) fn order_a_draft(&mut self, by: Option<Person>, now: Timestamp) -> u32 {
        self.drafts_ordered += 1;
        if let Some(by) = by {
            self.ordered_by.insert(self.drafts_ordered, by);
            self.dates.ordered.insert(self.drafts_ordered, now);
        }
        self.drafts_ordered
    }

    /// Ends the hold that lasts. Only a task that did its work orders a new draft
    /// (F2-J9).
    pub(crate) fn release(&mut self, outcome: ReleaseOutcome, now: Timestamp) {
        self.state = DecisionState::Open;
        let by = self.holds.last().and_then(|hold| hold.why.by());
        let draft_no = match outcome {
            ReleaseOutcome::Done => Some(self.order_a_draft(by, now)),
            ReleaseOutcome::Dropped | ReleaseOutcome::RulingReplaced | ReleaseOutcome::Cycle => {
                None
            }
        };
        if let Some(hold) = self.holds.last_mut() {
            hold.released = Some(Released {
                at: now,
                outcome,
                draft_no,
            });
        }
    }

    /// The one way to close a decision.
    pub(crate) fn close(&mut self, no_option: Option<NoOption>, now: Timestamp) {
        self.state = DecisionState::Answered { no_option };
        self.dates.closed = Some(now);
    }

    /// The hold that a person asked for and that no task stands behind yet. The rules
    /// make it in the pass of the command.
    pub(crate) fn hold_to_begin(&self) -> Option<&Hold> {
        let last = self.holds.last()?;
        (self.state == DecisionState::Open && last.on.is_empty()).then_some(last)
    }

    /// Whether the option can apply with no word of a person: the decision is open,
    /// and it is the driver's by the rating of every draft.
    pub(crate) fn takes_default(&self, draft_no: u32, option_id: &OptionId) -> bool {
        self.state == DecisionState::Open
            && self.whose() == Whose::Driver
            && self.offers(draft_no, option_id)
    }

    pub(crate) fn offers(&self, draft_no: u32, option_id: &OptionId) -> bool {
        self.grade(draft_no, option_id).is_some()
    }
}

impl HeldFor {
    /// The person who asked for the hold.
    #[must_use]
    pub fn by(&self) -> Option<Person> {
        match self {
            Self::Question => None,
            Self::Steer { by, .. } | Self::Defer { by, .. } => Some(*by),
        }
    }
}

impl Hold {
    /// The task that it stands on, or that it stood on last.
    #[must_use]
    pub fn trigger(&self) -> Option<TaskId> {
        self.on.last().map(|(task_id, _)| *task_id)
    }

    /// The task that did its work, and the draft that was ordered for that.
    #[must_use]
    pub fn done(&self) -> Option<(TaskId, u32)> {
        Some((self.trigger()?, self.released.as_ref()?.draft_no?))
    }
}

impl Mark {
    fn of_draft(draft_no: u32, option: &DecisionOption) -> Self {
        Self {
            by: MarkedBy::Drafter { draft_no },
            reason: option.why.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Bounded;

    /// A line end takes two bytes in JSON, and the two quotes count too.
    #[test]
    fn a_text_is_cut_where_its_json_is_as_long_as_the_limit() {
        for (text, kept) in [
            ("", ""),
            ("abcdefgh", "abcdefgh"),
            ("abcdefghi", "abcdefgh"),
            ("abcdef\n", "abcdef\n"),
            ("abcdefg\nh", "abcdefg"),
            ("abcdeéé", "abcdeé"),
            ("abcde€", "abcde€"),
            ("abcdef€", "abcdef"),
        ] {
            let cut = Bounded::<String, 10>::cut(text);

            assert_eq!(*cut, kept);
            assert!(Bounded::<String, 10>::new(kept.to_owned()).is_ok());
        }
    }
}
