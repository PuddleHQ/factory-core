//! `wire::check` at its edges: what a command may name, and what it may
//! leave out.

use fc_daemon::wire::check;
use fc_proto::hostlink::v1::{Assign, TextFile, Worktree, core_msg::Body};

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
            ..Worktree::default()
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

/// What is wrong with a checkout to read of the job `J-1` after `change`.
fn read_checkout(change: impl Fn(&mut Worktree)) -> Result<(), String> {
    let mut worktree = Worktree {
        repo: "/srv/remote.git".into(),
        base_branch: "main".into(),
        task_id: "J-1".into(),
        read_branch: "task/T-1".into(),
        last_failure: "invalid-result\n".into(),
        files: vec![TextFile {
            name: "question.txt".into(),
            text: "?".into(),
        }],
        ..Worktree::default()
    };
    change(&mut worktree);
    check(&Body::Assign(Assign {
        job_id: "J-1".into(),
        attempt: 1,
        worktree: Some(worktree),
        ..Assign::default()
    }))
}

#[test]
fn a_checkout_to_read_names_a_branch_and_nothing_of_another_placement() {
    let changes: [fn(&mut Worktree); 5] = [
        |wt| wt.judged_head = true,
        |wt| wt.branch = "task/T-1".into(),
        |wt| wt.start_from_sha = "a".repeat(40),
        |wt| wt.previous_verdict = "V-1".into(),
        |wt| wt.task_text = "T-1".into(),
    ];

    assert_eq!(read_checkout(|_| ()), Ok(()));
    for (n, change) in changes.into_iter().enumerate() {
        assert_eq!(
            read_checkout(change),
            Err("a checkout to read names its branch and its files only".into()),
            "change {n}"
        );
    }
    assert_eq!(
        read_checkout(|wt| wt.read_branch = "-x".into()),
        Err("read_branch \"-x\" is not a branch name the factory takes: it starts with '-'".into())
    );
}

/// The placement deletes what is in its directory, and `T-1/a1` can hold the
/// uncommitted work of a run.
#[test]
fn a_checkout_to_read_is_not_placed_in_the_directory_of_a_task() {
    assert_eq!(
        read_checkout(|wt| wt.task_id = "T-1".into()),
        Err("a checkout to read is placed for its job \"J-1\", not for \"T-1\"".into())
    );
}

#[test]
fn the_files_of_a_checkout_to_read_and_of_a_worktree_are_held_to_one_rule() {
    let out = |wt: &mut Worktree| wt.files[0].name = "../question.txt".into();
    let on_a_branch = |wt: &mut Worktree| {
        wt.read_branch = String::new();
        wt.branch = "task/T-1".into();
    };
    let refused = Err(
        "the name of file 1 must be letters, digits, '-' or '_' and then '.txt', \
         starting with a letter or a digit, and at most 100 bytes"
            .to_owned(),
    );

    assert_eq!(read_checkout(out), refused);
    assert_eq!(read_checkout(on_a_branch), Ok(()));
    assert_eq!(
        read_checkout(|wt| {
            on_a_branch(wt);
            out(wt);
        }),
        refused
    );
}

#[test]
fn a_judged_head_with_a_list_of_files_is_refused() {
    let judged = |wt: &mut Worktree| {
        wt.read_branch = String::new();
        wt.judged_head = true;
        wt.start_from_sha = "a".repeat(40);
    };

    assert_eq!(
        read_checkout(judged),
        Err("a judged head has no list of files".into())
    );
    assert_eq!(
        read_checkout(|wt| {
            judged(wt);
            wt.files.clear();
        }),
        Ok(())
    );
}
