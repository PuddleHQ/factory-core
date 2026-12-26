//! `factory-core dump`: one dump of the database into the folder of the config
//! (flow 8 §9). It needs no running core, and does not hold up one that runs:
//! `pg_dump` takes `access share` on the tables, which conflicts with no lock
//! that a pass takes.
//!
//! A dump counts once its mark is beside it: `<dump>.json`, written after
//! `pg_restore` has read the whole dump. An older dump goes only when the new
//! one is proven to contain it (F8-J17): the first events of the new view, as
//! many as the old dump has, have the hash that the mark of the old one names.
//! That is a proof about the content, so it holds whoever wrote the log and in
//! whatever order: after a restore, on a copy, and with an event lost or changed.
//! Everything else in the folder stays.

mod folder;
mod restore;

pub use restore::restore;

use crate::Error;
use crate::config::Backup;
use fc_domain::Timestamp;
use fc_store::{Export, Store, StoreError};
use folder::{Folder, Seen};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead as _, Read as _, Seek as _, Write as _};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::signal::unix::{Signal, SignalKind, signal};

const MADE_BY: &str = "factory-core dump";
/// A mark is far smaller. A bigger file is none.
const MARK_MAX: u64 = 4_096;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    made_by: String,
    /// So that a copy under another name is not taken for the dump.
    file: String,
    at_seq: u64,
    events: u64,
    /// The hash over all these events.
    events_sha256: String,
    size: u64,
    sha256: String,
}

/// A dump of an earlier run.
struct Old {
    mark: Mark,
    beside: Seen,
}

#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
fn say(line: &str) {
    println!("{line}");
}

/// Dumps the database at `url`, and then removes the oldest of the dumps that
/// the new one contains, over `backup.keep`. A signal ends it, and then ends
/// `pg_dump` too and removes the half dump.
pub async fn dump(url: &str, backup: &Backup, now: Timestamp) -> Result<(), Error> {
    let mut signals = Signals::new()?;
    tokio::select! {
        done = dump_checked(url, backup, now) => done,
        () = signals.any() => Err("a signal ended the dump".into()),
    }
}

/// The signals that end a command, and by default the process with it.
struct Signals([Signal; 3]);

impl Signals {
    fn new() -> io::Result<Self> {
        Ok(Self([
            signal(SignalKind::terminate())?,
            signal(SignalKind::interrupt())?,
            signal(SignalKind::hangup())?,
        ]))
    }

    async fn any(&mut self) {
        let [term, interrupt, hang_up] = &mut self.0;
        tokio::select! {
            _ = term.recv() => {}
            _ = interrupt.recv() => {}
            _ = hang_up.recv() => {}
        }
    }
}

async fn dump_checked(url: &str, backup: &Backup, now: Timestamp) -> Result<(), Error> {
    let shown = backup.dir.display();
    if !backup.dir.is_absolute() || !backup.pg_bin.is_absolute() {
        return Err("backup.dir and backup.pg_bin must be absolute paths".into());
    }
    if backup.keep < 2 {
        return Err("backup.keep must be at least 2: a new dump can be of a damaged store".into());
    }
    let folder = Folder::open(&backup.dir).map_err(|e| {
        format!("the folder of the dumps, {shown}, does not open (no part may be a link): {e}")
    })?;
    let env = fc_store::client_env(url)?;
    let mut store = Store::connect(url).await?;
    if !store.lock_for_dump().await? {
        return Err("another dump of this database runs".into());
    }
    let done = dump_locked(&mut store, env, &folder, backup, now).await;
    let unlocked = store.unlock_for_dump().await;
    done?;
    Ok(unlocked?)
}

async fn dump_locked(
    store: &mut Store,
    env: Vec<(&'static str, OsString)>,
    folder: &Folder,
    backup: &Backup,
    now: Timestamp,
) -> Result<(), Error> {
    let shown = backup.dir.display();
    // Told at the end: a dump that needs a repair is better than none.
    let schema = store.check_schema().await;
    let export = store.export().await?;
    let (at_seq, events) = (export.at_seq, export.events);
    if events == 0 {
        return Err("the log is empty, so there is nothing to dump".into());
    }

    let time = crate::stops::utc(now).replace(['-', ':'], "");
    let name = format!("{}{time}.dump", start_of_name(at_seq));
    let mut names = folder.names()?;
    names.sort_unstable();
    if names.iter().any(|taken| taken.starts_with(&name)) {
        return Err(format!("{shown} has a dump of this second, {name}: run it again").into());
    }
    let mut old = Vec::new();
    for name in &names {
        let Some(dump) = dump_of(name) else { continue };
        if dump != name {
            // A mark is told of with its dump.
            if name == &partial_of(dump) || !names.iter().any(|name| name == dump) {
                say_left(name);
            }
        } else if let Some(earlier) = earlier(folder, name) {
            old.push(earlier);
        } else {
            say_left(name);
        }
    }
    let hashes = Hashes::of(&export, &old).await?;

    let partial = Unfinished::create(folder, partial_of(&name))?;
    write(&partial.file, backup, env, export).await?;
    let (size, sha256) = digest(&partial.file)?;
    let mark = Mark {
        made_by: MADE_BY.into(),
        file: name.clone(),
        at_seq,
        events,
        events_sha256: hashes.whole.clone(),
        size,
        sha256,
    };
    let beside = Unfinished::create(folder, mark_of(&name))?;
    (&beside.file).write_all(&serde_json::to_vec_pretty(&mark)?)?;
    beside.file.sync_all()?;
    folder.rename(&partial.name, &name)?;
    partial.keep();
    beside.keep();
    folder.handle.sync_all()?;
    say(&format!(
        "dumped the events up to {at_seq} into {shown}/{name}, {size} bytes"
    ));
    let mut faults = Vec::new();
    if events != at_seq {
        faults.push(format!(
            "the log has a hole: it ends at {at_seq} and has {events} events"
        ));
    }
    if let Err(error) = schema {
        faults.push(format!(
            "the schema does not pass the check that `factory-core restore` makes, and that command \
             can refuse this dump: {error}. Repair the database and dump it again"
        ));
    }
    if !faults.is_empty() {
        let faults = faults.join(". ");
        return Err(format!("{faults}. The dump stays, and nothing is removed").into());
    }
    remove_old(folder, old, &hashes, backup.keep).await
}

fn start_of_name(at_seq: u64) -> String {
    format!("factory-{at_seq:012}-")
}

fn mark_of(dump: &str) -> String {
    format!("{dump}.json")
}

/// The name while the dump has no mark.
fn partial_of(dump: &str) -> String {
    format!("{dump}.partial")
}

/// The name of the dump that a file belongs to, when it has one of our names.
fn dump_of(name: &str) -> Option<&str> {
    let dump = name
        .strip_suffix(".json")
        .or_else(|| name.strip_suffix(".partial"))
        .unwrap_or(name);
    dump.strip_prefix("factory-")?.strip_suffix(".dump")?;
    Some(dump)
}

fn say_left(name: &str) {
    say(&format!(
        "left for you to remove, if no other dump runs: {name} is not a dump with a mark that fits \
         it. A run that was killed leaves such a file"
    ));
}

/// A new file, which goes when the run ends before the dump and its mark are both
/// there.
struct Unfinished<'a> {
    folder: &'a Folder,
    name: String,
    file: File,
    kept: bool,
}

impl<'a> Unfinished<'a> {
    fn create(folder: &'a Folder, name: String) -> io::Result<Self> {
        let file = folder.create(&name)?;
        Ok(Self {
            folder,
            name,
            file,
            kept: false,
        })
    }

    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.kept {
            // The error that ended the run says more, and the next run names it.
            self.folder.remove_open(&self.name, &self.file).ok();
        }
    }
}

/// The hash over all events of a view, and over the first of them, for each
/// number of events that an older dump has. A view with fewer has none for it.
struct Hashes {
    whole: String,
    first: BTreeMap<u64, String>,
}

impl Hashes {
    async fn of(export: &Export<'_>, old: &[Old]) -> Result<Self, StoreError> {
        let ends: BTreeSet<u64> = old.iter().map(|old| old.mark.events).collect();
        let (mut hash, mut events) = (Sha256::new(), 0);
        let mut first = BTreeMap::new();
        export
            .each_event(|event| {
                hash.update(event);
                events += 1;
                if ends.contains(&events) {
                    first.insert(events, crate::hex(&hash.clone().finalize()));
                }
            })
            .await?;
        let whole = crate::hex(&hash.finalize());
        Ok(Self { whole, first })
    }

    fn contain(&self, old: &Mark) -> bool {
        self.first.get(&old.events) == Some(&old.events_sha256)
    }
}

/// Fills `file` with the dump, and reads it back whole. `env` has the password:
/// everybody on the machine can read the arguments of a process.
async fn write(
    file: &File,
    backup: &Backup,
    env: Vec<(&'static str, OsString)>,
    export: Export<'_>,
) -> Result<(), Error> {
    let mut pg_dump = Command::new(backup.pg_bin.join("pg_dump"));
    pg_dump
        .args([
            "--format=custom",
            "--no-password",
            "--lock-wait-timeout=60000",
        ])
        .arg(format!("--snapshot={}", export.snapshot))
        .stdout(file.try_clone()?);
    let what = "pg_dump";
    ended(what, start(what, pg_dump, env)?).await?;
    file.sync_all()?;
    let events = export.events;
    drop(export);

    let read = events_in_dump(file, backup).await?;
    if read != events {
        return Err(format!("the new dump has {read} events, and the log has {events}").into());
    }
    Ok(())
}

/// Reads the whole dump as `pg_restore` does, and counts its events.
async fn events_in_dump(file: &File, backup: &Backup) -> Result<u64, Error> {
    let mut pg_restore = Command::new(backup.pg_bin.join("pg_restore"));
    let mut from_the_start = file.try_clone()?;
    from_the_start.rewind()?;
    pg_restore
        .arg("--file=-")
        .stdin(from_the_start)
        .stdout(Stdio::piped());
    let what = "pg_restore, which reads the dump,";
    let mut child = start(what, pg_restore, vec![])?;
    let script = child.stdout.take().ok_or("pg_restore has no output")?;
    let (read, ended) = tokio::join!(events_in(script), ended(what, child));
    ended?;
    Ok(read?)
}

fn start(
    what: &str,
    mut command: Command,
    env: Vec<(&'static str, OsString)>,
) -> Result<Child, Error> {
    let child = command
        .env_clear()
        .env("LC_ALL", "C")
        .envs(env)
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    Ok(child.map_err(|e| format!("{what} does not start: {e}"))?)
}

async fn ended(what: &str, child: Child) -> Result<(), Error> {
    let ended = child.wait_with_output().await?;
    if ended.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&ended.stderr);
    Err(format!("{what} failed, {}: {}", ended.status, said.trim()).into())
}

/// How many rows the script of a dump puts into the table `events`.
async fn events_in(script: impl AsyncRead + Unpin) -> io::Result<u64> {
    let mut script = BufReader::new(script);
    let mut line = Vec::new();
    let (mut events, mut in_rows, mut of_events) = (0, false, false);
    while script.read_until(b'\n', &mut line).await? > 0 {
        if in_rows {
            in_rows = line != b"\\.\n";
            events += u64::from(in_rows && of_events);
        } else if line.starts_with(b"COPY ") {
            in_rows = true;
            of_events = line.windows(9).any(|part| part == b".events (");
        }
        line.clear();
    }
    Ok(events)
}

/// The size and the SHA-256 of the whole file.
fn digest(mut file: &File) -> io::Result<(u64, String)> {
    file.rewind()?;
    let mut reader = io::BufReader::with_capacity(1 << 20, file);
    let mut hash = Sha256::new();
    let mut size = 0;
    loop {
        let part = reader.fill_buf()?;
        if part.is_empty() {
            return Ok((size, crate::hex(&hash.finalize())));
        }
        hash.update(part);
        let read = part.len();
        size += read as u64;
        reader.consume(read);
    }
}

/// The dump of this name, when a mark for it is beside it.
fn earlier(folder: &Folder, name: &str) -> Option<Old> {
    let file = folder.read(&mark_of(name))?;
    let beside = Seen::of(&file).ok()?;
    let mark: Mark = serde_json::from_reader(file.take(MARK_MAX)).ok()?;
    let fits = mark.made_by == MADE_BY
        && mark.file == name
        && name.starts_with(&start_of_name(mark.at_seq));
    fits.then_some(Old { mark, beside })
}

/// The file that the mark was written for, when it is still the same.
fn as_made(folder: &Folder, mark: &Mark) -> Option<Seen> {
    let file = folder.read(&mark.file)?;
    let seen = Seen::of(&file).ok()?;
    let (size, sha256) = digest(&file).ok()?;
    (size == mark.size && sha256 == mark.sha256).then_some(seen)
}

/// Removes the dumps that the new one contains, after the first `keep` with the
/// new one as the first. Every event of theirs is in the new one.
async fn remove_old(
    folder: &Folder,
    old: Vec<Old>,
    hashes: &Hashes,
    keep: usize,
) -> Result<(), Error> {
    let mut contained = Vec::new();
    for old in old {
        // For the signal: the hash of a big file takes long.
        tokio::task::yield_now().await;
        let name = &old.mark.file;
        if !hashes.contain(&old.mark) {
            say(&format!(
                "kept, and not counted: {name} has events that this log does not have"
            ));
        } else if let Some(seen) = as_made(folder, &old.mark) {
            contained.push((old, seen));
        } else {
            say_left(name);
        }
    }
    contained.sort_by(|(a, _), (b, _)| {
        (b.mark.events, &b.mark.file).cmp(&(a.mark.events, &a.mark.file))
    });
    for (old, seen) in contained.iter().skip(keep - 1) {
        // The mark goes last: without it the next run could not remove the dump.
        folder.remove(&old.mark.file, seen)?;
        folder.remove(&mark_of(&old.mark.file), &old.beside)?;
        say(&format!("removed {}", old.mark.file));
    }
    Ok(folder.handle.sync_all()?)
}
