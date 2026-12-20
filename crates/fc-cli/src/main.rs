use clap::Parser;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match fc_cli::run(fc_cli::Cli::parse()).await {
        Ok(out) => {
            print!("{out}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("core: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
