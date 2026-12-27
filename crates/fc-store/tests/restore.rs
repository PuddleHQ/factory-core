//! What a restore needs of Postgres (flow 8 §9, F8-J20).

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::payload::RepoEnrolled;
use fc_domain::state::STATE_VERSION;
use fc_domain::{Actor, EventBody, State, Timestamp};
use fc_store::{
    DatabaseName, Failed, NewEvent, Server, Store, StoreError, database_of, drop_statement,
};
use fc_testkit::{TestDb, TestServer, test_db};
use std::time::{Duration, Instant};
use tokio_postgres::{Client, NoTls};

const REFUSED: &str = "this database was restored from factory-3.dump, up to event 2, and no core \
                       boots on it: it would go on as if nothing had been lost. The boot that a \
                       restore needs does not exist yet. Until it does, a person can only look at \
                       the database and check it with `fc-dev replay-check --url-file <a file \
                       with its URL>`. Nothing in it has changed";

fn name(name: &str) -> DatabaseName {
    DatabaseName::parse(name).unwrap()
}

async fn raw(url: &str) -> Client {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

fn repo(repo: &str) -> NewEvent {
    NewEvent::new(
        Actor::Driver,
        EventBody::RepoEnrolled(RepoEnrolled {
            repo: repo.into(),
            integration_branch: "main".into(),
            installation_id: None,
            spec_paths: vec![],
            own: true,
        }),
    )
}

/// With events 1 (tick) and 2 (repo).
async fn with_a_log(db: &TestDb) -> (Store, State) {
    let (mut store, mut state) = (db.store().await, State::default());
    let input = repo("acme/widgets");
    store
        .submit(&mut state, Timestamp(1_797_000_000_000), input)
        .await
        .unwrap();
    assert_eq!(state.last_seq, 2);
    (store, state)
}

#[test]
fn only_a_name_that_means_the_same_everywhere_is_one() {
    let longest = "a".repeat(63);
    for good in ["a", "factory", "f2_restored", longest.as_str()] {
        assert_eq!(DatabaseName::parse(good).unwrap().as_str(), good);
    }
    let too_long = "a".repeat(64);
    for bad in [
        "",
        "Factory",
        "factorY",
        "2nd",
        "_a",
        "a b",
        " a",
        "a ",
        "\"a\"",
        "a-b",
        "a;b",
        "a%20b",
        "é",
        "aé",
        too_long.as_str(),
    ] {
        assert_eq!(DatabaseName::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_url_says_which_database_it_means() {
    for (url, database) in [
        ("postgresql://me:secret@h/db", "db"),
        ("postgresql://me:secret@h", "me"),
        ("postgresql://h", ""),
    ] {
        assert_eq!(database_of(url).unwrap(), database);
    }
    assert!(matches!(database_of("nonsense"), Err(StoreError::Url)));
}

fn refused(failed: Failed) -> String {
    let Failed::Refused(error) = failed else {
        unreachable!("{failed:?}")
    };
    let error = error.to_string();
    let (_, why) = error.split_once("postgres: db error: ERROR: ").unwrap();
    why.to_owned()
}

#[tokio::test]
async fn a_new_database_is_made_and_renamed_and_never_in_the_place_of_another() {
    let server = TestServer::start().await;
    let db = server.db().await;
    // What somebody put into the default template is not in the new one.
    let template = db.url.replace(&db.name, "template1");
    let added = raw(&template).await;
    added.batch_execute("create table events ()").await.unwrap();
    let beside = Server::connect(&db.url).await.unwrap();
    let (first, second) = (name("first"), name("second"));

    let made = beside.create(&first).await.unwrap();
    let other = beside.create(&second).await.unwrap();
    assert_eq!(
        beside.databases().await.unwrap(),
        [
            "fc_test_1",
            "first",
            "postgres",
            "second",
            "template0",
            "template1"
        ]
    );
    let empty = raw(&db.url.replace(&db.name, "first")).await;
    let tables = "select count(*), current_setting('server_encoding') from pg_tables
                  where schemaname = 'public'";
    let row = empty.query_one(tables, &[]).await.unwrap();
    assert_eq!((row.get(0), row.get(1)), (0_i64, "UTF8"));
    drop(empty);

    let taken = beside.create(&first).await.unwrap_err();
    assert_eq!(refused(taken), "database \"first\" already exists");
    let taken = beside.rename(&first, &second).await.unwrap_err();
    assert_eq!(refused(taken), "database \"second\" already exists");
    beside.rename(&first, &name("third")).await.unwrap();
    assert_eq!(beside.name_of(made).await.unwrap().unwrap(), "third");
    // The name is right, and the database is another one.
    assert!(!beside.drop_made(&second, made).await.unwrap());
    assert!(!beside.drop_made(&first, made).await.unwrap());
    let _busy = raw(&db.url.replace(&db.name, "second")).await;
    assert!(beside.drop_made(&second, other).await.unwrap());
    assert_eq!(beside.name_of(other).await.unwrap(), None);
    assert_eq!(
        beside.databases().await.unwrap(),
        ["fc_test_1", "postgres", "template0", "template1", "third"]
    );
}

#[tokio::test]
async fn the_core_of_any_database_of_the_server_is_seen() {
    let (db, other) = (test_db().await, test_db().await);
    let beside = Server::connect(&other.url).await.unwrap();
    let mine = |cores: Vec<(String, String)>| {
        let mut ours = cores
            .into_iter()
            .filter(|(of, _)| [&db.name, &other.name].contains(&of));
        (ours.next(), ours.next())
    };
    assert_eq!(mine(beside.cores().await.unwrap()), (None, None));

    let _core = Store::connect_as_core(&db.url).await.unwrap();
    let (one, no_other) = mine(beside.cores().await.unwrap());
    let (of, told) = one.unwrap();
    assert_eq!((of, no_other), (db.name.clone(), None));
    let another = Store::connect_as_core(&db.url).await.err().unwrap();
    let start = format!("another core holds this database, {told}. ");
    assert!(another.to_string().starts_with(&start), "{another}");
}

#[tokio::test]
async fn a_restored_database_has_the_state_of_its_events_and_takes_no_core() {
    let db = test_db().await;
    let (mut store, state) = with_a_log(&db).await;
    assert!(store.finish_restore("factory-3.dump", 2).await.unwrap());

    assert_eq!(store.migrate().await.unwrap_err().to_string(), REFUSED);
    let kept = store.snapshot().await.unwrap().load_projection().await;
    assert_eq!(kept.unwrap(), Some((2, state.clone())));
    // A version without the mark goes past `migrate`, and then boots.
    let mut later = state.clone();
    let boots = store
        .submit(&mut later, Timestamp(1_797_000_001_000), repo("acme/b"))
        .await;
    assert_eq!(
        boots.unwrap_err().to_string(),
        "postgres: db error: ERROR: this database was restored from a dump, and no core may write \
         to it yet"
    );
    assert_eq!(store.rebuild().await.unwrap(), state);
    // As after the restore of a dump of this database.
    assert!(store.finish_restore("factory-2.dump", 2).await.unwrap());
    let refused = store.migrate().await.unwrap_err().to_string();
    assert_eq!(refused, REFUSED.replace("factory-3", "factory-2"));
}

#[tokio::test]
async fn a_state_that_the_events_do_not_give_is_replaced_by_the_right_one() {
    for (column, agrees) in [("data", false), ("seq", true)] {
        let db = test_db().await;
        let (mut store, state) = with_a_log(&db).await;
        let value = match column {
            "data" => serde_json::to_string(&State {
                last_seq: 1,
                ..State::default()
            }),
            _ => Ok("1".into()),
        };
        // An older state is no wrong one.
        let change = format!(
            "update projection set {column} = '{}' where name = 'state@{STATE_VERSION}'",
            value.unwrap()
        );
        assert_eq!(raw(&db.url).await.execute(&change, &[]).await.unwrap(), 1);

        assert_eq!(store.finish_restore("d", 2).await.unwrap(), agrees);

        let kept = store.snapshot().await.unwrap().load_projection().await;
        assert_eq!(kept.unwrap(), Some((2, state)));
    }
}

#[tokio::test]
async fn a_dump_without_the_state_or_of_a_newer_schema() {
    let db = test_db().await;
    let (mut store, state) = with_a_log(&db).await;
    let client = raw(&db.url).await;
    client.execute("delete from projection", &[]).await.unwrap();
    assert!(store.finish_restore("d", 2).await.unwrap());
    let kept = store.snapshot().await.unwrap().load_projection().await;
    assert_eq!(kept.unwrap(), Some((2, state)));

    client
        .batch_execute("insert into schema_migrations values (99); truncate restore_pending")
        .await
        .unwrap();
    let newer = store.finish_restore("d", 2).await.unwrap_err();
    assert!(matches!(newer, StoreError::NewerSchema { found: 99, .. }));
    let rows = client.query("select 1 from restore_pending", &[]).await;
    assert_eq!(rows.unwrap().len(), 0);
}

/// Each part that a core relies on, taken away or changed. What somebody added is
/// no fault.
#[tokio::test]
async fn a_database_without_a_part_of_the_schema_is_not_whole() {
    for (change, missing) in [
        (
            "alter table events alter actor drop not null",
            "column events.actor text not null",
        ),
        (
            "alter table events alter version type bigint",
            "column events.version integer not null",
        ),
        (
            "alter table schema_migrations alter applied_at drop default",
            "column schema_migrations.applied_at timestamp with time zone not null default now()",
        ),
        (
            "drop trigger events_no_truncate on events",
            "trigger CREATE TRIGGER events_no_truncate BEFORE TRUNCATE ON events FOR EACH STATEMENT \
             EXECUTE FUNCTION events_are_append_only()",
        ),
        (
            "alter table events disable trigger events_no_truncate",
            "trigger CREATE TRIGGER events_no_truncate BEFORE TRUNCATE ON events FOR EACH STATEMENT \
             EXECUTE FUNCTION events_are_append_only()",
        ),
        (
            "update pg_index set indisvalid = false where indexrelid = 'events_pkey'::regclass",
            "index CREATE UNIQUE INDEX events_pkey ON events USING btree (seq)",
        ),
        (
            "create or replace function events_are_append_only() returns trigger language plpgsql \
             as 'begin return new; end'",
            "function events_are_append_only(): \n    begin\n        raise exception 'events is \
             append-only: rows are never updated or deleted';\n    end ",
        ),
    ] {
        let db = test_db().await;
        let (mut store, _) = with_a_log(&db).await;
        let client = raw(&db.url).await;
        client.batch_execute(change).await.unwrap();

        let told =
            format!("of the schema that every core makes, this is missing or changed: {missing}");
        assert_eq!(store.check_schema().await.unwrap_err().to_string(), told);
        let failed = store.finish_restore("d", 2).await.unwrap_err();
        assert_eq!(failed.to_string(), told);
        let mark = "select to_regclass('restore_pending') is null";
        assert!(client.query_one(mark, &[]).await.unwrap().get::<_, bool>(0));
    }
    let db = test_db().await;
    let (mut store, _) = with_a_log(&db).await;
    let more = "create index by_type on events (type); alter table projection add note text";
    raw(&db.url).await.batch_execute(more).await.unwrap();
    store.check_schema().await.unwrap();
    assert!(store.finish_restore("d", 2).await.unwrap());
}

/// A restore makes the parts of a later version itself.
#[tokio::test]
async fn a_part_that_a_later_version_of_the_schema_makes_is_not_missing_before_it() {
    let db = test_db().await;
    let before_the_first =
        "delete from schema_migrations; drop trigger events_no_truncate on events";
    let client = raw(&db.url).await;
    client.batch_execute(before_the_first).await.unwrap();
    let mut store = db.store().await;
    store.check_schema().await.unwrap();
    // Nothing of the check stays.
    let schemas = "select count(*) from pg_namespace where nspname = 'fc_as_made'";
    let row = client.query_one(schemas, &[]).await.unwrap();
    assert_eq!(row.get::<_, i64>(0), 0);
}

#[test]
fn a_statement_that_drops_a_database_quotes_its_name() {
    assert_eq!(drop_statement("user"), "drop database \"user\";");
    assert_eq!(drop_statement("a\"b"), "drop database \"a\"\"b\";");
}

/// `pg_restore` can take longer than the server lets a session be quiet.
#[tokio::test]
async fn the_connection_beside_the_databases_outlasts_a_limit_on_quiet_sessions() {
    let server = TestServer::start().await;
    let db = server.db().await;
    let limit = "alter system set idle_session_timeout = '100ms'";
    let first = raw(&db.url).await;
    first.batch_execute(limit).await.unwrap();
    first
        .batch_execute("select pg_reload_conf()")
        .await
        .unwrap();
    let limited = async || {
        let row = raw(&db.url)
            .await
            .query_one("show idle_session_timeout", &[])
            .await;
        row.is_ok_and(|row| row.get::<_, String>(0) == "100ms")
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !limited().await {
        assert!(Instant::now() < deadline, "the limit does not apply");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let beside = Server::connect(&db.url).await.unwrap();
    let quiet = raw(&db.url).await;
    while !quiet.is_closed() {
        assert!(Instant::now() < deadline, "the quiet session goes on");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(beside.cores().await.unwrap(), []);
}

#[tokio::test]
async fn who_is_on_a_database_is_told_without_the_core_that_holds_it() {
    let server = TestServer::start().await;
    let (db, other) = (server.db().await, server.db().await);
    let beside = Server::connect(&db.url).await.unwrap();
    let _core = Store::connect_as_core(&db.url).await.unwrap();
    let _elsewhere = raw(&other.url).await;
    // The client that made the database can last a moment.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !beside.sessions_on(&db.name).await.unwrap().is_empty() {
        assert!(Instant::now() < deadline, "somebody stays");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let someone = raw(&db.url).await;

    let sql = format!(
        "select pg_backend_pid(), {STARTED} from pg_stat_activity where pid = pg_backend_pid()"
    );
    let row = someone.query_one(&sql, &[]).await.unwrap();
    let (pid, since): (i32, String) = (row.get(0), row.get(1));
    let told = format!("with process {pid} of Postgres since {since}");
    assert_eq!(beside.sessions_on(&db.name).await.unwrap(), [told]);
    assert_eq!(beside.sessions_on("postgres").await.unwrap(), [""; 0]);
}

/// The two numbers together have the bits of the one of a core.
#[tokio::test]
async fn a_lock_of_another_program_with_the_same_bits_is_not_taken_for_a_core() {
    let server = TestServer::start().await;
    let db = server.db().await;
    let beside = Server::connect(&db.url).await.unwrap();
    let other = raw(&db.url).await;
    let lock = "select pg_advisory_lock(6710111, 1668248165)";
    other.batch_execute(lock).await.unwrap();
    let pid = "select pg_backend_pid()";
    let pid: i32 = other.query_one(pid, &[]).await.unwrap().get(0);

    assert_eq!(beside.cores().await.unwrap(), []);
    let on_it = beside.sessions_on(&db.name).await.unwrap();
    let this = format!("with process {pid} of Postgres since ");
    assert!(
        on_it.iter().any(|told| told.starts_with(&this)),
        "{on_it:?}"
    );
    Store::connect_as_core(&db.url).await.unwrap();
}

#[tokio::test]
async fn a_plain_user_is_told_of_the_sessions_and_the_core_of_another_user() {
    let server = TestServer::start().await;
    let db = server.db().await;
    let someone = raw(&db.url).await;
    let role = "create role plain login password 'plain'";
    someone.batch_execute(role).await.unwrap();
    let (_, rest) = db.url.split_once('@').unwrap();
    let plain = Server::connect(&format!("postgresql://plain:plain@{rest}"))
        .await
        .unwrap();
    let pid = async |client: &Client| -> i32 {
        let row = client.query_one("select pg_backend_pid()", &[]).await;
        row.unwrap().get(0)
    };
    let told = format!("with process {} of Postgres", pid(&someone).await);
    // The client that made the database can last a moment.
    let deadline = Instant::now() + Duration::from_secs(60);
    while plain.sessions_on(&db.name).await.unwrap() != [told.as_str()] {
        assert!(
            Instant::now() < deadline,
            "somebody else stays, or {told} is not named"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let lock = "select pg_advisory_lock(28819708965778021)";
    someone.batch_execute(lock).await.unwrap();
    assert_eq!(plain.sessions_on(&db.name).await.unwrap(), [""; 0]);
    assert_eq!(plain.cores().await.unwrap(), [(db.name.clone(), told)]);
}

const STARTED: &str = "to_char(backend_start at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')";
