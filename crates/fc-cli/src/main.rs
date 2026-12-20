use clap::Parser;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match fc_cli::run(fc_cli::Cli::parse()).await {
        #[expect(clippy::print_stdout, reason = "a CLI's output is its stdout")]
        Ok(out) => {
            print!("{out}");
            std::process::ExitCode::SUCCESS
        }
        #[expect(clippy::print_stderr, reason = "a CLI reports its failure on stderr")]
        Err(e) => {
            eprintln!("core: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
