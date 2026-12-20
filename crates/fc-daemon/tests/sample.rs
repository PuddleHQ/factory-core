//! Resource samples (flow 5 §1.3): `/proc` parsing, the peak rule, a real
//! busy process group, and the samples of an attempt on the wire.

mod common;

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use common::*;
use fc_daemon::sample::{Sampler, parse_stat};
use fc_proto::hostlink::v1::{ResourceSample, daemon_msg::Body};
use serde_json::json;

#[test]
fn a_stat_line_gives_the_group_the_cpu_ticks_with_reaped_children_and_the_rss() {
    let stat = "4242 (claude (v2) x) S 1 4240 4240 0 -1 4194560 100 0 0 0 \
                700 300 40 60 20 0 12 0 5000 900000000 2048 18446744073709551615";

    assert_eq!(parse_stat(stat), Some((4240, 1_100, 2_048)));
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
fn a_busy_process_group_reads_as_about_one_core() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), vec![7u8; 1 << 20]).unwrap();
    let mut child = Command::new("sh")
        .args(["-c", "while :; do :; done"])
        .process_group(0)
        .spawn()
        .unwrap();
    let pgid = i32::try_from(child.id()).unwrap();
    let mut sampler = Sampler::default();
    sampler.begin(Instant::now());

    // The measurement window: the sampler reads CPU time spent over it.
    std::thread::sleep(Duration::from_millis(1_000));
    let sample = sampler.sample(pgid, dir.path());
    // Only the process group's end matters here, not how kill and wait report it.
    child.kill().ok();
    child.wait().ok();

    let sample = sample.expect("the first reading raises the peak");
    assert!(
        (0.7..=1.3).contains(&sample.cores),
        "one spinning shell is about one core, got {}",
        sample.cores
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
