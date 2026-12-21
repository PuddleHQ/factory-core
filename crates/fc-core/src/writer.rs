//! The single writer (ARCHITECTURE.md, process model): one task owns the
//! store connection and the `State`. Every source sends its input here and
//! awaits the commit; nothing else writes. After each commit the writer
//! publishes the new state and the events, and only then answers, so a
//! caller that awaited its input reads a state that includes it.

use fc_domain::payload::{CoreBooted, InputRefused};
use fc_domain::{Actor, Event, EventBody, State, Timestamp, knobs};
use fc_store::{Appended, NewEvent, Store, StoreError};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

#[must_use]
pub fn now() -> Timestamp {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Timestamp(ms)
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The command breaks a creation rule; nothing was recorded.
    #[error("{0}")]
    Refused(String),
    #[error("the writer has stopped")]
    Stopped,
}

/// Builds an operator command from the state it will be recorded on, so a
/// task id is the state's next one.
pub type Build = Box<dyn FnOnce(&State) -> Result<EventBody, String> + Send>;

enum Request {
    Submit {
        input: Box<NewEvent>,
        reply: oneshot::Sender<Appended>,
    },
    Command {
        key: String,
        actor: Actor,
        build: Build,
        reply: oneshot::Sender<Result<Appended, WriteError>>,
    },
    LastKeyNumber {
        prefix: String,
        reply: oneshot::Sender<u64>,
    },
}

#[derive(Clone)]
pub struct Writer {
    requests: mpsc::Sender<Request>,
    state: watch::Receiver<Arc<State>>,
    events: broadcast::Sender<Arc<[Event]>>,
}

impl Writer {
    /// J88 step 1: records `core.booted` on the loaded state and starts the
    /// loop, which also runs the tick.
    pub async fn start(
        mut store: Store,
        mut state: State,
        booted: CoreBooted,
    ) -> Result<Self, StoreError> {
        let boot = NewEvent::new(Actor::Core, EventBody::CoreBooted(booted));
        store.submit(&mut state, now(), boot).await?;
        let (requests, inbox) = mpsc::channel(256);
        let (state_tx, state_rx) = watch::channel(Arc::new(state.clone()));
        let (events, _) = broadcast::channel(1024);
        let writer = Self {
            requests,
            state: state_rx,
            events: events.clone(),
        };
        let task = tokio::spawn(run(store, state, inbox, state_tx, events));
        // A core without its writer records nothing and still answers; a
        // writer that panicked ends the process, and the restart rebuilds
        // from the store (J88).
        tokio::spawn(async move {
            if let Err(error) = task.await {
                crate::diag(format_args!("the writer stopped, stopping: {error}"));
                std::process::exit(70);
            }
        });
        Ok(writer)
    }

    #[must_use]
    pub fn state(&self) -> Arc<State> {
        self.state.borrow().clone()
    }

    #[must_use]
    pub fn watch(&self) -> watch::Receiver<Arc<State>> {
        self.state.clone()
    }

    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<Arc<[Event]>> {
        self.events.subscribe()
    }

    /// Records one input and what the rules decide on it.
    pub async fn submit(&self, input: NewEvent) -> Result<Appended, WriteError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(Request::Submit {
                input: Box::new(input),
                reply,
            })
            .await
            .map_err(|_| WriteError::Stopped)?;
        answer.await.map_err(|_| WriteError::Stopped)
    }

    /// An operator command under its idempotency key: a key recorded before
    /// returns the first result; otherwise the command is built, checked
    /// with flow 1's creation rules and recorded.
    pub async fn command(
        &self,
        key: String,
        actor: Actor,
        build: Build,
    ) -> Result<Appended, WriteError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(Request::Command {
                key,
                actor,
                build,
                reply,
            })
            .await
            .map_err(|_| WriteError::Stopped)?;
        answer.await.map_err(|_| WriteError::Stopped)?
    }

    pub async fn last_key_number(&self, prefix: String) -> Result<u64, WriteError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(Request::LastKeyNumber { prefix, reply })
            .await
            .map_err(|_| WriteError::Stopped)?;
        answer.await.map_err(|_| WriteError::Stopped)
    }
}

/// A store failure leaves the writer's state unknown against the log, so
/// the core stops and its restart rebuilds from the store (J88).
#[expect(
    clippy::exit,
    reason = "J88: a store failure ends the process and the restart rebuilds from the store"
)]
fn fatal(error: &StoreError) -> ! {
    crate::diag(format_args!("the event store failed, stopping: {error}"));
    std::process::exit(70)
}

async fn run(
    mut store: Store,
    mut state: State,
    mut inbox: mpsc::Receiver<Request>,
    state_tx: watch::Sender<Arc<State>>,
    events: broadcast::Sender<Arc<[Event]>>,
) {
    // A refused tick leaves the due time that asked for it standing. The next
    // tick waits TICK_S, or the writer would record refusals without a pause.
    let mut not_before = now();
    loop {
        // J87: the earliest due time in the state, TICK_S as the backstop.
        let backstop = now() + knobs::TICK;
        let due = state
            .next_due()
            .map_or(backstop, |due| due.min(backstop))
            .max(not_before);
        let wait = Duration::from_millis(u64::try_from((due - now()).0).unwrap_or(0));
        let request = tokio::select! {
            request = inbox.recv() => match request {
                Some(request) => request,
                None => return,
            },
            () = tokio::time::sleep(wait) => {
                let recorded = store.tick(&mut state, now()).await.unwrap_or_else(|e| fatal(&e));
                if refusal(&recorded).is_some() {
                    not_before = now() + knobs::TICK;
                }
                publish(&state, recorded, &state_tx, &events);
                continue;
            }
        };
        match request {
            Request::Submit { input, reply } => {
                let appended = store
                    .submit(&mut state, now(), *input)
                    .await
                    .unwrap_or_else(|e| fatal(&e));
                publish(&state, appended.events().to_vec(), &state_tx, &events);
                // A submitter that hung up no longer wants the answer.
                reply.send(appended).ok();
            }
            Request::Command {
                key,
                actor,
                build,
                reply,
            } => {
                let answer = command(&mut store, &mut state, key, actor, build).await;
                if let Ok(Appended::New(recorded)) = &answer {
                    publish(&state, recorded.clone(), &state_tx, &events);
                }
                // A caller that hung up no longer wants the answer.
                reply.send(answer.and_then(admitted)).ok();
            }
            Request::LastKeyNumber { prefix, reply } => {
                let n = store
                    .last_key_number(&prefix)
                    .await
                    .unwrap_or_else(|e| fatal(&e));
                // A caller that hung up no longer wants the answer.
                reply.send(n).ok();
            }
        }
    }
}

async fn command(
    store: &mut Store,
    state: &mut State,
    key: String,
    actor: Actor,
    build: Build,
) -> Result<Appended, WriteError> {
    if let Some(first) = store.find_key(&key).await.unwrap_or_else(|e| fatal(&e)) {
        return Ok(Appended::Duplicate(first));
    }
    let body = build(state).map_err(WriteError::Refused)?;
    state
        .admit(&body)
        .map_err(|refused| WriteError::Refused(refused.0))?;
    let input = NewEvent::new(actor, body).with_key(key);
    Ok(store
        .submit(state, now(), input)
        .await
        .unwrap_or_else(|e| fatal(&e)))
}

/// A command the store recorded as refused is answered as refused, on its
/// first call and on every retry of its key (J124).
fn admitted(appended: Appended) -> Result<Appended, WriteError> {
    match refusal(appended.events()) {
        Some(refused) => Err(WriteError::Refused(refused.reason.clone())),
        None => Ok(appended),
    }
}

/// The `input.refused` among the events of one input, if the store recorded
/// one in the input's place (J124).
fn refusal(events: &[Event]) -> Option<&InputRefused> {
    events.iter().find_map(|event| {
        if let EventBody::InputRefused(refused) = &event.body {
            Some(refused)
        } else {
            None
        }
    })
}

fn publish(
    state: &State,
    recorded: Vec<Event>,
    state_tx: &watch::Sender<Arc<State>>,
    events: &broadcast::Sender<Arc<[Event]>>,
) {
    state_tx.send_replace(Arc::new(state.clone()));
    if !recorded.is_empty() {
        // With no subscriber the events go nowhere, which is fine.
        events.send(recorded.into()).ok();
    }
}

/// The recorded event of an input submitted under `key`.
#[must_use]
pub fn keyed<'a>(appended: &'a Appended, key: &str) -> Option<&'a Event> {
    appended
        .events()
        .iter()
        .find(|event| event.idem_key.as_deref() == Some(key))
}
