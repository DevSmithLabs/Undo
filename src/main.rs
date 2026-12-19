mod cli;

use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Errors go to stderr. The shell hook reads stdout, so nothing but
            // an action ID may ever be printed there by `snap`.
            eprintln!("{}: {error}", env!("CARGO_BIN_NAME"));
            ExitCode::FAILURE
        }
    }
}

/// Every command fails until it is really built. A tool people trust with
/// their files must never claim to have done something it did not do.
fn run(cli: Cli) -> Result<(), Error> {
    let name = match cli.command {
        None => "restoring files",
        Some(Command::List) => "list",
        Some(Command::Show { .. }) => "show",
        Some(Command::Gc) => "gc",
        Some(Command::Purge) => "purge",
        Some(Command::Snap { .. }) => "snap",
        Some(Command::Finish { .. }) => "finish",
    };
    Err(Error::NotBuilt(name))
}

#[derive(Debug)]
enum Error {
    NotBuilt(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotBuilt(what) => write!(f, "{what} is not built yet, so nothing was done"),
        }
    }
}

impl std::error::Error for Error {}
