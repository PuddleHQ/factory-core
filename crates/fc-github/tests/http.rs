//! `HttpGitHub` against a scripted HTTP server on localhost: the rate-limit
//! backoff, conditional reads and the GraphQL observation.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::{PrRef, RepoName, Span, Timestamp};
use fc_github::*;
use serde_json::json;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One canned answer: status, extra headers, body.
type Answer = (u16, Vec<(&'static str, String)>, String);

/// Serves `answers` in order, one per connection, and records each request's
/// first line and headers.
async fn serve(answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<String>>>) {
    let raw = answers
        .into_iter()
        .map(|(status, headers, body)| {
            let mut response = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                write!(response, "{name}: {value}\r\n").unwrap();
            }
            response.push_str("\r\n");
            response.push_str(&body);
            response
        })
        .collect();
    serve_raw(raw).await
}

/// Writes each of `responses` as it is, one per connection, and records
/// each request.
async fn serve_raw(responses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        for response in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_request(&mut socket).await;
            log.lock().unwrap().push(request);
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.ok();
        }
    });
    (base, seen)
}

/// The next request on `socket`, whole.
async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = socket.read(&mut buf).await.unwrap();
        assert!(n > 0, "the client closed before its request was whole");
        request.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&request).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .map(str::to_owned)
                })
                .and_then(|l| l.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if request.len() >= end + 4 + length {
                return text;
            }
        }
    }
}

fn client(base: &str) -> HttpGitHub {
    HttpGitHub::with_base(
        Credentials::Dev {
            token: Secret::new("gho_test"),
        },
        base,
    )
    .unwrap()
}

fn repo() -> RepoName {
    "PuddleHQ/factory-core".into()
}

fn pr_ref(number: u64) -> PrRef {
    PrRef {
        repo: repo(),
        number,
    }
}

fn wall_clock() -> Timestamp {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    Timestamp(i64::try_from(since_epoch.as_millis()).unwrap())
}

/// One REST read, the probe of the tests of the budget and the transport:
/// the open PR of `task/T-1`.
async fn read(gh: &HttpGitHub) -> Result<Option<PrHandle>> {
    gh.find_open_pr(&repo(), "task/T-1", "master", &[]).await
}

/// Reads once and returns the rate limit the read fails with, after
/// checking that it waits `secs` from the moment of the call.
async fn rate_limit_waiting(gh: &HttpGitHub, secs: i64) -> GitHubError {
    let before = wall_clock();
    let error = read(gh).await.unwrap_err();
    let after = wall_clock();
    let GitHubError::RateLimited { until, .. } = error else {
        panic!("expected a rate limit, got {error:?}")
    };
    assert!(
        before + Span::secs(secs) <= until && until <= after + Span::secs(secs),
        "waits {secs} s: {before:?} <= {until:?} - {secs} s <= {after:?}"
    );
    error
}

#[tokio::test]
async fn a_429_with_retry_after_backs_off_without_calling_again() {
    let (base, seen) = serve(vec![(429, vec![("retry-after", "30".into())], "{}".into())]).await;
    let gh = client(&base);

    let first = rate_limit_waiting(&gh, 30).await;
    let second = read(&gh).await.unwrap_err();

    let GitHubError::RateLimited {
        status: 429,
        retry_after_s: Some(30),
        until,
    } = first
    else {
        panic!("a 429 is a rate limit, got {first:?}")
    };
    assert_eq!(
        second,
        GitHubError::RateLimited {
            status: 429,
            retry_after_s: None,
            until
        }
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "the backoff makes no second call"
    );
}

#[tokio::test]
async fn a_403_with_no_retry_after_or_exhausted_budget_backs_off_120_s() {
    let (base, _) = serve(vec![(
        403,
        vec![
            ("x-ratelimit-remaining", "12".into()),
            ("x-ratelimit-reset", "4102444800".into()),
        ],
        r#"{"message":"You have exceeded a secondary rate limit"}"#.into(),
    )])
    .await;

    let error = rate_limit_waiting(&client(&base), 120).await;

    assert!(
        matches!(
            error,
            GitHubError::RateLimited {
                status: 403,
                retry_after_s: None,
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_403_with_an_exhausted_budget_is_a_rate_limit_whatever_its_body() {
    let (base, _) = serve(vec![(
        403,
        vec![("x-ratelimit-remaining", "0".into())],
        r#"{"message":"Forbidden"}"#.into(),
    )])
    .await;

    let error = rate_limit_waiting(&client(&base), 120).await;

    assert!(
        matches!(error, GitHubError::RateLimited { status: 403, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_reset_that_has_passed_waits_one_second() {
    let (base, _) = serve(vec![(
        403,
        vec![
            ("x-ratelimit-remaining", "0".into()),
            ("x-ratelimit-reset", "1".into()),
        ],
        r#"{"message":"API rate limit exceeded"}"#.into(),
    )])
    .await;

    rate_limit_waiting(&client(&base), 1).await;
}

#[tokio::test]
async fn a_body_that_mentions_a_rate_limit_is_no_rate_limit_unless_the_status_is_403() {
    let (base, _) = serve(vec![(
        404,
        vec![],
        r#"{"message":"rate limit docs moved"}"#.into(),
    )])
    .await;

    let error = client(&base).merge(&pr_ref(7), "h1").await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 404,
            message: r#"{"message":"rate limit docs moved"}"#.into()
        }
    );
}

#[tokio::test]
async fn a_403_that_exhausted_the_budget_waits_for_the_reset() {
    let reset = 4_102_444_800i64; // 2100-01-01
    let (base, _) = serve(vec![(
        403,
        vec![
            ("x-ratelimit-remaining", "0".into()),
            ("x-ratelimit-reset", reset.to_string()),
        ],
        r#"{"message":"API rate limit exceeded"}"#.into(),
    )])
    .await;

    let error = read(&client(&base)).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::RateLimited {
            status: 403,
            retry_after_s: None,
            until: Timestamp(reset * 1_000)
        }
    );
}

#[tokio::test]
async fn a_403_that_is_no_rate_limit_is_an_api_error() {
    let (base, _) = serve(vec![(
        403,
        vec![],
        r#"{"message":"Resource not accessible"}"#.into(),
    )])
    .await;

    let error = read(&client(&base)).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 403,
            message: r#"{"message":"Resource not accessible"}"#.into()
        }
    );
}

#[tokio::test]
async fn a_repeated_read_is_conditional_and_a_304_answers_from_the_cache() {
    let prs = json!([{"number": 7, "head": {"sha": "abc", "repo": {"id": 1}},
        "base": {"ref": "master", "repo": {"id": 1}}}])
    .to_string();
    let (base, seen) = serve(vec![
        (200, vec![("etag", "\"v1\"".into())], prs),
        (304, vec![], String::new()),
    ])
    .await;
    let gh = client(&base);
    let found = Some(PrHandle {
        number: 7,
        head_sha: "abc".into(),
    });

    assert_eq!(read(&gh).await.unwrap(), found);
    assert_eq!(read(&gh).await.unwrap(), found);

    let seen = seen.lock().unwrap();
    assert!(
        seen[1]
            .to_ascii_lowercase()
            .contains("if-none-match: \"v1\""),
        "{}",
        seen[1]
    );
}

#[tokio::test]
async fn one_poll_reads_factory_prs_with_required_checks_and_the_branch_runs() {
    let rules = json!([
        {"type": "merge_queue", "parameters": {}},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "ci"}]}}
    ]);
    let pr = |number: u64, head: &str| {
        json!({
            "number": number, "headRefName": head, "headRefOid": "h1", "baseRefName": "master",
            "state": "OPEN", "isDraft": false, "mergeable": "MERGEABLE",
            "autoMergeRequest": {"enabledAt": "2026-12-20T00:00:00Z"},
            "mergeQueueEntry": {"state": "QUEUED",
                "enqueuedAt": "2026-12-25T12:55:20Z", "headCommit": null}, "changedFiles": 0, "mergeCommit": null,
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "databaseId": 9},
                {"__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": null, "databaseId": 10}
            ]}}}}]}
        })
    };
    let mut of_a_fork = pr(9, "task/T-9");
    of_a_fork["isCrossRepository"] = json!(true);
    let graphql = json!({"data": {"repository": {
        "open": {"nodes": [pr(7, "task/T-1"), pr(8, "renovate/x"), of_a_fork]},
        "t3": {"number": 3, "headRefName": "task/T-0", "headRefOid": "h0", "baseRefName": "master",
               "state": "MERGED", "isDraft": false, "mergeable": "UNKNOWN", "autoMergeRequest": null,
               "mergeQueueEntry": null, "changedFiles": 0, "mergeCommit": {"oid": "m0"}, "commits": {"nodes": []}},
        "ref": {"target": {"oid": "m0", "checkSuites": {"nodes": [
            {"status": "COMPLETED", "conclusion": "SUCCESS", "workflowRun": {"databaseId": 55, "workflow": {"name": "ci"}}},
            // The merge queue's run on the same commit: a head it merged has two runs of a workflow.
            {"status": "COMPLETED", "conclusion": "FAILURE", "workflowRun": {"databaseId": 54, "workflow": {"name": "ci"}}},
            {"status": "QUEUED", "conclusion": null, "workflowRun": {"databaseId": 56, "workflow": {"name": "nightly"}}}
        ]}}}
    }}});
    let (base, _) = serve(vec![
        (200, vec![], rules.to_string()),
        (
            200,
            vec![("x-ratelimit-remaining", "4321".into())],
            graphql.to_string(),
        ),
    ])
    .await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[3])
        .await
        .unwrap();

    let open = |number: u64| fc_domain::payload::PrObserved {
        head_sha: "h1".into(),
        state: PrState::Open,
        mergeable: Mergeable::Mergeable,
        checks: vec![
            Check {
                name: "ci".into(),
                required: true,
                conclusion: Some(Conclusion::Success),
                run_id: Some(9),
            },
            Check {
                name: "lint".into(),
                required: false,
                conclusion: None,
                run_id: Some(10),
            },
        ],
        auto_merge: true,
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some("2026-12-25T12:55:20Z".into()),
            commit_sha: None,
        }),
        ..closed_pr(number).1
    };
    let merged = fc_domain::payload::PrObserved {
        head_sha: "h0".into(),
        state: PrState::Merged,
        mergeable: Mergeable::Unknown,
        checks: vec![],
        auto_merge: false,
        queue_entry: None,
        merge_commit_sha: Some("m0".into()),
        ..open(3)
    };
    assert_eq!(
        snapshot,
        RepoSnapshot {
            prs: vec![open(7), merged],
            unreadable: vec![],
            unlisted: vec![],
            branch_runs: vec![fc_domain::payload::BranchRunObserved {
                repo: repo(),
                branch: "master".into(),
                head_sha: "m0".into(),
                workflow: "ci".into(),
                conclusion: Conclusion::Success,
                run_id: 55,
            }],
            required_checks: vec!["ci".into()],
            rate_remaining: 4321,
        }
    );
}

#[tokio::test]
async fn the_dev_mode_mints_the_users_token_and_skips_revocation() {
    let gh = client("http://127.0.0.1:9");
    let minted = gh
        .mint_token(&repo(), &["contents:write".into()])
        .await
        .unwrap();

    assert_eq!(minted.permissions, ["dev"]);
    assert_eq!(minted.expires_at, None);
    assert_eq!(
        gh.token(&minted.token.fingerprint()),
        Some(Secret::new("gho_test"))
    );
    assert_eq!(
        gh.revoke_token(&minted.token.fingerprint()).await.unwrap(),
        RevokeOutcome::Skipped
    );
}

#[tokio::test]
async fn the_app_mode_is_not_built_and_says_so() {
    let gh = HttpGitHub::with_base(
        Credentials::App {
            app_id: 1,
            key: Secret::new("pem"),
        },
        "http://127.0.0.1:9",
    )
    .unwrap();

    let error = gh.mint_token(&repo(), &[]).await.unwrap_err();

    assert!(
        matches!(error, GitHubError::Unsupported(ref why) if why.contains("not built yet")),
        "{error:?}"
    );
}

fn ok(body: &serde_json::Value) -> Answer {
    (200, vec![], body.to_string())
}

/// The body of a recorded request: what follows the blank line.
fn body(request: &str) -> serde_json::Value {
    serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap()
}

/// The rules the factory converges a ruleset to, for the required checks
/// `checks`, in the order a new ruleset lists them.
fn factory_rules(checks: &[&str]) -> serde_json::Value {
    json!([
        {"type": "deletion"},
        {"type": "non_fast_forward"},
        {"type": "pull_request", "parameters": {
            "required_approving_review_count": 0, "dismiss_stale_reviews_on_push": false,
            "require_code_owner_review": false, "require_last_push_approval": false,
            "required_review_thread_resolution": false}},
        {"type": "merge_queue", "parameters": {
            "check_response_timeout_minutes": 60, "grouping_strategy": "ALLGREEN",
            "max_entries_to_build": 5, "max_entries_to_merge": 5, "merge_method": "SQUASH",
            "min_entries_to_merge": 1, "min_entries_to_merge_wait_minutes": 0}},
        {"type": "required_status_checks", "parameters": {
            "strict_required_status_checks_policy": false,
            "required_status_checks": checks.iter().map(|c| json!({"context": c})).collect::<Vec<_>>()}},
        {"type": "code_scanning", "parameters": {"code_scanning_tools": [
            {"tool": "CodeQL", "security_alerts_threshold": "high_or_higher", "alerts_threshold": "errors"}]}},
    ])
}

/// The answers after the ruleset write: the repo settings, the branch's
/// effective rules and the repo read-back.
fn read_back(checks: &[&str]) -> Vec<Answer> {
    vec![
        ok(&json!({})),
        ok(&json!([
            {"type": "merge_queue"},
            {"type": "required_status_checks", "parameters": {
                "required_status_checks": checks.iter().map(|c| json!({"context": c})).collect::<Vec<_>>()}},
        ])),
        ok(&json!({"delete_branch_on_merge": true})),
    ]
}

#[tokio::test]
async fn a_new_ruleset_requires_the_checks_and_blocks_on_high_codeql_alerts() {
    let mut answers = vec![ok(&json!([])), ok(&json!({"id": 7}))];
    answers.extend(read_back(&["gates", "review"]));
    let (base, seen) = serve(answers).await;

    let applied = client(&base)
        .apply_settings(&repo(), "master", &["gates".into(), "review".into()])
        .await
        .unwrap();

    assert_eq!(
        applied,
        AppliedSettings {
            ruleset: "factory".into(),
            required_checks: vec!["gates".into(), "review".into()],
            auto_delete_branches: true,
            merge_queue: true,
        }
    );
    let seen = seen.lock().unwrap();
    assert!(seen[1].starts_with("POST /repos/PuddleHQ/factory-core/rulesets "));
    assert_eq!(
        body(&seen[1]),
        json!({"name": "factory", "target": "branch", "enforcement": "active",
            "conditions": {"ref_name": {"include": ["refs/heads/master"], "exclude": []}},
            "rules": factory_rules(&["gates", "review"])})
    );
    assert!(seen[2].starts_with("PATCH /repos/PuddleHQ/factory-core "));
}

#[tokio::test]
async fn an_existing_ruleset_keeps_its_rules_and_gains_the_missing_ones() {
    let current = json!([
        {"type": "deletion"},
        {"type": "required_status_checks", "parameters": {
            "strict_required_status_checks_policy": true,
            "required_status_checks": [{"context": "checks"}, {"context": "gates"}]}},
        {"type": "code_scanning", "parameters": {"code_scanning_tools": [
            {"tool": "Semgrep", "security_alerts_threshold": "all", "alerts_threshold": "all"}]}},
    ]);
    let mut answers = vec![
        ok(&json!([{"name": "other", "id": 3}, {"name": "factory", "id": 7}])),
        ok(&json!({"id": 7, "rules": current})),
        ok(&json!({})),
    ];
    answers.extend(read_back(&["checks", "gates", "review"]));
    let (base, seen) = serve(answers).await;

    let applied = client(&base)
        .apply_settings(&repo(), "master", &["gates".into(), "review".into()])
        .await
        .unwrap();

    assert_eq!(applied.required_checks, ["checks", "gates", "review"]);
    let seen = seen.lock().unwrap();
    assert!(seen[1].starts_with("GET /repos/PuddleHQ/factory-core/rulesets/7 "));
    assert!(seen[2].starts_with("PUT /repos/PuddleHQ/factory-core/rulesets/7 "));
    let new = factory_rules(&[]);
    assert_eq!(
        body(&seen[2]),
        json!({"rules": [
            {"type": "deletion"},
            {"type": "required_status_checks", "parameters": {
                "strict_required_status_checks_policy": true,
                "required_status_checks": [{"context": "checks"}, {"context": "gates"}, {"context": "review"}]}},
            {"type": "code_scanning", "parameters": {"code_scanning_tools": [
                {"tool": "Semgrep", "security_alerts_threshold": "all", "alerts_threshold": "all"},
                {"tool": "CodeQL", "security_alerts_threshold": "high_or_higher", "alerts_threshold": "errors"}]}},
            new[1], new[2], new[3],
        ]})
    );
}

#[tokio::test]
async fn a_ruleset_that_already_has_every_rule_is_not_written_again() {
    let mut answers = vec![
        ok(&json!([{"name": "factory", "id": 7}])),
        ok(&json!({"id": 7, "rules": factory_rules(&["gates", "review"])})),
    ];
    answers.extend(read_back(&["gates", "review"]));
    let (base, seen) = serve(answers).await;

    client(&base)
        .apply_settings(&repo(), "master", &["gates".into(), "review".into()])
        .await
        .unwrap();

    let seen = seen.lock().unwrap();
    assert!(
        seen[2].starts_with("PATCH /repos/PuddleHQ/factory-core "),
        "no PUT: {}",
        seen[2]
    );
    assert_eq!(seen.len(), 5);
}

/// The request line of each recorded request.
fn request_lines(seen: &[String]) -> Vec<String> {
    seen.iter()
        .map(|r| r.lines().next().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_server_that_refuses_the_connection_is_a_transport_error() {
    // A socket that is bound and never listens: its port refuses every
    // connection, and no other test can bind it while this one runs.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());

    let error = read(&client(&base)).await.unwrap_err();
    drop(socket);

    assert_eq!(
        error,
        GitHubError::Transport(
            "error sending request: client error (Connect): tcp connect error: \
             Connection refused (os error 111)"
                .into()
        )
    );
}

#[tokio::test]
async fn a_body_cut_short_is_a_transport_error() {
    let (base, _) = serve_raw(vec![
        "HTTP/1.1 200 X\r\ncontent-length: 100\r\nconnection: close\r\n\r\n[{\"number\"".into(),
    ])
    .await;

    let error = read(&client(&base)).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Transport(
            "error decoding response body: request or response body error: \
             error reading a body from connection: \
             end of file before message length reached"
                .into()
        )
    );
}

#[tokio::test]
async fn a_body_that_is_not_json_is_a_transport_error() {
    let (base, _) = serve(vec![(200, vec![], "<html>".into())]).await;

    let error = read(&client(&base)).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Transport("expected value at line 1 column 1".into())
    );
}

#[tokio::test]
async fn a_304_for_a_url_never_read_is_an_error() {
    let (base, _) = serve(vec![(304, vec![], String::new())]).await;

    let error = read(&client(&base)).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 200,
            message: "the answer has no cached body for a 304".into()
        }
    );
}

#[tokio::test]
async fn a_write_is_never_conditional() {
    let merged = json!({"sha": "m1"}).to_string();
    let (base, seen) = serve(vec![
        (200, vec![("etag", "\"v1\"".into())], merged.clone()),
        (200, vec![("etag", "\"v1\"".into())], merged),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(gh.merge(&pr_ref(7), "h1").await.unwrap(), "m1");
    assert_eq!(gh.merge(&pr_ref(7), "h1").await.unwrap(), "m1");

    let seen = seen.lock().unwrap();
    assert!(
        !seen[1].to_ascii_lowercase().contains("if-none-match"),
        "{}",
        seen[1]
    );
}

#[tokio::test]
async fn every_call_carries_the_token_and_the_api_version() {
    let (base, seen) = serve(vec![ok(&json!([]))]).await;

    read(&client(&base)).await.unwrap();

    let request = seen.lock().unwrap()[0].to_ascii_lowercase();
    for header in [
        "authorization: bearer gho_test",
        "accept: application/vnd.github+json",
        "x-github-api-version: 2022-11-28",
        "user-agent: factory-core",
    ] {
        assert!(request.contains(header), "{header} in {request}");
    }
}

/// A fork can have the same owner and the same branch name, and the repository
/// of a head can be gone.
#[tokio::test]
async fn the_open_pr_of_a_head_is_one_of_the_repo_itself_into_the_base() {
    let of = |number: u64, head_repo: serde_json::Value, base: &str| {
        json!({"number": number, "head": {"sha": format!("h{number}"), "repo": head_repo},
            "base": {"ref": base, "repo": {"id": 1}}})
    };
    let of_t_1 = json!([
        of(5, json!({"id": 2}), "master"),
        of(6, json!(null), "master"),
        of(4, json!({"id": 1}), "release"),
        of(7, json!({"id": 1}), "master"),
        of(8, json!({"id": 1}), "master"),
    ]);
    let (base, seen) = serve(vec![
        ok(&of_t_1),
        ok(&of_t_1),
        ok(&json!([of(5, json!({"id": 2}), "master")])),
        ok(&json!([])),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.find_open_pr(&repo(), "task/T-1", "master", &[])
            .await
            .unwrap(),
        Some(PrHandle {
            number: 7,
            head_sha: "h7".into()
        })
    );
    let linked = gh
        .find_open_pr(&repo(), "task/T-1", "master", &[5, 4])
        .await;
    assert_eq!(linked.unwrap().map(|pr| pr.number), Some(4));
    for branch in ["task/T-2", "task/T-3"] {
        let of_nobody = gh.find_open_pr(&repo(), branch, "master", &[]).await;
        assert_eq!(of_nobody.unwrap(), None);
    }

    assert_eq!(
        request_lines(&seen.lock().unwrap())[0],
        "GET /repos/PuddleHQ/factory-core/pulls?state=open&head=PuddleHQ:task%2FT-1 HTTP/1.1"
    );
}

/// A `#` once ended the path, so the rules of the branch `release/1.0` were
/// read for this one, and a `%` or a `+` changed the name GitHub decoded.
#[tokio::test]
async fn every_name_in_a_url_is_escaped() {
    let odd: RepoName = "Puddle#HQ/factory?core".into();
    let (base, seen) = serve(vec![
        ok(&json!([])),
        ok(&json!({"data": {"repository": {"open": {"nodes": []}}}})),
        ok(&json!([])),
    ])
    .await;
    let gh = client(&base);

    gh.observe(&odd, "release/1.0#a%b", &[]).await.unwrap();
    gh.find_open_pr(&odd, "task/T-1+x~y_z", "master", &[])
        .await
        .unwrap();

    assert_eq!(
        request_lines(&seen.lock().unwrap()),
        [
            "GET /repos/Puddle%23HQ/factory%3Fcore/rules/branches/release%2F1.0%23a%25b?per_page=100&page=1 HTTP/1.1",
            "POST /graphql HTTP/1.1",
            "GET /repos/Puddle%23HQ/factory%3Fcore/pulls?state=open&head=Puddle%23HQ:task%2FT-1%2Bx~y_z HTTP/1.1",
        ]
    );
}

/// A URL parser drops a `.` part and takes a `..` part as "one up", escaped
/// or not, and an empty part is another path.
#[tokio::test]
async fn a_name_that_would_change_the_path_is_refused_before_any_call() {
    let gh = client("http://127.0.0.1:9");
    let refused =
        |name: &str| GitHubError::Unsupported(format!("{name:?} cannot be a part of a URL path"));

    for (repo, part) in [("/widgets", ""), ("acme/.", "."), ("../widgets", "..")] {
        assert_eq!(
            gh.merge(
                &PrRef {
                    repo: repo.into(),
                    number: 7
                },
                "h1"
            )
            .await
            .unwrap_err(),
            refused(part),
            "{repo}"
        );
    }
    assert_eq!(
        gh.observe(&repo(), "..", &[]).await.unwrap_err(),
        refused("..")
    );
}

#[tokio::test]
async fn a_repo_name_with_no_owner_is_refused_before_any_call() {
    let gh = client("http://127.0.0.1:9");
    let bare: RepoName = "factory-core".into();
    let unsupported = GitHubError::Unsupported("factory-core is not owner/repo".into());

    assert_eq!(
        gh.find_open_pr(&bare, "task/T-1", "master", &[])
            .await
            .unwrap_err(),
        unsupported
    );
    assert_eq!(
        gh.observe(&bare, "master", &[]).await.unwrap_err(),
        unsupported
    );
    let pr = PrRef {
        repo: bare,
        number: 7,
    };
    assert_eq!(gh.dequeue(&pr).await.unwrap_err(), unsupported);
}

fn new_pr() -> NewPr {
    NewPr {
        repo: repo(),
        head: "task/T-1".into(),
        base: "master".into(),
        title: "T-1: add a health endpoint".into(),
        body: "GET /healthz".into(),
    }
}

#[tokio::test]
async fn a_new_pr_is_posted_and_its_number_and_head_read_back() {
    let (base, seen) = serve(vec![ok(&json!({"number": 7, "head": {"sha": "h1"}}))]).await;

    let created = client(&base).create_pr(&new_pr()).await.unwrap();

    assert_eq!(
        created,
        PrHandle {
            number: 7,
            head_sha: "h1".into()
        }
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen[0].starts_with("POST /repos/PuddleHQ/factory-core/pulls "),
        "{}",
        seen[0]
    );
    assert_eq!(
        body(&seen[0]),
        json!({"title": "T-1: add a health endpoint", "head": "task/T-1", "base": "master",
            "body": "GET /healthz"})
    );
}

#[tokio::test]
async fn a_created_pr_without_a_number_or_head_is_an_error() {
    let (base, _) = serve(vec![
        ok(&json!({"head": {"sha": "h1"}})),
        ok(&json!({"number": 7})),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.create_pr(&new_pr()).await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no number".into()
        }
    );
    assert_eq!(
        gh.create_pr(&new_pr()).await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no head sha".into()
        }
    );
}

#[tokio::test]
async fn an_update_patches_title_and_body_and_reads_the_head_back() {
    let (base, seen) = serve(vec![
        ok(&json!({"number": 7, "head": {"sha": "h2"}})),
        ok(&json!({"number": 7})),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.update_pr(&repo(), 7, "T-1: v2", "now with tests")
            .await
            .unwrap(),
        PrHandle {
            number: 7,
            head_sha: "h2".into()
        }
    );
    assert_eq!(
        gh.update_pr(&repo(), 7, "T-1: v2", "now with tests")
            .await
            .unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no head sha".into()
        }
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen[0].starts_with("PATCH /repos/PuddleHQ/factory-core/pulls/7 "),
        "{}",
        seen[0]
    );
    assert_eq!(
        body(&seen[0]),
        json!({"title": "T-1: v2", "body": "now with tests"})
    );
}

#[tokio::test]
async fn a_direct_merge_is_pinned_to_the_sha_and_returns_the_merge_commit() {
    let (base, seen) = serve(vec![
        ok(&json!({"sha": "m1", "merged": true})),
        (200, vec![], String::new()),
        (
            409,
            vec![],
            r#"{"message":"Head branch was modified"}"#.into(),
        ),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(gh.merge(&pr_ref(7), "h1").await.unwrap(), "m1");
    assert_eq!(
        gh.merge(&pr_ref(7), "h1").await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no merge sha".into()
        }
    );
    assert_eq!(
        gh.merge(&pr_ref(7), "h1").await.unwrap_err(),
        GitHubError::Api {
            status: 409,
            message: r#"{"message":"Head branch was modified"}"#.into()
        }
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen[0].starts_with("PUT /repos/PuddleHQ/factory-core/pulls/7/merge "),
        "{}",
        seen[0]
    );
    assert_eq!(body(&seen[0]), json!({"sha": "h1"}));
}

fn node_id(id: &str) -> Answer {
    ok(&json!({"data": {"repository": {"pullRequest": {"id": id}}}}))
}

#[tokio::test]
async fn arming_disarming_and_dequeueing_name_the_pr_by_its_node_id() {
    let (base, seen) = serve(vec![
        node_id("PR_7"),
        ok(&json!({"data": {"enablePullRequestAutoMerge": {"clientMutationId": null}}, "errors": null})),
        node_id("PR_7"),
        ok(&json!({"data": {"disablePullRequestAutoMerge": {"clientMutationId": null}}})),
        node_id("PR_7"),
        ok(&json!({"data": {"dequeuePullRequest": {"clientMutationId": null}}})),
    ])
    .await;
    let gh = client(&base);

    gh.enable_auto_merge(&pr_ref(7), "h1").await.unwrap();
    gh.disable_auto_merge(&pr_ref(7)).await.unwrap();
    gh.dequeue(&pr_ref(7)).await.unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(request_lines(&seen), vec!["POST /graphql HTTP/1.1"; 6]);
    let lookup = body(&seen[0]);
    assert_eq!(
        lookup["variables"],
        json!({"owner": "PuddleHQ", "name": "factory-core", "number": 7})
    );
    let mutations: Vec<_> = [1, 3, 5].iter().map(|&i| body(&seen[i])).collect();
    assert_eq!(
        mutations
            .iter()
            .map(|m| m["variables"].clone())
            .collect::<Vec<_>>(),
        [
            json!({"id": "PR_7", "head": "h1"}),
            json!({"id": "PR_7"}),
            json!({"id": "PR_7"})
        ]
    );
    for (mutation, name) in mutations.iter().zip([
        "enablePullRequestAutoMerge",
        "disablePullRequestAutoMerge",
        "dequeuePullRequest",
    ]) {
        let query = mutation["query"].as_str().unwrap();
        assert!(
            query.starts_with("mutation(") && query.contains(name),
            "{query}"
        );
    }
}

#[tokio::test]
async fn graphql_errors_fail_the_call() {
    let errors = json!([{"type": "UNPROCESSABLE", "message": "Pull request is in clean status"}]);
    let (base, _) = serve(vec![
        node_id("PR_7"),
        ok(&json!({"data": null, "errors": errors})),
        node_id("PR_7"),
        ok(&json!({"data": null, "errors": errors})),
        node_id("PR_7"),
        ok(&json!({"data": null, "errors": errors})),
    ])
    .await;
    let gh = client(&base);
    let refused = GitHubError::Refused(errors.to_string());

    assert_eq!(
        gh.enable_auto_merge(&pr_ref(7), "h1").await.unwrap_err(),
        refused
    );
    assert_eq!(
        gh.disable_auto_merge(&pr_ref(7)).await.unwrap_err(),
        refused
    );
    assert_eq!(gh.dequeue(&pr_ref(7)).await.unwrap_err(), refused);
}

#[tokio::test]
async fn a_graphql_answer_without_data_or_a_pr_id_is_an_error() {
    let (base, _) = serve(vec![
        (200, vec![], String::new()),
        ok(&json!({"data": {"repository": {"pullRequest": null}}})),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.dequeue(&pr_ref(7)).await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no data".into()
        }
    );
    assert_eq!(
        gh.dequeue(&pr_ref(7)).await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no pull request id".into()
        }
    );
}

/// A status rollup with every conclusion a check can report, and the checks
/// a poll reads from it when the rules require `skipped` and `ext/success`.
fn every_conclusion() -> (serde_json::Value, Vec<Check>) {
    let run = |name: &str, conclusion: &str, id: u64| {
        json!({"__typename": "CheckRun", "name": name, "status": "COMPLETED",
            "conclusion": conclusion, "databaseId": id})
    };
    let status = |context: &str, state: &str| json!({"__typename": "StatusContext", "context": context, "state": state});
    let check = |name: &str, required: bool, conclusion: Option<Conclusion>, run_id| Check {
        name: name.into(),
        required,
        conclusion,
        run_id,
    };
    let (contexts, checks): (Vec<_>, Vec<_>) = [
        (
            run("skipped", "SKIPPED", 1),
            Some(check("skipped", true, Some(Conclusion::Skipped), Some(1))),
        ),
        (
            run("neutral", "NEUTRAL", 2),
            Some(check("neutral", false, Some(Conclusion::Neutral), Some(2))),
        ),
        (
            run("failure", "FAILURE", 3),
            Some(check("failure", false, Some(Conclusion::Failure), Some(3))),
        ),
        (
            run("cancelled", "CANCELLED", 4),
            Some(check(
                "cancelled",
                false,
                Some(Conclusion::Cancelled),
                Some(4),
            )),
        ),
        (
            run("timed-out", "TIMED_OUT", 5),
            Some(check(
                "timed-out",
                false,
                Some(Conclusion::TimedOut),
                Some(5),
            )),
        ),
        (
            run("action", "ACTION_REQUIRED", 6),
            Some(check(
                "action",
                false,
                Some(Conclusion::ActionRequired),
                Some(6),
            )),
        ),
        (
            run("stale", "STALE", 7),
            Some(check("stale", false, Some(Conclusion::Stale), Some(7))),
        ),
        (
            run("startup", "STARTUP_FAILURE", 8),
            Some(check(
                "startup",
                false,
                Some(Conclusion::StartupFailure),
                Some(8),
            )),
        ),
        (
            run("unknown", "SOMETHING_NEW", 9),
            Some(check("unknown", false, None, Some(9))),
        ),
        (
            status("ext/success", "SUCCESS"),
            Some(check("ext/success", true, Some(Conclusion::Success), None)),
        ),
        (
            status("ext/error", "ERROR"),
            Some(check("ext/error", false, Some(Conclusion::Failure), None)),
        ),
        (
            status("ext/pending", "PENDING"),
            Some(check("ext/pending", false, None, None)),
        ),
    ]
    .into_iter()
    .unzip();
    (json!(contexts), checks.into_iter().flatten().collect())
}

#[tokio::test]
async fn a_poll_reads_every_conclusion_dedupes_tracked_prs_and_keeps_the_newest_run() {
    let rules = json!([
        {"type": "deletion"},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [
            {"context": "skipped"}]}},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [
            {"context": "skipped"}, {"context": "ext/success"}]}},
    ]);
    let (contexts, checks) = every_conclusion();
    let conflicting = json!({
        "number": 7, "headRefName": "task/T-1", "headRefOid": "h7", "baseRefName": "master",
        "state": "OPEN", "isDraft": true, "mergeable": "CONFLICTING", "autoMergeRequest": null,
        "mergeQueueEntry": null, "changedFiles": 0, "mergeCommit": null,
        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": contexts}}}}]}
    });
    let graphql = json!({"data": {"repository": {
        "open": {"nodes": [conflicting, {"number": 9, "headRefName": "task/T-9"}]},
        "m7": {"mergeStateStatus": "DIRTY"},
        "t4": {"number": 4, "headRefName": "task/T-4", "headRefOid": "h4", "baseRefName": "master",
               "state": "CLOSED", "isDraft": false, "autoMergeRequest": null,
               "mergeQueueEntry": null, "changedFiles": 0, "mergeCommit": null, "commits": {"nodes": []}},
        "ref": {"target": {"oid": "m1", "checkSuites": {"nodes": [
            {"status": "COMPLETED", "conclusion": "FAILURE", "workflowRun": {"databaseId": 54, "workflow": {"name": "ci"}}},
            {"status": "COMPLETED", "conclusion": "SUCCESS", "workflowRun": {"databaseId": 55, "workflow": {"name": "ci"}}},
            {"status": "COMPLETED", "conclusion": "SOMETHING_NEW", "workflowRun": {"databaseId": 56, "workflow": {"name": "lint"}}},
            {"status": "COMPLETED", "conclusion": "SUCCESS"}
        ]}}}
    }}});
    let (base, seen) = serve(vec![ok(&rules), ok(&graphql)]).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7, 4])
        .await
        .unwrap();

    assert_eq!(
        snapshot,
        RepoSnapshot {
            prs: vec![
                fc_domain::payload::PrObserved {
                    repo: repo(),
                    pr: 7,
                    head_sha: "h7".into(),
                    base: "master".into(),
                    state: PrState::Open,
                    draft: true,
                    mergeable: Mergeable::Conflicting,
                    merge_state: MergeState::Dirty,
                    checks,
                    auto_merge: false,
                    queue_entry: None,
                    last_removal: LastRemoval::Unknown,
                    merge_commit_sha: None,
                    changed_files: Some(vec![]),
                    observed_at: Timestamp(0),
                },
                fc_domain::payload::PrObserved {
                    repo: repo(),
                    pr: 4,
                    head_sha: "h4".into(),
                    base: "master".into(),
                    state: PrState::Closed,
                    draft: false,
                    mergeable: Mergeable::Unknown,
                    merge_state: MergeState::Unknown,
                    checks: vec![],
                    auto_merge: false,
                    queue_entry: None,
                    last_removal: LastRemoval::Unknown,
                    merge_commit_sha: None,
                    changed_files: Some(vec![]),
                    observed_at: Timestamp(0),
                },
            ],
            unreadable: vec![],
            unlisted: vec![],
            branch_runs: vec![fc_domain::payload::BranchRunObserved {
                repo: repo(),
                branch: "master".into(),
                head_sha: "m1".into(),
                workflow: "ci".into(),
                conclusion: Conclusion::Success,
                run_id: 55,
            }],
            required_checks: vec!["skipped".into(), "ext/success".into()],
            rate_remaining: u32::MAX,
        }
    );
    let seen = seen.lock().unwrap();
    assert_eq!(
        request_lines(&seen),
        [
            "GET /repos/PuddleHQ/factory-core/rules/branches/master?per_page=100&page=1 HTTP/1.1",
            "POST /graphql HTTP/1.1"
        ]
    );
    assert_eq!(
        body(&seen[1])["variables"],
        json!({"owner": "PuddleHQ", "name": "factory-core", "branch": "refs/heads/master"})
    );
}

#[tokio::test]
async fn a_poll_of_a_repo_with_no_branch_or_no_answer() {
    let (base, _) = serve(vec![
        ok(&json!([])),
        ok(&json!({"data": {"repository": {"open": {"nodes": []}, "ref": null}}})),
        ok(&json!([])),
        ok(&json!({"data": {}})),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.observe(&repo(), "master", &[3]).await.unwrap(),
        RepoSnapshot {
            prs: vec![],
            unreadable: vec![unreadable(3, "the answer has no such pull request")],
            unlisted: vec![],
            branch_runs: vec![],
            required_checks: vec![],
            rate_remaining: u32::MAX,
        }
    );
    assert_eq!(
        gh.observe(&repo(), "master", &[]).await.unwrap_err(),
        GitHubError::Api {
            status: 200,
            message: "the answer has no repository".into()
        }
    );
}

/// A status-checks rule with no list is kept as it is, so the ruleset does
/// not gain the check. The read-back then lacks it: recorded as applied,
/// such a repo had no required check and no PR of it ever turned green.
#[tokio::test]
async fn a_read_back_that_lacks_a_check_asked_for_fails_the_settings() {
    let mut rules = factory_rules(&[]);
    rules[4] = json!({"type": "required_status_checks", "parameters": {}});
    let (base, seen) = serve(vec![
        ok(&json!([{"name": "factory", "id": 7}])),
        ok(&json!({"id": 7, "rules": rules})),
        ok(&json!({})),
        ok(&json!([{"type": "required_status_checks", "parameters": {
            "required_status_checks": [{"context": "gates"}]}}])),
    ])
    .await;

    let error = client(&base)
        .apply_settings(&repo(), "master", &["gates".into(), "review".into()])
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::Refused("the rules in force on master do not require \"review\"".into())
    );
    assert_eq!(
        request_lines(&seen.lock().unwrap()),
        [
            "GET /repos/PuddleHQ/factory-core/rulesets HTTP/1.1",
            "GET /repos/PuddleHQ/factory-core/rulesets/7 HTTP/1.1",
            "PATCH /repos/PuddleHQ/factory-core HTTP/1.1",
            "GET /repos/PuddleHQ/factory-core/rules/branches/master?per_page=100&page=1 HTTP/1.1",
        ]
    );
}

#[tokio::test]
async fn the_dev_mode_knows_only_its_own_token() {
    let gh = client("http://127.0.0.1:9");

    assert_eq!(gh.token("sha256:0000000000000000"), None);
}

#[tokio::test]
async fn the_app_mode_makes_no_call_and_knows_no_token() {
    let key = Secret::new("pem");
    let gh = HttpGitHub::new(Credentials::App {
        app_id: 1,
        key: key.clone(),
    })
    .unwrap();
    let unsupported = GitHubError::Unsupported(
        "the GitHub App credential mode is not built yet; run with credentials mode dev".into(),
    );

    assert_eq!(read(&gh).await.unwrap_err(), unsupported);
    assert_eq!(
        gh.revoke_token(&key.fingerprint()).await.unwrap_err(),
        unsupported
    );
    assert_eq!(gh.token(&key.fingerprint()), None);
}

/// A closed tracked PR as GraphQL returns it, and what a poll reads from it.
fn closed_pr(number: u64) -> (serde_json::Value, fc_domain::payload::PrObserved) {
    let head = format!("h{number}");
    let node = json!({"number": number, "headRefName": "task/T-1", "headRefOid": head,
        "baseRefName": "master", "state": "CLOSED", "isDraft": false, "autoMergeRequest": null,
        "mergeQueueEntry": null, "changedFiles": 0, "mergeCommit": null, "commits": {"nodes": []}});
    let observed = fc_domain::payload::PrObserved {
        repo: repo(),
        pr: number,
        head_sha: head,
        base: "master".into(),
        state: PrState::Closed,
        draft: false,
        mergeable: Mergeable::Unknown,
        merge_state: MergeState::Unknown,
        checks: vec![],
        auto_merge: false,
        queue_entry: None,
        last_removal: LastRemoval::Unknown,
        merge_commit_sha: None,
        changed_files: Some(vec![]),
        observed_at: Timestamp(0),
    };
    (node, observed)
}

fn unreadable(pr: u64, reason: &str) -> fc_domain::payload::PrUnreadable {
    fc_domain::payload::PrUnreadable {
        repo: repo(),
        pr,
        reason: reason.into(),
    }
}

/// GitHub takes long to work out the merge state, so the poll asks for it only
/// for the PRs that the core tracks. A word that is new or missing says
/// nothing, and takes no PR away.
#[tokio::test]
async fn the_merge_state_is_read_for_each_tracked_pr_and_not_for_the_list() {
    let words = [
        (Some("CLEAN"), MergeState::Clean),
        (Some("UNSTABLE"), MergeState::Unstable),
        (Some("HAS_HOOKS"), MergeState::HasHooks),
        (Some("BLOCKED"), MergeState::Blocked),
        (Some("BEHIND"), MergeState::Behind),
        (Some("DIRTY"), MergeState::Dirty),
        (Some("DRAFT"), MergeState::Draft),
        (Some("UNKNOWN"), MergeState::Unknown),
        (Some("SOMETHING_NEW"), MergeState::Unknown),
        (None, MergeState::Unknown),
    ];
    let mut repository =
        json!({"ref": null, "open": {"nodes": [closed_pr(20).0, closed_pr(21).0]}});
    let mut expected = vec![closed_pr(20).1, closed_pr(21).1];
    expected[0].merge_state = MergeState::Clean;
    repository["m20"] = json!({"mergeStateStatus": "CLEAN"});
    for (number, (word, state)) in (1..).zip(words) {
        let (node, mut seen) = closed_pr(number);
        seen.merge_state = state;
        repository[format!("t{number}")] = node;
        repository[format!("m{number}")] = json!({"mergeStateStatus": word});
        expected.push(seen);
    }
    let (base, seen) = serve(vec![
        ok(&json!([])),
        ok(&json!({"data": {"repository": repository}})),
    ])
    .await;
    let tracked: Vec<u64> = std::iter::once(20).chain(1..=10).collect();

    let snapshot = client(&base)
        .observe(&repo(), "master", &tracked)
        .await
        .unwrap();

    assert_eq!((snapshot.prs, snapshot.unreadable), (expected, vec![]));
    let query = seen.lock().unwrap()[1].clone();
    assert_eq!(query.matches("mergeStateStatus").count(), tracked.len());
    assert!(query.contains("m20: pullRequest(number: 20) { mergeStateStatus }"));
}

/// A removal as GitHub shows it, with these checks on the commit of the queue.
fn removal_with(checks: &serde_json::Value) -> serde_json::Value {
    json!({
        "createdAt": "2026-12-24T01:19:03Z",
        "reason": "failed_checks",
        "beforeCommit": {"statusCheckRollup": {"contexts": {"nodes": checks}}}
    })
}

/// The answers are GitHub's own, but for the two that name no reason and no
/// time and the last two (2026-12-24, PR 107, 34 and 50 of this repository and
/// one that no queue ever held). `beforeCommit` is the commit of the queue, and
/// null when the queue could build none.
#[tokio::test]
async fn the_last_removal_from_the_merge_queue_is_read_for_each_tracked_pr() {
    let removed = |at: &str, reason: &str| LastRemoval::Removed {
        at: at.into(),
        reason: reason.into(),
        failed: Vec::new(),
    };
    let run = |name: &str, conclusion: &str, id: u64| {
        json!({"__typename": "CheckRun", "name": name, "status": "COMPLETED",
            "conclusion": conclusion, "databaseId": id})
    };
    let failed = |name: &str, conclusion, run_id| Check {
        name: name.into(),
        required: false,
        conclusion: Some(conclusion),
        run_id,
    };
    let of_the_queue = json!([
        run("checks", "SUCCESS", 71),
        run("mutants (4/5)", "FAILURE", 72),
        run("mutants (0/1)", "CANCELLED", 73),
        {"__typename": "CheckRun", "name": "still runs", "status": "IN_PROGRESS",
            "conclusion": null, "databaseId": 74},
        {"__typename": "StatusContext", "context": "review", "state": "ERROR"}
    ]);
    let list = |events: serde_json::Value| json!({"timelineItems": {"nodes": events}});
    let at = "2026-12-24T01:19:03Z";
    let answers = [
        (
            list(json!([{"createdAt": at, "reason": "checks_timed_out"}])),
            removed(at, "checks_timed_out"),
        ),
        (list(json!([])), LastRemoval::Never),
        (
            list(json!([{"createdAt": at, "reason": null}])),
            removed(at, ""),
        ),
        (
            list(json!([{"reason": "failed_checks"}])),
            LastRemoval::Unknown,
        ),
        (
            list(json!([{"createdAt": at, "reason": "merge_conflict", "beforeCommit": null}])),
            removed(at, "merge_conflict"),
        ),
        (
            list(json!([removal_with(&of_the_queue)])),
            LastRemoval::Removed {
                at: at.into(),
                reason: "failed_checks".into(),
                failed: vec![
                    failed("mutants (4/5)", Conclusion::Failure, Some(72)),
                    failed("mutants (0/1)", Conclusion::Cancelled, Some(73)),
                    failed("review", Conclusion::Failure, None),
                ],
            },
        ),
        (
            list(json!([removal_with(&json!([{"name": "of no kind"}]))])),
            removed(at, "failed_checks"),
        ),
        (json!({"timelineItems": null}), LastRemoval::Unknown),
        (json!(null), LastRemoval::Unknown),
    ];
    let mut repository = json!({"ref": null, "open": {"nodes": [closed_pr(1).0]}});
    let mut expected = Vec::new();
    for (number, (answer, last_removal)) in (1..).zip(answers) {
        let (node, mut seen) = closed_pr(number);
        seen.last_removal = last_removal;
        repository[format!("t{number}")] = node;
        repository[format!("q{number}")] = answer;
        expected.push(seen);
    }
    let (base, seen) = serve(vec![
        ok(&json!([])),
        ok(&json!({"data": {"repository": repository}})),
    ])
    .await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[1, 2, 3, 4, 5, 6, 7, 8, 9])
        .await
        .unwrap();

    assert_eq!((snapshot.prs, snapshot.unreadable), (expected, vec![]));
    let query = seen.lock().unwrap()[1].clone();
    assert!(
        query.contains(
            "q6: pullRequest(number: 6) { timelineItems(last: 1, itemTypes: \
             [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent \
             { createdAt reason beforeCommit { statusCheckRollup { contexts(first: 100) { nodes { \
             __typename ... on CheckRun { name status conclusion databaseId } \
             ... on StatusContext { context state } } } } } } } } }"
        ),
        "{query}"
    );
    let entry = "mergeQueueEntry { state enqueuedAt headCommit { oid } }";
    assert_eq!(query.matches(entry).count(), 10, "{query}");
}

/// GitHub's schema has both fields as never null, so an error on one takes its
/// whole alias. The PR has another one, and reads.
#[tokio::test]
async fn a_merge_state_or_a_last_removal_that_fails_alone_takes_no_pr_away() {
    let (seven, observed) = closed_pr(7);
    let graphql = json!({
        "data": {"repository": {
            "open": {"nodes": []}, "t7": seven, "m7": null, "q7": null, "ref": null
        }},
        "errors": [
            {"path": ["repository", "m7", "mergeStateStatus"], "message": "a timeout"},
            {"path": ["repository", "q7", "timelineItems"], "message": "a timeout"}
        ]
    });
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap();

    assert_eq!(
        (snapshot.prs, snapshot.unreadable),
        (vec![observed], vec![])
    );
}

/// GitHub answers a query that takes it too long with a 502, or with an error
/// that names no field. The poll then reads everything but the merge states and
/// the last removals.
#[tokio::test]
async fn a_poll_that_fails_is_asked_once_more_without_the_extras() {
    let limits = json!({"errors": [{"type": "RESOURCE_LIMITS_EXCEEDED", "message": "exceeded"}]});
    let timeout = json!({"data": null, "errors": [{"message": "Something went wrong while \
        executing your query. This may be the result of a timeout, or it could be a GitHub bug."}]});
    let failures = [
        (500, vec![], String::new()),
        (502, vec![], "Bad Gateway".to_owned()),
        ok(&limits),
        ok(&timeout),
        ok(&json!({"errors": [{"type": "OTHER", "message": "x"}]})),
        ok(&json!({"data": null})),
    ];
    for failure in failures {
        let (seven, observed) = closed_pr(7);
        let graphql =
            json!({"data": {"repository": {"open": {"nodes": []}, "t7": seven, "ref": null}}});
        let (base, requests) = serve(vec![ok(&json!([])), failure, ok(&graphql)]).await;

        let snapshot = client(&base)
            .observe(&repo(), "master", &[7])
            .await
            .unwrap();

        assert_eq!(
            (snapshot.prs, snapshot.unreadable),
            (vec![observed], vec![])
        );
        let asks = |request: &String| {
            ["mergeStateStatus", "timelineItems"].map(|extra| request.contains(extra))
        };
        let asked: Vec<[bool; 2]> = requests.lock().unwrap().iter().map(asks).collect();
        assert_eq!(asked, [[false; 2], [true; 2], [false; 2]]);
    }
}

/// None of these is about the extras, so the same answer would come again. The
/// limits with status 200 are built from GitHub's documentation: no real one
/// was seen.
#[tokio::test]
async fn a_poll_that_github_refuses_or_limits_is_asked_once() {
    let said = |answer: serde_json::Value| answer.to_string();
    let limit = "You have exceeded a secondary rate limit. Please wait a few minutes.";
    let cases = [
        (401, said(json!({"message": "Bad credentials"})), false),
        (
            403,
            said(json!({"message": "Resource not accessible"})),
            false,
        ),
        (
            200,
            said(json!({"errors": [{"type": "RATE_LIMITED", "message": "x"}]})),
            true,
        ),
        (
            200,
            said(json!({"data": null, "errors": [{"message": limit}]})),
            true,
        ),
        (200, said(json!({"message": limit})), true),
    ];
    for (status, body, is_limit) in cases {
        // A second try would get an answer too.
        let answer = || (status, vec![], body.clone());
        let (base, requests) = serve(vec![ok(&json!([])), answer(), answer()]).await;
        let gh = client(&base);

        let before = wall_clock();
        let error = gh.observe(&repo(), "master", &[7]).await.unwrap_err();
        let after = wall_clock();

        assert_eq!(requests.lock().unwrap().len(), 2, "{body}");
        if let GitHubError::RateLimited { status, until, .. } = error {
            assert!(is_limit, "{body}");
            assert_eq!(status, 200);
            let wait = Span::secs(120);
            assert!(before + wait <= until && until <= after + wait, "{body}");
        } else {
            assert!(!is_limit, "{body}: {error:?}");
        }
    }
}

/// People choose the names in a pull request.
#[tokio::test]
async fn a_name_with_the_words_of_a_limit_is_none() {
    let (mut seven, mut observed) = closed_pr(7);
    seven["baseRefName"] = json!("RATE_LIMITED rate limit");
    observed.base = "RATE_LIMITED rate limit".into();
    let graphql =
        json!({"data": {"repository": {"open": {"nodes": []}, "t7": seven, "ref": null}}});
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap();

    assert_eq!(snapshot.prs, [observed]);
}

/// Nothing was asked for that could have failed the poll.
#[tokio::test]
async fn a_poll_with_no_tracked_pr_that_fails_is_asked_once() {
    let bad_gateway = (502, vec![], "Bad Gateway".to_owned());
    let (base, seen) = serve(vec![ok(&json!([])), bad_gateway]).await;

    let error = client(&base)
        .observe(&repo(), "master", &[])
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 502,
            message: "Bad Gateway".into()
        }
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
}

/// GitHub's answer for a PR it cannot resolve, as read from the real API.
fn not_found(number: u64) -> serde_json::Value {
    json!({"type": "NOT_FOUND", "path": ["repository", format!("t{number}")],
        "locations": [{"line": 1, "column": 101}],
        "message": format!("Could not resolve to a PullRequest with the number of {number}.")})
}

/// One such PR once failed the whole poll, so no PR of the repo was
/// observed and none landed.
#[tokio::test]
async fn a_pr_that_cannot_be_read_is_reported_alone_and_the_others_are_read() {
    let (seven, observed) = closed_pr(7);
    let (five, _) = closed_pr(5);
    let graphql = json!({
        "data": {"repository": {
            "open": {"nodes": []}, "t7": seven, "t9": null, "t5": five, "t6": null, "ref": null}},
        "errors": [
            not_found(9),
            {"path": ["repository", "t5", "commits"], "message": "Something went wrong"},
            {"path": ["repository", "t5", "mergeable"], "message": "and again"},
            {"path": ["repository", "t6"]},
        ]
    });
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7, 9, 5, 6, 3])
        .await
        .unwrap();

    assert_eq!(
        snapshot,
        RepoSnapshot {
            prs: vec![observed],
            unreadable: vec![
                unreadable(
                    9,
                    "Could not resolve to a PullRequest with the number of 9."
                ),
                unreadable(5, "Something went wrong"),
                unreadable(6, r#"{"path":["repository","t6"]}"#),
                unreadable(3, "the answer has no such pull request"),
            ],
            unlisted: vec![],
            branch_runs: vec![],
            required_checks: vec![],
            rate_remaining: u32::MAX,
        }
    );
}

/// The open list read the PR whole, so the failed alias took nothing away.
#[tokio::test]
async fn a_pr_the_open_list_read_is_observed_whatever_its_alias_answered() {
    let (mut seven, mut observed) = closed_pr(7);
    seven["state"] = json!("OPEN");
    observed.state = PrState::Open;
    let graphql = json!({
        "data": {"repository": {"open": {"nodes": [seven]}, "t7": null, "ref": null}},
        "errors": [not_found(7)]
    });
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap();

    assert_eq!(
        (snapshot.prs, snapshot.unreadable),
        (vec![observed], vec![])
    );
}

/// A GraphQL answer refuses the call only when each of its errors does.
#[tokio::test]
async fn graphql_errors_are_a_refusal_when_every_one_of_them_is() {
    let error = |kind: &str| json!({"type": kind, "message": "no"});
    let refusals = [
        error("FORBIDDEN"),
        error("INSUFFICIENT_SCOPES"),
        error("NOT_FOUND"),
        error("UNPROCESSABLE"),
    ];
    let with = |other: serde_json::Value| {
        let mut errors = refusals.to_vec();
        errors.push(other);
        serde_json::Value::from(errors)
    };
    let all = serde_json::Value::from(refusals.to_vec());
    let failed = |errors: &serde_json::Value| GitHubError::Api {
        status: 200,
        message: errors.to_string(),
    };
    let unknown = with(error("SERVICE_UNAVAILABLE"));
    let untyped = with(json!({"message": "Something went wrong"}));
    let rows = [
        (all.clone(), GitHubError::Refused(all.to_string())),
        (unknown.clone(), failed(&unknown)),
        (untyped.clone(), failed(&untyped)),
    ];
    for (errors, expected) in rows {
        let (base, _) = serve(vec![
            node_id("PR_7"),
            ok(&json!({"data": null, "errors": errors})),
        ])
        .await;

        let error = client(&base)
            .disable_auto_merge(&pr_ref(7))
            .await
            .unwrap_err();

        assert_eq!(error, expected);
    }
}

/// GitHub's secondary limits answer 403 with a `Retry-After`, and not always
/// with the words. Read as a refusal, it would count against the effect.
#[tokio::test]
async fn a_403_with_a_retry_after_is_a_rate_limit() {
    let (base, _) = serve(vec![(
        403,
        vec![("retry-after", "30".into())],
        r#"{"message":"You have triggered an abuse detection mechanism"}"#.into(),
    )])
    .await;

    let error = client(&base)
        .find_open_pr(&repo(), "task/T-1", "master", &[])
        .await
        .unwrap_err();

    assert!(
        matches!(
            error,
            GitHubError::RateLimited {
                status: 403,
                retry_after_s: Some(30),
                ..
            }
        ),
        "{error:?}"
    );
}

/// Only an error whose path names the alias of a tracked PR is that PR's
/// alone. Any other leaves the rest of the answer in doubt.
#[tokio::test]
async fn a_graphql_error_that_names_no_tracked_pr_fails_the_whole_poll() {
    let (seven, _) = closed_pr(7);
    let repository = json!({"open": {"nodes": []}, "t7": seven, "t9": null, "ref": null});
    for other in [
        json!({"message": "Something went wrong while executing your query."}),
        json!({"path": ["repository", "ref", "target"], "message": "no ref"}),
        json!({"path": ["repository", "open", "nodes", 0], "message": "no node"}),
        json!({"path": ["repository", "t8"], "message": "an alias nobody asked for"}),
        json!({"path": ["repository", "tracked"], "message": "no alias"}),
    ] {
        let errors = json!([not_found(9), other]);
        let graphql = json!({"data": {"repository": repository}, "errors": errors});
        let (base, _) = serve(vec![ok(&json!([])), ok(&graphql), ok(&graphql)]).await;

        let error = client(&base)
            .observe(&repo(), "master", &[7, 9])
            .await
            .unwrap_err();

        assert_eq!(
            error,
            GitHubError::Api {
                status: 200,
                message: errors.to_string()
            },
            "{other}"
        );
    }
}

/// A repo the token cannot see: every error is a refusal, and one of them
/// names no PR.
#[tokio::test]
async fn a_poll_of_a_repo_github_does_not_find_is_refused() {
    let errors = json!([
        not_found(9),
        {"type": "NOT_FOUND", "path": ["repository"], "message": "no repository"}
    ]);
    let graphql = json!({"data": {"repository": null}, "errors": errors});
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;

    let error = client(&base)
        .observe(&repo(), "master", &[7, 9])
        .await
        .unwrap_err();

    assert_eq!(error, GitHubError::Refused(errors.to_string()));
}

fn no(what: &str) -> GitHubError {
    GitHubError::Api {
        status: 200,
        message: format!("the answer has no {what}"),
    }
}

/// Read as an empty list, such an answer said that the ruleset requires no
/// check, and a head with no check at all was green.
#[tokio::test]
async fn branch_rules_of_another_shape_fail_the_poll() {
    let checks = |list: serde_json::Value| json!([{"type": "required_status_checks", "parameters": {"required_status_checks": list}}]);
    for (rules, what) in [
        (json!({"message": "Moved"}), "list of branch rules"),
        (json!([{"parameters": {}}]), "rule type"),
        (
            json!([{"type": "required_status_checks", "parameters": {}}]),
            "list of required status checks",
        ),
        (
            checks(json!({"context": "ci"})),
            "list of required status checks",
        ),
        (
            checks(json!([{"integration_id": 1}])),
            "status check context",
        ),
    ] {
        let (base, seen) = serve(vec![ok(&rules)]).await;

        let error = client(&base)
            .observe(&repo(), "master", &[])
            .await
            .unwrap_err();

        assert_eq!(error, no(what), "{rules}");
        assert_eq!(seen.lock().unwrap().len(), 1, "no query follows: {rules}");
    }
}

/// Read as "no open PR", such an answer had the core create a second one.
#[tokio::test]
async fn an_open_pr_lookup_of_another_shape_is_an_error() {
    let on_master = json!({"ref": "master", "repo": {"id": 1}});
    for (prs, what) in [
        (json!({"message": "Moved"}), "list of pull requests"),
        (json!([{"number": 7}]), "repository id"),
        (
            json!([{"number": 7, "head": {"repo": {"id": 1}}, "base": on_master}]),
            "head sha",
        ),
        (
            json!([{"head": {"sha": "h1", "repo": {"id": 1}}, "base": on_master}]),
            "number",
        ),
    ] {
        let (base, _) = serve(vec![ok(&prs)]).await;

        assert_eq!(read(&client(&base)).await.unwrap_err(), no(what), "{prs}");
    }
}

/// `errors` that was no array once read as no error at all, so a disarm
/// that GitHub refused was recorded as done.
#[tokio::test]
async fn graphql_errors_of_another_shape_fail_the_call() {
    for (errors, message) in [
        (
            json!({"message": "Something went wrong"}),
            r#"{"message":"Something went wrong"}"#,
        ),
        (json!("Something went wrong"), r#""Something went wrong""#),
        (json!(false), "false"),
    ] {
        let payload = json!({"disablePullRequestAutoMerge": {"clientMutationId": null}});
        let (base, _) = serve(vec![
            node_id("PR_7"),
            ok(&json!({"data": payload, "errors": errors})),
        ])
        .await;

        assert_eq!(
            client(&base)
                .disable_auto_merge(&pr_ref(7))
                .await
                .unwrap_err(),
            GitHubError::Api {
                status: 200,
                message: message.into()
            }
        );
    }
}

/// A call that GitHub answers without the mutation's payload did not
/// happen, whether `data` is null, empty or holds a null payload.
#[tokio::test]
async fn a_mutation_whose_answer_lacks_its_payload_is_an_error() {
    for (data, error) in [
        (json!(null), no("data")),
        (json!({}), no("disablePullRequestAutoMerge")),
        (
            json!({"disablePullRequestAutoMerge": null}),
            no("disablePullRequestAutoMerge"),
        ),
    ] {
        let (base, _) = serve(vec![node_id("PR_7"), ok(&json!({"data": data}))]).await;

        assert_eq!(
            client(&base)
                .disable_auto_merge(&pr_ref(7))
                .await
                .unwrap_err(),
            error,
            "{data}"
        );
    }
    let (base, _) = serve(vec![
        node_id("PR_7"),
        ok(&json!({"data": {}})),
        node_id("PR_7"),
        ok(&json!({"data": {}})),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.enable_auto_merge(&pr_ref(7), "h1").await.unwrap_err(),
        no("enablePullRequestAutoMerge")
    );
    assert_eq!(
        gh.dequeue(&pr_ref(7)).await.unwrap_err(),
        no("dequeuePullRequest")
    );
}

/// An open tracked PR with every field a poll reads, and what it reads.
fn open_pr() -> (serde_json::Value, fc_domain::payload::PrObserved) {
    let (mut node, mut observed) = closed_pr(7);
    node["state"] = json!("OPEN");
    node["autoMergeRequest"] = json!({"enabledAt": "2026-12-20T00:00:00Z"});
    node["mergeQueueEntry"] = json!({"state": "AWAITING_CHECKS",
        "enqueuedAt": "2026-12-25T12:55:20Z", "headCommit": {"oid": "q7"}});
    node["mergeCommit"] = json!({"oid": "m7"});
    observed.state = PrState::Open;
    observed.auto_merge = true;
    observed.queue_entry = Some(QueueEntry {
        state: "AWAITING_CHECKS".into(),
        enqueued_at: Some("2026-12-25T12:55:20Z".into()),
        commit_sha: Some("q7".into()),
    });
    observed.merge_commit_sha = Some("m7".into());
    (node, observed)
}

/// What one poll that tracks PR 7 reads when GitHub answers `node` for it.
async fn poll_of(node: &serde_json::Value) -> RepoSnapshot {
    let graphql = json!({"data": {"repository": {"open": {"nodes": []}, "t7": node, "ref": null}}});
    let (base, _) = serve(vec![ok(&json!([])), ok(&graphql)]).await;
    client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap()
}

/// The `commits` of a PR whose head commit is `commit`.
fn commit(commit: &serde_json::Value) -> serde_json::Value {
    json!({"nodes": [{"commit": commit}]})
}

/// The `commits` of a PR whose head commit has the status rollup `rollup`.
fn rollup(rollup: &serde_json::Value) -> serde_json::Value {
    commit(&json!({"statusCheckRollup": rollup}))
}

/// The `commits` of a PR whose head commit reports `contexts`.
fn contexts(contexts: &serde_json::Value) -> serde_json::Value {
    rollup(&json!({"contexts": {"nodes": contexts}}))
}

/// GitHub documents a null rollup for a commit no check reported on. It is
/// the one shape without contexts that reads, as a PR with no check.
#[tokio::test]
async fn a_head_commit_with_a_null_status_rollup_has_no_check() {
    let (mut node, observed) = open_pr();
    node["commits"] = rollup(&json!(null));

    let snapshot = poll_of(&node).await;

    assert_eq!(
        (snapshot.prs, snapshot.unreadable),
        (vec![observed], vec![])
    );
}

/// A check of a kind the core did not know, or a null in the list of
/// checks, made the whole PR unreadable. The disarm reads through the same
/// parser, so it failed for as long as that check was there. Both are left
/// out, and the checks the core knows are read.
#[tokio::test]
async fn a_null_check_and_a_check_of_an_unknown_kind_are_left_out() {
    let (mut node, mut observed) = open_pr();
    node["commits"] = contexts(&json!([
        null,
        {"__typename": "DeploymentGate", "name": "gates", "conclusion": "SUCCESS"},
        {"__typename": "CheckRun", "name": "gates", "status": "IN_PROGRESS",
         "conclusion": null, "databaseId": 5},
        {"__typename": "StatusContext", "context": "review", "state": "SUCCESS"},
    ]));
    let check = |name: &str, conclusion, run_id| Check {
        name: name.into(),
        required: false,
        conclusion,
        run_id,
    };
    observed.checks = vec![
        check("gates", None, Some(5)),
        check("review", Some(Conclusion::Success), None),
    ];

    let snapshot = poll_of(&node).await;

    assert_eq!(
        (snapshot.prs, snapshot.unreadable),
        (vec![observed], vec![])
    );
}

/// A missing field once read as its default: no `autoMergeRequest` was
/// auto-merge off, no `isDraft` was no draft, and an unknown state was open.
/// A status rollup of another shape read as no check, and a context with no
/// name was left out.
#[tokio::test]
async fn a_tracked_pr_of_another_shape_is_unreadable_and_takes_no_default() {
    let (whole, observed) = open_pr();
    let without = |field: &str| {
        let mut node = whole.clone();
        node.as_object_mut().unwrap().remove(field);
        node
    };
    let with = |field: &str, value: serde_json::Value| {
        let mut node = whole.clone();
        node[field] = value;
        node
    };

    assert_eq!(poll_of(&whole).await.prs, vec![observed]);
    for node in [
        without("state"),
        with("state", json!("LOCKED")),
        without("isDraft"),
        with("isDraft", json!("no")),
        without("autoMergeRequest"),
        without("mergeQueueEntry"),
        with("mergeQueueEntry", json!({})),
        with(
            "mergeQueueEntry",
            json!({"enqueuedAt": "2026-12-25T12:55:20Z", "headCommit": null}),
        ),
        with(
            "mergeQueueEntry",
            json!({"state": "QUEUED", "enqueuedAt": "2026-12-25T12:55:20Z"}),
        ),
        with(
            "mergeQueueEntry",
            json!({"state": "QUEUED", "headCommit": null}),
        ),
        with(
            "mergeQueueEntry",
            json!({"state": "QUEUED", "enqueuedAt": "2026-12-25T12:55:20Z", "headCommit": {}}),
        ),
        without("mergeCommit"),
        without("changedFiles"),
        with("changedFiles", json!("7")),
        with("mergeCommit", json!({})),
        without("commits"),
        with("commits", json!({"nodes": null})),
        with("commits", commit(&json!({}))),
        with("commits", rollup(&json!({}))),
        with("commits", rollup(&json!({"contexts": {"nodes": null}}))),
        with(
            "commits",
            contexts(&json!([{"name": "ci", "status": "COMPLETED"}])),
        ),
        with("commits", contexts(&json!([{"__typename": "CheckRun"}]))),
        with("commits", contexts(&json!([7]))),
        with(
            "commits",
            contexts(&json!([{"__typename": "StatusContext", "state": "SUCCESS"}])),
        ),
    ] {
        let snapshot = poll_of(&node).await;

        assert_eq!(
            (snapshot.prs, snapshot.unreadable),
            (
                vec![],
                vec![unreadable(
                    7,
                    "the answer's pull request is not of the shape the core reads"
                )]
            ),
            "{node}"
        );
    }
}

#[tokio::test]
async fn a_poll_with_no_repository_or_no_list_of_open_prs_fails() {
    for (data, what) in [
        (json!({"repository": null}), "repository"),
        (json!({"repository": []}), "repository"),
        (json!({"repository": {"ref": null}}), "list of open PRs"),
        (
            json!({"repository": {"open": {"nodes": null}, "ref": null}}),
            "list of open PRs",
        ),
    ] {
        let answer = ok(&json!({"data": data}));
        let (base, _) = serve(vec![ok(&json!([])), answer.clone(), answer]).await;

        let error = client(&base)
            .observe(&repo(), "master", &[7])
            .await
            .unwrap_err();

        assert_eq!(error, no(what), "{data}");
    }
}

/// Read as "no ruleset yet" the list had the factory create a second one,
/// and a ruleset read as "no rules" was written back without the rules the
/// factory does not own.
#[tokio::test]
async fn settings_answers_of_another_shape_fail_before_any_write() {
    let listed = ok(&json!([{"name": "factory", "id": 7}]));
    for (answers, what) in [
        (vec![ok(&json!({"message": "Moved"}))], "list of rulesets"),
        (vec![ok(&json!([{"name": "factory"}]))], "ruleset id"),
        (vec![listed, ok(&json!({"id": 7}))], "ruleset rules"),
    ] {
        let (base, seen) = serve(answers).await;

        let error = client(&base)
            .apply_settings(&repo(), "master", &["gates".into()])
            .await
            .unwrap_err();

        assert_eq!(error, no(what));
        let seen = seen.lock().unwrap();
        assert!(
            request_lines(&seen)
                .iter()
                .all(|line| line.starts_with("GET ")),
            "{seen:?}"
        );
    }
}

#[tokio::test]
async fn a_settings_read_back_without_the_branch_deletion_flag_is_an_error() {
    let mut answers = vec![
        ok(&json!([{"name": "factory", "id": 7}])),
        ok(&json!({"id": 7, "rules": factory_rules(&["gates"])})),
    ];
    answers.extend(read_back(&["gates"]));
    answers.pop();
    answers.push(ok(&json!({"name": "factory-core"})));
    let (base, _) = serve(answers).await;

    let error = client(&base)
        .apply_settings(&repo(), "master", &["gates".into()])
        .await
        .unwrap_err();

    assert_eq!(error, no("delete_branch_on_merge"));
}

/// Open PR `number` as a poll answers it, with `count` changed files.
fn changing(number: u64, count: u64) -> serde_json::Value {
    let (mut node, _) = closed_pr(number);
    node["state"] = json!("OPEN");
    node["changedFiles"] = json!(count);
    node
}

/// What a poll reads of the PR of [`changing`] when its files are `paths`,
/// or are unknown.
fn changed(number: u64, paths: Option<&[&str]>) -> fc_domain::payload::PrObserved {
    let (_, observed) = closed_pr(number);
    fc_domain::payload::PrObserved {
        state: PrState::Open,
        changed_files: paths.map(|paths| paths.iter().map(|path| (*path).to_owned()).collect()),
        ..observed
    }
}

/// The two answers every poll starts with: the branch rules, and the query
/// that reads each of `nodes` as a tracked PR.
fn poll_answers(nodes: &[serde_json::Value]) -> Vec<Answer> {
    let mut repository = json!({"open": {"nodes": []}, "ref": null});
    for node in nodes {
        repository[format!("t{}", node["number"])] = node.clone();
    }
    vec![
        ok(&json!([])),
        ok(&json!({"data": {"repository": repository}})),
    ]
}

/// One page of the files of a PR, each of them modified.
fn page<S: serde::Serialize>(paths: &[S]) -> Answer {
    let files: Vec<_> = paths
        .iter()
        .map(|path| json!({"filename": path, "status": "modified"}))
        .collect();
    ok(&json!(files))
}

/// The answer to the check after the last page: PR `number` is at `head`.
fn head_of(number: u64, head: &str) -> Answer {
    let node = json!({"headRefOid": head, "state": "OPEN", "autoMergeRequest": null,
        "mergeQueueEntry": null, "mergeCommit": null});
    ok(&json!({"data": {"repository": {format!("t{number}"): node}}}))
}

/// `f000`, `f001` and so on.
fn numbered(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("f{n:03}")).collect()
}

/// One poll that tracks `tracked`, of a GitHub that gives `answers`. Every
/// PR reads. Returns the PRs, those whose changed files were asked for in
/// vain, and the number of calls the poll made.
async fn poll_with(
    answers: Vec<Answer>,
    tracked: &[u64],
) -> (
    Vec<fc_domain::payload::PrObserved>,
    Vec<(u64, String)>,
    usize,
) {
    let (base, seen) = serve(answers).await;
    let snapshot = client(&base)
        .observe(&repo(), "master", tracked)
        .await
        .unwrap();
    assert_eq!(snapshot.unreadable, vec![]);
    let calls = seen.lock().unwrap().len();
    (snapshot.prs, snapshot.unlisted, calls)
}

#[tokio::test]
async fn the_changed_files_are_the_same_sorted_list_whatever_githubs_order() {
    for order in [["b.rs", "a.rs"], ["a.rs", "b.rs"]] {
        let mut answers = poll_answers(&[changing(7, 2)]);
        answers.push(page(&order));
        answers.push(head_of(7, "h7"));

        assert_eq!(
            poll_with(answers, &[7]).await,
            (vec![changed(7, Some(&["a.rs", "b.rs"]))], vec![], 4),
            "{order:?}"
        );
    }
}

#[tokio::test]
async fn every_page_of_the_changed_files_is_read() {
    let paths = numbered(101);
    let mut answers = poll_answers(&[changing(7, 101)]);
    answers.push(page(&paths[..100]));
    answers.push(page(&paths[100..]));
    answers.push(head_of(7, "h7"));
    let (base, seen) = serve(answers).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap();

    assert_eq!(snapshot.prs[0].changed_files, Some(paths));
    let seen = seen.lock().unwrap();
    assert_eq!(
        request_lines(&seen[2..]),
        [
            "GET /repos/PuddleHQ/factory-core/pulls/7/files?per_page=100&page=1 HTTP/1.1",
            "GET /repos/PuddleHQ/factory-core/pulls/7/files?per_page=100&page=2 HTTP/1.1",
            "POST /graphql HTTP/1.1",
        ]
    );
}

/// A row that edits the old path of a renamed file overlaps with the PR.
/// GitHub counts a renamed file once. Two files that change places give each
/// path twice.
#[tokio::test]
async fn the_old_path_of_a_renamed_file_is_one_of_the_changed_files() {
    let renamed = |from: &str, to: &str| json!({"filename": to, "previous_filename": from, "status": "renamed"});
    let mut answers = poll_answers(&[changing(7, 4)]);
    answers.push(ok(&json!([
        renamed("old/z.rs", "new/z.rs"),
        renamed("a.rs", "b.rs"),
        renamed("b.rs", "a.rs"),
        {"filename": "gone.rs", "status": "removed"},
    ])));
    answers.push(head_of(7, "h7"));

    assert_eq!(
        poll_with(answers, &[7]).await,
        (
            vec![changed(
                7,
                Some(&["a.rs", "b.rs", "gone.rs", "new/z.rs", "old/z.rs"])
            )],
            vec![],
            4
        )
    );
}

/// A page holds the text of the diff, so the client does not keep it for a
/// conditional read.
#[tokio::test]
async fn a_page_of_changed_files_is_not_kept_after_it_was_read() {
    let mut answers = Vec::new();
    for _ in 0..2 {
        answers.extend(poll_answers(&[changing(7, 1)]));
        let (status, _, body) = page(&["a.rs"]);
        answers.push((status, vec![("etag", "\"v1\"".into())], body));
        answers.push(head_of(7, "h7"));
    }
    let (base, seen) = serve(answers).await;
    let gh = client(&base);

    for _ in 0..2 {
        gh.observe(&repo(), "master", &[7]).await.unwrap();
    }

    let seen = seen.lock().unwrap();
    let second = &seen[6];
    assert!(second.contains("/files?"), "{second}");
    assert!(!second.contains("if-none-match"), "{second}");
}

#[tokio::test]
async fn a_list_ends_with_a_page_that_is_not_full() {
    let paths = numbered(100);
    let mut answers = poll_answers(&[changing(7, 100)]);
    answers.push(page(&paths));
    answers.push(page::<&str>(&[]));
    answers.push(head_of(7, "h7"));

    let (prs, unlisted, calls) = poll_with(answers, &[7]).await;

    assert_eq!((unlisted, calls), (vec![], 5));
    assert_eq!(prs[0].changed_files, Some(paths));
}

/// A partial list would let an overlapping row launch, so it is an unknown
/// one. Every other fact of the PR is read (F6-J22).
#[tokio::test]
async fn a_list_of_changed_files_that_is_not_whole_is_unknown_and_the_pr_reads() {
    let first = || page(&numbered(100));
    let no = |what: &str| format!("GitHub answered 200: the answer has no {what}");
    for (count, answers_for_7, reason) in [
        (
            101,
            vec![first(), (502, vec![], "Bad Gateway".into())],
            "GitHub answered 502: Bad Gateway".to_owned(),
        ),
        // The head check fails, or finds a push between two reads.
        (
            1,
            vec![page(&["a.rs"]), (502, vec![], "Bad Gateway".into())],
            "GitHub answered 502: Bad Gateway".to_owned(),
        ),
        (
            1,
            vec![page(&["a.rs"]), head_of(7, "h8")],
            "the head moved while they were read".to_owned(),
        ),
        // The number of files is not the one GitHub gives for the PR.
        (
            2,
            vec![page(&["a.rs"]), head_of(7, "h7")],
            "GitHub lists 1 of 2".to_owned(),
        ),
        (
            1,
            vec![page(&["a.rs", "b.rs"]), head_of(7, "h7")],
            "GitHub lists 2 of 1".to_owned(),
        ),
        (
            1,
            vec![ok(&json!({"message": "Moved"}))],
            no("list of changed files"),
        ),
        (1, vec![ok(&json!([null]))], no("path of a changed file")),
        (
            1,
            vec![ok(&json!([{"filename": "a.rs", "status": "renamed"}]))],
            no("old path of a renamed file"),
        ),
    ] {
        let mut answers = poll_answers(&[changing(7, count), changing(9, 1)]);
        answers.extend(answers_for_7);
        answers.push(page(&["c.rs"]));
        answers.push(head_of(9, "h9"));
        let calls = answers.len();

        assert_eq!(
            poll_with(answers, &[7, 9]).await,
            (
                vec![changed(7, None), changed(9, Some(&["c.rs"]))],
                vec![(7, reason.clone())],
                calls
            ),
            "{reason}"
        );
    }
}

/// The push that takes an armed PR over the number of files GitHub lists is
/// read with all that the disarm needs to know.
#[tokio::test]
async fn an_armed_pr_with_more_files_than_github_lists_reads_with_its_other_facts() {
    let (mut node, observed) = open_pr();
    node["changedFiles"] = json!(3_001);

    let (prs, unlisted, _) = poll_with(poll_answers(&[node]), &[7]).await;

    assert!(observed.auto_merge);
    assert_eq!(
        prs,
        [fc_domain::payload::PrObserved {
            changed_files: None,
            ..observed
        }]
    );
    assert_eq!(
        unlisted,
        [(
            7,
            "GitHub lists 3000 files at most, and the PR changes 3001".to_owned()
        )]
    );
}

/// The other facts of a poll wait for the lists, and one of them may be a
/// push that the core has to answer. Two lists that never come cost the
/// poll thirty seconds together.
#[tokio::test]
async fn a_poll_waits_thirty_seconds_at_most_for_all_lists_of_changed_files() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (got_request, request) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        for (_, _, body) in poll_answers(&[changing(7, 1), changing(9, 1)]) {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            // The client sends a request of this size in one write or two:
            // the answer needs no more than its first bytes.
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            let head = format!(
                "HTTP/1.1 200 X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
            // Reads what is left, so that the close resets nothing.
            while socket.read(&mut buf).await.unwrap_or(0) > 0 {}
        }
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.read_u8().await.unwrap();
        got_request.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let gh = client(&base);
    let poll = tokio::spawn(async move { gh.observe(&repo(), "master", &[7, 9]).await });
    request.await.unwrap();
    let started = tokio::time::Instant::now();
    // From here only a timer of the client can end the poll.
    tokio::time::pause();

    let snapshot = poll.await.unwrap().unwrap();

    // A timer fires up to a millisecond after its time, so whole seconds.
    let waited = started.elapsed().as_secs();
    assert!(waited <= 30, "{waited}");
    assert_eq!(snapshot.prs, [changed(7, None), changed(9, None)]);
    let unlisted: Vec<u64> = snapshot.unlisted.iter().map(|(pr, _)| *pr).collect();
    assert_eq!(unlisted, [7, 9]);
}

/// A PR that changes more files than GitHub lists has no whole list, however
/// often the core asks: it asks for none, and says so once per head.
#[tokio::test]
async fn a_list_that_github_cannot_give_is_not_asked_for() {
    let mut pushed = changing(7, 3_001);
    pushed["headRefOid"] = json!("h8");
    let polls = [
        changing(7, 3_001),
        changing(7, 3_001),
        pushed.clone(),
        pushed,
    ];

    let (read, reasons, asked) = polls_of_pr_7(polls.map(|node| (node, vec![]))).await;

    let too_many = || vec!["GitHub lists 3000 files at most, and the PR changes 3001".to_owned()];
    assert_eq!(read, [None, None, None, None]);
    assert_eq!(reasons, [too_many(), vec![], too_many(), vec![]]);
    assert_eq!(asked, [NOTHING; 4]);
}

/// The list is one of a head against a base: while neither changes, nor the
/// number of files, it is read until two polls had it whole, and never
/// again. The second list is the one that stays.
#[tokio::test]
async fn the_changed_files_are_read_twice_per_head_base_and_count() {
    let with = |field: &str, value: serde_json::Value| {
        let mut node = changing(7, 1);
        node[field] = value;
        node
    };
    let list = |head: &str, paths: &[&str]| vec![page(paths), head_of(7, head)];
    let polls = [
        (changing(7, 1), vec![(502, vec![], String::new())]),
        (changing(7, 1), list("h7", &["a"])),
        (changing(7, 1), list("h7", &["a"])),
        (changing(7, 1), vec![]),
        // The head moved, and its list only by the next poll.
        (with("headRefOid", json!("h8")), list("h8", &["a"])),
        (with("headRefOid", json!("h8")), list("h8", &["b"])),
        (with("headRefOid", json!("h8")), vec![]),
        (with("baseRefName", json!("next")), list("h7", &["c"])),
        (with("baseRefName", json!("next")), list("h7", &["c"])),
        (with("baseRefName", json!("next")), vec![]),
        (changing(7, 2), list("h7", &["d", "e"])),
        (changing(7, 2), list("h7", &["d", "e"])),
        (changing(7, 2), vec![]),
    ];

    let (read, _, _) = polls_of_pr_7(polls).await;

    let expected = [
        None,
        Some("a"),
        Some("a"),
        Some("a"),
        Some("a"),
        Some("b"),
        Some("b"),
        Some("c"),
        Some("c"),
        Some("c"),
        Some("d e"),
        Some("d e"),
        Some("d e"),
    ];
    assert_eq!(read, expected.map(|paths| paths.map(str::to_owned)));
}

/// What a poll asks for when it asks for nothing of the changed files.
const NOTHING: &[&str] = &[];

/// Polls that track PR 7 of one client, each of a GitHub that gives the poll
/// `node` for the PR and then `answers`. Every answer is asked for. Returns
/// what each poll reads of the changed files, why it did not read them all,
/// and what it asked for: the number of a page, or the head.
async fn polls_of_pr_7(
    polls: impl IntoIterator<Item = (serde_json::Value, Vec<Answer>)>,
) -> (Vec<Option<String>>, Vec<Vec<String>>, Vec<Vec<String>>) {
    let mut answers = Vec::new();
    let mut calls = Vec::new();
    for (node, of_files) in polls {
        answers.extend(poll_answers(&[node]));
        answers.extend(of_files);
        calls.push(answers.len());
    }
    let (base, seen) = serve(answers).await;
    let gh = client(&base);
    let (mut read, mut reasons, mut asked) = (Vec::new(), Vec::new(), Vec::new());
    for calls in calls {
        let before = seen.lock().unwrap().len();
        let snapshot = gh.observe(&repo(), "master", &[7]).await.unwrap();
        let files = snapshot.prs[0].changed_files.as_ref();
        read.push(files.map(|paths| paths.join(" ")));
        reasons.push(snapshot.unlisted.into_iter().map(|(_, why)| why).collect());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), calls, "the calls up to this poll");
        asked.push(
            request_lines(&seen[before + 2..])
                .iter()
                .map(|line| {
                    asked_page(line).map_or_else(|| "head".to_owned(), |(_, page)| page.to_string())
                })
                .collect(),
        );
    }
    (read, reasons, asked)
}

/// The PR and the page that a request line asks the changed files of.
fn asked_page(line: &str) -> Option<(u64, u64)> {
    let (pull, page) = line
        .strip_prefix("GET /repos/PuddleHQ/factory-core/pulls/")?
        .strip_suffix(" HTTP/1.1")?
        .split_once("/files?per_page=100&page=")?;
    Some((pull.parse().unwrap(), page.parse().unwrap()))
}

/// A read that a poll did not end goes on at the page it came to, in the
/// first read and in the second. A list that is known stays known while the
/// second read fails.
#[tokio::test]
async fn a_read_that_did_not_end_goes_on_where_it_stopped() {
    let paths = numbered(101);
    let first = || page(&paths[..100]);
    let last = || page(&paths[100..]);
    let head = || head_of(7, "h7");
    let failed = || (502, vec![], "Bad Gateway".to_owned());
    let polls = [
        vec![first(), failed()],
        vec![last(), failed()],
        // The second failure in a row: the next poll does not ask.
        vec![],
        vec![head()],
        vec![first(), failed()],
        vec![last(), head()],
        vec![],
    ];

    let (read, reasons, asked) =
        polls_of_pr_7(polls.map(|answers| (changing(7, 101), answers))).await;

    let whole = Some(paths.join(" "));
    assert_eq!(
        read,
        [
            None,
            None,
            None,
            whole.clone(),
            whole.clone(),
            whole.clone(),
            whole
        ]
    );
    let bad_gateway = || vec!["GitHub answered 502: Bad Gateway".to_owned()];
    assert_eq!(
        reasons,
        [
            bad_gateway(),
            bad_gateway(),
            vec![],
            vec![],
            bad_gateway(),
            vec![],
            vec![]
        ]
    );
    let expected: [&[&str]; 7] = [
        &["1", "2"],
        &["2", "head"],
        NOTHING,
        &["head"],
        &["1", "2"],
        &["2", "head"],
        NOTHING,
    ];
    assert_eq!(asked, expected);
}

/// The pages of one read are of one head, base and number of files.
#[tokio::test]
async fn a_read_starts_again_when_the_head_the_base_or_the_count_changed() {
    let failed = || (502, vec![], String::new());
    let mut head = changing(7, 101);
    head["headRefOid"] = json!("h8");
    let mut base = changing(7, 101);
    base["baseRefName"] = json!("next");
    for (node, sha, count) in [
        (head, "h8", 101),
        (base, "h7", 101),
        (changing(7, 102), "h7", 102),
    ] {
        let paths = numbered(count);
        let polls = [
            (changing(7, 101), vec![page(&numbered(100)), failed()]),
            (
                node.clone(),
                vec![page(&paths[..100]), page(&paths[100..]), head_of(7, sha)],
            ),
        ];

        let (read, _, asked) = polls_of_pr_7(polls).await;

        assert_eq!(read, [None, Some(paths.join(" "))], "{node}");
        let expected: [&[&str]; 2] = [&["1", "2"], &["1", "2", "head"]];
        assert_eq!(asked, expected, "{node}");
    }
}

/// Pages that do not make one list are dropped. When the diff changes
/// between two pages, a file can come twice in place of another one: the
/// number of entries is then right, and the list is not.
#[tokio::test]
async fn pages_that_do_not_fit_together_are_read_again_from_the_first() {
    let paths = numbered(150);
    for (second, head, reason) in [
        (&paths[50..100], "h7", "GitHub lists 100 of 150"),
        (&paths[100..149], "h7", "GitHub lists 149 of 150"),
        (&paths[100..], "h8", "the head moved while they were read"),
    ] {
        let polls = [(second, head), (&paths[100..], "h7")].map(|(second, head)| {
            let answers = vec![page(&paths[..100]), page(second), head_of(7, head)];
            (changing(7, 150), answers)
        });

        let (read, reasons, asked) = polls_of_pr_7(polls).await;

        assert_eq!(read, [None, Some(paths.join(" "))], "{reason}");
        assert_eq!(reasons, [vec![reason.to_owned()], vec![]]);
        assert_eq!(asked, [["1", "2", "head"]; 2], "{reason}");
    }
}

/// A file that changed its type, such as from a symlink, counts once and is
/// two entries: one removed and one added. The second one can be the first
/// of the next page.
#[tokio::test]
async fn a_file_that_changed_its_type_is_one_changed_file() {
    let paths = numbered(100);
    let mut twice = paths.clone();
    twice.push("f099".into());

    let (read, reasons, _) = polls_of_pr_7([(
        changing(7, 100),
        vec![page(&twice[..100]), page(&twice[100..]), head_of(7, "h7")],
    )])
    .await;

    assert_eq!(read, [Some(paths.join(" "))]);
    assert_eq!(reasons, [NOTHING]);
}

/// A list that never fits costs a REST call per page each time. The reader
/// asks ever less often for it, and at once for the list of another head.
#[tokio::test]
async fn a_list_that_never_completes_is_asked_for_ever_less_often() {
    let mut pushed = changing(7, 2);
    pushed["headRefOid"] = json!("h8");
    let tries = [0, 1, 3, 7, 15, 31, 63, 95];
    let mut polls: Vec<_> = (0..100)
        .map(|poll| {
            let answers = if tries.contains(&poll) {
                vec![page(&["a"]), head_of(7, "h7")]
            } else {
                vec![]
            };
            (changing(7, 2), answers)
        })
        .collect();
    polls.push((pushed, vec![page(&["a", "b"]), head_of(7, "h8")]));

    let (read, _, _) = polls_of_pr_7(polls).await;

    let known: Vec<usize> = (0..read.len()).filter(|n| read[*n].is_some()).collect();
    assert_eq!(known, [100]);
}

/// The headers of an answer that used up the hourly budget `resource`.
fn used_up(resource: &str) -> Vec<(&'static str, String)> {
    vec![
        ("x-ratelimit-remaining", "0".into()),
        ("x-ratelimit-reset", "4102444800".into()), // 2100-01-01
        ("x-ratelimit-resource", resource.into()),
    ]
}

const USED_UP: &str = r#"{"message":"API rate limit exceeded"}"#;

/// REST and GraphQL have a budget each. The files are a REST read, and a
/// used-up REST budget once held back every call, the disarm too, for as
/// long as an hour. The polls go on with the rules they read last, and see
/// the next push.
#[tokio::test]
async fn a_used_up_rest_budget_holds_back_no_disarm_and_no_poll() {
    let left = |answer: Answer, left: &str| {
        let headers = vec![("x-ratelimit-remaining", left.to_owned())];
        (answer.0, headers, answer.2)
    };
    let requires_ci = json!([{"type": "required_status_checks",
        "parameters": {"required_status_checks": [{"context": "ci"}]}}]);
    let checked = |head: &str| {
        let mut node = changing(7, 1);
        node["headRefOid"] = json!(head);
        node["commits"] = contexts(
            &json!([{"__typename": "StatusContext", "context": "ci", "state": "SUCCESS"}]),
        );
        left(poll_answers(&[node]).remove(1), "4900")
    };
    let (base, seen) = serve(vec![
        (
            200,
            vec![("etag", "\"v1\"".into())],
            requires_ci.to_string(),
        ),
        checked("h7"),
        (403, used_up("core"), USED_UP.into()),
        node_id("PR_7"),
        ok(&json!({"data": {"disablePullRequestAutoMerge": {"clientMutationId": null}}})),
        checked("h8"),
    ])
    .await;
    let gh = client(&base);

    let first = gh.observe(&repo(), "master", &[7]).await.unwrap();
    gh.disable_auto_merge(&pr_ref(7)).await.unwrap();
    let second = gh.observe(&repo(), "master", &[7]).await.unwrap();

    let facts = |snapshot: &RepoSnapshot| {
        let seen = &snapshot.prs[0];
        (
            seen.head_sha.clone(),
            seen.checks[0].required,
            snapshot.required_checks.clone(),
            seen.changed_files.clone(),
            snapshot.rate_remaining,
        )
    };
    let ci = vec!["ci".to_owned()];
    assert_eq!(facts(&first), ("h7".into(), true, ci.clone(), None, 4_900));
    assert_eq!(facts(&second), ("h8".into(), true, ci, None, 4_900));
    assert_eq!(
        request_lines(&seen.lock().unwrap())[2..],
        [
            "GET /repos/PuddleHQ/factory-core/pulls/7/files?per_page=100&page=1 HTTP/1.1",
            "POST /graphql HTTP/1.1",
            "POST /graphql HTTP/1.1",
            "POST /graphql HTTP/1.1",
        ]
    );
    assert_eq!(
        read(&gh).await.unwrap_err(),
        GitHubError::RateLimited {
            status: 429,
            retry_after_s: None,
            until: Timestamp(4_102_444_800_000),
        }
    );
}

/// With no rules read yet, a poll cannot say which checks are required, and
/// it takes no default for them.
#[tokio::test]
async fn a_poll_with_a_used_up_rest_budget_and_no_rules_yet_is_rate_limited() {
    let (base, _) = serve(vec![(403, used_up("core"), USED_UP.into())]).await;

    let error = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::RateLimited {
            status: 403,
            retry_after_s: None,
            until: Timestamp(4_102_444_800_000),
        }
    );
}

/// GitHub gives 100 rules in one answer at most. Read as the whole list, the
/// first page of a longer one left out the checks of the second, and the core
/// would have held them for not required (F6-J66).
#[tokio::test]
async fn the_rules_of_every_page_are_read() {
    let requires = |check: &str| {
        json!({"type": "required_status_checks",
            "parameters": {"required_status_checks": [{"context": check}]}})
    };
    let mut first = vec![json!({"type": "deletion"}); 99];
    first.push(requires("ci"));
    let mut answers = vec![ok(&json!(first)), ok(&json!([requires("review")]))];
    answers.push(poll_answers(&[]).remove(1));
    let (base, seen) = serve(answers).await;

    let snapshot = client(&base).observe(&repo(), "master", &[]).await.unwrap();

    assert_eq!(snapshot.required_checks, ["ci", "review"]);
    assert_eq!(
        request_lines(&seen.lock().unwrap()),
        [
            "GET /repos/PuddleHQ/factory-core/rules/branches/master?per_page=100&page=1 HTTP/1.1",
            "GET /repos/PuddleHQ/factory-core/rules/branches/master?per_page=100&page=2 HTTP/1.1",
            "POST /graphql HTTP/1.1",
        ]
    );
}

/// A poll goes on with the rules that it read last. The read-back of the
/// settings does not: it says what is in force now, or it fails.
#[tokio::test]
async fn a_rate_limited_read_back_of_the_settings_takes_no_rules_of_an_earlier_read() {
    let requires_ci = json!([{"type": "required_status_checks",
        "parameters": {"required_status_checks": [{"context": "ci"}]}}]);
    let mut answers = vec![(
        200,
        vec![("etag", "\"v1\"".into())],
        requires_ci.to_string(),
    )];
    answers.push(poll_answers(&[]).remove(1));
    answers.extend([
        ok(&json!([{"name": "factory", "id": 7}])),
        ok(&json!({"id": 7, "rules": factory_rules(&["ci", "review"])})),
        ok(&json!({})),
        (403, used_up("core"), USED_UP.into()),
    ]);
    let (base, _) = serve(answers).await;
    let gh = client(&base);
    gh.observe(&repo(), "master", &[]).await.unwrap();

    let error = gh
        .apply_settings(&repo(), "master", &["ci".into(), "review".into()])
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::RateLimited {
            status: 403,
            retry_after_s: None,
            until: Timestamp(4_102_444_800_000),
        }
    );
}

const BRANCH_SHA: &str = "1111111111111111111111111111111111111111";

/// The node ids of the repo of the tests and of a fork of it.
const OWN: &str = "R_own";
const FORK: &str = "R_fork";

/// The answer to `branch_head`, with `found` as the branch.
fn branch_answer(found: &serde_json::Value) -> Answer {
    ok(&json!({"data": {"repository": {"id": OWN, "ref": found}}}))
}

/// A branch at `BRANCH_SHA` with `lacks` commits that the base lacks, and
/// merged pull requests with these heads and bases, in these repos.
fn branch_with(lacks: u32, merged: &[(&str, &str, &str)]) -> serde_json::Value {
    let nodes: Vec<_> = merged
        .iter()
        .map(|(head, base, repo)| {
            json!({"headRefOid": head, "baseRefName": base, "repository": {"id": repo}})
        })
        .collect();
    json!({"target": {"oid": BRANCH_SHA}, "compare": {"behindBy": lacks},
        "associatedPullRequests": {"nodes": nodes}})
}

/// F5-J83. GitHub names the commits that the base lacks from the side of the
/// branch: the base is behind it. A squash leaves them off the base for good.
/// Anybody can merge the branch into a fork, and that says nothing of the base.
#[tokio::test]
async fn a_branch_holds_work_that_no_pull_request_merged() {
    let rows = [
        (json!(null), None),
        (branch_with(0, &[]), Some(false)),
        (branch_with(1, &[]), Some(true)),
        (branch_with(2, &[(BRANCH_SHA, "master", OWN)]), Some(false)),
        (branch_with(2, &[(BRANCH_SHA, "release", OWN)]), Some(true)),
        (branch_with(2, &[("2222", "master", OWN)]), Some(true)),
        (branch_with(2, &[(BRANCH_SHA, "master", FORK)]), Some(true)),
        (
            branch_with(2, &[("2222", "master", OWN), (BRANCH_SHA, "master", OWN)]),
            Some(false),
        ),
    ];
    let answers = rows.iter().map(|(found, _)| branch_answer(found)).collect();
    let (base, seen) = serve(answers).await;
    let gh = client(&base);
    for (found, unmerged) in rows {
        let head = gh.branch_head(&repo(), "task/T-1", "master").await;
        let expected = unmerged.map(|unmerged| BranchHead {
            sha: BRANCH_SHA.into(),
            unmerged,
        });
        assert_eq!(head, Ok(expected), "{found}");
    }
    let first = seen.lock().unwrap()[0].clone();
    let body: serde_json::Value =
        serde_json::from_str(first.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        body["variables"],
        json!({"owner": "PuddleHQ", "name": "factory-core", "branch": "refs/heads/task/T-1",
            "base": "refs/heads/master"})
    );
}

/// F6-J186. `ahead_by` counts the commits that the branch lacks.
#[tokio::test]
async fn a_branch_has_a_commit_when_the_comparison_is_ahead_by_none() {
    let answers = vec![
        ok(&json!({"status": "behind", "ahead_by": 0, "behind_by": 4})),
        ok(&json!({"status": "diverged", "ahead_by": 2, "behind_by": 4})),
        ok(&json!({"status": "diverged"})),
        (404, vec![], json!({"message": "Not Found"}).to_string()),
    ];
    let (base, seen) = serve(answers).await;
    let gh = client(&base);
    let has = async || gh.has_commit(&repo(), "rel/1", BRANCH_SHA).await;

    assert_eq!(has().await, Ok(true));
    assert_eq!(has().await, Ok(false));
    assert!(!has().await.unwrap_err().is_refusal());
    assert!(has().await.unwrap_err().is_refusal());

    let first = seen.lock().unwrap()[0].clone();
    assert_eq!(
        first.lines().next().unwrap(),
        format!(
            "GET /repos/PuddleHQ/factory-core/compare/rel%2F1...{BRANCH_SHA}?per_page=1&page=2 \
             HTTP/1.1"
        )
    );
    assert!(gh.has_commit(&repo(), "rel/1", "main").await.is_err());
}

/// An answer that does not say what is on the branch is no "nothing there".
#[tokio::test]
async fn a_branch_that_github_did_not_read_is_an_error() {
    let without = |field: &str| {
        let mut found = branch_with(1, &[]);
        found.as_object_mut().unwrap().remove(field);
        branch_answer(&found)
    };
    let not_found = |data: serde_json::Value| {
        ok(
            &json!({"data": data, "errors": [{"type": "NOT_FOUND", "message": "Could not resolve"}]}),
        )
    };
    let answers = vec![
        not_found(json!({"repository": null})),
        not_found(json!({"repository": {"ref": {"target": {"oid": BRANCH_SHA}, "compare": null}}})),
        ok(&json!({"data": {"repository": null}})),
        without("target"),
        without("compare"),
        without("associatedPullRequests"),
        ok(&json!({"data": {"repository": {"ref": branch_with(1, &[])}}})),
    ];
    let (base, _) = serve(answers).await;
    let gh = client(&base);
    let mut refused = Vec::new();
    for _ in 0..7 {
        let read = gh.branch_head(&repo(), "task/T-1", "master").await;
        refused.push(read.unwrap_err().is_refusal());
    }
    assert_eq!(refused, [true, true, false, false, false, false, false]);
}

#[tokio::test]
async fn a_used_up_graphql_budget_holds_back_no_rest_call() {
    let (base, _) = serve(vec![
        (403, used_up("graphql"), USED_UP.into()),
        ok(&json!([])),
    ])
    .await;
    let gh = client(&base);

    let arm = gh.arm_state(&pr_ref(7)).await;

    assert!(
        matches!(arm, Err(GitHubError::RateLimited { .. })),
        "{arm:?}"
    );
    assert_eq!(read(&gh).await, Ok(None));
}

/// A used-up budget passes at its reset, so it never counts toward giving an
/// effect up (F6-J36): not the answer that says so, in either form that
/// GitHub gives it, and not the calls that the client then holds back.
#[tokio::test]
async fn a_used_up_budget_is_no_refusal() {
    let limited =
        json!({"errors": [{"type": "RATE_LIMITED", "message": "API rate limit exceeded"}]});
    for (status, body) in [(200, limited.to_string()), (403, USED_UP.to_owned())] {
        let (base, seen) = serve(vec![
            (status, used_up("graphql"), body),
            (403, used_up("core"), USED_UP.into()),
        ])
        .await;
        let gh = client(&base);

        let errors = [
            gh.arm_state(&pr_ref(7)).await.unwrap_err(),
            gh.arm_state(&pr_ref(7)).await.unwrap_err(),
            read(&gh).await.unwrap_err(),
            read(&gh).await.unwrap_err(),
        ];

        let limits: Vec<bool> = errors
            .iter()
            .map(|e| matches!(e, GitHubError::RateLimited { .. }))
            .collect();
        assert_eq!(limits, [true; 4], "{errors:?}");
        assert!(!errors.iter().any(GitHubError::is_refusal), "{errors:?}");
        assert_eq!(seen.lock().unwrap().len(), 2);
    }
}

/// Every other limit is on the token: `Retry-After`, a secondary limit, and
/// an answer that does not name the budget of the call.
#[tokio::test]
async fn a_limit_that_is_no_used_up_budget_holds_back_every_call() {
    let mut retry_after = used_up("core");
    retry_after.push(("retry-after", "60".into()));
    let mut unnamed = used_up("core");
    unnamed.pop();
    let secondary = r#"{"message":"You have exceeded a secondary rate limit"}"#;
    let abuse = r#"{"message":"You have triggered an abuse detection mechanism"}"#;
    for (headers, body) in [
        (vec![("retry-after", "60".into())], abuse),
        (retry_after, USED_UP),
        (unnamed, USED_UP),
        (used_up("search"), USED_UP),
        (used_up("core"), secondary),
    ] {
        let (base, seen) = serve(vec![(403, headers.clone(), body.into())]).await;
        let gh = client(&base);

        read(&gh).await.unwrap_err();
        let arm = gh.arm_state(&pr_ref(7)).await;

        assert!(
            matches!(arm, Err(GitHubError::RateLimited { .. })),
            "{headers:?} {body}: {arm:?}"
        );
        assert_eq!(seen.lock().unwrap().len(), 1, "{headers:?} {body}");
    }
}

/// The poller slows down when little is left of the budget that its polls
/// are paid from. What is left for REST says nothing of it.
#[tokio::test]
async fn the_rate_left_is_that_of_graphql() {
    let mut answers = poll_answers(&[changing(7, 1)]);
    answers[1].1 = vec![("x-ratelimit-remaining", "4900".into())];
    answers.push((
        502,
        vec![("x-ratelimit-remaining", "10".into())],
        "Bad Gateway".into(),
    ));
    let (base, _) = serve(answers).await;

    let snapshot = client(&base)
        .observe(&repo(), "master", &[7])
        .await
        .unwrap();

    assert_eq!(snapshot.rate_remaining, 4_900);
}

/// A call that the backoff refuses is no failure of the list: the first poll
/// after the hold asks for it, also when a poll came during it. The client
/// itself says when the hold is over, so no clock of the test has to agree
/// with it.
#[tokio::test]
async fn a_list_is_asked_for_as_soon_as_the_rest_budget_is_back() {
    let (base, _) = slow_github(vec![(7, 1, Page::UsedUpOnce)]).await;
    let gh = client(&base);
    let known = async || {
        let snapshot = gh.observe(&repo(), "master", &[7]).await.unwrap();
        snapshot.prs[0].changed_files.clone()
    };

    let refused = known().await;
    // One poll in the hold: a reader that counts it as a failure would skip
    // the poll after the hold. With more polls it could ask again just then.
    known().await;
    while let Err(error) = read(&gh).await {
        assert!(
            matches!(error, GitHubError::RateLimited { .. }),
            "{error:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let after = known().await;

    assert_eq!((refused, after), (None, Some(vec!["f0000".to_owned()])));
}

/// The core stops tracking a PR that it saw closed or merged, so the reader
/// keeps nothing of it. A PR that is open again is read as a new one.
#[tokio::test]
async fn the_files_of_a_pr_that_is_not_open_are_not_kept() {
    let mut merged = changing(7, 1);
    merged["state"] = json!("MERGED");
    let list = || vec![page(&["a"]), head_of(7, "h7")];
    let polls = [
        (changing(7, 1), list()),
        (merged, list()),
        (changing(7, 1), list()),
        (changing(7, 1), list()),
        (changing(7, 1), vec![]),
    ];

    let (read, _, _) = polls_of_pr_7(polls).await;

    assert_eq!(read, [(); 5].map(|()| Some("a".to_owned())));
}

/// How GitHub answers a call for a page of files.
#[derive(Clone, Copy)]
enum Page {
    /// With the page, after so many milliseconds.
    After(u64),
    /// With a failure, after so many milliseconds.
    FailsAfter(u64),
    /// The first call with a used-up REST budget whose reset has passed, which
    /// the client waits a second for. The others at once.
    UsedUpOnce,
    Never,
}

/// An open PR of [`slow_github`]: its number, how many files it changes, and
/// how GitHub answers for them.
type SlowPr = (u64, u64, Page);

/// A GitHub that serves `prs` for as long as the test runs. Returns its
/// address and the number of the PR of each page it was asked for.
async fn slow_github(prs: Vec<SlowPr>) -> (String, Arc<Mutex<Vec<u64>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (prs, log) = (prs.clone(), log.clone());
            tokio::spawn(async move {
                let request = read_request(&mut socket).await;
                let line = request.lines().next().unwrap();
                let (status, headers, answer) = if let Some((number, at)) = asked_page(line) {
                    let first = log.lock().unwrap().is_empty();
                    log.lock().unwrap().push(number);
                    let (_, count, answers) = *prs.iter().find(|pr| pr.0 == number).unwrap();
                    let ms = match answers {
                        Page::After(ms) | Page::FailsAfter(ms) => ms,
                        Page::UsedUpOnce => 0,
                        Page::Never => return std::future::pending().await,
                    };
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                    if matches!(answers, Page::FailsAfter(_)) {
                        (502, vec![], "Bad Gateway".to_owned())
                    } else if first && matches!(answers, Page::UsedUpOnce) {
                        let mut headers = used_up("core");
                        headers[1].1 = "1".into();
                        (403, headers, USED_UP.to_owned())
                    } else {
                        let paths: Vec<_> = ((at - 1) * 100..count.min(at * 100))
                            .map(|n| format!("f{n:04}"))
                            .collect();
                        page(&paths)
                    }
                } else if line.starts_with("GET ") {
                    (200, vec![("etag", "\"v1\"".into())], "[]".to_owned())
                } else {
                    let query = body(&request)["query"].as_str().unwrap().to_owned();
                    if query.contains("open:") {
                        let nodes: Vec<_> = prs.iter().map(|pr| changing(pr.0, pr.1)).collect();
                        poll_answers(&nodes).remove(1)
                    } else {
                        let (number, _, _) = *prs
                            .iter()
                            .find(|pr| query.contains(&format!("t{}:", pr.0)))
                            .unwrap();
                        head_of(number, &format!("h{number}"))
                    }
                };
                let mut head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n",
                    answer.len()
                );
                for (name, value) in headers {
                    write!(head, "{name}: {value}\r\n").unwrap();
                }
                head.push_str("\r\n");
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(answer.as_bytes()).await.unwrap();
                socket.shutdown().await.ok();
            });
        }
    });
    (base, asked)
}

/// How many changed files each of `polls` polls knows of each of `prs`, and
/// how many pages it asked for. The clock is the test's own: it moves a
/// millisecond whenever nothing is left to do, so that a wait of the client
/// or of GitHub takes its time and the traffic between them takes none.
async fn polls_of_slow_github(prs: &[SlowPr], polls: usize) -> (Vec<Vec<Option<usize>>>, Vec<u64>) {
    tokio::time::pause();
    tokio::spawn(async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    });
    let (base, asked) = slow_github(prs.to_vec()).await;
    let gh = client(&base);
    let tracked: Vec<u64> = prs.iter().map(|pr| pr.0).collect();
    let mut known = Vec::new();
    for _ in 0..polls {
        let started = tokio::time::Instant::now();
        let snapshot = gh.observe(&repo(), "master", &tracked).await.unwrap();
        let took = started.elapsed().as_secs();
        assert!(took <= 31, "a poll took {took} s");
        assert_eq!(
            snapshot.prs.iter().map(|seen| seen.pr).collect::<Vec<_>>(),
            tracked
        );
        known.push(
            snapshot
                .prs
                .iter()
                .map(|seen| seen.changed_files.as_ref().map(Vec::len))
                .collect(),
        );
    }
    let asked = asked.lock().unwrap().clone();
    (known, asked)
}

/// Each poll once started with the list that hangs, and no other list was
/// ever read.
#[tokio::test]
async fn a_list_that_hangs_holds_back_the_lists_behind_it_for_one_poll() {
    let prs = [
        (7, 1, Page::Never),
        (9, 1, Page::After(0)),
        (11, 1, Page::After(0)),
    ];

    let (known, asked) = polls_of_slow_github(&prs, 4).await;

    assert_eq!(
        known,
        [
            [None, None, None],
            [None, Some(1), Some(1)],
            [None, Some(1), Some(1)],
            [None, Some(1), Some(1)],
        ]
    );
    // The fourth poll does not ask for the one that hung twice.
    assert_eq!(asked, [7, 9, 11, 7, 7, 9, 11]);
}

/// The 30 pages take 33 s, which is more than one poll has. The read once
/// started again in every poll and never ended.
#[tokio::test]
async fn a_list_that_takes_longer_than_a_poll_is_whole_after_the_next() {
    let prs = [(7, 3_000, Page::After(1_100)), (9, 1, Page::After(0))];

    let (known, asked) = polls_of_slow_github(&prs, 2).await;

    assert_eq!(known, [[None, None], [Some(3_000), Some(1)]]);
    let pages = asked.iter().filter(|pr| **pr == 7).count();
    // The page that was under way when the first poll ended is asked again.
    assert!(pages <= 31, "{pages}");
}

/// Of two lists that did not end, the one that waited longest goes first.
#[tokio::test]
async fn a_list_that_hangs_does_not_stop_a_slow_one_from_ending() {
    let prs = [(7, 1, Page::Never), (9, 3_000, Page::After(1_100))];

    let (known, _) = polls_of_slow_github(&prs, 4).await;

    assert_eq!(
        known,
        [
            [None, None],
            [None, None],
            [None, None],
            [None, Some(3_000)]
        ]
    );
}

/// What is left of a poll can be too short for any list. A PR that got only
/// that once lost its place for it, and the list that fails late went first
/// in every poll.
#[tokio::test]
async fn a_list_that_fails_late_does_not_starve_the_one_behind_it() {
    let prs = [(7, 1, Page::FailsAfter(29_600)), (9, 1, Page::After(800))];

    let (known, asked) = polls_of_slow_github(&prs, 2).await;

    assert_eq!(known, [[None, None], [None, Some(1)]]);
    assert_eq!(asked, [7, 9, 9, 7]);
}

/// The answer to the read before an arm: `node` for PR 7.
fn arm_answer(node: &serde_json::Value) -> Answer {
    ok(&json!({"data": {"repository": {"t7": node}}}))
}

#[tokio::test]
async fn the_read_before_an_arm_is_one_call_that_asks_for_no_changed_files() {
    let node = json!({"headRefOid": "h7", "state": "OPEN", "autoMergeRequest": {"enabledAt": "2026-12-20T00:00:00Z"},
        "mergeQueueEntry": {"state": "QUEUED"}, "mergeCommit": {"oid": "m7"},
        "timelineItems": {"nodes": [{"createdAt": "2026-12-20T00:00:01Z"}]}});
    let (base, seen) = serve(vec![arm_answer(&node)]).await;

    let state = client(&base).arm_state(&pr_ref(7)).await.unwrap();

    assert_eq!(
        state,
        ArmState {
            head_sha: "h7".into(),
            auto_merge: true,
            queued: true,
            merge_commit: Some("m7".into()),
            closed: false,
            reopened_at: Some("2026-12-20T00:00:01Z".into()),
        }
    );
    let seen = seen.lock().unwrap();
    assert_eq!(request_lines(&seen), ["POST /graphql HTTP/1.1"]);
    let query = body(&seen[0])["query"].as_str().unwrap().to_lowercase();
    assert!(query.contains("t7: pullrequest(number: 7)"), "{query}");
    assert!(!query.contains("files"), "{query}");
}

#[tokio::test]
async fn the_read_before_an_arm_tells_a_pr_with_nothing_on() {
    let node = json!({"headRefOid": "h7", "state": "OPEN", "autoMergeRequest": null,
        "mergeQueueEntry": null, "mergeCommit": null});
    let (base, _) = serve(vec![arm_answer(&node)]).await;

    assert_eq!(
        client(&base).arm_state(&pr_ref(7)).await,
        Ok(ArmState {
            head_sha: "h7".into(),
            auto_merge: false,
            queued: false,
            merge_commit: None,
            closed: false,
            reopened_at: None,
        })
    );
}

#[tokio::test]
async fn the_read_before_a_close_tells_a_closed_pr_from_a_merged_one() {
    for (state, commit, merged, closed) in [
        ("CLOSED", json!(null), None, true),
        ("MERGED", json!({"oid": "m7"}), Some("m7".to_owned()), false),
    ] {
        let node = json!({"headRefOid": "h7", "state": state, "autoMergeRequest": null,
            "mergeQueueEntry": null, "mergeCommit": commit});
        let (base, _) = serve(vec![arm_answer(&node)]).await;

        let read = client(&base).arm_state(&pr_ref(7)).await.unwrap();

        assert_eq!((read.is_merged(), read.closed), (!closed, closed));
        assert_eq!(read.merge_commit, merged);
    }
}

/// A PR that was not read is an error and never "auto-merge is off".
#[tokio::test]
async fn the_read_before_an_arm_fails_on_a_pr_it_did_not_read() {
    let whole = json!({"headRefOid": "h7", "state": "OPEN", "autoMergeRequest": null,
        "mergeQueueEntry": null, "mergeCommit": null});
    let with = |field: &str, value: serde_json::Value| {
        let mut node = whole.clone();
        node[field] = value;
        arm_answer(&node)
    };
    let without = |field: &str| {
        let mut node = whole.clone();
        node.as_object_mut().unwrap().remove(field);
        arm_answer(&node)
    };
    let not_read = |reason: &str| GitHubError::PrUnreadable {
        pr: 7,
        reason: reason.into(),
    };
    let shape = || not_read("the answer's pull request is not of the shape the core reads");
    for (answer, error) in [
        (
            ok(&json!({"data": {"repository": {"t7": null}}, "errors": [not_found(7)]})),
            not_read("Could not resolve to a PullRequest with the number of 7."),
        ),
        (
            arm_answer(&json!(null)),
            not_read("the answer has no such pull request"),
        ),
        (without("headRefOid"), shape()),
        (without("autoMergeRequest"), shape()),
        (without("mergeQueueEntry"), shape()),
        (without("mergeCommit"), shape()),
        (without("state"), shape()),
        (with("state", json!("LOCKED")), shape()),
        (with("mergeCommit", json!({"sha": "m7"})), shape()),
        (ok(&json!({"data": {}})), no("repository")),
        (ok(&json!({"data": null})), no("data")),
    ] {
        let (base, _) = serve(vec![answer]).await;

        assert_eq!(
            client(&base).arm_state(&pr_ref(7)).await.unwrap_err(),
            error
        );
    }
}

/// The client had no timeout. One call that GitHub accepted and never
/// answered held the effect runner for good, and every disarm behind it.
#[tokio::test]
async fn a_call_that_github_never_answers_fails_after_thirty_seconds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (got_request, request) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.read_u8().await.unwrap();
        got_request.send(()).unwrap();
        // The socket stays open, and nothing is written to it.
        std::future::pending::<()>().await;
    });
    let gh = client(&base);
    let started = tokio::time::Instant::now();
    let call = tokio::spawn(async move { read(&gh).await });
    request.await.unwrap();
    // From here only the client's own timer can end the call. The paused
    // clock jumps to it, and to the limit below if there is none.
    tokio::time::pause();

    let ended = tokio::time::timeout(std::time::Duration::from_secs(600), call).await;

    // The real time before the pause counts too, so it is not 30 s exactly.
    let waited = started.elapsed().as_secs();
    let error = ended.unwrap().unwrap().unwrap_err();
    assert_eq!(
        error,
        GitHubError::Transport("error sending request: operation timed out".into())
    );
    assert!((30..=32).contains(&waited), "{waited}");
}

/// Two full commit ids.
const C1: &str = "c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1";
const Q1: &str = "0123456789abcdef0123456789abcdef01234567";

fn status(context: &str, state: &str, description: &str) -> serde_json::Value {
    json!({"context": context, "state": state, "description": description, "id": 1})
}

fn seen(state: Option<StatusState>, description: &str) -> SeenStatus {
    SeenStatus {
        context: "review".into(),
        state,
        description: Some(description.into()),
    }
}

/// `count` statuses of a context that is not `review`.
fn others(count: usize) -> Vec<serde_json::Value> {
    vec![status("ci/lint", "success", "ok"); count]
}

/// What the client reads as the `review` status of commit `c1` when GitHub
/// answers with `pages`.
async fn review_in(pages: &[serde_json::Value]) -> Result<Option<SeenStatus>> {
    let (base, _) = serve(pages.iter().map(ok).collect()).await;
    client(&base).review_status(&repo(), C1).await
}

#[tokio::test]
async fn the_newest_review_status_is_read_past_those_of_other_contexts() {
    let page = json!([
        status("ci/lint", "failure", "2 errors"),
        status(
            "review",
            "success",
            "V-3 notes by J-41: 2 findings, 0 blocking"
        ),
        status(
            "review",
            "failure",
            "V-2 block by J-40: 1 finding, 1 blocking"
        ),
        status(
            "review",
            "failure",
            "V-1 block by J-39: 1 finding, 1 blocking"
        ),
    ]);

    assert_eq!(
        review_in(&[page]).await,
        Ok(Some(seen(
            Some(StatusState::Success),
            "V-3 notes by J-41: 2 findings, 0 blocking"
        )))
    );
    assert_eq!(review_in(&[json!([])]).await, Ok(None));
    assert_eq!(review_in(&[json!(others(99))]).await, Ok(None));
}

/// GitHub ignores the case of a context, and the rules of the core do not. So
/// the read finds this one and names it as it was posted: a caller that took
/// it for its own would never post `review`. The core posts neither `pending`
/// nor `error`, and always a description.
#[tokio::test]
async fn a_review_status_that_the_core_did_not_post_is_read_as_one() {
    let page = |state: &str| json!([{"context": "Review", "state": state, "description": null}]);
    let read = |state| {
        Ok(Some(SeenStatus {
            context: "Review".into(),
            state,
            description: None,
        }))
    };

    for (state, known) in [
        ("pending", None),
        ("error", None),
        ("failure", Some(StatusState::Failure)),
    ] {
        assert_eq!(review_in(&[page(state)]).await, read(known), "{state}");
    }
}

#[tokio::test]
async fn a_second_page_of_statuses_is_read_when_the_first_has_no_review() {
    let (base, requests) = serve(vec![
        ok(&json!(others(100))),
        ok(&json!([status("review", "failure", "V-1 block")])),
    ])
    .await;

    let read = client(&base).review_status(&repo(), C1).await;

    assert_eq!(
        read,
        Ok(Some(seen(Some(StatusState::Failure), "V-1 block")))
    );
    assert_eq!(
        request_lines(&requests.lock().unwrap()),
        [
            "GET /repos/PuddleHQ/factory-core/commits/c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1/statuses?per_page=100&page=1 HTTP/1.1",
            "GET /repos/PuddleHQ/factory-core/commits/c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1/statuses?per_page=100&page=2 HTTP/1.1",
        ]
    );
}

/// Whoever may post a status can post without end, and the effect runner
/// waits for this read. Ten full pages do not say that there is no `review`.
#[tokio::test]
async fn the_read_of_the_statuses_ends_after_ten_full_pages() {
    let full = json!(others(100));
    let last = json!([status("review", "success", "V-1 pass")]);

    let mut pages = vec![full; 9];
    pages.push(last.clone());
    let tenth = review_in(&pages).await;
    pages[9] = json!(others(100));
    pages.push(last);
    let eleventh = review_in(&pages).await;

    assert_eq!(
        tenth,
        Ok(Some(seen(Some(StatusState::Success), "V-1 pass")))
    );
    assert_eq!(
        eleventh,
        Err(no("status `review` in its first 1000 statuses"))
    );
}

#[tokio::test]
async fn statuses_of_another_shape_are_an_error_and_not_no_status() {
    for (answer, lacks) in [
        (json!({}), "list of statuses"),
        (json!([{"state": "success"}]), "context of a status"),
        (json!([{"context": "review"}]), "state of a status"),
    ] {
        assert_eq!(review_in(&[answer]).await, Err(no(lacks)));
    }
}

/// The read before a post must see what was posted since the last one, and
/// a core that runs for months keeps no page of an old commit.
#[tokio::test]
async fn a_page_of_statuses_is_not_kept_after_it_was_read() {
    let tagged = (200, vec![("etag", "\"v1\"".to_owned())], "[]".to_owned());
    let (base, requests) = serve(vec![tagged.clone(), tagged]).await;
    let gh = client(&base);

    gh.review_status(&repo(), C1).await.unwrap();
    gh.review_status(&repo(), C1).await.unwrap();

    assert!(!requests.lock().unwrap()[1].contains("if-none-match"));
}

#[tokio::test]
async fn a_status_is_posted_as_review_on_its_commit() {
    let created = |state: &str| {
        let body = status("review", state, "V-1");
        (201, vec![], body.to_string())
    };
    let (base, requests) = serve(vec![created("success"), created("failure")]).await;
    let gh = client(&base);

    let passes = "V-3 notes by J-41: 2 findings, 0 blocking";
    gh.post_status(&repo(), C1, StatusState::Success, passes)
        .await
        .unwrap();
    gh.post_status(&repo(), Q1, StatusState::Failure, "V-4 block")
        .await
        .unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(
        request_lines(&requests),
        [
            "POST /repos/PuddleHQ/factory-core/statuses/c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1 HTTP/1.1",
            "POST /repos/PuddleHQ/factory-core/statuses/0123456789abcdef0123456789abcdef01234567 HTTP/1.1",
        ]
    );
    assert_eq!(
        body(&requests[0]),
        json!({"state": "success", "context": "review",
            "description": "V-3 notes by J-41: 2 findings, 0 blocking"})
    );
    assert_eq!(
        body(&requests[1]),
        json!({"state": "failure", "context": "review", "description": "V-4 block"})
    );
}

#[tokio::test]
async fn an_answer_that_does_not_hold_the_posted_state_is_an_error() {
    for answer in [json!({}), status("review", "failure", "V-1")] {
        let (base, _) = serve(vec![ok(&answer)]).await;

        let posted = client(&base)
            .post_status(&repo(), C1, StatusState::Success, "V-1")
            .await;

        assert_eq!(posted, Err(no("status that was posted")));
    }
}

#[tokio::test]
async fn a_description_over_140_characters_is_refused_before_any_call() {
    let (base, requests) = serve(vec![ok(&status("review", "success", ""))]).await;
    let gh = client(&base);
    let post = |length: usize| {
        let gh = &gh;
        async move {
            gh.post_status(&repo(), C1, StatusState::Success, &"é".repeat(length))
                .await
        }
    };

    assert_eq!(
        post(141).await,
        Err(GitHubError::Unsupported(
            "a status description of 141 characters, at most 140".into()
        ))
    );
    assert_eq!(requests.lock().unwrap().len(), 0);
    assert_eq!(post(140).await, Ok(()));
}

/// The answer names a test merge in `merge_commit_sha` for a PR that was
/// never merged.
#[tokio::test]
async fn closing_a_pr_tells_whether_it_was_merged_first() {
    let answer = |merged: bool| {
        ok(
            &json!({"number": 7, "state": "closed", "merged": merged, "merge_commit_sha": "m7",
            "head": {"sha": "h7"}}),
        )
    };
    let (base, requests) = serve(vec![answer(false), answer(true)]).await;
    let gh = client(&base);

    let closed = gh.close_pr(&pr_ref(7)).await;
    let merged = gh.close_pr(&pr_ref(7)).await;

    let with = |merge_commit: Option<&str>| {
        Ok(ClosedPr {
            head_sha: "h7".into(),
            merge_commit: merge_commit.map(str::to_owned),
        })
    };
    assert_eq!((closed, merged), (with(None), with(Some("m7"))));
    let requests = requests.lock().unwrap();
    assert_eq!(
        request_lines(&requests)[0],
        "PATCH /repos/PuddleHQ/factory-core/pulls/7 HTTP/1.1"
    );
    assert_eq!(body(&requests[0]), json!({"state": "closed"}));
}

#[tokio::test]
async fn an_answer_that_does_not_say_the_pr_is_closed_is_an_error() {
    let whole = json!({"state": "closed", "merged": true, "merge_commit_sha": "m7",
        "head": {"sha": "h7"}});
    for (field, value, lacks) in [
        ("state", json!("open"), "closed pull request"),
        ("merged", json!(null), "merged flag"),
        ("merge_commit_sha", json!(null), "merge commit"),
        ("head", json!({}), "head sha"),
    ] {
        let mut answer = whole.clone();
        answer[field] = value;
        let (base, _) = serve(vec![ok(&answer)]).await;

        assert_eq!(
            client(&base).close_pr(&pr_ref(7)).await,
            Err(no(lacks)),
            "{field}"
        );
    }
}

/// The three calls are REST. So a used-up GraphQL budget lets them through,
/// and a used-up REST budget holds them back and refuses nothing (F6-J36).
#[tokio::test]
async fn statuses_and_the_close_are_paid_from_the_rest_budget() {
    let (base, requests) = serve(vec![
        (403, used_up("graphql"), USED_UP.into()),
        ok(&json!([])),
        (403, used_up("core"), USED_UP.into()),
    ])
    .await;
    let gh = client(&base);
    gh.arm_state(&pr_ref(7)).await.unwrap_err();

    assert_eq!(gh.review_status(&repo(), C1).await, Ok(None));
    let errors = [
        gh.post_status(&repo(), C1, StatusState::Success, "V-1")
            .await
            .unwrap_err(),
        gh.review_status(&repo(), C1).await.unwrap_err(),
        gh.post_status(&repo(), C1, StatusState::Success, "V-1")
            .await
            .unwrap_err(),
        gh.close_pr(&pr_ref(7)).await.unwrap_err(),
    ];

    assert!(
        errors
            .iter()
            .all(|e| matches!(e, GitHubError::RateLimited { .. })),
        "{errors:?}"
    );
    assert!(!errors.iter().any(GitHubError::is_refusal), "{errors:?}");
    assert_eq!(requests.lock().unwrap().len(), 3);
}

/// Both once read "error sending request", as a timeout and a name that does
/// not resolve did.
#[tokio::test]
async fn a_failed_tls_handshake_is_told_from_a_refused_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("https://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.write_all(b"this is no TLS").await.unwrap();
        // Until the client hangs up: a socket closed before takes the bytes
        // with it.
        while socket.read_u8().await.is_ok() {}
    });

    let text = read(&client(&base)).await.unwrap_err().event_text();

    // The cause is in the words of the TLS library, and which one it is
    // depends on the crates that are built together.
    let cause = text
        .strip_prefix("transport: error sending request: client error (Connect): ")
        .unwrap_or_else(|| panic!("no cause: {text}"));
    assert!(
        !cause.is_empty() && !cause.contains("tcp connect error"),
        "{text}"
    );
}

/// Each of these once went to GitHub as it was. An empty one may read back as
/// null, and a caller that compares would post it for ever.
#[tokio::test]
async fn a_description_that_must_not_go_out_is_refused_before_any_call() {
    let gh = client("http://127.0.0.1:9");
    let control = "a status description with a control character";
    let token = "a status description with a token";
    let space = "a status description with space at an end";

    for (description, reason) in [
        ("", "an empty status description"),
        ("  ", "an empty status description"),
        ("V-1\0pass", control),
        ("V-1 pass\n", control),
        ("V-1 \u{202e}pass", control),
        ("V-1 \u{2028}pass", control),
        (" V-1 pass", space),
        ("V-1 pass\u{a0}", space),
        ("V-1 ghp_abc", token),
        ("V-1 github_pat_abc", token),
    ] {
        assert_eq!(
            gh.post_status(&repo(), C1, StatusState::Success, description)
                .await,
            Err(GitHubError::Unsupported(reason.into())),
            "{description:?}"
        );
    }
}

/// GitHub answers each of these with an empty list, as it does for a commit
/// without a status.
#[tokio::test]
async fn a_name_that_is_no_full_commit_id_is_refused_before_any_call() {
    let gh = client("http://127.0.0.1:9");
    let upper = C1.to_uppercase();
    let long = format!("{C1}0");
    let not_hex = C1.replace('c', "g");

    for sha in ["", "master", "c1c1c1c", &C1[1..], &long, &upper, &not_hex] {
        let refused = GitHubError::Unsupported(format!("{sha:?} is not a full commit id"));
        assert_eq!(
            gh.review_status(&repo(), sha).await,
            Err(refused.clone()),
            "{sha}"
        );
        // The description is refused too. The commit comes first.
        assert_eq!(
            gh.post_status(&repo(), sha, StatusState::Success, "").await,
            Err(refused),
            "{sha}"
        );
    }
}
