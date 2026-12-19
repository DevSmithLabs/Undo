//! Works out what a command really deleted.
//!
//! We save everything `rm` was told to delete, but it may delete less: the user
//! answers "no" to `rm -i`, presses Ctrl+C, or lacks permission for one file.
//! Restoring things that never left would only create confusing duplicates.

use std::collections::HashSet;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::copy::{measure, remove_tree};
use crate::error::{Context, Result};
use crate::manifest::{Change, Entry, Kind, State};
use crate::store::Store;

/// Records how a command ended. Returns false if nothing was deleted, in which
/// case the action is removed.
pub fn finish(store: &Store, id: &str, exit_code: i32) -> Result<bool> {
    let _store = store.share()?;
    let _action = store.lock_action(id)?;
    let mut manifest = store.load(id)?;
    if manifest.state == State::Done {
        return Ok(true);
    }
    let dir = store.action_dir(id);
    let missing = still_missing(&dir, &manifest.entries);
    manifest.exit_code = Some(exit_code);
    if missing.is_empty() {
        // `Undone` here means the user ran `undo` in another terminal while
        // this command was still going. Keep that record.
        if manifest.state == State::Undone {
            store.write(&manifest)?;
        } else {
            store.remove(id)?;
        }
        return Ok(false);
    }
    manifest.entries = missing;
    manifest.state = State::Done;
    store.write(&manifest)?;
    // Only now that the record no longer mentions them.
    prune(&dir, &manifest.entries).context(|| format!("tidy up action {id}"))?;
    Ok(true)
}

/// The entries whose files are no longer there. A folder that was only partly
/// deleted is replaced by one entry for each missing piece. Changes nothing.
pub fn still_missing(dir: &Path, entries: &[Entry]) -> Vec<Entry> {
    let mut missing = Vec::new();
    for entry in entries {
        if entry.change != Change::Deleted || entry.restored_to.is_some() {
            missing.push(entry.clone());
            continue;
        }
        match &entry.saved_as {
            Some(saved_as) if is_safe(dir, saved_as) => {
                compare(dir, &entry.path, saved_as, Some(entry), &mut missing);
            }
            // Never saved: it only matters if it is really gone.
            None if exists(&entry.path) => {}
            _ => missing.push(entry.clone()),
        }
    }
    missing
}

fn compare(
    dir: &Path,
    path: &Path,
    saved_as: &Path,
    whole: Option<&Entry>,
    missing: &mut Vec<Entry>,
) {
    let saved = dir.join(saved_as);
    if let (Ok(now), Ok(old)) = (fs::symlink_metadata(path), fs::symlink_metadata(&saved)) {
        if now.is_dir() && old.is_dir() {
            if let Ok(items) = fs::read_dir(&saved) {
                let mut names: Vec<_> = items.flatten().map(|i| i.file_name()).collect();
                names.sort_unstable();
                for name in names {
                    compare(dir, &path.join(&name), &saved_as.join(&name), None, missing);
                }
                return;
            }
        } else if is_untouched(path, &now, &saved, &old) {
            return;
        }
    }
    // Gone, replaced by something else, or we cannot tell. Keep the copy.
    if let Some(entry) = whole {
        missing.push(entry.clone());
        return;
    }
    let (items, size) = measure(&saved).unwrap_or_default();
    let kind = match fs::symlink_metadata(&saved) {
        Ok(meta) if meta.is_dir() => Kind::Dir,
        Ok(meta) if meta.is_symlink() => Kind::Symlink,
        _ => Kind::File,
    };
    missing.push(Entry {
        path: path.to_owned(),
        change: Change::Deleted,
        kind,
        size,
        items,
        saved_as: Some(saved_as.to_owned()),
        skipped_reason: None,
        warnings: Vec::new(),
        restored_to: None,
    });
}

/// Saved copies keep the original's modification time, to the nanosecond. A
/// file deleted and created again would have a new one.
fn is_untouched(path: &Path, now: &fs::Metadata, saved: &Path, old: &fs::Metadata) -> bool {
    let same_inode = (now.dev(), now.ino()) == (old.dev(), old.ino());
    let same_look = now.mode() == old.mode()
        && now.len() == old.len()
        && (now.mtime(), now.mtime_nsec()) == (old.mtime(), old.mtime_nsec());
    let same_link = !now.is_symlink() || fs::read_link(path).ok() == fs::read_link(saved).ok();
    same_inode || (same_look && same_link)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// True if `saved_as` is `data/<number>`, or something really inside it. The
/// manifest is only a file. Never let an edited one lead us elsewhere.
pub fn is_safe(dir: &Path, saved_as: &Path) -> bool {
    let mut parts = saved_as.components();
    let Some(Component::Normal(data)) = parts.next() else {
        return false;
    };
    let Some(Component::Normal(number)) = parts.next() else {
        return false;
    };
    let is_number = number
        .to_str()
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
    if data != "data" || !is_number {
        return false;
    }
    // Saved folders can contain symlinks. Passing through one leads outside.
    let mut at = dir.join(data).join(number);
    for part in parts {
        let Component::Normal(name) = part else {
            return false;
        };
        if fs::symlink_metadata(&at).is_ok_and(|m| !m.is_dir()) {
            return false;
        }
        at.push(name);
    }
    true
}

/// Removes saved copies that no entry mentions.
fn prune(dir: &Path, entries: &[Entry]) -> io::Result<()> {
    let keep: HashSet<&Path> = entries
        .iter()
        .filter_map(|e| e.saved_as.as_deref())
        .collect();
    let on_the_way: HashSet<&Path> = keep.iter().flat_map(|p| p.ancestors().skip(1)).collect();
    prune_folder(dir, Path::new("data"), &keep, &on_the_way)
}

fn prune_folder(
    dir: &Path,
    folder: &Path,
    keep: &HashSet<&Path>,
    on_the_way: &HashSet<&Path>,
) -> io::Result<()> {
    let full = dir.join(folder);
    for item in fs::read_dir(&full)? {
        let item: PathBuf = folder.join(item?.file_name());
        if keep.contains(item.as_path()) {
            continue;
        }
        if on_the_way.contains(item.as_path()) {
            fs::set_permissions(dir.join(&item), Permissions::from_mode(0o700))?;
            prune_folder(dir, &item, keep, on_the_way)?;
        } else {
            // The parent may have been saved read-only.
            fs::set_permissions(&full, Permissions::from_mode(0o700))?;
            remove_tree(&dir.join(&item))?;
        }
    }
    Ok(())
}
