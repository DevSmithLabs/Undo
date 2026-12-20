//! The private folder that holds saved actions.
//!
//! ```text
//! <root>/actions/<id>/manifest.json
//! <root>/actions/<id>/data/0, data/1, ...
//! ```
//!
//! An action counts only once its manifest exists, and the manifest is written
//! last. If we are killed halfway through saving, what is left behind is
//! ignored rather than mistaken for a complete copy.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::clock;
use crate::copy::remove_tree;
use crate::error::{Context, Error, Result};
use crate::manifest::{Manifest, VERSION};

const MANIFEST: &str = "manifest.json";

/// Held for as long as this value lives. The system also lets go of it if we
/// are killed, so a crash can never leave the store locked.
#[derive(Debug)]
#[must_use = "the lock is released as soon as this is dropped"]
pub struct Lock {
    file: File,
}

impl Drop for Lock {
    /// Closing the file is not enough. A program started by another thread
    /// briefly holds a copy of every open file, which would keep the lock
    /// alive. Unlocking releases it for all copies.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[derive(Debug)]
pub struct Store {
    actions: PathBuf,
}

impl Store {
    /// The folder to use for this user, following the XDG rules.
    pub fn default_root() -> Result<PathBuf> {
        let absolute = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let base = match absolute("XDG_DATA_HOME") {
            Some(path) => path,
            None => absolute("HOME").ok_or(Error::NoHome)?.join(".local/share"),
        };
        Ok(base.join(env!("CARGO_PKG_NAME")))
    }

    /// Opens the store, creating it if needed, and makes sure it is private.
    pub fn open(root: &Path) -> Result<Self> {
        let actions = root.join("actions");
        match DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&actions)
        {
            // A file is where a folder should be, at `actions` or above it.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory
                ) =>
            {
                let why = format!(
                    "a file is in the way of {}. Move that file somewhere else and try again",
                    actions.display()
                );
                return Err(Error::UnsafeStore(why));
            }
            other => other.context(|| format!("create {}", actions.display()))?,
        }

        let meta =
            fs::symlink_metadata(&actions).context(|| format!("check {}", actions.display()))?;
        if !meta.is_dir() {
            let why = format!("{} is not a folder", actions.display());
            return Err(Error::UnsafeStore(why));
        }
        if meta.uid() != rustix::process::geteuid().as_raw() {
            let why = format!("{} belongs to another user", actions.display());
            return Err(Error::UnsafeStore(why));
        }
        if meta.mode() & 0o077 != 0 {
            fs::set_permissions(&actions, Permissions::from_mode(0o700))
                .context(|| format!("make {} private", actions.display()))?;
        }
        let actions =
            fs::canonicalize(&actions).context(|| format!("find {}", actions.display()))?;
        Ok(Self { actions })
    }

    pub fn actions_dir(&self) -> &Path {
        &self.actions
    }

    pub fn action_dir(&self, id: &str) -> PathBuf {
        self.actions.join(id)
    }

    /// Taken by everything that saves or restores. Many can hold it at once,
    /// but cleanup cannot start until all of them are done.
    pub fn share(&self) -> Result<Lock> {
        let file = self.open_for_lock(&self.actions)?;
        // Some network disks have no locks. Saving matters more than cleanup,
        // so carry on. `try_own` fails there, so nothing is ever cleaned up
        // underneath us.
        let _ = file.lock_shared();
        Ok(Lock { file })
    }

    /// Taken by cleanup. Returns `None` at once if the store is in use, rather
    /// than making someone's terminal wait.
    pub fn try_own(&self) -> Result<Option<Lock>> {
        let file = self.open_for_lock(&self.actions)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Lock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e).context(|| "lock the store".to_owned()),
        }
    }

    /// Stops two terminals from finishing or undoing the same action at once.
    /// Load the manifest after taking this, not before.
    pub(crate) fn lock_action(&self, id: &str) -> Result<Lock> {
        check_id(id)?;
        let file = match File::open(self.action_dir(id)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Error::NoSuchAction(id.to_owned()));
            }
            other => other.context(|| format!("open action {id}"))?,
        };
        let _ = file.lock();
        Ok(Lock { file })
    }

    fn open_for_lock(&self, path: &Path) -> Result<File> {
        File::open(path).context(|| format!("open {}", path.display()))
    }

    /// Reserves a new, empty action folder and returns its ID.
    pub(crate) fn reserve(&self, mut time: SystemTime) -> Result<String> {
        loop {
            let id = clock::action_id(time);
            let dir = self.action_dir(&id);
            match DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => {
                    DirBuilder::new()
                        .mode(0o700)
                        .create(dir.join("data"))
                        .context(|| format!("create {}", dir.display()))?;
                    return Ok(id);
                }
                // Another terminal took this microsecond. Use the next one.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    time += Duration::from_micros(1);
                }
                Err(e) => return Err(e).context(|| format!("create {}", dir.display())),
            }
        }
    }

    /// Writes the manifest in one step: readers see the old one or the new
    /// one, never half of one.
    pub fn write(&self, manifest: &Manifest) -> Result<()> {
        let dir = self.action_dir(&manifest.id);
        let doing = || format!("write the record of action {}", manifest.id);
        let temp = dir.join("manifest.json.tmp");
        let json = serde_json::to_vec_pretty(manifest)
            .map_err(io::Error::from)
            .context(doing)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)
            .context(doing)?;
        file.write_all(&json).context(doing)?;
        // Not flushed to disk, because every `rm` would wait for that. After a
        // power cut a record may be damaged, which `load` notices.
        fs::rename(&temp, dir.join(MANIFEST)).context(doing)
    }

    pub fn load(&self, id: &str) -> Result<Manifest> {
        check_id(id)?;
        let bytes = match fs::read(self.action_dir(id).join(MANIFEST)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Error::NoSuchAction(id.to_owned()));
            }
            Err(e) => return Err(e).context(|| format!("read the record of action {id}")),
        };
        let bad = |why: String| Error::BadManifest {
            id: id.to_owned(),
            why,
        };
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        if manifest.version != VERSION {
            return Err(bad(format!("unknown version {}", manifest.version)));
        }
        if manifest.id != id {
            return Err(bad(format!("it claims to be action {}", manifest.id)));
        }
        Ok(manifest)
    }

    /// Removes an action and its copies. The manifest goes first, so being
    /// killed halfway never leaves a record of copies that are gone.
    pub fn remove(&self, id: &str) -> Result<()> {
        check_id(id)?;
        let dir = self.action_dir(id);
        // This also accepts a missing manifest, so it can clear half-saved ones.
        remove_tree(&dir.join(MANIFEST))
            .and_then(|()| remove_tree(&dir))
            .context(|| format!("remove action {id}"))
    }

    /// IDs of complete actions, newest first. Half-saved ones are left out.
    pub fn ids(&self) -> Result<Vec<String>> {
        let mut ids = self.all_ids()?;
        ids.retain(|id| self.action_dir(id).join(MANIFEST).is_file());
        Ok(ids)
    }

    /// Every action folder, half-saved ones included, newest first. Anything
    /// whose name is not an ID is not ours and is never listed.
    pub(crate) fn all_ids(&self) -> Result<Vec<String>> {
        let doing = || "list saved actions".to_owned();
        let mut ids = Vec::new();
        for item in fs::read_dir(&self.actions).context(doing)? {
            let item = item.context(doing)?;
            if let Ok(name) = item.file_name().into_string()
                && check_id(&name).is_ok()
            {
                ids.push(name);
            }
        }
        ids.sort_unstable_by(|a, b| b.cmp(a));
        Ok(ids)
    }
}

/// IDs reach us from the command line. Anything but digits and dashes could
/// point outside the store, such as "../../somewhere".
fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err(Error::NoSuchAction(id.to_owned()));
    }
    Ok(())
}
