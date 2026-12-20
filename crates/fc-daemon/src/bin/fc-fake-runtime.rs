//! A scripted stand-in for `claude -p` (tests only). It reads the first
//! stream-json user message from stdin; its content is the script:
//!
//! ```json
//! {"spawn_log": "/path", "steps": [...], "resume_steps": [...]}
//! ```
//!
//! Steps: `{"emit": <stream-json event>}`, `{"replay": "<fixture.jsonl>"}`,
//! `{"commit_push": {"file": "f", "content": "c", "message": "m"}}`,
//! `{"sleep_ms": n}`, `{"hang": true}`, `{"exit": code}`. Like `claude -p`,
//! after it emits a `result` it waits for stdin to close before exiting 0.
//! Run with `--resume <session>`, it plays `resume_steps` of the saved script.

use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let state_dir = PathBuf::from(arg("--state-dir").expect("--state-dir"));
    let saved = state_dir.join("fake-script.json");

    let mut stdin = std::io::stdin().lock();
    let mut first = String::new();
    stdin.read_line(&mut first).expect("stdin");
    let msg: Value = serde_json::from_str(&first).expect("a stream-json user message");
    let (script, steps_key) = match arg("--resume") {
        Some(_) => (
            serde_json::from_slice::<Value>(&std::fs::read(&saved).expect("saved script"))
                .expect("json"),
            "resume_steps",
        ),
        None => {
            let content = msg["message"]["content"].as_str().expect("string content");
            std::fs::write(&saved, content).expect("save script");
            (
                serde_json::from_str::<Value>(content).expect("the prompt is a fake script"),
                "steps",
            )
        }
    };
    if let Some(log) = script["spawn_log"].as_str() {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .expect("spawn log");
        writeln!(f, "{} {}", std::process::id(), steps_key).expect("spawn log");
    }
    let mut out = std::io::stdout().lock();
    let mut emitted_result = false;
    let mut emit = |line: &str, out: &mut std::io::StdoutLock| {
        if serde_json::from_str::<Value>(line).is_ok_and(|v| v["type"] == "result") {
            emitted_result = true;
        }
        // The daemon gone (a kill -9) closes the pipe; exit like a runtime would.
        if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
            std::process::exit(141);
        }
    };
    for step in script[steps_key].as_array().cloned().unwrap_or_default() {
        if let Some(ev) = step.get("emit") {
            emit(&ev.to_string(), &mut out);
        } else if let Some(path) = step["replay"].as_str() {
            for line in std::fs::read_to_string(path).expect("fixture").lines() {
                emit(line, &mut out);
            }
        } else if let Some(c) = step.get("commit_push") {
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
        } else if let Some(ms) = step["sleep_ms"].as_u64() {
            std::thread::sleep(Duration::from_millis(ms));
        } else if step["hang"].as_bool() == Some(true) {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        } else if let Some(code) = step["exit"].as_i64() {
            std::process::exit(code as i32);
        }
    }
    if emitted_result {
        let mut rest = Vec::new();
        let _ = stdin.read_to_end(&mut rest);
    }
}
