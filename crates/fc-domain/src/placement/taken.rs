//! Flow 4 §4, gates 5 and 6: what the rows in flight hold against the other
//! rows of their repo.

use crate::ids::{RepoName, TaskId};
use crate::model::{JobKind, TaskState};
use crate::rules::reviews;
use crate::state::{State, Task};
use std::collections::{BTreeMap, BTreeSet};

/// The files and the areas that are taken, by repo: one path in two repos is
/// two files. A row holds files while it is `running` or has an open pull
/// request. One that is still being opened counts, and so does every file of
/// the repo while nobody knows which ones a pull request changes. A fix row
/// holds nothing: the owner of its pull request does (F6-J163). Nor does a row
/// whose pull request somebody merged into another branch: nothing of it is on
/// its way to the integration branch while it waits for a person (F6-J186).
#[derive(Debug, Default)]
pub(crate) struct Taken<'a> {
    /// The holders of each path.
    files: BTreeMap<(&'a RepoName, &'a str), BTreeSet<TaskId>>,
    /// The holders of every file of the repo.
    repos: BTreeMap<&'a RepoName, BTreeSet<TaskId>>,
    /// The rows with an open pull request. They hold files and wait for none,
    /// so no two rows wait for each other.
    open_prs: BTreeSet<TaskId>,
    /// The `running` rows of the area, those that wait on their pull request
    /// included.
    areas: BTreeMap<(&'a RepoName, &'a str), BTreeSet<TaskId>>,
}

/// A path that a row names and another row holds.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Shared<'a> {
    pub file: &'a str,
    pub holder: TaskId,
    /// The holder has it only because nobody knows the files of its pull
    /// request.
    pub files_unknown: bool,
}

impl<'a> Taken<'a> {
    pub(crate) fn of(state: &'a State) -> Self {
        let mut taken = Self::default();
        for record in state.landings.iter().filter(|record| record.is_open()) {
            let Some(task) = reviews::row(state, record) else {
                continue;
            };
            let seen = record.observation.as_ref();
            taken.pull_request(task, seen.and_then(|seen| seen.changed_files.as_deref()));
        }
        let open = state.tasks.values().filter(|t| !t.state.is_terminal());
        for task in open.filter(|task| task.fix_of.is_none()) {
            // A push to an open pull request keeps the files that it showed last.
            let is_opening = task.pr_intent.is_some() && !taken.open_prs.contains(&task.task_id);
            if is_opening && !state.gave_up_opening(task.task_id) {
                taken.pull_request(task, None);
            }
            let is_running =
                task.state == TaskState::Running && !state.waits_after_merge_elsewhere(task);
            if is_running && !task.footprint.area.is_empty() {
                let area = (&task.repo, task.footprint.area.as_str());
                taken.areas.entry(area).or_default().insert(task.task_id);
            }
            if is_running || taken.open_prs.contains(&task.task_id) {
                taken.hold(task, literal_files(task));
            }
        }
        taken
    }

    /// `files` is `None` when they are not known.
    fn pull_request(&mut self, task: &'a Task, files: Option<&'a [String]>) {
        self.open_prs.insert(task.task_id);
        match files {
            Some(files) => self.hold(task, files.iter().map(String::as_str)),
            None => hold(&mut self.repos, &task.repo, task.task_id),
        }
    }

    fn hold(&mut self, task: &'a Task, files: impl Iterator<Item = &'a str>) {
        for file in files {
            hold(&mut self.files, (&task.repo, file), task.task_id);
        }
    }

    /// The first path of the row, in sort order, that another row holds, with
    /// the lowest holder.
    pub(super) fn file_of(&self, task: &'a Task) -> Option<Shared<'a>> {
        if self.open_prs.contains(&task.task_id) {
            return None;
        }
        // Only the first of each set, because this runs for each row in every pass.
        let of_the_repo = self.repos.get(&task.repo);
        let shared = literal_files(task).filter_map(|file| {
            let of_the_file = self.files.get(&(&task.repo, file));
            let lowest = [of_the_file, of_the_repo]
                .into_iter()
                .flatten()
                .filter_map(BTreeSet::first);
            let holder = *lowest.min()?;
            let files_unknown = of_the_file.is_none_or(|known| !known.contains(&holder));
            Some(Shared {
                file,
                holder,
                files_unknown,
            })
        });
        shared.min()
    }

    /// Every path of the row that another row holds, once for each holder.
    pub(crate) fn held_against(&self, task: &'a Task) -> impl Iterator<Item = Shared<'a>> {
        let waits = !self.open_prs.contains(&task.task_id);
        let files = literal_files(task).filter(move |_| waits);
        files.flat_map(|file| {
            let of_the_file = self.files.get(&(&task.repo, file));
            let of_the_repo = self.repos.get(&task.repo);
            let holders = of_the_file.into_iter().chain(of_the_repo).flatten();
            holders.map(move |holder| Shared {
                file,
                holder: *holder,
                files_unknown: of_the_file.is_none_or(|known| !known.contains(holder)),
            })
        })
    }

    /// The `running` rows of the row's area in its repo. None for a row without
    /// an area.
    pub(super) fn running_in_area_of(&self, task: &Task) -> BTreeSet<TaskId> {
        let area = (&task.repo, task.footprint.area.as_str());
        self.areas.get(&area).cloned().unwrap_or_default()
    }

    /// Whether a pull request whose files nobody knows holds the row back.
    pub(super) fn waits_for_a_list(&self, task: &Task) -> bool {
        task.fix_of.is_none()
            && self.repos.contains_key(&task.repo)
            && !self.open_prs.contains(&task.task_id)
            && literal_files(task).next().is_some()
    }
}

fn hold<K: Ord>(taken: &mut BTreeMap<K, BTreeSet<TaskId>>, key: K, by: TaskId) {
    taken.entry(key).or_default().insert(by);
}

/// The files that the row names to change. A glob names none: it would hold back
/// half the repo (F4-J13). A row that writes no branch only reads the files that it
/// names, so it holds none and waits for none.
fn literal_files(task: &Task) -> impl Iterator<Item = &str> {
    let changes_files = JobKind::from(task.kind).writes_a_branch();
    let files = task.footprint.files.iter().map(String::as_str);
    files
        .filter(move |_| changes_files)
        .filter(|file| !file.contains(['*', '?', '[', '{']))
}
