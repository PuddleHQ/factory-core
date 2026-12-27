//! The URL of a remote as a person may read it. The core sends the URL of `[remotes]` to
//! the daemon, and a login can stand in it.

/// `text` without the user, the password and the query of each URL in it. A query can be
/// `?private_token=...`.
///
/// Who wrote the URL by hand can have left a `/`, a `?` or an `@` of the password as it
/// is. So everything up to the last `@` goes, also when that one is in the path.
#[must_use]
pub fn without_logins(text: &str) -> String {
    let mut safe = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("://") {
        let ends = |c: char| c.is_whitespace() || c == '\'' || c == '"';
        let (url, behind) = after.split_at(after.find(ends).unwrap_or(after.len()));
        let url = url.rsplit_once('@').map_or(url, |(_, host)| host);
        let url = url.split_once('?').map_or(url, |(place, _)| place);
        safe.extend([before, "://", url]);
        rest = behind;
    }
    safe + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_login_and_no_query_of_a_url_is_left() {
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
                "https://u:hu://nter2@git.example/a",
                "https://git.example/a",
            ),
            (
                "https://git.example/a?private_token=hunter2",
                "https://git.example/a",
            ),
            (
                "https://git.example/a?t=hunter2&u=://x",
                "https://git.example/a",
            ),
            ("/srv/git/a@b?c.git", "/srv/git/a@b?c.git"),
            ("git@git.example:a/b.git", "git@git.example:a/b.git"),
        ] {
            assert_eq!(without_logins(url), shown);
            let said = |url: &str| format!("a@b: '{url}' and \"{url}\"\n{url}\tor {url} too?\n");
            assert_eq!(without_logins(&said(url)), said(shown));
        }
    }
}
