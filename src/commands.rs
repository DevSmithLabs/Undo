//! What each command does, and what it tells the user.

use std::error::Error;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::SystemTime;

use putback::args;
use putback::cleanup::{self, Policy};
use putback::copy::Limits;
use putback::manifest::{Manifest, State};
use putback::plan::{self, Plan};
use putback::restore::{Outcome, restore};
use putback::settle;
use putback::snapshot::{Request, save};
use putback::store::Store;

use crate::cli::Program;

type Result = std::result::Result<ExitCode, Box<dyn Error>>;

/// Deleting a thousand files should not print a thousand lines.
const MAX_LINES: usize = 10;

const BUSY: &str = "another terminal is saving or restoring files. Try again in a moment";

/// Called by the hook before a command runs. Prints only the action ID to
/// stdout.
pub fn snap(program: Program, typed: &[OsString]) -> Result {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("nothing was saved, because the current folder is gone: {e}"))?;
    let mut targets = Vec::new();
    let mut plan = Plan::default();
    let command = match program {
        Program::Rm => {
            let rm = args::rm(typed);
            targets = rm.targets;
            targets.retain(|t| {
                let target = std::fs::symlink_metadata(cwd.join(t));
                target.is_ok_and(|meta| rm.folders || !meta.is_dir())
            });
            plan.by_link = true;
            "rm"
        }
        Program::Mv => {
            plan = plan::mv(typed, &cwd);
            "mv"
        }
        Program::Cp => {
            plan = plan::cp(typed, &cwd);
            "cp"
        }
    };
    targets.append(&mut plan.deletes);
    if targets.is_empty() && plan.overwrites.is_empty() && plan.moves.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let request = Request {
        command,
        args: typed,
        cwd: &cwd,
        targets: &targets,
        overwrites: &plan.overwrites,
        moves: &plan.moves,
        by_link: plan.by_link,
    };
    let store = open_store().map_err(|e| format!("nothing was saved: {e}"))?;
    let saved = save(&store, &request, Limits::default());
    let Some(action) = saved.map_err(|e| format!("nothing was saved: {e}"))? else {
        return Ok(ExitCode::SUCCESS);
    };

    let mut problems = Vec::new();
    for entry in &action.entries {
        if let Some(why) = &entry.skipped_reason {
            problems.push(format!("{} can't be undone: {why}", show(&entry.path)));
        }
        problems.extend(entry.warnings.iter().map(|w| printable(w)));
    }
    for problem in shorten(&problems) {
        complain(&format!("warning: {problem}"));
    }
    println!("{}", action.id);
    Ok(ExitCode::SUCCESS)
}

/// Called by the hook after the command ended.
pub fn finish(id: &str, exit_code: i32) -> Result {
    let store = open_store()?;
    match settle::finish(&store, id, exit_code) {
        Ok(_) => {}
        // Not a failure of ours: the user ran `putback purge` while the command
        // was still waiting, for example at an `rm -i` question.
        Err(putback::error::Error::NoSuchAction(_)) => {
            complain("the saved copies were removed meanwhile, so this can't be undone");
            return Ok(ExitCode::SUCCESS);
        }
        Err(error) => return Err(error.into()),
    }
    // The command is done and recorded. Failing to tidy up must not look like
    // failing to protect the user, so leave it for next time.
    let _ = cleanup::automatic(&store, id, Policy::default(), SystemTime::now());
    Ok(ExitCode::SUCCESS)
}

pub fn gc() -> Result {
    let store = open_store()?;
    let Some(done) = cleanup::gc(&store, Policy::default(), SystemTime::now())? else {
        return Err(BUSY.into());
    };
    println!("Removed {}. Kept {}.", done.removed, done.kept);
    Ok(ExitCode::SUCCESS)
}

pub fn purge(yes: bool) -> Result {
    let store = open_store()?;
    let all = cleanup::total(&store)?;
    if all.actions == 0 {
        println!("Nothing to remove.");
        return Ok(ExitCode::SUCCESS);
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err("purge removes every saved copy for good. Add --yes to confirm".into());
        }
        print!("Remove {all}? This can't be undone. [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("Nothing was removed.");
            return Ok(ExitCode::SUCCESS);
        }
    }
    let Some(removed) = cleanup::purge(&store)? else {
        return Err(BUSY.into());
    };
    println!("Removed {removed}.");
    Ok(ExitCode::SUCCESS)
}

/// Reverses the last action that can still be reversed.
pub fn undo() -> Result {
    let store = open_store()?;
    for id in store.ids()? {
        let action = match store.load(&id) {
            Ok(action) => action,
            // Do not let one damaged record block everything before it.
            Err(error) => {
                complain(&format!("warning: skipped: {error}"));
                continue;
            }
        };
        if action.state == State::Undone {
            continue;
        }
        let outcomes = match restore(&store, &id) {
            // Another terminal got to it first.
            Err(
                putback::error::Error::AlreadyUndone(_) | putback::error::Error::NoSuchAction(_),
            ) => {
                continue;
            }
            other => other?,
        };
        // Nothing was missing, for example after Ctrl+C at the first question.
        if outcomes.is_empty() {
            continue;
        }
        return Ok(report(&action, &outcomes));
    }
    println!("Nothing to undo.");
    Ok(ExitCode::SUCCESS)
}

fn report(action: &Manifest, outcomes: &[Outcome]) -> ExitCode {
    let mut good = Vec::new();
    let mut bad = Vec::new();
    for outcome in outcomes {
        match outcome {
            Outcome::Restored(path) => good.push(format!("restored {}", show(path))),
            Outcome::MovedBack { from, to } => {
                good.push(format!("moved {} back to {}", show(from), show(to)));
            }
            Outcome::CopiedBack { from, to } => good.push(format!(
                "copied {} back to {}, and left the one on the other disk alone",
                show(from),
                show(to)
            )),
            Outcome::Swapped { path, newer } => good.push(format!(
                "restored {}, and put the newer one in {}",
                show(path),
                show(newer)
            )),
            Outcome::Beside { original, placed } => good.push(format!(
                "kept your newer {}, and put the old one in {}",
                show(original),
                show(placed)
            )),
            Outcome::NeverSaved { path, why } => {
                bad.push(format!("{} was never saved: {why}", show(path)));
            }
            Outcome::Gone { path, why } => {
                bad.push(format!("could not bring back {}: {why}", show(path)));
            }
            Outcome::Failed { path, why } => bad.push(format!(
                "could not restore {}: {why}. The saved copy is safe; run putback again to retry",
                show(path)
            )),
        }
    }
    if !good.is_empty() {
        let mut text = format!("Undid: {}\n", typed(action));
        for line in shorten(&good) {
            let _ = writeln!(text, "  {line}");
        }
        // Not `println!`, which would crash if the output was closed early.
        let _ = std::io::stdout().write_all(text.as_bytes());
    }
    for line in shorten(&bad) {
        complain(&line);
    }
    if std::env::current_dir().is_err() {
        complain("this folder was deleted and restored. Run: cd \"$PWD\"");
    }
    if bad.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn open_store() -> putback::error::Result<Store> {
    Store::open(&Store::default_root()?)
}

pub fn complain(message: &str) {
    let _ = writeln!(std::io::stderr(), "{}: {message}", env!("CARGO_BIN_NAME"));
}

fn shorten(lines: &[String]) -> Vec<String> {
    let mut shown: Vec<String> = lines.iter().take(MAX_LINES).cloned().collect();
    if lines.len() > MAX_LINES {
        shown.push(format!("and {} more", lines.len() - MAX_LINES));
    }
    shown
}

fn typed(action: &Manifest) -> String {
    let mut text = action.command.clone();
    for arg in &action.args {
        let arg = arg.to_string_lossy();
        // Long lists of files come from `*`. Keep the line readable.
        if text.len() + arg.len() > 100 {
            text.push_str(" ...");
            break;
        }
        text.push(' ');
        text.push_str(&printable(&arg));
    }
    text
}

fn show(path: &Path) -> String {
    printable(&path.to_string_lossy())
}

/// File names may contain control codes that would recolor the terminal, move
/// the cursor or hide text. Print those as visible escapes.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}
