//! The wire contracts of the core: `factory.hostlink.v1` between the core and
//! a host daemon (flow 5 §3.1) and `factory.operator.v1` behind the `core` CLI.
//! [`branch`] is the one rule both ends of the host link hold a branch name to.

pub mod branch;

/// Where the run of a `Worktree.judged_head` finds its subject, relative to
/// its working directory: the checkout of the head, and the diff of the head
/// against its base. The core names both in the prompt and the daemon makes
/// both.
pub mod judged {
    pub const CHECKOUT: &str = "head";
    pub const DIFF: &str = "base.diff";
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
