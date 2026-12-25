//! The single writer (ARCHITECTURE.md, process model): one task owns the
//! store connection and the `State`. Every source sends its input here and
//! awaits the commit; nothing else writes. After each commit the writer
//! publishes the new state, and only then answers, so a caller that awaited
//! its input reads a state that includes it.

use fc_domain::payload::{CoreBooted, InputRefused};
use fc_domain::{Actor, Event, EventBody, Span, State, Timestamp, knobs};
use fc_store::{Appended, NewEvent, Store, StoreError};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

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

/// Builds an operator command from the state as it comes in. `Store::command`
/// asks `State::admit` again after its tick, and gives a task its id then.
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
        let writer = Self {
            requests,
            state: state_rx,
        };
        // A core without its writer records nothing and still answers.
        crate::supervise(
            "the writer",
            tokio::spawn(run(store, state, inbox, state_tx)),
        );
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
) {
    let millis = |span: Span| Duration::from_millis(u64::try_from(span.0).unwrap_or(0));
    let tick_s = millis(knobs::TICK);
    let mut last_pass = Instant::now();
    // A refused tick leaves the due time that asked for it standing. The next
    // tick waits TICK_S, or the writer would record refusals without a pause.
    let mut not_before = last_pass;
    // A tick that is due goes before the inbox: a refused command brings no
    // tick of its own. After a tick a waiting request goes first, or ticks that
    // take longer than the time to the next one would starve the inbox.
    let mut ticked = false;
    loop {
        // J87: the earliest due time in the state, and TICK_S after the last
        // pass as the backstop, which a wall clock that jumps does not move.
        let to_due = state.next_due().map_or(tick_s, |due| millis(due - now()));
        let due = (Instant::now() + to_due.min(tick_s))
            .min(last_pass + tick_s)
            .max(not_before);
        let request = if due <= Instant::now() && !ticked {
            None
        } else {
            tokio::select! {
                biased;
                request = inbox.recv() => match request {
                    Some(request) => Some(request),
                    None => return,
                },
                () = tokio::time::sleep_until(due) => None,
            }
        };
        ticked = request.is_none();
        let Some(request) = request else {
            let recorded = store
                .tick(&mut state, now())
                .await
                .unwrap_or_else(|e| fatal(&e));
            last_pass = publish(&state, &state_tx);
            if refusal(&recorded).is_some() {
                not_before = last_pass + tick_s;
            }
            continue;
        };
        match request {
            Request::Submit { input, reply } => {
                let appended = store
                    .submit(&mut state, now(), *input)
                    .await
                    .unwrap_or_else(|e| fatal(&e));
                // A duplicate key recorded nothing, so the state is the same.
                if matches!(appended, Appended::New(_)) {
                    last_pass = publish(&state, &state_tx);
                }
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
                if matches!(answer, Ok(Appended::New(_))) {
                    last_pass = publish(&state, &state_tx);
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
    match store.command(state, now(), input).await {
        Err(StoreError::Refused(why)) => Err(WriteError::Refused(why)),
        done => Ok(done.unwrap_or_else(|e| fatal(&e))),
    }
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

/// Publishes the state after a pass, and returns the time of that pass.
fn publish(state: &State, state_tx: &watch::Sender<Arc<State>>) -> Instant {
    state_tx.send_replace(Arc::new(state.clone()));
    Instant::now()
}

/// The recorded event of an input submitted under `key`.
#[must_use]
pub fn keyed<'a>(appended: &'a Appended, key: &str) -> Option<&'a Event> {
    appended
        .events()
        .iter()
        .find(|event| event.idem_key.as_deref() == Some(key))
}
