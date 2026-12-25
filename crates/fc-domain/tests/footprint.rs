//! F4-J53: the overlap gate compares paths as text, so a path that git writes
//! in another way would hold nobody and wait for nobody.

use fc_domain::model::Footprint;

fn of(files: &[&str]) -> Footprint {
    Footprint {
        files: files.iter().map(ToString::to_string).collect(),
        area: "docs".into(),
    }
}

#[test]
fn a_path_that_git_writes_in_another_way_is_refused_with_the_right_one() {
    let cases = [
        (
            "",
            "a footprint file is empty: write a path of the repo, such as src/a.rs",
        ),
        (
            "  ",
            "a footprint file is empty: write a path of the repo, such as src/a.rs",
        ),
        (
            " src/a.rs",
            "the footprint file ` src/a.rs` has spaces around it. Write `src/a.rs`",
        ),
        (
            "src\\a.rs",
            "the footprint file `src\\a.rs` has a \\, and a path of git has only /. Write `src/a.rs`",
        ),
        (
            "/src/a.rs",
            "the footprint file `/src/a.rs` starts with /, and a path begins at the root of the \
             repo. Write `src/a.rs`",
        ),
        (
            "src/",
            "the footprint file `src/` ends with /, which names no file. Write `src/**`",
        ),
        (
            "src//a.rs",
            "the footprint file `src//a.rs` has an empty part between two /. Write `src/a.rs`",
        ),
        (
            "./src/a.rs",
            "the footprint file `./src/a.rs` has the part . or .., and git writes a path without \
             them. Write `src/a.rs`",
        ),
        (
            "../a.rs",
            "the footprint file `../a.rs` has the part . or .., and git writes a path without \
             them. Write the path from the root of the repo",
        ),
        (
            "C:/repo/src/a.rs",
            "the footprint file `C:/repo/src/a.rs` starts with a drive letter. Write the path \
             from the root of the repo",
        ),
        (
            "/c:/repo/a.rs",
            "the footprint file `/c:/repo/a.rs` starts with /, and a path begins at the root of \
             the repo. Write the path from the root of the repo",
        ),
        (
            "c:\\repo\\a.rs",
            "the footprint file `c:\\repo\\a.rs` starts with a drive letter. Write the path from \
             the root of the repo",
        ),
        (
            "app/\\[id\\]/page.tsx",
            "the footprint file `app/\\[id\\]/page.tsx` has a \\, and a path of git has only /. \
             Write the path from the root of the repo",
        ),
    ];

    for (file, why) in cases {
        let footprint = of(&["src/b.rs", file]);
        assert_eq!(footprint.check(), Err(why.to_owned()), "{file:?}");
        assert_eq!(footprint.normalised().check(), Ok(()), "{file:?}");
    }
}

/// Its text is quoted, so that what follows a line break is no line of its own.
#[test]
fn a_path_with_a_line_break_is_refused_and_quoted() {
    for (file, quoted) in [
        ("a.rs\nb", "a.rs\\nb"),
        ("a\tb", "a\\tb"),
        ("a\u{2029}b", "a\\u{2029}b"),
        ("\u{202e}sr.a", "\\u{202e}sr.a"),
    ] {
        let why = format!(
            "the footprint file \"{quoted}\" has a line break or another control character"
        );
        assert_eq!(of(&["src/b.rs", file]).check(), Err(why));
    }
}

#[test]
fn a_path_as_git_writes_it_is_taken_and_kept() {
    let good = of(&[
        "src/a.rs",
        "Src/A b.rs",
        ".github/x..y",
        "src/**",
        "app/[id]/page.tsx",
        "a:b/c.rs",
        "1:/c.rs",
    ]);

    assert_eq!(good.check(), Ok(()));
    assert_eq!(good.normalised(), good);
}
