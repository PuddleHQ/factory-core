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

    // h1 has 16 cores and 4 slots. Measured at 7 cores a row, two fit.
    sim.start_task(6);
    sim.start_task(7);
    sim.input(add_task(8, Priority::P2));

    assert_eq!(sim.task_state(8), queued(None));
    assert_eq!(
        Board::of(&sim.state).place(&Candidate::Row(&sim.state.tasks[&TaskId(8)])),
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

    let decisions = sim.input(add_task(6, Priority::P2));

    assert_eq!(
        decisions,
        vec![
            row_held(
                6,
                Binding::Reservation {
                    size: Size {
                        cores_milli: 20_000,
                        ram_mb: 1_024,
                        disk_mb: 1_024
                    },
                    tags: ["linux".to_owned()].into(),
                }
            ),
            alert(
                AlertKind::Unfittable,
                Subject::Task { task_id: TaskId(6) },
                "no registered host has the tags and the capacity",
            ),
        ]
    );
}
