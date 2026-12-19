//! Bringing saved files back without ever overwriting anything.
//!
//! Each item is first copied to a temporary name in the folder where it
//! belongs, then moved into place by an operation that fails if something is
//! already there. So a restore that is interrupted never leaves half a file
//! under the real name.
//!
//! The saved copy stays in the store until cleanup, unless the restored files
//! *are* the saved ones, put back by hard link. Then the store lets go of them.

use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, RenameFlags};
use rustix::io::Errno;

use crate::copy::{Copier, measure, remove_tree};
use crate::error::{Error, Result};
use crate::manifest::{Change, Entry, Kind, Manifest, Stamp, State};
use crate::settle::{is_safe, still_missing};
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Back where it was.
    Restored(PathBuf),
    /// Back where it was before the command moved it. If something is there
    /// by now, `to` is a name next to it.
    MovedBack { from: PathBuf, to: PathBuf },
    /// It was moved to another disk. A copy is back, and the one over there is
    /// left alone, because removing it would mean deleting the user's file.
    CopiedBack { from: PathBuf, to: PathBuf },
    /// Back where it was. What the command had put there is next to it,
    /// because it could not be moved into the store.
    Swapped { path: PathBuf, newer: PathBuf },
    /// Something newer was in the way, so it was placed next to it.
    Beside { original: PathBuf, placed: PathBuf },
    /// It was never saved, so it cannot come back.
    NeverSaved { path: PathBuf, why: String },
    /// It was moved, and is no longer where it was moved to. There is nothing
    /// left to retry, so this does not keep the action open.
    Gone { path: PathBuf, why: String },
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
    for index in order(&manifest.entries) {
        if manifest.entries[index].restored_to.is_some() {
            continue;
        }
        let replaced = store.action_dir(id).join(format!("data/replaced-{index}"));
        let (outcome, linked) = if manifest.entries[index].change == Change::Moved {
            (move_back(&manifest, index), false)
        } else {
            restore_entry(store, &manifest, index, &replaced)
        };
        if let Outcome::Restored(to)
        | Outcome::MovedBack { to, .. }
        | Outcome::CopiedBack { to, .. }
        | Outcome::Swapped { path: to, .. }
        | Outcome::Beside { placed: to, .. } = &outcome
        {
            let entry = &mut manifest.entries[index];
            entry.restored_to = Some(to.clone());
            entry.replaced_size = fs::symlink_metadata(&replaced).map_or(0, |m| m.len());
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

/// Moved things go back first, to clear the way for what they replaced. Among
/// them, each waits until its place is free and its folder is back.
fn order(entries: &[Entry]) -> Vec<usize> {
    let is_moved = |i: &usize| entries[*i].change == Change::Moved;
    let (moved, rest): (VecDeque<usize>, Vec<usize>) = (
        (0..entries.len()).filter(is_moved).collect(),
        (0..entries.len()).filter(|i| !is_moved(i)).collect(),
    );
    let mut waiting = moved;
    let mut homes: HashSet<&Path> = HashSet::new();
    let mut occupied: HashSet<&Path> = HashSet::new();
    for i in &waiting {
        homes.insert(&entries[*i].path);
        occupied.extend(entries[*i].moved_to.as_deref());
    }
    let mut order = Vec::new();
    let mut postponed = 0;
    while let Some(i) = waiting.pop_front() {
        let path = &entries[i].path;
        let blocked = path.ancestors().any(|p| occupied.contains(p))
            || path.ancestors().skip(1).any(|p| homes.contains(p));
        // If all that are left wait for each other, go ahead regardless. The
        // worst that can happen is that one is put next to its place.
        if blocked && postponed < waiting.len() {
            waiting.push_back(i);
            postponed += 1;
            continue;
        }
        postponed = 0;
        homes.remove(path.as_path());
        if let Some(to) = &entries[i].moved_to {
            occupied.remove(to.as_path());
        }
        order.push(i);
    }
    order.extend(rest);
    order
}

/// Also returns whether everything was put back by link.
fn restore_entry(
    store: &Store,
    manifest: &Manifest,
    index: usize,
    replaced: &Path,
) -> (Outcome, bool) {
    let entry = &manifest.entries[index];
    let path = entry.path.clone();
    let Some(saved_as) = &entry.saved_as else {
        let why = entry.skipped_reason.clone();
        let why = why.unwrap_or_else(|| "no reason was recorded".to_owned());
        return (Outcome::NeverSaved { path, why }, false);
    };
    if entry.change == Change::Created {
        let why = "this version cannot undo that".to_owned();
        return (Outcome::Failed { path, why }, false);
    }
    match place(store, manifest, index, entry, saved_as, replaced) {
        Ok((_, _, Some(newer))) => (Outcome::Swapped { path, newer }, false),
        Ok((placed, linked, None)) if placed == path => (Outcome::Restored(path), linked),
        Ok((placed, linked, None)) => {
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
    replaced: &Path,
) -> io::Result<(PathBuf, bool, Option<PathBuf>)> {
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
    let temp = temp_name(parent, &manifest.id, index);
    let mut copier = Copier::restoring();
    copier.copy(&saved, &temp)?;

    if let Some(after) = &entry.after
        && swap_if_unchanged(&temp, &entry.path, after)
    {
        // `temp` now holds what the command wrote. The user may still want it,
        // so it goes into the store until cleanup.
        let newer = match fs::rename(&temp, replaced) {
            Ok(()) => None,
            Err(_) => Some(move_near(&temp, parent, name, "replaced", &manifest.id)?),
        };
        return Ok((entry.path.clone(), copier.all_linked, newer));
    }
    match move_into(&temp, &entry.path, parent, name, &manifest.id) {
        Ok(placed) => Ok((placed, copier.all_linked, None)),
        Err(e) => {
            let _ = remove_tree(&temp);
            Err(e)
        }
    }
}

/// Reverses a move, taking along any edits made since.
fn move_back(manifest: &Manifest, index: usize) -> Outcome {
    let entry = &manifest.entries[index];
    let path = entry.path.clone();
    let failed = |why: String| Outcome::Failed {
        path: path.clone(),
        why,
    };
    let (Some(from), Some(parent), Some(name)) = (
        entry.moved_to.clone(),
        entry.path.parent(),
        entry.path.file_name(),
    ) else {
        return failed("its recorded path is not usable".to_owned());
    };
    let gone = |why: String| Outcome::Gone {
        path: path.clone(),
        why,
    };
    let place = |s: Stamp| (s.dev, s.ino);
    let before = entry.before.map(place);
    let Ok(meta) = fs::symlink_metadata(&from) else {
        // An earlier undo moved it and was killed before recording that.
        if before.is_some() && Stamp::read(&path).map(place) == before {
            return Outcome::MovedBack { from, to: path };
        }
        return gone(format!("it is no longer at {}", from.display()));
    };
    let same_kind = match entry.kind {
        Kind::Dir => meta.is_dir(),
        Kind::Symlink => meta.is_symlink(),
        Kind::File => meta.is_file(),
        Kind::Other => !meta.is_dir() && !meta.is_file() && !meta.is_symlink(),
    };
    if !same_kind {
        return gone(format!("something else is at {} now", from.display()));
    }
    if !path.is_absolute() || !from.is_absolute() {
        return failed("its recorded path is not usable".to_owned());
    }
    if let Err(e) = fs::create_dir_all(parent) {
        return failed(e.to_string());
    }
    match move_into(&from, &entry.path, parent, name, &manifest.id) {
        Ok(to) => Outcome::MovedBack { from, to },
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            let temp = temp_name(parent, &manifest.id, index);
            let copied = Copier::restoring()
                .copy(&from, &temp)
                .and_then(|()| move_into(&temp, &entry.path, parent, name, &manifest.id));
            match copied {
                Ok(to) => Outcome::CopiedBack { from, to },
                Err(e) => {
                    let _ = remove_tree(&temp);
                    failed(e.to_string())
                }
            }
        }
        Err(e) => failed(e.to_string()),
    }
}

fn temp_name(parent: &Path, id: &str, index: usize) -> PathBuf {
    parent.join(format!(".putback-{id}-{index}-{}.tmp", std::process::id()))
}

/// Puts `temp` at `target` and what was there at `temp`, but only if that is
/// still what the command left. Returns whether it did.
///
/// Both files exist under one name or the other at every moment. Checking once
/// more after the swap catches a program that wrote at the last instant.
fn swap_if_unchanged(temp: &Path, target: &Path, after: &Stamp) -> bool {
    let unchanged = |path| Stamp::read(path).is_some_and(|now| now.same_version(after));
    let swap = || rustix::fs::renameat_with(CWD, temp, CWD, target, RenameFlags::EXCHANGE);
    if !unchanged(target) || swap().is_err() {
        return false;
    }
    if unchanged(temp) {
        return true;
    }
    // If swapping back fails, the newer file is at `temp`. `false` then makes
    // the caller put it next to `target`, so it is kept either way.
    let _ = swap();
    false
}

/// Moves to `target`, or next to it if something is there.
fn move_into(
    from: &Path,
    target: &Path,
    parent: &Path,
    name: &OsStr,
    id: &str,
) -> io::Result<PathBuf> {
    match move_without_replacing(from, target) {
        Ok(()) => Ok(target.to_owned()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            move_near(from, parent, name, "restored", id)
        }
        Err(e) => Err(e),
    }
}

fn move_near(
    from: &Path,
    parent: &Path,
    name: &OsStr,
    label: &str,
    id: &str,
) -> io::Result<PathBuf> {
    let mut attempt = 1;
    loop {
        let target = parent.join(beside(name, label, id, attempt));
        match move_without_replacing(from, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => attempt += 1,
            Err(e) => return Err(e),
        }
    }
}

/// `notes.txt` becomes `notes.txt.restored-<id>`, then `...-2`, `...-3`.
fn beside(name: &OsStr, label: &str, id: &str, attempt: u32) -> OsString {
    let mut suffix = format!("{label}-{id}");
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
        let dir = std::env::temp_dir().join(format!("putback-fallback-{}", std::process::id()));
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
        assert!(beside(OsStr::new(&long), "restored", "20261219-143205-004217", 12).len() <= 255);
    }
}
