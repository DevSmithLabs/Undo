//! Works out what a command really deleted.
//!
//! We save everything `rm` was told to delete, but it may delete less: the user
//! answers "no" to `rm -i`, presses Ctrl+C, or lacks permission for one file.
//! Restoring things that never left would only create confusing duplicates.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Permissions};
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::{DirEntryExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::copy::{measure, remove_tree};
use crate::error::{Context, Result};
use crate::manifest::{Change, Entry, Kind, Stamp, State};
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
        // `Undone` here means the user ran `putback` in another terminal while
        // this command was still going. Keep that record.
        if manifest.state == State::Undone {
            store.write(&manifest)?;
        } else {
            store.remove(id)?;
        }
        return Ok(false);
    }
    manifest.entries = missing;
    let moved_to: HashSet<_> = manifest
        .entries
        .iter()
        .filter_map(|e| e.moved_to.clone())
        .collect();
    for entry in &mut manifest.entries {
        // A moved file sitting there must be moved back, never replaced.
        if entry.change == Change::Overwritten && !moved_to.contains(&entry.path) {
            entry.after = Stamp::read(&entry.path);
        }
    }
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
    let moved = find_moved(entries);
    for entry in entries {
        let moved_to = moved.get(entry.path.as_path());
        let done = match entry.change {
            _ if entry.restored_to.is_some() => true,
            Change::Moved if moved_to.is_some() => {
                missing.push(Entry {
                    moved_to: moved_to.cloned(),
                    ..entry.clone()
                });
                continue;
            }
            // It was saved in case it would be lost, but it was moved.
            _ if moved_to.is_some() => continue,
            Change::Deleted => false,
            Change::Created => true,
            Change::Overwritten if was_overwritten(dir, entry) => true,
            // The command left it alone.
            Change::Moved | Change::Overwritten => continue,
        };
        if done {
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

/// Where the things a command moved are now.
///
/// Where `mv` puts a file is hard to predict when several have the same name,
/// so this looks for the file itself. Moving keeps its inode, except to another
/// disk. Then the prediction has to do.
fn find_moved(entries: &[Entry]) -> HashMap<&Path, PathBuf> {
    let place = |s: Stamp| (s.dev, s.ino);
    // What each destination folder holds, read only once and only if needed.
    let mut folders: HashMap<&Path, HashMap<u64, PathBuf>> = HashMap::new();
    let mut found = HashMap::new();
    for entry in entries.iter().filter(|e| e.change == Change::Moved) {
        let (Some(before), Some(to)) = (entry.before.map(place), entry.moved_to.as_deref()) else {
            continue;
        };
        if Stamp::read(&entry.path).map(place) == Some(before) {
            continue;
        }
        let there = Stamp::read(to).map(place);
        if there == Some(before) {
            found.insert(entry.path.as_path(), to.to_owned());
            continue;
        }
        let Some(folder) = to.parent() else {
            continue;
        };
        if Stamp::read(folder).is_some_and(|f| f.dev != before.0) {
            if there.is_some() {
                found.insert(&entry.path, to.to_owned());
            }
            continue;
        }
        let inside = folders.entry(folder).or_insert_with(|| {
            let items = fs::read_dir(folder).into_iter().flatten().flatten();
            items.map(|item| (item.ino(), item.path())).collect()
        });
        if let Some(to) = inside.get(&before.1)
            && Stamp::read(to).map(place) == Some(before)
        {
            found.insert(&entry.path, to.clone());
        }
    }
    found
}

fn was_overwritten(dir: &Path, entry: &Entry) -> bool {
    let now = Stamp::read(&entry.path);
    if now != entry.before {
        return true;
    }
    let saved = entry.saved_as.as_ref().filter(|s| is_safe(dir, s));
    match saved {
        Some(saved) if entry.recheck && entry.kind == Kind::File => {
            !same_contents(&entry.path, &dir.join(saved)).unwrap_or(false)
        }
        _ => false,
    }
}

fn same_contents(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (
        BufReader::new(File::open(a)?),
        BufReader::new(File::open(b)?),
    );
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        let n = x.len().min(y.len());
        if x[..n] != y[..n] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(x.len() == y.len());
        }
        a.consume(n);
        b.consume(n);
    }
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
        size,
        items,
        saved_as: Some(saved_as.to_owned()),
        ..Entry::new(path.to_owned(), Change::Deleted, kind)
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
