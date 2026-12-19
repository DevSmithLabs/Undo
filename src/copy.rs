//! Copies a file, folder or symlink exactly. Used in both directions: into the
//! store when saving, and out of it when restoring.
//!
//! Kept: contents, permissions, modification times, symlinks, and hard links
//! between files inside the same folder.
//! Not kept: ownership by other users, ACLs and extended attributes.

use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, CWD, OFlags, Timespec, Timestamps};

/// How often to retry a file that keeps changing while we read it.
const ATTEMPTS: u32 = 3;

/// Space limits for real copies. Clones share disk space, so they are free.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most one action may copy.
    pub max_copy_bytes: u64,
    /// Free space to always leave on the disk.
    pub min_free_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_copy_bytes: 1 << 30,
            min_free_bytes: 512 << 20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Saving: one unreadable file must not stop us saving the other hundred.
    /// Problems become warnings.
    Lenient,
    /// Restoring: anything missing is an error.
    Strict,
}

#[derive(Debug)]
pub struct Copier {
    mode: Mode,
    limits: Option<Limits>,
    copied: u64,
    /// Files with several names, so that each is copied once and linked after.
    links: HashMap<(u64, u64), PathBuf>,
    by_link: bool,
    /// True while every file so far was linked, so no contents were copied.
    pub all_linked: bool,
    /// Disks that turned out not to support clones, so we ask each only once.
    cannot_clone: HashSet<u64>,
    /// The size of the current tree, once we know it must really be copied.
    measured: bool,
    pub warnings: Vec<String>,
}

impl Copier {
    /// `by_link` allows hard links; see [`crate::snapshot::Request`].
    pub fn saving(limits: Limits, by_link: bool) -> Self {
        Self {
            by_link,
            ..Self::new(Mode::Lenient, Some(limits))
        }
    }

    /// Linking is safe here too: a saved file with one name is only in the
    /// store, and it leaves the store once it is restored. It also means a full
    /// disk cannot stop an undo.
    pub fn restoring() -> Self {
        Self {
            by_link: true,
            ..Self::new(Mode::Strict, None)
        }
    }

    fn new(mode: Mode, limits: Option<Limits>) -> Self {
        Self {
            mode,
            limits,
            copied: 0,
            links: HashMap::new(),
            by_link: false,
            all_linked: true,
            cannot_clone: HashSet::new(),
            measured: false,
            warnings: Vec::new(),
        }
    }

    /// Copies `src` to `dst`, which must not exist. Leaves nothing behind on
    /// failure.
    pub fn copy(&mut self, src: &Path, dst: &Path) -> io::Result<()> {
        self.links.clear();
        self.measured = false;
        let before = self.copied;
        let result = self.node(src, dst, src);
        if result.is_err() {
            self.copied = before;
            // The copy error matters more than a failed cleanup.
            let _ = remove_tree(dst);
        }
        result
    }

    fn node(&mut self, src: &Path, dst: &Path, root: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(src)?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(src)?, dst)?;
            set_times(dst, &meta)
        } else if kind.is_dir() {
            self.folder(src, dst, root, &meta)
        } else if kind.is_file() {
            self.file(src, dst, root, &meta)
        } else {
            Err(io::Error::other("it is a socket, pipe or device"))
        }
    }

    fn folder(&mut self, src: &Path, dst: &Path, root: &Path, meta: &Metadata) -> io::Result<()> {
        let items = fs::read_dir(src)?;
        // Private and writable while we fill it. The real mode comes last,
        // because a read-only folder could not be filled.
        DirBuilder::new().mode(0o700).create(dst)?;
        for item in items {
            let item = item?;
            let (from, to) = (item.path(), dst.join(item.file_name()));
            if let Err(error) = self.node(&from, &to, root) {
                let fatal = matches!(
                    error.kind(),
                    io::ErrorKind::FileTooLarge
                        | io::ErrorKind::StorageFull
                        | io::ErrorKind::QuotaExceeded
                );
                if self.mode == Mode::Strict || fatal {
                    return Err(error);
                }
                let _ = remove_tree(&to);
                // Deleted by someone else while we were reading: not our loss.
                if error.kind() != io::ErrorKind::NotFound {
                    self.warnings
                        .push(format!("not saved: {}: {error}", from.display()));
                }
            }
        }
        fs::set_permissions(dst, Permissions::from_mode(meta.mode() & 0o7777))?;
        set_times(dst, meta)
    }

    fn file(&mut self, src: &Path, dst: &Path, root: &Path, meta: &Metadata) -> io::Result<()> {
        let identity = (meta.dev(), meta.ino());
        if meta.nlink() > 1
            && let Some(first) = self.links.get(&identity)
        {
            return fs::hard_link(first, dst);
        }

        // A second name for the same data: instant, and costs no space. It is
        // only safe if this is the file's last name. Otherwise someone could
        // edit the file through another name and change our copy with it.
        if self.by_link && meta.nlink() == 1 && fs::hard_link(src, dst).is_ok() {
            let linked = fs::symlink_metadata(dst)?;
            if (linked.dev(), linked.ino()) == identity {
                return Ok(());
            }
            fs::remove_file(dst)?;
        }

        self.all_linked = false;

        let mut attempt = 1;
        loop {
            // NOFOLLOW: if the file was just swapped for a symlink, fail
            // rather than copy whatever it points to. NONBLOCK: if it was
            // swapped for a pipe, do not hang the user's terminal.
            let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(flags.bits() as i32)
                .open(src)?;
            let before = file.metadata()?;
            if !before.is_file() {
                return Err(io::Error::other("it changed type while being saved"));
            }
            let cloned = !self.cannot_clone.contains(&before.dev()) && try_clone(&file, dst);
            if !cloned {
                self.cannot_clone.insert(before.dev());
                self.charge(root, dst, before.len())?;
                let mut out = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dst)?;
                // `take` stops us chasing a file that grows as fast as we read.
                io::copy(&mut (&file).take(before.len()), &mut out)?;
            }
            let after = file.metadata()?;
            let stable = fingerprint(&before) == fingerprint(&after)
                && fs::symlink_metadata(dst)?.len() == before.len();
            if stable || attempt == ATTEMPTS {
                if !stable {
                    let note = format!("changed while being saved: {}", src.display());
                    if self.mode == Mode::Strict {
                        return Err(io::Error::other(note));
                    }
                    self.warnings.push(note);
                }
                fs::set_permissions(dst, Permissions::from_mode(before.mode() & 0o7777))?;
                set_times(dst, &before)?;
                break;
            }
            fs::remove_file(dst)?;
            attempt += 1;
        }

        if meta.nlink() > 1 {
            self.links.insert(identity, dst.to_owned());
        }
        Ok(())
    }

    /// Accounts for a real copy of `len` bytes, or refuses it.
    fn charge(&mut self, root: &Path, dst: &Path, len: u64) -> io::Result<()> {
        let Some(limits) = self.limits else {
            return Ok(());
        };
        // The first file that cannot be cloned tells us the whole tree needs
        // copying. Add it all up now, so an oversized folder is refused at
        // once instead of after copying a gigabyte.
        let mut needed = len;
        if !self.measured {
            self.measured = true;
            needed = needed.max(measure_readable(root));
        }
        if self.copied.saturating_add(needed) > limits.max_copy_bytes {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("it is over the {} limit", human(limits.max_copy_bytes)),
            ));
        }
        let parent = dst.parent().unwrap_or(dst);
        let disk = rustix::fs::statvfs(parent)?;
        let free = disk.f_bavail.saturating_mul(disk.f_frsize);
        if free < needed.saturating_add(limits.min_free_bytes) {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "the disk is too full to keep a copy",
            ));
        }
        self.copied += len;
        Ok(())
    }
}

/// Makes `dst` an instant copy that shares disk space with `src` until one of
/// them changes. Returns false, leaving no `dst`, where that is unsupported.
#[cfg(target_os = "linux")]
fn try_clone(src: &File, dst: &Path) -> bool {
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dst);
    let Ok(out) = out else { return false };
    let cloned = rustix::fs::ioctl_ficlone(&out, src).is_ok();
    if !cloned {
        let _ = fs::remove_file(dst);
    }
    cloned
}

#[cfg(target_os = "macos")]
fn try_clone(src: &File, dst: &Path) -> bool {
    use rustix::fs::CloneFlags;
    rustix::fs::fclonefileat(src, CWD, dst, CloneFlags::empty()).is_ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn try_clone(_: &File, _: &Path) -> bool {
    false
}

fn fingerprint(meta: &Metadata) -> (u64, i64, i64) {
    (meta.len(), meta.mtime(), meta.mtime_nsec())
}

fn set_times(path: &Path, meta: &Metadata) -> io::Result<()> {
    let times = Timestamps {
        last_access: Timespec {
            tv_sec: meta.atime(),
            tv_nsec: meta.atime_nsec() as _,
        },
        last_modification: Timespec {
            tv_sec: meta.mtime(),
            tv_nsec: meta.mtime_nsec() as _,
        },
    };
    rustix::fs::utimensat(CWD, path, &times, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(())
}

/// Counts everything under `path`: how many items, and bytes in files.
pub fn measure(path: &Path) -> io::Result<(u64, u64)> {
    let meta = fs::symlink_metadata(path)?;
    let mut total = (1, if meta.is_file() { meta.len() } else { 0 });
    if meta.is_dir() {
        for item in fs::read_dir(path)? {
            let (items, bytes) = measure(&item?.path())?;
            total = (total.0 + items, total.1 + bytes);
        }
    }
    Ok(total)
}

/// Like `measure`, but skips what cannot be read. Only good for an estimate.
fn measure_readable(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        let Ok(items) = fs::read_dir(path) else {
            return 0;
        };
        items.flatten().map(|i| measure_readable(&i.path())).sum()
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

/// Removes one of our own copies. Plain `remove_dir_all` fails on folders that
/// were saved read-only, so make them writable first.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    fs::set_permissions(path, Permissions::from_mode(0o700))?;
    for item in fs::read_dir(path)? {
        remove_tree(&item?.path())?;
    }
    fs::remove_dir(path)
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = UNITS[0];
    for next in &UNITS[1..] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}
