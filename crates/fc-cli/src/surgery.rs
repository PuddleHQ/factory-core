//! `core surgery`: the record of a repair of the running factory, and the commands
//! that belong to one (flow 8 §7.1, §7.2).

use crate::{Client, Error, duplicate_note, quoted};
use clap::Subcommand;
use fc_proto::operator::v1 as pb;

#[derive(Debug, Subcommand)]
pub enum SurgeryCommand {
    /// Record that a repair of the running factory begins, when the ordinary
    /// actions did not help. It files a bug on the repository of factory-core.
    Open {
        /// What is wrong. Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
        /// The ordinary actions that did not help.
        #[arg(long)]
        tried: String,
        /// The bug of an earlier surgery for the same fault, such as T-12. The
        /// surgery is added to it, and files no bug of its own.
        #[arg(long)]
        same_as: Option<String>,
        /// The crash loop of the core that was repaired, with the number that the
        /// alert `repair-unrecorded` in `core status` gives. It ends that alert.
        #[arg(long)]
        crash_loop: Option<i64>,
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
        } => {
            let request = pb::SurgeryOpenRequest {
                idempotency_key: key,
                reason,
                tried,
                same_as: same_as.clone().unwrap_or_default(),
                crash_loop,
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
            vec![format!(
                "opened {} as event {}{}. {filed}",
                reply.surgery_id,
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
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
    format!(
        "surgery {} {ended}{detail} bug: {} reason: {} tried: {}",
        s.surgery_id,
        s.bug_task,
        quoted(&s.reason),
        quoted(&s.tried)
    )
}
