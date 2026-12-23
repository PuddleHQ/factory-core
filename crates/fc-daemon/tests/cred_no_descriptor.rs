//! The helper socket's server ends when it cannot accept. The accept fails
//! because this test process may open no further descriptor. The limit and
//! the descriptor numbers belong to the whole process. Beside another test,
//! that test's sockets fail, or a descriptor it closes lets the accept
//! succeed and the server never ends. So this test has a binary to itself.

use std::os::fd::AsRawFd;

use fc_daemon::cred::Creds;
use fc_daemon::spool::{Outbox, Spool};
use nix::sys::resource::{Resource, getrlimit, setrlimit};

#[tokio::test]
async fn the_helper_socket_stops_with_the_error_that_ends_its_accepts() {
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
