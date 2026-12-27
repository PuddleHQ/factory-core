//! The commands on a decision as the `core` CLI calls them (flow 2 §8): the
//! token decides who gives the command, and a key is used once.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

#[expect(dead_code, reason = "each test binary uses part of this shared module")]
#[path = "../../fc-domain/tests/common/decisions.rs"]
mod events;

use events::*;
use fc_core::config::{OperatorActor, OperatorToken, token_hash};
use fc_core::operator::OperatorService;
use fc_core::writer::{Writer, now};
use fc_domain::decision::{Decision, DecisionState, Grade, Person, Rating, RulingSource, Whose};
use fc_domain::model::{CoreConfig, Footprint, Priority, TaskKind, TaskSource};
use fc_domain::payload::{
    Agreement, CoreBooted, DecisionDeferred, DecisionSteered, DecisionWithdrawn, TaskCreated,
    TickTrigger,
};
use fc_domain::{Actor, AttemptRef, DecisionId, Event, EventBody, JobId, State, TaskId, Unsettled};
use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::Operator;
use fc_store::Step;
use fc_testkit::TestDb;
use std::cell::Cell;
use std::collections::BTreeSet;
use tonic::{Code, Request, Status};

const REPO: &str = "acme/widgets";
const USER: &str = "fco_user";
const DRIVER: &str = "fco_driver";

fn at(job: u64, attempt: u32) -> AttemptRef {
    AttemptRef {
        job_id: JobId(job),
        attempt,
    }
}

struct Core {
    db: TestDb,
    writer: Writer,
    service: OperatorService,
}

fn request<T>(token: &str, message: T) -> Request<T> {
    let mut request = Request::new(message);
    let bearer = format!("Bearer {token}").parse().unwrap();
    request.metadata_mut().insert("authorization", bearer);
    request
}

fn refusal<T: std::fmt::Debug>(result: Result<T, Status>) -> (Code, String) {
    let status = result.unwrap_err();
    (status.code(), status.message().to_owned())
}

/// An answer to D-1 as a person types it.
fn answer(key: &str, draft_no: u32, option: &str) -> pb::DecisionAnswerRequest {
    pb::DecisionAnswerRequest {
        idempotency_key: key.into(),
        decision_id: "D-1".into(),
        draft_no,
        option_id: option.into(),
        note: String::new(),
    }
}

fn withdraw(key: &str) -> pb::DecisionWithdrawRequest {
    pb::DecisionWithdrawRequest {
        idempotency_key: key.into(),
        decision_id: "D-1".into(),
        reason: "no longer asked".into(),
    }
}

fn mark(key: &str, reason: &str) -> pb::DecisionMarkRequest {
    pb::DecisionMarkRequest {
        idempotency_key: key.into(),
        decision_id: "D-1".into(),
        reason: reason.into(),
    }
}

fn step_with_defaults(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    fc_domain::step_with(state, input, true)
}

/// The two marks, which take the same request.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    Fundamental,
    Irreversible,
}

impl Core {
    /// A core whose log holds `log`.
    /// The default gate is open, whatever `DEFAULTS_APPLY` says.
    async fn on(log: &[EventBody]) -> Self {
        Self::with(log, step_with_defaults).await
    }

    async fn with(log: &[EventBody], step: Step) -> Self {
        let db = fc_testkit::test_db().await;
        db.append(log).await;
        let mut store = db.store().await.with_step(step);
        let state = store.load_state().await.unwrap();
        let booted = CoreBooted {
            core_version: "0.1.0".into(),
            boot_id: "boot-1".into(),
            at: now(),
            rules_version: fc_domain::RULES_VERSION,
            config: CoreConfig { tiers: [].into() },
        };
        let writer = Writer::start(store, state, booted).await.unwrap();
        let tokens = [(OperatorActor::User, USER), (OperatorActor::Driver, DRIVER)];
        let tokens = tokens.map(|(actor, token)| OperatorToken {
            actor,
            hash: token_hash(token),
        });
        let service = OperatorService::new(writer.clone(), tokens.into(), true, None);
        Self {
            db,
            writer,
            service,
        }
    }

    async fn answer(
        &self,
        token: &str,
        message: pb::DecisionAnswerRequest,
    ) -> Result<pb::DecisionAnswerReply, Status> {
        let reply = self.service.decision_answer(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn withdraw(
        &self,
        token: &str,
        message: pb::DecisionWithdrawRequest,
    ) -> Result<pb::DecisionWithdrawReply, Status> {
        let reply = self
            .service
            .decision_withdraw(request(token, message))
            .await;
        reply.map(tonic::Response::into_inner)
    }

    async fn mark(
        &self,
        token: &str,
        of: Of,
        message: pb::DecisionMarkRequest,
    ) -> Result<pb::DecisionMarkReply, Status> {
        let request = request(token, message);
        let reply = match of {
            Of::Fundamental => self.service.decision_mark_fundamental(request).await,
            Of::Irreversible => self.service.decision_mark_irreversible(request).await,
        };
        reply.map(tonic::Response::into_inner)
    }

    async fn redraft(
        &self,
        token: &str,
        key: &str,
        id: &str,
    ) -> Result<pb::DecisionRedraftReply, Status> {
        let message = pb::DecisionRedraftRequest {
            idempotency_key: key.into(),
            decision_id: id.into(),
        };
        let reply = self.service.decision_redraft(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn log(&self) -> Vec<Event> {
        self.db.store().await.load_events().await.unwrap()
    }

    async fn event(&self, seq: u64) -> Event {
        let mut log = self.log().await.into_iter();
        log.find(|event| event.seq == seq).unwrap()
    }

    fn last_seq(&self) -> u64 {
        self.writer.state().last_seq
    }
}

/// D-1 with a draft that offers A and B. It waits for the driver.
fn open() -> Vec<EventBody> {
    let mut log = vec![raised("D-1")];
    log.extend(left_open(1, "D-1"));
    log
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "x", Person::Driver))
}

fn key_is_taken(seq: u64) -> (Code, String) {
    (
        Code::FailedPrecondition,
        format!(
            "this request did nothing: the key was first used by event {seq}, with another \
             command or other arguments. Use a new key"
        ),
    )
}

#[tokio::test]
async fn an_answer_is_recorded_once_with_the_person_of_its_token() {
    for (token, person, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        let core = Core::on(&open()).await;
        let with_note = pb::DecisionAnswerRequest {
            note: "keep it small".into(),
            ..answer("k1", 1, "B")
        };

        let first = core.answer(token, with_note.clone()).await.unwrap();
        let again = core.answer(token, with_note).await.unwrap();

        let recorded = core.event(first.event_seq).await;
        assert_eq!(recorded.actor, actor);
        assert_eq!(recorded.idem_key.as_deref(), Some("op/k1"));
        assert_eq!(recorded.body, answered("D-1", 1, "B", person));
        let reply = |duplicate| pb::DecisionAnswerReply {
            event_seq: recorded.seq,
            duplicate,
            option: "\"a title\"".into(),
            goes_on: String::new(),
        };
        assert_eq!([first, again], [reply(false), reply(true)]);
        let state = core.writer.state();
        let ruling = state.decisions[&DecisionId::from("D-1")].in_force();
        let by = person;
        let note = Some(words("keep it small"));
        let source = RulingSource::Answer { by, note };
        assert_eq!(ruling.unwrap().source, source);
    }
}

/// The names of what the log holds after event `seq`.
async fn recorded_after(core: &Core, seq: u64) -> Vec<&'static str> {
    let log = core.log().await;
    let after = log.iter().filter(|event| event.seq > seq);
    after.map(|event| event.body.type_name()).collect()
}

/// Flow 2 §6. The CLI sends the same key again when it got no reply.
#[tokio::test]
async fn an_answer_makes_the_tasks_of_its_option_once() {
    let rows = [entry_row("r1", &[]), entry_row("r2", &["r1"])];
    let options = [option("A", "fundamental"), option_with_rows("B", &rows)];
    let core = Core::on(&[raised("D-1"), drafted("D-1", 1, &options)]).await;
    let before = core.last_seq();

    let first = core.answer(USER, answer("k1", 1, "B")).await.unwrap();
    let made = recorded_after(&core, before).await;
    let after = core.last_seq();
    let again = core.answer(USER, answer("k1", 1, "B")).await.unwrap();
    let (_, closed) = refusal(core.answer(USER, answer("k2", 1, "B")).await);

    let decided = [
        "tick.clock",
        "decision.answered",
        "task.created",
        "task.created",
        "decision.carried",
    ];
    assert_eq!(made[..5], decided);
    assert_eq!((first.duplicate, again.duplicate), (false, true));
    assert!(closed.starts_with("D-1 is closed: "), "{closed}");
    assert_eq!(core.last_seq(), after);
    let state = core.writer.state();
    let titles: Vec<&str> = state.tasks.values().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["build r1", "build r2"]);
}

/// The boot carries the default that the log holds, and the answer keeps it.
#[tokio::test]
async fn an_answer_that_keeps_a_default_makes_no_task() {
    let options = [
        option_with_rows("A", &[entry_row("r1", &[])]),
        option("B", "easy"),
    ];
    let log = [
        raised("D-1"),
        drafted("D-1", 1, &options),
        defaulted("D-1", 1, "A"),
    ];
    let core = Core::on(&log).await;
    let before = core.last_seq();
    let with_default = core.writer.state().tasks.len();

    core.answer(DRIVER, answer("k1", 1, "A")).await.unwrap();

    let made = recorded_after(&core, before).await;
    assert_eq!(made[..2], ["tick.clock", "decision.answered"]);
    assert!(!made.contains(&"task.created"), "{made:?}");
    assert!(!made.contains(&"decision.carried"), "{made:?}");
    assert_eq!((with_default, core.writer.state().tasks.len()), (1, 1));
}

#[tokio::test]
async fn a_withdrawal_is_recorded_once_with_the_person_of_its_token() {
    for (token, by, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        let core = Core::on(&open()).await;

        let first = core.withdraw(token, withdraw("k1")).await.unwrap();
        let again = core.withdraw(token, withdraw("k1")).await.unwrap();

        let recorded = core.log().await.pop().unwrap();
        assert_eq!(recorded.actor, actor);
        assert_eq!(
            recorded.body,
            EventBody::DecisionWithdrawn(DecisionWithdrawn {
                decision_id: "D-1".into(),
                reason: words("no longer asked"),
                by,
            })
        );
        let reply = |duplicate| pb::DecisionWithdrawReply {
            event_seq: recorded.seq,
            duplicate,
            goes_on: String::new(),
        };
        assert_eq!([first, again], [reply(false), reply(true)]);
    }
}

/// Flow 2 §10: a key gives its first answer to the one who used it, for the same
/// command. Nobody gets the answer of another person with it.
#[tokio::test]
async fn a_key_that_was_used_gives_nobody_another_answer() {
    let log = [open(), vec![fundamental("D-1")]].concat();
    let core = Core::on(&log).await;
    let seq = core.answer(USER, answer("k1", 1, "A")).await.unwrap();
    let seq = seq.event_seq;
    let after = core.last_seq();

    let refused = [
        refusal(core.answer(DRIVER, answer("k1", 1, "A")).await),
        refusal(core.answer(USER, answer("k1", 1, "B")).await),
        refusal(core.answer(USER, answer("k1", 2, "A")).await),
        refusal(
            core.answer(
                USER,
                pb::DecisionAnswerRequest {
                    note: "x".into(),
                    ..answer("k1", 1, "A")
                },
            )
            .await,
        ),
        refusal(core.withdraw(USER, withdraw("k1")).await),
        refusal(core.withdraw(DRIVER, withdraw("k1")).await),
    ];

    assert_eq!(refused, [(); 6].map(|()| key_is_taken(seq)));
    let (status, second) = refusal(core.answer(USER, answer("k2", 1, "A")).await);
    assert_eq!(status, Code::FailedPrecondition);
    assert!(second.starts_with("D-1 is closed: "), "{second}");
    assert_eq!(core.last_seq(), after);
}

/// A refused command records nothing, so its key is still free.
#[tokio::test]
async fn the_driver_answers_and_withdraws_nothing_of_the_user() {
    let log = [open(), vec![fundamental("D-1")]].concat();
    let core = Core::on(&log).await;
    let before = core.last_seq();

    let answered = refusal(core.answer(DRIVER, answer("k1", 1, "A")).await);
    let withdrawn = refusal(core.withdraw(DRIVER, withdraw("k1")).await);
    let other = refusal(core.answer("fco_other", answer("k1", 1, "A")).await);

    let whose = "D-1 is the user's decision, because it sets the direction (fundamental), so the \
                 driver cannot";
    for (code, why) in [answered, withdrawn] {
        assert_eq!(code, Code::FailedPrecondition);
        assert!(why.starts_with(whose), "{why}");
    }
    let unknown = "unknown operator token".to_owned();
    assert_eq!(other, (Code::Unauthenticated, unknown));
    assert_eq!(core.last_seq(), before);
    assert!(core.answer(USER, answer("k1", 1, "A")).await.is_ok());
}

#[tokio::test]
async fn a_mark_is_recorded_once_with_the_person_of_its_token() {
    for (token, person, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        for of in [Of::Fundamental, Of::Irreversible] {
            let core = Core::on(&open()).await;

            let first = core.mark(token, of, mark("k1", "it is not easy")).await;
            let again = core.mark(token, of, mark("k1", "it is not easy")).await;
            let after = core.last_seq();
            let second = refusal(core.mark(USER, of, mark("k2", "x")).await);

            let [first, again] = [first, again].map(Result::unwrap);
            let recorded = core.event(first.event_seq).await;
            assert_eq!(recorded.actor, actor);
            let given = marked("D-1", "it is not easy", person);
            let (body, why) = match of {
                Of::Fundamental => (
                    EventBody::DecisionMarkedFundamental(given),
                    "it sets the direction (fundamental)",
                ),
                Of::Irreversible => (
                    EventBody::DecisionMarkedIrreversible(given),
                    "it can lead to something that cannot be undone (irreversible)",
                ),
            };
            assert_eq!(recorded.body, body);
            let answer = "`core decision answer D-1 --draft 1 --option <option>`";
            let way = match person {
                Person::User => format!("run {answer}"),
                Person::Driver => {
                    format!("ask the user to run {answer} with the user's own token")
                }
            };
            let standing = format!(
                "D-1 is the user's decision, because {why}. It is open. To answer it, {way}"
            );
            let reply = |duplicate| pb::DecisionMarkReply {
                event_seq: recorded.seq,
                duplicate,
                standing: standing.clone(),
            };
            assert_eq!([first, again], [reply(false), reply(true)]);
            assert_eq!(second.0, Code::FailedPrecondition);
            assert!(
                second.1.contains("a second mark changes nothing"),
                "{}",
                second.1
            );
            assert_eq!(core.last_seq(), after);
        }
    }
}

/// The CLI sends the same key again when it got no reply.
#[tokio::test]
async fn a_redraft_makes_one_job_and_answers_a_second_time_with_the_same() {
    for (token, by, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        let core = Core::on(&open()).await;
        let before = core.writer.state().jobs.len();

        let first = core.redraft(token, "k1", "D-1").await.unwrap();
        let after = core.last_seq();
        let again = core.redraft(token, "k1", "D-1").await.unwrap();

        let recorded = core.event(first.event_seq).await;
        assert_eq!(recorded.actor, actor);
        let EventBody::DecisionRedraftRequested(order) = recorded.body else {
            panic!("a redraft")
        };
        assert_eq!((order.decision_id, order.by), ("D-1".into(), by));
        assert_eq!(first.draft_no, 2);
        let state = core.writer.state();
        assert_eq!(state.jobs.len(), before + 1);
        let newest = state.jobs.values().last().unwrap();
        assert_eq!(first.job_id, newest.job_id.to_string());
        assert!(!first.duplicate);
        let first_again = pb::DecisionRedraftReply {
            duplicate: true,
            ..first
        };
        assert_eq!(again, first_again);
        assert_eq!(core.last_seq(), after);
    }
}

/// F2-J87. The token says who orders, and the user's is not refused.
#[tokio::test]
async fn only_the_user_orders_a_draft_while_the_first_one_is_written() {
    let core = Core::on(&[raised("D-1")]).await;
    let before = core.last_seq();

    let (status, why) = refusal(core.redraft(DRIVER, "k1", "D-1").await);

    assert_eq!(status, Code::FailedPrecondition);
    let no_draft = "D-1 has no draft yet, and the drafter of draft 1 has not finished, so the \
                    driver cannot order another one. ";
    assert!(why.starts_with(no_draft), "{why}");
    assert_eq!(core.last_seq(), before);
    let ordered = core.redraft(USER, "k1", "D-1").await.unwrap();
    assert_eq!(ordered.draft_no, 2);
}

/// Refused before anything is recorded, so the key stays free.
#[tokio::test]
async fn a_mark_and_a_redraft_need_an_open_decision_a_reason_and_a_free_key() {
    let core = Core::on(&open()).await;
    let before = core.last_seq();
    let f = Of::Fundamental;
    let named = |id: &str| pb::DecisionMarkRequest {
        decision_id: id.into(),
        ..mark("k1", "x")
    };
    let too_long = "the reason is too long: 8001 bytes as JSON, at most 8000. Nothing was recorded. \
                    Write it shorter";
    for (refused, code, why) in [
        (
            refusal(core.mark(DRIVER, f, mark("k1", " \n")).await),
            Code::InvalidArgument,
            "a mark needs --reason",
        ),
        (
            refusal(core.mark(DRIVER, f, mark("k1", &"x".repeat(7_999))).await),
            Code::InvalidArgument,
            too_long,
        ),
        (
            refusal(core.mark(DRIVER, f, named("d-1")).await),
            Code::InvalidArgument,
            "\"d-1\" is no id of a decision: write it as D-1",
        ),
        (
            refusal(core.redraft(DRIVER, "k1", "d-1").await),
            Code::InvalidArgument,
            "\"d-1\" is no id of a decision: write it as D-1",
        ),
        (
            refusal(core.redraft(DRIVER, "k1", "D-9").await),
            Code::FailedPrecondition,
            "unknown decision D-9: the core has no decision with this id",
        ),
        (
            refusal(core.mark("fco_other", f, mark("k1", "x")).await),
            Code::Unauthenticated,
            "unknown operator token",
        ),
        (
            refusal(core.redraft("fco_other", "k1", "D-1").await),
            Code::Unauthenticated,
            "unknown operator token",
        ),
    ] {
        assert_eq!(refused, (code, why.to_owned()));
    }
    assert_eq!(core.last_seq(), before);

    let seq = core
        .mark(DRIVER, f, mark("k1", "x"))
        .await
        .unwrap()
        .event_seq;
    for refused in [
        refusal(core.mark(USER, f, mark("k1", "x")).await),
        refusal(core.mark(DRIVER, Of::Irreversible, mark("k1", "x")).await),
        refusal(core.mark(DRIVER, f, mark("k1", "y")).await),
        refusal(core.redraft(DRIVER, "k1", "D-1").await),
    ] {
        assert_eq!(refused, key_is_taken(seq));
    }
}

/// F2-J28. The note and the reason have the same limit, in bytes as JSON.
#[tokio::test]
async fn what_does_not_fit_is_refused_before_it_is_recorded() {
    let core = Core::on(&open()).await;
    let before = core.last_seq();
    let noted = |bytes: usize| pb::DecisionAnswerRequest {
        // The quotes count too.
        note: "x".repeat(bytes - 2),
        ..answer("k1", 1, "A")
    };
    let reasoned = |reason: String| pb::DecisionWithdrawRequest {
        reason,
        ..withdraw("k1")
    };
    let named = |id: &str| pb::DecisionAnswerRequest {
        decision_id: id.into(),
        ..answer("k1", 1, "A")
    };
    let no_id = |shown: &str| format!("{shown} is no id of a decision: write it as D-1");
    let too_long = |what: &str| {
        format!(
            "{what} is too long: 8001 bytes as JSON, at most 8000. Nothing was recorded. Write it \
             shorter"
        )
    };

    for (refused, why) in [
        (
            refusal(core.answer(DRIVER, noted(8_001)).await),
            too_long("the note"),
        ),
        (
            refusal(core.withdraw(DRIVER, reasoned("x".repeat(7_999))).await),
            too_long("the reason"),
        ),
        (
            refusal(core.withdraw(DRIVER, reasoned(" \n".into())).await),
            "a withdrawal needs --reason".into(),
        ),
        (
            refusal(core.answer(DRIVER, named("d-1")).await),
            no_id("\"d-1\""),
        ),
        (
            refusal(core.answer(DRIVER, named("D-01")).await),
            no_id("\"D-01\""),
        ),
        (
            refusal(core.answer(DRIVER, named(&"D".repeat(41))).await),
            no_id(&format!("\"{}\"...", "D".repeat(40))),
        ),
    ] {
        assert_eq!(refused, (Code::InvalidArgument, why));
    }
    let unknown = refusal(core.answer(DRIVER, named("D-9")).await);
    let why = "unknown decision D-9: the core has no decision with this id";
    assert_eq!(unknown, (Code::FailedPrecondition, why.into()));
    assert_eq!(core.last_seq(), before);

    core.answer(DRIVER, noted(8_000)).await.unwrap();
}

/// The CLI sends nothing else. Another client of the API can.
#[tokio::test]
async fn a_view_that_does_not_exist_is_refused_and_so_is_a_reader_with_no_token() {
    let core = Core::on(&open()).await;
    let list = |whose: &str, sort: &str| pb::DecisionListRequest {
        whose: whose.into(),
        sort: sort.into(),
        skip: 0,
        all: false,
    };
    let next = |whose: &str, sort: &str| pb::DecisionNextRequest {
        whose: whose.into(),
        sort: sort.into(),
    };
    for (whose, sort, why) in [
        ("me", "", "--for \"me\" is not user or driver"),
        ("user", "age", "--sort \"age\" is not blocking or priority"),
    ] {
        let refused = (Code::InvalidArgument, why.to_owned());
        let listed = core
            .service
            .decision_list(request(DRIVER, list(whose, sort)));
        assert_eq!(refusal(listed.await), refused);
        let first = core
            .service
            .decision_next(request(DRIVER, next(whose, sort)));
        assert_eq!(refusal(first.await), refused);
    }
    let both = pb::DecisionListRequest {
        all: true,
        ..list("user", "")
    };
    let refused = refusal(core.service.decision_list(request(DRIVER, both)).await);
    let why = "--all and --for do not go together";
    assert_eq!(refused, (Code::InvalidArgument, why.into()));
    let service = &core.service;
    assert!(
        service
            .decision_list(request(USER, list("", "")))
            .await
            .is_ok()
    );
    let show = pb::DecisionShowRequest {
        decision_id: "D-1".into(),
        draft_no: 0,
    };
    for (code, _) in [
        refusal(service.decision_list(request("no", list("", ""))).await),
        refusal(service.decision_next(request("no", next("", ""))).await),
        refusal(service.decision_show(request("no", show)).await),
    ] {
        assert_eq!(code, Code::Unauthenticated);
    }
}

#[tokio::test]
async fn a_note_of_spaces_is_no_note() {
    let core = Core::on(&open()).await;
    let blank = pb::DecisionAnswerRequest {
        note: " \n".into(),
        ..answer("k1", 1, "A")
    };

    let reply = core.answer(DRIVER, blank).await.unwrap();

    let EventBody::DecisionAnswered(recorded) = core.event(reply.event_seq).await.body else {
        panic!("an answer")
    };
    assert_eq!(recorded.note, None);
}

/// The rules of a later unit, in which a tick can end a hold: the tick of a command
/// applies the default of a decision that is the driver's.
fn defaults_on_the_tick(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    let mut decided = step_with_defaults(state, input)?;
    let is_of_a_command =
        matches!(input, EventBody::TickClock(tick) if tick.trigger == TickTrigger::Input);
    let decision = &state.decisions[&DecisionId::from("D-1")];
    if is_of_a_command && decision.state == DecisionState::Open {
        let default = defaulted("D-1", 1, "A");
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: state.now,
            actor: Actor::Core,
            idem_key: None,
            body: default.clone(),
        });
        decided.push(default);
    }
    Ok(decided)
}

/// The tick of a command runs after its first check. What it decides counts, and
/// the refusal names it.
#[tokio::test]
async fn a_default_that_the_tick_of_a_command_applies_is_not_replaced() {
    let core = Core::with(&open(), defaults_on_the_tick).await;
    let before = core.last_seq();

    let another = refusal(core.answer(USER, answer("k1", 1, "B")).await);
    let withdrawn = refusal(core.withdraw(USER, withdraw("k1")).await);

    for (refused, start) in [
        (
            another,
            "replacing a ruling is not built yet: option \"A\" is",
        ),
        (
            withdrawn,
            "D-1 cannot be withdrawn: option \"A\" is the default",
        ),
    ] {
        assert_eq!(refused.0, Code::FailedPrecondition);
        assert!(refused.1.starts_with(start), "{}", refused.1);
    }
    assert_eq!(core.last_seq(), before);
    assert_eq!(core.log().await.last().unwrap().seq, before);

    let redraft = refusal(core.redraft(USER, "k1", "D-1").await);
    let applies = "no new draft of D-1 can be ordered while its default applies: ";
    assert!(redraft.1.starts_with(applies), "{}", redraft.1);
    assert_eq!(core.last_seq(), before);

    core.answer(DRIVER, answer("k1", 1, "A")).await.unwrap();
    let recorded: Vec<_> = core.log().await[usize::try_from(before).unwrap()..]
        .iter()
        .map(|event| event.body.type_name())
        .collect();
    assert_eq!(
        recorded,
        [
            "tick.clock",
            "decision.defaulted",
            "decision.answered",
            "decision.carried"
        ]
    );
}

fn steer(key: &str, proposal: &str) -> pb::DecisionSteerRequest {
    pb::DecisionSteerRequest {
        idempotency_key: key.into(),
        decision_id: "D-1".into(),
        proposal: proposal.into(),
    }
}

fn defer(key: &str, until: &str) -> pb::DecisionDeferRequest {
    pb::DecisionDeferRequest {
        idempotency_key: key.into(),
        decision_id: "D-1".into(),
        until: until.into(),
    }
}

impl Core {
    async fn steer(
        &self,
        token: &str,
        message: pb::DecisionSteerRequest,
    ) -> Result<pb::DecisionSteerReply, Status> {
        let reply = self.service.decision_steer(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    }

    async fn defer(
        &self,
        token: &str,
        message: pb::DecisionDeferRequest,
    ) -> Result<pb::DecisionDeferReply, Status> {
        let reply = self.service.decision_defer(request(token, message)).await;
        reply.map(tonic::Response::into_inner)
    }
}

/// The CLI sends the same key again when it got no reply: one row, and one hold.
#[tokio::test]
async fn a_steer_makes_one_task_and_answers_a_second_time_with_the_same() {
    for (token, person, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        let core = Core::on(&open()).await;
        let before = core.last_seq();

        let first = core.steer(token, steer("k1", "why not X?")).await.unwrap();
        let made = recorded_after(&core, before).await;
        let after = core.last_seq();
        let again = core.steer(token, steer("k1", "why not X?")).await.unwrap();

        assert_eq!(
            made[..4],
            [
                "tick.clock",
                "decision.steered",
                "task.created",
                "decision.held"
            ]
        );
        let recorded = core.event(first.event_seq).await;
        assert_eq!(recorded.actor, actor);
        assert_eq!(
            recorded.body,
            EventBody::DecisionSteered(DecisionSteered {
                decision_id: "D-1".into(),
                proposal: words("why not X?"),
                by: person,
            })
        );
        let reply = |duplicate| pb::DecisionSteerReply {
            event_seq: recorded.seq,
            duplicate,
            task_id: "T-1".into(),
            standing:
                "D-1 is the driver's decision. It is held until T-1 has ended. To answer it, \
                       run `core decision answer D-1 --draft 1 --option <option>`"
                    .into(),
        };
        assert_eq!([first, again], [reply(false), reply(true)]);
        assert_eq!(core.last_seq(), after);

        let (status, why) = refusal(core.steer(token, steer("k2", "why not X?")).await);
        assert_eq!(status, Code::FailedPrecondition);
        assert!(why.starts_with("D-1 waits for T-1 already"), "{why}");
        let other = refusal(core.steer(token, steer("k1", "why not Y?")).await);
        assert_eq!(other, key_is_taken(recorded.seq));
        let (_, why) = refusal(core.redraft(token, "k3", "D-1").await);
        assert!(why.contains("T-1"), "{why}");
        assert_eq!(core.last_seq(), after);
    }
}

/// After the answer the person hears of the task that goes on.
#[tokio::test]
async fn an_answer_and_a_withdrawal_name_the_task_that_still_looks_into_a_proposal() {
    let goes_on = "T-1 still looks into the proposal for D-1, and nobody waits for that any more. To \
                   end it, run `core task drop T-1 --reason <why>`";
    let core = Core::on(&open()).await;
    core.steer(USER, steer("k1", "why not X?")).await.unwrap();
    let answered = core.answer(USER, answer("k2", 1, "A")).await.unwrap();
    assert_eq!(answered.goes_on, goes_on);

    let core = Core::on(&open()).await;
    core.steer(USER, steer("k1", "why not X?")).await.unwrap();
    let withdrawn = core.withdraw(USER, withdraw("k2")).await.unwrap();
    assert_eq!(withdrawn.goes_on, goes_on);
}

#[tokio::test]
async fn a_deferral_is_recorded_once_and_a_task_that_cannot_be_waited_for_is_refused() {
    for (token, person, actor) in [
        (USER, Person::User, Actor::User),
        (DRIVER, Person::Driver, Actor::Driver),
    ] {
        let row = EventBody::TaskCreated(TaskCreated {
            task_id: TaskId(1),
            repo: REPO.into(),
            title: "build the store".into(),
            text: "Build it.".into(),
            kind: TaskKind::Worker,
            goal: None,
            priority: Priority::P2,
            footprint: Footprint::default(),
            required_tags: ["linux".to_owned()].into(),
            deps: vec![],
            needs: vec![],
            source: TaskSource::Cli,
            fix_of: None,
            rulings: vec![],
            covers: vec![],
            fault_of: None,
        });
        let core = Core::on(&[open(), vec![row]].concat()).await;
        let before = core.last_seq();

        let unknown = refusal(core.defer(token, defer("k1", "T-9")).await);
        let no_task = refusal(core.defer(token, defer("k1", "the store")).await);
        assert_eq!(core.last_seq(), before);
        let first = core.defer(token, defer("k1", "T-1")).await.unwrap();
        let after = core.last_seq();
        let again = core.defer(token, defer("k1", "T-1")).await.unwrap();

        assert_eq!(unknown.0, Code::FailedPrecondition);
        assert!(
            unknown
                .1
                .starts_with("T-9 is not a task, so D-1 cannot wait for it. "),
            "{}",
            unknown.1
        );
        assert_eq!(no_task.0, Code::InvalidArgument);
        assert!(no_task.1.contains("the store"), "{}", no_task.1);
        let recorded = core.event(first.event_seq).await;
        assert_eq!(recorded.actor, actor);
        assert_eq!(
            recorded.body,
            EventBody::DecisionDeferred(DecisionDeferred {
                decision_id: "D-1".into(),
                until: TaskId(1),
                by: person,
            })
        );
        let reply = |duplicate| pb::DecisionDeferReply {
            event_seq: recorded.seq,
            duplicate,
            standing:
                "D-1 is the driver's decision. It is held until T-1 has ended. To answer it, \
                       run `core decision answer D-1 --draft 1 --option <option>`"
                    .into(),
        };
        assert_eq!([first, again], [reply(false), reply(true)]);
        assert_eq!(core.last_seq(), after);
    }
}

#[tokio::test]
async fn a_steer_and_a_deferral_need_a_decision_a_proposal_that_fits_and_a_token() {
    let core = Core::on(&open()).await;
    let before = core.last_seq();
    for blank in ["", " \n"] {
        assert_eq!(
            refusal(core.steer(USER, steer("k1", blank)).await),
            (
                Code::InvalidArgument,
                "a steer needs a proposal, such as \"could we do X instead?\"".into()
            )
        );
    }
    let long = refusal(core.steer(USER, steer("k1", &"x".repeat(7_999))).await);
    assert_eq!(long.0, Code::InvalidArgument);
    assert!(long.1.starts_with("the proposal"), "{}", long.1);
    let no_id = pb::DecisionSteerRequest {
        decision_id: "x".into(),
        ..steer("k1", "why not X?")
    };
    assert_eq!(
        refusal(core.steer(USER, no_id).await).0,
        Code::InvalidArgument
    );
    let no_id = pb::DecisionDeferRequest {
        decision_id: "x".into(),
        ..defer("k1", "T-1")
    };
    assert_eq!(
        refusal(core.defer(USER, no_id).await).0,
        Code::InvalidArgument
    );
    for (code, _) in [
        refusal(core.steer("no", steer("k1", "why not X?")).await),
        refusal(core.defer("no", defer("k1", "T-1")).await),
    ] {
        assert_eq!(code, Code::Unauthenticated);
    }
    assert_eq!(core.last_seq(), before);
    core.steer(USER, steer("k1", &"x".repeat(7_998)))
        .await
        .unwrap();
}

/// A run writes the title, and an entry has no limit for each text.
#[tokio::test]
async fn an_answer_shows_the_first_200_characters_of_the_title() {
    for (letters, shown) in [(200, ""), (201, "...")] {
        let mut titled = option("A", "easy");
        titled["title"] = "x".repeat(letters).into();
        let draft = drafted("D-1", 1, &[titled, option("B", "easy")]);
        let core = Core::on(&[raised("D-1"), draft]).await;

        let reply = core.answer(DRIVER, answer("k1", 1, "A")).await.unwrap();

        assert_eq!(reply.option, format!("\"{}\"{shown}", "x".repeat(200)));
    }
}

/// F2-J31. The answer names draft 2, and draft 1 is carried out.
#[tokio::test]
async fn an_answer_that_keeps_a_default_shows_the_title_that_is_carried_out() {
    let titled = |title: &str| {
        let mut option = option("A", "easy");
        option["title"] = title.into();
        option
    };
    let core = Core::on(&[
        raised("D-1"),
        drafted("D-1", 1, &[titled("keep the files"), option("B", "easy")]),
        defaulted("D-1", 1, "A"),
        EventBody::DecisionMarkedFundamental(marked("D-1", "x", Person::Driver)),
        redraft("D-1"),
        drafted("D-1", 2, &[titled("delete the files"), option("B", "easy")]),
    ])
    .await;

    let reply = core.answer(USER, answer("k1", 2, "A")).await.unwrap();

    assert_eq!(reply.option, "\"keep the files\"");
}

// ---------- every order of events and commands ----------

/// Numbers from a seed, the same in every run (`SplitMix64`).
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[usize::try_from(self.below(from.len() as u64)).unwrap()]
    }
}

/// What the core can have decided about the `n`th of `ids` and what a person did, in an order
/// that does not have to fit. The store takes only an input after the start, so
/// the rest is in the log that the core starts on. Most drafts that need the word of
/// a judge bring it with them, or every decision would wait for it.
fn some_events(dice: &mut Dice, ids: &[String; 3], n: u64, verdict: u64) -> Vec<EventBody> {
    let id = &*ids[usize::try_from(n).unwrap()];
    let draft_no = dice.pick(&[1, 1, 2]);
    let word = |dice: &mut Dice, ratings: &[Rating]| {
        let said = [Agreement::Agree, Agreement::Disagree, Agreement::Failed];
        let rated = Some(dice.pick(ratings));
        judged(verdict, id, draft_no, dice.pick(&said), rated)
    };
    match dice.below(10) {
        0..=4 => {
            let grades = ["easy", "easy", "moderate", "moderate", "fundamental"];
            let [a, b] = [(); 2].map(|()| dice.pick(&grades));
            let mut options = [option("A", a), option("B", b)];
            if dice.below(8) == 0 {
                options[1] = option_of_class("B", b, "outward");
            }
            options.rotate_left(usize::from(dice.below(2) == 0));
            let mut events = vec![drafted(id, draft_no, &options)];
            if options[0]["reversibility"] == "moderate" && dice.below(5) > 0 {
                events.push(word(dice, &[Rating::Moderate]));
            }
            events
        }
        5 | 6 => vec![word(
            dice,
            &[Rating::Moderate, Rating::Moderate, Rating::Irreversible],
        )],
        7 => vec![redraft(id)],
        8 => vec![defaulted(id, draft_no, "A")],
        _ => vec![superseded(id, dice.pick(&ids.each_ref().map(|id| &**id)))],
    }
}

/// How many decisions the driver, the user and the default gate settled. It fails on
/// one that was not theirs to settle, with the state as it was before the event.
fn settled_by(log: Vec<Event>) -> [u32; 3] {
    let mut counts = [0, 0, 0];
    let mut settled = BTreeSet::new();
    let mut state = State::default();
    let mut has_started = false;
    for event in log {
        has_started |= matches!(event.body, EventBody::CoreBooted(_));
        let (id, by, option_id) = if let EventBody::DecisionAnswered(answer) = &event.body {
            let newest = state.decisions[&answer.decision_id].newest_draft();
            assert_eq!(newest.unwrap().0, answer.draft_no, "event {}", event.seq);
            (&answer.decision_id, answer.by, Some(&answer.option_id))
        } else if let EventBody::DecisionWithdrawn(withdrawn) = &event.body {
            (&withdrawn.decision_id, withdrawn.by, None)
        } else if let EventBody::DecisionDefaulted(default) = &event.body
            // Before the start of the core, the log holds events that need not fit.
            && has_started
        {
            let decision = &state.decisions[&default.decision_id];
            assert_eq!(decision.state, DecisionState::Open, "event {}", event.seq);
            assert_eq!(decision.whose(), Whose::Driver, "event {}", event.seq);
            counts[2] += 1;
            state.apply(&event);
            continue;
        } else {
            let marks = |state: &State| -> BTreeSet<(DecisionId, bool)> {
                let of = |d: &Decision| {
                    let id = &d.asked.decision_id;
                    let fundamental = d.fundamental.as_ref().map(|_| (id.clone(), true));
                    let irreversible = d.irreversible.as_ref().map(|_| (id.clone(), false));
                    [fundamental, irreversible]
                };
                state.decisions.values().flat_map(of).flatten().collect()
            };
            let before = marks(&state);
            state.apply(&event);
            assert!(marks(&state).is_superset(&before), "event {}", event.seq);
            for decision in state.decisions.values() {
                let is_the_users = decision.whose() == Whose::User;
                assert!(!(is_the_users && decision.in_force().is_some() && !decision.is_closed()));
            }
            continue;
        };
        assert!(settled.insert(id.clone()), "{id} is settled once");
        if by == Person::User {
            assert_eq!(event.actor, Actor::User);
            counts[1] += 1;
        } else {
            assert_eq!(event.actor, Actor::Driver);
            counts[0] += 1;
            let decision = &state.decisions[id];
            assert_eq!(decision.whose(), Whose::Driver, "event {}", event.seq);
            let mut offers = decision
                .drafts
                .values()
                .filter_map(|draft| draft.entry.option(option_id?));
            assert!(
                !offers.any(|option| option.reversibility == Grade::Fundamental),
                "event {}",
                event.seq
            );
        }
        state.apply(&event);
    }
    counts
}

/// How many cores the race runs on, and how many times three decisions each has.
const CORES: u64 = 8;
const GROUPS: u64 = 10;

/// The safeguard of the user, over the real service and its writer. In each
/// round the driver gives two commands at the same moment as one of the two people
/// gives a mark or orders a draft, with old drafts and with keys that were used before.
/// A round is about one of three decisions, which can replace each other.
#[tokio::test]
async fn whatever_comes_at_the_same_moment_the_drivers_token_settles_nothing_of_the_user() {
    let mut settled = [0; 3];
    let mut refused = 0;
    let marks_taken = Cell::new(0);
    for seed in 0..CORES {
        let mut dice = Dice(seed);
        let mut log = Vec::new();
        for group in 0..GROUPS {
            let ids = ids_of(group);
            log.extend(ids.each_ref().map(|id| raised(id)));
            for verdict in 1..=12 {
                let id = dice.below(3);
                log.extend(some_events(&mut dice, &ids, id, group * 12 + verdict));
            }
        }
        let core = Core::on(&log).await;
        for group in 0..GROUPS {
            let ids = ids_of(group);
            for round in 0..6 {
                let id = &*ids[usize::try_from(dice.below(3)).unwrap()];
                refused += race(&core, &mut dice, id, (group, round), &marks_taken).await;
            }
        }
        let of_the_core = settled_by(core.log().await);
        for (sum, count) in settled.iter_mut().zip(of_the_core) {
            *sum += count;
        }
    }
    let [by_driver, by_user, by_default] = settled;
    let counts: [u32; 5] = [by_driver, by_user, by_default, refused, marks_taken.get()];
    assert!(counts.iter().all(|count| *count >= 20), "{counts:?}");
}

fn ids_of(group: u64) -> [String; 3] {
    [1, 2, 3].map(|no| format!("D-{}", group * 3 + no))
}

/// One round about `id`. Returns how many commands of the driver were refused.
async fn race(
    core: &Core,
    dice: &mut Dice,
    id: &str,
    (group, round): (u64, u64),
    marks_taken: &Cell<u32>,
) -> u32 {
    let decision = core.writer.state().decisions[&DecisionId::from(id)].clone();
    let newest = decision.newest_draft().map_or(1, |(draft_no, _)| draft_no);
    let key = |dice: &mut Dice| format!("k{group}-{}", dice.below(12));
    let command = |dice: &mut Dice| {
        let key = key(dice);
        let answer = pb::DecisionAnswerRequest {
            decision_id: id.into(),
            ..answer(
                &key,
                dice.pick(&[newest, newest, 1, 2]),
                dice.pick(&["A", "B"]),
            )
        };
        let withdraw = pb::DecisionWithdrawRequest {
            decision_id: id.into(),
            ..withdraw(&key)
        };
        (dice.below(8) == 0, answer, withdraw)
    };
    let give = async |token, (is_withdrawal, answer, withdraw)| {
        if is_withdrawal {
            core.withdraw(token, withdraw).await.map(|r| r.event_seq)
        } else {
            core.answer(token, answer).await.map(|r| r.event_seq)
        }
    };
    let token = dice.pick(&[USER, DRIVER]);
    let (which, mark_key) = (dice.below(8), key(dice));
    let [first, second, third] = [(); 3].map(|()| command(dice));
    // Not each time, or nothing is left for the driver.
    let users = async {
        if round % 3 == 2 {
            give(USER, third).await.ok();
        }
    };
    let (one, (), two, ()) = tokio::join!(
        give(DRIVER, first),
        async {
            let request = pb::DecisionMarkRequest {
                decision_id: id.into(),
                ..mark(&mark_key, "x")
            };
            let is_taken = match which {
                0 => core.mark(token, Of::Fundamental, request).await.is_ok(),
                1 => core.mark(token, Of::Irreversible, request).await.is_ok(),
                2 => core.redraft(token, &mark_key, id).await.is_ok(),
                _ => return,
            };
            marks_taken.set(marks_taken.get() + u32::from(is_taken));
        },
        give(DRIVER, second),
        users
    );
    u32::from(one.is_err()) + u32::from(two.is_err())
}
