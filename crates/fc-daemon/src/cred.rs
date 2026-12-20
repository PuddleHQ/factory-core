//! The job tokens (flow 5 §3.9, F5-J11): held in memory only and served to
//! git through a credential helper on the daemon's unix socket, so a token
//! never reaches the worktree, the agent's environment or the spool.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fc_proto::hostlink::v1::{TokenGrant, TokenRequest, daemon_msg::Body};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::Notify;

use crate::ledger::AttemptKey;
use crate::spool::Outbox;

/// Ask for a fresh token when less than this remains (§3.9).
const REFRESH_BEFORE: Duration = Duration::from_mins(10);
/// How long a helper call waits for a fresher grant.
const GRANT_WAIT: Duration = Duration::from_secs(20);

struct Grant {
    token: String,
    /// `None` in the `dev` mode: the stand-in token has no expiry (J105).
    expires_at: Option<SystemTime>,
    refresh_asked: bool,
}

impl Grant {
    fn expiring(&self, now: SystemTime) -> bool {
        self.expires_at
            .is_some_and(|t| t.duration_since(now).unwrap_or_default() < REFRESH_BEFORE)
    }
    fn expired(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|t| t <= now)
    }
}

pub struct Creds {
    grants: Mutex<HashMap<AttemptKey, Grant>>,
    granted: Notify,
    outbox: Outbox,
}

impl Creds {
    #[must_use]
    pub fn new(outbox: Outbox) -> Arc<Self> {
        Arc::new(Self {
            grants: Mutex::default(),
            granted: Notify::new(),
            outbox,
        })
    }

    pub fn grant(&self, g: &TokenGrant) {
        let expires_at = g.expires_at.and_then(|t| SystemTime::try_from(t).ok());
        let key = AttemptKey {
            job_id: g.job_id.clone(),
            attempt: g.attempt,
        };
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                key,
                Grant {
                    token: g.token.clone(),
                    expires_at,
                    refresh_asked: false,
                },
            );
        self.granted.notify_waiters();
    }

    pub fn forget(&self, key: &AttemptKey) {
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    fn request(&self, key: &AttemptKey) {
        let body = Body::TokenRequest(TokenRequest {
            job_id: key.job_id.clone(),
            attempt: key.attempt,
        });
        if let Err(e) = self.outbox.send(body) {
            crate::log(&format!("spooling TokenRequest for {key:?}: {e}"));
        }
    }

    /// A helper `get`: ask the core for a fresh token (before each push), and
    /// wait for it only when the one held is about to expire.
    async fn token_for(&self, key: &AttemptKey) -> Option<String> {
        self.request(key);
        let deadline = tokio::time::Instant::now() + GRANT_WAIT;
        loop {
            let notified = self.granted.notified();
            let now = SystemTime::now();
            {
                let grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
                match grants.get(key) {
                    Some(g) if !g.expiring(now) => return Some(g.token.clone()),
                    Some(g) if tokio::time::Instant::now() >= deadline => {
                        return (!g.expired(now)).then(|| g.token.clone());
                    }
                    None if tokio::time::Instant::now() >= deadline => return None,
                    _ => {}
                }
            }
            // Woken or timed out, the loop reads the grants again either way.
            tokio::time::timeout_at(deadline, notified).await.ok();
        }
    }

    /// Asks once per grant for a refresh when under 10 min remain.
    pub async fn watch_expiry(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let now = SystemTime::now();
            let due: Vec<AttemptKey> = {
                let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
                grants
                    .iter_mut()
                    .filter(|(_, g)| g.expiring(now) && !g.refresh_asked)
                    .map(|(k, g)| {
                        g.refresh_asked = true;
                        k.clone()
                    })
                    .collect()
            };
            for key in due {
                self.request(&key);
            }
        }
    }

    /// Serves helper calls on `path` (mode 0600 in a 0700 state dir).
    pub async fn serve(self: Arc<Self>, path: &Path) -> std::io::Result<()> {
        // A socket left by an earlier run, if any; bind reports any real problem.
        std::fs::remove_file(path).ok();
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        loop {
            let (stream, _) = listener.accept().await?;
            let me = self.clone();
            tokio::spawn(async move {
                let (rd, mut wr) = stream.into_split();
                let mut lines = BufReader::new(rd).lines();
                let job_id = lines.next_line().await.ok().flatten().unwrap_or_default();
                let attempt = lines
                    .next_line()
                    .await
                    .ok()
                    .flatten()
                    .and_then(|a| a.parse().ok())
                    .unwrap_or(0);
                let key = AttemptKey { job_id, attempt };
                let reply = match me.token_for(&key).await {
                    Some(token) => format!("username=x-access-token\npassword={token}\n"),
                    None => String::new(),
                };
                // A helper that hung up gets no credentials; nothing else to do.
                wr.write_all(reply.as_bytes()).await.ok();
            });
        }
    }
}

/// `factory-daemon git-credential --socket S --job J --attempt N <op>`: the
/// helper git runs. Only `get` answers; `store` and `erase` do nothing.
pub fn helper_main(socket: &Path, job_id: &str, attempt: u32, op: &str) -> std::io::Result<()> {
    let mut attrs = String::new();
    std::io::stdin().read_to_string(&mut attrs)?;
    if op != "get" {
        return Ok(());
    }
    let mut s = std::os::unix::net::UnixStream::connect(socket)?;
    s.write_all(format!("{job_id}\n{attempt}\n").as_bytes())?;
    s.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    std::io::stdout().write_all(reply.as_bytes())
}
