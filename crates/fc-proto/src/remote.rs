//! The URL of a remote. It goes into the log, into the name of a mirror and to the core,
//! which records it for good. So no config may have one with a secret in it.

/// Passes the URL of a remote that has no place for a secret. The user name alone is none,
/// as in `ssh://git@host/path`, but over HTTP it can be a token. A path and
/// `git@host:path` are no URLs.
///
/// Who wrote the URL by hand can have left a `/` of the password as it is. So an `@` in
/// the path counts too, and is written `%40` there.
///
/// # Errors
///
/// What is wrong and what to do, to go behind the name of the setting. It does not have
/// the URL. The filter of the crash marker lets it through.
pub fn check(url: &str) -> Result<(), &'static str> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Ok(());
    };
    // Git also takes `http::https://host/path`.
    let scheme = scheme.to_ascii_lowercase();
    let is_web = scheme.ends_with("http") || scheme.ends_with("https");
    let login = rest.split_once('@').map(|(login, _)| login);
    if login.is_some_and(|login| is_web || login.contains(':')) || rest.contains(['?', '#']) {
        return Err(
            "has a login, a query or a fragment in its URL. A secret can stand there, and the \
             URL goes into logs and events. Leave it out: the credential helper of the daemon \
             gives git the token of the attempt. A server that does not take that token needs \
             ssh with a key",
        );
    }
    Ok(())
}

/// What git says, without the user, the password, the query and the fragment of each URL in
/// it. No config of ours has them, but a person's own git config can put a token into a URL
/// (`url.<base>.insteadOf`).
///
/// Who wrote the URL by hand can have left a `/`, a `?`, a quote or an `@` of the password
/// as it is. So everything up to the last `@` goes, also when that one is in the path.
#[must_use]
pub fn without_logins(text: &str) -> String {
    let mut safe = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("://") {
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        let (url, behind) = after.split_at(end);
        let url = url.rsplit_once('@').map_or(url, |(_, host)| host);
        let (place, query) = url.split_at(url.find(['?', '#']).unwrap_or(url.len()));
        // What git writes behind a URL stays.
        let secret = query.trim_end_matches(['\'', '"', ':', ',']);
        let (_, closing) = query.split_at(secret.len());
        safe.extend([before, "://", place, closing]);
        rest = behind;
    }
    safe + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_with_a_place_for_a_secret_is_refused() {
        for url in [
            "https://git.example/a/b.git",
            "http://127.0.0.1:8080/a.git",
            "ssh://git@git.example/a.git",
            "ssh://git@git.example:22/a.git",
            "git@git.example:a/b.git",
            "/srv/git/a:b@c?d#e.git",
            "file:///srv/git/a.git",
            "ssh://git.example:22/a%40b.git",
            "file:///srv/a:b%40c%3Fd.git",
        ] {
            assert_eq!(check(url), Ok(()), "{url}");
        }
        for url in [
            "https://hunter2@git.example/a",
            "https://u:hunter2@git.example/a",
            "HTTPS://hunter2@git.example/a",
            "http://hunter2@git.example/a",
            "http::https://hunter2@git.example/a",
            "https://u:hu/nter2@git.example/a",
            "ssh://git:hunter2@git.example/a",
            "ftp://u:hunter2@git.example/a",
            "https://git.example/a?private_token=hunter2",
            "ssh://git@git.example/a?hunter2",
            "https://git.example/a#hunter2",
            // No login, but it looks like one. `%40` and `%3F` pass.
            "ssh://git.example:22/a@b.git",
            "file:///srv/a:b@c.git",
            "file:///srv/a?b.git",
        ] {
            let why = check(url).unwrap_err();
            assert!(why.starts_with("has a login, a query or a "), "{url}");
        }
    }

    #[test]
    fn no_login_no_query_and_no_fragment_of_a_url_is_left() {
        for (url, shown) in [
            ("https://git.example/a/b.git", "https://git.example/a/b.git"),
            ("https://u:hunter2@git.example/a", "https://git.example/a"),
            ("https://hunter2@git.example/a", "https://git.example/a"),
            (
                "https://u:hu/nt#er?2@git.example/a",
                "https://git.example/a",
            ),
            ("https://u:hu@nter2@git.example/a", "https://git.example/a"),
            (
                "https://u:h'unt\"er2@git.example/a",
                "https://git.example/a",
            ),
            (
                "https://u:hu://nter2@git.example/a",
                "https://git.example/a",
            ),
            (
                "https://git.example/a?private_token=hunter2",
                "https://git.example/a",
            ),
            ("https://git.example/a#hunter2", "https://git.example/a"),
            (
                "https://git.example/a?t=hun'ter2&u=://x",
                "https://git.example/a",
            ),
            ("/srv/git/a@b?c.git", "/srv/git/a@b?c.git"),
            ("git@git.example:a/b.git", "git@git.example:a/b.git"),
        ] {
            assert_eq!(without_logins(url), shown);
            let said = |url: &str| {
                format!("a@b: '{url}' and \"{url}\"\n{url}\tor {url} too?\n'{url}': no\n")
            };
            assert_eq!(without_logins(&said(url)), said(shown));
        }
    }
}
