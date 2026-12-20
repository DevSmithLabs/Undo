mod cli;
mod commands;

use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        None => commands::undo(),
        Some(Command::Snap { program, args }) => commands::snap(program, &args),
        Some(Command::Finish { id, exit_code }) => commands::finish(&id, exit_code),
        Some(Command::Gc) => commands::gc(),
        Some(Command::Purge { yes }) => commands::purge(yes),
        Some(Command::List { all }) => commands::list(all),
        Some(Command::Show { id }) => commands::show_action(&id),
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
