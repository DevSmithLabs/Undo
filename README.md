<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/putback-hero-light.svg">
  <img src="assets/putback-hero-dark.svg" alt="Putback: the word shatters when rm -rf is typed, then putback puts it back together" width="560">
</picture>

<h3>Deleted the wrong folder? Type <code>putback</code>.</h3>

<p>Putback brings back files lost to a bad <code>rm</code>, <code>mv</code> or <code>cp</code>. No root access, and nothing running in the background.</p>

<p>
<img height="26" alt="Built with Rust 1.89 or newer" src="https://img.shields.io/badge/Rust-1.89%2B-2F74FF?style=for-the-badge&labelColor=0d1b2e&logo=rust&logoColor=white">
<img height="26" alt="Shell: zsh" src="https://img.shields.io/badge/Shell-zsh-2F74FF?style=for-the-badge&labelColor=0d1b2e&logo=zsh&logoColor=white">
<img height="26" alt="Runs on Linux" src="https://img.shields.io/badge/Linux-2F74FF?style=for-the-badge&labelColor=0d1b2e&logo=linux&logoColor=white">
<img height="26" alt="macOS support is early and needs testers" src="https://img.shields.io/badge/macOS-early-2F74FF?style=for-the-badge&labelColor=0d1b2e&logo=apple&logoColor=white">
<a href="https://github.com/DevSmithLabs/putback/actions/workflows/ci.yml"><img height="26" alt="Test results on main" src="https://img.shields.io/github/actions/workflow/status/DevSmithLabs/putback/ci.yml?branch=main&style=for-the-badge&label=Tests&labelColor=0d1b2e&logo=githubactions&logoColor=white"></a>
<img height="26" alt="Status: early development" src="https://img.shields.io/badge/Status-early-475569?style=for-the-badge&labelColor=0d1b2e">
</p>

<table>
<tr>
<td align="center" width="170"><a href="#how-it-works"><b>How it works</b></a></td>
<td align="center" width="170"><a href="#safety-rules"><b>Safety rules</b></a></td>
<td align="center" width="170"><a href="#comparison"><b>Comparison</b></a></td>
<td align="center" width="170"><a href="#roadmap"><b>Roadmap</b></a></td>
<td align="center" width="170"><a href="docs/architecture.md"><b>Architecture</b></a></td>
</tr>
</table>

</div>

> [!IMPORTANT]
> **Putback is in early development, and there is nothing to install yet.** We are building it in Rust for Linux and macOS, starting with zsh. Follow the [roadmap](#roadmap), and keep using backups.

## Why

The terminal doesn't ask twice. Delete the wrong folder, or move a file over one you needed, and it's gone. Git only helps if you had committed it.

Putback is designed to save a copy just before the damage happens. You keep typing the commands you already know, and when one goes wrong, you type `putback`.

## How it works

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/putback-demo-light.svg">
  <img src="assets/putback-demo-dark.svg" width="100%" alt="Six photos are in a folder. When rm -rf photos is typed, Putback saves them to its private store first, and then they are deleted. Typing putback brings them all back.">
</picture>

1. **A small zsh hook** catches `rm`, `mv` and `cp`. It runs after zsh expands `*.txt` and `$VAR`, so it sees the real file names.
2. **The affected files are saved** to a private folder that only you can read. Where the disk supports instant clones, saving takes almost no time or space.
3. **Your command runs normally.** If saving fails, you get a warning and the command still runs.
4. **`putback` puts the files back.** Old copies are removed by age and total size.

For the details, see [how the engine works](docs/architecture.md).

## Planned commands

| Command | What it will do |
| :-- | :-- |
| `putback` | Reverse the last action |
| `putback list` | Show recent actions |
| `putback show <id>` | Show what an action changed |
| `putback gc` | Remove old saved copies |
| `putback purge` | Remove every saved copy |

## Safety rules

A tool that prevents data loss must never cause it. Every change to this project is held to these rules:

- **Newer work is never overwritten.** If a file has changed since, the old version is restored beside it.
- **Your command is never blocked or altered,** even if Putback fails.
- **Saved copies stay private,** readable only by your user account.
- **No telemetry and no network calls.**
- **No silent gaps.** If a file is too large to save, you are told before the command runs.

## Limits

Putback is a safety net, not a backup. By design, it won't catch:

- Files removed by scripts, `xargs`, `sudo rm` or `command rm`
- Changes made by graphical apps or scheduled jobs
- Disk failure, or anything older than the cleanup limits

Putback never deletes anything, so a copy that `cp` made under a new name stays.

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
- [x] Save and restore engine, with tests
- [x] zsh hook for `rm`
- [x] Support for `mv` and `cp`
- [x] `list`, `show`, `gc` and `purge`
- [ ] Installer and first release
- [ ] Later: bash, fish and destructive git commands

## Get involved

**Have you ever lost a file to `rm`, `mv` or `cp`?** [Tell us what happened](https://github.com/DevSmithLabs/putback/issues/new). Real stories decide what we build first.

**Do you use a Mac?** We develop on Linux and need early macOS testers. [Open an issue](https://github.com/DevSmithLabs/putback/issues/new) and say hello.

---

<div align="center">
<a href="https://github.com/DevSmithLabs"><img src="assets/logo.png" alt="DevSmithLabs logo: an anvil with a blue spark" width="64"></a><br>
<sub>Built by <a href="https://github.com/DevSmithLabs">DevSmithLabs</a>: <a href="https://github.com/mannietech15">mannietech15</a> and <a href="https://github.com/Genius-mu">Genius-mu</a></sub>
</div>
