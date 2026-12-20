#![allow(clippy::unwrap_used)]
//! Runs the real binary and the real `rm`, the way the shell hook does.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::Output;

use common::{Home, stderr, stdout};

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
         putback && cat thesis/1.md thesis/2.md",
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
         rm *.txt; putback
         F=a.txt; rm $F; putback
         cd sub && rm c; cd ..; putback
         rm -- -d; putback
         cat a.txt b.txt sub/c ./-d",
    );
    assert!(stdout(&out).ends_with("A\nB\nC\nD\n"), "{}", stdout(&out));
}

#[test]
fn undoing_again_goes_one_step_further_back() {
    let home = Home::new();
    let out = home.shell("echo A > a; echo B > b; rm a; rm b; putback; putback; cat a b; putback");
    let text = stdout(&out);
    assert!(text.contains("A\nB\n"), "{text}");
    // Both were saved and both are back, so there is nothing left.
    assert!(
        text.ends_with(
            "Nothing to undo. Everything saved is already back in place.\n\
             Run `putback list` to see what was saved.\n"
        ),
        "{text}"
    );
}

#[test]
fn newer_work_is_kept() {
    let home = Home::new();
    let out = home.shell("echo old > f; rm f; echo newer > f; putback; cat f; cat f.restored-*");
    assert!(stdout(&out).contains("kept your newer"));
    assert!(stdout(&out).ends_with("newer\nold\n"));
}

#[test]
fn answering_no_leaves_nothing_to_undo() {
    let home = Home::new();
    let out = home.shell("echo A > a; echo n | rm -i a; cat a; putback");
    let text = stdout(&out);
    assert!(
        text.starts_with("A\nNothing to undo. Putback hasn't saved anything yet.\n"),
        "{text}"
    );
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
    let out =
        home.shell("mkdir d; echo A > d/a; cd d; rm -rf ../d; putback; cat ../d/a ../work/d/a");
    assert!(stderr(&out).contains("cd \"$PWD\""), "{}", stderr(&out));
    assert_eq!(read(&home.work().join("d/a")), "A\n");
}

#[test]
fn names_cannot_send_codes_to_the_terminal() {
    let home = Home::new();
    let out = home.shell("f=$(printf 'x\\033[31mred'); echo A > \"$f\"; rm \"$f\"; putback");
    assert!(stdout(&out).contains("\\u{1b}[31mred"), "{}", stdout(&out));
    assert!(!out.stdout.contains(&0x1b));
}

#[test]
fn a_damaged_record_does_not_block_older_ones() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let actions = home.0.join("data/putback/actions");
    let bad = actions.join("29991231-000000-000000");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("manifest.json"), "{").unwrap();
    let out = home.shell("putback; cat a");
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
fn nothing_to_undo_says_why() {
    let home = Home::new();
    let first = stdout(&home.run(None::<&str>));
    assert_eq!(
        first,
        "Nothing to undo. Putback hasn't saved anything yet.\n\
         It protects rm, mv and cp typed in zsh. If you just installed it, open a new terminal.\n"
    );
    let later = stdout(&home.shell("echo A > a; rm a; putback >/dev/null; putback"));
    assert!(
        later.starts_with("Nothing to undo. Everything saved is already back in place.\n"),
        "{later}"
    );
    assert!(later.contains("putback list"), "{later}");
}

#[test]
fn errors_explain_what_to_do() {
    let home = Home::new();
    // A file where the save folder should be.
    fs::write(home.0.join("data"), "").unwrap();
    let out = home.run(["list"]);
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    assert!(text.contains("a file is in the way of"), "{text}");
    assert!(text.contains("Move that file somewhere else"), "{text}");
    assert!(!text.contains("os error"), "{text}");
}

#[test]
fn help_explains_the_basics() {
    let home = Home::new();
    let help = stdout(&home.run(["--help"]));
    for needed in [
        "Type `putback` on its own to undo your last rm, mv or cp.",
        "Examples:",
        "~/.local/share/putback",
        "kept for 7 days",
        "not a backup",
        "uninstall.sh",
    ] {
        assert!(help.contains(needed), "--help should mention {needed:?}");
    }
    for command in ["list", "show", "gc", "purge"] {
        let out = home.run([command, "--help"]);
        assert!(out.status.success(), "{command} --help");
        assert!(
            stdout(&out).lines().count() > 5,
            "{command} --help is too thin"
        );
    }
    assert!(stdout(&home.run(["gc", "--help"])).contains("always kept"));
    assert!(stdout(&home.run(["purge", "--help"])).contains("nothing can be put back"));
}

// ---- list and show

/// Saved action IDs, newest first.
fn ids(home: &Home) -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(home.0.join("data/putback/actions"))
        .unwrap()
        .flatten()
        .filter(|item| item.path().is_dir())
        .map(|item| item.file_name().into_string().unwrap())
        .collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids
}

/// The rows of the `list` table, without its header and notes.
fn rows(out: &Output) -> Vec<String> {
    let text = stdout(out);
    let rows = text
        .lines()
        .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()));
    rows.map(str::to_owned).collect()
}

#[test]
fn list_says_when_nothing_is_saved() {
    let home = Home::new();
    let out = home.run(["list"]);
    assert!(out.status.success());
    assert!(
        stdout(&out).starts_with("Nothing saved yet."),
        "{}",
        stdout(&out)
    );
    assert_eq!(stderr(&out), "");
}

#[test]
fn list_shows_actions_newest_first() {
    let home = Home::new();
    home.shell("echo A > a; rm a; echo B > b; echo C > c; mv b c; echo D > d; rm d; putback");
    let out = home.run(["list"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("ID "), "{text}");
    for column in ["WHEN", "COMMAND", "SAVED"] {
        assert!(text.lines().next().unwrap().contains(column), "{text}");
    }
    let ids = ids(&home);
    let rows = rows(&out);
    assert_eq!(rows.len(), 3, "{text}");
    for (row, id) in rows.iter().zip(&ids) {
        assert!(row.starts_with(id.as_str()), "{text}");
        assert!(row.contains("just now"), "{text}");
    }
    assert!(
        rows[0].contains("rm d") && rows[0].ends_with("(undone)"),
        "{text}"
    );
    assert!(
        rows[1].contains("mv b c") && rows[1].contains("2 items"),
        "{text}"
    );
    assert!(
        rows[2].contains("rm a") && rows[2].contains("1 item, 2 bytes"),
        "{text}"
    );
    assert!(text.contains("putback show <ID>"), "{text}");
}

#[test]
fn list_shows_the_newest_twenty_unless_asked_for_all() {
    let home = Home::new();
    home.shell("i=0; while [ $i -lt 22 ]; do echo x > f$i; rm f$i; i=$((i+1)); done");
    let short = home.run(["list"]);
    assert_eq!(rows(&short).len(), 20);
    assert!(
        stdout(&short).contains("2 older actions"),
        "{}",
        stdout(&short)
    );
    assert!(rows(&short)[0].contains("rm f21"), "newest first");
    let all = home.run(["list", "--all"]);
    assert_eq!(rows(&all).len(), 22);
    assert!(!stdout(&all).contains("older action"));
}

#[test]
fn show_explains_a_deleted_folder() {
    let home = Home::new();
    home.shell(
        "mkdir -p photos/2026 && echo 1 > photos/2026/a && echo 2 > photos/b; rm -rf photos",
    );
    let id = &ids(&home)[0];
    let out = home.run(["show", id]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with(&format!("Action   {id}\n")), "{text}");
    assert!(text.contains("\nCommand  rm -rf photos\n"), "{text}");
    let folder = format!("\nFolder   {}\n", home.work().display());
    assert!(text.contains(&folder), "{text}");
    assert!(text.contains("\nWhen     20"), "{text}");
    assert!(text.contains(" UTC (just now)\n"), "{text}");
    assert!(
        text.contains("rm finished normally. This can be undone"),
        "{text}"
    );
    assert!(
        text.contains("  deleted      photos/  (folder, 4 items, 4 bytes)\n"),
        "{text}"
    );
}

#[test]
fn show_explains_moves_and_overwrites() {
    let home = Home::new();
    home.shell("echo A > a; echo BB > b; mv a b");
    let out = home.run(["show", &ids(&home)[0]]);
    let text = stdout(&out);
    assert!(
        text.contains("  moved        a -> b  (file, only moved, so nothing was copied)\n"),
        "{text}"
    );
    assert!(
        text.contains("  overwritten  b  (file, 3 bytes)\n"),
        "{text}"
    );
}

#[test]
fn show_after_undo_says_where_things_went() {
    let home = Home::new();
    home.shell("echo old > f; rm f; echo newer > f; putback");
    let text = stdout(&home.run(["show", &ids(&home)[0]]));
    assert!(text.contains("\nStatus   undone\n"), "{text}");
    assert!(text.contains("restored to f.restored-"), "{text}");
}

#[test]
fn show_accepts_the_start_of_an_id() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let id = &ids(&home)[0];
    let out = home.run(["show", &id[..11]]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with(&format!("Action   {id}\n")));
}

#[test]
fn show_explains_unknown_and_unclear_ids() {
    let home = Home::new();
    home.shell("echo A > a; rm a; echo B > b; rm b");
    let cases = [
        ("nope", "no saved action matches \"nope\""),
        ("../../etc", "no saved action matches"),
        ("", "no saved action matches"),
        ("2", "\"2\" matches 2 actions"),
    ];
    for (id, says) in cases {
        let out = home.run(["show", id]);
        assert_eq!(out.status.code(), Some(1), "{id:?}");
        assert!(stderr(&out).contains(says), "{id:?}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{id:?} printed to stdout");
    }
}

#[test]
fn list_and_show_print_names_safely() {
    let home = Home::new();
    home.shell("f=$(printf 'x\\033[31mred'); echo A > \"$f\"; rm \"$f\"");
    for out in [home.run(["list"]), home.run(["show", &ids(&home)[0]])] {
        assert!(!out.stdout.contains(&0x1b), "{}", stdout(&out));
        assert!(stdout(&out).contains("\\u{1b}[31mred"), "{}", stdout(&out));
    }
}

#[test]
fn a_damaged_record_is_listed_not_fatal() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let bad = home.0.join("data/putback/actions/29991231-000000-000000");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("manifest.json"), "{").unwrap();
    let out = home.run(["list"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let rows = rows(&out);
    assert!(rows[0].starts_with("29991231-000000-000000  ?"), "{rows:?}");
    assert!(rows[0].contains("(damaged record)"), "{rows:?}");
    assert!(rows[1].contains("rm a"), "{rows:?}");
    let out = home.run(["show", "29991231"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("damaged"), "{}", stderr(&out));
}

/// As in `putback list | head -n 1`, when `head` has already gone.
#[test]
fn list_and_show_survive_a_reader_that_left() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    for args in [&["list"][..], &["show", "2"]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = home
            .command(common::BIN)
            .args(args)
            .stdout(writer)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(
            !stderr(&out).contains("panicked"),
            "{args:?}: {}",
            stderr(&out)
        );
    }
}

/// The slash makes `rm` follow the link and delete what is inside the folder.
#[test]
fn a_link_to_a_folder_typed_with_a_slash() {
    let home = Home::new();
    let setup = "mkdir real; echo precious > real/p.txt; ln -s real link";
    for typed in ["link/", "link//", "./link/"] {
        home.shell(setup);
        let out = home.shell(&format!(
            "rm -rf {typed}; putback; cat real/p.txt link/p.txt"
        ));
        let text = stdout(&out);
        assert!(text.ends_with("precious\nprecious\n"), "{typed}: {out:?}");
        home.shell("command rm -rf real link");
    }
    // Without the slash, only the link goes.
    home.shell(&format!("{setup}; rm -rf link; putback"));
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
    let out = home.shell("putback gc; putback; cat a");
    let text = stdout(&out);
    let expected = "Removed 0 saved actions (0 bytes). Kept 1 saved action (2 bytes).\n";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.ends_with("A\n"), "{text}");
}

#[test]
fn purge_never_removes_anything_without_a_yes() {
    let home = Home::new();
    home.shell("echo A > a; rm a");
    let out = home.shell("putback purge </dev/null");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("--yes"));
    // `yes` piped in is not a person confirming.
    assert_eq!(home.shell("yes | putback purge").status.code(), Some(1));
    assert!(stdout(&home.shell("putback; cat a")).ends_with("A\n"));

    home.shell("rm a");
    let out = home.shell("putback purge --yes; putback purge --yes; putback");
    let text = stdout(&out);
    assert!(text.starts_with("Removed 2 saved actions"), "{text}");
    assert!(
        text.contains("Nothing to remove.\nNothing to undo. Putback hasn't saved anything yet.\n"),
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
            .args(["-qec", &format!("'{}' purge", common::BIN), "/dev/null"])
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
        let out = stdout(&home.shell("putback"));
        assert_eq!(out.starts_with("Undid"), left, "{answer:?}: {text} {out}");
    }
}

#[test]
fn purging_while_rm_waits_is_reported_honestly() {
    let home = Home::new();
    let out = home.shell(
        "echo A > a
         id=$(\"$PUTBACK_BIN\" snap rm -- a); putback purge --yes
         command rm a; \"$PUTBACK_BIN\" finish \"$id\" 0; echo code $?",
    );
    assert!(stdout(&out).ends_with("code 0\n"));
    assert!(stderr(&out).contains("can't be undone"), "{}", stderr(&out));
}
