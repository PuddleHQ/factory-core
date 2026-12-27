//! Which requests come from the page itself. Any page that the browser has open can
//! send requests to a loopback address.

use axum::http::header::{HOST, ORIGIN};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use std::net::SocketAddr;

pub(super) struct Guard {
    /// The one name of the page. `localhost` is none: the core does not own it, and
    /// another program can listen on its other address, `[::1]`, with the same port.
    host: String,
}

pub(super) fn is_api(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

impl Guard {
    pub(super) fn new(address: SocketAddr) -> Self {
        Self {
            host: address.to_string(),
        }
    }

    pub(super) fn check(
        &self,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
    ) -> Result<(), (StatusCode, &'static str)> {
        let forbidden = |why| Err((StatusCode::FORBIDDEN, why));
        // A name of somebody else can point here (DNS rebinding), and its page then
        // has the same origin as the answers.
        let host = only(headers, HOST.as_str());
        // A request to a proxy names another server in its first line.
        let named = uri.authority().map(Authority::as_str);
        if host != Some(&self.host) || named.is_some_and(|named| named != self.host) {
            return Err((
                StatusCode::MISDIRECTED_REQUEST,
                "the page has another address",
            ));
        }
        if !is_api(uri.path()) {
            return Ok(());
        }
        let is_read = matches!(*method, Method::GET | Method::HEAD);
        // A browser leaves the origin out of a read of the page's own, and of nothing
        // that changes something.
        let is_own_origin = if headers.contains_key(ORIGIN) {
            only(headers, ORIGIN.as_str()).and_then(|origin| origin.strip_prefix("http://"))
                == Some(&self.host)
        } else {
            is_read
        };
        if !is_own_origin {
            return forbidden("the request does not come from the page");
        }
        let site = "sec-fetch-site";
        if headers.contains_key(site) && only(headers, site) != Some("same-origin") {
            return forbidden("the request comes from another page");
        }
        Ok(())
    }
}

/// The value of a header that is there once.
fn only<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.to_str().ok())?
}
