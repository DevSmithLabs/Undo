# genius-mu: the experience

You own everything the user touches: the shell hooks, the installer, the messages, the docs and the automated testing. People decide whether to trust this tool based on your half.

Your teammate's role: [mannietech.md](mannietech.md)

## What we are building

A tool that brings files back after a bad `rm`, `mv` or `cp`. The user types `undo` and the files return. It should work on Linux and macOS, with no root access and nothing running in the background.

Read these first:

1. [docs/competition.md](docs/competition.md): what already exists and where we differ
2. [Shared agreement](mannietech.md#shared-agreement): how your hooks talk to the engine

## Start here

None of these need the engine to be finished.

1. **Fix the README.** The title is invisible because GitHub hides `<name>`, the install command does not work, and it says `rm`, `mv` and `cp` are already covered. Mark them as planned.
2. **Set up CI.** Use GitHub Actions to build and test on Linux and macOS for every pull request. Neither of us has a Mac, so this is our only regular Mac testing. It needs the Rust skeleton from mannietech, which comes first.
3. **Write the `rm` hook for zsh.** Start with the most important test: if our tool is missing or crashes, `rm` still works normally.

## Your tasks

- [ ] (a) README fixes
- [ ] (a) CI on Linux and macOS, with real zsh tests
- [ ] (b) zsh hook for `rm`
- [ ] (c) zsh hooks for `mv` and `cp`
- [ ] (d) `undo list` and `undo show <id>`, which read `manifest.json`
- [ ] (d) `--help` text and clear error messages
- [ ] (e) Installer and uninstaller
- [ ] (e) MIT license, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, issue and PR templates
- [ ] (e) Demo GIF and launch posts

## How the hook works

This is the shape to aim for, not tested code:

```zsh
rm() {
  local id code
  id=$(<name> snap rm -- "$@" </dev/null)
  command rm "$@"
  code=$?
  [[ -n $id ]] && <name> finish "$id" "$code"
  return $code
}
```

It is a function because zsh expands `*.txt` and `$VAR` before calling it, so we receive the real file names. A competitor that reads the typed text misses those.

## Rules for your half

- Never block or change the user's command. If our tool fails, warn and carry on.
- The installer shows the exact line it will add to `~/.zshrc` and asks first. The uninstaller removes only that line.
- The README only claims what is built and tested. macOS stays "experimental" until real Mac users have tried it.
- Be open about what we can't catch: scripts, `xargs`, `sudo rm` and `command rm`.

## Cases your tests must cover

`rm *.txt`, `rm $VAR`, `cd folder && rm file`, file names with spaces or a leading dash, `rm -i` answered "no", Ctrl+C halfway, an existing `rm` alias, the tool missing, and the tool crashing.

## Working together

- One branch and one small pull request per task. Nobody pushes straight to `main`.
- mannietech approves your pull requests, and you approve theirs.
- When the engine is ready, try to make it lose a file.
- **Checkpoint after (b):** if we can't find two Mac users willing to test, we stop and rethink.
- Ask at least 5 developers whether they have lost files to `rm`, `mv` or `cp`, especially Mac users. Write down their stories.
