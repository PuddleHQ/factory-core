//! The real GitHub: REST and GraphQL over reqwest, one client per core.
//!
//! The reader is rate-aware (flow 6 §6, F6-J8): it tracks the budget from
//! the response headers, honours `Retry-After` or the reset header on a 403
//! or 429, and otherwise backs off 120 s, doubling to a 15 min cap. While it
//! backs off, every call fails at once with [`GitHubError::RateLimited`]. An
//! hourly budget that is used up holds back only the calls that it pays for:
//! REST and GraphQL each have their own.
//! REST reads are conditional (`If-None-Match`): a 304 answers from the
//! cache and costs no budget. The changed files of a PR are read by calls of
//! their own, and only until the list at a head is known (F6-J23).

use crate::{
    AppliedSettings, ArmState, BranchRunObserved, ClosedPr, Credentials, GitHub, GitHubError,
    MintedToken, NOT_IN_ANSWER, NewPr, PrHandle, PrObserved, PrRef, PrUnreadable, REVIEW, RULESET,
    RepoName, RepoSnapshot, Result, RevokeOutcome, Secret, SeenStatus, Span, StatusState,
    Timestamp, WRONG_SHAPE, check_commit, check_status, is_factory_branch, is_review,
};
use fc_domain::model::{
    BranchHead, Check, Conclusion, LastRemoval, MergeState, Mergeable, PrState, QueueEntry,
};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::error::Error as _;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// The longest one call may take, and the longest its connect may take.
/// The effect runner makes one call at a time, so a call that never ends
/// would hold back every effect after it, a disarm included.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const FIRST_BACKOFF_S: i64 = 120;
const MAX_BACKOFF_S: i64 = 15 * 60;

/// The most entries GitHub gives in one page of a list.
const PAGE: usize = 100;
/// The most changed files GitHub lists of one PR.
const MAX_LISTED: usize = 3_000;
/// The most pages of statuses the reader takes of one commit. The effect
/// runner makes one call at a time, so a list without end would hold back
/// every effect after it, a disarm included.
const MAX_STATUS_PAGES: usize = 10;
/// The longest one poll reads lists of changed files. The rest of the poll
/// waits for them, and it may hold the push that a disarm answers.
const LISTS_TIMEOUT: Duration = Duration::from_secs(30);
/// A list that the reader asked for in vain is asked for by the next poll,
/// then by every second, fourth and so on, up to every 32nd.
const MAX_DOUBLINGS: u32 = 5;

/// The two hourly budgets the core's calls are paid from, by the name that
/// GitHub gives them in `x-ratelimit-resource`.
const REST: &str = "core";
const GRAPHQL: &str = "graphql";
const GRAPHQL_PATH: &str = "/graphql";

#[derive(Debug, Default)]
struct Budget {
    /// What is left of the GraphQL budget, which the polls are paid from.
    remaining: Option<u32>,
    /// No call goes out before this time.
    until: Option<Timestamp>,
    /// No call paid from the budget goes out before its time: it is used up.
    used_up: HashMap<&'static str, Timestamp>,
    /// Rate-limit answers in a row without a reset signal.
    backoffs: u32,
    /// URL to (`ETag`, body) of its last 200.
    etags: HashMap<String, (HeaderValue, Value)>,
}

/// What GitHub listed of one PR's changed files, and for which PR it was.
struct FileList {
    head_sha: String,
    base: String,
    count: u64,
    /// The last complete list of the paths, sorted.
    paths: Option<Vec<String>>,
    /// There is nothing to ask for: the list was read twice, the PR changes
    /// no file, or it changes more than GitHub lists.
    settled: bool,
    /// How often in a row the reader asked for the list in vain, and how
    /// many polls it now sits out.
    failures: u32,
    sits_out: u32,
    /// The read that is under way or due, unless `settled`.
    reading: Reading,
    /// When a poll last asked for a page of this PR, at any head.
    tried: Option<Instant>,
}

/// The entries of the pages read so far, in GitHub's order.
#[derive(Default)]
struct Reading {
    files: Vec<String>,
    /// The old paths of those that the PR renames.
    old_paths: Vec<String>,
    /// The last page was one of them.
    ended: bool,
}

pub struct HttpGitHub {
    client: reqwest::Client,
    api: String,
    credentials: Credentials,
    budget: Mutex<Budget>,
    /// What is known of each PR's changed files, kept from poll to poll.
    files: Mutex<HashMap<PrRef, FileList>>,
}

fn now() -> Timestamp {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Timestamp(ms)
}

fn header<T: std::str::FromStr>(headers: &HeaderMap, name: &str) -> Option<T> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

fn owner_name(repo: &RepoName) -> Result<(&str, &str)> {
    repo.0
        .split_once('/')
        .ok_or_else(|| GitHubError::Unsupported(format!("{repo} is not owner/repo")))
}

/// A URL path with its query, built from fixed text and escaped names only.
/// `call` takes no other path, so no name reaches a URL as it is.
struct Path(String);

impl Path {
    fn fixed(text: &'static str) -> Self {
        Self(text.to_owned())
    }

    /// `/repos/<owner>/<name>`.
    fn repo(repo: &RepoName) -> Result<Self> {
        let (owner, name) = owner_name(repo)?;
        Self::fixed("/repos/").name(owner)?.then("/").name(name)
    }

    fn then(mut self, text: &'static str) -> Self {
        self.0.push_str(text);
        self
    }

    /// Adds `name` as one path part or query value: every byte is escaped
    /// but the unreserved ones of RFC 3986, so a `/`, `#`, `?`, `%` or `+`
    /// stays in the name. Escaping cannot keep an empty, `.` or `..` name
    /// in its place, because a URL parser reads `%2E` as a dot: those are
    /// refused.
    fn name(mut self, name: &str) -> Result<Self> {
        if matches!(name, "" | "." | "..") {
            return Err(GitHubError::Unsupported(format!(
                "{name:?} cannot be a part of a URL path"
            )));
        }
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                self.0.push(char::from(byte));
            } else {
                // Writing to a String cannot fail.
                write!(self.0, "%{byte:02X}").ok();
            }
        }
        Ok(self)
    }

    /// Adds a full commit id, and refuses anything else.
    fn commit(self, sha: &str) -> Result<Self> {
        check_commit(sha)?;
        self.name(sha)
    }

    fn number(mut self, number: u64) -> Self {
        // Writing to a String cannot fail.
        write!(self.0, "{number}").ok();
        self
    }
}

/// The `type` of a GraphQL error that refuses the call for what it asks.
const REFUSALS: [&str; 4] = [
    "FORBIDDEN",
    "INSUFFICIENT_SCOPES",
    "NOT_FOUND",
    "UNPROCESSABLE",
];

fn graphql_failed(errors: &[Value]) -> GitHubError {
    let message = Value::from(errors).to_string();
    let refused = |error: &Value| str_at(error, "/type").is_some_and(|t| REFUSALS.contains(&t));
    if errors.iter().all(refused) {
        GitHubError::Refused(message)
    } else {
        GitHubError::Api {
            status: 200,
            message,
        }
    }
}

fn names_a_limit(text: &str) -> bool {
    text.to_ascii_lowercase().contains("rate limit")
}

/// Whether a GraphQL answer with a success status is a rate limit: GitHub
/// documents that form for a used-up budget and for a secondary limit. Only its
/// own words count, because the data holds names that people chose.
fn is_a_limit(answer: &str) -> bool {
    let answer: Value = serde_json::from_str(answer).unwrap_or_default();
    let errors = answer.get("errors").and_then(Value::as_array);
    let says_so = |said: &Value| {
        str_at(said, "/type") == Some("RATE_LIMITED")
            || str_at(said, "/message").is_some_and(names_a_limit)
    };
    says_so(&answer) || errors.is_some_and(|errors| errors.iter().any(says_so))
}

/// Whether GitHub failed at the query, and did not refuse or limit the caller.
/// It reports a query that takes too long with status 200 too, and that error
/// has no type and no path.
fn failed_the_query(error: &GitHubError) -> bool {
    matches!(error, GitHubError::Api { status, .. } if *status >= 500 || *status == 200)
}

/// The tracked PR a GraphQL error is about. GitHub names the failed field
/// in the entry's `path`: `["repository", "t7"]` for the alias of PR 7, or a
/// longer path for a field below it. An entry with no path, or with a path
/// elsewhere, is about the whole answer.
fn alias_of(error: &Value, tracked: &[u64]) -> Option<u64> {
    let number = str_at(error, "/path/1")?.strip_prefix('t')?.parse().ok()?;
    tracked.contains(&number).then_some(number)
}

fn missing(what: &str) -> GitHubError {
    GitHubError::Api {
        status: 200,
        message: format!("the answer has no {what}"),
    }
}

/// The array at `pointer`, or the answer itself for `""`. An answer of
/// another shape is an error. Read as an empty list it would be a fact that
/// GitHub never stated, such as "no check is required" or "no PR is open".
fn array_at<'v>(value: &'v Value, pointer: &str, what: &str) -> Result<&'v [Value]> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| missing(what))
}

/// An open PR as REST returns it.
fn handle(pr: &Value) -> Result<PrHandle> {
    Ok(PrHandle {
        number: pr
            .get("number")
            .and_then(Value::as_u64)
            .ok_or_else(|| missing("number"))?,
        head_sha: str_at(pr, "/head/sha")
            .ok_or_else(|| missing("head sha"))?
            .to_owned(),
    })
}

/// reqwest is built without a TLS provider, and tonic's TLS uses ring, so
/// the process installs ring as its one provider. Deprecated only for its
/// lack of post-quantum key exchange; a second install is a no-op.
#[expect(
    deprecated,
    reason = "ring is the one provider here; it is deprecated only for lacking post-quantum key exchange"
)]
pub fn install_crypto_provider() {
    // An error means a provider is installed already, which is the aim.
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();
}

/// The error with each of its causes: reqwest's own text is the same for a
/// timeout, a name that does not resolve and a certificate that does not hold.
/// Without a URL: the text goes to the event log, and a URL can hold a secret.
fn transport(error: reqwest::Error) -> GitHubError {
    let error = error.without_url();
    let mut text = error.to_string();
    for cause in std::iter::successors(error.source(), |&cause| cause.source()) {
        // Writing to a String cannot fail.
        write!(text, ": {cause}").ok();
    }
    GitHubError::Transport(without_urls(&text))
}

/// `text` with `[url]` in place of each word that holds a URL. `without_url`
/// takes the URL from the error itself and not from its causes.
fn without_urls(text: &str) -> String {
    let words: Vec<&str> = text
        .split(' ')
        .map(|word| if word.contains("://") { "[url]" } else { word })
        .collect();
    words.join(" ")
}

impl HttpGitHub {
    /// A client for `https://api.github.com`.
    pub fn new(credentials: Credentials) -> Result<Self> {
        Self::with_base(credentials, "https://api.github.com")
    }

    /// A client for another API root, such as a test server.
    pub fn with_base(credentials: Credentials, api: &str) -> Result<Self> {
        install_crypto_provider();
        let client = reqwest::Client::builder()
            .user_agent("factory-core")
            .timeout(CALL_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(transport)?;
        Ok(Self {
            client,
            api: api.trim_end_matches('/').to_owned(),
            credentials,
            budget: Mutex::new(Budget::default()),
            files: Mutex::new(HashMap::new()),
        })
    }

    fn bearer(&self) -> Result<&Secret> {
        match &self.credentials {
            Credentials::Dev { token } => Ok(token),
            Credentials::App { .. } => Err(GitHubError::Unsupported(
                "the GitHub App credential mode is not built yet; run with credentials mode dev"
                    .into(),
            )),
        }
    }

    fn budget(&self) -> std::sync::MutexGuard<'_, Budget> {
        self.budget
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Until when no call that `resource` pays for goes out, if one is held.
    fn held_until(&self, resource: &str) -> Option<Timestamp> {
        let budget = self.budget();
        budget
            .until
            .max(budget.used_up.get(resource).copied())
            .filter(|until| now() < *until)
    }

    /// One HTTP call with the budget rules. A GET is conditional when the
    /// URL was read before; a 304 returns the cached body.
    async fn call(&self, method: Method, path: &Path, body: Option<&Value>) -> Result<Value> {
        let token = self.bearer()?.expose().to_owned();
        let url = format!("{}{}", self.api, path.0);
        let resource = if path.0 == GRAPHQL_PATH {
            GRAPHQL
        } else {
            REST
        };
        if let Some(until) = self.held_until(resource) {
            return Err(GitHubError::RateLimited {
                status: 429,
                retry_after_s: None,
                until,
            });
        }
        let conditional = (method == Method::GET)
            .then(|| self.budget().etags.get(&url).map(|(etag, _)| etag.clone()))
            .flatten();
        let mut request = self
            .client
            .request(method.clone(), &url)
            .bearer_auth(token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(etag) = conditional {
            request = request.header("if-none-match", etag);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(transport)?;
        let status = response.status();
        let headers = response.headers().clone();
        if resource == GRAPHQL
            && let Some(remaining) = header(&headers, "x-ratelimit-remaining")
        {
            self.budget().remaining = Some(remaining);
        }
        if status == StatusCode::NOT_MODIFIED {
            return self
                .budget()
                .etags
                .get(&url)
                .map(|(_, body)| body.clone())
                .ok_or_else(|| missing("cached body for a 304"));
        }
        let text = response.text().await.map_err(transport)?;
        if let Some(limited) = self.rate_limited(resource, status, &headers, &text) {
            return Err(limited);
        }
        self.budget().backoffs = 0;
        if !status.is_success() {
            return Err(GitHubError::Api {
                status: status.as_u16(),
                message: text,
            });
        }
        let value: Value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).map_err(|e| GitHubError::Transport(e.to_string()))?
        };
        if method == Method::GET
            && let Some(etag) = headers.get("etag")
        {
            self.budget()
                .etags
                .insert(url, (etag.clone(), value.clone()));
        }
        Ok(value)
    }

    /// Flow 6 §6: a 429, or a 403 or a GraphQL answer that says it is a rate
    /// limit, starts a backoff. `Retry-After` wins, then the reset header, then 120 s
    /// doubling to 15 min. It holds back every call, unless the answer says
    /// that `resource`, the budget that paid for this one, is used up.
    fn rate_limited(
        &self,
        resource: &'static str,
        status: StatusCode,
        headers: &HeaderMap,
        body: &str,
    ) -> Option<GitHubError> {
        let retry_after_s: Option<u32> = header(headers, "retry-after");
        let exhausted = header::<u32>(headers, "x-ratelimit-remaining") == Some(0);
        let limited = match status {
            StatusCode::TOO_MANY_REQUESTS => true,
            StatusCode::FORBIDDEN => exhausted || retry_after_s.is_some() || names_a_limit(body),
            _ => resource == GRAPHQL && status.is_success() && is_a_limit(body),
        };
        if !limited {
            return None;
        }
        let at = now();
        let reset: Option<i64> = header(headers, "x-ratelimit-reset");
        let mut budget = self.budget();
        let until = match (retry_after_s, reset.filter(|_| exhausted)) {
            (Some(secs), _) => at + Span::secs(i64::from(secs)),
            (None, Some(reset_s)) => Timestamp(reset_s * 1_000).max(at + Span::secs(1)),
            (None, None) => {
                let secs = (FIRST_BACKOFF_S << budget.backoffs.min(8)).min(MAX_BACKOFF_S);
                budget.backoffs += 1;
                at + Span::secs(secs)
            }
        };
        let used_up = exhausted
            && retry_after_s.is_none()
            && header::<String>(headers, "x-ratelimit-resource").as_deref() == Some(resource)
            && !body.to_ascii_lowercase().contains("secondary rate limit");
        if used_up {
            budget.used_up.insert(resource, until);
        } else {
            budget.until = Some(until);
        }
        Some(GitHubError::RateLimited {
            status: status.as_u16(),
            retry_after_s,
            until,
        })
    }

    /// One GraphQL call that fails on any entry in the answer's `errors`.
    async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let (data, errors) = self.graphql_parts(query, variables).await?;
        if !errors.is_empty() {
            return Err(graphql_failed(&errors));
        }
        data.ok_or_else(|| missing("data"))
    }

    /// One GraphQL call: the answer's `data` and the entries of its
    /// `errors`. GitHub sends both when only some fields failed.
    async fn graphql_parts(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<(Option<Value>, Vec<Value>)> {
        let body = json!({"query": query, "variables": variables});
        let graphql = Path::fixed(GRAPHQL_PATH);
        let answer = self.call(Method::POST, &graphql, Some(&body)).await?;
        let errors = match answer.get("errors") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(errors)) => errors.clone(),
            // Errors of a shape the core cannot read are errors all the same.
            Some(other) => {
                return Err(GitHubError::Api {
                    status: 200,
                    message: other.to_string(),
                });
            }
        };
        // A null `data` is no data: GitHub sends it when the whole call failed.
        let data = answer.get("data").filter(|data| !data.is_null()).cloned();
        Ok((data, errors))
    }

    /// One mutation. Its answer must hold the payload of `field`, the
    /// mutation's own: an answer without it does not say the write happened.
    async fn mutate(&self, field: &str, query: &str, variables: Value) -> Result<()> {
        let data = self.graphql(query, variables).await?;
        if data.get(field).is_some_and(Value::is_object) {
            Ok(())
        } else {
            Err(missing(field))
        }
    }

    /// One query of a repo's PRs: the answer's `repository`, and the reason for
    /// each PR of `tracked` that GitHub could not resolve. GitHub answers such
    /// a PR with the data of the others and an error for its alias: one such
    /// PR is not the repo's failure. A merge state or a last removal that failed
    /// is left out: the answer then does not say it.
    async fn query_prs(
        &self,
        query: &str,
        variables: Value,
        tracked: &[u64],
    ) -> Result<(Value, BTreeMap<u64, String>)> {
        let (data, errors) = self.graphql_parts(query, variables).await?;
        let mut failed: BTreeMap<u64, String> = BTreeMap::new();
        let of_an_extra = |error: &&Value| {
            str_at(error, "/path/1").is_some_and(|alias| alias.starts_with(['m', 'q']))
        };
        for error in errors.iter().filter(|error| !of_an_extra(error)) {
            let Some(number) = alias_of(error, tracked) else {
                return Err(graphql_failed(&errors));
            };
            let reason = str_at(error, "/message").map_or_else(|| error.to_string(), str::to_owned);
            failed.entry(number).or_insert(reason);
        }
        let repository = data
            .ok_or_else(|| missing("data"))?
            .get("repository")
            .filter(|repository| repository.is_object())
            .cloned()
            .ok_or_else(|| missing("repository"))?;
        Ok((repository, failed))
    }

    /// The query of one poll, as `query_prs` returns it.
    async fn read_repo(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> Result<(Value, BTreeMap<u64, String>)> {
        let (owner, name) = owner_name(repo)?;
        // Writing to a String cannot fail.
        let (mut aliases, mut extras) = (String::new(), String::new());
        for n in tracked {
            write!(aliases, "t{n}: pullRequest(number: {n}) {{ {PR_FIELDS} }} ").ok();
            write!(
                extras,
                "m{n}: pullRequest(number: {n}) {{ mergeStateStatus }} \
                 q{n}: pullRequest(number: {n}) {{ {LAST_REMOVAL} }} "
            )
            .ok();
        }
        let query = |extras: &str| {
            format!(
                "query($owner:String!,$name:String!,$branch:String!){{repository(owner:$owner,name:$name){{ \
                   open: pullRequests(states: OPEN, first: 100) {{ nodes {{ {PR_FIELDS} }} }} \
                   {aliases} {extras} \
                   ref(qualifiedName: $branch) {{ target {{ ... on Commit {{ oid \
                     checkSuites(first: 50) {{ nodes {{ status conclusion \
                       workflowRun {{ databaseId workflow {{ name }} }} }} }} }} }} }} }} }}"
            )
        };
        let variables = json!({"owner": owner, "name": name, "branch": format!("refs/heads/{integration_branch}")});
        let mut answer = self
            .query_prs(&query(&extras), variables.clone(), tracked)
            .await;
        // The merge states take GitHub long, and can fail the whole query. The
        // poll is worth more than either of the extras, so both stay out.
        if !tracked.is_empty() && answer.as_ref().is_err_and(failed_the_query) {
            answer = self.query_prs(&query(""), variables, tracked).await;
        }
        answer
    }

    /// Takes what is known of the files that `seen` changes. Another head,
    /// base or `count` than last time starts from nothing.
    fn file_list(&self, seen: &PrObserved, count: u64) -> FileList {
        let last = self.files().remove(&seen.pr_ref());
        let tried = last.as_ref().and_then(|list| list.tried);
        last.filter(|list| {
            list.head_sha == seen.head_sha && list.base == seen.base && list.count == count
        })
        .unwrap_or_else(|| FileList {
            head_sha: seen.head_sha.clone(),
            base: seen.base.clone(),
            count,
            paths: (count == 0).then(Vec::new),
            settled: count == 0,
            failures: 0,
            sits_out: 0,
            reading: Reading::default(),
            tried,
        })
    }

    /// Completes each PR of `read` with its changed files. Returns the PRs,
    /// and those whose files were asked for in vain with the reason.
    async fn with_changed_files(
        &self,
        read: Vec<(PrObserved, u64)>,
    ) -> (Vec<PrObserved>, Vec<(u64, String)>) {
        let mut listed: Vec<(PrObserved, FileList)> = read
            .into_iter()
            .map(|(seen, count)| {
                let list = self.file_list(&seen, count);
                (seen, list)
            })
            .collect();
        let mut due = Vec::new();
        for (seen, list) in &mut listed {
            if list.sits_out > 0 {
                list.sits_out -= 1;
            } else if !list.settled {
                due.push((seen, list));
            }
        }
        // The PR that waited longest goes first, so that a list that never
        // comes takes the time of the others only once.
        due.sort_by_key(|(_, list)| list.tried);
        let mut unlisted = Vec::new();
        let end = Instant::now() + LISTS_TIMEOUT;
        for (place, (seen, list)) in due.into_iter().enumerate() {
            let no_time = "the poll had no more time for them";
            let now = Instant::now();
            let left = end.saturating_duration_since(now);
            // A PR the poll does not come to keeps its place in the order.
            if left.is_zero() {
                unlisted.push((seen.pr, no_time.into()));
                continue;
            }
            let pr = seen.pr_ref();
            let read = self.read_files(&pr, list);
            let reason = match tokio::time::timeout(left, read).await {
                Ok(Ok(())) => {
                    list.tried = Some(now);
                    list.failures = 0;
                    continue;
                }
                Ok(Err(reason)) => reason,
                // So does one that the end of the poll cuts off, unless it
                // had all of the poll: what was left could be too short for
                // any list.
                Err(_) if place > 0 => {
                    unlisted.push((seen.pr, no_time.into()));
                    continue;
                }
                Err(_) => no_time.into(),
            };
            unlisted.push((seen.pr, reason));
            list.tried = Some(now);
            // A refused call asked GitHub for nothing.
            if self.held_until(REST).is_none() {
                list.sits_out = (1 << list.failures.min(MAX_DOUBLINGS)) - 1;
                list.failures += 1;
            }
        }
        let prs = listed
            .into_iter()
            .map(|(mut seen, list)| {
                seen.changed_files.clone_from(&list.paths);
                if seen.state == PrState::Open {
                    self.files().insert(seen.pr_ref(), list);
                }
                seen
            })
            .collect();
        (prs, unlisted)
    }

    /// Reads on in `list` until it is complete, or says why it is not. Each
    /// page is kept in `list` as it comes, so a read that ends early goes on
    /// from there in the next poll. A list is complete only with as many
    /// files as GitHub says the PR changes, and with the old path of each
    /// renamed one: without them an overlapping row could launch (F6-J22).
    async fn read_files(&self, pr: &PrRef, list: &mut FileList) -> std::result::Result<(), String> {
        let count = list.count;
        if count > MAX_LISTED as u64 {
            list.settled = true;
            return Err(format!(
                "GitHub lists {MAX_LISTED} files at most, and the PR changes {count}"
            ));
        }
        let reading = &mut list.reading;
        while !reading.ended {
            let page = self
                .file_page(pr, reading.files.len() / PAGE + 1)
                .await
                .map_err(|error| error.to_string())?;
            // The number of files does not say which page is the last one: a
            // file whose type changed is two entries, and counts once.
            reading.ended = page.len() < PAGE;
            for (path, old_path) in page {
                reading.files.push(path);
                reading.old_paths.extend(old_path);
            }
            reading.ended |= reading.files.len() >= MAX_LISTED;
        }
        // The pages do not say which head they are of.
        let head_sha = self
            .arm_state(pr)
            .await
            .map_err(|error| error.to_string())?
            .head_sha;
        let Reading {
            files: mut paths,
            old_paths,
            ..
        } = std::mem::take(reading);
        if head_sha != list.head_sha {
            return Err("the head moved while they were read".into());
        }
        paths.sort();
        paths.dedup();
        if paths.len() as u64 != count {
            return Err(format!("GitHub lists {} of {count}", paths.len()));
        }
        paths.extend(old_paths);
        paths.sort();
        paths.dedup();
        // The first list at a head is read once more by the next poll, in
        // case GitHub moved the head before the list.
        list.settled = list.paths.replace(paths).is_some();
        Ok(())
    }

    /// One GET whose answer is not worth its place in the cache.
    async fn get_uncached(&self, path: &Path) -> Result<Value> {
        let answer = self.call(Method::GET, path, None).await?;
        self.budget()
            .etags
            .remove(&format!("{}{}", self.api, path.0));
        Ok(answer)
    }

    fn files(&self) -> std::sync::MutexGuard<'_, HashMap<PrRef, FileList>> {
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Page `page` of the files that `pr` changes, each with its old path if
    /// the PR renames it. Over REST, because GraphQL gives no old path.
    async fn file_page(&self, pr: &PrRef, page: usize) -> Result<Vec<(String, Option<String>)>> {
        let path = Path::repo(&pr.repo)?
            .then("/pulls/")
            .number(pr.number)
            .then("/files?per_page=100&page=")
            .number(page as u64);
        // A page holds the text of the diff, up to megabytes, and no poll
        // reads a settled list again.
        let files = self.get_uncached(&path).await?;
        array_at(&files, "", "list of changed files")?
            .iter()
            .map(|file| {
                let path =
                    str_at(file, "/filename").ok_or_else(|| missing("path of a changed file"))?;
                let old_path = str_at(file, "/previous_filename");
                if old_path.is_none() && str_at(file, "/status") == Some("renamed") {
                    return Err(missing("old path of a renamed file"));
                }
                Ok((path.to_owned(), old_path.map(str::to_owned)))
            })
            .collect()
    }

    async fn pr_node_id(&self, pr: &PrRef) -> Result<String> {
        let (owner, name) = owner_name(&pr.repo)?;
        let data = self
            .graphql(
                "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){id}}}",
                json!({"owner": owner, "name": name, "number": pr.number}),
            )
            .await?;
        data.pointer("/repository/pullRequest/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| missing("pull request id"))
    }

    /// The checks the rules in force on `branch` require, and whether one of
    /// them is the merge queue. Conditional, so an unchanged answer is free.
    async fn branch_rules(&self, repo: &RepoName, branch: &str) -> Result<(Vec<String>, bool)> {
        read_rules(&self.rules_in_force(repo, branch, false).await?)
    }

    /// The checks a poll holds for required. The rules are a REST read, and
    /// the rest of the poll is GraphQL. So while the REST budget is used up
    /// the last rules read stand: a poll that failed here would see no push.
    async fn required_checks(&self, repo: &RepoName, branch: &str) -> Result<Vec<String>> {
        Ok(read_rules(&self.rules_in_force(repo, branch, true).await?)?.0)
    }

    /// Every rule in force on `branch`. GitHub answers in pages, and a rule
    /// on a page that nobody read would be a check that is not required
    /// (F6-J66). So a full page is followed by the next one. With `or_last`
    /// a page that the rate limit refuses is the last read of it.
    async fn rules_in_force(
        &self,
        repo: &RepoName,
        branch: &str,
        or_last: bool,
    ) -> Result<Vec<Value>> {
        let mut rules = Vec::new();
        for page in 1.. {
            let path = Path::repo(repo)?
                .then("/rules/branches/")
                .name(branch)?
                .then("?per_page=")
                .number(RULES_PAGE as u64)
                .then("&page=")
                .number(page);
            let answer = match self.call(Method::GET, &path, None).await {
                Err(limited @ GitHubError::RateLimited { .. }) if or_last => {
                    let url = format!("{}{}", self.api, path.0);
                    let budget = self.budget();
                    let (_, last) = budget.etags.get(&url).ok_or(limited)?;
                    last.clone()
                }
                answer => answer?,
            };
            let listed = array_at(&answer, "", "list of branch rules")?;
            rules.extend(listed.iter().cloned());
            if listed.len() < RULES_PAGE {
                break;
            }
        }
        Ok(rules)
    }
}

/// How many rules the reader asks for in one answer, GitHub's most.
const RULES_PAGE: usize = 100;

/// The required checks that `rules` hold, and whether they hold the merge
/// queue.
fn read_rules(rules: &[Value]) -> Result<(Vec<String>, bool)> {
    let mut required = Vec::new();
    let mut merge_queue = false;
    for rule in rules {
        match str_at(rule, "/type").ok_or_else(|| missing("rule type"))? {
            "merge_queue" => merge_queue = true,
            "required_status_checks" => {
                let checks = array_at(
                    rule,
                    "/parameters/required_status_checks",
                    "list of required status checks",
                )?;
                for check in checks {
                    let context =
                        str_at(check, "/context").ok_or_else(|| missing("status check context"))?;
                    if !required.iter().any(|r| r == context) {
                        required.push(context.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    Ok((required, merge_queue))
}

/// The ruleset rules the factory requires on an integration branch, merged
/// into `current`: no deletion, no force push, a pull request with no
/// required approval, the merge queue, the required status checks (the
/// current ones and `required`), and CodeQL alerts of high severity or above
/// blocking the merge. A rule the factory does not own is
/// kept as it is, so a second call returns its input unchanged.
fn converge_rules(current: &[Value], required: &[String]) -> Vec<Value> {
    let mut rules = current.to_vec();
    let has = |rules: &[Value], kind: &str| rules.iter().any(|r| str_at(r, "/type") == Some(kind));
    for (kind, rule) in [
        ("deletion", json!({"type": "deletion"})),
        ("non_fast_forward", json!({"type": "non_fast_forward"})),
        (
            "pull_request",
            json!({"type": "pull_request", "parameters": {
            "required_approving_review_count": 0, "dismiss_stale_reviews_on_push": false,
            "require_code_owner_review": false, "require_last_push_approval": false,
            "required_review_thread_resolution": false}}),
        ),
        (
            "merge_queue",
            json!({"type": "merge_queue", "parameters": {
            "check_response_timeout_minutes": 60, "grouping_strategy": "ALLGREEN",
            "max_entries_to_build": 5, "max_entries_to_merge": 5, "merge_method": "SQUASH",
            "min_entries_to_merge": 1, "min_entries_to_merge_wait_minutes": 0}}),
        ),
        (
            "required_status_checks",
            json!({"type": "required_status_checks", "parameters": {
            "strict_required_status_checks_policy": false, "required_status_checks": []}}),
        ),
        (
            "code_scanning",
            json!({"type": "code_scanning", "parameters": {"code_scanning_tools": []}}),
        ),
    ] {
        if !has(&rules, kind) {
            rules.push(rule);
        }
    }
    for rule in &mut rules {
        match str_at(rule, "/type") {
            Some("required_status_checks") => {
                if let Some(checks) = rule
                    .pointer_mut("/parameters/required_status_checks")
                    .and_then(Value::as_array_mut)
                {
                    for context in required {
                        if !checks
                            .iter()
                            .any(|c| str_at(c, "/context") == Some(context.as_str()))
                        {
                            checks.push(json!({"context": context}));
                        }
                    }
                }
            }
            Some("code_scanning") => {
                if let Some(tools) = rule
                    .pointer_mut("/parameters/code_scanning_tools")
                    .and_then(Value::as_array_mut)
                    && !tools.iter().any(|t| str_at(t, "/tool") == Some("CodeQL"))
                {
                    tools.push(json!({"tool": "CodeQL",
                        "security_alerts_threshold": "high_or_higher", "alerts_threshold": "errors"}));
                }
            }
            _ => {}
        }
    }
    rules
}

/// GitHub answers a branch that is not there with a null `ref` and no error,
/// and a repo or a base that it cannot read with an error (seen 2026-12-24).
/// The pull requests of a branch are also those into a fork, which anybody
/// can merge, so each one says which repository it is in.
const BRANCH_HEAD: &str = "query($owner:String!,$name:String!,$branch:String!,$base:String!){ \
    repository(owner:$owner,name:$name){ id ref(qualifiedName:$branch){ target{oid} \
    compare(headRef:$base){behindBy} \
    associatedPullRequests(last:20,states:[MERGED]){nodes{ \
      headRefOid baseRefName repository{id}}} } } }";

/// The fields of [`ArmState`].
const ARM_FIELDS: &str = "headRefOid state autoMergeRequest { enabledAt } \
    mergeQueueEntry { state } mergeCommit { oid } \
    timelineItems(last: 1, itemTypes: [REOPENED_EVENT]) { \
      nodes { ... on ReopenedEvent { createdAt } } }";

/// The fields a poll reads. The list of changed files is not one of them, only
/// its length: an error below the list of open PRs would fail the whole poll,
/// and so would a list that takes GitHub too long.
///
/// `mergeStateStatus` is asked of the tracked PRs only: for a list of 100 open
/// PRs it takes GitHub too long (F6-J90). So is [`LAST_REMOVAL`].
const PR_FIELDS: &str = "number headRefName isCrossRepository headRefOid baseRefName state isDraft mergeable changedFiles \
    autoMergeRequest { enabledAt } mergeQueueEntry { state enqueuedAt headCommit { oid } } mergeCommit { oid } \
    commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 100) { nodes { \
      __typename \
      ... on CheckRun { name status conclusion databaseId } \
      ... on StatusContext { context state } } } } } } }";

pub(crate) fn conclusion(name: &str) -> Option<Conclusion> {
    Some(match name {
        "SUCCESS" => Conclusion::Success,
        "SKIPPED" => Conclusion::Skipped,
        "NEUTRAL" => Conclusion::Neutral,
        "FAILURE" | "ERROR" => Conclusion::Failure,
        "CANCELLED" => Conclusion::Cancelled,
        "TIMED_OUT" => Conclusion::TimedOut,
        "ACTION_REQUIRED" => Conclusion::ActionRequired,
        "STALE" => Conclusion::Stale,
        "STARTUP_FAILURE" => Conclusion::StartupFailure,
        _ => return None,
    })
}

/// The last time the merge queue let go of a PR, as [`last_removal`] reads it.
/// `beforeCommit` is the commit that the queue built for the head, and null when it
/// built none (F6-J183).
const LAST_REMOVAL: &str = "timelineItems(last: 1, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { \
    nodes { ... on RemovedFromMergeQueueEvent { createdAt reason \
      beforeCommit { statusCheckRollup { contexts(first: 100) { nodes { \
        __typename \
        ... on CheckRun { name status conclusion databaseId } \
        ... on StatusContext { context state } } } } } } } }";

/// The last removal that the PR `node` shows. A node without the list, or with
/// an event that has no time, says nothing, and the PR stays readable. Checks that
/// cannot be read are left out.
fn last_removal(node: &Value, required: &[String]) -> LastRemoval {
    let events = node
        .pointer("/timelineItems/nodes")
        .and_then(Value::as_array);
    match events.map(|events| events.last()) {
        None => LastRemoval::Unknown,
        Some(None) => LastRemoval::Never,
        Some(Some(event)) => {
            str_at(event, "/createdAt").map_or(LastRemoval::Unknown, |at| LastRemoval::Removed {
                at: at.to_owned(),
                reason: str_at(event, "/reason").unwrap_or_default().to_owned(),
                failed: event
                    .pointer("/beforeCommit/statusCheckRollup/contexts/nodes")
                    .and_then(Value::as_array)
                    .and_then(|contexts| checks_of(contexts, required))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|check| check.conclusion.is_some_and(|done| !done.passes()))
                    .collect(),
            })
        }
    }
}

/// What GitHub says of a merge of the PR `node`. No word, or one that the core
/// does not know, says nothing, and the PR stays readable.
fn merge_state(node: &Value) -> MergeState {
    match str_at(node, "/mergeStateStatus") {
        Some("CLEAN") => MergeState::Clean,
        Some("UNSTABLE") => MergeState::Unstable,
        Some("HAS_HOOKS") => MergeState::HasHooks,
        Some("BLOCKED") => MergeState::Blocked,
        Some("BEHIND") => MergeState::Behind,
        Some("DIRTY") => MergeState::Dirty,
        Some("DRAFT") => MergeState::Draft,
        _ => MergeState::Unknown,
    }
}

fn str_at<'v>(value: &'v Value, pointer: &str) -> Option<&'v str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn pr_state(node: &Value) -> Option<PrState> {
    match str_at(node, "/state")? {
        "OPEN" => Some(PrState::Open),
        "MERGED" => Some(PrState::Merged),
        "CLOSED" => Some(PrState::Closed),
        _ => None,
    }
}

/// `None` for a node that lacks one of [`ARM_FIELDS`] (F6-J19).
fn parse_arm_state(node: &Value) -> Option<ArmState> {
    // As in `parse_pr`, a field that is not there is not read as null.
    let set = |field: &str| node.get(field).map(|value| !value.is_null());
    Some(ArmState {
        head_sha: str_at(node, "/headRefOid")?.to_owned(),
        auto_merge: set("autoMergeRequest")?,
        queued: set("mergeQueueEntry")?,
        merge_commit: if set("mergeCommit")? {
            Some(str_at(node, "/mergeCommit/oid")?.to_owned())
        } else {
            None
        },
        closed: pr_state(node)? == PrState::Closed,
        // Only a close needs it, so an answer without it still ends a disarm.
        reopened_at: str_at(node, "/timelineItems/nodes/0/createdAt").map(str::to_owned),
    })
}

/// The alias of PR `number` in an answer, read by `parse`, or why the PR was
/// not read. `failed` holds the reasons that GitHub gave.
fn read_alias<T>(
    repository: &Value,
    failed: &BTreeMap<u64, String>,
    number: u64,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> std::result::Result<T, String> {
    if let Some(reason) = failed.get(&number) {
        return Err(reason.clone());
    }
    let node = repository
        .get(format!("t{number}"))
        .filter(|node| !node.is_null())
        .ok_or(NOT_IN_ANSWER)?;
    Ok(parse(node).ok_or(WRONG_SHAPE)?)
}

/// The contexts of the status rollup of a PR's head commit. GitHub answers
/// a null rollup for a commit that no check reported on, and no commit for
/// a PR whose branch was reset to its base: neither has a check. `None` for
/// any other shape, which says nothing of the checks.
fn rollup_contexts(node: &Value) -> Option<&[Value]> {
    let Some(head) = node.pointer("/commits/nodes")?.as_array()?.first() else {
        return Some(&[]);
    };
    let rollup = head.pointer("/commit/statusCheckRollup")?;
    if rollup.is_null() {
        return Some(&[]);
    }
    rollup
        .pointer("/contexts/nodes")?
        .as_array()
        .map(Vec::as_slice)
}

/// The checks of a commit from the `contexts` of its status rollup. `None` when one
/// has no kind, or is of a known kind and has no name.
fn checks_of(contexts: &[Value], required: &[String]) -> Option<Vec<Check>> {
    let mut checks = Vec::new();
    for c in contexts {
        // GitHub's schema allows a null in this list.
        if c.is_null() {
            continue;
        }
        let (name, done, run_id) = match str_at(c, "/__typename")? {
            "CheckRun" => {
                let completed = str_at(c, "/status") == Some("COMPLETED");
                let done = str_at(c, "/conclusion")
                    .filter(|_| completed)
                    .and_then(conclusion);
                (
                    str_at(c, "/name")?,
                    done,
                    c.get("databaseId").and_then(Value::as_u64),
                )
            }
            "StatusContext" => (
                str_at(c, "/context")?,
                str_at(c, "/state").and_then(conclusion),
                None,
            ),
            // A kind of check the core does not know. It is left out, and so
            // passes nothing: a required check passes only by its own name.
            // As a wrong shape it made the PR unreadable for as long as the
            // check was there, and a push to the PR was not seen.
            _ => continue,
        };
        checks.push(Check {
            name: name.to_owned(),
            required: required.iter().any(|r| r == name),
            conclusion: done,
            run_id,
        });
    }
    Some(checks)
}

/// A GraphQL pull request node as the domain's observation, with its changed
/// files still unknown, and the number of files the PR changes. `required`
/// comes from the branch rules: `isRequired` needs the PR number as an
/// argument, which one query over every open PR cannot give it.
///
/// `None` for a node that lacks a field the core acts on, or holds a state
/// it does not know, or a check with no kind or of a known kind with no
/// name: that PR was not read. A default in its place would be
/// a fact GitHub never stated, such as "auto-merge is off" (F6-J19).
fn parse_pr(repo: &RepoName, node: &Value, required: &[String]) -> Option<(PrObserved, u64)> {
    let head_sha = str_at(node, "/headRefOid")?.to_owned();
    let changed_files = node.get("changedFiles")?.as_u64()?;
    // GitHub answers each of these with an object or with null. A node that
    // does not hold the field says nothing of it, so it is not read as null.
    let auto_merge = node.get("autoMergeRequest")?;
    let queue_entry = node.get("mergeQueueEntry")?;
    let merge_commit = node.get("mergeCommit")?;
    let checks = checks_of(rollup_contexts(node)?, required)?;
    let seen = PrObserved {
        repo: repo.clone(),
        pr: node.get("number")?.as_u64()?,
        base: str_at(node, "/baseRefName")?.to_owned(),
        state: pr_state(node)?,
        draft: node.get("isDraft")?.as_bool()?,
        mergeable: match str_at(node, "/mergeable") {
            Some("MERGEABLE") => Mergeable::Mergeable,
            Some("CONFLICTING") => Mergeable::Conflicting,
            _ => Mergeable::Unknown,
        },
        // `observe` reads this and the last removal under aliases of their own.
        merge_state: MergeState::Unknown,
        checks,
        // An enabled request names no head: GitHub keeps it when someone
        // with write access pushes, and merges the head that turns green.
        auto_merge: !auto_merge.is_null(),
        queue_entry: if queue_entry.is_null() {
            None
        } else {
            let commit = queue_entry.get("headCommit")?;
            Some(QueueEntry {
                state: str_at(queue_entry, "/state")?.to_owned(),
                enqueued_at: Some(str_at(queue_entry, "/enqueuedAt")?.to_owned()),
                commit_sha: if commit.is_null() {
                    None
                } else {
                    Some(str_at(commit, "/oid")?.to_owned())
                },
            })
        },
        last_removal: LastRemoval::Unknown,
        merge_commit_sha: if merge_commit.is_null() {
            None
        } else {
            Some(str_at(merge_commit, "/oid")?.to_owned())
        },
        head_sha,
        changed_files: None,
        observed_at: Timestamp(0),
    };
    Some((seen, changed_files))
}

impl GitHub for HttpGitHub {
    async fn find_open_pr(
        &self,
        repo: &RepoName,
        head: &str,
        base: &str,
        linked: &[u64],
    ) -> Result<Option<PrHandle>> {
        let (owner, _) = owner_name(repo)?;
        let path = Path::repo(repo)?
            .then("/pulls?state=open&head=")
            .name(owner)?
            .then(":")
            .name(head)?;
        let prs = self.call(Method::GET, &path, None).await?;
        for pr in array_at(&prs, "", "list of pull requests")? {
            // GitHub matches the owner and the branch, so a fork of the same
            // owner is in the list too.
            let id = pr.pointer("/base/repo/id");
            let id = id.ok_or_else(|| missing("repository id"))?;
            if pr.pointer("/head/repo/id") != Some(id) {
                continue;
            }
            let found = handle(pr)?;
            if str_at(pr, "/base/ref") == Some(base) || linked.contains(&found.number) {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    async fn branch_head(
        &self,
        repo: &RepoName,
        branch: &str,
        base: &str,
    ) -> Result<Option<BranchHead>> {
        let (owner, name) = owner_name(repo)?;
        let variables = json!({"owner": owner, "name": name,
            "branch": format!("refs/heads/{branch}"), "base": format!("refs/heads/{base}")});
        let data = self.graphql(BRANCH_HEAD, variables).await?;
        let found = data
            .pointer("/repository/ref")
            .ok_or_else(|| missing("ref"))?;
        if found.is_null() {
            return Ok(None);
        }
        let own = str_at(&data, "/repository/id").ok_or_else(|| missing("id of the repo"))?;
        let sha = str_at(found, "/target/oid").ok_or_else(|| missing("head of the branch"))?;
        // How far `base` is behind the branch: the commits that it lacks.
        let lacks = found
            .pointer("/compare/behindBy")
            .and_then(Value::as_u64)
            .ok_or_else(|| missing("comparison"))?;
        // A squash leaves the commits of the branch off `base` for good.
        let pull_requests = array_at(
            found,
            "/associatedPullRequests/nodes",
            "list of merged pull requests",
        )?;
        let merged = pull_requests.iter().any(|pr| {
            str_at(pr, "/headRefOid") == Some(sha)
                && str_at(pr, "/baseRefName") == Some(base)
                && str_at(pr, "/repository/id") == Some(own)
        });
        Ok(Some(BranchHead {
            sha: sha.to_owned(),
            unmerged: lacks > 0 && !merged,
        }))
    }

    /// The commits and the files of the comparison are not needed. The second
    /// page has no files, and `ahead_by` is on each page (seen 2026-12-25).
    async fn has_commit(&self, repo: &RepoName, base: &str, sha: &str) -> Result<bool> {
        let path = Path::repo(repo)?
            .then("/compare/")
            .name(base)?
            .then("...")
            .commit(sha)?
            .then("?per_page=1&page=2");
        let compared = self.call(Method::GET, &path, None).await?;
        let lacks = compared.get("ahead_by").and_then(Value::as_u64);
        Ok(lacks.ok_or_else(|| missing("comparison"))? == 0)
    }

    async fn create_pr(&self, pr: &NewPr) -> Result<PrHandle> {
        let body = json!({"title": pr.title, "head": pr.head, "base": pr.base, "body": pr.body});
        let path = Path::repo(&pr.repo)?.then("/pulls");
        let created = self.call(Method::POST, &path, Some(&body)).await?;
        handle(&created)
    }

    async fn update_pr(
        &self,
        repo: &RepoName,
        number: u64,
        title: &str,
        body: &str,
    ) -> Result<PrHandle> {
        let patch = json!({"title": title, "body": body});
        let pull = Path::repo(repo)?.then("/pulls/").number(number);
        let updated = self.call(Method::PATCH, &pull, Some(&patch)).await?;
        Ok(PrHandle {
            number,
            head_sha: str_at(&updated, "/head/sha")
                .ok_or_else(|| missing("head sha"))?
                .to_owned(),
        })
    }

    async fn observe(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        tracked: &[u64],
    ) -> Result<RepoSnapshot> {
        let required = self.required_checks(repo, integration_branch).await?;
        let (repository, failed) = self.read_repo(repo, integration_branch, tracked).await?;
        let mut read: Vec<(PrObserved, u64)> =
            array_at(&repository, "/open/nodes", "list of open PRs")?
                .iter()
                .filter(|node| str_at(node, "/headRefName").is_some_and(is_factory_branch))
                .filter(|node| node.get("isCrossRepository") != Some(&Value::Bool(true)))
                .filter_map(|node| parse_pr(repo, node, &required))
                .collect();
        let mut unreadable = Vec::new();
        for n in tracked {
            if read.iter().any(|(seen, _)| seen.pr == *n) {
                continue;
            }
            match read_alias(&repository, &failed, *n, |node| {
                parse_pr(repo, node, &required)
            }) {
                Ok(pr) => read.push(pr),
                Err(reason) => unreadable.push(PrUnreadable {
                    repo: repo.clone(),
                    pr: *n,
                    reason,
                }),
            }
        }
        for (seen, _) in &mut read {
            let extra = |alias: &str| repository.get(format!("{alias}{}", seen.pr));
            seen.merge_state = extra("m").map_or(MergeState::Unknown, merge_state);
            seen.last_removal =
                extra("q").map_or(LastRemoval::Unknown, |node| last_removal(node, &required));
        }
        let (prs, unlisted) = self.with_changed_files(read).await;
        let head = str_at(&repository, "/ref/target/oid").map(str::to_owned);
        // A head the merge queue merged has two runs of each workflow, the
        // queue's and the push's: the newest per workflow is the one.
        let mut newest: BTreeMap<String, BranchRunObserved> = BTreeMap::new();
        let completed = repository
            .pointer("/ref/target/checkSuites/nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|suite| str_at(suite, "/status") == Some("COMPLETED"))
            .filter_map(|suite| {
                Some(BranchRunObserved {
                    repo: repo.clone(),
                    branch: integration_branch.to_owned(),
                    head_sha: head.clone()?,
                    workflow: str_at(suite, "/workflowRun/workflow/name")?.to_owned(),
                    conclusion: str_at(suite, "/conclusion").and_then(conclusion)?,
                    run_id: suite.pointer("/workflowRun/databaseId")?.as_u64()?,
                })
            });
        for run in completed {
            match newest.get(&run.workflow) {
                Some(seen) if seen.run_id >= run.run_id => {}
                _ => {
                    newest.insert(run.workflow.clone(), run);
                }
            }
        }
        let branch_runs = newest.into_values().collect();
        Ok(RepoSnapshot {
            prs,
            unreadable,
            unlisted,
            branch_runs,
            required_checks: required,
            rate_remaining: self.budget().remaining.unwrap_or(u32::MAX),
        })
    }

    async fn arm_state(&self, pr: &PrRef) -> Result<ArmState> {
        let (owner, name) = owner_name(&pr.repo)?;
        let number = pr.number;
        let query = format!(
            "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{ \
               t{number}: pullRequest(number: {number}) {{ {ARM_FIELDS} }} }} }}"
        );
        let variables = json!({"owner": owner, "name": name});
        let (repository, failed) = self.query_prs(&query, variables, &[number]).await?;
        read_alias(&repository, &failed, number, parse_arm_state)
            .map_err(|reason| GitHubError::PrUnreadable { pr: number, reason })
    }

    async fn enable_auto_merge(&self, pr: &PrRef, expected_head: &str) -> Result<()> {
        let id = self.pr_node_id(pr).await?;
        self.mutate(
            "enablePullRequestAutoMerge",
            "mutation($id:ID!,$head:GitObjectID!){enablePullRequestAutoMerge(input:{pullRequestId:$id,expectedHeadOid:$head}){clientMutationId}}",
            json!({"id": id, "head": expected_head}),
        )
        .await
    }

    async fn disable_auto_merge(&self, pr: &PrRef) -> Result<()> {
        let id = self.pr_node_id(pr).await?;
        self.mutate(
            "disablePullRequestAutoMerge",
            "mutation($id:ID!){disablePullRequestAutoMerge(input:{pullRequestId:$id}){clientMutationId}}",
            json!({"id": id}),
        )
        .await
    }

    async fn dequeue(&self, pr: &PrRef) -> Result<()> {
        let id = self.pr_node_id(pr).await?;
        self.mutate(
            "dequeuePullRequest",
            "mutation($id:ID!){dequeuePullRequest(input:{id:$id}){clientMutationId}}",
            json!({"id": id}),
        )
        .await
    }

    async fn merge(&self, pr: &PrRef, sha: &str) -> Result<String> {
        let path = Path::repo(&pr.repo)?
            .then("/pulls/")
            .number(pr.number)
            .then("/merge");
        let merged = self
            .call(Method::PUT, &path, Some(&json!({"sha": sha})))
            .await?;
        str_at(&merged, "/sha")
            .map(str::to_owned)
            .ok_or_else(|| missing("merge sha"))
    }

    async fn review_status(&self, repo: &RepoName, sha: &str) -> Result<Option<SeenStatus>> {
        for page in 1..=MAX_STATUS_PAGES {
            let path = Path::repo(repo)?
                .then("/commits/")
                .commit(sha)?
                .then("/statuses?per_page=100&page=")
                .number(page as u64);
            // Read once or twice for each commit that gets a verdict.
            let answer = self.get_uncached(&path).await?;
            // GitHub lists the newest first.
            let statuses = array_at(&answer, "", "list of statuses")?;
            for status in statuses {
                let context =
                    str_at(status, "/context").ok_or_else(|| missing("context of a status"))?;
                if is_review(context) {
                    let state =
                        str_at(status, "/state").ok_or_else(|| missing("state of a status"))?;
                    let description = str_at(status, "/description");
                    return Ok(Some(SeenStatus::new(context, state, description)));
                }
            }
            if statuses.len() < PAGE {
                return Ok(None);
            }
        }
        Err(missing("status `review` in its first 1000 statuses"))
    }

    async fn post_status(
        &self,
        repo: &RepoName,
        sha: &str,
        state: StatusState,
        description: &str,
    ) -> Result<()> {
        check_status(sha, description)?;
        let path = Path::repo(repo)?.then("/statuses/").commit(sha)?;
        let body = json!({"state": state, "context": REVIEW, "description": description});
        let posted = self.call(Method::POST, &path, Some(&body)).await?;
        if posted.get("state") == body.get("state") {
            Ok(())
        } else {
            Err(missing("status that was posted"))
        }
    }

    async fn close_pr(&self, pr: &PrRef) -> Result<ClosedPr> {
        let path = Path::repo(&pr.repo)?.then("/pulls/").number(pr.number);
        let closed = self
            .call(Method::PATCH, &path, Some(&json!({"state": "closed"})))
            .await?;
        if str_at(&closed, "/state") != Some("closed") {
            return Err(missing("closed pull request"));
        }
        let merged = closed
            .get("merged")
            .and_then(Value::as_bool)
            .ok_or_else(|| missing("merged flag"))?;
        Ok(ClosedPr {
            head_sha: str_at(&closed, "/head/sha")
                .ok_or_else(|| missing("head sha"))?
                .to_owned(),
            // Of a PR that is not merged, this field names a test merge.
            merge_commit: merged
                .then(|| {
                    str_at(&closed, "/merge_commit_sha")
                        .map(str::to_owned)
                        .ok_or_else(|| missing("merge commit"))
                })
                .transpose()?,
        })
    }

    async fn apply_settings(
        &self,
        repo: &RepoName,
        integration_branch: &str,
        required_checks: &[String],
    ) -> Result<AppliedSettings> {
        let rulesets = Path::repo(repo)?.then("/rulesets");
        let listed = self.call(Method::GET, &rulesets, None).await?;
        // Read as "no ruleset yet", a list of another shape would have the
        // factory create a second one.
        let existing = array_at(&listed, "", "list of rulesets")?
            .iter()
            .find(|r| str_at(r, "/name") == Some(RULESET))
            .map(|r| {
                r.get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| missing("ruleset id"))
            })
            .transpose()?;
        match existing {
            None => {
                let ruleset = json!({"name": RULESET, "target": "branch", "enforcement": "active",
                    "conditions": {"ref_name": {"include": [format!("refs/heads/{integration_branch}")], "exclude": []}},
                    "rules": converge_rules(&[], required_checks)});
                self.call(Method::POST, &rulesets, Some(&ruleset)).await?;
            }
            Some(id) => {
                let path = rulesets.then("/").number(id);
                let current = self.call(Method::GET, &path, None).await?;
                // Read as "no rules", this would have the write below drop
                // every rule the factory does not own.
                let rules = array_at(&current, "/rules", "ruleset rules")?.to_vec();
                let wanted = converge_rules(&rules, required_checks);
                if wanted != rules {
                    self.call(Method::PUT, &path, Some(&json!({"rules": wanted})))
                        .await?;
                }
            }
        }
        let settings = json!({"delete_branch_on_merge": true, "allow_auto_merge": true});
        let repo_path = Path::repo(repo)?;
        self.call(Method::PATCH, &repo_path, Some(&settings))
            .await?;

        let (required, merge_queue) = self.branch_rules(repo, integration_branch).await?;
        // The rules in force are what GitHub holds a PR to. A ruleset that
        // lists a check and does not bind the branch requires nothing there.
        if let Some(lacking) = required_checks.iter().find(|c| !required.contains(c)) {
            return Err(GitHubError::Refused(format!(
                "the rules in force on {integration_branch} do not require {lacking:?}"
            )));
        }
        let read = self.call(Method::GET, &repo_path, None).await?;
        Ok(AppliedSettings {
            ruleset: RULESET.into(),
            required_checks: required,
            auto_delete_branches: read
                .get("delete_branch_on_merge")
                .and_then(Value::as_bool)
                .ok_or_else(|| missing("delete_branch_on_merge"))?,
            merge_queue,
        })
    }

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "async keeps the call lazy until awaited, as the client's other calls are"
    )]
    async fn mint_token(&self, _repo: &RepoName, _permissions: &[String]) -> Result<MintedToken> {
        Ok(MintedToken {
            token: self.bearer()?.clone(),
            permissions: vec!["dev".into()],
            expires_at: None,
        })
    }

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "async keeps the call lazy until awaited, as the client's other calls are"
    )]
    async fn revoke_token(&self, _fingerprint: &str) -> Result<RevokeOutcome> {
        self.bearer()?;
        Ok(RevokeOutcome::Skipped)
    }

    fn token(&self, fingerprint: &str) -> Option<Secret> {
        self.bearer()
            .ok()
            .filter(|t| t.fingerprint() == fingerprint)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// reqwest puts the URL in the text of an error, and one error can be the
    /// cause of another.
    #[test]
    fn a_url_in_the_text_of_an_error_is_left_out() {
        assert_eq!(
            without_urls("error following redirect for url (https://x.y/z?token=s3cret): too many"),
            "error following redirect for url [url] too many"
        );
        assert_eq!(
            without_urls("dns error: no such host"),
            "dns error: no such host"
        );
    }

    /// The backoff after rate-limit answers in a row that carry no reset
    /// signal. The wait cannot elapse inside a test, so each answer is fed
    /// to the budget directly.
    #[test]
    fn a_rate_limit_with_no_reset_signal_waits_120_s_doubling_to_15_min() {
        let gh = HttpGitHub::with_base(
            Credentials::Dev {
                token: Secret::new("gho_test"),
            },
            "http://127.0.0.1:9",
        )
        .unwrap();

        for secs in [120, 240, 480, 900, 900] {
            let before = now();
            let limited =
                gh.rate_limited(REST, StatusCode::TOO_MANY_REQUESTS, &HeaderMap::new(), "");
            let after = now();

            let until = gh.budget().until.unwrap();
            assert_eq!(
                limited,
                Some(GitHubError::RateLimited {
                    status: 429,
                    retry_after_s: None,
                    until,
                })
            );
            assert!(
                before + Span::secs(secs) <= until && until <= after + Span::secs(secs),
                "{secs} s: {before:?} <= {until:?} - {secs} s <= {after:?}"
            );
        }
    }
}
