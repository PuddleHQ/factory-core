//! What `fc-dev replay-check` prints and how it exits.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use fc_store::NewEvent;
use fc_testkit::{TestDb, test_db};
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_000);

/// The exit code, stdout and stderr of `fc-dev replay-check`.
fn replay_check(url_file: &Path, flags: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fc-dev"))
        .args(["replay-check", "--url-file"])
        .arg(url_file)
        .args(flags)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// A store with one boot at `rules_version`, which decides `alert.raised`
/// because its pool has no sample, and a file with the store's URL.
async fn booted_at(rules_version: u32) -> (TestDb, PathBuf) {
    let db = test_db().await;
    let choice = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "sonnet".into(),
        pool: Some("subscription:acct".into()),
    };
    let booted = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: CoreConfig {
            tiers: [(Tier::Standard, vec![choice])].into(),
        },
        rules_version,
    });
    db.store()
        .await
        .submit(
            &mut State::default(),
            T0,
            NewEvent::new(Actor::Core, booted),
        )
        .await
        .unwrap();
    let url_file =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fc-dev-{rules_version}.url"));
    std::fs::write(&url_file, &db.url).unwrap();
    (db, url_file)
}

const COUNTS: &str = "     1  alert.raised\n     1  core.booted\n     2  events in all\n";

#[tokio::test]
async fn a_check_that_recomputed_nothing_is_no_pass() {
    let (_db, url_file) = booted_at(RULES_VERSION - 1).await;

    assert_eq!(
        replay_check(&url_file, &[]),
        (
            Some(2),
            format!(
                "{COUNTS}replay: folded 2 events that older rules decided\n\
                 replay: the stored projection is reproduced\n\
                 replay: NOT CHECKED: the current rules decided no part of this log\n"
            ),
            String::new()
        )
    );
}

#[tokio::test]
async fn a_difference_fails_the_check_and_is_the_result_of_the_diff() {
    let (db, url_file) = booted_at(RULES_VERSION).await;

    assert_eq!(
        replay_check(&url_file, &[]),
        (
            Some(0),
            format!(
                "{COUNTS}replay: folded 0 events that older rules decided\n\
                 replay: the stored projection is reproduced\n\
                 replay: recomputed the decisions of 1 inputs, all as recorded\n"
            ),
            String::new()
        )
    );

    let (admin, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    admin
        .batch_execute(
            "alter table events disable trigger user; \
             update events set payload = jsonb_set(payload, '{detail}', '\"older\"') where seq = 2",
        )
        .await
        .unwrap();
    let difference = "the decisions after input 1 diverge: \
                      recorded [alert.raised], recomputed [alert.raised]";

    assert_eq!(
        replay_check(&url_file, &[]),
        (
            Some(1),
            COUNTS.to_owned(),
            format!("fc-dev: replay: {difference}\n")
        )
    );
    let (code, stdout, stderr) = replay_check(&url_file, &["--diff"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(
        stdout.starts_with(&format!(
            "{COUNTS}diff: version {RULES_VERSION} of the rules decides what was recorded \
             for the first 0 inputs\ndiff: first difference: {difference}\n  recorded:   {{"
        )),
        "{stdout}"
    );
    assert_eq!(
        stdout.matches("\"detail\":\"older\"").count(),
        1,
        "{stdout}"
    );
}
