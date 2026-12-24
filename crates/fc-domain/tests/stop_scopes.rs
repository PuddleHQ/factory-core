//! Flow 4 §4, gate 1 with the scopes of a STOP that have a value: a host tag,
//! an area and a task class.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::{Binding, IdleReason};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::Board;
use fc_domain::*;
use serde_json::json;

const HOUR: Span = Span::hours(1);
const SIXTY_DAYS: Span = Span::hours(60 * 24);

/// One heartbeat less than `span`.
fn just_before(span: Span) -> Span {
    Span(span.0 - Span::secs(20).0)
}

fn tags(tags: &[&str]) -> Tags {
    tags.iter().map(ToString::to_string).collect()
}

fn host_tag(tag: &str) -> StopScope {
    StopScope::HostTag(tag.into())
}

fn area(area: &str) -> StopScope {
    StopScope::Area(area.into())
}

fn class(area: &str, required: &[&str]) -> StopScope {
    StopScope::TaskClass(TaskClass {
        kind: JobKind::Worker,
        area: area.into(),
        tags: tags(required),
    })
}

/// Sets a STOP that ends `span` after `T0`.
fn stop(sim: &mut Sim, scope: StopScope, span: Span) -> Vec<EventBody> {
    sim.input(EventBody::StopSet(StopSet {
        scope,
        until: T0 + span,
        reason: "maintenance".into(),
    }))
}

fn clear(sim: &mut Sim, scope: StopScope) -> Vec<EventBody> {
    sim.input(EventBody::StopCleared(StopCleared { scope }))
}

fn stopped(scope: StopScope, span: Span) -> Binding {
    Binding::Stop {
        scope,
        until: T0 + span,
    }
}

/// A row that names no file.
fn row(n: u64, area: &str, required: &[&str]) -> TaskCreated {
    let mut row = task(n, Priority::P2);
    row.footprint = Footprint {
        files: vec![],
        area: area.into(),
    };
    row.required_tags = tags(required);
    row
}

fn add(sim: &mut Sim, n: u64, area: &str, required: &[&str]) -> Vec<EventBody> {
    sim.input(EventBody::TaskCreated(row(n, area, required)))
}

/// What holds row `n` now, or `None` when it runs.
fn held(sim: &Sim, n: u64) -> Option<Binding> {
    let hold = sim.state.tasks[&TaskId(n)].held.clone();
    let now = hold.map(|hold| hold.binding);
    assert_eq!(now.is_none(), sim.task_state(n) == TaskState::Running);
    now
}

fn host_of(sim: &Sim, n: u64) -> String {
    let at = sim.current(n);
    sim.state.attempt(at).unwrap().host_id.0.clone()
}

fn host(sim: &mut Sim, id: &str, cores: u32, slots: u32, offered: &[&str]) {
    if !sim.state.hosts.contains_key(&HostId::from(id)) {
        sim.input(enrol_host(id));
    }
    let mut host = registration(id, cores, &[]);
    host.tags = tags(offered);
    host.runtimes = vec![runtime(true, slots)];
    sim.input(EventBody::HostRegistered(host));
}

/// `h1` with the tag `linux` and room for one worker, and `h2` with `linux`
/// and `gpu` and more free cores.
fn two_hosts() -> Sim {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 6, 4, &["linux"]);
    host(&mut sim, "h2", 32, 4, &["linux", "gpu"]);
    sim
}

/// T-1 in the area `core`, whose pull request 7 is red.
fn red_pr() -> Sim {
    let (mut sim, at) = Sim::running();
    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    sim.input(observed(observation(HEAD, Some(Conclusion::Failure))));
    sim
}

fn unstick(sim: &mut Sim, n: u64) -> Vec<EventBody> {
    sim.input(EventBody::TaskUnstuck(TaskUnstuck {
        task_id: TaskId(n),
        reason: "red PR".into(),
    }))
}

fn alerts_of(sim: &Sim, kind: AlertKind) -> Vec<Alert> {
    let alerts = sim.state.alerts.iter();
    alerts.filter(|alert| alert.kind == kind).cloned().collect()
}

// ---------- an area and a class ----------

#[test]
fn a_stop_on_an_area_holds_its_rows_and_no_other_one() {
    let mut sim = Sim::ready();
    stop(&mut sim, area("ui"), HOUR);

    let on_add = add(&mut sim, 1, "ui", &["linux"]);
    add(&mut sim, 2, "core", &["linux"]);
    add(&mut sim, 3, "", &["linux"]);

    let binding = stopped(area("ui"), HOUR);
    assert_eq!(
        on_add,
        [
            row_held(1, binding.clone()),
            fill_stopped(IdleReason::Stop, binding, 0)
        ]
    );
    assert_eq!([held(&sim, 2), held(&sim, 3)], [None, None]);
    sim.assert_replays();
}

#[test]
fn a_stop_on_an_area_holds_it_in_every_repo() {
    let mut sim = Sim::ready();
    sim.input(EventBody::RepoEnrolled(RepoEnrolled {
        repo: "acme/gadgets".into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    }));
    stop(&mut sim, area("ui"), HOUR);
    add(&mut sim, 1, "ui", &["linux"]);
    let mut other = row(2, "ui", &["linux"]);
    other.repo = "acme/gadgets".into();
    sim.input(EventBody::TaskCreated(other));

    let binding = Some(stopped(area("ui"), HOUR));
    assert_eq!([held(&sim, 1), held(&sim, 2)], [binding.clone(), binding]);
}

/// The class has all three parts: a row that differs in one is no part of it.
#[test]
fn a_stop_on_a_class_holds_the_rows_with_that_area_and_exactly_those_tags() {
    let mut sim = two_hosts();
    let scope = class("core", &["linux"]);
    stop(&mut sim, scope.clone(), HOUR);

    add(&mut sim, 1, "core", &["linux"]);
    add(&mut sim, 2, "ui", &["linux"]);
    add(&mut sim, 3, "core", &["linux", "gpu"]);
    add(&mut sim, 4, "core", &[]);

    assert_eq!(held(&sim, 1), Some(stopped(scope, HOUR)));
    assert_eq!([2, 3, 4].map(|n| held(&sim, n)), [None, None, None]);
}

/// Nobody passes a STOP by marking a task P0. No row is a fixer yet.
#[test]
fn each_scope_holds_a_p0_row_too_until_its_end_with_no_command() {
    for scope in [
        host_tag("linux"),
        area("core"),
        class("core", &["linux"]),
        StopScope::Hard,
    ] {
        let mut sim = Sim::ready();
        stop(&mut sim, scope.clone(), Span::mins(5));
        sim.input(add_task(1, Priority::P0));

        let before = sim.wait(just_before(Span::mins(5)));
        let waits = held(&sim, 1);
        sim.wait(Span::secs(20));

        assert_eq!(before, [], "{scope}");
        assert_eq!(waits, Some(stopped(scope, Span::mins(5))));
        assert_eq!(held(&sim, 1), None);
        sim.assert_replays();
    }
}

// ---------- a host tag ----------

#[test]
fn a_row_that_needs_no_stopped_tag_goes_to_another_host() {
    let mut free = two_hosts();
    add(&mut free, 1, "", &["linux"]);
    let mut sim = two_hosts();
    stop(&mut sim, host_tag("gpu"), HOUR);

    add(&mut sim, 1, "", &["linux"]);
    let on_second = add(&mut sim, 2, "", &["linux"]);
    add(&mut sim, 3, "", &["gpu"]);

    assert_eq!(host_of(&free, 1), "h2");
    assert_eq!(host_of(&sim, 1), "h1");
    // `h1` has no room for T-2, and `h2` has.
    let binding = stopped(host_tag("gpu"), HOUR);
    assert_eq!(
        on_second,
        [
            row_held(2, binding.clone()),
            fill_stopped(IdleReason::Stop, binding.clone(), 1)
        ]
    );
    assert_eq!(held(&sim, 3), Some(binding));
    clear(&mut sim, host_tag("gpu"));
    assert_eq!([2, 3].map(|n| host_of(&sim, n)), ["h2", "h2"]);
    sim.assert_replays();
}

/// A STOP is the reason only while the stopped host would take the row.
#[test]
fn a_stopped_host_that_could_not_take_the_row_is_not_what_holds_it() {
    let gpu = || stopped(host_tag("gpu"), HOUR);
    // (cores and slots of h1, cores and slots of h2, what holds T-3)
    let cases = [
        ((6, 1), (6, 1), no_slot(&["linux"])),
        ((6, 1), (6, 2), gpu()),
        ((6, 1), (32, 2), gpu()),
        ((6, 2), (6, 1), no_room()),
        ((6, 2), (6, 2), no_room()),
        ((6, 2), (32, 1), no_room()),
        ((6, 2), (32, 2), gpu()),
    ];
    for (one, two, binding) in cases {
        let mut sim = Sim::ready();
        host(&mut sim, "h1", one.0, one.1, &["linux"]);
        add(&mut sim, 1, "", &["linux"]);
        host(&mut sim, "h2", two.0, two.1, &["linux", "gpu"]);
        add(&mut sim, 2, "", &["linux"]);
        assert_eq!([1, 2].map(|n| host_of(&sim, n)), ["h1", "h2"]);
        stop(&mut sim, host_tag("gpu"), HOUR);

        add(&mut sim, 3, "", &["linux"]);

        assert_eq!(held(&sim, 3), Some(binding), "{one:?} {two:?}");
    }
}

/// A host that is silent takes nothing with a STOP and without one.
#[test]
fn a_silent_host_with_a_stopped_tag_holds_by_the_runtime() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 16, 4, &["linux", "gpu"]);
    stop(&mut sim, host_tag("gpu"), Span::hours(9));
    sim.advance(Span::mins(2)).tick();

    add(&mut sim, 1, "", &["linux"]);

    assert_eq!(held(&sim, 1), Some(no_slot(&["linux"])));
}

/// A host is out until the last of its STOPs ends, and one host is enough.
#[test]
fn the_binding_names_the_stop_whose_end_frees_the_first_host() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 16, 4, &["linux", "a", "b"]);
    host(&mut sim, "h2", 16, 4, &["linux", "c"]);
    stop(&mut sim, host_tag("a"), Span::mins(10));
    stop(&mut sim, host_tag("b"), Span::mins(30));
    stop(&mut sim, host_tag("c"), Span::mins(40));

    add(&mut sim, 1, "", &["linux"]);
    let first = held(&sim, 1);
    stop(&mut sim, host_tag("c"), Span::mins(20));
    let second = held(&sim, 1);
    sim.wait(Span::mins(20));

    assert_eq!(first, Some(stopped(host_tag("b"), Span::mins(30))));
    assert_eq!(second, Some(stopped(host_tag("c"), Span::mins(20))));
    assert_eq!(held(&sim, 1), None);
    assert_eq!(host_of(&sim, 1), "h2");
}

/// The end of the first STOP frees a host that is full, so the row still waits.
#[test]
fn a_stopped_host_without_room_is_not_the_one_named_while_another_has_room() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 6, 4, &["linux", "a"]);
    add(&mut sim, 1, "", &["linux"]);
    host(&mut sim, "h2", 16, 4, &["linux", "b"]);
    stop(&mut sim, host_tag("a"), Span::mins(10));
    stop(&mut sim, host_tag("b"), HOUR);

    add(&mut sim, 2, "", &["linux"]);
    let named = held(&sim, 2);
    sim.wait(Span::mins(11));

    assert_eq!(host_of(&sim, 1), "h1");
    assert_eq!(named, Some(stopped(host_tag("b"), HOUR)));
    assert_eq!(held(&sim, 2), named);
}

#[test]
fn what_runs_on_a_stopped_host_goes_on_and_its_pull_request_is_armed() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 16, 4, &["linux", "gpu"]);
    let at = sim.start_task(1);
    let on_stop: Vec<EventBody> = [host_tag("gpu"), area("core"), class("core", &["linux"])]
        .into_iter()
        .flat_map(|scope| stop(&mut sim, scope, HOUR))
        .collect();

    sim.input(finish_with_branch(at, HEAD));
    sim.input(pr_opened(7, HEAD));
    let on_green = sim.input(green(HEAD));

    assert_eq!(on_stop, []);
    assert_eq!(names(&on_green), ["lander.arm_requested"]);
    sim.assert_replays();
}

// ---------- reviews and `unstick` ----------

fn review_of_another_head(sim: &mut Sim) -> Vec<EventBody> {
    sim.boot(config_with_complex(None));
    let mut host = registration("h1", 16, &[]);
    host.tags = tags(&["linux", "gpu"]);
    sim.input(EventBody::HostRegistered(host));
    place_review(sim, head(7, HEAD)).1
}

/// Finished work lands: a review has no area, requires no tag and is no task.
#[test]
fn a_stop_on_an_area_or_a_class_holds_no_review() {
    let mut sim = Sim::ready();
    stop(&mut sim, area("core"), HOUR);
    stop(&mut sim, class("core", &["linux"]), HOUR);
    stop(&mut sim, class("", &[]), HOUR);

    let decisions = review_of_another_head(&mut sim);

    assert!(
        names(&decisions).contains(&"attempt.created"),
        "{decisions:?}"
    );
}

/// The STOP is there to free the host, and a review takes it as a worker does.
#[test]
fn a_stop_on_a_host_tag_sends_a_review_to_another_host_or_holds_it() {
    let mut sim = Sim::ready();
    stop(&mut sim, host_tag("gpu"), HOUR);

    let (job, _) = {
        review_of_another_head(&mut sim);
        active_review(&sim, 7).unwrap()
    };
    let waits = Board::of(&sim.state).held().next().unwrap().binding;
    host(&mut sim, "h2", 16, 4, &["linux"]);

    assert_eq!(waits, stopped(host_tag("gpu"), HOUR));
    let attempt = sim.state.attempt(at(job, 1)).unwrap();
    assert_eq!(attempt.host_id, HostId::from("h2"));
}

/// F4-J33: every STOP that applies to the row holds its `unstick`.
#[test]
fn an_unstick_waits_for_the_end_of_each_stop_on_its_row() {
    for scope in [host_tag("linux"), area("core"), class("core", &["linux"])] {
        let mut sim = red_pr();
        stop(&mut sim, scope.clone(), HOUR);

        let under_stop = unstick(&mut sim, 1);
        let at_the_end = clear(&mut sim, scope.clone());

        assert_eq!(under_stop, [row_held(1, stopped(scope, HOUR))]);
        assert!(names(&at_the_end).contains(&"attempt.created"));
        sim.assert_replays();
    }
}

#[test]
fn an_unstick_passes_a_stop_that_does_not_name_its_row() {
    let mut sim = red_pr();
    for scope in [host_tag("gpu"), area("ui"), class("ui", &["linux"])] {
        stop(&mut sim, scope, HOUR);
    }

    let decisions = unstick(&mut sim, 1);

    assert!(names(&decisions).contains(&"attempt.created"));
}

// ---------- two scopes on one row ----------

/// The row can go when the last of them ends, so that one is the reason, and
/// the end of the other one changes nothing.
#[test]
fn of_two_stops_on_a_row_the_one_that_ends_last_is_named() {
    let mut sim = Sim::ready();
    stop(&mut sim, StopScope::Hard, Span::mins(10));
    stop(&mut sim, area("core"), Span::mins(30));
    stop(&mut sim, host_tag("linux"), Span::mins(20));
    sim.input(add_task(1, Priority::P2));

    let first = held(&sim, 1);
    let first_ends = sim.wait(Span::mins(15));
    let cleared = clear(&mut sim, area("core"));
    let on_last_end = sim.wait(Span::mins(5));

    let last = stopped(host_tag("linux"), Span::mins(20));
    assert_eq!(first, Some(stopped(area("core"), Span::mins(30))));
    assert_eq!(first_ends, []);
    assert_eq!(
        cleared,
        [
            row_held(1, last.clone()),
            EventBody::FillStopped(FillStopped {
                idle_reason: IdleReason::Stop,
                binding: Some(last),
                held: [(binding::BindingKind::Stop, 1)].into(),
                waiting: [].into(),
                live_attempts: 0,
            })
        ]
    );
    assert!(names(&on_last_end).contains(&"attempt.created"));
    sim.assert_replays();
}

#[test]
fn of_two_stops_with_one_end_the_wider_one_is_named_whichever_came_first() {
    let scopes = [
        StopScope::Hard,
        host_tag("linux"),
        area("core"),
        class("core", &["linux"]),
    ];
    for (i, wide) in scopes.iter().enumerate() {
        for narrow in &scopes[i + 1..] {
            for order in [[wide, narrow], [narrow, wide]] {
                let mut sim = Sim::ready();
                for scope in order {
                    stop(&mut sim, scope.clone(), HOUR);
                }
                sim.input(add_task(1, Priority::P2));

                assert_eq!(held(&sim, 1), Some(stopped(wide.clone(), HOUR)));
            }
        }
    }
}

// ---------- the alerts ----------

/// The row could run on the host once the STOP ends, so nobody is asked for a
/// host.
#[test]
fn a_stop_on_the_only_host_is_no_unfittable_row_and_no_idle_factory() {
    let mut sim = Sim::ready();
    stop(&mut sim, host_tag("linux"), Span::hours(5));
    sim.input(add_task(1, Priority::P2));

    let during = sim.wait(just_before(Span::hours(5)));

    assert_eq!(during, []);
    assert_eq!(sim.state.alerts, []);
}

/// The run of T-`n` ends with the pull request 6 + `n`, whose check is `ci`.
fn shows_pr(sim: &mut Sim, n: u64, ci: Option<Conclusion>) {
    let sha = format!("{n:040}");
    let branch = format!("task/T-{n}");
    let payload = worker_payload(&json!({
        "outcome": "finish",
        "branch": {"name": branch, "head_sha": sha},
        "pr": {"title": "do the thing", "body_md": "done"}
    }));
    let at = sim.current(n);
    sim.input(result(at, payload, Some(attestation(&branch, &sha))));
    sim.input(EventBody::PrOpened(PrReadBack {
        task_id: TaskId(n),
        repo: REPO.into(),
        number: 6 + n,
        head_sha: sha.clone(),
    }));
    let mut seen = observation(&sha, ci);
    seen.pr = 6 + n;
    sim.input(observed(seen));
}

/// GitHub shows that the pull request of T-`n` changes `files`.
fn shows_files(sim: &mut Sim, n: u64, ci: Option<Conclusion>, files: &[&str]) {
    let mut seen = observation(&format!("{n:040}"), ci);
    seen.pr = 6 + n;
    seen.changed_files = Some(files.iter().map(ToString::to_string).collect());
    sim.input(observed(seen));
}

/// T-1 in the area `ui` waits after a death, and its open pull request holds
/// `src/a.rs`. T-2 and T-3 of another area name that file.
fn behind_a_stopped_holder(until: Span) -> Sim {
    let mut sim = red_pr();
    unstick(&mut sim, 1);
    let mut seen = observation(HEAD, Some(Conclusion::Failure));
    seen.changed_files = Some(vec!["src/a.rs".into()]);
    sim.input(observed(seen));
    stop(&mut sim, area("core"), until);
    let at = sim.current(1);
    sim.start(at);
    sim.input(death(at, Cause::Network));
    for n in [2, 3] {
        let mut waits = row(n, "ui", &["linux"]);
        waits.footprint.files = vec!["src/a.rs".into()];
        sim.input(EventBody::TaskCreated(waits));
    }
    sim
}

/// The STOP blocks launches only, so what the row holds stays held. The end of
/// the STOP is the end of the wait behind it, so nobody is asked for anything.
#[test]
fn a_row_behind_a_stopped_one_waits_for_it_and_raises_nothing_before_the_end() {
    let mut sim = behind_a_stopped_holder(Span::hours(5));
    sim.wait(Span::mins(10));
    let holder = held(&sim, 1);
    let behind = held(&sim, 2);
    let cited = sim.state.fill.binding.clone();
    sim.wait(just_before(Span::mins(290)));
    let alerts = alerts_of(&sim, AlertKind::Idle);
    sim.wait(Span::secs(20));

    let file = Binding::Overlap {
        file: "src/a.rs".into(),
        task_id: TaskId(1),
        files_unknown: false,
    };
    assert_eq!(holder, Some(stopped(area("core"), Span::hours(5))));
    assert_eq!(behind, Some(file.clone()));
    assert_eq!(cited, Some(file));
    assert_eq!(alerts, []);
    assert_eq!(held(&sim, 1), None);
    sim.assert_replays();
}

/// What `idle` says when it stands, and the reason that it names.
fn idle_of(sim: &Sim) -> Vec<String> {
    let idle = alerts_of(sim, AlertKind::Idle);
    idle.into_iter().map(|alert| alert.detail).collect()
}

/// Nothing runs from `T0` on. No `idle` stands before 2 h, and then this one.
fn assert_idle_after_2_h(mut sim: Sim, reason: &str, case: &str) {
    sim.wait(just_before(Span::hours(2)));
    let before = idle_of(&sim);
    sim.wait(Span::mins(1));

    let detail = format!("nothing runs since 1797000000000: {reason}");
    assert_eq!(before, Vec::<String>::new(), "{case}");
    assert_eq!(idle_of(&sim), [detail], "{case}");
}

/// Waits 60 days for `docs`, with one row that the STOP holds.
fn stop_the_docs(sim: &mut Sim) {
    stop(sim, area("docs"), SIXTY_DAYS);
    add(sim, 9, "docs", &["linux"]);
}

/// The user knows the end of the wait in `docs`. The other row waits for
/// somebody, and nobody would know.
#[test]
fn a_row_under_a_scoped_stop_hides_no_row_that_waits_for_somebody() {
    let mut decision = Sim::ready();
    stop_the_docs(&mut decision);
    let mut asks = row(1, "core", &["linux"]);
    asks.needs = vec!["D-1".into()];
    decision.input(EventBody::TaskCreated(asks));
    assert_idle_after_2_h(decision, "stop", "a decision");

    let mut no_host = Sim::ready();
    stop_the_docs(&mut no_host);
    add(&mut no_host, 1, "core", &["linux", "gpu"]);
    assert_idle_after_2_h(no_host, "stop", "a host with the tag");

    let mut file = red_pr();
    let mut seen = observation(HEAD, Some(Conclusion::Failure));
    seen.changed_files = Some(vec!["src/a.rs".into()]);
    file.input(observed(seen));
    stop_the_docs(&mut file);
    let mut waits = row(2, "ui", &["linux"]);
    waits.footprint.files = vec!["src/a.rs".into()];
    file.input(EventBody::TaskCreated(waits));
    assert_idle_after_2_h(file, "stop", "the file of a red pull request");
}

/// A row that waits in no queue is open too.
#[test]
fn a_row_under_a_scoped_stop_hides_no_row_that_is_blocked_or_at_its_pull_request() {
    let mut blocked = Sim::ready();
    let at = blocked.start_row(row(1, "core", &["linux"]));
    let hold = json!({
        "outcome": "hold",
        "hold": {"reason": "not-reproducible", "check": {"kind": "ci_job", "name": "ci"}}
    });
    blocked.input(result(at, worker_payload(&hold), None));
    stop_the_docs(&mut blocked);
    assert!(matches!(blocked.task_state(1), TaskState::Blocked { .. }));
    assert_idle_after_2_h(blocked, "stop", "a blocked row");

    let mut endless = Sim::ready();
    endless.start_row(row(1, "core", &["linux"]));
    shows_pr(&mut endless, 1, None);
    stop_the_docs(&mut endless);
    assert_idle_after_2_h(endless, "stop", "a check that never ends");
}

/// T-3 names two files, and its binding names the first. The row in `docs` has
/// it, with an end ahead. The other is in a pull request whose check never ends.
#[test]
fn the_second_file_of_a_row_counts_too() {
    let mut sim = Sim::ready();
    for (n, area, ci, file) in [
        (1, "docs", Some(Conclusion::Failure), "src/a.rs"),
        (2, "core", None, "src/b.rs"),
    ] {
        sim.start_row(row(n, area, &["linux"]));
        shows_pr(&mut sim, n, ci);
        shows_files(&mut sim, n, ci, &[file]);
    }
    stop(&mut sim, area("docs"), SIXTY_DAYS);
    unstick(&mut sim, 1);
    let mut both = row(3, "ui", &["linux"]);
    both.footprint.files = vec!["src/a.rs".into(), "src/b.rs".into()];
    sim.input(EventBody::TaskCreated(both));

    let first = Binding::Overlap {
        file: "src/a.rs".into(),
        task_id: TaskId(1),
        files_unknown: false,
    };
    assert_eq!(held(&sim, 3), Some(first));
    assert_idle_after_2_h(sim, "limit", "the second file");
}

/// T-1 is older than the row that has its file.
#[test]
fn a_row_goes_on_with_every_row_that_it_waits_for() {
    let mut chain = Sim::ready();
    stop_the_docs(&mut chain);
    for (n, dep) in [(1, 9), (2, 1)] {
        let mut waits = row(n, "core", &["linux"]);
        waits.deps = vec![Edge::done(TaskId(dep))];
        chain.input(EventBody::TaskCreated(waits));
    }
    let mut older = Sim::ready();
    older.start_row(row(5, "docs", &["linux"]));
    shows_pr(&mut older, 5, Some(Conclusion::Failure));
    shows_files(&mut older, 5, Some(Conclusion::Failure), &["src/a.rs"]);
    stop(&mut older, area("docs"), SIXTY_DAYS);
    unstick(&mut older, 5);
    let mut waits = row(1, "core", &["linux"]);
    waits.footprint.files = vec!["src/a.rs".into()];
    older.input(EventBody::TaskCreated(waits));

    for mut sim in [chain, older] {
        sim.wait(Span::hours(3));
        assert_eq!(idle_of(&sim), Vec::<String>::new());
    }
}

/// T-2 waits for T-9 in `docs`, and for T-1 or a decision.
#[test]
fn a_dep_with_an_end_hides_no_other_one_and_no_decision() {
    let waits_for = |deps: &[u64], needs: &[&str]| {
        let mut waits = row(2, "ui", &["linux"]);
        waits.deps = deps.iter().map(|n| Edge::done(TaskId(*n))).collect();
        waits.needs = needs.iter().map(|d| (*d).into()).collect();
        EventBody::TaskCreated(waits)
    };
    let mut at_its_pr = Sim::ready();
    at_its_pr.start_row(row(1, "core", &["linux"]));
    shows_pr(&mut at_its_pr, 1, None);
    stop_the_docs(&mut at_its_pr);
    at_its_pr.input(waits_for(&[1, 9], &[]));
    assert_idle_after_2_h(at_its_pr, "stop", "a dep at its pull request");

    let mut dropped = Sim::ready();
    stop_the_docs(&mut dropped);
    add(&mut dropped, 1, "docs", &["linux"]);
    dropped.input(waits_for(&[1, 9], &[]));
    dropped.input(EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(1),
        reason: "not needed".into(),
    }));
    assert_idle_after_2_h(dropped, "stop", "a dep that nobody will do");

    let mut decision = Sim::ready();
    stop_the_docs(&mut decision);
    decision.input(waits_for(&[9], &["D-1"]));
    assert_idle_after_2_h(decision, "stop", "a decision behind a dep");
}

/// `h1` alone has the tag `gpu`, and T-1 is green but for its review.
fn waits_for_its_review() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    host(&mut sim, "h1", 16, 4, &["linux", "gpu"]);
    sim.input(requiring(&["ci", "review"]));
    sim.start_row(row(1, "core", &["linux"]));
    stop(&mut sim, host_tag("gpu"), SIXTY_DAYS);
    shows_pr(&mut sim, 1, Some(Conclusion::Success));
    assert!(active_review(&sim, 7).is_some());
    sim
}

/// The end of the STOP brings the review, and the review the merge.
#[test]
fn a_pull_request_that_waits_for_a_stopped_review_has_an_end() {
    let mut sim = waits_for_its_review();

    sim.wait(Span::hours(5));

    assert_eq!(idle_of(&sim), Vec::<String>::new());
}

/// The review still waits, and its verdict would not land the head any more.
#[test]
fn a_stopped_review_hides_no_pull_request_that_needs_more_than_it() {
    let sha = format!("{:040}", 1);
    let mut red = waits_for_its_review();
    red.input(observed(observation(&sha, Some(Conclusion::Failure))));
    let mut draft = waits_for_its_review();
    let mut seen = observation(&sha, Some(Conclusion::Success));
    seen.draft = true;
    draft.input(observed(seen));

    for (sim, case) in [(red, "red"), (draft, "a draft")] {
        assert!(active_review(&sim, 7).is_some(), "{case}");
        assert_idle_after_2_h(sim, "stop", case);
    }
}

/// The pass cites the STOP, which holds two rows. The pool holds one, and it is
/// the wait of the whole factory.
#[test]
fn a_pool_with_a_known_reset_holds_idle_back_whatever_the_pass_cites() {
    let mut sim = Sim::ready_on_subscription();
    stop_the_docs(&mut sim);
    add(&mut sim, 8, "docs", &["linux"]);
    let mut full = sample(95, 10, T0);
    if let EventBody::UsageSampled(sampled) = &mut full {
        sampled.five_h.resets_at = Some(T0 + Span::hours(5));
    }
    sim.input(full);
    add(&mut sim, 1, "core", &["linux"]);
    let mut asks = row(2, "ui", &["linux"]);
    asks.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(asks));

    sim.wait(just_before(Span::hours(5)));

    let cited = sim.state.fill.binding.clone();
    assert_eq!(cited, Some(stopped(area("docs"), SIXTY_DAYS)));
    assert_eq!(idle_of(&sim), Vec::<String>::new());
}

/// The same with a stopped `unstick`, which waits outside the queue: nothing
/// is a candidate then.
#[test]
fn a_stopped_unstick_hides_no_row_that_waits_for_a_decision() {
    let mut sim = red_pr();
    stop(&mut sim, area("core"), SIXTY_DAYS);
    unstick(&mut sim, 1);
    let mut asks = row(2, "ui", &["linux"]);
    asks.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(asks));

    assert_idle_after_2_h(sim, "shortage", "beside an unstick");
}

/// The user set the wait and its end, so nobody has to say it.
#[test]
fn a_factory_whose_only_rows_wait_for_a_scoped_stop_is_not_idle() {
    let mut queued = Sim::ready();
    stop_the_docs(&mut queued);
    let mut unsticks = red_pr();
    stop(&mut unsticks, area("core"), SIXTY_DAYS);
    unstick(&mut unsticks, 1);

    let mut review = Sim::ready();
    stop(&mut review, host_tag("gpu"), SIXTY_DAYS);
    review_of_another_head(&mut review);

    for mut sim in [queued, unsticks, review] {
        sim.wait(Span::hours(3));
        assert_eq!(Board::of(&sim.state).held().count(), 1);
        assert_eq!(idle_of(&sim), Vec::<String>::new());
    }
}

/// A hard STOP is one wait for the whole factory, also when the STOP that a
/// row names is another one, because it ends later (F4-J55).
#[test]
fn a_hard_stop_holds_idle_back_whichever_stop_the_rows_name() {
    let mut sim = Sim::ready();
    stop(&mut sim, StopScope::Hard, Span::hours(5));
    stop_the_docs(&mut sim);
    let mut asks = row(1, "core", &["linux"]);
    asks.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(asks));

    sim.wait(just_before(Span::hours(5)));
    let cited = sim.state.fill.binding.clone();
    sim.wait(Span::secs(20));
    sim.wait(just_before(Span::hours(2)));
    let early = idle_of(&sim);
    sim.wait(Span::secs(20));

    assert_eq!(cited, Some(stopped(area("docs"), SIXTY_DAYS)));
    assert_eq!(early, Vec::<String>::new());
    assert_eq!(idle_of(&sim), ["nothing runs since 1797018000000: stop"]);
}

/// The STOP ended while the core was down, 8 h long from 1 h after `T0`. Without
/// a STOP nobody knew an end, and that time counts.
#[test]
fn the_2_h_of_idle_start_at_the_boot_when_an_end_was_ahead_as_the_core_went_down() {
    let boots = |has_stop: bool| {
        let mut sim = Sim::ready();
        if has_stop {
            stop(&mut sim, StopScope::Hard, Span::hours(4));
        }
        add(&mut sim, 1, "core", &["linux", "gpu"]);
        sim.wait(Span::hours(1));
        sim.advance(Span::hours(8)).boot(config(None));
        let at_the_boot = idle_of(&sim);
        sim.input(register("h1", 16, &[]));
        sim.wait(just_before(Span::hours(2)));
        let before = idle_of(&sim);
        sim.wait(Span::secs(20));
        sim.assert_replays();
        (at_the_boot, before, idle_of(&sim))
    };
    let since = |ms| vec![format!("nothing runs since {ms}: limit")];

    let from_the_boot = 1_797_000_000_000_i64 + 9 * 3_600_000;
    assert_eq!(boots(true), (vec![], vec![], since(from_the_boot)));
    let from_the_start = since(1_797_000_000_000);
    let all_the_time = [(); 3].map(|()| from_the_start.clone());
    assert_eq!(boots(false), all_the_time.into());
}

/// T-1 fits on `h1` alone, which has a stopped tag that the row does not
/// require. T-2 waits for a decision.
/// While `h1` is away the reason is `limit`, and after it `stop` again.
#[test]
fn a_host_that_comes_and_goes_under_a_stop_leaves_the_factory_idle() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 16, 4, &["linux", "gpu"]);
    stop(&mut sim, host_tag("gpu"), SIXTY_DAYS);
    add(&mut sim, 1, "core", &["linux"]);
    let mut asks = row(2, "ui", &["linux"]);
    asks.needs = vec!["D-1".into()];
    sim.input(EventBody::TaskCreated(asks));

    let mut seen = Vec::new();
    for _ in 0..3 {
        sim.wait(Span::mins(98));
        seen.push(idle_of(&sim));
        sim.advance(Span::mins(2)).tick();
        seen.push(idle_of(&sim));
        sim.input(heartbeat("h1"));
    }

    let limit = vec!["nothing runs since 1797000000000: limit".to_owned()];
    let stop = vec!["nothing runs since 1797000000000: stop".to_owned()];
    let expected = [vec![], vec![], stop.clone(), limit.clone(), stop, limit];
    assert_eq!(seen, expected);
}

/// The head of T-1 is green, and the landing STOP came before the core armed it.
fn held_by_a_landing_stop() -> Sim {
    let mut sim = Sim::ready();
    sim.start_row(row(1, "core", &["linux"]));
    stop(&mut sim, StopScope::Landing, SIXTY_DAYS);
    shows_pr(&mut sim, 1, Some(Conclusion::Success));
    sim
}

/// The core armed the head of T-1 before the STOP, and now takes it out.
fn taken_out_by_a_landing_stop() -> Sim {
    let mut sim = Sim::ready();
    sim.start_row(row(1, "core", &["linux"]));
    shows_pr(&mut sim, 1, Some(Conclusion::Success));
    sim.input(armed(&format!("{:040}", 1)));
    stop(&mut sim, StopScope::Landing, SIXTY_DAYS);
    sim
}

/// A green head merges when the landing STOP ends.
#[test]
fn a_pull_request_that_waits_for_a_landing_stop_alone_has_an_end() {
    let mut with_a_dep = held_by_a_landing_stop();
    let mut waits = row(2, "ui", &["linux"]);
    waits.deps = vec![Edge::done(TaskId(1))];
    with_a_dep.input(EventBody::TaskCreated(waits));
    let mut is_out = taken_out_by_a_landing_stop();
    is_out.input(EventBody::LanderDisarmed(LanderDisarm {
        pr: pr(7),
        head_sha: format!("{:040}", 1),
        reason: DisarmReason::LandingStop,
    }));

    for mut sim in [held_by_a_landing_stop(), with_a_dep, is_out] {
        sim.wait(Span::hours(3));
        assert_eq!(idle_of(&sim), Vec::<String>::new());
    }
}

/// In the second case GitHub never shows that the head is out.
#[test]
fn a_landing_stop_hides_no_red_pull_request() {
    for (mut sim, case) in [
        (held_by_a_landing_stop(), "held"),
        (taken_out_by_a_landing_stop(), "still being taken out"),
    ] {
        let sha = format!("{:040}", 1);
        sim.input(observed(observation(&sha, Some(Conclusion::Failure))));
        assert_idle_after_2_h(sim, "shortage", case);
    }
}

/// `fill.stopped` lists the rows that had the places in its first pass. T-1
/// was one, and the STOP holds it since it died. The two that have them now
/// wait for checks that never end.
#[test]
fn a_row_that_left_its_place_in_the_area_is_no_end_for_those_that_wait_for_one() {
    let mut sim = Sim::ready();
    sim.start_row(row(1, "ui", &["linux"]));
    sim.start_row(row(2, "ui", &[]));
    for n in [3, 4, 5] {
        add(&mut sim, n, "ui", &[]);
    }
    stop(&mut sim, class("ui", &["linux"]), SIXTY_DAYS);
    sim.input(death(sim.current(1), Cause::Network));
    sim.start(sim.current(3));
    shows_pr(&mut sim, 2, None);
    shows_pr(&mut sim, 3, None);
    let cited = sim.state.fill.binding.clone();

    let first = Binding::AreaCap {
        area: "ui".into(),
        running: [TaskId(1), TaskId(2)].into(),
    };
    assert_eq!(cited, Some(first));
    assert_idle_after_2_h(sim, "limit", "the places of the area");
}

/// T-4 waits for a file of T-1. T-1 waits for a place, because it died and T-3
/// took its own. The rows with the places wait for the end of the STOP.
#[test]
fn a_row_behind_one_that_waits_for_a_place_has_the_end_of_that_place() {
    let mut sim = Sim::ready();
    sim.start_row(row(1, "ui", &[]));
    shows_pr(&mut sim, 1, Some(Conclusion::Failure));
    let mut seen = observation(&format!("{:040}", 1), Some(Conclusion::Failure));
    seen.changed_files = Some(vec!["src/a.rs".into()]);
    sim.input(observed(seen));
    unstick(&mut sim, 1);
    sim.start(sim.current(1));
    sim.start_row(row(2, "ui", &["linux"]));
    add(&mut sim, 3, "ui", &["linux"]);
    sim.input(death(sim.current(1), Cause::Network));
    sim.start(sim.current(3));
    let until = Span::hours(5);
    stop(&mut sim, class("ui", &["linux"]), until);
    for n in [2, 3] {
        shows_pr(&mut sim, n, Some(Conclusion::Failure));
        let mut seen = observation(&format!("{n:040}"), Some(Conclusion::Failure));
        seen.pr = 6 + n;
        seen.changed_files = Some(vec![]);
        sim.input(observed(seen));
        unstick(&mut sim, n);
    }
    let mut waits = row(4, "core", &[]);
    waits.footprint.files = vec!["src/a.rs".into()];
    sim.input(EventBody::TaskCreated(waits));

    sim.wait(just_before(until));

    let place = Binding::AreaCap {
        area: "ui".into(),
        running: [TaskId(2), TaskId(3)].into(),
    };
    let file = Binding::Overlap {
        file: "src/a.rs".into(),
        task_id: TaskId(1),
        files_unknown: false,
    };
    assert_eq!(held(&sim, 1), Some(place));
    assert_eq!(held(&sim, 4), Some(file));
    assert_eq!(idle_of(&sim), Vec::<String>::new());
}

/// Both places of the area are taken by rows whose `unstick` a STOP holds.
#[test]
fn a_place_in_an_area_behind_a_stopped_unstick_raises_nothing_before_the_end() {
    let mut sim = Sim::ready();
    for n in [1, 2] {
        sim.start_row(row(n, "ui", &["linux"]));
        shows_pr(&mut sim, n, Some(Conclusion::Failure));
    }
    let until = Span::hours(5);
    stop(&mut sim, class("ui", &["linux"]), until);
    unstick(&mut sim, 1);
    unstick(&mut sim, 2);
    add(&mut sim, 3, "ui", &[]);

    sim.wait(just_before(until));

    let full = Binding::AreaCap {
        area: "ui".into(),
        running: [TaskId(1), TaskId(2)].into(),
    };
    assert_eq!(sim.state.fill.binding, Some(full));
    assert_eq!(alerts_of(&sim, AlertKind::Idle), []);
}

/// The time under a STOP is not one in which smaller rows took the room.
#[test]
fn the_wait_for_room_starts_again_after_a_stop() {
    let mut sim = Sim::ready();
    host(&mut sim, "h1", 6, 4, &["linux"]);
    sim.start_row(row(1, "", &["linux"]));
    add(&mut sim, 2, "ui", &["linux"]);
    let since = |sim: &Sim| {
        let hold = sim.state.tasks[&TaskId(2)].held.clone();
        hold.unwrap().no_room_since
    };
    let first = since(&sim);

    sim.wait(Span::mins(1));
    stop(&mut sim, area("ui"), Span::mins(10));
    let under_stop = since(&sim);
    sim.wait(Span::mins(1));
    clear(&mut sim, area("ui"));

    assert_eq!(first, Some(T0));
    assert_eq!(under_stop, None);
    assert_eq!(since(&sim), Some(T0 + Span::mins(2)));
}

// ---------- the log ----------

#[test]
fn a_stop_stored_before_the_scopes_with_a_value_reads_the_same() {
    for (event_type, scope, rest) in [
        ("stop.set", "hard", json!({"until": 7, "reason": "r"})),
        ("stop.set", "landing", json!({"until": 7, "reason": "r"})),
        ("stop.cleared", "hard", json!({})),
        ("stop.cleared", "landing", json!({})),
    ] {
        let mut payload = rest;
        payload["scope"] = json!(scope);
        let stored = |version| json!({"type": event_type, "version": version, "payload": payload});

        let old: EventBody = serde_json::from_value(stored(1)).unwrap();

        assert_eq!(serde_json::to_value(&old).unwrap(), stored(2));
    }
}

#[test]
fn a_scope_with_a_value_has_one_stored_form() {
    for (scope, form) in [
        (host_tag("gpu"), json!({"host-tag": "gpu"})),
        (area("ui"), json!({"area": "ui"})),
        (
            class("ui", &["linux", "gpu"]),
            json!({"task-class": {"kind": "worker", "area": "ui", "tags": ["gpu", "linux"]}}),
        ),
    ] {
        let set = EventBody::StopSet(StopSet {
            scope: scope.clone(),
            until: Timestamp(7),
            reason: "r".into(),
        });
        let cleared = EventBody::StopCleared(StopCleared { scope });
        let stored = [
            json!({"type": "stop.set", "version": 2,
                   "payload": {"scope": form, "until": 7, "reason": "r"}}),
            json!({"type": "stop.cleared", "version": 2, "payload": {"scope": form}}),
        ];
        for (body, stored) in [set, cleared].into_iter().zip(stored) {
            assert_eq!(serde_json::to_value(&body).unwrap(), stored);
            assert_eq!(serde_json::from_value::<EventBody>(stored).unwrap(), body);
        }
    }
}

/// A clear and a second `set` are about one scope with its value.
#[test]
fn each_value_of_a_scope_is_a_stop_of_its_own() {
    let mut sim = Sim::ready();
    stop(&mut sim, area("ui"), Span::mins(2));
    stop(&mut sim, area("core"), HOUR);
    stop(&mut sim, class("core", &["linux"]), HOUR);
    sim.advance(Span::mins(2));
    stop(&mut sim, area("core"), Span::hours(2));
    clear(&mut sim, class("core", &["linux"]));

    // The one on `ui` ends at this time, and the next STOP takes it out of the
    // state.
    let core = state::Stop {
        scope: area("core"),
        since: T0,
        until: T0 + Span::hours(2),
        reason: "maintenance".into(),
    };
    assert_eq!(sim.state.stops, [core]);
    sim.assert_replays();
}
