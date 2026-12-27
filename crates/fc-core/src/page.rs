//! The page door: the listener on which a person's browser reaches the core (flow
//! 2 §12). It serves the built page and a JSON API. Whoever reads the page can
//! steer the factory, so `guard` keeps every other page of the browser out.

use crate::config::Page;
use crate::operator::OperatorService;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::{
    ALLOW, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use files::{Files, FilesError};
use guard::Guard;
use std::sync::Arc;
use tokio::net::TcpListener;
use tonic::metadata::MetadataMap;

mod files;
mod guard;

#[derive(Debug, thiserror::Error)]
pub(crate) enum PageError {
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error("its address cannot be used: {0}")]
    Listen(#[from] std::io::Error),
}

/// On every answer, a refusal too. The policy for scripts is in the page itself,
/// because only its build knows the hash of the script that starts it.
const HEADERS: [(HeaderName, &str); 5] = [
    (
        CONTENT_SECURITY_POLICY,
        "base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'",
    ),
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

/// Reads the files of the page, listens, and says where.
pub(crate) async fn open(page: &Page, operator: Arc<OperatorService>) -> Result<(), PageError> {
    let files = Arc::new(Files::read(&page.dir)?);
    let listener = TcpListener::bind(page.listen).await?;
    let address = listener.local_addr()?;
    let guard = Arc::new(Guard::new(address));
    let router = Router::new()
        .route("/api/me", get(me).with_state(operator))
        .fallback(move |method, uri| async move { file(&files, &method, &uri) })
        .layer(middleware::from_fn_with_state(guard, guarded));
    #[expect(
        clippy::print_stdout,
        reason = "stdout says where the page is, as it says where the core listens"
    )]
    {
        println!("factory-core page at http://{address}");
    }
    crate::supervise(
        "the page",
        // It goes on after an error of one connection, and never returns one.
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap_or_default() }),
    );
    Ok(())
}

async fn guarded(State(guard): State<Arc<Guard>>, request: Request, next: Next) -> Response {
    let checked = guard.check(request.method(), request.uri().path(), request.headers());
    let mut response = match checked {
        Ok(()) => next.run(request).await,
        Err((status, why)) => refused(status, why),
    };
    let headers = response.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Whose token the request has.
async fn me(State(operator): State<Arc<OperatorService>>, headers: HeaderMap) -> Response {
    match operator.holder_of(&MetadataMap::from_headers(headers)) {
        Ok(holder) => json(
            StatusCode::OK,
            &serde_json::json!({ "person": holder.person() }),
        ),
        Err(status) => refused(StatusCode::UNAUTHORIZED, status.message()),
    }
}

/// A file of the page. The page has addresses of its own, such as `/D-3`, and
/// its start file answers them all.
fn file(files: &Files, method: &Method, uri: &Uri) -> Response {
    let path = uri.path();
    if guard::is_api(path) {
        return refused(StatusCode::NOT_FOUND, "there is no such address");
    }
    if !matches!(*method, Method::GET | Method::HEAD) {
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
