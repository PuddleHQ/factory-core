//! `fc-dev`: local development helpers (J104).
//!
//! `fc-dev postgres start --dir <dir> --port <port> [--database <name>]`
//! starts a persistent Postgres from the bundled binaries with its data in
//! `<dir>/data`, creates the database, writes its URL to `<dir>/url` and
//! leaves the server running. `fc-dev postgres stop --dir <dir>` stops it.
//!
//! `fc-dev replay-check --url-file <file>` checks the log of that database
//! (flow 5 §9, F5-J38). It recomputes every part that this version of the
//! rules decided, folds the other parts and names them, and compares the
//! result with the stored projection. Run it while no core writes to the
//! database.
//!
//! `--to <seq>` leaves out the events after `seq`. An old release needs it
//! when a newer one recorded an event type it does not know. The projection
//! stands at the end of the log, so it is then not compared.
//!
//! `--diff` recomputes the whole log with the current rules instead,
//! whatever version decided it, and reports the first difference.
//!
//! The exit status is 0 for a pass and for every result of `--diff`, 1 for a
//! failed check or an error, and 2 when nothing was checked.

use fc_domain::replay::{Diff, Outcome, Part, ReplayError, Replayed, diff, replay, replay_cut};
use fc_domain::{Event, RULES_VERSION};
use fc_store::{Store, StoreError};
use fc_testkit::check_projection;
use postgresql_embedded::{PostgreSQL, Settings, Status};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The exit status when nothing was checked.
const NOT_CHECKED: u8 = 2;

type Error = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: fc-dev postgres start --dir <dir> --port <port> [--database <name>]
       fc-dev postgres stop --dir <dir>
       fc-dev replay-check --url-file <file> [--to <seq> | --diff]";

/// The flags after a command's words, by name. A switch has no value.
struct Flags(BTreeMap<String, String>);

impl Flags {
    /// Refuses an argument that is not one of these flags, so that a
    /// misspelt one does not change what a command reports.
    fn parse(args: &[&str], valued: &[&str], switches: &[&str]) -> Result<Self, Error> {
        let mut flags = BTreeMap::new();
        let mut args = args.iter().copied();
        while let Some(name) = args.next() {
            let value = if switches.contains(&name) {
                String::new()
            } else if valued.contains(&name) {
                args.next()
                    .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))?
                    .to_owned()
            } else {
                return Err(format!("unknown argument {name:?}\n{USAGE}").into());
            };
            flags.insert(name.to_owned(), value);
        }
        Ok(Self(flags))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn required(&self, name: &str) -> Result<&str, Error> {
        self.get(name)
            .ok_or_else(|| format!("missing {name}\n{USAGE}").into())
    }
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

/// The events up to `to`. An error names the last event before one that this
/// release does not know.
async fn load(store: &Store, to: u64) -> Result<Vec<Event>, Error> {
    store.load_events_to(to).await.map_err(|error| {
        if let StoreError::Decode { seq, .. } = &error {
            let before = seq.saturating_sub(1);
            format!("{error}\nreplay-check --to {before} checks the log before it").into()
        } else {
            error.into()
        }
    })
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
fn print_counts(events: &[Event]) {
    let mut by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for event in events {
        *by_type.entry(event.body.type_name()).or_default() += 1;
    }
    for (name, count) in &by_type {
        println!("{count:>6}  {name}");
    }
    println!("{:>6}  events in all", events.len());
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
fn print_walk(replayed: &Replayed) {
    println!(
        "replay: recomputed {} inputs with version {RULES_VERSION} of the rules",
        replayed.recomputed
    );
    let folded: u64 = replayed.folded.iter().map(Part::events).sum();
    println!("replay: folded {folded} events that other versions decided");
    for part in &replayed.folded {
        println!(
            "  events {} to {}: version {}",
            part.first_seq, part.last_seq, part.rules_version
        );
    }
    if let Some(seq) = replayed.cut_input {
        println!("replay: input {seq} lost decisions to the cut and is not checked");
    }
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
async fn replay_check(store: &Store, to: Option<u64>) -> Result<ExitCode, Error> {
    let events = load(store, to.unwrap_or(u64::MAX)).await?;
    print_counts(&events);
    let is_cut = match to {
        Some(to) => to < store.log_seq().await?,
        None => false,
    };
    let replayed = if is_cut {
        replay_cut(&events)
    } else {
        replay(&events)
    };
    print_walk(&replayed);
    if let Outcome::Failed(error) = replayed.outcome {
        return Err(format!("replay: FAILED: {error}").into());
    }
    if to.is_some() {
        println!("replay: the stored projection is not compared, because of --to");
    } else {
        check_projection(store, &events, &replayed.state)
            .await
            .map_err(|error| format!("replay: FAILED: {error}"))?;
        if !events.is_empty() {
            println!("replay: the stored projection is reproduced");
        }
    }
    if replayed.outcome == Outcome::NotChecked {
        println!(
            "replay: NOT CHECKED: version {RULES_VERSION} of the rules decided none of these events"
        );
        return Ok(ExitCode::from(NOT_CHECKED));
    }
    println!("replay: PASSED");
    Ok(ExitCode::SUCCESS)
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
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["postgres", "start", rest @ ..] => {
            let flags = Flags::parse(rest, &["--dir", "--port", "--database"], &[])?;
            let port = flags.required("--port")?.parse()?;
            let database = flags.get("--database").unwrap_or("factory").to_owned();
            start(flags.required("--dir")?.into(), port, database).await?;
            Ok(ExitCode::SUCCESS)
        }
        ["postgres", "stop", rest @ ..] => {
            let flags = Flags::parse(rest, &["--dir"], &[])?;
            stop(flags.required("--dir")?.into()).await?;
            Ok(ExitCode::SUCCESS)
        }
        ["replay-check", rest @ ..] => {
            let flags = Flags::parse(rest, &["--url-file", "--to"], &["--diff"])?;
            let to = flags
                .get("--to")
                .map(|to| {
                    to.parse()
                        .map_err(|_| format!("--to {to:?} is no sequence number"))
                })
                .transpose()?;
            let diff_only = flags.get("--diff").is_some();
            if diff_only && to.is_some() {
                return Err(
                    format!("--diff reads the whole log, so it takes no --to\n{USAGE}").into(),
                );
            }
            let url = std::fs::read_to_string(flags.required("--url-file")?)?;
            let store = Store::connect(url.trim()).await?;
            if diff_only {
                let events = load(&store, u64::MAX).await?;
                print_counts(&events);
                return print_diff(&events);
            }
            replay_check(&store, to).await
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
