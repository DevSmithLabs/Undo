#![allow(clippy::unwrap_used)]
//! Tries to make the engine lose data.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use putback::cleanup::{self, Policy};
use putback::copy::{Limits, remove_tree};
use putback::error::Error;
use putback::manifest::{Change, Manifest, Stamp, State};
use putback::restore::{Outcome, restore};
use putback::settle::finish;
use putback::snapshot::{Request, save};
use putback::store::Store;

const LIMITS: Limits = Limits {
    max_copy_bytes: 64 << 20,
    min_free_bytes: 0,
};

/// A private work folder and store, removed when the test ends.
struct Sandbox {
    root: PathBuf,
    work: PathBuf,
    store: Store,
    by_link: bool,
}

impl Sandbox {
    /// Saves the way `rm` does, by hard link where that is safe.
    fn new() -> Self {
        Self::at(&std::env::temp_dir())
    }

    /// Saves by real copy, as happens between two disks.
    fn copying() -> Self {
        let mut sandbox = Self::new();
        sandbox.by_link = false;
        sandbox
    }

    fn at(base: &Path) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = base.join(format!("putback-test-{}-{n}", std::process::id()));
        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        let store = Store::open(&root.join("store")).unwrap();
        // macOS temp folders sit behind a symlink; compare real paths.
        let work = fs::canonicalize(work).unwrap();
        Self {
            root,
            work,
            store,
            by_link: true,
        }
    }

    fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.work.join(name)
    }

    fn write(&self, name: impl AsRef<Path>, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn try_save(&self, targets: &[&OsStr], limits: Limits) -> Option<Manifest> {
        let targets: Vec<PathBuf> = targets.iter().map(PathBuf::from).collect();
        let args: Vec<OsString> = targets.iter().map(OsString::from).collect();
        let request = Request {
            command: "rm",
            args: &args,
            cwd: &self.work,
            targets: &targets,
            overwrites: &[],
            moves: &[],
            by_link: self.by_link,
        };
        save(&self.store, &request, limits).unwrap()
    }

    fn save(&self, targets: &[&str]) -> Manifest {
        let targets: Vec<&OsStr> = targets.iter().map(OsStr::new).collect();
        self.try_save(&targets, LIMITS).expect("something to save")
    }

    /// Saves one item, deletes it as `rm -rf` would, and restores it. Does so
    /// once by link and once by copy.
    fn round_trip(&mut self, name: impl AsRef<OsStr>) {
        for by_link in [true, false] {
            self.by_link = by_link;
            self.one_round_trip(name.as_ref());
        }
    }

    fn one_round_trip(&self, name: &OsStr) {
        let before = describe(&self.path(name));
        let action = self.try_save(&[name], LIMITS).expect("something to save");
        self.delete(&self.path(name));
        assert!(finish(&self.store, &action.id, 0).unwrap());
        let outcomes = restore(&self.store, &action.id).unwrap();
        assert_eq!(outcomes, [Outcome::Restored(self.path(name))]);
        assert_eq!(describe(&self.path(name)), before);
        self.assert_no_leftovers();
    }

    /// Like `rm -rf`: unlinks, without touching the files themselves.
    fn delete(&self, path: &Path) {
        remove_tree(path).unwrap();
    }

    fn assert_no_leftovers(&self) {
        for item in fs::read_dir(&self.work).unwrap() {
            let name = item.unwrap().file_name();
            let name = name.to_string_lossy();
            assert!(!name.ends_with(".tmp"), "left behind: {name}");
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = remove_tree(&self.root);
    }
}

/// Everything we promise to keep: type, mode, modified time and contents.
fn describe(root: &Path) -> BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)> {
    fn walk(root: &Path, path: &Path, all: &mut BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)>) {
        let meta = fs::symlink_metadata(path).unwrap();
        let content = if meta.is_symlink() {
            fs::read_link(path).unwrap().into_os_string().into_vec()
        } else if meta.is_file() {
            fs::read(path).unwrap()
        } else {
            for item in fs::read_dir(path).unwrap() {
                walk(root, &item.unwrap().path(), all);
            }
            Vec::new()
        };
        let key = path.strip_prefix(root).unwrap().to_owned();
        all.insert(key, (meta.mode(), meta.mtime(), meta.mtime_nsec(), content));
    }
    let mut all = BTreeMap::new();
    walk(root, root, &mut all);
    all
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

// ---- Things must come back exactly as they were

#[test]
fn file_comes_back_with_mode_and_time() {
    let mut s = Sandbox::new();
    let file = s.write("secret.key", "top secret");
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    File::open(&file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::new(1_000_000_000, 123_000_000))
        .unwrap();
    s.round_trip("secret.key");
}

#[test]
fn special_permission_bits_come_back() {
    let mut s = Sandbox::new();
    let tool = s.write("tool", "#!/bin/sh\n");
    fs::set_permissions(&tool, Permissions::from_mode(0o4755)).unwrap();
    s.round_trip("tool");
    fs::create_dir(s.path("shared")).unwrap();
    fs::set_permissions(s.path("shared"), Permissions::from_mode(0o1777)).unwrap();
    s.round_trip("shared");
}

#[test]
fn folder_with_everything_in_it_comes_back() {
    let mut s = Sandbox::new();
    s.write("d/a.txt", "a");
    s.write("d/deep/er/b.txt", "b");
    s.write("d/empty.txt", "");
    fs::create_dir(s.path("d/empty-folder")).unwrap();
    symlink("a.txt", s.path("d/good-link")).unwrap();
    symlink("/does/not/exist", s.path("d/broken-link")).unwrap();
    s.write("d/locked/inside.txt", "read-only parent");
    fs::set_permissions(s.path("d/locked"), Permissions::from_mode(0o555)).unwrap();
    s.round_trip("d");
}

#[test]
fn a_symlink_is_saved_itself_not_its_target() {
    let mut s = Sandbox::new();
    s.write("real/precious.txt", "still here");
    symlink("real", s.path("link")).unwrap();
    s.round_trip("link");
    assert_eq!(read(&s.path("real/precious.txt")), "still here");
}

#[test]
fn unusual_names_come_back() {
    let mut s = Sandbox::new();
    let names = [
        "-rf",
        "two words",
        "line\nbreak",
        "*",
        "\"quoted\"",
        "naïve-日本",
    ];
    for name in names {
        s.write(name, name);
        s.round_trip(name);
    }
}

/// macOS refuses to create such names, so this can only happen on Linux.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_text_comes_back() {
    let mut s = Sandbox::new();
    let name = OsString::from_vec(b"caf\xe9.txt".to_vec());
    s.write(&name, "latin-1");
    s.round_trip(&name);
}

#[test]
fn hard_links_inside_a_folder_stay_linked() {
    let mut s = Sandbox::new();
    s.write("d/one", "shared");
    fs::hard_link(s.path("d/one"), s.path("d/two")).unwrap();
    s.round_trip("d");
    let inode = |name| fs::metadata(s.path(name)).unwrap().ino();
    assert_eq!(inode("d/one"), inode("d/two"));
}

/// `putback` by edaywalid fails this one: it restores "changed".
#[test]
fn editing_another_hard_link_does_not_change_the_saved_copy() {
    let s = Sandbox::new();
    let a = s.write("a", "original");
    fs::hard_link(&a, s.path("b")).unwrap();
    let action = s.save(&["a"]);
    fs::remove_file(&a).unwrap();
    fs::write(s.path("b"), "changed").unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&a), "original");
    assert_eq!(read(&s.path("b")), "changed");
}

#[test]
fn random_folders_come_back() {
    let mut seed = 42_u64;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let mut s = Sandbox::new();
    for _ in 0..15 {
        let mut folders = vec![PathBuf::from("tree")];
        fs::create_dir(s.path("tree")).unwrap();
        for n in 0..60 {
            let parent = folders[random(folders.len() as u64) as usize].clone();
            let path = parent.join(format!("item {n}"));
            match random(4) {
                0 => {
                    fs::create_dir(s.path(&path)).unwrap();
                    folders.push(path);
                }
                1 => symlink(format!("item {}", random(60)), s.path(&path)).unwrap(),
                _ => {
                    let body = vec![random(256) as u8; random(20_000) as usize];
                    fs::write(s.path(&path), body).unwrap();
                    let mode = 0o400 | random(0o400) as u32;
                    fs::set_permissions(s.path(&path), Permissions::from_mode(mode)).unwrap();
                }
            }
        }
        s.round_trip("tree");
        remove_tree(&s.path("tree")).unwrap();
    }
}

#[test]
fn works_when_the_store_is_on_another_disk() {
    let s = Sandbox::new();
    let shm = Path::new("/dev/shm");
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if dev(shm).is_none() || dev(shm) == dev(&s.work) {
        eprintln!("skipped: no second disk here");
        return;
    }
    let other = Sandbox::at(shm);
    let file = s.write("d/file", "travels");
    let targets = [s.path("d")];
    let request = Request {
        command: "rm",
        args: &[],
        cwd: &s.work,
        targets: &targets,
        overwrites: &[],
        moves: &[],
        by_link: false,
    };
    let action = save(&other.store, &request, LIMITS).unwrap().unwrap();
    remove_tree(&s.path("d")).unwrap();
    restore(&other.store, &action.id).unwrap();
    assert_eq!(read(&file), "travels");
}

// ---- Newer work must never be overwritten

#[test]
fn a_recreated_file_is_kept_and_the_old_one_goes_beside_it() {
    let s = Sandbox::new();
    let file = s.write("notes.txt", "old");
    let action = s.save(&["notes.txt"]);
    fs::remove_file(&file).unwrap();
    fs::write(&file, "newer work").unwrap();
    let placed = s.path(format!("notes.txt.restored-{}", action.id));
    assert_eq!(
        restore(&s.store, &action.id).unwrap(),
        [Outcome::Beside {
            original: file.clone(),
            placed: placed.clone()
        }]
    );
    assert_eq!(read(&file), "newer work");
    assert_eq!(read(&placed), "old");
    s.assert_no_leftovers();
}

#[test]
fn a_recreated_folder_is_not_merged_into() {
    let s = Sandbox::new();
    s.write("d/old.txt", "old");
    let action = s.save(&["d"]);
    remove_tree(&s.path("d")).unwrap();
    finish(&s.store, &action.id, 0).unwrap();
    // Even an empty folder counts as something in the way.
    fs::create_dir(s.path("d")).unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(fs::read_dir(s.path("d")).unwrap().count(), 0);
    let placed = s.path(format!("d.restored-{}", action.id));
    assert_eq!(read(&placed.join("old.txt")), "old");
}

#[test]
fn a_symlink_in_the_way_is_not_followed() {
    let s = Sandbox::new();
    let file = s.write("config", "old");
    let other = s.write("elsewhere", "do not touch");
    let action = s.save(&["config"]);
    fs::remove_file(&file).unwrap();
    symlink(&other, &file).unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&other), "do not touch");
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
}

#[test]
fn the_beside_name_can_be_taken_too() {
    let s = Sandbox::new();
    let file = s.write("f", "old");
    let action = s.save(&["f"]);
    fs::remove_file(&file).unwrap();
    fs::write(&file, "newer").unwrap();
    let first = s.write(format!("f.restored-{}", action.id), "also mine");
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&file), "newer");
    assert_eq!(read(&first), "also mine");
    let second = s.path(format!("f.restored-{}-2", action.id));
    assert_eq!(read(&second), "old");
}

/// Another program creates the same file at the same moment we restore it.
#[test]
fn racing_another_program_never_loses_either_file() {
    let s = Sandbox::new();
    for _ in 0..300 {
        let file = s.write("f", "old");
        let action = s.save(&["f"]);
        fs::remove_file(&file).unwrap();
        let rival = file.clone();
        let rival = thread::spawn(move || {
            let mut options = OpenOptions::new();
            match options.write(true).create_new(true).open(rival) {
                Ok(mut f) => f.write_all(b"rival").map(|()| true).unwrap(),
                Err(_) => false,
            }
        });
        let outcomes = restore(&s.store, &action.id).unwrap();
        let rival_won = rival.join().unwrap();
        match &outcomes[0] {
            Outcome::Restored(_) => assert!(!rival_won),
            Outcome::Beside { placed, .. } => {
                assert!(rival_won);
                assert_eq!(read(&file), "rival");
                assert_eq!(read(placed), "old");
                fs::remove_file(placed).unwrap();
            }
            other => panic!("{other:?}"),
        }
        fs::remove_file(&file).unwrap();
    }
}

// ---- Being honest about what was not saved

#[test]
fn too_large_is_refused_with_a_reason_and_leaves_nothing() {
    let s = Sandbox::copying();
    s.write("small", "ok");
    // A sparse file: huge on paper, nothing on disk.
    let big = File::create(s.path("big")).unwrap();
    big.set_len(1 << 40).unwrap();
    // Where the disk can clone, size does not matter and it is simply saved.
    let action = s.save(&["big", "small"]);
    let (big, small) = (&action.entries[0], &action.entries[1]);
    assert!(
        small.saved_as.is_some(),
        "one refusal must not stop the rest"
    );
    if big.saved_as.is_none() {
        assert!(big.skipped_reason.as_ref().unwrap().contains("limit"));
        assert!(!s.store.action_dir(&action.id).join("data/0").exists());
        fs::remove_file(s.path("small")).unwrap();
        fs::remove_file(s.path("big")).unwrap();
        let outcomes = restore(&s.store, &action.id).unwrap();
        assert!(matches!(outcomes[0], Outcome::NeverSaved { .. }));
        assert!(matches!(outcomes[1], Outcome::Restored(_)));
    }
}

#[test]
fn a_nearly_full_disk_is_refused() {
    let s = Sandbox::copying();
    s.write("f", "data");
    let limits = Limits {
        min_free_bytes: u64::MAX,
        ..LIMITS
    };
    let action = s.try_save(&[OsStr::new("f")], limits).unwrap();
    let entry = &action.entries[0];
    if entry.saved_as.is_none() {
        assert!(entry.skipped_reason.as_ref().unwrap().contains("full"));
    }
}

#[test]
fn a_pipe_is_skipped_without_hanging() {
    let s = Sandbox::new();
    s.write("d/file", "kept");
    for pipe in ["pipe", "d/pipe"] {
        let made = Command::new("mkfifo").arg(s.path(pipe)).status().unwrap();
        assert!(made.success());
    }
    let action = s.save(&["pipe", "d"]);
    let by_name = |name| {
        let path = s.path(name);
        action.entries.iter().find(|e| e.path == path).unwrap()
    };
    assert!(by_name("pipe").saved_as.is_none());
    assert!(by_name("d").saved_as.is_some());
    assert_eq!(by_name("d").warnings.len(), 1);
}

#[test]
fn one_unreadable_file_does_not_stop_the_rest() {
    let s = Sandbox::copying();
    s.write("d/good", "good");
    let bad = s.write("d/bad", "bad");
    fs::set_permissions(&bad, Permissions::from_mode(0o000)).unwrap();
    if File::open(&bad).is_ok() {
        eprintln!("skipped: root can read everything");
        return;
    }
    let action = s.save(&["d"]);
    assert!(action.entries[0].warnings[0].contains("bad"));
    remove_tree(&s.path("d")).unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&s.path("d/good")), "good");
}

#[test]
fn nothing_to_save_records_nothing() {
    let s = Sandbox::new();
    assert!(s.try_save(&[OsStr::new("missing")], LIMITS).is_none());
    assert!(s.try_save(&[], LIMITS).is_none());
    assert!(s.store.ids().unwrap().is_empty());
}

// ---- Awkward targets

#[test]
fn naming_the_same_thing_twice_saves_it_once() {
    let s = Sandbox::new();
    s.write("d/inner", "x");
    let action = s.save(&["d/inner", "d", "./d", "d/"]);
    assert_eq!(action.entries.len(), 1);
    remove_tree(&s.path("d")).unwrap();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert_eq!(outcomes, [Outcome::Restored(s.path("d"))]);
}

#[test]
fn deleting_a_folder_that_holds_the_store_does_not_loop() {
    let s = Sandbox::new();
    let root = fs::canonicalize(&s.root).unwrap();
    let action = s.save(&[root.to_str().unwrap()]);
    let reason = action.entries[0].skipped_reason.as_ref().unwrap();
    assert!(reason.contains("saved copies"));
}

#[test]
fn missing_parent_folders_are_recreated() {
    let s = Sandbox::new();
    let file = s.write("a/b/c", "deep");
    let action = s.save(&["a/b/c"]);
    remove_tree(&s.path("a")).unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&file), "deep");
}

// ---- Failures halfway

#[test]
fn a_failed_restore_can_be_retried_without_duplicates() {
    let s = Sandbox::new();
    let good = s.write("good", "good");
    let file = s.write("parent/file", "file");
    let action = s.save(&["good", "parent/file"]);
    fs::remove_file(&good).unwrap();
    remove_tree(&s.path("parent")).unwrap();
    // A file where the parent folder should be.
    fs::write(s.path("parent"), "in the way").unwrap();

    let first = restore(&s.store, &action.id).unwrap();
    assert_eq!(first[0], Outcome::Restored(good.clone()));
    assert!(matches!(first[1], Outcome::Failed { .. }));
    assert_eq!(read(&s.path("parent")), "in the way");

    fs::remove_file(s.path("parent")).unwrap();
    let second = restore(&s.store, &action.id).unwrap();
    assert_eq!(second, [Outcome::Restored(file)]);
    assert!(matches!(
        restore(&s.store, &action.id),
        Err(Error::AlreadyUndone(_))
    ));
    s.assert_no_leftovers();
}

#[test]
fn a_damaged_copy_is_reported_not_restored() {
    let s = Sandbox::new();
    let file = s.write("f", "complete");
    let action = s.save(&["f"]);
    fs::remove_file(&file).unwrap();
    fs::write(s.store.action_dir(&action.id).join("data/0"), "comp").unwrap();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert!(matches!(&outcomes[0], Outcome::Failed { why, .. } if why.contains("incomplete")));
    assert!(!file.exists());
}

#[test]
fn an_edited_record_cannot_point_outside_the_store() {
    let s = Sandbox::new();
    let file = s.write("f", "x");
    let mut action = s.save(&["f"]);
    fs::remove_file(&file).unwrap();
    for bad in [
        "../../../etc/passwd",
        "/etc/passwd",
        "data/../../x",
        "data/",
    ] {
        action.entries[0].saved_as = Some(bad.into());
        s.store.write(&action).unwrap();
        let outcomes = restore(&s.store, &action.id).unwrap();
        assert!(matches!(outcomes[0], Outcome::Failed { .. }), "{bad}");
    }
    for bad in ["", "..", "../x", "/etc", "a/b"] {
        assert!(matches!(s.store.load(bad), Err(Error::NoSuchAction(_))));
    }
    assert!(!file.exists());
}

#[test]
fn changes_we_cannot_restore_yet_are_refused() {
    let s = Sandbox::new();
    let file = s.write("f", "current");
    let mut action = s.save(&["f"]);
    action.entries[0].change = Change::Created;
    s.store.write(&action).unwrap();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert!(matches!(outcomes[0], Outcome::Failed { .. }));
    assert_eq!(read(&file), "current");
}

/// On some systems, file times only move on every few milliseconds. A fast `cp`
/// can then change a file without changing any of its times.
#[test]
fn an_overwrite_too_quick_for_the_clock_is_noticed() {
    let s = Sandbox::new();
    let file = s.write("f", "old");
    let request = Request {
        command: "cp",
        args: &[],
        cwd: &s.work,
        targets: &[],
        overwrites: &[PathBuf::from("f")],
        moves: &[],
        by_link: false,
    };
    let mut action = save(&s.store, &request, LIMITS).unwrap().unwrap();
    fs::write(&file, "new").unwrap();
    action.entries[0].before = Stamp::read(&file);
    s.store.write(&action).unwrap();
    assert!(finish(&s.store, &action.id, 0).unwrap());
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&file), "old");
}

#[test]
fn a_file_changing_while_saved_is_kept_with_a_warning_or_intact() {
    let s = Sandbox::copying();
    let file = s.path("log");
    fs::write(&file, vec![b'.'; 4 << 20]).unwrap();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut log = OpenOptions::new().append(true).open(&file).unwrap();
            while !stop.load(Ordering::Relaxed) {
                log.write_all(b"x").unwrap();
            }
        });
        let saved: Vec<Manifest> = (0..5).map(|_| s.save(&["log"])).collect();
        stop.store(true, Ordering::Relaxed);
        for action in saved {
            assert!(action.entries[0].saved_as.is_some());
            assert!(action.entries[0].size >= 4 << 20);
        }
    });
}

/// Not a test by itself: the next test runs it in a process it then kills.
#[test]
#[ignore = "helper for being_killed_never_leaves_a_false_record"]
fn helper_save_until_killed() {
    let Some(root) = std::env::var_os("PUTBACK_TEST_ROOT").map(PathBuf::from) else {
        return;
    };
    let store = Store::open(&root.join("store")).unwrap();
    let work = fs::canonicalize(root.join("work")).unwrap();
    let targets = [work.join("d")];
    let request = Request {
        command: "rm",
        args: &[],
        cwd: &work,
        targets: &targets,
        overwrites: &[],
        moves: &[],
        by_link: false,
    };
    loop {
        let action = save(&store, &request, LIMITS).unwrap().unwrap();
        // The folder still exists, so this goes beside it.
        restore(&store, &action.id).unwrap();
    }
}

#[test]
fn being_killed_never_leaves_a_false_record() {
    let s = Sandbox::new();
    for n in 0..200 {
        s.write(format!("d/{n}"), &format!("file {n}"));
    }
    let before = describe(&s.path("d"));
    for round in 0..20 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "helper_save_until_killed"])
            .env("PUTBACK_TEST_ROOT", &s.root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_millis(20 + round * 7));
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert_eq!(describe(&s.path("d")), before);

    let ids = s.store.ids().unwrap();
    assert!(!ids.is_empty(), "the child never finished a save");
    for id in &ids {
        // Every record that exists must describe a complete copy.
        let action = s.store.load(id).unwrap();
        assert_eq!(describe(&s.store.action_dir(id).join("data/0")), before);
        assert_eq!(action.entries[0].items, 201);
    }
    // Anything under a final name must be complete. Only temporary names may
    // hold half a restore.
    for item in fs::read_dir(&s.work).unwrap() {
        let item = item.unwrap();
        if !item.file_name().to_string_lossy().ends_with(".tmp") {
            assert_eq!(describe(&item.path()), before);
        }
    }
}

/// Needs a tiny disk, so it only runs when pointed at one:
/// `PUTBACK_TEST_SMALL_DISK=/mnt/tiny cargo test -- --ignored really_full`
#[test]
#[ignore = "needs PUTBACK_TEST_SMALL_DISK"]
fn a_really_full_disk_fails_cleanly() {
    let disk = std::env::var_os("PUTBACK_TEST_SMALL_DISK").expect("PUTBACK_TEST_SMALL_DISK");
    let small = Sandbox::at(Path::new(&disk));
    let s = Sandbox::new();
    let file = s.path("f");
    fs::write(&file, vec![7; 600 << 10]).unwrap();
    let targets = [file.clone()];
    let request = Request {
        command: "rm",
        args: &[],
        cwd: &s.work,
        targets: &targets,
        overwrites: &[],
        moves: &[],
        by_link: false,
    };
    let mut saved = Vec::new();
    let refused = loop {
        match save(&small.store, &request, LIMITS) {
            Ok(Some(action)) if action.entries[0].saved_as.is_some() => saved.push(action.id),
            Ok(Some(action)) => break action.entries[0].skipped_reason.clone().unwrap(),
            Ok(None) => panic!("the file exists"),
            // No room even for the record. The caller warns and carries on.
            Err(error) => break error.to_string(),
        }
        assert!(saved.len() < 1000, "that disk is not small");
    };
    eprintln!("{} saved, then: {refused}", saved.len());
    assert!(!saved.is_empty());
    fs::remove_file(&file).unwrap();
    restore(&small.store, &saved[0]).unwrap();
    assert_eq!(fs::read(&file).unwrap(), vec![7; 600 << 10]);

    // And restoring onto the full disk: nothing half-written appears.
    let target = small.path("g");
    let mut action = s.save(&[file.to_str().unwrap()]);
    action.entries[0].path = target.clone();
    s.store.write(&action).unwrap();
    fs::write(small.path("filler"), vec![0; 64 << 20]).unwrap_err();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert!(
        matches!(outcomes[0], Outcome::Failed { .. }),
        "{outcomes:?}"
    );
    assert!(!target.exists());

    // But what was saved by link comes back even with no space left.
    fs::remove_file(small.path("filler")).unwrap();
    let linked = small.write("linked", "still possible");
    let action = small.save(&["linked"]);
    fs::write(small.path("filler"), vec![0; 64 << 20]).unwrap_err();
    fs::remove_file(&linked).unwrap();
    let outcomes = restore(&small.store, &action.id);
    assert_eq!(read(&linked), "still possible", "{outcomes:?}");
    small.assert_no_leftovers();
}

// ---- The store itself

#[test]
fn the_store_is_private_even_if_it_was_not() {
    let s = Sandbox::new();
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    assert_eq!(mode(s.store.actions_dir()), 0o700);
    fs::set_permissions(s.store.actions_dir(), Permissions::from_mode(0o755)).unwrap();
    let store = Store::open(&s.root.join("store")).unwrap();
    assert_eq!(mode(store.actions_dir()), 0o700);
    s.write("f", "x");
    let dir = store.action_dir(&s.save(&["f"]).id);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("manifest.json")), 0o600);
}

#[test]
fn a_store_that_is_a_symlink_is_refused() {
    let s = Sandbox::new();
    let trap = s.path("trap");
    fs::create_dir(&trap).unwrap();
    fs::create_dir(s.path("root")).unwrap();
    symlink(&trap, s.path("root/actions")).unwrap();
    assert!(Store::open(&s.path("root")).is_err());
}

#[test]
fn newest_is_first_even_when_saved_together() {
    let s = Sandbox::new();
    s.write("f", "x");
    let mut made: Vec<String> = (0..50).map(|_| s.save(&["f"]).id).collect();
    made.reverse();
    assert_eq!(s.store.ids().unwrap(), made);
}

#[test]
fn the_record_matches_the_shared_agreement() {
    let s = Sandbox::new();
    s.write("notes", "hello");
    let action = s.save(&["notes"]);
    let text = read(&s.store.action_dir(&action.id).join("manifest.json"));
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["command"], "rm");
    assert_eq!(json["args"][0], "notes");
    assert_eq!(json["state"], "started");
    let entry = &json["entries"][0];
    assert_eq!(entry["path"], s.path("notes").to_str().unwrap());
    assert_eq!(entry["change"], "deleted");
    assert_eq!(entry["kind"], "file");
    assert_eq!(entry["size"], 5);
    assert_eq!(entry["saved_as"], "data/0");
    assert_eq!(s.store.load(&action.id).unwrap(), action);
    assert_eq!(action.state, State::Started);
}

// ---- Saving by hard link, as `rm` does

#[test]
fn a_linked_file_goes_into_the_store_and_back_without_copying() {
    let s = Sandbox::new();
    let file = s.write("f", "original");
    let inode = fs::metadata(&file).unwrap().ino();
    let action = s.save(&["f"]);
    let saved = s.store.action_dir(&action.id).join("data/0");
    assert_eq!(fs::metadata(&saved).unwrap().ino(), inode);
    fs::remove_file(&file).unwrap();
    finish(&s.store, &action.id, 0).unwrap();
    restore(&s.store, &action.id).unwrap();
    assert_eq!(read(&file), "original");
    let meta = fs::metadata(&file).unwrap();
    assert_eq!(meta.ino(), inode);
    // The store let go of it, so deleting it again is just as quick.
    assert_eq!(meta.nlink(), 1);
    assert!(!saved.exists());
}

#[test]
fn an_unreadable_file_can_be_saved_by_link_and_comes_back() {
    let mut s = Sandbox::new();
    let file = s.write("d/private", "x");
    fs::set_permissions(&file, Permissions::from_mode(0o000)).unwrap();
    if File::open(&file).is_ok() {
        eprintln!("skipped: root can read everything");
        return;
    }
    s.by_link = true;
    let action = s.save(&["d"]);
    assert!(action.entries[0].warnings.is_empty());
    remove_tree(&s.path("d")).unwrap();
    finish(&s.store, &action.id, 0).unwrap();
    assert_eq!(
        restore(&s.store, &action.id).unwrap(),
        [Outcome::Restored(s.path("d"))]
    );
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o000);
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read(&file), "x");
}

// ---- Commands that delete less than they were told to

#[test]
fn if_nothing_was_deleted_the_action_disappears() {
    for s in [Sandbox::new(), Sandbox::copying()] {
        s.write("f", "x");
        s.write("d/g", "y");
        symlink("f", s.path("l")).unwrap();
        let before = describe(&s.work);
        let action = s.save(&["f", "d", "l"]);
        assert!(!finish(&s.store, &action.id, 1).unwrap());
        assert!(s.store.ids().unwrap().is_empty());
        assert!(!s.store.action_dir(&action.id).exists());
        assert_eq!(describe(&s.work), before);
        assert_eq!(fs::metadata(s.path("f")).unwrap().nlink(), 1);
    }
}

#[test]
fn a_partly_deleted_folder_gets_only_its_missing_pieces_back() {
    for s in [Sandbox::new(), Sandbox::copying()] {
        for name in ["d/keep", "d/gone", "d/sub/keep", "d/sub/gone", "d/whole/a"] {
            s.write(name, name);
        }
        // A read-only folder, to check we can still tidy up our copy of it.
        fs::set_permissions(s.path("d/sub"), Permissions::from_mode(0o755)).unwrap();
        let before = describe(&s.path("d"));
        let action = s.save(&["d"]);
        fs::remove_file(s.path("d/gone")).unwrap();
        fs::remove_file(s.path("d/sub/gone")).unwrap();
        remove_tree(&s.path("d/whole")).unwrap();
        fs::write(s.path("d/keep"), "edited since").unwrap();

        assert!(finish(&s.store, &action.id, 1).unwrap());
        let saved = s.store.action_dir(&action.id).join("data/0");
        assert!(!saved.join("sub/keep").exists(), "not tidied up");
        assert!(saved.join("sub/gone").exists());

        let outcomes = restore(&s.store, &action.id).unwrap();
        for name in ["d/gone", "d/sub/gone", "d/whole"] {
            assert!(outcomes.contains(&Outcome::Restored(s.path(name))));
        }
        for name in ["d/gone", "d/sub/gone", "d/sub/keep", "d/whole/a"] {
            assert_eq!(read(&s.path(name)), name);
        }
        assert_eq!(read(&s.path("d/keep")), "edited since");
        let after = describe(&s.path("d"));
        let extra = after.keys().filter(|k| !before.contains_key(*k)).count();
        // By copy, the edited file looks replaced, so its old version is kept
        // beside it. By link, our copy was edited along with it.
        assert_eq!(extra, usize::from(!s.by_link));
    }
}

#[test]
fn a_file_replaced_at_once_is_not_mistaken_for_the_old_one() {
    for s in [Sandbox::new(), Sandbox::copying()] {
        let file = s.write("f", "old!");
        let action = s.save(&["f"]);
        fs::remove_file(&file).unwrap();
        // Same size, and the system often reuses the same inode number.
        fs::write(&file, "new!").unwrap();
        assert!(finish(&s.store, &action.id, 0).unwrap());
        restore(&s.store, &action.id).unwrap();
        assert_eq!(read(&file), "new!");
        assert_eq!(read(&s.path(format!("f.restored-{}", action.id))), "old!");
    }
}

// ---- Ctrl+C, so `finish` never runs

#[test]
fn an_interrupted_delete_can_be_undone_without_touching_the_rest() {
    for s in [Sandbox::new(), Sandbox::copying()] {
        s.write("d/a", "a");
        s.write("d/b", "b");
        let before = describe(&s.path("d"));
        let action = s.save(&["d"]);
        fs::remove_file(s.path("d/a")).unwrap();
        let outcomes = restore(&s.store, &action.id).unwrap();
        assert_eq!(outcomes, [Outcome::Restored(s.path("d/a"))]);
        let after = describe(&s.path("d"));
        assert_eq!(
            after.keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>()
        );
    }
}

/// `putback` runs in one terminal while a slow `rm -r` still runs in another.
#[test]
fn undoing_a_running_delete_does_not_lose_what_it_deletes_next() {
    let s = Sandbox::new();
    s.write("d/a", "a");
    s.write("d/b", "b");
    let action = s.save(&["d"]);
    fs::remove_file(s.path("d/a")).unwrap();
    restore(&s.store, &action.id).unwrap();
    // The rm carries on, then reports that it is done.
    fs::remove_file(s.path("d/b")).unwrap();
    assert!(finish(&s.store, &action.id, 0).unwrap());
    assert_eq!(s.store.load(&action.id).unwrap().state, State::Done);
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert_eq!(outcomes, [Outcome::Restored(s.path("d/b"))]);
    assert_eq!(read(&s.path("d/a")), "a");
    assert_eq!(read(&s.path("d/b")), "b");
}

#[test]
fn a_saved_path_may_not_pass_through_a_symlink() {
    let s = Sandbox::new();
    s.write("outside/secret", "x");
    s.write("d/f", "x");
    symlink(s.path("outside"), s.path("d/link")).unwrap();
    let mut action = s.save(&["d"]);
    remove_tree(&s.path("d")).unwrap();
    finish(&s.store, &action.id, 0).unwrap();
    action = s.store.load(&action.id).unwrap();
    action.entries[0].saved_as = Some("data/0/link/secret".into());
    s.store.write(&action).unwrap();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert!(matches!(&outcomes[0], Outcome::Failed { why, .. } if why.contains("outside")));
}

// ---- Cleanup

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Keeps at most this many bytes, whatever the age.
fn at_most(bytes: u64) -> Policy {
    Policy {
        max_total_bytes: bytes,
        ..Policy::default()
    }
}

impl Sandbox {
    /// Deletes a new file the way a finished `rm` does, and returns the ID.
    fn rm_new(&self, name: &str, size: usize) -> String {
        let file = self.write(name, &"x".repeat(size));
        let action = self.save(&[name]);
        fs::remove_file(file).unwrap();
        finish(&self.store, &action.id, 0).unwrap();
        action.id
    }

    fn gc(&self, policy: Policy, now: SystemTime) -> cleanup::Report {
        cleanup::gc(&self.store, policy, now).unwrap().unwrap()
    }
}

#[test]
fn old_actions_go_after_a_week_and_not_before() {
    let s = Sandbox::new();
    let id = s.rm_new("f", 100);
    let now = SystemTime::now();
    let report = s.gc(Policy::default(), now + 7 * DAY - Duration::from_secs(60));
    assert_eq!((report.removed.actions, report.kept.actions), (0, 1));
    let report = s.gc(Policy::default(), now + 7 * DAY + Duration::from_secs(60));
    assert_eq!((report.removed.actions, report.removed.bytes), (1, 100));
    assert!(!s.store.action_dir(&id).exists());
}

#[test]
fn too_much_removes_undone_first_then_oldest_and_never_the_latest() {
    let s = Sandbox::copying();
    let a = s.rm_new("a", 100);
    let b = s.rm_new("b", 100);
    let undone = s.rm_new("c", 100);
    // As if saved on another disk: undone, but our copy is still there.
    let mut action = s.store.load(&undone).unwrap();
    action.state = State::Undone;
    s.store.write(&action).unwrap();
    let latest = s.rm_new("d", 1000);

    let now = SystemTime::now();
    let left = || s.store.ids().unwrap();
    s.gc(at_most(1300), now);
    assert_eq!(left().len(), 4, "exactly at the limit is fine");
    s.gc(at_most(1299), now);
    assert_eq!(left(), [latest.clone(), b.clone(), a]);
    s.gc(at_most(1199), now);
    assert_eq!(left(), [latest.clone(), b]);
    let report = s.gc(at_most(0), now);
    assert_eq!(left(), std::slice::from_ref(&latest));
    assert_eq!((report.kept.actions, report.kept.bytes), (1, 1000));
    restore(&s.store, &latest).unwrap();
    assert_eq!(read(&s.path("d")).len(), 1000);
}

#[test]
fn a_command_that_may_still_be_running_keeps_its_copies() {
    let s = Sandbox::new();
    s.write("waiting", &"x".repeat(1000));
    let running = s.save(&["waiting"]).id;
    s.rm_new("later", 10);
    let now = SystemTime::now();
    s.gc(at_most(0), now);
    assert!(s.store.ids().unwrap().contains(&running));
    s.gc(at_most(0), now + 2 * DAY);
    assert!(!s.store.ids().unwrap().contains(&running));
}

#[test]
fn leftovers_go_but_files_that_are_not_ours_stay() {
    let s = Sandbox::new();
    let dir = s.store.actions_dir().to_owned();
    let half = dir.join("20200101-000000-000000");
    let recent_half = dir.join(putback::clock::action_id(SystemTime::now()));
    for half in [&half, &recent_half] {
        fs::create_dir_all(half.join("data/0")).unwrap();
        // Saved copies can be read-only.
        fs::set_permissions(half.join("data/0"), Permissions::from_mode(0o500)).unwrap();
    }
    fs::create_dir(dir.join("my-notes")).unwrap();
    fs::write(dir.join("README"), "not an action").unwrap();
    symlink("/", dir.join("link")).unwrap();
    s.gc(Policy::default(), SystemTime::now());
    assert!(!half.exists() && !recent_half.exists());
    s.rm_new("f", 1);
    cleanup::purge(&s.store).unwrap().unwrap();
    assert!(s.store.ids().unwrap().is_empty());
    assert!(dir.join("my-notes").exists() && dir.join("README").exists());
    assert!(fs::symlink_metadata(dir.join("link")).is_ok());
}

#[test]
fn cleanup_does_not_touch_files_outside_the_store() {
    let s = Sandbox::new();
    s.write("precious", "safe");
    s.write("d/f", "x");
    symlink(s.path("precious"), s.path("d/link")).unwrap();
    symlink(&s.work, s.path("d/folder-link")).unwrap();
    s.save(&["d"]);
    cleanup::purge(&s.store).unwrap().unwrap();
    assert_eq!(read(&s.path("precious")), "safe");
    assert_eq!(read(&s.path("d/f")), "x");
}

#[test]
fn cleanup_waits_for_nobody_and_nobody_is_cleaned_up_while_busy() {
    let s = Sandbox::new();
    s.rm_new("f", 1);
    let busy = s.store.share().unwrap();
    assert!(cleanup::purge(&s.store).unwrap().is_none());
    let later = SystemTime::now() + 30 * DAY;
    assert!(
        cleanup::gc(&s.store, Policy::default(), later)
            .unwrap()
            .is_none()
    );
    assert_eq!(s.store.ids().unwrap().len(), 1);
    drop(busy);
    assert!(cleanup::purge(&s.store).unwrap().is_some());
}

/// Several terminals delete and undo while cleanup keeps removing all it may.
#[test]
fn constant_cleanup_never_breaks_a_running_save_or_restore() {
    let s = Sandbox::new();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..3)
            .map(|worker| {
                let s = &s;
                scope.spawn(move || {
                    for n in 0..60 {
                        let name = format!("{worker}/{n}");
                        let file = s.write(&name, &name);
                        let id = s.save(&[&name]).id;
                        fs::remove_file(&file).unwrap();
                        // Not finished, so cleanup must leave it alone.
                        let outcomes = restore(&s.store, &id).unwrap();
                        assert_eq!(outcomes, [Outcome::Restored(file.clone())]);
                        assert_eq!(read(&file), name);
                    }
                })
            })
            .collect();
        let cleaner = scope.spawn(|| {
            let mut ran = 0;
            while !stop.load(Ordering::Relaxed) {
                let done = cleanup::gc(&s.store, at_most(0), SystemTime::now()).unwrap();
                ran += usize::from(done.is_some());
            }
            ran
        });
        let results: Vec<_> = workers.into_iter().map(|w| w.join()).collect();
        stop.store(true, Ordering::Relaxed);
        assert!(cleaner.join().unwrap() > 0, "cleanup never got a turn");
        assert!(results.iter().all(Result::is_ok));
    });
}

#[test]
fn two_terminals_undoing_the_same_action_restore_it_once() {
    for _ in 0..50 {
        let s = Sandbox::new();
        let id = s.rm_new("f", 5);
        let results = thread::scope(|scope| {
            let both = [(); 2].map(|()| scope.spawn(|| restore(&s.store, &id)));
            both.map(|t| t.join().unwrap())
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(fs::read_dir(&s.work).unwrap().count(), 1);
        assert_eq!(read(&s.path("f")), "xxxxx");
    }
}

#[test]
fn automatic_cleanup_runs_hourly_or_after_something_big() {
    let s = Sandbox::new();
    let policy = Policy {
        big_action_bytes: 1000,
        ..at_most(0)
    };
    let now = SystemTime::now();
    let count = || s.store.ids().unwrap().len();
    let run = |id: &str, now| cleanup::automatic(&s.store, id, policy, now).unwrap();

    s.rm_new("a", 10);
    run(&s.rm_new("b", 10), now);
    assert_eq!(count(), 1, "the first time, it runs");
    let small = s.rm_new("c", 10);
    run(&small, now + Duration::from_secs(60));
    assert_eq!(count(), 2, "a minute later, it does not");
    run(&small, now + Duration::from_secs(3601));
    assert_eq!(count(), 1, "an hour later, it does");
    run(&s.rm_new("d", 1000), now + Duration::from_secs(3700));
    assert_eq!(count(), 1, "something big does not wait");
}
