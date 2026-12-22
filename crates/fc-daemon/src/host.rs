//! What the host has (`Resources`, at register) and uses (`HostLoad`, per
//! heartbeat), read from `/proc` and `statvfs`.

use std::path::Path;

use fc_proto::hostlink::v1::{HostLoad, Resources};

use crate::config::ResourceOverrides;

fn meminfo_mb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

/// (free, total) in GB of the filesystem holding `path`.
fn disk_gb(path: &Path) -> (u64, u64) {
    nix::sys::statvfs::statvfs(path).map_or((0, 0), |s| {
        let unit = s.fragment_size();
        let gb = |blocks: u64| blocks * unit / (1 << 30);
        (gb(s.blocks_available()), gb(s.blocks()))
    })
}

#[must_use]
pub fn resources(work_root: &Path, o: &ResourceOverrides) -> Resources {
    let (free, total) = disk_gb(work_root);
    Resources {
        cores: o.cores.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX))
        }),
        ram_mb: o.ram_mb.unwrap_or_else(|| meminfo_mb("MemTotal:")),
        disk_gb_free: o.disk_gb_free.unwrap_or(free),
        disk_gb_total: o.disk_gb_total.unwrap_or(total),
    }
}

#[must_use]
pub fn load(work_root: &Path) -> HostLoad {
    let load1 = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| {
            s.split_whitespace()
                .next()
                .and_then(|v| v.parse::<f32>().ok())
        })
        .unwrap_or(0.0);
    HostLoad {
        cores_used: load1,
        ram_used_mb: meminfo_mb("MemTotal:").saturating_sub(meminfo_mb("MemAvailable:")),
        disk_gb_free: disk_gb(work_root).0,
    }
}
