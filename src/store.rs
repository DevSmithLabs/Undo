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

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::clock;
use crate::copy::remove_tree;
use crate::error::{Context, Error, Result};
use crate::manifest::{Manifest, VERSION};

const MANIFEST: &str = "manifest.json";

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
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&actions)
            .context(|| format!("create {}", actions.display()))?;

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
        // IDs reach us from the command line. Anything but digits and dashes
        // could point outside the store, such as "../../somewhere".
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return Err(Error::NoSuchAction(id.to_owned()));
        }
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
        let dir = self.action_dir(&self.load(id)?.id);
        fs::remove_file(dir.join(MANIFEST))
            .and_then(|()| remove_tree(&dir))
            .context(|| format!("remove action {id}"))
    }

    /// IDs of complete actions, newest first. Half-saved ones are left out.
    pub fn ids(&self) -> Result<Vec<String>> {
        let doing = || "list saved actions".to_owned();
        let mut ids = Vec::new();
        for item in fs::read_dir(&self.actions).context(doing)? {
            let item = item.context(doing)?;
            if let Ok(name) = item.file_name().into_string()
                && item.path().join(MANIFEST).is_file()
            {
                ids.push(name);
            }
        }
        ids.sort_unstable_by(|a, b| b.cmp(a));
        Ok(ids)
    }
}
