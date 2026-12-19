# Competition notes

Last checked: 2026-12-19. Corrections are welcome, especially from the authors of these tools.

## Summary

Undo for the terminal already exists. `undo` (edaywalid) is good on Linux, and several tools cover AI-agent sessions. The space that looks least served is **commands a person types in a macOS terminal**, along with stricter guarantees about what a restore may overwrite.

## The tools

"Tested" means we ran it. Everything else comes from the project's own documentation.

| Tool | Stars | How it works | Platforms | Main gap | Checked by |
| --- | --- | --- | --- | --- | --- |
| [undo](https://github.com/edaywalid/undo) (edaywalid) | 400 | Shell hook plus an `LD_PRELOAD` library that journals file changes | Linux | No macOS: system protection blocks library injection into system binaries | Tested v0.3.0, read code |
| [oops](https://github.com/programmersd21/oops) | 20 | Shell hook sends the command text to a daemon, which copies files | Linux | Works from unexpanded text, so globs and variables are missed | Tested commit `3bd1b45`, read code |
| [shit](https://github.com/tenseleyFlow/shit) | 1 | Daemon plus privileged helper, deduplicated store | Linux, FreeBSD, partial macOS | No releases, source build only, needs elevated capabilities | Docs |
| [undo](https://github.com/treadiehq/undo) (treadiehq) | 6 | Records project changes over time, with agent attribution and a UI | macOS, Linux | Built around projects and agent runs | Docs |
| [gomi](https://github.com/babarot/gomi) | 585 | Trash-style `rm` replacement | Not checked | Deletion only | Repo description |
| [mnm](https://github.com/Targothh/mnm) | 2 | Wrapper command or aliases | Not stated | Needs a prefix or aliases | Docs |
| [gitundo](https://github.com/xrchris7/gitundo) | 1 | Snapshots to a hidden git ref | Anywhere git runs | Git repositories only | Docs |
| [claude-oops](https://github.com/muskhnv/claude-oops) | 7 | Project snapshots from Claude Code hooks | macOS, Linux, Windows | Claude Code only, needs a git repository | Docs |
| [bashward](https://github.com/wholovesalife/bashward) | 0 | Claude Code hook, APFS clones | macOS first, also Linux and Windows | Claude Code only | Docs |
| [doover](https://github.com/CaydenChik/doover) | Not checked | Snapshots and journal for agent shell actions | Not checked | Agent shell actions only | Crate description |

We did not review `cmdguard`: several unrelated projects share that name.

## What we tested

Both tools ran in Debian containers, in interactive zsh, with the same commands.

| Scenario | undo (edaywalid) | oops |
| --- | --- | --- |
| `rm file` | Restored | Restored (15 of 15 in a repeat run) |
| `rm *.txt` | Restored | **Not restored** |
| `rm $VAR` | Restored | **Not restored** |
| `cd sub && rm file` | Restored | **Not restored** |
| `mv a b` over an existing `b` | Both restored | **Old `b` lost** |
| `cp a b` over an existing `b` | Restored | **Not restored** |
| `rm -rf` on a folder containing a symlink | Restored | **Symlink lost**, files and modes restored |
| `rm` inside a script | Restored | Not restored (documented limit) |
| Undo twice, after two `rm`s | Both restored | **Only the newest restored** |
| Delete a hard-linked file, edit its other name, undo | **Wrong content restored** | Restored |
| File has newer content when you undo | **Replaced without a warning** after `cp` | **Replaced without a warning** after `rm` |
| `rm` a 300 MB file | Not restored: over the 256 MiB default cap, reported only at undo time | Not restored in one run, cause not investigated |

Notes:

- In `undo`, the newer content is swapped into its store, so `undo redo` should bring it back. In `oops`, the code overwrites it without keeping a copy.
- In `oops`, the first `rm` after the daemon started went unprotected in one run, because the daemon did not answer within the 200 ms default.
- `undo` added about 25 ms per command in our container. After a single 20,000-file `rm -rf`, every later command took about 270 ms. This was one run on one laptop, but it fits the open [lag report](https://github.com/edaywalid/undo/issues/16).
- `undo` also has an open report of [redo destroying a backup](https://github.com/edaywalid/undo/issues/12). We did not reproduce it.

## Where this project could differ

> Undo for the `rm`, `mv` and `cp` you type on macOS and Linux, with no root and no daemon, that never overwrites newer work.

This is a goal, not a description of working software.

A single timeline for shell, git and agents with deduplicated storage is **not** a clear difference. `shit` and treadiehq's `undo` already cover much of that ground.

Where the others are ahead: on Linux, edaywalid's `undo` also catches deletions made inside scripts and other programs. A shell-level tool cannot do that.
