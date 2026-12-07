//! Entry point: parse, run, map the result to an exit code.

use std::process::ExitCode;

use nexa_cli::output;

#[tokio::main]
async fn main() -> ExitCode {
    match nexa_cli::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output::error(&error);
            ExitCode::from(nexa_cli::exit_code(&error))
        }
    }
}
