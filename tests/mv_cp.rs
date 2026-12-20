#![allow(clippy::unwrap_used)]
//! Runs the real `mv` and `cp`, undoes them, and checks that every file that
//! existed before is back.

mod common;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File, FileTimes, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{Home, stderr, stdout};

/// Type and permissions, modified time, and contents. A folder's time changes
/// whenever something is put in it, so that is left out.
type Files = BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)>;

fn files(root: &Path) -> Files {
    let mut found = Files::new();
    let mut waiting = vec![root.to_owned()];
    while let Some(folder) = waiting.pop() {
        for item in fs::read_dir(folder).unwrap() {
            let path = item.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let (contents, time) = if meta.is_dir() {
                // Copying a folder into itself can nest until names are too
                // long to open. Nothing of ours is that deep.
                if path.components().count() < root.components().count() + 20 {
                    waiting.push(path.clone());
                }
                (Vec::new(), (0, 0))
            } else if meta.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                (target.into_os_string().into_encoded_bytes(), (0, 0))
            } else {
                (fs::read(&path).unwrap(), (meta.mtime(), meta.mtime_nsec()))
            };
            let name = path.strip_prefix(root).unwrap().to_owned();
            found.insert(name, (meta.mode(), time.0, time.1, contents));
        }
    }
    found
}

/// Runs `setup` unprotected, then `command` and `putback`, and checks that
/// everything is back. Returns what `putback` printed.
fn reversed(setup: &str, command: &str) -> String {
    let home = Home::new();
    let set_up = home.command("sh").args(["-c", setup]).output().unwrap();
    assert!(set_up.status.success(), "{}", stderr(&set_up));
    let before = files(&home.work());
    let ran = home.shell(command);
    assert!(ran.status.success(), "{command}: {}", stderr(&ran));
    let undone = home.shell("putback");
    assert_back(&home, &before, command);
    assert_eq!(stderr(&undone), "", "{command}");
    stdout(&undone)
}

fn assert_back(home: &Home, before: &Files, what: &str) {
    let after = files(&home.work());
    let leftover = |p: &&PathBuf| p.extension().is_some_and(|e| e == "tmp");
    assert_eq!(after.keys().find(leftover), None, "{what}");
    for (path, file) in before {
        assert_eq!(after.get(path), Some(file), "{what}: {}", path.display());
    }
}

fn cat(home: &Home, name: &str) -> String {
    fs::read_to_string(home.work().join(name)).unwrap()
}

// ---- mv

#[test]
fn mv_to_a_new_name() {
    let text = reversed("echo A > a", "mv a b");
    assert!(text.starts_with("Undid: mv a b\n  moved "), "{text}");
}

#[test]
fn mv_brings_back_what_it_replaced() {
    reversed("echo A > a; echo B > b", "mv a b");
    reversed("echo A > a; echo B > b; chmod 600 b", "mv -f a b");
    reversed("mkdir d; echo A > a; echo B > d/a", "mv a d");
    reversed("echo A > a; echo T > t; ln -s t b", "mv a b");
    reversed("echo A > a; ln a b", "mv a b 2>/dev/null; true");
}

#[test]
fn mv_of_folders_and_odd_names() {
    reversed("mkdir -p a/in; echo X > a/in/x; chmod 700 a/in", "mv a b");
    reversed("mkdir a d; echo X > a/x", "mv a/ d/");
    reversed(
        "echo A > 'sp ace'; echo N > \"new\nline\"; mkdir d",
        "mv * d 2>/dev/null; true",
    );
    reversed("echo A > -f; echo B > b", "mv -- -f b");
    reversed("ln -s nowhere a", "mv a b");
    // `a` must be moved back before there is a place for `a/x`.
    reversed("mkdir a d; echo X > a/x; echo Y > a/y", "mv a/x a d");
    reversed(
        "mkdir a d; echo X > a/x; echo Y > a/y",
        "mv a a/x d 2>/dev/null; true",
    );
    reversed(
        "mkdir a d; echo X > a/x; echo D > d/x",
        "mv a a/x d 2>/dev/null; true",
    );
    reversed(
        "mkdir -p a d/a; echo X > a/x; echo D > d/a/b",
        "mv a d/a/b a d 2>/dev/null; true",
    );
}

/// `cp` creates `d/x` on the way, and only then does `d/x/../b` lead anywhere.
#[cfg(target_os = "linux")]
#[test]
fn cp_with_parents_and_dots() {
    let setup = "mkdir x d; echo A > b; echo B > d/b";
    reversed(setup, "cp --parents x/../b d");
    reversed(setup, "cp --parents ./x/.././b d");
}

#[cfg(target_os = "linux")]
#[test]
fn mv_with_gnu_options() {
    reversed("mkdir d; echo A > a; echo B > d/a", "mv -t d a");
    reversed("mkdir a b; echo X > a/x", "mv -T a b");
    reversed("echo A > a; echo B > b; echo O > b~", "mv -b a b");
    reversed("echo A > a; echo B > b; echo O > b.old", "mv -S .old a b");
    reversed("mkdir a b b~; echo X > a/x; echo Y > b/y", "mv -bT a b");
    let same_name = "mkdir x y d; echo X > x/a; echo Y > y/a; echo D > d/a; echo 1 > d/a.~1~";
    reversed(same_name, "mv --backup=numbered x/a y/a d");
    reversed(same_name, "mv -b x/a d");
    reversed(same_name, "mv -b x/a y/a d 2>/dev/null; true");
    reversed("echo A > a; echo O > a~", "mv -b a a 2>/dev/null; true");
    reversed(same_name, "mv --backup=simple x/a d");
    reversed(same_name, "mv --backup=none x/a d");
    reversed(
        same_name,
        "VERSION_CONTROL=numbered; export VERSION_CONTROL; mv -b x/a y/a d",
    );
    reversed(same_name, "cp --backup=numbered x/a y/a d");
}

#[test]
fn mv_undo_keeps_edits_made_since() {
    let home = Home::new();
    home.shell("echo A > a; echo B > b; mv a b; echo more >> b; putback");
    assert_eq!(cat(&home, "a"), "A\nmore\n");
    assert_eq!(cat(&home, "b"), "B\n");
}

#[test]
fn mv_undo_never_overwrites_a_newer_file() {
    let home = Home::new();
    let out = home.shell("echo A > a; mv a b; echo new > a; putback; cat a.restored-*");
    assert_eq!(cat(&home, "a"), "new\n");
    assert!(stdout(&out).ends_with("\nA\n"), "{out:?}");
}

#[test]
fn a_moved_file_that_is_gone_does_not_block_older_actions() {
    let home = Home::new();
    let out = home.shell("echo X > x; rm x; echo A > a; mv a b; command rm b; putback; putback");
    assert!(stderr(&out).contains("it is no longer at"), "{out:?}");
    assert_eq!(cat(&home, "x"), "X\n");
}

#[test]
fn a_different_kind_of_file_is_not_moved_back() {
    let home = Home::new();
    let out = home.shell("echo A > a; mv a b; command rm b; mkdir b; putback");
    assert!(stderr(&out).contains("something else is at"), "{out:?}");
    assert!(home.work().join("b").is_dir());
    assert!(!home.work().join("a").exists());
}

// ---- cp

#[test]
fn cp_brings_back_what_it_replaced() {
    let text = reversed("echo A > a; echo B > b", "cp a b");
    assert!(text.starts_with("Undid: cp a b\n  restored "), "{text}");
    reversed("echo A > a; echo B > b; chmod 600 b", "cp -p a b");
    reversed("echo A > a; echo B > b; chmod 400 b", "cp -f a b");
    reversed("mkdir d; echo A > a; echo B > d/a", "cp a d");
    reversed("echo A > a; echo T > t; ln -s t b", "cp a b");
    reversed("mkdir d; echo A > a; echo T > t; ln -s ../t d/a", "cp a d/");
    reversed(
        "echo A > a; echo B > b; ln -s a l; ln -s b m",
        "cp -P l m 2>/dev/null; true",
    );
}

#[test]
fn cp_of_folders() {
    let setup = "mkdir -p s/in d/s/in; echo 1 > s/x; echo 2 > s/in/y; echo 3 > s/new
        echo old > d/s/x; echo old > d/s/in/y; echo mine > d/s/in/z";
    reversed(setup, "cp -r s d");
    reversed(setup, "cp -R s/. d/s");
    reversed(setup, "cp -R s/ d/s");
    reversed(setup, "cp -Rp s/in d/s");
    // Folders that contain themselves, twice over, through links.
    let setup = "mkdir s d; echo 1 > s/x; echo 2 > d/x
        ln -s . s/l; ln -s . d/l; ln -s . s/m; ln -s . d/m";
    reversed(setup, "cp -R s/. d 2>/dev/null; true");
    reversed(setup, "cp -RL s/. d 2>/dev/null; true");
}

#[test]
fn a_copy_under_a_new_name_is_left_alone() {
    let home = Home::new();
    let out = home.shell("echo A > a; cp a b; putback");
    assert!(stdout(&out).starts_with("Nothing to undo. Putback hasn't saved anything yet.\n"));
    assert_eq!(cat(&home, "b"), "A\n");
    assert_eq!(home.actions(), 0);
}

#[test]
fn cp_undo_never_overwrites_a_newer_file() {
    let home = Home::new();
    let out =
        home.shell("echo A > a; echo B > b; cp a b; echo edit >> b; putback; cat b.restored-*");
    assert_eq!(cat(&home, "b"), "A\nedit\n");
    assert!(stdout(&out).ends_with("\nB\n"), "{out:?}");
}

#[test]
fn what_cp_wrote_is_kept_in_the_store() {
    let home = Home::new();
    home.shell("echo only copy > a; echo B > b; cp a b; command rm a; putback");
    assert_eq!(cat(&home, "b"), "B\n");
    let kept = home.shell("cat ../data/putback/actions/*/data/replaced-*");
    assert_eq!(stdout(&kept), "only copy\n");
}

#[test]
fn same_size_and_time_is_still_noticed() {
    let same = "printf one > a; printf two > b; touch -t 202001010000 a b";
    reversed(same, "cp -p a b");
    reversed(same, "mv a b");
}

#[test]
fn overwriting_a_hard_linked_file_warns() {
    let home = Home::new();
    let out = home.shell("echo A > a; echo B > b; ln b c; cp a b; putback");
    assert!(stderr(&out).contains("other names (hard links)"), "{out:?}");
    assert_eq!(cat(&home, "b"), "B\n");
}

// ---- Both

#[test]
fn commands_that_change_nothing_leave_nothing() {
    let home = Home::new();
    home.shell("echo A > a; echo B > b; mkdir d full; echo F > full/f");
    let before = files(&home.work());
    for command in [
        "mv -n a b",
        "echo n | mv -i a b",
        "cp -n a b",
        "echo n | cp -i a b",
        "cp d b",
        "cp a a",
        "mv a a",
        "mv a",
        "mv missing b",
        "mv a b nowhere",
        "mv d d",
        "cp --bad-option a b",
        "mv",
    ] {
        home.shell(command);
        assert_eq!(home.actions(), 0, "{command}");
        assert_eq!(files(&home.work()), before, "{command}");
    }
}

#[test]
fn several_commands_undo_one_by_one() {
    let home = Home::new();
    home.shell("echo A > a; echo B > b; echo C > c");
    let before = files(&home.work());
    for chain in [
        "mv a b; mv b c; putback; putback",
        "cp a b; rm b; putback; putback",
        "mv a b; rm b; putback; putback",
        "cp a b; cp c b; mv b a; putback; putback; putback",
        "cp a b; putback; cp c b; putback",
    ] {
        home.shell(chain);
        assert_back(&home, &before, chain);
        assert_eq!(files(&home.work()).len(), before.len(), "{chain}");
    }
}

#[test]
fn an_interrupted_command_can_be_undone() {
    let home = Home::new();
    home.shell("echo A > a; echo B > b; echo C > c");
    // No `finish`, as after Ctrl+C.
    home.shell("putback snap mv -- a b; command mv a b; putback");
    assert_eq!(cat(&home, "a"), "A\n");
    assert_eq!(cat(&home, "b"), "B\n");
    let out = home.shell("putback snap cp -- a c; command cp a c; putback; cat c.restored-*");
    assert_eq!(cat(&home, "c"), "A\n");
    assert!(stdout(&out).ends_with("\nC\n"), "{out:?}");
}

/// `/dev/shm` is in memory, so always a different disk from the temp folder
/// unless that is in memory too.
#[cfg(target_os = "linux")]
#[test]
fn between_two_disks() {
    let home = Home::new();
    let far = PathBuf::from(format!("/dev/shm/putback-test-{}", std::process::id()));
    let device = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if device(Path::new("/dev/shm")) == device(&home.work()) {
        return;
    }
    fs::create_dir_all(&far).unwrap();
    // Removed at the end of the test, even if it fails.
    let far = Home(far);
    symlink(&far.0, home.work().join("far")).unwrap();
    home.shell("echo A > a; echo B > far/a; mkdir f; echo X > f/x");
    let before = files(&home.work());

    let out = home.shell("mv a far; putback");
    assert_eq!(cat(&home, "a"), "A\n");
    assert_eq!(cat(&home, "far/a"), "A\n");
    assert!(
        stdout(&out).contains("left the one on the other disk alone"),
        "{out:?}"
    );
    assert!(stdout(&out).contains("kept your newer"), "{out:?}");

    home.shell("mv f far; putback");
    assert_back(&home, &before, "mv f far");

    // The store is on the other disk, so the replaced file stays nearby.
    home.shell("echo B > far/a; cp a far; putback");
    assert_eq!(cat(&home, "far/a"), "B\n");
    let kept = home.shell("cat far/a.replaced-*");
    assert_eq!(stdout(&kept), "A\n");
}

// ---- Random commands

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % limit
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

const FILES: [&str; 12] = [
    "a", "b", "c", "d/a", "d/b", "d/e/a", "e/a", "e/c", "e/e/a", "e/d/b", "sp ace", "d/sp ace",
];
const PLACES: [&str; 14] = [
    "d",
    "e",
    "d/",
    "e/.",
    "d/e",
    "e/e",
    "empty",
    "new",
    "d/new",
    "link",
    "dirlink",
    "dirlink/a",
    "./a",
    "d/../b",
];

/// Every file has different contents but the same size, and often the same
/// time, so nothing but the contents can tell them apart.
fn build(root: &Path, random: &mut Random) {
    for folder in ["d/e", "e/e", "e/d", "empty"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    for (i, name) in FILES.iter().enumerate() {
        let path = root.join(name);
        fs::write(&path, format!("file {i:02}\n")).unwrap();
        let mode = [0o600, 0o644, 0o755][random.below(3)];
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        if random.below(3) > 0 {
            let times = FileTimes::new().set_modified(old);
            File::open(&path).unwrap().set_times(times).unwrap();
        }
    }
    symlink(random.pick(&["a", "d/a", "missing"]), root.join("link")).unwrap();
    symlink("d", root.join("dirlink")).unwrap();
}

fn random_command(random: &mut Random) -> String {
    let mv = random.below(2) == 0;
    let mut options: Vec<&str> = if mv {
        vec!["-f", "-n", "-v"]
    } else {
        vec!["-r", "-r", "-R", "-p", "-f", "-n", "-P", "-RL", "-a"]
    };
    if cfg!(target_os = "linux") {
        options.extend(["-b", "-T", "-u", "-bS.x", "--backup=simple", "--backup=t"]);
        if !mv {
            options.extend([
                "--parents",
                "-l",
                "-s",
                "-d",
                "--remove-destination",
                "--rec",
            ]);
        }
    }
    let mut line = String::from(if mv { "mv" } else { "cp" });
    for _ in 0..random.below(3) {
        let _ = write!(line, " {}", random.pick(&options));
    }
    let any = |random: &mut Random| {
        let names: &[&str] = if random.below(2) == 0 {
            &FILES
        } else {
            &PLACES
        };
        format!(" '{}'", random.pick(names))
    };
    let sources = [1, 1, 1, 2, 3][random.below(5)];
    let first = cfg!(target_os = "linux") && random.below(6) == 0;
    if first {
        let _ = write!(line, " -t{}", any(random).trim());
    }
    for _ in 0..sources {
        line += &any(random);
    }
    if !first {
        line += &any(random);
    }
    line
}

/// Set `PUTBACK_TEST_SEED` to try commands that nobody has tried before.
fn first_seed() -> u64 {
    std::env::var("PUTBACK_TEST_SEED").map_or(0, |s| s.parse().unwrap())
}

fn random_commands(seeds: std::ops::Range<u64>) {
    let mut changed = 0;
    let mut displaced = 0;
    for seed in seeds.map(|s| s + first_seed()) {
        let mut random = Random(seed);
        random.below(1);
        let home = Home::new();
        build(&home.work(), &mut random);
        let before = files(&home.work());
        let command = random_command(&mut random);
        let what = format!("seed {seed}: {command}");
        home.shell(&command);
        let recorded = home.actions();
        let lost = files(&home.work());
        let lost = before
            .iter()
            .any(|(path, file)| lost.get(path) != Some(file));
        // Exactly the commands that lost something are recorded.
        assert!(recorded == 1 || !lost, "{what}: not recorded");
        changed += usize::from(lost);
        let undone = home.shell("putback");
        let what = format!("{what}\n{}{}", stdout(&undone), stderr(&undone));
        // `mv x/a a/b folder` can make a name mean something else halfway:
        // after `x/a` became `folder/a`, so did `folder/a/b`. Then a file may
        // come back next to its place, but undo must say so.
        if what.contains(".restored-") {
            let after = files(&home.work());
            for file in before.values() {
                assert!(after.values().any(|f| f.3 == file.3), "{what}");
            }
            println!("{what}");
            displaced += 1;
            continue;
        }
        assert_back(&home, &before, &what);
    }
    assert!(displaced <= 1, "{displaced} files came back elsewhere");
    assert!(changed > 20, "only {changed} commands did anything");
}

#[test]
fn random_commands_1() {
    random_commands(0..200);
}

#[test]
fn random_commands_2() {
    random_commands(1000..1200);
}

#[test]
fn random_commands_3() {
    random_commands(2000..2200);
}

/// Several commands in a row. Copies made under new names stay behind and can
/// be in the way, so a file may come back under a name next to its own.
#[test]
fn random_chains_lose_no_contents() {
    for seed in (5000..5120).map(|s| s + first_seed()) {
        let mut random = Random(seed);
        random.below(1);
        let home = Home::new();
        build(&home.work(), &mut random);
        let before = files(&home.work());
        let mut lines = Vec::new();
        for _ in 0..4 {
            lines.push(match random.below(4) {
                0 => format!("rm -rf '{}'", random.pick(&FILES)),
                _ => random_command(&mut random),
            });
        }
        home.shell(&lines.join("\n"));
        home.shell(&vec!["putback"; lines.len()].join("\n"));
        // One undo may have to wait for another, with its files in the store.
        let after = files(&home.0);
        for (path, file) in &before {
            let found = after.values().any(|f| f.3 == file.3);
            assert!(
                found,
                "seed {seed}: {} lost by\n{}",
                path.display(),
                lines.join("\n")
            );
        }
    }
}
