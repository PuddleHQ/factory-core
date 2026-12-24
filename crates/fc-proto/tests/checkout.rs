//! `checkout::check_files` at its edges, and which runs only read.

use fc_proto::checkout::check_files;
use fc_proto::hostlink::v1::{TextFile, Worktree};

fn file(name: &str, text: &str) -> TextFile {
    TextFile {
        name: name.into(),
        text: text.into(),
    }
}

#[test]
fn plain_names_pass_with_any_text() {
    let files = [
        file("question.txt", "| @/etc/passwd\n"),
        file("2-Brief_of-T-1.txt", ""),
        file(&format!("{}.txt", "n".repeat(96)), "x"),
    ];

    assert_eq!(check_files(&files), Ok(()));
    assert_eq!(check_files(&[]), Ok(()));
}

/// Such a name leaves the directory, takes the place of the checkout, is a file
/// the runtime reads by itself, or is no name of a file at all.
#[test]
fn a_name_that_is_not_plain_is_refused_and_not_repeated() {
    let long = format!("{}.txt", "n".repeat(97));
    for name in [
        "",
        ".txt",
        "../out.txt",
        "/etc/cron.txt",
        "head/README.txt",
        "head",
        "base.diff",
        "CLAUDE.md",
        ".mcp.json",
        "-rf.txt",
        "a.b.txt",
        "a b.txt",
        "a\0.txt",
        "a\n.txt",
        "é.txt",
        "A.TXT",
        &long,
    ] {
        assert_eq!(
            check_files(&[file("ok.txt", ""), file(name, "")]),
            Err(
                "the name of file 2 must be letters, digits, '-' or '_' and then '.txt', \
                 starting with a letter or a digit, and at most 100 bytes"
                    .to_owned()
            ),
            "{name:?}"
        );
    }
}

#[test]
fn a_name_is_used_once_and_is_not_one_of_the_daemon() {
    assert_eq!(
        check_files(&[file("a.txt", "1"), file("b.txt", "2"), file("a.txt", "3")]),
        Err("file 3 has the name of one before it".into())
    );
    assert_eq!(
        check_files(&[file("last-failure.txt", "x")]),
        Err("file 1 has the name of the daemon's own last-failure.txt".into())
    );
}

#[test]
fn the_files_are_at_most_16_and_4_mib_with_their_names() {
    let many =
        |n: usize| -> Vec<TextFile> { (0..n).map(|i| file(&format!("f{i}.txt"), "")).collect() };
    // "a.txt" and "b.txt" are ten of the bytes.
    let of = |bytes: usize| [file("a.txt", "x"), file("b.txt", &"x".repeat(bytes - 11))];

    assert_eq!(check_files(&many(16)), Ok(()));
    assert_eq!(
        check_files(&many(17)),
        Err("17 files, and a checkout has at most 16 beside it".into())
    );
    assert_eq!(check_files(&of(4_194_304)), Ok(()));
    assert_eq!(
        check_files(&of(4_194_305)),
        Err("the files have 4194305 bytes, and all of them together may have 4194304".into())
    );
}

#[test]
fn a_run_that_judges_a_head_or_reads_a_branch_only_reads() {
    let worker = Worktree {
        branch: "task/T-1".into(),
        ..Worktree::default()
    };
    let judges = Worktree {
        judged_head: true,
        ..Worktree::default()
    };
    let reads = Worktree {
        read_branch: "main".into(),
        ..Worktree::default()
    };

    assert_eq!(
        [worker, judges, reads].map(|wt| wt.only_reads()),
        [false, true, true]
    );
}
