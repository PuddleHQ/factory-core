//! Resource samples of a running attempt (flow 5 §1.3): the CPU and resident
//! memory of its process group, read from `/proc`, and the disk its worktree
//! uses. The core keeps only the attempt's peak, so a sample is sent only
//! when one of its dimensions passes the peak sent so far.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Instant;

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

/// The summed CPU ticks and resident pages of every process in `pgid`.
#[must_use]
pub fn group_usage(proc_root: &Path, pgid: i32) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
        .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
        .filter_map(|stat| parse_stat(&stat))
        .filter(|(pgrp, _, _)| *pgrp == pgid)
        .fold((0, 0), |(t, r), (_, ticks, rss)| (t + ticks, r + rss))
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
