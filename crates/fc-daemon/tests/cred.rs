//! The job tokens a helper call gets (flow 5 §3.9): a fresh one asked for
//! before each call, waited for while the held one is about to expire, and
//! a refresh asked once per grant as expiry nears.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fc_daemon::cred::Creds;
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{TokenGrant, TokenRequest, daemon_msg::Body};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Rig {
    dir: tempfile::TempDir,
    outbox: Outbox,
    creds: Arc<Creds>,
}

impl Rig {
    async fn serving() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let outbox = Outbox::new(Spool::open(&dir.path().join("spool"), "boot-c").unwrap());
        let creds = Creds::new(outbox.clone());
        let socket = dir.path().join("cred.sock");
        // A socket file left by an earlier run is replaced.
        std::fs::write(&socket, "stale").unwrap();
        let serving = creds.clone();
        let path = socket.clone();
        tokio::spawn(async move { serving.serve(&path).await });
        while !std::fs::metadata(&socket).is_ok_and(|m| m.file_type().is_socket()) {
            tokio::task::yield_now().await;
        }
        Self { dir, outbox, creds }
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("cred.sock")
    }

    fn grant(&self, job: &str, token: &str, expires_at: Option<SystemTime>) {
        self.creds.grant(&TokenGrant {
            job_id: job.into(),
            attempt: 1,
            token: token.into(),
            expires_at: expires_at.map(Into::into),
        });
    }

    /// One helper call for `job`'s attempt 1, as `factory-daemon
    /// git-credential` makes it, once the daemon has asked for a token.
    async fn ask(&self, job: &str) -> tokio::task::JoinHandle<String> {
        let asked = self.requests().len();
        let call = tokio::spawn(ask(self.socket(), format!("{job}\n1\n")));
        while self.requests().len() == asked {
            self.outbox.changed().await;
        }
        call
    }

    fn requests(&self) -> Vec<Body> {
        self.outbox
            .spool()
            .after(&|_| 0)
            .into_iter()
            .map(|m| m.body.unwrap())
            .collect()
    }
}

async fn ask(socket: PathBuf, request: String) -> String {
    let mut s = tokio::net::UnixStream::connect(&socket).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    s.shutdown().await.unwrap();
    let mut reply = String::new();
    s.read_to_string(&mut reply).await.unwrap();
    reply
}

fn request(job: &str) -> Body {
    Body::TokenRequest(TokenRequest {
        job_id: job.into(),
        attempt: 1,
    })
}

fn credentials(token: &str) -> String {
    format!("username=x-access-token\npassword={token}\n")
}

fn in_minutes(m: u64) -> SystemTime {
    SystemTime::now() + Duration::from_mins(m)
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn a_call_before_any_grant_waits_for_the_grant() {
    let rig = Rig::serving().await;
    assert_eq!(mode(&rig.socket()), 0o600);
    let call = rig.ask("J-1").await;
    rig.grant("J-1", "tok-1", Some(in_minutes(60)));
    assert_eq!(call.await.unwrap(), credentials("tok-1"));
    assert_eq!(rig.requests(), [request("J-1")]);
}

#[tokio::test]
async fn a_token_about_to_expire_is_replaced_by_the_fresh_grant() {
    let rig = Rig::serving().await;
    rig.grant("J-1", "tok-old", Some(in_minutes(5)));
    let call = rig.ask("J-1").await;
    rig.grant("J-1", "tok-new", Some(in_minutes(60)));
    assert_eq!(call.await.unwrap(), credentials("tok-new"));
}

#[tokio::test(start_paused = true)]
async fn a_token_about_to_expire_is_served_when_no_fresh_grant_comes_in_time() {
    let rig = Rig::serving().await;
    rig.grant("J-1", "tok-old", Some(in_minutes(5)));
    let call = rig.ask("J-1").await;
    tokio::time::advance(Duration::from_secs(21)).await;
    assert_eq!(call.await.unwrap(), credentials("tok-old"));
}

#[tokio::test(start_paused = true)]
async fn an_expired_token_or_none_is_no_credential_once_the_wait_is_over() {
    let rig = Rig::serving().await;
    rig.grant(
        "J-1",
        "tok-gone",
        Some(SystemTime::now() - Duration::from_secs(1)),
    );
    let expired = rig.ask("J-1").await;
    let none = rig.ask("J-2").await;
    tokio::time::advance(Duration::from_secs(21)).await;
    assert_eq!(
        (expired.await.unwrap(), none.await.unwrap()),
        (String::new(), String::new())
    );
    assert_eq!(rig.requests(), [request("J-1"), request("J-2")]);
}

#[tokio::test(start_paused = true)]
async fn a_token_far_from_expiry_is_served_without_waiting() {
    let rig = Rig::serving().await;
    rig.grant("J-1", "tok-1", Some(in_minutes(60)));
    let asked_at = tokio::time::Instant::now();
    let reply = rig.ask("J-1").await.await.unwrap();
    // The clock is paused and moves only when every task waits on a timer.
    assert_eq!(
        (reply, asked_at.elapsed()),
        (credentials("tok-1"), Duration::ZERO)
    );
}

#[tokio::test(start_paused = true)]
async fn a_forgotten_attempt_gets_no_credential() {
    let rig = Rig::serving().await;
    rig.grant("J-1", "tok-1", Some(in_minutes(60)));
    rig.creds.forget(&fc_daemon::ledger::AttemptKey {
        job_id: "J-1".into(),
        attempt: 1,
    });
    let call = rig.ask("J-1").await;
    tokio::time::advance(Duration::from_secs(21)).await;
    assert_eq!(call.await.unwrap(), String::new());
}

#[tokio::test(start_paused = true)]
async fn a_refresh_is_asked_once_for_each_grant_near_its_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let outbox = Outbox::new(Spool::open(&dir.path().join("spool"), "boot-c").unwrap());
    let creds = Creds::new(outbox.clone());
    let grant = |job: &str, expires_at: Option<SystemTime>| {
        creds.grant(&TokenGrant {
            job_id: job.into(),
            attempt: 1,
            token: "t".into(),
            expires_at: expires_at.map(Into::into),
        });
    };
    grant("J-near", Some(in_minutes(5)));
    grant("J-far", Some(in_minutes(60)));
    grant("J-dev", None);
    tokio::spawn(creds.clone().watch_expiry());
    let sent = || -> Vec<Body> {
        outbox
            .spool()
            .after(&|_| 0)
            .into_iter()
            .map(|m| m.body.unwrap())
            .collect()
    };
    // The clock is paused: a sleep moves it to just before, then just after
    // the watcher's first 30 s tick.
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert_eq!(sent(), []);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(sent(), [request("J-near")]);
    // Two more ticks: the grant asked for once is not asked for again.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(sent(), [request("J-near")]);
}

#[tokio::test]
async fn the_helper_socket_stops_with_the_error_that_ends_its_accepts() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    let dir = tempfile::tempdir().unwrap();
    let outbox = Outbox::new(Spool::open(&dir.path().join("spool"), "boot-c").unwrap());
    let socket = dir.path().join("cred.sock");
    let path = socket.clone();
    let serving = tokio::spawn(async move { Creds::new(outbox).serve(&path).await });
    while !socket.exists() {
        tokio::task::yield_now().await;
    }
    // The call waits in the backlog; the server has no descriptor left to
    // accept it with.
    let _call = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    // The limit bounds descriptor numbers, not their count, and the kernel
    // hands out the lowest free number, which a probe file shows. A count of
    // /proc/self/fd misses gaps, such as an inherited descriptor 255 on a CI
    // runner, and then the accept still succeeds.
    let lowest_free = {
        use std::os::fd::AsRawFd;
        let probe = std::fs::File::open("/dev/null").unwrap();
        u64::try_from(probe.as_raw_fd()).unwrap()
    };
    setrlimit(Resource::RLIMIT_NOFILE, lowest_free, hard).unwrap();
    let ended = serving.await.unwrap();
    setrlimit(Resource::RLIMIT_NOFILE, soft, hard).unwrap();
    assert_eq!(
        ended.unwrap_err().to_string(),
        "Too many open files (os error 24)"
    );
}
