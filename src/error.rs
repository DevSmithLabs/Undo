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
            Self::Io { doing, source } => write!(f, "could not {doing}: {}", plain(source)),
            Self::NoHome => write!(f, "HOME is not set, so there is nowhere to save files"),
            Self::UnsafeStore(why) => write!(f, "refusing to use the save folder: {why}"),
            Self::NoSuchAction(id) => write!(f, "no saved action with ID {id:?}"),
            Self::BadManifest { id, why } => write!(
                f,
                "the record of action {id} is damaged ({why}), so it can't be shown or undone. \
                 Other actions are not affected"
            ),
            Self::AlreadyUndone(id) => write!(f, "action {id} was already undone"),
        }
    }
}

/// "Permission denied (os error 13)" becomes "permission denied". The number
/// means nothing to most people.
fn plain(error: &io::Error) -> String {
    let text = error.to_string();
    let text = match text.rfind(" (os error ") {
        Some(at) if text.ends_with(')') => &text[..at],
        _ => &text,
    };
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_errors_read_plainly() {
        let denied = io::Error::from_raw_os_error(13);
        let error = Error::Io {
            doing: "create /x".to_owned(),
            source: denied,
        };
        assert_eq!(error.to_string(), "could not create /x: permission denied");
        let custom = io::Error::other("Disk on fire");
        assert_eq!(plain(&custom), "disk on fire");
    }
}
