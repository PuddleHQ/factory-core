//! What a run that only reads gets, and the text files beside it (flow 5
//! §3.10). The core checks the files with [`check_files`] when it makes them,
//! and the daemon before it writes them, so no `Assign` is sent that every
//! daemon refuses.
#![warn(clippy::pedantic)]

use crate::hostlink::v1::{TextFile, Worktree};
use crate::judged;

/// The most files beside a checkout.
pub const FILES_MAX: usize = 16;

/// The most bytes of the names and the texts of all files together: a quarter
/// of what one message carries ([`crate::link::MESSAGE_MAX`]).
pub const FILES_BYTES_MAX: usize = 4 * 1024 * 1024;

/// The longest name of a file, its `.txt` included.
pub const FILE_NAME_MAX: usize = 100;

impl Worktree {
    /// Whether the run judges a head or reads a branch. It then starts in a
    /// plain directory with the checkout in it, and not in a worktree. It has
    /// no brief, and nothing in the checkout may instruct or configure it.
    #[must_use]
    pub fn only_reads(&self) -> bool {
        self.judged_head || !self.read_branch.is_empty()
    }
}

/// Passes files that can be written beside a checkout. A name is one path
/// segment that ends with `.txt`, so it leads out of no directory, and it is no
/// file that the runtime takes instructions or settings from.
///
/// # Errors
///
/// The rule that is broken. A name can hold the words of a run, so a refused
/// one is not repeated: its place in the list says which it is.
pub fn check_files(files: &[TextFile]) -> Result<(), String> {
    if files.len() > FILES_MAX {
        return Err(format!(
            "{} files, and a checkout has at most {FILES_MAX} beside it",
            files.len()
        ));
    }
    for (at, file) in files.iter().enumerate() {
        let number = at + 1;
        if !is_plain(&file.name) {
            return Err(format!(
                "the name of file {number} must be letters, digits, '-' or '_' and then '.txt', \
                 starting with a letter or a digit, and at most {FILE_NAME_MAX} bytes"
            ));
        }
        if file.name == judged::LAST_FAILURE {
            return Err(format!(
                "file {number} has the name of the daemon's own {}",
                judged::LAST_FAILURE
            ));
        }
        if files[..at].iter().any(|before| before.name == file.name) {
            return Err(format!("file {number} has the name of one before it"));
        }
    }
    let bytes: usize = files.iter().map(|f| f.name.len() + f.text.len()).sum();
    if bytes > FILES_BYTES_MAX {
        return Err(format!(
            "the files have {bytes} bytes, and all of them together may have {FILES_BYTES_MAX}"
        ));
    }
    Ok(())
}

fn is_plain(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    name.len() <= FILE_NAME_MAX
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .strip_suffix(".txt")
            .is_some_and(|stem| stem.chars().all(plain))
}
