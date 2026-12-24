//! A head can hold more directories one in the other than a process may have
//! descriptors open, and its directory is removed all the same. The limit
//! belongs to the whole process, so this test has a binary to itself.

mod common;

use common::{Core, Host, git};
use fc_daemon::config::Config;
use fc_daemon::git::{prepare, remove_judged, worktree_path};
use fc_daemon::ledger::AttemptKey;
use fc_proto::hostlink::v1::Worktree;
use nix::sys::resource::{Resource, getrlimit, setrlimit};

/// Pushes a commit on the base to `branch`, with one file under `depth`
/// directories. Git makes it without a checkout.
fn push_deep(host: &Host, branch: &str, depth: usize) -> String {
    let seed = host.dir.path().join("seed");
    let file = format!("{}f", "d/".repeat(depth));
    let blob = git(&seed, &["hash-object", "-w", "README"]);
    let entry = format!("100644,{blob},{file}");
    git(&seed, &["update-index", "--add", "--cacheinfo", &entry]);
    let tree = git(&seed, &["write-tree"]);
    let parent = host.base_sha.as_str();
    let commit = git(&seed, &["commit-tree", &tree, "-p", parent, "-m", "deep"]);
    let refspec = format!("{commit}:refs/heads/{branch}");
    git(&seed, &["push", "-q", "origin", &refspec]);
    commit
}

#[tokio::test]
async fn a_head_deeper_than_the_limit_on_descriptors_leaves_no_directory() {
    let core = Core::start().await;
    let host = Host::new(&core);
    let cfg = Config::load(&host.config).unwrap();
    let head = push_deep(&host, "change", 1_990);
    let (_, hard) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    setrlimit(Resource::RLIMIT_NOFILE, 1_024, hard).unwrap();
    let key = AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    };
    let wt = Worktree {
        repo: host.remote.display().to_string(),
        base_branch: "main".into(),
        start_from_sha: head.clone(),
        task_id: "J-1".into(),
        judged_head: true,
        ..Worktree::default()
    };
    let dir = worktree_path(&cfg, "J-1", 1);

    prepare(&cfg, "!true", &key, &wt, || Ok(vec![]))
        .await
        .unwrap();
    let was_there = dir.join("head/d/d/d").exists();
    let kept = remove_judged(&cfg, &key).unwrap();

    assert_eq!((was_there, kept, dir.exists()), (true, None, false));

    // And the one of a placement that is refused after its checkout.
    git(&host.remote, &["update-ref", "refs/heads/main", &head]);
    let error = prepare(&cfg, "!true", &key, &wt, || Ok(vec![]))
        .await
        .unwrap_err();

    assert_eq!(
        (error.to_string().as_str(), dir.exists()),
        ("the head changes nothing against main", false)
    );
}
