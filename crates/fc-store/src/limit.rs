//! The limit on the wait for an answer from Postgres (F8-J21), and the watch over
//! a call that has none (F8-J25).

use crate::{Store, StoreError};
use fc_domain::knobs;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_postgres::Config;

/// `CLOCK_GAP`: a pass that takes longer ends the core at the next pass anyway,
/// so this limit ends no core that would go on without it.
pub const ANSWER_WITHIN: Duration = Duration::from_millis(knobs::CLOCK_GAP.0 as u64);

/// A new connection and what makes it ready, which wait for no lock.
pub(crate) async fn connected<T>(
    connect: impl Future<Output = Result<T, StoreError>>,
) -> Result<T, StoreError> {
    within(Duration::from_secs(30), "a new connection", connect).await
}

/// The answer to `call`, or [`StoreError::NoAnswer`] after `limit` on the real
/// clock, which a test that pauses the one of tokio leaves running.
pub async fn within<T>(
    limit: Duration,
    call: &str,
    answer: impl Future<Output = Result<T, StoreError>>,
) -> Result<T, StoreError> {
    // Dropped with the answer, which ends the wait of the thread.
    let (_answered, wait) = channel::<()>();
    let (tell, late) = oneshot::channel();
    // No task of tokio: a paused clock stands still for as long as one blocks.
    std::thread::spawn(move || {
        if wait.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            tell.send(()).ok();
        }
    });
    tokio::select! {
        biased;
        answer = answer => answer,
        Ok(()) = late => Err(StoreError::NoAnswer {
            call: call.to_owned(),
            secs: limit.as_secs(),
        }),
    }
}

/// Tells a call that waits for a lock, or has much to do, from one whose answer
/// never comes. No length of time does that. So it asks Postgres on a new
/// connection, again and again, whether the session of the call is still there.
#[derive(Clone)]
pub struct Watch {
    pub(crate) config: Config,
    /// The process of Postgres that serves the session.
    pub(crate) pid: i32,
}

/// The time between two looks.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// How long a look may take: a new connection and one question, which wait for no lock.
const LOOK_WITHIN: Duration = Duration::from_secs(30);

/// How long Postgres may leave every look without an answer. The session can live
/// all the same, and with it a restore of hours, so a short fault ends nothing.
const SILENT_FOR: Duration = Duration::from_mins(2);

impl Watch {
    /// What `work` gives, for as long as it takes. [`StoreError::Lost`] once
    /// Postgres does not have the session any more, or does not answer at all.
    pub async fn over<T, E: From<StoreError>>(
        &self,
        call: &str,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        // A task of its own, because the work can hold up its thread for longer than
        // a look may take. It ends with this set.
        let mut looks = JoinSet::new();
        let watch = self.clone();
        looks.spawn(async move { lost(LOOK_WITHIN, || watch.is_there()).await });
        tokio::select! {
            biased;
            done = work => done,
            Some(Ok(why)) = looks.join_next() => {
                Err(E::from(StoreError::Lost { call: call.to_owned(), why }))
            }
        }
    }

    async fn is_there(&self) -> Result<bool, StoreError> {
        let beside = Store::open(&self.config).await?;
        let sql = "select exists (select from pg_stat_activity where pid = $1)";
        let row = beside.client.query_one(sql, &[&self.pid]).await?;
        Ok(row.get(0))
    }
}

/// Returns when no answer can come any more, with the reason. `is_there` asks Postgres
/// for the session, and may take `within`.
async fn lost<F>(within: Duration, is_there: impl Fn() -> F) -> String
where
    F: Future<Output = Result<bool, StoreError>>,
{
    let mut answered = Instant::now();
    while answered.elapsed() < SILENT_FOR {
        tokio::time::sleep(LOOK_EVERY).await;
        match self::within(within, "a look", is_there()).await {
            Ok(true) => answered = Instant::now(),
            Ok(false) => return "Postgres has ended its session".to_owned(),
            // Who refuses a connection is there: it can have too many.
            Err(StoreError::Postgres(e)) if e.as_db_error().is_some() => answered = Instant::now(),
            Err(_) => {}
        }
    }
    let secs = SILENT_FOR.as_secs();
    format!("Postgres has answered no new connection for {secs} s")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    #[tokio::test(start_paused = true)]
    async fn a_look_that_gets_no_answer_ends_and_counts_as_silence() {
        let look = std::future::pending::<Result<bool, StoreError>>;
        let start = Instant::now();

        let why = lost(Duration::from_millis(20), look).await;

        assert_eq!(why, "Postgres has answered no new connection for 120 s");
        assert_eq!(start.elapsed().as_secs(), 120);
    }

    /// A Postgres with no place for one more connection still has the session of a long
    /// restore, which must not end for that.
    #[tokio::test(start_paused = true)]
    async fn a_postgres_that_refuses_the_connection_of_a_look_has_answered() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let fields = b"SFATAL\0VFATAL\0C53300\0Msorry, too many clients already\0\0";
            let length = u32::try_from(fields.len() + 4).unwrap().to_be_bytes();
            let refusal = [&b"E"[..], &length, fields].concat();
            loop {
                let (mut client, _) = listener.accept().await.unwrap();
                let length = client.read_u32().await.unwrap() as usize;
                let mut hello = vec![0; length - 4];
                client.read_exact(&mut hello).await.unwrap();
                client.write_all(&refusal).await.unwrap();
            }
        });
        let config: Config = format!("host=127.0.0.1 port={port} user=core")
            .parse()
            .unwrap();
        let refused = Cell::new(0);
        let look = async || {
            if refused.get() == 30 {
                return Ok(false);
            }
            refused.set(refused.get() + 1);
            Store::open(&config).await.map(|_| true)
        };
        let start = Instant::now();

        let why = lost(LOOK_WITHIN, look).await;

        assert_eq!(why, "Postgres has ended its session");
        assert_eq!(start.elapsed().as_secs(), 310);
    }

    /// Two faults of 110 s, and then the end of the session.
    #[tokio::test(start_paused = true)]
    async fn silence_counts_from_the_last_answer() {
        let mut looks = Vec::from([Ok(false)]);
        for _ in 0..2 {
            looks.push(Ok(true));
            looks.extend(std::iter::repeat_with(|| Err(StoreError::NoHost)).take(11));
        }
        let looks = RefCell::new(looks);
        let look = || std::future::ready(looks.borrow_mut().pop().unwrap());
        let start = Instant::now();

        let why = lost(LOOK_WITHIN, look).await;

        assert_eq!(why, "Postgres has ended its session");
        assert_eq!(start.elapsed().as_secs(), 250);
    }
}
