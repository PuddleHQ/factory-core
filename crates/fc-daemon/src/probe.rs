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
use tokio::time::Instant;

use crate::attempt::Ctx;
use crate::command::output_within;
use crate::config::ProbeConfig;
use crate::runtime::{ASK_AGAIN, CLAUDE_WITHIN, resolve_claude};
use crate::stream::epoch_ts;

/// How long one prompt may take to refresh the status line, at most, when
/// the config does not say it.
const REFRESH_WAIT_MAX: Duration = Duration::from_secs(120);

/// How long one call of tmux may take, and the tries to start a session together.
/// The server answers from its memory, so one that takes longer stands still.
const TMUX_WITHIN: Duration = Duration::from_secs(10);

/// How long a daemon that stops waits for tmux to end the probe.
const END_WAIT: Duration = Duration::from_secs(5);

/// How often the daemon tries to start the probe's session, and how long it
/// waits between two tries.
const NEW_SESSION_TRIES: u32 = 5;
const NEW_SESSION_WAIT: Duration = Duration::from_millis(200);

/// The daemon's own tmux server, not the user's.
pub struct Tmux {
    socket: PathBuf,
    /// Held during a call, and for good from `end` on.
    turn: tokio::sync::Semaphore,
}

impl Tmux {
    #[must_use]
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            turn: tokio::sync::Semaphore::new(1),
        }
    }

    /// What tmux answers to `args`, if it succeeds.
    async fn call(&self, args: &[&str]) -> Option<String> {
        self.try_call(args).await.ok()
    }

    /// What tmux answers to `args`, or its error.
    async fn try_call(&self, args: &[&str]) -> Result<String, String> {
        let _turn = self.turn.acquire().await.map_err(|e| e.to_string())?;
        self.run(args).await
    }

    /// Starts a session. The session that ended just before it can have been
    /// the last one of the server, and a call that reaches the server while it
    /// exits fails. So a failed start is tried again (F5-J106).
    async fn new_session(&self, args: &[&str]) -> Result<(), String> {
        let mut tries = 1;
        let until = Instant::now() + TMUX_WITHIN;
        while let Err(why) = self.try_call(args).await {
            if tries == NEW_SESSION_TRIES || Instant::now() >= until {
                return Err(format!("tmux starts no session: {why}"));
            }
            tries += 1;
            tokio::time::sleep(NEW_SESSION_WAIT).await;
        }
        Ok(())
    }

    async fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut tmux = Command::new("tmux");
        let tmux = tmux.arg("-S").arg(&self.socket).args(["-f", "/dev/null"]);
        let out = output_within(tmux.args(args), TMUX_WITHIN)
            .await
            .map_err(|e| format!("{e:#}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    }

    /// Ends the server with the probe's session, also one that a crashed
    /// daemon left (F5-J77). It waits for the call before it, and a later call
    /// never returns: the daemon is about to exit, and the probe must neither
    /// start a new session nor report the ended one as lost.
    pub async fn end(&self) {
        let ending = async {
            if let Ok(turn) = self.turn.acquire().await {
                turn.forget();
            }
            self.run(&["kill-server"]).await.ok();
        };
        if tokio::time::timeout(END_WAIT, ending).await.is_err() {
            crate::log(&format!(
                "the usage probe's session may run on: tmux did not answer in {END_WAIT:?}"
            ));
        }
    }
}

/// What the probe's status line shows. `claude` paints it only below its
/// prompt, and not below the trust dialog (2.1.355).
const STATUS_LINE: &str = "usage-probe";

/// How long a key may take to show on the pane before it is sent again.
const KEY_WAIT: Duration = Duration::from_secs(3);

struct Probe {
    cfg: ProbeConfig,
    dir: PathBuf,
    tmux: Arc<Tmux>,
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

pub async fn run(ctx: Arc<Ctx>, pool: String, tmux: Arc<Tmux>) {
    let cfg = ctx.cfg.probe.clone();
    let dir = ctx.cfg.state_dir.join("probe");
    let runtime = ctx.cfg.runtimes.get("claude-cli");
    let configured = runtime.and_then(|r| r.bin.as_deref());
    let mut said = String::new();
    let program = loop {
        let again = ctx.runtimes.time_to_ask(ASK_AGAIN);
        let program = match cfg.command.clone() {
            Some(command) => Ok(command),
            None => resolve_claude(configured, CLAUDE_WITHIN).await,
        };
        match program {
            Ok(program) => break program,
            Err(why) if why == said => {}
            Err(why) => {
                let detail = format!("no claude binary for the probe: {why}");
                report(&ctx, &pool, State::Down, &detail);
                said = why;
            }
        }
        again.await;
    };
    let p = Probe {
        tmux,
        command: vec![
            program.display().to_string(),
            "--settings".into(),
            dir.join("settings.json").display().to_string(),
            "--setting-sources".into(),
            "project,local".into(),
            // `--tools` names built-in tools only: without this flag the
            // probe has the tools of the account's MCP servers.
            "--strict-mcp-config".into(),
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

/// What the pane of a `claude` that starts shows.
#[derive(PartialEq)]
enum Screen {
    Blank,
    /// The question of the trust dialog.
    Trust(String),
    Prompt,
    Unknown,
}

fn screen(pane: &str) -> Screen {
    if let Some(question) = trust_question(pane) {
        Screen::Trust(question)
    } else if pane
        .lines()
        .any(|l| l.trim_start().starts_with(STATUS_LINE))
    {
        Screen::Prompt
    } else if pane.trim().is_empty() {
        Screen::Blank
    } else {
        Screen::Unknown
    }
}

/// The question of a trust dialog on `pane`, as `Trust this folder? <path>`,
/// if one is shown.
fn trust_question(pane: &str) -> Option<String> {
    let mut lines = pane.lines().map(str::trim).filter(|l| !l.is_empty());
    let title = lines.find(|l| l.starts_with("Trust this "))?;
    Some(format!("{title} {}", lines.next().unwrap_or_default()))
}

/// Whether the line of `answer` on `pane` has the mark of the selection.
/// None while the answer is not painted.
fn selected(pane: &str, answer: &str) -> Option<bool> {
    let (before, _) = pane.lines().find_map(|l| l.split_once(answer))?;
    Some(before.contains(['❯', '>']))
}

/// The key that brings the trust dialog on `pane` nearer to "Yes". None when
/// the pane does not say which one answer is selected.
fn trust_key(pane: &str) -> Option<&'static str> {
    match (selected(pane, "Yes, I trust")?, selected(pane, "No, exit")?) {
        (true, false) => Some("Enter"),
        (false, true) => Some("Down"),
        _ => None,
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
                "#!/bin/sh\ncat > '{0}.tmp' && mv '{0}.tmp' '{0}'\necho {STATUS_LINE}\n",
                usage.display()
            ),
        )?;
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let settings = serde_json::json!({
            "statusLine": {"type": "command", "command": script, "refreshInterval": 60},
            "claudeMdExcludes": crate::runtime::ancestor_memory_excludes(&self.dir),
            "env": crate::runtime::settings_env(),
        });
        std::fs::write(self.dir.join("settings.json"), settings.to_string())
    }

    async fn alive(&self) -> bool {
        self.tmux
            .call(&["has-session", "-t", &self.cfg.tmux_session])
            .await
            .is_some()
    }

    async fn keys(&self, text: &str) {
        self.tmux
            .call(&["send-keys", "-t", &self.cfg.tmux_session, "-l", text])
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.tmux
            .call(&["send-keys", "-t", &self.cfg.tmux_session, "Enter"])
            .await;
    }

    /// Kills what is left and starts a new session, and accepts the trust
    /// dialog a fresh probe directory shows once. `claude` asks about the
    /// whole repository when the directory is inside one; the probe does
    /// not grant that, and the session ends with the reason as the error.
    async fn restart(&self) -> Result<(), String> {
        self.tmux
            .call(&["kill-session", "-t", &self.cfg.tmux_session])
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
        self.tmux.new_session(&args).await?;
        let wait = Duration::from_secs(self.cfg.start_wait_s);
        let mut last = Screen::Blank;
        match tokio::time::timeout(wait, self.pass_first_screen(&mut last)).await {
            Ok(passed) => passed,
            Err(_) if last == Screen::Unknown => Err(format!(
                "claude shows a screen the probe does not know, without the probe's status \
                 line after {wait:?}: `tmux -S tmux.sock attach` in state_dir shows it"
            )),
            Err(_) => Err(format!(
                "claude did not get past its first screen in {wait:?}"
            )),
        }
    }

    /// Waits for the prompt of `claude`, and answers the trust dialog before
    /// it. The dialog starts at "No, exit", and `claude` can miss a key that
    /// comes before it reads any. So Enter waits until the pane shows "Yes"
    /// as selected, and a key without an effect is sent again. A screen that
    /// is neither gets no key: Enter could accept what it asks. `last` is the
    /// screen seen last.
    async fn pass_first_screen(&self, last: &mut Screen) -> Result<(), String> {
        let mut sent: Option<(&str, Instant)> = None;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Some(pane) = self
                .tmux
                .call(&["capture-pane", "-p", "-t", &self.cfg.tmux_session])
                .await
            else {
                // The session has ended. The next look of `run` reports it.
                return Ok(());
            };
            *last = screen(&pane);
            let question = match last {
                Screen::Prompt => return Ok(()),
                Screen::Blank | Screen::Unknown => continue,
                Screen::Trust(question) => question,
            };
            if !question.starts_with("Trust this folder?") {
                self.tmux
                    .call(&["kill-session", "-t", &self.cfg.tmux_session])
                    .await;
                return Err(format!(
                    "claude asks \"{question}\" and the probe trusts only its own folder: \
                     put state_dir outside a git repository"
                ));
            }
            if let Some(key) = trust_key(&pane)
                && sent.is_none_or(|(before, at)| before != key || at.elapsed() >= KEY_WAIT)
            {
                self.tmux
                    .call(&["send-keys", "-t", &self.cfg.tmux_session, key])
                    .await;
                sent = Some((key, Instant::now()));
            }
        }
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
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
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
