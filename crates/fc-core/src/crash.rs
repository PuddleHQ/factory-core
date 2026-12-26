//! The record of a crash loop (flow 8 §5). A core that its supervisor gave up cannot
//! say so. `factory-core crash-marker` writes a marker into the folder `state_dir`, and
//! the next boot records it as `core.crash_looped` and renames it.
//!
//! Each marker has a name of its own, so two of them never meet: the name has the time,
//! and a file that is there is never written over.

mod secrets;

pub(crate) use secrets::Secrets;

use crate::config::{self, Config};
use crate::folder::{Folder, Unfinished};
use crate::writer::{WriteError, Writer};
use crate::{Error, VERSION, diag, kill};
use fc_domain::payload::CoreCrashLooped;
use fc_domain::{Actor, EventBody, Timestamp};
use fc_proto::link;
use fc_store::NewEvent;
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

/// The most bytes of the journal in the event.
const TAIL_MAX: usize = 16 * 1024;
/// The most of one line in it.
const LINE_MAX: usize = 2_000;
/// How much of the end of stdin is looked at. More than `TAIL_MAX`, because lines are
/// left out.
const LOOKED_AT: usize = 4 * TAIL_MAX;
/// The marker is written also when stdin does not end.
const READ_WITHIN: Duration = Duration::from_secs(10);
const READ_MAX: usize = 64 * 1024 * 1024;
/// A marker is smaller: JSON makes a character of the tail two at the most.
const MARKER_MAX: u64 = 64 * 1024;

const START_OF_NAME: &str = "crash-loop-";

/// `factory-core crash-marker`. Without a config that can be read, or a secret of it,
/// the marker has no journal: nobody can tell then what to leave out.
pub fn mark(
    config: &Path,
    state_dir: Option<PathBuf>,
    exit_status: &str,
    journal: impl Read + Send + 'static,
    now: Timestamp,
) -> Result<(), Error> {
    let (dir, secrets) = config::for_a_crash(config).unwrap_or_else(|error| {
        diag(format_args!("{error}"));
        (None, Err("the config cannot be read".into()))
    });
    let dir = dir.or(state_dir).ok_or(
        "no marker is written: there is no `state_dir` in a config that can be read, and no \
         --state-dir",
    )?;
    let shown = dir.display();
    let folder = Folder::open(&dir).map_err(|e| {
        format!("no marker is written: {shown} does not open (no part may be a link): {e}")
    })?;
    let journal = Journal::read(journal, READ_WITHIN);
    let (failed_at, partial) = claim(&folder, now)
        .map_err(|e| format!("no marker is written: {shown} takes no new file: {e}"))?;
    let marker = CoreCrashLooped {
        failed_at,
        core_version: VERSION.into(),
        exit_status: word(exit_status),
        journal_tail: journal.tail(&secrets),
    };
    let name = pending(failed_at.0);
    let written = serde_json::to_vec_pretty(&marker)
        .map_err(io::Error::from)
        .and_then(|json| (&partial.file).write_all(&json))
        .and_then(|()| partial.file.sync_all())
        .and_then(|()| folder.rename(&partial.name, &name));
    written.map_err(|e| format!("no marker is written: {shown}/{name}: {e}"))?;
    partial.keep();
    folder.handle.sync_all()?;
    #[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
    {
        println!("wrote {shown}/{name}");
    }
    Ok(())
}

fn pending(failed_at: i64) -> String {
    format!("{START_OF_NAME}{failed_at}.json")
}

/// The time in the name of a marker that no boot has recorded.
fn time_of(name: &str) -> Option<i64> {
    let time = name.strip_prefix(START_OF_NAME)?.strip_suffix(".json")?;
    time.parse().ok()
}

/// A new file for the marker, and the first time from `now` that no other marker has.
fn claim(folder: &Folder, now: Timestamp) -> io::Result<(Timestamp, Unfinished<'_>)> {
    let names = folder.names()?;
    let is_taken = |at: i64| {
        let start = format!("{START_OF_NAME}{at}.");
        names.iter().any(|name| name.starts_with(&start))
    };
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for at in (now.0..now.0.saturating_add(100)).filter(|at| !is_taken(*at)) {
        match Unfinished::create(folder, format!("{}.partial", pending(at))) {
            Ok(file) => return Ok((Timestamp(at), file)),
            // Another command can have taken the name just now.
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// A short text of a supervisor or a file, as one word.
fn word(text: &str) -> String {
    let is_in = |c: char| c.is_ascii_alphanumeric() || "-_.+/".contains(c);
    let word = text.chars().take(40);
    let word: String = word.map(|c| if is_in(c) { c } else { '-' }).collect();
    if word.is_empty() {
        "unknown".into()
    } else {
        word
    }
}

/// The end of a journal.
struct Journal {
    text: Vec<u8>,
    /// Whether its first line can be the end of a longer one.
    is_cut: bool,
    /// Whether it was read up to its end.
    has_ended: bool,
}

impl Journal {
    /// Reads `input` to its end, for at most `within`.
    fn read(mut input: impl Read + Send + 'static, within: Duration) -> Self {
        let (parts, read) = sync_channel::<Vec<u8>>(4);
        // Nothing ends a read that waits, but the end of the process does.
        std::thread::spawn(move || {
            let mut part = vec![0; 64 * 1024];
            while let Ok(length @ 1..) = input.read(&mut part) {
                let part = part.get(..length).unwrap_or_default().to_vec();
                if parts.send(part).is_err() {
                    return;
                }
            }
        });
        let until = Instant::now() + within;
        let (mut text, mut length) = (Vec::new(), 0);
        let has_ended = loop {
            match read.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(part) => {
                    length += part.len();
                    text.extend(part);
                    text.drain(..text.len().saturating_sub(LOOKED_AT));
                    if length > READ_MAX {
                        break false;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break true,
                Err(RecvTimeoutError::Timeout) => break false,
            }
        };
        Self {
            // `tail -c` cuts a line too, and nothing says so.
            is_cut: length >= TAIL_MAX,
            text,
            has_ended,
        }
    }

    /// Its last lines, without those that can hold a secret.
    fn tail(&self, secrets: &Result<Secrets, String>) -> String {
        let secrets = match secrets {
            Ok(secrets) => secrets,
            Err(why) => {
                return format!(
                    "[the journal is left out: {why}, so nobody can tell what must not stand here]"
                );
            }
        };
        let text = String::from_utf8_lossy(&self.text);
        let is_shown = |c: &char| *c == '\t' || !c.is_control();
        let lines = text
            .lines()
            .map(|line| line.chars().filter(is_shown).collect());
        let mut lines: Vec<String> = lines.skip(usize::from(self.is_cut)).collect();
        if !self.has_ended {
            lines.pop();
        }

        let mut shown: Vec<String> = Vec::new();
        let found = secrets.found_in(&lines);
        let lines: Vec<(bool, String)> = found.into_iter().zip(lines).collect();
        for part in lines.chunk_by(|(a, _), (b, _)| a == b) {
            if let [(true, _), ..] = part {
                shown.push(format!(
                    "[{} x left out: a line that can hold a secret]",
                    part.len()
                ));
            } else {
                shown.extend(part.iter().map(|(_, line)| {
                    let mut line = line.clone();
                    link::cut(&mut line, LINE_MAX);
                    line
                }));
            }
        }
        if !self.has_ended {
            shown.push("[the journal went on, and its end is not here]".into());
        }
        if shown.is_empty() {
            return "[the journal is empty]".into();
        }

        let cut = "[the start is cut off]\n";
        let mut room = TAIL_MAX - cut.len();
        let fitting = shown.iter().rev().take_while(|line| {
            let left = room.checked_sub(line.len() + 1);
            room = left.unwrap_or_default();
            left.is_some()
        });
        let first = shown.len() - fitting.count();
        let kept = shown.get(first..).unwrap_or_default().join("\n");
        if self.is_cut || first > 0 {
            format!("{cut}{kept}")
        } else {
            kept
        }
    }
}

/// Step 3b of the boot (flow 8 §2): records each marker that no boot has recorded, the
/// oldest first. Its key holds when the core dies before the rename. A marker that
/// cannot be recorded stops no boot, or the guard itself would make a crash loop.
pub(crate) async fn record(writer: &Writer, config: &Config) -> Result<(), WriteError> {
    let Some(dir) = &config.state_dir else {
        diag(format_args!(
            "no crash loop of the core is recorded: core.toml has no `state_dir`, the folder of \
             `factory-core crash-marker`"
        ));
        return Ok(());
    };
    let shown = dir.display();
    let opened = Folder::open(dir).and_then(|folder| Ok((folder.names()?, folder)));
    let (names, folder) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            diag(format_args!(
                "no crash loop of the core is recorded: {shown} does not open (no part may be a \
                 link): {error}"
            ));
            return Ok(());
        }
    };
    let mut markers: Vec<(i64, String)> = names
        .into_iter()
        .filter_map(|name| Some((time_of(&name)?, name)))
        .collect();
    markers.sort_unstable();
    for (_, name) in markers {
        let Some(file) = folder.read(&name) else {
            diag(format_args!(
                "{shown}/{name} is no file that the core can read, so its crash loop is not \
                 recorded"
            ));
            continue;
        };
        // The error would quote the file.
        let marker = serde_json::from_reader::<_, CoreCrashLooped>(file.take(MARKER_MAX));
        let new_name = if let Ok(marker) = marker {
            let failed_at = marker.failed_at.0;
            let body = EventBody::CoreCrashLooped(checked(marker, &config.secrets));
            let input =
                NewEvent::new(Actor::Core, body).with_key(format!("crash-loop/{failed_at}"));
            writer.submit(input).await?;
            kill::at("crash-loop-before-rename");
            format!("{name}.recorded")
        } else {
            diag(format_args!(
                "{shown}/{name} is no marker of a crash loop, so it is not recorded"
            ));
            format!("{name}.unreadable")
        };
        if let Err(error) = folder.rename(&name, &new_name) {
            diag(format_args!(
                "{shown}/{name} cannot be renamed to {new_name}: {error}"
            ));
        }
    }
    Ok(())
}

/// The marker with nothing in it that this version would not write: another one may
/// have, or a person.
fn checked(marker: CoreCrashLooped, secrets: &Result<Secrets, String>) -> CoreCrashLooped {
    let journal = Journal {
        text: marker.journal_tail.into_bytes(),
        is_cut: false,
        has_ended: true,
    };
    CoreCrashLooped {
        failed_at: marker.failed_at,
        core_version: word(&marker.core_version),
        exit_status: word(&marker.exit_status),
        journal_tail: journal.tail(secrets),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: impl Read + Send + 'static) -> String {
        let journal = Journal::read(input, Duration::from_millis(300));
        journal.tail(&Ok(Secrets::default()))
    }

    #[test]
    fn a_stdin_that_does_not_end_gives_the_whole_lines_until_then() {
        let (waits, mut writes) = io::pipe().unwrap();
        writes.write_all(b"a\nb\nhalf of a li").unwrap();
        let open = "a\nb\n[the journal went on, and its end is not here]";
        assert_eq!(read(waits), open);
        drop(writes);

        // The limit on the size ends this one, long before the time does.
        let begun = Instant::now();
        let within = Duration::from_secs(25);
        let journal = Journal::read(io::repeat(b'\n'), within);
        assert!(!journal.has_ended && begun.elapsed() < within);
        assert_eq!(journal.text.len(), LOOKED_AT);
    }

    #[test]
    fn a_long_stdin_is_read_to_its_end() {
        let most = 64 * 1024 * 1024;
        let long = io::repeat(b'\n').take(most);
        let journal = Journal::read(long, Duration::from_secs(3_600));
        assert!(journal.has_ended);
    }

    /// The last lines before the secrets are the ones that tell the most.
    #[test]
    fn lines_before_many_that_are_left_out_are_found() {
        let journal = format!("a\nit starts\n{}it ends", "token: x y\n".repeat(3_000));
        let expected = "[the start is cut off]\nit starts\n\
                        [3000 x left out: a line that can hold a secret]\nit ends";
        assert_eq!(read(io::Cursor::new(journal)), expected);
    }

    #[test]
    fn a_short_journal_that_grows_too_long_is_cut() {
        let tail = read(io::Cursor::new("pwd= x y\na\n".repeat(500)));
        assert!(tail.starts_with("[the start is cut off]\n") && tail.ends_with("\na"));
        assert!((16_300..=16 * 1024).contains(&tail.len()), "{}", tail.len());
    }

    #[test]
    fn a_tab_stays_and_the_start_of_an_escape_does_not() {
        assert_eq!(read(io::Cursor::new("a\tb\x1b[0m\r\nc\0")), "a\tb[0m\nc");
    }

    /// Somebody cut it to that length, and nobody knows what stood before.
    #[test]
    fn the_first_line_goes_when_the_journal_is_as_long_as_the_limit() {
        let text = |length: usize| format!("{}\nb", "a ".repeat(length / 2 - 1)).into_bytes();
        let cut = read(io::Cursor::new(text(TAIL_MAX)));
        assert_eq!(cut, "[the start is cut off]\nb");
        let whole = read(io::Cursor::new(text(TAIL_MAX - 2)));
        assert!(whole.starts_with("a a a ") && whole.ends_with("\nb"));
    }

    #[test]
    fn only_a_marker_that_no_boot_has_seen_waits_for_its_record() {
        let times = [&pending(5), "crash-loop-5.json.recorded", "notes.json"].map(time_of);
        assert_eq!(times, [Some(5), None, None]);
    }

    #[test]
    fn a_marker_takes_the_first_time_that_is_free() {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        for taken in ["7.json", "8.json.recorded", "9.json.partial", "100.json"] {
            std::fs::write(dir.path().join(format!("crash-loop-{taken}")), "").unwrap();
        }
        let (at, file) = claim(&folder, Timestamp(7)).unwrap();
        assert_eq!(
            (at.0, file.name.as_str()),
            (10, "crash-loop-10.json.partial")
        );
        for at in 200..300 {
            std::fs::write(dir.path().join(pending(at)), "").unwrap();
        }
        let full = claim(&folder, Timestamp(200)).err().unwrap();
        assert_eq!(full.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(claim(&folder, Timestamp(201)).unwrap().0, Timestamp(300));
    }
}
