//! Runs the real binary, the same way a user or the shell hook would.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::process::{Command, Output};

fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_undo"))
        .args(args)
        .output()
        .expect("the binary should start")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn help_lists_user_commands_and_hides_hook_commands() {
    let output = run(["--help"]);
    assert!(output.status.success());
    let help = stdout(&output);
    for command in ["list", "show", "gc", "purge"] {
        assert!(
            help.contains(&format!("\n  {command} ")),
            "{command} missing:\n{help}"
        );
    }
    for hidden in ["snap", "finish"] {
        assert!(
            !help.contains(&format!("\n  {hidden} ")),
            "{hidden} visible:\n{help}"
        );
    }
}

#[test]
fn version_is_printed() {
    let output = run(["--version"]);
    assert!(output.status.success());
    assert!(stdout(&output).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn unknown_command_is_a_usage_error() {
    assert_eq!(run(["explode"]).status.code(), Some(2));
}

#[test]
fn unfinished_commands_fail_and_say_so() {
    let cases: [&[&str]; 7] = [
        &[],
        &["list"],
        &["show", "some-id"],
        &["gc"],
        &["purge"],
        &["snap", "rm", "--", "file"],
        &["finish", "some-id", "0"],
    ];
    for args in cases {
        let output = run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(stderr(&output).contains("not built yet"), "{args:?}");
        // The hook treats anything on stdout as an action ID.
        assert!(output.stdout.is_empty(), "{args:?} printed to stdout");
    }
}

/// Exit code 2 would mean our own parser choked on the user's arguments.
#[test]
fn snap_accepts_anything_the_user_might_type() {
    let not_utf8 = OsString::from_vec(b"caf\xe9.txt".to_vec());
    let cases: Vec<Vec<OsString>> = vec![
        vec![],
        vec!["-rf".into(), "folder".into()],
        vec!["--help".into()],
        vec!["--".into(), "-starts-with-dash".into()],
        vec!["two words.txt".into(), "line\nbreak".into(), "".into()],
        vec![not_utf8],
    ];
    for program in ["rm", "mv", "cp"] {
        for typed in &cases {
            let mut args: Vec<OsString> = vec!["snap".into(), program.into(), "--".into()];
            args.extend(typed.iter().cloned());
            let output = run(&args);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{args:?}: {}",
                stderr(&output)
            );
        }
    }
}

#[test]
fn finish_accepts_codes_from_interrupted_commands() {
    // 130 is what a shell reports after Ctrl+C.
    assert_eq!(run(["finish", "some-id", "130"]).status.code(), Some(1));
}
