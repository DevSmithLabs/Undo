//! The record of one action, stored as `manifest.json`.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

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
        held.map(|e| e.size).sum()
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
    /// Set once this entry has been brought back.
    #[serde(default, with = "os_path_opt", skip_serializing_if = "Option::is_none")]
    pub restored_to: Option<PathBuf>,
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
