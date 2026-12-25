//! `core decision`: what a person does with a question of the factory.

use crate::{Client, Error, duplicate_note};
use clap::{Args, Subcommand};
use fc_proto::operator::v1 as pb;

#[derive(Debug, Subcommand)]
pub enum DecisionCommand {
    /// Choose an option of a decision. This closes the decision, and it is
    /// final. The user can do it for every open decision. The driver can do it
    /// only for one that is the driver's own, and never with an option that a
    /// draft graded `fundamental`.
    Answer {
        /// Its id, such as D-3.
        decision: String,
        /// The number of the draft that you read. The answer is refused when
        /// there is a newer one.
        #[arg(long)]
        draft: u32,
        /// The id of the option, such as B.
        #[arg(long)]
        option: String,
        /// For the tasks that carry the option out. It does not change what is
        /// built. Write a text that starts with a hyphen as `--note=-x`.
        #[arg(long)]
        note: Option<String>,
    },
    /// Say that a decision sets the direction. From then on only the user can
    /// answer it. A default that applies is suspended: tasks that have not
    /// started wait for the user's answer, and running ones go on. No command
    /// takes a mark back.
    MarkFundamental(MarkArgs),
    /// Say that a decision can lead to something that cannot be undone. It does
    /// what `mark-fundamental` does, and an alert names each task that still
    /// runs with the default. No command takes a mark back.
    MarkIrreversible(MarkArgs),
    /// Order a new draft: new options and a new recommendation. A drafter that
    /// still writes an older draft is cancelled. No mark ends, and an option
    /// that was graded `fundamental` stays in the list. When the user orders it,
    /// the new draft can leave other options out. When the driver orders it for
    /// the user's decision, the new draft keeps every option. The option
    /// of a default keeps its title, summary and tasks. The driver cannot order
    /// one while the first draft, or one that the user ordered, is still being
    /// written.
    Redraft {
        /// Its id, such as D-3.
        decision: String,
    },
    /// Close a decision with no answer, because nobody needs one any more. This
    /// is final. It is refused while a task waits for the answer, and when an
    /// option applies already.
    Withdraw {
        /// Its id, such as D-3.
        decision: String,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
}

#[derive(Debug, Args)]
pub struct MarkArgs {
    /// Its id, such as D-3.
    decision: String,
    /// Write a text that starts with a hyphen as `--reason=-x`.
    #[arg(long)]
    reason: String,
}

impl MarkArgs {
    fn request(&self, key: String) -> pb::DecisionMarkRequest {
        pb::DecisionMarkRequest {
            idempotency_key: key,
            decision_id: self.decision.clone(),
            reason: self.reason.clone(),
        }
    }

    fn marked(&self, what: &str, reply: &pb::DecisionMarkReply) -> Vec<String> {
        vec![format!(
            "marked {} {what} as event {}{}. {}",
            self.decision,
            reply.event_seq,
            duplicate_note(reply.duplicate),
            reply.standing
        )]
    }
}

pub(crate) async fn run(
    client: &mut Client,
    key: String,
    command: DecisionCommand,
) -> Result<Vec<String>, Error> {
    match command {
        DecisionCommand::Answer {
            decision,
            draft,
            option,
            note,
        } => {
            let request = pb::DecisionAnswerRequest {
                idempotency_key: key,
                decision_id: decision.clone(),
                draft_no: draft,
                option_id: option.clone(),
                note: note.unwrap_or_default(),
            };
            let reply = client.decision_answer(request).await?.into_inner();
            Ok(vec![format!(
                "answered {decision} as event {}{}: option {option} applies, {}. The decision is \
                 closed",
                reply.event_seq,
                duplicate_note(reply.duplicate),
                reply.option
            )])
        }
        DecisionCommand::MarkFundamental(args) => {
            let reply = client.decision_mark_fundamental(args.request(key)).await?;
            Ok(args.marked("fundamental", &reply.into_inner()))
        }
        DecisionCommand::MarkIrreversible(args) => {
            let reply = client.decision_mark_irreversible(args.request(key)).await?;
            Ok(args.marked("irreversible", &reply.into_inner()))
        }
        DecisionCommand::Redraft { decision } => {
            let request = pb::DecisionRedraftRequest {
                idempotency_key: key,
                decision_id: decision.clone(),
            };
            let reply = client.decision_redraft(request).await?.into_inner();
            Ok(vec![format!(
                "ordered draft {} of {decision} as event {}{}: {} writes it. {}",
                reply.draft_no,
                reply.event_seq,
                duplicate_note(reply.duplicate),
                reply.job_id,
                reply.standing
            )])
        }
        DecisionCommand::Withdraw { decision, reason } => {
            let request = pb::DecisionWithdrawRequest {
                idempotency_key: key,
                decision_id: decision.clone(),
                reason,
            };
            let reply = client.decision_withdraw(request).await?.into_inner();
            Ok(vec![format!(
                "withdrew {decision} as event {}{}: it is closed with no answer",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )])
        }
    }
}
