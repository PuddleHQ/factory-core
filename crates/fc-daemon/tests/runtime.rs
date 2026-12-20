//! The `claude-cli` adapter: the version gate, the command and environment
//! it starts, and how the binary is found (configured, on `PATH`, or behind
//! a mise shim), as the daemon reports it at register.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::*;
use fc_daemon::config::RuntimeConfig;
use fc_daemon::runtime::{ClaudeCli, Runtime, claude_args};
use fc_proto::hostlink::v1::{Assign, RuntimeInfo};

fn script(path: &Path, body: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.canonicalize().unwrap()
}

fn claude_printing(dir: &Path, version: &str) -> PathBuf {
    script(&dir.join("claude"), &format!("echo '{version}'"))
}

fn detect(bin: &Path) -> ClaudeCli {
    ClaudeCli::detect(&RuntimeConfig {
        enabled: true,
        bin: Some(bin.to_owned()),
        slots: 3,
    })
}

fn info(available: bool, version: &str, detail: String) -> RuntimeInfo {
    RuntimeInfo {
        runtime: "claude-cli".into(),
        version: version.into(),
        available,
        slots: 3,
        probe_detail: detail,
    }
}

#[test]
fn claude_from_2_1_348_on_is_available_and_older_or_unreadable_is_not() {
    let detected = |version: &str| {
        let dir = tempfile::tempdir().unwrap();
        let bin = claude_printing(dir.path(), version);
        (detect(&bin).info().clone(), bin.display().to_string())
    };
    let (at_min, bin) = detected("2.1.348 (Claude Code)");
    assert_eq!(at_min, info(true, "2.1.348", bin));
    let (newer, bin) = detected("2.2.0 (Claude Code)");
    assert_eq!(newer, info(true, "2.2.0", bin));
    let (older, bin) = detected("2.1.347 (Claude Code)");
    assert_eq!(
        older,
        info(false, "2.1.347", format!("{bin} is older than 2.1.348"))
    );
    let (garbled, bin) = detected("Claude Code");
    assert_eq!(
        garbled,
        info(
            false,
            "",
            format!("{bin} --version answered \"Claude Code\"")
        )
    );
    let missing = detect(Path::new("/nonexistent/claude"));
    assert_eq!(
        missing.info(),
        &info(false, "", "claude not found".to_owned())
    );
}

#[test]
fn the_adapter_runs_the_resolved_binary_with_the_claude_argv_and_the_retry_watchdog() {
    let dir = tempfile::tempdir().unwrap();
    let bin = claude_printing(dir.path(), "2.1.353 (Claude Code)");
    let link = dir.path().join("links/claude");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&bin, &link).unwrap();
    let cli = detect(&link);
    let assign = Assign {
        model: "claude-haiku-5-5".into(),
        ..Assign::default()
    };
    let (attempt_dir, worktree) = (Path::new("/s/runs/J-1.a1"), Path::new("/w/T-1/a1"));
    for resume in [None, Some("sess-1")] {
        let cmd = cli.command(&assign, attempt_dir, worktree, resume);
        let cmd = cmd.as_std();
        assert_eq!(cmd.get_program(), bin.as_os_str());
        assert_eq!(
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            claude_args(&assign, attempt_dir, worktree, resume)
        );
    }
    assert_eq!(cli.env(), [("CLAUDE_CODE_RETRY_WATCHDOG", "1".into())]);
}

/// The `claude-cli` runtime a daemon with `PATH` set to `path` registers.
async fn registered(runtime_table: &str, path: &str) -> RuntimeInfo {
    let mut core = Core::start().await;
    let host = Host::with_config(&core, runtime_table);
    let log = std::fs::File::create(host.dir.path().join("daemon.log")).unwrap();
    let _daemon = Daemon(
        Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
            .args(["run", "--config", &host.config.to_string_lossy()])
            .env("PATH", path)
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let (reg, _) = core.register().await;
    let [rt] = &reg.runtimes[..] else {
        panic!("runtimes {:?}", reg.runtimes)
    };
    rt.clone()
}

fn available(bin: &Path) -> RuntimeInfo {
    RuntimeInfo {
        runtime: "claude-cli".into(),
        version: "2.1.353".into(),
        available: true,
        slots: 1,
        probe_detail: bin.display().to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_is_found_on_the_path_and_a_mise_shim_is_resolved_with_mise() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let real = claude_printing(&d.join("real"), "2.1.353 (Claude Code)");
    script(
        &d.join("tools/mise"),
        &format!("[ \"$*\" = 'which claude' ] && echo {}", real.display()),
    );
    let plain = claude_printing(&d.join("bin"), "2.1.353 (Claude Code)");
    // The shim answers an old version: only the binary behind it counts.
    claude_printing(&d.join("shims"), "1.0.0 (Claude Code)");
    let path = |dirs: &[&str]| {
        dirs.iter()
            .map(|p| d.join(p).display().to_string())
            .collect::<Vec<_>>()
            .join(":")
    };

    let on_path = registered("[runtimes.claude-cli]\n", &path(&["empty", "bin", "tools"])).await;
    assert_eq!(on_path, available(&plain));

    let shim = registered("[runtimes.claude-cli]\n", &path(&["shims", "tools"])).await;
    assert_eq!(shim, available(&real));

    // A configured link to mise itself is a shim too.
    let mise_link = d.join("links/claude");
    std::fs::create_dir_all(mise_link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(d.join("tools/mise"), &mise_link).unwrap();
    let linked = registered(
        &format!("[runtimes.claude-cli]\nbin = \"{}\"\n", mise_link.display()),
        &path(&["tools"]),
    )
    .await;
    assert_eq!(linked, available(&real));

    let none = registered("[runtimes.claude-cli]\n", &path(&["empty", "tools"])).await;
    assert_eq!(
        none,
        RuntimeInfo {
            runtime: "claude-cli".into(),
            slots: 1,
            probe_detail: "claude not found".into(),
            ..RuntimeInfo::default()
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fake_runtime_writes_coverage_counters_where_the_daemon_does() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let seen = scripts.path().join("profile-file");
    // Stands in for the fake: records the variable, then ends like a run
    // without a result.
    let fake = script(
        &scripts.path().join("fake"),
        &format!(
            "read -r prompt; printf '%s' \"${{LLVM_PROFILE_FILE-unset}}\" > {}",
            seen.display()
        ),
    );
    let host = Host::with_config(
        &core,
        &format!("[runtimes.fake]\nbin = \"{}\"\n", fake.display()),
    );
    // A coverage run keeps its own value, so the daemon's counters still count.
    let profile = std::env::var("LLVM_PROFILE_FILE")
        .unwrap_or_else(|_| "/nonexistent/fc-%p.profraw".to_owned());
    let log = std::fs::File::create(host.dir.path().join("daemon.log")).unwrap();
    let _daemon = Daemon(
        Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
            .args(["run", "--config", &host.config.to_string_lossy()])
            .env("LLVM_PROFILE_FILE", &profile)
            .env("TMUX_TMPDIR", host.dir.path())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    link.send(1, host.assign("J-env", "T-env", &serde_json::json!({})))
        .await;
    link.until(is_terminal).await;
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), profile);
}
