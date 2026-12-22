//! `fc-dev`: local development helpers (J104).
//!
//! `fc-dev postgres start --dir <dir> --port <port> [--database <name>]`
//! starts a persistent Postgres from the bundled binaries with its data in
//! `<dir>/data`, creates the database, writes its URL to `<dir>/url` and
//! leaves the server running. `fc-dev postgres stop --dir <dir>` stops it.
//!
//! `fc-dev replay-check --url-file <file>` runs the replay check on the
//! events and the projection of that database. It prints the event counts by
//! type, how much of the log it folded because older rules decided it, and
//! how much it recomputed. Run it while no core writes to the database.
//! It exits 0 when it recomputed the decisions of at least one input and all
//! agree, 1 on a difference or an error, and 2 when it checked nothing,
//! because no boot follows the last boot with older rules.
//!
//! With `--diff` it recomputes the whole log with the current rules, whatever
//! version decided it, and reports the first difference. A difference is a
//! result, so it exits 0. A log it cannot read or walk exits 1, and an empty
//! one exits 2.

use fc_domain::replay::{Diff, ReplayCheck, ReplayError, diff};
use fc_domain::{Event, RULES_VERSION};
use fc_store::Store;
use postgresql_embedded::{PostgreSQL, Settings, Status};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The exit status of a replay check that checked nothing.
const NOT_CHECKED: u8 = 2;

type Error = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: fc-dev postgres start --dir <dir> --port <port> [--database <name>]
       fc-dev postgres stop --dir <dir>
       fc-dev replay-check --url-file <file> [--diff]";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find_map(|pair| match pair {
        [flag, value] if flag == name => Some(value.clone()),
        _ => None,
    })
}

fn required(args: &[String], name: &str) -> Result<String, Error> {
    flag(args, name).ok_or_else(|| format!("missing {name}\n{USAGE}").into())
}

fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    std::fs::write(path, contents)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

/// The server's password, made once per data directory.
fn password(dir: &Path) -> Result<String, Error> {
    let path = dir.join("password");
    if let Ok(known) = std::fs::read_to_string(&path) {
        return Ok(known.trim().to_owned());
    }
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let made = bytes.iter().fold(String::new(), |mut out, b| {
        // Writing to a String cannot fail.
        write!(out, "{b:02x}").ok();
        out
    });
    write_private(&path, &made)?;
    Ok(made)
}

fn server(dir: &Path, port: u16) -> Result<PostgreSQL, Error> {
    std::fs::create_dir_all(dir)?;
    let dir = std::fs::canonicalize(dir)?;
    let password = password(&dir)?;
    let password_file = dir.join("pgpass");
    write_private(&password_file, &password)?;
    Ok(PostgreSQL::new(Settings {
        data_dir: dir.join("data"),
        password_file,
        password,
        port,
        host: "127.0.0.1".into(),
        temporary: false,
        ..Settings::default()
    }))
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
async fn start(dir: PathBuf, port: u16, database: String) -> Result<(), Error> {
    let mut postgres = server(&dir, port)?;
    postgres.setup().await?;
    if postgres.status() != Status::Started {
        postgres.start().await?;
    }
    if !postgres.database_exists(&database).await? {
        postgres.create_database(&database).await?;
    }
    write_private(&dir.join("url"), &postgres.settings().url(&database))?;
    println!(
        "postgres runs on 127.0.0.1:{port}; the URL of database {database} is in {}",
        dir.join("url").display()
    );
    #[expect(
        clippy::mem_forget,
        reason = "dropping the handle would stop the server; `postgres stop` does that"
    )]
    std::mem::forget(postgres);
    Ok(())
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
async fn stop(dir: PathBuf) -> Result<(), Error> {
    let postgres = server(&dir, 0)?;
    if postgres.status() == Status::Started {
        postgres.stop().await?;
    }
    println!("postgres in {} is stopped", dir.display());
    Ok(())
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
async fn replay_check(url_file: PathBuf, diff_only: bool) -> Result<ExitCode, Error> {
    let url = std::fs::read_to_string(&url_file)?;
    let store = Store::connect(url.trim()).await?;
    let events = store.load_events().await?;
    let mut by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for event in &events {
        *by_type.entry(event.body.type_name()).or_default() += 1;
    }
    for (name, count) in &by_type {
        println!("{count:>6}  {name}");
    }
    println!("{:>6}  events in all", events.len());
    if diff_only {
        return print_diff(&events);
    }
    let replayed = fc_testkit::replay_check_store(&store).await?;
    println!(
        "replay: folded {} events that older rules decided",
        replayed.folded_to
    );
    println!("replay: the stored projection is reproduced");
    Ok(match replayed.check {
        ReplayCheck::Recomputed { inputs } => {
            println!("replay: recomputed the decisions of {inputs} inputs, all as recorded");
            ExitCode::SUCCESS
        }
        ReplayCheck::NotChecked => {
            println!("replay: NOT CHECKED: the current rules decided no part of this log");
            ExitCode::from(NOT_CHECKED)
        }
    })
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
fn print_diff(events: &[Event]) -> Result<ExitCode, Error> {
    if events.is_empty() {
        println!("diff: NOT CHECKED: the log is empty");
        return Ok(ExitCode::from(NOT_CHECKED));
    }
    let Diff { recomputed, first } = diff(events)?;
    println!(
        "diff: version {RULES_VERSION} of the rules decides what was recorded for the first {recomputed} inputs"
    );
    let Some(difference) = first else {
        println!("diff: no difference in the whole log");
        return Ok(ExitCode::SUCCESS);
    };
    println!("diff: first difference: {difference}");
    if let ReplayError::Diverged {
        recorded,
        recomputed,
        ..
    } = difference
    {
        let same = recorded
            .iter()
            .zip(&recomputed)
            .take_while(|(old, new)| old == new)
            .count();
        println!(
            "  recorded:   {}",
            serde_json::to_string(&recorded.get(same))?
        );
        println!(
            "  recomputed: {}",
            serde_json::to_string(&recomputed.get(same))?
        );
    }
    Ok(ExitCode::SUCCESS)
}

async fn run(args: &[String]) -> Result<ExitCode, Error> {
    let words: Vec<&str> = args.iter().take(2).map(String::as_str).collect();
    match words.as_slice() {
        ["postgres", "start"] => {
            let port = required(args, "--port")?.parse()?;
            let database = flag(args, "--database").unwrap_or_else(|| "factory".into());
            start(required(args, "--dir")?.into(), port, database).await?;
            Ok(ExitCode::SUCCESS)
        }
        ["postgres", "stop"] => {
            stop(required(args, "--dir")?.into()).await?;
            Ok(ExitCode::SUCCESS)
        }
        ["replay-check", ..] => {
            let diff_only = args.iter().any(|arg| arg == "--diff");
            replay_check(required(args, "--url-file")?.into(), diff_only).await
        }
        _ => Err(USAGE.into()),
    }
}

#[expect(clippy::print_stderr, reason = "a CLI reports its failure on stderr")]
#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("fc-dev: {e}");
            ExitCode::FAILURE
        }
    }
}
