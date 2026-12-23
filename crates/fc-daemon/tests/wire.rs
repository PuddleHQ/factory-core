//! `wire::check` at its edges: what a command may name, and what it may
//! leave out.

use fc_daemon::wire::check;
use fc_proto::hostlink::v1::{Assign, Worktree, core_msg::Body};

fn assign(job: &str, base_branch: &str, start_from_sha: &str) -> Body {
    Body::Assign(Assign {
        job_id: job.into(),
        attempt: 1,
        worktree: Some(Worktree {
            repo: "/srv/remote.git".into(),
            branch: "task/T-1".into(),
            start_from_sha: start_from_sha.into(),
            task_id: "T-1".into(),
            base_branch: base_branch.into(),
            judged_head: false,
            last_failure: String::new(),
            previous_verdict: String::new(),
            task_text: String::new(),
        }),
        ..Assign::default()
    })
}

#[test]
fn an_assign_with_plain_names_passes() {
    assert_eq!(check(&assign("J-1", "main", "")), Ok(()));
    assert_eq!(check(&assign("J-1", "release/1.2", "0a1B2c")), Ok(()));
}

/// The placement names a missing integration branch; the check leaves an
/// empty one to it.
#[test]
fn an_assign_with_no_base_branch_is_left_to_the_placement() {
    assert_eq!(check(&assign("J-1", "", "")), Ok(()));
}

#[test]
fn a_name_is_at_most_a_hundred_characters() {
    let rule = "must be letters, digits, '-', '_' or '.', starting with a letter or a digit";
    let longest = "j".repeat(100);
    let too_long = "j".repeat(101);

    assert_eq!(check(&assign(&longest, "main", "")), Ok(()));
    assert_eq!(
        check(&assign(&too_long, "main", "")),
        Err(format!("job_id {too_long:?} {rule}"))
    );
}

#[test]
fn a_start_commit_is_hex_of_at_most_64_characters() {
    let sha256 = "a".repeat(64);
    let too_long = "a".repeat(65);

    assert_eq!(check(&assign("J-1", "main", &sha256)), Ok(()));
    assert_eq!(
        check(&assign("J-1", "main", &too_long)),
        Err(format!("start_from_sha {too_long:?} is not a commit id"))
    );
    assert_eq!(
        check(&assign("J-1", "main", "zz")),
        Err("start_from_sha \"zz\" is not a commit id".into())
    );
}

/// The integration branch is a name of the repo's own choosing. The check
/// once took only letters, digits, `-`, `_` and `.`, so every `Assign` for a
/// repo on `release+1` was answered with a `Reject`.
#[test]
fn a_base_branch_may_be_any_branch_name_git_takes_that_needs_no_quoting() {
    for name in [
        "release+1",
        "rel/2026.12",
        "feature/@me",
        "v1,2=x%#",
        "ünïcode",
    ] {
        assert_eq!(check(&assign("J-1", name, "")), Ok(()), "{name}");
    }
}

#[test]
fn a_branch_git_refuses_or_the_shell_reads_is_refused_with_its_field() {
    assert_eq!(
        check(&assign("J-1", "-upload-pack=x", "")),
        Err("base_branch \"-upload-pack=x\" is not a branch name the factory takes: it starts with '-'".into())
    );
    assert_eq!(
        check(&assign("J-1", "main/../x", "")),
        Err("base_branch \"main/../x\" is not a branch name the factory takes: it has a part between '/' that is empty, starts with '.' or ends with '.lock'".into())
    );
    assert_eq!(
        check(&assign("J-1", "it's", "")),
        Err("base_branch \"it's\" is not a branch name the factory takes: it has one of | & ; < > ( ) $ ` \" ', which a shell reads".into())
    );
}

/// A run that judges a head is given the commit and no branch, so that no
/// branch of the remote can stand in for the commit.
#[test]
fn a_judged_head_names_its_commit_and_no_branch() {
    let judged = |branch: &str, start_from_sha: &str| {
        let Body::Assign(mut assign) = assign("J-1", "main", start_from_sha) else {
            unreachable!("assign() makes an Assign");
        };
        let worktree = assign.worktree.as_mut().unwrap();
        worktree.branch = branch.into();
        worktree.judged_head = true;
        check(&Body::Assign(assign))
    };
    let refused = Err("a judged head names its commit and no branch".to_owned());

    let whole = "0a1B2c3d".repeat(5);
    assert_eq!(judged("", &whole), Ok(()));
    assert_eq!(judged("review/J-1", &whole), refused);
    assert_eq!(judged("", ""), refused);
    for part in [&whole[..39], &format!("{whole}0")] {
        assert_eq!(
            judged("", part),
            Err(format!(
                "start_from_sha {part:?} is not a whole commit id of 40 hex digits"
            ))
        );
    }
    let no_hex = "z".repeat(40);
    assert_eq!(
        judged("", &no_hex),
        Err(format!("start_from_sha {no_hex:?} is not a commit id"))
    );
}
