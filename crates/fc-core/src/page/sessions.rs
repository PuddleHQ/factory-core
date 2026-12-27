//! Who is at the page (flow 2 §12). `core page` prints a link with a code. The code
//! gives one browser a session, which stands for the person whose token made the link.
//! All of it is in memory only, so a restart of the core ends it.

use crate::config::{OperatorActor, token_hash};
use fc_domain::Timestamp;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;

const LINK_LASTS: Duration = Duration::from_mins(2);
const SESSION_LASTS: Duration = Duration::from_hours(12);
/// The most streams of changes that a session can have open. Each keeps a connection, and
/// a browser opens 6 of them to one address, so two are left to read and to answer.
pub(super) const STREAMS: usize = 4;

/// The last link of a person, and the session that it gave. A person has one, so a
/// session that somebody else opened ends with the next link (F2-J184).
struct Login {
    by: OperatorActor,
    /// The core keeps the hash of a secret, as it does of a token.
    code: String,
    made: Instant,
    session: Option<Session>,
}

struct Session {
    hash: String,
    since: Instant,
    began: Timestamp,
    /// The free places for its streams.
    streams: Arc<Semaphore>,
}

impl Login {
    fn live_session(&self) -> Option<&Session> {
        let session = self.session.as_ref();
        session.filter(|session| session.since.elapsed() < SESSION_LASTS)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoSession {
    #[error(
        "this link was used before, so the session that it gave is ended now. If you did not use \
         it, another program read it and could act in your name until now. `core page` prints a \
         new link"
    )]
    Used,
    #[error("this link does not work any more. `core page` prints a new one")]
    Unknown,
}

#[derive(Default)]
pub(crate) struct Sessions(Mutex<Vec<Login>>);

impl Sessions {
    fn logins(&self) -> MutexGuard<'_, Vec<Login>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes `code` the one link of the person. Returns when the session began that
    /// this ends.
    pub(crate) fn link(&self, by: OperatorActor, code: &str) -> Option<Timestamp> {
        let mut logins = self.logins();
        let last = logins.iter().find(|login| login.by == by);
        let ended = last.and_then(|login| Some(login.live_session()?.began));
        logins.retain(|login| login.by != by);
        logins.push(Login {
            by,
            code: token_hash(code),
            made: Instant::now(),
            session: None,
        });
        ended
    }

    /// Gives `session` to whoever has the code. The second one to come with a code ends
    /// the session of the first, because one of the two is not the person.
    pub(crate) fn open(
        &self,
        code: &str,
        session: &str,
        now: Timestamp,
    ) -> Result<OperatorActor, NoSession> {
        let mut logins = self.logins();
        let hash = token_hash(code);
        let place = logins.iter().position(|login| login.code == hash);
        let mut login = logins.swap_remove(place.ok_or(NoSession::Unknown)?);
        if login.session.is_some() {
            return Err(NoSession::Used);
        }
        if login.made.elapsed() >= LINK_LASTS {
            return Err(NoSession::Unknown);
        }
        login.session = Some(Session {
            hash: token_hash(session),
            since: Instant::now(),
            began: now,
            streams: Arc::new(Semaphore::new(STREAMS)),
        });
        let by = login.by;
        logins.push(login);
        Ok(by)
    }

    /// Whose session this is.
    pub(super) fn person(&self, session: &str) -> Option<OperatorActor> {
        self.find(session, |login, _| login.by)
    }

    pub(super) fn streams(&self, session: &str) -> Option<Arc<Semaphore>> {
        self.find(session, |_, session| session.streams.clone())
    }

    fn find<T>(&self, session: &str, what: impl Fn(&Login, &Session) -> T) -> Option<T> {
        let hash = token_hash(session);
        let logins = self.logins();
        let mut live = logins
            .iter()
            .filter_map(|login| Some((login, login.live_session()?)));
        let (login, session) = live.find(|(_, session)| session.hash == hash)?;
        Some(what(login, session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use OperatorActor::{Driver, User};

    const NINE: Timestamp = Timestamp(1_798_102_800_000);

    #[tokio::test(start_paused = true)]
    async fn a_link_works_for_two_minutes_and_a_session_for_twelve_hours() {
        let sessions = Sessions::default();
        sessions.link(User, "late");
        tokio::time::advance(Duration::from_secs(120)).await;
        assert_eq!(sessions.open("late", "s", NINE), Err(NoSession::Unknown));

        sessions.link(User, "code");
        tokio::time::advance(Duration::from_secs(119)).await;
        assert_eq!(sessions.open("code", "s", NINE), Ok(User));
        tokio::time::advance(Duration::from_secs(12 * 3_600 - 1)).await;
        assert_eq!(sessions.person("s"), Some(User));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(sessions.person("s"), None);
        // It has ended, so the next link ends nothing.
        assert_eq!(sessions.link(User, "next"), None);
    }

    /// A program reads the link and uses it before the person does.
    #[tokio::test(start_paused = true)]
    async fn the_second_use_of_a_link_ends_the_session_of_the_first() {
        let sessions = Sessions::default();
        sessions.link(User, "code");
        assert_eq!(sessions.open("code", "of the program", NINE), Ok(User));
        // Also long after the two minutes.
        tokio::time::advance(Duration::from_secs(3_600)).await;
        assert_eq!(sessions.open("code", "s", NINE), Err(NoSession::Used));
        assert_eq!(sessions.person("of the program"), None);
        assert_eq!(sessions.person("s"), None);
        assert_eq!(sessions.open("code", "s", NINE), Err(NoSession::Unknown));
    }

    /// The person never uses the link that the program took.
    #[tokio::test(start_paused = true)]
    async fn a_new_link_ends_the_last_session_and_says_when_it_began() {
        let sessions = Sessions::default();
        sessions.link(Driver, "of the driver");
        assert_eq!(sessions.open("of the driver", "d", NINE), Ok(Driver));
        assert_eq!(sessions.link(User, "first"), None);
        assert_eq!(sessions.link(User, "second"), None);
        assert_eq!(sessions.open("first", "s", NINE), Err(NoSession::Unknown));
        assert_eq!(sessions.open("second", "s", NINE), Ok(User));
        assert_eq!(sessions.link(User, "third"), Some(NINE));
        assert_eq!(sessions.person("s"), None);
        // Each person has a login of their own.
        assert_eq!(sessions.person("d"), Some(Driver));
        assert_eq!(sessions.person("nobody"), None);
    }
}
