//! `factory-core`: the shell around `fc-domain` (ARCHITECTURE.md, process
//! and effect model). One writer task owns the store and the state; the
//! gRPC servers, the effect runner, the GitHub poller and the timer send it
//! inputs.

pub mod backup;
pub mod boot;
pub mod config;
pub mod convert;
pub mod crash;
mod decisions;
pub mod effects;
mod folder;
pub mod hostlink;
pub mod kill;
pub mod operator;
mod page;
pub mod poller;
mod queue;
mod stops;
mod surgeries;
pub mod tls;
pub mod writer;

use config::{Config, GitHubBackend};
use fc_domain::payload::CoreBooted;
use fc_domain::{EventBody, knobs};
use fc_github::{FileFake, GitHub, HttpGitHub};
use fc_proto::hostlink::v1::host_link_server::HostLinkServer;
use fc_proto::link;
use fc_proto::operator::v1::operator_server::OperatorServer;
use std::sync::Arc;
use std::time::Duration;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Identity, Server, ServerTlsConfig};
use writer::Writer;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// Writes one diagnostic line to stderr, prefixed with the process name.
#[expect(
    clippy::print_stderr,
    reason = "the core's diagnostics are its stderr, which its supervisor keeps"
)]
pub(crate) fn diag(message: std::fmt::Arguments<'_>) {
    eprintln!("factory-core: {message}");
}

/// Writes one line of a command's answer to stdout.
#[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
pub(crate) fn say(line: &str) {
    println!("{line}");
}

/// Ends the process when `task` panics. The writer, the effect runner and
/// the poller run for the life of the core: without one of them it would
/// still answer and record or do nothing, so it stops, and the restart
/// rebuilds from the store (J88). A task that returns has seen the writer
/// stop, which is the shutdown.
#[expect(
    clippy::exit,
    reason = "J88: a core task that panicked ends the process and the restart rebuilds from the store"
)]
pub fn supervise(name: &'static str, task: tokio::task::JoinHandle<()>) {
    tokio::spawn(async move {
        if let Err(error) = task.await {
            diag(format_args!("{name} stopped, stopping: {error}"));
            std::process::exit(70);
        }
    });
}

/// Lowercase hex, two digits per byte.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0xf])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// A boot id: the boot's start time and process id, unique per boot.
fn boot_id() -> String {
    format!("{}-{}", writer::now().0, std::process::id())
}

/// Boots the core in the order of J88 and serves until the process ends.
pub async fn run(config: Config) -> Result<(), Error> {
    kill::check_env()?;
    fc_github::install_crypto_provider();
    let tls = tls::ensure(&config.tls_dir, &config.tls_names)?;
    let identity = Identity::from_pem(std::fs::read(&tls.cert)?, std::fs::read(&tls.key)?);

    // 1. Load the projection, or rebuild it, and record core.booted.
    let (mut store, state) = boot::load(&config.database_url).await?;
    store.on_before_commit(Box::new(|events, state| {
        for event in events {
            if let EventBody::JobAssignPending(pending) = &event.body {
                kill::in_job("dispatch-before-commit", state, pending.at.job_id);
            }
            if let EventBody::ResultReceived(result) = &event.body {
                kill::in_job("result-before-commit", state, result.at.job_id);
            }
        }
    }));
    let booted = CoreBooted {
        core_version: VERSION.into(),
        boot_id: boot_id(),
        at: writer::now(),
        config: config.runtime.clone(),
        rules_version: fc_domain::RULES_VERSION,
    };
    let writer = Writer::start(store, state, booted).await?;
    // Said before a person needs one in the middle of a fault.
    if let Err(why) = surgeries::bug_repo(&writer.state(), config.factory_repo.as_ref()) {
        diag(format_args!(
            "no surgery that needs a new bug can be opened: {why}"
        ));
    }
    crash::record(&writer, &config).await?;
    match &config.github {
        GitHubBackend::Http(credentials) => {
            let gh = HttpGitHub::new(credentials.clone())?;
            serve(gh, writer, &config, identity).await
        }
        GitHubBackend::Fake(path) => serve(FileFake::open(path), writer, &config, identity).await,
    }
}

/// The server asks a client that is quiet for this long whether it is there.
const PING_AFTER: Duration = Duration::from_secs(60);
/// It closes the connection of one that says nothing for as long as this. A daemon
/// that comes back earlier goes on with its runs, and the core gives up a host only
/// then.
const HOST_LOST: Duration = Duration::from_millis(knobs::HOST_LOST.0 as u64);

/// The server of the core, before it has its services. It closes the connection of a
/// client that is gone.
fn pinging_server() -> Server {
    Server::builder()
        .http2_keepalive_interval(Some(PING_AFTER))
        .http2_keepalive_timeout(Some(HOST_LOST.saturating_sub(PING_AFTER)))
}

fn server_tls(identity: Identity) -> ServerTlsConfig {
    ServerTlsConfig::new()
        .identity(identity)
        .timeout(link::CONNECT_WITHIN)
}

async fn serve<G: GitHub>(
    gh: G,
    writer: Writer,
    config: &Config,
    identity: Identity,
) -> Result<(), Error> {
    let gh = Arc::new(gh);
    // 2. Accept daemon re-registrations, and operator commands.
    let enrolment = writer.clone();
    let hostlink = hostlink::HostLinkService::new(
        writer.clone(),
        gh.clone(),
        Arc::new(config.remotes.clone()),
    );
    let operator = Arc::new(operator::OperatorService::new(
        writer.clone(),
        config.operator_tokens.clone(),
        config.dev_mode(),
        config.factory_repo.clone(),
    ));
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    let local_addr = listener.local_addr()?;
    #[expect(
        clippy::print_stdout,
        reason = "the listening line on stdout tells a supervisor the bound address"
    )]
    {
        println!("factory-core {VERSION} listening on {local_addr}");
    }
    // The factory does its work without the page too.
    if let Some(page) = &config.page
        && let Err(why) = page::open(page, operator.clone()).await
    {
        diag(format_args!("there is no page: {why}"));
    }
    let server = pinging_server()
        .tls_config(server_tls(identity))?
        .add_service(InterceptedService::new(
            HostLinkServer::new(hostlink).max_decoding_message_size(link::MESSAGE_MAX),
            move |call: tonic::Request<()>| {
                hostlink::enrolled(&enrolment.state(), call.metadata()).map(|()| call)
            },
        ))
        .add_service(OperatorServer::from_arc(operator))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener));
    // 3. Resume open intents; 4. the writer ticks, and GitHub is read.
    supervise(
        "the effect runner",
        tokio::spawn(effects::run(
            gh.clone(),
            writer.clone(),
            config.required_checks.clone(),
        )),
    );
    let cadence = poller::Cadence {
        fast: config.poll_fast,
        slow: config.poll_slow,
        late: Duration::from_secs(10),
    };
    supervise("the poller", tokio::spawn(poller::run(gh, writer, cadence)));
    Ok(server.await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_stream::wrappers::TcpListenerStream;
    use tonic::service::Routes;

    /// The seconds until `server` closes the connection of a client that says `first`
    /// and then nothing. The clock is paused, and goes on when nothing else can.
    async fn closed_after(mut server: Server, first: &[u8]) -> u64 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let router = server.add_routes(Routes::default());
        tokio::spawn(router.serve_with_incoming(TcpListenerStream::new(listener)));
        let start = tokio::time::Instant::now();
        client.write_all(first).await.unwrap();
        // A close with something unread is an error here, and an end all the same.
        client.read_to_end(&mut Vec::new()).await.ok();
        start.elapsed().as_secs()
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_answers_no_ping_is_closed_when_the_core_gives_up_its_host() {
        // The preface of HTTP/2 and empty SETTINGS.
        let hello = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";
        assert_eq!(closed_after(pinging_server(), hello).await, 600);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_begins_no_tls_is_closed_after_30_s() {
        fc_github::install_crypto_provider();
        let dir = tempfile::tempdir().unwrap();
        let files = tls::ensure(dir.path(), &["localhost".to_owned()]).unwrap();
        let read = |path| std::fs::read(path).unwrap();
        let identity = Identity::from_pem(read(files.cert), read(files.key));

        let server = pinging_server().tls_config(server_tls(identity)).unwrap();

        assert_eq!(closed_after(server, b"").await, 30);
    }
}
