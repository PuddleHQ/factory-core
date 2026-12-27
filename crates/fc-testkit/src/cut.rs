//! A connection to Postgres that breaks at a chosen request, for tests that try
//! every one.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use crate::postgres::url_host;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;
use tokio_postgres::Config;
use tokio_postgres::config::Host;

/// What happens to the request at which the connection breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// Postgres never gets it.
    Request,
    /// Postgres carries it out, and nobody is told.
    Answer,
    /// Postgres never gets it and loses the connection, and the client's side
    /// stays open, as with a proxy between them that says nothing.
    Unseen,
}

struct Plan {
    at: AtomicU32,
    lost: Lost,
    seen: AtomicU32,
    connections: AtomicU32,
    now: Notify,
}

/// Stands before a server, for all connections to [`Cut::url`]. It breaks one of
/// them, once: later ones work.
pub struct Cut {
    pub url: String,
    dir: PathBuf,
    plan: Arc<Plan>,
}

impl Cut {
    /// Breaks the connection of the request number `at`, counted from 0 over all
    /// connections. `url` is of a [`crate::TestServer`].
    pub fn new(url: &str, at: u32, lost: Lost) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let config: Config = url.parse().expect("the URL of a test server");
        let Some(Host::Unix(server)) = config.get_hosts().first() else {
            panic!("a test server listens on a socket");
        };
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fc-cut-{}-{number}", std::process::id()));
        std::fs::create_dir(&dir).expect("a folder for the socket");
        let socket = ".s.PGSQL.5432";
        let listener = UnixListener::bind(dir.join(socket)).expect("the socket is new");
        let plan = Arc::new(Plan {
            at: AtomicU32::new(at),
            lost,
            seen: AtomicU32::new(0),
            connections: AtomicU32::new(0),
            now: Notify::new(),
        });
        let (to, planned) = (server.join(socket), plan.clone());
        tokio::spawn(async move {
            loop {
                let (client, _) = listener.accept().await.expect("a new connection");
                planned.connections.fetch_add(1, Ordering::SeqCst);
                let server = UnixStream::connect(&to).await.expect("the server runs");
                let ((mut from_client, mut to_client), (from_server, to_server)) =
                    (client.into_split(), server.into_split());
                let plan = planned.clone();
                // Whichever ends takes the other with it, and both connections.
                tokio::spawn(async move {
                    let lost_at = AtomicU32::new(NONE);
                    let broken = tokio::select! {
                        broken = requests(&mut from_client, to_server, &plan, &lost_at) => broken,
                        _ = answers(from_server, &mut to_client, &lost_at) => Ok(()),
                        () = plan.now.notified() => return,
                    };
                    if broken.is_ok() && plan.lost == Lost::Unseen {
                        std::future::pending::<()>().await;
                    }
                });
            }
        });
        Self {
            url: url.replace(&url_host(server), &url_host(&dir)),
            dir,
            plan,
        }
    }

    /// Whether the request came at which the connection breaks.
    #[must_use]
    pub fn happened(&self) -> bool {
        self.plan.seen.load(Ordering::SeqCst) > self.plan.at.load(Ordering::SeqCst)
    }

    /// How many connections were made so far, also those that Postgres refused.
    #[must_use]
    pub fn connections(&self) -> u32 {
        self.plan.connections.load(Ordering::SeqCst)
    }

    /// Breaks the connections that are there. Postgres goes on with what it got,
    /// and sees only then that nobody waits for the answer.
    pub fn now(&self) {
        self.plan.now.notify_waiters();
    }

    /// As [`Self::now`], and nobody listens any more.
    pub fn for_good(&self) {
        std::fs::remove_dir_all(&self.dir).expect("the folder of the socket is there");
        self.now();
    }

    /// Breaks the connection at the request that comes next.
    pub fn at_the_next(&self) {
        self.after(0);
    }

    /// Breaks the connection at the request that comes after `requests` more.
    pub fn after(&self, requests: u32) {
        let next = self.plan.seen.load(Ordering::SeqCst);
        self.plan.at.store(next + requests, Ordering::SeqCst);
    }
}

impl Drop for Cut {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// One message: its type, except for the first of a client, then its length and
/// the rest.
async fn message(from: &mut OwnedReadHalf, typed: bool) -> io::Result<Vec<u8>> {
    let mut head = vec![0; if typed { 5 } else { 4 }];
    from.read_exact(&mut head).await?;
    let length = head
        .iter()
        .skip(usize::from(typed))
        .fold(0, |length, byte| length << 8 | usize::from(*byte));
    let mut rest = vec![0; length - 4];
    from.read_exact(&mut rest).await?;
    head.extend(rest);
    Ok(head)
}

/// No answer of the connection gets lost.
const NONE: u32 = u32::MAX;

/// Ends well when it breaks the connection. `lost_at` becomes the number of the
/// request whose answer gets lost. The start of the connection is number 0.
async fn requests(
    from: &mut OwnedReadHalf,
    mut to: OwnedWriteHalf,
    plan: &Plan,
    lost_at: &AtomicU32,
) -> io::Result<()> {
    to.write_all(&message(from, false).await?).await?;
    let mut number = 0;
    loop {
        let message = message(from, true).await?;
        // Postgres answers after a query, and after a sync.
        if matches!(message.first(), Some(b'Q' | b'S')) {
            number += 1;
            let at = plan.at.load(Ordering::SeqCst);
            if plan.seen.fetch_add(1, Ordering::SeqCst) == at {
                if plan.lost != Lost::Answer {
                    return Ok(());
                }
                lost_at.store(number, Ordering::SeqCst);
            }
        }
        to.write_all(&message).await?;
    }
}

/// A client can send its next request before the end of the last answer comes, so
/// the answers are counted too.
async fn answers(
    mut from: OwnedReadHalf,
    to: &mut OwnedWriteHalf,
    lost_at: &AtomicU32,
) -> io::Result<()> {
    let mut number = 0;
    loop {
        let message = message(&mut from, true).await?;
        let is_lost = number == lost_at.load(Ordering::SeqCst);
        if !is_lost {
            to.write_all(&message).await?;
        }
        // Ready for the next request, so done with this one.
        if message.first() == Some(&b'Z') {
            if is_lost {
                return Ok(());
            }
            number += 1;
        }
    }
}
