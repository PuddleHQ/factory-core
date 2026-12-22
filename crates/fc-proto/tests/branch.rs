//! `branch::check` against `git check-ref-format --branch`, and the names it
//! refuses although git takes them.

use fc_proto::branch::{MAX_BYTES, check};
use std::process::Command;

fn refusal(name: &str) -> String {
    let error = check(name).expect_err(name);
    let (said, why) = error
        .split_once(" is not a branch name the factory takes: it ")
        .expect(&error);
    assert_eq!(said, format!("{name:?}"));
    why.to_owned()
}

fn git_takes(name: &str) -> bool {
    Command::new("git")
        .args(["check-ref-format", "--branch", name])
        .output()
        .expect("git runs")
        .status
        .success()
}

const PARTS: &str = "has a part between '/' that is empty, starts with '.' or ends with '.lock'";
const DOTS: &str = "ends with '.', or has '..' or '@{'";
const GIT_CHARS: &str = "has a control character, a space or one of ~ ^ : ? * [ \\";
const SHELL_CHARS: &str = "has one of | & ; < > ( ) $ ` \" ', which a shell reads";

#[test]
fn a_name_git_takes_passes() {
    let longest = "b".repeat(MAX_BYTES);
    for name in [
        "main",
        "release/1.2",
        "release+1",
        "a@b",
        "v1,2=x%#!",
        "{curly}",
        "ünïcode/分支",
        "lock",
        "a.lockb",
        "HEADS",
        "a-",
        "x@",
        longest.as_str(),
    ] {
        assert_eq!(check(name), Ok(()), "{name}");
        assert!(git_takes(name), "git refuses {name}");
    }
}

#[test]
fn a_name_git_refuses_is_refused_with_the_rule_it_breaks() {
    for (name, why) in [
        ("", "is empty"),
        ("-b", "starts with '-'"),
        ("HEAD", "is a name git reads as HEAD"),
        ("/a", PARTS),
        ("a/", PARTS),
        ("a//b", PARTS),
        (".a", PARTS),
        ("a/.b", PARTS),
        ("a.lock", PARTS),
        ("a.lock/b", PARTS),
        ("a/..", PARTS),
        ("a.", DOTS),
        ("a..b", DOTS),
        ("a@{b", DOTS),
        ("a b", GIT_CHARS),
        ("a~b", GIT_CHARS),
        ("a^b", GIT_CHARS),
        ("a:b", GIT_CHARS),
        ("a?b", GIT_CHARS),
        ("a*b", GIT_CHARS),
        ("a[b", GIT_CHARS),
        ("a\\b", GIT_CHARS),
        ("a\tb", GIT_CHARS),
        ("a\u{7f}b", GIT_CHARS),
    ] {
        assert_eq!(refusal(name), why, "{name:?}");
        assert!(!git_takes(name), "git takes {name:?}");
    }
}

/// Git takes these. The factory does not: a ref longer than a file name, the
/// one-character alias of HEAD, and what a shell would read.
#[test]
fn a_name_git_takes_and_the_factory_does_not_is_refused() {
    let too_long = "b".repeat(MAX_BYTES + 1);
    let mut cases = vec![
        (too_long.as_str(), "is longer than 255 bytes"),
        ("@", "is a name git reads as HEAD"),
        ("a\u{9b}b", GIT_CHARS),
    ];
    let shell = [
        "a|b", "a&b", "a;b", "a<b", "a>b", "a(b", "a)b", "a$b", "a`b", "a\"b", "a'b",
    ];
    cases.extend(shell.map(|name| (name, SHELL_CHARS)));
    for (name, why) in cases {
        assert_eq!(refusal(name), why, "{name:?}");
        assert!(git_takes(name), "git refuses {name:?}");
    }
}
