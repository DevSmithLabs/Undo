# Contributing to Putback

Thanks for helping. Putback looks after people's files, so the bar for changes is high, but the process is simple.

## Ways to help without writing code

- **Tell us how you lost a file** to `rm`, `mv` or `cp`. Real stories decide what we build first. [Share yours](https://github.com/DevSmithLabs/putback/issues/new?template=lost-file-story.yml).
- **Test on a Mac.** We develop on Linux, and macOS support stays early until real Mac users have tried it. [Volunteer here](https://github.com/DevSmithLabs/putback/issues/new?template=macos-tester.yml).
- **Report a bug** with the [bug report form](https://github.com/DevSmithLabs/putback/issues/new?template=bug-report.yml). If Putback lost or overwrote a file, or someone else could read your saved copies, follow [SECURITY.md](SECURITY.md) instead.

## The rules every change must keep

These come from the [README](README.md#safety-rules), and every pull request is checked against them:

- **Newer work is never overwritten.** If a file has changed since, the old version goes beside it.
- **The user's command is never blocked or changed,** even if Putback fails. It still runs, with its own exit code.
- **Saved copies stay private** to the user's account.
- **No telemetry and no network calls** from the engine or the hooks.
- **No silent gaps.** If something can't be saved, the user is told before the command runs.
- **The README only claims what is built and tested.**

## Setting up

You need Linux or macOS, zsh, bash, and Rust 1.89 or newer ([rustup.rs](https://rustup.rs)). On Windows, use WSL.

```sh
git clone https://github.com/DevSmithLabs/putback
cd putback
cargo build
```

## Running the checks

CI runs all of these on Linux and macOS for every pull request. Run them before you push:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

zsh tests/shell/run.zsh       # the zsh hooks, with a fake engine
zsh tests/shell/e2e.zsh       # the real hook, engine and rm, mv, cp, then putback
HOOK_SHELL=bash zsh tests/shell/run.zsh   # the same two, for the bash hooks
HOOK_SHELL=bash zsh tests/shell/e2e.zsh
zsh tests/install/run.zsh     # the installer and uninstaller
```

The shell tests use temporary folders and a temporary `HOME`. They never touch your own files or saved copies.

## Where things are

| Path | What it is |
| :-- | :-- |
| `src/` | The engine, in Rust. [docs/architecture.md](docs/architecture.md) explains how it works. |
| `shell/putback.zsh` | The zsh hooks that wrap `rm`, `mv` and `cp` |
| `shell/putback.bash` | The same hooks for bash, 3.2 and newer |
| `tests/` | Engine tests (`*.rs`), shell tests (`shell/`) and installer tests (`install/`) |
| `install.sh`, `uninstall.sh` | The installer and uninstaller |
| `.github/workflows/` | CI, and the release workflow |
| `mannietech.md`, `genius-mu.md` | Who owns what, and the [shared agreement](mannietech.md#shared-agreement) between the hooks and the engine |

## Making a change

1. **For anything bigger than a small fix, open an issue first** so we can agree on the approach before you spend time on it.
2. **One branch and one small pull request per change.** Nobody pushes straight to `main`.
3. **Every bug fix comes with a test** that fails without the fix.
4. **Changing the shared agreement** (the commands the hooks call, or the `manifest.json` format) needs both maintainers to approve.
5. **Fill in the pull request template.** Say what you changed and how you tested it.

## Writing style

Code comments, messages and docs use plain words and short sentences. Say what a thing does and why, as you'd explain it to a colleague. Error messages tell the user what happened and what to do next.

## Code of conduct

Everyone who takes part agrees to our [code of conduct](CODE_OF_CONDUCT.md).

## License

By contributing, you agree that your work is released under the project's [MIT license](LICENSE).
