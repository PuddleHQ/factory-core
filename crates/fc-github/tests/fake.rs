//! The file fake: one PR from creation through CI, arming and the merge
//! queue to merged, and a second handle on the file sees the same world, as
//! a restarted core does.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::BranchRunObserved;
use fc_domain::{PrRef, RepoName};
use fc_github::*;
use std::collections::BTreeMap;

const REPO: &str = "PuddleHQ/factory-core";
const HEAD: &str = "1111111111111111111111111111111111111111";
const BASE: &str = "0000000000000000000000000000000000000000";
/// The commit that the fake's queue makes first, for PR 1 at `HEAD`.
const QUEUE_COMMIT: &str = "685a6eb529aad71a83b7d145bd7aaf696ba584ad";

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
            state: "QUEUED".into(),
            enqueued_at: Some("2000-07-01T00:00:00Z".into()),
            commit_sha: Some(QUEUE_COMMIT.into()),
        })
    );
    assert!(queued.prs[0].auto_merge);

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
        fake.world().unwrap().repos[&repo()].branches,
        BTreeMap::from([("master".to_owned(), merge)])
    );
}

#[tokio::test]
async fn a_second_handle_finds_the_pr_the_first_created() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();

    let restarted = FileFake::open(dir.path().join("github.json"));

    assert_eq!(
        restarted
            .find_open_pr(&repo(), "task/T-1", "master", &[])
            .await
            .unwrap(),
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

fn pr_ref(number: u64) -> PrRef {
    PrRef {
        repo: repo(),
        number,
    }
}

fn not_found(what: &str) -> GitHubError {
    GitHubError::Api {
        status: 404,
        message: what.into(),
    }
}

/// The merge commit the fake derives for PR 1 at `HEAD`.
const MERGE_1: &str = "9fccba9e0b164c4cc05804b63349b2a303c0afd2";

#[tokio::test]
async fn the_fake_lives_in_the_file_it_was_opened_on() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);

    assert_eq!(fake.path(), dir.path().join("github.json"));
    assert_eq!(
        FileFake::open(fake.path()).world().unwrap(),
        fake.world().unwrap()
    );
}

#[tokio::test]
async fn an_unknown_repo_or_pr_is_a_404() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    let other: RepoName = "PuddleHQ/other".into();

    assert_eq!(
        fake.find_open_pr(&other, "task/T-1", "master", &[])
            .await
            .unwrap_err(),
        not_found("repo PuddleHQ/other")
    );
    assert_eq!(
        fake.update_pr(&repo(), 2, "t", "b").await.unwrap_err(),
        not_found("PR #2")
    );
    assert_eq!(
        fake.dequeue(&pr_ref(2)).await.unwrap_err(),
        not_found("PR #2")
    );
    assert_eq!(
        fake.merge(&pr_ref(2), HEAD).await.unwrap_err(),
        not_found("PR #2")
    );
    let mut unpushed = new_pr();
    unpushed.head = "task/T-2".into();
    assert_eq!(
        fake.create_pr(&unpushed).await.unwrap_err(),
        not_found("branch task/T-2")
    );
}

#[tokio::test]
async fn an_update_changes_title_and_body_of_that_pr_only() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.push(&repo(), "task/T-2", BASE).unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    let mut second = new_pr();
    second.head = "task/T-2".into();
    fake.create_pr(&second).await.unwrap();

    let updated = fake
        .update_pr(&repo(), 2, "T-2: v2", "now with tests")
        .await
        .unwrap();

    assert_eq!(
        updated,
        PrHandle {
            number: 2,
            head_sha: BASE.into()
        }
    );
    let world = fake.world().unwrap();
    let prs = &world.repos[&repo()].prs;
    assert_eq!(
        prs.iter()
            .map(|pr| (pr.title.as_str(), pr.body.as_str()))
            .collect::<Vec<_>>(),
        [
            ("T-1: add a health endpoint", "GET /healthz"),
            ("T-2: v2", "now with tests")
        ]
    );
}

#[tokio::test]
async fn the_open_pr_of_a_head_is_the_open_one_on_that_branch() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.push(&repo(), "task/T-2", BASE).unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    let mut second = new_pr();
    second.head = "task/T-2".into();
    fake.create_pr(&second).await.unwrap();

    assert_eq!(
        fake.find_open_pr(&repo(), "task/T-2", "master", &[])
            .await
            .unwrap(),
        Some(PrHandle {
            number: 2,
            head_sha: BASE.into()
        })
    );
    assert_eq!(
        fake.find_open_pr(&repo(), "task/T-3", "master", &[])
            .await
            .unwrap(),
        None
    );

    fake.merge(&pr_ref(2), BASE).await.unwrap();
    assert_eq!(
        fake.find_open_pr(&repo(), "task/T-2", "master", &[])
            .await
            .unwrap(),
        None
    );
}

/// F5-J83: a branch holds work while no merged pull request had its head.
#[tokio::test]
async fn a_branch_holds_work_until_a_pull_request_merges_its_head() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.push(&repo(), "task/T-2", BASE).unwrap();
    let read = async |branch: &str| fake.branch_head(&repo(), branch, "master").await.unwrap();
    let head = |sha: &str, unmerged| {
        Some(BranchHead {
            sha: sha.into(),
            unmerged,
        })
    };

    assert_eq!(read("task/T-3").await, None);
    assert_eq!(read("task/T-2").await, head(BASE, false));
    assert_eq!(read("task/T-1").await, head(HEAD, true));

    fake.create_pr(&new_pr()).await.unwrap();
    assert_eq!(read("task/T-1").await, head(HEAD, true));
    fake.merge(&pr_ref(1), HEAD).await.unwrap();
    assert_eq!(read("task/T-1").await, head(HEAD, false));
    let elsewhere = fake.branch_head(&repo(), "task/T-1", "release").await;
    assert_eq!(elsewhere.unwrap(), head(HEAD, true));

    fake.push(&repo(), "task/T-1", QUEUE_COMMIT).unwrap();
    assert_eq!(read("task/T-1").await, head(QUEUE_COMMIT, true));
}

/// F6-J186: only what is on the branch itself counts.
#[tokio::test]
async fn a_branch_has_its_head_and_the_merges_into_it() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    let has = async |base: &str, sha: &str| fake.has_commit(&repo(), base, sha).await.unwrap();

    assert!(has("master", BASE).await);
    assert!(!has("master", HEAD).await);
    assert!(!has("release", BASE).await);

    fake.create_pr(&new_pr()).await.unwrap();
    let merged = |world: &mut World| {
        let pr = &mut world.repos.get_mut(&repo()).unwrap().prs[0];
        pr.state = PrState::Merged;
        pr.merge_commit = Some(QUEUE_COMMIT.into());
    };
    fake.with_world(merged).unwrap();
    assert!(has("master", QUEUE_COMMIT).await);
    assert!(!has("release", QUEUE_COMMIT).await);
}

#[tokio::test]
async fn a_merged_head_can_open_a_new_pr() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    fake.merge(&pr_ref(1), HEAD).await.unwrap();

    let again = fake.create_pr(&new_pr()).await.unwrap();

    assert_eq!(
        again,
        PrHandle {
            number: 2,
            head_sha: HEAD.into()
        }
    );
}

#[tokio::test]
async fn auto_merge_stays_on_after_a_direct_merge_and_goes_off_with_a_merge_of_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let by_hand = fake_with_branches(&dir);
    by_hand.create_pr(&new_pr()).await.unwrap();
    by_hand.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    by_hand.merge(&pr_ref(1), HEAD).await.unwrap();
    let refused = by_hand.disable_auto_merge(&pr_ref(1)).await.unwrap_err();
    let queue_dir = tempfile::tempdir().unwrap();
    let by_queue = armed_at_head(&queue_dir).await;
    for _ in 0..3 {
        by_queue.observe(&repo(), "master", &[1]).await.unwrap();
    }

    let after = |fake: &FileFake| {
        let pr = fake.world().unwrap().repos[&repo()].prs[0].clone();
        (pr.state, pr.auto_merge)
    };
    assert_eq!(after(&by_hand), (PrState::Merged, true));
    assert_eq!(after(&by_queue), (PrState::Merged, false));
    assert_eq!(
        refused,
        GitHubError::Api {
            status: 422,
            message: "PR #1 is merged".into()
        }
    );
}

#[tokio::test]
async fn a_direct_merge_is_pinned_to_the_head_of_an_open_pr() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    let moved = GitHubError::Api {
        status: 409,
        message: "head moved or PR not open".into(),
    };

    assert_eq!(fake.merge(&pr_ref(1), BASE).await.unwrap_err(), moved);
    assert_eq!(fake.merge(&pr_ref(1), HEAD).await.unwrap(), MERGE_1);
    assert_eq!(fake.merge(&pr_ref(1), HEAD).await.unwrap_err(), moved);

    let world = fake.world().unwrap();
    let merged = &world.repos[&repo()];
    assert_eq!(merged.merged, [1]);
    assert_eq!(merged.branches["master"], MERGE_1);
    assert_eq!(
        merged.branches.get("task/T-1").map(String::as_str),
        Some(HEAD),
        "without the repo setting, a merge keeps the head branch"
    );
}

#[tokio::test]
async fn disarming_or_dequeueing_keeps_a_pr_out_of_the_merge() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();

    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    let disarmed = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        (
            disarmed.prs[0].auto_merge,
            disarmed.prs[0].queue_entry.clone()
        ),
        (false, None)
    );
    // As on GitHub, there is nothing to turn off a second time.
    assert_eq!(
        fake.disable_auto_merge(&pr_ref(1)).await.unwrap_err(),
        GitHubError::Api {
            status: 422,
            message: "auto-merge is not enabled".into()
        }
    );

    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    let queued = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        queued.prs[0].queue_entry,
        Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some("2000-07-01T00:00:00Z".into()),
            commit_sha: Some(QUEUE_COMMIT.into()),
        })
    );
    fake.dequeue(&pr_ref(1)).await.unwrap();
    assert_eq!(
        fake.dequeue(&pr_ref(1)).await.unwrap_err(),
        GitHubError::Api {
            status: 422,
            message: "PR #1 is not in the merge queue".into()
        }
    );
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    let dequeued = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        (dequeued.prs[0].state, dequeued.prs[0].queue_entry.clone()),
        (PrState::Open, None)
    );
    assert_eq!(
        fake.world().unwrap().repos[&repo()].merged,
        Vec::<u64>::new()
    );
}

/// Sets what CI reports for every head of the repo.
fn set_ci(fake: &FileFake, checks: &[(&str, Conclusion)]) {
    fake.with_world(|world| {
        world.repos.get_mut(&repo()).unwrap().ci = CiScript {
            checks: checks.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect(),
            polls: 0,
        };
    })
    .unwrap();
}

/// Observes the repo three times and returns whether PR 1 is queued or
/// merged after each.
async fn three_steps(fake: &FileFake) -> Vec<(bool, PrState)> {
    let mut steps = Vec::new();
    for _ in 0..3 {
        fake.observe(&repo(), "master", &[1]).await.unwrap();
        let pr = fake.world().unwrap().repos[&repo()].prs[0].clone();
        steps.push((pr.queued, pr.state));
    }
    steps
}

#[tokio::test]
async fn a_pr_that_is_not_armed_or_fails_a_required_check_never_queues() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    let never = vec![(false, PrState::Open); 3];

    set_ci(
        &fake,
        &[("ci", Conclusion::Success), ("lint", Conclusion::Success)],
    );
    assert_eq!(three_steps(&fake).await, never, "passing but not armed");

    set_ci(
        &fake,
        &[("ci", Conclusion::Failure), ("lint", Conclusion::Success)],
    );
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    assert_eq!(three_steps(&fake).await, never, "armed but failing ci");

    set_ci(
        &fake,
        &[("ci", Conclusion::Success), ("lint", Conclusion::Failure)],
    );
    assert_eq!(
        three_steps(&fake).await,
        [
            (true, PrState::Open),
            (false, PrState::Merged),
            (false, PrState::Merged)
        ],
        "armed and passing the required check"
    );
}

const MOVED: &str = "2222222222222222222222222222222222222222";

#[tokio::test]
async fn a_push_moves_only_the_open_pr_on_that_branch_and_restarts_it() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();
    let pr = || fake.world().unwrap().repos[&repo()].prs[0].clone();
    let queued = pr();
    assert_eq!(
        (queued.queued, queued.auto_merge, queued.polls_on_head),
        (true, true, 3)
    );

    fake.push(&repo(), "master", MOVED).unwrap();
    assert_eq!(pr(), queued, "a push to another branch leaves the PR");

    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    let moved = pr();
    assert_eq!(
        (
            moved.head_sha.as_str(),
            moved.queued,
            moved.auto_merge,
            moved.polls_on_head
        ),
        (MOVED, false, true, 0)
    );

    fake.merge(&pr_ref(1), MOVED).await.unwrap();
    fake.push(&repo(), "task/T-1", HEAD).unwrap();
    assert_eq!(pr().head_sha, MOVED, "a merged PR keeps its head");
}

/// PR 1 with auto-merge enabled at `HEAD` and its checks passing at once.
async fn armed_at_head(dir: &tempfile::TempDir) -> FileFake {
    let fake = fake_with_branches(dir);
    fake.apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    set_ci(&fake, &[("ci", Conclusion::Success)]);
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    fake
}

/// GitHub's behaviour for a push by someone with write access, which every
/// push of the factory is: auto-merge stays on and merges the new head once
/// it is green, with no second arm (J125).
#[tokio::test]
async fn auto_merge_stays_on_across_a_push_and_merges_the_new_head() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;

    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    let steps = three_steps(&fake).await;

    // The new head's check reports on the first step.
    assert_eq!(
        steps,
        [
            (false, PrState::Open),
            (true, PrState::Open),
            (false, PrState::Merged)
        ]
    );
    let merged = fake.world().unwrap().repos[&repo()].prs[0].clone();
    assert_eq!(
        (merged.head_sha.as_str(), merged.auto_merge),
        (MOVED, false)
    );
}

/// GitHub's behaviour for a push by someone without write access.
#[tokio::test]
async fn a_repo_set_to_drop_auto_merge_on_a_push_never_merges_the_new_head() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    fake.with_world(|world| {
        world
            .repos
            .get_mut(&repo())
            .unwrap()
            .drop_auto_merge_on_push = true;
    })
    .unwrap();

    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    let steps = three_steps(&fake).await;

    assert_eq!(steps, vec![(false, PrState::Open); 3]);
    assert!(!fake.world().unwrap().repos[&repo()].prs[0].auto_merge);
}

#[tokio::test]
async fn a_poll_reads_only_factory_prs_and_the_runs_on_the_current_head() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.push(&repo(), "renovate/x", BASE).unwrap();
    fake.create_pr(&new_pr()).await.unwrap();
    let mut renovate = new_pr();
    renovate.head = "renovate/x".into();
    fake.create_pr(&renovate).await.unwrap();
    fake.merge(&pr_ref(1), HEAD).await.unwrap();

    let after_merge = fake.observe(&repo(), "master", &[]).await.unwrap();
    fake.push(&repo(), "master", MOVED).unwrap();
    let after_push = fake.observe(&repo(), "master", &[]).await.unwrap();

    assert_eq!(after_merge.prs, []);
    assert_eq!(
        after_merge.branch_runs,
        [BranchRunObserved {
            repo: repo(),
            branch: "master".into(),
            head_sha: MERGE_1.into(),
            workflow: "ci".into(),
            conclusion: Conclusion::Success,
            run_id: 1,
        }]
    );
    assert_eq!(after_merge.rate_remaining, 5_000);
    assert_eq!(after_push.branch_runs, []);
}

#[tokio::test]
async fn settings_applied_twice_require_each_check_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);

    fake.apply_settings(&repo(), "master", &["ci".into()])
        .await
        .unwrap();
    let again = fake
        .apply_settings(&repo(), "master", &["ci".into(), "lint".into()])
        .await
        .unwrap();

    assert_eq!(again.required_checks, ["ci", "lint"]);
    assert_eq!(
        fake.world().unwrap().repos[&repo()].ruleset,
        Some(FakeRuleset {
            required_checks: vec!["ci".into(), "lint".into()],
            merge_queue: true
        })
    );
}

#[tokio::test]
async fn each_minted_token_is_new_and_a_revocation_is_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);

    let first = fake
        .mint_token(&repo(), &["contents:write".into()])
        .await
        .unwrap();
    let second = fake.mint_token(&repo(), &[]).await.unwrap();
    let fp = first.token.fingerprint();
    fake.revoke_token(&fp).await.unwrap();
    fake.revoke_token(&fp).await.unwrap();

    assert_eq!(
        first,
        MintedToken {
            token: Secret::new("fake-token-1"),
            permissions: vec!["contents:write".into()],
            expires_at: None,
        }
    );
    assert_eq!(second.token.expose(), "fake-token-2");
    assert_eq!(fake.world().unwrap().revoked, [fp]);
}

#[tokio::test]
async fn arming_a_pr_that_is_not_open_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    fake.merge(&pr_ref(1), HEAD).await.unwrap();

    let error = fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap_err();

    assert_eq!(
        error,
        GitHubError::Api {
            status: 422,
            message: format!("head is {HEAD}, expected {HEAD}"),
        }
    );
}

#[tokio::test]
async fn a_world_file_that_cannot_be_read_fails_every_call() {
    let dir = tempfile::tempdir().unwrap();
    let corrupt = dir.path().join("corrupt.json");
    std::fs::write(&corrupt, "not json").unwrap();
    let directory = dir.path().join("a-directory");
    std::fs::create_dir(&directory).unwrap();

    let corrupt = FileFake::open(corrupt)
        .find_open_pr(&repo(), "task/T-1", "master", &[])
        .await
        .unwrap_err();
    let directory = FileFake::open(directory)
        .find_open_pr(&repo(), "task/T-1", "master", &[])
        .await
        .unwrap_err();

    assert_eq!(
        corrupt,
        GitHubError::Fake("expected ident at line 1 column 2".into())
    );
    assert_eq!(
        directory,
        GitHubError::Fake("Is a directory (os error 21)".into())
    );
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A commit on the checked-out branch of `dir`, returning its sha.
fn commit(dir: &std::path::Path, message: &str) -> String {
    git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            message,
        ],
    );
    git(dir, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn a_followed_git_repo_moves_the_branches_and_prs() {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "-q", "-b", "master"]);
    let base = commit(&remote, "base");
    git(&remote, &["checkout", "-q", "-b", "task/T-1"]);
    let first = commit(&remote, "first");
    let fake = FileFake::open(dir.path().join("github.json"));

    fake.follow_git(&repo(), &remote).unwrap();
    assert_eq!(
        fake.world().unwrap().repos[&repo()].branches,
        BTreeMap::from([
            ("master".to_owned(), base),
            ("task/T-1".to_owned(), first.clone())
        ])
    );
    let pr = fake.create_pr(&new_pr()).await.unwrap();
    assert_eq!(pr.head_sha, first);

    let second = commit(&remote, "second");
    assert_eq!(
        fake.find_open_pr(&repo(), "task/T-1", "master", &[])
            .await
            .unwrap(),
        Some(PrHandle {
            number: 1,
            head_sha: second
        })
    );
}

/// A commit was forgotten when its branch moved in git after a call that only
/// read, or after the call that pushed it.
#[tokio::test]
async fn a_commit_stays_known_when_its_branch_moves_in_the_followed_repo() {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote");
    git(dir.path(), &["init", "-q", "-b", "task/T-1", "remote"]);
    commit(&remote, "base");
    let fake = FileFake::open(dir.path().join("github.json"));
    fake.follow_git(&repo(), &remote).unwrap();
    let only_read = commit(&remote, "first");
    assert_eq!(
        fake.review_status(&repo(), &only_read).await,
        Ok(None),
        "a call that changes nothing"
    );
    commit(&remote, "second");
    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    commit(&remote, "third");

    for sha in [&only_read, MOVED] {
        assert_eq!(
            fake.post_status(&repo(), sha, StatusState::Success, "V-1")
                .await,
            Ok(()),
            "{sha}"
        );
    }
}

#[tokio::test]
async fn a_followed_path_that_is_no_git_repo_fails_every_call() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    let missing = dir.path().join("missing");

    fake.follow_git(&repo(), &missing).unwrap();
    let error = fake
        .find_open_pr(&repo(), "task/T-1", "master", &[])
        .await
        .unwrap_err();

    assert_eq!(
        error,
        GitHubError::Fake(format!(
            "fatal: cannot change to '{}': No such file or directory\n",
            missing.display()
        ))
    );
}

/// A tracked PR is read or reported: a number GitHub has no PR for is not
/// left out of the answer.
#[tokio::test]
async fn a_tracked_number_with_no_pr_is_reported_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();

    let snapshot = fake.observe(&repo(), "master", &[7, 1]).await.unwrap();

    assert_eq!(
        (
            snapshot.prs.iter().map(|pr| pr.pr).collect::<Vec<_>>(),
            snapshot.unreadable
        ),
        (
            vec![1],
            vec![fc_domain::payload::PrUnreadable {
                repo: repo(),
                pr: 7,
                reason: "Could not resolve to a PullRequest with the number of 7.".into(),
            }]
        )
    );
}

/// As GitHub answers a PR it cannot resolve: the rest of the poll reads.
#[tokio::test]
async fn a_pr_made_unreadable_is_reported_when_tracked_and_never_observed() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    let make_unreadable = |reason: Option<&str>| {
        fake.with_world(|world| {
            world.repos.get_mut(&repo()).unwrap().prs[0].unreadable = reason.map(str::to_owned);
        })
        .unwrap();
    };

    make_unreadable(Some("gone"));
    let untracked = fake.observe(&repo(), "master", &[]).await.unwrap();
    let tracked = fake.observe(&repo(), "master", &[1]).await.unwrap();
    make_unreadable(None);
    let read_again = fake.observe(&repo(), "master", &[1]).await.unwrap();

    assert_eq!((untracked.prs, untracked.unreadable), (vec![], vec![]));
    assert_eq!(
        (tracked.prs, tracked.unreadable),
        (
            vec![],
            vec![fc_domain::payload::PrUnreadable {
                repo: repo(),
                pr: 1,
                reason: "gone".into(),
            }]
        )
    );
    assert_eq!(
        (
            read_again.prs.iter().map(|pr| pr.pr).collect::<Vec<_>>(),
            read_again.unreadable
        ),
        (vec![1], vec![])
    );
}

/// As with the real GitHub: a list of changed files that is not whole is
/// unknown, and the PR reads. A PR that does not read is no arm state.
#[tokio::test]
async fn a_pr_with_no_whole_list_of_files_reads_with_unknown_files() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    let pr = |number| PrRef {
        repo: repo(),
        number,
    };
    let change = |f: &dyn Fn(&mut FakePr)| {
        fake.with_world(|world| f(&mut world.repos.get_mut(&repo()).unwrap().prs[0]))
            .unwrap();
    };
    let files_of = |snapshot: RepoSnapshot| {
        let files: Vec<_> = snapshot
            .prs
            .into_iter()
            .map(|seen| seen.changed_files)
            .collect();
        (files, snapshot.unlisted, snapshot.unreadable)
    };

    let created = fake.observe(&repo(), "master", &[1]).await.unwrap();
    change(&|pr| pr.changed_files = None);
    let unknown = fake.observe(&repo(), "master", &[1]).await.unwrap();
    let state = fake.arm_state(&pr(1)).await;
    change(&|pr| pr.unreadable = Some("gone".into()));
    let gone = fake.arm_state(&pr(1)).await;
    let absent = fake.arm_state(&pr(2)).await;

    assert_eq!(files_of(created), (vec![Some(vec![])], vec![], vec![]));
    assert_eq!(
        files_of(unknown),
        (
            vec![None],
            vec![(1, "the fake has no list".to_owned())],
            vec![]
        )
    );
    assert_eq!(
        state,
        Ok(ArmState {
            head_sha: HEAD.into(),
            auto_merge: false,
            queued: false,
            merge_commit: None,
            closed: false,
            reopened_at: None,
        })
    );
    let not_read = |pr: u64, reason: &str| {
        Err(GitHubError::PrUnreadable {
            pr,
            reason: reason.into(),
        })
    };
    assert_eq!(gone, not_read(1, "gone"));
    assert_eq!(
        absent,
        not_read(
            2,
            "Could not resolve to a PullRequest with the number of 2."
        )
    );
}

/// Arms PR 1 of a repo that requires `ci` and `review`, with CI passing.
async fn armed_and_unreviewed(dir: &tempfile::TempDir) -> FileFake {
    let fake = armed_at_head(dir).await;
    fake.apply_settings(&repo(), "master", &["review".into()])
        .await
        .unwrap();
    fake
}

async fn post(fake: &FileFake, sha: &str, state: StatusState) {
    fake.post_status(&repo(), sha, state, "V-1").await.unwrap();
}

fn set_queue(fake: &FileFake, queue: FakeQueue) {
    fake.with_world(|world| world.repos.get_mut(&repo()).unwrap().queue = queue)
        .unwrap();
}

fn queue_commit(fake: &FileFake) -> Option<String> {
    fake.world().unwrap().repos[&repo()].prs[0]
        .queue_commit
        .clone()
}

/// The ruleset holds the queue's commit to every required name too, so a
/// `review` on the head alone merges nothing.
#[tokio::test]
async fn a_pr_merges_only_when_each_required_name_passes_on_the_queue_commit_too() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_and_unreviewed(&dir).await;
    let waits = vec![(false, PrState::Open); 3];
    let queued = vec![(true, PrState::Open); 3];

    assert_eq!(three_steps(&fake).await, waits, "no review");
    post(&fake, HEAD, StatusState::Failure).await;
    assert_eq!(three_steps(&fake).await, waits, "a review that failed");
    post(&fake, HEAD, StatusState::Success).await;
    assert_eq!(three_steps(&fake).await, queued, "a review of the head");
    let commit = queue_commit(&fake).unwrap();
    post(&fake, &commit, StatusState::Success).await;
    assert_eq!(
        three_steps(&fake).await,
        [(false, PrState::Merged); 3],
        "a review of both"
    );
}

/// "If there are failed required status checks", GitHub takes the PR out.
#[tokio::test]
async fn a_required_name_that_fails_on_the_queue_commit_ends_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_and_unreviewed(&dir).await;
    set_ci(
        &fake,
        &[("ci", Conclusion::Success), ("lint", Conclusion::Failure)],
    );
    post(&fake, HEAD, StatusState::Success).await;
    fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        three_steps(&fake).await,
        [(true, PrState::Open); 3],
        "a check that is not required fails, and the review is missing"
    );
    let failed = queue_commit(&fake).unwrap();
    post(&fake, &failed, StatusState::Failure).await;

    set_queue(&fake, FakeQueue::Holds);
    assert_eq!(
        three_steps(&fake).await,
        [(true, PrState::Open); 3],
        "a queue that holds its entries"
    );
    set_queue(&fake, FakeQueue::Runs);
    assert_eq!(three_steps(&fake).await, [(false, PrState::Open); 3]);
    assert_eq!(queue_commit(&fake), None);
    let last = removals(&fake, 1).await.remove(0).0;
    let LastRemoval::Removed {
        reason,
        failed: checks,
        ..
    } = last
    else {
        panic!("{last:?}");
    };
    let checks: Vec<_> = checks
        .iter()
        .map(|c| (c.name.as_str(), c.required))
        .collect();
    assert_eq!(reason, "failed_checks");
    assert_eq!(checks, [("lint", false), ("review", true)]);

    // Armed again, the same head gets an entry with a commit of its own.
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    assert_eq!(three_steps(&fake).await, [(true, PrState::Open); 3]);
    assert_ne!(queue_commit(&fake).unwrap(), failed);
}

/// What GitHub says of the last removal, and whether the PR is queued, after
/// each of `steps`.
async fn removals(fake: &FileFake, steps: usize) -> Vec<(LastRemoval, bool)> {
    let mut out = Vec::new();
    for _ in 0..steps {
        let seen = fake.observe(&repo(), "master", &[1]).await.unwrap();
        let pr = &seen.prs[0];
        out.push((pr.last_removal.clone(), pr.queue_entry.is_some()));
    }
    out
}

/// 1024 merges, 78 failures and 18 removals by hand of public repositories
/// each named it so (2026-12-24).
#[tokio::test]
async fn github_names_the_last_removal_from_the_queue_and_its_reason() {
    let ci = Check {
        name: "ci".into(),
        required: true,
        conclusion: Some(Conclusion::Failure),
        run_id: None,
    };
    let removed = |year: &str, reason: &str| LastRemoval::Removed {
        at: format!("{year}-01-01T00:00:00Z"),
        reason: reason.into(),
        failed: if reason == "failed_checks" {
            vec![ci.clone()]
        } else {
            vec![]
        },
    };
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    let arm = || async { fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap() };

    set_queue(&fake, FakeQueue::FailsAtOnce);
    let failed = removals(&fake, 2).await;
    set_queue(&fake, FakeQueue::Holds);
    arm().await;
    let queued = removals(&fake, 1).await;
    fake.dequeue(&pr_ref(1)).await.unwrap();
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    let dequeued = removals(&fake, 1).await;
    set_queue(&fake, FakeQueue::Runs);
    arm().await;
    let merged = removals(&fake, 2).await;

    assert_eq!(
        failed,
        [
            (LastRemoval::Never, false),
            (removed("2001", "failed_checks"), false)
        ]
    );
    assert_eq!(queued, [(removed("2001", "failed_checks"), true)]);
    assert_eq!(dequeued, [(removed("2002", "manual"), false)]);
    assert_eq!(
        merged,
        [
            (removed("2002", "manual"), true),
            (removed("2003", "merged"), false)
        ]
    );
}

/// The PR's merge state and whether it is queued, at each of `steps`.
async fn merge_states(fake: &FileFake, steps: usize) -> Vec<(MergeState, bool)> {
    let mut out = Vec::new();
    for _ in 0..steps {
        let seen = fake.observe(&repo(), "master", &[]).await.unwrap();
        out.push((seen.prs[0].merge_state, seen.prs[0].queue_entry.is_some()));
    }
    out
}

fn change(fake: &FileFake, change: impl FnOnce(&mut FakeRepo)) {
    fake.with_world(|world| change(world.repos.get_mut(&repo()).unwrap()))
        .unwrap();
}

/// What the live trial of 2026-12-23 showed (F6-J90): the scan passes after
/// the required checks, the head is `CLEAN`, and GitHub does not queue it. The
/// same auto-merge, turned on again, queues it at once.
#[tokio::test]
async fn a_scan_that_passes_last_makes_no_entry_until_auto_merge_is_turned_on_again() {
    use MergeState::{Clean, Unstable};
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    change(&fake, |repo| repo.code_scanning = Some(3));

    let passed_over = merge_states(&fake, 6).await;
    let world = fake.world().unwrap();
    let kept_out = world.repos[&repo()].prs[0].kept_out;
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    set_queue(&fake, FakeQueue::Holds);
    let armed_again = merge_states(&fake, 1).await;

    assert_eq!(
        passed_over,
        [
            (Unstable, false),
            (Unstable, false),
            (Unstable, false),
            (Clean, false),
            (Clean, false),
            (Clean, false),
        ]
    );
    assert_eq!(kept_out, KeptOut::PassedOver);
    assert_eq!(armed_again, [(Clean, true)]);
}

/// The scan is over before auto-merge is on, or GitHub never saw both: then
/// the entry comes as it does without a scan.
#[tokio::test]
async fn an_arm_after_the_scan_is_queued_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    change(&fake, |repo| repo.code_scanning = Some(3));
    set_queue(&fake, FakeQueue::Holds);
    let scanned = merge_states(&fake, 4).await;

    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();

    assert_eq!(scanned.last(), Some(&(MergeState::Clean, false)));
    assert_eq!(merge_states(&fake, 1).await, [(MergeState::Clean, true)]);
}

/// A rule that no check shows holds the head, also while the scan runs. Arming
/// again does not help, and a new head does.
#[tokio::test]
async fn a_held_head_is_blocked_with_every_check_green_until_a_push() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    merge_states(&fake, 1).await;
    change(&fake, |repo| {
        repo.code_scanning = Some(3);
        repo.prs[0].kept_out = KeptOut::Held;
    });
    set_queue(&fake, FakeQueue::Holds);
    let held = merge_states(&fake, 3).await;
    fake.disable_auto_merge(&pr_ref(1)).await.unwrap();
    fake.enable_auto_merge(&pr_ref(1), HEAD).await.unwrap();
    let armed_again = merge_states(&fake, 2).await;

    change(&fake, |repo| repo.code_scanning = None);
    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    let pushed = merge_states(&fake, 2).await;

    assert_eq!(held, [(MergeState::Blocked, false); 3]);
    assert_eq!(armed_again, [(MergeState::Blocked, false); 2]);
    assert_eq!(
        pushed,
        [(MergeState::Clean, false), (MergeState::Clean, true)]
    );
}

/// GitHub names no commit for an entry until it has built one.
#[tokio::test]
async fn an_entry_without_a_commit_waits_until_the_queue_names_one() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    set_queue(&fake, FakeQueue::NamesNoCommit);
    fake.observe(&repo(), "master", &[]).await.unwrap();

    assert_eq!(three_steps(&fake).await, [(true, PrState::Open); 3]);
    let seen = fake.observe(&repo(), "master", &[]).await.unwrap();
    assert_eq!(
        seen.prs[0].queue_entry,
        Some(QueueEntry {
            state: "QUEUED".into(),
            enqueued_at: Some("2000-07-01T00:00:00Z".into()),
            commit_sha: None,
        })
    );

    set_queue(&fake, FakeQueue::Runs);
    fake.observe(&repo(), "master", &[1]).await.unwrap();
    assert_eq!(
        fake.world().unwrap().repos[&repo()].prs[0].state,
        PrState::Merged
    );
}

/// A commit stays known after its branch moved on, as on GitHub.
#[tokio::test]
async fn a_status_is_taken_only_on_a_commit_that_the_repo_knows() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    let post = |sha: &str| {
        let (fake, repo, sha) = (&fake, repo(), sha.to_owned());
        async move {
            fake.post_status(&repo, &sha, StatusState::Success, "V-1")
                .await
        }
    };
    let unknown = Err(GitHubError::Api {
        status: 422,
        message: format!("no commit {MOVED}"),
    });

    assert_eq!(post(MOVED).await, unknown);
    assert_eq!(fake.review_status(&repo(), MOVED).await, Ok(None));
    fake.push(&repo(), "task/T-1", MOVED).unwrap();
    for sha in [HEAD, MOVED, BASE] {
        assert_eq!(post(sha).await, Ok(()), "{sha}");
    }
    three_steps(&fake).await;
    let merged = fake.world().unwrap().repos[&repo()].prs[0].clone();
    assert_eq!(post(&merged.merge_commit.unwrap()).await, Ok(()));
}

#[tokio::test]
async fn the_fake_takes_only_a_full_commit_id() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    let refused = GitHubError::Unsupported("\"master\" is not a full commit id".into());

    assert_eq!(
        fake.review_status(&repo(), "master").await,
        Err(refused.clone())
    );
    assert_eq!(
        fake.post_status(&repo(), "master", StatusState::Success, "")
            .await,
        Err(refused),
        "the commit comes first, as in the client"
    );
}

/// "If a check and a commit status have the same name, both must pass."
#[tokio::test]
async fn a_status_does_not_stand_in_for_a_check_of_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_and_unreviewed(&dir).await;
    set_ci(
        &fake,
        &[("ci", Conclusion::Success), ("review", Conclusion::Failure)],
    );
    post(&fake, HEAD, StatusState::Success).await;

    assert_eq!(three_steps(&fake).await, [(false, PrState::Open); 3]);
}

#[tokio::test]
async fn an_observation_holds_the_newest_status_of_each_context_on_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_and_unreviewed(&dir).await;
    post(&fake, HEAD, StatusState::Success).await;
    post(&fake, HEAD, StatusState::Failure).await;
    post(&fake, BASE, StatusState::Success).await;
    fake.with_world(|world| {
        let statuses = &mut world.repos.get_mut(&repo()).unwrap().statuses;
        statuses.get_mut(HEAD).unwrap().push(FakeStatus {
            context: "deploy".into(),
            state: "pending".into(),
            description: None,
        });
    })
    .unwrap();

    let snapshot = fake.observe(&repo(), "master", &[]).await.unwrap();

    let check = |name: &str, required, conclusion, run_id| Check {
        name: name.into(),
        required,
        conclusion,
        run_id,
    };
    assert_eq!(
        snapshot.prs[0].checks,
        [
            check("ci", true, Some(Conclusion::Success), Some(1)),
            check("deploy", false, None, None),
            check("review", true, Some(Conclusion::Failure), None),
        ]
    );
}

/// GitHub makes a new commit for each entry, also for the same head.
#[tokio::test]
async fn an_entry_that_the_queue_builds_again_has_another_commit() {
    let dir = tempfile::tempdir().unwrap();
    let fake = armed_at_head(&dir).await;
    fake.observe(&repo(), "master", &[]).await.unwrap();
    fake.observe(&repo(), "master", &[]).await.unwrap();
    let first = queue_commit(&fake).unwrap();

    fake.dequeue(&pr_ref(1)).await.unwrap();
    assert_eq!(queue_commit(&fake), None);
    let entry = fake.observe(&repo(), "master", &[]).await.unwrap().prs[0]
        .queue_entry
        .clone()
        .unwrap();

    let second = queue_commit(&fake);
    assert_eq!(entry.commit_sha, second);
    assert_ne!(second.unwrap(), first);
}

#[tokio::test]
async fn a_status_posted_twice_is_kept_twice_and_the_newest_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    let repo_name = repo();
    let read = || fake.review_status(&repo_name, HEAD);
    assert_eq!(read().await, Ok(None));

    post(&fake, HEAD, StatusState::Failure).await;
    post(&fake, HEAD, StatusState::Success).await;
    let once = read().await;
    post(&fake, HEAD, StatusState::Success).await;
    let twice = read().await;

    let success = Ok(Some(SeenStatus {
        context: "review".into(),
        state: Some(StatusState::Success),
        description: Some("V-1".into()),
    }));
    assert_eq!((once, twice), (success.clone(), success));
    let kept = |state: &str| FakeStatus {
        context: "review".into(),
        state: state.into(),
        description: Some("V-1".into()),
    };
    assert_eq!(
        fake.world().unwrap().repos[&repo()].statuses,
        BTreeMap::from([(
            HEAD.to_owned(),
            vec![kept("failure"), kept("success"), kept("success")]
        )])
    );
}

#[tokio::test]
async fn the_fake_refuses_a_long_description_as_the_client_does() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);

    let refused = fake
        .post_status(&repo(), HEAD, StatusState::Success, &"x".repeat(141))
        .await;

    assert_eq!(
        refused,
        Err(GitHubError::Unsupported(
            "a status description of 141 characters, at most 140".into()
        ))
    );
    assert_eq!(fake.review_status(&repo(), HEAD).await, Ok(None));
}

#[tokio::test]
async fn closing_a_pr_closes_an_open_one_and_leaves_a_merged_one() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_with_branches(&dir);
    fake.create_pr(&new_pr()).await.unwrap();
    let merge = fake.merge(&pr_ref(1), HEAD).await.unwrap();
    let merged = fake.world().unwrap();

    let answer = fake.close_pr(&pr_ref(1)).await;

    assert_eq!(
        answer,
        Ok(ClosedPr {
            head_sha: HEAD.into(),
            merge_commit: Some(merge),
        })
    );
    assert_eq!(fake.world().unwrap(), merged);

    fake.create_pr(&new_pr()).await.unwrap();
    let closed = Ok(ClosedPr {
        head_sha: HEAD.into(),
        merge_commit: None,
    });
    let reads = async || {
        let read = fake.arm_state(&pr_ref(2)).await.unwrap();
        (read.closed, read.is_merged())
    };
    assert_eq!(reads().await, (false, false));
    assert_eq!(fake.close_pr(&pr_ref(2)).await, closed);
    assert_eq!(reads().await, (true, false));
    assert_eq!(fake.close_pr(&pr_ref(2)).await, closed);
    let repo_now = fake.world().unwrap().repos[&repo()].clone();
    assert_eq!(repo_now.prs[1].state, PrState::Closed);
    assert_eq!(repo_now.branches["task/T-1"], HEAD, "the branch stays");
}

/// The core posts again unless the status it finds is exactly the one it
/// wants. The ruleset takes no other spelling of the context.
#[test]
fn a_seen_status_says_only_its_own_state_and_text_in_the_exact_context() {
    let seen = |context: &str, state, description: Option<&str>| SeenStatus {
        context: context.into(),
        state,
        description: description.map(Into::into),
    };
    let (success, failure) = (Some(StatusState::Success), Some(StatusState::Failure));

    for (seen, says) in [
        (seen("review", success, Some("V-1")), true),
        (seen("Review", success, Some("V-1")), false),
        (seen("review", failure, Some("V-1")), false),
        (seen("review", None, Some("V-1")), false),
        (seen("review", success, Some("V-2")), false),
        (seen("review", success, None), false),
    ] {
        assert_eq!(seen.says(StatusState::Success, "V-1"), says, "{seen:?}");
    }
}
