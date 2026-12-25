//! The small value types: id parsing and display, time and size arithmetic,
//! and a usage pool's state.

use fc_domain::binding::UsageHold;
use fc_domain::model::*;
use fc_domain::state::{LimitHit, Pool, Registration, Sample};
use fc_domain::*;

const NOW: Timestamp = Timestamp(1_000_000_000);

#[test]
fn a_numbered_id_round_trips_through_its_text() {
    assert_eq!("T-12".parse::<TaskId>(), Ok(TaskId(12)));
    assert_eq!("J-3".parse::<JobId>(), Ok(JobId(3)));
    assert_eq!(TaskId(12).to_string(), "T-12");
    assert_eq!(serde_json::to_string(&JobId(3)).unwrap(), "\"J-3\"");
    assert_eq!(serde_json::from_str::<JobId>("\"J-3\"").unwrap(), JobId(3));
}

#[test]
fn a_malformed_id_names_the_expected_shape() {
    let wrong_prefix = "J-12".parse::<TaskId>().unwrap_err();
    let no_number = "T-x".parse::<TaskId>().unwrap_err();

    assert_eq!(
        wrong_prefix,
        ParseIdError {
            expected: "T-",
            got: "J-12".into()
        }
    );
    assert_eq!(
        no_number.to_string(),
        "expected an id like T-<n>, got \"T-x\""
    );
    assert_eq!(
        serde_json::from_str::<TaskId>("\"T-x\"")
            .unwrap_err()
            .to_string(),
        "expected an id like T-<n>, got \"T-x\""
    );
}

#[test]
fn refs_display_as_the_cli_writes_them() {
    let pr = PrRef {
        repo: "acme/widgets".into(),
        number: 7,
    };
    let at = AttemptRef {
        job_id: JobId(13),
        attempt: 2,
    };

    assert_eq!(pr.to_string(), "acme/widgets#7");
    assert_eq!(at.to_string(), "J-13/2");
    assert_eq!(HostId::from("h1").to_string(), "h1");
}

#[test]
fn an_actor_round_trips_through_its_text() {
    let actors = [
        ("core", Actor::Core),
        ("user", Actor::User),
        ("driver", Actor::Driver),
        ("daemon:h1", Actor::Daemon("h1".into())),
    ];

    for (text, actor) in actors {
        assert_eq!(text.parse::<Actor>(), Ok(actor.clone()), "{text}");
        assert_eq!(actor.to_string(), text);
        assert_eq!(
            serde_json::to_string(&actor).unwrap(),
            format!("\"{text}\"")
        );
        assert_eq!(
            serde_json::from_str::<Actor>(&format!("\"{text}\"")).unwrap(),
            actor
        );
    }
}

#[test]
fn an_actor_needs_a_known_name_or_a_daemon_with_a_host() {
    let refused = |text: &str| ParseIdError {
        expected: "daemon:",
        got: text.into(),
    };

    assert_eq!("daemon:".parse::<Actor>(), Err(refused("daemon:")));
    assert_eq!("robot".parse::<Actor>(), Err(refused("robot")));
    assert_eq!(
        serde_json::from_str::<Actor>("\"robot\"")
            .unwrap_err()
            .to_string(),
        "expected an id like daemon:<n>, got \"robot\""
    );
}

#[test]
fn time_arithmetic_saturates() {
    assert_eq!(Timestamp(10) + Span::secs(2), Timestamp(2_010));
    assert_eq!(Timestamp(i64::MAX) + Span(1), Timestamp(i64::MAX));
    assert_eq!(Timestamp(2_010) - Timestamp(10), Span(2_000));
    assert_eq!(Timestamp(i64::MIN) - Timestamp(1), Span(i64::MIN));
    assert_eq!(Span::mins(1) + Span::secs(1), Span(61_000));
    assert_eq!(Span(i64::MAX) + Span(1), Span(i64::MAX));
    assert_eq!(Span::hours(1), Span(3_600_000));
    assert_eq!(Span(61_999).as_secs(), 61);
    assert_eq!(Bp::pct(90), Bp(9_000));
}

#[test]
fn sizes_add_saturating_and_peak_per_dimension() {
    let a = Size {
        cores_milli: 1_000,
        ram_mb: 500,
        disk_mb: 9,
    };
    let b = Size {
        cores_milli: 2_000,
        ram_mb: 100,
        disk_mb: u64::MAX,
    };

    assert_eq!(
        a.plus(b),
        Size {
            cores_milli: 3_000,
            ram_mb: 600,
            disk_mb: u64::MAX
        }
    );
    assert_eq!(
        a.max(b),
        Size {
            cores_milli: 2_000,
            ram_mb: 500,
            disk_mb: u64::MAX
        }
    );
}

#[test]
fn a_size_fits_only_when_every_dimension_fits() {
    let capacity = Size {
        cores_milli: 4_000,
        ram_mb: 1_000,
        disk_mb: 100,
    };
    let over = |cores_milli, ram_mb, disk_mb| {
        Size {
            cores_milli,
            ram_mb,
            disk_mb,
        }
        .fits_within(capacity)
    };

    assert!(over(4_000, 1_000, 100));
    assert!(!over(4_001, 1_000, 100));
    assert!(!over(4_000, 1_001, 100));
    assert!(!over(4_000, 1_000, 101));
}

#[test]
fn a_scaled_size_rounds_down_and_saturates() {
    let size = Size {
        cores_milli: 3_999,
        ram_mb: 1_001,
        disk_mb: u64::MAX,
    };

    assert_eq!(
        size.scaled(50),
        Size {
            cores_milli: 1_999,
            ram_mb: 500,
            disk_mb: u64::MAX / 2
        }
    );
    assert_eq!(
        size.scaled(200),
        Size {
            cores_milli: 7_998,
            ram_mb: 2_002,
            disk_mb: u64::MAX
        }
    );
    assert_eq!(
        Size {
            cores_milli: u32::MAX,
            ram_mb: 0,
            disk_mb: 0
        }
        .scaled(200)
        .cores_milli,
        u32::MAX
    );
}

fn window(pct: u32, resets_at: Option<Timestamp>) -> UsageWindow {
    UsageWindow {
        used: Bp::pct(pct),
        resets_at,
    }
}

fn sampled(five_h: UsageWindow, seven_d: UsageWindow, sampled_at: Timestamp) -> Pool {
    Pool {
        last_sample: Some(Sample {
            five_h,
            seven_d,
            sampled_at,
            source: SampleSource::Probe,
            seq: 1,
        }),
        ..Pool::default()
    }
}

#[test]
fn a_pool_with_no_sample_is_stale() {
    assert_eq!(Pool::default().state(NOW), PoolState::Stale);
}

#[test]
fn a_fresh_sample_is_ok_below_judge_and_judge_from_it() {
    let low = sampled(window(69, None), window(89, None), NOW);
    let judged = sampled(window(70, None), window(10, None), NOW);

    assert_eq!(low.state(NOW), PoolState::Ok);
    assert_eq!(judged.state(NOW), PoolState::Judge);
}

#[test]
fn a_sample_goes_stale_at_the_freshness_limit() {
    let pool = sampled(window(10, None), window(10, None), NOW);

    assert_eq!(pool.state(NOW + Span::mins(20) + Span(-1)), PoolState::Ok);
    assert_eq!(pool.state(NOW + Span::mins(20)), PoolState::Stale);
}

#[test]
fn a_window_over_the_stop_line_stops_the_pool_until_it_resets() {
    let resets = NOW + Span::mins(5);
    let five_h = sampled(window(90, Some(resets)), window(10, None), NOW);
    let seven_d = sampled(window(10, None), window(95, Some(resets)), NOW);
    let no_reset = sampled(window(10, None), window(90, None), NOW);

    assert_eq!(five_h.state(NOW), PoolState::Stop);
    assert_eq!(five_h.state(resets + Span(-1)), PoolState::Stop);
    assert_eq!(five_h.state(resets), PoolState::Ok);
    assert_eq!(seven_d.state(NOW), PoolState::Stop);
    assert_eq!(seven_d.state(resets), PoolState::Ok);
    assert_eq!(no_reset.state(NOW), PoolState::Stop);
}

#[test]
fn a_stopped_pool_opens_at_the_last_of_its_resets() {
    let [soon, later, last] = [1, 2, 3].map(|n| NOW + Span::hours(n));
    let stop = |reset_at| Some(UsageHold::Stop { reset_at });
    let mut pool = sampled(window(90, Some(later)), window(95, Some(last)), NOW);
    pool.limit = Some(LimitHit {
        reset_at: soon,
        source: LimitSource::Runtime,
    });
    let limited = Pool {
        limit: Some(LimitHit {
            reset_at: last,
            source: LimitSource::Runtime,
        }),
        ..sampled(window(90, Some(soon)), window(10, Some(later)), NOW)
    };
    let unknown = sampled(window(90, Some(soon)), window(90, None), NOW);

    assert_eq!(pool.hold(NOW), stop(Some(last)));
    assert_eq!(limited.hold(NOW), stop(Some(last)));
    assert_eq!(unknown.hold(NOW), stop(None));
}

#[test]
fn the_name_of_a_hold_is_the_state_of_its_pool() {
    let reset_at = None;
    let holds = [
        UsageHold::Stop { reset_at },
        UsageHold::Stale,
        UsageHold::Judge { reset_at },
    ];

    assert_eq!(holds.map(UsageHold::name), ["stop", "stale", "judge"]);
}

#[test]
fn only_a_stopped_or_stale_pool_holds_every_job_and_a_judged_one_the_frontier() {
    let ok = sampled(window(10, None), window(10, None), NOW);
    let judged = sampled(window(70, None), window(10, None), NOW);

    assert_eq!(ok.hold(NOW), None);
    assert_eq!(judged.hold(NOW), None);
    assert_eq!(ok.judge_hold(NOW), None);
    let until = |reset_at| Some(UsageHold::Judge { reset_at });
    assert_eq!(judged.judge_hold(NOW), until(None));
    let resets = NOW + Span::mins(5);
    let judged = sampled(window(70, Some(resets)), window(10, None), NOW);
    assert_eq!(judged.judge_hold(resets + Span(-1)), until(Some(resets)));
    assert_eq!(judged.judge_hold(resets), None);
    assert_eq!(Pool::default().judge_hold(NOW), None);
    assert_eq!(ok.hold(NOW + Span::mins(20)), Some(UsageHold::Stale));
    assert_eq!(Pool::default().hold(NOW), Some(UsageHold::Stale));
}

#[test]
fn a_limit_hit_stops_the_pool_until_its_reset() {
    let reset_at = NOW + Span::mins(5);
    let pool = Pool {
        limit: Some(LimitHit {
            reset_at,
            source: LimitSource::Runtime,
        }),
        ..sampled(window(10, None), window(10, None), NOW)
    };

    assert_eq!(pool.state(reset_at + Span(-1)), PoolState::Stop);
    assert_eq!(pool.state(reset_at), PoolState::Ok);
}

#[test]
fn only_a_review_judges_a_head() {
    assert!(JobKind::Review.judges_a_head());
    assert!(!JobKind::Worker.judges_a_head());
    assert!(!JobKind::Fixer.judges_a_head());
    assert!(!JobKind::Research.judges_a_head());
    assert!(!JobKind::DecisionDrafter.judges_a_head());
    assert!(!JobKind::Judge.judges_a_head());
    assert!(!JobKind::Investigator.judges_a_head());
}

#[test]
fn a_kind_of_job_has_the_name_that_its_schema_starts_with() {
    for (kind, name) in [
        (JobKind::Worker, "worker"),
        (JobKind::Fixer, "fixer"),
        (JobKind::Research, "research"),
        (JobKind::Review, "review"),
        (JobKind::DecisionDrafter, "decision-drafter"),
        (JobKind::Judge, "judge"),
        (JobKind::Investigator, "investigator"),
    ] {
        assert_eq!(kind.to_string(), name);
        assert_eq!(kind.schema(), format!("{name}/1"));
    }
}

/// Flow 5 §3.10: a host is offered a job only when its daemon can place what
/// the run works on.
#[test]
fn an_older_daemon_places_no_judged_head_and_no_branch_to_read() {
    let daemon = |minor| Registration {
        boot_id: "boot".into(),
        daemon_version: "0.1.0".into(),
        protocol: Protocol { major: 1, minor },
        tags: Tags::new(),
        resources: Resources {
            cores: 8,
            ram_mb: 1,
            disk_gb_free: 1,
            disk_gb_total: 1,
        },
        properties: HostProperties::default(),
        runtimes: vec![],
    };
    let places = |minor| {
        [
            JobKind::Worker.checkout(),
            JobKind::Review.checkout(),
            JobKind::Investigator.checkout(),
            JobKind::Fixer.checkout(),
        ]
        .map(|checkout| daemon(minor).places(checkout))
    };

    assert_eq!(places(0), [true, false, false, false]);
    assert_eq!(places(1), [true, false, false, false]);
    assert_eq!(places(2), [true, true, false, false]);
    assert_eq!(places(3), [true, true, true, false]);
    assert_eq!(places(4), [true, true, true, true]);
}
