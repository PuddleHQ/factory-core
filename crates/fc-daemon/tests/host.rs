//! What the host reports at register and per heartbeat, against the same
//! numbers read with the system's own tools.

use std::path::Path;
use std::process::Command;

use fc_daemon::config::ResourceOverrides;
use fc_daemon::host::{load, resources};
use fc_proto::hostlink::v1::Resources;

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn stdout(cmd: &str, args: &[&str]) -> String {
    // `nproc` honours OMP_NUM_THREADS; the daemon does not.
    let out = Command::new(cmd)
        .args(args)
        .env_remove("OMP_NUM_THREADS")
        .output()
        .unwrap();
    assert!(out.status.success(), "{cmd} {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn meminfo_kb(field: &str) -> u64 {
    stdout(
        "awk",
        &[
            &format!("$1 == \"{field}\" {{ print $2 }}"),
            "/proc/meminfo",
        ],
    )
    .parse()
    .unwrap()
}

/// (free, total) GiB of the filesystem holding `dir`, from `stat -f`.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn disk_gib(dir: &Path) -> (u64, u64) {
    let out = stdout(
        "stat",
        &["-f", "-c", "%a %b %S", &dir.display().to_string()],
    );
    let n: Vec<u64> = out.split(' ').map(|v| v.parse().unwrap()).collect();
    let [free, total, unit] = n[..] else {
        unreachable!("stat printed {out}")
    };
    (free * unit / (1 << 30), total * unit / (1 << 30))
}

fn near(a: u64, b: u64, tolerance: u64) -> bool {
    a.abs_diff(b) <= tolerance
}

#[test]
fn the_resources_are_the_machines_unless_overridden() {
    let dir = tempfile::tempdir().unwrap();
    let measured = resources(dir.path(), &ResourceOverrides::default());
    let (free, total) = disk_gib(dir.path());
    assert_eq!(
        (measured.cores, measured.ram_mb, measured.disk_gb_total),
        (
            stdout("nproc", &[]).parse::<u32>().unwrap(),
            meminfo_kb("MemTotal:") / 1024,
            total
        )
    );
    // Other processes write to the same disk meanwhile.
    assert!(
        near(measured.disk_gb_free, free, 1),
        "{} against {free}",
        measured.disk_gb_free
    );

    let overrides = ResourceOverrides {
        cores: Some(4),
        ram_mb: Some(8192),
        disk_gb_free: Some(50),
        disk_gb_total: Some(100),
    };
    assert_eq!(
        resources(dir.path(), &overrides),
        Resources {
            cores: 4,
            ram_mb: 8192,
            disk_gb_free: 50,
            disk_gb_total: 100,
        }
    );
}

#[test]
fn the_load_is_the_one_minute_average_the_memory_in_use_and_the_free_disk() {
    let dir = tempfile::tempdir().unwrap();
    let load1 = || stdout("cut", &["-d", " ", "-f", "1", "/proc/loadavg"]);
    let used_mb = || (meminfo_kb("MemTotal:") - meminfo_kb("MemAvailable:")) / 1024;
    let (load_before, used_before) = (load1(), used_mb());
    let l = load(dir.path());
    let (load_after, used_after) = (load1(), used_mb());

    let cores_used = format!("{:.2}", l.cores_used);
    assert!(
        cores_used == load_before || cores_used == load_after,
        "{cores_used} against {load_before} and {load_after}"
    );
    // Memory in use moves while the test runs; 256 MB covers that.
    let (lo, hi) = (used_before.min(used_after), used_before.max(used_after));
    assert!(
        (lo.saturating_sub(256)..=hi + 256).contains(&l.ram_used_mb),
        "{} against {used_before} and {used_after}",
        l.ram_used_mb
    );
    assert!(near(l.disk_gb_free, disk_gib(dir.path()).0, 1));
}
