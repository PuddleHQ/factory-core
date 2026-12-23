//! The walking skeleton's path through the store and the domain, with no
//! daemon and no GitHub: a scripted sequence of the inputs those would send,
//! from `core repo add` to task `done`, and the replay check on what was
//! recorded.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use fc_store::{Appended, NewEvent, Store};
use fc_testkit::{ReplayCheckError, replay_check, replay_check_store, test_db};
use serde_json::json;

const T0: Timestamp = Timestamp(1_797_000_000_000);
const POOL: &str = "subscription:acct";
const REPO: &str = "PuddleHQ/factory-core";
const HEAD: &str = "1111111111111111111111111111111111111111";
const MERGE: &str = "2222222222222222222222222222222222222222";

/// The writer's loop, scripted: each input is submitted one second after
/// the last, with an idempotency key as the real sources attach one.
struct Script {
    store: Store,
    state: State,
    clock: Timestamp,
    sent: u64,
}

impl Script {
    async fn send(&mut self, actor: Actor, body: EventBody) -> Vec<&'static str> {
        self.clock = self.clock + Span::secs(1);
        self.sent += 1;
        let key = format!("script-{}", self.sent);
        let input = NewEvent::new(actor, body).with_key(key.as_str());
        let appended = self
            .store
            .submit(&mut self.state, self.clock, input)
            .await
            .unwrap();
        let Appended::New(events) = appended else {
            panic!("a fresh key is never a duplicate")
        };
        // What the rules decided for this input: the events after it.
        events
            .iter()
            .skip_while(|event| event.idem_key.as_deref() != Some(key.as_str()))
            .skip(1)
            .map(|event| event.body.type_name())
            .collect()
    }

    async fn daemon(&mut self, body: EventBody) -> Vec<&'static str> {
        self.send(Actor::Daemon("work-1".into()), body).await
    }

    async fn core(&mut self, body: EventBody) -> Vec<&'static str> {
        self.send(Actor::Core, body).await
    }
}

fn observation(ci: Option<Conclusion>) -> PrObserved {
    PrObserved {
        repo: REPO.into(),
        pr: 1,
        head_sha: HEAD.into(),
        base: "master".into(),
        state: PrState::Open,
        draft: false,
        mergeable: Mergeable::Mergeable,
        checks: vec![Check {
            name: "ci".into(),
            required: true,
            conclusion: ci,
            run_id: Some(1),
        }],
        auto_merge: false,
        queue_entry: None,
        merge_commit_sha: None,
        changed_files: Some(vec![]),
        observed_at: T0,
    }
}

/// Runs one task from `core repo add` to `done`. Returns the script with its
/// store, and the attempt that did the work.
#[expect(
    clippy::too_many_lines,
    reason = "the script is one task's whole path, input by input"
)]
async fn one_task_to_done() -> (Script, AttemptRef) {
    let db = test_db().await;
    let mut script = Script {
        store: db.store().await,
        state: State::default(),
        clock: T0,
        sent: 0,
    };
    let host: HostId = "work-1".into();

    // The core boots with the standard tier on the subscription pool.
    let choice = RuntimeChoice {
        runtime: "claude-cli".into(),
        model: "sonnet".into(),
        pool: Some(POOL.into()),
    };
    let booted = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: CoreConfig {
            tiers: [(Tier::Standard, vec![choice])].into(),
        },
    });
    let boot = NewEvent::new(Actor::Core, booted);
    script
        .store
        .submit(&mut script.state, T0, boot)
        .await
        .unwrap();

    // The driver enrols the repo and the host; the core applies the repo settings.
    script
        .send(
            Actor::Driver,
            EventBody::RepoEnrolled(RepoEnrolled {
                repo: REPO.into(),
                integration_branch: "master".into(),
                installation_id: None,
                spec_paths: vec![],
                own: true,
            }),
        )
        .await;
    script
        .core(EventBody::RepoSettingsApplied(RepoSettingsApplied {
            repo: REPO.into(),
            ruleset: "factory".into(),
            required_checks: vec!["ci".into()],
            auto_delete_branches: true,
            merge_queue: true,
        }))
        .await;
    script
        .send(
            Actor::Driver,
            EventBody::HostEnrolled(HostEnrolled {
                host_id: host.clone(),
                name: "work-1".into(),
                tags: ["linux".to_owned()].into(),
                token_hash: "sha256:abc".into(),
                usage_probe_pool: Some(POOL.into()),
                load_ceiling_pct: None,
                max_jobs: None,
            }),
        )
        .await;

    // The daemon registers and its usage probe ships a sample.
    let opened = script
        .daemon(EventBody::HostRegistered(HostRegistered {
            host_id: host.clone(),
            boot_id: "daemon-boot-1".into(),
            daemon_version: "0.1.0".into(),
            protocol: Protocol { major: 1, minor: 0 },
            tags: ["linux".to_owned()].into(),
            resources: Resources {
                cores: 16,
                ram_mb: 65_536,
                disk_gb_free: 400,
                disk_gb_total: 900,
            },
            properties: HostProperties::default(),
            runtimes: vec![RuntimeInfo {
                runtime: "claude-cli".into(),
                version: "2.1.353".into(),
                available: true,
                slots: 2,
                probe_detail: String::new(),
            }],
            running: vec![],
            finished: vec![],
            spool: vec![],
            last_cmd_seq_applied: 0,
        }))
        .await;
    assert_eq!(opened, ["host.session_opened"]);
    script
        .daemon(EventBody::UsageSampled(UsageSampled {
            host_id: host.clone(),
            pool: POOL.into(),
            source: SampleSource::Probe,
            five_h: UsageWindow {
                used: Bp::pct(12),
                resets_at: Some(T0 + Span::hours(4)),
            },
            seven_d: UsageWindow {
                used: Bp::pct(30),
                resets_at: Some(T0 + Span::hours(90)),
            },
            sampled_at: T0,
        }))
        .await;

    // `core task add`: the dispatch transaction follows in the same commit.
    let task_id = script.state.next_task_id();
    let add = EventBody::TaskCreated(TaskCreated {
        task_id,
        repo: REPO.into(),
        title: "add a health endpoint".into(),
        text: "GET /healthz answers 200".into(),
        kind: TaskKind::Worker,
        goal: None,
        priority: Priority::P2,
        footprint: Footprint {
            files: vec!["src/**".into()],
            area: "core".into(),
        },
        required_tags: ["linux".to_owned()].into(),
        deps: vec![],
        needs: vec![],
        source: TaskSource::Cli,
    });
    assert_eq!(script.state.admit(&add), Ok(()));
    let dispatched = script.send(Actor::Driver, add).await;
    assert_eq!(
        dispatched,
        [
            "job.created",
            "attempt.created",
            "reservation.charged",
            "task.state_changed",
            "job.assign_pending",
            "token.mint_ordered",
        ]
    );
    let task = &script.state.tasks[&task_id];
    let (job, attempt) = script.state.current_attempt(task).unwrap();
    let at = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    assert_eq!(
        script.state.outbox(),
        [Intent::MintToken {
            at,
            repo: REPO.into(),
            permissions: vec!["contents:write".into()],
        }]
    );

    // The token is minted (dev mode, J105), Assign goes out, the run starts.
    script
        .core(EventBody::TokenMinted(TokenMinted {
            at,
            repo: REPO.into(),
            permissions: vec!["dev".into()],
            expires_at: None,
            fingerprint: "gh-dev".into(),
        }))
        .await;
    assert_eq!(
        script.state.outbox(),
        [Intent::Assign {
            at,
            host_id: host.clone()
        }]
    );
    script
        .daemon(EventBody::AttemptAccepted(AttemptAccepted {
            host_id: host.clone(),
            at,
            boot_id: "daemon-boot-1".into(),
        }))
        .await;
    script
        .daemon(EventBody::AttemptStarted(AttemptStarted {
            host_id: host.clone(),
            at,
            pgid: 700,
            pid: 701,
            worktree_path: "/work/T-1/a1".into(),
            branch: "task/T-1".into(),
            base_sha: "0000000000000000000000000000000000000000".into(),
        }))
        .await;
    for turn_no in 1..=2_u32 {
        script
            .daemon(EventBody::RuntimeToolUse(RuntimeToolUse {
                host_id: host.clone(),
                at,
                tool: "Bash".into(),
                tool_use_id: format!("toolu_{turn_no}"),
            }))
            .await;
        script
            .daemon(EventBody::RuntimeToolResult(RuntimeToolResult {
                host_id: host.clone(),
                at,
                tool_use_id: format!("toolu_{turn_no}"),
            }))
            .await;
        script
            .daemon(EventBody::RuntimeTurn(RuntimeTurn {
                host_id: host.clone(),
                at,
                job_seq: u64::from(turn_no),
                turn_no,
                input_tokens: 200,
                output_tokens: 40,
                cache_read_tokens: 3_000,
                cache_write_tokens: 100,
                context_tokens: 3_300,
            }))
            .await;
    }

    // The run ends with a typed result and the daemon's attested branch.
    let finished = script
        .daemon(EventBody::ResultReceived(ResultReceived {
            host_id: host.clone(),
            at,
            payload: json!({
                "schema": "worker/1",
                "kind": "worker",
                "payload": {
                    "outcome": "finish",
                    "branch": {"name": "task/T-1", "head_sha": HEAD},
                    "pr": {"title": "add a health endpoint", "body_md": "GET /healthz"}
                },
                "brief_final": {
                    "finished": "the endpoint answers 200",
                    "done": ["added the route", "added a test"],
                    "verified": [{"claim": "the test passes", "command": "cargo test healthz"}],
                    "decisions": [],
                    "dead_ends": [],
                    "next_step": "none"
                }
            }),
            exit: Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            },
            totals: Totals {
                turns: 2,
                input_tokens: 400,
                output_tokens: 80,
                ..Totals::default()
            },
            branch_attestation: Some(BranchAttestation {
                repo: REPO.into(),
                branch: "task/T-1".into(),
                remote_head_sha: HEAD.into(),
                read_at: T0,
            }),
            result_resumed: false,
            raw_tail_ref: None,
        }))
        .await;
    assert_eq!(
        finished,
        [
            "result.applied",
            "reservation.released",
            "job.finished",
            "pr.open_requested",
            "token.revoke_ordered",
        ]
    );
    script
        .core(EventBody::TokenRevoked(TokenRevoked {
            at,
            fingerprint: "gh-dev".into(),
            outcome: RevokeOutcome::Skipped,
        }))
        .await;

    // The core opens the PR and reads it back; then GitHub is observed.
    let linked = script
        .core(EventBody::PrOpened(PrReadBack {
            task_id,
            repo: REPO.into(),
            number: 1,
            head_sha: HEAD.into(),
        }))
        .await;
    assert_eq!(linked, ["task.pr_linked"]);
    assert_eq!(
        script
            .core(EventBody::GhPrObserved(observation(None)))
            .await,
        [""; 0]
    );
    let green = script
        .core(EventBody::GhPrObserved(observation(Some(
            Conclusion::Success,
        ))))
        .await;
    assert_eq!(green, ["lander.arm_requested"]);
    script
        .core(EventBody::LanderArmed(LanderArm {
            pr: PrRef {
                repo: REPO.into(),
                number: 1,
            },
            head_sha: HEAD.into(),
        }))
        .await;
    let mut queued = observation(Some(Conclusion::Success));
    queued.auto_merge = true;
    queued.queue_entry = Some(QueueEntry {
        state: "QUEUED".into(),
        commit_sha: None,
    });
    assert_eq!(
        script.core(EventBody::GhPrObserved(queued.clone())).await,
        [""; 0]
    );
    let mut merged = queued;
    merged.state = PrState::Merged;
    merged.queue_entry = None;
    merged.merge_commit_sha = Some(MERGE.into());
    let on_merge = script.core(EventBody::GhPrObserved(merged)).await;
    assert_eq!(on_merge, ["task.state_changed", "cleanup.requested"]);
    script
        .daemon(EventBody::CleanupDone(CleanupDone {
            task_id,
            host_id: host,
            removed: vec!["/work/T-1/a1".into()],
            kept: vec![],
        }))
        .await;

    (script, at)
}

#[tokio::test]
async fn one_task_goes_from_task_add_to_done_and_the_log_replays() {
    let (script, at) = one_task_to_done().await;

    let task = &script.state.tasks[&TaskId(1)];
    assert_eq!(task.state, TaskState::Done { finished_by: None });
    assert_eq!(
        task.prs,
        [PrRef {
            repo: REPO.into(),
            number: 1
        }]
    );
    assert_eq!(
        task.brief.finished.as_deref(),
        Some("the endpoint answers 200")
    );
    assert_eq!(script.state.jobs[&at.job_id].state, JobState::Succeeded);
    assert_eq!(script.state.attempt(at).unwrap().turns, 2);
    assert_eq!(script.state.reserved_on(&"work-1".into()), Size::default());
    // Every intent got its read-back, and the stale pool of the first
    // seconds, before the probe's first sample, is no longer alerted.
    assert_eq!(script.state.outbox(), []);
    assert_eq!(script.state.alerts, []);

    // What the store holds is what the writer holds, and it replays.
    assert_eq!(script.store.load_state().await.unwrap(), script.state);
    assert_eq!(script.store.rebuild().await.unwrap(), script.state);
    replay_check_store(&script.store).await.unwrap();
}

#[tokio::test]
async fn a_daemon_message_replayed_from_the_spool_is_recorded_once() {
    let (mut script, at) = one_task_to_done().await;
    let before = script.state.clone();
    let recorded = script.store.load_events().await.unwrap().len();
    // The key of a daemon message is (host_id, boot_id, seq) (flow 5 §3.2).
    let turn = EventBody::RuntimeTurn(RuntimeTurn {
        host_id: "work-1".into(),
        at,
        job_seq: 9,
        turn_no: 9,
        input_tokens: 1,
        output_tokens: 1,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        context_tokens: 2,
    });
    let message =
        NewEvent::new(Actor::Daemon("work-1".into()), turn).with_key("work-1/daemon-boot-1/41");
    let later = script.clock + Span::secs(5);

    let first = script
        .store
        .submit(&mut script.state, later, message.clone())
        .await
        .unwrap();
    let after_first = script.state.clone();
    let replayed = script
        .store
        .submit(&mut script.state, later, message)
        .await
        .unwrap();

    let Appended::New(first) = first else {
        panic!("the first delivery is new")
    };
    assert_eq!(first.len(), 2);
    assert_eq!(replayed, Appended::Duplicate(vec![first[1].clone()]));
    assert_eq!(
        script.store.load_events().await.unwrap().len(),
        recorded + 2
    );
    assert_eq!(script.state, after_first);
    assert_eq!(after_first.last_seq, before.last_seq + 2);
    replay_check_store(&script.store).await.unwrap();
}

#[tokio::test]
async fn the_replay_check_fails_on_a_decision_the_rules_would_not_make() {
    let (script, _) = one_task_to_done().await;
    let mut events = script.store.load_events().await.unwrap();
    let armed = events
        .iter()
        .position(|e| e.body.type_name() == "lander.arm_requested")
        .unwrap();
    let input_seq = events[armed - 1].seq;
    events[armed].body = EventBody::LanderArmRequested(LanderArm {
        pr: PrRef {
            repo: REPO.into(),
            number: 1,
        },
        head_sha: MERGE.into(),
    });

    let error = replay_check(&events, &script.state).unwrap_err();

    assert_eq!(
        error.to_string(),
        format!(
            "replay: the decisions after input {input_seq} diverge: \
             recorded [lander.arm_requested], recomputed [lander.arm_requested]"
        )
    );
}

#[tokio::test]
async fn the_replay_check_fails_on_a_projection_that_is_not_the_fold_of_the_log() {
    let (script, _) = one_task_to_done().await;
    let events = script.store.load_events().await.unwrap();
    let mut drifted = script.state.clone();
    drifted.tasks.get_mut(&TaskId(1)).unwrap().state = TaskState::Running;

    let error = replay_check(&events, &drifted).unwrap_err();

    assert!(matches!(error, ReplayCheckError::ProjectionDiverged { .. }));
    assert_eq!(
        replay_check(&events, &script.state).map_err(|e| e.to_string()),
        Ok(())
    );
}
