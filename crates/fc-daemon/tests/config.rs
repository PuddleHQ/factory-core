//! The daemon's TOML config: what it defaults, what it refuses, and the
//! values derived from it.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use std::path::{Path, PathBuf};

use fc_daemon::config::{Config, START_DEADLINE_S};

const REQUIRED: &str = r#"core_url = "https://core.example:8443/hostlink"
ca_cert = "/etc/fc/ca.pem"
host_id = "h-1"
host_token_file = "/etc/fc/host.token"
state_dir = "/var/lib/fc"
work_root = "/srv/work"
mirror_root = "/srv/mirrors"
"#;

fn load(dir: &Path, text: &str) -> anyhow::Result<Config> {
    let path = dir.join("daemon.toml");
    std::fs::write(&path, text).unwrap();
    Config::load(&path)
}

fn error(text: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let e = load(dir.path(), text).unwrap_err();
    format!("{e:#}").replace(&dir.path().display().to_string(), "<dir>")
}

#[test]
fn a_config_with_only_the_required_keys_takes_every_default() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = load(dir.path(), &format!("{REQUIRED}[runtimes.claude-cli]\n")).unwrap();
    let rt = &cfg.runtimes["claude-cli"];
    let p = &cfg.probe;
    assert_eq!(
        (
            cfg.repo_url_template.as_str(),
            cfg.resource_sample_ms,
            cfg.judged_placement_s,
            cfg.remote_head_try_s,
            cfg.tags.clone(),
            (rt.enabled, rt.bin.clone(), rt.slots),
        ),
        (
            "https://github.com/{repo}.git",
            10_000,
            300,
            30,
            vec![],
            (true, None, 1)
        )
    );
    assert_eq!(
        (
            p.interval_s,
            p.restart_max_s,
            p.restart_unit_s,
            p.tmux_session.as_str(),
            p.command.clone(),
            p.prompt.as_str(),
            p.refresh_wait_s,
            p.start_wait_s,
        ),
        (
            600,
            600,
            60,
            "fc-usage-probe",
            None,
            "Reply with the single word ok.",
            None,
            30
        )
    );
    assert_eq!(
        (cfg.cred_socket(), cfg.mcp_socket(), cfg.tmux_socket()),
        (
            PathBuf::from("/var/lib/fc/cred.sock"),
            PathBuf::from("/var/lib/fc/mcp.sock"),
            PathBuf::from("/var/lib/fc/tmux.sock")
        )
    );
}

#[test]
fn the_tls_name_is_the_core_urls_host_unless_set() {
    let dir = tempfile::tempdir().unwrap();
    let derived = load(dir.path(), REQUIRED).unwrap();
    let set = load(
        dir.path(),
        &format!("tls_domain = \"core.internal\"\n{REQUIRED}"),
    )
    .unwrap();
    assert_eq!(
        (derived.tls_domain(), set.tls_domain()),
        ("core.example".to_owned(), "core.internal".to_owned())
    );
}

#[test]
fn a_repo_name_goes_through_the_template_and_a_path_or_url_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let github = load(dir.path(), REQUIRED).unwrap();
    let own = load(
        dir.path(),
        &format!("repo_url_template = \"git@git.example:{{repo}}.git\"\n{REQUIRED}"),
    )
    .unwrap();
    let spaced = format!("repo_url_template = \" /srv/git/{{repo}} \"\n{REQUIRED}");
    let spaced = load(dir.path(), &spaced).unwrap();
    assert_eq!(
        [
            github.repo_url("acme/api"),
            own.repo_url("acme/api"),
            own.repo_url("/srv/git/api.git"),
            own.repo_url("ssh://git.example/api.git"),
            github.repo_url("git@git.example:acme/api.git"),
            spaced.repo_url("acme/api"),
            github.repo_url("/srv/git/api.git "),
        ],
        [
            "https://github.com/acme/api.git",
            "git@git.example:acme/api.git",
            "/srv/git/api.git",
            "ssh://git.example/api.git",
            "git@git.example:acme/api.git",
            "/srv/git/acme/api",
            "/srv/git/api.git",
        ]
    );
}

#[test]
fn a_relative_path_as_the_template_of_a_repo_is_refused() {
    let with = |template: &str| format!("repo_url_template = \"{template}\"\n{REQUIRED}");
    let why = "repo_url_template is a relative path. Write a URL, or the path from the root, with \
               a / in front";
    for relative in [
        "git/{repo}",
        "../{repo}.git",
        " ~/git/{repo}",
        "./a:b/{repo}",
    ] {
        assert_eq!(error(&with(relative)), why, "{relative}");
    }
    let dir = tempfile::tempdir().unwrap();
    for whole in [
        "/srv/a:b/{repo}",
        "file:///srv/{repo}",
        "git.example:{repo}",
    ] {
        let cfg = load(dir.path(), &with(whole)).unwrap();
        assert_eq!(cfg.repo_url_template, whole);
    }
}

#[test]
fn the_host_token_is_read_trimmed_and_a_missing_file_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let token = dir.path().join("host.token");
    let text = REQUIRED.replace("/etc/fc/host.token", &token.display().to_string());
    let cfg = load(dir.path(), &text).unwrap();
    let missing = cfg.host_token().unwrap_err();
    std::fs::write(&token, "  host-token-1\n").unwrap();
    assert_eq!(
        (format!("{missing:#}"), cfg.host_token().unwrap()),
        (
            "reading the file that `host_token_file` names: No such file or directory (os error 2)"
                .to_owned(),
            "host-token-1".to_owned()
        )
    );
}

#[test]
fn a_config_that_is_missing_unreadable_or_unsafe_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let missing = Config::load(&dir.path().join("none.toml")).unwrap_err();
    assert_eq!(
        format!("{missing:#}"),
        format!(
            "reading {}: No such file or directory (os error 2)",
            dir.path().join("none.toml").display()
        )
    );
    assert_eq!(
        [
            error("tags = []\nhost_id = 3\n"),
            error("host_id = \"h-1\"\n"),
        ],
        [
            "parsing <dir>/daemon.toml: line 2: invalid type: integer, expected a string",
            "parsing <dir>/daemon.toml: line 1: missing field `core_url`",
        ]
    );
    assert_eq!(
        [
            error(&REQUIRED.replace("https://", "http://")),
            error(&format!("{REQUIRED}[runtimes.fake]\n")),
            error(&format!("{REQUIRED}[runtimes.opencode]\n")),
            error(&format!(
                "repo_url_template = \"https://u:x@h/{{repo}}\"\n{REQUIRED}"
            )),
        ],
        [
            "core_url must be https:// (the stream carries tokens, J91)",
            "runtimes.fake needs `bin`",
            "unknown runtime `opencode`",
            "repo_url_template has a login, a query or a fragment in its URL. A secret can stand \
             there, and the URL goes into logs and events. Leave it out: the credential helper of \
             the daemon gives git the token of the attempt. A server that does not take that token \
             needs ssh with a key",
        ]
    );
    let dir = tempfile::tempdir().unwrap();
    let fake = load(
        dir.path(),
        &format!("{REQUIRED}[runtimes.fake]\nbin = \"/opt/fake\"\nenabled = false\nslots = 3\n"),
    )
    .unwrap();
    let rt = &fake.runtimes["fake"];
    assert_eq!(
        (rt.enabled, rt.bin.clone(), rt.slots),
        (false, Some(PathBuf::from("/opt/fake")), 3)
    );
}

/// A host token that is pasted here belongs in the file that the config names.
#[test]
fn a_token_in_the_config_is_in_no_error() {
    let errors = [
        error(&format!("{REQUIRED}tags = \"fch_HUNTER2\"\n")),
        error(&format!("{REQUIRED}tags = \"a, expected HUNTER2\"\n")),
        error(&format!("{REQUIRED}fch_HUNTER2 = 1\n")),
        error(&format!("{REQUIRED}tls_domain = \"fch_HUNTER2\n")),
        error(&REQUIRED.replace("https://core", "fch_HUNTER2")),
        error(&format!(
            "repo_url_template = \"https://HUNTER2@h/{{repo}}\"\n{REQUIRED}"
        )),
    ];
    for error in errors {
        assert!(!error.contains("HUNTER2"), "{error}");
    }

    let dir = tempfile::tempdir().unwrap();
    let token = REQUIRED.replace("/etc/fc/host.token", "fch_HUNTER2");
    let error = load(dir.path(), &token).unwrap().host_token().unwrap_err();
    assert!(!format!("{error:#} {error:?}").contains("HUNTER2"));
}

#[test]
fn the_probes_wait_for_an_answer_is_from_a_second_to_an_hour() {
    let with = |seconds: u64| format!("{REQUIRED}[probe]\nrefresh_wait_s = {seconds}\n");
    let dir = tempfile::tempdir().unwrap();
    let taken = |seconds| {
        let cfg = load(dir.path(), &with(seconds)).unwrap();
        cfg.probe.refresh_wait_s
    };
    assert_eq!([taken(1), taken(3600)], [Some(1), Some(3600)]);
    assert_eq!(
        [error(&with(0)), error(&with(3601))],
        [0, 3601].map(|seconds| format!(
            "probe.refresh_wait_s is {seconds}, and must be from 1 to 3600: with 0 no answer is \
             in time, and the probe restarts for ever"
        ))
    );
}

#[test]
fn the_probes_wait_for_a_start_is_from_a_second_to_ten_minutes() {
    let with = |seconds: u64| format!("{REQUIRED}[probe]\nstart_wait_s = {seconds}\n");
    let dir = tempfile::tempdir().unwrap();
    let taken = |seconds| {
        let cfg = load(dir.path(), &with(seconds)).unwrap();
        cfg.probe.start_wait_s
    };
    assert_eq!([taken(1), taken(600)], [1, 600]);
    assert_eq!(
        [error(&with(0)), error(&with(601))],
        [0, 601].map(|seconds| format!(
            "probe.start_wait_s is {seconds}, and must be from 1 to 600: with 0 no claude starts \
             in time, and with more a failed start is reported too late"
        ))
    );
}

#[test]
fn the_limit_on_a_judged_placement_leaves_room_for_the_wait_before_it_and_a_minute() {
    let with = |seconds: u64| format!("{REQUIRED}judged_placement_s = {seconds}\n");
    let dir = tempfile::tempdir().unwrap();
    let taken = |seconds| load(dir.path(), &with(seconds)).unwrap().judged_placement_s;
    assert_eq!([taken(1), taken(500)], [1, 500]);
    assert_eq!(
        [error(&with(0)), error(&with(501))],
        [0, 501].map(|seconds| format!(
            "judged_placement_s is {seconds}, and must be from 1 to 500: the core ends an attempt \
             that has not started after 600 s"
        ))
    );
    assert_eq!(
        i64::try_from(START_DEADLINE_S).unwrap(),
        fc_domain::knobs::START_DEADLINE.as_secs()
    );
}

#[test]
fn a_silent_core_is_given_up_when_the_core_gives_up_the_host() {
    let silent = i64::try_from(fc_daemon::link::CORE_SILENT.as_secs());
    assert_eq!(silent.unwrap(), fc_domain::knobs::HOST_LOST.as_secs());
}

#[test]
fn a_try_to_read_the_remote_head_takes_a_minute_at_most() {
    let with = |seconds: u64| format!("{REQUIRED}remote_head_try_s = {seconds}\n");
    let dir = tempfile::tempdir().unwrap();
    let taken = |seconds| load(dir.path(), &with(seconds)).unwrap().remote_head_try_s;
    assert_eq!([taken(1), taken(60)], [1, 60]);
    assert_eq!(
        [error(&with(0)), error(&with(61))],
        [0, 61].map(|seconds| format!(
            "remote_head_try_s is {seconds}, and must be from 1 to 60: with 0 no head is ever \
             read, and with more a killed run is reported too late"
        ))
    );
}

/// The kernel takes 107 bytes for the path of a socket. Without the check the
/// daemon would run without its credential socket and its probe.
#[test]
fn a_state_dir_too_long_for_its_sockets_is_refused() {
    let state_dir = |bytes: usize| format!("/{}", "s".repeat(bytes - 1));
    let with = |bytes| REQUIRED.replace("/var/lib/fc", &state_dir(bytes));
    let dir = tempfile::tempdir().unwrap();
    // `/cred.sock` and `/tmux.sock` are 10 bytes each.
    let longest = load(dir.path(), &with(97)).unwrap();
    assert_eq!(
        [longest.cred_socket(), longest.tmux_socket()].map(|p| p.as_os_str().len()),
        [107, 107]
    );
    assert_eq!(
        error(&with(98)),
        format!(
            "state_dir is too long: {}/cred.sock is 108 bytes, and the path of a socket has at \
             most 107",
            state_dir(98)
        )
    );
}
