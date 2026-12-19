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
use std::time::Duration;

use undo::copy::{Limits, remove_tree};
use undo::error::Error;
use undo::manifest::{Change, Manifest, State};
use undo::restore::{Outcome, restore};
use undo::snapshot::{Request, save};
use undo::store::Store;

const LIMITS: Limits = Limits {
    max_copy_bytes: 64 << 20,
    min_free_bytes: 0,
};

/// A private work folder and store, removed when the test ends.
struct Sandbox {
    root: PathBuf,
    work: PathBuf,
    store: Store,
}

impl Sandbox {
    fn new() -> Self {
        Self::at(&std::env::temp_dir())
    }

    fn at(base: &Path) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = base.join(format!("undo-test-{}-{n}", std::process::id()));
        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        let store = Store::open(&root.join("store")).unwrap();
        // macOS temp folders sit behind a symlink; compare real paths.
        let work = fs::canonicalize(work).unwrap();
        Self { root, work, store }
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
        };
        save(&self.store, &request, limits).unwrap()
    }

    fn save(&self, targets: &[&str]) -> Manifest {
        let targets: Vec<&OsStr> = targets.iter().map(OsStr::new).collect();
        self.try_save(&targets, LIMITS).expect("something to save")
    }

    /// Saves one item, deletes it as `rm -rf` would, and restores it.
    fn round_trip(&self, name: impl AsRef<OsStr>) {
        let name = name.as_ref();
        let before = describe(&self.path(name));
        let action = self.try_save(&[name], LIMITS).expect("something to save");
        remove_tree(&self.path(name)).unwrap();
        let outcomes = restore(&self.store, &action.id).unwrap();
        assert_eq!(outcomes, [Outcome::Restored(self.path(name))]);
        assert_eq!(describe(&self.path(name)), before);
        self.assert_no_leftovers();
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
    let s = Sandbox::new();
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
    let s = Sandbox::new();
    let tool = s.write("tool", "#!/bin/sh\n");
    fs::set_permissions(&tool, Permissions::from_mode(0o4755)).unwrap();
    s.round_trip("tool");
    fs::create_dir(s.path("shared")).unwrap();
    fs::set_permissions(s.path("shared"), Permissions::from_mode(0o1777)).unwrap();
    s.round_trip("shared");
}

#[test]
fn folder_with_everything_in_it_comes_back() {
    let s = Sandbox::new();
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
    let s = Sandbox::new();
    s.write("real/precious.txt", "still here");
    symlink("real", s.path("link")).unwrap();
    s.round_trip("link");
    assert_eq!(read(&s.path("real/precious.txt")), "still here");
}

#[test]
fn unusual_names_come_back() {
    let s = Sandbox::new();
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
    let s = Sandbox::new();
    let name = OsString::from_vec(b"caf\xe9.txt".to_vec());
    s.write(&name, "latin-1");
    s.round_trip(&name);
}

#[test]
fn hard_links_inside_a_folder_stay_linked() {
    let s = Sandbox::new();
    s.write("d/one", "shared");
    fs::hard_link(s.path("d/one"), s.path("d/two")).unwrap();
    s.round_trip("d");
    let inode = |name| fs::metadata(s.path(name)).unwrap().ino();
    assert_eq!(inode("d/one"), inode("d/two"));
}

/// `undo` by edaywalid fails this one: it restores "changed".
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
    let s = Sandbox::new();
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
    let s = Sandbox::new();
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
        let outcomes = restore(&s.store, &action.id).unwrap();
        assert!(matches!(outcomes[0], Outcome::NeverSaved { .. }));
        assert!(matches!(outcomes[1], Outcome::Restored(_)));
    }
}

#[test]
fn a_nearly_full_disk_is_refused() {
    let s = Sandbox::new();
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
    let s = Sandbox::new();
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
    action.entries[0].change = Change::Overwritten;
    s.store.write(&action).unwrap();
    let outcomes = restore(&s.store, &action.id).unwrap();
    assert!(matches!(outcomes[0], Outcome::Failed { .. }));
    assert_eq!(read(&file), "current");
}

#[test]
fn a_file_changing_while_saved_is_kept_with_a_warning_or_intact() {
    let s = Sandbox::new();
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
    let Some(root) = std::env::var_os("UNDO_TEST_ROOT").map(PathBuf::from) else {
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
            .env("UNDO_TEST_ROOT", &s.root)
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
/// `UNDO_TEST_SMALL_DISK=/mnt/tiny cargo test -- --ignored really_full`
#[test]
#[ignore = "needs UNDO_TEST_SMALL_DISK"]
fn a_really_full_disk_fails_cleanly() {
    let disk = std::env::var_os("UNDO_TEST_SMALL_DISK").expect("UNDO_TEST_SMALL_DISK");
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
