//! The page of a core as a browser meets it: requests over a real socket. A normal
//! client writes `Host` and `Origin` itself, so these are written by hand.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use super::{CI, Harness, OPERATOR_TOKEN, USER_TOKEN};
use fc_domain::EventBody;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// Its two scripts have line ends of both kinds, which a browser takes for the same.
pub const START: &str = "<!doctype html><title>factory</title>\
                     <script>\r\nstart()\n</script><SCRIPT type=module>go()</SCRIPT>";

pub struct Answer {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }

    /// The status, the type and the body.
    pub fn seen(&self) -> (u16, &str, &str) {
        (self.status, self.header("content-type"), &self.body)
    }
}

/// A core with a page of a few files.
pub struct Page {
    pub core: Harness,
    built: Option<tempfile::TempDir>,
    /// The name and the port of the page, as its link has them.
    pub address: String,
    /// The session of the person, by the token. Any other text stands for itself.
    sessions: BTreeMap<&'static str, String>,
}

pub fn write(dir: &Path, name: &str, content: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub fn build(dir: &Path) {
    write(dir, "index.html", START);
    write(dir, "_app/version.json", "{}");
    write(dir, "_app/immutable/entry/start.js", "start()");
    write(dir, "_app/immutable/assets/page.css", "a{}");
    write(dir, "icon.svg", "<svg/>");
}

/// A core that is configured for a page in `dir`, and runs with this log.
pub async fn core_with(dir: &Path, log: &[EventBody]) -> Harness {
    let config = format!("[page]\ndir = \"{}\"\n", dir.display());
    let mut core = Harness::with_config(CI, &config).await;
    core.db.append(log).await;
    core.start(None).await;
    core
}

impl Page {
    pub async fn start() -> Self {
        Self::on(&[]).await
    }

    /// A page of a core with this log.
    pub async fn on(log: &[EventBody]) -> Self {
        let built = tempfile::tempdir().unwrap();
        build(built.path());
        let mut page = Self::of(built.path(), log).await;
        page.built = Some(built);
        page
    }

    /// The same, with the files in `dir`.
    pub async fn of(dir: &Path, log: &[EventBody]) -> Self {
        let mut page = Self {
            core: core_with(dir, log).await,
            built: None,
            address: String::new(),
            sessions: BTreeMap::new(),
        };
        page.find().await;
        page
    }

    /// Signs both persons in at the address that `core page` prints, which is another one
    /// after a restart.
    pub async fn find(&mut self) {
        for (token, file) in [
            (USER_TOKEN, "user.token"),
            (OPERATOR_TOKEN, "operator.token"),
        ] {
            let (address, code) = self.link(file).await;
            self.address = address;
            let (status, opened) = self.sign_in(&code).await;
            assert_eq!(status, 200, "{opened}");
            let session = opened["session"].as_str().unwrap().to_owned();
            self.sessions.insert(token, session);
        }
    }

    /// The address and the code of the link that `core page` prints with the token of
    /// this file.
    pub async fn link(&self, file: &str) -> (String, String) {
        let printed = self.core.cli_with(file, &["page"]).await.unwrap();
        let link = printed.lines().next().unwrap().strip_prefix("http://");
        let (address, code) = link.unwrap().split_once("/login#code=").unwrap();
        (address.to_owned(), code.to_owned())
    }

    /// What the page does with the code of its address.
    pub async fn sign_in(&self, code: &str) -> (u16, Value) {
        self.post("session", "", &json!({ "code": code })).await
    }

    /// The header with the session of the person who has `token`.
    pub fn bearer(&self, token: &str) -> String {
        let session = self.sessions.get(token).map_or(token, String::as_str);
        format!("Authorization: Bearer {session}")
    }

    pub fn port(&self) -> u16 {
        self.address
            .split_once(".localhost:")
            .unwrap()
            .1
            .parse()
            .unwrap()
    }

    pub async fn connect(&self) -> TcpStream {
        TcpStream::connect(("127.0.0.1", self.port()))
            .await
            .unwrap()
    }

    /// Sends exactly these lines, and what a browser would add is not added.
    pub async fn send(&self, request: &str, headers: &[&str]) -> Answer {
        self.send_with(request, headers, "").await
    }

    pub async fn send_with(&self, request: &str, headers: &[&str], body: &str) -> Answer {
        let mut lines = vec![format!("{request} HTTP/1.1")];
        lines.extend(headers.iter().map(|header| (*header).to_owned()));
        lines.push("Connection: close\r\n\r\n".to_owned());
        let request = format!("{}{body}", lines.join("\r\n"));
        let mut socket = self.connect().await;
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").expect("an answer");
        let mut head = head.lines();
        let status = head.next().unwrap().split(' ').nth(1).unwrap();
        Answer {
            status: status.parse().unwrap(),
            headers: head
                .map(|line| line.split_once(": ").unwrap())
                .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
                .collect(),
            body: body.to_owned(),
        }
    }

    /// As the page itself asks, with `more` headers.
    pub async fn own(&self, request: &str, more: &[&str]) -> Answer {
        let host = format!("Host: {}", self.address);
        self.send(request, &[&[host.as_str()], more].concat()).await
    }

    /// What the page reads with `token`: the status and the JSON.
    pub async fn get(&self, path: &str, token: &str) -> (u16, Value) {
        let answer = self
            .own(&format!("GET /api/{path}"), &[&self.bearer(token)])
            .await;
        (answer.status, serde_json::from_str(&answer.body).unwrap())
    }

    /// As the page sends a command, with the header `kind` for the type of its body.
    pub async fn command(&self, path: &str, token: &str, kind: &str, body: &str) -> Answer {
        let headers = [
            &format!("Host: {}", self.address),
            &format!("Origin: http://{}", self.address),
            &self.bearer(token),
            &format!("Content-Length: {}", body.len()),
            kind,
        ];
        self.send_with(&format!("POST /api/{path}"), &headers, body)
            .await
    }

    /// A whole command, and the status and the JSON that come back.
    pub async fn post(&self, path: &str, token: &str, command: &Value) -> (u16, Value) {
        let kind = "Content-Type: application/json";
        let body = command.to_string();
        let answer = self.command(path, token, kind, &body).await;
        (answer.status, serde_json::from_str(&answer.body).unwrap())
    }
}
