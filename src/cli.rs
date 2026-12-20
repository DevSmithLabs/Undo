//! The command line: what the user and the shell hook can ask for.

use std::ffi::OsString;

use clap::{Parser, Subcommand, ValueEnum};

/// Bring back files lost to a bad rm, mv or cp.
///
/// Type `putback` on its own to undo your last rm, mv or cp.
#[derive(Debug, Parser)]
#[command(version, after_long_help = MORE_HELP)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show recent actions, newest first
    ///
    /// Each row shows an action's ID, when it happened, the command, and how
    /// much was saved. Actions already undone, or whose command never
    /// finished, are marked.
    #[command(verbatim_doc_comment)]
    List {
        /// Show every saved action, not just the newest 20
        #[arg(short, long)]
        all: bool,
    },
    /// Show what an action changed
    ///
    /// Lists each file and folder the command deleted, overwrote or moved,
    /// anything that could not be saved and why, and where files went when
    /// they were put back.
    #[command(
        verbatim_doc_comment,
        after_help = "Example:\n  putback show 20261220-0915"
    )]
    Show {
        /// The action's ID from `putback list`. The start of it is enough
        id: String,
    },
    /// Remove old saved copies (this also happens by itself)
    ///
    /// Removes copies older than 7 days. If the rest take up more than
    /// 5 GiB, the oldest go first, starting with ones already undone. The
    /// latest action you can undo is always kept.
    ///
    /// This runs by itself about once an hour, and after a big command.
    #[command(verbatim_doc_comment)]
    Gc,
    /// Remove every saved copy, after asking
    ///
    /// Afterwards, nothing can be put back. Use --yes to skip the question.
    #[command(verbatim_doc_comment)]
    Purge {
        /// Don't ask first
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

/// The end of `putback --help`.
const MORE_HELP: &str = "\
Examples:
  rm -rf photos             Oops.
  putback                   photos/ is back.

  putback list              See what was saved recently
  putback show 20261220-09  See what one action changed

How it works:
  A zsh hook saves files just before rm, mv or cp changes them. Then your
  command runs as normal. Copies are private to you, in ~/.local/share/putback
  (or $XDG_DATA_HOME/putback), and are kept for 7 days or up to 5 GiB.

  Putback is a safety net, not a backup. It can't catch scripts, xargs,
  sudo rm or command rm.

To remove Putback:  sh ~/.local/share/putback/uninstall.sh
More:               https://github.com/DevSmithLabs/putback";

/// The programs we know how to protect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Program {
    Rm,
    Mv,
    Cp,
}

#[cfg(test)]
mod tests {
    use super::*;
    use putback::cleanup::Policy;

    /// The help states how long copies are kept. Keep it true if that changes.
    #[test]
    fn help_matches_the_cleanup_rules() {
        let policy = Policy::default();
        assert_eq!(policy.max_age.as_secs(), 7 * 24 * 60 * 60);
        assert_eq!(policy.max_total_bytes, 5 << 30);
        assert!(MORE_HELP.contains("7 days or up to 5 GiB"));
    }

    #[test]
    fn help_lines_fit_a_narrow_terminal() {
        for line in MORE_HELP.lines() {
            assert!(line.chars().count() <= 80, "too long: {line:?}");
        }
    }
}
