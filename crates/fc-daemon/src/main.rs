//! `factory-daemon run --config <file>`, the git credential helper mode
//! `factory-daemon git-credential --socket <s> --job <id> --attempt <n> <op>`,
//! `factory-daemon exec <marker> <program> <arg>...`, which runs a runtime (flow
//! 5 §7.6), and the daemon-local MCP server `factory-daemon mcp --socket <s> --job <id>
//! --attempt <n>` (flow 5 §3.11).

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, bail};

fn flag(args: &[String], name: &str) -> anyhow::Result<String> {
    args.windows(2)
        .find_map(|w| match w {
            [key, value] if key == name => Some(value.clone()),
            _ => None,
        })
        .with_context(|| format!("missing {name}"))
}

fn main() -> anyhow::Result<()> {
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    match raw.as_slice() {
        [mode, marker, program, args @ ..] if mode == "exec" => {
            std::process::exit(fc_daemon::reaper::exec(marker, program, args)?);
        }
        [mode, program, args @ ..] if mode == "exec-unblocked" => {
            let failed = fc_daemon::reaper::unblocked(program, args);
            return Err(failed).with_context(|| format!("starting {}", program.display()));
        }
        _ => {}
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => {
            let cfg = fc_daemon::config::Config::load(&PathBuf::from(flag(&args, "--config")?))?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let stopped = runtime.block_on(fc_daemon::link::run(cfg));
            // A read of `/proc` on a blocking thread can be stuck in the
            // kernel, and dropping the runtime would wait for it.
            runtime.shutdown_background();
            stopped
        }
        Some("git-credential") => {
            let op = args.last().cloned().unwrap_or_default();
            let attempt = flag(&args, "--attempt")?.parse().context("--attempt")?;
            fc_daemon::cred::helper_main(
                &PathBuf::from(flag(&args, "--socket")?),
                &flag(&args, "--job")?,
                attempt,
                &op,
            )?;
            Ok(())
        }
        Some("mcp") => {
            let attempt = flag(&args, "--attempt")?.parse().context("--attempt")?;
            fc_daemon::mcp::mcp_main(
                &PathBuf::from(flag(&args, "--socket")?),
                &flag(&args, "--job")?,
                attempt,
            )?;
            Ok(())
        }
        _ => bail!(
            "usage: factory-daemon run --config <file> | exec <marker> <program> <arg>... | git-credential --socket <s> --job <id> --attempt <n> <op> | mcp --socket <s> --job <id> --attempt <n>"
        ),
    }
}
