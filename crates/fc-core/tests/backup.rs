//! `factory-core dump` and `restore` against a real Postgres, with the real `pg_dump` and
//! `pg_restore` (flow 8 §9, F8-J17).

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
#[path = "backup/restore.rs"]
mod restoring;

use common::{HANG, Harness, REPO};
use fc_core::config::{Backup, token_hash};
use fc_domain::model::CoreConfig;
use fc_domain::payload::{CoreBooted, RepoEnrolled};
use fc_domain::{EventBody, RULES_VERSION, Timestamp};
use fc_store::client_env;
use fc_testkit::{TestDb, test_db, test_server};
use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio_postgres::{Client, NoTls};

/// A database, a folder for its dumps, and a config that names both.
struct Rig {
    db: TestDb,
    dir: tempfile::TempDir,
    pg_bin: PathBuf,
}

/// A folder whose path has no link in it, as the command asks.
fn temp_dir() -> tempfile::TempDir {
    let parent = std::env::temp_dir().canonicalize().unwrap();
    tempfile::tempdir_in(parent).unwrap()
}

fn enrolled(repo: &str) -> EventBody {
    EventBody::RepoEnrolled(RepoEnrolled {
        repo: repo.into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    })
}

fn boot(boot_id: &str) -> EventBody {
    EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: boot_id.into(),
        at: Timestamp(0),
        config: CoreConfig::default(),
        rules_version: RULES_VERSION,
    })
}

impl Rig {
    async fn new() -> Self {
        let dir = temp_dir();
        std::fs::create_dir(dir.path().join("dumps")).unwrap();
        Self {
            db: test_db().await,
            dir,
            pg_bin: test_server().await.bin_dir(),
        }
    }

    /// With a log of 5 events.
    async fn with_a_log() -> Self {
        let rig = Self::new().await;
        let repos = ["acme/a2", "acme/a3", "acme/a4", "acme/a5"].map(enrolled);
        rig.db.append(&[boot("a")]).await;
        rig.db.append(&repos).await;
        rig
    }

    fn dumps(&self) -> PathBuf {
        self.dir.path().join("dumps")
    }

    fn names(&self) -> BTreeSet<String> {
        names(&self.dumps())
    }

    fn command(&self, dir: &Path, keep: usize) -> Command {
        let config = self.dir.path().join("core.toml");
        let text = format!(
            "listen = \"127.0.0.1:0\"\ndatabase_url = \"{}\"\ntls_dir = \"/tls\"\n\
             [github]\nbackend = \"fake\"\npath = \"/github.json\"\n\
             [backup]\ndir = \"{}\"\npg_bin = \"{}\"\nkeep = {keep}\n",
            self.db.url,
            dir.display(),
            self.pg_bin.display(),
        );
        std::fs::write(&config, text).unwrap();
        dump_command(&config)
    }

    fn dump(&self, keep: usize) -> Output {
        self.command(&self.dumps(), keep).output().unwrap()
    }

    fn spawn(&self) -> Child {
        let mut command = self.command(&self.dumps(), 2);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    }

    /// As the command at the second `second` of the epoch.
    async fn dump_in_process(&self, keep: usize, second: i64) -> Result<(), fc_core::Error> {
        let backup = Backup {
            dir: self.dumps(),
            pg_bin: self.pg_bin.clone(),
            keep,
        };
        fc_core::backup::dump(&self.db.url, &backup, Timestamp(second * 1_000)).await
    }

    /// Returns the name of the new dump.
    async fn dump_at(&self, keep: usize, second: i64) -> String {
        self.dump_in_process(keep, second).await.unwrap();
        let ending = format!("-19700101T{second:06}Z.dump");
        let mut new = self
            .names()
            .into_iter()
            .filter(|name| name.ends_with(&ending));
        new.next().unwrap()
    }

    /// Every event of the log, as the marks hash it.
    async fn log(&self) -> Vec<Vec<u8>> {
        let mut store = self.db.store().await;
        let mut log = Vec::new();
        let export = store.export().await.unwrap();
        export
            .each_event(|event| log.push(event.to_vec()))
            .await
            .unwrap();
        log
    }

    /// Over the first events of the log, as a mark has it.
    async fn hash_of_the_first(&self, events: usize) -> String {
        let mut hash = Sha256::new();
        for event in self.log().await.iter().take(events) {
            hash.update(event);
        }
        let hex = |hex, byte: &u8| format!("{hex}{byte:02x}");
        hash.finalize().iter().fold(String::new(), hex)
    }

    /// Puts a dump of the first events in the folder, as the command would have
    /// made it.
    async fn place(&self, events: usize) -> String {
        let name = format!("factory-{events:012}-20261201T030000Z.dump");
        let content = format!("the dump at {events}");
        std::fs::write(self.dumps().join(&name), &content).unwrap();
        let hash = self.hash_of_the_first(events).await;
        self.mark(&name, &mark(&name, events, &hash, &content));
        name
    }

    fn mark(&self, dump: &str, text: &str) {
        std::fs::write(self.dumps().join(format!("{dump}.json")), text).unwrap();
    }

    /// Has the command run `script` for `program`. The real one is `$real`.
    fn replace(&mut self, program: &str, script: &str) {
        let bin = self.dir.path().join(format!("bin-{program}"));
        std::fs::create_dir(&bin).unwrap();
        for name in ["pg_dump", "pg_restore"] {
            symlink(self.pg_bin.join(name), bin.join(name)).unwrap();
        }
        let path = bin.join(program);
        std::fs::remove_file(&path).unwrap();
        let real = self.pg_bin.join(program);
        let dir = self.dir.path().display();
        let text = format!(
            "#!/bin/sh\nPATH=/usr/bin:/bin\nreal='{}'\ndir='{dir}'\n{script}\n",
            real.display()
        );
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
        self.pg_bin = bin;
    }
}

fn dump_command(config: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_factory-core"));
    command
        .args(["dump", "--config"])
        .arg(config)
        .env_remove(fc_core::kill::ENV);
    command
}

fn names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn mark(name: &str, events: usize, events_sha256: &str, content: &str) -> String {
    let sha256 = token_hash(content).replace("sha256:", "");
    serde_json::json!({
        "made_by": "factory-core dump",
        "file": name,
        "at_seq": events,
        "events": events,
        "events_sha256": events_sha256,
        "size": content.len(),
        "sha256": sha256,
    })
    .to_string()
}

/// The code, the output and the errors.
fn told(out: &Output) -> (Option<i32>, String, String) {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

/// The dump that a run which must have worked says it made.
fn made(out: &Output) -> PathBuf {
    let (code, stdout, stderr) = told(out);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    let (_, rest) = stdout.split_once(" into ").unwrap();
    PathBuf::from(rest.split_once(", ").unwrap().0)
}

/// The name of the new dump in the output of a run.
fn name_in(stdout: &str) -> String {
    let (_, rest) = stdout.split_once(" into ").unwrap();
    name_of(Path::new(rest.split_once(", ").unwrap().0))
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().to_owned()
}

fn both(dump: &str) -> [String; 2] {
    [dump.to_owned(), format!("{dump}.json")]
}

async fn connect(url: &str) -> Client {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

/// Restores `dump` into a new database beside `db`.
async fn restore(db: &TestDb, dump: &Path) -> TestDb {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("restored_{}", NEXT.fetch_add(1, Ordering::Relaxed));
    connect(&db.url)
        .await
        .batch_execute(&format!("create database {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", db.url.rsplit_once('/').unwrap().0);
    let out = Command::new(test_server().await.bin_dir().join("pg_restore"))
        .args(["--exit-on-error", "--single-transaction"])
        .arg(format!("--dbname={name}"))
        .arg(dump)
        .envs(client_env(&url).unwrap())
        .output()
        .unwrap();
    assert_eq!(told(&out), (Some(0), String::new(), String::new()));
    TestDb { name, url }
}

async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + HANG;
    while !done().await {
        assert!(Instant::now() < deadline, "no {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `pg_dump` is held in the middle of the events, with its locks taken, while the
/// core that runs takes a command, is killed, boots again and takes another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dump_does_not_hold_up_the_core_and_restores_to_the_log_as_it_was_at_its_start() {
    let mut rig = Rig::new().await;
    let mut h = Harness::on(test_db().await);
    // More than a pipe holds, also when it is compressed.
    let many: Vec<EventBody> = (0..4_000)
        .map(|n| enrolled(&format!("acme/{}", token_hash(&n.to_string()))))
        .collect();
    h.start(None).await;
    h.stop().await;
    h.db.append(&many).await;
    h.start(None).await;
    rig.db = TestDb {
        name: h.db.name.clone(),
        url: h.db.url.clone(),
    };
    rig.replace(
        "pg_dump",
        r#"mkfifo "$dir/pipe"
"$real" "$@" >"$dir/pipe" &
exec 3<"$dir/pipe"
while [ ! -e "$dir/go" ]; do sleep 0.05; done
cat <&3
wait $!"#,
    );
    let child = rig
        .command(&rig.dumps(), 2)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let client = connect(&rig.db.url).await;
    until("pg_dump that writes the events", async || {
        let sql = "select count(*) from pg_stat_activity a join pg_locks l using (pid)
                   where a.application_name = 'pg_dump' and l.relation = 'events'::regclass
                     and l.mode = 'AccessShareLock' and a.query like 'COPY public.events%'
                     and a.wait_event = 'ClientWrite' and a.datname = current_database()";
        client.query_one(sql, &[]).await.unwrap().get::<_, i64>(0) > 0
    })
    .await;

    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    h.stop().await;
    h.start(None).await;
    h.cli(&["repo", "add", "acme/late", "--integration-branch", "main"])
        .await
        .unwrap();
    let password = rig.db.url.split_once("postgres:").unwrap().1;
    let password = password.split_once('@').unwrap().0;
    let with_password: Vec<String> = std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| std::fs::read(entry.unwrap().path().join("cmdline")).ok())
        .map(|arguments| String::from_utf8_lossy(&arguments).replace('\0', " "))
        .filter(|arguments| arguments.contains(password))
        .collect();
    let half = rig.names();
    std::fs::write(rig.dir.path().join("go"), "").unwrap();
    let out = child.wait_with_output().unwrap();
    let dump = made(&out);

    assert_eq!(with_password, Vec::<String>::new());
    let name = name_of(&dump);
    assert_eq!(half, BTreeSet::from([format!("{name}.partial")]));
    assert_eq!(rig.names(), BTreeSet::from(both(&name)));
    let beside = std::fs::read_to_string(rig.dumps().join(format!("{name}.json"))).unwrap();
    assert!(!beside.contains(password) && !name.contains(password));
    let mode = std::fs::metadata(&dump).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let beside: serde_json::Value = serde_json::from_str(&beside).unwrap();
    let at_seq = beside["at_seq"].as_u64().unwrap();
    let all = h.events().await;
    let up_to: Vec<_> = all.iter().filter(|e| e.seq <= at_seq).cloned().collect();
    assert!(at_seq > 4_000 && all.len() > up_to.len() + 2, "{at_seq}");
    let db = restore(&rig.db, &dump).await;
    let mut restored = db.store().await;
    restored.migrate().await.unwrap();
    assert_eq!(restored.load_events().await.unwrap(), up_to);
    assert_eq!(restored.load_state().await.unwrap().last_seq, at_seq);
    let client = connect(&db.url).await;
    let refused = client.execute("delete from events", &[]).await;
    assert_eq!(
        refused.unwrap_err().as_db_error().unwrap().message(),
        "events is append-only: rows are never updated or deleted"
    );
}

/// Also the order: the mark is there before the dump has its name, and it goes
/// after its dump.
#[tokio::test]
async fn a_dump_removes_the_oldest_ones_that_it_contains_over_the_number_that_stays() {
    let rig = Rig::with_a_log().await;
    let (oldest, older, old) = (rig.place(1).await, rig.place(2).await, rig.place(3).await);
    let watch = Inotify::init(InitFlags::IN_NONBLOCK).unwrap();
    let kinds = AddWatchFlags::from_iter([
        AddWatchFlags::IN_CREATE,
        AddWatchFlags::IN_MOVED_TO,
        AddWatchFlags::IN_DELETE,
    ]);
    watch.add_watch(&rig.dumps(), kinds).unwrap();

    let out = rig.dump(2);

    let new = made(&out);
    let size = std::fs::metadata(&new).unwrap().len();
    assert_eq!(
        told(&out).1,
        format!(
            "dumped the events up to 5 into {}, {size} bytes\nremoved {older}\nremoved {oldest}\n",
            new.display()
        )
    );
    let new = name_of(&new);
    let stay = both(&old).into_iter().chain(both(&new));
    assert_eq!(rig.names(), stay.collect());
    let seen = watch.read_events().unwrap().into_iter();
    let seen: Vec<_> = seen
        .map(|e| (e.mask, e.name.unwrap().into_string().unwrap()))
        .collect();
    let [older, older_mark] = both(&older);
    let [oldest, oldest_mark] = both(&oldest);
    let [new, new_mark] = both(&new);
    assert_eq!(
        seen,
        [
            (AddWatchFlags::IN_CREATE, format!("{new}.partial")),
            (AddWatchFlags::IN_CREATE, new_mark),
            (AddWatchFlags::IN_MOVED_TO, new),
            (AddWatchFlags::IN_DELETE, older),
            (AddWatchFlags::IN_DELETE, older_mark),
            (AddWatchFlags::IN_DELETE, oldest),
            (AddWatchFlags::IN_DELETE, oldest_mark),
        ]
    );
}

/// Each of these would be the oldest dump if it counted.
#[tokio::test]
async fn what_the_command_cannot_prove_to_be_its_own_stays_and_is_named() {
    let rig = Rig::with_a_log().await;
    let dumps = rig.dumps();
    let outside = rig.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let write = |name: &str, content: &str| std::fs::write(dumps.join(name), content).unwrap();
    let named = |what: &str| format!("factory-000000000001-{what}.dump");
    let first = rig.hash_of_the_first(1).await;
    let mark = |name: &str| mark(name, 1, &first, "x");

    write("notes.dump", "x");
    rig.mark("notes.dump", &mark("notes.dump"));
    write("factory-notes.txt", "x");
    write(&named("no-mark"), "x");
    write(&named("no-json"), "x");
    rig.mark(&named("no-json"), "x");
    write(&named("other-maker"), "x");
    let by_other = mark(&named("other-maker")).replace("factory-core dump", "me");
    rig.mark(&named("other-maker"), &by_other);
    write(&named("old-version"), "x");
    let without = mark(&named("old-version")).replace("events_sha256", "log");
    rig.mark(&named("old-version"), &without);
    write(&named("a-copy"), "x");
    rig.mark(&named("a-copy"), &mark(&named("the-first")));
    write(&named("other-log"), "x");
    let other = mark(&named("other-log")).replace(&first, &rig.hash_of_the_first(2).await);
    rig.mark(&named("other-log"), &other);
    write(&named("other-seq"), "x");
    let other = mark(&named("other-seq")).replace("\"at_seq\":1", "\"at_seq\":2");
    rig.mark(&named("other-seq"), &other);
    write(&named("changed"), "y");
    rig.mark(&named("changed"), &mark(&named("changed")));
    write(&format!("{}.partial", named("half")), "x");
    rig.mark(&named("gone"), &mark(&named("gone")));
    std::fs::write(outside.join("file"), "x").unwrap();
    symlink(outside.join("file"), dumps.join(named("a-link"))).unwrap();
    rig.mark(&named("a-link"), &mark(&named("a-link")));
    write(&named("linked-mark"), "x");
    std::fs::write(outside.join("mark"), mark(&named("linked-mark"))).unwrap();
    let beside = dumps.join(format!("{}.json", named("linked-mark")));
    symlink(outside.join("mark"), beside).unwrap();
    std::fs::create_dir(dumps.join(named("a-folder"))).unwrap();
    rig.mark(&named("a-folder"), &mark(&named("a-folder")));
    let foreign = rig.names();
    let (older, old) = (rig.place(2).await, rig.place(3).await);

    let out = rig.dump(2);

    let new = name_of(&made(&out));
    let stay = foreign.into_iter().chain(both(&old)).chain(both(&new));
    assert_eq!(rig.names(), stay.collect());
    let told = told(&out).1;
    let told = told.lines().filter(|line| !line.starts_with("dumped "));
    let told: BTreeSet<String> = told.map(String::from).collect();
    let left = [
        "no-mark.dump",
        "no-json.dump",
        "other-maker.dump",
        "old-version.dump",
        "a-copy.dump",
        "other-seq.dump",
        "changed.dump",
        "half.dump.partial",
        "gone.dump.json",
        "a-link.dump",
        "linked-mark.dump",
        "a-folder.dump",
    ];
    let left = left.map(|what| {
        format!(
            "left for you to remove, if no other dump runs: factory-000000000001-{what} is not a \
             dump with a mark that fits it. A run that was killed leaves such a file"
        )
    });
    let kept = format!(
        "kept, and not counted: {} has events that this log does not have",
        named("other-log")
    );
    let expected = left.into_iter().chain([kept, format!("removed {older}")]);
    assert_eq!(told, expected.collect());
    assert_eq!(names(&outside), ["file", "mark"].map(String::from).into());
}

/// The dump at 5 is the only copy of the last two events of the first log. The
/// restored log gets longer than that and has other events there.
#[tokio::test]
async fn a_dump_with_events_that_a_restore_lost_stays_for_good() {
    let mut rig = Rig::new().await;
    rig.db
        .append(&[boot("a"), enrolled("acme/a2"), enrolled("acme/a3")])
        .await;
    let at_3 = rig.dump_at(2, 1).await;
    rig.db
        .append(&[enrolled("acme/a4"), enrolled("acme/a5")])
        .await;
    let at_5 = rig.dump_at(2, 2).await;
    rig.db = restore(&rig.db, &rig.dumps().join(&at_3)).await;

    // Before the restored core has booted, then twice after it.
    let restored = rig.dump_at(2, 3).await;
    assert_eq!(
        rig.names(),
        [&at_3, &at_5, &restored]
            .into_iter()
            .flat_map(|d| both(d))
            .collect()
    );
    rig.db
        .append(&[boot("b"), enrolled("acme/b5"), enrolled("acme/b6")])
        .await;
    let at_6 = rig.dump_at(2, 4).await;
    rig.db.append(&[enrolled("acme/b7")]).await;
    let at_7 = rig.dump_at(2, 5).await;

    assert_eq!(
        rig.names(),
        [&at_5, &at_6, &at_7]
            .into_iter()
            .flat_map(|d| both(d))
            .collect()
    );
}

#[tokio::test]
async fn a_clock_that_went_back_costs_no_newer_dump() {
    let rig = Rig::with_a_log().await;
    let late = rig.dump_at(2, 9).await;
    let early = rig.dump_at(2, 1).await;
    assert_eq!(
        rig.names(),
        [&late, &early].into_iter().flat_map(|d| both(d)).collect()
    );

    let newest = rig.dump_at(2, 5).await;

    assert_eq!(
        rig.names(),
        [&late, &newest].into_iter().flat_map(|d| both(d)).collect()
    );
    let again = rig.dump_in_process(2, 5).await;
    assert_eq!(
        again.unwrap_err().to_string(),
        format!(
            "{} has a dump of this second, {newest}: run it again",
            rig.dumps().display()
        )
    );
}

#[tokio::test]
async fn a_log_with_a_hole_is_dumped_and_removes_nothing() {
    let rig = Rig::with_a_log().await;
    for events in [1, 2, 3] {
        rig.place(events).await;
    }
    let before = rig.names();
    let client = connect(&rig.db.url).await;
    client
        .batch_execute(
            "alter table events disable trigger user; delete from events where seq = 4; \
             alter table events enable trigger user",
        )
        .await
        .unwrap();

    let out = rig.dump(2);

    let (code, said, error) = told(&out);
    assert_eq!(
        (code, error.as_str()),
        (
            Some(1),
            "factory-core: the log has a hole: it ends at 5 and has 4 events. The dump stays, and \
             nothing is removed\n"
        )
    );
    let new = name_in(&said);
    assert_eq!(rig.names(), before.into_iter().chain(both(&new)).collect());
}

/// Somebody changed the schema by hand, and the core goes on with it.
#[tokio::test]
async fn a_dump_that_a_restore_would_refuse_is_made_and_named_and_removes_nothing() {
    let changed = "of the schema that every core makes, this is missing or changed: trigger CREATE \
                   TRIGGER events_no_truncate BEFORE TRUNCATE ON events FOR EACH STATEMENT EXECUTE \
                   FUNCTION events_are_append_only()";
    let newer = "the database has schema 9, and this version knows schema 1 at most: run the \
                 version that made it, or a newer one";
    let disable = "alter table events disable trigger events_no_truncate";
    let hole = "alter table events disable trigger user; delete from events where seq = 4; \
                alter table events enable trigger events_no_update_or_delete";
    let has_a_hole = "the log has a hole: it ends at 5 and has 4 events. ";
    for (change, before, why) in [
        (disable, "", changed),
        ("insert into schema_migrations values (9)", "", newer),
        (hole, has_a_hole, changed),
    ] {
        let rig = Rig::with_a_log().await;
        for events in [1, 2, 3] {
            rig.place(events).await;
        }
        let there = rig.names();
        let client = connect(&rig.db.url).await;
        client.batch_execute(change).await.unwrap();

        let (code, said, error) = told(&rig.dump(2));

        let expected = format!(
            "factory-core: {before}the schema does not pass the check that `factory-core restore` \
             makes, and that command can refuse this dump: {why}. Repair the database and dump it \
             again. The dump stays, and nothing is removed\n"
        );
        assert_eq!((code, error), (Some(1), expected));
        let new = name_in(&said);
        assert_eq!(rig.names(), there.into_iter().chain(both(&new)).collect());
    }
}

/// `pg_dump` starts late, and still sees only what the mark says.
#[tokio::test]
async fn a_dump_holds_the_events_of_its_mark_and_none_that_came_later() {
    let mut rig = Rig::with_a_log().await;
    rig.replace(
        "pg_dump",
        r#"touch "$dir/began"
while [ ! -e "$dir/go" ]; do sleep 0.05; done
exec "$real" "$@""#,
    );
    rig.replace(
        "pg_restore",
        r#"touch "$dir/reads"
while [ ! -e "$dir/read-on" ]; do sleep 0.05; done
exec "$real" "$@""#,
    );
    let child = rig.spawn();
    until("start of pg_dump", async || {
        rig.dir.path().join("began").exists()
    })
    .await;
    rig.db.append(&[enrolled("acme/late")]).await;
    std::fs::write(rig.dir.path().join("go"), "").unwrap();
    let reads = rig.dir.path().join("reads");
    until("start of pg_restore", async || reads.exists()).await;
    // An open view would keep Postgres from cleaning up while the dump is read.
    let client = connect(&rig.db.url).await;
    until("end of the view", async || {
        let open = "select count(*) from pg_stat_activity
                    where datname = current_database() and state = 'idle in transaction'";
        let open = client.query_one(open, &[]).await.unwrap();
        open.get::<_, i64>(0) == 0
    })
    .await;
    std::fs::write(rig.dir.path().join("read-on"), "").unwrap();
    let dump = made(&child.wait_with_output().unwrap());

    let restored = restore(&rig.db, &dump).await;
    let events = async |db: &TestDb| db.store().await.load_events().await.unwrap().len();
    assert_eq!((events(&rig.db).await, events(&restored).await), (6, 5));
}

#[tokio::test]
async fn a_program_of_postgres_gets_the_database_in_its_environment_and_nothing_else() {
    let mut rig = Rig::with_a_log().await;
    rig.replace("pg_dump", r#"env >"$dir/env"; exec "$real" "$@""#);
    let out = rig
        .command(&rig.dumps(), 2)
        .env("FC_SECRET", "x")
        .output()
        .unwrap();
    made(&out);

    let env = std::fs::read_to_string(rig.dir.path().join("env")).unwrap();
    let names: BTreeSet<&str> = env
        .lines()
        .map(|line| line.split_once('=').unwrap().0)
        .collect();
    // The last four are of the shell that runs the script.
    let expected = [
        "LC_ALL",
        "PGDATABASE",
        "PGHOST",
        "PGPASSWORD",
        "PGPORT",
        "PGSSLMODE",
        "PGUSER",
        "OLDPWD",
        "PATH",
        "PWD",
        "_",
    ];
    let unexpected: Vec<_> = names
        .iter()
        .filter(|name| !expected.contains(name))
        .collect();
    assert_eq!(unexpected, Vec::<&&str>::new());
    assert!(
        names.is_superset(&BTreeSet::from_iter(expected[..7].iter().copied())),
        "{names:?}"
    );
}

#[tokio::test]
async fn a_signal_ends_pg_dump_too_and_takes_the_half_dump_away() {
    for signal in ["TERM", "INT", "HUP"] {
        let mut rig = Rig::with_a_log().await;
        rig.replace(
            "pg_dump",
            r#"echo half; echo $$ >"$dir/new"; mv "$dir/new" "$dir/pid"; exec sleep 600"#,
        );
        let child = rig.spawn();
        let pid = rig.dir.path().join("pid");
        until("start of pg_dump", async || pid.exists()).await;
        assert_eq!(rig.names().len(), 1);

        let sent = Command::new("kill")
            .args(["-s", signal, &child.id().to_string()])
            .status();
        assert!(sent.unwrap().success());
        let out = child.wait_with_output().unwrap();

        let error = "factory-core: a signal ended the dump\n".to_owned();
        assert_eq!(told(&out), (Some(1), String::new(), error));
        assert_eq!(rig.names(), BTreeSet::new());
        let pid = std::fs::read_to_string(pid).unwrap();
        let runs = Path::new("/proc").join(pid.trim()).join("exe");
        until("end of pg_dump", async || {
            std::fs::read_link(&runs).is_err()
        })
        .await;
    }
}

#[tokio::test]
async fn a_dump_that_fails_or_does_not_read_leaves_the_folder_as_it_was() {
    let cases = [
        (
            "pg_dump",
            "echo half; echo 'no space' >&2; exit 1",
            "factory-core: pg_dump failed, exit status: 1: no space\n",
        ),
        (
            "pg_dump",
            r#""$real" "$@" | head -c 3000"#,
            "factory-core: pg_restore, which reads the dump, failed, exit status: 1: \
             pg_restore: error: could not read from input file: end of file\n",
        ),
        (
            "pg_dump",
            "",
            "factory-core: pg_restore, which reads the dump, failed, exit status: 1: \
             pg_restore: error: input file is too short (read 0, expected 5)\n",
        ),
        (
            "pg_dump",
            r#"exec "$real" "$@" --schema-only"#,
            "factory-core: the new dump has 0 events, and the log has 5\n",
        ),
        (
            "pg_dump",
            r#"exec "$real" "$@" --exclude-table=events"#,
            "factory-core: the new dump has 0 events, and the log has 5\n",
        ),
        (
            "pg_restore",
            "exit 3",
            "factory-core: pg_restore, which reads the dump, failed, exit status: 3: \n",
        ),
    ];
    for (program, script, error) in cases {
        let mut rig = Rig::with_a_log().await;
        rig.replace(program, script);
        for events in [1, 2, 3] {
            rig.place(events).await;
        }
        let before = rig.names();

        let out = rig.dump(2);

        assert_eq!(told(&out), (Some(1), String::new(), error.into()));
        assert_eq!(rig.names(), before, "{script}");
    }
}

/// The name of the dump gets taken while `pg_restore` reads, so the end fails with
/// the mark already written.
#[tokio::test]
async fn a_dump_that_fails_at_its_very_end_leaves_no_mark_behind() {
    let mut rig = Rig::with_a_log().await;
    rig.replace(
        "pg_restore",
        r#"for half in "$dir"/dumps/*.partial; do mkdir "${half%.partial}"; done
exec "$real" "$@""#,
    );

    let out = rig.dump(2);

    let error = "factory-core: Is a directory (os error 21)\n".to_owned();
    assert_eq!(told(&out), (Some(1), String::new(), error));
    let left: Vec<_> = rig.names().into_iter().collect();
    assert!(
        matches!(left.as_slice(), [taken] if is_dump(taken)),
        "{left:?}"
    );
}

#[tokio::test]
async fn a_dump_that_cannot_begin_says_why_and_writes_nothing() {
    let rig = Rig::with_a_log().await;
    let refused = |mut command: Command| {
        let (code, stdout, stderr) = told(&command.output().unwrap());
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        stderr
    };
    let root = rig.dir.path();
    symlink(root, root.join("link")).unwrap();
    symlink(rig.dumps(), root.join("dumps-link")).unwrap();
    for path in ["dumps-link", "dumps-link/", "link/dumps"] {
        let path = root.join(path);
        assert_eq!(
            refused(rig.command(&path, 2)),
            format!(
                "factory-core: the folder of the dumps, {}, does not open (no part may be a link): \
                 Too many levels of symbolic links (os error 40)\n",
                path.display()
            )
        );
    }
    assert_eq!(
        refused(rig.command(Path::new("dumps"), 2)),
        "factory-core: backup.dir and backup.pg_bin must be absolute paths\n"
    );
    assert_eq!(
        refused(rig.command(&rig.dumps(), 1)),
        "factory-core: backup.keep must be at least 2: a new dump can be of a damaged store\n"
    );
    assert_eq!(
        refused(dump_command(Path::new("/nonexistent/core.toml"))),
        "factory-core: reading /nonexistent/core.toml: No such file or directory (os error 2)\n"
    );
    let held = rig.db.store().await;
    assert!(held.lock_for_dump().await.unwrap());
    assert_eq!(
        refused(rig.command(&rig.dumps(), 2)),
        "factory-core: another dump of this database runs\n"
    );
    drop(held);
    assert_eq!(rig.names(), BTreeSet::new());

    let mut rig = Rig::new().await;
    assert_eq!(
        refused(rig.command(&rig.dumps(), 2)),
        "factory-core: the log is empty, so there is nothing to dump\n"
    );
    rig.pg_bin = PathBuf::from("bin");
    assert_eq!(
        refused(rig.command(&rig.dumps(), 2)),
        "factory-core: backup.dir and backup.pg_bin must be absolute paths\n"
    );
    assert_eq!(rig.names(), BTreeSet::new());
}

/// Numbers from a seed, the same in every run (xorshift64).
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn pick<'t, T>(&mut self, from: &'t [T]) -> &'t T {
        from.iter().cycle().nth(self.below(from.len())).unwrap()
    }
}

fn is_dump(name: &str) -> bool {
    Path::new(name).extension() == Some("dump".as_ref())
}

/// Records, boots, restores into another database, work on any of them, a clock
/// that goes both ways and lost events, in any order.
///
/// Returns how many dumps went, how often one of another log was beside the new
/// one, and how many logs had a hole.
async fn walk(seed: u64) -> [usize; 3] {
    let mut dice = Dice(seed);
    let mut rig = Rig::with_a_log().await;
    let mut others = Vec::new();
    // What each dump that ever was complete holds.
    let mut made: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
    let mut ever = BTreeSet::new();
    let (mut removed, mut diverged, mut holes) = (0, 0, 0);
    for step in 0..40 {
        match dice.below(16) {
            0..4 => {
                let events = 1 + dice.below(3);
                let repo = |n| enrolled(&format!("acme/s{step}-{n}"));
                rig.db
                    .append(&(0..events).map(repo).collect::<Vec<_>>())
                    .await;
            }
            4 => rig.db.append(&[boot(&format!("boot-{step}"))]).await,
            5..8 => {
                let there: Vec<_> = made.keys().filter(|d| rig.names().contains(*d)).collect();
                if !there.is_empty() {
                    let dump = rig.dumps().join(dice.pick(&there));
                    let db = restore(&rig.db, &dump).await;
                    others.push(std::mem::replace(&mut rig.db, db));
                }
            }
            8 if !others.is_empty() => {
                let other = others.swap_remove(dice.below(others.len()));
                others.push(std::mem::replace(&mut rig.db, other));
            }
            9 if dice.below(3) == 0 => {
                let lost = 1 + dice.below(rig.log().await.len());
                let deletion = format!(
                    "alter table events disable trigger user; delete from events where seq = {lost}; \
                     alter table events enable trigger user"
                );
                connect(&rig.db.url)
                    .await
                    .batch_execute(&deletion)
                    .await
                    .unwrap();
            }
            _ => {
                let before = rig.names();
                let log = rig.log().await;
                let second = i64::try_from(dice.below(50)).unwrap();
                let done = rig.dump_in_process(2, second).await;
                let after = rig.names();
                let gone: Vec<_> = before.difference(&after).collect();
                if let Err(error) = done {
                    let error = error.to_string();
                    assert!(gone.is_empty(), "seed {seed}, step {step}: {gone:?}");
                    if error.contains("dump of this second") {
                        assert_eq!(before, after);
                        continue;
                    }
                    assert!(error.contains("has a hole"), "{error}");
                    holes += 1;
                }
                let new = after.difference(&before).find(|name| is_dump(name));
                for name in gone.iter().filter(|name| is_dump(name)) {
                    assert!(
                        made.get(*name).is_some_and(|dump| log.starts_with(dump)),
                        "seed {seed}, step {step}: {name}"
                    );
                    removed += 1;
                }
                ever.extend(log.iter().cloned());
                made.insert(new.unwrap().clone(), log);
                let there = made.iter().filter(|(name, _)| after.contains(*name));
                let there: Vec<_> = there.map(|(_, events)| events).collect();
                diverged += usize::from(
                    !there
                        .iter()
                        .all(|a| there.iter().all(|b| a.starts_with(b) || b.starts_with(a))),
                );
                let held: BTreeSet<_> = there.into_iter().flatten().cloned().collect();
                assert!(
                    held == ever,
                    "seed {seed}, step {step}: an event is in no dump"
                );
                assert_eq!(after.len() % 2, 0, "each dump has its mark: {after:?}");
            }
        }
    }
    [removed, diverged, holes]
}

#[tokio::test(flavor = "multi_thread")]
async fn no_order_of_dumps_restores_and_losses_costs_an_event_that_a_dump_held() {
    let from = std::env::var("FC_WALK_SEED").map_or(1, |seed| seed.parse().unwrap());
    // At the same time: each has its own database, and mostly waits for other processes.
    let mut walks: JoinSet<_> = (from..from + 3).map(walk).collect();
    let mut all = [0; 3];
    while let Some(seen) = walks.join_next().await {
        all.iter_mut()
            .zip(seen.unwrap())
            .for_each(|(all, seen)| *all += seen);
    }
    assert!(
        all.iter().all(|seen| *seen > 0),
        "these seeds show too little: {all:?}"
    );
}
