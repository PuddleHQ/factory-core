//! The core's own check of a draft before it is posted (flow 2 §4 and §11).
//! The page of the drafter (`fc-core`, `convert/drafter.rs`) asks for exactly
//! what is checked here.
//!
//! A run is told of every fault at once, since a job gets three runs in all. So
//! this reads the JSON field by field. Serde stops at the first fault, and its
//! texts list the variants of an enum.
//!
//! A refusal's text is stored and replayed, so it must never change for a
//! payload a log already holds (`tests/refusal_texts.rs`).

use crate::decision::{
    Bounded, BoundedEntry, Decision, DecisionOption, DecisionSource, Entry, IrreversibleClass,
    NoDuplicate, OptionRow, Rating, RowGoal, TooLong, UndoPlan, Words, is_word,
};
use crate::edges::EdgeState;
use crate::ids::{DecisionId, OptionId, TaskId};
use crate::knobs::{
    DECISION_ENTRY_MAX, EFFORT_DAYS_MAX, MAX_FOLLOW_UPS, OPTION_ID_MAX, ROW_DEPS_MAX,
    ROW_FILES_MAX, ROW_NAME_MAX, ROW_TAGS_MAX,
};
use crate::line::{is_control, is_visible};
use crate::model::{Footprint, Priority, TaskKind, Until};
use crate::result::quoted;
use crate::state::State;
use serde::de::DeserializeOwned;
use serde_json::{Number, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

/// The most faults that one refusal names. It counts the others.
const FAULTS_NAMED: usize = 20;
/// The most characters of one fault, which can name many rows. So the names stand
/// at its end.
const FAULT_MAX: usize = 400;

/// What a drafter answers.
pub(crate) enum Draft {
    Entry {
        entry: Box<BoundedEntry>,
        /// What it says of the option that it recommends, and the reason (F2-J74).
        rating: Rating,
        why: Words,
    },
    /// The question is the one of this other decision.
    DuplicateOf(DecisionId),
}

/// The draft in the payload of a drafter's result, or every fault in it.
pub(crate) fn read(
    state: &State,
    decision: &Decision,
    draft_no: u32,
    payload: &Value,
) -> Result<Draft, String> {
    let mut check = Check {
        state,
        decision,
        draft_no,
        faults: Vec::new(),
    };
    let draft = match (given(payload, "entry"), given(payload, "duplicate_of")) {
        (Some(entry), None) => check.entry(entry),
        (None, Some(id)) => check.duplicate(id).map(Draft::DuplicateOf),
        (Some(entry), Some(_)) => {
            check.fault("", "the result has both `entry` and `duplicate_of`");
            check.entry(entry)
        }
        (None, None) => {
            check.fault("", "the result has neither `entry` nor `duplicate_of`");
            None
        }
    };
    draft
        .filter(|_| check.faults.is_empty())
        .ok_or_else(|| check.refusal())
}

/// The field, unless it is absent or null.
fn given<'j>(json: &'j Value, name: &str) -> Option<&'j Value> {
    json.get(name).filter(|value| !value.is_null())
}

/// What each object of the list has as its `name`.
fn named<'j>(list: &'j [Value], name: &str) -> Vec<&'j str> {
    let names = list.iter().filter_map(|json| json.get(name)?.as_str());
    names.collect()
}

/// Whether a draft may ask for a task of this kind.
fn carries_out(kind: TaskKind) -> bool {
    match kind {
        TaskKind::Worker | TaskKind::Research => true,
        // They repair a pull request, and a draft names none.
        TaskKind::Fixer | TaskKind::Investigator => false,
    }
}

/// Rows that are not there, or that have faults of their own, get no other one.
fn begins_with_research(rows: Option<&[OptionRow]>) -> bool {
    let first = rows.and_then(<[OptionRow]>::first);
    first.is_none_or(|row| row.kind == TaskKind::Research)
}

/// The keys of the rows that wait for themselves through other rows.
fn in_a_circle(rows: &[Value]) -> Vec<&str> {
    let edges: BTreeMap<&str, Vec<&str>> = rows
        .iter()
        .filter_map(|row| {
            let key = row.get("key")?.as_str()?;
            let deps = row.get("deps")?.as_array()?.iter();
            let others = deps.filter_map(Value::as_str).filter(|dep| *dep != key);
            Some((key, others.collect()))
        })
        .collect();
    let reaches_itself = |(key, deps): (&&str, &Vec<&str>)| {
        let mut seen = BTreeSet::new();
        let mut open = deps.clone();
        while let Some(at) = open.pop() {
            if seen.insert(at) {
                open.extend(edges.get(at).into_iter().flatten());
            }
        }
        seen.contains(key)
    };
    let circle = edges.iter().filter(|edge| reaches_itself(*edge));
    circle.map(|(key, _)| *key).collect()
}

/// An object of the draft, and where it stands in the words of a fault.
struct Part<'j> {
    json: &'j Value,
    place: String,
}

struct Check<'s> {
    state: &'s State,
    decision: &'s Decision,
    draft_no: u32,
    faults: Vec<String>,
}

impl<'s> Check<'s> {
    fn fault(&mut self, place: &str, what: impl Display) {
        let fault = if place.is_empty() {
            what.to_string()
        } else {
            format!("{place}: {what}")
        };
        self.faults.push(fault.chars().take(FAULT_MAX).collect());
    }

    fn refusal(&self) -> String {
        let named = self.faults.iter().take(FAULTS_NAMED);
        let named: Vec<&str> = named.map(String::as_str).collect();
        let named = named.join("; ");
        match self.faults.len().saturating_sub(FAULTS_NAMED) {
            0 => named,
            more => format!("{named}; and {more} more"),
        }
    }

    // ---------- the shape ----------

    fn field<'j, T>(
        &mut self,
        part: &Part<'j>,
        name: &str,
        what: &str,
        read: impl FnOnce(&'j Value) -> Option<T>,
    ) -> Option<T> {
        let Some(value) = given(part.json, name) else {
            self.fault(&part.place, format!("`{name}` is missing"));
            return None;
        };
        let read = read(value);
        if read.is_none() {
            self.fault(&part.place, format!("`{name}` is not {what}"));
        }
        read
    }

    /// A text that can be empty.
    fn any_text(&mut self, part: &Part<'_>, name: &str) -> Option<String> {
        self.field(part, name, "a text", |value| {
            value.as_str().map(str::to_owned)
        })
    }

    fn text(&mut self, part: &Part<'_>, name: &str) -> Option<String> {
        let text = self.any_text(part, name)?;
        if !text.contains(is_visible) {
            self.fault(&part.place, format!("`{name}` is empty"));
            return None;
        }
        Some(text)
    }

    /// Refuses a character that ends a line or changes the direction of the text:
    /// the core writes the text in lines of its own.
    fn one_line(&mut self, part: &Part<'_>, name: &str, text: Option<&String>) {
        if text.is_some_and(|text| text.contains(is_control)) {
            let what = format!("`{name}` has a line break or another control character");
            self.fault(&part.place, what);
        }
    }

    fn list<'j>(&mut self, part: &Part<'j>, name: &str) -> Option<&'j Vec<Value>> {
        self.field(part, name, "a list", Value::as_array)
    }

    fn texts(&mut self, part: &Part<'_>, name: &str) -> Option<Vec<String>> {
        self.field(part, name, "a list of texts", |value| {
            let texts = value.as_array()?.iter();
            texts.map(|text| text.as_str().map(str::to_owned)).collect()
        })
    }

    /// The texts of a list of a row, unless it has more than `max`.
    fn at_most(&mut self, part: &Part<'_>, name: &str, max: usize) -> Option<Vec<String>> {
        let texts = self.texts(part, name)?;
        if texts.len() > max {
            let what = format!(
                "`{name}` has {}, at most {max}, so none of them is checked yet",
                texts.len()
            );
            self.fault(&part.place, what);
            return None;
        }
        Some(texts)
    }

    /// The `n`th object of a list. Its place is the name it gives itself, or
    /// else its number.
    fn part<'j>(
        &mut self,
        within: &str,
        what: &str,
        json: &'j Value,
        name: &str,
        n: usize,
    ) -> Option<Part<'j>> {
        let own = json.get(name).and_then(Value::as_str);
        let label = own.filter(|own| is_word(own));
        let label = label.map_or_else(|| n.to_string(), str::to_owned);
        let place = if within.is_empty() {
            format!("{what} {label}")
        } else {
            format!("{within}, {what} {label}")
        };
        if json.is_object() {
            return Some(Part { json, place });
        }
        self.fault("", format!("{place} is not an object"));
        None
    }

    fn word(&mut self, part: &Part<'_>, name: &str) -> Option<String> {
        let word = self.text(part, name)?;
        if !is_word(&word) {
            let what = format!(
                "`{name}` \"{}\" is not a word of at most {OPTION_ID_MAX} letters, digits, `.`, \
                 `_` and `-` that begins with a letter or a digit",
                quoted(&word)
            );
            self.fault(&part.place, what);
        }
        Some(word)
    }

    fn one_of<T: DeserializeOwned>(
        &mut self,
        part: &Part<'_>,
        name: &str,
        what: &str,
    ) -> Option<T> {
        let text = self.text(part, name)?;
        let read = serde_json::from_value(Value::from(text.as_str())).ok();
        if read.is_none() {
            self.no_such(part, name, &text, what);
        }
        read
    }

    fn no_such(&mut self, part: &Part<'_>, name: &str, text: &str, what: &str) {
        let what = format!("`{name}` \"{}\" is no {what}", quoted(text));
        self.fault(&part.place, what);
    }

    /// Notes each name that more than one entry of `list` has.
    fn repeated(&mut self, place: &str, list: &str, name: &str, names: &[&str]) {
        let mut seen = BTreeSet::new();
        let twice: BTreeSet<&&str> = names.iter().filter(|name| !seen.insert(**name)).collect();
        for own in twice {
            let what = format!(
                "more than one of `{list}` has the `{name}` \"{}\"",
                quoted(own)
            );
            self.fault(place, what);
        }
    }

    // ---------- the entry ----------

    fn entry(&mut self, json: &Value) -> Option<Draft> {
        // Before anything is read, so that a huge draft costs no work.
        let measured = Bounded::<&Value, DECISION_ENTRY_MAX>::new(json);
        self.in_bounds("`entry`", measured)?;
        if !json.is_object() {
            self.fault("", "`entry` is not an object");
            return None;
        }
        let part = Part {
            json,
            place: String::new(),
        };
        let question = self.text(&part, "question");
        let options = self.options(&part);
        let recommended = self.recommended(&part);
        let recommendation_why = self.text(&part, "recommendation_why");
        let undo_plan = self.undo_plan(&part);
        let priority = self.priority(&part);
        let detail_md = self.any_text(&part, "detail_md");
        let entry = Entry {
            question: question?,
            options: options?,
            recommended: recommended?,
            recommendation_why: recommendation_why?,
            undo_plan,
            priority: priority?,
            detail_md: detail_md?,
        };
        let entry = self.in_bounds("`entry`", BoundedEntry::new(entry))?;
        let option = entry.option(&entry.recommended)?;
        Some(Draft::Entry {
            rating: option.rating(),
            why: Words::new(option.why.clone()).ok()?,
            entry: Box::new(entry),
        })
    }

    fn in_bounds<T>(&mut self, what: &str, measured: Result<T, TooLong>) -> Option<T> {
        measured
            .map_err(|long| self.fault("", format!("{what} is too long: {long}")))
            .ok()
    }

    fn options(&mut self, entry: &Part<'_>) -> Option<Vec<DecisionOption>> {
        let options = self.list(entry, "options")?;
        if options.len() < 2 {
            let what = format!("`options` has {}, and needs at least 2", options.len());
            self.fault("", what);
        }
        let ids = named(options, "id");
        self.repeated("", "options", "id", &ids);
        for id in self.kept() {
            if !ids.contains(&id.0.as_str()) {
                let what = format!(
                    "there is no option \"{}\", which a new draft has to keep under this `id`",
                    quoted(&id.0)
                );
                self.fault("", what);
            }
        }
        let read = options.iter().zip(1..);
        let read: Vec<_> = read.map(|(json, n)| self.option(json, n)).collect();
        read.into_iter().collect()
    }

    /// Whether a later draft is in: then this one can never be the one that is
    /// answered, and it has to keep nothing.
    fn is_too_late(&self) -> bool {
        let mut later = self.decision.drafts.range(self.draft_no..);
        later.next().is_some()
    }

    /// The options that this draft has to offer again.
    fn kept(&self) -> BTreeSet<&'s OptionId> {
        if self.is_too_late() {
            BTreeSet::new()
        } else {
            self.decision.options_to_keep(self.draft_no)
        }
    }

    /// The option of the ruling, if this is the one, and the draft it stands in.
    fn ruled(&self, id: Option<&String>) -> Option<(u32, &'s DecisionOption)> {
        let ruled = self.decision.ruled_option();
        ruled.filter(|(_, option)| !self.is_too_late() && id == Some(&option.id.0))
    }

    /// The rows of the option of the ruling. They are not checked again: the core
    /// makes their tasks from the draft of the ruling, and a dep can have ended since.
    /// The class can change: the option of a ruling that waits for a draft has none, so
    /// a new draft can only add one (F2-J88).
    fn ruled_rows(
        &mut self,
        part: &Part<'_>,
        (draft_no, ruled): (u32, &DecisionOption),
        texts: [&Option<String>; 2],
    ) -> Vec<OptionRow> {
        let [title, summary] = texts;
        let is_changed = |text: &Option<String>, was| text.as_ref().is_some_and(|text| text != was);
        let rows = self.list(part, "rows");
        let is_new = |rows: &Vec<Value>| {
            let rows = serde_json::from_value(Value::from(rows.clone()));
            rows.ok().as_ref() != Some(&ruled.rows)
        };
        let changed = [
            ("`title`", is_changed(title, &ruled.title)),
            ("`summary`", is_changed(summary, &ruled.summary)),
            ("`rows`", rows.is_some_and(is_new)),
        ];
        let changed = changed.into_iter().filter(|(_, is_changed)| *is_changed);
        let changed: Vec<&str> = changed.map(|(name, _)| name).collect();
        if !changed.is_empty() {
            let what = format!(
                "the core carries this option out as draft {draft_no} has it, so these have to stay \
                 as they are there: {}",
                changed.join(", ")
            );
            self.fault(&part.place, what);
        }
        ruled.rows.clone()
    }

    fn option(&mut self, json: &Value, n: usize) -> Option<DecisionOption> {
        let part = self.part("", "option", json, "id", n)?;
        let id = self.word(&part, "id");
        let title = self.text(&part, "title");
        let summary = self.text(&part, "summary");
        let effort_days = self.effort_days(&part);
        let reversibility = self.one_of(&part, "reversibility", "grade");
        let why = self.text(&part, "why");
        // The record of the draft gives it as its reason (F2-J28).
        if let Some(Err(long)) = why.clone().map(Words::new) {
            self.fault(&part.place, format!("`why` is too long: {long}"));
        }
        let irreversible_class = self.irreversible_class(&part);
        let ruled = self.ruled(id.as_ref());
        let rows = match ruled {
            Some(ruled) => Some(self.ruled_rows(&part, ruled, [&title, &summary])),
            None => self.rows(&part),
        };
        if self.decision.asked.source == DecisionSource::Redesign
            && rows.as_ref().is_some_and(Vec::is_empty)
        {
            self.fault(&part.place, "`rows` is empty, and a redesign needs a task");
        }
        if ruled.is_none() && self.replaces_research() && !begins_with_research(rows.as_deref()) {
            self.fault(
                &part.place,
                "the first of `rows` is not of the kind `research`, and this redesign replaces a \
                 `research` task",
            );
        }
        Some(DecisionOption {
            id: OptionId(id?),
            title: title?,
            summary: summary?,
            effort_days: effort_days?,
            reversibility: reversibility?,
            why: why?,
            irreversible_class,
            rows: rows?,
        })
    }

    fn effort_days(&mut self, option: &Part<'_>) -> Option<Number> {
        let days = self.field(option, "effort_days", "a number", Value::as_number)?;
        let allowed = 0.0..=f64::from(EFFORT_DAYS_MAX);
        if !days.as_f64().is_some_and(|days| allowed.contains(&days)) {
            let what = format!("`effort_days` is {days}, and goes from 0 to {EFFORT_DAYS_MAX}");
            self.fault(&option.place, what);
        }
        Some(days.clone())
    }

    /// A run that says nothing of it has not said that there is none.
    fn irreversible_class(&mut self, option: &Part<'_>) -> Option<IrreversibleClass> {
        let name = "irreversible_class";
        if option.json.get(name).is_some_and(Value::is_null) {
            return None;
        }
        self.one_of(option, name, "class")
    }

    fn recommended(&mut self, entry: &Part<'_>) -> Option<OptionId> {
        let id = self.text(entry, "recommended")?;
        let options = entry.json.get("options").and_then(Value::as_array);
        if options.is_some_and(|options| !named(options, "id").contains(&id.as_str())) {
            self.no_such(entry, "recommended", &id, "`id` of an option");
        }
        Some(OptionId(id))
    }

    /// Only the class of the recommended option lets a draft do without a plan
    /// (F2-J71).
    fn undo_plan(&mut self, entry: &Part<'_>) -> Option<UndoPlan> {
        let Some(json) = given(entry.json, "undo_plan") else {
            let recommended = entry.json.get("recommended");
            let options = entry.json.get("options").and_then(Value::as_array);
            let mut options = options.into_iter().flatten();
            let option = options.find(|option| option.get("id") == recommended);
            if option.is_some_and(|option| given(option, "irreversible_class").is_none()) {
                self.fault(
                    "",
                    "`undo_plan` is missing, and the recommended option has no `irreversible_class`",
                );
            }
            return None;
        };
        if !json.is_object() {
            self.fault("", "`undo_plan` is not an object");
            return None;
        }
        let part = Part {
            json,
            place: "undo_plan".to_owned(),
        };
        let files = self.texts(&part, "files");
        let config = self.texts(&part, "config");
        let knobs = self.texts(&part, "knobs");
        let prs = self.texts(&part, "prs");
        let rows = self.rows(&part);
        Some(UndoPlan {
            files: files?,
            config: config?,
            knobs: knobs?,
            prs: prs?,
            rows: rows?,
        })
    }

    /// P0 goes before all other work and past the pace, which no draft can ask.
    fn priority(&mut self, entry: &Part<'_>) -> Option<Priority> {
        let priority = self.one_of(entry, "priority", "priority")?;
        if priority == Priority::P0 {
            self.fault("", "`priority` P0 is not for a decision");
        }
        Some(priority)
    }

    // ---------- the rows ----------

    fn rows(&mut self, part: &Part<'_>) -> Option<Vec<OptionRow>> {
        let rows = self.list(part, "rows")?;
        if rows.len() > MAX_FOLLOW_UPS {
            let what = format!(
                "`rows` has {}, at most {MAX_FOLLOW_UPS}, so none of them is checked yet",
                rows.len()
            );
            self.fault(&part.place, what);
            return None;
        }
        let keys = named(rows, "key");
        self.repeated(&part.place, "rows", "key", &keys);
        let circle = in_a_circle(rows).into_iter();
        let circle: Vec<String> = circle.map(|key| format!("\"{}\"", quoted(key))).collect();
        if !circle.is_empty() {
            let what = format!(
                "the `deps` go in a circle in the rows {}",
                circle.join(", ")
            );
            self.fault(&part.place, what);
        }
        let read = rows.iter().zip(1..);
        let read: Vec<_> = read
            .map(|(json, n)| self.row(&part.place, json, n, &keys))
            .collect();
        read.into_iter().collect()
    }

    fn row(&mut self, within: &str, json: &Value, n: usize, keys: &[&str]) -> Option<OptionRow> {
        let part = self.part(within, "row", json, "key", n)?;
        let key = self.word(&part, "key");
        if let Some(key) = key.as_ref().filter(|key| key.parse::<TaskId>().is_ok()) {
            self.fault(&part.place, format!("`key` \"{key}\" is the id of a task"));
        }
        let kind = self.kind(&part);
        let name = self.text(&part, "name");
        self.one_line(&part, "name", name.as_ref());
        let characters = name.as_ref().map_or(0, |name| name.chars().count());
        if characters > ROW_NAME_MAX {
            let what = format!("`name` has {characters} characters, at most {ROW_NAME_MAX}");
            self.fault(&part.place, what);
        }
        let text = self.text(&part, "text");
        let footprint = self.footprint(&part);
        let required_tags = self.at_most(&part, "required_tags", ROW_TAGS_MAX);
        for tag in required_tags.iter().flatten() {
            let ends_are_visible = tag.starts_with(is_visible) && tag.ends_with(is_visible);
            if !ends_are_visible || tag.contains(is_control) {
                let what = format!("`required_tags` has \"{}\", which is no tag", quoted(tag));
                self.fault(&part.place, what);
            }
        }
        let deps = self.deps(&part, keys);
        let goal = self.text(&part, "goal");
        self.one_line(&part, "goal", goal.as_ref());
        Some(OptionRow {
            key: key?,
            kind: kind?,
            name: name?,
            text: text?,
            footprint: footprint?,
            required_tags: required_tags?.into_iter().collect(),
            deps: deps?,
            goal: match goal?.as_str() {
                "maintenance" => RowGoal::Maintenance,
                goal => RowGoal::Goal(goal.to_owned()),
            },
        })
    }

    /// `worker` when it is absent (§4).
    fn kind(&mut self, row: &Part<'_>) -> Option<TaskKind> {
        if given(row.json, "kind").is_none() {
            return Some(TaskKind::Worker);
        }
        let text = self.text(row, "kind")?;
        let kind = serde_json::from_value(Value::from(text.as_str())).ok();
        let kind = kind.filter(|kind| carries_out(*kind));
        if kind.is_none() {
            self.no_such(row, "kind", &text, "kind that a draft can ask for");
        }
        kind
    }

    fn footprint(&mut self, row: &Part<'_>) -> Option<Footprint> {
        let json = self.field(row, "footprint", "an object", |json| {
            json.is_object().then_some(json)
        })?;
        let part = Part {
            json,
            place: row.place.clone(),
        };
        let files = self.at_most(&part, "files", ROW_FILES_MAX);
        let area = self.any_text(&part, "area");
        self.one_line(&part, "area", area.as_ref());
        let footprint = Footprint {
            files: files?,
            area: area?,
        };
        for fault in footprint.faults() {
            self.fault(&part.place, fault);
        }
        Some(footprint)
    }

    fn deps(&mut self, row: &Part<'_>, keys: &[&str]) -> Option<Vec<String>> {
        let deps = self.at_most(row, "deps", ROW_DEPS_MAX)?;
        let own = row.json.get("key").and_then(Value::as_str);
        let distinct: BTreeSet<&String> = deps.iter().collect();
        for dep in distinct {
            if let Some(why) = self.no_dep(dep, own, keys) {
                let what = format!("the dep \"{}\" {why}", quoted(dep));
                self.fault(&row.place, what);
            }
        }
        Some(deps)
    }

    /// Why a row that waits for `dep` would never start.
    fn no_dep(&self, dep: &str, own: Option<&str>, keys: &[&str]) -> Option<&'static str> {
        if own == Some(dep) {
            return Some("is the row itself");
        }
        if keys.contains(&dep) {
            return None;
        }
        let task_id = dep.parse().ok();
        let Some(task_id) = task_id.filter(|id| self.state.tasks.contains_key(id)) else {
            return Some("is neither the `key` of a row in the same list nor the id of a task");
        };
        // Where the edge of the row ends once the option is carried out: at each row of
        // the option when a redesign replaced the task.
        let ends_at = self.state.followed_by(task_id);
        let ahead = |task_id: &TaskId| {
            self.state.all_from(*task_id, |row| {
                let mut next = self.state.must_follow(row);
                next.extend(row.deps.keys());
                next
            })
        };
        if self.decision.redesign_of().is_some_and(|replaced| {
            // An option before this draft can have carried the work on.
            let have_it = self.state.followed_by(replaced);
            let mut ends_at = ends_at.iter();
            ends_at.any(|task_id| have_it.iter().any(|it| ahead(task_id).contains(it)))
        }) {
            return Some(
                "is the task that this redesign replaces, or waits for it: that task closes once \
                 an option is chosen, and its work goes to the rows of the option",
            );
        }
        let is_lost = |task_id: &TaskId| {
            let edge = self.state.edge_state(*task_id, Until::Done);
            edge == EdgeState::Lost
        };
        let lost = ends_at.into_iter().find(is_lost)?;
        Some(if self.state.replaced_in_words(lost).is_none() {
            "has ended without its work, and no other task does it"
        } else if lost == task_id {
            "worked for an option that another one replaced, and no task does its work now"
        } else {
            "left its work to a task of an option that another one replaced, and no task does it now"
        })
    }

    /// Whether the rows take the place of a `research` task. The tasks that wait for
    /// that one then wait for the first row, and for its findings (F2-J3).
    fn replaces_research(&self) -> bool {
        let replaced = self.decision.redesign_of();
        let replaced = replaced.and_then(|id| self.state.tasks.get(&id));
        replaced.is_some_and(|task| task.kind == TaskKind::Research)
    }

    // ---------- a duplicate ----------

    /// Refusal 11 of §11.
    fn duplicate(&mut self, json: &Value) -> Option<DecisionId> {
        let Some(id) = json.as_str() else {
            self.fault("", "`duplicate_of` is not a text");
            return None;
        };
        let asked = &self.decision.asked;
        let id = DecisionId::from(id);
        let why = if asked.source == DecisionSource::Redesign {
            "`duplicate_of` is not for a redesign, which needs tasks of its own".to_owned()
        } else if !self.decision.can_be_a_duplicate() {
            "`duplicate_of` is only for the first draft of a decision".to_owned()
        } else if let Some(other) = self.state.decisions.get(&id) {
            match self.decision.check_duplicate_of(other) {
                Ok(()) => return Some(id),
                Err(NoDuplicate::Itself) => format!("`duplicate_of` names {id} itself"),
                Err(NoDuplicate::NoAnswer) => {
                    format!("`duplicate_of` names {id}, which is closed with no answer")
                }
                Err(NoDuplicate::AnsweredByTheDriver) => format!(
                    "`duplicate_of` names {id}, which the driver answered, and {} is the user's",
                    asked.decision_id
                ),
            }
        } else {
            format!("`duplicate_of` \"{}\" is no decision", quoted(&id.0))
        };
        self.fault("", why);
        None
    }
}
