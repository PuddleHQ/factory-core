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
