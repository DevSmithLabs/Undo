//! The command line: what the user and the shell hook can ask for.

use std::ffi::OsString;

use clap::{Parser, Subcommand, ValueEnum};

/// Bring back files lost to a bad rm, mv or cp.
///
/// Run without a command to reverse the last action.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show recent actions, newest first
    List {
        /// Show every saved action, not just the newest 20
        #[arg(short, long)]
        all: bool,
    },
    /// Show what an action changed
    Show {
        /// The action's ID, as printed by `list`. The start is enough if only one ID begins with it
        id: String,
    },
    /// Remove old saved copies (this also happens by itself)
    Gc,
    /// Remove every saved copy, after asking
    Purge {
        /// Do not ask first
        #[arg(short, long)]
        yes: bool,
    },

    /// Save the files a command is about to change (called by the shell hook)
    #[command(hide = true)]
    Snap {
        #[arg(value_enum)]
        program: Program,
        /// Everything the user typed after the program name.
        ///
        /// `OsString`, not `String`: file names may contain bytes that are not
        /// valid UTF-8, and those files deserve saving too.
        #[arg(last = true)]
        args: Vec<OsString>,
    },
    /// Record how a saved command ended (called by the shell hook)
    #[command(hide = true)]
    Finish { id: String, exit_code: i32 },
}

/// The programs we know how to protect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Program {
    Rm,
    Mv,
    Cp,
}
