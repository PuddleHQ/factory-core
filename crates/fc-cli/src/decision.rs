//! `core decision`: what a person does with a question of the factory.

use crate::{Client, Error, duplicate_note};
use clap::Subcommand;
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
