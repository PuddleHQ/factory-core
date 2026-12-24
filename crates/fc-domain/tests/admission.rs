//! §1.3 and J56: a class is admitted on the p90 of its measured peaks once
//! it has 5 of them, and on the per-kind default before that.

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::binding::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::placement::{Board, Candidate};
use fc_domain::*;
use serde_json::json;

fn sampled(at: AttemptRef, cores_milli: u32, ram_mb: u64, disk_mb: u64) -> EventBody {
    EventBody::ResourceSampled(ResourceSampled {
        host_id: "h1".into(),
        at,
        usage: Size {
            cores_milli,
            ram_mb,
            disk_mb,
        },
    })
}

fn finish(sim: &mut Sim, at: AttemptRef) -> Vec<EventBody> {
    sim.input(result(
        at,
        worker_payload(&json!({"outcome": "finish"})),
        None,
    ))
}

/// Runs task `n` to `done` with the samples given, and returns the size its
/// reservation was charged with.
fn run(sim: &mut Sim, n: u64, samples: &[(u32, u64, u64)]) -> Size {
    let at = sim.start_task(n);
    for &(cores, ram, disk) in samples {
        sim.input(sampled(at, cores, ram, disk));
    }
    let size = charged_size(sim, at);
    finish(sim, at);
    size
}

fn charged_size(sim: &Sim, at: AttemptRef) -> Size {
    sim.state
        .attempt(at)
        .and_then(|a| a.reservation.as_ref())
        .expect("charged")
        .size
}

#[test]
fn a_class_is_sized_by_the_default_until_five_peaks_then_by_their_p90() {
    let mut sim = Sim::ready();
    let samples = [
        (1_000, 900, 100),
        (2_500, 700, 300),
        (500, 3_000, 200),
        (1_500, 1_200, 50),
    ];
    for (n, sample) in (1..).zip(samples) {
        assert_eq!(run(&mut sim, n, &[sample]), WORKER_SIZE);
    }
    // Two samples of one run: the peak is the larger value per dimension.
    assert_eq!(
        run(&mut sim, 5, &[(800, 2_000, 10), (1_200, 400, 400)]),
        WORKER_SIZE
    );

    let sixth = sim.start_task(6);

    assert_eq!(
        sim.state.peaks_of(&worker_class()),
        [
            Size {
                cores_milli: 1_000,
                ram_mb: 900,
                disk_mb: 100
            },
            Size {
                cores_milli: 2_500,
                ram_mb: 700,
                disk_mb: 300
            },
            Size {
                cores_milli: 500,
                ram_mb: 3_000,
                disk_mb: 200
            },
            Size {
                cores_milli: 1_500,
                ram_mb: 1_200,
                disk_mb: 50
            },
            Size {
                cores_milli: 1_200,
                ram_mb: 2_000,
                disk_mb: 400
            },
        ]
    );
    // The nearest rank of the 90th percentile of five values is the fifth.
    assert_eq!(
        charged_size(&sim, sixth),
        Size {
            cores_milli: 2_500,
            ram_mb: 3_000,
            disk_mb: 400,
        }
    );
}

#[test]
fn the_p90_is_taken_over_the_last_twenty_peaks_per_dimension() {
    let mut sim = Sim::ready();
    for n in 1..=21u64 {
        let cores = u32::try_from(n).expect("n is at most 21") * 100;
        run(&mut sim, n, &[(cores, n * 10, (22 - n) * 100)]);
    }

    let next = sim.start_task(22);

    assert_eq!(sim.state.peaks_of(&worker_class()).len(), 20);
    // Task 1 dropped out. Of tasks 2 to 21 the 18th smallest value of each
    // dimension: cores 200..2100, RAM 20..210, disk 2000 down to 100.
    assert_eq!(
        charged_size(&sim, next),
        Size {
            cores_milli: 1_900,
            ram_mb: 190,
            disk_mb: 1_800,
        }
    );
}

#[test]
fn a_run_with_no_resource_sample_adds_no_peak() {
    let mut sim = Sim::ready();
    for n in 1..=4 {
        run(&mut sim, n, &[(1_000, 1_000, 1_000)]);
    }
    run(&mut sim, 5, &[]);

    let next = sim.start_task(6);

    assert_eq!(sim.state.peaks_of(&worker_class()).len(), 4);
    assert_eq!(charged_size(&sim, next), WORKER_SIZE);
}

#[test]
fn a_measured_size_binds_admission_on_the_host() {
    let mut sim = Sim::ready();
    for n in 1..=5 {
        run(&mut sim, n, &[(7_000, 1_024, 1_024)]);
    }

    // h1 has 12 cores and 4 slots. Measured at 7 cores a row, one fits.
    sim.input(register("h1", 12, &[]));
    sim.start_task(6);
    sim.input(add_task(7, Priority::P2));

    assert_eq!(sim.task_state(7), queued(None));
    assert_eq!(
        Board::of(&sim.state).place(&Candidate::Row(&sim.state.tasks[&TaskId(7)])),
        Err(Binding::Reservation {
            size: Size {
                cores_milli: 7_000,
                ram_mb: 1_024,
                disk_mb: 1_024
            },
            tags: ["linux".to_owned()].into(),
        })
    );
}

#[test]
fn a_class_measured_beyond_every_host_raises_the_unfittable_alert() {
    let mut sim = Sim::ready();
    for n in 1..=5 {
        run(&mut sim, n, &[(20_000, 1_024, 1_024)]);
    }
    sim.input(register("h1", 3, &[]));

    let decisions = sim.input(add_task(6, Priority::P2));

    let too_large = Binding::Reservation {
        size: Size {
            cores_milli: 20_000,
            ram_mb: 1_024,
            disk_mb: 1_024,
        },
        tags: ["linux".to_owned()].into(),
    };
    assert_eq!(
        decisions,
        vec![
            row_held(6, too_large.clone()),
            fill_stopped(IdleReason::Limit, too_large, 0),
            alert(
                AlertKind::Unfittable,
                Subject::Task { task_id: TaskId(6) },
                "no registered host has the tags and the capacity",
            ),
        ]
    );
}

/// The measured size of the runs, on one host with `free_gb` of free disk that
/// then registers again with `then_gb`.
fn size_after(free_gb: u64, then_gb: u64, peak: (u32, u64, u64)) -> Size {
    let mut sim = Sim::ready();
    let with_free = |gb| {
        let mut host = registration("h1", 16, &[]);
        host.resources.disk_gb_free = gb;
        host.properties.load_ceiling_pct = Some(80);
        EventBody::HostRegistered(host)
    };
    sim.input(with_free(free_gb));
    for n in 1..=5 {
        run(&mut sim, n, &[peak]);
    }
    sim.input(with_free(then_gb));
    let at = sim.start_task(6);
    sim.assert_replays();
    charged_size(&sim, at)
}

/// A class of runs that take more than the host has would fit it never again.
/// The host is read as it is now: its free disk goes down as it works.
#[test]
fn a_measured_class_takes_at_most_the_whole_of_a_host_as_it_is_now() {
    let size = |cores_milli, ram_mb, disk_mb| Size {
        cores_milli,
        ram_mb,
        disk_mb,
    };

    let worktrees = (1_000, 1_024, 60 * 1_024);
    assert_eq!(size_after(50, 49, worktrees), size(1_000, 1_024, 40_140));
    assert_eq!(size_after(50, 100, worktrees), size(1_000, 1_024, 61_440));
    let no_bound = (u32::MAX, u64::MAX, u64::MAX);
    assert_eq!(
        size_after(500, 499, no_bound),
        size(12_800, 52_428, 408_780)
    );
}

/// 20 GB of disk are what a worker gets before its class is measured. A run
/// that got less would start on a full disk.
#[test]
fn a_measured_class_is_not_cut_to_a_host_without_room_for_a_worker() {
    let worktrees = (1_000, 1_024, 60 * 1_024);
    assert_eq!(size_after(50, 25, worktrees).disk_mb, 20_480);

    let mut sim = Sim::ready();
    for n in 1..=5 {
        run(&mut sim, n, &[worktrees]);
    }
    let mut host = registration("h1", 16, &[]);
    host.resources.disk_gb_free = 19;
    sim.input(EventBody::HostRegistered(host));
    sim.input(add_task(6, Priority::P2));

    let row = Candidate::Row(&sim.state.tasks[&TaskId(6)]);
    assert!(!Board::of(&sim.state).could_ever_fit(&row));
}

/// One size is charged on every host, so it is the size on the host that takes
/// the most of it. A host without the tags of the class has no say.
#[test]
fn a_measured_class_keeps_its_size_while_a_host_that_serves_it_has_the_room() {
    let mut sim = Sim::ready();
    sim.input(register("h1", 32, &[]));
    for n in 1..=5 {
        run(&mut sim, n, &[(20_000, 1_024, 1_024)]);
    }
    let size = |cores_milli| {
        Err(Binding::Reservation {
            size: Size {
                cores_milli,
                ram_mb: 1_024,
                disk_mb: 1_024,
            },
            tags: ["linux".to_owned()].into(),
        })
    };
    let placed = |sim: &Sim| {
        Board::of(&sim.state)
            .place(&Candidate::Row(&sim.state.tasks[&TaskId(7)]))
            .map(drop)
    };
    sim.start_task(6);
    sim.input(add_task(7, Priority::P2));
    assert_eq!(placed(&sim), size(20_000));

    let mut other = registration("h2", 24, &[]);
    other.tags = ["mac".to_owned()].into();
    sim.input(enrol_host("h2"));
    sim.input(EventBody::HostRegistered(other));
    sim.input(register("h1", 16, &[]));

    assert_eq!(placed(&sim), size(16_000));
}

/// h1 and h2, and five runs of the class with this peak on h1.
fn measured_on_two_hosts(peak: (u32, u64, u64), h2: u32) -> Sim {
    let mut sim = Sim::ready();
    sim.input(register("h1", 32, &[]));
    for n in 1..=5 {
        run(&mut sim, n, &[peak]);
    }
    sim.input(enrol_host("h2"));
    sim.input(register("h2", h2, &[]));
    sim
}

/// Time goes on for `span`, and only `host` sends heartbeats.
fn only_beats(sim: &mut Sim, host: &str, span: Span) {
    let end = sim.clock + span;
    while sim.clock < end {
        sim.advance(Span::secs(30));
        sim.input(heartbeat(host));
    }
}

const NO_BOUND: (u32, u64, u64) = (u32::MAX, u64::MAX, u64::MAX);

fn is_unfittable(sim: &Sim) -> bool {
    let mut alerts = sim.state.alerts.iter();
    alerts.any(|alert| alert.kind == AlertKind::Unfittable)
}

/// A run with fewer cores is slow, and one with too little disk fails.
#[test]
fn a_class_over_every_host_is_cut_in_cores_before_it_is_cut_in_disk() {
    let mut sim = measured_on_two_hosts((14_000, 1_024, 60 * 1_024), 12);
    let mut little_disk = registration("h1", 16, &[]);
    little_disk.resources.disk_gb_free = 30;
    sim.input(EventBody::HostRegistered(little_disk));

    let at = sim.start_task(6);

    assert_eq!(sim.state.attempt(at).unwrap().host_id, "h2".into());
    assert_eq!(
        charged_size(&sim, at),
        Size {
            cores_milli: 12_000,
            ram_mb: 1_024,
            disk_mb: 61_440,
        }
    );
    sim.assert_replays();
}

/// It may never come back, and the class would wait for it beside an empty
/// host.
#[test]
fn a_lost_host_does_not_set_the_size_of_a_class() {
    let mut sim = measured_on_two_hosts(NO_BOUND, 12);

    only_beats(&mut sim, "h2", knobs::HOST_LOST + Span::mins(1));
    assert_eq!(sim.state.hosts[&"h1".into()].state, HostState::Lost);
    let at = sim.start_task(6);

    assert_eq!(sim.state.attempt(at).unwrap().host_id, "h2".into());
    assert_eq!(charged_size(&sim, at).cores_milli, 12_000);
    sim.assert_replays();
}

#[test]
fn a_host_that_offers_no_runtime_of_the_tier_does_not_set_the_size_of_a_class() {
    for (available, slots) in [(false, 4), (true, 0)] {
        let mut sim = measured_on_two_hosts(NO_BOUND, 12);
        let mut without = registration("h1", 32, &[]);
        without.runtimes = vec![runtime(available, slots)];
        sim.input(EventBody::HostRegistered(without));

        let at = sim.start_task(6);

        assert_eq!(sim.state.attempt(at).unwrap().host_id, "h2".into());
        assert_eq!(charged_size(&sim, at).cores_milli, 12_000);
        sim.assert_replays();
    }
}

/// h2 has less than a worker needs. While h1 is lost, no host in use can hold
/// the class, and the answer stays that of h1, or the alert would come and go.
#[test]
fn a_short_loss_of_every_host_with_room_raises_no_alert() {
    let mut sim = measured_on_two_hosts(NO_BOUND, 3);
    let busy = sim.start_task(7);
    sim.input(add_task(6, Priority::P2));
    let row = Candidate::Row(&sim.state.tasks[&TaskId(6)]);
    let waits = Board::of(&sim.state).place(&row).map(drop);

    let end = sim.clock + knobs::HOST_LOST + Span::mins(2);
    while sim.clock < end {
        only_beats(&mut sim, "h2", Span::secs(30));
        assert!(!is_unfittable(&sim));
    }
    assert_eq!(sim.state.hosts[&"h1".into()].state, HostState::Lost);
    sim.input(register("h1", 32, &[]));

    assert!(!is_unfittable(&sim));
    assert!(matches!(waits, Err(Binding::Reservation { .. })));
    assert_eq!(sim.state.attempt(busy).unwrap().host_id, "h1".into());
    let (_, attempt) = sim.state.live_attempts().next().unwrap();
    assert_eq!(attempt.host_id, "h1".into());
    assert_eq!(
        attempt.reservation.as_ref().unwrap().size.cores_milli,
        32_000
    );
    sim.assert_replays();
}
