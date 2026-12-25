//! `core decision`: what a person does with a question of the factory.

use crate::{Client, Error, duplicate_note, escaped};
use clap::{Args, Subcommand, ValueEnum};
use fc_proto::operator::v1 as pb;

#[derive(Debug, Subcommand)]
pub enum DecisionCommand {
    /// Print the questions that wait for an answer, the most useful one first.
    List {
        #[command(flatten)]
        view: ViewArgs,
        /// Every decision that is not closed, also those that nobody has to
        /// answer now.
        #[arg(long, conflicts_with = "whose")]
        all: bool,
        /// Leave out this many from the start. The list says when it has more
        /// than it prints. An answer in between moves the others up.
        #[arg(long, default_value_t = 0)]
        skip: u32,
    },
    /// Print the first question of the list in full: what it holds up, the
    /// options, the recommendation, and the command that answers it.
    Next(ViewArgs),
    /// Print a decision with every draft, who did what, and how it closed.
    Show {
        /// Its id, such as D-3.
        decision: String,
        /// Print only this draft, with nothing left out.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        draft: Option<u32>,
    },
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
    /// Propose something else: "could we do X instead?". A task looks into it, and
    /// the decision waits for what it finds. Then a new draft is made from that.
    /// Until then nothing is chosen by itself, and a person can still answer. A
    /// decision stays with the person whose it is.
    Steer {
        /// Its id, such as D-3.
        decision: String,
        /// What to look into, in your own words. Write a text that starts with a
        /// hyphen after `--`.
        proposal: String,
    },
    /// Let a task end first. The decision waits for it, and then a new draft is
    /// made from what the task left. When the task is dropped, the decision is
    /// open again as it was. Until then nothing is chosen by itself, and a
    /// person can still answer.
    Defer {
        /// Its id, such as D-3.
        decision: String,
        /// The task, such as T-7. It has not ended, and it does not wait for this
        /// decision itself.
        #[arg(long)]
        until: String,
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
pub struct ViewArgs {
    /// Only the questions that this person has to answer. Those of the user
    /// include the ones that wait for a task first.
    #[arg(long = "for")]
    whose: Option<Whose>,
    /// `blocking`: by the number of tasks that wait. `priority`: by the
    /// priority that the draft gives. The older question goes first when two are
    /// equal.
    #[arg(long, value_enum, default_value_t = Sort::Blocking)]
    sort: Sort,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Whose {
    User,
    Driver,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Sort {
    Blocking,
    Priority,
}

impl ViewArgs {
    fn whose(&self) -> String {
        let whose = self.whose.map(|whose| match whose {
            Whose::User => "user",
            Whose::Driver => "driver",
        });
        whose.unwrap_or_default().to_owned()
    }

    fn sort(&self) -> String {
        match self.sort {
            Sort::Blocking => "blocking",
            Sort::Priority => "priority",
        }
        .to_owned()
    }
}

/// The most columns of a quoted line. A longer one goes on in the next line,
/// behind a mark of its own. A terminal of 80 columns would wrap it without one,
/// and the rest would read as the words of the core.
const QUOTED_WIDTH: usize = 72;

/// The most columns of a line of the core.
const CORE_WIDTH: usize = 79;

fn printed(page: &pb::DecisionPage) -> Vec<String> {
    let mut out = Vec::new();
    for line in &page.lines {
        if line.quoted {
            out.extend(wrapped(&escaped(&line.text)).map(|part| format!("  | {part}")));
        } else if line.command {
            out.push(line.text.clone());
        } else {
            out.extend(filled(&line.text));
        }
    }
    out
}

/// A line of the core in lines of at most [`CORE_WIDTH`] columns, with the indent
/// of the first. A command between backticks stays whole, so that a person can
/// copy it.
fn filled(text: &str) -> Vec<String> {
    let words = text.trim_start();
    let indent = " ".repeat(text.len() - words.len());
    let mut pieces: Vec<String> = Vec::new();
    let mut in_command = false;
    for word in words.split(' ') {
        match pieces.last_mut() {
            Some(command) if in_command => {
                command.push(' ');
                command.push_str(word);
            }
            Some(_) | None => pieces.push(word.to_owned()),
        }
        in_command ^= word.matches('`').count() % 2 == 1;
    }
    let mut lines: Vec<String> = Vec::new();
    for piece in pieces {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + piece.chars().count() <= CORE_WIDTH => {
                line.push(' ');
                line.push_str(&piece);
            }
            Some(_) | None => lines.push(format!("{indent}{piece}")),
        }
    }
    lines
}

/// The text in parts of at most [`QUOTED_WIDTH`] columns, broken at spaces where
/// it has any. A character that is not ASCII counts as two columns, as the widest
/// ones are.
fn wrapped(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    // Each part takes a character, so the length bounds the parts. A mistake in
    // the width then fails a test, where a loop without an end takes all memory.
    (0..=text.len()).map_while(move |_| {
        let text = rest?;
        let mut columns = 0;
        let too_far = text.char_indices().find(|(_, c)| {
            columns += if c.is_ascii() { 1 } else { 2 };
            columns > QUOTED_WIDTH
        });
        let Some((end, over)) = too_far else {
            return rest.take();
        };
        let (line, _) = text.split_at(end);
        let space = line.rfind(' ').filter(|_| over != ' ');
        let (line, after) = text.split_at(space.filter(|at| *at > 0).unwrap_or(end));
        rest = Some(after.strip_prefix(' ').unwrap_or(after));
        Some(line)
    })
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

/// One more sentence, if the core has one.
fn then(sentence: &str) -> String {
    if sentence.is_empty() {
        String::new()
    } else {
        format!(". {sentence}")
    }
}

pub(crate) async fn run(
    client: &mut Client,
    key: String,
    command: DecisionCommand,
) -> Result<Vec<String>, Error> {
    match command {
        DecisionCommand::List { view, all, skip } => {
            let request = pb::DecisionListRequest {
                whose: view.whose(),
                sort: view.sort(),
                skip,
                all,
            };
            Ok(printed(&client.decision_list(request).await?.into_inner()))
        }
        DecisionCommand::Next(view) => {
            let request = pb::DecisionNextRequest {
                whose: view.whose(),
                sort: view.sort(),
            };
            Ok(printed(&client.decision_next(request).await?.into_inner()))
        }
        DecisionCommand::Show { decision, draft } => {
            let request = pb::DecisionShowRequest {
                decision_id: decision,
                draft_no: draft.unwrap_or_default(),
            };
            Ok(printed(&client.decision_show(request).await?.into_inner()))
        }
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
                 closed{}",
                reply.event_seq,
                duplicate_note(reply.duplicate),
                reply.option,
                then(&reply.goes_on)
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
                "withdrew {decision} as event {}{}: it is closed with no answer{}",
                reply.event_seq,
                duplicate_note(reply.duplicate),
                then(&reply.goes_on)
            )])
        }
        DecisionCommand::Steer { decision, proposal } => {
            steer(client, key, decision, proposal).await
        }
        DecisionCommand::Defer { decision, until } => defer(client, key, decision, until).await,
    }
}

async fn steer(
    client: &mut Client,
    key: String,
    decision: String,
    proposal: String,
) -> Result<Vec<String>, Error> {
    let request = pb::DecisionSteerRequest {
        idempotency_key: key,
        decision_id: decision.clone(),
        proposal,
    };
    let reply = client.decision_steer(request).await?.into_inner();
    Ok(vec![format!(
        "steered {decision} as event {}{}: {} looks into the proposal. {}",
        reply.event_seq,
        duplicate_note(reply.duplicate),
        reply.task_id,
        reply.standing
    )])
}

async fn defer(
    client: &mut Client,
    key: String,
    decision: String,
    until: String,
) -> Result<Vec<String>, Error> {
    let request = pb::DecisionDeferRequest {
        idempotency_key: key,
        decision_id: decision.clone(),
        until: until.clone(),
    };
    let reply = client.decision_defer(request).await?.into_inner();
    Ok(vec![format!(
        "deferred {decision} until {until} as event {}{}. {}",
        reply.event_seq,
        duplicate_note(reply.duplicate),
        reply.standing
    )])
}
