//! The page door: the listener on which a person's browser reaches the core (flow
//! 2 §12). It serves the built page and a JSON API. Whoever reads the page can
//! steer the factory, so `guard` keeps every other page of the browser out.

use crate::config::{OperatorActor, Page};
use crate::operator::OperatorService;
use axum::Router;
use axum::extract::{Extension, Request, State};
use axum::http::header::{
    ALLOW, CACHE_CONTROL, CONNECTION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, InvalidHeaderValue,
    REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::Listener;
use files::{Files, FilesError};
use guard::Guard;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use socket2::SockRef;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tonic::Status;
use tonic::metadata::MetadataMap;

mod files;
mod guard;

#[derive(Debug, thiserror::Error)]
pub(crate) enum PageError {
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error("its address cannot be used: {0}")]
    Listen(#[from] std::io::Error),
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
    fn admit(&self, request: &Request) -> Result<Option<OperatorActor>, (StatusCode, String)> {
        let (uri, headers) = (request.uri(), request.headers());
        let checked = self.guard.check(request.method(), uri, headers);
        checked.map_err(|(status, why)| (status, why.to_owned()))?;
        if !guard::is_api(uri.path()) {
            return Ok(None);
        }
        let holder = MetadataMap::from_headers(headers.clone());
        let holder = self.operator.holder_of(&holder);
        let unknown = |status: Status| (StatusCode::UNAUTHORIZED, status.message().to_owned());
        holder.map(Some).map_err(unknown)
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

/// Reads the files of the page, listens, and says where.
pub(crate) async fn open(page: &Page, operator: Arc<OperatorService>) -> Result<(), PageError> {
    let files = Files::read(&page.dir)?;
    let listener = TcpListener::bind(page.listen).await?;
    // Each connection inherits it.
    SockRef::from(&listener).set_tcp_user_timeout(Some(UNREAD_LASTS))?;
    let address = listener.local_addr()?;
    let door = Door {
        guard: Arc::new(Guard::new(address)),
        policy: policy(&files)?,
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
        println!("factory-core page at http://{address}");
    }
    crate::supervise("the page", tokio::spawn(serve(listener, router)));
    Ok(())
}

/// Every route. A handler under `/api` finds the person as an `Extension`.
fn routes() -> Router<Door> {
    Router::new()
        .route("/api/me", get(me))
        .fallback(file)
        .method_not_allowed_fallback(wrong_method)
}

async fn serve(mut listener: TcpListener, router: Router) {
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEAD_LASTS);
    loop {
        let slot = slots.clone().acquire_owned().await;
        let (socket, _) = Listener::accept(&mut listener).await;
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
    let is_worker = request.headers().contains_key("service-worker");
    let admitted = if is_worker {
        // The page has none, so another program planted this one while the core did not
        // listen here. The browser drops it with the header below.
        let why = "the page has no service worker";
        Err((StatusCode::FORBIDDEN, why.to_owned()))
    } else {
        door.admit(&request)
    };
    let mut response = match admitted {
        Ok(person) => {
            if let Some(person) = person {
                request.extensions_mut().insert(person);
            }
            next.run(request).await
        }
        // A hostile page has as many names for this address as it wants, and a browser
        // keeps connections open for each. They would take the places of the person.
        Err((status, why)) => ([(CONNECTION, "close")], refused(status, &why)).into_response(),
    };
    let headers = response.headers_mut();
    if is_worker {
        let storage = HeaderValue::from_static("\"storage\"");
        headers.insert("clear-site-data", storage);
    }
    headers.insert(CONTENT_SECURITY_POLICY, door.policy);
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Whose token the request has.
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
