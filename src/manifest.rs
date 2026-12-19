//! The record of one action, stored as `manifest.json`.

use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub id: String,
    pub command: String,
    #[serde(with = "os_list")]
    pub args: Vec<OsString>,
    #[serde(with = "os_path")]
    pub cwd: PathBuf,
    pub started_at: String,
    pub exit_code: Option<i32>,
    pub state: State,
    pub entries: Vec<Entry>,
}

impl Manifest {
    /// Bytes still held in the store for this action.
    pub fn stored_bytes(&self) -> u64 {
        let held = self.entries.iter().filter(|e| e.saved_as.is_some());
        let replaced: u64 = self.entries.iter().map(|e| e.replaced_size).sum();
        held.map(|e| e.size).sum::<u64>() + replaced
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Started,
    Done,
    Undone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Deleted,
    Overwritten,
    Moved,
    Created,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Dir,
    Symlink,
    /// Sockets, pipes and devices. These are never saved.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(with = "os_path")]
    pub path: PathBuf,
    pub change: Change,
    pub kind: Kind,
    /// Total bytes saved. For a folder, the sum of the files inside.
    pub size: u64,
    /// How many files, folders and symlinks were saved, including this one.
    pub items: u64,
    /// Where the copy is, relative to the action's folder.
    #[serde(with = "os_path_opt")]
    pub saved_as: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    /// Saved, but with something the user should know about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// For `moved`: where it went.
    #[serde(default, with = "os_path_opt", skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<PathBuf>,
    /// What was at `path` just before the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Stamp>,
    /// `before` was so recent that a further change might not show in it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recheck: bool,
    /// For `overwritten`: what the command left at `path`. Only if this is
    /// still there may undo take its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Stamp>,
    /// Size of the file that undo replaced and moved into the store.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub replaced_size: u64,
    /// Set once this entry has been brought back.
    #[serde(default, with = "os_path_opt", skip_serializing_if = "Option::is_none")]
    pub restored_to: Option<PathBuf>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Entry {
    pub fn new(path: PathBuf, change: Change, kind: Kind) -> Self {
        Self {
            path,
            change,
            kind,
            size: 0,
            items: 0,
            saved_as: None,
            skipped_reason: None,
            warnings: Vec::new(),
            moved_to: None,
            before: None,
            recheck: false,
            after: None,
            replaced_size: 0,
            restored_to: None,
        }
    }
}

/// Enough about a file to notice whether it changed, without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub mode: u32,
    pub size: u64,
    pub mtime: (i64, i64),
    /// The system updates this on every change. Programs cannot fake it.
    pub ctime: (i64, i64),
}

impl Stamp {
    pub fn of(meta: &Metadata) -> Self {
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            mode: meta.mode(),
            size: meta.len(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    pub fn read(path: &Path) -> Option<Self> {
        fs::symlink_metadata(path).ok().map(|m| Self::of(&m))
    }

    /// The same version of a file, even if it was deleted and restored in
    /// between, which gives it a new `ctime` and perhaps a new `ino`.
    pub fn same_version(&self, other: &Self) -> bool {
        (self.mode, self.size, self.mtime) == (other.mode, other.size, other.mtime)
    }
}

/// File names on Unix are bytes, but JSON only holds text. Normal names are
/// stored as plain strings. The rare name that is not valid UTF-8 is stored as
/// `{"bytes": [99, 97, ...]}` so it comes back exactly.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Name {
    Text(String),
    Raw { bytes: Vec<u8> },
}

impl Name {
    fn new(name: &OsStr) -> Self {
        use std::os::unix::ffi::OsStrExt;
        match name.to_str() {
            Some(text) => Self::Text(text.to_owned()),
            None => Self::Raw {
                bytes: name.as_bytes().to_vec(),
            },
        }
    }

    fn into_os(self) -> OsString {
        use std::os::unix::ffi::OsStringExt;
        match self {
            Self::Text(text) => text.into(),
            Self::Raw { bytes } => OsString::from_vec(bytes),
        }
    }
}

mod os_path {
    use super::{Name, PathBuf};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(path: &std::path::Path, s: S) -> Result<S::Ok, S::Error> {
        Name::new(path.as_os_str()).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        Ok(Name::deserialize(d)?.into_os().into())
    }
}

mod os_path_opt {
    use super::{Name, PathBuf};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(path: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
        path.as_ref().map(|p| Name::new(p.as_os_str())).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<Name>::deserialize(d)?.map(|n| n.into_os().into()))
    }
}

mod os_list {
    use super::{Name, OsString};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(list: &[OsString], s: S) -> Result<S::Ok, S::Error> {
        list.iter()
            .map(|n| Name::new(n))
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<OsString>, D::Error> {
        Ok(Vec::<Name>::deserialize(d)?
            .into_iter()
            .map(Name::into_os)
            .collect())
    }
}
