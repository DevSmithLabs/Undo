<div align="center">

<img src="assets/undo-logo.svg" alt="Undo logo" width="132">

# Undo

**Bring back files lost to a bad `rm`, `mv` or `cp`.**

One command. No root. Nothing running in the background.

![Status: early development](https://img.shields.io/badge/status-early_development-FF6A0A?style=flat-square&labelColor=05080D)
![Target platforms: Linux and macOS](https://img.shields.io/badge/targets-Linux_%7C_macOS-FFB31A?style=flat-square&labelColor=05080D)
![Language: Rust](https://img.shields.io/badge/built_with-Rust-FF6A0A?style=flat-square&labelColor=05080D)

[Why](#why) · [How it works](#how-it-works) · [Safety](#safety-rules) · [Limits](#limits) · [Comparison](#comparison) · [Roadmap](#roadmap)

</div>

---

> [!IMPORTANT]
> **There is nothing to install yet.** This page describes the tool we are building. Follow the [roadmap](#roadmap) for progress, and keep using backups.

```console
$ rm -rf thesis/
$ undo
Restored thesis/ (42 files)
```

<sub>Planned behavior. A real recording will replace this example when the first version works.</sub>

## Why

The terminal doesn't ask twice. Delete the wrong folder, or move a file over one you needed, and it's gone. Git only helps if you had committed it.

Undo is designed to save a copy just before the damage happens. You keep typing the commands you already know, and when one goes wrong, you type `undo`.

## How it works

```mermaid
flowchart LR
    A["You type<br/>rm, mv or cp"] --> B["Undo saves<br/>the affected files"]
    B --> C["Your command<br/>runs as normal"]
    C -. "made a mistake?" .-> D["undo"]
    D --> E["Files return"]
```

1. **A small zsh hook** catches `rm`, `mv` and `cp`. It runs after zsh expands `*.txt` and `$VAR`, so it sees the real file names.
2. **The affected files are saved** to a private folder that only you can read. Where the disk supports instant clones, saving takes almost no time or space.
3. **Your command runs normally.** If saving fails, you get a warning and the command still runs.
4. **`undo` puts the files back.** Old copies are removed by age and total size.

## Planned commands

| Command | What it will do |
| :-- | :-- |
| `undo` | Reverse the last action |
| `undo list` | Show recent actions |
| `undo show <id>` | Show what an action changed |
| `undo gc` | Remove old saved copies |
| `undo purge` | Remove every saved copy |

## Safety rules

A tool that prevents data loss must never cause it. Every change to this project is held to these rules:

- **Newer work is never overwritten.** If a file has changed since, the old version is restored beside it.
- **Your command is never blocked or altered,** even if Undo fails.
- **Saved copies stay private,** readable only by your user account.
- **No telemetry and no network calls.**
- **No silent gaps.** If a file is too large to save, you are told before the command runs.

## Limits

Undo is a safety net, not a backup. By design, it won't catch:

- Files removed by scripts, `xargs`, `sudo rm` or `command rm`
- Changes made by graphical apps or scheduled jobs
- Disk failure, or anything older than the cleanup limits

Deleted files will keep using disk space until their saved copies are cleaned up. The first version supports zsh only.

## Comparison

Other tools already do parts of this well. Pick the one that fits you:

| If you want to | Look at |
| :-- | :-- |
| Undo on Linux today, including deletions inside scripts | [edaywalid/undo](https://github.com/edaywalid/undo) |
| Replace `rm` with a trash can | [gomi](https://github.com/babarot/gomi) |
| Protect work inside git repositories | [gitundo](https://github.com/xrchris7/gitundo) |
| Undo `rm`, `mv` and `cp` on both Linux and macOS, without root or a daemon | This project, once it's ready |

We tested two of the closest alternatives. The results, including where they beat our design, are in the [competition notes](docs/competition.md).

## Roadmap

- [x] Research existing tools
- [ ] Save and restore engine, with tests
- [ ] zsh hook for `rm`
- [ ] Support for `mv` and `cp`
- [ ] `list`, `show`, `gc` and `purge`
- [ ] Installer and first release
- [ ] Later: bash, fish and destructive git commands

## Get involved

**Have you ever lost a file to `rm`, `mv` or `cp`?** [Tell us what happened](https://github.com/DevSmithLabs/Undo/issues/new). Real stories decide what we build first.

**Do you use a Mac?** We develop on Linux and need early macOS testers. [Open an issue](https://github.com/DevSmithLabs/Undo/issues/new) and say hello.

---

<div align="center">
<a href="https://github.com/DevSmithLabs"><img src="assets/logo.png" alt="DevSmithLabs logo" width="72"></a><br>
<sub>Built by <a href="https://github.com/DevSmithLabs">DevSmithLabs</a>: <a href="https://github.com/mannietech15">mannietech15</a> and <a href="https://github.com/Genius-mu">Genius-mu</a></sub>
</div>
