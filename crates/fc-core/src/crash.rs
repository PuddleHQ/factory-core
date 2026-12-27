//! The record of a crash loop (flow 8 §5). A core that its supervisor gave up cannot
//! say so. `factory-core crash-marker` writes a marker into the folder `state_dir`, and
//! the next boot records it as `core.crash_looped` and renames it.
//!
//! Each marker has a name of its own, so two of them never meet: the name has the time,
//! and a file that is there is never written over.

mod codes;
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
/// How long the command looks for secrets in its journal, and a boot in those of all its
/// markers together. An ordinary journal takes a small part of it. One that is made to
/// take longer is left out: the supervisor may end the command, and the boot has to go on.
const SEARCH_WITHIN: Duration = Duration::from_secs(5);
/// A marker is smaller: JSON makes a character of the tail two at the most.
const MARKER_MAX: u64 = 64 * 1024;
/// The bytes of the longest version or status. A longer one is none.
const WORD_MAX: usize = 256;

const START_OF_NAME: &str = "crash-loop-";
/// What the name of a marker has after it: while the command writes it, and after a
/// boot that recorded it, or could not read it.
const PARTIAL: &str = ".partial";
const RECORDED: &str = ".recorded";
const UNREADABLE: &str = ".unreadable";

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
    let exit_status = word(exit_status, &secrets);
    let journal_tail = journal.tail(&secrets, SEARCH_WITHIN);
    let name = write(&folder, now, |failed_at| CoreCrashLooped {
        failed_at,
        core_version: VERSION.into(),
        exit_status: exit_status.clone(),
        journal_tail: journal_tail.clone(),
    });
    let name = name.map_err(|e| format!("no marker is written: {shown} takes no new file: {e}"))?;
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

/// Writes the `marker` of the first time from `now` that no other marker has, and gives
/// its name. The partial file comes first: while it is there, no other command takes
/// that time, so what another one wrote before is seen, and nothing comes after.
fn write(
    folder: &Folder,
    now: Timestamp,
    marker: impl Fn(Timestamp) -> CoreCrashLooped,
) -> io::Result<String> {
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for at in now.0..now.0.saturating_add(100) {
        let name = pending(at);
        let partial = match Unfinished::create(folder, format!("{name}{PARTIAL}")) {
            Ok(partial) => partial,
            Err(error) => {
                last = error;
                continue;
            }
        };
        // In this order: a boot gives a marker one of the other names meanwhile.
        if ["", RECORDED, UNREADABLE]
            .iter()
            .any(|end| folder.has(&format!("{name}{end}")))
        {
            continue;
        }
        let json = serde_json::to_vec_pretty(&marker(Timestamp(at)))?;
        (&partial.file).write_all(&json)?;
        partial.file.sync_all()?;
        if let Err(error) = folder.rename_new(&partial.name, &name) {
            last = error;
            continue;
        }
        partial.keep();
        folder.handle.sync_all()?;
        return Ok(name);
    }
    Err(last)
}

/// A short text of a supervisor or a file, as one word.
fn word(text: &str, secrets: &Result<Secrets, String>) -> String {
    let nothing_known = Secrets::without_a_config();
    let secrets = secrets.as_ref().unwrap_or(&nothing_known);
    let found = || secrets.found_in(&[text.to_owned()], Instant::now() + SEARCH_WITHIN);
    if text.len() > WORD_MAX || found().is_none_or(|found| found.contains(&true)) {
        return "left-out".into();
    }
    let is_in = |c: char| c.is_ascii_alphanumeric() || "-_.+/".contains(c);
    let word = text.chars().take(40);
    let word: String = word.map(|c| if is_in(c) { c } else { '-' }).collect();
    if word.is_empty() {
        "unknown".into()
    } else {
        word
    }
}

const NOTE: &str = " x left out: a line that can hold a secret]";

/// How many lines `line` stands for: a note of an earlier look has a number.
fn stands_for(line: &str) -> usize {
    let number = line.strip_prefix('[').and_then(|l| l.strip_suffix(NOTE));
    number.and_then(|n| n.parse().ok()).unwrap_or(1)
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
    fn tail(&self, secrets: &Result<Secrets, String>, within: Duration) -> String {
        let left_out = |why: &str| {
            format!("[the journal is left out: {why}, so nobody can tell what must not stand here]")
        };
        let secrets = match secrets {
            Ok(secrets) => secrets,
            Err(why) => return left_out(why),
        };
        let text = String::from_utf8_lossy(&self.text);
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        // The half lines at the two ends too: a secret can go on in the line beside one.
        let Some(found) = secrets.found_in(&lines, Instant::now() + within) else {
            return left_out("the search in it takes too long");
        };
        let lines = found
            .into_iter()
            .zip(lines.iter().map(|line| codes::plain(line)));
        let mut lines: Vec<(bool, String)> = lines.skip(usize::from(self.is_cut)).collect();
        if !self.has_ended {
            lines.pop();
        }

        let mut shown: Vec<String> = Vec::new();
        for part in lines.chunk_by(|(a, _), (b, _)| a == b) {
            if let [(true, _), ..] = part {
                // Anybody can write a note with any number.
                let numbers = part.iter().map(|(_, line)| stands_for(line));
                let number = numbers.fold(0, usize::saturating_add);
                shown.push(format!("[{number}{NOTE}"));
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
            let why = if self.is_cut {
                "has no whole line here"
            } else {
                "is empty"
            };
            return format!("[the journal {why}]");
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
/// oldest first. The search for secrets begins with the newest: a person repairs the
/// last crash, and the time can be used up before the others get theirs. The key of the
/// event holds when the core dies before the rename. A marker that cannot be recorded
/// stops no boot, or the guard itself would make a crash loop.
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
    for name in names.iter().filter(|name| name.ends_with(PARTIAL)) {
        diag(format_args!(
            "{shown}/{name} is a marker that is not whole, so its crash loop is not recorded: \
             the command that writes it was ended, or is at work"
        ));
    }
    let mut markers: Vec<(i64, String)> = names
        .into_iter()
        .filter_map(|name| Some((time_of(&name)?, name)))
        .collect();
    markers.sort_unstable();
    let mut time_left = SEARCH_WITHIN;
    let mut read = Vec::new();
    for (_, name) in markers.into_iter().rev() {
        let Some(file) = folder.read(&name) else {
            diag(format_args!(
                "{shown}/{name} is no file that the core can read, so its crash loop is not \
                 recorded"
            ));
            continue;
        };
        let mut text = Vec::new();
        file.take(MARKER_MAX).read_to_end(&mut text).ok();
        // The error would quote the file.
        let marker = serde_json::from_slice::<CoreCrashLooped>(&text).ok();
        let marker = marker.map(|marker| {
            let begun = Instant::now();
            let marker = checked(marker, &config.secrets, time_left);
            time_left = time_left.saturating_sub(begun.elapsed());
            marker
        });
        read.push((name, marker));
    }
    for (name, marker) in read.into_iter().rev() {
        let new_name = if let Some(marker) = marker {
            let failed_at = marker.failed_at.0;
            let body = EventBody::CoreCrashLooped(marker);
            let input =
                NewEvent::new(Actor::Core, body).with_key(format!("crash-loop/{failed_at}"));
            writer.submit(input).await?;
            kill::at("crash-loop-before-rename");
            format!("{name}{RECORDED}")
        } else {
            diag(format_args!(
                "{shown}/{name} is no marker of a crash loop, so it is not recorded"
            ));
            format!("{name}{UNREADABLE}")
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
fn checked(
    marker: CoreCrashLooped,
    secrets: &Result<Secrets, String>,
    within: Duration,
) -> CoreCrashLooped {
    let journal = Journal {
        text: marker.journal_tail.into_bytes(),
        is_cut: false,
        has_ended: true,
    };
    CoreCrashLooped {
        failed_at: marker.failed_at,
        core_version: word(&marker.core_version, secrets),
        exit_status: word(&marker.exit_status, secrets),
        journal_tail: journal.tail(secrets, within),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3_600);

    fn read(input: impl Read + Send + 'static) -> String {
        let journal = Journal::read(input, Duration::from_millis(300));
        journal.tail(&Ok(Secrets::default()), HOUR)
    }

    fn marker(failed_at: Timestamp) -> CoreCrashLooped {
        CoreCrashLooped {
            failed_at,
            core_version: "0.1.0".into(),
            exit_status: "70".into(),
            journal_tail: "it ends".into(),
        }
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
    fn a_tab_stays_and_a_code_for_a_colour_does_not() {
        assert_eq!(read(io::Cursor::new("a\tb\x1b[0m\r\nc\0")), "a\tb\nc");
        let coloured = "a\n\x1b[1;31mpass\x1b[0mword\x1b[2m=\x1b[0mhunter x\n\x1b[3mb\x1b[";
        let left_out = "a\n[1 x left out: a line that can hold a secret]\nb";
        assert_eq!(read(io::Cursor::new(coloured)), left_out);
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
        let write = |now| write(&folder, Timestamp(now), marker);
        assert_eq!(write(7).unwrap(), "crash-loop-10.json");
        for at in 200..300 {
            std::fs::write(dir.path().join(pending(at)), "").unwrap();
        }
        let full = write(200).unwrap_err();
        assert_eq!(full.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(write(201).unwrap(), "crash-loop-300.json");
    }

    /// Another command, or a person, has a marker of that time ready just before the
    /// rename.
    #[test]
    fn a_marker_that_comes_in_between_is_not_written_over() {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let at = |name: &str| dir.path().join(name);
        let name = write(&folder, Timestamp(7), |failed_at| {
            if failed_at == Timestamp(7) {
                std::fs::write(at("crash-loop-7.json"), "the first").unwrap();
            }
            marker(failed_at)
        });
        assert_eq!(name.unwrap(), "crash-loop-8.json");
        let first = std::fs::read(at("crash-loop-7.json")).unwrap();
        assert_eq!(first, b"the first");
        let second = std::fs::read(at("crash-loop-8.json")).unwrap();
        let second: CoreCrashLooped = serde_json::from_slice(&second).unwrap();
        assert_eq!(second, marker(Timestamp(8)));
        assert_eq!(
            folder
                .names()
                .unwrap()
                .iter()
                .filter(|n| n.contains("crash"))
                .count(),
            2
        );
    }

    /// The boot looks again at a tail that has notes of the command.
    #[test]
    fn a_note_that_is_left_out_keeps_its_number() {
        let tail = "a\npwd=\n[7 x left out: a line that can hold a secret]\nb";
        let expected = "a\n[8 x left out: a line that can hold a secret]\nb";
        assert_eq!(read(io::Cursor::new(tail)), expected);
    }

    /// Without a config no word can be told from a token.
    #[test]
    fn no_id_is_a_status_when_the_config_cannot_be_read() {
        let unread = Err("the config cannot be read".to_owned());
        for id in [
            "1111111111111111111111111111111111111111",
            "11111111-1111-1111-1111-111111111111",
        ] {
            assert_eq!(word(id, &unread), "left-out");
            assert_eq!(word(id, &Ok(Secrets::default())), id);
        }
        assert_eq!(word("pass\x1b[0mword=x", &unread), "left-out");
    }

    #[test]
    fn a_secret_that_begins_in_the_first_half_line_takes_the_next_line() {
        let journal = Journal {
            text: b"at correct\n horse x\nb".to_vec(),
            is_cut: true,
            has_ended: true,
        };
        let secrets = Ok(Secrets::new(&["correct horse".to_owned()]));
        let expected = "[the start is cut off]\n[1 x left out: a line that can hold a secret]\nb";
        assert_eq!(journal.tail(&secrets, HOUR), expected);
    }

    #[test]
    fn a_journal_that_is_not_searched_in_time_is_left_out_whole() {
        let journal = Journal {
            text: b"a".to_vec(),
            is_cut: false,
            has_ended: true,
        };
        let secrets = Ok(Secrets::default());
        let expected = "[the journal is left out: the search in it takes too long, so nobody can \
                        tell what must not stand here]";
        assert_eq!(journal.tail(&secrets, Duration::ZERO), expected);
        // A boot looks at it again.
        assert_eq!(read(io::Cursor::new(expected)), expected);
    }

    #[test]
    fn a_last_line_that_is_too_long_is_not_an_empty_journal() {
        let long = "a ".repeat(LOOKED_AT);
        assert_eq!(
            read(io::Cursor::new(long)),
            "[the journal has no whole line here]"
        );
        assert_eq!(read(io::empty()), "[the journal is empty]");
    }

    #[test]
    fn a_status_and_a_version_with_a_secret_are_left_out() {
        let known = Ok(Secrets::new(&["orange".to_owned()]));
        for (text, expected) in [
            ("SIGKILL", "SIGKILL"),
            ("", "unknown"),
            ("an orange", "left-out"),
            ("token=x", "left-out"),
            (&"a".repeat(256), &"a".repeat(40)),
            (&"a".repeat(257), "left-out"),
        ] {
            assert_eq!(word(text, &known), expected);
        }
        let unread = Err("the config cannot be read".to_owned());
        assert_eq!(word("70", &unread), "70");
        assert_eq!(word("token=x", &unread), "left-out");
    }
}
