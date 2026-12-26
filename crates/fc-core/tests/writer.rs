//! The single writer as its sources use it: an input is recorded after a
//! tick and published before the caller is answered, an operator command is
//! recorded once per key, the periodic tick comes at the earliest due time,
//! and a store failure or a panic ends the process.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_core::writer::{WriteError, Writer, is_gap, keyed, now};
use fc_domain::model::{CoreConfig, SampleSource, UsageWindow};
use fc_domain::payload::{
    CoreBooted, HostCmdAcked, RepoEnrolled, TickClock, TickTrigger, UsageSampled,
};
use fc_domain::{
    Actor, Bp, Event, EventBody, HostId, PoolId, RepoName, State, Timestamp, Unsettled,
};
use fc_store::{Appended, NewEvent, Store};
use fc_testkit::{Cut, Lost, TestDb};
use std::process::Output;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::JoinSet;

async fn start(db: &TestDb) -> Writer {
    start_with(db, fc_domain::step).await
}

async fn start_with(db: &TestDb, step: fc_store::Step) -> Writer {
    start_booted(db, step, now()).await
}

async fn start_booted(db: &TestDb, step: fc_store::Step, booted_at: Timestamp) -> Writer {
    start_on(db.store().await.with_step(step), booted_at).await
}

async fn start_on(mut store: Store, booted_at: Timestamp) -> Writer {
    let state = store.load_state().await.unwrap();
    boot_on(store, state, booted_at).await
}

async fn boot_on(store: Store, state: State, booted_at: Timestamp) -> Writer {
    let booted = CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: booted_at,
        config: CoreConfig::default(),
        rules_version: fc_domain::RULES_VERSION,
    };
    Writer::start(store, state, booted).await.unwrap()
}

/// A writer on a log whose last tick was at `at`.
async fn start_after_a_pass_at(db: &TestDb, at: Timestamp) -> Writer {
    let mut store = db.store().await;
    let mut state = store.load_state().await.unwrap();
    store.tick(&mut state, at).await.unwrap();
    start(db).await
}

/// The events of the log after `seq`.
async fn recorded_after(db: &TestDb, seq: u64) -> Vec<Event> {
    let mut events = db.store().await.load_events().await.unwrap();
    events.retain(|e| e.seq > seq);
    events
}

fn ack(seq: u64) -> NewEvent {
    NewEvent::new(
        Actor::Core,
        EventBody::HostCmdAcked(HostCmdAcked {
            host_id: HostId("h1".into()),
            cmd_seq: seq,
            kill_of: None,
        }),
    )
}

fn enrol(repo: &str, branch: &str) -> EventBody {
    EventBody::RepoEnrolled(RepoEnrolled {
        repo: RepoName(repo.into()),
        integration_branch: branch.into(),
        installation_id: None,
        spec_paths: Vec::new(),
        own: true,
    })
}

fn millis(t: SystemTime) -> i64 {
    i64::try_from(t.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

#[test]
fn now_is_the_wall_clock_in_milliseconds() {
    let before = millis(SystemTime::now());
    let at = now();
    let after = millis(SystemTime::now());
    assert!((before..=after).contains(&at.0), "{before} {at:?} {after}");
}

#[tokio::test]
async fn an_input_is_recorded_after_a_tick_and_published_before_the_answer() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let booted_seq = writer.state().last_seq;
    let appended = writer.submit(ack(7)).await.unwrap();
    let Appended::New(recorded) = &appended else {
        panic!("a new input: {appended:?}");
    };
    let EventBody::TickClock(TickClock {
        tick_no, trigger, ..
    }) = recorded[0].body
    else {
        panic!("a tick first: {recorded:?}");
    };
    assert_eq!(
        (
            tick_no,
            trigger,
            &recorded[1].body,
            recorded.len(),
            recorded[1].seq
        ),
        (1, TickTrigger::Input, &ack(7).body, 2, booted_seq + 2)
    );
    assert_eq!(writer.state().last_seq, booted_seq + 2);
    assert_eq!(writer.watch().borrow().last_seq, booted_seq + 2);
    assert_eq!(recorded_after(&db, booted_seq).await, *recorded);
}

#[tokio::test]
async fn a_command_is_recorded_once_per_key_and_only_when_admitted() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let booted_seq = writer.state().last_seq;
    let first = writer
        .command(
            "op/k1".into(),
            Actor::User,
            Box::new(|_| Ok(enrol("acme/widgets", "main"))),
        )
        .await
        .unwrap();
    let Appended::New(recorded) = &first else {
        panic!("a new command: {first:?}");
    };
    let mut state = writer.watch();
    assert_eq!(state.borrow_and_update().last_seq, booted_seq + 2);
    let input = keyed(&first, "op/k1").unwrap();
    assert_eq!(
        (&input.actor, &input.body, keyed(&first, "op/k2")),
        (&Actor::User, &enrol("acme/widgets", "main"), None)
    );

    let again = writer
        .command(
            "op/k1".into(),
            Actor::User,
            Box::new(|_| panic!("a recorded key is not built again")),
        )
        .await
        .unwrap();
    assert_eq!(again, Appended::Duplicate(recorded[1..].to_vec()));

    let refused = writer
        .command(
            "op/k2".into(),
            Actor::User,
            Box::new(|_| Err("the build refused".into())),
        )
        .await;
    assert!(
        matches!(&refused, Err(WriteError::Refused(why)) if why == "the build refused"),
        "{refused:?}"
    );
    let not_admitted = writer
        .command(
            "op/k3".into(),
            Actor::User,
            Box::new(|_| Ok(enrol("acme/gadgets", ""))),
        )
        .await;
    assert_eq!(
        not_admitted.unwrap_err().to_string(),
        "an integration branch is required: no branch name is assumed"
    );
    // Neither the duplicate nor the refusals published anything.
    assert!(!state.has_changed().unwrap());
    assert_eq!(writer.state().repos.len(), 1);
    assert_eq!(recorded_after(&db, booted_seq).await, *recorded);
}

/// The end of a STOP counts from the time at which its command is built.
#[tokio::test]
async fn a_command_is_recorded_no_earlier_than_it_was_built() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let (tell, built_at) = tokio::sync::oneshot::channel();
    let build = Box::new(move |_: &State| {
        let begun = now();
        while now().0 < begun.0 + 5 {
            std::hint::spin_loop();
        }
        tell.send(now()).ok();
        Ok(enrol("acme/widgets", "main"))
    });

    let command = writer.command("op/k1".into(), Actor::User, build).await;

    let recorded_at = keyed(&command.unwrap(), "op/k1").unwrap().recorded_at;
    let built_at = built_at.await.unwrap();
    assert!(recorded_at >= built_at, "{recorded_at:?} {built_at:?}");
}

#[tokio::test]
async fn the_last_key_number_is_the_highest_number_under_a_prefix() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    for key in ["h1/b1/3", "h1/b1/12", "h1/b1/x", "h1/b2/40"] {
        writer.submit(ack(1).with_key(key)).await.unwrap();
    }
    assert_eq!(
        (
            writer.last_key_number("h1/b1/".into()).await.unwrap(),
            writer.last_key_number("h2/".into()).await.unwrap()
        ),
        (12, 0)
    );
}

/// Waits on the paused clock for the next state, which a tick makes, and
/// returns that tick with the time it took.
async fn next_tick(db: &TestDb, writer: &Writer) -> (Duration, TickClock) {
    let mut state = writer.watch();
    let before = state.borrow_and_update().last_seq;
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    state.changed().await.unwrap();
    let waited = start.elapsed();
    // The clock would jump while the read below waits for Postgres.
    tokio::time::resume();
    let tick = recorded_after(db, before).await.into_iter().find_map(|e| {
        if let EventBody::TickClock(tick) = e.body {
            Some(tick)
        } else {
            None
        }
    });
    (waited, tick.unwrap())
}

/// Moves the clock of the writer's timer, and not the wall clock.
async fn advance(secs: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(secs)).await;
    tokio::time::resume();
}

/// The writer began its wait a little before the test paused the clock, so the
/// wait it chose is what the paused clock measures plus some of the test's real
/// time.
#[tokio::test]
async fn with_nothing_due_the_periodic_tick_comes_after_tick_s() {
    let db = fc_testkit::test_db().await;
    let (since, started_at) = (std::time::Instant::now(), now());
    let writer = start(&db).await;
    let ticks = writer.state().tick_no;
    let (waited, tick) = next_tick(&db, &writer).await;
    assert!(
        waited + since.elapsed() >= Duration::from_secs(15)
            && waited <= Duration::from_millis(15_010),
        "{waited:?}"
    );
    assert_eq!(
        (tick.tick_no, tick.trigger),
        (ticks + 1, TickTrigger::Periodic)
    );
    assert!((started_at..=now()).contains(&tick.now), "{tick:?}");
}

#[tokio::test]
async fn the_backstop_counts_again_from_an_input_a_command_and_a_tick() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    // The writer has begun its first wait once it has answered this one.
    refused_command(&writer).await;

    advance(10).await;
    let input_at = std::time::Instant::now();
    writer.submit(ack(7)).await.unwrap();
    let (waited, _) = next_tick(&db, &writer).await;
    let after_input = waited + input_at.elapsed();

    advance(10).await;
    let command_at = std::time::Instant::now();
    let build = Box::new(|_: &State| Ok(enrol("acme/widgets", "main")));
    let command = writer.command("op/k1".into(), Actor::User, build);
    command.await.unwrap();
    let before_tick = std::time::Instant::now();
    let (waited, _) = next_tick(&db, &writer).await;
    let after_command = waited + command_at.elapsed();

    let (waited, _) = next_tick(&db, &writer).await;
    let after_tick = waited + before_tick.elapsed();

    let waits = [after_input, after_command, after_tick];
    assert!(
        waits.iter().all(|wait| *wait >= Duration::from_secs(15)),
        "{waits:?}"
    );
}

/// The last pass is then an hour ahead of the clock, and the backstop is not.
#[tokio::test]
async fn after_a_clock_that_went_back_the_periodic_tick_comes_after_tick_s() {
    let db = fc_testkit::test_db().await;
    let ahead = Timestamp(now().0 + 3_600_000);
    let since = std::time::Instant::now();
    let writer = start_after_a_pass_at(&db, ahead).await;

    let (waited, tick) = next_tick(&db, &writer).await;

    assert!(
        waited + since.elapsed() >= Duration::from_secs(15)
            && waited <= Duration::from_millis(15_010),
        "{waited:?}"
    );
    assert!(tick.now < ahead, "{tick:?}");
    assert_eq!(writer.state().now, ahead);
}

#[tokio::test]
async fn the_periodic_tick_comes_at_the_earliest_due_time() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let since = std::time::Instant::now();
    let resets_at = Timestamp(now().0 + 10_000);
    writer.submit(usage(resets_at)).await.unwrap();
    let (waited, tick) = next_tick(&db, &writer).await;
    assert_eq!(tick.trigger, TickTrigger::Periodic);
    assert!(
        waited + since.elapsed() >= Duration::from_secs(10)
            && waited <= Duration::from_millis(10_010),
        "{waited:?}"
    );
}

fn usage(resets_at: Timestamp) -> NewEvent {
    NewEvent::new(
        Actor::Core,
        EventBody::UsageSampled(UsageSampled {
            host_id: HostId("h1".into()),
            pool: PoolId("sub".into()),
            source: SampleSource::Probe,
            five_h: UsageWindow {
                used: Bp(100),
                resets_at: Some(resets_at),
            },
            seven_d: UsageWindow {
                used: Bp(100),
                resets_at: None,
            },
            sampled_at: now(),
        }),
    )
}

/// Sends a command that is refused, and returns the time at which the writer
/// built it with the state that it had then.
async fn refused_command(writer: &Writer) -> (Timestamp, State) {
    let (seen, by_the_writer) = tokio::sync::oneshot::channel();
    let build = Box::new(move |state: &State| {
        seen.send((now(), state.clone())).ok();
        Err("refused".into())
    });
    let answer = writer.command("op/k1".into(), Actor::User, build).await;
    assert!(
        matches!(&answer, Err(WriteError::Refused(why)) if why == "refused"),
        "{answer:?}"
    );
    by_the_writer.await.unwrap()
}

/// A refused command brings no tick of its own. The bound is a number of
/// commands and not a time, so it is the same on a busy machine: the due time
/// can pass while the writer is on its way to one command, and not to two.
#[tokio::test]
async fn refused_commands_without_a_pause_do_not_hold_back_a_tick_that_is_due() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let due = Timestamp(now().0 + 500);
    writer.submit(usage(due)).await.unwrap();
    let late = Arc::new(AtomicUsize::new(0));

    // With several clients a request waits at every turn of the writer.
    let mut clients = JoinSet::new();
    for _ in 0..8 {
        let (writer, late) = (writer.clone(), late.clone());
        clients.spawn(async move {
            loop {
                let (built_at, state) = refused_command(&writer).await;
                if state.now >= due {
                    return;
                }
                if built_at >= due {
                    let late = late.fetch_add(1, Ordering::Relaxed) + 1;
                    assert!(late <= 1, "{late} commands went before the tick");
                }
            }
        });
    }
    while let Some(client) = clients.join_next().await {
        client.unwrap();
    }

    fc_testkit::assert_replays(&mut db.store().await).await;
}

/// J87: the backstop counts from the last pass, and a refused command makes
/// none. That holds too after a clock that went back an hour.
#[tokio::test]
async fn refused_commands_do_not_put_off_the_backstop() {
    for ahead in [0, 3_600_000] {
        let db = fc_testkit::test_db().await;
        let writer = start_after_a_pass_at(&db, Timestamp(now().0 + ahead)).await;

        let (_, first) = refused_command(&writer).await;
        let mut last = first.clone();
        for _ in 0..4 {
            advance(5).await;
            last = refused_command(&writer).await.1;
        }

        assert!(
            last.tick_no > first.tick_no,
            "no tick in 20 s, with the last pass {ahead} ms ahead"
        );
    }
}

/// A periodic tick that ends after the next due time has passed.
fn slower_than_its_interval(
    state: &mut State,
    input: &EventBody,
) -> Result<Vec<EventBody>, Unsettled> {
    let decisions = fc_domain::step(state, input)?;
    if let EventBody::TickClock(TickClock {
        trigger: TickTrigger::Periodic,
        ..
    }) = input
    {
        let next = Timestamp(state.now.0 + 1);
        let pool = state.pools.get_mut(&PoolId("sub".into())).unwrap();
        pool.last_sample.as_mut().unwrap().five_h.resets_at = Some(next);
        while now() <= next {
            std::hint::spin_loop();
        }
    }
    Ok(decisions)
}

#[tokio::test]
async fn a_request_waits_for_one_tick_when_a_tick_is_always_due() {
    let db = fc_testkit::test_db().await;
    let writer = start_with(&db, slower_than_its_interval).await;
    writer
        .submit(usage(Timestamp(now().0 + 200)))
        .await
        .unwrap();
    let mut state = writer.watch();
    state.wait_for(|s| s.tick_no >= 5).await.unwrap();

    for _ in 0..5 {
        let before = writer.state().tick_no;
        let command = tokio::time::timeout(Duration::from_secs(30), refused_command(&writer));
        let (_, state) = command.await.expect("the ticks starve the inbox");
        // One tick may be under way as the request comes in.
        assert!(
            (before..=before + 1).contains(&state.tick_no),
            "{before} {}",
            state.tick_no
        );
    }
}

fn refusing_periodic_ticks(
    state: &mut State,
    input: &EventBody,
) -> Result<Vec<EventBody>, Unsettled> {
    let refused = matches!(
        input,
        EventBody::TickClock(TickClock {
            trigger: TickTrigger::Periodic,
            ..
        }) | EventBody::RepoEnrolled(_)
    );
    if refused {
        return Err(Unsettled {
            firing: "host.lost",
        });
    }
    fc_domain::step(state, input)
}

fn types(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(|e| e.body.type_name()).collect()
}

fn refusals(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e.body, EventBody::InputRefused(_)))
        .count()
}

/// J124: the due time that asked for the refused tick still stands, and the
/// writer does not answer it with tick after tick.
#[tokio::test]
async fn a_refused_tick_is_not_tried_again_before_tick_s() {
    let db = fc_testkit::test_db().await;
    let writer = start_with(&db, refusing_periodic_ticks).await;
    writer
        .submit(usage(Timestamp(now().0 + 200)))
        .await
        .unwrap();
    let mut state = writer.watch();
    state.wait_for(|s| s.refused_input.is_some()).await.unwrap();

    // Long enough for hundreds of ticks if each refusal asked for the next.
    tokio::time::sleep(Duration::from_millis(600)).await;

    let recorded = db.store().await.load_events().await.unwrap();
    assert_eq!(refusals(&recorded), 1, "{:?}", types(&recorded));
    assert_eq!(writer.state().tick_no, 1);
}

#[tokio::test]
async fn a_command_whose_pass_does_not_settle_is_answered_as_refused_on_every_try() {
    let db = fc_testkit::test_db().await;
    let writer = start_with(&db, refusing_periodic_ticks).await;
    let booted_seq = writer.state().last_seq;
    let reason = "the pass did not settle in 10000 decisions: host.lost keeps firing";

    let first = writer
        .command(
            "op/k1".into(),
            Actor::User,
            Box::new(|_| Ok(enrol("acme/widgets", "main"))),
        )
        .await;
    let again = writer
        .command(
            "op/k1".into(),
            Actor::User,
            Box::new(|_| panic!("a recorded key is not built again")),
        )
        .await;

    for answer in [first, again] {
        assert!(
            matches!(&answer, Err(WriteError::Refused(why)) if why == reason),
            "{answer:?}"
        );
    }
    assert_eq!(
        types(&recorded_after(&db, booted_seq).await),
        ["input.refused", "alert.raised"]
    );
    let state = writer.state();
    assert_eq!((state.repos.len(), state.alerts.len()), (0, 1));
}

#[tokio::test]
async fn the_writer_stops_when_its_last_handle_is_dropped() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let mut state = writer.watch();
    drop(writer);
    assert!(state.changed().await.is_err());
}

/// Runs `test` of this binary in a child process and returns its output, or
/// `None` in that child, which then runs the case.
fn in_child(test: &str) -> Option<Output> {
    const CHILD: &str = "FC_WRITER_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return None;
    }
    Some(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap(),
    )
}

fn assert_ended(out: &Output, diagnostic: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.code() == Some(70) && stderr.contains(diagnostic),
        "{:?}\n{stderr}",
        out.status
    );
}

#[tokio::test]
async fn a_store_failure_ends_the_process() {
    if let Some(out) = in_child("a_store_failure_ends_the_process") {
        assert_ended(&out, "factory-core: the event store failed, stopping: ");
        return;
    }
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let (base, _) = db.url.rsplit_once('/').unwrap();
    let (admin, connection) =
        tokio_postgres::connect(&format!("{base}/postgres"), tokio_postgres::NoTls)
            .await
            .unwrap();
    tokio::spawn(connection);
    admin
        .batch_execute(&format!("drop database {} with (force)", db.name))
        .await
        .unwrap();
    writer.submit(ack(1)).await.ok();
    panic!("the writer answered after its store failed");
}

/// The effect runner and the poller are supervised like the writer: a core
/// without one of them would run on, opening no PR or reading no GitHub.
#[tokio::test]
async fn a_supervised_task_that_panics_ends_the_process() {
    if let Some(out) = in_child("a_supervised_task_that_panics_ends_the_process") {
        assert_ended(&out, "factory-core: the poller stopped, stopping: ");
        return;
    }
    fc_core::supervise(
        "the poller",
        tokio::spawn(async { panic!("the poll panicked") }),
    );
    // The monitor ends the process as soon as it runs; the bound only keeps
    // a monitor that failed to end it from hanging the parent.
    tokio::time::sleep(Duration::from_secs(30)).await;
    panic!("the process outlived its poller");
}

#[tokio::test]
async fn a_supervised_task_that_returns_leaves_the_process_running() {
    let task = tokio::spawn(async {});
    let done = task.abort_handle();

    fc_core::supervise("the poller", task);

    while !done.is_finished() {
        tokio::task::yield_now().await;
    }
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn a_duplicate_input_is_answered_and_not_published_again() {
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    let first = writer.submit(ack(7).with_key("h1/b1/1")).await.unwrap();
    let mut state = writer.watch();
    state.borrow_and_update();

    let again = writer.submit(ack(7).with_key("h1/b1/1")).await.unwrap();

    assert_eq!(again, Appended::Duplicate(first.events()[1..].to_vec()));
    assert!(!state.has_changed().unwrap());
}

#[tokio::test]
async fn a_writer_that_panics_ends_the_process() {
    if let Some(out) = in_child("a_writer_that_panics_ends_the_process") {
        assert_ended(&out, "factory-core: the writer stopped, stopping: ");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("the build panicked"),
            "{out:?}"
        );
        return;
    }
    let db = fc_testkit::test_db().await;
    let writer = start(&db).await;
    writer
        .command(
            "op/k1".into(),
            Actor::User,
            Box::new(|_| panic!("the build panicked")),
        )
        .await
        .ok();
    // The monitor ends the process as soon as it runs; the bound only keeps
    // a writer that failed to end it from hanging the parent.
    tokio::time::sleep(Duration::from_secs(30)).await;
    panic!("the process outlived its writer");
}

fn refusing_every_tick(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    if matches!(input, EventBody::TickClock(_)) {
        return Err(Unsettled {
            firing: "host.lost",
        });
    }
    fc_domain::step(state, input)
}

/// J131: the writer once answered such an input as recorded, with an
/// `input.refused` under its key, and the daemon's message was acked away.
#[tokio::test]
async fn an_input_behind_a_tick_that_does_not_settle_ends_the_process() {
    if let Some(out) = in_child("an_input_behind_a_tick_that_does_not_settle_ends_the_process") {
        assert_ended(
            &out,
            "factory-core: the event store failed, stopping: the tick before the input did not \
             settle, so the input is not recorded: the pass did not settle in 10000 decisions: \
             host.lost keeps firing",
        );
        return;
    }
    let db = fc_testkit::test_db().await;
    let writer = start_with(&db, refusing_every_tick).await;
    writer.submit(ack(1).with_key("h1/boot-1/1")).await.ok();
    panic!("the writer answered an input whose tick did not settle");
}

/// The writer watches its connection, and this one looks whole: only the answer
/// does not come. The limit is short here, and long enough for the first pass.
async fn a_call_without_an_answer(call: &str) {
    const URL: &str = "FC_WRITER_TEST_UNSEEN_URL";
    let test = std::thread::current().name().unwrap().to_owned();
    let is_boot = call == "core.booted";
    let secs = if is_boot { 1 } else { 10 };
    if let Ok(url) = std::env::var(URL) {
        let cut = Cut::new(&url, u32::MAX, Lost::Unseen);
        let mut store = Store::connect_as_core(&cut.url).await.unwrap();
        store.migrate().await.unwrap();
        let state = store.load_state().await.unwrap();
        let store = store.with_answer_within(Duration::from_secs(secs));
        if is_boot {
            cut.at_the_next();
        }
        let writer = boot_on(store, state, now()).await;
        cut.at_the_next();
        // The tick is due at once.
        tokio::time::pause();
        // After a tick that is recorded, the process ends well.
        writer.watch().changed().await.unwrap();
        return;
    }
    let db = fc_testkit::test_db().await;
    let out = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([&test, "--exact", "--nocapture"])
        .env(URL, &db.url)
        .output()
        .await
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        (out.status.code(), stderr.into_owned()),
        (
            Some(70),
            format!(
                "factory-core: the event store failed, stopping: no answer from Postgres to {call} \
                 in {secs} s\n"
            )
        )
    );
}

#[tokio::test]
async fn a_tick_that_postgres_never_answers_ends_the_process() {
    a_call_without_an_answer("tick.clock").await;
}

#[tokio::test]
async fn a_boot_that_postgres_never_answers_ends_the_process_as_a_tick_does() {
    a_call_without_an_answer("core.booted").await;
}

#[test]
fn a_gap_is_longer_than_2_min_and_a_clock_that_goes_back_is_none() {
    let last = Timestamp(1_000_000);
    let gaps = [0, 1_000_000, 1_120_000, 1_120_001].map(|at| is_gap(last, Timestamp(at)));
    assert_eq!(gaps, [false, false, false, true]);
}

/// Runs `use_it` on a writer that has stood still for 3 min since its boot, in
/// a child process. The process ends, and the log holds the boot alone.
async fn assert_a_gap_ends(test: &str, use_it: impl AsyncFnOnce(Writer)) {
    const URL: &str = "FC_WRITER_TEST_DB";
    if let Ok(url) = std::env::var(URL) {
        let name = String::new();
        let booted_at = Timestamp(now().0 - 180_000);
        let writer = start_booted(&TestDb { name, url }, fc_domain::step, booted_at).await;
        use_it(writer).await;
        return;
    }
    let db = fc_testkit::test_db().await;
    let out = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture"])
        .env(URL, &db.url)
        .output()
        .await
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let gap = stderr.lines().find_map(|line| {
        line.strip_prefix("factory-core: no pass for ")?
            .strip_suffix(" s, so the machine slept or the clock moved, stopping")
    });
    // The child has a minute for its start.
    let gap: Option<u32> = gap.map(|secs| secs.parse().unwrap());
    assert!(
        out.status.code() == Some(70) && gap.is_some_and(|gap| (180..240).contains(&gap)),
        "{:?}
{stderr}",
        out.status
    );
    let events = db.store().await.load_events().await.unwrap();
    assert_eq!(types(&events), ["core.booted"]);
}

#[tokio::test]
async fn an_input_after_a_clock_gap_ends_the_process_and_is_not_recorded() {
    let test = "an_input_after_a_clock_gap_ends_the_process_and_is_not_recorded";
    assert_a_gap_ends(test, async |writer| {
        writer.submit(ack(1)).await.ok();
    })
    .await;
}

#[tokio::test]
async fn a_command_after_a_clock_gap_ends_the_process_and_is_not_recorded() {
    let test = "a_command_after_a_clock_gap_ends_the_process_and_is_not_recorded";
    assert_a_gap_ends(test, async |writer| {
        let build = Box::new(|_: &State| Ok(enrol("acme/widgets", "main")));
        let command = writer.command("op/k1".into(), Actor::User, build);
        command.await.ok();
    })
    .await;
}

#[tokio::test]
async fn a_tick_after_a_clock_gap_ends_the_process_and_is_not_recorded() {
    let test = "a_tick_after_a_clock_gap_ends_the_process_and_is_not_recorded";
    assert_a_gap_ends(test, async |writer| {
        // The writer begins its wait before the clock of its timer moves.
        tokio::task::yield_now().await;
        advance(16).await;
        writer.watch().changed().await.ok();
    })
    .await;
}

/// The boot is the restart that the rule asks for. Measured from the last tick,
/// every boot after an outage would end at its first tick.
#[tokio::test]
async fn an_outage_before_the_boot_is_no_clock_gap() {
    let db = fc_testkit::test_db().await;
    let writer = start_after_a_pass_at(&db, Timestamp(now().0 - 600_000)).await;
    let booted_seq = writer.state().last_seq;

    let (_, tick) = next_tick(&db, &writer).await;

    assert_eq!((tick.tick_no, tick.trigger), (2, TickTrigger::Periodic));
    assert_eq!(
        types(&recorded_after(&db, booted_seq).await),
        ["tick.clock"]
    );
}

/// Measured from the boot alone, a core would end after 2 min of work. `pass` is
/// the only one in those 2 min: the submit after it would end this process.
async fn assert_the_gap_starts_again(pass: impl AsyncFnOnce(&TestDb, &Writer)) {
    let db = fc_testkit::test_db().await;
    let booted_at = Timestamp(now().0 - 110_000);
    let writer = start_booted(&db, fc_domain::step, booted_at).await;
    pass(&db, &writer).await;
    while !is_gap(booted_at, now()) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let appended = writer.submit(ack(2)).await.unwrap();

    assert_eq!(types(appended.events()), ["tick.clock", "host.cmd_acked"]);
}

#[tokio::test]
async fn an_input_starts_the_gap_again() {
    assert_the_gap_starts_again(async |_, writer| {
        writer.submit(ack(1)).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_command_starts_the_gap_again() {
    assert_the_gap_starts_again(async |_, writer| {
        let build = Box::new(|_: &State| Ok(enrol("acme/widgets", "main")));
        let command = writer.command("op/k1".into(), Actor::User, build);
        command.await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_tick_starts_the_gap_again() {
    assert_the_gap_starts_again(async |db, writer| {
        next_tick(db, writer).await;
    })
    .await;
}
