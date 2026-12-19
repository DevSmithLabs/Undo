//! What each command does, and what it tells the user.

use std::error::Error;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use undo::args;
use undo::copy::Limits;
use undo::manifest::{Manifest, State};
use undo::restore::{Outcome, restore};
use undo::settle;
use undo::snapshot::{Request, save};
use undo::store::Store;

type Result = std::result::Result<ExitCode, Box<dyn Error>>;

/// Deleting a thousand files should not print a thousand lines.
const MAX_LINES: usize = 10;

/// Called by the hook before `rm` runs. Prints only the action ID to stdout.
pub fn snap_rm(typed: &[OsString]) -> Result {
    let rm = args::rm(typed);
    let cwd = std::env::current_dir()
        .map_err(|e| format!("nothing was saved, because the current folder is gone: {e}"))?;
    let targets: Vec<_> = rm
        .targets
        .into_iter()
        .filter(|t| {
            let target = std::fs::symlink_metadata(cwd.join(t));
            target.is_ok_and(|meta| rm.folders || !meta.is_dir())
        })
        .collect();
    if targets.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let request = Request {
        command: "rm",
        args: typed,
        cwd: &cwd,
        targets: &targets,
        by_link: true,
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
    settle::finish(&open_store()?, id, exit_code)?;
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
        let outcomes = restore(&store, &id)?;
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
            Outcome::Beside { original, placed } => good.push(format!(
                "kept your newer {}, and put the old one in {}",
                show(original),
                show(placed)
            )),
            Outcome::NeverSaved { path, why } => {
                bad.push(format!("{} was never saved: {why}", show(path)));
            }
            Outcome::Failed { path, why } => bad.push(format!(
                "could not restore {}: {why}. The saved copy is safe; run undo again to retry",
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

fn open_store() -> undo::error::Result<Store> {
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
