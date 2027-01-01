//! Entry point of `nexa-build`: parse, run, map the result to an exit code.

use std::process::ExitCode;

use clap::Parser as _;
use nexa_cli::output;

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match nexa_cli::build_tool::BuildCli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() {
                nexa_cli::EXIT_USAGE
            } else {
                0
            };
            let _ = error.print();
            return ExitCode::from(code);
        }
    };
    match nexa_cli::build_tool::dispatch(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output::error(&error);
            ExitCode::from(nexa_cli::exit_code(&error))
        }
    }
}
