//! `core`: the operator CLI (04-strategy.md, Skeleton specification, J86).
//! It talks to the core's Operator API over TLS with an operator token. Each
//! invocation carries an idempotency key, printed to stderr, so a command
//! whose answer was lost is retried with `--idem-key <key>` and recorded
//! once.

use clap::{Args, Parser, Subcommand};
use fc_proto::link;
use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_client::OperatorClient;
use fc_proto::shown::escaped;
use std::io::Read as _;
use std::path::PathBuf;
use std::time::Duration;
use tonic::metadata::MetadataValue;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};

mod boots;
mod decision;
mod surgery;
pub use decision::DecisionCommand;
pub use surgery::SurgeryCommand;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Parser)]
#[command(name = "core", version, about = "Operate the factory core")]
pub struct Cli {
    /// The core's Operator API.
    #[arg(
        long,
        env = "FC_ENDPOINT",
        default_value = "https://localhost:7443",
        global = true
    )]
    pub endpoint: String,
    /// The CA that signed the core's certificate (the development CA the
    /// core writes to its TLS directory as ca.pem).
    #[arg(long, env = "FC_CA", global = true)]
    pub ca: Option<PathBuf>,
    /// A file holding the operator token; else `FC_OPERATOR_TOKEN`.
    #[arg(long, env = "FC_OPERATOR_TOKEN_FILE", global = true)]
    pub token_file: Option<PathBuf>,
    /// Retry a command under the key an earlier invocation printed.
    #[arg(long, global = true)]
    pub idem_key: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(subcommand)]
    Repo(RepoCommand),
    #[command(subcommand)]
    Host(HostCommand),
    #[command(subcommand)]
    Task(TaskCommand),
    #[command(subcommand)]
    Attempt(AttemptCommand),
    #[command(subcommand)]
    Effect(EffectCommand),
    #[command(subcommand)]
    Judgment(JudgmentCommand),
    #[command(subcommand)]
    Decision(DecisionCommand),
    #[command(subcommand)]
    Stop(StopCommand),
    #[command(subcommand)]
    Surgery(SurgeryCommand),
    /// STOPs, tasks, hosts, pools and alerts as the core sees them.
    Status,
    /// What launches next, and why each task and review waits. A number is the
    /// place among the tasks that are ready. `-` marks one that waits for a
    /// time, a task or a decision.
    Queue,
    /// Print a link to the page, where you read the open questions and answer them. It
    /// signs you in as the owner of the token. It works once, within 2 minutes, and ends
    /// your last session there.
    Page,
}

#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Enrol a repo; the core then applies its settings.
    Add {
        /// owner/repo
        repo: String,
        #[arg(long)]
        integration_branch: String,
        /// The GitHub App installation; absent in the dev credential mode.
        #[arg(long)]
        installation_id: Option<u64>,
        #[arg(long, value_delimiter = ',')]
        spec_paths: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum HostCommand {
    /// Enrol a host; prints its enrolment token once.
    Add {
        name: String,
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        #[arg(long)]
        load_ceiling_pct: Option<u32>,
        #[arg(long)]
        max_jobs: Option<u32>,
        /// This host's daemon runs the usage probe of this pool.
        #[arg(long)]
        usage_probe: Option<String>,
    },
    /// Take a host out for good, one that keeps breaking its runs. They end and
    /// start again on another host, but the core drops the task of a run that nobody
    /// wants any more, as one of a withdrawn goal or of a replaced option. The token
    /// of the host opens nothing any more. To use the machine again, enrol it under
    /// another name.
    Revoke {
        host: String,
        /// The open surgery that this belongs to, such as S-3: `core surgery open`
        /// opens one. Only the user can revoke a host without one.
        #[arg(long)]
        surgery: Option<String>,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AttemptCommand {
    /// End a run that is stuck. Its job starts again with a new run, and the
    /// death does not count. A task that nobody wants any more, as one of a withdrawn
    /// goal or of a replaced option, is dropped in place of a new run.
    Kill {
        /// Its job and its number, such as J-41/2, as `core status` shows it.
        attempt: String,
        /// The open surgery that this belongs to, such as S-3: `core surgery open`
        /// opens one.
        #[arg(long)]
        surgery: Option<String>,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum EffectCommand {
    /// Try every effect on GitHub that the core gave up again, after its
    /// cause is gone.
    Retry {
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum JudgmentCommand {
    /// Print a verdict of the factory, its reason and each finding.
    Show {
        /// Its id, such as V-3.
        judgment: String,
    },
    /// Say that a judgment is wrong, for whoever tunes the factory later. It
    /// changes no verdict and no decision, and the first flag stands.
    Flag {
        /// Its id, such as V-3.
        judgment: String,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum StopCommand {
    /// Stop launching or landing until a time, for all work or for a part of
    /// it. The repairs of pull requests go on, with the reviews of what they
    /// push. A STOP with the scope `hard` holds both, and one with the scope
    /// `repairs` holds the repairs alone. It replaces the STOP of its scope that
    /// is on. Only the user may.
    Set {
        /// `hard`: nothing is launched, also no repair of a pull request and no
        /// `unstick`. Live runs go on until they end, and merging goes on.
        /// `landing`: the core arms nothing, also no repaired pull request, and
        /// takes out what it armed, and what is ready to land and somebody else
        /// queued before the STOP. `repairs`: the core starts no repair of a
        /// pull request, and launches none that waits.
        /// `host-tag=<tag>`: no host with the tag gets a new job, but for a
        /// repair that no other host takes. `area=<area>` and
        /// `task-class=<kind>:<area>:<tag,tag>`, as `worker:ui:linux`: no such
        /// task is launched.
        #[arg(long)]
        scope: String,
        /// From now, as `45m`, `2h` or `3d`, at most 90 days, or a time with
        /// its offset, as `2026-12-24T18:00+01:00`.
        #[arg(long)]
        until: String,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
    /// End a STOP before its time. Only the user may.
    Clear {
        /// As it was set, for example `hard` or `area=ui`.
        #[arg(long)]
        scope: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum TaskCommand {
    Add(TaskAdd),
    /// Clear a red, conflicting, queue-failed or refused PR, one that cannot be
    /// opened, one that GitHub does not queue, one that was merged into another
    /// branch than the integration branch, or a relaunch-cap block, with a new
    /// worker job.
    Unstick {
        task: String,
        /// The open surgery that this belongs to, such as S-3: `core surgery open`
        /// opens one. Its close takes back an `unstick` that still waits.
        #[arg(long)]
        surgery: Option<String>,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
    /// End a queued, paused or blocked task whose work is not needed, or a
    /// running one whose pull request was merged into another branch. This is
    /// final. The drop of a task that repairs a pull request also ends the
    /// automatic repairs of that pull request, and leaves it open.
    Drop {
        task: String,
        /// Write a text that starts with a hyphen as `--reason=-x`.
        #[arg(long)]
        reason: String,
    },
    /// Let a task that has not started launch without the work of another.
    RemoveDep {
        task: String,
        /// The task that it no longer waits for.
        dep: String,
    },
    /// Give a task that has not ended another priority. It launches in that
    /// place from now on, and so do the reviews of its pull request, unless
    /// a fix row pushed the head.
    SetPriority {
        task: String,
        /// P0, P1, P2 or P3. P0 goes first, and the pace of usage does not hold
        /// it.
        priority: String,
    },
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("lane").required(true))]
pub struct TaskAdd {
    #[arg(long)]
    pub repo: String,
    #[arg(long)]
    pub title: String,
    #[arg(long, default_value = "worker")]
    pub kind: String,
    #[arg(long, group = "lane")]
    pub goal: Option<String>,
    #[arg(long, group = "lane")]
    pub maintenance: bool,
    #[arg(long)]
    pub priority: String,
    #[arg(long, value_delimiter = ',')]
    pub footprint_files: Vec<String>,
    #[arg(long)]
    pub footprint_area: String,
    #[arg(long, value_delimiter = ',')]
    pub tags: Vec<String>,
    #[arg(long, value_delimiter = ',')]
    pub deps: Vec<String>,
    #[arg(long)]
    pub text_file: Option<PathBuf>,
}

fn operator_token(file: Option<&PathBuf>) -> Result<String, Error> {
    let token = match file {
        Some(path) => std::fs::read_to_string(path)?,
        None => std::env::var("FC_OPERATOR_TOKEN")
            .map_err(|_| "set FC_OPERATOR_TOKEN or --token-file to an operator token")?,
    };
    Ok(token.trim().to_owned())
}

fn new_key() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

type Auth = Box<dyn FnMut(tonic::Request<()>) -> Result<tonic::Request<()>, tonic::Status> + Send>;

type Client = OperatorClient<tonic::service::interceptor::InterceptedService<Channel, Auth>>;

const PING_EVERY: Duration = Duration::from_secs(10);
/// For a core behind a proxy, which answers the pings itself.
const ANSWER_WITHIN: Duration = Duration::from_mins(5);

/// What to do about a command that had no answer.
fn after_no_answer(command: &Command) -> String {
    if let Command::Host(HostCommand::Add { name, .. }) = command {
        return format!(
            "The core can have enrolled the host, and nobody saw its token. {}. When the core \
             does not know the host, nothing was recorded",
            without_token(name)
        );
    }
    "The core can have recorded the command: repeat it with the same --idem-key".to_owned()
}

/// A token is shown once, and the core keeps only its hash (J57).
fn without_token(host: &str) -> String {
    format!(
        "Without the token, take it out with `core host revoke {host} --reason <text>` and enrol \
         the machine under another name"
    )
}

/// The error of a call. When the connection failed, or no answer came, nobody knows
/// what became of a command, and `advice` says what to do.
fn unanswered(error: Error, advice: Option<&str>) -> Error {
    let status = error.downcast_ref::<tonic::Status>();
    // An answer of the core has no cause on this side.
    let Some(why) = status.and_then(std::error::Error::source) else {
        return error;
    };
    let why = link::whole(why);
    match advice {
        Some(advice) => format!("the core gave no answer: {why}. {advice}").into(),
        None => format!("the core gave no answer: {why}").into(),
    }
}

async fn connect(cli: &Cli) -> Result<Client, Error> {
    fc_github::install_crypto_provider();
    let endpoint = Endpoint::from_shared(cli.endpoint.clone())?;
    let mut tls = ClientTlsConfig::new();
    if let Some(ca) = &cli.ca {
        tls = tls.ca_certificate(Certificate::from_pem(std::fs::read(ca)?));
    }
    if let Some(host) = endpoint.uri().host() {
        tls = tls.domain_name(host.trim_matches(['[', ']']));
    }
    // A core that stands still answers no ping. One that is only busy does, and it
    // ends itself when Postgres leaves it without an answer (flow 8, F8-J21).
    let endpoint = endpoint
        .tls_config(tls)?
        .http2_keep_alive_interval(PING_EVERY)
        .keep_alive_timeout(link::CONNECT_WITHIN)
        .timeout(ANSWER_WITHIN);
    let channel = link::connect(&endpoint).await?;
    let bearer: MetadataValue<_> =
        format!("Bearer {}", operator_token(cli.token_file.as_ref())?).parse()?;
    let auth: Auth = Box::new(move |mut request: tonic::Request<()>| {
        request
            .metadata_mut()
            .insert("authorization", bearer.clone());
        Ok(request)
    });
    Ok(OperatorClient::with_interceptor(channel, auth))
}

fn duplicate_note(duplicate: bool) -> &'static str {
    if duplicate {
        " (already recorded under this key)"
    } else {
        ""
    }
}

/// Runs one invocation and returns what it prints.
pub async fn run(cli: Cli) -> Result<String, Error> {
    let mut client = connect(&cli).await?;
    let key = match &cli.idem_key {
        Some(key) => key.clone(),
        None => new_key()?,
    };
    let records = !matches!(
        cli.command,
        Command::Status
            | Command::Queue
            | Command::Page
            | Command::Judgment(JudgmentCommand::Show { .. })
            | Command::Surgery(SurgeryCommand::List)
            | Command::Decision(
                DecisionCommand::List { .. }
                    | DecisionCommand::Next(_)
                    | DecisionCommand::Show { .. }
            )
    );
    #[expect(
        clippy::print_stderr,
        reason = "the key goes to stderr so stdout stays the command's output"
    )]
    if records {
        eprint!(
            "{}",
            one_line(&format!(
                "idempotency key: {key} (retry with --idem-key {key})"
            ))
        );
    }
    let advice = records.then(|| after_no_answer(&cli.command));
    let lines = call(&mut client, key, cli.command)
        .await
        .map_err(|error| unanswered(error, advice.as_deref()))?;
    Ok(lines.iter().map(|line| one_line(line)).collect())
}

async fn call(client: &mut Client, key: String, command: Command) -> Result<Vec<String>, Error> {
    Ok(match command {
        Command::Repo(RepoCommand::Add {
            repo,
            integration_branch,
            installation_id,
            spec_paths,
        }) => {
            let reply = client
                .repo_add(pb::RepoAddRequest {
                    idempotency_key: key,
                    repo: repo.clone(),
                    integration_branch,
                    installation_id,
                    spec_paths,
                })
                .await?
                .into_inner();
            vec![format!(
                "enrolled {repo} as event {}{}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        Command::Host(command) => host(client, key, command).await?,
        Command::Attempt(AttemptCommand::Kill {
            attempt,
            surgery,
            reason,
        }) => surgery::kill(client, key, attempt, surgery, reason).await?,
        Command::Task(command) => task(client, key, command).await?,
        Command::Effect(EffectCommand::Retry { reason }) => {
            let reply = client
                .effect_retry(pb::EffectRetryRequest {
                    idempotency_key: key,
                    reason,
                })
                .await?
                .into_inner();
            vec![format!(
                "every given-up effect is tried again as event {}{}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        Command::Decision(command) => decision::run(client, key, command).await?,
        Command::Stop(command) => stop(client, key, command).await?,
        Command::Surgery(command) => surgery::run(client, key, command).await?,
        Command::Status => status(&client.status(pb::StatusRequest {}).await?.into_inner()),
        Command::Queue => queue(&client.queue(pb::QueueRequest {}).await?.into_inner()),
        Command::Judgment(command) => judgment(client, key, command).await?,
        Command::Page => page(client.page_link(pb::PageLinkRequest {}).await?.into_inner()),
    })
}

async fn host(
    client: &mut Client,
    key: String,
    command: HostCommand,
) -> Result<Vec<String>, Error> {
    match command {
        HostCommand::Add {
            name,
            tags,
            load_ceiling_pct,
            max_jobs,
            usage_probe,
        } => {
            let request = pb::HostAddRequest {
                idempotency_key: key,
                name,
                tags,
                load_ceiling_pct,
                max_jobs,
                usage_probe_pool: usage_probe.unwrap_or_default(),
            };
            Ok(host_added(&client.host_add(request).await?.into_inner()))
        }
        HostCommand::Revoke {
            host,
            surgery,
            reason,
        } => surgery::revoke(client, key, host, surgery, reason).await,
    }
}

async fn task(
    client: &mut Client,
    key: String,
    command: TaskCommand,
) -> Result<Vec<String>, Error> {
    Ok(match command {
        TaskCommand::Add(add) => task_add(client, key, add).await?,
        TaskCommand::Unstick {
            task,
            surgery,
            reason,
        } => {
            let reply = client
                .task_unstick(pb::TaskUnstickRequest {
                    idempotency_key: key,
                    task_id: task.clone(),
                    reason,
                    surgery_id: surgery.unwrap_or_default(),
                })
                .await?
                .into_inner();
            let stop = if reply.stopped_by.is_empty() {
                String::new()
            } else {
                format!(": the {} holds it back", reply.stopped_by)
            };
            vec![format!(
                "unstuck {task} as event {}{}{stop}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        TaskCommand::Drop { task, reason } => {
            let reply = client
                .task_drop(pb::TaskDropRequest {
                    idempotency_key: key,
                    task_id: task.clone(),
                    reason,
                })
                .await?
                .into_inner();
            let closes = if reply.closes.is_empty() {
                String::new()
            } else {
                let prs = reply.closes.join(" and ");
                format!(": the core closes {prs}, and deletes no branch")
            };
            let repairs = if reply.unrepaired.is_empty() {
                String::new()
            } else {
                format!(": the core repairs {} no more by itself", reply.unrepaired)
            };
            vec![format!(
                "dropped {task} as event {}{}{closes}{repairs}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        TaskCommand::RemoveDep { task, dep } => {
            let reply = client
                .task_remove_dep(pb::TaskRemoveDepRequest {
                    idempotency_key: key,
                    task_id: task.clone(),
                    dep: dep.clone(),
                })
                .await?
                .into_inner();
            vec![format!(
                "removed the dep of {task} on {dep} as event {}{}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
        TaskCommand::SetPriority { task, priority } => {
            let reply = client
                .task_set_priority(pb::TaskSetPriorityRequest {
                    idempotency_key: key,
                    task_id: task.clone(),
                    priority,
                })
                .await?
                .into_inner();
            vec![format!(
                "set {task} from {} to {} as event {}{}: {}",
                reply.from,
                reply.to,
                reply.event_seq,
                duplicate_note(reply.duplicate),
                reply.standing
            )]
        }
    })
}

/// The link has a line of its own, so that a terminal can open it.
fn page(link: pb::PageLinkReply) -> Vec<String> {
    let mut lines = vec![
        link.url,
        format!(
            "It signs you in as the {}. It works once, within 2 minutes. Paste it into the address \
             bar of your browser, and do not pass it to a command: every user of this machine can \
             read the arguments of a command.",
            link.person
        ),
    ];
    let (began, again) = (link.last_session_began, link.last_link_used_again);
    if !again.is_empty() {
        lines.push(format!(
            "Your last link was used twice: at {began}, and again at {again}, which ended the \
             session of the first use. If one of the two was not you, another program read the \
             link, and could answer in your name in between."
        ));
    } else if !began.is_empty() {
        lines.push(format!(
            "It ended the session that began at {began}. If that was not yours, another program \
             used your last link, and could answer in your name since then."
        ));
    }
    lines
}

async fn judgment(
    client: &mut Client,
    key: String,
    command: JudgmentCommand,
) -> Result<Vec<String>, Error> {
    Ok(match command {
        JudgmentCommand::Show { judgment } => {
            let request = pb::JudgmentShowRequest {
                judgment_id: judgment,
            };
            shown(&client.judgment_show(request).await?.into_inner())
        }
        JudgmentCommand::Flag { judgment, reason } => {
            let request = pb::JudgmentFlagRequest {
                idempotency_key: key,
                judgment_id: judgment.clone(),
                reason,
            };
            let reply = client.judgment_flag(request).await?.into_inner();
            vec![format!(
                "flagged {judgment} as event {}{}: nothing else changes",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
    })
}

async fn stop(
    client: &mut Client,
    key: String,
    command: StopCommand,
) -> Result<Vec<String>, Error> {
    Ok(match command {
        StopCommand::Set {
            scope,
            until,
            reason,
        } => {
            let reply = client
                .stop_set(pb::StopSetRequest {
                    idempotency_key: key,
                    scope,
                    until,
                    reason,
                })
                .await?
                .into_inner();
            vec![format!(
                "{} STOP until {} as event {}{}: {}",
                reply.scope,
                reply.until,
                reply.event_seq,
                duplicate_note(reply.duplicate),
                reply.effect
            )]
        }
        StopCommand::Clear { scope } => {
            let reply = client
                .stop_clear(pb::StopClearRequest {
                    idempotency_key: key,
                    scope: scope.clone(),
                })
                .await?
                .into_inner();
            let newer = if reply.newer.is_empty() {
                String::new()
            } else {
                format!(": {}", reply.newer)
            };
            vec![format!(
                "cleared the {scope} STOP as event {}{}{newer}",
                reply.event_seq,
                duplicate_note(reply.duplicate)
            )]
        }
    })
}

fn host_added(reply: &pb::HostAddReply) -> Vec<String> {
    if reply.duplicate {
        return vec![format!(
            "host {} was enrolled by this key before. Its token was in that answer only. {}",
            reply.host_id,
            without_token(&reply.host_id)
        )];
    }
    vec![
        format!(
            "enrolled host {} as event {}",
            reply.host_id, reply.event_seq
        ),
        format!("token (shown once): {}", reply.enrolment_token),
    ]
}

async fn task_add(client: &mut Client, key: String, add: TaskAdd) -> Result<Vec<String>, Error> {
    let text = match &add.text_file {
        Some(path) => std::fs::read_to_string(path)?,
        None => String::new(),
    };
    let lane = match add.goal {
        Some(goal) => pb::task_add_request::Lane::Goal(goal),
        None => pb::task_add_request::Lane::Maintenance(add.maintenance),
    };
    let reply = client
        .task_add(pb::TaskAddRequest {
            idempotency_key: key,
            repo: add.repo,
            title: add.title,
            kind: add.kind,
            lane: Some(lane),
            priority: add.priority,
            footprint_files: add.footprint_files,
            footprint_area: add.footprint_area,
            tags: add.tags,
            deps: add.deps,
            text,
        })
        .await?
        .into_inner();
    Ok(vec![format!(
        "created {} as event {}{}",
        reply.task_id,
        reply.event_seq,
        duplicate_note(reply.duplicate)
    )])
}

/// Why something waits, or nothing when it does not. The reason can hold the
/// tags of a row, which a run may have written.
fn held(wait: &str) -> String {
    if wait.is_empty() {
        String::new()
    } else {
        format!(" held: {}", quoted(wait))
    }
}

/// A text from outside, between quotes that it cannot close.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', r#"\""#))
}

fn questions(open: u32) -> Option<String> {
    let waits = "for a person: `core decision next` shows";
    match open {
        0 => None,
        1 => Some(format!("1 question waits {waits} it")),
        n => Some(format!("{n} questions wait {waits} the first")),
    }
}

fn host_line(host: &pb::HostStatus) -> String {
    let missing: Vec<String> = host.unavailable.iter().map(|r| quoted(r)).collect();
    let missing = if missing.is_empty() {
        String::new()
    } else {
        format!(", without {}", missing.join(", "))
    };
    format!(
        "host {} {} ({} live attempts){missing}",
        host.host_id, host.state, host.live_attempts
    )
}

fn status(reply: &pb::StatusReply) -> Vec<String> {
    let mut lines = vec![format!("last event {}", reply.last_event_seq)];
    lines.extend(reply.stops.iter().map(|s| {
        let reason = quoted(&s.reason);
        format!(
            "stop {} since {} until {} reason: {reason}",
            s.scope, s.since, s.until
        )
    }));
    lines.extend(questions(reply.questions));
    lines.extend(surgery::open_ones(reply));
    for t in &reply.tasks {
        let blocked = if t.blocked_reason.is_empty() {
            String::new()
        } else {
            format!(" blocked: {}", t.blocked_reason)
        };
        let wait = held(&t.wait);
        let dropped = if t.drop_reason.is_empty() {
            String::new()
        } else {
            format!(" reason: {}", quoted(&t.drop_reason))
        };
        let unlinked = if t.unlinked_pr.is_empty() {
            String::new()
        } else {
            format!(" | {}", t.unlinked_pr)
        };
        let job = if t.current_job.is_empty() {
            String::new()
        } else {
            format!(
                " | {}/{} {} on {} ({} counted deaths)",
                t.current_job, t.attempt, t.attempt_state, t.host_id, t.counted_deaths
            )
        };
        let prs: Vec<String> = t
            .prs
            .iter()
            .map(|pr| {
                let review = if pr.review.is_empty() {
                    String::new()
                } else {
                    format!(", review: {}", pr.review)
                };
                let held = if pr.review_held_by.is_empty() {
                    String::new()
                } else {
                    format!(", review held by {}", pr.review_held_by)
                };
                let stopped = if pr.landing_held_by.is_empty() {
                    String::new()
                } else {
                    format!(", held by {}", pr.landing_held_by)
                };
                let close = if pr.close.is_empty() {
                    String::new()
                } else {
                    format!(", {}", pr.close)
                };
                format!(
                    " | {}#{} {} at {}{review}{held}{stopped}{close}",
                    pr.repo, pr.number, pr.landing_state, pr.head_sha
                )
            })
            .collect();
        lines.push(format!(
            "task {} [{}] {}{blocked}{wait}{dropped}{job}{}{unlinked} {}",
            t.task_id,
            t.priority,
            t.state,
            prs.concat(),
            quoted(&t.title)
        ));
    }
    lines.extend(reply.jobs.iter().map(|j| job(j, &held(&j.wait))));
    lines.extend(reply.failed_jobs.iter().map(|j| job(j, " failed")));
    lines.extend(reply.hosts.iter().map(host_line));
    lines.extend(reply.pools.iter().map(|p| {
        format!(
            "pool {} {} 5h {}% 7d {}%",
            p.pool, p.state, p.five_h_pct, p.seven_d_pct
        )
    }));
    lines.extend(boots::lines(reply));
    lines.extend(
        reply
            .alerts
            .iter()
            .map(|a| format!("alert {} {} {}", a.kind, a.subject, a.detail)),
    );
    lines.extend(surgery::refusal(reply));
    lines
}

fn queue(reply: &pb::QueueReply) -> Vec<String> {
    let unsticks = match reply.unsticks.len() {
        0 => String::new(),
        1 => ", 1 unstick held".to_owned(),
        n => format!(", {n} unsticks held"),
    };
    let why = if reply.stopped_wait.is_empty() {
        String::new()
    } else {
        format!(
            "; held most often by {}: {}",
            reply.stopped_by,
            quoted(&reply.stopped_wait)
        )
    };
    let mut lines = vec![format!(
        "{} running, {} ready but held, {} not ready yet{unsticks}{why}",
        reply.running, reply.candidates, reply.waiting
    )];
    lines.extend(reply.pools.iter().map(|p| {
        format!(
            "pool {} {} | 5 h: {} | 7 d: {} | the pool lets work that is not P0 start: {}",
            p.pool,
            p.mode,
            window(p.five_h.as_ref()),
            window(p.seven_d.as_ref()),
            p.next_start
        )
    }));
    let line = |place: &str, l: &pb::QueueLine| {
        let band = if l.band.is_empty() {
            String::new()
        } else {
            format!(" {}", l.band)
        };
        format!(
            "{place} {} [{}]{band} | since {}: {} | {}",
            l.id,
            l.priority,
            l.since,
            quoted(&l.wait),
            quoted(&l.title)
        )
    };
    lines.extend(reply.unsticks.iter().map(|l| line("unstick", l)));
    lines.extend(reply.queue.iter().map(|l| {
        let place = l.number.map_or_else(|| "-".to_owned(), |n| format!("{n}."));
        line(&place, l)
    }));
    if reply.left_out > 0 {
        lines.push(format!("{} more wait behind these", reply.left_out));
    }
    lines
}

/// The use of a window against its pacing line.
fn window(seen: Option<&pb::QueueWindow>) -> String {
    match seen {
        None => "no sample".to_owned(),
        Some(pb::QueueWindow { used, line: None }) => {
            format!("{used} used, and it has reset since")
        }
        Some(pb::QueueWindow {
            used,
            line: Some(line),
        }) => format!("{used} used, line {line}"),
    }
}

fn job(j: &pb::JobStatus, state: &str) -> String {
    let rejects = if j.rejects == 0 {
        String::new()
    } else {
        format!(", {} counted rejects", j.rejects)
    };
    let attempt = if j.attempt == 0 {
        String::new()
    } else {
        format!(
            " | {}/{} {} on {} ({} counted deaths{rejects})",
            j.job_id, j.attempt, j.attempt_state, j.host_id, j.counted_deaths
        )
    };
    format!(
        "job {} [{}] {} {}{state}{attempt}",
        j.job_id, j.priority, j.kind, j.subject
    )
}

fn shown(judgment: &pb::JudgmentShowReply) -> Vec<String> {
    let mut lines = vec![
        format!(
            "{} {} {} {} from {}",
            judgment.judgment_id,
            judgment.kind,
            judgment.verdict,
            judgment.subject,
            judgment.job_id
        ),
        format!("reason: {}", judgment.reason),
    ];
    if !judgment.flagged_by.is_empty() {
        lines.push(format!(
            "flagged by the {}: {}",
            judgment.flagged_by, judgment.flag_reason
        ));
    }
    if !judgment.rated.is_empty() {
        lines.push(format!("rates the recommended option: {}", judgment.rated));
    }
    let list = |what: &str, items: &[String]| -> Vec<String> {
        items.iter().map(|item| format!("{what}: {item}")).collect()
    };
    lines.extend(list(
        "cannot be undone, option",
        &judgment.irreversible_options,
    ));
    lines.extend(list("looked at", &judgment.evidence));
    let steps = judgment.plan.iter().zip(1..);
    lines.extend(steps.map(|(step, n)| format!("step {n} of the plan: {step}")));
    lines.extend(match judgment.handoff.as_str() {
        "" => None,
        "self" => Some("carried out by: the investigator itself".to_owned()),
        _ => Some("carried out by: the next fix round".to_owned()),
    });
    if !judgment.redesign_question.is_empty() {
        lines.push(format!("to decide: {}", judgment.redesign_question));
    }
    for f in &judgment.findings {
        let weight = if f.blocking { "blocking" } else { "note" };
        let line = f.line.map_or_else(String::new, |line| format!(":{line}"));
        lines.extend([
            format!("{} {weight} {}{line}", f.id, f.file),
            format!("  what: {}", f.what),
            format!("  why: {}", f.why),
            format!("  way out: {}", f.way_out),
        ]);
        if !f.repeats.is_empty() {
            lines.push(format!("  repeats: {}", f.repeats));
        }
        if !f.repeats_unknown.is_empty() {
            lines.push(format!(
                "  repeats: {}, which the last verdict does not have",
                f.repeats_unknown
            ));
        }
    }
    for answer in &judgment.previous {
        let now = if answer.fixed { "fixed" } else { "not fixed" };
        lines.extend([
            format!("answer to {}: {now}", answer.finding),
            format!("  why: {}", answer.why),
        ]);
    }
    lines
}

/// A line of output with what a person would not see escaped, and its end.
/// Every line but clap's own goes through here: titles, findings and paths
/// come from outside, and a newline in one would forge a line.
#[must_use]
pub fn one_line(line: &str) -> String {
    let mut out = escaped(line);
    out.push('\n');
    out
}
