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
use putback::clock;
use putback::copy::{Limits, human};
use putback::manifest::{Change, Entry, Kind, Manifest, State};
use putback::plan::{self, Plan};
use putback::restore::{Outcome, restore};
use putback::settle;
use putback::snapshot::{Request, save};
use putback::store::Store;

use crate::cli::Program;

type Result = std::result::Result<ExitCode, Box<dyn Error>>;

/// Deleting a thousand files should not print a thousand lines.
const MAX_LINES: usize = 10;

/// How many actions `list` shows without `--all`.
const LIST_LIMIT: usize = 20;

/// The widest a command may be in the `list` table.
const MAX_COMMAND: usize = 50;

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
    let ids = store.ids()?;
    for id in &ids {
        let id = id.as_str();
        let action = match store.load(id) {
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
        let outcomes = match restore(&store, id) {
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
    // Say why, so nobody thinks their files are gone when the hook was
    // simply not loaded yet.
    if ids.is_empty() {
        print(
            "Nothing to undo. Putback hasn't saved anything yet.\n\
             It protects rm, mv and cp typed in zsh. If you just installed it, open a new terminal.\n",
        );
    } else {
        print(
            "Nothing to undo. Everything saved is already back in place.\n\
             Run `putback list` to see what was saved.\n",
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Shows saved actions, newest first.
pub fn list(all: bool) -> Result {
    let store = open_store()?;
    let ids = store.ids()?;
    if ids.is_empty() {
        print(
            "Nothing saved yet. Putback saves files when rm, mv or cp is about to change them.\n",
        );
        return Ok(ExitCode::SUCCESS);
    }
    let now = SystemTime::now();
    let shown = if all {
        ids.len()
    } else {
        ids.len().min(LIST_LIMIT)
    };
    let mut rows = vec![[
        "ID".to_owned(),
        "WHEN".to_owned(),
        "COMMAND".to_owned(),
        "SAVED".to_owned(),
    ]];
    for id in &ids[..shown] {
        rows.push(match store.load(id) {
            Ok(action) => [
                id.clone(),
                when(&action, now),
                cut(&typed(&action), MAX_COMMAND),
                summary(&action),
            ],
            // One damaged record must not hide the others.
            Err(_) => [
                id.clone(),
                "?".to_owned(),
                "(damaged record)".to_owned(),
                String::new(),
            ],
        });
    }
    let widths: Vec<usize> = (0..3)
        .map(|col| {
            rows.iter()
                .map(|r| r[col].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut text = String::new();
    for row in &rows {
        let mut line = String::new();
        for (col, cell) in row.iter().enumerate() {
            if col < 3 {
                let _ = write!(line, "{cell:<width$}  ", width = widths[col]);
            } else {
                line.push_str(cell);
            }
        }
        let _ = writeln!(text, "{}", line.trim_end());
    }
    if shown < ids.len() {
        let older = ids.len() - shown;
        let plural = if older == 1 { "" } else { "s" };
        let _ = writeln!(
            text,
            "\n...and {older} older action{plural}. Run `putback list --all` to see them all."
        );
    }
    text.push_str("\nRun `putback show <ID>` to see what an action changed, or `putback` to undo the newest one.\n");
    print(&text);
    Ok(ExitCode::SUCCESS)
}

/// Shows everything one action changed.
pub fn show_action(wanted: &str) -> Result {
    let store = open_store()?;
    let id = find(&store, wanted)?;
    let action = store.load(&id)?;
    let now = SystemTime::now();
    let mut text = String::new();
    let _ = writeln!(text, "Action   {id}");
    let _ = writeln!(text, "Command  {}", typed(&action));
    let _ = writeln!(text, "Folder   {}", show(&action.cwd));
    let started = clock::parse(&action.started_at).map_or_else(
        || printable(&action.started_at),
        |then| {
            format!(
                "{} ({})",
                action.started_at.replace('T', " ").replace('Z', " UTC"),
                clock::ago(then, now)
            )
        },
    );
    let _ = writeln!(text, "When     {started}");
    let status = match (action.state, action.exit_code) {
        (State::Started, _) => {
            "not finished: the command was interrupted, or is still running".to_owned()
        }
        (State::Undone, _) => "undone".to_owned(),
        (State::Done, Some(0)) => {
            format!("{} finished normally. This can be undone", action.command)
        }
        (State::Done, Some(code)) => {
            format!(
                "{} ended with exit code {code}. This can be undone",
                action.command
            )
        }
        (State::Done, None) => "finished. This can be undone".to_owned(),
    };
    let _ = writeln!(text, "Status   {status}");

    text.push_str("\nChanges\n");
    let lines: Vec<String> = action
        .entries
        .iter()
        .map(|e| change(e, &action.cwd))
        .collect();
    for line in shorten(&lines) {
        let _ = writeln!(text, "  {line}");
    }
    let warnings: Vec<String> = action
        .entries
        .iter()
        .flat_map(|e| e.warnings.iter().map(|w| printable(w)))
        .collect();
    if !warnings.is_empty() {
        text.push_str("\nWarnings\n");
        for line in shorten(&warnings) {
            let _ = writeln!(text, "  {line}");
        }
    }
    print(&text);
    Ok(ExitCode::SUCCESS)
}

/// The action whose ID is `wanted`, or the only one that begins with it.
fn find(store: &Store, wanted: &str) -> std::result::Result<String, Box<dyn Error>> {
    let ids = store.ids()?;
    if ids.iter().any(|id| id == wanted) {
        return Ok(wanted.to_owned());
    }
    let matches: Vec<&String> = if wanted.is_empty() {
        Vec::new()
    } else {
        ids.iter().filter(|id| id.starts_with(wanted)).collect()
    };
    match matches.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(format!(
            "no saved action matches {:?}. Run `putback list` to see them",
            printable(wanted)
        )
        .into()),
        many => {
            let shown: Vec<&str> = many.iter().take(3).map(|id| id.as_str()).collect();
            let more = if many.len() > 3 { ", ..." } else { "" };
            Err(format!(
                "{:?} matches {} actions ({}{more}). Type more of the ID",
                printable(wanted),
                many.len(),
                shown.join(", ")
            )
            .into())
        }
    }
}

/// One line of `show`: what happened to one file or folder.
fn change(entry: &Entry, cwd: &Path) -> String {
    let path = relative(&entry.path, cwd);
    let what = match entry.change {
        Change::Deleted => "deleted",
        Change::Overwritten => "overwritten",
        Change::Moved => "moved",
        Change::Created => "created",
    };
    let target = match (&entry.moved_to, entry.kind) {
        (Some(to), _) => format!("{path} -> {}", relative(to, cwd)),
        (None, Kind::Dir) => format!("{path}/"),
        (None, _) => path,
    };
    let kind = match entry.kind {
        Kind::File => "file",
        Kind::Dir => "folder",
        Kind::Symlink => "link",
        Kind::Other => "special file",
    };
    let detail = if let Some(why) = &entry.skipped_reason {
        format!("not saved: {}", printable(why))
    } else if entry.change == Change::Moved && entry.saved_as.is_none() {
        // Undo moves it back, so there was nothing to copy.
        format!("{kind}, only moved, so nothing was copied")
    } else if entry.kind == Kind::Dir {
        let plural = if entry.items == 1 { "" } else { "s" };
        format!(
            "{kind}, {} item{plural}, {}",
            entry.items,
            human(entry.size)
        )
    } else {
        format!("{kind}, {}", human(entry.size))
    };
    let back = match &entry.restored_to {
        Some(to) if *to == entry.path => ", restored".to_owned(),
        Some(to) => format!(", restored to {}", relative(to, cwd)),
        None => String::new(),
    };
    format!("{what:<11}  {target}  ({detail}{back})")
}

/// A path as the user would type it from the folder the command ran in.
fn relative(path: &Path, cwd: &Path) -> String {
    match path.strip_prefix(cwd) {
        Ok(inside) if !inside.as_os_str().is_empty() => show(inside),
        _ => show(path),
    }
}

/// The WHEN column of `list`.
fn when(action: &Manifest, now: SystemTime) -> String {
    clock::parse(&action.started_at).map_or_else(|| "?".to_owned(), |then| clock::ago(then, now))
}

/// The SAVED column of `list`.
fn summary(action: &Manifest) -> String {
    let items: u64 = action.entries.iter().map(|e| e.items.max(1)).sum();
    let plural = if items == 1 { "" } else { "s" };
    let mut text = format!("{items} item{plural}, {}", human(action.stored_bytes()));
    match action.state {
        State::Done => {}
        State::Undone => text.push_str(" (undone)"),
        State::Started => text.push_str(" (not finished)"),
    }
    text
}

/// Shortens text to `max` characters, ending with "...".
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(3)).collect();
    short.push_str("...");
    short
}

/// Writes to stdout in one go. Not `print!`, which would crash if the output
/// was closed early, as in `putback list | head -n 3`.
fn print(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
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
