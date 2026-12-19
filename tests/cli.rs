#![allow(clippy::unwrap_used)]
//! Runs the real binary and the real `rm`, the way the shell hook does.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_undo");

/// The hook from the shared agreement, in plain `sh`.
const HOOK: &str = r#"
rm() {
  id=$("$UNDO_BIN" snap rm -- "$@" </dev/null)
  command rm "$@"
  code=$?
  [ -n "$id" ] && "$UNDO_BIN" finish "$id" "$code"
  return $code
}
undo() { "$UNDO_BIN" "$@"; }
"#;

/// A throwaway home folder, so no test can touch the real store.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("undo-cli-{}-{n}", std::process::id()));
        fs::create_dir_all(dir.join("work")).unwrap();
        Self(fs::canonicalize(dir).unwrap())
    }

    fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.work())
            .env("HOME", &self.0)
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("UNDO_BIN", BIN);
        command
    }

    fn run<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Output {
        self.command(BIN).args(args).output().unwrap()
    }

    /// Runs a script in which `rm` is protected.
    fn shell(&self, script: &str) -> Output {
        let script = format!("{HOOK}\n{script}");
        self.command("sh").args(["-c", &script]).output().unwrap()
    }

    fn actions(&self) -> usize {
        let items = fs::read_dir(self.0.join("data/undo/actions"));
        items.map_or(0, |all| all.flatten().filter(|i| i.path().is_dir()).count())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = undo::copy::remove_tree(&self.0);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

// ---- The real thing

#[test]
fn a_deleted_folder_comes_back() {
    let home = Home::new();
    let out = home.shell(
        "mkdir thesis && echo one > thesis/1.md && echo two > thesis/2.md
         rm -rf thesis
         [ -e thesis ] && echo 'rm did nothing'
         undo && cat thesis/1.md thesis/2.md",
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.starts_with("Undid: rm -rf thesis\n  restored "),
        "{text}"
    );
    assert!(text.ends_with("one\ntwo\n"), "{text}");
    assert_eq!(stderr(&out), "");
}

#[test]
fn wildcards_variables_and_cd_all_work() {
    let home = Home::new();
    let out = home.shell(
        "echo A > a.txt; echo B > b.txt; mkdir sub; echo C > sub/c; echo D > '-d'
         rm *.txt; undo
         F=a.txt; rm $F; undo
         cd sub && rm c; cd ..; undo
         rm -- -d; undo
         cat a.txt b.txt sub/c ./-d",
    );
    assert!(stdout(&out).ends_with("A\nB\nC\nD\n"), "{}", stdout(&out));
}

#[test]
fn undoing_again_goes_one_step_further_back() {
    let home = Home::new();
    let out = home.shell("echo A > a; echo B > b; rm a; rm b; undo; undo; cat a b; undo");
    let text = stdout(&out);
    assert!(text.contains("A\nB\n"), "{text}");
    assert!(text.ends_with("Nothing to undo.\n"), "{text}");
}

#[test]
fn newer_work_is_kept() {
    let home = Home::new();
    let out = home.shell("echo old > f; rm f; echo newer > f; undo; cat f; cat f.restored-*");
    assert!(stdout(&out).contains("kept your newer"));
    assert!(stdout(&out).ends_with("newer\nold\n"));
}

#[test]
fn answering_no_leaves_nothing_to_undo() {
    let home = Home::new();
    let out = home.shell("echo A > a; echo n | rm -i a; cat a; undo");
    assert_eq!(stdout(&out), "A\nNothing to undo.\n");
    assert_eq!(home.actions(), 0);
}

#[test]
fn rm_behaves_exactly_as_without_us() {
    let home = Home::new();
    fs::create_dir(home.work().join("folder")).unwrap();
    for args in ["missing", "folder", "-f missing", "--bogus", ""] {
        let ours = home.shell(&format!("rm {args}"));
        let plain = home
            .command("sh")
            .args(["-c", &format!("rm {args}")])
            .output()
            .unwrap();
        assert_eq!(ours.status.code(), plain.status.code(), "rm {args}");
        assert_eq!(stdout(&ours), stdout(&plain), "rm {args}");
        let tail = |o: &Output| stderr(o).rsplit("rm: ").next().unwrap().to_owned();
        assert_eq!(tail(&ours), tail(&plain), "rm {args}");
    }
    assert_eq!(home.actions(), 0);
}

#[test]
fn rm_still_works_when_we_cannot_save() {
    let home = Home::new();
    // A file where our folder should go.
    fs::write(home.0.join("data"), "").unwrap();
    let out = home.shell("echo A > a; rm a; echo \"code $?\"; [ -e a ] || echo gone");
    assert_eq!(stdout(&out), "code 0\ngone\n");
    assert!(
        stderr(&out).contains("nothing was saved"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn deleting_the_folder_you_are_in_can_be_undone() {
    let home = Home::new();
    let out = home.shell("mkdir d; echo A > d/a; cd d; rm -rf ../d; undo; cat ../d/a ../work/d/a");
    assert!(stderr(&out).contains("cd \"$PWD\""), "{}", stderr(&out));
    assert_eq!(read(&home.work().join("d/a")), "A\n");
}

#[test]
fn names_cannot_send_codes_to_the_terminal() {
    let home = Home::new();
    let out = home.shell("f=$(printf 'x\\033[31mred'); echo A > \"$f\"; rm \"$f\"; undo");
    assert!(stdout(&out).contains("\\u{1b}[31mred"), "{}", stdout(&out));
    assert!(!out.stdout.contains(&0x1b));
}

#[test]
fn a_damaged_record_does_not_block_older_ones() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let actions = home.0.join("data/undo/actions");
    let bad = actions.join("29991231-000000-000000");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("manifest.json"), "{").unwrap();
    let out = home.shell("undo; cat a");
    assert!(stderr(&out).contains("damaged"));
    assert!(stdout(&out).ends_with("A\n"));
}

// ---- What the hook relies on

#[test]
fn snap_prints_only_the_id() {
    let home = Home::new();
    fs::write(home.work().join("f"), "x").unwrap();
    let out = home.run(["snap", "rm", "--", "f"]);
    let id = stdout(&out);
    assert!(out.status.success());
    assert_eq!(id.lines().count(), 1);
    assert!(id.trim().bytes().all(|b| b.is_ascii_digit() || b == b'-'));
}

#[test]
fn snap_accepts_anything_the_user_might_type() {
    let not_utf8 = OsString::from_vec(b"caf\xe9.txt".to_vec());
    let cases: Vec<Vec<OsString>> = vec![
        vec![],
        vec!["-rf".into(), "folder".into()],
        vec!["--help".into()],
        vec!["--".into(), "-starts-with-dash".into()],
        vec!["two words.txt".into(), "line\nbreak".into(), "".into()],
        vec!["/".into(), "..".into(), ".".into()],
        vec![not_utf8],
    ];
    let home = Home::new();
    for typed in &cases {
        let mut args: Vec<OsString> = vec!["snap".into(), "rm".into(), "--".into()];
        args.extend(typed.iter().cloned());
        let out = home.run(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn help_lists_user_commands_and_hides_hook_commands() {
    let home = Home::new();
    let out = home.run(["--help"]);
    assert!(out.status.success());
    let help = stdout(&out);
    for command in ["list", "show", "gc", "purge"] {
        assert!(help.contains(&format!("\n  {command} ")), "{command}");
    }
    for hidden in ["snap", "finish"] {
        assert!(!help.contains(&format!("\n  {hidden} ")), "{hidden}");
    }
    assert!(stdout(&home.run(["--version"])).contains(env!("CARGO_PKG_VERSION")));
    assert_eq!(home.run(["explode"]).status.code(), Some(2));
}

#[test]
fn unfinished_commands_fail_and_say_so() {
    let home = Home::new();
    let cases: [&[&str]; 4] = [
        &["list"],
        &["show", "some-id"],
        &["snap", "mv", "--", "a", "b"],
        &["snap", "cp", "--", "a", "b"],
    ];
    for args in cases {
        let out = home.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(stderr(&out).contains("not built yet"), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} printed to stdout");
    }
}

/// The slash makes `rm` follow the link and delete what is inside the folder.
#[test]
fn a_link_to_a_folder_typed_with_a_slash() {
    let home = Home::new();
    let setup = "mkdir real; echo precious > real/p.txt; ln -s real link";
    for typed in ["link/", "link//", "./link/"] {
        home.shell(setup);
        let out = home.shell(&format!("rm -rf {typed}; undo; cat real/p.txt link/p.txt"));
        let text = stdout(&out);
        assert!(text.ends_with("precious\nprecious\n"), "{typed}: {out:?}");
        home.shell("command rm -rf real link");
    }
    // Without the slash, only the link goes.
    home.shell(&format!("{setup}; rm -rf link; undo"));
    assert!(home.work().join("link").is_symlink());
    assert_eq!(
        fs::read_to_string(home.work().join("link/p.txt")).unwrap(),
        "precious\n"
    );
}

// ---- Cleanup

#[test]
fn gc_keeps_recent_actions_and_says_so() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let out = home.shell("undo gc; undo; cat a");
    let text = stdout(&out);
    let expected = "Removed 0 saved actions (0 bytes). Kept 1 saved action (2 bytes).\n";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.ends_with("A\n"), "{text}");
}

#[test]
fn purge_never_removes_anything_without_a_yes() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let out = home.shell("undo purge </dev/null");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("--yes"));
    // `yes` piped in is not a person confirming.
    assert_eq!(home.shell("yes | undo purge").status.code(), Some(1));
    assert!(stdout(&home.shell("undo; cat a")).ends_with("A\n"));

    home.shell("rm a");
    let out = home.shell("undo purge --yes; undo purge --yes; undo");
    let text = stdout(&out);
    assert!(text.starts_with("Removed 2 saved actions"), "{text}");
    assert!(
        text.ends_with("Nothing to remove.\nNothing to undo.\n"),
        "{text}"
    );
}

/// `script` gives the command a real terminal. Its options differ on macOS.
#[cfg(target_os = "linux")]
#[test]
fn purge_asks_on_a_terminal() {
    use std::io::Write;
    for (answer, left) in [("n\n", true), ("\n", true), ("y\n", false)] {
        let home = Home::new();
        home.shell("echo A > a; rm a");
        let child = home
            .command("script")
            .args(["-qec", &format!("'{BIN}' purge"), "/dev/null"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn();
        let Ok(mut child) = child else {
            eprintln!("skipped: `script` is not installed");
            return;
        };
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(answer.as_bytes()).unwrap();
        let text = stdout(&child.wait_with_output().unwrap());
        drop(stdin);
        assert!(text.contains("[y/N]"), "{text}");
        let out = stdout(&home.shell("undo"));
        assert_eq!(out.starts_with("Undid"), left, "{answer:?}: {text} {out}");
    }
}

#[test]
fn purging_while_rm_waits_is_reported_honestly() {
    let home = Home::new();
    let out = home.shell(
        "echo A > a
         id=$(\"$UNDO_BIN\" snap rm -- a); undo purge --yes
         command rm a; \"$UNDO_BIN\" finish \"$id\" 0; echo code $?",
    );
    assert!(stdout(&out).ends_with("code 0\n"));
    assert!(stderr(&out).contains("can't be undone"), "{}", stderr(&out));
}
