//! Resource samples of a running attempt (flow 5 §1.3): the CPU and resident
//! memory of its process group, read from `/proc`, and the disk its worktree
//! uses. The core keeps only the attempt's peak, so a sample is sent only
//! when one of its dimensions passes the peak sent so far.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fc_proto::hostlink::v1::ResourceSample;
use nix::unistd::{SysconfVar, sysconf};

const MIB: f64 = 1_048_576.0;

/// The pgrp, the CPU ticks (own and of reaped children) and the resident
/// pages of one `/proc/<pid>/stat` line.
#[must_use]
pub fn parse_stat(stat: &str) -> Option<(i32, u64, u64)> {
    // The command name can hold spaces and parentheses; the fields after it
    // start at the last `)`.
    let fields: Vec<&str> = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .collect();
    let num = |i: usize| fields.get(i)?.parse::<i64>().ok();
    let pgrp = i32::try_from(num(2)?).ok()?;
    let ticks = (11..=14).try_fold(0u64, |sum, i| {
        Some(sum + u64::try_from(num(i)?).unwrap_or(0))
    })?;
    let rss = u64::try_from(num(21)?).unwrap_or(0);
    Some((pgrp, ticks, rss))
}

/// One process of a group.
struct Member {
    /// Its directory in `/proc`.
    dir: PathBuf,
    /// The letter of `/proc/<pid>/stat`.
    state: char,
    ticks: u64,
    pages: u64,
}

/// The processes in `pgid`. `None` when `proc_root` cannot be read.
fn members(proc_root: &Path, pgid: i32) -> Option<Vec<Member>> {
    let mut members = Vec::new();
    for entry in std::fs::read_dir(proc_root).ok()?.flatten() {
        let name = entry.file_name();
        // `self` is a process that has a number too.
        if name.to_str().is_none_or(|n| n.parse::<u32>().is_err()) {
            continue;
        }
        let dir = entry.path();
        // One that has ended meanwhile has none.
        let stat = std::fs::read_to_string(dir.join("stat")).unwrap_or_default();
        let Some((pgrp, ticks, pages)) = parse_stat(&stat) else {
            continue;
        };
        if pgrp == pgid {
            let state = stat
                .rsplit(')')
                .next()
                .and_then(|s| s.trim().chars().next());
            members.push(Member {
                dir,
                state: state.unwrap_or_default(),
                ticks,
                pages,
            });
        }
    }
    Some(members)
}

/// Has ended, and waits for its parent.
const ENDED: char = 'Z';
/// Waits for a disk, also for one in the network, and takes no signal.
const WAITS_FOR_DISK: char = 'D';

/// The summed CPU ticks and resident pages of every process in `pgid`.
#[must_use]
pub fn group_usage(proc_root: &Path, pgid: i32) -> (u64, u64) {
    let members = members(proc_root, pgid).unwrap_or_default();
    members
        .iter()
        .fold((0, 0), |(t, p), m| (t + m.ticks, p + m.pages))
}

/// Whether a process in `pgid` has not ended.
pub(crate) fn group_lives(proc_root: &Path, pgid: i32) -> bool {
    let members = members(proc_root, pgid).unwrap_or_default();
    members.iter().any(|m| m.state != ENDED)
}

/// What a process group has done so far: the bytes that its processes read and
/// wrote, and their CPU ticks. A pipe counts, and a socket does not always. Git
/// passes on what it gets from one through a pipe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moves {
    /// Of `read` and `write`, and those of the disk: git maps its packs into
    /// memory, and what it reads there is in no `read`.
    pub bytes: u64,
    pub ticks: u64,
    /// One of them waits for a disk at this moment, as in an `fsync`, which moves no
    /// byte however long it takes.
    pub on_disk: bool,
}

impl Moves {
    /// `None` when the counts of one of its processes are not shown.
    #[must_use]
    pub fn of_group(proc_root: &Path, pgid: i32) -> Option<Self> {
        let mut all = Self::default();
        for member in members(proc_root, pgid)? {
            // It shows no counts.
            if member.state == ENDED {
                continue;
            }
            all.ticks += member.ticks;
            all.on_disk |= member.state == WAITS_FOR_DISK;
            let io = std::fs::read_to_string(member.dir.join("io")).ok()?;
            let counts = io.lines().filter_map(|l| {
                let (name, count) = l.split_once(": ")?;
                let of_bytes = ["rchar", "wchar", "read_bytes", "write_bytes"].contains(&name);
                of_bytes.then(|| count.parse::<u64>().ok())?
            });
            all.bytes += counts.sum::<u64>();
        }
        Some(all)
    }

    /// Whether the group did something in the `time` since `before`. A process that
    /// only waits wakes now and then, so less than a hundredth of a CPU is nothing.
    #[must_use]
    pub fn since(&self, before: &Self, time: Duration) -> bool {
        // A tick is a hundredth of a second, so one in each second is that hundredth.
        let ticks = self.ticks.saturating_sub(before.ticks);
        self.on_disk || self.bytes != before.bytes || Duration::from_secs(ticks) > time
    }
}

/// The bytes allocated to the files under `dir`, symlinks not followed.
#[must_use]
pub fn disk_bytes(dir: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return 0;
    };
    let own = meta.blocks() * 512;
    if !meta.is_dir() {
        return own;
    }
    let children = std::fs::read_dir(dir).map_or(0, |entries| {
        entries.flatten().map(|e| disk_bytes(&e.path())).sum()
    });
    own + children
}

/// One attempt's sampling: the CPU baseline of its current process group and
/// the peak sent so far, in the core's units (milli-cores, MiB, MiB).
#[derive(Debug, Default)]
pub struct Sampler {
    base: Option<(Instant, u64)>,
    sent: (u32, u64, u64),
}

impl Sampler {
    /// Starts the CPU baseline of a new process group (the run or its resume).
    pub fn begin(&mut self, at: Instant) {
        self.base = Some((at, 0));
    }

    /// Reads the group and the worktree now.
    pub fn sample(&mut self, pgid: i32, worktree: &Path) -> Option<ResourceSample> {
        let (ticks, pages) = group_usage(Path::new("/proc"), pgid);
        let sysconf_u64 = |var| {
            sysconf(var)
                .ok()
                .flatten()
                .and_then(|n| u64::try_from(n).ok())
        };
        let tick_hz = sysconf_u64(SysconfVar::CLK_TCK).unwrap_or(100);
        let page = sysconf_u64(SysconfVar::PAGE_SIZE).unwrap_or(4096);
        self.observe(
            Instant::now(),
            ticks,
            tick_hz,
            pages * page,
            disk_bytes(worktree),
        )
    }

    /// The sample to send for a reading, if it raises the peak sent so far.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "unit conversion of non-negative counters: f64 precision and saturating float casts suffice"
    )]
    pub fn observe(
        &mut self,
        at: Instant,
        cpu_ticks: u64,
        tick_hz: u64,
        rss_bytes: u64,
        disk_bytes: u64,
    ) -> Option<ResourceSample> {
        let (since, base_ticks) = self.base.replace((at, cpu_ticks))?;
        let secs = at.duration_since(since).as_secs_f64();
        let cores = if secs > 0.0 {
            cpu_ticks.saturating_sub(base_ticks) as f64 / tick_hz.max(1) as f64 / secs
        } else {
            0.0
        };
        let reading = (
            (cores * 1_000.0).round() as u32,
            (rss_bytes as f64 / MIB).round() as u64,
            (disk_bytes as f64 / MIB).round() as u64,
        );
        let raised = reading.0 > self.sent.0 || reading.1 > self.sent.1 || reading.2 > self.sent.2;
        if !raised {
            return None;
        }
        self.sent = (
            self.sent.0.max(reading.0),
            self.sent.1.max(reading.1),
            self.sent.2.max(reading.2),
        );
        Some(ResourceSample {
            cores: cores as f32,
            rss_gb: (rss_bytes as f64 / (MIB * 1_024.0)) as f32,
            disk_gb: (disk_bytes as f64 / (MIB * 1_024.0)) as f32,
            ..ResourceSample::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command that is ended has its time until its last process is through, and a
    /// process that nobody has collected yet must not use that time up.
    #[test]
    fn a_group_lives_until_each_of_its_processes_has_ended() {
        let proc_root = tempfile::tempdir().unwrap();
        let put = |pid: &str, pgrp: i32, state: char| {
            let dir = proc_root.path().join(pid);
            std::fs::create_dir_all(&dir).unwrap();
            let zeros = "0 ".repeat(40);
            let stat = format!("{pid} (git) {state} 1 {pgrp} {pgrp} {zeros}");
            std::fs::write(dir.join("stat"), stat).unwrap();
        };
        let lives = || group_lives(proc_root.path(), 50);

        assert!(!lives());
        put("101", 50, 'Z');
        put("102", 51, 'S');
        assert!(!lives());
        put("103", 50, 'S');
        assert!(lives());
        put("103", 50, 'Z');
        assert!(!lives());
    }
}
