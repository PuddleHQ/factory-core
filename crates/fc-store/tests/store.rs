//! The event store against a real Postgres: append in one transaction,
//! gap-free sequence numbers, idempotency keys, the projection, rebuild.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::STATE_VERSION;
use fc_domain::*;
use fc_store::{Appended, NewEvent, Store, StoreError, append};
use fc_testkit::{TestDb, test_db};
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_123);

fn boot() -> NewEvent {
    NewEvent::new(
        Actor::Core,
        EventBody::CoreBooted(CoreBooted {
            core_version: "0.1.0".into(),
            boot_id: "boot-1".into(),
            at: T0,
            config: CoreConfig::default(),
            rules_version: RULES_VERSION,
        }),
    )
}

fn repo_add(repo: &str) -> NewEvent {
    NewEvent::new(
        Actor::Driver,
        EventBody::RepoEnrolled(RepoEnrolled {
            repo: repo.into(),
            integration_branch: "main".into(),
            installation_id: None,
            spec_paths: vec![],
            own: true,
        }),
    )
}

/// A booted store with one enrolled repo: events 1 (boot), 2 (tick), 3 (repo).
async fn started(db: &TestDb) -> (Store, State) {
    let mut store = db.store().await;
    let mut state = State::default();
    store.submit(&mut state, T0, boot()).await.unwrap();
    store
        .submit(&mut state, T0, repo_add("acme/widgets").with_key("cmd-1"))
        .await
        .unwrap();
    (store, state)
}

async fn raw(db: &TestDb) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

#[tokio::test]
async fn an_input_is_stored_with_its_tick_under_gap_free_sequence_numbers() {
    let db = test_db().await;
    let (store, _) = started(&db).await;

    let events = store.load_events().await.unwrap();

    assert_eq!(
        events,
        vec![
            Event {
                seq: 1,
                recorded_at: T0,
                actor: Actor::Core,
                idem_key: None,
                body: boot().body
            },
            Event {
                seq: 2,
                recorded_at: T0,
                actor: Actor::Core,
                idem_key: None,
                body: EventBody::TickClock(TickClock {
                    tick_no: 1,
                    now: T0,
                    trigger: TickTrigger::Input,
                }),
            },
            Event {
                seq: 3,
                recorded_at: T0,
                actor: Actor::Driver,
                idem_key: Some("cmd-1".into()),
                body: repo_add("acme/widgets").body,
            },
        ]
    );
}

#[tokio::test]
async fn a_duplicate_idempotency_key_returns_the_first_result_and_appends_nothing() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let before = state.clone();
    let later = Timestamp(T0.0 + 5_000);

    let retried = store
        .submit(
            &mut state,
            later,
            repo_add("acme/widgets").with_key("cmd-1"),
        )
        .await;

    let first = Event {
        seq: 3,
        recorded_at: T0,
        actor: Actor::Driver,
        idem_key: Some("cmd-1".into()),
        body: repo_add("acme/widgets").body,
    };
    assert_eq!(retried.unwrap(), Appended::Duplicate(vec![first]));
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(state, before);
}

#[tokio::test]
async fn a_duplicate_returns_the_decisions_the_first_input_caused() {
    let db = test_db().await;
    let mut store = db.store().await;
    let mut state = State::default();
    let mut on_subscription = boot();
    if let EventBody::CoreBooted(booted) = &mut on_subscription.body {
        let choice = RuntimeChoice {
            runtime: "claude-cli".into(),
            model: "sonnet".into(),
            pool: Some("subscription:acct".into()),
        };
        booted.config.tiers = [(Tier::Standard, vec![choice])].into();
    }
    // A pool with no sample is stale, which raises an alert: one decision.
    let first = store
        .submit(&mut state, T0, on_subscription.clone().with_key("boot-1"))
        .await;

    let retried = store
        .submit(&mut state, T0, on_subscription.with_key("boot-1"))
        .await;

    let first = first.unwrap();
    let types: Vec<&str> = first.events().iter().map(|e| e.body.type_name()).collect();
    assert_eq!(types, ["core.booted", "alert.raised"]);
    assert_eq!(
        retried.unwrap(),
        Appended::Duplicate(first.events().to_vec())
    );
    assert_eq!(store.load_events().await.unwrap().len(), 2);
}

/// U+0000 is the one character Postgres `jsonb` and `text` refuse.
/// U+E000 is the store's own escape character.
const HOSTILE_TEXT: &str = "nul \u{0} here, \u{E000} alone, \u{E000}0 before a zero";
const HOSTILE_KEY: &str = "h\u{0}1/boot\u{0}/7";

fn hostile_task() -> NewEvent {
    NewEvent::new(
        Actor::Driver,
        EventBody::TaskCreated(TaskCreated {
            task_id: TaskId(1),
            repo: "acme/widgets".into(),
            title: "a \u{0} title".into(),
            text: HOSTILE_TEXT.into(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P2,
            footprint: Footprint::default(),
            required_tags: Tags::new(),
            deps: vec![],
            needs: vec![],
            source: TaskSource::Cli,
            fix_of: None,
            rulings: Vec::new(),
            covers: vec![],
            fault_of: None,
        }),
    )
}

fn hostile_result() -> NewEvent {
    let payload = serde_json::json!({
        "key \u{0}": ["value \u{0}", {"\u{E000}": "\u{E000}0"}],
    });
    let body = EventBody::ResultReceived(ResultReceived {
        host_id: "h\u{0}1".into(),
        at: AttemptRef {
            job_id: JobId(9),
            attempt: 1,
        },
        payload,
        exit: Exit {
            code: Some(0),
            signal: None,
            runtime_subtype: "\u{0}".into(),
        },
        totals: Totals::default(),
        branch_absent: false,
        branch_attestation: None,
        result_resumed: false,
        raw_tail_ref: None,
    });
    NewEvent::new(Actor::Daemon("h\u{0}1".into()), body).with_key(HOSTILE_KEY)
}

#[tokio::test]
async fn a_nul_in_any_recorded_string_is_stored_and_read_back_exactly() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;

    let task = store.submit(&mut state, T0, hostile_task()).await;
    let result = store.submit(&mut state, T0, hostile_result()).await;
    let retried = store.submit(&mut state, T0, hostile_result()).await;

    let recorded = |appended: Result<Appended, StoreError>| match appended.unwrap() {
        Appended::New(events) => events[1].clone(),
        Appended::Duplicate(_) => panic!("recorded before"),
    };
    assert_eq!(recorded(task).body, hostile_task().body);
    let result = recorded(result);
    assert_eq!(
        result,
        Event {
            seq: 10,
            recorded_at: T0,
            actor: Actor::Daemon("h\u{0}1".into()),
            idem_key: Some(HOSTILE_KEY.into()),
            body: hostile_result().body,
        }
    );
    assert_eq!(retried.unwrap(), Appended::Duplicate(vec![result.clone()]));
    let stored = store.load_events().await.unwrap();
    assert_eq!(stored[4].body, hostile_task().body);
    assert_eq!(stored[9], result);
    assert_eq!(state.tasks[&TaskId(1)].text, HOSTILE_TEXT);
    assert_eq!(
        store
            .snapshot()
            .await
            .unwrap()
            .load_projection()
            .await
            .unwrap(),
        Some((10, state.clone()))
    );
    assert_eq!(store.rebuild().await.unwrap(), state);
}

/// Issue 62: a core from before the limit on nested JSON recorded what
/// `serde_json` reads, 127 levels, and the levels of the event came on top.
/// The log is append-only, so every later core has to read that event.
#[tokio::test]
async fn an_event_nested_deeper_than_a_message_can_be_is_read_back() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    // The largest double, which `jsonb` gives back as 309 digits.
    let deep = [&"[".repeat(127), "1.7976931348623157e308", &"]".repeat(127)].concat();
    let value: serde_json::Value = serde_json::from_str(&deep).unwrap();
    let at = AttemptRef {
        job_id: JobId(9),
        attempt: 1,
    };
    let update = NewEvent::new(
        Actor::Daemon("h1".into()),
        EventBody::BriefUpdated(BriefUpdated {
            host_id: "h1".into(),
            at,
            brief_key: "T-1".into(),
            request_id: "req-1".into(),
            ops: vec![BriefOp {
                op: BriefOpKind::Set,
                field: "next_step".into(),
                value: value.clone(),
            }],
            ts_host: T0,
        }),
    )
    .with_key("h1/boot-a/1");
    let EventBody::ResultReceived(result) = hostile_result().body else {
        panic!("a result");
    };
    let result = NewEvent::new(
        Actor::Daemon("h1".into()),
        EventBody::ResultReceived(ResultReceived {
            payload: value,
            ..result
        }),
    )
    .with_key("h1/boot-a/2");

    for input in [update, result] {
        let recorded = store.submit(&mut state, T0, input.clone()).await.unwrap();
        let again = store.submit(&mut state, T0, input).await.unwrap();
        assert_eq!(again.events(), &recorded.events()[1..]);
    }

    assert_eq!(store.rebuild().await.unwrap(), state);
    assert_eq!(store.load_state().await.unwrap(), state);
}

#[tokio::test]
async fn the_projection_is_the_state_at_the_end_of_the_log() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;

    let projection = store
        .snapshot()
        .await
        .unwrap()
        .load_projection()
        .await
        .unwrap();
    let rebuilt = store.rebuild().await.unwrap();

    assert_eq!(state.last_seq, 3);
    assert_eq!(projection, Some((3, state.clone())));
    assert_eq!(rebuilt, state);
    assert_eq!(
        state.repos.keys().collect::<Vec<_>>(),
        [&RepoName::from("acme/widgets")]
    );
}

#[tokio::test]
async fn a_missing_or_outdated_projection_is_rebuilt_from_the_events() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;
    let sql = raw(&db).await;

    sql.execute("update projection set seq = 2", &[])
        .await
        .unwrap();
    let behind = store.load_state().await.unwrap();
    sql.execute("delete from projection", &[]).await.unwrap();
    let missing = store.load_state().await.unwrap();

    assert_eq!(behind, state);
    assert_eq!(missing, state);
}

#[tokio::test]
async fn a_projection_of_another_state_version_is_not_read() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;
    let sql = raw(&db).await;

    for version in (0..STATE_VERSION).chain([STATE_VERSION + 1]) {
        let stale_name = format!("state@{version}");
        sql.execute(
            "update projection set name = $1, data = '{}'",
            &[&stale_name],
        )
        .await
        .unwrap();

        assert_eq!(
            store
                .snapshot()
                .await
                .unwrap()
                .load_projection()
                .await
                .unwrap(),
            None,
            "{stale_name}"
        );
        assert_eq!(store.load_state().await.unwrap(), state, "{stale_name}");
    }
}

#[tokio::test]
async fn events_can_be_neither_updated_nor_deleted() {
    let db = test_db().await;
    let (store, _) = started(&db).await;
    let sql = raw(&db).await;

    let update = sql
        .execute("update events set actor = 'user' where seq = 3", &[])
        .await;
    let delete = sql.execute("delete from events where seq = 3", &[]).await;

    let message = |result: Result<u64, tokio_postgres::Error>| {
        result
            .unwrap_err()
            .as_db_error()
            .map(|e| e.message().to_owned())
    };
    let refused = Some("events is append-only: rows are never updated or deleted".to_owned());
    assert_eq!(message(update), refused);
    assert_eq!(message(delete), refused);
    assert_eq!(store.load_events().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_state_that_is_not_the_fold_of_the_log_is_refused() {
    let db = test_db().await;
    let (mut store, _) = started(&db).await;
    let mut stale = State::default();

    let error = store
        .submit(&mut stale, T0, repo_add("acme/other"))
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "the log ends at 3 and the state expects 0: \
         the state is not the fold of this log, or another writer appended"
    );
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(stale, State::default());
}

#[tokio::test]
async fn an_append_that_is_not_committed_leaves_no_trace() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;
    let mut sql = raw(&db).await;
    let input = repo_add("acme/other");
    let mut next = state.clone();
    let decisions = step(&mut next, &input.body).unwrap();

    let tx = sql.transaction().await.unwrap();
    let appended = append(&tx, T0, &input, &decisions, &next).await.unwrap();
    tx.rollback().await.unwrap();

    assert_eq!(
        appended.events().iter().map(|e| e.seq).collect::<Vec<_>>(),
        [4]
    );
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(
        store
            .snapshot()
            .await
            .unwrap()
            .load_projection()
            .await
            .unwrap(),
        Some((3, state))
    );
}

#[tokio::test]
async fn a_decision_is_not_accepted_as_an_input() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let decision = EventBody::JobFinished(JobFinished {
        job_id: JobId(9),
        outcome: JobOutcome::Succeeded,
    });

    let error = store
        .submit(&mut state, T0, NewEvent::new(Actor::Core, decision))
        .await;

    assert!(matches!(error, Err(StoreError::NotAnInput("job.finished"))));
    assert_eq!(state.last_seq, 3);
}

#[tokio::test]
async fn migrating_twice_changes_nothing() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;

    store.migrate().await.unwrap();

    assert_eq!(store.load_state().await.unwrap(), state);
}

#[tokio::test]
async fn a_periodic_tick_is_recorded_as_its_own_input() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let later = Timestamp(T0.0 + 15_000);

    let events = store.tick(&mut state, later).await.unwrap();

    assert_eq!(
        events,
        vec![Event {
            seq: 4,
            recorded_at: later,
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::TickClock(TickClock {
                tick_no: 2,
                now: later,
                trigger: TickTrigger::Periodic,
            }),
        }]
    );
    assert_eq!(state.now, later);
}

#[tokio::test]
async fn a_recorded_key_is_found_with_its_decisions_and_an_unknown_key_is_not() {
    let db = test_db().await;
    let (store, _) = started(&db).await;

    let found = store.find_key("cmd-1").await.unwrap().unwrap();

    assert_eq!(
        found.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [3],
        "repo.enrolled decides nothing"
    );
    assert_eq!(store.find_key("cmd-2").await.unwrap(), None);
}

#[tokio::test]
async fn the_last_number_of_a_key_series_is_its_highest_recorded_seq() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    for (n, key) in [
        "h1/boot-a/1",
        "h1/boot-a/2",
        "h1/boot-a/10",
        "h1/boot-b/40",
        "h1/boot-a/x",
        "h1/boot-c/9223372036854775807",
        // Issue 62: recorded before the core refused such a seq.
        "h1/boot-a/9223372036854775808",
        "h1/boot-a/18446744073709551615",
        "h1/boot-d/18446744073709551615",
    ]
    .into_iter()
    .enumerate()
    {
        let input = repo_add(&format!("acme/r{n}")).with_key(key);
        store.submit(&mut state, T0, input).await.unwrap();
    }

    assert_eq!(store.last_key_number("h1/boot-a/").await.unwrap(), 10);
    assert_eq!(store.last_key_number("h1/boot-b/").await.unwrap(), 40);
    assert_eq!(
        store.last_key_number("h1/boot-c/").await.unwrap(),
        9_223_372_036_854_775_807
    );
    assert_eq!(store.last_key_number("h1/boot-d/").await.unwrap(), 0);
    assert_eq!(store.last_key_number("h2/boot-a/").await.unwrap(), 0);
}

#[tokio::test]
async fn the_before_commit_hook_sees_the_events_of_the_pass_and_the_state_after_it() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    store.on_before_commit(Box::new(move |events, after| {
        let names = events.iter().map(|e| e.body.type_name());
        log.lock()
            .unwrap()
            .push((names.collect(), after.repos.len()));
    }));

    store
        .submit(&mut state, T0, repo_add("acme/gadgets"))
        .await
        .unwrap();

    assert_eq!(
        *seen.lock().unwrap(),
        [(vec!["tick.clock", "repo.enrolled"], 2)]
    );
}

fn refusing_repos(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    if matches!(input, EventBody::RepoEnrolled(_)) {
        return Err(Unsettled {
            firing: "alert.raised",
        });
    }
    step(state, input)
}

fn refusing_ticks(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    if matches!(input, EventBody::TickClock(_)) {
        return Err(Unsettled {
            firing: "host.lost",
        });
    }
    step(state, input)
}

fn settling_only_ticks(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    if matches!(input, EventBody::TickClock(_)) {
        return step(state, input);
    }
    Err(Unsettled {
        firing: "alert.raised",
    })
}

/// The tick of a command moves the time, and with it what `State::admit` says.
/// A refused command records nothing, and its key stays free.
#[tokio::test]
async fn a_command_is_checked_on_the_state_after_its_tick() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let later = T0 + Span::hours(1);
    let set = |until| {
        EventBody::StopSet(StopSet {
            scope: StopScope::Hard,
            until,
            reason: "release".into(),
        })
    };
    let command = |body| NewEvent::new(Actor::User, body).with_key("cmd-2");
    let ended = set(T0 + Span::secs(1));
    assert_eq!(state.admit(&ended), Ok(()));
    let before = state.clone();

    let refused = store.command(&mut state, later, command(ended)).await;

    let Err(StoreError::Refused(why)) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(why, "a STOP needs an end after now");
    assert_eq!(state, before);
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(store.load_state().await.unwrap(), before);

    let stop = command(set(later + Span::secs(1)));
    let first = store
        .command(&mut state, later, stop.clone())
        .await
        .unwrap();
    let again = store.command(&mut state, later, stop).await.unwrap();
    assert!(matches!(first, Appended::New(_)));
    assert_eq!(again, Appended::Duplicate(first.events()[1..].to_vec()));
}

/// The caller chose its ids before the tick of the command, so the store gives them.
/// The surgery and its bug are committed together.
#[tokio::test]
async fn a_surgery_gets_its_ids_after_the_tick_and_its_bug_in_the_same_commit() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let mut open = async |key: &str, same_as| {
        let opened = EventBody::SurgeryOpened(SurgeryOpened {
            surgery_id: SurgeryId(9),
            reason: "r".into(),
            tried: "t".into(),
            same_as,
            bug_task: TaskId(9),
            repo: "acme/widgets".into(),
            crash_loop: None,
            other_crash_loops: vec![],
            mode: SurgeryMode::Commands,
            repair: None,
        });
        let command = NewEvent::new(Actor::Driver, opened).with_key(key);
        let appended = store.command(&mut state, T0, command).await.unwrap();
        let ids = |event: &Event| {
            if let EventBody::SurgeryOpened(e) = &event.body {
                Some(format!("{} {}", e.surgery_id, e.bug_task))
            } else if let EventBody::TaskCreated(e) = &event.body {
                Some(format!("created {}", e.task_id))
            } else if let EventBody::TaskEvidenceAdded(e) = &event.body {
                Some(format!("added to {}", e.task_id))
            } else {
                None
            }
        };
        appended.events().iter().filter_map(ids).collect::<Vec<_>>()
    };

    assert_eq!(open("k1", None).await, ["S-1 T-1", "created T-1"]);
    assert_eq!(open("k2", None).await, ["S-2 T-2", "created T-2"]);
    let same = open("k3", Some(TaskId(1))).await;
    assert_eq!(same, ["S-3 T-1", "added to T-1"]);
}

const UNSETTLED: &str = "the pass did not settle in 10000 decisions: alert.raised keeps firing";

fn refused(input: &str, reason: &str) -> InputRefused {
    InputRefused {
        input: input.into(),
        reason: reason.into(),
    }
}

/// J124: the input is not applied and nothing of its pass is kept, the tick
/// before it included. The refusal has the input's actor and key.
#[tokio::test]
async fn an_input_whose_pass_does_not_settle_is_recorded_as_refused_under_its_key() {
    let db = test_db().await;
    let (store, mut state) = started(&db).await;
    let mut store = store.with_step(refusing_repos);
    let before = state.clone();

    let appended = store
        .submit(&mut state, T0, repo_add("acme/other").with_key("cmd-2"))
        .await
        .unwrap();

    let refusal = refused("repo.enrolled", UNSETTLED);
    let alert = Alert {
        kind: AlertKind::InputRefused,
        subject: Subject::Core,
        detail: format!("repo.enrolled: {UNSETTLED}"),
    };
    let recorded = vec![
        Event {
            seq: 4,
            recorded_at: T0,
            actor: Actor::Driver,
            idem_key: Some("cmd-2".into()),
            body: EventBody::InputRefused(refusal.clone()),
        },
        Event {
            seq: 5,
            recorded_at: T0,
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::AlertRaised(alert.clone()),
        },
    ];
    assert_eq!(appended, Appended::New(recorded.clone()));
    assert_eq!(
        state,
        State {
            last_seq: 5,
            refused_input: Some(refusal),
            alerts: vec![alert],
            ..before
        }
    );
    assert_eq!(store.load_events().await.unwrap()[3..], recorded);
    assert_eq!(store.load_state().await.unwrap(), state);

    let again = store
        .submit(&mut state, T0, repo_add("acme/other").with_key("cmd-2"))
        .await
        .unwrap();
    assert_eq!(again, Appended::Duplicate(recorded));
}

/// A tick that does not settle is a fault of the state and the time, not of
/// the input behind it. The store once recorded that input as refused under
/// its key: a `Result` or an operator command was gone for good, and a
/// replay after the rule was fixed was a duplicate of the refusal.
#[tokio::test]
async fn an_input_behind_a_tick_that_does_not_settle_is_not_recorded_and_is_recorded_once_it_does()
{
    let db = test_db().await;
    let (store, mut state) = started(&db).await;
    let mut store = store.with_step(refusing_ticks);
    let before = state.clone();
    let reason = "the pass did not settle in 10000 decisions: host.lost keeps firing";

    let error = store
        .submit(&mut state, T0, repo_add("acme/other").with_key("cmd-2"))
        .await
        .unwrap_err();

    assert!(matches!(error, StoreError::TickUnsettled(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        format!("the tick before the input did not settle, so the input is not recorded: {reason}")
    );
    assert_eq!(state, before);
    assert_eq!(store.find_key("cmd-2").await.unwrap(), None);
    assert_eq!(store.load_events().await.unwrap().len(), 3);

    let ticked = store.tick(&mut state, T0).await.unwrap();
    assert_eq!(
        ticked[0].body,
        EventBody::InputRefused(refused("tick.clock", reason))
    );

    let mut store = store.with_step(step);
    let appended = store
        .submit(&mut state, T0, repo_add("acme/other").with_key("cmd-2"))
        .await
        .unwrap();
    let Appended::New(recorded) = appended else {
        panic!("the input was recorded before: {appended:?}");
    };
    let types: Vec<&str> = recorded.iter().map(|e| e.body.type_name()).collect();
    assert_eq!(types, ["tick.clock", "repo.enrolled"]);
    assert_eq!(recorded[1].idem_key.as_deref(), Some("cmd-2"));
    assert_eq!(state.repos.len(), 2);
}

#[tokio::test]
async fn a_refusal_whose_own_pass_does_not_settle_fails_the_submit_and_records_nothing() {
    let db = test_db().await;
    let (store, mut state) = started(&db).await;
    let mut store = store.with_step(settling_only_ticks);
    let before = state.clone();

    let error = store
        .submit(&mut state, T0, repo_add("acme/other"))
        .await
        .unwrap_err();

    assert!(matches!(error, StoreError::Unsettled(_)), "{error:?}");
    assert_eq!(error.to_string(), UNSETTLED);
    assert_eq!(state, before);
    assert_eq!(store.load_events().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_log_loads_up_to_an_event_whatever_follows_it() {
    let db = test_db().await;
    let (mut store, _) = started(&db).await;
    let events = store.load_events().await.unwrap();
    raw(&db)
        .await
        .batch_execute(
            "insert into events (seq, type, version, payload, actor, recorded_at) \
             values (4, 'task.vanished', 1, '{}', 'core', now())",
        )
        .await
        .unwrap();

    assert_eq!(
        store.load_events().await.unwrap_err().to_string(),
        "stored event 4 does not decode: unknown event type \"task.vanished\""
    );
    let snapshot = store.snapshot().await.unwrap();
    assert_eq!(snapshot.load_events_to(3).await.unwrap(), events);
    assert_eq!(snapshot.load_events_to(2).await.unwrap(), events[..2]);
}

#[tokio::test]
async fn a_snapshot_reads_the_log_and_the_projection_as_they_stood_when_it_was_opened() {
    let db = test_db().await;
    let (mut core, mut state) = started(&db).await;
    let mut reader = db.store().await;
    let before = (core.load_events().await.unwrap(), Some((3, state.clone())));

    let snapshot = reader.snapshot().await.unwrap();
    core.submit(&mut state, T0, repo_add("acme/other"))
        .await
        .unwrap();
    let seen = (
        snapshot.load_events_to(u64::MAX).await.unwrap(),
        snapshot.load_projection().await.unwrap(),
    );

    assert_eq!(seen, before);
    drop(snapshot);
    let now = reader.snapshot().await.unwrap();
    assert_eq!(now.load_events_to(u64::MAX).await.unwrap().len(), 5);
    assert_eq!(now.load_projection().await.unwrap(), Some((5, state)));
}

/// A core that was killed while Postgres commits its last pass: the open
/// transaction stands for that pass.
#[tokio::test]
async fn a_start_waits_for_the_last_pass_of_a_killed_core_and_then_records_its_boot() {
    let db = test_db().await;
    let (_, mut next) = started(&db).await;
    let mut killed = raw(&db).await;
    let input = repo_add("acme/other");
    let decisions = step(&mut next, &input.body).unwrap();
    let tx = killed.transaction().await.unwrap();
    append(&tx, T0, &input, &decisions, &next).await.unwrap();

    let (waits, mut waited) = tokio::sync::mpsc::unbounded_channel();
    let mut store = db.store().await;
    store.on_wait(Box::new(move || waits.send(()).unwrap()));
    let start = tokio::spawn(async move {
        let state = store.load_state().await;
        (store, state)
    });
    let watcher = raw(&db).await;
    let blocked = "select count(*) from pg_locks where not granted
                 and database = (select oid from pg_database where datname = current_database())";
    while !start.is_finished()
        && watcher
            .query_one(blocked, &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
            == 0
    {
        tokio::task::yield_now().await;
    }
    tx.commit().await.unwrap();
    let (mut store, state) = start.await.unwrap();
    let mut state = state.unwrap();

    assert_eq!(state, next);
    assert_eq!(waited.try_recv(), Ok(()));
    store.submit(&mut state, T0, boot()).await.unwrap();
    assert_eq!(state.last_seq, 5);
    assert_eq!(store.load_state().await.unwrap(), state);
    drop(store);
    assert_eq!(waited.recv().await, None, "it says so once per wait");
}

#[tokio::test]
async fn a_start_on_a_store_without_the_log_fails_and_waits_for_nothing() {
    let db = test_db().await;
    let mut store = db.store().await;
    store.on_wait(Box::new(|| panic!("nothing to wait for")));
    raw(&db)
        .await
        .batch_execute("drop table events")
        .await
        .unwrap();

    let error = store.load_state().await.unwrap_err();

    assert!(matches!(error, StoreError::Postgres(_)), "{error:?}");
}

async fn refusal(url: &str) -> (bool, String) {
    let error = Store::connect(url).await.err().unwrap();
    (error.refuses_the_connection(), error.to_string())
}

#[tokio::test]
async fn one_core_holds_a_database_until_its_connection_ends() {
    let (db, other) = (test_db().await, test_db().await);
    let mut core = Store::connect_as_core(&db.url).await.unwrap();
    let client = raw(&db).await;
    let row = client
        .query_one(
            "select pid, to_char(backend_start at time zone 'UTC', 'YYYY-MM-DD HH24:MI:SS')
             from pg_locks join pg_stat_activity using (pid)
             where locktype = 'advisory' and datname = current_database()",
            &[],
        )
        .await
        .unwrap();
    let (pid, since): (i32, String) = (row.get(0), row.get(1));

    let refused = Store::connect_as_core(&db.url).await.err().unwrap();
    assert_eq!(
        (refused.to_string(), refused.refuses_the_connection()),
        (
            format!(
                "another core holds this database, with process {pid} of Postgres since {}Z. Its \
                 process in Postgres is only a connection: stop the core itself, and do not end \
                 that process",
                since.replace(' ', "T")
            ),
            false
        )
    );
    assert!(Store::connect_as_core(&other.url).await.is_ok());
    // Neither a reader nor a dump is a core.
    db.store().await.snapshot().await.unwrap();
    assert!(db.store().await.lock_for_dump().await.unwrap());

    client
        .execute("select pg_terminate_backend($1)", &[&pid])
        .await
        .unwrap();
    assert_eq!(
        core.connection_ended().await.unwrap().to_string(),
        "postgres: db error: FATAL: terminating connection due to administrator command"
    );
    assert!(core.connection_ended().await.is_none());
    core.load_events().await.unwrap_err();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while Store::connect_as_core(&db.url).await.is_err() {
        assert!(std::time::Instant::now() < deadline, "the lock is free");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// The parser quotes what it does not know, and that can be the whole URL.
#[tokio::test]
async fn a_url_that_does_not_parse_is_not_shown() {
    let urls = [
        "postgresql+asyncpg://factory:HUNTER2@localhost/factory?sslmode=disable",
        "postgresq://factory:HUNTER2@localhost/factory?sslmode=disable",
        "jdbc:postgresql://factory:HUNTER2@localhost/factory?sslmode=disable",
        " postgresql://factory:HUNTER2@localhost/factory?sslmode=disable",
        "postgresql://factory:a@b?HUNTER2=c@localhost/factory",
        "postgresql://factory:HUNTER2@localhost:port/factory",
    ];
    for url in urls {
        let error = Store::connect(url).await.err().unwrap();
        assert_eq!(
            (error.to_string().as_str(), format!("{error:?}").as_str()),
            (
                "the database URL does not parse (not shown, it can hold the password)",
                "Url"
            ),
            "{url}"
        );
        assert!(std::error::Error::source(&error).is_none());
        assert!(error.refuses_the_connection());
    }
}

#[tokio::test]
async fn a_connection_that_a_person_has_to_put_right_is_told_from_an_outage() {
    let db = test_db().await;
    let (server, name) = db.url.rsplit_once('/').unwrap();
    let (_, host) = server.rsplit_once('@').unwrap();
    let admin = raw(&db).await;
    admin
        .batch_execute(&format!(
            "create role stranger login password 'known';
             revoke connect on database {name} from public"
        ))
        .await
        .unwrap();
    let postgres = |why: &str| format!("postgres: db error: FATAL: {why}");

    assert_eq!(
        refusal(&format!("postgresql://stranger:wrong@{host}/{name}")).await,
        (
            true,
            postgres("password authentication failed for user \"stranger\"")
        )
    );
    assert_eq!(
        refusal(&format!("{server}/not_there")).await,
        (true, postgres("database \"not_there\" does not exist"))
    );
    let (refused, why) = refusal(&format!("postgresql://stranger:known@{host}/{name}")).await;
    let denied = postgres(&format!("permission denied for database \"{name}\""));
    assert!(refused && why.starts_with(&denied), "{why}");
    for url in ["postgresql:///db", "postgresql://u:p@:5432/db", "user=u"] {
        let why = "the database URL names no host".to_owned();
        assert_eq!(refusal(url).await, (true, why), "{url}");
    }

    assert_eq!(
        refusal(&format!("postgresql://stranger:@{host}/{name}")).await,
        (true, postgres("empty password returned by client"))
    );

    let waited_on = [
        (
            format!("stranger@{host}/{name}"),
            "invalid configuration: password missing",
        ),
        (
            format!("stranger:known@{host}/{name}?sslmode=require"),
            "error performing TLS handshake: server does not support TLS",
        ),
    ];
    for (url, why) in waited_on {
        let refusal = refusal(&format!("postgresql://{url}")).await;
        assert_eq!(refusal, (false, format!("postgres: {why}")));
    }
    assert_eq!(
        refusal("postgresql://u@%2Fnonexistent/db").await,
        (
            false,
            "postgres: error connecting to server: No such file or directory (os error 2)".into()
        )
    );
    // Postgres answers this one, and takes connections again by itself.
    admin
        .batch_execute("alter role stranger connection limit 0")
        .await
        .unwrap();
    admin
        .batch_execute(&format!("grant connect on database {name} to stranger"))
        .await
        .unwrap();
    assert_eq!(
        refusal(&format!("postgresql://stranger:known@{host}/{name}")).await,
        (
            false,
            postgres("too many connections for role \"stranger\"")
        )
    );
    assert!(!StoreError::Refused("a command".into()).refuses_the_connection());
}

/// The one connection that the listener takes, passed on to the test server.
async fn over_tcp(db: &TestDb) -> (String, tokio::task::JoinHandle<std::net::SocketAddr>) {
    let config: tokio_postgres::Config = db.url.parse().unwrap();
    let [tokio_postgres::config::Host::Unix(dir)] = config.get_hosts() else {
        unreachable!("a test server listens on a socket");
    };
    let socket = dir.join(".s.PGSQL.5432");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let password = std::str::from_utf8(config.get_password().unwrap()).unwrap();
    let url = format!(
        "postgresql://{}:{password}@{}/{}",
        config.get_user().unwrap(),
        listener.local_addr().unwrap(),
        db.name
    );
    let taken = tokio::spawn(async move {
        let (mut client, address) = listener.accept().await.unwrap();
        let mut server = tokio::net::UnixStream::connect(socket).await.unwrap();
        tokio::spawn(async move {
            tokio::io::copy_bidirectional(&mut client, &mut server)
                .await
                .ok();
        });
        address
    });
    (url, taken)
}

/// Else a core goes on for hours beside the one that has its lock.
#[tokio::test]
async fn the_kernel_asks_after_seconds_whether_the_other_end_of_a_core_is_there() {
    let db = test_db().await;
    let (url, taken) = over_tcp(&db).await;
    let _core = Store::connect_as_core(&url).await.unwrap();
    let port = format!(":{:04X}", taken.await.unwrap().port());

    // The timer is another one for as long as data waits for its receipt.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let due = loop {
        let sockets = std::fs::read_to_string("/proc/net/tcp").unwrap();
        let socket = sockets.lines().find_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            fields.next()?.ends_with(&port).then(|| fields.nth(3))?
        });
        if let Some(due) = socket.and_then(|timer| timer.strip_prefix("02:")) {
            break u32::from_str_radix(due, 16).unwrap();
        }
        assert!(std::time::Instant::now() < deadline, "{socket:?}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    // In hundredths of a second.
    assert!(due <= 500, "{due}");
}

#[tokio::test]
async fn a_server_that_ends_quiet_sessions_leaves_a_core_alone() {
    let db = test_db().await;
    let short = format!("alter database {} set idle_session_timeout = 200", db.name);
    raw(&db).await.batch_execute(&short).await.unwrap();
    let core = Store::connect_as_core(&db.url).await.unwrap();

    // Younger than the core, and its time is up first all the same.
    let mut quiet = db.store().await;
    assert_eq!(
        quiet.connection_ended().await.unwrap().to_string(),
        "postgres: db error: FATAL: terminating connection due to idle-session timeout"
    );

    assert_eq!(core.load_events().await.unwrap(), []);
}

/// A core folds a long log in a transaction, and says nothing to the server meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_ends_quiet_transactions_leaves_a_fold_alone() {
    let db = test_db().await;
    db.append(&[boot().body]).await;
    let name = &db.name;
    let short = format!("alter database {name} set idle_in_transaction_session_timeout = 200");
    raw(&db).await.batch_execute(&short).await.unwrap();
    let mut core = Store::connect_as_core(&db.url).await.unwrap();
    let url = db.url.clone();
    core.on_fold(Box::new(move |_| {
        // Younger than the transaction of the core, and its time is up first all the same.
        let quiet = async {
            let (quiet, connection) = tokio_postgres::connect(&url, NoTls).await.unwrap();
            let ended = tokio::spawn(connection);
            quiet.batch_execute("begin").await.unwrap();
            ended.await.unwrap().unwrap_err()
        };
        let runtime = tokio::runtime::Handle::current();
        let ended = tokio::task::block_in_place(|| runtime.block_on(quiet));
        assert_eq!(
            ended.as_db_error().unwrap().message(),
            "terminating connection due to idle-in-transaction timeout"
        );
    }));

    let forgotten = core
        .forget_projections(std::time::Duration::from_secs(10))
        .await;

    assert_eq!(forgotten.unwrap(), (vec![], 1));
}
