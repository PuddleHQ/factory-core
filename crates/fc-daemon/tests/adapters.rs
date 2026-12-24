//! The `claude -p` argv, the version gate, and the credential helper as git
//! runs it.

use std::time::Duration;

use tokio::io::AsyncWriteExt;

use fc_daemon::cred::Creds;
use fc_daemon::ledger::AttemptKey;
use fc_daemon::runtime::{ancestor_memory_excludes, claude_args, parse_version};
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{
    Assign, Limits, TokenGrant, TokenRequest, ToolProfile, Worktree, daemon_msg::Body,
};

#[test]
fn the_claude_argv_follows_flow_5_section_4_1() {
    let assign = Assign {
        model: "claude-haiku-5-5".into(),
        result_schema_json: r#"{"type":"object"}"#.into(),
        limits: Some(Limits {
            turn_ceiling: 150,
            ..Limits::default()
        }),
        tools: Some(ToolProfile {
            tools: vec!["Read".into(), "Bash".into()],
            allow: vec!["Read".into(), "mcp__factory__brief_update".into()],
            deny: vec!["WebFetch".into(), "Bash(gh *)".into()],
        }),
        ..Assign::default()
    };
    let dir = std::path::Path::new("/s/runs/J-1.a1");
    let worktree = std::path::Path::new("/w/T-1/a1");
    let run = claude_args(&assign, dir, worktree, None);
    assert_eq!(
        run.join(" "),
        "-p --input-format stream-json --output-format stream-json --verbose --model claude-haiku-5-5 \
         --json-schema {\"type\":\"object\"} --max-turns 150 --setting-sources project,local \
         --settings {\"claudeMdExcludes\":[\
         \"/w/T-1/CLAUDE.md\",\"/w/T-1/CLAUDE.local.md\",\"/w/T-1/.claude/CLAUDE.md\",\
         \"/w/T-1/.claude/rules/**\",\"/w/T-1/AGENTS.md\",\"/w/T-1/.claude/AGENTS.md\",\
         \"/w/CLAUDE.md\",\"/w/CLAUDE.local.md\",\"/w/.claude/CLAUDE.md\",\
         \"/w/.claude/rules/**\",\"/w/AGENTS.md\",\"/w/.claude/AGENTS.md\"],\
         \"env\":{\"CLAUDE_CODE_DISABLE_AUTO_MEMORY\":\"1\"}} \
         --mcp-config /s/runs/J-1.a1/mcp.json --strict-mcp-config --permission-mode dontAsk --tools Read,Bash \
         --allowedTools Read,mcp__factory__brief_update --disallowedTools WebFetch,Bash(gh *)"
    );
    let resume = claude_args(&assign, dir, worktree, Some("sess-1"));
    assert_eq!(resume[10..12], ["--max-turns".to_owned(), "3".to_owned()]);
    assert_eq!(
        resume[resume.len() - 2..],
        ["--resume".to_owned(), "sess-1".to_owned()]
    );
}

/// A run that judges a head loads no settings file, so no hook, and no
/// instruction file of the head at any depth.
#[test]
fn the_claude_argv_of_a_judged_head_loads_nothing_from_the_checkout() {
    let mut assign = Assign {
        model: "m".into(),
        result_schema_json: "{}".into(),
        worktree: Some(Worktree {
            judged_head: true,
            ..Worktree::default()
        }),
        tools: Some(ToolProfile {
            tools: vec!["Read".into(), "Glob".into(), "Grep".into()],
            ..ToolProfile::default()
        }),
        ..Assign::default()
    };

    let run = claude_args(
        &assign,
        std::path::Path::new("/s/runs/J-1.a1"),
        std::path::Path::new("/w/a1"),
        None,
    );

    assert_eq!(
        run.join(" "),
        "-p --input-format stream-json --output-format stream-json --verbose --model m \
         --json-schema {} --max-turns 0 --setting-sources  \
         --settings {\"claudeMdExcludes\":[\
         \"/w/CLAUDE.md\",\"/w/CLAUDE.local.md\",\"/w/.claude/CLAUDE.md\",\
         \"/w/.claude/rules/**\",\"/w/AGENTS.md\",\"/w/.claude/AGENTS.md\",\
         \"/w/a1/**/CLAUDE.md\",\"/w/a1/**/CLAUDE.local.md\",\"/w/a1/**/.claude/CLAUDE.md\",\
         \"/w/a1/**/.claude/rules/**\",\"/w/a1/**/AGENTS.md\",\"/w/a1/**/.claude/AGENTS.md\"],\
         \"env\":{\"CLAUDE_CODE_DISABLE_AUTO_MEMORY\":\"1\"},\
         \"permissions\":{\"blockReadsOutsideWorkingDirectories\":true}} \
         --mcp-config /s/runs/J-1.a1/mcp.json --strict-mcp-config --permission-mode dontAsk \
         --tools Read,Glob,Grep"
    );
    assert_eq!(run[13], "");

    // A run that reads a branch gets the same.
    assign.worktree = Some(Worktree {
        read_branch: "main".into(),
        ..Worktree::default()
    });
    let (attempt_dir, dir) = ("/s/runs/J-1.a1".as_ref(), "/w/a1".as_ref());
    assert_eq!(claude_args(&assign, attempt_dir, dir, None), run);
}

#[test]
fn a_worktree_under_home_excludes_the_home_claude_md_and_nothing_inside_the_worktree() {
    let excludes = ancestor_memory_excludes(std::path::Path::new("/home/op/work/T-1/a1"));

    assert!(excludes.contains(&"/home/op/.claude/CLAUDE.md".to_owned()));
    assert!(excludes.contains(&"/home/op/CLAUDE.md".to_owned()));
    assert!(excludes.contains(&"/home/CLAUDE.md".to_owned()));
    assert_eq!(excludes.len(), 4 * 6, "four ancestors below the root");
    assert!(
        excludes
            .iter()
            .all(|e| !e.starts_with("/home/op/work/T-1/a1/")),
        "the repo's own CLAUDE.md still loads: {excludes:?}"
    );
    assert!(
        excludes
            .iter()
            .all(|e| !e.starts_with("/CLAUDE") && !e.starts_with("/.claude"))
    );
}

#[test]
fn no_tools_is_an_empty_tools_flag() {
    let args = claude_args(
        &Assign::default(),
        std::path::Path::new("/d"),
        std::path::Path::new("/w"),
        None,
    );
    assert_eq!(
        args[args.len() - 2..],
        ["--tools".to_owned(), String::new()]
    );
}

#[test]
fn the_version_is_read_from_claude_version_output() {
    assert_eq!(parse_version("2.1.353 (Claude Code)"), Some((2, 1, 353)));
    assert_eq!(
        parse_version("2.1.326 (Claude Code)").map(|v| v >= fc_daemon::runtime::CLAUDE_MIN_VERSION),
        Some(false)
    );
    assert_eq!(parse_version("command not found"), None);
}

#[tokio::test]
async fn git_gets_the_token_through_the_helper_and_the_spool_never_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let outbox = Outbox::new(Spool::open(&dir.path().join("spool"), "boot-a").unwrap());
    let creds = Creds::new(outbox.clone());
    let socket = dir.path().join("cred.sock");
    let serving = creds.clone();
    let sock = socket.clone();
    tokio::spawn(async move { serving.serve(&sock).await });
    creds.grant(&TokenGrant {
        job_id: "J-1".into(),
        attempt: 1,
        token: "tok-secret-123".into(),
        expires_at: None,
    });
    while !socket.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let key = AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    };
    let helper = fc_daemon::git::helper_command(
        std::path::Path::new(env!("CARGO_BIN_EXE_factory-daemon")),
        &socket,
        &key,
    );
    let mut child = tokio::process::Command::new("git")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            &format!("credential.helper={helper}"),
            "credential",
            "fill",
        ])
        .current_dir(dir.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\n\n")
        .await
        .unwrap();
    let out = child.wait_with_output().await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "protocol=https\nhost=github.com\nusername=x-access-token\npassword=tok-secret-123\n"
    );
    let sent = outbox.spool().after(&|_| 0);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].body,
        Some(Body::TokenRequest(TokenRequest {
            job_id: "J-1".into(),
            attempt: 1
        }))
    );
    for f in std::fs::read_dir(dir.path().join("spool")).unwrap() {
        assert!(
            !std::fs::read_to_string(f.unwrap().path())
                .unwrap()
                .contains("tok-secret-123")
        );
    }
}
