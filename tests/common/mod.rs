#![allow(dead_code, reason = "each test file uses a different part")]

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_putback");

/// The hook from the shared agreement, in plain `sh`.
const HOOK: &str = r#"
_protect() {
  program=$1; shift
  id=$("$PUTBACK_BIN" snap "$program" -- "$@" </dev/null)
  command "$program" "$@"
  code=$?
  [ -n "$id" ] && "$PUTBACK_BIN" finish "$id" "$code"
  return $code
}
rm() { _protect rm "$@"; }
mv() { _protect mv "$@"; }
cp() { _protect cp "$@"; }
putback() { "$PUTBACK_BIN" "$@"; }
"#;

/// A throwaway home folder, so no test can touch the real store.
pub struct Home(pub PathBuf);

impl Home {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("putback-cli-{}-{n}", std::process::id()));
        fs::create_dir_all(dir.join("work")).unwrap();
        Self(fs::canonicalize(dir).unwrap())
    }

    pub fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.work())
            .env("HOME", &self.0)
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("PUTBACK_BIN", BIN);
        command
    }

    pub fn run<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Output {
        self.command(BIN).args(args).output().unwrap()
    }

    /// Runs a script in which `rm`, `mv` and `cp` are protected.
    pub fn shell(&self, script: &str) -> Output {
        let script = format!("{HOOK}\n{script}");
        self.command("sh").args(["-c", &script]).output().unwrap()
    }

    pub fn actions(&self) -> usize {
        let items = fs::read_dir(self.0.join("data/putback/actions"));
        items.map_or(0, |all| all.flatten().filter(|i| i.path().is_dir()).count())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = putback::copy::remove_tree(&self.0);
    }
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
