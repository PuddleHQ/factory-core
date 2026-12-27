use clap::{Parser, Subcommand};
use std::io::Read as _;
use std::path::PathBuf;

/// The factory's deterministic core.
#[derive(Parser)]
#[command(name = "factory-core", version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Boot the core and serve `HostLink` and Operator over TLS.
    Run {
        #[arg(long, env = "FC_CONFIG")]
        config: PathBuf,
    },
    /// Dump the database into the folder of `[backup]` in the config, and remove
    /// the oldest dumps over its `keep`. The core may run meanwhile.
    Dump {
        #[arg(long, env = "FC_CONFIG")]
        config: PathBuf,
    },
    /// Restore a dump into a new database, on the server of `database_url`. No
    /// database that exists is changed. No core boots on the new one yet.
    Restore {
        #[arg(long, env = "FC_CONFIG")]
        config: PathBuf,
        /// The dump, with its `.json` beside it.
        #[arg(long)]
        dump: PathBuf,
        /// The name of the new database.
        #[arg(long)]
        into: String,
    },
    /// Delete the stored state, which the next boot makes again from the log. Nothing else
    /// changes. For a direct repair of a core that takes no commands: stop the core first.
    ForgetProjection {
        #[arg(long, env = "FC_CONFIG")]
        config: PathBuf,
    },
    /// Write down that the core ended again and again and was given up, for the next
    /// boot to record. The unit that the core's `OnFailure=` starts runs it, with the
    /// end of the journal of the core on stdin. It needs no database.
    CrashMarker {
        #[arg(long, env = "FC_CONFIG")]
        config: PathBuf,
        /// How the core ended the last time: a number, or the name of a signal.
        #[arg(long, default_value = "", allow_hyphen_values = true)]
        exit_status: String,
        /// The folder for the marker when the config cannot be read. Give the
        /// `state_dir` of the config: a boot looks nowhere else.
        #[arg(long)]
        state_dir: Option<PathBuf>,
    },
    /// Print the hash of a token read from stdin, for `operator_tokens`.
    TokenHash,
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let outcome = match Args::parse().command {
        Command::Run { config } => match fc_core::config::Config::load(&config) {
            Ok(config) => fc_core::run(config).await,
            Err(e) => Err(e.into()),
        },
        Command::Dump { config } => match fc_core::config::backup(&config) {
            Ok((url, backup)) => fc_core::backup::dump(&url, &backup, fc_core::writer::now()).await,
            Err(e) => Err(e.into()),
        },
        Command::Restore { config, dump, into } => match fc_core::config::backup(&config) {
            Ok((url, backup)) => {
                let now = fc_core::writer::now();
                fc_core::backup::restore(&url, &backup, &dump, &into, now).await
            }
            Err(e) => Err(e.into()),
        },
        Command::ForgetProjection { config } => match fc_core::config::database_url(&config) {
            Ok(url) => fc_core::boot::forget_projection(&url).await,
            Err(e) => Err(e.into()),
        },
        Command::CrashMarker {
            config,
            exit_status,
            state_dir,
        } => fc_core::crash::mark(
            &config,
            state_dir,
            &exit_status,
            std::io::stdin(),
            fc_core::writer::now(),
        ),
        Command::TokenHash => {
            let mut token = String::new();
            std::io::stdin()
                .read_to_string(&mut token)
                .map(|_| {
                    #[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
                    {
                        println!("{}", fc_core::config::token_hash(&token));
                    }
                })
                .map_err(Into::into)
        }
    };
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        #[expect(clippy::print_stderr, reason = "a CLI reports its failure on stderr")]
        Err(e) => {
            eprintln!("factory-core: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
