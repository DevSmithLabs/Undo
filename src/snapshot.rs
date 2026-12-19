//! Saving files just before a command changes them.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::clock;
use crate::copy::{Copier, Limits, measure, remove_tree};
use crate::error::Result;
use crate::manifest::{Change, Entry, Kind, Manifest, Stamp, State, VERSION};
use crate::store::Store;

#[derive(Debug)]
pub struct Request<'a> {
    pub command: &'a str,
    pub args: &'a [OsString],
    /// Must be absolute. Relative targets are resolved against it.
    pub cwd: &'a Path,
    /// The paths the command is about to delete.
    pub targets: &'a [PathBuf],
    /// The paths the command is about to write over.
    pub overwrites: &'a [PathBuf],
    /// The paths the command is about to move, and where to.
    pub moves: &'a [(PathBuf, PathBuf)],
    /// Allow saving by hard link. Only for commands that delete files and never
    /// write into them, because a linked copy would change along with them.
    pub by_link: bool,
}

/// File times can be coarse. A file changed this recently could change again
/// without its time moving on.
const FRESH: Duration = Duration::from_secs(2);

/// Saves every target and records the action.
///
/// A target that cannot be saved is still recorded, with the reason, so the
/// user can be told before the command runs. Returns `None` if no target
/// exists, because then there is nothing to lose.
pub fn save(store: &Store, request: &Request, limits: Limits) -> Result<Option<Manifest>> {
    // `rm -r link/` follows the link and deletes what is in the folder. Save
    // both, and `finish` drops whichever was left alone.
    let slashed = request.targets.iter();
    let slashed = slashed.filter(|t| t.as_os_str().as_bytes().ends_with(b"/"));
    let followed = slashed.filter_map(|t| fs::canonicalize(request.cwd.join(t)).ok());
    let targets: Vec<PathBuf> = request.targets.iter().cloned().chain(followed).collect();
    let deleted = existing(request.cwd, &targets);
    let overwritten = existing(request.cwd, request.overwrites);
    // Moves come first, because undo must empty a place before refilling it.
    let mut entries = moves(request);
    if deleted.is_empty() && overwritten.is_empty() && entries.is_empty() {
        return Ok(None);
    }

    let _store = store.share()?;
    let now = SystemTime::now();
    let id = store.reserve(now)?;
    let dir = store.action_dir(&id);
    let mut copier = Copier::saving(limits, request.by_link);
    // `rm -r a a/b` names the same file twice. Saving `a` already covers it.
    let mut covered: HashSet<PathBuf> = HashSet::new();

    let deleted = deleted.into_iter().map(|t| (Change::Deleted, t));
    let overwritten = overwritten.into_iter().map(|t| (Change::Overwritten, t));
    for (change, (path, kind)) in deleted.chain(overwritten) {
        if path.ancestors().any(|p| covered.contains(p)) {
            continue;
        }
        let saved_as = PathBuf::from(format!("data/{}", entries.len()));
        let copy = dir.join(&saved_as);
        let outcome = check(store, &path, kind)
            .and_then(|()| copier.copy(&path, &copy))
            .and_then(|()| measure(&copy));
        let warnings = std::mem::take(&mut copier.warnings);
        let mut entry = Entry::new(path, change, kind);
        entry.warnings = warnings;
        if change == Change::Overwritten {
            // Only now, because saving by link changes the file's `ctime`.
            let meta = fs::symlink_metadata(&entry.path).ok();
            entry.before = meta.as_ref().map(Stamp::of);
            // `cp` writes into the file itself, so every name of it changes.
            if request.command == "cp" && meta.is_some_and(|m| m.is_file() && m.nlink() > 1) {
                let why =
                    "it has other names (hard links), and putback will only bring back this one";
                entry
                    .warnings
                    .push(format!("{}: {why}", entry.path.display()));
            }
            let changed = entry.before.map_or(0, |b| b.ctime.0);
            let since = (now - FRESH).duration_since(UNIX_EPOCH).unwrap_or_default();
            entry.recheck = u64::try_from(changed).unwrap_or(0) >= since.as_secs();
        }
        match outcome {
            Ok((items, size)) => {
                covered.insert(entry.path.clone());
                (entry.items, entry.size) = (items, size);
                entry.saved_as = Some(saved_as);
            }
            Err(error) => {
                let _ = remove_tree(&copy);
                entry.skipped_reason = Some(error.to_string());
            }
        }
        entries.push(entry);
    }

    let manifest = Manifest {
        version: VERSION,
        id,
        command: request.command.to_owned(),
        args: request.args.to_vec(),
        cwd: request.cwd.to_owned(),
        started_at: clock::timestamp(now),
        exit_code: None,
        state: State::Started,
        entries,
    };
    if let Err(error) = store.write(&manifest) {
        let _ = remove_tree(&dir);
        return Err(error);
    }
    Ok(Some(manifest))
}

fn moves(request: &Request) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen = HashSet::new();
    for (from, to) in request.moves {
        let found = existing(request.cwd, std::slice::from_ref(from));
        let (Some(to), [(from, kind)]) = (resolve(request.cwd, to), found.as_slice()) else {
            continue;
        };
        if *from == to || !seen.insert(from.clone()) {
            continue;
        }
        let mut entry = Entry::new(from.clone(), Change::Moved, *kind);
        entry.before = Stamp::read(from);
        entry.moved_to = Some(to);
        entries.push(entry);
    }
    entries
}

/// Resolves the targets that exist, parents before their children.
fn existing(cwd: &Path, targets: &[PathBuf]) -> Vec<(PathBuf, Kind)> {
    let mut found: Vec<(PathBuf, Kind)> = targets
        .iter()
        .filter_map(|target| {
            let path = resolve(cwd, target)?;
            let file_type = fs::symlink_metadata(&path).ok()?.file_type();
            let kind = if file_type.is_symlink() {
                Kind::Symlink
            } else if file_type.is_dir() {
                Kind::Dir
            } else if file_type.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            Some((path, kind))
        })
        .collect();
    let mut seen = HashSet::new();
    found.retain(|(path, _)| seen.insert(path.clone()));
    // Stable, so unrelated targets stay in the order the user typed them.
    found.sort_by_key(|(path, _)| path.components().count());
    found
}

/// Makes a path absolute without following it if it is itself a symlink:
/// `rm link` deletes the link, not what it points to.
fn resolve(cwd: &Path, target: &Path) -> Option<PathBuf> {
    let joined = cwd.join(target);
    // No name means `/` or a path ending in `..`, which rm refuses anyway.
    let name = joined.file_name()?;
    let parent = fs::canonicalize(joined.parent()?).ok()?;
    Some(parent.join(name))
}

fn check(store: &Store, path: &Path, kind: Kind) -> io::Result<()> {
    if kind == Kind::Other {
        return Err(io::Error::other("it is a socket, pipe or device"));
    }
    // Copying the store into itself would never end, and the copy would be
    // deleted along with the original.
    if store.actions_dir().starts_with(path) || path.starts_with(store.actions_dir()) {
        return Err(io::Error::other("it contains the saved copies themselves"));
    }
    Ok(())
}
