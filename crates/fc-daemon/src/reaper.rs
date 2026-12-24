//! `factory-daemon exec <marker> <program> <arg>...`: the process between the
//! daemon and a runtime (flow 5 §7.6, F5-J81). Each process that the runtime
//! starts stays below it, and none of them outlives the run.

use std::ffi::{OsStr, OsString};
use std::io::{Error, Result};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use nix::sys::prctl::{set_child_subreaper, set_dumpable};
use nix::sys::signal::{SigSet, Signal, kill, raise};
use nix::sys::wait::{WaitPidFlag, WaitStatus, wait, waitpid};
use nix::unistd::{Pid, dup2_stdin, dup2_stdout, getpgid, getppid, setpgid};

use crate::attempt::MARKER_VAR;

/// Runs `program` as a child that carries `marker`, and ends what it leaves
/// behind. Then it ends this process by the signal that ended `program`, or
/// returns the exit code to end it with.
///
/// The caller made this process the leader of a new process group. The
/// runtime stays in that group and this process moves to the caller's, so a
/// signal to the group reaches the runtime and what it started, and not this
/// process. While this process lives, its pid names that group.
///
/// It takes no signal, so only a SIGKILL ends it before the runtime. It does
/// not carry the marker, so the daemon's looks for that do not find it.
pub fn exec(marker: &OsStr, program: &OsStr, args: &[OsString]) -> Result<i32> {
    let null = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    set_child_subreaper(true)?;
    // The runtime inherits the blocked signals. `unblocked` gives them back
    // to it, with those that came for it in between.
    SigSet::all().thread_block()?;
    let runtime = Command::new("/proc/self/exe")
        .arg("exec-unblocked")
        .arg(program)
        .args(args)
        .env(MARKER_VAR, marker)
        .spawn()?;
    let runtime = Pid::from_raw(i32::try_from(runtime.id()).map_err(Error::other)?);
    // Without its caller this process stays where it is.
    getpgid(Some(getppid()))
        .and_then(|callers| setpgid(Pid::from_raw(0), callers))
        .ok();
    // Only the runtime holds its pipes, so they close when it closes them.
    dup2_stdin(&null)?;
    dup2_stdout(&null)?;
    let ended = loop {
        match wait() {
            Ok(status) if status.pid() == Some(runtime) => break Some(status),
            // A child that a real-time signal ended is gone, with no status.
            Err(_) if kill(runtime, None).is_err() => break None,
            _ => {}
        }
    };
    end_children();
    Ok(end_as(ended))
}

/// `factory-daemon exec-unblocked <program> <arg>...`: becomes `program`, with
/// no signal blocked. Returns only when it fails.
#[must_use]
pub fn unblocked(program: &OsStr, args: &[OsString]) -> Error {
    SigSet::all().thread_unblock().ok();
    Command::new(program).args(args).exec()
}

const ROUNDS: u32 = 1000;
const PAUSE: Duration = Duration::from_millis(10);

/// Ends every process below this one. A child that ends hands its own
/// children to this process, so it kills only children, until it has none. The
/// kernel gives the pid of a child to no other process before this one has
/// waited for it, so each kill lands on a process of the run.
///
/// A process that is stuck in the kernel does not end, and one of another user
/// (`sudo`) takes no signal from this one. The rounds are over after 10 s,
/// because the end of the run waits for them.
fn end_children() {
    let mut killed = Vec::new();
    for _ in 0..ROUNDS {
        while let Ok(status) = waitpid(None, Some(WaitPidFlag::WNOHANG))
            && let Some(ended) = status.pid()
        {
            // The kernel may now give this pid to another child.
            killed.retain(|pid| *pid != ended);
        }
        let left = children();
        if left.is_empty() {
            return;
        }
        for child in left.iter().filter(|child| !killed.contains(*child)) {
            let how = kill(*child, Signal::SIGKILL)
                .map_or_else(|e| e.to_string(), |()| "it is killed".to_owned());
            crate::log(&format!("process {child} is left of the run: {how}"));
        }
        killed = left;
        std::thread::sleep(PAUSE);
    }
}

/// The children of this process, which has one thread.
fn children() -> Vec<Pid> {
    let list = std::fs::read_to_string("/proc/thread-self/children").unwrap_or_default();
    let pids = list.split_whitespace().filter_map(|pid| pid.parse().ok());
    pids.map(Pid::from_raw).collect()
}

/// Ends this process by the signal that ended the runtime, or returns the
/// runtime's exit code. The Rust runtime ignores SIGPIPE, which then gives the
/// exit code that a shell gives for it.
fn end_as(ended: Option<WaitStatus>) -> i32 {
    match ended {
        Some(WaitStatus::Exited(_, code)) => code,
        Some(WaitStatus::Signaled(_, signal, _)) => {
            // The runtime left a core dump if it was to leave one.
            set_dumpable(false).ok();
            SigSet::from(signal).thread_unblock().ok();
            // Rust's own handler takes the first SIGSEGV or SIGBUS, and gives
            // the signal its default action back.
            raise(signal).ok();
            raise(signal).ok();
            128 + signal as i32
        }
        _ => 1,
    }
}
