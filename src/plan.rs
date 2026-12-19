//! Works out what an `mv` or `cp` command line is about to overwrite.
//!
//! As in [`crate::args`], when in doubt this names too many files. `finish`
//! drops whatever turns out to be untouched.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

const MACOS: bool = cfg!(target_os = "macos");

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub overwrites: Vec<PathBuf>,
    /// Files that disappear, as if by `rm`.
    pub deletes: Vec<PathBuf>,
    /// From, to.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Whether files to be overwritten may be saved by hard link.
    pub by_link: bool,
}

/// `mv` replaces a file by removing its name, and never writes into it. So the
/// old file can be saved by link, as long as everything is on one disk.
///
/// A file can be both in `moves` and saved, when it is not clear which will
/// happen to it. `finish` finds out.
pub fn mv(args: &[OsString], cwd: &Path) -> Plan {
    let typed = Typed::parse(args);
    let mut plan = Plan {
        by_link: true,
        ..Plan::default()
    };
    // Swaps two files, so nothing is lost and doing it again reverses it.
    if typed.long("exchange") {
        return plan;
    }
    // Which source is headed for each name.
    let mut taken: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (from, to) in typed.pairs(cwd) {
        let Ok(source) = fs::symlink_metadata(&from) else {
            continue;
        };
        if let Ok(target) = fs::symlink_metadata(&to) {
            // `mv b folder` with `-b` renames the old `folder/b` to
            // `folder/b~`, replacing an older `folder/b~`.
            if let Some(backup) = typed.backup_of(&to) {
                plan.overwrites.push(backup.clone());
                plan.moves.push((to.clone(), backup));
            }
            // One file under two spellings: `mv notes Notes` on a disk that
            // ignores case. Nothing is replaced.
            let same = (source.dev(), source.ino()) == (target.dev(), target.ino());
            if same && (source.is_dir() || source.nlink() == 1) {
                continue;
            }
            plan.by_link &= source.dev() == target.dev();
            if !target.is_dir() || is_empty(&to) {
                plan.overwrites.push(to.clone());
            }
        }
        // `mv x/a y/a folder` names `folder/a` twice. GNU refuses the second.
        // macOS lets it replace the first.
        if let Some(earlier) = taken.insert(to.clone(), from.clone()) {
            plan.deletes.push(earlier);
        }
        plan.moves.push((from, to));
    }
    plan
}

/// `mv` can replace a folder, but only an empty one.
fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut items| items.next().is_none())
}

/// `cp` writes into the existing file, which would change a linked copy too.
/// So everything must be saved by real copy.
pub fn cp(args: &[OsString], cwd: &Path) -> Plan {
    let typed = Typed::parse(args);
    let mut plan = Plan::default();
    let recursive = typed.short(b"rRa") || typed.long("recursive") || typed.long("archive");
    let follow = typed.short(b"L") || typed.long("dereference");
    for (from, to) in typed.pairs(cwd) {
        let mut walk = Walk {
            recursive,
            follow,
            visited: HashSet::new(),
            found: Vec::new(),
        };
        walk.visit(&from, &to, true);
        // On macOS, `cp -R notes/ backup` copies what is in the folder.
        if MACOS
            && from.as_os_str().as_bytes().ends_with(b"/")
            && let Some(folder) = to.parent()
        {
            walk.visit(&from, folder, true);
        }
        for path in walk.found {
            plan.overwrites.extend(typed.backup_of(&path));
            plan.overwrites.push(path);
        }
    }
    plan
}

/// Collects the files that `cp` would write over.
struct Walk {
    recursive: bool,
    follow: bool,
    /// Folder pairs already seen, because links can form a loop.
    visited: HashSet<[u64; 4]>,
    found: Vec<PathBuf>,
}

impl Walk {
    fn visit(&mut self, from: &Path, to: &Path, typed: bool) {
        let Ok(source) = fs::symlink_metadata(from) else {
            return;
        };
        if self.recursive
            && (source.is_dir() || typed || self.follow)
            && let (Ok(a), Ok(b)) = (fs::metadata(from), fs::metadata(to))
            && a.is_dir()
            && b.is_dir()
            && self.visited.insert([a.dev(), a.ino(), b.dev(), b.ino()])
        {
            for item in fs::read_dir(from).into_iter().flatten().flatten() {
                self.visit(&item.path(), &to.join(item.file_name()), false);
            }
        }
        if source.is_dir() {
            return;
        }
        let Ok(target) = fs::symlink_metadata(to) else {
            return;
        };
        // Depending on the options, `cp` either replaces a symlink or writes
        // through it. Cover both. Folders cannot be replaced.
        if target.is_symlink() {
            self.found.push(to.to_owned());
            if let Ok(real) = fs::canonicalize(to)
                && real.is_file()
            {
                self.found.push(real);
            }
        } else if target.is_file() {
            self.found.push(to.to_owned());
        }
    }
}

/// A command line split into options and files. `mv` and `cp` share nearly all
/// of the options that decide where files go.
#[derive(Debug, Default)]
struct Typed {
    files: Vec<PathBuf>,
    short: Vec<u8>,
    long: Vec<Vec<u8>>,
    target_folder: Option<PathBuf>,
    suffix: Option<OsString>,
}

impl Typed {
    fn parse(args: &[OsString]) -> Self {
        // Options whose value is the next argument, unless attached with `=`.
        const LONG_VALUES: [&str; 4] = ["target-directory", "suffix", "no-preserve", "sparse"];
        // On macOS, `cp -S` takes no value.
        let short_values: &[u8] = if MACOS { b"t" } else { b"tS" };

        let mut typed = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let bytes = arg.as_bytes();
            // GNU accepts options after file names. macOS does not.
            let options_over = MACOS && !typed.files.is_empty();
            if bytes.len() < 2 || bytes[0] != b'-' || options_over {
                typed.files.push(arg.into());
            } else if bytes == b"--" {
                typed.files.extend(args.by_ref().map(PathBuf::from));
            } else if let Some(option) = bytes.strip_prefix(b"--") {
                let mut parts = option.splitn(2, |b| *b == b'=');
                let name = parts.next().unwrap_or_default().to_vec();
                let attached = parts.next().map(|v| OsString::from_vec(v.to_vec()));
                let takes_value = LONG_VALUES.iter().any(|l| l.as_bytes().starts_with(&name));
                let value = attached.or_else(|| takes_value.then(|| args.next().cloned())?);
                typed.set_value(name.first().copied().unwrap_or_default(), value);
                typed.long.push(name);
            } else {
                for (i, option) in bytes.iter().enumerate().skip(1) {
                    typed.short.push(*option);
                    if short_values.contains(option) {
                        let rest = &bytes[i + 1..];
                        let value = if rest.is_empty() {
                            args.next().cloned()
                        } else {
                            Some(OsString::from_vec(rest.to_vec()))
                        };
                        typed.set_value(option.to_ascii_lowercase(), value);
                        break;
                    }
                }
            }
        }
        typed
    }

    fn set_value(&mut self, option: u8, value: Option<OsString>) {
        match (option, value) {
            (b't', Some(value)) => self.target_folder = Some(value.into()),
            (b's', Some(value)) => self.suffix = Some(value),
            _ => {}
        }
    }

    fn short(&self, any_of: &[u8]) -> bool {
        self.short.iter().any(|s| any_of.contains(s))
    }

    /// GNU accepts shortened names, such as `--rec` for `--recursive`.
    fn long(&self, name: &str) -> bool {
        self.long.iter().any(|l| name.as_bytes().starts_with(l))
    }

    /// The name a file at `path` would be renamed to, to make way. It may get a
    /// number instead, such as `b.~1~`, but those never replace anything, and
    /// `finish` finds them.
    fn backup_of(&self, path: &Path) -> Option<PathBuf> {
        if !(self.short(b"b") || self.long("backup") || self.suffix.is_some()) {
            return None;
        }
        // Not `path` itself, which may end in a slash.
        let mut name = path.file_name()?.to_owned();
        let suffix = self.suffix.clone();
        let suffix = suffix.or_else(|| std::env::var_os("SIMPLE_BACKUP_SUFFIX"));
        name.push(
            suffix
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "~".into()),
        );
        Some(path.with_file_name(name))
    }

    /// Every file named, with where it will end up.
    fn pairs(&self, cwd: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut sources: Vec<PathBuf> = self.files.iter().map(|f| cwd.join(f)).collect();
        let exact = self.short(b"T") || self.long("no-target-directory");
        let folder = match &self.target_folder {
            Some(folder) => cwd.join(folder),
            None => {
                let Some(target) = sources.pop() else {
                    return Vec::new();
                };
                // macOS `mv -h` replaces a link to a folder.
                let replace_link = MACOS && self.short(b"h") && target.is_symlink();
                if exact || replace_link || !target.is_dir() {
                    return match <[PathBuf; 1]>::try_from(sources) {
                        Ok([source]) => vec![(source, target)],
                        // Several files into something that is not a folder:
                        // the command will fail.
                        Err(_) => Vec::new(),
                    };
                }
                target
            }
        };
        let mut pairs = Vec::new();
        for (source, typed) in sources.into_iter().zip(&self.files) {
            if self.long("parents") {
                let inside = typed.strip_prefix("/").unwrap_or(typed);
                // `x/../b` only leads somewhere once `cp` has created `x`, so also
                // name the place it will lead to.
                let mut direct = PathBuf::new();
                for part in inside.components() {
                    if part != Component::ParentDir {
                        direct.push(part);
                    } else if !direct.pop() {
                        break;
                    }
                }
                if direct != inside {
                    pairs.push((source.clone(), folder.join(direct)));
                }
                pairs.push((source, folder.join(inside)));
                continue;
            }
            let to = match last_name(&source) {
                // `cp -r notes/. backup` copies what is in the folder.
                None => folder.clone(),
                Some(name) => folder.join(name),
            };
            pairs.push((source, to));
        }
        pairs
    }
}

/// The last part of a path as typed. `None` for `.` and `..`, which
/// [`Path::file_name`] would hide from us in `notes/.`.
fn last_name(path: &Path) -> Option<&OsStr> {
    let bytes = path.as_os_str().as_bytes();
    let end = bytes.iter().rposition(|b| *b != b'/')? + 1;
    let start = bytes[..end]
        .iter()
        .rposition(|b| *b == b'/')
        .map_or(0, |i| i + 1);
    let name = &bytes[start..end];
    (name != b"." && name != b"..").then(|| OsStr::from_bytes(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(args: &[&str]) -> Vec<(String, String)> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        // `/` is a folder that always exists; `/none` never does.
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        let pairs = Typed::parse(&args).pairs(Path::new("/none"));
        pairs.into_iter().map(|(a, b)| (text(a), text(b))).collect()
    }

    fn check(args: &[&str], expected: &[(&str, &str)]) {
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect();
        assert_eq!(pairs(args), expected, "{args:?}");
    }

    #[test]
    fn finds_where_files_go() {
        check(&[], &[]);
        check(&["a"], &[]);
        check(&["a", "b"], &[("/none/a", "/none/b")]);
        check(&["-f", "--", "-a", "b"], &[("/none/-a", "/none/b")]);
        check(&["a", "b", "/"], &[("/none/a", "/a"), ("/none/b", "/b")]);
        check(&["a", "b", "c"], &[]);
        check(&["x/y/", "/"], &[("/none/x/y/", "/y")]);
        check(&["-t", "/", "a"], &[("/none/a", "/a")]);
        check(&["-vt/", "a"], &[("/none/a", "/a")]);
        check(&["--target-directory=/", "a"], &[("/none/a", "/a")]);
        check(&["--target", "/", "a"], &[("/none/a", "/a")]);
        check(&["-T", "a", "/"], &[("/none/a", "/")]);
        check(&["x/.", "/"], &[("/none/x/.", "/")]);
        check(&["--parents", "x/y", "/"], &[("/none/x/y", "/x/y")]);
        check(&["--parents", "/none/x", "/"], &[("/none/x", "/none/x")]);
        check(
            &["--no-preserve", "mode", "a", "b"],
            &[("/none/a", "/none/b")],
        );
        check(&["--no-preserve=mode", "a", "b"], &[("/none/a", "/none/b")]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gnu_options_can_come_last() {
        check(&["a", "b", "-f"], &[("/none/a", "/none/b")]);
        check(&["-S", ".bak", "a", "b"], &[("/none/a", "/none/b")]);
    }

    #[test]
    fn odd_command_lines_do_not_crash() {
        for args in [
            &["-t"][..],
            &["--"],
            &["--=x"],
            &["-"],
            &["", ""],
            &["--target-directory"],
        ] {
            pairs(args);
        }
    }
}
