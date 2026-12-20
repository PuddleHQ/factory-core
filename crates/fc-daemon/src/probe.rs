//! The usage probe (flow 5 §1.6, J97): an interactive `claude` in a tmux
//! server the daemon owns, whose status line writes `usage.json`. Every
//! interval the daemon sends `/clear` and one cheap prompt; a `usage.json`
//! rewritten by that prompt's response is a `UsageSample` (source PROBE).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fc_proto::hostlink::v1::{
    UsageProbe, UsageSample, daemon_msg::Body, usage_probe::State, usage_sample::Source,
};
use serde_json::Value;
use tokio::process::Command;

use crate::attempt::Ctx;
use crate::config::ProbeConfig;
use crate::stream::epoch_ts;

/// How long one prompt may take to refresh the status line.
const REFRESH_WAIT_MAX: Duration = Duration::from_secs(120);

struct Probe {
    cfg: ProbeConfig,
    dir: PathBuf,
    /// The tmux server socket name: the daemon's own server, not the user's.
    socket: String,
    command: Vec<String>,
}

/// What `usage.json` held at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub written: SystemTime,
    pub api_ms: u64,
    pub sample: Option<UsageSample>,
}

/// Parses the status-line JSON (`rate_limits.five_hour` and `seven_day`:
/// `used_percentage`, `resets_at` in epoch seconds). Both windows or no sample.
pub fn parse_status(v: &Value, written: SystemTime) -> Reading {
    let r = &v["rate_limits"];
    let (five, seven) = (&r["five_hour"], &r["seven_day"]);
    let sample = match (
        five["used_percentage"].as_f64(),
        seven["used_percentage"].as_f64(),
    ) {
        (Some(f), Some(s)) => Some(UsageSample {
            five_h_pct: f as f32,
            seven_d_pct: s as f32,
            five_h_resets_at: five["resets_at"].as_u64().map(epoch_ts),
            seven_d_resets_at: seven["resets_at"].as_u64().map(epoch_ts),
            sampled_at: Some(written.into()),
            source: Source::Probe as i32,
            ..UsageSample::default()
        }),
        _ => None,
    };
    Reading {
        written,
        api_ms: v["cost"]["total_api_duration_ms"].as_u64().unwrap_or(0),
        sample,
    }
}

/// A rewrite counts only if it came after the prompt and the session made an
/// API call since the snapshot taken just before it (J97: the status line
/// also reruns on its `refreshInterval` timer).
pub fn refreshed(before: Option<&Reading>, after: &Reading, prompt_at: SystemTime) -> bool {
    after.written > prompt_at && before.is_none_or(|b| after.api_ms != b.api_ms)
}

pub async fn run(ctx: Arc<Ctx>, pool: String) {
    let cfg = ctx.cfg.probe.clone();
    let dir = ctx.cfg.state_dir.join("probe");
    let program = cfg.command.clone().or_else(|| {
        crate::runtime::resolve_claude(
            ctx.cfg
                .runtimes
                .get("claude-cli")
                .and_then(|r| r.bin.as_deref()),
        )
    });
    let Some(program) = program else {
        report(&ctx, &pool, State::Down, "no claude binary for the probe");
        return;
    };
    let p = Probe {
        socket: format!("fc-probe-{}", ctx.cfg.host_id),
        command: vec![
            program.display().to_string(),
            "--settings".into(),
            dir.join("settings.json").display().to_string(),
            "--setting-sources".into(),
            "project,local".into(),
            "--model".into(),
            "haiku".into(),
            "--tools".into(),
            String::new(),
        ],
        dir,
        cfg,
    };
    if let Err(e) = p.write_files() {
        report(&ctx, &pool, State::Down, &format!("probe files: {e}"));
        return;
    }
    let interval = Duration::from_secs(p.cfg.interval_s.max(1));
    let mut restarts: u32 = 0;
    let mut misses = 0;
    p.restart().await;
    loop {
        tokio::time::sleep(interval).await;
        if !p.alive().await {
            report(
                &ctx,
                &pool,
                State::Down,
                "the tmux session or claude is gone",
            );
            restarts = p.restart_after_backoff(&ctx, &pool, restarts).await;
            misses = 0;
            continue;
        }
        match p.refresh(interval).await {
            Some(mut sample) => {
                sample.pool = pool.clone();
                ctx.send(Body::UsageSample(sample));
                misses = 0;
                restarts = 0;
            }
            None => {
                misses += 1;
                report(
                    &ctx,
                    &pool,
                    State::NoRefresh,
                    "usage.json was not rewritten after the prompt",
                );
                if misses >= 2 {
                    report(
                        &ctx,
                        &pool,
                        State::Down,
                        "two prompts in a row brought no refresh",
                    );
                    restarts = p.restart_after_backoff(&ctx, &pool, restarts).await;
                    misses = 0;
                }
            }
        }
    }
}

fn report(ctx: &Ctx, pool: &str, state: State, detail: &str) {
    crate::log(&format!("usage probe {pool}: {state:?}: {detail}"));
    ctx.send(Body::UsageProbe(UsageProbe {
        pool: pool.to_owned(),
        state: state as i32,
        detail: detail.to_owned(),
    }));
}

impl Probe {
    fn usage_file(&self) -> PathBuf {
        self.dir.join("usage.json")
    }

    fn write_files(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let script = self.dir.join("statusline.sh");
        let usage = self.usage_file();
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\ncat > '{0}.tmp' && mv '{0}.tmp' '{0}'\necho usage-probe\n",
                usage.display()
            ),
        )?;
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let settings = serde_json::json!({
            "statusLine": {"type": "command", "command": script, "refreshInterval": 60}
        });
        std::fs::write(self.dir.join("settings.json"), settings.to_string())
    }

    async fn tmux(&self, args: &[&str]) -> Option<String> {
        let out = Command::new("tmux")
            .args(["-L", &self.socket, "-f", "/dev/null"])
            .args(args)
            .output()
            .await
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    async fn alive(&self) -> bool {
        self.tmux(&["has-session", "-t", &self.cfg.tmux_session])
            .await
            .is_some()
    }

    async fn keys(&self, text: &str) {
        self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "-l", text])
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "Enter"])
            .await;
    }

    /// Kills what is left and starts a new session; accepts the folder-trust
    /// dialog a fresh probe directory shows once.
    async fn restart(&self) {
        self.tmux(&["kill-session", "-t", &self.cfg.tmux_session])
            .await;
        let dir = self.dir.display().to_string();
        let mut args = vec![
            "new-session",
            "-d",
            "-s",
            &self.cfg.tmux_session,
            "-x",
            "160",
            "-y",
            "40",
            "-c",
            &dir,
        ];
        args.extend(self.command.iter().map(String::as_str));
        self.tmux(&args).await;
        // A fresh probe directory first shows the folder-trust dialog, with
        // "No, exit" selected; it is the first screen claude paints.
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let pane = self
                .tmux(&["capture-pane", "-p", "-t", &self.cfg.tmux_session])
                .await
                .unwrap_or_default();
            if pane.contains("Trust this folder") {
                self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "Down"])
                    .await;
                tokio::time::sleep(Duration::from_millis(300)).await;
                self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "Enter"])
                    .await;
                break;
            }
            if !pane.trim().is_empty() {
                break;
            }
        }
    }

    /// Restarts with backoff 1, 2, 4 … units, capped (J97).
    async fn restart_after_backoff(&self, ctx: &Ctx, pool: &str, restarts: u32) -> u32 {
        let wait = (self
            .cfg
            .restart_unit_s
            .saturating_mul(1 << restarts.min(20)))
        .min(self.cfg.restart_max_s);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        self.restart().await;
        report(ctx, pool, State::Restarted, &format!("after {wait} s"));
        restarts + 1
    }

    fn read(&self) -> Option<Reading> {
        let meta = std::fs::metadata(self.usage_file()).ok()?;
        let v: Value = serde_json::from_slice(&std::fs::read(self.usage_file()).ok()?).ok()?;
        Some(parse_status(&v, meta.modified().ok()?))
    }

    async fn refresh(&self, interval: Duration) -> Option<UsageSample> {
        self.keys("/clear").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let before = self.read();
        let prompt_at = SystemTime::now();
        self.keys(&self.cfg.prompt).await;
        let deadline = tokio::time::Instant::now() + (interval / 2).min(REFRESH_WAIT_MAX);
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Some(after) = self.read()
                && refreshed(before.as_ref(), &after, prompt_at)
            {
                return after.sample;
            }
        }
        None
    }
}
