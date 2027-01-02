//! The page door (flow 2 §12) as a browser and as a hostile page meet it: requests
//! over a real socket to a real core. A normal client writes `Host` and `Origin`
//! itself, so these requests are written by hand.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::page::{Page, START, build, core_with, write};
use common::{CI, Harness, OPERATOR_TOKEN, USER_TOKEN};
use serde_json::json;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// The policy with the hash of `"\nstart()\n"` and that of `go()`.
const POLICY: &str = "default-src 'self'; script-src 'self' \
    'sha256-Vr57vMWq2hNgrKy/aFxYtLAB3PwHlV8B/NfZeGEgedw=' \
    'sha256-5KYv+PUboo5h+0+YAtGRPbwv5d/QxzHslP4YGnUaxRw='; style-src-attr 'unsafe-inline'; \
    frame-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'";

const JSON: &str = "application/json";
const HTML: &str = "text/html; charset=utf-8";

#[tokio::test]
async fn the_session_says_who_the_person_is() {
    let page = Page::start().await;
    let (user, driver) = (page.bearer(USER_TOKEN), page.bearer(OPERATOR_TOKEN));
    let me = "GET /api/me";
    let answer = page.own(me, &[&user]).await;
    assert_eq!(answer.seen(), (200, JSON, r#"{"person":"user"}"#));
    assert_eq!(answer.header("cache-control"), "no-store");
    let answer = page.own(me, &[&driver]).await;
    assert_eq!(answer.seen(), (200, JSON, r#"{"person":"driver"}"#));
    // The token itself can do more than the page, so it opens nothing here.
    for token in [USER_TOKEN, OPERATOR_TOKEN, "of_nobody"] {
        let answer = page
            .own(me, &[&format!("Authorization: Bearer {token}")])
            .await;
        let unknown = r#"{"error":"you are not signed in any more. `core page` prints a link that signs you in"}"#;
        assert_eq!(answer.seen(), (401, JSON, unknown), "{token}");
    }
    let answer = page.own(me, &[]).await;
    let none = r#"{"error":"authorization: Bearer <token> is required"}"#;
    assert_eq!(answer.seen(), (401, JSON, none));
}

#[tokio::test]
async fn a_request_for_another_host_gets_nothing() {
    let page = Page::start().await;
    let port = page.port();
    let user = page.bearer(USER_TOKEN);
    let misdirected = r#"{"error":"the page has another address, which `core page` prints"}"#;
    let name = page.address.split(':').next().unwrap();
    let hosts = [
        // A name of somebody else that points to this machine.
        format!("Host: evil.example:{port}"),
        // Another program can have had these before, and left a service worker.
        format!("Host: 127.0.0.1:{port}"),
        format!("Host: [::1]:{port}"),
        format!("Host: localhost:{port}"),
        format!("Host: p{}.localhost:{port}", "0".repeat(32)),
        format!("Host: {name}"),
        format!("Host: {name}:1"),
        format!("Host: {name}.evil.example:{port}"),
        // Two of them, and one is right.
        format!("Host: {name}:{port}\r\nHost: evil.example:{port}"),
        "X-No-Host: 1".to_owned(),
    ];
    for host in &hosts {
        for path in ["GET /api/me", "GET /", "GET /_app/immutable/entry/start.js"] {
            let answer = page.send(path, &[host, &user]).await;
            assert_eq!(answer.seen(), (421, JSON, misdirected), "{path} {host}");
        }
    }
    // As to a proxy. The first line names another server than `Host`.
    for server in [
        "evil.example",
        "evil.example:80",
        &format!("localhost:{port}"),
    ] {
        let answer = page.own(&format!("GET http://{server}/"), &[]).await;
        assert_eq!(answer.seen(), (421, JSON, misdirected), "{server}");
    }
    let own = format!("GET http://{}/api/me", page.address);
    let answer = page.own(&own, &[&user]).await;
    assert_eq!(answer.seen(), (200, JSON, r#"{"person":"user"}"#));
}

/// A hostile page asks with many names for this address, and the browser would keep some
/// connections open for each.
#[tokio::test]
async fn a_refused_request_is_the_last_one_of_its_connection() {
    let page = Page::start().await;
    let own = format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", page.address);
    let refused = [
        format!(
            "GET / HTTP/1.1\r\nHost: a1.evil.example:{}\r\n\r\n",
            page.port()
        ),
        format!("GET /api/me HTTP/1.1\r\nHost: {}\r\n\r\n", page.address),
    ];
    for (refused, status) in refused.iter().zip(["421", "401"]) {
        let mut socket = page.connect().await;
        let requests = [&own, &own, refused, &own].map(String::as_str).concat();
        socket.write_all(requests.as_bytes()).await.unwrap();
        let mut answers = Vec::new();
        // The last request finds the connection closed, so a reset is fine too.
        socket.read_to_end(&mut answers).await.ok();
        let answers = String::from_utf8_lossy(&answers);
        let answers = answers.split("HTTP/1.1 ").skip(1);
        let seen: Vec<&str> = answers.map(|answer| &answer[..3]).collect();
        assert_eq!(seen, ["200", "200", status]);
    }
}

#[tokio::test]
async fn another_page_of_the_browser_cannot_use_the_api() {
    let page = Page::start().await;
    let port = page.port();
    let user = page.bearer(USER_TOKEN);
    let own = format!("Origin: http://{}", page.address);
    let not_the_page = r#"{"error":"the request does not come from the page"}"#;
    let foreign = [
        "Origin: https://evil.example".to_owned(),
        "Origin: null".to_owned(),
        // Another program on this machine that serves a page.
        "Origin: http://127.0.0.1:1".to_owned(),
        format!("Origin: http://localhost:{port}"),
        format!("Origin: http://127.0.0.1:{port}"),
        format!("Origin: https://{}", page.address),
        format!("{own}\r\nOrigin: https://evil.example"),
    ];
    for origin in &foreign {
        for method in ["GET", "POST"] {
            let answer = page
                .own(&format!("{method} /api/me"), &[origin, &user])
                .await;
            assert_eq!(
                answer.seen(),
                (403, JSON, not_the_page),
                "{method} {origin}"
            );
            assert_eq!(answer.header("access-control-allow-origin"), "");
        }
    }
    // A browser names the origin of everything but a read.
    for method in ["POST", "PUT", "DELETE", "OPTIONS"] {
        let answer = page.own(&format!("{method} /api/me"), &[&user]).await;
        assert_eq!(answer.seen(), (403, JSON, not_the_page), "{method}");
    }
    let another = r#"{"error":"the request comes from another page"}"#;
    for site in ["cross-site", "same-site", "none"] {
        let site = format!("Sec-Fetch-Site: {site}");
        let answer = page.own("GET /api/me", &[&user, &site]).await;
        assert_eq!(answer.seen(), (403, JSON, another), "{site}");
    }
    let same = "Sec-Fetch-Site: same-origin";
    let answer = page.own("GET /api/me", &[&user, &own, same]).await;
    assert_eq!(answer.seen(), (200, JSON, r#"{"person":"user"}"#));
    // It passes the check, and then nothing takes a POST there.
    let answer = page.own("POST /api/me", &[&user, &own, same]).await;
    let another_method = r#"{"error":"this address takes another method"}"#;
    assert_eq!(answer.seen(), (405, JSON, another_method));
    assert_eq!(answer.header("cache-control"), "no-store");
    assert_eq!(answer.header("allow"), "GET,HEAD");
    let answer = page.own("HEAD /api/me", &[&user]).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, ""));
}

#[tokio::test]
async fn the_door_serves_the_files_of_the_build_and_no_other() {
    let page = Page::start().await;
    let (fresh, forever) = ("no-cache", "public, max-age=31536000, immutable");
    let script = "text/javascript; charset=utf-8";
    let files = [
        ("/", HTML, START, fresh),
        ("/index.html", HTML, START, fresh),
        // An address of the page itself.
        ("/D-3", HTML, START, fresh),
        ("/apian", HTML, START, fresh),
        ("/icon.svg", "image/svg+xml", "<svg/>", fresh),
        ("/_app/version.json", JSON, "{}", fresh),
        ("/_app/immutable/entry/start.js", script, "start()", forever),
        (
            "/_app/immutable/assets/page.css",
            "text/css; charset=utf-8",
            "a{}",
            forever,
        ),
        // These name no file, so they are addresses of the page like any other.
        ("/../core.toml", HTML, START, fresh),
        ("/%2e%2e/core.toml", HTML, START, fresh),
    ];
    for (path, kind, content, keep) in files {
        let answer = page.own(&format!("GET {path}"), &[]).await;
        assert_eq!(answer.seen(), (200, kind, content), "{path}");
        assert_eq!(answer.header("cache-control"), keep, "{path}");
    }
    let no_file = r#"{"error":"there is no such file"}"#;
    for path in ["/_app/immutable/entry/old.js", "/_app/../../core.toml"] {
        let answer = page.own(&format!("GET {path}"), &[]).await;
        assert_eq!(answer.seen(), (404, JSON, no_file), "{path}");
    }
    let no_address = r#"{"error":"there is no such address"}"#;
    let user = page.bearer(USER_TOKEN);
    let none = r#"{"error":"authorization: Bearer <token> is required"}"#;
    for path in ["/api", "/api/", "/api/you"] {
        let answer = page.own(&format!("GET {path}"), &[&user]).await;
        assert_eq!(answer.seen(), (404, JSON, no_address), "{path}");
        // Nobody else hears which addresses there are.
        let answer = page.own(&format!("GET {path}"), &[]).await;
        assert_eq!(answer.seen(), (401, JSON, none), "{path}");
    }
    let answer = page.own("HEAD /icon.svg", &[]).await;
    assert_eq!(answer.seen(), (200, "image/svg+xml", ""));
    let answer = page.own("POST /icon.svg", &[]).await;
    let only_read = r#"{"error":"a file can only be read"}"#;
    assert_eq!(answer.seen(), (405, JSON, only_read));
    assert_eq!(answer.header("allow"), "GET, HEAD");
}

#[tokio::test]
async fn every_answer_has_the_policy_of_the_page() {
    let page = Page::start().await;
    let user = page.bearer(USER_TOKEN);
    let answers = [
        page.own("GET /", &[]).await,
        page.own("GET /api/me", &[]).await,
        page.own("GET /api/you", &[&user]).await,
        page.send("GET /", &["Host: evil.example"]).await,
    ];
    assert_eq!(
        answers.each_ref().map(|answer| answer.status),
        [200, 401, 404, 421]
    );
    for answer in answers {
        let names = [
            "content-security-policy",
            "x-content-type-options",
            "referrer-policy",
            "cross-origin-opener-policy",
            "cross-origin-resource-policy",
        ];
        let kept = [
            POLICY,
            "nosniff",
            "no-referrer",
            "same-origin",
            "same-origin",
        ];
        assert_eq!(names.map(|name| answer.header(name)), kept);
    }
}

/// A program that holds connections open at both addresses and sends nothing on them.
#[tokio::test]
async fn idle_connections_are_ended_and_leave_the_other_door_open() {
    let page = Page::start().await;
    let started = Instant::now();
    let mut idle = Vec::new();
    for _ in 0..32 {
        idle.push(page.connect().await);
        idle.push(TcpStream::connect(("::1", page.port())).await.unwrap());
    }
    // The addresses share the 64 slots, so all are taken. The page answers once those
    // have run out of time.
    page.core.cli(&["status"]).await.unwrap();
    assert_eq!(page.own("GET /", &[]).await.status, 200);
    assert!(started.elapsed() > Duration::from_secs(5));
    for mut socket in idle {
        let mut rest = Vec::new();
        socket.read_to_end(&mut rest).await.unwrap();
    }
}

/// A program that asks for much on each connection and reads none of it.
#[tokio::test]
async fn connections_that_read_nothing_are_ended() {
    let built = tempfile::tempdir().unwrap();
    build(built.path());
    // More than the kernel keeps for a client that does not read.
    let large = std::fs::File::create(built.path().join("large.js")).unwrap();
    large.set_len(8 * 1024 * 1024).unwrap();
    let page = Page::of(built.path(), &[]).await;
    let request = format!("GET /large.js HTTP/1.1\r\nHost: {}\r\n\r\n", page.address);
    let mut unread = Vec::new();
    for _ in 0..64 {
        let mut socket = page.connect().await;
        socket.write_all(request.as_bytes()).await.unwrap();
        unread.push(socket);
    }
    let started = Instant::now();
    let answer = tokio::time::timeout(Duration::from_mins(1), page.own("GET /", &[])).await;
    assert_eq!(answer.expect("a free connection").status, 200);
    assert!(started.elapsed() > Duration::from_secs(5));
}

#[tokio::test]
async fn the_door_speaks_no_http_2() {
    let page = Page::start().await;
    let mut socket = page.connect().await;
    let preface = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";
    socket.write_all(preface).await.unwrap();
    let mut answer = Vec::new();
    // It closes the connection while the client still writes, so a reset is fine too.
    socket.read_to_end(&mut answer).await.ok();
    let answer = String::from_utf8_lossy(&answer);
    assert!(
        answer.is_empty() || answer.starts_with("HTTP/1.1 4"),
        "{answer:?}"
    );
}

#[tokio::test]
async fn a_core_without_the_switch_opens_no_second_port() {
    let mut core = Harness::new().await;
    core.start(None).await;
    let at = |address: &str, port| (address.to_owned(), port);
    assert_eq!(listening(&core), [at(V4, core.port)]);
    let page = Page::start().await;
    let mut ports = [page.core.port, page.port()];
    ports.sort_unstable();
    let [first, second] = ports.map(|port| at(V4, port));
    // No other machine reaches one of these.
    assert_eq!(listening(&page.core), [at(V6, page.port()), first, second]);
    for address in ["127.0.0.1", "::1"] {
        let mut socket = TcpStream::connect((address, page.port())).await.unwrap();
        let request = format!(
            "GET / HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            page.address
        );
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 200 OK\r\n"),
            "{address}: {answer}"
        );
    }
}

/// `127.0.0.1` and `[::1]` in the tables of the kernel.
const V4: &str = "0100007F";
const V6: &str = "00000000000000000000000001000000";

/// The TCP addresses and ports on which the core listens.
fn listening(core: &Harness) -> Vec<(String, u16)> {
    let fds = std::fs::read_dir(format!("/proc/{}/fd", core.core_pid())).unwrap();
    let sockets: Vec<String> = fds
        .filter_map(|fd| std::fs::read_link(fd.unwrap().path()).ok())
        .filter_map(|to| {
            Some(
                to.to_str()?
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .to_owned(),
            )
        })
        .collect();
    let mut ports = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let table = std::fs::read_to_string(table).unwrap_or_default();
        for line in table.lines().skip(1) {
            let columns: Vec<&str> = line.split_whitespace().collect();
            let (local, state, inode) = (columns[1], columns[3], columns[9]);
            if state == "0A" && sockets.iter().any(|own| own == inode) {
                let (address, port) = local.split_once(':').unwrap();
                ports.push((address.to_owned(), u16::from_str_radix(port, 16).unwrap()));
            }
        }
    }
    ports.sort_unstable();
    ports
}

/// What the core says of a page that it cannot open. The factory works on.
async fn no_page(dir: &Path) -> String {
    let core = core_with(dir, &[]).await;
    assert_eq!(listening(&core), [(V4.to_owned(), core.port)]);
    let log = core.log();
    let said = log
        .lines()
        .find_map(|line| line.strip_prefix("factory-core: there is no page: "));
    said.unwrap_or_else(|| panic!("the core says nothing of the page:\n{log}"))
        .to_owned()
}

#[tokio::test]
async fn a_core_whose_page_cannot_be_served_says_why_and_works_on() {
    let built = tempfile::tempdir().unwrap();
    let dir = built.path();
    let shown = dir.display();
    assert_eq!(
        no_page(&dir.join("gone")).await,
        format!("reading \"{shown}/gone\": No such file or directory (os error 2)")
    );
    write(dir, "icon.svg", "<svg/>");
    assert_eq!(
        no_page(dir).await,
        format!("\"{shown}\" has no index.html: build the page first")
    );
    build(dir);

    let unknown = [
        "_app/core.toml",
        "page",
        ".env.json",
        ".x.js",
        ".well-known/a.json",
        "a\nfactory-core: all is well.js",
    ];
    for name in unknown {
        write(dir, name, "a secret");
        let named = if name.starts_with(".well") {
            ".well-known"
        } else {
            name
        };
        let path = format!("{:?}", dir.join(named));
        let why = format!("{path} has a name or a type that the page does not have");
        assert_eq!(no_page(dir).await, why);
        std::fs::remove_file(dir.join(name)).unwrap();
        std::fs::remove_dir(dir.join(".well-known")).ok();
    }

    let no_text = dir.join(OsStr::from_bytes(b"\xff.js"));
    std::fs::write(&no_text, "a secret").unwrap();
    assert_eq!(
        no_page(dir).await,
        format!("\"{shown}/\u{fffd}.js\" has a name or a type that the page does not have")
    );
    std::fs::remove_file(no_text).unwrap();

    // Each of these has the name of a file that the page can have.
    let no_file = async |name: &str| {
        let why = "is no file and no folder that the core can read. A link and a pipe are neither";
        assert_eq!(no_page(dir).await, format!("\"{shown}/{name}\" {why}"));
        std::fs::remove_file(dir.join(name)).unwrap();
    };
    let icon = dir.join("icon.svg");
    std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o000)).unwrap();
    no_file("icon.svg").await;
    std::os::unix::fs::symlink("/etc", dir.join("etc")).unwrap();
    no_file("etc").await;
    std::os::unix::fs::symlink(dir.join("index.html"), dir.join("link.html")).unwrap();
    no_file("link.html").await;
    let pipe = nix::unistd::mkfifo(&dir.join("pipe.js"), nix::sys::stat::Mode::S_IRWXU);
    pipe.unwrap();
    no_file("pipe.js").await;

    // The start file and the others have 32 MiB together.
    let others = START.len() + "{}".len() + "start()".len() + "a{}".len();
    let room = 33_554_432 - u64::try_from(others).unwrap();
    let large = std::fs::File::create(dir.join("_app/large.js")).unwrap();
    large.set_len(room).unwrap();
    assert_eq!(Page::of(dir, &[]).await.own("GET /", &[]).await.status, 200);
    large.set_len(room + 1).unwrap();
    assert_eq!(
        no_page(dir).await,
        format!("\"{shown}\" has more than 32 MiB, so it is no built page")
    );
}

/// Without both addresses another program could answer for the page at the other one.
#[tokio::test]
async fn a_port_that_is_taken_leaves_the_core_without_a_page() {
    let built = tempfile::tempdir().unwrap();
    build(built.path());
    for (taken, named) in [("127.0.0.1", "127.0.0.1"), ("::1", "[::1]")] {
        let free = if taken == "::1" { "127.0.0.1" } else { "::1" };
        // The system gives none of these to somebody who asks for any port.
        let (port, _held) = (20_000..32_000)
            .find_map(|port| {
                let held = std::net::TcpListener::bind((taken, port)).ok()?;
                std::net::TcpListener::bind((free, port)).ok()?;
                Some((port, held))
            })
            .unwrap();
        let config = format!(
            "[page]
port = {port}
dir = \"{}\"
",
            built.path().display()
        );
        let mut core = Harness::with_config(CI, &config).await;
        core.start(None).await;
        let why = format!(
            "factory-core: there is no page: its address {named}:{port} cannot be used: Address \
             already in use (os error 98)
"
        );
        assert!(core.log().contains(&why), "{}", core.log());
        assert_eq!(listening(&core), [(V4.to_owned(), core.port)]);
        let refused = core.cli(&["page"]).await.unwrap_err();
        assert!(refused.contains("the core serves no page"), "{refused}");
    }
}

/// Another program reads the link first, and then the person opens it.
#[tokio::test]
async fn a_link_signs_in_once_and_its_second_use_ends_the_session() {
    let page = Page::start().await;
    let me = async |session: &str| page.get("me", session).await.0;
    // Another page of the browser can open this address, and the person stays signed in.
    let answer = page
        .own("GET /login", &["Sec-Fetch-Site: cross-site"])
        .await;
    assert_eq!(answer.seen(), (200, HTML, START));
    assert_eq!(answer.header("clear-site-data"), "");

    let (_, code) = page.link("user.token").await;
    // The new link ended the session that the page had.
    assert_eq!(me(USER_TOKEN).await, 401);
    assert_eq!(me(OPERATOR_TOKEN).await, 200);

    let (status, first) = page.sign_in(&code).await;
    let session = first["session"].as_str().unwrap();
    assert_eq!((status, &first["person"]), (200, &json!("user")));
    assert_eq!((session.len(), me(session).await), (64, 200));

    // The other program can use the link again before the person does, so the third use has
    // to warn as the second one does.
    let used = "this link was used before, and the session that it gave has ended. If you did not \
                use it before, another program read it and could act in your name with that \
                session. `core page` prints a new link";
    for _ in 0..2 {
        assert_eq!(page.sign_in(&code).await, (401, json!({ "error": used })));
        assert_eq!(me(session).await, 401);
    }
    let (status, _) = page
        .post("session", "", &json!({ "code": code, "by": "user" }))
        .await;
    assert_eq!(status, 400);

    let printed = page.core.cli_with("user.token", &["page"]).await.unwrap();
    let told = printed.lines().nth(2).unwrap();
    assert!(
        told.starts_with("Your last link was used twice: at 2"),
        "{printed}"
    );
    let unknown = "this link does not work any more. `core page` prints a new one";
    assert_eq!(
        page.sign_in(&code).await,
        (401, json!({ "error": unknown }))
    );

    // One line for each login: two at the start of the page, and the one above.
    let log = page.core.log();
    let logins: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_suffix(" signed in at the page"))
        .collect();
    let of_the_user = "factory-core: the user";
    assert_eq!(
        logins,
        [of_the_user, "factory-core: the driver", of_the_user]
    );
    assert!(!log.contains(&code) && !log.contains(session), "{log}");
}

/// The login answers without a session, so nothing but these checks stands before it.
#[tokio::test]
async fn a_code_counts_only_when_the_page_itself_sends_it() {
    let page = Page::start().await;
    let (address, code) = page.link("user.token").await;
    let command = json!({ "code": code }).to_string();
    let (host, own) = (
        format!("Host: {address}"),
        format!("Origin: http://{address}"),
    );
    let refused: [(u16, &[&str]); 4] = [
        (403, &[&host]),
        (403, &[&host, "Origin: https://evil.example"]),
        (403, &[&host, &own, "Sec-Fetch-Site: cross-site"]),
        (421, &["Host: evil.example", &own]),
    ];
    let length = format!("Content-Length: {}", command.len());
    for (status, from) in refused {
        let headers = [from, &["Content-Type: application/json", &length]].concat();
        let answer = page
            .send_with("POST /api/session", &headers, &command)
            .await;
        assert_eq!(answer.status, status, "{from:?}");
    }
    // None of them used the code up.
    assert_eq!(page.sign_in(&code).await.0, 200);
}

/// Whoever has one code or session, also an old one of their own, learns nothing of the
/// next one.
#[tokio::test]
async fn no_code_and_no_session_is_like_another() {
    let page = Page::start().await;
    let mut secrets = Vec::new();
    for _ in 0..2 {
        let (_, code) = page.link("user.token").await;
        let (_, opened) = page.sign_in(&code).await;
        secrets.push(code);
        secrets.push(opened["session"].as_str().unwrap().to_owned());
    }
    for (place, one) in secrets.iter().enumerate() {
        for other in &secrets[place + 1..] {
            let bytes = one.as_bytes().chunks(2).zip(other.as_bytes().chunks(2));
            // Of 32 random bytes, 8 are the same about once in 10^12 pairs.
            let same = bytes.filter(|(one, other)| one == other).count();
            assert!(same < 8, "{same} bytes of 32 are the same");
        }
    }
}

#[tokio::test]
async fn a_new_link_tells_of_the_session_that_it_ends() {
    let page = Page::start().await;
    let printed = page.core.cli_with("user.token", &["page"]).await.unwrap();
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(
        lines[1],
        "It signs you in as the user. It works once, within 2 minutes. Paste it into the address \
         bar of your browser, and do not pass it to a command: every user of this machine can read \
         the arguments of a command."
    );
    assert!(
        lines[2].starts_with("It ended the session that began at 2"),
        "{printed}"
    );
    let printed = page.core.cli_with("user.token", &["page"]).await.unwrap();
    assert_eq!(printed.lines().count(), 2, "{printed}");
}

/// While the core is down another program can listen at the port of the page, and leave a
/// service worker in the browser for the name that the page had.
#[tokio::test]
async fn a_restart_of_the_core_ends_every_session_and_gives_the_page_another_name() {
    let mut page = Page::start().await;
    let before = page.bearer(USER_TOKEN);
    let last = page.address.clone();
    page.core.stop().await;
    page.core.start(None).await;
    page.find().await;
    let answer = page.own("GET /api/me", &[&before]).await;
    assert_eq!(answer.status, 401);

    let name = |address: &str| address.split_once(".localhost:").unwrap().0.to_owned();
    let (last, new) = (name(&last), name(&page.address));
    assert_ne!(last, new);
    for name in [&last, &new] {
        let random = name.strip_prefix('p').unwrap();
        assert_eq!(random.len(), 32);
        assert!(random.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    }
    let last = format!("Host: {last}.localhost:{}", page.port());
    assert_eq!(page.send("GET /", &[&last]).await.status, 421);
    // Nobody needs the name but the person, so the log has only the port.
    let port = format!(
        "factory-core page on port {}: `core page` prints its address\n",
        page.port()
    );
    assert!(page.core.log().contains(&port), "{}", page.core.log());
    assert!(!page.core.log().contains(&new), "{}", page.core.log());
}

#[tokio::test]
async fn a_core_without_a_page_gives_no_link() {
    let mut core = Harness::new().await;
    core.start(None).await;
    let refused = core.cli(&["page"]).await.unwrap_err();
    let why = "the core serves no page: core.toml has no [page], or the core said at its start why \
               it cannot";
    assert!(refused.contains(why), "{refused}");
}
