//! What `fc-dev replay-check` prints and how it exits.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use fc_store::NewEvent;
use fc_testkit::test_db;
use std::path::Path;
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

#[tokio::test]
async fn a_difference_fails_the_check_and_is_the_result_of_the_diff() {
    let db = test_db().await;
    let choice = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "sonnet".into(),
        pool: Some("subscription:acct".into()),
    };
    // The pool has no sample, so the boot decides `alert.raised`.
    let booted = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: CoreConfig {
            tiers: [(Tier::Standard, vec![choice])].into(),
        },
        rules_version: RULES_VERSION,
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
    let url_file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fc-dev-replay-check.url");
    std::fs::write(&url_file, &db.url).unwrap();
    let counts = "     1  alert.raised\n     1  core.booted\n     2  events in all\n";

    assert_eq!(
        replay_check(&url_file, &[]),
        (
            Some(0),
            format!(
                "{counts}replay: folded 0 events that older rules decided, \
                 recomputed the decisions of 1 inputs\n\
                 replay: the stored projection is reproduced\n"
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
            counts.to_owned(),
            format!("fc-dev: replay: {difference}\n")
        )
    );
    let (code, stdout, stderr) = replay_check(&url_file, &["--diff"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(
        stdout.starts_with(&format!(
            "{counts}diff: version {RULES_VERSION} of the rules decides what was recorded \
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
