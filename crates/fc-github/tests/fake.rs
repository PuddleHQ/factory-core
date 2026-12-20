//! The file fake: one PR from creation through CI, arming and the merge
//! queue to merged, and a second handle on the file sees the same world, as
//! a restarted core does.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::BranchRunObserved;
use fc_domain::{PrRef, RepoName};
use fc_github::*;

const REPO: &str = "PuddleHQ/factory-core";
const HEAD: &str = "1111111111111111111111111111111111111111";
const BASE: &str = "0000000000000000000000000000000000000000";

fn repo() -> RepoName {
    REPO.into()
}

fn fake_with_branches(dir: &tempfile::TempDir) -> FileFake {
    let fake = FileFake::open(dir.path().join("github.json"));
    fake.push(&repo(), "master", BASE).unwrap();
    fake.push(&repo(), "task/T-1", HEAD).unwrap();
    fake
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
async fn a_pr_goes_through_ci_the_queue_and_merges_when_armed() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    let settings = fake
        .apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    assert_eq!(
        settings,
        AppliedSettings {
            ruleset: "factory".into(),
            required_checks: vec!["ci".into()],
            auto_delete_branches: true,
            merge_queue: true,
        }
    );
    let pr = fake.create_pr(&new_pr()).await.unwrap();
    assert_eq!(
        pr,
        PrHandle {
            number: 1,
            head_sha: HEAD.into()
        }
    );

    let first = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(first.prs[0].checks[0].conclusion, None);
    let second = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        second.prs[0].checks,
        [Check {
            name: "ci".into(),
            required: true,
            conclusion: Some(Conclusion::Success),
            run_id: Some(1)
        }]
    );

    let pr_ref = PrRef {
        repo: repo(),
        number: 1,
    };
    fake.enable_auto_merge(&pr_ref, HEAD).await.unwrap();
    let queued = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        queued.prs[0].queue_entry,
        Some(QueueEntry {
            state: "QUEUED".into()
        })
    );
    assert_eq!(
        queued.prs[0].auto_merge,
        Some(AutoMerge {
            expected_head: HEAD.into()
        })
    );

    // A merged PR is no longer open: it is read because the caller tracks it.
    assert_eq!(fake.observe(&repo(), "master", &[]).await.unwrap().prs, []);
    let world = fake.world().unwrap();
    assert_eq!(world.repos[&repo()].merged, [1]);
    let merge = world.repos[&repo()].prs[0].merge_commit.clone().unwrap();
    let merged = fake.observe(&repo(), "master", &[1]).await.unwrap();
    assert_eq!(merged.prs[0].state, PrState::Merged);
    assert_eq!(
        merged.prs[0].merge_commit_sha.as_deref(),
        Some(merge.as_str())
    );
    assert_eq!(
        merged.branch_runs,
        [BranchRunObserved {
            repo: repo(),
            branch: "master".into(),
            head_sha: merge.clone(),
            workflow: "ci".into(),
            conclusion: Conclusion::Success,
            run_id: 2,
        }]
    );
    assert_eq!(
        fake.branch_head(&repo(), "master").await.unwrap(),
        Some(merge)
    );
    assert_eq!(fake.branch_head(&repo(), "task/T-1").await.unwrap(), None);
}

#[tokio::test]
async fn a_second_handle_finds_the_pr_the_first_created() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();

    let restarted = FileFake::open(dir.path().join("github.json"));

    assert_eq!(
        restarted.find_open_pr(&repo(), "task/T-1").await.unwrap(),
        Some(PrHandle {
            number: 1,
            head_sha: HEAD.into()
        })
    );
    let again = restarted.create_pr(&new_pr()).await.unwrap_err();
    assert_eq!(
        again,
        GitHubError::Api {
            status: 422,
            message: "a pull request already exists for task/T-1".into()
        }
    );
}

#[tokio::test]
async fn arming_a_head_that_moved_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    fake.push(
        &repo(),
        "task/T-1",
        "2222222222222222222222222222222222222222",
    )
    .unwrap();

    let error = fake
        .enable_auto_merge(
            &PrRef {
                repo: repo(),
                number: 1,
            },
            HEAD,
        )
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 422,
            message: format!("head is 2222222222222222222222222222222222222222, expected {HEAD}"),
        }
    );
}

#[tokio::test]
async fn a_minted_token_is_known_by_its_fingerprint_and_revoked_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);

    let minted = fake
        .mint_token(&repo(), &["contents:write".into()])
        .await
        .unwrap();
    let fp = minted.token.fingerprint();

    assert_eq!(fake.token(&fp), Some(minted.token.clone()));
    assert_eq!(
        fake.revoke_token(&fp).await.unwrap(),
        RevokeOutcome::Revoked
    );
    assert_eq!(
        fake.revoke_token("sha256:0000").await.unwrap(),
        RevokeOutcome::Failed
    );
    assert_eq!(fake.world().unwrap().revoked, [fp]);
}
