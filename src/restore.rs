//! Bringing saved files back without ever overwriting anything.
//!
//! Each item is first copied to a temporary name in the folder where it
//! belongs, then moved into place by an operation that fails if something is
//! already there. So a restore that is interrupted never leaves half a file
//! under the real name.
//!
//! The saved copy stays in the store until cleanup, unless the restored files
//! *are* the saved ones, put back by hard link. Then the store lets go of them.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, RenameFlags};
use rustix::io::Errno;

use crate::copy::{Copier, measure, remove_tree};
use crate::error::{Error, Result};
use crate::manifest::{Change, Entry, Manifest, State};
use crate::settle::{is_safe, still_missing};
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Back where it was.
    Restored(PathBuf),
    /// Something newer was in the way, so it was placed next to it.
    Beside { original: PathBuf, placed: PathBuf },
    /// It was never saved, so it cannot come back.
    NeverSaved { path: PathBuf, why: String },
    /// It could not be restored now. The saved copy is untouched.
    Failed { path: PathBuf, why: String },
}

/// Restores every entry of an action, and records what came back.
///
/// If some entries fail, the action stays open. Running this again retries
/// only those.
pub fn restore(store: &Store, id: &str) -> Result<Vec<Outcome>> {
    let _store = store.share()?;
    let _action = store.lock_action(id)?;
    let mut manifest = store.load(id)?;
    if manifest.state == State::Undone {
        return Err(Error::AlreadyUndone(id.to_owned()));
    }
    // The command never reported back: interrupted, or still running in another
    // terminal. Work out what is missing right now, but leave the record and
    // the copies alone, because `finish` may still need them.
    let unfinished = manifest.state == State::Started;
    let recorded = manifest.entries.clone();
    if unfinished {
        manifest.entries = still_missing(&store.action_dir(id), &recorded);
    }
    let mut handed_over = Vec::new();
    let mut outcomes = Vec::new();
    for index in 0..manifest.entries.len() {
        if manifest.entries[index].restored_to.is_some() {
            continue;
        }
        let (outcome, linked) = restore_entry(store, &manifest, index);
        if let Outcome::Restored(to) | Outcome::Beside { placed: to, .. } = &outcome {
            let entry = &mut manifest.entries[index];
            entry.restored_to = Some(to.clone());
            if linked && !unfinished {
                handed_over.extend(entry.saved_as.take());
            }
        }
        outcomes.push(outcome);
    }
    let failed = |o: &Outcome| matches!(o, Outcome::Failed { .. });
    if !outcomes.iter().any(failed) {
        manifest.state = State::Undone;
    }
    if unfinished {
        manifest.entries = recorded;
    }
    store.write(&manifest)?;
    for saved_as in handed_over {
        // A leftover only wastes a little space, so it is not worth an error.
        let _ = remove_tree(&store.action_dir(id).join(saved_as));
    }
    Ok(outcomes)
}

/// Also returns whether everything was put back by link.
fn restore_entry(store: &Store, manifest: &Manifest, index: usize) -> (Outcome, bool) {
    let entry = &manifest.entries[index];
    let path = entry.path.clone();
    let Some(saved_as) = &entry.saved_as else {
        let why = entry.skipped_reason.clone();
        let why = why.unwrap_or_else(|| "no reason was recorded".to_owned());
        return (Outcome::NeverSaved { path, why }, false);
    };
    if entry.change != Change::Deleted {
        let why = "only deleted files can be restored so far".to_owned();
        return (Outcome::Failed { path, why }, false);
    }
    match place(store, manifest, index, entry, saved_as) {
        Ok((placed, linked)) if placed == path => (Outcome::Restored(path), linked),
        Ok((placed, linked)) => {
            let original = path;
            (Outcome::Beside { original, placed }, linked)
        }
        Err(error) => {
            let why = error.to_string();
            (Outcome::Failed { path, why }, false)
        }
    }
}

fn place(
    store: &Store,
    manifest: &Manifest,
    index: usize,
    entry: &Entry,
    saved_as: &Path,
) -> io::Result<(PathBuf, bool)> {
    let damaged = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_owned());

    if !is_safe(&store.action_dir(&manifest.id), saved_as) {
        return Err(damaged("its record points outside the store"));
    }
    let (Some(parent), Some(name), true) = (
        entry.path.parent(),
        entry.path.file_name(),
        entry.path.is_absolute(),
    ) else {
        return Err(damaged("its recorded path is not usable"));
    };

    let saved = store.action_dir(&manifest.id).join(saved_as);
    match measure(&saved) {
        Ok(found) if found == (entry.items, entry.size) => {}
        Ok(_) => return Err(damaged("the saved copy is incomplete")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(damaged("the saved copy is missing"));
        }
        Err(e) => return Err(e),
    }

    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(
        ".undo-{}-{index}-{}.tmp",
        manifest.id,
        std::process::id()
    ));
    let mut copier = Copier::restoring();
    copier.copy(&saved, &temp)?;

    let mut target = entry.path.clone();
    let mut attempt = 0;
    loop {
        match move_without_replacing(&temp, &target) {
            Ok(()) => return Ok((target, copier.all_linked)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                attempt += 1;
                target = parent.join(beside(name, &manifest.id, attempt));
            }
            Err(e) => {
                let _ = remove_tree(&temp);
                return Err(e);
            }
        }
    }
}

/// `notes.txt` becomes `notes.txt.restored-<id>`, then `...-2`, `...-3`.
fn beside(name: &OsStr, id: &str, attempt: u32) -> OsString {
    let mut suffix = format!("restored-{id}");
    if attempt > 1 {
        suffix.push_str(&format!("-{attempt}"));
    }
    // File names are limited to 255 bytes. Drop the original part if needed.
    if name.len() + suffix.len() + 1 > 255 {
        return suffix.into();
    }
    let mut full = name.to_owned();
    full.push(".");
    full.push(suffix);
    full
}

/// Checking first and renaming after would leave a gap in which another
/// program could create the file and lose it. The system does both in one step.
fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // Some network and older filesystems cannot do that.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => move_fallback(from, to),
        Err(e) => Err(e.into()),
    }
}

fn move_fallback(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        // Creating a folder fails if anything is there, and renaming a folder
        // onto another only works while that one is empty.
        fs::create_dir(to)?;
        fs::rename(from, to)
    } else {
        // Creating a hard link fails if anything is there.
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fallback rarely runs on a normal disk, so test it directly.
    #[test]
    fn fallback_moves_but_never_replaces() {
        let dir = std::env::temp_dir().join(format!("undo-fallback-{}", std::process::id()));
        fs::create_dir_all(dir.join("folder/inner")).expect("setup");
        fs::write(dir.join("new"), "new").expect("setup");
        fs::write(dir.join("taken"), "keep me").expect("setup");

        let error = move_fallback(&dir.join("new"), &dir.join("taken")).expect_err("must refuse");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        let error = move_fallback(&dir.join("folder"), &dir.join("taken")).expect_err("refuse");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(dir.join("taken")).expect("read"), b"keep me");

        move_fallback(&dir.join("new"), &dir.join("free")).expect("move file");
        move_fallback(&dir.join("folder"), &dir.join("free-folder")).expect("move folder");
        assert_eq!(fs::read(dir.join("free")).expect("read"), b"new");
        assert!(dir.join("free-folder/inner").is_dir());
        assert!(!dir.join("new").exists() && !dir.join("folder").exists());
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn long_names_still_fit() {
        let long = "x".repeat(250);
        assert!(beside(OsStr::new(&long), "20261219-143205-004217", 12).len() <= 255);
    }
}
