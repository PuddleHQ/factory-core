//! The event store: one append-only `events` table in Postgres and the folded
//! state as a projection row, written in the same transaction (D-f1, J85).
//!
//! The core is the only writer. [`Store::submit`] is the writer's whole pass:
//! it records a tick and the input, the decisions `fc_domain::step` makes for
//! each, and the new projection, and commits them together or not at all.

mod deep;
mod export;
mod limit;
mod nul;
mod restore;
mod schema;

pub use export::{Export, client_env, database_of};
pub use limit::{ANSWER_WITHIN, Watch};
pub use restore::{DatabaseName, Failed, Made, Server, drop_statement};

use deep::Deep;
use fc_domain::payload::{InputRefused, TickClock, TickTrigger};
use fc_domain::state::{Refused, STATE_VERSION};
use fc_domain::{
    Actor, DecodeError, Envelope, Event, EventBody, Kind, State, Timestamp, Unsettled,
};
use std::borrow::Cow;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_postgres::config::Host;
use tokio_postgres::error::{DbError, Severity, SqlState};
use tokio_postgres::{Client, GenericClient, IsolationLevel, NoTls, Row, Transaction};

/// `error` with its causes. Alone it is `db error`, whatever Postgres said.
fn whole(error: &tokio_postgres::Error) -> String {
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(error);
    while let Some(error) = cause {
        text = format!("{text}: {error}");
        cause = error.source();
    }
    text
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("postgres: {}", whole(.0))]
    Postgres(#[from] tokio_postgres::Error),
    /// Without its cause, which quotes a part of the URL.
    #[error("the database URL does not parse (not shown, it can hold the password)")]
    Url,
    #[error("the database URL names no host")]
    NoHost,
    /// Only from [`Store::connect_as_core`].
    #[error("another core holds this database, {holder}")]
    AnotherCore { holder: String },
    #[error(
        "the database has schema {found}, and this version knows schema {known} at most: \
         run the version that made it, or a newer one"
    )]
    NewerSchema { found: i32, known: i32 },
    #[error(
        "this database was restored from {dump}, up to event {at_seq}, and no core boots on it: it \
         would go on as if nothing had been lost. The boot that a restore needs does not exist \
         yet. Until it does, a person can only look at the database and check it with `fc-dev \
         replay-check --url-file <a file with its URL>`. Nothing in it has changed"
    )]
    Restored { dump: String, at_seq: i64 },
    /// What became of the call is not known, and the connection still waits for
    /// it: the store is of no use after this (F8-J21).
    #[error("no answer from Postgres to {call} in {secs} s")]
    NoAnswer { call: String, secs: u64 },
    /// Only from [`Watch::over`]. As after [`Self::NoAnswer`], what became of the
    /// call is not known.
    #[error("no answer from Postgres to {call} can come any more: {why}")]
    Lost { call: String, why: String },
    /// Only from [`Store::check_schema`] and [`Store::finish_restore`].
    #[error("of the schema that every core makes, this is missing or changed: {}", .0.join("; "))]
    Incomplete(Vec<String>),
    #[error("stored event {seq} does not decode: {source}")]
    Decode { seq: u64, source: DecodeError },
    #[error("stored event {seq} has actor {actor:?}, which is not an actor")]
    Actor { seq: u64, actor: String },
    #[error("the state does not serialise: {0}")]
    Json(#[from] serde_json::Error),
    #[error(
        "the log ends at {log_seq} and the state expects {state_seq}: \
         the state is not the fold of this log, or another writer appended"
    )]
    OutOfStep { log_seq: u64, state_seq: u64 },
    #[error("{0} is a decision: only an input is submitted, and decisions follow from it")]
    NotAnInput(&'static str),
    #[error("a number does not fit between a column and the domain: {0}")]
    OutOfRange(#[from] std::num::TryFromIntError),
    /// Only from the pass of an `input.refused`: the state settles on no
    /// input at all, which is a defect in a rule.
    #[error("{0}")]
    Unsettled(#[from] Unsettled),
    /// The tick in front of an input did not settle: the state does not
    /// settle at this time, whatever the input. The input is not recorded.
    #[error("the tick before the input did not settle, so the input is not recorded: {0}")]
    TickUnsettled(Unsettled),
    /// Only from [`Store::command`].
    #[error("{0}")]
    Refused(String),
}

impl StoreError {
    /// Whether [`Store::connect`] fails with this until a person changes the
    /// URL or the server: the URL does not parse or names no host, or Postgres
    /// answered and refuses the user (class 28 and 42501) or the database
    /// (class 3D).
    #[must_use]
    pub fn refuses_the_connection(&self) -> bool {
        if let Self::Postgres(error) = self {
            let code = error.code().map_or("", SqlState::code);
            code.starts_with("28") || code.starts_with("3D") || code == "42501"
        } else {
            matches!(self, Self::Url | Self::NoHost)
        }
    }

    /// Whether the connection ended, or its answers do. Nothing is wrong with what
    /// was asked, so it can be asked again on a new connection.
    #[must_use]
    pub fn lost_the_connection(&self) -> bool {
        if let Self::Postgres(error) = self {
            let severity = error.as_db_error().and_then(DbError::parsed_severity);
            error.is_closed() || matches!(severity, Some(Severity::Fatal | Severity::Panic))
        } else {
            matches!(self, Self::NoAnswer { .. } | Self::Lost { .. })
        }
    }
}

/// An event to record: everything but its sequence number and time, which
/// the store assigns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub actor: Actor,
    /// A client key for a command, `(host_id, boot_id, seq)` for a daemon
    /// message. A second event with the same key is not recorded.
    pub idem_key: Option<String>,
    pub body: EventBody,
}

impl NewEvent {
    #[must_use]
    pub fn new(actor: Actor, body: EventBody) -> Self {
        Self {
            actor,
            idem_key: None,
            body,
        }
    }

    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.idem_key = Some(key.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Appended {
    /// The events recorded, in log order: the input, then its decisions.
    /// From [`Store::submit`], the tick and its decisions come first.
    New(Vec<Event>),
    /// The idempotency key was recorded before: nothing was appended. Holds
    /// the first result, the input of that key and the decisions it caused.
    Duplicate(Vec<Event>),
}

impl Appended {
    #[must_use]
    pub fn events(&self) -> &[Event] {
        match self {
            Self::New(events) | Self::Duplicate(events) => events,
        }
    }
}

const COLUMNS: &str = "seq, type, version, payload, actor, idempotency_key, \
                       (extract(epoch from recorded_at) * 1000)::bigint";

fn projection_name() -> String {
    format!("state@{STATE_VERSION}")
}

fn decode(row: &Row) -> Result<Event, StoreError> {
    let seq = u64::try_from(row.get::<_, i64>(0))?;
    let Deep(payload) = row.get(3);
    let envelope = Envelope {
        event_type: row.get(1),
        version: u32::try_from(row.get::<_, i32>(2))?,
        payload: nul::unescape_json(payload),
    };
    let actor = nul::unescape(row.get(4)).into_owned();
    let idem_key: Option<&str> = row.get(5);
    Ok(Event {
        seq,
        recorded_at: Timestamp(row.get(6)),
        actor: actor
            .parse()
            .map_err(|_| StoreError::Actor { seq, actor })?,
        idem_key: idem_key.map(|key| nul::unescape(key).into_owned()),
        body: EventBody::from_envelope(envelope)
            .map_err(|source| StoreError::Decode { seq, source })?,
    })
}

/// The event recorded under `key` with the decisions that followed it.
async fn first_result(
    db: &impl GenericClient,
    key: &str,
) -> Result<Option<Vec<Event>>, StoreError> {
    let sql = format!(
        "select {COLUMNS} from events
         where seq >= (select seq from events where idempotency_key = $1)
         order by seq limit 1024"
    );
    let mut events = Vec::new();
    for row in db.query(&sql, &[&nul::escape(key)]).await? {
        let event = decode(&row)?;
        if !events.is_empty() && event.body.kind() == Kind::Input {
            break;
        }
        events.push(event);
    }
    Ok((!events.is_empty()).then_some(events))
}

async fn events_to(db: &impl GenericClient, to: u64) -> Result<Vec<Event>, StoreError> {
    let sql = format!("select {COLUMNS} from events where seq <= $1 order by seq");
    db.query(&sql, &[&i64::try_from(to).unwrap_or(i64::MAX)])
        .await?
        .iter()
        .map(decode)
        .collect()
}

async fn projection(db: &impl GenericClient) -> Result<Option<(u64, State)>, StoreError> {
    let row = db
        .query_opt(
            "select seq, data from projection where name = $1",
            &[&projection_name()],
        )
        .await?;
    Ok(row.and_then(|row| {
        let Deep(data) = row.get(1);
        let state = serde_json::from_value(nul::unescape_json(data)).ok()?;
        Some((u64::try_from(row.get::<_, i64>(0)).ok()?, state))
    }))
}

/// Appends one input and the decisions made for it, and writes `after`, the
/// state with all of them folded in, as the projection. Everything happens
/// in `tx`: the caller commits.
///
/// Sequence numbers are `max + 1` under a table lock, so they are gap-free.
/// An input whose idempotency key is already recorded appends nothing and
/// returns the first result.
pub async fn append(
    tx: &Transaction<'_>,
    recorded_at: Timestamp,
    input: &NewEvent,
    decisions: &[EventBody],
    after: &State,
) -> Result<Appended, StoreError> {
    if input.body.kind() == Kind::Decision {
        return Err(StoreError::NotAnInput(input.body.type_name()));
    }
    tx.batch_execute("lock table events in exclusive mode")
        .await?;
    if let Some(key) = &input.idem_key
        && let Some(first) = first_result(tx, key).await?
    {
        return Ok(Appended::Duplicate(first));
    }
    let log_seq = tx
        .query_one("select coalesce(max(seq), 0) from events", &[])
        .await?;
    let log_seq = u64::try_from(log_seq.get::<_, i64>(0))?;
    let appended = 1 + decisions.len() as u64;
    if after.last_seq != log_seq + appended {
        let state_seq = after.last_seq.saturating_sub(appended);
        return Err(StoreError::OutOfStep { log_seq, state_seq });
    }

    let insert = tx
        .prepare(
            "insert into events (seq, type, version, payload, actor, idempotency_key, recorded_at)
             values ($1, $2, $3, $4, $5, $6,
                     timestamptz 'epoch' + $7::bigint * interval '1 millisecond')",
        )
        .await?;
    let mut events = Vec::with_capacity(1 + decisions.len());
    for (offset, body) in std::iter::once(&input.body).chain(decisions).enumerate() {
        // The input keeps its author and key; the decisions are the core's.
        let (actor, idem_key) = match offset {
            0 => (input.actor.clone(), input.idem_key.clone()),
            _ => (Actor::Core, None),
        };
        let event = Event {
            seq: log_seq + 1 + offset as u64,
            recorded_at,
            actor,
            idem_key,
            body: body.clone(),
        };
        let envelope = body.to_envelope();
        tx.execute(
            &insert,
            &[
                &i64::try_from(event.seq)?,
                &envelope.event_type,
                &i32::try_from(envelope.version)?,
                &nul::escape_json(envelope.payload),
                &nul::escape(&event.actor.to_string()),
                &event.idem_key.as_deref().map(nul::escape),
                &recorded_at.0,
            ],
        )
        .await?;
        events.push(event);
    }

    tx.execute(
        "insert into projection (name, seq, data) values ($1, $2, $3)
         on conflict (name) do update set seq = excluded.seq, data = excluded.data",
        &[
            &projection_name(),
            &i64::try_from(after.last_seq)?,
            &nul::escape_json(serde_json::to_value(after)?),
        ],
    )
    .await?;
    Ok(Appended::New(events))
}

/// Called with a pass's events and the state after it, inside its transaction
/// and before the commit.
pub type BeforeCommit = Box<dyn Fn(&[Event], &State) + Send + Sync>;

/// Called when [`Store::load_state`] has to wait for a pass, before it waits.
pub type OnWait = Box<dyn Fn() + Send + Sync>;

/// One pass of the rules: `fc_domain::step`.
pub type Step = fn(&mut State, &EventBody) -> Result<Vec<EventBody>, Unsettled>;

/// What an input has to pass on the state after its tick, and what is recorded
/// of it.
type Check = for<'a> fn(&State, &'a NewEvent) -> Result<Cow<'a, NewEvent>, Refused>;

/// Asks `State::admit`. A task and a surgery get the next ids here, because the
/// tick can have created a task with the id that the caller chose.
fn admitted<'a>(state: &State, command: &'a NewEvent) -> Result<Cow<'a, NewEvent>, Refused> {
    let mut command = command.clone();
    if let EventBody::TaskCreated(task) = &mut command.body {
        task.task_id = state.next_task_id();
    }
    if let EventBody::SurgeryOpened(surgery) = &mut command.body {
        surgery.surgery_id = state.next_surgery_id();
        surgery.bug_task = surgery.same_as.unwrap_or_else(|| state.next_task_id());
    }
    state.admit(&command.body)?;
    Ok(Cow::Owned(command))
}

/// The log and the projection as they stood when [`Store::snapshot`] made
/// this, whatever is committed since.
pub struct Snapshot<'a> {
    tx: Transaction<'a>,
}

impl Snapshot<'_> {
    /// The events up to and including `to`, in log order. A later event is
    /// not decoded, so a release can read a log up to the first event whose
    /// type it does not know.
    pub async fn load_events_to(&self, to: u64) -> Result<Vec<Event>, StoreError> {
        events_to(&self.tx, to).await
    }

    /// The stored projection of this code's state version, with the sequence
    /// number it stands at. `None` when there is none, or it does not decode.
    pub async fn load_projection(&self) -> Result<Option<(u64, State)>, StoreError> {
        projection(&self.tx).await
    }
}

/// An arbitrary constant: the advisory lock of the core that runs on a database.
const CORE_LOCK: i64 = 0x0066_635f_636f_7265;

/// A session of Postgres, as a person finds it again. Postgres tells the start of a
/// session of another user only to who may see it.
const SESSION: &str = "format('with process %s of Postgres%s', pid,
    ' since ' || to_char(backend_start at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))";

/// Each database of the server that a core holds, with the core. A lock on two
/// numbers of 32 bits can have the same bits, and is of another program:
/// `objsubid` is 1 only for a lock on one number.
async fn cores(client: &Client) -> Result<Vec<(String, String)>, StoreError> {
    let sql = format!(
        "select datname::text, string_agg({SESSION}, ', ')
         from pg_locks join pg_stat_activity using (pid)
         where locktype = 'advisory' and granted and objsubid = 1
           and (classid::bigint << 32) + objid::bigint = $1
         group by datname order by datname"
    );
    let rows = client.query(&sql, &[&CORE_LOCK]).await?;
    Ok(rows.iter().map(|row| (row.get(0), row.get(1))).collect())
}

pub struct Store {
    client: Client,
    config: tokio_postgres::Config,
    /// The process of Postgres that serves this connection.
    pid: i32,
    /// The error that ended the connection.
    ended: mpsc::Receiver<tokio_postgres::Error>,
    before_commit: Option<BeforeCommit>,
    on_wait: Option<OnWait>,
    step: Step,
    answer_within: Duration,
}

impl Store {
    /// Replaces the rules' pass. The tests of a pass that does not settle
    /// use it: no input of the skeleton makes the real rules do that.
    #[must_use]
    pub fn with_step(mut self, step: Step) -> Self {
        self.step = step;
        self
    }

    /// Replaces [`ANSWER_WITHIN`], which is too long for a test.
    #[must_use]
    pub fn with_answer_within(mut self, limit: Duration) -> Self {
        self.answer_within = limit;
        self
    }

    /// Runs `hook` in every [`Store::submit`] after the events are written
    /// and before the commit. The fault-injection tests abort the process
    /// there to prove that a pass commits whole or not at all.
    pub fn on_before_commit(&mut self, hook: BeforeCommit) {
        self.before_commit = Some(hook);
    }

    /// Runs `hook` when [`Store::load_state`] has to wait. The wait has no
    /// limit, so the core says that it waits.
    pub fn on_wait(&mut self, hook: OnWait) {
        self.on_wait = Some(hook);
    }

    /// The input recorded under `key` with the decisions that followed it,
    /// if the key is recorded.
    pub async fn find_key(&self, key: &str) -> Result<Option<Vec<Event>>, StoreError> {
        let first = first_result(&self.client, key);
        limit::within(self.answer_within, "the search for a key", first).await
    }

    /// The highest `n` among the keys `<prefix><n>`: for a daemon message
    /// series keyed `<host_id>/<boot_id>/<seq>`, the last recorded seq.
    ///
    /// A log can hold a number over a `bigint`, from a core that did not
    /// refuse it (F5-J90). It names no message to go on from.
    pub async fn last_key_number(&self, prefix: &str) -> Result<u64, StoreError> {
        let last = self.query_last_key_number(prefix);
        limit::within(self.answer_within, "the search for the last key", last).await
    }

    async fn query_last_key_number(&self, prefix: &str) -> Result<u64, StoreError> {
        let row = self
            .client
            .query_one(
                "select coalesce(
                     max(substr(idempotency_key, length($1) + 1)::numeric)
                         filter (where substr(idempotency_key, length($1) + 1)::numeric
                             <= 9223372036854775807),
                     0)::bigint
                 from events
                 where left(idempotency_key, length($1)) = $1
                   and substr(idempotency_key, length($1) + 1) ~ '^[0-9]+$'",
                &[&prefix],
            )
            .await?;
        Ok(u64::try_from(row.get::<_, i64>(0))?)
    }

    /// Connects without TLS, for a local or embedded server. A core connects
    /// with [`Store::connect_as_core`].
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        limit::connected(Self::open(&Self::config(url)?)).await
    }

    fn config(url: &str) -> Result<tokio_postgres::Config, StoreError> {
        let config: tokio_postgres::Config = url.parse().map_err(|_| StoreError::Url)?;
        let named = |host: &Host| !matches!(host, Host::Tcp(name) if name.is_empty());
        if !config.get_hosts().iter().any(named) && config.get_hostaddrs().is_empty() {
            return Err(StoreError::NoHost);
        }
        Ok(config)
    }

    async fn open(config: &tokio_postgres::Config) -> Result<Self, StoreError> {
        let (client, connection) = config.connect(NoTls).await?;
        let (ending, ended) = mpsc::channel(1);
        tokio::spawn(async move {
            // It ends without an error when the client is dropped.
            if let Err(error) = connection.await {
                ending.send(error).await.ok();
            }
        });
        let pid = client.query_one("select pg_backend_pid()", &[]).await?;
        Ok(Self {
            client,
            config: config.clone(),
            pid: pid.get(0),
            ended,
            before_commit: None,
            on_wait: None,
            step: fc_domain::step,
            answer_within: ANSWER_WITHIN,
        })
    }

    /// Connects as the one core of the database (F8-J19). Fails with
    /// [`StoreError::AnotherCore`] while another one holds it.
    ///
    /// The lock is of the session, so Postgres gives it up when the connection
    /// ends, however the core died, and the store never holds it longer than it
    /// can write. A pooler that shares a session among its clients breaks that.
    ///
    /// Over TCP a peer can vanish without a word, and Postgres can then give the
    /// lock to another core. This side notices 10 s after it last heard of the
    /// other, or 10 s after a pass that began meanwhile: within 25 s, as a pass
    /// comes every 15 s.
    pub async fn connect_as_core(url: &str) -> Result<Self, StoreError> {
        limit::connected(Self::take_as_core(Self::config(url)?)).await
    }

    async fn take_as_core(mut config: tokio_postgres::Config) -> Result<Self, StoreError> {
        config
            .keepalives(true)
            .keepalives_idle(Duration::from_secs(5))
            .keepalives_interval(Duration::from_secs(5))
            .keepalives_retries(2)
            .tcp_user_timeout(Duration::from_secs(10));
        let store = Self::open(&config).await?;
        // A server can be set to end a quiet session, and a core can be quiet.
        store
            .client
            .batch_execute("set idle_session_timeout = 0")
            .await?;
        let row = store
            .client
            .query_one("select pg_try_advisory_lock($1)", &[&CORE_LOCK])
            .await?;
        if row.get(0) {
            return Ok(store);
        }
        let here = "select current_database()::text";
        let here: String = store.client.query_one(here, &[]).await?.get(0);
        let holder = cores(&store.client).await?;
        let holder = holder.into_iter().find(|(database, _)| *database == here);
        let holder = holder.map_or_else(|| "which has just ended".into(), |(_, core)| core);
        Err(StoreError::AnotherCore { holder })
    }

    /// Watches over a call that has no limit, on this connection.
    #[must_use]
    pub fn watch(&self) -> Watch {
        Watch {
            config: self.config.clone(),
            pid: self.pid,
        }
    }

    /// Waits for the end of the connection, and with it of the lock. `None` when
    /// the end was told before.
    pub async fn connection_ended(&mut self) -> Option<StoreError> {
        self.ended.recv().await.map(StoreError::Postgres)
    }

    /// Brings the schema to this code's version. Safe to run on every boot.
    /// Fails with [`StoreError::NewerSchema`] when it is past that already, and
    /// with [`StoreError::Restored`] after a restore. It then changes nothing.
    pub async fn migrate(&mut self) -> Result<(), StoreError> {
        restore::refuse_a_restored(&self.client).await?;
        schema::migrate(&mut self.client).await
    }

    /// Fails when a restore would refuse a dump of this database for its schema: a
    /// newer version made it ([`StoreError::NewerSchema`]), or a part of it is
    /// missing or changed ([`StoreError::Incomplete`]). It makes the schema a second
    /// time in a transaction that it does not commit.
    pub async fn check_schema(&mut self) -> Result<(), StoreError> {
        schema::check(&mut self.client).await
    }

    /// One view for the reads that must agree. A core that runs, or one that
    /// was killed with a commit under way, can append between two reads.
    pub async fn snapshot(&mut self) -> Result<Snapshot<'_>, StoreError> {
        let tx = self
            .client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        // Postgres fixes the view at the first query, not at `begin`.
        tx.query_one("select 1", &[]).await?;
        Ok(Snapshot { tx })
    }

    /// Every event, in log order.
    pub async fn load_events(&self) -> Result<Vec<Event>, StoreError> {
        events_to(&self.client, u64::MAX).await
    }

    /// The state rebuilt by folding every event.
    pub async fn rebuild(&self) -> Result<State, StoreError> {
        Ok(fc_domain::replay::fold(&self.load_events().await?))
    }

    /// The state to start from: the projection when it stands at the end of
    /// the log, else a rebuild from the events (J88 step 1).
    ///
    /// Postgres can still be committing the last pass of a core that was
    /// killed. That pass holds the table lock, so the reads wait for its end.
    /// `row share` conflicts with that lock and not with a vacuum.
    pub async fn load_state(&mut self) -> Result<State, StoreError> {
        let mut tx = self.client.transaction().await?;
        let free = tx
            .batch_execute("lock table events in row share mode nowait")
            .await;
        if let Err(error) = free {
            if error.code() != Some(&SqlState::LOCK_NOT_AVAILABLE) {
                return Err(error.into());
            }
            tx.rollback().await?;
            if let Some(on_wait) = &self.on_wait {
                on_wait();
            }
            tx = self.client.transaction().await?;
            tx.batch_execute("lock table events in row share mode")
                .await?;
        }
        let log_seq = tx
            .query_one("select coalesce(max(seq), 0) from events", &[])
            .await?;
        let log_seq = u64::try_from(log_seq.get::<_, i64>(0))?;
        match projection(&tx).await? {
            Some((seq, state)) if seq == log_seq => Ok(state),
            _ => Ok(fc_domain::replay::fold(&events_to(&tx, u64::MAX).await?)),
        }
    }

    /// Deletes every stored state, so that the next start folds the log, whatever its
    /// version is (F8-J12). Only on a store of [`Store::connect_as_core`]: a core that
    /// runs would write its state back at its next pass. Returns the name of each and the
    /// event at which it stood, and the last event of the log.
    pub async fn forget_projections(&self) -> Result<(Vec<(String, u64)>, u64), StoreError> {
        let forgotten = self
            .client
            .query("delete from projection returning name, seq", &[])
            .await?;
        let forgotten: Result<Vec<_>, StoreError> = forgotten
            .iter()
            .map(|row| Ok((row.get(0), u64::try_from(row.get::<_, i64>(1))?)))
            .collect();
        let last = "select coalesce(max(seq), 0) from events";
        let last: i64 = self.client.query_one(last, &[]).await?.get(0);
        Ok((forgotten?, u64::try_from(last)?))
    }

    /// The writer's pass for one input, in one transaction: a `tick.clock`
    /// at `now` with its decisions, then the input with its decisions, then
    /// the projection. `state` moves forward only when the transaction
    /// commits. `core.booted` carries its own time, so no tick precedes it.
    ///
    /// A duplicate idempotency key records nothing, not even the tick, and
    /// leaves `state` as it was.
    ///
    /// J124: when the input's pass does not settle, nothing of it or of its
    /// tick is recorded. An `input.refused` takes the input's place, with
    /// its actor and its idempotency key.
    ///
    /// J131: when the tick's own pass does not settle, the fault is the
    /// state's at this time and not the input's. Nothing is recorded, the
    /// key stays free, and the error is [`StoreError::TickUnsettled`], so
    /// the same input can be recorded once the rule is fixed.
    pub async fn submit(
        &mut self,
        state: &mut State,
        now: Timestamp,
        input: NewEvent,
    ) -> Result<Appended, StoreError> {
        self.record(state, now, input, |_, input| Ok(Cow::Borrowed(input)))
            .await
    }

    /// As `submit`, for a command of a person: `State::admit` is asked on the
    /// state after the tick, which is the one that the command is folded on. The
    /// tick can change what the caller had checked. A task gets its id there too.
    /// A refused command records nothing, not even the tick, and the key stays
    /// free.
    pub async fn command(
        &mut self,
        state: &mut State,
        now: Timestamp,
        command: NewEvent,
    ) -> Result<Appended, StoreError> {
        self.record(state, now, command, admitted).await
    }

    async fn record(
        &mut self,
        state: &mut State,
        now: Timestamp,
        input: NewEvent,
        check: Check,
    ) -> Result<Appended, StoreError> {
        match self.transact(state, now, &input, check).await {
            Err(StoreError::Unsettled(unsettled)) => {
                let refused = EventBody::InputRefused(InputRefused {
                    input: input.body.type_name().to_owned(),
                    reason: unsettled.to_string(),
                });
                let refusal = NewEvent {
                    body: refused,
                    ..input
                };
                self.transact(state, now, &refusal, check).await
            }
            done => done,
        }
    }

    async fn transact(
        &mut self,
        state: &mut State,
        now: Timestamp,
        input: &NewEvent,
        check: Check,
    ) -> Result<Appended, StoreError> {
        let (limit, call) = (self.answer_within, input.body.type_name());
        let recorded = Box::pin(self.record_pass(state, now, input, check));
        limit::within(limit, call, recorded).await
    }

    async fn record_pass(
        &mut self,
        state: &mut State,
        now: Timestamp,
        input: &NewEvent,
        check: Check,
    ) -> Result<Appended, StoreError> {
        let step = self.step;
        let tx = self.client.transaction().await?;
        tx.batch_execute("lock table events in exclusive mode")
            .await?;
        if let Some(key) = &input.idem_key
            && let Some(first) = first_result(&tx, key).await?
        {
            return Ok(Appended::Duplicate(first));
        }
        let mut next = state.clone();
        let mut events = Vec::new();
        // A refusal stands in for a pass that did not settle, which may be
        // the tick's own, so no tick precedes it.
        if !matches!(
            input.body,
            EventBody::CoreBooted(_) | EventBody::TickClock(_) | EventBody::InputRefused(_)
        ) {
            let tick = NewEvent::new(
                Actor::Core,
                EventBody::TickClock(TickClock {
                    tick_no: next.tick_no + 1,
                    now,
                    trigger: TickTrigger::Input,
                }),
            );
            match pass(&tx, now, &mut next, &tick, step).await {
                Err(StoreError::Unsettled(unsettled)) => {
                    return Err(StoreError::TickUnsettled(unsettled));
                }
                ticked => events.extend(ticked?),
            }
        }
        let input = check(&next, input).map_err(|refused| StoreError::Refused(refused.0))?;
        events.extend(pass(&tx, now, &mut next, &input, step).await?);
        if let Some(hook) = &self.before_commit {
            hook(&events, &next);
        }
        tx.commit().await?;
        *state = next;
        Ok(Appended::New(events))
    }

    /// The periodic tick: a `tick.clock` at `now` and what the rules decide
    /// at that time.
    pub async fn tick(
        &mut self,
        state: &mut State,
        now: Timestamp,
    ) -> Result<Vec<Event>, StoreError> {
        let tick = EventBody::TickClock(TickClock {
            tick_no: state.tick_no + 1,
            now,
            trigger: TickTrigger::Periodic,
        });
        let appended = self
            .submit(state, now, NewEvent::new(Actor::Core, tick))
            .await?;
        Ok(appended.events().to_vec())
    }
}

/// One pass inside the writer's transaction: fold, decide, append.
async fn pass(
    tx: &Transaction<'_>,
    now: Timestamp,
    state: &mut State,
    input: &NewEvent,
    step: Step,
) -> Result<Vec<Event>, StoreError> {
    let decisions = step(state, &input.body)?;
    match append(tx, now, input, &decisions, state).await? {
        Appended::New(events) | Appended::Duplicate(events) => Ok(events),
    }
}
