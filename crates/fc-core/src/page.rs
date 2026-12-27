//! The page door: the listener on which a person's browser reaches the core (flow
//! 2 §12). It serves the built page and a JSON API. Whoever reads the page can
//! steer the factory, so `guard` keeps every other page of the browser out.

use crate::config::{OperatorActor, Page};
use crate::hostlink::bearer;
use crate::operator::{OperatorService, random_hex};
use axum::Router;
use axum::extract::{Extension, FromRequestParts, Path, Request, State};
use axum::http::header::{
    ALLOW, CACHE_CONTROL, CONNECTION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, InvalidHeaderValue,
    REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::serve::Listener;
use fc_domain::EventBody;
use files::{Files, FilesError};
use guard::Guard;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use sessions::Sessions;
use socket2::SockRef;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tonic::Code;
use tonic::metadata::MetadataMap;

mod commands;
mod files;
mod guard;
mod reads;
pub(crate) mod sessions;

#[derive(Debug, thiserror::Error)]
pub(crate) enum PageError {
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error("its address {at} cannot be used: {source}")]
    Listen {
        at: SocketAddr,
        source: std::io::Error,
    },
    #[error("it gets no name: {0}")]
    Name(std::io::Error),
    #[error("its scripts have no policy: {0}")]
    Policy(#[from] InvalidHeaderValue),
}

/// On every answer, a refusal too.
const HEADERS: [(HeaderName, &str); 4] = [
    (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (REFERRER_POLICY, "no-referrer"),
    (
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    ),
    (
        HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    ),
];

/// The one address under `/api` that answers without a session, because it gives one.
const SIGN_IN: &str = "/api/session";

/// The most connections at once. The others wait, so that the page never takes the open
/// files that the rest of the core needs.
const CONNECTIONS: usize = 64;
/// How long a client may take for the head of a request. So long a connection can also
/// stand open with no request on it.
const HEAD_LASTS: Duration = Duration::from_secs(10);
/// How long a client may leave an answer without reading any of it. The kernel ends the
/// connection then. One that has nothing to send stays, as a stream of events does.
const UNREAD_LASTS: Duration = Duration::from_secs(10);

/// What every route has.
#[derive(Clone)]
struct Door {
    guard: Arc<Guard>,
    policy: HeaderValue,
    files: Arc<Files>,
    operator: Arc<OperatorService>,
}

impl Door {
    /// Whether the request comes from the page itself, and for `/api` also from whom.
    fn admit(&self, request: &Request) -> Result<Option<OperatorActor>, Refused> {
        let (uri, headers) = (request.uri(), request.headers());
        let checked = self.guard.check(request.method(), uri, headers);
        checked.map_err(|(status, why)| Refused(status, why.to_owned()))?;
        if !guard::is_api(uri.path()) || uri.path() == SIGN_IN {
            return Ok(None);
        }
        self.person(headers).map(Some)
    }

    /// Whose session a request with these headers has.
    fn person(&self, headers: &HeaderMap) -> Result<OperatorActor, Refused> {
        self.session(headers, Sessions::person)
    }

    /// Something of the session that a request with these headers has. No token of an
    /// operator works here, because it can do more than the page.
    fn session<T>(
        &self,
        headers: &HeaderMap,
        what: fn(&Sessions, &str) -> Option<T>,
    ) -> Result<T, Refused> {
        let headers = MetadataMap::from_headers(headers.clone());
        let found = what(&self.operator.sessions, bearer(&headers)?);
        let why = "you are not signed in any more. `core page` prints a link that signs you in";
        found.ok_or_else(|| Refused(StatusCode::UNAUTHORIZED, why.to_owned()))
    }
}

/// Why a request got nothing, in words for a person.
struct Refused(StatusCode, String);

impl From<tonic::Status> for Refused {
    fn from(status: tonic::Status) -> Self {
        let known = [
            (Code::InvalidArgument, StatusCode::BAD_REQUEST),
            (Code::Unauthenticated, StatusCode::UNAUTHORIZED),
            // The state of the core does not allow it now.
            (Code::FailedPrecondition, StatusCode::CONFLICT),
        ];
        let found = known.into_iter().find(|(code, _)| *code == status.code());
        let code = found.map_or(StatusCode::INTERNAL_SERVER_ERROR, |(_, code)| code);
        Self(code, status.message().to_owned())
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        refused(self.0, &self.1)
    }
}

/// The id in the address of a request. `Path` alone refuses one that is no UTF-8 in plain
/// text, and every refusal here is JSON.
struct Id(String);

impl FromRequestParts<Door> for Id {
    type Rejection = Refused;

    async fn from_request_parts(parts: &mut Parts, door: &Door) -> Result<Self, Refused> {
        let id = Path::from_request_parts(parts, door).await;
        let Path(id) = id.map_err(|why| Refused(why.status(), why.body_text()))?;
        Ok(Self(id))
    }
}

/// What the page may load and run: its own files, and the scripts of its start file by
/// their hash. A script that a text of a worker brings in has none. Svelte writes style
/// attributes, and what such a one loads falls under the first rule.
fn policy(files: &Files) -> Result<HeaderValue, InvalidHeaderValue> {
    let scripts = files.inline_scripts();
    HeaderValue::try_from(format!(
        "default-src 'self'; script-src 'self'{scripts}; style-src-attr 'unsafe-inline'; \
         frame-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'"
    ))
}

/// Reads the files of the page, gives it a name and listens.
///
/// A browser keeps the service worker of an address for good, so another program that had
/// the address while the core was down could answer for the page. Nobody has had a name
/// that is new at each start. Browsers take every name under `localhost` for this
/// machine, `[::1]` before `127.0.0.1`, so the core has to hold both.
pub(crate) async fn open(page: &Page, operator: Arc<OperatorService>) -> Result<(), PageError> {
    let files = Files::read(&page.dir)?;
    let policy = policy(&files)?;
    let (v4, port) = listen((Ipv4Addr::LOCALHOST, page.port).into()).await?;
    let (v6, _) = listen((Ipv6Addr::LOCALHOST, port).into()).await?;
    let name = random_hex::<16>().map_err(PageError::Name)?;
    let host = format!("p{name}.localhost:{port}");
    operator.page.get_or_init(|| host.clone());
    let door = Door {
        guard: Arc::new(Guard::new(host)),
        policy,
        files: Arc::new(files),
        operator,
    };
    // The check stands around the finished routes, so none can be outside it.
    let checked = middleware::from_fn_with_state(door.clone(), guarded);
    let router = routes().layer(checked).with_state(door);
    #[expect(
        clippy::print_stdout,
        reason = "stdout says where the page is, as it says where the core listens"
    )]
    {
        println!("factory-core page on port {port}: `core page` prints its address");
    }
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    for listener in [v4, v6] {
        let served = serve(listener, router.clone(), slots.clone());
        crate::supervise("the page", tokio::spawn(served));
    }
    Ok(())
}

/// Listens there, and says on which port.
async fn listen(at: SocketAddr) -> Result<(TcpListener, u16), PageError> {
    let bound = async {
        let listener = TcpListener::bind(at).await?;
        // Each connection inherits it.
        SockRef::from(&listener).set_tcp_user_timeout(Some(UNREAD_LASTS))?;
        let port = listener.local_addr()?.port();
        Ok((listener, port))
    };
    bound
        .await
        .map_err(|source| PageError::Listen { at, source })
}

/// Every route. A handler under `/api` finds the person as an `Extension`.
fn routes() -> Router<Door> {
    Router::new()
        .route(SIGN_IN, post(commands::sign_in))
        .route("/api/me", get(me))
        .route("/api/changes", get(reads::changes))
        .route("/api/decisions", get(reads::list))
        .route("/api/decisions/{id}", get(reads::show))
        .route("/api/decisions/{id}/answer", post(commands::answer))
        .route("/api/decisions/{id}/withdraw", post(commands::withdraw))
        .route("/api/decisions/{id}/steer", post(commands::steer))
        .route("/api/decisions/{id}/defer", post(commands::defer))
        .route("/api/decisions/{id}/redraft", post(commands::redraft))
        .route(
            "/api/decisions/{id}/mark-fundamental",
            commands::mark(EventBody::DecisionMarkedFundamental),
        )
        .route(
            "/api/decisions/{id}/mark-irreversible",
            commands::mark(EventBody::DecisionMarkedIrreversible),
        )
        .route("/api/judgments/{id}/flag", post(commands::flag))
        .fallback(file)
        .method_not_allowed_fallback(wrong_method)
}

async fn serve(mut listener: TcpListener, router: Router, slots: Arc<Semaphore>) {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEAD_LASTS);
    loop {
        let (socket, _) = Listener::accept(&mut listener).await;
        // Not before, or each listener would keep a place that nobody uses.
        let slot = slots.clone().acquire_owned().await;
        let service = TowerToHyperService::new(router.clone());
        let connection = http.serve_connection(TokioIo::new(socket), service);
        tokio::spawn(async move {
            // It fails when the client goes away, and nobody waits for more.
            connection.await.ok();
            drop(slot);
        });
    }
}

async fn guarded(State(door): State<Door>, mut request: Request, next: Next) -> Response {
    let admitted = door.admit(&request);
    let mut response = match admitted {
        Ok(person) => {
            if let Some(person) = person {
                request.extensions_mut().insert(person);
            }
            next.run(request).await
        }
        // A hostile page has as many names for this address as it wants, and a browser
        // keeps connections open for each. They would take the places of the person.
        Err(refused) => ([(CONNECTION, "close")], refused).into_response(),
    };
    let headers = response.headers_mut();
    headers.insert(CONTENT_SECURITY_POLICY, door.policy);
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Whose session the request has.
async fn me(Extension(by): Extension<OperatorActor>) -> Response {
    json(
        StatusCode::OK,
        &serde_json::json!({ "person": by.person() }),
    )
}

async fn wrong_method() -> Response {
    refused(
        StatusCode::METHOD_NOT_ALLOWED,
        "this address takes another method",
    )
}

/// A file of the page. The page has addresses of its own, such as `/D-3`, and
/// its start file answers them all.
async fn file(State(Door { files, .. }): State<Door>, method: Method, uri: Uri) -> Response {
    let path = uri.path();
    if guard::is_api(path) {
        return refused(StatusCode::NOT_FOUND, "there is no such address");
    }
    if !matches!(method, Method::GET | Method::HEAD) {
        let why = refused(StatusCode::METHOD_NOT_ALLOWED, "a file can only be read");
        return ([(ALLOW, "GET, HEAD")], why).into_response();
    }
    let is_built = path.starts_with("/_app/");
    let found = files.get(path);
    let Some(file) = found.or_else(|| (!is_built).then(|| files.start())) else {
        return refused(StatusCode::NOT_FOUND, "there is no such file");
    };
    // The build puts a hash of the content into the names of these.
    let keep = if path.starts_with("/_app/immutable/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = [(CONTENT_TYPE, file.kind), (CACHE_CONTROL, keep)];
    (headers, file.content.clone()).into_response()
}

fn refused(status: StatusCode, why: &str) -> Response {
    json(status, &serde_json::json!({ "error": why }))
}

fn json(status: StatusCode, body: &serde_json::Value) -> Response {
    let headers = [
        (CONTENT_TYPE, "application/json"),
        (CACHE_CONTROL, "no-store"),
    ];
    (status, headers, body.to_string()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_of_the_core_is_not_one_of_the_request() {
        let Refused(status, why) = tonic::Status::unavailable("the core is stopping").into();
        assert_eq!(
            (status.as_u16(), why.as_str()),
            (500, "the core is stopping")
        );
    }
}
