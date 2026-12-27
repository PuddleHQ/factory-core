//! Commands that the daemon runs beside the runtimes. One that should answer soon
//! has a limit on its time. One that can rightly take long has a limit on the time
//! in which it does nothing (flow 8 §3).

use std::path::Path;
use std::pin::Pin;
use std::process::{Output, Stdio};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use anyhow::{Context, bail};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::process::Command;
use tokio::time::Instant;

use crate::sample::{Moves, group_lives};

/// How long a command that is ended may take to clean up after itself.
const ENDS_WITHIN: Duration = Duration::from_secs(5);

/// How long the daemon waits for processes it has killed. Longer than that
/// takes only one that is stuck in the kernel.
const KILLED_LIMIT: Duration = Duration::from_secs(10);

/// A command in a process group of its own. No process of the group outlives the
/// call that started it: not at the limit, and not when the call is dropped
/// half-way. A fetch has children (the transport, the credential helper,
/// `index-pack`), so a signal to git alone would leave them.
///
/// SIGTERM comes before SIGKILL. A git that gets it removes its lock files and what it
/// has half made. SIGKILL leaves them, and with a lock file in the mirror every later
/// placement fails until a person deletes it.
struct Running {
    /// `None` once the group is gone.
    group: Option<Pid>,
    output: Pin<Box<dyn Future<Output = std::io::Result<Output>> + Send>>,
}

impl Running {
    fn start(command: &mut Command) -> anyhow::Result<Self> {
        let child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let pid = child.id().context("the command has a pid")?;
        Ok(Self {
            group: Some(Pid::from_raw(pid.try_into()?)),
            output: Box::pin(child.wait_with_output()),
        })
    }

    /// The output, or `None` when the command still runs at `until`. The output ends
    /// when the last process of the group has closed it.
    async fn output_by(&mut self, until: Instant) -> Option<std::io::Result<Output>> {
        let out = tokio::time::timeout_at(until, &mut self.output).await;
        if out.is_ok()
            && let Some(group) = self.group.take()
        {
            // Mostly the group is gone, as the command ended by itself.
            killpg(group, Signal::SIGKILL).ok();
        }
        out.ok()
    }

    /// Returns when the group is gone, or after `KILLED_LIMIT`. Its output ends a moment
    /// earlier, because a process that dies closes its files first. The daemon goes on
    /// meanwhile.
    async fn end(mut self) {
        let group = self.group.take();
        let end = |group| {
            end_group(group);
            wait_until_gone(group, KILLED_LIMIT);
        };
        let ending = tokio::task::spawn_blocking(move || group.into_iter().for_each(end));
        ending.await.ok();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // On this thread: a daemon that stops drops its calls and exits, and no other
        // thread would come to the SIGKILL.
        if let Some(group) = self.group {
            end_group(group);
        }
    }
}

/// Asks the group to end, and kills what is left of it after `ENDS_WITHIN`.
fn end_group(group: Pid) {
    // An error says that the group is gone.
    killpg(group, Signal::SIGTERM).ok();
    wait_until_gone(group, ENDS_WITHIN);
    killpg(group, Signal::SIGKILL).ok();
}

/// Waits for the end of every process of the group, for `limit` at the most.
fn wait_until_gone(group: Pid, limit: Duration) {
    let start = std::time::Instant::now();
    while group_lives(Path::new("/proc"), group.as_raw())
        && !limit.saturating_sub(start.elapsed()).is_zero()
    {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `command`. At `until` it is ended, and there is no output.
pub(crate) async fn output_until(
    command: &mut Command,
    until: Instant,
) -> anyhow::Result<Option<Output>> {
    let mut running = Running::start(command)?;
    if let Some(out) = running.output_by(until).await {
        return Ok(Some(out?));
    }
    running.end().await;
    Ok(None)
}

/// What `command` answers within `limit`.
///
/// # Errors
///
/// Why there is no answer. The caller names the command.
pub(crate) async fn output_within(
    command: &mut Command,
    limit: Duration,
) -> anyhow::Result<Output> {
    let until = Instant::now() + limit;
    let out = output_until(command.stdout(Stdio::piped()), until).await?;
    out.with_context(|| format!("no answer in {limit:?}"))
}

/// How many looks in a row see a command stand still before it is ended.
const LOOKS: u32 = 24;

/// What `command` answers, however long it takes. It is ended when it stands still
/// for `stall` ([`Moves::since`]).
///
/// Git's own `http.lowSpeedLimit` does not do. A server that prepares a big pack
/// sends 5 bytes every 5 s, and git ended such a clone after 137 s (F5-J159).
///
/// # Errors
///
/// Why there is no answer. The caller names the command.
pub(crate) async fn output_while_it_moves(
    command: &mut Command,
    stall: Duration,
) -> anyhow::Result<Output> {
    let mut running = Running::start(command.stdout(Stdio::piped()))?;
    let look = stall / LOOKS;
    let mut before = Some(Moves::default());
    let mut looks_left = LOOKS;
    while looks_left > 0 {
        if let Some(out) = running.output_by(Instant::now() + look).await {
            return Ok(out?);
        }
        let pgid = running.group.context("the command runs")?.as_raw();
        let now = move || Moves::of_group(Path::new("/proc"), pgid);
        let now = tokio::task::spawn_blocking(now).await?;
        // Of a group whose counts are not shown nobody knows that it stands still.
        let moved = now
            .zip(before)
            .is_none_or(|(now, before)| now.since(&before, look));
        looks_left = if moved { LOOKS } else { looks_left - 1 };
        before = now;
    }
    running.end().await;
    bail!("ended, because it stood still for {stall:?}")
}

/// A command that runs for longer is named in the log.
const SAY_AFTER: Duration = Duration::from_secs(10);

/// Says that `what` still runs, once, unless it is dropped before. So the daemon
/// never waits for a command for long without a word.
#[must_use]
pub(crate) fn say_if_slow(what: String) -> Sender<()> {
    let (over, wait) = channel();
    // On a thread, because `rm` also runs where nothing can be awaited.
    std::thread::spawn(move || {
        if wait.recv_timeout(SAY_AFTER) == Err(RecvTimeoutError::Timeout) {
            crate::log(&format!("still runs after {SAY_AFTER:?}: {what}"));
        }
    });
    over
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::sys::ptrace;
    use nix::sys::wait::{WaitStatus, waitpid};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// What `script` answers when it may stand still for `stall_s`, and how long
    /// that took.
    async fn moving(script: &str, stall_s: u64) -> (Result<String, String>, Duration) {
        let start = Instant::now();
        let mut sh = Command::new("sh");
        let out = output_while_it_moves(sh.args(["-c", script]), Duration::from_secs(stall_s));
        let out = out.await.map_err(|e| e.to_string());
        let out = out.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
        (out, start.elapsed())
    }

    #[tokio::test]
    async fn a_command_that_stands_still_is_ended_and_a_slow_one_is_not() {
        let still = moving("echo begun; exec sleep 100", 2);
        let drips = moving("for i in 1 2 3 4 5 6 7 8; do printf $i; sleep 1; done", 4);
        let computes = "timeout --foreground 8 sh -c 'while :; do :; done'; echo done";
        let ((still, waited), (drips, dripped), (computes, worked)) =
            tokio::join!(still, drips, moving(computes, 4));

        assert_eq!(
            still,
            Err("ended, because it stood still for 2s".to_owned())
        );
        assert!((2..60).contains(&waited.as_secs()), "{waited:?}");
        assert_eq!(drips, Ok("12345678".to_owned()));
        assert_eq!(computes, Ok("done\n".to_owned()));
        assert!(dripped.min(worked) > Duration::from_secs(7));
    }

    #[tokio::test]
    async fn a_command_that_should_answer_soon_is_ended_at_its_limit() {
        let within = async |script, limit| {
            let mut sh = Command::new("sh");
            let out = output_within(sh.args(["-c", script]), Duration::from_secs(limit)).await;
            out.map(|out| (out.stdout, out.stderr))
                .map_err(|e| e.to_string())
        };
        assert_eq!(
            within("echo out; echo err >&2", 60).await,
            Ok((b"out\n".to_vec(), b"err\n".to_vec()))
        );
        assert_eq!(
            within("sleep 100", 1).await,
            Err("no answer in 1s".to_owned())
        );
    }

    /// Says what it gets, and cleans up on SIGTERM.
    const CLEANS_UP: &str = "trap 'rm lock; exit' TERM; touch lock; echo up; sleep 100 & wait";

    fn sh_in(dir: &Path, script: &str) -> Command {
        let mut sh = Command::new("sh");
        sh.current_dir(dir).args(["-c", script]);
        sh
    }

    async fn is_there(file: &Path) {
        while !file.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_command_that_is_ended_cleans_up_after_itself() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("lock");

        let ended = output_within(&mut sh_in(dir.path(), CLEANS_UP), Duration::from_secs(2)).await;

        assert_eq!(ended.unwrap_err().to_string(), "no answer in 2s");
        assert!(!lock.exists());

        // The same for a call that is dropped, as those of a daemon that stops.
        let mut sh = sh_in(dir.path(), CLEANS_UP);
        let call = output_while_it_moves(&mut sh, Duration::from_secs(100));
        tokio::select! {
            out = call => panic!("{out:?}"),
            () = is_there(&lock) => {}
        }
        assert!(!lock.exists());
    }

    /// The group of the shell that wrote its pid to `file`.
    fn lives(file: &Path) -> bool {
        let pid = std::fs::read_to_string(file).unwrap();
        group_lives(Path::new("/proc"), pid.trim().parse().unwrap())
    }

    /// Traces the process `pid`, whose end then waits for the tracer. Gives it free one
    /// second after its SIGKILL, and sets `free` just before.
    fn hold_the_end_of(pid: Pid, begun: &Sender<()>, free: &AtomicBool) {
        ptrace::seize(pid, ptrace::Options::PTRACE_O_TRACEEXIT).unwrap();
        begun.send(()).unwrap();
        // It stops at the SIGTERM first, and the SIGKILL takes it out of that.
        while !matches!(waitpid(pid, None).unwrap(), WaitStatus::PtraceEvent(..)) {}
        std::thread::sleep(Duration::from_secs(1));
        free.store(true, Ordering::SeqCst);
        ptrace::cont(pid, None).unwrap();
    }

    /// One that is killed can take a while to go, as with much memory.
    #[tokio::test]
    async fn a_command_that_is_ended_is_gone_when_the_call_returns() {
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let script = "sleep 1000 & echo $! > new; mv new pid; wait";
        let running = Running::start(&mut sh_in(dir.path(), script)).unwrap();
        is_there(&pid).await;
        let sleep = std::fs::read_to_string(&pid).unwrap();
        let sleep = Pid::from_raw(sleep.trim().parse().unwrap());
        let (begun, has_begun) = channel();
        let free = Arc::new(AtomicBool::new(false));
        let tracer = std::thread::spawn({
            let free = free.clone();
            move || hold_the_end_of(sleep, &begun, &free)
        });
        has_begun.recv().unwrap();

        running.end().await;

        assert!(free.load(Ordering::SeqCst), "it was not gone yet");
        tracer.join().unwrap();
    }

    #[tokio::test]
    async fn a_command_that_ignores_the_request_to_end_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let asked = dir.path().join("asked");
        let deaf =
            "trap ': > asked' TERM; echo $$ > new; mv new pid; while :; do sleep 1 & wait; done";

        let running = Running::start(&mut sh_in(dir.path(), deaf)).unwrap();
        is_there(&pid).await;
        let start = Instant::now();
        {
            let mut ended = std::pin::pin!(running.end());
            tokio::select! {
                biased;
                () = &mut ended => panic!("the daemon stood still, or the command was not asked"),
                () = is_there(&asked) => {}
            }
            ended.await;
        }
        let took = start.elapsed();
        assert!(took >= ENDS_WITHIN, "it had its time");
        // A machine can be too busy to let a killed process end.
        assert!(!lives(&pid) || took >= ENDS_WITHIN + KILLED_LIMIT);

        std::fs::remove_file(&pid).unwrap();
        let running = Running::start(&mut sh_in(dir.path(), deaf)).unwrap();
        is_there(&pid).await;
        drop(running);
        // Killed and gone are not the same moment.
        while lives(&pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
