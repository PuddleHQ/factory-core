//! The check of a command at the daemon's boundary. A job or task id becomes
//! a path segment (the ledger, the run directory, the worktree), an argument
//! of git and part of the credential helper's shell command, so it is held
//! to a narrow alphabet before anything uses it. A branch is an argument of
//! git only, and may be any name git takes that a shell would not read.

use fc_proto::checkout::check_files;
use fc_proto::hostlink::v1::{Worktree, core_msg::Body};

/// A name that is one path segment and no option: letters, digits, `-`, `_`
/// and `.`, starting with a letter or a digit.
fn segment(what: &str, value: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let ok = value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value.len() <= 100
        && value.chars().all(plain);
    ok.then_some(()).ok_or_else(|| {
        format!(
            "{what} {value:?} must be letters, digits, '-', '_' or '.', starting with a letter or a digit"
        )
    })
}

/// A branch name git takes that no shell reads: the rule the core held the
/// integration branch to when the repo was enrolled.
fn branch(what: &str, value: &str) -> Result<(), String> {
    fc_proto::branch::check(value).map_err(|why| format!("{what} {why}"))
}

/// A commit id, or nothing.
fn sha_or_empty(what: &str, value: &str) -> Result<(), String> {
    let ok = value.len() <= 64 && value.chars().all(|c| c.is_ascii_hexdigit());
    ok.then_some(())
        .ok_or_else(|| format!("{what} {value:?} is not a commit id"))
}

/// A checkout to read names its branch and its files, and nothing that
/// another placement works from. Its directory is that of its job: a
/// placement deletes what is there, and the directory of a task holds the
/// work of its attempts.
fn read_checkout(job_id: &str, wt: &Worktree) -> Result<(), String> {
    let of_another = [
        &wt.branch,
        &wt.start_from_sha,
        &wt.previous_verdict,
        &wt.task_text,
    ];
    if wt.judged_head || of_another.iter().any(|field| !field.is_empty()) {
        return Err("a checkout to read names its branch and its files only".to_owned());
    }
    if wt.task_id != job_id {
        return Err(format!(
            "a checkout to read is placed for its job {job_id:?}, not for {:?}",
            wt.task_id
        ));
    }
    branch("read_branch", &wt.read_branch)?;
    check_files(&wt.files)
}

/// Refuses a command whose job, task, branch or commit could leave its
/// directory, read as an option, or end a quoted string.
pub fn check(body: &Body) -> Result<(), String> {
    match body {
        Body::Assign(a) => {
            segment("job_id", &a.job_id)?;
            let wt = a.worktree.clone().unwrap_or_default();
            segment("task_id", &wt.task_id)?;
            if !wt.read_branch.is_empty() {
                return read_checkout(&a.job_id, &wt);
            }
            check_files(&wt.files)?;
            if wt.judged_head {
                // Nothing writes them, and its prompt could name them.
                if !wt.files.is_empty() {
                    return Err("a judged head has no list of files".to_owned());
                }
                // Checked out at its commit, on no branch.
                if !wt.branch.is_empty() || wt.start_from_sha.is_empty() {
                    return Err("a judged head names its commit and no branch".to_owned());
                }
                // Git reads a shorter one as the name of a ref when it
                // fetches.
                if wt.start_from_sha.len() != 40 {
                    return Err(format!(
                        "start_from_sha {:?} is not a whole commit id of 40 hex digits",
                        wt.start_from_sha
                    ));
                }
            } else {
                branch("branch", &wt.branch)?;
            }
            // An empty base is left to the placement, which names it.
            if !wt.base_branch.is_empty() {
                branch("base_branch", &wt.base_branch)?;
            }
            sha_or_empty("start_from_sha", &wt.start_from_sha)
        }
        Body::Kill(k) => segment("job_id", &k.job_id),
        Body::Directive(d) => segment("job_id", &d.job_id),
        Body::Interrupt(i) => segment("job_id", &i.job_id),
        Body::TokenGrant(g) => segment("job_id", &g.job_id),
        Body::Cleanup(c) => segment("task_id", &c.task_id),
        Body::Ack(_) | Body::BriefReply(_) => Ok(()),
    }
}
