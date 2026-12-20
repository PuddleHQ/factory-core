//! An alert with an end clears at that end, not a tick later.

mod common;
use common::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;

#[test]
fn a_rate_limit_alert_clears_when_the_limit_ends() {
    let mut sim = Sim::ready();
    sim.input(EventBody::GhRateLimited(GhRateLimited {
        repo: REPO.into(),
        status: 403,
        retry_after_s: Some(120),
        until: T0 + Span::secs(120),
    }));
    let stale = || {
        EventBody::AlertCleared(Alert {
            kind: AlertKind::GithubStale,
            subject: Subject::Repo { repo: REPO.into() },
            detail: "rate limited until 1797000120000".into(),
        })
    };

    let before_the_end = sim.wait(Span(119_999));
    let at_the_end = sim.wait(Span(1));

    assert_eq!(before_the_end, vec![]);
    assert_eq!(at_the_end, vec![stale()]);
}
