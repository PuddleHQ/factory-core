//! The usage probe (flow 5 §1.6, J97): an interactive `claude` in a tmux
//! server the daemon owns, whose status line writes `usage.json`. Every
//! interval the daemon sends `/clear` and one cheap prompt; a `usage.json`
//! rewritten by that prompt's response is a `UsageSample` (source PROBE).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fc_proto::hostlink::v1::{UsageProbe, UsageSample, daemon_msg::Body, usage_probe::State};
use serde_json::Value;
use tokio::process::Command;

use crate::attempt::Ctx;
use crate::config::ProbeConfig;
use crate::stream::epoch_ts;

/// How long one prompt may take to refresh the status line, at most, when
/// the config does not say it.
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
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the wire type of a percentage is f32"
    )]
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
            // The default source is PROBE.
            ..UsageSample::default()
        }),
        _ => None,
    };
    Reading {
        written,
        api_ms: v
            .pointer("/cost/total_api_duration_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        sample,
    }
}

/// A rewrite counts only if it came after the prompt and the session made an
/// API call since the snapshot taken just before it (J97: the status line
/// also reruns on its `refreshInterval` timer).
#[must_use]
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
    let mut started = p.restart().await;
    loop {
        if let Err(why) = &started {
            report(&ctx, &pool, State::Down, why);
            (restarts, started) = p.restart_after_backoff(&ctx, &pool, restarts).await;
            continue;
        }
        tokio::time::sleep(interval).await;
        if !p.alive().await {
            report(
                &ctx,
                &pool,
                State::Down,
                "the tmux session or claude is gone",
            );
            (restarts, started) = p.restart_after_backoff(&ctx, &pool, restarts).await;
            misses = 0;
            continue;
        }
        if let Some(mut sample) = p.refresh(interval).await {
            sample.pool.clone_from(&pool);
            ctx.send(Body::UsageSample(sample));
            misses = 0;
            restarts = 0;
        } else {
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
                (restarts, started) = p.restart_after_backoff(&ctx, &pool, restarts).await;
                misses = 0;
            }
        }
    }
}

/// The question of a trust dialog on `pane`, as `Trust this folder? <path>`,
/// if one is shown.
fn trust_question(pane: &str) -> Option<String> {
    let mut lines = pane.lines().map(str::trim).filter(|l| !l.is_empty());
    let title = lines.find(|l| l.starts_with("Trust this "))?;
    Some(format!("{title} {}", lines.next().unwrap_or_default()))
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
            "statusLine": {"type": "command", "command": script, "refreshInterval": 60},
            "claudeMdExcludes": crate::runtime::ancestor_memory_excludes(&self.dir),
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

    /// Kills what is left and starts a new session, and accepts the trust
    /// dialog a fresh probe directory shows once. `claude` asks about the
    /// whole repository when the directory is inside one; the probe does
    /// not grant that, and the session ends with the reason as the error.
    async fn restart(&self) -> Result<(), String> {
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
        // The dialog is the first screen claude paints, with "No, exit"
        // selected.
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let pane = self
                .tmux(&["capture-pane", "-p", "-t", &self.cfg.tmux_session])
                .await
                .unwrap_or_default();
            match trust_question(&pane) {
                Some(question) if question.starts_with("Trust this folder?") => {
                    self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "Down"])
                        .await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    self.tmux(&["send-keys", "-t", &self.cfg.tmux_session, "Enter"])
                        .await;
                    break;
                }
                Some(question) => {
                    self.tmux(&["kill-session", "-t", &self.cfg.tmux_session])
                        .await;
                    return Err(format!(
                        "claude asks \"{question}\" and the probe trusts only its own folder: \
                         put state_dir outside a git repository"
                    ));
                }
                None if !pane.trim().is_empty() => break,
                None => {}
            }
        }
        Ok(())
    }

    /// Restarts with backoff 1, 2, 4 … units, capped (J97), and reports the
    /// new session when it is up.
    async fn restart_after_backoff(
        &self,
        ctx: &Ctx,
        pool: &str,
        restarts: u32,
    ) -> (u32, Result<(), String>) {
        let wait = (self
            .cfg
            .restart_unit_s
            .saturating_mul(1 << restarts.min(20)))
        .min(self.cfg.restart_max_s);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let started = self.restart().await;
        if started.is_ok() {
            report(ctx, pool, State::Restarted, &format!("after {wait} s"));
        }
        (restarts + 1, started)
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
        let wait = match self.cfg.refresh_wait_s {
            Some(s) => Duration::from_secs(s),
            None => (interval / 2).min(REFRESH_WAIT_MAX),
        };
        let deadline = tokio::time::Instant::now() + wait;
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
