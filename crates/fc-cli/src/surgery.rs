//! `core surgery`: the record of a repair of the running factory, and the commands
//! that belong to one (flow 8 §7.1, §7.2).

use crate::{Client, Error, duplicate_note, quoted};
use clap::{Args, Subcommand};
use fc_proto::operator::v1 as pb;

#[derive(Debug, Subcommand)]
pub enum SurgeryCommand {
    /// Record that a repair of the running factory begins, when the ordinary
    /// actions did not help. It files a bug on the repository of factory-core.
    /// With --direct it records one that was done by hand, because the core took no
    /// commands: docs/direct-repair.md.
    Open {
        /// What is wrong. Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
        /// The ordinary actions that did not help.
        #[arg(long, required_unless_present = "direct")]
        tried: Option<String>,
        /// The bug of an earlier surgery for the same fault, such as T-12. The
        /// surgery is added to it, and files no bug of its own.
        #[arg(long)]
        same_as: Option<String>,
        /// The crash loop of the core that was repaired, with the number that the
        /// alert `repair-unrecorded` in `core status` gives. It ends that alert. Give it
        /// once for each alert that the repair is for.
        #[arg(long)]
        crash_loop: Vec<i64>,
        #[command(flatten)]
        by_hand: ByHand,
    },
    /// Record how a surgery ended.
    Close {
        /// Its id, such as S-3.
        surgery: String,
        /// resolved, failed or escalated.
        #[arg(long)]
        outcome: String,
        /// What was done, or what is still wrong.
        #[arg(long, default_value = "")]
        detail: String,
    },
    /// Every surgery: the open ones first, and the newest first.
    List,
}

/// How a repair by hand went. No secret goes in here: the log keeps it for ever, and
/// the run on the bug reads the steps and the versions.
#[derive(Debug, Args)]
pub struct ByHand {
    /// The core took no commands and was repaired by hand.
    #[arg(long, requires_all = [
        "started", "ended", "step", "from_version", "to_version", "store_change", "dump",
    ])]
    direct: bool,
    /// When it began, with the offset from UTC, such as 2026-12-24T03:10+01:00.
    #[arg(long, requires = "direct")]
    started: Option<String>,
    /// When the core took commands again.
    #[arg(long, requires = "direct")]
    ended: Option<String>,
    /// One thing that was done. Give it once for each, in their order.
    #[arg(long, requires = "direct")]
    step: Vec<String>,
    /// The commit or the release of the binary that failed.
    #[arg(long, requires = "direct")]
    from_version: Option<String>,
    /// That of the binary that runs now.
    #[arg(long, requires = "direct")]
    to_version: Option<String>,
    /// What changed in the store: none, projection-rebuilt or restored.
    #[arg(long, requires = "direct")]
    store_change: Option<String>,
    /// The dump from before the repair, or why there is none.
    #[arg(long, requires = "direct")]
    dump: Option<String>,
}

impl ByHand {
    fn told(self) -> Option<pb::DirectRepair> {
        self.direct.then(|| pb::DirectRepair {
            started_at: self.started.unwrap_or_default(),
            ended_at: self.ended.unwrap_or_default(),
            steps: self.step,
            from_version: self.from_version.unwrap_or_default(),
            to_version: self.to_version.unwrap_or_default(),
            store_change: self.store_change.unwrap_or_default(),
            dump_ref: self.dump.unwrap_or_default(),
        })
    }
}

pub(crate) async fn run(
    client: &mut Client,
    key: String,
    command: SurgeryCommand,
) -> Result<Vec<String>, Error> {
    Ok(match command {
        SurgeryCommand::Open {
            reason,
            tried,
            same_as,
            crash_loop,
            by_hand,
        } => {
            let request = pb::SurgeryOpenRequest {
                idempotency_key: key,
                reason,
                tried: tried.unwrap_or_default(),
                same_as: same_as.clone().unwrap_or_default(),
                crash_loops: crash_loop,
                direct: by_hand.told(),
            };
            let reply = client.surgery_open(request).await?.into_inner();
            let bug = &reply.bug_task;
            let filed = if same_as.is_some() {
                format!(
                    "It is added to {bug}, and the next run of {bug} reads it, cut when it is \
                     long. A run that goes on now does not. If {bug} ends before another run of its \
                     own, the surgery gets a new bug"
                )
            } else {
                format!("Its bug is {bug}")
            };
            let mut lines = vec![format!(
                "opened {} as event {}{}. {filed}",
                reply.surgery_id,
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )];
            let before = &reply.repaired_before;
            lines.extend(before.iter().map(|it| {
                let its_bug = if it.bug_ended {
                    format!("whose bug {} has ended", it.bug_task)
                } else {
                    format!("whose bug is {}", it.bug_task)
                };
                format!(
                    "crash loop {} is in {} already, {its_bug}",
                    it.crash_loop, it.surgery_id
                )
            }));
            // With --same-as the person chose the bug. Beside one that has ended, the new
            // bug is the only open one.
            if same_as.is_none()
                && let Some(open) = before.iter().find(|it| !it.bug_ended)
            {
                lines.push(format!(
                    "When {} is about the same fault as {}, {bug} is one bug too many: core task \
                     drop {bug} --reason <text>",
                    reply.surgery_id, open.bug_task
                ));
            }
            lines
        }
        SurgeryCommand::Close {
            surgery,
            outcome,
            detail,
        } => {
            let request = pb::SurgeryCloseRequest {
                idempotency_key: key,
                surgery_id: surgery.clone(),
                outcome: outcome.clone(),
                detail,
            };
            let reply = client.surgery_close(request).await?.into_inner();
            let taken_back = if reply.taken_back.is_empty() {
                String::new()
            } else {
                format!(
                    ". It takes back the unstick of {}, which had not started",
                    reply.taken_back.join(", ")
                )
            };
            vec![format!(
                "closed {surgery} as {outcome}, event {}{}{taken_back}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        SurgeryCommand::List => {
            let reply = client.surgery_list(pb::SurgeryListRequest {}).await?;
            let surgeries = reply.into_inner().surgeries;
            if surgeries.is_empty() {
                vec!["no surgery so far".to_owned()]
            } else {
                surgeries.iter().map(line).collect()
            }
        }
    })
}

/// When the job of a run that ends does not start again.
fn or_dropped(task: &str, it: &str) -> String {
    format!(
        "If nobody wants {task} any more, as when its goal was withdrawn or its option replaced, \
         the core drops {it} instead"
    )
}

/// `core attempt kill`.
pub(crate) async fn kill(
    client: &mut Client,
    key: String,
    attempt: String,
    surgery: Option<String>,
    reason: String,
) -> Result<Vec<String>, Error> {
    let request = pb::AttemptKillRequest {
        idempotency_key: key,
        attempt: attempt.clone(),
        surgery_id: surgery.unwrap_or_default(),
        reason,
    };
    let reply = client.attempt_kill(request).await?.into_inner();
    let how = if reply.told.is_empty() {
        "it had not been sent to a host, so it ended at once".to_owned()
    } else {
        format!("{} is told to end it", reply.told)
    };
    Ok(vec![format!(
        "asked for the end of {attempt} as event {}{}: {how}. Its job starts again by itself, and \
         the death does not count. {}",
        reply.event_seq,
        duplicate_note(reply.duplicate),
        or_dropped("its task", "the task")
    )])
}

/// Ends what a daemon left. Each process of a run has the variable, and a read of `/proc`
/// can hang.
const END_RUNS: &str = "for p in /proc/[0-9]*; do timeout -s KILL 1 grep -sqz \
     '^FC_ATTEMPT=<work_root>:' $p/environ && kill -9 ${p#/proc/}; done";

/// `core host revoke`.
pub(crate) async fn revoke(
    client: &mut Client,
    key: String,
    host: String,
    surgery: Option<String>,
    reason: String,
) -> Result<Vec<String>, Error> {
    let request = pb::HostRevokeRequest {
        idempotency_key: key,
        host_id: host.clone(),
        surgery_id: surgery.unwrap_or_default(),
        reason,
    };
    let reply = client.host_revoke(request).await?.into_inner();
    let ended = if reply.ended.is_empty() {
        "no run was on it".to_owned()
    } else {
        let go_on = if reply.none_left {
            String::new()
        } else {
            let or_dropped = or_dropped("the task of one", "that task");
            format!(". Their jobs start again on another host. {or_dropped}")
        };
        format!("ended with it: {}{go_on}", reply.ended.join(", "))
    };
    let mut lines = vec![
        format!(
            "revoked {host} as event {}{}: {ended}",
            reply.event_seq,
            duplicate_note(reply.duplicate)
        ),
        format!(
            "The core cannot reach {host} any more. A run that is still there goes on and can \
             push, also after the end of its daemon. To end it, enrol the machine under a new name, \
             and start its daemon with that name, the new token and the same state_dir. Or stop the \
             daemon and run this there, with the work_root of its daemon.toml: {END_RUNS}"
        ),
    ];
    if reply.none_left {
        lines.push("No host is left, so nothing can run until one is enrolled".to_owned());
    }
    let pool = &reply.usage_probe_pool;
    if !pool.is_empty() {
        lines.push(format!(
            "{host} alone reported the usage of {pool}. Without a report nothing is launched on \
             it, so enrol a host with --usage-probe {pool}"
        ));
    }
    Ok(lines)
}

/// The surgeries that are open.
pub(crate) fn open_ones(status: &pb::StatusReply) -> impl Iterator<Item = String> {
    status.surgeries.iter().map(line)
}

/// Why no surgery can be opened that needs a new bug, when that is so.
pub(crate) fn refusal(status: &pb::StatusReply) -> Option<String> {
    let why = &status.no_surgery;
    (!why.is_empty()).then(|| format!("no surgery that needs a new bug can be opened: {why}"))
}

fn line(s: &pb::SurgeryStatus) -> String {
    let ended = if s.outcome.is_empty() {
        format!("open since {}", s.opened_at)
    } else {
        format!("{} at {}", s.outcome, s.closed_at)
    };
    let detail = if s.detail.is_empty() {
        String::new()
    } else {
        format!(" detail: {}", quoted(&s.detail))
    };
    let part = |name: &str, text: &str| match text {
        "" => String::new(),
        text => format!(" {name}: {}", quoted(text)),
    };
    format!(
        "surgery {} {ended}{detail} bug: {} reason: {}{}{}",
        s.surgery_id,
        s.bug_task,
        quoted(&s.reason),
        part("tried", &s.tried),
        part("repaired by hand", &s.repaired)
    )
}
