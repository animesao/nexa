//! Entry point: parse, run, map the result to an exit code.

use std::process::ExitCode;

use clap::Parser as _;
use nexa_cli::output;

#[tokio::main]
async fn main() -> ExitCode {
    // A malformed command line is a usage error, not a Nexa failure: clap would exit(2) with
    // its own formatting, which skips the exit-code mapping the rest of the CLI uses.
    let cli = match nexa_cli::cli::Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() {
                nexa_cli::EXIT_USAGE
            } else {
                // `--help` and `--version` are successful requests.
                0
            };
            let _ = error.print();
            return ExitCode::from(code);
        }
    };
    match nexa_cli::dispatch(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output::error(&error);
            ExitCode::from(nexa_cli::exit_code(&error))
        }
    }
}
