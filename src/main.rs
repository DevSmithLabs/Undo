mod cli;
mod commands;

use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command, Program};

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        None => commands::undo(),
        Some(Command::Snap {
            program: Program::Rm,
            args,
        }) => commands::snap_rm(&args),
        Some(Command::Finish { id, exit_code }) => commands::finish(&id, exit_code),
        Some(Command::Gc) => commands::gc(),
        Some(Command::Purge { yes }) => commands::purge(yes),
        // Commands fail until they are really built. A tool people trust with
        // their files must never claim to have done something it did not do.
        Some(Command::Snap { .. }) => not_built("saving files for mv and cp"),
        Some(Command::List) => not_built("list"),
        Some(Command::Show { .. }) => not_built("show"),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            // Errors go to stderr. The shell hook reads stdout, so nothing but
            // an action ID may ever be printed there by `snap`.
            commands::complain(&error.to_string());
            ExitCode::FAILURE
        }
    }
}

fn not_built(what: &str) -> Result<ExitCode, Box<dyn std::error::Error>> {
    Err(format!("{what} is not built yet, so nothing was done").into())
}
