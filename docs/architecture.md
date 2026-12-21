# How the engine works

This is for anyone who wants to change the Rust code or check that it is safe. The exact commands and file format are in the [shared agreement](../mannietech.md#shared-agreement).

## The idea

Putback has no background program. A zsh or bash function wraps `rm`, `mv` and `cp`, and calls the engine just before and just after the real command.

```mermaid
sequenceDiagram
    participant Hook as shell hook
    participant Engine
    participant Store as Private store
    Hook->>Engine: snap rm -- notes
    Engine->>Store: save the files, then the record
    Engine-->>Hook: action ID
    Hook->>Hook: run the real rm
    Hook->>Engine: finish ID, exit code
    Engine->>Store: keep only what was really lost
    Note over Hook,Store: later, the user types putback
    Engine->>Store: read the latest action
    Engine->>Engine: put the files back
```

An **action** is one command we saved files for. It is a folder with a record, `manifest.json`, and the saved copies. Each file or folder in the record is an **entry**.

## The promises

Every change must keep these true:

1. **Putback never overwrites or deletes the user's files.** If something is in the way, the old file goes beside it.
2. **A half-finished save never looks complete.** The record is written last, and a folder without one is ignored.
3. **The user is told before the command runs** if something could not be saved.
4. **The real command always runs,** even if the engine fails. The hook takes care of this one.

## Where things are

| File | Job |
| --- | --- |
| `main.rs`, `cli.rs` | Read the command line |
| `commands.rs` | Run each command and print messages |
| `args.rs` | Work out what `rm` will delete |
| `plan.rs` | Work out what `mv` and `cp` will move or overwrite |
| `snapshot.rs` | Save those files and create the action |
| `copy.rs` | Link, clone or copy a file or folder |
| `settle.rs` | After the command, work out what it really did |
| `restore.rs` | Put everything back |
| `cleanup.rs` | Remove old actions |
| `store.rs` | The private folder: IDs, records and locks |
| `manifest.rs` | The format of the record |
| `clock.rs`, `error.rs` | Times and IDs, and error messages |

## 1. Before the command: save

The engine reads the arguments the way `rm`, `mv` or `cp` would. When it is unsure, it names too many files rather than too few. An extra copy is dropped later, but a file we did not save is gone.

Each file is saved in the cheapest way that is safe:

| Method | Cost | When |
| --- | --- | --- |
| Hard link | Instant, no extra space | `rm`, and `mv` on one disk, if the file has no other names |
| Clone | Instant, shares space until a file changes | Where the disk supports it, such as APFS or Btrfs |
| Copy | Time and space | Everything else, up to 1 GiB per action, leaving 512 MiB free |

**Why `cp` never uses hard links:** a hard link is a second name for the same data. `rm` only removes a name, so our link keeps the data alive. `cp` writes into the existing data, so a linked copy would change too.

`mv` does not need a copy of the file it moves. The engine only notes where it was, and saves whatever it replaces.

## 2. After the command: settle

What the user typed is not always what happened. They may answer "no" to `rm -i`, press Ctrl+C, or lack permission. So `finish` compares the disk with the saved copies:

- **Deleted:** is it still there? If only part of a folder is gone, each missing piece gets its own entry.
- **Overwritten:** did the file change? This uses `ctime`, a time the system sets on every change and programs cannot fake. If the file was changed within the last two seconds or so before saving, the contents are compared as well.
- **Moved:** where is it now? The engine looks for the file's **inode**, the number the disk gives it, which stays the same when the file moves. An earlier version predicted the new name instead, and got it wrong when several files shared one.

Copies of files that were not lost are removed. If nothing was lost, so is the whole action.

If `finish` never ran, `putback` does this check itself.

## 3. Undo: restore

Moved files go back first, because they may be sitting where a replaced file belongs.

A deleted file is put back in two steps:

1. Link or copy it to a temporary name in the folder where it belongs.
2. Rename it to its real name, using a rename that fails if something is already there.

If that name is taken, the file becomes `name.restored-<id>`. Checking first and then renaming would leave a gap in which another program could create the file, so the system does both at once.

An overwritten file needs more care, because the new version is in its place:

1. Check that the file there is still exactly what the command left. If not, the user has edited it, so the old version goes beside it.
2. Swap the two files in one step, so there is always a complete file under that name.
3. Check again, in case a program wrote to it at the last moment. If so, swap back.
4. Move the replaced version into the store. If it is on another disk, leave it beside the file as `name.replaced-<id>`.

If one entry fails, the action stays open, and running `putback` again retries only that entry.

## Cleanup

`finish` starts a cleanup at most once an hour, or straight after an action of 256 MiB or more. `putback gc` does the same on request.

- Actions older than 7 days are removed.
- If the rest is over 5 GiB, actions that were already undone go first, then the oldest.
- The size rule never removes the latest action that can be undone, or one from the last day whose command may still be running.

## Several terminals at once

- Saving, finishing and undoing share a lock on the store. Cleanup needs it alone, and gives up at once if it is busy.
- Each action has its own lock, so two terminals cannot undo the same one.
- If the engine is killed, the system releases its locks.

## What it does not protect against

- **Commands the hook never sees,** such as those in scripts, `xargs` or `sudo rm`.
- **Power cuts.** Records are not forced to disk, because every `rm` would have to wait for that. A damaged record is noticed and skipped.
- **Some file details.** Contents, permissions, modified times and symlinks come back. If the file had to be copied, its owner, ACLs and extended attributes may not.
- **`mv` and `cp` special cases,** listed in the [shared agreement](../mannietech.md#what-mv-and-cp-undo-does-not-do).

## Tests

| File | What it does |
| --- | --- |
| `tests/engine.rs` | Tries to make the engine lose data: full disk, being killed, files changing while saved |
| `tests/cli.rs` | Runs the real program with the real `rm` |
| `tests/mv_cp.rs` | Runs hundreds of random `mv` and `cp` commands, undoes them, and compares every file |
| `tests/shell/` | Tests the zsh and bash hooks |

The random tests use the same commands every time, so a failure can be repeated. To try new ones, pick any number:

```sh
PUTBACK_TEST_SEED=12345 cargo test --test mv_cp
```

Do this after changing `plan.rs`, `settle.rs` or `restore.rs`. It has found most of the bugs in `mv` and `cp`.
