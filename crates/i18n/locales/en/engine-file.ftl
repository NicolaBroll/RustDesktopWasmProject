# Files at a revision (S69): `repo.tree`, `file.show`, `file.restore`.
engine-file-missing-at = `{ $path }` does not exist in commit `{ $rev }`
engine-file-not-a-folder = `{ $path }` is not a folder in commit `{ $rev }`
engine-file-not-a-file = `{ $path }` is { $kind ->
    [dir] a folder
   *[submodule] a submodule
} in commit `{ $rev }`, not a file
engine-file-show-too-large = `max_bytes` is at most { $max } (16 MiB), not { $value }
engine-file-restore-confirm = `{ $path }` will be written as it is in commit { $rev }, in the worktree only (the index does not change). { $local ->
    [modified] Its local changes will first be saved in a backup (`refs/project/backup/discard-...`)
    [untracked] The untracked file at that path will first be saved in a backup (`refs/project/backup/discard-...`)
    [absent] The file is not in the worktree now: it will be created
   *[clean] It has no local changes: nothing is lost (the current version is in HEAD)
}
engine-file-restore-changed = `{ $path }` changed since the confirmation (it was { $confirmed }, now it is { $now }): nothing written, confirm again
engine-file-restore-unmerged = `{ $path }` has a conflict: resolve it (`conflict.resolve`) before restoring it, nothing written
engine-file-restore-submodule-here = `{ $path }` is (or is inside) a submodule in the worktree: nothing written, restore it inside the submodule
engine-file-restore-hidden = `{ $path }` is flagged `--assume-unchanged` or `--skip-worktree` (sparse checkout): git does not look at its worktree file, so its changes could not be saved. Nothing written: clear the flag first
engine-file-restore-not-a-file = in the worktree `{ $path }` is not a regular file or a link (a special file): nothing written
engine-file-restore-unreadable = `{ $path }` cannot be read in the worktree ({ $error }): nothing written
engine-file-restore-moved = `{ $path }` changed while it was being saved (another program?): nothing written, try again
engine-file-restore-backup-incomplete = the backup (`{ $backup }`) does not have the current content of `{ $path }`: nothing written, try again
engine-file-restore-backup-saved = the file before the restore is saved in `{ $backup }`
engine-file-restore-not-as-expected = after the restore `{ $path }` is not what git should have written (another program, or a filter?)
engine-file-restore-index-moved = the index entry of `{ $path }` changed during the restore (another git process?)
engine-file-restore-write-failed = `{ $path }` cannot be written ({ $error }): the file is as it was
engine-file-restore-git-dir = `{ $path }` is inside a `.git` folder: git never writes there from a commit, nothing written
engine-file-restore-bad-name = `{ $path }` has a backslash, a control character or (on Windows) a `:` in a name: written as it is it could land outside the repository, nothing written
