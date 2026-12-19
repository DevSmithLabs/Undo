# mannietech: the engine

You own saving files and bringing them back. If this part is wrong, people lose data, so correctness comes before speed and features.

Your teammate's role: [genius-mu.md](genius-mu.md)

## Start here

1. **Project skeleton.** Create the Rust project with `--help` working, and merge it first. CI needs something to build.
2. **Snapshot store.** Save a file or folder into a private folder for that action.
3. **Restore.** Put it back exactly as it was.
4. **Tests that try to break it.** See the list below.

## Your tasks

- [x] (a) Rust project skeleton
- [x] (a) Snapshot store, `manifest.json` and restore, with tests
- [x] (b) `snap rm`, `finish` and `undo`
- [x] (c) `snap mv` and `snap cp`, including files they overwrite
- [x] (d) `undo gc` (7 days by default, plus a total size cap) and `undo purge`
- [x] (e) `docs/architecture.md`

## Rules for the engine

- Never overwrite newer work. If the path has changed, restore beside it as `file.restored-<id>`.
- Use a copy-on-write clone where the disk supports it, otherwise a size-capped copy.
- Use a hard link only for `rm` and `mv`, never for `cp`, which would write into the saved copy too. And only if the file has no other names. If the file still exists afterwards, `finish` must drop the link.
- The snapshot folder is readable only by its owner (`0700`).
- No network calls and no telemetry.

## Cases your tests must cover

Symlinks, permissions, hard links, empty folders, unusual file names, huge files, a full disk, moves between disks, a path recreated before undo, a file changing during the snapshot, and the tool being killed halfway.

## Shared agreement

Both halves depend on this section. Change it only in a pull request you both approve. `<name>` stands for the tool's name until we choose one.

### How the hook calls the engine

| Step | Command | What it does |
| --- | --- | --- |
| 1. Before | `<name> snap rm -- <everything the user typed after rm>` | Saves the files and prints only the action ID to stdout. Prints nothing to stdout if nothing was saved. |
| 2. Run | `command rm ...` | The real command. It always runs, even if step 1 failed. |
| 3. After | `<name> finish <id> <exit code>` | Records what was really deleted. If nothing was, the action is removed. Skipped if there is no ID. |

- `mv` and `cp` work the same way: `<name> snap mv -- ...` and `<name> snap cp -- ...`.
- The engine works out which arguments are flags and which are files.
- Warnings go to stderr.
- The user always gets the real command's exit code.
- If step 3 never runs, for example after Ctrl+C, the action can still be undone.

### What an action looks like on disk

```text
~/.local/share/<name>/actions/<id>/
    manifest.json
    data/0, data/1, ...
```

```json
{
  "version": 1,
  "id": "20261219-143205-004217",
  "command": "rm",
  "args": ["-rf", "notes"],
  "cwd": "/home/user/work",
  "started_at": "2026-12-19T14:32:05Z",
  "exit_code": 0,
  "state": "done",
  "entries": [
    {
      "path": "/home/user/work/notes",
      "change": "deleted",
      "kind": "dir",
      "size": 4096,
      "items": 3,
      "saved_as": "data/0"
    }
  ]
}
```

- `id` is the UTC date, time and microseconds, so sorting IDs as text puts them in time order
- `size` is the total bytes saved, and `items` counts every file, folder and symlink inside
- `state`: `started`, `done` or `undone`
- `change`: `deleted`, `overwritten`, `moved` or `created`
- `kind`: `file`, `dir` or `symlink`
- `moved` entries also have `moved_to`. `path` is where the item was before. Nothing is copied, so `saved_as` is `null`, and that is not a problem
- `created` is not used yet. A `cp` to a new name loses nothing, so it is not recorded and `undo` will not delete the copy
- `before` and `after` identify the version of a file just before and just after the command. `undo` puts an old file back in its place only if `after` still matches
- `recheck` means the file was changed so recently that `finish` also compares contents
- `replaced_size` (only after undo) is the size of `data/replaced-N`: what `cp` had written, kept in the store until cleanup
- If only part of a folder was deleted, each missing piece gets its own entry, such as `data/0/chapter-1.md`
- If something could not be saved, `saved_as` is `null` and `skipped_reason` says why

- `kind` is `other` for sockets, pipes and devices, which are never saved
- `warnings` (only if there are any) lists files inside a folder that could not be saved
- `restored_to` (only after undo) says where the item was put back. `saved_as` may then be `null`, because the store has handed the files back
- A file name that is not valid UTF-8 is stored as `{"bytes": [99, 97]}` instead of a string
- A folder without a `manifest.json` is an unfinished save. Ignore it.

This is version 1. In Rust, read it with `Store::ids` and `Store::load` instead of parsing the JSON yourself.

### What `mv` and `cp` undo does not do

- It never deletes. Copies made under new names stay.
- After a move to another disk, it copies the file back and leaves the one on the other disk.
- If a hard-linked file is overwritten by `cp`, only the name you typed gets its old contents back. A warning says so.
- If `cp` was stopped with Ctrl+C, the old file comes back beside the new one.
- If `mv` to another disk was stopped halfway, undo may not move back what it had already moved. Those files are at the destination.
- If `cp` replaced a file on a different disk from the store, undo leaves the replaced version beside it as `file.replaced-<id>`.

## Working together

- One branch and one small pull request per task. Nobody pushes straight to `main`.
- genius-mu approves your pull requests, and you approve theirs.
- When the hooks or installer are ready, try to break them.
- **Checkpoint after (b):** if we can't find two Mac users willing to test, we stop and rethink.
- Ask at least 5 developers whether they have lost files to `rm`, `mv` or `cp`, especially Mac users. Write down their stories.
