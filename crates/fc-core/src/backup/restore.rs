//! `factory-core restore`: a dump into a new database (flow 8 §9, F8-J20). No
//! database that exists is written to, renamed or dropped, except the one that
//! this run made. It works under a temporary name, and the wanted name comes
//! last, so what has the wanted name is whole and has the mark of a restore.

use super::{Hashes, Mark, Signals, digest, earlier, ended, events_in_dump, mark_of, say, start};
use crate::Error;
use crate::config::Backup;
use crate::folder::Folder;
use fc_domain::Timestamp;
use fc_store::{
    DatabaseName, Failed, Made, Server, Store, StoreError, client_env, database_of, drop_statement,
};
use std::fs::File;
use std::io::Seek as _;
use std::path::Path;
use tokio::process::Command;

const BETWEEN: &str = "_restoring_";
/// With the time after it, as `20261226t031500z`.
const LONGEST_NAME: usize = DatabaseName::MAX - BETWEEN.len() - 16;

/// Restores `dump` into the new database `into`, on the server of `url`.
pub async fn restore(
    url: &str,
    backup: &Backup,
    dump: &Path,
    into: &str,
    now: Timestamp,
) -> Result<(), Error> {
    if !backup.pg_bin.is_absolute() {
        return Err("backup.pg_bin must be an absolute path".into());
    }
    let to = DatabaseName::parse(into)
        .filter(|_| into.len() <= LONGEST_NAME && !into.contains(BETWEEN))
        .ok_or_else(|| {
            format!(
                "the new database needs a plain name: a small letter first, then small letters, \
                 digits and _, at most {LONGEST_NAME} in all, and without {BETWEEN}"
            )
        })?;
    let time = crate::stops::utc(now).replace(['-', ':'], "");
    let made_as = format!("{into}{BETWEEN}{}", time.to_lowercase());
    let made_as = DatabaseName::parse(&made_as).ok_or("the clock gives no time for a name")?;

    let server = Server::connect(url).await?;
    let databases = server.databases().await?;
    // Below, what has this name is taken for the one that this run makes.
    if databases.iter().any(|name| name == made_as.as_str()) {
        return Err(format!(
            "the database {} exists, so another restore into {into} began in this second. Run it \
             again",
            made_as.as_str()
        )
        .into());
    }
    for name in databases {
        if name.to_lowercase() == into {
            return Err(format!(
                "the database {name} exists. A restore only makes a new one: give another name"
            )
            .into());
        }
        if is_left(&name) {
            say(&format!(
                "left for you to drop, if no other restore runs: the database {name}. A restore \
                 that was killed leaves such a one. This does it: {}",
                drop_statement(&name)
            ));
        }
    }
    let old = database_of(url)?;
    // Held until the end, so that no core starts on it meanwhile.
    let held = keep_the_core_away(url, &server, &old).await?;
    let (file, mark) = checked(backup, dump).await?;

    let mut signals = Signals::new()?;
    let made = server.create(&made_as).await.map_err(|failed| match failed {
        // A database with the name can be one that another restore made.
        Failed::Refused(e) => format!("the new database is not made: {e}"),
        Failed::Unknown(e) => {
            let made_as = made_as.as_str();
            format!(
                "it is not known whether the new database is made: {e}. Postgres can still make \
                 {made_as}, also after this. This drops it: {}",
                drop_statement(made_as)
            )
        }
    })?;
    let done = tokio::select! {
        done = fill(url, &server, backup, &made_as, &file, &mark) => done,
        () = signals.any() => Err("a signal ended the restore".into()),
    };
    let failed = match done {
        Ok(()) => match server.rename(&made_as, &to).await {
            Ok(()) => None,
            Err(Failed::Refused(e)) => Some((e.into(), false)),
            Err(Failed::Unknown(e)) => Some((e.into(), true)),
        },
        Err(error) => Some((error, false)),
    };
    if let Some((error, can_be_done)) = failed {
        let can_be_done = can_be_done.then_some(mark.file.as_str());
        give_up(url, &made_as, made, &to, error, can_be_done).await?;
    }
    say(&format!(
        "restored the events up to {} from {} into the new database {into}\n\
         No core boots on {into} yet: the boot that a restore needs does not exist. Until it does, \
         only look at it, and check it with `fc-dev replay-check --url-file <a file with its URL>`\n\
         All of it belongs to the user of `database_url`. A right that the dump gave to another \
         user is not restored",
        mark.at_seq, mark.file
    ));
    if held.is_some() {
        say(&format!("the database {old} is as it was"));
    }
    Ok(())
}

/// Whether a restore made the name, and did not come to the end.
fn is_left(name: &str) -> bool {
    let Some((_, time)) = name.split_once(BETWEEN) else {
        return false;
    };
    time.len() == 16
        && time
            .bytes()
            .all(|b| b.is_ascii_digit() || b"tz".contains(&b))
}

/// Takes the place of the core on the old database. `None` when that database
/// takes no connection, as after a loss, and no core is seen on the server.
async fn keep_the_core_away(url: &str, server: &Server, old: &str) -> Result<Option<Store>, Error> {
    let held = Store::connect_as_core(url).await;
    if let Err(StoreError::AnotherCore { holder }) = &held {
        return Err(runs(old, holder));
    }
    // The config can name another database than the core that runs.
    let ours = |database: &str| held.is_ok() && database == old;
    let cores = server.cores().await?;
    if let Some((database, holder)) = cores.iter().find(|(database, _)| !ours(database)) {
        return Err(runs(database, holder));
    }
    if let Err(error) = &held {
        say(&format!(
            "the database {old} takes no connection ({error}). If a core still runs for it, \
                 also on another machine, stop it: two cores on two databases would act on the \
                 same GitHub"
        ));
    }
    for session in server.sessions_on(old).await? {
        say(&format!(
            "somebody is on the database {old}, {session}. A core of a version without the lock \
             of the one core shows only like this. If it is one, stop it: two cores on two \
             databases would act on the same GitHub"
        ));
    }
    Ok(held.ok())
}

fn runs(database: &str, holder: &str) -> Error {
    format!(
        "a core or another restore holds the database {database}, {holder}. Stop it first: two \
         cores on two databases would act on the same GitHub"
    )
    .into()
}

/// The dump, when it is the file that its mark was written for and holds the
/// events that the mark names.
async fn checked(backup: &Backup, dump: &Path) -> Result<(File, Mark), Error> {
    let shown = dump.display();
    let dump = std::path::absolute(dump)?;
    let (Some(dir), Some(name)) = (dump.parent(), dump.file_name().and_then(|n| n.to_str())) else {
        return Err(format!("{shown} is no file").into());
    };
    let folder = Folder::open(dir).map_err(|e| {
        let dir = dir.display();
        format!("the folder of the dump, {dir}, does not open (no part may be a link): {e}")
    })?;
    let file = folder
        .read(name)
        .ok_or_else(|| format!("{shown} is no file that opens"))?;
    let mark = earlier(&folder, name).ok_or_else(|| {
        let mark = mark_of(name);
        format!("{shown} has no mark that fits beside it, {mark}, so nothing says that it is whole")
    })?;
    let mark = mark.mark;
    if digest(&file)? != (mark.size, mark.sha256.clone()) {
        return Err(
            format!("{shown} is not as its mark says: the size or the hash differs").into(),
        );
    }
    if mark.events != mark.at_seq {
        return Err(format!(
            "the log in {shown} has a hole: it ends at {} and has {} events. Take another dump",
            mark.at_seq, mark.events
        )
        .into());
    }
    let events = events_in_dump(&file, backup).await?;
    if events != mark.events {
        return Err(format!(
            "{shown} has {events} events, and its mark says {}",
            mark.events
        )
        .into());
    }
    Ok((file, mark))
}

/// Restores into the empty database, checks the events and the state, and
/// marks it.
async fn fill(
    url: &str,
    server: &Server,
    backup: &Backup,
    name: &DatabaseName,
    file: &File,
    mark: &Mark,
) -> Result<(), Error> {
    let mut from_the_start = file.try_clone()?;
    from_the_start.rewind()?;
    let mut pg_restore = Command::new(backup.pg_bin.join("pg_restore"));
    pg_restore
        .args([
            "--no-owner",
            "--no-privileges",
            "--no-password",
            "--exit-on-error",
            "--single-transaction",
        ])
        .arg(format!("--dbname={}", name.as_str()))
        .stdin(from_the_start);
    let what = "pg_restore";
    let restoring = ended(what, start(what, pg_restore, client_env(url)?)?);
    server.watch().over(what, restoring).await?;

    let mut store = Store::connect_beside(url, name).await?;
    let watch = server.watch_of(&store);
    let finishing = async {
        let restored = Hashes::of(&store.export().await?, &[]).await?.whole;
        if restored != mark.events_sha256 {
            return Err("the restored events are not those that the mark names".into());
        }
        Ok::<_, Error>(store.finish_restore(&mark.file, mark.at_seq).await?)
    };
    if !watch.over("the end of the restore", finishing).await? {
        say("the dump had a state that its events do not give. The new database has the right one");
    }
    Ok(())
}

/// Drops what this run made. An answer can get lost with the connection, so it
/// asks on a new one.
///
/// `can_be_done` names the dump when Postgres got the rename and nobody knows what
/// became of it. It is `Ok` when that came through after all. Without it the wanted
/// name says nothing: somebody else gave it, and the database is not whole.
async fn give_up(
    url: &str,
    made_as: &DatabaseName,
    made: Made,
    to: &DatabaseName,
    error: Error,
    can_be_done: Option<&str>,
) -> Result<(), Error> {
    let left = left(url, made_as, made).await;
    let (made_as, to) = (made_as.as_str(), to.as_str());
    // A second restore to the same name, of another dump, can have made `to`. A dump
    // of a restored database brings the rows of the earlier restores.
    let unknown = |why: &str, dump: &str| {
        format!(
            "It is not known how the restore ended: {why}. Postgres can still be at the rename. \
             Once it is not: if the newest row of the table restore_pending in the database {to} \
             names {dump}, the restore is done. If not, nothing is restored. If {made_as} is there \
             then, this drops it: {}",
            drop_statement(made_as)
        )
    };
    let end = match (left, can_be_done) {
        (Ok(None), _) => "Nothing is restored, and nothing is left behind".to_owned(),
        (Ok(Some((name, _))), Some(_)) if name == to => return Ok(()),
        // The rename waits at a lock, and somebody ended the drop behind it.
        (Ok(Some((name, why))), Some(dump)) if name == made_as => unknown(&why, dump),
        (Ok(Some((name, why))), _) => format!(
            "Nothing is restored, and the database {name} is left: {why}. This drops it: {}",
            drop_statement(&name)
        ),
        (Err(e), Some(dump)) => unknown(&e.to_string(), dump),
        (Err(e), None) => format!(
            "Nothing is restored, and the database {made_as} is left: {e}. This drops it: {}",
            drop_statement(made_as)
        ),
    };
    Err(format!("{error}. {end}").into())
}

/// Drops the database that was `made`. When it is still there after that, its
/// name and why. Postgres can still be at the rename, and the drop then waits for
/// it and finds no such name. So the name is asked for after the drop.
async fn left(
    url: &str,
    made_as: &DatabaseName,
    made: Made,
) -> Result<Option<(String, String)>, StoreError> {
    let server = Server::connect(url).await?;
    let why = match server.drop_made(made_as, made).await {
        Ok(true) => return Ok(None),
        Ok(false) => "somebody gave it this name".to_owned(),
        Err(e) => e.to_string(),
    };
    Ok(server.name_of(made).await?.map(|name| (name, why)))
}
