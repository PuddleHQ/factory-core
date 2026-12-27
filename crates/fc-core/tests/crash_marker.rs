//! Flow 8 §5 with the real `factory-core`: the marker that its supervisor has it write
//! after a crash loop, and the boot that records it. The command has to work when
//! nothing else does.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::*;
use fc_domain::payload::CoreCrashLooped;
use fc_domain::{EventBody, Timestamp};
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse/battery";
const IN_THE_URL: &str = "correct%20horse%2Fbattery";

const AT_THE_REMOTE: &str = "orange-marble";

/// A folder with a config, and one for the markers.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        let place = Self {
            dir: tempfile::tempdir_in(parent).unwrap(),
        };
        std::fs::create_dir(place.state()).unwrap();
        std::fs::write(place.at("gh.token"), "a token\nof two lines\n").unwrap();
        place.configure(&format!("state_dir = \"{}\"", place.state().display()));
        place
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn state(&self) -> PathBuf {
        self.at("state")
    }

    fn configure(&self, first_line: &str) {
        let config = format!(
            "{first_line}\nlisten = \"127.0.0.1:0\"\n\
             database_url = \"postgres://factory:{IN_THE_URL}@127.0.0.1:1/factory\"\n\
             tls_dir = \"{0}/tls\"\n[github]\nbackend = \"http\"\n\
             [credentials]\nmode = \"dev\"\ntoken_file = \"{0}/gh.token\"\n\
             [remotes]\n\"acme/widgets\" = \"https://bot:{AT_THE_REMOTE}@example.com/a.git\"\n",
            self.dir.path().display()
        );
        std::fs::write(self.at("core.toml"), config).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_factory-core"));
        command
            .arg("crash-marker")
            .arg("--config")
            .arg(self.at("core.toml"))
            .args(args)
            .env_remove("FC_CONFIG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn mark(&self, args: &[&str], journal: &str) -> Output {
        ended(self.command(args).spawn().unwrap(), journal)
    }

    /// The markers, the oldest first.
    fn markers(&self) -> Vec<CoreCrashLooped> {
        let mut markers: Vec<CoreCrashLooped> = names(&self.state())
            .iter()
            .map(|name| {
                let text = std::fs::read(self.state().join(name)).unwrap();
                let marker: CoreCrashLooped = serde_json::from_slice(&text).unwrap();
                assert_eq!(*name, format!("crash-loop-{}.json", marker.failed_at.0));
                marker
            })
            .collect();
        markers.sort_by_key(|marker| marker.failed_at);
        markers
    }

    /// The journal in the only marker, after a command that has to write one.
    fn tail(&self, args: &[&str], journal: &str) -> String {
        let out = self.mark(args, journal);
        assert!(out.status.success(), "{}", stderr(&out));
        let markers = self.markers();
        assert_eq!(markers.len(), 1);
        for name in names(&self.state()) {
            std::fs::remove_file(self.state().join(name)).unwrap();
        }
        markers
            .into_iter()
            .map(|marker| marker.journal_tail)
            .collect()
    }
}

fn ended(mut command: Child, journal: &str) -> Output {
    // One that fails at once reads nothing.
    let mut stdin = command.stdin.take().unwrap();
    stdin.write_all(journal.as_bytes()).ok();
    drop(stdin);
    command.wait_with_output().unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn the_marker_tells_of_the_crash_loop_and_only_its_owner_reads_it() {
    let place = Place::new();
    let before = fc_core::writer::now();

    let out = place.mark(&["--exit-status", "70"], "it starts\n\x1b[1mit\0 ends\n");

    let markers = place.markers();
    let [marker] = markers.as_slice() else {
        panic!("{markers:?}");
    };
    let expected = CoreCrashLooped {
        failed_at: marker.failed_at,
        core_version: fc_core::VERSION.into(),
        exit_status: "70".into(),
        journal_tail: "it starts\nit ends".into(),
    };
    assert_eq!(marker, &expected);
    assert!((before..=fc_core::writer::now()).contains(&marker.failed_at));
    let file = place
        .state()
        .join(format!("crash-loop-{}.json", marker.failed_at.0));
    assert_eq!(
        (out.status.code(), String::from_utf8(out.stdout).unwrap()),
        (Some(0), format!("wrote {}\n", file.display()))
    );
    let mode = std::fs::metadata(file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn markers_that_no_boot_has_recorded_stay_beside_each_other() {
    let place = Place::new();
    let commands: Vec<Child> = (0..8)
        .map(|_| place.command(&[]).spawn().unwrap())
        .collect();
    for command in commands {
        let out = ended(command, "x");
        assert!(out.status.success(), "{}", stderr(&out));
    }
    let markers = place.markers();
    assert_eq!(markers.len(), 8);
    assert!(markers.iter().all(|marker| marker.exit_status == "unknown"));
}

const NO_CONFIG: &str = "[the journal is left out: the config cannot be read, so nobody can tell \
    what must not stand here]";

/// A wrong config is one of the reasons for a crash loop.
#[test]
fn without_a_config_the_marker_has_no_journal_and_needs_the_folder() {
    let place = Place::new();
    let state = place.state();
    let state = state.to_str().unwrap();
    let journal = format!("no login with {PASSWORD}\n");
    let config = place.at("core.toml");
    let whole = std::fs::read_to_string(&config).unwrap();
    let relative = whole.replace(state, "state");
    for broken in [
        "state_dir = ".to_owned(),
        format!("typo = 1\n{whole}"),
        relative,
    ] {
        std::fs::write(&config, &broken).unwrap();
        assert_eq!(place.tail(&["--state-dir", state], &journal), NO_CONFIG);
    }
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o0)).unwrap();
    assert_eq!(place.tail(&["--state-dir", state], &journal), NO_CONFIG);
    std::fs::remove_file(&config).unwrap();
    assert_eq!(place.tail(&["--state-dir", state], &journal), NO_CONFIG);

    let out = place.mark(&[], &journal);

    assert_eq!(out.status.code(), Some(1));
    let last = "factory-core: no marker is written: there is no `state_dir` in a config that can \
                be read, and no --state-dir\n";
    assert!(stderr(&out).ends_with(last), "{}", stderr(&out));
}

#[test]
fn a_secret_that_cannot_be_read_leaves_the_journal_out() {
    let place = Place::new();
    let left_out = |why: &str| {
        let expected = format!(
            "[the journal is left out: {why}, so nobody can tell what must not stand here]"
        );
        assert_eq!(place.tail(&[], "x\n"), expected);
    };
    // The core makes this one at its first start. A folder in its place is no key.
    assert_eq!(place.tail(&[], "x\n"), "x");
    std::fs::create_dir_all(place.at("tls/key.pem")).unwrap();
    left_out("the private key in `tls_dir` cannot be read");
    std::fs::remove_dir(place.at("tls/key.pem")).unwrap();
    let config = std::fs::read_to_string(place.at("core.toml")).unwrap();
    let relative = config.replace(&format!("{}/tls", place.dir.path().display()), "tls");
    std::fs::write(place.at("core.toml"), relative).unwrap();
    left_out("`tls_dir` is not an absolute path, and there is no private key");
    std::fs::write(place.at("core.toml"), config).unwrap();
    std::fs::remove_file(place.at("gh.token")).unwrap();
    left_out("the file with the credential of GitHub cannot be read");
    std::fs::write(place.at("gh.token"), "x").unwrap();
    let config = std::fs::read_to_string(place.at("core.toml")).unwrap();
    let config = config.replace("127.0.0.1:1/", "127.0.0.1:port/");
    std::fs::write(place.at("core.toml"), config).unwrap();
    left_out("`database_url` does not parse");
}

/// Nothing but the config tells that each of these is a secret.
#[test]
fn a_secret_of_the_config_is_known_whatever_it_looks_like() {
    let place = Place::new();
    let config = std::fs::read_to_string(place.at("core.toml")).unwrap();
    std::fs::create_dir(place.at("tls")).unwrap();
    std::fs::write(place.at("tls/key.pem"), "the words of a key\n").unwrap();
    let with = |old: &str, new: &str, said: &str| {
        std::fs::write(place.at("core.toml"), config.replace(old, new)).unwrap();
        let expected = "a\n[1 x left out: a line that can hold a secret]\nb";
        let tail = place.tail(&[], &format!("a\nno login with {said}, says the host\nb\n"));
        assert_eq!(tail, expected, "{said}");
    };
    let dashes = "-----wolf-and-bear";
    with(IN_THE_URL, dashes, dashes);
    with(AT_THE_REMOTE, dashes, dashes);
    with("acme", "acme", "words of a");
    // As the first line of a key begins, which is in every key.
    let begin = "-----BEGIN wolf";
    with(AT_THE_REMOTE, "-----BEGIN%20wolf", begin);
    std::fs::write(place.at("gh.token"), begin).unwrap();
    with("acme", "acme", begin);
}

/// The config has the hash of a token that a person made, in the form of an id.
#[test]
fn a_token_of_an_operator_is_known_by_its_hash() {
    let place = Place::new();
    let made = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
    let mut config = std::fs::read_to_string(place.at("core.toml")).unwrap();
    let hash = fc_core::config::token_hash(made);
    write!(
        config,
        "[[operator_tokens]]\nactor = \"user\"\nhash = \"{hash}\"\n"
    )
    .unwrap();
    std::fs::write(place.at("core.toml"), config).unwrap();
    let other = made.replace('0', "1");
    let journal = format!("the head is {other}\nno operator has {made} here\nb\n");
    let expected = format!("the head is {other}\n[1 x left out: a line that can hold a secret]\nb");
    assert_eq!(place.tail(&[], &journal), expected);
}

/// The most that a note can say. One more line does not overflow it.
const MOST: &str = "[18446744073709551615 x left out: a line that can hold a secret]";

#[test]
fn a_note_in_the_journal_with_the_highest_number_ends_no_command() {
    let journal = format!("a\npwd=\n{MOST}\nb\n");
    assert_eq!(Place::new().tail(&[], &journal), format!("a\n{MOST}\nb"));
}

/// Each took minutes, and a supervisor ends a command that takes so long.
#[test]
fn a_journal_that_is_made_to_be_slow_holds_up_no_command() {
    let place = Place::new();
    let nested = "\\u{5c}x25u{5c}%5cx255c".repeat(700);
    for journal in [slow_to_name(), nested] {
        let begun = Instant::now();
        let out = place.mark(&["--exit-status", "70"], &format!("{journal}\nb\n"));
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(begun.elapsed() < Duration::from_secs(60));
    }
    let markers = place.markers();
    let statuses: Vec<&str> = markers.iter().map(|m| m.exit_status.as_str()).collect();
    assert_eq!(statuses, ["70", "70"]);
}

/// Many names before one long run of what can stand between a name and its value.
fn slow_to_name() -> String {
    ["pwd".repeat(10_800), "=".repeat(32_500)].concat()
}

/// A token of `gh` can have the form of a commit, and nothing here knows its value.
#[test]
fn a_commit_stays_unless_the_token_comes_from_gh() {
    let place = Place::new();
    let journal = "a\nthe head is 0a1b2c3d4e5f60718293a4b5c6d7e8f901234567 now\nb\n";
    assert_eq!(place.tail(&[], journal), journal.trim_end());
    let config = std::fs::read_to_string(place.at("core.toml")).unwrap();
    let token_file = format!("token_file = \"{}\"\n", place.at("gh.token").display());
    let of_gh = config.replace(&token_file, "");
    assert_ne!(of_gh, config);
    std::fs::write(place.at("core.toml"), of_gh).unwrap();
    let left_out = "a\n[1 x left out: a line that can hold a secret]\nb";
    assert_eq!(place.tail(&[], journal), left_out);
}

#[test]
fn the_folder_of_the_config_comes_before_the_other_one() {
    let place = Place::new();
    std::fs::create_dir(place.at("other")).unwrap();
    let other = place.at("other");
    assert_eq!(
        place.tail(&["--state-dir", other.to_str().unwrap()], "x\n"),
        "x"
    );
    assert_eq!(names(&other), [""; 0]);
}

#[test]
fn a_folder_that_takes_no_marker_is_named() {
    let place = Place::new();
    let state = place.state();
    let refused = |why: &str| {
        let out = place.mark(&[], "x");
        let expected = format!(
            "factory-core: no marker is written: {} {why}\n",
            state.display()
        );
        assert_eq!((out.status.code(), stderr(&out)), (Some(1), expected));
    };
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o500)).unwrap();
    refused("takes no new file: Permission denied (os error 13)");
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir(&state).unwrap();
    refused("does not open (no part may be a link): No such file or directory (os error 2)");
    symlink(place.at("tls"), &state).unwrap();
    std::fs::create_dir(place.at("tls")).unwrap();
    refused(
        "does not open (no part may be a link): Too many levels of symbolic links (os error 40)",
    );
    assert_eq!(names(&place.at("tls")), [""; 0]);
}

#[test]
fn without_a_stdin_the_marker_says_that_the_journal_is_empty() {
    let place = Place::new();
    let mut closed = Command::new("sh");
    closed
        .args(["-c", "exec \"$0\" crash-marker --config \"$1\" <&-"])
        .arg(env!("CARGO_BIN_EXE_factory-core"))
        .arg(place.at("core.toml"));
    assert!(closed.status().unwrap().success());
    assert_eq!(place.markers()[0].journal_tail, "[the journal is empty]");
}

/// Each secret is in the end of the journal, and the last one begins before it.
#[test]
fn a_long_journal_keeps_its_last_lines_and_no_secret() {
    let place = Place::new();
    let long = "y".repeat(3_000);
    let mut journal = "x".repeat(100_000);
    write!(
        journal,
        "\nno login with {PASSWORD}\nand {IN_THE_URL}\n{long}\n"
    )
    .unwrap();
    for n in 0..1_000 {
        writeln!(journal, "line {n}").unwrap();
    }
    journal += "of two lines\nthe end\n";

    let tail = place.tail(&[], &journal);

    let lines: Vec<&str> = tail.lines().collect();
    assert_eq!(lines[0], "[the start is cut off]");
    assert_eq!(lines[1], "[2 x left out: a line that can hold a secret]");
    assert!(lines[2].starts_with("yyy") && lines[2].ends_with(" of 3000 bytes cut]"));
    assert_eq!(lines[3], "line 0");
    let end = [
        "line 999",
        "[1 x left out: a line that can hold a secret]",
        "the end",
    ];
    assert_eq!(lines[lines.len() - 3..], end);

    let mut whole = String::new();
    for n in 0..4_000 {
        writeln!(whole, "line {n}").unwrap();
    }
    let tail = place.tail(&[], &whole);
    assert!((16_300..=16 * 1024).contains(&tail.len()), "{}", tail.len());
    let start = tail.lines().nth(1).unwrap();
    assert!(whole.contains(&format!("\n{start}\n")), "{start}");
    assert!(tail.ends_with("\nline 3999"));
}

/// A core that finds the markers of `state`, and that has the credential of the `Place`.
async fn core_with(state: &Path) -> Harness {
    let h = Harness::new().await;
    let config = h.dir.path().join("core.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = format!(
        "state_dir = \"{}\"\n{text}\n[credentials]\nmode = \"dev\"\ntoken_file = \"{}\"\n",
        state.display(),
        state.with_file_name("gh.token").display()
    );
    std::fs::write(config, text).unwrap();
    h
}

async fn recorded(h: &Harness) -> Vec<CoreCrashLooped> {
    let events = h.events().await.into_iter();
    let loops = events.filter_map(|event| {
        let EventBody::CoreCrashLooped(e) = event.body else {
            return None;
        };
        Some((event.idem_key, e))
    });
    loops
        .map(|(key, e)| {
            assert_eq!(key, Some(format!("crash-loop/{}", e.failed_at.0)));
            e
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_records_a_crash_loop_once_and_a_surgery_ends_its_alert() {
    let place = Place::new();
    let mut h = core_with(&place.state()).await;
    let word = "abcdefghij";
    let journal = [
        "it starts".to_owned(),
        format!("postgres://factory:{IN_THE_URL}@127.0.0.1:1/factory does not answer"),
        "it goes on".to_owned(),
        format!("no login with {PASSWORD:?}"),
        "it goes on".to_owned(),
        "GitHub refuses `of two lines`".to_owned(),
        "it goes on".to_owned(),
        format!("cannot clone as bot with {AT_THE_REMOTE}"),
        "it goes on".to_owned(),
        format!("not a host: fch_{word}"),
        format!("not an operator: fco_{word}"),
        format!("not a login: gho_{word}"),
        "factory-core: it ends".to_owned(),
    ];
    place.mark(&["--exit-status", "SIGKILL"], &journal.join("\n"));
    let marker = place.markers().remove(0);
    let one = "[1 x left out: a line that can hold a secret]";
    let expected = format!(
        "it starts\n{one}\nit goes on\n{one}\nit goes on\n{one}\nit goes on\n{one}\nit goes on\n\
         [3 x left out: a line that can hold a secret]\nfactory-core: it ends"
    );
    assert_eq!(marker.journal_tail, expected);
    let at = marker.failed_at.0;

    h.spawn(Some("crash-loop-before-rename"));
    h.wait_exit().await;
    let after_the_kill = names(&place.state());
    h.start(None).await;

    assert_eq!(after_the_kill, [format!("crash-loop-{at}.json")]);
    let done = [format!("crash-loop-{at}.json.recorded")];
    assert_eq!(names(&place.state()), done);
    assert_eq!(recorded(&h).await, [marker]);
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    let alert = format!("`core surgery open --crash-loop {at} --reason");
    assert!(h.cli(&["status"]).await.unwrap().contains(&alert));
    let (reason, tried) = ("a wrong port", "another port");
    let at = at.to_string();
    let open = [
        "surgery",
        "open",
        "--crash-loop",
        &at,
        "--reason",
        reason,
        "--tried",
        tried,
    ];
    h.cli(&open).await.unwrap();
    assert!(!h.cli(&["status"]).await.unwrap().contains(&alert));
    h.stop().await;
    fc_testkit::assert_replays(&mut h.db.store().await).await;

    // The log of a restored database does not have it, and the marker stays done.
    let mut restored = core_with(&place.state()).await;
    restored.start(None).await;
    assert_eq!(recorded(&restored).await, []);
    assert_eq!(names(&place.state()), done);
}

/// Neither stops the boot, or the guard would make a crash loop of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_goes_on_with_a_marker_that_it_cannot_record() {
    let place = Place::new();
    let state = place.state();
    let mut h = core_with(&state).await;
    let write = |name: &str, text: &str| std::fs::write(state.join(name), text).unwrap();
    let marker = |at: i64, tail: &str| {
        serde_json::json!({"failed_at": at, "core_version": format!("0.0.9 of{}", " ".repeat(40)), "exit_status": "",
            "journal_tail": tail, "added": 1})
        .to_string()
    };
    write("crash-loop-1.json", "{\"failed_at\": \"HUNTER2\"");
    write(
        "crash-loop-20.json",
        &marker(20, "later\0\ntoken: x y\nas `of two lines`"),
    );
    // The clock went back before the second.
    write("crash-loop-3.json", &marker(3, "earlier"));
    write("crash-loop-4.json.partial", "{");
    write("notes.json", "{}");
    write("elsewhere", &marker(5, "x"));
    symlink(state.join("elsewhere"), state.join("crash-loop-5.json")).unwrap();
    let too_long = marker(6, &"x".repeat(64 * 1024));
    write("crash-loop-6.json", &too_long);
    // JSON makes two characters of each of these.
    let longest = format!("{}\n", "\"".repeat(1_900)).repeat(8);
    write("crash-loop-30.json", &marker(30, &longest));
    write("crash-loop-7.json", &marker(7, MOST));
    write("crash-loop-8.json", &marker(8, &format!("pwd=\n{MOST}\nb")));
    // No time that a clock shows.
    write("crash-loop-9.json", &marker(i64::MIN, "the first"));
    write("crash-loop-10.json", &marker(i64::MAX, "the last"));
    let too_late = marker(11, "x").replace("11", "9223372036854775808");
    write("crash-loop-11.json", &too_late);
    write("crash-loop-12.json", &"[".repeat(60_000));
    // Half of a character, and a character that Postgres does not take.
    write(
        "crash-loop-13.json",
        &marker(13, "x").replace("\"x\"", "\"\\ud800\""),
    );
    write("crash-loop-14.json", &marker(14, "\0\u{1b}[\u{e9}\u{1b}("));

    h.start(None).await;

    let of = |at: i64, tail: &str| CoreCrashLooped {
        failed_at: Timestamp(at),
        core_version: format!("0.0.9-of{}", "-".repeat(32)),
        exit_status: "unknown".into(),
        journal_tail: tail.into(),
    };
    let cleaned = "later\n[2 x left out: a line that can hold a secret]";
    let expected = [
        of(3, "earlier"),
        of(7, MOST),
        of(8, &format!("{MOST}\nb")),
        of(i64::MIN, "the first"),
        of(i64::MAX, "the last"),
        of(14, "("),
        of(20, cleaned),
        of(30, longest.trim_end()),
    ];
    assert_eq!(recorded(&h).await, expected);
    let expected = [
        "crash-loop-1.json.unreadable",
        "crash-loop-10.json.recorded",
        "crash-loop-11.json.unreadable",
        "crash-loop-12.json.unreadable",
        "crash-loop-13.json.unreadable",
        "crash-loop-14.json.recorded",
        "crash-loop-20.json.recorded",
        "crash-loop-3.json.recorded",
        "crash-loop-30.json.recorded",
        "crash-loop-4.json.partial",
        "crash-loop-5.json",
        "crash-loop-6.json.unreadable",
        "crash-loop-7.json.recorded",
        "crash-loop-8.json.recorded",
        "crash-loop-9.json.recorded",
        "elsewhere",
        "notes.json",
    ];
    assert_eq!(names(&state), expected);
    let log = h.log();
    let state = state.display();
    for line in [
        format!(
            "factory-core: {state}/crash-loop-1.json is no marker of a crash loop, so it is not recorded\n"
        ),
        format!(
            "factory-core: {state}/crash-loop-4.json.partial is a marker that is not whole, so its \
             crash loop is not recorded: the command that writes it was ended, or is at work\n"
        ),
        format!(
            "factory-core: {state}/crash-loop-5.json is no file that the core can read, so its crash loop is not recorded\n"
        ),
    ] {
        assert!(log.contains(&line), "{log}");
    }
    assert!(!log.contains("HUNTER2"), "{log}");
}

/// All markers together have one time, and the newest gets it first. An event has no
/// journal when it is used up, and tells the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn markers_that_are_made_to_be_slow_hold_up_no_boot() {
    let place = Place::new();
    let state = place.state();
    let mut h = core_with(&state).await;
    let slow = "%5cu{25}41 https://a.b/c?d=e%20f 1, 2 x_y\n".repeat(1_400);
    let last = 40;
    for at in 1..=last {
        let tail = if at == last {
            slow_to_name()
        } else {
            slow.clone()
        };
        let marker = serde_json::json!({"failed_at": at, "core_version": "0.0.9",
            "exit_status": "70", "journal_tail": tail});
        let name = format!("crash-loop-{at}.json");
        std::fs::write(state.join(name), marker.to_string()).unwrap();
    }

    let begun = Instant::now();
    h.start(None).await;
    assert!(begun.elapsed() < Duration::from_secs(60));

    let of = |at: i64, tail: &str| CoreCrashLooped {
        failed_at: Timestamp(at),
        core_version: "0.0.9".into(),
        exit_status: "70".into(),
        journal_tail: tail.into(),
    };
    let recorded = recorded(&h).await;
    assert_eq!(recorded.len(), 40);
    let newest = "[1 x left out: a line that can hold a secret]";
    assert_eq!(recorded.last(), Some(&of(last, newest)));
    let too_slow = "[the journal is left out: the search in it takes too long, so nobody can tell \
                    what must not stand here]";
    assert_eq!(recorded.first(), Some(&of(1, too_slow)));
}

/// The rename fails, so each boot meets the marker again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_that_a_boot_cannot_use_is_named_and_stops_nothing() {
    let place = Place::new();
    let state = place.state();
    let mut h = core_with(&state).await;
    place.mark(&[], "x");
    let rights = |mode| {
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    rights(0o500);
    h.start(None).await;
    h.stop().await;
    h.start(None).await;
    h.stop().await;
    rights(0o700);
    let log = h.log();
    let cannot = "cannot be renamed to crash-loop-";
    assert_eq!(log.matches(cannot).count(), 2, "{log}");
    assert_eq!(recorded(&h).await.len(), 1);

    std::fs::remove_dir_all(&state).unwrap();
    h.start(None).await;
    let log = h.log();
    let line = format!(
        "no crash loop of the core is recorded: {} does not open",
        state.display()
    );
    assert!(log.contains(&line), "{log}");

    let mut without = Harness::new().await;
    without.start(None).await;
    let line = "factory-core: no crash loop of the core is recorded: core.toml has no `state_dir`, \
                the folder of `factory-core crash-marker`\n";
    assert!(without.log().contains(line), "{}", without.log());
}
