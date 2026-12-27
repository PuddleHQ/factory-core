//! `factory-core restore` (flow 8 §9, F8-J20). Every test has a server of its
//! own, because it looks at all databases of the server.

use super::*;
use fc_domain::State;
use fc_domain::state::STATE_VERSION;
use fc_store::Store;
use fc_testkit::{Cut, Lost, TestServer, check_projection};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_postgres::config::Host;

const TEMPORARY: &str = "new_restoring_";
/// Waits in the program until the test has it go on.
const HELD: &str = r#"case "$*" in *--dbname*) touch "$dir/began"
while [ ! -e "$dir/go" ]; do [ -d "$dir" ] || exit 1; sleep 0.05; done;; esac
exec "$real" "$@""#;

/// A server with a database of 5 events, and a dump of it.
struct Site {
    server: TestServer,
    rig: Rig,
    dump: PathBuf,
}

impl Site {
    async fn new() -> Self {
        let server = TestServer::start().await;
        let dir = temp_dir();
        std::fs::create_dir(dir.path().join("dumps")).unwrap();
        let rig = Rig {
            db: server.db().await,
            dir,
            pg_bin: server.bin_dir(),
        };
        rig.db.append(&[boot("a")]).await;
        let repos = ["acme/a2", "acme/a3", "acme/a4", "acme/a5"].map(enrolled);
        rig.db.append(&repos).await;
        let dump = rig.dumps().join(rig.dump_at(2, 1).await);
        Self { server, rig, dump }
    }

    fn command(&self, dump: &Path, into: &str) -> Command {
        self.rig.command(&self.rig.dumps(), 2);
        let mut command = Command::new(env!("CARGO_BIN_EXE_factory-core"));
        command.args(["restore", "--into", into, "--config"]);
        command.arg(self.rig.dir.path().join("core.toml"));
        command.arg("--dump").arg(dump);
        command.env_remove(fc_core::kill::ENV);
        command
    }

    async fn restore(&self, dump: &Path, into: &str) -> (Option<i32>, String, String) {
        self.nobody_is_on_it().await;
        self.restore_beside(dump, into)
    }

    /// While somebody is on the server.
    fn restore_beside(&self, dump: &Path, into: &str) -> (Option<i32>, String, String) {
        told(&self.command(dump, into).output().unwrap())
    }

    /// The session of a client that has gone can last a moment, and a restore
    /// names who is on the old database.
    async fn nobody_is_on_it(&self) {
        let client = connect(&self.url_of("template1")).await;
        let others = "select count(*) from pg_stat_activity
                      where backend_type = 'client backend' and pid <> pg_backend_pid()";
        let alone = async || {
            client
                .query_one(others, &[])
                .await
                .unwrap()
                .get::<_, i64>(0)
                == 0
        };
        until("end of the other sessions", alone).await;
    }

    /// Starts it, and returns once the temporary database is there and empty.
    async fn spawn_held(&mut self) -> Child {
        self.nobody_is_on_it().await;
        self.rig.replace("pg_restore", HELD);
        let mut command = self.command(&self.dump, "new");
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = command.spawn().unwrap();
        let began = self.rig.dir.path().join("began");
        until("start of pg_restore", async || began.exists()).await;
        child
    }

    fn backup(&self) -> Backup {
        Backup {
            dir: self.rig.dumps(),
            pg_bin: self.rig.pg_bin.clone(),
            keep: 2,
        }
    }

    fn go_on(&self) {
        std::fs::write(self.rig.dir.path().join("go"), "").unwrap();
    }

    fn url_of(&self, database: &str) -> String {
        let (server, _) = self.rig.db.url.rsplit_once('/').unwrap();
        format!("{server}/{database}")
    }

    /// The databases of the server, without the ones that it came with.
    async fn databases(&self) -> Vec<String> {
        let client = connect(&self.url_of("postgres")).await;
        let sql = "select datname::text from pg_database
                   where datname not in ('postgres', 'template0', 'template1') order by 1";
        let rows = client.query(sql, &[]).await.unwrap();
        rows.iter().map(|row| row.get(0)).collect()
    }

    async fn sql(&self, database: &str, sql: &str) {
        let client = connect(&self.url_of(database)).await;
        client.batch_execute(sql).await.unwrap();
    }

    /// The folder of the server's socket.
    fn socket(&self) -> String {
        let config: tokio_postgres::Config = self.rig.db.url.parse().unwrap();
        let [Host::Unix(socket)] = config.get_hosts() else {
            unreachable!("a test server listens on a socket");
        };
        socket.display().to_string()
    }

    /// Postgres can notice only later that the connection of the last round broke,
    /// and its locks stand until then.
    async fn no_lock_is_left(&self) {
        let client = connect(&self.url_of("postgres")).await;
        let locks = "select count(*) from pg_locks where locktype = 'advisory'";
        let free = async || client.query_one(locks, &[]).await.unwrap().get::<_, i64>(0) == 0;
        until("end of the last round", free).await;
    }

    /// The database is whole, and no core boots on it.
    async fn assert_restored(&self, database: &str, events: &[Vec<u8>]) {
        let url = self.url_of(database);
        let restored = Rig {
            db: TestDb {
                name: database.into(),
                url: url.clone(),
            },
            dir: temp_dir(),
            pg_bin: PathBuf::new(),
        };
        assert_eq!(restored.log().await, events);
        let mut store = Store::connect(&url).await.unwrap();
        let state = store.rebuild().await.unwrap();
        let snapshot = store.snapshot().await.unwrap();
        let events = snapshot.load_events_to(u64::MAX).await.unwrap();
        let stored = snapshot.load_projection().await.unwrap();
        check_projection(stored, &events, &state).unwrap();
        drop(snapshot);
        let refused = store.migrate().await.unwrap_err().to_string();
        assert!(refused.starts_with("this database was restored from factory-"));
    }
}

/// Without the time in the temporary name.
fn without_time(text: &str) -> String {
    let (before, after) = text.split_once(TEMPORARY).unwrap();
    format!("{before}{TEMPORARY}<time>{}", after.get(16..).unwrap())
}

#[tokio::test]
async fn a_dump_is_restored_into_a_new_database_that_no_core_boots_on() {
    let mut site = Site::new().await;
    let script = r#"echo "$*" >>"$dir/arguments"; exec "$real" "$@""#;
    site.rig.replace("pg_restore", script);
    let log = site.rig.log().await;
    let old = site.rig.db.name.clone();

    let (code, said, error) = site.restore(&site.dump, "new").await;

    let dump = name_of(&site.dump);
    assert_eq!(
        (code, said, error),
        (
            Some(0),
            format!(
                "restored the events up to 5 from {dump} into the new database new\n\
                 No core boots on new yet: the boot that a restore needs does not exist. Until it \
                 does, only look at it, and check it with `fc-dev replay-check --url-file <a file \
                 with its URL>`\n\
                 All of it belongs to the user of `database_url`. A right that the dump gave to \
                 another user is not restored\n\
                 the database {old} is as it was\n"
            ),
            String::new()
        )
    );
    assert_eq!(site.databases().await, [old.as_str(), "new"]);
    site.assert_restored("new", &log).await;
    assert_eq!(site.rig.log().await, log);
    // Everybody on the machine can read them.
    let arguments = std::fs::read_to_string(site.rig.dir.path().join("arguments")).unwrap();
    assert_eq!(
        without_time(&arguments),
        "--file=-\n--no-owner --no-privileges --no-password --exit-on-error --single-transaction \
         --dbname=new_restoring_<time>\n"
    );

    site.rig.db.url = site.url_of("new");
    site.rig.command(&site.rig.dumps(), 2);
    let config = site.rig.dir.path().join("core.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let tls = format!(
        "tls_dir = \"{}\"",
        site.rig.dir.path().join("tls").display()
    );
    std::fs::write(&config, text.replace("tls_dir = \"/tls\"", &tls)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_factory-core"))
        .args(["run", "--config"])
        .arg(&config)
        .env_remove(fc_core::kill::ENV)
        .output()
        .unwrap();
    let error = format!(
        "factory-core: this database was restored from {dump}, up to event 5, and no core boots on \
         it: it would go on as if nothing had been lost. The boot that a restore needs does not \
         exist yet. Until it does, a person can only look at the database and check it with \
         `fc-dev replay-check --url-file <a file with its URL>`. Nothing in it has changed\n"
    );
    assert_eq!(told(&run), (Some(1), String::new(), error));
    site.assert_restored("new", &log).await;

    // A dump of it is one like any other.
    let again = site.rig.dumps().join(site.rig.dump_at(2, 9).await);
    let (code, _, error) = site.restore(&again, "newer").await;
    assert_eq!((code, error.as_str()), (Some(0), ""));
    site.assert_restored("newer", &log).await;
}

#[tokio::test]
async fn a_name_that_is_taken_or_not_plain_is_refused_and_nothing_is_made() {
    let site = Site::new().await;
    let old = site.rig.db.name.clone();
    site.sql("postgres", "create database \"Factory\"").await;
    site.sql("Factory", "create table precious (n) as select 7")
        .await;
    let databases = site.databases().await;

    for (into, exists) in [
        ("factory", "Factory"),
        (&old, &old),
        ("postgres", "postgres"),
    ] {
        let error = format!(
            "factory-core: the database {exists} exists. A restore only makes a new one: give \
             another name\n"
        );
        assert_eq!(
            site.restore(&site.dump, into).await,
            (Some(1), String::new(), error)
        );
    }
    let long = "a".repeat(37);
    for into in [
        "Factory",
        "\"Factory\"",
        "fact%6fry",
        " factory",
        "factory ",
        "",
        "a;b",
        "é",
        &long,
        "new_restoring_20261226t031500z",
    ] {
        let error = "factory-core: the new database needs a plain name: a small letter first, then \
                     small letters, digits and _, at most 36 in all, and without _restoring_\n";
        assert_eq!(
            site.restore(&site.dump, into).await,
            (Some(1), String::new(), error.into()),
            "{into}"
        );
    }
    assert_eq!(site.databases().await, databases);
    let factory = connect(&site.url_of("Factory")).await;
    let row = factory.query_one("select n from precious", &[]).await;
    assert_eq!(row.unwrap().get::<_, i32>(0), 7);
    drop(factory);

    let (code, ..) = site.restore(&site.dump, &"a".repeat(36)).await;
    assert_eq!(code, Some(0));
}

#[tokio::test]
async fn a_restore_does_not_go_on_beside_the_core_of_the_old_database() {
    let mut site = Site::new().await;
    let old = site.rig.db.name.clone();
    let runs = Store::connect_as_core(&site.rig.db.url).await.unwrap();
    let (code, said, error) = site.restore_beside(&site.dump, "new");
    assert_eq!((code, said.as_str()), (Some(1), ""));
    let start =
        format!("factory-core: a core or another restore holds the database {old}, with process ");
    assert!(error.starts_with(&start), "{error}");
    let end = "Z. Stop it first: two cores on two databases would act on the same GitHub\n";
    assert!(error.ends_with(end), "{error}");
    // Also when only the core still has a connection.
    let close = format!("alter database {old} allow_connections false");
    site.sql("postgres", &close).await;
    assert_eq!(site.restore_beside(&site.dump, "new"), (code, said, error));
    drop(runs);
    let open = close.replace("false", "true");
    site.sql("postgres", &open).await;

    // The config names another database than the core that runs.
    site.sql("postgres", "create database other").await;
    let other = Store::connect_as_core(&site.url_of("other")).await.unwrap();
    let (code, said, error) = site.restore_beside(&site.dump, "new");
    assert_eq!((code, said.as_str()), (Some(1), ""));
    let start = "factory-core: a core or another restore holds the database other, with process ";
    assert!(error.starts_with(start), "{error}");
    drop(other);
    site.no_lock_is_left().await;
    site.sql("postgres", "drop database other").await;

    // A core that starts meanwhile waits.
    let url = site.rig.db.url.clone();
    let free = async || Store::connect_as_core(&url).await.is_ok();
    until("end of the core", free).await;
    let child = site.spawn_held().await;
    assert!(!free().await);
    site.go_on();
    let (code, ..) = told(&child.wait_with_output().unwrap());
    assert_eq!(code, Some(0));
    until("end of the restore", free).await;
}

/// As after a lost disk, on a machine that has none of the roles.
#[tokio::test]
async fn a_dump_of_another_machine_is_restored_under_the_name_that_was_lost() {
    let mut site = Site::new().await;
    let old = site.rig.db.name.clone();
    let ghost = "create role ghost; grant select on events to ghost;
                 alter table events owner to ghost";
    site.sql(&old, ghost).await;
    let dump = site.rig.dumps().join(site.rig.dump_at(2, 2).await);
    let log = site.rig.log().await;
    let machine = TestServer::start().await;
    let there = machine.db().await;
    let lost = there.url.replace(&there.name, "factory");
    site.server = machine;
    site.rig.db.url = lost;

    let (code, said, error) = site.restore(&dump, "factory").await;

    assert_eq!((code, error.as_str()), (Some(0), ""));
    let first = said.lines().next().unwrap();
    assert_eq!(
        first,
        "the database factory takes no connection (postgres: db error: FATAL: database \"factory\" \
         does not exist). If a core still runs for it, also on another machine, stop it: two cores \
         on two databases would act on the same GitHub"
    );
    assert!(!said.contains("is as it was"), "{said}");
    site.assert_restored("factory", &log).await;
}

#[tokio::test]
async fn a_dump_that_is_not_as_its_mark_says_is_refused_before_anything_is_made() {
    let site = Site::new().await;
    let databases = site.databases().await;
    let name = name_of(&site.dump);
    let content = std::fs::read(&site.dump).unwrap();
    let marked = std::fs::read_to_string(site.dump.with_extension("dump.json")).unwrap();
    let mut changed = content.clone();
    *changed.last_mut().unwrap() ^= 1;
    let short = content.split_last().unwrap().1.to_vec();
    let four = marked
        .replace("\"at_seq\": 5", "\"at_seq\": 4")
        .replace("\"events\": 5", "\"events\": 4")
        .replace("factory-000000000005", "factory-000000000004");
    let hole = marked.replace("\"events\": 5", "\"events\": 4");
    let no_mark = |name: &str| {
        format!(
            "<dump> has no mark that fits beside it, {name}.json, so nothing says that it is whole"
        )
    };
    let differs = "<dump> is not as its mark says: the size or the hash differs".to_owned();
    let renamed = name.replace("factory-000000000005", "factory-000000000004");

    for (name, content, mark, error) in [
        (&name, &changed, Some(&marked), differs.clone()),
        (&name, &short, Some(&marked), differs),
        (&name, &content, None, no_mark(&name)),
        (&renamed, &content, Some(&marked), no_mark(&renamed)),
        (
            &name,
            &content,
            Some(&hole),
            "the log in <dump> has a hole: it ends at 5 and has 4 events. Take another dump".into(),
        ),
        (
            &renamed,
            &content,
            Some(&four),
            "<dump> has 5 events, and its mark says 4".into(),
        ),
    ] {
        let dir = temp_dir();
        let dump = dir.path().join(name);
        std::fs::write(&dump, content).unwrap();
        if let Some(mark) = mark {
            std::fs::write(dir.path().join(format!("{name}.json")), mark).unwrap();
        }
        let error = error.replace("<dump>", &dump.display().to_string());
        assert_eq!(
            site.restore(&dump, "new").await,
            (Some(1), String::new(), format!("factory-core: {error}\n"))
        );
    }
    let dir = site.rig.dir.path();
    symlink(site.rig.dumps(), dir.join("link")).unwrap();
    symlink(&site.dump, dir.join("dump")).unwrap();
    let shown = dir.display();
    for (dump, error) in [
        (
            "link/x",
            format!(
                "the folder of the dump, {shown}/link, does not open (no part may be a link): Too many levels of symbolic links (os error 40)"
            ),
        ),
        ("dump", format!("{shown}/dump is no file that opens")),
        ("..", format!("{shown}/.. is no file")),
    ] {
        let error = format!("factory-core: {error}\n");
        assert_eq!(
            site.restore(&dir.join(dump), "new").await,
            (Some(1), String::new(), error)
        );
    }
    assert_eq!(site.databases().await, databases);
}

#[tokio::test]
async fn a_restore_that_fails_leaves_no_database_behind() {
    let mut site = Site::new().await;
    let databases = site.databases().await;
    let beside = site.dump.with_extension("dump.json");
    let marked = std::fs::read_to_string(&beside).unwrap();
    let (before, hash) = marked.split_once("\"events_sha256\": \"").unwrap();
    let hash = hash.get(64..).unwrap();
    let wrong = format!("{before}\"events_sha256\": \"{}{hash}", "0".repeat(64));
    std::fs::write(&beside, wrong).unwrap();
    let end = "Nothing is restored, and nothing is left behind\n";
    assert_eq!(
        site.restore(&site.dump, "new").await,
        (
            Some(1),
            String::new(),
            format!("factory-core: the restored events are not those that the mark names. {end}")
        )
    );
    assert_eq!(site.databases().await, databases);

    std::fs::write(&beside, marked).unwrap();
    site.rig.replace(
        "pg_restore",
        r#"case "$*" in *--dbname*) echo no >&2; exit 3;; esac; exec "$real" "$@""#,
    );
    assert_eq!(
        site.restore(&site.dump, "new").await,
        (
            Some(1),
            String::new(),
            format!("factory-core: pg_restore failed, exit status: 3: no. {end}")
        )
    );
    assert_eq!(site.databases().await, databases);

    site.rig.pg_bin = PathBuf::from("bin");
    assert_eq!(
        site.restore(&site.dump, "new").await.2,
        "factory-core: backup.pg_bin must be an absolute path\n"
    );
}

#[tokio::test]
async fn a_state_in_the_dump_that_the_events_do_not_give_is_not_restored() {
    let site = Site::new().await;
    let log = site.rig.log().await;
    let wrong = State {
        last_seq: 5,
        ..State::default()
    };
    let wrong = serde_json::to_string(&wrong).unwrap();
    let store = format!("insert into projection values ('state@{STATE_VERSION}', 5, '{wrong}')");
    site.sql(&site.rig.db.name, &store).await;
    let dump = site.rig.dumps().join(site.rig.dump_at(2, 2).await);

    let (code, said, error) = site.restore(&dump, "new").await;

    assert_eq!((code, error.as_str()), (Some(0), ""));
    assert_eq!(
        said.lines().next().unwrap(),
        "the dump had a state that its events do not give. The new database has the right one"
    );
    site.assert_restored("new", &log).await;
}

/// Somebody makes the wanted database while the restore runs.
#[tokio::test]
async fn a_name_that_is_taken_meanwhile_stays_with_its_database() {
    let mut site = Site::new().await;
    let old = site.rig.db.name.clone();
    let child = site.spawn_held().await;
    site.sql("postgres", "create database new").await;
    site.sql("new", "create table precious (n) as select 7")
        .await;
    site.go_on();

    let out = told(&child.wait_with_output().unwrap());

    let error = "factory-core: postgres: db error: ERROR: database \"new\" already exists. Nothing \
                 is restored, and nothing is left behind\n";
    assert_eq!(out, (Some(1), String::new(), error.into()));
    assert_eq!(site.databases().await, [old.as_str(), "new"]);
    let row = connect(&site.url_of("new")).await;
    let row = row.query_one("select n from precious", &[]).await;
    assert_eq!(row.unwrap().get::<_, i32>(0), 7);
}

#[tokio::test]
async fn a_database_that_cannot_be_dropped_or_is_not_its_own_stays_and_is_named() {
    let mut site = Site::new().await;
    let old = site.rig.db.name.clone();
    let child = site.spawn_held().await;
    let temporary = site.databases().await.pop().unwrap();
    assert!(temporary.starts_with(TEMPORARY), "{temporary}");
    let keep = format!("alter database {temporary} is_template true; create database new");
    for statement in keep.split("; ") {
        site.sql("postgres", statement).await;
    }
    site.go_on();
    let (code, said, error) = told(&child.wait_with_output().unwrap());
    assert_eq!((code, said.as_str()), (Some(1), ""));
    assert_eq!(
        error,
        format!(
            "factory-core: postgres: db error: ERROR: database \"new\" already exists. Nothing is \
             restored, and the database {temporary} is left: postgres: db error: ERROR: cannot drop \
             a template database. This drops it: drop database \"{temporary}\";\n"
        )
    );
    let left = [old.as_str(), "new", &temporary];
    assert_eq!(site.databases().await, left);

    // Another database has the temporary name when the restore gives up.
    let undo = format!("alter database {temporary} is_template false");
    site.sql("postgres", &undo).await;
    site.sql("postgres", &format!("drop database {temporary}"))
        .await;
    for flag in ["began", "go"] {
        std::fs::remove_file(site.rig.dir.path().join(flag)).unwrap();
    }
    site.sql("postgres", "drop database new").await;
    site.rig.pg_bin = site.server.bin_dir();
    std::fs::remove_dir_all(site.rig.dir.path().join("bin-pg_restore")).unwrap();
    let child = site.spawn_held().await;
    let temporary = site.databases().await.pop().unwrap();
    site.sql("postgres", &format!("drop database {temporary}"))
        .await;
    site.sql("postgres", &format!("create database {temporary}"))
        .await;
    site.sql("postgres", "create database new").await;
    site.go_on();
    let (code, ..) = told(&child.wait_with_output().unwrap());
    assert_eq!(code, Some(1));
    assert_eq!(site.databases().await, [old.as_str(), "new", &temporary]);
}

/// Killed while it restores, and killed between the mark and the rename.
#[tokio::test]
async fn a_restore_that_is_killed_leaves_nothing_under_the_name_and_the_next_one_says_what() {
    let mut site = Site::new().await;
    let old = site.rig.db.name.clone();
    let log = site.rig.log().await;
    let mut child = site.spawn_held().await;
    let first = site.databases().await.pop().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(site.databases().await, [old.as_str(), &first]);
    std::fs::remove_file(site.rig.dir.path().join("began")).unwrap();
    std::fs::remove_dir_all(site.rig.dir.path().join("bin-pg_restore")).unwrap();
    site.rig.pg_bin = site.server.bin_dir();
    a_later_second_than(&first).await;

    let mut child = site.spawn_held().await;
    let both = site.databases().await;
    let second = both
        .into_iter()
        .find(|name| name.starts_with(TEMPORARY) && *name != first);
    let second = second.unwrap();
    let holder = connect(&site.url_of("postgres")).await;
    // A rename waits for this, and nothing before it does.
    holder
        .batch_execute("begin; lock table pg_database in share mode")
        .await
        .unwrap();
    site.go_on();
    // A transaction sees the activity as it was at its first look.
    let watcher = connect(&site.url_of("postgres")).await;
    let waits = "select count(*) from pg_stat_activity
                 where query like 'alter database%' and wait_event_type = 'Lock'";
    until("rename", async || {
        watcher
            .query_one(waits, &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
            == 1
    })
    .await;
    child.kill().unwrap();
    child.wait().unwrap();
    // The waiting rename ends with its connection, once Postgres looks.
    let end = "select pg_terminate_backend(pid) from pg_stat_activity
               where query like 'alter database%'";
    watcher.query(end, &[]).await.unwrap();
    until("end of the rename", async || {
        watcher
            .query_one(waits, &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
            == 0
    })
    .await;
    holder.batch_execute("commit").await.unwrap();
    drop((holder, watcher));
    assert_eq!(site.databases().await, [old.as_str(), &first, &second]);
    site.assert_restored(&second, &log).await;

    site.rig.pg_bin = site.server.bin_dir();
    a_later_second_than(&second).await;
    // Of somebody else: what follows is no time.
    let others = ["my_restoring_2026", "my_restoring_of_the_year_2026"];
    for other in others {
        site.sql("postgres", &format!("create database {other}"))
            .await;
    }
    let (code, said, error) = site.restore(&site.dump, "new").await;
    assert_eq!((code, error.as_str()), (Some(0), ""));
    for other in others {
        site.sql("postgres", &format!("drop database {other}"))
            .await;
    }
    let left: Vec<&str> = said.lines().filter(|l| l.starts_with("left")).collect();
    let named = [&first, &second].map(|name| {
        format!(
            "left for you to drop, if no other restore runs: the database {name}. A restore that \
             was killed leaves such a one. This does it: drop database \"{name}\";"
        )
    });
    assert_eq!(left, named);
    assert_eq!(
        site.databases().await,
        [old.as_str(), "new", &first, &second]
    );
    site.assert_restored("new", &log).await;
}

/// The temporary name has the second in it.
async fn a_later_second_than(temporary: &str) {
    until("another second", async || {
        let now = Command::new("date")
            .args(["-u", "+%Y%m%dt%H%M%Sz"])
            .output();
        let now = String::from_utf8(now.unwrap().stdout).unwrap();
        !temporary.ends_with(now.trim())
    })
    .await;
}

#[tokio::test]
async fn a_signal_ends_a_restore_and_takes_its_database_away() {
    let mut site = Site::new().await;
    let databases = site.databases().await;
    let child = site.spawn_held().await;
    assert_eq!(site.databases().await.len(), databases.len() + 1);

    let sent = Command::new("kill").arg(child.id().to_string()).status();
    assert!(sent.unwrap().success());

    let error = "factory-core: a signal ended the restore. Nothing is restored, and nothing is left \
                 behind\n";
    assert_eq!(
        told(&child.wait_with_output().unwrap()),
        (Some(1), String::new(), error.into())
    );
    assert_eq!(site.databases().await, databases);
}

/// The connection breaks at each request in turn, also when the restore has to
/// clean up. What is under the wanted name is whole, and what is left is named.
/// Not every request, so that no test takes long on a busy machine.
async fn requests_of_a_restore(requests: impl Iterator<Item = usize>, lost: Lost, fails: bool) {
    let mut site = Site::new().await;
    let log = site.rig.log().await;
    // Its many requests are its own business: it goes past the cut.
    let (socket, exit) = (site.socket(), if fails { "exit 3" } else { "" });
    let script = format!(
        r#"case "$*" in *--dbname*) {exit}
esac
PGHOST='{socket}' exec "$real" "$@""#
    );
    site.rig.replace("pg_restore", &script);
    let backup = site.backup();
    let old = site.rig.db.name.clone();
    for at in requests {
        let at = u32::try_from(at).unwrap();
        let into = format!("new{at}");
        site.no_lock_is_left().await;
        let cut = Cut::new(&site.rig.db.url, at, lost);
        let time = Timestamp(i64::from(at) * 1_000);
        let done = fc_core::backup::restore(&cut.url, &backup, &site.dump, &into, time).await;

        // Postgres carries out what it got, also when nobody waits for it any more.
        site.nobody_is_on_it().await;
        let there = site.databases().await;
        let left: Vec<_> = there.iter().filter(|name| **name != old).collect();
        match done {
            Ok(()) => {
                assert_eq!(left, [&into], "{at}");
                site.assert_restored(&into, &log).await;
            }
            Err(error) => {
                let error = error.to_string();
                assert!(!there.contains(&into), "{at}: {error}");
                assert!(
                    left.iter().all(|name| error.contains(name.as_str())),
                    "{at}: {error}"
                );
                assert!(cut.happened() || fails, "{at}: {error}");
            }
        }
        if !cut.happened() {
            assert!(at > 15, "{at}");
            return;
        }
        for name in left {
            site.sql("postgres", &format!("drop database {name} with (force)"))
                .await;
        }
    }
}

/// The temporary name at the time 0.
const AT_0: &str = "new_restoring_19700101t000000z";

/// Restores into `new` at the time 0. `breaks` breaks its connections while
/// Postgres waits to carry out `statement`, and Postgres goes on with it once the
/// restore has ended or waits for it. Returns the end of the restore, and the
/// databases that are there once Postgres is done.
async fn cut_while_postgres_is_at(
    site: &mut Site,
    statement: &str,
    breaks: impl AsyncFn(&Cut, &Client),
) -> (String, Vec<String>) {
    site.rig.replace("pg_restore", HELD);
    let dir = site.rig.dir.path().to_owned();
    let backup = site.backup();
    let cut = Cut::new(&site.rig.db.url, u32::MAX, Lost::Request);
    let holder = connect(&site.url_of("postgres")).await;
    let watcher = connect(&site.url_of("postgres")).await;
    let waits_at = async |statement: &str| {
        let sql = format!(
            "select count(*) from pg_stat_activity
             where query like '{statement}%' and wait_event_type = 'Lock'"
        );
        let row = watcher.query_one(&sql, &[]).await.unwrap();
        row.get::<_, i64>(0) == 1
    };
    let ended = std::cell::Cell::new(false);
    let restore = async {
        let now = Timestamp(0);
        let end = fc_core::backup::restore(&cut.url, &backup, &site.dump, "new", now).await;
        ended.set(true);
        end.map_or_else(|error| error.to_string(), |()| "restored".to_owned())
    };
    let hold = async {
        let lock = if statement == "create database" {
            "lock table pg_database in share mode"
        } else {
            until("start of pg_restore", async || dir.join("began").exists()).await;
            // Who waits for a database gets it in the order of asking.
            &format!("comment on database {AT_0} is ''")
        };
        let lock = format!("begin; {lock}");
        holder.batch_execute(&lock).await.unwrap();
        std::fs::write(dir.join("go"), "").unwrap();
        until(statement, async || waits_at(statement).await).await;
        breaks(&cut, &watcher).await;
        let on_its_way = async || ended.get() || waits_at("drop database").await;
        until("end of the restore", on_its_way).await;
        holder.batch_execute("rollback").await.unwrap();
    };
    let (end, ()) = tokio::join!(restore, hold);
    drop((holder, watcher));
    site.nobody_is_on_it().await;
    (end, site.databases().await)
}

/// The command ends first, so it cannot drop what comes after it.
#[tokio::test]
async fn a_database_that_postgres_makes_after_the_connection_broke_is_named() {
    let mut site = Site::new().await;

    let now = async |cut: &Cut, _: &_| cut.now();
    let (end, there) = cut_while_postgres_is_at(&mut site, "create database", now).await;

    assert_eq!(there, [site.rig.db.name.as_str(), AT_0]);
    assert_eq!(end, can_be_made("connection closed"));
}

fn can_be_made(why: &str) -> String {
    format!(
        "it is not known whether the new database is made: postgres: {why}. Postgres can still make \
         {AT_0}, also after this. This drops it: drop database \"{AT_0}\";"
    )
}

/// Postgres says so when somebody ends the session, and that says nothing of the
/// statement.
#[tokio::test]
async fn a_session_that_somebody_ends_leaves_it_unknown_whether_the_database_is_made() {
    let mut site = Site::new().await;

    let ends = async |_: &Cut, watcher: &Client| {
        let end = "select pg_terminate_backend(pid) from pg_stat_activity
                   where query like 'create database%'";
        watcher.query(end, &[]).await.unwrap();
    };
    let (end, there) = cut_while_postgres_is_at(&mut site, "create database", ends).await;

    assert_eq!(there, [site.rig.db.name.as_str()]);
    let why = "db error: FATAL: terminating connection due to administrator command";
    assert_eq!(end, can_be_made(why));
}

/// Another restore of the same second has the temporary name. When the answer to
/// `create database` got lost, the message would give that one to drop.
#[tokio::test]
async fn a_database_that_this_run_did_not_make_is_not_given_to_drop() {
    let site = Site::new().await;
    site.sql("postgres", &format!("create database {AT_0}"))
        .await;

    let end = restore_at_0(&site, &site.rig.db.url).await;

    let error = format!(
        "the database {AT_0} exists, so another restore into new began in this second. Run it again"
    );
    assert_eq!(end, error);
    assert_eq!(site.databases().await, [site.rig.db.name.as_str(), AT_0]);
}

#[tokio::test]
async fn a_user_who_may_not_make_a_database_is_told_so_and_no_more() {
    let site = Site::new().await;
    let old = site.rig.db.name.as_str();
    site.sql(
        old,
        "create role plain login password 'x'; grant all on all tables in schema public to plain",
    )
    .await;
    let (_, server) = site.rig.db.url.split_once('@').unwrap();

    let end = restore_at_0(&site, &format!("postgres://plain:x@{server}")).await;

    let error = "the new database is not made: postgres: db error: ERROR: permission denied to \
                 create database";
    assert_eq!(end, error);
    assert_eq!(site.databases().await, [old]);
}

async fn restore_at_0(site: &Site, url: &str) -> String {
    let (backup, now) = (site.backup(), Timestamp(0));
    let done = fc_core::backup::restore(url, &backup, &site.dump, "new", now).await;
    done.unwrap_err().to_string()
}

const GONE: &str = "error connecting to server: No such file or directory (os error 2)";

/// The new connection fails too, so nobody can ask what became of the rename.
#[tokio::test]
async fn a_rename_that_nobody_can_ask_about_leaves_the_end_unknown() {
    let mut site = Site::new().await;
    let log = site.rig.log().await;

    let for_good = async |cut: &Cut, _: &_| cut.for_good();
    let (end, there) = cut_while_postgres_is_at(&mut site, "alter database", for_good).await;

    assert_eq!(end, not_known(GONE, &site));
    assert_eq!(there, [site.rig.db.name.as_str(), "new"]);
    site.assert_restored("new", &log).await;
}

fn not_known(why: &str, site: &Site) -> String {
    let dump = site.dump.file_name().unwrap().display();
    format!(
        "postgres: connection closed. It is not known how the restore ended: postgres: {why}. \
         Postgres can still be at the rename. Once it is not: if the newest row of the table \
         restore_pending in the database new names {dump}, the restore is done. If not, nothing is \
         restored. If {AT_0} is there then, this drops it: drop database \"{AT_0}\";"
    )
}

/// The rename waits at a lock when the connection breaks, and somebody cancels the
/// drop that waits behind it. The rename comes through after that.
#[tokio::test]
async fn a_drop_that_is_cancelled_behind_the_rename_leaves_the_end_unknown() {
    let mut site = Site::new().await;
    let log = site.rig.log().await;

    let cancel = async |cut: &Cut, watcher: &Client| {
        cut.now();
        let sql = "select pg_cancel_backend(pid) from pg_stat_activity
                   where query like 'drop database%' and wait_event_type = 'Lock'";
        let cancelled = async || !watcher.query(sql, &[]).await.unwrap().is_empty();
        until("drop to cancel", cancelled).await;
        // Else the lock can be free before the drop takes notice.
        until("end of the drop", async || !cancelled().await).await;
    };
    let (end, there) = cut_while_postgres_is_at(&mut site, "alter database", cancel).await;

    let why = "db error: ERROR: canceling statement due to user request";
    assert_eq!(end, not_known(why, &site));
    assert_eq!(there, [site.rig.db.name.as_str(), "new"]);
    site.assert_restored("new", &log).await;
    let newest = "select dump_ref from restore_pending order by restored_at desc limit 1";
    let row = connect(&site.url_of("new")).await;
    let row = row.query_one(newest, &[]).await.unwrap();
    assert_eq!(row.get::<_, &str>(0), site.dump.file_name().unwrap());
}

/// Somebody else renames it too, and that waits behind the rename of the restore. The
/// session of the restore ends, so its drop waits behind that one and finds no such name.
#[tokio::test]
async fn a_database_that_somebody_renamed_while_its_end_was_unknown_is_named_as_it_is_now() {
    let mut site = Site::new().await;
    let url = site.url_of("postgres");

    let renames = async |_: &Cut, watcher: &Client| {
        let somebody = connect(&url).await;
        let rename = format!("alter database {AT_0} rename to other");
        tokio::spawn(async move { somebody.batch_execute(&rename).await.unwrap() });
        let waits = "select from pg_stat_activity
                     where query like 'alter database%other' and wait_event_type = 'Lock'";
        let waits = async || !watcher.query(waits, &[]).await.unwrap().is_empty();
        until("rename of somebody", waits).await;
        let end = "select pg_terminate_backend(pid) from pg_stat_activity
                   where query like 'alter database%\"new\"'";
        assert_eq!(watcher.query(end, &[]).await.unwrap().len(), 1);
    };
    let (end, there) = cut_while_postgres_is_at(&mut site, "alter database", renames).await;

    assert_eq!(
        end,
        format!(
            "postgres: db error: FATAL: terminating connection due to administrator command. \
             Nothing is restored, and the database other is left: postgres: db error: ERROR: \
             database \"{AT_0}\" does not exist. This drops it: drop database \"other\";"
        )
    );
    assert_eq!(there, [site.rig.db.name.as_str(), "other"]);
}

/// Before the rename the end is known, also when Postgres is gone for good.
#[tokio::test]
async fn a_restore_that_fails_and_cannot_clean_up_names_what_is_left() {
    let mut site = Site::new().await;
    site.rig.replace("pg_restore", HELD);
    let cut = Cut::new(&site.rig.db.url, u32::MAX, Lost::Request);
    let dir = site.rig.dir.path();
    let breaks = async {
        until("start of pg_restore", async || dir.join("began").exists()).await;
        cut.for_good();
        site.go_on();
    };

    let (end, ()) = tokio::join!(restore_at_0(&site, &cut.url), breaks);

    let (_, end) = end.split_once(". Nothing").unwrap();
    assert_eq!(
        end,
        format!(
            " is restored, and the database {AT_0} is left: postgres: {GONE}. This \
             drops it: drop database \"{AT_0}\";"
        )
    );
    assert_eq!(site.databases().await, [site.rig.db.name.as_str(), AT_0]);
}

/// It has the wanted name and is empty, because `pg_restore` finds no database.
#[tokio::test]
async fn a_database_that_somebody_renamed_before_it_was_whole_is_not_restored() {
    let mut site = Site::new().await;
    let child = site.spawn_held().await;
    let temporary = site.databases().await.pop().unwrap();
    let rename = format!("alter database {temporary} rename to new");
    site.sql("postgres", &rename).await;
    site.go_on();

    let (code, said, error) = told(&child.wait_with_output().unwrap());

    assert_eq!((code, said.as_str()), (Some(1), ""));
    let end = "Nothing is restored, and the database new is left: somebody gave it this name. This \
               drops it: drop database \"new\";\n";
    assert!(error.ends_with(end), "{error}");
    assert_eq!(site.databases().await, [site.rig.db.name.as_str(), "new"]);
}

/// The database has its last name, is whole and has the mark. So the restore is done.
#[tokio::test]
async fn a_rename_that_comes_through_after_the_connection_broke_ends_the_restore_well() {
    let mut site = Site::new().await;
    let log = site.rig.log().await;

    let (end, there) =
        cut_while_postgres_is_at(&mut site, "alter database", async |cut, _| cut.now()).await;

    assert_eq!(end, "restored");
    assert_eq!(there, [site.rig.db.name.as_str(), "new"]);
    site.assert_restored("new", &log).await;
}

#[tokio::test]
async fn a_restore_that_loses_its_connection_before_any_request() {
    tokio::join!(
        requests_of_a_restore((0..).step_by(2), Lost::Request, false),
        requests_of_a_restore((1..).step_by(2), Lost::Request, false)
    );
}

#[tokio::test]
async fn a_restore_that_gets_no_answer_to_any_request() {
    tokio::join!(
        requests_of_a_restore((0..).step_by(2), Lost::Answer, false),
        requests_of_a_restore((1..).step_by(2), Lost::Answer, false)
    );
}

#[tokio::test]
async fn a_failed_restore_that_loses_its_connection_before_any_request() {
    tokio::join!(
        requests_of_a_restore((0..).step_by(2), Lost::Request, true),
        requests_of_a_restore((1..).step_by(2), Lost::Request, true)
    );
}

/// Every `nth` request, in six rows at the same time with a paused clock. A row takes
/// the next one when it is done, because the few that lose a new connection take its
/// 30 s, and those run on the real clock.
///
/// Each row has a thread of its own, because a dump holds its thread up, and Postgres
/// closes a connection whose login takes longer than 60 s.
fn side_by_side(nth: usize, row: impl AsyncFn(&mut dyn Iterator<Item = usize>) + Sync) {
    let (next, row) = (&AtomicUsize::new(0), &row);
    std::thread::scope(|threads| {
        for _ in 0..6 {
            threads.spawn(move || {
                let mut runtime = tokio::runtime::Builder::new_current_thread();
                let runtime = runtime.enable_all().start_paused(true).build().unwrap();
                let mut requests =
                    std::iter::repeat_with(|| next.fetch_add(nth, Ordering::Relaxed));
                runtime.block_on(row(&mut requests));
            });
        }
    });
}

/// F8-J25, as [`a_dump_that_is_left_waiting_at_any_request_ends_and_leaves_no_half_dump`].
#[test]
fn a_restore_that_is_left_waiting_at_any_request_ends_and_names_what_is_left() {
    side_by_side(5, async |requests| {
        requests_of_a_restore(requests, Lost::Unseen, false).await;
    });
}

/// The folder has the dumps that it had, or one more that is whole.
async fn requests_of_a_dump(requests: impl Iterator<Item = usize>, lost: Lost) {
    let mut site = Site::new().await;
    if lost == Lost::Unseen {
        // No look is for the connection of `pg_dump` (flow 8 §3).
        let script = format!(r#"PGHOST='{}' exec "$real" "$@""#, site.socket());
        site.rig.replace("pg_dump", &script);
    }
    let backup = site.backup();
    for at in requests {
        let at = u32::try_from(at).unwrap();
        site.no_lock_is_left().await;
        let before = site.rig.names();
        let cut = Cut::new(&site.rig.db.url, at, lost);
        let time = Timestamp((10 + i64::from(at)) * 1_000);

        let done = fc_core::backup::dump(&cut.url, &backup, time).await;

        let after = site.rig.names();
        assert_eq!(after.len() % 2, 0, "{after:?}");
        assert!(
            after.iter().all(|name| !name.ends_with(".partial")),
            "{after:?}"
        );
        if !after.difference(&before).any(|name| is_dump(name)) {
            assert_eq!(after, before);
            assert!(done.is_err());
        }
        if !cut.happened() {
            done.unwrap();
            assert!(at > 5, "{at}");
            return;
        }
    }
}

#[tokio::test]
async fn a_dump_that_loses_its_connection_at_any_request_leaves_no_half_dump() {
    tokio::join!(
        requests_of_a_dump(0.., Lost::Request),
        requests_of_a_dump(0.., Lost::Answer)
    );
}

/// F8-J25.
#[test]
fn a_dump_that_is_left_waiting_at_any_request_ends_and_leaves_no_half_dump() {
    side_by_side(1, async |requests| {
        requests_of_a_dump(requests, Lost::Unseen).await;
    });
}

#[test]
fn a_restore_without_a_config_says_which_file_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("none.toml");
    let run = Command::new(env!("CARGO_BIN_EXE_factory-core"))
        .args(["restore", "--into", "new", "--dump", "a.dump", "--config"])
        .arg(&config)
        .output()
        .unwrap();

    let (code, said, error) = told(&run);
    assert_eq!((code, said.as_str()), (Some(1), ""));
    assert!(error.contains(&config.display().to_string()), "{error}");
}

/// Such as a core of a version that took no lock.
#[tokio::test]
async fn whoever_is_on_the_old_database_is_named_and_the_restore_goes_on() {
    let site = Site::new().await;
    let old = site.rig.db.name.clone();
    site.nobody_is_on_it().await;
    let _someone = connect(&site.rig.db.url).await;

    let (code, said, error) = site.restore_beside(&site.dump, "new");

    assert_eq!((code, error.as_str()), (Some(0), ""));
    let start = format!("somebody is on the database {old}, with process ");
    let told: Vec<_> = said.lines().filter(|l| l.starts_with(&start)).collect();
    assert_eq!(told.len(), 1, "{said}");
    let end = "Z. A core of a version without the lock of the one core shows only like this. If it \
               is one, stop it: two cores on two databases would act on the same GitHub";
    assert!(told[0].ends_with(end), "{said}");
}

/// `database_url` can name the database that a restore itself connects to.
#[tokio::test]
async fn a_restore_does_not_warn_of_itself_and_takes_a_word_of_sql_as_a_name() {
    let mut site = Site::new().await;
    site.rig.db.url = site.url_of("postgres");
    for into in ["user", "order"] {
        let (code, said, error) = site.restore(&site.dump, into).await;
        assert_eq!((code, error.as_str()), (Some(0), ""), "{into}");
        assert!(!said.contains("somebody"), "{said}");
    }
    let old = site.databases().await.remove(0);
    assert_eq!(site.databases().await, [old.as_str(), "order", "user"]);
}

/// The events say nothing of it, and the next core would take a command twice.
#[tokio::test]
async fn a_dump_without_a_part_of_the_schema_is_restored_once_a_person_has_repaired_it() {
    let site = Site::new().await;
    let databases = site.databases().await;
    let drop = "alter table events drop constraint events_idempotency_key_key";
    site.sql(&site.rig.db.name, drop).await;
    let (code, said, _) = told(&site.rig.dump(2));
    assert_eq!(code, Some(1));
    let dump = site.rig.dumps().join(name_in(&said));

    let error = "factory-core: of the schema that every core makes, this is missing or changed: \
                 constraint events_idempotency_key_key of events: UNIQUE (idempotency_key); index \
                 CREATE UNIQUE INDEX events_idempotency_key_key ON events USING btree \
                 (idempotency_key). Nothing is restored, and nothing is left behind\n";
    assert_eq!(
        site.restore(&dump, "new").await,
        (Some(1), String::new(), error.into())
    );
    assert_eq!(site.databases().await, databases);

    // The way out of flow 8 §9.
    let log = site.rig.log().await;
    let by_hand = restore(&site.rig.db, &dump).await;
    let repair = "alter table events add unique (idempotency_key)";
    site.sql(&by_hand.name, repair).await;
    let repaired = Rig {
        db: by_hand,
        dir: temp_dir(),
        pg_bin: site.rig.pg_bin.clone(),
    };
    std::fs::create_dir(repaired.dumps()).unwrap();
    let whole = made(&repaired.dump(2));
    let (code, _, error) = site.restore(&whole, "new").await;
    assert_eq!((code, error.as_str()), (Some(0), ""));
    site.assert_restored("new", &log).await;
}
