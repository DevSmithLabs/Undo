# <name>

**Undo what your last shell command did to your files.**

`rm`, `mv` and `cp` snapshot what they're about to change. When you make a mistake, run `undo` and it comes back.

> ⚠️ **Status: early development.** Not ready for production use. Don't rely on it to protect irreplaceable data yet.

<!-- Add a 10–15 second demo GIF here: delete a folder → run `undo` → it's back -->

---

## Why

You've probably done this at least once: deleted the wrong folder, overwritten a file with `mv`, or let a script (or an AI coding agent) remove files that git never tracked. Normal `rm` has no undo. `<name>` adds one.

## Quick start

```bash
# Install (Linux / macOS)
curl -fsSL <install-url> | sh

# Enable the shell hook (zsh)
echo 'eval "$(<name> init zsh)"' >> ~/.zshrc && exec zsh
```

Then use your shell as normal:

```bash
rm -rf my-project/     # oops
undo                   # restored
```

## Commands

| Command          | What it does                |
| ---------------- | --------------------------- |
| `undo`           | Reverse the last action     |
| `undo list`      | Show recent actions         |
| `undo show <id>` | Show what an action changed |
| `undo gc`        | Delete old snapshots        |
| `undo purge`     | Delete all snapshots        |

## What it covers

- ✅ `rm`, `mv`, `cp` overwrite (zsh, interactive shell)
- 🚧 bash and fish
- 🚧 `git reset --hard`, `git clean`
- 🚧 AI coding agent sessions

## How it works

1. A shell hook runs before risky commands.
2. It copies the files the command will touch into a snapshot store (`~/.local/share/<name>/`).
3. It records the action in a journal.
4. `undo` reads the journal and restores the files.

Old snapshots are cleaned up automatically by age and size.

## Limitations (please read)

- Only commands run through your **interactive shell** are captured. Cron jobs, scripts without the hook, GUI apps and some agent tools are not.
- It's not a backup. It protects against recent accidents, not disk failure or long-term
