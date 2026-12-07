//! Entry point: parse, run, map the result to an exit code.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match nexa_cli::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // `{:#}` prints the chain ("install failed: resolution failed: ...") which is what a
            // user needs; `{:?}` would print a backtrace they cannot act on.
            eprintln!("error: {error:#}");
            ExitCode::from(nexa_cli::exit_code(&error))
        }
    }
}
