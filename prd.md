# PRD: [Name TBD] — one-command undo for shell, git and AI-agent changes

**Org:** DevSmithLabs · **Status:** Draft · **Last updated:** 2026-12-19

## 1. Problem

Developers lose work to destructive commands: `rm -rf` in the wrong directory, `mv`/`cp` overwriting a file, `git reset --hard` or `git clean` over uncommitted work, and AI coding agents running shell commands that delete or overwrite files git never tracked.

- **Who feels it:** developers on Linux/macOS terminals, especially those running AI coding agents
- **How often:** rare per person, but expensive when it happens
- **Current workarounds:** trash-style `rm` replacements, aliases, git stash, editor local history, backups. Each covers only part of the problem.

_Evidence to gather before building: 10+ developers who can describe a specific time this cost them work. Link relevant threads._

## 2. Existing alternatives (research before building)

| Tool                                | Approach                                                           | Likely gaps (verify!)                   |
| ----------------------------------- | ------------------------------------------------------------------ | --------------------------------------- |
| `undo` (edaywalid)                  | Shell hook plus `LD_PRELOAD` library journaling filesystem changes | Platform coverage, UX depth             |
| `oops`                              | Shell-hook daemon snapshotting before rm/mv/sed -i/git reset       | Interactive-shell only per its own docs |
| `mnm`, `cmdguard`                   | Wrapper commands/aliases with backup and undo                      | Need aliases, miss indirect calls       |
| `gomi`, `rip`, `rem`                | Trash-style `rm` replacements                                      | Deletion only                           |
| `gitundo`, `ugit`                   | Git-focused undo                                                   | Git-centric                             |
| `claude-oops`, `bashward`, `doover` | Snapshots for Claude Code sessions                                 | Tied to one agent                       |

**Candidate wedge (hypothesis, not a fact):** a single tool that treats shell commands, git operations and AI-agent actions as one **timeline** you can browse and roll back, works on macOS and Linux without root, and stores snapshots efficiently (deduplicated, so large folders don't explode disk usage).

**One-sentence difference:** **********\_\_**********
If you can't fill this in with something the tools above don't do, do not build this.

## 3. Target user

- **Primary:** developers who use AI coding agents or run risky terminal commands daily
- **Not for:** backup/disaster-recovery needs, servers, Windows (v1)

## 4. Goals and non-goals

**Goals (v0.1)**

- Reverse the last destructive shell command with one command
- Never lose data itself (correctness over features)
- Install and work in under a minute

**Non-goals**

- Replacing git or backups
- Undoing network, database or system-level changes
- Windows support
- GUI

## 5. Core features (MVP)

| #   | Feature                                                                       | Why essential                    |
| --- | ----------------------------------------------------------------------------- | -------------------------------- |
| 1   | Snapshot targets before `rm`, `mv`, `cp` overwrite via shell hook (zsh first) | Covers the most common accidents |
| 2   | `undo` restores the last action; `undo list` shows recent ones                | The core promise                 |
| 3   | Automatic cleanup by age and size cap                                         | Keeps disk use under control     |

**Later:** bash/fish, git operation coverage, AI-agent integration, timeline TUI, dedup storage, `undo redo`.

## 6. User experience

- Install: `curl -fsSL <url> | sh` (show the user what it changes before editing their shell config)
- First 30 seconds: install → delete a test folder → run `undo` → folder returns
- Commands: `undo`, `undo list`, `undo show <id>`, `undo gc`, `undo purge`

## 7. Technical approach

- **Language:** Rust or Go (single static binary); choose what you both know
- **Platforms at launch:** Linux and macOS
- **Storage:** `~/.local/share/<name>/`, snapshots plus a journal (SQLite or JSONL)
- **Key risks:**
  - Data loss bugs in the tool meant to prevent data loss (symlinks, permissions, huge directories, cross-filesystem moves, files changing mid-command)
  - Hooks missing commands from non-interactive shells, scripts and agents
  - Disk usage growth
  - Security of the snapshot directory (it holds copies of sensitive files; use strict permissions)

## 8. Success metrics (first 60 days)

- 20 developers outside our circle installed it
- 100 GitHub stars
- 5 issues or PRs from strangers
- 0 reports of the tool losing user data

## 9. Milestones

| Week | Deliverable                                                                           |
| ---- | ------------------------------------------------------------------------------------- |
| 1    | Repo under DevSmithLabs, license, competitor notes, snapshot store, zsh hook for `rm` |
| 2    | `mv`/`cp`, `undo list`, test suite attacking edge cases                               |
| 3    | Cleanup, install script, README with demo GIF, honest limitations section             |
| 4    | Public launch (Show HN, Reddit, X)                                                    |

## 10. Roles

- **Core logic and storage:** Maintainer 1
- **Shell hooks, packaging, docs and launch:** Maintainer 2
- **Disagreements:** discuss, then the person who owns that area decides; revisit at the weekly review

## 11. Kill criteria

- If by end of week 1 we can't state a difference from `undo` and `oops` that holds up, stop and pick another idea.
- If after launch we have fewer than 10 real users and no external feedback after 30 days, stop and move on.

## 12. Open questions

- Which wedge is real: macOS support, agent integration, timeline UX, or storage efficiency?
- Should v1 be a single binary with hooks, or an `LD_PRELOAD`-style approach like the competitors?
- Name (check GitHub, crates.io/npm, Homebrew)
