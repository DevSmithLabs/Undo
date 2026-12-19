//! One error type for the engine, written so messages make sense to a user.

use std::fmt;
use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// `doing` completes the sentence "could not ...".
    Io {
        doing: String,
        source: io::Error,
    },
    NoHome,
    UnsafeStore(String),
    NoSuchAction(String),
    BadManifest {
        id: String,
        why: String,
    },
    AlreadyUndone(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { doing, source } => write!(f, "could not {doing}: {source}"),
            Self::NoHome => write!(f, "HOME is not set, so there is nowhere to save files"),
            Self::UnsafeStore(why) => write!(f, "refusing to use the save folder: {why}"),
            Self::NoSuchAction(id) => write!(f, "no saved action with ID {id:?}"),
            Self::BadManifest { id, why } => {
                write!(f, "the record of action {id} is damaged: {why}")
            }
            Self::AlreadyUndone(id) => write!(f, "action {id} was already undone"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Adds "what were we doing" to a plain I/O error.
pub trait Context<T> {
    fn context(self, doing: impl FnOnce() -> String) -> Result<T>;
}

impl<T> Context<T> for io::Result<T> {
    fn context(self, doing: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|source| Error::Io {
            doing: doing(),
            source,
        })
    }
}
