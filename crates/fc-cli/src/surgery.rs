//! `core surgery`: the record of a repair of the running factory (flow 8 §7.1).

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
        } => {
            let request = pb::SurgeryOpenRequest {
                idempotency_key: key,
                reason,
                tried,
                same_as: same_as.clone().unwrap_or_default(),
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
            vec![format!(
                "closed {surgery} as {outcome}, event {}{}",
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
