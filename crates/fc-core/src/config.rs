//! The core's config file, parsed and checked at startup (the boundary):
//! everything after this reads typed values.

use fc_domain::model::{CoreConfig, RuntimeChoice, Tier};
use fc_domain::{Actor, PoolId, RepoName, RuntimeName};
use fc_github::{Credentials, Secret};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parsing {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    listen: SocketAddr,
    database_url: String,
    tls_dir: PathBuf,
    #[serde(default = "default_tls_names")]
    tls_names: Vec<String>,
    #[serde(default = "default_poll_fast_ms")]
    poll_fast_ms: u64,
    #[serde(default = "default_poll_slow_ms")]
    poll_slow_ms: u64,
    /// The status checks the ruleset of an enrolled repo requires (flow 6 §3):
    /// by default the aggregate CI job `gates` and the agent review's status
    /// `review` (docs/08-quality-gates.md).
    #[serde(default = "default_required_checks")]
    required_checks: Vec<String>,
    github: GitHubFile,
    #[serde(default)]
    credentials: Option<CredentialsFile>,
    #[serde(default)]
    operator_tokens: Vec<OperatorToken>,
    #[serde(default)]
    tiers: BTreeMap<Tier, Vec<TierChoice>>,
    /// Where daemons clone and push a repo, when not GitHub: a path or URL.
    #[serde(default)]
    remotes: BTreeMap<String, String>,
}

fn default_tls_names() -> Vec<String> {
    vec!["localhost".into(), "127.0.0.1".into()]
}

fn default_required_checks() -> Vec<String> {
    vec!["gates".into(), "review".into()]
}

fn default_poll_fast_ms() -> u64 {
    60_000
}

fn default_poll_slow_ms() -> u64 {
    300_000
}

#[derive(Debug, Deserialize)]
#[serde(tag = "backend", rename_all = "kebab-case", deny_unknown_fields)]
enum GitHubFile {
    Http,
    /// A JSON-file GitHub for tests (`fc_github::FileFake`).
    Fake {
        path: PathBuf,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
enum CredentialsFile {
    /// J105: the user's `gh` token, from `token_file` or `gh auth token`.
    Dev {
        token_file: Option<PathBuf>,
    },
    App {
        app_id: u64,
        key_file: PathBuf,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorToken {
    pub actor: OperatorActor,
    /// `sha256:<hex>` of the token, as `factory-core token-hash` prints it.
    pub hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperatorActor {
    User,
    Driver,
}

impl OperatorActor {
    #[must_use]
    pub fn actor(self) -> Actor {
        match self {
            Self::User => Actor::User,
            Self::Driver => Actor::Driver,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TierChoice {
    runtime: String,
    model: String,
    pool: Option<String>,
}

#[derive(Debug)]
pub enum GitHubBackend {
    Http(Credentials),
    Fake(PathBuf),
}

#[derive(Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub database_url: String,
    pub tls_dir: PathBuf,
    pub tls_names: Vec<String>,
    pub poll_fast: Duration,
    pub poll_slow: Duration,
    pub required_checks: Vec<String>,
    pub github: GitHubBackend,
    pub operator_tokens: Vec<OperatorToken>,
    pub runtime: CoreConfig,
    pub remotes: BTreeMap<RepoName, String>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let file: File = toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })?;
        let github = match file.github {
            GitHubFile::Fake { path } => GitHubBackend::Fake(path),
            GitHubFile::Http => GitHubBackend::Http(credentials(file.credentials)?),
        };
        if let Some(bad) = file
            .operator_tokens
            .iter()
            .find(|t| !t.hash.starts_with("sha256:"))
        {
            return Err(ConfigError::Invalid(format!(
                "operator token hash {:?} is not sha256:<hex>",
                bad.hash
            )));
        }
        let tiers = file
            .tiers
            .into_iter()
            .map(|(tier, choices)| {
                let choices = choices
                    .into_iter()
                    .map(|c| RuntimeChoice {
                        runtime: RuntimeName(c.runtime),
                        model: c.model,
                        pool: c.pool.map(PoolId),
                    })
                    .collect();
                (tier, choices)
            })
            .collect();
        Ok(Self {
            listen: file.listen,
            database_url: file.database_url,
            tls_dir: file.tls_dir,
            tls_names: file.tls_names,
            poll_fast: Duration::from_millis(file.poll_fast_ms),
            poll_slow: Duration::from_millis(file.poll_slow_ms),
            required_checks: file.required_checks,
            github,
            operator_tokens: file.operator_tokens,
            runtime: CoreConfig { tiers },
            remotes: file
                .remotes
                .into_iter()
                .map(|(repo, remote)| (RepoName(repo), remote))
                .collect(),
        })
    }

    #[must_use]
    pub fn dev_mode(&self) -> bool {
        match &self.github {
            GitHubBackend::Http(Credentials::Dev { .. }) | GitHubBackend::Fake(_) => true,
            GitHubBackend::Http(Credentials::App { .. }) => false,
        }
    }
}

/// J105: the dev token is read once at startup, from a file or from `gh`.
fn credentials(file: Option<CredentialsFile>) -> Result<Credentials, ConfigError> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })
    };
    match file {
        None => Err(ConfigError::Invalid(
            "github backend http needs a [credentials] section".into(),
        )),
        Some(CredentialsFile::Dev {
            token_file: Some(path),
        }) => Ok(Credentials::Dev {
            token: Secret::new(read(&path)?.trim()),
        }),
        Some(CredentialsFile::Dev { token_file: None }) => {
            let out = std::process::Command::new("gh")
                .args(["auth", "token"])
                .output()
                .map_err(|e| ConfigError::Invalid(format!("running `gh auth token`: {e}")))?;
            let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !out.status.success() || token.is_empty() {
                return Err(ConfigError::Invalid(
                    "`gh auth token` gave no token: log in with `gh auth login` or set token_file"
                        .into(),
                ));
            }
            Ok(Credentials::Dev {
                token: Secret::new(token),
            })
        }
        Some(CredentialsFile::App { app_id, key_file }) => Ok(Credentials::App {
            app_id,
            key: Secret::new(read(&key_file)?),
        }),
    }
}

/// The stored form of a token: `sha256:` and the hex of its SHA-256.
#[must_use]
pub fn token_hash(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.trim().as_bytes());
    format!("sha256:{}", crate::hex(&digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Config {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.toml");
        std::fs::write(&path, text).unwrap();
        Config::load(&path).unwrap()
    }

    const BASE: &str =
        "listen = \"127.0.0.1:0\"\ndatabase_url = \"postgres://x\"\ntls_dir = \"/t\"\n";

    #[test]
    fn an_enrolled_repo_requires_gates_and_review_unless_the_config_names_its_checks() {
        let default = load(&format!(
            "{BASE}[github]\nbackend = \"fake\"\npath = \"/g\"\n"
        ));
        assert_eq!(default.required_checks, ["gates", "review"]);
        let named = load(&format!(
            "{BASE}required_checks = [\"ci\"]\n[github]\nbackend = \"fake\"\npath = \"/g\"\n"
        ));
        assert_eq!(named.required_checks, ["ci"]);
    }
}
