//! The core's config file, parsed and checked at startup (the boundary):
//! everything after this reads typed values.

use crate::crash::Secrets;
use crate::tls::TlsFiles;
use fc_domain::decision::Person;
use fc_domain::model::{CoreConfig, RuntimeChoice, Tier};
use fc_domain::{Actor, PoolId, RepoName, RuntimeName};
use fc_github::{Credentials, Secret};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

/// No error shows a value of the file: a secret can stand in it, also in the
/// wrong place.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("parsing {path}: line {line}: {message}")]
    Parse {
        path: PathBuf,
        line: usize,
        message: String,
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
    /// Where daemons clone and push a repo, when not GitHub: a path, or a URL without a login.
    #[serde(default)]
    remotes: BTreeMap<String, String>,
    /// The repository of factory-core, which gets the bug of each surgery.
    #[serde(default)]
    factory_repo: Option<String>,
    /// Where `factory-core crash-marker` puts the marker of a crash loop, and a boot
    /// finds it.
    #[serde(default)]
    state_dir: Option<PathBuf>,
    /// Only `factory-core dump` uses it.
    #[serde(default)]
    backup: Option<Backup>,
    #[serde(default)]
    page: Option<Page>,
}

/// The page for a person (flow 2 §12). Without it the core serves none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// A loopback address: the page speaks plain HTTP.
    pub listen: SocketAddr,
    /// The folder of the built page.
    pub dir: PathBuf,
}

/// Where `factory-core dump` puts the dumps, and what it runs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    /// No default: a dump beside the database is lost with it.
    pub dir: PathBuf,
    /// The folder of `pg_dump` and `pg_restore`, not older than the server.
    pub pg_bin: PathBuf,
    /// How many dumps stay.
    #[serde(default = "default_keep")]
    pub keep: usize,
}

fn default_keep() -> usize {
    14
}

fn read(path: &Path) -> Result<File, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_owned(),
        source,
    })?;
    toml::from_str(&text).map_err(|error| {
        let before = error.span().and_then(|span| text.get(..span.start));
        ConfigError::Parse {
            path: path.to_owned(),
            line: before.map_or(1, |before| before.matches('\n').count() + 1),
            message: without_values(error.message()),
        }
    })
}

/// The database URL and the backup settings of the config at `path`. It reads no
/// credential: a dump needs none.
pub fn backup(path: &Path) -> Result<(String, Backup), ConfigError> {
    let file = read(path)?;
    let backup = file.backup.ok_or_else(|| {
        ConfigError::Invalid(
            "the config has no [backup] section: set `dir`, the folder for the dumps, and \
             `pg_bin`, the folder of pg_dump"
                .into(),
        )
    })?;
    Ok((file.database_url, backup))
}

/// The database URL of the config at `path`, which needs nothing else to be right.
pub fn database_url(path: &Path) -> Result<String, ConfigError> {
    Ok(read(path)?.database_url)
}

/// What `factory-core crash-marker` needs of the config at `path`. It starts no
/// `gh`: a token of GitHub is known by its form.
pub(crate) fn for_a_crash(
    path: &Path,
) -> Result<(Option<PathBuf>, Result<Secrets, String>), ConfigError> {
    let file = read(path)?;
    Ok((state_dir(&file)?, secrets(&file)))
}

fn state_dir(file: &File) -> Result<Option<PathBuf>, ConfigError> {
    match &file.state_dir {
        Some(dir) if !dir.is_absolute() => Err(ConfigError::Invalid(
            "state_dir must be an absolute path".into(),
        )),
        dir => Ok(dir.clone()),
    }
}

fn remotes(file: BTreeMap<String, String>) -> Result<BTreeMap<RepoName, String>, ConfigError> {
    let checked = file.into_iter().map(|(repo, remote)| {
        fc_proto::remote::check(&remote).map_err(|why| {
            ConfigError::Invalid(format!("the remote of `{repo}` in [remotes] {why}"))
        })?;
        Ok((RepoName(repo), remote))
    });
    checked.collect()
}

/// The secrets that the config has, and those in the files that it names. The error
/// says which one cannot be known.
fn secrets(file: &File) -> Result<Secrets, String> {
    let (mut known, mut keys) = (Vec::new(), Vec::new());
    let of_database = fc_store::client_env(&file.database_url)
        .map_err(|_| "`database_url` does not parse".to_owned())?;
    let password = of_database.iter().find(|(name, _)| *name == "PGPASSWORD");
    known.extend(password.map(|(_, value)| value.to_string_lossy().into_owned()));
    known.extend(file.remotes.values().flat_map(|url| secrets_in(url)));

    let credential = match &file.credentials {
        Some(CredentialsFile::Dev { token_file }) => {
            token_file.as_ref().map(|path| (path, &mut known))
        }
        Some(CredentialsFile::App { key_file, .. }) => Some((key_file, &mut keys)),
        None => None,
    };
    if let Some((path, of_its_kind)) = credential {
        let text = std::fs::read(path)
            .map_err(|_| "the file with the credential of GitHub cannot be read".to_owned())?;
        of_its_kind.push(String::from_utf8_lossy(&text).into_owned());
    }
    // The first start makes this one, so a core that never got so far has none.
    match std::fs::read(TlsFiles::in_dir(&file.tls_dir).key) {
        Ok(text) => keys.push(String::from_utf8_lossy(&text).into_owned()),
        // The core can have been started in another folder.
        Err(_) if !file.tls_dir.is_absolute() => {
            return Err("`tls_dir` is not an absolute path, and there is no private key".into());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("the private key in `tls_dir` cannot be read".into()),
    }
    let mut secrets = Secrets::new(&known);
    for key in keys {
        secrets.add_key(&key);
    }
    // The hosts need none of this: the core makes their tokens, and all start with `fch_`.
    let operators = file.operator_tokens.iter();
    secrets.operators = operators.map(|token| token.hash.clone()).collect();
    // The token comes from `gh`, and an old one has the form of a commit.
    secrets.has_unknown_token = matches!(
        file.credentials,
        Some(CredentialsFile::Dev { token_file: None })
    );
    Ok(secrets)
}

/// The secrets in a URL, as they stand there: the password, and what is too long for a
/// name in the place of the user name, or for a setting in the query.
fn secrets_in(url: &str) -> Vec<String> {
    let after = url.split_once("://").map_or("", |(_, after)| after);
    let login = after.rsplit_once('@').map_or("", |(login, _)| login);
    let (user, password) = login.split_once(':').unwrap_or((login, ""));
    let query = after.split_once('?').map_or("", |(_, query)| query);
    let settings = query.split('&').filter_map(|part| part.split_once('='));
    let values = settings.map(|(_, value)| value);
    let long = values.chain([user]).filter(|text| text.len() >= 16);
    long.chain([password]).map(str::to_owned).collect()
}

/// What `toml` says of an error, without the text of the file that it quotes:
/// ``unknown field `x`, expected `y` `` becomes ``unknown field, expected `y` ``.
fn without_values(message: &str) -> String {
    let Some((quoting, expected)) = message.rsplit_once(", expected ") else {
        // Such as ``missing field `hash` ``, which names a key of ours.
        return message.to_owned();
    };
    let said = quoting.split(['`', '"']).next().unwrap_or_default();
    format!("{}, expected {expected}", said.trim_end())
}

fn default_tls_names() -> Vec<String> {
    vec!["localhost".into(), "127.0.0.1".into()]
}

fn default_required_checks() -> Vec<String> {
    vec!["gates".into(), "review".into()]
}

/// The shortest poll interval the config may set. An interval of 0 would
/// read GitHub in a loop with no pause.
const MIN_POLL_MS: u64 = 10;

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

    /// As the events of a decision name who gave the command.
    #[must_use]
    pub fn person(self) -> Person {
        match self {
            Self::User => Person::User,
            Self::Driver => Person::Driver,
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
    /// Without it no surgery can be opened that needs a new bug (flow 8 §7.1).
    pub factory_repo: Option<RepoName>,
    /// Without it no boot records a crash loop (flow 8 §5).
    pub state_dir: Option<PathBuf>,
    /// For what a boot takes from a marker into the event log.
    pub(crate) secrets: Result<Secrets, String>,
    pub page: Option<Page>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let file = read(path)?;
        let (state_dir, secrets) = (state_dir(&file)?, secrets(&file));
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
                "the hash of an operator token of `{}` is not sha256:<hex>, as \
                 `factory-core token-hash` prints it",
                bad.actor.actor()
            )));
        }
        // The first of the two would win, so the driver could act as the user.
        // The driver knows the shared token, so only a new one is the user's own.
        let tokens = &file.operator_tokens;
        let is_shared = |t: &&OperatorToken| {
            tokens
                .iter()
                .any(|other| other.hash == t.hash && other.actor != t.actor)
        };
        if tokens.iter().any(|t| is_shared(&t)) {
            return Err(ConfigError::Invalid(
                "the user and the driver have the same operator token, so the core cannot \
                 tell them apart. Make a new token for the user, and do not give it to the driver. \
                 Put its hash from `factory-core token-hash` in the entry of the user in \
                 operator_tokens. The driver keeps the old token"
                    .into(),
            ));
        }
        for (name, ms) in [
            ("poll_fast_ms", file.poll_fast_ms),
            ("poll_slow_ms", file.poll_slow_ms),
        ] {
            if ms < MIN_POLL_MS {
                return Err(ConfigError::Invalid(format!(
                    "{name} = {ms}: the least is {MIN_POLL_MS}"
                )));
            }
        }
        // A repo whose ruleset requires no check has no green head (F6-J18),
        // and nothing would say why its PRs never land.
        let checks = &file.required_checks;
        if checks.is_empty() || checks.iter().any(String::is_empty) {
            return Err(ConfigError::Invalid(
                "required_checks must name at least one check, and none may be empty".into(),
            ));
        }
        if let Some(repo) = &file.factory_repo {
            crate::operator::repo_fault(repo)
                .map_err(|why| ConfigError::Invalid(format!("factory_repo {why}")))?;
        }
        if file
            .page
            .as_ref()
            .is_some_and(|page| !page.listen.ip().is_loopback())
        {
            return Err(ConfigError::Invalid(
                "`listen` in [page] is not a loopback address, such as 127.0.0.1:7444. The page \
                 speaks plain HTTP, so no other machine may reach it"
                    .into(),
            ));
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
            remotes: remotes(file.remotes)?,
            factory_repo: file.factory_repo.map(RepoName),
            state_dir,
            secrets,
            page: file.page,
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

/// How long `gh auth token` may take. It can ask the keyring of the desktop, and a
/// locked one waits for a person whom a service does not have.
const GH_WITHIN: Duration = Duration::from_secs(60);

/// What a short command prints. At `limit` it is killed.
fn output_within(command: &mut std::process::Command, limit: Duration) -> io::Result<Output> {
    let piped = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = piped.spawn()?;
    let until = Instant::now() + limit;
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            child.kill()?;
            child.wait()?;
            let why = format!("no answer in {} s", limit.as_secs());
            return Err(io::Error::new(io::ErrorKind::TimedOut, why));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output()
}

/// J105: the dev token is read once at startup, from a file or from `gh`.
fn credentials(file: Option<CredentialsFile>) -> Result<Credentials, ConfigError> {
    let read = |key: &str, path: &Path| {
        std::fs::read_to_string(path).map_err(|error| {
            ConfigError::Invalid(format!("reading the file that `{key}` names: {error}"))
        })
    };
    match file {
        None => Err(ConfigError::Invalid(
            "github backend http needs a [credentials] section".into(),
        )),
        Some(CredentialsFile::Dev {
            token_file: Some(path),
        }) => Ok(Credentials::Dev {
            token: Secret::new(read("token_file", &path)?.trim()),
        }),
        Some(CredentialsFile::Dev { token_file: None }) => {
            let mut gh = std::process::Command::new("gh");
            let out = output_within(gh.args(["auth", "token"]), GH_WITHIN)
                .map_err(|e| ConfigError::Invalid(format!("`gh auth token` cannot be run: {e}")))?;
            let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !out.status.success() || token.is_empty() {
                return Err(ConfigError::Invalid(
                    "`gh auth token` prints nothing. Log in with `gh auth login`, or set token_file \
                     in core.toml"
                        .into(),
                ));
            }
            Ok(Credentials::Dev {
                token: Secret::new(token),
            })
        }
        Some(CredentialsFile::App { app_id, key_file }) => Ok(Credentials::App {
            app_id,
            key: Secret::new(read("key_file", &key_file)?),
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
        try_load(text).unwrap()
    }

    fn try_load(text: &str) -> Result<Config, ConfigError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.toml");
        std::fs::write(&path, text).unwrap();
        Config::load(&path)
    }

    const BASE: &str =
        "listen = \"127.0.0.1:0\"\ndatabase_url = \"postgres://x\"\ntls_dir = \"/t\"\n";

    const FAKE: &str = "[github]\nbackend = \"fake\"\npath = \"/g\"\n";

    fn http(credentials: &str) -> String {
        format!("{BASE}[github]\nbackend = \"http\"\n{credentials}")
    }

    #[test]
    fn a_command_gives_what_it_prints_and_is_killed_at_the_limit() {
        let sh = |script, limit| {
            let mut sh = std::process::Command::new("sh");
            output_within(sh.args(["-c", script]), limit)
        };
        let out = sh(
            "cat; echo token; echo why >&2; exit 3",
            Duration::from_mins(1),
        )
        .unwrap();
        assert_eq!(
            (out.status.code(), &out.stdout[..], &out.stderr[..]),
            (Some(3), &b"token\n"[..], &b"why\n"[..])
        );
        let start = Instant::now();
        let hung = sh("exec sleep 60", Duration::from_secs(1)).unwrap_err();
        assert_eq!(hung.to_string(), "no answer in 1 s");
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_minimal_config_takes_the_documented_defaults() {
        let config = load(&format!("{BASE}{FAKE}"));
        assert_eq!(
            (
                config.listen,
                config.database_url.as_str(),
                config.tls_dir.as_path(),
                config.tls_names,
                config.poll_fast,
                config.poll_slow,
                config.operator_tokens.len(),
                config.runtime,
                config.remotes,
            ),
            (
                SocketAddr::from(([127, 0, 0, 1], 0)),
                "postgres://x",
                Path::new("/t"),
                vec!["localhost".to_owned(), "127.0.0.1".to_owned()],
                Duration::from_secs(60),
                Duration::from_secs(300),
                0,
                CoreConfig::default(),
                BTreeMap::new(),
            )
        );
        assert!(
            matches!(&config.github, GitHubBackend::Fake(path) if path == Path::new("/g")),
            "{:?}",
            config.github
        );
    }

    #[test]
    fn the_repository_of_the_factory_is_optional_and_checked() {
        let with = |repo: &str| format!("factory_repo = \"{repo}\"\n{BASE}{FAKE}");
        assert_eq!(load(&format!("{BASE}{FAKE}")).factory_repo, None);
        let repo = load(&with("acme/factory")).factory_repo;
        assert_eq!(repo, Some("acme/factory".into()));
        let refused = |repo: &str| try_load(&with(repo)).unwrap_err().to_string();
        assert_eq!(refused("factory"), "factory_repo is not owner/repo");
        assert_eq!(
            refused("acme/factory.git"),
            "factory_repo is not a repository on GitHub: its name ends in '.git'"
        );
    }

    #[test]
    fn the_folder_of_the_crash_markers_is_optional_and_absolute() {
        let with = |dir: &str| format!("state_dir = \"{dir}\"\n{BASE}{FAKE}");
        assert_eq!(load(&format!("{BASE}{FAKE}")).state_dir, None);
        assert_eq!(load(&with("/state")).state_dir, Some("/state".into()));
        let refused = try_load(&with("state")).unwrap_err().to_string();
        assert!(
            refused.ends_with("state_dir must be an absolute path"),
            "{refused}"
        );
    }

    #[test]
    fn a_remote_with_a_login_is_refused_by_the_name_of_its_repo() {
        let with = |remote: &str| {
            let remotes = format!("[remotes]\n\"a/fine\" = \"/srv/a\"\n\"a/b\" = \"{remote}\"\n");
            try_load(&format!("{BASE}{FAKE}{remotes}"))
        };
        let taken = with("ssh://git@git.example/a/b.git").unwrap().remotes;
        assert_eq!(taken[&"a/b".into()], "ssh://git@git.example/a/b.git");
        assert_eq!(
            with("https://bot:x@git.example/a/b.git")
                .unwrap_err()
                .to_string(),
            "the remote of `a/b` in [remotes] has a login, a query or a fragment in its URL. A \
             secret can stand there, and the URL goes into logs and events. Leave it out: the \
             credential helper of the daemon gives git the token of the attempt. A server that \
             does not take that token needs ssh with a key"
        );
    }

    #[test]
    fn the_login_in_a_url_is_a_secret_unless_it_is_only_a_name() {
        let of = |url: &str| secrets_in(url).join(" ");
        assert_eq!(of("https://bot:p%40s@example.com/a.git"), "p%40s");
        assert_eq!(
            of("https://a-token-in-place@example.com/a"),
            "a-token-in-place "
        );
        assert_eq!(
            of("https://a-token-in-place:x@example.com/a"),
            "a-token-in-place x"
        );
        assert_eq!(of("ssh://not-a-token-yet@example.com/a"), "");
        assert_eq!(of("https://example.com/a.git"), "");
        assert_eq!(of("/srv/a.git"), "");
        let query = "https://example.com/a?depth=1&key=a-token-in-place&x";
        assert_eq!(of(query), "a-token-in-place ");
    }

    #[test]
    fn the_backup_settings_are_read_without_the_credential() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.toml");
        let github = http("[credentials]\nmode = \"dev\"\ntoken_file = \"/not/there\"\n");
        let read = |section: &str| {
            std::fs::write(&path, format!("{github}{section}")).unwrap();
            backup(&path).map(|(url, b)| (url, b.dir, b.pg_bin, b.keep))
        };
        let folders = "[backup]\ndir = \"/dumps\"\npg_bin = \"/pg/bin\"\n";
        let expected = |keep| {
            let (dir, pg_bin) = (PathBuf::from("/dumps"), PathBuf::from("/pg/bin"));
            ("postgres://x".to_owned(), dir, pg_bin, keep)
        };

        assert_eq!(read(folders).unwrap(), expected(14));
        assert_eq!(read(&format!("{folders}keep = 3\n")).unwrap(), expected(3));
        assert_eq!(
            read("").unwrap_err().to_string(),
            "the config has no [backup] section: set `dir`, the folder for the dumps, and \
             `pg_bin`, the folder of pg_dump"
        );
    }

    #[test]
    fn a_full_config_is_read_into_typed_values() {
        let hash = token_hash("t");
        let config = load(&format!(
            "listen = \"0.0.0.0:7443\"\ndatabase_url = \"postgres://y\"\ntls_dir = \"/tls\"\n\
             tls_names = [\"core.lan\"]\npoll_fast_ms = 250\npoll_slow_ms = 1500\n\
             {FAKE}\
             [[operator_tokens]]\nactor = \"user\"\nhash = \"{hash}\"\n\
             [[operator_tokens]]\nactor = \"driver\"\nhash = \"sha256:00\"\n\
             [[tiers.standard]]\nruntime = \"claude-cli\"\nmodel = \"sonnet\"\npool = \"sub\"\n\
             [[tiers.standard]]\nruntime = \"fake\"\nmodel = \"scripted\"\n\
             [remotes]\n\"acme/widgets\" = \"/srv/widgets.git\"\n"
        ));
        let tokens: Vec<(Actor, &str)> = config
            .operator_tokens
            .iter()
            .map(|t| (t.actor.actor(), t.hash.as_str()))
            .collect();
        assert_eq!(
            tokens,
            [(Actor::User, hash.as_str()), (Actor::Driver, "sha256:00")]
        );
        assert_eq!(
            (
                config.listen,
                config.tls_names,
                config.poll_fast,
                config.poll_slow,
                config.runtime,
                config.remotes,
            ),
            (
                SocketAddr::from(([0, 0, 0, 0], 7443)),
                vec!["core.lan".to_owned()],
                Duration::from_millis(250),
                Duration::from_millis(1_500),
                CoreConfig {
                    tiers: [(
                        Tier::Standard,
                        vec![
                            RuntimeChoice {
                                runtime: RuntimeName("claude-cli".into()),
                                model: "sonnet".into(),
                                pool: Some(PoolId("sub".into())),
                            },
                            RuntimeChoice {
                                runtime: RuntimeName("fake".into()),
                                model: "scripted".into(),
                                pool: None,
                            },
                        ],
                    )]
                    .into(),
                },
                [(RepoName("acme/widgets".into()), "/srv/widgets.git".into())].into(),
            )
        );
    }

    #[test]
    fn the_page_is_off_unless_the_config_has_it() {
        assert_eq!(load(&format!("{BASE}{FAKE}")).page, None);
        let page = |listen: &str| {
            let page = format!("[page]\nlisten = \"{listen}\"\ndir = \"/p\"\n");
            try_load(&format!("{BASE}{FAKE}{page}")).map(|config| config.page)
        };
        for listen in ["127.0.0.1:7444", "[::1]:7444"] {
            let expected = Page {
                listen: listen.parse().unwrap(),
                dir: PathBuf::from("/p"),
            };
            assert_eq!(page(listen).unwrap(), Some(expected));
        }
        assert!(matches!(
            page("10.0.0.1:7444"),
            Err(ConfigError::Invalid(_))
        ));
    }

    #[test]
    fn a_missing_or_malformed_file_names_its_path() {
        let missing = Config::load(Path::new("/nonexistent/core.toml")).unwrap_err();
        assert_eq!(
            missing.to_string(),
            "reading /nonexistent/core.toml: No such file or directory (os error 2)"
        );
        let unknown_key = try_load(&format!("{BASE}{FAKE}colour = 1\n")).unwrap_err();
        assert!(
            matches!(&unknown_key, ConfigError::Parse { path, .. } if path.ends_with("core.toml")),
            "{unknown_key:?}"
        );
        // A `[github]` with a key too many is refused as a whole.
        let why = unknown_key.to_string();
        assert!(
            why.ends_with("core.toml: line 4: unknown field, expected `path`"),
            "{why}"
        );
    }

    #[test]
    fn a_poll_interval_under_the_minimum_is_refused() {
        let with = |fast: u64, slow: u64| {
            try_load(&format!(
                "{BASE}poll_fast_ms = {fast}\npoll_slow_ms = {slow}\n{FAKE}"
            ))
        };

        assert_eq!(
            with(0, 300_000).unwrap_err().to_string(),
            "poll_fast_ms = 0: the least is 10"
        );
        assert_eq!(
            with(60_000, 9).unwrap_err().to_string(),
            "poll_slow_ms = 9: the least is 10"
        );
        let least = with(10, 10).unwrap();
        assert_eq!(
            (least.poll_fast, least.poll_slow),
            (Duration::from_millis(10), Duration::from_millis(10))
        );
    }

    #[test]
    fn an_operator_token_hash_must_be_sha256() {
        let bad = try_load(&format!(
            "{BASE}{FAKE}[[operator_tokens]]\nactor = \"user\"\nhash = \"md5:00\"\n"
        ))
        .unwrap_err();
        assert_eq!(
            bad.to_string(),
            "the hash of an operator token of `user` is not sha256:<hex>, as \
             `factory-core token-hash` prints it"
        );
    }

    #[test]
    fn a_secret_in_any_place_of_the_file_is_in_no_error() {
        let user = "[[operator_tokens]]\nactor = \"user\"\n";
        let driver = user.replace("user", "driver");
        let shared = "hash = \"sha256:HUNTER2\"\n";
        let files = [
            format!("{BASE}{FAKE}{user}hash = \"HUNTER2\"\n"),
            format!("{BASE}{FAKE}{user}{shared}{driver}{shared}"),
            format!("{BASE}{FAKE}{user}HUNTER2 = \"x\"\n"),
            format!("{BASE}{FAKE}[[operator_tokens]]\nactor = \"HUNTER2\"\nhash = \"\"\n"),
            format!("{BASE}operator_tokens = [\"a, expected HUNTER2\"]\n{FAKE}"),
            format!("{BASE}credentials = \"HUNTER2\"\n{FAKE}"),
            format!("{BASE}poll_fast_ms = \"HUNTER2\"\n{FAKE}"),
            format!("{BASE}factory_repo = \"HUNTER2\"\n{FAKE}"),
            format!("{BASE}factory_repo = \"x/HUNTER2.git\"\n{FAKE}"),
            format!("{BASE}state_dir = \"HUNTER2\"\n{FAKE}"),
            format!("{BASE}{FAKE}[remotes]\n\"a/b\" = \"https://HUNTER2@h/a.git\"\n"),
            format!("{BASE}HUNTER2 = 1\nHUNTER2 = 2\n{FAKE}"),
            format!("{BASE}[tiers.HUNTER2]\n{FAKE}"),
            format!("{BASE}database_url = \"postgres://u:HUNTER2@h/db\"\n{FAKE}"),
            format!("{BASE}{FAKE}database_url = \"postgres://u:HUNTER2@h/db\n"),
            format!("listen = \"postgres://u:HUNTER2@h/db\"\n{FAKE}"),
            http("[credentials]\nmode = \"HUNTER2\"\n"),
            http("[credentials]\nmode = \"dev\"\ntoken = \"HUNTER2\"\n"),
            http("[credentials]\nmode = \"dev\"\ntoken_file = \"HUNTER2\"\n"),
            http("[credentials]\nmode = \"app\"\napp_id = 1\nkey_file = \"HUNTER2\"\n"),
            http("[credentials]\nmode = \"app\"\napp_id = \"HUNTER2\"\nkey_file = \"k\"\n"),
        ];
        for file in files {
            let error = try_load(&file).unwrap_err();
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains("HUNTER2"), "{shown}");
        }
    }

    /// The core knows a person by the hash alone, and the first match wins.
    #[test]
    fn the_user_and_the_driver_need_tokens_of_their_own() {
        let with = |tokens: &[(&str, &str)]| {
            let token = |(actor, hash): &(&str, &str)| {
                format!("[[operator_tokens]]\nactor = \"{actor}\"\nhash = \"sha256:{hash}\"\n")
            };
            let tokens = tokens.iter().map(token).collect::<Vec<_>>().concat();
            try_load(&format!("{BASE}{FAKE}{tokens}"))
        };

        for tokens in [
            [("user", "00"), ("driver", "11"), ("driver", "00")],
            [("driver", "00"), ("user", "11"), ("user", "00")],
        ] {
            assert_eq!(
                with(&tokens).unwrap_err().to_string(),
                "the user and the driver have the same operator token, so the core \
                 cannot tell them apart. Make a new token for the user, and do not give it to the \
                 driver. Put its hash from `factory-core token-hash` in the entry of the user in \
                 operator_tokens. The driver keeps the old token"
            );
        }

        // Done as the text says. The old token, which the driver has, is then the
        // driver's alone. A new one for the driver would leave it as the user's.
        let apart = with(&[("user", "11"), ("driver", "00")]).unwrap();
        let holders_of_the_old = apart.operator_tokens.iter();
        let holders_of_the_old = holders_of_the_old.filter(|t| t.hash == "sha256:00");
        assert_eq!(
            holders_of_the_old.map(|t| t.actor).collect::<Vec<_>>(),
            [OperatorActor::Driver]
        );
        let two_of_one = [("user", "00"), ("user", "00"), ("driver", "22")];
        assert_eq!(with(&two_of_one).unwrap().operator_tokens.len(), 3);
    }

    #[test]
    fn the_http_backend_needs_credentials() {
        assert_eq!(
            try_load(&http("")).unwrap_err().to_string(),
            "github backend http needs a [credentials] section"
        );
    }

    #[test]
    fn dev_credentials_read_the_token_file_trimmed_and_are_dev_mode() {
        let dir = tempfile::tempdir().unwrap();
        let token_file = dir.path().join("token");
        std::fs::write(&token_file, "  gho_secret\n").unwrap();
        let config = load(&http(&format!(
            "[credentials]\nmode = \"dev\"\ntoken_file = \"{}\"\n",
            token_file.display()
        )));
        assert!(config.dev_mode());
        assert!(
            matches!(&config.github, GitHubBackend::Http(Credentials::Dev { token }) if token.expose() == "gho_secret"),
            "{:?}",
            config.github
        );
        let missing = try_load(&http(
            "[credentials]\nmode = \"dev\"\ntoken_file = \"/nonexistent/token\"\n",
        ))
        .unwrap_err();
        assert_eq!(
            missing.to_string(),
            "reading the file that `token_file` names: No such file or directory (os error 2)"
        );
    }

    #[test]
    fn app_credentials_read_the_key_file_and_are_not_dev_mode() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("key.pem");
        std::fs::write(&key_file, "-----BEGIN KEY-----\n").unwrap();
        let config = load(&http(&format!(
            "[credentials]\nmode = \"app\"\napp_id = 42\nkey_file = \"{}\"\n",
            key_file.display()
        )));
        assert!(!config.dev_mode());
        assert!(
            matches!(&config.github, GitHubBackend::Http(Credentials::App { app_id: 42, key }) if key.expose() == "-----BEGIN KEY-----\n"),
            "{:?}",
            config.github
        );
        let missing = try_load(&http(
            "[credentials]\nmode = \"app\"\napp_id = 42\nkey_file = \"/nonexistent/key\"\n",
        ))
        .unwrap_err();
        assert_eq!(
            missing.to_string(),
            "reading the file that `key_file` names: No such file or directory (os error 2)"
        );
    }

    /// The `gh` cases run this test binary again with `PATH` holding only a
    /// scripted `gh`, so the test changes no environment of its own. Returns
    /// whether this is that child, which then runs the case.
    fn in_child_with_gh(test: &str, gh: Option<&str>) -> bool {
        const CHILD: &str = "FC_CONFIG_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            return true;
        }
        let dir = tempfile::tempdir().unwrap();
        if let Some(script) = gh {
            use std::os::unix::fs::PermissionsExt as _;
            let path = dir.path().join("gh");
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&format!("config::tests::{test}"), "--exact", "--nocapture"])
            .env("PATH", dir.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let output = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{output}"
        );
        false
    }

    fn gh_credentials() -> Result<Credentials, ConfigError> {
        credentials(Some(CredentialsFile::Dev { token_file: None }))
    }

    #[test]
    fn dev_credentials_without_a_token_file_take_the_gh_token() {
        if in_child_with_gh(
            "dev_credentials_without_a_token_file_take_the_gh_token",
            Some("echo '  gho_from_gh  '"),
        ) {
            let token = gh_credentials().unwrap();
            assert!(
                matches!(&token, Credentials::Dev { token } if token.expose() == "gho_from_gh"),
                "{token:?}"
            );
        }
    }

    #[test]
    fn a_gh_that_fails_gives_no_token() {
        let refused = "`gh auth token` prints nothing. Log in with `gh auth login`, or set token_file in core.toml";
        if in_child_with_gh(
            "a_gh_that_fails_gives_no_token",
            Some("echo gho_stale; exit 1"),
        ) {
            assert_eq!(gh_credentials().unwrap_err().to_string(), refused);
        }
    }

    #[test]
    fn a_gh_that_prints_no_token_gives_no_token() {
        let refused = "`gh auth token` prints nothing. Log in with `gh auth login`, or set token_file in core.toml";
        if in_child_with_gh("a_gh_that_prints_no_token_gives_no_token", Some("echo")) {
            assert_eq!(gh_credentials().unwrap_err().to_string(), refused);
        }
    }

    #[test]
    fn a_missing_gh_is_named() {
        if in_child_with_gh("a_missing_gh_is_named", None) {
            assert_eq!(
                gh_credentials().unwrap_err().to_string(),
                "`gh auth token` cannot be run: No such file or directory (os error 2)"
            );
        }
    }

    #[test]
    fn a_token_is_stored_as_the_sha256_of_its_trimmed_text() {
        assert_eq!(
            token_hash(" abc\n"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn an_enrolled_repo_requires_gates_and_review_unless_the_config_names_its_checks() {
        let default = load(&format!("{BASE}{FAKE}"));
        assert_eq!(default.required_checks, ["gates", "review"]);
        let named = load(&format!("{BASE}required_checks = [\"ci\"]\n{FAKE}"));
        assert_eq!(named.required_checks, ["ci"]);
    }

    /// With no required check no head is green (F6-J18), so every PR of
    /// every repo stayed `open` with nothing to say why.
    #[test]
    fn a_config_that_requires_no_check_is_refused() {
        for none in ["[]", "[\"\"]", "[\"ci\", \"\"]"] {
            let error = try_load(&format!("{BASE}required_checks = {none}\n{FAKE}")).unwrap_err();
            assert_eq!(
                error.to_string(),
                "required_checks must name at least one check, and none may be empty",
                "{none}"
            );
        }
    }
}
