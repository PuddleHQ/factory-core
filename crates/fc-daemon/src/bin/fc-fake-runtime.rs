//! A scripted stand-in for `claude -p` (tests only). It reads the first
//! stream-json user message from stdin; its content is the script:
//!
//! ```json
//! {"spawn_log": "/path", "steps": [...], "resume_steps": [...]}
//! ```
//!
//! A prompt the core renders itself has no room for a script. When the
//! content is not JSON, the script is the file `fake-script.json` of the
//! judged head, or of the worktree of a run that writes. A test commits it to
//! the head that the job checks out.
//!
//! Steps: `{"emit": <stream-json event>}`, `{"replay": "<fixture.jsonl>"}`,
//! `{"await": "/path"}` (replays the file once it is there),
//! `{"commit_push": {"file": "f", "content": "c", "message": "m"}}`,
//! `{"read_stdin": "/path"}` (waits for the next user message and appends its
//! content to the file), `{"sleep_ms": n}`, `{"hang": true}`, `{"exit": code}`,
//! `{"mcp_call": {"tool": "brief_update", "arguments": {...}, "log": "/path"}}`
//! (starts the `factory` server of `<state-dir>/mcp.json`, initializes it,
//! calls the tool and appends the tool's text to `log`). Like `claude -p`,
//! after it emits a `result` it waits for stdin to close before exiting 0.
//! With `"ends_in_ms": n` beside the steps, it ends that long after a SIGTERM.
//! Run with `--resume <session>`, it plays `resume_steps` of the saved script.
//! In the paths of `spawn_log` and `await`, `{run}` is the name of the attempt, as
//! `J-4.a1`. So runs that play the same script each have files of their own.
//! A `replay` from a pipe and an `await` end after 5 minutes: the test is gone.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use fc_proto::judged::CHECKOUT;
use nix::sys::signal::{Signal, raise};
use serde_json::Value;
use tokio::signal::unix::{SignalKind, signal};

/// `--hide <pid file> <end file>`: hides the environment of this process, as
/// `ssh-agent` does, writes its pid, and runs until the end file is there or
/// its directory is gone, for 3 minutes at most.
fn hide(pid_file: &Path, end: &Path) {
    nix::sys::prctl::set_dumpable(false).expect("prctl");
    let part = pid_file.with_extension("part");
    std::fs::write(&part, std::process::id().to_string()).expect("pid file");
    std::fs::rename(&part, pid_file).expect("pid file");
    for _ in 0..3600 {
        if end.exists() || !pid_file.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// From now on this process ends `wait` after a SIGTERM, and not at once.
fn end_slowly(wait: Duration) {
    let (ready, is_ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime.expect("a runtime").block_on(async {
            let mut term = signal(SignalKind::terminate()).expect("a SIGTERM handler");
            ready.send(()).expect("main waits");
            term.recv().await;
        });
        // No condition to wait for: the time that this process takes to end.
        std::thread::sleep(wait);
        raise(Signal::SIGKILL).expect("a signal to this process");
    });
    is_ready.recv().expect("the handler is there");
}

/// Longer than any test takes. A run whose test was killed ends by itself then.
const TEST_MAX: Duration = Duration::from_secs(300);

/// What the file `path` holds, once it is there if it `comes_later`. The read of a
/// pipe lasts until somebody wrote to it, so another thread does it.
fn read_in_time(path: String, comes_later: bool) -> String {
    let (send, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while comes_later && !Path::new(&path).exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        send.send(std::fs::read_to_string(path)).ok();
    });
    let said = said
        .recv_timeout(TEST_MAX)
        .expect("the test says something");
    said.expect("fixture")
}

/// Appends `line` to the file `log`.
fn append(log: &str, line: &str) {
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).append(true).open(log);
    writeln!(file.expect("log"), "{line}").expect("log");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "--hide" {
        return hide(Path::new(&args[2]), Path::new(&args[3]));
    }
    let arg = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let state_dir = PathBuf::from(arg("--state-dir").expect("--state-dir"));
    let saved = state_dir.join("fake-script.json");

    let mut stdin = std::io::stdin().lock();
    let mut first = String::new();
    stdin.read_line(&mut first).expect("stdin");
    let msg: Value = serde_json::from_str(&first).expect("a stream-json user message");
    let (script, steps_key) = if arg("--resume").is_some() {
        (
            serde_json::from_slice::<Value>(&std::fs::read(&saved).expect("saved script"))
                .expect("json"),
            "resume_steps",
        )
    } else {
        let content = msg["message"]["content"].as_str().expect("string content");
        let script = serde_json::from_str::<Value>(content).unwrap_or_else(|_| {
            let checked_out = std::fs::read(Path::new(CHECKOUT).join("fake-script.json"))
                .or_else(|_| std::fs::read("fake-script.json"))
                .expect("a script as the prompt or in the head");
            serde_json::from_slice(&checked_out).expect("json")
        });
        std::fs::write(&saved, script.to_string()).expect("save script");
        (script, "steps")
    };
    if let Some(ms) = script["ends_in_ms"].as_u64() {
        end_slowly(Duration::from_millis(ms));
    }
    let run = state_dir.file_name().expect("a name").to_string_lossy();
    let of_this_run = |path: &str| path.replace("{run}", &run);
    if let Some(log) = script["spawn_log"].as_str() {
        append(
            &of_this_run(log),
            &format!("{} {steps_key}", std::process::id()),
        );
    }
    let mut out = std::io::stdout().lock();
    let mut emitted_result = false;
    let mut emit = |line: &str, out: &mut std::io::StdoutLock<'_>| {
        if serde_json::from_str::<Value>(line).is_ok_and(|v| v["type"] == "result") {
            emitted_result = true;
        }
        writeln!(out, "{line}")
            .and_then(|()| out.flush())
            .expect("stdout");
    };
    for step in script[steps_key].as_array().cloned().unwrap_or_default() {
        if let Some(ev) = step.get("emit") {
            emit(&ev.to_string(), &mut out);
        } else if let Some(path) = step["replay"].as_str() {
            for line in read_in_time(path.to_owned(), false).lines() {
                emit(line, &mut out);
            }
        } else if let Some(path) = step["await"].as_str() {
            for line in read_in_time(of_this_run(path), true).lines() {
                emit(line, &mut out);
            }
        } else if let Some(c) = step.get("commit_push") {
            commit_push(c);
        } else if let Some(c) = step.get("mcp_call") {
            let text = mcp_call(&state_dir.join("mcp.json"), c);
            append(c["log"].as_str().expect("log"), &text);
        } else if let Some(log) = step["read_stdin"].as_str() {
            let mut line = String::new();
            stdin.read_line(&mut line).expect("stdin");
            let msg: Value = serde_json::from_str(&line).expect("a stream-json user message");
            append(log, msg["message"]["content"].as_str().expect("content"));
        } else if let Some(ms) = step["sleep_ms"].as_u64() {
            std::thread::sleep(Duration::from_millis(ms));
        } else if step["hang"].as_bool() == Some(true) {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        } else {
            let code = step["exit"].as_i64().expect("a known step");
            std::process::exit(i32::try_from(code).expect("an i32 exit code"));
        }
    }
    if emitted_result {
        let mut rest = Vec::new();
        // Only the close matters, not what arrives or how the read ends.
        stdin.read_to_end(&mut rest).ok();
    }
}

/// Commits the file that a step names in the worktree, and pushes the branch.
fn commit_push(c: &Value) {
    std::fs::write(
        c["file"].as_str().expect("file"),
        c["content"].as_str().unwrap_or(""),
    )
    .expect("write");
    for git in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=fake",
            "-c",
            "user.email=fake@example.invalid",
            "commit",
            "-q",
            "-m",
            c["message"].as_str().unwrap_or("fake"),
        ],
        vec!["push", "-q"],
    ] {
        let ok = Command::new("git")
            .args(&git)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "git {git:?} failed");
    }
}

/// One tool call to the `factory` MCP server, as a runtime makes it.
fn mcp_call(config: &Path, call: &Value) -> String {
    let config: Value =
        serde_json::from_slice(&std::fs::read(config).expect("mcp.json")).expect("json");
    let server = &config["mcpServers"]["factory"];
    let args: Vec<String> = server["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|a| a.as_str().expect("string arg").to_owned())
        .collect();
    let mut child = Command::new(server["command"].as_str().expect("command"))
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn the mcp server");
    let mut to = child.stdin.take().expect("stdin");
    let mut from = std::io::BufReader::new(child.stdout.take().expect("stdout"));
    let mut rpc = |msg: Value| {
        writeln!(to, "{msg}").expect("write");
        to.flush().expect("flush");
        if msg.get("id").is_none() {
            return Value::Null;
        }
        let mut line = String::new();
        from.read_line(&mut line).expect("read");
        serde_json::from_str::<Value>(&line).expect("a JSON-RPC reply")
    };
    rpc(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "fake", "version": "0"}}}),
    );
    rpc(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let reply = rpc(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": call["tool"], "arguments": call["arguments"]}}),
    );
    drop(rpc);
    // The server may have exited already; either way it is gone after wait.
    child.kill().ok();
    child.wait().ok();
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("no text")
        .to_owned()
}
