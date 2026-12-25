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

pub use fake::{
    CiScript, FakePr, FakeQueue, FakeRepo, FakeRuleset, FakeStatus, FileFake, KeptOut, World,
};
pub use http::{HttpGitHub, install_crypto_provider};

use fc_domain::model::{BranchHead, RevokeOutcome, StatusState};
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
    /// The PRs of `prs` whose changed files this poll asked for in vain, and
    /// why (F6-J22). For the core's log only: no fact is missing but the
    /// list, and an earlier list of the same head still stands.
    pub unlisted: Vec<(u64, String)>,
    pub branch_runs: Vec<BranchRunObserved>,
    /// The checks that the rules in force on the integration branch require,
    /// read whole in this poll or, under a rate limit, in the last one that
    /// could (F6-J64).
    pub required_checks: Vec<String>,
    /// What is left of the hourly budget that the polls are paid from.
    pub rate_remaining: u32,
}

/// What an arm, a disarm or a close reads of its PR right before it acts. It
/// holds no changed files: none of them needs these, so none waits for them
/// (F6-J23).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmState {
    pub head_sha: String,
    pub auto_merge: bool,
    pub queued: bool,
    pub merge_commit: Option<String>,
    /// Closed without a merge.
    pub closed: bool,
    /// When somebody last opened it again, as GitHub writes a time. `None` too
    /// when GitHub does not say.
    pub reopened_at: Option<String>,
}

impl ArmState {
    #[must_use]
    pub fn is_merged(&self) -> bool {
        self.merge_commit.is_some()
    }
}

/// The context of the status that carries the core's verdict.
pub(crate) const REVIEW: &str = "review";

/// Whether GitHub takes the context of a status for `review`: it ignores the
/// case.
pub(crate) fn is_review(context: &str) -> bool {
    context.eq_ignore_ascii_case(REVIEW)
}

/// The newest `review` status on a commit, whoever posted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenStatus {
    /// As it was posted, so perhaps `Review`. The core posts `review`, and an
    /// observation and a required name are compared exactly, so a status of
    /// another case is never the core's own (F6-J40).
    pub context: String,
    /// `None` for a state that the core never posts, such as `pending`.
    pub state: Option<StatusState>,
    pub description: Option<String>,
}

impl SeenStatus {
    /// Whether this is what `post_status` with these arguments leaves.
    #[must_use]
    pub fn says(&self, state: StatusState, description: &str) -> bool {
        self.context == REVIEW
            && self.state == Some(state)
            && self.description.as_deref() == Some(description)
    }

    pub(crate) fn new(context: &str, state: &str, description: Option<&str>) -> Self {
        Self {
            context: context.to_owned(),
            state: match state {
                "success" => Some(StatusState::Success),
                "failure" => Some(StatusState::Failure),
                _ => None,
            },
            description: description.map(str::to_owned),
        }
    }
}

/// The most characters of a status description. GitHub's documentation names
/// no limit; other clients found that it refuses more than 140 (F6-J39).
pub(crate) const MAX_DESCRIPTION: usize = 140;

/// Refuses a description that must not go out, before any call: one that
/// GitHub would refuse, one that may read back as no description, and one with
/// a control character or a token in it. The text is public. It is not
/// changed, or the next read would not find what the caller posted. GitHub
/// may drop space at an end, and the same happens then.
fn check_description(description: &str) -> Result<()> {
    let length = description.chars().count();
    let refused = if length > MAX_DESCRIPTION {
        format!("a status description of {length} characters, at most {MAX_DESCRIPTION}")
    } else if description.trim().is_empty() {
        "an empty status description".into()
    } else if description.contains(is_control) {
        "a status description with a control character".into()
    } else if description.trim() != description {
        "a status description with space at an end".into()
    } else if TOKEN_PREFIXES.iter().any(|p| description.contains(p)) {
        "a status description with a token".into()
    } else {
        return Ok(());
    };
    Err(GitHubError::Unsupported(refused))
}

/// Refuses all but a full commit id, 40 lower-case hex digits. GitHub answers
/// a branch name, a short id and an id it does not know with an empty list of
/// statuses, which reads as "no status".
pub(crate) fn check_commit(sha: &str) -> Result<()> {
    if sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(GitHubError::Unsupported(format!(
            "{sha:?} is not a full commit id"
        )))
    }
}

/// Refuses a status that must not go out. The client and the fake both ask
/// this, so they refuse the same call with the same words.
pub(crate) fn check_status(sha: &str, description: &str) -> Result<()> {
    check_commit(sha)?;
    check_description(description)
}

/// A PR that is closed, as GitHub answers the call that closes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedPr {
    pub head_sha: String,
    /// The merge commit, if GitHub merged the PR before the call.
    pub merge_commit: Option<String>,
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
    /// A 403 or 429 with a rate-limit signal; the same call is refused before
    /// `until`.
    #[error("rate limited ({status}) until {until:?}")]
    RateLimited {
        status: u16,
        retry_after_s: Option<u32>,
        until: Timestamp,
    },
    #[error("GitHub answered {status}: {message}")]
    Api { status: u16, message: String },
    /// An answer with status 200 that says no to the call itself.
    #[error("GitHub refused the call: {0}")]
    Refused(String),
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

/// The longest error text an event records, in characters.
const MAX_EVENT_TEXT: usize = 300;

/// How every token of GitHub starts.
const TOKEN_PREFIXES: [&str; 6] = ["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"];

impl GitHubError {
    /// Whether GitHub refused the call for what it asks, so that the same
    /// call may get the same answer for ever: no access, no such thing, not
    /// valid. Whether it does is for time to tell. A 404 also comes just
    /// after a creation, and any of these while GitHub fails (F6-J36).
    #[must_use]
    pub fn is_refusal(&self) -> bool {
        match self {
            Self::Api { status, .. } => matches!(status, 401 | 403 | 404 | 410 | 422 | 451),
            Self::Refused(_) | Self::Unsupported(_) => true,
            Self::RateLimited { .. }
            | Self::PrUnreadable { .. }
            | Self::Transport(_)
            | Self::Fake(_) => false,
        }
    }

    /// The error as an event may hold it: on one line, no longer than 300
    /// characters, and with no token in it, whatever GitHub put there.
    #[must_use]
    pub fn event_text(&self) -> String {
        let text = self.to_string().replace(is_control, " ");
        without_tokens(&text).chars().take(MAX_EVENT_TEXT).collect()
    }
}

/// A control character, or one that ends a line or changes the direction of
/// the text on a screen.
fn is_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn without_tokens(text: &str) -> String {
    let in_token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = TOKEN_PREFIXES.iter().filter_map(|p| rest.find(p)).min() {
        let (before, token) = rest.split_at(at);
        out.push_str(before);
        out.push_str("[token]");
        rest = token.trim_start_matches(in_token);
    }
    out.push_str(rest);
    out
}

pub type Result<T> = std::result::Result<T, GitHubError>;

/// The ruleset name the core creates and reads on an enrolled repo.
pub const RULESET: &str = "factory";

/// What flow 6 needs from GitHub. Reads are safe to repeat; each write is
/// preceded by a read in the caller, so a repeat after a crash is a no-op.
pub trait GitHub: Send + Sync + 'static {
    /// The open PR of the branch `head` of the repo itself into `base`, if any,
    /// or one of `linked` into any base. A fork can have a branch of the same
    /// name (F6-J146).
    fn find_open_pr(
        &self,
        repo: &RepoName,
        head: &str,
        base: &str,
        linked: &[u64],
    ) -> impl Future<Output = Result<Option<PrHandle>>> + Send;

    /// What is on `branch`, seen from the integration branch `base` (F5-J83).
    /// `None` says that the repo was read and has no such branch. A repo or a
    /// `base` that GitHub cannot read is an error.
    fn branch_head(
        &self,
        repo: &RepoName,
        branch: &str,
        base: &str,
    ) -> impl Future<Output = Result<Option<BranchHead>>> + Send;

    /// Whether the branch `base` has the commit `sha` (F6-J186). A squash is
    /// another commit than those that it takes in.
    fn has_commit(
        &self,
        repo: &RepoName,
        base: &str,
        sha: &str,
    ) -> impl Future<Output = Result<bool>> + Send;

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
    /// the snapshot; an error is a failure of the whole poll. The changed
    /// files are read by calls of their own (F6-J23).
    fn observe(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> impl Future<Output = Result<RepoSnapshot>> + Send;

    /// One PR as it is now, for a caller that acts on it. A PR that was not
    /// read is [`GitHubError::PrUnreadable`] and never "auto-merge is off".
    fn arm_state(&self, pr: &PrRef) -> impl Future<Output = Result<ArmState>> + Send;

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

    /// The newest status on commit `sha` with the context `review` in any
    /// case, if any. `None` does not mean that the commit exists: GitHub gives
    /// the same answer for a commit it does not know. A `sha` that is no full
    /// commit id is refused before any call, here and in
    /// [`post_status`](Self::post_status).
    fn review_status(
        &self,
        repo: &RepoName,
        sha: &str,
    ) -> impl Future<Output = Result<Option<SeenStatus>>> + Send;

    /// Posts the status `review` on commit `sha`. A second call with the same
    /// arguments is safe: GitHub keeps both statuses, and the newest one
    /// counts. It takes 1,000 per commit and context and refuses the next, so
    /// the caller reads [`review_status`](Self::review_status) first. A
    /// `description` that is empty, is over 140 characters, has space at an end,
    /// or holds a control character or a token is refused before any call.
    fn post_status(
        &self,
        repo: &RepoName,
        sha: &str,
        state: StatusState,
        description: &str,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Closes the PR. One that is closed stays as it is, and one that GitHub
    /// merged first is answered with its merge commit (F6-J41). The caller
    /// turns auto-merge off and takes it out of the queue before.
    fn close_pr(&self, pr: &PrRef) -> impl Future<Output = Result<ClosedPr>> + Send;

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

    #[test]
    fn a_refusal_is_a_no_to_the_call_itself() {
        let api = |status| GitHubError::Api {
            status,
            message: String::new(),
        };
        let refusals: Vec<u16> = (100..600).filter(|s| api(*s).is_refusal()).collect();
        let others = [
            GitHubError::RateLimited {
                status: 403,
                retry_after_s: None,
                until: Timestamp(0),
            },
            GitHubError::PrUnreadable {
                pr: 7,
                reason: "gone".into(),
            },
            GitHubError::Transport("reset".into()),
            GitHubError::Fake("off".into()),
        ];

        assert_eq!(refusals, [401, 403, 404, 410, 422, 451]);
        assert!(GitHubError::Refused("no".into()).is_refusal());
        assert!(GitHubError::Unsupported("the App".into()).is_refusal());
        assert!(!others.iter().any(GitHubError::is_refusal));
    }

    #[test]
    fn the_text_for_an_event_is_one_line_with_no_token_in_it() {
        let text = |message: &str| {
            GitHubError::Api {
                status: 422,
                message: message.into(),
            }
            .event_text()
        };

        assert_eq!(text("a\r\nb\tc\u{1b}d"), "GitHub answered 422: a  b c d");
        for hidden in [
            '\u{61c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202e}',
            '\u{2066}', '\u{2069}',
        ] {
            assert_eq!(
                text(&format!("a{hidden}b")),
                "GitHub answered 422: a b",
                "{hidden:?}"
            );
        }
        for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
            assert_eq!(
                text(&format!("bad \"{prefix}aZ09_b-c.d\", ok")),
                "GitHub answered 422: bad \"[token]\", ok"
            );
        }
        assert_eq!(
            text("ghs_1 then gho_2 and ghs_3"),
            "GitHub answered 422: [token] then [token] and [token]"
        );
    }

    #[test]
    fn the_text_for_an_event_is_cut_at_300_characters() {
        let long = GitHubError::Transport("é".repeat(400)).event_text();

        assert_eq!(long, format!("transport: {}", "é".repeat(289)));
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
