//! The core's one GitHub client (flow 6 §6): the [`GitHub`] trait the effect
//! runner and the poller call, [`HttpGitHub`] for the real API and
//! [`FileFake`], a JSON-file GitHub that a test and a killed and restarted
//! core share.
//!
//! Every write the core makes follows one pattern: a recorded intent, an
//! idempotent call that reads first, and a recorded read-back (flow 6 §2
//! step 5). This crate only makes the calls; the core records.

mod fake;
mod http;

pub use fake::{CiScript, FakePr, FakeRepo, FakeRuleset, FileFake, World};
pub use http::{HttpGitHub, install_crypto_provider};

use fc_domain::model::RevokeOutcome;
use fc_domain::payload::{BranchRunObserved, PrObserved, PrUnreadable};
use fc_domain::{PrRef, RepoName, Span, Timestamp};
use sha2::{Digest, Sha256};
use std::fmt;
use std::future::Future;

/// A secret: a token that never reaches an event, a log line or the spool.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// What events record in place of the token (F5-J11).
    #[must_use]
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.0)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret({})", self.fingerprint())
    }
}

/// `sha256:` and the first 16 hex digits of the token's SHA-256.
#[must_use]
pub fn fingerprint(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    format!("sha256:{}", hex(digest.iter().take(8)))
}

/// Lowercase hex, two digits a byte.
pub(crate) fn hex<'a>(bytes: impl Iterator<Item = &'a u8>) -> String {
    bytes
        .flat_map(|b| [b >> 4, b & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// How the core authenticates to GitHub (J105).
#[derive(Clone)]
pub enum Credentials {
    /// The user's `gh` OAuth token. Job tokens are this token: no expiry, and
    /// revoking it would log the user out, so revocation is `skipped`.
    Dev { token: Secret },
    /// The user-owned GitHub App. Not built yet: every call that needs an
    /// installation token fails with [`GitHubError::Unsupported`].
    App { app_id: u64, key: Secret },
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dev { token } => write!(f, "Dev({})", token.fingerprint()),
            Self::App { app_id, .. } => write!(f, "App({app_id})"),
        }
    }
}

/// An open PR as the lookup or a write returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrHandle {
    pub number: u64,
    pub head_sha: String,
}

/// A PR to create: head branch into base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPr {
    pub repo: RepoName,
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
}

/// One poll of one repo: every open factory PR and every PR the caller still
/// tracks, the newest completed run per workflow on the integration branch's
/// head, and the rate budget left. `observed_at` is left at zero: the poller
/// stamps the time it records. A tracked PR is in `prs` or in `unreadable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSnapshot {
    pub prs: Vec<PrObserved>,
    /// The tracked PRs GitHub could not read while it read the rest (F6-J17).
    pub unreadable: Vec<PrUnreadable>,
    pub branch_runs: Vec<BranchRunObserved>,
    pub rate_remaining: u32,
}

impl RepoSnapshot {
    /// The observation of one PR the caller tracked, for a caller that acts
    /// on it. A PR that is not in `prs` was not read: its absence says
    /// nothing about its auto-merge or its queue entry, so it is an error
    /// and never "off".
    pub fn tracked(self, pr: &PrRef) -> Result<PrObserved> {
        if let Some(seen) = self.prs.into_iter().find(|seen| seen.pr_ref() == *pr) {
            return Ok(seen);
        }
        let reason = self
            .unreadable
            .into_iter()
            .find(|failed| failed.repo == pr.repo && failed.pr == pr.number)
            .map_or_else(|| NOT_IN_ANSWER.to_owned(), |failed| failed.reason);
        Err(GitHubError::PrUnreadable {
            pr: pr.number,
            reason,
        })
    }
}

/// The reason for a tracked PR that an answer has neither data nor an error for.
pub(crate) const NOT_IN_ANSWER: &str = "the answer has no such pull request";

/// The reason for a tracked PR whose answer lacks a field the core reads, or
/// holds a value it does not know. Such a PR was not read (F6-J19).
pub(crate) const WRONG_SHAPE: &str = "the answer's pull request is not of the shape the core reads";

/// The repo settings as read back after applying them (flow 6 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedSettings {
    pub ruleset: String,
    pub required_checks: Vec<String>,
    pub auto_delete_branches: bool,
    pub merge_queue: bool,
}

/// A job token. Only the fingerprint is recorded (J100).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintedToken {
    pub token: Secret,
    pub permissions: Vec<String>,
    pub expires_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitHubError {
    /// A 403 or 429 with a rate-limit signal; no call before `until`.
    #[error("rate limited ({status}) until {until:?}")]
    RateLimited {
        status: u16,
        retry_after_s: Option<u32>,
        until: Timestamp,
    },
    #[error("GitHub answered {status}: {message}")]
    Api { status: u16, message: String },
    /// GitHub read the rest of the answer and not this PR (F6-J17).
    #[error("GitHub cannot read pull request {pr}: {reason}")]
    PrUnreadable { pr: u64, reason: String },
    #[error("transport: {0}")]
    Transport(String),
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("the fake GitHub: {0}")]
    Fake(String),
}

pub type Result<T> = std::result::Result<T, GitHubError>;

/// The ruleset name the core creates and reads on an enrolled repo.
pub const RULESET: &str = "factory";

/// What flow 6 needs from GitHub. Reads are safe to repeat; each write is
/// preceded by a read in the caller, so a repeat after a crash is a no-op.
pub trait GitHub: Send + Sync + 'static {
    /// The open PR whose head is `head`, if any.
    fn find_open_pr(
        &self,
        repo: &RepoName,
        head: &str,
    ) -> impl Future<Output = Result<Option<PrHandle>>> + Send;

    fn create_pr(&self, pr: &NewPr) -> impl Future<Output = Result<PrHandle>> + Send;

    fn update_pr(
        &self,
        repo: &RepoName,
        number: u64,
        title: &str,
        body: &str,
    ) -> impl Future<Output = Result<PrHandle>> + Send;

    /// One query per repo (F6-J8): every open PR whose head starts with
    /// `task/`, each PR in `tracked` whatever its state, and the integration
    /// branch's head runs. A tracked PR that cannot be read is reported in
    /// the snapshot; an error is a failure of the whole poll. A caller that
    /// acts on one PR reads it with [`RepoSnapshot::tracked`].
    fn observe(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> impl Future<Output = Result<RepoSnapshot>> + Send;

    /// Turns auto-merge on if the PR's head is `expected_head` at the call
    /// (GraphQL `enablePullRequestAutoMerge` with `expectedHeadOid`). The
    /// head is checked this once: GitHub keeps auto-merge on when someone
    /// with write access pushes, and merges the head that turns green.
    fn enable_auto_merge(
        &self,
        pr: &PrRef,
        expected_head: &str,
    ) -> impl Future<Output = Result<()>> + Send;

    fn disable_auto_merge(&self, pr: &PrRef) -> impl Future<Output = Result<()>> + Send;

    fn dequeue(&self, pr: &PrRef) -> impl Future<Output = Result<()>> + Send;

    /// The fallback direct merge of a repo without a queue (J84), pinned to
    /// `sha`. Returns the merge commit.
    fn merge(&self, pr: &PrRef, sha: &str) -> impl Future<Output = Result<String>> + Send;

    /// Ensures the integration branch's ruleset has the merge queue, requires
    /// every check in `required_checks` and blocks on CodeQL alerts of high
    /// severity or above, and that the repo deletes head branches on merge;
    /// then reads the settings back. Checks an existing ruleset already
    /// requires stay required, so the read-back may list more. A read-back
    /// that lacks one of `required_checks` is an error: the settings are
    /// then not applied.
    fn apply_settings(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        required_checks: &[String],
    ) -> impl Future<Output = Result<AppliedSettings>> + Send;

    fn mint_token(
        &self,
        repo: &RepoName,
        permissions: &[String],
    ) -> impl Future<Output = Result<MintedToken>> + Send;

    fn revoke_token(&self, fingerprint: &str)
    -> impl Future<Output = Result<RevokeOutcome>> + Send;

    /// The secret behind a fingerprint this client minted, for `Assign` and
    /// `TokenGrant`. `None` when it is not known, e.g. after a restart.
    fn token(&self, fingerprint: &str) -> Option<Secret>;
}

/// True for a PR the factory opened: its head is a task branch (F5-J16).
#[must_use]
pub fn is_factory_branch(head: &str) -> bool {
    head.starts_with("task/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_is_the_first_sixteen_hex_digits_of_the_sha256() {
        assert_eq!(fingerprint("gho_test"), "sha256:bd64091717dc440f");
    }

    #[test]
    fn a_secret_exposes_its_token_and_debugs_as_its_fingerprint() {
        let secret = Secret::new("gho_test");

        assert_eq!(secret.expose(), "gho_test");
        assert_eq!(format!("{secret:?}"), "Secret(sha256:bd64091717dc440f)");
    }

    fn observed(number: u64) -> PrObserved {
        PrObserved {
            repo: RepoName("acme/widgets".into()),
            pr: number,
            head_sha: "2222222222222222222222222222222222222222".into(),
            base: "main".into(),
            state: fc_domain::model::PrState::Open,
            draft: false,
            mergeable: fc_domain::model::Mergeable::Mergeable,
            checks: Vec::new(),
            auto_merge: true,
            queue_entry: None,
            merge_commit_sha: None,
            observed_at: Timestamp(0),
        }
    }

    #[test]
    fn a_tracked_pr_is_its_observation_or_an_error_and_never_absent() {
        let repo = RepoName("acme/widgets".into());
        let pr = |number| PrRef {
            repo: repo.clone(),
            number,
        };
        let snapshot = RepoSnapshot {
            prs: vec![observed(1), observed(2)],
            unreadable: vec![
                PrUnreadable {
                    repo: RepoName("acme/other".into()),
                    pr: 3,
                    reason: "another repo's".into(),
                },
                PrUnreadable {
                    repo: repo.clone(),
                    pr: 4,
                    reason: "another PR's".into(),
                },
                PrUnreadable {
                    repo: repo.clone(),
                    pr: 3,
                    reason: "Could not resolve to a PullRequest with the number of 3.".into(),
                },
            ],
            branch_runs: Vec::new(),
            rate_remaining: 5_000,
        };
        let other_repo = PrRef {
            repo: RepoName("acme/other".into()),
            number: 1,
        };

        assert_eq!(snapshot.clone().tracked(&pr(2)), Ok(observed(2)));
        assert_eq!(
            snapshot.clone().tracked(&pr(3)),
            Err(GitHubError::PrUnreadable {
                pr: 3,
                reason: "Could not resolve to a PullRequest with the number of 3.".into(),
            })
        );
        assert_eq!(
            snapshot.clone().tracked(&pr(5)),
            Err(GitHubError::PrUnreadable {
                pr: 5,
                reason: "the answer has no such pull request".into(),
            })
        );
        assert_eq!(
            snapshot.tracked(&other_repo),
            Err(GitHubError::PrUnreadable {
                pr: 1,
                reason: "the answer has no such pull request".into(),
            })
        );
    }

    #[test]
    fn credentials_debug_without_their_secrets() {
        let dev = Credentials::Dev {
            token: Secret::new("gho_test"),
        };
        let app = Credentials::App {
            app_id: 42,
            key: Secret::new("pem"),
        };

        assert_eq!(format!("{dev:?}"), "Dev(sha256:bd64091717dc440f)");
        assert_eq!(format!("{app:?}"), "App(42)");
    }
}
