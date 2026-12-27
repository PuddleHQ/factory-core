//! Resource samples (flow 5 §1.3): `/proc` parsing, the peak rule, a real
//! busy process group, and the samples of an attempt on the wire.

mod common;

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use fc_daemon::sample::{Moves, Sampler, disk_bytes, group_usage, parse_stat};
use fc_proto::hostlink::v1::{ResourceSample, daemon_msg::Body};
use serde_json::json;

#[test]
fn a_stat_line_gives_the_group_the_cpu_ticks_with_reaped_children_and_the_rss() {
    let stat = "4242 (claude (v2) x) S 1 4240 4240 0 -1 4194560 100 0 0 0 \
                700 300 40 60 20 0 12 0 5000 900000000 2048 18446744073709551615";

    assert_eq!(parse_stat(stat), Some((4240, 1_100, 2_048)));
}

#[test]
fn a_group_moves_when_it_moves_a_byte_or_waits_for_a_disk_or_computes_for_a_hundredth_of_the_time()
{
    let proc_root = tempfile::tempdir().unwrap();
    for (pid, pgrp, ticks) in [(41, 40, 7), (42, 40, 30), (43, 43, 500)] {
        let dir = proc_root.path().join(pid.to_string());
        std::fs::create_dir(&dir).unwrap();
        let stat = format!(
            "{pid} (git) S 1 {pgrp} {pgrp} 0 -1 4194560 100 0 0 0 {ticks} 0 0 0 20 0 1 0 5000 9 8"
        );
        std::fs::write(dir.join("stat"), stat).unwrap();
        let io =
            format!("rchar: {pid}00\nwchar: 5\nsyscr: 9\nread_bytes: 4096\nwrite_bytes: 512\n");
        std::fs::write(dir.join("io"), io).unwrap();
    }
    // One that has ended, and whose parent has not asked for it.
    let ended = proc_root.path().join("44");
    std::fs::create_dir(&ended).unwrap();
    std::fs::write(
        ended.join("stat"),
        "44 (git) Z 1 40 40 0 -1 0 0 0 0 0 9 0 0 0 20 0 1 0 5 0 0",
    )
    .unwrap();
    let before = Moves::of_group(proc_root.path(), 40).unwrap();
    assert_eq!(
        before,
        Moves {
            bytes: 4_100 + 4_200 + 2 * (5 + 4_096 + 512),
            ticks: 37,
            on_disk: false
        }
    );

    let ten_s = Duration::from_secs(10);
    let moved = |bytes, ticks| {
        let now = Moves {
            bytes: before.bytes + bytes,
            ticks: before.ticks + ticks,
            on_disk: false,
        };
        now.since(&before, ten_s)
    };
    assert_eq!(
        [moved(0, 0), moved(1, 0), moved(0, 10), moved(0, 11)],
        [false, true, false, true]
    );
    // One that ended takes its counts with it.
    let one_less = Moves {
        bytes: 1,
        ticks: 1,
        on_disk: false,
    };
    assert!(one_less.since(&before, ten_s));

    // An `fsync` of a big pack.
    let stat = "42 (git) D 1 40 40 0 -1 4194560 100 0 0 0 30 0 0 0 20 0 1 0 5000 9 8";
    std::fs::write(proc_root.path().join("42/stat"), stat).unwrap();
    let syncs = Moves::of_group(proc_root.path(), 40).unwrap();
    assert_eq!((syncs.bytes, syncs.ticks), (before.bytes, before.ticks));
    assert!(syncs.since(&before, ten_s));

    std::fs::remove_file(proc_root.path().join("42/io")).unwrap();
    assert_eq!(Moves::of_group(proc_root.path(), 40), None);
}

#[test]
fn a_reading_is_sent_only_when_it_raises_the_peak() {
    let t0 = Instant::now();
    let mut sampler = Sampler::default();
    sampler.begin(t0);
    let gib = 1u64 << 30;
    let s = |secs: u64| t0 + Duration::from_secs(secs);

    // 200 ticks at 100 Hz over 1 s is 2 cores.
    let first = sampler.observe(s(1), 200, 100, gib, 2 * gib);
    // Fewer cores, the same memory and disk: nothing new.
    let lower = sampler.observe(s(2), 250, 100, gib, 2 * gib);
    // More memory only.
    let more_ram = sampler.observe(s(3), 300, 100, 3 * gib, gib);

    assert_eq!(
        first,
        Some(ResourceSample {
            cores: 2.0,
            rss_gb: 1.0,
            disk_gb: 2.0,
            ..ResourceSample::default()
        })
    );
    assert_eq!(lower, None);
    assert_eq!(
        more_ram,
        Some(ResourceSample {
            cores: 0.5,
            rss_gb: 3.0,
            disk_gb: 1.0,
            ..ResourceSample::default()
        })
    );
}

#[test]
fn cores_are_the_cpu_seconds_over_the_wall_seconds_between_readings() {
    let t0 = Instant::now();
    let mut sampler = Sampler::default();
    sampler.begin(t0);
    let gib = 1u64 << 30;

    // 600 ticks at 100 Hz over 4 s is 1.5 cores.
    let reading = sampler.observe(t0 + Duration::from_secs(4), 600, 100, gib, gib);

    assert_eq!(
        reading,
        Some(ResourceSample {
            cores: 1.5,
            rss_gb: 1.0,
            disk_gb: 1.0,
            ..ResourceSample::default()
        })
    );
}

/// A `/proc/<pid>/stat` line of a process in `pgrp`.
fn stat(pgrp: i32, [user, system, children_user, children_system]: [u64; 4], rss: u64) -> String {
    format!(
        "4242 (x) S 1 {pgrp} {pgrp} 0 -1 4194560 100 0 0 0 {user} {system} {children_user} {children_system} \
         20 0 12 0 5000 900000000 {rss} 18446744073709551615"
    )
}

#[test]
fn a_group_reads_as_the_sum_of_its_processes() {
    let proc_root = tempfile::tempdir().unwrap();
    let put = |name: &str, stat: Option<String>| {
        let dir = proc_root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        if let Some(stat) = stat {
            std::fs::write(dir.join("stat"), stat).unwrap();
        }
    };
    put("101", Some(stat(50, [10, 20, 3, 4], 100)));
    put("102", Some(stat(50, [5, 6, 7, 8], 40)));
    put("103", Some(stat(51, [1000, 0, 0, 0], 9000)));
    put("104", None);
    put("105", Some("garbled".to_owned()));
    put("self", Some(stat(50, [1000, 0, 0, 0], 9000)));

    assert_eq!(group_usage(proc_root.path(), 50), (63, 140));
    assert_eq!(group_usage(proc_root.path(), 52), (0, 0));
    assert_eq!(group_usage(&proc_root.path().join("gone"), 50), (0, 0));
}

#[test]
fn a_trees_disk_use_is_what_du_counts() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    std::fs::create_dir_all(tree.join("sub/deeper")).unwrap();
    std::fs::write(tree.join("a"), vec![1u8; 300_000]).unwrap();
    std::fs::write(tree.join("sub/deeper/b"), vec![2u8; 70_000]).unwrap();
    std::fs::write(dir.path().join("outside"), vec![3u8; 1 << 20]).unwrap();
    std::os::unix::fs::symlink(dir.path().join("outside"), tree.join("link")).unwrap();

    let du = Command::new("du")
        .args(["-s", "-B1"])
        .arg(&tree)
        .output()
        .unwrap();
    let du: u64 = String::from_utf8_lossy(&du.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(disk_bytes(&tree), du);
    assert_eq!(disk_bytes(&dir.path().join("gone")), 0);
}

#[test]
fn the_peak_is_kept_in_milli_cores_and_whole_mebibytes() {
    let t0 = Instant::now();
    let mut sampler = Sampler::default();
    sampler.begin(t0);
    let (gib, kib) = (1u64 << 30, 1u64 << 10);
    let s = |secs: u64| t0 + Duration::from_secs(secs);
    let sample = |cores: f32, rss_gb: f32, disk_gb: f32| {
        Some(ResourceSample {
            cores,
            rss_gb,
            disk_gb,
            ..ResourceSample::default()
        })
    };

    // One core, 1 GiB resident, 1 GiB on disk.
    let first = sampler.observe(s(1), 100, 100, gib, gib);
    // The same reading again.
    let same = sampler.observe(s(2), 200, 100, gib, gib);
    // 100 KiB more memory and disk is less than one MiB more.
    let under_a_mib = sampler.observe(s(3), 300, 100, gib + 100 * kib, gib + 100 * kib);
    // 1.2 cores, less disk.
    let more_cores = sampler.observe(s(4), 420, 100, gib, gib / 2);
    // Less disk alone.
    let less_disk = sampler.observe(s(5), 520, 100, gib, gib / 4);

    assert_eq!(
        [first, same, under_a_mib, more_cores, less_disk],
        [
            sample(1.0, 1.0, 1.0),
            None,
            None,
            sample(1.2, 1.0, 0.5),
            None
        ]
    );
}

#[test]
fn a_reading_without_a_baseline_or_time_since_it_reads_no_cpu() {
    let t0 = Instant::now();
    let mib = 1u64 << 20;
    let mut unbegun = Sampler::default();
    assert_eq!(unbegun.observe(t0, 100, 100, mib, mib), None);

    let mut sampler = Sampler::default();
    sampler.begin(t0);
    assert_eq!(
        sampler.observe(t0, 100, 100, 1024 * mib, 512 * mib),
        Some(ResourceSample {
            cores: 0.0,
            rss_gb: 1.0,
            disk_gb: 0.5,
            ..ResourceSample::default()
        })
    );
}

/// The CPU seconds in what a shell's `times` prints: `0m0.94s`, four times.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn cpu_seconds(times: &str) -> f64 {
    times
        .split_whitespace()
        .map(|t| {
            let (min, sec) = t.trim_end_matches('s').split_once('m').unwrap();
            min.parse::<f64>().unwrap() * 60.0 + sec.parse::<f64>().unwrap()
        })
        .sum()
}

#[test]
fn a_busy_process_group_reads_as_the_cpu_time_it_used() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), vec![7u8; 1 << 20]).unwrap();
    // The subshell spins until the kernel ends it at one CPU-second, however
    // long that takes on a busy machine. The shell then prints the CPU time
    // of the two by its own account, and stays alive on `read`.
    let mut child = Command::new("sh")
        .args([
            "-c",
            "(ulimit -t 1; while :; do :; done); times; echo done; read _",
        ])
        .env("LC_ALL", "C")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pgid = i32::try_from(child.id()).unwrap();
    let mut sampler = Sampler::default();
    let begun = Instant::now();
    sampler.begin(begun);

    let times: Vec<String> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(Result::unwrap)
        .take_while(|l| l != "done")
        .collect();
    let before = Instant::now();
    let sample = sampler.sample(pgid, dir.path());
    let after = Instant::now();
    // Only the process group's end matters here, not how kill and wait report it.
    child.kill().ok();
    child.wait().ok();

    let used = cpu_seconds(&times.join(" "));
    assert!(
        (0.5..=1.5).contains(&used),
        "the subshell spun for its CPU-second: {times:?}"
    );
    let sample = sample.expect("the first reading raises the peak");
    // The reading is a rate over a window that ended between `before` and
    // `after`, so rate × window brackets the CPU seconds it stands for. Each
    // of the four `times` values is cut to a 10 ms tick.
    let cores = f64::from(sample.cores);
    let least = cores * before.duration_since(begun).as_secs_f64();
    let most = cores * after.duration_since(begun).as_secs_f64();
    assert!(
        least <= used + 0.05 && used - 0.05 <= most,
        "the group used {used} CPU-seconds, read as {least} to {most}"
    );
    assert!(sample.rss_gb > 0.0, "the shell has resident pages");
    assert!(
        sample.disk_gb >= 1.0 / 1024.0,
        "the 1 MiB file counts, got {} GiB",
        sample.disk_gb
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_attempt_sends_its_resource_samples() {
    let mut core = Core::start().await;
    let fake = format!(
        "[runtimes.fake]\nbin = \"{}\"\nslots = 2\n",
        env!("CARGO_BIN_EXE_fc-fake-runtime")
    );
    let host = Host::with_top_config(&core, "resource_sample_ms = 200", &fake);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    let script = json!({"steps": [
        init("sess-1"),
        {"sleep_ms": 1_500},
        result(&json!({"outcome": "finish"})),
    ]});
    link.send(1, host.assign("J-1", "T-1", &script)).await;
    let msgs = link.until(is_terminal).await;

    let samples: Vec<&ResourceSample> = msgs
        .iter()
        .filter_map(|m| match &m.body {
            Some(Body::ResourceSample(s)) => Some(s),
            _ => None,
        })
        .collect();
    let first = samples.first().expect("at least one sample while it ran");
    assert_eq!((first.job_id.as_str(), first.attempt), ("J-1", 1));
    assert!(first.rss_gb > 0.0, "the fake runtime has resident pages");
    assert!(first.disk_gb > 0.0, "the worktree holds the README");
    let at = |want: fn(&Body) -> bool| msgs.iter().position(|m| want(m.body.as_ref().unwrap()));
    let started_at = at(|b| matches!(b, Body::Started(_))).unwrap();
    let sampled_at = at(|b| matches!(b, Body::ResourceSample(_))).unwrap();
    let ended_at = at(|b| matches!(b, Body::Result(_))).unwrap();
    assert!(
        started_at < sampled_at && sampled_at < ended_at,
        "{:?}",
        shapes(&msgs)
    );
}
