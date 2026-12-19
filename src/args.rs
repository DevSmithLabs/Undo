//! Works out which files an `rm` command line is about to delete.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub struct Rm {
    pub targets: Vec<PathBuf>,
    /// Without this, `rm` refuses folders, so there is no need to save them.
    pub folders: bool,
}

/// When in doubt this names too many files rather than too few. A file that
/// was saved but not deleted is dropped again by `finish`. A file that was
/// deleted but not saved is gone.
pub fn rm(args: &[OsString]) -> Rm {
    let mut found = Rm {
        targets: Vec::new(),
        folders: false,
    };
    let mut only_files = false;
    for arg in args {
        let bytes = arg.as_bytes();
        let dashed = !only_files && bytes.len() > 1 && bytes[0] == b'-';
        if !dashed {
            found.targets.push(arg.into());
        } else if bytes == b"--" {
            only_files = true;
        } else {
            found.folders |= match bytes.strip_prefix(b"--") {
                // GNU accepts shortened names, such as `--rec`.
                Some(long) => long.starts_with(b"r") || long.starts_with(b"d"),
                None => bytes.iter().any(|b| matches!(b, b'r' | b'R' | b'd')),
            };
            // After the first file, GNU still reads `-x` as an option but macOS
            // reads it as a file name. Cover both.
            if !found.targets.is_empty() {
                found.targets.push(arg.into());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(args: &[&str], targets: &[&str], folders: bool) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let targets = targets.iter().map(PathBuf::from).collect();
        assert_eq!(rm(&args), Rm { targets, folders }, "{args:?}");
    }

    #[test]
    fn finds_the_files() {
        check(&[], &[], false);
        check(&["a", "b c"], &["a", "b c"], false);
        check(&["-f", "a"], &["a"], false);
        check(&["-rf", "a"], &["a"], true);
        check(&["-fR", "a"], &["a"], true);
        check(&["-d", "a"], &["a"], true);
        check(&["--recursive", "--force", "a"], &["a"], true);
        check(&["--rec", "a"], &["a"], true);
        check(&["--interactive=once", "a"], &["a"], false);
        check(&["--", "-rf", "--"], &["-rf", "--"], false);
        check(&["-", ""], &["-", ""], false);
        check(&["a", "-r"], &["a", "-r"], true);
        check(&["a", "--", "-r"], &["a", "-r"], false);
    }
}
