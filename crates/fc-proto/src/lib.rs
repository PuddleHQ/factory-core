//! The wire contracts of the core: `factory.hostlink.v1` between the core and
//! a host daemon (flow 5 §3.1) and `factory.operator.v1` behind the `core` CLI.
//! [`branch`] is the one rule both ends of the host link hold a branch name to,
//! [`checkout`] the one rule for the files beside a checkout or a worktree,
//! [`link`] the one rule for the size of a message, [`remote`] the one rule for the URL
//! of a remote, and [`shown`] the one rule for a text on the screen of a person.

pub mod branch;
pub mod checkout;
pub mod link;
pub mod remote;
pub mod shown;

/// Where the run of a `Worktree.judged_head` finds its subject, relative to
/// its working directory: the checkout of the head, and the diff of the head
/// against its base. The core names both in the prompt and the daemon makes
/// both. The run of a `Worktree.read_branch` has `CHECKOUT` and `LAST_FAILURE`
/// in the same places.
pub mod judged {
    pub const CHECKOUT: &str = "head";
    pub const DIFF: &str = "base.diff";
    /// Why the last result was not valid: the core's `Worktree.last_failure`
    /// at the start, and the errors of the run's own result before its
    /// resume. Somebody else's words reach the run in this file and the two
    /// below. A prompt names a file and never holds them, because the CLI
    /// reads the file that an `@path` in a prompt names.
    pub const LAST_FAILURE: &str = "last-failure.txt";
    /// The last verdict on the pull request: the core's
    /// `Worktree.previous_verdict`.
    pub const PREVIOUS_VERDICT: &str = "previous-verdict.txt";
    /// The task the pull request is for: the core's `Worktree.task_text`.
    pub const TASK: &str = "task.txt";
}

/// Where a run that works in a worktree finds its `Worktree.files`. The core
/// names them in the prompt and the daemon writes them. For a run that only
/// reads they stand in its working directory.
pub mod beside {
    /// The directory of the files has the name of the worktree with this
    /// behind it, and stands next to it.
    pub const SUFFIX: &str = "-files";

    /// The directory for attempt `attempt`, as a path from its worktree.
    #[must_use]
    pub fn from_worktree(attempt: u32) -> String {
        format!("../a{attempt}{SUFFIX}")
    }
}

/// `factory.hostlink.v1`: `Register` and the bidirectional `Link` stream.
pub mod hostlink {
    pub mod v1 {
        tonic::include_proto!("factory.hostlink.v1");
    }
}

/// `factory.operator.v1`: the operator commands of the skeleton.
pub mod operator {
    pub mod v1 {
        tonic::include_proto!("factory.operator.v1");
    }
}
