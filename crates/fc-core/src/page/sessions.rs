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

/// The last link of a person, and what became of it. A person has one, so a session that
/// somebody else opened ends with the next link (F2-J184).
struct Login {
    by: OperatorActor,
    /// The core keeps the hash of a secret, as it does of a token.
    code: String,
    made: Instant,
    used: Used,
}

/// How often a link was used.
enum Used {
    Never,
    Once(Session),
    /// One of the two is not the person. It stays until the next link, so that no later
    /// use takes the warning away.
    Twice {
        began: Timestamp,
        again: Timestamp,
    },
}

struct Session {
    hash: String,
    since: Instant,
    began: Timestamp,
    /// The free places for its streams.
    streams: Arc<Semaphore>,
}

/// What the next link says of the last one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Last {
    /// When its session began.
    pub(crate) began: Timestamp,
    /// When a second use of the link ended that session. Without one, the next link does.
    pub(crate) again: Option<Timestamp>,
}

impl Login {
    fn live_session(&self) -> Option<&Session> {
        let Used::Once(session) = &self.used else {
            return None;
        };
        (session.since.elapsed() < SESSION_LASTS).then_some(session)
    }

    fn last(&self) -> Option<Last> {
        let (began, again) = match self.used {
            Used::Twice { began, again } => (began, Some(again)),
            Used::Never | Used::Once(_) => (self.live_session()?.began, None),
        };
        Some(Last { began, again })
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoSession {
    #[error(
        "this link was used before, and the session that it gave has ended. If you did not use \
         it before, another program read it and could act in your name with that session. \
         `core page` prints a new link"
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

    /// Makes `code` the one link of the person. Returns what the person has to know of the
    /// last one, whose session this ends.
    pub(crate) fn link(&self, by: OperatorActor, code: &str) -> Option<Last> {
        let mut logins = self.logins();
        let last = logins.iter().find(|login| login.by == by);
        let last = last.and_then(Login::last);
        logins.retain(|login| login.by != by);
        logins.push(Login {
            by,
            code: token_hash(code),
            made: Instant::now(),
            used: Used::Never,
        });
        last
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
        let login = logins.iter_mut().find(|login| login.code == hash);
        let login = login.ok_or(NoSession::Unknown)?;
        match &login.used {
            Used::Never if login.made.elapsed() >= LINK_LASTS => Err(NoSession::Unknown),
            Used::Never => {
                login.used = Used::Once(Session {
                    hash: token_hash(session),
                    since: Instant::now(),
                    began: now,
                    streams: Arc::new(Semaphore::new(STREAMS)),
                });
                Ok(login.by)
            }
            Used::Once(first) => {
                login.used = Used::Twice {
                    began: first.began,
                    again: now,
                };
                Err(NoSession::Used)
            }
            Used::Twice { .. } => Err(NoSession::Used),
        }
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
    const TEN: Timestamp = Timestamp(NINE.0 + 3_600_000);
    const ELEVEN: Timestamp = Timestamp(TEN.0 + 3_600_000);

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

    /// A program reads the link and uses it before the person does. It uses it once more,
    /// so that the person is the third.
    #[tokio::test(start_paused = true)]
    async fn the_second_use_of_a_link_ends_its_session_and_no_use_takes_the_warning_away() {
        let sessions = Sessions::default();
        sessions.link(User, "code");
        assert_eq!(sessions.open("code", "of the program", NINE), Ok(User));
        // Also long after the two minutes.
        tokio::time::advance(Duration::from_secs(3_600)).await;
        for at in [TEN, ELEVEN] {
            assert_eq!(sessions.open("code", "s", at), Err(NoSession::Used));
            assert_eq!(sessions.person("of the program"), None);
            assert_eq!(sessions.person("s"), None);
        }
        // Nor does time.
        tokio::time::advance(SESSION_LASTS).await;
        let last = Last {
            began: NINE,
            again: Some(TEN),
        };
        assert_eq!(sessions.link(User, "next"), Some(last));
        assert_eq!(sessions.link(User, "the one after"), None);
        assert_eq!(sessions.open("code", "s", TEN), Err(NoSession::Unknown));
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
        let last = Last {
            began: NINE,
            again: None,
        };
        assert_eq!(sessions.link(User, "third"), Some(last));
        assert_eq!(sessions.person("s"), None);
        // Each person has a login of their own.
        assert_eq!(sessions.person("d"), Some(Driver));
        assert_eq!(sessions.person("nobody"), None);
    }
}
