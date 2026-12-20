//! `HttpGitHub` against a scripted HTTP server on localhost: the rate-limit
//! backoff, conditional reads and the GraphQL observation.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::{RepoName, Timestamp};
use fc_github::*;
use serde_json::json;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One canned answer: status, extra headers, body.
type Answer = (u16, Vec<(&'static str, String)>, String);

/// Serves `answers` in order, one per connection, and records each request's
/// first line and headers.
async fn serve(answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        for (status, headers, body) in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = socket.read(&mut buf).await.unwrap();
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
                        log.lock().unwrap().push(text);
                        break;
                    }
                }
            }
            let mut response = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                write!(response, "{name}: {value}\r\n").unwrap();
            }
            response.push_str("\r\n");
            response.push_str(&body);
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.ok();
        }
    });
    (base, seen)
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

#[tokio::test]
async fn a_429_with_retry_after_backs_off_without_calling_again() {
    let (base, seen) = serve(vec![(429, vec![("retry-after", "30".into())], "{}".into())]).await;
    let gh = client(&base);

    let first = gh.branch_head(&repo(), "master").await.unwrap_err();
    let second = gh.branch_head(&repo(), "master").await.unwrap_err();

    let GitHubError::RateLimited {
        status: 429,
        retry_after_s: Some(30),
        until,
    } = first
    else {
        panic!("a 429 is a rate limit, got {first:?}")
    };
    assert!(matches!(second, GitHubError::RateLimited { until: later, .. } if later == until));
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "the backoff makes no second call"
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

    let error = client(&base)
        .branch_head(&repo(), "master")
        .await
        .unwrap_err();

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

    let error = client(&base)
        .branch_head(&repo(), "master")
        .await
        .unwrap_err();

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
    let branch = json!({"commit": {"sha": "abc"}}).to_string();
    let (base, seen) = serve(vec![
        (200, vec![("etag", "\"v1\"".into())], branch),
        (304, vec![], String::new()),
    ])
    .await;
    let gh = client(&base);

    assert_eq!(
        gh.branch_head(&repo(), "master").await.unwrap(),
        Some("abc".into())
    );
    assert_eq!(
        gh.branch_head(&repo(), "master").await.unwrap(),
        Some("abc".into())
    );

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
            "mergeQueueEntry": {"state": "QUEUED"}, "mergeCommit": null,
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "databaseId": 9},
                {"__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": null, "databaseId": 10}
            ]}}}}]}
        })
    };
    let graphql = json!({"data": {"repository": {
        "open": {"nodes": [pr(7, "task/T-1"), pr(8, "renovate/x")]},
        "t3": {"number": 3, "headRefName": "task/T-0", "headRefOid": "h0", "baseRefName": "master",
               "state": "MERGED", "isDraft": false, "mergeable": "UNKNOWN", "autoMergeRequest": null,
               "mergeQueueEntry": null, "mergeCommit": {"oid": "m0"}, "commits": {"nodes": []}},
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
        repo: repo(),
        pr: number,
        head_sha: "h1".into(),
        base: "master".into(),
        state: PrState::Open,
        draft: false,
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
        auto_merge: Some(AutoMerge {
            expected_head: "h1".into(),
        }),
        queue_entry: Some(QueueEntry {
            state: "QUEUED".into(),
        }),
        merge_commit_sha: None,
        observed_at: Timestamp(0),
    };
    let merged = fc_domain::payload::PrObserved {
        repo: repo(),
        pr: 3,
        head_sha: "h0".into(),
        base: "master".into(),
        state: PrState::Merged,
        draft: false,
        mergeable: Mergeable::Unknown,
        checks: vec![],
        auto_merge: None,
        queue_entry: None,
        merge_commit_sha: Some("m0".into()),
        observed_at: Timestamp(0),
    };
    assert_eq!(
        snapshot,
        RepoSnapshot {
            prs: vec![open(7), merged],
            branch_runs: vec![fc_domain::payload::BranchRunObserved {
                repo: repo(),
                branch: "master".into(),
                head_sha: "m0".into(),
                workflow: "ci".into(),
                conclusion: Conclusion::Success,
                run_id: 55,
            }],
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
