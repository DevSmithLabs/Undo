# genius-mu: the experience

You own everything the user touches: the shell hooks, the installer, the messages, the docs and the automated testing. People decide whether to trust this tool based on your half.

Your teammate's role: [mannietech.md](mannietech.md)

## What we are building

A tool that brings files back after a bad `rm`, `mv` or `cp`. The user types `putback` and the files return. It should work on Linux and macOS, with no root access and nothing running in the background.

Read these first:

1. [docs/competition.md](docs/competition.md): what already exists and where we differ
2. [Shared agreement](mannietech.md#shared-agreement): how your hooks talk to the engine

## Now: 0.1.0 is released

[putback 0.1.0](https://github.com/DevSmithLabs/putback/releases/tag/v0.1.0) is out, built by the release workflow you wrote. It installs and works on Linux and macOS, as checked by that workflow and by hand on a clean Linux system.

Before we launch publicly:

1. **Use it every day.** Install it the way a user would, with the command in the README, and use it for about a week. Report anything odd as an issue.
2. **Find two Mac users** to install it and try it. Nobody has used it on a real Mac yet.
3. **Collect stories** from at least 5 developers about files they lost to `rm`, `mv` or `cp`.
4. **Then post the launch posts.** mannietech has drafts for Hacker News, Reddit and X.

## Your tasks

- [x] (a) README fixes
- [x] (a) CI on Linux and macOS, with real zsh tests
- [x] (b) zsh hook for `rm`
- [x] (c) zsh hooks for `mv` and `cp`
- [x] (d) `putback list` and `putback show <id>`, which read `manifest.json`
- [x] (d) `--help` text and clear error messages
- [x] (e) Installer and uninstaller
- [x] (e) MIT license, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, issue and PR templates
- [x] (e) Animated demo in the README
- [x] (e) First release, 0.1.0
- [ ] (e) Launch posts, after Mac testing and a week of daily use

## How the hook works

This is the shape to aim for, not tested code:

```zsh
rm() {
  local id code
  id=$(putback snap rm -- "$@" </dev/null)
  command rm "$@"
  code=$?
  [[ -n $id ]] && putback finish "$id" "$code"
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
