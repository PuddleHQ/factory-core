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
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_000);

/// The exit code, stdout and stderr of `fc-dev` with `args`.
fn fc_dev(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fc-dev"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// A store and a file with its URL.
struct Log {
    db: TestDb,
    url_file: PathBuf,
}

impl Log {
    /// One boot for each version of the rules. The first one also decides
    /// `alert.raised`, because its pool has no sample.
    async fn with_boots(name: &str, versions: &[u32]) -> Self {
        let boots: Vec<(u32, bool)> = versions.iter().map(|version| (*version, true)).collect();
        Self::with_pools(name, &boots).await
    }

    /// As `with_boots`. Each boot also says whether its config has the pool.
    async fn with_pools(name: &str, boots: &[(u32, bool)]) -> Self {
        let db = test_db().await;
        let mut store = db.store().await;
        let mut state = State::default();
        for (rules_version, has_pool) in boots {
            let choice = RuntimeChoice {
                runtime: "claude-cli".into(),
                model: "sonnet".into(),
                pool: Some("subscription:acct".into()),
            };
            let tiers = if *has_pool {
                [(Tier::Standard, vec![choice])].into()
            } else {
                BTreeMap::new()
            };
            let booted = EventBody::CoreBooted(CoreBooted {
                core_version: "0.1.0".into(),
                boot_id: "boot".into(),
                at: T0,
                config: CoreConfig { tiers },
                rules_version: *rules_version,
            });
            store
                .submit(&mut state, T0, NewEvent::new(Actor::Core, booted))
                .await
                .unwrap();
        }
        let url_file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.url"));
        std::fs::write(&url_file, &db.url).unwrap();
        Self { db, url_file }
    }

    async fn admin(&self, sql: &str) {
        let (admin, connection) = tokio_postgres::connect(&self.db.url, NoTls).await.unwrap();
        tokio::spawn(connection);
        admin.batch_execute(sql).await.unwrap();
    }

    /// Changes the detail of the alert that the first boot decided.
    async fn tamper(&self) {
        self.admin(
            "alter table events disable trigger user; \
             update events set payload = jsonb_set(payload, '{detail}', '\"other\"') where seq = 2",
        )
        .await;
    }

    fn check(&self, flags: &[&str]) -> (Option<i32>, String, String) {
        let url_file = self.url_file.to_str().unwrap();
        fc_dev(&[&["replay-check", "--url-file", url_file], flags].concat())
    }
}

const NOW: u32 = RULES_VERSION;
const DIFFERENCE: &str = "the decisions after input 1 diverge: \
                          recorded [alert.raised], recomputed [alert.raised]";

fn counts(boots: u64) -> String {
    format!(
        "     1  alert.raised\n{boots:>6}  core.booted\n{:>6}  events in all\n",
        boots + 1
    )
}

#[tokio::test]
async fn a_pass_names_the_parts_of_other_versions_and_exits_0() {
    let log = Log::with_boots("pass", &[NOW, NOW - 1, NOW, NOW + 1]).await;

    assert_eq!(
        log.check(&[]),
        (
            Some(0),
            format!(
                "{}replay: recomputed 2 inputs with version {NOW} of the rules\n\
                 replay: folded 2 events that other versions decided\n\
                 \x20 events 3 to 3: version {}\n\
                 \x20 events 5 to 5: version {}\n\
                 replay: the stored projection is reproduced\n\
                 replay: PASSED\n",
                counts(4),
                NOW - 1,
                NOW + 1
            ),
            String::new()
        )
    );
}

#[tokio::test]
async fn a_log_of_other_versions_only_is_not_checked_and_exits_2() {
    let log = Log::with_boots("other-versions", &[NOW + 1]).await;

    assert_eq!(
        log.check(&[]),
        (
            Some(2),
            format!(
                "{}replay: recomputed 0 inputs with version {NOW} of the rules\n\
                 replay: folded 2 events that other versions decided\n\
                 \x20 events 1 to 2: version {}\n\
                 replay: the stored projection is reproduced\n\
                 replay: NOT CHECKED: version {NOW} of the rules decided none of these events\n",
                counts(1),
                NOW + 1
            ),
            String::new()
        )
    );
}

#[tokio::test]
async fn an_empty_store_is_not_checked_and_no_projection_is_reported() {
    let log = Log::with_boots("empty", &[]).await;

    assert_eq!(
        log.check(&[]),
        (
            Some(2),
            format!(
                "     0  events in all\n\
                 replay: recomputed 0 inputs with version {NOW} of the rules\n\
                 replay: folded 0 events that other versions decided\n\
                 replay: NOT CHECKED: version {NOW} of the rules decided none of these events\n"
            ),
            String::new()
        )
    );
    assert_eq!(
        log.check(&["--diff"]),
        (
            Some(2),
            "     0  events in all\ndiff: NOT CHECKED: the log is empty\n".to_owned(),
            String::new()
        )
    );
}

#[tokio::test]
async fn a_difference_fails_the_check_and_is_a_result_of_the_diff() {
    let log = Log::with_boots("difference", &[NOW, NOW - 1]).await;
    let (code, stdout, stderr) = log.check(&["--diff"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(
        stdout,
        format!(
            "{}diff: version {NOW} of the rules decides what was recorded for the first 2 inputs\n\
             diff: no difference in the whole log\n",
            counts(2)
        )
    );

    log.tamper().await;

    assert_eq!(
        log.check(&[]),
        (
            Some(1),
            format!(
                "{}replay: recomputed 0 inputs with version {NOW} of the rules\n\
                 replay: folded 0 events that other versions decided\n",
                counts(2)
            ),
            format!("fc-dev: replay: FAILED: {DIFFERENCE}\n")
        )
    );
    let (code, stdout, stderr) = log.check(&["--diff"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(
        stdout.starts_with(&format!(
            "{}diff: version {NOW} of the rules decides what was recorded for the first 0 inputs\n\
             diff: first difference: {DIFFERENCE}\n  recorded:   {{",
            counts(2)
        )),
        "{stdout}"
    );
    assert_eq!(
        stdout.matches("\"detail\":\"other\"").count(),
        1,
        "{stdout}"
    );
}

#[tokio::test]
async fn a_projection_that_the_log_does_not_rebuild_fails_the_check() {
    let log = Log::with_boots("projection", &[NOW]).await;
    log.admin("update projection set data = jsonb_set(data, '{tick_no}', '99')")
        .await;

    let (code, stdout, stderr) = log.check(&[]);

    assert_eq!(
        (code, stderr.as_str()),
        (
            Some(1),
            "fc-dev: replay: FAILED: the stored projection differs from the state the events rebuild\n"
        )
    );
    assert!(!stdout.contains("PASSED"), "{stdout}");
}

/// A release that does not know a later event type checks the log before it.
#[tokio::test]
async fn an_unknown_event_names_the_flag_that_checks_the_log_before_it() {
    let log = Log::with_boots("unknown-event", &[NOW, NOW + 1]).await;
    log.admin(
        "insert into events (seq, type, version, payload, actor, recorded_at) \
         values (4, 'task.vanished', 1, '{}', 'core', now())",
    )
    .await;
    let unknown = (
        Some(1),
        String::new(),
        "fc-dev: stored event 4 does not decode: unknown event type \"task.vanished\"\n\
         replay-check --to 3 checks the log before it\n"
            .to_owned(),
    );

    assert_eq!(log.check(&[]), unknown);
    assert_eq!(log.check(&["--diff"]), unknown);
    assert_eq!(
        log.check(&["--to", "3"]),
        (
            Some(0),
            format!(
                "{}replay: recomputed 1 inputs with version {NOW} of the rules\n\
                 replay: folded 1 events that other versions decided\n\
                 \x20 events 3 to 3: version {}\n\
                 replay: the stored projection is not compared, because of --to\n\
                 replay: PASSED\n",
                counts(2),
                NOW + 1
            ),
            String::new()
        )
    );
}

#[tokio::test]
async fn a_cut_between_an_input_and_its_decision_is_not_checked_and_exits_2() {
    let log = Log::with_boots("cut", &[NOW]).await;

    assert_eq!(
        log.check(&["--to", "1"]),
        (
            Some(2),
            format!(
                "     1  core.booted\n     1  events in all\n\
                 replay: recomputed 0 inputs with version {NOW} of the rules\n\
                 replay: folded 0 events that other versions decided\n\
                 replay: the stored projection is not compared, because of --to\n\
                 replay: NOT CHECKED: input 1 lacks decisions, and either the cut or the log \
                 lost them. A cut at 0, before the input, or at 2, the end of its pass, \
                 decides it, or the check without --to\n"
            ),
            String::new()
        )
    );
    assert_eq!(log.check(&["--to", "2"]).0, Some(0));
}

/// Event 2 decided `alert.raised`, the log lost it, and a boot of newer
/// rules follows.
#[tokio::test]
async fn no_cut_passes_an_input_whose_decision_the_log_lost() {
    let log = Log::with_pools(
        "lost-decision",
        &[(NOW, false), (NOW, true), (NOW + 1, true)],
    )
    .await;
    log.admin(
        "alter table events disable trigger user; \
         delete from events where seq = 3 and type = 'alert.raised'; \
         update events set seq = 3 where seq = 4 and type = 'core.booted'",
    )
    .await;
    let failed = "fc-dev: replay: FAILED: the decisions after input 2 diverge: \
                  recorded [], recomputed [alert.raised]\n";

    let (code, stdout, stderr) = log.check(&["--to", "2"]);
    assert_eq!((code, stderr.as_str()), (Some(2), ""));
    assert_eq!(
        stdout.lines().last().unwrap(),
        "replay: NOT CHECKED: input 2 lacks decisions, and either the cut or the log lost them. \
         A cut at 1, before the input, or at 3, the end of its pass, decides it, \
         or the check without --to"
    );
    assert_eq!(log.check(&["--to", "1"]).0, Some(0));
    for flags in [&["--to", "3"][..], &[]] {
        let (code, _, stderr) = log.check(flags);
        assert_eq!((code, stderr.as_str()), (Some(1), failed), "{flags:?}");
    }
}

#[tokio::test]
async fn a_missing_decision_at_the_end_of_the_log_fails_the_check_without_to() {
    let log = Log::with_boots("missing-decision", &[NOW]).await;
    log.admin("alter table events disable trigger user; delete from events where seq = 2")
        .await;

    let (code, _, stderr) = log.check(&[]);

    assert_eq!(
        (code, stderr.as_str()),
        (
            Some(1),
            "fc-dev: replay: FAILED: the decisions after input 1 diverge: \
             recorded [], recomputed [alert.raised]\n"
        )
    );
    assert_eq!(log.check(&["--to", "1"]).0, Some(2));
}

#[test]
fn arguments_it_does_not_know_or_cannot_use_exit_1_and_say_why() {
    let first_line = |args: &[&str]| {
        let (code, stdout, stderr) = fc_dev(args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{args:?}");
        stderr.lines().next().unwrap().to_owned()
    };

    assert_eq!(
        first_line(&["replay-check", "--url-file", "u", "--dif"]),
        "fc-dev: unknown argument \"--dif\""
    );
    assert_eq!(
        first_line(&["replay-check", "--url-file", "u", "--to"]),
        "fc-dev: --to needs a value"
    );
    assert_eq!(
        first_line(&["replay-check", "--url-file", "u", "--to", "x"]),
        "fc-dev: --to \"x\" is no sequence number"
    );
    assert_eq!(
        first_line(&["replay-check", "--url-file", "u", "--to", "3", "--diff"]),
        "fc-dev: --diff reads the whole log, so it takes no --to"
    );
    assert_eq!(first_line(&["replay-check"]), "fc-dev: missing --url-file");
    assert_eq!(
        first_line(&["postgres", "stop", "--port", "1"]),
        "fc-dev: unknown argument \"--port\""
    );
    assert!(first_line(&[]).starts_with("fc-dev: usage: "));
}
