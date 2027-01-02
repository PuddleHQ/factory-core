//! The daemon's TOML config, parsed and checked once at start.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use serde::Deserialize;

use crate::link::RUN_ENDS;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// `https://host:port` of the core's `HostLink` service.
    pub core_url: String,
    /// The PEM CA (or self-signed cert) the core's TLS cert must chain to.
    pub ca_cert: PathBuf,
    /// The TLS name to check; defaults to the host of `core_url`.
    pub tls_domain: Option<String>,
    pub host_id: String,
    /// A file holding the bearer host token from `core host add`.
    pub host_token_file: PathBuf,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Spool, attempt records, sockets and per-attempt files.
    pub state_dir: PathBuf,
    /// Worktrees: `<work_root>/<task_id>/a<attempt>` (§3.10).
    pub work_root: PathBuf,
    /// One bare mirror clone per repo.
    pub mirror_root: PathBuf,
    /// `{repo}` is replaced by `Worktree.repo`. A repo that is a path or a
    /// URL is used as it is.
    #[serde(default = "default_repo_url")]
    pub repo_url_template: String,
    pub max_jobs: Option<u32>,
    pub load_ceiling_pct: Option<u32>,
    #[serde(default)]
    pub resources: ResourceOverrides,
    #[serde(default)]
    pub runtimes: BTreeMap<String, RuntimeConfig>,
    #[serde(default)]
    pub probe: ProbeConfig,
    /// How often a running attempt's process group and worktree are sampled.
    #[serde(default = "default_resource_sample_ms")]
    pub resource_sample_ms: u64,
    /// The limit on the placement of a judged head, in seconds: the fetch,
    /// the checkout and the diff together (default 5 min, F5-J41). From 1 to
    /// 500.
    #[serde(default = "default_judged_placement_s")]
    pub judged_placement_s: u64,
    /// The limit on one try to read the remote head of a branch after a run,
    /// in seconds (default 30, F5-J80). There are three tries. From 1 to 60.
    #[serde(default = "default_remote_head_try_s")]
    pub remote_head_try_s: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceOverrides {
    pub cores: Option<u32>,
    pub ram_mb: Option<u64>,
    pub disk_gb_free: Option<u64>,
    pub disk_gb_total: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// `claude-cli`: the `claude` binary (a mise shim is resolved); default
    /// from `PATH`. `fake`: the `fc-fake-runtime` binary, required.
    pub bin: Option<PathBuf>,
    #[serde(default = "one")]
    pub slots: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeConfig {
    /// `USAGE_PROBE_MIN` in seconds (default 10 min, §1.6).
    #[serde(default = "default_probe_interval")]
    pub interval_s: u64,
    /// The cap of the restart backoff 1, 2, 4 … (default 10 min).
    #[serde(default = "default_probe_restart_max")]
    pub restart_max_s: u64,
    /// The unit of the restart backoff (default 60 s: 1, 2, 4 … minutes).
    #[serde(default = "default_probe_restart_unit")]
    pub restart_unit_s: u64,
    #[serde(default = "default_tmux_session")]
    pub tmux_session: String,
    /// The program run in tmux; default the resolved `claude` binary.
    pub command: Option<PathBuf>,
    /// The prompt sent each interval.
    #[serde(default = "default_probe_prompt")]
    pub prompt: String,
    /// How long one prompt may take to refresh the status line, in seconds.
    /// Without it: half the interval, and 120 s at most. From 1 to 3600.
    pub refresh_wait_s: Option<u64>,
    /// How long `claude` may take to show its prompt, the trust dialog
    /// included, in seconds (default 30, F5-J82). It painted within a second
    /// of its start on 2.1.355. From 1 to 600.
    #[serde(default = "default_probe_start_wait")]
    pub start_wait_s: u64,
}

impl Default for ProbeConfig {
    #[expect(
        clippy::expect_used,
        reason = "parses a constant empty table, and every probe field has a serde default"
    )]
    fn default() -> Self {
        toml::from_str("").expect("every probe field has a default")
    }
}

/// The core's `knobs::START_DEADLINE`, which a test ties to this. It ends an
/// attempt that has not started by then.
pub const START_DEADLINE_S: u64 = 600;

/// The highest `judged_placement_s`. The daemon has to say why a placement
/// ended before the core's deadline does it. Between them are the wait for an
/// earlier attempt, which comes before the placement, and 60 s: for the 10 s
/// that the daemon waits for the git processes it killed, for the removal of
/// the directory and for the way to the core.
const JUDGED_PLACEMENT_MAX_S: u64 = START_DEADLINE_S - 60 - RUN_ENDS.as_secs();

/// The highest `remote_head_try_s`. The three tries, their pauses and the
/// ends of their git processes then take less than the 5 min after which the
/// core gives up on a run that it had killed (F5-J55).
const REMOTE_HEAD_TRY_MAX_S: u64 = 60;

/// What Linux takes for the path of a socket, without the closing zero.
const SOCKET_PATH_MAX: usize = 107;

/// The highest `probe.refresh_wait_s`: an hour, six of the default
/// intervals. A wait without a limit can lie past the end of the clock.
const REFRESH_WAIT_MAX_S: u64 = 3600;

/// The highest `probe.start_wait_s`: half the 20 min after which the core
/// takes the usage numbers for too old.
const START_WAIT_MAX_S: u64 = 600;

fn default_repo_url() -> String {
    "https://github.com/{repo}.git".to_owned()
}
fn default_resource_sample_ms() -> u64 {
    10_000
}
fn default_judged_placement_s() -> u64 {
    300
}
/// Longer than the 20 s for which the credential helper waits for a token.
fn default_remote_head_try_s() -> u64 {
    30
}

fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}
fn default_probe_interval() -> u64 {
    600
}
fn default_probe_restart_max() -> u64 {
    600
}
fn default_probe_restart_unit() -> u64 {
    60
}
fn default_probe_start_wait() -> u64 {
    30
}
fn default_tmux_session() -> String {
    "fc-usage-probe".to_owned()
}
fn default_probe_prompt() -> String {
    "Reply with the single word ok.".to_owned()
}

/// What `toml` says of an error, without the text of the file that it quotes: a
/// token can stand there. The core's config does the same.
fn without_values(message: &str) -> String {
    let Some((quoting, expected)) = message.rsplit_once(", expected ") else {
        // Such as ``missing field `host_id` ``, which names a key of ours.
        return message.to_owned();
    };
    let said = quoting.split(['`', '"']).next().unwrap_or_default();
    format!("{}, expected {expected}", said.trim_end())
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&text).map_err(|error| {
            let before = error.span().and_then(|span| text.get(..span.start));
            anyhow!(
                "parsing {}: line {}: {}",
                path.display(),
                before.map_or(1, |before| before.matches('\n').count() + 1),
                without_values(error.message())
            )
        })?;
        if !cfg.core_url.starts_with("https://") {
            bail!("core_url must be https:// (the stream carries tokens, J91)");
        }
        fc_proto::remote::check(&cfg.repo_url_template)
            .map_err(|why| anyhow!("repo_url_template {why}"))?;
        // A mirror is known by this URL (F5-J162). Git writes the whole path of a relative one
        // into the mirror, and the daemon reads no space at the end from there.
        cfg.repo_url_template = cfg.repo_url_template.trim().to_owned();
        let template = &cfg.repo_url_template;
        // As git tells `host:path` from a path.
        let host = template.split_once(':').map(|(host, _)| host);
        if !template.starts_with('/') && host.is_none_or(|host| host.contains('/')) {
            bail!(
                "repo_url_template is a relative path. Write a URL, or the path from the root, \
                 with a / in front"
            );
        }
        if !(1..=JUDGED_PLACEMENT_MAX_S).contains(&cfg.judged_placement_s) {
            bail!(
                "judged_placement_s is {}, and must be from 1 to {JUDGED_PLACEMENT_MAX_S}: the \
                 core ends an attempt that has not started after {START_DEADLINE_S} s",
                cfg.judged_placement_s
            );
        }
        if !(1..=REMOTE_HEAD_TRY_MAX_S).contains(&cfg.remote_head_try_s) {
            bail!(
                "remote_head_try_s is {}, and must be from 1 to {REMOTE_HEAD_TRY_MAX_S}: with 0 \
                 no head is ever read, and with more a killed run is reported too late",
                cfg.remote_head_try_s
            );
        }
        if let Some(wait) = cfg.probe.refresh_wait_s
            && !(1..=REFRESH_WAIT_MAX_S).contains(&wait)
        {
            bail!(
                "probe.refresh_wait_s is {wait}, and must be from 1 to {REFRESH_WAIT_MAX_S}: \
                 with 0 no answer is in time, and the probe restarts for ever"
            );
        }
        if !(1..=START_WAIT_MAX_S).contains(&cfg.probe.start_wait_s) {
            bail!(
                "probe.start_wait_s is {}, and must be from 1 to {START_WAIT_MAX_S}: with 0 no \
                 claude starts in time, and with more a failed start is reported too late",
                cfg.probe.start_wait_s
            );
        }
        for socket in [cfg.cred_socket(), cfg.mcp_socket(), cfg.tmux_socket()] {
            let bytes = socket.as_os_str().len();
            if bytes > SOCKET_PATH_MAX {
                bail!(
                    "state_dir is too long: {} is {bytes} bytes, and the path of a socket has at \
                     most {SOCKET_PATH_MAX}",
                    socket.display()
                );
            }
        }
        for (name, rt) in &cfg.runtimes {
            match name.as_str() {
                "claude-cli" => {}
                "fake" if rt.bin.is_some() => {}
                "fake" => bail!("runtimes.fake needs `bin`"),
                other => bail!("unknown runtime `{other}`"),
            }
        }
        Ok(cfg)
    }

    #[must_use]
    pub fn tls_domain(&self) -> String {
        self.tls_domain.clone().unwrap_or_else(|| {
            let rest = self.core_url.trim_start_matches("https://");
            let host = rest.split(['/', ':']).next().unwrap_or(rest);
            host.to_owned()
        })
    }

    #[must_use]
    pub fn repo_url(&self, repo: &str) -> String {
        let repo = repo.trim();
        if repo.starts_with('/') || repo.contains(':') {
            repo.to_owned()
        } else {
            self.repo_url_template.replace("{repo}", repo)
        }
    }

    pub fn host_token(&self) -> anyhow::Result<String> {
        let t = std::fs::read_to_string(&self.host_token_file)
            .context("reading the file that `host_token_file` names")?;
        Ok(t.trim().to_owned())
    }

    #[must_use]
    pub fn cred_socket(&self) -> PathBuf {
        self.state_dir.join("cred.sock")
    }

    #[must_use]
    pub fn mcp_socket(&self) -> PathBuf {
        self.state_dir.join("mcp.sock")
    }

    /// The socket of the usage probe's tmux server. Its folder and not the
    /// host name tells two daemons of one user apart (F5-J77).
    #[must_use]
    pub fn tmux_socket(&self) -> PathBuf {
        self.state_dir.join("tmux.sock")
    }
}
